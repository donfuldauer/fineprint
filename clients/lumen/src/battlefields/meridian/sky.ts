// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/** The abyss around the table: nebula, unlit star, aurora, constellations, broken crystal ring. */
import {
  AdditiveBlending, BackSide, BufferAttribute, BufferGeometry, Color, CubeCamera, DoubleSide, HalfFloatType,
  InstancedBufferAttribute, InstancedBufferGeometry, InstancedMesh, LinearFilter, LinearMipmapLinearFilter,
  Matrix4, Mesh, MeshStandardMaterial, PlaneGeometry, Quaternion, Scene, ShaderMaterial, SphereGeometry, Vector3,
  WebGLCubeRenderTarget, type IUniform, type Texture, type WebGLRenderer,
} from "three";
import { crystal, NOISE, rng, V, type Bin } from "../neon/kit";

export const ICE = "#8fe9ff", VIOLET = "#a878ff", ROSE = "#ff7fc8", PEACH = "#ffb888", DEEP = "#3a5cff";

export interface VoidUniforms {
  [name: string]: IUniform;
  uTime: IUniform<number>;
  /** Swell of the whole sky, 0 at rest. */
  uSwell: IUniform<number>;
  /** 0..1: constellations fully lit. */
  uChart: IUniform<number>;
  /** 0..1: the star goes dark and the light drains. */
  uEclipse: IUniform<number>;
  uSky: IUniform<Texture | null>;
  /** Crystal glow and crack amounts by crystal id. */
  uGlow: IUniform<number[]>;
  uCrack: IUniform<number[]>;
}
export const IDS = 20;

const NEBULA = /* glsl */ `
  vec3 nebula(vec3 d) {
    vec3 q = d * 1.9 + vec3(3.1, 1.7, 5.3);
    vec3 w = vec3(fbm3(q), fbm3(q + 7.7), fbm3(q - 4.1));
    float n = fbm3(q * 1.15 + (w - 0.5) * 3.1), m = fbm3(q * 2.3 + (w.zxy - 0.5) * 2.4 + 9.0);
    // Bright lanes: one behind the star, two that pass under the table.
    float heart = exp(-3.2 * distance(d, normalize(vec3(0.05, 0.1, -1.0))));
    float east = exp(-2.4 * distance(d, normalize(vec3(0.62, -0.72, -0.42))));
    float west = exp(-2.4 * distance(d, normalize(vec3(-0.66, -0.7, -0.3))));
    float lane = heart * 1.7 + east + west + 0.12;
    float cloud = smoothstep(0.36, 0.78, n) * lane;
    float dust = smoothstep(0.44, 0.66, m);
    vec3 c = mix(vec3(0.008, 0.012, 0.038), vec3(0.018, 0.012, 0.05), smoothstep(-0.6, 0.6, d.y));
    vec3 teal = vec3(0.03, 0.34, 0.52), violet = vec3(0.24, 0.07, 0.58), rose = vec3(0.86, 0.17, 0.46), gold = vec3(1.0, 0.52, 0.28);
    vec3 hue = mix(teal, violet, smoothstep(0.32, 0.6, w.x + d.x * 0.12));
    hue = mix(hue, rose, smoothstep(0.52, 0.74, n) * (0.45 + 0.55 * w.y));
    hue = mix(hue, gold, smoothstep(0.62, 0.86, n * 0.72 + heart * 0.42) * 0.8);
    c += hue * pow(cloud, 1.5) * (0.5 + 1.1 * n);
    c += teal * 0.07 * smoothstep(0.4, 0.75, m) * (1.0 - cloud);
    c *= mix(1.0, 0.2, dust * smoothstep(0.02, 0.5, cloud) * 0.95);
    // Thin bright filaments along the cloud edges.
    float rim = smoothstep(0.035, 0.0, abs(n - 0.56)) * lane;
    c += mix(hue * 1.6, vec3(0.35, 0.6, 1.0), 0.15) * rim * 0.34 * (1.0 - dust * 0.6);
    return c;
  }
  vec3 faintStars(vec3 d, float scale, float keep) {
    vec3 q = d * scale, id = floor(q), f = fract(q) - 0.5;
    vec3 h = hash33(id);
    float s = smoothstep(0.13, 0.0, length(f - (h - 0.5) * 0.6)) * step(keep, h.x);
    return mix(vec3(0.6, 0.8, 1.0), vec3(1.0, 0.78, 0.6), h.y) * s * (0.3 + 1.6 * h.z * h.z);
  }`;

/** Paints the nebula into a cube once. The sky, the glass and every crystal read from it. */
export function bakeNebula(renderer: WebGLRenderer, bin: Bin, size: number): Texture {
  const target = bin.keep(new WebGLCubeRenderTarget(size, { type: HalfFloatType, generateMipmaps: true, minFilter: LinearMipmapLinearFilter, magFilter: LinearFilter }));
  const scene = new Scene();
  const dome = new Mesh(new SphereGeometry(10, 24, 16), new ShaderMaterial({
    side: BackSide,
    vertexShader: "varying vec3 vDir; void main(){ vDir = position; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
    fragmentShader: `varying vec3 vDir; ${NOISE}${NEBULA}
      void main() { vec3 d = normalize(vDir); gl_FragColor = vec4(nebula(d) + faintStars(d, 60.0, 0.86) + faintStars(d, 110.0, 0.9) * 0.6, 1.0); }`,
  }));
  scene.add(dome);
  new CubeCamera(0.1, 50, target).update(renderer, scene);
  dome.geometry.dispose();
  dome.material.dispose();
  return target.texture;
}

export function skyDome(u: VoidUniforms) {
  const m = new Mesh(new SphereGeometry(250, 32, 20), new ShaderMaterial({
    uniforms: u, side: BackSide, depthWrite: false,
    vertexShader: "varying vec3 vDir; void main(){ vDir = position; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
    fragmentShader: /* glsl */ `
      uniform samplerCube uSky; uniform float uTime, uSwell, uEclipse; varying vec3 vDir;
      void main() {
        vec3 d = normalize(vDir);
        // A slow breath bends the clouds a little.
        d += 0.018 * sin(d.yzx * 5.0 + uTime * 0.12);
        vec3 c = textureLod(uSky, d, 0.0).rgb;
        float l = dot(c, vec3(0.3, 0.5, 0.2));
        c *= 1.0 + uSwell * smoothstep(0.02, 0.4, l) * 1.4;
        gl_FragColor = vec4(c * mix(1.0, 0.25, uEclipse), 1.0);
      }`,
  }));
  m.renderOrder = -10;
  return m;
}

function quads(count: number, attributes: Record<string, [number, number[]]>) {
  const p = new PlaneGeometry(1, 1), g = new InstancedBufferGeometry();
  g.index = p.index;
  g.setAttribute("position", p.getAttribute("position"));
  g.instanceCount = count;
  for (const [n, [size, data]] of Object.entries(attributes)) g.setAttribute(n, new InstancedBufferAttribute(new Float32Array(data), size));
  return g;
}

/** Stars at many depths, so the abyss slides when the camera sways. */
export function starfield(u: VoidUniforms, count: number) {
  const r = rng(2203), at: number[] = [], look: number[] = [];
  for (let i = 0; i < count; i++) {
    const near = i % 3 === 0, d = near ? r.range(15, 45) : r.range(50, 170), a = r() * Math.PI * 2, y = r.range(-1, near ? 0.15 : 0.75);
    const s = Math.sqrt(1 - Math.min(1, y * y));
    const p = V(Math.cos(a) * s, y, Math.sin(a) * s).multiplyScalar(d);
    // Nothing may float over the table.
    if (Math.abs(p.x) < 13 && p.y > -5 && Math.abs(p.z) < 14) p.y = -5 - r() * 20;
    at.push(p.x, p.y, p.z);
    const big = r() < 0.05;
    look.push((near ? r.range(0.05, 0.13) : r.range(0.22, 0.6)) * (big ? 3.4 : 1), r(), r(), big ? 1 : 0);
  }
  const m = new Mesh(quads(count, { aAt: [3, at], aLook: [4, look] }), new ShaderMaterial({
    uniforms: u, transparent: true, depthWrite: false, blending: AdditiveBlending,
    vertexShader: /* glsl */ `
      attribute vec3 aAt; attribute vec4 aLook; uniform float uTime, uSwell; varying vec2 vUv; varying vec3 vColor; varying float vBig;
      void main() {
        vUv = position.xy * 2.0; vBig = aLook.w;
        float tw = 0.62 + 0.38 * sin(uTime * (0.6 + aLook.y * 2.2) + aLook.z * 40.0);
        vColor = mix(mix(vec3(0.55, 0.8, 1.0), vec3(0.8, 0.65, 1.0), step(0.5, aLook.y)), vec3(1.0, 0.75, 0.55), step(0.82, aLook.z)) * tw * (1.5 + uSwell * 2.0);
        vec4 mv = modelViewMatrix * vec4(aAt, 1.0);
        mv.xy += position.xy * max(aLook.x, -mv.z * 0.0035) * (1.0 + aLook.w);
        gl_Position = projectionMatrix * mv;
      }`,
    fragmentShader: /* glsl */ `
      varying vec2 vUv; varying vec3 vColor; varying float vBig;
      void main() {
        float r = length(vUv), c = exp(-r * r * 14.0) + 0.12 * exp(-r * 4.0) * smoothstep(1.0, 0.5, r);
        vec2 a = abs(vUv);
        c += vBig * (exp(-a.x * 30.0) * exp(-a.y * 4.5) + exp(-a.y * 30.0) * exp(-a.x * 4.5)) * 0.8 * smoothstep(1.0, 0.6, r);
        gl_FragColor = vec4(vColor * c, 1.0);
      }`,
  }));
  m.frustumCulled = false;
  m.renderOrder = -8;
  return m;
}

/** A black sun: a hole in the sky with a ragged crown of light. */
export function darkStar(u: VoidUniforms, flare: IUniform<number>) {
  const m = new Mesh(new PlaneGeometry(74, 74), new ShaderMaterial({
    uniforms: { ...u, uFlare: flare }, transparent: true, depthWrite: false,
    vertexShader: "varying vec2 vUv; void main(){ vUv = position.xy / 10.0; vec4 mv = modelViewMatrix * vec4(0.0, 0.0, 0.0, 1.0); mv.xy += position.xy; gl_Position = projectionMatrix * mv; }",
    fragmentShader: /* glsl */ `
      uniform float uTime, uFlare, uEclipse, uSwell; varying vec2 vUv; ${NOISE}
      void main() {
        float r = length(vUv); vec2 d = vUv / max(r, 0.001);
        float t = uTime * 0.05;
        float rays = fbm(d * 2.6 + vec2(t, -t) + 4.0) * 0.6 + fbm(d * 7.5 - t * 1.4) * 0.4;
        float reach = 0.35 + 1.5 * pow(rays, 2.2) * 2.2;
        float out_ = max(0.0, r - 0.98);
        float crown = exp(-out_ / (0.24 * reach + 0.02)) * (0.35 + 1.4 * rays);
        float silk = exp(-out_ * 1.35) * smoothstep(0.3, 0.85, fbm(vec2(atan(d.y, d.x) * 5.0, r * 1.1 - uTime * 0.09)));
        // Seam is hidden: fade the strands where the angle wraps.
        silk *= smoothstep(-1.0, -0.8, d.x);
        float edge = exp(-abs(r - 1.0) * 34.0);
        float open = 1.0 - uEclipse * 0.85;
        vec3 c = mix(vec3(1.0, 0.62, 0.36), vec3(0.5, 0.26, 0.95), smoothstep(0.0, 1.3, out_)) * crown * 0.95;
        c += vec3(0.55, 0.35, 1.0) * silk * 0.42 + vec3(1.0, 0.86, 0.72) * edge * 1.25;
        // The diamond: one point of the rim lets light through.
        vec2 g = vUv - vec2(0.74, 0.67); float gd = length(g);
        float star = exp(-gd * 9.0) * 4.0 + exp(-gd * 2.6) * 0.28 + (exp(-abs(g.x) * 24.0) * exp(-abs(g.y) * 2.2) + exp(-abs(g.y) * 24.0) * exp(-abs(g.x) * 1.5)) * 1.2;
        c += vec3(1.0, 0.9, 0.82) * star * (0.55 + uFlare * 1.8);
        c *= open * (1.0 + uSwell * 0.8 + uFlare * 0.4) * smoothstep(3.7, 2.2, r);
        float disc = smoothstep(1.005, 0.985, r);
        vec3 dark = vec3(0.004, 0.004, 0.012) + vec3(0.05, 0.02, 0.09) * pow(r, 6.0);
        c = mix(c, dark + vec3(1.0, 0.9, 0.82) * star * 0.05 * open, disc);
        gl_FragColor = vec4(c, max(disc, clamp(max(c.r, c.b) * 0.5, 0.0, 0.9)));
      }`,
  }));
  m.position.set(0, 12.5, -92);
  m.renderOrder = -7;
  m.frustumCulled = false;
  return m;
}

/** Curtains of light, all in one mesh. */
export function aurora(u: VoidUniforms) {
  const pos: number[] = [], uv: number[] = [], idx: number[] = [];
  const curtain = (seed: number, path: (k: number) => Vector3, h: number) => {
    const N = 90, base = pos.length / 3;
    for (let i = 0; i <= N; i++) {
      const p = path(i / N);
      for (let j = 0; j <= 1; j++) { pos.push(p.x, p.y + j * h, p.z); uv.push(i / N + seed * 10, j); }
    }
    for (let i = 0; i < N; i++) { const a = base + i * 2; idx.push(a, a + 2, a + 3, a, a + 3, a + 1); }
  };
  const fold = (k: number, a: number, b: number) => Math.sin(k * a) * b + Math.sin(k * a * 2.3 + 1) * b * 0.4;
  curtain(1, (k) => V(-85 + k * 78, 3 + fold(k, 6, 1.6) + k * 5, -72 + fold(k, 11, 7)), 24);
  curtain(2, (k) => V(12 + k * 80, 9 + fold(k, 7, 1.8) - k * 6, -70 + fold(k, 12, 7)), 22);
  curtain(3, (k) => V(-34 + k * 15, -20 + fold(k, 5, 1.4), 6 - k * 44 + fold(k, 13, 2.5)), 11);
  curtain(4, (k) => V(21 + k * 14, -19 + fold(k, 6, 1.4), -38 + k * 42 + fold(k, 12, 2.5)), 11);
  const g = new BufferGeometry();
  g.setAttribute("position", new BufferAttribute(new Float32Array(pos), 3));
  g.setAttribute("uv", new BufferAttribute(new Float32Array(uv), 2));
  g.setIndex(idx);
  const m = new Mesh(g, new ShaderMaterial({
    uniforms: u, transparent: true, depthWrite: false, side: DoubleSide, blending: AdditiveBlending,
    vertexShader: /* glsl */ `
      uniform float uTime; varying vec2 vUv;
      void main() { vUv = uv; vec3 p = position; float k = uv.x * 9.0; p.x += sin(uTime * 0.23 + k) * 1.4 * (0.4 + uv.y); p.z += cos(uTime * 0.19 + k * 1.3) * 1.8; p.y += sin(uTime * 0.31 + k * 0.7) * 0.8; gl_Position = projectionMatrix * modelViewMatrix * vec4(p, 1.0); }`,
    fragmentShader: /* glsl */ `
      uniform float uTime, uSwell, uEclipse; varying vec2 vUv; ${NOISE}
      void main() {
        float k = fract(vUv.x), y = vUv.y;
        float rays = fbm(vec2(vUv.x * 46.0 + uTime * 0.16, y * 0.8 - uTime * 0.05)) * 0.65 + vnoise(vec2(vUv.x * 170.0 - uTime * 0.3, y * 0.6)) * 0.35;
        float drift = 0.45 + 0.75 * vnoise(vec2(vUv.x * 7.0 - uTime * 0.14, 3.0));
        float body = smoothstep(0.0, 0.16, y + 0.05 * rays) * pow(1.0 - y, 1.9) * smoothstep(0.0, 0.16, k) * smoothstep(1.0, 0.84, k);
        vec3 c = mix(vec3(0.1, 0.95, 0.78), vec3(0.5, 0.22, 1.0), smoothstep(0.03, 0.55, y)) ;
        c = mix(c, vec3(1.0, 0.3, 0.65), smoothstep(0.5, 1.0, y) * 0.6);
        c += vec3(0.3, 1.0, 0.9) * exp(-abs(y - 0.12) * 20.0) * 0.4;
        gl_FragColor = vec4(c * body * pow(rays, 1.7) * drift * 0.8 * (1.0 + uSwell * 1.8) * (1.0 - uEclipse * 0.7), 1.0);
      }`,
  }));
  m.frustumCulled = false;
  m.renderOrder = -6;
  return m;
}

/** Invented constellations hung in the sky. */
export function constellations(u: VoidUniforms) {
  const figures: [Vector3, number, [number, number][], [number, number][]][] = [
    // centre, size, stars, links: The Diver, The Key, The Long Swan, The Broken Cup.
    [V(-44, 24, -70), 11, [[-1, 0.2], [-0.5, 0.5], [0, 0.25], [0.45, 0.6], [0.9, 0.35], [0.1, -0.4], [-0.3, -0.85], [0.55, -0.7]], [[0, 1], [1, 2], [2, 3], [3, 4], [2, 5], [5, 6], [5, 7]]],
    [V(43, 25, -72), 10, [[-0.7, 0.7], [-0.2, 0.95], [0.15, 0.55], [-0.35, 0.3], [0.2, -0.1], [0.55, -0.55], [0.9, -0.3], [0.8, -0.95]], [[0, 1], [1, 2], [2, 3], [3, 0], [3, 4], [4, 5], [5, 6], [5, 7]]],
    [V(-20, 33, -80), 9, [[-1, -0.3], [-0.4, 0], [0.1, 0.15], [0.6, 0.55], [1, 0.5], [0.2, -0.5], [-0.15, 0.7]], [[0, 1], [1, 2], [2, 3], [3, 4], [2, 5], [2, 6]]],
    [V(22, 35, -80), 8, [[-0.8, 0.5], [-0.6, -0.3], [0, -0.7], [0.6, -0.3], [0.85, 0.45], [0.1, 0.2]], [[0, 1], [1, 2], [2, 3], [3, 4], [0, 5], [5, 4]]],
    [V(-23, -17, -14), 5, [[-0.8, 0.4], [-0.2, 0.6], [0.3, 0.1], [0.8, 0.3], [0.2, -0.6]], [[0, 1], [1, 2], [2, 3], [2, 4]]],
    [V(23, -16, -12), 5, [[-0.7, -0.4], [-0.3, 0.3], [0.3, 0.5], [0.7, -0.1], [0.1, -0.5]], [[0, 1], [1, 2], [2, 3], [3, 4], [4, 0]]],
  ];
  const from: number[] = [], to: number[] = [];
  for (const [c, s, stars, links] of figures) {
    const p = stars.map(([x, y]) => (c.y < 0 ? V(c.x + x * s, c.y, c.z - y * s) : V(c.x + x * s, c.y + y * s, c.z)));
    for (const [a, b] of links) { from.push(p[a].x, p[a].y, p[a].z, 0); to.push(p[b].x, p[b].y, p[b].z, from.length); }
    for (const q of p) { from.push(q.x, q.y, q.z, 1); to.push(q.x, q.y, q.z, from.length); }
  }
  const m = new Mesh(quads(from.length / 4, { aFrom: [4, from], aTo: [4, to] }), new ShaderMaterial({
    uniforms: u, transparent: true, depthWrite: false, blending: AdditiveBlending, side: DoubleSide,
    vertexShader: /* glsl */ `
      attribute vec4 aFrom, aTo; varying vec2 vUv; varying float vKind, vSeed;
      void main() {
        vUv = position.xy + 0.5; vKind = aFrom.w; vSeed = aTo.w;
        vec4 a = viewMatrix * modelMatrix * vec4(aFrom.xyz, 1.0), b = viewMatrix * modelMatrix * vec4(aTo.xyz, 1.0);
        float px = -a.z * 0.0011; vec4 p;
        if (aFrom.w > 0.5) { p = a; p.xy += position.xy * px * 26.0; }
        else { vec2 d = normalize(b.xy - a.xy); p = mix(a, b, 0.06 + vUv.x * 0.88); p.xy += vec2(-d.y, d.x) * position.y * px * 4.0; }
        gl_Position = projectionMatrix * p;
      }`,
    fragmentShader: /* glsl */ `
      uniform float uTime, uChart; varying vec2 vUv; varying float vKind, vSeed;
      void main() {
        float a;
        vec3 c = mix(vec3(0.5, 0.78, 1.0), vec3(1.0, 0.85, 0.6), uChart * 0.6);
        if (vKind > 0.5) { vec2 q = vUv * 2.0 - 1.0; float r = length(q); a = exp(-r * r * 40.0) * 2.4 + exp(-r * 6.0) * 0.4 * smoothstep(1.0, 0.5, r); a *= 0.8 + 0.2 * sin(uTime * 1.3 + vSeed); }
        else { float run = fract(vUv.x - uTime * 0.18 + vSeed * 0.21); a = max(0.0, 1.0 - abs(vUv.y * 2.0 - 1.0)) * (0.2 + 0.5 * pow(run, 8.0)); }
        gl_FragColor = vec4(c * a * (0.75 + uChart * 3.2), 1.0);
      }`,
  }));
  m.frustumCulled = false;
  m.renderOrder = -5;
  return m;
}

/* --------------------------------------------------------------- crystal -- */

/**
 * Cut crystal without transparency: refraction is read from the nebula cube with a little
 * dispersion, plus inner veils, bright edges and cracks. Vertex color is the tint, attribute
 * `aId` picks glow and crack amounts.
 */
export function crystalMaterial(u: VoidUniforms, dark = 0) {
  const m = new MeshStandardMaterial({ vertexColors: true, metalness: 0, roughness: 0.16, flatShading: false });
  m.onBeforeCompile = (s) => {
    Object.assign(s.uniforms, u);
    s.vertexShader = s.vertexShader
      .replace("#include <common>", "#include <common>\nattribute float aId; attribute vec3 aRim; varying float vId; varying vec3 vRim, vLocal, vWorldN, vWorldP;")
      .replace("#include <project_vertex>", `#include <project_vertex>
        vId = aId; vRim = aRim; vLocal = position;
        vec4 cw = vec4(transformed, 1.0); vec3 cn = objectNormal;
        #ifdef USE_INSTANCING
          cw = instanceMatrix * cw; cn = mat3(instanceMatrix) * cn; vLocal += vec3(instanceMatrix[3][0], instanceMatrix[3][2], instanceMatrix[3][1]) * 0.37;
        #endif
        vWorldP = (modelMatrix * cw).xyz; vWorldN = normalize(mat3(modelMatrix) * cn);`);
    s.fragmentShader = s.fragmentShader
      .replace("#include <common>", `#include <common>
        varying float vId; varying vec3 vRim, vLocal, vWorldN, vWorldP;
        uniform samplerCube uSky; uniform float uTime, uSwell, uEclipse, uGlow[${IDS}], uCrack[${IDS}]; ${NOISE}`)
      .replace("#include <color_fragment>", `#include <color_fragment>
        vec3 tint = diffuseColor.rgb; diffuseColor.rgb *= ${dark ? "0.05" : "0.07"};`)
      .replace("#include <emissivemap_fragment>", /* glsl */ `
        vec3 cn = normalize(vWorldN), cv = normalize(vWorldP - cameraPosition);
        if (dot(cn, cv) > 0.0) cn = -cn;
        float face = max(0.0, -dot(cn, cv)), fr = pow(1.0 - face, 3.0);
        // Each facet looks through to a different back facet.
        vec3 kink = hash33(floor(cn * 7.0 + 0.5) + 3.0) - 0.5;
        vec3 inN = normalize(cn + kink * 0.7);
        vec3 through = vec3(
          textureLod(uSky, refract(cv, inN, 0.80), 1.2).r,
          textureLod(uSky, refract(cv, inN, 0.755), 1.2).g,
          textureLod(uSky, refract(cv, inN, 0.71), 1.2).b);
        vec3 mirror = textureLod(uSky, reflect(cv, cn), 1.0).rgb;
        float veil = vnoise3(vLocal * 3.1 + cv * 1.7), vein = smoothstep(0.05, 0.0, abs(vnoise3(vLocal * vec3(4.0, 1.6, 4.0) + cv * 0.8 + 5.0) - 0.5));
        int id = int(vId + 0.5); float glow = uGlow[id], crack = uCrack[id];
        float spark = pow(max(0.0, sin(dot(cn + cv, vec3(31.0, 17.0, 23.0)) + uTime * 0.25)), 24.0);
        vec3 rim = max(vRim, 0.0), wide = max(fwidth(vRim), 1e-4), lines = 1.0 - smoothstep(wide * 0.3, wide * 1.7, rim);
        float cutLine = max(lines.x, max(lines.y, lines.z)) * smoothstep(0.35, 0.08, max(wide.x, max(wide.y, wide.z)));
        float bevel = exp(-min(rim.x, min(rim.y, rim.z)) * 9.0);
        // Fracture planes inside the stone: flat steps that shift against the surface as you move.
        float inner = 0.0; vec3 q3 = vLocal * 1.7 + cv * 0.5;
        for (int i = 0; i < 4; i++) {
          vec3 dir = normalize(hash33(vec3(float(i) * 3.7, 1.3, 8.1)) - 0.5);
          float step_ = dot(q3, dir) * (1.5 + float(i) * 0.6) + float(i) * 0.37;
          inner += (hash1(floor(step_) + float(i) * 17.0) - 0.5) + smoothstep(0.93, 1.0, fract(step_)) * 0.8;
        }
        // Deep saturated heart, light gathered along the cuts.
        vec3 rich = tint * tint;
        vec3 gem = rich * (through * 3.0 + 0.035 + 0.2 * veil * veil + 0.1 * vein) * (0.4 + 0.9 * face * face) * max(0.25, 1.0 + inner * 0.55);
        gem += rich * max(0.0, inner) * 0.05;
        gem += (mirror * 1.5 + tint * 0.2) * fr + mirror * 0.14;
        gem += tint * (bevel * 0.16 + cutLine * 0.5 * smoothstep(0.35, 0.95, kink.x + 0.5)) * (0.6 + kink.y);
        gem += mix(tint, vec3(1.0), 0.45) * spark * ${dark ? "0.08" : "0.3"};
        gem *= ${dark ? "0.6" : "1.0"} * (1.0 + 0.7 * uSwell) * (1.0 - 0.45 * uEclipse);
        gem += tint * glow * (0.55 + 0.9 * veil + 1.4 * fr + vein);
        if (crack > 0.001) {
          vec3 q = vLocal * 4.2; q += (vnoise3(q * 1.7) - 0.5) * 1.3;
          float a = abs(vnoise3(q) - 0.5), b = abs(vnoise3(q * 1.9 + 11.0) - 0.5);
          float line = max(smoothstep(0.035 * crack + 0.004, 0.0, a), 0.7 * smoothstep(0.03 * crack, 0.0, b) * step(0.5, crack));
          gem = mix(gem, vec3(1.7, 2.0, 2.4) * (0.7 + 0.5 * sin(uTime * 9.0 + a * 40.0) * crack), line * min(1.0, crack * 1.6));
        }
        totalEmissiveRadiance += gem;`);
  };
  m.customProgramCacheKey = () => "lumen-crystal-" + dark;
  return m;
}

/** Paints a crystal geometry: tint from foot to tip, and its id. */
export function tinted(g: BufferGeometry, foot: string, tip: string, id = 0): BufferGeometry {
  const at = g.getAttribute("position"), wear = g.getAttribute("wear"), a = new Color(foot), b = new Color(tip), c = new Color();
  g.computeBoundingBox();
  const { min, max } = g.boundingBox!;
  const color = new Float32Array(at.count * 3);
  for (let i = 0; i < at.count; i++) {
    c.lerpColors(a, b, (at.getY(i) - min.y) / Math.max(1e-4, max.y - min.y));
    color.set([c.r, c.g, c.b], i * 3);
  }
  g.setAttribute("color", new BufferAttribute(color, 3));
  g.setAttribute("aId", new BufferAttribute(new Float32Array(at.count).fill(id), 1));
  if (!g.getAttribute("aRim")) {
    // Every triangle is a facet of its own, except on flat tops.
    const rim = new Float32Array(at.count * 3), flat = max.y - min.y < 1e-3;
    for (let i = 0; i < at.count; i++) { if (flat) rim.fill(1, i * 3, i * 3 + 3); else rim[i * 3 + (i % 3)] = 1; }
    g.setAttribute("aRim", new BufferAttribute(rim, 3));
  }
  if (wear) g.deleteAttribute("wear");
  if (g.getAttribute("uv")) g.deleteAttribute("uv");
  return g;
}

/** The broken ring of giant crystals and the shards that still orbit in it. */
export function brokenRing(material: MeshStandardMaterial, orbiting: number) {
  const r = rng(640), hues = [ICE, "#6fb8ff", VIOLET, "#7fd8f0", ROSE, "#9a8cff"];
  const giants: { m: Matrix4; c: Color; phase: number; at: Vector3; q: Quaternion; s: Vector3 }[] = [];
  const put = (radius: number, y: number, n: number, size: [number, number], gap: (a: number) => boolean, rise: (a: number) => number) => {
    for (let i = 0; i < n; i++) {
      const a = ((i + r.range(-0.3, 0.3)) / n) * Math.PI * 2;
      if (gap(a)) continue;
      const h = r.range(...size), w = h * r.range(0.16, 0.25);
      const at = V(Math.sin(a) * radius * r.range(0.93, 1.09), y + rise(a) + r.range(-0.8, 0.8), -Math.cos(a) * radius * 0.92 - 1);
      const lean = V(Math.sin(a) * r.range(0.2, 0.75), 1, -Math.cos(a) * r.range(0.2, 0.75)).normalize();
      const q = new Quaternion().setFromUnitVectors(V(0, 1, 0), lean);
      giants.push({ m: new Matrix4(), c: new Color(r.pick(hues)), phase: r() * 9, at, q, s: V(w, h, w) });
      // A cluster of smaller spikes at the root.
      for (let k = Math.floor(r.range(1, 4)); k--;) {
        const t = V(r.range(-1, 1), 1, r.range(-1, 1)).normalize(), hh = h * r.range(0.25, 0.5);
        giants.push({ m: new Matrix4(), c: new Color(r.pick(hues)), phase: giants[giants.length - 1].phase, at: at.clone().add(V(r.range(-1, 1) * w, -h * 0.02, r.range(-1, 1) * w)), q: new Quaternion().setFromUnitVectors(V(0, 1, 0), t), s: V(hh * 0.2, hh, hh * 0.2) });
      }
    }
  };
  put(17.5, -9.2, 26, [4.4, 8.4], (a) => (a > 2.2 && a < 4.1) || (a > 0.55 && a < 0.95), (a) => -Math.cos(a) * 0.6);
  put(52, -9, 34, [11, 26], (a) => (a > 1.8 && a < 4.5) || a < 0.2 || a > 6.08 || (a > 5.2 && a < 5.45), (a) => Math.abs(Math.sin(a)) * 5);
  const shape = tinted(crystal(rng(5), 1, 1, 6), "#5a6a9a", "#ffffff");
  const ring = new InstancedMesh(shape, material, giants.length);
  giants.forEach((g, i) => ring.setColorAt(i, g.c));
  const chips = new InstancedMesh(tinted(crystal(rng(9), 0.5, 1, 5, 0.3).translate(0, -0.45, 0), "#8fb0ff", "#ffffff"), material, orbiting);
  const orbit = Array.from({ length: orbiting }, (_, i) => {
    chips.setColorAt(i, new Color(r.pick(hues)));
    const s = r.range(0.12, 0.42) * (r() < 0.12 ? 2.2 : 1);
    return { a: r() * Math.PI * 2, d: r.range(13.2, 20), y: r.range(-7, -1.2) + (r() < 0.25 ? 2.2 : 0), s: V(s * r.range(0.5, 0.9), s * r.range(1, 1.9), s * r.range(0.5, 0.9)), w: r.range(0.018, 0.05), spin: V(r.range(-1, 1), r.range(-1, 1), r.range(-1, 1)).normalize(), rate: r.range(0.1, 0.6), phase: r() * 9 };
  });
  for (const x of [ring, chips]) { x.frustumCulled = false; x.castShadow = x.receiveShadow = false; }
  const M = new Matrix4(), Q = new Quaternion(), P = V(), UPRIGHT = new Quaternion();
  let turned = 0;
  return {
    ring, chips,
    /** `align` 0..1 pulls every shard upright into one clean circle. */
    update(dt: number, t: number, align: number, rush: number) {
      turned += dt * (1 + rush);
      giants.forEach((g, i) => {
        P.copy(g.at);
        P.y += Math.sin(t * 0.3 + g.phase) * 0.28;
        ring.setMatrixAt(i, M.compose(P, g.q, g.s));
      });
      orbit.forEach((o, i) => {
        const even = (i / orbiting) * Math.PI * 2 + turned * 0.05;
        const a = o.a + turned * o.w * 1.6, d = o.d + (15.2 - o.d) * align;
        // Blend along the shorter way round.
        const gapTo = Math.atan2(Math.sin(even - a), Math.cos(even - a)), at = a + gapTo * align;
        P.set(Math.sin(at) * d, o.y + (-1.6 - o.y) * align + Math.sin(t * 0.5 + o.phase) * 0.25, -Math.cos(at) * d * 0.9 - 1);
        Q.setFromAxisAngle(o.spin, t * o.rate + o.phase).slerp(UPRIGHT, align);
        chips.setMatrixAt(i, M.compose(P, Q, o.s));
      });
      ring.instanceMatrix.needsUpdate = chips.instanceMatrix.needsUpdate = true;
    },
  };
}
