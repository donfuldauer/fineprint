// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Voidglass Stalker: something black steps out of a broken mirror with poison-bright blades.
//@ focus 0.5 0.38 0.40
//@ exposure 1.0
//@ contrast 0.5
#define STEPS 200
#define STEPK 0.78
#define BOUNCES 2
void scene() {
  S.ro = vec3(0.35, 0.52, 4.7); S.ta = vec3(0.0, 1.12, 0.0); S.focal = 2.45; S.roll = 0.05; S.far = 50.0; S.keyDir = dirAz(-70.0, 35.0); S.keyCol = vec3(1.1, 0.8, 2.4); S.rimDir = dirAz(165.0, 25.0); S.rimCol = vec3(3.4, 0.9, 4.2);
  S.skyCol = vec3(0.06, 0.045, 0.16); S.groundCol = vec3(0.03, 0.08, 0.06); S.ao = 0.16; S.fogCol = vec3(0.03, 0.012, 0.06); S.fog = 0.03; S.lp[0] = vec3(-0.62, 0.95, 0.75); S.lc[0] = vec3(0.9, 4.0, 0.9); S.lr[0] = 0.28; S.lp[1] = vec3(0.68, 1.30, 0.55); S.lc[1] = S.lc[0]; S.lr[1] = 0.26; S.lp[2] = vec3(0.0, 1.6, -1.2); S.lc[2] = vec3(3.0, 0.8, 4.5); S.lr[2] = 0.6;
}
vec3 sky(vec3 rd) { return vec3(0.006, 0.004, 0.018) + nebula(rd, vec3(0.07, 0.02, 0.15), vec3(0.015, 0.03, 0.12), vec3(0.22, 0.05, 0.28), 14.0) * 0.45 + stars(rd, 0.8); }
Fig pose() {
  Fig f = figStand(); f.hip = vec3(0.02, 0.80, -0.05); f.chest = vec3(-0.02, 1.10, 0.10); f.neck = vec3(-0.03, 1.26, 0.20); f.head = vec3(-0.03, 1.38, 0.30); f.face = normalize(vec3(0.10, -0.22, 1)); f.shL = vec3(0.19, 1.22, 0.14); f.elL = vec3(0.46, 1.10, 0.06); f.haL = vec3(0.46, 1.16, 0.38); f.shR = vec3(-0.23, 1.20, 0.14); f.elR = vec3(-0.46, 0.98, 0.10); f.haR = vec3(-0.34, 0.80, 0.44);
  f.hpL = vec3(0.11, 0.77, -0.04); f.hpR = vec3(-0.08, 0.77, -0.04); f.knL = vec3(0.32, 0.58, 0.32); f.ftL = vec3(0.36, 0.06, 0.18); f.knR = vec3(-0.34, 0.44, -0.12); f.ftR = vec3(-0.52, 0.06, -0.48); f.w = 0.90; return f;
}
float blade(vec3 p, vec3 a, vec3 dir, vec3 e, float L) { vec3 q = toLocal(p, a, dir, e); q.y += 0.32 * q.z * q.z; float t = sat(q.z / L); return max(abs(q.x) * 2.6 + abs(q.y) - 0.055 * (1.0 - t * t) - 0.004, max(-q.z + 0.04, q.z - L)) * 0.34; }
// 0 floor, 1 black glass, 2 cloth, 3 slit, 4 blade, 5 mirror, 6 mirror rim, 7 loose shards, 8 blade edge
vec4 map(vec3 p) {
  vec4 r = O(p.y, 0.0); vec3 m = p - vec3(0.05, 0.0, -1.25); m.xy = rot(0.05) * m.xy;
  // mirror: tall broken slab, light pouring through
  float o = max(max(abs(m.x) * 0.92 + max(m.y - 2.35, 0.0) * 0.62 - 0.98 + 0.08 * sin(m.y * 2.7), m.y - 3.55 + 0.9 * m.x), -m.y); r = U(r, O(max(o, abs(m.z) - 0.03) * 0.8, 5.0)); float rim = max(abs(o - 0.05) - 0.055 - 0.03 * hash2(vec2(floor(m.y * 3.0), sign(m.x))), abs(m.z) - 0.10 - 0.05 * noise(m * 4.0)); r = U(r, O(rim * 0.7, 6.0));
  vec3 g = p - vec3(0, 0.95, 0.05); if (length(g) > 1.55) r.x = min(r.x, length(g) - 1.35); else {
    Fig f = pose(); float b = figBody(p, f); vec3 h = toLocal(p, f.head, f.face, vec3(-0.12, 1, 0)) / 0.125; r = U(r, O(b, 2.0));
    float d = ellipsoid(h - vec3(0, 0.0, 0.05), vec3(0.78, 1.10, 0.95)); d = max(d, gem(h - vec3(0, 0.0, 0.1), vec3(0.95, 1.30, 1.10), 3.0)); r = U(r, O(d * 0.125, 1.0)); r = U(r, O(max(abs(d - 0.0) - 0.05, max(abs(h.y - 0.12 - 0.25 * abs(h.x)) - 0.055, max(abs(h.x) - 0.60, -h.z))) * 0.125, 3.0)); float hd = hood(h * vec3(0.92, 0.90, 0.92)) * 0.125; hd = min(hd, lock_(h, vec3(0, 1.05, -0.6), vec3(0, 1.4, -1.8), vec3(0.3, 0.7, -3.4), 0.55, 2.0) * 0.125); r = U(r, O(hd, 2.0));
    // glass scales on arms, shoulders, shins
    d = 1e3; for (int s = 0; s < 2; s++) { vec3 sh = s == 0 ? f.shL : f.shR, el = s == 0 ? f.elL : f.elR, ha = s == 0 ? f.haL : f.haR, kn = s == 0 ? f.knL : f.knR, ft = s == 0 ? f.ftL : f.ftR; float sx = s == 0 ? 1.0 : -1.0; for (int i = 0; i < 3; i++) { float k = float(i); d = min(d, gem(toLocal(p, sh + vec3(sx * (0.02 + 0.045 * k), 0.055 - 0.035 * k, -0.01), vec3(sx * 0.8, 0.45 - 0.4 * k, -0.2), vec3(0, 1, 0)), vec3(0.085, 0.030, 0.13), k + 3.0 * sx)); } d = min(d, gem(toLocal(p, mix(el, ha, 0.45), ha - el, vec3(0, 1, 0)), vec3(0.055, 0.055, 0.145), 5.0 + sx)); d = min(d, gem(toLocal(p, el, el - ha, vec3(0, 1, 0)) - vec3(0, 0.02, 0.06), vec3(0.035, 0.035, 0.13), 8.0)); d = min(d, gem(toLocal(p, mix(kn, ft, 0.35), ft - kn, vec3(0, 0, 1)), vec3(0.066, 0.075, 0.20), 6.0 + sx)); } d = min(d, gem(toLocal(p, f.chest + vec3(0, 0.02, 0.04), vec3(0, -0.45, 1), vec3(0, 1, 0)), vec3(0.155, 0.13, 0.12), 9.0)); r = U(r, O(d, 1.0));
    // cloak torn into long points
    d = cape(p, vec3(-0.02, 1.27, 0.02), 0.20, 0.78, 1.15, vec3(-0.20, 0.0, -0.55), 1.5, 4.0); float a = p.x * 9.0 + 0.6 * sin(p.y * 3.0); d = max(d, (0.05 + 0.62 * pow(abs(fract(a * 0.5) * 2.0 - 1.0), 1.4) - p.y) * 0.35); r = U(r, O(d, 2.0));
    vec3 B1 = normalize(vec3(-0.62, 0.55, 0.42)), B2 = normalize(vec3(0.55, 0.78, 0.12)); d = blade(p, f.haR, B1, normalize(vec3(0.6, 0.75, 0.1)), 0.80); r = U(r, O(d, 4.0)); d = blade(p, f.haL, B2, normalize(vec3(-0.75, 0.6, 0.1)), 0.80); r = U(r, O(d, 4.0)); r = U(r, O(min(limb(p, f.haR - B1 * 0.10, f.haR + B1 * 0.05, 0.020, 0.024), limb(p, f.haL - B2 * 0.10, f.haL + B2 * 0.05, 0.020, 0.024)), 2.0));
  }
  for (int i = 0; i < 12; i++) { float f = float(i); vec3 h = hash33(vec3(f, 4, 6) + 0.5); float an = f * 0.55 + 0.2; vec3 c = vec3(0.05 + cos(an) * (1.15 + 0.5 * h.x), 1.45 + sin(an) * (1.25 + 0.5 * h.y), -1.1 + 1.7 * h.z), e = p - c; e.xy = rot(f * 1.7) * e.xy; e.xz = rot(f * 0.9) * e.xz; r = U(r, O(max(max(abs(e.x) * 1.5 + abs(e.y + 0.3 * e.x) * 0.72 - 0.16 * (0.6 + h.x), -e.x - 0.09), abs(e.z) - 0.010) * 0.8, 7.0)); }
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.010 * voronoi2(p.xz * 2.0).z; if (id == 1.0) return 0.006 * voronoi(p * 9.0).z; return 0.008 * fbm(p * 14.0, 4); }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { float v = voronoi2(p.xz * 1.1 + 4.0).y; Mat m = mWater(vec3(0.008, 0.005, 0.018)); m.mirror = 0.85; m.emi = vec3(0.45, 0.10, 0.75) * 0.7 * smoothstep(0.035, 0.0, v) * exp(-0.5 * length(p.xz - vec2(0, -0.6))); return m; } if (id == 1.0) { Mat m = mat(vec3(0.020, 0.014, 0.036), 0.10); m.metal = 0.55; m.wear = 1.0; m.col += vec3(0.05, 0.02, 0.10); return m; } if (id == 2.0) { Mat m = mCloth(p, vec3(0.022, 0.014, 0.045)); m.sheen = 1.2; return m; } if (id == 3.0) return mNeon(vec3(0.45, 1.0, 0.25), 3.6);
  if (id == 4.0) { Mat m = mCrystal(vec3(0.12, 0.85, 0.14), vec3(0.55, 1.0, 0.40)); m.wear = 1.0; return m; } if (id == 5.0) { vec3 m0 = p - vec3(0.05, 0.0, -1.25); vec3 v = voronoi2(warp2(m0.xy * 1.25 + 3.0, 1.0, 0.2)); float c = length((m0.xy - vec2(0.0, 1.35)) * vec2(1.1, 0.75)); Mat m = mat(vec3(0.05), 0.1); m.bump = 0.0; m.ink = 0.4; m.emi = mix(vec3(1.25, 0.42, 1.55), vec3(0.10, 0.035, 0.32), smoothstep(0.1, 1.5, c)) * (0.55 + 0.6 * v.z) + vec3(1.0, 0.7, 1.4) * smoothstep(0.03, 0.0, v.y) * 0.9; return m; }
  if (id == 6.0) return mSteel(p, vec3(0.28, 0.22, 0.42)); return mCrystal(vec3(0.16, 0.05, 0.34), vec3(0.75, 0.45, 1.0));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  Fig f = pose(); vec3 B1 = normalize(vec3(-0.62, 0.55, 0.42)), B2 = normalize(vec3(0.55, 0.78, 0.12)); col += haloLine(ro, rd, t, f.haR + B1 * 0.12, f.haR + B1 * 0.62 - normalize(vec3(0.6, 0.75, 0.1)) * 0.10, 0.035, vec3(0.30, 1.1, 0.22)) + haloLine(ro, rd, t, f.haL + B2 * 0.12, f.haL + B2 * 0.62 - normalize(vec3(-0.75, 0.6, 0.1)) * 0.10, 0.035, vec3(0.30, 1.1, 0.22)); embers(uv, 5.0, 4.0, 0.0030, vec2(0.2, 1.0), vec3(1.0, 0.45, 1.8), 2.4, col, z);
}
