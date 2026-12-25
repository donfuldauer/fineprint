// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Meridian Oracle: a blindfolded seer adrift in her own orrery, reading tomorrow by touch.
//@ focus 0.5 0.37 0.40
//@ exposure 1.0
//@ contrast 0.4
#define STEPS 200
#define STEPK 0.78
const vec3 STAR = vec3(0.0, 1.10, 0.62);
void scene() {
  S.ro = vec3(0.45, 1.35, 5.2); S.ta = vec3(0.0, 1.12, 0.0); S.focal = 2.65; S.far = 60.0; S.keyDir = dirAz(-48.0, 45.0); S.keyCol = vec3(1.1, 1.2, 1.7); S.rimDir = dirAz(170.0, 28.0); S.rimCol = vec3(3.4, 1.4, 0.7);
  S.skyCol = vec3(0.12, 0.16, 0.36); S.groundCol = vec3(0.26, 0.12, 0.10); S.ao = 0.16; S.lp[0] = STAR; S.lc[0] = vec3(3.2, 1.5, 0.5); S.lr[0] = 0.22; S.lp[1] = vec3(0.0, 1.8, -1.0); S.lc[1] = vec3(4.0, 1.6, 0.8); S.lr[1] = 0.4;
}
vec3 sky(vec3 rd) {
  vec3 c = vec3(0.012, 0.016, 0.065) + nebula(rd, vec3(0.05, 0.05, 0.24), vec3(0.01, 0.12, 0.22), vec3(0.45, 0.20, 0.22), 23.0) * 0.55 + stars(rd, 0.9); vec3 d = normalize(vec3(0.0, 1.52, -3.0) - S.ro), q = toLocal(rd, vec3(0), d, vec3(0, 1, 0)); float r = length(q.xy), a = atan(q.y, q.x); if (q.z < 0.0) return c;
  c = mix(c, mix(vec3(0.85, 0.36, 0.20), vec3(0.50, 0.14, 0.20), smoothstep(0.0, 0.17, r)), smoothstep(0.170, 0.167, r) * 0.95); c += vec3(0.75, 0.28, 0.16) * exp(-max(r - 0.168, 0.0) * 15.0) * 0.55 * step(0.168, r); float tick = smoothstep(0.0035, 0.0015, abs(rep(a, TAU / 72.0)) * r) * smoothstep(0.004, 0.0, abs(r - 0.196) - (mod(round(a / TAU * 72.0) + 72.0, 6.0) < 0.5 ? 0.010 : 0.004)); c += vec3(1.3, 0.8, 0.45) * (tick * 0.9 + 0.9 * smoothstep(0.0016, 0.0004, abs(r - 0.182)) + 0.7 * smoothstep(0.0014, 0.0004, abs(r - 0.250)));
  for (int i = 0; i < 9; i++) { float t = float(i) * 0.698 + 0.4; vec2 o = vec2(cos(t), sin(t)) * 0.250; c += vec3(1.3, 0.85, 0.5) * smoothstep(0.008, 0.005, length(q.xy - o)); } return c;
}
float ringD(vec3 p, vec3 c, vec3 up, float R, float w) { vec3 q = toLocal(p, c, vec3(0.13, 0.1, 1) - up * dot(up, vec3(0.13, 0.1, 1)), up); return max(abs(length(q.xz) - R) - w, abs(q.y) - 0.010); }
// 0 robe, 1 mantle, 2 skin, 3 hair, 4 gold, 5 blindfold, 6 star, 7 planet blue, 8 planet violet, 9 gem light
vec4 map(vec3 p) {
  float bd = length(p - vec3(0, 1.05, 0)) - 1.75; if (bd > 0.3) return O(bd, 0.0); vec3 H = vec3(0.0, 1.70, 0.06), m = vec3(abs(p.x), p.yz); vec4 r; float d;
  // crossed legs under heavy cloth, hem falling into the void
  float fold = sin(atan(p.x, p.z) * 13.0 + 3.0 * p.y + 2.0 * noise(p * 3.0)); d = ellipsoid(p - vec3(0, 0.74, 0.12), vec3(0.62, 0.20, 0.44)); d = smin(d, limb(m, vec3(0.12, 0.82, 0.05), vec3(0.52, 0.74, 0.26), 0.17, 0.13), 0.10); d = smin(d, limb(p, vec3(0, 0.80, 0), vec3(0, 1.34, 0.0), 0.165, 0.135), 0.14); d = smin(d, limb(p, vec3(0.17, 1.42, 0), vec3(-0.17, 1.42, 0), 0.085, 0.085), 0.09); d += 0.012 * fold * smoothstep(1.35, 0.8, p.y); r = O(d * 0.8, 0.0);
  for (int i = 0; i < 7; i++) { float f = float(i) - 3.0; vec3 A = vec3(0.12 * f, 0.70 - 0.012 * f * f, 0.16 - 0.03 * f * f), B = A + vec3(0.05 * f + 0.10, -0.52, -0.10), C = A + vec3(0.02 * f - 0.42 - 0.10 * sin(f * 2.0), -0.98 - 0.16 * cos(f * 2.3), -0.25); vec2 b = bezier(p, A, B, C); float t = b.y; vec3 e = p - mix(mix(A, B, t), mix(B, C, t), t); e.z += 0.030 * sin(t * 11.0 + e.x * 16.0 + f * 2.0); float w = 0.125 * (1.0 - 0.80 * t * t); r = U(r, O(max(length(e) - w, abs(e.z) - 0.014) * 0.5, 0.0)); }
  // mantle and sleeves
  d = robe(p, vec3(0, 1.50, -0.01), vec3(0, 1.10, -0.02), 0.11, 0.30, 0.6, 0.35, 2.0); r = U(r, O(d, 1.0)); vec3 sh = vec3(0.19, 1.41, 0.0), el = vec3(0.44, 1.17, 0.14), ha = vec3(0.27, 1.12, 0.52); d = smin(limb(m, sh, el, 0.075, 0.085), robe(m, el + vec3(0.02, 0.03, -0.04), mix(el, ha, 0.86), 0.08, 0.15, 0.8, 0.0, 3.0), 0.04); r = SU(r, O(d, 1.0), 0.02);
  // hands round the star
  { vec3 a = mix(el, ha, 0.6); d = limb(m, a, ha, 0.030, 0.026); vec3 pm = ha + vec3(-0.02, 0.0, 0.03); d = smin(d, ellipsoid(m - pm, vec3(0.030, 0.040, 0.040)), 0.02); for (int i = 0; i < 4; i++) { float k = float(i) - 1.5; vec3 b = pm + vec3(-0.005, 0.021 * k, 0.03); d = smin(d, tube(m, b, b + vec3(-0.010, 0.012 * k, 0.05), b + vec3(-0.055, 0.016 * k, 0.085 - 0.006 * k * k), 0.0115, 0.007), 0.006); } d = smin(d, tube(m, pm + vec3(-0.01, 0.03, 0), pm + vec3(-0.03, 0.075, 0.0), pm + vec3(-0.07, 0.085, 0.02), 0.012, 0.008), 0.008); r = U(r, O(d, 2.0)); }
  vec3 h = toLocal(p, H, vec3(0.06, -0.20, 1), vec3(0.08, 1, 0)) / 0.125, a = vec3(abs(h.x), h.yz); r = U(r, O(limb(p, vec3(0, 1.46, 0), H, 0.048, 0.045), 2.0)); 
  if (length(h) < 9.0) { r = U(r, O(face(h) * 0.125, 2.0)); r = U(r, O(max(ellipsoid(h - vec3(0, 0.12, 0.08), vec3(0.88, 0.98, 1.05)), abs(h.y - 0.10 - 0.06 * h.z) - 0.20) * 0.125, 5.0)); r = U(r, O(octa(vec3(h.x, h.y - 0.12, (h.z - 1.12) * 1.5), 0.15) * 0.08, 9.0));
    d = ellipsoid(h - vec3(0, 0.34, -0.24), vec3(0.97, 0.90, 1.00)); d = smax(d, h.z * 0.8 + 0.5 * h.y - 0.92, 0.08); for (int i = 0; i < 12; i++) { float k = float(i) - 5.5, s = sin(k * 3.7); vec3 A = vec3(0.17 * k, 0.55 - 0.03 * k * k * 0.5, -0.45); d = min(d, lock_(h, A, vec3(0.16 * k + 1.7, 1.35 - 0.16 * k + 0.4 * s, -1.5), vec3(0.10 * k + 4.0 + 0.7 * s, 0.9 - 0.36 * k + 0.5 * cos(k * 1.9), -1.9), 0.42, k)); } for (int i = 0; i < 2; i++) { float s = i == 0 ? 1.0 : -1.0; d = min(d, lock_(h, vec3(s * 0.12, 1.08, 0.45), vec3(s * 0.95, 0.85, 0.95), vec3(s * 1.05, -1.9, 0.45), 0.24, s + 3.0)); } r = U(r, O(d * 0.125, 3.0));
    // diadem
    d = max(abs(length(h.xz - vec2(0, -0.08)) - 1.04) - 0.035, abs(h.y - 0.46 - 0.22 * h.z) - 0.055); for (int i = 0; i < 5; i++) { float k = float(i) - 2.0; vec3 b = vec3(0.36 * k, 0.70, 0.98 - 0.10 * k * k); d = min(d, limb(h, b, b + vec3(0.09 * k, 0.62 - 0.12 * abs(k), -0.05), 0.045, 0.008)); } r = U(r, O(d * 0.125 * 0.8, 4.0)); }
  // orrery
  d = ringD(p, vec3(0, 1.14, 0.1), normalize(vec3(0.24, 1, 0.34)), 1.02, 0.020); d = min(d, ringD(p, vec3(0, 1.14, 0.1), normalize(vec3(-0.42, 1, 0.16)), 1.26, 0.014)); d = min(d, ringD(p, vec3(0, 1.14, 0.1), normalize(vec3(0.10, 1, 0.12)), 0.78, 0.012)); r = U(r, O(d * 0.8, 4.0));
  { vec3 u = normalize(vec3(0.24, 1, 0.34)); vec3 e = normalize(cross(u, vec3(0, 0, 1))), g = cross(u, e); vec3 c = vec3(0, 1.14, 0.1); r = U(r, O(ball(p - c - (e * cos(2.55) + g * sin(2.55)) * 1.02, 0.095), 7.0)); r = U(r, O(ball(p - c - (e * cos(0.95) + g * sin(0.95)) * 1.02, 0.045), 9.0)); u = normalize(vec3(-0.42, 1, 0.16)); e = normalize(cross(u, vec3(0, 0, 1))); g = cross(u, e); vec3 o = c + (e * cos(0.35) + g * sin(0.35)) * 1.26; r = U(r, O(ball(p - o, 0.12), 8.0)); r = U(r, O(max(abs(length((p - o).xz) - 0.20) - 0.030, abs((p - o).y + 0.4 * (p - o).x) - 0.006) * 0.7, 4.0)); r = U(r, O(ball(p - c - (e * cos(3.6) + g * sin(3.6)) * 1.26, 0.055), 7.0)); }
  r = U(r, O(octa((p - STAR) * vec3(1.6, 1.0, 1.6), 0.115) * 0.62, 6.0)); return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 3.0) return 0.004 * strands(p, vec3(p.x, p.y - 1.7, 0.02), 60.0); if (id < 2.0) return 0.007 * fbm(p * 14.0, 4); return 0.002 * fbm(p * 30.0, 3); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mCloth(p, mix(vec3(0.045, 0.06, 0.22), vec3(0.16, 0.24, 0.52), smoothstep(-0.2, 1.4, p.y))); vec3 q = p * 13.0, c = floor(q), h = hash33(c + 0.5); m.emi = vec3(1.0, 0.75, 0.45) * 1.8 * step(0.86, h.x) * smoothstep(0.16, 0.06, length(fract(q) - 0.5)); return m; } if (id == 1.0) return mCloth(p, vec3(0.40, 0.38, 0.52)); if (id == 2.0) return mSkin(vec3(0.42, 0.24, 0.18)); if (id == 3.0) return mFur(p * 6.0, vec3(0.42, 0.44, 0.58), vec3(0.86, 0.86, 0.95)); if (id == 4.0) return mGold(p); if (id == 5.0) return mCloth(p, vec3(0.10, 0.10, 0.34)); if (id == 6.0) return mNeon(vec3(1.0, 0.72, 0.36), 4.0); if (id == 9.0) return mNeon(vec3(0.45, 0.85, 1.0), 3.0);
  if (id == 7.0) { Mat m = mStone(p, vec3(0.10, 0.36, 0.55), 9.0); m.rough = 0.4; return m; } Mat m = mStone(vec3(p.x, p.y * 6.0, 0.0), vec3(0.42, 0.20, 0.50), 4.0); m.rough = 0.4; return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) { col += halo(ro, rd, t, STAR, 0.17, vec3(1.3, 0.70, 0.28)); embers(uv, 5.0, 5.0, 0.0028, vec2(0.1, 1.0), vec3(2.0, 1.1, 0.5), 3.0, col, z); flakes(uv, 6.0, 1.6, 0.026, 2, vec3(0.5, 0.75, 1.1), vec3(0.35, 0.2, 0.6), 2.4, col, z); }
