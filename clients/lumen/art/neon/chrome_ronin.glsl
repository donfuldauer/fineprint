// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Chrome Ronin: a swordsman in a straw hat before a red neon sun, his bought-back arm shining in the rain.
//@ focus 0.5 0.36 0.40
//@ exposure 1.0
//@ contrast 0.5
#define STEPS 190
#define STEPK 0.8
#define BOUNCES 2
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
const vec3 SUN = vec3(0.16, 1.92, -6.0);
void scene() {
  S.ro = vec3(-0.25, 0.62, 4.3); S.ta = vec3(0.02, 1.16, 0.0); S.focal = 2.45; S.roll = -0.03; S.far = 60.0;
  S.keyDir = dirAz(48.0, 38.0); S.keyCol = vec3(1.7, 3.0, 4.0); S.rimDir = dirAz(-150.0, 22.0); S.rimCol = vec3(5.0, 0.7, 0.35);
  S.skyCol = vec3(0.05, 0.12, 0.20); S.groundCol = vec3(0.14, 0.025, 0.03); S.ao = 0.16; S.fogCol = vec3(0.05, 0.02, 0.05); S.fog = 0.02;
  S.lp[0] = vec3(0.75, 0.75, 0.75); S.lc[0] = vec3(3.0, 0.45, 0.20); S.lr[0] = 0.35; S.lp[1] = vec3(0.0, 0.3, -1.2); S.lc[1] = vec3(3.0, 0.35, 0.2); S.lr[1] = 0.8;
}
vec3 sky(vec3 rd) {
  vec3 c = skyline(rd, vec3(0.006, 0.020, 0.045), vec3(0.10, 0.050, 0.085), vec3(0.15, 0.75, 1.0), vec3(1.0, 0.16, 0.22), 0.62, 3.0);
  vec3 d = normalize(SUN - S.ro), q = toLocal(rd, vec3(0), d, vec3(0, 1, 0)); float r = length(q.xy) * step(0.0, q.z), R = 0.215; float gap = smoothstep(0.0, 0.004, abs(rep(q.y + 0.004, 0.040)) - 0.006 * (1.0 - smoothstep(0.12, -0.20, q.y)) * 0.9 - 0.012 * smoothstep(0.10, -0.2, q.y));
  if (q.z > 0.0) { c = mix(c, mix(vec3(0.95, 0.045, 0.035), vec3(1.15, 0.17, 0.06), smoothstep(-0.2, 0.2, q.y)) * gap, smoothstep(R, R - 0.003, r) * (0.25 + 0.75 * gap)); c += vec3(1.0, 0.10, 0.07) * (0.30 * exp(-max(r - R, 0.0) * 12.0) * step(R, r) + 1.6 * exp(-abs(r - R - 0.016) * 420.0)); } return c;
}
Fig pose() {
  Fig f = figStand(); f.hip = vec3(0, 0.90, 0); f.chest = vec3(-0.02, 1.24, 0.03); f.neck = vec3(-0.02, 1.43, 0.06); f.head = vec3(-0.02, 1.58, 0.11); f.face = normalize(vec3(-0.25, -0.22, 1));
  f.shL = vec3(0.21, 1.38, 0.0); f.elL = vec3(0.50, 1.18, 0.08); f.haL = vec3(0.42, 0.98, 0.40); f.shR = vec3(-0.23, 1.36, 0.02); f.elR = vec3(-0.48, 1.16, 0.04); f.haR = vec3(-0.42, 0.90, 0.24);
  f.hpL = vec3(0.10, 0.88, 0); f.hpR = vec3(-0.10, 0.88, 0); f.knL = vec3(0.26, 0.48, 0.16); f.ftL = vec3(0.36, 0.05, 0.05); f.knR = vec3(-0.24, 0.48, 0.02); f.ftR = vec3(-0.38, 0.05, -0.18); return f;
}
// 0 roof, 1 chrome, 2 straw, 3 coat, 4 trousers, 5 red light, 6 blade, 7 dark cloth, 8 brass, 9 scarf, 10 parapet
vec4 man(vec3 p) {
  Fig f = pose(); vec4 r = O(figBody(p, f), 7.0);
  // hat: a wide woven cone, tilted
  vec3 h = toLocal(p, f.head + vec3(0, 0.07, 0.0), f.face, vec3(0.12, 1, 0)); float R = length(h.xz), hd = max(abs(h.y + 0.55 * R - 0.20 + 0.10 * smoothstep(0.0, 0.42, R) * R) - 0.012, R - 0.41 - 0.008 * sin(atan(h.x, h.z) * 40.0)) * 0.75; r = U(r, O(hd, 2.0)); r = U(r, O(length(vec2(R - 0.405, h.y + 0.55 * 0.41 - 0.185 + 0.036)) - 0.013, 7.0));
  h = toLocal(p, f.head, f.face, vec3(0, 1, 0)) / 0.12; r = U(r, O(face(h) * 0.12, 7.0)); r = U(r, O(box(h - vec3(0.0, 0.06, 0.92), vec3(0.62, 0.055, 0.16), 0.02) * 0.12, 5.0));
  // scarf round the neck and in the wind
  r = U(r, O(torus(warp(p, 9.0, 0.02) - f.neck - vec3(0, 0.02, 0.01), 0.10, 0.052), 9.0)); { vec3 a = f.neck + vec3(0.05, 0.02, -0.08); vec2 b = bezier(p, a, a + vec3(0.55, 0.28, -0.25), a + vec3(0.98, -0.02, -0.15)); float t = b.y; vec3 q = p - mix(mix(a, a + vec3(0.55, 0.28, -0.25), t), mix(a + vec3(0.55, 0.28, -0.25), a + vec3(0.98, -0.02, -0.15), t), t); float wd = 0.05 + 0.075 * t; q.z += 0.025 * sin(t * 22.0 + q.y * 14.0); r = U(r, O(max(length(q) - wd, max(length(vec2(q.z, max(b.x - wd, 0.0))) - 0.012, dot(p - a - vec3(0.98, -0.02, -0.15), normalize(vec3(0.43, -0.30, 0.10))) + 0.10 - 1.2 * abs(q.y + 0.01))) * 0.45, 9.0)); }
  // coat: short, open, sleeves wide on the flesh arm only
  float c = robe(p, vec3(-0.01, 1.42, 0.02), vec3(0.03, 0.50, -0.10), 0.17, 0.40, 1.0, 0.45, 2.0); c = smin(c, limb(p, f.shR, f.shL * 0.6 + f.chest * 0.4, 0.105, 0.10), 0.06); c = smin(c, limb(p, f.shR, f.elR, 0.10, 0.12), 0.05);
  { vec3 a = mix(f.shR, f.elR, 0.7), b = f.haR + vec3(-0.02, 0.05, -0.02); float s = robe(p, a, b, 0.09, 0.17, 0.8, 0.0, 5.0); c = smin(c, s, 0.04); } r = U(r, O(c, 3.0)); r = U(r, O(figBody(p, f) - 0.022 + max(0.0, abs(p.y - 1.12) - 0.22), 7.0));
  // sash and trousers
  r = U(r, O(max(ellipsoid(p - vec3(0, 0.95, 0.01), vec3(0.185, 0.2, 0.155)), abs(p.y - 0.95) - 0.055), 9.0)); float g = robe(p, vec3(0.08, 0.95, 0), f.ftL + vec3(0, 0.05, 0), 0.13, 0.21, 1.1, 0.0, 1.0); g = smin(g, robe(p, vec3(-0.08, 0.95, 0), f.ftR + vec3(0, 0.05, 0), 0.13, 0.21, 1.1, 0.0, 4.0), 0.03); r = U(r, O(g, 4.0));
  // the arm: pistons, plates, rings
  { vec3 a = f.shL, b = f.elL, e = f.haL; float d = 1e3; vec3 q = p - a - vec3(0.02, 0.02, 0); for (int i = 0; i < 3; i++) { float k = float(i); vec3 ax = normalize(vec3(0.75, 0.75 - 0.1 * k, 0.05)), o = q + ax * 0.045 * k; float hh = dot(o, ax); d = min(d, max(abs(length(o) - 0.142 + 0.010 * k) - 0.011, -hh + 0.012)); }
    d = min(d, limb(p, mix(a, b, 0.25), mix(a, b, 0.88), 0.076, 0.058)); d = min(d, ball(p - b, 0.078)); d = min(d, gem(toLocal(p, mix(b, e, 0.45), e - b, vec3(0, 1, 0.1)), vec3(0.092, 0.092, 0.18), 3.0)); d = min(d, limb(p, b, e, 0.040, 0.034)); d = min(d, ball(p - e, 0.050));
    for (int i = 0; i < 4; i++) { float k = float(i); vec3 s = e + vec3(-0.035 + 0.028 * k, 0.0, 0.0) + normalize(e - b) * 0.03; d = min(d, tube(p, s, s + vec3(0, -0.02, 0.07), s + vec3(0, -0.07, 0.03), 0.017, 0.013)); } r = U(r, O(d, 1.0));
    r = U(r, O(min(torus(toLocal(p, mix(a, b, 0.62), vec3(0.1, 0.3, 1), b - a), 0.072, 0.010), torus(toLocal(p, b, vec3(0.1, 0.3, 1), e - b), 0.082, 0.010)), 5.0)); r = U(r, O(ball(p - b - normalize(vec3(0.6, -0.1, 0.6)) * 0.062, 0.030), 5.0)); }
  // katana across the body, from the chrome hand up past the other shoulder
  { vec3 q = toLocal(p, f.haL + vec3(-0.01, 0.0, 0.05), normalize(vec3(-0.93, -0.42, 0.42)), vec3(-0.3, 1, 0)); q.y -= 0.07 * sq(q.z); float z = q.z, b = max(max(abs(q.x) * 2.6 + abs(q.y) - 0.026, 0.10 - z), z - 1.32 + q.y * 1.5) * 0.36; r = U(r, O(b, q.y < -0.006 ? 5.0 : 6.0)); r = U(r, O(cyl(q.xzy - vec3(0, 0.09, 0), 0.060, 0.010, 0.004), 8.0)); r = U(r, O(limb(q, vec3(0, 0, -0.24), vec3(0, 0, 0.08), 0.021, 0.021), 7.0)); }
  // empty scabbard behind the hip
  r = U(r, O(limb(p, vec3(0.13, 0.98, 0.10), vec3(0.62, 0.72, -0.55), 0.030, 0.024), 1.0)); return r;
}
vec4 map(vec3 p) {
  vec4 r = O(p.y + 0.004 * sin(p.x * 9.0), 0.0); float bd = box(p - vec3(0.12, 1.0, 0.0), vec3(1.05, 1.10, 0.95), 0.0); if (bd > 0.25) r = U(r, O(bd, 7.0)); else r = U(r, man(p));
  // roof edge, vents, a leaning mast
  r = U(r, O(box(p - vec3(0, 0.10, -2.6), vec3(4.0, 0.16, 0.14), 0.02), 10.0)); vec3 v = p - vec3(-1.35, 0.0, -1.6); r = U(r, O(box(v - vec3(0, 0.35, 0), vec3(0.34, 0.35, 0.30), 0.03), 10.0)); v = p - vec3(1.45, 0, -2.0); r = U(r, O(min(cyl(v - vec3(0, 0.4, 0), 0.24, 0.4, 0.03), cyl(v - vec3(0, 0.95, 0), 0.32, 0.05, 0.02)), 10.0)); return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.006 * fbm2(p.xz * 5.0, 5) + 0.004 * smoothstep(0.5, 0.7, noise2(p.xz * 1.6)); if (id == 2.0) return 0.010 * sin(length(p.xz) * 190.0) + 0.006 * noise(p * 60.0); if (id == 1.0) return 0.003 * fbm(p * 20.0, 3); return 0.012 * fbm(p * 14.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mWater(vec3(0.010, 0.012, 0.018)); float w = smoothstep(0.42, 0.52, noise2(p.xz * 1.6)); m.mirror = mix(0.35, 0.95, w); m.rough = mix(0.4, 0.08, w); return m; }
  if (id == 1.0) { Mat m = mSteel(p, vec3(0.86, 0.92, 1.0)); m.rough = 0.16; m.metal = 1.0; return m; } if (id == 2.0) { Mat m = mat(mix(vec3(0.12, 0.08, 0.045), vec3(0.42, 0.29, 0.14), noise(p * 40.0)), 0.8); m.wear = 0.5; return m; }
  if (id == 3.0) return mCloth(p, vec3(0.050, 0.105, 0.16)); if (id == 4.0) return mCloth(p, vec3(0.030, 0.030, 0.045)); if (id == 5.0) return mNeon(vec3(1.0, 0.10, 0.05), 4.0); if (id == 6.0) { Mat m = mSteel(p, vec3(1.0, 0.85, 0.82)); m.rough = 0.12; m.emi = vec3(0.35, 0.03, 0.02); return m; }
  if (id == 8.0) return mGold(p); if (id == 9.0) return mCloth(p, vec3(0.50, 0.022, 0.020)); if (id == 10.0) return mStone(p, vec3(0.06, 0.07, 0.10), 3.0); return mCloth(p, vec3(0.018));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) { rain(uv, 2.0, 0.34, 0.10, vec3(0.13, 0.18, 0.24), col); embers(uv, 3.0, 4.0, 0.0030, vec2(0.6, 0.8), vec3(2.2, 0.35, 0.12), 2.0, col, z); }
