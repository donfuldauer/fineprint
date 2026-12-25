// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Gilded Antlerking: a white stag carries the morning sun between antlers of gold.
//@ focus 0.5 0.36 0.42
//@ exposure 0.92
//@ contrast 0.5
//@ gain 1.0 0.99 0.92
#define STEPS 200
#define STEPK 0.8

const float SC = 1.12, YAW = -0.75; const vec3 AT = vec3(0.10, 0.20, 0.0);
void scene() {
  S.ro = vec3(0.25, 0.70, 7.0); S.ta = vec3(0.18, 1.80, 0.0); S.focal = 2.60; S.far = 60.0;
  S.keyDir = normalize(vec3(-0.75, 0.70, 0.35)); S.keyCol = vec3(3.0, 2.2, 1.2); S.keySoft = 0.07; S.rimDir = normalize(vec3(0.35, 0.65, -0.9)); S.rimCol = vec3(2.3, 1.5, 0.55);
  S.skyCol = vec3(0.11, 0.18, 0.17); S.groundCol = vec3(0.07, 0.08, 0.03); S.ao = 0.22; S.fogCol = vec3(0.050, 0.100, 0.060); S.fogSun = vec3(0.10, 0.07, 0.02); S.fog = 0.050; S.fogY = 0.35; S.fogTop = 0.8;
}
vec3 sunAt() { return vec3(0.72, 3.45, -2.4); }
vec3 sky(vec3 rd) { vec3 d = normalize(sunAt() - S.ro); float a = acos(clamp(dot(rd, d), -1.0, 1.0)); vec3 c = mix(vec3(0.19, 0.20, 0.07), vec3(0.006, 0.040, 0.034), smoothstep(0.0, 0.42, a)) * (0.6 + 0.8 * fbm(rd * 7.0, 5)); c += vec3(0.45, 0.27, 0.07) * exp(-a * 11.0); return mix(c, vec3(1.7, 1.10, 0.42), smoothstep(0.088, 0.085, a)); }
Quad pose() { Quad q = quadStand(); q.head = vec3(0.10, 1.72, 0.74); q.muzzle = vec3(-0.02, -0.40, 1.0); q.neck = 0.165; q.fR = vec3(-0.17, 0.30, 0.72); q.fL = vec3(0.15, 0.0, 0.40); q.bL = vec3(0.18, -0.02, -0.55); q.bR = vec3(-0.16, 0.0, -0.86); q.headS = 0.158; return q; }
vec3 L_(vec3 p) { p -= AT; p.xz = rot(YAW) * p.xz; return p / SC; }
vec3 H_(vec3 q, Quad b) { return toLocal(q, b.head, b.muzzle, vec3(0, 1, 0)) / b.headS; }
// 0 rock, 1 fur, 2 gold, 3 light, 4 mane, 5 fern, 6 trunk, 7 foliage, 8 hoof
vec4 map(vec3 p) {
  vec4 r = O(min(rock(p - vec3(0.15, -0.55, -0.1), vec3(1.75, 0.80, 1.25), 3.0), rock(p - vec3(-0.62, 0.12, 0.55), vec3(0.55, 0.42, 0.50), 8.0)), 0.0); r = U(r, O((p.y + 0.55 - 0.35 * fbm2(p.xz * 0.8, 3)) * 0.8, 9.0));
  float bd = length(p - vec3(0, 1.85, 0.1)) - 2.05; if (bd > 0.3) r = U(r, O(bd, 1.0)); else {
    vec3 q = L_(p); Quad b = pose(); float d = quadBody(q, b); vec3 h = H_(q, b); d += 0.016 * (strands(q, vec3(0, -0.5, -1), 24.0) - 0.5) * smoothstep(1.2, 2.4, length(h)); r = U(r, O(d * SC * 0.9, 1.0)); r = U(r, O(beastEyes(h) * b.headS * SC, 3.0)); r = SU(r, O(beastEars(h - vec3(0, 0.05, 0), 1.35) * b.headS * SC, 1.0), 0.02);
    // mane down the throat and chest
    d = 1e3; for (int i = 0; i < 10; i++) { float k = float(i), s = i % 2 == 0 ? 1.0 : -1.0, u = floor(k * 0.5) / 4.0; vec3 a = mix(vec3(0.03, 1.62, 0.70), vec3(0.0, 1.08, 0.66), u) + vec3(s * 0.05, 0, 0); d = min(d, lock_(q, a, a + vec3(s * 0.05, -0.14, 0.10), a + vec3(s * 0.04, -0.44 + 0.06 * u, 0.03 + 0.05 * u), 0.095, k)); } r = SU(r, O(d * SC, 4.0), 0.05);
    // the crown
    vec3 up = normalize(vec3(-0.06, 1.0, -0.10)), o = b.head + vec3(-0.015, 0.105, -0.04); vec3 a = toLocal(q, o, normalize(vec3(-0.45, 0.10, 0.85)), up); r = U(r, O((antlers(warp(a, 3.0, 0.025), 0.90) - 0.012) * SC * 0.9, 2.0));
    // gilding: brow piece, collar with a sun
    d = octa((h - vec3(0, 0.62, 0.82)) * vec3(1.5, 0.8, 1.6), 0.34) * b.headS * 0.6; vec3 c = toLocal(q, vec3(0.02, 1.20, 0.56), normalize(vec3(0.02, 0.62, 0.42)), vec3(0, 0, 1)); d = min(d, abs(length(c.xy * vec2(1.0, 0.86)) - 0.235) - 0.018 + step(0.032, abs(c.z)) * abs(c.z)); vec3 g = q - vec3(0.02, 1.02, 0.86); float id; vec2 k = polar(g.xy, 10.0, id); d = min(d, max(max(abs(k.y) - 0.030 * (1.0 - (k.x - 0.05) / 0.08), k.x - 0.13), abs(g.z) - 0.015)); d = min(d, ellipsoid(g, vec3(0.062, 0.062, 0.035))); r = U(r, O(d * SC * 0.7, 2.0));
  }
  // flowers and ferns
  for (int i = 0; i < 3; i++) { vec3 o = i == 0 ? vec3(-1.45, -0.42, 1.6) : i == 1 ? vec3(1.55, -0.45, 1.5) : vec3(1.35, 0.0, -0.7); vec3 e = p - o; if (length(e - vec3(0, 0.4, 0)) < 1.25) { float id; vec2 k = polar(rot(0.4 * float(i)) * e.xz, 9.0, id); float L = 0.85 + 0.35 * hash1(id + 5.0 * float(i)); r = U(r, vec4(frond(vec3(k.x, e.y, k.y), vec3(0.03, 0, 0), vec3(0.36 * L, 0.95 * L, 0), vec3(1.0 * L, 0.5 * L, 0), 0.18, 24.0).x, 5, 5, 0)); } else r.x = min(r.x, length(e - vec3(0, 0.4, 0)) - 1.0); }
  // cathedral of trees
  { vec3 q = warp(p, 0.8, 0.12); float s = p.x < 0.0 ? -1.0 : 1.0; for (int i = 0; i < 3; i++) { float k = float(i); vec3 o = vec3(s * (2.0 + 0.25 * k + 0.35 * sin(k * 3.0 + s)), -0.5, -2.0 - 3.2 * k); r = U(r, O((length(q.xz - o.xz) - 0.34 - 0.40 * exp(-(q.y + 0.5) * 1.6)) * 0.8, 6.0)); } }
  if (p.y > 2.6 && p.z < 0.5) { float d = 1e3; for (int i = 0; i < 6; i++) { float k = float(i); vec3 o = vec3(-3.3 + 1.32 * k, 5.35 - 0.62 * abs(k - 2.5), -2.4 + 0.6 * sin(k * 5.0)); d = min(d, foliage(p - o, vec3(0.95, 0.5, 0.7), k * 3.0)); } r = U(r, O(d, 7.0)); } else r.x = min(r.x, max(2.9 - p.y, p.z - 0.2) + 0.2);
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 1.0 || id == 4.0) return 0.010 * strands(L_(p), vec3(0, -0.6, -1), 60.0); if (id == 0.0) return 0.035 * fbm(p * 5.0, 5) + 0.02 * ridged(p * 2.2, 4); if (id == 6.0) return 0.07 * ridged(p * vec3(4, 1.2, 4), 5); if (id == 7.0) return 0.08 * leaves(p, 6.0); if (id == 9.0) return 0.05 * fbm(p * 8.0, 4); if (id == 2.0) return 0.007 * ridged(p * 16.0, 3); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return coat(mStone(p, vec3(0.30, 0.28, 0.22), 2.2), p, n, vec3(0.13, 0.22, 0.05), 0.46);
  if (id == 1.0) { vec3 q = L_(p); float lg = smoothstep(0.75, 0.25, q.y); vec3 c = mix(vec3(0.56, 0.47, 0.34), vec3(0.24, 0.13, 0.07), lg); vec3 h = H_(q, pose()); c = mix(c, vec3(0.17, 0.095, 0.06), max(smoothstep(0.9, 2.1, h.z), smoothstep(0.55, 0.25, length(vec2(abs(h.x) - 0.75, h.y - 0.18) * vec2(0.8, 1.0))) * step(0.2, h.z)) * step(length(h), 3.4)); c = mix(c, vec3(0.05, 0.035, 0.03), smoothstep(0.075, 0.055, q.y)); float w = smoothstep(0.035, 0.012, abs(ridged(q * 2.6 + 2.0, 1) - 0.80) * 0.6) * smoothstep(0.5, 0.75, q.y) * step(q.z, 0.75); Mat m = mFur(p, c * 0.75, c * 1.2); m.emi = vec3(0.95, 0.52, 0.12) * w * 0.7; return m; }
  if (id == 2.0) { Mat m = mGold(p); m.emi = vec3(0.10, 0.050, 0.010); return m; } if (id == 3.0) return mNeon(vec3(1.0, 0.72, 0.25), 3.2); if (id == 4.0) { Mat m = mFur(p, vec3(0.42, 0.33, 0.21), vec3(0.76, 0.66, 0.48)); return m; }
  if (id == 5.0) { Mat m = mLeaf(p, vec3(0.025, 0.09, 0.03), vec3(0.11, 0.24, 0.05)); m.bump = 0.0; return m; } if (id == 6.0) return coat(mBark(p, vec3(0.13, 0.10, 0.065)), p, n, vec3(0.09, 0.17, 0.04), 0.45); if (id == 7.0) return mLeaf(p, vec3(0.025, 0.085, 0.03), vec3(0.15, 0.26, 0.05)); return mLeaf(p, vec3(0.03, 0.08, 0.03), vec3(0.10, 0.18, 0.04));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 q = sunAt() - ro, fw = normalize(S.ta - S.ro), rt = normalize(cross(fw, vec3(0, 1, 0))), up = cross(rt, fw); vec2 s = vec2(dot(q, rt), dot(q, up)) * S.focal / dot(q, fw), e = uv - s; float a = atan(e.y, e.x), l = length(e);
  col += vec3(0.27, 0.185, 0.05) * smoothstep(0.42, 0.78, noise2(vec2(a * 6.0 + 30.0, 2.0)) * 0.6 + noise2(vec2(a * 17.0 + 60.0, 5.0)) * 0.4) * exp(-l * 1.7) * smoothstep(0.15, 0.4, l) * smoothstep(2.0, 6.0, t) + vec3(0.10, 0.06, 0.015) * exp(-l * 4.0);
  flakes(uv, 6.0, 2.3, 0.020, 1, vec3(0.90, 0.66, 0.16), vec3(0.52, 0.42, 0.08), 3.0, col, z); embers(uv, 9.0, 4.0, 0.004, vec2(0.3, 1.0), vec3(1.6, 1.1, 0.35), 3.0, col, z);
}
