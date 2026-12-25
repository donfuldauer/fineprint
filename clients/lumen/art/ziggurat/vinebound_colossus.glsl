// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Vinebound Colossus: a mossed stone brute shoulders through the storm, held together by vines.
//@ focus 0.5 0.36 0.42
//@ exposure 1.0
//@ contrast 0.55
//@ gain 0.94 1.0 0.96
//@ inkCol 0.03 0.07 0.07
#define STEPS 220
#define STEPK 0.75

const vec3 HD = vec3(0.05, 2.78, 1.25);
void scene() {
  S.ro = vec3(-0.9, 0.45, 9.4); S.ta = vec3(-0.05, 2.10, 0.3); S.focal = 2.48; S.roll = -0.06; S.far = 80.0;
  S.keyDir = normalize(vec3(-0.60, 0.72, 0.75)); S.keyCol = vec3(3.3, 2.9, 1.8); S.keySoft = 0.10; S.rimDir = normalize(vec3(0.75, 0.50, -0.7)); S.rimCol = vec3(2.6, 2.7, 1.3);
  S.skyCol = vec3(0.065, 0.13, 0.15); S.groundCol = vec3(0.04, 0.07, 0.04); S.ao = 0.45; S.fogCol = vec3(0.045, 0.10, 0.10); S.fog = 0.030; S.fogY = 0.12; S.fogTop = 1.0;
  S.lp[0] = HD + vec3(0, -0.05, 0.75); S.lc[0] = vec3(0.35, 1.0, 0.25); S.lr[0] = 0.18; S.lp[1] = vec3(0.1, 1.7, 1.35); S.lc[1] = vec3(0.6, 1.8, 0.4); S.lr[1] = 0.22;
}
vec3 sky(vec3 rd) { vec3 d = normalize(vec3(0.30, 0.42, -1.0)); vec3 c = skyGrad(rd, vec3(0.010, 0.032, 0.045), vec3(0.10, 0.17, 0.15), vec3(0.08, 0.14, 0.12), 0.30); vec4 k = cumulus(rd, d, 1.9, 0.72, vec3(0.30, 0.34, 0.22), vec3(0.010, 0.032, 0.042), 5.2); c = mix(c, k.rgb, k.a * 0.95); float a = acos(clamp(dot(rd, d), -1.0, 1.0)); return c + vec3(0.42, 0.46, 0.22) * exp(-a * 5.0); }
float fist(vec3 p, float s, float seed) { p /= s; float d = gem(p, vec3(0.52, 0.42, 0.44), seed); for (int i = 0; i < 4; i++) { float x = (float(i) - 1.5) * 0.27; d = min(d, gem(p - vec3(x, 0.10 - 0.03 * abs(float(i) - 1.5), 0.42), vec3(0.155, 0.20, 0.20), seed + float(i))); d = min(d, gem(p - vec3(x, -0.20, 0.46), vec3(0.145, 0.19, 0.17), seed + 5.0 + float(i))); } d = min(d, gem(p - vec3(-0.50, -0.10, 0.30), vec3(0.17, 0.19, 0.30), seed + 11.0)); return d * s; }
// 0 stone, 1 vine, 2 moss leaves, 3 light, 4 canopy, 5 fern, 6 ground
vec4 map(vec3 p) {
  vec4 r = vec4(1e3, 0, 0, 0); float bd = box(p - vec3(0, 1.9, 1.0), vec3(2.9, 2.4, 2.9), 0.0); if (bd > 0.4) r = O(bd, 0.0); else {
    // sinew: braided vines carry the weight
    vec3 w = warp(p, 1.1, 0.10); float d = gnarl(w, vec3(0, 0.9, -0.25), vec3(-0.05, 1.7, 0.0), vec3(0.0, 2.55, 0.25), 0.62, 0.86); d = smin(d, gnarl(w, vec3(-1.45, 2.65, 0.15), vec3(0, 2.95, 0.35), vec3(1.45, 2.65, 0.25), 0.58, 0.58), 0.25);
    d = smin(d, gnarl(w, vec3(-1.45, 2.60, 0.15), vec3(-2.15, 1.95, 0.40), vec3(-1.95, 1.25, 0.85), 0.52, 0.40), 0.15); d = smin(d, gnarl(w, vec3(-1.95, 1.35, 0.80), vec3(-1.85, 0.8, 1.2), vec3(-1.62, 0.35, 1.45), 0.42, 0.36), 0.1);
    d = smin(d, gnarl(w, vec3(1.45, 2.60, 0.25), vec3(2.10, 2.0, 0.45), vec3(1.98, 1.35, 1.0), 0.52, 0.42), 0.15); d = smin(d, gnarl(w, vec3(1.98, 1.40, 0.95), vec3(1.75, 1.30, 1.7), vec3(1.22, 1.50, 2.25), 0.44, 0.36), 0.1);
    d = smin(d, gnarl(w, vec3(-0.35, 1.1, -0.1), vec3(-0.85, 0.75, 0.2), vec3(-0.72, -0.1, 0.0), 0.46, 0.36), 0.15); d = smin(d, gnarl(w, vec3(0.35, 1.1, -0.1), vec3(0.85, 0.75, 0.0), vec3(0.72, -0.1, -0.3), 0.46, 0.36), 0.15); r = O(d, 1.0);
    // broken temple stone, grown in as armour
    d = gem(p - vec3(-0.48, 2.12, 0.78), vec3(0.50, 0.42, 0.26), 5.0); d = min(d, gem(p - vec3(0.52, 2.12, 0.80), vec3(0.50, 0.44, 0.26), 9.0)); d = min(d, gem(p - vec3(-0.24, 1.46, 0.60), vec3(0.27, 0.22, 0.18), 4.0)); d = min(d, gem(p - vec3(0.28, 1.46, 0.60), vec3(0.27, 0.22, 0.18), 14.0));
    d = min(d, gem(p - vec3(-1.52, 2.95, 0.22), vec3(0.72, 0.46, 0.66), 6.0)); d = min(d, gem(p - vec3(1.52, 2.95, 0.30), vec3(0.72, 0.48, 0.66), 11.0)); d = min(d, gem(p - vec3(-2.12, 1.55, 0.92), vec3(0.34, 0.48, 0.32), 3.0)); d = min(d, gem(p - vec3(2.22, 1.72, 0.85), vec3(0.32, 0.46, 0.36), 8.0)); d = min(d, gem(p - vec3(1.85, 1.62, 1.75), vec3(0.32, 0.30, 0.44), 13.0)); d = min(d, gem(p - vec3(-0.86, 0.52, 0.32), vec3(0.32, 0.36, 0.24), 12.0)); d = min(d, gem(p - vec3(0.86, 0.52, 0.10), vec3(0.32, 0.36, 0.24), 15.0));
    d = min(d, fist(p - vec3(-1.62, 0.24, 1.62), 0.92, 4.0)); { vec3 q = toLocal(p, vec3(1.02, 1.60, 2.62), normalize(vec3(-0.40, -0.10, 1.0)), vec3(-0.1, 1, 0)); q.x = -q.x; d = min(d, fist(q, 0.98, 21.0)); }
    // head: heavy brow, deep sockets, tusked jaw
    vec3 h = (p - HD) / 1.30; h.xz = rot(-0.20) * h.xz; h.yz = rot(0.10) * h.yz; vec3 a = vec3(abs(h.x), h.yz); float hd = gem(h - vec3(0, 0.12, -0.20), vec3(0.46, 0.38, 0.38), 3.0); hd = min(hd, gem(h - vec3(0, 0.140, 0.19), vec3(0.47, 0.115, 0.29), 6.0)); hd = min(hd, gem(h - vec3(0, -0.35, 0.10), vec3(0.42, 0.20, 0.32), 9.0)); hd = min(hd, gem(h - vec3(0, -0.09, 0.22), vec3(0.115, 0.165, 0.16), 1.0)); hd = min(hd, gem(a - vec3(0.35, -0.13, 0.08), vec3(0.135, 0.17, 0.20), 5.0)); d = min(d, hd * 1.30); r = U(r, O(d, 0.0));
    r = U(r, O(ellipsoid(a - vec3(0.205, 0.010, 0.17), vec3(0.080, 0.030, 0.06)) * 1.3, 3.0));
    d = 1e3; for (int i = 0; i < 6; i++) { float k = float(i); vec3 o = vec3(-1.75 + 0.70 * k, 2.62 - 0.10 * abs(k - 2.5), 0.78 - 0.10 * abs(k - 2.5)); if (i == 2 || i == 3) o += vec3(0, -0.75, 0.10); d = min(d, gnarl(w, o, o + vec3(0.05, -0.4, 0.22), o + vec3(0.12 * sin(k * 4.0), -0.75 - 0.35 * hash1(k), 0.10), 0.055, 0.015)); }
    d = min(d, gnarl(w, vec3(-0.95, 2.95, 0.55), vec3(-0.1, 1.95, 1.45), vec3(0.75, 1.35, 0.55), 0.13, 0.09)); d = min(d, gnarl(w, vec3(1.0, 3.05, 0.65), vec3(0.2, 1.7, 1.5), vec3(-0.85, 1.05, 0.45), 0.12, 0.08));
    for (int i = 0; i < 3; i++) { float k = float(i); d = min(d, gnarl(w, vec3(-2.45, 2.35 - 0.62 * k, 0.45), vec3(-1.95, 1.85 - 0.62 * k, 2.05), vec3(-1.30, 1.95 - 0.58 * k, 0.65), 0.095, 0.070)); d = min(d, gnarl(w, vec3(2.45 - 0.35 * k, 2.10 - 0.10 * k, 0.85 + 0.5 * k), vec3(1.75 - 0.30 * k, 2.35 - 0.12 * k, 1.75 + 0.45 * k), vec3(1.45 - 0.32 * k, 1.15, 1.35 + 0.45 * k), 0.090, 0.065)); }
    r = U(r, O(d, 7.0));
    // garden on its back
    d = foliage(p - vec3(-1.55, 3.42, 0.05), vec3(0.62, 0.22, 0.50), 2.0); d = min(d, foliage(p - vec3(1.55, 3.44, 0.10), vec3(0.62, 0.22, 0.50), 5.0)); d = min(d, foliage(p - vec3(0.0, 3.35, -0.35), vec3(0.95, 0.36, 0.50), 8.0)); d = min(d, foliage(h - vec3(0, 0.47, -0.20), vec3(0.38, 0.10, 0.28), 3.0)); r = U(r, O(d, 2.0));
  }
  r = U(r, O((p.y + 0.12 - 0.22 * fbm2(p.xz * 1.1, 3)) * 0.8, 6.0));
  if (p.y < 2.6) { for (int i = 0; i < 4; i++) { vec3 o = i == 0 ? vec3(-1.05, -0.25, 4.0) : i == 1 ? vec3(0.55, -0.35, 4.3) : i == 2 ? vec3(-2.4, -0.05, 2.0) : vec3(1.9, -0.05, 2.9); vec3 e = p - o; if (length(e - vec3(0, 0.3, 0)) < 1.0) { float id; vec2 k = polar(rot(0.4 * float(i)) * e.xz, 9.0, id); float L = 0.62 + 0.30 * hash1(id + 5.0 * float(i)); r = U(r, vec4(frond(vec3(k.x, e.y, k.y), vec3(0.03, 0, 0), vec3(0.36 * L, 0.95 * L, 0), vec3(1.0 * L, 0.45 * L, 0), 0.14, 20.0).x, 5, 5, 0)); } else r.x = min(r.x, length(e - vec3(0, 0.3, 0)) - 0.8); } }
  // wind-bent jungle behind
  if (p.z < -1.5) { float d = 1e3; vec2 g = floor(p.xz / 1.7); for (int j = 0; j <= 1; j++) for (int i = 0; i <= 1; i++) { vec2 c = floor(p.xz / 1.7 - 0.5) + vec2(i, j), hh = hash22(c + 0.5); vec3 o = vec3((c.x + 0.5) * 1.7, 0.6 + 1.15 * hh.x, (c.y + 0.5) * 1.7); if (o.z > -3.0) continue; d = min(d, foliage(p - o, vec3(1.0, 0.75, 1.0), hh.y * 9.0)); d = min(d, limb(p, o, vec3(o.x, 0, o.z), 0.14, 0.2)); } r = U(r, O(min(d, 1.0), 4.0)); } else r.x = min(r.x, p.z + 2.3);
  return r;
}
float detail(vec3 p, float id, vec3 n) { if (id == 0.0) return 0.055 * fbm(p * 4.0, 5) + 0.030 * smoothstep(0.55, 0.75, ridged(p * 1.5, 4)); if (id == 1.0 || id == 7.0) return 0.03 * ridged(p * 6.0, 4); if (id == 2.0) return 0.05 * leaves(p, 8.0); if (id == 4.0) return 0.09 * leaves(p, 4.0); if (id == 6.0) return 0.05 * fbm(p * 6.0, 4); return 0.0; }
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 0.0) { Mat m = coat(mStone(p, vec3(0.30, 0.285, 0.235), 1.6), p, n, vec3(0.095, 0.19, 0.045), 0.40);  return m; }
  if (id == 7.0) { Mat m = mLeaf(p * 2.0, vec3(0.030, 0.105, 0.028), vec3(0.135, 0.290, 0.050)); m.rough = 0.45; return m; }
  if (id == 1.0) { Mat m = coat(mBark(p * 1.2, vec3(0.165, 0.115, 0.060)), p, n, vec3(0.060, 0.150, 0.030), 0.36); float v = smoothstep(0.86, 0.96, ridged(p * 1.6 + 7.0, 3)); m.emi = vec3(0.45, 1.9, 0.25) * v * smoothstep(1.5, 0.4, length(p - vec3(0.05, 1.9, 0.6))); return m; } if (id == 2.0) return mLeaf(p, vec3(0.03, 0.12, 0.035), vec3(0.17, 0.33, 0.06)); if (id == 3.0) return mNeon(vec3(0.42, 1.0, 0.24), 3.2);
  if (id == 4.0) return mLeaf(p, vec3(0.025, 0.075, 0.045), vec3(0.09, 0.17, 0.07)); if (id == 5.0) { Mat m = mLeaf(p, vec3(0.02, 0.075, 0.03), vec3(0.08, 0.20, 0.05)); m.bump = 0.0; return m; } return mat(mix(vec3(0.035, 0.032, 0.020), vec3(0.022, 0.055, 0.020), fbm(p * 3.0, 4)), 0.8);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {
  col += halo(ro, rd, t, HD + vec3(0, 0.0, 0.32), 0.24, vec3(0.03, 0.17, 0.03)) + halo(ro, rd, t, vec3(0.05, 1.82, 0.8), 0.45, vec3(0.02, 0.11, 0.02)); rain(uv, 3.0, 0.25, 0.22, vec3(0.07, 0.10, 0.09), col); col += vec3(0.36, 0.34, 0.16) * rays(uv, vec2(0.75, 1.30), -0.55, 0.60, 7.0) * smoothstep(-0.6, 0.4, uv.y) * smoothstep(7.0, 12.0, t);
  flakes(uv, 5.0, 2.3, 0.024, 1, vec3(0.32, 0.48, 0.09), vec3(0.12, 0.26, 0.05), 2.4, col, z);
  // broken stone thrown up by the planted fist
  for (int i = 0; i < 9; i++) { float f = float(i); vec2 e = uv - vec2(-0.62 + 0.42 * hash1(f + 2.0), -0.42 + 0.40 * hash1(f + 9.0)); float s = 0.010 + 0.014 * hash1(f + 5.0); e = rot(f * 2.0) * e / s; float d = max(abs(e.x) + 0.45 * abs(e.y), abs(e.y + 0.3 * e.x)) - 1.0; dab(col, z, vec3(0.13, 0.15, 0.13) * (e.y + 0.3 * e.x > 0.0 ? 1.3 : 0.45), smoothstep(0.1, -0.1, d), 4.4); }
}
