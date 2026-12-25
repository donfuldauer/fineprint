// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/** Building blocks shared by the neon and meridian battlefields. */
import {
  BoxGeometry, BufferAttribute, BufferGeometry, CatmullRomCurve3, Color, CustomBlending, DoubleSide,
  DynamicDrawUsage, Euler, Group, HalfFloatType, InstancedBufferAttribute, InstancedBufferGeometry,
  LatheGeometry, LinearFilter, LinearMipmapLinearFilter, MathUtils, Matrix4, Mesh, MeshBasicMaterial,
  MeshStandardMaterial, OneFactor, OneMinusSrcAlphaFactor, PlaneGeometry, Quaternion, ShaderMaterial,
  SphereGeometry, TubeGeometry, UnsignedByteType, Vector2, Vector3, WebGLRenderTarget,
  type IUniform, type Material, type Object3D, type Texture, type WebGLRenderer,
} from "three";
import { FullScreenQuad } from "three/addons/postprocessing/Pass.js";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import type { ManaColor, Prop } from "../../contracts";

export const MANA: Record<ManaColor, string> = {
  W: "#f6e3a8", U: "#4da3ff", B: "#a06cd5", R: "#ff6a3d", G: "#5fce6b",
};
export const manaColor = (colors: ManaColor[]) => {
  const c = new Color(0, 0, 0);
  if (!colors.length) return c.set("#c9d2dc");
  for (const m of colors) c.add(new Color(MANA[m]));
  return c.multiplyScalar(1 / colors.length);
};

/** Small seeded generator, so a scene is the same every time. */
export function rng(seed: number) {
  let a = seed >>> 0;
  const next = () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  return Object.assign(next, {
    range: (lo: number, hi: number) => lo + (hi - lo) * next(),
    pick: <T,>(list: readonly T[]) => list[Math.floor(next() * list.length)],
    sign: () => (next() < 0.5 ? -1 : 1),
  });
}
export type Rng = ReturnType<typeof rng>;

/** Everything that has to be given back to the GPU. */
export class Bin {
  private items = new Set<{ dispose(): void }>();
  keep<T extends { dispose(): void }>(item: T): T {
    this.items.add(item);
    return item;
  }
  /** Also walks a tree for geometry and materials. */
  dispose(root?: Object3D) {
    root?.traverse((o) => {
      const m = o as Mesh;
      m.geometry?.dispose();
      for (const x of m.material ? (Array.isArray(m.material) ? m.material : [m.material]) : []) (x as Material).dispose();
      if ("isInstancedMesh" in o) (o as unknown as { dispose(): void }).dispose();
    });
    for (const x of this.items) x.dispose();
    this.items.clear();
  }
}

export const NOISE = /* glsl */ `
  float hash1(float p) { p = fract(p * 0.1031); p *= p + 33.33; return fract(p * (p + p)); }
  float hash21(vec2 p) { vec3 q = fract(vec3(p.xyx) * 0.1031); q += dot(q, q.yzx + 33.33); return fract((q.x + q.y) * q.z); }
  vec2 hash22(vec2 p) { vec3 q = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973)); q += dot(q, q.yzx + 33.33); return fract((q.xx + q.yz) * q.zy); }
  float hash31(vec3 p) { p = fract(p * 0.1031); p += dot(p, p.zyx + 31.32); return fract((p.x + p.y) * p.z); }
  vec3 hash33(vec3 p) { p = fract(p * vec3(0.1031, 0.1030, 0.0973)); p += dot(p, p.yxz + 33.33); return fract((p.xxy + p.yxx) * p.zyx); }
  float vnoise(vec2 p) {
    vec2 i = floor(p), f = fract(p); f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash21(i), hash21(i + vec2(1, 0)), f.x), mix(hash21(i + vec2(0, 1)), hash21(i + vec2(1, 1)), f.x), f.y);
  }
  float vnoise3(vec3 p) {
    vec3 i = floor(p), f = fract(p); f = f * f * (3.0 - 2.0 * f);
    return mix(
      mix(mix(hash31(i), hash31(i + vec3(1,0,0)), f.x), mix(hash31(i + vec3(0,1,0)), hash31(i + vec3(1,1,0)), f.x), f.y),
      mix(mix(hash31(i + vec3(0,0,1)), hash31(i + vec3(1,0,1)), f.x), mix(hash31(i + vec3(0,1,1)), hash31(i + vec3(1,1,1)), f.x), f.y), f.z);
  }
  float fbm(vec2 p) { float s = 0.0, a = 0.5; for (int i = 0; i < 5; i++) { s += a * vnoise(p); p = mat2(1.6, 1.2, -1.2, 1.6) * p + 7.1; a *= 0.5; } return s; }
  float fbm3(vec3 p) { float s = 0.0, a = 0.5; for (int i = 0; i < 5; i++) { s += a * vnoise3(p); p = p * 2.03 + 11.7; a *= 0.5; } return s; }
`;

/** Paints a texture on the GPU once. The fragment shader writes `gl_FragColor` from `vUv`. */
export function bake(
  renderer: WebGLRenderer, bin: Bin, width: number, height: number, fragment: string,
  uniforms: Record<string, IUniform> = {}, half = false,
): Texture {
  const target = bin.keep(new WebGLRenderTarget(width, height, {
    type: half ? HalfFloatType : UnsignedByteType, depthBuffer: false, generateMipmaps: true,
    minFilter: LinearMipmapLinearFilter, magFilter: LinearFilter, anisotropy: 8,
  }));
  const material = new ShaderMaterial({
    uniforms, depthTest: false, depthWrite: false,
    vertexShader: "varying vec2 vUv; void main(){ vUv = uv; gl_Position = vec4(position.xy, 0.0, 1.0); }",
    fragmentShader: "varying vec2 vUv;\n" + NOISE + fragment,
  });
  const quad = new FullScreenQuad(material);
  const before = renderer.getRenderTarget();
  renderer.setRenderTarget(target);
  quad.render(renderer);
  renderer.setRenderTarget(before);
  quad.dispose();
  material.dispose();
  return target.texture;
}

export function canvas2d(width: number, height: number, background = "#000") {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const g = canvas.getContext("2d")!;
  g.fillStyle = background;
  g.fillRect(0, 0, width, height);
  return g;
}

/* ------------------------------------------------------------- sculpting -- */

const V = (x = 0, y = 0, z = 0) => new Vector3(x, y, z);

/** Flat shaded convex solid from polygons in any winding. `worn` faces are painted as edges. */
function solid(faces: { points: Vector3[]; worn?: boolean }[]): BufferGeometry {
  const pos: number[] = [], wear: number[] = [], rims: number[] = [];
  const mid = V(), n = V(), a = V(), b = V();
  for (const { points, worn } of faces) {
    mid.set(0, 0, 0);
    for (const p of points) mid.add(p);
    n.crossVectors(a.subVectors(points[1], points[0]), b.subVectors(points[2], points[0]));
    const list = n.dot(mid) < 0 ? [...points].reverse() : points;
    for (let i = 1; i < list.length - 1; i++) {
      for (const p of [list[0], list[i], list[i + 1]]) {
        pos.push(p.x, p.y, p.z);
        wear.push(worn ? 1 : 0);
      }
      // Distance to each side; sides that only triangulate the polygon count as far away.
      const a0 = i === list.length - 2 ? 0 : 2, a1 = i === 1 ? 0 : 2;
      rims.push(1, a0, a1, 0, 1 + a0, a1, 0, a0, 1 + a1);
    }
  }
  const g = new BufferGeometry();
  g.setAttribute("position", new BufferAttribute(new Float32Array(pos), 3));
  g.setAttribute("wear", new BufferAttribute(new Float32Array(wear), 1));
  g.setAttribute("aRim", new BufferAttribute(new Float32Array(rims), 3));
  g.computeVertexNormals();
  return g;
}

/** Box with bevelled edges, the workhorse of every hard surface here. */
export function block(w: number, h: number, d: number, bevel = 0.03): BufferGeometry {
  const s = [w / 2, h / 2, d / 2], c = Math.min(bevel, w / 2.2, h / 2.2, d / 2.2);
  /** Corner (sx, sy, sz) on the face of `axis`. */
  const at = (sign: number[], axis: number) => {
    const q = sign.map((v, i) => v * (i === axis ? s[i] : s[i] - c));
    return V(q[0], q[1], q[2]);
  };
  const faces: { points: Vector3[]; worn?: boolean }[] = [];
  const S = [-1, 1];
  for (let axis = 0; axis < 3; axis++) {
    const u = (axis + 1) % 3, v = (axis + 2) % 3;
    for (const k of S) {
      const corner = (a: number, b: number) => {
        const q = [0, 0, 0];
        q[axis] = k; q[u] = a; q[v] = b;
        return at(q, axis);
      };
      faces.push({ points: [corner(-1, -1), corner(1, -1), corner(1, 1), corner(-1, 1)] });
      // The bevels shared with the faces of the next axis.
      for (const m of S) {
        const q0 = [0, 0, 0], q1 = [0, 0, 0];
        q0[axis] = q1[axis] = k; q0[u] = q1[u] = m; q0[v] = -1; q1[v] = 1;
        faces.push({ points: [at(q0, axis), at(q1, axis), at(q1, u), at(q0, u)], worn: true });
      }
    }
  }
  for (const x of S) for (const y of S) for (const z of S) {
    faces.push({ points: [at([x, y, z], 0), at([x, y, z], 1), at([x, y, z], 2)], worn: true });
  }
  return solid(faces);
}

/** Turned form from (radius, y) pairs. Short segments become worn edges. */
export function turned(profile: [number, number][], sides = 12, smooth = false): BufferGeometry {
  let g: BufferGeometry = new LatheGeometry(profile.map(([x, y]) => new Vector2(x, y)), sides);
  const uv = g.getAttribute("uv");
  const lengths = profile.slice(1).map((p, i) => Math.hypot(p[0] - profile[i][0], p[1] - profile[i][1]));
  const long = Math.max(...lengths);
  g = g.toNonIndexed();
  if (!smooth) g.computeVertexNormals();
  const v = g.getAttribute("uv"), wear = new Float32Array(v.count);
  for (let i = 0; i < v.count; i += 3) {
    const y = (v.getY(i) + v.getY(i + 1) + v.getY(i + 2)) / 3;
    const k = Math.min(lengths.length - 1, Math.floor(y * lengths.length));
    if (lengths[k] < long * 0.16) wear.fill(1, i, i + 3);
  }
  void uv;
  g.setAttribute("wear", new BufferAttribute(wear, 1));
  return g;
}

/** Pointed crystal standing on y = 0, sides irregular, tip off centre. */
export function crystal(r: Rng, radius: number, height: number, sides = 6, waist = 0.86): BufferGeometry {
  const low: Vector3[] = [], mid: Vector3[] = [], top: Vector3[] = [], cap: Vector3[] = [];
  const lean = V(r.range(-0.25, 0.25) * radius, height, r.range(-0.25, 0.25) * radius);
  const shoulder = r.range(0.62, 0.78);
  for (let i = 0; i < sides; i++) {
    const a = ((i + r.range(-0.18, 0.18)) / sides) * Math.PI * 2, k = r.range(0.84, 1.1);
    const c = Math.cos(a) * radius * k, s = Math.sin(a) * radius * k;
    low.push(V(c * waist, 0, s * waist));
    mid.push(V(c * 1.04, height * 0.16, s * 1.04));
    top.push(V(c * 0.9, height * (shoulder + r.range(-0.06, 0.06)), s * 0.9));
    cap.push(V(c * 0.1 + lean.x, height * r.range(0.97, 1), s * 0.1 + lean.z));
  }
  const faces: { points: Vector3[]; worn?: boolean }[] = [];
  const centre = height * 0.45;
  for (const p of [...low, ...mid, ...top, ...cap]) p.y -= centre;
  for (let i = 0; i < sides; i++) {
    const j = (i + 1) % sides;
    faces.push(
      { points: [low[i], low[j], mid[j], mid[i]] },
      { points: [mid[i], mid[j], top[j]] }, { points: [mid[i], top[j], top[i]] },
      { points: [top[i], top[j], cap[j]] }, { points: [top[i], cap[j], cap[i]] },
    );
  }
  faces.push({ points: low }, { points: cap });
  return solid(faces).translate(0, centre, 0);
}

export interface Rung {
  /** Outward offset from the outline and height. */
  out: number;
  y: number;
  /** Paint of the strip from this rung to the next one. */
  color?: string;
  glow?: string;
  gain?: number;
  channel?: number;
  worn?: boolean;
  metal?: number;
  rough?: number;
}

const outward = (points: Vector2[], i: number) => {
  const n = points.length, a = points[(i + n - 1) % n], b = points[i], c = points[(i + 1) % n];
  const p = b.clone().sub(a).normalize(), q = c.clone().sub(b).normalize();
  const m = new Vector2(p.y + q.y, -(p.x + q.x)).normalize();
  return m.multiplyScalar(1 / Math.max(0.35, m.x * p.y - m.y * p.x));
};
/** Offsets a closed outline (counter-clockwise in x, z seen from below, clockwise from above). */
export const grow = (points: Vector2[], by: number) =>
  points.map((p, i) => p.clone().addScaledVector(outward(points, i), by));

export interface Paint {
  at?: [number, number, number];
  turn?: [number, number, number];
  scale?: number | [number, number, number];
  color?: string;
  /** Edge paint. Default is a lighter tone of the color. */
  edge?: string;
  glow?: string;
  gain?: number;
  /** Which entry of the shared power array drives the glow. */
  channel?: number;
  metal?: number;
  rough?: number;
  /** Brightness at the bottom of the part, for painted-in occlusion. */
  foot?: number;
  matrix?: Matrix4;
}

/** Collects parts and merges them into one mesh with painted vertices. */
export class Sculpt {
  private parts: BufferGeometry[] = [];

  add(source: BufferGeometry, p: Paint = {}): this {
    const g = source.index ? source.toNonIndexed() : source.clone();
    const count = g.getAttribute("position").count;
    g.computeBoundingBox();
    const { min, max } = g.boundingBox!;
    const wear = g.getAttribute("wear") as BufferAttribute | undefined;
    const base = new Color(p.color ?? "#2a3040");
    const edge = p.edge ? new Color(p.edge) : base.clone().lerp(new Color("#9fb0c8"), 0.22).multiplyScalar(1.5);
    const glow = new Color(p.glow ?? "#000").multiplyScalar(p.gain ?? 2);
    const color = new Float32Array(count * 3), light = new Float32Array(count * 4), surf = new Float32Array(count * 2);
    const c = new Color(), at = g.getAttribute("position");
    for (let i = 0; i < count; i++) {
      const k = MathUtils.clamp((at.getY(i) - min.y) / Math.max(1e-4, max.y - min.y), 0, 1);
      c.copy(wear?.getX(i) ? edge : base).multiplyScalar(MathUtils.lerp(p.foot ?? 0.62, 1.05, k));
      color.set([c.r, c.g, c.b], i * 3);
      light.set([glow.r, glow.g, glow.b, p.channel ?? 0], i * 4);
      surf.set([p.metal ?? 0.35, p.rough ?? 0.55], i * 2);
    }
    g.setAttribute("color", new BufferAttribute(color, 3));
    g.setAttribute("glow", new BufferAttribute(light, 4));
    g.setAttribute("surf", new BufferAttribute(surf, 2));
    g.deleteAttribute("uv");
    g.deleteAttribute("wear");
    g.deleteAttribute("aRim");
    if (!g.getAttribute("normal")) g.computeVertexNormals();
    const s = p.scale ?? 1;
    g.applyMatrix4(p.matrix ?? new Matrix4().compose(
      V(...(p.at ?? [0, 0, 0])), new Quaternion().setFromEuler(new Euler(...(p.turn ?? [0, 0, 0]))),
      typeof s === "number" ? V(s, s, s) : V(...s),
    ));
    this.parts.push(g);
    source.dispose();
    return this;
  }

  /** Round bar through points. */
  pipe(points: [number, number, number][], radius: number, p: Paint = {}, sides = 6, steps = 6): this {
    const curve = new CatmullRomCurve3(points.map((q) => V(...q)), false, "catmullrom", 0.5);
    return this.add(new TubeGeometry(curve, Math.max(1, (points.length - 1) * steps), radius, sides), { foot: 1, ...p });
  }

  /** Runs a profile around an outline, mitred at the corners. */
  sweep(outline: Vector2[], rungs: Rung[], closed = true): this {
    const rings = rungs.map((r) => grow(outline, r.out));
    for (let j = 0; j < rungs.length - 1; j++) {
      const pos: number[] = [], a = rungs[j], b = rungs[j + 1];
      for (let i = 0; i < outline.length - (closed ? 0 : 1); i++) {
        const k = (i + 1) % outline.length;
        const A = rings[j][i], B = rings[j][k], C = rings[j + 1][k], D = rings[j + 1][i];
        pos.push(A.x, a.y, A.y, C.x, b.y, C.y, B.x, a.y, B.y, A.x, a.y, A.y, D.x, b.y, D.y, C.x, b.y, C.y);
      }
      const g = new BufferGeometry();
      g.setAttribute("position", new BufferAttribute(new Float32Array(pos), 3));
      g.computeVertexNormals();
      this.add(g, {
        color: a.color, glow: a.glow, gain: a.gain, channel: a.channel, metal: a.metal, rough: a.rough,
        foot: a.worn ? 1.05 : 0.8,
      });
    }
    return this;
  }

  geometry(): BufferGeometry {
    const g = mergeGeometries(this.parts)!;
    for (const p of this.parts) p.dispose();
    this.parts = [];
    return g;
  }

  mesh(material: Material, shadows = true): Mesh {
    const m = new Mesh(this.geometry(), material);
    m.castShadow = m.receiveShadow = shadows;
    return m;
  }
}

/** Shared brightness of every glowing thing, by channel. Channel 0 stays 1 unless the world says so. */
export const CHANNELS = 24;
export const powers = (): IUniform<number[]> => ({ value: new Array<number>(CHANNELS).fill(1) });

/** The one hard-surface material: vertex paint, brushed grime and glow. */
export function paintMaterial(power: IUniform<number[]>, wet = 0, envMap: Texture | null = null, env = 1) {
  const m = new MeshStandardMaterial({ vertexColors: true, metalness: 1, roughness: 1, envMap, envMapIntensity: env, side: DoubleSide });
  m.onBeforeCompile = (s) => {
    s.uniforms.uPower = power;
    s.vertexShader = s.vertexShader
      .replace("#include <common>", `#include <common>
        attribute vec4 glow; attribute vec2 surf; uniform float uPower[${CHANNELS}];
        varying vec3 vGlow, vPaint; varying vec2 vSurf; varying float vUp;`)
      .replace("#include <begin_vertex>", `#include <begin_vertex>
        vGlow = glow.rgb * uPower[int(glow.a + 0.5)]; vPaint = position; vSurf = surf; vUp = normal.y;`);
    s.fragmentShader = s.fragmentShader
      .replace("#include <common>", `#include <common>
        varying vec3 vGlow, vPaint; varying vec2 vSurf; varying float vUp;` + NOISE)
      .replace("#include <color_fragment>", `#include <color_fragment>
        float grime = vnoise3(vPaint * 2.3) * 0.5 + vnoise3(vPaint * 7.0) * 0.3 + vnoise3(vPaint * vec3(38.0, 5.0, 38.0)) * 0.2;
        diffuseColor.rgb *= 0.62 + grime * 0.72;`)
      .replace("#include <roughnessmap_fragment>", `
        float roughnessFactor = clamp(vSurf.y + (grime - 0.5) * 0.45 - ${wet.toFixed(2)} * smoothstep(0.6, 1.0, vUp) * smoothstep(0.42, 0.6, grime), 0.08, 1.0);`)
      .replace("#include <metalnessmap_fragment>", "float metalnessFactor = vSurf.x;")
      .replace("#include <emissivemap_fragment>", "totalEmissiveRadiance += vGlow;");
  };
  m.customProgramCacheKey = () => "lumen-paint-" + wet;
  return m;
}

/* ------------------------------------------------------------- particles -- */

export interface Emit {
  at: Vector3;
  velocity: Vector3;
  /** Random spread added to the velocity. */
  spread?: number;
  color: Color;
  life: number;
  size: number;
  gravity?: number;
  drag?: number;
  floor?: number;
  /** Size multiplier at the end of life. */
  grow?: number;
  /** spark: stretched streak. puff: soft lit cloud. glow: round mote. ring: flat on the ground. */
  style?: "spark" | "puff" | "glow" | "ring";
  delay?: number;
}
const STYLE = { spark: 0, puff: 1, glow: 2, ring: 3 };

function quadInstances(count: number) {
  const plane = new PlaneGeometry(1, 1), g = new InstancedBufferGeometry();
  g.index = plane.index;
  g.setAttribute("position", plane.getAttribute("position"));
  g.instanceCount = count;
  return g;
}

/** One pooled draw call for sparks, steam, motes and ground rings. */
export class Particles extends Mesh<InstancedBufferGeometry, ShaderMaterial> {
  private cursor = 0;
  private random = rng(77);
  private live = 0;
  private now = 0;
  private dirty = false;
  private attributes: InstancedBufferAttribute[];

  constructor(private capacity: number) {
    const g = quadInstances(capacity);
    const attr = (size: number) => new InstancedBufferAttribute(new Float32Array(capacity * size), size).setUsage(DynamicDrawUsage) as InstancedBufferAttribute;
    const list = [attr(3), attr(3), attr(3), attr(4), attr(4)];
    ["aPos", "aVel", "aColor", "aLife", "aKind"].forEach((n, i) => g.setAttribute(n, list[i]));
    super(g, new ShaderMaterial({
      uniforms: { uTime: { value: 0 } },
      transparent: true, depthWrite: false, side: DoubleSide,
      blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor,
      vertexShader: /* glsl */ `
        attribute vec3 aPos, aVel, aColor; attribute vec4 aLife, aKind;
        uniform float uTime; varying vec2 vUv; varying vec3 vColor; varying float vK, vStyle, vSeed;
        vec3 place(float a) {
          float d = max(aKind.y, 0.001), g = aLife.w, f = aKind.z;
          float s = (1.0 - exp(-d * a)) / d;
          vec3 p = aPos + aVel * s;
          if (g > 0.0) {
            float h = max(aPos.y - f, 0.0), v = aVel.y;
            float t1 = (v + sqrt(v * v + 2.0 * g * h)) / g, v1 = 0.42 * sqrt(v * v + 2.0 * g * h), b = a - t1;
            p.y = b < 0.0 ? aPos.y + v * a - 0.5 * g * a * a : f + max(0.0, v1 * b - 0.5 * g * b * b);
          } else p.y -= 0.5 * g * a * a;
          return p;
        }
        void main() {
          float age = uTime - aLife.x; vK = age / max(aLife.y, 0.001); vStyle = aKind.x; vUv = position.xy * 2.0;
          vColor = aColor; vSeed = fract(aLife.x * 7.13 + aPos.x * 3.7 + aVel.z * 5.1);
          if (vK < 0.0 || vK > 1.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
          float size = aLife.z * mix(1.0, aKind.w, vStyle < 0.5 ? vK : 1.0 - (1.0 - vK) * (1.0 - vK));
          vec3 p = place(age);
          vec4 mv = viewMatrix * vec4(p, 1.0);
          if (vStyle < 0.5) {
            vec4 back = viewMatrix * vec4(place(max(0.0, age - 0.055)), 1.0);
            vec2 dir = mv.xy - back.xy; float len = length(dir);
            dir = len > 1e-5 ? dir / len : vec2(1.0, 0.0);
            mv.xy += dir * position.x * (len + size) + vec2(-dir.y, dir.x) * position.y * size;
          } else if (vStyle < 2.5) mv.xy += position.xy * size;
          else mv = viewMatrix * vec4(p + vec3(position.x, 0.0, position.y) * size, 1.0);
          gl_Position = projectionMatrix * mv;
        }`,
      fragmentShader: /* glsl */ `
        varying vec2 vUv; varying vec3 vColor; varying float vK, vStyle, vSeed;
        ${NOISE}
        void main() {
          float r = length(vUv), fade = 1.0 - vK, a = 0.0; vec3 c;
          if (vStyle < 0.5) c = vColor * exp(-r * r * 4.0) * fade * smoothstep(1.0, 0.7, r);
          else if (vStyle < 1.5) {
            float n = vnoise(vUv * 2.2 + vSeed * 40.0 + vK) * 0.6 + vnoise(vUv * 5.0 - vSeed * 30.0 - vK) * 0.4;
            a = smoothstep(1.0, 0.15, r + (n - 0.5) * 0.9) * smoothstep(0.0, 0.12, vK) * fade * fade * 0.34;
            c = vColor * a * (0.75 + 0.5 * vUv.y * 0.5 + n * 0.3);
          } else if (vStyle < 2.5) c = vColor * (exp(-r * r * 9.0) + 0.25 * exp(-r * r * 2.5)) * smoothstep(1.0, 0.6, r) * fade * smoothstep(0.0, 0.06, vK);
          else { float w = mix(0.16, 0.03, vK); c = vColor * smoothstep(w, 0.0, abs(r - 0.94 + w)) * fade * fade; }
          gl_FragColor = vec4(c, a);
        }`,
    }));
    this.attributes = list;
    this.frustumCulled = false;
    this.renderOrder = 20;
  }

  emit(e: Emit, count = 1) {
    const [pos, vel, col, life, kind] = this.attributes.map((a) => a.array as Float32Array);
    const r = this.random, spread = e.spread ?? 0;
    for (let n = 0; n < count; n++) {
      const i = this.cursor;
      this.cursor = (this.cursor + 1) % this.capacity;
      pos.set([e.at.x, e.at.y, e.at.z], i * 3);
      // Uniform in a ball looks better than a cube.
      const th = r() * Math.PI * 2, u = r.range(-1, 1), k = spread * Math.cbrt(r()), s = Math.sqrt(1 - u * u);
      vel.set([e.velocity.x + Math.cos(th) * s * k, e.velocity.y + u * k, e.velocity.z + Math.sin(th) * s * k], i * 3);
      const dim = r.range(0.7, 1.15);
      col.set([e.color.r * dim, e.color.g * dim, e.color.b * dim], i * 3);
      const span = e.life * r.range(0.7, 1.15), start = this.now + (e.delay ?? 0);
      life.set([start, span, e.size * r.range(0.75, 1.2), e.gravity ?? 0], i * 4);
      kind.set([STYLE[e.style ?? "spark"], e.drag ?? 0.4, e.floor ?? -60, e.grow ?? 0.3], i * 4);
      this.live = Math.max(this.live, start + span);
    }
    this.dirty = true;
  }

  update(t: number) {
    this.now = t;
    this.material.uniforms.uTime.value = t;
    this.visible = this.live > t;
    if (!this.dirty) return;
    for (const a of this.attributes) a.needsUpdate = true;
    this.dirty = false;
  }
}

export interface Halo {
  at: Vector3;
  color: Color;
  size: number;
  channel?: number;
}
/** Soft light blooms painted around practicals. They carry the glow when bloom is off. */
export function halos(list: Halo[], power: IUniform<number[]>): Mesh<InstancedBufferGeometry, ShaderMaterial> {
  const g = quadInstances(list.length);
  g.setAttribute("aAt", new InstancedBufferAttribute(new Float32Array(list.flatMap((h) => [h.at.x, h.at.y, h.at.z, h.size])), 4));
  g.setAttribute("aColor", new InstancedBufferAttribute(new Float32Array(list.flatMap((h) => [h.color.r, h.color.g, h.color.b, h.channel ?? 0])), 4));
  const m = new Mesh(g, new ShaderMaterial({
    uniforms: { uPower: power }, transparent: true, depthWrite: false,
    blending: CustomBlending, blendSrc: OneFactor, blendDst: OneFactor,
    vertexShader: /* glsl */ `
      attribute vec4 aAt, aColor; uniform float uPower[${CHANNELS}]; varying vec2 vUv; varying vec3 vColor;
      void main() {
        vUv = position.xy * 2.0; vColor = aColor.rgb * uPower[int(aColor.a + 0.5)];
        vec4 mv = modelViewMatrix * vec4(aAt.xyz, 1.0);
        mv.xy += position.xy * aAt.w; mv.z += min(aAt.w * 0.3, 0.5);
        gl_Position = projectionMatrix * mv;
      }`,
    fragmentShader: /* glsl */ `
      varying vec2 vUv; varying vec3 vColor;
      void main() { float r = length(vUv), k = max(0.0, 1.0 - r); gl_FragColor = vec4(vColor * (k * k * k * 0.8 + 0.5 * exp(-r * r * 30.0)), 0.0); }`,
  }));
  m.frustumCulled = false;
  m.renderOrder = 10;
  return m;
}

/* --------------------------------------------------------------- motion -- */

export class Spring {
  x = 0;
  v = 0;
  target = 0;
  constructor(public stiffness = 120, public damping = 9) {}
  update(dt: number) {
    // Two half steps keep stiff springs calm at 20 fps.
    for (let i = 0; i < 2; i++) {
      this.v += ((this.target - this.x) * this.stiffness - this.v * this.damping) * dt * 0.5;
      this.x += this.v * dt * 0.5;
    }
    return this.x;
  }
}

export interface Body {
  at: Vector3;
  v: Vector3;
  spin: Vector3;
  turn: Quaternion;
  size: number;
  radius: number;
  bounce: number;
  /** Seconds left, then it shrinks away. */
  life: number;
  awake: boolean;
  hit?(speed: number): void;
  sync(b: Body): void;
}
const DQ = new Quaternion(), AX = new Vector3();
/** Tiny rigid-body world: gravity, bounce, rolling friction and settling. */
export class Physics {
  bodies: Body[] = [];
  /** `floor` returns the ground height below a point, or -Infinity over the drop. */
  constructor(private floor: (x: number, z: number) => number, private wall?: (b: Body) => void, public gravity = 13) {}

  add(b: Partial<Body> & Pick<Body, "at" | "sync">): Body {
    const body: Body = {
      v: V(), spin: V(), turn: new Quaternion(), size: 1, radius: 0.1, bounce: 0.45, life: 6, awake: true, ...b,
    };
    this.bodies.push(body);
    return body;
  }
  update(dt: number) {
    if (!this.bodies.length) return;
    for (const b of this.bodies) {
      b.life -= dt;
      if (b.awake) {
        b.v.y -= this.gravity * dt;
        b.at.addScaledVector(b.v, dt);
        const f = this.floor(b.at.x, b.at.z) + b.radius * b.size;
        // Only land from above. A body that slid off keeps falling.
        if (b.at.y < f && b.at.y > f - 0.5) {
          b.at.y = f;
          const speed = -b.v.y;
          if (speed > 0.7) {
            b.hit?.(speed);
            b.v.y = speed * b.bounce;
            b.spin.x += b.v.z * 2.4;
            b.spin.z -= b.v.x * 2.4;
          } else b.v.y = 0;
          const drag = Math.exp(-dt * 2.6);
          b.v.x *= drag;
          b.v.z *= drag;
          b.spin.multiplyScalar(Math.exp(-dt * 5));
          if (b.v.lengthSq() < 0.004 && b.spin.lengthSq() < 0.05) b.awake = false;
        }
        this.wall?.(b);
        const w = b.spin.length();
        if (w > 1e-3) b.turn.premultiply(DQ.setFromAxisAngle(AX.copy(b.spin).multiplyScalar(1 / w), w * dt));
      }
      b.sync(b);
    }
    if (this.bodies.some((b) => b.life <= 0 || b.at.y < -40)) this.bodies = this.bodies.filter((b) => b.life > 0 && b.at.y >= -40);
  }
}

/** Runs small timed animations. */
export class Timeline {
  private jobs: { start: number; span: number; fn(k: number): void; done?(): void }[] = [];
  private now = 0;
  play(span: number, fn: (k: number) => void, delay = 0, done?: () => void) {
    this.jobs.push({ start: this.now + delay, span, fn, done });
  }
  after(delay: number, fn: () => void) {
    this.play(0.0001, () => {}, delay, fn);
  }
  update(t: number) {
    this.now = t;
    if (!this.jobs.length) return;
    const list = this.jobs;
    this.jobs = [];
    for (const j of list) {
      const k = (t - j.start) / j.span;
      if (k >= 0) j.fn(Math.min(1, k));
      if (k >= 1) j.done?.();
      else this.jobs.push(j);
    }
  }
}

const unseen = () => new MeshBasicMaterial({ visible: false });
/** Click target that is never drawn. */
export function target(parent: Object3D, size: [number, number, number] | number, at: [number, number, number] = [0, 0, 0]) {
  const m = new Mesh(typeof size === "number" ? new SphereGeometry(size, 8, 6) : new BoxGeometry(...size), unseen());
  m.position.set(...at);
  parent.add(m);
  return m;
}
export const prop = (object: Object3D, label: string, poke: (point: Vector3) => void): Prop => ({ object, label, poke });

export const panOf = (x: number) => MathUtils.clamp(x / 12, -0.85, 0.85);
export const damp = MathUtils.damp;
export const smooth = MathUtils.smoothstep;
export { Group, V };
