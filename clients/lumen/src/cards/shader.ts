// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardStyle } from "../contracts";

export const STYLE_INDEX: Record<CardStyle, number> = { standard: 0, borderless: 1, comic: 2, glass: 3, retro: 4 };

/** Shape, color and noise helpers shared by the body, the back and the aura. */
export const COMMON = /* glsl */ `
uniform sampler2D uNoise;
uniform float uTime, uMorph, uToken, uSeed, uHues, uDissolve;
uniform vec2 uHalf;
uniform vec3 uCol[3];
uniform vec3 uBurn;
float sat(float x) { return clamp(x, 0.0, 1.0); }
vec3 toLinear(vec3 c) { return mix(c / 12.92, pow((max(c, 0.0) + 0.055) / 1.055, vec3(2.4)), step(vec3(0.04045), c)); }
float luma(vec3 c) { return dot(c, vec3(0.2126, 0.7152, 0.0722)); }
mat2 turn(float a) { float s = sin(a), c = cos(a); return mat2(c, -s, s, c); }
/* Explicit level, so it is safe inside any branch. */
float gFine = 0.0;
vec4 noise(vec2 p) { return textureLod(uNoise, p, gFine); }
/* Distance to the outline, positive inside. */
float edge(vec2 p) {
  vec2 a = abs(p);
  if (uToken > 0.5) return min(min(uHalf.x - a.x, uHalf.y - a.y), (uHalf.x + uHalf.y - mix(0.085, 0.15, uMorph) - a.x - a.y) * 0.70710678);
  vec2 q = a - uHalf + 0.055;
  return 0.055 - length(max(q, 0.0)) - min(max(q.x, q.y), 0.0);
}
vec3 hue(float x) {
  if (uHues < 1.5) return uCol[0];
  if (uHues < 2.5) return mix(uCol[0], uCol[1], smoothstep(0.32, 0.68, x));
  return mix(mix(uCol[0], uCol[1], smoothstep(0.15, 0.42, x)), uCol[2], smoothstep(0.58, 0.85, x));
}
vec3 rainbow(float t) { return 0.5 + 0.5 * cos(6.2831853 * (t + vec3(0.0, 0.33, 0.67))); }
/* What polished metal sees: a dark room, a soft box above and a narrow strip light. */
float studio(vec3 n, vec3 v) {
  vec3 r = reflect(-v, n);
  float up = r.y * 0.5 + 0.5;
  return 0.16 + 0.95 * smoothstep(0.45, 0.98, up) + 0.9 * smoothstep(0.16, 0.0, abs(r.x * 0.9 + r.z * 0.25 - 0.22)) * smoothstep(0.2, 0.7, up)
    + 0.35 * smoothstep(0.35, 0.0, up);
}
/* Burning away. x: burned, y: glowing front, z: char. */
vec3 burning(vec2 p) {
  if (uDissolve <= 0.001) return vec3(0.0);
  float n = noise(p * 0.42 + uSeed).r * 0.62 + noise(p * 1.3 - uSeed).g * 0.26 + (p.y / uHalf.y * 0.5 + 0.5) * 0.3;
  float d = n - mix(0.26, 1.16, uDissolve);
  return vec3(step(d, 0.0), smoothstep(0.055, 0.0, d), smoothstep(0.2, 0.02, d));
}
`;

export const VERTEX_PARS = /* glsl */ `
uniform vec3 uScale;
uniform vec2 uHalf;
uniform float uToken, uMorph;
varying vec3 vP, vV, vN, vX, vY, vZ;
`;
/** Corners keep their radius while the mesh is scaled between card and tile. */
export const VERTEX_NORMAL = /* glsl */ `vec3 objectNormal = normal * uScale;`;
export const VERTEX_BODY = /* glsl */ `
vec3 transformed = position;
vP = vec3(position.x, position.y + sign(position.y) * (uHalf.y - 0.7), position.z * uScale.z);
if (uToken > 0.5) {
  /* The cut corners are small on the printed card and bold on the tile. */
  float grow = 0.065 * (1.0 - uMorph);
  if (abs(vP.x) > 0.45) vP.y += sign(vP.y) * grow; else vP.x += sign(vP.x) * grow;
}
transformed.xy = vec2(vP.x, vP.y / uScale.y);
vN = normal;
vV = (inverse(modelMatrix) * vec4(cameraPosition, 1.0)).xyz * uScale - vP;
vX = normalize(modelMatrix[0].xyz);
vY = normalize(modelMatrix[1].xyz);
vZ = normalize(modelMatrix[2].xyz);
`;

/** The printed side. Writes gAlbedo, gGlow, gNormal (card space), gRough, gMetal. */
export function frontShader(style: number, steps: number): string {
  return /* glsl */ `
#define STYLE ${style}
#define STEPS ${steps}
uniform sampler2D uArt, uDepth, uInk, uTile, uRelief, uCells;
uniform float uFoil, uTap, uLand;
uniform vec2 uReady;
uniform vec4 uS0, uS1, uS2, uFlash, uHaloTint;
uniform vec3 uPointer;
varying vec3 vP, vV, vN, vX, vY, vZ;
${COMMON}
vec3 gAlbedo, gGlow, gNormal;
float gRough, gMetal;

const float PIVOT = 0.55;
vec2 artUv(vec2 q) { return vec2(q.x, q.y / 1.4) / 1.05 + 0.5; }
vec4 hexa(vec2 p) {
  const vec2 s = vec2(1.0, 1.7320508);
  vec4 c = floor(vec4(p, p - vec2(0.5, 1.0)) / s.xyxy) + 0.5;
  vec4 h = vec4(p - c.xy * s, p - (c.zw + 0.5) * s);
  vec4 r = dot(h.xy, h.xy) < dot(h.zw, h.zw) ? vec4(h.xy, c.xy) : vec4(h.zw, c.zw + 0.5);
  vec2 a = abs(r.xy);
  return vec4(0.5 - max(dot(a, s * 0.5), a.x), r.zw, 0.0);
}
/* Looks through the card into the picture. Returns the place that is seen and its nearness. */
vec2 look(vec2 q, vec2 S, float lod, out float h) {
#if STEPS < 2
  h = textureLod(uDepth, artUv(q), lod).r;
  vec2 r = q + S * (h - PIVOT);
  h = textureLod(uDepth, artUv(r), lod).r;
  return r;
#else
  float dz = 1.0 / float(STEPS), z = 1.0, before = 0.0, under = 0.0;
  h = 1.0;
  for (int i = 0; i < STEPS; i++) {
    float d = textureLod(uDepth, artUv(q + S * (z - PIVOT)), lod).r;
    under = d - z;
    if (under >= 0.0) break;
    before = under;
    z -= dz;
  }
  if (z < 0.999) z += dz * sat(under / max(under - before, 1e-4));
  h = z;
  return q + S * (z - PIVOT);
#endif
}
vec3 frosted(vec2 uv) {
  return 0.25 * (textureLod(uArt, uv + vec2(0.021, 0.008), 4.3).rgb + textureLod(uArt, uv + vec2(-0.008, 0.019), 4.3).rgb
    + textureLod(uArt, uv + vec2(-0.021, -0.008), 4.3).rgb + textureLod(uArt, uv + vec2(0.008, -0.019), 4.3).rgb);
}

void paintFront() {
  vec2 p = vP.xy;
  float ed = edge(p), m = uMorph, card = 1.0 - m;
  vec3 V = normalize(vV);
  vec2 slope = V.xy / max(V.z, 0.3);
  slope /= 1.0 + 0.32 * length(slope);
  vec2 q = p + vec2(0.0, 0.119 * m);
  vec2 inkUv = vec2(q.x, q.y / 1.4) + 0.5;
  vec2 dx = dFdx(q), dy = dFdy(q);
  float pixel = max(length(dx), length(dy));
  float lod = max(log2(pixel * 330.0), 1.7);
  gFine = max(log2(pixel * 380.0), 0.0);
  vec2 light = normalize(vec2(-0.55, 0.8) + uPointer.xy * uPointer.z * 2.0);

  /* ---- the picture ---- */
#if STYLE == 1
  float reach = 0.13;
#elif STYLE == 4
  float reach = 0.04;
#else
  float reach = 0.1;
#endif
  float h;
  vec2 at = look(q, slope * reach, lod, h);
  vec2 uv = artUv(at), tx = vec2(dx.x, dx.y / 1.4), ty = vec2(dy.x, dy.y / 1.4);
  vec3 art = textureGrad(uArt, uv, tx, ty).rgb;
  vec2 px = vec2(1.0, 0.714) * max(pixel, 0.0022);
  vec4 dn = vec4(textureLod(uDepth, uv + vec2(px.x, 0.0), lod).r, textureLod(uDepth, uv - vec2(px.x, 0.0), lod).r,
                 textureLod(uDepth, uv + vec2(0.0, px.y), lod).r, textureLod(uDepth, uv - vec2(0.0, px.y), lod).r);
  vec2 lean = vec2(dn.y - dn.x, dn.w - dn.z);
  float relight = clamp(dot(lean, light) * 3.2, -0.35, 0.8);
  gGlow = vec3(0.0);
  vec2 bump = vec2(0.0);
  gRough = 0.5;
  gMetal = 0.0;
  float grey = luma(art);

#if STYLE == 0 || STYLE == 1
  art *= 1.0 + relight * 0.7;
  /* Room for the film curve: a touch darker and richer than the painting. */
  art = max(mix(vec3(luma(art)), art, 1.14), 0.0) * 0.86;
  /* The far picture sits in the shade of the frame. */
  float well = min(ed, 0.2);
  art *= mix(1.0, smoothstep(0.0, 0.16, well), 0.4 * (1.0 - h));
#endif
#if STYLE == 1
  {
    float sweep = fract(dot(p, vec2(0.34, 0.2)) + slope.x * 0.55 - slope.y * 0.25 + uPointer.x * 0.2 + uTime * 0.045 + uSeed);
    float bandy = smoothstep(0.32, 0.5, sweep) * smoothstep(0.68, 0.5, sweep);
    art += rainbow(sweep * 1.4 + h * 0.6) * bandy * (0.05 + 0.28 * h * grey + 0.12 * abs(lean.x + lean.y) * 8.0);
  }
#endif
#if STYLE == 2
  {
    vec2 o = vec2(1.0, 0.714) * max(0.0032, pixel * 1.1);
    float l0 = luma(textureLod(uArt, uv + vec2(o.x, 0.0), lod).rgb), l1 = luma(textureLod(uArt, uv - vec2(o.x, 0.0), lod).rgb);
    float l2 = luma(textureLod(uArt, uv + vec2(0.0, o.y), lod).rgb), l3 = luma(textureLod(uArt, uv - vec2(0.0, o.y), lod).rgb);
    vec2 g = sqrt(max(vec2(l0, l2), 0.0)) - sqrt(max(vec2(l1, l3), 0.0));
    float rim = length(lean);
    float ink = max(smoothstep(0.055, 0.16, rim), smoothstep(0.13, 0.3, length(g)));
    float tone = pow(sat(grey), 0.4545);
    vec3 flatly = textureLod(uArt, uv, max(lod, 2.0)).rgb;
    float ft = pow(sat(luma(flatly)), 0.4545);
    float steps = floor(ft * 4.0 + 0.5) / 4.0;
    vec3 body = flatly / max(luma(flatly), 0.02);
    body = max(mix(vec3(1.0), body, 1.45), 0.0);
    vec3 pop = body * pow(max(steps * 0.86 + 0.17, 0.0), 2.2);
    float freq = 74.0, blur = pixel * freq * 1.4;
    vec2 cell = turn(0.62) * at * freq;
    float dotty = length(fract(cell) - 0.5);
    float size = clamp((0.62 - tone) * 0.95, 0.0, 0.62);
    float shade = smoothstep(size + 0.06 + blur, size - 0.06 - blur, dotty) * step(0.02, size);
    pop = mix(pop, pop * 0.26, shade * (1.0 - smoothstep(0.4, 1.2, blur) * 0.6));
    float gleam = smoothstep(0.3 + blur, 0.2 - blur, dotty) * smoothstep(0.74, 0.86, tone);
    pop = mix(pop, vec3(1.0, 0.98, 0.9), gleam * 0.7);
    art = mix(pop, vec3(0.012, 0.008, 0.014), ink);
  }
#elif STYLE == 3
  {
    vec4 pane = texture(uCells, uv);
    vec3 cell = toLinear(pane.rgb);
    float far = pane.a * 10.6;
    float line = 1.05 + 0.6 * smoothstep(0.004, 0.011, pixel);
    vec3 soft = textureLod(uArt, uv, max(lod, 1.6)).rgb;
    vec3 body = mix(cell, soft, 0.42);
    float lb = luma(body);
    body = max(mix(vec3(lb), body, 1.55), 0.0);
    /* Hand-blown: seeds, streaks and a brighter middle. */
    vec4 grain = noise(at * 1.7 + cell.rg);
    body *= 0.72 + 0.62 * grain.r + 0.2 * smoothstep(1.0, 8.0, far);
    float beam = smoothstep(0.55, 0.0, abs(dot(at, vec2(0.86, 0.5)) - 0.42 * sin(uTime * 0.23 + uSeed) - slope.x * 0.5));
    float lamp = 0.85 + 0.75 * beam;
    float lead = smoothstep(line + 0.75, line - 0.35, far);
    art = body * lamp * 1.2 / (1.0 + 0.9 * lb);
    gGlow += body * lb * (0.35 + 1.1 * beam) / (1.0 + 7.0 * lb) * (1.0 - lead);
    float round = sat(far / line);
    vec3 came = vec3(0.045, 0.045, 0.058) + vec3(0.2, 0.21, 0.26) * smoothstep(0.55, 0.05, round) * (0.6 + 0.8 * beam);
    art = mix(art, came, lead);
    gGlow *= 1.0 - lead;
    h = mix(h, 0.5, lead);
  }
#elif STYLE == 4
  {
    float tone = pow(sat(grey * 0.78), 0.4545);
    /* Four inks on cream stock, with an engraver's line in the shadows. */
    vec3 paper = vec3(0.86, 0.74, 0.53), dark = vec3(0.045, 0.026, 0.022);
    vec3 mid = mix(vec3(0.33, 0.16, 0.085), uCol[0] * 0.55, 0.42), wash = mix(vec3(0.62, 0.42, 0.22), hue(q.x + 0.5) * 0.8, 0.4);
    float grain = (noise(at * 2.6).a - 0.5) * 0.13;
    float t = tone + grain;
    vec3 press = mix(dark, mid, smoothstep(0.17, 0.33, t));
    press = mix(press, wash, smoothstep(0.42, 0.52, t));
    press = mix(press, paper, smoothstep(0.66, 0.8, t));
    vec3 own = art / max(grey, 0.03) * luma(press);
    art = mix(press, own * vec3(1.05, 0.96, 0.8), 0.46);
    float freq = 105.0, blur = pixel * freq;
    float hatch = abs(fract((at.x * 0.55 + at.y + lean.x * 0.12) * freq) - 0.5) * 2.0;
    float weight = sat((0.52 - t) * 1.7);
    art = mix(art, dark, smoothstep(1.0 - weight - 0.2 - blur, 1.0 - weight + 0.2 + blur, hatch) * 0.55 * step(0.01, weight) * (1.0 - sat(blur - 0.6)));
    art *= 0.9 + 0.22 * noise(p * 1.9).g;
  }
#endif

  /* ---- foil ---- */
  if (uFoil > 0.01) {
    float film = slope.x * 1.15 + slope.y * 0.85 + dot(p, vec2(0.5, 0.36)) + h * 0.55 + noise(p * 0.5 + uSeed).r * 0.55 + uPointer.x * 0.35;
    vec3 iris = rainbow(film * 1.5);
    float crest = 0.35 + 0.65 * pow(0.5 + 0.5 * cos(film * 6.2831 * 0.75), 2.0);
    float gl = luma(art);
    art = mix(art, art * (0.55 + 1.15 * iris) + iris * 0.09, uFoil * 0.62 * crest);
    vec2 grid = p * 58.0;
    vec2 id = floor(grid);
    vec4 rnd = textureLod(uNoise, (id * 7.0 + 0.5) / 512.0, 0.0);
    vec2 facet = vec2(textureLod(uNoise, (id.yx * 5.0 + 3.5) / 512.0, 0.0).a, rnd.a) * 2.0 - 1.0;
    float tw = pow(sat(1.0 - length(facet - slope * 1.3 - vec2(sin(uTime * 0.5 + rnd.a * 40.0), cos(uTime * 0.41 + rnd.a * 30.0)) * 0.35)), 6.0);
    vec2 star = abs(fract(grid) - 0.5);
    float spark = tw * smoothstep(0.42, 0.0, length(star)) * smoothstep(0.55, 0.0, star.x * star.y * 30.0) * smoothstep(0.016, 0.006, pixel);
    gGlow += (iris * 0.4 + 0.8) * spark * 4.0 * uFoil * (0.25 + gl);
  }

  /* ---- printed layer ---- */
  float inked = 0.0, face = card * uReady.x;
  vec3 col = art;
#if STYLE == 2 || STYLE == 4
  gGlow *= 0.6;
#endif
  if (face > 0.004) {
    vec4 rel = texture(uRelief, inkUv);
    vec4 ink = texture(uInk, inkUv, -0.7) * face;
    /* The nearest parts of the picture reach over the metal, never over a plate. */
    float over = 0.0;
#if STYLE == 0 || STYLE == 3
    float window = smoothstep(0.36, 0.40, inkUv.y) * smoothstep(0.885, 0.87, inkUv.y);
    over = smoothstep(0.76, 0.86, h) * window * (STYLE == 3 ? 0.0 : 1.0);
#endif
    float pane = rel.a * face * (1.0 - over);
    if (pane > 0.004) {
      vec3 blurred = frosted(artUv(q + slope * -0.05));
      col = mix(col, blurred * 1.1 + 0.004, pane);
      gGlow *= 1.0 - pane;
      gRough = mix(gRough, 0.22, pane);
    }
    ink *= 1.0 - over;
    vec3 tint = toLinear(ink.rgb / max(ink.a, 1e-3));
    bump = (rel.rg - 0.5019) * 2.0 * face * (1.0 - over);
    float metal = rel.b * face * (1.0 - over) * step(0.2, ink.a);
    vec3 n = normalize(vec3(bump * 1.5, 1.0));
    vec3 nw = normalize(vX * n.x + vY * n.y + vZ * n.z), vw = normalize(vX * V.x + vY * V.y + vZ * V.z);
    float gleam = studio(nw, vw);
#if STYLE == 3
    tint *= mix(1.0, 0.55 + gleam * 0.8, metal);
#else
    tint *= mix(1.0, 0.42 + gleam * 0.95, metal);
#endif
#if STYLE == 2 || STYLE == 4
    tint *= 1.18;
#endif
    gGlow *= 1.0 - ink.a;
    col = mix(col, tint, ink.a);
    gMetal = metal * 0.3;
    inked = ink.a;
    /* Clear coat over the glass plates. */
    float coat = smoothstep(0.06, 0.0, abs(dot(p, vec2(0.8, -0.6)) - slope.x * 0.9 + 0.2)) + 0.4 * smoothstep(0.02, 0.0, abs(dot(p, vec2(0.8, -0.6)) - slope.x * 0.9 + 0.1));
    col += coat * pane * 0.035;
  }

  /* ---- live state, only on the table ---- */
  float trample = uS1.y * m;
  if (m > 0.01) {
    vec2 c = p;
    float lum = luma(col);
    col = mix(col, vec3(lum) * vec3(0.86, 0.92, 1.05), uTap * 0.5 * m) * (1.0 - uTap * 0.28 * m);
    float t = uTime + uSeed * 20.0;
    if (uS2.x > 0.004) {
      float r = length(c), a = 1.5 * (1.0 - r) + t * 0.13;
      vec2 w = turn(a) * c;
      float n1 = noise(w * 0.42 + vec2(t * 0.012, 0.0)).r, n2 = noise(turn(-a * 0.6) * c * 0.9 - vec2(0.0, t * 0.03)).r;
      float mist = smoothstep(0.78, 1.45, n1 + n2 * 0.75 + r * 0.32) * uS2.x * m;
      col = mix(col, vec3(luma(col)) * vec3(0.72, 0.82, 1.0), 0.55 * uS2.x * m);
      col = mix(col, vec3(0.62, 0.73, 0.9), mist * 0.6);
      gGlow *= 1.0 - 0.6 * uS2.x;
    }
    if (uS1.w > 0.004) col = mix(col, col * vec3(0.95, 0.4, 0.36), uS1.w * smoothstep(0.1, 0.5, p.y) * 0.75);
    if (uS0.x > 0.004) {
      vec2 f = vec2(p.x, p.y - t * 0.05);
      float n = noise(f * 0.8).r * 0.7 + noise(f * 1.9 + 0.3).g * 0.3;
      float v = smoothstep(0.24, 0.0, ed - (n - 0.42) * 0.3) * uS0.x * m;
      col = mix(col, col * vec3(0.32, 0.62, 0.2), v * 0.8);
      gGlow += vec3(0.16, 1.0, 0.1) * v * (0.18 + 1.0 * smoothstep(0.09, 0.02, ed) * n);
    }
    if (uS0.y > 0.004) {
      float beat = 0.55 + 0.45 * sin(t * 2.4);
      float ring = smoothstep(0.045, 0.0, abs(ed - 0.34 * (1.0 - fract(t * 0.38))));
      gGlow += vec3(1.0, 0.6, 0.16) * uS0.y * m * (smoothstep(0.2, 0.0, ed) * 0.42 * beat + ring * 0.2 * smoothstep(0.34, 0.1, ed));
    }
    if (uS1.z > 0.004) {
      float s = noise(vec2(p.x * 2.3, p.y * 0.11 + t * 0.55)).g * noise(vec2(p.x * 4.1 + 0.4, p.y * 0.17 + t * 0.8)).r;
      gGlow += vec3(1.0, 0.3, 0.05) * smoothstep(0.4, 0.62, s) * uS1.z * m * (0.25 + 0.95 * smoothstep(0.1, 0.5, abs(p.x)));
    }
    if (uS0.w > 0.004) {
      vec2 g = (p + slope * 0.07) * 4.2;
      vec3 bary = vec3(g.y, g.x * 0.866 - g.y * 0.5, -g.x * 0.866 - g.y * 0.5) * 1.15;
      vec3 id = floor(bary), fr = abs(fract(bary) - 0.5);
      float line = smoothstep(0.045 + pixel * 5.0, 0.0, 0.5 - max(fr.x, max(fr.y, fr.z)));
      float rnd = fract(sin(dot(id, vec3(12.9, 78.2, 37.7))) * 4375.5);
      float glint = pow(0.5 + 0.5 * cos(6.2831 * (rnd + slope.x * 0.9 + t * 0.09)), 6.0);
      float veil = smoothstep(0.62, 0.05, ed + 0.12);
      col = mix(col, col * vec3(0.66, 0.9, 1.25), 0.4 * uS0.w * m);
      gGlow += vec3(0.2, 0.55, 1.0) * uS0.w * m * (line * 0.42 * veil + glint * 0.24 * veil);
    }
    if (uS0.z > 0.004) {
      vec4 hx = hexa((p + slope * 0.09) * 7.0);
      float line = smoothstep(0.07 + pixel * 8.0, 0.0, hx.x);
      float wave = pow(0.5 + 0.5 * sin(dot(hx.yz, vec2(0.7, 0.45)) - t * 1.6), 10.0);
      float rnd = fract(sin(dot(hx.yz, vec2(12.9898, 78.233))) * 43758.5453);
      float veil = 0.3 + 0.7 * smoothstep(0.34, 0.02, ed);
      gGlow += vec3(1.0, 0.7, 0.3) * uS0.z * m * (line * (0.3 + 1.5 * wave) * veil + wave * 0.16 * rnd + smoothstep(0.02, 0.0, abs(ed - 0.07)) * 0.3);
    }
    if (uS1.x > 0.004) {
      float cyc = fract(t * 0.36);
      for (int i = 0; i < 2; i++) {
        float on = sat(uS1.x - float(i)), go = (cyc - float(i) * 0.11) * 3.4;
        float along = dot(p, vec2(0.7071, 0.7071)), across = dot(p, vec2(-0.7071, 0.7071)) * (i == 0 ? 1.0 : -1.0);
        if (i == 1) { along = dot(p, vec2(-0.7071, 0.7071)); across = dot(p, vec2(0.7071, 0.7071)); }
        float head = mix(-0.9, 0.95, sat(go));
        float trail = smoothstep(head - 0.95, head, along) * step(along, head) * smoothstep(1.25, 0.8, go);
        float wide = 0.028 * trail + 0.001;
        gGlow += vec3(0.86, 0.93, 1.0) * on * m * (smoothstep(wide, 0.0, abs(across - 0.05)) * trail * 2.2 + exp(-abs(across - 0.05) * 22.0) * trail * 0.3);
      }
    }
    if (uS2.y > 0.004) {
      float w = uS2.y, d = noise(p * 0.36 + uSeed * 0.7 + 0.13).b, patchy = noise(p * 0.7 + uSeed).r + (0.35 - length(p - vec2(0.12, 0.05))) * 0.6;
      float mask = smoothstep(0.92 - w * 0.75, 1.08 - w * 0.75, patchy + 0.12) * m;
      float width = 0.07 + 0.13 * w;
      col = mix(col, vec3(0.02, 0.005, 0.005), smoothstep(width * 2.3, width, d) * mask * 0.92);
      gGlow += vec3(1.0, 0.13, 0.03) * smoothstep(width, 0.0, d) * mask * (2.0 + 0.7 * sin(t * 3.0)) + vec3(0.5, 0.02, 0.0) * smoothstep(width * 5.0, 0.0, d) * mask * 0.35;
    }
    /* Printed tile layer on top, so numbers stay readable. */
    vec4 label = texture(uTile, p + 0.5, -0.7) * smoothstep(0.35, 1.0, m) * uReady.y;
    col = mix(col, toLinear(label.rgb / max(label.a, 1e-3)) * (1.0 - uTap * 0.25), label.a);
    gGlow *= 1.0 - label.a * 0.92;
    inked = max(inked, label.a);
  }

  /* ---- the rim ---- */
  vec3 n = vec3(bump * 1.5, 1.0);
  vec2 g = vec2(edge(p + vec2(0.003, 0.0)) - edge(p - vec2(0.003, 0.0)), edge(p + vec2(0.0, 0.003)) - edge(p - vec2(0.0, 0.003)));
  vec2 outward = -g / max(length(g), 1e-4);
  float wide = mix(0.021, 0.046, m) + trample * 0.03 + uToken * m * 0.012 - uLand * m * 0.014;
#if STYLE == 1
  wide *= 0.62;
#endif
  float k = sat(ed / wide), body = smoothstep(wide + pixel, wide - pixel * 0.5, ed);
  if (abs(vN.z) < 0.9) body = 1.0;
  if (body > 0.0) {
    /* A chunky half-round moulding with an inner step. */
    float tip = vN.z > 0.9 ? mix(0.95, -0.55, smoothstep(0.1, 1.0, k)) * mix(1.0, 0.0, smoothstep(0.28, 0.42, k) * smoothstep(0.72, 0.58, k)) : 0.0;
    vec3 nr = vN.z > 0.9 ? normalize(vec3(outward * tip, 1.0)) : normalize(vN);
    vec3 nw = normalize(vX * nr.x + vY * nr.y + vZ * nr.z), vw = normalize(vX * V.x + vY * V.y + vZ * V.z);
    vec3 base = hue(p.x + 0.5);
    float gleam = studio(nw, vw), brushed = 0.86 + 0.28 * noise(p * vec2(0.6, 2.6)).g;
    vec3 rim = base * brushed * (0.16 + 0.8 * gleam);
#if STYLE == 0
    rim = mix(rim, base * 0.05, smoothstep(0.74, 0.92, k) * step(0.9, vN.z));
#elif STYLE == 1
    rim = mix(base, vec3(0.9), 0.6) * (0.25 + 0.9 * gleam);
#elif STYLE == 2
    rim = mix(vec3(0.012, 0.009, 0.014), vec3(0.9, 0.85, 0.72), step(0.42, k) * step(k, 0.99) * m) + 0.05 * gleam;
    rim = mix(rim, vec3(0.012), card);
#elif STYLE == 3
    rim = vec3(0.1, 0.1, 0.13) * (0.3 + 1.3 * gleam) + base * 0.12 * smoothstep(0.5, 1.0, k);
#elif STYLE == 4
    rim = mix(vec3(0.17, 0.09, 0.045), uCol[0] * 0.24, 0.35) * brushed * (0.55 + 0.6 * gleam);
    rim = mix(rim, vec3(0.62, 0.5, 0.3), smoothstep(0.08, 0.0, abs(k - 0.62)) * 0.7 * m);
#endif
    if (trample > 0.01) {
      float d = noise(p * 0.55 + uSeed).b, rough = noise(p * 2.3).g;
      vec3 stone = mix(vec3(0.2, 0.16, 0.13), base * 0.4, 0.35) * (0.35 + 0.9 * rough) * (0.4 + gleam);
      stone *= smoothstep(0.06, 0.3, d) * 0.85 + 0.15;
      rim = mix(rim, stone, trample * 0.88);
      gGlow += vec3(1.0, 0.36, 0.08) * smoothstep(0.14, 0.0, d) * trample * body * 0.9;
    }
    if (uToken > 0.5) rim *= 0.75 + 0.5 * step(0.5, fract((p.x + p.y) * 14.0)) * step(0.35, k) * step(k, 0.8);
    rim *= 1.0 - 0.3 * uTap * m;
    rim = mix(rim, rim * vec3(0.3, 0.85, 0.28), uS0.x * m * 0.75);
    float mist = uS2.x * m;
    rim = mix(rim, vec3(luma(rim)) * vec3(0.8, 0.9, 1.1), mist * 0.5);
    col = mix(col, rim, body);
    gGlow *= 1.0 - body * (trample > 0.01 ? 0.0 : 0.85);
    gGlow += (vec3(0.04, 0.6, 0.02) * uS0.x * 0.3 + vec3(1.0, 0.6, 0.15) * uS0.y * (0.5 + 0.35 * sin(uTime * 2.4 + uSeed * 48.0)) * 0.6 + vec3(1.0, 0.85, 0.55) * uS0.z * gleam * 0.12) * body * m;
    gGlow += uHaloTint.rgb * uHaloTint.a * body * (0.2 + 0.45 * smoothstep(0.8, 0.1, k));
    n = nr;
    gRough = mix(gRough, 0.34, body);
    gMetal = mix(gMetal, 0.35, body);
  }
  col *= 1.0 - 0.5 * (1.0 - body) * smoothstep(wide + 0.028, wide, ed) * mix(0.35, 1.0, m);
  /* A watchful eye set into the upper rim. */
  if (uS2.w * m > 0.01) {
    vec2 e = p - vec2(0.0, uHalf.y - 0.03);
    float lid = 0.026 * (1.0 - smoothstep(0.96, 0.985, sin(uTime * 0.9 + uSeed * 30.0)) * 0.9);
    float almond = lid * (1.0 - pow(abs(e.x) / 0.068, 2.0)) - abs(e.y);
    float in_ = smoothstep(-0.002, 0.003, almond), rimmed = smoothstep(-0.013, -0.008, almond + 0.0);
    vec2 iris = e - vec2(0.02 * sin(uTime * 0.7 + uSeed * 9.0), 0.0);
    float pupil = length(iris);
    vec3 eye = mix(vec3(1.0, 0.82, 0.35) * 1.5, vec3(0.03, 0.015, 0.0), smoothstep(0.012, 0.009, pupil));
    col = mix(col, vec3(0.03, 0.02, 0.015), rimmed * uS2.w * m);
    gGlow = mix(gGlow, eye * 0.9, in_ * uS2.w * m);
  }
  /* A glass bead of light follows the pointer. */
  if (uPointer.z > 0.004) {
    vec2 to = p - uPointer.xy * uHalf;
    gGlow += (0.05 + 0.1 * uFoil) * exp(-dot(to, to) * 9.0) * uPointer.z * (0.4 + col) * (1.0 - inked * 0.6);
  }

  vec3 fire = burning(p);
  if (fire.x > 0.5) discard;
  col *= 1.0 - fire.z * 0.92;
  gGlow = gGlow * (1.0 - fire.z) + (uBurn * 5.0 + vec3(1.2, 0.8, 0.4)) * pow(fire.y, 1.6);
  gGlow += uFlash.rgb * uFlash.a * uFlash.a * (0.9 + 1.5 * smoothstep(0.2, 0.0, ed));
  col = mix(col, uFlash.rgb, uFlash.a * 0.7);
  gAlbedo = col;
  gNormal = normalize(n);
}`;
}

/** The sleeve side of the body. Same outputs as the front. */
export function backShader(sleeve: number, art: string): string {
  return /* glsl */ `
#define SLEEVE ${sleeve}
uniform vec4 uFlash, uHaloTint;
uniform vec3 uPointer;
varying vec3 vP, vV, vN, vX, vY, vZ;
${COMMON}
vec3 gAlbedo, gGlow, gNormal;
float gRough, gMetal;
${art}
void paintFront() {
  vec2 p = vP.xy;
  vec3 V = normalize(vV);
  vec2 slope = V.xy / max(V.z, 0.3);
  slope /= 1.0 + 0.32 * length(slope);
  slope += uPointer.xy * uPointer.z * 0.25;
  vec3 vw = normalize(vX * V.x + vY * V.y + vZ * V.z);
  gRough = 0.5; gMetal = 0.0; gGlow = vec3(0.0); gNormal = vec3(0.0, 0.0, 1.0);
  sleeveBack(p, slope, vw);
  float ed = edge(p);
  if (vN.z < 0.9) {
    gNormal = normalize(vN);
    float gleam = studio(normalize(vX * vN.x + vY * vN.y + vZ * vN.z), vw);
    gAlbedo = trim() * (0.2 + gleam);
    gGlow *= 0.0;
  }
  gGlow += uHaloTint.rgb * uHaloTint.a * smoothstep(0.03, 0.0, ed) * 0.7;
  vec3 fire = burning(p);
  if (fire.x > 0.5) discard;
  gAlbedo *= 1.0 - fire.z * 0.92;
  gGlow = gGlow * (1.0 - fire.z) + (uBurn * 5.0 + vec3(1.2, 0.8, 0.4)) * pow(fire.y, 1.6);
  gGlow += uFlash.rgb * uFlash.a * 1.6;
  gAlbedo = mix(gAlbedo, uFlash.rgb, uFlash.a * 0.7);
}`;
}

/** Light, vapour and shadow around and below the card, in one premultiplied quad. */
export const AURA_VERTEX = /* glsl */ `
varying vec2 vQ;
varying vec3 vV;
uniform vec2 uHalf;
const float MARGIN = 0.62;
void main() {
  vec3 at = vec3(position.xy * 2.0 * (uHalf + MARGIN), position.z);
  vQ = at.xy;
  vV = (inverse(modelMatrix) * vec4(cameraPosition, 1.0)).xyz - at;
  gl_Position = projectionMatrix * modelViewMatrix * vec4(at, 1.0);
}`;
export const AURA_FRAGMENT = /* glsl */ `
varying vec2 vQ;
varying vec3 vV;
uniform vec4 uS0, uS1, uS2;
uniform vec4 uHaloA, uHaloB;
uniform float uHover, uPattern, uHaloKind, uFade;
${COMMON}
void main() {
  vec2 p = vQ;
  float d = -edge(p), t = uTime + uSeed * 20.0, m = uMorph;
  vec3 V = normalize(vV);
  vec3 light = vec3(0.0);
  /* Shadow on the table below, seen through this quad. */
  vec2 drop = p - V.xy / max(V.z, 0.35) * uHover;
  float s = -edge(drop), soft = 0.05 + uHover * 0.62;
  float shade = pow(smoothstep(soft, -soft * 0.9, s), 1.4) * mix(0.62, 0.55, sat(uHover * 3.0));
  float outer = 0.6 - max(max(abs(p.x) - uHalf.x, abs(p.y) - uHalf.y), 0.0);
  shade *= smoothstep(0.0, 0.12, outer);
  float dd = max(d, 0.0);
  float n1 = noise(p * 0.55 + vec2(0.0, -t * 0.06)).r, n2 = noise(p * 1.3 + vec2(t * 0.03, -t * 0.13)).r;

  if (uHaloA.a > 0.004) {
    vec2 q = p / uHalf;
    float round = atan(q.y, q.x) / 6.2831853 + 0.5;
    vec3 c = mix(uHaloA.rgb, uHaloB.rgb, smoothstep(0.3, 0.7, 0.5 + 0.5 * dot(normalize(p + 1e-5), vec2(cos(t * 0.5), sin(t * 0.5)))));
    float flick = 0.04 + mix(0.11, 0.17, m) * smoothstep(0.25, 0.85, n1 * 0.65 + n2 * 0.45);
    float line = smoothstep(0.03, 0.012, abs(d - 0.012)), tongue = exp(-dd / flick * 2.2);
    float beat = 0.85 + 0.15 * sin(t * 3.2);
    if (uPattern > 0.5) {
      /* A second cue besides hue: the outline is cut differently for every meaning. */
      float cut = 1.0, turnk = round * 40.0;
      line = smoothstep(0.044, 0.03, abs(d - 0.03));
      if (uHaloKind < 1.5) cut = 1.0;
      else if (uHaloKind < 2.5) cut = step(0.42, fract(turnk * 0.5 + t * 0.5));
      else if (uHaloKind < 3.5) { cut = step(0.3, abs(d - 0.032) * 40.0); }
      else if (uHaloKind < 4.5) cut = step(d * 14.0, abs(fract(turnk) - 0.5) * 1.9);
      else if (uHaloKind < 5.5) cut = step(0.7, fract(turnk * 0.8)) + step(fract(turnk * 0.8), 0.16);
      else if (uHaloKind < 6.5) cut = step(0.6, fract(turnk * 1.5));
      else cut = step(0.18, abs(fract(turnk * 0.7) - 0.5) - 0.02);
      line *= sat(cut);
      tongue *= 0.45;
    }
    light += c * uHaloA.a * beat * (line * 1.7 + tongue * 0.62);
  }
  if (m > 0.01) {
    if (uS0.x > 0.004) {
      float rise = noise(vec2(p.x * 0.9, p.y * 0.7 - t * 0.11)).r * 0.65 + noise(vec2(p.x * 2.1 + 0.4, p.y * 1.5 - t * 0.21)).g * 0.35;
      float v = smoothstep(0.24, 0.0, dd - (rise - 0.52) * 0.36 - 0.05 * smoothstep(-0.3, 0.6, p.y)) * smoothstep(0.36, 0.72, rise + 0.06);
      light += mix(vec3(0.015, 0.13, 0.03), vec3(0.16, 0.8, 0.07), v * v) * v * uS0.x * 0.7;
      shade = max(shade, v * 0.62 * uS0.x);
    }
    if (uS0.y > 0.004) {
      float w = fract(t * 0.38), ring = smoothstep(0.075, 0.0, abs(d - w * 0.34)) * (1.0 - w);
      light += vec3(1.0, 0.56, 0.13) * uS0.y * (exp(-dd * 11.0) * (0.42 + 0.2 * sin(t * 2.4)) + ring * 0.34);
    }
    if (uS0.z > 0.004) {
      float seg = 0.6 + 0.4 * sin(atan(p.y, p.x) * 3.0 - t * 1.4);
      light += vec3(1.0, 0.68, 0.28) * uS0.z * (smoothstep(0.012, 0.003, abs(d - 0.05)) * seg * 0.6 + exp(-dd * 16.0) * 0.1);
    }
    if (uS0.w > 0.004) light += vec3(0.22, 0.55, 1.0) * uS0.w * exp(-dd * 13.0) * (0.22 + 0.12 * n1);
    if (uS1.y > 0.004) {
      float crack = noise(p * 0.5 + uSeed).b;
      float ground = smoothstep(0.17, 0.0, dd) * uS1.y;
      shade = max(shade, smoothstep(0.2, 0.05, crack) * ground * 0.85);
      light += vec3(1.0, 0.32, 0.06) * smoothstep(0.09, 0.0, crack) * ground * ground * 0.8;
    }
    if (uS1.z > 0.004) {
      float tail = smoothstep(0.0, 0.05, -p.y - uHalf.y + 0.05) * smoothstep(0.56, 0.0, -p.y - uHalf.y) * smoothstep(uHalf.x + 0.03, uHalf.x - 0.08, abs(p.x));
      float st = noise(vec2(p.x * 2.6, p.y * 0.1 + t * 0.7)).g * noise(vec2(p.x * 4.4 + 0.4, p.y * 0.14 + t * 1.1)).r;
      light += mix(vec3(1.0, 0.17, 0.02), vec3(1.0, 0.36, 0.07), st) * smoothstep(0.28, 0.6, st) * tail * uS1.z * 1.15;
    }
    if (uS1.w > 0.004) {
      /* Horns curl off the upper corners, with low flame between them. */
      vec2 h = vec2(abs(p.x), p.y - uHalf.y);
      float horn = max(length(h - vec2(0.255, 0.115)) - 0.2, 0.175 - length(h - vec2(0.2, 0.185)));
      horn = max(horn, -h.y - 0.09);
      float solid = smoothstep(0.006, -0.004, horn) * uS1.w;
      float fl = noise(vec2(p.x * 1.1, p.y * 0.55 - t * 0.33)).r, hi = smoothstep(0.24 * fl + 0.03, 0.0, h.y) * step(-0.05, h.y) * smoothstep(0.42, 0.2, h.x);
      light += vec3(1.0, 0.13, 0.05) * hi * smoothstep(0.35, 0.7, fl + 0.12) * uS1.w * 1.3;
      light = mix(light, vec3(0.05, 0.02, 0.025) + vec3(1.0, 0.16, 0.05) * smoothstep(-0.016, 0.0, horn) * 0.6 + vec3(0.12, 0.05, 0.05) * smoothstep(-0.06, -0.02, horn), solid);
      light += vec3(1.0, 0.12, 0.04) * exp(-max(horn, 0.0) * 34.0) * 0.16 * uS1.w;
      shade = max(shade, solid);
    }
    if (uS2.x > 0.004) {
      float a = atan(p.y, p.x), w = noise(turn(t * 0.1 + dd) * p * 0.6).r;
      float wisp = smoothstep(0.26, 0.0, dd) * smoothstep(0.42, 0.8, w) * uS2.x * 0.5;
      light += vec3(0.42, 0.52, 0.68) * wisp;
      shade = max(shade, wisp * 0.6);
    }
  }
  float keep = uFade * (1.0 - smoothstep(0.1, 0.75, uDissolve)) * smoothstep(0.0, 0.1, outer);
  gl_FragColor = vec4(light * keep, shade * keep);
  if (gl_FragColor.a + luma(gl_FragColor.rgb) < 0.002) discard;
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
}`;
