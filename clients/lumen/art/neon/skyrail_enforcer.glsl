// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Skyrail Enforcer: a ticket inspector the size of a locomotive plants itself on the monorail beam.
//@ focus 0.5 0.36 0.42
//@ exposure 1.0
//@ contrast 0.5
#define STEPS 190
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
  S.ro = vec3(-0.9, 0.55, 7.2); S.ta = vec3(0.0, 2.15, 0.0); S.focal = 2.25; S.roll = 0.05; S.far = 60.0; S.keyDir = dirAz(-48.0, 42.0); S.keyCol = vec3(1.7, 2.7, 3.2); S.rimDir = dirAz(140.0, 20.0); S.rimCol = vec3(5.0, 1.7, 0.45);
  S.skyCol = vec3(0.05, 0.12, 0.17); S.groundCol = vec3(0.14, 0.06, 0.04); S.ao = 0.35; S.fogCol = vec3(0.020, 0.060, 0.080); S.fog = 0.022; S.lp[0] = vec3(0.0, 2.35, 1.5); S.lc[0] = vec3(4.0, 2.4, 0.9); S.lr[0] = 0.45; S.lp[1] = vec3(1.95, 2.3, 1.1); S.lc[1] = vec3(5.0, 0.5, 0.25); S.lr[1] = 0.5; S.lp[2] = vec3(0.3, 1.2, -2.5); S.lc[2] = vec3(4.0, 1.6, 0.5); S.lr[2] = 0.9;
}
vec3 sky(vec3 rd) { vec3 c = skyline(rd, vec3(0.004, 0.022, 0.040), vec3(0.060, 0.21, 0.25), vec3(0.10, 0.80, 0.85), vec3(1.0, 0.40, 0.08), 0.75, 31.0); return c; }
// 0 armour, 1 dark metal, 2 headlight, 3 visor, 4 hazard paint, 5 red light, 6 beam, 7 brass, 8 train, 9 windows
vec4 bot(vec3 p) {
  p.xz = rot(-0.22) * p.xz; vec3 m = vec3(abs(p.x), p.yz), q; float d, k, g;
  // chest: the nose of a train
  q = p - vec3(0, 2.38, 0.05); q.yz = rot(-0.10) * q.yz; float nose = 0.24 * smoothstep(0.85, 0.0, abs(q.x)) - 0.22 * sq(q.y + 0.15); d = box(q - vec3(0, 0, nose * 0.5), vec3(0.88, 0.60, 0.52 + nose * 0.5), 0.16); d = max(d, 0.015 - abs(q.y + 0.10) + step(q.z, 0.2) * 9.0 * 0.0); d = max(d, -(box(vec3(abs(q.x) - 0.50, q.y - 0.10, q.z - 0.75), vec3(0.20, 0.13, 0.35), 0.05)));
  g = max(length(vec2(abs(q.x) - 0.50, q.y - 0.10) * vec2(0.8, 1.0)) - 0.10, abs(q.z - 0.52) - 0.05); vec4 r = O(d, 0.0); r = U(r, O(g, 2.0)); for (int i = 0; i < 3; i++) r = U(r, O(box(q - vec3(0, -0.24 - 0.10 * float(i), 0.74 - 0.05 * float(i)), vec3(0.40 - 0.05 * float(i), 0.026, 0.10), 0.01), 1.0)); r = U(r, O(box(q - vec3(0, 0.30, 0.55), vec3(0.24, 0.055, 0.10), 0.02), 3.0));
  k = box(p - vec3(0, 1.62, 0.0), vec3(0.42, 0.30, 0.32), 0.10); for (int i = 0; i < 3; i++) k = min(k, box(p - vec3(0, 1.50 + 0.12 * float(i), 0.02), vec3(0.47, 0.03, 0.36), 0.02)); 
  // head: low dome, one lamp, a cap
  q = (p - vec3(0, 3.30, 0.26)) / 1.18; d = max(ellipsoid(q, vec3(0.36, 0.34, 0.38)), -q.y - 0.14); d = max(d, -box(q - vec3(0, 0.03, 0.35), vec3(0.27, 0.050, 0.2), 0.02)); d = min(d, max(cyl(q - vec3(0, 0.17, 0.02), 0.41, 0.035, 0.02), -q.z - 0.6)); d = min(d, box(q - vec3(0, 0.15, 0.36), vec3(0.28, 0.022, 0.14), 0.02)); r = U(r, O(d, 0.0)); r = U(r, O(box(q - vec3(0, 0.03, 0.22), vec3(0.25, 0.035, 0.11), 0.01), 3.0)); r = U(r, O(octa(vec3(q.x, q.y - 0.26, (q.z - 0.30) * 0.6), 0.075), 7.0)); k = min(k, cyl(p - vec3(0, 3.06, 0.16), 0.27, 0.16, 0.03));
  // shoulders
  for (int i = 0; i < 2; i++) { float s = i == 0 ? -1.0 : 1.0; q = p - vec3(s * 1.22, 2.74, 0.0); q.xy = rot(s * 0.22) * q.xy; float sh = box(q, vec3(0.44, 0.34, 0.50), 0.12); sh = max(sh, 0.014 - abs(q.y + 0.10)); r = U(r, O(sh, q.y < -0.10 ? 4.0 : 0.0)); r = U(r, O(cyl(q - vec3(0, 0.42, -0.1), 0.075, 0.10, 0.02), 5.0)); k = min(k, limb(p, vec3(s * 0.8, 2.6, 0), vec3(s * 1.2, 2.6, 0), 0.22, 0.22)); r = U(r, O(box(q - vec3(s * 0.12, 0.05, 0.50), vec3(0.16, 0.10, 0.03), 0.02), 7.0)); }
  // left (viewer) arm: open hand, palm up, held out for the ticket
  vec3 E = vec3(-1.52, 1.92, 0.12), W = vec3(-1.62, 1.62, 1.35); k = min(k, limb(p, vec3(-1.30, 2.5, 0), E, 0.18, 0.16)); q = toLocal(p, mix(E, W, 0.42), W - E, vec3(0, 1, 0)); d = box(q, vec3(0.25, 0.23, 0.42), 0.09); d = max(d, 0.012 - abs(q.z - 0.10)); r = U(r, O(d, 0.0)); r = U(r, O(max(box(q, vec3(0.256, 0.236, 0.426), 0.09), abs(q.z - 0.26) - 0.07), 4.0)); k = min(k, ball(p - E, 0.21)); q = p - W - vec3(0.06, 0.02, 0.10); q.yz = rot(-0.35) * q.yz; q /= 1.25; k = min(k, box(q, vec3(0.20, 0.065, 0.20), 0.05)); for (int i = 0; i < 4; i++) { float f = float(i); vec3 a = vec3(-0.17 + 0.115 * f, 0.0, 0.16); k = min(k, limb(q, a, a + vec3(0.01, 0.03, 0.17), 0.058, 0.052)); k = min(k, limb(q, a + vec3(0.01, 0.03, 0.17), a + vec3(0.015, 0.15, 0.27), 0.052, 0.040)); } k = min(k, limb(q, vec3(0.18, 0, -0.02), vec3(0.34, 0.12, 0.10), 0.060, 0.045));
  // right arm: signal baton
  E = vec3(1.62, 1.95, 0.05); W = vec3(1.55, 1.78, 0.92); k = min(k, limb(p, vec3(1.30, 2.5, 0), E, 0.18, 0.16)); k = min(k, ball(p - E, 0.21)); q = toLocal(p, mix(E, W, 0.42), W - E, vec3(0, 1, 0)); d = box(q, vec3(0.25, 0.23, 0.38), 0.09); r = U(r, O(max(d, 0.012 - abs(q.z - 0.10)), 0.0)); r = U(r, O(max(d - 0.006, abs(q.z - 0.24) - 0.07), 4.0)); k = min(k, box(p - W, vec3(0.16, 0.15, 0.17), 0.05)); vec3 B = normalize(vec3(0.16, 1.0, 0.16)); k = min(k, limb(p, W - B * 0.35, W + B * 0.30, 0.055, 0.055)); q = toLocal(p, W, vec3(0, 0, 1) - B * 0.16, B); r = U(r, O(max(length(q.xz) - 0.085, abs(q.y - 0.82) - 0.50), 5.0)); k = min(k, max(length(q.xz) - 0.105, abs(repN(q.y - 0.82, 0.32, -2.0, 2.0)) - 0.022)); k = min(k, cyl(q - vec3(0, 1.36, 0), 0.10, 0.06, 0.02));
  // legs
  k = min(k, limb(m, vec3(0.30, 1.45, 0), vec3(0.62, 0.95, 0.12), 0.27, 0.25)); q = m - vec3(0.68, 0.50, 0.08); d = box(q, vec3(0.29, 0.46, 0.33), 0.10); d = max(d, 0.012 - abs(q.y - 0.18)); r = U(r, O(d, 0.0)); r = U(r, O(max(box(q, vec3(0.297, 0.466, 0.337), 0.10), abs(q.y + 0.10) - 0.10), 4.0)); q = m - vec3(0.62, 0.98, 0.26); r = U(r, O(box(q, vec3(0.17, 0.17, 0.12), 0.05), 0.0)); k = min(k, box(m - vec3(0.70, 0.06, 0.18), vec3(0.34, 0.12, 0.50), 0.05));
  // pipes and cables
  k = min(k, tube(m, vec3(0.30, 1.75, 0.30), vec3(0.62, 1.70, 0.55), vec3(0.72, 2.05, 0.45), 0.040, 0.040)); r = U(r, O(k, 1.0)); return r;
}
vec4 map(vec3 p) {
  float bd = box(p - vec3(0.0, 1.80, 0.35), vec3(2.4, 2.15, 2.0), 0.0); vec4 r = bd > 0.4 ? O(bd, 1.0) : bot(p); vec3 b = p; b.x -= 0.10 * sq(min(p.z, 0.0)) * 0.55; float bm = box(b - vec3(0, -0.45, -6.0), vec3(1.25, 0.38, 16.0), 0.05); bm = min(bm, box(vec3(abs(b.x) - 1.10, b.y + 0.02, b.z + 6.0), vec3(0.07, 0.10, 16.0), 0.02)); bm = min(bm, box(vec3(b.x, b.y + 1.4, rep(b.z + 2.0, 7.0)), vec3(0.55, 0.75, 0.6), 0.05)); r = U(r, O(bm * 0.85, 6.0)); r = U(r, O(max(length(vec2(abs(b.x) - 1.10, b.y - 0.085)) - 0.022, abs(b.z + 6.0) - 16.0) * 0.8, 5.0));
  // the train he has stopped
  vec3 t = b - vec3(0.0, 1.02, -9.5); float nz = 0.8 * sq(t.y * 0.75) + 0.4 * t.x * t.x; float tr = box(t - vec3(0, 0, -4.0), vec3(1.15, 1.10, 6.0 - nz), 0.30); r = U(r, O(tr * 0.7, 8.0)); return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 6.0) return 0.02 * fbm(p * 5.0, 4); return 0.012 * fbm(p * 9.0, 4) + 0.006 * step(0.985, noise(p * 7.0)); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mat(mix(vec3(0.02, 0.17, 0.19), vec3(0.04, 0.36, 0.38), fbm(p * 3.0, 4)), 0.38); m.metal = 0.35; m.wear = 1.0; float gr = smoothstep(0.55, 0.75, fbm(p * vec3(6, 1.6, 6), 4)); m.col *= 1.0 - 0.7 * gr; return m; } if (id == 1.0) { Mat m = mSteel(p, vec3(0.34, 0.38, 0.42)); m.rough = 0.48; m.metal = 0.6; return m; } if (id == 2.0) return mNeon(vec3(1.0, 0.78, 0.42), 4.0); if (id == 3.0) return mNeon(vec3(1.0, 0.48, 0.08), 3.6); if (id == 4.0) { Mat m = mat(step(0.0, sin((p.x + p.y * 1.0 + p.z) * 26.0)) > 0.5 ? vec3(0.80, 0.36, 0.02) : vec3(0.02), 0.5); m.wear = 1.0; return m; } if (id == 5.0) return mNeon(vec3(1.0, 0.09, 0.05), 3.4);
  if (id == 6.0) { Mat m = mStone(p, vec3(0.055, 0.07, 0.085), 1.5); m.rough = 0.35; return m; } if (id == 7.0) return mGold(p); Mat m = mSteel(p, vec3(0.30, 0.34, 0.38)); vec3 t = p; t.x -= 0.055 * sq(p.z); m.emi = vec3(1.0, 0.65, 0.28) * (3.0 * smoothstep(0.17, 0.12, length(vec2(abs(t.x) - 0.72, p.y - 0.55))) + 0.55 * step(abs(p.y - 1.45), 0.30) * step(abs(t.x), 0.8)); return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 a = vec3(0.50, 2.42, 0.85); for (int i = 0; i < 2; i++) { vec3 o = a; if (i == 1) o.x = -o.x; o.xz = rot(0.22) * o.xz; col += halo(ro, rd, t, o, 0.22, vec3(0.95, 0.60, 0.22)); } col += halo(ro, rd, t, vec3(4.6, 0.75, -8.6), 1.1, vec3(0.28, 0.14, 0.05)); rain(uv, 3.0, 0.36, -0.12, vec3(0.13, 0.20, 0.22), col); embers(uv, 4.0, 4.0, 0.0030, vec2(0.4, 0.7), vec3(2.4, 0.8, 0.15), 3.0, col, z);
}
