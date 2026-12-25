// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Null Route: a spell of orange light meets a ring of perfect nothing and comes apart into dead pixels.
//@ focus 0.5 0.36 0.42
//@ exposure 1.0
//@ contrast 0.5
#define STEPS 180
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
const vec3 C = vec3(0.0, 2.65, -1.2);
void scene() {
  S.ro = vec3(-1.1, 0.95, 7.6); S.ta = vec3(0.05, 2.05, 0.0); S.focal = 2.05; S.far = 60.0; S.keyDir = dirAz(170.0, 30.0); S.keyCol = vec3(0.7, 3.4, 4.2); S.rimDir = dirAz(-60.0, 20.0); S.rimCol = vec3(3.0, 1.0, 0.3);
  S.skyCol = vec3(0.03, 0.08, 0.13); S.groundCol = vec3(0.04, 0.05, 0.07); S.ao = 0.25; S.fogCol = vec3(0.008, 0.04, 0.06); S.fog = 0.02; S.lp[0] = vec3(-1.3, 1.9, 0.9); S.lc[0] = vec3(5.0, 1.8, 0.4); S.lr[0] = 0.5; S.lp[1] = C + vec3(0, -1.3, 0.8); S.lc[1] = vec3(0.3, 3.0, 3.6); S.lr[1] = 0.7; S.lp[2] = vec3(0.15, 1.9, 2.0); S.lc[2] = vec3(0.4, 3.6, 4.4); S.lr[2] = 0.45; S.lp[3] = vec3(1.3, 1.2, 3.4); S.lc[3] = vec3(2.4, 0.9, 0.3); S.lr[3] = 0.4;
}
vec3 sky(vec3 rd) { return skyline(rd, vec3(0.003, 0.014, 0.030), vec3(0.015, 0.085, 0.115), vec3(0.10, 0.80, 0.90), vec3(1.0, 0.45, 0.12), 0.60, 73.0); }
Fig pose() { Fig f = figStand(); f.face = vec3(0, 0.15, 1); f.ftL = vec3(0.30, 0.05, 0.12); f.knL = vec3(0.22, 0.48, 0.14); f.ftR = vec3(-0.28, 0.05, -0.22); f.knR = vec3(-0.18, 0.5, 0.0); f.hip = vec3(0, 0.90, -0.02); f.hpL.y = 0.86; f.hpR.y = 0.86; f.elL = vec3(0.30, 1.50, 0.26); f.haL = vec3(0.24, 1.66, 0.55); f.elR = vec3(-0.44, 1.22, -0.10); f.haR = vec3(-0.52, 0.98, 0.06); return f; }
vec3 ring(vec3 p) { vec3 q = p - C; q.xz = rot(-0.20) * q.xz; return q; }
// 0 roof, 1 ring metal, 2 cyan light, 3 nothing, 4 dead pixels, 5 coat, 6 parapet, 7 amber
vec4 map(vec3 p) {
  vec4 r = O(p.y, 0.0); vec3 q = ring(p); float id; vec2 k = polar(q.xy, 12.0, id); float R = length(q.xy);
  if (abs(q.z) < 0.7 && R < 2.4) {
    float d = box(vec3(k.x - 1.62, k.y, q.z), vec3(0.16, 0.36, 0.17), 0.04); d = min(d, box(vec3(k.x - 1.84, k.y, q.z), vec3(0.09, 0.20, 0.12), 0.03)); d = min(d, max(box(vec3(k.x - 1.42, k.y, q.z), vec3(0.10, 0.22, 0.10), 0.02), -(k.x - 1.36 - abs(k.y) * 0.5))); r = U(r, O(d, 1.0)); r = U(r, O(length(vec2(R - 1.36, q.z)) - 0.022, 2.0)); r = U(r, O(box(vec3(k.x - 1.62, abs(k.y) - 0.24, q.z - 0.17), vec3(0.10, 0.014, 0.014), 0.0), 2.0)); r = U(r, O(cyl((vec3(k.x - 1.62, k.y, q.z - 0.17)).xzy, 0.05, 0.02, 0.01), mod(id + 12.0, 3.0) < 0.5 ? 7.0 : 2.0)); r = U(r, O(max(abs(q.z + 0.03) - 0.015, R - 1.35), 3.0));
  } else r.x = min(r.x, max(max(abs(q.z) - 0.35, R - 2.05), 0.25));
  // stays that hold the ring
  r = U(r, O(min(limb(q, vec3(1.35, 1.3, 0), vec3(4.5, 3.6, -0.6), 0.035, 0.035), min(limb(q, vec3(-1.35, 1.3, 0), vec3(-4.5, 3.6, -0.6), 0.035, 0.035), min(limb(q, vec3(1.45, -1.2, 0), vec3(2.0, -2.7, 0.0), 0.10, 0.14), limb(q, vec3(-1.45, -1.2, 0), vec3(-2.0, -2.7, 0.0), 0.10, 0.14)))), 1.0));
  // pixels
  { vec3 e = q - vec3(-0.42, -0.08, 0.75); if (length(e) < 1.5) { float s = 0.13; vec3 g = floor(e / s), c = (g + 0.5) * s, h = hash33(g + 0.5); float l = length(c * vec3(1, 1, 1.4)); float w = s * 0.46 * (0.35 + 0.65 * h.y) * smoothstep(1.35, 0.35, l); if (h.x < 0.50 - 0.42 * l) r = U(r, O(box(e - c - (h - 0.5) * 0.03, vec3(w), 0.004), 4.0)); r.x = min(r.x, max(s * 0.42, length(e) - 1.4)); } else r.x = min(r.x, length(e) - 1.35); }
  // the one who said no
  vec3 m = p - vec3(0.62, 0.0, 2.75); m.xz = rot(PI + 0.35) * m.xz; m /= 0.86; if (length(m - vec3(0, 1, 0)) < 1.5) { Fig f = pose(); float b = figBody(m, f); b = smin(b, robe(m, vec3(0, 1.46, 0), vec3(0.10, 0.28, -0.22), 0.15, 0.44, 1.0, 0.7, 2.0), 0.02); b = smin(b, limb(m, f.shL, f.elL, 0.09, 0.08), 0.03); b = smin(b, limb(m, f.shR, f.elR, 0.09, 0.08), 0.03); vec3 h = toLocal(m, f.head, f.face, vec3(0, 1, 0)) / 0.125; b = smin(b, hood(h) * 0.125, 0.03); r = U(r, O(b * 0.86, 5.0)); r = U(r, O(torus(toLocal(m, mix(f.elL, f.haL, 0.65), vec3(0.1, 1, 0), f.haL - f.elL), 0.055, 0.014) * 0.86, 2.0)); } else r.x = min(r.x, (length(m - vec3(0, 1, 0)) - 1.3) * 0.86);
  r = U(r, O(box(p - vec3(0, 0.12, -2.6), vec3(6, 0.20, 0.16), 0.02), 6.0)); r = U(r, O(box(p - vec3(2.35, 0.35, 0.9), vec3(0.45, 0.40, 0.4), 0.03), 6.0)); return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 3.0 || id == 4.0) return 0.0; return 0.010 * fbm(p * 9.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mWater(vec3(0.006, 0.012, 0.018)); m.mirror = 0.4 + 0.55 * smoothstep(0.42, 0.52, noise2(p.xz * 1.1)); m.rough = 0.12; return m; } if (id == 1.0) return mSteel(p, vec3(0.18, 0.26, 0.30)); if (id == 2.0) return mNeon(vec3(0.10, 0.90, 1.0), 3.0); if (id == 7.0) return mNeon(vec3(1.0, 0.4, 0.08), 3.0);
  if (id == 3.0) { vec3 q = ring(p); float R = length(q.xy); Mat m = mat(vec3(0.001), 0.9); m.bump = 0.0; m.ink = 0.0; vec2 u = q.xy * 7.0, a = mod(u, vec2(1, 1.732)) - vec2(0.5, 0.866), b = mod(u - vec2(0.5, 0.866), vec2(1, 1.732)) - vec2(0.5, 0.866), g = dot(a, a) < dot(b, b) ? a : b; g = abs(g); float hx = max(dot(g, vec2(0.5, 0.866)), g.x); float w = exp(-6.0 * abs(R - 0.55 - 0.35 * noise(vec3(q.xy * 2.0, 1.0)))); m.emi = vec3(0.05, 0.75, 0.95) * (smoothstep(0.455, 0.49, hx) * (0.9 * w + 0.9 * smoothstep(0.75, 1.35, R)) + 0.55 * smoothstep(0.95, 1.36, R)); return m; }
  if (id == 4.0) { vec3 e = ring(p) - vec3(-0.42, -0.08, 0.75); vec3 h = hash33(floor(e / 0.13) + 0.5); float l = length(e); return mNeon(mix(vec3(1.0, 0.42, 0.07), vec3(0.20, 0.22, 0.24), smoothstep(0.25, 0.95, l + 0.35 * (h.z - 0.5))), mix(3.4, 0.35, smoothstep(0.2, 0.95, l))); } if (id == 5.0) return mCloth(p, vec3(0.09, 0.20, 0.27)); return mStone(p, vec3(0.05, 0.07, 0.085), 2.5);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 a = C + vec3(-0.50, -0.08, 0.62), b = vec3(-4.2, 0.9, 5.5); col += haloLine(ro, rd, t, b, a, 0.10, vec3(2.6, 0.85, 0.14)); vec3 sd = vec3(0, 0.16, 0); for (int i = 0; i < 4; i++) { float f = float(i); vec3 o = vec3(0.10 * sin(f * 2.4), 0.26 * cos(f * 2.4), 0.0); col += haloLine(ro, rd, t, b + o * 2.5, a + o * 0.6, 0.022, vec3(2.6, 0.8, 0.16)); } col += halo(ro, rd, t, a, 0.26, vec3(0.75, 0.26, 0.05)); rain(uv, 5.0, 0.24, 0.04, vec3(0.08, 0.15, 0.18), col);
}
