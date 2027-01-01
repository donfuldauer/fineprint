// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Tide Singer: a deep teal sea person with fin ears and a coral crown looks up out of the sunlit water.
//@ focus 0.5 0.42 0.38
//@ exposure 1.0
//@ contrast 0.50
//@ vignette 0.75
//@ bloom 0.8
//@ inkCol 0.01 0.04 0.07
#define STEPS 200
#define STEPK 0.75

void scene() {
  S.ro = vec3(0.0, -0.35, 14.0); S.ta = vec3(0.0, -0.56, 0.0); S.focal = 4.0; S.far = 60.0;
  S.keyDir = normalize(vec3(-0.55, 0.62, 0.62)); S.keyCol = vec3(1.9, 2.0, 1.75); S.keySoft = 0.14;
  S.rimDir = normalize(vec3(0.70, 0.40, -0.55)); S.rimCol = vec3(0.7, 3.2, 3.6);
  S.skyCol = vec3(0.07, 0.20, 0.26); S.groundCol = vec3(0.05, 0.05, 0.11); S.ao = 0.40; S.fogCol = vec3(0.0, 0.05, 0.09); S.fog = 0.006;
  S.lp[0] = vec3(2.2, -0.8, 2.0); S.lc[0] = vec3(0.9, 0.30, 0.40); S.lr[0] = 1.8;
}
vec3 sky(vec3 rd) {
  vec3 c = mix(vec3(0.002, 0.012, 0.035), vec3(0.006, 0.085, 0.125), smoothstep(-0.26, 0.03, rd.y)); c = mix(c, vec3(0.035, 0.24, 0.28), smoothstep(0.0, 0.20, rd.y));
  c += vec3(0.13, 0.46, 0.44) * exp(-length((rd.xy - vec2(-0.02, 0.05)) * vec2(1.3, 1.0)) * 11.0);
  vec3 v = voronoi2(warp2(rd.xz / (abs(rd.y) + 0.12) * 5.0, 1.0, 0.5)); c += vec3(0.25, 0.60, 0.55) * smoothstep(0.14, 0.0, v.y) * smoothstep(0.08, 0.2, rd.y) * 0.5;
  return c;
}
const vec3 EC = vec3(0.37, 0.04, 0.62);
vec3 HD(vec3 p) { p.xz = rot(0.16) * p.xz; p.xy = rot(-0.05) * p.xy; return p; }
float headD(vec3 p) {
  vec3 q = vec3(abs(p.x), p.yz);
  float d = ellipsoid(p - vec3(0, 0.22, -0.08), vec3(0.84, 0.94, 0.98));
  d = smin(d, ellipsoid(p - vec3(0, -0.40, 0.18), vec3(0.54, 0.68, 0.66)), 0.40);
  d = smin(d, ball(q - vec3(0.38, -0.24, 0.46), 0.23), 0.28);
  d = smax(d, -ellipsoid(q - vec3(0.37, 0.05, 0.99), vec3(0.255, 0.138, 0.28)), 0.07);
  d = smin(d, limb(p, vec3(0, 0.10, 0.84), vec3(0, -0.27, 1.01), 0.042, 0.075), 0.11);
  d = smin(d, ball(q - vec3(0.085, -0.30, 0.93), 0.058), 0.06);
  d = smin(d, tube(q, vec3(0.0, -0.54, 0.90), vec3(0.11, -0.535, 0.89), vec3(0.27, -0.515, 0.76), 0.044, 0.014), 0.035);
  d = smin(d, tube(q, vec3(0.0, -0.66, 0.87), vec3(0.12, -0.635, 0.86), vec3(0.26, -0.515, 0.76), 0.052, 0.014), 0.030);
  return smin(d, ball(p - vec3(0, -0.90, 0.58), 0.15), 0.18);
}
// a fin ear: a scalloped membrane on five spines. x distance, y 1 on the spines
vec2 fin(vec3 p) {
  vec3 q = vec3(abs(p.x) - 0.80, p.y + 0.02, p.z + 0.06); q.xz = rot(0.42) * q.xz; q.z += 0.12 * q.x * q.x;
  if (length(q - vec3(0.6, 0.1, 0)) > 1.5) return vec2(length(q - vec3(0.6, 0.1, 0)) - 1.3, 0);
  float r = length(q.xy), a = atan(q.y, q.x);
  float L = mix(0.62, 1.22, smoothstep(-0.8, 0.75, a)) * (1.0 - 0.20 * sq(sin((a + 0.66) * 5.6)));
  float m = max(max(r - L, (a - 0.98) * r), (-0.72 - a) * r); m = length(max(vec2(m, abs(q.z) - 0.012), 0.0)) - 0.008;
  float s = 1e3; for (int i = 0; i < 5; i++) { float an = -0.66 + 0.4 * float(i), l = mix(0.62, 1.22, smoothstep(-0.8, 0.75, an)) * 0.99; s = min(s, limb(q, vec3(0), vec3(cos(an) * l, sin(an) * l, 0.0), 0.055, 0.012)); }
  return s < m ? vec2(s, 1) : vec2(m * 0.7, 0);
}
float coral(vec3 p) {
  vec3 m = vec3(abs(p.x), p.yz); if (length(p - vec3(0, 1.45, -0.1)) > 1.7) return length(p - vec3(0, 1.45, -0.1)) - 1.5;
  float d = tube(m, vec3(0.08, 0.98, 0.42), vec3(0.04, 1.45, 0.42), vec3(0.16, 1.82, 0.30), 0.085, 0.052);
  d = smin(d, tube(m, vec3(0.08, 1.35, 0.41), vec3(0.28, 1.46, 0.40), vec3(0.30, 1.68, 0.38), 0.058, 0.044), 0.06);
  d = smin(d, tube(m, vec3(0.34, 0.94, 0.34), vec3(0.62, 1.28, 0.30), vec3(0.58, 1.86, 0.14), 0.105, 0.052), 0.07);
  d = smin(d, tube(m, vec3(0.53, 1.31, 0.28), vec3(0.88, 1.36, 0.25), vec3(0.98, 1.68, 0.20), 0.070, 0.048), 0.07);
  d = smin(d, tube(m, vec3(0.56, 1.56, 0.22), vec3(0.34, 1.66, 0.22), vec3(0.34, 1.95, 0.18), 0.052, 0.040), 0.05);
  d = smin(d, tube(m, vec3(0.58, 0.80, 0.10), vec3(1.00, 0.95, 0.05), vec3(1.26, 1.30, -0.08), 0.095, 0.052), 0.07);
  d = smin(d, tube(m, vec3(0.95, 1.01, 0.04), vec3(1.25, 0.96, 0.02), vec3(1.46, 1.10, -0.02), 0.058, 0.042), 0.05);
  return d;
}
// 1 skin, 2 eye, 3 lash, 4 hair, 5 fin, 6 spine, 7 coral, 8 pearl, 9 garment, 10 shell gold
vec4 map(vec3 p) {
  vec4 r = O(length(p - vec3(0, -1.2, -0.4)) - 4.6, 1.0); if (r.x > 0.3) return r;
  vec3 h = HD(p), q = vec3(abs(h.x), h.yz);
  float d = headD(h);
  d = smin(d, limb(p, vec3(0, -0.5, -0.12), vec3(0, -1.9, -0.28), 0.41, 0.52), 0.16);
  d = smin(d, limb(vec3(abs(p.x), p.yz), vec3(0.15, -1.80, -0.30), vec3(1.55, -2.50, -0.40), 0.36, 0.46), 0.55);
  d = smin(d, ellipsoid(p - vec3(0, -3.0, -0.35), vec3(1.35, 1.15, 0.72)), 0.35);
  r = O(d * 0.9, 1.0);
  r = U(r, O(ball(q - EC, 0.245), 2.0));
  d = tube(q, vec3(0.13, 0.01, 0.86), vec3(0.37, 0.235, 0.99), vec3(0.66, 0.11, 0.74), 0.030, 0.024);
  r = U(r, O(d, 3.0));
  d = tube(q, vec3(0.14, 0.01, 0.85), vec3(0.38, -0.155, 0.93), vec3(0.62, 0.09, 0.75), 0.018, 0.018);
  r = SU(r, O(d, 1.0), 0.04);
  r = U(r, O(tube(q, vec3(0.12, 0.31, 0.91), vec3(0.38, 0.45, 0.95), vec3(0.70, 0.30, 0.68), 0.036, 0.012), 3.0));
  vec2 f = fin(h); r = U(r, O(f.x, 5.0 + f.y));
  r = U(r, O(coral(h), 7.0));
  // hair: a cap behind the brow and long drifting tresses
  { float cap = ellipsoid(h - vec3(0, 0.34, -0.22), vec3(0.95, 0.98, 0.99)); cap = smax(cap, -ellipsoid(h - vec3(0, -0.22, 0.75), vec3(0.76, 1.08, 0.85)), 0.06);
    float t = cap; for (int i = 0; i < 5; i++) { float k = float(i), w = 0.12 * k;
      vec3 qw = q; qw.x -= 0.12 * sin(q.y * 3.2 + k * 1.7) * smoothstep(0.4, -0.8, q.y);
      t = min(t, lock_(qw, vec3(0.30 + 0.12 * k, 1.05 - 0.11 * k, 0.30 - 0.22 * k), vec3(1.22 + 0.15 * k, 0.10 - w, -0.25 - 0.12 * k), vec3(0.90 + 0.42 * k, -2.70 + 0.34 * k, -0.20 - 0.1 * k), 0.37, k) * 0.85); }
    t = min(t, lock_(h, vec3(-0.05, 1.08, 0.62), vec3(-0.80, 0.86, 0.76), vec3(-0.90, -0.10, 0.46), 0.17, 7.0)); t = min(t, lock_(h, vec3(0.05, 1.08, 0.62), vec3(0.76, 0.90, 0.74), vec3(0.92, 0.08, 0.40), 0.16, 9.0));
    r = U(r, O(t, 4.0)); }
  // pearls: a string over the brow with a drop, studs on the lobes, a necklace
  { d = 1e3; for (int i = 0; i < 6; i++) { float k = float(i) + 0.5, x = 0.135 * k; d = min(d, ball(q - vec3(x, 0.66 + 0.24 * sq(x / 0.8), 0.92 - 0.30 * sq(x / 0.8)), 0.058)); }
    d = min(d, ball(h - vec3(0, 0.585, 0.955), 0.105)); d = min(d, ball(h - vec3(0, 0.44, 0.96), 0.05));
    d = min(d, ball(q - vec3(0.86, -0.36, 0.06), 0.095)); d = min(d, ball(q - vec3(0.86, -0.54, 0.06), 0.06));
    for (int i = 0; i < 8; i++) { float k = float(i), x = 0.135 * k; d = min(d, ball(vec3(abs(p.x), p.yz) - vec3(x, -1.88 + 0.44 * sq(x / 0.95), 0.44 - 0.22 * sq(x / 0.95)), 0.080)); }
    d = min(d, ellipsoid(p - vec3(0, -2.10, 0.48), vec3(0.13, 0.18, 0.11)));
    r = U(r, O(d, 8.0)); }
  // garment of overlapping scales and two shell plates
  d = ellipsoid(p - vec3(0, -3.75, -0.35), vec3(2.05, 1.50, 0.90)); r = U(r, O(d, 9.0));
  { vec3 c = vec3(abs(p.x) - 1.55, p.y + 2.55, p.z + 0.25); c.xy = rot(-0.5) * c.xy; float a = atan(c.x, c.y), l = length(c.xy); float s = ellipsoid(c, vec3(0.62, 0.52, 0.52)) - 0.035 * abs(sin(a * 8.0)); r = U(r, O(max(s, -c.y - 0.12) * 0.8, 10.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 1.0) return 0.014 * scales(p.xy * 6.0) * smoothstep(-1.15, -1.75, p.y);
  if (id == 7.0) return 0.022 * noise(p * 14.0);
  if (id == 4.0) return 0.025 * strands(p, vec3(0.3 * sign(p.x), 1, 0), 14.0);
  if (id == 9.0) return 0.07 * scales(p.xy * 4.5);
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = HD(p), q = vec3(abs(h.x), h.yz);
  if (id == 1.0) {
    vec3 c = vec3(0.022, 0.185, 0.175);
    c = mix(c, vec3(0.012, 0.085, 0.14), smoothstep(0.35, 0.95, h.y + 0.25 * noise(h * 4.0)));
    c = mix(c, vec3(0.16, 0.36, 0.27), 0.5 * smoothstep(0.55, 0.15, length(h - vec3(0, -0.35, 1.0))));
    float lips = smoothstep(0.065, 0.035, abs(h.y + 0.59) - 0.050 * (1.0 - q.x * 3.4)) * step(q.x, 0.26) * step(0.65, h.z);
    c = mix(c, vec3(0.17, 0.045, 0.095), lips);
    c = mix(c, vec3(0.008, 0.07, 0.115), 0.75 * smoothstep(0.24, 0.05, length((q - vec3(0.37, 0.14, 0.90)) * vec3(0.8, 1.6, 1.0))));
    Mat m = mSkin(c); m.sss = 0.5; m.rough = lips > 0.5 ? 0.25 : 0.42; m.bump = 1.0; m.ink = 0.5;
    float spot = smoothstep(0.035, 0.018, length(q - vec3(0.50, -0.20, 0.72))) + smoothstep(0.028, 0.012, length(q - vec3(0.60, -0.15, 0.63))) + smoothstep(0.024, 0.010, length(q - vec3(0.42, -0.25, 0.79)));
    m.emi = vec3(0.35, 1.5, 0.9) * spot;
    return m; }
  if (id == 2.0) {
    vec3 c = vec3(sign(h.x) * EC.x, EC.yz), v = normalize(h - c), g = normalize(HD(S.ro) - c);
    float a = length(v - g); Mat m = mat(vec3(0.16, 0.30, 0.22), 0.12); m.bump = 0.0; m.ink = 0.3;
    float iris = smoothstep(0.54, 0.50, a);
    m.col = mix(m.col, vec3(0.02, 0.07, 0.02), iris);
    m.emi = iris * mix(vec3(1.5, 2.0, 0.22), vec3(0.14, 0.50, 0.10), smoothstep(0.20, 0.52, a)) * smoothstep(0.15, 0.21, a);
    vec3 e = h - c - g * 0.245;
    m.emi += vec3(3.0) * smoothstep(0.046, 0.030, length(e.xy - vec2(-0.055, 0.050))) + vec3(1.0) * smoothstep(0.024, 0.014, length(e.xy - vec2(0.055, -0.045)));
    return m; }
  if (id == 3.0) return mat(vec3(0.004, 0.018, 0.030), 0.4);
  if (id == 4.0) { Mat m = mFur(p, vec3(0.004, 0.020, 0.055), vec3(0.018, 0.12, 0.17)); m.sheen = 0.5; return m; }
  if (id == 5.0) { Mat m = mSkin(mix(vec3(0.02, 0.20, 0.20), vec3(0.75, 0.20, 0.17), smoothstep(0.35, 1.15, length(vec2(q.x - 0.8, q.y))))); m.sss = 1.0; m.emi = m.col * 0.10; return m; }
  if (id == 6.0) return mSkin(vec3(0.03, 0.15, 0.17));
  if (id == 7.0) { Mat m = mSkin(mix(vec3(0.55, 0.045, 0.060), vec3(1.0, 0.36, 0.17), smoothstep(1.1, 1.9, h.y + 0.25 * q.x))); m.rough = 0.55; m.emi = m.col * 0.07; return m; }
  if (id == 8.0) { Mat m = mat(vec3(0.78, 0.74, 0.70), 0.14); m.sheen = 0.6; m.col = vec3(0.62, 0.62, 0.66) + 0.12 * vec3(sin(n.x * 5.0), sin(n.y * 4.0 + 2.0), sin(n.x * 3.0 + 4.0)); m.emi = vec3(0.02, 0.05, 0.06); m.ink = 0.5; return m; }
  if (id == 9.0) { Mat m = mat(mix(vec3(0.010, 0.060, 0.105), vec3(0.020, 0.16, 0.15), noise(p * 3.0)), 0.3); m.metal = 0.5; return m; }
  Mat m = mGold(p); m.col = vec3(0.70, 0.40, 0.20); return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  if (t > 20.0) col += vec3(0.10, 0.34, 0.32) * rays(uv, vec2(-0.35, 1.35), 0.22, 0.85, 5.0) * smoothstep(-0.9, 0.5, uv.y);
  col += vec3(0.04, 0.14, 0.13) * rays(uv, vec2(-0.35, 1.35), 0.30, 0.6, 12.0) * 0.5;
  for (int i = 0; i < 16; i++) {
    float f = float(i); vec2 c = vec2((i % 2 == 0 ? -1.0 : 1.0) * (0.34 + 0.34 * hash1(f + 3.0)), -0.75 + 1.65 * hash1(f + 20.0)); float R = (0.008 + 0.028 * sq(hash1(f + 41.0))) * step(0.50, length(uv - vec2(0.0, 0.16))) + 1e-5, l = length(uv - c) / R;
    if (l < 1.3) { float ring = smoothstep(0.55, 0.95, l) * smoothstep(1.08, 0.96, l); col += vec3(0.25, 0.65, 0.65) * ring * 0.7 + vec3(1.2, 1.5, 1.5) * smoothstep(0.28, 0.14, length(uv - c - R * vec2(-0.35, 0.38)) / R); }
  }
  embers(uv, 7.0, 4.0, 0.0022, vec2(0.15, 1.0), vec3(0.4, 1.0, 0.8), 3.0, col, z);
}
