// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/** The game table: one slab of voidglass, cut in facets and inlaid with a chart of starlight. */
import {
  BufferAttribute, BufferGeometry, CanvasTexture, Color, Mesh, MeshStandardMaterial, Shape, ShapeGeometry,
  Vector2, Vector4, type WebGLRenderer,
} from "three";
import { bake, canvas2d, crystal, grow, NOISE, rng, Sculpt, turned, V, type Bin, type Halo } from "../neon/kit";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { ICE, tinted, VIOLET, type VoidUniforms } from "./sky";

const W = 20.48, D = 15.36, CZ = 0.1, PX = 100;
const right: [number, number][] = [
  [1.3, -7.0], [4.6, -6.65], [8.3, -6.75], [9.95, -5.7], [10.05, -3.7], [8.95, -2.75], [8.85, 1.7],
  [9.9, 2.45], [9.95, 4.3], [8.9, 5.2], [8.7, 6.4], [7.6, 7.1], [2.4, 6.95],
];
const r0 = rng(12);
/** Edge of the slab: a cut gem, almost but not quite symmetrical. */
export const OUTLINE = [
  ...right.map(([x, z]) => new Vector2(x, z)),
  ...right.map(([x, z]) => new Vector2(-x - r0.range(0, 0.14), z + r0.range(-0.1, 0.1))).reverse(),
];
/** Floating islets beside the slab. */
export const ISLES = { x: 9.85, y: -0.6, r: 0.95, z: [-1.85, 0.75] };

type G = CanvasRenderingContext2D;
/** The chart. White: full light. Grey: hairlines. */
function chart(): G {
  const g = canvas2d(W * PX, D * PX), r = rng(404);
  g.setTransform(PX, 0, 0, PX, (W / 2) * PX, (D / 2 - CZ) * PX);
  g.lineCap = g.lineJoin = "round";
  const line = (v: number, w: number) => { g.strokeStyle = g.fillStyle = `rgb(${v},${v},${v})`; g.lineWidth = w; };
  const arc = (x: number, z: number, rad: number, a = 0, b = Math.PI * 2) => { g.beginPath(); g.arc(x, z, rad, a, b); g.stroke(); };
  const seg = (...p: number[]) => { g.beginPath(); g.moveTo(p[0], p[1]); for (let i = 2; i < p.length; i += 2) g.lineTo(p[i], p[i + 1]); g.stroke(); };
  const star = (x: number, z: number, s: number, points = 4) => {
    g.beginPath();
    for (let i = 0; i <= points * 2; i++) {
      const a = (i / points) * Math.PI - Math.PI / 2, q = i % 2 ? s * 0.22 : s;
      g.lineTo(x + Math.cos(a) * q, z + Math.sin(a) * q);
    }
    g.fill();
  };
  // Orbits around the medallion, broken where cards rest.
  line(58, 0.016);
  for (const [rad, a, b] of [[3.6, 0.32, 2.82], [3.6, 3.46, 5.96], [5.3, 5.9, 6.95], [5.3, 2.5, 3.8], [7.0, 5.85, 6.9], [7.0, 2.56, 3.7]]) arc(0, 0, rad, a, b);
  g.setLineDash([0.02, 0.12]);
  line(105, 0.03);
  arc(0, 0, 4.4, 5.86, 6.98); arc(0, 0, 4.4, 2.46, 3.78); arc(0, 0, 8.1, 5.72, 7.0); arc(0, 0, 8.1, 2.4, 3.84);
  g.setLineDash([]);
  // The meridian: a graduated line of light.
  line(230, 0.034);
  seg(-8.75, 0, -2.55, 0); seg(2.55, 0, 8.75, 0);
  for (let i = 0; i < 32; i++) for (const k of [-1, 1]) {
    const x = k * (2.75 + i * 0.19), tall = i % 8 === 0 ? 0.17 : i % 4 === 0 ? 0.11 : 0.055;
    line(i % 8 === 0 ? 200 : 105, 0.016); seg(x, -tall, x, tall);
  }
  // Medallion: an eclipse with twelve rays.
  line(235, 0.036); arc(0, 0, 2.42);
  line(110, 0.016); arc(0, 0, 2.28); arc(0, 0, 1.72); arc(0, 0, 1.62);
  for (let i = 0; i < 60; i++) {
    const a = (i / 60) * Math.PI * 2, c = Math.cos(a), s = Math.sin(a), k = i % 5 === 0;
    line(k ? 200 : 90, k ? 0.022 : 0.012); seg(c * 2.28, s * 2.28, c * (k ? 2.08 : 2.2), s * (k ? 2.08 : 2.2));
    if (k) {
      // One small sign per hour, all invented.
      const x = c * 1.9, z = s * 1.9, n = i / 5;
      line(150, 0.018);
      if (n % 4 === 0) { arc(x, z, 0.075); seg(x - 0.11, z, x + 0.11, z); }
      else if (n % 4 === 1) { arc(x, z, 0.08, a - 1.4, a + 1.4); g.beginPath(); g.arc(x, z, 0.022, 0, 7); g.fill(); }
      else if (n % 4 === 2) { seg(x - 0.08, z + 0.06, x, z - 0.08, x + 0.08, z + 0.06); seg(x - 0.05, z + 0.1, x + 0.05, z + 0.1); }
      else { seg(x, z - 0.1, x, z + 0.1); arc(x, z - 0.02, 0.05); }
    }
  }
  line(190, 0.026); arc(0, 0, 0.86);
  line(150, 0.03);
  g.beginPath(); g.arc(0, 0, 0.8, -2.2, 0.95); g.arc(-0.13, 0.1, 0.72, 0.8, -2.05, true); g.closePath(); g.fill();
  for (let i = 0; i < 12; i++) {
    const a = (i / 12) * Math.PI * 2 + Math.PI / 12, len = i % 3 === 1 ? 1.52 : 1.24, n = 0.055, c = Math.cos(a), s = Math.sin(a);
    line(i % 3 === 1 ? 200 : 125, 0.01);
    g.beginPath(); g.moveTo(c * 0.98 - s * n, s * 0.98 + c * n); g.lineTo(c * len, s * len); g.lineTo(c * 0.98 + s * n, s * 0.98 - c * n); g.closePath(); g.fill();
  }
  // Player zones: open brackets with a star at each corner.
  for (const s of [-1, 1]) {
    const near = s * 0.62, far = s * 6.0, x = 8.35;
    for (const k of [-1, 1]) {
      line(190, 0.026);
      seg(k * 3.4, far, k * (x - 0.7), far, k * x, far - s * 0.7, k * x, far - s * 2.3);
      seg(k * x, near + s * 1.5, k * x, near + s * 0.6, k * (x - 0.6), near, k * 3.3, near);
      line(95, 0.014);
      seg(k * 3.0, far - s * 0.12, k * (x - 0.76), far - s * 0.12, k * (x - 0.12), far - s * 0.76, k * (x - 0.12), far - s * 2.1);
      line(245, 0.02);
      star(k * (x - 0.35), far - s * 0.35, 0.2); star(k * x, near + s * 1.75, 0.12); star(k * x, far - s * 2.55, 0.12);
      star(k * 3.05, near, 0.1); star(k * 3.15, far, 0.1);
    }
    line(230, 0.02); star(0, far, 0.24, 6); line(110, 0.014); arc(0, far, 0.32);
  }
  // Constellations in the margins, with hairline links.
  for (const k of [-1, 1]) for (const z0 of [-4.6, 3.4]) {
    let x = k * 8.75, z = z0 - 0.7;
    for (let i = 0; i < 5; i++) {
      const nx = k * r.range(8.72, 9.55), nz = z + r.range(0.25, 0.5);
      if (i) { line(80, 0.012); seg(x, z, nx, nz); }
      line(220, 0.01); star(nx, nz, r.range(0.05, 0.1));
      x = nx; z = nz;
    }
  }
  line(120, 0.01);
  for (let i = 0; i < 260; i++) {
    const x = r.range(-10, 10), z = r.range(-7, 7);
    g.beginPath(); g.arc(x, z, r.range(0.006, 0.014), 0, 7); g.fill();
  }
  return g;
}

export function buildFloor(renderer: WebGLRenderer, bin: Bin, u: VoidUniforms) {
  const drawn = bin.keep(new CanvasTexture(chart().canvas));
  drawn.anisotropy = 8;
  // Large cells, each tilted its own way. The middle is cut flatter so cards sit on calm glass.
  const cut = bake(renderer, bin, 2048, 1536, /* glsl */ `
    const vec2 size = vec2(${W.toFixed(2)}, ${D.toFixed(2)});
    void main() {
      vec2 p = (vUv - 0.5) * size, q = p * 0.42, id = floor(q), f = fract(q);
      vec2 best, cell; float d1 = 9.0;
      for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) {
        vec2 g = vec2(float(i), float(j)), o = g + 0.12 + 0.76 * hash22(id + g) - f; float d = dot(o, o);
        if (d < d1) { d1 = d; best = o; cell = id + g; }
      }
      float edge = 9.0; vec2 across = vec2(0.0);
      for (int j = -2; j <= 2; j++) for (int i = -2; i <= 2; i++) {
        vec2 g = vec2(float(i), float(j)), o = g + 0.12 + 0.76 * hash22(id + g) - f;
        if (dot(o - best, o - best) > 1e-4) { vec2 n = normalize(o - best); float e = dot(0.5 * (best + o), n); if (e < edge) { edge = e; across = n; } }
      }
      edge /= 0.42;
      float calm = smoothstep(0.55, 1.0, max(abs(p.x) / 9.0, abs(p.y) / 6.8));
      vec2 tilt = (hash22(cell + 31.0) - 0.5) * mix(0.05, 0.2, calm);
      // Every cell has a bevel that catches the light.
      float bevel = smoothstep(0.062, 0.04, edge);
      tilt += across * bevel * mix(0.12, 0.34, calm);
      float fine = (vnoise(p * vec2(3.0, 60.0)) - 0.5) * 0.006;
      gl_FragColor = vec4(0.5 + tilt + fine, smoothstep(0.022, 0.004, edge), hash21(cell + 5.0));
    }`);
  const uniforms = {
    ...u, uChartMap: { value: drawn }, uCut: { value: cut },
    uPulse: { value: Array.from({ length: 4 }, () => new Vector4(0, 0, -99, 0)) },
    uPulseColor: { value: Array.from({ length: 4 }, () => new Color(ICE)) },
    uMine: { value: new Color("#7fdcff") }, uTheirs: { value: new Color("#c08aff") },
    uTurn: { value: 0 }, uLine: { value: 1 },
  };
  const material = new MeshStandardMaterial({ metalness: 0, roughness: 0.72 });
  material.onBeforeCompile = (s) => {
    Object.assign(s.uniforms, uniforms);
    s.vertexShader = s.vertexShader
      .replace("#include <common>", "#include <common>\nvarying vec3 vGround;")
      .replace("#include <begin_vertex>", "#include <begin_vertex>\nvGround = (modelMatrix * vec4(position, 1.0)).xyz;");
    s.fragmentShader = s.fragmentShader
      .replace("#include <common>", /* glsl */ `#include <common>
        varying vec3 vGround;
        uniform sampler2D uChartMap, uCut; uniform samplerCube uSky;
        uniform vec4 uPulse[4]; uniform vec3 uPulseColor[4], uMine, uTheirs;
        uniform float uTime, uTurn, uLine, uSwell, uChart, uEclipse;
        ${NOISE}
        vec3 sunk(vec2 p, float scale, float keep, float size) {
          vec2 q = p * scale, id = floor(q), f = fract(q) - 0.5; vec2 h = hash22(id), k = hash22(id + 77.0);
          float d = length(f - (h - 0.5) * 0.7), tw = 0.6 + 0.4 * sin(uTime * (0.5 + h.x * 2.0) + h.y * 50.0);
          return mix(vec3(0.5, 0.75, 1.0), vec3(0.95, 0.7, 1.0), k.y) * exp(-d * d / (size * size * (0.25 + 1.6 * h.x * h.x * h.x))) * step(keep, k.x) * tw * (0.12 + 1.5 * h.x * h.x * h.x);
        }`)
      .replace("#include <map_fragment>", /* glsl */ `
        vec2 guv = vec2(vGround.x / ${W.toFixed(2)} + 0.5, 0.5 - (vGround.z - ${CZ.toFixed(2)}) / ${D.toFixed(2)});
        vec4 cutAt = texture2D(uCut, guv);
        vec2 tilt = cutAt.xy - 0.5;
        vec3 worldN = normalize(vec3(tilt.x, 1.0, -tilt.y));
        diffuseColor.rgb = mix(vec3(0.010, 0.014, 0.034), vec3(0.022, 0.018, 0.05), cutAt.a);`)
      .replace("#include <normal_fragment_maps>", "normal = normalize((viewMatrix * vec4(worldN, 0.0)).xyz);")
      // Glass this dark barely answers lamps; its light comes from the void around it.
      .replace("#include <lights_fragment_end>", "#include <lights_fragment_end>\nreflectedLight.directSpecular *= 0.16; reflectedLight.indirectSpecular *= 0.1; reflectedLight.indirectDiffuse *= 0.6;")
      .replace("#include <emissivemap_fragment>", /* glsl */ `
        vec3 eye = normalize(vGround - cameraPosition);
        float edgeway = smoothstep(0.5, 1.02, max(abs(vGround.x) / 9.2, abs(vGround.z) / 6.9));
        float fres = 0.05 + 0.95 * pow(1.0 - max(0.0, dot(-eye, worldN)), 4.5);
        vec3 up = reflect(eye, worldN); up.y = abs(up.y);
        vec3 glow = textureLod(uSky, up, 1.5).rgb * fres * 1.5;
        // Look down into the glass: the abyss through it, and lights frozen at three depths.
        vec3 deep = refract(eye, worldN, 0.69);
        vec3 below = vec3(textureLod(uSky, refract(eye, worldN, 0.72), 2.6).r, textureLod(uSky, deep, 2.6).g, textureLod(uSky, refract(eye, worldN, 0.66), 2.6).b);
        glow += below * mix(0.14, 0.95, edgeway) * (0.7 + 0.6 * cutAt.a);
        vec2 slide = deep.xz / max(0.25, -deep.y);
        vec2 p1 = vGround.xz + slide * 0.55, p2 = vGround.xz + slide * 1.7, p3 = vGround.xz + slide * 3.6;
        float mist = fbm(p2 * 0.34 + vec2(uTime * 0.012, 0.0)), wisp = smoothstep(0.42, 0.8, mist);
        float ridge = smoothstep(0.06, 0.0, abs(fbm(p1 * 0.62 + 4.0 - uTime * 0.008) - 0.5));
        vec3 hue = mix(vec3(0.05, 0.22, 0.42), vec3(0.28, 0.1, 0.5), smoothstep(0.35, 0.65, fbm(p3 * 0.24 + 8.0)));
        glow += hue * (wisp * 0.32 + ridge * 0.1) * mix(0.24, 1.0, edgeway) * (1.0 + uSwell * 1.6);
        glow += (sunk(p1, 1.6, 0.6, 0.045) + sunk(p2, 1.25, 0.5, 0.04) * 0.8 + sunk(p3, 2.1, 0.45, 0.06) * 0.45) * mix(0.35, 1.0, edgeway) * (1.0 + uSwell);
        // Cell seams glow as if lit from inside.
        float seam = cutAt.z;
        glow += seam * mix(vec3(0.05, 0.13, 0.24), vec3(0.14, 0.2, 0.42), edgeway) * (0.55 + 0.9 * uSwell);
        float glint = max(0.0, dot(up, normalize(vec3(-0.3, 0.8, -0.52))));
        glow += (pow(glint, 900.0) * 0.14 + pow(glint, 60.0) * 0.035) * vec3(0.5, 0.7, 1.1) * (0.3 + edgeway);
        float ink = texture2D(uChartMap, guv).r;
        float halo = textureLod(uChartMap, guv, 3.4).r * 0.7 + textureLod(uChartMap, guv, 5.0).r;
        float side = smoothstep(-0.4, 0.4, vGround.z);
        vec3 light = mix(uTheirs, uMine, side) * (1.0 + 0.4 * uTurn * (side * 2.0 - 1.0));
        light = mix(light, vec3(1.0, 0.84, 0.62), 0.35 * uChart + 0.55 * smoothstep(2.6, 2.0, length(vGround.xz)));
        float run = 0.8 + 0.2 * sin(length(vGround.xz) * 1.5 - uTime * 0.9);
        vec3 wave = vec3(0.0);
        for (int i = 0; i < 4; i++) {
          float age = uTime - uPulse[i].z, d = distance(vGround.xz, uPulse[i].xy);
          wave += uPulseColor[i] * uPulse[i].w * exp(-pow((d - age * 10.0) * 0.85, 2.0)) * exp(-age * 1.3) * step(0.0, age);
        }
        glow += (light * uLine * run * (1.0 + uChart * 0.5) + wave * 2.4) * (ink * 1.3 + halo * halo * 1.7);
        glow += wave * (seam * 0.9 + 0.035 + 0.3 * wisp + 1.2 * length(tilt));
        totalEmissiveRadiance += glow * (1.0 - 0.55 * uEclipse);`);
  };
  const mesh = new Mesh(new ShapeGeometry(new Shape(OUTLINE.map((p) => new Vector2(p.x, -p.y)))).rotateX(-Math.PI / 2), material);
  mesh.receiveShadow = true;
  let next = 0;
  return {
    mesh, uniforms,
    pulse(x: number, z: number, color: Color, strength: number) {
      uniforms.uPulse.value[next].set(x, z, u.uTime.value, strength);
      uniforms.uPulseColor.value[next].copy(color);
      next = (next + 1) % 4;
    },
  };
}

/** Rough-cut body under a closed outline: rings that jitter, joined by flat triangles. */
function boulder(outline: Vector2[], rings: { y: number; scale: number; jitter: number; push: number }[], seed: number): BufferGeometry {
  const r = rng(seed), pos: number[] = [];
  // Extra points on long edges give the break more facets.
  const points: Vector2[] = [];
  outline.forEach((p, i) => {
    const q = outline[(i + 1) % outline.length], n = Math.max(1, Math.round(p.distanceTo(q) / 1.5));
    for (let k = 0; k < n; k++) points.push(p.clone().lerp(q, k / n));
  });
  const mid = points.reduce((a, p) => a.add(p), new Vector2()).multiplyScalar(1 / points.length);
  const loops = rings.map(({ y, scale, jitter, push }) => points.map((p) => {
    const d = p.clone().sub(mid), out = d.clone().normalize().multiplyScalar(push + r.range(-jitter, jitter));
    return V(mid.x + d.x * scale + out.x, y + r.range(-jitter, jitter) * (y === 0 ? 0 : 0.6), mid.y + d.y * scale + out.y);
  }));
  const tri = (...q: { x: number; y: number; z: number }[]) => q.forEach((p) => pos.push(p.x, p.y, p.z));
  for (let j = 0; j < loops.length - 1; j++) for (let i = 0; i < points.length; i++) {
    const k = (i + 1) % points.length, a = loops[j][i], b = loops[j][k], c = loops[j + 1][k], d = loops[j + 1][i];
    if ((i + j) % 2) { tri(a, c, b); tri(a, d, c); } else { tri(a, d, b); tri(b, d, c); }
  }
  const last = loops[loops.length - 1], foot = V(mid.x, rings[rings.length - 1].y - 0.8, mid.y);
  last.forEach((p, i) => tri(p, foot, last[(i + 1) % last.length]));
  const g = new BufferGeometry();
  g.setAttribute("position", new BufferAttribute(new Float32Array(pos), 3));
  g.computeVertexNormals();
  return g;
}

/** Slab, islets and the crystals that grow from the rim. Merged into one crystal mesh. */
export function buildSlab(): BufferGeometry {
  const r = rng(733), parts: BufferGeometry[] = [];
  parts.push(tinted(boulder(OUTLINE, [
    { y: 0, scale: 1, jitter: 0, push: 0 }, { y: -0.1, scale: 1, jitter: 0.03, push: 0.17 }, { y: -0.48, scale: 1, jitter: 0.11, push: 0.3 },
    { y: -1.15, scale: 0.97, jitter: 0.3, push: 0 }, { y: -2.6, scale: 0.74, jitter: 0.55, push: 0 }, { y: -4.8, scale: 0.36, jitter: 0.7, push: 0 },
  ], 41), "#141a3c", "#8fb2ff"));
  for (const k of [-1, 1]) for (const z of ISLES.z) {
    const ring = Array.from({ length: 9 }, (_, i) => {
      const a = (i / 9) * Math.PI * 2, d = ISLES.r * r.range(0.78, 1.02);
      return new Vector2(k * ISLES.x + Math.cos(a) * d * 0.82, z + Math.sin(a) * d);
    });
    const top = new ShapeGeometry(new Shape(ring.map((p) => new Vector2(p.x, -p.y)))).rotateX(-Math.PI / 2).translate(0, ISLES.y, 0).toNonIndexed();
    parts.push(tinted(top, "#4a62b8", "#4a62b8"));
    parts.push(tinted(boulder(ring, [
      { y: 0, scale: 1, jitter: 0, push: 0 }, { y: -0.12, scale: 1, jitter: 0.02, push: 0.06 }, { y: -0.5, scale: 0.86, jitter: 0.09, push: 0 }, { y: -1.2, scale: 0.42, jitter: 0.12, push: 0 },
    ], 60 + z * 7 + k).translate(0, ISLES.y, 0), "#27306a", "#9fc0ff"));
  }
  // Spikes that grew out of the break, thicker at the corners.
  const rim = grow(OUTLINE, 0.16);
  rim.forEach((a, i) => {
    const b = rim[(i + 1) % rim.length], len = a.distanceTo(b), n = Math.floor(len / 0.55);
    for (let k = 0; k < n; k++) {
      const p = a.clone().lerp(b, (k + r()) / n), bay = Math.abs(p.x) < 9.6 && p.y > -2.8 && p.y < 1.9, front = p.y > 6;
      const pad = Math.abs(Math.abs(p.x) - 10) < 0.5 && ((p.y > -5.6 && p.y < -3.6) || (p.y > 2.4 && p.y < 4.4));
      const h = r.range(0.14, 0.42) * (bay || front ? 0.5 : pad ? 0.8 : r() < 0.2 ? 2 : 1);
      const out = p.clone().normalize();
      const g = crystal(r, h * r.range(0.2, 0.32), h, 5).rotateX(out.y * r.range(0.3, 0.9)).rotateZ(-out.x * r.range(0.3, 0.9)).translate(p.x, -0.07, p.y);
      parts.push(tinted(g, "#5a78d8", r.pick([ICE, "#b8d8ff", VIOLET, "#c8f4ff"])));
    }
  });
  const g = mergeGeometries(parts)!;
  for (const p of parts) p.dispose();
  return g;
}

/** Silver frame that holds the glass, with a gem at every corner. */
export function buildSetting(s: Sculpt, glow: Halo[]) {
  const silver = "#69728f", dark = "#2b3048", light = "#a9b4d2";
  s.sweep(OUTLINE, [
    { out: -0.2, y: 0.004, color: dark, metal: 0.8, rough: 0.35 },
    { out: -0.17, y: 0.05, color: light, metal: 0.9, rough: 0.42, worn: true },
    { out: -0.15, y: 0.062, color: silver, metal: 0.9, rough: 0.45 },
    { out: -0.1, y: 0.062, color: "#10142a", metal: 0.5, rough: 0.3 },
    { out: -0.085, y: 0.045, color: "#10142a", glow: "#86b8ff", gain: 0.85, channel: 1 },
    { out: -0.055, y: 0.045, color: "#10142a", metal: 0.5, rough: 0.3 },
    { out: -0.04, y: 0.062, color: silver, metal: 0.9, rough: 0.45 },
    { out: 0.02, y: 0.062, color: light, metal: 0.9, rough: 0.42, worn: true },
    { out: 0.05, y: 0.04, color: silver, metal: 0.9, rough: 0.3 },
    { out: 0.07, y: -0.07, color: dark, metal: 0.8 },
    { out: 0.04, y: -0.09, color: dark },
  ]);
  const path = grow(OUTLINE, -0.07);
  path.forEach((p, i) => {
    const q = path[(i + 1) % path.length], n = Math.max(1, Math.round(p.distanceTo(q) / 1.1)), turn = -Math.atan2(q.y - p.y, q.x - p.x);
    s.add(turned([[0.15, 0], [0.17, 0.02], [0.16, 0.05], [0.115, 0.06], [0.1, 0.03]], 8), { at: [p.x, 0.045, p.y], color: silver, edge: light, metal: 0.9, rough: 0.25 });
    const c = p.y > 0 ? "#7fdcff" : "#b98aff";
    s.add(turned([[0.11, 0], [0.1, 0.035], [0.05, 0.065], [0, 0.07]], 6), { at: [p.x, 0.07, p.y], color: "#223", glow: c, gain: 1.15, channel: 1, metal: 0.1, rough: 0.1 });
    glow.push({ at: V(p.x, 0.16, p.y), color: new Color(c).multiplyScalar(0.22), size: 0.7, channel: 1 });
    for (let k = 1; k < n; k++) {
      const m = p.clone().lerp(q, k / n);
      s.add(turned([[0, 0.02], [0.05, 0.02], [0.055, 0.005], [0.06, 0]].reverse() as [number, number][], 4), { at: [m.x, 0.058, m.y], turn: [0, turn, 0], scale: [1.7, 1, 1], color: light, metal: 0.9, rough: 0.2 });
    }
  });
}
