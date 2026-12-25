// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Drone Wrangler: a tinkerer in a yellow raincoat sends up the umbrella drones he should not have named.
//@ focus 0.5 0.38 0.42
//@ exposure 1.0
//@ contrast 0.4
#define STEPS 180
#define STEPK 0.8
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
// Umbrella of radius r with its cloth top at the origin and its shaft pointing down. y: panel number.
vec2 umbrella(vec3 p, float r) {
  if (length(p) > r * 1.6) return vec2(length(p) - r * 1.3, 0); float id; vec2 q = polar(p.xz, 8.0, id); float l = length(p.xz) / r, a = atan(q.y, q.x) / (PI / 8.0);
  float y = p.y + r * 0.46 * l * l + r * 0.055 * l * (1.0 - a * a) * -1.0, d = max(abs(y) - 0.012 * r, l * r - r * (0.90 + 0.10 * a * a)) * 0.55; return vec2(d, mod(floor(atan(p.z, p.x) / TAU * 8.0) + 16.0, 8.0));
}
float ribs(vec3 p, float r) { float id; vec2 q = polar(rot(PI / 8.0) * p.xz, 8.0, id); float l = q.x / r; float d = max(length(vec2(q.y, p.y + r * 0.46 * l * l + 0.02 * r)) - 0.013 * r, q.x - r) * 0.7; return min(d, limb(p, vec3(0, 0.12 * r, 0), vec3(0, -1.0 * r, 0), 0.020 * r, 0.022 * r)); }
// Scrap drone, body radius about 0.5, looking along +z, three umbrellas for rotors.
// parts: 0 shell, 1 dark metal, 2 lens glass, 3 eye light, 4 brass, 5..7 umbrella cloth, 8 ribs, 9 red lamp
vec4 drone(vec3 p) {
  float bd = length(p - vec3(0, 0.45, 0)) - 1.75; if (bd > 0.4) return O(bd, 0.0); vec4 r; vec3 m = vec3(abs(p.x), p.yz);
  float b = ellipsoid(p, vec3(0.50, 0.44, 0.46)); float sh = max(b, -max(abs(abs(p.y + 0.02) - 0.16) - 0.010, 0.0) - 0.0); sh = max(b, 0.012 - abs(p.y - 0.17)); sh = max(sh, 0.40 - length((p - vec3(0, 0, 0.5)).xy) - step(p.z, 0.0) * 9.0); r = O(sh, 0.0); r = U(r, O(b + 0.025, 1.0));
  r = U(r, O(box(p - vec3(-0.28, 0.20, 0.30), vec3(0.13, 0.09, 0.10), 0.02), 4.0));  // patch
  vec3 q = p - vec3(0, 0.0, 0.30); float l = length(q.xy); r = U(r, O(max(abs(l - 0.30) - 0.045, abs(q.z - 0.08) - 0.14) - 0.012, 4.0)); r = U(r, O(max(abs(l - 0.215) - 0.030, abs(q.z - 0.06) - 0.12), 1.0)); r = U(r, O(max(ball(q - vec3(0, 0, -0.10), 0.27), l - 0.20), 2.0)); r = U(r, O(max(abs(l - 0.115) - 0.030, abs(q.z - 0.175) - 0.02), 3.0)); r = U(r, O(ball(q - vec3(0, 0, 0.165), 0.045), 3.0));
  for (int i = 0; i < 6; i++) { float a = float(i) * TAU / 6.0 + 0.3; r = U(r, O(ball(q - vec3(cos(a) * 0.30, sin(a) * 0.30, 0.235), 0.022), 1.0)); }
  // eyelid, little claws, exhaust
  r = U(r, O(max(max(abs(length(q - vec3(0, 0, 0.02)) - 0.375) - 0.012, 0.19 - q.y - 0.10 * q.x), -q.z), 0.0)); r = U(r, O(min(tube(m, vec3(0.30, -0.30, 0.10), vec3(0.52, -0.55, 0.15), vec3(0.34, -0.74, 0.32), 0.040, 0.026), min(tube(m, vec3(0.34, -0.74, 0.32), vec3(0.24, -0.80, 0.34), vec3(0.22, -0.92, 0.40), 0.030, 0.012), tube(m, vec3(0.34, -0.74, 0.32), vec3(0.44, -0.82, 0.36), vec3(0.40, -0.94, 0.42), 0.030, 0.012))), 1.0)); r = U(r, O(ball(m - vec3(0.42, -0.10, 0.30), 0.035), 9.0));
  for (int i = 0; i < 3; i++) { vec3 o = i == 0 ? vec3(-0.86, 0.72, 0.05) : i == 1 ? vec3(0.86, 0.66, -0.05) : vec3(0.05, 1.18, -0.35), up = i == 0 ? vec3(-0.25, 1, 0.22) : i == 1 ? vec3(0.32, 1, 0.12) : vec3(0.03, 1, 0.20), e = i < 2 ? vec3(o.x * 0.95, 0.10, o.z * 0.9) : vec3(0.04, 0.35, -0.30);
    vec3 u = toLocal(p, o, vec3(0, 0, 1) - up * 0.2, up); if (length(u) < 1.2) { vec2 c = umbrella(u, 0.62); r = U(r, O(c.x, 5.0 + float(i))); r = U(r, O(ribs(u, 0.62), 8.0)); } else r.x = min(r.x, length(u) - 0.95); vec3 s = vec3(sign(o.x) * 0.38, 0.12, 0.0); if (i == 2) s = vec3(0.02, 0.30, -0.1); r = U(r, O(limb(p, s, e, 0.045, 0.038), 1.0)); r = U(r, O(cyl(p - e, 0.075, 0.07, 0.02), 4.0)); }
  return r;
}
Mat droneMat(float id, vec3 p, vec3 n, vec3 eye) {
  if (id == 0.0) { Mat m = mat(mix(vec3(0.16, 0.055, 0.02), mix(vec3(0.10, 0.34, 0.38), vec3(0.50, 0.50, 0.44), step(0.17, p.y)), smoothstep(0.38, 0.5, fbm(p * 4.0 + 3.0, 5))), 0.45); m.metal = 0.25; m.wear = 1.0; return m; } if (id == 1.0) return mSteel(p, vec3(0.22, 0.24, 0.28)); if (id == 2.0) { Mat m = mat(vec3(0.02, 0.03, 0.05), 0.05); m.metal = 0.6; m.emi = eye * 0.12; m.bump = 0.0; return m; } if (id == 3.0) return mNeon(eye, 3.6); if (id == 4.0) return mGold(p);
  if (id == 8.0) return mSteel(p, vec3(0.6)); if (id == 9.0) return mNeon(vec3(1.0, 0.15, 0.05), 3.5); return mat(vec3(0.5), 0.5);
}
vec3 clothOf(float i, float panel) { bool e = mod(panel, 2.0) < 0.5; if (i < 5.5) return e ? vec3(0.72, 0.045, 0.045) : vec3(0.62, 0.04, 0.05); if (i < 6.5) return e ? vec3(0.75, 0.60, 0.42) : vec3(0.05, 0.24, 0.40); return e ? vec3(0.85, 0.42, 0.04) : vec3(0.78, 0.36, 0.03); }
void scene() {
  S.ro = vec3(0.35, 1.12, 4.3); S.ta = vec3(0.03, 1.56, 0.0); S.focal = 2.65; S.far = 60.0; S.keyDir = dirAz(62.0, 38.0); S.keyCol = vec3(3.0, 1.9, 1.0); S.rimDir = dirAz(-145.0, 25.0); S.rimCol = vec3(0.4, 2.2, 3.4);
  S.skyCol = vec3(0.05, 0.12, 0.24); S.groundCol = vec3(0.15, 0.08, 0.05); S.ao = 0.16; S.fogCol = vec3(0.02, 0.05, 0.11); S.fog = 0.02; S.lp[0] = vec3(0.02, 1.22, 0.72); S.lc[0] = vec3(0.4, 2.6, 2.8); S.lr[0] = 0.28; S.lp[1] = vec3(-0.75, 2.1, 0.5); S.lc[1] = vec3(0.2, 1.8, 2.2); S.lr[1] = 0.35;
}
vec3 sky(vec3 rd) { return skyline(rd, vec3(0.006, 0.030, 0.075), vec3(0.035, 0.13, 0.23), vec3(0.95, 0.60, 0.20), vec3(0.10, 0.85, 0.80), 0.62, 47.0); }
Fig pose() { Fig f = figStand(); f.head = vec3(0.01, 1.67, 0.05); f.face = normalize(vec3(-0.20, 0.16, 1)); f.shL = vec3(0.22, 1.42, 0); f.shR = vec3(-0.22, 1.42, 0); f.elL = vec3(0.34, 1.13, 0.12); f.haL = vec3(0.10, 1.13, 0.42); f.elR = vec3(-0.46, 1.42, 0.10); f.haR = vec3(-0.60, 1.72, 0.26); f.w = 1.1; return f; }
vec3 dr(int i, out float s, out float y) { s = i == 0 ? 0.30 : i == 1 ? 0.27 : 0.22; y = i == 0 ? 0.5 : i == 1 ? -0.55 : 0.2; return i == 0 ? vec3(-0.56, 2.06, 0.10) : i == 1 ? vec3(0.62, 2.00, -0.25) : vec3(0.12, 2.42, -0.9); }
// 10 coat, 11 face, 12 goggles, 13 beard, 14 glove, 15 bench, 16 screen, 17 pack, 18 lamp, 19 toggles, 20 goggle rim
vec4 man(vec3 p) {
  Fig f = pose(); vec3 h = toLocal(p, f.head, f.face, vec3(0, 1, 0)) / 0.125; vec4 r = O(face(h) * 0.125, 11.0);
  float c = robe(p, vec3(0, 1.46, 0), vec3(0, 0.25, 0), 0.17, 0.46, 0.7, 0.0, 6.0); c = smin(c, limb(p, f.shL, f.shR, 0.12, 0.12), 0.10); c = smin(c, limb(p, f.shL, f.elL, 0.105, 0.095), 0.05); c = smin(c, robe(p, f.elL, mix(f.elL, f.haL, 0.86), 0.09, 0.115, 0.5, 0.0, 1.0), 0.03); c = smin(c, limb(p, f.shR, f.elR, 0.105, 0.095), 0.05); c = smin(c, robe(p, f.elR, mix(f.elR, f.haR, 0.84), 0.09, 0.115, 0.5, 0.0, 3.0), 0.03);
  r = U(r, O(smin(c, hood(h * vec3(0.95, 0.96, 0.92)) * 0.125, 0.03), 10.0)); r = U(r, O(max(abs(p.x - 0.015) - 0.03, abs(c) - 0.012), 10.0)); for (int i = 0; i < 4; i++) { vec3 q = p - vec3(0.02, 1.36 - 0.15 * float(i), 0.0); q.z = 0.0; r = U(r, O(max(length(q.xy * vec2(0.45, 1.0)) - 0.014, abs(c) - 0.028) * 0.8, 19.0)); }
  // goggles and beard
  vec3 a = vec3(abs(h.x), h.yz); r = U(r, O(max(abs(length(a.xy - vec2(0.38, 0.10)) - 0.32) - 0.055, abs(h.z - 0.96) - 0.18) * 0.125, 20.0)); r = U(r, O(max(ball(a - vec3(0.38, 0.10, 0.80), 0.34), length(a.xy - vec2(0.38, 0.10)) - 0.29) * 0.125, 12.0)); float b = 1e3; for (int i = 0; i < 9; i++) { float k = float(i) - 4.0; b = min(b, lock_(h, vec3(0.17 * k, -0.42 - 0.03 * abs(k) + 0.05 * k * k * 0.4, 0.80 - 0.035 * k * k), vec3(0.19 * k, -1.0, 1.15 - 0.04 * k * k), vec3(0.08 * k, -1.75 + 0.09 * abs(k), 0.95), 0.24, k)); } b = min(b, min(lock_(h, vec3(0, -0.30, 1.02), vec3(0.4, -0.25, 1.05), vec3(0.72, -0.62, 0.70), 0.15, 2.0), lock_(h, vec3(0, -0.30, 1.02), vec3(-0.4, -0.25, 1.05), vec3(-0.72, -0.62, 0.70), 0.15, 5.0))); r = U(r, O(b * 0.125, 13.0));
  // gloves; the raised hand waves them off
  float g = ball(p - f.haL, 0.060); vec3 w = f.haR; g = min(g, smin(ellipsoid(p - w, vec3(0.055, 0.065, 0.038)), limb(p, w, mix(w, f.elR, 0.25), 0.04, 0.045), 0.03)); for (int i = 0; i < 4; i++) { float k = float(i) - 1.5; g = smin(g, limb(p, w + vec3(0.024 * k, 0.045, 0.0), w + vec3(0.045 * k - 0.01, 0.135 - 0.010 * k * k, 0.015), 0.019, 0.014), 0.012); } g = smin(g, limb(p, w + vec3(0.045, 0.0, 0.01), w + vec3(0.105, 0.055, 0.03), 0.020, 0.015), 0.015); r = U(r, O(g, 14.0));
  // control box with a lit screen and an aerial
  vec3 q = toLocal(p, vec3(0.01, 1.16, 0.50), vec3(0, 0.75, 1), vec3(0, 1, 0)); r = U(r, O(box(q, vec3(0.17, 0.11, 0.045), 0.02), 17.0)); r = U(r, O(box(q - vec3(-0.03, 0.01, 0.04), vec3(0.10, 0.075, 0.012), 0.005), 16.0)); r = U(r, O(limb(q, vec3(0.14, 0.09, 0), vec3(0.19, 0.42, 0.0), 0.007, 0.005), 17.0)); r = U(r, O(ball(q - vec3(0.19, 0.43, 0), 0.016), 18.0));
  // pack: a tower of salvage
  q = p - vec3(0.10, 1.52, -0.32); q.xy = rot(-0.08) * q.xy; float k = box(q, vec3(0.30, 0.36, 0.14), 0.04); k = min(k, box(q - vec3(-0.12, 0.44, 0), vec3(0.14, 0.11, 0.11), 0.02)); k = min(k, limb(q, vec3(0.20, 0.3, 0), vec3(0.24, 0.95, -0.02), 0.012, 0.007)); k = min(k, limb(q, vec3(0.10, 0.80, 0), vec3(0.38, 0.84, 0), 0.007, 0.007)); k = min(k, limb(q, vec3(0.14, 0.68, 0), vec3(0.34, 0.71, 0), 0.007, 0.007)); r = U(r, O(k, 17.0)); r = U(r, O(ball(q - vec3(0.24, 0.97, -0.02), 0.022), 18.0)); r = U(r, O(limb(q, vec3(0.28, 0.1, 0.1), vec3(0.33, -0.25, 0.10), 0.05, 0.05), 15.0)); return r;
}
vec4 map(vec3 p) {
  float bd = box(p - vec3(-0.02, 1.15, -0.02), vec3(0.72, 1.45, 0.70), 0.0); vec4 r = bd > 0.25 ? O(bd, 10.0) : man(p);
  for (int i = 0; i < 3; i++) { float s, y; vec3 o = dr(i, s, y), q = p - o; if (length(q) < s * 2.3) { q.xz = rot(y) * q.xz; q.xy = rot(y * 0.35) * q.xy; vec4 d = drone(q / s); d.x *= s; r = U(r, d); } else r.x = min(r.x, length(q) - s * 1.95); }
  // workbench in front with tools and a jar of light
  float b = box(p - vec3(0, 0.66, 0.95), vec3(1.3, 0.05, 0.35), 0.01); b = min(b, box(p - vec3(0, -0.4, 0.92), vec3(1.25, 1.05, 0.30), 0.01)); b = min(b, box(p - vec3(-0.62, 0.80, 0.9), vec3(0.22, 0.12, 0.15), 0.02)); b = min(b, cyl(p - vec3(0.72, 0.84, 0.8), 0.11, 0.15, 0.02)); r = U(r, O(b, 15.0)); vec2 l = lantern(p - vec3(0.46, 1.15, 1.0), 0.20); r = U(r, O(l.x, l.y > 0.5 ? 18.0 : 17.0)); return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 10.0) return 0.006 * fbm(p * 12.0, 4); if (id < 10.0) return 0.003 * fbm(p * 30.0, 3); return 0.008 * fbm(p * 18.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id < 10.0) { for (int i = 0; i < 3; i++) { float s, y; vec3 o = dr(i, s, y), q = p - o; if (length(q) < s * 2.3) { q.xz = rot(y) * q.xz; q.xy = rot(y * 0.35) * q.xy; if (id >= 5.0 && id <= 7.0) { Mat m = mCloth(p, clothOf(5.0 + mod(id + float(i), 3.0), floor(atan(q.z, q.x) * 3.0))); m.sss = 1.0; return m; } return droneMat(id, q / s, n, vec3(0.10, 0.85, 1.0)); } } }
  if (id == 10.0) { Mat m = mat(vec3(0.70, 0.33, 0.015) * mix(0.75, 1.15, fbm(p * 5.0, 4)), 0.28); m.sss = 0.4; m.wear = 0.6; return m; } if (id == 11.0) return mSkin(vec3(0.42, 0.22, 0.14)); if (id == 12.0) return mNeon(vec3(0.10, 0.85, 0.95), 1.9); if (id == 13.0) return mFur(p * 6.0, vec3(0.12, 0.11, 0.12), vec3(0.62, 0.60, 0.60)); if (id == 14.0) return mCloth(p, vec3(0.13, 0.05, 0.025)); if (id == 15.0) return mBark(p, vec3(0.13, 0.07, 0.04)); if (id == 16.0) { Mat m = mNeon(vec3(0.10, 0.85, 0.80), 1.4); m.emi *= 0.4 + 1.2 * step(0.5, noise2(floor(p.xy * 90.0))); return m; } if (id == 18.0) return mNeon(vec3(1.0, 0.45, 0.10), 3.4); if (id == 20.0) return mGold(p); if (id == 19.0) return mat(vec3(0.16, 0.08, 0.03), 0.5); return mSteel(p, vec3(0.26, 0.30, 0.33));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, vec3(0.46, 0.95, 1.0), 0.16, vec3(0.8, 0.35, 0.08)); for (int i = 0; i < 3; i++) { float s, y; vec3 o = dr(i, s, y); vec3 e = vec3(0, 0, 0.45 * s); e.xz = rot(-y) * e.xz; col += halo(ro, rd, t, o + e, s * 0.32, vec3(0.10, 0.75, 0.90)); } rain(uv, 7.0, 0.30, 0.08, vec3(0.12, 0.17, 0.24), col);
}
