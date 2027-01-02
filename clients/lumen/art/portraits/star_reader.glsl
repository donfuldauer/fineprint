// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Star Reader: a kindly old astronomer with a silver beard and a hood full of stars, under a thin moon.
//@ focus 0.5 0.42 0.38
//@ exposure 1.0
//@ contrast 0.50
//@ vignette 0.75
//@ bloom 0.9
//@ inkCol 0.03 0.02 0.07
#define STEPS 200
#define STEPK 0.75

void scene() {
  S.ro = vec3(0.0, -0.35, 14.0); S.ta = vec3(0.0, -0.56, 0.0); S.focal = 4.0; S.far = 60.0;
  S.keyDir = normalize(vec3(-0.55, 0.45, 0.70)); S.keyCol = vec3(2.1, 1.65, 1.20); S.keySoft = 0.14;
  S.rimDir = normalize(vec3(0.75, 0.40, -0.52)); S.rimCol = vec3(0.9, 1.5, 4.2);
  S.skyCol = vec3(0.09, 0.11, 0.27); S.groundCol = vec3(0.10, 0.055, 0.08); S.ao = 0.40; S.fogCol = vec3(0.02, 0.02, 0.08); S.fog = 0.004;
  S.lp[0] = vec3(1.9, -1.9, 2.6); S.lc[0] = vec3(1.6, 0.90, 0.32); S.lr[0] = 2.0;
}
vec3 sky(vec3 rd) {
  vec3 c = mix(vec3(0.035, 0.028, 0.105), vec3(0.004, 0.006, 0.032), smoothstep(-0.15, 0.20, rd.y));
  c += nebula(rd * 2.0, vec3(0.055, 0.030, 0.22), vec3(0.26, 0.035, 0.19), vec3(0.05, 0.30, 0.42), 4.0) * 0.36;
  c += vec3(0.10, 0.07, 0.28) * exp(-length((rd.xy - vec2(0.0, 0.03)) * vec2(1.2, 1.0)) * 11.0);
  c += stars(rd * 1.0, 0.8) * 1.4;
  vec2 u = (rd.xy / -rd.z - vec2(-0.076, 0.112)) / 0.022; u = rot(-0.45) * u;
  float disc = smoothstep(1.03, 0.97, length(u)), cut = smoothstep(0.90, 0.97, length(u - vec2(0.46, 0.16)));
  c = mix(c, vec3(2.4, 2.0, 1.35), disc * cut); c += vec3(0.16, 0.13, 0.10) * exp(-length(u) * 1.3);
  return c;
}
const vec3 EC = vec3(0.36, 0.05, 0.615);
vec3 HD(vec3 p) { p.y -= 0.02; p.xz = rot(0.13) * p.xz; p.xy = rot(0.04) * p.xy; return p; }
float headD(vec3 p) {
  vec3 q = vec3(abs(p.x), p.yz);
  float d = ellipsoid(p - vec3(0, 0.22, -0.08), vec3(0.85, 0.95, 0.98));
  d = smin(d, ellipsoid(p - vec3(0, -0.40, 0.18), vec3(0.56, 0.68, 0.66)), 0.40);
  d = smin(d, ball(q - vec3(0.42, -0.24, 0.52), 0.24), 0.20);
  d = smin(d, limb(q, vec3(0.08, 0.27, 0.86), vec3(0.58, 0.28, 0.66), 0.11, 0.08), 0.12);
  d = smax(d, -ellipsoid(q - vec3(0.36, 0.05, 0.99), vec3(0.285, 0.165, 0.28)), 0.07);
  d = smin(d, limb(p, vec3(0, 0.12, 0.86), vec3(0, -0.29, 1.08), 0.065, 0.125), 0.11);
  d = smin(d, ball(q - vec3(0.12, -0.33, 0.96), 0.085), 0.07);
  return d;
}
float hoodShell(vec3 p) {
  vec3 q = p; q.y -= 0.34 * sat(1.0 - abs(p.x) * 1.4) * smoothstep(0.2, 1.4, p.y); q.z += 0.10 * sat(p.y - 0.6);
  float o = ellipsoid(q - vec3(0, 0.14, -0.22), vec3(1.34, 1.46, 1.40));
  o = smin(o, frustum(p - vec3(0, -4.6, -0.45), 2.85, 1.02, 4.1), 0.5);
  o += 0.045 * sin(6.0 * p.y + 6.0 * abs(p.x)) * sat(1.2 - abs(p.y));
  float in1 = ellipsoid(q - vec3(0, 0.06, -0.08), vec3(1.16, 1.28, 1.26));
  return smax(o, -in1, 0.06) * 0.85;
}
float hoodOpen(vec3 p) { return smin(ellipsoid(p - vec3(0, -0.30, 1.20), vec3(1.02, 1.44, 1.46)), max(abs(p.x) - (0.62 - 0.17 * (p.y + 1.2)), max(p.y + 0.4, -p.z + 0.1)), 0.35); }
float beard(vec3 h) {
  vec3 q = vec3(abs(h.x), h.yz);
  float d = ellipsoid(h - vec3(0, -1.12, 0.46), vec3(0.60, 0.72, 0.52));
  d = smin(d, limb(h, vec3(0, -1.2, 0.54), vec3(0, -2.45, 0.92), 0.52, 0.10), 0.25);
  for (int i = 0; i < 5; i++) { float k = float(i);
    d = min(d, lock_(q, vec3(0.74 - 0.13 * k, -0.08 - 0.13 * k, 0.40 + 0.11 * k), vec3(0.96 - 0.16 * k, -1.15 - 0.13 * k, 0.72 + 0.07 * k), vec3(0.60 - 0.13 * k, -1.95 - 0.23 * k, 0.70 + 0.07 * k), 0.27, k)); }
  d = min(d, lock_(h, vec3(0.0, -0.75, 0.86), vec3(0.16, -1.8, 1.24), vec3(-0.08, -2.85, 1.12), 0.34, 11.0));
  return d;
}
// 1 skin, 2 eye, 3 lid line, 4 beard and hair, 5 hood, 6 gold, 7 jewel, 8 hood lining
vec4 map(vec3 p) {
  vec4 r = O(length(p - vec3(0, -1.2, -0.4)) - 4.6, 1.0); if (r.x > 0.3) return r;
  vec3 h = HD(p), q = vec3(abs(h.x), h.yz);
  float d = headD(h);
  d = smin(d, limb(p, vec3(0, -0.5, -0.15), vec3(0, -2.0, -0.3), 0.45, 0.55), 0.16);
  r = O(d * 0.9, 1.0);
  r = U(r, O(ball(q - EC, 0.252), 2.0));
  // heavy kind lids
  r = SU(r, O(tube(q, vec3(0.10, 0.04, 0.86), vec3(0.36, 0.295, 0.98), vec3(0.64, 0.05, 0.75), 0.050, 0.040), 1.0), 0.04);
  r = SU(r, O(tube(q, vec3(0.13, 0.00, 0.85), vec3(0.36, -0.125, 0.955), vec3(0.60, 0.02, 0.76), 0.040, 0.036), 1.0), 0.04);
  r = U(r, O(tube(q, vec3(0.14, 0.035, 0.89), vec3(0.36, 0.235, 1.015), vec3(0.62, 0.04, 0.78), 0.017, 0.014), 3.0));
  // bushy brows, moustache, beard, hair at the temples
  d = lock_(q, vec3(0.08, 0.28, 1.00), vec3(0.38, 0.52, 1.05), vec3(0.84, 0.17, 0.66), 0.135, 3.0);
  d = min(d, lock_(q, vec3(0.02, -0.44, 1.07), vec3(0.34, -0.42, 1.16), vec3(0.78, -0.98, 0.84), 0.175, 5.0));
  d = min(d, lock_(q, vec3(0.04, -0.49, 1.02), vec3(0.30, -0.62, 1.10), vec3(0.50, -1.30, 0.94), 0.145, 8.0));
  d = min(d, beard(h));
  d = min(d, lock_(q, vec3(0.55, 0.88, 0.42), vec3(0.98, 0.40, 0.42), vec3(0.92, -0.75, 0.40), 0.21, 2.0));
  d = min(d, lock_(q, vec3(0.06, 0.96, 0.56), vec3(0.62, 0.90, 0.64), vec3(0.88, 0.14, 0.52), 0.17, 4.0));
  d = min(d, ellipsoid(h - vec3(0, 0.28, -0.28), vec3(0.94, 0.96, 0.92)) + 0.02);
  r = U(r, O(d, 4.0));
  d = ellipsoid(h - vec3(0, -0.70, 0.86), vec3(0.17, 0.055, 0.10)); r = U(r, O(d, 9.0));
  // circlet and jewel
  { vec2 e = vec2(h.x / 0.86, (h.z + 0.10) / 1.06); float y = h.y - 0.70 + 0.10 * sat(h.z); d = length(vec2((length(e) - 1.0) * 0.90, y)) - 0.044;
    d = min(d, torus((h - vec3(0, 0.62, 0.995)).xzy, 0.105, 0.030)); r = U(r, O(d * 0.9, 6.0)); r = U(r, O(gem(h - vec3(0, 0.62, 1.00), vec3(0.085, 0.10, 0.075), 3.0), 7.0)); }
  // hood, its golden hem, a clasp
  { float sh = hoodShell(p), op = hoodOpen(p); r = U(r, O(max(sh, -op * 0.85), dot(p - vec3(0, 0.1, -0.25), p - vec3(0, 0.1, -0.25)) < 1.48 ? 8.0 : 5.0));
    float e = length(vec2(sh, op * 0.85)) - 0.052; r = U(r, O(e * 0.8, 6.0)); }
  // under robe and a star medallion on a chain
  r = U(r, O(ellipsoid(p - vec3(0, -2.9, -0.55), vec3(1.5, 1.9, 0.95)), 8.0));
  { vec3 m = vec3(abs(p.x), p.yz); d = tube(m, vec3(1.25, -2.25, 0.55), vec3(0.75, -3.05, 0.80), vec3(0.0, -3.05, 0.72), 0.055, 0.055); d = min(d, torus((p - vec3(0, -3.20, 0.76)).xzy, 0.20, 0.05)); r = U(r, O(d, 6.0)); r = U(r, O(gem(p - vec3(0, -3.20, 0.74), vec3(0.17, 0.17, 0.12), 5.0), 7.0)); }
  d = ellipsoid(p - vec3(0, -3.55, -0.65), vec3(2.6, 1.75, 1.10)); r = SU(r, O(d, 5.0), 0.35);
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  vec3 h = HD(p);
  if (id == 4.0) return 0.055 * strands(h + vec3(0.06 * sin(h.y * 5.0), 0, 0), vec3(0.35 * sign(h.x), -1.0, 0.1), 13.0);
  if (id == 1.0) { float w = smoothstep(0.45, 0.62, h.y) * smoothstep(0.85, 0.68, h.y) * step(abs(h.x), 0.5); return -0.014 * w * pow(abs(sin(h.y * 30.0)), 0.3) + 0.004 * fbm(p * 18.0, 3); }
  if (id == 5.0) return 0.05 * fbm(p * vec3(3.0, 1.2, 3.0), 4) + 0.008 * fbm(p * 24.0, 3);
  return 0.0;
}
float spark(vec2 u, vec2 c, float s) { u = (u - c) / s; u = abs(u); return max(smoothstep(1.0, 0.75, pow(sqrt(u.x) + sqrt(u.y), 2.0)), smoothstep(0.24, 0.14, length(u))); }
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = HD(p), q = vec3(abs(h.x), h.yz);
  if (id == 1.0) {
    vec3 c = vec3(0.50, 0.275, 0.185);
    c = mix(c, vec3(0.55, 0.15, 0.11), 0.6 * smoothstep(0.36, 0.05, length(q - vec3(0.46, -0.24, 0.74))));
    c = mix(c, vec3(0.55, 0.16, 0.12), 0.55 * smoothstep(0.26, 0.05, length(h - vec3(0, -0.31, 1.12))));
    float crow = smoothstep(0.012, 0.004, abs(q.y - 0.05 - (q.x - 0.62) * 0.5)) + smoothstep(0.012, 0.004, abs(q.y - 0.0 + (q.x - 0.62) * 0.35));
    c *= 1.0 - 0.35 * sat(crow) * step(0.63, q.x) * step(q.x, 0.78);
    Mat m = mSkin(c); m.sss = 0.6; m.rough = 0.5; m.bump = 1.0; m.ink = 0.5; return m; }
  if (id == 2.0) {
    vec3 c = vec3(sign(h.x) * EC.x, EC.yz), v = normalize(h - c), g = normalize(HD(S.ro) - c);
    float a = length(v - g); Mat m = mat(vec3(0.62, 0.58, 0.56), 0.10); m.bump = 0.0; m.ink = 0.3;
    float iris = smoothstep(0.52, 0.48, a);
    m.col = mix(m.col, mix(vec3(0.012, 0.008, 0.010), vec3(0.06, 0.20, 0.34), smoothstep(0.20, 0.30, a)), iris); m.col *= 1.0 - 0.6 * iris * smoothstep(0.38, 0.52, a);
    vec3 e = h - c - g * 0.252;
    m.emi = vec3(0.02, 0.09, 0.14) * iris * smoothstep(0.22, 0.34, a) * sat(-e.y * 12.0) + vec3(3.2) * smoothstep(0.042, 0.028, length(e.xy - vec2(-0.048, 0.038))) + vec3(0.9) * smoothstep(0.022, 0.012, length(e.xy - vec2(0.046, -0.038)));
    return m; }
  if (id == 3.0) return mat(vec3(0.045, 0.018, 0.018), 0.6);
  if (id == 9.0) return mSkin(vec3(0.34, 0.10, 0.09));
  if (id == 4.0) { Mat m = mFur(p, vec3(0.36, 0.39, 0.50), vec3(0.74, 0.75, 0.84)); m.sheen = 0.5; m.rough = 0.45; m.bump = 1.0; m.ink = 0.7; return m; }
  if (id == 5.0 || id == 8.0) {
    Mat m = mCloth(p, id == 8.0 ? vec3(0.012, 0.010, 0.040) : vec3(0.014, 0.032, 0.17)); m.sheen = 0.7; m.bump = 1.0;
    if (id == 5.0) { vec2 u = p.xy; float s = spark(u, vec2(-0.62, 1.30), 0.17) + spark(u, vec2(0.92, 0.92), 0.14) + spark(u, vec2(0.40, 1.52), 0.09) + spark(u, vec2(-1.22, 0.15), 0.12) + spark(u, vec2(1.28, -0.45), 0.17) + spark(u, vec2(-1.30, -1.45), 0.19) + spark(u, vec2(1.62, -1.85), 0.13) + spark(u, vec2(-1.95, -2.35), 0.14) + spark(u, vec2(1.15, -2.55), 0.16) + spark(u, vec2(-0.08, 1.74), 0.08);
      vec3 v = voronoi(p * 3.4); s += smoothstep(0.13, 0.07, v.x) * step(0.62, v.z);
      m.emi = vec3(2.6, 1.9, 0.75) * sat(s); }
    return m; }
  if (id == 6.0) { Mat m = mGold(p); m.emi = vec3(0.06, 0.035, 0.008); return m; }
  return mNeon(vec3(0.25, 0.75, 1.0), 1.7);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, HD(vec3(0)) + vec3(0.08, 0.62, 1.15), 0.20, vec3(0.05, 0.18, 0.28));
  embers(uv, 9.0, 3.5, 0.0024, vec2(0.25, 1.0), vec3(1.4, 1.05, 0.5), 3.0, col, z);
}
