// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Skies, atmosphere and foreground particles. Sky functions take the view direction.

// glow is the height of the bright band above the horizon, about 0.1 to 0.4.
vec3 skyGrad(vec3 rd, vec3 zenith, vec3 horizon, vec3 below, float glow) {
  return rd.y > 0.0 ? mix(zenith, horizon, exp(-sq(rd.y / glow) * 0.6 - rd.y / glow * 0.4)) : mix(horizon, below, pow(sat(-rd.y), 0.5));
}
// Disc plus a wide halo. size in radians.
vec3 sunDisc(vec3 rd, vec3 dir, float size, vec3 col, float halo) {
  float a = acos(clamp(dot(rd, dir), -1.0, 1.0));
  return col * (smoothstep(size, size * 0.94, a) + halo * (0.5 * exp(-a / (size * 1.2)) + 0.22 * exp(-a / (size * 4.0))));
}
// rgb and coverage. phase -1..1 moves the terminator, 0 is full.
vec4 moonDisc(vec3 rd, vec3 dir, float size, vec3 col, float phase) {
  vec3 q = toLocal(rd, vec3(0), dir, vec3(0, 1, 0)); vec2 u = q.xy / size; float r = length(u);
  if (q.z < 0.0 || r > 1.02) return vec4(0);
  vec3 n = vec3(u, sqrt(max(0.0, 1.0 - r * r)));
  float sea = fbm(n * 2.3 + 4.0, 5), cr = 0.0;
  for (int i = 0; i < 3; i++) { vec3 v = voronoi(n * (2.5 + float(i) * 2.4) + 9.0); cr += smoothstep(0.34, 0.27, v.x) * (smoothstep(0.1, 0.3, v.x) - 0.45) / (1.0 + float(i)); }
  float light = phase == 0.0 ? 0.75 + 0.25 * n.z : smoothstep(-0.15, 0.45, dot(n, normalize(vec3(-phase * 1.6, 0.35, 1.0 - 1.7 * abs(phase)))));
  return vec4(col * light * (0.62 + 0.55 * smoothstep(0.35, 0.65, sea) + 0.35 * cr), smoothstep(1.015, 0.985, r));
}
vec3 stars(vec3 rd, float density) {
  vec3 c = vec3(0);
  for (int i = 0; i < 3; i++) {
    vec3 q = rd * (38.0 + 34.0 * float(i)), h = hash33(q + float(i) * 57.0), f = fract(q) - 0.5;
    float d = length(f - (h - 0.5) * 0.5), on = step(1.0 - density * 0.12, h.z);
    c += on * mix(vec3(0.6, 0.75, 1.0), vec3(1.0, 0.86, 0.7), h.x) * (0.010 / (d * d + 0.004)) * smoothstep(0.3, 0.05, d) * (0.4 + 1.6 * h.y * h.y);
  }
  return c * 0.8;
}
vec3 nebula(vec3 rd, vec3 a, vec3 b, vec3 c, float seed) {
  vec3 q = warp(rd * 2.0 + seed, 1.3, 0.9); q = warp(q, 3.0, 0.25);
  float n = fbm(q * 1.6, 6), m = fbm(q * 2.4 + 8.0, 5), l = ridged(q * 2.2 + 3.0, 5);
  vec3 col = a * smoothstep(0.35, 0.75, n) + b * smoothstep(0.45, 0.8, m) * 1.2 + c * pow(sat(l), 3.0) * smoothstep(0.4, 0.7, n) * 2.0;
  return col * (1.0 - 0.75 * smoothstep(0.5, 0.75, fbm(q * 3.1 + 21.0, 5)));
}
// Heaped clouds lit from sunDir. rgb and coverage. scale 1..4, cover 0..1. Best for rd.y between -0.1 and 0.9.
vec4 cumulus(vec3 rd, vec3 sunDir, float scale, float cover, vec3 lit, vec3 shade, float seed) {
  vec2 q = vec2(atan(rd.x, -rd.z), rd.y * 1.35) * scale + seed; vec2 s = vec2(atan(sunDir.x, -sunDir.z), sunDir.y * 1.35) * scale + seed;
  vec2 l = normalize(s - q + 1e-4); q = warp2(q, 1.6, 0.22);
  float d0 = 0.0, d1 = 0.0;
  for (int i = 0; i < 2; i++) {
    vec2 o = q + float(i) * l * 0.10; float v = fbm2(o * 1.3, 4) * 1.05 + (0.5 - billow2(o * 2.6, 5)) * 0.42; if (i == 0) d0 = v; else d1 = v;
  }
  float th = mix(0.95, 0.32, cover), a = smoothstep(th, th + 0.11, d0), body = sat((d0 - th) * 2.8);
  float li = sat(0.34 + (d0 - d1) * 6.0) * (1.0 - 0.55 * body); float edge = (1.0 - body) * exp(-length(s - q) * 0.9);
  return vec4(mix(shade, lit, li) + lit * edge * 0.9, a);
}
// Long streaks, for calm evenings.
vec4 cirrus(vec3 rd, float scale, float cover, vec3 col, float seed) {
  vec2 q = vec2(atan(rd.x, -rd.z) * 1.1, rd.y * 5.5) * scale + seed; q = warp2(q, 0.9, 0.5); q.x += q.y * 0.25;
  float d = fbm2(q * vec2(1.0, 2.0), 6); return vec4(col, smoothstep(1.0 - cover, 1.25 - cover, d) * smoothstep(-0.02, 0.12, rd.y));
}

/* ---- glows and energy. Add the result to the colour ---- */

// Soft light around a point in space, hidden when geometry (at distance t) is in front.
vec3 halo(vec3 ro, vec3 rd, float t, vec3 p, float r, vec3 col) {
  float s = max(dot(p - ro, rd), 0.0), d = length(ro + rd * s - p); return col * smoothstep(-r, r * 0.4, t - s) * (0.25 * r * r / (d * d + r * r * 0.12) * smoothstep(r * 5.0, 0.0, d));
}
// Same along a segment.
vec3 haloLine(vec3 ro, vec3 rd, float t, vec3 a, vec3 b, float r, vec3 col) {
  vec3 u = b - a, w = ro - a; float B = dot(rd, u), C = dot(u, u), D = dot(rd, w), E = dot(u, w), den = max(C - B * B, 1e-5);
  float v = sat((E - B * D) / den), s = max(dot(a + u * v - ro, rd), 0.0), d = length(ro + rd * s - a - u * v);
  return col * smoothstep(-r, r * 0.4, t - s) * (0.25 * r * r / (d * d + r * r * 0.06) * smoothstep(r * 5.0, 0.0, d));
}
// Screen-space lightning between two uv points. Returns intensity, core > 1.
float bolt2(vec2 uv, vec2 a, vec2 b, float seed, float jag, float w) {
  vec2 d = b - a; float L = length(d); d /= L; vec2 q = uv - a; float x = dot(q, d), y = dot(q, vec2(-d.y, d.x)), h = sat(x / L);
  float o = 0.0, am = jag; float f = 3.0 / L; for (int i = 0; i < 5; i++) { float u = x * f + seed * 17.0 + float(i) * 9.0; o += am * (mix(hash1(floor(u)), hash1(floor(u) + 1.0), fract(u)) * 2.0 - 1.0); am *= 0.52; f *= 2.1; }
  float e = length(vec2(y - o * sin(PI * h), max(max(-x, x - L), 0.0))); w *= mix(1.0, 0.35, h); return w * w / (e * e + w * w * 0.2) * smoothstep(w * 40.0, 0.0, e);
}

// Painted light shafts fanning out from a point in uv, usually outside the frame. aim: angle from straight down, in radians.
float rays(vec2 uv, vec2 src, float aim, float spread, float seed) {
  vec2 e = uv - src; float a = atan(e.x, -e.y) - aim; float s = noise2(vec2(a * 8.0 + 40.0, seed)) * 0.65 + noise2(vec2(a * 21.0 + 90.0, seed + 3.0)) * 0.35;
  return smoothstep(0.46, 0.74, s) * smoothstep(spread, spread * 0.4, abs(a)) * exp(-length(e) * 0.7);
}

/* ---- foreground particles: they draw over col. z keeps their order and protects them from the brush ---- */

void dab(inout vec3 col, inout float z, vec3 c, float a, float depth) { a = sat(a) * step(depth, z); col = mix(col, c, a); if (a > 0.5) z = depth; }

// Glowing sparks. dir is the drift in uv, count about 4..14 cells per height, near is the nearest distance.
void embers(vec2 uv, float seed, float count, float size, vec2 dir, vec3 c, float near, inout vec3 col, inout float z) {
  for (int l = 0; l < 3; l++) {
    float k = count * (1.0 + 0.7 * float(l)); vec2 q = uv * k + seed * 13.7 + float(l) * 5.3; q = warp2(q, 0.35, 0.5); vec2 n = floor(q);
    for (int i = 0; i < 9; i++) {
      vec2 g = n + vec2(i % 3 - 1, i / 3 - 1), h = hash22(g + seed * 31.0 + 0.5); if (h.x > 0.42) continue;
      vec2 e = q - g - 0.2 - 0.6 * hash22(g + 91.5); vec2 d = normalize(dir + 0.35 * (h - 0.3)); float s = size * k * (0.35 + 1.1 * h.y * h.y) * (1.0 - 0.2 * float(l));
      e = vec2(dot(e, d), dot(e, vec2(-d.y, d.x))); e.x /= 1.6 + 1.4 * h.y; float r = length(e) / s, dz = near * (1.0 + float(l) + h.y);
      if (r < 5.0 && dz < z) { col += c * (1.6 * smoothstep(1.0, 0.45, r) + 0.10 / (r * r + 0.35) * smoothstep(5.0, 1.0, r)); }
    }
  }
}
// Petals (kind 0), leaves (1) or shards (2), shaded as small tilted plates.
void flakes(vec2 uv, float seed, float count, float size, int kind, vec3 a, vec3 b, float near, inout vec3 col, inout float z) {
  for (int l = 0; l < 2; l++) {
    float k = count * (1.0 + 0.9 * float(l)); vec2 q = uv * k + seed * 9.1 + float(l) * 3.3, n = floor(q);
    for (int i = 0; i < 9; i++) {
      vec2 g = n + vec2(i % 3 - 1, i / 3 - 1), h = hash22(g + seed * 17.0 + 0.5), h2 = hash22(g + 47.5); if (h.x > 0.36) continue;
      vec2 e = rot(h.y * TAU) * (q - g - 0.2 - 0.6 * h2) / (size * k * (0.55 + 0.9 * h2.x)); float fl = 0.35 + 0.65 * h2.y; e.x /= fl; float d;
      if (kind == 0) { e.y += 0.25 * e.x * e.x; d = length(vec2(e.x * (1.35 - 0.45 * e.y), e.y)) - 1.0; d = max(d, 0.32 - length(e - vec2(0, 1.12))); }
      else if (kind == 1) d = length(vec2(abs(e.x) + 0.62, e.y * 0.85)) - 1.05;
      else d = max(abs(e.x) * 1.5 + abs(e.y + 0.2 * e.x) * 0.72 - 0.75, -e.x - 0.42);
      float dz = near * (1.0 + float(l) + h.y), w = 0.06 + 0.05 * float(l); if (d > 0.3 || dz > z) continue;
      vec3 c = mix(a, b, sat(0.5 + 0.6 * e.y * (h2.y - 0.3) + 0.5 * e.x)) * (0.55 + 0.75 * fl); if (kind == 1) c *= 1.0 - 0.35 * smoothstep(0.10, 0.0, abs(e.x)); if (kind == 2) c *= e.x > 0.1 * e.y ? 1.5 : 0.6;
      dab(col, z, c, smoothstep(w, -w, d), dz);
    }
  }
}
// Rain streaks. slant is dx per dy.
void rain(vec2 uv, float seed, float density, float slant, vec3 c, inout vec3 col) {
  for (int l = 0; l < 4; l++) {
    float k = 9.0 + 9.0 * float(l); vec2 q = vec2(uv.x - uv.y * slant, uv.y) * vec2(k * 1.7, k * 0.16); float cx = floor(q.x); q.y += hash1(cx + seed * 7.0) * 9.0; vec2 h = hash22(vec2(cx, floor(q.y)) + seed + 0.5); if (h.x > density) continue;
    vec2 f = vec2(fract(q.x) - 0.2 - 0.6 * h.y, fract(q.y)); col += c * smoothstep(0.09, 0.0, abs(f.x)) * smoothstep(0.0, 0.5, f.y) * smoothstep(1.0, 0.92, f.y) * (0.8 - 0.15 * float(l));
  }
}
