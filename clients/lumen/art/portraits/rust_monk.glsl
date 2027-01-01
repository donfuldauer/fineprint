// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Rust Monk: a serene robot in a saffron hood, meditating before the pale sun of a misty dawn.
//@ focus 0.5 0.41 0.36
//@ exposure 1.0
//@ contrast 0.5
//@ bloom 0.7
//@ vignette 0.7
//@ ink 0.8
//@ brush 0.8
//@ inkCol 0.10 0.035 0.025
#define STEPS 180
#define STEPK 0.8

const vec3 HC = vec3(0.0, 0.02, 0.0);
const float HS = 1.17;

void scene() {
  S.ro = vec3(0.0, -0.55, 12.0); S.ta = vec3(0.0, -0.55, 0.0); S.focal = 3.25; S.far = 40.0;
  S.keyDir = normalize(vec3(-0.60, 0.35, 0.70)); S.keyCol = vec3(1.9, 1.35, 1.05); S.keySoft = 0.12;
  S.rimDir = normalize(vec3(0.55, 0.50, -0.65)); S.rimCol = vec3(3.2, 2.1, 1.1);
  S.skyCol = vec3(0.10, 0.15, 0.24); S.groundCol = vec3(0.12, 0.055, 0.030); S.ao = 0.28; S.fog = 0.0;
  S.lp[0] = vec3(0.0, 0.75, 1.9); S.lc[0] = vec3(0.04, 0.30, 0.32); S.lr[0] = 0.6;
  S.lp[1] = vec3(2.8, -0.6, 1.0); S.lc[1] = vec3(0.4, 0.9, 1.2); S.lr[1] = 0.9;
}

// Painted dawn in screen coordinates: sun disc as a halo, ridges and pagodas in the mist.
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / max(-rd.z, 0.2) * 3.25;
  vec3 c = mix(vec3(0.36, 0.19, 0.14), vec3(0.055, 0.115, 0.185), smoothstep(-0.35, 0.45, u.y));
  c = mix(c, vec3(0.012, 0.030, 0.075), smoothstep(0.40, 1.0, u.y));
  float l = length(u - vec2(0.0, 0.25)), R = 0.55;
  c += vec3(0.30, 0.17, 0.08) * exp(-max(l - R, 0.0) * 7.0);
  float m = fbm2(u * 5.0 + 11.0, 5);
  c = mix(c, vec3(0.80, 0.58, 0.36) * (0.86 + 0.28 * m), smoothstep(R + 0.006, R - 0.006, l));
  c += vec3(0.25, 0.20, 0.12) * smoothstep(0.012, 0.0, abs(l - R - 0.045)) ;
  // long cloud bands across the sun
  float band = smoothstep(0.52, 0.75, fbm2(u * vec2(2.2, 13.0) + 3.0, 5));
  c = mix(c, vec3(0.30, 0.17, 0.17), band * 0.45 * smoothstep(0.75, 0.2, u.y));
  for (int i = 0; i < 3; i++) {
    float f = float(i), H = -0.12 - 0.20 * f + 0.28 * ridged2(vec2(u.x * (2.2 - 0.3 * f) + 7.0 * f, 2.0), 4) + 0.30 * sq(u.x) - 0.12;
    vec3 rc = mix(vec3(0.17, 0.14, 0.17), vec3(0.030, 0.035, 0.065), f / 2.0);
    float d = u.y - H;
    // a pagoda on the middle ridge
    if (i == 1) for (int j = 0; j < 4; j++) { float k = float(j); vec2 q = u - vec2(-0.55, -0.02 + 0.072 * k); float w = 0.115 - 0.020 * k; d = min(d, max(abs(q.y - 0.012 * sq(q.x / w)) - 0.011, abs(q.x) - w)); d = min(d, box2(q + vec2(0, 0.038), vec2(w * 0.55, 0.036))); }
    c = mix(c, rc, smoothstep(0.006, -0.006, d));
    c = mix(c, vec3(0.34, 0.24, 0.22), 0.55 * smoothstep(0.22, 0.0, u.y - H + 0.20) * step(d, 0.0));
  }
  return c;
}

vec3 headSpace(vec3 p) { vec3 q = p - HC; q.yz = rot(-0.04) * q.yz; return q / HS; }

float plate(vec3 h) {
  vec3 a = vec3(abs(h.x), h.yz);
  float d = ellipsoid(h - vec3(0, 0.08, -0.08), vec3(0.76, 0.98, 0.92));
  d = smin(d, ellipsoid(h - vec3(0, -0.40, 0.14), vec3(0.50, 0.62, 0.62)), 0.32);
  // brow ridge, soft nose, closed lids, small mouth
  d = smin(d, limb(a, vec3(0.08, 0.20, 0.80), vec3(0.55, 0.20, 0.62), 0.065, 0.045), 0.09);
  d = smin(d, limb(h, vec3(0, 0.15, 0.80), vec3(0, -0.24, 0.93), 0.035, 0.070), 0.09);
  d = smin(d, ellipsoid(a - vec3(0.32, -0.01, 0.74), vec3(0.22, 0.14, 0.12)), 0.08);
  d = smin(d, limb(a, vec3(0.0, -0.525, 0.80), vec3(0.17, -0.505, 0.735), 0.045, 0.016), 0.05);
  d = smin(d, limb(a, vec3(0.0, -0.610, 0.785), vec3(0.11, -0.590, 0.740), 0.046, 0.016), 0.05);
  return d;
}

float nut(vec3 q, float r) {
  float d = extrude(hexPrism(q.xy, r), q.z, r * 0.42);
  return max(d - 0.018, r * 0.45 - length(q.xy));
}

// Where bead i of n hangs: the ends disappear under the cowl.
vec3 bead(float k) {
  float s = max(1.0 - k * k, 0.0);
  return vec3(0.90 * k, -1.98 - 1.10 * pow(s, 0.8), 0.38 + 0.72 * sqrt(s));
}

// 0 hood, 1 copper, 2 dark metal, 3 eye glow, 4 gold, 5 nut, 6 robe, 7 inner robe, 8 cord, 9 lining, 10 hem
vec4 map(vec3 p) {
  vec4 r = O(1e3, 0.0); float d;
  vec3 h = headSpace(p), a = vec3(abs(h.x), h.yz);
  float bd = box(h - vec3(0, -0.2, -0.6), vec3(1.7, 2.0, 2.0), 0.3);
  if (bd > 0.2) r = O(bd * HS, 0.0);
  else {
    // the hood: draped, with folds that gather toward the chest
    vec3 w = warp(h, 1.5, 0.035);
    float cloth = hood(w);
    cloth += 0.045 * sin(h.x * 7.0 + 2.5 * sin(h.y * 2.0)) * smoothstep(0.2, -1.2, h.y) + 0.020 * sin(atan(h.x, h.y - 0.2) * 16.0) * smoothstep(0.9, 1.3, length(h.xy - vec2(0, 0.1)));
    cloth = smax(cloth, -(h.y + 1.48 - 0.30 * sq(h.x)), 0.12);
    // it falls in two wide bands to the shoulders
    cloth = smin(cloth, limb(vec3(a.x, w.y, w.z * 1.25), vec3(0.82, -0.75, -0.45), vec3(1.20, -2.35, -0.20), 0.30, 0.44), 0.30) * 0.8;
    r = O(cloth * HS, 0.0);
    // hem around the opening
    r = U(r, O(max(cloth - 0.035, abs(ellipsoid(w - vec3(0, -0.10, 1.25), vec3(0.80, 1.12, 1.15)) - 0.14) - 0.085) * HS * 0.7, 10.0));
    r = U(r, O(plate(h) * HS, 1.0));
    // the light on the forehead in its setting
    vec3 f = h - vec3(0, 0.55, 0.755); f.yz = rot(-0.45) * f.yz;
    r = U(r, O(torus(f.xzy, 0.115, 0.032) * HS, 4.0));
    r = U(r, O(ellipsoid(f, vec3(0.095, 0.095, 0.075)) * HS, 3.0));
    // ear discs and neck
    r = U(r, O(cyl((a - vec3(0.74, -0.06, 0.0)).yxz, 0.24, 0.09, 0.04) * HS, 2.0));
    r = U(r, O(cyl(h - vec3(0, -1.25, -0.18), 0.27, 0.45, 0.03) * HS, 2.0));
    for (int i = 0; i < 3; i++) r = U(r, O(torus(h - vec3(0, -1.08 - 0.17 * float(i), -0.18), 0.29, 0.055) * HS, 1.0));
  }
  // shoulders in saffron, wrapped over one side
  vec3 b = vec3(abs(p.x), p.y, p.z);
  { vec3 c = p - vec3(0, -2.08, -0.30); c.yz = rot(-0.30) * c.yz; r = U(r, O(torus(c + vec3(0, 0.05 * sin(atan(c.z, c.x) * 5.0), 0), 0.66, 0.24) * 0.85, 10.0)); }
  d = ellipsoid(p - vec3(0, -3.95, -0.40), vec3(1.75, 2.10, 1.05));
  d = smin(d, limb(b, vec3(0.6, -2.35, -0.4), vec3(1.85, -3.05, -0.45), 0.52, 0.68), 0.35);
  d = smin(d, limb(b, vec3(1.85, -3.05, -0.45), vec3(2.15, -4.5, -0.4), 0.68, 0.55), 0.2);
  r = U(r, O(d, 6.0));
  r = U(r, O(tube(p, vec3(1.35, -2.35, 0.0), vec3(0.30, -3.0, 1.05), vec3(-1.35, -4.3, 0.55), 0.30, 0.42), 0.0));
  // prayer beads of hex nuts: a loop over the chest
  float nd = box(p - vec3(0, -2.35, 0.65), vec3(1.45, 1.25, 0.75), 0.2);
  if (nd > 0.15) r = U(r, O(nd, 5.0));
  else {
    for (int i = 0; i < 12; i++) r = U(r, O(limb(p, bead(float(i) / 6.0 - 1.0), bead(float(i + 1) / 6.0 - 1.0), 0.045, 0.045), 8.0));
    for (int i = 0; i < 11; i++) {
      float k = float(i - 5) / 5.4; vec3 q = p - bead(k);
      q.xz = rot(-0.50 * k) * q.xz; q.xy = rot(float(i) * 0.9) * q.xy;
      r = U(r, O(nut(q, 0.165), 5.0));
    }
  }
  { vec3 q = p - vec3(0, -3.35, 1.10); r = U(r, O(nut(q, 0.27), 4.0)); r = U(r, O(ball(q, 0.11), 3.0));
    r = U(r, O(frustum(-(q - vec3(0, -0.28, 0)), 0.07, 0.20, 0.65), 8.0)); }
  return r;
}

float detail(vec3 p, float id, vec3 n) {
  if (id == 0.0) return 0.0025 * sin(p.x * 55.0) * sin(p.y * 55.0) + 0.030 * fbm(p * 3.0, 4);
  if (id == 6.0) return 0.035 * sin((p.y + 0.6 * abs(p.x)) * 12.0 + 3.0 * noise(p * 2.0)) + 0.008 * fbm(p * 20.0, 3);
  if (id == 1.0) {
    vec3 h = headSpace(p);
    float seam = min(abs(abs(h.x) - 0.47 - 0.10 * h.y), abs(h.y - 0.37 + 0.18 * sq(h.x)));
    seam = min(seam, h.y < -0.72 ? abs(h.x) : 1.0);
    return 0.004 * fbm(p * 11.0, 3) - 0.018 * smoothstep(0.018, 0.004, seam);
  }
  if (id == 5.0 || id == 2.0) return 0.006 * fbm(p * 25.0, 3);
  return 0.0;
}

Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = headSpace(p), a = vec3(abs(h.x), h.yz);
  if (id == 0.0) { Mat m = mCloth(p, vec3(0.72, 0.17, 0.004)); m.col *= 0.8 + 0.4 * fbm(p * 2.5, 4); m.rough = 0.8; m.sheen = 0.5; m.sss = 0.3; return m; }
  if (id == 10.0) { Mat m = mCloth(p, vec3(0.38, 0.035, 0.008)); m.sheen = 0.6; return m; }
  if (id == 6.0) { Mat m = mCloth(p, vec3(0.40, 0.065, 0.008)); m.col *= 0.8 + 0.4 * fbm(p * 2.5 + 4.0, 4); m.sheen = 0.5; return m; }
  if (id == 1.0) {
    Mat m = mat(vec3(0.80, 0.33, 0.17), 0.34); m.metal = 0.80;
    m.col *= 0.82 + 0.36 * fbm(p * 3.0, 4);
    // verdigris and rust in the low places
    float v = smoothstep(0.59, 0.73, fbm(p * 2.6 + 9.0, 5) + 0.16 * smoothstep(-0.2, -0.9, h.y) + 0.14 * smoothstep(0.35, 0.8, a.x));
    m.col = mix(m.col, vec3(0.06, 0.28, 0.23), v); m.metal = mix(m.metal, 0.15, v); m.rough = mix(m.rough, 0.7, v);
    float seam = min(abs(a.x - 0.47 - 0.10 * h.y), abs(h.y - 0.37 + 0.18 * sq(h.x)));
    m.col *= 1.0 - 0.6 * smoothstep(0.018, 0.006, seam);
    // closed eyes: two glowing crescents, and a quiet smile
    float x = a.x - 0.325, arc = abs(h.y - (-0.065 + 3.6 * x * x)) - 0.020 * (1.0 - sq(x / 0.22));
    float eye = smoothstep(0.012, -0.006, arc) * step(abs(x), 0.19) * step(0.4, h.z);
    m.col = mix(m.col, vec3(0.03, 0.012, 0.010), smoothstep(0.035, 0.008, arc) * step(abs(x), 0.22) * step(0.4, h.z));
    m.emi = vec3(0.12, 2.2, 2.0) * eye;
    float mouth = abs(h.y + 0.565 - 0.9 * sq(h.x));
    m.col = mix(m.col, vec3(0.05, 0.015, 0.012), smoothstep(0.018, 0.005, mouth) * step(a.x, 0.17) * step(0.5, h.z));
    m.wear = 0.6; return m;
  }
  if (id == 2.0) return mSteel(p, vec3(0.28, 0.17, 0.13));
  if (id == 3.0) return mNeon(vec3(0.12, 0.90, 0.80), 2.2);
  if (id == 4.0) { Mat m = mGold(p); m.rough = 0.32; return m; }
  if (id == 5.0) { Mat m = mSteel(p, vec3(0.62, 0.48, 0.30)); m.col = mix(m.col, vec3(0.22, 0.07, 0.02), smoothstep(0.5, 0.68, fbm(p * 6.0, 4))); m.wear = 0.8; return m; }
  if (id == 8.0) return mCloth(p, vec3(0.45, 0.025, 0.012));
  return mCloth(p, vec3(0.10, 0.02, 0.01));
}

void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 f = vec3(0, 0.55, 0.83); f.yz = rot(0.04) * f.yz; f = f * HS + HC;
  col += halo(ro, rd, t + 0.3, f, 0.30, vec3(0.03, 0.45, 0.40));
  // mist rising low in the picture
  float m = smoothstep(-0.25, -0.9, uv.y) * smoothstep(0.35, 0.75, fbm2(uv * vec2(2.5, 5.0) + 2.0, 5));
  if (t > 20.0) col = mix(col, vec3(0.34, 0.25, 0.23), m * 0.6);
  embers(uv, 8.0, 3.0, 0.0030, vec2(0.25, 1.0), vec3(1.3, 0.75, 0.25), 13.0, col, z);
}
