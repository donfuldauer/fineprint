// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Architecture, plants, rocks, and the material shelf.

/* ---- architecture. Bases stand on y = 0 ---- */

// Stepped temple, half width w, height h, n terraces (<= 10), stair of half width st on all four sides.
float stepPyramid(vec3 p, float w, float h, float n, float st) {
  float bd = box(p - vec3(0, h * 0.5, 0), vec3(w * 1.05, h * 0.55, w * 1.05), 0.0); if (bd > w * 0.4) return bd; float sh = h / n, i0 = clamp(floor(p.y / sh), 0.0, n - 1.0), d = 1e3; vec2 q = abs(p.xz); if (q.x > q.y) q = q.yx;
  for (int k = -1; k <= 1; k++) { float i = clamp(i0 + float(k), 0.0, n - 1.0), W = mix(w, w * 0.32, i / n); d = min(d, box(vec3(q.x, p.y - (i + 0.5) * sh, q.y), vec3(W, sh * 0.5, W), sh * 0.05)); d = min(d, box(vec3(q.x, p.y - (i + 0.93) * sh, q.y), vec3(W + sh * 0.09, sh * 0.08, W + sh * 0.09), sh * 0.02)); }
  float slope = h / (w * 0.68), sl = (p.y - (w * 1.06 - q.y) * slope) / length(vec2(1, slope)), stp = sh * 0.25; float zz = p.y - (w * 1.06 - (floor(q.y / (stp / slope)) + 0.5) * stp / slope) * slope;
  float ramp = max(max(sl, zz * 0.5), q.x - st), rail = max(sl - sh * 0.16, abs(q.x - st) - st * 0.16); return min(d, max(min(ramp, rail), p.y - h)) * 0.85;
}
// 2D pointed arch opening: half width w, springing height h. Negative inside. Use with extrude or CUT.
float lancet2(vec2 p, float w, float h) { p.x = abs(p.x); return p.y < h ? max(p.x - w, -p.y) : length(vec2(p.x + w * 0.9, p.y - h)) - w * 1.9; }
float roundArch2(vec2 p, float w, float h) { return p.y < h ? max(abs(p.x) - w, -p.y) : length(vec2(p.x, p.y - h)) - w; }
// Fluted column with base and capital.
float column(vec3 p, float r, float h) { float a = atan(p.x, p.z), l = length(p.xz), t = p.y / h; float d = max(l - r * (1.0 - 0.14 * t) + r * 0.05 * abs(sin(a * 8.0)), abs(p.y - h * 0.5) - h * 0.5); d = min(d, cyl(p - vec3(0, r * 0.25, 0), r * 1.4, r * 0.25, r * 0.08)); d = min(d, cyl(p - vec3(0, r * 0.62, 0), r * 1.2, r * 0.14, r * 0.1)); d = min(d, max(frustum(p - vec3(0, h - r * 0.9, 0), r * 0.9, r * 1.45, r * 0.9), 0.0 - 1.0)); return min(d, box(p - vec3(0, h + r * 0.15, 0), vec3(r * 1.55, r * 0.18, r * 1.55), r * 0.04)) * 0.85; }
// Gothic tower: buttressed square shaft of half width r, height h, steep roof and four pinnacles.
float spire(vec3 p, float r, float h) {
  float bd = box(p - vec3(0, h * 0.9, 0), vec3(r * 1.5, h * 0.95, r * 1.5), 0.0); if (bd > r * 2.0) return bd; vec3 q = vec3(abs(p.x), p.y, abs(p.z)); if (q.x > q.z) q.xz = q.zx;  // q.z is the facing side
  float d = box(p - vec3(0, h * 0.5, 0), vec3(r, h * 0.5, r), r * 0.03); d = max(d, -max(lancet2(vec2(q.x - r * 0.38, p.y - h * 0.62), r * 0.20, h * 0.16), r * 0.86 - q.z)); d = max(d, -max(lancet2(vec2(q.x, p.y - h * 0.18), r * 0.26, h * 0.2), r * 0.86 - q.z));
  float s = rep(p.y, h * 0.29); d = min(d, max(box(vec3(q.x, s, q.z), vec3(r * 1.07, r * 0.05, r * 1.07), 0.0), p.y - h * 1.02)); vec3 b = vec3(q.x - r, p.y, q.z - r); d = min(d, box(b - vec3(0, h * 0.5, 0), vec3(r * 0.20, h * 0.5, r * 0.20), r * 0.03));
  d = min(d, max(max(q.x, q.z) * 0.96 + (p.y - h * 1.92) * 0.96 * r / (h * 0.92) , h - p.y)); b.y -= h; d = min(d, box(b, vec3(r * 0.17, r * 0.5, r * 0.17), 0.0)); return min(d, max(max(abs(b.x), abs(b.z)) + (b.y - r * 1.7) * 0.22, r * 0.4 - b.y)) * 0.9;
}
// Round castle tower with a corbelled, crenellated top.
float keep(vec3 p, float r, float h) { float l = length(p.xz), a = atan(p.x, p.z); float d = max(l - r * (1.0 + 0.12 * sat(1.0 - p.y / h)), abs(p.y - h * 0.5) - h * 0.5); float t = max(abs(l - r * 1.18) - r * 0.12, abs(p.y - h) - r * 0.36); t = max(t, -max(abs(rep(a, TAU / 10.0)) * r - r * 0.13, h + r * 0.08 - p.y)); return min(d, min(t, cyl(p - vec3(0, h - r * 0.4, 0), r * 1.22, r * 0.1, r * 0.05))) * 0.85; }
// Endless city of boxes on a grid. Heights from lo to hi. x distance, y cell hash for the material.
vec2 city(vec3 p, float cell, float lo, float hi, float seed) {
  if (p.y > hi * 1.35) return vec2(p.y - hi * 1.3, 0);
  vec2 n = floor(p.xz / cell), f = p.xz - (n + 0.5) * cell, h = hash22(n + seed + 0.5); float H = mix(lo, hi, h.x * h.x), w = cell * (0.30 + 0.13 * h.y); vec3 q = vec3(f.x, p.y, f.y);
  float d = box(q - vec3(0, H * 0.5, 0), vec3(w, H * 0.5, w), 0.0); d = min(d, box(q - vec3(0, H * 0.5 + H * 0.04, 0), vec3(w * 0.55, H * 0.56, w * 0.7), 0.0)); d = min(d, box(q - vec3(w * 0.5, H * 0.6, 0), vec3(w * 0.03, H * 0.62, w * 0.03), 0.0));
  float g = cell * 0.5 - max(abs(f.x), abs(f.y)) + cell * 0.08; return vec2(min(d, max(g, 0.08 * cell)), h.x);
}
// Lit window pattern on a wall: u along it, v up, in window units. rgb-less mask with per window variation.
float windows(vec2 u, float lit, float seed) { vec2 n = floor(u), f = u - n - 0.5; float h = hash2(n + seed + 0.5); return smoothstep(0.34, 0.28, abs(f.x)) * smoothstep(0.36, 0.30, abs(f.y)) * step(1.0 - lit, h) * (0.4 + 1.2 * fract(h * 37.0)); }
// Masonry: x height for detail() (0 in the joints), y block hash. u in block units.
vec2 bricks(vec2 u) { float r = floor(u.y); u.x += 0.5 * mod(r, 2.0) + 0.2 * hash1(r); vec2 n = floor(u), f = abs(u - n - 0.5); return vec2(smoothstep(0.5, 0.43, max(f.x * 1.02, f.y * 1.02 - 0.0)), hash2(n + 0.5)); }

/* ---- plants and rocks ---- */

// Rounded boulder with flat breaks.
float rock(vec3 p, vec3 size, float seed) { float m = min(size.x, min(size.y, size.z)); return (gem(p, size, seed) - 0.10 * m * (fbm(p * 2.2 / m + seed, 3) - 0.3)) * 0.8; }
// Gnarled wood along a Bezier: roots, branches, trunks.
float gnarl(vec3 p, vec3 a, vec3 b, vec3 c, float ra, float rc) {
  vec2 h = bezier(p, a, b, c); float r = mix(ra, rc, h.y); if (h.x > r * 2.0) return h.x - r * 1.35; vec3 T = normalize(mix(b - a, c - b, h.y) + 1e-5); float s = strands(warp(p, 1.2 / ra, ra * 0.4), T, 2.6 / ra); return (h.x - r * (0.80 + 0.45 * s)) * 0.7;
}
// Forking tree from y = 0. levels <= 6. Warp p first for a natural look.
float branches(vec3 p, float len, float r, float spread, int levels) {
  float d = 1e3, k = 1.0; for (int i = 0; i < 6; i++) { if (i >= levels) break; d = min(d, limb(p, vec3(0), vec3(0, len, 0), r, r * 0.68) / k); p.y -= len * 0.94; p.xz = rot(1.9) * p.xz; p.x = abs(p.x) - 0.01; p.xy = rot(-spread * (0.85 + 0.12 * float(i))) * p.xy; p.z += 0.12 * p.y; float s = 1.38; p *= s; k *= s; } return d * 0.75;
}
// Leafy mass. Lumpy at three scales; use mLeaf and leaves() as detail.
float foliage(vec3 p, vec3 size, float seed) {
  float m = min(size.x, min(size.y, size.z)), d = ellipsoid(p, size); if (d > m * 0.7) return d - m * 0.35; vec3 q = p / m + seed; d -= m * 0.55 * (noise(q * 1.9) - 0.45); d -= m * 0.26 * (noise(q * 4.7) - 0.4); return (d - m * 0.13 * noise(q * 12.0)) * 0.6;
}
float leaves(vec3 p, float freq) { return 1.0 - voronoi(p * freq).x; }
// Leaf blade or fern along a Bezier, widest w. n = 0 whole leaf, else the number of leaflets. y is the distance from the midrib 0..1.
vec2 frond(vec3 p, vec3 a, vec3 b, vec3 c, float w, float n) {
  vec2 h = bezier(p, a, b, c); float t = h.y; if (h.x > w * 2.0) return vec2(h.x - w * 1.2, 0); vec3 T = normalize(mix(b - a, c - b, t) + 1e-5), sd = normalize(cross(T, vec3(0.02, 1, 0.03))), nm = cross(sd, T), q = p - mix(mix(a, b, t), mix(b, c, t), t);
  float x = abs(dot(q, sd)), z = dot(q, nm), W = w * pow(sat(sin(PI * pow(t, 0.75))), 0.8) + 0.002; if (n < 0.5) z += x * x * 0.35 / w - x * 0.45; else z += x * x * 0.5 / w; float e = x - W; float L = length(c - a) * 1.1;
  if (n > 0.5) { float u = t * n - x / w * 0.9; e = max(e, (abs(fract(u) - 0.5) - 0.34 * (1.0 - 0.6 * x / max(W, 1e-3))) / n * L); } float d = max(length(vec2(max(e, 0.0), max(abs(z) - w * 0.02, 0.0))), max(e, abs(z) - w * 0.02)); return vec2(min(d, h.x - w * 0.045 * (1.0 - 0.7 * t)) * 0.6, x / max(W, 1e-3));
}
// Field of blades on a flat ground, height h, spacing cell. ear > 0 puts a seed head on top. y runs 0..1 up the blade.
vec2 blades(vec3 p, float h, float cell, vec2 wind, float ear, float seed) {
  if (p.y > h * 1.5) return vec2(p.y - h * 1.3, 1); vec2 n = floor(p.xz / cell); vec2 r = vec2(1e3, 0);
  for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) {
    vec2 g = n + vec2(i, j), k = hash22(g + seed + 0.5); vec2 o = (g + 0.15 + 0.7 * k) * cell; float H = h * (0.65 + 0.5 * fract(k.x * 7.3)); float t = sat(p.y / H); vec2 lean = (wind + 0.35 * (k - 0.5)) * h * t * t; vec3 q = vec3(p.xz - o - lean, 0); float a = k.y * TAU;
    float w = cell * 0.10 * (1.0 - 0.75 * t); if (ear > 0.0) w = mix(cell * 0.035, ear * (0.75 + 0.25 * sin(t * H / ear * 3.2)) * sqrt(sat(1.0 - sq((t - 0.86) / 0.14))), step(0.72, t)); float d = length(vec2(length(q.xy), max(p.y - H, 0.0))) - w; if (d < r.x) r = vec2(d, t);
  }
  return vec2(min(r.x, cell * 0.8) * 0.6, r.y);
}

/* ---- material shelf ---- */

vec3 pal(float t, vec3 a, vec3 b, vec3 c) { t = sat(t); return t < 0.5 ? mix(a, b, t * 2.0) : mix(b, c, t * 2.0 - 1.0); }
Mat mStone(vec3 p, vec3 base, float scale) { float n = fbm(p * scale, 5), m = noise(p * scale * 0.37 + 9.0); Mat r = mat(base * mix(0.55, 1.35, n) * mix(vec3(0.92, 0.97, 1.08), vec3(1.10, 1.0, 0.86), m), 0.85); r.bump = 1.0; r.wear = 0.6; return r; }
Mat mGold(vec3 p) { float n = fbm(p * 9.0, 4); Mat r = mat(mix(vec3(0.55, 0.27, 0.07), vec3(1.0, 0.68, 0.26), smoothstep(0.25, 0.6, n)), mix(0.45, 0.25, n)); r.metal = 1.0; r.bump = 0.4; r.wear = 0.5; return r; }
Mat mSteel(vec3 p, vec3 tint) { float n = fbm(p * 14.0, 4); Mat r = mat(tint * mix(0.45, 1.0, smoothstep(0.2, 0.6, n)), mix(0.5, 0.28, n)); r.metal = 0.9; r.bump = 0.4; r.wear = 0.7; return r; }
Mat mCloth(vec3 p, vec3 c) { float n = fbm(p * 7.0, 4); Mat r = mat(c * mix(0.7, 1.25, n), 0.9); r.sheen = 0.5; r.sss = 0.25; r.bump = 0.5; return r; }
Mat mSkin(vec3 c) { Mat r = mat(c, 0.55); r.sss = 0.6; r.bump = 0.2; return r; }
Mat mFur(vec3 p, vec3 dark, vec3 light) { Mat r = mat(mix(dark, light, fbm(p * 4.0, 4)), 0.85); r.sheen = 0.8; r.sss = 0.3; return r; }
Mat mBark(vec3 p, vec3 c) { float n = fbm(p * vec3(5, 1.5, 5), 5); Mat r = mat(c * mix(0.45, 1.5, n), 0.9); return r; }
Mat mLeaf(vec3 p, vec3 dark, vec3 light) { float n = fbm(p * 2.5, 4); Mat r = mat(mix(dark, light, smoothstep(0.3, 0.7, n)), 0.6); r.sss = 0.9; return r; }
// deep is the colour seen through the thick middle, edge the colour of thin rims.
Mat mCrystal(vec3 deep, vec3 edge) { Mat r = mat(edge, 0.08); r.glass = 1.0; r.emi = deep; r.bump = 0.25; r.wear = 1.0; return r; }  // emi is the interior colour for glass
Mat mNeon(vec3 c, float k) { Mat r = mat(c * 0.2, 0.3); r.emi = c * k; r.bump = 0.0; r.ink = 0.0; return r; }
Mat mWater(vec3 deep) { Mat r = mat(deep, 0.06); r.mirror = 1.0; r.ink = 0.2; return r; }
// Cooled crust with glowing cracks; heat 0..1.
Mat mLava(vec3 p, float scale, float heat) { vec3 v = voronoi(warp(p * scale, 1.5, 0.35)); float c = smoothstep(0.24 * heat + 0.02, 0.0, v.y), g = fbm(p * scale * 0.7, 4); Mat r = mStone(p, vec3(0.035, 0.028, 0.03), scale * 2.0); r.emi = (mix(vec3(1.0, 0.13, 0.015), vec3(1.0, 0.55, 0.12), c * c) * 5.0 * c * c + vec3(0.5, 0.04, 0.0) * smoothstep(0.7 * heat + 0.05, 0.0, v.y)) * smoothstep(0.75 - heat * 0.7, 0.85 - heat * 0.5, g + 0.2 * heat); return r; }
// Moss, snow or dust settling on upward faces.
Mat coat(Mat m, vec3 p, vec3 n, vec3 c, float amount) { float k = smoothstep(1.0 - amount, 1.25 - amount, n.y * 0.5 + 0.5 + 0.5 * (fbm(p * 5.0, 4) - 0.5)); Mat q = mat(c * mix(0.6, 1.4, fbm(p * 17.0, 3)), 0.95); q.sheen = 0.5; q.sss = 0.3; q.bump = m.bump; return mixMat(m, q, k); }
