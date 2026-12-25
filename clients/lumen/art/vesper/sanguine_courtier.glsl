// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Sanguine Courtier: a masked nobleman raises a glass that glows like a heart.
//@ focus 0.5 0.36 0.36
//@ exposure 1.0
//@ contrast 0.55
//@ vignette 0.85
//@ inkCol 0.10 0.02 0.05
#define STEPS 190
#define STEPK 0.8

const vec3 GL = vec3(0.265, 1.50, 0.36);
void scene() {
  S.ro = vec3(0.10, 1.50, 3.3); S.ta = vec3(0.045, 1.535, 0.0); S.focal = 4.5; S.far = 30.0;
  S.keyDir = normalize(vec3(-0.75, 0.55, 0.50)); S.keyCol = vec3(2.3, 1.45, 1.05); S.keySoft = 0.10; S.rimDir = normalize(vec3(0.70, 0.45, -0.65)); S.rimCol = vec3(2.4, 0.55, 0.60);
  S.skyCol = vec3(0.085, 0.045, 0.075); S.groundCol = vec3(0.07, 0.012, 0.020); S.ao = 0.10; S.fogCol = vec3(0.030, 0.007, 0.016); S.fog = 0.050;
  S.lp[0] = GL + vec3(0, 0.02, 0.02); S.lc[0] = vec3(3.0, 0.32, 0.28); S.lr[0] = 0.12; S.lp[1] = vec3(-0.45, 2.1, -0.7); S.lc[1] = vec3(2.2, 1.0, 0.4); S.lr[1] = 0.4;
}
vec3 sky(vec3 rd) { return vec3(0.03, 0.006, 0.014); }
// 0 wall, 1 coat, 2 gold, 3 skin, 4 mask, 5 collar, 6 glass, 7 blood, 8 hair, 9 lace, 10 eye, 11 flame, 12 drape
vec4 map(vec3 p) {
  vec3 m = vec3(abs(p.x), p.yz); vec4 r = O(p.z + 3.2, 0.0);
  // hall: drapes, tall arch, chandelier
  { float z = p.z + 2.55 + 0.09 * sin(p.x * 13.0) + 0.05 * sin(p.x * 29.0 + 1.0); float open_ = 0.52 + 0.55 * sq(sat((p.y - 0.9) / 2.2)) * -0.5 + 0.16 * sin(p.y * 1.5); r = U(r, O(max(abs(z) - 0.03, open_ - m.x) * 0.55, 12.0)); r = U(r, O(extrude(abs(lancet2(p.xy - vec2(0, 0.2), 0.42, 1.65)) - 0.05, p.z + 3.05, 0.12), 2.0)); vec3 c = p - vec3(-0.02, 2.42, -1.75); float d = torus(c, 0.52, 0.018); d = min(d, torus(c - vec3(0, 0.20, 0), 0.28, 0.014)); float id; vec2 k = polar(c.xz, 10.0, id); d = min(d, cyl(vec3(k.x - 0.52, c.y - 0.07, k.y), 0.017, 0.07, 0.004)); r = U(r, O(d, 2.0)); r = U(r, O(ellipsoid(vec3(k.x - 0.52, c.y - 0.175, k.y), vec3(0.013, 0.032, 0.013)), 11.0)); }
  float bd = box(p - vec3(0.02, 1.35, 0.05), vec3(0.55, 0.85, 0.60), 0.0); if (bd > 0.15) return U(r, O(bd, 1.0));
  Fig f = figStand(); f.head = vec3(-0.035, 1.665, 0.055); f.face = vec3(0.30, -0.06, 1); f.neck = vec3(-0.01, 1.49, 0.0); f.w = 0.92; f.haL = GL + vec3(0.012, -0.115, 0.01); f.elL = vec3(0.36, 1.13, 0.22); f.haR = vec3(-0.12, 1.12, 0.26); f.elR = vec3(-0.36, 1.12, 0.02);
  float d = figBody(p, f); d = min(d, limb(p, vec3(0, 1.1, 0), vec3(0, 1.36, 0.01), 0.135, 0.165)); d = smin(d, limb(m, vec3(0.05, 1.45, 0), vec3(0.20, 1.43, 0), 0.05, 0.085), 0.05); d = min(d, limb(p, f.elL, mix(f.elL, f.haL, 0.72), 0.066, 0.058)); d = min(d, limb(p, f.shL, f.elL, 0.078, 0.066)); d = min(d, limb(p, f.shR, f.elR, 0.078, 0.066)); r = U(r, O(d, 1.0));
  // pale throat, face, half mask
  r = U(r, O(limb(p, f.neck + vec3(0, -0.02, 0.01), f.head + vec3(0, -0.06, 0), 0.054, 0.052), 3.0)); vec3 h = toLocal(p, f.head, f.face, vec3(0.03, 1, 0)) / 0.122, a = vec3(abs(h.x), h.yz); float fc = face(h); fc = smin(fc, limb(a, vec3(0.62, -0.35, 0.25), vec3(0.10, -0.95, 0.62), 0.12, 0.10), 0.12); r = U(r, O(fc * 0.122, 3.0));
  d = max(fc - 0.055, -(h.y + 0.17 - 0.30 * sat(a.x - 0.25) + 0.10 * smoothstep(0.12, 0.0, a.x))); d = max(d, h.y - 0.42 - 0.34 * a.x * a.x * 1.6); d = max(d, 0.12 - h.z); d = max(d, -ellipsoid(a - vec3(0.34, 0.07, 0.90), vec3(0.19, 0.075, 0.4))); d = min(d, limb(a, vec3(0.72, 0.62, 0.45), vec3(1.05, 1.02, 0.20), 0.10, 0.015)); r = U(r, O(d * 0.122 * 0.8, 4.0)); r = U(r, O(ellipsoid(a - vec3(0.34, 0.06, 0.76), vec3(0.15, 0.06, 0.08)) * 0.122, 10.0));
  // hair swept back, long behind
  d = 1e3; for (int i = 0; i < 11; i++) { float k = float(i) - 5.0; vec3 o = vec3(0.155 * k, 0.86 - 0.022 * k * k, 0.52 - 0.035 * k * k); d = min(d, lock_(h, o, vec3(0.20 * k, 1.45 - 0.045 * k * k, -0.35), vec3(0.21 * k, -0.4, -1.25), 0.33, k)); } d = min(d, ellipsoid(h - vec3(0, 0.35, -0.25), vec3(0.90, 0.90, 0.90))); r = U(r, O(d * 0.122, 8.0));
  for (int i = 0; i < 2; i++) { float s = i == 0 ? -1.0 : 1.0; r = U(r, O(lock_(h, vec3(s * 0.58, 0.85, 0.40), vec3(s * 1.22, 0.2, 0.60), vec3(s * 0.92, -1.95, 0.55), 0.24, float(i)) * 0.122, 8.0)); }
  // high collar, pointed
  { vec3 q = p - vec3(-0.005, 1.40, -0.035); q.z += 0.16 * q.y; float t = sat(q.y / 0.44), an = atan(q.x, q.z), R = mix(0.135, 0.335, pow(t, 1.35)) * (1.0 + 0.030 * sin(an * 10.0)), top = 0.29 + 0.17 * smoothstep(0.75, 1.15, abs(an)) * smoothstep(2.3, 1.2, abs(an)) + 0.07 * smoothstep(2.4, 3.1, abs(an)); d = abs(length(q.xz) - R) - 0.007; d = max(d, max(q.y - top, -q.y - 0.02)); d = max(d, (0.72 - 0.10 * t - abs(an)) * length(q.xz)); r = U(r, O(d * 0.6, 5.0)); float e = length(vec2(length(q.xz) - R, q.y - top)) - 0.010; e = max(e, (0.72 - 0.10 * t - abs(an)) * length(q.xz)); r = U(r, O(e * 0.5, 2.0)); }
  // cravat, brooch, chain, epaulettes
  d = 1e3; for (int i = 0; i < 3; i++) { float k = float(i); d = min(d, cape(p, vec3(0.0, 1.455 - 0.050 * k, 0.150 + 0.010 * (2.0 - k)), 0.030 + 0.004 * k, 0.075 + 0.012 * k, 0.085 + 0.015 * k, vec3(0.0, 0.0, 0.022), 0.75, k * 2.0)); } r = U(r, O(d, 9.0)); r = U(r, O(gem(p - vec3(0.0, 1.462, 0.185), vec3(0.021, 0.026, 0.014), 2.0), 7.0)); r = U(r, O(torus((p - vec3(0, 1.462, 0.180)).xzy * vec3(1, 1, 0.85), 0.027, 0.0055), 2.0));
  d = 1e3; for (int i = 0; i < 4; i++) { float k = float(i); d = min(d, ellipsoid(p - vec3(0.052, 1.25 - 0.075 * k, 0.168 - 0.006 * k), vec3(0.013, 0.013, 0.008))); d = min(d, tube(p, vec3(0.055, 1.25 - 0.075 * k, 0.166), vec3(0.0, 1.235 - 0.075 * k, 0.186), vec3(-0.07, 1.26 - 0.075 * k, 0.158), 0.0045, 0.0045)); } d = min(d, ellipsoid(m - vec3(0.255, 1.495, 0.0), vec3(0.082, 0.018, 0.072))); { vec3 q = m - vec3(0.255, 1.46, 0); float an = rep(atan(q.x, q.z), 0.22); d = min(d, max(length(vec2(length(q.xz) - 0.078, an * 0.078)) - 0.0065, max(-q.y - 0.055, q.y - 0.03))); } r = U(r, O(d * 0.8, 2.0));
  // the hand and the glass
  { vec3 q = p - f.haL; d = ellipsoid(q - vec3(0.022, 0.0, -0.012), vec3(0.030, 0.045, 0.034)); d = smin(d, limb(q, vec3(0.02, -0.03, -0.01), f.elL - f.haL, 0.026, 0.036), 0.03); for (int i = 0; i < 4; i++) { float k = float(i) - 1.5; vec3 o = vec3(0.036, -0.022 * k + 0.004, 0.010); d = smin(d, tube(q, o, o + vec3(-0.012, 0.006, 0.052), vec3(-0.040, -0.021 * k + 0.012, 0.028), 0.0115, 0.0075), 0.008); } d = smin(d, tube(q, vec3(0.008, 0.02, -0.025), vec3(-0.045, 0.045, -0.02), vec3(-0.040, 0.055, 0.018), 0.013, 0.008), 0.012); r = U(r, O(d, 13.0)); d = robe(p, mix(f.elL, f.haL, 0.66), mix(f.elL, f.haL, 0.90), 0.045, 0.072, 1.4, 0.0, 1.0); r = U(r, O(d, 9.0));
    vec3 g = p - GL - vec3(-0.012, 0, 0.0); float y = g.y, l = length(g.xz); float bowl = ellipsoid(g - vec3(0, 0.020, 0), vec3(0.073, 0.095, 0.073)); r = U(r, O(max(ellipsoid(g - vec3(0, 0.020, 0), vec3(0.066, 0.088, 0.066)), g.y - 0.045 - 0.12 * g.x), 7.0)); d = max(abs(bowl) - 0.0035, y - 0.092); d = max(d, 0.045 + 0.12 * g.x - y - 0.012); r = U(r, O(d, 6.0)); d = max(l - 0.009 - 0.05 * exp(-abs(y + 0.215) * 55.0) - 0.022 * exp(-abs(y + 0.075) * 60.0), max(y + 0.068, -y - 0.218)); d = min(d, max(bowl - 0.006, y + 0.035 + 0.020 * cos(atan(g.x, g.z) * 6.0))); d = min(d, torus(g - vec3(0, 0.088, 0), 0.0535, 0.0045)); r = U(r, O(d * 0.7, 2.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 1.0) { vec2 u = warp2(p.xy * 9.0, 1.0, 0.3); float v = abs(sin(u.x * 2.2) * cos(u.y * 1.7) + 0.4 * sin(u.x * 4.4 + u.y * 3.0)); return 0.0035 * smoothstep(0.10, 0.03, abs(v - 0.45)); } if (id == 12.0) return 0.006 * strands(p, vec3(0, 1, 0), 30.0); if (id == 2.0) return 0.002 * fbm(p * 60.0, 3); if (id == 9.0) return 0.003 * fbm(p * 90.0, 3); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return mStone(p, vec3(0.07, 0.03, 0.04), 3.0); if (id == 1.0) { Mat m = mCloth(p, vec3(0.050, 0.018, 0.034)); vec2 u = warp2(p.xy * 9.0, 1.0, 0.3); float v = abs(sin(u.x * 2.2) * cos(u.y * 1.7) + 0.4 * sin(u.x * 4.4 + u.y * 3.0)); m.col = mix(m.col, vec3(0.13, 0.020, 0.040), smoothstep(0.10, 0.03, abs(v - 0.45)) * 0.8); m.rough = 0.6; return m; }
  if (id == 2.0) return mGold(p); if (id == 3.0) { Mat m = mSkin(vec3(0.62, 0.50, 0.48)); vec3 h = toLocal(p, vec3(-0.035, 1.665, 0.055), vec3(0.30, -0.06, 1), vec3(0.03, 1, 0)) / 0.122; m.col = mix(m.col, vec3(0.42, 0.03, 0.05), smoothstep(0.045, 0.015, abs(h.y + 0.585) - 0.045 * (1.0 - abs(h.x) * 4.0)) * step(abs(h.x), 0.19) * step(0.6, h.z)); return m; } if (id == 4.0) { Mat m = mGold(p); m.rough = 0.3; return m; }
  if (id == 5.0) { vec3 q = p - vec3(-0.005, 1.40, -0.035); bool in_ = dot(n.xz, q.xz) < 0.0; Mat m = mCloth(p, in_ ? vec3(0.62, 0.022, 0.050) : vec3(0.05, 0.015, 0.03)); m.sss = 1.0; return m; } if (id == 6.0) { Mat m = mCrystal(vec3(0.05, 0.006, 0.012), vec3(0.26, 0.09, 0.10)); return m; } if (id == 7.0) { Mat m = mNeon(vec3(1.0, 0.030, 0.045), 1.5); return m; }
  if (id == 13.0) { Mat m = mCloth(p, vec3(0.045, 0.020, 0.030)); m.rough = 0.4; return m; } if (id == 8.0) return mFur(p, vec3(0.22, 0.19, 0.22), vec3(0.62, 0.56, 0.58)); if (id == 9.0) { Mat m = mCloth(p, vec3(0.50, 0.43, 0.42)); return m; } if (id == 10.0) return mNeon(vec3(1.0, 0.07, 0.05), 2.0); if (id == 11.0) return mNeon(vec3(1.0, 0.62, 0.24), 4.0); Mat m = mCloth(p, vec3(0.11, 0.008, 0.022)); return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t + 0.1, GL, 0.12, vec3(0.30, 0.018, 0.02)); for (int i = 0; i < 10; i++) { float a = float(i) * TAU / 10.0; col += halo(ro, rd, t, vec3(-0.02, 2.60, -1.75) + 0.52 * vec3(cos(a), 0, sin(a)), 0.10, vec3(0.24, 0.10, 0.03)); }
  for (int i = 0; i < 7; i++) { float f = float(i); vec2 c = vec2(-0.62 + 1.24 * hash1(f + 40.0), 0.75 * hash1(f + 51.0) + 0.1); float R = 0.035 + 0.045 * hash1(f + 63.0), l = length(uv - c); if (t > 3.6) col += vec3(0.20, 0.07, 0.025) * smoothstep(R, R * 0.86, l) * (0.35 + 0.5 * smoothstep(R * 0.6, R, l)) * 0.6; }
  flakes(uv, 3.0, 2.0, 0.026, 0, vec3(0.80, 0.045, 0.075), vec3(0.32, 0.01, 0.03), 2.0, col, z); embers(uv, 5.0, 3.5, 0.0032, vec2(0.2, 1.0), vec3(1.4, 0.5, 0.2), 2.4, col, z);
}
