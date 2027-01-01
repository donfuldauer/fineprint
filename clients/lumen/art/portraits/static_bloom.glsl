// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Static Bloom: a young street musician with a cloud of pink curls, glowing headphones and mirrored shades.
//@ focus 0.5 0.41 0.38
//@ exposure 0.95
//@ bloom 0.55
//@ contrast 0.45
//@ saturation 1.15
//@ vignette 0.65
//@ ink 0.6
//@ brush 0.7
#define STEPS 190
#define STEPK 0.75

const vec3 HC = vec3(0.0, -0.08, 0.0);
const float HS = 1.02;

void scene() {
  S.ro = vec3(0.0, -0.55, 12.0); S.ta = vec3(0.0, -0.55, 0.0); S.focal = 3.25; S.far = 40.0;
  S.keyDir = normalize(vec3(-0.45, 0.40, 0.75)); S.keyCol = vec3(2.1, 1.65, 1.5); S.keySoft = 0.16;
  S.rimDir = normalize(vec3(0.85, 0.30, -0.35)); S.rimCol = vec3(0.15, 1.7, 1.7);
  S.skyCol = vec3(0.18, 0.12, 0.30); S.groundCol = vec3(0.16, 0.05, 0.08); S.ao = 0.28; S.fog = 0.0;
  S.lp[0] = vec3(-2.6, 0.2, -0.2); S.lc[0] = vec3(2.2, 0.12, 1.2); S.lr[0] = 1.1;
  S.lp[1] = vec3(0.4, -1.8, 2.6); S.lc[1] = vec3(0.35, 0.30, 0.50); S.lr[1] = 1.2;
}

// Soft neon shapes, far out of focus.
vec3 neon(float d, vec3 c, float w) { return c * (0.75 * smoothstep(w, w * 0.2, abs(d)) + 0.18 * exp(-abs(d) / (w * 2.5))); }
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / max(-rd.z, 0.2) * 3.25;
  vec3 c = mix(vec3(0.050, 0.012, 0.075), vec3(0.006, 0.010, 0.035), smoothstep(-0.2, 0.9, u.y));
  c *= 0.7 + 0.6 * fbm2(u * vec2(5.0, 2.0) + 7.0, 4);
  vec3 M = vec3(0.90, 0.04, 0.45), T = vec3(0.02, 0.62, 0.65);
  c += neon(length(u - vec2(-0.46, 0.58)) - 0.19, M, 0.030);
  c += neon(length(u - vec2(-0.46, 0.58)) - 0.09, T, 0.020);
  vec2 q = rot(-0.25) * (u - vec2(0.48, 0.48));
  c += neon(box2(q, vec2(0.10, 0.25)) - 0.03, T, 0.028);
  for (int i = 0; i < 3; i++) c += neon(box2(q - vec2(0.0, 0.13 - 0.13 * float(i)), vec2(0.06 - 0.012 * float(i), 0.0)), M, 0.018);
  c += neon(box2(u - vec2(0.58, -0.08), vec2(0.0, 0.17)), M, 0.026);
  c += neon(box2(u - vec2(-0.60, 0.02), vec2(0.0, 0.22)), T, 0.026);
  c += neon(seg2(u, vec2(-0.20, 0.86), vec2(0.18, 0.80)), T, 0.020) * 0.7;
  for (int i = 0; i < 14; i++) {
    float f = float(i); vec2 p = vec2(-0.7 + 1.4 * hash1(f + 5.0), -0.5 + 1.4 * hash1(f + 21.0));
    float R = 0.022 + 0.038 * hash1(f + 33.0), l = length(u - p);
    c += (i % 2 == 0 ? M : T) * 0.17 * smoothstep(R, R * 0.8, l) * (0.6 + 0.4 * smoothstep(R * 0.4, R, l));
  }
  return c * 0.75;
}

vec3 headSpace(vec3 p) { vec3 q = p - HC; q.xz = rot(0.10) * q.xz; q.xy = rot(-0.07) * q.xy; return q / HS; }

float headShape(vec3 h) {
  vec3 a = vec3(abs(h.x), h.yz);
  float d = ellipsoid(h - vec3(0, 0.12, -0.06), vec3(0.80, 0.94, 0.90));
  d = smin(d, ellipsoid(h - vec3(0, -0.36, 0.13), vec3(0.58, 0.64, 0.68)), 0.30);
  d = smin(d, ball(a - vec3(0.37, -0.24, 0.47), 0.25), 0.22);
  d = smin(d, ball(h - vec3(0, -0.81, 0.55), 0.14), 0.18);
  d = smax(d, -ellipsoid(a - vec3(0.32, 0.01, 0.90), vec3(0.24, 0.15, 0.17)), 0.10);
  d = smin(d, limb(h, vec3(0, 0.05, 0.75), vec3(0, -0.23, 0.91), 0.055, 0.090), 0.11);
  d = smin(d, ball(a - vec3(0.095, -0.28, 0.83), 0.075), 0.07);
  d = smin(d, limb(a, vec3(0.0, -0.470, 0.815), vec3(0.25, -0.435, 0.700), 0.046, 0.016), 0.045);
  return smin(d, limb(a, vec3(0.0, -0.612, 0.790), vec3(0.18, -0.545, 0.720), 0.052, 0.020), 0.06);
}

float hair(vec3 h) {
  vec3 a = vec3(abs(h.x), h.yz);
  float bd = ellipsoid(h - vec3(0, 0.55, -0.30), vec3(1.85, 1.60, 1.40));
  if (bd > 0.25) return bd;
  float d = ellipsoid(h - vec3(0.03, 0.98, -0.25), vec3(1.15, 0.88, 0.95));
  d = smin(d, ball(a - vec3(0.86, 0.72, -0.28), 0.66), 0.25);
  d = smin(d, ball(a - vec3(1.06, 0.12, -0.42), 0.58), 0.22);
  d = smin(d, ball(a - vec3(0.86, -0.38, -0.55), 0.44), 0.2);
  d = smin(d, ball(h - vec3(0.0, 0.35, -0.75), 1.0), 0.25);
  // clear the face, leave a few curls over the forehead
  d = smax(d, -ellipsoid(h - vec3(0.05, -0.30, 0.80), vec3(0.86, 1.06, 0.95)), 0.08);
  d = min(d, ball(h - vec3(-0.40, 0.90, 0.66), 0.22));
  d = min(d, ball(h - vec3(-0.08, 0.98, 0.70), 0.18));
  d = min(d, ball(h - vec3(-0.66, 0.70, 0.55), 0.17));
  // curls
  vec3 v = voronoi(h * 3.5);
  d -= 0.20 * sqrt(max(0.0, 1.0 - sq(v.x * 1.1)));
  return (d + 0.07) * 0.55;
}

// 0 jacket, 1 trim, 2 metal, 3 skin, 4 lens, 5 frame, 6 hair, 7 cup, 8 glow, 9 strap, 10 pad, 11 shirt
vec4 map(vec3 p) {
  vec4 r = O(1e3, 0.0); float d;
  vec3 h = headSpace(p), a = vec3(abs(h.x), h.yz);
  float bd = ball(h - vec3(0, 0.35, -0.15), 2.25);
  if (bd > 0.2) r = O(bd * HS, 3.0);
  else {
    r = O(headShape(h) * HS * 0.85, 3.0);
    r = U(r, O(limb(h, vec3(0, -0.4, -0.1), vec3(0, -1.5, -0.20), 0.37, 0.46) * HS, 3.0));
    r = U(r, O(hair(h) * HS, 6.0));
    // round shades
    vec3 g = a - vec3(0.345, 0.020, 0.975); g.xz = rot(-0.16) * g.xz;
    float l = length(g.xy);
    r = U(r, O(max(l - 0.275, abs(g.z + 0.10 * l * l) - 0.022) * HS * 0.8, 4.0));
    r = U(r, O(length(vec2(l - 0.285, g.z + 0.008)) * HS - 0.030 * HS, 5.0));
    r = U(r, O(tube(h, vec3(-0.10, 0.07, 1.00), vec3(0, 0.16, 1.06), vec3(0.10, 0.07, 1.00), 0.026, 0.026) * HS, 5.0));
    r = U(r, O(limb(a, vec3(0.62, 0.06, 0.93), vec3(0.93, 0.08, 0.20), 0.026, 0.026) * HS, 5.0));
    // headphones
    vec3 e = a - vec3(1.08, -0.14, 0.14); e.xz = rot(0.80) * e.xz;
    r = U(r, O(cyl(e.yxz, 0.53, 0.18, 0.11) * HS, 7.0));
    r = U(r, O(cyl((e + vec3(0.21, 0, 0)).yxz, 0.44, 0.12, 0.10) * HS, 10.0));
    r = U(r, O(torus((e - vec3(0.18, 0, 0)).yxz, 0.35, 0.075) * HS, 8.0));
    r = U(r, O(cyl((e - vec3(0.19, 0, 0)).yxz, 0.20, 0.05, 0.04) * HS, 2.0));
    // band over the curls
    vec2 b = (h.xy - vec2(0, 0.10)) / vec2(1.0, 1.06);
    float band = max(abs(length(b) - 1.68) - 0.075, max(abs(h.z - 0.16) - 0.17, -b.y + 0.05));
    r = U(r, O((band - 0.025) * HS * 0.8, 7.0));
    float edge = length(vec2(length(b) - 1.70, h.z - 0.35)) - 0.036;
    r = U(r, O(max(edge, -b.y + 0.45) * HS * 0.8, 8.0));
    r = U(r, O(limb(a, vec3(1.66, 0.22, 0.14), vec3(1.18, -0.08, 0.14), 0.085, 0.11) * HS, 2.0));
  }
  // jacket, shirt, collar and guitar strap
  p.y -= 0.44;
  vec3 b = vec3(abs(p.x), p.y, p.z);
  d = ellipsoid(p - vec3(0, -3.55, -0.30), vec3(1.55, 1.85, 0.95));
  d = smin(d, limb(b, vec3(0.6, -2.35, -0.3), vec3(1.65, -2.95, -0.35), 0.42, 0.55), 0.35);
  d = smin(d, limb(b, vec3(1.65, -2.95, -0.35), vec3(1.95, -4.4, -0.3), 0.55, 0.45), 0.2);
  float vee = max(b.x - 0.08 - 0.30 * (p.y + 3.4), 0.2 - p.z);
  r = U(r, O(max(d, -vee) * 0.9, 0.0));
  r = U(r, O(d + 0.07, 11.0));
  r = U(r, O(tube(b, vec3(0.30, -1.72, 0.0), vec3(0.98, -1.95, 0.55), vec3(0.14, -3.25, 0.75), 0.17, 0.08), 0.0));
  r = U(r, O(tube(b, vec3(0.34, -1.64, 0.08), vec3(1.10, -1.93, 0.66), vec3(0.18, -3.22, 0.85), 0.040, 0.028), 8.0));
  vec3 s = p - vec3(0, -3.05, 0.0); s.xy = rot(0.80) * s.xy;
  d = max(abs(ellipsoid(p - vec3(0, -3.55, -0.30), vec3(1.55, 1.85, 0.95)) - 0.055) - 0.045, abs(s.y) - 0.20);
  r = U(r, O(max(d, 0.1 - p.z), 9.0));
  for (int i = 0; i < 5; i++) { float k = float(i) * 0.38 - 0.76; vec2 xy = rot(-0.80) * vec2(k, 0.0) + vec2(0, -3.05); float zz = -0.30 + 0.95 * sqrt(max(0.0, 1.0 - sq(xy.x / 1.55) - sq((xy.y + 3.55) / 1.85))); r = U(r, O(ball(p - vec3(xy, zz + 0.09), 0.065), 2.0)); }
  return r;
}

float detail(vec3 p, float id, vec3 n) {
  if (id == 6.0) { vec3 v = voronoi(p * 10.0); return 0.045 * sqrt(max(0.0, 1.0 - sq(v.x * 1.1))) + 0.008 * noise(p * 34.0); }
  if (id == 0.0) return 0.012 * fbm(p * 16.0, 3);
  if (id == 9.0) return 0.008 * sin(p.x * 60.0) * sin(p.y * 60.0);
  return 0.0;
}

Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = headSpace(p), a = vec3(abs(h.x), h.yz);
  if (id == 0.0) { Mat m = mCloth(p, vec3(0.020, 0.055, 0.115)); m.rough = 0.5; m.sheen = 0.9; return m; }
  if (id == 2.0) return mSteel(p, vec3(0.55, 0.55, 0.65));
  if (id == 3.0) {
    Mat m = mSkin(vec3(0.115, 0.047, 0.026)); m.ink = 0.2; m.rough = 0.42;
    float lip = smoothstep(1.15, 0.90, length((h.xy - vec2(0, -0.525 + 0.5 * sq(h.x))) / vec2(0.27, 0.125))) * step(0.5, h.z);
    m.col = mix(m.col, vec3(0.20, 0.030, 0.055), lip * 0.9);
    // a wide, open smile
    float top = -0.510 + 0.85 * sq(h.x), bot = -0.575 + 2.1 * sq(h.x);
    float inside = smoothstep(-0.008, 0.008, top - h.y) * smoothstep(-0.008, 0.008, h.y - bot) * step(a.x, 0.22) * step(0.5, h.z);
    m.col = mix(m.col, vec3(0.70, 0.62, 0.55), inside);
    m.col = mix(m.col, vec3(0.055, 0.008, 0.012), smoothstep(0.016, 0.004, min(abs(h.y - top), abs(h.y - bot))) * step(a.x, 0.23) * step(0.5, h.z));
    m.emi = vec3(0.06, 0.05, 0.045) * inside;
    float brow = abs(h.y - 0.375 - 0.10 * a.x + 0.35 * sq(a.x - 0.36)) - 0.036 * (1.0 - sat((a.x - 0.36) * 2.2));
    m.col = mix(m.col, vec3(0.012, 0.005, 0.005), smoothstep(0.016, -0.008, brow) * step(0.10, a.x) * step(a.x, 0.62) * step(0.5, h.z));
    m.col = mix(m.col, vec3(0.20, 0.035, 0.035), 0.40 * exp(-sq(length(a.xy - vec2(0.42, -0.27)) / 0.16)));
    return m;
  }
  if (id == 4.0) {
    vec2 g = a.xy - vec2(0.345, 0.020); g.x *= sign(h.x);
    vec3 c = mix(vec3(0.85, 0.04, 0.50), vec3(0.03, 0.70, 0.85), smoothstep(-0.20, 0.20, g.x * 0.5 - g.y));
    c = mix(c, vec3(0.015, 0.008, 0.060), smoothstep(-0.02, 0.22, g.y));
    // mirrored street: a skyline and two glints
    float sk = -0.055 + 0.10 * hash1(floor(h.x * 17.0) + 30.0);
    c = mix(c, vec3(0.020, 0.008, 0.050), 0.75 * step(g.y, sk - 0.10));
    float gl = smoothstep(1.1, 0.8, length((rot(-0.7) * (g - vec2(-0.095, 0.115))) / vec2(0.085, 0.032)));
    gl = max(gl, smoothstep(0.030, 0.020, length(g - vec2(0.11, -0.04))));
    Mat m = mat(vec3(0.02), 0.08); m.emi = c * 0.80 + vec3(1.6, 1.7, 1.8) * gl; m.ink = 0.4; m.bump = 0.0; return m;
  }
  if (id == 5.0) { Mat m = mGold(p); m.rough = 0.28; return m; }
  if (id == 6.0) {
    Mat m = mat(vec3(0.5, 0.03, 0.22), 0.75); m.sheen = 0.25; m.sss = 0.3;
    float v = fbm(p * 3.0, 3);
    m.col = mix(vec3(0.24, 0.004, 0.17), vec3(0.78, 0.045, 0.31), smoothstep(0.32, 0.68, v + 0.12 * (p.y - 0.8)));
    m.ink = 0.7; return m;
  }
  if (id == 7.0) { Mat m = mat(vec3(0.016, 0.16, 0.20), 0.25); m.metal = 0.5; return m; }
  if (id == 8.0) return mNeon(vec3(0.02, 0.80, 0.72), 1.5);
  if (id == 9.0) { Mat m = mCloth(p, vec3(0.80, 0.36, 0.02)); return m; }
  if (id == 10.0) return mat(vec3(0.015, 0.014, 0.025), 0.6);
  return mCloth(p, vec3(0.40, 0.36, 0.40));
}

void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  for (int s = 0; s < 2; s++) {
    vec3 c = vec3(s == 0 ? -1.25 : 1.25, -0.14, 0.25) * HS; c.xy = rot(0.07) * c.xy; c.xz = rot(-0.10) * c.xz;
    col += halo(ro, rd, t + 0.5, c + HC, 0.55, vec3(0.005, 0.07, 0.07));
  }
  if (t > 20.0) embers(uv, 6.0, 3.0, 0.0030, vec2(0.3, 1.0), vec3(1.4, 0.35, 0.9), 9.0, col, z);
}
