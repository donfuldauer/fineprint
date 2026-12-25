// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Bramblehide Cub: a thorn-backed cub creeps out of the ferns, more curious than fierce.
//@ focus 0.5 0.40 0.36
//@ exposure 0.95
//@ contrast 0.5
#define STEPS 200
#define STEPK 0.75

const vec3 HD = vec3(0.0, 0.93, 0.95);
void scene() {
  S.ro = vec3(-0.65, 0.62, 5.0); S.ta = vec3(0.02, 0.80, 0.4); S.focal = 2.95; S.far = 40.0;
  S.keyDir = normalize(vec3(-0.62, 0.95, 0.30)); S.keyCol = vec3(3.3, 2.7, 1.4); S.keySoft = 0.10; S.rimDir = normalize(vec3(0.75, 0.45, -0.75)); S.rimCol = vec3(1.7, 2.7, 0.9);
  S.skyCol = vec3(0.09, 0.17, 0.13); S.groundCol = vec3(0.06, 0.07, 0.025); S.ao = 0.25; S.fogCol = vec3(0.010, 0.048, 0.036); S.fog = 0.075;
}
vec3 sky(vec3 rd) { float b = 0.0; for (int i = 0; i < 2; i++) { vec3 v = voronoi2(rd.xy * (5.0 + 4.0 * float(i)) + 3.0).xyz; b += smoothstep(0.30, 0.24, v.x) * step(0.62, v.z) * (0.5 + 0.5 * v.z); } return mix(vec3(0.003, 0.022, 0.018), vec3(0.075, 0.150, 0.050), sat(0.5 + rd.y * 1.6 - rd.x * 0.9)) + vec3(0.20, 0.27, 0.07) * b * 0.45; }
// head space, unit = head radius
float headD(vec3 h) {
  vec3 a = vec3(abs(h.x), h.yz); float d = ellipsoid(h, vec3(1.08, 0.94, 0.95)); d = smin(d, ellipsoid(a - vec3(0.62, -0.30, 0.25), vec3(0.52, 0.46, 0.50)), 0.3); d = smin(d, ellipsoid(h - vec3(0, -0.36, 0.86), vec3(0.42, 0.33, 0.52)), 0.28); d = smin(d, ball(a - vec3(0.17, -0.42, 1.16), 0.21), 0.10); d = smin(d, ellipsoid(h - vec3(0, -0.70, 0.86), vec3(0.27, 0.16, 0.36)), 0.10);
  d = smax(d, -ball(a - vec3(0.40, 0.10, 1.00), 0.25), 0.10); d = smin(d, limb(a, vec3(0.20, 0.38, 0.92), vec3(0.72, 0.50, 0.66), 0.10, 0.09), 0.16);
  vec3 e = a - vec3(0.80, 0.80, -0.05); float er = ellipsoid(e, vec3(0.40, 0.42, 0.20)); er = smax(er, -ellipsoid(e - vec3(-0.02, -0.02, 0.20), vec3(0.27, 0.29, 0.16)), 0.06); return smin(d, er, 0.12);
}
float paw(vec3 p, vec3 o) { vec3 q = p - o; float d = ellipsoid(q, vec3(0.17, 0.12, 0.20)); for (int i = 0; i < 4; i++) { float x = (float(i) - 1.5); d = smin(d, ball(q - vec3(x * 0.080, -0.02, 0.17 - 0.02 * x * x), 0.062), 0.03); } return d; }
vec3 HS(vec3 p) { vec3 h = p - HD; h.xy = rot(-0.16) * h.xy; h.xz = rot(-0.14) * h.xz; h.yz = rot(-0.05) * h.yz; return h / 0.40; }
// 0 ground, 1 fur, 2 thorns, 3 eyes, 4 nose, 5 leaves, 6 claws, 7 blossoms, 8 fern
vec4 map(vec3 p) {
  float g = p.y - 0.10 * fbm2(p.xz * 1.2, 3) + 0.05; vec4 r = O(g * 0.8, 0.0); { vec3 q = p; q.y = g; float hh = 0.17 + 0.14 * noise(p.xzz * 1.7) + 0.16 * smoothstep(0.7, 1.7, abs(p.x)) + 0.10 * smoothstep(1.6, 2.6, p.z); if (p.z > -3.0) r = U(r, O(blades(q, hh, 0.085, vec2(0.25, 0.1), 0.0, 2.0).x, 10.0)); }
  float bd = box(p - vec3(0, 0.85, 0.1), vec3(1.15, 1.05, 1.45), 0.0); if (bd > 0.25) r = U(r, O(bd, 1.0)); else {
    float d = ellipsoid(p - vec3(0.10, 0.82, -0.35), vec3(0.52, 0.50, 0.85)); d = smin(d, ellipsoid(p - vec3(0.0, 0.72, 0.35), vec3(0.45, 0.44, 0.45)), 0.2); d = smin(d, ellipsoid(p - vec3(0.24, 0.72, -0.85), vec3(0.50, 0.50, 0.45)), 0.2);
    d = smin(d, limb(p, vec3(-0.30, 0.62, 0.45), vec3(-0.36, 0.16, 0.92), 0.21, 0.14), 0.12); d = smin(d, limb(p, vec3(0.32, 0.60, 0.40), vec3(0.42, 0.14, 0.62), 0.21, 0.14), 0.12); d = min(d, limb(p, vec3(0.62, 0.50, -0.8), vec3(0.74, 0.10, -0.55), 0.26, 0.15)); d = smin(d, paw(p, vec3(-0.37, 0.10, 1.02)), 0.05); d = smin(d, paw(p, vec3(0.43, 0.09, 0.74)), 0.05);
    vec3 h = HS(p), a = vec3(abs(h.x), h.yz); d = smin(d, headD(h) * 0.40, 0.10); d += 0.045 * (strands(p, normalize(vec3(p.x * 0.8, -0.6, -0.5)), 17.0) - 0.5) * smoothstep(0.10, 0.32, length(h - vec3(0, -0.3, 1.2)) * 0.4); r = U(r, O(d * 0.85, 1.0));
    r = U(r, O(ball(a - vec3(0.40, 0.10, 0.80), 0.235) * 0.40, 3.0)); vec3 n = h - vec3(0, -0.20, 1.34); r = U(r, O(smin(ellipsoid(n, vec3(0.18, 0.11, 0.12)), ball(n - vec3(0, -0.08, 0.0), 0.07), 0.08) * 0.40, 4.0));
    // thorns sweep back from brow to rump, with a few leaves and blossoms
    d = 1e3; float lf = 1e3, bl = 1e3; for (int i = 0; i < 17; i++) { float k = float(i), row = floor(k / 5.0), c = mod(k, 5.0) - 2.0 + 0.35 * sin(k * 3.0); if (i > 14) { row = -0.6; c = (k - 15.5) * 1.1; } vec3 o = vec3(0.04 * row + 0.235 * c, 1.32 - 0.075 * c * c + 0.02 * row, 0.42 - 0.44 * row); if (i > 14) o = vec3(0.17 * (k - 15.5) + 0.02, 1.27, 0.98); vec3 dr = normalize(vec3(0.42 * c, 1.0, -0.35)); float L = (0.40 + 0.18 * hash1(k + 3.0)) * (i > 14 ? 0.42 : 1.0);
      d = min(d, horn(p, o - dr * 0.10, o + dr * L * 0.7, o + dr * L * 0.9 + vec3(0.02, 0.10, -0.42) * L, 0.066 * (i > 14 ? 0.6 : 1.0), 5.0)); if (i % 3 == 1) { vec3 e = o + dr * L * 0.35; lf = min(lf, frond(p, e, e + vec3(0.05 * c + 0.03, 0.11, 0.06), e + vec3(0.09 * c + 0.07, 0.10, 0.16), 0.060, 0.0).x); } if (i % 6 == 2) { vec3 e = p - o - dr * L * 0.42 - vec3(0, 0, 0.09); float id; vec2 q = polar(e.xy, 5.0, id); bl = min(bl, ellipsoid(vec3(q.x - 0.062, q.y, e.z - 0.25 * q.x), vec3(0.058, 0.040, 0.016))); } }
    r = SU(r, O(d, 2.0), 0.03); r = U(r, O(lf, 5.0)); r = U(r, O(bl * 0.8, 7.0));
  }
  // ferns framing the picture
  for (int i = 0; i < 3; i++) { vec3 o = i == 0 ? vec3(-1.42, -0.05, 1.5) : i == 1 ? vec3(1.45, -0.05, 1.2) : vec3(1.1, -0.05, -1.7); vec3 e = p - o; if (length(e - vec3(0, 0.5, 0)) < 1.35) { float id; vec2 k = polar(rot(0.3 * float(i)) * e.xz, 9.0, id); float L = 0.95 + 0.35 * hash1(id + 5.0 * float(i)); r = U(r, vec4(frond(vec3(k.x, e.y, k.y), vec3(0.03, 0, 0), vec3(0.36 * L, 0.98 * L, 0), vec3(1.0 * L, 0.55 * L, 0), 0.19, 24.0).x, 8, 8, 0)); } else r.x = min(r.x, length(e - vec3(0, 0.5, 0)) - 1.1); }
  { float x = rep(p.x + 0.8, 2.2), n = round((p.x + 0.8) / 2.2), zz = p.z + 5.0 + 2.0 * hash1(n + 4.0); r = U(r, O((length(vec2(x + 0.12 * sin(p.y + n), zz)) - 0.32) * 0.8, 9.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 1.0) return 0.022 * strands(p, normalize(vec3(p.x * 0.8, -0.6, -0.5)), 46.0); if (id == 0.0) return 0.05 * fbm(p * 8.0, 4) + 0.03 * leaves(p, 9.0); if (id == 9.0) return 0.05 * ridged(p * vec3(5, 1.5, 5), 4); return 0.006 * fbm(p * 20.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 10.0) { Mat m = mat(mix(vec3(0.015, 0.055, 0.018), vec3(0.13, 0.22, 0.045), sat(p.y * 3.2)), 0.7); m.sss = 0.9; m.bump = 0.0; m.ink = 0.3; return m; } if (id == 0.0) { Mat m = mat(mix(vec3(0.02, 0.045, 0.015), vec3(0.06, 0.10, 0.03), fbm(p * 6.0, 4)), 0.95); m.sheen = 0.5; return m; }
  if (id == 1.0) { vec3 h = HS(p); float pale = smoothstep(0.75, 0.35, length((h - vec3(0, -0.52, 1.05)) * vec3(1, 1.1, 0.8))) + smoothstep(0.3, 0.0, p.y - 0.12) * 0.0; pale = max(pale, 0.8 * smoothstep(0.17, 0.09, length(vec2(abs(h.x) - 0.36, h.y - 0.52)))); float st = smoothstep(0.45, 0.62, noise(vec3(p.x * 3.0, p.y * 3.0, p.z * 9.0) + 4.0)); vec3 c = mix(vec3(0.25, 0.105, 0.035), vec3(0.50, 0.26, 0.085), fbm(p * 5.0, 4)); c = mix(c, vec3(0.075, 0.045, 0.02), st * 0.7 * smoothstep(0.7, -0.1, h.z)); c = mix(c, vec3(0.78, 0.62, 0.38), sat(pale)); Mat m = mFur(p, c * 0.8, c * 1.2); return m; }
  if (id == 2.0) { Mat m = mat(mix(vec3(0.16, 0.16, 0.05), vec3(0.52, 0.42, 0.20), smoothstep(1.3, 1.85, p.y)), 0.45); m.sss = 0.4; return m; }
  if (id == 3.0) { vec3 h = HS(p); vec2 e = vec2(abs(h.x) - 0.375, h.y - 0.10); float l = length(e); Mat m = mat(vec3(0.02), 0.10); m.ink = 0.3; m.bump = 0.0; m.emi = mix(vec3(1.7, 1.25, 0.16), vec3(0.20, 0.42, 0.05), smoothstep(0.05, 0.19, l)) * smoothstep(0.205, 0.175, l) * smoothstep(0.100, 0.120, length(e * vec2(1.10, 0.90))) * (e.y < 0.0 ? 1.15 : 0.75); vec2 s = vec2(h.x - sign(h.x) * 0.375 + 0.07, h.y - 0.19); m.emi += vec3(2.2) * smoothstep(0.050, 0.030, length(s)); return m; }
  if (id == 4.0) { Mat m = mat(vec3(0.035, 0.02, 0.02), 0.22); return m; } if (id == 5.0) return mLeaf(p, vec3(0.06, 0.18, 0.04), vec3(0.24, 0.42, 0.07)); if (id == 7.0) { Mat m = mat(vec3(0.95, 0.38, 0.42), 0.6); m.sss = 0.9; return m; }
  if (id == 8.0) { Mat m = mLeaf(p, vec3(0.025, 0.09, 0.03), vec3(0.10, 0.24, 0.05)); m.bump = 0.0; return m; } return coat(mBark(p, vec3(0.13, 0.10, 0.06)), p, n, vec3(0.08, 0.16, 0.04), 0.35);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += vec3(0.15, 0.17, 0.05) * rays(uv, vec2(-0.75, 1.35), 0.42, 0.55, 4.0) * smoothstep(-0.7, 0.4, uv.y) * smoothstep(3.0, 6.0, t); embers(uv, 2.0, 3.5, 0.004, vec2(0.3, 1), vec3(1.0, 1.0, 0.3), 2.5, col, z);
  flakes(uv, 8.0, 2.2, 0.020, 1, vec3(0.45, 0.50, 0.10), vec3(0.18, 0.32, 0.05), 2.0, col, z);
}
