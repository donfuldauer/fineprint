// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Ash Smith: a broad smith with goggles pushed up and embers smouldering in the braids of a great beard.
//@ focus 0.5 0.42 0.34
//@ exposure 1.05
//@ contrast 0.5
//@ vignette 0.8
//@ brush 0.8
//@ inkCol 0.05 0.015 0.01
#define STEPS 190
#define STEPK 0.75

void scene() {
  S.ro = vec3(0.0, -0.50, 8.0); S.ta = vec3(0.0, -0.50, 0.0); S.focal = 2.65; S.far = 30.0;
  S.keyDir = normalize(vec3(-0.70, 0.30, 0.65)); S.keyCol = vec3(2.1, 1.40, 0.95); S.keySoft = 0.14;
  S.rimDir = normalize(vec3(0.75, 0.35, -0.50)); S.rimCol = vec3(3.6, 1.35, 0.30);
  S.skyCol = vec3(0.17, 0.24, 0.42); S.groundCol = vec3(0.16, 0.06, 0.02); S.ao = 0.28;
  S.lp[0] = vec3(2.2, 0.6, 2.6); S.lc[0] = vec3(0.55, 0.75, 1.25); S.lr[0] = 2.4;
  S.lp[1] = vec3(0.0, -2.0, 2.0); S.lc[1] = vec3(0.9, 0.30, 0.06); S.lr[1] = 1.0;
}
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / -rd.z * 2.65;
  vec2 w = warp2(u * 2.4 + 3.0, 1.4, 0.6);
  float s = fbm2(w, 5);
  vec3 c = mix(vec3(0.007, 0.013, 0.028), vec3(0.055, 0.095, 0.165), smoothstep(0.35, 0.75, s));
  c += vec3(0.42, 0.105, 0.008) * exp(-sq(length((u - vec2(-0.40, -0.18)) * vec2(1.0, 0.9))) * 3.5) * (0.5 + 0.9 * s);
  c += vec3(0.07, 0.022, 0.008) * exp(-sq(length(u - vec2(0.05, 0.20))) * 5.0) * s;
  return c;
}
const vec3 EYE = vec3(0.37, 0.02, 0.73);
float head(vec3 h) {
  vec3 a = vec3(abs(h.x), h.yz);
  float d = ellipsoid(h - vec3(0, 0.18, -0.08), vec3(0.94, 0.92, 0.90));
  d = smin(d, ellipsoid(h - vec3(0, -0.38, 0.12), vec3(0.88, 0.62, 0.76)), 0.22);
  d = smin(d, ellipsoid(a - vec3(0.50, -0.27, 0.57), vec3(0.34, 0.27, 0.27)), 0.14);
  d = smax(d, -ellipsoid(a - vec3(EYE.x, EYE.y, 0.94), vec3(0.26, 0.17, 0.22)), 0.09);
  d = smin(d, tube(a, vec3(0.06, 0.19, 0.84), vec3(0.36, 0.34, 0.94), vec3(0.76, 0.20, 0.64), 0.12, 0.10), 0.10);
  // broad nose
  d = smin(d, limb(h, vec3(0, 0.10, 0.80), vec3(0, -0.25, 1.01), 0.085, 0.14), 0.10);
  d = smin(d, ellipsoid(h - vec3(0, -0.29, 0.97), vec3(0.18, 0.15, 0.17)), 0.07);
  d = smin(d, ellipsoid(a - vec3(0.17, -0.31, 0.90), vec3(0.135, 0.12, 0.13)), 0.06);
  float ear = torus(vec3(a.x - 0.93, a.z + 0.02, a.y + 0.06).xyz, 0.17, 0.08);
  return smin(d, min(ear, ellipsoid(a - vec3(0.91, -0.06, -0.03), vec3(0.08, 0.17, 0.14))), 0.07);
}
// a braid along a Bezier: x distance, y the parameter
vec2 braid(vec3 p, vec3 a, vec3 b, vec3 c, float r) {
  vec2 h = bezier(p, a, b, c); float t = h.y;
  float L = length(b - a) + length(c - b), s = t * L / (r * 1.35);
  float side = (p.x - mix(mix(a.x, b.x, t), mix(b.x, c.x, t), t)) / r;
  float knot = abs(sin((s + 0.45 * abs(side)) * 3.14159));
  return vec2(h.x - r * (1.0 - 0.45 * t) * (0.72 + 0.34 * sqrt(knot)), t);
}
vec3 BA(int i) { return i == 0 ? vec3(0.0, -0.95, 0.72) : i < 3 ? vec3(0.40, -0.90, 0.64) : vec3(0.70, -0.65, 0.48); }
vec3 BB(int i) { return i == 0 ? vec3(0.0, -1.50, 1.18) : i < 3 ? vec3(0.62, -1.38, 1.00) : vec3(1.14, -1.06, 0.68); }
vec3 BC(int i) { return i == 0 ? vec3(0.0, -1.80, 1.02) : i < 3 ? vec3(0.62, -1.62, 0.92) : vec3(1.22, -1.38, 0.62); }
// 1 skin, 2 beard, 3 eye, 4 ember tips, 5 leather, 6 brass, 7 lens, 8 shirt, 9 lid line
vec4 map(vec3 p) {
  vec4 r = O(p.z + 40.0, 0.0);
  float bd = box(p - vec3(0, -1.1, 0), vec3(3.0, 3.2, 1.9), 0.0); if (bd > 0.3) return O(bd, 1.0);
  vec3 a = vec3(abs(p.x), p.yz);
  float d = head(p);
  r = U(r, O(d * 0.8, 1.0));
  r = U(r, O(ellipsoid(a - vec3(EYE.x, EYE.y, 0.715), vec3(0.20, 0.17, 0.15)), 3.0));
  vec3 l = a - vec3(EYE.x, EYE.y, 0.715);
  float lid = ellipsoid(l, vec3(0.23, 0.20, 0.175));
  r = U(r, O(max(lid, -(l.y - 0.075 + 0.8 * l.x * l.x - 0.15 * l.x)) * 0.8, 1.0));
  r = U(r, O(max(lid, l.y + 0.105 - 1.0 * l.x * l.x) * 0.8, 1.0));
  r = U(r, O(tube(l, vec3(-0.21, 0.02, 0.09), vec3(0.0, 0.135, 0.20), vec3(0.21, 0.07, 0.07), 0.022, 0.022), 9.0));
  // lips in the gap of the beard
  r = U(r, O(smin(ellipsoid(p - vec3(0, -0.63, 0.92), vec3(0.24, 0.085, 0.12)), ellipsoid(p - vec3(0, -0.74, 0.90), vec3(0.20, 0.08, 0.11)), 0.03), 9.0));
  // beard: a mass, a moustache, bushy brows
  float b = ellipsoid(p - vec3(0, -1.05, 0.34), vec3(0.88, 0.62, 0.55));
  b = smin(b, limb(a, vec3(0.72, -0.55, 0.28), vec3(0.93, -0.05, 0.05), 0.24, 0.10), 0.15);
  b = smax(b, -ellipsoid(p - vec3(0, -0.69, 0.92), vec3(0.34, 0.19, 0.30)), 0.07);
  b = smin(b, tube(a, vec3(0.02, -0.47, 1.03), vec3(0.46, -0.44, 1.08), vec3(0.88, -0.98, 0.70), 0.15, 0.04), 0.04);
  b = min(b, tube(a, vec3(0.10, 0.24, 0.96), vec3(0.42, 0.40, 1.02), vec3(0.80, 0.20, 0.72), 0.075, 0.025));
  if (b < 0.25) b += 0.045 * (strands(p, vec3(p.x * 0.35, -1.0, 0.1), 15.0) - 0.5);
  r = U(r, O(b * 0.75, 2.0));
  // five braids, banded in brass, their tips alight
  float br = 1e3, em = 1e3, bn = 1e3;
  for (int i = 0; i < 5; i++) {
    int j = i == 0 ? 0 : (i < 3 ? 1 : 3);
    vec3 q = i == 0 ? p : vec3((i == 1 || i == 3) ? p.x : -p.x, p.yz);
    float rad = i == 0 ? 0.25 : i < 3 ? 0.20 : 0.16;
    vec3 A = BA(j), B = BB(j), C = BC(j);
    vec2 h = braid(q, A, B, C, rad);
    br = min(br, h.x);
    vec3 dir = normalize(C - B);
    bn = min(bn, torus(toLocal(q, C, vec3(0, 0, 1), -dir).xzy, rad * 0.55, 0.050));
    em = min(em, limb(q, C + dir * 0.04, C + dir * (0.26 + rad * 0.5) + vec3(0.04, 0, 0.02), rad * 0.60, 0.01));
  }
  r = U(r, O(br * 0.7, 2.0));
  r = U(r, O(bn, 6.0));
  em += 0.07 * (noise(p * 17.0) - 0.5);
  r = U(r, O(em * 0.7, 4.0));
  // cropped hair at the back and sides
  float hr = ellipsoid(p - vec3(0, 0.28, -0.20), vec3(0.99, 0.98, 0.90));
  hr = smax(hr, 0.62 * p.z - 0.25 - 0.5 * max(p.y - 0.60, 0.0), 0.05);
  hr += 0.04 * (noise(p * 13.0) - 0.5);
  r = U(r, O(hr * 0.8, 2.0));
  // headband
  vec3 q = p - vec3(0, 0.18, -0.08); q.yz = rot(0.10) * q.yz;
  float band = abs(ellipsoid(q, vec3(0.98, 0.96, 0.94))) - 0.030;
  band = smax(band, abs(q.y - 0.47) - 0.17, 0.02);
  r = U(r, O(band * 0.8, 5.0));
  // goggles pushed up
  vec3 g = a - vec3(0.38, 0.72, 0.82); g.xz = rot(-0.35) * g.xz; g.yz = rot(-0.42) * g.yz;
  float rim = length(vec2(length(g.xy) - 0.265, g.z)) - 0.075;
  rim = min(rim, max(length(g.xy) - 0.265, abs(g.z + 0.06) - 0.07));
  rim = min(rim, limb(a, vec3(0.0, 0.76, 0.90), vec3(0.14, 0.75, 0.91), 0.045, 0.045));
  r = U(r, O(rim * 0.85, 6.0));
  r = U(r, O(ellipsoid(g - vec3(0, 0, 0.02), vec3(0.235, 0.235, 0.085)), 7.0));
  // shoulders, shirt collar and apron straps
  float sh = ellipsoid(p - vec3(0, -2.75, -0.45), vec3(2.25, 1.45, 0.95));
  sh = smin(sh, limb(p, vec3(0, -0.5, -0.30), vec3(0, -1.8, -0.35), 0.72, 1.05), 0.3);
  sh = smin(sh, ellipsoid(a - vec3(1.35, -1.90, -0.45), vec3(0.72, 0.58, 0.68)), 0.25);
  r = U(r, O((sh + 0.018 * sin(p.x * 9.0 + 2.0 * sin(p.y * 3.0))) * 0.8, 8.0));
  float strap = max(abs(sh - 0.04) - 0.04, abs(a.x - 1.18 - 0.10 * (p.y + 2.0)) - 0.20);
  r = U(r, O(max(strap, -p.z) * 0.7, 5.0));
  r = U(r, O(ball(a - vec3(1.06, -2.05, 0.55), 0.11), 6.0));
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 1.0) return 0.008 * fbm(p * 20.0, 3);
  if (id == 2.0) return 0.022 * strands(p, vec3(p.x * 0.35, -1.0, 0.1), 30.0);
  if (id == 4.0) return 0.04 * noise(p * 24.0);
  if (id == 5.0) return 0.020 * fbm(p * 14.0, 4);
  if (id == 8.0) return 0.010 * fbm(p * 26.0, 3);
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 a = vec3(abs(p.x), p.yz);
  vec3 skin = vec3(0.100, 0.044, 0.024), dark = vec3(0.012, 0.006, 0.005);
  if (id == 1.0) {
    vec3 c = skin * (0.85 + 0.30 * fbm(p * 6.0, 3));
    c = mix(c, vec3(0.13, 0.032, 0.022), 0.55 * smoothstep(0.36, 0.05, length(vec2(a.x - 0.55, (p.y + 0.28) * 1.4))));
    c = mix(c, vec3(0.14, 0.046, 0.028), 0.55 * smoothstep(0.28, 0.0, length(p - vec3(0, -0.28, 1.12))));
    Mat m = mSkin(c); m.rough = 0.55; m.sss = 0.3; return m;
  }
  if (id == 2.0) {
    float t = noise(p * vec3(22.0, 7.0, 22.0));
    vec3 c = mix(vec3(0.010, 0.008, 0.008), vec3(0.040, 0.028, 0.024), smoothstep(0.35, 0.8, t));
    c = mix(c, vec3(0.20, 0.19, 0.19), smoothstep(0.65, 0.85, noise(p * vec3(20.0, 6.0, 20.0) + 9.0)) * 0.5);
    Mat m = mFur(p, c * 0.8, c * 1.3); m.rough = 0.65;
    float heat = smoothstep(-1.15, -1.75, p.y - 0.18 * (a.x - 0.5));
    m.emi = vec3(2.2, 0.38, 0.015) * heat * smoothstep(0.55, 0.80, noise(p * vec3(20.0, 9.0, 20.0) + 3.0));
    return m;
  }
  if (id == 4.0) {
    float t = noise(p * 16.0);
    Mat m = mat(dark, 0.7); m.emi = mix(vec3(1.4, 0.10, 0.004), vec3(4.0, 1.5, 0.12), smoothstep(0.35, 0.75, t)); m.ink = 0.15; return m;
  }
  if (id == 3.0) {
    vec2 q = vec2(a.x - EYE.x + 0.015, p.y - EYE.y + 0.010); float l = length(q);
    Mat m = mat(mix(vec3(0.62, 0.48, 0.34), dark, smoothstep(0.128, 0.112, l)), 0.06); m.bump = 0.0; m.ink = 0.15;
    m.emi = vec3(0.80, 0.30, 0.015) * smoothstep(0.112, 0.090, l) * smoothstep(0.040, 0.068, l) * (0.7 + smoothstep(0.03, -0.08, q.y));
    vec2 s = vec2(p.x - sign(p.x) * EYE.x + 0.040, p.y - EYE.y - 0.030);
    m.emi += vec3(2.8) * smoothstep(0.038, 0.025, length(s));
    return m;
  }
  if (id == 5.0) { Mat m = mCloth(p, mix(vec3(0.030, 0.012, 0.006), vec3(0.095, 0.040, 0.014), fbm(p * 8.0, 3))); m.rough = 0.6; float st = smoothstep(0.028, 0.016, abs(abs(p.y - 0.65 + 0.10 * p.z) - 0.115)) * step(0.55, fract(atan(p.x, p.z) * 7.0)) * step(0.3, p.y); m.col = mix(m.col, vec3(0.42, 0.26, 0.10), st); return m; }
  if (id == 6.0) { Mat m = mGold(p); m.rough = 0.28; return m; }
  if (id == 7.0) {
    vec2 q = vec2(a.x - 0.38, p.y - 0.72);
    Mat m = mat(vec3(0.010, 0.075, 0.095), 0.07); m.bump = 0.0;
    m.emi = vec3(0.05, 0.40, 0.48) * smoothstep(0.22, -0.20, q.y + q.x * 0.4) + vec3(1.8, 2.2, 2.4) * smoothstep(0.060, 0.035, length(vec2(p.x - sign(p.x) * 0.38 + 0.075, q.y - 0.075)));
    return m;
  }
  if (id == 8.0) { Mat m = mCloth(p, vec3(0.022, 0.035, 0.062)); return m; }
  if (id == 9.0) { Mat m = mat(mix(vec3(0.058, 0.022, 0.017), dark, step(-0.3, p.y)), 0.45); m.bump = 0.0; return m; }
  return mat(dark, 0.6);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t + 0.3, vec3(0.0, -1.95, 1.1), 0.45, vec3(0.28, 0.07, 0.006));
  embers(uv, 9.0, 3.2, 0.0048, vec2(0.25, 1.0), vec3(2.8, 0.85, 0.08), 4.5, col, z);
}
