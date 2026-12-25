// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Maths, noise, operators and primitives. Distances are in world units.
#define PI 3.14159265359
#define TAU 6.28318530718
#define sat(x) clamp(x, 0.0, 1.0)

/* ---- scene, material ---- */

struct Scene {
  vec3 ro, ta; float focal, roll;      // camera; uv.y spans -1..1, so focal 2 is a 53 degree tall view
  float near, far;                     // march range
  vec3 keyDir, keyCol; float keySoft;  // direction TOWARD the light; softness .02 hard .. .3 soft
  vec3 rimDir, rimCol;                 // contrasting light, usually from behind
  vec3 skyCol, groundCol;              // hemisphere fill
  vec3 fogCol, fogSun; float fog, fogY, fogTop;  // density, height falloff, height of the full fog
  float ao;                            // occlusion radius
  float shafts;                        // strength of light shafts (needs #define SHAFTS n)
  vec3 lp[4], lc[4]; float lr[4];      // practical lights: position, colour, radius
};
Scene S;

struct Mat {
  vec3 col; float rough, metal;
  vec3 emi;       // emission, linear, above 1 blooms
  float sss;      // light through thin parts and wrapped shading
  float sheen;    // cloth and fur grazing light
  float glass;    // 0..1 crystal interior
  float mirror;   // 0..1 reflects the scene (needs #define BOUNCES 2)
  float bump;     // strength of detail()
  float ink;      // 0..1 dark accents at outlines
  float wear;     // 0..1 bright, chipped convex edges
};
Mat mat(vec3 col, float rough) { return Mat(col, rough, 0.0, vec3(0), 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0); }
Mat mixMat(Mat a, Mat b, float k) {
  return Mat(mix(a.col, b.col, k), mix(a.rough, b.rough, k), mix(a.metal, b.metal, k), mix(a.emi, b.emi, k),
    mix(a.sss, b.sss, k), mix(a.sheen, b.sheen, k), mix(a.glass, b.glass, k), mix(a.mirror, b.mirror, k),
    mix(a.bump, b.bump, k), mix(a.ink, b.ink, k), mix(a.wear, b.wear, k));
}

/* ---- maths ---- */

mat2 rot(float a) { float c = cos(a), s = sin(a); return mat2(c, -s, s, c); }
float sq(float x) { return x * x; }
float lum(vec3 c) { return dot(c, vec3(0.2126, 0.7152, 0.0722)); }
float remap(float x, float a, float b, float c, float d) { return mix(c, d, sat((x - a) / (b - a))); }
vec3 hex(int c) { vec3 s = vec3((c >> 16) & 255, (c >> 8) & 255, c & 255) / 255.0; return pow(s, vec3(2.2)); }
vec3 dirAz(float azimuth, float elevation) {  // degrees; azimuth 0 is +z (toward the viewer), 90 is +x
  float a = radians(azimuth), e = radians(elevation); return vec3(sin(a) * cos(e), sin(e), cos(a) * cos(e));
}
// Coordinates in a frame at o whose +z is fwd and +y is close to up.
vec3 toLocal(vec3 p, vec3 o, vec3 fwd, vec3 up) {
  vec3 z = normalize(fwd), x = normalize(cross(up, z)), y = cross(z, x); p -= o;
  return vec3(dot(p, x), dot(p, y), dot(p, z));
}

/* ---- noise: integer hashes, so every machine agrees ---- */

uint uhash(uint x) { x = x * 747796405u + 2891336453u; x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u; return (x >> 22u) ^ x; }
float hashi(ivec3 v) { uvec3 u = uvec3(v); return float(uhash(u.x + uhash(u.y + uhash(u.z)))) * (1.0 / 4294967296.0); }
float hash1(float n) { return hashi(ivec3(int(floor(n)), 7, 13)); }
float hash2(vec2 p) { return hashi(ivec3(ivec2(floor(p)), 3)); }
vec2 hash22(vec2 p) { ivec2 i = ivec2(floor(p)); return vec2(hashi(ivec3(i, 11)), hashi(ivec3(i, 29))); }
vec3 hash33(vec3 p) { ivec3 i = ivec3(floor(p)); return vec3(hashi(i), hashi(i + 1031), hashi(i + 5077)); }
float noise(vec3 p) {
  vec3 i = floor(p), f = p - i; f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0); ivec3 n = ivec3(i);
  uint z0 = uhash(uint(n.z)), z1 = uhash(uint(n.z + 1));
  uint a = uhash(uint(n.y) + z0), b = uhash(uint(n.y + 1) + z0), c = uhash(uint(n.y) + z1), d = uhash(uint(n.y + 1) + z1);
  uint x = uint(n.x), y = x + 1u;
  vec4 l = vec4(uhash(x + a), uhash(x + b), uhash(x + c), uhash(x + d)), r = vec4(uhash(y + a), uhash(y + b), uhash(y + c), uhash(y + d));
  l = mix(l, r, f.x); l.xy = mix(l.xz, l.yw, f.y);
  return mix(l.x, l.y, f.z) * (1.0 / 4294967296.0);
}
float noise2(vec2 p) {
  vec2 i = floor(p), f = p - i; f = f * f * (3.0 - 2.0 * f); ivec2 n = ivec2(i);
  uint a = uhash(uint(n.y) + 77u), b = uhash(uint(n.y + 1) + 77u), x = uint(n.x);
  vec4 h = vec4(uhash(x + a), uhash(x + 1u + a), uhash(x + b), uhash(x + 1u + b)); h.xy = mix(h.xz, h.yw, f.x);
  return mix(h.x, h.y, f.y) * (1.0 / 4294967296.0);
}
const mat3 NR = mat3(0.00, 0.80, 0.60, -0.80, 0.36, -0.48, -0.60, -0.48, 0.64);
const mat2 NR2 = mat2(0.80, 0.60, -0.60, 0.80);
// All fbm variants return about 0..1. octaves <= 8.
float fbm(vec3 p, int octaves) { float a = 0.5, s = 0.0, n = 0.0; for (int i = 0; i < 8; i++) { if (i >= octaves) break; s += a * noise(p); n += a; a *= 0.5; p = NR * p * 2.02 + 3.1; } return s / n; }
float fbm2(vec2 p, int octaves) { float a = 0.5, s = 0.0, n = 0.0; for (int i = 0; i < 8; i++) { if (i >= octaves) break; s += a * noise2(p); n += a; a *= 0.5; p = NR2 * p * 2.02 + 3.1; } return s / n; }
float ridged(vec3 p, int octaves) { float a = 0.5, s = 0.0, n = 0.0, w = 1.0; for (int i = 0; i < 8; i++) { if (i >= octaves) break; float r = 1.0 - abs(2.0 * noise(p) - 1.0); r *= r; s += a * r * w; n += a; w = sat(r * 1.6); a *= 0.5; p = NR * p * 2.02 + 3.1; } return s / n; }
float ridged2(vec2 p, int octaves) { float a = 0.5, s = 0.0, n = 0.0, w = 1.0; for (int i = 0; i < 8; i++) { if (i >= octaves) break; float r = 1.0 - abs(2.0 * noise2(p) - 1.0); r *= r; s += a * r * w; n += a; w = sat(r * 1.6); a *= 0.5; p = NR2 * p * 2.02 + 3.1; } return s / n; }
float billow2(vec2 p, int octaves) { float a = 0.5, s = 0.0, n = 0.0; for (int i = 0; i < 8; i++) { if (i >= octaves) break; s += a * abs(2.0 * noise2(p) - 1.0); n += a; a *= 0.5; p = NR2 * p * 2.02 + 3.1; } return s / n; }
vec3 warp(vec3 p, float freq, float amount) { return p + amount * (vec3(noise(p * freq), noise(p * freq + 17.3), noise(p * freq + 41.9)) * 2.0 - 1.0); }
vec2 warp2(vec2 p, float freq, float amount) { return p + amount * (vec2(noise2(p * freq), noise2(p * freq + 19.7)) * 2.0 - 1.0); }
// x: distance to the nearest point, y: distance to the border, z: cell hash.
vec3 voronoi2(vec2 p) {
  vec2 n = floor(p), f = p - n; float a = 8.0, b = 8.0, id = 0.0;
  for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) {
    vec2 g = vec2(i, j), h = hash22(n + g + 0.5); float d = length(g + h - f);
    if (d < a) { b = a; a = d; id = h.x; } else b = min(b, d);
  }
  return vec3(a, b - a, id);
}
vec3 voronoi(vec3 p) {
  vec3 n = floor(p), f = p - n; float a = 8.0, b = 8.0, id = 0.0;
  for (int k = -1; k <= 1; k++) for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) {
    vec3 g = vec3(i, j, k), h = hash33(n + g + 0.5); float d = length(g + h - f);
    if (d < a) { b = a; a = d; id = h.x; } else b = min(b, d);
  }
  return vec3(a, b - a, id);
}

/* ---- operators. A surface is vec4(distance, material, second material, blend 0..0.5) ---- */

vec4 O(float d, float id) { return vec4(d, id, id, 0.0); }
vec4 U(vec4 a, vec4 b) { return a.x < b.x ? a : b; }
vec4 SU(vec4 a, vec4 b, float k) {  // smooth union that also blends the two materials
  float h = sat(0.5 + 0.5 * (b.x - a.x) / k), d = mix(b.x, a.x, h) - k * h * (1.0 - h);
  return h > 0.5 ? vec4(d, a.y, b.y, 1.0 - h) : vec4(d, b.y, a.y, h);
}
vec4 CUT(vec4 a, float d) { return vec4(max(a.x, -d), a.yzw); }
float smin(float a, float b, float k) { float h = max(k - abs(a - b), 0.0) / k; return min(a, b) - h * h * k * 0.25; }
float smax(float a, float b, float k) { return -smin(-a, -b, k); }
float onion(float d, float t) { return abs(d) - t; }
float extrude(float d2, float z, float h) { vec2 w = vec2(d2, abs(z) - h); return min(max(w.x, w.y), 0.0) + length(max(w, 0.0)); }
float rep(float x, float s) { return x - s * round(x / s); }
float repN(float x, float s, float a, float b) { return x - s * clamp(round(x / s), a, b); }
// Polar repeat: returns the point folded into one sector (its axis is +x); id is the sector.
vec2 polar(vec2 p, float n, out float id) { float a = TAU / n, t = atan(p.y, p.x); id = round(t / a); t -= id * a; return length(p) * vec2(cos(t), sin(t)); }
vec3 bendX(vec3 p, float k) { float a = k * p.x; p.xy = rot(a) * p.xy; return p; }
vec3 twistY(vec3 p, float k) { p.xz = rot(k * p.y) * p.xz; return p; }

/* ---- primitives ---- */

float ball(vec3 p, float r) { return length(p) - r; }
float ellipsoid(vec3 p, vec3 r) { float a = length(p / r), b = length(p / (r * r)); return a < 1e-4 ? -min(r.x, min(r.y, r.z)) : a * (a - 1.0) / b; }
float box(vec3 p, vec3 b, float r) { vec3 q = abs(p) - b + r; return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0) - r; }
float box2(vec2 p, vec2 b) { vec2 q = abs(p) - b; return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0); }
float cyl(vec3 p, float r, float h, float e) { vec2 d = vec2(length(p.xz) - r, abs(p.y) - h) + e; return min(max(d.x, d.y), 0.0) + length(max(d, 0.0)) - e; }
float torus(vec3 p, float R, float r) { return length(vec2(length(p.xz) - R, p.y)) - r; }
float seg(vec3 p, vec3 a, vec3 b) { vec3 q = p - a, d = b - a; return length(q - d * sat(dot(q, d) / dot(d, d))); }
float seg2(vec2 p, vec2 a, vec2 b) { vec2 q = p - a, d = b - a; return length(q - d * sat(dot(q, d) / dot(d, d))); }
float limb(vec3 p, vec3 a, vec3 b, float ra, float rb) { vec3 q = p - a, d = b - a; float h = sat(dot(q, d) / dot(d, d)); return length(q - d * h) - mix(ra, rb, h); }
float cone(vec3 p, float r, float h) {  // base at y = 0, tip at y = h
  vec2 q = vec2(length(p.xz), p.y), t = vec2(r, 0), n = normalize(vec2(h, r)); float d = dot(q - t, n); return max(d, -p.y);
}
float frustum(vec3 p, float r0, float r1, float h) { float r = length(p.xz) - mix(r0, r1, sat(p.y / h)); return max(r * h / length(vec2(h, r0 - r1)), abs(p.y - h * 0.5) - h * 0.5); }
float octa(vec3 p, float s) { p = abs(p); return (p.x + p.y + p.z - s) * 0.57735; }
float hexPrism(vec2 q, float r) { q = abs(q); return max(q.x * 0.866025 + q.y * 0.5, q.y) - r; }
float tri2(vec2 p, vec2 a, vec2 b, vec2 c) {
  vec2 e0 = b - a, e1 = c - b, e2 = a - c, v0 = p - a, v1 = p - b, v2 = p - c;
  vec2 q0 = v0 - e0 * sat(dot(v0, e0) / dot(e0, e0)), q1 = v1 - e1 * sat(dot(v1, e1) / dot(e1, e1)), q2 = v2 - e2 * sat(dot(v2, e2) / dot(e2, e2));
  float s = sign(e0.x * e2.y - e0.y * e2.x);
  vec2 d = min(min(vec2(dot(q0, q0), s * (v0.x * e0.y - v0.y * e0.x)), vec2(dot(q1, q1), s * (v1.x * e1.y - v1.y * e1.x))), vec2(dot(q2, q2), s * (v2.x * e2.y - v2.y * e2.x)));
  return -sqrt(d.x) * sign(d.y);
}
// Quadratic Bezier a-b-c. x: distance to the curve, y: parameter 0..1.
vec2 bezier(vec3 p, vec3 A, vec3 B, vec3 C) {
  vec3 a = B - A, b = A - 2.0 * B + C, c = a * 2.0, d = A - p;
  float kk = 1.0 / max(dot(b, b), 1e-5), kx = kk * dot(a, b), ky = kk * (2.0 * dot(a, a) + dot(d, b)) / 3.0, kz = kk * dot(d, a);
  float P = ky - kx * kx, q = kx * (2.0 * kx * kx - 3.0 * ky) + kz, h = q * q + 4.0 * P * P * P;
  if (h >= 0.0) {
    h = sqrt(h); vec2 x = (vec2(h, -h) - q) * 0.5, u = sign(x) * pow(abs(x), vec2(1.0 / 3.0)); float t = sat(u.x + u.y - kx);
    return vec2(length(d + (c + b * t) * t), t);
  }
  float z = sqrt(-P), v = acos(clamp(q / (P * z * 2.0), -1.0, 1.0)) / 3.0, m = cos(v), n = sin(v) * 1.732050808;
  vec2 t = sat(vec2(m + m, -n - m) * z - kx); vec3 q0 = d + (c + b * t.x) * t.x, q1 = d + (c + b * t.y) * t.y;
  float d0 = dot(q0, q0), d1 = dot(q1, q1); return d0 < d1 ? vec2(sqrt(d0), t.x) : vec2(sqrt(d1), t.y);
}
float tube(vec3 p, vec3 a, vec3 b, vec3 c, float ra, float rc) { vec2 h = bezier(p, a, b, c); return h.x - mix(ra, rc, h.y); }
