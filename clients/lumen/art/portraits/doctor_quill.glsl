// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Doctor Quill: a physician in a raven-beaked leather mask peers through amber lenses in green lantern fog.
//@ focus 0.5 0.42 0.34
//@ exposure 1.0
//@ contrast 0.52
//@ vignette 0.8
//@ brush 0.8
//@ inkCol 0.02 0.05 0.03
#define STEPS 200
#define STEPK 0.75

// 1 world unit is about 1 uv unit at z = 0.
const vec3 LAN = vec3(-0.50, -0.50, 0.15);
void scene() {
  S.ro = vec3(0, 0, 4); S.ta = vec3(0); S.focal = 4.0; S.far = 20.0;
  S.keyDir = normalize(vec3(-0.75, 0.25, 0.60)); S.keyCol = vec3(2.0, 1.75, 1.25); S.keySoft = 0.1;
  S.rimDir = normalize(vec3(0.70, 0.35, -0.60)); S.rimCol = vec3(0.9, 3.0, 1.15);
  S.skyCol = vec3(0.07, 0.13, 0.10); S.groundCol = vec3(0.04, 0.07, 0.03); S.ao = 0.08;
  S.fogCol = vec3(0.04, 0.11, 0.05); S.fog = 0.012;
  S.lp[0] = LAN; S.lc[0] = vec3(1.2, 2.6, 0.7); S.lr[0] = 0.35;
  S.lp[1] = vec3(0.65, 0.05, -0.25); S.lc[1] = vec3(0.5, 2.0, 0.8); S.lr[1] = 0.45;
}
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / -rd.z * 4.0;
  float g = length((u - vec2(-0.05, 0.22)) * vec2(1.0, 0.9));
  vec3 c = mix(vec3(0.31, 0.46, 0.12), vec3(0.022, 0.085, 0.055), smoothstep(0.10, 0.80, g));
  c = mix(c, vec3(0.004, 0.016, 0.016), smoothstep(0.65, 1.3, g));
  vec2 w = warp2(u * 2.4 + vec2(3.0, 0.0), 1.4, 0.35);
  c *= 0.62 + 0.75 * fbm2(w, 5);
  // roofs and a lamp post in the murk
  float roof = -0.18 + 0.20 * hash1(floor(u.x * 4.0 + 20.0)) - 0.35 * abs(fract(u.x * 4.0) - 0.5);
  c = mix(c, vec3(0.010, 0.030, 0.022), smoothstep(0.012, -0.012, u.y - roof) * 0.75 * smoothstep(0.35, 0.6, abs(u.x)));
  return c;
}
const vec3 HC = vec3(0.04, 0.17, 0.0);
// head space: +z is where the doctor looks, turned 32 degrees to the viewer's left
vec3 head(vec3 p) { vec3 q = p - HC; return vec3(dot(q, vec3(0.883, 0.0, 0.469)), q.y, dot(q, vec3(-0.469, 0.0, 0.883))); }
vec3 lensP(vec3 h) { return vec3(abs(h.x), h.yz) - vec3(0.120, 0.015, 0.222); }
vec3 lensL(vec3 h) { vec3 e = lensP(h); e.xz = rot(-0.40) * e.xz; return e; }
vec3 brimL(vec3 h) { vec3 b = h - vec3(0, 0.215, -0.04); b.yz = rot(0.16) * b.yz; b.xy = rot(0.07) * b.xy; return b; }
float beak(vec3 h, out float t) {
  vec3 a = vec3(0, -0.065, 0.17), b = vec3(0, -0.05, 0.49), c = vec3(0, -0.36, 0.61);
  vec3 q = h; q.x *= 1.15; vec2 z = bezier(q, a, b, c); t = z.y;
  return (z.x - (0.135 * pow(1.0 - t, 0.85) + 0.007)) * 0.72;
}
// 1 leather, 2 brass, 3 lens, 4 beak, 5 hat, 6 ruff, 7 coat, 8 band, 9 lantern light, 10 feather
vec4 map(vec3 p) {
  vec4 r = O(1e3, 0.0);
  // lantern, lower left
  if (length(p - LAN) < 0.6) { vec2 l = lantern(p - LAN - vec3(0, 0.16, 0), 0.14); r = O(l.x, l.y < 0.5 ? 2.0 : 9.0); } else r.x = length(p - LAN) - 0.5;
  // crooked staff that carries the lantern
  float st = min(limb(p, vec3(-0.66, -1.30, 0.10), vec3(-0.63, -0.30, 0.12), 0.022, 0.018), tube(p, vec3(-0.63, -0.30, 0.12), vec3(-0.60, -0.20, 0.14), vec3(-0.50, -0.34, 0.15), 0.018, 0.010));
  r = U(r, O(st, 12.0));
  float bd = length((p - vec3(0, -0.15, 0)) * vec3(1, 0.9, 1)) - 0.95; if (bd > 0.2) return U(r, O(bd, 1.0));
  vec3 h = head(p), ha = vec3(abs(h.x), h.yz);
  // leather hood and mask
  float d = ellipsoid(h - vec3(0, 0.0, -0.02), vec3(0.235, 0.275, 0.235));
  d = smin(d, limb(h, vec3(0, -0.08, -0.02), vec3(0, -0.33, -0.05), 0.17, 0.15), 0.08);
  d = smin(d, ellipsoid(h - vec3(0, -0.07, 0.13), vec3(0.165, 0.14, 0.14)), 0.06);
  d = smin(d, limb(ha, vec3(0.015, 0.118, 0.225), vec3(0.20, 0.114, 0.135), 0.030, 0.024), 0.035);
  r = U(r, O(d * 0.9, 1.0));
  // beak
  float t; float bk = beak(h, t); r = U(r, O(bk, 4.0));
  float collar = max(abs(bezier(h, vec3(0, -0.065, 0.17), vec3(0, -0.05, 0.49), vec3(0, -0.36, 0.61)).y - 0.06) - 0.035, bk - 0.012); r = U(r, O(collar * 0.6, 8.0));
  // lenses
  vec3 e = lensL(h); float rim = torus(e.xzy, 0.094, 0.021); r = U(r, O(rim, 2.0));
  float gl = ellipsoid(e - vec3(0, 0, -0.012), vec3(0.092, 0.092, 0.040)); r = U(r, O(gl, 3.0));
  r = U(r, O(limb(h, vec3(-0.035, 0.015, 0.275), vec3(0.035, 0.015, 0.275), 0.012, 0.012), 2.0));
  r = U(r, O(limb(ha, vec3(0.19, 0.040, 0.18), vec3(0.235, 0.05, -0.02), 0.016, 0.016), 8.0));
  // hat
  vec3 b = brimL(h); float l = length(b.xz);
  float brim = max(l - 0.47, abs(b.y - 0.22 * sq(max(l - 0.22, 0.0)) * 1.4 - 0.012 * sin(atan(b.x, b.z) * 3.0) * l) - 0.018) * 0.8 - 0.006;
  float crown = cyl(b - vec3(0, 0.145, 0), 0.225 - 0.06 * sat(b.y / 0.30), 0.140, 0.055);
  r = U(r, O(min(brim, crown) * 0.85, 5.0));
  r = U(r, O(max(abs(l - (0.232 - 0.06 * sat(b.y / 0.30))) - 0.010, abs(b.y - 0.062) - 0.034) * 0.8, 8.0));
  vec3 bu = b - vec3(-0.12, 0.062, 0.205); r = U(r, O(max(box(bu, vec3(0.040, 0.038, 0.016), 0.006), -box(bu, vec3(0.020, 0.018, 0.05), 0.0)), 2.0));
  r = U(r, O(frond(b, vec3(-0.17, 0.07, 0.17), vec3(-0.36, 0.34, 0.10), vec3(-0.42, 0.50, -0.10), 0.075, 14.0).x - 0.004, 10.0));
  // ruff: two tiers of pleats
  for (int i = 0; i < 2; i++) {
    float k = float(i); vec3 c = p - vec3(0.02, -0.215 - 0.085 * k, -0.04); c.y -= 0.40 * c.z;
    float an = atan(c.x, c.z), rr = length(c.xz), R = 0.275 + 0.065 * k;
    float wave = sin(an * (30.0 + 6.0 * k) + k * 1.7);
    float f = length(vec2(max(abs(rr - R * 0.72) - R * 0.28, 0.0), c.y - 0.027 * wave * smoothstep(R * 0.4, R, rr) + 0.25 * (rr - R * 0.7))) - 0.020;
    r = U(r, O(f * 0.55, 6.0));
  }
  // coat and shoulders
  vec3 a = vec3(abs(p.x - 0.02), p.yz);
  float co = ellipsoid(p - vec3(0.02, -0.80, -0.14), vec3(0.46, 0.46, 0.27));
  co = smin(co, limb(a, vec3(0.06, -0.50, -0.12), vec3(0.50, -0.70, -0.14), 0.14, 0.16), 0.12);
  co = smin(co, limb(a, vec3(0.50, -0.70, -0.14), vec3(0.58, -1.25, -0.10), 0.16, 0.14), 0.08);
  co = smin(co, limb(p, vec3(0.02, -0.75, -0.14), vec3(0.02, -1.35, -0.14), 0.36, 0.40), 0.12);
  r = U(r, O(co * 0.9, 7.0));
  // short shoulder cape with a brass-edged hem, and lapels
  float hem = -0.70 - 0.20 * sat(a.x / 0.55) + 0.012 * sin(a.x * 40.0);
  float cp = max(abs(co - 0.030) - 0.012, max(hem - p.y, p.y + 0.38)); cp = max(cp, 0.035 + 0.25 * sat(-0.40 - p.y) - a.x); r = U(r, O(cp * 0.8, 11.0));
  r = U(r, O(max(length(vec2(co - 0.044, p.y - hem)) - 0.012, 0.035 + 0.25 * sat(-0.40 - p.y) - a.x) * 0.7, 2.0));
  for (int i = 0; i < 3; i++) r = U(r, O(ball(p - vec3(0.02, -0.62 - 0.13 * float(i), 0.135), 0.028), 2.0));
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  vec3 h = head(p);
  if (id == 1.0 || id == 4.0) { float v = voronoi(p * 55.0).y; float s = 0.0018 * smoothstep(0.0, 0.12, v);
    s -= 0.006 * smoothstep(0.012, 0.0, abs(h.x)) * step(-0.05, h.y);
    return s + 0.004 * fbm(p * 14.0, 3); }
  if (id == 5.0) return 0.004 * fbm(p * 25.0, 3);
  if (id == 7.0) return 0.008 * fbm(p * vec3(14, 5, 14), 3);
  return 0.0;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 h = head(p);
  if (id == 1.0 || id == 4.0) {
    Mat m = mat(mix(vec3(0.040, 0.018, 0.010), vec3(0.125, 0.060, 0.028), fbm(p * 11.0, 4)), 0.42); m.bump = 0.9; m.wear = 0.35;
    if (id == 4.0) { float t; beak(h, t); m.col *= 1.35; m.col = mix(m.col, vec3(0.012, 0.007, 0.006), smoothstep(0.55, 1.0, t));
      // seam and stitches along the beak, and the nostril slit
      vec2 z = bezier(h, vec3(0, -0.065, 0.17), vec3(0, -0.05, 0.49), vec3(0, -0.36, 0.61));
      float seam = smoothstep(0.009, 0.004, abs(h.x)); m.col = mix(m.col, vec3(0.006, 0.004, 0.003), seam);
      m.col = mix(m.col, vec3(0.30, 0.19, 0.08), smoothstep(0.006, 0.003, abs(abs(h.x) - 0.026)) * step(0.45, fract(z.y * 22.0)));
    } else m.col = mix(m.col, vec3(0.30, 0.19, 0.08), smoothstep(0.006, 0.003, abs(abs(h.x) - 0.022)) * step(0.45, fract(h.y * 32.0)) * step(0.1, h.y));
    return m;
  }
  if (id == 2.0) { Mat m = mGold(p); m.col *= vec3(0.85, 0.78, 0.6); m.rough = 0.3; return m; }
  if (id == 3.0) {
    vec3 e = lensL(h); float r = length(e.xy) / 0.080;
    vec3 c = mix(vec3(1.0, 0.70, 0.17), vec3(0.75, 0.20, 0.008), smoothstep(0.1, 0.95, r));
    Mat m = mat(c * 0.12, 0.05); m.bump = 0.0; m.ink = 0.2;
    float s = h.x < 0.0 ? -1.0 : 1.0;
    float pupil = smoothstep(0.34, 0.22, length(e.xy / 0.080 * vec2(1.25, 0.95) - vec2(s * 0.04, -0.08)));
    m.emi = c * (1.05 - 0.40 * r) * (1.0 - 0.90 * pupil) * (1.0 - 0.55 * smoothstep(0.012, 0.004, abs(r - 0.72)));
    vec2 gp = vec2(e.x * s, e.y); m.emi += vec3(3.0) * smoothstep(0.017, 0.010, length(gp - vec2(-0.026 * s, 0.028))) + vec3(0.8) * smoothstep(0.009, 0.004, length(gp - vec2(0.022 * s, -0.026)));
    return m;
  }
  if (id == 5.0) { Mat m = mCloth(p, vec3(0.010, 0.012, 0.013)); m.rough = 0.55; m.sheen = 0.8; return m; }
  if (id == 6.0) { Mat m = mCloth(p, vec3(0.52, 0.52, 0.44)); m.sss = 0.5; return m; }
  if (id == 7.0) { Mat m = mCloth(p, vec3(0.016, 0.026, 0.024)); m.rough = 0.6; return m; }
  if (id == 11.0) { Mat m = mat(mix(vec3(0.030, 0.014, 0.010), vec3(0.070, 0.032, 0.018), fbm(p * 9.0, 4)), 0.45); m.wear = 0.4; return m; }
  if (id == 12.0) { Mat m = mGold(p); m.col *= 0.45; m.rough = 0.45; return m; }
  if (id == 8.0) { Mat m = mCloth(p, vec3(0.16, 0.035, 0.020)); m.rough = 0.4; return m; }
  if (id == 9.0) return mNeon(vec3(0.60, 1.0, 0.20), 2.5);
  if (id == 10.0) { Mat m = mCloth(p, vec3(0.020, 0.075, 0.055)); m.rough = 0.35; m.sheen = 1.0; return m; }
  return mat(vec3(0.02), 0.8);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, LAN + vec3(0, 0.02, 0.1), 0.22, vec3(0.20, 0.40, 0.07));
  for (int i = 0; i < 2; i++) { vec3 e = vec3(i == 0 ? -0.120 : 0.120, 0.015, 0.255); vec3 w = HC + e.x * vec3(0.883, 0, 0.469) + vec3(0, e.y, 0) + e.z * vec3(-0.469, 0, 0.883); col += halo(ro, rd, t + 0.05, w, 0.085, vec3(0.15, 0.065, 0.006)); }
  // drifting fog low in front
  vec2 w = warp2(uv * 2.0 + 9.0, 1.2, 0.4); float f = smoothstep(0.40, 0.75, fbm2(w, 5)) * smoothstep(0.0, -0.75, uv.y);
  col = mix(col, vec3(0.06, 0.15, 0.06), f * 0.55);
  embers(uv, 9.0, 2.0, 0.003, vec2(0.2, 1.0), vec3(0.6, 1.2, 0.3), 2.0, col, z);
}
