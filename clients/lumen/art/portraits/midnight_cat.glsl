// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Midnight Cat: a black cat with one green and one gold eye sits before a huge pale moon.
//@ focus 0.5 0.42 0.34
//@ exposure 1.0
//@ contrast 0.5
//@ vignette 0.7
//@ brush 0.8
#define STEPS 180
#define STEPK 0.8

// 1 world unit is about 1 uv unit at z = 0.
void scene() {
  S.ro = vec3(0, 0, 4); S.ta = vec3(0); S.focal = 4.0; S.far = 20.0;
  S.keyDir = normalize(vec3(-0.5, 0.55, 0.65)); S.keyCol = vec3(0.75, 0.80, 1.15); S.keySoft = 0.1;
  S.rimDir = normalize(vec3(0.65, 0.50, -0.55)); S.rimCol = vec3(3.6, 3.4, 5.0);
  S.skyCol = vec3(0.10, 0.09, 0.19); S.groundCol = vec3(0.07, 0.03, 0.09); S.ao = 0.08;
  S.lp[0] = vec3(-0.75, 0.55, -0.15); S.lc[0] = vec3(1.4, 1.5, 2.6); S.lr[0] = 0.5;
  S.lp[1] = vec3(0.15, -0.38, 0.75); S.lc[1] = vec3(0.35, 0.22, 0.14); S.lr[1] = 0.35;
}
vec3 sky(vec3 rd) {
  vec3 c = mix(vec3(0.060, 0.022, 0.135), vec3(0.006, 0.008, 0.040), smoothstep(-0.12, 0.22, rd.y));
  c += stars(rd, 0.5) * 0.6;
  vec3 md_ = normalize(vec3(0.0, 0.25, -4.0)); float a = acos(clamp(dot(rd, md_), -1.0, 1.0));
  c += vec3(0.22, 0.17, 0.36) * exp(-max(a - 0.115, 0.0) * 22.0);
  vec4 m = moonDisc(rd, md_, 0.121, vec3(0.90, 0.84, 0.72), 0.0); c = mix(c, m.rgb, m.a);
  vec4 cl = cirrus(rd * vec3(1, 1, 1), 5.0, 0.42, vec3(0.085, 0.045, 0.17), 2.0); c = mix(c, cl.rgb, cl.a * 0.7 * smoothstep(0.06, 0.0, rd.y));
  return c;
}
const vec3 HC = vec3(0.0, 0.13, 0.0);
vec3 eyeC(float s) { return HC + vec3(s * 0.130, 0.025, 0.232); }
// 1 fur, 2 ear inside, 3 eye, 4 nose, 5 ribbon, 6 silver, 7 whisker
vec4 map(vec3 p) {
  float bd = length(p - vec3(0, -0.25, 0)) - 1.05; if (bd > 0.2) return O(bd, 1.0);
  vec3 a = vec3(abs(p.x), p.yz), h = p - HC, ha = vec3(abs(h.x), h.yz);
  // skull, cheeks, muzzle
  float d = ellipsoid(h - vec3(0, 0.035, -0.02), vec3(0.305, 0.265, 0.25));
  d = smin(d, ellipsoid(ha - vec3(0.125, -0.085, 0.03), vec3(0.205, 0.145, 0.19)), 0.09);
  d = smin(d, ellipsoid(ha - vec3(0.052, -0.118, 0.205), vec3(0.078, 0.058, 0.068)), 0.035);
  d = smin(d, ellipsoid(h - vec3(0, -0.185, 0.17), vec3(0.07, 0.045, 0.06)), 0.03);
  d = smin(d, limb(h, vec3(0, 0.07, 0.19), vec3(0, -0.08, 0.255), 0.030, 0.030), 0.05);
  d = smax(d, -ellipsoid(ha - vec3(0.130, 0.025, 0.270), vec3(0.103, 0.083, 0.075)), 0.018);
  // cheek tufts
  d = smin(d, limb(ha, vec3(0.22, -0.08, 0.0), vec3(0.385, -0.165, -0.02), 0.075, 0.004), 0.05);
  d = smin(d, limb(ha, vec3(0.18, -0.13, 0.0), vec3(0.30, -0.255, -0.02), 0.070, 0.004), 0.05);
  // ears
  vec3 q = toLocal(ha, vec3(0.170, 0.190, -0.04), vec3(0.14, -0.05, 1.0), vec3(0.42, 1.0, 0.0));
  float t = sat(q.y / 0.29), w = 0.140 * (1.0 - pow(t, 1.35)) + 0.014;
  float ear = max(abs(q.x) - w, max(abs(q.z + 0.03 * sq(q.x / 0.12)) - 0.030 * (1.0 - 0.6 * t), max(q.y - 0.29, -q.y - 0.05))) * 0.7;
  float inner = max(abs(q.x) - w * 0.60 + 0.004, max(0.012 - q.z, max(q.y - 0.235, -q.y + 0.01)));
  ear = smax(ear, -inner, 0.012);
  d = smin(d, ear, 0.035);
  // neck, chest, shoulders
  d = smin(d, limb(p, vec3(0, -0.06, -0.08), vec3(0, -0.42, -0.08), 0.165, 0.215), 0.06);
  d = smin(d, ellipsoid(p - vec3(0, -0.70, -0.12), vec3(0.37, 0.43, 0.29)), 0.16);
  d = smin(d, limb(a, vec3(0.17, -0.62, 0.05), vec3(0.19, -1.15, 0.14), 0.13, 0.085), 0.07);
  d = smin(d, ellipsoid(a - vec3(0.30, -0.98, -0.20), vec3(0.23, 0.30, 0.28)), 0.10);
  d = smin(d, tube(p, vec3(0.28, -0.98, -0.1), vec3(0.75, -1.02, 0.0), vec3(0.58, -0.48, -0.12), 0.080, 0.045), 0.03);
  vec4 r = O(d * 0.85, 1.0);
  r = U(r, O(max(inner - 0.004, abs(q.z - 0.008) - 0.008) * 0.8, 2.0));
  // eyes
  r = U(r, O(ellipsoid(a - vec3(0.130, HC.y + 0.025, 0.205), vec3(0.098, 0.082, 0.050)), 3.0));
  // nose and mouth
  vec3 n = h - vec3(0, -0.085, 0.272); r = U(r, O(smin(ellipsoid(n, vec3(0.038, 0.020, 0.022)), ellipsoid(n - vec3(0, -0.016, -0.002), vec3(0.015, 0.018, 0.018)), 0.012), 4.0));
  // whiskers
  float wk = 1e3; for (int i = 0; i < 3; i++) { float k = float(i) - 1.0; vec3 o = vec3(0.075, -0.115 - 0.018 * k, 0.262); wk = min(wk, tube(ha, o, o + vec3(0.16, 0.02 - 0.035 * k, 0.03), o + vec3(0.33, -0.03 - 0.075 * k, -0.04), 0.0035, 0.0014)); }
  for (int i = 0; i < 2; i++) { float k = float(i); vec3 o = vec3(0.115 + 0.035 * k, 0.118 - 0.004 * k, 0.222 - 0.02 * k); wk = min(wk, tube(ha, o, o + vec3(0.03 + 0.04 * k, 0.085, 0.03), o + vec3(0.085 + 0.08 * k, 0.105, 0.01), 0.0025, 0.001)); }
  r = U(r, O(wk, 7.0));
  vec3 mo = ha - vec3(0, -0.118, 0.280);
  float mouth = min(limb(mo, vec3(0), vec3(0, -0.026, -0.002), 0.0045, 0.0045), tube(mo, vec3(0, -0.026, -0.002), vec3(0.020, -0.050, 0.002), vec3(0.055, -0.028, -0.020), 0.0045, 0.002));
  r = U(r, O(mouth, 4.0));
  // ribbon collar, bow and bell
  vec3 c = p - vec3(0, -0.215, -0.075); c.y -= 0.35 * c.z;
  float R = 0.197; float band = length(vec2(max(abs(length(c.xz * vec2(1, 1.02)) - R) - 0.008, 0.0), max(abs(c.y) - 0.028, 0.0))) - 0.008;
  r = U(r, O(band * 0.8, 5.0));
  vec3 b = p - vec3(0, -0.272, 0.160); float s = ball(b - vec3(0, -0.062, 0.012), 0.062);
  s = max(s, -box(b - vec3(0, -0.100, 0.07), vec3(0.046, 0.007, 0.05), 0.002));
  s = min(s, ball(b - vec3(0, -0.097, 0.072), 0.011)); s = min(s, torus((b - vec3(0, -0.062, 0.012)).xyz, 0.061, 0.0065));
  s = min(s, torus((b - vec3(0, 0.008, 0.0)).xzy.xzy.xzy, 0.022, 0.007));
  r = U(r, O(s * 0.8, 6.0));
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 1.0) { vec3 h = p - HC; vec3 dir = p.y > -0.12 ? normalize(vec3(h.x * 1.6, h.y - 0.02, 0.05)) : vec3(0, 1, 0); return 0.006 * strands(p, dir, 75.0); }
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 1.0) { Mat m = mat(vec3(0.010, 0.008, 0.017) * (0.8 + 0.5 * fbm(p * 22.0, 3)), 0.52); m.sheen = 1.3; m.sss = 0.15; m.bump = 0.8; m.ink = 0.35;
    vec3 h = p - HC; m.col += vec3(0.040, 0.030, 0.060) * smoothstep(0.15, 0.03, length((vec2(abs(h.x), h.y) - vec2(0.05, -0.12)) * vec2(1, 1.3))) * step(0.15, h.z); return m; }
  if (id == 2.0) { Mat m = mSkin(vec3(0.11, 0.035, 0.075)); m.sss = 0.8; return m; }
  if (id == 3.0) {
    float s = sign(p.x); vec3 e = p - eyeC(s); vec2 u = vec2(e.x * s, e.y) ; u = rot(-0.16) * u;
    vec2 q = vec2(u.x / 0.090, u.y / 0.070); float r = length(q);
    vec3 outer = s < 0.0 ? vec3(0.02, 0.28, 0.09) : vec3(0.42, 0.16, 0.005), inn = s < 0.0 ? vec3(0.45, 1.0, 0.16) : vec3(1.0, 0.70, 0.06);
    vec3 c = mix(inn, outer, smoothstep(0.25, 1.0, r)) * (0.9 + 0.35 * noise2(vec2(atan(q.y, q.x) * 9.0, 2.0)));
    float slit = smoothstep(1.05, 0.85, length(vec2(e.x / 0.022, e.y / 0.060)));
    c *= 1.0 - slit; c *= 1.0 - 0.88 * smoothstep(0.82, 1.02, r);
    Mat m = mat(c * 0.25, 0.1); m.bump = 0.0; m.ink = 0.15;
    m.emi = c * 1.25 * (0.75 + 0.35 * smoothstep(0.5, -0.8, q.y));
    m.emi += vec3(3.0) * smoothstep(0.017, 0.010, length(e.xy - vec2(-0.028, 0.026))) + vec3(0.9) * smoothstep(0.009, 0.004, length(e.xy - vec2(0.026, -0.024)));
    return m;
  }
  if (id == 4.0) { Mat m = mat(vec3(0.16, 0.055, 0.10), 0.35); m.ink = 0.2; return m; }
  if (id == 5.0) { Mat m = mCloth(p, vec3(0.20, 0.035, 0.55)); m.rough = 0.4; m.emi = vec3(0.022, 0.004, 0.065); return m; }
  if (id == 6.0) { Mat m = mSteel(p, vec3(0.80, 0.82, 0.90)); m.rough = 0.22; m.emi = vec3(0.06, 0.065, 0.08); return m; }
  Mat m = mat(vec3(0.28, 0.27, 0.38), 0.4); m.emi = vec3(0.05, 0.05, 0.085); m.ink = 0.0; return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, vec3(0.012, -0.31, 0.30), 0.045, vec3(0.5, 0.55, 0.75));
  embers(uv, 7.0, 2.0, 0.0035, vec2(0.2, 1.0), vec3(0.7, 0.6, 1.3), 2.0, col, z);
}
