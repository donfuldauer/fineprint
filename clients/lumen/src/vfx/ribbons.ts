// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  BufferAttribute, BufferGeometry, CustomBlending, DynamicDrawUsage, GLSL3, InterleavedBuffer, InterleavedBufferAttribute,
  Mesh, OneFactor, OneMinusSrcAlphaFactor, RawShaderMaterial, Vector3, type Color, type IUniform,
} from "three";
import { clamp01, GLSL, lerp, Rand } from "./util";

/** energy: hot core and glow. fire: eroding tail. shade: covering smoke with a rim. water: glassy. vine: lit, solid. glyph: falling signs. */
export type RibbonStyle = "energy" | "fire" | "shade" | "water" | "vine" | "glyph";
const STYLES: Record<RibbonStyle, number> = { energy: 0, fire: 1, shade: 2, water: 3, vine: 4, glyph: 5 };

export interface Line {
  color: Color;
  /** Second color: tail, rim or fissures. */
  tint?: Color;
  width: number;
  /** Width at the end of the line; default the same. */
  end?: number;
  alpha?: number;
  /** Alpha at the start of the line. */
  startAlpha?: number;
  style?: RibbonStyle;
  seed?: number;
}

const STRIDE = 20;
const VERTEX = /* glsl */ `${GLSL}
in vec4 a0, a1, a2, a3, a4;
out vec4 vUv; out vec4 vColor; out vec4 vTint; out vec3 vN, vS;
void main() {
  vec3 look = normalize(cameraPosition - a0.xyz);
  vec3 side = cross(a1.xyz, look);
  side /= max(length(side), 0.05);
  vec3 p = a0.xyz + side * a0.w * a1.w;
  vN = look; vS = side;
  vUv = vec4(sign(a0.w), a2.x, a2.y, a2.z);
  vColor = a3; vTint = vec4(a4.xyz, a1.w);
  gl_Position = projectionMatrix * viewMatrix * vec4(p, 1.0);
}`;
const FRAGMENT = /* glsl */ `${GLSL}
uniform vec3 uKeyDir, uKey, uSky, uGround; uniform sampler2D uGlyphs;
in vec4 vUv; in vec4 vColor; in vec4 vTint; in vec3 vN, vS;
out vec4 o;
void main() {
  float s = vUv.x, d = abs(s), u = vUv.y, len = vUv.z, style = floor(vUv.w), seed = fract(vUv.w) * 7.0;
  vec3 c = vColor.rgb; float a = vColor.a;
  vec4 n = nz(vec2(len * 0.22 - uTime * 0.9 + seed, s * 0.16 + seed));
  if (style < 0.5) {
    float core = smoothstep(0.24, 0.04, d), glow = pow(1.0 - d, 2.6);
    float hot = max(c.r, max(c.g, c.b));
    o = vec4((mix(c, vec3(hot), 0.65) * core * 1.3 + c * glow * 0.6) * a, 0.0);
  } else if (style < 1.5) {
    float body = (1.0 - d * d) * 1.25 - (1.0 - u) * 1.05 + (n.r - 0.5) * 1.3;
    float f = smoothstep(0.05, 0.55, body - smoothstep(0.95, 1.0, u) * 1.2);
    vec3 fire = mix(vTint.rgb, c, smoothstep(0.1, 0.8, body));
    fire = mix(fire, vec3(max(c.r, max(c.g, c.b))) * vec3(1.0, 0.85, 0.5), smoothstep(0.75, 1.5, body));
    o = vec4(fire * f * a, f * a * 0.15);
  } else if (style < 2.5) {
    float body = 1.0 - d + (n.r - 0.5) * 1.1 - pow(1.0 - u, 2.0) * 0.8;
    float f = smoothstep(0.1, 0.5, body), rim = f * (1.0 - smoothstep(0.3, 0.75, body));
    o = vec4((c * 0.6 + vTint.rgb * rim * 1.6 + vTint.rgb * 0.25 * n.b) * f * a, f * a * 0.9);
  } else if (style < 3.5) {
    float edge = smoothstep(1.0, 0.86, d);
    float line = smoothstep(0.45, 0.95, d) * edge + smoothstep(0.62, 0.95, n.b) * 0.9 * edge + smoothstep(0.12, 0.0, abs(s + 0.35)) * 0.8;
    o = vec4((c * 0.3 * edge + c * line + vec3(1.6) * pow(line, 3.0) * 0.3) * a, edge * a * 0.35);
  } else if (style > 4.5) {
    float w = max(vTint.w, 0.01), cell = floor(len / (w * 2.2)), beat = floor(uTime * (5.0 + 9.0 * hash1(cell + seed)));
    vec2 q = vec2(s * 0.5 + 0.5, 1.0 - fract(len / (w * 2.2)));
    float id = floor(hash2(vec2(cell + seed * 9.0, beat)) * 64.0);
    vec2 t = textureLod(uGlyphs, (vec2(mod(id, 8.0), floor(id / 8.0)) + clamp(q, 0.03, 0.97)) / 8.0, 0.0).rg;
    float lead = smoothstep(0.86, 1.0, u), tail = pow(u, 1.6);
    vec3 rgb = mix(vTint.rgb, c, tail) * (t.r * 1.1 + t.g * 0.7) * (0.25 + tail);
    rgb += vec3(1.4, 1.9, 2.2) * t.r * lead + c * pow(1.0 - d, 2.0) * 0.12 * tail;
    o = vec4(rgb * a, t.r * 0.3 * a);
  } else {
    float cover = smoothstep(1.0, 0.9, d);
    vec4 bark = nz(vec2(s * 0.14 + seed, len * 0.35));
    vec3 nrm = normalize(vN * sqrt(max(0.02, 1.0 - d * d)) + vS * s + (bark.rgb - 0.5) * 0.7);
    vec3 light = uKey * max(dot(nrm, uKeyDir), 0.0) + mix(uGround, uSky, nrm.y * 0.5 + 0.5);
    vec3 rgb = c * (0.45 + bark.r * 0.9) * light;
    rgb += vTint.rgb * smoothstep(0.72, 0.95, bark.b) * (0.6 + 0.4 * sin(uTime * 5.0 + len * 3.0));
    o = vec4(rgb * cover * a, cover * a);
  }
  if (o.a + max(o.r, max(o.g, o.b)) < 0.003) discard;
}`;

const tangent = new Vector3();
/**
 * Camera-facing polylines, rebuilt every frame from whatever the running effects draw.
 * Immediate mode: call `line` during an update and it exists for that frame. One draw call.
 */
export class Ribbons {
  readonly mesh: Mesh<BufferGeometry, RawShaderMaterial>;
  private data: Float32Array;
  private index: Uint16Array;
  private buffer: InterleavedBuffer;
  private verts = 0;
  private count = 0;
  private arc: Vector3[] = [];

  constructor(uniforms: Record<string, IUniform>, private points = 5000) {
    this.data = new Float32Array(points * 2 * STRIDE);
    this.index = new Uint16Array(points * 6);
    const g = new BufferGeometry();
    this.buffer = new InterleavedBuffer(this.data, STRIDE);
    this.buffer.setUsage(DynamicDrawUsage);
    for (let i = 0; i < 5; i++) g.setAttribute("a" + i, new InterleavedBufferAttribute(this.buffer, 4, i * 4));
    const index = new BufferAttribute(this.index, 1);
    index.setUsage(DynamicDrawUsage);
    g.setIndex(index);
    g.setDrawRange(0, 0);
    this.mesh = new Mesh(g, new RawShaderMaterial({
      glslVersion: GLSL3, vertexShader: VERTEX, fragmentShader: FRAGMENT, uniforms,
      transparent: true, depthWrite: false, blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor, side: 2,
    }));
    this.mesh.frustumCulled = false;
    this.mesh.renderOrder = 36;
  }
  begin() {
    this.verts = this.count = 0;
  }
  line(pts: readonly Vector3[], s: Line, n = pts.length) {
    if (n < 2 || this.verts / 2 + n > this.points) return;
    const { data: d, index } = this, tint = s.tint ?? s.color, first = this.verts;
    const style = STYLES[s.style ?? "energy"] + 0.02 + clamp01((s.seed ?? 0) % 1) * 0.95;
    let len = 0;
    for (let i = 0; i < n; i++) {
      const p = pts[i], u = i / (n - 1);
      if (i) len += p.distanceTo(pts[i - 1]);
      tangent.subVectors(pts[Math.min(n - 1, i + 1)], pts[Math.max(0, i - 1)]).normalize();
      // The leading tip is rounded off.
      const cap = n > 4 && u > 0.86 && s.style !== "glyph" ? Math.sqrt(1 - ((u - 0.86) / 0.14) ** 2) : 1;
      const w = lerp(s.width, s.end ?? s.width, u) * cap, a = (s.alpha ?? 1) * lerp(s.startAlpha ?? s.alpha ?? 1, 1, clamp01(u * 2));
      for (let k = -1; k <= 1; k += 2) {
        const o = this.verts++ * STRIDE;
        d[o] = p.x; d[o + 1] = p.y; d[o + 2] = p.z; d[o + 3] = k;
        d[o + 4] = tangent.x; d[o + 5] = tangent.y; d[o + 6] = tangent.z; d[o + 7] = Math.max(w, 0.0001);
        d[o + 8] = u; d[o + 9] = len; d[o + 10] = style;
        d[o + 12] = s.color.r; d[o + 13] = s.color.g; d[o + 14] = s.color.b; d[o + 15] = a;
        d[o + 16] = tint.r; d[o + 17] = tint.g; d[o + 18] = tint.b;
      }
      if (i) {
        const v = first + i * 2;
        index[this.count++] = v - 2; index[this.count++] = v - 1; index[this.count++] = v;
        index[this.count++] = v; index[this.count++] = v - 1; index[this.count++] = v + 1;
      }
    }
  }
  /**
   * A branching discharge. The shape depends only on `seed`, so holding a seed holds the bolt.
   */
  lightning(from: Vector3, to: Vector3, s: Line & { seed: number; jag?: number; branches?: number }) {
    const r = new Rand(Math.floor(s.seed * 7919) + 17), long = from.distanceTo(to);
    const n = Math.min(40, Math.max(6, Math.round(long * 4)));
    while (this.arc.length < 41) this.arc.push(new Vector3());
    const pts = this.arc, jag = (s.jag ?? 0.16) * Math.sqrt(long) * 0.72;
    let ox = 0, oy = 0, oz = 0;
    for (let i = 0; i <= n; i++) {
      const k = i / n, hold = Math.sin(Math.PI * k) ** 0.6;
      ox = ox * 0.6 + r.range(-1, 1) * jag;
      oy = oy * 0.6 + r.range(-1, 1) * jag * 0.6;
      oz = oz * 0.6 + r.range(-1, 1) * jag;
      pts[i].lerpVectors(from, to, k);
      pts[i].x += ox * hold;
      pts[i].y += oy * hold;
      pts[i].z += oz * hold;
    }
    this.line(pts, s, n + 1);
    const forks = s.branches ?? 2, starts: Vector3[] = [];
    for (let b = 0; b < forks; b++) starts.push(pts[Math.floor(r.range(0.15, 0.8) * n)].clone());
    for (const at of starts) {
      const end = at.clone().lerp(to, r.range(0.25, 0.5));
      end.x += r.range(-1, 1) * long * 0.22;
      end.z += r.range(-1, 1) * long * 0.22;
      this.lightning(at, end, { ...s, width: s.width * 0.5, end: 0.005, alpha: (s.alpha ?? 1) * 0.6, seed: r.next() * 9, branches: 0 });
    }
  }
  finish() {
    const g = this.mesh.geometry;
    this.mesh.visible = this.count > 0;
    g.setDrawRange(0, this.count);
    if (!this.count) return;
    this.buffer.clearUpdateRanges();
    this.buffer.addUpdateRange(0, this.verts * STRIDE);
    this.buffer.needsUpdate = true;
    g.index!.clearUpdateRanges();
    g.index!.addUpdateRange(0, this.count);
    g.index!.needsUpdate = true;
  }
  dispose() {
    this.mesh.removeFromParent();
    this.mesh.geometry.dispose();
    this.mesh.material.dispose();
  }
}

/** The recent path of a moving point. */
export class Trail {
  readonly points: Vector3[] = [];
  private age: number[] = [];
  constructor(private seconds: number, private max = 40) {}
  push(p: Vector3, dt: number) {
    for (let i = 0; i < this.age.length; i++) this.age[i] += dt;
    while (this.age.length && (this.age[0] > this.seconds || this.points.length >= this.max)) {
      this.age.shift();
      this.points.shift();
    }
    this.points.push(p.clone());
    this.age.push(0);
  }
}
