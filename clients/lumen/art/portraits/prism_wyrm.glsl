// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Prism Wyrm: a small teal dragon with swept horns of clear crystal turns its golden eye on you in a violet storm.
//@ focus 0.5 0.42 0.38
//@ exposure 1.0
//@ contrast 0.55
//@ vignette 0.8
//@ bloom 0.85
//@ inkCol 0.02 0.02 0.08
#define STEPS 210
#define STEPK 0.75

void scene() {
  S.ro = vec3(0.0, -0.20, 14.0); S.ta = vec3(0.0, -0.56, 0.0); S.focal = 4.08; S.far = 60.0;
  S.keyDir = normalize(vec3(-0.30, 0.50, 0.80)); S.keyCol = vec3(1.55, 1.50, 1.35); S.keySoft = 0.12;
  S.rimDir = normalize(vec3(-0.70, 0.40, -0.55)); S.rimCol = vec3(2.0, 0.65, 3.8);
  S.skyCol = vec3(0.12, 0.13, 0.30); S.groundCol = vec3(0.12, 0.05, 0.14); S.ao = 0.40; S.fogCol = vec3(0.05, 0.02, 0.11); S.fog = 0.002;
  S.lp[0] = vec3(2.8, -0.6, 1.2); S.lc[0] = vec3(1.5, 0.45, 1.4); S.lr[0] = 1.7;
}
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / -rd.z;
  vec3 c = mix(vec3(0.050, 0.014, 0.105), vec3(0.008, 0.006, 0.040), smoothstep(-0.05, 0.22, u.y));
  vec2 w = warp2(u * vec2(11.0, 16.0), 0.9, 1.1); float n = fbm2(w, 6), m = fbm2(w * 1.9 + 7.0, 5);
  c += vec3(0.20, 0.050, 0.38) * smoothstep(0.46, 0.80, n);
  c *= 1.0 - 0.65 * smoothstep(0.48, 0.70, m);
  float l = length((u - vec2(-0.02, 0.055)) * vec2(1.1, 1.0));
  c += vec3(0.75, 0.30, 1.15) * exp(-l * 15.0) * (0.55 + 0.9 * n);
  return c;
}
vec3 HD(vec3 p) { return toLocal(p, vec3(-0.24, -0.16, 0.0), vec3(0.57, -0.07, 0.82), vec3(-0.06, 1.0, 0.0)); }
const vec3 EC = vec3(0.57, 0.17, 0.60);
const float ER = 0.34;
float headD(vec3 h) {
  vec3 q = vec3(abs(h.x), h.yz);
  float d = ellipsoid(h - vec3(0, 0.15, -0.05), vec3(0.88, 0.84, 0.98));
  d = smin(d, limb(h, vec3(0, -0.04, 0.55), vec3(0, -0.20, 1.72), 0.56, 0.35), 0.30);   // snout
  d = smin(d, ball(q - vec3(0.20, -0.06, 1.78), 0.17), 0.14);                           // nostril bumps
  d = smin(d, ellipsoid(q - vec3(0.50, -0.24, 0.35), vec3(0.42, 0.38, 0.55)), 0.18);     // cheeks
  d = smax(d, -ellipsoid(q - vec3(0.80, 0.18, 0.80), vec3(0.34, 0.30, 0.36)), 0.08);     // eye sockets
  d = smax(d, -ellipsoid(q - vec3(0.24, 0.02, 2.06), vec3(0.075, 0.060, 0.12)), 0.03);
  return d;
}
float jaw(vec3 h) {
  vec3 q = vec3(abs(h.x), h.yz);
  float d = limb(h, vec3(0, -0.46, 0.20), vec3(0, -0.72, 1.45), 0.46, 0.20);
  d = smin(d, ellipsoid(q - vec3(0.34, -0.50, 0.25), vec3(0.34, 0.30, 0.50)), 0.20);
  return d;
}
// a faceted horn along a curve
float shard(vec3 p, vec3 a, vec3 b, vec3 c, float ra, float sides) {
  vec2 k = bezier(p, a, b, c); float t = k.y; vec3 q = p - mix(mix(a, b, t), mix(b, c, t), t), T = normalize(mix(b - a, c - b, t)), N = normalize(cross(T, vec3(0.2, 0.3, 0.93))), M = cross(T, N);
  vec2 v = vec2(dot(q, N), dot(q, M)); float an = atan(v.y, v.x) + t * 0.9, s = TAU / sides; an = an - s * round(an / s);
  float r = ra * (1.0 - 0.88 * t * t); float d = length(v) * cos(an) - r * 0.92; d = max(d, length(vec2(length(v), dot(q, T))) - r * 1.25);
  return d * 0.7;
}
float horns(vec3 h) {
  vec3 q = vec3(abs(h.x), h.yz);
  float d = shard(q, vec3(0.42, 0.66, 0.05), vec3(0.66, 1.66, -0.35), vec3(1.05, 1.78, -1.75), 0.26, 6.0);
  d = min(d, shard(q, vec3(0.68, 0.34, -0.25), vec3(1.20, 0.72, -0.65), vec3(1.55, 0.74, -1.70), 0.175, 5.0));
  d = min(d, shard(q, vec3(0.66, -0.20, -0.20), vec3(1.10, -0.18, -0.55), vec3(1.34, -0.34, -1.30), 0.125, 5.0));
  d = min(d, shard(h, vec3(0.0, 0.88, 0.22), vec3(0.0, 1.38, 0.08), vec3(0.0, 1.46, -0.42), 0.12, 5.0));
  return d;
}
const vec3 NA = vec3(0, -0.05, -0.30), NB = vec3(0, -1.45, -2.20), NC = vec3(-0.25, -3.60, 0.10);
vec3 npos(float t) { return mix(mix(NA, NB, t), mix(NB, NC, t), t); }
// wingBat() with ribs that stand clear of the membrane.
vec2 wingRib(vec3 p, float s, float fold) {
  p /= s; float bd = length(p - vec3(0.95, 0.05, 0)) - 1.6; if (bd > 0.3) return vec2(bd * s, 0); p.z += 0.25 * p.x * p.x - 0.25 * p.x;
  vec2 el = vec2(0.45, 0.18), wr = mix(vec2(0.85, 0.72), vec2(0.62, 0.62), fold); vec3 W = vec3(wr, 0); float b = min(limb(p, vec3(0), vec3(el, 0), 0.075, 0.05), limb(p, vec3(el, 0), W, 0.05, 0.045)); b = min(b, horn(p, W, W + vec3(-0.02, 0.16, 0.08), W + vec3(0.09, 0.24, 0.12), 0.04, 1.0));
  vec2 t[5]; t[0] = mix(vec2(2.05, 0.80), vec2(1.2, -0.65), fold); t[1] = mix(vec2(1.95, -0.10), vec2(0.98, -0.95), fold); t[2] = mix(vec2(1.50, -0.72), vec2(0.72, -1.05), fold); t[3] = mix(vec2(0.95, -0.85), vec2(0.42, -1.0), fold); t[4] = vec2(0.0, -0.55);
  float m = 1e3; vec2 o = wr;
  for (int i = 0; i < 4; i++) {
    b = min(b, limb(p, W, vec3(t[i], 0), 0.046, 0.014)); vec2 c = (t[i] + t[i + 1]) * 0.5, e = t[i + 1] - t[i]; vec2 org = i == 3 ? el : wr; float d2 = tri2(p.xy, org, t[i], t[i + 1]); if (i == 3) d2 = min(d2, min(tri2(p.xy, el, wr, t[3]), tri2(p.xy, vec2(0), el, t[4]))); float R = length(e) * 0.62; vec2 n = normalize(vec2(e.y, -e.x)); if (dot(n, c - org) < 0.0) n = -n;
    d2 = max(d2, R - length(p.xy - c - n * R * 0.72)); m = min(m, d2);
  }
  float z = p.z + 0.012 * sin(p.x * 9.0 - p.y * 5.0); m = length(max(vec2(m, abs(z) - 0.006), 0.0)) - 0.004; return b < m ? vec2(b * s * 0.85, 0) : vec2(m * s * 0.8, 1);
}
// 1 scales, 2 eye, 3 brow and lids, 4 crystal, 5 tooth, 6 belly, 7 fin, 8 mouth
vec4 map(vec3 p) {
  vec4 r = O(length(p - vec3(-0.6, -1.2, -0.8)) - 5.6, 1.0); if (r.x > 0.3) return r;
  vec3 h = HD(p), q = vec3(abs(h.x), h.yz);
  float d = headD(h);
  vec2 nk = bezier(h, NA, NB, NC); float neck = nk.x - mix(0.58, 1.30, nk.y * nk.y);
  d = smin(d, neck, 0.16);
  r = O(d * 0.85, 1.0);
  r = SU(r, O(jaw(h) * 0.9, 1.0), 0.035);
  r = U(r, O(ball(q - EC, ER), 2.0));
  // heavy brow ridge and lower lid
  r = SU(r, O(tube(q, vec3(0.30, 0.47, 1.06), vec3(0.74, 0.76, 0.86), vec3(0.90, 0.42, 0.14), 0.100, 0.045), 3.0), 0.16);
  r = SU(r, O(tube(q, vec3(0.34, 0.14, 1.07), vec3(0.72, -0.24, 0.93), vec3(0.93, 0.24, 0.36), 0.060, 0.060), 1.0), 0.05);
  // neck plates and a crystal crest down the back
  { float t = nk.y; vec3 c = h - npos(t); if (neck < 0.25 && c.z > 0.0 && h.y < -0.55) { float e = neck - 0.045 - 0.05 * fract(t * 13.0); e = max(e, (abs(c.x) - 0.42 * mix(0.8, 1.3, t)) * 0.8); e = max(e, 0.16 - c.z); e = max(e, h.y + 0.62); r = U(r, O(e * 0.7, 6.0)); } }
  { float e = 1e3; for (int i = 0; i < 5; i++) { float t = 0.06 + 0.17 * float(i), R = mix(0.58, 1.30, t * t); vec3 o = npos(t), T = normalize(mix(NB - NA, NC - NB, t)), out_ = normalize(cross(vec3(1, 0, 0), T)); if (out_.z > 0.0) out_ = -out_;
      vec3 a = o + out_ * R * 0.8; e = min(e, shard(h, a, a + out_ * 0.45 + vec3(0, 0.15, 0), a + out_ * 0.70 + vec3(0, 0.55, -0.10), 0.17 - 0.012 * float(i), 4.0)); }
    r = U(r, O(e, 4.0)); }
  r = U(r, O(horns(h), 4.0));
  // cheek fins
  { vec3 c = vec3(q.x - 0.82, q.y + 0.22, q.z - 0.02); c.xz = rot(0.10) * c.xz; float l = length(c.xy), a = atan(c.y, c.x); float L = 0.80 * (1.0 - 0.22 * sq(sin(a * 5.0))); float m = max(max(l - L, (a - 0.65) * l), (-0.95 - a) * l); m = length(max(vec2(m, abs(c.z + 0.12 * l * l) - 0.012), 0.0)) - 0.012;
    float s = 1e3; for (int i = 0; i < 4; i++) { float an = -0.95 + 0.533 * float(i); s = min(s, limb(c, vec3(0), vec3(cos(an) * 0.82, sin(an) * 0.82, -0.08), 0.055, 0.010)); }
    r = U(r, O(min(m * 0.7, s), 7.0)); }
  // little wings behind the shoulders
  for (int i = 0; i < 2; i++) { float sd = i == 0 ? -1.0 : 1.0; vec3 w = p - vec3(-0.75 + sd * 0.80, -2.75, -1.55); w.x *= sd; vec2 g = wingRib(w, 1.25, 0.15); r = U(r, O(g.x, g.y > 0.5 ? 7.0 : 1.0)); }
  // small fangs
  r = U(r, O(limb(q, vec3(0.30, -0.40, 1.52), vec3(0.32, -0.66, 1.58), 0.065, 0.008), 5.0));
  r = U(r, O(limb(q, vec3(0.38, -0.44, 1.18), vec3(0.41, -0.62, 1.22), 0.048, 0.008), 5.0));
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  vec3 h = HD(p);
  if (id == 1.0) { float a = atan(h.x, h.y - 0.1); vec2 k = bezier(h, NA, NB, NC); vec2 u = h.y < -0.75 ? vec2(atan(h.x, h.z - npos(k.y).z) * 2.2, k.y * 12.0) : vec2(h.z * 4.6, a * 2.6);
    return 0.065 * scales(u) * mix(0.30, 1.0, smoothstep(1.4, 0.7, h.z)) + 0.006 * noise(p * 16.0); }
  if (id == 3.0) return 0.045 * scales(vec2(h.x * 5.0, h.z * 5.5 + h.y * 2.0));
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = HD(p), q = vec3(abs(h.x), h.yz);
  if (id == 1.0 || id == 3.0) {
    vec3 c = mix(vec3(0.010, 0.235, 0.215), vec3(0.020, 0.36, 0.28), noise(h * 3.0));
    c = mix(c, vec3(0.008, 0.070, 0.160), 0.85 * smoothstep(0.30, 0.90, h.y - 0.25 * h.z + 0.25 * noise(h * 5.0)));
    c = mix(c, vec3(0.20, 0.55, 0.40), 0.65 * smoothstep(-0.20, -0.65, h.y) * step(-0.5, h.z));
    if (id == 3.0) c = vec3(0.007, 0.105, 0.170);
    float line_ = smoothstep(0.030, 0.012, abs(h.y - (-0.37 - 0.075 * h.z + 0.20 * sq(max(0.75 - h.z, 0.0))))) * step(0.35, h.z);
    c = mix(c, vec3(0.012, 0.012, 0.045), line_);
    c *= mix(0.45, 1.0, smoothstep(-3.6, -1.2, p.y));
    Mat m = mSkin(c); m.sss = 0.35; m.rough = 0.34; m.bump = 1.0; m.ink = 0.6; m.sheen = 0.5; return m; }
  if (id == 2.0) {
    float s = sign(h.x); vec3 c = vec3(s * EC.x, EC.yz), v = normalize(h - c), g = normalize(mix(normalize(vec3(s * 0.75, 0.05, 0.66)), normalize(HD(S.ro) - c), 0.62));
    vec3 ex = normalize(cross(vec3(0, 1, 0), g)), ey = cross(g, ex); vec2 e = vec2(dot(v, ex), dot(v, ey)); float a = length(e);
    Mat m = mat(vec3(0.05, 0.015, 0.005), 0.06); m.bump = 0.0; m.ink = 0.3;
    float iris = smoothstep(0.80, 0.74, a) * step(0.0, dot(v, g)), pupil = smoothstep(1.06, 0.90, length(e / vec2(0.15, 0.56)));
    m.emi = iris * mix(vec3(2.6, 1.75, 0.20), vec3(0.90, 0.22, 0.008), smoothstep(0.18, 0.72, a)) * (1.0 - 0.96 * pupil) * (1.0 - 0.45 * smoothstep(0.1, 0.65, e.y));
    m.col *= 1.0 - iris;
    m.emi += vec3(3.4) * smoothstep(0.16, 0.11, length(e - vec2(-0.23, 0.24))) + vec3(1.2) * smoothstep(0.08, 0.05, length(e - vec2(0.20, -0.22)));
    return m; }
  if (id == 4.0) {  // clear crystal: every face takes its own tint, with bright inner planes
    float a = dot(n, vec3(5.1, 3.3, 4.2)), in_ = voronoi(h * 3.2 + n * 1.3).y;
    vec3 tint = 0.5 + 0.5 * cos(vec3(3.7, 2.4, 1.1) + a * 0.9);
    Mat m = mCrystal(vec3(0.07, 0.22, 0.45), vec3(0.70, 0.85, 1.0)); m.glass = 0.92; m.rough = 0.05;
    m.col = mix(vec3(0.10, 0.30, 0.55), tint, 0.5); m.emi = tint * vec3(0.5, 0.8, 1.2) * (0.12 + 1.5 * sq(sat(sin(a * 2.0 + 1.0)))) + vec3(1.6, 1.8, 2.2) * smoothstep(0.05, 0.0, in_); return m; }
  if (id == 5.0) return mat(vec3(0.80, 0.76, 0.66), 0.3);
  if (id == 6.0) { Mat m = mSkin(vec3(0.34, 0.40, 0.27)); m.rough = 0.4; m.sss = 0.5; return m; }
  if (id == 7.0) { Mat m = mSkin(mix(vec3(0.015, 0.12, 0.17), vec3(0.17, 0.035, 0.28), smoothstep(0.25, 0.80, length(q - vec3(0.74, -0.22, 0.08))))); m.sss = 1.0; m.emi = m.col * 0.10; return m; }
  return mat(vec3(0.06, 0.01, 0.03), 0.6);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  if (t > 25.0) {
    float b = bolt2(uv, vec2(-0.34, 1.05), vec2(-0.52, 0.02), 3.0, 0.07, 0.0050) + 0.6 * bolt2(uv, vec2(-0.43, 0.55), vec2(-0.24, 0.22), 8.0, 0.04, 0.0030) + bolt2(uv, vec2(0.62, 1.00), vec2(0.40, 0.18), 5.0, 0.08, 0.0045);
    col += vec3(0.85, 0.55, 1.8) * b;
  }
  for (int i = 0; i < 2; i++) { vec3 c = vec3(-0.24, -0.16, 0.0) + vec3(i == 0 ? 0.55 : -0.55, 1.45, -0.8); col += halo(ro, rd, t + 0.6, c, 0.45, vec3(0.05, 0.05, 0.14)); }
  embers(uv, 14.0, 3.8, 0.0028, vec2(-0.5, 0.8), vec3(0.8, 0.55, 1.6), 3.0, col, z);
}
