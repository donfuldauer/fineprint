// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Gilded Masque: a ball guest in a golden half mask and crimson plumes watches from under the chandeliers.
//@ focus 0.5 0.42 0.34
//@ exposure 1.0
//@ contrast 0.5
//@ vignette 0.8
//@ brush 0.75
//@ inkCol 0.09 0.02 0.03
#define STEPS 200
#define STEPK 0.75

// 1 world unit is about 1 uv unit at z = 0.
void scene() {
  S.ro = vec3(0, 0.045, 4); S.ta = vec3(0, 0.045, 0); S.focal = 4.0; S.far = 20.0;
  S.keyDir = normalize(vec3(-0.55, 0.40, 0.74)); S.keyCol = vec3(2.2, 1.65, 1.2); S.keySoft = 0.16;
  S.rimDir = normalize(vec3(0.75, 0.35, -0.55)); S.rimCol = vec3(3.2, 1.3, 0.45);
  S.skyCol = vec3(0.17, 0.09, 0.13); S.groundCol = vec3(0.14, 0.05, 0.03); S.ao = 0.07;
  S.lp[0] = vec3(-0.75, 0.25, -0.20); S.lc[0] = vec3(2.2, 0.55, 0.35); S.lr[0] = 0.5;
  S.lp[1] = vec3(0.10, -0.45, 0.85); S.lc[1] = vec3(0.55, 0.30, 0.16); S.lr[1] = 0.45;
}
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / -rd.z * 4.0;
  float g = length((u - vec2(0.0, 0.18)) * vec2(1.0, 0.85));
  vec3 c = mix(vec3(0.20, 0.070, 0.045), vec3(0.022, 0.004, 0.028), smoothstep(0.08, 0.66, g));
  // curtain folds and out of focus candles
  c *= 0.80 + 0.28 * sin(u.x * 17.0 + 2.0 * sin(u.x * 5.0)) * smoothstep(0.35, 0.7, abs(u.x));
  for (int i = 0; i < 38; i++) {
    float f = float(i); vec2 o = vec2(-0.85 + 1.7 * hash1(f + 3.0), -0.30 + 1.25 * hash1(f + 71.0));
    float R = 0.022 + 0.045 * hash1(f + 19.0), l = length(u - o);
    vec3 k = mix(vec3(1.0, 0.55, 0.16), vec3(0.85, 0.20, 0.08), hash1(f + 5.0));
    c += k * (0.08 + 0.34 * sq(hash1(f + 29.0))) * smoothstep(R, R * 0.8, l) * (0.7 + 0.3 * smoothstep(R * 0.5, R * 0.85, l)) * smoothstep(0.28, 0.55, length(o - vec2(0, 0.15)));
  }
  return c;
}
const vec3 HC = vec3(0.0, 0.13, 0.02);
const float HS = 0.265;
const vec3 FACE = vec3(-0.16, -0.03, 1.0);
vec3 head(vec3 p) { return toLocal(p, HC, FACE, vec3(0.06, 1, 0)) / HS; }
float maskCut(vec3 h) { float x = abs(h.x); return -0.235 - 0.03 * sat(x * 3.0) + 0.13 * smoothstep(0.17, 0.0, x) * 0.0 + 0.08 * smoothstep(0.45, 0.9, x); }
float lips(vec3 h) { // shape of the painted lips on the face
  float x = abs(h.x), y = h.y + 0.590;
  float top = 0.075 * (1.0 - sq(x / 0.245)) - 0.028 * exp(-x * x * 220.0), bot = -0.105 * (1.0 - sq(x / 0.245));
  return max(max(y - top, bot - y), x - 0.245);
}
// A feather facing the viewer: a soft blade with barbs that sweep toward the tip. y is 0 on the quill, 1 at the edge.
vec2 plume(vec3 p, vec3 a, vec3 b, vec3 c, float w) {
  vec2 h = bezier(p, a, b, c); float t = h.y; if (h.x > w * 2.0) return vec2(h.x - w * 1.3, 0);
  vec3 T = normalize(mix(b - a, c - b, t) + 1e-5), sd = normalize(cross(T, vec3(0, 0, 1))), nm = cross(sd, T), q = p - mix(mix(a, b, t), mix(b, c, t), t);
  float x = abs(dot(q, sd)), z = dot(q, nm) + 0.9 * x * x / w;
  float W = w * pow(sat(sin(PI * pow(t, 0.80))), 0.55) + 0.004;
  float u = (t * length(c - a) - x * 1.1) * 40.0 + (dot(q, sd) > 0.0 ? 0.0 : 0.5), tuft = floor(u);
  W *= 1.0 - (0.22 + 0.45 * hash1(tuft + a.x * 91.0)) * fract(u) * smoothstep(0.05, 0.35, t) + 0.14 * sin(t * 23.0 + a.x * 40.0);
  float e = x - W, end = (t > 0.995 || t < 0.005) ? h.x - 0.012 : 0.0;
  return vec2(max(max(e, abs(z) - 0.007), end) * 0.55, x / W);
}
// 1 skin, 2 mask, 3 eye, 4 hair, 5 lace, 6 gown, 7 gold, 8 red plume, 9 gold plume, 10 gem, 11 lash
vec4 map(vec3 p) {
  vec4 r = O(1e3, 0.0);
  float bd = length((p - vec3(0, -0.15, 0)) * vec3(0.95, 0.92, 1)) - 1.0; if (bd > 0.2) return O(bd, 1.0);
  vec3 h = head(p), ha = vec3(abs(h.x), h.yz);
  // face and neck
  float fc = face(h);
  fc = smin(fc, limb(ha, vec3(0.58, -0.38, 0.22), vec3(0.10, -0.94, 0.62), 0.12, 0.10), 0.13);
  fc = smin(fc, ellipsoid(h - vec3(0, -0.585, 0.80), vec3(0.20, 0.085, 0.10)), 0.06);
  fc = smax(fc, -tube(ha, vec3(0, -0.590, 0.93), vec3(0.11, -0.580, 0.93), vec3(0.23, -0.575, 0.82), 0.016, 0.008), 0.02);
  float nk = limb(p, vec3(0, -0.40, -0.05), HC + vec3(0, -0.10, -0.03), 0.095, 0.085);
  nk = smin(nk, ellipsoid(p - vec3(0, -0.43, -0.06), vec3(0.30, 0.13, 0.15)), 0.10);
  r = O(smin(fc * HS, nk, 0.03) * 0.9, 1.0);
  // half mask
  float m = max(fc - 0.065, maskCut(h) - h.y); m = max(m, h.y - 0.60 - 0.18 * ha.x * ha.x); m = max(m, 0.16 - h.z);
  float hole = ellipsoid(ha - vec3(0.345, 0.070, 0.92), vec3(0.232, 0.104, 0.52));
  m = max(m, -hole);
  m = smin(m, tube(ha, vec3(0.08, 0.20, 1.01), vec3(0.42, 0.36, 0.94), vec3(0.80, 0.24, 0.57), 0.040, 0.032), 0.05);
  m = smin(m, limb(ha, vec3(0.72, 0.28, 0.52), vec3(1.10, 0.68, 0.24), 0.14, 0.012), 0.08);
  r = U(r, O(m * HS * 0.8, 2.0));
  r = U(r, O(ellipsoid(ha - vec3(0.340, 0.060, 0.690), vec3(0.235, 0.150, 0.185)) * HS, 3.0));
  float lash = tube(ha, vec3(0.135, 0.065, 0.960), vec3(0.355, 0.200, 1.000), vec3(0.640, 0.150, 0.800), 0.030, 0.018);
  r = U(r, O(lash * HS, 11.0));
  vec3 gm = h - vec3(0, 0.40, 1.04); r = U(r, O(gem(gm, vec3(0.085, 0.13, 0.060), 4.0) * HS, 10.0));
  r = U(r, O(torus((gm - vec3(0, 0, -0.025)).xzy * vec3(1, 1, 0.68), 0.100, 0.028) * HS * 0.7, 7.0));
  // hair: high dark updo and two curls
  float hr = ellipsoid(h - vec3(0, 0.40, -0.30), vec3(0.93, 0.93, 0.92));
  hr = smin(hr, ball(h - vec3(0, 1.10, -0.35), 0.52), 0.25);
  hr = smin(hr, ball(ha - vec3(0.62, -0.25, -0.45), 0.42), 0.25);
  hr = max(hr, -ellipsoid(h - vec3(0, -0.28, 0.75), vec3(0.80, 1.00, 0.80)));
  hr = smin(hr, ellipsoid(ha - vec3(0.72, 0.28, -0.22), vec3(0.34, 0.62, 0.45)), 0.18);
  for (int i = 0; i < 2; i++) {
    float s = i == 0 ? -1.0 : 1.0; vec3 q = h - vec3(s * 0.93, -0.55, 0.16);
    float t = sat(0.5 - q.y / 1.40); q.x -= 0.11 * sin(t * 13.0) * (0.3 + t); q.z -= 0.09 * cos(t * 13.0) * t;
    hr = min(hr, limb(q, vec3(-s * 0.10, 0.75, 0), vec3(s * 0.04, -0.68, 0), 0.14, 0.035) * 0.75);
  }
  r = U(r, O(hr * HS * 0.8, 4.0));
  // plumes: tall crimson ostrich feathers that curl outward, slim gold ones in front
  for (int i = 0; i < 13; i++) {
    bool front = i < 6;
    float k = front ? float(i) - 2.5 : float(i - 6) - 3.0, an = k * (front ? 0.37 : 0.315) + (front ? 0.0 : 0.04), s_ = k < 0.0 ? -1.0 : 1.0;
    vec3 o = HC + vec3(k * 0.040, 0.18, front ? -0.05 : -0.15 - 0.014 * mod(float(i), 2.0));
    float L = front ? 0.30 - 0.008 * abs(k) : 0.57 - 0.022 * abs(k) - 0.035 * mod(float(i), 2.0);
    vec3 dir = vec3(sin(an), cos(an), 0), side = vec3(cos(an), -sin(an), 0) * s_;
    float curl = front ? 0.035 : 0.13;
    vec3 b = o + dir * L * 0.92 - side * curl * 0.35, c = o + dir * L * 0.90 + side * curl + vec3(0, -0.35 * curl, 0.06);
    r = U(r, O(plume(p, o, b, c, front ? 0.040 : 0.078).x - 0.002, front ? 9.0 : 8.0));
    r = U(r, O(tube(p, o + vec3(0, 0, 0.010), b + vec3(0, 0, 0.010), c + vec3(0, 0, 0.008), 0.0050, 0.0012), 7.0));
  }
  // high lace collar: a scalloped fan behind the neck
  { vec3 q = p - vec3(0.0, -0.30, -0.20); q.z += 0.30 * q.x * q.x - 0.10 * q.y;
    float l = length(q.xy * vec2(1.0, 1.08)), an = atan(q.x, q.y);
    float sc = abs(sin(an * 16.0)); float R = 0.48 + 0.028 * sc;
    float d = max(l - R, max(abs(q.z) - 0.007, max(-q.y - 0.16 + 0.25 * abs(q.x), 0.12 - l)));
    // pierced pattern
    float id = floor(an / 0.1963 + 0.5), a2 = an - id * 0.1963;
    float holes = length(vec2(a2 * l, (l - 0.420) * 0.65)) - 0.024;
    float holes2 = length(vec2((abs(a2) - 0.098) * l, l - 0.335)) - 0.020;
    d = max(d, -min(holes, holes2));
    float rib = max(min(abs(a2 - 0.098 * sign(a2)) * l - 0.004, min(abs(l - 0.375) - 0.005, abs(l - 0.465) - 0.005)), max(l - R, max(abs(q.z + 0.008) - 0.005, max(-q.y - 0.14 + 0.25 * abs(q.x), 0.14 - l))));
    r = U(r, O(min(d, rib) * 0.7, 5.0)); }
  // gown, shoulders, necklace
  vec3 a = vec3(abs(p.x), p.yz);
  float g = ellipsoid(p - vec3(0, -0.88, -0.12), vec3(0.34, 0.46, 0.23));
  g = smin(g, ellipsoid(a - vec3(0.35, -0.61, -0.12), vec3(0.24, 0.20, 0.20)), 0.10);
  g = smin(g, limb(a, vec3(0.45, -0.66, -0.12), vec3(0.52, -1.25, -0.06), 0.095, 0.085), 0.06);
  g = smin(g, limb(p, vec3(0, -1.0, -0.12), vec3(0, -1.40, -0.12), 0.27, 0.36), 0.10);
  float neckline = p.y + 0.47 - 0.17 * smoothstep(0.02, 0.28, a.x);
  g = smax(g, neckline - 0.09 * step(0.30, a.x), 0.012);
  r = U(r, O(g * 0.9, 6.0));
  float trim = length(vec2(g, neckline - 0.09 * step(0.30, a.x) + 0.006)) - 0.017; r = U(r, O(max(trim, a.x - 0.29) * 0.7, 7.0));
  float bust = ellipsoid(p - vec3(0, -0.56, -0.09), vec3(0.28, 0.17, 0.17)); r = U(r, O(max(bust, -neckline - 0.02), 1.0));
  vec3 nc = p - vec3(0, -0.325, -0.035); nc.y -= 0.75 * nc.z; r = U(r, O(torus(nc, 0.112, 0.012) * 0.8, 7.0));
  vec3 pd = p - vec3(0, -0.425, 0.120); r = U(r, O(gem(pd, vec3(0.035, 0.050, 0.025), 7.0), 10.0)); r = U(r, O(torus(pd.xzy * vec3(1, 1, 0.72), 0.040, 0.009) * 0.7, 7.0));
  // earrings
  vec3 er = vec3(abs(p.x - HC.x), p.y, p.z) - vec3(0.232, -0.035, 0.03); r = U(r, O(min(ball(er, 0.020), ellipsoid(er + vec3(0, 0.065, 0), vec3(0.022, 0.038, 0.022))), 7.0));
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 2.0) { vec3 h = head(p); vec2 u = vec2(abs(h.x), h.y - 0.25); float v = sin(length(u - vec2(0.42, 0.10)) * 26.0 + 3.0 * sin(atan(u.y - 0.1, u.x - 0.42) * 4.0)); return 0.0015 * smoothstep(0.65, 0.95, v) * smoothstep(0.22, 0.34, length((u - vec2(0.35, -0.18)) * vec2(1.0, 1.7))); }
  if (id == 4.0) return 0.010 * strands(p, vec3(0.25, 1.0, 0.0), 45.0);
  if (id == 6.0) { vec2 u = warp2(p.xy * 16.0, 1.0, 0.3); float v = abs(sin(u.x * 2.2) * cos(u.y * 1.7) + 0.4 * sin(u.x * 4.4 + u.y * 3.0)); return 0.004 * smoothstep(0.12, 0.03, abs(v - 0.45)) + 0.003 * fbm(p * 30.0, 3); }
  if (id == 8.0 || id == 9.0) return 0.006 * strands(p, vec3(p.x - HC.x, p.y - 0.15, 0.0), 70.0);
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = head(p);
  if (id == 1.0) {
    Mat m = mSkin(vec3(0.250, 0.105, 0.052)); m.rough = 0.55; m.bump = 0.0; m.ink = 0.35;
    if (h.z > 0.4 && h.y > -0.9) {
      float l = lips(h); m.col = mix(m.col, vec3(0.135, 0.003, 0.016) * (h.y > -0.585 ? 0.75 : 1.25), smoothstep(0.012, -0.008, l)); if (l < 0.0) { m.rough = 0.25; m.ink = 0.7; }
      m.col = mix(m.col, vec3(0.018, 0.002, 0.004), smoothstep(0.016, 0.006, abs(h.y + 0.588 - 0.02 * sq(h.x / 0.23))) * step(abs(h.x), 0.23));
      m.col = mix(m.col, vec3(0.33, 0.075, 0.040), 0.4 * smoothstep(0.26, 0.05, length(vec2(abs(h.x) - 0.47, h.y + 0.30))));
    }
    return m;
  }
  if (id == 2.0) { Mat m = mGold(p); m.col = vec3(0.92, 0.57, 0.18); m.rough = 0.26; m.bump = 1.0; m.emi = vec3(0.045, 0.022, 0.003);
    float rim = ellipsoid(vec3(abs(h.x), h.yz) - vec3(0.345, 0.070, 0.92), vec3(0.232, 0.104, 0.52)); m.col = mix(m.col, vec3(0.06, 0.020, 0.010), smoothstep(0.035, 0.015, rim)); return m; }
  if (id == 3.0) {
    float s = h.x < 0.0 ? -1.0 : 1.0; vec2 e = vec2(h.x - s * 0.335, h.y - 0.060);
    float r = length(e);
    vec3 c = vec3(0.55, 0.47, 0.42);
    c = mix(c, mix(vec3(0.50, 0.23, 0.035), vec3(0.085, 0.030, 0.008), smoothstep(0.035, 0.092, r)), smoothstep(0.098, 0.088, r));
    c = mix(c, vec3(0.004), smoothstep(0.046, 0.038, r));
    Mat m = mat(c, 0.08); m.bump = 0.0; m.ink = 0.25;
    m.emi = c * 0.14 + vec3(2.6) * smoothstep(0.030, 0.018, length(e - vec2(-0.040, 0.034))) + vec3(0.25, 0.14, 0.03) * smoothstep(0.075, 0.055, r) * smoothstep(0.0, -0.06, e.y);
    return m;
  }
  if (id == 4.0) { Mat m = mFur(p, vec3(0.008, 0.004, 0.004), vec3(0.045, 0.018, 0.012)); m.rough = 0.4; m.sheen = 0.5; return m; }
  if (id == 5.0) { Mat m = mCloth(p, vec3(0.46, 0.33, 0.22)); m.sss = 0.8; m.emi = vec3(0.010, 0.005, 0.002); return m; }
  if (id == 6.0) { Mat m = mCloth(p, vec3(0.105, 0.003, 0.016)); m.rough = 0.8; m.sheen = 1.1; vec2 u = warp2(p.xy * 16.0, 1.0, 0.3); float v = abs(sin(u.x * 2.2) * cos(u.y * 1.7) + 0.4 * sin(u.x * 4.4 + u.y * 3.0)); m.col = mix(m.col, vec3(0.23, 0.075, 0.018), smoothstep(0.07, 0.03, abs(v - 0.45)) * 0.7); return m; }
  if (id == 7.0) { Mat m = mGold(p); m.emi = vec3(0.03, 0.015, 0.002); return m; }
  if (id == 8.0 || id == 9.0) {
    vec2 u = p.xy - HC.xy - vec2(0, 0.10); float l = length(u), an = atan(u.x, u.y);
    float st = noise2(vec2(an * 55.0, l * 7.0));
    vec3 c = id == 8.0 ? mix(vec3(0.10, 0.000, 0.012), vec3(0.62, 0.012, 0.040), smoothstep(0.22, 0.58, l)) : mix(vec3(0.30, 0.10, 0.008), vec3(0.95, 0.55, 0.07), smoothstep(0.15, 0.45, l));
    Mat m = mCloth(p, c * (0.45 + 1.1 * st)); m.rough = 0.55; m.sss = 0.8; m.sheen = 0.9; m.ink = 0.5; m.emi = c * 0.06; return m; }
  if (id == 10.0) { Mat m = mCrystal(vec3(0.20, 0.004, 0.015), vec3(0.75, 0.04, 0.08)); m.emi = vec3(0.35, 0.006, 0.025); return m; }
  return mat(vec3(0.010, 0.004, 0.004), 0.4);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  embers(uv, 12.0, 2.0, 0.003, vec2(0.15, 1.0), vec3(1.4, 0.75, 0.2), 2.0, col, z);
}
