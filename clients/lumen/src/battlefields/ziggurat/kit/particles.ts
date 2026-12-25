// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  AddEquation, BufferAttribute, Color, CustomBlending, DoubleSide, DynamicDrawUsage, InstancedBufferAttribute,
  InstancedBufferGeometry, Mesh, OneFactor, OneMinusSrcAlphaFactor, ShaderMaterial, Vector3, type IUniform,
} from "three";
import type { WorldUniforms } from "./material";
import { rng, type Rng } from "./random";

/** What a particle looks like. */
export const KIND = { glow: 0, petal: 1, leaf: 2, smoke: 3, spark: 4, drop: 5, chip: 6, flame: 7, halo: 8, bat: 9, bird: 10, ring: 11 } as const;
export type Kind = keyof typeof KIND;

// Premultiplied output, so glowing and solid particles share one draw call.
const FRAGMENT = /* glsl */ `
  varying vec2 vQ; varying vec4 vCol; varying float vKind, vSeed, vLight, vFog;
  uniform float uTime; uniform vec3 fogColor;
  float n1(vec2 p) { return fract(52.9829189 * fract(dot(floor(p), vec2(0.06711056, 0.00583715)))); }
  float n2(vec2 p) { vec2 f = fract(p); f = f * f * (3.0 - 2.0 * f);
    return mix(mix(n1(p), n1(p + vec2(1.0, 0.0)), f.x), mix(n1(p + vec2(0.0, 1.0)), n1(p + 1.0), f.x), f.y); }
  void main() {
    vec2 q = vQ; float r = length(q), a = 0.0; vec3 c = vCol.rgb; float add = 0.0;
    if (vKind < 0.5) { a = pow(max(0.0, 1.0 - r), 2.2); a += smoothstep(0.3, 0.05, r); add = 1.0; }
    else if (vKind < 1.5) {
      // Petal: heart-shaped with a darker claw and soft veins.
      float y = q.y * 0.5 + 0.5, w = 0.72 * pow(max(sin(3.14159 * pow(y, 0.72)), 0.0), 0.6);
      float notch = smoothstep(0.16, 0.0, abs(q.x)) * 0.12;
      a = smoothstep(0.0, 0.06, w - abs(q.x)) * smoothstep(1.0, 0.95, y + notch);
      c *= mix(0.45, 1.15, y) * (0.88 + 0.12 * cos(q.x * 22.0 / (0.3 + y))) * vLight;
    } else if (vKind < 2.5) {
      float y = q.y * 0.5 + 0.5, w = 0.42 * pow(max(sin(3.14159 * pow(y, 0.8)), 0.0), 0.8);
      a = smoothstep(0.0, 0.05, w - abs(q.x));
      c *= (0.7 + 0.5 * smoothstep(0.0, 0.05, abs(q.x))) * mix(0.7, 1.2, y) * vLight;
    } else if (vKind < 3.5) {
      float n = n2(q * 2.2 + vSeed * 40.0 + uTime * 0.25) * 0.6 + n2(q * 5.0 - vSeed * 17.0) * 0.4;
      a = smoothstep(1.0, 0.1, r + (n - 0.5) * 0.9) * 0.55; c *= 0.7 + 0.5 * n;
    } else if (vKind < 4.5) { a = smoothstep(1.0, 0.0, abs(q.x)) * smoothstep(1.0, 0.0, abs(q.y)); a *= a; add = 1.0; }
    else if (vKind < 5.5) { a = smoothstep(1.0, 0.75, r) * (0.25 + 0.75 * smoothstep(0.35, 1.0, r)); a += 1.6 * smoothstep(0.35, 0.1, length(q - vec2(-0.3, 0.35))); add = 0.4; a = min(a, 1.0); }
    else if (vKind < 6.5) { float e = max(abs(q.x + q.y * 0.35) , abs(q.y - q.x * 0.2)); a = smoothstep(0.78, 0.7, e + 0.2 * n1(vec2(atan(q.y, q.x) * 3.0 + 9.0, vSeed * 99.0))); c *= vLight * (0.8 + 0.4 * step(0.0, q.x + q.y)); }
    else if (vKind < 7.5) {
      // Candle flame: blue root, white heart, orange tip, licking upward.
      float y = q.y * 0.5 + 0.5, lean = (n2(vec2(uTime * 2.3 + vSeed * 50.0, y * 1.6 - uTime * 1.7)) - 0.5) * 0.55 * y * y;
      float x = q.x - lean, tall = 0.80 + 0.13 * n2(vec2(uTime * 5.0 + vSeed * 90.0, 1.0));
      float k = y / tall, w = 0.40 * pow(max(k, 0.0), 0.45) * pow(max(1.0 - k, 0.0), 0.72) * 1.7;
      float d = w - abs(x), body = smoothstep(0.0, 0.16, d);
      float heart = smoothstep(0.05, 0.30, d) * smoothstep(0.02, 0.3, k);
      c = mix(vec3(1.0, 0.30, 0.05), vec3(1.0, 0.82, 0.42), heart) * vCol.rgb * (1.0 + 1.6 * heart);
      c = mix(vec3(0.12, 0.25, 1.0) * vCol.b * 2.0, c, smoothstep(0.0, 0.26, k));
      a = body * smoothstep(0.0, 0.06, k); add = 1.0;
    } else if (vKind < 8.5) { a = exp(-r * r * 5.5) - 0.004; a = max(a, 0.0) * smoothstep(1.0, 0.7, r); add = 1.0; }
    else if (vKind < 9.5) {
      // Bat: scalloped wings that flap.
      float f = 0.55 + 0.45 * sin(uTime * 13.0 + vSeed * 40.0), x = abs(q.x) / mix(0.45, 1.0, f), y = q.y + x * x * (0.45 - f * 0.9) * 0.8;
      float top = 0.24 * (1.0 - x) + 0.08 * smoothstep(0.35, 0.5, x), low = -0.02 - 0.24 * (1.0 - x) - 0.10 * abs(sin(x * 9.5));
      a = smoothstep(0.0, 0.05, min(top - y, y - low)) * step(x, 1.0);
      a = max(a, smoothstep(0.03, 0.0, length(q * vec2(1.6, 0.8)) - 0.13));
    } else if (vKind < 10.5) {
      float f = sin(uTime * 9.0 + vSeed * 40.0), x = abs(q.x), y = q.y - x * f * 0.5 + x * x * (0.35 + 0.3 * f);
      a = smoothstep(0.0, 0.04, 0.17 * pow(max(1.0 - x, 0.0), 0.7) - abs(y - 0.02));
      a = max(a, smoothstep(0.02, 0.0, length(q * vec2(1.5, 0.5) + vec2(0.0, 0.05)) - 0.12));
      c *= 0.7 + 0.8 * smoothstep(0.2, 0.9, x);
    } else { float d = abs(r - 0.86); a = smoothstep(0.13, 0.0, d); a *= a; add = 1.0; }
    a *= vCol.a;
    if (a < 0.003) discard;
    c = mix(c, fogColor * (1.0 - add), vFog);
    gl_FragColor = vec4(c * a, a * (1.0 - add) );
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }`;

const COMMON = /* glsl */ `
  attribute vec4 iPos, iCol; attribute vec4 iFx;
  varying vec2 vQ; varying vec4 vCol; varying float vKind, vSeed, vLight, vFog;
  uniform float uTime, uDrift, uWind; uniform vec3 uKeyDir; uniform vec2 uFog;
  vec3 spin(vec3 v, vec3 e) {
    vec3 s = sin(e), c = cos(e);
    v.yz = mat2(c.x, s.x, -s.x, c.x) * v.yz; v.xz = mat2(c.y, -s.y, s.y, c.y) * v.xz; v.xy = mat2(c.z, s.z, -s.z, c.z) * v.xy;
    return v;
  }
  void place(vec3 at, float size, vec3 euler, float flat_, vec2 stretch) {
    vec3 corner = vec3(position.xy * stretch, 0.0) * size;
    vec4 mv;
    vLight = 1.0;
    if (flat_ > 0.5) {
      // A gentle curl keeps petals from reading as cards.
      corner.z += (position.x * position.x + position.y * position.y * 0.6) * 0.32 * size;
      vec3 n = spin(normalize(vec3(-position.x * 0.5, -position.y * 0.3, 1.0)), euler);
      vec3 w = at + spin(corner, euler);
      vLight = 0.42 + 0.85 * abs(dot(n, uKeyDir)) + 0.25 * max(n.y, 0.0);
      mv = viewMatrix * vec4(w, 1.0);
    } else {
      mv = viewMatrix * vec4(at, 1.0);
      float s = sin(euler.z), c = cos(euler.z);
      mv.xy += mat2(c, s, -s, c) * corner.xy;
    }
    vFog = smoothstep(uFog.x, uFog.y, -mv.z);
    gl_Position = projectionMatrix * mv;
  }`;

function sprites(count: number, vertex: string, world: WorldUniforms, uniforms: Record<string, IUniform>) {
  const g = new InstancedBufferGeometry();
  g.setAttribute("position", new BufferAttribute(new Float32Array([-1, -1, 0, 1, -1, 0, 1, 1, 0, -1, 1, 0]), 3));
  g.setIndex([0, 1, 2, 0, 2, 3]);
  const make = () => new InstancedBufferAttribute(new Float32Array(count * 4), 4).setUsage(DynamicDrawUsage) as InstancedBufferAttribute;
  const iPos = make(), iCol = make(), iFx = make();
  g.setAttribute("iPos", iPos);
  g.setAttribute("iCol", iCol);
  g.setAttribute("iFx", iFx);
  g.instanceCount = count;
  const material = new ShaderMaterial({
    side: DoubleSide, transparent: true, depthWrite: false, blending: CustomBlending, blendEquation: AddEquation,
    blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor,
    uniforms: {
      uTime: world.uTime, uDrift: world.uDrift, uWind: world.uWind, uKeyDir: world.uKeyDir,
      fogColor: { value: new Color(0, 0, 0) }, uFog: { value: [1e5, 2e5] }, ...uniforms,
    },
    vertexShader: COMMON + vertex, fragmentShader: FRAGMENT,
  });
  const mesh = new Mesh(g, material);
  mesh.frustumCulled = false;
  mesh.renderOrder = 5;
  return { mesh, iPos, iCol, iFx, dispose() { g.dispose(); material.dispose(); } };
}

interface Live {
  p: Vector3; v: Vector3; e: Vector3; w: Vector3; kind: number; flat: number; size: number; grow: number; life: number; age: number;
  drag: number; gravity: number; bounce: number; color: Color; alpha: number; stretch: number; floor: number; seed: number; fadeIn: number;
}
export interface Spray {
  count: number;
  /** Speed range and spread around `dir`. 1 spread is a sphere. */
  speed?: [number, number];
  dir?: Vector3;
  spread?: number;
  size?: [number, number];
  life?: [number, number];
  color?: Color | Color[];
  alpha?: number;
  gravity?: number;
  drag?: number;
  bounce?: number;
  /** Height of the ground here. */
  floor?: number;
  grow?: number;
  /** Radius of the starting ball. */
  from?: number;
  fadeIn?: number;
}

/** Pooled particles for prop reactions. One draw call, nothing allocated after start. */
export class Burst {
  private live: Live[] = [];
  private pool: Live[] = [];
  private r: Rng = rng(4242);
  private s;
  mesh: Mesh;
  wind = new Vector3();

  constructor(cap: number, world: WorldUniforms) {
    this.s = sprites(cap, "void main() { vQ = position.xy; vCol = iCol; vKind = floor(iFx.w); vSeed = fract(iFx.w); float f = step(100.0, iFx.z); place(iPos.xyz, iPos.w, vec3(iFx.x, iFx.y, f > 0.5 ? iFx.z - 200.0 : iFx.z), f, vKind > 3.5 && vKind < 4.5 ? vec2(0.14, iFx.x) : vec2(1.0)); }", world, {});
    this.mesh = this.s.mesh;
    this.s.mesh.geometry.instanceCount = 0;
    for (let i = 0; i < cap; i++) this.pool.push({
      p: new Vector3(), v: new Vector3(), e: new Vector3(), w: new Vector3(), kind: 0, flat: 0, size: 0, grow: 0, life: 1, age: 0,
      drag: 0, gravity: 0, bounce: 0, color: new Color(), alpha: 1, stretch: 1, floor: -99, seed: 0, fadeIn: 0,
    });
  }

  emit(kind: Kind, at: Vector3, o: Spray) {
    const { r } = this, dir = o.dir, spread = o.spread ?? 1;
    const [v0, v1] = o.speed ?? [0.5, 2], [s0, s1] = o.size ?? [0.05, 0.1], [l0, l1] = o.life ?? [0.6, 1.4];
    for (let i = 0; i < o.count; i++) {
      const q = this.pool.pop();
      if (!q) return;
      const y = r() * 2 - 1, a = r() * 6.2832, k = Math.sqrt(1 - y * y);
      q.v.set(Math.cos(a) * k, y, Math.sin(a) * k);
      q.p.copy(at).addScaledVector(q.v, (o.from ?? 0.05) * Math.cbrt(r()));
      if (dir) q.v.multiplyScalar(spread).add(dir).normalize();
      q.v.multiplyScalar(r.range(v0, v1));
      q.kind = KIND[kind];
      q.flat = kind === "petal" || kind === "leaf" || kind === "chip" ? 1 : 0;
      q.e.set(r() * 6.28, r() * 6.28, r() * 6.28);
      q.w.set(r.range(-5, 5), r.range(-5, 5), r.range(-4, 4));
      if (kind === "smoke") q.w.multiplyScalar(0.12);
      q.size = r.range(s0, s1);
      q.life = r.range(l0, l1);
      q.age = 0;
      q.grow = o.grow ?? 0;
      q.gravity = o.gravity ?? (q.flat ? 1.6 : 0);
      q.drag = o.drag ?? (q.flat ? 1.8 : 0.8);
      q.bounce = o.bounce ?? 0;
      q.floor = o.floor ?? -99;
      q.alpha = o.alpha ?? 1;
      q.seed = r() * 0.98;
      q.fadeIn = o.fadeIn ?? 0.03;
      const c = o.color;
      q.color.copy(Array.isArray(c) ? r.pick(c) : c ?? q.color.setRGB(1, 1, 1));
      if (q.flat) q.color.multiplyScalar(r.range(0.75, 1.15));
      this.live.push(q);
    }
  }

  update(dt: number) {
    const { s, live } = this;
    let n = 0;
    for (let i = 0; i < live.length; i++) {
      const q = live[i];
      q.age += dt;
      if (q.age >= q.life) { this.pool.push(q); continue; }
      const drag = Math.exp(-q.drag * dt);
      q.v.multiplyScalar(drag);
      q.v.y -= q.gravity * dt;
      if (q.flat || q.kind === KIND.smoke) q.v.addScaledVector(this.wind, dt * (q.flat ? 0.8 : 0.4));
      q.p.addScaledVector(q.v, dt);
      if (q.p.y < q.floor + q.size * 0.3) {
        q.p.y = q.floor + q.size * 0.3;
        if (q.v.y < 0) q.v.y *= -q.bounce;
        q.v.x *= Math.exp(-6 * dt); q.v.z *= Math.exp(-6 * dt);
        q.w.multiplyScalar(Math.exp(-8 * dt));
        if (q.flat) q.e.x += (Math.PI / 2 - q.e.x % Math.PI) * Math.min(1, dt * 8), q.e.y *= Math.exp(-6 * dt);
      } else if (q.flat) {
        q.p.x += Math.sin(q.age * 3 + q.seed * 20) * dt * 0.25;
        q.p.z += Math.cos(q.age * 2.3 + q.seed * 9) * dt * 0.2;
      }
      q.e.addScaledVector(q.w, dt);
      const k = q.age / q.life, fade = Math.min(1, q.age / q.fadeIn) * (1 - Math.max(0, (k - 0.6) / 0.4) ** 1.5);
      const size = q.size * (1 + q.grow * k) * (q.flat ? Math.min(1, q.age * 9) : 1);
      s.iPos.setXYZW(n, q.p.x, q.p.y, q.p.z, size);
      s.iCol.setXYZW(n, q.color.r, q.color.g, q.color.b, q.alpha * fade);
      if (q.kind === KIND.spark) {
        // Streaks follow the screen direction of travel.
        const lx = q.v.x, ly = q.v.y * 0.62 - q.v.z * 0.78;
        s.iFx.setXYZW(n, 0.6 + Math.min(5, q.v.length() * 0.5), 0, Math.atan2(-lx, ly), q.kind + q.seed);
      } else s.iFx.setXYZW(n, q.e.x, q.e.y, q.flat ? 200 + (q.e.z % 6.2832) : q.e.z, q.kind + q.seed);
      live[n++] = q;
    }
    live.length = n;
    this.s.mesh.geometry.instanceCount = n;
    this.mesh.visible = n > 0;
    if (n) for (const a of [s.iPos, s.iCol, s.iFx]) {
      a.clearUpdateRanges();
      a.addUpdateRange(0, n * 4);
      a.needsUpdate = true;
    }
  }
  dispose() { this.s.dispose(); }
}

export interface DriftOptions {
  kind: Kind;
  count: number;
  /** Centre and size of the box the particles wrap around in. */
  center: [number, number, number];
  size: [number, number, number];
  velocity: [number, number, number];
  scale: [number, number];
  colors: Color[];
  alpha?: number;
  /** Sideways wander in units. */
  wander?: number;
  /** 0..1 twinkle depth. */
  twinkle?: number;
  tumble?: number;
  seed: number;
  fog?: [number, number];
}

/** Endless drifting particles that live entirely on the GPU. */
export class Drift {
  mesh: Mesh;
  /** Fades the whole layer. */
  amount = { value: 1 };
  private s;
  constructor(world: WorldUniforms, o: DriftOptions, fogColor?: Color) {
    const flat = o.kind === "petal" || o.kind === "leaf" ? 1 : 0;
    this.s = sprites(o.count, /* glsl */ `
      uniform vec3 uCenter, uBox, uVel; uniform vec4 uMove; uniform float uAmount;
      void main() {
        vQ = position.xy; vKind = iFx.w; vSeed = iFx.z;
        vec3 at = iPos.xyz * uBox + uVel * uTime * (0.6 + 0.8 * iFx.x) + vec3(uDrift - uTime, 0.0, 0.3 * (uDrift - uTime)) * (0.5 + iFx.y) * sign(uMove.x);
        vec3 k = mod(at, uBox) / uBox;
        vec3 edge = smoothstep(vec3(0.0), vec3(0.12), k) * smoothstep(vec3(1.0), vec3(0.88), k);
        float t = uTime * (0.4 + iFx.y);
        vec3 p = uCenter + (k - 0.5) * uBox + abs(uMove.x) * vec3(sin(t * 1.3 + iFx.x * 40.0), 0.35 * sin(t * 2.1 + iFx.z * 30.0), cos(t + iFx.y * 50.0));
        vCol = iCol; vCol.a *= edge.x * edge.y * edge.z * uAmount * mix(1.0, 0.5 + 0.5 * sin(uTime * (1.0 + 2.0 * iFx.x) + iFx.z * 60.0), uMove.y);
        vec3 e = vec3(iFx.xyz) * 6.283 + vec3(uTime * (0.6 + iFx.y), uTime * (iFx.x - 0.5) * 2.0, uTime * (iFx.z - 0.5)) * uMove.z;
        place(p, iPos.w, e, ${flat}.0, vec2(1.0));
      }`, world, {
      uCenter: { value: o.center }, uBox: { value: o.size }, uVel: { value: o.velocity },
      uMove: { value: [o.wander ?? 0.3, o.twinkle ?? 0, o.tumble ?? 1, 0] }, uAmount: this.amount,
      ...(o.fog ? { uFog: { value: o.fog }, fogColor: { value: fogColor ?? new Color(0, 0, 0) } } : {}),
    });
    this.mesh = this.s.mesh;
    const r = rng(o.seed);
    for (let i = 0; i < o.count; i++) {
      const c = r.pick(o.colors), b = r.range(0.75, 1.2);
      this.s.iPos.setXYZW(i, r(), r(), r(), r.range(...o.scale));
      this.s.iCol.setXYZW(i, c.r * b, c.g * b, c.b * b, o.alpha ?? 1);
      this.s.iFx.setXYZW(i, r(), r(), r() * 0.98, KIND[o.kind]);
    }
  }
  dispose() { this.s.dispose(); }
}

/** Fixed glowing sprites: flames, halos and light cones. Each can be dimmed. */
export class Glows {
  mesh: Mesh;
  private s;
  private items: { size: number; color: Color; flicker: number; level: number; stretch: number; at: Vector3; seed: number }[] = [];
  constructor(world: WorldUniforms, private cap: number) {
    this.s = sprites(cap, "void main() { vQ = position.xy; vCol = iCol; vKind = floor(iFx.w); vSeed = fract(iFx.w); place(iPos.xyz, iPos.w, vec3(0.0), 0.0, vec2(1.0, iFx.x)); }", world, {});
    this.mesh = this.s.mesh;
    this.s.mesh.geometry.instanceCount = 0;
    this.mesh.renderOrder = 6;
  }
  add(kind: "flame" | "halo" | "glow" | "ring", at: Vector3, size: number, color: Color, flicker = 0, stretch = 1): number {
    const i = this.items.length;
    if (i >= this.cap) throw new Error("Glows is full");
    const seed = ((i * 0.6180339) % 1) * 0.98;
    this.items.push({ size, color: color.clone(), flicker, level: 1, stretch, at: at.clone(), seed });
    this.s.iFx.setXYZW(i, stretch, 0, 0, KIND[kind] + seed);
    this.s.iFx.needsUpdate = true;
    this.s.mesh.geometry.instanceCount = i + 1;
    return i;
  }
  level(i: number, v: number) { this.items[i].level = v; }
  color(i: number, c: Color) { this.items[i].color.copy(c); }
  move(i: number, at: Vector3) { this.items[i].at.copy(at); }
  resize(i: number, size: number) { this.items[i].size = size; }
  /** Current brightness, so a lamp can flicker with its flame. */
  flicker(i: number, t: number) {
    const q = this.items[i], p = q.seed * 60;
    return q.level * (1 - q.flicker * (0.5 + 0.28 * Math.sin(t * 9.1 + p) + 0.22 * Math.sin(t * 17.3 + p * 2.1)));
  }
  update(t: number) {
    for (let i = 0; i < this.items.length; i++) {
      const q = this.items[i], k = this.flicker(i, t);
      this.s.iPos.setXYZW(i, q.at.x, q.at.y, q.at.z, q.level > 0.002 ? q.size * (0.75 + 0.25 * Math.min(1.5, q.level)) : 0);
      this.s.iCol.setXYZW(i, q.color.r * k, q.color.g * k, q.color.b * k, Math.min(1, q.level * 1.5));
    }
    this.s.iPos.needsUpdate = true;
    this.s.iCol.needsUpdate = true;
  }
  dispose() { this.s.dispose(); }
}
