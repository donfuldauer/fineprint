// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Frost Regent: a blue-skinned regent with white braids and a crown of icicles keeps watch under the aurora.
//@ focus 0.5 0.42 0.34
//@ exposure 0.90
//@ bloom 0.5
//@ contrast 0.6
//@ vignette 0.75
//@ brush 0.75
//@ inkCol 0.015 0.03 0.10
#define STEPS 200
#define STEPK 0.75

// 1 world unit is about 1 uv unit at z = 0.
void scene() {
  S.ro = vec3(0, 0.045, 4); S.ta = vec3(0, 0.045, 0); S.focal = 4.0; S.far = 20.0;
  S.keyDir = normalize(vec3(-0.60, 0.40, 0.70)); S.keyCol = vec3(1.15, 1.25, 1.60); S.keySoft = 0.16;
  S.rimDir = normalize(vec3(0.72, 0.30, -0.60)); S.rimCol = vec3(0.3, 2.4, 1.8);
  S.skyCol = vec3(0.065, 0.085, 0.22); S.groundCol = vec3(0.10, 0.06, 0.17); S.ao = 0.07;
  S.lp[0] = vec3(-0.75, 0.15, -0.20); S.lc[0] = vec3(1.1, 0.5, 2.6); S.lr[0] = 0.5;
  S.lp[1] = vec3(0.10, -0.50, 0.85); S.lc[1] = vec3(0.16, 0.34, 0.50); S.lr[1] = 0.45;
}
float curtain(vec2 u, float y0, float seed) {
  float x = u.x + 0.18 * sin(u.y * 2.0 + seed);
  float base = y0 + 0.16 * sin(x * 4.0 + seed) + 0.08 * sin(x * 9.0 + seed * 2.0);
  float h = u.y - base;
  float streak = 0.35 + 1.3 * sq(noise2(vec2(x * 26.0 + seed * 7.0, u.y * 1.2)));
  return smoothstep(-0.035, 0.015, h) * exp(-max(h, 0.0) * 3.4) * streak;
}
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / -rd.z * 4.0;
  vec3 c = mix(vec3(0.030, 0.045, 0.16), vec3(0.003, 0.006, 0.030), smoothstep(-0.3, 0.9, u.y));
  c += stars(rd, 0.6) * 0.8;
  c += vec3(0.018, 0.30, 0.18) * curtain(u, 0.12, 1.0);
  c += vec3(0.16, 0.04, 0.34) * curtain(u, 0.48, 4.0);
  c += vec3(0.008, 0.09, 0.17) * curtain(u, -0.22, 8.0);
  // far peaks
  float ridge = -0.30 + 0.24 * abs(fract(u.x * 1.6 + 0.2) - 0.5) + 0.05 * noise2(vec2(u.x * 14.0, 3.0));
  c = mix(c, vec3(0.012, 0.030, 0.085) + vec3(0.05, 0.09, 0.16) * smoothstep(-0.07, 0.0, u.y - ridge), smoothstep(0.008, -0.008, u.y - ridge));
  return c;
}
const vec3 HC = vec3(0.0, 0.12, 0.02);
const float HS = 0.265;
vec3 head(vec3 p) { return toLocal(p, HC, vec3(0.13, -0.03, 1.0), vec3(-0.03, 1, 0)) / HS; }
float lips(vec3 h) { float x = abs(h.x), y = h.y + 0.590; float top = 0.068 * (1.0 - sq(x / 0.23)) - 0.026 * exp(-x * x * 220.0), bot = -0.092 * (1.0 - sq(x / 0.23)); return max(max(y - top, bot - y), x - 0.23); }
// A braid: two strands of beads crossing along a Bezier.
float braid(vec3 p, vec3 a, vec3 b, vec3 c, float r) {
  vec2 h = bezier(p, a, b, c); if (h.x > r * 2.5) return h.x - r * 1.6;
  float d = 1e3, L = length(b - a) + length(c - b), n = floor(L / (r * 0.95));
  float i0 = floor(h.y * n);
  for (float i = i0 - 1.0; i <= i0 + 2.0; i++) {
    if (i < 0.0 || i > n) continue; float t = i / n, s = mod(i, 2.0) < 0.5 ? -1.0 : 1.0;
    vec3 o = mix(mix(a, b, t), mix(b, c, t), t), T = normalize(mix(b - a, c - b, t) + 1e-5), sd = normalize(cross(T, vec3(0, 0, 1))), q = p - o - sd * s * r * 0.36;
    vec3 ax = normalize(T - sd * s * 0.85); float al = dot(q, ax); vec3 pr = q - ax * al; float w = r * (1.0 - 0.38 * t);
    d = min(d, (length(vec3(pr / (w * 0.66)) + vec3(0)) * 0.0 + length(vec2(length(pr) / (w * 0.66), al / (w * 1.12))) - 1.0) * w * 0.6);
  }
  return d;
}
float icicle(vec3 p, vec3 a, vec3 b, float r) {
  vec3 d = b - a; float L = length(d); vec3 q = toLocal(p, a, d, vec3(0, 0, 1)); q = vec3(q.x, q.z, q.y);
  float t = sat(q.y / L); float hx = hexPrism(q.xz, r * (1.0 - t) * (1.0 + 0.10 * sin(t * 17.0 + a.x * 30.0)) + 0.001);
  return max(hx, max(q.y - L, -q.y)) * 0.8;
}
// 1 skin, 2 ice, 3 eye, 4 hair, 5 fur, 6 robe, 7 silver, 8 lash and brow, 9 gem
vec4 map(vec3 p) {
  float bd = length((p - vec3(0, -0.15, 0)) * vec3(0.95, 0.92, 1)) - 1.05; if (bd > 0.2) return O(bd, 1.0);
  vec3 h = head(p), ha = vec3(abs(h.x), h.yz);
  float fc = face(h);
  fc = smin(fc, limb(ha, vec3(0.60, -0.38, 0.20), vec3(0.11, -0.95, 0.62), 0.12, 0.10), 0.13);
  fc = smin(fc, ellipsoid(h - vec3(0, -0.590, 0.80), vec3(0.19, 0.075, 0.10)), 0.06);
  fc = smax(fc, -tube(ha, vec3(0, -0.592, 0.92), vec3(0.11, -0.582, 0.92), vec3(0.23, -0.575, 0.81), 0.015, 0.008), 0.02);
  fc = smax(fc, -ellipsoid(ha - vec3(0.335, 0.060, 0.92), vec3(0.225, 0.100, 0.23)), 0.035);
  float nk = limb(p, vec3(0, -0.42, -0.05), HC + vec3(0, -0.10, -0.03), 0.112, 0.092);
  vec4 r = O(smin(fc * HS, nk, 0.03) * 0.9, 1.0);
  // eyes, lids, brows
  r = U(r, O(ellipsoid(ha - vec3(0.335, 0.055, 0.660), vec3(0.235, 0.140, 0.185)) * HS, 3.0));
  float lid = tube(ha, vec3(0.135, 0.058, 0.892), vec3(0.340, 0.162, 0.950), vec3(0.600, 0.095, 0.760), 0.030, 0.022);
  r = U(r, O(lid * HS, 8.0));
  float brow = tube(ha, vec3(0.13, 0.275, 0.915), vec3(0.38, 0.400, 0.900), vec3(0.68, 0.300, 0.665), 0.040, 0.012);
  r = U(r, O(brow * HS, 4.0));
  // hair: swept back, two long braids and a loose lock each side
  float hr = ellipsoid(h - vec3(0, 0.34, -0.24), vec3(0.98, 0.95, 0.96));
  hr = smin(hr, ellipsoid(ha - vec3(0.66, -0.05, -0.30), vec3(0.42, 0.90, 0.55)), 0.2);
  hr = max(hr, -ellipsoid(h - vec3(0, -0.25, 0.75), vec3(0.80, 1.07, 0.82)));
  hr = max(hr, -ellipsoid(h - vec3(0, -0.75, 0.40), vec3(0.72, 0.80, 0.80)));
  for (int i = 0; i < 2; i++) { float s = i == 0 ? -1.0 : 1.0; hr = min(hr, lock_(h, vec3(s * 0.10, 0.96, 0.62), vec3(s * 0.84, 0.85, 0.72), vec3(s * 0.92, -0.05, 0.28), 0.22, float(i))); }
  r = U(r, O(hr * HS * 0.8, 4.0));
  vec3 a = vec3(abs(p.x), p.yz);
  r = U(r, O(braid(a, vec3(0.215, 0.07, 0.01), vec3(0.365, -0.28, 0.16), vec3(0.260, -0.74, 0.27), 0.066), 4.0));
  r = U(r, O(torus(a - vec3(0.270, -0.690, 0.262), 0.040, 0.016), 7.0));
  r = U(r, O(limb(a, vec3(0.263, -0.72, 0.268), vec3(0.245, -0.84, 0.275), 0.034, 0.006), 4.0));
  // crown: a silver band and a fan of icicles
  vec3 cr = h - vec3(0, 0.66, -0.12); cr.y += 0.20 * cr.z;
  float band = length(vec2(max(abs(length(cr.xz * vec2(1.0, 0.95)) - 0.90) - 0.035, 0.0), max(abs(cr.y) - 0.075, 0.0))) - 0.030;
  r = U(r, O(band * HS * 0.8, 7.0));
  float ic = 1e3;
  for (int i = 0; i < 11; i++) {
    float k = float(i) - 5.0, an = k * 0.27, odd = mod(float(i), 2.0);
    vec3 o = vec3(sin(an) * 0.92, 0.70 - 0.012 * k * k, cos(an) * 0.93 - 0.14);
    float L = (odd > 0.5 ? 0.52 : 1.18) - 0.022 * k * k;
    if (i == 5) L = 1.35;
    vec3 dir = normalize(vec3(sin(an) * 0.72, 1.0, cos(an) * 0.10 - 0.08));
    ic = min(ic, icicle(h, o - dir * 0.06, o + dir * L, odd > 0.5 ? 0.100 : 0.145));
  }
  r = U(r, O(ic * HS, 2.0));
  r = U(r, O(gem(h - vec3(0, 0.70, 0.83), vec3(0.11, 0.16, 0.07), 5.0) * HS, 9.0));
  r = U(r, O(torus((h - vec3(0, 0.70, 0.81)).xzy * vec3(1, 1, 0.70), 0.130, 0.035) * HS * 0.7, 7.0));
  // white fur collar: a thick mantle rising behind the neck
  { vec3 q = p - vec3(0, -0.390, -0.07);
    float fz = fbm(p * 22.0, 3);
    float d = tube(a - vec3(0, -0.390, -0.07), vec3(0.0, -0.08, 0.19), vec3(0.34, -0.06, 0.17), vec3(0.34, 0.16, -0.06), 0.085, 0.105);
    d = smin(d, tube(a - vec3(0, -0.390, -0.07), vec3(0.34, 0.16, -0.06), vec3(0.28, 0.33, -0.18), vec3(0.0, 0.28, -0.20), 0.105, 0.085), 0.05);
    d = smin(d, ellipsoid(a - vec3(0.34, -0.56, -0.08), vec3(0.24, 0.14, 0.21)), 0.09);
    d += 0.050 * (0.5 - fz) + 0.016 * (0.5 - noise(p * 70.0));
    r = U(r, O(d * 0.6, 5.0)); }
  // robe and clasp
  float g = ellipsoid(p - vec3(0, -0.90, -0.12), vec3(0.40, 0.48, 0.23));
  g = smin(g, limb(a, vec3(0.45, -0.68, -0.12), vec3(0.54, -1.25, -0.06), 0.12, 0.11), 0.08);
  g = smin(g, limb(p, vec3(0, -1.0, -0.12), vec3(0, -1.40, -0.12), 0.32, 0.40), 0.10);
  r = U(r, O(g * 0.9, 6.0));
  vec3 cl = p - vec3(0, -0.505, 0.190); r = U(r, O(gem(cl, vec3(0.048, 0.060, 0.030), 9.0), 9.0)); r = U(r, O(torus(cl.xzy * vec3(1, 1, 0.80), 0.055, 0.012) * 0.75, 7.0));
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 4.0) return 0.007 * strands(p, vec3(abs(p.x) * 0.3, 1.0, 0.0), 60.0);
  if (id == 5.0) return 0.010 * strands(p, vec3(p.x, p.y + 0.4, 0.0), 55.0);
  if (id == 6.0) return 0.004 * fbm(p * 30.0, 3);
  if (id == 2.0) return 0.004 * fbm(p * vec3(30, 8, 30), 3);
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = head(p);
  if (id == 1.0) {
    Mat m = mSkin(vec3(0.215, 0.375, 0.620)); m.rough = 0.55; m.bump = 0.0; m.ink = 0.35;
    if (h.z > 0.4 && h.y > -0.9) {
      float x = abs(h.x), l = lips(h);
      m.col = mix(m.col, vec3(0.085, 0.055, 0.22) * (h.y > -0.59 ? 0.8 : 1.3), smoothstep(0.012, -0.008, l)); if (l < 0.0) { m.rough = 0.3; m.ink = 0.7; }
      m.col = mix(m.col, vec3(0.018, 0.016, 0.07), smoothstep(0.016, 0.006, abs(h.y + 0.590 - 0.02 * sq(h.x / 0.23))) * step(x, 0.22));
      m.col = mix(m.col, vec3(0.11, 0.10, 0.40), 0.55 * smoothstep(0.24, 0.08, length((vec2(x, h.y) - vec2(0.36, 0.14)) * vec2(0.8, 1.6))));
    }
    return m;
  }
  if (id == 2.0) { float u = sat((p.y - 0.30) / 0.38); Mat m = mCrystal(vec3(0.015, 0.09, 0.28), vec3(0.34, 0.68, 0.95)); m.emi = mix(vec3(0.012, 0.075, 0.24), vec3(0.20, 0.55, 0.80), u * u); m.wear = 0.8; return m; }
  if (id == 3.0) {
    float s = h.x < 0.0 ? -1.0 : 1.0; vec2 e = vec2(h.x - s * 0.328, h.y - 0.048);
    float r = length(e);
    vec3 c = vec3(0.12, 0.17, 0.30);
    float iris = smoothstep(0.100, 0.088, r);
    vec3 ic = mix(vec3(0.45, 0.95, 1.0), vec3(0.004, 0.15, 0.55), smoothstep(0.030, 0.092, r));
    c = mix(c, ic, iris); c = mix(c, vec3(0.003, 0.012, 0.05), smoothstep(0.036, 0.028, r));
    Mat m = mat(c * 0.6, 0.08); m.bump = 0.0; m.ink = 0.25;
    m.emi = c * mix(0.10, 0.80, iris) + vec3(3.0) * smoothstep(0.028, 0.016, length(e - vec2(-0.040, 0.030)));
    return m;
  }
  if (id == 4.0) { float st = noise(p * vec3(110.0, 14.0, 110.0)); Mat m = mat(vec3(0.52, 0.55, 0.70) * (0.70 + 0.55 * st), 0.42); m.sheen = 0.6; m.sss = 0.5; m.bump = 0.8; m.ink = 0.55; return m; }
  if (id == 5.0) { Mat m = mat(mix(vec3(0.22, 0.26, 0.45), vec3(0.72, 0.74, 0.82), noise(p * 38.0)), 0.9); m.sheen = 0.8; m.sss = 0.7; m.bump = 0.9; m.ink = 0.3; return m; }
  if (id == 6.0) { Mat m = mCloth(p, vec3(0.018, 0.030, 0.17)); m.rough = 0.55; m.sheen = 1.0; vec2 u = warp2(p.xy * 15.0, 1.0, 0.3); float v = abs(sin(u.x * 2.2) * cos(u.y * 1.7) + 0.4 * sin(u.x * 4.4 + u.y * 3.0)); m.col = mix(m.col, vec3(0.20, 0.30, 0.50), smoothstep(0.08, 0.03, abs(v - 0.45)) * 0.7); return m; }
  if (id == 7.0) { Mat m = mSteel(p, vec3(0.65, 0.74, 0.92)); m.rough = 0.25; m.emi = vec3(0.015, 0.022, 0.045); return m; }
  if (id == 9.0) { Mat m = mCrystal(vec3(0.02, 0.18, 0.55), vec3(0.25, 0.75, 1.0)); m.emi = vec3(0.04, 0.35, 0.85); return m; }
  return mat(vec3(0.015, 0.020, 0.075), 0.4);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  for (int i = 0; i < 2; i++) { vec3 w = HC + vec3(i == 0 ? -0.075 : 0.10, 0.014, 0.25); col += halo(ro, rd, t + 0.06, w, 0.055, vec3(0.012, 0.07, 0.15)); }
  flakes(uv, 21.0, 2.5, 0.011, 2, vec3(0.65, 0.85, 1.0), vec3(0.30, 0.50, 0.90), 2.0, col, z);
  embers(uv, 23.0, 2.0, 0.003, vec2(-0.3, -1.0), vec3(0.7, 1.0, 1.4), 2.0, col, z);
}
