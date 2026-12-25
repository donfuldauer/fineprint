// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Duskfen: a drowned, gnarled tree hung with lanterns, violet dusk doubled in black water.
//@ focus 0.5 0.38 0.42
//@ exposure 0.95
//@ gain 1.0 0.95 0.98
//@ lift 0.022 0.012 0.036
//@ inkCol 0.08 0.03 0.12
#define STEPS 200
#define STEPK 0.8
#define BOUNCES 2

const vec3 L0 = vec3(-1.52, 2.35, -2.75), L1 = vec3(1.62, 2.02, -3.2), L2 = vec3(0.72, 2.72, -2.5);
void scene() {
  S.ro = vec3(0.0, 1.05, 6.0); S.ta = vec3(0.0, 2.05, -3.0); S.focal = 1.95; S.far = 70.0;
  S.keyDir = normalize(vec3(-0.32, 0.36, -1.0)); S.keyCol = vec3(2.1, 1.05, 1.75); S.keySoft = 0.08; S.rimDir = dirAz(70.0, 30.0); S.rimCol = vec3(0.42, 0.30, 0.85);
  S.skyCol = vec3(0.13, 0.09, 0.22); S.groundCol = vec3(0.05, 0.08, 0.08); S.ao = 0.4; S.fogCol = vec3(0.085, 0.045, 0.125); S.fogSun = vec3(0.20, 0.06, 0.08); S.fog = 0.026; S.fogY = 0.45; S.fogTop = 0.5;
  S.lp[0] = L0; S.lc[0] = vec3(4.4, 2.2, 0.55); S.lr[0] = 0.55; S.lp[1] = L1; S.lc[1] = S.lc[0]; S.lr[1] = 0.55; S.lp[2] = L2; S.lc[2] = S.lc[0]; S.lr[2] = 0.45; S.lp[3] = vec3(0.1, 0.35, -1.7); S.lc[3] = vec3(0.5, 2.2, 0.9); S.lr[3] = 0.7;
}
vec3 sky(vec3 rd) {
  vec3 c = skyGrad(rd, vec3(0.010, 0.008, 0.040), vec3(0.30, 0.085, 0.17), vec3(0.05, 0.02, 0.06), 0.20) + stars(rd, 0.35) * smoothstep(0.22, 0.5, rd.y); vec3 d = normalize(vec3(0.075, 0.36, -1.0));
  vec4 m = moonDisc(rd, d, 0.175, vec3(1.15, 0.92, 1.05), 0.80); c += m.rgb * m.a * smoothstep(0.02, 0.2, lum(m.rgb)); c += vec3(0.12, 0.05, 0.15) * exp(-5.0 * acos(clamp(dot(rd, d), -1.0, 1.0)));
  vec4 k = cirrus(rd, 1.5, 0.60, vec3(0.24, 0.055, 0.14), 6.0); c = mix(c, k.rgb, k.a * 0.55); k = cumulus(rd, S.keyDir, 2.0, 0.40, vec3(0.30, 0.09, 0.17), vec3(0.018, 0.010, 0.042), 4.4); return mix(c, k.rgb, k.a * 0.85);
}
float tree(vec3 p) {
  vec3 q = p - vec3(0, 0, -3.0); float bd = length(q - vec3(0, 2.4, 0)) - 3.4; if (bd > 0.5) return bd; vec3 w = warp(q, 1.6, 0.13);
  float d = gnarl(w, vec3(0.15, -0.3, 0), vec3(-0.75, 1.0, 0.1), vec3(0.12, 2.1, 0), 0.60, 0.34); d = smin(d, gnarl(w, vec3(0.12, 2.05, 0), vec3(0.42, 2.7, 0), vec3(-0.15, 3.35, -0.1), 0.34, 0.14), 0.16);
  d = smin(d, gnarl(w, vec3(0.0, 1.85, 0), vec3(-0.75, 2.75, 0.1), vec3(-1.75, 2.72, 0.25), 0.26, 0.055), 0.14); d = smin(d, gnarl(w, vec3(0.15, 2.0, 0), vec3(0.95, 2.25, -0.1), vec3(1.85, 2.55, -0.2), 0.24, 0.055), 0.14);
  d = smin(d, gnarl(w, vec3(0.22, 2.6, 0), vec3(0.7, 3.2, 0.2), vec3(1.05, 3.05, 0.5), 0.14, 0.04), 0.08); d = smin(d, gnarl(w, vec3(-0.95, 2.72, 0.12), vec3(-1.2, 3.2, 0.1), vec3(-1.05, 3.75, 0.0), 0.10, 0.03), 0.06);
  for (int i = 0; i < 7; i++) { float a = float(i) * 0.9 + 0.35, R = 1.5 + 0.7 * hash1(float(i) + 2.0); vec3 e = vec3(cos(a), 0, sin(a)); d = smin(d, gnarl(w, vec3(0.13, 0.62, 0) + e * 0.25, e * 0.75 * R + vec3(0, 0.55, 0), e * R + vec3(0, -0.35, 0), 0.22, 0.09), 0.14); }
  vec3 f[4]; f[0] = vec3(-1.70, 2.72, 0.25); f[1] = vec3(1.78, 2.52, -0.2); f[2] = vec3(-0.15, 3.25, -0.1); f[3] = vec3(-1.05, 3.65, 0.0); float an[4]; an[0] = 1.05; an[1] = -0.95; an[2] = -0.12; an[3] = 0.35;
  for (int i = 0; i < 4; i++) { vec3 b = w - f[i]; b.xy = rot(-an[i]) * b.xy; if (length(b - vec3(0, 0.5, 0)) < 1.1) d = min(d, branches(warp(b, 2.4, 0.07), 0.40, 0.050, 0.55, 5)); } return d;
}
// 0 water, 1 wood, 2 lantern frame, 3 lamp, 4 moss, 5 reeds, 6 far ruins, 7 pads
vec4 map(vec3 p) {
  vec4 r = O(p.y - 0.012 * sin(p.x * 2.0 + p.z * 3.0), 0.0); r = U(r, O(tree(p), 1.0));
  vec3 q = p - vec3(0.1, -0.42, -3.0); r = SU(r, O((ellipsoid(q, vec3(1.7, 0.72, 1.2)) - 0.18 * (fbm(q * 2.2, 3) - 0.4)) * 0.7, 4.0), 0.02);
  for (int i = 0; i < 3; i++) { vec3 o = i == 0 ? L0 : i == 1 ? L1 : L2; vec3 e = p - o - vec3(0, 0.22, 0); if (length(e + vec3(0, 0.2, 0)) < 0.6) { vec2 l = lantern(e, 0.215); r = U(r, O(l.x, 2.0 + l.y)); } else r = U(r, O(length(e + vec3(0, 0.2, 0)) - 0.4, 2.0)); r = U(r, O(seg(p, o + vec3(0, 0.2, 0), o + vec3(0.02, i == 2 ? 0.35 : 0.50, 0)) - 0.009, 2.0)); }
  // moss beards under the boughs
  { vec3 b = p - vec3(0, 0, -2.85); float x = abs(b.x); if (x < 2.0 && b.y > 1.2 && b.y < 3.0 && abs(b.z) < 0.6) { float c = 0.105, id = floor(b.x / c); vec2 h = hash22(vec2(id, 3.0) + 0.5); float top = 2.62 - 0.05 * x + (x < 0.5 ? -9.0 : 0.0), len = 0.25 + 0.75 * h.x * h.x; vec3 e = vec3((fract(b.x / c) - 0.5) * c + 0.02 * sin(b.y * 6.0 + id), b.y - top, b.z - 0.25 * (h.y - 0.5)); float t = sat(-e.y / len); r = U(r, O(max(length(vec2(e.x, e.z)) - 0.026 * (1.0 - t * 0.9) * (0.7 + 0.5 * noise(vec3(id, b.y * 14.0, 1))), max(e.y, -e.y - len)) * 0.6, 4.0)); } }
  // reeds left and right in front
  if (p.z > 0.2 && p.z < 4.6 && p.y < 2.2) { float side = smoothstep(0.55, 1.1, abs(p.x) - 0.16 * (4.2 - p.z)); float h = 1.25 * side * (0.6 + 0.6 * noise(p.xzz * 1.3)); if (h > 0.1) { vec2 b = blades(p, h, 0.17, vec2(-0.25 * sign(p.x), 0.0), 0.030, 5.0); r = U(r, O(b.x, 5.0)); } }
  // drowned gate and dead trunks in the mist
  { vec3 g = p - vec3(-3.3, -0.4, -11.0); float d = extrude(max(-lancet2(g.xy, 0.75, 1.9), max(abs(g.x) - 1.15, g.y - 3.7 - 0.5 * noise(g * 1.5))), g.z, 0.28); g = p - vec3(3.6, -0.2, -9.5); d = min(d, gnarl(g, vec3(0), vec3(0.3, 1.6, 0), vec3(-0.1, 3.4, 0), 0.30, 0.10)); vec3 b = g - vec3(-0.1, 3.0, 0); if (length(b) < 2.0) d = min(d, branches(warp(b, 1.4, 0.12), 0.6, 0.085, 0.6, 5)); r = U(r, O(d * 0.9, 6.0)); }
  { vec2 c = p.xz * 1.15, n = floor(c), h = hash22(n + 0.5); if (h.x > 0.55 && p.z > -1.6) { vec2 f = fract(c) - 0.5 - 0.3 * (h - 0.5); float l = length(f); r = U(r, O((max(length(vec2(l - 0.0, 0)) - 0.24 * h.y - 0.08, abs(p.y - 0.03) - 0.012)) * 0.6, 7.0)); } else r.x = min(r.x, max(p.y, 0.12) + 0.05); }
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 0.0) return 0.010 * fbm2(warp2(p.xz, 1.0, 0.4) * vec2(1.2, 4.0), 5);
  if (id == 1.0) return 0.035 * ridged(p * vec3(5.0, 2.0, 5.0), 4); if (id == 4.0) return 0.04 * fbm(p * 12.0, 4); return 0.01 * fbm(p * 9.0, 4);
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mWater(vec3(0.010, 0.012, 0.022)); m.emi = vec3(0.10, 0.62, 0.26) * 0.55 * smoothstep(0.60, 0.80, ridged2(warp2(p.xz * vec2(0.7, 1.6), 1.0, 0.6), 4)) * exp(-0.55 * length(p.xz - vec2(0.1, -1.7))); return m; }
  if (id == 1.0) { Mat m = mBark(p, vec3(0.105, 0.075, 0.095)); return coat(m, p, n, vec3(0.085, 0.135, 0.055), 0.30); }
  if (id == 2.0) { Mat m = mSteel(p, vec3(0.20, 0.13, 0.08)); return m; } if (id == 3.0) return mNeon(vec3(1.0, 0.55, 0.14), 4.5);
  if (id == 4.0) { Mat m = mat(mix(vec3(0.05, 0.075, 0.045), vec3(0.15, 0.20, 0.085), fbm(p * 7.0, 3)), 0.95); m.sss = 0.8; m.sheen = 0.6; return m; }
  if (id == 5.0) { Mat m = mat(mix(vec3(0.035, 0.04, 0.03), vec3(0.22, 0.17, 0.10), sat(p.y)), 0.7); m.sss = 0.8; m.bump = 0.0; m.ink = 0.4; return m; }
  if (id == 7.0) { Mat m = mat(vec3(0.05, 0.13, 0.07), 0.35); m.sss = 0.5; return m; } return mStone(p, vec3(0.12, 0.09, 0.13), 2.0);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 w = vec3(0.60, 0.28, 0.06); col += halo(ro, rd, t, L0, 0.34, w) + halo(ro, rd, t, L1, 0.34, w) + halo(ro, rd, t, L2, 0.28, w);
  for (int i = 0; i < 6; i++) { float f = float(i); vec3 q = vec3(-2.1 + 0.85 * f, 0.45 + 0.55 * hash1(f + 5.0), -2.0 + 1.6 * hash1(f + 11.0)); col += halo(ro, rd, t, q, 0.065, vec3(0.8, 3.2, 1.3)); }
  for (int i = 0; i < 4; i++) { float f = float(i), Z = 2.0 - 3.2 * f, s = (Z - ro.z) / rd.z; vec3 h = ro + rd * s; if (t > s) { float m = fbm(vec3(h.x * 0.45 + f * 7.0, h.y * 1.5, f), 5); col = mix(col, vec3(0.13, 0.085, 0.17), 0.50 * smoothstep(0.36, 0.7, m) * smoothstep(1.1, 0.0, h.y) * smoothstep(-0.05, 0.1, h.y) * (0.4 + 0.2 * f)); } }
}
