// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Rite of Ashen Roses: a black gauntlet offers a rose, and somebody's name burns away with it.
//@ focus 0.5 0.38 0.36
//@ exposure 0.95
//@ contrast 0.6
//@ inkCol 0.09 0.02 0.04
#define STEPS 200
#define STEPK 0.7

const vec3 RC = vec3(0.0, 1.28, 0.0);
void scene() {
  S.ro = vec3(-0.35, 1.75, 4.2); S.ta = vec3(0.02, 1.13, 0.0); S.focal = 3.35; S.far = 30.0;
  S.keyDir = normalize(vec3(-0.65, 0.85, 0.45)); S.keyCol = vec3(2.6, 2.0, 2.1); S.keySoft = 0.08; S.rimDir = normalize(vec3(0.70, 0.35, -0.65)); S.rimCol = vec3(4.6, 1.15, 0.42);
  S.skyCol = vec3(0.085, 0.060, 0.095); S.groundCol = vec3(0.15, 0.030, 0.020); S.ao = 0.14; S.fogCol = vec3(0.016, 0.006, 0.013); S.fog = 0.06;
  S.lp[0] = RC + vec3(0.02, 0.10, 0.0); S.lc[0] = vec3(3.0, 0.65, 0.18); S.lr[0] = 0.16; S.lp[1] = vec3(0, 0.15, -0.3); S.lc[1] = vec3(3.6, 0.50, 0.20); S.lr[1] = 0.7;
}
vec3 sky(vec3 rd) { return vec3(0.012, 0.004, 0.010); }
// y in 0..1 up the petal
float petalR(float R, float h, float curl) { return R * (0.30 + 0.70 * sqrt(sat(h))) + curl * h * h * h * h; }
vec4 rose(vec3 q) {  // distance, layer, height along the petal, sector hash
  vec4 b = vec4(1e3, 0, 0, 0); float l = length(q.xz), an = atan(q.z, q.x);
  for (int j = 0; j < 7; j++) { float k = float(j), n = j < 2 ? 3.0 : j < 4 ? 4.0 : 5.0; float R = 0.046 + 0.066 * k, H = 0.50 + 0.020 * k - 0.0105 * k * k, base = -0.24 - 0.004 * k, curl = 0.012 + 0.0048 * k * k; float off = k * 1.17;
    for (int s = 0; s < 2; s++) { float a = TAU / n, u = (an - off) / a; float id = floor(u) + float(s); float da = (u - id) * a; float e = hash1(id - n * floor(id / n) + k * 11.0 + 5.0); float hh = H * (0.90 + 0.18 * e); float h = (q.y - base) / hh; float Rr = petalR(R * (1.0 + 0.05 * (e - 0.5) + 0.030 * da), h, curl) + 0.012 * sin(da * 7.0 + e * 9.0) * h; float d = abs(l - Rr) * mix(0.9, 0.55, sat(h) * sat(k / 4.0)) - 0.006; float x = da * max(Rr, 0.05), W = Rr * a * 0.66; float hx = x / W; float top = hh * (1.0 - 0.42 * hx * hx * hx * hx - 0.10 * hx * hx + 0.05 * exp(-hx * hx * 30.0)) ; d = max(d, max(abs(x) - W, max((q.y - base) - top, base - q.y))); if (d < b.x) b = vec4(d, k, h, e); } }
  b.x *= 0.75; return b;
}
// 0 floor, 1 petals, 2 stem, 3 steel, 4 trim, 5 leaf, 6 candle, 7 flame, 8 fallen roses
vec4 map(vec3 p) {
  vec4 r = O(p.y + 0.55, 0.0); vec3 q = p - RC; q.xy = rot(-0.08) * q.xy; q.yz = rot(0.62) * q.yz; float bd = length(q) - 0.78; if (bd > 0.15) r = U(r, O(bd, 1.0)); else { r = U(r, O(rose(q).x, 1.0)); r = U(r, O(ellipsoid(q + vec3(0, 0.25, 0), vec3(0.11, 0.09, 0.11)), 2.0)); for (int i = 0; i < 1; i++) { float id; vec2 k = polar(q.xz, 5.0, id); r = U(r, O(frond(vec3(k.x, q.y, k.y), vec3(0.05, -0.20, 0), vec3(0.25, -0.24, 0), vec3(0.46, -0.10 - 0.08 * hash1(id + 9.0), 0), 0.055, 0.0).x, 5.0)); } }
  r = U(r, O(gnarl(p, RC + vec3(0, -0.2, 0.0), vec3(0.06, 0.7, 0.05), vec3(-0.04, -0.2, 0.06), 0.034, 0.040), 2.0)); for (int i = 0; i < 5; i++) { float k = float(i), a = k * 2.3; vec3 o = vec3(0.03 * sin(k), 0.98 - 0.17 * k, 0.03); vec3 e = vec3(cos(a), 0.35, sin(a)); r = U(r, O(limb(p, o, o + e * 0.095, 0.020, 0.002), 2.0)); }
  for (int i = 0; i < 2; i++) { float s = i == 0 ? -1.0 : 1.0; r = U(r, O(frond(p, vec3(0, 0.84 - 0.15 * float(i), 0.02), vec3(s * 0.24, 1.02 - 0.15 * float(i), 0.12), vec3(s * 0.52, 0.80 - 0.10 * float(i), 0.18), 0.10, 0.0).x, 5.0)); }
  // the gauntlet, closed on the stem
  { vec3 g = p - vec3(0.02, 0.36, 0.06); float d = gem(g - vec3(0.13, -0.02, -0.06), vec3(0.17, 0.21, 0.13), 3.0), t = 1e3; for (int i = 0; i < 4; i++) { float k = float(i); float y = 0.17 - 0.112 * k; vec3 a = vec3(0.20, y - 0.02, 0.04), b = vec3(0.10, y, 0.165), c = vec3(-0.095, y + 0.01, 0.13), e = vec3(-0.12, y + 0.02, 0.0); d = min(d, limb(g, a, b, 0.068, 0.062)); d = min(d, limb(g, b, c, 0.058, 0.052)); d = min(d, limb(g, c, e, 0.050, 0.034)); t = min(t, ellipsoid(g - b - vec3(0.01, 0, 0.035), vec3(0.052, 0.045, 0.045))); t = min(t, horn(g, b + vec3(0, 0, 0.05), b + vec3(0.01, 0.02, 0.10), b + vec3(0.0, 0.05, 0.13), 0.022, 1.0)); } d = min(d, limb(g, vec3(0.08, 0.17, -0.10), vec3(-0.08, 0.25, 0.0), 0.070, 0.056)); d = min(d, limb(g, vec3(-0.08, 0.25, 0.0), vec3(-0.13, 0.23, 0.12), 0.052, 0.034)); vec3 w = toLocal(g, vec3(0.16, -0.20, -0.08), normalize(vec3(0.42, -1.0, -0.22)), vec3(0, 0, 1)); for (int i = 0; i < 4; i++) { float k = float(i); vec3 e = w - vec3(0, 0, 0.13 * k); d = min(d, max(abs(length(e.xy) - (0.155 + 0.028 * k + 0.11 * e.z)) - 0.012, abs(e.z - 0.05) - 0.085) * 0.8); t = min(t, length(vec2(length(e.xy) - (0.155 + 0.028 * k + 0.11 * -0.03) - 0.006, e.z + 0.03)) - 0.013); } d = min(d, limb(w, vec3(0), vec3(0, 0, 1.0), 0.13, 0.20)); r = U(r, O(d, 3.0)); r = U(r, O(t, 4.0)); }
  // ring of candles on the ritual floor
  { float id; vec2 k = polar(rot(0.2) * (p.xz - vec2(0, -0.5)), 11.0, id); float h = 0.12 + 0.20 * hash1(id + 7.0); vec3 e = vec3(k.x - 1.75, p.y + 0.55, k.y); r = U(r, O(smin(cyl(e - vec3(0, h, 0), 0.055, h, 0.01), ellipsoid(e, vec3(0.12, 0.03, 0.12)), 0.04), 6.0)); e.y -= 2.0 * h + 0.07; r = U(r, O((length(vec3(e.x, e.y * 0.42, e.z)) - 0.026 * sqrt(sat(1.0 - e.y / 0.10 * 0.7))) * 0.8, 7.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.02 * fbm(p * 7.0, 5) + 0.012 * bricks(p.xz * 1.6).x; if (id == 1.0) return 0.010 * fbm(p * 16.0, 4) + 0.006 * strands(p - RC, vec3(p.x, 1.2, p.z), 40.0); if (id == 3.0) return 0.004 * fbm(p * 24.0, 4) + 0.006 * smoothstep(0.55, 0.8, ridged(p * 6.0, 3)); return 0.006 * fbm(p * 24.0, 3); }
float runes(vec2 u) { float R = length(u), a = atan(u.y, u.x), g = 0.0; g += smoothstep(0.022, 0.006, abs(R - 1.45)); g += smoothstep(0.018, 0.005, abs(R - 1.20)); g += smoothstep(0.018, 0.005, abs(R - 0.62)); float n = 26.0, s = floor(a / TAU * n); vec2 c = vec2((fract(a / TAU * n) - 0.5) * TAU / n * R, R - 1.325); vec2 h = hash22(vec2(s, 5.0) + 0.5); float d = min(abs(c.x + 0.03 * (h.x - 0.5)) + step(0.075, abs(c.y)), abs(c.y - 0.05 * (h.y - 0.5) - c.x * (h.x > 0.5 ? 0.9 : -0.9)) + step(0.065, abs(c.x))); d = min(d, abs(length(c - vec2(0, 0.03)) - 0.035) + step(h.x, 0.6)); g += smoothstep(0.014, 0.004, d); for (int i = 0; i < 2; i++) { float id; vec2 k = polar(rot(float(i) * PI / 3.0) * u, 3.0, id); g += smoothstep(0.018, 0.005, abs(k.x - 0.60)) * step(R, 1.2); } return sat(g); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mStone(p, vec3(0.055, 0.040, 0.050), 2.5); m.rough = 0.5; m.emi = vec3(2.6, 0.26, 0.10) * runes(p.xz - vec2(0, -0.5)) + vec3(0.16, 0.014, 0.008) * exp(-0.5 * dot(p.xz, p.xz)); return m; }
  if (id == 1.0) { vec3 q = p - RC; q.xy = rot(-0.08) * q.xy; q.yz = rot(0.62) * q.yz; vec4 s = rose(q); float bu = s.z * 0.55 + 0.075 * s.y + 0.55 * (fbm(p * 7.0, 5) - 0.5) + 0.85 * q.x + 0.12 * (s.w - 0.5); float e = bu - 0.80; vec3 c = mix(vec3(0.045, 0.002, 0.010), vec3(0.50, 0.012, 0.034), smoothstep(0.2, 0.9, s.z)); c = mix(c, vec3(0.050, 0.044, 0.048) * (0.6 + 1.5 * fbm(p * 30.0, 3)), smoothstep(0.0, 0.05, e)); c = mix(c, vec3(0.34, 0.31, 0.32), smoothstep(0.24, 0.40, e) * 0.7); Mat m = mat(c, 0.55); m.sss = 0.7; m.sheen = 0.5; float g = smoothstep(0.060, 0.0, abs(e - 0.012)); m.emi = mix(vec3(1.0, 0.12, 0.015), vec3(1.0, 0.52, 0.12), g) * 3.6 * g * g + vec3(0.60, 0.05, 0.01) * smoothstep(0.14, 0.0, abs(e - 0.02)) + vec3(1.6, 0.35, 0.05) * smoothstep(0.80, 0.93, ridged(p * 6.0, 3)) * smoothstep(0.03, 0.10, e) * smoothstep(0.35, 0.10, e); return m; }
  if (id == 2.0) { Mat m = mBark(p * 3.0, vec3(0.07, 0.075, 0.045)); return m; } if (id == 3.0) { Mat m = mSteel(p, vec3(0.17, 0.15, 0.185)); m.rough = 0.38; return m; } if (id == 4.0) return mGold(p); if (id == 5.0) { Mat m = mLeaf(p, vec3(0.020, 0.045, 0.028), vec3(0.055, 0.095, 0.045)); float e = fbm(p * 8.0, 4) + p.x * 0.35 - 0.62; m.emi = vec3(2.6, 0.7, 0.10) * smoothstep(0.03, 0.0, abs(e)); m.col = mix(m.col, vec3(0.03), smoothstep(0.0, 0.03, e)); return m; }
  if (id == 6.0) { Mat m = mat(vec3(0.42, 0.06, 0.06), 0.45); m.sss = 1.0; return m; } return mNeon(vec3(1.0, 0.55, 0.18), 4.0);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t + 0.3, RC + vec3(0.12, 0.1, 0), 0.42, vec3(0.12, 0.028, 0.008)); { float id; for (int i = 0; i < 11; i++) { float a = float(i) * TAU / 11.0 - 0.2; float h = 0.12 + 0.20 * hash1(float(i > 5 ? i - 11 : i) + 7.0); col += halo(ro, rd, t + 0.1, vec3(1.75 * cos(a), -0.48 + 2.0 * h, 1.75 * sin(a) - 0.5), 0.12, vec3(0.42, 0.16, 0.04)); } }
  // smoke and ash torn off to the upper right
  { vec2 q = uv - vec2(0.05, 0.22); vec2 d = normalize(vec2(0.62, 0.78)); float x = dot(q, d), y = dot(q, vec2(-d.y, d.x)); y += 0.10 * sin(x * 5.0) * x; float w = 0.10 + 0.42 * x; float m = smoothstep(0.0, 0.25, x) * exp(-sq(y / w) * 1.6); float n = fbm2(warp2(vec2(x * 2.2, y * 4.5), 1.6, 0.5) + 3.0, 6); float a = m * smoothstep(0.36, 0.72, n); vec3 c = mix(vec3(0.10, 0.075, 0.085), vec3(0.75, 0.17, 0.05), exp(-x * 2.2) * 0.8); if (t > 3.6) col = mix(col, c, a * 0.95); }
  for (int i = 0; i < 70; i++) { float f = float(i), h = hash1(f + 3.0), g = hash1(f + 91.0), x = 0.05 + 1.05 * h; vec2 d = normalize(vec2(0.62, 0.78)); vec2 c = vec2(0.10, 0.22) + d * x + vec2(-d.y, d.x) * ((g - 0.5) * (0.30 + 0.75 * x) - 0.10 * sin(x * 5.0) * x); vec2 e = rot(f * 1.7) * (uv - c); float s = (0.006 + 0.016 * hash1(f + 201.0) * hash1(f + 33.0)) * (1.1 - 0.5 * x); e.x *= 1.0 + 1.4 * hash1(f + 55.0); float w = length(e) - s * (0.7 + 0.5 * sin(atan(e.y, e.x) * 3.0 + f)); if (w < s) { float hot = step(0.45, hash1(f + 77.0)) * (1.1 - x); vec3 a = mix(vec3(0.085, 0.070, 0.078), vec3(0.05), h); dab(col, z, a + vec3(2.8, 0.75, 0.12) * hot * smoothstep(-s * 0.6, 0.0, w), smoothstep(0.003, -0.003, w), 3.6); } }
  embers(uv, 7.0, 3.6, 0.0050, vec2(0.62, 0.78), vec3(2.4, 0.75, 0.15), 2.8, col, z);
}
