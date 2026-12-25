// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Gutterspark Runner: a girl in mid leap between two roofs, boots throwing sparks, the street far below.
//@ focus 0.5 0.36 0.42
//@ exposure 1.05
//@ contrast 0.45
#define STEPS 190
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
void scene() {
  S.ro = vec3(-0.55, 0.62, 4.1); S.ta = vec3(0.02, 1.38, 0.0); S.focal = 2.35; S.roll = -0.18; S.far = 60.0;
  S.keyDir = dirAz(68.0, 30.0); S.keyCol = vec3(3.2, 1.7, 0.75); S.rimDir = dirAz(-140.0, 25.0); S.rimCol = vec3(0.5, 1.9, 3.6);
  S.skyCol = vec3(0.10, 0.09, 0.24); S.groundCol = vec3(0.24, 0.06, 0.13); S.ao = 0.16; S.fogCol = vec3(0.10, 0.03, 0.10); S.fog = 0.02;
  S.lp[0] = vec3(-0.65, 0.55, 0.15); S.lc[0] = vec3(6.0, 2.2, 0.5); S.lr[0] = 0.30;
}
vec3 sky(vec3 rd) {
  vec3 c = skyline(rd, vec3(0.020, 0.010, 0.070), vec3(0.42, 0.070, 0.20), vec3(0.10, 0.80, 1.0), vec3(1.0, 0.42, 0.10), 0.55, 11.0);
  vec3 d = normalize(vec3(0.09, 0.30, -1.0)); float r = acos(clamp(dot(rd, d), -1.0, 1.0)); c = mix(c, mix(vec3(0.95, 0.12, 0.09), vec3(1.25, 0.62, 0.20), smoothstep(-0.05, 0.25, rd.y - 0.27)) * (0.6 + 0.7 * fbm(rd * 9.0, 4)), smoothstep(0.205, 0.201, r) * 0.95); c += vec3(0.75, 0.22, 0.10) * exp(-max(r - 0.2, 0.0) * 8.0) * 0.35; return c;
}
Fig pose() {
  Fig f = figStand(); f.hip = vec3(0, 1.02, 0); f.chest = vec3(0.02, 1.31, 0.17); f.neck = vec3(0.02, 1.46, 0.27); f.head = vec3(0.02, 1.60, 0.36); f.face = normalize(vec3(-0.30, 0.02, 1));
  f.shL = vec3(0.18, 1.42, 0.16); f.elL = vec3(0.36, 1.20, 0.30); f.haL = vec3(0.22, 1.32, 0.52); f.shR = vec3(-0.16, 1.41, 0.24); f.elR = vec3(-0.38, 1.36, -0.02); f.haR = vec3(-0.44, 1.12, -0.18);
  f.hpL = vec3(0.09, 0.98, -0.02); f.hpR = vec3(-0.09, 0.98, 0.03); f.knL = vec3(0.13, 0.62, -0.20); f.ftL = vec3(0.12, 0.62, -0.66); f.knR = vec3(-0.12, 0.98, 0.45); f.ftR = vec3(-0.10, 0.56, 0.50); f.w = 0.88; return f;
}
// 1 skin, 2 jacket, 3 trousers, 4 light, 5 hair, 6 boots, 7 scarf, 8 roof, 9 strap, 10 cool light
vec4 girl(vec3 p) {
  Fig f = pose(); float b = figBody(p, f); vec4 r = O(b, 3.0); vec3 h = toLocal(p, f.head, f.face, vec3(0, 1, 0)) / 0.12; 
  r = U(r, O(face(h) * 0.12, 1.0)); r = U(r, O(max(ellipsoid(h - vec3(0, 0.10, 0.10), vec3(0.93, 0.98, 1.03)), abs(h.y - 0.10) - 0.21) * 0.12, 9.0)); r = U(r, O(max(ellipsoid(h - vec3(0, 0.10, 0.14), vec3(0.90, 0.98, 1.08)), max(abs(h.y - 0.10) - 0.13, max(0.35 - h.z, abs(h.x) - 0.72))) * 0.12, 4.0));
  // hair whipped back
  float d = ellipsoid(h - vec3(0, 0.50, -0.22), vec3(0.93, 0.78, 0.98)); d = smax(d, h.z - 0.75 + 0.3 * h.y, 0.1); for (int i = 0; i < 9; i++) { float k = float(i) - 4.0; d = min(d, lock_(h, vec3(0.20 * k, 0.75 - 0.05 * abs(k), 0.05), vec3(0.28 * k, 1.15 - 0.10 * abs(k), -1.2), vec3(0.22 * k + 0.5 * sin(k * 3.0), 0.35 + 0.55 * sin(k * 5.0), -2.6 - 0.5 * cos(k * 2.0)), 0.36, k)); } for (int i = 0; i < 4; i++) { float k = float(i) - 1.5; d = min(d, lock_(h, vec3(0.2 * k, 0.95, 0.40), vec3(0.4 * k, 1.05, 0.95), vec3(0.62 * k + 0.1, 0.28, 0.98), 0.17, k + 9.0)); } r = U(r, O(d * 0.12, 5.0));
  // jacket with a lit seam
  float j = limb(p, f.chest - (f.neck - f.chest) * 0.7, f.chest + (f.neck - f.chest) * 0.5, 0.155, 0.135); j = smin(j, limb(p, f.shL, f.shR, 0.082, 0.082), 0.08); j = smin(j, min(limb(p, f.shL, f.elL, 0.082, 0.070), limb(p, f.shR, f.elR, 0.082, 0.070)), 0.04); j = smin(j, min(limb(p, f.elL, f.haL, 0.072, 0.058), limb(p, f.elR, f.haR, 0.072, 0.058)), 0.03); j += 0.010 * sin(dot(p, vec3(40, 55, 30)) + 4.0 * noise(p * 9.0));
  r = U(r, O(j, 2.0)); r = U(r, O(torus(toLocal(p, f.neck, vec3(0, -0.4, 1), normalize(f.head - f.chest)), 0.088, 0.036), 2.0)); vec3 c = toLocal(p, f.chest, vec3(0, -0.5, 1), f.neck - f.chest); r = U(r, O(max(abs(j) - 0.006, abs(c.x) - 0.010 + step(c.z, 0.0)), 4.0)); r = U(r, O(max(abs(j) - 0.006, abs(length(p - f.elL) - 0.13) - 0.006), 10.0)); r = U(r, O(max(abs(j) - 0.006, abs(length(p - f.elR) - 0.10) - 0.006), 10.0));
  // boots with coils
  for (int s = 0; s < 2; s++) { vec3 k = s == 0 ? f.knL : f.knR, e = s == 0 ? f.ftL : f.ftR; vec3 toe = s == 0 ? normalize(vec3(0, -0.85, -0.5)) : normalize(vec3(0, -0.25, 1)); float g = limb(p, mix(k, e, 0.35), e, 0.080, 0.066); g = smin(g, limb(p, e, e + toe * 0.15, 0.062, 0.050), 0.03); r = U(r, O(g, 6.0)); vec3 sole = normalize(e - k); r = U(r, O(limb(p, e + sole * 0.062 - toe * 0.03, e + sole * 0.058 + toe * 0.16, 0.026, 0.022), 4.0)); r = U(r, O(torus(toLocal(p, mix(k, e, 0.42), vec3(0.1, 0.4, 1), e - k), 0.080, 0.012), 4.0)); }
  // two scarf tails
  for (int i = 0; i < 2; i++) { float s = float(i); vec3 A = f.neck + vec3(0.0, 0.03, -0.09), B = A + vec3(-0.15 + 0.3 * s, 0.20 - 0.1 * s, -0.6), C = A + vec3(0.10 - 0.25 * s, 0.10 + 0.22 * s, -1.25 + 0.2 * s); vec2 q = bezier(p, A, B, C); float t = q.y; vec3 e = p - mix(mix(A, B, t), mix(B, C, t), t); e.x += 0.03 * sin(t * 18.0 + s); float w = 0.045 + 0.05 * t; r = U(r, O(max(length(e) - w, max(abs(e.x) - 0.011, dot(p - C, normalize(C - B)) + 0.10 - 1.4 * abs(e.y))) * 0.45, 7.0)); } return r;
}
vec4 map(vec3 p) {
  vec3 q = p; q.xz = rot(-0.95) * q.xz; float bd = box(q - vec3(0, 1.12, -0.25), vec3(0.75, 0.82, 1.35), 0.0); vec4 r = bd > 0.25 ? O(bd, 2.0) : girl(q);
  // the roof she left (lower left) and the one she wants (lower right)
  vec3 a = p - vec3(-1.75, -0.55, -0.6); a.xz = rot(0.35) * a.xz; float d = box(a - vec3(0, -3.0, 0), vec3(0.95, 3.0, 1.2), 0.03); d = min(d, box(a - vec3(0, 0.03, 0), vec3(1.0, 0.07, 1.25), 0.02)); d = min(d, box(a - vec3(-0.35, 0.3, -0.5), vec3(0.3, 0.3, 0.3), 0.03)); a = p - vec3(1.95, -0.35, 0.2); a.xz = rot(-0.3) * a.xz; d = min(d, box(a - vec3(0, -3.0, 0), vec3(0.95, 3.0, 1.1), 0.03)); d = min(d, box(a - vec3(0, 0.03, 0), vec3(1.0, 0.07, 1.15), 0.02)); d = min(d, cyl(a - vec3(0.35, 0.35, -0.3), 0.2, 0.4, 0.02)); return U(r, O(d, 8.0));
}
float detail(vec3 p, float id, vec3 n) { if (id == 5.0) return 0.012 * strands(p, vec3(-0.8, 0.0, -0.6), 40.0); if (id == 8.0) return 0.02 * bricks(vec2(p.x + p.z, p.y) * vec2(5.0, 10.0)).x; return 0.012 * fbm(p * 16.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 1.0) return mSkin(vec3(0.55, 0.30, 0.20)); if (id == 2.0) { Mat m = mCloth(p, vec3(0.60, 0.13, 0.025)); m.rough = 0.45; return m; } if (id == 3.0) return mCloth(p, vec3(0.045, 0.045, 0.085)); if (id == 4.0) return mNeon(vec3(1.0, 0.42, 0.08), 4.0); if (id == 10.0) return mNeon(vec3(0.1, 0.8, 1.0), 1.8);
  if (id == 5.0) { Mat m = mFur(p * 3.0, vec3(0.03, 0.10, 0.16), vec3(0.10, 0.55, 0.65)); m.wear = 0.5; return m; } if (id == 6.0) return mSteel(p, vec3(0.42, 0.44, 0.52)); if (id == 7.0) { Mat m = mCloth(p, vec3(0.85, 0.16, 0.03)); m.emi = vec3(0.45, 0.06, 0.02); return m; } if (id == 9.0) return mat(vec3(0.03), 0.4);
  Mat m = mStone(p, vec3(0.055, 0.05, 0.085), 2.0); if (abs(n.y) < 0.4) m.emi = vec3(1.0, 0.45, 0.15) * 0.7 * windows(vec2(p.x + p.z, p.y) * vec2(3.4, 2.4) + 0.3, 0.28, 3.0); return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  mat2 R = rot(0.95); vec3 a = vec3(0.12, 0.62, -0.72), b = vec3(-0.10, 0.50, 0.52); a.xz = R * a.xz; b.xz = R * b.xz; col += halo(ro, rd, t, a, 0.16, vec3(2.4, 0.8, 0.15)) + halo(ro, rd, t, b, 0.12, vec3(2.0, 0.7, 0.15)); col += haloLine(ro, rd, t, a, a + vec3(-1.8, -0.55, -0.1), 0.05, vec3(2.4, 0.75, 0.12));
  vec2 s = uv - vec2(-0.30, -0.22); vec2 e = rot(0.45) * s; if (e.x < 0.05) { vec2 g = e; g.y /= 0.25 + abs(e.x) * 0.9; embers(g + 3.0, 5.0, 7.0, 0.0055, vec2(1.0, 0.1), vec3(3.2, 1.1, 0.2) * smoothstep(0.55, 0.1, abs(g.y)), 1.6, col, z); } rain(uv, 5.0, 0.22, 0.30, vec3(0.10, 0.10, 0.16), col);
}
