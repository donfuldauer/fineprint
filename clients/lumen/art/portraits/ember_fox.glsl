// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Ember Fox: a bright-eyed fox in a knitted teal scarf, sparks rising from the dusk wood behind.
//@ focus 0.5 0.42 0.34
//@ exposure 1.0
//@ contrast 0.5
//@ vignette 0.8
//@ brush 0.8
//@ inkCol 0.08 0.02 0.02
#define STEPS 180
#define STEPK 0.8

void scene() {
  S.ro = vec3(0.0, -0.43, 8.0); S.ta = vec3(0.0, -0.43, 0.0); S.focal = 2.6; S.far = 30.0;
  S.keyDir = normalize(vec3(-0.65, 0.55, 0.65)); S.keyCol = vec3(1.7, 1.3, 1.05); S.keySoft = 0.12;
  S.rimDir = normalize(vec3(0.75, 0.45, -0.55)); S.rimCol = vec3(3.0, 1.25, 0.35);
  S.skyCol = vec3(0.14, 0.13, 0.22); S.groundCol = vec3(0.12, 0.05, 0.03); S.ao = 0.30;
  S.lp[0] = vec3(1.6, -0.4, 2.4); S.lc[0] = vec3(0.35, 0.28, 0.40); S.lr[0] = 2.0;
}
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / -rd.z * 2.6;  // screen uv
  vec3 c = mix(vec3(0.035, 0.010, 0.030), vec3(0.008, 0.016, 0.055), smoothstep(0.0, 0.9, u.y));
  c += vec3(0.28, 0.055, 0.035) * exp(-sq(length((u - vec2(0.0, 0.22)) * vec2(1.0, 1.15))) * 4.6);
  for (int i = 0; i < 2; i++) {  // trunks, far then near
    float k = float(i), x = u.x * (5.0 - 1.6 * k) + 0.25 * sin(u.y * 2.3 + k * 4.0) + 3.7 * k, n = floor(x), f = fract(x) - 0.5;
    float w = 0.07 + 0.12 * hash1(n + 7.0 * k);
    c = mix(c, mix(vec3(0.055, 0.016, 0.018), vec3(0.014, 0.006, 0.014), k), smoothstep(w + 0.07, w - 0.05, abs(f)) * step(0.35, hash1(n * 3.1 + k)) * (0.9 - 0.3 * k));
  }
  for (int i = 0; i < 2; i++) {  // blurred leaves
    vec3 v = voronoi2(u * (6.0 + 3.0 * float(i)) + 11.0 * float(i) + 2.0);
    c += mix(vec3(0.45, 0.10, 0.015), vec3(0.55, 0.28, 0.03), fract(v.z * 7.0)) * smoothstep(0.34, 0.24, v.x) * step(0.72, v.z) * 0.55 * smoothstep(-0.2, 0.5, u.y);
  }
  return c;
}
const vec3 EYE = vec3(0.43, 0.06, 0.70);
vec3 HS(vec3 p) { p.yz = rot(0.03) * p.yz; return p; }
float ear(vec3 a) {
  vec3 q = a - vec3(0.66, 0.46, -0.10); q.xy = rot(-0.50) * q.xy; q.z *= 2.1;
  float d = limb(q, vec3(0), vec3(0.0, 1.22, 0.0), 0.50, 0.025);
  return d * 0.48;
}
float earIn(vec3 a) {
  vec3 q = a - vec3(0.66, 0.46, -0.10); q.xy = rot(-0.50) * q.xy;
  return limb(vec3(q.xy, (q.z - 0.26) * 1.4), vec3(0, 0.20, 0), vec3(0.0, 1.00, 0.0), 0.32, 0.015) * 0.7;
}
float head(vec3 h) {
  vec3 a = vec3(abs(h.x), h.yz);
  float d = ellipsoid(h - vec3(0, 0.08, -0.05), vec3(0.93, 0.82, 0.82));
  // cheek ruff ending in points
  d = smin(d, limb(a, vec3(0.45, -0.27, 0.15), vec3(1.40, -0.40, -0.05), 0.47, 0.015), 0.16);
  d = smin(d, limb(a, vec3(0.40, -0.40, 0.14), vec3(1.14, -0.74, -0.05), 0.36, 0.012), 0.08);
  d = smin(d, limb(a, vec3(0.50, -0.05, -0.05), vec3(1.22, -0.06, -0.25), 0.30, 0.012), 0.10);
  d = smin(d, limb(h, vec3(0, -0.28, 0.45), vec3(0, -0.40, 1.28), 0.42, 0.14), 0.24);
  d = smin(d, limb(h, vec3(0, -0.50, 0.40), vec3(0, -0.60, 1.06), 0.27, 0.09), 0.08);
  d = smax(d, -ellipsoid(a - vec3(EYE.x, EYE.y, 0.90), vec3(0.27, 0.22, 0.20)), 0.09);
  return d;
}
// 1 fur, 2 ear inner, 3 eye, 4 nose, 5 scarf, 6 lid line, 7 body fur
vec4 map(vec3 p) {
  vec4 r = O(p.z + 6.0, 0.0); r.x = p.z + 40.0;
  float bd = box(p - vec3(0, -1.2, 0), vec3(2.6, 3.2, 1.8), 0.0); if (bd > 0.3) return O(bd, 1.0);
  vec3 h = HS(p), a = vec3(abs(h.x), h.yz);
  float d = head(h);
  float e = ear(a); e = smax(e, -earIn(a), 0.05); d = smin(d, e, 0.10);
  // forelock tuft
  d = smin(d, limb(h, vec3(0.0, 0.70, 0.35), vec3(0.14, 0.99, 0.46), 0.15, 0.008), 0.10);
  d += 0.028 * (strands(p, normalize(vec3(p.x, -0.35 * abs(p.x) - 0.1, -0.4)), 13.0) - 0.5) * smoothstep(0.25, 0.7, length(h - vec3(0, -0.2, 1.0)));
  r = O(d * 0.8, 1.0);
  r = U(r, O(max(earIn(a) - 0.015, e - 0.04), 2.0));
  r = U(r, O(ellipsoid(a - vec3(EYE.x, EYE.y, 0.68), vec3(0.215, 0.205, 0.17)), 3.0));
  // upper lid and the dark line running from the eye
  vec3 l = a - vec3(EYE.x, EYE.y, 0.79);
  float lid = tube(l, vec3(-0.22, 0.03, 0.06), vec3(0.00, 0.31, 0.12), vec3(0.24, 0.10, -0.02), 0.030, 0.038);
  lid = smin(lid, limb(l, vec3(0.22, 0.11, -0.01), vec3(0.40, 0.17, -0.12), 0.036, 0.006), 0.03);
  r = U(r, O(lid, 6.0));
  r = U(r, O(smin(ellipsoid(h - vec3(0, -0.34, 1.40), vec3(0.17, 0.12, 0.12)), ball(h - vec3(0, -0.42, 1.39), 0.075), 0.07), 4.0));
  // mouth
  float mo = min(limb(h, vec3(0, -0.46, 1.42), vec3(0, -0.57, 1.37), 0.014, 0.014), tube(a, vec3(0, -0.57, 1.35), vec3(0.10, -0.66, 1.28), vec3(0.24, -0.53, 1.11), 0.017, 0.009));
  r = U(r, O(mo, 6.0));
  // chest and shoulders
  float b = ellipsoid(p - vec3(0, -2.55, -0.35), vec3(1.30, 1.55, 0.90));
  b = smin(b, limb(p, vec3(0, -0.8, -0.25), vec3(0, -1.9, -0.25), 0.55, 0.80), 0.3);
  b = smin(b, limb(vec3(abs(p.x), p.yz), vec3(0.6, -2.2, -0.3), vec3(1.65, -3.4, -0.4), 0.55, 0.70), 0.4);
  b += 0.07 * (strands(p, vec3(0, -1, 0.1), 9.0) - 0.5);
  r = U(r, O(b * 0.8, 7.0));
  // knitted scarf: two turns, a knot and a hanging end
  vec3 s = p - vec3(0, -1.06, -0.12); s.yz = rot(0.20) * s.yz; s.xy = rot(-0.05) * s.xy;
  float an = atan(s.x, s.z);
  float sc = length(vec2(length(s.xz * vec2(0.90, 1.0)) - 0.73, s.y - 0.05 * sin(an * 2.0 + 1.0))) - 0.235;
  sc = smin(sc, length(vec2(length(s.xz * vec2(0.88, 1.0)) - 0.84, s.y + 0.33 + 0.09 * sin(an + 2.0))) - 0.21, 0.04);
  vec3 t = p - vec3(0.50, -1.62, 0.66); t.xy = rot(0.16) * t.xy;
  float tail = box(t - vec3(0, -0.70, 0.04 * sin(t.y * 4.0)), vec3(0.27 - 0.05 * t.y, 0.75, 0.065), 0.06);
  sc = smin(sc, ellipsoid(p - vec3(0.46, -1.45, 0.70), vec3(0.28, 0.23, 0.17)), 0.04);
  sc = min(sc, tail);
  float rib = abs(fract(an * 9.0 + s.y * 3.0) - 0.5);
  sc -= 0.030 * smoothstep(0.0, 0.35, rib) - 0.012;
  r = U(r, O(sc * 0.7, 5.0));
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 1.0) return 0.020 * strands(p, normalize(vec3(p.x, -0.35 * abs(p.x) - 0.1, -0.4)), 30.0);
  if (id == 7.0) return 0.030 * strands(p, vec3(0, -1, 0.1), 24.0);
  if (id == 5.0) { vec2 u = vec2((p.x + p.z * 0.4) * 17.0, p.y * 17.0); return 0.022 * abs(sin(u.x + 1.4 * abs(fract(u.y * 0.32) - 0.5) * 4.0)); }
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = HS(p), a = vec3(abs(h.x), h.yz);
  vec3 orange = vec3(0.72, 0.145, 0.012), cream = vec3(0.90, 0.74, 0.56), dark = vec3(0.045, 0.012, 0.008);
  if (id == 1.0) {
    vec3 c = mix(orange, vec3(0.85, 0.28, 0.03), fbm(p * 4.0, 3));
    float w = 0.05 * sin(a.x * 24.0) + 0.04 * sin(a.y * 31.0);
    float line = mix(-0.50, -0.10, smoothstep(0.10, 0.55, a.x)) - 0.10 * smoothstep(0.75, 1.3, a.x);
    float white = smoothstep(0.05, -0.05, h.y - line - w * 0.6) * smoothstep(-0.2, 0.15, h.z);
    c = mix(c, cream, white);
    c = mix(c, cream, smoothstep(0.17, 0.08, length((a - vec3(0.34, 0.43, 0.70)) * vec3(0.9, 1.7, 0.6))));  // brow spots
    c = mix(c, dark, smoothstep(1.08, 1.30, dot(vec2(a.x - 0.66, h.y - 0.46), vec2(0.48, 0.88)) + 0.46 + w));  // ear tips
    Mat m = mFur(p, c * 0.85, c * 1.15); m.sheen = 0.5; m.ink = 0.4; return m;
  }
  if (id == 7.0) {
    float bib = smoothstep(0.62, 0.35, abs(p.x) + 0.16 * (p.y + 1.6) + 0.05 * sin(p.y * 13.0)) * smoothstep(-0.1, 0.3, p.z);
    vec3 c = mix(orange * 0.75, cream, bib); Mat m = mFur(p, c * 0.75, c * 1.1); m.ink = 0.4; return m;
  }
  if (id == 2.0) { Mat m = mFur(p, vec3(0.16, 0.04, 0.025), vec3(0.75, 0.45, 0.32)); m.sss = 1.0; return m; }
  if (id == 3.0) {
    vec2 q = vec2(a.x - EYE.x, h.y - EYE.y);
    vec2 g = q - vec2(-0.015, -0.005); float l = length(g);
    Mat m = mat(dark, 0.08); m.bump = 0.0; m.ink = 0.15;
    vec3 iris = mix(vec3(1.5, 0.80, 0.05), vec3(0.55, 0.14, 0.006), smoothstep(0.02, 0.155, l)) * (1.0 + 0.7 * smoothstep(0.02, -0.12, g.y));
    m.emi = iris * smoothstep(0.172, 0.155, l) * smoothstep(0.070, 0.090, length(g * vec2(1.25, 0.90))) * 0.85;
    vec2 s = vec2(h.x - sign(h.x) * EYE.x + 0.060, h.y - EYE.y - 0.068);
    m.emi += vec3(2.6) * smoothstep(0.048, 0.032, length(s)) + vec3(1.0) * smoothstep(0.024, 0.014, length(s - vec2(0.11, -0.12)));
    return m;
  }
  if (id == 4.0) { Mat m = mat(vec3(0.022, 0.012, 0.012), 0.25); m.bump = 0.0; return m; }
  if (id == 6.0) { Mat m = mat(dark * 0.5, 0.6); m.bump = 0.0; return m; }
  if (id == 5.0) {
    float stripe = smoothstep(0.75, 0.85, sin(p.y * 22.0 + p.x * 3.0)) * step(p.y, -2.0);
    vec3 c = mix(vec3(0.010, 0.20, 0.23), vec3(0.03, 0.36, 0.36), noise(p * 25.0));
    Mat m = mCloth(p, mix(c, vec3(0.75, 0.45, 0.12), stripe)); m.sheen = 0.6; return m;
  }
  return mat(vec3(0.02), 0.9);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  embers(uv, 3.0, 2.6, 0.0050, vec2(0.25, 1.0), vec3(2.6, 0.95, 0.12), 3.0, col, z);
  flakes(uv, 12.0, 1.4, 0.030, 1, vec3(0.65, 0.17, 0.015), vec3(0.30, 0.04, 0.008), 9.0, col, z);
}
