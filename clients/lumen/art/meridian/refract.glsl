// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Refract: a leaping beast strikes a pane of standing light and comes out as ribbons, bending back the way it came.
//@ focus 0.5 0.38 0.44
//@ exposure 1.0
//@ contrast 0.45
#define STEPS 210
#define STEPK 0.75
#define BOUNCES 2
const vec3 PC = vec3(0.62, 1.45, 0.0); vec3 PN = normalize(vec3(0.80, 0.0, 0.60));
void scene() {
  S.ro = vec3(0.15, 0.95, 6.5); S.ta = vec3(-0.10, 1.68, 0.0); S.focal = 2.25; S.roll = -0.03; S.far = 60.0; S.keyDir = dirAz(-50.0, 45.0); S.keyCol = vec3(1.2, 1.7, 2.6); S.rimDir = dirAz(115.0, 20.0); S.rimCol = vec3(3.6, 1.7, 2.6);
  S.skyCol = vec3(0.06, 0.11, 0.28); S.groundCol = vec3(0.09, 0.07, 0.18); S.ao = 0.22; S.fogCol = vec3(0.02, 0.03, 0.10); S.fog = 0.018; S.lp[0] = PC + vec3(-0.25, -0.15, 0.35); S.lc[0] = vec3(1.8, 2.2, 3.4); S.lr[0] = 0.40;
}
vec3 sky(vec3 rd) { vec3 c = skyGrad(rd, vec3(0.006, 0.010, 0.055), vec3(0.055, 0.075, 0.24), vec3(0.012, 0.014, 0.05), 0.22); return c + nebula(rd, vec3(0.02, 0.08, 0.20), vec3(0.09, 0.03, 0.17), vec3(0.35, 0.2, 0.35), 71.0) * 0.45 + stars(rd, 0.8); }
vec3 spec(float i) { return i < 0.5 ? vec3(0.28, 0.10, 1.0) : i < 1.5 ? vec3(0.75, 0.10, 0.85) : i < 2.5 ? vec3(1.0, 0.14, 0.38) : i < 3.5 ? vec3(1.0, 0.42, 0.18) : i < 4.5 ? vec3(0.10, 0.75, 0.90) : vec3(0.08, 0.28, 1.0); }
float beast(vec3 p, out float eye) {
  p.xz = rot(-1.30) * p.xz; Quad q = quadStand(); q.rump = vec3(0, 0.90, -0.62); q.shoulder = vec3(0, 1.12, 0.42); q.head = vec3(0.02, 1.52, 0.98); q.muzzle = vec3(0.15, -0.22, 1); q.fL = vec3(0.13, 0.66, 1.22); q.fR = vec3(-0.13, 0.46, 1.05); q.bL = vec3(0.14, 0.06, -1.32); q.bR = vec3(-0.14, 0.26, -1.46); q.girth = 0.255; q.neck = 0.155; q.leg = 0.075;
  float d = quadBody(p, q); vec3 h = toLocal(p, q.head, q.muzzle, vec3(0, 1, 0)) / q.headS; eye = beastEyes(h) * q.headS; d = smin(d, beastEars(h, 1.35) * q.headS, 0.02); for (int i = 0; i < 9; i++) { float k = float(i) / 8.0; vec3 A = mix(vec3(0.0, 1.66, 0.86), vec3(0, 1.20, 0.0), k); A.x += 0.05 * sin(k * 20.0); d = smin(d, lock_(p, A, A + vec3(0.03 * sin(k * 9.0), 0.20, -0.22), A + vec3(0.06 * sin(k * 14.0), 0.12 + 0.05 * sin(k * 11.0), -0.60), 0.080, k * 7.0), 0.02); }
  for (int i = 0; i < 6; i++) { float k = float(i) - 2.5; vec3 A = vec3(0.02 * k, 0.98, -0.80); d = smin(d, lock_(p, A, A + vec3(0.05 * k, 0.25 + 0.05 * k, -0.42), A + vec3(0.07 * k, 0.14 + 0.13 * k, -1.0 - 0.08 * abs(k)), 0.090, k), 0.03); } return d;
}
vec3 rib(float i, float s) { return s < 0.5 ? PC + vec3(0.10, -0.55 + 0.17 * i, 0.0) : s < 1.5 ? PC + vec3(1.60 - 0.04 * i, 0.45 + 0.36 * i, 0.55) : PC + vec3(-1.75 - 0.10 * i, 1.00 + 0.19 * i, 0.55); }
// 0 beast, 1 eye, 2 frame, 3 floor, 4 crystals, 5.. ribbons
vec4 map(vec3 p) {
  vec4 r = O(p.y + 0.02, 3.0); float side = dot(p - PC, PN); vec3 b = p - vec3(-0.34, 0.24, 0.0); float bd = box(b - vec3(0, 1.0, 0), vec3(2.1, 1.0, 0.95), 0.0); if (bd > 0.3) r = U(r, O(bd, 0.0)); else { float ey, d = beast(b, ey); float cut = side - 0.50 * smoothstep(0.35, 0.75, noise(vec3(p.y * 16.0, p.z * 3.0, side * 1.5))); r = U(r, O(max(d, cut * 0.6), 0.0)); r = U(r, O(max(ey, side), 1.0)); }
  // pane: a tall uneven shard with a bright edge
  vec3 q = toLocal(p, PC, PN, vec3(0, 1, 0)); vec2 u = q.xy; float o = max(max(max(abs(u.x + 0.03 * u.y) - 0.98, -u.y - 1.55 + 0.25 * u.x), u.y - 1.12 - 0.42 * u.x), 0.6 * u.x + 0.8 * u.y - 1.32); r = U(r, O(max(abs(o) - 0.022, abs(q.z) - 0.030) * 0.9, 2.0));
  for (int i = 0; i < 6; i++) { float f = float(i); vec3 A = rib(f, 0.0), B = rib(f, 1.0), C = rib(f, 2.0); vec2 h = bezier(p, A, B, C); float t = h.y; vec3 e = p - mix(mix(A, B, t), mix(B, C, t), t); e.y += 0.05 * sin(t * 13.0 + f * 0.6) * t; float w = mix(0.052, 0.085, smoothstep(0.0, 0.5, t)) * (1.0 - 0.85 * t * t); r = U(r, O((length(vec2(length(e.xy) * 0.72, e.z * 1.6)) - w * 0.72) * 0.6, 5.0 + f)); }
  for (int j = 0; j < 7; j++) { float f = float(j), sd = j % 2 == 0 ? -1.0 : 1.0; vec3 c = p - vec3(sd * (1.7 + 1.3 * hash1(f + 2.0)), -0.05, -2.2 - 0.7 * f); if (length(c - vec3(0, 0.6, 0)) < 1.6) r = U(r, O(crystals(c, 0.16 + 0.08 * hash1(f), 0.7 + 0.8 * hash1(f + 4.0), 6, f), 4.0)); else r.x = min(r.x, length(c - vec3(0, 0.6, 0)) - 1.4); } return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.012 * strands(p, vec3(-1.0, 0.25, 0.3), 26.0); if (id == 3.0) return 0.006 * voronoi2(p.xz * 2.5).z; return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { vec3 v = normalize(S.ro - p); float fr = pow(1.0 - sat(dot(n, v)), 2.2), side = -dot(p - PC, PN); if (side < 0.0) { float i = clamp(floor((p.y - 0.80) / 0.17), 0.0, 5.0); return mNeon(mix(vec3(0.7, 0.9, 1.2), spec(i), smoothstep(0.0, 0.25, -side)), 1.3); } Mat m = mFur(p * 2.0, vec3(0.040, 0.060, 0.13), vec3(0.24, 0.32, 0.58)); m.rough = 0.5; m.wear = 0.5; m.emi = vec3(0.10, 0.35, 0.9) * fr * 0.5 + vec3(0.75, 0.9, 1.2) * (1.2 * smoothstep(0.05, 0.0, side) + 0.45 * exp(-side * 5.0) * strands(p, vec3(-1.0, 0.25, 0.3), 30.0)); return m; } if (id == 1.0) return mNeon(vec3(1.0, 0.75, 0.35), 4.0);
  if (id == 2.0) return mNeon(vec3(0.60, 0.85, 1.0), 1.5); if (id == 3.0) { float v = voronoi2(p.xz * 0.8 + 2.0).y; Mat m = mWater(vec3(0.012, 0.016, 0.050)); m.mirror = 0.85; m.emi = vec3(0.20, 0.35, 0.95) * 0.5 * smoothstep(0.04, 0.0, v) * exp(-0.35 * length(p.xz)); return m; } if (id == 4.0) return mCrystal(vec3(0.02, 0.035, 0.14), vec3(0.18, 0.32, 0.65)); return mNeon(spec(id - 5.0), 1.25);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  float s = dot(PC - ro, PN) / dot(rd, PN); if (s > 0.0 && s < t) { vec3 h = ro + rd * s, q = toLocal(h, PC, PN, vec3(0, 1, 0)); vec2 u = q.xy; float o = max(max(max(abs(u.x + 0.03 * u.y) - 0.98, -u.y - 1.55 + 0.25 * u.x), u.y - 1.12 - 0.42 * u.x), 0.6 * u.x + 0.8 * u.y - 1.32); if (o < 0.0) { float r = length((u - vec2(0.0, -0.10)) * vec2(1.15, 1.0)); float rip = smoothstep(0.45, 1.0, sin(r * 26.0 + 2.5 * noise2(u * 3.0))) * exp(-r * 1.9); float st = smoothstep(0.45, 0.8, noise2(vec2((u.y + u.x * 0.8) * 2.4, 3.0))); col = col * 0.80 + vec3(0.10, 0.22, 0.42) * (0.12 + 0.45 * st) + vec3(0.45, 0.75, 1.1) * (0.34 * rip + 0.14 * exp(-r * 4.5)) + vec3(0.2, 0.4, 0.8) * 0.5 * exp(o * 14.0); } }
  for (int i = 0; i < 6; i++) { float f = float(i); vec3 A = rib(f, 0.0), B = rib(f, 1.0), C = rib(f, 2.0); vec3 m = 0.25 * A + 0.5 * B + 0.25 * C; col += halo(ro, rd, t, m, 0.12, spec(f) * 0.08); } col += halo(ro, rd, t, PC + vec3(0.12, -0.1, 0.05), 0.40, vec3(0.14, 0.17, 0.26));
  flakes(uv, 4.0, 2.4, 0.024, 2, vec3(0.6, 0.95, 1.3), vec3(0.6, 0.3, 0.9), 2.8, col, z); embers(uv, 5.0, 5.0, 0.0028, vec2(-1.0, 0.5), vec3(0.9, 1.1, 2.0), 2.8, col, z);
}
