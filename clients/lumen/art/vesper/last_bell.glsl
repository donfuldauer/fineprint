// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The Last Bell: a cracked bell the size of a cathedral tolls once, and the city comes apart around the sound.
//@ focus 0.5 0.36 0.46
//@ exposure 0.95
//@ contrast 0.6
//@ bloom 1.1
//@ inkCol 0.08 0.03 0.12
#define STEPS 200
#define STEPK 0.8

const vec3 BC = vec3(0.0, 4.15, 0.0); const float BS = 2.05;
void scene() {
  S.ro = vec3(0.9, 3.0, 11.5); S.ta = vec3(0.0, 4.35, 0.0); S.focal = 2.05; S.roll = 0.05; S.far = 90.0;
  S.keyDir = normalize(vec3(-0.70, 0.55, 0.50)); S.keyCol = vec3(1.6, 1.15, 1.75); S.keySoft = 0.08; S.rimDir = normalize(vec3(0.45, 0.30, -0.85)); S.rimCol = vec3(4.2, 2.3, 1.1);
  S.skyCol = vec3(0.075, 0.055, 0.135); S.groundCol = vec3(0.42, 0.21, 0.055); S.ao = 0.55; S.fogCol = vec3(0.060, 0.028, 0.080); S.fog = 0.018; S.fogY = 0.10; S.fogTop = 1.0;
  S.lp[0] = BC + vec3(0, -0.15, 0.0); S.lc[0] = vec3(4.5, 2.5, 0.8); S.lr[0] = 1.1; S.lp[1] = vec3(0, 0.9, 1.0); S.lc[1] = vec3(5.0, 2.7, 0.8); S.lr[1] = 1.5; S.lp[2] = BC + vec3(0.8, 1.3, 1.9); S.lc[2] = vec3(3.0, 1.6, 0.5); S.lr[2] = 0.45;
}
vec3 sky(vec3 rd) {
  vec3 fw = normalize(S.ta - S.ro), rt = normalize(cross(fw, vec3(0, 1, 0))), up = cross(rt, fw); vec2 e = vec2(dot(rd, rt), dot(rd, up)) / max(dot(rd, fw), 0.05) - vec2(-0.03, 0.10); float l = length(e), a = atan(e.y, e.x);
  // clouds dragged into a wheel round the bell
  float s = a + 1.9 * log(l + 0.06); vec2 q = vec2(cos(s), sin(s)) * (1.6 + l * 2.6); float n = fbm2(warp2(q, 1.4, 0.35) + 4.0, 6), m = ridged2(q * 1.5 + 9.0, 5); vec3 c = mix(vec3(0.014, 0.008, 0.032), vec3(0.17, 0.075, 0.20), smoothstep(0.36, 0.72, n)); c += vec3(0.50, 0.20, 0.13) * smoothstep(0.45, 0.85, m) * exp(-l * 2.8); c += vec3(0.60, 0.27, 0.10) * exp(-l * 5.5); c *= 0.55 + 0.6 * smoothstep(0.0, 0.5, n); return c;
}
vec3 BQ(vec3 p) { vec3 q = p - BC - vec3(0, 1.2 * BS, 0); q.xy = rot(0.24) * q.xy; q.yz = rot(-0.07) * q.yz; q.y += 1.2 * BS; return q / BS; }
float prof(float y) { return 0.55 + 0.035 * (1.0 - y) + 0.42 * exp(-max(y, -0.05) * 4.2); }
float crack(vec3 q) { float a = atan(q.x, q.z) - 0.22; float w = 0.055 * (1.0 - smoothstep(0.0, 0.92, q.y)); float j = 0.10 * (noise2(vec2(q.y * 7.0, 3.0)) - 0.5) + 0.05 * (noise2(vec2(q.y * 19.0, 8.0)) - 0.5); float d = abs(a + j * 1.6) * length(q.xz) - w * (0.6 + 0.7 * noise2(vec2(q.y * 13.0, 1.0))); float b = abs(a + 0.34 * (q.y - 0.42) * 1.4 - 0.02 + j) * length(q.xz) - 0.018 * smoothstep(0.42, 0.48, q.y) * smoothstep(0.86, 0.6, q.y); return min(d, b + step(q.y, 0.42)); }
float bell(vec3 q) { float y = q.y, l = length(q.xz), R = prof(y); float o = (l - R) * 0.82; o = smax(o, y - 1.18, 0.34); o = max(o, -y); float i = max((l - R + 0.07 + 0.02 * exp(-y * 6.0)) * 0.82, y - 1.04); o = max(o, -i); o = min(o, length(vec2(l - 0.985, y - 0.035)) - 0.040); for (int k = 0; k < 4; k++) { float h = k == 0 ? 0.24 : k == 1 ? 0.31 : k == 2 ? 0.92 : 0.98; o = min(o, length(vec2(l - prof(h), y - h)) - 0.016); }
  { float an = rep(atan(q.x, q.z), TAU / 12.0) * l; vec2 u = vec2(an, y - 0.60); float g = abs(length(vec2(abs(u.x) + 0.09, u.y * 0.62)) - 0.19) - 0.012; o = min(o, max(length(vec2(max(g, 0.0), (l - prof(y)) * 0.8)) - 0.012, abs(u.y) - 0.27)); o = min(o, length(vec3(an, y - 0.60, (l - prof(y)) * 0.9)) - 0.035); }
  o = max(o, -max(crack(q), -q.z)); return o * 0.8; }
// 0 square, 1 bronze, 2 iron, 3 light, 4 towers, 5 people, 6 rubble
vec4 map(vec3 p) {
  vec4 r = O(p.y + 0.02, 0.0); float bd = length(p - BC - vec3(0, 1.1, 0)) - 2.75; if (bd > 0.4) r = U(r, O(bd, 1.0)); else {
    vec3 q = BQ(p); r = U(r, O(bell(q) * BS, 1.0)); r = U(r, O(max(length(q.xz) - prof(q.y) + 0.13, max(q.y - 0.95, 0.10 - q.y)) * BS * 0.8, 3.0)); vec3 e = q; e.xy = rot(-0.42) * (e.xy - vec2(0, 0.95)); r = U(r, O(min(limb(e, vec3(0), vec3(0, -1.0, 0), 0.035, 0.05), ellipsoid(e - vec3(0, -1.08, 0), vec3(0.16, 0.19, 0.16))) * BS, 2.0));
    vec3 c = q - vec3(0, 1.26, 0); r = U(r, O(min(length(vec2(length(vec2(abs(c.x) - 0.10, c.y)) - 0.12, c.z)) - 0.038, length(vec2(length(c.zy) - 0.13, c.x)) - 0.045) * BS * 0.9, 1.0)); }
  // snapped chains
  for (int i = 0; i < 4; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 a = BC + vec3(0.10 * s, 2.72, 0.0), b = a + vec3(s * (1.2 + 0.5 * k), 1.6, -0.3), c = a + vec3(s * (2.4 + 0.35 * k), i < 2 ? 1.0 : 2.9, 0.6 - 0.4 * k); vec2 h = bezier(p, a, b, c); if (h.x < 0.5) { float L = 3.4, u = h.y * L / 0.20; vec3 T = normalize(mix(b - a, c - b, h.y)), n1 = normalize(cross(T, vec3(0.2, 0.3, 1))), n2 = cross(T, n1), q = p - mix(mix(a, b, h.y), mix(b, c, h.y), h.y); float id = floor(u), z = (fract(u) - 0.5) * 0.20, x = dot(q, mod(id, 2.0) < 0.5 ? n1 : n2), y = dot(q, mod(id, 2.0) < 0.5 ? n2 : n1); r = U(r, O((length(vec2(length(vec2(x, max(abs(z) - 0.055, 0.0))) - 0.060, y)) - 0.026) * 0.6, 2.0)); } else r.x = min(r.x, h.x - 0.35); }
  // the city leans away
  if (length(p.xz) > 3.4) { for (int i = 0; i < 6; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 o = vec3(s * (4.5 + 0.55 * k), -0.2, -1.6 - 2.1 * k); vec3 q = p - o; q.xz = rot(s * 0.35) * q.xz; q.xy = rot(s * (0.10 + 0.03 * sin(k * 3.0)) * sat(q.y * 0.3)) * q.xy; float d = spire(q, 0.72 + 0.10 * sin(k * 4.0), 3.5 + 0.9 * sin(k * 2.3 + 1.0)); float br = 3.9 + 1.2 * hash1(k + 6.0); if (i < 3) d = max(d, q.y - br - 0.9 * (noise(q * 1.7) - 0.5) - s * q.x * -0.6); r = U(r, O(d * 0.85, 4.0)); } } else r.x = min(r.x, 3.75 - length(p.xz));
  // masonry in the air
  for (int i = 0; i < 12; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 o = vec3(s * (2.7 + 2.0 * hash1(k + 1.0)), 1.6 + 4.6 * hash1(k + 14.0), 1.6 - 3.6 * hash1(k + 29.0)); float z = 0.10 + 0.20 * hash1(k + 41.0) * hash1(k + 41.0) * 1.6; vec3 q = p - o; if (length(q) < z * 2.5) { q.xy = rot(k) * q.xy; q.yz = rot(k * 2.0) * q.yz; r = U(r, O(gem(q, vec3(z, z * 0.7, z * 0.8), k), 6.0)); } else r.x = min(r.x, length(q) - z * 1.6); }
  // a small army of shadows, thrown down
  if (p.y < 1.3 && p.z > -1.0 && p.z < 6.0) { for (int i = 0; i < 9; i++) { float k = float(i); vec3 o = vec3(-2.6 + 0.65 * k + 0.2 * sin(k * 5.0), 0.0, 2.6 + 1.1 * sin(k * 2.7 + 1.0)); vec3 q = p - o; float s = 0.50; if (length(q - vec3(0, 0.4, 0)) > 0.8) { r.x = min(r.x, length(q - vec3(0, 0.4, 0)) - 0.62); continue; } q /= s; float ln = sign(o.x + 0.1) * (0.22 + 0.25 * hash1(k + 8.0)); q.xy = rot(ln) * q.xy; Fig f = figStand(); f.haL = vec3(0.42, 1.72, 0.1); f.elL = vec3(0.40, 1.42, 0.1); f.haR = vec3(-0.45, 1.5 - 0.6 * hash1(k), 0.15); f.elR = vec3(-0.38, 1.3, 0.05); f.knL = vec3(0.22, 0.52, 0.2); float d = min(figBody(q, f), ball(q - f.head, 0.13)); d = min(d, cape(q, vec3(0, 1.45, -0.12), 0.2, 0.5, 1.2, vec3(sign(o.x + 0.1) * 0.7, 0.2, -0.2), 1.3, k)); if (i % 3 == 1) d = min(d, limb(q, f.haL - vec3(0.2, 0.9, 0), f.haL + vec3(0.15, 0.8, 0), 0.022, 0.018)); r = U(r, O(d * s, 5.0)); } } else r.x = min(r.x, max(p.y - 1.1, max(-1.2 - p.z, p.z - 6.2)) + 0.05 > 0.0 ? max(max(p.y - 1.25, max(-0.95 - p.z, p.z - 5.95)), 0.06) : 0.06);
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.05 * bricks(p.xz * 1.5).x + 0.03 * fbm(p * 5.0, 4); if (id == 1.0) return 0.030 * fbm(BQ(p) * 9.0, 5); if (id == 4.0) return 0.05 * fbm(p * 3.0, 5) + 0.03 * bricks(vec2(p.x + p.z, p.y) * 1.8).x; if (id == 6.0) return 0.04 * fbm(p * 6.0, 4); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { float R = length(p.xz), g = 0.0; for (int i = 0; i < 4; i++) g += smoothstep(0.22, 0.0, abs(R - 1.3 - 1.25 * float(i) - 0.12 * noise2(p.xz * 2.0))) * (1.0 - 0.18 * float(i)); Mat m = mStone(p, vec3(0.13, 0.11, 0.14), 1.5); m.emi = vec3(1.5, 0.72, 0.20) * g * g * 0.8 + vec3(0.62, 0.30, 0.08) * exp(-R * 0.65); return m; }
  if (id == 1.0) { vec3 q = BQ(p); Mat m = mGold(p); float v = smoothstep(0.42, 0.66, fbm(q * vec3(4.0, 1.4, 4.0) + 3.0, 5)); m.col = mix(m.col * vec3(0.80, 0.66, 0.60), vec3(0.075, 0.17, 0.17), v * 0.65); m.metal = mix(1.0, 0.25, v * 0.7); m.rough = mix(0.36, 0.75, v); m.bump = 1.0; float c = crack(q); m.emi = vec3(3.0, 1.45, 0.38) * smoothstep(0.060, 0.0, c) * step(0.0, q.z) + vec3(0.60, 0.24, 0.05) * exp(-max(c, 0.0) * 9.0) * step(0.0, q.z) * smoothstep(1.0, 0.7, q.y); return m; }
  if (id == 2.0) return mSteel(p, vec3(0.20, 0.17, 0.20)); if (id == 3.0) return mNeon(vec3(1.0, 0.66, 0.24), 1.7); if (id == 5.0) return mat(vec3(0.030, 0.016, 0.028), 0.9); if (id == 6.0) return mStone(p, vec3(0.20, 0.17, 0.22), 2.0);
  Mat m = mStone(p, vec3(0.145, 0.120, 0.165), 1.0); float w = windows(vec2(p.x + p.z, p.y) * vec2(3.0, 2.0), 0.22, 4.0) * step(abs(n.y), 0.3); m.emi = vec3(1.4, 0.55, 0.16) * w; return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  // light falling out of the mouth
  { vec3 ax = normalize(vec3(-0.24, -1.0, 0.0)); vec3 A = BC + vec3(0, 0.1, 0); vec4 b = vec4(0); for (int i = 0; i < 28; i++) { float s = 7.0 + 7.0 * (float(i) + hash2(uv * 900.0)) / 28.0; if (s > t) break; vec3 q = ro + rd * s - A; float h = dot(q, ax), R = length(q - ax * h), w = 1.55 + 0.34 * h; if (h > 0.0) b.x += smoothstep(w, w * 0.35, R) * exp(-h * 0.36) * (0.5 + noise(vec3(atan(q.x, q.z) * 5.0, h * 0.4, 2.0))) * 0.25; } col += vec3(0.24, 0.125, 0.035) * b.x; }
  // rings of sound: thin tilted discs around the bell
  for (int i = 0; i < 4; i++) { float f = float(i), R = 2.75 + 1.25 * f + 0.25 * f * f; vec3 n = normalize(vec3(0.24, 1.0, 0.10)), c = BC + n * 0.25; float s = dot(c - ro, n) / dot(rd, n); if (s > 0.0 && s < t) { vec3 q = ro + rd * s - c; float l = length(q), a = atan(q.z, q.x), w = 0.055 + 0.03 * f; float e = l - R - 0.10 * (noise2(vec2(a * 6.0, f)) - 0.5); float g = smoothstep(w, 0.0, abs(e)) * 1.5 + smoothstep(0.95, 0.0, -e) * step(e, 0.0) * 0.24 * (0.4 + noise2(vec2(a * 22.0, f + 5.0))); col += vec3(0.80, 0.42, 0.14) * g * (1.0 - 0.17 * f); } }
  { vec3 q = BC + vec3(0.1, 0.55, 0) - ro, fw = normalize(S.ta - S.ro), rt = normalize(cross(fw, vec3(sin(S.roll), cos(S.roll), 0))), up = cross(rt, fw); vec2 e = rot(0.24) * (uv - vec2(dot(q, rt), dot(q, up)) * S.focal / dot(q, fw)); float hide = step(t, 11.4) * step(t, 13.0); e.y *= 2.35; float l = length(e), a = atan(e.y, e.x); for (int i = 0; i < 4; i++) { float f = float(i), R = 0.60 + 0.20 * f + 0.05 * f * f, d = l - R - 0.018 * (noise2(vec2(a * 7.0 + 20.0, f)) - 0.5); float g = smoothstep(0.016, 0.0, abs(d)) * 1.3 + smoothstep(0.13, 0.0, -d) * step(d, 0.0) * 0.32 * (0.3 + noise2(vec2(a * 26.0 + 90.0, f + 5.0))); if (e.y > 0.0 && hide > 0.5) g = 0.0; col += vec3(1.25, 0.66, 0.24) * g * (1.0 - 0.24 * f); } }
  col += halo(ro, rd, t + 1.2, BC + vec3(-0.05, -0.3, 0.4), 1.2, vec3(0.15, 0.075, 0.02)); { vec3 q = vec3(0.21, 0.32, 0.72) * BS; col += halo(ro, rd, t + 0.5, BC + q, 0.45, vec3(0.42, 0.20, 0.05)); }
  for (int i = 0; i < 60; i++) { float f = float(i), a = TAU * hash1(f + 3.0), l = 0.42 + 0.75 * hash1(f + 61.0); vec2 d = vec2(cos(a), sin(a)), c = vec2(-0.03, 0.18) + d * l, e = uv - c; e = vec2(dot(e, d), dot(e, vec2(-d.y, d.x))); float s = 0.0025 + 0.0060 * hash1(f + 121.0) * hash1(f + 9.0); e.x /= 2.6; float w = length(e) - s; dab(col, z, mix(vec3(0.05, 0.03, 0.06), vec3(2.6, 1.25, 0.35), step(0.62, hash1(f + 40.0))), smoothstep(0.0025, -0.0015, w), 6.0); }
  embers(uv, 9.0, 3.6, 0.0042, vec2(0.2, 1.0), vec3(2.2, 1.1, 0.32), 5.0, col, z);
}
