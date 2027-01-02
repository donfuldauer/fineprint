// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Channel Nine: a cheerful robot with an old television for a head, out in the purple city night.
//@ focus 0.5 0.42 0.38
//@ exposure 1.0
//@ contrast 0.5
//@ saturation 1.15
//@ vignette 0.7
//@ ink 0.7
//@ brush 0.8
#define STEPS 170
#define STEPK 0.8

void scene() {
  S.ro = vec3(0.0, -0.52, 12.0); S.ta = vec3(0.0, -0.52, 0.0); S.focal = 3.3; S.far = 40.0;
  S.keyDir = normalize(vec3(-0.6, 0.6, 0.65)); S.keyCol = vec3(2.4, 1.7, 1.3); S.keySoft = 0.08;
  S.rimDir = normalize(vec3(0.75, 0.35, -0.55)); S.rimCol = vec3(2.6, 0.5, 2.2);
  S.skyCol = vec3(0.14, 0.10, 0.28); S.groundCol = vec3(0.10, 0.03, 0.10); S.ao = 0.30; S.fog = 0.0;
  S.lp[0] = vec3(0.0, -0.15, 2.2); S.lc[0] = vec3(0.10, 0.75, 0.85); S.lr[0] = 0.9;
  S.lp[1] = vec3(-2.6, -1.6, 0.6); S.lc[1] = vec3(1.6, 0.25, 1.0); S.lr[1] = 0.9;
}

// Screen coordinates of a view direction (the camera is level).
vec3 sky(vec3 rd) {
  vec2 u = rd.xy / max(-rd.z, 0.2) * 3.2;
  vec3 c = mix(vec3(0.075, 0.018, 0.115), vec3(0.008, 0.005, 0.035), smoothstep(-0.4, 0.9, u.y));
  c += vec3(0.20, 0.045, 0.24) * exp(-sq(length(u - vec2(0.0, 0.2)) / 0.5));
  for (int i = 0; i < 2; i++) {
    float f = float(i), k = 9.0 - 3.5 * f, x = u.x * k + 3.7 * f + 20.0, n = floor(x), w = fract(x) - 0.5;
    float H = -0.25 + 0.75 * sq(hash1(n + 31.0 * f)) + 0.35 * smoothstep(0.25, 0.7, abs(u.x)) - 0.25 * f;
    if (abs(w) < 0.44 && u.y < H) {
      c = mix(vec3(0.035, 0.012, 0.080), vec3(0.012, 0.005, 0.030), f);
      vec2 g = vec2(w * 4.0, u.y * 24.0), q = fract(g) - 0.5; float on = step(0.72, hash2(floor(g) + vec2(n * 11.0, f * 5.0) + 60.0));
      vec3 wc = hash1(n + 7.0) > 0.5 ? vec3(1.0, 0.45, 0.16) : vec3(0.15, 0.6, 1.0);
      c += wc * on * smoothstep(0.34, 0.2, max(abs(q.x), abs(q.y))) * (0.30 - 0.10 * f);
    }
  }
  return c;
}

const vec3 HC = vec3(0.0, 0.08, 0.0);
vec3 headSpace(vec3 p) { vec3 q = p - HC; q.xz = rot(0.16) * q.xz; q.xy = rot(-0.055) * q.xy; return q; }
float rbox2(vec2 p, vec2 b, float r) { return box2(p, b - r) - r; }

// 0 case, 1 bezel, 2 screen, 3 metal, 4 antenna light, 5 dark cable, 6 teal cable, 7 yellow cable, 8 body, 9 knob
vec4 map(vec3 p) {
  vec3 q = headSpace(p); vec4 r = O(1e3, 0.0); float d;
  // the case
  d = box(q, vec3(1.28, 1.08, 0.72), 0.34);
  d = smin(d, box(q - vec3(0, 0.0, -0.75), vec3(0.85, 0.72, 0.45), 0.35), 0.18);
  float hole = rbox2(q.xy - vec2(0.0, 0.12), vec2(1.02, 0.76), 0.34);
  d = max(d, -max(hole - 0.07, 0.56 - q.z));
  r = O(d, 0.0);
  // bezel ring and bulging glass
  r = U(r, O(extrude(abs(hole - 0.035) - 0.055, q.z - 0.67, 0.07) - 0.025, 1.0));
  float bulge = 0.70 - 0.07 * (sq(q.x) + sq(q.y - 0.12));
  r = U(r, O(max(hole, max(q.z - bulge, 0.3 - q.z)) * 0.9, 2.0));
  // knobs and speaker bar under the screen
  for (int i = 0; i < 2; i++) { vec3 k = q - vec3(0.72 + 0.31 * float(i), -0.86, 0.74); r = U(r, O(cyl(k.xzy, 0.105, 0.08, 0.03), i == 0 ? 9.0 : 3.0)); }
  r = U(r, O(box(vec3(rep(q.x + 0.55, 0.16), q.y + 0.86, q.z - 0.72), vec3(0.035, 0.10, 0.04), 0.03) + step(0.44, abs(q.x + 0.55)) * 0.2, 5.0));
  // side dials like ears
  { vec3 e = vec3(abs(q.x) - 1.33, q.y + 0.05, q.z + 0.05); r = U(r, O(cyl(e.yxz, 0.36, 0.11, 0.05), 3.0)); r = U(r, O(cyl((e - vec3(0.13, 0, 0)).yxz, 0.18, 0.08, 0.05), 9.0)); }
  // antennas
  r = U(r, O(ellipsoid(q - vec3(0, 1.08, -0.05), vec3(0.40, 0.17, 0.32)), 3.0));
  r = U(r, O(limb(q, vec3(-0.15, 1.15, -0.05), vec3(-0.82, 1.86, -0.15), 0.048, 0.034), 3.0));
  r = U(r, O(limb(q, vec3(0.15, 1.15, -0.05), vec3(0.74, 1.96, -0.15), 0.048, 0.034), 3.0));
  r = U(r, O(ball(q - vec3(-0.82, 1.86, -0.15), 0.13), 4.0));
  r = U(r, O(ball(q - vec3(0.74, 1.96, -0.15), 0.13), 4.0));
  // neck and shoulders
  r = U(r, O(cyl(p - vec3(0, -1.35, -0.15), 0.40, 0.45, 0.05), 3.0));
  { vec3 b = vec3(abs(p.x), p.y, p.z);
    d = box(p - vec3(0, -3.30, -0.35), vec3(1.40, 1.20, 0.80), 0.55);
    d = max(d, -(abs(p.y + 2.72) - 0.018 + max(0.0, 0.55 - p.z)));
    r = U(r, O(d, 8.0));
    r = U(r, O(torus((b - vec3(1.48, -2.72, -0.35)).yxz, 0.30, 0.11), 5.0));
    r = U(r, O(ellipsoid(b - vec3(1.90, -2.85, -0.35), vec3(0.52, 0.58, 0.60)), 8.0));
    r = U(r, O(ball(vec3(rep(b.x - 0.30, 0.86), p.y + 2.45, p.z - 0.42), 0.055) + step(1.3, b.x) * 0.3, 3.0));
    r = U(r, O(box(p - vec3(-0.25, -3.05, 0.45), vec3(0.62, 0.34, 0.07), 0.07), 1.0));
    r = U(r, O(ball(p - vec3(-0.52, -3.05, 0.55), 0.13), 4.0));
    r = U(r, O(box(vec3(p.x + 0.05, rep(p.y + 3.05, 0.15), p.z - 0.53), vec3(0.24, 0.030, 0.03), 0.02) + step(0.24, abs(p.y + 3.05)) * 0.2, 5.0)); }
  // the cable scarf: three loose coils and two hanging ends
  for (int i = 0; i < 3; i++) {
    float f = float(i); vec3 c = p - vec3(0.04 * f - 0.04, -1.22 - 0.30 * f, -0.08);
    c.yz = rot(-0.22 - 0.05 * f) * c.yz; c.xy = rot(0.11 * (f - 1.0)) * c.xy;
    c.y += 0.05 * sin(atan(c.z, c.x) * 3.0 + f * 2.0);
    r = U(r, O(torus(c, 0.62 + 0.16 * f, 0.145) * 0.85, i == 0 ? 6.0 : i == 1 ? 5.0 : 7.0));
  }
  r = U(r, O(tube(p, vec3(0.55, -1.85, 0.72), vec3(0.95, -2.5, 1.35), vec3(0.72, -3.6, 1.05), 0.14, 0.13), 6.0));
  r = U(r, O(tube(p, vec3(-0.75, -1.75, 0.50), vec3(-1.5, -2.3, 1.15), vec3(-1.15, -3.2, 1.05), 0.10, 0.09), 7.0));
  r = U(r, O(limb(p, vec3(0.72, -3.6, 1.05), vec3(0.70, -3.9, 1.0), 0.18, 0.18), 3.0));
  return r;
}

float detail(vec3 p, float id, vec3 n) {
  if (id == 0.0) return 0.012 * fbm(p * 9.0, 4);
  if (id == 8.0) return 0.012 * fbm(p * 7.0, 4);
  if (id >= 5.0 && id <= 7.0) return 0.008 * sin((p.x + p.y * 0.6 + p.z) * 38.0);
  return 0.0;
}

// The face on the screen, in screen coordinates. Returns how much is "drawn".
float faceInk(vec2 s, out float glint) {
  vec2 e = vec2(abs(s.x) - 0.45, s.y - 0.24);
  float eye = (length(e / vec2(0.165, 0.245)) - 1.0) * 0.165;
  glint = smoothstep(0.012, -0.004, length(vec2(s.x - sign(s.x) * 0.45, s.y - 0.24) - vec2(-0.055, 0.095)) - 0.058);
  glint = max(glint, smoothstep(0.010, -0.004, length(vec2(s.x - sign(s.x) * 0.45, s.y - 0.24) - vec2(0.05, -0.09)) - 0.028));
  // open smiling mouth
  vec2 m = s - vec2(0.0, -0.17);
  float mouth = max(length(m) - 0.24, m.y + 0.015 - 0.35 * m.x * m.x);
  return smoothstep(0.012, -0.006, min(eye, mouth));
}

Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 q = headSpace(p);
  if (id == 0.0 || id == 8.0) {
    Mat m = mat(id == 0.0 ? vec3(0.80, 0.19, 0.018) : vec3(0.50, 0.10, 0.025), 0.42);
    float w = fbm(p * 2.3 + 5.0, 5);
    m.col *= 0.75 + 0.5 * fbm(p * 5.0, 4);
    float chip = smoothstep(0.665, 0.685, w);
    m.col = mix(m.col, vec3(0.13, 0.085, 0.075), chip); m.metal = 0.5 * chip; m.wear = 0.8;
    return m;
  }
  if (id == 1.0) { Mat m = mat(vec3(0.62, 0.48, 0.30), 0.4); m.col *= 0.8 + 0.3 * fbm(p * 8.0, 3); return m; }
  if (id == 2.0) {
    vec2 s = q.xy - vec2(0.0, 0.12);
    float glint, ink = faceInk(s, glint);
    float glow = exp(-dot(s, s) * 0.9);
    vec3 e = mix(vec3(0.004, 0.16, 0.30), vec3(0.05, 0.68, 0.74), glow);
    e *= 0.90 + 0.10 * sin(s.y * 95.0);
    vec2 c = vec2(abs(s.x) - 0.70, s.y + 0.11);
    e = mix(e, vec3(0.85, 0.16, 0.45), 0.85 * smoothstep(1.2, 0.5, length(c / vec2(0.15, 0.075))));
    e = mix(e, vec3(0.002, 0.010, 0.045), ink);
    e = mix(e, vec3(1.3, 1.6, 1.6), glint);
    // reflection on the glass
    e += vec3(0.20, 0.30, 0.35) * smoothstep(0.10, 0.02, abs(length(s - vec2(0.30, -0.35)) - 1.05)) * step(s.x, -0.45) * step(0.25, s.y) * (1.0 - ink);
    Mat m = mat(vec3(0.004, 0.02, 0.03), 0.85); m.emi = e; m.ink = 0.3; return m;
  }
  if (id == 3.0) return mSteel(p, vec3(0.42, 0.38, 0.45));
  if (id == 4.0) return mNeon(vec3(1.0, 0.22, 0.55), 2.2);
  if (id == 5.0) { Mat m = mat(vec3(0.035, 0.030, 0.07), 0.35); m.sheen = 0.6; return m; }
  if (id == 6.0) { Mat m = mat(vec3(0.015, 0.28, 0.30), 0.35); return m; }
  if (id == 7.0) { Mat m = mat(vec3(0.80, 0.42, 0.03), 0.35); return m; }
  Mat m = mat(vec3(0.05, 0.30, 0.34), 0.35); m.metal = 0.4; return m;
}

void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 q = vec3(-0.82, 1.86, -0.15), w = vec3(0.74, 1.96, -0.15);
  q.xy = rot(0.055) * q.xy; q.xz = rot(-0.16) * q.xz; w.xy = rot(0.055) * w.xy; w.xz = rot(-0.16) * w.xz;
  col += halo(ro, rd, t, q + HC, 0.35, vec3(0.45, 0.07, 0.22)) + halo(ro, rd, t, w + HC, 0.35, vec3(0.45, 0.07, 0.22));
  // soft lights of the city
  for (int i = 0; i < 12; i++) {
    float f = float(i); vec2 c = vec2(-0.68 + 1.36 * hash1(f + 3.0), -0.15 + 0.75 * hash1(f + 17.0));
    float R = 0.018 + 0.030 * hash1(f + 29.0), l = length(uv - c);
    vec3 b = i % 3 == 0 ? vec3(0.9, 0.35, 0.12) : i % 3 == 1 ? vec3(0.8, 0.10, 0.6) : vec3(0.10, 0.5, 0.9);
    if (t > 20.0) col += b * 0.16 * smoothstep(R, R * 0.8, l) * (0.6 + 0.4 * smoothstep(R * 0.4, R, l));
  }
  if (t > 20.0) embers(uv, 4.0, 3.0, 0.0028, vec2(0.2, 1.0), vec3(0.4, 1.0, 1.4), 9.0, col, z);
}
