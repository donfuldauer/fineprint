// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  CatmullRomCurve3, Color, CylinderGeometry, Group, InstancedMesh, Matrix4, Mesh, MeshStandardMaterial,
  Shape, SphereGeometry, Vector3, type IUniform, type PointLight, type Texture,
} from "three";
import { bar, crown, Leaves, limb, plate, pointedArch, Sculpt, turned, worn, boulder } from "../ziggurat/kit/geo";
import type { foliage } from "../ziggurat/kit/material";
import { Pendulum, Spring } from "../ziggurat/kit/physics";
import { clamp01, rng } from "../ziggurat/kit/random";
import type { World } from "../ziggurat/kit/world";
import { LEAVES } from "./scenery";

const V = (x: number, y: number, z: number) => new Vector3(x, y, z);
type V3 = [number, number, number];
export const FLAME = new Color(1.0, 0.86, 0.70), WARM = new Color(1.0, 0.50, 0.18), GHOST = new Color(0.30, 0.72, 1.0);
const IRON = 0x57525a, STONE = 0x6d6a7c, PALE = 0x8a8698;
const ROSES = [new Color(0.62, 0.02, 0.06), new Color(0.42, 0.012, 0.05), new Color(0.75, 0.05, 0.09)];
const ASH = [new Color(0.30, 0.26, 0.28), new Color(0.20, 0.17, 0.20), new Color(0.42, 0.10, 0.12)];

export interface Shared {
  stone: MeshStandardMaterial;
  env: Texture;
  left: PointLight;
  right: PointLight;
  uVigil: IUniform<number>;
  pulse(at: Vector3, color: Color, strength?: number): void;
  bats(count: number, from: Vector3): void;
}

/** Four clusters of candles. Snuff them all and the dead keep vigil for a while. */
export function candles(w: World, s: Shared) {
  const r = rng(301), wax = new Sculpt(), clusters = [
    { x: -9.72, y: -0.06, z: -1.75, n: 7, spread: 0.36 }, { x: -9.66, y: -0.12, z: 0.2, n: 5, spread: 0.28 },
    { x: 9.74, y: -0.06, z: -1.75, n: 7, spread: 0.34 }, { x: 9.62, y: -0.12, z: 0.95, n: 5, spread: 0.26 },
  ].map((c, index) => {
    const at = V(c.x, c.y, c.z), flames: { at: Vector3; flame: number; lit: number; size: number }[] = [];
    wax.add(turned([[0.001, 0.02], [c.spread + 0.02, 0.02], [c.spread + 0.09, 0.06], [c.spread + 0.11, 0.04], [c.spread + 0.05, 0]], 24), { at: [c.x, c.y + 0.02, c.z], color: IRON, metal: 1 });
    for (let i = 0; i < c.n; i++) {
      const a = i * 2.39996 + index, d = i ? c.spread * Math.sqrt(i / c.n) * 0.98 : 0, h = i ? r.range(0.16, 0.44) : 0.62, q = r.range(0.055, 0.085);
      const x = c.x + Math.cos(a) * d, z = c.z + Math.sin(a) * d, y = c.y + 0.04;
      const ivory = new Color().setRGB(0.80, 0.68, 0.50).multiplyScalar(r.range(0.85, 1.1));
      wax.add(turned([[q * 1.25, 0], [q * 1.02, 0.05], [q, h - 0.03], [q * 1.05, h], [q * 0.8, h + 0.012], [q * 0.55, h - 0.018], [0.001, h - 0.02]], 14), { at: [x, y, z], color: (p, _n, out) => out.copy(ivory).lerp(new Color(1.0, 0.52, 0.20), clamp01((p.y - y - h + 0.16) * 4) * 0.55), vary: 0.08 });
      // Runs of wax, and a pool at the foot.
      for (let k = 0; k < 4; k++) { const b = r() * 6.28, l = h * r.range(0.25, 0.8); wax.add(new SphereGeometry(1, 6, 6), { at: [x + Math.cos(b) * q * 0.98, y + h - l * 0.5, z + Math.sin(b) * q * 0.98], scale: [0.015, l * 0.5, 0.015], color: ivory }); }
      wax.add(turned([[q * 2.1, 0], [q * 1.7, 0.014], [q * 1.0, 0.03]], 12), { at: [x, y, z], color: ivory });
      wax.add(new CylinderGeometry(0.006, 0.008, 0.05, 5), { at: [x, y + h + 0.01, z], color: 0x0c0a0a });
      const size = r.range(0.075, 0.095), f = V(x, y + h + 0.03 + size, z);
      flames.push({ at: f, flame: w.glows.add("flame", f, size, FLAME, 0.22, 1.0), lit: 1, size });
    }
    const top = V(c.x, c.y + 0.75, c.z);
    return { at, top, flames, halo: w.glows.add("halo", top, 1.25, new Color(0.34, 0.145, 0.04), 0.16), out: false, lamp: index };
  });
  w.mesh(wax.build(), s.stone);
  let vigil = false;
  const smoke = (at: Vector3) => w.burst.emit("smoke", at, { count: 4, dir: V(0.1, 1, 0), spread: 0.18, speed: [0.35, 0.8], from: 0.01, size: [0.04, 0.07], life: [1.1, 2.0], color: new Color(0.34, 0.32, 0.38), alpha: 0.5, grow: 3.2, drag: 0.5 });
  const snuff = (c: (typeof clusters)[number], hold: number) => {
    c.out = true;
    c.flames.forEach((f, i) => w.after(i * 0.05, () => { f.lit = 0; smoke(f.at); }));
    if (hold > 0) w.after(hold, () => { if (!vigil) relight(c); });
  };
  const relight = (c: (typeof clusters)[number]) => {
    if (!c.out) return;
    c.out = false;
    c.flames.forEach((f, i) => w.after(i * 0.11, () => {
      f.lit = 1.9;
      w.burst.emit("glow", f.at, { count: 5, dir: V(0, 1, 0), spread: 0.8, speed: [0.3, 1.1], size: [0.012, 0.028], life: [0.4, 0.9], color: new Color(3.0, 1.5, 0.5), gravity: 1 });
      if (i === 0) w.sfx("prop.lantern", f.at, { pitch: 1.4, gain: 0.5 });
    }));
  };
  const keepVigil = () => {
    vigil = true;
    w.sfx("prop.bell", V(0, 0, -6), { pitch: 0.5, gain: 1 });
    w.after(1.1, () => {
      for (const c of clusters) {
        c.out = false;
        c.flames.forEach((f, i) => { w.after(i * 0.08, () => { f.lit = 2.2; w.glows.color(f.flame, new Color(0.35, 0.8, 1.6)); }); });
        w.glows.color(c.halo, new Color(0.08, 0.30, 0.62));
      }
      w.sfx("prop.crystal", V(0, 0, 0), { pitch: 0.7 });
      w.tween(1.6, (k) => { s.uVigil.value = k; });
      s.pulse(V(0, 0, 0), GHOST, 1.2);
      s.bats(14, V(0, 0.6, -8));
      for (let i = 0; i < 12; i++) { const a = i * 0.5236; w.burst.emit("glow", V(Math.sin(a) * 2.8, 0.05, Math.cos(a) * 2.8), { count: 7, dir: V(0, 1, 0), spread: 0.35, speed: [0.5, 1.8], size: [0.03, 0.085], life: [2.2, 4.6], color: GHOST.clone().multiplyScalar(2.2), gravity: -0.12, drag: 0.5 }); }
    });
    w.after(12, () => {
      w.tween(2.5, (k) => { s.uVigil.value = 1 - k; });
      for (const c of clusters) { c.flames.forEach((f, i) => w.after(i * 0.1, () => { f.lit = 1.7; w.glows.color(f.flame, FLAME); })); w.glows.color(c.halo, new Color(0.34, 0.145, 0.04)); }
      vigil = false;
    });
  };
  for (const c of clusters) w.prop("Candles", [c.at.x, c.at.y + 0.35, c.at.z], [0.5, 0.6, 0.5], () => {
    if (vigil) { for (const f of c.flames) f.lit = 2.4; w.sfx("prop.crystal", c.at, { pitch: 1.3, gain: 0.5 }); return; }
    if (c.out) { relight(c); return; }
    w.sfx("prop.lantern", c.at, { pitch: 0.8 });
    snuff(c, 11);
    if (clusters.every((q) => q.out)) w.after(0.7, keepVigil);
  });
  const color = new Color();
  w.each((dt, t) => {
    const sides = [0, 0];
    for (const c of clusters) {
      let sum = 0;
      for (const f of c.flames) {
        // Flares relax to a steady flame. A gust makes everything duck.
        if (f.lit > 0) f.lit += (1 - f.lit) * Math.min(1, dt * 2.6);
        const v = f.lit * (1 - Math.min(0.55, w.gust * 0.35) * (0.6 + 0.4 * Math.sin(t * 23 + f.size * 900))) * (1 + w.surge * 0.5);
        w.glows.level(f.flame, v);
        sum += w.glows.flicker(f.flame, t);
      }
      const k = sum / c.flames.length;
      w.glows.level(c.halo, k);
      w.lamp(c.lamp, V(c.at.x, c.at.y + 1.2, c.at.z), 8);
      w.lampColor(c.lamp, color.copy(WARM).lerp(GHOST, s.uVigil.value), k * 6.5);
      sides[c.at.x < 0 ? 0 : 1] += k;
    }
    s.left.intensity = sides[0] * 8;
    s.right.intensity = sides[1] * 8;
    s.left.color.copy(WARM).lerp(GHOST, s.uVigil.value);
    s.right.color.copy(s.left.color);
  });
  return {
    /** A gust takes some of them. */
    blow(count: number) { for (const c of clusters.slice(0, count)) if (!c.out && !vigil) snuff(c, 3.5 + c.lamp * 0.4); },
    flare() { for (const c of clusters) for (const f of c.flames) if (f.lit > 0) f.lit = 2.1; },
  };
}

/** Iron lanterns on hooks: a real swing, and light that swings with it. */
export function lanterns(w: World, s: Shared) {
  const g = new Sculpt(), hex = (r: number, y: number, h: number, r2 = r) => new CylinderGeometry(r2, r, h, 6).translate(0, y + h / 2, 0);
  g.add(hex(0.27, -0.98, 0.05), { color: IRON, metal: 1 }).add(hex(0.23, -0.93, 0.04), { color: IRON, metal: 1 });
  g.add(hex(0.25, -0.36, 0.05), { color: IRON, metal: 1 }).add(hex(0.32, -0.32, 0.16, 0.09), { color: IRON, metal: 1 }).add(hex(0.09, -0.16, 0.06, 0.06), { color: IRON, metal: 1 });
  for (let i = 0; i < 6; i++) {
    const a = (i / 6) * 6.283 , x = Math.sin(a) * 0.225, z = Math.cos(a) * 0.225;
    g.add(new CylinderGeometry(0.014, 0.014, 0.6, 5), { at: [x, -0.65, z], color: IRON, metal: 1 });
    g.add(turned([[0.02, 0], [0.012, 0.06], [0.001, 0.09]], 5), { at: [x * 1.38, -0.32, z * 1.38], color: IRON, metal: 1 });
    const b = a + 0.5236;
    g.add(bar(pointedArch(0.19, 0.30).getPoints(6).slice(0, -1).map((p) => [p.x, p.y, 0] as V3), 0.007, 16, 4), { at: [Math.sin(b) * 0.2, -0.92, Math.cos(b) * 0.2], rot: [0, b, 0], color: IRON, metal: 1 });
  }
  g.add(bar([...Array(8)].map((_, k) => [Math.sin((k / 8) * 6.283) * 0.05, -0.06 + Math.cos((k / 8) * 6.283) * 0.05, 0] as V3), 0.011, 16, 5, true), { color: IRON, metal: 1 });
  g.add(turned([[0.06, 0], [0.055, 0.17], [0.001, 0.17]], 10), { at: [0, -0.92, 0], color: 0xd8bd92 });
  const body = w.keep(g.build());
  const pane = w.keep(new MeshStandardMaterial({ color: 0x3a1c08, roughness: 0.2, emissive: new Color(1.0, 0.42, 0.12), emissiveIntensity: 0.5, transparent: true, opacity: 0.38, envMap: s.env, depthWrite: false }));
  const glass = w.keep(new CylinderGeometry(0.205, 0.205, 0.56, 6, 1, true));
  const list = [{ x: -10.13, z: -3.35, lamp: 4 }, { x: 10.13, z: -0.9, lamp: 5 }].map(({ x, z, lamp }) => {
    const hang = new Group();
    hang.position.set(x, -0.2 + 1.5, z);
    w.group.add(hang);
    const m = new Mesh(body, s.stone);
    m.castShadow = m.receiveShadow = true;
    const p = new Mesh(glass, pane);
    p.position.y = -0.65;
    p.renderOrder = 3;
    hang.add(m, p);
    const at = V(x, 0.7, z);
    const q = { hang, swing: new Pendulum(9.5, 0.42, 0.95), flare: 0, lamp, at, flame: w.glows.add("flame", at, 0.115, FLAME, 0.18), halo: w.glows.add("halo", at, 1.35, new Color(0.46, 0.20, 0.055), 0.12) };
    w.prop("Iron lantern", [0, -0.62, 0], [0.42, 0.55, 0.42], (hit) => {
      const push = hit.x > hang.position.x ? -1 : 1;
      q.swing.kick(1.6, push * 4.4);
      q.flare = 1;
      w.sfx("prop.lantern", at);
      w.after(0.12, () => w.sfx("prop.bell", at, { pitch: 1.9, gain: 0.25 }));
      w.burst.emit("spark", q.at, { count: 22, dir: V(push * 0.5, 0.4, 0.4), spread: 0.8, speed: [1.5, 4], size: [0.012, 0.024], life: [0.5, 1.1], color: new Color(4, 1.9, 0.6), gravity: 6, floor: -1.4, bounce: 0.4 });
    }, hang);
    return q;
  });
  const local = new Vector3();
  w.each((dt, t) => {
    for (const q of list) {
      q.swing.step(dt, Math.sin(t * 0.7 + q.lamp) * 0.16, (0.12 + w.gust * 2.6) * Math.sin(t * 1.1 + q.lamp * 2));
      q.hang.rotation.set(q.swing.x, 0, q.swing.z);
      q.flare = Math.max(0, q.flare - dt * 0.7);
      local.set(0, -0.62, 0).applyEuler(q.hang.rotation).add(q.hang.position);
      q.at.copy(local);
      const k = 1 + q.flare * 1.1 + w.surge * 0.6;
      w.glows.move(q.flame, local); w.glows.level(q.flame, k);
      w.glows.move(q.halo, local); w.glows.level(q.halo, k);
      w.lamp(q.lamp, local, 6.5);
      w.lampColor(q.lamp, WARM, w.glows.flicker(q.flame, t) * 4.6);
    }
  });
  return { swing(power: number) { for (const q of list) { q.swing.kick(power * 0.5, power); q.flare = Math.max(q.flare, power * 0.2); } } };
}

/** The passing bell in its cote. */
export function bell(w: World, s: Shared) {
  const cote = new Group();
  cote.position.set(10.95, -0.28, -6.05);
  cote.rotation.set(-0.1, -0.42, 0);
  w.group.add(cote);
  const g = new Sculpt();
  for (const x of [-1, 1]) {
    g.add(worn(0.26, 1.15, 0.42, { r: 0.05, seed: 1500 + x, seg: 2 }), { at: [x * 0.78, 0.56, 0], color: STONE });
    g.add(worn(0.36, 0.12, 0.52, { r: 0.03, seed: 1502 + x }), { at: [x * 0.78, 1.14, 0], color: PALE });
    g.add(turned([[0.13, 0], [0.09, 0.14], [0.03, 0.34], [0.05, 0.37], [0.001, 0.46]], 8), { at: [x * 0.82, 1.2, 0], color: PALE });
  }
  g.add(bar([[-0.72, 1.12, 0], [-0.52, 1.42, 0], [0, 1.72, 0], [0.52, 1.42, 0], [0.72, 1.12, 0]], 0.1, 24, 7), { color: PALE });
  g.add(turned([[0.001, 0], [0.09, 0.05], [0.03, 0.12], [0.11, 0.22], [0.001, 0.36]], 8), { at: [0, 1.76, 0], color: PALE });
  g.add(bar([[-0.76, 1.0, 0], [0.76, 1.0, 0]], 0.05, 4, 8), { color: 0x3c2c22 });
  w.mesh(g.build(), s.stone, { parent: cote });
  const swingGroup = new Group();
  swingGroup.position.set(0, 1.0, 0);
  cote.add(swingGroup);
  const b = new Sculpt(), bronze = new Color(0.72, 0.46, 0.22);
  b.add(turned([[0.001, -0.02], [0.10, -0.03], [0.17, -0.08], [0.20, -0.16], [0.215, -0.30], [0.24, -0.42], [0.30, -0.54], [0.37, -0.62], [0.385, -0.66], [0.35, -0.66], [0.28, -0.55], [0.20, -0.35], [0.16, -0.12], [0.001, -0.08]], 32), { color: bronze, metal: 1, vary: 0.3 });
  for (const [r, y] of [[0.218, -0.22], [0.232, -0.38], [0.33, -0.565]]) b.add(bar([...Array(16)].map((_, k) => [Math.sin((k / 16) * 6.283) * r, y, Math.cos((k / 16) * 6.283) * r] as V3), 0.013, 32, 5, true), { color: 0xffd08a, metal: 1 });
  w.mesh(b.build(), s.stone, { parent: swingGroup });
  const clapper = new Group();
  swingGroup.add(clapper);
  w.mesh(new Sculpt().add(new CylinderGeometry(0.014, 0.014, 0.55, 5), { at: [0, -0.35, 0], color: IRON, metal: 1 }).add(new SphereGeometry(0.075, 12, 8), { at: [0, -0.66, 0], color: IRON, metal: 1 }).build(), s.stone, { parent: clapper });
  const swing = new Pendulum(13, 0.38, 1.0), tongue = new Pendulum(20, 0.3, 0.6), at = V(10.8, 0.45, -5.8);
  let last = 0, tolls = 0;
  const toll = (power: number) => { swing.kick(4.6 * power, 0); tolls = Math.max(tolls, Math.round(2 + power * 2)); };
  w.each((dt, t) => {
    const before = swing.vx;
    swing.step(dt, Math.sin(t * 0.8) * 0.06 + w.gust * 0.5, 0);
    tongue.step(dt, -swing.x * 9, 0);
    swingGroup.rotation.x = swing.x;
    clapper.rotation.x = tongue.x * 0.6;
    // It speaks at the end of a swing.
    if (tolls > 0 && Math.sign(before) !== Math.sign(swing.vx) && Math.abs(swing.x) > 0.24 && t - last > 0.45) {
      last = t;
      tolls--;
      w.sfx("prop.bell", at, { pitch: 0.75, gain: Math.min(1, Math.abs(swing.x) * 1.3) });
      w.burst.emit("ring", at, { count: 1, from: 0, speed: [0, 0], size: [0.4, 0.4], life: [1.2, 1.2], grow: 3.4, alpha: 0.5, color: new Color(0.95, 0.72, 0.6) });
    }
  });
  w.prop("Passing bell", [0, -0.35, 0], [0.5, 0.5, 0.5], () => { toll(1); w.after(0.5, () => s.bats(9, V(9, 0.6, -8))); s.pulse(V(9, 0, -6), new Color(0.75, 0.45, 0.55), 0.4); }, swingGroup);
  return { toll };
}

/** A gargoyle that is only mostly stone. */
export function gargoyle(w: World, s: Shared) {
  const root = new Group();
  root.position.set(-10.95, -0.2, -5.9);
  root.rotation.set(-0.16, 0.62, 0);
  root.scale.setScalar(1.02);
  w.group.add(root);
  const g = new Sculpt(), c = 0x777487, d = 0x5b586a;
  // Haunches, belly, back.
  g.add(boulder(71, 0.95, 9), { at: [0, 0.42, -0.2], scale: [0.86, 0.95, 0.95], color: c });
  g.add(boulder(72, 1.0, 9), { at: [0, 0.82, 0.02], scale: [0.72, 0.85, 0.7], rot: [0.35, 0, 0], color: c });
  for (const x of [-1, 1]) {
    g.add(boulder(73 + x, 1, 8), { at: [x * 0.42, 0.32, 0.02], scale: [0.42, 0.72, 0.78], rot: [0.25, x * 0.3, 0], color: c });
    g.add(limb([[x * 0.44, 0.28, 0.25], [x * 0.46, 0.08, 0.42], [x * 0.46, 0.05, 0.62]], 0.13, 0.12, { seed: 3 }), { color: d });
    g.add(limb([[x * 0.34, 0.95, 0.12], [x * 0.46, 0.6, 0.3], [x * 0.26, 0.12, 0.5]], 0.15, 0.09, { seed: 5 + x }), { color: c });
    for (let k = -1; k <= 1; k++) {
      g.add(limb([[x * 0.46 + k * 0.08, 0.08, 0.6], [x * 0.46 + k * 0.1, 0.09, 0.72], [x * 0.46 + k * 0.11, 0.0, 0.8]], 0.05, 0.012, { segments: 5, sides: 6 }), { color: PALE });
      g.add(limb([[x * 0.26 + k * 0.06, 0.12, 0.5], [x * 0.26 + k * 0.075, 0.1, 0.6], [x * 0.26 + k * 0.08, 0.0, 0.66]], 0.04, 0.01, { segments: 5, sides: 6 }), { color: PALE });
    }
    // Folded wings: a bony arm and a scalloped sail.
    const sail = new Shape();
    sail.moveTo(0, 0);
    sail.quadraticCurveTo(0.18, 0.75, 0.72, 0.98);
    sail.quadraticCurveTo(0.70, 0.62, 0.92, 0.40);
    sail.quadraticCurveTo(0.68, 0.30, 0.72, 0.02);
    sail.quadraticCurveTo(0.50, 0.10, 0.42, -0.24);
    sail.quadraticCurveTo(0.24, -0.02, 0, 0);
    g.add(plate(sail, 0.045, 0.02, 6), { at: [x * 0.22, 0.92, -0.24], rot: [0.12, x > 0 ? 0.42 : Math.PI - 0.42, 0], scale: 1.0, color: d });
    const e = x > 0 ? 1 : -1, bone = (px: number, py: number): V3 => [x * 0.22 + e * px * 0.92, 0.92 + py, -0.24 - px * 0.36];
    g.add(limb([bone(0, 0), bone(0.2, 0.62), bone(0.74, 1.02)], 0.07, 0.035, { seed: 8 }), { color: PALE });
    g.add(limb([bone(0.74, 1.02), bone(0.8, 0.7), bone(0.94, 0.4)], 0.035, 0.015), { color: PALE });
    g.add(limb([bone(0.16, 0.5), bone(0.5, 0.42), bone(0.74, 0.02)], 0.035, 0.015), { color: PALE });
    g.add(turned([[0.045, 0], [0.02, 0.1], [0.001, 0.17]], 6), { at: bone(0.74, 1.04), color: PALE });
  }
  g.add(limb([[0, 0.3, -0.6], [0.35, 0.12, -0.72], [0.66, 0.1, -0.35], [0.72, 0.12, 0.05]], 0.12, 0.03, { seed: 6 }), { color: c });
  w.mesh(g.build(), s.stone, { parent: root });
  const head = new Group();
  head.position.set(0, 1.14, 0.24);
  root.add(head);
  const h = new Sculpt();
  h.add(boulder(81, 0.9, 9), { at: [0, 0.12, 0.02], scale: [0.54, 0.56, 0.6], color: c });
  h.add(boulder(82, 0.85, 7), { at: [0, 0.02, 0.32], scale: [0.36, 0.3, 0.44], color: c });
  h.add(turned([[0.001, 0.03], [0.045, 0.02], [0.06, 0]], 8), { at: [0, 0.09, 0.52], rot: [1.2, 0, 0], color: d });
  for (const x of [-1, 1]) {
    h.add(limb([[x * 0.15, 0.32, -0.02], [x * 0.27, 0.52, -0.08], [x * 0.22, 0.76, 0.02], [x * 0.12, 0.88, 0.14]], 0.075, 0.012, { sides: 8, segments: 10 }), { color: PALE });
    h.add(limb([[x * 0.22, 0.18, -0.04], [x * 0.42, 0.28, -0.12], [x * 0.58, 0.40, -0.2]], 0.09, 0.012, { sides: 6 }), { color: c });
    h.add(worn(0.22, 0.08, 0.16, { r: 0.03, seed: 1600 + x }), { at: [x * 0.13, 0.26, 0.25], rot: [0.35, 0, x * 0.42], color: PALE });
    h.add(turned([[0.02, 0], [0.001, -0.09]], 6), { at: [x * 0.075, -0.06, 0.5], color: PALE });
    h.add(new SphereGeometry(0.07, 10, 8), { at: [x * 0.125, 0.17, 0.255], color: 0x08060a });
  }
  w.mesh(h.build(), s.stone, { parent: head });
  const jaw = new Group();
  jaw.position.set(0, -0.06, 0.16);
  head.add(jaw);
  w.mesh(new Sculpt().add(boulder(84, 0.4, 6), { at: [0, -0.05, 0.14], scale: [0.3, 0.32, 0.4], color: d }).build(), s.stone, { parent: jaw });
  const ember = w.keep(new MeshStandardMaterial({ color: 0x120302, emissive: new Color(1, 0.22, 0.05), emissiveIntensity: 0 })), ball = w.keep(new SphereGeometry(0.052, 10, 8));
  for (const x of [-1, 1]) { const e = new Mesh(ball, ember); e.position.set(x * 0.125, 0.175, 0.29); head.add(e); }
  const yaw = new Spring(0.25, 0.25, 26, 7.5), pitch = new Spring(0.1, 0.1, 30, 8), eyes = new Spring(0, 0, 30, 9), chin = new Spring(0, 0, 160, 13);
  const face = V(-10.4, 1.0, -5.3), halo = w.glows.add("halo", face, 0.8, new Color(1.1, 0.24, 0.05));
  let awake = -1, turn = 0;
  const wake = (seconds: number) => {
    if (eyes.target === 0) {
      w.sfx("prop.stone", face, { pitch: 0.6 });
      w.burst.emit("smoke", V(-10.7, 1.1, -5.6), { count: 12, speed: [0.3, 0.9], from: 0.25, size: [0.1, 0.24], life: [0.7, 1.5], color: new Color(0.24, 0.22, 0.28), alpha: 0.6, grow: 1.4 });
      w.burst.emit("chip", V(-10.7, 1.1, -5.6), { count: 16, speed: [0.5, 1.8], from: 0.2, size: [0.02, 0.05], life: [0.8, 1.7], color: [new Color(0.20, 0.19, 0.25), new Color(0.28, 0.27, 0.33)], gravity: 8, floor: -0.2, bounce: 0.35 });
    }
    eyes.target = 1;
    awake = w.t + seconds;
  };
  w.each((dt, t) => {
    if (awake > 0 && t > awake) { awake = -1; eyes.target = 0; yaw.target = 0.25; pitch.target = 0.1; w.sfx("prop.stone", face, { pitch: 0.75, gain: 0.5 }); }
    head.rotation.set(pitch.step(dt), yaw.step(dt), Math.sin(t * 0.9) * 0.03 * eyes.x);
    const k = clamp01(eyes.step(dt));
    ember.emissiveIntensity = k * (3.2 + Math.sin(t * 7) * 0.5);
    w.glows.level(halo, k * 0.7);
    jaw.rotation.x = Math.max(0, chin.step(dt)) * 0.5;
    w.lampColor(6, new Color(1, 0.25, 0.06), k * 1.5);
  });
  w.lamp(6, V(-10.1, 1.1, -5.0), 3.5);
  w.prop("Gargoyle", [0, 0.85, 0.1], [0.75, 0.95, 0.75], () => {
    if (eyes.target > 0) {
      chin.v += 13;
      w.sfx("companion.surprise", face, { pitch: 0.45, gain: 0.7 });
      w.ctx.shake(0.1);
      const mouth = head.localToWorld(V(0, -0.05, 0.6)), dir = V(0.55, 0.12, 0.85);
      w.burst.emit("glow", mouth, { count: 26, dir, spread: 0.3, speed: [1.5, 3.6], size: [0.03, 0.09], life: [0.5, 1.1], color: [new Color(3, 1.0, 0.2), new Color(3, 0.5, 0.1)], drag: 1.8, gravity: -0.8 });
      w.burst.emit("smoke", mouth, { count: 9, dir, spread: 0.35, speed: [0.8, 2], size: [0.08, 0.16], life: [0.9, 1.6], color: new Color(0.16, 0.14, 0.17), alpha: 0.6, grow: 2.4, gravity: -0.5 });
      awake = w.t + 6;
    }
    wake(6);
    turn = (turn + 1) % 3;
    yaw.target = [0.0, -0.62, 0.75][turn];
    pitch.target = [-0.25, -0.05, 0.05][turn];
    w.after(0.35, () => w.sfx("prop.stone", face, { pitch: 0.5, gain: 0.6 }));
  });
  return { startle() { wake(3.5); yaw.target = -0.1; pitch.target = -0.3; } };
}

/** A raven with opinions. It leaves in a huff and always returns. */
export function raven(w: World, s: Shared, leaf: ReturnType<typeof foliage>) {
  const perch = V(10.36, 0.40, -3.02), bird = new Group();
  bird.position.copy(perch);
  bird.rotation.y = -0.75;
  bird.scale.setScalar(1.25);
  w.group.add(bird);
  const ink = 0x1c1d2e, g = new Sculpt();
  g.add(turned([[0.001, 0.30], [0.05, 0.27], [0.095, 0.18], [0.115, 0.06], [0.10, -0.08], [0.05, -0.20], [0.001, -0.26]], 14), { at: [0, 0.2, 0], rot: [0.95, 0, 0], color: ink });
  for (const x of [-0.04, 0.04]) g.add(limb([[x, 0.12, 0], [x, 0.04, 0.02], [x, 0.0, 0.06]], 0.013, 0.009, { sides: 5, segments: 5 }), { color: 0x15131a });
  w.mesh(g.build(), s.stone, { parent: bird });
  const head = new Group();
  head.position.set(0, 0.36, 0.17);
  bird.add(head);
  const h = new Sculpt();
  h.add(new SphereGeometry(0.075, 14, 10), { at: [0, 0.03, 0.01], scale: [0.95, 0.95, 1.15], color: ink });
  h.add(turned([[0.034, 0], [0.028, 0.06], [0.012, 0.12], [0.001, 0.145]], 8), { at: [0, 0.02, 0.07], rot: [Math.PI / 2 + 0.12, 0, 0], color: 0x24222b });
  for (const x of [-1, 1]) h.add(new SphereGeometry(0.013, 8, 6), { at: [x * 0.06, 0.05, 0.05], color: C(1.0, 0.34, 0.10), glow: 1.5 });
  w.mesh(h.build(), s.stone, { parent: head });
  const feather = { length: 0.3, width: 0.085, belly: 0.6, droop: 0.12, fold: 0.12, segments: 3, base: C(0.012, 0.012, 0.022), tip: C(0.045, 0.045, 0.085), vein: C(0.07, 0.07, 0.12) };
  const wings: Group[] = [];
  for (const x of [-1, 1]) {
    const l = new Leaves();
    // Primaries fan out along +x, coverts lie over them.
    for (let i = 0; i < 9; i++) { const k = i / 8, m = new Matrix4().makeRotationX(-Math.PI / 2); m.premultiply(new Matrix4().makeRotationY(Math.PI + x * -(0.05 + k * 1.15))).setPosition(x * (0.03 + k * 0.26), 0.004 * i, 0.02 - k * 0.02); l.leaf({ ...feather, length: 0.26 + k * 0.16 }, m, 0.05); }
    for (let i = 0; i < 6; i++) { const k = i / 5, m = new Matrix4().makeRotationX(-Math.PI / 2); m.premultiply(new Matrix4().makeRotationY(Math.PI + x * -(0.1 + k * 0.9))).setPosition(x * (0.02 + k * 0.24), 0.03, 0.05); l.leaf({ ...feather, length: 0.17, width: 0.08 }, m, 0.03); }
    const wing = new Group();
    wing.position.set(x * 0.06, 0.3, 0.06);
    w.mesh(l.build(), leaf.material, { parent: wing }).customDepthMaterial = leaf.depth;
    bird.add(wing);
    wings.push(wing);
  }
  const tail = new Leaves();
  for (let i = -2; i <= 2; i++) tail.leaf({ ...feather, length: 0.24 }, new Matrix4().makeRotationY(Math.PI + i * 0.16).multiply(new Matrix4().makeRotationX(-Math.PI / 2 - 0.1)), 0.03);
  const tailMesh = w.mesh(tail.build(), leaf.material, { parent: bird });
  tailMesh.position.set(0, 0.1, -0.15);
  // At rest the wings are smooth shields along the back with the primaries crossed over the tail.
  const rest = new Sculpt();
  for (const x of [-1, 1]) {
    rest.add(new SphereGeometry(1, 12, 10), { at: [x * 0.088, 0.225, -0.015], rot: [0.98, x * 0.10, 0], scale: [0.034, 0.185, 0.088], color: 0x23253c });
    for (let i = 0; i < 4; i++) rest.add(new SphereGeometry(1, 8, 6), { at: [x * (0.072 - i * 0.012), 0.15 + i * 0.014, -0.17 - i * 0.012], rot: [1.12 + i * 0.05, x * -0.12, 0], scale: [0.014, 0.15 - i * 0.012, 0.03], color: i % 2 ? 0x1a1b2d : 0x262842 });
  }
  const folded = w.mesh(rest.build(), s.stone, { parent: bird });
  let flying = 0, look = 0, lookTo = 0, next = 0, hop = 0;
  const path = new CatmullRomCurve3([perch, V(8.4, 2.1, -2.2), V(3.5, 3.2, -4.6), V(-4, 3.6, -6.4), V(-11, 4.4, -9), V(-5, 5.4, -14), V(5, 4.6, -13), V(12.5, 3.2, -8.5), V(11.4, 1.5, -4.6), perch]);
  const p = new Vector3(), q = new Vector3(), length = 5.6;
  const fly = () => {
    if (flying) return;
    flying = 0.0001;
    w.sfx("companion.surprise", perch, { pitch: 0.55 });
    w.after(0.1, () => w.sfx("prop.petal", perch, { pitch: 0.8 }));
    w.burst.emit("leaf", perch.clone().setY(0.7), { count: 7, speed: [0.5, 1.5], size: [0.05, 0.09], life: [1.6, 2.8], color: [C(0.03, 0.03, 0.05), C(0.05, 0.05, 0.09)], floor: -0.1, gravity: 0.9 });
  };
  w.each((dt, t) => {
    folded.visible = !flying;
    wings[0].visible = wings[1].visible = flying > 0;
    if (flying) {
      flying += dt / length;
      if (flying >= 1) { flying = 0; hop = 0.5; bird.position.copy(perch); bird.rotation.set(0, -0.75, 0); w.sfx("companion.chirp", perch, { pitch: 0.5, gain: 0.5 }); return; }
      const k = flying < 0.5 ? flying ** 1.25 * 1.19 : 1 - (1 - flying) ** 1.25 * 1.19;
      path.getPointAt(clamp01(k), p);
      path.getPointAt(clamp01(k + 0.012), q);
      bird.position.copy(p);
      if (q.distanceToSquared(p) > 1e-6) { bird.rotation.order = "YXZ"; bird.rotation.y = Math.atan2(q.x - p.x, q.z - p.z); bird.rotation.x = -Math.atan2(q.y - p.y, Math.hypot(q.x - p.x, q.z - p.z)) * 0.8; bird.rotation.z = Math.sin(flying * 9) * 0.3; }
      const glide = Math.sin(flying * 14) > 0.55 ? 0.15 : 1, flap = Math.sin(t * 17) * 0.85 * glide + 0.18;
      wings[0].rotation.set(0, 0, -flap); wings[1].rotation.set(0, 0, flap);
      return;
    }
    if (t > next) { next = t + 0.6 + Math.abs(Math.sin(t * 5.3)) * 1.9; lookTo = Math.sin(t * 12.7) * 1.0; if (Math.sin(t * 3.3) > 0.75) hop = 0.28; }
    look += (lookTo - look) * Math.min(1, dt * 14);
    hop = Math.max(0, hop - dt);
    head.rotation.set(Math.sin(t * 1.3) * 0.08, look, look * 0.2);
    bird.position.y = perch.y + Math.abs(Math.sin(hop * 11)) * 0.05;
    folded.rotation.z = hop > 0 ? Math.sin(t * 30) * 0.05 : 0;
  });
  w.prop("Raven", [0, 0.22, 0], [0.32, 0.34, 0.36], fly, bird);
  return { fly };
}
const C = (r: number, g: number, b: number) => new Color(r, g, b);

/** A rose bush that lets go of everything at once and blooms again. */
export function rosebush(w: World, leaf: ReturnType<typeof foliage>, rose: ReturnType<typeof crown>) {
  const at = V(10.35, -0.62, 0.02), n = 17, r = rng(88);
  const hedge = w.mesh(crown(150, 97, { ...LEAVES.hedge, length: 0.36 }, 0.95), leaf.material);
  hedge.customDepthMaterial = leaf.depth;
  hedge.position.copy(at).setZ(0.02);
  hedge.scale.setScalar(0.62);
  const heads = new InstancedMesh(rose, leaf.material, n), size = new Spring(1, 1, 45, 6.5), m = new Matrix4(), scale = new Vector3();
  heads.customDepthMaterial = leaf.depth;
  heads.castShadow = heads.receiveShadow = true;
  heads.frustumCulled = false;
  w.keep(heads);
  w.group.add(heads);
  const spots = [...Array(n)].map((_, i) => {
    const y = 1 - (i + 0.3) / n * 0.95, a = i * 2.39996, q = Math.sqrt(Math.max(0, 1 - y * y));
    return { at: V(at.x + Math.cos(a) * q * 0.64, at.y + y * 0.62, 0.02 + Math.sin(a) * q * 0.64), yaw: a, tilt: Math.acos(y) * 0.8, size: r.range(0.9, 1.5) };
  });
  const q = new Group();
  let bare = false;
  w.each((dt, t) => {
    const k = Math.max(0.0001, size.step(dt));
    for (let i = 0; i < n; i++) {
      const o = spots[i], v = o.size * clamp01(k * 1.6 - (i / n) * 0.6) * (1 + 0.02 * Math.sin(t * 1.3 + i));
      q.position.copy(o.at);
      q.rotation.set(Math.sin(o.yaw) * o.tilt, 0, -Math.cos(o.yaw) * o.tilt);
      q.updateMatrix();
      heads.setMatrixAt(i, m.copy(q.matrix).scale(scale.setScalar(Math.max(0.0001, v))));
    }
    heads.instanceMatrix.needsUpdate = true;
  });
  const shed = () => {
    if (bare) return;
    bare = true;
    size.target = 0; size.x = 0; size.v = 0;
    w.sfx("prop.petal", at);
    w.after(0.08, () => w.sfx("prop.petal", at, { pitch: 0.7 }));
    w.burst.emit("petal", at.clone().setY(at.y + 0.5), { count: 60, dir: V(-0.35, 1, 0.1), spread: 0.8, from: 0.5, speed: [1.8, 4.6], size: [0.055, 0.11], life: [2.4, 4.8], color: ROSES, floor: 0.02, gravity: 1.3 });
    w.burst.emit("petal", at.clone().setY(at.y + 0.5), { count: 14, dir: V(-0.35, 1, 0.1), spread: 0.8, from: 0.5, speed: [1.4, 3.6], size: [0.04, 0.08], life: [2.4, 4.4], color: ASH, floor: 0.02, gravity: 0.7 });
    w.after(4, () => { bare = false; size.target = 1; w.sfx("prop.petal", at, { pitch: 1.5, gain: 0.5 }); });
  };
  w.prop("Ash rose bush", [at.x - 0.15, at.y + 0.3, 0.02], 0.66, () => { if (bare) { hedge.rotation.y += 0.05; w.sfx("prop.petal", at, { gain: 0.3 }); } else shed(); });
  return { shed };
}
