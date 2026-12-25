// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Gravewarden Acolyte: a bone-masked novice under the green crescent of a poisoned scythe.
//@ focus 0.5 0.36 0.38
//@ exposure 1.0
//@ contrast 0.55
//@ gain 0.97 0.99 0.97
//@ inkCol 0.05 0.03 0.10
#define STEPS 200
#define STEPK 0.8

const vec3 LN = vec3(0.36, 0.86, 0.46);
void scene() {
  S.ro = vec3(0.05, 0.92, 4.6); S.ta = vec3(-0.04, 1.30, 0.0); S.focal = 3.25; S.roll = 0.03; S.far = 50.0;
  S.keyDir = normalize(vec3(-0.70, 0.65, 0.40)); S.keyCol = vec3(1.35, 1.15, 2.1); S.keySoft = 0.08; S.rimDir = normalize(vec3(0.35, 0.55, -0.85)); S.rimCol = vec3(0.9, 2.9, 1.3);
  S.skyCol = vec3(0.075, 0.065, 0.13); S.groundCol = vec3(0.02, 0.05, 0.03); S.ao = 0.18; S.fogCol = vec3(0.034, 0.062, 0.066); S.fog = 0.070; S.fogY = 0.5; S.fogTop = 0.8;
  S.lp[0] = LN + vec3(0, -0.02, 0.0); S.lc[0] = vec3(1.4, 5.0, 1.6); S.lr[0] = 0.32; S.lp[1] = vec3(0.0, 1.75, -1.0); S.lc[1] = vec3(0.4, 2.0, 0.8); S.lr[1] = 0.5;
}
vec3 sky(vec3 rd) { vec3 c = skyGrad(rd, vec3(0.016, 0.010, 0.040), vec3(0.075, 0.125, 0.105), vec3(0.03, 0.05, 0.05), 0.35); vec4 k = cumulus(rd, normalize(vec3(0.0, 0.25, -1.0)), 2.6, 0.55, vec3(0.115, 0.135, 0.165), vec3(0.016, 0.012, 0.036), 6.6); return mix(c, k.rgb, k.a * 0.9); }
vec3 SC(vec3 p) { p -= vec3(-0.02, 1.70, -0.14); p.xy = rot(0.16) * p.xy; return p; }
// 0 ground, 1 robe, 2 bone, 3 light, 4 iron, 5 blade, 6 wood, 7 graves, 8 hands
vec4 map(vec3 p) {
  vec4 r = O((p.y - 0.10 * fbm2(p.xz * 1.5, 4) + 0.03) * 0.8, 0.0);
  float bd = box(p - vec3(0, 1.0, 0.05), vec3(0.62, 1.05, 0.72), 0.0); if (bd > 0.2) r = U(r, O(bd, 1.0)); else {
    Fig f = figStand(); f.head = vec3(-0.02, 1.62, 0.13); f.face = vec3(-0.22, -0.16, 1); f.haL = LN + vec3(0, 0.36, 0.0); f.elL = vec3(0.38, 1.12, 0.10); f.haR = vec3(-0.335, 1.16, 0.22); f.elR = vec3(-0.40, 1.05, -0.06);
    float d = robe(p, vec3(0, 1.45, 0.01), vec3(0.02, 0.0, -0.02), 0.155, 0.47, 1.0, 0.0, 4.0); d = min(d, robe(p, vec3(0, 1.50, 0.02), vec3(0, 1.02, 0.02), 0.13, 0.35, 0.9, 0.0, 1.0)); r = U(r, O(d, 1.0)); d = smin(limb(p, f.shL, f.elL, 0.085, 0.080), limb(p, f.elL, mix(f.elL, f.haL, 0.82), 0.08, 0.100), 0.03); d = min(d, smin(limb(p, f.shR, f.elR, 0.085, 0.080), limb(p, f.elR, mix(f.elR, f.haR, 0.82), 0.08, 0.095), 0.03)); d = smin(d, limb(p, mix(f.elL, f.haL, 0.75), mix(f.elL, f.haL, 0.5) + vec3(0.02, -0.34, -0.02), 0.075, 0.015), 0.06); r = SU(r, O(d, 1.0), 0.05);
    vec3 h = toLocal(p, f.head, f.face, vec3(0, 1, 0)) / 0.132; r = U(r, O(hood(h) * 0.132, 1.0)); d = face(h); vec3 a = vec3(abs(h.x), h.yz); d = smax(d, -ellipsoid(a - vec3(0.33, 0.06, 0.92), vec3(0.24, 0.20, 0.30)), 0.05); r = U(r, O(d * 0.132, 2.0)); r = U(r, O(ball(a - vec3(0.32, 0.05, 0.78), 0.085) * 0.132, 3.0));
    d = min(ball(p - f.haL, 0.044), ball(p - f.haR, 0.048)); for (int i = 0; i < 4; i++) { float k = float(i) - 1.5; vec3 o = f.haR + vec3(0.0, 0.024 * k, 0.03); d = min(d, tube(p, o + vec3(0.03, 0, 0.0), o + vec3(0.01, 0, 0.055), o + vec3(-0.05, 0, 0.02), 0.013, 0.011)); o = f.haL + vec3(0.024 * k, -0.01, 0.03); d = min(d, tube(p, o + vec3(0, 0.03, 0), o + vec3(0, 0.0, 0.05), o + vec3(0, -0.045, 0.01), 0.013, 0.011)); } r = U(r, O(d, 8.0));
    vec2 l = lantern(p - f.haL + vec3(0, 0.12, -0.0), 0.20); r = U(r, O(l.x, l.y > 0.5 ? 3.0 : 4.0)); r = U(r, O(torus((p - f.haL + vec3(0, 0.07, 0)).xzy, 0.055, 0.008), 4.0));
    // rope belt with little skulls of dead keys
    d = torus(p - vec3(-0.15, 1.33, 0.30) * vec3(0, 1, 0), 0.24, 0.010); for (int i = 0; i < 5; i++) { float k = float(i) - 2.0; vec3 o = vec3(0.075 * k, 1.29 - 0.10 + 0.02 * k * k, 0.305 - 0.012 * k * k); d = min(d, limb(p, vec3(0.055 * k, 1.36, 0.22), o, 0.006, 0.006)); d = min(d, octa((p - o) * vec3(1.6, 0.8, 1.8), 0.050) * 0.6); } r = U(r, O(d, 2.0));
  }
  // the scythe: shaft on the left, blade a crescent over the hood
  { vec3 q = SC(p); float d = limb(p, vec3(-0.30, -0.05, 0.42), vec3(-0.365, 1.35, 0.20), 0.020, 0.020); d = min(d, limb(p, vec3(-0.365, 1.35, 0.20), vec3(-0.50, 2.12, -0.06), 0.020, 0.024)); d = min(d, limb(p, vec3(-0.355, 1.30, 0.24), vec3(-0.27, 1.32, 0.36), 0.017, 0.022)); r = U(r, O(d - 0.004 * noise(p * 30.0), 6.0));
    vec2 c = q.xy; float o = length(c - vec2(0.02, -0.06)) - 0.66, i = length(c - vec2(0.10, -0.20)) - 0.615; float b = max(max(o, -i), dot(c, normalize(vec2(-0.78, 0.62))) - 0.68); b = max(b, -c.y - 0.02 - 0.18 * step(0.0, c.x)); r = U(r, O(max(b, abs(q.z + 0.05 * c.x) - 0.004 - 0.03 * sat(-o * 3.0) * 0.5) * 0.7, 5.0)); r = U(r, O(gem(p - vec3(-0.495, 2.08, -0.05), vec3(0.075, 0.11, 0.06), 3.0), 4.0)); r = U(r, O(limb(p, vec3(-0.495, 2.08, -0.05), vec3(-0.62, 2.22, -0.08), 0.035, 0.004), 4.0)); }
  // graves and fence
  for (int i = 0; i < 6; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 q = p - vec3(s * (0.95 + 0.28 * k), 0.0, 0.2 - 0.75 * k); q.xy = rot(s * 0.13 * sin(k * 5.0 + 1.0)) * q.xy; q.xz = rot(-s * 0.3) * q.xz; float d = i % 3 == 2 ? min(box(q - vec3(0, 0.55, 0), vec3(0.07, 0.62, 0.06), 0.015), box(q - vec3(0, 0.78, 0), vec3(0.27, 0.07, 0.06), 0.015)) : extrude(max(roundArch2(q.xy, 0.27, 0.62 + 0.06 * k), -9.0), q.z, 0.065); d = min(d, box(q - vec3(0, 0.04, 0), vec3(0.36, 0.09, 0.16), 0.02)); r = U(r, O(d * 0.9, 7.0)); }
  { vec3 q = p - vec3(0, 0, -4.6); float x = rep(q.x, 0.34); float d = max(length(vec2(x, q.z)) - 0.018, q.y - 1.35); d = min(d, max(max(abs(x), abs(q.z)) - 0.05 * (1.52 - q.y) * 4.0, max(1.32 - q.y, q.y - 1.52)) * 0.7); d = min(d, max(abs(q.y - 1.15), abs(q.z)) - 0.022); d = min(d, max(abs(q.y - 0.3), abs(q.z)) - 0.022); r = U(r, O(d, 4.0)); vec3 t = p - vec3(2.15, 0, -6.6); r = U(r, O(gnarl(t, vec3(0), vec3(0.35, 1.0, 0), vec3(-0.1, 2.0, 0), 0.24, 0.12), 6.0)); t -= vec3(-0.1, 1.9, 0); if (length(t) < 2.2) r = U(r, O(branches(warp(t, 1.6, 0.10), 0.72, 0.10, 0.60, 6), 6.0)); else r.x = min(r.x, length(t) - 1.9); }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.05 * fbm(p * 8.0, 5); if (id == 1.0) return 0.007 * strands(p, vec3(0, 1, 0), 46.0) + 0.006 * fbm(p * 22.0, 3); if (id == 7.0) return 0.03 * fbm(p * 7.0, 5); if (id == 6.0) return 0.02 * ridged(p * vec3(9, 3, 9), 3); if (id == 2.0) return 0.004 * fbm(p * 40.0, 3); return 0.003 * fbm(p * 30.0, 3); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return mat(mix(vec3(0.045, 0.040, 0.045), vec3(0.055, 0.080, 0.045), fbm(p * 4.0, 4)), 0.95); if (id == 1.0) { Mat m = mCloth(p, vec3(0.085, 0.050, 0.115)); float b = smoothstep(0.014, 0.006, abs(p.y - 1.045 - 0.02 * sin(atan(p.x, p.z) * 12.0))) * step(length(p.xz), 0.45); m.col = mix(m.col, vec3(0.30, 0.42, 0.20), b); return m; }
  if (id == 2.0) { Mat m = mat(vec3(0.72, 0.66, 0.52) * (0.75 + 0.4 * fbm(p * 20.0, 3)), 0.6); m.sss = 0.3; return m; } if (id == 3.0) return mNeon(vec3(0.42, 1.0, 0.45), 3.6); if (id == 4.0) return mSteel(p, vec3(0.16, 0.15, 0.19));
  if (id == 5.0) { Mat m = mSteel(p, vec3(0.50, 0.54, 0.60)); vec2 c = SC(p).xy; float i = length(c - vec2(0.10, -0.20)) - 0.615; m.emi = vec3(0.35, 2.4, 0.60) * smoothstep(0.045, 0.006, i) + vec3(0.03, 0.30, 0.07) * smoothstep(0.16, 0.0, i) + vec3(0.2, 1.4, 0.35) * smoothstep(0.012, 0.004, abs(ridged2(c * 7.0, 2) - 0.85) * 0.3) * smoothstep(0.02, 0.05, i) * 0.6; return m; }
  if (id == 6.0) return mBark(p * 2.0, vec3(0.13, 0.095, 0.085)); if (id == 7.0) return coat(mStone(p, vec3(0.17, 0.165, 0.19), 2.5), p, n, vec3(0.05, 0.10, 0.045), 0.35); return mSkin(vec3(0.34, 0.30, 0.29));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, LN, 0.22, vec3(0.08, 0.42, 0.11)) + halo(ro, rd, t, vec3(0, 1.8, -1.2), 0.95, vec3(0.025, 0.085, 0.05));
  for (int i = 0; i < 4; i++) { float f = float(i), Z = 1.6 - 1.7 * f, s = (Z - ro.z) / rd.z; vec3 h = ro + rd * s; if (t > s) { float m = fbm(vec3(h.x * 0.9 + f * 7.0, h.y * 2.2, f), 5); col = mix(col, vec3(0.040, 0.085, 0.070), 0.60 * smoothstep(0.34, 0.7, m) * smoothstep(0.75, 0.0, h.y)); } }
  embers(uv, 6.0, 3.6, 0.0045, vec2(0.15, 1.0), vec3(0.4, 1.6, 0.5), 2.6, col, z);
}
