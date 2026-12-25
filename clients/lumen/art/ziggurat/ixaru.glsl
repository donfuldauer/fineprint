// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Ixaru, the Rooted Sun: a titan of roots and temple stone with the morning in its chest.
//@ focus 0.5 0.36 0.40
//@ exposure 0.84
//@ gain 1.0 0.99 0.95
//@ contrast 0.45
#define STEPS 200
#define STEPK 0.8

const vec3 HEAD = vec3(0.0, 5.05, 0.42), CORE = vec3(0.0, 3.55, 0.62), PALM = vec3(2.02, 3.72, 1.55);
void scene() {
  S.ro = vec3(-0.35, 2.05, 9.0); S.ta = vec3(0.10, 3.80, 0.0); S.focal = 1.90; S.far = 80.0;
  S.keyDir = dirAz(-58.0, 42.0); S.keyCol = vec3(3.0, 2.15, 1.25); S.keySoft = 0.07; S.rimDir = dirAz(150.0, 38.0); S.rimCol = vec3(2.5, 1.55, 0.55);
  S.skyCol = vec3(0.13, 0.22, 0.24); S.groundCol = vec3(0.07, 0.08, 0.03); S.ao = 0.55; S.fogCol = vec3(0.10, 0.19, 0.17); S.fogSun = vec3(0.0); S.fog = 0.030; S.fogY = 0.55; S.fogTop = 1.2;
  S.lp[0] = CORE + vec3(0, 0, 0.35); S.lc[0] = vec3(4.5, 2.1, 0.42); S.lr[0] = 0.55; S.lp[1] = PALM + vec3(0, 0.62, 0.0); S.lc[1] = vec3(5.0, 2.8, 0.7); S.lr[1] = 0.55; S.lp[2] = HEAD + vec3(0, 0.6, -1.3); S.lc[2] = vec3(3.5, 2.0, 0.55); S.lr[2] = 0.9;
}
vec3 sky(vec3 rd) {
  vec3 c = skyGrad(rd, vec3(0.006, 0.060, 0.115), vec3(0.24, 0.26, 0.17), vec3(0.08, 0.12, 0.07), 0.20); vec3 d = normalize(HEAD + vec3(0, 0.25, -6.0) - S.ro);
  vec4 k = cumulus(rd, d, 2.2, 0.52, vec3(0.60, 0.42, 0.24), vec3(0.014, 0.065, 0.10), 1.4); c = mix(c, k.rgb, k.a * 0.9); float a = atan(rd.x - d.x, rd.y - d.y), r = length(rd - d); c += vec3(0.62, 0.36, 0.09) * exp(-r * 6.5) * (0.75 + 0.5 * noise2(vec2(a * 5.0, 3.0))); return c;
}
// 0 roots, 1 stone, 2 gold, 3 light, 4 leaves, 5 far temple
vec4 body(vec3 p) {
  vec3 m = vec3(abs(p.x), p.yz), w = warp(p, 0.9, 0.12), wm = vec3(abs(w.x), w.yz); float d;
  // trunk of braided roots
  d = gnarl(wm, vec3(0.35, 0.6, 0.0), vec3(0.95, 2.2, 0.15), vec3(0.62, 3.75, 0.05), 0.52, 0.60); d = smin(d, gnarl(w, vec3(-0.5, 1.0, 0.35), vec3(0.45, 2.0, 0.65), vec3(-0.35, 3.0, 0.45), 0.24, 0.20), 0.10); d = smin(d, gnarl(w, vec3(0.5, 1.0, 0.3), vec3(-0.5, 2.1, 0.7), vec3(0.4, 2.95, 0.5), 0.24, 0.20), 0.10);
  d = smin(d, gnarl(wm, vec3(0.3, 4.05, 0.05), vec3(0.9, 4.15, 0.05), vec3(1.35, 4.0, 0.0), 0.42, 0.42), 0.25); d = smin(d, gnarl(w, vec3(0, 3.9, 0.0), vec3(0, 4.4, 0.05), vec3(0, 4.9, 0.25), 0.44, 0.30), 0.2);
  // arms
  d = smin(d, gnarl(w, vec3(-1.45, 3.9, 0), vec3(-1.95, 3.0, 0.0), vec3(-1.95, 2.45, 0.2), 0.40, 0.34), 0.12); d = smin(d, gnarl(w, vec3(-1.95, 2.45, 0.2), vec3(-2.15, 1.7, 0.5), vec3(-1.95, 0.9, 0.7), 0.42, 0.30), 0.10);
  d = smin(d, gnarl(w, vec3(1.45, 3.9, 0), vec3(2.05, 3.2, 0.0), vec3(2.10, 2.55, 0.35), 0.40, 0.34), 0.12); d = smin(d, gnarl(w, vec3(2.10, 2.55, 0.35), vec3(2.30, 3.0, 1.1), PALM + vec3(0, -0.25, -0.1), 0.38, 0.24), 0.10);
  { vec3 q = p - PALM; float h = ellipsoid(q - vec3(0, -0.10, 0), vec3(0.36, 0.17, 0.33)); for (int i = 0; i < 4; i++) { float a = 0.35 + 0.52 * float(i); vec3 e = vec3(cos(a) * 0.95, 0, sin(a) * 0.6 - 0.05); h = smin(h, tube(q, e * 0.30 + vec3(0, -0.08, 0), e * 0.72 + vec3(0, 0.02, 0), e * 0.70 + vec3(0, 0.42, 0), 0.115, 0.055), 0.05); } h = smin(h, tube(q, vec3(-0.25, -0.08, 0.05), vec3(-0.60, 0.05, 0.1), vec3(-0.48, 0.38, 0.12), 0.12, 0.06), 0.05); d = smin(d, h * 0.8, 0.10); }
  // beard of roots
  for (int i = 0; i < 7; i++) { float f = float(i) - 3.0; vec3 a = HEAD + vec3(0.125 * f, -0.34 + 0.035 * f * f * 0.6, 0.26 - 0.03 * abs(f)); d = min(d, gnarl(w, a, a + vec3(0.05 * f, -0.4, 0.22), a + vec3(0.04 * f + 0.07 * sin(f * 9.0), -0.95 + 0.075 * f * f, 0.10), 0.085, 0.022)); }
  vec4 r = O(d, 0.0);
  // stone plates
  float s = gem(m - vec3(0.60, 3.72, 0.46), vec3(0.62, 0.48, 0.36), 3.0); s = max(s, 0.52 - length(p - CORE)); s = min(s, gem(m - vec3(0.42, 2.72, 0.60), vec3(0.34, 0.24, 0.22), 5.0)); s = min(s, gem(m - vec3(0.36, 2.22, 0.62), vec3(0.30, 0.22, 0.20), 8.0));
  s = min(s, gem(p - vec3(-1.98, 2.40, 0.22), vec3(0.50, 0.40, 0.48), 2.0)); s = min(s, gem(p - vec3(2.14, 2.50, 0.30), vec3(0.48, 0.40, 0.46), 6.0)); s = min(s, gem(p - vec3(-2.05, 1.55, 0.58), vec3(0.46, 0.50, 0.44), 9.0));
  vec3 sh = m - vec3(1.50, 3.98, 0.0); sh.xy = rot(0.20) * sh.xy; s = min(s, stepPyramid(sh, 0.94, 1.02, 4.0, 0.20)); s = min(s, box(sh - vec3(0, 1.10, 0), vec3(0.25, 0.12, 0.25), 0.02));
  vec3 h = (p - HEAD) / 0.52; float bd = length(h) - 2.0; if (bd < 0.5) { float f = face(h); f = max(f, -(abs(abs(h.x) - 0.52) - 0.02 + step(h.y, -0.15) * 9.0 + step(0.75, h.y) * 0.0) * 1.0 - 0.0 - step(-0.15, h.y) * 9.0); s = min(s, f * 0.52); } else s = min(s, bd * 0.52);
  r = U(r, O(s, 1.0)); s = 1e3;
  // gold: ring round the core, collar, brow, sun disc
  vec3 c = p - CORE; float id; vec2 k = polar(c.xy, 12.0, id); s = min(s, length(vec2(length(c.xy) - 0.50, c.z - 0.12)) - 0.050); s = min(s, octa(vec3(k.x - 0.66, k.y * 2.2, (c.z - 0.10) * 2.0), 0.15) * 0.6);
  vec3 q = p - HEAD - vec3(0, 0.22, -0.55); k = polar(q.xy, 16.0, id); float R = length(q.xy); s = min(s, max(abs(R - 1.18) - 0.075, abs(q.z) - 0.05)); s = min(s, max(abs(R - 0.98) - 0.022, abs(q.z) - 0.05)); float L = mod(id + 16.0, 2.0) < 0.5 ? 0.52 : 0.30; s = min(s, max(max(abs(k.y) - 0.085 * (1.0 - (k.x - 1.25) / L), k.x - 1.25 - L), max(1.2 - k.x, abs(q.z) - 0.035)) * 0.8); s = min(s, max(max(abs(k.y) - 0.014, abs(q.z) - 0.025), max(0.98 - k.x, k.x - 1.18)));
  s = min(s, limb(vec3(abs(h.x), h.yz), vec3(0.0, 0.62, 0.92), vec3(0.80, 0.46, 0.45), 0.09, 0.05) * 0.52); s = min(s, octa((h - vec3(0, 0.72, 0.96)) * vec3(1.6, 1.0, 2.0), 0.26) * 0.25); r = U(r, O(s, 2.0));
  s = min(ball(p - CORE, 0.33), eyes((h - vec3(0, 0.045, 0.02)) * vec3(1.0, 1.35, 1.0)) * 0.36); s = min(s, ball(p - PALM - vec3(0, 0.62, 0), 0.20)); r = U(r, O(s, 3.0));
  // branching crown
  vec3 an = p - HEAD - vec3(0, 0.36, -0.12); an = warp(an, 1.8, 0.05); r = U(r, O(antlers(an, 1.02) * 0.9, 0.0)); return r;
}
vec4 map(vec3 p) {
  vec4 r = vec4(1e3, 0, 0, 0); float bd = box(p - vec3(0, 3.9, 0.1), vec3(2.95, 3.5, 1.9), 0.0); if (bd > 0.6) r = O(bd, 0.0); else r = body(p);
  // leaves on the shoulders
  vec3 m = vec3(abs(p.x), p.yz); vec3 sh = m - vec3(1.50, 3.98, 0.0); sh.xy = rot(0.20) * sh.xy; if (length(sh) < 2.2) { float f = foliage(sh - vec3(0.42, 0.28, 0.46), vec3(0.36, 0.22, 0.32), 2.0 + step(0.0, p.x)); f = min(f, foliage(sh - vec3(-0.46, 0.42, -0.1), vec3(0.32, 0.22, 0.36), 5.0 + step(0.0, p.x))); f = min(f, foliage(sh - vec3(0.02, 1.30, 0.0), vec3(0.24, 0.17, 0.24), 8.0)); r = U(r, O(f, 4.0)); }
  // jungle at its feet
  if (p.y < 2.4) { float f = 1e3; for (int j = 0; j <= 1; j++) for (int i = 0; i <= 1; i++) { vec2 g = floor(p.xz / 0.9 - 0.5) + vec2(i, j); vec2 h = hash22(g + 0.5); vec3 o = vec3((g + 0.5) * 0.9 + 0.25 * (h - 0.5), 0.0).xzy; float hh = 0.22 + 0.62 * h.y - 0.42 * smoothstep(1.0, 4.5, p.z) + 0.10 * abs(p.x) - 0.75 * step(length(o.xz - vec2(0.0, 3.2)), 1.1); f = min(f, foliage(p - vec3(o.x, hh, o.z), vec3(0.60, 0.42, 0.60), h.x * 9.0)); } r = U(r, O(min(f, 0.9), 4.0)); r = U(r, O(p.y + 0.35, 4.0)); } else r.x = min(r.x, max(p.y - 1.9, 0.4));
  // temples for scale
  vec3 t = p - vec3(-3.4, -0.1, -6.5); t.xz = rot(0.5) * t.xz; r = U(r, O(stepPyramid(t, 1.5, 2.1, 7.0, 0.24), 5.0)); t = p - vec3(5.2, -0.1, -10.0); t.xz = rot(-0.4) * t.xz; r = U(r, O(stepPyramid(t, 2.0, 2.9, 8.0, 0.3), 5.0)); return r;
}
float detail(vec3 p, float id, vec3 n) {
  if (id == 0.0) return 0.05 * ridged(p * vec3(4.5, 2.0, 4.5), 4); if (id == 4.0) return 0.07 * leaves(p, 7.0);
  if (id == 1.0) { float g = smoothstep(0.05, 0.0, abs(fract(length(p.xy - CORE.xy) * 3.4) - 0.5) - 0.02) * step(length(p.xy - CORE.xy), 1.35) * step(0.4, p.z) * step(p.y, 4.3); return 0.045 * fbm(p * 5.0, 5) - 0.018 * g + 0.02 * smoothstep(0.6, 0.75, ridged(p * 1.7, 4)); }
  return 0.012 * fbm(p * 10.0, 4);
}
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mBark(p, vec3(0.24, 0.150, 0.085)); m = coat(m, p, n, vec3(0.13, 0.21, 0.045), 0.32); float v = smoothstep(0.86, 0.97, ridged(p * 1.5 + 3.0, 4)); m.emi = vec3(2.4, 1.25, 0.25) * v * smoothstep(2.0, 0.4, length(p - CORE)); return m; }
  if (id == 1.0) { Mat m = mStone(p, vec3(0.44, 0.39, 0.30), 1.8); return coat(m, p, n, vec3(0.15, 0.23, 0.06), 0.36); }
  if (id == 2.0) return mGold(p); if (id == 3.0) return mNeon(vec3(1.0, 0.62, 0.17), 2.7);
  if (id == 4.0) { Mat m = mLeaf(p, vec3(0.030, 0.085, 0.030), vec3(0.17, 0.29, 0.055)); return m; } return coat(mStone(p, vec3(0.32, 0.28, 0.21), 1.5), p, n, vec3(0.10, 0.17, 0.05), 0.45);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, CORE + vec3(0, 0, 0.3), 0.50, vec3(0.30, 0.145, 0.025)) + halo(ro, rd, t, PALM + vec3(0, 0.62, 0), 0.32, vec3(0.34, 0.17, 0.03)) + halo(ro, rd, t, HEAD + vec3(0, 0.2, -1.2), 1.0, vec3(0.14, 0.075, 0.018));
  col += vec3(0.42, 0.29, 0.10) * rays(uv, vec2(-0.80, 1.25), 0.85, 0.60, 5.0) * smoothstep(-0.9, 0.3, uv.y);
  for (int i = 0; i < 9; i++) { float f = float(i); vec2 q = uv - vec2(-0.62 + 0.055 * f + 0.05 * sin(f * 5.0), 0.02 + 0.03 * f + 0.05 * sin(f * 3.0)); q = rot(0.3) * q / (0.017 + 0.007 * sin(f * 2.0)); float d = abs(q.y - 0.55 * sqrt(abs(q.x)) + 0.75 * q.x * q.x) - 0.12 * (1.0 - abs(q.x)); if (abs(q.x) < 1.0) col = mix(col, i % 3 == 0 ? vec3(0.75, 0.11, 0.04) : vec3(0.80, 0.68, 0.42), smoothstep(0.10, 0.0, d)); }
  flakes(uv, 3.0, 2.4, 0.022, 1, vec3(0.62, 0.58, 0.14), vec3(0.22, 0.33, 0.06), 3.0, col, z); embers(uv, 6.0, 4.0, 0.0038, vec2(0.5, 1.0), vec3(1.6, 0.9, 0.22), 3.0, col, z);
}
