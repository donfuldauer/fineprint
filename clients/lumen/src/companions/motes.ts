// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  BufferGeometry, Color, CustomBlending, DynamicDrawUsage, Float32BufferAttribute, OneFactor, OneMinusSrcAlphaFactor,
  Points, ShaderMaterial, Sphere, Vector2, Vector3, type PerspectiveCamera,
} from "three";

/** Every speck a companion can shed, including the little signs that pop out over its head. */
export const MOTE = { glow: 0, star: 1, puff: 2, petal: 3, heart: 4, bang: 5, query: 6, note: 7, drop: 8, gearwheel: 9, spiral: 10 } as const;
export type Mote = keyof typeof MOTE;

export interface Emission {
  kind: Mote;
  at: Vector3;
  velocity?: Vector3;
  color: Color;
  size: number;
  life: number;
  /** Upward pull per second squared, negative falls. */
  lift?: number;
  drag?: number;
  spin?: number;
  /** 1 pops in with an overshoot and holds still: a sign. */
  sign?: boolean;
  sway?: number;
}

interface Speck extends Emission { age: number; velocity: Vector3; seed: number }

/** A fixed pool drawn as one Points object, in the space of the companion's group. */
export class Motes {
  readonly points: Points<BufferGeometry, ShaderMaterial>;
  private pool: Speck[];
  private next = 0;
  private scale = { value: 500 };

  constructor(readonly capacity: number, private rand: () => number) {
    const g = new BufferGeometry();
    for (const [name, size] of [["position", 3], ["aColor", 4], ["aLook", 3]] as const) {
      const a = new Float32BufferAttribute(new Float32Array(capacity * size), size);
      a.setUsage(DynamicDrawUsage);
      g.setAttribute(name, a);
    }
    g.boundingSphere = new Sphere(new Vector3(0, 1, 0), 4);
    this.pool = Array.from({ length: capacity }, () => ({
      kind: "glow", at: new Vector3(), velocity: new Vector3(), color: new Color(), size: 0, life: 0, age: 1, seed: 0,
    }));
    this.points = new Points(g, new ShaderMaterial({
      transparent: true, depthWrite: false,
      blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor,
      uniforms: { uScale: this.scale },
      vertexShader: /* glsl */ `
        attribute vec4 aColor; attribute vec3 aLook; uniform float uScale;
        varying vec4 vColor; varying vec2 vLook;
        void main() {
          vec4 mv = modelViewMatrix * vec4(position, 1.0);
          float s = length(modelViewMatrix[1].xyz);
          vColor = aColor; vLook = aLook.yz;
          /* Signs come forward so that ears and horns never hide them. */
          if (aLook.y > 3.5) mv.xyz *= 0.93;
          gl_Position = projectionMatrix * mv;
          gl_PointSize = aColor.a <= 0.0 ? 0.0 : clamp(aLook.x * s * uScale / -mv.z, 1.0, 400.0);
          if (aColor.a <= 0.0) gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
        }`,
      fragmentShader: /* glsl */ `
        varying vec4 vColor; varying vec2 vLook;
        float seg(vec2 p, vec2 a, vec2 b) { vec2 v = b - a; return length(p - a - v * clamp(dot(p - a, v) / dot(v, v), 0.0, 1.0)); }
        void main() {
          vec2 p = gl_PointCoord * 2.0 - 1.0;
          p.y = -p.y;
          float k = floor(vLook.x + 0.5), c = cos(vLook.y), s = sin(vLook.y);
          p = mat2(c, -s, s, c) * p;
          float d = 1.0, a = 0.0;
          vec3 color = vColor.rgb;
          if (k < 0.5) {
            float r = length(p);
            a = pow(max(1.0 - r, 0.0), 2.2) * 0.75 + smoothstep(0.32, 0.12, r);
            gl_FragColor = vec4(color * a * vColor.a, a * vColor.a * 0.15);
          } else if (k < 1.5) {
            float r = length(p);
            a = pow(max(1.0 - r, 0.0), 2.0) * (0.035 / (abs(p.x * p.y) * 6.0 + 0.03)) + smoothstep(0.2, 0.05, r);
            a = min(a, 1.4) * smoothstep(1.0, 0.5, r);
            gl_FragColor = vec4(color * a * vColor.a, a * vColor.a * 0.1);
          } else {
            if (k < 2.5) {
              float r = length(p + 0.1 * sin(p.yx * 5.0 + vLook.y * 3.0));
              a = smoothstep(0.95, 0.15, r) * 0.6;
              color *= 0.75 + 0.35 * p.y;
            } else {
              if (k < 3.5) { d = length(p * vec2(1.75 + 0.5 * p.y, 1.05)) - 0.85; color *= 0.72 + 0.4 * smoothstep(-0.8, 0.8, p.y + p.x) ; }
              else if (k < 4.5) { vec2 q = vec2(abs(p.x), p.y + 0.12) * 1.18; q.y -= 0.62 * sqrt(q.x) * 0.9; d = (length(q * vec2(1.0, 1.05)) - 0.72) * 0.7; }
              else if (k < 5.5) d = min(seg(p, vec2(0.0, 0.62), vec2(0.0, -0.08)) - mix(0.1, 0.2, smoothstep(-0.1, 0.6, p.y)), length(p - vec2(0.0, -0.62)) - 0.17);
              else if (k < 6.5) {
                vec2 q = p - vec2(0.0, 0.3);
                float arc = abs(length(q) - 0.36) - 0.13;
                if (q.x < 0.0 && q.y < 0.05) arc = length(q - vec2(-0.36, 0.05)) - 0.13;
                d = min(min(arc, seg(p, vec2(0.02, -0.06), vec2(0.0, -0.24)) - 0.13), length(p - vec2(0.0, -0.66)) - 0.16);
              }
              else if (k < 7.5) d = min(min(length((p - vec2(-0.22, -0.52)) * vec2(0.85, 1.1)) - 0.24, seg(p, vec2(-0.02, -0.5), vec2(-0.02, 0.6)) - 0.07), seg(p, vec2(-0.02, 0.6), vec2(0.42, 0.28)) - 0.11);
              else if (k < 8.5) { d = length(p - vec2(0.0, -0.25)) - 0.48; d = min(d, max(abs(p.x) - 0.42 * (0.9 - p.y) * 0.62, max(-p.y - 0.25, p.y - 0.85))); }
              else if (k < 9.5) { float r = length(p), w = atan(p.y, p.x); d = max(r - 0.66 - 0.14 * smoothstep(-0.2, 0.2, cos(w * 8.0)), 0.3 - r); }
              else { float r = length(p), w = atan(p.y, p.x); d = max(abs(fract(r * 2.2 - w / 6.2831853) - 0.5) / 2.2 - 0.12, r - 0.86); }
              float e = fwidth(d) + 0.01;
              a = smoothstep(e, -e, d);
              if (k > 3.5) {
                /* Signs wear a dark outline to read on any table. */
                float o = smoothstep(e, -e, d - 0.11);
                color = mix(vec3(0.02, 0.012, 0.02), color * (0.85 + 0.35 * p.y), a);
                a = o;
              }
            }
            gl_FragColor = vec4(color, 1.0) * a * vColor.a;
          }
          #include <tonemapping_fragment>
          #include <colorspace_fragment>
        }`,
    }));
    this.points.renderOrder = 6;
    const size = new Vector2();
    this.points.onBeforeRender = (renderer, _s, camera) => {
      const target = renderer.getRenderTarget();
      const h = target ? target.height : renderer.getDrawingBufferSize(size).y;
      this.scale.value = h * 0.5 * ((camera as PerspectiveCamera).projectionMatrix.elements[5] ?? 1);
    };
  }

  emit(e: Emission) {
    const s = this.pool[this.next];
    this.next = (this.next + 1) % this.capacity;
    Object.assign(s, { lift: 0, drag: 0, spin: 0, sign: false, sway: 0 }, e, {
      at: s.at.copy(e.at), color: s.color.copy(e.color),
      velocity: e.velocity ? s.velocity.copy(e.velocity) : s.velocity.set(0, 0, 0), age: 0, seed: this.rand(),
    });
  }

  update(dt: number, t: number) {
    const { position, aColor, aLook } = this.points.geometry.attributes;
    let live = false;
    this.pool.forEach((s, i) => {
      s.age += dt;
      if (s.age >= s.life) {
        aColor.setW(i, 0);
        return;
      }
      live = true;
      const k = s.age / s.life;
      s.velocity.multiplyScalar(Math.exp(-(s.drag ?? 0) * dt));
      s.velocity.y += (s.lift ?? 0) * dt;
      s.at.addScaledVector(s.velocity, dt);
      if (s.at.y < 0.03) { s.at.y = 0.03; s.velocity.y *= -0.3; }
      const w = (s.sway ?? 0) * Math.sin(t * 3 + s.seed * 40);
      position.setXYZ(i, s.at.x + w, s.at.y, s.at.z + w * 0.6);
      let a: number, size = s.size;
      if (s.sign) {
        const q = Math.min(1, s.age / 0.28) - 1;
        size *= Math.max(0, 1 + 3.2 * q * q * q + 2.2 * q * q);
        a = Math.min(1, (1 - k) * 5);
      } else {
        a = Math.min(1, k * 8) * Math.min(1, (1 - k) * 2.2);
        size *= s.kind === "puff" ? 0.5 + k * 1.4 : s.kind === "petal" ? 1 : 1 - k * 0.55;
      }
      aColor.setXYZW(i, s.color.r, s.color.g, s.color.b, a);
      aLook.setXYZ(i, size, MOTE[s.kind], s.sign ? Math.sin(s.age * 7) * 0.12 : s.seed * 6.28 * (s.spin ? 1 : 0) + s.age * (s.spin ?? 0));
    });
    this.points.visible = live;
    if (live) for (const a of [position, aColor, aLook]) a.needsUpdate = true;
  }

  dispose() {
    this.points.geometry.dispose();
    this.points.material.dispose();
  }
}
