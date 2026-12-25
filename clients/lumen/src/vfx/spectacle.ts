// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Effects that own the whole table: sweeps and the end of a match.
import { Vector3 } from "three";
import { Act } from "./act";
import type { Kit } from "./kit";
import { crackOpen } from "./strikes";
import { bump, clamp01, hdr, HUES, inCubic, inOut, inQuart, lerp, outBack, outCubic, part, smooth, V } from "./util";

type Sweep = (kit: Kit, at: Vector3) => Act;

/** A great translucent bell tolls three times. Each ring of sound burns to ash as it runs out. */
const bell: Sweep = (kit, at) => {
  const act = new Act(1.75, 3.1), p = kit.particles, b = kit.own(act, "bell"), clapper = kit.own(act, "flare"), mouth = kit.own(act, "pillar");
  const gold = hdr(0xffd890, 1.9), violet = hdr(0x6a3cb8, 1.1), ash = hdr(0x8c8490), TOLL = [0.5, 0.98, 1.46], hang = V(at.x, 5.3, at.z + 0.1), SIZE = 2;
  b.colors(gold, violet);
  mouth.colors(gold, violet, 0.6);
  mouth.p.set(1.5, 0.75, 0.8, 0);
  clapper.colors(gold, violet, 0.5);
  act.span(0, 3, (_k, _dt, t) => kit.dim(0.55 * part(t, 0, 0.4) * (1 - part(t, 2.2, 3)), V(at.x, 2.4, at.z - 1), 0.85, hdr(0x0a0412)));
  act.span(0, 2.9, (_k, dt, t) => {
    const come = outCubic(part(t, 0, 0.45)), go = part(t, 2.0, 2.9), swing = Math.sin((t - 0.02) * Math.PI / 0.48) * 0.36 * part(t, 0.1, 0.5) * (1 - part(t, 1.6, 2.6));
    b.mesh.scale.setScalar(SIZE);
    // Swings around the yoke, not around the lip.
    b.mesh.rotation.set(0.12, 0, swing);
    b.mesh.position.set(0, -1.7 * SIZE, 0).applyEuler(b.mesh.rotation).add(hang);
    b.mesh.position.y += 1.6 * (1 - come);
    b.p.x = lerp(1.1, -0.3, come) + 1.5 * inCubic(go);
    b.fade = come * (1 - part(t, 2.6, 2.9));
    mouth.mesh.position.set(b.mesh.position.x, 0.03, b.mesh.position.z);
    mouth.mesh.scale.set(1.9, Math.max(0.1, b.mesh.position.y), 1);
    mouth.fade = 0.55 * come * (1 - go);
    if (t > 1.9) p.emit({ sprite: ["ash", "chip0"], mode: "tumble", add: 0, at: V(b.mesh.position.x, 3.6, b.mesh.position.z), box: V(1.7, 1.5, 1.4), n: dt * 150, up: [0, 0.6], life: [0.8, 1.6], size: [0.03, 0.08], a: gold.clone().multiplyScalar(0.5), b: ash, gravity: 1.4, turb: 0.4, spin: 6, floor: 2 });
  });
  TOLL.forEach((t0, i) => act.at(t0, () => {
    const low = V(at.x, 0.05, at.z), R = 7.5 + i * 2.2, last = i === 2;
    if (last || i === 0) kit.sound.sfx("sweep", { gain: last ? 1 : 0.55, pitch: last ? 0.8 : 1 });
    kit.shock(low, R, gold.clone().multiplyScalar(0.62 + i * 0.16), 1.05, 0.15, violet);
    kit.shock(low, R * 0.72, violet.clone().multiplyScalar(0.9), 1.2, 0.3, violet);
    kit.light(V(at.x, 2.2, at.z), gold, last ? 40 : 20, 0.7);
    // Ash falls out where the ring has passed: the ring eases out, so the delays do too.
    for (let r = 1; r < R - 0.4; r += 0.8) {
      const when = (-Math.log2(1 - r / R) / 10) * 1.05 + 0.05;
      p.emit({ sprite: ["ash", "chip1"], mode: "tumble", add: 0, at: low, n: 8 + r * 4.5, radius: r, rim: true, out: [0.6, 2], up: [0.5, 1.8], life: [0.9, 1.7], size: [0.03, 0.08], a: hdr(0xc8a880), b: ash, drag: 1.5, gravity: 1.5, turb: 0.3, spin: 7, floor: 2, delay: [when, when + 0.16] });
      p.emit({ sprite: "ember", at: low, n: 4 + r * 3, radius: r, rim: true, out: [0.4, 1.6], up: [0.3, 1.4], life: [0.5, 1.1], size: [0.022, 0.05], a: gold, b: hdr(0xd05a30, 1.2), drag: 1.5, turb: 0.3, delay: [when, when + 0.12] });
    }
    kit.ctx.shake(0.25 + i * 0.17);
    kit.ctx.flash(0.07 + i * 0.12, hdr(0xffe0a8));
  }));
  return act;
};

/** Lightning runs from node to node until the whole table is one net. */
const storm: Sweep = (kit, at) => {
  const act = new Act(1.25, 2), p = kit.particles, r = kit.rand, cyan = hdr(0x35e0ff, 2), pink = hdr(0xff2e9a, 2), white = hdr(0xe4f8ff, 3.4), red = hdr(0xff5a2a, 2);
  const COLS = 6, ROWS = 4, nodes: { at: Vector3; t: number }[] = [], links: [number, number, number][] = [];
  for (let z = 0; z < ROWS; z++) for (let x = 0; x < COLS; x++) {
    const pos = V((x / (COLS - 1) - 0.5) * 14 + r.range(-0.45, 0.45), 0.32, (z / (ROWS - 1) - 0.5) * 8.4 + 0.2 + r.range(-0.4, 0.4));
    const i = nodes.push({ at: pos, t: 0.22 + (Math.hypot(pos.x - at.x, pos.z - at.z) / 8.5) * 0.5 }) - 1;
    if (x) links.push([i - 1, i, r.next()]);
    if (z) links.push([i - COLS, i, r.next()]);
    if (x && z && r.next() < 0.4) links.push([i - COLS - 1, i, r.next()]);
  }
  act.span(0, 1.9, (_k, _dt, t) => kit.dim(0.55 * part(t, 0, 0.2) * (1 - part(t, 1.2, 1.9)), undefined, 0, hdr(0x030614)));
  act.span(0, 0.42, (k, _dt, t) => {
    const f = Math.floor(t * 28) * 0.41;
    for (const [w, c] of [[0.6, cyan], [0.24, white]] as const) kit.ribbons.lightning(V(at.x + 1.5, 12, at.z - 3), V(at.x, 0.1, at.z), { color: c, width: w, seed: 2 + f, alpha: 1 - k * k, branches: w > 0.5 ? 4 : 0 });
  });
  act.at(0.05, () => {
    kit.sound.sfx("sweep");
    kit.light(V(at.x, 2.5, at.z), cyan, 30, 0.9, 0.2);
    kit.flare(V(at.x, 0.6, at.z), { core: white, main: cyan }, 3.6, 0.35);
    kit.shock(V(at.x, 0.05, at.z), 9.5, cyan.clone().multiplyScalar(0.7), 0.95, 0.14, hdr(0x2a4cff, 1.2));
    crackOpen(kit, at, 2.6, white, cyan, 1.5, 1);
    kit.ctx.shake(0.6);
    kit.ctx.flash(0.27, hdr(0xb8f0ff));
  });
  act.span(0.18, 1.5, (_k, _dt, t) => {
    const tick = Math.floor(t * 22), fade = 1 - part(t, 1.0, 1.5);
    links.forEach(([a, b, s], i) => {
      const from = nodes[a], to = nodes[b], t0 = Math.max(from.t, to.t) - 0.04;
      if (t < t0 || (tick * 13 + i * 7) % 5 === 0) return;
      const fresh = 1 + 1.6 * (1 - part(t, t0, t0 + 0.16)), c = s < 0.32 ? pink : s < 0.42 ? red : cyan;
      kit.ribbons.lightning(from.at, to.at, { color: c, width: 0.12 * fresh, seed: s * 9 + tick * 0.31, alpha: fade * 0.5, branches: fresh > 1.5 ? 2 : 0, jag: 0.17 });
      kit.ribbons.lightning(from.at, to.at, { color: white, width: 0.022 * fresh, seed: s * 9 + tick * 0.31, alpha: fade * 0.4, branches: 0, jag: 0.17 });
    });
  });
  for (const n of nodes) {
    const c = r.next() < 0.3 ? pink : cyan;
    p.emit({ sprite: "streak", mode: "streak", at: n.at, n: 13, cone: 1.4, speed: [2, 6], life: [0.2, 0.55], size: [0.022, 0.045], stretch: 0.045, a: white, b: c, gravity: 9, drag: 2, floor: 1, delay: [n.t, n.t + 0.06] });
    p.emit({ sprite: "glow", at: n.at, n: 1 / Math.max(0.2, p.density), life: [0.3, 0.4], size: [0.6, 0.8], grow: 0.4, a: c, delay: [n.t, n.t] });
    p.emit({ sprite: "ring", mode: "flat", at: n.at.clone().setY(0.06), n: 1 / Math.max(0.2, p.density), life: [0.4, 0.5], size: [0.16, 0.16], grow: 3.6, a: c, alpha: 0.5, delay: [n.t, n.t] });
    p.emit({ sprite: ["smoke0", "smoke2"], add: 0, at: n.at, n: 3, up: [0.3, 0.8], out: [0.1, 0.4], life: [0.7, 1.2], size: [0.16, 0.26], grow: 2.1, a: hdr(0x4a5268), alpha: 0.45, spin: 0.6, delay: [n.t + 0.1, n.t + 0.3] });
  }
  act.at(0.55, () => kit.ctx.shake(0.4));
  return act;
};

/** A black hole opens over the centre and drinks the table. */
const horizon: Sweep = (kit, at) => {
  const act = new Act(1.45, 3), p = kit.particles, eye = V(at.x, 1.7, at.z + 0.7), END = 2.35;
  const pale = hdr(0xffdcb0, 2.1), violet = hdr(0x7a50ff, 1.6), ice = hdr(0x9accff, 2);
  const hole = kit.own(act, "hole"), rays = kit.own(act, "rays"), well = kit.own(act, "glow");
  rays.through = hole.through = true;
  hole.colors(pale, violet);
  rays.colors(violet, hdr(0x241470, 1), 0.7);
  well.colors(violet, hdr(0x1c1060, 1), 0.7);
  well.mesh.position.set(at.x, 0.03, at.z);
  hole.mesh.position.copy(eye);
  act.at(0, () => {
    kit.sound.sfx("sweep", { pitch: 0.7 });
    for (const [rad, d] of [[4, 0.2], [7, 0.5], [10, 0.8]] as const) {
      p.emit({ sprite: "streak", mode: "streak", at: V(at.x, 0.25, at.z), n: 130, radius: rad, spinOut: 1.5, up: [0.1, 0.9], life: [0.7, 1.1], size: [0.018, 0.038], stretch: 0.035, a: violet, b: pale, to: eye, pull: 2.4, swirl: 3.8, fadeIn: 0.2, delay: [d * 0.4, d + 0.7] });
      p.emit({ sprite: ["chip0", "chip1", "shard0", "shard1"], mode: "tumble", add: 0, at: V(at.x, 0.15, at.z), n: 40, radius: rad, up: [0.2, 1.2], life: [0.8, 1.2], size: [0.04, 0.11], grow: 0.25, a: hdr(0xa8a4d0), b: hdr(0x5a4a9c), to: eye, pull: 2.7, swirl: 3.4, spin: 9, delay: [d * 0.4, d + 0.7] });
      p.emit({ sprite: ["wisp0", "wisp1", "smoke1"], at: V(at.x, 0.3, at.z), n: 26, radius: rad, rim: true, life: [0.9, 1.3], size: [0.4, 0.8], grow: 0.2, a: hdr(0x4a3cc8, 1), b: ice, alpha: 0.4, to: eye, pull: 2.2, swirl: 3.2, fadeIn: 0.3, delay: [d * 0.3, d + 0.5] });
    }
    kit.light(eye, violet, 26, 2.3, 1.9);
  });
  act.span(0, 3, (_k, _dt, t) => kit.dim(0.72 * smooth(part(t, 0, 0.6)) * (1 - part(t, END, 2.95)), eye, 0.95, hdr(0x03020c)));
  act.span(0.05, END, (_k, _dt, t) => {
    const grow = outBack(part(t, 0.05, 0.95), 0.8), fall = inQuart(part(t, END - 0.42, END));
    hole.mesh.scale.setScalar(Math.max(0.001, 8.6 * grow * (1 - fall)));
    hole.p.set(0.5 + 0.2 * Math.sin(t), 1.25, 1, -0.22);
    hole.k = 0.5 + 0.7 * part(t, 0.4, 1.3) + fall;
    hole.fade = part(t, 0.05, 0.25);
    rays.mesh.quaternion.copy(kit.ctx.camera.quaternion);
    rays.mesh.position.copy(eye).y -= 0.1;
    rays.mesh.scale.setScalar(10 * grow * (1 - fall));
    rays.fade = 0.7 * part(t, 0.2, 0.8);
    well.mesh.scale.setScalar(6 * grow);
    well.fade = part(t, 0.2, 0.8) * (1 - fall);
  });
  for (const t of [0.4, 0.8, 1.2, 1.6]) act.at(t, () => kit.ctx.shake(0.17));
  act.at(END, () => {
    kit.flare(eye, { core: pale, main: violet }, 4.4, 0.45);
    kit.shock(V(at.x, 0.06, at.z), 9, hdr(0xa890ff, 1.2), 0.8, 0.14, violet);
    kit.light(eye, violet, 40, 0.6);
    p.emit({ sprite: "streak", mode: "streak", at: eye, n: 70, cone: 3, speed: [4, 12], life: [0.25, 0.6], size: [0.02, 0.045], stretch: 0.045, a: pale, b: violet, drag: 3 });
    kit.ctx.shake(0.5);
    kit.ctx.flash(0.24, violet);
  });
  return act;
};

/** A sheet of light crosses the table from the near edge to the far one. */
const wall: Sweep = (kit, at) => {
  const act = new Act(0.95, 1.8), p = kit.particles, c = kit.own(act, "curtain"), foot = kit.own(act, "glow"), core = hdr(0xffefc4, 2), main = hdr(0xffb24a, 1.5);
  c.colors(core, main, 0.7);
  foot.colors(main, hdr(0xb04a18, 1), 0.4);
  act.at(0, () => {
    kit.sound.sfx("sweep");
    kit.ctx.shake(0.3);
  });
  act.span(0, 1.8, (_k, _dt, t) => kit.dim(0.38 * part(t, 0, 0.2) * (1 - part(t, 0.9, 1.7))));
  let puff = 0;
  act.span(0, 1.05, (k, dt) => {
    const z = lerp(7.2, -7.6, lerp(k, inOut(k), 0.35));
    c.mesh.position.set(at.x, 1.9, z);
    c.mesh.rotation.x = -0.32;
    c.mesh.scale.set(11.5, 1.95, 1);
    c.fade = clamp01(k * 8) * (1 - part(k, 0.85, 1));
    foot.mesh.position.set(at.x, 0.03, z);
    foot.mesh.scale.set(13, 1, 2.2);
    foot.fade = c.mesh.visible ? 0.9 * (1 - part(k, 0.85, 1)) : 0;
    p.emit({ sprite: "ember", at: V(at.x, 0.1, z), box: V(9.5, 0.05, 0.15), n: dt * 560, up: [0.6, 3.4], speed: [0, 0], life: [0.5, 1.3], size: [0.02, 0.055], a: core, b: main, drag: 1, turb: 0.35 });
    p.emit({ sprite: "glint", at: V(at.x, 0.4, z), box: V(9.5, 0.4, 0.1), n: dt * 130, up: [0.2, 1], life: [0.3, 0.8], size: [0.08, 0.22], a: core, b: main });
    puff += dt;
    if (puff > 0.1) {
      puff = 0;
      kit.light(V(at.x, 1.6, z), main, 16, 0.3);
    }
  });
  return act;
};

const SWEEPS: Record<string, Sweep> = { bell, storm, horizon };

export function sweep(kit: Kit, id: string | undefined, at: Vector3): Promise<void> {
  if (!kit.calm) return kit.play((id && Object.hasOwn(SWEEPS, id) ? SWEEPS[id] : wall)(kit, at));
  // Without motion: the table dims and one soft ring passes.
  const act = new Act(0.6, 1.3), hue = id === "bell" ? HUES.W : id === "storm" ? HUES.U : id === "horizon" ? HUES.B : HUES.W;
  kit.sound.sfx("sweep");
  act.span(0, 1.3, (k) => kit.dim(0.5 * bump(k, 0.35)));
  act.at(0.1, () => {
    kit.shock(V(at.x, 0.05, at.z), 8, hue.main, 1.1, 0.3, hue.deep);
    kit.particles.emit({ sprite: "ash", mode: "tumble", add: 0, at: V(at.x, 0.2, at.z), box: V(8, 0.1, 5), n: 60, up: [0.2, 0.7], life: [0.7, 1.1], size: [0.02, 0.05], a: hdr(0xb0a6a0), spin: 2 });
  });
  return kit.play(act);
}

/* -------------------------------------------------------------- finale -- */

export function victory(kit: Kit, won: boolean | null) {
  const p = kit.particles, calm = kit.calm, LONG = 7.5, act = new Act(0, LONG);
  if (won) {
    const gold = HUES.W, colors = [0xffcf5a, 0xff7a6a, 0x6ab8ff, 0x8fe08a, 0xd59cff, 0xffffff];
    const seal = kit.own(act, "seal"), rays = kit.own(act, "rays");
    rays.through = true;
    seal.colors(gold.main, gold.deep, 0.5);
    seal.p.set(12, 0.0055, 0, 0);
    seal.mesh.position.set(0, 0.04, 1);
    rays.colors(gold.main, hdr(0xff8a2a, 1), 0.65);
    act.span(0, LONG, (_k, _dt, t) => {
      const out = 1 - part(t, LONG - 1.6, LONG);
      seal.k = outCubic(part(t, 0.1, 1.2));
      seal.fade = out * 0.9;
      seal.mesh.scale.setScalar(5.6 * (0.75 + 0.25 * outBack(part(t, 0.1, 0.9))));
      rays.mesh.position.set(0, 0.6, -3.6);
      rays.mesh.quaternion.copy(kit.ctx.camera.quaternion);
      rays.mesh.scale.setScalar(12);
      rays.fade = part(t, 0.2, 1) * out * 0.5;
    });
    // Radiant pillars rise in pairs from the back to the front.
    for (let i = 0; i < 10; i++) {
      const beam = kit.own(act, "pillar"), side = i % 2 ? 1 : -1, row = i >> 1, t0 = 0.12 + row * 0.13;
      beam.colors(gold.core, row % 2 ? gold.main : HUES.M.main, 0.42);
      beam.p.set(1, 1.35, 0.6, 0);
      beam.mesh.position.set(side * (7.6 + (row % 2) * 1.5), 0.02, -6 + row * 2.4);
      act.span(t0, LONG, (_k, _dt, t) => {
        beam.fade = part(t, t0, t0 + 0.3) * (0.75 + 0.25 * Math.sin(t * 2 + i)) * (1 - part(t, LONG - 1.8, LONG - 0.2));
        beam.mesh.scale.set(0.95 * outBack(part(t, t0, t0 + 0.5)), 10, 1);
      });
      act.at(t0, () => {
        kit.shock(beam.mesh.position.clone().setY(0.05), 2, gold.main.clone().multiplyScalar(0.6), 0.6);
        p.emit({ sprite: "streak", mode: "streak", at: beam.mesh.position, n: 26, radius: 0.5, up: [4, 11], speed: [0, 0], life: [0.4, 0.9], size: [0.025, 0.05], stretch: 0.06, a: gold.core, b: gold.main, drag: 1.4 });
      });
    }
    act.at(0.05, () => {
      kit.shock(V(0, 0.06, 1), 11, gold.main.clone().multiplyScalar(0.8), 1.1, 0.14, gold.deep);
      kit.light(V(0, 3, 0), gold.main, 40, 1.8, 0.3);
      kit.ctx.flash(0.24, hdr(0xffe6b0));
      kit.ctx.shake(0.35);
    });
    const volley = (t: number, x: number, z: number) => act.at(t, () => {
      for (const c of colors) p.emit({ sprite: c === 0xffffff ? "star" : "paper", mode: "tumble", add: 0, at: V(x, 0.3, z), n: 17, dir: V(-Math.sign(x) * 0.55, 1, -0.1), cone: 0.42, speed: calm ? [3, 6] : [7, 14], life: [2.2, 4], size: [0.055, 0.1], a: hdr(c, 1.05), drag: 1.7, gravity: 3, turb: 0.55, spin: 8, floor: 2 });
      kit.flare(V(x, 0.6, z), gold, 1.6, 0.3);
      kit.light(V(x, 1.4, z), gold.main, 18, 0.4);
    });
    volley(0.35, -8.4, 4.4); volley(0.5, 8.4, 4.4); volley(1.35, -8.4, -3); volley(1.5, 8.4, -3); volley(2.6, -8.4, 4.4); volley(2.75, 8.4, 4.4);
    act.at(0.4, () => {
      p.emit({ sprite: ["petal", "petal2"], mode: "tumble", add: 0, at: V(0, 8, -0.5), box: V(10, 1.5, 6), n: 170, speed: [0, 0.4], life: [3.4, 5.4], size: [0.07, 0.13], a: hdr(0xffc8c4, 1.05), b: hdr(0xffedd0), drag: 1.4, gravity: 2.5, turb: 0.7, spin: 3, floor: 2, delay: [0, 2.6] });
      p.emit({ sprite: "glint", at: V(0, 0.2, 0), box: V(9, 0.1, 5.5), n: 150, up: [0.6, 2.2], life: [1, 2.4], size: [0.05, 0.17], a: gold.core, b: gold.main, turb: 0.2, delay: [0, 4.4] });
    });
  } else if (won === false) {
    act.span(0, LONG, (_k, _dt, t) => kit.dim(0.68 * smooth(part(t, 0, 2)) * (1 - part(t, LONG - 1.6, LONG)), V(0, 0, 1), calm ? 0 : 1.15, hdr(0x05060c)));
    act.at(0, () => {
      kit.shock(V(0, 0.05, 1.5), 8, hdr(0x8a96b8, 0.5), 1.6, 0.3, hdr(0x2a3350, 1));
      p.emit({ sprite: ["ash", "chip0", "chip1"], mode: "tumble", add: 0, at: V(0, 7, 0), box: V(10, 2, 6), n: 380, speed: [0, 0.2], life: [3.6, 5.6], size: [0.025, 0.075], a: hdr(0xb4b0b8), b: hdr(0x6c6a78), drag: 1.8, gravity: 2.4, turb: 0.8, spin: 2, floor: 2, delay: [0, 2.8] });
      p.emit({ sprite: ["smoke0", "smoke1", "smoke2", "smoke3"], add: 0, at: V(0, 0.2, 0), box: V(9, 0.1, 5.5), n: 46, out: [0, 0.3], life: [3, 4.6], size: [0.9, 1.6], grow: 1.4, a: hdr(0x59607a), b: hdr(0x2c3044), alpha: 0.55, spin: 0.12, fadeIn: 0.35, delay: [0.2, 2.6] });
      p.emit({ sprite: "ember", at: V(0, 0.1, 1), box: V(8, 0.05, 5), n: 70, up: [0.2, 0.9], life: [1.4, 2.8], size: [0.018, 0.035], a: hdr(0xff8a4a, 2.2), b: hdr(0x7a1c10, 1), turb: 0.4, delay: [0.2, 4] });
    });
  } else {
    act.at(0, () => {
      kit.shock(V(0, 0.05, 1), 9, HUES.C.main.clone().multiplyScalar(0.6), 1.4, 0.2, HUES.C.deep);
      p.emit({ sprite: "glint", at: V(0, 0.3, 0), box: V(9, 0.3, 5.5), n: 120, up: [0.3, 1.2], life: [1.4, 2.8], size: [0.05, 0.14], a: HUES.C.core, b: HUES.U.main, turb: 0.3, delay: [0, 3.4] });
    });
  }
  void kit.play(act);
}
