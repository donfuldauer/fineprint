// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Dawnpetal Scout: a cloaked lookout on a jut of stone, shading her eyes against the first sun.
//@ focus 0.5 0.36 0.40
//@ exposure 0.90
//@ contrast 0.6
//@ gain 1.03 0.96 0.95
//@ inkCol 0.16 0.05 0.10
#define STEPS 180
#define STEPK 0.8

const vec3 SUN = vec3(0.10, 0.115, -1.0);
void scene() {
  S.ro = vec3(0.0, 0.75, 6.4); S.ta = vec3(0.10, 1.00, 0.0); S.focal = 3.55; S.far = 90.0;
  S.keyDir = normalize(vec3(-0.75, 0.50, 0.42)); S.keyCol = vec3(1.7, 1.10, 1.0); S.keySoft = 0.08; S.rimDir = normalize(vec3(0.45, 0.35, -1.0)); S.rimCol = vec3(4.2, 2.0, 0.95);
  S.skyCol = vec3(0.20, 0.17, 0.30); S.groundCol = vec3(0.16, 0.07, 0.07); S.ao = 0.2; S.fogCol = vec3(0.34, 0.125, 0.135); S.fog = 0.016; S.fogY = 0.22; S.fogTop = -1.0;
}
vec3 sky(vec3 rd) {
  vec3 d = normalize(SUN); vec3 c = skyGrad(rd, vec3(0.055, 0.060, 0.19), vec3(0.62, 0.20, 0.17), vec3(0.30, 0.10, 0.14), 0.26);
  float a = acos(clamp(dot(rd, d), -1.0, 1.0)); vec4 k = cirrus(rd, 1.6, 0.62, vec3(0.95, 0.40, 0.34), 3.0); c = mix(c, k.rgb, k.a * 0.6); k = cumulus(rd, d, 2.6, 0.42, vec3(0.85, 0.34, 0.24), vec3(0.10, 0.055, 0.17), 7.3); c = mix(c, k.rgb, k.a * 0.8 * smoothstep(0.16, 0.24, a));
  c += vec3(0.45, 0.17, 0.05) * exp(-a * 7.5); c = mix(c, vec3(1.60, 0.80, 0.34), smoothstep(0.150, 0.147, a)); return c;
}
Fig pose() {
  Fig f = figStand(); f.hip = vec3(0.02, 0.94, 0); f.chest = vec3(-0.02, 1.27, 0.03); f.neck = vec3(-0.03, 1.46, 0.05); f.head = vec3(-0.035, 1.62, 0.09); f.face = vec3(-0.30, 0.05, 1);
  f.shL = vec3(0.17, 1.39, 0.02); f.shR = vec3(-0.21, 1.41, 0.05); f.elL = vec3(0.38, 1.19, 0.10); f.haL = vec3(0.44, 1.18, 0.38); f.elR = vec3(-0.42, 1.52, 0.27); f.haR = vec3(-0.165, 1.695, 0.29);
  f.knR = vec3(-0.22, 0.78, 0.34); f.ftR = vec3(-0.24, 0.36, 0.24); f.knL = vec3(0.17, 0.49, 0.02); f.ftL = vec3(0.24, 0.05, -0.06); f.w = 0.86; return f;
}
// 0 rock, 1 cloth, 2 gold, 3 skin, 4 cloak, 5 leather, 6 far land, 7 wood, 8 hair, 9 cloak lining
vec4 map(vec3 p) {
  vec3 q = p; q.y += 0.02; vec4 r = O(min(rock(q - vec3(0.30, -0.42, -0.10), vec3(1.05, 0.44, 0.75), 3.0), rock(q - vec3(-0.28, 0.0, 0.24), vec3(0.34, 0.34, 0.34), 6.0)), 0.0); r = U(r, O(rock(q - vec3(0.95, -1.3, -0.2), vec3(1.1, 1.1, 0.9), 5.0), 0.0)); r = U(r, O(rock(q - vec3(0.30, -1.5, 0.35), vec3(0.75, 0.9, 0.6), 9.0), 0.0));
  float bd = box(p - vec3(0.12, 1.02, 0.0), vec3(0.95, 1.12, 0.75), 0.0); if (bd > 0.25) r = U(r, O(bd, 1.0)); else {
    Fig f = pose(); r = U(r, O(figBody(p, f), 5.0));
    float d = limb(p, f.hip, f.chest + vec3(0, 0.04, 0), 0.125, 0.155); d = min(d, robe(p, vec3(0.01, 1.05, 0.01), vec3(0.02, 0.60, 0.04), 0.125, 0.27, 1.0, 0.35, 3.0)); d = min(d, limb(p, f.shR, f.elR, 0.074, 0.060)); d = min(d, limb(p, f.shL, f.elL, 0.074, 0.060)); r = U(r, O(d, 1.0));
    d = min(limb(p, f.elR, mix(f.elR, f.haR, 0.75), 0.060, 0.046), limb(p, f.elL, mix(f.elL, f.haL, 0.75), 0.060, 0.046)); d = min(d, min(limb(p, f.knR, f.ftR + vec3(0, 0.05, 0), 0.068, 0.058), limb(p, f.knL, f.ftL + vec3(0, 0.05, 0), 0.066, 0.055))); r = U(r, O(d, 5.0));
    d = torus(toLocal(p, f.hip + vec3(0, 0.08, 0), vec3(0, 0, 1), vec3(0, 1, 0)), 0.130, 0.022); d = min(d, torus(p - f.neck + vec3(0, 0.03, 0.0), 0.105, 0.022)); d = min(d, ellipsoid(p - f.neck - vec3(-0.03, -0.05, 0.13), vec3(0.045, 0.045, 0.02))); r = U(r, O(d, 2.0));
    // flat hand shading the eyes
    { vec3 h = toLocal(p, f.haR + vec3(0.02, 0.0, 0.0), normalize(vec3(1.0, -0.02, 0.10)), normalize(vec3(0.0, 1, 0.55))); d = box(h - vec3(0, 0, 0.03), vec3(0.040, 0.014, 0.085), 0.013); d = min(d, limb(h, vec3(0.03, -0.01, -0.02), vec3(0.055, -0.02, 0.05), 0.016, 0.011)); r = U(r, O(d, 3.0)); }
    vec3 h = toLocal(p, f.head, f.face, vec3(0, 1, 0)) / 0.115; r = U(r, O(face(h) * 0.115, 3.0)); r = U(r, O(hood(h) * 0.115, 4.0));
    for (int i = 0; i < 4; i++) { float s = i < 2 ? -1.0 : 1.0, k = float(i % 2); r = U(r, O(lock_(h, vec3(s * 0.35, 0.95, 0.75), vec3(s * (0.95 + 0.1 * k), 0.5, 1.0), vec3(s * (0.72 + 0.25 * k), -1.5 - 0.5 * k, 0.9 + 0.2 * k), 0.24, float(i)) * 0.115, 8.0)); }
    // cloak of long overlapping petals blown to the right
    { vec3 q = p; q.xz = rot(0.25) * q.xz; r = U(r, O(cape(q, vec3(0.0, 1.46, -0.10), 0.18, 0.46, 1.02, vec3(0.62, 0.30, -0.42), 1.9, 1.0), 4.0)); }
    for (int i = 0; i < 0; i++) { float k = float(i), u = k - 2.5; vec3 a = vec3(0.075 * u, 1.45 - 0.012 * u * u, -0.10 + 0.012 * u * u), b = a + vec3(0.20 + 0.075 * u, -0.42, -0.22), c = vec3(0.42 + 0.165 * u, 0.42 + 0.125 * k + 0.05 * sin(k * 3.0), -0.35 - 0.05 * u);
      vec2 l = frond(p, a, b, c, 0.215, 0.0); r = U(r, O(l.x * 0.9 - 0.004, l.y < 0.10 ? 2.0 : 4.0)); }
    d = smin(ellipsoid(p - vec3(-0.02, 1.44, -0.02), vec3(0.235, 0.085, 0.165)), ellipsoid(p - vec3(0.15, 1.40, -0.02), vec3(0.12, 0.09, 0.13)), 0.05); r = U(r, O(d, 4.0));
    // horn-bow in the left hand
    { vec3 g = f.haL; d = tube(p, g + vec3(0.02, 0.0, 0.03), g + vec3(0.10, 0.42, 0.02), g + vec3(-0.07, 0.66, -0.12), 0.021, 0.010); d = min(d, tube(p, g + vec3(0.02, 0.0, 0.03), g + vec3(0.14, -0.42, 0.02), g + vec3(0.02, -0.68, -0.12), 0.021, 0.010)); r = U(r, O(d, 7.0)); r = U(r, O(limb(p, g + vec3(0.02, -0.06, 0.03), g + vec3(0.02, 0.06, 0.03), 0.027, 0.027), 2.0)); r = U(r, O(seg(p, g + vec3(-0.07, 0.66, -0.12), g + vec3(0.02, -0.68, -0.12)) - 0.004, 2.0)); }
  }
  // the valley: canopy, temples
  if (p.z < -5.0) { vec3 t = p - vec3(-4.4, -4.1, -22.0); t.xz = rot(0.5) * t.xz; r = U(r, O(stepPyramid(t, 3.0, 4.2, 8.0, 0.45), 6.0)); t = p - vec3(6.3, -4.2, -32.0); t.xz = rot(-0.3) * t.xz; r = U(r, O(stepPyramid(t, 4.0, 5.8, 8.0, 0.5), 6.0)); float g = p.y + 3.4 - 0.7 * fbm2(p.xz * 0.45, 3) - 0.35 * billow2(p.xz * 1.1, 3); r = U(r, O(g * 0.6, 10.0)); } else r.x = min(r.x, max(p.z + 4.8, p.y + 3.0) + 0.3);
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.035 * fbm(p * 5.0, 5) + 0.02 * ridged(p * 2.2, 4); if (id == 4.0) return 0.010 * strands(p, vec3(0.5, -1.0, -0.3), 34.0); if (id == 10.0) return 0.2 * leaves(p, 2.2); if (id == 6.0) return 0.05 * fbm(p * 3.0, 4); if (id == 3.0) return 0.0; return 0.006 * fbm(p * 24.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return coat(mStone(p, vec3(0.30, 0.24, 0.23), 2.6), p, n, vec3(0.15, 0.17, 0.06), 0.38);
  if (id == 1.0) return mCloth(p, vec3(0.46, 0.34, 0.26)); if (id == 2.0) return mGold(p); if (id == 3.0) { Mat m = mSkin(vec3(0.50, 0.27, 0.18)); return m; }
  if (id == 4.0) { Mat m = mCloth(p, mix(vec3(0.62, 0.085, 0.10), vec3(0.90, 0.42, 0.34), smoothstep(1.45, 0.75, p.y + 0.15 * noise(p * 6.0)))); m.sss = 0.95; return m; }
  if (id == 5.0) return mCloth(p, vec3(0.15, 0.075, 0.055)); if (id == 7.0) return mBark(p * 3.0, vec3(0.30, 0.13, 0.07)); if (id == 8.0) return mFur(p, vec3(0.06, 0.02, 0.02), vec3(0.20, 0.07, 0.04));
  if (id == 6.0) return coat(mStone(p, vec3(0.32, 0.24, 0.20), 1.0), p, n, vec3(0.13, 0.15, 0.05), 0.4); return mLeaf(p * 0.5, vec3(0.05, 0.07, 0.045), vec3(0.16, 0.17, 0.06));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += vec3(0.10, 0.04, 0.012) * exp(-4.0 * length(uv - vec2(0.20, 0.16)));
  for (int i = 0; i < 5; i++) { float f = float(i); vec2 q = uv - vec2(-0.55 + 0.07 * f + 0.03 * sin(f * 5.0), 0.62 + 0.035 * f + 0.03 * sin(f * 3.0)); q = rot(0.2) * q / (0.020 + 0.006 * sin(f * 2.0)); float d = abs(q.y - 0.55 * sqrt(abs(q.x)) + 0.75 * q.x * q.x) - 0.13 * (1.0 - abs(q.x)); if (abs(q.x) < 1.0) col = mix(col, vec3(0.10, 0.03, 0.06), smoothstep(0.10, 0.0, d)); }
  flakes(uv, 4.0, 2.3, 0.027, 0, vec3(1.0, 0.42, 0.40), vec3(0.85, 0.20, 0.26), 3.0, col, z);
}
