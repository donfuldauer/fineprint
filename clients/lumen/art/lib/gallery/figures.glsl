// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Kit check: a plated knight with cape, sword and shield; a hooded lantern bearer; heads.
void scene() { S.ro = vec3(0, 1.3, 7.5); S.ta = vec3(0, 1.15, 0); S.focal = 3.2; S.skyCol = vec3(0.22, 0.28, 0.42); S.rimCol = vec3(1.6, 2.2, 3.4); S.ao = 0.2; S.lp[0] = vec3(0.55, 1.0, 0.9); S.lc[0] = vec3(2.0, 1.0, 0.3); S.lr[0] = 0.4; }
vec3 sky(vec3 rd) { return skyGrad(rd, vec3(0.03, 0.05, 0.10), vec3(0.22, 0.20, 0.24), vec3(0.05), 0.3); }
// 1 steel, 2 gold, 3 cloth, 4 robe, 5 light, 6 skin, 7 hair, 8 dark
vec4 map(vec3 p) {
  vec4 r = O(p.y, 0.0);
  { vec3 q = p - vec3(-0.62, 0, 0); q.xz = rot(-0.35) * q.xz; float bd = box(q - vec3(0, 1.1, 0), vec3(0.95, 1.2, 0.8), 0.0); if (bd > 0.3) r = U(r, O(bd, 1.0)); else {
    Fig f = figStand(); f.haR = vec3(-0.36, 1.12, 0.32); f.elR = vec3(-0.36, 1.18, -0.02); f.haL = vec3(0.40, 1.10, 0.20); f.elL = vec3(0.36, 1.18, -0.06); f.ftL = vec3(0.24, 0.05, 0.10); f.knL = vec3(0.19, 0.5, 0.12); f.ftR = vec3(-0.18, 0.05, -0.10);
    vec2 a = figPlate(q, f); r = U(r, O(a.x, 1.0 + a.y)); r = U(r, O(figBody(q, f), 8.0)); vec3 h = toLocal(q, f.head, f.face, vec3(0, 1, 0)) / 0.12; r = U(r, O(helm(h, 0.35) * 0.12, 1.0));
    r = U(r, O(cape(q, vec3(0, 1.46, -0.13), 0.22, 0.52, 1.35, vec3(0.35, 0, -0.35), 1.0, 1.0), 3.0)); a = sword(q, f.haR, vec3(-0.25, 1, 0.25), vec3(1, 0, 0), 1.0, 0.042); r = U(r, O(a.x, a.y == 0.0 ? 1.0 : 2.0)); a = shield(q, f.haL + vec3(0.06, -0.05, 0.08), vec3(0.5, 0, 1), 0.30); r = U(r, O(a.x, a.y == 0.0 ? 3.0 : 2.0)); } }
  { vec3 q = p - vec3(0.62, 0, 0); q.xz = rot(0.3) * q.xz; Fig f = figStand(); f.haL = vec3(0.30, 1.05, 0.36); f.elL = vec3(0.32, 1.12, 0.05); f.haR = vec3(-0.40, 1.30, 0.22); f.elR = vec3(-0.36, 1.12, 0.0); vec3 h = toLocal(q, f.head, vec3(0, -0.12, 1), vec3(0, 1, 0)) / 0.12;
    r = U(r, O(robe(q, vec3(0, 1.42, 0), vec3(0, 0.0, 0), 0.15, 0.44, 1.0, 0.0, 2.0), 4.0)); float a = min(limb(q, f.shL, f.elL, 0.08, 0.085), limb(q, f.elL, f.haL, 0.08, 0.13)); a = min(a, min(limb(q, f.shR, f.elR, 0.08, 0.085), limb(q, f.elR, f.haR, 0.08, 0.12))); r = SU(r, O(a, 4.0), 0.06);
    r = U(r, O(hood(h) * 0.12, 4.0)); r = U(r, O(face(h) * 0.12, 6.0)); r = U(r, O(eyes(h) * 0.12, 5.0)); r = U(r, O(min(ball(q - f.haL, 0.05), ball(q - f.haR, 0.05)), 6.0)); vec2 l = lantern(q - f.haL + vec3(0, 0.04, 0), 0.13); r = U(r, O(l.x, l.y > 0.5 ? 5.0 : 2.0)); l = spear(q, f.haR, vec3(0, 1, 0), 1.2, 0.75, 0.018); r = U(r, O(l.x, l.y == 0.0 ? 1.0 : 2.0)); }
  { vec3 h = (p - vec3(-0.38, 2.28, 0.4)) / 0.17; h.xz = rot(0.35) * h.xz; r = U(r, O(face(h) * 0.17, 6.0)); float d = 1e3; for (int i = 0; i < 8; i++) { float f = float(i) - 3.5; d = min(d, lock_(h, vec3(0.1 * f, 1.0, 0.25), vec3(0.42 * f, 1.0 - 0.02 * f * f, -0.5), vec3(0.40 * f, -1.9, -0.2 - 0.2 * abs(f)), 0.42, f)); } r = U(r, O(d * 0.17, 7.0)); }
  { vec3 h = (p - vec3(0.40, 2.28, 0.4)) / 0.17; h.xz = rot(-0.5) * h.xz; r = U(r, O(helm(h, 0.5) * 0.17, 1.0)); } return r;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 1.0) return mSteel(p, vec3(0.62, 0.66, 0.74)); if (id == 2.0) return mGold(p); if (id == 3.0) return mCloth(p, vec3(0.42, 0.035, 0.045)); if (id == 4.0) return mCloth(p, vec3(0.10, 0.085, 0.20)); if (id == 5.0) return mNeon(vec3(1.0, 0.6, 0.2), 4.0); if (id == 6.0) return mSkin(vec3(0.62, 0.40, 0.30)); if (id == 7.0) return mFur(p, vec3(0.20, 0.05, 0.02), vec3(0.55, 0.18, 0.06)); if (id == 8.0) return mCloth(p, vec3(0.05)); return mStone(p, vec3(0.2), 2.0);
}
