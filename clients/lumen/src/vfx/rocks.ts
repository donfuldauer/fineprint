// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  BufferAttribute, Color, DynamicDrawUsage, Euler, GLSL3, IcosahedronGeometry, InstancedBufferAttribute, InstancedMesh,
  Matrix4, Quaternion, RawShaderMaterial, Vector3, type BufferGeometry, type IUniform,
} from "three";
import { clamp01, GLSL, inCubic, outBack, type Rand } from "./util";

const VERTEX = /* glsl */ `${GLSL}
in vec3 position, normal, bary; in mat4 instanceMatrix; in vec4 tint;
out vec3 vL, vW, vN, vB; out vec4 vT;
void main() {
  mat4 m = modelMatrix * instanceMatrix; vec4 w = m * vec4(position, 1.0);
  vL = position; vW = w.xyz; vN = normalize(mat3(m) * normal); vB = bary; vT = tint;
  gl_Position = projectionMatrix * viewMatrix * w;
}`;
const FRAGMENT = /* glsl */ `${GLSL}
uniform vec3 uKeyDir, uKey, uSky, uGround, uGlowPos, uGlow;
in vec3 vL, vW, vN, vB; in vec4 vT; out vec4 o;
void main() {
  vec4 t = nz(vL.xy * 0.35 + vL.z * 0.27), g = nz(vL.zx * 0.8 + vL.y * 0.6);
  vec3 n = normalize(vN + (g.rgb - 0.5) * 0.45);
  float edge = smoothstep(0.16, 0.0, min(vB.x, min(vB.y, vB.z)));
  vec3 base = vT.rgb * (0.45 + t.r * 0.75) * (0.8 + g.a * 0.4) + vT.rgb * edge * 0.12;
  vec3 look = normalize(cameraPosition - vW);
  vec3 light = uKey * max(dot(n, uKeyDir), 0.0) + mix(uGround, uSky, n.y * 0.5 + 0.5);
  vec3 q = uGlowPos - vW; float d = dot(q, q);
  light += uGlow * sat(dot(n, q) / sqrt(d + 0.01) + 0.25) / (1.0 + d * 0.5);
  vec3 c = base * light + uSky * pow(1.0 - max(dot(n, look), 0.0), 3.0) * 0.25;
  // Heat from below: undersides and seams glow while the stone is fresh.
  c += uGlow * 0.06 * vT.a * (smoothstep(0.55, 0.9, t.b) + sat(-n.y));
  o = vec4(c, 1.0);
}`;

interface Rock {
  pos: Vector3; vel: Vector3; turn: Quaternion; axis: Vector3; spin: number; size: Vector3;
  age: number; life: number; tint: Color; glow: number;
  /** Raised slab: rises over `rise` seconds, stays, sinks. */
  slab?: { rise: number; depth: number; delay: number };
}

/** Faceted stones that fly, bounce and sink. One instanced draw call. */
export class Rocks {
  readonly mesh: InstancedMesh<BufferGeometry, RawShaderMaterial>;
  private items: Rock[] = [];
  private tint: InstancedBufferAttribute;
  private m = new Matrix4();
  private p = new Vector3();
  private s = new Vector3();
  private q = new Quaternion();

  constructor(uniforms: Record<string, IUniform>, private rand: Rand, private max = 72) {
    const g = new IcosahedronGeometry(1, 1), pos = g.getAttribute("position");
    const v = new Vector3(), bary = new Float32Array(pos.count * 3);
    for (let i = 0; i < pos.count; i++) {
      v.fromBufferAttribute(pos, i);
      const f = Math.sin(v.x * 5.1 + v.y * 3.3) * Math.cos(v.z * 4.7 - v.y * 2.1);
      // Planes cut through the ball give broken, chunky faces.
      v.multiplyScalar(1 + f * 0.2);
      v.y = Math.max(-0.62, Math.min(0.74, v.y));
      v.x = Math.max(-0.8, v.x);
      pos.setXYZ(i, v.x, v.y, v.z);
      bary[i * 3 + (i % 3)] = 1;
    }
    g.setAttribute("bary", new BufferAttribute(bary, 3));
    g.computeVertexNormals();
    this.tint = new InstancedBufferAttribute(new Float32Array(max * 4), 4);
    this.tint.setUsage(DynamicDrawUsage);
    g.setAttribute("tint", this.tint);
    this.mesh = new InstancedMesh(g as BufferGeometry, new RawShaderMaterial({ glslVersion: GLSL3, vertexShader: VERTEX, fragmentShader: FRAGMENT, uniforms }), max);
    this.mesh.instanceMatrix.setUsage(DynamicDrawUsage);
    this.mesh.castShadow = true;
    this.mesh.frustumCulled = false;
    this.mesh.count = 0;
    this.mesh.visible = false;
  }
  private add(r: Omit<Rock, "age" | "turn" | "axis"> & { turn?: Quaternion }) {
    if (this.items.length >= this.max) this.items.shift();
    const { rand } = this;
    this.items.push({
      ...r, age: 0, axis: rand.unit(new Vector3()),
      turn: r.turn ?? new Quaternion().setFromEuler(new Euler(rand.range(0, 6), rand.range(0, 6), rand.range(0, 6))),
    });
  }
  throw(at: Vector3, n: number, o: { size: [number, number]; speed: [number, number]; up: [number, number]; radius?: number; tint: Color; glow?: number; life?: number }) {
    const { rand } = this;
    for (let i = 0; i < n; i++) {
      const a = ((i + rand.next()) / n) * Math.PI * 2, r = (o.radius ?? 0.4) * rand.range(0.5, 1), v = rand.range(...o.speed), s = rand.range(...o.size);
      this.add({
        pos: new Vector3(at.x + Math.cos(a) * r, 0.05, at.z + Math.sin(a) * r),
        vel: new Vector3(Math.cos(a) * v, rand.range(...o.up), Math.sin(a) * v), spin: rand.range(3, 10),
        size: new Vector3(s * rand.range(0.8, 1.2), s * rand.range(0.7, 1), s * rand.range(0.8, 1.2)),
        life: (o.life ?? 1.5) * rand.range(0.8, 1.2), tint: o.tint.clone().multiplyScalar(rand.range(0.75, 1.2)), glow: o.glow ?? 0,
      });
    }
  }
  /** Broken table plates that heave up around a point, leaning outward. */
  slabs(at: Vector3, n: number, radius: number, o: { size: number; tint: Color; glow?: number; delay?: number; life: number }) {
    const { rand } = this;
    for (let i = 0; i < n; i++) {
      const a = ((i + rand.range(0.1, 0.9)) / n) * Math.PI * 2, r = radius * rand.range(0.85, 1.25), s = o.size * rand.range(0.65, 1.25);
      const turn = new Quaternion().setFromAxisAngle(new Vector3(Math.sin(a), 0, -Math.cos(a)), -rand.range(0.35, 0.85));
      turn.multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), rand.range(0, 6)));
      this.add({
        pos: new Vector3(at.x + Math.cos(a) * r, s * 0.3, at.z + Math.sin(a) * r), vel: new Vector3(), spin: 0, turn,
        size: new Vector3(s, s * 1.05, s * 0.6), life: o.life * rand.range(0.9, 1.1), tint: o.tint.clone().multiplyScalar(rand.range(0.8, 1.15)), glow: o.glow ?? 0,
        slab: { rise: rand.range(0.14, 0.26), depth: s * 1.7, delay: (o.delay ?? 0) + rand.range(0, 0.16) },
      });
    }
  }
  update(dt: number) {
    const { mesh, m, p, s, q } = this;
    this.items = this.items.filter((r) => (r.age += dt) < r.life);
    let n = 0;
    for (const r of this.items) {
      const k = r.age / r.life, tail = clamp01((k - 0.72) / 0.28);
      s.copy(r.size);
      if (r.slab) {
        const up = outBack(clamp01((r.age - r.slab.delay) / r.slab.rise), 1.2);
        p.copy(r.pos);
        p.y -= r.slab.depth * (1 - up + inCubic(tail));
      } else {
        r.vel.y -= 15 * dt;
        r.pos.addScaledVector(r.vel, dt);
        const floor = r.size.y * 0.45;
        if (r.pos.y < floor && r.vel.y < 0) {
          r.pos.y = floor;
          r.vel.y *= r.vel.y < -1.2 ? -0.32 : 0;
          r.vel.x *= 0.55;
          r.vel.z *= 0.55;
          r.spin *= 0.4;
        }
        r.turn.premultiply(q.setFromAxisAngle(r.axis, r.spin * dt));
        p.copy(r.pos);
        s.multiplyScalar(1 - inCubic(tail));
      }
      mesh.setMatrixAt(n, m.compose(p, r.turn, s));
      this.tint.setXYZW(n++, r.tint.r, r.tint.g, r.tint.b, r.glow * (1 - k));
    }
    mesh.count = n;
    mesh.visible = n > 0;
    if (n) mesh.instanceMatrix.needsUpdate = this.tint.needsUpdate = true;
  }
  clear() {
    this.items = [];
  }
  dispose() {
    this.mesh.removeFromParent();
    this.mesh.geometry.dispose();
    this.mesh.material.dispose();
    this.mesh.dispose();
  }
}
