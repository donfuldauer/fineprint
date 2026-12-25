// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Chorus of Sprouts: a midnight choir on a mossy log sings a ribbon of light up to the moon.
//@ focus 0.5 0.42 0.44
//@ exposure 1.0
//@ contrast 0.5
//@ gain 0.95 0.99 1.0
//@ lift 0.010 0.020 0.034
//@ inkCol 0.03 0.05 0.11
#define STEPS 190
#define STEPK 0.8

const vec3 B0 = vec3(-1.02, 1.80, 0.30), B1 = vec3(1.05, 1.62, 0.25);
void scene() {
  S.ro = vec3(0.0, 0.95, 6.8); S.ta = vec3(0.0, 1.18, 0.0); S.focal = 3.15; S.far = 60.0;
  S.keyDir = normalize(vec3(-0.35, 0.65, 0.65)); S.keyCol = vec3(0.45, 0.70, 1.0); S.keySoft = 0.10; S.rimDir = normalize(vec3(0.25, 0.60, -0.90)); S.rimCol = vec3(1.6, 2.7, 3.2);
  S.skyCol = vec3(0.055, 0.11, 0.17); S.groundCol = vec3(0.03, 0.06, 0.04); S.ao = 0.16; S.fogCol = vec3(0.020, 0.075, 0.105); S.fog = 0.045;
  S.lp[0] = B0 + vec3(0, -0.12, 0.05); S.lc[0] = vec3(5.0, 2.7, 0.7); S.lr[0] = 0.36; S.lp[1] = B1 + vec3(0, -0.12, 0.05); S.lc[1] = S.lc[0]; S.lr[1] = 0.36; S.lp[2] = vec3(0.0, 0.62, 1.2); S.lc[2] = vec3(2.0, 1.2, 0.35); S.lr[2] = 0.45;
}
vec3 sky(vec3 rd) {
  vec3 c = skyGrad(rd, vec3(0.004, 0.018, 0.055), vec3(0.030, 0.13, 0.17), vec3(0.01, 0.04, 0.05), 0.35) + stars(rd, 0.45); vec3 d = normalize(vec3(0.06, 0.185, -1.0)); vec4 m = moonDisc(rd, d, 0.135, vec3(0.92, 1.05, 1.05), 0.0); c = mix(c, m.rgb, m.a); float a = acos(clamp(dot(rd, d), -1.0, 1.0)); return c + vec3(0.07, 0.19, 0.22) * exp(-a * 6.0) * (1.0 - m.a);
}
// A sprout about 1 tall on y = 0, facing +z. sing opens the mouth, arm lifts the arms (0 down, 1 up).
// ids: 1 skin, 2 leaf, 3 eye, 4 mouth
vec4 sprout(vec3 p, float sing, float arm, float seed) {
  vec4 r = O(length(p - vec3(0, 0.65, 0)) - 0.95, 1.0); if (r.x > 0.25) return r; vec3 a = vec3(abs(p.x), p.yz);
  float d = smin(ellipsoid(p - vec3(0, 0.27, 0), vec3(0.215, 0.23, 0.205)), ellipsoid(p - vec3(0, 0.63, 0.01), vec3(0.315, 0.275, 0.285)), 0.14); d = smin(d, limb(p, vec3(0, 0.85, 0), vec3(0.01, 0.98, -0.01), 0.075, 0.022), 0.10);
  d = smin(d, limb(a, vec3(0.10, 0.12, 0.02), vec3(0.13, 0.02, 0.06), 0.075, 0.062), 0.05); d = smax(d, -ellipsoid(p - vec3(0, 0.505, 0.30), vec3(0.045 + 0.022 * sing, 0.012 + 0.058 * sing, 0.09)), 0.018);
  vec3 h = mix(vec3(0.33, 0.17, 0.12), vec3(0.42, 0.58, 0.08), arm); d = smin(d, tube(a, vec3(0.17, 0.33, 0.02), mix(vec3(0.30, 0.32, 0.03), vec3(0.36, 0.34, 0.03), arm), h, 0.045, 0.026), 0.05); r = O(d * 0.9, 1.0);
  r = U(r, O(ellipsoid(a - vec3(0.130, 0.635, 0.245), vec3(0.066, 0.080 - 0.030 * sing, 0.045)), 3.0)); r = U(r, O(ellipsoid(p - vec3(0, 0.505, 0.235), vec3(0.07, 0.075, 0.02)), 4.0));
  float l = 1e3; vec3 o = vec3(0.01, 0.97, -0.01); for (int i = 0; i < 3; i++) { float k = float(i) - 1.0, w = 0.10 * sin(seed * 3.0 + k * 2.0); vec3 e = i == 1 ? vec3(0.05 + w, 0.40, -0.06) : vec3(0.42 * k, 0.17 + w, 0.10); l = min(l, frond(p, o, o + vec3(e.x * 0.35, 0.22 + 0.05 * abs(k), e.z * 0.3), o + e, i == 1 ? 0.085 : 0.130, 0.0).x); }
  // leaf collar and mitten leaves
  { float id; vec2 k = polar(p.xz, 7.0, id); l = min(l, frond(vec3(k.x, p.y, k.y), vec3(0.13, 0.425, 0), vec3(0.27, 0.42, 0), vec3(0.31, 0.29 - 0.03 * hash1(id + 9.0), 0), 0.085, 0.0).x); vec3 u = normalize(h - vec3(0.30, 0.32, 0.03)); l = min(l, frond(a, h - u * 0.01, h + u * 0.07 + vec3(0.02, 0, 0.02), h + u * 0.15 + vec3(0.02, 0.0, 0.03), 0.045, 0.0).x); }
  return U(r, O(l - 0.003, 2.0));
}
Mat sproutMat(float id, vec3 p, float sing) {
  if (id == 2.0) { Mat m = mLeaf(p * 2.0, vec3(0.09, 0.26, 0.04), vec3(0.34, 0.50, 0.09)); m.sss = 1.0; m.bump = 0.3; return m; } if (id == 4.0) { Mat m = mat(vec3(0.10, 0.02, 0.015), 0.7); m.ink = 0.2; return m; }
  if (id == 3.0) { Mat m = mat(vec3(0.012, 0.010, 0.012), 0.08); m.bump = 0.0; m.ink = 0.2; vec2 e = vec2(p.x - sign(p.x) * 0.130, p.y - 0.635); m.emi = vec3(2.2) * smoothstep(0.022, 0.013, length(e - vec2(-0.020, 0.030 - 0.010 * sing))) + vec3(0.6) * smoothstep(0.012, 0.006, length(e - vec2(0.022, -0.022))) + vec3(0.16, 0.10, 0.02) * smoothstep(0.0, -0.05, e.y); return m; }
  vec3 c = mix(vec3(0.33, 0.44, 0.13), vec3(0.62, 0.62, 0.24), smoothstep(0.25, 0.75, p.y)); c = mix(c, vec3(0.24, 0.15, 0.07), smoothstep(0.22, 0.02, p.y)); c = mix(c, vec3(0.85, 0.34, 0.17), 0.65 * smoothstep(0.075, 0.02, length(vec2(abs(p.x) - 0.205, (p.y - 0.555) * 1.4))) * step(0.0, p.z)); c *= 0.80 + 0.35 * fbm(p * vec3(18.0, 5.0, 18.0), 3); Mat m = mSkin(c); m.sss = 0.9; m.bump = 0.6; return m;
}
const vec4 P[5] = vec4[5](vec4(-1.02, 0.60, 0.06, 0.34), vec4(-0.53, 0.76, -0.04, -0.12), vec4(0.02, 0.98, 0.02, 0.05), vec4(0.56, 0.70, 0.0, 0.10), vec4(1.03, 0.55, 0.08, -0.34));  // x, size, z, lean
float top(float x) { return 0.40 + 0.06 * sin(x * 1.7 + 0.5) + 0.03 * x; }
vec3 Q(vec3 p, int i) { vec4 s = P[i]; vec3 q = p - vec3(s.x, top(s.x) - 0.02, 0.10 + s.z); q.xy = rot(s.w * 0.5) * q.xy; q.xz = rot(-s.x * 0.35) * q.xz; q.yz = rot(-0.16) * q.yz; return q / s.y; }
int near_(vec3 p) { int b = 0; float m = 1e9; for (int i = 0; i < 5; i++) { float d = abs(p.x - P[i].x) / P[i].y; if (d < m) { m = d; b = i; } } return b; }
// 5 bark, 6 moss, 7 leaves, 8 far trees, 10 bell flowers, 11 mushrooms, 12 ground
vec4 map(vec3 p) {
  vec3 w = warp(p, 2.0, 0.05); vec4 r = O((length(vec2(w.y - top(p.x) + 0.32, w.z - 0.08)) - 0.31 - 0.03 * strands(p, vec3(1, 0, 0), 12.0)) * 0.75, 5.0); r.x = max(r.x, abs(p.x) - 1.95); r = SU(r, O((ellipsoid(p - vec3(0, top(p.x) - 0.06, 0.06), vec3(1.75, 0.10, 0.24)) - 0.05 * fbm(p * 9.0, 3) + 0.015) * 0.7, 6.0), 0.05); r = U(r, O((p.y + 0.05 - 0.16 * fbm2(p.xz * 1.5, 3)) * 0.8, 12.0));
  if (abs(p.z) < 1.4 && p.y > 0.0) { for (int i = 0; i < 5; i++) { vec4 s = P[i]; vec3 c = vec3(s.x, top(s.x) + 0.62 * s.y, 0.1); float b = length(p - c) - 0.85 * s.y; if (b > r.x) continue; if (b > 0.3) { r.x = min(r.x, b); continue; } vec4 k = sprout(Q(p, i), i == 1 || i == 4 ? 0.55 : 1.0, i == 2 ? 1.0 : 0.25 * float(i % 2), float(i)); k.x *= s.y; r = U(r, k); } } else r.x = min(r.x, max(abs(p.z) - 1.2, 0.05 - p.y) + 0.05);
  // hanging lantern flowers
  for (int i = 0; i < 2; i++) { vec3 b = i == 0 ? B0 : B1; float s = i == 0 ? -1.0 : 1.0; r = U(r, O(tube(p, vec3(s * 1.95, 0.2, -0.2), vec3(s * 1.75, 3.05, 0.1), b + vec3(0, 0.12, 0), 0.035, 0.012), 7.0)); vec3 q = p - b; float id; vec2 k = polar(q.xz, 6.0, id); float y = sat(-q.y / 0.34); float R = 0.05 + 0.13 * sqrt(y) + 0.05 * y * y * y; float d = max(abs(length(q.xz) - R * (1.0 - 0.10 * smoothstep(0.5, 1.0, abs(k.y) / R * 2.0))) - 0.007, max(q.y - 0.01, -q.y - 0.34 + 0.18 * abs(k.y))); r = U(r, O(d * 0.6, 10.0)); r = U(r, O(ellipsoid(q + vec3(0, 0.20, 0), vec3(0.030, 0.11, 0.030)), 13.0)); r = U(r, O(frond(p, vec3(s * 1.70, 2.0, 0.0), vec3(s * 1.45, 2.40, 0.2), vec3(s * 1.15, 2.22, 0.45), 0.12, 0.0).x, 7.0)); }
  for (int i = 0; i < 6; i++) { float k = float(i), x = -1.35 + 0.55 * k; vec3 e = p - vec3(x, 0.20 + 0.05 * sin(k * 4.0), 0.44); float R = 0.055 + 0.03 * hash1(k + 2.0); r = U(r, O(max(ellipsoid(e, vec3(R, R * 0.55, R)), -e.y - 0.004), 11.0)); }
  for (int i = 0; i < 2; i++) { vec3 o = i == 0 ? vec3(-1.35, 0.0, 1.7) : vec3(1.40, 0.0, 1.6); vec3 e = p - o; if (length(e - vec3(0, 0.25, 0)) < 0.9) { float id; vec2 k = polar(e.xz, 9.0, id); float L = 0.55 + 0.25 * hash1(id + 5.0 * float(i)); r = U(r, vec4(frond(vec3(k.x, e.y, k.y), vec3(0.03, 0, 0), vec3(0.36 * L, 0.95 * L, 0), vec3(1.0 * L, 0.5 * L, 0), 0.12, 18.0).x, 7, 7, 0)); } else r.x = min(r.x, length(e - vec3(0, 0.25, 0)) - 0.7); }
  if (p.z < -2.0) { float x = rep(p.x, 2.6) , n = round(p.x / 2.6), h = hash1(n + 30.0); if (n == 0.0) x = 1.3; r = U(r, O((length(vec2(x + 0.12 * sin(p.y * 0.9 + n), p.z + 5.5 + 2.0 * h)) - 0.17 - 0.13 * h) * 0.75 + step(abs(n - 0.0), 0.5) * step(abs(p.x), 0.0), 8.0)); r = U(r, O(foliage(p - vec3(sign(p.x) * 2.6, 0.5, -4.5), vec3(1.4, 0.9, 0.8), 3.0), 8.0)); } else r.x = min(r.x, p.z + 2.6);
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 5.0) return 0.025 * ridged(p * vec3(3, 9, 9), 4); if (id == 6.0) return 0.025 * fbm(p * 26.0, 4); if (id == 12.0) return 0.05 * fbm(p * 10.0, 4); if (id == 8.0) return 0.06 * ridged(p * vec3(4, 1.4, 4), 4); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id < 4.5) { int i = near_(p); return sproutMat(id, Q(p, i), i == 1 || i == 4 ? 0.55 : 1.0); } if (id == 5.0) return coat(mBark(p, vec3(0.17, 0.115, 0.075)), p, n, vec3(0.08, 0.17, 0.05), 0.35); if (id == 6.0 || id == 12.0) { Mat m = mat(mix(vec3(0.03, 0.09, 0.035), vec3(0.13, 0.25, 0.07), fbm(p * 10.0, 4)), 0.95); m.sheen = 0.8; m.sss = 0.5; return m; }
  if (id == 7.0) { Mat m = mLeaf(p, vec3(0.03, 0.12, 0.05), vec3(0.12, 0.27, 0.08)); m.bump = 0.0; return m; } if (id == 10.0) { Mat m = mat(vec3(0.95, 0.55, 0.22), 0.5); m.sss = 1.0; m.emi = vec3(1.25, 0.58, 0.14); return m; } if (id == 13.0) return mNeon(vec3(1.0, 0.76, 0.32), 3.5); if (id == 11.0) { Mat m = mat(vec3(0.3, 0.75, 0.70), 0.5); m.emi = vec3(0.10, 0.70, 0.62) * 0.9; return m; }
  return mBark(p, vec3(0.05, 0.075, 0.08));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, B0 + vec3(0, -0.2, 0.05), 0.32, vec3(0.36, 0.18, 0.045)) + halo(ro, rd, t, B1 + vec3(0, -0.2, 0.05), 0.32, vec3(0.36, 0.18, 0.045));
  // the song: five strands braid into one ribbon that climbs past the moon
  for (int j = 0; j < 5; j++) { float x0 = P[j].x * 0.45, y0 = 0.12 + 0.18 * P[j].y; float s = sat((uv.y - y0) / (1.0 - y0)); float x = mix(x0, 0.10 * sin(s * 6.0 + 0.6), smoothstep(0.0, 0.42, s)) + 0.045 * sin(s * 17.0 + float(j) * 1.256) * smoothstep(0.05, 0.3, s); float d = abs(uv.x - x); float a = smoothstep(0.0, 0.08, uv.y - y0) * (1.0 - 0.35 * s); col += vec3(1.5, 0.95, 0.30) * a * (0.0000105 / (d * d + 0.0000075) + 0.0035 / (d + 0.02) * 0.35); }
  for (int i = 0; i < 14; i++) { float f = float(i); vec2 q = uv - vec2(-0.45 + 0.9 * hash1(f + 3.0), 0.22 + 0.62 * hash1(f + 17.0)); q *= 1.0 / (0.012 + 0.008 * hash1(f + 8.0)); float d = min(length((rot(0.4) * q) * vec2(0.75, 1.0)) - 0.55, max(abs(q.x - 0.45) - 0.09, abs(q.y - 0.95) - 0.95)); d = min(d, max(abs(q.y - 1.75 + 0.7 * (q.x - 0.45)) - 0.16, abs(q.x - 0.80) - 0.40)); if (d < 3.0) { col += vec3(1.8, 1.25, 0.45) * smoothstep(0.12, -0.08, d) + vec3(0.10, 0.06, 0.015) * smoothstep(2.6, 0.0, d); } }
  embers(uv, 7.0, 3.6, 0.0050, vec2(0.2, 1.0), vec3(1.0, 1.3, 0.35), 2.5, col, z);
}
