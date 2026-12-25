// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Chain Blackout: a red storm walks over the city and every block it touches goes dark.
//@ focus 0.5 0.36 0.45
//@ exposure 1.0
//@ contrast 0.45
#define STEPS 230
#define STEPK 0.8
void scene() {
  S.ro = vec3(0.0, 7.6, 11.5); S.ta = vec3(0.0, 1.9, 0.0); S.focal = 1.85; S.roll = -0.06; S.far = 90.0; S.keyDir = normalize(vec3(0.1, 0.55, -0.55)); S.keyCol = vec3(1.7, 0.32, 0.22); S.rimDir = dirAz(60.0, 40.0); S.rimCol = vec3(0.25, 0.45, 1.3);
  S.skyCol = vec3(0.045, 0.030, 0.085); S.groundCol = vec3(0.06, 0.04, 0.07); S.ao = 0.5; S.fogCol = vec3(0.12, 0.022, 0.050); S.fogSun = vec3(0.10, 0.02, 0.0); S.fog = 0.032; S.fogY = 0.16; S.fogTop = 1.0; S.lp[0] = vec3(0.0, 5.0, -1.5); S.lc[0] = vec3(6.0, 1.5, 0.7); S.lr[0] = 1.9; S.lp[1] = vec3(-3.4, 2.4, 1.6); S.lc[1] = vec3(5.0, 1.4, 0.7); S.lr[1] = 0.7; S.lp[2] = vec3(3.3, 2.2, 2.4); S.lc[2] = S.lc[1]; S.lr[2] = 0.7;
}
vec3 sky(vec3 rd) { vec2 q = vec2(rd.x, rd.y - 0.10) * vec2(1.0, 2.3); float r = length(q), a = atan(q.y, q.x) + 1.5 / (r + 0.12); vec2 s = vec2(cos(a), sin(a)) * r; float n = fbm2(s * 7.0 + 3.0, 6), b = billow2(s * 5.0 + 9.0, 5); vec3 c = mix(vec3(0.012, 0.006, 0.020), vec3(0.30, 0.045, 0.045), smoothstep(0.32, 0.75, n) * smoothstep(0.95, 0.12, r)); c += vec3(1.3, 0.34, 0.12) * exp(-r * 8.0) * (0.35 + b * 1.6); return c + S.fogCol * exp(-max(rd.y + 0.05, 0.0) * 12.0) * 0.8; }
float alive(vec2 n) { vec2 c = (n + 0.5) * 1.05; float w = length(c * vec2(1.0, 0.85) - vec2(0.2, -1.0)) + 1.8 * (hash2(n + 9.5) - 0.5); return smoothstep(4.2, 5.2, w); }
vec3 dims(vec2 n) { vec2 h = hash22(n + 0.5), k = hash22(n + 77.5); float c = length((n + 0.5) * 1.05 - vec2(0.0, -1.2)); float H = 0.45 + 1.7 * h.x * h.x + 2.7 * exp(-c * c * 0.22) * (0.5 + 0.6 * k.x); H *= mix(1.0, 0.55, smoothstep(3.0, 7.0, (n.y + 0.5) * 1.05)); return vec3(H, 0.30 + 0.14 * h.y, 0.30 + 0.14 * k.y); }
vec4 map(vec3 p) {
  if (p.y > 4.6) return O(p.y - 4.4, 1.0); vec2 n = floor(p.xz / 1.05); float d = p.y; for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) { vec2 g = n + vec2(i, j); vec2 f = p.xz - (g + 0.5) * 1.05; if (max(abs(f.x), abs(f.y)) > 1.3) continue; vec3 e = dims(g); vec3 q = vec3(f.x, p.y, f.y); d = min(d, box(q - vec3(0, e.x * 0.41, 0), vec3(e.y, e.x * 0.41, e.z), 0.01)); d = min(d, box(q - vec3(0, e.x * 0.5, 0), vec3(e.y * 0.66, e.x * 0.5, e.z * 0.7), 0.01)); d = min(d, box(q - vec3(0.1, e.x * 0.55, 0.05), vec3(0.012, e.x * 0.58, 0.012), 0.0)); }
  return O(d, 1.0);
}
float detail(vec3 p, float id, vec3 n) { return 0.004 * fbm(p * 14.0, 3); }
Mat material(float id, vec3 p, vec3 n, float k) {
  vec2 g = floor(p.xz / 1.05); float on = alive(g); vec2 h = hash22(g + 31.5); Mat m = mat(vec3(0.045, 0.040, 0.060) * (0.6 + 0.8 * h.x), 0.4); m.wear = 0.7;
  if (p.y < 0.02) { vec2 f = abs(fract(p.xz / 1.05) - 0.5) * 1.05; float road = smoothstep(0.050, 0.030, abs(max(f.x, f.y) - 0.485)); m.emi = mix(vec3(1.0, 0.45, 0.12), vec3(0.95, 0.12, 0.10), step(0.5, hash2(floor(p.xz * 9.0) + 0.5))) * road * 1.6 * on * step(0.35, hash2(floor(p.xz * 14.0) + 0.5)); return m; }
  float u = abs(n.x) > 0.5 ? p.z : p.x; if (abs(n.y) < 0.4) { vec2 w = vec2(u * 13.0, p.y * 9.0); m.emi = mix(vec3(1.0, 0.55, 0.20), vec3(0.20, 0.65, 1.0), step(0.62, h.y)) * windows(w, 0.55, h.x * 9.0) * 0.95 * on; m.emi += mix(vec3(0.1, 0.8, 1.0), vec3(1.0, 0.15, 0.5), step(0.5, h.x)) * 1.6 * on * step(0.72, h.y) * step(abs(rep(u, 1.05) - 0.4), 0.05) * step(0.3, p.y) * step(p.y, 1.1); m.emi += vec3(1.0, 0.12, 0.04) * 0.07 * (1.0 - on) * windows(w, 0.12, 3.0); } return m;
}
vec2 toUv(vec3 p) { vec3 fw = normalize(S.ta - S.ro), rt = normalize(cross(fw, vec3(sin(S.roll), cos(S.roll), 0))), up = cross(rt, fw); p -= S.ro; return vec2(dot(p, rt), dot(p, up)) / dot(p, fw) * S.focal; }
vec3 roofOf(vec2 g) { return vec3((g.x + 0.5) * 1.05, dims(g).x, (g.y + 0.5) * 1.05); }
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec2 eye = toUv(vec3(0.0, 9.3, -16.0)); vec2 P[9]; P[0] = toUv(roofOf(vec2(0, -2))); P[1] = toUv(roofOf(vec2(-2, 0))); P[2] = toUv(roofOf(vec2(-4, 1))); P[3] = toUv(roofOf(vec2(-3, 4))); P[4] = toUv(roofOf(vec2(1, 1))); P[5] = toUv(roofOf(vec2(3, 2))); P[6] = toUv(roofOf(vec2(4, 0))); P[7] = toUv(roofOf(vec2(1, 4))); P[8] = toUv(roofOf(vec2(-1, 3)));
  float b = 1.3 * bolt2(uv, eye, P[0], 3.0, 0.10, 0.020); b += bolt2(uv, P[0], P[1], 5.0, 0.07, 0.013) + bolt2(uv, P[1], P[2], 6.0, 0.06, 0.012) + bolt2(uv, P[1], P[8], 7.0, 0.06, 0.012) + bolt2(uv, P[8], P[3], 8.0, 0.06, 0.013); b += bolt2(uv, P[0], P[4], 9.0, 0.07, 0.013) + bolt2(uv, P[4], P[5], 10.0, 0.06, 0.013) + bolt2(uv, P[5], P[6], 12.0, 0.05, 0.010) + bolt2(uv, P[4], P[7], 14.0, 0.06, 0.013);
  b += 0.6 * bolt2(uv, eye, vec2(-0.66, 0.42), 21.0, 0.10, 0.009) + 0.6 * bolt2(uv, eye, vec2(0.68, 0.38), 23.0, 0.10, 0.009); col += mix(vec3(1.0, 0.24, 0.10), vec3(1.0, 0.82, 0.66), sat(b * 0.16)) * min(b, 7.0) * 0.6;
  for (int i = 0; i < 9; i++) { float r = length((uv - P[i]) * vec2(1.0, 1.4)); col += vec3(1.0, 0.32, 0.12) * (0.0022 / (r * r + 0.0009)) * smoothstep(0.5, 0.0, r); } embers(uv, 8.0, 6.0, 0.0032, vec2(0.2, 1.0), vec3(2.6, 0.7, 0.2), 4.0, col, z);
}
