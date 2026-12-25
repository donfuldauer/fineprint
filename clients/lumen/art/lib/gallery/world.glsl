// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Kit check: temple, gothic spire, keep, city, column, tree, ferns, rock.
void scene() { S.ro = vec3(0, 1.3, 7.5); S.ta = vec3(0, 1.15, 0); S.focal = 2.6; S.skyCol = vec3(0.22, 0.28, 0.42); S.rimCol = vec3(1.6, 2.2, 3.4); S.ao = 0.2; S.lp[0] = vec3(0.55, 1.0, 0.9); S.lc[0] = vec3(2.0, 1.0, 0.3); S.lr[0] = 0.4; }
vec3 sky(vec3 rd) { return skyGrad(rd, vec3(0.03, 0.05, 0.10), vec3(0.22, 0.20, 0.24), vec3(0.05), 0.3); }
vec4 map(vec3 p) {
  vec4 r = O(p.y, 0.0); vec3 q = p - vec3(-0.75, 0, -0.4); q.xz = rot(0.4) * q.xz; r = U(r, O(stepPyramid(q, 0.62, 0.85, 7.0, 0.11), 1.0)); q = p - vec3(0.30, 0, -0.6); q.xz = rot(0.5) * q.xz; r = U(r, O(spire(q, 0.20, 1.25), 1.0)); r = U(r, O(keep(p - vec3(1.05, 0, -0.5), 0.22, 1.35), 1.0));
  r = U(r, O(column(p - vec3(-1.35, 0, 0.6), 0.09, 0.9), 1.0)); q = p - vec3(0.95, 0, 0.7); r = U(r, O(branches(warp(q, 2.5, 0.05), 0.42, 0.05, 0.55, 6), 2.0)); r = U(r, O(rock(p - vec3(0.35, 0.1, 0.9), vec3(0.24, 0.18, 0.2), 1.0), 1.0));
  q = p - vec3(-0.45, 0, 0.9); float id; vec2 k = polar(q.xz, 7.0, id); r = U(r, vec4(frond(vec3(k.x, q.y, k.y), vec3(0.02, 0, 0), vec3(0.18, 0.5, 0), vec3(0.55, 0.22, 0), 0.10, 15.0).x, 3, 3, 0)); q = p - vec3(-0.9, 0, 1.1); k = polar(q.xz, 6.0, id); r = U(r, vec4(frond(vec3(k.x, q.y, k.y), vec3(0.02, 0, 0), vec3(0.18, 0.45, 0), vec3(0.45, 0.12, 0), 0.09, 0.0).x, 3, 3, 0));
  r = U(r, O(foliage(p - vec3(-0.1, 2.25, 0), vec3(0.5, 0.3, 0.4), 1.0), 3.0)); { vec2 c = city(p - vec3(0, 0, -6), 0.7, 0.6, 3.6, 2.0); r = U(r, vec4(max(c.x, p.z + 3.0), 4, 4, 0)); } return r;
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 2.0) return mBark(p, vec3(0.2, 0.13, 0.09)); if (id == 3.0) return mLeaf(p, vec3(0.03, 0.09, 0.03), vec3(0.14, 0.3, 0.06)); if (id == 4.0) { Mat m = mat(vec3(0.05, 0.06, 0.09), 0.5); vec2 u = vec2(abs(n.x) > abs(n.z) ? p.z : p.x, p.y) * 14.0; m.emi = abs(n.y) < 0.5 ? mix(vec3(1.0, 0.6, 0.25), vec3(0.3, 0.8, 1.0), hash2(floor(u))) * windows(u, 0.35, 1.0) * 1.6 : vec3(0); return m; } return mStone(p, vec3(0.42, 0.38, 0.32), 3.0);
}
