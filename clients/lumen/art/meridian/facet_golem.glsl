// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Facet Golem: a hulk of cut void-glass with one warm coal for a heart.
//@ focus 0.5 0.38 0.44
//@ exposure 1.05
//@ contrast 0.45
#define STEPS 190
#define BOUNCES 2

const vec3 HEART = vec3(0.02, 2.16, 0.60);
void scene() {
  S.ro = vec3(-0.6, 0.85, 7.7); S.ta = vec3(0.03, 1.72, 0.0); S.focal = 2.15; S.far = 60.0;
  S.keyDir = dirAz(-62.0, 50.0); S.keyCol = vec3(2.3, 2.7, 3.2); S.keySoft = 0.06; S.rimDir = dirAz(140.0, 24.0); S.rimCol = vec3(2.2, 0.55, 2.4);
  S.skyCol = vec3(0.12, 0.20, 0.42); S.groundCol = vec3(0.12, 0.05, 0.22); S.ao = 0.40; S.fogCol = vec3(0.045, 0.030, 0.13); S.fogSun = vec3(0.0); S.fog = 0.020;
  S.lp[0] = HEART + vec3(0, 0.0, 0.25); S.lc[0] = vec3(6.5, 2.7, 0.7); S.lr[0] = 0.42; S.lp[1] = vec3(0.0, 0.1, 1.6); S.lc[1] = vec3(0.15, 0.7, 1.1); S.lr[1] = 1.0;
}
vec3 sky(vec3 rd) {
  vec3 c = vec3(0.007, 0.006, 0.030) + nebula(rd, vec3(0.13, 0.045, 0.30), vec3(0.015, 0.16, 0.27), vec3(0.42, 0.18, 0.55), 5.0) * 0.55 + stars(rd, 0.9); vec3 d = normalize(vec3(0.30, 0.34, -1.0)); float r = acos(clamp(dot(rd, d), -1.0, 1.0));
  c = mix(c, vec3(0.004, 0.003, 0.012), smoothstep(0.172, 0.166, r)); vec3 q = toLocal(rd, vec3(0), d, vec3(0, 1, 0)); float lim = 0.55 + 0.45 * sin(atan(q.y, q.x) - 0.6); c += vec3(0.85, 0.75, 1.5) * (exp(-abs(r - 0.171) * 95.0) * 1.7 * lim + 0.16 * exp(-max(r - 0.17, 0.0) * 9.0) * step(0.166, r)); return c;
}
// 0 pale glass, 1 heart, 2 floor, 3 dark glass, 4 joints of light, 5 drifting stone
vec4 golem(vec3 p) {
  p.xz = rot(-0.28) * p.xz; vec3 m = vec3(abs(p.x), p.yz); float d, k = 1e3, g = 1e3;
  vec3 q = p - vec3(0, 2.14, 0.0); q.yz = rot(-0.18) * q.yz; d = gem(q, vec3(0.92, 0.66, 0.56), 4.0); d = max(d, 0.31 - length((p - HEART) * vec3(1.0, 0.8, 0.9)) + 0.05 * sin(atan(p.y - HEART.y, p.x - HEART.x) * 7.0));
  d = min(d, gem(m - vec3(0.42, 2.66, 0.06), vec3(0.40, 0.26, 0.36), 7.0)); k = min(k, gem(p - vec3(0, 1.42, 0.08), vec3(0.46, 0.34, 0.38), 3.0)); d = min(d, gem(p - vec3(0, 1.08, 0.06), vec3(0.52, 0.27, 0.40), 9.0));
  q = p - vec3(-1.12, 2.46, 0.0); d = min(d, gem(q, vec3(0.54, 0.50, 0.50), 2.0)); q = p - vec3(1.12, 2.50, 0.05); d = min(d, gem(q, vec3(0.54, 0.50, 0.50), 5.0));
  // hanging arm
  k = min(k, gem(p - vec3(-1.40, 1.86, 0.10), vec3(0.27, 0.42, 0.29), 1.0)); d = min(d, gem(p - vec3(-1.50, 1.16, 0.32), vec3(0.42, 0.58, 0.44), 6.0)); k = min(k, gem(p - vec3(-1.46, 0.50, 0.50), vec3(0.42, 0.36, 0.42), 8.0)); for (int i = 0; i < 3; i++) k = min(k, gem(p - vec3(-1.68 + 0.22 * float(i), 0.26, 0.76), vec3(0.13, 0.25, 0.17), float(i)));
  // raised fist
  k = min(k, gem(p - vec3(1.52, 1.98, 0.32), vec3(0.28, 0.42, 0.32), 3.5)); q = p - vec3(1.42, 1.98, 1.02); q.yz = rot(0.75) * q.yz; d = min(d, gem(q, vec3(0.38, 0.42, 0.56), 7.5)); q = p - vec3(1.22, 2.52, 1.42); d = min(d, gem(q, vec3(0.36, 0.34, 0.34), 2.5)); for (int i = 0; i < 4; i++) k = min(k, gem(q - vec3(-0.27 + 0.18 * float(i), 0.10, 0.30), vec3(0.105, 0.22, 0.13), float(i) + 4.0));
  // legs
  k = min(k, gem(m - vec3(0.46, 0.78, 0.06), vec3(0.33, 0.40, 0.36), 4.5)); d = min(d, gem(m - vec3(0.60, 0.28, 0.14), vec3(0.42, 0.40, 0.50), 6.5));
  // head: a brow, a jaw, a slit
  q = p - vec3(0.0, 2.80, 0.56); q.yz = rot(-0.12) * q.yz; float h = gem(q, vec3(0.30, 0.31, 0.32), 1.5); h = max(h, -box(vec3(abs(q.x) - 0.12, q.y - 0.01 - 0.25 * (abs(q.x) - 0.1), q.z - 0.3), vec3(0.105, 0.030, 0.25), 0.0)); h = min(h, gem(q - vec3(0, 0.17, 0.12), vec3(0.30, 0.10, 0.24), 3.0)); d = min(d, h); g = min(g, box(q - vec3(0, 0.0, 0.10), vec3(0.20, 0.045, 0.10), 0.0));
  // crown of shards on the back and shoulders
  vec3 c = p - vec3(-1.15, 2.72, -0.10); c.xy = rot(-0.42) * c.xy; if (length(c) < 1.4) d = min(d, crystals(c, 0.16, 0.85, 6, 1.0)); c = p - vec3(1.18, 2.78, -0.10); c.xy = rot(0.40) * c.xy; if (length(c) < 1.3) d = min(d, crystals(c, 0.14, 0.68, 6, 2.0)); c = p - vec3(0.0, 2.72, -0.35); if (length(c) < 1.4) k = min(k, crystals(c, 0.17, 0.95, 7, 3.0));
  g = min(g, ball(p - vec3(-1.40, 2.14, 0.06), 0.20)); g = min(g, ball(p - vec3(1.42, 2.20, 0.18), 0.20)); g = min(g, ball(p - vec3(-1.47, 1.50, 0.22), 0.18)); g = min(g, ball(p - vec3(1.50, 1.82, 0.64), 0.17)); g = min(g, ball(p - vec3(0, 1.66, 0.06), 0.30)); g = min(g, ball(m - vec3(0.50, 0.52, 0.10), 0.20));
  vec4 r = U(O(d, 0.0), O(k, 3.0)); r = U(r, O(g, 4.0)); return U(r, O(gem(p - HEART + vec3(0, 0, 0.10), vec3(0.20, 0.24, 0.18), 2.0), 1.0));
}
vec4 map(vec3 p) {
  float bd = box(p - vec3(0, 1.95, 0.2), vec3(2.0, 2.05, 1.95), 0.0); vec4 r = bd > 0.5 ? O(bd, 0.0) : golem(p);
  // cracked glass floor
  { vec3 v = voronoi2(p.xz * 0.75 + 2.0); float h = -0.03 - 0.09 * v.z - 0.04 * smoothstep(0.05, 0.0, v.y); float f = (p.y - h) * 0.7; f = max(f, length(p.xz * vec2(0.8, 1.0)) - 6.6 - 0.8 * noise(p * 1.5)); r = U(r, O(f, 2.0)); }
  for (int i = 0; i < 6; i++) { float f = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 q = p - vec3(s * (1.9 + 0.5 * hash1(f + 2.0)), 0.0, -1.0 + 0.75 * f * 0.6 - 0.8 * hash1(f + 9.0)); if (length(q - vec3(0, 0.5, 0)) < 1.4) r = U(r, O(crystals(q, 0.15 + 0.07 * hash1(f), 0.65 + 0.7 * hash1(f + 4.0), 6, f), i % 3 == 0 ? 3.0 : 0.0)); else r.x = min(r.x, length(q - vec3(0, 0.5, 0)) - 1.2); }
  // drifting monoliths
  for (int i = 0; i < 8; i++) { float f = float(i); vec3 h = hash33(vec3(f, 3, 5) + 0.5), o = vec3((h.x - 0.5) * 11.0, 0.6 + 5.0 * h.y, -5.0 - 5.0 * h.z), q = p - o; q.xy = rot(f) * q.xy; q.xz = rot(f * 2.0) * q.xz; r = U(r, O(gem(q, vec3(0.22, 0.75, 0.25) * (0.5 + h.z), f), 5.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 2.0) return 0.02 * voronoi2(p.xz * 3.0).z + 0.01 * fbm(p * 6.0, 3); return 0.035 * voronoi(p * 2.6).z + 0.008 * fbm(p * 14.0, 3); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mCrystal(vec3(0.012, 0.045, 0.17), vec3(0.10, 0.42, 0.62)); m.ink = 0.7; return m; }
  if (id == 3.0) { Mat m = mCrystal(vec3(0.030, 0.010, 0.10), vec3(0.24, 0.10, 0.52)); m.ink = 0.7; return m; }
  if (id == 1.0) return mNeon(vec3(1.0, 0.42, 0.10), 3.2); if (id == 4.0) return mNeon(vec3(1.0, 0.42, 0.12), 2.6);
  if (id == 2.0) { float v = voronoi2(p.xz * 0.75 + 2.0).y; Mat m = mWater(vec3(0.020, 0.022, 0.070)); m.emi = vec3(0.10, 0.55, 0.95) * 0.9 * smoothstep(0.06, 0.0, v) * smoothstep(4.2, 0.6, length(p.xz)); m.mirror = 0.9; m.bump = 0.6; return m; }
  Mat m = mCrystal(vec3(0.018, 0.018, 0.075), vec3(0.16, 0.16, 0.42)); return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 h = HEART; h.xz = rot(0.28) * h.xz; col += halo(ro, rd, t, h + vec3(0, 0, 0.25), 0.34, vec3(0.40, 0.13, 0.02)); col += haloLine(ro, rd, t, vec3(-2.5, 0.0, 0.0), vec3(2.5, 0.0, 0.0), 0.5, vec3(0.01, 0.045, 0.08));
  flakes(uv, 2.0, 2.3, 0.032, 2, vec3(0.35, 0.80, 1.15), vec3(0.20, 0.12, 0.55), 2.6, col, z); embers(uv, 3.0, 4.0, 0.0034, vec2(0.2, 1.0), vec3(0.65, 0.80, 1.6), 3.0, col, z);
}
