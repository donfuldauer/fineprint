// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Kaida-9, Storm Circuit: a porcelain android hangs in her own thunderhead, nine conductors blazing behind her.
//@ focus 0.5 0.36 0.36
//@ exposure 1.0
//@ contrast 0.5
#define STEPS 220
#define STEPK 0.75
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
const vec3 HALO = vec3(0.02, 1.62, -0.42);
Fig pose() {
  Fig f = figStand(); f.w = 0.86; f.hip = vec3(0.03, 0.98, 0.0); f.chest = vec3(-0.01, 1.30, 0.05); f.neck = vec3(-0.01, 1.47, 0.03); f.head = vec3(0.0, 1.685, 0.06); f.face = normalize(vec3(0.22, -0.10, 1));
  f.shL = vec3(0.185, 1.40, 0.03); f.elL = vec3(0.43, 1.25, -0.02); f.haL = vec3(0.60, 1.06, 0.26); f.shR = vec3(-0.185, 1.44, 0.03); f.elR = vec3(-0.42, 1.62, 0.02); f.haR = vec3(-0.40, 1.93, 0.16);
  f.hpL = vec3(0.11, 0.93, 0); f.hpR = vec3(-0.06, 0.93, 0); f.knL = vec3(0.20, 0.70, 0.34); f.ftL = vec3(0.17, 0.30, 0.08); f.knR = vec3(-0.09, 0.47, 0.05); f.ftR = vec3(-0.10, 0.06, -0.16); return f;
}
void scene() {
  Fig f = pose(); S.ro = vec3(-0.35, 0.78, 4.4); S.ta = vec3(0.02, 1.45, 0.0); S.focal = 3.25; S.roll = 0.07; S.far = 60.0; S.keyDir = dirAz(-52.0, 40.0); S.keyCol = vec3(1.15, 1.75, 2.5); S.keySoft = 0.05; S.rimDir = dirAz(150.0, 15.0); S.rimCol = vec3(4.0, 0.6, 0.3);
  S.skyCol = vec3(0.06, 0.12, 0.28); S.groundCol = vec3(0.24, 0.05, 0.05); S.ao = 0.10; S.lp[0] = HALO + vec3(0, 0.1, -0.1); S.lc[0] = vec3(4.0, 0.7, 0.3); S.lr[0] = 0.25; S.lp[1] = f.haR + vec3(0, 0.10, 0.10); S.lc[1] = vec3(2.5, 6.0, 9.0); S.lr[1] = 0.09; S.lp[2] = f.haL + vec3(0, 0.05, 0.12); S.lc[2] = S.lc[1]; S.lr[2] = 0.08;
}
vec3 sky(vec3 rd) {
  vec3 d = normalize(HALO - S.ro), q = toLocal(rd, vec3(0), d, vec3(0, 1, 0)); float r = length(q.xy), a = atan(q.y, q.x) - 0.9 / (r + 0.10); vec2 s = vec2(cos(a), sin(a)) * (r + 0.05); float n = fbm2(warp2(s * 7.0 + 5.0, 1.5, 0.4), 6), b = billow2(s * 9.0 + 2.0, 5);
  vec3 c = mix(vec3(0.006, 0.010, 0.035), vec3(0.035, 0.085, 0.25), smoothstep(0.35, 0.72, n)) + vec3(0.10, 0.22, 0.50) * pow(b, 2.0) * smoothstep(0.55, 0.1, r); c += vec3(1.0, 0.14, 0.05) * (0.16 * exp(-r * 7.0) + 0.10 * smoothstep(0.45, 0.8, n) * exp(-r * 4.0)); c *= smoothstep(0.75, 0.25, r) * 0.75 + 0.25;
  if (rd.y < 0.02) { vec3 g = skyline(rd + vec3(0, 0.23, 0), vec3(0.01, 0.015, 0.05), vec3(0.07, 0.05, 0.14), vec3(0.15, 0.75, 1.0), vec3(1.0, 0.25, 0.2), 0.22, 91.0); c = mix(c, g, smoothstep(0.02, -0.07, rd.y)); } return c;
}
// 0 porcelain, 1 dark joints, 2 red light, 3 hair, 4 blue light, 5 gold, 6 conductor, 7 cloth, 8 eyes
vec4 kaida(vec3 p) {
  Fig f = pose(); float b = figBody(p, f); vec4 r = O(b, 1.0); vec3 h = toLocal(p, f.head, f.face, vec3(0.08, 1, 0)) / 0.128; float d, g = 1e3, l = 1e3;
  // head: mask, seams, cheeks, ear fins
  if (length(h) < 4.8) {
    float fc = face(h); d = fc; d = max(d, 0.018 - abs(abs(h.x) - 0.46 - 0.10 * h.y) + step(-0.18, h.y) * 9.0); r = U(r, O(d * 0.128, 0.0)); r = U(r, O((fc + 0.03) * 0.128, 1.0)); r = U(r, O(eyes((h - vec3(0, 0.045, 0.02)) * vec3(1.0, 1.0, 1.0)) * 0.128, 8.0)); r = U(r, O(octa((h - vec3(0, 0.62, 0.90)) * vec3(1.7, 1.0, 1.6), 0.17) * 0.128 * 0.6, 2.0));
    vec3 a = vec3(abs(h.x), h.yz); d = cyl((a - vec3(0.86, 0.0, -0.05)).yxz, 0.34, 0.14, 0.05); vec3 e = toLocal(a, vec3(0.98, 0.1, -0.1), vec3(0.45, 1.0, -0.65), vec3(1, 0, 0)); d = min(d, max(max(abs(e.y) - 0.045, abs(e.x) - 0.22 * (1.0 - e.z / 1.35)), abs(e.z - 0.6) - 0.68) * 0.8); r = U(r, O(d * 0.128, 0.0)); r = U(r, O(torus((a - vec3(1.0, 0.0, -0.05)).yxz, 0.20, 0.035) * 0.128, 4.0));
    // hair: a corona of locks lifted by charge
    d = ellipsoid(h - vec3(0, 0.38, -0.30), vec3(0.94, 0.86, 0.98)); d = smax(d, h.z * 0.75 + 0.55 * h.y - 0.92, 0.08);
    for (int i = 0; i < 15; i++) { float k = float(i) - 7.0, u = k / 7.0, s = sin(k * 4.1); vec3 A = vec3(0.72 * u, 0.62 + 0.30 * cos(u * 1.5), -0.10 - 0.25 * abs(s)); vec3 dr = vec3(sin(u * 1.75), 0.35 + 0.75 * cos(u * 1.75), -0.25); float L = 2.5 + 0.9 * s; d = min(d, lock_(h, A, A + dr * L * 0.5 + vec3(0.25 * s, 0.25, -0.2), A + dr * L * vec3(1.05, 0.72, 1.0) + vec3(0.55 * sin(k * 2.3), -0.35 * abs(u) * L * 0.5, 0), 0.30, k)); }
    for (int i = 0; i < 6; i++) { float k = float(i) - 2.5; d = min(d, lock_(h, vec3(0.10 * k, 0.98, 0.25), vec3(0.34 * k + 0.12, 1.12, 0.85), vec3(0.40 * k + (k > 0.0 ? 0.10 : -0.08), 0.10 - 0.40 * step(2.0, abs(k)) + 0.2 * sin(k * 3.0), 0.90 - 0.09 * k * k), 0.165, k + 20.0)); }
    r = U(r, O(d * 0.128, 3.0));
  }
  // torso: breast plate, ribs of dark rubber, belly core
  vec3 up = normalize(f.neck - f.hip), c = toLocal(p, f.chest, vec3(0.06, -0.05, 1), up), m = vec3(abs(c.x), c.yz); vec3 v = c; v.z -= 0.030 * smoothstep(0.10, 0.0, m.x); d = ellipsoid(v - vec3(0, 0.02, 0.02), vec3(0.166, 0.150, 0.150)); d = smin(d, ellipsoid(c - vec3(0, 0.085, 0.0), vec3(0.172, 0.085, 0.130)), 0.05); d = smin(d, ellipsoid(c - vec3(0, -0.09, 0.02), vec3(0.115, 0.10, 0.09)), 0.05); d = smin(d, limb(p, mix(f.chest, f.shL, 0.55), mix(f.chest, f.shR, 0.55), 0.102, 0.102), 0.05); d = max(d, 0.005 - abs(c.y - 0.055 - 0.45 * m.x) - step(c.z, 0.0)); d = max(d, 0.005 - abs(m.x - 0.055 + 0.35 * c.y) - step(c.z, 0.0) - step(0.03, c.y)); d = max(d, -(length(c.xy - vec2(0, -0.005)) - 0.040)); d = max(d, -(c.y + 0.155 - 0.35 * m.x)); r = U(r, O(d, 0.0)); r = U(r, O(ellipsoid(c - vec3(0, -0.005, 0.158), vec3(0.036, 0.036, 0.030)), 2.0));
  r = U(r, O(torus(toLocal(p, f.neck - vec3(0, 0.015, 0), vec3(0, 0, 1), up), 0.066, 0.015), 5.0)); for (int i = 0; i < 4; i++) { float k = float(i); vec3 o = mix(f.hip, f.chest, 0.52 - 0.12 * k); vec3 e = toLocal(p, o, vec3(0, 0, 1), up); r = U(r, O((abs(length(e.xz * vec2(1.0, 1.25)) - 0.094 - 0.004 * k) - 0.012 + abs(e.y) * 0.4) * 0.8, 1.0)); }
  // hips: split skirt armour
  { vec3 e = toLocal(p, f.hip, vec3(0, 0, 1), up), a = vec3(abs(e.x), e.yz); d = max(ellipsoid(e - vec3(0, -0.02, 0), vec3(0.165, 0.125, 0.135)), abs(e.y + 0.01) - 0.075 - 0.4 * max(0.05 - a.x, 0.0)); r = U(r, O(d, 0.0)); r = U(r, O(max(abs(d) - 0.004, abs(e.y - 0.055) - 0.007), 5.0)); vec3 k = a - vec3(0.155, -0.10, -0.01); k.xy = rot(-0.38) * k.xy; r = U(r, O(max(abs(length(k.xz * vec2(1.0, 0.75) + vec2(0.08, 0)) - 0.095) - 0.008, max(abs(k.y) - 0.12 + 1.2 * k.z * k.z * 8.0, -k.x - 0.02)) * 0.8, 0.0)); }
  // limbs
  for (int s = 0; s < 2; s++) {
    vec3 sh = s == 0 ? f.shL : f.shR, el = s == 0 ? f.elL : f.elR, ha = s == 0 ? f.haL : f.haR, hp = s == 0 ? f.hpL : f.hpR, kn = s == 0 ? f.knL : f.knR, ft = s == 0 ? f.ftL : f.ftR; float sx = s == 0 ? 1.0 : -1.0;
    d = limb(p, mix(sh, el, 0.30), mix(sh, el, 0.82), 0.047, 0.038); vec3 q = toLocal(p, sh, vec3(0, 0.1, 1), normalize(vec3(sx * 0.9, 0.55, 0))); d = min(d, max(abs(ellipsoid(q - vec3(0, -0.03, 0), vec3(0.090, 0.115, 0.095))) - 0.008, -q.y - 0.01)); d = min(d, max(abs(ellipsoid(q - vec3(sx * 0.0, 0.015, 0), vec3(0.108, 0.120, 0.112))) - 0.007, 0.045 - q.y)); g = min(g, max(abs(ellipsoid(q - vec3(0, 0.015, 0), vec3(0.108, 0.120, 0.112))) - 0.010, abs(q.y - 0.045) - 0.006));
    // gauntlet with coils
    vec3 w = toLocal(p, el, ha - el, vec3(0, 0, 1)); float L = length(ha - el), t = sat(w.z / L); float gt = max(length(w.xy) - mix(0.040, 0.066, smoothstep(0.1, 0.75, t)), abs(w.z - L * 0.50) - L * 0.34) * 0.8; gt = max(gt, 0.005 - abs(abs(w.x) - 0.022)); d = min(d, gt); g = min(g, torus(vec3(w.x, w.z - L * 0.86, w.y), 0.060, 0.009)); l = min(l, torus(vec3(w.x, w.z - L * 0.92, w.y), 0.058, 0.008)); l = min(l, torus(vec3(w.x, w.z - L * 0.14, w.y), 0.050, 0.007));
    // hand: spread fingers
    vec3 fw = normalize(ha - el), sd = normalize(cross(fw, vec3(0.1, 0.2, 1.0))); float hd = ellipsoid(toLocal(p, ha + fw * 0.02, fw, sd), vec3(0.020, 0.036, 0.042)); for (int i = 0; i < 4; i++) { float k = float(i) - 1.5; vec3 a0 = ha + fw * 0.05 + sd * k * 0.017, a1 = a0 + fw * 0.045 + sd * k * 0.014 + vec3(0, 0, 0.012); hd = min(hd, limb(p, a0, a1, 0.0105, 0.0095)); hd = min(hd, limb(p, a1, a1 + fw * 0.034 + sd * k * 0.006 + vec3(0, 0, 0.026), 0.0095, 0.005)); } hd = min(hd, limb(p, ha + sd * 0.03, ha + sd * 0.070 + fw * 0.045 + vec3(0, 0, 0.02), 0.011, 0.006)); r = U(r, O(hd, 1.0));
    r = U(r, O(limb(p, mix(hp, kn, 0.22), mix(hp, kn, 0.80), 0.080, 0.056), 9.0)); l = min(l, torus(toLocal(p, mix(hp, kn, 0.55), vec3(0, 0.1, 1), kn - hp), 0.071, 0.005)); d = min(d, ellipsoid(toLocal(p, kn + normalize(kn - mix(hp, ft, 0.5)) * 0.018, kn - mix(hp, ft, 0.5), vec3(0, 1, 0)), vec3(0.046, 0.066, 0.048))); d = min(d, limb(p, kn + normalize(kn - mix(hp, ft, 0.5)) * 0.05, mix(kn, ft, 0.55) + normalize(kn - mix(hp, ft, 0.5)) * 0.045, 0.026, 0.012)); d = min(d, limb(p, mix(kn, ft, 0.18), mix(kn, ft, 0.92), 0.062, 0.036)); vec3 z = toLocal(p, mix(kn, ft, 0.55), ft - kn, vec3(0, 0, 1)); l = min(l, torus(vec3(z.x, z.z, z.y), 0.056, 0.006)); d = min(d, limb(p, ft, ft + vec3(0.0, -0.15, 0.05), 0.040, 0.012)); r = U(r, O(d, 0.0));
  }
  r = U(r, O(g, 5.0)); r = U(r, O(l, 4.0)); return r;
}
vec4 map(vec3 p) {
  float bd = box(p - vec3(0.05, 1.12, 0.0), vec3(0.85, 1.25, 0.60), 0.0); vec4 r = bd > 0.2 ? O(bd, 1.0) : kaida(p);
  // nine conductors on a broken ring
  vec3 q = (p - HALO) / 0.92; q.xy = rot(-0.12) * q.xy; float R = length(q.xy); if (abs(q.z) < 0.35 && R < 1.35) { float id; vec2 k = polar(rot(-PI * 0.5) * q.xy, 9.0, id); float d = box(vec3(k.x - 0.90, k.y, q.z), vec3(0.17, 0.026, 0.026), 0.008); d = min(d, max(abs(k.y) * 1.0 + (k.x - 1.24) * 0.22, max(1.05 - k.x, abs(q.z) - 0.014)) * 0.85); r = U(r, O(d, 6.0)); r = U(r, O(box(vec3(k.x - 0.88, k.y, q.z - 0.028), vec3(0.12, 0.008, 0.006), 0.0), 2.0)); r = U(r, O(min(cyl(vec3(k.x - 0.735, k.y, q.z).yxz, 0.042, 0.018, 0.005), cyl(vec3(k.x - 1.055, k.y, q.z).yxz, 0.040, 0.014, 0.005)), 5.0)); float arc = max(abs(R - 0.70) - 0.011, abs(q.z) - 0.014); arc = max(arc, 0.030 - abs(k.y)); r = U(r, O(arc, 2.0)); r = U(r, O(max(max(abs(R - 0.655) - 0.010, abs(q.z) - 0.02), abs(k.y) - 0.14), 5.0)); } else r.x = min(r.x, max(max(abs(q.z) - 0.10, R - 1.27), 0.12));
  // torn storm-cloth from the hips
  if (p.y < 1.25) { for (int i = 0; i < 2; i++) { float s = i == 0 ? 1.0 : -1.0; vec3 e = p; float d = cape(e, vec3(0.03 + s * 0.13, 1.00, -0.10), 0.11, 0.26, 1.05, vec3(s * 0.34, 0.0, -0.40), 1.6, 3.0 + s); d = max(d, 0.55 * (0.12 * noise(vec3(e.x * 14.0, e.y * 3.0, s)) + e.y * -0.0 - (e.y + 0.05) * 0.8)); r = U(r, O(d, 7.0)); } } if (p.y < 1.05) { float d = cape(p, vec3(0.03, 0.965, 0.145), 0.062, 0.115, 0.80, vec3(-0.16, 0.0, 0.10), 0.45, 7.0); r = U(r, O(d, 7.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 3.0) return 0.004 * strands(p, p - vec3(0, 1.62, 0), 70.0); if (id == 0.0) return 0.0012 * fbm(p * 20.0, 3); return 0.003 * fbm(p * 30.0, 3); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mat(mix(vec3(0.40, 0.44, 0.54), vec3(0.62, 0.63, 0.70), fbm(p * 6.0, 3)), 0.20); m.sss = 0.25; m.wear = 0.3; m.ink = 1.0; Fig f = pose(); vec3 c = toLocal(p, f.chest, vec3(0.06, -0.05, 1), normalize(f.neck - f.hip)); float e = 0.055 + 0.45 * abs(c.x) - c.y, w = abs(c.x) - 0.055 + 0.35 * c.y; if (length(c) < 0.26 && c.y > -0.17) { if (e > 0.0 && w > 0.0) { m.col = vec3(0.025, 0.055, 0.20); m.metal = 0.4; } if (abs(e) < 0.012) { m.col = vec3(0.95, 0.55, 0.18); m.metal = 1.0; m.rough = 0.3; } } return m; } if (id == 1.0) { Mat m = mat(vec3(0.020, 0.022, 0.035), 0.32); m.metal = 0.3; return m; } if (id == 2.0) return mNeon(vec3(1.0, 0.16, 0.06), 3.6); if (id == 4.0) return mNeon(vec3(0.20, 0.75, 1.0), 3.2); if (id == 8.0) return mNeon(vec3(0.45, 0.88, 1.0), 3.8); if (id == 5.0) return mGold(p); if (id == 6.0) return mSteel(p, vec3(0.34, 0.36, 0.46));
  if (id == 9.0) { Mat m = mat(vec3(0.030, 0.050, 0.14), 0.24); m.metal = 0.4; m.wear = 0.8; return m; }
  if (id == 3.0) { float t = smoothstep(0.10, 0.42, length(p - vec3(0, 1.66, 0.02))); Mat m = mFur(p * 6.0, vec3(0.16, 0.22, 0.38), vec3(0.55, 0.64, 0.85)); m.col = mix(m.col, vec3(0.08, 0.45, 0.95), t * 0.75); m.emi = vec3(0.04, 0.38, 1.0) * t * 0.9; m.wear = 0.5; m.ink = 0.8; return m; } Mat m = mCloth(p, mix(vec3(0.50, 0.024, 0.025), vec3(0.05, 0.015, 0.05), smoothstep(0.9, 0.2, p.y))); return m;
}
vec2 toUv(vec3 p) { vec3 fw = normalize(S.ta - S.ro), rt = normalize(cross(fw, vec3(sin(S.roll), cos(S.roll), 0))), up = cross(rt, fw); p -= S.ro; return vec2(dot(p, rt), dot(p, up)) / dot(p, fw) * S.focal; }
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  Fig f = pose(); vec2 a = toUv(f.haR + vec3(-0.01, 0.11, 0.03)), b = toUv(f.haL + vec3(0.05, -0.05, 0.08)); float behind = step(20.0, t); float o = 1.2 * bolt2(uv, a, vec2(-0.40, 1.08), 3.0, 0.08, 0.013) + 0.7 * bolt2(uv, a, vec2(-0.74, 0.62), 5.0, 0.06, 0.007) + 0.5 * bolt2(uv, a, vec2(-0.05, 1.05), 6.0, 0.07, 0.006) * behind;
  o += 0.9 * bolt2(uv, b, vec2(0.60, -0.62), 8.0, 0.07, 0.008) + 0.6 * bolt2(uv, b, vec2(0.76, 0.10), 9.0, 0.05, 0.006) + behind * (0.7 * bolt2(uv, vec2(0.30, 1.05), vec2(0.74, 0.35), 14.0, 0.08, 0.007) + 0.5 * bolt2(uv, vec2(0.52, 0.70), vec2(0.40, 0.42), 15.0, 0.05, 0.005)); col += mix(vec3(0.16, 0.48, 1.0), vec3(0.85, 0.95, 1.0), sat(o * 0.2)) * min(o, 7.0) * 0.60;
  col += halo(ro, rd, t, f.haR + vec3(0, 0.08, 0.05), 0.07, vec3(0.3, 0.9, 1.5)) + halo(ro, rd, t, f.haL + vec3(0.03, 0, 0.08), 0.06, vec3(0.5, 1.4, 2.3)); embers(uv, 4.0, 5.0, 0.0034, vec2(0.3, 1.0), vec3(2.8, 0.6, 0.2), 2.5, col, z); embers(uv, 6.0, 4.0, 0.0026, vec2(-0.6, 1.0), vec3(0.4, 1.2, 2.4), 2.0, col, z); rain(uv, 3.0, 0.16, 0.22, vec3(0.10, 0.14, 0.24), col);
}
