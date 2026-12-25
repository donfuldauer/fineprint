// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  BufferAttribute, Color, CustomBlending, DynamicDrawUsage, GLSL3, InstancedBufferGeometry, InstancedInterleavedBuffer,
  InterleavedBufferAttribute, Mesh, OneFactor, OneMinusSrcAlphaFactor, RawShaderMaterial, Vector3, type IUniform,
} from "three";
import { ATLAS, SPRITE, type Sprite } from "./textures";
import { GLSL, type Rand } from "./util";

/** How a quad is oriented. */
const MODE = { face: 0, streak: 1, flat: 2, tumble: 3, flap: 4 } as const;
type Pair = readonly [number, number];

/** One spray of particles. Everything is written once, the vertex shader does the rest. */
export interface Spray {
  sprite: Sprite | readonly Sprite[];
  n: number;
  at: Vector3;
  /** Half extents of a box around `at`. */
  box?: Vector3;
  /** Radius of a flat disc around `at`; with `rim` only its edge. */
  radius?: number;
  rim?: boolean;
  dir?: Vector3;
  /** 0 a needle, 1 a wide cone, 3 nearly a sphere. */
  cone?: number;
  speed?: Pair;
  /** Speed away from `at` along the table. */
  out?: Pair;
  /** Sideways speed around `at`. */
  spinOut?: number;
  up?: Pair;
  life: Pair;
  size: Pair;
  /** Final size as a factor. */
  grow?: number;
  /** Seconds of travel that a streak is long. */
  stretch?: number;
  a: Color;
  b?: Color;
  alpha?: number;
  /** 1 glows, 0 is lit matter that covers. */
  add?: 0 | 1;
  drag?: number;
  gravity?: number;
  turb?: number;
  spin?: number;
  /** Destination, reached at the end of life; larger pull leaves later. */
  to?: Vector3;
  pull?: number;
  swirl?: number;
  /** 0 passes, 1 bounces, 2 comes to rest on the table. */
  floor?: 0 | 1 | 2;
  fadeIn?: number;
  delay?: Pair;
  mode?: keyof typeof MODE;
}

const STRIDE = 32;
const VERTEX = /* glsl */ `${GLSL}
in vec2 corner;
in vec4 a0, a1, a2, a3, a4, a5, a6, a7;
out vec2 vUv; out vec4 vA; out vec4 vB; out vec4 vK; out vec3 vRight, vUp, vWorld;
vec3 path(float t) {
  float drag = a5.x, life = a1.w, seed = a5.w;
  float e = drag > 0.01 ? (1.0 - exp(-drag * t)) / drag : t;
  float f = drag > 0.01 ? (t - e) / drag : 0.5 * t * t;
  vec3 p = a0.xyz + a1.xyz * e;
  p.y -= a5.y * f;
  float w = seed * TAU;
  vec3 sway = vec3(sin(t * 2.3 + w) + 0.5 * sin(t * 5.1 + w * 3.0), 0.6 * sin(t * 2.9 + w * 2.0), cos(t * 1.9 + w * 1.7) + 0.5 * sin(t * 4.3 + w));
  p += sway * a5.z * min(t, 1.0) ;
  if (a6.w > 0.0) {
    float k = pow(sat(t / life), a6.w);
    vec3 o = p - a6.xyz;
    o.xz = rot(a7.y * k * (0.7 + 0.6 * hash1(seed))) * o.xz;
    p = a6.xyz + o * (1.0 - k);
  }
  if (a7.z > 0.5 && p.y < 0.035) p.y = a7.z > 1.5 ? 0.035 + 0.01 * seed : 0.035 + abs(p.y - 0.035) * 0.32 * exp(-t * 0.6);
  return p;
}
void main() {
  float age = uTime - a0.w, life = a1.w;
  if (age < 0.0 || age >= life) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
  float k = age / life, seed = a5.w;
  float mode = floor(a4.w / 64.0), cell = a4.w - mode * 64.0;
  vec3 p = path(age);
  bool rest = a7.z > 1.5 && p.y < 0.05;
  float size = mix(a4.x, a4.y, 1.0 - pow(1.0 - k, 2.0));
  float turn = seed * TAU + a7.x * age * (seed > 0.5 ? 1.0 : -1.0);
  vec3 camR = vec3(viewMatrix[0][0], viewMatrix[1][0], viewMatrix[2][0]);
  vec3 camU = vec3(viewMatrix[0][1], viewMatrix[1][1], viewMatrix[2][1]);
  vec3 right, up;
  vec2 c = corner;
  if (mode < 0.5) {
    float s = sin(turn), q = cos(turn);
    right = camR * q + camU * s; up = camU * q - camR * s;
  } else if (mode < 1.5) {
    vec3 v = (path(age + 0.008) - path(max(age - 0.008, 0.0))) * 62.5;
    vec3 look = normalize(cameraPosition - p);
    float sp = length(v);
    up = sp > 0.001 ? v / sp : camU;
    right = normalize(cross(up, look) + camR * 0.0001);
    float len = max(sp * a4.z, size);
    p -= up * (len - size) * 0.8;
    up *= len / size;
  } else if (mode < 2.5) {
    float s = sin(turn), q = cos(turn);
    right = vec3(q, 0.0, s); up = vec3(s, 0.0, -q);
  } else if (mode > 3.5) {
    // Wings: flies head first along its path and beats by drawing the span in.
    vec3 v = path(age + 0.01) - path(max(age - 0.01, 0.0)), look = normalize(cameraPosition - p);
    v -= look * dot(v, look);
    up = normalize(v + camU * 0.0004);
    right = cross(up, look) * (0.66 + 0.4 * sin(age * a7.x + seed * 30.0));
  } else {
    float t1 = rest ? 0.0 : a7.x * age * (0.6 + seed) + seed * 40.0, t2 = seed * TAU + (rest ? 0.0 : age * 1.3);
    float s1 = sin(t1), c1 = cos(t1), s2 = sin(t2), c2 = cos(t2);
    right = vec3(c2, 0.0, s2);
    vec3 fwd = vec3(-s2, 0.0, c2);
    up = fwd * c1 + vec3(0.0, 1.0, 0.0) * s1;
  }
  vWorld = p + (right * c.x + up * c.y) * size;
  vRight = normalize(right); vUp = normalize(up);
  gl_Position = projectionMatrix * viewMatrix * vec4(vWorld, 1.0);
  vec2 uv = corner * 0.5 + 0.5;
  vUv = (vec2(mod(cell, ${ATLAS}.0), floor(cell / ${ATLAS}.0)) + uv) / ${ATLAS}.0;
  float env = smoothstep(0.0, max(a7.w, 0.001), k) * (1.0 - smoothstep(0.55, 1.0, k));
  float flick = a3.w > 0.5 ? 0.75 + 0.35 * sin(age * (14.0 + seed * 17.0) + seed * 60.0) : 1.0;
  vA = vec4(mix(a2.rgb, a3.rgb, smoothstep(0.05, 0.85, k)) * flick, a2.a * env);
  vB = vec4(a3.w, mode, size, seed);
  vK = vec4(k, 0.0, 0.0, 0.0);
}`;
const FRAGMENT = /* glsl */ `${GLSL}
uniform sampler2D uAtlas;
uniform vec3 uKeyDir, uKey, uSky, uGround, uGlowPos, uGlow;
in vec2 vUv; in vec4 vA; in vec4 vB; in vec4 vK; in vec3 vRight, vUp, vWorld;
out vec4 o;
void main() {
  vec4 t = texture(uAtlas, vUv);
  float a = t.a;
  // Smoke is burned away from its thin parts instead of fading like a decal.
  if (vB.x < 0.5 && vB.y < 0.5) a = smoothstep(vK.x * 0.7, vK.x * 0.7 + 0.85, a) * a * 1.15;
  a *= vA.a;
  if (vB.y < 0.5) a *= smoothstep(0.0, 0.25 + vB.z * 0.35, vWorld.y);
  if (a < 0.003) discard;
  vec3 c = vA.rgb;
  if (vB.x > 0.5) {
    float hot = max(c.r, max(c.g, c.b));
    c = mix(c, vec3(hot), pow(t.a, 5.0) * 0.45) * t.r * 2.0;
    o = vec4(c * a, 0.0);
    return;
  }
  vec2 n2 = t.gb * 2.0 - 1.0;
  vec3 f = normalize(cross(vRight, vUp)), look = normalize(cameraPosition - vWorld);
  if (dot(f, look) < 0.0) f = -f;
  vec3 n = normalize(vRight * n2.x + vUp * n2.y + f * sqrt(max(0.05, 1.0 - dot(n2, n2))));
  float d = dot(n, uKeyDir);
  float wrap = vB.y < 0.5 ? sat(d * 0.6 + 0.4) : max(d, 0.0) * 0.75 + max(-dot(f, uKeyDir), 0.0) * 0.5 + 0.15;
  vec3 g = uGlowPos - vWorld;
  float gd = dot(g, g);
  vec3 light = uKey * wrap + mix(uGround, uSky, n.y * 0.5 + 0.5) + uGlow * sat(dot(n, g) / sqrt(gd + 0.01) * 0.5 + 0.5) / (1.0 + gd * 0.7);
  float spec = vB.y < 0.5 || vB.y > 3.5 ? 0.0 : pow(max(dot(n, normalize(uKeyDir + look)), 0.0), 24.0) * 0.5;
  o = vec4((c * t.r * 2.0 * light + uKey * spec) * a, a);
}`;

/** A ring of instanced quads. One draw call, none while empty. */
class Lane {
  readonly mesh: Mesh<InstancedBufferGeometry, RawShaderMaterial>;
  private data: Float32Array;
  private buffer: InstancedInterleavedBuffer;
  private head = 0;
  private high = 0;
  private lo = Infinity;
  private hi = 0;
  private until = 0;
  time = 0;
  private uTime: IUniform<number> = { value: 0 };

  constructor(readonly capacity: number, uniforms: Record<string, IUniform>, order: number) {
    const g = new InstancedBufferGeometry();
    g.setAttribute("corner", new BufferAttribute(new Float32Array([-1, -1, 1, -1, 1, 1, -1, 1]), 2));
    g.setIndex([0, 1, 2, 0, 2, 3]);
    this.data = new Float32Array(capacity * STRIDE);
    this.buffer = new InstancedInterleavedBuffer(this.data, STRIDE, 1);
    this.buffer.setUsage(DynamicDrawUsage);
    this.buffer.onUpload(() => {
      this.lo = Infinity;
      this.hi = 0;
      this.buffer.clearUpdateRanges();
    });
    for (let i = 0; i < 8; i++) g.setAttribute("a" + i, new InterleavedBufferAttribute(this.buffer, 4, i * 4));
    g.instanceCount = 0;
    const material = new RawShaderMaterial({
      glslVersion: GLSL3, vertexShader: VERTEX, fragmentShader: FRAGMENT, uniforms: { ...uniforms, uTime: this.uTime },
      transparent: true, depthWrite: false, blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor, side: 2,
    });
    this.mesh = new Mesh(g, material);
    this.mesh.frustumCulled = false;
    this.mesh.renderOrder = order;
    this.mesh.visible = false;
  }
  /** Returns the offset of a fresh record and remembers how long it lives. */
  claim(deadline: number) {
    const i = this.head;
    this.head = (this.head + 1) % this.capacity;
    this.high = Math.max(this.high, i + 1);
    this.until = Math.max(this.until, deadline);
    this.lo = Math.min(this.lo, i);
    this.hi = Math.max(this.hi, i + 1);
    return i * STRIDE;
  }
  get store() {
    return this.data;
  }
  update(dt: number) {
    this.time += dt;
    if (this.time > this.until) {
      // Empty: start over, which also keeps the clock precise.
      this.head = this.high = this.time = this.until = 0;
      this.mesh.visible = false;
    } else {
      this.mesh.visible = this.high > 0;
      if (this.lo < this.hi) {
        this.buffer.clearUpdateRanges();
        this.buffer.addUpdateRange(this.lo * STRIDE, (this.hi - this.lo) * STRIDE);
        this.buffer.needsUpdate = true;
      }
    }
    this.mesh.geometry.instanceCount = this.high;
    this.uTime.value = this.time;
  }
  dispose() {
    this.mesh.removeFromParent();
    this.mesh.geometry.dispose();
    this.mesh.material.dispose();
  }
}

const UP = new Vector3(0, 1, 0);

/** The pooled particle system: a covering lane below a glowing one. */
export class Particles {
  private matter: Lane;
  private light: Lane;
  /** Multiplier for every count, refreshed from the quality tier. */
  density = 1;
  private v = new Vector3();
  private r = new Vector3();

  constructor(uniforms: Record<string, IUniform>, private rand: Rand, scale: number) {
    this.matter = new Lane(Math.round(3000 * scale) + 500, uniforms, 30);
    this.light = new Lane(Math.round(6000 * scale) + 1000, uniforms, 40);
  }
  get meshes() {
    return [this.matter.mesh, this.light.mesh];
  }
  emit(s: Spray) {
    const { rand, v, r } = this, add = s.add ?? 1, lane = add ? this.light : this.matter, d = lane.store;
    const pair = (p: Pair | undefined, or = 0) => (p ? p[0] + (p[1] - p[0]) * rand.next() : or);
    const exact = s.n * this.density, n = Math.floor(exact) + (rand.next() < exact % 1 ? 1 : 0);
    const dir = s.dir ?? UP, b = s.b ?? s.a, cone = s.cone ?? 0.5;
    const mode = MODE[s.mode ?? "face"] * 64;
    for (let i = 0; i < n; i++) {
      const birth = lane.time + pair(s.delay), life = pair(s.life);
      const o = lane.claim(birth + life);
      rand.unit(r);
      v.copy(dir).addScaledVector(r, cone).normalize().multiplyScalar(pair(s.speed));
      let x = s.at.x, y = s.at.y, z = s.at.z;
      const a = rand.next() * Math.PI * 2, cos = Math.cos(a), sin = Math.sin(a);
      if (s.radius) {
        const q = s.radius * (s.rim ? rand.range(0.96, 1.04) : Math.sqrt(rand.next()));
        x += cos * q;
        z += sin * q;
      }
      if (s.box) {
        x += rand.range(-1, 1) * s.box.x;
        y += rand.range(-1, 1) * s.box.y;
        z += rand.range(-1, 1) * s.box.z;
      }
      if (s.out) {
        const q = pair(s.out);
        v.x += cos * q;
        v.z += sin * q;
      }
      if (s.spinOut) {
        v.x -= sin * s.spinOut;
        v.z += cos * s.spinOut;
      }
      v.y += pair(s.up);
      const size = pair(s.size);
      const sprite = typeof s.sprite === "string" ? s.sprite : rand.pick(s.sprite);
      d[o] = x; d[o + 1] = y; d[o + 2] = z; d[o + 3] = birth;
      d[o + 4] = v.x; d[o + 5] = v.y; d[o + 6] = v.z; d[o + 7] = life;
      const tint = add ? rand.range(0.75, 1.2) : rand.range(0.8, 1.15);
      d[o + 8] = s.a.r * tint; d[o + 9] = s.a.g * tint; d[o + 10] = s.a.b * tint; d[o + 11] = s.alpha ?? 1;
      d[o + 12] = b.r * tint; d[o + 13] = b.g * tint; d[o + 14] = b.b * tint; d[o + 15] = add;
      d[o + 16] = size; d[o + 17] = size * (s.grow ?? 1); d[o + 18] = s.stretch ?? 0.05; d[o + 19] = SPRITE[sprite] + mode;
      d[o + 20] = s.drag ?? 0; d[o + 21] = s.gravity ?? 0; d[o + 22] = s.turb ?? 0; d[o + 23] = rand.next();
      const { to } = s;
      d[o + 24] = to?.x ?? 0; d[o + 25] = to?.y ?? 0; d[o + 26] = to?.z ?? 0; d[o + 27] = to ? (s.pull ?? 2) : 0;
      d[o + 28] = s.spin ?? 0; d[o + 29] = s.swirl ?? 0; d[o + 30] = s.floor ?? 0; d[o + 31] = s.fadeIn ?? 0.04;
    }
  }
  update(dt: number) {
    this.matter.update(dt);
    this.light.update(dt);
  }
  dispose() {
    this.matter.dispose();
    this.light.dispose();
  }
}
