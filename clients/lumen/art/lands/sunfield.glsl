// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Sunfield: a ruined sun gate over ripe wheat, the evening sun caught in its ring.
//@ focus 0.5 0.38 0.40
//@ exposure 0.86
//@ contrast 0.5
//@ gain 1.0 0.97 0.88
//@ inkCol 0.22 0.09 0.03
#define STEPS 190
#define STEPK 0.8

const vec3 GATE = vec3(0.0, 3.15, -5.0);
float ground(vec2 q) { return 0.35 * sin(q.x * 0.33 + 0.6) * sin(q.y * 0.27 + 1.0) + 0.16 * sin(q.x * 0.9 + q.y * 0.5) - 0.035 * max(0.0, q.y + 3.0) * 1.2 + 0.25; }
float hills(vec2 q) { return -0.6 + 1.5 * fbm2(q * 0.13 + 3.0, 3) * smoothstep(-7.0, -16.0, q.y) + 3.2 * smoothstep(-20.0, -44.0, q.y) * fbm2(q * 0.06 + 9.0, 4); }
float path(vec2 q) { return abs(q.x - 0.55 * sin(q.y * 0.55 + 0.6) * smoothstep(-4.0, 3.0, q.y)) - 0.34 - 0.03 * max(q.y, 0.0); }

void scene() {
  S.ro = vec3(0.0, 1.75, 6.2); S.ta = vec3(0.0, 2.42, -5.0); S.focal = 1.85; S.far = 90.0;
  S.keyDir = normalize(vec3(0.05, 0.255, -1.0)); S.keyCol = vec3(4.2, 2.2, 0.75); S.keySoft = 0.05;
  S.rimDir = dirAz(-60.0, 35.0); S.rimCol = vec3(0.22, 0.26, 0.42);
  S.skyCol = vec3(0.22, 0.27, 0.42); S.groundCol = vec3(0.22, 0.11, 0.04); S.ao = 0.4;
  S.fogCol = vec3(0.24, 0.20, 0.26); S.fogSun = vec3(0.62, 0.26, 0.05); S.fog = 0.011; S.fogY = 0.16; S.fogTop = 1.0;
}
vec3 sky(vec3 rd) {
  vec3 c = skyGrad(rd, vec3(0.012, 0.075, 0.19), vec3(0.95, 0.40, 0.12), vec3(0.5, 0.3, 0.12), 0.24);
  vec4 k = cirrus(rd, 1.9, 0.50, vec3(0.80, 0.30, 0.20), 3.0); c = mix(c, k.rgb, k.a * 0.5);
  k = cumulus(rd, S.keyDir, 2.3, 0.56, vec3(1.25, 0.60, 0.27), vec3(0.075, 0.095, 0.19), 8.1); c = mix(c, k.rgb, k.a * smoothstep(0.02, 0.16, rd.y));
  return c + sunDisc(rd, S.keyDir, 0.085, vec3(4.2, 2.6, 0.95), 0.20);
}
// 0 earth, 1 wheat, 2 gate stone, 3 gold inlay, 4 far hills, 5 trees, 6 path
float ring(vec3 q) {  // q relative to the ring centre
  float r = length(q.xy), a = atan(q.y, q.x), id; vec2 s = polar(q.xy, 18.0, id); float w = 0.33 + 0.03 * hash1(id + 40.0);
  float d = box(vec3(s.x - 1.98 - 0.04 * (hash1(id + 9.0) - 0.5), s.y, q.z), vec3(w, 0.335, 0.36 + 0.03 * hash1(id)), 0.05);
  float broken = step(2.5, id) * step(id, 3.5); return mix(d, max(d, 0.45 - length(s - vec2(1.6, -0.35)) + 0.1 * noise(q * 6.0)), broken);
}
vec4 map(vec3 p) {
  float g = ground(p.xz); vec4 r;
  if (p.z > -9.0) {
    r = vec4((p.y - g) * 0.8, 0, 0, 0); float pa = path(p.xz); if (pa < 0.02) r.yz = vec2(6);
    if (p.y - g < 1.6 && p.z < 5.6) { float h = 0.78 * smoothstep(-0.05, 0.35, pa) * smoothstep(1.6, 2.2, length((p.xz - GATE.xz) * vec2(0.72, 1.0))); if (h > 0.05) { vec2 b = blades(p - vec3(0, g, 0), h, 0.105, vec2(0.30, 0.05) + 0.25 * sin(p.xz * 0.9 + p.zx), 0.030, 2.0); r = U(r, O(b.x, 1.0)); } }
  } else r = vec4((p.y - hills(p.xz)) * 0.6, 4, 4, 0);
  if (p.z <= -9.0 || p.y > 3.0) r = U(r, vec4(max((p.y - hills(p.xz)) * 0.5, 0.0) + max(p.z + 9.0, 0.0) * 0.6 + 0.02, 4, 4, 0));
  vec3 q = p - GATE; float bd = box(q - vec3(0, -0.9, 0), vec3(2.9, 3.6, 1.6), 0.0);
  if (bd > 0.6) r = U(r, O(bd, 2.0));
  else {
    float d = ring(q); float id; vec2 s = polar(q.xy, 18.0, id);
    float in1 = max(abs(length(q.xy) - 1.98) - 0.055, abs(abs(q.z) - 0.375) - 0.02); r = U(r, O(max(in1, -abs(s.y) + -0.2), 3.0)); 
    d = max(d, -(max(abs(length(q.xy) - 1.98) - 0.075, 0.34 - abs(q.z))));
    vec2 k = polar(rot(0.0) * q.xy, 8.0, id); r = U(r, O(max(octa(vec3(k.x - 2.42, k.y * 1.4, q.z), 0.24), 0.0 - 1.0), 3.0));
    // plinth and flanking stones
    for (int i = 0; i < 4; i++) { float f = float(i); d = min(d, box(q - vec3(0.02 * f, -2.25 - 0.21 * f, 0.1 * f), vec3(1.0 + 0.36 * f, 0.105, 0.55 + 0.27 * f), 0.03)); }
    vec3 c = vec3(abs(q.x) - 1.62, q.y + 1.55, q.z); d = min(d, box(c, vec3(0.34, 0.85, 0.40), 0.05)); d = min(d, box(c - vec3(0, 0.92, 0), vec3(0.44, 0.10, 0.50), 0.03));
    r = U(r, O(d * 0.9, 2.0));
  }
  // cypresses on both sides, small and dark for scale
  for (int i = 0; i < 5; i++) { float f = float(i); vec3 o = vec3(i < 3 ? -4.1 - 1.7 * f : 4.6 + 1.6 * (f - 3.0), 0, -11.0 - 2.0 * hash1(f + 3.0)); float H = 2.6 + 1.5 * hash1(f + 1.0); r = U(r, O(foliage(p - o - vec3(0, H * 0.75, 0), vec3(0.46, H, 0.46), f), 5.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 2.0) return 0.05 * fbm(p * 5.0, 5) + 0.02 * smoothstep(0.55, 0.7, ridged(p * 2.0, 4)) ;
  if (id == 4.0) return 0.10 * fbm2(p.xz * 1.6, 4);
  if (id == 5.0) return 0.06 * leaves(p, 6.0);
  return 0.03 * fbm(p * 9.0, 4);
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 1.0) { float t = blades(p - vec3(0, ground(p.xz), 0), 0.78, 0.105, vec2(0.30, 0.05) + 0.25 * sin(p.xz * 0.9 + p.zx), 0.030, 2.0).y; Mat m = mat(mix(vec3(0.30, 0.17, 0.035), vec3(0.95, 0.60, 0.16), smoothstep(0.15, 0.9, t)) * (0.7 + 0.6 * noise(p * 3.0)), 0.6); m.sss = 1.0; m.bump = 0.0; m.ink = 0.4; return m; }
  if (id == 2.0) { Mat m = mStone(p, vec3(0.36, 0.27, 0.20), 1.6); return coat(m, p, n, vec3(0.30, 0.27, 0.08), 0.34); }
  if (id == 3.0) { Mat m = mGold(p); m.emi = vec3(0.9, 0.42, 0.08) * 0.7; return m; }
  if (id == 4.0) { float f = fbm2(p.xz * 0.35, 4), s = smoothstep(0.35, 0.65, sin(p.x * 0.9 + 3.0 * f + p.z * 0.5) * 0.5 + 0.5); Mat m = mat(mix(vec3(0.62, 0.38, 0.10), vec3(0.24, 0.27, 0.07), s * 0.7), 0.9); m.sss = 0.6; m.sheen = 0.6; return m; }
  if (id == 5.0) return mLeaf(p, vec3(0.03, 0.06, 0.025), vec3(0.12, 0.17, 0.05));
  if (id == 6.0) { Mat m = mat(vec3(0.62, 0.40, 0.21) * (0.6 + 0.7 * fbm(p * 6.0, 4)), 0.95); return m; }
  return mat(vec3(0.25, 0.15, 0.05), 0.9);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, ro + S.keyDir * 40.0, 5.0, vec3(0.12, 0.055, 0.012));
  col += vec3(0.09, 0.035, 0.006) * pow(sat(dot(rd, S.keyDir)), 22.0);
  // birds
  for (int i = 0; i < 6; i++) { float f = float(i); vec2 q = uv - vec2(-0.42 + 0.085 * f + 0.03 * sin(f * 5.0), 0.74 - 0.03 * f + 0.035 * sin(f * 3.0)); q = rot(0.25) * q / (0.024 + 0.007 * sin(f * 2.0)); float d = abs(q.y - 0.55 * sqrt(abs(q.x)) + 0.75 * abs(q.x) * abs(q.x)) - 0.10 * (1.0 - abs(q.x)); if (abs(q.x) < 1.0) col = mix(col, vec3(0.10, 0.05, 0.05), smoothstep(0.08, 0.0, d)); }
  embers(uv, 4.0, 4.0, 0.0045, vec2(1.0, 0.25), vec3(1.0, 0.62, 0.22), 2.0, col, z);
}
