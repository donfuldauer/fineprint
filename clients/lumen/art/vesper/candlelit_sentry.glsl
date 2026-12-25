// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Candlelit Sentry: a knight so long at his post that the chapel candles have moved in.
//@ focus 0.5 0.34 0.40
//@ exposure 0.95
//@ contrast 0.5
//@ inkCol 0.08 0.04 0.09
#define STEPS 190
#define STEPK 0.8

void scene() {
  S.ro = vec3(0.02, 1.16, 3.7); S.ta = vec3(0.0, 1.34, 0.0); S.focal = 3.35; S.far = 40.0;
  S.keyDir = normalize(vec3(-0.45, 0.85, 0.35)); S.keyCol = vec3(2.3, 1.35, 0.65); S.keySoft = 0.16; S.rimDir = normalize(vec3(0.70, 0.35, -0.65)); S.rimCol = vec3(0.75, 1.05, 2.7);
  S.skyCol = vec3(0.095, 0.075, 0.115); S.groundCol = vec3(0.05, 0.025, 0.02); S.ao = 0.13; S.fogCol = vec3(0.016, 0.014, 0.032); S.fog = 0.050;
  S.lp[0] = vec3(-0.30, 1.86, 0.18); S.lc[0] = vec3(5.0, 2.5, 0.75); S.lr[0] = 0.24; S.lp[1] = vec3(0.32, 1.86, 0.18); S.lc[1] = S.lc[0]; S.lr[1] = 0.24; S.lp[2] = vec3(0.0, 2.10, 0.16); S.lc[2] = S.lc[0]; S.lr[2] = 0.26; S.lp[3] = vec3(0, 1.3, -2.2); S.lc[3] = vec3(0.5, 0.8, 2.2); S.lr[3] = 0.9;
}
vec3 sky(vec3 rd) { return vec3(0.02, 0.022, 0.05) + vec3(0.10, 0.06, 0.03) * sat(rd.y); }
Fig pose() { Fig f = figStand(); f.w = 1.12; f.shL = vec3(0.23, 1.45, 0); f.shR = vec3(-0.23, 1.45, 0); f.head = vec3(0.0, 1.70, 0.05); f.neck = vec3(0, 1.52, 0.01); f.face = vec3(-0.22, -0.10, 1); f.haL = vec3(0.10, 1.06, 0.32); f.elL = vec3(0.37, 1.10, 0.10); f.haR = vec3(-0.10, 0.98, 0.32); f.elR = vec3(-0.37, 1.08, 0.08); return f; }
const vec4 C[12] = vec4[12](vec4(-0.215, 1.595, 0.035, 0.145), vec4(-0.290, 1.580, 0.045, 0.095), vec4(-0.335, 1.545, -0.02, 0.165), vec4(-0.255, 1.60, -0.06, 0.215), vec4(0.215, 1.595, 0.035, 0.105), vec4(0.290, 1.580, 0.045, 0.165), vec4(0.340, 1.545, -0.02, 0.105), vec4(0.260, 1.60, -0.06, 0.235), vec4(0.0, 1.835, 0.07, 0.165), vec4(-0.065, 1.825, 0.045, 0.105), vec4(0.068, 1.825, 0.045, 0.120), vec4(0.02, 1.83, -0.02, 0.215));
// 0 stone, 1 steel, 2 gold, 3 wax, 4 flame, 5 cloth, 6 glass window, 7 dark, 8 blade
vec4 map(vec3 p) {
  vec4 r = O(p.y, 0.0); vec3 m = vec3(abs(p.x), p.yz);
  // corridor of clustered piers with a rose window at the end
  { float zz = rep(p.z + 2.2, 2.4); vec3 q = vec3(m.x - 1.32, p.y, p.z < 0.6 ? zz : p.z - 0.2); float d = length(q.xz) - 0.20; d = min(d, length(vec2(abs(q.x) - 0.17, abs(q.z) - 0.17)) - 0.075); d = min(d, max(length(vec2(length(vec2(p.x, p.y - 2.05)) - 1.32, q.z)) - 0.13, 2.05 - p.y)); d = min(d, 1.75 - m.x); r = U(r, O(d * 0.9, 0.0)); d = p.z + 8.0; float R = length(p.xy - vec2(0, 2.28)); r = U(r, O(max(d, -(1.05 - R) * -1.0 * 1.0 - 9.0), R < 1.0 ? 6.0 : 0.0)); r = U(r, O(length(vec2(R - 1.03, p.z + 7.95)) - 0.09, 0.0)); float id; vec2 k = polar(p.xy - vec2(0, 2.28), 12.0, id); r = U(r, O(max(max(abs(k.y) - 0.020, abs(p.z + 7.95) - 0.05), max(k.x - 1.0, 0.28 - k.x)), 0.0)); r = U(r, O(length(vec2(length(k - vec2(0.78, 0)) - 0.17, p.z + 7.95)) - 0.025, 0.0)); r = U(r, O(length(vec2(R - 0.28, p.z + 7.95)) - 0.035, 0.0)); }
  float bd = box(p - vec3(0, 1.15, 0.05), vec3(0.62, 1.15, 0.60), 0.0); if (bd > 0.2) r = U(r, O(bd, 1.0)); else {
    Fig f = pose(); vec2 a = figPlate(p, f); r = U(r, O(a.x, a.y < 0.5 ? 1.0 : 2.0)); r = U(r, O(figBody(p, f), 7.0)); vec3 h = toLocal(p, f.head, f.face, vec3(0, 1, 0)) / 0.138; r = U(r, O(helm(h, 0.0) * 0.138, 1.0)); r = U(r, O(max(ellipsoid(vec3(abs(h.x), h.yz) - vec3(0.36, 0.10, 0.72), vec3(0.26, 0.045, 0.10)), -9.0) * 0.138, 4.0)); r = U(r, O(max(abs(length((h - vec3(0, 0.62, 0)).xz) - 0.93) - 0.05, abs(h.y - 0.62 - 0.10 * cos(atan(h.x, h.z) * 9.0)) - 0.12) * 0.138 * 0.7, 2.0));
    float d = robe(p, vec3(0, 1.06, 0), vec3(0, 0.1, 0), 0.17, 0.33, 1.0, 0.0, 2.0); r = U(r, O(d, 5.0)); r = U(r, O(cape(p, vec3(0, 1.50, -0.15), 0.27, 0.62, 1.45, vec3(0.05, 0, -0.25), 1.2, 1.0), 5.0));
    // chain of office
    { float an = atan(p.x, p.z + 0.02); float y = 1.40 - 0.13 * cos(an) ; float R = length(vec3(p.x, 0, p.z + 0.02)); float s = rep(an, 0.16); d = length(vec2(length(vec2(s * R, p.y - y)) - 0.017, R - 0.200 - 0.005 * cos(an))) - 0.006; r = U(r, O(d * 0.6, 2.0)); }
    // greatsword planted before him
    a = sword(p, vec3(0.0, 1.02, 0.34), vec3(0, -1, 0), vec3(1, 0, 0), 1.05, 0.050); r = U(r, O(a.x, a.y == 0.0 ? 8.0 : 2.0));
    // the candles, and the wax they have wept over the years
    for (int i = 0; i < 12; i++) { vec4 c = C[i]; vec3 q = p - c.xyz; if (length(q - vec3(0, 0.05, 0.02)) > 0.36) { r.x = min(r.x, length(q - vec3(0, 0.05, 0.02)) - 0.28); continue; } float R = 0.021 + 0.006 * hash1(float(i) + 3.0); float d = cyl(q - vec3(0, c.w * 0.5 - 0.01, 0), R, c.w * 0.5 + 0.01, 0.005); d = smin(d, ellipsoid(q, vec3(0.050, 0.020, 0.050)), 0.02); for (int j = 0; j < 4; j++) { float g = float(j) * 1.7 + float(i); vec2 e = vec2(cos(g), sin(g)) * R * 0.95; float L = 0.05 + 0.11 * hash1(g * 9.0 + 2.0); d = smin(d, limb(q, vec3(e.x, c.w - 0.005, e.y), vec3(e.x * 1.1, c.w - L, e.y * 1.1), 0.0055, 0.010), 0.006); } r = U(r, O(d, 3.0)); vec3 e = q - vec3(0.004 * sin(float(i) * 3.0), c.w + 0.034, 0); e.x -= 0.35 * sat(e.y) * sin(float(i) * 2.0); float y = e.y / 0.036; d = length(vec3(e.x, e.y * 0.42, e.z)) - 0.0135 * sqrt(sat(1.0 - y * 0.75)) ; r = U(r, O(d * 0.8, 4.0)); }
    for (int i = 0; i < 12; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 o = vec3(s * (0.20 + 0.165 * hash1(k + 3.0)), 1.58, 0.05 + 0.07 * hash1(k + 9.0)); float x = abs(o.x) - 0.23; o.y = 1.565 - 1.5 * x * x; float L = 0.05 + 0.11 * hash1(k + 21.0); vec3 e = vec3(o.x + s * 0.03, o.y - L, o.z + 0.055); d = limb(p, o, e, 0.009, 0.008); d = min(d, ball(p - e, 0.0125)); r = SU(r, O(d, 3.0), 0.008); }
  }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.02 * fbm(p * 6.0, 5) + 0.008 * bricks(vec2(p.z + p.x, p.y) * 3.0).x * step(1.6, abs(p.x)); if (id == 1.0) return 0.003 * fbm(p * 34.0, 4) + 0.003 * smoothstep(0.5, 0.8, ridged(p * 6.0, 3)); if (id == 5.0) return 0.004 * strands(p, vec3(0, 1, 0), 60.0); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) return mStone(p, vec3(0.17, 0.155, 0.17), 2.5); if (id == 1.0) { Mat m = mSteel(p, vec3(0.42, 0.40, 0.42)); m.rough = 0.36; return m; } if (id == 2.0) return mGold(p); if (id == 3.0) { Mat m = mat(vec3(0.88, 0.76, 0.56), 0.45); m.sss = 1.0; float g = 0.0; for (int i = 0; i < 12; i++) { vec3 q = p - C[i].xyz - vec3(0, C[i].w, 0); g += exp(-dot(q, q) * 900.0); } m.emi = vec3(1.5, 0.62, 0.14) * sat(g); return m; }
  if (id == 4.0) return mNeon(vec3(1.0, 0.66, 0.24), 4.2); if (id == 5.0) return mCloth(p, vec3(0.20, 0.022, 0.050)); if (id == 7.0) return mat(vec3(0.02), 0.9); if (id == 8.0) return mSteel(p, vec3(0.72, 0.74, 0.80));
  vec2 u = p.xy - vec2(0, 2.28); vec3 v = voronoi2(u * 5.5 + 3.0); vec3 c = v.z < 0.3 ? vec3(0.12, 0.25, 1.0) : v.z < 0.55 ? vec3(0.42, 0.14, 0.85) : v.z < 0.8 ? vec3(0.15, 0.55, 1.0) : vec3(0.85, 0.18, 0.40); Mat m = mNeon(c, 0.85 * smoothstep(0.02, 0.08, v.y) * (1.25 - 0.6 * length(u))); return m;
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  for (int i = 0; i < 12; i++) col += halo(ro, rd, t + 0.1, C[i].xyz + vec3(0, C[i].w + 0.03, 0), 0.085, vec3(0.17, 0.075, 0.020)); col += halo(ro, rd, t, vec3(0, 1.9, -7.4), 1.8, vec3(0.022, 0.030, 0.100)); embers(uv, 3.0, 4.0, 0.0036, vec2(0.1, 1.0), vec3(1.7, 0.8, 0.25), 2.4, col, z);
}
