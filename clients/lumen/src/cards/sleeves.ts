// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { SleeveId } from "../contracts";

export const SLEEVES: { id: SleeveId; name: string; tagline: string }[] = [
  { id: "ember", name: "Cinderhide", tagline: "Charred leather that never went out" },
  { id: "umbral", name: "Moth Hour", tagline: "Something flutters behind the dark" },
  { id: "prism", name: "Prismfold", tagline: "Every angle is another color" },
  { id: "gilded", name: "High Noon", tagline: "A sun engraved in soft gold" },
  { id: "tidal", name: "Undertow", tagline: "Light on the floor of a warm sea" },
  { id: "static", name: "Ghost Signal", tagline: "A circuit that dreams in color" },
];

/** The Lumen emblem and an inlaid border as one signed distance. Every sleeve wears it. */
const MARK = /* glsl */ `
float gPixel = 0.002;
float mark(vec2 p) {
  float r = length(p), tall = smoothstep(0.55, 0.68, uHalf.y);
  float d = min(abs(r - 0.205) - 0.0075, abs(r - 0.181) - 0.002);
  vec2 a = abs(p);
  float s = sqrt(a.x + 1e-5) + sqrt(a.y + 1e-5);
  float star = (s * s - 0.172) * 0.42;
  vec2 b = abs(vec2(p.x + p.y, p.x - p.y)) * 0.70710678;
  s = sqrt(b.x + 1e-5) + sqrt(b.y + 1e-5);
  star = min(star, (s * s - 0.118) * 0.42);
  d = min(d, max(star, 0.036 - r));
  d = min(d, r - 0.02);
  float w = atan(p.y, p.x) / 0.7853982;
  float k = (fract(w + 0.5) - 0.5) * 0.7853982 * r;
  d = min(d, length(vec2(k, r - 0.232)) - 0.0065);
  float ed = edge(p);
  d = min(d, min(abs(ed - 0.05) - 0.0036, abs(ed - 0.064) - 0.0013));
  vec2 c = abs(p) - (uHalf - 0.098);
  d = min(d, (abs(c.x) + abs(c.y) - 0.026) * 0.7071);
  d = min(d, abs((abs(c.x) + abs(c.y) - 0.038) * 0.7071) - 0.0014);
  vec2 f = vec2(a.x, abs(a.y - 0.39));
  d = min(d, mix(1.0, max((f.x * 7.0 + f.y - 0.125) * 0.14, f.y - 0.125), tall));
  d = min(d, mix(1.0, length(vec2(a.x - 0.036, a.y - 0.39)) - 0.006, tall));
  vec2 g = vec2(abs(a.x - 0.325), a.y);
  d = min(d, max((g.y * 7.0 + g.x - 0.07) * 0.14, g.x - 0.07));
  return d;
}
float cover(float d) { return smoothstep(gPixel * 0.8, -gPixel * 0.8, d); }
float raise(vec2 p) { return smoothstep(0.0065, -0.0065, mark(p)); }
vec3 markNormal(vec2 p, float k) {
  float o = raise(p);
  return normalize(vec3((o - raise(p + vec2(0.0022, 0.0))) * k, (o - raise(p + vec2(0.0, 0.0022))) * k, 1.0));
}
vec3 world(vec3 n) { return normalize(vX * n.x + vY * n.y + vZ * n.z); }
void begin(vec2 p) {
  gPixel = max(length(dFdx(p)), length(dFdy(p)));
  gFine = max(log2(gPixel * 380.0), 0.0);
}
float hash(vec2 p) { return fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453); }
`;

const ART: Record<SleeveId, string> = {
  ember: /* glsl */ `
vec3 trim() { return vec3(0.34, 0.15, 0.07); }
void sleeveBack(vec2 p, vec2 slope, vec3 vw) {
  begin(p);
  float t = uTime, d = mark(p), m = cover(d);
  vec4 a = noise(p * 0.9 + uSeed), b = noise(p * 2.7);
  float crack = noise(p * 0.62 + 0.21).b;
  /* Leather: pebbled, scorched toward the edges. */
  vec3 n = normalize(vec3((a.g - noise(p * 0.9 + uSeed + vec2(0.004, 0.0)).g) * 6.0 + (b.g - 0.5) * 0.3, (a.g - noise(p * 0.9 + uSeed + vec2(0.0, 0.004)).g) * 6.0 + (b.r - 0.5) * 0.3, 1.0));
  float ed = edge(p);
  vec3 hide = mix(vec3(0.045, 0.016, 0.011), vec3(0.13, 0.042, 0.022), a.r) * (0.55 + 0.7 * b.g);
  hide *= mix(0.35, 1.0, smoothstep(0.0, 0.22, ed)) * (1.0 + 0.5 * exp(-length(p) * 4.0));
  hide += vec3(0.5, 0.26, 0.14) * pow(studio(world(n), vw), 2.0) * 0.045;
  float heat = 0.45 + 0.55 * noise(p * 0.35 - vec2(0.0, t * 0.03)).r;
  heat = smoothstep(0.42, 0.95, heat + 0.12 * sin(t * 1.3 + p.y * 5.0));
  gAlbedo = hide * (1.0 - 0.75 * smoothstep(0.32, 0.08, crack));
  gGlow = (vec3(1.0, 0.2, 0.03) * smoothstep(0.13, 0.0, crack) * 1.9 + vec3(0.6, 0.07, 0.0) * smoothstep(0.55, 0.0, crack) * 0.3) * heat * smoothstep(0.05, 0.12, ed);
  /* Branded emblem, still hot. */
  float temp = 0.62 + 0.38 * noise(p * 0.7 + vec2(0.0, -t * 0.05)).r + 0.12 * sin(t * 1.7);
  gAlbedo = mix(gAlbedo, vec3(0.05, 0.015, 0.005), smoothstep(0.02, 0.0, d) * 0.8);
  gGlow += vec3(1.0, 0.24, 0.04) * exp(-max(d, 0.0) * 60.0) * 0.3 * temp;
  gGlow = mix(gGlow, mix(vec3(1.0, 0.16, 0.015), vec3(1.0, 0.5, 0.1), smoothstep(0.55, 1.05, temp)) * 1.5 * temp, m);
  /* Rising embers at three depths. */
  for (int i = 0; i < 3; i++) {
    float f = float(i), scale = 5.0 + f * 3.5;
    vec2 q = (p + slope * (0.03 + 0.03 * f)) * scale + vec2(sin(t * 0.6 + p.y * 4.0 + f) * 0.3, -t * (0.5 + 0.32 * f));
    vec2 id = floor(q);
    float h = hash(id + f * 17.0);
    vec2 c = fract(q) - 0.5 - vec2(h - 0.5, fract(h * 7.3) - 0.5) * 0.7;
    float on = step(0.64, fract(h * 13.7)), blink = 0.6 + 0.4 * sin(t * 7.0 + h * 40.0);
    gGlow += mix(vec3(1.0, 0.3, 0.05), vec3(1.0, 0.75, 0.3), h) * on * blink * (smoothstep(0.075, 0.0, length(c)) * 3.4 + exp(-length(c) * 9.0) * 0.25);
  }
  gNormal = n;
}`,
  umbral: /* glsl */ `
vec3 trim() { return vec3(0.42, 0.36, 0.56); }
float side(vec2 p, vec2 a, vec2 b) { vec2 e = normalize(b - a), q = p - a; return q.x * e.y - q.y * e.x; }
float convex(vec2 p, vec2 a, vec2 b, vec2 c, vec2 d) { return max(max(side(p, a, b), side(p, b, c)), max(side(p, c, d), side(p, d, a))); }
float moth(vec2 p, float size, float beat, out float dust) {
  p /= size;
  float body = length(p * vec2(4.5, 1.25)) - 0.36;
  p.x = abs(p.x) / (0.35 + 0.65 * abs(beat));
  /* Fore wing with a swept tip, then a rounder hind wing. */
  float upper = convex(p, vec2(0.02, 0.1), vec2(0.1, -0.03), vec2(0.8, 0.06), vec2(0.93, 0.5)) - 0.055 - 0.018 * sin(p.y * 34.0) * step(0.6, p.x);
  float lower = convex(p, vec2(0.06, 0.0), vec2(0.2, -0.56), vec2(0.46, -0.52), vec2(0.62, -0.12)) - 0.075 - 0.02 * sin(p.x * 26.0) * step(p.y, -0.3);
  float antenna = abs(p.x - 0.05 - 0.9 * (p.y - 0.3) * (p.y - 0.3) * 1.6) - 0.012 + max(0.0, abs(p.y - 0.46) - 0.18);
  float eye = abs(length((p - vec2(0.66, 0.24)) * vec2(1.0, 1.15)) - 0.075) - 0.022;
  float eye2 = length(p - vec2(0.4, -0.34)) - 0.06;
  dust = smoothstep(0.03, -0.01, eye) + 0.6 * smoothstep(0.04, -0.02, eye2) + 0.22 * smoothstep(0.03, 0.0, abs(min(upper, lower) + 0.06));
  body = min(body, antenna);
  return min(min(upper, lower), body) * size;
}
void sleeveBack(vec2 p, vec2 slope, vec3 vw) {
  begin(p);
  float t = uTime, d = mark(p), m = cover(d), ed = edge(p);
  vec2 w = p + slope * 0.06;
  float a = noise(w * 0.4 + vec2(t * 0.011, -t * 0.007)).r;
  vec2 warp = vec2(a, noise(w * 0.4 + 0.37 - vec2(t * 0.008, 0.0)).r) - 0.5;
  float s = noise(w * 0.55 + warp * 0.5 + vec2(-t * 0.012, t * 0.016)).r, s2 = noise(w * 1.1 - warp * 0.6 - vec2(0.0, t * 0.02)).r;
  float veil = smoothstep(0.3, 0.85, s * 0.7 + s2 * 0.35);
  vec3 night = mix(vec3(0.008, 0.005, 0.02), vec3(0.115, 0.058, 0.24), veil);
  float moon = exp(-length(p) * 3.6);
  night += vec3(0.2, 0.19, 0.42) * moon * (0.35 + 0.9 * veil);
  night *= mix(0.3, 1.0, smoothstep(0.0, 0.3, ed));
  gAlbedo = night;
  gGlow = vec3(0.23, 0.14, 0.5) * moon * veil * 0.55;
  vec3 n = markNormal(p, 1.4);
  float gleam = studio(world(n), vw);
  gAlbedo *= 1.0 - 0.7 * smoothstep(0.02, 0.0, d);
  gAlbedo = mix(gAlbedo, vec3(0.5, 0.47, 0.7) * (0.08 + 0.8 * gleam), m);
  gGlow *= 1.0 - m;
  for (int i = 0; i < 4; i++) {
    float f = float(i), u = t * (0.13 + 0.025 * f) + f * 1.9 + uSeed * 3.0;
    vec2 c = vec2(sin(u * 1.3 + f) * 0.33, cos(u + f * 2.1) * (uHalf.y - 0.2)) + slope * (0.05 + 0.03 * f);
    float ang = 0.5 * sin(u * 2.0) + f, dust, beat = sin(t * (7.0 + f) + f * 2.0) * 0.5 + 0.5;
    float size = 0.1 + 0.045 * fract(f * 0.61);
    float k = moth(turn(ang) * (p - c), size, beat, dust);
    float shadow = moth(turn(ang) * (p - c + vec2(-0.014, 0.022)), size, beat, dust);
    gAlbedo *= 1.0 - 0.6 * smoothstep(0.02, -0.01, shadow);
    moth(turn(ang) * (p - c), size, beat, dust);
    float on = cover(k);
    gAlbedo = mix(gAlbedo, vec3(0.27, 0.22, 0.38) * (0.45 + 0.8 * beat) * (0.75 + 0.5 * noise(p * 3.0).r), on);
    gGlow = mix(gGlow, vec3(0.75, 0.6, 1.3) * dust * 0.8, on);
  }
  gRough = mix(0.7, 0.35, m);
  gNormal = n;
}`,
  prism: /* glsl */ `
vec3 trim() { return vec3(0.75, 0.8, 0.9); }
void sleeveBack(vec2 p, vec2 slope, vec3 vw) {
  begin(p);
  float t = uTime, d = mark(p), m = cover(d), ed = edge(p);
  /* Kaleidoscope of folded triangles. */
  vec2 q = p;
  float r = length(q), a = atan(q.y, q.x);
  a = abs(mod(a + 0.3926991, 0.7853982) - 0.3926991);
  q = vec2(cos(a), sin(a)) * r * 4.6;
  vec2 g = vec2(q.x - q.y * 0.57735, q.y * 1.1547), id = floor(g), f = fract(g);
  float up = step(f.x + f.y, 1.0);
  vec3 bary = up > 0.5 ? vec3(f, 1.0 - f.x - f.y) : vec3(1.0 - f, f.x + f.y - 1.0);
  float line = min(bary.x, min(bary.y, bary.z));
  float h = hash(id + up * 7.0), h2 = hash(id.yx + 3.0 + up);
  vec2 tilt = vec2(h - 0.5, h2 - 0.5);
  tilt = turn(floor((atan(p.y, p.x) + 0.3926991) / 0.7853982) * 0.7853982) * tilt;
  float film = dot(slope, tilt) * 4.2 + h * 0.75 + r * 0.6 + t * 0.045;
  vec3 iris = rainbow(film);
  float face = 0.32 + 0.95 * pow(0.5 + 0.5 * cos((film * 1.3 + h2) * 6.2831), 3.0);
  gAlbedo = mix(vec3(0.16, 0.2, 0.32), iris * iris, 0.72) * face * (0.6 + 0.35 * line * 3.0);
  gAlbedo = mix(gAlbedo, vec3(0.9), smoothstep(0.02 + gPixel * 4.0, 0.0, line) * 0.4);
  float flare = pow(0.5 + 0.5 * cos((film * 1.3 + h2) * 6.2831), 40.0);
  gGlow = (iris * 0.5 + 0.5) * flare * 0.9;
  gAlbedo *= mix(0.4, 1.0, smoothstep(0.0, 0.12, ed));
  vec3 n = markNormal(p, 1.6);
  gAlbedo *= 1.0 - 0.88 * smoothstep(0.03, 0.002, d);
  gGlow *= smoothstep(0.0, 0.03, d);
  gAlbedo = mix(gAlbedo, vec3(0.96, 0.98, 1.0) * (0.25 + 0.85 * studio(world(n), vw)), m);
  gRough = 0.25;
  gNormal = normalize(vec3(tilt * 0.5 * (1.0 - m), 1.0) + vec3(n.xy, 0.0) * m);
}`,
  gilded: /* glsl */ `
vec3 trim() { return vec3(0.95, 0.68, 0.28); }
float groove(vec2 p) {
  float r = length(p), a = atan(p.y, p.x), rays = 32.0;
  float k = abs(fract(a / 6.2831853 * rays) - 0.5) * 2.0;
  float sun = smoothstep(0.1, 0.9, k) * smoothstep(0.22, 0.27, r);
  float guilloche = 0.5 + 0.5 * sin(r * 190.0 + 5.0 * sin(a * 16.0));
  sun += 0.16 * sin(r * 150.0 + abs(k) * 5.0) * smoothstep(0.3, 0.7, k) * smoothstep(0.24, 0.3, r);
  return mix(sun, guilloche * 0.5, smoothstep(0.235, 0.205, r)) ;
}
void sleeveBack(vec2 p, vec2 slope, vec3 vw) {
  begin(p);
  float d = mark(p), m = cover(d), ed = edge(p), r = length(p), t = uTime;
  float e = 0.0024, o = groove(p);
  vec3 n = normalize(vec3((o - groove(p + vec2(e, 0.0))) * 1.3, (o - groove(p + vec2(0.0, e))) * 1.3, 1.0));
  float a = atan(p.y, p.x) / 6.2831853 * 32.0;
  float odd = step(0.5, fract(floor(a + 0.0) * 0.5));
  /* Alternating rays: burnished gold and night-blue enamel. */
  float enamel = odd * smoothstep(0.25, 0.262, r) * smoothstep(0.066, 0.072, ed);
  vec2 brush = vec2(atan(p.y, p.x) * 2.0, r * 0.25);
  float hair = noise(brush).g;
  vec3 nw = world(n);
  float gleam = studio(nw, vw), sweep = pow(0.5 + 0.5 * sin(atan(p.y, p.x) * 2.0 + slope.x * 5.0 - slope.y * 4.0 + t * 0.35), 5.0);
  vec3 gold = mix(vec3(0.3, 0.12, 0.022), vec3(1.0, 0.62, 0.17), sat(gleam * 0.42 + hair * 0.26 + sweep * 0.6 - 0.1));
  vec3 blue = mix(vec3(0.012, 0.022, 0.07), vec3(0.05, 0.1, 0.24), sat(gleam * 0.4 + sweep * 0.5)) + 0.05 * sweep;
  gAlbedo = mix(gold * (0.5 + 0.3 * gleam), blue, enamel);
  gAlbedo *= mix(0.45, 1.0, smoothstep(0.0, 0.1, ed)) * (0.62 + 0.45 * o);
  gGlow = vec3(1.0, 0.7, 0.3) * pow(sweep, 3.0) * (1.0 - enamel) * 0.28 * smoothstep(0.75, 0.2, r);
  vec3 k = markNormal(p, 1.8);
  gAlbedo *= 1.0 - 0.8 * smoothstep(0.022, 0.0, d);
  gGlow *= smoothstep(0.0, 0.02, d);
  gAlbedo = mix(gAlbedo, vec3(1.0, 0.76, 0.38) * (0.12 + 0.8 * studio(world(k), vw)), m);
  gGlow += vec3(1.0, 0.72, 0.3) * smoothstep(0.034, 0.0, r) * (1.2 + 0.5 * sin(t * 1.6));
  gRough = 0.3; gMetal = 0.35;
  gNormal = normalize(mix(n, k, m));
}`,
  tidal: /* glsl */ `
vec3 trim() { return vec3(0.42, 0.78, 0.8); }
float caustic(vec2 p, float t) {
  vec2 q = p * 7.4 - 250.0, i = q;
  float c = 1.0;
  for (int n = 0; n < 4; n++) {
    float u = t * (1.0 - 3.5 / float(n + 1));
    i = q + vec2(cos(u - i.x) + sin(u + i.y), sin(u - i.y) + cos(u + i.x));
    c += 1.0 / length(vec2(q.x / (sin(i.x + u) / 0.005), q.y / (cos(i.y + u) / 0.005)));
  }
  c = 1.17 - pow(c / 4.0, 1.4);
  return pow(abs(c), 7.0);
}
void sleeveBack(vec2 p, vec2 slope, vec3 vw) {
  begin(p);
  float t = uTime * 0.32, d = mark(p), m = cover(d), ed = edge(p);
  vec2 w = p + slope * 0.05 + (vec2(noise(p * 0.4 + t * 0.04).r, noise(p * 0.4 + 0.5 - t * 0.03).r) - 0.5) * 0.12;
  float c = clamp(caustic(w, t), 0.0, 1.6), c2 = clamp(caustic(w * 0.62 + 1.7, t * 0.8), 0.0, 1.4);
  float deep = smoothstep(-0.75, 0.75, p.y);
  vec3 sea = mix(vec3(0.002, 0.02, 0.05), vec3(0.008, 0.19, 0.25), deep);
  sea += vec3(0.1, 0.42, 0.4) * c2 * 0.26 * (0.35 + deep);
  /* Shafts from the surface. */
  float shaft = noise(vec2(p.x * 0.55 + p.y * 0.18 + t * 0.03, 0.31)).r;
  sea += vec3(0.1, 0.36, 0.38) * smoothstep(0.5, 0.9, shaft) * deep * 0.5;
  gAlbedo = sea * mix(0.4, 1.0, smoothstep(0.0, 0.2, ed));
  gGlow = vec3(0.4, 1.0, 0.9) * pow(c, 1.5) * (0.12 + 0.36 * deep);
  for (int i = 0; i < 2; i++) {
    float f = float(i), s = 6.0 + f * 5.0;
    vec2 q = (p + slope * (0.04 + 0.04 * f)) * s + vec2(sin(uTime * 0.8 + p.y * 9.0) * 0.15, -uTime * (0.42 + 0.2 * f)), id = floor(q);
    float h = hash(id + f * 9.0);
    float b = length(fract(q) - 0.5 - (vec2(h, fract(h * 9.1)) - 0.5) * 0.6), rr = 0.05 + 0.09 * fract(h * 5.7);
    float on = step(0.72, fract(h * 17.3));
    gGlow += vec3(0.6, 1.0, 1.0) * on * (smoothstep(0.03, 0.0, abs(b - rr)) * 0.4 + smoothstep(0.03, 0.0, length(fract(q) - 0.5 - (vec2(h, fract(h * 9.1)) - 0.5) * 0.6 - rr * 0.4)) * 0.9);
  }
  vec3 n = markNormal(p, 1.6);
  float gleam = studio(world(n), vw);
  vec3 pearl = mix(vec3(0.86, 0.92, 0.9), rainbow(slope.x * 0.6 + p.y * 0.8 + p.x * 0.5 + 0.35), 0.22);
  gAlbedo *= 1.0 - 0.72 * smoothstep(0.024, 0.0, d);
  gGlow *= smoothstep(-0.002, 0.02, d);
  gAlbedo = mix(gAlbedo, pearl * (0.1 + 0.75 * gleam) + 0.1 * c, m);
  gRough = 0.25;
  gNormal = n;
}`,
  static: /* glsl */ `
vec3 trim() { return vec3(0.16, 0.2, 0.3); }
/* Circuit traces on a grid that turn at hashed corners. x: distance, y: phase along the trace. */
vec2 traces(vec2 q) {
  vec2 id = floor(q), f = fract(q) - 0.5;
  float h = hash(id);
  if (h > 0.5) f.x = -f.x;
  float s = f.x + f.y > 0.0 ? 1.0 : -1.0;
  vec2 g = abs(f - 0.5 * s);
  float corner = max(g.x, g.y) - 0.5, cut = (g.x + g.y - 0.72) * 0.7071;
  float d = abs(max(corner, cut));
  if (fract(h * 11.0) > 0.72) d = min(abs(f.x), abs(f.y));
  return vec2(d, fract(h * 5.0) + (f.x + f.y) * 0.4 + dot(id, vec2(0.37, 0.61)));
}
void sleeveBack(vec2 p, vec2 slope, vec3 vw) {
  begin(p);
  float t = uTime, ed = edge(p);
  /* Now and then a few scan bands slip sideways. */
  float tick = floor(t * 9.0), burst = step(0.72, hash(vec2(floor(t * 0.8), 3.0)));
  float bandy = floor(p.y * 26.0), slip = (hash(vec2(bandy, tick)) - 0.5) * step(0.82, hash(vec2(bandy * 1.7, tick + 4.0))) * 0.09 * burst;
  vec2 s = p + vec2(slip, 0.0);
  vec2 near = traces((s + slope * 0.02) * 11.0), deep = traces((s + slope * -0.05) * 19.0 + 5.3);
  float w1 = 0.05 + gPixel * 8.0, w2 = 0.05 + gPixel * 14.0;
  vec3 cyan = vec3(0.05, 0.85, 1.0), hot = vec3(1.0, 0.1, 0.55);
  vec3 tone = mix(cyan, hot, smoothstep(-0.55, 0.6, p.y + p.x * 0.6 + 0.15 * sin(t * 0.4)));
  vec3 board = mix(vec3(0.012, 0.014, 0.034), vec3(0.03, 0.028, 0.075), noise(p * 0.7).r) * (0.75 + 0.5 * step(0.5, fract(p.y * 90.0)) * smoothstep(0.004, 0.002, gPixel));
  gAlbedo = board + tone * 0.05 * smoothstep(w2, 0.0, deep.x);
  float run = pow(0.5 + 0.5 * sin(near.y * 6.2831 - t * 2.6), 14.0), run2 = pow(0.5 + 0.5 * sin(deep.y * 6.2831 - t * 1.7), 20.0);
  gGlow = tone * (smoothstep(w1, w1 * 0.35, near.x) * (0.13 + 1.6 * run) + exp(-near.x * 16.0) * run * 0.55 + smoothstep(w2, 0.0, deep.x) * run2 * 0.5);
  /* A quiet well around the emblem. */
  float well = smoothstep(0.2, 0.3, length(p));
  gGlow *= mix(0.06, 1.0, well) * smoothstep(0.05, 0.075, ed);
  gAlbedo *= mix(0.6, 1.0, well);
  float split = 0.004 + 0.012 * burst * hash(vec2(tick, 1.0));
  float r = mark(s + vec2(split, 0.0)), g = mark(s), b = mark(s - vec2(split, 0.0));
  float flick = 0.9 + 0.1 * sin(t * 31.0) * burst;
  vec3 tube = vec3(cover(r) * 1.0, cover(g) * 0.92, cover(b) * 1.0);
  gAlbedo = mix(gAlbedo, vec3(0.02), smoothstep(0.03, 0.0, g) * 0.85);
  gGlow *= 1.0 - cover(g);
  gGlow += (tube * vec3(1.0, 0.95, 1.15) * 0.85 + tone * exp(-max(g, 0.0) * 46.0) * 0.42) * flick;
  gRough = 0.3;
}`,
};
export const sleeveShader = (id: SleeveId): string => MARK + ART[id];
