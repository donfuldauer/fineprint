// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Kit check: stag, feathered and leather wings, tentacle, horn, crystals.
void scene() { S.ro = vec3(0, 1.3, 7.5); S.ta = vec3(0, 1.15, 0); S.focal = 2.6; S.skyCol = vec3(0.22, 0.28, 0.42); S.rimCol = vec3(1.6, 2.2, 3.4); S.ao = 0.2; S.lp[0] = vec3(0.55, 1.0, 0.9); S.lc[0] = vec3(2.0, 1.0, 0.3); S.lr[0] = 0.4; }
vec3 sky(vec3 rd) { return skyGrad(rd, vec3(0.03, 0.05, 0.10), vec3(0.22, 0.20, 0.24), vec3(0.05), 0.3); }
vec4 map(vec3 p) {
  vec4 r = O(p.y, 0.0);
  { vec3 q = p - vec3(-0.55, 0, 0.3); q.xz = rot(-0.75) * q.xz; q /= 0.72; Quad b = quadStand(); float d = quadBody(q, b); vec3 h = toLocal(q, b.head, b.muzzle, vec3(0, 1, 0)) / b.headS; d += 0.012 * strands(q, vec3(0, -0.4, -1), 26.0); r = U(r, O(d * 0.72 * 0.9, 1.0)); r = U(r, O(beastEyes(h) * b.headS * 0.72, 2.0)); r = SU(r, O(beastEars(h, 1.2) * b.headS * 0.72, 1.0), 0.02); vec3 a = q - b.head - vec3(0, 0.12, -0.05); r = U(r, O(antlers(a, 0.42) * 0.72, 3.0)); }
  { vec3 q = p - vec3(0.15, 2.45, -0.3); vec2 w = wing(vec3(abs(q.x) - 0.05, q.yz), 0.62, 0.0); r = U(r, vec4(w.x, 4.0, 4.0, 0)); }
  { vec3 q = p - vec3(0.62, 1.45, 0.2); vec2 w = wingBat(vec3(abs(q.x) - 0.04, q.yz), 0.42, 0.0); r = U(r, O(w.x, 5.0 + w.y)); w = wingBat(vec3(p.x - 0.2, p.y - 0.75, p.z - 0.6), 0.4, 1.0); r = U(r, O(w.x, 5.0 + w.y)); }
  { vec2 t = tentacle(p, vec3(1.0, 0, 0.3), vec3(1.5, 1.4, 0.3), vec3(0.75, 0.85, 0.7), 0.15, 0.02, vec3(-1, -0.3, 0.4), 14.0); r = U(r, O(t.x, 7.0 + t.y)); }
  r = U(r, O(crystals(p - vec3(0.45, 0, 0.9), 0.07, 0.42, 7, 2.0), 9.0)); r = U(r, O(horn(p, vec3(-1.15, 0.0, 0.8), vec3(-1.4, 0.5, 0.8), vec3(-0.95, 0.7, 0.9), 0.10, 9.0), 3.0)); return r;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 1.0) return mFur(p, vec3(0.16, 0.08, 0.04), vec3(0.42, 0.24, 0.12)); if (id == 2.0) return mNeon(vec3(1.0, 0.8, 0.3), 3.0); if (id == 3.0) return mat(vec3(0.55, 0.45, 0.32), 0.5); if (id == 5.0) return mSkin(vec3(0.10, 0.04, 0.08)); if (id == 6.0) { Mat m = mSkin(vec3(0.32, 0.05, 0.09)); m.sss = 1.0; return m; } if (id == 7.0) { Mat m = mSkin(vec3(0.08, 0.18, 0.25)); m.rough = 0.25; return m; } if (id == 8.0) return mSkin(vec3(0.6, 0.35, 0.4)); if (id == 9.0) return mCrystal(vec3(0.03, 0.08, 0.2), vec3(0.2, 0.6, 0.7));
  if (id == 4.0) { vec3 q = p - vec3(0.15, 2.45, -0.3); float s = wing(vec3(abs(q.x) - 0.05, q.yz), 0.62, 0.0).y; Mat m = mat(mix(vec3(0.75, 0.70, 0.62), vec3(0.20, 0.14, 0.12), s), 0.7); m.sss = 0.7; m.sheen = 0.4; return m; } return mStone(p, vec3(0.2), 2.0);
}
