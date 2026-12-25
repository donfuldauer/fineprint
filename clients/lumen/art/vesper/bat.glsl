// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Belfry Bat: small, furious and early for the hour, bursting past the lit clock face.
//@ focus 0.5 0.40 0.40
//@ exposure 0.95
//@ contrast 0.55
//@ inkCol 0.09 0.04 0.06
#define STEPS 190
#define STEPK 0.75

const vec3 CK = vec3(0.25, 1.62, -2.6), BP = vec3(-0.02, 1.36, 0.0);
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
  S.ro = vec3(-0.35, 0.75, 4.6); S.ta = vec3(0.0, 1.24, 0.0); S.focal = 2.85; S.roll = -0.09; S.far = 50.0;
  S.keyDir = normalize(vec3(-0.60, 0.65, 0.55)); S.keyCol = vec3(1.25, 1.35, 2.2); S.keySoft = 0.08; S.rimDir = normalize(vec3(0.30, 0.25, -0.9)); S.rimCol = vec3(4.8, 2.6, 0.9);
  S.skyCol = vec3(0.085, 0.085, 0.16); S.groundCol = vec3(0.13, 0.065, 0.025); S.ao = 0.16; S.fogCol = vec3(0.03, 0.03, 0.07); S.fog = 0.02; S.lp[0] = CK + vec3(0, 0, 0.9); S.lc[0] = vec3(4.6, 2.5, 0.8); S.lr[0] = 0.8;
}
vec3 sky(vec3 rd) { return skyGrad(rd, vec3(0.010, 0.014, 0.045), vec3(0.11, 0.075, 0.15), vec3(0.03, 0.02, 0.05), 0.4) + stars(rd, 0.5); }
vec3 HS(vec3 p) { return toLocal(p, BP + vec3(-0.01, 0.23, 0.20), normalize(vec3(-0.12, -0.16, 1.0)), normalize(vec3(-0.10, 1, 0))) / 0.250; }
float headB(vec3 h) { vec3 a = vec3(abs(h.x), h.yz); float d = ellipsoid(h, vec3(0.98, 0.92, 0.92)); d = smin(d, ellipsoid(a - vec3(0.55, -0.25, 0.35), vec3(0.42, 0.38, 0.40)), 0.22); d = smin(d, ellipsoid(h - vec3(0, -0.22, 0.80), vec3(0.40, 0.27, 0.36)), 0.18); d = smin(d, ellipsoid(h - vec3(0, 0.0, 1.10), vec3(0.17, 0.20, 0.10)), 0.08); d = smin(d, ball(a - vec3(0.13, -0.10, 1.12), 0.10), 0.05); d = smin(d, ellipsoid(h - vec3(0, -0.72, 0.55), vec3(0.32, 0.17, 0.38)), 0.10); d = smax(d, -ellipsoid(h - vec3(0, -0.50, 0.95), vec3(0.28, 0.20, 0.42)), 0.05); d = smin(d, limb(a, vec3(0.16, 0.42, 0.80), vec3(0.72, 0.58, 0.50), 0.11, 0.10), 0.12); return smax(d, -ball(a - vec3(0.44, 0.18, 0.88), 0.21), 0.08); }
float ears(vec3 h) { h.x = abs(h.x); vec3 q = toLocal(h, vec3(0.50, 0.58, 0.05), normalize(vec3(0.52, 1.0, -0.10)), vec3(-0.25, 0.1, 1.0)); float t = sat(q.z / 1.55), W = 0.46 * pow(sat(sin(PI * pow(t * 0.90 + 0.10, 0.62))), 0.8); float d = length(vec2(max(abs(q.x) - W, 0.0), q.y + 0.42 * q.x * q.x / max(W, 0.05) - 0.10 + 0.04 * sin(q.z * 22.0) * smoothstep(0.1, 0.3, W - abs(q.x) + 0.1))) - 0.045; return max(d, max(-q.z - 0.1, q.z - 1.55)) * 0.7; }
// 0 wall, 1 fur, 2 bone, 3 membrane, 4 eye, 5 ear, 6 clock face, 7 iron, 8 teeth, 9 mouth, 10 nose
vec4 map(vec3 p) {
  vec4 r = O(1e3, 0.0); { vec3 c = p - CK; float R = length(c.xy); r = O(max(p.z - CK.z + 0.10, 1.62 - R), 0.0); r = U(r, O(length(vec2(R - 1.66, c.z)) - 0.13, 0.0)); r = U(r, O(length(vec2(R - 1.86, c.z + 0.02)) - 0.05, 0.0)); r = U(r, O(c.z + 0.22, 6.0)); float id; vec2 k = polar(c.xy, 12.0, id); float d = max(max(abs(k.y) - 0.030, abs(c.z) - 0.04), max(1.14 - k.x, k.x - 1.50)); d = min(d, max(abs(R - 1.52) - 0.024, abs(c.z) - 0.04)); d = min(d, max(abs(R - 1.10) - 0.020, abs(c.z) - 0.04)); if (mod(id, 3.0) == 0.0) d = min(d, max(max(abs(abs(k.y) - 0.07) - 0.022, abs(c.z) - 0.04), max(1.14 - k.x, k.x - 1.50))); d = min(d, max(abs(length(k - vec2(0.62, 0)) - 0.17) - 0.014, abs(c.z) - 0.03)); d = min(d, max(max(abs(k.y) - 0.012, abs(c.z) - 0.03), max(k.x - 1.10, 0.2 - k.x))); r = U(r, O(d * 0.9, 7.0)); vec2 e = rot(0.42) * c.xy; d = max(max(abs(e.x) - 0.055 * (1.2 - e.y * 0.75), abs(c.z - 0.07) - 0.02), max(-e.y - 0.2, e.y - 1.30)); e = rot(-0.55) * c.xy; d = min(d, max(max(abs(e.x) - 0.075 * (1.2 - e.y * 0.9), abs(c.z - 0.11) - 0.02), max(-e.y - 0.2, e.y - 0.88))); r = U(r, O(d * 0.8, 7.0)); }
  float bd = box(p - BP - vec3(0, 0.05, 0.1), vec3(1.6, 1.25, 0.9), 0.0); if (bd > 0.2) return U(r, O(bd, 1.0));
  vec3 q = p - BP; { vec3 w = q - vec3(0, 0.10, -0.03); float s = w.x < 0.0 ? -1.0 : 1.0; w.x = abs(w.x) - 0.10; w.xy = rot(s < 0.0 ? -0.42 : -0.10) * w.xy; w.xz = rot(-0.22) * w.xz; vec2 g = wingRib(w, 0.64, 0.0); r = U(r, O(g.x, 2.0 + g.y)); }
  float d = ellipsoid(q - vec3(0.0, -0.06, 0.02), vec3(0.185, 0.27, 0.175)); d = smin(d, ellipsoid(q - vec3(0, 0.06, 0.12), vec3(0.17, 0.14, 0.12)), 0.08); vec3 h = HS(p), a = vec3(abs(h.x), h.yz); d = smin(d, headB(h) * 0.250, 0.05); d -= 0.045 * (strands(q, normalize(vec3(q.x * 1.6, -0.8, -0.2)), 19.0) - 0.42) * 0.75 * smoothstep(0.35, 0.95, length(h - vec3(0, -0.2, 1.1))); r = U(r, O(d * 0.85, 1.0));
  r = U(r, O(ears(h) * 0.250, 5.0)); r = U(r, O(ball(a - vec3(0.44, 0.17, 0.76), 0.205) * 0.250, 4.0)); r = U(r, O(ellipsoid(h - vec3(0, -0.50, 0.62), vec3(0.27, 0.20, 0.16)) * 0.250, 9.0)); r = U(r, O(min(limb(a, vec3(0.15, -0.36, 1.00), vec3(0.14, -0.62, 1.04), 0.050, 0.006), limb(a, vec3(0.13, -0.68, 0.86), vec3(0.13, -0.52, 0.88), 0.032, 0.005)) * 0.250, 8.0));
  vec3 m = vec3(abs(q.x), q.yz); for (int i = 0; i < 3; i++) { float k = float(i) - 1.0; r = U(r, O(tube(m, vec3(0.085, -0.27, 0.05), vec3(0.10 + 0.03 * k, -0.33, 0.12), vec3(0.10 + 0.045 * k, -0.41, 0.09), 0.016, 0.004), 2.0)); } return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.03 * fbm(p * 6.0, 5) + 0.03 * bricks(p.xy * 2.2).x; if (id == 1.0) return 0.012 * strands(p - BP, normalize(vec3(p.x * 1.6, -0.8, -0.2)), 62.0); if (id == 3.0) { return 0.006 * ridged(p * 6.0, 4); } return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return mStone(p, vec3(0.15, 0.125, 0.165), 2.0); if (id == 1.0) { vec3 h = HS(p); vec3 q = p - BP; float pale = smoothstep(0.17, 0.06, length((q - vec3(0, 0.07, 0.24)) * vec3(1.0, 0.8, 0.8))); Mat m = mFur(p, mix(vec3(0.095, 0.050, 0.075), vec3(0.42, 0.28, 0.28), pale), mix(vec3(0.26, 0.145, 0.180), vec3(0.75, 0.55, 0.50), pale)); m.col = mix(m.col, vec3(0.20, 0.08, 0.09), smoothstep(0.95, 1.10, h.z) * step(h.y, 0.3)); return m; }
  if (id == 2.0) return mSkin(vec3(0.13, 0.060, 0.085)); if (id == 3.0) { Mat m = mSkin(vec3(0.17, 0.045, 0.070)); m.sss = 1.0; m.bump = 1.0; float v = smoothstep(0.78, 0.92, ridged(p * 4.0 + 2.0, 3)); m.col = mix(m.col, vec3(0.10, 0.02, 0.045), v * 0.7); return m; }
  if (id == 4.0) { vec3 h = HS(p); vec2 e = vec2(abs(h.x) - 0.425, h.y - 0.165); float l = length(e); Mat m = mat(vec3(0.02), 0.08); m.bump = 0.0; m.ink = 0.3; m.emi = mix(vec3(2.6, 1.15, 0.10), vec3(0.75, 0.10, 0.01), smoothstep(0.03, 0.17, l)) * smoothstep(0.19, 0.165, l) * smoothstep(0.030, 0.050, length(e * vec2(1.5, 0.55))); vec2 s = vec2(h.x - sign(h.x) * 0.425 + 0.06, h.y - 0.245); m.emi += vec3(2.6) * smoothstep(0.045, 0.028, length(s)); return m; }
  if (id == 5.0) { Mat m = mSkin(vec3(0.42, 0.155, 0.17)); m.sss = 1.0; return m; } if (id == 6.0) { float R = length(p.xy - CK.xy); Mat m = mNeon(mix(vec3(1.0, 0.66, 0.24), vec3(0.80, 0.27, 0.05), smoothstep(0.2, 1.6, R)), 0.95 * (0.75 + 0.5 * fbm(p * 2.2, 4)) * (1.2 - 0.35 * R)); return m; } if (id == 7.0) return mSteel(p, vec3(0.07, 0.055, 0.065)); if (id == 8.0) return mat(vec3(0.95, 0.90, 0.80), 0.3); return mat(vec3(0.22, 0.02, 0.03), 0.5);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, CK + vec3(0, 0, 0.3), 1.3, vec3(0.13, 0.062, 0.017)); for (int i = 0; i < 5; i++) { float f = float(i); vec2 q = uv - vec2(-0.50 + 0.26 * f, 0.72 + 0.12 * sin(f * 3.0)); q = rot(0.4 * sin(f * 5.0)) * q / (0.050 + 0.016 * sin(f * 2.0)); q.x = abs(q.x); float d = max(abs(q.y - 0.35 * sin(q.x * 2.6) * (1.0 - 0.4 * q.x)) - 0.26 * (1.0 - q.x) - 0.05 * abs(sin(q.x * 9.0)), q.x - 1.0); d = min(d, length(q * vec2(1.6, 0.8)) - 0.22); col = mix(col, vec3(0.020, 0.010, 0.022), smoothstep(0.05, -0.02, d)); }
  embers(uv, 6.0, 3.8, 0.0038, vec2(0.3, 1.0), vec3(1.8, 0.95, 0.30), 2.8, col, z);
}
