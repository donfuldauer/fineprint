// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Midnight Download: two slabs of stolen light almost finished loading, and someone at the door.
//@ focus 0.5 0.38 0.42
//@ exposure 1.05
//@ contrast 0.45
#define STEPS 170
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
  S.ro = vec3(0.55, 1.95, 4.9); S.ta = vec3(0.0, 1.22, 0.0); S.focal = 2.25; S.far = 60.0; S.keyDir = dirAz(172.0, 34.0); S.keyCol = vec3(0.9, 1.1, 2.6); S.rimDir = dirAz(25.0, 30.0); S.rimCol = vec3(1.0, 0.36, 0.12);
  S.skyCol = vec3(0.035, 0.045, 0.13); S.groundCol = vec3(0.05, 0.025, 0.06); S.ao = 0.25; S.lp[0] = vec3(-0.42, 1.65, -0.45); S.lc[0] = vec3(0.3, 2.6, 3.4); S.lr[0] = 0.5; S.lp[1] = vec3(0.42, 1.65, -0.45); S.lc[1] = vec3(1.6, 0.7, 3.6); S.lr[1] = 0.5;
}
vec3 sky(vec3 rd) { vec3 c = skyline(rd, vec3(0.008, 0.012, 0.055), vec3(0.055, 0.040, 0.15), vec3(0.2, 0.7, 1.0), vec3(0.9, 0.2, 0.8), 0.05, 83.0); return c; }
float person2(vec2 p) { float d = length(p - vec2(0, 1.62)) - 0.14; d = min(d, seg2(p, vec2(0, 1.36), vec2(0, 0.95)) - 0.22); d = min(d, seg2(p, vec2(-0.10, 0.9), vec2(-0.16, 0)) - 0.10); d = min(d, seg2(p, vec2(0.10, 0.9), vec2(0.18, 0)) - 0.10); return min(d, min(seg2(p, vec2(0.26, 1.36), vec2(0.36, 0.8)), seg2(p, vec2(-0.26, 1.36), vec2(-0.36, 0.8))) - 0.065); }
// 0 floor, 1 racks, 2 window wall, 3 slab left, 4 slab right, 5 hoodie, 6 chair, 7 desk, 8 headset, 9 cyan light, 10 cable
vec4 map(vec3 p) {
  vec4 r = O(p.y, 0.0); vec3 m = vec3(abs(p.x), p.yz);
  float d = box(vec3(m.x - 1.95, p.y - 1.5, p.z + 0.5), vec3(0.48, 1.55, 2.4), 0.02); d = max(d, -box(vec3(m.x - 1.45, rep(p.y - 0.15, 0.30), rep(p.z, 0.80)), vec3(0.10, 0.125, 0.36), 0.01)); r = U(r, O(d, 1.0));
  // round window
  vec3 q = p - vec3(0, 1.85, -3.0); float R = length(q.xy); d = max(box(q, vec3(2.5, 2.6, 0.12), 0.0), 1.62 - R); d = min(d, max(abs(R - 1.62) - 0.09, abs(q.z) - 0.2)); d = min(d, max(min(abs(q.x + 0.55), abs(q.y - 0.55)) - 0.035, max(R - 1.65, abs(q.z) - 0.06))); r = U(r, O(d, 2.0));
  // desk
  d = box(p - vec3(0, 0.80, -0.55), vec3(1.25, 0.035, 0.42), 0.01); d = min(d, box(vec3(m.x - 1.10, p.y - 0.4, p.z + 0.55), vec3(0.05, 0.4, 0.35), 0.01)); d = min(d, box(p - vec3(-0.85, 0.95, -0.5), vec3(0.16, 0.13, 0.22), 0.02)); d = min(d, cyl(p - vec3(0.86, 0.90, -0.4), 0.055, 0.07, 0.01)); r = U(r, O(d, 7.0));
  // two floating slabs, each still short of its last corner
  for (int i = 0; i < 2; i++) { float s = i == 0 ? -1.0 : 1.0; vec3 e = p - vec3(s * 0.46, 1.78, -0.75); e.xz = rot(s * 0.28) * e.xz; float w = box(e, vec3(0.36, 0.56, 0.014), 0.012); vec2 g = floor(e.xy / 0.06); float miss = step(0.42 + 0.25 * hash2(g + 5.0 + s * 9.0), (e.y * 0.9 + s * e.x) * 1.0); w = max(w, miss > 0.5 ? 0.02 : -1.0); r = U(r, O(w * 0.8, i == 0 ? 3.0 : 4.0)); r = U(r, O(max(abs(box2(e.xy, vec2(0.39, 0.59))) - 0.006, abs(e.z) - 0.008), 9.0)); }
  // hacker from behind
  q = p - vec3(0.02, 0.0, 0.42); if (length(q - vec3(0, 0.9, 0)) < 1.2) {
    d = limb(q, vec3(0, 0.62, 0.02), vec3(0, 1.05, -0.02), 0.20, 0.20); d = smin(d, limb(q, vec3(0.20, 1.16, -0.04), vec3(-0.20, 1.16, -0.04), 0.115, 0.115), 0.12); vec3 a = vec3(abs(q.x), q.yz); d = smin(d, limb(a, vec3(0.24, 1.13, -0.04), vec3(0.36, 0.88, -0.22), 0.10, 0.085), 0.05); d = smin(d, limb(a, vec3(0.36, 0.88, -0.22), vec3(0.18, 0.88, -0.58), 0.085, 0.06), 0.04); d += 0.010 * sin(q.y * 38.0 + 9.0 * noise(q * 7.0)); vec3 h = toLocal(q, vec3(0, 1.40, -0.06), vec3(0.05, 0.16, -1), vec3(0, 1, 0)) / 0.135; d = smin(d, hood(h) * 0.135, 0.04); r = U(r, O(d, 5.0));
    r = U(r, O(min(cyl(vec3(abs(h.x) - 1.30, h.y, h.z + 0.05).yxz, 0.46, 0.17, 0.06), max(abs(length(h.xy - vec2(0, 0.05)) - 1.45) - 0.07, max(abs(h.z + 0.05) - 0.14, -h.y))) * 0.135, 8.0)); r = U(r, O(torus(vec3(abs(h.x) - 1.47, h.y, h.z + 0.05).yxz, 0.30, 0.05) * 0.135, 9.0));
    d = max(abs(length(q.xz - vec2(0, -0.12)) - 0.40) - 0.035, max(abs(q.y - 0.72) - 0.27 + 0.15 * q.x * q.x * 4.0, -q.z + 0.02)); d = min(d, box(q - vec3(0, 0.45, 0.0), vec3(0.32, 0.05, 0.30), 0.03)); d = min(d, limb(q, vec3(0, 0.1, 0), vec3(0, 0.45, 0), 0.04, 0.04)); float id; vec2 k = polar(q.xz, 5.0, id); d = min(d, limb(vec3(k.x, q.y, k.y), vec3(0, 0.12, 0), vec3(0.36, 0.05, 0), 0.03, 0.025)); r = U(r, O(d, 6.0)); } else r.x = min(r.x, length(q - vec3(0, 0.9, 0)) - 1.05);
  for (int i = 0; i < 5; i++) { float f = float(i), s = i % 2 == 0 ? 1.0 : -1.0; r = U(r, O(tube(p, vec3(s * 0.6, 0.75, -0.6), vec3(s * (0.5 + 0.2 * f), -0.12, 0.2 + 0.25 * f), vec3(s * 1.5, 0.05, 0.4 + 0.3 * f), 0.020, 0.020), 10.0)); } return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 5.0) return 0.008 * fbm(p * 16.0, 4); if (id == 0.0) return 0.006 * fbm2(p.xz * vec2(3, 14), 4); return 0.006 * fbm(p * 10.0, 3); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mat(vec3(0.045, 0.035, 0.065), 0.22); vec2 q = p.xz; float y = 4.1 - q.y, x = (q.x - 0.55 + 0.16 * y) / (1.0 + 0.16 * y); float door = smoothstep(0.50, 0.46, abs(x)) * smoothstep(4.0, 2.0, y); float sh = smoothstep(-0.02, 0.03, person2(vec2(x * 0.98, y * 0.62))); m.emi = vec3(1.0, 0.36, 0.07) * 0.85 * door * mix(0.03, 1.0, sh); m.bump = 0.5; return m; }
  if (id == 1.0) { Mat m = mSteel(p, vec3(0.13, 0.14, 0.20)); vec2 g = vec2(p.z * 22.0, p.y * 20.0), c = floor(g), f = fract(g) - 0.5; float on = step(0.72, hash2(c + 3.0 + step(0.0, p.x) * 50.0)) * smoothstep(0.30, 0.22, length(f)) * step(1.5, abs(p.x)); vec3 t = hash2(c + 21.0) > 0.75 ? vec3(1.0, 0.25, 0.12) : hash2(c + 21.0) > 0.35 ? vec3(0.15, 0.85, 1.0) : vec3(0.45, 0.30, 1.0); m.emi = t * on * 2.2; return m; }
  if (id == 2.0) return mSteel(p, vec3(0.14, 0.13, 0.22));
  if (id == 3.0 || id == 4.0) { float s = id == 3.0 ? -1.0 : 1.0; vec3 e = p - vec3(s * 0.46, 1.78, -0.75); e.xz = rot(s * 0.28) * e.xz; vec3 a = id == 3.0 ? vec3(0.06, 0.62, 0.95) : vec3(0.45, 0.20, 1.0); vec2 g = floor(e.xy / vec2(0.030, 0.045)); float tx = step(0.40, noise2(g * vec2(0.6, 1.0) + s * 20.0)) * step(0.3, fract(e.y / 0.045)) * step(e.y, 0.02) * step(-0.42, e.y); vec2 o = e.xy - vec2(0, 0.24); float r = length(o), pic = id == 3.0 ? smoothstep(0.012, 0.0, abs(r - 0.17) - 0.012) + smoothstep(0.012, 0.0, abs(max(abs(o.x) + abs(o.y), 0.0) - 0.12) - 0.012) : smoothstep(0.012, 0.0, abs(hexPrism(o, 0.16)) - 0.012) + smoothstep(0.010, 0.0, r - 0.05); Mat m = mNeon(a, 0.42); m.emi += mix(a, vec3(1), 0.35) * (2.4 * sat(pic) + 1.1 * tx); m.ink = 0.3; return m; }
  if (id == 5.0) return mCloth(p, vec3(0.055, 0.060, 0.16)); if (id == 8.0) return mSteel(p, vec3(0.35, 0.36, 0.45)); if (id == 9.0) return mNeon(vec3(0.25, 0.80, 1.0), 2.4); if (id == 7.0) return mStone(p, vec3(0.06, 0.055, 0.10), 3.0); return mat(vec3(0.030, 0.028, 0.045), 0.45);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  float s = (-3.4 - ro.z) / rd.z; vec3 h = ro + rd * s; if (t > s) { vec2 e = h.xy - vec2(0.35, 2.15); float r = length(e); vec4 m = moonDisc(normalize(vec3(e, -3.0)), vec3(0, 0, -1), 0.36, vec3(0.75, 0.80, 1.25), 0.0); col = mix(col, m.rgb, m.a); col += vec3(0.20, 0.22, 0.55) * exp(-r * 1.3) * (1.0 - m.a); }
  // loading ring between the slabs, two ticks short of full
  s = (-0.70 - ro.z) / rd.z; h = ro + rd * s; vec2 q = h.xy - vec2(0.0, 1.78); float r = length(q), a = fract(atan(q.x, q.y) / TAU + 1.0); 
  col += halo(ro, rd, t, S.lp[0], 0.5, vec3(0.015, 0.10, 0.15)) + halo(ro, rd, t, S.lp[1], 0.5, vec3(0.07, 0.03, 0.15)); embers(uv, 6.0, 7.0, 0.0026, vec2(0.0, 1.0), vec3(0.3, 1.2, 2.0), 3.5, col, z);
}
