// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  Color, CylinderGeometry, DoubleSide, Group, InstancedMesh, Matrix4, Mesh, MeshBasicMaterial, MeshStandardMaterial,
  PlaneGeometry, PointLight, SphereGeometry, Vector3, type IUniform, type Texture,
} from "three";
import { Leaves, rosette, Sculpt, sprout, turned, worn, type LeafStyle } from "./kit/geo";
import { GLSL_NOISE } from "./kit/bake";
import { foliage } from "./kit/material";
import { Body, Pendulum, Spring } from "./kit/physics";
import { clamp01, ease, rng } from "./kit/random";
import type { Water } from "./kit/scene";
import type { World } from "./kit/world";
import { CARVE } from "./table";
import { WATER } from "./scenery";

const V = (x: number, y: number, z: number) => new Vector3(x, y, z);
export const GOLD = new Color(1.0, 0.62, 0.18), JADE = new Color(0.25, 1.0, 0.62);
const PETALS = [new Color(0.95, 0.16, 0.16), new Color(1.0, 0.33, 0.14), new Color(0.95, 0.42, 0.30)];
const LIMESTONE = [new Color(0.36, 0.29, 0.19), new Color(0.24, 0.19, 0.12), new Color(0.44, 0.36, 0.24)];

export interface Shared {
  stone: MeshStandardMaterial;
  env: Texture;
  water: Water;
  /** Light that answers the props on the left. */
  light: PointLight;
  /** Table light: seconds of wakefulness left and the last pulse. */
  table: { uWake: IUniform<number>; uPulse: IUniform<number>; uPulseAt: IUniform<Vector3>; uPulseColor: IUniform<Color> };
  pulse(at: Vector3, color: Color, strength?: number): void;
}

/** Five runes. Waking them all wakes the sun disc. */
export function runes(w: World, s: Shared) {
  const spots = [-3.15, -2.22, -1.28, -0.34, 0.6], x = -9.66, stones = new Sculpt();
  spots.forEach((z, i) => {
    stones.add(worn(0.72, 1.5, 0.76, { r: 0.09, seed: 500 + i, chip: 0.7, seg: 2 }), { at: [x, -0.62 + Math.sin(i * 2.2) * 0.04, z], rot: [0.05 * Math.sin(i * 3), 0.1 * Math.sin(i * 5), -0.10], color: 0xa68f66, moss: 0.4, ground: [-1.3, -0.1] });
  });
  w.mesh(stones.build(), s.stone);
  const level = spots.map(() => ({ value: 0 })), until = spots.map(() => -1);
  const faces = new PlaneGeometry(0.5, 0.5).rotateX(-Math.PI / 2);
  w.keep(faces);
  let solved = false;
  const wake = (i: number) => {
    const at = V(x, 0.2, spots[i]);
    w.tween(0.5, (k) => { level[i].value = until[i] < 0 ? 0 : 1 + 3 * (1 - k); });
    w.glows.level(halos[i], 1);
    w.burst.emit("glow", at, { count: 18, dir: V(0, 1, 0), spread: 0.7, speed: [0.3, 1.5], size: [0.03, 0.08], life: [0.7, 1.6], color: GOLD.clone().multiplyScalar(2.2), gravity: -0.5 });
    w.burst.emit("ring", at, { count: 1, speed: [0, 0], size: [0.3, 0.3], life: [0.7, 0.7], grow: 2.4, color: GOLD.clone().multiplyScalar(1.6), from: 0 });
  };
  const sleep = (i: number) => { until[i] = -1; const from = level[i].value; w.tween(1.2, (k) => { level[i].value = from * (1 - k); w.glows.level(halos[i], 1 - k); }); };
  const halos = spots.map((z) => { const h = w.glows.add("halo", V(x, 0.28, z), 0.75, GOLD.clone().multiplyScalar(0.55)); w.glows.level(h, 0); return h; });
  spots.forEach((z, i) => {
    const m = runeMaterial(w, i, level[i]);
    const face = new Mesh(faces, m);
    face.position.set(x, 0.155 + Math.sin(i * 2.2) * 0.04, z);
    face.rotation.z = -0.10;
    face.renderOrder = 1;
    w.group.add(face);
    w.prop("Sun rune", [x, 0, z], [0.45, 0.5, 0.44], () => {
      w.sfx("prop.stone", face.position, { pitch: 1 + i * 0.12 });
      w.burst.emit("smoke", V(x, 0.15, z), { count: 5, speed: [0.2, 0.6], size: [0.12, 0.25], life: [0.6, 1.1], color: LIMESTONE[0], alpha: 0.5, grow: 1 });
      if (solved) { wake(i); return; }
      until[i] = w.t + 16;
      wake(i);
      // A lit rune nudges its neighbours, which hints at the pattern.
      for (const n of [i - 1, i + 1]) if (until[n] === -1) w.after(0.22, () => { if (until[n] < 0) w.tween(0.7, (k) => { if (until[n] < 0) level[n].value = Math.sin(k * Math.PI) * 0.5; }); });
      if (until.every((u) => u > 0)) { solved = true; w.after(0.7, secret); }
    });
  });
  const secret = () => {
    for (let i = 0; i < 5; i++) w.after(i * 0.13, () => { wake(i); w.sfx("prop.crystal", V(x, 0, 0), { pitch: 1 + i * 0.125, gain: 0.8 }); });
    w.after(0.8, () => {
      s.table.uWake.value = 1;
      w.sfx("prop.bell", V(0, 0, 0), { pitch: 0.8 });
      w.ctx.flash(0.35, new Color(1, 0.8, 0.45));
      w.ctx.shake(0.22);
      s.pulse(V(0, 0.4, 0), GOLD.clone().multiplyScalar(1.6), 1);
      w.surge = 1;
      w.gust = Math.max(w.gust, 0.8);
      for (let i = 0; i < 10; i++) {
        const a = (i / 10) * 6.283;
        w.burst.emit("petal", V(Math.cos(a) * 4.9, 0.1, Math.sin(a) * 4.6), { count: 7, dir: V(0, 1, 0), spread: 0.35, speed: [3, 5.5], size: [0.07, 0.12], life: [2.5, 4.5], color: [new Color(1.6, 0.95, 0.25), new Color(1.3, 0.6, 0.14)], floor: 0.02 });
        w.burst.emit("glow", V(Math.cos(a) * 3.3, 0.1, Math.sin(a) * 3.3), { count: 6, dir: V(0, 1, 0), spread: 0.4, speed: [1, 3], size: [0.04, 0.1], life: [1.4, 2.8], color: GOLD.clone().multiplyScalar(3), gravity: -0.3 });
      }
      idolWake?.(9);
    });
    w.after(12, () => { w.tween(3, (k) => { s.table.uWake.value = 1 - k; }); for (let i = 0; i < 5; i++) sleep(i); w.after(2, () => { solved = false; }); });
  };
  let idolWake: ((seconds: number) => void) | undefined;
  w.each(() => { if (!solved) for (let i = 0; i < 5; i++) if (until[i] > 0 && w.t > until[i]) sleep(i); });
  return { onSecret(fn: (seconds: number) => void) { idolWake = fn; }, flicker() { for (let i = 0; i < 5; i++) if (until[i] < 0) w.after(i * 0.08, () => w.tween(0.8, (k) => { if (until[i] < 0) level[i].value = Math.sin(k * Math.PI) * 0.8; })); } };
}

function runeMaterial(w: World, seed: number, level: IUniform<number>) {
  return w.keep(new MeshStandardMaterialGlyph(seed, level));
}
/** A glyph cut into the stone that fills with light. */
class MeshStandardMaterialGlyph extends MeshStandardMaterial {
  constructor(seed: number, level: IUniform<number>) {
    super({ transparent: true, roughness: 0.9, color: 0x1a120a, polygonOffset: true, polygonOffsetFactor: -2 });
    this.onBeforeCompile = (s) => {
      Object.assign(s.uniforms, { uSeed: { value: seed * 5 + 4 }, uLevel: level });
      s.vertexShader = s.vertexShader.replace("#include <common>", "#include <common>\nvarying vec2 vP;").replace("#include <begin_vertex>", "#include <begin_vertex>\nvP = uv;");
      s.fragmentShader = s.fragmentShader.replace("#include <common>", "#include <common>\nvarying vec2 vP; uniform float uSeed, uLevel;\n" + GLSL_NOISE + CARVE.slice(CARVE.indexOf("const int KEY"), CARVE.indexOf("float ringLine")))
        .replace("#include <color_fragment>", /* glsl */ `
          vec2 q = (vP - 0.5) * 2.0; float ring = line(length(q) - 0.88, 0.09);
          float g = max(glyph((q / 0.62) * 0.5 + 0.5, uSeed), ring);
          diffuseColor.a = g * 0.85;`)
        .replace("#include <emissivemap_fragment>", "totalEmissiveRadiance += vec3(1.0, 0.55, 0.14) * uLevel * 2.2 * g;");
    };
    this.customProgramCacheKey = () => "rune";
  }
}

/** A guardian head that wakes, looks about and dozes off. */
export function idol(w: World, s: Shared) {
  const head = new Group();
  head.position.set(-11.0, -0.2, -5.75);
  head.rotation.set(-0.72, 0.5, 0.12);
  head.scale.setScalar(0.98);
  w.group.add(head);
  const g = new Sculpt(), c = 0xa08a62;
  g.add(worn(1.5, 1.55, 1.05, { r: 0.2, seed: 41, seg: 3, chip: 0.5 }), { at: [0, 0.8, 0], color: c, moss: 0.35, ground: [0, 0.5] });
  // Headdress: stepped crest with feather slabs.
  g.add(worn(1.75, 0.3, 1.15, { r: 0.07, seed: 42, seg: 2 }), { at: [0, 1.5, 0.02], color: 0xb39c70, moss: 0.4 });
  g.add(worn(1.2, 0.22, 0.9, { r: 0.06, seed: 43 }), { at: [0, 1.74, 0], color: c, moss: 0.5 });
  for (let i = -3; i <= 3; i++) g.add(worn(0.25, 0.62 - Math.abs(i) * 0.06, 0.12, { r: 0.05, seed: 50 + i }), { at: [i * 0.24, 1.95 - Math.abs(i) * 0.05, -0.12], rot: [0, 0, -i * 0.13], color: i % 2 ? 0x4f7a5e : 0x9c5a38, moss: 0.35 });
  g.add(turned([[0.001, 0.05], [0.09, 0.04], [0.12, 0]], 6), { at: [0, 1.5, 0.6], rot: [Math.PI / 2, 0, 0], color: 0xe0a040, metal: 1 });
  // Brow, nose, cheeks, lips.
  for (const x of [-1, 1]) {
    g.add(worn(0.62, 0.17, 0.3, { r: 0.07, seed: 60 + x }), { at: [x * 0.36, 1.2, 0.52], rot: [0, 0, x * 0.16], color: 0xb39c70, moss: 0.35 });
    g.add(worn(0.34, 0.34, 0.2, { r: 0.09, seed: 62 + x }), { at: [x * 0.45, 0.55, 0.5], color: 0xab9468, moss: 0.2 });
    g.add(worn(0.3, 0.75, 0.5, { r: 0.1, seed: 64 + x }), { at: [x * 0.86, 0.78, 0.05], color: 0xab9468, moss: 0.3 });
    g.add(turned([[0.001, 0.08], [0.09, 0.07], [0.17, 0.05], [0.19, 0], [0.19, -0.04]], 14), { at: [x * 0.9, 0.42, 0.34], rot: [Math.PI / 2, 0, 0], color: 0xd99a3c, metal: 1 });
    // Deep sockets.
    g.add(turned([[0.001, 0], [0.25, 0]], 18), { at: [x * 0.36, 0.94, 0.545], rot: [Math.PI / 2, 0, 0], color: 0x120c07 });
  }
  g.add(worn(0.3, 0.62, 0.34, { r: 0.09, seed: 70 }), { at: [0, 0.86, 0.6], color: 0xb39c70 });
  g.add(worn(0.46, 0.2, 0.34, { r: 0.09, seed: 71 }), { at: [0, 0.62, 0.62], color: 0xb39c70 });
  g.add(worn(0.78, 0.12, 0.24, { r: 0.05, seed: 72 }), { at: [0, 0.36, 0.54], color: 0xab9468 });
  g.add(worn(0.66, 0.05, 0.2, { r: 0.02, seed: 73 }), { at: [0, 0.28, 0.5], color: 0x1c140c });
  w.mesh(g.build(), s.stone, { parent: head });
  const jaw = new Group();
  head.add(jaw);
  w.mesh(new Sculpt().add(worn(0.84, 0.24, 0.3, { r: 0.08, seed: 74 }), { at: [0, 0.16, 0.53], color: 0xb39c70, moss: 0.3 }).build(), s.stone, { parent: jaw });
  const eyeMaterial = w.keep(new MeshStandardMaterial({ color: 0x06140e, roughness: 0.15, envMap: s.env, emissive: JADE, emissiveIntensity: 0 }));
  const eye = w.keep(new SphereGeometry(0.2, 18, 12)), pupil = w.keep(new SphereGeometry(0.07, 10, 8)), dark = w.keep(new MeshBasicMaterial({ color: 0x020806 }));
  const lidGeometry = w.keep(new Sculpt().add(new SphereGeometry(0.232, 20, 10, 0, Math.PI * 2, 0, Math.PI / 2), { color: 0xb39c70, moss: 0.15 }).build());
  const lids: Mesh[][] = [], eyes: Group[] = [];
  for (const x of [-0.36, 0.36]) {
    const e = new Group();
    e.position.set(x, 0.94, 0.5);
    const ball = new Group();
    ball.add(new Mesh(eye, eyeMaterial));
    const p = new Mesh(pupil, dark);
    p.position.z = 0.155; p.scale.set(0.7, 1.5, 0.8);
    ball.add(p);
    const upper = new Mesh(lidGeometry, s.stone), lower = new Mesh(lidGeometry, s.stone);
    for (const l of [upper, lower]) { l.castShadow = true; l.receiveShadow = true; }
    e.add(ball, upper, lower);
    head.add(e);
    eyes.push(ball);
    lids.push([upper, lower]);
  }
  const glow = w.glows.add("halo", V(-10.6, 1.0, -5.1), 1.3, JADE.clone().multiplyScalar(0.22));
  const open = new Spring(0, 0, 90, 13), chin = new Spring(0, 0, 220, 15);
  let sleepAt = -1, look = 0, lookTo = 0, nextLook = 0;
  const wake = (seconds: number) => {
    if (open.target === 0) {
      w.sfx("prop.stone", head.position, { pitch: 0.55, gain: 1.1 });
      w.after(0.25, () => w.sfx("prop.crystal", head.position, { pitch: 0.6, gain: 0.7 }));
      w.burst.emit("smoke", V(-10.8, 1.2, -5.4), { count: 14, dir: V(0.3, -0.3, 0.8), spread: 0.8, speed: [0.3, 1], size: [0.12, 0.3], life: [0.8, 1.7], color: LIMESTONE[0], alpha: 0.6, grow: 1.2 });
      w.burst.emit("chip", V(-10.8, 1.3, -5.4), { count: 14, dir: V(0.3, 0.3, 0.8), spread: 0.8, speed: [0.5, 1.8], size: [0.02, 0.06], life: [0.9, 1.8], color: LIMESTONE, gravity: 8, floor: -0.3, bounce: 0.4 });
    }
    open.target = 1;
    sleepAt = w.t + seconds;
  };
  w.each((dt, t) => {
    if (sleepAt > 0 && t > sleepAt) { sleepAt = -1; open.target = 0; w.sfx("prop.stone", head.position, { pitch: 0.7, gain: 0.5 }); }
    const k = clamp01(open.step(dt)), blink = open.target > 0 && Math.sin(t * 1.9) > 0.985 ? 0.6 : 0;
    if (t > nextLook) { nextLook = t + 1.4; lookTo = Math.sin(t * 7.7) * 0.5; }
    look += (lookTo - look) * Math.min(1, dt * 6);
    for (const e of eyes) e.rotation.set(0.12, look * k, 0);
    for (const [up, low] of lids) { up.rotation.x = 1.3 - Math.max(0, k - blink) * 1.75; low.rotation.x = Math.PI - 0.27 + (k - blink) * 0.75; }
    eyeMaterial.emissiveIntensity = k * (1.25 + 0.3 * Math.sin(t * 3) + w.surge * 2);
    w.glows.level(glow, k * 0.9);
    s.light.userData.idol = k;
    jaw.position.y = -chin.step(dt) * 0.12;
  });
  w.prop("Stone guardian", [-11.05, 0.7, -5.85], [1.05, 1.05, 0.9], () => {
    if (open.target > 0) {
      // Already awake: it grumbles and coughs out moths of light.
      chin.v += 9;
      w.sfx("prop.stone", head.position, { pitch: 0.42 });
      w.ctx.shake(0.12);
      w.burst.emit("glow", V(-10.75, 0.25, -5.25), { count: 26, dir: V(0.45, 0.35, 0.9), spread: 0.4, speed: [1.2, 3.4], size: [0.03, 0.07], life: [1, 2.2], color: JADE.clone().multiplyScalar(2.6), gravity: -0.2, drag: 1.4 });
      sleepAt = w.t + 7;
    } else wake(7);
  });
  return { wake, startle() { if (open.target > 0) sleepAt = Math.max(sleepAt, w.t + 3); else wake(3); } };
}

/** A bud as big as a shield. It bursts, then grows back. */
export function flower(w: World, s: Shared, leaf: ReturnType<typeof foliage>) {
  const at = V(-10.72, -0.42, -3.75 + 0.55), n = 21, style: LeafStyle = {
    length: 0.82, width: 0.52, belly: 0.62, droop: 0.65, fold: 0.22, segments: 5, base: new Color(0.62, 0.20, 0.03), tip: new Color(0.74, 0.035, 0.06), vein: new Color(0.92, 0.22, 0.06),
  };
  const petal = new Leaves().leaf(style, new Matrix4(), 0.4).build();
  const mesh = new InstancedMesh(petal, leaf.material, n);
  mesh.customDepthMaterial = leaf.depth;
  mesh.castShadow = true;
  mesh.frustumCulled = false;
  w.keep(petal);
  w.keep(mesh);
  w.group.add(mesh);
  const base = rosette({ length: 1.0, width: 0.5, belly: 0.4, droop: 0.9, fold: 0.25, segments: 5, base: new Color(0.02, 0.06, 0.015), tip: new Color(0.07, 0.16, 0.03), vein: new Color(0.2, 0.3, 0.07) }, 8, 9, { pitch: [0.1, 0.5] });
  const calyx = w.mesh(base.build(), leaf.material);
  calyx.customDepthMaterial = leaf.depth;
  calyx.position.copy(at).y -= 0.08;
  const heart = new Sculpt();
  heart.add(turned([[0.001, 0.2], [0.09, 0.19], [0.15, 0.12], [0.17, 0.02], [0.12, -0.1]], 14), { color: 0xd88a1c });
  for (let i = 0; i < 26; i++) { const a = i * 2.39996, q = Math.sqrt(i / 26) * 0.17; heart.add(new SphereGeometry(0.02, 5, 4), { at: [Math.cos(a) * q, 0.27 - q * 0.5, Math.sin(a) * q], color: 0xffc040, glow: 0.8 }); }
  heart.add(new CylinderGeometry(0.06, 0.09, 1.2, 8), { at: [0, -0.62, 0], color: 0x4a6a24 });
  const core = w.mesh(heart.build(), s.stone);
  core.position.copy(at);
  const open = new Spring(0.72, 0.72, 55, 7), size = new Spring(1, 1, 60, 8), m = new Matrix4();
  let bare = false, sway = 0;
  const burstOpen = () => {
    bare = true;
    size.x = 0; size.target = 0; size.v = 0;
    w.sfx("prop.petal", at);
    w.burst.emit("petal", at.clone().setY(at.y + 0.3), { count: 46, dir: V(0.35, 1, 0.15), spread: 0.75, speed: [2.2, 5.2], size: [0.08, 0.16], life: [2.2, 4.2], color: PETALS, floor: 0.02, gravity: 1.5 });
    w.burst.emit("glow", at.clone().setY(at.y + 0.3), { count: 34, dir: V(0, 1, 0), spread: 0.8, speed: [0.6, 2.6], size: [0.02, 0.06], life: [1.2, 3], color: new Color(2.6, 1.7, 0.5), gravity: -0.25 });
    w.after(3.2, () => { bare = false; open.x = 0; open.target = 0; size.target = 1; w.after(1.5, () => { open.target = 0.72; w.sfx("prop.petal", at, { pitch: 1.4, gain: 0.5 }); }); });
  };
  w.prop("Sunpetal bloom", [at.x, at.y + 0.15, at.z], 0.72, () => {
    if (bare) { open.v += 3; w.burst.emit("glow", at.clone().setY(at.y + 0.3), { count: 8, dir: V(0, 1, 0), spread: 0.8, speed: [0.5, 1.5], size: [0.02, 0.05], life: [0.8, 1.6], color: new Color(2.4, 1.5, 0.4) }); return; }
    open.target = 0.05;
    w.sfx("prop.petal", at, { pitch: 1.3, gain: 0.5 });
    w.after(0.28, burstOpen);
  });
  w.each((dt, t) => {
    const k = open.step(dt) + 0.03 * Math.sin(t * 0.8) + w.gust * 0.1, q = Math.max(0.0001, size.step(dt));
    sway = Math.sin(t * 0.7) * 0.04;
    for (let i = 0; i < n; i++) {
      const layer = i / n, yaw = i * 2.39996 + sway;
      const pitch = Math.PI / 2 * (0.98 - k * (1.02 - layer * 0.78));
      mesh.setMatrixAt(i, m.copy(sprout([at.x + Math.sin(yaw) * 0.09 * q, at.y + 0.02, at.z + Math.cos(yaw) * 0.09 * q], yaw, pitch, 0, q * (1.02 - layer * 0.42))));
    }
    mesh.instanceMatrix.needsUpdate = true;
  });
  return { burst() { if (!bare) burstOpen(); }, flutter() { open.v += 1.6; } };
}

/** The sun gong: a heavy swing, a visible wave and a long note. */
export function gong(w: World, s: Shared) {
  const base = V(10.85, -0.05, -6.0), frame = new Sculpt(), wood = 0x6b3f22;
  for (const x of [-1, 1]) {
    frame.add(worn(0.17, 1.5, 0.2, { r: 0.05, seed: 80 + x, chip: 0.2 }), { at: [x * 0.86, 0.66, 0], rot: [0, 0, x * -0.05], color: wood });
    frame.add(worn(0.36, 0.2, 0.62, { r: 0.06, seed: 82 + x }), { at: [x * 0.9, 0.05, 0], color: 0xa08a62, moss: 0.3 });
    frame.add(turned([[0.001, 0.16], [0.07, 0.12], [0.1, 0.05], [0.07, 0]], 8), { at: [x * 0.82, 1.42, 0], color: 0xe0a040, metal: 1 });
  }
  frame.add(worn(2.15, 0.17, 0.22, { r: 0.05, seed: 85, chip: 0.2 }), { at: [0, 1.32, 0], color: wood });
  for (const x of [-0.42, 0.42]) frame.add(new CylinderGeometry(0.05, 0.05, 0.25, 8), { at: [x, 1.32, 0], rot: [Math.PI / 2, 0, 0], color: 0xc93f22 });
  const stand = w.mesh(frame.build(), s.stone);
  stand.position.copy(base);
  stand.rotation.y = -0.38;
  const hang = new Group();
  hang.position.set(0, 1.25, 0);
  stand.add(hang);
  const d = new Sculpt(), bronze = new Color(1.0, 0.60, 0.24);
  d.add(turned([[0.001, 0.13], [0.09, 0.125], [0.15, 0.08], [0.17, 0.045], [0.29, 0.04], [0.31, 0.06], [0.34, 0.04], [0.47, 0.03], [0.50, 0.055], [0.53, 0.03], [0.60, 0.02], [0.64, -0.03], [0.62, -0.09], [0.58, -0.05], [0.001, -0.03]], 48), { at: [0, -0.72, 0], rot: [Math.PI / 2, 0, 0], color: bronze, metal: 1, vary: 0.3 });
  for (let i = 0; i < 16; i++) { const a = (i / 16) * 6.283; d.add(turned([[0.001, 0.05], [0.028, 0], [0.03, -0.02]], 4), { at: [Math.cos(a) * 0.4, -0.72 + Math.sin(a) * 0.4, 0.045], rot: [Math.PI / 2, 0, 0], scale: [1, 1, 1], color: 0xffc26a, metal: 1 }); }
  for (const x of [-0.42, 0.42]) d.add(new CylinderGeometry(0.014, 0.014, 0.34, 5), { at: [x * 0.98, -0.12, 0], rot: [0, 0, 0], color: 0x8a2a18 });
  w.mesh(d.build(), s.stone, { parent: hang });
  const swing = new Pendulum(20, 0.55, 0.7), at = V(base.x - 0.15, base.y + 0.55, base.z + 0.2);
  const halo = w.glows.add("halo", at, 1.6, new Color(1.2, 0.62, 0.16));
  let ring = 0;
  const strike = (power: number) => {
    swing.kick(3.4 * power, 0.5 * power);
    ring = Math.min(1.4, ring + power);
    w.sfx("prop.bell", at, { pitch: 0.62, gain: power });
    for (let i = 0; i < 3; i++) w.after(i * 0.16, () => w.burst.emit("ring", at, { count: 1, speed: [0, 0], from: 0, size: [0.55, 0.55], life: [1, 1], grow: 2.6, alpha: 0.7 - i * 0.2, color: new Color(1.5, 0.85, 0.3) }));
    w.burst.emit("glow", at, { count: 20, dir: V(-0.4, 0.3, 0.8), spread: 0.8, speed: [1, 3], size: [0.02, 0.05], life: [0.6, 1.4], color: new Color(3, 1.6, 0.5) });
    s.water.ripple(10.1, -5.2, 0.8);
    s.water.ripple(9.2, -7.8, 0.8);
    s.pulse(V(9, 0, -6), new Color(1, 0.6, 0.2), 0.55);
    w.gust = Math.max(w.gust, 0.25 * power);
  };
  w.each((dt, t) => {
    swing.step(dt, Math.sin(t * 0.9) * 0.12 + w.gust * 1.2, 0);
    ring = Math.max(0, ring - dt * 0.55);
    hang.rotation.set(swing.x, 0, swing.z * 0.4 + (ring > 0.05 ? Math.sin(t * 70) * 0.006 * ring : 0));
    w.glows.level(halo, ring * 0.7);
  });
  w.prop("Sun gong", [0, -0.72, 0], [0.75, 0.75, 0.3], () => strike(1), hang);
  return { strike };
}

/** A painted urn on the pier. It shatters for real and puts itself back together. */
export function urn(w: World, s: Shared) {
  const at = V(10.05, -0.06, -2.75), profile: [number, number][] = [
    [0.17, 0], [0.24, 0.05], [0.33, 0.18], [0.385, 0.34], [0.37, 0.48], [0.29, 0.60], [0.20, 0.67], [0.185, 0.73], [0.25, 0.79], [0.255, 0.82],
  ];
  const clay = new Color(0.42, 0.15, 0.065), band = new Color(0.62, 0.44, 0.22), dark = new Color(0.07, 0.04, 0.03), teal = new Color(0.05, 0.26, 0.21);
  const tone = (p: Vector3, _n: Vector3, out: Color) => {
    const y = p.y, a = Math.atan2(p.x, p.z);
    out.copy(clay);
    if (y > 0.40 && y < 0.52) out.copy(Math.sin(a * 12) * 0.06 + 0.46 > y ? teal : band);
    else if ((y > 0.37 && y < 0.40) || (y > 0.52 && y < 0.55) || (y > 0.10 && y < 0.14)) out.copy(dark);
    else if (y > 0.76) out.copy(band);
  };
  // Dense enough for the painted bands.
  const fine: [number, number][] = [];
  for (let i = 0; i < profile.length - 1; i++) for (let j = 0; j < 4; j++) fine.push([profile[i][0] + ((profile[i + 1][0] - profile[i][0]) * j) / 4, profile[i][1] + ((profile[i + 1][1] - profile[i][1]) * j) / 4]);
  fine.push(profile[profile.length - 1]);
  const material = s.stone.clone();
  material.onBeforeCompile = s.stone.onBeforeCompile;
  material.customProgramCacheKey = s.stone.customProgramCacheKey;
  material.side = DoubleSide;
  material.roughness = 0.6;
  w.keep(material);
  const whole = w.mesh(new Sculpt().add(turned(fine, 48), { color: tone, vary: 0.08 }).build(), material);
  whole.position.copy(at);
  const r = rng(17), shards: { mesh: Mesh; home: Vector3; body: Body }[] = [], rows = 3, columns = 5;
  for (let j = 0; j < rows; j++) for (let i = 0; i < columns; i++) {
    const n = fine.length - 1, a = Math.floor((j / rows) * n), b = Math.floor(((j + 1) / rows) * n);
    const piece = turned(fine.slice(a, b + 1), 6);
    const start = (i / columns) * Math.PI * 2 + j * 0.5, span = (Math.PI * 2) / columns * 0.98, pos = piece.attributes.position;
    // Re-wrap a full turn into one wedge with slanted, broken edges.
    const rowsIn = b - a + 1;
    for (let v = 0; v < pos.count; v++) {
      const k = Math.floor(v / rowsIn) / 6, y = pos.getY(v), rad = Math.hypot(pos.getX(v), pos.getZ(v)), t = start + span * k + (y - 0.4) * 0.5;
      pos.setXYZ(v, Math.sin(t) * rad, y, Math.cos(t) * rad);
    }
    piece.computeVertexNormals();
    const g = new Sculpt().add(piece, { color: tone, vary: 0.08 }).build();
    g.computeBoundingBox();
    const home = g.boundingBox!.getCenter(new Vector3());
    g.translate(-home.x, -home.y, -home.z);
    const mesh = w.mesh(g, material);
    mesh.visible = false;
    shards.push({ mesh, home: home.add(at), body: new Body(mesh, 0.07, 0.45) });
  }
  const floor = (x: number, z: number) => Math.abs(x - at.x) < 0.5 && Math.abs(z - at.z) < 0.5 ? -0.06
    : x < 9.24 ? (x > 8.6 ? 0.24 : 0) : x > 11 ? -0.1 : WATER - 0.45;
  let broken = false, wobble = 0;
  const splashed = new Set<number>();
  const shatter = () => {
    broken = true;
    whole.visible = false;
    splashed.clear();
    w.sfx("prop.crystal", at, { pitch: 0.55 });
    w.sfx("prop.stone", at, { pitch: 1.5, gain: 0.7 });
    for (const q of shards) {
      q.mesh.visible = true;
      q.mesh.position.copy(q.home);
      q.mesh.quaternion.identity();
      const out = q.home.clone().sub(at).setY(0).normalize();
      q.body.launch(out.multiplyScalar(r.range(1.0, 2.4)).setY(r.range(1.4, 3.6)).add(V(-0.2, 0, 0.4)), V(r.range(-9, 9), r.range(-7, 7), r.range(-9, 9)));
    }
    // It was full of seeds and light.
    w.burst.emit("glow", at.clone().setY(0.4), { count: 40, dir: V(0, 1, 0), spread: 0.7, speed: [1, 4], size: [0.03, 0.07], life: [1, 2.6], color: [new Color(2.8, 1.7, 0.5), JADE.clone().multiplyScalar(1.8)], gravity: 0.6 });
    w.burst.emit("chip", at.clone().setY(0.35), { count: 26, dir: V(0, 1, 0), spread: 1, speed: [1.2, 3.4], size: [0.02, 0.05], life: [1, 2.2], color: [clay, band], gravity: 9, floor: -0.06, bounce: 0.4 });
    w.burst.emit("smoke", at.clone().setY(0.3), { count: 9, speed: [0.3, 1], size: [0.18, 0.35], life: [0.7, 1.4], color: LIMESTONE[0], alpha: 0.5, grow: 1.3 });
    w.after(4.2, reform);
  };
  const reform = () => {
    w.sfx("prop.crystal", at, { pitch: 1.25, gain: 0.6 });
    const from = shards.map((q) => ({ p: q.mesh.position.clone(), r: q.mesh.quaternion.clone() }));
    for (const q of shards) q.body.asleep = true;
    w.burst.emit("glow", at.clone().setY(0.35), { count: 30, speed: [0.1, 0.5], from: 0.7, size: [0.02, 0.06], life: [0.8, 1.5], color: GOLD.clone().multiplyScalar(2.4) });
    w.tween(1.15, (k) => shards.forEach((q, i) => {
      const t = ease.inOut(clamp01(k * 1.5 - (i / shards.length) * 0.5));
      q.mesh.position.lerpVectors(from[i].p, q.home, t);
      q.mesh.position.y += Math.sin(t * Math.PI) * 0.8;
      q.mesh.quaternion.copy(from[i].r).slerp(whole.quaternion.identity(), t);
    }), () => {
      for (const q of shards) q.mesh.visible = false;
      whole.visible = true;
      broken = false;
      wobble = 0.7;
      w.sfx("prop.stone", at, { pitch: 1.3, gain: 0.5 });
      w.burst.emit("ring", at.clone().setY(0.35), { count: 1, from: 0, speed: [0, 0], size: [0.4, 0.4], life: [0.6, 0.6], grow: 2, color: GOLD.clone().multiplyScalar(1.4) });
    });
  };
  w.each((dt, t) => {
    wobble = Math.max(0, wobble - dt);
    whole.rotation.z = Math.sin(t * 22) * 0.07 * wobble;
    if (broken) shards.forEach((q, i) => {
      const hit = q.body.step(dt, floor);
      if (q.mesh.position.y < WATER && !splashed.has(i)) {
        splashed.add(i);
        s.water.ripple(q.mesh.position.x, q.mesh.position.z, 0.6);
        w.burst.emit("drop", q.mesh.position.clone().setY(WATER + 0.03), { count: 5, dir: V(0, 1, 0), spread: 0.4, speed: [1, 2.2], size: [0.02, 0.045], life: [0.4, 0.7], gravity: 7, color: new Color(0.7, 0.85, 0.75) });
        if (splashed.size < 4) w.sfx("prop.water", at, { gain: 0.4, pitch: 1.3 });
        q.body.v.multiplyScalar(0.35);
      } else if (hit > 1.2 && i % 4 === 0) w.sfx("prop.stone", at, { gain: 0.25, pitch: 1.8 });
    });
  });
  w.prop("Painted urn", [at.x, at.y + 0.4, at.z], [0.45, 0.5, 0.45], () => { if (!broken) shatter(); });
  return { rattle() { wobble = Math.max(wobble, 0.6); } };
}

/** Water lilies: ripples, spray and a golden carp that leaps. */
export function lilies(w: World, s: Shared, leaf: ReturnType<typeof foliage>) {
  const pads = new Leaves(), r = rng(66), spots: [number, number, number][] = [[9.85, -0.75, 0.34], [10.35, -0.25, 0.27], [9.62, 0.35, 0.24], [10.3, -1.35, 0.25], [9.75, -4.9 + 3.3, 0.2], [2.6, -7.75, 0.3], [-3.4, -7.6, 0.34], [-2.7, -7.95, 0.22], [10.2, 1.4, 0.3], [6.1, -7.5, 0.24]];
  const lift = new Matrix4().makeRotationX(-Math.PI / 2);
  for (const [x, z, q] of spots) {
    const turn = r() * 6.28;
    // A notched disc from wedges.
    for (let i = 0; i < 11; i++) {
      const m = new Matrix4().makeRotationY(turn + (i / 11) * 5.9).multiply(lift);
      m.setPosition(x, WATER + 0.035 + i * 0.0004, z);
      pads.leaf({ length: q, width: q * 0.62, belly: 0.86, droop: -0.18, fold: 0, segments: 3, base: new Color(0.10, 0.19, 0.05), tip: new Color(0.065, 0.165, 0.035) }, m, 0.05);
    }
  }
  const pink: LeafStyle = { length: 0.24, width: 0.11, belly: 0.5, droop: -0.5, fold: 0.3, segments: 3, base: new Color(0.9, 0.62, 0.42), tip: new Color(0.95, 0.24, 0.34) };
  for (const [x, z] of [[9.86, -0.72], [2.62, -7.72], [10.18, 1.42]]) for (let i = 0; i < 16; i++)
    pads.leaf(pink, sprout([x, WATER + 0.06, z], i * 2.4, 0.25 + (i / 16) * 1.0, 0, 1.15 - (i / 16) * 0.4), 0.1);
  const mesh = w.mesh(pads.build(), leaf.material);
  mesh.customDepthMaterial = leaf.depth;
  // The carp: body, tail and fins from one turned shape.
  const f = new Sculpt(), scale = (p: Vector3, _n: Vector3, out: Color) => out.setRGB(0.95, 0.42, 0.08).lerp(new Color(1, 0.86, 0.62), clamp01(Math.sin(p.x * 21 + p.z * 13) * 1.4 - 0.3));
  f.add(turned([[0.001, 0.26], [0.045, 0.22], [0.085, 0.10], [0.08, -0.04], [0.045, -0.18], [0.02, -0.25]], 12), { rot: [0, 0, -Math.PI / 2], scale: [1, 1, 0.75], color: scale, metal: 0.3 });
  const tail = new Leaves().leaf({ length: 0.2, width: 0.16, belly: 0.7, cuts: 0, droop: 0, fold: 0, segments: 3, base: new Color(1, 0.4, 0.1), tip: new Color(1, 0.7, 0.4) }, new Matrix4().makeRotationZ(Math.PI / 2).setPosition(-0.22, 0, 0));
  tail.leaf({ length: 0.14, width: 0.12, belly: 0.4, droop: 0.4, fold: 0, segments: 3, base: new Color(1, 0.4, 0.1), tip: new Color(1, 0.7, 0.4) }, new Matrix4().makeRotationZ(0.5).setPosition(0.02, 0.06, 0));
  const fish = new Group();
  w.mesh(f.build(), s.stone, { parent: fish, receive: false });
  w.mesh(tail.build(), leaf.material, { parent: fish, receive: false });
  fish.visible = false;
  w.group.add(fish);
  let leaping = false;
  const splash = (x: number, z: number, power: number) => {
    s.water.ripple(x, z, power);
    w.burst.emit("drop", V(x, WATER + 0.05, z), { count: Math.round(18 * power), dir: V(0, 1, 0), spread: 0.45, speed: [1.2, 3.2], size: [0.02, 0.055], life: [0.5, 1.0], gravity: 7.5, color: new Color(0.75, 0.9, 0.8) });
  };
  const leap = () => {
    if (leaping) return;
    leaping = true;
    const a = V(10.2, 0, 0.55), b = V(9.95, 0, -1.75);
    fish.visible = true;
    fish.rotation.set(0, Math.atan2(-(b.z - a.z), b.x - a.x), 0);
    splash(a.x, a.z, 1);
    w.sfx("prop.water", a, { pitch: 1.15 });
    w.tween(0.95, (k) => {
      const y = WATER - 0.1 + Math.sin(k * Math.PI) * 1.25;
      fish.position.lerpVectors(a, b, k).setY(y);
      fish.rotation.z = Math.cos(k * Math.PI) * 1.05;
      fish.rotation.x = Math.sin(k * 26) * 0.25;
      if (Math.random() < 0.3) w.burst.emit("drop", fish.position, { count: 1, speed: [0.1, 0.5], size: [0.015, 0.03], life: [0.3, 0.6], gravity: 6, color: new Color(0.8, 0.9, 0.8) });
    }, () => { fish.visible = false; splash(b.x, b.z, 1.2); w.sfx("prop.water", b, { pitch: 0.9 }); w.after(0.6, () => { leaping = false; }); });
  };
  w.prop("Lily channel", [10.05, WATER, -0.6], [0.7, 0.35, 1.3], (p) => {
    splash(p.x, p.z, 0.8);
    w.sfx("prop.water", p);
    w.after(0.35, leap);
  });
  let drip = 3;
  w.each((_dt, t) => { if (t > drip) { drip = t + 3.7; s.water.ripple(9.6 + 0.8 * Math.abs(Math.sin(t * 3.1)), -4 + 5 * Math.sin(t * 1.7), 0.35); } });
  return { leap, splash };
}
