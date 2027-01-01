// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Toadstool Sage: an old mushroom being smiles from under a red cap while spores drift through the night wood.
//@ focus 0.5 0.42 0.34
//@ exposure 1.0
//@ contrast 0.5
//@ vignette 0.8
//@ brush 0.8
//@ inkCol 0.04 0.03 0.02
#define STEPS 190
#define STEPK 0.75

void scene() {
  S.ro = vec3(0.0, -0.46, 8.0); S.ta = vec3(0.0, -0.46, 0.0); S.focal = 2.65; S.far = 30.0;
  S.keyDir = normalize(vec3(-0.55, 0.30, 0.75)); S.keyCol = vec3(1.75, 1.35, 0.95); S.keySoft = 0.16;
  S.rimDir = normalize(vec3(0.75, 0.40, -0.55)); S.rimCol = vec3(0.7, 3.0, 1.6);
  S.skyCol = vec3(0.10, 0.20, 0.18); S.groundCol = vec3(0.08, 0.09, 0.04); S.ao = 0.30;
  S.lp[0] = vec3(1.5, -1.6, 2.0); S.lc[0] = vec3(0.55, 1.1, 0.30); S.lr[0] = 1.6;
  S.lp[1] = vec3(-1.2, -0.3, 2.4); S.lc[1] = vec3(0.65, 0.40, 0.20); S.lr[1] = 1.6;
}
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / -rd.z * 2.65;
  vec3 c = mix(vec3(0.004, 0.018, 0.016), vec3(0.003, 0.009, 0.018), smoothstep(0.0, 0.9, u.y));
  c += vec3(0.020, 0.150, 0.080) * exp(-sq(length((u - vec2(0.0, 0.16)) * vec2(1.0, 1.1))) * 3.6);
  for (int i = 0; i < 2; i++) {
    float k = float(i), x = u.x * (4.6 - 1.4 * k) + 0.3 * sin(u.y * 2.0 + k * 3.0) + 2.3 * k, n = floor(x), f = fract(x) - 0.5;
    float w = 0.08 + 0.13 * hash1(n + 5.0 * k);
    c = mix(c, vec3(0.002, 0.012, 0.010) * (1.0 - 0.4 * k), smoothstep(w + 0.08, w - 0.05, abs(f)) * step(0.3, hash1(n * 3.7 + k)) * 0.9);
  }
  for (int i = 0; i < 3; i++) {
    vec3 v = voronoi2(u * (5.0 + 3.5 * float(i)) + 7.0 * float(i) + 4.0);
    c += mix(vec3(0.10, 0.55, 0.22), vec3(0.55, 0.65, 0.12), fract(v.z * 9.0)) * smoothstep(0.26, 0.17, v.x) * step(0.80, v.z) * 0.40;
  }
  return c;
}
const vec3 EYE = vec3(0.37, -0.13, 0.81);
const float FS = 1.14;  // size of the face
vec3 faceP(vec3 p) { return (p - vec3(0, -0.15, 0)) / FS + vec3(0, -0.15, 0); }
vec3 capP(vec3 p) { p -= vec3(0.0, 0.60, -0.12); p.xy = rot(0.07) * p.xy; p.yz = rot(-0.16) * p.yz; return p / 0.94; }
float capD(vec3 q) {
  float d = ellipsoid(q - vec3(0, 0.0, 0), vec3(1.82, 1.20, 1.55));
  float rr = length(q.xz) / 1.8;
  float cut = -(q.y - 0.06 + 0.24 * rr * rr + 0.025 * sin(atan(q.x, q.z) * 7.0));
  d = smax(d, cut, 0.16);
  return smax(d, -ellipsoid(q - vec3(0, -0.40, 0.0), vec3(1.50, 0.80, 1.28)), 0.09);
}
float spot(vec3 q) {
  vec3 n = normalize(q / vec3(1.82, 1.20, 1.55)); float s = 1.0;
  const vec4 SP[10] = vec4[10](vec4(-0.10, 0.62, 0.78, 0.22), vec4(-0.68, 0.40, 0.60, 0.17), vec4(0.62, 0.55, 0.56, 0.19), vec4(0.36, 0.22, 0.91, 0.11), vec4(-0.42, 0.90, 0.12, 0.20),
    vec4(0.36, 0.92, 0.14, 0.14), vec4(0.94, 0.26, 0.22, 0.16), vec4(-0.94, 0.25, 0.20, 0.13), vec4(-0.36, 0.22, 0.91, 0.09), vec4(0.05, 0.98, -0.15, 0.13));
  for (int i = 0; i < 10; i++) s = min(s, length(n - normalize(SP[i].xyz)) - SP[i].w * (0.88 + 0.28 * noise(n * 9.0)));
  return s;
}
float tuft(vec3 p, vec3 a, vec3 b, vec3 c, float r) { return tube(p, a, b, c, r, 0.015); }
// 1 skin, 2 cap, 3 eye, 4 moss beard, 5 gills, 6 lid/mouth, 7 small shrooms, 8 stems
vec4 map(vec3 p) {
  vec4 r = O(p.z + 40.0, 0.0);
  float bd = box(p - vec3(0, -0.9, 0), vec3(2.8, 3.2, 2.0), 0.0); if (bd > 0.3) return O(bd, 1.0);
  vec3 a = vec3(abs(p.x), p.yz);
  // cap and gills
  vec3 q = capP(p); float sp = spot(q);
  float c = capD(q) - 0.030 * smoothstep(0.015, -0.025, sp);
  r = U(r, O(c * 0.65, 2.0));
  float g = ellipsoid(q - vec3(0, -0.06, 0), vec3(1.62, 0.70, 1.36)); g = max(g, q.y - 0.40); g = max(g, -(q.y - 0.02 + 0.22 * sq(length(q.xz) / 1.8)));
  g += 0.035 * abs(sin(atan(q.x, q.z) * 30.0));
  r = U(r, O(g * 0.6, 5.0));
  vec3 P = p, A = a; p = faceP(p); a = vec3(abs(p.x), p.yz); vec4 fr = vec4(1e3, 0, 0, 0);
  // head: a soft stalk with cheeks, brow and a round nose
  float d = limb(p, vec3(0, 0.55, -0.20), vec3(0, -0.55, 0.0), 0.80, 0.98);
  d = smin(d, ellipsoid(a - vec3(0.45, -0.50, 0.55), vec3(0.40, 0.33, 0.38)), 0.18);
  d = smax(d, -ellipsoid(a - vec3(EYE.x, EYE.y, 1.00), vec3(0.26, 0.21, 0.22)), 0.10);
  d = smin(d, ellipsoid(p - vec3(0, -0.47, 1.02), vec3(0.27, 0.25, 0.26)), 0.06);
  for (int i = 0; i < 3; i++) { float k = float(i); d += 0.040 * smoothstep(0.045, 0.0, abs(p.y - 0.16 - 0.11 * k - 0.05 * cos(p.x * 4.0))) * smoothstep(0.60 - 0.08 * k, 0.2, a.x) * step(0.3, p.z); }
  for (int i = 0; i < 3; i++) { float k = float(i) - 1.0; d += 0.032 * smoothstep(0.038, 0.0, abs((p.y - EYE.y) - k * 0.65 * (a.x - 0.57))) * smoothstep(0.54, 0.62, a.x) * smoothstep(0.90, 0.72, a.x) * step(0.3, p.z); }
  fr = U(fr, O(d * 0.75, 1.0));
  // eyes, heavy lids
  fr = U(fr, O(ellipsoid(a - vec3(EYE.x, EYE.y, 0.76), vec3(0.205, 0.195, 0.16)), 3.0));
  vec3 l = a - vec3(EYE.x, EYE.y, 0.76);
  float lid = ellipsoid(l, vec3(0.235, 0.225, 0.19));
  fr = U(fr, O(max(lid, -(l.y - 0.120 + 1.6 * l.x * l.x)) * 0.8, 1.0));
  fr = U(fr, O(max(lid, l.y + 0.130 - 2.2 * l.x * l.x) * 0.8, 1.0));
  // mossy brows, moustache and beard
  float m = tuft(a, vec3(0.08, 0.20, 0.98), vec3(0.46, 0.34, 1.08), vec3(0.98, -0.12, 0.62), 0.115);
  m = min(m, tuft(a, vec3(0.50, 0.20, 0.98), vec3(0.80, 0.08, 0.90), vec3(1.05, -0.45, 0.55), 0.08));
  m = smin(m, tuft(a, vec3(0.06, -0.70, 1.06), vec3(0.55, -0.70, 1.12), vec3(0.98, -1.18, 0.62), 0.20), 0.04);
  float bb = 1e3;
  for (int i = 0; i < 5; i++) { float k = float(i); bb = smin(bb, tuft(a, vec3(0.17 * k, -0.90 + 0.065 * k * k * 0.6, 0.86 - 0.08 * k), vec3(0.22 * k, -1.50 + 0.04 * k * k, 1.08 - 0.09 * k), vec3(0.19 * k + 0.05 * sin(k * 5.0), -2.35 + 0.085 * k * k, 0.80 - 0.07 * k), 0.30 - 0.018 * k), 0.07); }
  m = min(m, bb);
  if (m < 0.2) m += 0.060 * (strands(p, vec3(p.x * 0.5, -1.0, 0.0), 13.0) - 0.5) + 0.025 * (noise(p * 17.0) - 0.5);
  fr = U(fr, O(m * 0.7, 4.0));
  fr = U(fr, O(tube(a, vec3(0.0, -0.87, 1.25), vec3(0.17, -0.89, 1.27), vec3(0.32, -0.74, 1.17), 0.045, 0.016), 6.0));
  r = U(r, vec4(fr.x * FS, fr.yzw)); p = P; a = A;
  // body
  float b = limb(p, vec3(0, -1.0, -0.15), vec3(0, -3.6, -0.3), 0.85, 1.55);
  b = smin(b, limb(a, vec3(0.6, -1.7, -0.25), vec3(1.55, -2.9, -0.2), 0.40, 0.48), 0.3);
  r = U(r, O((b + 0.03 * sin(p.x * 11.0 + sin(p.y * 3.0))) * 0.8, 8.0));
  // little toadstools on the shoulder and by the side
  for (int i = 0; i < 4; i++) {
    float k = float(i); vec3 o = i == 0 ? vec3(1.20, -2.05, 0.35) : i == 1 ? vec3(1.50, -2.25, 0.25) : i == 2 ? vec3(-1.35, -2.25, 0.35) : vec3(0.95, -2.10, 0.60);
    float s = i == 0 ? 0.32 : i == 2 ? 0.27 : 0.18; vec3 e = p - o;
    r = U(r, O(limb(e, vec3(-0.08 * sign(o.x), -0.45, -0.1), vec3(0), s * 0.30, s * 0.24), 1.0));
    float cp = max(ellipsoid(e, vec3(s, s * 0.80, s)), -e.y - 0.02);
    r = U(r, O(cp, 7.0));
  }
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 1.0) return 0.014 * ridged(p * vec3(6.0, 3.0, 6.0), 3) + 0.004 * fbm(p * 30.0, 2);
  if (id == 2.0) return 0.012 * fbm(p * 14.0, 4);
  if (id == 4.0) return 0.045 * strands(p, vec3(p.x * 0.5, -1.0, 0.0), 30.0) + 0.02 * noise(p * 40.0);
  if (id == 8.0) return 0.03 * leaves(p, 6.0);
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 P = p; p = faceP(p); vec3 a = vec3(abs(p.x), p.yz);
  vec3 cream = vec3(0.70, 0.50, 0.30), dark = vec3(0.030, 0.014, 0.008);
  if (id == 1.0) {
    vec3 c = cream * (0.85 + 0.30 * fbm(p * 5.0, 3));
    c = mix(c, vec3(0.75, 0.20, 0.10), 0.75 * smoothstep(0.36, 0.05, length(vec2(a.x - 0.57, (p.y + 0.47) * 1.5))) * step(0.3, p.z));
    c = mix(c, vec3(0.66, 0.17, 0.09), 0.8 * smoothstep(0.30, 0.05, length(p - vec3(0, -0.52, 1.18))));
    Mat m = mSkin(c); m.sss = 0.7; return m;
  }
  if (id == 2.0) {
    vec3 q = capP(P); float s = spot(q);
    vec3 red = mix(vec3(0.30, 0.004, 0.003), vec3(0.68, 0.035, 0.008), smoothstep(-0.1, 1.1, q.y) * (0.7 + 0.6 * noise(q * 4.0)));
    vec3 c = mix(red, vec3(0.88, 0.76, 0.50), smoothstep(0.012, -0.012, s));
    if (dot(q / vec3(2.25, 0.64, 1.9), vec3(0)) == 0.0 && length((q - vec3(0, -0.40, 0.0)) / vec3(1.50, 0.80, 1.28)) < 1.06) c = vec3(0.55, 0.36, 0.20);
    Mat m = mat(c, 0.38); m.sss = 0.5; m.ink = 0.5; return m;
  }
  if (id == 5.0) {
    vec3 q = capP(P); float s = abs(sin(atan(q.x, q.z) * 30.0));
    Mat m = mat(mix(vec3(0.16, 0.08, 0.04), vec3(0.62, 0.42, 0.24), smoothstep(0.1, 0.8, s)), 0.8); m.sss = 0.8; m.emi = vec3(0.020, 0.012, 0.004) * s; return m;
  }
  if (id == 3.0) {
    vec2 q = vec2(a.x - EYE.x + 0.015, p.y - EYE.y + 0.012); float l = length(q);
    Mat m = mat(mix(vec3(0.55, 0.45, 0.33), dark * 0.5, smoothstep(0.160, 0.145, l)), 0.06); m.bump = 0.0; m.ink = 0.15;
    m.emi = vec3(0.50, 0.20, 0.025) * smoothstep(0.140, 0.115, l) * smoothstep(0.055, 0.095, l) * smoothstep(0.05, -0.09, q.y) * 1.4;
    vec2 s = vec2(p.x - sign(p.x) * EYE.x + 0.048, p.y - EYE.y - 0.038);
    m.emi += vec3(2.6) * smoothstep(0.042, 0.028, length(s)) + vec3(0.9) * smoothstep(0.022, 0.012, length(s - vec2(0.085, -0.09)));
    return m;
  }
  if (id == 4.0) {
    float t = noise(p * 6.0) * 0.6 + noise(p * 17.0) * 0.4;
    vec3 c = mix(vec3(0.030, 0.075, 0.018), vec3(0.22, 0.31, 0.085), smoothstep(0.25, 0.80, t));
    c = mix(c, vec3(0.55, 0.58, 0.40), 0.65 * smoothstep(-0.5, 0.15, p.y));
    Mat m = mat(c, 0.9); m.sheen = 1.0; m.sss = 0.6; m.ink = 0.5; return m;
  }
  if (id == 7.0) { Mat m = mat(mix(vec3(0.9, 0.42, 0.05), vec3(1.0, 0.75, 0.35), smoothstep(0.62, 0.75, noise(P * 14.0))), 0.4); m.emi = m.col * 0.35; m.sss = 0.8; return m; }
  if (id == 8.0) { Mat m = mat(mix(vec3(0.012, 0.030, 0.012), vec3(0.06, 0.13, 0.03), noise(p * 7.0)), 0.9); m.sheen = 0.7; return m; }
  if (id == 6.0) { Mat m = mat(vec3(0.050, 0.010, 0.008), 0.7); m.bump = 0.0; return m; }
  return mat(dark, 0.6);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, vec3(1.2, -2.0, 0.7), 0.5, vec3(0.10, 0.06, 0.01));
  embers(uv, 5.0, 3.0, 0.0050, vec2(0.15, 1.0), vec3(0.8, 2.2, 0.7), 4.0, col, z);
}
