// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The four signature entrances and the grand one for everybody else.
// Beats: anticipation, spectacle, one hard accent, settle. The accent always lands on the card.
import { CatmullRomCurve3, Matrix4, Vector3 } from "three";
import type { CardObject } from "../contracts";
import { Act } from "./act";
import { Rest, type Kit } from "./kit";
import { flourish, slam, tip } from "./passage";
import { crackOpen } from "./strikes";
import { bump, clamp01, hdr, HUES, hueOf, inCubic, inOut, inQuart, lerp, outBack, outCubic, outExpo, part, smooth, V, type HueKey } from "./util";

type Entrance = (kit: Kit, rest: Rest, mine: boolean) => Act;
const pan = (at: Vector3) => ({ pan: clamp01(at.x / 18 + 0.5) * 2 - 1 });

/** The last fall: from `top` above the table to rest, with a squash that rings out. */
function land(kit: Kit, act: Act, rest: Rest, t0: number, hit: number, settle: number, top: number, lean: number, big = 0.35) {
  const { card, at } = rest, { group } = card;
  act.span(t0, hit, (k) => {
    const e = inQuart(k);
    group.position.set(at.x, lerp(at.y + top, at.y, e), at.z);
    group.scale.copy(rest.scale).multiplyScalar(1 + big * (1 - e));
    tip(rest, lean * (1 - e), 0);
  });
  act.span(hit, settle, (k) => {
    const ring = Math.sin(k * Math.PI * 3) * (1 - k) ** 2;
    group.position.set(at.x, at.y + Math.max(0, ring) * 0.16, at.z);
    group.scale.copy(rest.scale).multiplyScalar(1 - ring * 0.07);
    tip(rest, 0, ring * 0.05);
    kit.heat(card, (1 - k) ** 3 * 0.9, hdr(0xffffff));
    if (k === 1) rest.settle();
  });
  act.finally(() => rest.settle());
}

/* --------------------------------------------------------------- titan -- */

const titan: Entrance = (kit, rest) => {
  const { at, card } = rest, { group } = card, p = kit.particles, gold = HUES.W;
  const act = new Act(2.3, 3.4), low = at.clone().setY(0.1), HIT = 1.62, stone = hdr(0x9a8462);
  const amber = hdr(0xffb648, 2.2), fire = hdr(0xd8581a, 1.3);

  act.at(0, () => {
    kit.sound.sfx("signature.rise", pan(at));
    p.emit({ sprite: ["chip0", "chip1"], mode: "tumble", add: 0, at: low, n: 40, radius: 2.6, up: [0.6, 2.2], life: [0.7, 1.5], size: [0.015, 0.045], a: stone, gravity: 3.2, spin: 8, floor: 1, delay: [0.05, 1] });
    p.emit({ sprite: "ember", at: low, n: 90, radius: 3, up: [0.8, 3], life: [0.9, 1.9], size: [0.02, 0.05], a: gold.core, b: fire, turb: 0.35, drag: 0.6, delay: [0.2, 1.7] });
  });
  // The card is lifted and shown to the player.
  act.span(0, 0.55, (k) => {
    const e = inOut(k);
    group.position.lerpVectors(rest.from, V(at.x, at.y + 2.1, at.z), e);
    group.scale.copy(rest.scale).multiplyScalar(1 + 0.35 * e);
    tip(rest, 0.55 * e, 0);
  });
  act.span(0.55, 1.38, (k, _dt, t) => {
    group.position.set(at.x + Math.sin(t * 41) * 0.014, at.y + 2.1 + 0.22 * Math.sin(k * Math.PI * 0.5), at.z);
    kit.heat(card, 0.22 * smooth(k), gold.core);
  });
  act.span(1.38, 1.5, (k) => {
    group.position.y = at.y + 2.32 + 0.5 * outCubic(k);
    tip(rest, 0.55 + 0.15 * k, 0);
  });
  land(kit, act, rest, 1.5, HIT, 2.12, 2.82, 0.7);

  // The table splits; heat grows until the slam and dies slowly.
  const crack = kit.own(act, "crack");
  crack.colors(hdr(0xffc860, 2.2), hdr(0xff6a14, 1.3));
  crack.mesh.position.set(at.x, 0.026, at.z);
  crack.mesh.rotation.y = 0.6;
  crack.mesh.scale.setScalar(4.3);
  act.span(0.08, 3.4, (k, _dt, t) => {
    crack.k = t < HIT ? 0.72 * outCubic(part(t, 0.08, 1.2)) : 0.72 + 0.28 * outExpo(part(t, HIT, HIT + 0.35));
    crack.p.x = t < HIT ? 0.3 + 0.6 * part(t, 0.1, 1.4) : 1 - 0.97 * part(t, HIT, 2.7);
    crack.fade = 1 - part(k, 0.82, 1);
  });
  // Light escapes upward through the fissures.
  for (let i = 0; i < 7; i++) {
    const beam = kit.own(act, "pillar"), a = (i / 7) * Math.PI * 2 + 0.4, r = kit.rand.range(1.2, 2.5), t0 = 0.35 + i * 0.09;
    beam.colors(gold.core, amber, 0.3);
    beam.p.set(0.55, 1.35, 0.7, 0);
    beam.mesh.position.set(at.x + Math.cos(a) * r, 0.02, at.z + Math.sin(a) * r * 0.8);
    act.span(t0, 2.35, (_k, _dt, t) => {
      beam.fade = part(t, t0, t0 + 0.35) * (1 - part(t, 1.7, 2.35)) * 0.8;
      beam.mesh.scale.set(0.5, 2.8 + 2 * part(t, t0, 1.6), 1);
    });
  }
  for (const [t, n, s] of [[0.42, 6, 0.26], [0.72, 7, 0.36], [1.02, 6, 0.3]] as const) act.at(t, () => {
    kit.rocks.slabs(at, n, 1.5 + t * 0.9, { size: s, tint: stone, glow: 1.4, life: 2.9 - t });
    kit.rocks.throw(at, 5, { size: [0.05, 0.13], speed: [0.8, 2.4], up: [3, 5.6], radius: 1.5 + t * 0.8, tint: stone, glow: 1, life: 1.3 });
    p.emit({ sprite: ["smoke0", "smoke1", "smoke3"], add: 0, at: low, n: 14, radius: 1.5 + t * 0.9, rim: true, out: [0.4, 1.4], up: [0.4, 1.3], life: [0.7, 1.4], size: [0.2, 0.42], grow: 2.2, a: hdr(0xc9ac84), b: hdr(0x83715c), alpha: 0.5, drag: 2, spin: 0.8 });
    kit.ctx.shake(0.22);
  });
  // Roots heave over the edge of the pit and reach for the card.
  const roots = Array.from({ length: 11 }, (_, i) => ({
    a: (i / 11) * Math.PI * 2 + kit.rand.range(-0.2, 0.2), c: kit.rand.sign() * kit.rand.range(0.5, 1.2), h: kit.rand.range(0.7, 1.25), w: kit.rand.range(0.1, 0.19), t: kit.rand.range(0.45, 0.8), r: kit.rand.range(1.5, 2),
  }));
  const bark = hdr(0x7a5232), sap = hdr(0xffc04a, 1.7);
  act.span(0.4, 2.75, (_k, _dt, t) => {
    for (const r of roots) {
      const grow = outCubic(part(t, r.t, r.t + 0.85)) * (1 - inCubic(part(t, 2.0, 2.7)));
      if (grow <= 0.01) continue;
      const pts: Vector3[] = [], clench = part(t, HIT - 0.1, HIT + 0.05) * 0.25;
      for (let i = 0; i <= 22; i++) {
        const q = (i / 22) * grow, a = r.a + r.c * q * q * 1.1 + Math.sin(q * 7 + t * 2.5 + r.a) * 0.07 * q, d = r.r + 0.35 * Math.sin(q * Math.PI) - q * (0.95 + clench);
        pts.push(V(at.x + Math.cos(a) * d, -0.05 + Math.sin(q * Math.PI * 0.86) * r.h * (1 - clench), at.z + Math.sin(a) * d));
      }
      kit.ribbons.line(pts, { style: "vine", color: bark, tint: sap, width: r.w * 1.25, end: 0.018, seed: r.t });
    }
  });
  // The carved sun climbs out of the ground behind the card.
  const sun = kit.own(act, "sun"), rays = kit.own(act, "rays"), sz = at.z - 1.55;
  sun.colors(hdr(0xffd070, 1.8), hdr(0xff8a20, 1.1));
  rays.colors(hdr(0xffd890, 0.9), hdr(0xff8c1c, 0.6));
  act.span(0.5, 2.9, (_k, _dt, t) => {
    const up = outBack(part(t, 0.5, 1.4), 1.1), go = part(t, 2.05, 2.85);
    for (const [m, z] of [[sun.mesh, 0], [rays.mesh, -0.08]] as const) {
      m.position.set(at.x, lerp(-2.5, 1.95, up) + 0.5 * inCubic(go), sz + z);
      m.rotation.set(-0.72, 0, 0);
    }
    sun.mesh.rotateZ(-0.9 + 0.55 * up + t * 0.12);
    sun.mesh.scale.setScalar(2.15 * (1 + 0.12 * go));
    rays.mesh.scale.setScalar(5.6 * (0.55 + 0.45 * up));
    sun.k = 0.35 + 0.65 * part(t, 0.9, 1.5) + 0.5 * bump(part(t, HIT - 0.05, HIT + 0.6), 0.15);
    sun.fade = 1 - smooth(go);
    rays.fade = part(t, 0.7, 1.4) * (1 - go) * (0.8 + 0.5 * bump(part(t, HIT, HIT + 0.5), 0.1));
  });
  act.at(0.6, () => kit.light(V(at.x, 1.4, at.z), amber, 15, 1.4, 1.05));
  act.at(HIT, () => {
    kit.sound.sfx("signature.hit", pan(at));
    slam(kit, at, 1.7);
    kit.shock(at.clone().setY(0.05), 7, hdr(0xffd88a, 1.4), 0.95, 0.3, hdr(0xc9a040, 1.2));
    kit.flare(V(at.x, 0.5, at.z), gold, 2.8, 0.36);
    kit.light(V(at.x, 1.8, at.z), gold.main, 26, 0.7);
    p.emit({ sprite: ["leaf", "leaf2"], mode: "tumble", add: 0, at: low, n: 80, radius: 1, out: [2, 6.5], up: [2.4, 6], life: [1.1, 2], size: [0.08, 0.15], a: hdr(0xa8dc58), b: hdr(0xd8b04a), drag: 2, gravity: 2.4, turb: 0.4, spin: 6, floor: 2 });
    p.emit({ sprite: "streak", mode: "streak", at: low, n: 70, radius: 0.8, out: [4, 10], up: [1.5, 7], life: [0.3, 0.75], size: [0.03, 0.06], stretch: 0.05, a: gold.core, b: amber, drag: 2.6, gravity: 6, floor: 1 });
    kit.ctx.shake(0.85);
    kit.ctx.flash(0.30, hdr(0xffe0a0));
  });
  return act;
};

/* ------------------------------------------------------------ spectral -- */

const basis = new Matrix4(), bx = new Vector3(), by = new Vector3(), bz = new Vector3();
const spectral: Entrance = (kit, rest, mine) => {
  const { at, card } = rest, { group } = card, p = kit.particles, side = at.x > 0.5 ? 1 : -1, far = mine ? 1 : -1;
  const act = new Act(2.3, 3.2), MEET = 1.36, HIT = 2.0, top = V(at.x, at.y + 1.25, at.z);
  const red = hdr(0xff2a4e, 2.2), violet = hdr(0x7a2ce0, 1.5), rose = hdr(0xffa6c4, 2.2), night = hdr(0x140616);

  act.at(0, () => {
    kit.sound.sfx("signature.rise", pan(at));
    p.emit({ sprite: "bat", mode: "flap", add: 0, at: rest.from, n: 16, radius: 0.4, out: [1.5, 4], up: [1, 3], life: [0.6, 1.1], size: [0.1, 0.18], a: hdr(0x5a2a6e), b: hdr(0x1c0c26), spin: 26, drag: 1 });
    // Two flights cross the whole table and wheel in above the card.
    for (const s of [-1, 1]) p.emit({
      sprite: "bat", mode: "flap", add: 0, at: V(s * side * 10.5, 2, -4.2 * far * s), box: V(2.5, 1.2, 2.6), n: 64, dir: V(-s * side, 0.04, 0.38 * far * s), cone: 0.18, speed: [9, 15],
      life: [1.25, 1.6], size: [0.26, 0.56], grow: 0.5, a: hdr(0x7a3aa0, 0.8), b: hdr(0x3a0f34), spin: 22, turb: 0.8, to: top, pull: 3, swirl: 2.6 * s, fadeIn: 0.12, delay: [0, 0.3],
    });
    p.emit({ sprite: ["smoke0", "smoke1", "smoke2", "smoke3"], add: 0, at: V(0, 0.15, 0), box: V(8.5, 0.1, 5), n: 60, out: [0, 0.5], up: [0, 0.25], life: [1.4, 2.4], size: [0.5, 0.95], grow: 1.6, a: hdr(0x6a3a78), b: hdr(0x2c1238), alpha: 0.38, spin: 0.35, fadeIn: 0.3, delay: [0, 0.6] });
  });
  act.span(0, 0.26, (k) => {
    group.position.lerpVectors(rest.from, top, outCubic(k));
    card.setDissolve(k, red);
    kit.heat(card, 0);
  });
  act.span(0.02, 2.5, (_k, _dt, t) => kit.dim(0.62 * part(t, 0.02, 0.4) * (1 - part(t, 1.95, 2.5)), at, lerp(1.6, 0.75, part(t, 0.2, 1.4)), hdr(0x1a0416)));

  // Blood moon over the far edge.
  const moon = kit.own(act, "moon"), wash = kit.own(act, "glow");
  moon.colors(hdr(0xff5a4a, 1.5), hdr(0xb0102e, 1.15));
  act.span(0, 2.8, (_k, _dt, t) => {
    moon.mesh.position.set(-side * 3.2, 0.3 + 0.7 * outCubic(part(t, 0, 1.3)), -5.7 + 0.7 * outCubic(part(t, 0, 1.3)));
    moon.mesh.scale.setScalar(4.4);
    moon.fade = part(t, 0.05, 0.5) * (1 - part(t, 2.05, 2.7));
  });
  wash.colors(red, violet, 0.55);
  wash.mesh.position.set(at.x, 0.03, at.z);
  act.span(0.5, 3, (_k, _dt, t) => {
    wash.fade = part(t, 0.5, 1.4) * (1 - part(t, 2, 3));
    wash.mesh.scale.setScalar(lerp(1.5, 3.8, outCubic(part(t, 1.2, HIT))));
  });

  // The apparition: enters over the far corner, banks across the table, folds into the card.
  const ghost = kit.own(act, "wraith"), cast = kit.own(act, "wraith");
  ghost.colors(hdr(0xff8ab8, 1.5), hdr(0x8a1f8c, 0.9));
  cast.colors(hdr(0), hdr(0));
  cast.mesh.renderOrder = 6;
  const curve = new CatmullRomCurve3([
    V(-side * 13, 4.6, -6.2 * far), V(-side * 6.6, 2.8, -2.4 * far), V(side * 0.6, 2.2, 0.9 * far), V(at.x * 0.5 + side * 4.6, 2.5, at.z * 0.5 + 0.8 * far), V(at.x + side * 2.6, 2.4, at.z - 2.1 * far), V(at.x, at.y + 1.5, at.z),
  ], false, "centripetal");
  const pos = V(), ahead = V(), heading = V(), old = V();
  act.span(0.08, MEET + 0.18, (_k, dt, t) => {
    const k = part(t, 0.08, MEET + 0.18), e = lerp(k, smooth(k), 0.5);
    curve.getPointAt(e, pos);
    curve.getPointAt(Math.min(1, e + 0.03), ahead);
    if (e < 0.96) heading.subVectors(ahead, pos).normalize();
    bz.copy(kit.ctx.camera.position).sub(pos).normalize().lerp(V(0, 1, 0), 0.45);
    // Bank into the turn.
    const bank = heading.x * old.z - heading.z * old.x;
    old.lerp(heading, clamp01(dt * 7));
    by.copy(heading);
    bx.crossVectors(by, bz).normalize();
    bz.crossVectors(bx, by).applyAxisAngle(by, clamp01(Math.abs(bank)) * Math.sign(bank) * 0.55);
    bx.crossVectors(by, bz);
    basis.makeBasis(bx, by, bz);
    const near = part(t, MEET - 0.28, MEET + 0.18), size = 2.05 * (1 - 0.82 * inCubic(near));
    for (const g of [ghost, cast]) {
      g.mesh.quaternion.setFromRotationMatrix(basis);
      g.mesh.scale.setScalar(size);
      g.mesh.position.copy(pos);
      g.k = t * 11 + 1;
      g.p.x = lerp(-0.25, 0.75, near);
    }
    cast.mesh.position.set(pos.x + 0.7, 0.07, pos.z + 0.5);
    cast.mesh.rotation.x = -Math.PI / 2;
    cast.mesh.scale.z = 0.01;
    ghost.fade = part(t, 0.08, 0.25) * (1 - part(t, MEET + 0.05, MEET + 0.18));
    cast.fade = 0.9 * part(t, 0.08, 0.25) * (1 - near);
    p.emit({ sprite: ["wisp0", "wisp1"], at: pos, n: dt * 120, box: V(1.6, 0.1, 1.2), speed: [0.1, 0.5], life: [0.4, 0.9], size: [0.2, 0.5], grow: 1.3, a: hdr(0xd03a90, 1.2), b: hdr(0x5a1cb0, 1), alpha: 0.5, drag: 1 });
    p.emit({ sprite: "ember", at: pos, n: dt * 160, box: V(2.4, 0.2, 1.2), speed: [0.1, 0.8], life: [0.5, 1.2], size: [0.02, 0.05], a: rose, b: red, gravity: 0.7, turb: 0.3 });
  });
  act.at(MEET - 0.02, () => {
    kit.light(top, red, 24, 1.1, 0.35);
    p.emit({ sprite: "bat", mode: "flap", add: 0, at: top, n: 34, radius: 1.5, rim: true, spinOut: 5, life: [0.45, 0.7], size: [0.16, 0.3], grow: 0.4, a: hdr(0x8a2a5c), b: hdr(0x2a0a2c), spin: 28, to: top, pull: 1.6, swirl: 4, fadeIn: 0.15 });
  });
  // The card condenses out of the swarm.
  act.span(MEET, HIT - 0.12, (k, dt, t) => {
    group.position.set(at.x, top.y + 0.3 * Math.sin(k * Math.PI * 0.5), at.z);
    group.scale.copy(rest.scale).multiplyScalar(lerp(0.75, 1.32, outCubic(k)));
    tip(rest, 0.5 * outCubic(k), 0.25 * (1 - k) * Math.sin(t * 9));
    card.setDissolve(1 - outCubic(k), red);
    kit.heat(card, 0.55 * (1 - k), rose);
    p.emit({ sprite: ["wisp0", "smoke1"], at: group.position, n: dt * 90, radius: 0.8, rim: true, up: [0.2, 0.9], life: [0.3, 0.6], size: [0.2, 0.36], a: hdr(0xff3a6a, 1.1), b: violet, alpha: 0.55 });
  });
  land(kit, act, rest, HIT - 0.12, HIT, 2.28, 1.55, 0.5, 0.32);
  act.at(HIT, () => {
    kit.sound.sfx("signature.hit", pan(at));
    kit.shock(at.clone().setY(0.05), 6, hdr(0xff4a70, 1.3), 0.85, 0.24, violet);
    kit.flare(V(at.x, 0.45, at.z), { core: rose, main: red }, 2.9, 0.42);
    kit.light(V(at.x, 1.5, at.z), red, 38, 0.8);
    p.emit({ sprite: "bat", mode: "flap", add: 0, at: at.clone().setY(0.4), n: 46, radius: 0.6, out: [3, 7.5], up: [1.4, 4.5], life: [0.7, 1.2], size: [0.2, 0.36], a: hdr(0x5a2466), b: hdr(0x1c0820), spin: 24, drag: 0.8, turb: 0.7 });
    p.emit({ sprite: ["petal", "petal2"], mode: "tumble", add: 0, at: at.clone().setY(0.3), n: 48, radius: 0.7, out: [1.4, 4.4], up: [1.6, 4], life: [1, 1.9], size: [0.07, 0.13], a: hdr(0xe0183c, 1.1), b: hdr(0x7a0a24), drag: 2.2, gravity: 2.2, turb: 0.3, spin: 6, floor: 2 });
    p.emit({ sprite: ["smoke0", "smoke2", "smoke3"], add: 0, at: at.clone().setY(0.1), n: 30, radius: 0.7, rim: true, out: [2, 5], up: [0.1, 0.6], life: [0.7, 1.2], size: [0.24, 0.46], grow: 2.2, a: hdr(0x6a2a5e), b: night, alpha: 0.6, drag: 3, spin: 0.9 });
    kit.ctx.shake(0.55);
    kit.ctx.flash(0.21, hdr(0xff6a8a));
  });
  return act;
};

/* --------------------------------------------------------------- storm -- */

const storm: Entrance = (kit, rest) => {
  const { at, card } = rest, { group } = card, p = kit.particles, rib = kit.ribbons, r = kit.rand;
  const act = new Act(2.3, 2.9), STRIKE = 1.12, HIT = 1.95, top = V(at.x, at.y + 1.5, at.z);
  const cyan = hdr(0x35e0ff, 2.1), blue = hdr(0x2a5cff, 1.6), pink = hdr(0xff2e9a, 2), white = hdr(0xdff6ff, 3.6);

  act.at(0, () => kit.sound.sfx("signature.rise", pan(at)));
  act.span(0, 2.4, (_k, _dt, t) => kit.dim(0.6 * part(t, 0, 0.25) * (1 - part(t, 1.9, 2.4)), at, 0.75, hdr(0x030818)));
  // Curtains of signs fall over the whole table and pile up around the card.
  const strips = Array.from({ length: 58 }, (_, i) => {
    const near = i % 3 === 0, a = r.range(0, 6.28), d = near ? r.range(1.1, 2.3) : r.range(2.6, 9);
    return { x: near ? at.x + Math.cos(a) * d : r.range(-10, 10), z: near ? at.z + Math.sin(a) * d * 0.8 : r.range(-7, 5), t: r.range(-0.1, 0.8), v: r.range(9, 16), l: r.range(2.2, 4.6), w: r.range(0.075, 0.14), c: r.next() < 0.3 ? pink : cyan, s: r.next() };
  });
  act.span(0, 2.2, (_k, _dt, t) => {
    const fade = 1 - part(t, 1.55, 2.2);
    for (const s of strips) {
      const y = 8 - ((t - s.t) * s.v), low = Math.max(0.03, y), high = Math.min(8, y + s.l);
      if (t < s.t || high <= low + 0.05) continue;
      rib.line([V(s.x, high, s.z), V(s.x, (high + low) / 2, s.z), V(s.x, low, s.z)], { style: "glyph", color: s.c, tint: blue, width: s.w, alpha: fade * 0.95, seed: s.s });
      if (y < 0.4 && y > 0) p.emit({ sprite: "square", mode: "flat", at: V(s.x, 0.05, s.z), n: 0.7, radius: 0.1, out: [0.4, 1.6], life: [0.25, 0.5], size: [0.03, 0.07], a: s.c, drag: 3 });
    }
  });
  // The card flickers like a bad signal, then hangs in the air.
  act.span(0, 0.4, (k) => {
    group.position.lerpVectors(rest.from, top, outCubic(k));
    tip(rest, 0.5 * outCubic(k), 0);
  });
  act.span(0.1, STRIKE, (k, _dt, t) => {
    const tick = Math.floor(t * 24), on = kit.calm ? 1 : ((tick * 7919) % 11) / 11;
    card.setDissolve(0.62 + 0.16 * on - 0.12 * k, cyan);
    kit.heat(card, 0.16 + 0.3 * on * on, cyan);
    if (t > 0.4) {
      const glitch = tick % 5 === 0 ? 0.12 : 0;
      group.position.set(top.x + (on - 0.5) * glitch, top.y + Math.sin(t * 5) * 0.05, top.z);
      group.scale.copy(rest.scale).multiplyScalar(1.28);
      group.scale.x *= 1 + glitch * 0.8;
    }
  });
  const bolt = (t0: number, hold: number, from: Vector3, to: Vector3, width: number, color = cyan) => {
    const seed = r.range(1, 9);
    act.span(t0, t0 + hold, (k, _dt, t) => {
      const flick = Math.floor(t * 26), a = (1 - k) ** 0.7 * (flick % 3 === 2 ? 0.5 : 1);
      rib.lightning(from, to, { color, width, end: width * 0.8, seed: seed + flick * 0.37, alpha: a, branches: 3 });
      rib.lightning(from, to, { color: white, width: width * 0.42, seed: seed + flick * 0.37, alpha: a, branches: 0 });
    });
  };
  [[-8.2, -5], [8.2, 5], [8.2, -5], [-8.2, 5]].forEach(([x, z], i) => {
    const t0 = 0.34 + i * 0.17, foot = V(x, 0.05, z), hue = i % 2 ? pink : cyan;
    bolt(t0, 0.24, V(x * 0.8 + r.range(-1, 1), 10, z - 2), foot, 0.36, hue);
    act.at(t0, () => {
      kit.light(foot.clone().setY(1.4), hue, 24, 0.3);
      kit.shock(foot, 2.6, hue.clone().multiplyScalar(0.7), 0.5);
      crackOpen(kit, foot, 1.3, hdr(0xc8f6ff, 2), hue, 0.9, 1);
      kit.flare(foot.clone().setY(0.4), { core: white, main: hue }, 1.7, 0.25);
      p.emit({ sprite: "streak", mode: "streak", at: foot, n: 26, up: [2, 7], out: [1, 5], life: [0.25, 0.6], size: [0.025, 0.05], stretch: 0.04, a: white, b: hue, gravity: 14, drag: 1.5, floor: 1 });
      kit.ctx.shake(0.18);
      kit.ctx.flash(0.08, hue);
    });
    // Afterwards each corner feeds the cage.
    act.span(t0 + 0.2, STRIKE + 0.1, (_k, _dt, t) => rib.lightning(foot, top, { color: hue, width: 0.1, seed: i * 3.1 + Math.floor(t * 20) * 0.29, alpha: 0.45, branches: 1, jag: 0.2 }));
  });
  // The main strike.
  const sky = V(at.x + 1, 12, at.z - 3);
  for (const [dt, w] of [[0, 0.62], [0.05, 0.42], [0.13, 0.5]] as const) bolt(STRIKE + dt, 0.3, sky.clone().add(V(r.range(-2, 2), 0, 0)), top, w, dt ? pink : cyan);
  act.at(STRIKE, () => {
    kit.sound.sfx("signature.hit", pan(at));
    kit.flare(top, { core: white, main: cyan }, 3, 0.34);
    kit.light(V(at.x, 2.6, at.z), cyan, 24, 0.8, 0.1);
    kit.shock(at.clone().setY(0.05), 5.5, cyan.clone().multiplyScalar(0.7), 0.75, 0.2, pink);
    p.emit({ sprite: "streak", mode: "streak", at: top, n: 90, cone: 3, speed: [4, 12], life: [0.25, 0.7], size: [0.025, 0.055], stretch: 0.04, a: white, b: cyan, drag: 3, gravity: 9, floor: 1 });
    p.emit({ sprite: "square", mode: "tumble", at: top, n: 60, cone: 3, speed: [1, 5], life: [0.5, 1.2], size: [0.03, 0.08], a: cyan, b: pink, drag: 3, spin: 9 });
    kit.ctx.shake(0.8);
    kit.ctx.flash(0.39, hdr(0xb8f0ff));
  });
  act.span(STRIKE, STRIKE + 0.3, (k) => {
    card.setDissolve(0.6 * (1 - outCubic(k)), cyan);
    kit.heat(card, 1 - 0.75 * outCubic(k), white);
    group.scale.copy(rest.scale).multiplyScalar(1.28 + 0.2 * (1 - outCubic(k)));
  });
  // Cage: a drum of current with arcs between its rims.
  const cage = kit.own(act, "cage");
  cage.colors(cyan, blue, 0.75);
  cage.p.x = 14;
  act.span(STRIKE + 0.04, HIT + 0.25, (_k, _dt, t) => {
    const grow = outBack(part(t, STRIKE + 0.04, STRIKE + 0.3)), out = part(t, HIT, HIT + 0.25), rad = 1.12 * grow * (1 + out * 1.4), h = 2.7 * grow * (1 - out * 0.7);
    cage.fade = (1 - out) * 0.9;
    cage.mesh.position.set(at.x, 0.04, at.z);
    cage.mesh.scale.set(Math.max(0.01, rad), Math.max(0.01, h), Math.max(0.01, rad));
    const tick = Math.floor(t * 18);
    for (let i = 0; i < 5; i++) {
      const a = ((tick * 1.7 + i * 1.31) % 6.283), b = a + 0.7;
      rib.lightning(V(at.x + Math.cos(a) * rad, 0.05, at.z + Math.sin(a) * rad), V(at.x + Math.cos(b) * rad, h, at.z + Math.sin(b) * rad), { color: i % 2 ? pink : cyan, width: 0.085, seed: tick * 0.7 + i, alpha: 1 - out, branches: 0, jag: 0.14 });
    }
  });
  act.span(STRIKE + 0.3, HIT - 0.14, (k, _dt, t) => {
    group.position.set(top.x, top.y + 0.25 * outCubic(k) + Math.sin(t * 34) * 0.012, top.z);
    group.scale.copy(rest.scale).multiplyScalar(1.28);
    card.setDissolve(0);
    kit.heat(card, 0.25 * (1 - k), cyan);
  });
  land(kit, act, rest, HIT - 0.14, HIT, 2.26, 1.75, 0.5, 0.28);
  act.at(HIT, () => {
    kit.sound.sfx("enter.big", pan(at));
    kit.shock(at.clone().setY(0.05), 4.6, pink.clone().multiplyScalar(0.8), 0.7, 0.24, blue);
    crackOpen(kit, at, 2.1, hdr(0xd0f8ff, 2.2), blue, 0.95, 1.1);
    kit.light(V(at.x, 1.4, at.z), cyan, 26, 0.6);
    kit.flare(V(at.x, 0.4, at.z), { core: white, main: blue }, 2.2, 0.3);
    p.emit({ sprite: "streak", mode: "streak", at: at.clone().setY(0.2), n: 50, out: [4, 10], up: [0.5, 4], life: [0.25, 0.6], size: [0.025, 0.05], stretch: 0.045, a: white, b: pink, drag: 3, gravity: 8, floor: 1 });
    kit.ctx.shake(0.55);
    kit.ctx.flash(0.15, cyan);
  });
  return act;
};

/* ------------------------------------------------------------- eclipse -- */

const eclipse: Entrance = (kit, rest) => {
  const { at, card } = rest, { group } = card, p = kit.particles;
  const act = new Act(2.4, 3.2), FALL = 1.28, NOVA = 1.62, HIT = 2.12, eye = V(at.x, at.y + 2, at.z);
  const pale = hdr(0xffcf98, 2.2), violet = hdr(0x7f5cff, 1.6), ice = hdr(0xa8d4ff, 2.2), deep = hdr(0x2c1a8c, 1);

  act.at(0, () => {
    kit.sound.sfx("signature.rise", pan(at));
    // Everything loose on the table is drawn in, the far things last.
    for (const [rad, delay, n] of [[3, 0.15, 70], [6, 0.3, 110], [9.5, 0.4, 120]] as const) {
      p.emit({ sprite: "streak", mode: "streak", at: V(at.x, 0.3, at.z), n, radius: rad, up: [0.1, 0.8], spinOut: 1, life: [0.65, 0.95], size: [0.018, 0.034], stretch: 0.035, a: violet, b: ice, to: eye, pull: 2.6, swirl: 3.4, fadeIn: 0.25, delay: [delay * 0.5, delay + 0.25] });
      p.emit({ sprite: ["shard2", "chip0", "shard0"], mode: "tumble", add: 0, at: V(at.x, 0.2, at.z), n: n * 0.22, radius: rad, up: [0.2, 1], life: [0.75, 1], size: [0.04, 0.09], grow: 0.3, a: hdr(0xa8b4f0), b: hdr(0x5a4ab0), to: eye, pull: 2.8, swirl: 3, spin: 9, delay: [delay * 0.4, delay + 0.2] });
    }
    p.emit({ sprite: "glint", at: V(at.x, 1.5, at.z), box: V(8, 1.5, 5), n: 46, life: [0.7, 1.1], size: [0.06, 0.16], grow: 0.2, a: ice, b: pale, to: eye, pull: 4, swirl: 2, fadeIn: 0.3, delay: [0, 0.35] });
  });
  act.span(0, 2.5, (_k, _dt, t) => {
    const nova = part(t, NOVA, NOVA + 0.5);
    kit.dim((t < NOVA ? 0.82 * smooth(part(t, 0, 0.7)) : 0.86 * (1 - nova)), eye, t < FALL ? lerp(1.4, 0.55, part(t, 0, 1)) : 0.25, hdr(0x02020a));
  });
  // The card spirals into the dark.
  act.span(0, 0.82, (k, _dt, t) => {
    const e = inCubic(k), a = e * 5, d = 0.9 * Math.sin(k * Math.PI) * (1 - e);
    group.position.lerpVectors(rest.from, eye, inOut(k)).add(V(Math.cos(a + t) * d, 0, Math.sin(a + t) * d));
    group.scale.copy(rest.scale).multiplyScalar(Math.max(0.002, 1.1 - 1.1 * e));
    tip(rest, 0.5 * k, e * 2.4);
    kit.heat(card, 0.35 * e, violet);
    card.setDissolve(part(k, 0.75, 1), violet);
  });
  // The unlit star.
  const hole = kit.own(act, "hole"), lens = kit.own(act, "rays");
  lens.through = hole.through = true;
  hole.colors(pale, violet);
  hole.p.set(0.42, 1.55, 0.95, 0.3);
  hole.mesh.position.copy(eye);
  lens.colors(violet, deep, 0.7);
  act.span(0.18, NOVA, (_k, _dt, t) => {
    const grow = outBack(part(t, 0.18, 0.85), 0.9), fall = inQuart(part(t, FALL, NOVA - 0.12)), size = 4.7 * grow * (1 - fall);
    hole.mesh.scale.setScalar(Math.max(0.001, size));
    hole.k = 0.5 + 0.75 * part(t, 0.4, 1.2) + 1.2 * fall;
    hole.p.x = 0.42 + 0.25 * Math.sin(t * 1.3);
    hole.fade = part(t, 0.18, 0.35) * (t < NOVA - 0.1 ? 1 : 0);
    lens.mesh.quaternion.copy(kit.ctx.camera.quaternion);
    lens.mesh.position.copy(eye).y -= 0.05;
    lens.mesh.scale.setScalar(6.4 * grow * (1 - fall * 0.9));
    lens.fade = 0.7 * part(t, 0.3, 0.9) * (t < NOVA - 0.1 ? 1 : 0);
  });
  act.at(0.5, () => kit.light(eye, violet, 18, 1.05, 0.8));
  // Collapse: the last light runs inward.
  act.at(FALL, () => p.emit({ sprite: "streak", mode: "streak", at: eye, n: 80, cone: 3, speed: [7, 14], life: [0.2, 0.26], size: [0.02, 0.04], stretch: 0.05, a: pale, b: ice, to: eye, pull: 1.2, fadeIn: 0.3 }));
  act.span(FALL, NOVA - 0.02, (k) => {
    if (k > 0.75) kit.particles.emit({ sprite: "glint", at: eye, n: 0.6, life: [0.05, 0.08], size: [0.3, 0.5], a: pale });
  });
  // Nova: a flat ring, an upright ring and the card in the middle of it.
  const halo = kit.own(act, "shock"), disc = kit.own(act, "shock");
  halo.colors(pale, violet, 0.5);
  disc.colors(ice, violet, 0.5);
  halo.p.x = 0.08;
  disc.p.x = 0.1;
  halo.through = disc.through = true;
  act.span(NOVA, NOVA + 0.95, (k) => {
    for (const [m, r, lean] of [[halo, 10, 0], [disc, 5.4, 0.93]] as const) {
      m.k = k;
      m.fade = kit.calm ? 0.5 : 1;
      m.mesh.position.copy(eye);
      m.mesh.rotation.set(lean, 0, lean ? 0.3 : 0);
      m.mesh.scale.setScalar(0.2 + r * outExpo(k));
    }
  });
  act.at(NOVA, () => {
    kit.sound.sfx("signature.hit", pan(at));
    kit.flare(eye, { core: pale, main: violet }, 3.8, 0.4);
    kit.light(eye, hdr(0xb8a4ff), 26, 0.8);
    kit.shock(at.clone().setY(0.05), 8, hdr(0x9a86ff, 1.2), 0.9, 0.16, deep);
    p.emit({ sprite: "streak", mode: "streak", at: eye, n: 130, cone: 0.25, out: [6, 17], up: [-0.6, 0.6], life: [0.3, 0.9], size: [0.022, 0.05], stretch: 0.045, a: pale, b: violet, drag: 2.6 });
    p.emit({ sprite: ["shard0", "shard1", "shard2"], mode: "tumble", add: 0, at: eye, n: 60, cone: 3, speed: [2, 7], life: [0.8, 1.5], size: [0.05, 0.13], a: hdr(0xc4d0ff, 1.2), b: hdr(0x6a5ae0), drag: 1.8, gravity: 5, spin: 10, floor: 1 });
    p.emit({ sprite: "glint", at: eye, n: 60, cone: 3, speed: [1, 5], life: [0.6, 1.5], size: [0.05, 0.16], a: ice, b: violet, drag: 2.4 });
    kit.ctx.shake(0.75);
    kit.ctx.flash(0.36, hdr(0xcabcff));
    card.setDissolve(0);
  });
  act.span(NOVA, HIT - 0.14, (k) => {
    group.position.set(at.x, eye.y - 0.35 * smooth(k), at.z);
    group.scale.copy(rest.scale).multiplyScalar(Math.max(0.02, 1.4 * outBack(part(k, 0, 0.7), 1.5)));
    tip(rest, 0.55, 1.4 * (1 - outCubic(k)));
    kit.heat(card, 1 - outCubic(k), pale);
  });
  land(kit, act, rest, HIT - 0.14, HIT, 2.38, 1.65, 0.55, 0.4);
  act.at(HIT, () => {
    kit.sound.sfx("enter.big", pan(at));
    kit.shock(at.clone().setY(0.05), 3.4, violet, 0.6, 0.24, deep);
    kit.pool(at, { ...HUES.B, main: violet, deep }, 2.6, 0.9);
    kit.light(V(at.x, 1.3, at.z), violet, 20, 0.6);
    p.emit({ sprite: ["smoke0", "smoke1", "smoke2"], add: 0, at: at.clone().setY(0.1), n: 26, radius: 0.7, rim: true, out: [2, 4.6], up: [0, 0.4], life: [0.6, 1.1], size: [0.2, 0.36], grow: 2.3, a: hdr(0x5a4c94), b: hdr(0x1c1738), alpha: 0.55, drag: 3, spin: 0.8 });
    kit.ctx.shake(0.4);
  });
  return act;
};

/* --------------------------------------------------------------- grand -- */

const grand: Entrance = (kit, rest) => {
  const { at, card } = rest, { group } = card, p = kit.particles, colors = card.face?.colors ?? [], hue = hueOf(colors);
  const keys: HueKey[] = colors.length ? colors.slice(0, 2) : ["C"], act = new Act(1.95, 2.8), HIT = 1.45, low = at.clone().setY(0.1);
  const seal = kit.own(act, "seal"), beam = kit.own(act, "pillar"), rays = kit.own(act, "rays");
  rays.through = true;
  seal.colors(hue.main, hue.deep, 0.8);
  seal.p.x = 8;
  seal.mesh.position.set(at.x, 0.04, at.z);
  beam.colors(hue.core, hue.main, 0.7);
  beam.p.set(1, 1.3, 0.7, 0);
  beam.mesh.position.set(at.x, 0.03, at.z);
  rays.colors(hue.main, hue.deep, 0.7);
  act.at(0, () => {
    kit.sound.sfx("signature.rise", pan(at));
    p.emit({ sprite: "streak", mode: "streak", at: low, n: 90, radius: 3.4, rim: true, up: [0.2, 1.6], life: [0.7, 1.1], size: [0.02, 0.04], stretch: 0.05, a: hue.main, b: hue.core, to: V(at.x, 1.6, at.z), pull: 2.4, swirl: 4, fadeIn: 0.2, delay: [0, 0.45] });
    p.emit({ sprite: "ember", at: low, n: 80, radius: 2, up: [0.8, 3], life: [0.7, 1.5], size: [0.02, 0.05], a: hue.core, b: hue.alt, turb: 0.3, delay: [0, 1.1] });
  });
  act.span(0, 1.4, (_k, _dt, t) => kit.dim(0.45 * part(t, 0, 0.3) * (1 - part(t, 1.1, 1.4)), at, 0.9));
  act.span(0, 2.4, (_k, _dt, t) => {
    seal.k = outCubic(part(t, 0, 0.7));
    seal.fade = 1 - part(t, HIT + 0.2, 2.4);
    seal.mesh.scale.setScalar(2.5 * (0.7 + 0.3 * outBack(part(t, 0, 0.6))) * (1 + 0.3 * outCubic(part(t, HIT, 2))));
    beam.fade = 0.8 * part(t, 0.3, 0.9) * (1 - part(t, HIT, HIT + 0.5));
    beam.mesh.scale.set(1.15, 7, 1);
    rays.mesh.position.set(at.x, 1.5, at.z - 0.5);
    rays.mesh.quaternion.copy(kit.ctx.camera.quaternion);
    rays.mesh.scale.setScalar(4.4);
    rays.fade = part(t, 0.4, 1.1) * (1 - part(t, HIT - 0.1, HIT + 0.3));
  });
  act.span(0, 0.7, (k) => {
    const e = inOut(k);
    group.position.lerpVectors(rest.from, V(at.x, at.y + 1.6, at.z), e);
    group.scale.copy(rest.scale).multiplyScalar(1 + 0.35 * e);
    tip(rest, 0.5 * e, Math.sin(k * Math.PI) * 0.35);
  });
  act.span(0.7, HIT - 0.13, (k) => {
    group.position.set(at.x, at.y + 1.6 + 0.45 * smooth(k), at.z);
    kit.heat(card, 0.4 * k * k, hue.core);
  });
  land(kit, act, rest, HIT - 0.13, HIT, 1.9, 2.05, 0.5);
  act.at(HIT, () => {
    kit.sound.sfx("signature.hit", pan(at));
    slam(kit, at, 1.25);
    for (const k of keys) flourish(kit, k, at, act, HIT, true);
    kit.shock(at.clone().setY(0.05), 5.4, hue.main.clone().multiplyScalar(0.8), 0.8, 0.2, hue.deep);
    kit.flare(V(at.x, 0.5, at.z), hue, 2.8, 0.4);
    kit.light(V(at.x, 1.6, at.z), hue.main, 38, 0.8);
    kit.ctx.flash(0.21, hue.main);
  });
  return act;
};

const ENTRANCES: Record<string, Entrance> = { titan, spectral, storm, eclipse };

export function signature(kit: Kit, id: string, card: CardObject, at: Vector3, mine: boolean): Promise<void> {
  const rest = new Rest(card, at);
  if (!kit.calm) return kit.play((Object.hasOwn(ENTRANCES, id) ? ENTRANCES[id] : grand)(kit, rest, mine));
  // Without motion: the card settles in place inside a slow seal of its colors.
  const act = new Act(0.7, 1.7).finally(() => rest.settle()), hue = hueOf(card.face?.colors), seal = kit.own(act, "seal");
  seal.colors(hue.main, hue.deep, 0.7);
  seal.p.x = 8;
  seal.mesh.position.set(at.x, 0.04, at.z);
  kit.sound.sfx("signature.hit", pan(at));
  act.span(0, 0.6, (k) => {
    card.group.position.lerpVectors(rest.from, at, outCubic(k));
    if (k === 1) rest.settle();
  });
  act.span(0, 1.7, (k) => {
    seal.k = 1;
    seal.fade = bump(k, 0.3);
    seal.mesh.scale.setScalar(2.2);
  });
  flourish(kit, colorsKey(card), at, act, 0.1, true);
  return kit.play(act);
}
const colorsKey = (card: CardObject): HueKey => card.face?.colors[0] ?? "C";
