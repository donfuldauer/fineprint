// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Archivist: a horned owl in a scholar's hood peers over small brass spectacles among candle-lit shelves.
//@ focus 0.5 0.42 0.34
//@ exposure 1.0
//@ contrast 0.5
//@ vignette 0.8
//@ brush 0.8
//@ inkCol 0.04 0.02 0.04
#define STEPS 180
#define STEPK 0.8

void scene() {
  S.ro = vec3(0.0, -0.43, 8.0); S.ta = vec3(0.0, -0.43, 0.0); S.focal = 2.6; S.far = 30.0;
  S.keyDir = normalize(vec3(-0.65, 0.45, 0.70)); S.keyCol = vec3(1.7, 1.25, 0.85); S.keySoft = 0.14;
  S.rimDir = normalize(vec3(0.75, 0.40, -0.55)); S.rimCol = vec3(3.4, 1.7, 0.55);
  S.skyCol = vec3(0.12, 0.16, 0.36); S.groundCol = vec3(0.10, 0.055, 0.03); S.ao = 0.28;
  S.lp[0] = vec3(2.2, -1.2, 1.8); S.lc[0] = vec3(1.1, 0.55, 0.16); S.lr[0] = 1.8;
}
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / -rd.z * 2.6;
  vec3 c = vec3(0.018, 0.008, 0.008);
  float row = floor((u.y + 0.07) / 0.34), fy = fract((u.y + 0.07) / 0.34);
  float x = u.x * 19.0 + row * 7.3, n = floor(x), f = fract(x) - 0.5;
  float h = 0.58 + 0.28 * hash1(n + row * 13.0);
  vec3 spine = mix(vec3(0.13, 0.022, 0.018), vec3(0.018, 0.060, 0.075), step(0.5, hash1(n * 1.7 + row)));
  spine = mix(spine, vec3(0.16, 0.085, 0.022), step(0.72, hash1(n * 2.9 + row * 5.0)));
  spine *= 1.0 - 1.6 * f * f;
  spine += vec3(0.30, 0.17, 0.04) * smoothstep(0.14, 0.0, abs(fy - h * 0.75)) * 0.6;
  c = mix(c, spine, smoothstep(0.75, 0.20, abs(f)) * smoothstep(h + 0.15, h - 0.15, fy) * smoothstep(0.06, 0.22, fy));
  c = mix(c, vec3(0.085, 0.032, 0.012), smoothstep(0.22, 0.04, fy));
  c *= 0.52;
  c += vec3(0.25, 0.10, 0.02) * exp(-sq(length(u - vec2(0.0, 0.20))) * 5.0);
  for (int i = 0; i < 4; i++) {  // candles
    float k = float(i); vec2 o = vec2(i < 2 ? -0.50 + 0.07 * k : 0.43 + 0.09 * (k - 2.0), i == 0 ? 0.25 : i == 1 ? -0.03 : i == 2 ? 0.48 : 0.12);
    vec2 d = u - o;
    c += vec3(1.0, 0.45, 0.08) * (0.9 * smoothstep(0.045, 0.006, length(d * vec2(1.6, 0.85))) + 0.16 * exp(-length(d) * 13.0));
    c = mix(c, vec3(0.35, 0.24, 0.12), smoothstep(0.016, 0.008, abs(d.x)) * step(d.y, -0.035) * step(-0.14, d.y));
  }
  return c;
}
const vec3 EYE = vec3(0.47, 0.10, 0.74);
float head(vec3 h) {
  vec3 a = vec3(abs(h.x), h.yz);
  float d = ellipsoid(h, vec3(1.08, 0.94, 0.86));
  // two saucer discs and a brow ridge that sweeps into the horns
  d = smax(d, -ellipsoid(a - vec3(0.47, 0.06, 1.02), vec3(0.52, 0.54, 0.30)), 0.10);
  d = smin(d, tube(a, vec3(0.04, 0.30, 0.79), vec3(0.45, 0.72, 0.80), vec3(1.00, 0.78, 0.25), 0.085, 0.07), 0.09);
  return d;
}
float horns(vec3 a) {
  float d = limb(a, vec3(0.62, 0.62, 0.35), vec3(1.36, 1.62, 0.20), 0.24, 0.008);
  d = smin(d, limb(a, vec3(0.85, 0.65, 0.30), vec3(1.55, 1.30, 0.10), 0.17, 0.008), 0.06);
  return smin(d, limb(a, vec3(0.55, 0.75, 0.40), vec3(0.98, 1.52, 0.30), 0.15, 0.008), 0.05);
}
// 1 feathers, 2 horn feathers, 3 eye, 4 beak, 5 hood, 6 brass, 7 breast, 8 lining
vec4 map(vec3 p) {
  vec4 r = O(p.z + 40.0, 0.0);
  float bd = box(p - vec3(0, -1.2, 0), vec3(2.8, 3.4, 1.9), 0.0); if (bd > 0.3) return O(bd, 1.0);
  vec3 h = p, a = vec3(abs(h.x), h.yz);
  float d = head(h);
  d += 0.018 * (strands(p, normalize(vec3(p.x, p.y - 0.1, 0.0)), 14.0) - 0.5);
  r = U(r, O(d * 0.8, 1.0));
  r = U(r, O(horns(a) * 0.9, 2.0));
  r = U(r, O(ellipsoid(a - vec3(EYE.x, EYE.y, 0.58), vec3(0.375, 0.375, 0.25)), 3.0));
  // heavy upper lids
  vec3 l = a - vec3(EYE.x, EYE.y, 0.57);
  float lid = max(ellipsoid(l, vec3(0.41, 0.41, 0.29)), -(l.y - 0.300 - 0.07 * (l.x)));
  r = U(r, O(lid, 2.0));
  // beak
  float bk = tube(h, vec3(0, -0.14, 0.76), vec3(0, -0.22, 1.16), vec3(0, -0.56, 1.02), 0.15, 0.012);
  r = U(r, O(bk * 0.9, 4.0));
  // spectacles, low on the beak
  vec3 s = a - vec3(0.41, -0.29, 1.02);
  float sp = length(vec2(max(length(s.xy * vec2(1.0, 1.25)) - 0.30, -10.0), s.z)) - 0.028;
  sp = min(sp, tube(a, vec3(0.0, -0.21, 1.14), vec3(0.06, -0.16, 1.16), vec3(0.13, -0.22, 1.05), 0.022, 0.022));
  sp = min(sp, limb(a, vec3(0.70, -0.25, 1.00), vec3(1.12, -0.02, 0.45), 0.020, 0.020));
  r = U(r, O(sp, 6.0));
  // hood: a shell round the head, open in front, with a soft peak behind
  vec3 q = p - vec3(0, 0.02, -0.28);
  float hd = ellipsoid(q, vec3(1.40, 1.32, 1.08));
  hd = smin(hd, limb(q, vec3(0, 0.75, -0.3), vec3(0.0, 1.50, -0.65), 0.65, 0.05), 0.35);
  float inner = ellipsoid(q - vec3(0, -0.04, 0.05), vec3(1.25, 1.17, 0.98));
  float open_ = ellipsoid(p - vec3(0, -0.16, 0.95), vec3(1.20, 1.28, 1.25));
  float hs = smax(smax(hd, -inner, 0.06), -open_, 0.06);
  hs += 0.030 * sin(atan(q.y, q.x) * 13.0 + q.z * 4.0) * smoothstep(0.6, -0.4, q.z);
  r = U(r, O(hs * 0.7, 5.0));
  float trim = length(vec2(hd + 0.03, open_)) - 0.028;
  r = U(r, O(trim * 0.7, 6.0));
  // body, breast feathers and capelet
  float b = ellipsoid(p - vec3(0, -2.55, -0.30), vec3(1.25, 1.80, 0.85));
  b = smin(b, limb(p, vec3(0, -0.7, -0.25), vec3(0, -1.6, -0.2), 0.76, 0.90), 0.3);
  r = U(r, O(b * 0.9, 7.0));
  vec3 m = vec3(abs(p.x), p.yz);
  float cp = ellipsoid(p - vec3(0, -2.80, -0.40), vec3(2.15, 2.00, 1.05));
  float open2 = (m.x - 0.42 - 0.22 * (-p.y - 0.95)) * 0.95;
  cp = smax(cp, -max(open2, -p.z), 0.07);
  cp = max(cp, p.y + 0.95 - 0.25 * m.x);
  cp += 0.022 * sin(p.x * 8.0 + 2.0 * sin(p.y * 2.0));
  r = U(r, O(cp * 0.6, 5.0));
  r = U(r, O(max(length(vec2(cp, open2)) - 0.035, -p.z) * 0.6, 6.0));
  float clasp = ball(p - vec3(0, -1.52, 0.70), 0.15);
  clasp = min(clasp, tube(m, vec3(0.0, -1.62, 0.72), vec3(0.30, -1.78, 0.72), vec3(0.55, -1.42, 0.60), 0.030, 0.030));
  r = U(r, O(clasp, 6.0));
  return r;
}
float feathers(vec2 u) {
  u.y += 0.5 * step(0.5, fract(u.x * 0.5)); vec2 f = fract(u) - 0.5;
  return smoothstep(0.08, 0.0, abs(length(vec2(f.x, f.y - 0.25)) - 0.55)) * step(f.y, 0.1);
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 1.0) return 0.018 * strands(p, normalize(vec3(p.x, p.y - 0.1, 0.0)), 28.0);
  if (id == 2.0) return 0.025 * strands(p, normalize(vec3(sign(p.x), 1.0, 0.0)), 24.0);
  if (id == 7.0) return -0.030 * feathers(p.xy * vec2(5.0, 6.0));
  if (id == 5.0) return 0.008 * fbm(p * 22.0, 3);
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 a = vec3(abs(p.x), p.yz);
  vec3 brown = vec3(0.20, 0.085, 0.030), tan_ = vec3(0.56, 0.32, 0.13), cream = vec3(0.86, 0.72, 0.50), dark = vec3(0.045, 0.020, 0.012);
  if (id == 1.0) {
    vec2 q = vec2(a.x - EYE.x, p.y - EYE.y + 0.02); float l = length(q), an = atan(q.y, q.x);
    vec3 c = mix(brown, tan_, smoothstep(0.35, 0.8, noise(p * 7.0)));
    float disc = smoothstep(0.66, 0.58, l + 0.025 * sin(an * 23.0));
    c = mix(c, mix(cream, tan_, smoothstep(0.34, 0.60, l)) * (0.86 + 0.20 * noise(vec3(an * 14.0, l * 2.0, 0.0))), disc);
    c = mix(c, dark, smoothstep(0.075, 0.020, abs(l - 0.64 - 0.020 * sin(an * 23.0))) * step(0.5, p.z) * 0.85);
    c = mix(c, cream, smoothstep(0.24, 0.10, length(vec2(a.x * 1.3, p.y + 0.55))));
    c = mix(c, cream * 0.95, smoothstep(0.09, 0.04, abs(p.y - 0.32 - 0.62 * a.x + 0.22 * a.x * a.x)) * step(a.x, 0.9) * step(0.5, p.z));
    Mat m = mFur(p, c * 0.85, c * 1.12); m.ink = 0.4; return m;
  }
  if (id == 2.0) {
    vec3 c = mix(dark * 1.6, tan_ * 0.9, smoothstep(0.50, 0.85, noise(p * vec3(15, 24, 15))));
    return mFur(p, c * 0.8, c * 1.2);
  }
  if (id == 3.0) {
    vec2 q = vec2(a.x - EYE.x + 0.020, p.y - EYE.y + 0.070); float l = length(q);
    Mat m = mat(dark * 0.4, 0.06); m.bump = 0.0; m.ink = 0.15;
    vec3 iris = mix(vec3(1.5, 0.95, 0.06), vec3(0.85, 0.26, 0.004), smoothstep(0.10, 0.29, l)) * (1.0 + 0.5 * smoothstep(0.0, -0.22, q.y)) * (0.85 + 0.3 * noise(vec3(atan(q.y, q.x) * 12.0, 0, 0)));
    m.emi = iris * smoothstep(0.300, 0.275, l) * smoothstep(0.130, 0.150, l) * 0.80;
    vec2 s = vec2(p.x - sign(p.x) * (EYE.x - 0.015) + 0.085, p.y - EYE.y - 0.025);
    m.emi += vec3(2.8) * smoothstep(0.070, 0.048, length(s)) + vec3(1.0) * smoothstep(0.034, 0.020, length(s - vec2(0.17, -0.17)));
    return m;
  }
  if (id == 4.0) { Mat m = mat(mix(vec3(0.42, 0.24, 0.06), vec3(0.07, 0.04, 0.025), smoothstep(-0.22, -0.48, p.y)), 0.35); m.bump = 0.0; return m; }
  if (id == 5.0) { Mat m = mCloth(p, vec3(0.018, 0.040, 0.155)); m.sheen = 0.9; return m; }
  if (id == 6.0) { Mat m = mGold(p); m.rough = 0.28; m.bump = 0.0; return m; }
  if (id == 7.0) {
    vec3 c = mix(cream * 0.62, tan_ * 0.75, smoothstep(0.2, 0.9, a.x)); c = mix(c, brown, feathers(p.xy * vec2(5.0, 6.0)) * 0.75);
    return mFur(p, c * 0.85, c * 1.1);
  }
  return mat(vec3(0.02), 0.9);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  embers(uv, 7.0, 2.0, 0.0030, vec2(0.1, 1.0), vec3(1.6, 0.9, 0.3), 9.0, col, z);
}
