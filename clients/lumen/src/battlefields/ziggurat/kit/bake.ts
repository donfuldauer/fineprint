// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  BackSide, ClampToEdgeWrapping, Color, HalfFloatType, LinearFilter, LinearMipmapLinearFilter, Mesh, NoColorSpace,
  NoToneMapping, PMREMGenerator, RepeatWrapping, Scene, ShaderMaterial, SphereGeometry, SRGBColorSpace,
  UnsignedByteType, WebGLRenderTarget, type IUniform, type WebGLRenderer,
} from "three";
import { FullScreenQuad } from "three/addons/postprocessing/Pass.js";

/** Noise and shape helpers for baked textures. Integer hashes give the same result on every GPU. */
export const GLSL_NOISE = /* glsl */ `
  uint hashu(uvec2 q) { q = q * uvec2(1597334677u, 3812015801u); uint n = (q.x ^ q.y) * 1597334677u; return n ^ (n >> 15); }
  float hash1(vec2 p) { return float(hashu(uvec2(ivec2(floor(p)) + 32768)) & 0xffffffu) / 16777215.0; }
  vec2 hash2(vec2 p) { return vec2(hash1(p), hash1(p + vec2(127.0, 311.0))); }
  float vnoise(vec2 p, float period) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    vec2 a = mod(i, period), b = mod(i + 1.0, period);
    return mix(mix(hash1(a), hash1(vec2(b.x, a.y)), f.x), mix(hash1(vec2(a.x, b.y)), hash1(b), f.x), f.y);
  }
  float fbmP(vec2 p, float period, int octaves) {
    float s = 0.0, a = 0.5, n = 0.0;
    for (int i = 0; i < 7; i++) {
      if (i >= octaves) break;
      s += a * vnoise(p, period); n += a;
      p = p * 2.0 + vec2(17.0, 9.0); period *= 2.0; a *= 0.5;
    }
    return s / n;
  }
  float fbm(vec2 p, int octaves) { return fbmP(p, 4096.0, octaves); }
  /** x nearest distance, y distance to the border between cells, z cell id. */
  vec3 cells(vec2 p, float period) {
    vec2 n = floor(p), f = fract(p), mg = vec2(0.0), mr = vec2(0.0);
    float md = 8.0, id = 0.0;
    for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) {
      vec2 g = vec2(float(i), float(j)), c = mod(n + g, period), r = g + hash2(c) * 0.86 + 0.07 - f;
      float d = dot(r, r);
      if (d < md) { md = d; mr = r; mg = g; id = hash1(c + 71.0); }
    }
    float e = 8.0;
    for (int j = -2; j <= 2; j++) for (int i = -2; i <= 2; i++) {
      vec2 g = mg + vec2(float(i), float(j)), r = g + hash2(mod(n + g, period)) * 0.86 + 0.07 - f;
      if (dot(mr - r, mr - r) > 1e-5) e = min(e, dot(0.5 * (mr + r), normalize(r - mr)));
    }
    return vec3(sqrt(md), e, id);
  }
  float sat(float v) { return clamp(v, 0.0, 1.0); }
  float line(float d, float w) { return 1.0 - smoothstep(w * 0.45, w, abs(d)); }
  /** 1 inside a shape whose signed distance is d, with a sloped edge of width b. */
  float raised(float d, float b) { return 1.0 - smoothstep(-b, b * 0.3, d); }
  float box(vec2 p, vec2 b) { vec2 d = abs(p) - b; return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0); }
  float seg(vec2 p, vec2 a, vec2 b) { vec2 q = p - a, e = b - a; return length(q - e * clamp(dot(q, e) / dot(e, e), 0.0, 1.0)); }
  mat2 turn(float a) { float c = cos(a), s = sin(a); return mat2(c, s, -s, c); }
  /** Slopes are stored with extra precision near zero. */
  vec2 packSlope(vec2 s) { s = clamp(s / 2.5, -1.0, 1.0); return 0.5 + 0.5 * sign(s) * sqrt(abs(s)); }
`;
export const GLSL_UNPACK = /* glsl */ `
  vec2 unpackSlope(vec2 v) { v = v * 2.0 - 1.0; return sign(v) * v * v * 2.5; }
`;

export interface BakeOptions {
  width: number;
  height: number;
  fragment: string;
  uniforms?: Record<string, IUniform>;
  srgb?: boolean;
  half?: boolean;
  repeat?: boolean;
  anisotropy?: number;
}

/** Runs a fragment shader once into a texture. `vUv` is 0..1, write `gl_FragColor`. */
export function bake(renderer: WebGLRenderer, o: BakeOptions): WebGLRenderTarget {
  const target = new WebGLRenderTarget(o.width, o.height, {
    type: o.half ? HalfFloatType : UnsignedByteType, depthBuffer: false, generateMipmaps: !o.half,
    minFilter: o.half ? LinearFilter : LinearMipmapLinearFilter, magFilter: LinearFilter,
    wrapS: o.repeat ? RepeatWrapping : ClampToEdgeWrapping, wrapT: o.repeat ? RepeatWrapping : ClampToEdgeWrapping,
    colorSpace: o.srgb ? SRGBColorSpace : NoColorSpace,
    anisotropy: Math.min(o.anisotropy ?? 1, renderer.capabilities.getMaxAnisotropy()),
  });
  const material = new ShaderMaterial({
    depthTest: false, depthWrite: false, toneMapped: false, uniforms: o.uniforms ?? {},
    vertexShader: "varying vec2 vUv; void main(){ vUv = uv; gl_Position = vec4(position.xy, 0.0, 1.0); }",
    fragmentShader: "precision highp float; precision highp int; varying vec2 vUv;\n" + GLSL_NOISE + o.fragment,
  });
  const quad = new FullScreenQuad(material), before = renderer.getRenderTarget(), clear = renderer.autoClear;
  renderer.autoClear = false;
  renderer.setRenderTarget(target);
  quad.render(renderer);
  renderer.setRenderTarget(before);
  renderer.autoClear = clear;
  quad.dispose();
  material.dispose();
  return target;
}

/** Tileable natural stone: slope xy, height, large tone variation. */
export const bakeStone = (renderer: WebGLRenderer, size: number, o: { pits: number; cracks: number; grain: number }) =>
  bake(renderer, {
    width: size, height: size, repeat: true, anisotropy: 4,
    fragment: /* glsl */ `
      float high(vec2 u) {
        float big = fbmP(u * 4.0, 4.0, 4), fine = fbmP(u * 24.0 + 3.0, 24.0, 4);
        vec2 w = u + (vec2(fbmP(u * 6.0, 6.0, 3), fbmP(u * 6.0 + 40.0, 6.0, 3)) - 0.5) * 0.09;
        vec3 c = cells(w * 5.0, 5.0);
        float crack = (1.0 - smoothstep(0.0, 0.05, c.y)) * smoothstep(0.5, 0.68, fbmP(u * 3.0 + 11.0, 3.0, 3));
        vec3 p = cells(u * 26.0, 26.0);
        float pit = (1.0 - smoothstep(0.08, 0.34, p.x)) * step(0.62, p.z) * smoothstep(0.42, 0.62, fbmP(u * 5.0 + 23.0, 5.0, 2));
        // Chisel facets: soft terraces.
        float t = big * 7.0, terrace = (floor(t) + smoothstep(0.25, 0.75, fract(t))) / 7.0;
        return mix(big, terrace, 0.45) * 0.62 + fine * ${o.grain.toFixed(3)} - crack * ${o.cracks.toFixed(3)} - pit * ${o.pits.toFixed(3)};
      }
      void main() {
        float e = 1.0 / ${size.toFixed(1)}, h = high(vUv);
        vec2 s = vec2(high(vUv + vec2(e, 0.0)) - h, high(vUv + vec2(0.0, e)) - h) / e * 0.075;
        gl_FragColor = vec4(packSlope(s), sat(h * 1.15 + 0.12), fbmP(vUv * 3.0 + 7.0, 3.0, 5));
      }`,
  });

/** Tileable canopy of leaves seen by the sun: 1 is open sky. */
export const bakeGobo = (renderer: WebGLRenderer, size: number) =>
  bake(renderer, {
    width: size, height: size, repeat: true,
    fragment: /* glsl */ `
      void main() {
        float open = 1.0;
        for (int layer = 0; layer < 4; layer++) {
          float n = 4.0 + float(layer) * 3.0, l = float(layer) * 37.0;
          vec2 p = vUv * n, i = floor(p), f = fract(p);
          for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++) {
            vec2 g = vec2(float(x), float(y)), c = mod(i + g, n) + l, r = hash2(c);
            if (hash1(c + 9.0) < 0.66) continue;
            vec2 q = turn(r.x * 6.283) * (f - g - 0.2 - 0.6 * r);
            float len = 0.75 + 0.35 * r.y, k = sat(q.y / len * 0.5 + 0.5);
            float d = abs(q.x) - 0.24 * pow(sin(3.14159 * pow(k, 0.8)), 0.8);
            d = max(d, abs(q.y) - len);
            open *= smoothstep(-0.03, 0.10, d);
          }
        }
        gl_FragColor = vec4(vec3(open), 1.0);
      }`,
  });

export const SKY_VERTEX = /* glsl */ `
  varying vec3 vDir;
  void main() { vDir = position; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }`;

/**
 * Reflections for stone, metal and water, painted by the same function as the sky.
 * `sky` is GLSL that defines `vec3 sky(vec3 dir)`, linear HDR.
 */
export function bakeEnvironment(renderer: WebGLRenderer, sky: string, uniforms: Record<string, IUniform> = {}): WebGLRenderTarget {
  const scene = new Scene();
  scene.background = new Color(0);
  const material = new ShaderMaterial({
    side: BackSide, depthWrite: false, toneMapped: false, uniforms, vertexShader: SKY_VERTEX,
    fragmentShader: "varying vec3 vDir;\n" + GLSL_NOISE + sky + "\nvoid main(){ gl_FragColor = vec4(min(sky(normalize(vDir)), vec3(24.0)), 1.0); }",
  });
  const geometry = new SphereGeometry(50, 48, 24);
  scene.add(new Mesh(geometry, material));
  const pmrem = new PMREMGenerator(renderer), tone = renderer.toneMapping;
  renderer.toneMapping = NoToneMapping;
  const target = pmrem.fromScene(scene, 0.01, 0.1, 100, { size: 128 });
  renderer.toneMapping = tone;
  pmrem.dispose();
  geometry.dispose();
  material.dispose();
  return target;
}
