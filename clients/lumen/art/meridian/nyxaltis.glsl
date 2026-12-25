// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Nyxaltis, the Unlit Star: a god with an eclipse for a face gathers the last warm sun between its hands.
//@ focus 0.5 0.33 0.44
//@ exposure 1.0
//@ contrast 0.6
//@ bloom 0.5
//@ lift 0.008 0.006 0.022
#define STEPS 230
#define STEPK 0.72
const vec3 HD = vec3(0.0, 3.62, 0.25), SUN = vec3(0.0, 1.92, 1.42);
void scene() {
  S.ro = vec3(0.0, 0.75, 8.6); S.ta = vec3(0.0, 2.62, 0.0); S.focal = 2.15; S.far = 70.0; S.keyDir = dirAz(-55.0, 48.0); S.keyCol = vec3(0.75, 0.95, 2.3); S.rimDir = dirAz(165.0, 35.0); S.rimCol = vec3(2.6, 1.0, 4.4); S.keySoft = 0.08;
  S.skyCol = vec3(0.045, 0.045, 0.17); S.groundCol = vec3(0.10, 0.03, 0.12); S.ao = 0.32; S.fogCol = vec3(0.020, 0.012, 0.06); S.fog = 0.010; S.lp[0] = SUN; S.lc[0] = vec3(7.5, 3.0, 0.9); S.lr[0] = 0.50; S.lp[1] = HD + vec3(0, 0.0, -1.0); S.lc[1] = vec3(3.0, 1.8, 6.0); S.lr[1] = 0.8; S.lp[2] = vec3(0, 0.3, 2.2); S.lc[2] = vec3(0.4, 0.4, 2.2); S.lr[2] = 0.8;
}
vec3 sky(vec3 rd) {
  vec3 d = normalize(HD - S.ro), q = toLocal(rd, vec3(0), d, vec3(0, 1, 0)); float r = length(q.xy), a = atan(q.y, q.x); vec3 c = vec3(0.005, 0.004, 0.022) + nebula(rd, vec3(0.06, 0.02, 0.20), vec3(0.01, 0.05, 0.18), vec3(0.32, 0.12, 0.45), 101.0) * 0.55 + stars(rd, 0.9); if (q.z < 0.0) return c;
  // corona streamers
  vec2 ca = vec2(cos(a), sin(a)); float st = noise(vec3(ca * 5.0 + 20.0, r * 4.0)) * 0.6 + noise(vec3(ca * 14.0 + 40.0, r * 7.0)) * 0.4; float l = 0.035 + 0.17 * st * st * (0.75 + 0.45 * abs(cos(a * 2.0))); float e = max(r - 0.062, 0.0); c += vec3(0.95, 0.75, 1.65) * (1.0 * exp(-e / l * 1.6) * smoothstep(0.35, 0.75, st + 0.12) + 0.55 * exp(-e * 16.0)); c += vec3(0.55, 0.30, 1.1) * exp(-abs(r - 0.300) * 260.0) * (0.5 + 0.8 * step(0.35, fract(a / TAU * 12.0))) * 0.9; return c;
}
// thin arm of black glass: shoulder, elbow, wrist
float arm(vec3 p, vec3 a, vec3 b, vec3 c, float r) { float d = min(limb(p, a, b, r, r * 0.62), limb(p, b, c, r * 0.70, r * 0.42)); d = min(d, gem(toLocal(p, mix(b, c, 0.35), c - b, vec3(0, 1, 0.1)), vec3(r * 1.05, r * 1.05, length(c - b) * 0.36), a.y * 3.0)); return min(d, cone(toLocal(p, b, vec3(0, 0.1, 1), normalize(b - mix(a, c, 0.5))) - vec3(0, 0.0, 0), r * 0.8, r * 3.6)); }
float claw(vec3 p, vec3 o, vec3 T, vec3 sd, vec3 curl, float s) { p = p - o; float b = length(p) - s * 3.2; if (b > 0.25) return b; vec3 nm = normalize(curl); float d = ellipsoid(toLocal(p, T * 0.35 * s, T, sd), vec3(0.20, 0.44, 0.48) * s); for (int i = 0; i < 5; i++) { float k = float(i) - 2.0; vec3 a = (T * 0.65 + sd * k * 0.17) * s, m = a + (T * (0.95 - 0.06 * k * k) + sd * k * 0.26 + nm * -0.10) * s, e = m + (T * 0.70 + sd * k * 0.06 + nm * 0.95) * s; d = min(d, limb(p, a, m, 0.095 * s, 0.075 * s)); d = min(d, tube(p, m, m + (T * 0.55 + nm * 0.25) * s, e, 0.075 * s, 0.010 * s)); } return min(d, tube(p, (sd * 0.35 + T * 0.1) * s, (sd * 0.95 + T * 0.45 + nm * 0.2) * s, (sd * 0.75 + T * 1.05 + nm * 0.75) * s, 0.10 * s, 0.012 * s)); }
// 0 black glass, 1 robe, 2 eyes, 3 dying sun, 4 head void, 5 gold, 6 starry inside, 7 orbit stones, 8 rim light
vec4 god(vec3 p) {
  vec3 m = vec3(abs(p.x), p.yz); vec4 r; float d;
  // head: a sphere of nothing with a hair of light round it, two slits
  r = O(ball(p - HD, 0.50), 4.0); vec3 e = m - HD - vec3(0.165, 0.02, 0.455); e.xy = rot(0.40) * e.xy; r = U(r, O(ellipsoid(e, vec3(0.115, 0.024, 0.06)), 2.0)); e = p - HD - vec3(0, 0.20, 0.44); r = U(r, O(ellipsoid(e, vec3(0.020, 0.095, 0.06)), 2.0));
  // crown: nine blades
  d = 1e3; for (int i = 0; i < 5; i++) { float k = float(i), an = 0.30 * k + 0.0, L = (i == 0 ? 1.95 : (i == 2 ? 1.50 : 1.12) - 0.10 * k) ; vec3 dr = normalize(vec3(sin(an * 1.15), cos(an * 1.15), -0.22)), a = HD + dr * 0.44 + vec3(0, 0, -0.10); vec3 q = toLocal(m, a, dr, vec3(0, 0, 1)); float t = q.z / L; float w = 0.105 * (1.0 - t) * (0.55 + 0.9 * sat(t * 4.0)); d = min(d, max(abs(q.x) + abs(q.y) * 1.8 - w, max(-q.z, q.z - L)) * 0.55); } r = U(r, O(d, 0.0)); d = max(abs(length((p - HD).xy) - 0.525) - 0.020, abs(p.z - HD.z + 0.10) - 0.05); r = U(r, O(max(d, -(p.y - HD.y + 0.25)), 5.0));
  // neck of shards, mantle of overlapping plates
  d = limb(p, vec3(0, 2.75, 0.0), vec3(0, 3.30, 0.08), 0.34, 0.26); for (int i = 0; i < 5; i++) { float k = float(i); vec3 a = vec3(0.30 + 0.27 * k, 2.90 - 0.035 * k * k + 0.02 * k, 0.05), dr = normalize(vec3(0.55 + 0.16 * k, 0.95 - 0.17 * k, -0.10)); vec3 q = toLocal(m, a, dr, vec3(0, 0, 1)); float L = 0.85 - 0.06 * k, t = q.z / L; d = min(d, max(abs(q.x) + abs(q.y) * 1.3 - 0.20 * (1.0 - t) * min(1.0, 0.5 + t * 3.0), max(-q.z - 0.15, q.z - L)) * 0.55); } d = min(d, gem(m - vec3(0.62, 2.72, 0.05), vec3(0.62, 0.26, 0.42), 3.0)); d = min(d, gem(m - vec3(0.34, 2.36, 0.30), vec3(0.36, 0.34, 0.24), 6.0)); r = U(r, O(d, 0.0));
  // ribs of gold over a window into the sky it swallowed
  r = U(r, O(ellipsoid(p - vec3(0, 1.95, 0.05), vec3(0.40, 0.72, 0.36)), 6.0)); d = 1e3; for (int i = 0; i < 4; i++) { float k = float(i); vec3 a = vec3(0.0, 2.32 - 0.24 * k, 0.50 - 0.04 * k); d = min(d, tube(m, a, a + vec3(0.50 - 0.05 * k, 0.05, 0.04), a + vec3(0.52 - 0.06 * k, -0.17, -0.42), 0.030, 0.018)); } d = min(d, octa((p - vec3(0, 2.52, 0.60)) * vec3(1.5, 0.8, 1.5), 0.14) * 0.6); r = U(r, O(d, 5.0));
  // robe falling into ribbons
  { float s = sat((2.55 - p.y) / 3.2), an = atan(p.x, p.z + 0.1), R = length(p.xz * vec2(1.0, 1.35) + vec2(0, 0.10)); float f = sin(an * 9.0 + 2.0 * sin(s * 4.0)) * 0.6 + 0.35 * sin(an * 19.0 + 3.0 * s); float W = mix(0.66, 1.62, s * s * 0.55 + s * 0.45) * (1.0 + 0.09 * f * smoothstep(0.05, 0.6, s)); float o = abs(R - W + 0.02) - 0.02; float open = 0.62 - 0.38 * smoothstep(0.1, 0.9, s); o = max(o, (open - abs(an)) * R); o = max(o, p.y - 2.62); o = max(o, -1.0 + 0.7 * abs(fract(an * 1.75) * 2.0 - 1.0) - p.y); r = U(r, O(o * 0.5, 1.0)); }
  // upper arms spread wide, lower arms hold the sun
  vec3 a = vec3(1.18, 2.72, 0.0), b = vec3(1.98, 2.52, 0.30), c = vec3(2.10, 3.42, 0.85); r = U(r, O(arm(m, a, b, c, 0.145), 0.0)); r = U(r, O(claw(m, c, normalize(vec3(0.10, 1.0, 0.15)), normalize(vec3(-1.0, 0.1, 0.25)), vec3(-0.35, 0.0, 1.0), 0.30), 0.0)); r = U(r, O(min(torus(toLocal(m, mix(b, c, 0.82), vec3(0.1, 0.1, 1), c - b), 0.105, 0.028), torus(toLocal(m, mix(a, b, 0.55), vec3(0.1, 0.1, 1), b - a), 0.150, 0.028)), 5.0));
  a = vec3(0.86, 2.36, 0.15); b = vec3(1.30, 1.42, 0.55); c = vec3(0.66, 1.52, 1.35); r = U(r, O(arm(m, a, b, c, 0.125), 0.0)); r = U(r, O(claw(m, c, normalize(vec3(-0.85, 0.42, 0.10)), normalize(vec3(0.35, 0.80, 0.35)), vec3(0.05, 0.75, 0.05), 0.24), 0.0)); r = U(r, O(torus(toLocal(m, mix(b, c, 0.80), vec3(0.1, 0.3, 1), c - b), 0.088, 0.024), 5.0));
  r = U(r, O(ball(p - SUN, 0.215) - 0.012 * noise(p * 14.0), 3.0)); return r;
}
vec4 map(vec3 p) {
  float bd = box(p - vec3(0, 2.1, 0.45), vec3(2.65, 3.3, 1.75), 0.0); vec4 r = bd > 0.5 ? O(bd, 0.0) : god(p);
  // broken orbit of stones
  vec3 q = toLocal(p, vec3(0, 1.10, 0), vec3(0, 0, 1), normalize(vec3(0.16, 1, 0.22))); float R = length(q.xz); if (abs(R - 3.0) < 0.9 && abs(q.y) < 0.8) { float id; vec2 k = polar(q.xz, 30.0, id); vec3 h = hash33(vec3(id + 40.0, 3, 8) + 0.5); r = U(r, O(gem(vec3(k.x - 2.85 - 0.45 * h.x, q.y - 0.25 * (h.y - 0.5), k.y), vec3(0.12, 0.10, 0.16) * (0.45 + 1.1 * h.z), h.x * 9.0) * 0.8, 7.0)); r.x = min(r.x, 0.16 + max(0.0, 0.0)); } else r.x = min(r.x, max(max(abs(R - 3.0) - 0.75, abs(q.y) - 0.65), 0.12)); return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 4.0 || id == 6.0) return 0.0; if (id == 1.0) return 0.02 * fbm(p * vec3(5.0, 1.6, 5.0), 4); return 0.012 * fbm(p * 7.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  vec3 v = normalize(S.ro - p); float fr = pow(1.0 - sat(dot(n, v)), 2.0); if (id == 0.0) { Mat m = mat(vec3(0.055, 0.045, 0.12), 0.18); m.metal = 0.65; m.wear = 1.0; m.emi = vec3(0.16, 0.06, 0.42) * fr * 0.8; return m; }
  if (id == 1.0) { Mat m = mCloth(p, mix(vec3(0.050, 0.030, 0.13), vec3(0.020, 0.016, 0.07), smoothstep(2.4, 0.0, p.y))); m.sheen = 1.1; vec3 q = p * 6.0, c = floor(q), h = hash33(c + 0.5); m.emi = mix(vec3(0.5, 0.7, 1.3), vec3(1.3, 0.8, 0.5), h.y) * 1.5 * step(0.80, h.x) * smoothstep(0.10, 0.03, length(fract(q) - 0.3 - 0.4 * hash33(c + 9.5))) + vec3(0.20, 0.06, 0.45) * 0.35 * smoothstep(0.5, 0.75, fbm(p * 1.6, 4)); return m; }
  if (id == 2.0) return mNeon(vec3(0.95, 0.90, 1.0), 3.8); if (id == 3.0) { float f = fbm(warp(p, 5.0, 0.12) * 9.0, 5); Mat m = mNeon(mix(vec3(1.0, 0.20, 0.03), vec3(1.0, 0.72, 0.28), smoothstep(0.38, 0.62, f)), 3.6); m.emi *= 0.35 + smoothstep(0.30, 0.6, f); return m; }
  if (id == 4.0) { Mat m = mat(vec3(0.0), 1.0); m.metal = 1.0; m.bump = 0.0; m.emi = vec3(1.2, 0.95, 2.0) * 2.2 * pow(1.0 - sat(dot(n, v)), 9.0); m.ink = 0.0; return m; } if (id == 5.0) return mGold(p); if (id == 6.0) { vec3 rr = refract(-v, n, 0.8); Mat m = mat(vec3(0.0), 0.3); m.emi = nebula(rr, vec3(0.40, 0.10, 0.60), vec3(0.08, 0.22, 0.75), vec3(1.0, 0.55, 0.8), 7.0) * 1.1 + stars(rr * 0.5, 1.0) * 1.6; m.ink = 0.4; return m; } return mCrystal(vec3(0.04, 0.02, 0.11), vec3(0.34, 0.22, 0.62));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, SUN, 0.42, vec3(0.62, 0.22, 0.05)); // threads of light drawn from the sun up into the dark face
  for (int i = 0; i < 3; i++) { float f = float(i) - 1.0; float s = (1.1 - ro.z) / rd.z; vec3 h = ro + rd * s; float y = sat((h.y - 2.1) / 0.95); float x = h.x - f * 0.10 * sin(y * PI) - 0.05 * sin(y * 9.0 + f * 2.0) * (1.0 - y); if (h.y > 2.05 && h.y < 3.05) col += mix(vec3(1.5, 0.55, 0.12), vec3(0.6, 0.45, 1.4), y) * 0.55 * smoothstep(0.016, 0.0, abs(x)) * smoothstep(1.0, 0.6, y) * smoothstep(0.0, 0.12, y); }
  embers(uv, 6.0, 5.0, 0.0032, vec2(0.0, 1.0), vec3(2.2, 0.9, 0.35), 5.0, col, z); embers(uv, 8.0, 4.0, 0.0026, vec2(0.3, 1.0), vec3(0.8, 0.6, 2.2), 4.0, col, z);
}
