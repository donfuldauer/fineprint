// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Cathedral Gargoyle: stone wings open above the sleeping city as lightning finds the highest spire.
//@ focus 0.5 0.38 0.42
//@ exposure 1.0
//@ contrast 0.55
//@ gain 0.98 0.97 1.0
//@ inkCol 0.05 0.04 0.10
#define STEPS 200
#define STEPK 0.8

const vec3 HD = vec3(-0.10, 1.80, 0.98);
// wingBat() with ribs that stand clear of the membrane.
vec2 wingRib(vec3 p, float s, float fold) {
  p /= s; float bd = length(p - vec3(0.95, 0.05, 0)) - 1.6; if (bd > 0.3) return vec2(bd * s, 0); p.z += 0.25 * p.x * p.x - 0.25 * p.x;
  vec2 el = vec2(0.45, 0.18), wr = mix(vec2(0.85, 0.72), vec2(0.62, 0.62), fold); vec3 W = vec3(wr, 0); float b = min(limb(p, vec3(0), vec3(el, 0), 0.075, 0.05), limb(p, vec3(el, 0), W, 0.05, 0.045)); b = min(b, horn(p, W, W + vec3(-0.02, 0.16, 0.08), W + vec3(0.09, 0.24, 0.12), 0.04, 1.0));
  vec2 t[5]; t[0] = mix(vec2(2.05, 0.80), vec2(1.2, -0.65), fold); t[1] = mix(vec2(1.95, -0.10), vec2(0.98, -0.95), fold); t[2] = mix(vec2(1.50, -0.72), vec2(0.72, -1.05), fold); t[3] = mix(vec2(0.95, -0.85), vec2(0.42, -1.0), fold); t[4] = vec2(0.0, -0.55);
  float m = 1e3; vec2 o = wr;
  for (int i = 0; i < 4; i++) {
    b = min(b, limb(p, W, vec3(t[i], 0), 0.046, 0.014)); vec2 c = (t[i] + t[i + 1]) * 0.5, e = t[i + 1] - t[i]; vec2 org = i == 3 ? el : wr; float d2 = tri2(p.xy, org, t[i], t[i + 1]); if (i == 3) d2 = min(d2, min(tri2(p.xy, el, wr, t[3]), tri2(p.xy, vec2(0), el, t[4]))); float R = length(e) * 0.62; vec2 n = normalize(vec2(e.y, -e.x)); if (dot(n, c - org) < 0.0) n = -n;
    d2 = max(d2, R - length(p.xy - c - n * R * 0.72)); m = min(m, d2);
  }
  float z = p.z + 0.012 * sin(p.x * 9.0 - p.y * 5.0); m = length(max(vec2(m, abs(z) - 0.006), 0.0)) - 0.004; return b < m ? vec2(b * s * 0.85, 0) : vec2(m * s * 0.8, 1);
}
void scene() {
  S.ro = vec3(-0.75, 0.10, 6.4); S.ta = vec3(0.0, 1.42, 0.0); S.focal = 2.20; S.roll = -0.05; S.far = 90.0;
  S.keyDir = normalize(vec3(-0.75, 0.60, 0.45)); S.keyCol = vec3(1.7, 1.9, 2.5); S.keySoft = 0.06; S.rimDir = normalize(vec3(0.60, 0.65, -0.70)); S.rimCol = vec3(3.0, 2.5, 4.0);
  S.skyCol = vec3(0.095, 0.105, 0.17); S.groundCol = vec3(0.13, 0.065, 0.035); S.ao = 0.26; S.fogCol = vec3(0.050, 0.055, 0.105); S.fog = 0.022; S.lp[0] = HD + vec3(-0.1, -0.05, 0.7); S.lc[0] = vec3(2.8, 1.9, 0.7); S.lr[0] = 0.22;
}
vec3 sky(vec3 rd) { vec3 d = normalize(vec3(0.16, 0.42, -1.0)); vec3 c = skyGrad(rd, vec3(0.018, 0.020, 0.060), vec3(0.15, 0.12, 0.21), vec3(0.04, 0.03, 0.06), 0.35); float a = acos(clamp(dot(rd, d), -1.0, 1.0)); c += vec3(0.55, 0.50, 0.80) * exp(-a * 6.0); vec4 k = cumulus(rd, d, 2.0, 0.66, vec3(0.50, 0.46, 0.68), vec3(0.020, 0.020, 0.052), 12.6); return mix(c, k.rgb, k.a * 0.92); }
float gHead(vec3 h) { vec3 a = vec3(abs(h.x), h.yz); float d = ellipsoid(h - vec3(0, 0.12, -0.1), vec3(0.90, 0.82, 1.05)); d = smin(d, ellipsoid(h - vec3(0, -0.02, 0.85), vec3(0.50, 0.34, 0.62)), 0.22); d = smin(d, limb(a, vec3(0.10, 0.38, 1.0), vec3(0.86, 0.62, 0.35), 0.16, 0.14), 0.12); d = smin(d, ellipsoid(a - vec3(0.62, -0.18, 0.35), vec3(0.32, 0.30, 0.42)), 0.15); d = smax(d, -ellipsoid(a - vec3(0.42, 0.12, 0.95), vec3(0.24, 0.13, 0.30)), 0.07); d = smin(d, ball(a - vec3(0.15, 0.10, 1.42), 0.13), 0.08);
  d = smin(d, limb(a, vec3(0.55, -0.45, 0.15), vec3(0.16, -0.98, 0.98), 0.19, 0.15), 0.10); d = smin(d, limb(a, vec3(0.16, -0.98, 0.98), vec3(0, -1.0, 1.08), 0.15, 0.15), 0.06); d = min(d, limb(a, vec3(0.30, -0.24, 1.18), vec3(0.28, -0.58, 1.24), 0.085, 0.01)); d = min(d, limb(a, vec3(0.20, -0.88, 1.10), vec3(0.22, -0.55, 1.14), 0.075, 0.01)); d = min(d, limb(a, vec3(0.10, -0.26, 1.36), vec3(0.10, -0.40, 1.37), 0.05, 0.02));
  d = min(d, horn(a, vec3(0.48, 0.70, 0.0), vec3(1.05, 1.25, -0.25), vec3(0.82, 1.95, -0.55), 0.22, 8.0)); d = smin(d, limb(a, vec3(0.80, 0.25, -0.15), vec3(1.75, 0.62, -0.62), 0.22, 0.03), 0.10); return d; }
// 0 architecture, 1 beast, 2 membrane, 3 eye, 4 far city, 5 iron
vec4 map(vec3 p) {
  vec3 m = vec3(abs(p.x), p.yz); vec4 r = vec4(1e3, 0, 0, 0);
  // the pinnacle he sits on
  { vec3 q = p; float d = box(q - vec3(0, -0.06, 0.1), vec3(0.98, 0.10, 0.86), 0.03); d = min(d, box(q - vec3(0, -0.24, 0.1), vec3(0.88, 0.10, 0.76), 0.03)); d = min(d, box(q - vec3(0, -2.2, 0.1), vec3(0.72, 1.95, 0.60), 0.03)); vec3 e = vec3(abs(q.x) - 0.72, q.y, q.z - 0.72); d = min(d, box(e - vec3(0, -1.6, 0), vec3(0.13, 1.35, 0.13), 0.02)); d = max(d, -max(lancet2(vec2(q.x, q.y + 2.2), 0.36, 1.05), 0.60 - q.z)); float an = rep(q.x, 0.28); d = min(d, max(length(vec3(an, q.y + 0.38, q.z - 0.86)) - 0.10, abs(q.x) - 0.95)); r = O(d * 0.9, 0.0); }
  float bd = length(p - vec3(0, 1.4, 0.1)) - 2.55; if (bd > 0.3) r = U(r, O(bd, 1.0)); else {
    vec3 w = warp(p, 2.2, 0.035), a = vec3(abs(w.x), w.yz); float d = limb(w, vec3(0, 0.55, -0.42), vec3(-0.02, 1.22, 0.10), 0.36, 0.42); d = smin(d, ellipsoid(a - vec3(0.17, 1.28, 0.38), vec3(0.24, 0.22, 0.17)), 0.10); d = smin(d, limb(w, vec3(0, 1.38, 0.35), HD + vec3(0, 0, -0.15), 0.24, 0.19), 0.12);
    // haunches, feet, arms planted between them
    d = smin(d, limb(a, vec3(0.30, 0.55, -0.35), vec3(0.70, 0.88, 0.32), 0.28, 0.20), 0.10); d = smin(d, limb(a, vec3(0.70, 0.88, 0.32), vec3(0.62, 0.22, 0.10), 0.18, 0.11), 0.06); d = smin(d, limb(a, vec3(0.62, 0.22, 0.10), vec3(0.62, 0.07, 0.62), 0.12, 0.10), 0.05); d = smin(d, limb(a, vec3(0.42, 1.42, 0.22), vec3(0.50, 0.92, 0.62), 0.20, 0.125), 0.08); d = smin(d, limb(a, vec3(0.50, 0.92, 0.62), vec3(0.27, 0.16, 0.80), 0.135, 0.090), 0.05); d = smin(d, ball(a - vec3(0.42, 1.44, 0.16), 0.21), 0.08);
    for (int i = 0; i < 4; i++) { float k = float(i) - 1.5; d = smin(d, limb(a, vec3(0.27 + 0.05 * k, 0.12, 0.84), vec3(0.27 + 0.085 * k, 0.06, 1.00), 0.050, 0.038), 0.03); d = min(d, limb(a, vec3(0.27 + 0.085 * k, 0.07, 1.00), vec3(0.27 + 0.095 * k, -0.07, 1.07), 0.032, 0.004)); if (i < 3) { d = smin(d, limb(a, vec3(0.62 + 0.06 * k, 0.08, 0.66), vec3(0.62 + 0.10 * k, 0.05, 0.84), 0.055, 0.042), 0.03); d = min(d, limb(a, vec3(0.62 + 0.10 * k, 0.06, 0.84), vec3(0.62 + 0.11 * k, -0.07, 0.95), 0.036, 0.004)); } }
    for (int i = 0; i < 3; i++) { float k = float(i); d = smin(d, limb(a, vec3(0.05, 0.98 - 0.13 * k, 0.47 - 0.09 * k), vec3(0.22, 1.0 - 0.13 * k, 0.40 - 0.09 * k), 0.06, 0.05), 0.04); }
    vec3 h = toLocal(p, HD, normalize(vec3(-0.30, -0.16, 1.0)), vec3(0.06, 1, 0)) / 0.255; d = smin(d, gHead(h) * 0.255, 0.05); d = min(d, tube(w, vec3(0.1, 0.45, -0.7), vec3(1.5, 0.1, -0.5), vec3(1.12, -0.55, 0.75), 0.13, 0.03)); d = min(d, gem(p - vec3(1.12, -0.62, 0.78), vec3(0.08, 0.16, 0.05), 2.0)); r = U(r, O(d * 0.85, 1.0));
    r = U(r, O(ellipsoid(vec3(abs(h.x), h.yz) - vec3(0.42, 0.13, 0.82), vec3(0.16, 0.08, 0.10)) * 0.255, 3.0));
    vec3 g = p - vec3(0, 1.48, -0.22); g.x = abs(g.x) - 0.16; g.xy = rot(-0.12) * g.xy; vec2 wg = wingRib(g, 1.02, 0.0); r = U(r, O(wg.x, wg.y < 0.5 ? 1.0 : 2.0)); }
  if (p.z < -4.0) { for (int i = 0; i < 6; i++) { float k = float(i); vec3 o = vec3(-8.0 + 3.0 * k + 0.7 * sin(k * 3.0), -7.4, -15.0 - 3.5 * mod(k, 3.0)); r = U(r, O(spire(p - o, 0.8 + 0.35 * hash1(k + 4.0), 3.6 + 1.5 * hash1(k + 12.0)), 4.0)); } r = U(r, O(city(p + vec3(0, 7.5, 0), 1.8, 0.8, 3.2, 3.0).x, 4.0)); } else r.x = min(r.x, p.z + 4.2);
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 1.0) return 0.040 * fbm(p * 5.0, 5) + 0.022 * smoothstep(0.62, 0.80, ridged(p * 1.7, 4)); if (id == 2.0) return 0.03 * fbm(p * 6.0, 5); if (id == 0.0) return 0.03 * fbm(p * 6.0, 5) + 0.012 * bricks(vec2(p.x + p.z, p.y) * 2.4).x; return 0.03 * fbm(p * 4.0, 3); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return coat(mStone(p, vec3(0.27, 0.26, 0.29), 2.0), p, n, vec3(0.42, 0.42, 0.47), 0.20); if (id == 1.0) { Mat m = mStone(p, vec3(0.36, 0.35, 0.38), 2.2); m.wear = 1.0; float v = smoothstep(0.86, 0.97, ridged(p * 1.7, 4)); m.emi = vec3(1.7, 1.05, 0.30) * v * smoothstep(1.35, 0.3, length(p - vec3(0, 1.45, 0.6))); return coat(m, p, n, vec3(0.13, 0.15, 0.11), 0.22); }
  if (id == 2.0) { Mat m = mStone(p, vec3(0.27, 0.255, 0.31), 2.0); m.sss = 0.7; return m; } if (id == 3.0) return mNeon(vec3(1.0, 0.75, 0.30), 3.6);
  Mat m = mStone(p, vec3(0.085, 0.080, 0.125), 1.0); float w = windows(vec2(p.x + p.z, p.y) * vec2(4.0, 2.6), 0.20, 4.0) * step(abs(n.y), 0.3); m.emi = vec3(1.7, 0.80, 0.24) * w; return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  if (t > 20.0) { float b = bolt2(uv, vec2(0.40, 1.05), vec2(0.60, -0.08), 3.0, 0.14, 0.007) + 0.6 * bolt2(uv, vec2(0.47, 0.60), vec2(0.18, 0.10), 5.0, 0.10, 0.004) + 0.5 * bolt2(uv, vec2(-0.56, 1.05), vec2(-0.62, 0.30), 8.0, 0.10, 0.004); col += vec3(0.75, 0.68, 1.25) * min(b, 5.0); col += vec3(0.16, 0.13, 0.30) * exp(-3.0 * abs(uv.x - 0.48)); }
  for (int i = 0; i < 2; i++) { vec3 h = vec3((i == 0 ? -0.42 : 0.42), 0.13, 0.95) * 0.255; vec3 zv = normalize(vec3(-0.30, -0.16, 1.0)), xv = normalize(cross(vec3(0.06, 1, 0), zv)), yv = cross(zv, xv); col += halo(ro, rd, t + 0.05, HD + xv * h.x + yv * h.y + zv * h.z, 0.06, vec3(1.2, 0.75, 0.25)); }
  rain(uv, 5.0, 0.34, 0.16, vec3(0.10, 0.10, 0.15), col);
}
