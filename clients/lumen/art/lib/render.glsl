// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The painter: march, light, atmosphere. Appended after the scene file.
// o0: linear HDR colour and distance. o1: normal and material id.
#ifndef STEPS
#define STEPS 150
#endif
#ifndef STEPK
#define STEPK 0.85      // march factor. Lower it when thin or warped shapes tear.
#endif
#ifndef BOUNCES
#define BOUNCES 1
#endif
#ifndef SHADOW_STEPS
#define SHADOW_STEPS 40
#endif
#ifndef SHADOW_MAX
#define SHADOW_MAX 14.0
#endif
#ifndef MEDIA_RANGE
#define MEDIA_RANGE vec2(0.0, 30.0)   // distances from the camera that media() covers
#endif
#ifndef SHAFT_FAR
#define SHAFT_FAR 16.0
#endif
uniform vec2 uRes; uniform float uPx;   // uPx: size of a pixel in uv
layout(location = 0) out vec4 o0; layout(location = 1) out vec4 o1;

float md(vec3 p) { return map(p).x; }
float shadow(vec3 p, vec3 l, float k, float px) {
  float r = 1.0, t = 0.02 + 4.0 * px; for (int i = 0; i < SHADOW_STEPS; i++) { float h = md(p + l * t); r = min(r, 0.5 + 0.5 * h / (k * t)); if (r < 0.0 || t > SHADOW_MAX) break; t += clamp(h, 0.012 + 0.012 * t, 0.9 + 0.1 * t); }
  r = sat(r); return r * r * (3.0 - 2.0 * r);
}
float ggx(vec3 n, vec3 v, vec3 l, float rough) { vec3 h = normalize(v + l); float a = max(rough * rough, 0.003), nh = sat(dot(n, h)), d = nh * nh * (a * a - 1.0) + 1.0; float k = (rough + 1.0) * (rough + 1.0) / 8.0, nl = sat(dot(n, l)), nv = sat(dot(n, v)); return min(a * a / (PI * d * d) * 0.25 / ((nl * (1.0 - k) + k) * (nv * (1.0 - k) + k)), 40.0) * nl; }
vec3 light(Mat m, vec3 n, vec3 v, vec3 l, vec3 c, float sh, vec3 f0) {
  float w = m.sss * 0.45, d = sat((dot(n, l) + w) / (1.0 + w) / (1.0 + w)); vec3 r = m.col * (1.0 - m.metal) * d; r += f0 * ggx(n, v, l, m.rough) * PI * 0.8; r += m.col * m.sheen * pow(1.0 - sat(dot(n, v)), 3.0) * sat(dot(n, l) * 0.5 + 0.5) * 0.8;
  r += m.col * m.sss * pow(sat(dot(-v, l)), 3.0) * 0.55; return r * c * sh;
}

void setup() {
  S.ro = vec3(0, 1, 6); S.ta = vec3(0, 1, 0); S.focal = 2.0; S.roll = 0.0; S.near = 0.05; S.far = 60.0;
  S.keyDir = dirAz(-50.0, 40.0); S.keyCol = vec3(3.0, 2.6, 2.0); S.keySoft = 0.06; S.rimDir = dirAz(140.0, 25.0); S.rimCol = vec3(0.6, 0.9, 1.6);
  S.skyCol = vec3(0.35, 0.45, 0.65); S.groundCol = vec3(0.18, 0.13, 0.10); S.fogCol = vec3(0.4, 0.45, 0.6); S.fogSun = vec3(0); S.fog = 0.0; S.fogY = 0.0; S.fogTop = 0.0; S.ao = 0.35; S.shafts = 0.0;
  for (int i = 0; i < 4; i++) { S.lp[i] = vec3(0); S.lc[i] = vec3(0); S.lr[i] = 1.0; }
  scene();
  S.keyDir = normalize(S.keyDir); S.rimDir = normalize(S.rimDir);
}
vec3 ray(vec2 uv) { vec3 fw = normalize(S.ta - S.ro), rt = normalize(cross(fw, vec3(sin(S.roll), cos(S.roll), 0))), up = cross(rt, fw); return normalize(uv.x * rt + uv.y * up + S.focal * fw); }
#ifdef PREPASS
// One wide cone per 8 x 8 block finds where the full march may start.
void main() {
  setup(); vec2 uv = (gl_FragCoord.xy * 2.0 - uRes) / uRes.y; vec3 rd = ray(uv); float w = uPx * 0.85 / S.focal, t = S.near;
  for (int i = 0; i < STEPS; i++) { float d = md(S.ro + rd * t); if (d < w * t * 1.3 + 0.004) break; t += (d - w * t) * STEPK; if (t > S.far) break; }
  o0 = vec4(max(S.near, t * 0.985 - 0.01)); o1 = vec4(0);
}
#else
uniform sampler2D uStart;
void main() {
  setup();
  vec2 frag = gl_FragCoord.xy, uv = (frag * 2.0 - uRes) / uRes.y; vec3 rd = ray(uv), ro = S.ro, rd0 = rd;
  float px = uPx / S.focal, jit = hash2(frag + 0.5), depth = 0.0, tt = 0.0; vec3 thr = vec3(1), acc = vec3(0); vec4 geo = vec4(-rd, -1);

  for (int b = 0; b < BOUNCES; b++) {
    float t = b == 0 ? texelFetch(uStart, ivec2(gl_FragCoord.xy) >> 3, 0).x : 0.03, d = 0.0, cand = 1e9, ct = t; bool hit = false;
    for (int i = 0; i < STEPS; i++) { d = md(ro + rd * t); float e = px * (t + tt) * 0.6 + 1e-4; if (d < e) { hit = true; t += d * 0.9; break; } if (d / t < cand) { cand = d / t; ct = t; } t += d * STEPK; if (t > S.far) break; }
    if (!hit && t < S.far && cand < 0.02) { hit = true; if (cand < px * 6.0) t = ct; }  // out of steps on a grazing surface
    vec3 col, next = vec3(0); float fogAmt = 0.0;
    if (!hit) { t = S.far * 1.5; col = sky(rd); }
    else {
      vec3 p = ro + rd * t, n = vec3(0); float e = max(px * (t + tt) * 0.9, 4e-4); vec4 h = vec4(0);
      for (int i = 0; i < 5; i++) { vec3 k = i < 4 ? 0.5773 * (2.0 * vec3((((i + 3) >> 1) & 1), ((i >> 1) & 1), (i & 1)) - 1.0) : vec3(0); vec4 q = map(p + k * e); n += k * q.x; h = q; }
      n = normalize(n); vec3 gn = n; float wear = 0.0; 
      Mat m = material(h.y, p, n, h.w); if (h.w > 0.01) { Mat m2 = material(h.z, p, n, h.w); m = mixMat(m, m2, h.w); }
      if (m.bump > 0.0) { vec3 g = vec3(0); float e2 = max(px * (t + tt) * 1.2, 1e-3); for (int i = 0; i < 4; i++) { vec3 k = 0.5773 * (2.0 * vec3((((i + 3) >> 1) & 1), ((i >> 1) & 1), (i & 1)) - 1.0); g += k * detail(p + k * e2, h.y, n); } g *= 0.75 / e2; n = normalize(n - m.bump * (g - n * dot(g, n))); if (dot(n, rd) > 0.0) n = normalize(n - rd * dot(n, rd) * 1.02); }
      if (m.wear > 0.0) {  // convex edges catch light and lose their colour
        float c = 0.0, e3 = max(0.02 * S.ao, px * (t + tt) * 2.2); for (int i = 0; i < 4; i++) c += md(p + 0.5773 * e3 * (2.0 * vec3((((i + 3) >> 1) & 1), ((i >> 1) & 1), (i & 1)) - 1.0));
        c = smoothstep(0.12, 0.75, (c - 4.0 * h.x) / e3) * m.wear * (m.glass > 0.5 ? 1.0 : smoothstep(0.35, 0.6, noise(p * 7.0 / S.ao * 0.35))); m.col = mix(m.col, m.col * 1.7 + 0.05, c); wear = c;
      }
      if (b == 0) geo = vec4(gn * (0.2 + 0.8 * m.ink), h.y);  // the length carries the ink strength
      vec3 v = -rd, f0 = mix(vec3(0.04), m.col, m.metal); float fr = pow(1.0 - sat(dot(n, v)), 5.0);
      float sh = dot(gn, S.keyDir) > -0.35 * m.sss - 0.02 ? shadow(p + gn * e * 2.0, S.keyDir, S.keySoft, px * t) : 0.0;
      float ao = 0.0, sc = 1.0; for (int i = 1; i <= 5; i++) { float r = S.ao * float(i * i) / 25.0 + 0.004; ao += max(0.0, r - md(p + gn * r)) / r * sc; sc *= 0.75; } ao = sat(1.0 - ao * 0.42); ao *= ao * 0.4 + 0.6;
      col = light(m, n, v, S.keyDir, S.keyCol, sh, f0) + light(m, n, v, S.rimDir, S.rimCol, ao, f0) * (0.35 + 1.3 * sq(1.0 - sat(dot(n, v))));
      vec3 hemi = mix(S.groundCol, S.skyCol, n.y * 0.5 + 0.5); col += m.col * (1.0 - m.metal) * hemi * ao; col += m.col * m.sheen * hemi * ao * pow(1.0 - sat(dot(n, v)), 3.0);
      for (int i = 0; i < 4; i++) { vec3 L = S.lp[i] - p; float l2 = dot(L, L), R = S.lr[i]; col += light(m, n, v, L / sqrt(l2), S.lc[i] * R * R / (l2 + 0.1 * R * R), mix(ao, 1.0, 0.4), f0); }
      vec3 rf = reflect(rd, n);
      if (m.metal + m.glass > 0.01) { vec3 env = mix(sky(rf), hemi * 1.4, sat(m.rough * 1.3)); col += env * mix(f0, vec3(1), fr * (1.0 - m.rough)) * ao * max(m.metal, m.glass); }
      if (m.glass > 0.0) {  // interior: absorption by thickness, light carried from behind, fractured inner planes
        vec3 rr = refract(rd, n, 0.68); float th = 0.0, s = S.ao * 0.35; for (int i = 0; i < 4; i++) { th += sat(-md(p + rr * s) / (s * 0.6)) * 0.25; s *= 1.8; }
        vec3 fq = p / S.ao * 0.8 + rr * 1.5; vec3 vr = voronoi(fq); float pl = vr.z, ed = smoothstep(0.05, 0.0, vr.y);
        float face = pow(sat(dot(gn, S.keyDir) * 0.55 + 0.45), 3.0) * (0.45 + 0.9 * hash1(dot(floor(gn * 6.0 + 0.5), vec3(1, 17, 131)))) * mix(0.35, 1.0, sh), tr = pow(sat(dot(rr, S.rimDir) * 0.5 + 0.5), 5.0);
        vec3 in1 = mix(m.col, m.emi, sat(0.40 + th * 0.8)) * (0.16 + 0.35 * pl * pl * pl + 0.35 * ed) + m.col * 0.95 * face; in1 += m.col * S.rimCol * 0.16 * tr * mix(1.0, 0.45, th);
        in1 += m.col * lum(S.keyCol) * (0.42 * wear * (0.25 + face) + 0.22 * fr);
        col = mix(col, col * mix(0.08, 0.20, face) + in1, m.glass);
      } else col += m.emi;
      if (m.mirror > 0.0) { float k = m.mirror * mix(0.03, 1.0, fr); next = vec3(k); col *= 1.0 - k; if (b == BOUNCES - 1) { col += sky(rf) * k; next = vec3(0); } ro = p + gn * e * 4.0; }
      if (S.fog > 0.0) { float hh = S.fogY <= 0.0 ? 1.0 : exp(-max(0.0, mix(p.y, S.ro.y, 0.25) - S.fogTop) * S.fogY); fogAmt = 1.0 - exp(-(t + tt) * S.fog * hh); if (b == 0) geo.xyz = normalize(geo.xyz) * mix(length(geo.xyz), 0.2, sat(fogAmt * 1.6)); }
      rd = b == 0 && BOUNCES > 1 ? normalize(rf) : rd;
    }
    vec3 fd = b == 0 ? rd0 : rd; col = mix(col, S.fogCol + S.fogSun * pow(sat(dot(fd, S.keyDir) * 0.5 + 0.5), 8.0), fogAmt);
    acc += thr * col; thr *= next * (1.0 - fogAmt); if (b == 0) { depth = t; tt = t; } if (dot(thr, thr) < 1e-5) break;
  }
  vec3 col = acc;
#ifdef MEDIA
  { float a = 1.0, T = min(depth, MEDIA_RANGE.y) - MEDIA_RANGE.x, ds = max(T, 0.0) / float(MEDIA), t = MEDIA_RANGE.x + ds * jit; vec3 c = vec3(0); for (int i = 0; i < MEDIA; i++) { vec4 m = media(S.ro + rd0 * t); float k = 1.0 - exp(-m.a * ds); c += a * (m.rgb * k); a *= 1.0 - k; t += ds; if (a < 0.02) break; } col = col * a + c; }
#endif
#ifdef SHAFTS
  { float T = min(depth, SHAFT_FAR), ds = T / float(SHAFTS), s = 0.0; for (int i = 0; i < SHAFTS; i++) { vec3 q = S.ro + rd0 * (float(i) + jit) * ds; float r = 1.0, t = 0.05; for (int j = 0; j < 14; j++) { float h = md(q + S.keyDir * t); if (h < 0.01) { r = 0.0; break; } t += max(h, 0.06); if (t > SHADOW_MAX) break; } s += r * (0.55 + 0.9 * noise(q * 1.3)); }
    float mu = dot(rd0, S.keyDir), g = 0.55; col += S.keyCol * S.shafts * s * ds * 0.08 * (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * mu, 1.5); }
#endif
  float z = depth; fx(uv, S.ro, rd0, depth, col, z); if (z != depth) geo.w = -2.0;  // particles stay crisp but leave the depth map alone, or the parallax would tear
  o0 = vec4(clamp(col, 0.0, 60.0), depth); o1 = geo;
}
#endif
