// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  BufferAttribute, BufferGeometry, Color, GLSL3, InstancedBufferAttribute, Matrix4, Quaternion, ShaderMaterial, UnsignedByteType,
  Vector3, WebGLRenderTarget, type CubeTexture, type InstancedMesh, type Mesh, type Object3D, type WebGLRenderer,
} from "three";
import { FullScreenQuad } from "three/addons/postprocessing/Pass.js";
import type { Battlefield } from "@lumen/contracts";
import type { Recipe } from "../page";

// In the order in which the web version builds them. A material keeps the first name it gets.
const ORDER: [string, string?][] = [
  ["Sky", "sky"], ["Stars", "stars"], ["DarkStar", "dark_star"], ["Aurora", "aurora"], ["Constellations", "constellations"],
  ["Giants", "crystal"], ["Orbit"], ["Shards"], ["Comet", "metal"],
  ["Violet"], ["VioletFoot"], ["Blue"], ["BlueFoot"], ["Rose"], ["Fork0"], ["Fork1"], ["Fork2"], ["Fork3"], ["Fork4"],
  ["Ring0"], ["Ring1"], ["Ring2"], ["Sun"], ["Hole", "black_hole"], ["Motes"],
  ["Slab", "hull"], ["Table", "table"], ["Setting"], ["Halos", "halos"], ["Particles", "particles"],
];
const HUES = ["#8fe9ff", "#6fb8ff", "#a878ff", "#7fd8f0", "#ff7fc8", "#9a8cff"].map((c) => new Color(c));
const FORKS = [0, 1, 2, 3, 4];

// After export.mjs and link.mjs: import chart.png and cut.png without loss (compress/mode=0), nebula.webp as a
// cubemap of 2x3 tiles, run instances.gd on models/crystals.glb with Giants=_TONE Orbit=_TONE, then delete that GLB.
export default {
  prepare(made) {
    const list: Mesh[] = [];
    made.group.traverse((o) => { if ((o as Mesh).geometry) list.push(o as Mesh); });
    const visible = list.filter((m) => (m.material as { visible: boolean }).visible);
    const find = (name: string) => visible[ORDER.findIndex(([n]) => n === name)];
    spreadQuads(find("Stars"), (g, i) => [...four(g, "aLook", i), i]);
    spreadQuads(find("Constellations"), (g, i) => { const to = four(g, "aTo", i); return [to[0], to[1], to[2], four(g, "aAt", i)[3], to[3]]; });
    spreadQuads(find("Halos"), (g, i) => { const c = four(g, "aColor", i); return [c[0], c[1], c[2], c[3], four(g, "aAt", i)[3]]; });
    for (const m of visible) facets(m.geometry);
    readRing(made as Battlefield, find("Giants") as InstancedMesh, find("Orbit") as InstancedMesh);
    for (const name of ["Shards", "Motes"]) { const m = find(name) as InstancedMesh; for (let i = 0; i < m.count; i++) m.setMatrixAt(i, new Matrix4()); }
    // The scripts turn these from rest.
    for (const name of ["Ring0", "Ring1", "Ring2"]) { const m = find(name); m.rotation.y = 0; m.parent!.rotation.y = 0; }
  },
  name(_root: Object3D, drawables: Mesh[]) {
    if (drawables.length !== ORDER.length) throw new Error(`Expected ${ORDER.length} meshes, found ${drawables.length}. Update recipes/meridian.ts.`);
    drawables.forEach((d, i) => {
      const [name, material] = ORDER[i];
      d.name = name;
      if (material && !Array.isArray(d.material)) d.material.name = material;
    });
    const at = (name: string) => drawables.find((d) => d.name === name)!;
    for (const i of [0, 1, 2]) at("Ring" + i).parent!.name = "Frame" + i;
    at("Sun").parent!.name = "Orrery";
  },
  order: ["corner", "cut", "extra", "glow", "surf"],
  models: [
    { file: "models/sky", nodes: ["Stars", "Aurora", "Constellations"] },
    { file: "models/crystals", nodes: ["Giants", "Orbit", "Shards", "Motes"] },
    { file: "models/table", nodes: ["Slab", "Table", "Setting", "Halos"] },
    { file: "models/violet", nodes: ["Violet", "VioletFoot"], centre: true },
    { file: "models/blue", nodes: ["Blue", "BlueFoot"], centre: true },
    { file: "models/rose", nodes: ["Rose"], centre: true },
    ...FORKS.map((i) => ({ file: "models/fork" + i, nodes: ["Fork" + i], centre: true })),
    { file: "models/orrery", nodes: ["Orrery"], centre: true },
    { file: "models/comet", nodes: ["Comet"], centre: true },
  ],
  pictures(found, uniforms) {
    const u = uniforms("table");
    return [
      { file: "textures/environment", texture: found.get("environment")! },
      { file: "textures/nebula", texture: unfold(u.uSky.value), format: "webp", quality: 0.98 },
      { file: "textures/chart", texture: u.uChartMap.value, channels: 1 },
      { file: "textures/cut", texture: u.uCut.value },
    ];
  },
} satisfies Recipe;

const four = (g: BufferGeometry, name: string, i: number) => {
  const a = g.attributes[name] ?? g.attributes.aFrom;
  return Array.from({ length: a.itemSize }, (_, k) => a.getComponent(i, k));
};
const drawn = (g: BufferGeometry) => (g as BufferGeometry & { instanceCount: number }).instanceCount;

/** Instanced quads become one plain mesh: every vertex sits at the centre, `corner` says where it goes. */
function spreadQuads(mesh: Mesh, extra: (g: BufferGeometry, i: number) => number[]) {
  const from = mesh.geometry as BufferGeometry, count = drawn(from), at: number[] = [], corner: number[] = [], more: number[] = [], index: number[] = [];
  let size = 0;
  for (let i = 0; i < count; i++) {
    const [x, y, z] = four(from, "aAt", i), values = extra(from, i);
    size = values.length;
    for (const [u, v] of [[0, 1], [1, 1], [0, 0], [1, 0]]) { at.push(x, y, z); corner.push(u, v); more.push(...values); }
    index.push(...[0, 2, 1, 2, 3, 1].map((k) => i * 4 + k));
  }
  const g = new BufferGeometry();
  g.setAttribute("position", new BufferAttribute(new Float32Array(at), 3));
  g.setAttribute("corner", new BufferAttribute(new Float32Array(corner), 2));
  g.setAttribute("extra", new BufferAttribute(new Float32Array(more), size));
  g.setIndex(index);
  mesh.geometry = g;
}

/** Crystals: distance to the edges, then the exact normal. Eight bits would send some facets to another refraction. */
function facets(g: BufferGeometry) {
  const { aRim, normal } = g.attributes;
  if (!aRim) return;
  const cut = new Float32Array(normal.count * 6);
  for (let i = 0; i < normal.count; i++) cut.set([aRim.getX(i), aRim.getY(i), aRim.getZ(i), normal.getX(i), normal.getY(i), normal.getZ(i)], i * 6);
  g.setAttribute("cut", new BufferAttribute(cut, 6));
  // Glow and cracks are parameters of the instance in Godot, not an entry in a list.
  g.deleteAttribute("aRim");
  g.deleteAttribute("aId");
}

/**
 * The crystals of the ring keep their orbits to themselves, so they are read from the motion.
 * Giants: tone = color, phase. Orbit: tone = hue, turns per second, speed on the orbit, phase, and the
 * long axis of the rest pose is the axis of rotation.
 */
function readRing(field: Battlefield, giants: InstancedMesh, orbit: InstancedMesh) {
  const pose = (m: InstancedMesh, dt: number, t: number) => {
    field.update(dt, t);
    return Array.from({ length: m.count }, (_, i) => {
      const M = new Matrix4(), p = new Vector3(), q = new Quaternion(), s = new Vector3();
      m.getMatrixAt(i, M);
      M.decompose(p, q, s);
      return { p, q, s };
    });
  };
  const c = new Color(), tone = (m: InstancedMesh, fill: (i: number) => number[]) =>
    m.geometry.setAttribute("tone", new InstancedBufferAttribute(new Float32Array(Array.from({ length: m.count }, (_, i) => fill(i)).flat()), 4));
  const quarter = Math.PI / 2 / 0.3, a = pose(giants, 0, 0), b = pose(giants, 0, quarter), d = pose(giants, 0, quarter * 2);
  const phases = a.map((_, i) => Math.atan2(a[i].p.y - d[i].p.y, 2 * b[i].p.y - a[i].p.y - d[i].p.y));
  const still = pose(orbit, 0, 0), spun = pose(orbit, 0, 1), moved = pose(orbit, 10, 0), angle = (p: Vector3) => Math.atan2(p.x, -(p.z + 1) / 0.9);
  tone(giants, (i) => { giants.getColorAt(i, c); return [c.r, c.g, c.b, phases[i]]; });
  a.forEach(({ p, q, s }, i) => giants.setMatrixAt(i, new Matrix4().compose(p.setY((p.y + d[i].p.y) / 2), q, s)));
  const spins = still.map(({ q }, i) => {
    const step = spun[i].q.clone().multiply(q.clone().invert());
    if (step.w < 0) step.set(-step.x, -step.y, -step.z, -step.w);
    const axis = new Vector3(step.x, step.y, step.z).normalize(), rate = 2 * Math.acos(Math.min(1, step.w));
    return { axis, rate, phase: 2 * Math.atan2(new Vector3(q.x, q.y, q.z).dot(axis), q.w) };
  });
  tone(orbit, (i) => {
    orbit.getColorAt(i, c);
    const hue = HUES.reduce((best, h, k) => (off(h, c) < off(HUES[best], c) ? k : best), 0), turn = angle(moved[i].p) - angle(still[i].p);
    return [hue, spins[i].rate, Math.atan2(Math.sin(turn), Math.cos(turn)) / 10, spins[i].phase];
  });
  still.forEach(({ p, s }, i) => {
    p.y -= Math.sin(spins[i].phase) * 0.25;
    orbit.setMatrixAt(i, new Matrix4().compose(p, new Quaternion().setFromUnitVectors(new Vector3(0, 1, 0), spins[i].axis), s));
  });
}
const off = (a: Color, b: Color) => Math.abs(a.r - b.r) + Math.abs(a.g - b.g) + Math.abs(a.b - b.b);

/** The nebula as six faces in two columns, for Godot's cubemap import. Eleven stops of light, stored as a logarithm. */
function unfold(cube: CubeTexture) {
  const { renderer } = (window as unknown as { lab: { stage: { renderer: WebGLRenderer } } }).lab.stage, size = 1024;
  const target = new WebGLRenderTarget(size * 2, size * 3, { type: UnsignedByteType, depthBuffer: false });
  const quad = new FullScreenQuad(new ShaderMaterial({
    glslVersion: GLSL3, depthTest: false, depthWrite: false, toneMapped: false, uniforms: { map: { value: cube } },
    vertexShader: "out vec2 at; void main() { at = uv * vec2(2.0, 3.0); gl_Position = vec4(position.xy, 0.0, 1.0); }",
    fragmentShader: `precision highp float; in vec2 at; out vec4 color; uniform highp samplerCube map;
      void main() {
        vec2 p = fract(at) * 2.0 - 1.0; int face = int(at.x) + 2 * int(at.y);
        vec3 d = face == 0 ? vec3(1.0, -p.y, -p.x) : face == 1 ? vec3(-1.0, -p.y, p.x) : face == 2 ? vec3(p.x, 1.0, p.y)
          : face == 3 ? vec3(p.x, -1.0, -p.y) : face == 4 ? vec3(p.x, -p.y, 1.0) : vec3(-p.x, -p.y, -1.0);
        color = vec4(clamp(log2(max(textureLod(map, d, 0.0).rgb, 1e-5) / 0.002) / 11.0, 0.0, 1.0), 1.0);
      }`,
  }));
  const before = renderer.getRenderTarget();
  renderer.setRenderTarget(target);
  quad.render(renderer);
  renderer.setRenderTarget(before);
  quad.dispose();
  return target.texture;
}
