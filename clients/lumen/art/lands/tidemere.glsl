// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Tidemere: a shrine on a sea arch before a huge moon, light living in the surf.
//@ focus 0.5 0.36 0.40
//@ exposure 1.0
//@ gain 0.94 0.99 1.0
//@ lift 0.008 0.018 0.040
//@ inkCol 0.02 0.05 0.12
#define STEPS 200
#define STEPK 0.8
#define BOUNCES 2

const vec3 MOON = vec3(0.045, 0.245, -1.0);
float swell(vec2 q) { float d = length(q - vec2(0, -7)); return 0.13 * sin(q.y * 1.3 + 0.5 * sin(q.x * 0.5) + 0.3 * q.x) + 0.10 * sin(q.x * 0.7 - q.y * 0.9 + 1.0) + 0.05 * sin(d * 3.2) * exp(-0.25 * d); }
void scene() {
  S.ro = vec3(0.0, 1.25, 6.0); S.ta = vec3(0.0, 2.85, -7.0); S.focal = 2.0; S.far = 90.0;
  S.keyDir = normalize(MOON); S.keyCol = vec3(1.0, 1.55, 2.3); S.keySoft = 0.05; S.rimDir = dirAz(-75.0, 28.0); S.rimCol = vec3(0.34, 0.62, 0.95);
  S.skyCol = vec3(0.10, 0.20, 0.36); S.groundCol = vec3(0.02, 0.16, 0.20); S.ao = 0.5; S.fogCol = vec3(0.018, 0.060, 0.125); S.fogSun = vec3(0.07, 0.18, 0.28); S.fog = 0.018; S.fogY = 0.25; S.fogTop = 0.8;
  S.lp[0] = vec3(0.05, 5.42, -7.0); S.lc[0] = vec3(5.0, 2.6, 0.9); S.lr[0] = 0.7; S.lp[1] = vec3(0.0, 0.25, -5.2); S.lc[1] = vec3(0.1, 1.3, 1.5); S.lr[1] = 1.6;
}
vec3 sky(vec3 rd) {
  vec3 c = skyGrad(rd, vec3(0.004, 0.012, 0.045), vec3(0.035, 0.145, 0.27), vec3(0.01, 0.05, 0.08), 0.32) + stars(rd, 0.55) * smoothstep(0.1, 0.4, rd.y);
  vec3 d = normalize(MOON); vec4 m = moonDisc(rd, d, 0.235, vec3(0.98, 1.10, 1.14), 0.0); c = mix(c, m.rgb, m.a) + vec3(0.05, 0.13, 0.22) * exp(-3.6 * max(0.0, acos(dot(rd, d)) - 0.235));
  vec4 k = cumulus(rd, d, 2.4, 0.42, vec3(0.30, 0.52, 0.72), vec3(0.010, 0.030, 0.075), 2.2); return mix(c, k.rgb, k.a * smoothstep(0.42, 0.06, abs(rd.y - 0.10)) * 0.92);
}
float stack(vec3 p, vec3 o, float r, float h, float seed) {  // weathered pillar, wider at the top ledge
  p -= o; float bd = length(p.xz) - r * 1.9; if (bd > 0.8) return bd; vec3 q = warp(p + seed, 0.8, 0.28); float t = p.y / h; float R = r * (1.05 - 0.35 * sin(PI * sat(t * 0.95 + 0.05)) + 0.25 * smoothstep(0.75, 1.0, t));
  float a = atan(q.x - seed, q.z - seed); float d = length(p.xz + 0.25 * r * vec2(sin(t * 3.0 + seed), cos(t * 2.0 + seed))) - R * (1.0 + 0.10 * sin(a * 5.0 + seed + p.y) + 0.06 * sin(a * 11.0));
  d = smax(d, p.y - h, 0.18); d += 0.09 * abs(sin(q.y * 5.2 + 0.6 * q.x)) - 0.26 * (fbm(p * 1.5 + seed, 3) - 0.35); return d * 0.55;
}
// 0 sea, 1 rock, 2 shrine stone, 3 lamp, 4 gold
vec4 map(vec3 p) {
  vec4 r = O((p.y - swell(p.xz)) * 0.75, 0.0); vec3 q = p - vec3(0, 0, -7.0);
  float d = smin(stack(q, vec3(-1.35, -0.3, 0), 0.82, 4.3, 1.0), stack(q, vec3(1.45, -0.3, -0.2), 0.62, 4.1, 4.0), 0.5);
  if (q.y > 2.4) { float top = ellipsoid(q - vec3(0.0, 4.05, 0), vec3(2.35, 1.05, 1.35)); top = smax(top, q.y - 4.25 - 0.10 * noise(q * 2.0), 0.12); top += 0.10 * abs(sin(q.y * 5.0 + q.x)) - 0.35 * (fbm(q * 1.5, 3) - 0.35); d = smin(d, top * 0.6, 0.55); } else d = min(d, max(2.6 - q.y, 0.3) + max(0.0, abs(q.x) - 2.4));
  d = min(d, stack(p, vec3(-4.6, -0.5, -12.0), 0.8, 3.4, 7.0)); d = min(d, stack(p, vec3(4.9, -0.5, -10.5), 0.62, 2.5, 9.0)); d = min(d, stack(p, vec3(6.6, -0.5, -17.0), 1.1, 5.0, 12.0));
  for (int i = 0; i < 5; i++) { float f = float(i); vec3 o = vec3(-2.6 + 1.4 * f + 0.4 * sin(f * 7.0), 0.0, -4.4 - 1.2 * hash1(f + 3.0) + 0.9 * abs(f - 2.0)); d = min(d, rock(p - o, vec3(0.42, 0.40, 0.36) * (0.6 + 0.8 * hash1(f + 8.0)), f)); }
  r = U(r, O(d, 1.0));
  vec3 s = q - vec3(0.05, 4.22, 0.0); float bd = box(s - vec3(0, 0.95, 0), vec3(0.95, 1.15, 0.9), 0.0);
  if (bd > 0.4) return U(r, O(bd, 2.0));
  float id; vec2 k = polar(s.xz, 8.0, id); vec3 c = vec3(k.x - 0.56, s.y, k.y); float e = 1e3; for (int i = 0; i < 3; i++) { float f = float(i); e = min(e, cyl(s - vec3(0, 0.05 + 0.08 * f, 0), 0.86 - 0.10 * f, 0.045, 0.012)); }
  e = min(e, column(c - vec3(0, 0.2, 0), 0.050, 0.88)); e = min(e, cyl(s - vec3(0, 1.17, 0), 0.68, 0.05, 0.012)); vec3 h = s - vec3(0, 1.2, 0); e = min(e, max(ellipsoid(h, vec3(0.60, 0.62, 0.60)) + 0.012 * abs(sin(atan(h.x, h.z) * 8.0)), -h.y)); r = U(r, O(e * 0.9, 2.0));
  e = min(cone(h - vec3(0, 0.58, 0), 0.055, 0.62), ball(h - vec3(0, 0.62, 0), 0.085)); e = min(e, torus(h - vec3(0, 0.03, 0), 0.63, 0.022)); r = U(r, O(e, 4.0)); return U(r, O(octa(s - vec3(0, 0.75, 0), 0.24), 3.0));
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 0.0) { vec2 q = warp2(p.xz, 0.8, 0.4); return 0.055 * ridged2(q * vec2(0.8, 1.7), 5) + 0.012 * ridged2(q * vec2(4.0, 8.0), 3); }
  if (id == 1.0) return 0.09 * fbm(p * vec3(2.6, 7.0, 2.6), 5) + 0.04 * ridged(p * 3.0, 4);
  return 0.015 * fbm(p * 12.0, 4);
}
float surf(vec3 p) { vec3 q = p; q.y = 0.12; float d = 9.0; d = min(d, length((q.xz - vec2(-1.35, -7.0)) * vec2(1.0, 0.9)) - 0.9); d = min(d, length(q.xz - vec2(1.45, -7.2)) - 0.75); for (int i = 0; i < 5; i++) { float f = float(i); vec2 o = vec2(-2.6 + 1.4 * f + 0.4 * sin(f * 7.0), -4.4 - 1.2 * hash1(f + 3.0) + 0.9 * abs(f - 2.0)); d = min(d, length(q.xz - o) - 0.42 * (0.6 + 0.8 * hash1(f + 8.0))); } return d; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) {
    Mat m = mWater(vec3(0.006, 0.05, 0.075)); float d = surf(p), w = fbm2(warp2(p.xz * 2.2, 1.0, 0.5), 5), rg = ridged2(warp2(p.xz * vec2(1.0, 1.8), 0.9, 0.5), 5);
    float foam = smoothstep(0.55, 0.0, d + 0.9 * (w - 0.5)) + 0.65 * smoothstep(0.62, 0.86, rg) * smoothstep(0.02, 0.2, swell(p.xz)); float cur = smoothstep(0.70, 0.92, rg) * smoothstep(3.4, 0.3, d);
    m.emi = vec3(0.03, 0.75, 0.85) * (foam * 0.95 + cur * 1.1) + vec3(0.0, 0.10, 0.13) * exp(-0.8 * max(d, 0.0)); m.mirror = 1.0 - 0.6 * sat(foam); m.col += vec3(0.25, 0.4, 0.42) * sat(foam); return m; }
  if (id == 1.0) { Mat m = mStone(p, vec3(0.15, 0.17, 0.22), 1.4); m = coat(m, p, n, vec3(0.05, 0.13, 0.11), 0.42); float wet = smoothstep(0.75, 0.05, p.y); m.col *= 1.0 - 0.5 * wet; m.rough = mix(m.rough, 0.25, wet); m.emi = vec3(0.0, 0.5, 0.55) * smoothstep(0.42, 0.05, p.y) * smoothstep(0.4, 0.7, noise(p * 5.0)); return m; }
  if (id == 2.0) { Mat m = mStone(p, vec3(0.42, 0.46, 0.52), 4.0); m.sss = 0.2; return m; }
  if (id == 4.0) return mGold(p);
  return mNeon(vec3(1.0, 0.58, 0.22), 4.0);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, S.lp[0] - vec3(0, 0.4, 0), 0.75, vec3(0.75, 0.38, 0.12));
  for (int i = 0; i < 2; i++) { float f = float(i); vec3 o = vec3(i == 0 ? -0.55 : 1.0, 0.0, -5.95); vec3 h = ro + rd * ((o.z - ro.z) / rd.z); if (t > (o.z - ro.z) / rd.z - 0.6 && h.y > 0.0 && h.y < 3.6) { float w = 0.045 + 0.05 * (3.6 - h.y) / 3.6; float s = smoothstep(w, 0.0, abs(h.x - o.x - 0.02 * sin(h.y * 3.0))); col += vec3(0.30, 0.62, 0.78) * s * (0.45 + 0.8 * noise(vec3(h.x * 60.0, h.y * 2.0, f))) * smoothstep(3.6, 3.3, h.y); } }
  col += vec3(0.05, 0.16, 0.22) * exp(-sq((rd.y + 0.035) * 26.0)) * (0.4 + 0.9 * fbm(rd * 7.0, 4)) * smoothstep(8.0, 16.0, t);
  for (int i = 0; i < 5; i++) { float f = float(i); vec2 q = uv - vec2(0.24 + 0.07 * f + 0.02 * sin(f * 5.0), 0.60 + 0.028 * f - 0.03 * sin(f * 3.0)); q = rot(-0.2) * q / (0.020 + 0.006 * sin(f * 2.0)); float d = abs(q.y - 0.55 * sqrt(abs(q.x)) + 0.75 * q.x * q.x) - 0.10 * (1.0 - abs(q.x)); if (abs(q.x) < 1.0) col = mix(col, vec3(0.01, 0.02, 0.05), smoothstep(0.08, 0.0, d)); }
  embers(uv - vec2(0, 0.3 * uv.y), 7.0, 4.0, 0.0035, vec2(0.3, 1.0), vec3(0.15, 0.8, 0.9) * smoothstep(0.3, -0.6, uv.y), 2.0, col, z);
}
