// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Humanoids: a skeleton you pose by moving joints, and things to dress it in.
// A figure is 1.8 tall, stands on y = 0 and faces +z. "L" is +x, the viewer's right.

struct Fig { vec3 hip, chest, neck, head, face; vec3 shL, elL, haL, shR, elR, haR; vec3 hpL, knL, ftL, hpR, knR, ftR; float w; };
Fig figStand() {
  Fig f; f.hip = vec3(0, 0.96, 0); f.chest = vec3(0, 1.30, 0.01); f.neck = vec3(0, 1.49, 0); f.head = vec3(0, 1.66, 0.03); f.face = vec3(0, 0, 1);
  f.shL = vec3(0.20, 1.43, 0); f.elL = vec3(0.29, 1.15, -0.02); f.haL = vec3(0.30, 0.90, 0.08);
  f.shR = f.shL * vec3(-1, 1, 1); f.elR = f.elL * vec3(-1, 1, 1); f.haR = f.haL * vec3(-1, 1, 1);
  f.hpL = vec3(0.095, 0.92, 0); f.knL = vec3(0.12, 0.50, 0.03); f.ftL = vec3(0.14, 0.05, 0);
  f.hpR = f.hpL * vec3(-1, 1, 1); f.knR = f.knL * vec3(-1, 1, 1); f.ftR = f.ftL * vec3(-1, 1, 1); f.w = 1.0; return f;
}
// The body itself: muscles, fists and boots, no head. w > 1 is brawny.
float figBody(vec3 p, Fig f) {
  float w = f.w, d = limb(p, f.hip, f.chest, 0.115 * w, 0.15 * w);
  d = smin(d, limb(p, f.shL * 0.5 + f.chest * 0.5, f.shR * 0.5 + f.chest * 0.5, 0.115 * w, 0.115 * w), 0.10);
  d = smin(d, limb(p, f.chest, f.neck, 0.10 * w, 0.055), 0.07); d = smin(d, limb(p, f.neck, f.head, 0.052, 0.05), 0.03);
  d = smin(d, limb(p, f.hpL, f.hpR, 0.105 * w, 0.105 * w), 0.06);
  float l = smin(limb(p, f.shL, f.elL, 0.066 * w, 0.044 * w), limb(p, f.elL, f.haL, 0.050 * w, 0.030), 0.03);
  l = min(l, smin(limb(p, f.shR, f.elR, 0.066 * w, 0.044 * w), limb(p, f.elR, f.haR, 0.050 * w, 0.030), 0.03));
  l = min(l, min(ball(p - f.haL, 0.046), ball(p - f.haR, 0.046))); d = smin(d, l, 0.05);
  l = smin(limb(p, f.hpL, f.knL, 0.092 * w, 0.058 * w), limb(p, f.knL, f.ftL, 0.064 * w, 0.038), 0.03);
  l = min(l, smin(limb(p, f.hpR, f.knR, 0.092 * w, 0.058 * w), limb(p, f.knR, f.ftR, 0.064 * w, 0.038), 0.03));
  vec3 toe = vec3(normalize(f.face.xz + 1e-4), 0).xzy * 0.13; l = min(l, min(limb(p, f.ftL, f.ftL + toe, 0.046, 0.034), limb(p, f.ftR, f.ftR + toe, 0.046, 0.034)));
  return smin(d, l, 0.05);
}

/* ---- heads. Head space: p = toLocal(p, f.head, f.face, up) / 0.12; radius about 1; multiply d by 0.12 ---- */

// Stylised face for people, statues and porcelain masks. Eyes are hollows; add eyes() for light.
float face(vec3 p) {
  vec3 q = vec3(abs(p.x), p.yz); float d = ellipsoid(p - vec3(0, 0.25, -0.08), vec3(0.82, 0.92, 0.98));
  d = smin(d, ellipsoid(p - vec3(0, -0.45, 0.22), vec3(0.52, 0.66, 0.62)), 0.35); d = smin(d, ball(q - vec3(0.42, -0.18, 0.50), 0.22), 0.25);
  d = smax(d, -ellipsoid(q - vec3(0.33, 0.06, 0.98), vec3(0.23, 0.13, 0.24)), 0.12);
  d = smin(d, limb(q, vec3(0.08, 0.26, 0.84), vec3(0.50, 0.30, 0.64), 0.07, 0.05), 0.12);
  d = smin(d, limb(p, vec3(0, 0.18, 0.86), vec3(0, -0.24, 1.05), 0.045, 0.085), 0.10);
  d = smin(d, limb(q, vec3(0, -0.53, 0.86), vec3(0.17, -0.55, 0.76), 0.055, 0.02), 0.05); d = smin(d, limb(q, vec3(0, -0.64, 0.83), vec3(0.12, -0.63, 0.77), 0.055, 0.02), 0.04);
  return smin(d, ball(p - vec3(0, -0.93, 0.62), 0.13), 0.15);
}
float eyes(vec3 p) { p.x = abs(p.x); p -= vec3(0.33, 0.06, 0.80); p.xy = rot(-0.18) * p.xy; return ellipsoid(p, vec3(0.17, 0.065, 0.10)); }
// Hood with a deep opening and a drooping point behind. Put face() or a dark ball inside.
float hood(vec3 p) {
  float r = length(p.xy * vec2(1.0, 0.88)); vec3 q = p; q.y += 0.18 * sat(-p.z) * p.z;
  float o = ellipsoid(q - vec3(0, 0.05, -0.12), vec3(1.22, 1.42, 1.45)); o = smin(o, limb(q, vec3(0, 0.75, -0.4), vec3(0, 0.55, -2.0), 0.75, 0.12), 0.5);
  o = smin(o, frustum(p - vec3(0, -2.0, -0.18), 1.5, 0.95, 1.5), 0.5); o += 0.035 * sin(7.0 * p.y + 5.0 * abs(p.x)) * sat(-p.z + 0.8);
  float in1 = ellipsoid(q - vec3(0, 0.0, 0.05), vec3(1.05, 1.24, 1.30)), op = ellipsoid(p - vec3(0, -0.10, 1.25), vec3(0.80, 1.12, 1.15));
  return smax(smax(o, -in1, 0.08), -op, 0.10) * 0.85;
}
// Closed helmet with a keel, eye slits and breaths. crest > 0 adds a fin.
float helm(vec3 p, float crest) {
  float x = abs(p.x); vec3 q = p; q.z -= 0.22 * smoothstep(0.7, 0.0, x) * smoothstep(-1.2, 0.2, p.y);
  float d = smin(ellipsoid(q - vec3(0, 0.18, -0.05), vec3(0.95, 1.08, 1.05)), ellipsoid(q - vec3(0, -0.52, 0.10), vec3(0.74, 0.85, 0.86)), 0.28);
  d = max(d, -1.25 - p.y - 0.35 * sat(p.z)); d = smax(d, -box(vec3(x - 0.36, p.y - 0.08 - 0.12 * x, p.z - 1.0), vec3(0.28, 0.055, 0.6), 0.02), 0.04);
  d = max(d, -box(vec3(rep(x - 0.3, 0.13), p.y + 0.62, p.z - 1.0), vec3(0.022, 0.2, 0.5), 0.0)); d = min(d, limb(vec3(x, p.yz), vec3(0.02, 0.26, 1.12), vec3(0.86, 0.36, 0.30), 0.05, 0.05));
  if (crest > 0.0) d = min(d, max(abs(p.x) - 0.045, max(length(p.yz - vec2(0.2, -0.1)) - 1.15 - crest * smoothstep(0.9, -0.6, p.z), -p.y + 0.2)));
  return d * 0.8;
}
// One thick lock along a Bezier; use 5 to 12 of them. r is the widest radius.
float lock_(vec3 p, vec3 a, vec3 b, vec3 c, float r, float seed) {
  vec2 h = bezier(p, a, b, c); float t = h.y; vec3 q = p - mix(mix(a, b, t), mix(b, c, t), t), T = normalize(mix(b - a, c - b, t) + 1e-5), n = normalize(cross(T, vec3(0.31, 0.2, 0.93))), m = cross(T, n);
  float an = atan(dot(q, n), dot(q, m)); return (h.x - r * smoothstep(-0.1, 0.35, t) * (1.02 - t * t) * (0.86 + 0.16 * sin(an * 5.0 + t * 7.0 + seed * 6.0) + 0.07 * sin(an * 13.0 - t * 11.0))) * 0.75;
}

/* ---- clothes ---- */

// Bell of cloth from point a to point b. folds 0..1, open cuts the front (0 closed, 1 wide).
float robe(vec3 p, vec3 a, vec3 b, float ra, float rb, float folds, float open, float seed) {
  vec3 d = b - a; float L = length(d), t = dot(p - a, d) / (L * L); vec3 q = p - a - d * t; float an = atan(q.x, q.z), r = length(q), s = sat(t);
  float f = sin(an * 9.0 + seed + 2.0 * sin(an * 2.0 + seed)) * 0.6 + sin(an * 17.0 - seed * 2.0 + s * 2.0) * 0.3;
  float R = mix(ra, rb, s * s * 0.6 + s * 0.4) * (1.0 + folds * 0.17 * f * smoothstep(0.05, 0.8, s)); float o = abs(r - R + 0.012) - 0.012;
  o = max(o, (abs(t - 0.5) - 0.5) * L); if (open > 0.0) o = max(o, (open * (0.3 + 0.9 * s) - abs(an)) * r); else o = max(min(o, r - R), (abs(t - 0.5) - 0.5) * L);
  return o * 0.6;
}
// Hanging sheet: cape or banner. Its top edge is centred at o, falls len, wind bends it. Folds run down.
float cape(vec3 p, vec3 o, float w0, float w1, float len, vec3 wind, float folds, float seed) {
  vec3 q = p - o; float s = sat(-q.y / len); q -= wind * s * s; float x = q.x / mix(w0, w1, s);
  float z = folds * mix(0.35, 1.0, s) * (0.05 * sin(x * 9.0 + seed + 2.0 * s) + 0.035 * sin(x * 17.0 + seed * 3.0 - 3.0 * s) + 0.05 * sin(s * 6.0 + x * 2.0 + seed)) + 0.35 * w0 * x * x;
  float hem = len * (1.0 - 0.07 * noise2(vec2(x * 4.0 + seed, 1.0))); vec2 e = vec2(abs(q.x) - mix(w0, w1, s), max(q.y, -q.y - hem)); float d = abs(q.z - z) - 0.010;
  return max(d, max(e.x, e.y)) * 0.55;
}
// Full plate over figBody: x distance, y 0 steel, 1 trim.
vec2 figPlate(vec3 p, Fig f) {
  float w = f.w, d, g = 1e3; vec3 side = normalize(f.shL - f.shR), up = normalize(f.neck - f.hip), fw = cross(side, up), c = p - f.chest; c = vec3(dot(c, side), dot(c, up), dot(c, fw));
  vec3 q = c; q.z -= 0.045 * smoothstep(0.16, 0.0, abs(c.x)); d = ellipsoid(q - vec3(0, 0.02, 0.0), vec3(0.205, 0.215, 0.165) * w); d = smax(d, -(c.y + 0.17), 0.02);
  for (int i = 0; i < 3; i++) { float k = float(i); d = min(d, max(abs(length(c.xz * vec2(1, 1.2)) - (0.145 + 0.012 * k) * w) - 0.012, abs(c.y + 0.17 + 0.05 * k) - 0.032)); }  // faulds
  g = min(g, torus(p - f.neck + up * 0.03, 0.085 * w, 0.020));
  for (int s = 0; s < 2; s++) {
    vec3 sh = s == 0 ? f.shL : f.shR, el = s == 0 ? f.elL : f.elR, ha = s == 0 ? f.haL : f.haR, kn = s == 0 ? f.knL : f.knR, ft = s == 0 ? f.ftL : f.ftR, hp = s == 0 ? f.hpL : f.hpR;
    vec3 o = normalize(s == 0 ? side : -side), a = normalize(mix(normalize(sh - el), o, 0.45));
    for (int i = 0; i < 3; i++) { float k = float(i); vec3 e = p - sh + a * (0.055 * k - 0.02); float h = dot(e, a), r = length(e); float sd = max(abs(r - (0.118 - 0.010 * k) * w) - 0.008, -h - 0.01); d = min(d, sd); if (i == 0) g = min(g, length(vec2(r - 0.118 * w, h + 0.01)) - 0.011); }
    d = min(d, limb(p, el, ha, 0.068 * w, 0.044)); d = min(d, ball(p - el, 0.068 * w)); d = min(d, limb(p, sh, el, 0.074 * w, 0.056 * w)); g = min(g, torus(toLocal(p, ha + (el - ha) * 0.16, vec3(0.1, 0.3, 1), ha - el), 0.046, 0.010)); d = min(d, ball(p - ha, 0.054));
    d = min(d, limb(p, hp, kn, 0.100 * w, 0.070 * w)); d = min(d, limb(p, kn, ft, 0.076 * w, 0.050)); vec3 kq = p - kn - f.face * 0.02; d = min(d, ball(kq, 0.076 * w)); g = min(g, limb(p, kn + f.face * 0.09, kn + vec3(0, 0.09, 0) + f.face * 0.05, 0.018, 0.008));
    d = min(d, limb(p, ft, ft + f.face * 0.15, 0.056, 0.034));
  }
  return d < g ? vec2(d * 0.9, 0) : vec2(g * 0.9, 1);
}

/* ---- weapons and props. a is the grip, dir points to the tip. y of the result is 0 blade, 1 fittings, 2 grip ---- */

vec2 sword(vec3 p, vec3 a, vec3 dir, vec3 edge, float len, float wid) {
  p = toLocal(p, a, dir, edge); float t = sat(p.z / len), b = max(abs(p.y) * 0.9 + abs(p.x) * 2.6 - wid * (1.0 - 0.35 * t) , -p.z + 0.08); b = max(b, (p.z - len) * 0.5 + abs(p.y)) * 0.38;
  float g = limb(vec3(p.x, abs(p.y), p.z), vec3(0, 0, 0.09), vec3(0, wid * 3.6, 0.13), wid * 0.42, wid * 0.22); g = min(g, ball(p - vec3(0, 0, -0.16), wid * 0.62)); float h = limb(p, vec3(0, 0, -0.14), vec3(0, 0, 0.08), wid * 0.34, wid * 0.4);
  return b < min(g, h) ? vec2(b, 0) : g < h ? vec2(g, 1) : vec2(h, 2);
}
vec2 spear(vec3 p, vec3 a, vec3 dir, float back, float fwd, float r) {
  p = toLocal(p, a, dir, vec3(0.01, 1, 0.02)); float s = limb(p, vec3(0, 0, -back), vec3(0, 0, fwd), r, r), z = p.z - fwd; float b = max(abs(p.y) + abs(p.x) * 2.5 - r * 4.2 * smoothstep(0.0, r * 7.0, z) * (1.0 - sat((z - r * 7.0) / (r * 20.0))), max(-z, z - r * 27.0)) * 0.36;
  float g = min(torus(vec3(p.x, z, p.y), r * 1.2, r * 0.7), torus(vec3(p.x, z + r * 5.0, p.y), r * 1.0, r * 0.5)); return b < min(s, g) ? vec2(b, 0) : g < s ? vec2(g, 1) : vec2(s, 2);
}
// Round shield facing dir: 0 face, 1 rim and boss.
vec2 shield(vec3 p, vec3 o, vec3 dir, float r) { p = toLocal(p, o, dir, vec3(0, 1, 0.01)); float l = length(p.xy), z = p.z + 0.35 * l * l / r, d = max(abs(z) - 0.012, l - r) * 0.8, g = min(length(vec2(l - r, z)) - r * 0.055, ellipsoid(p, vec3(r * 0.22, r * 0.22, r * 0.16))); return d < g ? vec2(d, 0) : vec2(g, 1); }
// Hanging lantern, top ring at p = 0: 0 frame, 1 light.
vec2 lantern(vec3 p, float s) {
  p /= s; p.y += 1.0; float id; vec2 q = polar(p.xz, 6.0, id); float f = min(torus((p - vec3(0, 0.92, 0)).xzy, 0.10, 0.025), cone(p - vec3(0, 0.45, 0), 0.52, 0.36)); f = min(f, cyl(p + vec3(0, 0.5, 0), 0.42, 0.06, 0.02));
  f = min(f, length(vec2(q.x - 0.38, q.y)) - 0.035 + step(0.5, abs(p.y)) * 9.0); f = min(f, cone(vec3(p.x, -p.y - 0.55, p.z), 0.2, 0.3)); float g = ellipsoid(p + vec3(0, 0.05, 0), vec3(0.27, 0.40, 0.27)); return f < g ? vec2(f * s * 0.9, 0) : vec2(g * s, 1);
}
