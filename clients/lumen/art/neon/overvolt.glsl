// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Overvolt: a rooftop transformer lets go; its warning sign burns first.
//@ focus 0.5 0.38 0.40
//@ exposure 0.95
//@ contrast 0.5
#define STEPS 170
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
void scene() {
  S.ro = vec3(-0.7, 0.75, 5.6); S.ta = vec3(0.0, 1.55, 0.0); S.focal = 2.15; S.roll = -0.10; S.far = 60.0; S.keyDir = dirAz(20.0, 60.0); S.keyCol = vec3(1.9, 1.2, 1.1); S.rimDir = dirAz(-140.0, 25.0); S.rimCol = vec3(0.4, 0.8, 2.6);
  S.skyCol = vec3(0.08, 0.04, 0.10); S.groundCol = vec3(0.10, 0.03, 0.03); S.ao = 0.25; S.fogCol = vec3(0.09, 0.020, 0.05); S.fog = 0.02; S.lp[0] = vec3(0.95, 1.15, 1.15); S.lc[0] = vec3(5.0, 2.0, 0.8); S.lr[0] = 0.42; S.lp[1] = vec3(-0.95, 2.75, 0.1); S.lc[1] = vec3(6.0, 2.0, 0.7); S.lr[1] = 0.45; S.lp[2] = vec3(0.95, 2.75, 0.1); S.lc[2] = S.lc[1]; S.lr[2] = 0.45; S.lp[3] = vec3(0, 0.3, 1.6); S.lc[3] = vec3(4.0, 1.0, 0.3); S.lr[3] = 0.5;
}
vec3 sky(vec3 rd) { vec3 c = skyline(rd, vec3(0.020, 0.008, 0.045), vec3(0.15, 0.030, 0.060), vec3(0.15, 0.55, 1.0), vec3(1.0, 0.25, 0.10), 0.42, 61.0); vec4 k = cumulus(rd, normalize(vec3(0.0, 0.25, -1)), 2.4, 0.55, vec3(0.55, 0.13, 0.08), vec3(0.030, 0.008, 0.035), 8.0); float up = smoothstep(0.26, 0.5, rd.y); return mix(c, k.rgb, k.a * up); }
// 2D lightning glyph on the plate
float zap(vec2 p) { float a = tri2(p, vec2(0.12, 0.46), vec2(-0.24, -0.06), vec2(0.06, -0.02)), b = tri2(p, vec2(-0.12, -0.50), vec2(0.24, 0.08), vec2(-0.06, 0.04)); return min(a, b); }
vec3 plate(vec3 p) { vec3 q = p - vec3(0.12, 1.72, 0.62); q.xy = rot(0.02) * q.xy; q.yz = rot(-0.12) * q.yz; q.z += 0.22 * sq(max(q.x - 0.1, 0.0)) * 2.0 - 0.10 * noise(q * 2.5); return q; }
float eaten(vec2 q) { return 0.56 - length(q - vec2(0.86, -0.66)) - 0.42 * (fbm2(q * 4.0 + 3.0, 4) - 0.45); }
// 0 tank, 1 porcelain, 2 copper, 3 plate, 4 floor, 5 fence, 6 pipe
vec4 map(vec3 p) {
  vec4 r = O(p.y, 4.0); vec3 q = p - vec3(0, 0.95, -0.25); float d = box(q, vec3(1.05, 0.90, 0.55), 0.08); d = min(d, box(vec3(rep(q.x, 0.21), q.y + 0.05, q.z), vec3(0.055, 0.72, 0.66), 0.03) + max(abs(q.x) - 1.0, 0.0)); d = min(d, box(q - vec3(0, 0.90, 0), vec3(1.14, 0.05, 0.64), 0.02)); d = min(d, cyl((p - vec3(0, 2.18, -0.75)).yxz, 0.24, 0.95, 0.05)); r = U(r, O(d, 0.0));
  for (int i = 0; i < 3; i++) { float x = -0.92 + 0.92 * float(i); vec3 e = p - vec3(x, 1.85, -0.15); e.xy = rot((x) * 0.22) * e.xy; float l = length(e.xz), sk = 0.10 + 0.105 * pow(abs(fract(e.y * 7.0) - 0.0), 0.6) * (1.0 - 0.35 * sat(e.y)); r = U(r, O(max(l - sk, abs(e.y - 0.46) - 0.46) * 0.6, 1.0)); r = U(r, O(min(cyl(e - vec3(0, 0.98, 0), 0.075, 0.09, 0.02), ball(e - vec3(0, 1.10, 0), 0.085)), 2.0)); }
  // plate: a triangle with a rolled edge, its corner burning away
  q = plate(p); float t = tri2(q.xy, vec2(0, 0.86), vec2(-0.92, -0.70), vec2(0.92, -0.70)) - 0.06; float pl = max(max(t, abs(q.z) - 0.018), eaten(q.xy) * 0.5); pl = min(pl, max(max(abs(t + 0.02) - 0.022, abs(q.z) - 0.045), eaten(q.xy) * 0.5)); r = U(r, O(pl * 0.75, 3.0));
  // torn cables
  r = U(r, O(min(tube(p, vec3(-1.0, 1.4, 0.2), vec3(-1.9, 0.6, 0.6), vec3(-1.45, 0.06, 1.3), 0.055, 0.055), min(tube(p, vec3(0.9, 1.0, 0.3), vec3(1.7, 1.3, 0.8), vec3(1.55, 0.35, 1.25), 0.05, 0.045), tube(p, vec3(0.3, 0.06, 1.6), vec3(-0.6, 0.02, 2.4), vec3(-1.9, 0.06, 1.9), 0.055, 0.055))), 6.0));
  vec3 f = p - vec3(0, 0, -1.6); float w = min(abs(rep(f.x + f.y, 0.22)), abs(rep(f.x - f.y, 0.22))) * 0.7 - 0.010; w = max(max(w, abs(f.z) - 0.012), f.y - 1.5); w = min(w, limb(vec3(rep(f.x, 1.6), f.yz), vec3(0), vec3(0, 1.6, 0), 0.04, 0.04)); w = min(w, max(length(f.yz - vec2(1.5, 0)) - 0.035, abs(p.x) - 6.0)); r = U(r, O(w, 5.0)); return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 4.0) return 0.008 * fbm2(p.xz * 4.0, 5); if (id == 1.0) return 0.0; return 0.014 * fbm(p * 8.0, 5); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mat(mix(vec3(0.085, 0.105, 0.115), vec3(0.17, 0.065, 0.025), smoothstep(0.48, 0.62, fbm(p * vec3(3.5, 1.4, 3.5), 5))), 0.5); m.metal = 0.3; m.wear = 1.0; return m; } if (id == 1.0) { Mat m = mat(vec3(0.27, 0.10, 0.055), 0.16); m.wear = 0.4; m.emi = vec3(1.0, 0.25, 0.05) * 0.5 * smoothstep(2.2, 2.9, p.y); return m; } if (id == 2.0) { Mat m = mNeon(vec3(1.0, 0.62, 0.28), 3.5); return m; }
  if (id == 3.0) { vec3 q = plate(p); float t = tri2(q.xy, vec2(0, 0.86), vec2(-0.92, -0.70), vec2(0.92, -0.70)) - 0.06, e = -eaten(q.xy); vec3 c = mix(vec3(0.85, 0.36, 0.02), vec3(0.015), max(smoothstep(-0.10, -0.115, t) * smoothstep(-0.165, -0.155, t), smoothstep(0.008, -0.008, zap((q.xy + vec2(0.0, 0.14)) * 1.15)))); float so = smoothstep(0.34, 0.05, e + 0.12 * fbm2(q.xy * 7.0, 4)); c = mix(c, vec3(0.012, 0.008, 0.008), so * 0.95); Mat m = mat(c, 0.42); m.wear = 0.8; m.emi = mix(vec3(1.0, 0.10, 0.01), vec3(1.0, 0.55, 0.12), smoothstep(0.05, 0.0, e)) * 4.0 * smoothstep(0.10, 0.0, e); return m; }
  if (id == 4.0) { Mat m = mWater(vec3(0.012, 0.010, 0.016)); m.mirror = 0.35 + 0.6 * smoothstep(0.40, 0.55, noise2(p.xz * 1.2)); m.rough = 0.15; return m; } if (id == 5.0) return mSteel(p, vec3(0.14, 0.13, 0.17)); return mat(vec3(0.02), 0.45);
}
float forks(vec2 uv, vec2 a, vec2 b, float s, float j, float w) { float o = bolt2(uv, a, b, s, j, w); vec2 m = mix(a, b, 0.42) + 0.02, d = b - a; o += 0.55 * bolt2(uv, m, m + rot(0.7) * d * 0.40, s + 3.0, j * 0.6, w * 0.6); m = mix(a, b, 0.66); o += 0.5 * bolt2(uv, m, m + rot(-0.8) * d * 0.30, s + 6.0, j * 0.5, w * 0.55); return o; }
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec2 L = vec2(-0.41, 0.56), M = vec2(0.02, 0.60), R = vec2(0.45, 0.52); vec3 w = vec3(1.0, 0.36, 0.10);
  col += w * 1.3 * (0.05 / (sq(uv.x + 0.0) * 2.0 + sq(uv.y - 0.62) * 5.0 + 0.10)) * 0.55;
  float b = forks(uv, L, vec2(-0.62, 1.05), 2.0, 0.09, 0.012) + forks(uv, M, vec2(0.12, 1.06), 5.0, 0.10, 0.017) + forks(uv, R, vec2(0.70, 0.98), 7.0, 0.09, 0.012) + 0.8 * bolt2(uv, L, M, 11.0, 0.10, 0.009) + 0.8 * bolt2(uv, M, R, 13.0, 0.10, 0.009);
  b += 0.9 * forks(uv, R, vec2(0.62, -0.42), 17.0, 0.10, 0.009) + 0.8 * bolt2(uv, L, vec2(-0.60, -0.30), 19.0, 0.10, 0.008); col += mix(w, vec3(1.0, 0.85, 0.7), sat(b * 0.18)) * min(b, 7.0) * 0.62;
  col += halo(ro, rd, t, vec3(0.62, 1.32, 0.75), 0.22, vec3(0.9, 0.28, 0.05)); embers(uv, 3.0, 5.0, 0.0050, vec2(0.5, 0.8), vec3(3.0, 1.0, 0.2), 1.6, col, z); rain(uv, 2.0, 0.20, 0.08, vec3(0.16, 0.10, 0.12), col);
}
