// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Hollow Leviathan: a whale as wide as a night sky, its own stars turning inside it, passes over a lamplit isle.
//@ focus 0.5 0.36 0.45
//@ exposure 1.05
//@ contrast 0.45
#define STEPS 210
#define STEPK 0.75
void scene() {
  S.ro = vec3(-0.5, -1.2, 11.0); S.ta = vec3(0.0, 1.05, 0.0); S.focal = 2.35; S.roll = -0.05; S.far = 80.0; S.keyDir = dirAz(-25.0, 65.0); S.keyCol = vec3(0.8, 1.9, 2.6); S.rimDir = dirAz(170.0, 35.0); S.rimCol = vec3(0.9, 2.6, 3.4);
  S.skyCol = vec3(0.05, 0.12, 0.26); S.groundCol = vec3(0.16, 0.08, 0.14); S.ao = 0.7; S.fogCol = vec3(0.012, 0.034, 0.10); S.fog = 0.018; S.lp[0] = vec3(1.35, -1.65, 3.55); S.lc[0] = vec3(6.0, 2.8, 0.9); S.lr[0] = 0.45;
}
vec3 sky(vec3 rd) { vec3 c = skyGrad(rd + vec3(0, 0.16, 0), vec3(0.006, 0.016, 0.070), vec3(0.025, 0.09, 0.19), vec3(0.01, 0.03, 0.09), 0.35); c += nebula(rd, vec3(0.02, 0.09, 0.20), vec3(0.10, 0.04, 0.20), vec3(0.15, 0.30, 0.40), 41.0) * 0.45 + stars(rd, 0.7); return c + vec3(0.10, 0.28, 0.42) * exp(-6.0 * length(rd - normalize(vec3(0.10, 0.30, -1.0)))); }
// Body axis runs along a bent line: s 0 at the snout, 1 at the flukes.
vec3 loc(vec3 p) { p -= vec3(0.15, 1.95, 0.0); p.xy = rot(0.20) * p.xy; p.xz = rot(-0.50) * p.xz; p.yz = rot(0.62) * p.yz; float x = p.x + 3.0; p.y -= 0.050 * x * x * 0.55 - 0.35; p.z += 0.045 * x * x * 0.7; return p; }
vec2 whale(vec3 p) {
  vec3 q = loc(p); float x = q.x + 3.1, s = sat(x / 6.6); float up = q.y > 0.0 ? 1.0 : 0.0; float ry = 1.18 * pow(1.0 - exp(-7.0 * s) + 0.002, 0.5) * pow(1.0 - smoothstep(0.24, 1.12, s), 1.0) + 0.10, rz = ry * 1.02; ry *= mix(1.10, 0.80, up); float d = (length(vec2(q.y / ry, q.z / rz)) - 1.0) * min(ry, rz); d = smax(d, max(-x, x - 6.6), 0.35) * 0.62; float id = 0.0;
  // jaw line and throat pleats
  float jl = q.y + 0.18 + 0.30 * s - 0.10 * sin(s * 9.0); d += 0.045 * smoothstep(0.07, 0.0, abs(jl)) * step(x, 2.3) ; if (q.y < -0.22 - 0.30 * s + 0.1) d += 0.035 * smoothstep(0.35, 0.0, abs(rep(atan(q.z, -q.y), 0.16)) / 0.08 - 0.3) * smoothstep(3.6, 2.2, x) * smoothstep(0.2, 0.7, x);
  vec3 m = vec3(q.x, q.y, abs(q.z)); 
  // long pectoral fins, dorsal, flukes
  vec2 b = bezier(m, vec3(-1.0, -0.55, 0.75), vec3(-0.4, -1.1, 2.3), vec3(1.0, -0.75, 3.3)); float w = 0.72 * (1.0 - 0.80 * b.y * b.y); vec3 T = normalize(vec3(1.0, -0.1, 1.3)); float f = max(b.x - w, abs(dot(m - vec3(-0.4, -0.95, 2.0), normalize(vec3(0.05, 1.0, 0.12))) + 0.0 - 0.0) - 9.0); vec3 c0 = mix(mix(vec3(-1.0, -0.55, 0.75), vec3(-0.4, -1.1, 2.3), b.y), mix(vec3(-0.4, -1.1, 2.3), vec3(1.0, -0.75, 3.3), b.y), b.y); vec3 e = m - c0; f = max(length(vec3(e.x, e.y * 4.0, e.z)) - w, b.x - w) * 0.45; d = smin(d, f, 0.16);
  e = q - vec3(1.15, 0.35, 0); f = max(max(abs(e.z) - 0.07 * (1.0 - e.y * 0.9), max(e.y - 0.62, -e.y - 0.3)), max(e.x * 0.9 + e.y * 0.35 - 0.36, -e.x * 0.75 + e.y * 0.95 - 0.36)) * 0.7; d = smin(d, f, 0.12);
  e = vec3(q.x - 3.35, q.y, abs(q.z)); float fl = length(vec2(e.x + 0.10 - 0.55 * e.z + 0.10 * e.z * e.z, 0.0)); f = max(max(abs(e.x + 0.05 - 0.42 * e.z) - 0.52 * (1.0 - e.z / 1.75), e.z - 1.7), abs(e.y - 0.10 * e.z * e.z) - 0.06) * 0.6; d = smin(d, f, 0.14); return vec2(d, id);
}
// 0 whale, 1 eye, 2 isle, 3 tower, 4 light, 5 far isles
vec4 map(vec3 p) {
  vec4 r; float bd = box(p - vec3(0.3, 2.0, -0.6), vec3(4.6, 3.2, 4.6), 0.0); r = bd > 0.6 ? O(bd, 0.0) : O(whale(p).x, 0.0); vec3 q = loc(p); if (bd < 0.6) r = U(r, O(ellipsoid(vec3(q.x + 1.55, q.y + 0.22, abs(q.z) - 1.03), vec3(0.10, 0.075, 0.07)), 1.0));
  vec3 i = p - vec3(1.05, -2.85, 3.2); float d = rock(i * vec3(1, 1, 1), vec3(1.35, 0.42, 0.95), 3.0); vec3 u = i; u.y = -u.y - 0.1; d = min(d, rock(i - vec3(0.1, -0.75, 0), vec3(0.75, 0.8, 0.6), 5.0)); r = U(r, O(d, 2.0)); u = i - vec3(0.22, 0.28, 0.1); float k = min(keep(u, 0.135, 0.62), cone(u - vec3(0, 0.80, 0), 0.17, 0.32)); k = min(k, box(u - vec3(-0.30, 0.10, 0.12), vec3(0.14, 0.14, 0.11), 0.01)); r = U(r, O(k, 3.0)); r = U(r, O(cyl(u - vec3(0, 0.74, 0), 0.115, 0.075, 0.01), 4.0)); for (int j = 0; j < 4; j++) { float f = float(j); vec3 c = i - vec3(-0.75 + 0.27 * f - step(1.5, f) * 0.0, 0.22, 0.32 * sin(f * 5.0)); r = U(r, O(crystal(c, 0.05 + 0.025 * hash1(f), 0.32 + 0.35 * hash1(f + 3.0), f), 5.0)); }
  // a watcher with a lamp
  u = i - vec3(-0.20, 0.36, 0.62); r = U(r, O(min(limb(u, vec3(0, 0.0, 0), vec3(0, 0.13, 0), 0.034, 0.022), ball(u - vec3(0, 0.17, 0), 0.022)), 3.0)); r = U(r, O(ball(u - vec3(-0.05, 0.10, 0.02), 0.013), 4.0));
  for (int j = 0; j < 5; j++) { float f = float(j); vec3 h = hash33(vec3(f, 2, 9) + 0.5), o = vec3((h.x - 0.5) * 16.0, -3.6 + 1.6 * h.y, -8.0 - 8.0 * h.z); r = U(r, O(gem(p - o, vec3(1.3, 0.45, 0.8) * (0.5 + h.z), f), 5.0)); r = U(r, O(gem(p - o - vec3(0.2, 0.6, 0), vec3(0.14, 0.9, 0.14), f + 4.0), 5.0)); } return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.02 * fbm(p * 5.0, 4); return 0.03 * fbm(p * 7.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) {
    vec3 v = normalize(p - S.ro); float fr = pow(1.0 - sat(dot(n, -v)), 2.2); vec3 q = loc(p), rr = normalize(refract(v, n, 0.8)); vec3 in1 = nebula(rr, vec3(0.05, 0.10, 0.42), vec3(0.42, 0.10, 0.36), vec3(0.45, 0.75, 1.0), 57.0) * 0.85 + stars(rr, 1.0) * 1.4 + stars(rr * 0.55 + 0.3, 0.8);
    // constellations joined with thin lines
    vec2 u = vec2(q.x * 1.7, q.y * 1.7 + q.z * 0.6), c = floor(u); float ln = 1e3, st = 1e3; vec2 o = c + 0.2 + 0.6 * hash22(c + 7.5); for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) { vec2 g = c + vec2(i, j), a = g + 0.2 + 0.6 * hash22(g + 7.5); st = min(st, length(u - a) / (0.5 + hash2(g + 3.5))); vec2 g2 = g + vec2(1, 0), b = g2 + 0.2 + 0.6 * hash22(g2 + 7.5); if (hash2(g + 1.5) > 0.3) ln = min(ln, seg2(u, a, b)); g2 = g + vec2(0, 1); b = g2 + 0.2 + 0.6 * hash22(g2 + 7.5); if (hash2(g + 5.5) > 0.6) ln = min(ln, seg2(u, a, b)); } in1 += vec3(0.55, 0.85, 1.0) * (0.55 * smoothstep(0.022, 0.006, ln) + 3.0 * smoothstep(0.085, 0.030, st) + 0.25 * exp(-st * 9.0));
    Mat m = mat(vec3(0.015, 0.045, 0.09), 0.25); m.emi = in1 * (1.0 - 0.7 * fr) + vec3(0.10, 0.62, 0.95) * fr * 1.5; m.ink = 0.5; return m; }
  if (id == 1.0) return mNeon(vec3(1.0, 0.85, 0.55), 3.0); if (id == 2.0) { Mat m = mStone(p, vec3(0.10, 0.10, 0.19), 2.5); return coat(m, p, n, vec3(0.13, 0.22, 0.30), 0.35); } if (id == 3.0) return mStone(p, vec3(0.22, 0.20, 0.26), 6.0); if (id == 4.0) return mNeon(vec3(1.0, 0.60, 0.20), 4.0); return mCrystal(vec3(0.02, 0.05, 0.14), vec3(0.18, 0.40, 0.62));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) { col += halo(ro, rd, t, vec3(1.27, -1.83, 3.45), 0.30, vec3(0.8, 0.38, 0.10)); embers(uv, 8.0, 6.0, 0.0026, vec2(1.0, 0.3), vec3(0.5, 1.4, 2.0), 4.0, col, z); flakes(uv, 3.0, 2.0, 0.018, 2, vec3(0.30, 0.65, 0.95), vec3(0.15, 0.15, 0.45), 3.4, col, z); }
