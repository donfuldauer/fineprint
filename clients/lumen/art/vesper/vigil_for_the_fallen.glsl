// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Vigil for the Fallen: one knight keeps the candles burning, and two old friends come back to thank him.
//@ focus 0.5 0.38 0.44
//@ exposure 1.0
//@ contrast 0.5
//@ gain 0.97 0.97 1.0
//@ lift 0.012 0.014 0.036
//@ inkCol 0.03 0.03 0.10
#define STEPS 200
#define STEPK 0.75

const vec3 SW = vec3(0.12, 0.70, -0.6);
void scene() {
  S.ro = vec3(0.0, 1.12, 6.6); S.ta = vec3(0.0, 1.42, -0.6); S.focal = 2.60; S.far = 70.0;
  S.keyDir = normalize(vec3(0.30, 0.65, -0.60)); S.keyCol = vec3(0.75, 1.05, 1.9); S.keySoft = 0.12; S.rimDir = normalize(vec3(-0.45, 0.45, -0.8)); S.rimCol = vec3(0.7, 1.15, 2.3);
  S.skyCol = vec3(0.040, 0.065, 0.145); S.groundCol = vec3(0.10, 0.045, 0.015); S.ao = 0.22; S.fogCol = vec3(0.022, 0.040, 0.098); S.fog = 0.042; S.fogY = 0.25; S.fogTop = 0.8;
  S.lp[0] = vec3(0.0, 0.85, 0.45); S.lc[0] = vec3(4.2, 2.0, 0.55); S.lr[0] = 0.75; S.lp[1] = vec3(-1.3, 0.55, 1.2); S.lc[1] = S.lc[0] * 0.8; S.lr[1] = 0.6; S.lp[2] = vec3(1.3, 0.55, 1.2); S.lc[2] = S.lc[0] * 0.8; S.lr[2] = 0.6; S.lp[3] = vec3(0.0, 2.1, -1.8); S.lc[3] = vec3(0.6, 1.4, 3.2); S.lr[3] = 0.6;
}
vec3 sky(vec3 rd) { vec3 c = skyGrad(rd, vec3(0.006, 0.012, 0.045), vec3(0.055, 0.115, 0.23), vec3(0.02, 0.03, 0.08), 0.42) + stars(rd, 0.8) * smoothstep(0.08, 0.35, rd.y); vec3 n = nebula(rd, vec3(0.02, 0.05, 0.13), vec3(0.05, 0.03, 0.12), vec3(0.10, 0.20, 0.34), 3.0); return c + n * 0.55 * smoothstep(0.0, 0.4, rd.y); }
float hill(vec2 q) { return 0.62 * exp(-0.55 * dot(q - vec2(0, -0.6), q - vec2(0, -0.6)) * vec2(1.0).x) - 0.02 * max(q.y, 0.0) + 0.10 * fbm2(q * 1.2, 3) - 0.05; }
bool lit(vec2 c, out vec2 o, out float h) { vec2 k = hash22(c + 0.5); o = (c + 0.22 + 0.56 * k) * 0.34; h = 0.07 + 0.15 * fract(k.x * 7.7); float path = abs(o.x) - 0.22 - 0.05 * o.y; return k.y > 0.30 && path > 0.0 && length(o - vec2(0, -0.6)) > 0.34 && o.y > -2.4 && o.y < 4.2 && length((o - vec2(-0.5, 1.75)) * vec2(1.0, 0.8)) > 0.52 && abs(o.x) < 2.6; }
// 0 earth, 1 wax, 2 flame, 3 steel, 4 gold, 5 cloak, 6 stone, 7 trees, 8 leather
vec4 map(vec3 p) {
  float g = hill(p.xz); vec4 r = O((p.y - g) * 0.75, 0.0);
  if (p.y - g < 0.45) { vec2 b = floor(p.xz / 0.34); for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) { vec2 o; float h; if (!lit(b + vec2(i, j), o, h)) continue; vec3 q = vec3(p.x - o.x, p.y - hill(o), p.z - o.y); float d = cyl(q - vec3(0, h * 0.5, 0), 0.030, h * 0.5, 0.005); d = smin(d, ellipsoid(q, vec3(0.060, 0.022, 0.060)), 0.02); r = U(r, O(d * 0.9, 1.0)); vec3 f = q - vec3(0, h + 0.038, 0); r = U(r, O((length(vec3(f.x, f.y * 0.42, f.z)) - 0.0165 * sqrt(sat(1.0 - f.y / 0.06 * 0.7))) * 0.8, 2.0)); } } else r.x = min(r.x, p.y - g - 0.32);
  // the grave: a greatsword, a helm on its pommel, a shield
  { vec3 q = (p - SW) / 1.25; if (length(q - vec3(0, 0.7, 0)) < 1.1) { vec2 a = sword(q, vec3(0, 1.10, 0), vec3(0.03, -1, 0.02), vec3(1, 0, 0), 1.15, 0.062); r = U(r, O(a.x * 1.25, a.y == 0.0 ? 3.0 : a.y == 1.0 ? 4.0 : 8.0)); vec3 h = toLocal(q, vec3(-0.01, 1.30, 0.04), vec3(-0.18, -0.10, 1), vec3(0.10, 1, 0)) / 0.150; r = U(r, O(helm(h, 0.55) * 0.150 * 1.25, 3.0)); a = shield(q, vec3(0.22, 0.24, 0.16), normalize(vec3(0.25, 0.45, 1)), 0.27); r = U(r, O(a.x * 1.25, a.y == 0.0 ? 5.0 : 4.0)); r = U(r, O(cape(q, vec3(0.04, 1.00, 0.0), 0.04, 0.10, 0.50, vec3(0.40, 0.10, -0.12), 1.0, 1.0) * 1.25, 5.0)); } else r.x = min(r.x, (length(q - vec3(0, 0.7, 0)) ) * 1.25 - 0.95 * 1.25); }
  // the vigil keeper kneels with his back to us
  { vec3 k = p - vec3(-0.50, hill(vec2(-0.5, 1.75)) - 0.16, 1.75); k.xz = rot(PI - 0.45) * k.xz; k /= 0.88; float bd = box(k - vec3(0, 0.68, 0.0), vec3(0.62, 0.78, 0.72), 0.0); if (bd > 0.2) r = U(r, O(bd * 0.88, 5.0)); else { Fig f = figStand(); f.w = 1.1; float dy = -0.44; f.hip.y += dy; f.chest = vec3(0, 0.86, 0.06); f.neck = vec3(0, 1.05, 0.10); f.head = vec3(0, 1.17, 0.19); f.face = vec3(0, -0.60, 1); f.shL = vec3(0.21, 0.99, 0.07); f.shR = f.shL * vec3(-1, 1, 1); f.elL = vec3(0.27, 0.75, 0.24); f.elR = f.elL * vec3(-1, 1, 1); f.haL = vec3(0.05, 0.84, 0.42); f.haR = f.haL * vec3(-1, 1, 1); f.hpL.y += dy; f.hpR.y += dy; f.knL = vec3(0.15, 0.50, 0.42); f.ftL = vec3(0.16, 0.05, 0.36); f.knR = vec3(-0.15, 0.07, 0.28); f.ftR = vec3(-0.16, 0.06, -0.22); vec2 a = figPlate(k, f); r = U(r, O(a.x * 0.88, a.y < 0.5 ? 3.0 : 4.0)); r = U(r, O(figBody(k, f) * 0.88, 8.0)); vec3 h = toLocal(k, f.head, f.face, vec3(0, 1, 0)) / 0.125; r = U(r, O(helm(h, 0.35) * 0.125 * 0.88, 3.0)); r = U(r, O(cape(k, vec3(0, 1.03, -0.10), 0.22, 0.46, 1.02, vec3(0.05, 0, -0.34), 1.5, 2.0) * 0.88, 5.0)); } }
  // crosses and bare trees on the ridge
  if (p.z < -1.4) { for (int i = 0; i < 6; i++) { float k = float(i), s = i % 2 == 0 ? -1.0 : 1.0; vec3 o = vec3(s * (1.35 + 0.45 * k), 0.0, -2.2 - 0.8 * k); vec3 q = p - o; q.y -= hill(o.xz); q.xy = rot(s * 0.10 * sin(k * 5.0)) * q.xy; float d = min(box(q - vec3(0, 0.45, 0), vec3(0.055, 0.62, 0.05), 0.01), box(q - vec3(0, 0.74, 0), vec3(0.24, 0.055, 0.05), 0.01)); r = U(r, O(d, 6.0)); } for (int i = 0; i < 2; i++) { float s = i == 0 ? -1.0 : 1.0; vec3 q = p - vec3(s * 2.75, -0.1, -4.6 - 1.2 * float(i)); if (length(q - vec3(0, 2.0, 0)) < 3.0) { vec3 w = warp(q, 1.1, 0.14); float d = gnarl(w, vec3(0), vec3(-s * 0.35, 0.9, 0), vec3(s * 0.05, 1.8, 0), 0.26, 0.15); w -= vec3(s * 0.05, 1.7, 0); w.xy = rot(s * 0.18) * w.xy; d = min(d, branches(w, 0.82, 0.125, 0.58, 6)); r = U(r, O(d, 7.0)); } else r.x = min(r.x, length(q - vec3(0, 2.0, 0)) - 2.6); } } else r.x = min(r.x, p.z + 1.7);
  return r;
}
// the two who came back, as light. Local figure space, x distance.
float ghost(vec3 q, int i) {
  Fig f = figStand(); f.w = i == 0 ? 1.12 : 0.92; if (i == 0) { f.haL = vec3(0.12, 1.16, 0.26); f.elL = vec3(0.36, 1.10, 0.06); f.haR = vec3(-0.12, 1.12, 0.27); f.elR = vec3(-0.36, 1.08, 0.06); f.face = vec3(0.35, -0.30, 1); } else { f.haR = vec3(-0.02, 1.30, 0.22); f.elR = vec3(-0.33, 1.14, 0.12); f.haL = vec3(0.36, 0.90, 0.10); f.face = vec3(-0.40, -0.30, 1); }
  float d = figPlate(q, f).x; d = min(d, figBody(q, f)); vec3 h = toLocal(q, f.head, f.face, vec3(0, 1, 0)) / 0.125; if (i == 0) d = min(d, helm(h, 0.40) * 0.125); else { d = min(d, hood(h) * 0.125); d = min(d, face(h) * 0.125); } d = min(d, cape(q, vec3(0, 1.47, -0.13), 0.22, 0.50, 1.50, vec3(i == 0 ? -0.25 : 0.25, 0, -0.25), 1.3, float(i))); return d; }
vec3 GS(vec3 p, int i) { float s = i == 0 ? -1.0 : 1.0; p -= vec3(s * 0.86 + 0.08, 0.80, -1.5); p.xz = rot(s * 0.32) * p.xz; return p / 1.08; }
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.05 * fbm(p * 7.0, 5); if (id == 6.0) return 0.02 * fbm(p * 8.0, 4); if (id == 7.0) return 0.04 * ridged(p * vec3(7, 2, 7), 4); if (id == 3.0) return 0.003 * fbm(p * 30.0, 4); if (id == 5.0) return 0.004 * strands(p, vec3(0, 1, 0), 50.0); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = mat(mix(vec3(0.050, 0.045, 0.050), vec3(0.045, 0.065, 0.045), fbm(p * 4.0, 4)), 0.95); vec2 b = floor(p.xz / 0.34); float e = 0.0; for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) { vec2 o; float h; if (lit(b + vec2(i, j), o, h)) { vec2 q = p.xz - o; e += 0.012 / (dot(q, q) + 0.018 + 0.6 * h * h) * smoothstep(0.34, 0.1, length(q)); } } m.emi = vec3(0.62, 0.25, 0.055) * e * (0.6 + 0.8 * fbm(p * 9.0, 3)); return m; }
  if (id == 1.0) { Mat m = mat(vec3(0.85, 0.72, 0.55), 0.5); m.sss = 1.0; float t = sat((p.y - hill(p.xz)) / 0.16); m.emi = vec3(1.0, 0.42, 0.10) * t * t; return m; } if (id == 2.0) return mNeon(vec3(1.0, 0.64, 0.22), 4.4); if (id == 3.0) return mSteel(p, vec3(0.48, 0.50, 0.57)); if (id == 4.0) return mGold(p); if (id == 5.0) { Mat m = mCloth(p, vec3(0.22, 0.030, 0.060)); return m; }
  if (id == 6.0) return mStone(p, vec3(0.13, 0.14, 0.17), 2.0); if (id == 7.0) return mBark(p, vec3(0.045, 0.045, 0.065)); return mCloth(p, vec3(0.09, 0.05, 0.04));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  for (int i = 0; i < 2; i++) { vec3 o = GS(ro, i), e = GS(ro + rd, i) - o; float L = length(e); e /= L; float T = 5.4, m = 1e3; bool hit = false; for (int s = 0; s < 80; s++) { float d = ghost(o + e * T, i); m = min(m, d); if (d < 0.003) { hit = true; break; } T += d * 0.8; if (T > 11.0) break; }
    vec3 q = o + e * T; float y = (o + e * min(T, 7.4)).y, fade = smoothstep(-0.05, 0.75, y); if (hit && T / L < t) { vec2 h = vec2(0.006, 0); vec3 n = normalize(vec3(ghost(q + h.xyy, i) - ghost(q - h.xyy, i), ghost(q + h.yxy, i) - ghost(q - h.yxy, i), ghost(q + h.yyx, i) - ghost(q - h.yyx, i))); float f = 1.0 - sat(dot(n, -e)), w = fbm(q * vec3(5.0, 2.0, 5.0), 4); vec3 c = vec3(0.020, 0.075, 0.17) * (0.6 + 0.9 * w) + vec3(0.16, 0.46, 0.95) * pow(f, 1.8) + vec3(0.7, 1.35, 1.9) * pow(f, 5.0) + vec3(0.06, 0.16, 0.32) * sat(n.y); col = mix(col, c, 0.88 * fade * (0.75 + 0.35 * w)); } else if (T / L < t || !hit) col += vec3(0.05, 0.15, 0.34) * exp(-m * 11.0) * fade * step(6.8, t); }
  { float y = 0.0; for (int i = 0; i < 2; i++) { vec3 o = i == 0 ? vec3(-0.78, 1.6, -1.6) : vec3(0.78, 1.6, -1.6); col += halo(ro, rd, t, o, 0.75, vec3(0.020, 0.055, 0.12)); } }
  col += halo(ro, rd, t, vec3(0, 0.75, 0.2), 0.9, vec3(0.075, 0.032, 0.008)); for (int i = 0; i < 9; i++) { float f = float(i); vec2 c = vec2(-0.62 + 1.24 * hash1(f + 40.0), -0.92 + 0.16 * hash1(f + 51.0)); float R = 0.05 + 0.05 * hash1(f + 63.0), l = length(uv - c); col += vec3(0.62, 0.26, 0.07) * smoothstep(R, R * 0.84, l) * (0.35 + 0.5 * smoothstep(R * 0.6, R, l)) * 0.55; }
  embers(uv, 5.0, 4.0, 0.0040, vec2(0.05, 1.0), vec3(1.9, 0.9, 0.28), 3.0, col, z); embers(uv, 15.0, 3.6, 0.0036, vec2(-0.05, 1.0), vec3(0.4, 0.9, 1.7), 4.0, col, z);
}
