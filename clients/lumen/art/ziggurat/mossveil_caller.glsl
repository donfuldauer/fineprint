// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Mossveil Caller: a veiled druid wakes a seed of green light between her hands.
//@ focus 0.5 0.36 0.36
//@ exposure 1.0
//@ contrast 0.5
//@ gain 0.95 1.0 0.92
//@ inkCol 0.02 0.07 0.07
#define STEPS 200
#define STEPK 0.75

const vec3 ORB = vec3(0.0, 1.10, 0.52);
void scene() {
  S.ro = vec3(0.0, 1.20, 4.2); S.ta = vec3(0.0, 1.22, 0.0); S.focal = 3.75; S.far = 40.0;
  S.keyDir = normalize(vec3(-0.65, 0.75, 0.45)); S.keyCol = vec3(0.60, 1.05, 0.95); S.keySoft = 0.12; S.rimDir = normalize(vec3(0.6, 0.6, -0.8)); S.rimCol = vec3(0.9, 2.3, 1.7);
  S.skyCol = vec3(0.045, 0.11, 0.115); S.groundCol = vec3(0.03, 0.055, 0.02); S.ao = 0.15; S.fogCol = vec3(0.010, 0.045, 0.045); S.fog = 0.09;
  S.lp[0] = ORB; S.lc[0] = vec3(3.6, 3.1, 0.75); S.lr[0] = 0.27; S.lp[1] = vec3(0, 1.9, -1.4); S.lc[1] = vec3(0.6, 2.2, 1.3); S.lr[1] = 0.6;
}
vec3 sky(vec3 rd) { float a = length(rd.xy - vec2(0.0, 0.05)); return mix(vec3(0.05, 0.24, 0.17), vec3(0.003, 0.018, 0.022), smoothstep(0.0, 0.42, a)) * (0.5 + 0.9 * fbm(rd * 6.0, 5)); }
// cupped hand, palm up, fingers toward +z of its frame, thumb toward +x
float hand(vec3 q) { float d = ellipsoid(q, vec3(0.052, 0.022, 0.058)); for (int i = 0; i < 4; i++) { float x = (float(i) - 1.5) * 0.026; float L = 0.095 - 0.012 * abs(float(i) - 1.6); vec3 a = vec3(x, 0.0, 0.035); d = smin(d, tube(q, a, a + vec3(x * 0.25, 0.004, L * 0.6), a + vec3(x * 0.3, 0.045, L), 0.0135, 0.0085), 0.010); } return smin(d, tube(q, vec3(0.038, 0.0, -0.02), vec3(0.085, 0.012, 0.01), vec3(0.082, 0.045, 0.045), 0.0155, 0.009), 0.015); }
// 0 bark, 1 robe, 2 gold, 3 skin, 4 moss hood, 5 light, 6 twigs, 7 leaves, 8 mushrooms, 9 wood ground, 10 eyes
vec4 map(vec3 p) {
  vec4 r = vec4(1e3, 0, 0, 0); vec3 m = vec3(abs(p.x), p.yz);
  float bd = box(p - vec3(0, 1.05, 0.1), vec3(0.62, 1.25, 0.72), 0.0); if (bd > 0.2) r = O(bd, 1.0); else {
    Fig f = figStand(); f.head = vec3(0, 1.62, 0.06); f.face = vec3(0.0, -0.20, 1); f.elL = vec3(0.36, 1.10, 0.10); f.haL = vec3(0.14, 0.99, 0.42);
    float d = robe(p, vec3(0, 1.46, 0), vec3(0, 0.05, -0.02), 0.15, 0.50, 1.0, 0.0, 2.0); r = U(r, O(d, 1.0)); d = limb(m, f.shL, f.elL, 0.095, 0.085); d = smin(d, limb(m, f.elL, mix(f.elL, f.haL, 0.62), 0.085, 0.072), 0.03);  d = smin(d, limb(m, mix(f.elL, f.haL, 0.7), mix(f.elL, f.haL, 0.45) + vec3(0.03, -0.32, 0.0), 0.075, 0.02), 0.06); r = SU(r, O(d, 1.0), 0.05);
    d = limb(m, f.elL, f.haL, 0.04, 0.024); vec3 h2 = toLocal(m, f.haL + vec3(-0.025, 0.012, 0.03), normalize(vec3(-0.70, 0.10, 0.75)), normalize(vec3(-0.35, 1.0, 0.0))); h2.x = -h2.x; d = smin(d, hand(vec3(-h2.x, h2.yz)), 0.02); r = U(r, O(d, 3.0));
    vec3 h = toLocal(p, f.head, f.face, vec3(0, 1, 0)) / 0.125; r = U(r, O(face(h) * 0.125, 3.0)); r = U(r, O(eyes(h) * 0.125, 10.0));
    // hood of moss with ragged threads hanging over the face
    d = hood(h) * 0.125 - 0.018 * (fbm(p * 22.0, 3) - 0.3); r = U(r, O(d * 0.8, 4.0));
    { float x = h.x, c = 0.17, id = floor(x / c); vec2 z = hash22(vec2(id, 4.0) + 0.5); float mid = abs(id + 0.5) * c; if (mid < 1.25 && h.z > -0.2) { float top = 1.02 - 0.45 * mid * mid, len = 0.62 + 0.55 * z.x + 1.9 * smoothstep(0.45, 1.0, mid); vec3 e = vec3((fract(x / c) - 0.5) * c + 0.03 * sin(h.y * 5.0 + id), h.y - top, h.z - (1.18 - 0.55 * mid * mid + 0.10 * z.y)); float t = sat(-e.y / len); r = U(r, O(max(length(e.xz) - 0.072 * (1.0 - 0.8 * t) * (0.65 + 0.6 * noise(vec3(id, h.y * 9.0, 1.0))), max(e.y, -e.y - len)) * 0.125 * 0.55, 4.0)); } }
    d = foliage(p - vec3(0, 1.45, -0.02), vec3(0.31, 0.10, 0.22), 4.0); r = U(r, O(d, 4.0));
    // twig crown
    { vec3 a = warp(p - f.head - vec3(0, 0.10, -0.03), 7.0, 0.015); r = U(r, O(antlers(a, 0.27) * 0.85, 6.0)); for (int i = 0; i < 5; i++) { float k = float(i) - 2.0; vec3 o = f.head + vec3(0.055 * k, 0.135 - 0.008 * k * k, 0.075 - 0.01 * k * k); r = U(r, O(frond(p, o, o + vec3(0.03 * k, 0.05, 0.03), o + vec3(0.065 * k, 0.115 - 0.01 * abs(k), 0.02), 0.024, 0.0).x, 7.0)); } }
    for (int i = 0; i < 3; i++) { float k = float(i); vec3 e = m - vec3(0.20 + 0.055 * k, 1.545 - 0.038 * k, 0.05 + 0.03 * sin(k * 4.0)); r = U(r, O(min(max(ellipsoid(e, vec3(0.040, 0.028, 0.040) * (1.1 - 0.2 * k)), -e.y - 0.004), limb(e, vec3(0, -0.06, 0), vec3(0), 0.010, 0.008)), 8.0)); }
    d = torus((p - vec3(0, 1.37, 0.155)).xzy, 0.045, 0.009); d = min(d, limb(m, vec3(0.045, 1.38, 0.155), vec3(0.17, 1.46, 0.08), 0.006, 0.006)); r = U(r, O(d, 2.0));
  }
  r = U(r, O(ball(p - ORB, 0.052), 5.0)); { vec3 q = p - ORB; for (int i = 0; i < 2; i++) { float s = i == 0 ? -1.0 : 1.0; r = U(r, O(frond(q, vec3(0, 0.04, 0), vec3(s * 0.02, 0.13, 0.01), vec3(s * 0.12, 0.17, 0.02), 0.032, 0.0).x, 5.0)); } }
  // ancient trunks
  { float s = p.x < 0.0 ? -1.0 : 1.0; vec3 w = warp(p, 1.2, 0.14); r = U(r, O(gnarl(w, vec3(s * 1.35, -1, -1.4), vec3(s * 1.0, 1.2, -1.5), vec3(s * 1.5, 3.6, -1.3), 0.50, 0.38), 0.0)); r = U(r, O((length(vec2(abs(p.x + 0.1) - 1.3 + 0.10 * sin(p.y * 1.4), p.z + 4.5)) - 0.30) * 0.8, 0.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.05 * ridged(p * vec3(5, 1.6, 5), 5); if (id == 4.0) return 0.020 * fbm(p * 40.0, 4); if (id == 1.0) return 0.008 * strands(p, vec3(0, 1, 0), 50.0); if (id == 3.0 || id == 5.0) return 0.0; return 0.005 * fbm(p * 30.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return coat(mBark(p, vec3(0.11, 0.095, 0.065)), p, n, vec3(0.07, 0.15, 0.04), 0.45); if (id == 1.0) { Mat m = mCloth(p, vec3(0.065, 0.085, 0.095)); float b = smoothstep(0.02, 0.0, abs(fract(p.y * 2.6 + 0.03 * sin(atan(p.x, p.z) * 24.0)) - 0.5) - 0.02) * step(p.y, 0.95); m.col = mix(m.col, vec3(0.42, 0.34, 0.10), b * 0.6); return coat(m, p, n, vec3(0.10, 0.19, 0.05), 0.24); }
  if (id == 2.0) return mGold(p); if (id == 3.0) return mSkin(vec3(0.36, 0.22, 0.14)); if (id == 4.0) { Mat m = mat(mix(vec3(0.045, 0.095, 0.030), vec3(0.20, 0.30, 0.075), fbm(p * 14.0, 4)), 0.95); m.sheen = 0.8; m.sss = 0.7; return m; }
  if (id == 5.0) return mNeon(vec3(0.95, 0.95, 0.30), 2.6); if (id == 10.0) return mNeon(vec3(0.65, 1.0, 0.35), 2.6); if (id == 6.0) return mBark(p * 3.0, vec3(0.30, 0.20, 0.12)); if (id == 7.0) return mLeaf(p * 3.0, vec3(0.10, 0.26, 0.05), vec3(0.32, 0.46, 0.10));
  Mat m = mat(vec3(0.80, 0.42, 0.16), 0.5); m.sss = 1.0; m.emi = vec3(0.30, 0.13, 0.03); return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, ORB, 0.12, vec3(0.36, 0.38, 0.07)) + halo(ro, rd, t, vec3(0, 1.7, -1.6), 0.9, vec3(0.05, 0.20, 0.12));
  // threads of light spiral up from the seed
  for (int j = 0; j < 3; j++) { float o = float(j) * 2.1; for (int i = 0; i < 26; i++) { float u = float(i) / 25.0, a = o + u * 6.0; vec3 q = ORB + vec3(sin(a) * (0.10 + 0.40 * u), -0.05 + 0.75 * u - 0.05, cos(a) * (0.10 + 0.24 * u)); col += halo(ro, rd, t, q, 0.0065 * (1.3 - u), vec3(2.0, 2.6, 0.6) * (1.0 - 0.6 * u)); } }
  embers(uv, 7.0, 4.0, 0.0045, vec2(0.1, 1.0), vec3(0.9, 1.4, 0.35), 2.5, col, z);
}
