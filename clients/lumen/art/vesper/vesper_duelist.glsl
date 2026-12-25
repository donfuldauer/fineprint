// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Vesper Duelist: a plumed hat, a long rapier and one perfect lunge along the cathedral roof at sundown.
//@ focus 0.5 0.38 0.42
//@ exposure 0.95
//@ contrast 0.6
//@ inkCol 0.12 0.03 0.10
#define STEPS 190
#define STEPK 0.8

void scene() {
  S.ro = vec3(0.30, 0.62, 6.2); S.ta = vec3(0.17, 0.96, 0.0); S.focal = 3.10; S.roll = -0.07; S.far = 90.0;
  S.keyDir = normalize(vec3(0.75, 0.42, 0.42)); S.keyCol = vec3(3.1, 1.45, 0.85); S.keySoft = 0.06; S.rimDir = normalize(vec3(-0.55, 0.45, -0.8)); S.rimCol = vec3(2.3, 0.95, 1.7);
  S.skyCol = vec3(0.16, 0.10, 0.21); S.groundCol = vec3(0.10, 0.035, 0.05); S.ao = 0.17; S.fogCol = vec3(0.17, 0.040, 0.095); S.fog = 0.016; S.fogY = 0.10;
}
vec3 sky(vec3 rd) { vec3 d = normalize(vec3(-0.135, 0.085, -1.0)); vec3 c = skyGrad(rd, vec3(0.018, 0.012, 0.070), vec3(0.46, 0.105, 0.115), vec3(0.16, 0.04, 0.09), 0.22); vec4 k = cirrus(rd, 1.5, 0.66, vec3(0.72, 0.17, 0.15), 9.0); c = mix(c, k.rgb, k.a * 0.55); k = cumulus(rd, d, 2.3, 0.50, vec3(0.62, 0.17, 0.14), vec3(0.045, 0.016, 0.085), 3.1); c = mix(c, k.rgb, k.a * 0.88); float a = acos(clamp(dot(rd, d), -1.0, 1.0)); c += vec3(0.50, 0.17, 0.06) * exp(-a * 8.0); return mix(c, vec3(1.8, 0.80, 0.27), smoothstep(0.105, 0.102, a)); }
Fig pose() {
  Fig f = figStand(); f.hip = vec3(-0.08, 0.74, 0.0); f.chest = vec3(0.04, 1.06, 0.03); f.neck = vec3(0.10, 1.24, 0.03); f.head = vec3(0.16, 1.39, 0.05); f.face = vec3(1.0, 0.02, 0.50); f.w = 0.88;
  f.shR = vec3(0.17, 1.20, 0.14); f.elR = vec3(0.44, 1.18, 0.20); f.haR = vec3(0.68, 1.24, 0.20); f.shL = vec3(-0.06, 1.21, -0.10); f.elL = vec3(-0.34, 1.24, -0.14); f.haL = vec3(-0.46, 1.48, -0.10);
  f.hpR = vec3(0.0, 0.72, 0.07); f.knR = vec3(0.42, 0.63, 0.14); f.ftR = vec3(0.50, 0.12, 0.10); f.hpL = vec3(-0.14, 0.72, -0.07); f.knL = vec3(-0.45, 0.42, -0.02); f.ftL = vec3(-0.82, 0.10, -0.08); return f;
}
// 0 roof, 1 coat, 2 gold, 3 blade, 4 skin, 5 cape, 6 leather, 7 far city, 8 hat, 9 plume, 10 hair, 11 shirt
vec4 map(vec3 p) {
  vec3 q = p; float zz = abs(q.z); vec4 r = O((q.y + 0.02 + zz * 0.95 - 0.045 * (1.0 - fract(zz * 3.2)) + 0.012 * hash2(floor(vec2(q.x * 3.4 + 0.5 * mod(floor(zz * 3.2), 2.0), zz * 3.2)) + 0.5)) * 0.55, 0.0); r = U(r, O(length(vec2(q.y - 0.015, q.z)) - 0.062 - 0.012 * step(0.42, abs(rep(q.x, 0.9))), 0.0));
  // finials along the ridge
  { vec3 e = q - vec3(-1.62, 0.0, 0.0); float d = min(cyl(e - vec3(0, 0.25, 0), 0.05, 0.25, 0.01), octa((e - vec3(0, 0.66, 0)) * vec3(1.6, 0.8, 1.6), 0.22) * 0.6); d = min(d, ball(vec3(abs(e.x) - 0.10, e.y - 0.55, e.z), 0.055)); e = q - vec3(1.72, 0.0, 0.0); d = min(d, min(cyl(e - vec3(0, 0.25, 0), 0.05, 0.25, 0.01), octa((e - vec3(0, 0.66, 0)) * vec3(1.6, 0.8, 1.6), 0.22) * 0.6)); r = U(r, O(d, 2.0)); }
  float bd = box(p - vec3(0.05, 0.98, 0.0), vec3(1.05, 1.05, 0.65), 0.0); if (bd > 0.2) r = U(r, O(bd, 1.0)); else {
    Fig f = pose(); float d = figBody(p, f); r = U(r, O(d, 6.0)); d = limb(p, f.hip, f.chest, 0.112, 0.135); d = smin(d, limb(p, f.chest, f.neck, 0.12, 0.06), 0.05); d = min(d, limb(p, f.shR, f.elR, 0.072, 0.055)); d = min(d, limb(p, f.shL, f.elL, 0.072, 0.055)); d = min(d, limb(p, f.elR, mix(f.elR, f.haR, 0.70), 0.055, 0.050)); d = min(d, limb(p, f.elL, mix(f.elL, f.haL, 0.70), 0.055, 0.050)); r = U(r, O(d, 1.0));
    // coat tails and lace
    d = robe(p, f.hip + vec3(0.0, 0.10, 0), f.hip + vec3(-0.20, -0.36, -0.02), 0.120, 0.30, 1.0, 0.0, 3.0); d = max(d, -max(p.x - 0.0, -9.0) * 0.0 - 1.0); r = U(r, O(d, 1.0)); d = min(robe(p, mix(f.elR, f.haR, 0.62), mix(f.elR, f.haR, 0.92), 0.046, 0.085, 1.3, 0.0, 1.0), robe(p, mix(f.elL, f.haL, 0.62), mix(f.elL, f.haL, 0.92), 0.046, 0.085, 1.3, 0.0, 2.0)); d = min(d, ellipsoid(p - f.neck - vec3(0.05, -0.03, 0.05), vec3(0.06, 0.075, 0.055)) - 0.012 * noise(p * 40.0)); r = U(r, O(d, 11.0));
    d = min(limb(p, mix(f.hpR, f.knR, 0.85), f.ftR + vec3(0, 0.04, 0), 0.078, 0.052), limb(p, mix(f.hpL, f.knL, 0.85), f.ftL + vec3(0.02, 0.04, 0), 0.078, 0.052)); r = U(r, O(d, 6.0)); d = torus(toLocal(p, f.hip + vec3(0.01, 0.08, 0), vec3(0, 0, 1), vec3(0.3, 1, 0)), 0.122, 0.016); r = U(r, O(d, 2.0));
    vec3 h = toLocal(p, f.head, f.face, vec3(-0.08, 1, 0)) / 0.115; r = U(r, O(face(h) * 0.115, 4.0)); { vec3 a = vec3(abs(h.x), h.yz); d = max(abs(face(h)) - 0.05, max(abs(h.y - 0.10) - 0.20 + 0.10 * a.x, -h.z)); d = max(d, -ellipsoid(a - vec3(0.33, 0.06, 0.9), vec3(0.15, 0.07, 0.3))); r = U(r, O(d * 0.115 * 0.8, 8.0)); }
    for (int i = 0; i < 5; i++) { float k = float(i); r = U(r, O(lock_(h, vec3(-0.3 + 0.15 * k, 0.6, -0.5), vec3(-0.7 + 0.35 * k, -0.2, -1.4), vec3(-0.7 + 0.4 * k, -0.7 + 0.35 * sin(k * 2.0), -2.5 - 0.4 * sin(k * 3.0)), 0.30, k) * 0.115, 10.0)); }
    // hat and plume
    { vec3 b = h - vec3(0, 0.62, -0.05); b.yz = rot(-0.10) * b.yz; float R = length(b.xz * vec2(1.0, 0.92)); float y = b.y - 0.30 * sat(abs(b.x) - 0.8) * sat(abs(b.x) - 0.8) * 1.6 + 0.10 * b.z * 0.4; d = max(abs(y) - 0.045, R - 2.05) * 0.8; d = min(d, frustum(b, 0.98, 0.78, 0.85) - 0.03); r = U(r, O(d * 0.115, 8.0)); r = U(r, O((max(abs(R * 1.0 - 0.95) - 0.06, abs(b.y - 0.16) - 0.10)) * 0.115, 2.0)); vec2 l = frond(b, vec3(0.75, 0.2, 0.35), vec3(1.1, 1.9, -1.2), vec3(0.7, 1.0, -4.2), 0.62, 34.0); r = U(r, O(l.x * 0.115, 9.0)); }
    // rapier
    vec3 dr = normalize(vec3(1.0, 0.16, 0.10)); { vec3 s = toLocal(p, f.haR, dr, vec3(0, 1, 0)); d = max(abs(s.x) + abs(s.y) - 0.0185 * (1.0 - 0.6 * sat(s.z / 1.0)), max(-s.z, s.z - 1.02)) * 0.6; r = U(r, O(d, 3.0)); d = max(abs(length(s - vec3(0, 0, 0.0)) - 0.080) - 0.006, 0.030 - s.z); d = min(d, torus(vec3(s.x, s.z - 0.045, s.y), 0.080, 0.008)); d = min(d, limb(s, vec3(0, -0.13, 0.05), vec3(0, 0.13, 0.05), 0.009, 0.009)); d = min(d, tube(s, vec3(0, -0.07, 0.05), vec3(0, -0.10, -0.05), vec3(0, -0.02, -0.10), 0.007, 0.007)); d = min(d, ball(s - vec3(0, 0, -0.13), 0.022)); r = U(r, O(d, 2.0)); }
    // half cape streaming behind
    { vec3 c = p - vec3(0.02, 1.27, -0.05); float t = sat(-c.x / 0.95); vec3 e = c; e.y += 0.10 * t + 0.16 * t * t - 0.06 * sin(t * 7.0); float w = mix(0.06, 0.36, sqrt(t)); float y = (e.y + 0.42 * t * 0.6 + 0.02) / w; float zc = -0.10 * t + (0.055 * sin(y * 5.0 + t * 3.0) + 0.04 * sin(y * 11.0 - t * 4.0)) * (0.3 + t); d = max(abs(c.z + 0.08 - zc) - 0.010, max(abs(y) * w - w, max(-c.x - 0.95 + 0.09 * sin(y * 6.0), c.x - 0.05))) * 0.5; r = U(r, O(d, 5.0)); }
  }
  // the city of spires
  if (p.z < -4.0) { for (int i = 0; i < 6; i++) { float k = float(i); vec3 o = vec3(-6.6 + 2.6 * k + 0.6 * sin(k * 3.0), -5.2, -17.0 - 3.0 * mod(k, 3.0)); r = U(r, O(spire(p - o, 0.75 + 0.35 * hash1(k + 2.0), 4.2 + 2.4 * hash1(k + 8.0) - (i == 3 ? 2.0 : 0.0)), 7.0)); } r = U(r, O(city(p + vec3(0, 5.4, 0), 1.7, 0.8, 2.8, 3.0).x, 7.0)); } else r.x = min(r.x, p.z + 4.2);
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.012 * fbm(p * 12.0, 4); if (id == 1.0) return 0.003 * fbm(p * 40.0, 3); if (id == 5.0) return 0.004 * strands(p, vec3(1, 0.2, 0), 50.0); if (id == 7.0) return 0.05 * fbm(p * 3.0, 4); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mStone(p, vec3(0.060, 0.045, 0.085), 3.0); m.rough = 0.6; return m; } if (id == 1.0) return mCloth(p, vec3(0.70, 0.60, 0.56)); if (id == 2.0) return mGold(p); if (id == 3.0) { Mat m = mSteel(p, vec3(0.95, 0.88, 0.86)); m.emi = vec3(1.1, 0.72, 0.55); return m; } if (id == 4.0) return mSkin(vec3(0.60, 0.36, 0.27));
  if (id == 5.0) { Mat m = mCloth(p, vec3(0.50, 0.030, 0.075)); m.sss = 1.0; return m; } if (id == 6.0) return mCloth(p, vec3(0.070, 0.040, 0.050)); if (id == 8.0) return mCloth(p, vec3(0.075, 0.030, 0.065)); if (id == 9.0) { Mat m = mat(vec3(0.95, 0.80, 0.74), 0.8); m.sss = 1.0; m.bump = 0.0; m.ink = 0.3; return m; } if (id == 10.0) return mFur(p, vec3(0.10, 0.03, 0.02), vec3(0.32, 0.10, 0.05)); if (id == 11.0) return mCloth(p, vec3(0.90, 0.84, 0.78));
  Mat m = mStone(p, vec3(0.15, 0.085, 0.13), 1.0); float w = windows(vec2(p.x + p.z, p.y) * vec2(4.0, 2.6), 0.16, 4.0) * step(abs(n.y), 0.3); m.emi = vec3(1.6, 0.75, 0.22) * w; return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  // glint and the arc of the lunge
  Fig f = pose(); vec3 dr = normalize(vec3(1.0, 0.16, 0.10)), T = f.haR + dr * 1.0; col += halo(ro, rd, t + 0.1, T, 0.055, vec3(1.6, 0.9, 0.5)); 
  for (int i = 0; i < 6; i++) { float g = float(i); vec2 q = uv - vec2(-0.52 + 0.08 * g + 0.04 * sin(g * 5.0), 0.68 + 0.02 * g + 0.05 * sin(g * 3.0)); q = rot(-0.2) * q / (0.020 + 0.008 * sin(g * 2.0)); float d = abs(q.y - 0.55 * sqrt(abs(q.x)) + 0.75 * q.x * q.x) - 0.13 * (1.0 - abs(q.x)); if (abs(q.x) < 1.0) col = mix(col, vec3(0.06, 0.015, 0.05), smoothstep(0.10, 0.0, d)); }
  flakes(uv, 6.0, 2.2, 0.024, 0, vec3(0.90, 0.16, 0.18), vec3(0.45, 0.03, 0.08), 3.0, col, z); embers(uv, 3.0, 4.0, 0.0035, vec2(-0.8, 0.5), vec3(1.6, 0.7, 0.25), 3.0, col, z);
}
