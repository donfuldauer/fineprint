// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Emberpeak: a waking volcano, its lava road running down to the viewer.
//@ focus 0.5 0.36 0.42
//@ exposure 1.0
//@ saturation 1.02
//@ gain 1.0 0.95 0.90
//@ lift 0.020 0.010 0.022
//@ inkCol 0.10 0.02 0.03
#define STEPS 200
#define STEPK 0.7
#define MEDIA 72
#define MEDIA_RANGE vec2(16.0, 27.0)

const vec3 PEAK = vec3(0.0, 0.0, -15.0);
float river(vec2 q) { float z = q.y + 15.0; return q.x - (0.95 * sin(z * 0.42 + 0.3) * smoothstep(0.5, 5.0, z) * (1.0 - 0.45 * smoothstep(10.0, 19.0, z)) + 0.25 * sin(z * 1.3)); }
float width(float z) { return mix(0.16, 0.85, smoothstep(-14.0, 3.5, z)); }
float land(vec2 q) {
  vec2 c = q - PEAK.xz; float r = length(c), a = atan(c.x, c.y); float rid = abs(sin(a * 5.0 + 1.6 * fbm2(q * 0.35, 3) + 0.4 * r)) ; float h = 8.6 * exp(-r * 0.27) * 1.0; h -= 0.55 * (1.0 - rid) * smoothstep(0.6, 3.0, r) * smoothstep(12.0, 5.0, r); h = min(h, 6.15 + 0.35 * fbm2(q * 1.4, 3) - 2.2 * smoothstep(1.05, 0.0, r) - 0.75 * smoothstep(0.55, 0.0, abs(c.x)) * step(0.0, c.y));
  float rough = ridged2(q * 0.42 + 2.0, 5); h += (rough - 0.4) * mix(0.55, 1.5, smoothstep(5.0, 10.0, r)) * (0.35 + 0.65 * smoothstep(0.4, 2.6, abs(river(q)))); h += 2.3 * smoothstep(2.2, 6.0, abs(q.x)) * smoothstep(8.0, 13.0, r) * ridged2(q * 0.23, 3);
  float v = abs(river(q)) - width(q.y); h -= 0.45 * smoothstep(0.7, -0.05, v) * smoothstep(0.7, 2.0, r); return h - 0.3;
}
void scene() {
  S.ro = vec3(0.0, 2.5, 6.0); S.ta = vec3(0.0, 3.55, -15.0); S.focal = 2.05; S.far = 80.0;
  S.keyDir = dirAz(-128.0, 34.0); S.keyCol = vec3(1.15, 0.72, 0.78); S.keySoft = 0.10; S.rimDir = dirAz(125.0, 22.0); S.rimCol = vec3(0.38, 0.48, 1.05);
  S.skyCol = vec3(0.17, 0.12, 0.20); S.groundCol = vec3(0.13, 0.03, 0.015); S.ao = 0.7; S.fogCol = vec3(0.085, 0.030, 0.040); S.fogSun = vec3(0.0); S.fog = 0.016; S.fogY = 0.10; S.fogTop = 1.0;
  S.lp[0] = PEAK + vec3(0, 7.6, 0.4); S.lc[0] = vec3(4.0, 1.0, 0.18); S.lr[0] = 1.8; S.lp[1] = vec3(0.4, 1.3, 1.2); S.lc[1] = vec3(3.0, 0.65, 0.08); S.lr[1] = 0.95; S.lp[2] = vec3(-0.7, 1.5, -4.5); S.lc[2] = vec3(3.0, 0.65, 0.08); S.lr[2] = 1.1; S.lp[3] = vec3(0.6, 2.6, -9.5); S.lc[3] = vec3(3.0, 0.65, 0.08); S.lr[3] = 1.0;
}
vec3 sky(vec3 rd) {
  vec3 c = skyGrad(rd, vec3(0.010, 0.014, 0.040), vec3(0.24, 0.070, 0.070), vec3(0.2, 0.05, 0.03), 0.15); vec4 k = cumulus(rd, normalize(vec3(0, 0.27, -1)), 2.0, 0.50, vec3(0.20, 0.050, 0.045), vec3(0.012, 0.012, 0.030), 9.0); return mix(c, k.rgb, k.a * 0.9);
}
// 0 rock, 1 lava, 2 crags
vec4 map(vec3 p) {
  float h = land(p.xz), v = abs(river(p.xz)) - width(p.z), r = length(p.xz - PEAK.xz); vec4 a = O((p.y - h) * 0.55, (v < 0.06 && r < 24.0 && r > 0.9 && p.z > PEAK.z) || r < 0.95 ? 1.0 : 0.0);
  for (int i = 0; i < 6; i++) { float f = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 o = vec3(s * (1.75 + 0.55 * f * 0.6), 0.2 + 0.1 * f, 2.6 - 1.7 * f); float H = 1.5 - 0.12 * f + 0.6 * hash1(f + 5.0); vec3 q = p - o; q.xy = rot(s * 0.22) * q.xy; q.y += 0.9; float bd = length(q - vec3(0, H * 0.7, 0)) - H * 1.3; a = U(a, O(bd > 0.3 ? bd : crystals(q, 0.34, H * 1.75, 6, f + 2.0), 2.0)); }
  return a;
}
float detail(vec3 p, float id, vec3 n) { if (id == 1.0) return 0.03 * fbm(p * 5.0, 4); return 0.16 * ridged(p * 1.3, 5) + 0.03 * fbm(p * 8.0, 4); }
vec3 flow(vec3 p) { float v = abs(river(p.xz)) / width(p.z); vec2 q = vec2(river(p.xz) * 1.6, p.z * 0.75); q = warp2(q, 1.3, 0.4); float c = fbm2(q * vec2(2.4, 1.3), 5), pl = voronoi2(q * 2.1).y; float hot = sat(1.15 - 0.75 * v * v - 1.25 * smoothstep(0.42, 0.62, c) * smoothstep(0.05, 0.22, pl)); hot = mix(hot, 1.0, smoothstep(-8.0, -13.0, p.z) * 0.8); return mix(vec3(0.12, 0.008, 0.0), mix(vec3(1.9, 0.24, 0.02), vec3(4.4, 1.75, 0.35), smoothstep(0.55, 1.05, hot)), smoothstep(0.10, 0.6, hot)); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 1.0) { Mat m = mat(vec3(0.04, 0.02, 0.02), 0.6); m.emi = flow(p); m.ink = 0.0; return m; }
  if (id == 2.0) { Mat m = mat(vec3(0.030, 0.026, 0.040) * (0.5 + noise(p * 3.0)), 0.22); m.bump = 0.35; return m; }
  Mat m = mStone(p, vec3(0.085, 0.070, 0.080), 0.8); m.rough = 0.6; if (id == 0.0) { float r = length(p.xz - PEAK.xz); float vein = smoothstep(0.80, 0.93, ridged2(p.xz * 0.55 + 4.0, 4)) * smoothstep(9.0, 2.0, r) + smoothstep(1.35, 0.9, r); m.emi = vec3(2.6, 0.42, 0.04) * vein + vec3(0.55, 0.07, 0.01) * smoothstep(0.45, 0.0, abs(river(p.xz)) - width(p.z)) * step(PEAK.z, p.z); }
  return coat(m, p, n, vec3(0.16, 0.13, 0.14), 0.22);
}
vec4 media(vec3 p) {  // ash column, lit from the crater
  vec3 q = p - PEAK - vec3(0, 5.6, 0); if (q.y < -0.4 || abs(q.z) > 5.0) return vec4(0); float h = q.y; q.x -= 0.05 * h * h; float R = 0.42 + 0.34 * h + 0.10 * h * h; float r = length(q.xz) / R; if (r > 1.6) return vec4(0);
  vec3 w = warp(q * vec3(0.95, 0.8, 0.95) + 3.0, 0.8, 0.5); float n = 1.0 - (0.6 * abs(2.0 * noise(w * 1.1) - 1.0) + 0.3 * abs(2.0 * noise(w * 2.3) - 1.0) + 0.16 * abs(2.0 * noise(w * 5.0) - 1.0)) * 1.5, d = smoothstep(0.10, 0.30, n * 0.95 + 0.42 - r); float fire = exp(-0.95 * max(h, 0.0));
  return vec4(vec3(0.030, 0.026, 0.046) * (0.15 + 2.6 * n * n) + vec3(0.16, 0.075, 0.09) * sat(-q.x / R + 0.3 * h / 5.0) * (0.2 + 1.3 * n) + vec3(3.4, 0.62, 0.05) * fire * (0.25 + 1.2 * sq(1.0 - sat(r))), d * 3.2);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, PEAK + vec3(0, 6.6, 0.5), 1.1, vec3(0.45, 0.09, 0.012));
  if (t > 12.0) { col += vec3(0.75, 0.55, 1.0) * (bolt2(uv, vec2(0.27, 0.93), vec2(0.13, 0.50), 3.0, 0.07, 0.0035) + 0.6 * bolt2(uv, vec2(0.215, 0.74), vec2(0.36, 0.56), 5.0, 0.05, 0.002)); }
  embers(uv, 2.0, 4.5, 0.0052, vec2(0.35, 1.0), vec3(2.6, 0.62, 0.08), 1.8, col, z);
}
