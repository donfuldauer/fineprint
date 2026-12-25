// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Materials. A "toy" is a standard PBR material whose surface is painted per pixel by a small
// GLSL function in rest space, so markings stay crisp while the geometry stays light.
import {
  BackSide, BoxGeometry, BufferAttribute, BufferGeometry, Color, CustomBlending, HemisphereLight, Mesh, MeshBasicMaterial,
  MeshPhysicalMaterial, MeshStandardMaterial, OneFactor, OneMinusSrcAlphaFactor, PlaneGeometry, PMREMGenerator,
  Scene, ShaderMaterial, SphereGeometry, Vector2, Vector3, type IUniform, type MeshPhysicalMaterialParameters,
  type Object3D, type Texture, type WebGLRenderer,
} from "three";
import { Euler, Matrix4 } from "three";
import type { V3 } from "./sculpt";

export type Uniforms = Record<string, IUniform>;

export const NOISE = /* glsl */ `
  float hash1(vec3 p) { p = fract(p * vec3(0.1031, 0.1030, 0.0973)); p += dot(p, p.yxz + 33.33); return fract((p.x + p.y) * p.z); }
  float noise3(vec3 p) {
    vec3 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    i += 57.0;
    return mix(mix(mix(hash1(i), hash1(i + vec3(1, 0, 0)), f.x), mix(hash1(i + vec3(0, 1, 0)), hash1(i + vec3(1, 1, 0)), f.x), f.y),
      mix(mix(hash1(i + vec3(0, 0, 1)), hash1(i + vec3(1, 0, 1)), f.x), mix(hash1(i + vec3(0, 1, 1)), hash1(i + vec3(1, 1, 1)), f.x), f.y), f.z);
  }
  float fbm(vec3 p) { return noise3(p) * 0.55 + noise3(p * 2.03 + 7.1) * 0.29 + noise3(p * 4.1 + 3.7) * 0.16; }
  /* Voronoi: x nearest distance, y distance to the border, z cell id. */
  vec3 cells(vec3 p) {
    vec3 i = floor(p), f = fract(p);
    float a = 9.0, b = 9.0, id = 0.0;
    for (int z = -1; z <= 1; z++) for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++) {
      vec3 g = vec3(float(x), float(y), float(z)), c = i + g + 57.0;
      vec3 o = vec3(hash1(c), hash1(c + 19.7), hash1(c + 41.3));
      float d = length(g + o - f);
      if (d < a) { b = a; a = d; id = o.x; } else if (d < b) b = d;
    }
    return vec3(a, b - a, id);
  }`;

const SURFACE = /* glsl */ `
  struct Toy { vec3 color; float rough; float metal; vec3 glow; float ao; float height; float coat; vec4 mask; vec3 p; vec3 n; vec3 view; float facing; };
  /* Mouth on a plane. q is -1..1 across. Returns rgb and coverage. */
  vec4 mouth(vec2 q, float smile, float open, vec3 line) {
    float w = 1.0 - q.x * q.x;
    float curve = smile * (q.x * q.x * 0.62 - 0.22);
    float top = curve + open * 0.12 * w, low = curve - open * 0.78 * sqrt(max(w, 0.0));
    float e = fwidth(q.y) + 0.02;
    float inside = smoothstep(-e, e, top - q.y) * smoothstep(-e, e, q.y - low) * step(abs(q.x), 1.0) * step(0.03, open);
    float lip = min(abs(q.y - top), open > 0.03 ? abs(q.y - low) : 9.0);
    float stroke = (1.0 - smoothstep(0.07, 0.07 + e * 1.5, lip)) * smoothstep(1.06, 0.94, abs(q.x));
    vec3 deep = mix(vec3(0.10, 0.012, 0.014), vec3(0.62, 0.09, 0.08), smoothstep(-0.05, 0.1, low + 0.42 * open - q.y - q.x * q.x * 0.35));
    return vec4(mix(deep, line, stroke), max(inside, stroke));
  }`;

export interface ToyOptions {
  key: string;
  /** Body of `void paint(inout Toy s)`. */
  paint: string;
  /** More GLSL before it. */
  head?: string;
  /** Extra vertex code after skinning, may move `transformed`. */
  vertex?: string;
  vertexHead?: string;
  uniforms: Uniforms;
  params?: MeshPhysicalMaterialParameters;
  physical?: boolean;
}

export function toyMaterial(o: ToyOptions): MeshStandardMaterial {
  const m = new (o.physical ? MeshPhysicalMaterial : MeshStandardMaterial)({ vertexColors: true, roughness: 1, metalness: 1, ...o.params });
  m.defines = { ...m.defines };
  m.customProgramCacheKey = () => "lumen-companion-" + o.key;
  m.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, o.uniforms);
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", /* glsl */ `#include <common>
        attribute vec4 aSurf; attribute vec4 aMask;
        varying vec4 vSurf; varying vec4 vMask; varying vec3 vBind; varying vec3 vBindN; varying vec3 vBindView;
        uniform float uTime;
        ${o.vertexHead ?? ""}
        ${NOISE}`)
      .replace("#include <begin_vertex>", "#include <begin_vertex>\nvec3 bindPlace = position;\n" + (o.vertex ?? ""))
      .replace("#include <project_vertex>", /* glsl */ `#include <project_vertex>
        vSurf = aSurf; vMask = aMask; vBind = bindPlace; vBindN = normal;
        #ifdef USE_SKINNING
          mat3 toView = mat3(modelViewMatrix) * mat3(skinMatrix);
        #else
          mat3 toView = mat3(modelViewMatrix);
        #endif
        vBindView = transpose(toView) * -mvPosition.xyz;`);
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", /* glsl */ `#include <common>
        varying vec4 vSurf; varying vec4 vMask; varying vec3 vBind; varying vec3 vBindN; varying vec3 vBindView;
        uniform float uTime; uniform vec3 uRim; uniform float uTint;
        ${NOISE}
        ${SURFACE}
        ${o.head ?? ""}
        void paint(inout Toy s) { ${o.paint} }`)
      .replace("#include <color_fragment>", /* glsl */ `
        Toy toy;
        toy.color = vColor.rgb; toy.rough = vSurf.x; toy.metal = vSurf.y; toy.ao = vSurf.w; toy.glow = vColor.rgb * vSurf.z;
        toy.height = 0.0; toy.coat = 1.0; toy.mask = vMask; toy.p = vBind; toy.n = normalize(vBindN); toy.view = normalize(vBindView);
        toy.facing = clamp(dot(toy.n, toy.view), 0.0, 1.0);
        paint(toy);
        /* Relief finer than a pixel only shimmers. */
        toy.height *= smoothstep(0.014, 0.004, length(fwidth(vBind)));
        diffuseColor.rgb = toy.color;`)
      .replace("#include <roughnessmap_fragment>", "float roughnessFactor = clamp(toy.rough, 0.05, 1.0);")
      .replace("#include <metalnessmap_fragment>", "float metalnessFactor = clamp(toy.metal, 0.0, 1.0);")
      .replace("#include <normal_fragment_maps>", /* glsl */ `
        {
          vec3 sx = dFdx(vViewPosition), sy = dFdy(vViewPosition);
          float hx = dFdx(toy.height), hy = dFdy(toy.height);
          vec3 r1 = cross(sy, normal), r2 = cross(normal, sx);
          float det = dot(sx, r1);
          vec3 slope = sign(det) * (hx * r1 + hy * r2);
          float len = max(length(slope), 1e-9);
          slope *= min(1.0, abs(det) * 1.2 / len) * smoothstep(0.08, 0.5, abs(dot(normal, normalize(vViewPosition))));
          normal = normalize(abs(det) * normal - slope + normal * 1e-9);
        }`)
      .replace("#include <lights_physical_fragment>", /* glsl */ `#include <lights_physical_fragment>
        #ifdef USE_CLEARCOAT
          material.clearcoat *= toy.coat;
        #endif`)
      .replace("#include <aomap_fragment>", /* glsl */ `
        float bent = toy.ao;
        reflectedLight.indirectDiffuse *= bent;
        reflectedLight.indirectSpecular *= mix(1.0, bent, 0.85);
        reflectedLight.directDiffuse *= mix(1.0, bent, 0.55);
        reflectedLight.directSpecular *= smoothstep(0.0, 0.6, bent);
        #ifdef USE_CLEARCOAT
          clearcoatSpecularIndirect *= smoothstep(0.1, 0.8, bent);
        #endif
        float edge = pow(1.0 - clamp(dot(normal, normalize(vViewPosition)), 0.0, 1.0), 3.0);
        totalEmissiveRadiance += toy.glow + uRim * edge * bent * uTint * smoothstep(-0.55, 0.35, toy.n.y);`);
  };
  return m;
}

/* -------------------------------------------------------- environment --- */

// A little photo studio, so that brass and glass always have something to reflect.
const studios = new WeakMap<WebGLRenderer, { texture: Texture; users: number; free(): void }>();
export function studio(renderer: WebGLRenderer): { texture: Texture; release(): void } {
  let s = studios.get(renderer);
  if (!s) {
    const scene = new Scene();
    const dome = new Mesh(new SphereGeometry(10, 32, 16), new ShaderMaterial({
      side: BackSide, depthWrite: false,
      vertexShader: "varying vec3 vP; void main(){ vP = position; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
      fragmentShader: `varying vec3 vP; void main(){ float y = normalize(vP).y;
        vec3 c = mix(vec3(0.10, 0.075, 0.07), vec3(0.20, 0.24, 0.34), smoothstep(-0.5, 0.25, y));
        c = mix(c, vec3(0.52, 0.56, 0.66), smoothstep(0.2, 1.0, y));
        c += vec3(0.38, 0.24, 0.13) * exp(-pow((y + 0.05) * 6.0, 2.0));
        gl_FragColor = vec4(c, 1.0); }`,
    }));
    scene.add(dome);
    const card = (p: V3, size: V3, color: number, power: number) => {
      const m = new Mesh(new BoxGeometry(...size), new MeshBasicMaterial({ color: new Color(color).multiplyScalar(power) }));
      m.position.set(...p);
      m.lookAt(0, 0, 0);
      scene.add(m);
    };
    card([-5, 6, 4.5], [4.2, 3.2, 0.1], 0xfff0d8, 9);
    card([6.5, 2.5, 3], [1, 6, 0.1], 0xffd9b0, 4);
    card([5, 4, -6], [6, 2, 0.1], 0xa9c6ff, 7);
    card([-7, 1, -4], [1.2, 6, 0.1], 0x9db8ff, 5);
    card([0, 0.8, 8], [7, 0.6, 0.1], 0xffe6c4, 1.6);
    const maker = new PMREMGenerator(renderer);
    const target = maker.fromScene(scene, 0.02);
    maker.dispose();
    scene.traverse((o) => {
      const m = o as Mesh;
      m.geometry?.dispose();
      (m.material as MeshBasicMaterial | undefined)?.dispose();
    });
    s = { texture: target.texture, users: 0, free: () => target.dispose() };
    studios.set(renderer, s);
  }
  const mine = s;
  mine.users++;
  let held = true;
  return {
    texture: mine.texture,
    release() {
      if (!held) return;
      held = false;
      if (--mine.users === 0) {
        mine.free();
        studios.delete(renderer);
      }
    },
  };
}

/** How bright the place is, from its hemisphere light, so that a companion never looks pasted in. */
export function ambience(scene: Object3D): number {
  const light = scene.children.find((c): c is HemisphereLight => c instanceof HemisphereLight);
  if (!light) return 1;
  const { color: a, groundColor: b } = light;
  const lum = (c: Color) => c.r * 0.3 + c.g * 0.59 + c.b * 0.11;
  return Math.min(1.25, 0.55 + 0.9 * light.intensity * (lum(a) * 0.7 + lum(b) * 0.3));
}

/* --------------------------------------------------------------- eyes --- */

export interface EyeUniforms {
  uLook: { value: Vector2 };
  /** x upper lid, y lower lid, z anger, w happy arc. */
  uLids: { value: { x: number; y: number; z: number; w: number } };
  uPupil: { value: number };
}

/** Two domes in the frame of the head bone. `at` is the left eye (+X); the other is mirrored. */
export function eyeGeometry(o: { at: V3; size: [number, number]; depth: number; yaw: number; pitch?: number; roll?: number }, head: V3): BufferGeometry {
  const rings = 9, around = 36;
  const pos: number[] = [], nor: number[] = [], mask: number[] = [], index: number[] = [];
  const p = new Vector3(), n = new Vector3();
  for (const side of [1, -1]) {
    const m = new Matrix4().makeRotationFromEuler(new Euler(o.pitch ?? 0, o.yaw * side, (o.roll ?? 0) * side, "YXZ"))
      .setPosition(o.at[0] * side - head[0], o.at[1] - head[1], o.at[2] - head[2]);
    const base = pos.length / 3;
    for (let r = 0; r <= rings; r++) for (let i = 0; i < around; i++) {
      const k = Math.sin((r / rings) * Math.PI * 0.5), a = (i / around) * Math.PI * 2;
      const x = Math.cos(a) * k, y = Math.sin(a) * k, z = Math.sqrt(Math.max(0, 1 - k * k));
      p.set(x * o.size[0], y * o.size[1], z * o.depth).applyMatrix4(m);
      n.set(x / o.size[0], y / o.size[1], Math.max(z, 0.05) / o.depth).normalize().transformDirection(m);
      pos.push(p.x, p.y, p.z);
      nor.push(n.x, n.y, n.z);
      mask.push(x, y, side, 0);
      if (r < rings) {
        const j = (i + 1) % around, q = base + r * around;
        index.push(q + i, q + around + i, q + around + j, q + i, q + around + j, q + j);
      }
    }
  }
  const g = new BufferGeometry(), count = pos.length / 3;
  const set = (name: string, v: number[], size: number) => g.setAttribute(name, new BufferAttribute(new Float32Array(v), size));
  set("position", pos, 3);
  set("normal", nor, 3);
  set("aMask", mask, 4);
  set("color", new Array(count * 3).fill(1), 3);
  set("aSurf", Array.from({ length: count }, () => [0.12, 0, 0, 1]).flat(), 4);
  g.setIndex(index);
  return g;
}

/**
 * Eyes with lids drawn on the dome. `iris` is the body of `void iris(vec2 q, vec2 p, inout Toy s)`:
 * q is centred on the gaze, p on the eye.
 */
export function eyeMaterial(o: { key: string; iris: string; lid: string; uniforms: Uniforms; lash?: V3; lidRough?: number; lidMetal?: number; sink?: number; lashGlow?: V3 }): { material: MeshStandardMaterial; eyes: EyeUniforms } {
  const eyes: EyeUniforms = { uLook: { value: new Vector2() }, uLids: { value: { x: 0, y: 0, z: 0, w: 0 } }, uPupil: { value: 0 } };
  const lash = (o.lash ?? [0.03, 0.014, 0.012]).map((v) => v.toFixed(4)).join(",");
  const material = toyMaterial({
    // Closed lids lie flat instead of bulging.
    vertex: "transformed -= normal * uSink * max(uLids.w, smoothstep(0.4, 1.0, uLids.x));", vertexHead: "uniform vec4 uLids; uniform float uSink;",
    key: "eye-" + o.key, physical: true, uniforms: { ...o.uniforms, ...eyes, uSink: { value: o.sink ?? 0.012 } },
    params: { clearcoat: 1, clearcoatRoughness: 0.04, specularIntensity: 0.5 },
    head: /* glsl */ `
      uniform vec2 uLook; uniform vec4 uLids; uniform float uPupil, uPower;
      ${SPARKLE}
      void iris(vec2 q, vec2 p, inout Toy s) { ${o.iris} }
      void lid(vec2 p, inout Toy s) { ${o.lid} }`,
    paint: /* glsl */ `
      vec2 p = s.mask.xy;
      float side = s.mask.z;
      vec2 slide = clamp(s.view.xy / max(s.view.z, 0.35), -1.2, 1.2) * 0.07;
      iris((p - uLook) + slide * (1.0 - dot(p, p)), p, s);
      Toy skin = s;
      s.color *= mix(0.45, 1.0, smoothstep(1.02, 0.7, length(p)));
      float inner = -p.x * side;
      float top = mix(1.25, -0.12, uLids.x) - uLids.z * inner * 0.55 * (0.55 + 0.45 * uLids.x) - (1.0 - uLids.x) * 0.25 * p.x * p.x - uLids.x * 0.12 * (1.0 - p.x * p.x);
      float low = mix(-1.25, 0.1, uLids.y);
      /* A happy eye is a rounded arch: both lids close onto it. */
      float arch = 0.30 - 0.72 * p.x * p.x;
      top = mix(top, arch, uLids.w);
      low = min(mix(low, arch, uLids.w), top);
      float e = fwidth(p.y) * 1.2 + 0.01;
      float open = smoothstep(-e, e, top - p.y) * smoothstep(-e, e, p.y - low);
      float thick = mix(${o.lashGlow ? "0.03" : "0.075"}, ${o.lashGlow ? "0.10" : "0.14"} * sqrt(max(1.0 - p.x * p.x, 0.0)), max(uLids.w, smoothstep(0.7, 1.0, uLids.x)));
      float line = 1.0 - smoothstep(thick, thick + e * 2.0, min(abs(p.y - top), mix(9.0, abs(p.y - low), smoothstep(0.35, 0.0, top - low))));
      skin.glow = vec3(0.0); skin.rough = ${(o.lidRough ?? 0.6).toFixed(2)}; skin.metal = ${(o.lidMetal ?? 0).toFixed(2)}; skin.coat = 0.15;
      lid(p, skin);
      skin.color *= mix(0.72, 1.0, smoothstep(0.0, 0.3, max(p.y - top, low - p.y)));
      /* Lids cast a soft shadow on the eye. */
      float under = smoothstep(0.0, 0.5, top - p.y);
      s.color *= mix(0.45, 1.0, under);
      s.glow *= mix(0.6, 1.0, under);
      s.color = mix(skin.color, s.color, open);
      s.glow = mix(skin.glow, s.glow, open);
      s.rough = mix(skin.rough, s.rough, open);
      s.metal = mix(skin.metal, s.metal, open);
      s.coat = mix(skin.coat, s.coat, open);
      s.color = mix(s.color, vec3(${lash}), line);
      s.glow = mix(s.glow, vec3(${(o.lashGlow ?? [0, 0, 0]).map((v) => v.toFixed(3)).join(",")}) * smoothstep(0.35, 0.9, max(uLids.x, uLids.w)), line);`,
  });
  return { material, eyes };
}

/** Two painted catchlights, the thing that makes an eye look alive. */
const SPARKLE = /* glsl */ `
  float sparkle(vec2 p) {
    vec2 a = (p - vec2(-0.30, 0.40)) / vec2(0.23, 0.27), b = (p - vec2(0.32, -0.34)) / 0.12;
    return smoothstep(1.12, 0.8, length(a)) + 0.6 * smoothstep(1.2, 0.7, length(b));
  }`;

/* ------------------------------------------------------------- ground --- */

/** Contact shadow and spill light in one quad. Works on every quality tier. */
export class Ground {
  readonly mesh: Mesh<PlaneGeometry, ShaderMaterial>;
  constructor(radius: number, glow: Color, dark = 0.62) {
    this.mesh = new Mesh(new PlaneGeometry(2, 2).rotateX(-Math.PI / 2), new ShaderMaterial({
      transparent: true, depthWrite: false, polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -2,
      blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor,
      uniforms: { uGlow: { value: glow }, uDark: { value: dark }, uCore: { value: 0.3 } },
      vertexShader: "varying vec2 vP; void main(){ vP = position.xz; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
      fragmentShader: /* glsl */ `
        uniform vec3 uGlow; uniform float uDark, uCore; varying vec2 vP;
        void main() {
          float r = length(vP);
          float shade = smoothstep(uCore + 0.28, uCore * 0.4, r) * uDark;
          float lit = pow(clamp(1.0 - r, 0.0, 1.0), 2.4);
          gl_FragColor = vec4(uGlow * lit * (1.0 - shade), shade);
          #include <tonemapping_fragment>
          #include <colorspace_fragment>
        }`,
    }));
    this.mesh.scale.setScalar(radius);
    this.mesh.position.y = 0.022;
    this.mesh.renderOrder = 1;
  }
  /** Height of the body above the ground softens the shadow. */
  set(height: number, glow: Color, amount: number) {
    const u = this.mesh.material.uniforms;
    u.uDark.value = Math.min(0.85, 0.66 / (1 + height * 1.4));
    u.uCore.value = 0.3 + height * 0.06;
    u.uGlow.value.copy(glow).multiplyScalar(amount);
  }
  dispose() {
    this.mesh.geometry.dispose();
    this.mesh.material.dispose();
  }
}

/* -------------------------------------------------------------- flame --- */

/** Living fire, or living shadow. The geometry carries aFlame: along, liveliness, seed, lick. */
export function flameMaterial(o: { uniforms: Uniforms; ramp: [V3, V3, V3, V3]; solid?: number; speed?: number; wild?: number; rise?: number }): ShaderMaterial {
  return new ShaderMaterial({
    transparent: true, depthWrite: false,
    blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor,
    uniforms: {
      ...o.uniforms,
      uRamp: { value: o.ramp.map((c) => new Vector3(...c)) }, uSolid: { value: o.solid ?? 0.85 },
      uSpeed: { value: o.speed ?? 1 }, uWild: { value: o.wild ?? 1 }, uRise: { value: o.rise ?? 1 },
    },
    vertexShader: /* glsl */ `
      #include <common>
      #include <skinning_pars_vertex>
      attribute vec4 aFlame; attribute vec3 aRoot;
      uniform float uTime, uSpeed, uWild, uRise, uPower;
      varying vec3 vN, vV, vP; varying vec4 vF;
      ${NOISE}
      void main() {
        #include <beginnormal_vertex>
        #include <skinbase_vertex>
        #include <skinnormal_vertex>
        #include <begin_vertex>
        float t = uTime * uSpeed;
        float life = 1.0;
        if (aFlame.w > 0.5) {
          /* A lick: grows, climbs, lets go and burns out. */
          float c = fract(abs(t) * (0.55 + aFlame.z * 0.35) + aFlame.z * 7.31);
          life = c;
          float size = smoothstep(0.0, 0.3, c) * (1.0 - c) * 1.5 * (0.75 + 0.45 * uPower);
          transformed = aRoot + (transformed - aRoot) * vec3(size, size * (1.0 + c * 0.7), size);
          transformed += vec3(sin(c * 9.0 + aFlame.z * 40.0) * 0.045 * c, c * c * 0.34 * uRise, 0.0);
        } else {
          float free = smoothstep(0.05, 0.75, aFlame.x) * smoothstep(1.02, 0.72, aFlame.x) * aFlame.y;
          vec3 q = position * vec3(7.0, 4.2, 7.0) - vec3(0.0, t * 3.4, 0.0);
          float n = noise3(q) - 0.42;
          float m = noise3(q * 2.1 + 9.0) - 0.5;
          transformed += normal * (n * 0.17 + m * 0.06) * free * uWild * (0.7 + 0.5 * uPower);
          transformed.y += max(n, 0.0) * 0.16 * free * uWild;
          transformed.xz += vec2(sin(t * 5.1 + position.y * 6.0), cos(t * 4.3 + position.y * 5.0)) * 0.03 * aFlame.x * aFlame.x * (0.4 + 0.6 * aFlame.y);
          transformed += normal * uPower * 0.02 * free;
        }
        #include <skinning_vertex>
        vec4 mv = modelViewMatrix * vec4(transformed, 1.0);
        gl_Position = projectionMatrix * mv;
        vN = normalMatrix * objectNormal; vV = -mv.xyz; vP = position; vF = vec4(aFlame.xyz, aFlame.w > 0.5 ? life : -1.0);
      }`,
    fragmentShader: /* glsl */ `
      uniform float uTime, uSpeed, uPower, uSolid; uniform vec3 uRamp[4];
      varying vec3 vN, vV, vP; varying vec4 vF;
      ${NOISE}
      void main() {
        float t = uTime * uSpeed;
        float facing = abs(dot(normalize(vN), normalize(vV)));
        vec3 q = vP * vec3(8.0, 4.6, 8.0) - vec3(0.0, t * 3.0, 0.0);
        float n = fbm(q);
        float fade = vF.w >= 0.0 ? 1.0 - vF.w * 0.8 : 1.0 - vF.x * 0.5;
        float heat = facing * facing * 0.72 * fade + (n - 0.5) * 1.15 + 0.06 + uPower * mix(0.12, 0.02, step(0.0, uPower));
        vec3 c = mix(uRamp[0], uRamp[1], smoothstep(0.02, 0.3, heat));
        c = mix(c, uRamp[2], smoothstep(0.32, 0.58, heat));
        c = mix(c, uRamp[3], smoothstep(0.62, 0.92, heat));
        float rag = vF.w >= 0.0 ? vF.w * 0.5 : smoothstep(0.35, 1.0, vF.x) * 0.55;
        float a = smoothstep(0.03, vF.w >= 0.0 ? 0.75 : 0.32, facing - (0.62 - n) * rag * 1.5);
        a *= smoothstep(0.0, 0.12, vF.x + step(0.0, vF.w));
        gl_FragColor = vec4(c * a, a * uSolid);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }`,
  });
}
