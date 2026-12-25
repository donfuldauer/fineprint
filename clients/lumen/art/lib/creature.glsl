// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Beasts, wings, horns, tentacles, crystals.

// Four-legged animal facing +z, shoulder height 1. Move the joints, then call quadBody.
struct Quad { vec3 rump, shoulder, head, muzzle, fL, fR, bL, bR; float girth, neck, leg, headS; };
Quad quadStand() { Quad q; q.rump = vec3(0, 0.98, -0.55); q.shoulder = vec3(0, 1.0, 0.42); q.head = vec3(0, 1.62, 0.86); q.muzzle = vec3(0, -0.35, 1); q.fL = vec3(0.15, 0, 0.45); q.fR = vec3(-0.15, 0, 0.5); q.bL = vec3(0.17, 0, -0.62); q.bR = vec3(-0.17, 0, -0.75); q.girth = 0.27; q.neck = 0.15; q.leg = 0.085; q.headS = 0.13; return q; }
float quadLeg(vec3 p, vec3 a, vec3 f, float r, float hind) {
  vec3 k = mix(a, f, 0.52) + vec3(0, 0, hind > 0.5 ? 0.10 : 0.03), h = mix(a, f, 0.74) + vec3(0, 0, hind > 0.5 ? -0.13 : 0.02);
  float d = smin(limb(p, a, k, r * 2.1, r * 1.05), limb(p, k, h, r * 1.0, r * 0.62), 0.05); d = smin(d, limb(p, h, f + vec3(0, 0.05, 0), r * 0.62, r * 0.5), 0.03); return smin(d, limb(p, f + vec3(0, 0.05, 0), f + vec3(0, 0.02, 0.06), r * 0.7, r * 0.62), 0.03);
}
float quadBody(vec3 p, Quad q) {
  vec3 m = mix(q.rump, q.shoulder, 0.5); float d = limb(p, q.rump, m, q.girth * 0.92, q.girth * 0.90); d = smin(d, limb(p, m, q.shoulder, q.girth * 0.90, q.girth * 1.10), 0.12);
  d = smin(d, limb(p, q.shoulder + vec3(0, 0.08, 0.08), q.head, q.neck * 1.55, q.neck * 0.8), 0.20);
  d = smin(d, quadLeg(p, q.shoulder + vec3(q.girth * 0.55, -0.12, 0.02), q.fL, q.leg, 0.0), 0.10); d = smin(d, quadLeg(p, q.shoulder + vec3(-q.girth * 0.55, -0.12, 0.02), q.fR, q.leg, 0.0), 0.10);
  d = smin(d, quadLeg(p, q.rump + vec3(q.girth * 0.55, -0.10, 0.0), q.bL, q.leg * 1.15, 1.0), 0.10); d = smin(d, quadLeg(p, q.rump + vec3(-q.girth * 0.55, -0.10, 0.0), q.bR, q.leg * 1.15, 1.0), 0.10);
  vec3 h = toLocal(p, q.head, q.muzzle, vec3(0, 1, 0)) / q.headS, a = vec3(abs(h.x), h.yz);
  float s = ellipsoid(h, vec3(0.95, 0.95, 1.15)); s = smin(s, limb(h, vec3(0, -0.12, 0.6), vec3(0, -0.28, 2.0), 0.62, 0.40), 0.4); s = smin(s, limb(h, vec3(0, -0.6, 0.4), vec3(0, -0.62, 1.7), 0.36, 0.20), 0.15);
  s = smin(s, limb(a, vec3(0.45, 0.42, 0.5), vec3(0.3, 0.25, 1.1), 0.26, 0.12), 0.2); s = smax(s, -ellipsoid(a - vec3(0.80, 0.16, 0.85), vec3(0.2, 0.15, 0.25)), 0.12);
  return smin(d, s * q.headS, 0.06);
}
// Head-space helpers for the same head: use p = toLocal(p, q.head, q.muzzle, up) / q.headS.
float beastEyes(vec3 p) { p.x = abs(p.x); return ellipsoid(p - vec3(0.66, 0.18, 0.85), vec3(0.14, 0.11, 0.17)); }
float beastEars(vec3 p, float len) { p.x = abs(p.x); vec3 q = toLocal(p, vec3(0.62, 0.62, -0.2), vec3(0.75, 0.75, -0.25), vec3(0, 0.3, 1)); float t = sat(q.z / len), d = ellipsoid(q - vec3(0, 0, len * 0.5), vec3(0.36, 0.14, len * 0.55)); return smax(d, -ellipsoid(q - vec3(0, 0.12, len * 0.52), vec3(0.22, 0.12, len * 0.42)), 0.05); }
// Antlers growing up from the origin, mirrored in x. About 1.6 wide and 1.5 tall at s = 1.
float antlers(vec3 p, float s) {
  p /= s; p.x = abs(p.x); if (length(p - vec3(0.45, 0.75, 0)) > 1.6) return (length(p - vec3(0.45, 0.75, 0)) - 1.2) * s;
  vec3 A = vec3(0.08, 0, 0), B = vec3(0.95, 0.35, -0.35), C = vec3(0.62, 1.45, 0.05); float d = tube(p, A, B, C, 0.075, 0.022);
  d = smin(d, tube(p, vec3(0.20, 0.12, -0.04), vec3(0.30, 0.25, 0.35), vec3(0.24, 0.62, 0.50), 0.050, 0.010), 0.04); d = smin(d, tube(p, vec3(0.50, 0.40, -0.13), vec3(0.62, 0.55, 0.15), vec3(0.48, 0.98, 0.32), 0.048, 0.010), 0.04);
  d = smin(d, tube(p, vec3(0.68, 0.72, -0.15), vec3(1.02, 0.80, -0.10), vec3(1.12, 1.22, 0.05), 0.045, 0.010), 0.04); d = smin(d, tube(p, vec3(0.72, 1.00, -0.09), vec3(0.50, 1.15, 0.05), vec3(0.36, 1.40, 0.12), 0.036, 0.008), 0.03);
  d = smin(d, tube(p, vec3(0.70, 1.15, -0.04), vec3(0.85, 1.3, -0.05), vec3(0.88, 1.58, 0.0), 0.032, 0.008), 0.03); return d * s * 0.95;
}
// Ringed horn along a Bezier.
float horn(vec3 p, vec3 a, vec3 b, vec3 c, float r, float rings) { vec2 h = bezier(p, a, b, c); return (h.x - r * (1.0 - 0.93 * h.y) * (1.0 + 0.10 * sin(h.y * rings * TAU) * (1.0 - h.y))) * 0.9; }
// Tentacle with suckers toward `under`. y of the result is 1 on suckers.
vec2 tentacle(vec3 p, vec3 a, vec3 b, vec3 c, float ra, float rc, vec3 under, float n) {
  vec2 h = bezier(p, a, b, c); float t = h.y, r = mix(ra, rc, t), d = h.x - r; vec3 T = normalize(mix(b - a, c - b, t)), U1 = normalize(under - T * dot(under, T)), W = cross(T, U1), q = p - mix(mix(a, b, t), mix(b, c, t), t);
  float L = length(c - a) * 1.15, z = (fract(t * n) - 0.5) / n * L; vec3 e = vec3(abs(dot(q, W)) - r * 0.42, dot(q, U1) - r * 0.92, z); float s = max(length(e.xz) - min(r * 0.34, 0.42 * L / n), abs(e.y) - r * 0.14); s = max(s, -length(e - vec3(0, r * 0.2, 0)) + r * 0.22);
  return s < d ? vec2(s * 0.6, 1) : vec2(d * 0.8, 0);
}

/* ---- wings. Local frame: root at the origin, +x outward, +y up, +z front. Mirror with p.x = abs(p.x) ---- */

// Feathered wing, span about 1.9 at s = 1. fold 0 spread .. 1 folded down. x distance, y shade id 0..1.
vec2 wing(vec3 p, float s, float fold) {
  p /= s; float bd = length(p - vec3(0.8, 0.0, 0.1)) - 1.75; if (bd > 0.3) return vec2(bd * s, 0); p.z += 0.22 * p.x * p.x - 0.1 * p.x; vec2 res = vec2(1e3, 0);
  vec2 el = mix(vec2(0.42, 0.30), vec2(0.30, 0.18), fold), wr = mix(vec2(0.98, 0.42), vec2(0.48, 0.42), fold);
  res = vec2(min(limb(p, vec3(0), vec3(el, 0), 0.10, 0.075), limb(p, vec3(el, 0), vec3(wr, 0), 0.075, 0.055)), 0.0);
  for (int i = 0; i < 34; i++) {
    float k, L, wd, z, sh; vec2 o; float a;
    if (i < 11) { k = float(i) / 10.0; o = mix(wr, mix(el, wr, 0.75), k * 0.8); a = mix(mix(1.02, -0.9, fold), mix(-1.05, -1.5, fold), k); L = mix(1.12, 0.92, k); wd = 0.085; z = -0.012 * k; sh = 0.35 + 0.65 * k; }
    else if (i < 21) { k = float(i - 11) / 9.0; o = k < 0.5 ? mix(wr, el, k * 2.0) : mix(el, vec2(0.03, 0), k * 2.0 - 1.0); a = mix(-1.12, -1.75, k); L = mix(0.90, 0.62, k); wd = 0.085; z = -0.02 - 0.004 * k; sh = 0.6; }
    else { k = float(i - 21) / 12.0; o = k < 0.5 ? mix(wr + vec2(0.05, 0.02), el, k * 2.0) : mix(el, vec2(0.03, 0), k * 2.0 - 1.0); a = mix(mix(0.2, -1.0, fold), -1.75, sqrt(k)); L = mix(0.48, 0.34, k); wd = 0.080; z = 0.035; sh = 0.1; }
    vec2 dr = vec2(cos(a), sin(a)), q = p.xy - o; float y = dot(q, dr) / L, x = dot(q, vec2(-dr.y, dr.x)) + 0.05 * y * y; float h = sat(y), W = wd * smoothstep(-0.15, 0.25, h) * sqrt(max(0.0, 1.0 - h * h * h * h)) + 0.004;
    float d = length(vec2(max(abs(x) - W, 0.0), max(abs(y - 0.5) - 0.5, 0.0) * L)); float zz = p.z - z - 0.10 * x - 0.05 * h; d = length(vec2(d, max(abs(zz) - 0.007, 0.0))) - 0.004; if (d < res.x) res = vec2(d, sat(sh + 0.12 * sin(float(i) * 2.4)));
  }
  return vec2(res.x * s * 0.8, res.y);
}
// Leather wing, span about 2 at s = 1. x distance, y 0 bone, 1 membrane.
vec2 wingBat(vec3 p, float s, float fold) {
  p /= s; float bd = length(p - vec3(0.95, 0.05, 0)) - 1.6; if (bd > 0.3) return vec2(bd * s, 0); p.z += 0.25 * p.x * p.x - 0.25 * p.x;
  vec2 el = vec2(0.45, 0.18), wr = mix(vec2(0.85, 0.72), vec2(0.62, 0.62), fold); vec3 W = vec3(wr, 0); float b = min(limb(p, vec3(0), vec3(el, 0), 0.075, 0.05), limb(p, vec3(el, 0), W, 0.05, 0.045)); b = min(b, horn(p, W, W + vec3(-0.02, 0.16, 0.08), W + vec3(0.09, 0.24, 0.12), 0.04, 1.0));
  vec2 t[5]; t[0] = mix(vec2(2.05, 0.80), vec2(1.2, -0.65), fold); t[1] = mix(vec2(1.95, -0.10), vec2(0.98, -0.95), fold); t[2] = mix(vec2(1.50, -0.72), vec2(0.72, -1.05), fold); t[3] = mix(vec2(0.95, -0.85), vec2(0.42, -1.0), fold); t[4] = vec2(0.0, -0.55);
  float m = 1e3; vec2 o = wr;
  for (int i = 0; i < 4; i++) {
    b = min(b, limb(p, W, vec3(t[i], 0), 0.034, 0.008)); vec2 c = (t[i] + t[i + 1]) * 0.5, e = t[i + 1] - t[i]; vec2 org = i == 3 ? el : wr; float d2 = tri2(p.xy, org, t[i], t[i + 1]); if (i == 3) d2 = min(d2, min(tri2(p.xy, el, wr, t[3]), tri2(p.xy, vec2(0), el, t[4]))); float R = length(e) * 0.62; vec2 n = normalize(vec2(e.y, -e.x)); if (dot(n, c - org) < 0.0) n = -n;
    d2 = max(d2, R - length(p.xy - c - n * R * 0.72)); m = min(m, d2);
  }
  float z = p.z + 0.03 * sin(p.x * 9.0 - p.y * 5.0); m = length(max(vec2(m, abs(z) - 0.006), 0.0)) - 0.004; return b < m ? vec2(b * s * 0.85, 0) : vec2(m * s * 0.8, 1);
}

/* ---- surface patterns for detail() ---- */

float scales(vec2 p) { vec2 q = p * vec2(1, 2); float r = 0.0; for (int i = 0; i < 2; i++) { vec2 c = q - vec2(0.5 * float(i), float(i)); vec2 n = vec2(floor(c.x), floor(c.y * 0.5) * 2.0), f = c - n - vec2(0.5, 1.0); r = max(r, (1.0 - f.y * 0.5) * 0.5 * smoothstep(0.62, 0.5, length(vec2(f.x, max(-f.y, 0.0) * 0.7)))); } return r; }
// Hair direction noise, 0..1: strands lie along dir. Add as displacement in map() or as bump.
float strands(vec3 p, vec3 dir, float freq) { dir = normalize(dir); vec3 q = p - dir * dot(p, dir) * 0.88; return 0.65 * noise(q * freq) + 0.35 * noise(q * freq * 2.3 + 7.0); }

/* ---- crystals and faceted stone ---- */

// Convex lump cut by 16 planes. size is the half extent. Chunky, cheap and always reads well.
const vec3 GEM[16] = vec3[16](vec3(0.348, 0.938, 0.000), vec3(-0.430, 0.812, 0.394), vec3(0.063, 0.688, -0.723), vec3(0.503, 0.562, 0.656), vec3(-0.885, 0.438, -0.157), vec3(0.801, 0.312, -0.510), vec3(-0.255, 0.188, 0.949), vec3(-0.460, 0.062, -0.886), vec3(0.937, -0.062, 0.342), vec3(-0.908, -0.188, 0.375), vec3(0.403, -0.312, -0.860), vec3(0.269, -0.438, 0.858), vec3(-0.715, -0.562, -0.415), vec3(0.709, -0.688, -0.156), vec3(-0.335, -0.812, 0.477), vec3(-0.045, -0.938, -0.345));
float gem(vec3 p, vec3 size, float seed) {
  float b = length(p) - max(size.x, max(size.y, size.z)) * 1.12; if (b > 0.25) return b;  // far away: a ball
  vec3 q = p / size; float d = -1e3; uint s = uint(seed * 64.0 + 4096.0) * 131u;
  for (int i = 0; i < 16; i++) { uint u = uhash(s + uint(i)); vec4 h = vec4(u & 255u, (u >> 8u) & 255u, (u >> 16u) & 255u, u >> 24u) / 255.0; d = max(d, dot(q, normalize(GEM[i] + 0.45 * (h.xyz - 0.5))) - 0.80 - 0.16 * h.w); }
  return d * min(size.x, min(size.y, size.z));
}
// Six-sided shard, base at the origin, pointing +y, radius r, height h.
float crystal(vec3 p, float r, float h, float seed) {
  float a = seed * 5.0; p.xz = rot(a) * p.xz; float t = sat(p.y / h), d = hexPrism(p.xz, r * mix(0.72, 1.0, smoothstep(0.0, 0.35, t)));
  float tip = max(hexPrism(p.xz - vec2(r * 0.18, r * 0.1), 0.0) * 0.80 + (p.y - h) * 0.50, dot(p, vec3(0.62, 0.74, 0.25)) - h * 0.70); return max(max(d, tip), -p.y - r * 0.3) * 0.95;
}
// A crown of n (3..9) shards leaning outward.
float crystals(vec3 p, float r, float h, int n, float seed) {
  float d = crystal(p, r, h, seed); for (int i = 1; i < 9; i++) { if (i >= n) break; float k = float(i), a = k * 2.4 + seed * 3.0, e = hash1(k + seed * 77.0); vec3 q = p - vec3(cos(a), 0, sin(a)) * r * 1.05; q = toLocal(q, vec3(0), vec3(-sin(a), 0, cos(a)), vec3(cos(a) * (0.35 + 0.5 * e), 1, sin(a) * (0.35 + 0.5 * e))); d = min(d, crystal(q, r * (0.42 + 0.4 * e), h * (0.35 + 0.45 * e), k + seed)); } return d;
}
