// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Signal Thief: a hooded thief pinches a ribbon of pure signal out of the night air.
//@ focus 0.5 0.36 0.40
//@ exposure 1.05
//@ contrast 0.45
#define STEPS 180
#define STEPK 0.75
// Painted city: four rows of towers with windows and neon signs, by view direction.
vec3 skyline(vec3 rd, vec3 zen, vec3 haze, vec3 A, vec3 B, float tall, float seed) {
  float a = atan(rd.x, -rd.z), y = rd.y / length(rd.xz); vec3 c = mix(haze, zen, smoothstep(-0.05, 0.75, y)); c *= 0.65 + 0.8 * fbm(vec3(a * 3.0, y * 5.0, seed), 5);
  for (int i = 0; i < 4; i++) {
    float f = float(i), k = mix(13.0, 4.2, f / 3.0), u = a * k + seed + f * 3.7, n = floor(u), x = fract(u) - 0.5; vec2 h = hash22(vec2(n + 50.0, f + seed) + 0.5); float H = tall * (0.22 + 0.78 * h.x), w = 0.36 + 0.13 * h.y;
    if (y > H * 0.88) w *= 0.62; if (y > H) w = 0.012 * k * 0.3; float m = step(abs(x), w) * step(y, y > H ? 0.0 : H); m = max(m, step(abs(x - 0.12), 0.0022 * k) * step(y, H + 0.10 * h.y)); if (m < 0.5) continue;
    vec3 b = mix(haze * 0.42, zen * 0.35 + haze * 0.05, f / 3.0) * (0.6 + 0.5 * h.y); b += haze * 0.55 * exp(-max(y + 0.05, 0.0) * 5.5) * (1.0 - 0.2 * f); b *= 0.75 + 0.5 * step(0.0, x);
    float ws = mix(0.0048, 0.0085, f / 3.0); vec2 q = vec2(x / k, y); vec3 wc = mix(vec3(1.0, 0.55, 0.22), A, step(0.55, fract(h.x * 9.0))); b += wc * windows(q / vec2(ws, ws * 1.6), 0.10 + 0.55 * smoothstep(0.5, 0.75, noise2(floor(q / vec2(ws * 3.0, ws * 1.6)) * vec2(0.6, 0.23) + n * 5.0 + 40.0)), n + f * 9.0) * mix(0.08, 0.19, f / 3.0);
    if (fract(h.y * 7.0) > 0.45) { vec2 s = q - vec2((h.y - 0.5) * 0.4 / k, H * 0.55); float sw = ws * 1.9, sh = ws * (7.0 + 9.0 * h.x), d = box2(s, vec2(sw, sh)); vec2 g = floor(s / (sw * 0.40)); float gl = step(0.42, hash2(g + n * 7.0 + 90.5)) * step(0.16, abs(rep(s.y, sw * 2.4)) / (sw * 1.2)); vec3 sc = fract(h.x * 13.0) > 0.5 ? A : B; b = mix(b, sc * (0.08 + 0.85 * gl), step(d, 0.0)); b += sc * 0.14 * exp(-max(d, 0.0) / (ws * 1.6)); }
    c = b;
  }
  return c;
}
const vec3 PINCH = vec3(0.400, 1.66, 0.55);
void scene() {
  S.ro = vec3(-0.22, 1.50, 3.05); S.ta = vec3(0.03, 1.56, 0.1); S.focal = 3.1; S.far = 60.0; S.keyDir = dirAz(62.0, 18.0); S.keyCol = vec3(0.5, 2.0, 2.6); S.rimDir = dirAz(-150.0, 30.0); S.rimCol = vec3(4.2, 0.55, 2.3);
  S.skyCol = vec3(0.045, 0.06, 0.17); S.groundCol = vec3(0.08, 0.02, 0.10); S.ao = 0.10; S.fogCol = vec3(0.02, 0.02, 0.07); S.lp[0] = PINCH + vec3(-0.02, 0.02, 0.10); S.lc[0] = vec3(1.0, 6.0, 7.0); S.lr[0] = 0.24; S.lp[1] = vec3(-0.55, 1.35, 0.55); S.lc[1] = vec3(3.2, 0.4, 2.2); S.lr[1] = 0.22;
}
vec3 sky(vec3 rd) {
  vec3 c = skyline(rd, vec3(0.006, 0.012, 0.050), vec3(0.030, 0.050, 0.17), vec3(0.10, 0.60, 1.0), vec3(1.0, 0.15, 0.60), 0.30, 21.0);
  // broadcast rings from a mast
  vec2 q = vec2(rd.x, rd.y) / -rd.z; vec2 e = q - vec2(-0.18, 0.21); float r = length(e); if (rd.z < 0.0) { c += vec3(0.06, 0.40, 0.75) * 0.55 * smoothstep(0.004, 0.0, abs(rep(r - 0.03, 0.055)) - 0.0012) * exp(-r * 4.5) * step(0.03, r); float m = max(abs(e.x) - 0.004 - 0.022 * smoothstep(0.0, -0.5, e.y), e.y); float lat = abs(rep(e.y + abs(e.x) * 0.7, 0.03)) - 0.002; c = mix(c, vec3(0.004, 0.006, 0.02), step(m, 0.0) * step(min(lat, abs(abs(e.x) - 0.003 - 0.022 * smoothstep(0.0, -0.5, e.y)) - 0.002), 0.0)); c += vec3(1.0, 0.08, 0.05) * 0.0009 / (r * r + 0.0002); }
  return c;
}
float wave(float x, float k) { float d = max(PINCH.x - x, 0.0), a = smoothstep(0.02, 0.45, d); return PINCH.y + 0.46 * (1.0 - exp(-3.6 * d)) + 0.10 * d + a * (0.085 * sin(x * 9.0 + k) * (0.6 + 0.5 * sin(x * 3.0 + k * 2.0)) + 0.030 * sin(x * 27.0 + k * 3.0)); }
// 0 coat, 1 mask, 2 visor, 3 signal cyan, 4 signal pink, 5 glove, 6 cable, 7 metal, 8 hair, 9 lit cable
vec4 map(vec3 p) {
  vec3 q = p; q.xz = rot(-0.30) * q.xz; vec3 H = vec3(0.0, 1.66, 0.05); vec3 h = toLocal(q, H, vec3(0.42, -0.10, 1), vec3(0.05, 1, 0)) / 0.125; vec4 r = O(1e3, 0.0); float d;
  // hood with a wide, heavy rim
  d = hood(h * vec3(0.97, 1.0, 1.0)) * 0.125; r = O(d, 0.0); r = U(r, O(face(h) * 0.125, 1.0)); float mk = max(ellipsoid(h - vec3(0, -0.50, 0.14), vec3(0.72, 0.72, 0.96)), h.y + 0.12 + 0.22 * h.x * h.x); r = U(r, O(mk * 0.125, 10.0));
  r = U(r, O(max(ellipsoid(h - vec3(0, 0.12, 0.08), vec3(0.90, 0.98, 1.10)), max(abs(h.y - 0.12 + 0.05 * abs(h.x)) - 0.16, 0.2 - h.z)) * 0.125, 2.0));
  for (int i = 0; i < 5; i++) { float k = float(i) - 2.0; r = U(r, O(lock_(h, vec3(0.30 * k + 0.1, 0.98, 0.45), vec3(0.36 * k + 0.3, 0.85, 1.12), vec3(0.42 * k - 0.15, -0.05 - 0.45 * abs(k), 0.95), 0.17, k) * 0.125, 8.0)); }
  // headset over the hood: cup, dish, whip aerial
  { vec3 e = h - vec3(1.28, 0.10, 0.10); r = U(r, O(cyl(e.yxz, 0.42, 0.16, 0.06) * 0.125, 7.0)); r = U(r, O(torus(e.yxz - vec3(0, 0.17, 0), 0.30, 0.045) * 0.125, 3.0)); r = U(r, O(limb(h, vec3(1.35, 0.4, 0.0), vec3(1.95, 2.7, -0.5), 0.05, 0.02) * 0.125, 7.0)); r = U(r, O(ball(h - vec3(1.95, 2.7, -0.5), 0.10) * 0.125, 4.0)); r = U(r, O(max(abs(length(h.xy - vec2(0, 0.10)) - 1.40) - 0.06, max(abs(h.z - 0.05) - 0.13, 0.1 - h.y)) * 0.125, 7.0)); }
  // shoulders, collar, cloak
  float b = robe(q, vec3(0, 1.50, -0.02), vec3(0, 0.40, 0), 0.13, 0.40, 0.8, 0.0, 3.0); b = smin(b, limb(q, vec3(0.22, 1.36, -0.02), vec3(-0.22, 1.35, -0.02), 0.085, 0.085), 0.10); r = SU(r, O(b, 0.0), 0.02); r = U(r, O(torus(warp(q, 14.0, 0.02) - vec3(0, 1.47, 0.03), 0.155, 0.050), 0.0));
  for (int i = 0; i < 3; i++) { float k = float(i); r = U(r, O(tube(q, vec3(0.16, 1.62 - 0.03 * k, 0.03), vec3(0.32 + 0.05 * k, 1.36, 0.22), vec3(0.05 + 0.06 * k, 1.14, 0.24 + 0.02 * k), 0.011, 0.011), i == 1 ? 9.0 : 6.0)); }
  // raised hand
  vec3 w = PINCH + vec3(0.10, -0.19, -0.13), el = vec3(0.50, 1.02, 0.05); r = U(r, O(robe(p, w + (el - w) * -0.02, el, 0.066, 0.12, 0.6, 0.0, 1.0), 0.0)); r = SU(r, O(smin(limb(p, vec3(0.23, 1.33, -0.05), el, 0.085, 0.10), ball(p - el, 0.11), 0.05), 0.0), 0.04); r = U(r, O(limb(p, w, el, 0.045, 0.05), 5.0)); vec3 pm = w + vec3(-0.025, 0.075, 0.03); d = smin(limb(p, w, pm, 0.036, 0.040), ellipsoid(p - pm, vec3(0.046, 0.052, 0.034)), 0.03);
  d = smin(d, tube(p, pm + vec3(-0.028, 0.02, 0.01), pm + vec3(-0.095, 0.085, 0.05), PINCH + vec3(0.004, 0.012, 0.0), 0.017, 0.011), 0.012); d = smin(d, tube(p, pm + vec3(-0.035, -0.01, 0.02), pm + vec3(-0.085, 0.02, 0.09), PINCH + vec3(0.0, -0.012, 0.012), 0.018, 0.012), 0.012);
  for (int i = 0; i < 3; i++) { float k = float(i); vec3 a = pm + vec3(-0.004 + 0.020 * k, 0.042, 0.006 - 0.004 * k); d = smin(d, tube(p, a, a + vec3(-0.012 + 0.012 * k, 0.075 - 0.006 * k, 0.012), a + vec3(-0.036 + 0.026 * k, 0.125 - 0.016 * k, 0.042), 0.0155, 0.010), 0.008); } r = U(r, O(d, 5.0));
  // the signal
  { float x = p.x, z = p.z - PINCH.z + 0.18 * sq(x - PINCH.x); float s1 = length(vec2((p.y - wave(x, 1.0)) * 0.42, z)) - 0.0065, s2 = length(vec2((p.y - wave(x, 2.6)) * 0.42, z + 0.03)) - 0.0040, s3 = length(vec2((p.y - wave(x, 4.4)) * 0.42, z - 0.03)) - 0.0032; r = U(r, O(max(s1, x - PINCH.x) * 0.8, 3.0)); r = U(r, O(max(min(s2, s3), x - PINCH.x) * 0.8, 4.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.006 * fbm(p * 24.0, 4); if (id == 5.0) return 0.003 * fbm(p * 50.0, 3); return 0.002 * fbm(p * 30.0, 3); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mCloth(p, vec3(0.040, 0.050, 0.13)); m.rough = 0.55; m.sheen = 0.9; return m; } if (id == 1.0) return mSkin(vec3(0.60, 0.36, 0.30)); if (id == 2.0) { Mat m = mat(vec3(0.03, 0.02, 0.05), 0.08); m.metal = 0.7; m.bump = 0.0; float x = p.x + 0.12 * p.y; float w = abs(p.y - 1.672 - 0.012 * sin(x * 90.0) - 0.008 * sin(x * 200.0)); m.emi = mix(vec3(0.9, 0.06, 0.5), vec3(0.1, 0.8, 1.0), smoothstep(-0.05, 0.10, p.x)) * (0.18 + 3.2 * smoothstep(0.004, 0.001, w)); return m; }
  if (id == 10.0) { Mat m = mat(vec3(0.035, 0.035, 0.07), 0.6); m.emi = vec3(0.1, 0.8, 1.0) * 1.6 * smoothstep(0.004, 0.0015, abs(abs(p.y - 1.60) - 0.012)); return m; }
  if (id == 3.0) return mNeon(vec3(0.12, 0.85, 1.0), 3.5); if (id == 4.0) return mNeon(vec3(1.0, 0.16, 0.65), 3.0); if (id == 5.0) { Mat m = mat(vec3(0.05, 0.05, 0.07), 0.42); m.sheen = 0.5; return m; } if (id == 6.0) return mat(vec3(0.03, 0.03, 0.05), 0.4); if (id == 9.0) return mNeon(vec3(1.0, 0.16, 0.65), 1.6); if (id == 8.0) return mFur(p * 6.0, vec3(0.18, 0.03, 0.16), vec3(0.75, 0.20, 0.55)); return mSteel(p, vec3(0.30, 0.33, 0.42));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, PINCH, 0.055, vec3(1.0, 2.4, 2.8)); float s = (PINCH.z - ro.z) / rd.z; vec3 h = ro + rd * s; if (s < t + 0.4) { float g = abs(h.y - wave(h.x, 1.0)); col += mix(vec3(0.9, 0.08, 0.6), vec3(0.05, 0.6, 0.9), smoothstep(-0.4, 0.3, h.x)) * 0.16 * exp(-g * 26.0) * step(h.x, PINCH.x); }
  rain(uv, 8.0, 0.18, 0.05, vec3(0.08, 0.12, 0.20), col); embers(uv, 9.0, 5.0, 0.0030, vec2(-1.0, 0.1), vec3(0.3, 1.4, 2.0), 1.6, col, z);
}
