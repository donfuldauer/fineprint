// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Dune Strider: a desert traveller wrapped to the eyes, brass goggles pushed up, before a huge low sun.
//@ focus 0.5 0.42 0.38
//@ exposure 1.0
//@ contrast 0.55
//@ vignette 0.75
//@ bloom 0.7
//@ inkCol 0.09 0.03 0.04
#define STEPS 200
#define STEPK 0.75

void scene() {
  S.ro = vec3(0.0, -0.35, 14.0); S.ta = vec3(0.0, -0.56, 0.0); S.focal = 4.0; S.far = 60.0;
  S.keyDir = normalize(vec3(-0.60, 0.45, 0.66)); S.keyCol = vec3(2.2, 1.65, 1.20); S.keySoft = 0.12;
  S.rimDir = normalize(vec3(0.70, 0.35, -0.62)); S.rimCol = vec3(4.6, 1.7, 0.35);
  S.skyCol = vec3(0.13, 0.12, 0.30); S.groundCol = vec3(0.24, 0.09, 0.03); S.ao = 0.40; S.fogCol = vec3(0.30, 0.09, 0.04); S.fog = 0.002;
  S.lp[0] = vec3(2.6, 0.4, 1.4); S.lc[0] = vec3(0.9, 0.35, 0.10); S.lr[0] = 1.6;
}
const vec2 SUN = vec2(0.012, 0.062);
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / -rd.z;
  vec3 c = mix(vec3(0.62, 0.17, 0.030), vec3(0.30, 0.035, 0.055), smoothstep(-0.04, 0.09, u.y)); c = mix(c, vec3(0.030, 0.016, 0.095), smoothstep(0.07, 0.23, u.y));
  float l = length(u - SUN);
  float band = 1.0 - 0.35 * smoothstep(0.55, 0.75, noise2(vec2(u.x * 14.0, u.y * 110.0))) * smoothstep(0.08, 0.0, u.y - SUN.y + 0.03);
  c = mix(c, mix(vec3(1.35, 0.36, 0.03), vec3(1.50, 0.88, 0.22), smoothstep(-0.09, 0.09, u.y - SUN.y)) * band, smoothstep(0.108, 0.104, l));
  c += vec3(0.55, 0.20, 0.03) * exp(-max(l - 0.105, 0.0) * 22.0);
  // three ranges of dunes, each with a lit flank and a shaded one
  for (int i = 0; i < 3; i++) {
    float k = float(i), x = u.x * (11.0 - 2.0 * k) + 3.7 * k;
    float h = -0.028 - 0.042 * k + (0.030 + 0.006 * k) * (sin(x * 1.7) * 0.6 + sin(x * 0.8 + 2.0) * 0.7);
    if (u.y < h) { float face = smoothstep(-0.2, 0.2, cos(x * 1.7 + (h - u.y) * 30.0));
      c = mix(mix(vec3(0.26, 0.060, 0.035), vec3(0.55, 0.17, 0.035), face), mix(vec3(0.060, 0.016, 0.040), vec3(0.22, 0.065, 0.028), face), k * 0.5);
      c += vec3(0.6, 0.22, 0.04) * smoothstep(0.004, 0.0, h - u.y) * (1.0 - 0.3 * k); c *= 1.0 - 0.35 * smoothstep(0.0, 0.08, h - u.y); }
  }
  return c;
}
const vec3 EC = vec3(0.36, 0.05, 0.62);
vec3 HD(vec3 p) { p.xz = rot(-0.14) * p.xz; p.xy = rot(-0.05) * p.xy; return p; }
float headD(vec3 p) {
  vec3 q = vec3(abs(p.x), p.yz);
  float d = ellipsoid(p - vec3(0, 0.22, -0.08), vec3(0.85, 0.95, 0.98));
  d = smin(d, ellipsoid(p - vec3(0, -0.40, 0.18), vec3(0.56, 0.68, 0.66)), 0.40);
  d = smin(d, limb(q, vec3(0.08, 0.28, 0.86), vec3(0.58, 0.29, 0.66), 0.09, 0.07), 0.12);
  d = smax(d, -ellipsoid(q - vec3(0.37, 0.05, 0.99), vec3(0.30, 0.200, 0.28)), 0.07);
  d = smin(d, limb(p, vec3(0, 0.14, 0.86), vec3(0, -0.28, 1.04), 0.055, 0.09), 0.12);
  return d;
}
// flat ribbon of cloth along a curve, half width w, that twists
vec2 ribbon(vec3 p, vec3 a, vec3 b, vec3 c, float w, float tw) {
  vec2 h = bezier(p, a, b, c); float t = h.y; vec3 q = p - mix(mix(a, b, t), mix(b, c, t), t), T = normalize(mix(b - a, c - b, t)), N = normalize(cross(T, vec3(0, 0, 1))), M = cross(T, N);
  float an = tw * t, x = dot(q, N) * cos(an) + dot(q, M) * sin(an), y = -dot(q, N) * sin(an) + dot(q, M) * cos(an);
  y += 0.07 * sin(x * 14.0 + t * 5.0) * smoothstep(0.0, 0.3, t);
  float W = w * mix(0.55, 1.15, t), d = length(vec3(max(abs(x) - W, 0.0), y, dot(q, T))) - 0.035; return vec2(d * 0.65, t);
}
// 1 skin, 2 eye, 3 lash, 4 sand cloth, 5 indigo cloth, 6 brass, 7 lens, 8 leather, 9 tassel bead
vec4 map(vec3 p) {
  vec4 r = O(length(p - vec3(0.6, -1.0, -0.5)) - 5.0, 1.0); if (r.x > 0.3) return r;
  vec3 h = HD(p), q = vec3(abs(h.x), h.yz);
  r = O(headD(h) * 0.9, 1.0);
  r = U(r, O(ball(q - EC, 0.265), 2.0));
  r = SU(r, O(tube(q, vec3(0.08, 0.02, 0.87), vec3(0.36, 0.338, 0.990), vec3(0.66, 0.11, 0.74), 0.030, 0.026), 1.0), 0.04);
  r = SU(r, O(tube(q, vec3(0.10, 0.01, 0.86), vec3(0.36, -0.150, 0.960), vec3(0.63, 0.09, 0.75), 0.026, 0.028), 1.0), 0.04);
  r = U(r, O(tube(q, vec3(0.11, 0.015, 0.91), vec3(0.36, 0.290, 1.022), vec3(0.70, 0.14, 0.76), 0.022, 0.020), 3.0));
  r = U(r, O(tube(q, vec3(0.12, 0.39, 0.96), vec3(0.42, 0.49, 1.01), vec3(0.74, 0.34, 0.74), 0.034, 0.012), 3.0));
  // the wrap: crown and veil, cut open around the eyes
  { float slit = ellipsoid(h - vec3(0, 0.11, 1.15), vec3(0.83, 0.420, 0.72));
    float cr = ellipsoid(h - vec3(0, 0.34, -0.14), vec3(1.01, 1.04, 1.12));
    float veil = ellipsoid(h - vec3(0, -0.48, 0.16), vec3(0.86, 0.82, 1.00)); veil = smin(veil, ellipsoid(h - vec3(0, -1.0, 0.22), vec3(0.62, 0.75, 0.70)), 0.3);
    r = U(r, O(max(cr, -slit) * 0.9, 4.0)); r = U(r, O(max(veil, -slit) * 0.9, 5.0));
    r = U(r, O(tube(q, vec3(-0.02, 0.58, 1.00), vec3(0.55, 0.62, 1.00), vec3(0.99, 0.08, 0.34), 0.095, 0.085), 4.0));
    r = U(r, O(tube(h, vec3(-0.94, 0.06, 0.38), vec3(-0.30, -0.46, 1.38), vec3(0.96, 0.02, 0.36), 0.10, 0.09), 5.0));
    r = U(r, O(tube(h, vec3(-0.90, -0.30, 0.36), vec3(0.00, -0.95, 1.45), vec3(0.88, -0.22, 0.38), 0.11, 0.10), 5.0));
    r = U(r, O(tube(h, vec3(-0.80, -0.52, 0.45), vec3(0.15, -1.40, 1.30), vec3(0.86, -0.50, 0.34), 0.11, 0.09), 4.0));
    // wound turban: tilted rolls
    for (int i = 0; i < 5; i++) { float k = float(i), s = i % 2 == 0 ? 1.0 : -1.0; vec3 c = h - vec3(0.02 * s, 0.86 + 0.135 * k, -0.18 - 0.03 * k); c.xy = rot(0.17 * s * (1.0 - 0.1 * k)) * c.xy; c.yz = rot(-0.16) * c.yz;
      float R = 0.93 - 0.028 * k - 0.030 * k * k; float d = length(vec2(length(c.xz * vec2(1.0, 0.92)) - R, c.y)) - 0.150; r = U(r, O(d * 0.9, (i == 1 || i == 3) ? 5.0 : 4.0)); }
    r = U(r, O(ellipsoid(h - vec3(0, 1.38, -0.28), vec3(0.62, 0.32, 0.62)), 4.0));
  }
  // goggles
  { float y = h.y - 0.94 - 0.02 * h.x; vec2 e = vec2(h.x / 1.08, (h.z + 0.14) / 1.22); float strap = max(abs(length(e) - 1.0) * 1.08 - 0.035, abs(y) - 0.085) - 0.012; r = U(r, O(strap * 0.8, 8.0));
    vec3 g = vec3(abs(h.x) - 0.37, h.y - 0.96, h.z - 1.06); g.xz = rot(0.30) * g.xz; g.yz = rot(0.22) * g.yz;
    float cup = cyl(g.xzy, 0.285, 0.13, 0.04); cup = max(cup, -cyl((g - vec3(0, 0, 0.13)).xzy, 0.20, 0.08, 0.01));
    r = U(r, O(min(cup, torus((g - vec3(0, 0, 0.13)).xzy, 0.235, 0.055)), 6.0)); r = U(r, O(ellipsoid(g - vec3(0, 0, 0.045), vec3(0.215, 0.215, 0.085)), 7.0));
    r = U(r, O(limb(h, vec3(-0.12, 0.97, 1.19), vec3(0.12, 0.97, 1.19), 0.045, 0.045), 6.0)); }
  // neck wraps and cloak
  for (int i = 0; i < 3; i++) { float k = float(i), s = i == 1 ? -1.0 : 1.0; vec3 c = p - vec3(0, -1.32 - 0.30 * k, -0.10); c.xy = rot(0.15 * s) * c.xy; c.yz = rot(0.26) * c.yz; r = SU(r, O((length(vec2(length(c.xz) - 0.64 - 0.15 * k, c.y)) - 0.22) * 0.9, i == 1 ? 5.0 : 4.0), 0.05); }
  { vec3 m = vec3(abs(p.x), p.yz); float d = limb(m, vec3(0.15, -2.15, -0.40), vec3(1.55, -2.80, -0.45), 0.55, 0.52); d = smin(d, ellipsoid(p - vec3(0, -3.15, -0.40), vec3(1.55, 1.30, 0.90)), 0.4); d += 0.085 * sin(7.0 * p.x + 3.5 * p.y + 2.0 * sin(p.y * 2.0)) * smoothstep(-1.9, -2.6, p.y); r = SU(r, O(d * 0.75, 4.0), 0.08);
    d = ribbon(p, vec3(-1.30, -1.85, 0.20), vec3(0.0, -2.55, 0.92), vec3(1.00, -4.20, 0.55), 0.34, 0.6).x; r = U(r, O(d, 5.0)); }
  // scarf tails in the wind
  { vec2 a = ribbon(p, vec3(0.75, 0.55, -0.75), vec3(1.90, 1.25, -0.75), vec3(2.70, 0.35, -0.45), 0.31, 2.2); r = U(r, O(a.x, 5.0));
    a = ribbon(p, vec3(0.70, 0.10, -0.80), vec3(1.65, 0.00, -0.65), vec3(2.45, -0.95, -0.35), 0.25, -2.0); r = U(r, O(a.x, 4.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 4.0 || id == 5.0) { vec2 u = vec2(p.x * 0.55 + p.y * 1.0, p.y * 0.3 - p.x * 0.4); return 0.028 * sin(u.x * 15.0 + 3.0 * noise(p * 2.0)) * smoothstep(0.35, 0.65, noise(p * 1.6 + 4.0)) + 0.006 * noise(p * 45.0); }
  if (id == 8.0) return 0.012 * fbm(p * 14.0, 3);
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = HD(p), q = vec3(abs(h.x), h.yz);
  if (id == 1.0) {
    vec3 c = vec3(0.235, 0.098, 0.048);
    c = mix(c, vec3(0.105, 0.040, 0.030), 0.7 * smoothstep(0.28, 0.08, length((q - vec3(0.37, 0.10, 0.90)) * vec3(0.8, 1.4, 1.0))));
    Mat m = mSkin(c); m.sss = 0.5; m.rough = 0.42; m.ink = 0.5; return m; }
  if (id == 2.0) {
    vec3 c = vec3(sign(h.x) * EC.x, EC.yz), v = normalize(h - c), g = normalize(HD(S.ro) - c);
    float a = length(v - g); Mat m = mat(vec3(0.66, 0.60, 0.54), 0.10); m.bump = 0.0; m.ink = 0.3;
    float iris = smoothstep(0.54, 0.50, a);
    m.col = mix(m.col, mix(vec3(0.006, 0.004, 0.004), vec3(0.28, 0.10, 0.012), smoothstep(0.19, 0.28, a)), iris); m.col *= 1.0 - 0.75 * iris * smoothstep(0.40, 0.54, a);
    vec3 e = h - c - g * 0.265;
    m.emi = vec3(0.40, 0.17, 0.015) * iris * smoothstep(0.22, 0.34, a) * sat(-e.y * 12.0) + vec3(3.2) * smoothstep(0.044, 0.028, length(e.xy - vec2(-0.050, 0.042))) + vec3(1.0) * smoothstep(0.022, 0.012, length(e.xy - vec2(0.050, -0.040)));
    return m; }
  if (id == 3.0) return mat(vec3(0.010, 0.004, 0.004), 0.5);
  if (id == 4.0) { Mat m = mCloth(p, vec3(0.52, 0.30, 0.125)); m.col *= 0.82 + 0.3 * noise(p * vec3(3.0, 22.0, 3.0)); m.bump = 1.0; return m; }
  if (id == 5.0) { Mat m = mCloth(p, vec3(0.040, 0.035, 0.215)); m.col = mix(m.col, vec3(0.55, 0.30, 0.10), 0.45 * smoothstep(0.030, 0.012, abs(fract((p.y - 0.25 * p.x) * 1.3) - 0.5) - 0.012)); m.sheen = 0.6; m.bump = 1.0; return m; }
  if (id == 6.0) { Mat m = mGold(p); m.col = vec3(0.72, 0.40, 0.12); m.rough = 0.28; return m; }
  if (id == 7.0) { Mat m = mat(vec3(0.010, 0.075, 0.085), 0.05); m.bump = 0.0; vec2 e = vec2(abs(h.x) - 0.37, h.y - 0.96); vec2 s = e - vec2(-0.02, 0.0) * sign(h.x);
    m.emi = vec3(0.04, 0.45, 0.45) * smoothstep(0.03, -0.18, e.y) + vec3(1.8, 1.5, 1.1) * smoothstep(0.016, 0.004, abs(s.x + s.y - 0.06) - 0.012) * step(length(s), 0.15); return m; }
  Mat m = mCloth(p, vec3(0.085, 0.030, 0.015)); m.rough = 0.4; return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  embers(uv, 12.0, 4.0, 0.0024, vec2(1.0, 0.15), vec3(1.6, 0.8, 0.25), 3.0, col, z);
}
