// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Meridian Collapse: the horizon lets go, and the whole plain climbs in pieces into a hole in the sky.
//@ focus 0.5 0.34 0.46
//@ exposure 1.0
//@ contrast 0.6
//@ bloom 0.5
//@ lift 0.008 0.006 0.022
#define STEPS 230
#define STEPK 0.7
const vec3 HOLE = vec3(0.0, 4.6, -3.0);
void scene() {
  S.ro = vec3(0.0, 1.15, 9.8); S.ta = vec3(0.0, 3.35, 0.0); S.focal = 1.75; S.roll = 0.05; S.far = 80.0; S.keyDir = normalize(HOLE - vec3(0, 0.4, 1.0)); S.keyCol = vec3(2.8, 1.5, 1.3); S.rimDir = dirAz(-130.0, 30.0); S.rimCol = vec3(1.0, 0.7, 3.0);
  S.skyCol = vec3(0.07, 0.06, 0.18); S.groundCol = vec3(0.04, 0.03, 0.10); S.ao = 0.4; S.fogCol = vec3(0.030, 0.018, 0.075); S.fog = 0.024; S.lp[0] = HOLE + vec3(0, -0.6, 1.8); S.lc[0] = vec3(5.0, 2.4, 1.9); S.lr[0] = 1.5; S.lp[1] = vec3(-1.55, 1.2, 4.1); S.lc[1] = vec3(4.0, 1.8, 0.6); S.lr[1] = 0.3;
}
vec3 disc(vec2 q) {  // accretion disc seen a little from below, with the far side bent over the top
  float R = 0.215; float r = length(q); vec3 hot = vec3(1.7, 1.02, 0.72), mid = vec3(1.25, 0.30, 0.42), cool = vec3(0.24, 0.10, 0.72); vec2 e = rot(0.30) * q; vec2 f = vec2(e.x, e.y * 4.2); float rr = length(f), a = atan(f.y, f.x); float sw = fbm2(vec2(a * 2.2 + 5.0 / (rr + 0.15), rr * 16.0), 5) * 0.65 + 0.35 * noise2(vec2(a * 1.0, rr * 70.0)); float dn = smoothstep(0.26, 0.31, rr) * smoothstep(0.80, 0.34, rr); vec3 c = mix(hot, mix(mid, cool, smoothstep(0.42, 0.72, rr)), smoothstep(0.30, 0.46, rr)) * dn * (0.25 + 1.5 * sw * sw * 1.6) * (1.0 + 0.5 * cos(a - 2.7));
  float front = step(0.0, -e.y); vec3 back = c * (1.0 - front) * smoothstep(R, R + 0.01, r); vec3 ringc = hot * (1.9 * exp(-abs(r - R - 0.006) * 210.0) + 0.42 * exp(-max(r - R, 0.0) * 17.0) * step(R, r) * (0.55 + 0.75 * fbm2(vec2(atan(q.y, q.x) * 3.0, r * 50.0), 4))) * mix(vec3(1), vec3(0.95, 0.55, 0.9), smoothstep(R, R + 0.10, r)); vec3 o = back + ringc; return mix(o, c * 1.25, front * smoothstep(0.0, 0.25, dn)) + 0.0; }
vec3 sky(vec3 rd) {
  vec3 d = normalize(HOLE - S.ro), q = toLocal(rd, vec3(0), d, vec3(0, 1, 0)); vec2 u = q.xy; float r = length(u), a = atan(u.y, u.x) + 0.35 / (r + 0.08); vec2 s = vec2(cos(a), sin(a)) * r; vec3 rb = normalize(vec3(s, -1.0)); vec3 c = vec3(0.008, 0.006, 0.030) + nebula(rb * 1.4, vec3(0.10, 0.03, 0.26), vec3(0.02, 0.07, 0.24), vec3(0.45, 0.20, 0.50), 83.0) * 0.6 + stars(rb, 0.8) * smoothstep(0.24, 0.5, r); float R = 0.215; c *= smoothstep(R * 0.9, 0.55, r) * 0.9 + 0.1; if (q.z > 0.0) { c = mix(c, vec3(0.0), smoothstep(R + 0.002, R - 0.002, r)); c += disc(u); } return c;
}
vec2 tile(vec2 x) { vec2 e = x - HOLE.xz; float r = length(e), k = 1.6 / (r + 0.35); return rot(k) * e * (0.62 + 0.55 * exp(-r * 0.6)) + 3.0; }
float lift(vec2 x) { float r = length(x - vec2(0.0, -3.0)); return 3.3 * exp(-0.95 * sqrt(r * r + 0.05)) + 0.75 * exp(-r * r * 0.035); }
// 0 floor glass, 1 flying slabs, 2 towers, 3 lamp, 4 figure
vec4 map(vec3 p) {
  float L = lift(p.xz), rh = length(p.xz - HOLE.xz); vec3 v = voronoi2(tile(p.xz)); float loose = smoothstep(4.6, 1.2, rh); float h = L + (v.z - 0.5) * (0.12 + 0.45 * loose) - (0.10 + 0.25 * loose) * smoothstep(0.07 + 0.10 * loose, 0.0, v.y); vec4 r = O((p.y - h) * mix(0.62, 0.28, loose), 0.0);
  // slabs torn off in two spiral arms
  float bd = max(length(p - HOLE - vec3(0, -0.6, 0.8)) - 4.6, 0.0); if (bd > 0.6) r.x = min(r.x, bd); else for (int i = 0; i < 30; i++) { float f = float(i), t = (f + 0.5) / 30.0, arm = mod(f, 2.0), an = 2.2 + arm * PI + t * 5.4, R = mix(4.2, 1.35, pow(t, 0.75)); vec3 k = hash33(vec3(f, 5, 17) + 0.5); vec3 o = HOLE + vec3(cos(an) * R, sin(an) * R * 0.62 - 1.5 * (1.0 - t), 1.1 + sin(an) * 0.9 + k.z * 0.8); vec3 q = p - o; float sz = mix(0.42, 0.11, t) * (0.7 + 0.6 * k.x), b = length(q) - sz * 1.4; if (b > 0.35) { r.x = min(r.x, b); continue; } q.xy = rot(an + k.y * 2.0) * q.xy; q.yz = rot(k.x * 5.0) * q.yz; r = U(r, O(gem(q, vec3(1.0, 0.34, 0.78) * sz, f) * 0.9, 1.0)); }
  // towers: left still standing, right torn up by the root
  { vec3 q = p - vec3(-2.35, 0.15 + lift(vec2(-2.35, 1.0)) - 0.1, 1.0); q.xy = rot(-0.10) * q.xy; r = U(r, O(spire(q, 0.21, 1.15) * 0.9, 2.0)); q = p - vec3(-2.95, 0.35, 0.3); q.xy = rot(-0.05) * q.xy; r = U(r, O(spire(q, 0.17, 0.85) * 0.9, 2.0)); q = p - vec3(2.15, 2.1, 0.9); q.xy = rot(0.62) * q.xy; r = U(r, O(spire(q, 0.20, 1.0) * 0.9, 2.0)); r = U(r, O(gem(q - vec3(0, -0.18, 0), vec3(0.42, 0.34, 0.38), 4.0), 1.0)); q = p - vec3(1.75, 3.55, -0.4); q.xy = rot(1.25) * q.xy; q.yz = rot(0.4) * q.yz; r = U(r, O(spire(q, 0.13, 0.55) * 0.85, 2.0)); }
  // one figure with a lamp, for scale
  { vec3 q = p - vec3(-1.40, lift(vec2(-1.4, 4.0)) + 0.06, 4.0); float b = length(q - vec3(0, 0.25, 0)) - 0.55; if (b > 0.2) r.x = min(r.x, b); else { q /= 0.30; vec3 hh = toLocal(q, vec3(0, 1.68, 0), vec3(0.4, 0.3, -1), vec3(0, 1, 0)) / 0.13; float d = robe(q, vec3(0, 1.5, 0), vec3(0.06, 0, 0.0), 0.15, 0.40, 0.8, 0.0, 1.0); d = min(d, hood(hh) * 0.13); d = min(d, cape(q, vec3(0, 1.5, 0.12), 0.2, 0.4, 1.2, vec3(0.5, 0, 0.3), 1.0, 2.0)); d = min(d, limb(q, vec3(-0.18, 1.4, 0), vec3(-0.52, 1.25, 0.05), 0.075, 0.06)); r = U(r, O(d * 0.30, 4.0)); r = U(r, O(ball(q - vec3(-0.56, 1.02, 0.05), 0.095) * 0.30, 3.0)); } } return r;
}
float detail(vec3 p, float id, vec3 n) { return id == 0.0 ? 0.012 * voronoi2(p.xz * 3.0).z : 0.012 * fbm(p * 9.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { vec3 v = voronoi2(tile(p.xz)); float rh = length(p.xz - HOLE.xz); Mat m = mat(mix(vec3(0.030, 0.028, 0.085), vec3(0.065, 0.045, 0.15), v.z), 0.16); m.metal = 0.55; m.wear = 0.6; m.emi = mix(vec3(0.25, 0.35, 1.3), vec3(1.6, 0.50, 0.40), smoothstep(5.0, 2.0, rh)) * 1.1 * smoothstep(0.045, 0.0, v.y) * smoothstep(9.0, 2.0, rh); return m; }
  if (id == 1.0) { Mat m = mCrystal(vec3(0.05, 0.03, 0.16), vec3(0.42, 0.28, 0.72)); return m; } if (id == 2.0) { Mat m = mStone(p, vec3(0.15, 0.13, 0.24), 4.0); return m; } if (id == 3.0) return mNeon(vec3(1.0, 0.55, 0.18), 4.0); return mCloth(p, vec3(0.05, 0.04, 0.10));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  vec3 d = normalize(HOLE - S.ro), q = toLocal(rd, vec3(0), d, vec3(0, 1, 0)); float r = length(q.xy); col += vec3(0.85, 0.40, 0.42) * 0.10 * exp(-r * 3.2); col += halo(ro, rd, t, vec3(-1.57, lift(vec2(-1.4, 4.0)) + 0.36, 4.02), 0.12, vec3(0.9, 0.42, 0.10));
  // light bleeding upward in streaks
  float a = atan(q.y, q.x), s = smoothstep(0.55, 0.85, noise2(vec2(a * 16.0 + 4.0 * log(r + 0.05), 3.0))) * smoothstep(0.7, 0.30, r) * smoothstep(0.22, 0.30, r); col += vec3(0.65, 0.30, 0.75) * 0.16 * s; embers(uv, 6.0, 7.0, 0.0030, vec2(0.0, 1.0), vec3(2.0, 0.9, 0.9), 3.0, col, z);
}
