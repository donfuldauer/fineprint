// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Shardling: a bird of loose glass, one warm splinter of horizon still burning in its breast.
//@ focus 0.5 0.40 0.42
//@ exposure 1.05
//@ contrast 0.4
#define STEPS 190
#define STEPK 0.8
void scene() {
  S.ro = vec3(0.3, 0.2, 5.6); S.ta = vec3(0.0, -0.08, 0.0); S.focal = 2.70; S.roll = -0.06; S.far = 60.0; S.keyDir = dirAz(-40.0, 55.0); S.keyCol = vec3(1.6, 2.1, 2.6); S.rimDir = dirAz(170.0, 5.0); S.rimCol = vec3(4.5, 1.7, 0.9);
  S.skyCol = vec3(0.16, 0.22, 0.45); S.groundCol = vec3(0.35, 0.14, 0.14); S.ao = 0.16; S.fogCol = vec3(0.30, 0.13, 0.20); S.fog = 0.012; S.lp[0] = vec3(0.02, -0.02, 0.38); S.lc[0] = vec3(3.0, 1.1, 0.35); S.lr[0] = 0.18;
}
vec3 sky(vec3 rd) {
  float up = rd.y + 0.11; vec3 c = up > 0.0 ? skyGrad(vec3(0, up, 0), vec3(0.014, 0.024, 0.110), vec3(0.75, 0.26, 0.20), vec3(0), 0.17) : mix(vec3(0.42, 0.14, 0.17), vec3(0.018, 0.020, 0.085), smoothstep(0.0, -0.20, up)) + vec3(0.7, 0.28, 0.18) * smoothstep(0.62, 0.8, noise2(vec2(rd.x * 26.0, 14.0 / (0.02 - up)))) * exp(up * 9.0) * exp(-abs(rd.x) * 4.0); c += nebula(rd, vec3(0.06, 0.05, 0.22), vec3(0.02, 0.10, 0.22), vec3(0.3, 0.12, 0.25), 9.0) * 0.40 * smoothstep(-0.05, 0.3, rd.y) + stars(rd, 0.7) * smoothstep(0.02, 0.30, rd.y); c += vec3(2.6, 1.15, 0.55) * exp(-abs(rd.y + 0.11) * 110.0) * exp(-abs(rd.x + 0.05) * 3.5);
  vec3 d = normalize(vec3(0.05, -0.02, -1.0)); float r = acos(clamp(dot(rd, d), -1.0, 1.0)); c += vec3(0.35, 0.32, 0.65) * exp(-abs(r - 0.27) * 160.0) * smoothstep(-0.1, 0.2, rd.y); return c;
}
// Kite-shaped splinter from a along dir, broad side facing nrm.
float splint(vec3 p, vec3 a, vec3 dir, vec3 nrm, float L, float w) { vec3 q = toLocal(p, a, dir, nrm); float t = q.z / L, W = w * min(max(t, 0.0) * 3.2 + 0.12, (1.0 - t) * 1.45); return max(max(abs(q.x) - W, abs(q.y) * 1.6 + abs(q.x) * 0.55 - 0.035 * L * min(1.0, (1.0 - t) * 3.0) - 0.004), max(-q.z, q.z - L)) * 0.55; }
vec3 loc(vec3 p) { p.xy = rot(-0.12) * p.xy; p.xz = rot(-0.38) * p.xz; p.yz = rot(-0.22) * p.yz; return p; }
// bird flies along +z. 0 clear glass, 1 violet glass, 2 ember, 3 isles, 4 eye
vec4 map(vec3 p) {
  vec3 q = loc(p); vec4 r = O(1e3, 0.0); float bd = length(q - vec3(0, 0.15, -0.1)) - 1.75;
  if (bd > 0.3) r = O(bd, 0.0); else {
    vec3 m = vec3(abs(q.x), q.yz); float d = gem(q - vec3(0, 0, 0.10), vec3(0.205, 0.20, 0.36), 2.0); d = max(d, -(length((q - vec3(0, -0.03, 0.22)) * vec3(1, 1, 0.8)) - 0.0)); float k = gem(q - vec3(0, 0.03, -0.30), vec3(0.13, 0.12, 0.26), 4.0); d = min(d, gem(q - vec3(0, 0.17, 0.52), vec3(0.145, 0.14, 0.17), 5.0)); k = min(k, splint(q, vec3(0, 0.15, 0.62), vec3(0, -0.16, 1), vec3(0, 1, 0), 0.46, 0.055)); k = min(k, splint(q, vec3(0, 0.26, 0.50), vec3(0, 0.55, -1), vec3(1, 0, 0), 0.42, 0.08)); d = min(d, splint(q, vec3(0, 0.27, 0.42), vec3(0, 0.85, -1), vec3(1, 0, 0), 0.30, 0.06)); r = O(d, 0.0); r = U(r, O(k, 1.0)); r = U(r, O(octa(m - vec3(0.115, 0.20, 0.575), 0.036), 4.0));
    r = U(r, O(gem(q - vec3(0, -0.13, 0.24), vec3(0.105, 0.10, 0.16), 7.0), 2.0));
    // wings raised, feathers a little apart
    for (int i = 0; i < 9; i++) { float f = float(i), t = f / 8.0; vec3 a = vec3(0.17 + 0.62 * t, 0.10 + 0.52 * t - 0.12 * t * t, 0.18 - 0.05 * t), dr = normalize(mix(vec3(0.30, -0.16, -1.0), vec3(1.0, 1.15, -0.22), t * t * 0.85 + 0.12 * t)); vec3 nr = normalize(vec3(-0.62, 0.78, 0.15)); d = splint(m, a, dr, nr, mix(0.55, 1.05, smoothstep(0.0, 0.75, t)), 0.095); r = U(r, O(d, mod(f, 3.0) == 1.0 ? 1.0 : 0.0)); }
    for (int i = 0; i < 5; i++) { float f = float(i); vec3 a = vec3(0.16 + 0.15 * f, 0.13 + 0.11 * f - 0.006 * f * f, 0.26 - 0.02 * f); r = U(r, O(splint(m, a, normalize(vec3(0.55 + 0.08 * f, 0.30 + 0.12 * f, -0.75)), normalize(vec3(-0.6, 0.8, 0.3)), 0.34, 0.075), 0.0)); }
    for (int i = 0; i < 5; i++) { float f = float(i) - 2.0; r = U(r, O(splint(q, vec3(0.045 * f, 0.03, -0.50), normalize(vec3(0.26 * f, 0.05 - 0.05 * abs(f), -1.0)), vec3(0, 1, 0), 0.92 - 0.16 * abs(f), 0.062), mod(f + 4.0, 2.0) == 0.0 ? 1.0 : 0.0)); }
  }
  for (int i = 0; i < 6; i++) { float f = float(i); vec3 h = hash33(vec3(f, 8, 2) + 0.5), o = vec3((mod(f, 2.0) < 0.5 ? -1.0 : 1.0) * (3.2 + 4.5 * h.x), -3.2 + 1.8 * h.y, -14.0 - 9.0 * h.z), e = p - o; r = U(r, O(gem(e, vec3(0.8, 0.45, 0.6) * (0.6 + h.z), f), 3.0)); r = U(r, O(gem(e - vec3(0.1, 0.4, 0), vec3(0.16, 0.8, 0.16) * (0.6 + h.y), f + 9.0), 3.0)); } return r;
}
float detail(vec3 p, float id, vec3 n) { return 0.010 * voronoi(p * 6.0).z; }
Mat material(float id, vec3 p, vec3 n, float k) {
  float g = exp(-6.0 * length(loc(p) - vec3(0, -0.10, 0.22))); if (id == 0.0) { Mat m = mCrystal(mix(vec3(0.03, 0.13, 0.32), vec3(1.6, 0.50, 0.10), sat(g * 1.6)), mix(vec3(0.22, 0.62, 0.90), vec3(1.0, 0.55, 0.25), sat(g * 1.2))); return m; } if (id == 1.0) return mCrystal(mix(vec3(0.08, 0.035, 0.26), vec3(1.2, 0.30, 0.15), sat(g)), vec3(0.46, 0.27, 0.85)); if (id == 2.0) return mNeon(vec3(1.0, 0.46, 0.12), 3.4); if (id == 4.0) return mNeon(vec3(1.0, 0.75, 0.4), 3.4); return mCrystal(vec3(0.05, 0.03, 0.11), vec3(0.42, 0.22, 0.36));
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, vec3(0.08, -0.05, 0.25), 0.22, vec3(0.40, 0.13, 0.03)); vec2 e = rot(-0.55) * (uv - vec2(-0.30, -0.10)); if (e.x < 0.2 && abs(e.y) < 0.35 * (0.22 + abs(e.x) * 0.9)) { vec2 g = e; g.y /= 0.22 + abs(e.x) * 0.9; float a = smoothstep(0.55, 0.15, abs(g.y)); flakes(vec2(e.x * 1.2, g.y * 0.6) + 5.0, 3.0, 4.0, 0.020, 2, vec3(0.55, 0.95, 1.3), vec3(0.45, 0.25, 0.9), 2.4, col, z); } embers(uv, 2.0, 4.0, 0.0030, vec2(-0.5, -0.4), vec3(2.0, 0.9, 0.5), 2.4, col, z);
}
