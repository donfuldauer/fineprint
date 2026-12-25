// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Sunken Sanctum: a drowned nave where one shaft of day still finds the golden sun.
//@ focus 0.5 0.36 0.42
//@ exposure 1.0
//@ contrast 0.5
//@ gain 0.98 1.0 0.96
//@ lift 0.008 0.024 0.030
//@ inkCol 0.02 0.07 0.09
#define STEPS 200
#define STEPK 0.8
#define BOUNCES 2

const vec3 SUN = vec3(0.0, 3.05, -8.6);
void scene() {
  S.ro = vec3(0.45, 1.05, 5.4); S.ta = vec3(-0.03, 2.05, -6.0); S.focal = 2.20; S.far = 40.0;
  S.keyDir = normalize(vec3(-0.42, 1.0, 0.22)); S.keyCol = vec3(3.6, 2.9, 1.5); S.keySoft = 0.06; S.rimDir = normalize(vec3(0.5, 0.5, -0.7)); S.rimCol = vec3(0.35, 1.3, 1.3);
  S.skyCol = vec3(0.055, 0.15, 0.17); S.groundCol = vec3(0.03, 0.16, 0.15); S.ao = 0.4; S.fogCol = vec3(0.020, 0.105, 0.115); S.fog = 0.028;
  S.lp[0] = SUN + vec3(0, 0, 1.0); S.lc[0] = vec3(5.0, 3.2, 1.0); S.lr[0] = 1.1; S.lp[1] = vec3(0, 0.25, -6.8); S.lc[1] = vec3(0.5, 3.0, 2.6); S.lr[1] = 1.0; S.lp[2] = vec3(-1.2, 0.2, 1.0); S.lc[2] = vec3(0.1, 1.0, 0.95); S.lr[2] = 1.0;
}
vec3 sky(vec3 rd) { return mix(vec3(0.05, 0.14, 0.14), vec3(0.42, 0.46, 0.28), sat(rd.y * 1.6)) * (0.35 + 1.1 * smoothstep(0.3, 0.7, fbm(rd * vec3(26.0, 26.0, 9.0), 4))); }
// 0 water, 1 stone, 2 gold, 3 light, 4 leaves, 5 lotus, 6 pads, 7 vines
vec4 map(vec3 p) {
  vec4 r = O(p.y, 0.0); vec3 m = vec3(abs(p.x), p.yz);
  // colonnade
  if (p.z > -8.2 && p.z < 5.5) { float c = 2.7, id = clamp(round((p.z + 6.6) / c), 0.0, 3.0); vec3 q = vec3(m.x - 2.05, p.y + 0.6, p.z + 6.6 - id * c); float br = p.x > 0.0 && id == 2.0 ? 2.2 : 9.0; float d = column(q, 0.40, 4.2); d = max(d, p.y - br - 0.3 * noise(p * 4.0)); r = U(r, O(d, 1.0)); }
  // side walls with niches, roof beams, broken vault
  float d = 3.35 - m.x; { float zz = rep(p.z + 5.25, 2.7); d = max(d, -max(lancet2(vec2(zz, p.y - 0.2), 0.62, 1.7), m.x - 3.75)); } r = U(r, O(d, 1.0)); { float zz = rep(p.z + 6.6, 2.7); d = box(vec3(m.x - 2.05, p.y - 4.05, 0), vec3(0.42, 0.24, 9.0), 0.04); d = min(d, max(box(vec3(p.x, p.y - 4.50, zz), vec3(3.4, 0.24, 0.34), 0.04), -box(p - vec3(0.6, 4.5, -5.0), vec3(1.6, 1.0, 3.2), 0.0))); d = min(d, max(5.0 - p.y, -(length(p.xz - vec2(-0.6, -5.8)) - 2.3 - 0.9 * noise(p * 1.3)))); r = U(r, O(max(d, p.y - 5.6), 1.0)); if (p.y > 3.9) for (int i = 0; i < 3; i++) { float k = float(i); r = U(r, O(foliage(p - vec3(-0.9 + 1.0 * k, 4.72 - 0.10 * sin(k * 4.0), -8.0 + 0.5 * k), vec3(0.75, 0.34, 0.6), k * 4.0), 4.0)); } else r.x = min(r.x, 4.1 - p.y); }
  // altar wall
  r = U(r, O(max(box(p - vec3(0, 2.0, -9.6), vec3(4.0, 4.5, 0.5), 0.0), 0.0 - 1.0), 1.0)); for (int i = 0; i < 4; i++) { float k = float(i); r = U(r, O(box(p - vec3(0, 0.02 + 0.22 * k, -8.6), vec3(2.0 - 0.36 * k, 0.12, 1.75 - 0.38 * k), 0.03), 1.0)); } { float q = extrude(max(max(m.x - 1.75, p.y - 5.0), 0.8 - p.y), p.z + 9.0, 0.35); q = max(q, -max(roundArch2(p.xy - vec2(0, 0.6), 1.42, 2.45), -p.z - 9.0)); r = U(r, O(q, 1.0)); }
  // the sun
  { vec3 q = p - SUN; float R = length(q.xy); float id; vec2 k = polar(q.xy, 20.0, id); float L = mod(id + 20.0, 2.0) < 0.5 ? 0.42 : 0.24; d = max(max(abs(k.y) - 0.105 * (1.0 - (k.x - 0.78) / L), k.x - 0.78 - L), max(0.72 - k.x, abs(q.z) - 0.05)) * 0.8; d = min(d, max(abs(R - 0.72) - 0.055, abs(q.z) - 0.09)); d = min(d, max(R - 0.70, abs(q.z) - 0.035)); d = min(d, max(face((q - vec3(0, -0.02, 0.0)) / 0.46) * 0.46, -q.z)); d = min(d, limb(p, vec3(0, 0.8, -8.6), vec3(0, 2.3, -8.6), 0.16, 0.10)); d = min(d, frustum(p - vec3(0, 0.78, -8.6), 0.42, 0.16, 0.30)); r = U(r, O(d, 2.0)); r = U(r, O(eyes((q - vec3(0, -0.02, 0.01)) / 0.46) * 0.46, 3.0)); }
  // stepping stones, fallen capital, statue hand in the foreground
  for (int i = 0; i < 6; i++) { float k = float(i); vec3 o = vec3(0.42 * sin(k * 2.2 + 0.6), 0.0, 3.4 - 1.75 * k); r = U(r, O(gem(p - o, vec3(0.52, 0.10, 0.36), k + 2.0) * 0.9, 1.0)); }
  r = U(r, O(rock(p - vec3(1.75, 0.0, 1.0), vec3(0.65, 0.42, 0.6), 4.0), 1.0));
  // lotus and pads
  for (int i = 0; i < 5; i++) { float k = float(i); vec3 o = i == 0 ? vec3(-1.05, 0.03, 2.9) : i == 1 ? vec3(-1.55, 0.03, 0.9) : i == 2 ? vec3(1.15, 0.03, -0.4) : i == 3 ? vec3(-1.0, 0.03, -2.6) : vec3(0.95, 0.03, 1.9); vec3 q = p - o; if (length(q) < 0.6) { for (int l = 0; l < 2; l++) { float a = float(l), id; vec2 e = polar(rot(a * 0.4) * q.xz, 8.0, id); r = U(r, O(frond(vec3(e.x, q.y, e.y), vec3(0.03, 0.02, 0), vec3(0.17 - 0.06 * a, 0.03 + 0.03 * a, 0), vec3(0.24 - 0.10 * a, 0.17 + 0.07 * a, 0), 0.065, 0.0).x, 5.0)); } r = U(r, O(ball(q - vec3(0, 0.08, 0), 0.045), 3.0)); } else r.x = min(r.x, length(q) - 0.4); }
  { vec2 c = p.xz * 0.9, n = floor(c), h = hash22(n + 0.5); if (h.x > 0.52) { vec2 f = fract(c) - 0.5 - 0.3 * (h - 0.5); r = U(r, O(max(length(f) - 0.20 * h.y - 0.10, abs(p.y - 0.02) - 0.010) * 0.6, 6.0)); } else r.x = min(r.x, max(p.y, 0.12) + 0.05); }
  // hanging gardens
  if (p.y > 2.4) { d = 1e3; for (int i = 0; i < 6; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 o = vec3(s * (1.75 + 0.2 * sin(k * 3.0)), 4.42 - 0.1 * k, 2.2 - 2.0 * k); d = min(d, foliage(p - o, vec3(0.75, 0.32, 0.8), k * 2.0)); } r = U(r, O(d, 4.0)); } else r.x = min(r.x, 2.7 - p.y + 0.2);
  for (int i = 0; i < 9; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 o = vec3(s * (1.35 + 0.55 * hash1(k + 3.0)), 4.3, 2.6 - 1.05 * k); float L = 1.0 + 1.3 * hash1(k + 11.0); vec3 q = p - o; q.x += 0.05 * sin(q.y * 4.0 + k); float t = sat(-q.y / L); r = U(r, O(max(length(q.xz) - 0.020 - 0.045 * sat(sin(q.y * 26.0 + k)) * (1.0 - 0.7 * t), max(q.y, -q.y - L)) * 0.5, 7.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 0.0) return 0.012 * fbm2(warp2(p.xz, 1.2, 0.4) * vec2(2.0, 3.5), 5); if (id == 1.0) { float g = 0.0; if (p.z < -8.6 && p.y > 0.8) { float R = length(p.xy - SUN.xy); g = smoothstep(0.04, 0.0, abs(fract(R * 1.8) - 0.5) - 0.03); } return 0.030 * fbm(p * 5.0, 5) + 0.02 * bricks(vec2(p.z * 0.9 + p.x * 0.9, p.y * 1.8)).x * step(2.9, abs(p.x)) - 0.03 * g; }
  if (id == 4.0) return 0.06 * leaves(p, 7.0); return 0.004 * fbm(p * 20.0, 4);
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mWater(vec3(0.010, 0.085, 0.085)); float c = smoothstep(0.10, 0.0, voronoi2(warp2(p.xz * 1.4, 1.5, 0.35)).y); m.emi = vec3(0.02, 0.17, 0.155) * (0.4 + 0.6 * exp(-0.12 * sq(p.z + 5.0))) + vec3(0.05, 0.42, 0.36) * c * exp(-0.10 * sq(p.z + 4.5)); return m; }
  if (id == 1.0) { Mat m = coat(mStone(p, vec3(0.34, 0.33, 0.26), 1.6), p, n, vec3(0.09, 0.19, 0.06), 0.36); float w = smoothstep(1.3, 0.0, p.y); m.col = mix(m.col, vec3(0.05, 0.13, 0.11), w * 0.75); float c = smoothstep(0.10, 0.0, voronoi2(vec2(p.x + p.z, p.y + 0.5 * p.x) * 2.2).y); m.emi = vec3(0.02, 0.18, 0.15) * c * smoothstep(1.9, 0.0, p.y) * 0.8; return m; }
  if (id == 2.0) { Mat m = mGold(p); m.emi = vec3(0.16, 0.085, 0.018); return m; } if (id == 3.0) return mNeon(vec3(1.0, 0.80, 0.34), 3.2); if (id == 4.0) return mLeaf(p, vec3(0.03, 0.11, 0.04), vec3(0.16, 0.30, 0.06)); if (id == 5.0) { Mat m = mat(mix(vec3(0.95, 0.42, 0.50), vec3(1.0, 0.86, 0.80), smoothstep(0.02, 0.2, p.y)), 0.5); m.sss = 1.0; m.emi = vec3(0.14, 0.05, 0.05); return m; }
  Mat m = mLeaf(p, vec3(0.03, 0.12, 0.05), vec3(0.11, 0.25, 0.06)); return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  // the shaft of daylight
  float k = rays(uv, vec2(-0.55, 1.45), 0.42, 0.42, 6.0); col += vec3(0.62, 0.52, 0.24) * k * smoothstep(-0.35, 0.1, uv.y) * smoothstep(4.0, 9.0, t); col += halo(ro, rd, t, SUN + vec3(0, 0, 0.5), 1.0, vec3(0.30, 0.18, 0.05)); embers(uv, 4.0, 4.0, 0.0038, vec2(0.2, 1.0), vec3(1.4, 1.2, 0.55), 3.5, col, z);
}
