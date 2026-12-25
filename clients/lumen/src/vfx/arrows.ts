// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  BufferAttribute, BufferGeometry, Color, CustomBlending, DynamicDrawUsage, GLSL3, Mesh, OneFactor, OneMinusSrcAlphaFactor,
  PlaneGeometry, RawShaderMaterial, Vector3, type IUniform, type Object3D,
} from "three";
import type { ArrowHandle, ArrowStyle } from "../contracts";
import { clamp01, GLSL, hdr, outBack, outCubic } from "./util";

interface Look { a: Color; b: Color; id: number; width: number; lift: number; reticle: number }
const LOOK: Record<ArrowStyle, Look> = {
  target: { a: hdr(0xffd98a, 1.5), b: hdr(0xff9a2e, 1.2), id: 0, width: 0.36, lift: 0.24, reticle: 0.95 },
  attack: { a: hdr(0xff8a5a, 1.7), b: hdr(0xe8200f, 1.5), id: 1, width: 0.44, lift: 0.16, reticle: 1 },
  block: { a: hdr(0xb9e6ff, 1.4), b: hdr(0x2f7fe6, 1.3), id: 2, width: 0.38, lift: 0.14, reticle: 0.95 },
  stack: { a: hdr(0xe3c8ff, 1.4), b: hdr(0x8a4df0, 1.4), id: 3, width: 0.25, lift: 0.12, reticle: 0.7 },
};
const N = 44;
const VERTEX = /* glsl */ `${GLSL}
uniform float uWidth, uLength;
in vec3 position, tangent; in vec2 uv; out vec3 vP;
void main() {
  vec3 look = normalize(cameraPosition - position), side = cross(tangent, look);
  side /= max(length(side), 0.2);
  vP = vec3(uv.x, uv.y * uLength, uLength);
  gl_Position = projectionMatrix * viewMatrix * vec4(position + side * uv.x * uWidth, 1.0);
}`;
/** vP: across -1..1, distance from the start, full length, all but the first in world units. */
const FRAGMENT = /* glsl */ `${GLSL}
uniform vec3 uA, uB; uniform float uWidth, uLength, uStyle, uFade, uGrow;
in vec3 vP; out vec4 o;
void main() {
  float x = abs(vP.x) * uWidth, y = vP.y, tip = uLength * uGrow - y, W = uWidth;
  float headL = W * 1.9, head = 9.0;
  // Barbed head: triangle minus a notch at its back.
  head = max(x - tip * 0.5, (tip - headL) + x * -0.55 - 0.0);
  float shaftW = W * (uStyle > 2.5 ? 0.24 : 0.36) * (0.45 + 0.55 * smoothstep(0.0, uLength * 0.7, y));
  float shaft = max(x - shaftW, headL * 0.86 - tip);
  float d = min(head, shaft);
  if (tip < 0.0) d = 1.0;
  float aa = 0.012, fill = smoothstep(aa, -aa, d), line = smoothstep(0.032, 0.014, abs(d + 0.012));
  float run = y - uTime * (uStyle > 0.5 && uStyle < 1.5 ? 3.6 : 2.2), cell = uStyle > 2.5 ? 0.3 : 0.46;
  float f = fract((run + x * 0.95) / cell), chev = smoothstep(0.0, 0.1, f) * smoothstep(0.62, 0.5, f);
  if (uStyle > 2.5) { vec2 q = vec2(x, (fract(run / cell) - 0.5) * cell); chev = smoothstep(0.075, 0.05, length(q)); }
  if (uStyle > 1.5 && uStyle < 2.5) { f = fract(run / cell); chev = smoothstep(0.0, 0.08, f) * smoothstep(0.7, 0.62, f) * smoothstep(shaftW * 0.72, shaftW * 0.6, x); }
  if (uStyle > 0.5 && uStyle < 1.5) chev *= 0.6 + 0.8 * nz(vec2(run * 0.4, vP.x * 0.2)).r;
  float inHead = step(tip, headL), start = smoothstep(0.0, uLength * 0.22 + 0.1, y);
  float gloss = 0.35 + 0.65 * (y / uLength);
  vec3 c = uB * fill * 0.3 * gloss + mix(uB, uA, 0.55) * fill * chev * (1.0 - inHead) * gloss + uA * line * (0.55 + 0.45 * gloss);
  c += inHead * fill * mix(uB, uA, smoothstep(headL, 0.0, tip)) * 0.85;
  float glow = exp(-max(d, 0.0) * 15.0) * (1.0 - fill) * smoothstep(W, W * 0.75, x);
  c += uB * glow * 0.4;
  float cover = max(fill * 0.62, glow * 0.38);
  o = vec4(c, cover) * uFade * start;
}`;
const MARK = /* glsl */ `${GLSL}
in vec3 position; in vec2 uv; out vec2 vP;
void main() { vP = uv * 2.0 - 1.0; gl_Position = projectionMatrix * viewMatrix * modelMatrix * vec4(position, 1.0); }`;
const MARK_PAINT = /* glsl */ `${GLSL}
uniform vec3 uA, uB; uniform float uStyle, uFade, uGrow;
in vec2 vP; out vec4 o;
float ring(float r, float R, float w) { return smoothstep(w + 0.014, w, abs(r - R)); }
void main() {
  vec2 p = vP * (1.0 + 0.045 * sin(uTime * 5.0)); float r = length(p), f = 0.0, t = uTime;
  if (uStyle < 0.5) {
    float a = atan(p.y, p.x) + t * 0.9, q = abs(fract(a / TAU * 3.0) - 0.5);
    f += ring(r, 0.74, 0.022) * smoothstep(0.09, 0.12, q);
    float a2 = atan(p.y, p.x) - t * 0.6, w = (fract(a2 / TAU * 4.0) - 0.5) * TAU / 4.0;
    vec2 h = vec2(r * cos(w), r * sin(w));
    f += smoothstep(0.012, -0.012, max(abs(h.y) - (h.x - 0.5) * 0.42, h.x - 0.66)) + ring(r, 0.36, 0.008) * 0.6;
  } else if (uStyle < 1.5) {
    float w = (fract((atan(p.y, p.x) + t * 0.35) / TAU * 4.0) - 0.5) * TAU / 4.0; vec2 h = vec2(r * cos(w), abs(r * sin(w)));
    f += smoothstep(0.012, -0.012, max(h.y - (0.88 - h.x) * 0.32, 0.5 - h.x + h.y * 0.9));
    f += ring(r, 0.8, 0.02) * smoothstep(0.16, 0.2, h.y) + ring(r, 0.42, 0.01) * 0.6;
  } else if (uStyle < 2.5) {
    vec2 q = abs(p); float hx = max(q.x * 0.866 + q.y * 0.5, q.y);
    f += ring(hx, 0.72, 0.03) + ring(hx, 0.58, 0.008) * 0.7;
    float a = fract(atan(p.y, p.x) / TAU * 6.0 + t * 0.4); f *= 0.65 + 0.7 * smoothstep(0.35, 0.0, abs(a - 0.5));
  } else {
    float a = atan(p.y, p.x) + t; f += ring(r, 0.7, 0.02) * step(0.3, fract(a / TAU * 8.0)) + ring(r, 0.45, 0.01);
  }
  float halo = exp(-abs(r - 0.7) * 9.0) * 0.3 * smoothstep(1.0, 0.85, r), wave = fract(t * 0.8);
  halo += ring(r, 0.35 + wave * 0.6, 0.012) * (1.0 - wave) * 0.4;
  o = vec4(uA * f * 0.95 + uB * halo, max(f * 0.75, halo * 0.35)) * uFade;
}`;

/** Curved arrow with a reticle where it lands. Drawn over the table so that a link is never hidden. */
export class Arrow implements ArrowHandle {
  private from = new Vector3();
  private to = new Vector3();
  private shaft: Mesh<BufferGeometry, RawShaderMaterial>;
  private mark: Mesh<PlaneGeometry, RawShaderMaterial>;
  private uShaft: Record<string, IUniform>;
  private uMark: Record<string, IUniform>;
  private pos = new Float32Array((N + 1) * 6);
  private tan = new Float32Array((N + 1) * 6);
  private age = 0;
  private leaving = 0;
  private released = false;
  private ready = false;
  gone = false;

  constructor(private root: Object3D, shared: Record<string, IUniform>, private style: ArrowStyle, private calm: () => boolean, private onGone: (a: Arrow) => void) {
    const look = LOOK[style], g = new BufferGeometry(), uv = new Float32Array((N + 1) * 4), index: number[] = [];
    for (let i = 0; i <= N; i++) {
      uv.set([-1, i / N, 1, i / N], i * 4);
      if (i) index.push(i * 2 - 2, i * 2 - 1, i * 2, i * 2, i * 2 - 1, i * 2 + 1);
    }
    for (const [name, data] of [["position", this.pos], ["tangent", this.tan]] as const) {
      const a = new BufferAttribute(data, 3);
      a.setUsage(DynamicDrawUsage);
      g.setAttribute(name, a);
    }
    g.setAttribute("uv", new BufferAttribute(uv, 2));
    g.setIndex(index);
    const common = { ...shared, uA: { value: look.a }, uB: { value: look.b }, uStyle: { value: look.id } };
    this.uShaft = { ...common, uFade: { value: 0 }, uGrow: { value: 0 }, uWidth: { value: look.width }, uLength: { value: 1 } };
    this.uMark = { ...common, uFade: { value: 0 }, uGrow: { value: 0 } };
    const material = (vertexShader: string, fragmentShader: string, uniforms: Record<string, IUniform>) => new RawShaderMaterial({
      glslVersion: GLSL3, vertexShader, fragmentShader, uniforms, transparent: true, depthTest: false, depthWrite: false, side: 2,
      blending: CustomBlending, blendSrc: OneFactor, blendDst: OneMinusSrcAlphaFactor,
    });
    this.shaft = new Mesh(g, material(VERTEX, FRAGMENT, this.uShaft));
    this.mark = new Mesh(new PlaneGeometry(2, 2).rotateX(-Math.PI / 2), material(MARK, MARK_PAINT, this.uMark));
    this.shaft.renderOrder = 61;
    this.mark.renderOrder = 60;
    for (const m of [this.shaft, this.mark]) {
      m.frustumCulled = false;
      m.visible = false;
      root.add(m);
    }
  }
  set(from: Vector3, to: Vector3) {
    this.from.copy(from);
    this.to.copy(to);
    this.ready = true;
    this.shape();
  }
  private shape() {
    const { from: a, to: b, pos, tan } = this, look = LOOK[this.style];
    const flat = Math.hypot(b.x - a.x, b.z - a.z), top = Math.min(2.4, 0.25 + flat * look.lift);
    // Cubic whose handles stand above the ends: leaves steeply, lands at a readable angle.
    const c1x = a.x + (b.x - a.x) * 0.2, c1z = a.z + (b.z - a.z) * 0.2, c2x = a.x + (b.x - a.x) * 0.66, c2z = a.z + (b.z - a.z) * 0.66;
    const c1y = Math.max(a.y, b.y) + top * 1.35, c2y = b.y + top * 0.42;
    let len = 0, px = a.x, py = a.y, pz = a.z;
    for (let i = 0; i <= N; i++) {
      const k = i / N, q = 1 - k, w0 = q ** 3, w1 = 3 * q * q * k, w2 = 3 * q * k * k, w3 = k ** 3;
      const x = a.x * w0 + c1x * w1 + c2x * w2 + b.x * w3, y = a.y * w0 + c1y * w1 + c2y * w2 + b.y * w3, z = a.z * w0 + c1z * w1 + c2z * w2 + b.z * w3;
      let tx = q * q * (c1x - a.x) + 2 * q * k * (c2x - c1x) + k * k * (b.x - c2x);
      let ty = q * q * (c1y - a.y) + 2 * q * k * (c2y - c1y) + k * k * (b.y - c2y);
      let tz = q * q * (c1z - a.z) + 2 * q * k * (c2z - c1z) + k * k * (b.z - c2z);
      const l = Math.hypot(tx, ty, tz) || 1;
      tx /= l; ty /= l; tz /= l;
      pos.set([x, y, z, x, y, z], i * 6);
      tan.set([tx, ty, tz, tx, ty, tz], i * 6);
      len += Math.hypot(x - px, y - py, z - pz);
      px = x; py = y; pz = z;
    }
    this.uShaft.uLength.value = Math.max(len, 0.01);
    const g = this.shaft.geometry;
    g.getAttribute("position").needsUpdate = g.getAttribute("tangent").needsUpdate = true;
    this.mark.position.set(b.x, b.y + 0.04, b.z);
  }
  release() {
    this.released = true;
  }
  update(dt: number) {
    if (this.gone) return;
    if (this.released) {
      this.leaving += dt;
      if (this.leaving > 0.2 || !this.ready) return this.dispose();
    }
    if (!this.ready) return;
    this.age += dt;
    const grow = this.calm() ? 1 : outCubic(clamp01(this.age / 0.24)), fade = clamp01(this.age / 0.1) * (1 - clamp01(this.leaving / 0.2));
    this.uShaft.uGrow.value = grow;
    this.uShaft.uFade.value = fade;
    const land = clamp01((this.age - (this.calm() ? 0 : 0.16)) / 0.26);
    this.uMark.uFade.value = clamp01(land * 3) * (1 - clamp01(this.leaving / 0.2));
    this.mark.scale.setScalar(LOOK[this.style].reticle * (this.calm() ? 1 : 1.7 - 0.7 * outBack(land)) * (1 + this.leaving * 1.5));
    this.shaft.visible = this.mark.visible = fade > 0;
  }
  dispose() {
    if (this.gone) return;
    this.gone = true;
    for (const m of [this.shaft, this.mark]) {
      m.removeFromParent();
      m.geometry.dispose();
      m.material.dispose();
    }
    this.onGone(this);
  }
}
