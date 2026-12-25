// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Greenhollow: the lit doorway in the oldest tree of the wood.
//@ focus 0.5 0.42 0.42
//@ exposure 1.0
//@ contrast 0.6
//@ gain 0.99 1.0 0.90
//@ lift 0.010 0.022 0.018
//@ inkCol 0.03 0.07 0.05
#define STEPS 200
#define STEPK 0.8
#define SHAFTS 14
#define SHAFT_FAR 13.0
#define SHADOW_MAX 9.0

const vec3 T0 = vec3(0.0, 0.0, -3.6);
float floorH(vec2 q) { return 0.22 * fbm2(q * 0.6 + 2.0, 3) + 0.30 * smoothstep(1.0, 4.0, abs(q.x)) - 0.02 * max(q.y, 0.0) - 0.05; }
float trail(vec2 q) { return abs(q.x - 0.45 * sin((q.y + 2.0) * 0.75)) - 0.30 - 0.04 * (q.y + 2.0); }
void scene() {
  S.ro = vec3(0.0, 1.35, 5.4); S.ta = vec3(0.0, 2.12, -3.6); S.focal = 1.75; S.far = 40.0;
  S.keyDir = normalize(vec3(-0.62, 1.0, -0.48)); S.keyCol = vec3(3.2, 2.7, 1.1); S.keySoft = 0.10; S.rimDir = dirAz(115.0, 30.0); S.rimCol = vec3(0.22, 0.62, 0.55);
  S.skyCol = vec3(0.050, 0.120, 0.105); S.groundCol = vec3(0.022, 0.034, 0.018); S.ao = 0.5; S.fogCol = vec3(0.014, 0.052, 0.046); S.fogSun = vec3(0.07, 0.11, 0.035); S.fog = 0.045; S.fogY = 0.10; S.fogTop = 2.0; S.shafts = 0.018;
  S.lp[0] = T0 + vec3(0, 1.25, 0.5); S.lc[0] = vec3(4.2, 3.6, 0.95); S.lr[0] = 1.0; S.lp[1] = T0 + vec3(0.0, 0.7, 2.3); S.lc[1] = vec3(1.5, 1.35, 0.40); S.lr[1] = 1.2;
}
vec3 sky(vec3 rd) { vec3 c = mix(vec3(0.014, 0.060, 0.055), vec3(0.24, 0.36, 0.12), pow(sat(dot(rd, normalize(vec3(-0.35, 0.42, -1.0)))), 9.0)); return c * (0.55 + 0.9 * fbm(rd * 5.0, 5)); }
float trunk(vec3 q) {
  float bd = length(q.xz) - 3.4; if (bd > 0.5) return bd; vec3 w = warp(q, 0.7, 0.22); float a = atan(w.x, w.z), h = q.y; float R = 1.30 + 1.35 * exp(-h * 1.55) + 0.05 * h; float l = length(w.xz + vec2(0.10 * sin(h * 0.9), 0));
  float rib = 0.20 * sin(a * 6.0 + 0.7 * sin(h * 0.8) + 0.4) + 0.10 * sin(a * 13.0 - h * 0.6) + 0.05 * sin(a * 29.0 + h * 1.3); float d = l - R * (1.0 + rib * mix(1.0, 0.45, sat(h * 0.5)));
  d = smin(d, gnarl(w, vec3(-0.6, 3.1, 0.4), vec3(-2.0, 3.7, 0.8), vec3(-3.2, 5.2, 0.9), 0.58, 0.28), 0.5); d = smin(d, gnarl(w, vec3(0.6, 3.4, 0.2), vec3(1.9, 3.9, 0.5), vec3(3.2, 5.0, 0.6), 0.55, 0.25), 0.5);
  for (int i = 0; i < 6; i++) { float s = i % 2 == 0 ? -1.0 : 1.0, f = float(i / 2); d = smin(d, gnarl(w, vec3(s * (0.95 + 0.25 * f), 0.75 - 0.1 * f, 0.9 - 0.5 * f), vec3(s * (1.7 + 0.7 * f), 0.62, 1.6 - 0.9 * f), vec3(s * (1.75 + 1.1 * f), -0.12, 3.0 - 1.4 * f), 0.34, 0.12), 0.25); }
  vec3 e = q - vec3(0, 0.0, 1.5); e.x += 0.08 * sin(e.y * 3.0); float hole = lancet2(e.xy + vec2(0, 0.2), 0.50 + 0.05 * sin(e.y * 5.0), 1.15); d = smax(d, -max(hole, -e.z - 1.7), 0.16); return d * 0.7;
}
// 0 floor, 1 bark, 2 ferns, 3 foliage, 4 inner light, 5 stones, 6 far trunks, 7 mushrooms
vec4 map(vec3 p) {
  float g = floorH(p.xz); vec4 r = O((p.y - g - 0.05 * noise(p * 5.0)) * 0.75, 0.0); vec3 q = p - T0; r = SU(r, O(trunk(q), 1.0), 0.14); r = U(r, O(max(length(q.xy - vec2(0, 0.9)) - 1.25, abs(q.z + 0.25) - 0.05), 4.0));
  // steps to the door
  for (int i = 0; i < 4; i++) { float f = float(i); r = U(r, O(gem(q - vec3(0.08 * sin(f * 4.0), 0.30 - 0.11 * f, 1.55 + 0.42 * f), vec3(0.62 + 0.08 * f, 0.12, 0.30), f + 1.0) * 0.9, 5.0)); }
  // crown hanging into the top of the frame
  if (p.y > 2.4) { float d = 1e3; for (int i = 0; i < 7; i++) { float f = float(i); vec3 o = vec3(-3.4 + 1.15 * f, 5.0 + 0.55 * abs(f - 3.0) * -0.55 + 0.35 * sin(f * 3.0), -2.2 + 1.0 * sin(f * 5.0)); d = min(d, foliage(p - o, vec3(1.0, 0.62, 0.9), f * 3.0)); } r = U(r, O(d, 3.0)); } else r.x = min(r.x, 2.9 - p.y + 0.3);
  // wood fading into the mist
  { vec3 c = p; float x = rep(c.x + 1.2, 2.7), n = round((c.x + 1.2) / 2.7); float z = c.z + 9.0 + 2.6 * hash1(n + 20.0); float R = 0.26 + 0.22 * hash1(n + 8.0); r = U(r, O((length(vec2(x + 0.10 * sin(c.y * 0.8 + n), z)) - R - 0.5 * exp(-c.y * 1.8) * R) * 0.8, 6.0)); }
  // ferns and broad leaves in front
  for (int i = 0; i < 2; i++) { vec3 o = i == 0 ? vec3(-1.42, 0.02, 2.7) : vec3(1.55, 0.02, 2.3); vec3 e = p - o; if (length(e - vec3(0, 0.45, 0)) < 1.35) { float id; vec2 k = polar(e.xz, 9.0, id); float L = 0.85 + 0.35 * hash1(id + 5.0 * float(i)); r = U(r, vec4(frond(vec3(k.x, e.y, k.y), vec3(0.03, 0, 0), vec3(0.42 * L, 0.95 * L, 0), vec3(1.05 * L, 0.42 * L, 0), 0.21, 24.0).x, 2, 2, 0)); } else r.x = min(r.x, length(e - vec3(0, 0.45, 0)) - 1.1); }
  for (int i = 0; i < 6; i++) { float f = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 e = q - vec3(s * (0.86 + 0.10 * sin(f * 4.0)), 0.62 + 0.24 * f, 1.62 - 0.16 * f); r = U(r, O(max(ellipsoid(e, vec3(0.19, 0.10, 0.19) * (1.0 - 0.07 * f)), -e.y - 0.01) * 0.9, 7.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 1.0) return 0.09 * ridged(p * vec3(3.2, 0.9, 3.2), 5) + 0.02 * fbm(p * 11.0, 3); if (id == 3.0) return 0.07 * leaves(p, 5.0) + 0.03 * leaves(p, 11.0); if (id == 0.0) return 0.05 * fbm(p * 9.0, 4) + 0.02 * leaves(p, 13.0); return 0.02 * fbm(p * 8.0, 4);
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { float t = trail(p.xz); Mat m = mat(mix(vec3(0.17, 0.125, 0.075), vec3(0.055, 0.115, 0.036), smoothstep(-0.05, 0.25, t + 0.3 * (noise(p * 4.0) - 0.5))) * (0.6 + 0.8 * fbm(p * 6.0, 3)), 0.95); m.sheen = 0.6; m.sss = 0.4; return m; }
  if (id == 1.0) { Mat m = mBark(p * 0.6, vec3(0.20, 0.135, 0.080)); return coat(m, p, n, vec3(0.075, 0.150, 0.036), 0.46 - 0.04 * p.y); }
  if (id == 2.0) { Mat m = mLeaf(p, vec3(0.028, 0.095, 0.030), vec3(0.10, 0.23, 0.055)); m.bump = 0.0; return m; } if (id == 3.0) return mLeaf(p, vec3(0.025, 0.085, 0.025), vec3(0.12, 0.26, 0.05));
  if (id == 4.0) { float r = length(p.xy - vec2(0, 1.0)); Mat m = mNeon(mix(vec3(1.0, 0.86, 0.32), vec3(0.45, 0.62, 0.12), sat(r * 0.75)), mix(3.2, 0.9, sat(r))); return m; }
  if (id == 5.0) { Mat m = mStone(p, vec3(0.27, 0.27, 0.23), 3.0); return coat(m, p, n, vec3(0.12, 0.24, 0.05), 0.30); } if (id == 7.0) { Mat m = mat(vec3(0.85, 0.48, 0.16), 0.5); m.sss = 1.0; m.emi = vec3(0.75, 0.36, 0.08) * 0.8; return m; }
  return coat(mBark(p, vec3(0.10, 0.10, 0.075)), p, n, vec3(0.08, 0.16, 0.05), 0.35);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += vec3(0.29, 0.31, 0.11) * rays(uv, vec2(-0.95, 1.35), 0.55, 0.62, 2.0) * smoothstep(-0.75, 0.2, uv.y);
  col += halo(ro, rd, t, T0 + vec3(0, 1.1, 1.2), 0.75, vec3(0.42, 0.36, 0.09));
  for (int i = 0; i < 9; i++) { float f = float(i); vec3 q = vec3(-1.9 + 0.48 * f, 0.6 + 1.5 * hash1(f + 5.0), -1.6 + 3.0 * hash1(f + 11.0)); col += halo(ro, rd, t, q, 0.030, vec3(3.4, 3.4, 0.8)); }
  flakes(uv, 5.0, 2.6, 0.020, 1, vec3(0.42, 0.52, 0.10), vec3(0.16, 0.30, 0.05), 1.7, col, z);
}
