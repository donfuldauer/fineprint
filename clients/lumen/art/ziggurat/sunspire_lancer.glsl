// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Sunspire Lancer: gold plate, ivory cape and a spear that has caught the noon sun.
//@ focus 0.5 0.36 0.42
//@ exposure 0.92
//@ contrast 0.5
//@ inkCol 0.08 0.06 0.10
#define STEPS 180
#define STEPK 0.8

const vec3 GR = vec3(-0.12, 1.14, 0.30); const vec3 DR = vec3(-0.655, 0.640, 0.400);
void scene() {
  S.ro = vec3(0.35, 0.42, 6.0); S.ta = vec3(-0.06, 1.06, 0.0); S.focal = 3.05; S.roll = 0.05; S.far = 90.0;
  S.keyDir = normalize(vec3(-0.70, 0.80, 0.55)); S.keyCol = vec3(3.4, 2.75, 1.75); S.keySoft = 0.05; S.rimDir = normalize(vec3(0.8, 0.35, -0.7)); S.rimCol = vec3(1.1, 1.9, 3.0);
  S.skyCol = vec3(0.16, 0.26, 0.42); S.groundCol = vec3(0.17, 0.12, 0.06); S.ao = 0.16; S.fogCol = vec3(0.16, 0.30, 0.42); S.fog = 0.010; S.lp[0] = GR + DR * 1.62; S.lc[0] = vec3(5.0, 3.6, 1.3); S.lr[0] = 0.35;
}
vec3 sky(vec3 rd) {
  vec3 c = skyGrad(rd, vec3(0.006, 0.055, 0.19), vec3(0.15, 0.31, 0.40), vec3(0.20, 0.30, 0.30), 0.35); vec3 d = normalize(vec3(-0.35, 0.55, -1.0)); vec4 k = cumulus(rd, d, 2.0, 0.60, vec3(0.62, 0.56, 0.46), vec3(0.055, 0.135, 0.27), 2.7); return mix(c, k.rgb, k.a * smoothstep(-0.05, 0.05, rd.y) * smoothstep(0.75, 0.30, rd.y));
}
Fig pose() {
  Fig f = figStand(); f.hip = vec3(0.06, 0.86, -0.02); f.chest = vec3(0.02, 1.18, 0.05); f.neck = vec3(-0.01, 1.36, 0.09); f.head = vec3(-0.035, 1.52, 0.14); f.face = vec3(-0.55, 0.06, 1);
  f.shR = vec3(-0.19, 1.33, 0.13); f.shL = vec3(0.20, 1.29, 0.0); f.haR = GR + DR * 0.36; f.elR = vec3(-0.40, 1.16, 0.30); f.haL = GR - DR * 0.42; f.elL = vec3(0.42, 1.06, -0.05);
  f.hpL = vec3(0.15, 0.83, -0.05); f.hpR = vec3(-0.03, 0.83, 0.02); f.knR = vec3(-0.30, 0.62, 0.34); f.ftR = vec3(-0.40, 0.12, 0.30); f.knL = vec3(0.34, 0.47, -0.12); f.ftL = vec3(0.58, 0.05, -0.42); f.w = 1.02; return f;
}
// 0 rock, 1 ivory steel, 2 gold, 3 cape, 4 under, 5 light, 6 temple, 7 canopy, 8 plume
vec4 map(vec3 p) {
  vec4 r = O(min(rock(p - vec3(0.35, -0.42, -0.2), vec3(1.25, 0.46, 0.95), 2.0), rock(p - vec3(-0.45, -0.28, 0.35), vec3(0.55, 0.38, 0.45), 7.0)), 0.0); r = U(r, O(rock(p - vec3(0.8, -1.4, 0.1), vec3(1.5, 1.0, 1.0), 4.0), 0.0));
  float bd = box(p - vec3(0.10, 1.05, 0.0), vec3(1.25, 1.25, 1.15), 0.0); if (bd > 0.25) r = U(r, O(bd, 2.0)); else {
    Fig f = pose(); vec2 a = figPlate(p, f); r = U(r, O(a.x, a.y < 0.5 ? 1.0 : 2.0)); r = U(r, O(figBody(p, f), 4.0)); vec3 h = toLocal(p, f.head, f.face, vec3(0, 1, 0)) / 0.125; r = U(r, O(helm(h, 0.0) * 0.125, 2.0)); r = U(r, O(max(eyes((h - vec3(0, 0.05, 0.02)) * vec3(1, 1.2, 1)), -9.0) * 0.10, 5.0));
    // sunburst crest
    { vec3 q = h - vec3(0, 0.35, 0.05); float id; vec2 k = polar(q.xy, 18.0, id); float L = mod(id + 18.0, 2.0) < 0.5 ? 1.15 : 0.70; float d = max(max(abs(k.y) - 0.15 * (1.0 - (k.x - 0.9) / L), k.x - 0.9 - L), max(0.85 - k.x, abs(q.z) - 0.04)); d = max(d, -q.y + 0.05); r = U(r, O(d * 0.125 * 0.8, 2.0)); r = U(r, O(max(abs(length(q.xy) - 1.02) - 0.09, max(abs(q.z) - 0.07, -q.y + 0.02)) * 0.125, 2.0)); }
    // tabard and cape
    float d = robe(p, f.hip + vec3(0, 0.05, 0), f.hip + vec3(0.03, -0.42, -0.02), 0.15, 0.32, 1.0, 0.55, 1.0); r = U(r, O(d, 3.0)); vec3 q = p; q.xz = rot(0.35) * q.xz; r = U(r, O(cape(q, vec3(0.0, 1.37, -0.10), 0.20, 0.62, 1.10, vec3(0.85, 0.34, -0.45), 1.7, 2.0), 3.0));
    a = spear(p, GR, DR, 1.15, 1.18, 0.021); r = U(r, O(a.x, a.y == 0.0 ? 5.0 : a.y == 1.0 ? 2.0 : 8.0)); { vec3 l = toLocal(p, GR + DR * 1.16, DR, vec3(0, 1, 0)); float id; vec2 k = polar(l.xy, 6.0, id); r = U(r, O(horn(vec3(k.x, k.y, l.z), vec3(0.01, 0, 0), vec3(0.16, 0, 0.03), vec3(0.15, 0, 0.22), 0.020, 2.0), 2.0)); }
  }
  if (p.z < -4.0) { vec3 t = p - vec3(3.3, -3.6, -20.0); t.xz = rot(0.5) * t.xz; r = U(r, O(stepPyramid(t, 3.4, 5.4, 9.0, 0.5), 6.0)); t = p - vec3(-6.5, -3.6, -30.0); r = U(r, O(stepPyramid(t, 3.4, 4.6, 8.0, 0.5), 6.0)); float g = p.y + 2.9 - 0.8 * fbm2(p.xz * 0.4, 3) - 0.4 * billow2(p.xz, 3); r = U(r, O(g * 0.6, 7.0)); } else r.x = min(r.x, max(p.z + 3.8, p.y + 2.5) + 0.3);
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.04 * fbm(p * 4.0, 5) + 0.02 * ridged(p * 2.0, 4); if (id == 3.0) return 0.005 * strands(p, vec3(0.3, 1, 0), 60.0); if (id == 7.0) return 0.22 * leaves(p, 2.0); if (id == 6.0) return 0.06 * fbm(p * 3.0, 4); if (id == 1.0) return 0.004 * smoothstep(0.4, 0.6, ridged(p * 9.0, 3)); return 0.004 * fbm(p * 30.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return coat(mStone(p, vec3(0.42, 0.36, 0.27), 2.2), p, n, vec3(0.16, 0.24, 0.06), 0.36); if (id == 1.0) { Mat m = mSteel(p, vec3(0.92, 0.84, 0.68)); m.metal = 0.6; return m; } if (id == 2.0) return mGold(p);
  if (id == 3.0) { Mat m = mCloth(p, vec3(0.52, 0.045, 0.030)); m.sss = 0.7; return m; } if (id == 4.0) return mCloth(p, vec3(0.10, 0.06, 0.05)); if (id == 5.0) return mNeon(vec3(1.0, 0.78, 0.34), 3.4); if (id == 8.0) return mCloth(p, vec3(0.20, 0.10, 0.05));
  if (id == 6.0) return coat(mStone(p, vec3(0.46, 0.39, 0.28), 1.2), p, n, vec3(0.13, 0.20, 0.05), 0.40); return mLeaf(p * 0.5, vec3(0.035, 0.095, 0.035), vec3(0.17, 0.27, 0.06));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 T = GR + DR * 1.55; col += halo(ro, rd, t, T, 0.36, vec3(0.62, 0.42, 0.14)); vec3 q = T - ro; vec3 fw = normalize(S.ta - S.ro), rt = normalize(cross(fw, vec3(sin(S.roll), cos(S.roll), 0))), up = cross(rt, fw); vec2 s = vec2(dot(q, rt), dot(q, up)) * S.focal / dot(q, fw), e = uv - s; float a = atan(e.y, e.x), l = length(e);
  col += vec3(1.1, 0.75, 0.28) * (0.012 / (abs(e.x * 0.64 + e.y * 0.77) + 0.012) + 0.012 / (abs(e.x * 0.77 - e.y * 0.64) + 0.012)) * exp(-l * 9.0) + vec3(0.35, 0.25, 0.10) * smoothstep(0.55, 0.75, noise2(vec2(a * 7.0 + 30.0, 2.0))) * exp(-l * 3.4);
  embers(uv, 3.0, 4.0, 0.004, vec2(-0.7, 0.7), vec3(1.6, 1.1, 0.4), 3.0, col, z); flakes(uv, 12.0, 2.0, 0.020, 0, vec3(0.95, 0.85, 0.62), vec3(0.85, 0.62, 0.30), 3.0, col, z);
}
