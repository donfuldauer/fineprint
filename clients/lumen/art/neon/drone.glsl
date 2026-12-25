// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Scrap Drone: three lost umbrellas, one curious eye, hovering in the rain over a warm street.
//@ focus 0.5 0.40 0.40
//@ exposure 1.05
//@ contrast 0.4
#define STEPS 170
#define STEPK 0.8
// Painted city: four rows of towers with windows and neon signs, by view direction.
vec3 skyline(vec3 rd, vec3 zen, vec3 haze, vec3 A, vec3 B, float tall, float seed) {
  float a = atan(rd.x, -rd.z), y = rd.y / length(rd.xz); vec3 c = mix(haze, zen, smoothstep(-0.05, 0.75, y)); c *= 0.65 + 0.8 * fbm(vec3(a * 3.0, y * 5.0, seed), 5);
  for (int i = 0; i < 4; i++) {
    float f = float(i), k = mix(13.0, 4.2, f / 3.0), u = a * k + seed + f * 3.7, n = floor(u), x = fract(u) - 0.5; vec2 h = hash22(vec2(n + 50.0, f + seed) + 0.5); float H = tall * (0.22 + 0.78 * h.x), w = 0.36 + 0.13 * h.y;
    if (y > H * 0.88) w *= 0.62; if (y > H) w = 0.012 * k * 0.3; float m = step(abs(x), w) * step(y, y > H ? 0.0 : H); m = max(m, step(abs(x - 0.12), 0.0022 * k) * step(y, H + 0.10 * h.y)); if (m < 0.5) continue;
    vec3 b = mix(haze * 0.42, zen * 0.35 + haze * 0.05, f / 3.0) * (0.6 + 0.5 * h.y); b += haze * 0.55 * exp(-max(y + 0.05, 0.0) * 5.5) * (1.0 - 0.2 * f); b *= 0.75 + 0.5 * step(0.0, x);
    float ws = mix(0.0048, 0.0085, f / 3.0); vec2 q = vec2(x / k, y); vec3 wc = mix(vec3(1.0, 0.55, 0.22), A, step(0.55, fract(h.x * 9.0))); b += wc * windows(q / vec2(ws, ws * 1.6), 0.10 + 0.55 * smoothstep(0.5, 0.75, noise2(floor(q / vec2(ws * 3.0, ws * 1.6)) * vec2(0.6, 0.23) + n * 5.0 + 40.0)), n + f * 9.0) * mix(0.08, 0.19, f / 3.0);
    if (fract(h.y * 7.0) > 0.45) { vec2 s = q - vec2((h.y - 0.5) * 0.4 / k, H * 0.55); float sw = ws * 1.9, sh = ws * (7.0 + 9.0 * h.x), d = box2(s, vec2(sw, sh)); vec2 g = floor(s / (sw * 0.40)); float gl = step(0.42, hash2(g + n * 7.0 + 90.5)) * step(0.16, abs(rep(s.y, sw * 2.4)) / (sw * 1.2)); vec3 sc = fract(h.x * 13.0) > 0.5 ? A : B; b = mix(b, sc * (0.08 + 0.85 * gl), step(d, 0.0)); b += sc * 0.14 * exp(-max(d, 0.0) / (ws * 1.6)); }
    c = b;
  }
  return c;
}
// Umbrella of radius r with its cloth top at the origin and its shaft pointing down. y: panel number.
vec2 umbrella(vec3 p, float r) {
  if (length(p) > r * 1.6) return vec2(length(p) - r * 1.3, 0); float id; vec2 q = polar(p.xz, 8.0, id); float l = length(p.xz) / r, a = atan(q.y, q.x) / (PI / 8.0);
  float y = p.y + r * 0.46 * l * l + r * 0.055 * l * (1.0 - a * a) * -1.0, d = max(abs(y) - 0.012 * r, l * r - r * (0.90 + 0.10 * a * a)) * 0.55; return vec2(d, mod(floor(atan(p.z, p.x) / TAU * 8.0) + 16.0, 8.0));
}
float ribs(vec3 p, float r) { float id; vec2 q = polar(rot(PI / 8.0) * p.xz, 8.0, id); float l = q.x / r; float d = max(length(vec2(q.y, p.y + r * 0.46 * l * l + 0.02 * r)) - 0.013 * r, q.x - r) * 0.7; return min(d, limb(p, vec3(0, 0.12 * r, 0), vec3(0, -1.0 * r, 0), 0.020 * r, 0.022 * r)); }
// Scrap drone, body radius about 0.5, looking along +z, three umbrellas for rotors.
// parts: 0 shell, 1 dark metal, 2 lens glass, 3 eye light, 4 brass, 5..7 umbrella cloth, 8 ribs, 9 red lamp
vec4 drone(vec3 p) {
  float bd = length(p - vec3(0, 0.45, 0)) - 1.75; if (bd > 0.4) return O(bd, 0.0); vec4 r; vec3 m = vec3(abs(p.x), p.yz);
  float b = ellipsoid(p, vec3(0.50, 0.44, 0.46)); float sh = max(b, -max(abs(abs(p.y + 0.02) - 0.16) - 0.010, 0.0) - 0.0); sh = max(b, 0.012 - abs(p.y - 0.17)); sh = max(sh, 0.40 - length((p - vec3(0, 0, 0.5)).xy) - step(p.z, 0.0) * 9.0); r = O(sh, 0.0); r = U(r, O(b + 0.025, 1.0));
  r = U(r, O(box(p - vec3(-0.28, 0.20, 0.30), vec3(0.13, 0.09, 0.10), 0.02), 4.0));  // patch
  vec3 q = p - vec3(0, 0.0, 0.30); float l = length(q.xy); r = U(r, O(max(abs(l - 0.30) - 0.045, abs(q.z - 0.08) - 0.14) - 0.012, 4.0)); r = U(r, O(max(abs(l - 0.215) - 0.030, abs(q.z - 0.06) - 0.12), 1.0)); r = U(r, O(max(ball(q - vec3(0, 0, -0.10), 0.27), l - 0.20), 2.0)); r = U(r, O(max(abs(l - 0.115) - 0.030, abs(q.z - 0.175) - 0.02), 3.0)); r = U(r, O(ball(q - vec3(0, 0, 0.165), 0.045), 3.0));
  for (int i = 0; i < 6; i++) { float a = float(i) * TAU / 6.0 + 0.3; r = U(r, O(ball(q - vec3(cos(a) * 0.30, sin(a) * 0.30, 0.235), 0.022), 1.0)); }
  // eyelid, little claws, exhaust
  r = U(r, O(max(max(abs(length(q - vec3(0, 0, 0.02)) - 0.375) - 0.012, 0.19 - q.y - 0.10 * q.x), -q.z), 0.0)); r = U(r, O(min(tube(m, vec3(0.30, -0.30, 0.10), vec3(0.52, -0.55, 0.15), vec3(0.34, -0.74, 0.32), 0.040, 0.026), min(tube(m, vec3(0.34, -0.74, 0.32), vec3(0.24, -0.80, 0.34), vec3(0.22, -0.92, 0.40), 0.030, 0.012), tube(m, vec3(0.34, -0.74, 0.32), vec3(0.44, -0.82, 0.36), vec3(0.40, -0.94, 0.42), 0.030, 0.012))), 1.0)); r = U(r, O(ball(m - vec3(0.42, -0.10, 0.30), 0.035), 9.0));
  for (int i = 0; i < 3; i++) { vec3 o = i == 0 ? vec3(-0.86, 0.72, 0.05) : i == 1 ? vec3(0.86, 0.66, -0.05) : vec3(0.05, 1.18, -0.35), up = i == 0 ? vec3(-0.25, 1, 0.22) : i == 1 ? vec3(0.32, 1, 0.12) : vec3(0.03, 1, 0.20), e = i < 2 ? vec3(o.x * 0.95, 0.10, o.z * 0.9) : vec3(0.04, 0.35, -0.30);
    vec3 u = toLocal(p, o, vec3(0, 0, 1) - up * 0.2, up); if (length(u) < 1.2) { vec2 c = umbrella(u, 0.62); r = U(r, O(c.x, 5.0 + float(i))); r = U(r, O(ribs(u, 0.62), 8.0)); } else r.x = min(r.x, length(u) - 0.95); vec3 s = vec3(sign(o.x) * 0.38, 0.12, 0.0); if (i == 2) s = vec3(0.02, 0.30, -0.1); r = U(r, O(limb(p, s, e, 0.045, 0.038), 1.0)); r = U(r, O(cyl(p - e, 0.075, 0.07, 0.02), 4.0)); }
  return r;
}
Mat droneMat(float id, vec3 p, vec3 n, vec3 eye) {
  if (id == 0.0) { Mat m = mat(mix(vec3(0.16, 0.055, 0.02), mix(vec3(0.10, 0.34, 0.38), vec3(0.50, 0.50, 0.44), step(0.17, p.y)), smoothstep(0.38, 0.5, fbm(p * 4.0 + 3.0, 5))), 0.45); m.metal = 0.25; m.wear = 1.0; return m; } if (id == 1.0) return mSteel(p, vec3(0.22, 0.24, 0.28)); if (id == 2.0) { Mat m = mat(vec3(0.02, 0.03, 0.05), 0.05); m.metal = 0.6; m.emi = eye * 0.12; m.bump = 0.0; return m; } if (id == 3.0) return mNeon(eye, 3.6); if (id == 4.0) return mGold(p);
  if (id == 8.0) return mSteel(p, vec3(0.6)); if (id == 9.0) return mNeon(vec3(1.0, 0.15, 0.05), 3.5); return mat(vec3(0.5), 0.5);
}
vec3 clothOf(float i, float panel) { bool e = mod(panel, 2.0) < 0.5; if (i < 5.5) return e ? vec3(0.72, 0.045, 0.045) : vec3(0.62, 0.04, 0.05); if (i < 6.5) return e ? vec3(0.75, 0.60, 0.42) : vec3(0.05, 0.24, 0.40); return e ? vec3(0.85, 0.42, 0.04) : vec3(0.78, 0.36, 0.03); }
void scene() {
  S.ro = vec3(0.1, -0.35, 5.2); S.ta = vec3(0.0, 0.22, 0.0); S.focal = 2.95; S.roll = 0.05; S.far = 40.0; S.keyDir = dirAz(-55.0, 48.0); S.keyCol = vec3(1.7, 2.5, 3.3); S.rimDir = dirAz(130.0, 12.0); S.rimCol = vec3(4.5, 1.5, 0.6);
  S.skyCol = vec3(0.09, 0.14, 0.26); S.groundCol = vec3(0.32, 0.12, 0.10); S.ao = 0.22; S.lp[0] = vec3(0.0, 0.0, 1.0); S.lc[0] = vec3(0.2, 1.8, 2.0); S.lr[0] = 0.4; S.lp[1] = vec3(0.4, -1.8, 0.8); S.lc[1] = vec3(3.0, 1.1, 0.4); S.lr[1] = 0.8;
}
vec3 bokeh(vec2 q, float k, float seed) { vec3 c = vec3(0); for (int l = 0; l < 3; l++) { float f = float(l); vec2 u = q * k * (1.0 - 0.22 * f) + seed + f * 5.0, n = floor(u); vec2 h = hash22(n + 0.5 + f * 31.0); vec2 e = fract(u) - 0.5 - 0.3 * (h - 0.5); float R = 0.16 + 0.17 * fract(h.x * 17.0), d = length(e); float on = step(0.52, h.y); vec3 t = h.x < 0.45 ? vec3(1.0, 0.36, 0.10) : h.x < 0.72 ? vec3(1.0, 0.12, 0.35) : vec3(0.10, 0.65, 0.9); c += t * on * smoothstep(R, R - 0.035, d) * (0.10 + 0.22 * smoothstep(R * 0.5, R, d)); } return c; }
vec3 sky(vec3 rd) { vec3 c = skyGrad(rd, vec3(0.008, 0.022, 0.065), vec3(0.16, 0.055, 0.11), vec3(0.34, 0.11, 0.06), 0.35); vec2 q = vec2(rd.x, rd.y) / max(-rd.z, 0.1); float lane = smoothstep(0.42, -0.25, q.y); c += bokeh(q, 7.0, 3.0) * lane * 1.7; c += bokeh(q * vec2(1, 0.8), 11.0, 9.0) * 0.5 * smoothstep(0.75, 0.0, abs(q.y - 0.1)) * smoothstep(0.05, 0.3, abs(q.x)); return c; }
vec3 loc(vec3 p) { p.xz = rot(0.30) * p.xz; p.xy = rot(0.10) * p.xy; return p; }
vec4 map(vec3 p) { return drone(loc(p)); }
float detail(vec3 p, float id, vec3 n) { return (id >= 5.0 && id < 8.0 ? 0.006 : 0.010) * fbm(p * 11.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 q = loc(p); if (id >= 5.0 && id <= 7.0) { int i = int(id) - 5; vec3 o = i == 0 ? vec3(-0.86, 0.72, 0.05) : i == 1 ? vec3(0.86, 0.66, -0.05) : vec3(0.05, 1.18, -0.35), up = i == 0 ? vec3(-0.25, 1, 0.22) : i == 1 ? vec3(0.32, 1, 0.12) : vec3(0.03, 1, 0.20); vec2 c = umbrella(toLocal(q, o, vec3(0, 0, 1) - up * 0.2, up), 0.62); Mat m = mCloth(p, clothOf(id, c.y)); m.sss = 1.0; m.rough = 0.4; return m; }
  return droneMat(id, q, n, vec3(0.10, 0.85, 1.0));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) { rain(uv, 4.0, 0.30, 0.06, vec3(0.16, 0.20, 0.28), col); embers(uv, 7.0, 6.0, 0.0022, vec2(0.2, -1.0), vec3(0.5, 0.8, 1.2), 2.0, col, z); }
