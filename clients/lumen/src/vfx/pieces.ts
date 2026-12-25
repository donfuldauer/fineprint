// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Pooled single meshes for the large shapes: rings, decals, discs, pillars, ghosts, the black hole.
// Each kind is one small raw shader; its instances share the program and own their uniforms.
import {
  BufferGeometry, Color, CustomBlending, CylinderGeometry, GLSL3, LatheGeometry, Mesh, OneFactor,
  OneMinusSrcAlphaFactor, PlaneGeometry, RawShaderMaterial, Vector2, Vector4, type IUniform, type Object3D,
} from "three";
import { GLSL } from "./util";

const HEAD = /* glsl */ `${GLSL}
uniform float uK, uFade, uSeed;
uniform vec3 uA, uB;
uniform vec4 uP;
uniform sampler2D uMap;
uniform vec3 uKeyDir, uKey, uSky, uGround;
`;
/** Lies in its own frame: position -1..1 becomes vP. */
const FLAT = /* glsl */ `${HEAD}
in vec3 position; in vec2 uv; out vec2 vP; out vec3 vW;
void main() { vP = uv * 2.0 - 1.0; vec4 w = modelMatrix * vec4(position, 1.0); vW = w.xyz; gl_Position = projectionMatrix * viewMatrix * w; }`;
/** Always faces the camera. uP.w turns it. */
const BOARD = /* glsl */ `${HEAD}
in vec3 position; in vec2 uv; out vec2 vP; out vec3 vW;
void main() {
  vP = uv * 2.0 - 1.0;
  vec2 q = rot(uP.w) * (vP * vec2(length(modelMatrix[0].xyz), length(modelMatrix[1].xyz)));
  vec4 v = viewMatrix * vec4(modelMatrix[3].xyz, 1.0);
  v.xy += q;
  vW = modelMatrix[3].xyz;
  gl_Position = projectionMatrix * v;
}`;
/** Turns around its own upright axis. Origin at the base, scale.x half width, scale.y height. uP.x base width, uP.y top width. */
const AXIAL = /* glsl */ `${HEAD}
in vec3 position; in vec2 uv; out vec2 vP; out vec3 vW;
void main() {
  vP = vec2(uv.x * 2.0 - 1.0, uv.y);
  vec3 base = modelMatrix[3].xyz, axis = modelMatrix[1].xyz;
  vec3 side = normalize(cross(axis, cameraPosition - base) + vec3(1e-4, 0.0, 0.0)) * length(modelMatrix[0].xyz);
  vW = base + axis * uv.y + side * vP.x * mix(uP.x, uP.y, uv.y);
  gl_Position = projectionMatrix * viewMatrix * vec4(vW, 1.0);
}`;
const PAINT = HEAD + "in vec2 vP; in vec3 vW; out vec4 o;\n";
/** Colors are premultiplied: alpha 0 glows, alpha 1 covers. */
const paint = (body: string) => PAINT + "void main() {\n" + body + "\n o *= uFade; }";

const GHOST_VERTEX = /* glsl */ `${HEAD}
in vec3 position; in vec2 uv; out vec2 vP; out vec3 vW;
void main() {
  vP = uv; vec3 p = position; float x = abs(p.x);
  float beat = sin(uK - x * 1.5);
  p.z += (beat * 0.42 + 0.12) * pow(x, 1.6) + sin(uK * 0.7 + p.y * 5.0) * 0.05 * max(0.0, -p.y);
  p.x *= 1.0 - 0.1 * beat * x;
  p.x += sin(uK * 0.6 + p.y * 3.0) * 0.06 * max(0.0, -p.y - 0.2);
  vec4 w = modelMatrix * vec4(p, 1.0); vW = w.xyz; gl_Position = projectionMatrix * viewMatrix * w;
}`;
/** A hanging sheet with slow folds. */
const VEIL_VERTEX = /* glsl */ `${HEAD}
in vec3 position; in vec2 uv; out vec2 vP; out vec3 vW;
void main() {
  vP = uv * 2.0 - 1.0;
  vec4 w = modelMatrix * vec4(position, 1.0);
  w.z += sin(vP.x * 7.0 + uTime * 5.0) * 0.28 + sin(vP.x * 17.0 - uTime * 7.0 + uSeed * 9.0) * 0.13 + vP.x * vP.x * 1.1;
  vW = w.xyz; gl_Position = projectionMatrix * viewMatrix * w;
}`;
const BELL_VERTEX = /* glsl */ `${HEAD}
in vec3 position; in vec3 normal; in vec2 uv; out vec2 vP; out vec3 vW; out vec3 vN;
void main() { vP = vec2(uv.x, position.y / 1.7); vec4 w = modelMatrix * vec4(position, 1.0); vW = w.xyz; vN = normalize(mat3(modelMatrix) * normal); gl_Position = projectionMatrix * viewMatrix * w; }`;
const SCREEN = /* glsl */ `${HEAD}
in vec3 position; in vec2 uv; out vec2 vP; out vec3 vW;
void main() { vP = uv * 2.0 - 1.0; vW = position; gl_Position = vec4(vP, 0.0, 1.0); }`;

const SHADERS = {
  /** Soft pool of light on the table. */
  glow: [FLAT, paint(`
    float r = length(vP), a = atan(vP.y, vP.x) / TAU;
    float n = nz(vec2(a * 2.0, r * 0.35 - uTime * 0.12) + uSeed).g;
    float f = pow(sat(1.0 - r), 2.2) * (0.75 + n * 0.6);
    o = vec4(mix(uB, uA, sat(f * 1.4)) * f, 0.0);`)],
  /** Pressure ring with split colors at its lips, so it reads as bent light. uP.x thickness. */
  shock: [FLAT, paint(`
    float r = length(vP), a = atan(vP.y, vP.x) / TAU;
    float n = nz(vec2(a * 3.0, uSeed)).r - 0.5, wide = uP.x * (1.0 - uK * 0.55);
    float R = 0.94 - wide * 0.4 + n * 0.01, x = (r - R) / wide;
    float lip = exp(-pow(x * 5.0, 2.0)), red = exp(-pow((x - 0.13) * 6.0, 2.0)), blue = exp(-pow((x + 0.13) * 6.0, 2.0));
    float tail = smoothstep(-1.0, 0.0, x) * smoothstep(0.12, 0.0, x);
    float streak = pow(nz(vec2(a * 12.0, r * 0.4 - uK * 0.6 + uSeed)).r, 2.0);
    float broken = 0.25 + 1.15 * smoothstep(0.25, 0.8, nz(vec2(a * 4.0, uSeed + uK * 0.12)).r);
    vec3 c = uA * lip * 0.8 + uA * vec3(1.3, 0.35, 0.2) * red * 0.55 + uA * vec3(0.2, 0.5, 1.4) * blue * 0.55 + uB * tail * tail * (0.35 + streak * 1.8);
    c *= broken;
    float dark = smoothstep(-0.9, -0.15, x) * smoothstep(0.02, -0.12, x) * 0.38;
    float f = pow(1.0 - uK, 1.25);
    o = vec4(c * f, dark * broken * f) * smoothstep(1.0, 0.98, r);`)],
  /** Broken table with light from below. uK reveal, uP.x heat. */
  crack: [FLAT, paint(`
    vec2 q = vP * 0.5 + 0.5; float r = length(vP);
    vec4 t = texture(uMap, q), deep = texture(uMap, q + vec2(0.0, 0.009));
    float edge = uK * 1.15 + (t.b - 0.5) * 0.3, on = smoothstep(edge, edge - 0.14, r);
    float line = smoothstep(0.35, 0.7, t.r) * on, wall = line * (1.0 - smoothstep(0.35, 0.7, deep.r));
    float pulse = 0.8 + 0.3 * nz(vP * 0.4 - uTime * 0.25).r, heat = uP.x * pulse;
    float cool = smoothstep(0.05, 0.9, heat);
    vec3 c = mix(uB, uA, smoothstep(0.0, 0.5, deep.r * (1.0 - r * 0.5)) * cool) * line * heat * (0.3 + 0.7 * cool);
    c = mix(c, uB * 0.25 * heat, wall * 0.7);
    float spill = (t.a * 0.35 + t.g * 0.4) * on * (1.0 - line);
    c += uB * spill * heat * 0.42;
    float dark = line * 0.95 + (t.a * 0.5 + t.g * 0.25) * on * (1.0 - heat * 0.35);
    o = vec4(c, sat(dark)) * smoothstep(1.0, 0.8, r);`)],
  /** Turning seal of light. uK draws it. uP.x symmetry, uP.y line width. */
  seal: [FLAT, paint(`
    float r = length(vP), a = atan(vP.y, vP.x), w = uP.y > 0.0 ? uP.y : 0.012, n = uP.x;
    float draw = smoothstep(0.0, 0.03, uK * 1.05 - fract((a + uSeed) / TAU));
    #define RING(R, W) exp(-pow((r - (R)) / (W), 2.0))
    float f = RING(0.9, w) + RING(0.84, w * 0.6) * 0.8 + RING(0.52, w * 0.8);
    float a1 = a + uTime * 0.7, k1 = fract(a1 * n * 2.0 / TAU);
    f += smoothstep(0.42, 0.46, k1) * smoothstep(0.58, 0.54, k1) * smoothstep(0.855, 0.865, r) * smoothstep(0.885, 0.875, r);
    float a2 = a - uTime * 0.5, best = 9.0;
    for (int i = 0; i < 2; i++) {
      float q = TAU / n, b = mod(a2 + float(i) * q * 0.5, q) - q * 0.5;
      best = min(best, abs(r * cos(b) - 0.82 * cos(q * 0.5)));
    }
    f += exp(-pow(best / (w * 0.7), 2.0)) * step(r, 0.83) * step(0.5, r);
    float dots = length(vec2((fract(a2 * n / TAU) - 0.5) * TAU / n * r, r - 0.67));
    f += smoothstep(w * 2.6, w * 1.8, dots) + exp(-dots * 26.0) * 0.25;
    float haze = pow(sat(1.0 - abs(r - 0.7) * 3.0), 2.0) * 0.12;
    o = vec4((uA * f + uB * (haze + f * 0.3)) * draw, 0.0);`)],
  /** Water rings with caustic light. */
  ripple: [FLAT, paint(`
    float r = length(vP); vec2 q = vP * 0.55;
    float n = nz(q + vec2(uTime * 0.05, uSeed)).b * nz(q * 1.3 - vec2(uTime * 0.06, 0.0)).b;
    float edge = uK, w = 0.0;
    for (int i = 0; i < 3; i++) { float R = edge - float(i) * 0.17; w += R > 0.0 ? exp(-pow((r - R) / 0.028, 2.0)) * (1.0 - float(i) * 0.28) : 0.0; }
    float in1 = smoothstep(edge, edge - 0.3, r), f = 1.0 - uK * uK;
    o = vec4(uA * (w * 0.8 + pow(n, 1.5) * in1 * 1.8) * f + uB * in1 * 0.25 * f, in1 * 0.15 * f);`)],
  /** Shaft of light. uP.x base width, uP.y top width, uP.z dust. */
  pillar: [AXIAL, paint(`
    float d = abs(vP.x), y = vP.y;
    float beam = pow(sat(1.0 - d), 1.8), core = exp(-d * d * 22.0);
    float n = nz(vec2(vP.x * 0.35 + uSeed, y * 0.4 - uTime * 0.22)).r, rays = nz(vec2(vP.x * 0.6 + uSeed + uTime * 0.025, 0.3)).r;
    float f = beam * (0.4 + rays * 0.9) * mix(1.0, n * 1.6, uP.z);
    float h = smoothstep(1.0, 0.15, y) * smoothstep(0.0, 0.16, y - (1.0 - sqrt(max(0.0, 1.0 - d * d))) * 0.05);
    o = vec4((uB * f * 0.7 + uA * (f * f * 0.35 + core * 0.16)) * h, 0.0);`)],
  /** Star-shaped burst of light. uP.x ray count. */
  flare: [BOARD, paint(`
    float r = length(vP), a = atan(vP.y, vP.x);
    float ray = pow(nz(vec2(a / TAU * floor(uP.x * 0.25), uSeed)).r, 3.0) * 2.2;
    float k = (1.0 - uK) * (1.0 - uK), f = exp(-r * (7.0 + uK * 8.0)) * 1.0 + ray * pow(sat(1.0 - r / (0.35 + 0.65 * sqrt(uK))), 2.0) * k;
    f += exp(-abs(vP.y) * 60.0) * pow(sat(1.0 - abs(vP.x)), 3.0) * 0.9;
    o = vec4((uB * f + uA * f * f * 0.8) * k * smoothstep(1.0, 0.7, r), 0.0);`)],
  /** Curved cut of light for heavy blows. */
  slash: [BOARD, paint(`
    vec2 q = vP; q.y += q.x * q.x * 0.28;
    float w = 0.16 * (1.0 - q.x * q.x) * (1.0 - uK), head = uK * 3.2 - 1.2;
    float on = smoothstep(head + 0.1, head - 0.2, q.x) * smoothstep(head - 2.4, head - 0.9, q.x);
    float d = abs(q.y) / max(w, 0.002), f = exp(-d * d * 3.0), g = exp(-abs(q.y) * 13.0) * 0.4;
    o = vec4((uA * f + uB * g) * on * smoothstep(1.0, 0.7, abs(q.x)), 0.0);`)],
  /** The carved sun. uK heat of the inlay. */
  sun: [FLAT, paint(`
    vec2 q = vP * 0.5 + 0.5, e = vec2(1.0 / 512.0, 0.0);
    vec4 t = texture(uMap, q);
    float hx = texture(uMap, q + e.xy).r - texture(uMap, q - e.xy).r, hy = texture(uMap, q + e.yx).r - texture(uMap, q - e.yx).r;
    float wear = nz(vP * 0.7 + uSeed).r, fine = nz(vP * 1.9).a;
    vec3 n = normalize(vec3(-hx * 5.0 - (wear - 0.5) * 0.3, -hy * 5.0 - (fine - 0.5) * 0.35, 1.0));
    vec3 l = normalize(vec3(-0.5, 0.65, 0.55)), h = normalize(l + vec3(0.0, 0.0, 1.0));
    vec3 gold = mix(vec3(0.42, 0.18, 0.05), vec3(1.0, 0.6, 0.2), smoothstep(0.2, 0.75, wear) * 0.6 + t.r * 0.4);
    vec3 c = gold * (0.16 + max(dot(n, l), 0.0) * 0.85) + vec3(1.0, 0.75, 0.42) * pow(max(dot(n, h), 0.0), 26.0) * 0.9;
    c *= 0.55 + t.r * 0.6;
    c += uA * t.g * uK * 1.2 + uB * t.b * uK * 0.55;
    c += uB * pow(sat(1.0 - length(vP) * 1.25), 2.0) * uK * 0.7;
    o = vec4(c * t.a, t.a);`)],
  /** Rays that turn behind a disc. */
  rays: [FLAT, paint(`
    float r = length(vP), a = atan(vP.y, vP.x) / TAU;
    float n = nz(vec2(a * 3.0 + uTime * 0.02, uSeed)).r * nz(vec2(a * 5.0 - uTime * 0.03, uSeed + 0.4)).r;
    float f = smoothstep(0.12, 0.55, n) * pow(sat(1.0 - r), 1.5) + exp(-r * 5.0) * 0.5;
    o = vec4((uB * f + uA * f * f) , 0.0);`)],
  /** Blood moon: a mottled disc with a wide corona. */
  moon: [BOARD, paint(`
    float r = length(vP) / 0.42; vec2 q = vP / 0.42;
    float z = sqrt(max(0.0, 1.0 - r * r)), disc = smoothstep(1.0, 0.975, r);
    vec2 s = q / (0.55 + z * 0.65);
    float m = nz(s * 0.32 + 0.2).g * 0.6 + nz(s * 0.8 + 0.5).r * 0.4, pits = nz(s * 0.45 + 0.7).b;
    float lit = smoothstep(-0.7, 0.9, dot(vec3(q, z), normalize(vec3(-0.5, 0.6, 0.7))));
    vec3 c = mix(uB * 0.35, uA, smoothstep(0.25, 0.8, m)) * (0.35 + lit * 0.9) - uB * pits * 0.12;
    c += uA * pow(1.0 - z, 3.0) * 0.5;
    float halo = (exp(-max(r - 1.0, 0.0) * 2.6) * 0.75) * (0.75 + 0.4 * nz(vec2(atan(q.y, q.x) / TAU * 2.0, r * 0.2 - uTime * 0.05)).r) * smoothstep(1.0, 0.55, length(vP));
    o = vec4(max(c, 0.0) * disc + uB * halo * (1.0 - disc), disc * 0.92);`)],
  /** Winged apparition from the painted sheet. uK is the wing beat, uP.x erosion. */
  wraith: [GHOST_VERTEX, paint(`
    vec4 t = texture(uMap, vP);
    float n = nz(vP * vec2(1.1, 0.8) + vec2(0.0, uTime * 0.22)).r, veil = nz(vP * vec2(0.5, 1.4) - vec2(0.0, uTime * 0.12)).b;
    float keep = smoothstep(uP.x - 0.2, uP.x + 0.15, n * 0.85 + 0.15 - (1.0 - smoothstep(0.0, 0.32, vP.y)) * 0.35 + 0.2);
    float body = t.r, rim = body * smoothstep(1.0, 0.45, t.b);
    float drift = 0.45 + 0.75 * n;
    vec3 c = uB * body * (0.1 + veil * veil * 0.55) + uA * rim * 0.42 * drift + uA * t.g * 0.34 * drift;
    c += uB * (t.b * 0.5 + t.a * 0.25) * (1.0 - body);
    o = vec4(c * keep, body * 0.72 * keep);`)],
  /** Translucent bell. uP.x erosion. */
  bell: [BELL_VERTEX, PAINT + `in vec3 vN; void main() {
    vec3 look = normalize(cameraPosition - vW), n = normalize(vN);
    float face = abs(dot(n, look)), rim = pow(1.0 - face, 2.4), y = vP.y, a = vP.x;
    float band = 0.0;
    band += smoothstep(0.012, 0.004, abs(y - 0.12)) + smoothstep(0.012, 0.004, abs(y - 0.17)) + smoothstep(0.012, 0.004, abs(y - 0.62)) + smoothstep(0.01, 0.003, abs(y - 0.72));
    float cell = fract(a * 16.0) - 0.5, arch = length(vec2(cell * 0.9, (y - 0.32) * 4.2 * (y > 0.32 ? 1.0 : 0.45)));
    band += smoothstep(0.05, 0.015, abs(arch - 0.36)) * step(0.19, y) * step(y, 0.6) * 0.8;
    float gem = length(vec2(cell, (y - 0.67) * 9.0)); band += smoothstep(0.24, 0.12, gem) * 0.8;
    float mist = nz(vec2(a * 2.0, y * 0.7 - uTime * 0.1)).r, keep = smoothstep(uP.x - 0.15, uP.x + 0.15, mist * 0.8 + 0.2);
    float spec = pow(max(dot(n, normalize(normalize(vec3(-0.5, 0.8, 0.4)) + look)), 0.0), 30.0);
    float flute = 0.75 + 0.25 * sin(a * TAU * 32.0) * smoothstep(0.78, 0.7, y);
    vec3 c = uB * (0.05 + mist * mist * 0.42) * flute + uA * rim * 0.55 * (0.5 + mist) + uA * band * 0.42 + vec3(1.0, 0.95, 0.85) * spec * 0.6;
    o = vec4(c * keep, (0.42 + rim * 0.3) * keep) * uFade * (gl_FrontFacing ? 1.0 : 0.4); }`],
  /** Bent light around an unlit star. Radius 1 is uP.z of the board; uP.xy tilt the disc, uK is disc heat. */
  hole: [BOARD, HEAD + `in vec2 vP; in vec3 vW; out vec4 o;
  void main() {
    vec2 q = vP * 6.4;
    float R = length(q), edge = smoothstep(6.4, 5.0, R);
    vec3 nrm = normalize(vec3(uP.x, uP.y, 1.0));
    vec3 p = vec3(q, 9.0), v = vec3(0.0, 0.0, -1.0), h = cross(p, v), col = vec3(0.0);
    float h2 = dot(h, h), trans = 1.0, hole = 0.0, seen = 0.0;
    vec3 e1 = normalize(cross(nrm, vec3(0.0, 1.0, 0.0))), e2 = cross(nrm, e1);
    for (int i = 0; i < 54; i++) {
      float r = length(p);
      if (r < 1.0) { hole = 1.0; break; }
      if (r > 14.0) break;
      float ds = clamp((r - 0.7) * 0.22, 0.05, 1.1);
      v -= 1.5 * h2 * p / (r * r * r * r * r) * ds;
      vec3 np = p + v * ds;
      float d0 = dot(p, nrm), d1 = dot(np, nrm);
      if (d0 * d1 < 0.0 && seen < 2.0) {
        seen += 1.0;
        vec3 c = mix(p, np, d0 / (d0 - d1)); float rr = length(c);
        if (rr > 1.7 && rr < 5.6) {
          float x = dot(c, e1), y = dot(c, e2), a = atan(y, x) / TAU, spin = uTime * 1.5 / pow(rr, 1.5);
          float n = nz(vec2(a * 2.0 + spin, rr * 0.22 + uSeed)).r * 0.65 + nz(vec2(a * 5.0 + spin * 2.0, rr * 0.7)).a * 0.35;
          float dens = smoothstep(1.7, 2.1, rr) * smoothstep(5.6, 2.8, rr) * smoothstep(0.18, 0.75, n + 0.25 * smoothstep(3.6, 2.0, rr));
          float hot = smoothstep(4.6, 1.8, rr), beam = 1.0 + 0.55 * dot(normalize(cross(nrm, c)), vec3(-1.0, 0.0, 0.0));
          vec3 em = mix(uB, uA, hot * hot) * (0.1 + hot * hot * 0.42) * beam;
          col += trans * em * dens * uK; trans *= 1.0 - dens * 0.55 * min(uK, 1.0);
        }
      }
      p = np;
    }
    float veil = exp(-max(R - 1.6, 0.0) * 0.75) * 0.8;
    float a = max(hole, max(1.0 - trans, veil * uP.z));
    o = vec4(col * edge, a * edge) * uFade;
  }`],
  /** Upright sheet of aurora light. */
  curtain: [VEIL_VERTEX, paint(`
    float y = vP.y * 0.5 + 0.5, x = vP.x;
    float folds = nz(vec2(x * 1.6 + uSeed, uTime * 0.05)).r, fine = nz(vec2(x * 5.0, y * 0.25 - uTime * 0.5)).r, vein = nz(vec2(x * 2.0, y * 0.5 - uTime * 0.35)).b;
    float h = pow(1.0 - y, 1.4) * (0.4 + folds * 1.1);
    float f = h * (0.35 + fine * 0.8) + vein * h * 0.5, foot = exp(-y * 26.0);
    float side = smoothstep(1.0, 0.75, abs(x));
    o = vec4((uB * f * 0.7 + uA * (f * f * f * 0.35 + foot * 0.75 * (0.4 + fine))) * side, f * 0.12 * side);`)],
  /** Electric or crystalline drum around a card. uP.x cells. */
  cage: [FLAT, paint(`
    float y = vP.y * 0.5 + 0.5, a = vP.x * 0.5 + 0.5;
    vec4 n = nz(vec2(a * 3.0, y * 0.5 + uTime * 0.6)), m = nz(vec2(a * 2.0 + uTime * 0.13, y * 0.7 - uTime * 0.4));
    float arc = smoothstep(0.08, 0.0, abs(n.r - m.g)) + smoothstep(0.03, 0.0, abs(n.g - m.r)) * 0.8;
    float bars = smoothstep(0.06, 0.02, abs(fract(a * uP.x) - 0.5) ) * 0.4;
    float rim = exp(-y * 14.0) + exp(-(1.0 - y) * 18.0), scan = 0.5 + 0.5 * sin(y * 90.0 - uTime * 24.0);
    float h = smoothstep(0.0, 0.05, y) * smoothstep(1.0, 0.9, y);
    o = vec4(uA * (arc * h + rim * 0.7 + bars * h * scan) + uB * (0.1 + 0.12 * scan) * h, 0.0);`)],
  /** Darkens the picture except around uP.xy (screen space); uP.z is the clear radius, uP.w the aspect. */
  dim: [SCREEN, paint(`
    float r = length((vP - uP.xy) * vec2(uP.w, 1.0));
    o = vec4(uB, 1.0) * mix(1.0, smoothstep(uP.z * 0.35, uP.z * 1.5, r), step(0.001, uP.z));`)],
} satisfies Record<string, [string, string]>;
export type PieceKind = keyof typeof SHADERS;

/** Draw order: decals under everything, dimming over the table, light on top. */
const ORDER: Partial<Record<PieceKind, number>> = {
  glow: -3, crack: -2, seal: 8, ripple: 8, shock: 9, dim: 5, rays: 20, sun: 21, moon: 20, wraith: 25, hole: 28, bell: 26, flare: 44, slash: 45,
};

function geometries() {
  const quad = new PlaneGeometry(2, 2), sheet = new PlaneGeometry(3.4, 2.133, 32, 14), veil = new PlaneGeometry(2, 2, 72, 1);
  const ground = new PlaneGeometry(2, 2).rotateX(-Math.PI / 2);
  const drum = new CylinderGeometry(1, 1, 1, 40, 1, true).translate(0, 0.5, 0);
  // Profile of the bell from lip to crown.
  const profile = [[1.06, 0], [1.02, 0.05], [0.92, 0.16], [0.8, 0.34], [0.7, 0.58], [0.63, 0.84], [0.58, 1.08], [0.5, 1.26], [0.34, 1.38], [0.12, 1.43], [0.1, 1.5], [0.17, 1.56], [0.17, 1.64], [0.06, 1.7], [0, 1.7]];
  const bell = new LatheGeometry(profile.map(([x, y]) => new Vector2(x, y)), 56);
  return { quad, veil, ground, sheet, drum, bell };
}
const SHAPE: Partial<Record<PieceKind, keyof ReturnType<typeof geometries>>> = {
  glow: "ground", shock: "ground", crack: "ground", seal: "ground", ripple: "ground", wraith: "sheet", cage: "drum", curtain: "veil", bell: "bell",
};

/** One large shape in use. Set the public fields each step, then `free` it. */
export class Piece {
  used = false;
  readonly mesh: Mesh<BufferGeometry, RawShaderMaterial>;
  /** Primary color, HDR. */
  readonly a = new Color();
  /** Secondary color. */
  readonly b = new Color();
  readonly p = new Vector4();
  private u: Record<string, IUniform>;

  constructor(readonly kind: PieceKind, geometry: BufferGeometry, shared: Record<string, IUniform>, map: IUniform) {
    const [vertexShader, fragmentShader] = SHADERS[kind];
    this.u = {
      ...shared, uMap: map, uK: { value: 0 }, uFade: { value: 1 }, uSeed: { value: 0 },
      uA: { value: this.a }, uB: { value: this.b }, uP: { value: this.p },
    };
    this.mesh = new Mesh(geometry, new RawShaderMaterial({
      glslVersion: GLSL3, vertexShader, fragmentShader, uniforms: this.u, transparent: true, depthWrite: false,
      depthTest: kind !== "dim", blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor, side: 2,
    }));
    this.mesh.frustumCulled = false;
    this.mesh.renderOrder = ORDER[kind] ?? 22;
    this.mesh.visible = false;
  }
  set k(v: number) { this.u.uK.value = v; }
  set fade(v: number) {
    this.u.uFade.value = v;
    this.mesh.visible = this.used && v > 0.002;
  }
  /** Drawn over the table instead of being cut by it. */
  set through(v: boolean) { this.mesh.material.depthTest = !v; }
  set seed(v: number) { this.u.uSeed.value = v; }
  colors(a: Color, b: Color = a, scale = 1) {
    this.a.copy(a).multiplyScalar(scale);
    this.b.copy(b).multiplyScalar(scale);
    return this;
  }
  free() {
    this.used = false;
    this.mesh.visible = false;
  }
}

export class Pieces {
  private geo = geometries();
  private pool: Piece[] = [];
  constructor(private root: Object3D, private shared: Record<string, IUniform>, private maps: Partial<Record<PieceKind, IUniform>>, private rand: () => number) {
    for (const kind of Object.keys(SHADERS) as PieceKind[]) this.make(kind);
  }
  private make(kind: PieceKind) {
    const piece = new Piece(kind, this.geo[SHAPE[kind] ?? "quad"], this.shared, this.maps[kind] ?? this.shared.uNoise);
    this.root.add(piece.mesh);
    this.pool.push(piece);
    return piece;
  }
  /** A shape reset to the origin with unit scale, invisible until `fade` is set. */
  take(kind: PieceKind): Piece {
    const piece = this.pool.find((p) => !p.used && p.kind === kind) ?? this.make(kind);
    piece.used = true;
    piece.mesh.position.set(0, 0, 0);
    piece.mesh.rotation.set(0, 0, 0);
    piece.mesh.scale.setScalar(1);
    piece.mesh.visible = false;
    piece.mesh.renderOrder = ORDER[kind] ?? 22;
    piece.p.set(0, 0, 0, 0);
    piece.through = kind === "dim" || kind === "moon";
    piece.k = 0;
    piece.seed = this.rand();
    return piece;
  }
  /** Every mesh once, for compiling ahead of the first use. */
  get meshes() {
    return this.pool.map((p) => p.mesh);
  }
  dispose() {
    for (const p of this.pool) {
      p.mesh.removeFromParent();
      p.mesh.material.dispose();
    }
    for (const g of Object.values(this.geo)) g.dispose();
  }
}
