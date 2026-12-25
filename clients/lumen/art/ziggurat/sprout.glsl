// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Canopy Sprout: a newborn sprout greets its first sunrise from the end of a mossy bough.
//@ focus 0.5 0.42 0.36
//@ exposure 0.95
//@ contrast 0.45
#define STEPS 180
#define STEPK 0.8

void scene() {
  S.ro = vec3(-0.35, 0.42, 4.4); S.ta = vec3(0.02, 0.60, 0.0); S.focal = 3.55; S.far = 60.0;
  S.keyDir = normalize(vec3(-0.75, 0.55, 0.60)); S.keyCol = vec3(2.1, 1.6, 0.95); S.keySoft = 0.10; S.rimDir = normalize(vec3(0.65, 0.65, -0.80)); S.rimCol = vec3(4.2, 3.0, 1.0);
  S.skyCol = vec3(0.17, 0.26, 0.24); S.groundCol = vec3(0.10, 0.11, 0.04); S.ao = 0.14; S.fogCol = vec3(0.28, 0.32, 0.13); S.fog = 0.030;
}
vec3 sky(vec3 rd) {
  vec3 d = normalize(vec3(0.34, 0.16, -1.0)); float a = acos(clamp(dot(rd, d), -1.0, 1.0)); vec3 c = mix(vec3(0.62, 0.50, 0.17), vec3(0.030, 0.16, 0.13), smoothstep(0.0, 0.42, a)); c += vec3(0.8, 0.5, 0.12) * exp(-a * 9.0);
  for (int i = 0; i < 2; i++) { vec3 v = voronoi2(rd.xy * (7.0 + 5.0 * float(i)) + 5.0); c += vec3(0.35, 0.36, 0.08) * smoothstep(0.26, 0.22, v.x) * (0.6 + 0.4 * smoothstep(0.12, 0.22, v.x)) * step(0.55, v.z) * (v.z - 0.4) * exp(-a * 1.8); } return c;
}
// A sprout about 1 tall on y = 0, facing +z. sing opens the mouth, arm lifts the arms (0 down, 1 up).
// ids: 1 skin, 2 leaf, 3 eye, 4 mouth
vec4 sprout(vec3 p, float sing, float arm, float seed) {
  vec4 r = O(length(p - vec3(0, 0.65, 0)) - 0.95, 1.0); if (r.x > 0.25) return r; vec3 a = vec3(abs(p.x), p.yz);
  float d = smin(ellipsoid(p - vec3(0, 0.27, 0), vec3(0.215, 0.23, 0.205)), ellipsoid(p - vec3(0, 0.63, 0.01), vec3(0.315, 0.275, 0.285)), 0.14); d = smin(d, limb(p, vec3(0, 0.85, 0), vec3(0.01, 0.98, -0.01), 0.075, 0.022), 0.10);
  d = smin(d, limb(a, vec3(0.10, 0.12, 0.02), vec3(0.13, 0.02, 0.06), 0.075, 0.062), 0.05); d = smax(d, -ellipsoid(p - vec3(0, 0.505, 0.30), vec3(0.045 + 0.022 * sing, 0.012 + 0.058 * sing, 0.09)), 0.018);
  vec3 h = mix(vec3(0.33, 0.17, 0.12), vec3(0.42, 0.58, 0.08), arm); d = smin(d, tube(a, vec3(0.17, 0.33, 0.02), mix(vec3(0.30, 0.32, 0.03), vec3(0.36, 0.34, 0.03), arm), h, 0.045, 0.026), 0.05); r = O(d * 0.9, 1.0);
  r = U(r, O(ellipsoid(a - vec3(0.130, 0.635, 0.245), vec3(0.066, 0.080 - 0.030 * sing, 0.045)), 3.0)); r = U(r, O(ellipsoid(p - vec3(0, 0.505, 0.235), vec3(0.07, 0.075, 0.02)), 4.0));
  float l = 1e3; vec3 o = vec3(0.01, 0.97, -0.01); for (int i = 0; i < 3; i++) { float k = float(i) - 1.0, w = 0.10 * sin(seed * 3.0 + k * 2.0); vec3 e = i == 1 ? vec3(0.05 + w, 0.40, -0.06) : vec3(0.42 * k, 0.17 + w, 0.10); l = min(l, frond(p, o, o + vec3(e.x * 0.35, 0.22 + 0.05 * abs(k), e.z * 0.3), o + e, i == 1 ? 0.085 : 0.130, 0.0).x); }
  // leaf collar and mitten leaves
  { float id; vec2 k = polar(p.xz, 7.0, id); l = min(l, frond(vec3(k.x, p.y, k.y), vec3(0.13, 0.425, 0), vec3(0.27, 0.42, 0), vec3(0.31, 0.29 - 0.03 * hash1(id + 9.0), 0), 0.085, 0.0).x); vec3 u = normalize(h - vec3(0.30, 0.32, 0.03)); l = min(l, frond(a, h - u * 0.01, h + u * 0.07 + vec3(0.02, 0, 0.02), h + u * 0.15 + vec3(0.02, 0.0, 0.03), 0.045, 0.0).x); }
  return U(r, O(l - 0.003, 2.0));
}
Mat sproutMat(float id, vec3 p, float sing) {
  if (id == 2.0) { Mat m = mLeaf(p * 2.0, vec3(0.09, 0.26, 0.04), vec3(0.34, 0.50, 0.09)); m.sss = 1.0; m.bump = 0.3; return m; } if (id == 4.0) { Mat m = mat(vec3(0.10, 0.02, 0.015), 0.7); m.ink = 0.2; return m; }
  if (id == 3.0) { Mat m = mat(vec3(0.012, 0.010, 0.012), 0.08); m.bump = 0.0; m.ink = 0.2; vec2 e = vec2(p.x - sign(p.x) * 0.130, p.y - 0.635); m.emi = vec3(2.2) * smoothstep(0.022, 0.013, length(e - vec2(-0.020, 0.030 - 0.010 * sing))) + vec3(0.6) * smoothstep(0.012, 0.006, length(e - vec2(0.022, -0.022))) + vec3(0.16, 0.10, 0.02) * smoothstep(0.0, -0.05, e.y); return m; }
  vec3 c = mix(vec3(0.33, 0.44, 0.13), vec3(0.62, 0.62, 0.24), smoothstep(0.25, 0.75, p.y)); c = mix(c, vec3(0.24, 0.15, 0.07), smoothstep(0.22, 0.02, p.y)); c = mix(c, vec3(0.85, 0.34, 0.17), 0.65 * smoothstep(0.075, 0.02, length(vec2(abs(p.x) - 0.205, (p.y - 0.555) * 1.4))) * step(0.0, p.z)); c *= 0.80 + 0.35 * fbm(p * vec3(18.0, 5.0, 18.0), 3); Mat m = mSkin(c); m.sss = 0.9; m.bump = 0.6; return m;
}
vec3 Q(vec3 p) { p.xy = rot(-0.07) * p.xy; p.xz = rot(0.10) * p.xz; return p; }
// 5 wood, 6 moss, 7 big leaves, 8 far foliage
vec4 map(vec3 p) {
  vec3 w = warp(p, 2.2, 0.06); vec4 r = O(gnarl(w, vec3(-1.6, -0.62, -0.45), vec3(-0.4, -0.05, 0.05), vec3(0.75, -0.24, 0.10), 0.34, 0.17), 5.0); r = U(r, O(gnarl(w, vec3(0.35, -0.20, 0.08), vec3(0.8, -0.05, -0.1), vec3(1.15, 0.42, -0.35), 0.13, 0.05), 5.0)); r = SU(r, O((ellipsoid(p - vec3(-0.08, -0.09, 0.06), vec3(0.62, 0.125, 0.27)) - 0.05 * fbm(p * 9.0, 3) + 0.02) * 0.8, 6.0), 0.06);
  vec4 s = sprout(Q(p), 0.55, 1.0, 1.0); r = U(r, s);
  float l = 1e3; for (int i = 0; i < 6; i++) { float k = float(i); vec3 o = i < 3 ? vec3(0.80 + 0.13 * k, 0.05 + 0.15 * k, -0.15 - 0.08 * k) : vec3(-0.95 + 0.16 * (k - 3.0), -0.30 + 0.03 * k, 0.32); float a = i < 3 ? -0.5 + 0.9 * k : 2.6 - 0.75 * (k - 3.0); vec3 e = vec3(cos(a) * 0.42, 0.10 + sin(a) * 0.34, 0.12 + 0.1 * sin(k * 5.0)); l = min(l, frond(p, o, o + e * 0.5 + vec3(0, 0.12, 0), o + e, 0.12, 0.0).x); } r = U(r, O(l, 7.0));
  for (int i = 0; i < 5; i++) { float k = float(i); vec3 e = p - vec3(-0.62 + 0.09 * k, -0.07 + 0.02 * sin(k * 4.0), 0.16 + 0.04 * sin(k * 7.0)); float hh = 0.10 + 0.05 * hash1(k + 4.0); r = U(r, O(limb(e, vec3(0), vec3(0.01, hh, 0), 0.008, 0.006), 7.0)); r = U(r, O(ball(e - vec3(0.01, hh, 0), 0.019), 9.0)); }
  if (p.z < -1.5) { float d = 1e3; for (int i = 0; i < 6; i++) { float k = float(i), sd = i % 2 == 0 ? -1.0 : 1.0; d = min(d, foliage(p - vec3(sd * (1.7 + 0.35 * k), -0.9 + 0.55 * k, -4.0 - 1.0 * k), vec3(1.1, 0.7, 0.9), k * 3.0)); } r = U(r, O(d, 8.0)); } else r.x = min(r.x, p.z + 2.2);
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 5.0) return 0.03 * ridged(p * vec3(4, 9, 9), 4); if (id == 6.0) return 0.025 * fbm(p * 28.0, 4); if (id == 8.0) return 0.08 * leaves(p, 5.0); if (id == 1.0) return 0.006 * fbm(p * vec3(40, 12, 40), 3); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id < 4.5) return sproutMat(id, Q(p), 0.55); if (id == 5.0) return coat(mBark(p * 1.6, vec3(0.20, 0.13, 0.075)), p, n, vec3(0.13, 0.22, 0.05), 0.45); if (id == 6.0) { Mat m = mat(mix(vec3(0.06, 0.13, 0.025), vec3(0.24, 0.34, 0.07), fbm(p * 12.0, 4)), 0.95); m.sheen = 0.8; m.sss = 0.6; return m; }
  if (id == 7.0) { Mat m = mLeaf(p * 2.0, vec3(0.05, 0.17, 0.035), vec3(0.20, 0.38, 0.06)); m.sss = 1.0; return m; } if (id == 9.0) return mNeon(vec3(1.0, 0.68, 0.24), 1.6); return mLeaf(p, vec3(0.05, 0.11, 0.05), vec3(0.17, 0.24, 0.07));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += vec3(0.40, 0.27, 0.07) * rays(uv, vec2(1.05, 1.15), -0.75, 0.70, 3.0) * smoothstep(-0.8, 0.3, uv.y); embers(uv, 4.0, 3.5, 0.0045, vec2(-0.3, 1.0), vec3(1.6, 1.2, 0.35), 2.0, col, z); flakes(uv, 11.0, 2.0, 0.022, 1, vec3(0.62, 0.62, 0.14), vec3(0.24, 0.38, 0.06), 2.0, col, z);
}
