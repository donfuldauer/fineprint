// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The painterly post process, as fragment shader bodies. `k` is the picture scale: 1 at 1792 lines.
const HASH = `
uint uhash(uint x){x=x*747796405u+2891336453u;x=((x>>((x>>28u)+4u))^x)*277803737u;return (x>>22u)^x;}
float h2(ivec2 p,int s){return float(uhash(uint(p.x)+uhash(uint(p.y)+uhash(uint(s)))))/4294967296.;}
float vn(vec2 p,int s){vec2 i=floor(p),f=p-i;f=f*f*(3.-2.*f);ivec2 n=ivec2(i);return mix(mix(h2(n,s),h2(n+ivec2(1,0),s),f.x),mix(h2(n+ivec2(0,1),s),h2(n+1,s),f.x),f.y);}
float focusAt(vec2 uv){float r=0.;for(int i=0;i<3;i++){vec4 f=focus[i];if(f.z>0.)r=max(r,1.-smoothstep(f.z*.55,f.z*1.5,length((uv-f.xy)*vec2(.72,1.))));}return r;}
`;
export const PASSES = {
  // Perceptual, bounded space for filtering.
  compress: `void main(){vec3 c=texelFetch(A,ivec2(gl_FragCoord.xy),0).rgb;o=vec4(pow(c/(1.+c),vec3(1./2.2)),1);}`,
  tensor: `vec3 s(int x,int y){return texelFetch(A,clamp(ivec2(gl_FragCoord.xy)+ivec2(x,y),ivec2(0),ivec2(res)-1),0).rgb;}
void main(){vec3 a=s(-1,-1),b=s(0,-1),c=s(1,-1),d=s(-1,0),e=s(1,0),f=s(-1,1),g=s(0,1),h=s(1,1);
vec3 u=(c+2.*e+h-a-2.*d-f)*.25,v=(f+2.*g+h-a-2.*b-c)*.25;o=vec4(dot(u,u),dot(v,v),dot(u,v),1);}`,
  blur: `void main(){vec4 c=vec4(0);float n=0.;for(int i=-10;i<=10;i++){float x=float(i)/3.4,w=exp(-.5*x*x);c+=w*texture(A,(gl_FragCoord.xy+dir*float(i))/res);n+=w;}o=c/n;}`,
  // Generalised anisotropic Kuwahara filter with eight sectors.
  kuwahara: HASH + `void main(){
vec2 uv=gl_FragCoord.xy/res;vec3 g=texture(B,uv).xyz;float D=sqrt(max((g.x-g.y)*(g.x-g.y)+4.*g.z*g.z,0.)),l1=.5*(g.x+g.y+D),l2=.5*(g.x+g.y-D);
vec2 t=vec2(l1-g.x,-g.z);t=dot(t,t)>1e-14?normalize(t):vec2(0,1);float an=(l1+l2)>1e-9?(l1-l2)/(l1+l2):0.;
float fo=focusAt(uv),R=max(mix(8.5,3.6,fo)*k*brush,1.2);float a=R*clamp(1.+an,1.,2.),b=R/clamp(1.+an,1.,2.);
mat2 M=mat2(t.x/a,-t.y/b,t.y/a,t.x/b);int mx=int(ceil(R*2.));
vec3 m[8];float s2[8],w8[8];for(int i=0;i<8;i++){m[i]=vec3(0);s2[i]=0.;w8[i]=0.;}
for(int y=-17;y<=17;y++){if(abs(y)>mx)continue;for(int x=-17;x<=17;x++){if(abs(x)>mx)continue;vec2 v=M*vec2(x,y);float r2=dot(v,v);if(r2>1.)continue;
vec3 c=texture(A,uv+vec2(x,y)/res).rgb;float G=exp(-2.6*r2),l=dot(c,c);v*=.92;float z,vx,vy,w[8],S=0.;
vx=.33-3.77*v.x*v.x;vy=.33-3.77*v.y*v.y;z=max(0.,v.y+vx);S+=w[0]=z*z;z=max(0.,-v.x+vy);S+=w[2]=z*z;z=max(0.,-v.y+vx);S+=w[4]=z*z;z=max(0.,v.x+vy);S+=w[6]=z*z;
v=.7071*vec2(v.x-v.y,v.x+v.y);vx=.33-3.77*v.x*v.x;vy=.33-3.77*v.y*v.y;z=max(0.,v.y+vx);S+=w[1]=z*z;z=max(0.,-v.x+vy);S+=w[3]=z*z;z=max(0.,-v.y+vx);S+=w[5]=z*z;z=max(0.,v.x+vy);S+=w[7]=z*z;
G/=max(S,1e-5);for(int i=0;i<8;i++){float q=w[i]*G;m[i]+=c*q;s2[i]+=l*q;w8[i]+=q;}}}
vec3 O=vec3(0);float W=0.;for(int i=0;i<8;i++){if(w8[i]<1e-5)continue;vec3 c=m[i]/w8[i];float s=abs(s2[i]/w8[i]-dot(c,c));float q=1./(1.+pow(3000.*s,4.));O+=c*q;W+=q;}
vec3 src=texture(A,uv).rgb;o=vec4(W>1e-6?mix(O/W,src,.30*fo*fo):src,1);}`,
  // Oriented, bristled strokes in three sizes laid over the filtered picture; they never cross a silhouette in the focus.
  // A filtered, B tensor, C geometry, D colour+distance
  strokes: HASH + `void main(){vec2 P=gl_FragCoord.xy,uv0=P/res;vec3 col=texture(A,uv0).rgb;vec4 g0=texture(C,uv0);float d0=texture(D,uv0).a;float fo0=focusAt(uv0);float hgt=0.;
for(int L=0;L<3;L++){float s=(L==0?64.:L==1?34.:17.)*k*brush;ivec2 n=ivec2(floor(P/s));
for(int j=-1;j<=1;j++)for(int i=-1;i<=1;i++){ivec2 c=n+ivec2(i,j);vec2 h=vec2(h2(c,L),h2(c,L+9)),q=(vec2(c)+.5+(h-.5)*.9)*s,uv=clamp(q/res,.002,.998);
float fo=focusAt(uv),al=L==0?.85*(1.-smoothstep(.0,.55,fo)):L==1?.75*(1.-smoothstep(.35,.95,fo)):.55*(1.-.55*fo);if(h2(c,L+20)>.86||al<.02)continue;
vec3 g=texture(B,uv).xyz;float D1=sqrt((g.x-g.y)*(g.x-g.y)+4.*g.z*g.z);vec2 t=vec2(.5*(g.x+g.y+D1)-g.x,-g.z);float flat_=smoothstep(2e-4,2e-6,D1);t=dot(t,t)>1e-13?normalize(t):vec2(1,0);
float wa=(vn(uv*vec2(5.,7.),3)-.5)*5.;t=normalize(mix(t,vec2(cos(wa),.6*sin(wa)),flat_*.85));
vec2 e=P-q;e=vec2(dot(e,t),dot(e,vec2(-t.y,t.x)));e.y+=e.x*e.x/s*(h.x-.5)*.5;vec2 u=e/(s*vec2(.95,.30+.14*h.y));if(abs(u.x)>1.||abs(u.y)>1.)continue;
vec4 g1=texture(C,uv);float d1=texture(D,uv).a;float same=(abs(g1.w-g0.w)<.5?1.:.12)*smoothstep(.10,.03,abs(d1-d0)/max(min(d0,d1),1e-3));al*=mix(same,1.,.10*(1.-fo0));
float br=vn(vec2(e.x/(s*.55),e.y/(s*.055))+h*97.,L+40),ed=smoothstep(1.,.72,abs(u.y)+.25*br)*smoothstep(1.,.70,abs(u.x)+.45*br);float m=al*ed*smoothstep(.05,.45,br+.35-.25*abs(u.x));
vec3 sc=texture(A,uv).rgb;float dv=(h2(c,L+60)-.5);sc*=1.+dv*(L==0?.085:.06);sc+=(vec3(h2(c,L+70),h2(c,L+71),h2(c,L+72))-.5)*.022;
float err=length(texture(A,uv0).rgb-sc);m*=1.-smoothstep(.10,.30,err)*(.45+.55*fo0);col=mix(col,sc,m);hgt=mix(hgt,(br-.5)*(1.-u.y*u.y)-.35*u.y,m);}}
o=vec4(col,hgt);}`,
  bright: `void main(){vec2 uv=gl_FragCoord.xy/res;vec3 c=vec3(0);for(int j=0;j<4;j++)for(int i=0;i<4;i++){vec3 s=min(texture(A,uv+(vec2(i,j)-1.5)/(res*4.)).rgb*exposure,vec3(14.));float l=max(s.r,max(s.g,s.b));c+=s*smoothstep(.8,2.2,l);}o=vec4(c/16.,1);}`,
  copy: `void main(){o=texture(A,gl_FragCoord.xy/res);}`,
  // A strokes, B raw HDR+distance, C geometry, D..F bloom levels
  final: HASH + `vec3 aces(vec3 x){return clamp(x*(2.51*x+.03)/(x*(2.43*x+.59)+.14),0.,1.);}
void main(){vec2 uv=gl_FragCoord.xy/res,px=1./res;vec4 s=texture(A,uv);vec3 x=pow(clamp(s.rgb,0.,.988),vec3(2.2)),c=x/(1.-x);
float r=2.*k,fo=focusAt(uv);vec4 g=texture(C,uv);float d=texture(B,uv).a,e=0.;r*=.7+.9*vn(gl_FragCoord.xy/(46.*k),5);
for(int i=0;i<8;i++){float a=float(i)*.7854;vec2 q=uv+vec2(cos(a),sin(a))*r*px;vec4 g1=texture(C,q);float d1=texture(B,q).a;if(g1.w<-1.5||g.w<-1.5)continue;e+=max(smoothstep(.02,.12,(d1-d)/d),max(abs(g1.w-g.w)>.5?.55*step(d,d1*1.001):0.,.45*smoothstep(.55,1.3,1.-dot(normalize(g1.xyz+1e-6),normalize(g.xyz+1e-6)))));}
e=clamp(e/4.,0.,1.)*smoothstep(1.4,.5,max(c.r,max(c.g,c.b)))*(.35+.65*fo)*ink*clamp((length(g.xyz)-.2)/.8,0.,1.)*(.55+.45*vn(gl_FragCoord.xy/(9.*k),6));c*=mix(vec3(1),inkCol,e*.72);
c*=1.+s.a*.12*(1.-.45*fo);
c*=exposure;c+=bloom*(texture(D,uv).rgb*.42+texture(E,uv).rgb*.36+texture(F,uv).rgb*.34);
vec2 v=uv-vec2(.5,.56);v.x*=.8;c*=1.-vignette*smoothstep(.22,.78,length(v));
c=aces(c*.82);c=pow(c,vec3(1./2.2));float l=dot(c,vec3(.3,.59,.11));c=mix(vec3(l),c,saturation);c=mix(c,c*c*(3.-2.*c),contrast);c=c*(gain-lift)+lift;
vec2 w=gl_FragCoord.xy/(k*2.6);float tooth=.5+.25*(sin(w.x*3.14159)*cos(w.y*1.5708)+sin(w.y*3.14159)*cos(w.x*1.5708))*.7+.5*(vn(w*1.7,8)-.5);c*=1.+(tooth-.5)*.045;
o=vec4(clamp(c,0.,1.),1);}`,
  down: `void main(){vec3 c=vec3(0);int n=int(ss);for(int j=0;j<4;j++)for(int i=0;i<4;i++){if(i>=n||j>=n)continue;c+=texelFetch(A,ivec2(gl_FragCoord.xy)*n+ivec2(i,j),0).rgb;}ivec2 p=ivec2(gl_FragCoord.xy);
c/=ss*ss;c+=(float(uhash(uint(p.x)+uhash(uint(p.y))))/4294967296.-.5)/255.;o=vec4(c,1);}`.replace("void main", HASH + "void main"),
  // Disparity, white nearest, widened at silhouettes.
  depth: `void main(){vec2 uv=gl_FragCoord.xy/res;float m=0.;for(int j=-5;j<=5;j++)for(int i=-5;i<=5;i++){vec2 q=vec2(i,j);if(dot(q,q)>27.)continue;float t=texture(A,uv+q*.75/res).a;m=max(m,1./t);}
m=clamp((m-1./range.y)/(1./range.x-1./range.y),0.,1.);o=vec4(vec3(pow(m,.75)),1);}`,
};
export const POST_HEAD = `#version 300 es
precision highp float;precision highp int;precision highp sampler2D;
uniform sampler2D A,B,C,D,E,F;uniform vec2 res,dir,range;uniform float k,ss,brush,ink,exposure,bloom,vignette,saturation,contrast;uniform vec3 inkCol,lift,gain;uniform vec4 focus[3];
out vec4 o;
`;
