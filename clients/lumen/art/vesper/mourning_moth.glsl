// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Mourning Moth: a moth as wide as a coffin lid settles over the last lit candle.
//@ focus 0.5 0.36 0.42
//@ exposure 1.0
//@ contrast 0.5
//@ inkCol 0.07 0.03 0.11
#define STEPS 200
#define STEPK 0.7

const vec3 C0 = vec3(0.0, 1.72, 0.0), FL = vec3(0.0, 0.66, 0.62);
void scene() {
  S.ro = vec3(0.0, 0.95, 5.4); S.ta = vec3(0.0, 1.40, 0.0); S.focal = 2.30; S.far = 50.0;
  S.keyDir = normalize(vec3(-0.35, 0.75, 0.65)); S.keyCol = vec3(1.05, 0.95, 1.55); S.keySoft = 0.10; S.rimDir = normalize(vec3(0.30, 0.55, -0.85)); S.rimCol = vec3(1.1, 0.9, 2.2);
  S.skyCol = vec3(0.085, 0.065, 0.15); S.groundCol = vec3(0.10, 0.045, 0.030); S.ao = 0.16; S.fogCol = vec3(0.040, 0.026, 0.075); S.fog = 0.055; S.lp[0] = FL; S.lc[0] = vec3(5.5, 2.5, 0.7); S.lr[0] = 0.50;
}
vec3 sky(vec3 rd) {
  vec3 c = skyGrad(rd, vec3(0.014, 0.010, 0.045), vec3(0.115, 0.065, 0.17), vec3(0.03, 0.02, 0.05), 0.40) + stars(rd, 0.5) * smoothstep(0.1, 0.4, rd.y); vec3 d = normalize(vec3(0.0, 0.215, -1.0)); vec4 m = moonDisc(rd, d, 0.215, vec3(0.62, 0.58, 0.85), 0.0); c = mix(c, m.rgb * 0.85, m.a); float a = acos(clamp(dot(rd, d), -1.0, 1.0)); c += vec3(0.14, 0.09, 0.26) * exp(-max(a - 0.21, 0.0) * 9.0); vec4 k = cirrus(rd, 1.7, 0.55, vec3(0.055, 0.035, 0.10), 4.0); return mix(c, k.rgb, k.a * 0.6);
}
vec3 WG(vec3 p) { vec3 q = p - C0; q.x = abs(q.x); q.z += 0.42 * q.x * (1.0 - 0.18 * q.x) * -1.0 + 0.04; return q; }
// signed outline in the wing plane: x fore wing, y hind wing
vec2 wing2(vec2 u) {
  vec2 a = u - vec2(0.72, 0.36); a = rot(0.42) * a; float t = a.x / 0.80; float f = max(length(a / vec2(0.80, 0.36 + 0.13 * t)) - 1.0, -9.0) * 0.34; f += 0.022 * sin(a.x * 22.0) * smoothstep(0.0, -0.3, a.y); float tip = length((u - vec2(1.36, 0.74)) / vec2(0.22, 0.13)) - 1.0; f = smin(f, tip * 0.13, 0.12);
  vec2 b = u - vec2(0.44, -0.30); b = rot(-0.55) * b; float h = (length(b / vec2(0.46, 0.44)) - 1.0) * 0.44; h += 0.030 * sin(atan(b.y, b.x) * 13.0) * smoothstep(0.1, -0.3, b.y + b.x * -0.3); float s = sat((-0.45 - u.y) / 0.72); vec2 c = u - vec2(0.60 + 0.20 * s + 0.10 * sin(s * 4.0), -0.45 - 0.72 * s); h = smin(h, max(abs(u.x - 0.60 - 0.20 * s - 0.10 * sin(s * 4.0)) - 0.055 * (1.0 - 0.45 * s) - 0.05 * smoothstep(0.65, 0.85, s) * smoothstep(1.02, 0.85, s), max(-u.y - 1.17, u.y + 0.40)), 0.10); return vec2(f, h);
}
// 0 ground, 1 fore wing, 2 hind wing, 3 fur, 4 antenna, 5 eye, 6 wax, 7 flame, 8 stone, 9 lily, 10 leaf, 11 iron
vec4 map(vec3 p) {
  vec4 r = O((p.y - 0.08 * fbm2(p.xz * 1.6, 4) + 0.02) * 0.8, 0.0); vec3 m = vec3(abs(p.x), p.yz);
  float bd = box(p - C0 - vec3(0, 0, 0.25), vec3(1.75, 1.35, 0.75), 0.0); if (bd > 0.2) r = U(r, O(bd, 1.0)); else {
    vec3 q = WG(p); vec2 w = wing2(q.xy); float z1 = abs(q.z - 0.02 - 0.012 * sin(q.x * 14.0 + q.y * 5.0)) - 0.008, z2 = abs(q.z + 0.05 - 0.012 * sin(q.x * 9.0 - q.y * 11.0)) - 0.008; r = U(r, O(max(w.x, z1) * 0.7, 1.0)); r = U(r, O(max(w.y, z2) * 0.7, 2.0));
    vec3 b = p - C0; float d = ellipsoid(b - vec3(0, 0.10, 0.10), vec3(0.155, 0.20, 0.15)); d = smin(d, ellipsoid(b - vec3(0, 0.33, 0.15), vec3(0.095, 0.090, 0.09)), 0.04); float y = b.y + 0.36; float ab = ellipsoid(b - vec3(0, -0.34, 0.06), vec3(0.125 + 0.010 * sin(y * 44.0), 0.36, 0.115)); d = smin(d, ab, 0.06); d -= 0.028 * (strands(b, vec3(b.x * 2.0, -1.0, 0.3), 30.0) - 0.35); r = U(r, O(d * 0.85, 3.0));
    vec3 e = vec3(abs(b.x), b.yz); r = U(r, O(ball(e - vec3(0.062, 0.345, 0.215), 0.034), 5.0)); { vec2 t = bezier(e, vec3(0.03, 0.40, 0.18), vec3(0.16, 0.72, 0.26), vec3(0.44, 0.78, 0.20)); float cb = 0.075 * sin(PI * pow(t.y, 0.7)); d = min(t.x - 0.009, max(t.x - cb, abs(fract(t.y * 26.0) - 0.5) * 0.02 - 0.0035)); r = U(r, O(max(d * 0.6, t.x - cb - 0.01), 4.0)); }
  }
  // tomb lid, candle, lilies
  r = U(r, O(box(p - vec3(0, 0.10, 0.3), vec3(0.95, 0.12, 0.62), 0.03), 8.0)); r = U(r, O(box(p - vec3(0, 0.25, 0.3), vec3(0.82, 0.05, 0.52), 0.02), 8.0)); { vec3 q = p - vec3(FL.x, 0.30, FL.z); float d = cyl(q - vec3(0, 0.12, 0), 0.055, 0.13, 0.008); d = smin(d, ellipsoid(q, vec3(0.13, 0.03, 0.13)), 0.04); for (int i = 0; i < 5; i++) { float g = float(i) * 1.4; vec2 e = 0.053 * vec2(cos(g), sin(g)); d = smin(d, limb(q, vec3(e.x, 0.245, e.y), vec3(e.x * 1.15, 0.22 - 0.14 * hash1(g * 5.0), e.y * 1.15), 0.010, 0.016), 0.01); } r = U(r, O(d, 6.0)); vec3 f = q - vec3(0, 0.325, 0); r = U(r, O((length(vec3(f.x, f.y * 0.42, f.z)) - 0.027 * sqrt(sat(1.0 - f.y / 0.10 * 0.7))) * 0.8, 7.0)); }
  for (int i = 0; i < 6; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 o = vec3(s * (0.30 + 0.17 * k * 0.5), 0.35, 0.42 + 0.12 * sin(k * 5.0)); vec3 q = p - o - vec3(s * 0.05, 0.13 + 0.05 * sin(k * 3.0), 0.0); if (length(q) < 0.42) { q = toLocal(q, vec3(0), normalize(vec3(sin(k * 4.0), 0.1, 0.6)), normalize(vec3(s * 0.5, 0.8, 0.55))); float id; vec2 e = polar(q.xz, 6.0, id); r = U(r, O(frond(vec3(e.x, q.y, e.y), vec3(0.01, -0.09, 0), vec3(0.045, 0.06, 0), vec3(0.17, 0.045, 0), 0.050, 0.0).x, 9.0)); r = U(r, O(limb(q, vec3(0, -0.2, 0), vec3(0, -0.07, 0), 0.012, 0.018), 10.0)); r = U(r, O(limb(vec3(e.x, q.y, e.y), vec3(0.01, -0.05, 0), vec3(0.025, 0.05, 0), 0.004, 0.007), 7.0)); } else r.x = min(r.x, length(q) - 0.3); }
  for (int i = 0; i < 6; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 q = p - vec3(s * (1.35 + 0.32 * k), 0.0, -0.8 - 1.0 * k); q.xy = rot(s * 0.10 * sin(k * 5.0 + 1.0)) * q.xy; float d = i % 2 == 1 ? min(box(q - vec3(0, 0.55, 0), vec3(0.075, 0.70, 0.06), 0.015), box(q - vec3(0, 0.88, 0), vec3(0.30, 0.075, 0.06), 0.015)) : extrude(roundArch2(q.xy, 0.30, 0.62 + 0.05 * k), q.z, 0.065); r = U(r, O(d * 0.9, 8.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.05 * fbm(p * 8.0, 5); if (id == 8.0) return 0.03 * fbm(p * 7.0, 5); if (id == 3.0) return 0.008 * strands(p, vec3(p.x * 2.0, -1.0, 0.3), 70.0); if (id == 1.0 || id == 2.0) return 0.003 * fbm(p * 50.0, 3); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return mat(mix(vec3(0.040, 0.035, 0.055), vec3(0.045, 0.055, 0.045), fbm(p * 4.0, 4)), 0.95); if (id == 8.0) return coat(mStone(p, vec3(0.20, 0.185, 0.24), 2.5), p, n, vec3(0.05, 0.075, 0.05), 0.25);
  if (id == 1.0 || id == 2.0) {
    vec2 u = WG(p).xy, w = wing2(u); float e = id == 1.0 ? w.x : w.y; vec2 o = id == 1.0 ? vec2(0.05, 0.12) : vec2(0.05, -0.02); float a = atan(u.y - o.y, u.x - o.x), R = length(u - o); vec2 v2 = warp2(u, 4.0, 0.035);
    vec3 c = mix(vec3(0.16, 0.10, 0.19), vec3(0.46, 0.38, 0.50), smoothstep(-0.02, -0.26, e) * (0.65 + 0.45 * fbm2(u * 9.0, 4))); c = mix(c, vec3(0.035, 0.018, 0.055), smoothstep(-0.075, -0.045, e)); c = mix(c, vec3(0.72, 0.62, 0.70), smoothstep(0.014, 0.004, abs(e + 0.060))); c = mix(c, vec3(0.62, 0.55, 0.66), smoothstep(0.030, 0.015, length(vec2(rep(a * R, 0.085), e + 0.026)))); 
    float ve = smoothstep(0.012, 0.003, abs(rep(a, 0.155)) * R) * smoothstep(0.1, 0.3, R); c = mix(c, vec3(0.05, 0.02, 0.07), ve * 0.8); float band = smoothstep(0.035, 0.010, abs(R - (id == 1.0 ? 0.92 : 0.50) - 0.035 * sin(a * 18.0))); c = mix(c, vec3(0.07, 0.03, 0.10), band * 0.85); vec3 em = vec3(0);
    vec2 s = id == 1.0 ? u - vec2(0.80, 0.40) : u - vec2(0.50, -0.26); float l = length(s * (id == 1.0 ? vec2(1.0, 1.15) : vec2(1.1, 1.0))) / (id == 1.0 ? 0.145 : 0.125); // hollow eyes
    c = mix(c, vec3(0.75, 0.66, 0.62), smoothstep(1.22, 1.12, l)); c = mix(c, vec3(0.018, 0.008, 0.03), smoothstep(1.02, 0.94, l)); em += vec3(0.95, 0.42, 1.8) * smoothstep(0.12, 0.05, abs(l - 0.60)) * 0.9 + vec3(1.8, 0.95, 0.45) * smoothstep(0.24, 0.10, length(s / 0.135 - vec2(-0.1, 0.12)));
    Mat m = mat(c, 0.8); m.sss = 0.9; m.sheen = 0.7; m.emi = em; m.ink = 0.8; return m; }
  if (id == 3.0) { vec3 b = p - C0; vec3 c = mix(vec3(0.62, 0.55, 0.62), vec3(0.11, 0.055, 0.13), smoothstep(0.35, 0.75, 0.5 + 0.5 * sin((b.y + 0.36) * 44.0)) * step(b.y, -0.08)); vec2 s = vec2(abs(b.x), b.y - 0.13); float sk = min(length(s * vec2(1.0, 0.95)) - 0.075, max(abs(b.x) - 0.040, abs(s.y + 0.075) - 0.035)); c = mix(c, vec3(0.95, 0.90, 0.82), smoothstep(0.012, 0.0, sk) * step(0.1, b.z)); c = mix(c, vec3(0.03, 0.01, 0.04), smoothstep(0.004, -0.004, min(length(s - vec2(0.032, 0.0)) - 0.021, max(abs(b.x) - 0.008, abs(s.y + 0.040) - 0.012))) * step(0.1, b.z)); c = mix(c, vec3(0.03, 0.01, 0.04), smoothstep(0.003, 0.0, abs(rep(b.x, 0.016)) - 0.0015) * step(abs(s.y + 0.090), 0.016) * step(abs(b.x), 0.04) * step(0.1, b.z)); Mat m = mFur(p, c * 0.85, c * 1.15); return m; }
  if (id == 4.0) return mat(vec3(0.55, 0.42, 0.42), 0.7); if (id == 5.0) return mNeon(vec3(0.75, 0.35, 1.0), 2.6); if (id == 6.0) { Mat m = mat(vec3(0.90, 0.78, 0.62), 0.45); m.sss = 1.0; m.emi = vec3(1.3, 0.55, 0.13) * smoothstep(0.30, 0.56, p.y) * 0.8; return m; } if (id == 7.0) return mNeon(vec3(1.0, 0.66, 0.24), 4.2); if (id == 9.0) { Mat m = mat(vec3(0.92, 0.86, 0.88), 0.5); m.sss = 1.0; return m; } return mLeaf(p, vec3(0.03, 0.08, 0.05), vec3(0.07, 0.15, 0.07));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t + 0.1, FL + vec3(0, 0.02, 0), 0.30, vec3(0.42, 0.18, 0.045)); for (int i = 0; i < 3; i++) { float f = float(i), Z = 0.9 - 1.9 * f, s = (Z - ro.z) / rd.z; vec3 h = ro + rd * s; if (t > s) { float m = fbm(vec3(h.x * 0.8 + f * 7.0, h.y * 2.2, f), 5); col = mix(col, vec3(0.085, 0.060, 0.145), 0.55 * smoothstep(0.36, 0.7, m) * smoothstep(0.65, 0.0, h.y)); } }
  // wing dust drifting down toward the flame
  for (int i = 0; i < 46; i++) { float f = float(i), a = hash1(f + 3.0), b = hash1(f + 71.0); vec2 q = uv - vec2((a - 0.5) * (0.30 + 0.75 * b), -0.22 + 0.66 * b); float s = 0.0022 + 0.0028 * hash1(f + 131.0); float l = length(q); col += vec3(1.1, 0.75, 1.5) * (0.35 + 0.65 * hash1(f + 17.0)) * (smoothstep(s, s * 0.4, l) + 0.05 * s * s / (l * l + s * s * 0.5) * 4.0); }
}
