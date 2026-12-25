// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Countess Orsolya Vane: she descends on wings of her own cloak, crowned, unhurried, with the red moon behind her.
//@ focus 0.5 0.33 0.36
//@ exposure 1.0
//@ contrast 0.55
//@ inkCol 0.09 0.02 0.08
#define STEPS 220
#define STEPK 0.75

const vec3 MOON = vec3(0.02, 0.105, -1.0);
// wingBat() with ribs that stand clear of the membrane.
vec2 wingRib(vec3 p, float s, float fold) {
  p /= s; float bd = length(p - vec3(0.95, 0.05, 0)) - 1.6; if (bd > 0.3) return vec2(bd * s, 0); p.z += 0.25 * p.x * p.x - 0.25 * p.x;
  vec2 el = vec2(0.45, 0.18), wr = mix(vec2(0.85, 0.72), vec2(0.62, 0.62), fold); vec3 W = vec3(wr, 0); float b = min(limb(p, vec3(0), vec3(el, 0), 0.075, 0.05), limb(p, vec3(el, 0), W, 0.05, 0.045)); b = min(b, horn(p, W, W + vec3(-0.02, 0.16, 0.08), W + vec3(0.09, 0.24, 0.12), 0.04, 1.0));
  vec2 t[5]; t[0] = mix(vec2(2.05, 0.80), vec2(1.2, -0.65), fold); t[1] = mix(vec2(1.95, -0.10), vec2(0.98, -0.95), fold); t[2] = mix(vec2(1.50, -0.72), vec2(0.72, -1.05), fold); t[3] = mix(vec2(0.95, -0.85), vec2(0.42, -1.0), fold); t[4] = vec2(0.0, -0.55);
  float m = 1e3; vec2 o = wr;
  for (int i = 0; i < 4; i++) {
    b = min(b, limb(p, W, vec3(t[i], 0), 0.046, 0.014)); vec2 c = (t[i] + t[i + 1]) * 0.5, e = t[i + 1] - t[i]; vec2 org = i == 3 ? el : wr; float d2 = tri2(p.xy, org, t[i], t[i + 1]); if (i == 3) d2 = min(d2, min(tri2(p.xy, el, wr, t[3]), tri2(p.xy, vec2(0), el, t[4]))); float R = length(e) * 0.62; vec2 n = normalize(vec2(e.y, -e.x)); if (dot(n, c - org) < 0.0) n = -n;
    d2 = max(d2, R - length(p.xy - c - n * R * 0.72)); m = min(m, d2);
  }
  float z = p.z + 0.012 * sin(p.x * 9.0 - p.y * 5.0); m = length(max(vec2(m, abs(z) - 0.006), 0.0)) - 0.004; return b < m ? vec2(b * s * 0.85, 0) : vec2(m * s * 0.8, 1);
}
void scene() {
  S.ro = vec3(-0.10, 1.05, 5.6); S.ta = vec3(0.02, 1.40, 0.0); S.focal = 3.50; S.roll = 0.03; S.far = 70.0;
  S.keyDir = normalize(vec3(-0.62, 0.62, 0.62)); S.keyCol = vec3(1.95, 1.75, 2.35); S.keySoft = 0.07; S.rimDir = normalize(vec3(0.42, 0.42, -0.85)); S.rimCol = vec3(4.4, 0.75, 0.95);
  S.skyCol = vec3(0.110, 0.080, 0.170); S.groundCol = vec3(0.10, 0.022, 0.060); S.ao = 0.13; S.fogCol = vec3(0.040, 0.010, 0.040); S.fog = 0.020; S.fogY = 0.3;
  S.lp[0] = vec3(0.475, 1.47, 0.62); S.lc[0] = vec3(5.0, 0.55, 0.70); S.lr[0] = 0.17; S.lp[1] = vec3(0.10, 0.25, 0.55); S.lc[1] = vec3(0.9, 0.9, 2.6); S.lr[1] = 0.45;
}
vec3 sky(vec3 rd) {
  vec3 d = normalize(MOON); vec3 c = skyGrad(rd, vec3(0.012, 0.006, 0.030), vec3(0.105, 0.020, 0.055), vec3(0.03, 0.008, 0.025), 0.30) + stars(rd, 0.35) * smoothstep(0.15, 0.4, rd.y); vec4 m = moonDisc(rd, d, 0.205, vec3(1.15, 0.27, 0.17), 0.0); float a = acos(clamp(dot(rd, d), -1.0, 1.0)); c = mix(c, m.rgb * mix(1.0, 1.35, smoothstep(0.10, 0.205, a)), m.a); c += vec3(0.40, 0.050, 0.060) * exp(-max(a - 0.203, 0.0) * 14.0) * (1.0 - m.a);
  vec4 k = cumulus(rd, d, 2.5, 0.44, vec3(0.34, 0.055, 0.085), vec3(0.018, 0.007, 0.028), 9.4); return mix(c, k.rgb, k.a * 0.86 * smoothstep(0.14, 0.235, a + 0.05 * step(rd.y, 0.0)));
}
Fig pose() { Fig f = figStand(); f.hip = vec3(0.03, 1.02, -0.02); f.chest = vec3(-0.01, 1.33, 0.02); f.neck = vec3(-0.015, 1.50, 0.02); f.head = vec3(-0.03, 1.665, 0.055); f.face = vec3(-0.20, -0.09, 1); f.shL = vec3(0.150, 1.435, 0.01); f.shR = vec3(-0.170, 1.420, 0.02); f.elL = vec3(0.365, 1.25, 0.14); f.haL = vec3(0.455, 1.36, 0.42); f.elR = vec3(-0.40, 1.26, 0.03); f.haR = vec3(-0.64, 1.10, 0.20); return f; }
float hand(vec3 q, float curl) { float d = ellipsoid(q - vec3(0, 0, 0.022), vec3(0.024, 0.011, 0.032)); for (int i = 0; i < 4; i++) { float x = (float(i) - 1.5) * 0.0125; float L = 0.075 - 0.009 * abs(float(i) - 1.4); vec3 a = vec3(x, 0, 0.045); d = smin(d, tube(q, a, a + vec3(x * 0.6, 0.012 * curl, L * 0.6), a + vec3(x * 1.3, 0.040 * curl - 0.004, L), 0.0068, 0.0022), 0.006); } return smin(d, tube(q, vec3(0.018, 0, 0.01), vec3(0.044, 0.006, 0.03), vec3(0.046, 0.016 * curl, 0.060), 0.0075, 0.0024), 0.008); }
// gown: a flared bell of cloth that thins into mist. x distance, y 0..1 down the cloth
vec2 gown(vec3 p) { vec3 A = vec3(0.03, 1.10, 0.0), B = vec3(0.06, 0.42, 0.02), C = vec3(-0.42, -0.42, 0.28); vec2 h = bezier(p, A, B, C); float t = h.y; vec3 T = normalize(mix(B - A, C - B, t)), q = p - mix(mix(A, B, t), mix(B, C, t), t); vec3 X = normalize(cross(vec3(0, 0, 1), T)), Z = cross(T, X); float an = atan(dot(q, X), dot(q, Z)); float f = 0.55 * sin(an * 8.0 + 2.5 * t + 1.5 * sin(an * 2.0)) + 0.32 * sin(an * 15.0 - 3.0 * t) + 0.18 * sin(an * 27.0 + 5.0 * t); float R = (0.088 + 0.30 * smoothstep(0.0, 0.62, t) + 0.16 * t) * (1.0 + 0.16 * f * smoothstep(0.05, 0.5, t)); float d = h.x - R; d = max(d, dot(p - A, vec3(0.05, 1.0, 0.0))); return vec2(d * 0.55, t); }
// 0 gown, 1 bodice, 2 gold, 3 skin, 4 wing bone, 5 wing cloth, 6 hair, 7 blood, 8 eye, 9 collar, 10 far city, 11 bats, 12 ruby
vec4 map(vec3 p) {
  vec4 r = vec4(1e3, 0, 0, 0); float bd = box(p - vec3(0, 1.05, 0.0), vec3(1.75, 1.95, 1.05), 0.0); if (bd > 0.3) r = O(bd, 0.0); else {
    Fig f = pose(); vec3 m = vec3(abs(p.x + 0.010), p.yz);
    // cloak spread like the wings of a bat
    { vec3 q = p - vec3(-0.01, 1.42, -0.13); q.x = abs(q.x) - 0.05; q.xy = rot(-0.30) * q.xy; vec2 w = wingRib(q, 0.68, 0.0); r = O(w.x, w.y < 0.5 ? 4.0 : 5.0); }
    { vec2 g = gown(p); r = U(r, O(g.x, 0.0)); }
    if (p.y > 0.85) {
      float d = limb(p, f.hip + vec3(-0.01, 0.02, 0.01), mix(f.hip, f.chest, 0.45), 0.098, 0.072); d = smin(d, limb(p, mix(f.hip, f.chest, 0.45), f.chest + vec3(0, -0.01, 0), 0.072, 0.100), 0.05); d = smin(d, ball(m - vec3(0.052, 1.345, 0.078), 0.056), 0.035); float bod = max(d, p.y - 1.385 - 0.045 * smoothstep(0.0, 0.09, abs(m.x - 0.0)) + 0.03 * smoothstep(0.10, 0.16, m.x)); r = U(r, O(bod, 1.0));
      float sk = smin(d + 0.006, limb(p, f.shL, f.shR, 0.050, 0.050), 0.06); sk = smin(sk, limb(p, f.chest + vec3(0, 0.05, 0), f.neck, 0.070, 0.036), 0.05); sk = smin(sk, limb(p, f.neck + vec3(0, -0.02, 0), f.head + vec3(0, -0.05, -0.01), 0.036, 0.036), 0.03); float ar = smin(limb(p, f.shL, f.elL, 0.044, 0.032), limb(p, f.elL, f.haL, 0.033, 0.019), 0.02); ar = min(ar, smin(limb(p, f.shR, f.elR, 0.044, 0.032), limb(p, f.elR, f.haR, 0.033, 0.019), 0.02)); sk = smin(sk, ar, 0.03); sk = smin(sk, hand(toLocal(p, f.haL, normalize(vec3(0.02, 0.28, 1.0)), normalize(vec3(-0.25, 1.0, -0.2))), 1.2), 0.012); { vec3 q = toLocal(p, f.haR, normalize(vec3(-0.78, -0.25, 0.55)), normalize(vec3(-0.1, 1.0, 0.4))); q.x = -q.x; sk = smin(sk, hand(q, -0.5), 0.012); } r = U(r, O(sk, 3.0));
      // sheer sleeves that fall from the elbow
      d = robe(p, mix(f.shL, f.elL, 0.75), f.haL + vec3(0.0, -0.025, -0.05), 0.040, 0.085, 1.4, 0.0, 1.0); d = min(d, robe(p, mix(f.shR, f.elR, 0.75), f.haR + vec3(0.05, 0.0, -0.03), 0.040, 0.095, 1.4, 0.0, 2.0)); r = U(r, O(d, 1.0)); d = min(cape(p, mix(f.elL, f.haL, 0.55), 0.035, 0.11, 0.50, vec3(0.12, 0, -0.12), 1.0, 3.0), cape(p, mix(f.elR, f.haR, 0.55), 0.035, 0.13, 0.62, vec3(-0.10, 0, -0.15), 1.0, 5.0)); r = U(r, O(d, 1.0));
      vec3 h = toLocal(p, f.head, f.face, vec3(0.10, 1, 0)) / 0.108, a = vec3(abs(h.x), h.yz); float fc = face(h * vec3(1.06, 1.0, 1.0)); fc = smin(fc, ball(h - vec3(0, -0.88, 0.60), 0.13), 0.2); r = U(r, O(fc * 0.108 * 0.95, 3.0)); r = U(r, O(eyes((h - vec3(0, 0.0, 0.01)) * vec3(1.06, 1.25, 1.0)) * 0.108 * 0.8, 8.0));
      // hair streaming to the right
      d = ellipsoid(h - vec3(0, 0.33, -0.22), vec3(0.96, 0.96, 0.98)); d = max(d, -ellipsoid(h - vec3(0, -0.15, 1.0), vec3(0.68, 0.95, 0.75))); for (int i = 0; i < 12; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0, u = floor(k * 0.5) / 5.0; vec3 o = vec3(s * (0.30 + 0.55 * u), 0.95 - 0.55 * u, 0.35 - 0.7 * u); vec3 b = vec3(s * 1.35 + 0.8, 0.1 - 1.2 * u, -0.6), c = vec3(s * 0.8 + 3.6 + 0.9 * sin(k * 2.0), -0.6 - 2.2 * hash1(k + 3.0) + 1.5 * u, -1.4 + 0.6 * sin(k * 3.0)); if (i < 4) { b = vec3(s * 1.12, 0.15, 0.55); c = vec3(s * 0.95 + (s > 0.0 ? 0.7 : 0.05), -2.1 - 0.35 * k, 0.45); } d = min(d, lock_(h, o, b, c, i < 4 ? 0.20 : 0.30, k)); } r = U(r, O(d * 0.108 * 0.95, 6.0));
      // crown of thorns and rubies
      { vec3 q = h - vec3(0, 0.66, 0.02); q.yz = rot(-0.22) * q.yz; float R = length(q.xz); float id; vec2 k = polar(q.zx, 13.0, id); float H = id == 0.0 ? 1.35 : abs(id) < 2.5 ? 0.95 - 0.08 * abs(id) : 0.55; d = max(abs(R - 0.90) - 0.035, abs(q.y) - 0.085); d = min(d, limb(vec3(k.x, q.y, k.y), vec3(0.90, 0.0, 0), vec3(1.02, H, 0), 0.075, 0.006)); d = min(d, limb(vec3(k.x, q.y, abs(k.y)), vec3(0.90, 0.05, 0.20), vec3(0.97, H * 0.55, 0.02), 0.035, 0.012)); r = U(r, O(d * 0.108 * 0.8, 2.0)); r = U(r, O(octa((vec3(k.x, q.y, k.y) - vec3(0.95, 0.02, 0)) * vec3(1.6, 0.9, 1.2), id == 0.0 ? 0.17 : 0.09) * 0.108 * 0.7, 12.0)); }
      // standing collar, necklace, girdle
      { vec3 q = p - vec3(-0.012, 1.415, -0.035); q.z += 0.10 * q.y; float t = sat(q.y / 0.36), an = atan(q.x, q.z), R = mix(0.095, 0.275, pow(t, 1.2)); float top = 0.24 + 0.10 * abs(sin(an * 4.5)) * smoothstep(1.0, 1.4, abs(an)) + 0.05 * smoothstep(1.2, 2.4, abs(an)); d = abs(length(q.xz) - R) - 0.004; d = max(d, max(q.y - top, -q.y)); d = max(d, (1.18 - 0.05 * t - abs(an)) * length(q.xz)); r = U(r, O(d * 0.6, 9.0)); float ri = abs(rep(an + 0.35, 0.35)) * R; d = max(length(vec2(length(q.xz) - R, ri)) - 0.0055, max(q.y - top - 0.012, -q.y)); d = max(d, (1.16 - abs(an)) * length(q.xz)); r = U(r, O(d * 0.6, 2.0)); }
      { float an = atan(p.x + 0.013, p.z - 0.01); vec3 q = p - vec3(-0.013, 1.435, 0.01); float R = length(q.xz) - 0.088; float y = q.y + 0.050 * cos(an) * cos(an) * step(0.0, cos(an)); r = U(r, O(max(length(vec2(R, y)) - 0.0055, -1.0) * 0.6, 2.0)); r = U(r, O(octa((p - vec3(-0.015, 1.362, 0.125)) * vec3(1.3, 0.8, 1.6), 0.026) * 0.6, 12.0)); d = torus(p - vec3(0.022, 1.085, -0.005), 0.098, 0.010); d = min(d, ellipsoid(p - vec3(0.01, 1.075, 0.10), vec3(0.030, 0.030, 0.012))); r = U(r, O(d, 2.0)); for (int i = 0; i < 4; i++) { float k = float(i); r = U(r, O(max(abs(abs(p.x - 0.006 + 0.004 * k) - 0.018) - 0.0035, max(abs(p.z - 0.085 - 0.004 * k), abs(p.y - 1.13 - 0.05 * k) - 0.020)) * 0.8 + 1.0, 2.0)); } }
      r = U(r, O(ball(p - vec3(0.470, 1.475, 0.535), 0.043 + 0.004 * sin(p.y * 90.0) * sin(p.x * 80.0)), 7.0));
    }
  }
  // the court of bats, and spires far below
  for (int i = 0; i < 9; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 o = vec3(s * (0.55 + 0.32 * k * 0.55), 2.35 + 0.55 * sin(k * 2.3) - 0.10 * k, -3.0 - 0.35 * k); float z = 0.16 + 0.07 * hash1(k + 5.0); vec3 q = p - o; if (length(q) - z * 2.2 > 0.2) { r.x = min(r.x, length(q) - z * 2.2); continue; } q.xy = rot(0.5 * sin(k * 4.0)) * q.xy; vec3 w = vec3(abs(q.x) - 0.03 * z, q.yz); w.xy = rot(-0.35 + 0.7 * hash1(k + 2.0)) * w.xy; float d = wingBat(w, z, 0.0).x; d = min(d, ellipsoid(q, vec3(0.13, 0.26, 0.13) * z)); d = min(d, limb(vec3(abs(q.x), q.yz), vec3(0.05, 0.2, 0) * z, vec3(0.10, 0.42, 0) * z, 0.07 * z, 0.01 * z)); r = U(r, O(d, 11.0)); }
  if (p.z < -8.0) { for (int i = 0; i < 7; i++) { float k = float(i); vec3 o = vec3(-6.4 + 2.1 * k + 0.6 * sin(k * 3.0), -5.0, -16.0 - 2.5 * mod(k, 3.0)); r = U(r, O(spire(p - o, 0.6 + 0.3 * hash1(k + 4.0), 2.5 + 1.2 * hash1(k + 12.0)), 10.0)); } r = U(r, O(city(p + vec3(0, 5.1, 0), 1.6, 0.6, 2.4, 3.0).x, 10.0)); } else r.x = min(r.x, p.z + 8.2);
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.004 * strands(p, vec3(-0.2, 1, 0), 50.0); if (id == 1.0) return 0.0022 * abs(sin(p.x * 95.0 + p.y * 95.0) * sin(p.x * 95.0 - p.y * 95.0)); if (id == 5.0) return 0.012 * strands(p - vec3(0, 1.9, 0), vec3(abs(p.x) < 0.01 ? 0.01 : p.x, p.y - 1.9, 0.0), 16.0); if (id == 10.0) return 0.03 * fbm(p * 4.0, 3); if (id == 6.0) return 0.002 * strands(p, vec3(1, -0.6, -0.2), 120.0); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { float t = gown(p).y; Mat m = mCloth(p, mix(vec3(0.42, 0.016, 0.050), vec3(0.10, 0.012, 0.055), smoothstep(0.15, 0.55, t))); float da = fbm(p * vec3(7.0, 4.0, 7.0), 4); m.col = mix(m.col, vec3(0.55, 0.38, 0.20), 0.0); m.rough = 0.45; m.sss = 0.7; m.emi = vec3(0.16, 0.20, 0.62) * smoothstep(0.55, 1.0, t) * da * 1.6; return m; }
  if (id == 1.0) { Mat m = mCloth(p, vec3(0.050, 0.016, 0.036)); m.rough = 0.45; m.sss = 0.6; return m; } if (id == 2.0) { Mat m = mGold(p); m.rough = 0.28; return m; } if (id == 3.0) { Mat m = mSkin(vec3(0.80, 0.68, 0.68)); m.sss = 0.7; vec3 h = toLocal(p, vec3(-0.03, 1.665, 0.055), vec3(-0.20, -0.09, 1), vec3(0.10, 1, 0)) / 0.108; if (length(h) < 1.8) { m.col = mix(m.col, vec3(0.45, 0.010, 0.035), smoothstep(0.03, 0.0, length(vec2(max(abs(h.x) - 0.09, 0.0), (h.y + 0.585) * 1.25)) - 0.055) * step(0.5, h.z)); vec2 e = vec2(abs(h.x) - 0.35, h.y - 0.09); m.col = mix(m.col, vec3(0.16, 0.03, 0.07), smoothstep(0.32, 0.10, length(e * vec2(1.0, 1.5))) * 0.85 * step(0.3, h.z)); m.col = mix(m.col, vec3(0.05, 0.02, 0.03), smoothstep(0.030, 0.0, abs(e.y - 0.215 - 0.22 * e.x + 0.6 * e.x * e.x) - 0.018) * step(abs(e.x), 0.24) * step(0.3, h.z)); } return m; }
  if (id == 4.0) return mCloth(p, vec3(0.055, 0.016, 0.030)); if (id == 5.0) { Mat m = mCloth(p, vec3(0.20, 0.007, 0.024)); m.sss = 1.0; vec3 q = p - vec3(-0.01, 1.42, -0.13); m.col *= 0.5 + 0.8 * fbm(p * vec3(5.0, 3.0, 5.0), 3); return m; } if (id == 6.0) { Mat m = mFur(p, vec3(0.50, 0.46, 0.52), vec3(0.98, 0.93, 0.95)); m.rough = 0.5; return m; } if (id == 7.0) return mNeon(vec3(1.0, 0.035, 0.075), 3.0); if (id == 8.0) return mNeon(vec3(1.0, 0.06, 0.07), 2.6); if (id == 9.0) { bool in_ = dot(n.xz, p.xz - vec2(-0.012, -0.035)) < 0.0; Mat m = mCloth(p, in_ ? vec3(0.62, 0.030, 0.065) : vec3(0.06, 0.012, 0.03)); m.sss = 1.0; return m; }
  if (id == 11.0) return mat(vec3(0.035, 0.010, 0.022), 0.8); if (id == 12.0) { Mat m = mat(vec3(0.75, 0.015, 0.04), 0.08); m.emi = vec3(0.85, 0.02, 0.06); return m; } Mat m = mStone(p, vec3(0.060, 0.030, 0.058), 1.0); float w = windows(vec2(p.x + p.z, p.y) * vec2(4.0, 2.6), 0.20, 4.0) * step(abs(n.y), 0.3); m.emi = vec3(1.6, 0.60, 0.20) * w; return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 O_ = vec3(0.470, 1.475, 0.535); col += halo(ro, rd, t + 0.1, O_, 0.13, vec3(0.62, 0.045, 0.075));
  // ribbons of blood drawn to her hand
  for (int j = 0; j < 3; j++) { float o = float(j) * 2.1; for (int i = 0; i < 34; i++) { float u = float(i) / 33.0, a = o + u * 5.2; vec3 q = O_ + vec3(sin(a) * (0.07 + 0.34 * u) + 0.10 * u, -0.95 * u * u - 0.05 * u, cos(a) * (0.07 + 0.22 * u)); col += halo(ro, rd, t, q, 0.010 * (1.35 - u), vec3(2.4, 0.12, 0.20) * (1.0 - 0.75 * u)); } }
  // the gown ends in spirits and mist
  for (int i = 0; i < 3; i++) { float f = float(i), Z = 0.85 - 0.65 * f, s = (Z - ro.z) / rd.z; vec3 h = ro + rd * s; float m = fbm(warp(vec3(h.x * 1.3 + f * 7.0 + 0.6 * h.y, h.y * 1.8, f), 1.3, 0.5), 6); float a = smoothstep(0.36, 0.72, m) * smoothstep(0.62, -0.10, h.y + 0.12 * abs(h.x)); if (t > s - 0.2) col = mix(col, mix(vec3(0.115, 0.075, 0.215), vec3(0.34, 0.28, 0.62), pow(sat(m * 1.25 - 0.2), 3.0)), a * 0.62); }
  flakes(uv, 6.0, 2.2, 0.026, 0, vec3(0.90, 0.045, 0.085), vec3(0.30, 0.01, 0.035), 3.0, col, z); embers(uv, 3.0, 3.6, 0.0036, vec2(-0.4, 1.0), vec3(1.7, 0.28, 0.28), 3.0, col, z);
}
