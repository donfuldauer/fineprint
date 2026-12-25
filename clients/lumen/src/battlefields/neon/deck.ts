// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/** The game table: a roof deck of worn plate, light seams and standing water. */
import {
  CanvasTexture, Color, Mesh, MeshStandardMaterial, Shape, ShapeGeometry, Vector2, Vector3, Vector4,
  type IUniform, type Texture, type WebGLRenderer,
} from "three";
import { AMBER, CYAN, PINK, type CityUniforms } from "./city";
import { bake, block, canvas2d, grow, NOISE, rng, Sculpt, turned, type Bin, type Halo, V } from "./kit";

/** World size of the baked surface. */
const W = 20.48, D = 15.36, CZ = 0.1;
const mirror = (right: [number, number][]) =>
  [...right, ...right.map(([x, z]) => [-x, z] as [number, number]).reverse()].map(([x, z]) => new Vector2(x, z));
/** Edge of the deck, with pads for the companions and bays for the machines between them. */
export const OUTLINE = mirror([
  [2.5, -6.95], [3.1, -6.55], [8.5, -6.55], [9.9, -5.75], [9.9, -3.55], [8.85, -2.85], [8.85, 1.95],
  [9.85, 2.55], [9.85, 4.35], [8.75, 5.25], [8.75, 6.3], [7.9, 7.0],
]);
export const LEDGE = { x0: 8.9, x1: 10.45, z0: -2.95, z1: 2.05, y: -0.6 };

export function inside(outline: Vector2[], x: number, z: number) {
  let hit = false;
  for (let i = 0, j = outline.length - 1; i < outline.length; j = i++) {
    const a = outline[i], b = outline[j];
    if (a.y > z !== b.y > z && x < ((b.x - a.x) * (z - a.y)) / (b.y - a.y) + a.x) hit = !hit;
  }
  return hit;
}

/* --------------------------------------------------------------- drawing -- */

const PX = 100;
type G = CanvasRenderingContext2D;
function plan(background: string): G {
  const g = canvas2d(W * PX, D * PX, background);
  g.setTransform(PX, 0, 0, PX, (W / 2) * PX, (D / 2 - CZ) * PX);
  g.lineJoin = "round";
  return g;
}
/** Rectangle with cut corners. */
function cut(g: G, x: number, z: number, w: number, h: number, c: number) {
  g.beginPath();
  g.moveTo(x + c, z);
  g.lineTo(x + w - c, z); g.lineTo(x + w, z + c);
  g.lineTo(x + w, z + h - c); g.lineTo(x + w - c, z + h);
  g.lineTo(x + c, z + h); g.lineTo(x, z + h - c);
  g.lineTo(x, z + c);
  g.closePath();
}
const grey = (v: number) => `rgb(${v},${v},${v})`;

function heightPlan(): G {
  const g = plan(grey(70)), r = rng(311);
  const dot = (x: number, z: number, s: number, v: number) => {
    g.fillStyle = grey(v);
    g.beginPath(); g.arc(x, z, s, 0, 7); g.fill();
  };
  /** One screwed-down plate. */
  const plate = (x: number, z: number, w: number, h: number, kind: number) => {
    const m = 0.03, v = 150 + Math.floor(r() * 22);
    cut(g, x + m, z + m, w - 2 * m, h - 2 * m, 0.12);
    g.fillStyle = grey(v);
    g.fill();
    for (const [px, pz] of [[0.17, 0.17], [w - 0.17, 0.17], [0.17, h - 0.17], [w - 0.17, h - 0.17]]) {
      dot(x + px, z + pz, 0.052, v - 50); dot(x + px, z + pz, 0.036, v + 34);
      g.strokeStyle = grey(v - 40); g.lineWidth = 0.012;
      const a = r() * 3;
      g.beginPath(); g.moveTo(x + px - Math.cos(a) * 0.03, z + pz - Math.sin(a) * 0.03); g.lineTo(x + px + Math.cos(a) * 0.03, z + pz + Math.sin(a) * 0.03); g.stroke();
    }
    g.save();
    cut(g, x + 0.3, z + 0.12, w - 0.6, h - 0.24, 0.1);
    if (kind === 1) {
      // Tread plate.
      g.clip();
      g.strokeStyle = grey(v + 26); g.lineWidth = 0.034; g.lineCap = "round";
      for (let i = 0, a = x; a < x + w; a += 0.17, i++) for (let j = 0, b = z; b < z + h; b += 0.17, j++) {
        const s = (i + j) % 2 ? 0.045 : -0.045;
        g.beginPath(); g.moveTo(a - 0.045, b - s); g.lineTo(a + 0.045, b + s); g.stroke();
      }
    } else if (kind === 2) {
      // Drain slots.
      g.clip();
      g.fillStyle = grey(v - 95);
      for (let a = x + 0.42; a < x + w - 0.4; a += 0.2) { cut(g, a, z + 0.24, 0.1, h - 0.48, 0.045); g.fill(); }
    } else if (kind === 3) {
      g.strokeStyle = grey(v - 42); g.lineWidth = 0.03; g.stroke();
      cut(g, x + 0.42, z + 0.24, w - 0.84, h - 0.48, 0.08);
      g.fillStyle = grey(v + 14); g.fill();
    } else if (kind === 4) {
      g.strokeStyle = grey(v - 34); g.lineWidth = 0.022;
      for (let k = 1; k < 4; k++) { const b = z + (h * k) / 4; g.beginPath(); g.moveTo(x + 0.35, b); g.lineTo(x + w - 0.35, b); g.stroke(); }
    }
    g.restore();
  };
  const split = (x: number, z: number, w: number, h: number, depth: number) => {
    const limit = depth === 0 || (w < 2.4 && h < 1.6);
    if (limit || (r() < 0.12 && w < 3.4)) return plate(x, z, w, h, r() < 0.42 ? 0 : 1 + Math.floor(r() * 4));
    if (w / h > r.range(0.9, 1.6)) { const k = Math.round(w * r.range(0.36, 0.64) * 5) / 5; split(x, z, k, h, depth - 1); split(x + k, z, w - k, h, depth - 1); }
    else { const k = Math.round(h * r.range(0.38, 0.62) * 5) / 5; split(x, z, w, k, depth - 1); split(x, z + k, w, h - k, depth - 1); }
  };
  split(-10.2, -7.4, 20.4, 5.5, 5);
  split(-10.2, 1.9, 20.4, 5.7, 5);
  for (const s of [-1, 1]) { split(s > 0 ? 2.6 : -10.2, -1.9, 7.6, 1.6, 3); split(s > 0 ? 2.6 : -10.2, 0.3, 7.6, 1.6, 3); }
  // Centre duct and roundel.
  g.fillStyle = grey(120); g.fillRect(-10.2, -0.3, 20.4, 0.6);
  g.fillStyle = grey(168); g.fillRect(-10.2, -0.2, 20.4, 0.4);
  g.strokeStyle = grey(110); g.lineWidth = 0.02;
  for (let x = -10; x < 10; x += 0.5) { g.beginPath(); g.moveTo(x, -0.2); g.lineTo(x, 0.2); g.stroke(); }
  const ring = (rad: number, v: number) => { g.fillStyle = grey(v); g.beginPath(); g.arc(0, 0, rad, 0, 7); g.fill(); };
  ring(2.62, 78); ring(2.55, 160); ring(2.2, 100); ring(2.14, 148); ring(1.32, 92); ring(1.26, 166); ring(0.5, 100); ring(0.44, 180);
  g.strokeStyle = grey(112); g.lineWidth = 0.028;
  for (let i = 0; i < 24; i++) {
    const a = (i / 24) * Math.PI * 2;
    g.beginPath(); g.moveTo(Math.cos(a) * 1.4, Math.sin(a) * 1.4); g.lineTo(Math.cos(a) * 2.06, Math.sin(a) * 2.06); g.stroke();
    dot(Math.cos(a + 0.13) * 2.37, Math.sin(a + 0.13) * 2.37, 0.045, 210);
  }
  // Light channels are milled into the plate.
  g.strokeStyle = grey(66); g.lineWidth = 0.11;
  seams(g);
  return g;
}

/** Paths of every light seam, in world units. */
function seams(g: G) {
  for (const s of [-1, 1]) {
    cut(g, -8.45, s > 0 ? 0.62 : -6.05, 16.9, 5.43, 0.5); g.stroke();
    // Lane between lands and creatures: short dashes only, so cards rest on quiet metal.
    const z = s > 0 ? 3.16 : -2.82;
    for (const k of [-1, 1]) { g.beginPath(); g.moveTo(k * 8.45, z); g.lineTo(k * 7.5, z); g.lineTo(k * 7.3, z + s * 0.2); g.lineTo(k * 6.4, z + s * 0.2); g.stroke(); }
  }
  g.beginPath(); g.moveTo(-8.75, 0); g.lineTo(-2.62, 0); g.moveTo(2.62, 0); g.lineTo(8.75, 0); g.stroke();
}

function linePlan(): G {
  const g = plan("#000"), r = rng(87);
  g.strokeStyle = "#fff"; g.lineWidth = 0.034;
  seams(g);
  g.lineWidth = 0.026;
  for (const [rad, dash] of [[2.17, []], [1.29, [0.5, 0.176]], [0.47, []]] as [number, number[]][]) {
    g.setLineDash(dash); g.beginPath(); g.arc(0, 0, rad, 0, Math.PI * 2); g.stroke();
  }
  g.setLineDash([]);
  // Circuit traces that wander off the seams at the edges.
  g.lineWidth = 0.017; g.strokeStyle = g.fillStyle = "#8a8a8a";
  for (let i = 0; i < 46; i++) {
    const side = r.sign();
    let x = side * r.range(8.6, 8.9), z = r.range(-6, 6);
    g.beginPath(); g.moveTo(x, z);
    for (let k = 0; k < 4; k++) {
      const dx = side * r.range(0.1, 0.5), dz = r.sign() * r.range(0, 0.4);
      x += dx; g.lineTo(x, z); x += side * Math.abs(dz); z += dz; g.lineTo(x, z);
    }
    g.stroke();
    g.beginPath(); g.arc(x, z, 0.032, 0, 7); g.fill();
  }
  // Emblem: a bolt through three arcs.
  g.lineWidth = 0.045; g.strokeStyle = "#9a9a9a"; g.lineCap = "round";
  for (let i = 0; i < 3; i++) for (const s of [0, Math.PI]) { g.beginPath(); g.arc(0, 0, 0.66 + i * 0.17, s + 0.55 + i * 0.08, s + 2.1 - i * 0.12); g.stroke(); }
  g.lineWidth = 0.05; g.strokeStyle = "#ddd";
  g.beginPath(); g.moveTo(0.12, -0.32); g.lineTo(-0.14, 0.04); g.lineTo(0.14, 0.0); g.lineTo(-0.1, 0.33); g.stroke();
  return g;
}

/** Painted markings: red channel is dull yellow, green is off-white stencil. */
function decalPlan(): G {
  const g = plan("#000"), r = rng(19);
  g.save();
  const edge = new Path2D();
  for (const o of [grow(OUTLINE, -0.12), grow(OUTLINE, -0.42)]) {
    o.forEach((p, i) => (i ? edge.lineTo(p.x, p.y) : edge.moveTo(p.x, p.y)));
    edge.closePath();
  }
  g.clip(edge, "evenodd");
  g.fillStyle = "#f00";
  for (let x = -22; x < 22; x += 0.62) { g.beginPath(); g.moveTo(x, -8); g.lineTo(x + 0.31, -8); g.lineTo(x + 0.31 - 15.5, 8); g.lineTo(x - 15.5, 8); g.fill(); }
  g.restore();
  g.strokeStyle = g.fillStyle = "#0f0"; g.lineWidth = 0.05;
  for (const s of [-1, 1]) for (const k of [-1, 1]) {
    // Corner brackets and invented stencils.
    const x = k * 8.05, z = s > 0 ? 5.7 : -5.72;
    g.beginPath(); g.moveTo(x, z - s * 0.5); g.lineTo(x, z); g.lineTo(x - k * 0.5, z); g.stroke();
    for (let i = 0; i < 4; i++) {
      const cx = x - k * (0.85 + i * 0.27), v = r();
      g.lineWidth = 0.035;
      g.beginPath();
      if (v < 0.3) g.arc(cx, z - s * 0.05, 0.08, 0, 5);
      else if (v < 0.6) { g.moveTo(cx - 0.08, z - 0.09); g.lineTo(cx + 0.08, z); g.lineTo(cx - 0.08, z + 0.09); }
      else g.rect(cx - 0.07, z - 0.09, 0.14, 0.17);
      g.stroke();
      g.lineWidth = 0.05;
    }
    // Pad rings under the companions.
    const pz = s > 0 ? 3.4 : -4.62;
    g.beginPath(); g.arc(k * 8.98, pz, 0.72, 0.5, 5.8); g.stroke();
  }
  return g;
}

/* --------------------------------------------------------------- surface -- */

/** A practical that lights the deck and shows up in the water. */
export interface Lamp {
  at: Vector3;
  color: Color;
  /** Size of the light itself, for its reflection. */
  radius: number;
  channel: number;
}
export const LAMPS = 12;

export function buildFloor(renderer: WebGLRenderer, bin: Bin, u: CityUniforms, city: Texture, lamps: Lamp[], rain: boolean) {
  const tex = (g: G) => { const t = new CanvasTexture(g.canvas); t.anisotropy = 4; return t; };
  const height = tex(heightPlan()), lines = tex(linePlan()), decal = tex(decalPlan());
  const plans: Record<string, IUniform> = { uHeight: { value: height }, uLines: { value: lines }, uDecal: { value: decal } };
  const common = /* glsl */ `
    uniform sampler2D uHeight, uLines, uDecal;
    const vec2 size = vec2(${W.toFixed(2)}, ${D.toFixed(2)});
    float pool(vec2 p) {
      float n = fbm(p * 0.42 + 3.7) * 0.75 + fbm(p * 1.3 - 9.0) * 0.25;
      float edge = max(abs(p.x) / 9.0, abs(p.y) / 6.8);
      return n + clamp((edge - 0.62) * 0.3, -0.075, 0.07);
    }
    float relief(vec2 uv) {
      vec2 p = uv * size;
      return texture2D(uHeight, uv).r + (fbm(p * 1.1) - 0.5) * 0.1 + (vnoise(p * 34.0) - 0.5) * 0.014;
    }`;
  const albedo = bake(renderer, bin, 2048, 1536, common + /* glsl */ `
    void main() {
      vec2 p = vUv * size, t = 1.0 / vec2(2048.0, 1536.0);
      float h = texture2D(uHeight, vUv).r, n = fbm(p * 1.9 + 5.0), f = fbm(p * 9.0);
      float around = 0.0;
      for (int i = 0; i < 12; i++) { float a = float(i) * 2.4; around += texture2D(uHeight, vUv + vec2(cos(a), sin(a)) * t * (2.0 + float(i) * 0.9)).r; }
      around /= 12.0;
      float crest = smoothstep(0.03, 0.12, h - around), cave = smoothstep(0.02, 0.14, around - h);
      vec2 cell = floor(p * 0.62 + n * 0.0);
      vec3 cool = vec3(0.052, 0.068, 0.098), warm = vec3(0.075, 0.07, 0.082);
      vec3 c = mix(cool, warm, smoothstep(0.35, 0.65, fbm(p * 0.35 + 20.0))) * (0.7 + h * 0.65) * (0.62 + n * 0.8);
      // Long brushed scratches in two directions.
      float s = smoothstep(0.83, 0.95, vnoise(vec2(p.x * 1.1 + p.y * 0.15, p.y * 42.0))) + smoothstep(0.86, 0.97, vnoise(vec2(p.x * 47.0, p.y * 1.4 + p.x * 0.3)));
      c += s * 0.028 * vec3(0.7, 0.9, 1.15) * smoothstep(0.3, 0.6, f);
      // Rust creeps out of seams.
      float rust = smoothstep(0.5, 0.78, fbm(p * 2.6 + 40.0) + cave * 0.22);
      c = mix(c, vec3(0.125, 0.052, 0.028) * (0.6 + f), rust * 0.6);
      vec2 d = texture2D(uDecal, vUv).rg * smoothstep(0.36, 0.56, f * 0.6 + n * 0.5);
      c = mix(c, vec3(0.42, 0.24, 0.035), d.r * 0.72);
      c = mix(c, vec3(0.3, 0.34, 0.38), d.g * 0.42);
      c = c * (1.0 - cave * 0.75) + crest * vec3(0.05, 0.062, 0.085) * (0.5 + f);
      float rough = clamp(0.46 + (n - 0.5) * 0.5 - s * 0.1 + rust * 0.3 + cave * 0.2 + (f - 0.5) * 0.3, 0.16, 0.95);
      gl_FragColor = vec4(sqrt(max(c, 0.0)), rough);
    }`, plans);
  const relief = bake(renderer, bin, 2048, 1536, common + /* glsl */ `
    void main() {
      vec2 p = vUv * size, t = 1.4 / vec2(2048.0, 1536.0);
      float h = relief(vUv);
      vec2 n = vec2(relief(vUv + vec2(t.x, 0.0)) - relief(vUv - vec2(t.x, 0.0)), relief(vUv + vec2(0.0, t.y)) - relief(vUv - vec2(0.0, t.y)));
      float water = smoothstep(0.535, 0.575, pool(p) - (h - 0.6) * 0.16);
      gl_FragColor = vec4(0.5 - n * 1.6, water, texture2D(uLines, vUv).r);
    }`, plans);
  for (const t of [height, lines, decal]) t.dispose();

  const shape = new Shape(OUTLINE.map((p) => new Vector2(p.x, -p.y)));
  const geometry = new ShapeGeometry(shape).rotateX(-Math.PI / 2);
  const uniforms = {
    ...u,
    uAlbedo: { value: albedo }, uRelief: { value: relief }, uCity: { value: city },
    uLampAt: { value: Array.from({ length: LAMPS }, (_, i) => new Vector4(...(lamps[i]?.at.toArray() ?? [0, -50, 0]), lamps[i]?.radius ?? 0.1)) },
    uLampColor: { value: Array.from({ length: LAMPS }, () => new Vector3()) },
    /** x, z, birth, strength of travelling pulses. */
    uPulse: { value: Array.from({ length: 4 }, () => new Vector4(0, 0, -99, 0)) },
    uPulseColor: { value: Array.from({ length: 4 }, () => new Color(CYAN)) },
    uMine: { value: new Color(CYAN) }, uTheirs: { value: new Color(PINK) },
    /** 1 my turn, -1 theirs. */
    uTurn: { value: 0 },
    uLine: { value: 1 },
    uClock: u.uTime,
  };
  const material = new MeshStandardMaterial({ metalness: 0.25, roughness: 0.5 });
  material.onBeforeCompile = (s) => {
    Object.assign(s.uniforms, uniforms);
    s.vertexShader = s.vertexShader
      .replace("#include <common>", "#include <common>\nvarying vec3 vGround;")
      .replace("#include <begin_vertex>", "#include <begin_vertex>\nvGround = (modelMatrix * vec4(position, 1.0)).xyz;");
    s.fragmentShader = s.fragmentShader
      .replace("#include <common>", /* glsl */ `#include <common>
        varying vec3 vGround;
        uniform sampler2D uAlbedo, uRelief; uniform samplerCube uCity;
        uniform vec4 uLampAt[${LAMPS}], uPulse[4]; uniform vec3 uLampColor[${LAMPS}], uPulseColor[4], uMine, uTheirs;
        uniform float uClock, uTurn, uLine, uSurge;
        ${NOISE}
        /** Slope of rain rings on standing water. */
        vec2 rings(vec2 p, float t) {
          vec2 sum = vec2(0.0);
          for (int k = 0; k < 2; k++) {
            vec2 q = p * (0.8 + float(k) * 0.45) + float(k) * 17.3, id = floor(q), f = fract(q) - 0.5;
            float h = hash21(id), beat = t * (0.7 + 0.5 * h) + h * 9.0, a = fract(beat);
            vec2 o = (hash22(id + floor(beat) * 7.0) - 0.5) * 0.55, v = f - o;
            float d = length(v), front = a * 0.42;
            float w = sin((d - front) * 62.0) * smoothstep(0.085, 0.0, abs(d - front)) * (1.0 - a) * smoothstep(0.5, 0.36, max(abs(f.x), abs(f.y)));
            sum += v / max(d, 1e-3) * w;
          }
          return sum;
        }`)
      .replace("#include <map_fragment>", /* glsl */ `
        vec2 guv = vec2(vGround.x / ${W.toFixed(2)} + 0.5, 0.5 - (vGround.z - ${CZ.toFixed(2)}) / ${D.toFixed(2)});
        vec4 plate = texture2D(uAlbedo, guv), bump = texture2D(uRelief, guv);
        float water = bump.z;
        diffuseColor.rgb = plate.rgb * plate.rgb * mix(0.72, 0.35, water);
        vec2 slope = (bump.xy - 0.5) * 1.5 * (1.0 - water * 0.94);
        slope += water * (vec2(vnoise(vGround.xz * 2.2 + uClock * 0.5), vnoise(vGround.zx * 2.2 - uClock * 0.45)) - 0.5) * 0.018;
        ${rain ? "slope += rings(vGround.xz, uClock) * (0.012 + water * 0.055);" : ""}
        vec3 worldN = normalize(vec3(slope.x, 1.0, -slope.y));`)
      .replace("#include <roughnessmap_fragment>", "float roughnessFactor = max(0.52, plate.a);")
      .replace("#include <metalnessmap_fragment>", "float metalnessFactor = mix(0.4, 0.0, water);")
      .replace("#include <normal_fragment_maps>", "normal = normalize((viewMatrix * vec4(worldN, 0.0)).xyz);")
      .replace("#include <emissivemap_fragment>", /* glsl */ `
        vec3 eye = normalize(vGround - cameraPosition), ray = reflect(eye, worldN);
        ray.y = abs(ray.y);
        // The skyline is a sphere of finite size, so reflections slide as the camera moves.
        float b = dot(vGround, ray), k = -b + sqrt(max(0.0, b * b + 34.0 * 34.0 - dot(vGround, vGround)));
        float fres = 0.28 + 0.72 * pow(1.0 - max(0.0, dot(-eye, worldN)), 4.0);
        vec3 hitAt = vGround + ray * k; float lod = mix(2.0 + plate.a * 4.6, 1.6, water);
        // Three taps along the vertical draw signs out into streaks, as ruffled water does.
        vec3 sky = textureLod(uCity, hitAt, lod).rgb * 0.5 + textureLod(uCity, hitAt + vec3(0.0, 3.2, 0.0), lod + 0.6).rgb * 0.25 + textureLod(uCity, hitAt - vec3(0.0, 3.2, 0.0), lod + 0.6).rgb * 0.25;
        sky /= 1.0 + 0.45 * max(sky.r, max(sky.g, sky.b));
        float hush = 0.42 + 0.58 * smoothstep(0.55, 1.0, max(abs(vGround.x) / 8.8, abs(vGround.z) / 6.6));
        vec3 glow = hush * sky * mix(plate.rgb * 0.95, vec3(1.0), water) * fres * mix(0.42, 1.3, water);
        for (int i = 0; i < ${LAMPS}; i++) {
          vec3 to = uLampAt[i].xyz - vGround;
          float along = max(0.0, dot(to, ray)), size = uLampAt[i].w;
          vec3 miss = to - ray * along;
          // Taller than wide: small waves drag lights toward the eye.
          miss.yz *= 0.55;
          float wide = size * mix(1.0 + plate.a * 2.6, 1.0, water) + along * mix(plate.a * 0.13, 0.012, water);
          float m2 = dot(miss, miss) / (wide * wide);
          float mirror = exp(-m2 * 1.5) * size / wide * mix(0.16, 1.15, water) * fres * step(0.0, dot(to, ray));
          float spill = 0.8 / (1.0 + dot(to, to) * 1.1) * (0.35 + 0.65 * max(0.0, dot(normalize(to), worldN)));
          glow += uLampColor[i] * (mirror * hush + spill * diffuseColor.rgb * 7.0);
        }
        float side = smoothstep(-0.5, 0.5, vGround.z);
        vec3 seam = mix(uTheirs, uMine, side) * (1.0 + 0.4 * uTurn * (side * 2.0 - 1.0));
        float run = 0.82 + 0.18 * sin(vGround.x * 1.4 - uClock * 1.3) * sin(vGround.z * 1.1 + uClock * 0.9);
        float spread = textureLod(uRelief, guv, 3.6).a * 0.8 + textureLod(uRelief, guv, 5.2).a * 1.1;
        vec3 wave = vec3(0.0); float crest = 0.0;
        for (int i = 0; i < 4; i++) {
          float age = uClock - uPulse[i].z, d = distance(vGround.xz, uPulse[i].xy);
          float w = uPulse[i].w * exp(-pow((d - age * 13.0) * 0.8, 2.0)) * exp(-age * 1.5) * step(0.0, age);
          crest += w; wave += uPulseColor[i] * w;
        }
        glow += (seam * uLine * run + wave * 2.2) * (bump.a * 1.35 + spread * spread * 2.0 * (0.3 + plate.a));
        glow += wave * (0.02 + 0.09 * water + 0.1 * smoothstep(0.02, 0.2, length(bump.xy - 0.5)));
        totalEmissiveRadiance += glow;`);
  };
  const mesh = new Mesh(geometry, material);
  mesh.receiveShadow = true;
  let next = 0;
  return {
    mesh, uniforms,
    pulse(x: number, z: number, color: Color, strength: number) {
      uniforms.uPulse.value[next].set(x, z, u.uTime.value, strength);
      uniforms.uPulseColor.value[next].copy(color);
      next = (next + 1) % 4;
    },
    lamps(power: number[]) {
      lamps.forEach((l, i) => uniforms.uLampColor.value[i].set(l.color.r, l.color.g, l.color.b).multiplyScalar(power[l.channel]));
    },
  };
}

/* ------------------------------------------------------------------- rim -- */

/** Channel numbers shared by lamps, tubes and halos. */
export const CH = { base: 0, signL: 1, signR: 2, signB: 3, robot: 4, drone: 5, vent: 6, fan: 7, tank: 8, rim: 9, lantern: 10 } as const;

export function buildFrame(s: Sculpt, glow: Halo[]) {
  const r = rng(52);
  const steel = "#232a38", dark = "#141823", trim = "#39445a";
  s.sweep(OUTLINE, [
    { out: -0.05, y: 0.0, color: dark, worn: true },
    { out: -0.02, y: 0.075, color: trim, worn: true, metal: 0.7, rough: 0.35 },
    { out: 0.03, y: 0.1, color: steel, metal: 0.6, rough: 0.4 },
    { out: 0.24, y: 0.1, color: trim, worn: true, metal: 0.7, rough: 0.35 },
    { out: 0.3, y: 0.04, color: steel, metal: 0.5 },
    { out: 0.3, y: -0.12, color: "#0b0d14" },
    { out: 0.22, y: -0.13, color: "#05060a", glow: "#5a7dff", gain: 1.7, channel: CH.rim },
    { out: 0.22, y: -0.2, color: "#0b0d14" },
    { out: 0.32, y: -0.21, color: trim, worn: true, metal: 0.7, rough: 0.35 },
    { out: 0.36, y: -0.26, color: steel, metal: 0.5 },
    { out: 0.36, y: -0.62, color: trim, worn: true },
    { out: 0.28, y: -0.7, color: dark },
    { out: -0.5, y: -1.05, color: dark },
    { out: -0.9, y: -3.6, color: "#0a0c13" },
    { out: -1.0, y: -16, color: "#06070c" },
  ]);
  // Clamps with a status light ride the rim at an even beat.
  const path = grow(OUTLINE, 0.14);
  path.forEach((a, i) => {
    const b = path[(i + 1) % path.length], len = a.distanceTo(b), turn = -Math.atan2(b.y - a.y, b.x - a.x);
    const n = Math.max(1, Math.round(len / 1.45));
    for (let k = 0; k < n; k++) {
      const p = a.clone().lerp(b, (k + 0.5) / n);
      if (len < 0.9 && n === 1 && r() < 0.35) continue;
      s.add(block(0.34, 0.09, 0.4, 0.025), { at: [p.x, 0.12, p.y], turn: [0, turn, 0], color: "#2c3446", metal: 0.6, rough: 0.4 });
      s.add(block(0.16, 0.05, 0.12, 0.02), { at: [p.x, 0.175, p.y], turn: [0, turn, 0], color: "#4a566e", metal: 0.8, rough: 0.3 });
      const hot = r() < 0.36;
      const c = hot ? (p.y > 0 ? CYAN : PINK) : "#0a0c10";
      s.add(block(0.055, 0.03, 0.05, 0.01), { at: [p.x, 0.208, p.y], turn: [0, turn, 0], color: "#111", glow: c, gain: hot ? 3 : 0, channel: CH.rim });
      if (hot) glow.push({ at: V(p.x, 0.22, p.y), color: new Color(c).multiplyScalar(0.7), size: 0.5, channel: CH.rim });
    }
  });
  // Corner armour plates on the four companion pads.
  for (const k of [-1, 1]) for (const z of [-4.65, 3.45]) {
    s.add(block(0.32, 0.2, 1.5, 0.05), { at: [k * 10.12, 0.04, z], color: "#8a6420", edge: "#d8a84a", metal: 0.5, rough: 0.5 });
    for (const o of [-0.5, 0, 0.5]) s.add(block(0.34, 0.21, 0.16, 0.03), { at: [k * 10.12, 0.04, z + o], color: "#14161d", metal: 0.4 });
  }
  // Machine bays: a grated ledge on brackets either side.
  const cx = (LEDGE.x0 + LEDGE.x1) / 2, cz = (LEDGE.z0 + LEDGE.z1) / 2, w = LEDGE.x1 - LEDGE.x0, d = LEDGE.z1 - LEDGE.z0;
  for (const k of [-1, 1]) {
    s.add(block(w, 0.1, d, 0.03), { at: [k * cx, LEDGE.y - 0.09, cz], color: "#10131c", rough: 0.4, metal: 0.6 });
    for (let z = LEDGE.z0 + 0.12; z < LEDGE.z1; z += 0.16) s.add(block(w - 0.1, 0.05, 0.055, 0.015), { at: [k * cx, LEDGE.y - 0.025, z], color: "#262e3e", metal: 0.7, rough: 0.35 });
    s.add(block(0.1, 0.16, d + 0.1, 0.03), { at: [k * LEDGE.x1, LEDGE.y, cz], color: "#8a6420", edge: "#e0b050", metal: 0.4 });
    s.add(block(0.05, 0.04, d - 0.3, 0.01), { at: [k * (LEDGE.x1 + 0.055), LEDGE.y - 0.02, cz], color: "#111", glow: k > 0 ? AMBER : PINK, gain: 2.4, channel: CH.rim });
    for (const z of [LEDGE.z0, cz, LEDGE.z1]) {
      s.add(block(0.09, 0.72, 0.09, 0.02), { at: [k * LEDGE.x1, LEDGE.y + 0.32, z], color: steel, metal: 0.6 });
      s.pipe([[k * LEDGE.x1, LEDGE.y - 0.1, z], [k * (LEDGE.x1 - 0.3), LEDGE.y - 0.9, z], [k * 8.6, LEDGE.y - 1.8, z]], 0.05, { color: dark, metal: 0.5 });
    }
    for (const y of [0.36, 0.66]) s.add(block(0.045, 0.045, d, 0.015), { at: [k * LEDGE.x1, LEDGE.y + y, cz], color: trim, metal: 0.8, rough: 0.3 });
  }
  // Cables slung along the rim.
  for (let i = 0; i < 9; i++) {
    const k = r.sign(), z0 = r.range(-6.4, -3), z1 = z0 + r.range(1.2, 2.6), x = k * r.range(10.2, 10.35);
    s.pipe([[x, -0.3, z0], [x + k * 0.12, -0.8 - r() * 0.5, (z0 + z1) / 2], [k * 9.4, -0.5, z1]], r.range(0.025, 0.05), { color: r.pick(["#12141c", "#401626", "#123244", "#4a3210"]), metal: 0, rough: 0.6 });
  }
  for (let i = 0; i < 6; i++) {
    const x0 = r.range(-8, 4), x1 = x0 + r.range(1.4, 3.6);
    s.pipe([[x0, -0.2, -6.95], [(x0 + x1) / 2, -0.55 - r() * 0.3, -7.05], [x1, -0.2, -6.95]], r.range(0.025, 0.045), { color: r.pick(["#12141c", "#401626", "#123244"]), metal: 0, rough: 0.6 });
  }
  // Bollard lights at the four outer corners.
  for (const [x, z] of [[-9.0, -6.55], [9.0, -6.55], [-8.6, 6.95], [8.6, 6.95]]) {
    s.add(turned([[0, 0], [0.2, 0], [0.22, 0.04], [0.2, 0.09], [0.13, 0.12], [0.12, 0.3], [0.15, 0.32], [0.15, 0.36], [0, 0.4]], 8), { at: [x, 0.08, z], color: trim, metal: 0.7, rough: 0.35 });
    s.add(turned([[0.126, 0.15], [0.135, 0.16], [0.135, 0.26], [0.126, 0.27]], 8), { at: [x, 0.08, z], color: "#222", glow: AMBER, gain: 3.2, channel: CH.rim });
    glow.push({ at: V(x, 0.3, z), color: new Color(AMBER).multiplyScalar(0.6), size: 1.3, channel: CH.rim });
  }
}
