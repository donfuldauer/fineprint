// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Ordinary comings and goings: arrival, death, exile.
import { Quaternion, Vector3 } from "three";
import type { CardObject, ManaColor } from "../contracts";
import { Act } from "./act";
import { Rest, type Kit } from "./kit";
import { crackOpen } from "./strikes";
import { bump, clamp01, hdr, HUES, hueOf, inCubic, inQuart, lerp, outCubic, part, V, type HueKey } from "./util";

const tilt = new Quaternion(), axis = new Vector3();
/** Tips a card around a table axis on top of its resting turn. */
export function tip(rest: Rest, x: number, z: number) {
  const a = Math.hypot(x, z);
  rest.card.group.quaternion.copy(rest.turn);
  if (a > 1e-5) rest.card.group.quaternion.premultiply(tilt.setFromAxisAngle(axis.set(x / a, 0, z / a), a));
}

/** Matter in the manner of one color, rising around a card. */
export function flourish(kit: Kit, key: HueKey, at: Vector3, act: Act, t0: number, big: boolean) {
  const p = kit.particles, hue = HUES[key], s = big ? 1.5 : 1, n = big ? 1.8 : 1, low = at.clone().setY(0.08), mid = at.clone().setY(0.35);
  kit.pool(at, hue, 1.7 * s, big ? 1.5 : 1, key === "B" ? 0.7 : 0.6);
  const quad = 0.8 * s;
  if (key === "W") {
    for (let i = 0; i < (big ? 3 : 1); i++) {
      const beam = kit.own(act, "pillar"), off = big ? (i - 1) * 0.7 : 0;
      beam.colors(hue.core, hue.main, 0.55);
      beam.p.set(1, 0.75, 0.6, 0);
      beam.mesh.position.set(at.x + off, 0.03, at.z - Math.abs(off) * 0.3);
      act.span(t0 + i * 0.05, t0 + 0.85, (k) => {
        beam.fade = bump(k, 0.2) * 0.8;
        beam.mesh.scale.set((off ? 0.45 : 0.9) * s * (1 - k * 0.5), 4.2 * s, 1);
      });
    }
    p.emit({ sprite: ["petal", "petal2"], mode: "tumble", add: 0, at: mid, n: 26 * n, radius: 0.95 * s, rim: true, spinOut: 2.4, up: [0.8, 2.4], life: [1.1, 2.1], size: [0.07, 0.13], a: hdr(0xffd3cc, 1.05), b: hdr(0xfff0d4), drag: 1.6, gravity: 1.5, turb: 0.2, spin: 4, floor: 2 });
    p.emit({ sprite: "glint", at: low, n: 22 * n, radius: 0.9 * s, up: [0.7, 2.6], life: [0.6, 1.4], size: [0.06, 0.17], a: hue.core, b: hue.main, drag: 1, delay: [0, 0.3] });
  } else if (key === "U") {
    const w = kit.own(act, "ripple");
    w.colors(hue.main, hue.deep, 0.75);
    w.mesh.position.set(at.x, 0.035, at.z);
    w.mesh.scale.setScalar(2.1 * s);
    act.span(t0, t0 + 0.95, (k) => {
      w.k = outCubic(k);
      w.fade = 1 - k * k;
    });
    p.emit({ sprite: "drop", mode: "streak", add: 0, at: low, n: 34 * n, radius: 0.75 * s, rim: true, out: [0.5, 1.4], up: [2.2, 4.4], life: [0.55, 0.95], size: [0.03, 0.07], stretch: 0.03, a: hdr(0xa4dcff, 1.5), b: hdr(0x58a8ff), gravity: 10, floor: 2 });
    p.emit({ sprite: "bubble", at: low, n: 12 * n, radius: 0.85 * s, up: [0.6, 1.5], life: [0.7, 1.4], size: [0.05, 0.12], a: hdr(0xa8f0ff, 1.7), drag: 0.8, turb: 0.15, delay: [0, 0.3] });
    // Crown of a splash: short jets around the card.
    const jets = Array.from({ length: 17 }, (_, i) => ({ a: (i / 17) * Math.PI * 2 + kit.rand.range(-0.15, 0.15), h: kit.rand.range(0.5, 1) }));
    act.span(t0, t0 + 0.55, (k) => {
      const h = Math.sin(Math.PI * k ** 0.7);
      for (const j of jets) {
        const c = Math.cos(j.a), z = Math.sin(j.a), r = (0.72 + 0.3 * k) * s;
        kit.ribbons.line([0, 0.2, 0.4, 0.6, 0.8, 1].map((q) => V(at.x + c * (r + q * q * q * 0.5 * h), 0.03 + Math.sin(q * 2) * h * j.h * 0.8 * s, at.z + z * (r + q * q * q * 0.5 * h))), { style: "water", color: hue.main, width: 0.13 * quad, end: 0.035, alpha: 1 - k * k, seed: j.h });
      }
    });
  } else if (key === "B") {
    p.emit({ sprite: "moth", mode: "flap", add: 0, at: mid, n: 15 * n, radius: 0.8 * s, spinOut: 1.8, up: [0.9, 2.4], life: [1, 1.9], size: [0.09, 0.17], a: hdr(0x7a55b8), b: hdr(0x3a2264), drag: 1, turb: 0.5, spin: 24, delay: [0, 0.25] });
    p.emit({ sprite: ["smoke0", "smoke1", "smoke2", "smoke3"], add: 0, at: low, n: 18 * n, radius: 0.85 * s, rim: true, out: [0.2, 0.9], spinOut: 0.9, up: [0.1, 0.5], life: [0.8, 1.5], size: [0.22, 0.4], grow: 1.9, a: hdr(0x3a2752), b: hdr(0x1a1228), alpha: 0.75, drag: 1.6, spin: 1 });
    p.emit({ sprite: ["wisp0", "wisp1"], at: low, n: 10 * n, radius: 0.8 * s, rim: true, up: [0.5, 1.2], life: [0.6, 1.2], size: [0.25, 0.42], grow: 1.4, a: hue.main, b: hue.alt, alpha: 0.5, drag: 1, delay: [0, 0.2] });
    p.emit({ sprite: "ember", at: low, n: 24 * n, radius: 0.9 * s, up: [0.5, 1.8], life: [0.7, 1.4], size: [0.02, 0.045], a: hue.main, b: hue.alt, turb: 0.4, drag: 0.9, delay: [0, 0.35] });
  } else if (key === "R") {
    crackOpen(kit, at, 1.25 * s, hue.alt, hue.deep, 1, 0.9);
    const ring = Array.from({ length: 33 }, (_, i) => (i / 32) * Math.PI * 2);
    act.span(t0, t0 + 0.5, (k) => {
      for (const flip of [0, 1]) kit.ribbons.line(ring.map((a) => V(at.x + Math.cos(a + flip * 2 + k * 3) * (0.55 + 0.6 * outCubic(k)) * s, 0.12 + flip * 0.16, at.z + Math.sin(a + flip * 2 + k * 3) * (0.7 + 0.55 * outCubic(k)) * s)), { style: "fire", color: hue.alt, tint: hue.deep, width: 0.04, end: 0.34 * s, alpha: 1 - k * k, seed: flip * 0.4 });
    });
    p.emit({ sprite: "ember", at: low, n: 60 * n, radius: 0.9 * s, up: [1, 4.2], life: [0.6, 1.6], size: [0.022, 0.06], a: hue.core, b: hue.main, drag: 1.3, turb: 0.3, delay: [0, 0.3] });
    p.emit({ sprite: ["wisp0", "wisp1", "smoke1"], at: low, n: 18 * n, radius: 0.8 * s, rim: true, up: [0.8, 2], life: [0.25, 0.55], size: [0.18, 0.36], grow: 0.5, a: hue.alt, b: hue.deep, drag: 1, delay: [0, 0.2] });
    p.emit({ sprite: ["smoke0", "smoke2"], add: 0, at: mid, n: 6 * n, radius: 0.7 * s, up: [0.5, 1.1], life: [0.9, 1.5], size: [0.2, 0.32], grow: 2, a: hdr(0x40302c), alpha: 0.4, spin: 0.7, delay: [0.1, 0.3] });
  } else if (key === "G") {
    p.emit({ sprite: ["leaf", "leaf2"], mode: "tumble", add: 0, at: mid, n: 26 * n, radius: 0.9 * s, rim: true, spinOut: 2.8, up: [0.9, 2.6], life: [1.1, 2], size: [0.07, 0.13], a: hdr(0x96d64e), b: hdr(0x5f9c36), drag: 1.7, gravity: 1.7, turb: 0.25, spin: 5, floor: 2 });
    p.emit({ sprite: "ember", at: low, n: 22 * n, radius: 1 * s, up: [0.3, 1.2], life: [0.8, 1.8], size: [0.02, 0.045], a: hue.core, b: hue.main, turb: 0.45, drag: 0.6, delay: [0, 0.4] });
    // Tendrils curl out from under the card and let go.
    const vines = Array.from({ length: big ? 9 : 6 }, (_, i) => ({ a: (i / (big ? 9 : 6)) * Math.PI * 2 + kit.rand.range(-0.25, 0.25), c: kit.rand.sign(), l: kit.rand.range(0.8, 1.2) }));
    act.span(t0, t0 + 1, (k) => {
      const grow = outCubic(part(k, 0, 0.4)) * (1 - inCubic(part(k, 0.6, 1)));
      for (const v of vines) {
        const pts: Vector3[] = [];
        for (let i = 0; i <= 14; i++) {
          const q = (i / 14) * grow, r = (0.45 + q * 0.75 * v.l) * s, curl = v.a + v.c * q * q * 1.7;
          pts.push(V(at.x + Math.cos(curl) * r, 0.05 + Math.sin(q * Math.PI * 0.9) * 0.42 * s * v.l, at.z + Math.sin(curl) * r * 1.15));
        }
        kit.ribbons.line(pts, { style: "vine", color: hdr(0x3f7a2c), tint: hue.alt.clone().multiplyScalar(0.45), width: 0.075 * s, end: 0.012, alpha: clamp01(grow * 6), seed: v.l });
      }
    });
  } else {
    const seal = kit.own(act, "seal");
    seal.colors(hue.main, hue.deep, 0.8);
    seal.p.x = key === "M" ? 8 : 6;
    seal.mesh.position.set(at.x, 0.035, at.z);
    act.span(t0, t0 + 0.95, (k) => {
      seal.k = outCubic(part(k, 0, 0.35));
      seal.fade = 1 - part(k, 0.55, 1);
      seal.mesh.scale.setScalar(1.45 * s * (0.8 + 0.2 * outCubic(k)));
    });
    p.emit({ sprite: key === "M" ? "glint" : "square", at: low, n: 24 * n, radius: 0.95 * s, up: [0.6, 2.2], life: [0.6, 1.3], size: [0.04, 0.09], a: hue.core, b: hue.main, drag: 1, delay: [0, 0.3] });
  }
}

export function arrive(kit: Kit, card: CardObject, at: Vector3, colors: ManaColor[], big: boolean): Promise<void> {
  const rest = new Rest(card, at), { group } = card, hue = hueOf(colors), keys: HueKey[] = colors.length ? colors.slice(0, 2) : ["C"];
  const far = rest.from.distanceTo(at) > 0.05;
  if (kit.calm) {
    const act = new Act(0.3, 0.9).finally(() => undefined);
    act.span(0, 0.28, (k) => {
      group.position.lerpVectors(rest.from, at, outCubic(k));
      if (k === 1) rest.settle();
    });
    for (const k of keys) flourish(kit, k, at, act, 0.1, false);
    return kit.play(act);
  }
  // Already in place: the caller brought the card down, so the landing is now. Otherwise bring it here first.
  const hit = far ? (big ? 0.46 : 0.24) : 0.01, act = new Act(hit + (big ? 0.32 : 0.18), hit + 1.6), lift = big ? 1.5 : 0.35;
  if (far) {
    const peak = big ? 0.3 : hit * 0.5, lean = big ? 0.3 : 0.12, grow = big ? 0.2 : 0.06, top = Math.max(rest.from.y, at.y + lift);
    act.span(0, peak, (k) => {
      const e = outCubic(k);
      group.position.lerpVectors(rest.from, at, e);
      group.position.y = lerp(rest.from.y, top, e);
      tip(rest, lean * e, 0);
      group.scale.copy(rest.scale).multiplyScalar(1 + grow * e);
    });
    act.span(peak, hit, (k) => {
      const e = big ? inQuart(k) : k * k;
      group.position.set(at.x, lerp(top, at.y, e), at.z);
      tip(rest, lean * (1 - e), 0);
      group.scale.copy(rest.scale).multiplyScalar(1 + grow * (1 - e));
    });
  }
  act.at(hit, () => {
    for (const k of keys) flourish(kit, k, at, act, hit, big);
    kit.sound.sfx(big ? "enter.big" : "enter.small", { pan: clamp01(at.x / 18 + 0.5) * 2 - 1 });
    kit.shock(at.clone().setY(0.045), big ? 3.4 : 1.5, hue.main.clone().multiplyScalar(big ? 0.42 : 0.28), big ? 0.75 : 0.5, 0.36, hue.deep);
    kit.light(at.clone().setY(1.1), hue.main, big ? 26 : 9, big ? 0.7 : 0.4);
    if (big) slam(kit, at, 1);
  });
  // Settle: a squash that rings out, exact at the end.
  act.span(hit, hit + (big ? 0.32 : 0.18), (k) => {
    const ring = Math.sin(k * Math.PI * 2) * (1 - k);
    group.scale.copy(rest.scale).multiplyScalar(1 - ring * (big ? 0.05 : 0.025));
    group.position.set(at.x, at.y + Math.max(0, ring) * (big ? 0.1 : 0.03), at.z);
    tip(rest, 0, -ring * (big ? 0.05 : 0.02));
    kit.heat(card, (1 - k) ** 2 * (big ? 0.55 : 0.28), hue.core);
    if (k === 1) rest.settle();
  });
  return kit.play(act);
}

/** A heavy landing: dust wall, stones, cracks and shake. */
export function slam(kit: Kit, at: Vector3, force: number) {
  const p = kit.particles, low = at.clone().setY(0.12);
  p.emit({ sprite: ["smoke0", "smoke1", "smoke2", "smoke3"], add: 0, at: low, n: 38 * force, radius: 0.75, rim: true, out: [3, 6.5 * force], up: [0.1, 0.8], life: [0.6, 1.3], size: [0.2, 0.42], grow: 2.7, a: hdr(0xc6b59e), b: hdr(0x8c7f70), alpha: 0.5, drag: 3.4, spin: 0.9 });
  p.emit({ sprite: ["chip0", "chip1"], mode: "tumble", add: 0, at: low, n: 26 * force, radius: 0.7, rim: true, out: [1.5, 4.5], up: [2, 5], life: [0.6, 1.1], size: [0.025, 0.07], a: hdr(0xa08e78), gravity: 13, drag: 0.6, spin: 14, floor: 1 });
  kit.rocks.throw(at, Math.round(8 * force), { size: [0.05, 0.13], speed: [1.6, 3.6], up: [2.4, 5], radius: 0.8, tint: hdr(0x85735f), life: 1.2 });
  crackOpen(kit, at, 1.7 * force, hdr(0xffb060, 1.4), hdr(0x9a3a10, 1), 1.3, 0.45);
  kit.ctx.shake(0.5 * force);
  kit.ctx.flash(0.22 * force, hdr(0xffe2b8));
}

/* --------------------------------------------------------------- leaving -- */

export function destroy(kit: Kit, card: CardObject, colors: ManaColor[]): Promise<void> {
  const rest = new Rest(card), { at } = rest, { group } = card, key: HueKey = colors.length > 1 ? "M" : (colors[0] ?? "C"), hue = colors.length ? HUES[colors[0]] : HUES.C, p = kit.particles;
  const act = new Act(0.72, 1.4).finally(() => rest.settle(false)), low = at.clone().setY(Math.max(0.15, at.y)), box = V(0.48, 0.03, 0.6);
  const edge = hue.main.clone().multiplyScalar(0.9);
  act.at(0, () => {
    kit.pool(at, hue, 1.5, 0.9, 0.55);
    kit.light(at.clone().setY(0.9), hue.main, 9, 0.6, 0.2);
    // The outline breaks first: a hard puff under the edges.
    p.emit({ sprite: ["smoke0", "smoke1", "smoke2"], add: 0, at: low, n: 24, box, out: [0.4, 1.4], up: [0, 0.3], life: [0.7, 1.3], size: [0.216, 0.4], grow: 2.1, a: hdr(0x6e6570), b: hdr(0x35303a), alpha: 0.5, drag: 2, spin: 0.8, delay: [0.05, 0.35] });
    p.emit({ sprite: "ember", at: low, n: 78, box, up: [0.5, 2.4], life: [0.6, 1.5], size: [0.0216, 0.0625], a: hue.core, b: hue.main, drag: 1.1, turb: 0.4, delay: [0.05, 0.6] });
  });
  const remains: Record<HueKey, () => void> = {
    W: () => {
      p.emit({ sprite: "feather", mode: "tumble", add: 0, at: low, n: 24, box, up: [0.8, 2.2], life: [1.2, 2.2], size: [0.156, 0.275], a: hdr(0xfff4e0, 1.1), drag: 1.8, gravity: 1, turb: 0.45, spin: 2.4, floor: 2, delay: [0.1, 0.5] });
      p.emit({ sprite: "streak", mode: "streak", at: low, n: 27, box, up: [2, 4.5], life: [0.4, 0.8], size: [0.03, 0.05], stretch: 0.14, a: hue.core, b: hue.main, drag: 1, delay: [0.1, 0.5] });
    },
    U: () => {
      p.emit({ sprite: ["shard0", "shard1", "shard2"], mode: "tumble", add: 0, at: low, n: 44, box, out: [0.5, 2.6], up: [1, 3.4], life: [0.7, 1.4], size: [0.06, 0.163], a: hdr(0xa9dcff, 1.3), b: hdr(0x4f86ec), gravity: 7, drag: 1, spin: 10, floor: 1, delay: [0.05, 0.45] });
      p.emit({ sprite: "bubble", at: low, n: 24, box, up: [0.6, 1.8], life: [0.6, 1.3], size: [0.06, 0.15], a: hdr(0x9fe4ff, 1.7), turb: 0.2, delay: [0.1, 0.6] });
    },
    B: () => {
      p.emit({ sprite: "moth", mode: "flap", add: 0, at: low, n: 31, box, up: [0.9, 2.6], out: [0.2, 1], life: [0.9, 1.8], size: [0.096, 0.188], a: hdr(0x7450b0), b: hdr(0x2c1a50), drag: 0.7, turb: 0.6, spin: 24, delay: [0.1, 0.55] });
      p.emit({ sprite: ["wisp0", "wisp1"], at: low, n: 20, box, up: [0.8, 1.8], life: [0.6, 1.2], size: [0.288, 0.525], grow: 1.4, a: hue.main, b: hue.alt, alpha: 0.55, drag: 0.8, delay: [0.05, 0.5] });
    },
    R: () => {
      p.emit({ sprite: ["wisp0", "wisp1", "smoke1"], at: low, n: 58, box, up: [0.9, 2.4], life: [0.3, 0.65], size: [0.192, 0.425], grow: 0.4, a: hue.alt, b: hue.deep, drag: 0.8, delay: [0, 0.55] });
      p.emit({ sprite: ["ash", "chip0"], mode: "tumble", add: 0, at: low, n: 41, box, up: [0.6, 2], life: [1.1, 2], size: [0.024, 0.0625], a: hdr(0x40363a), drag: 1.4, gravity: 0.6, turb: 0.4, spin: 6, delay: [0.2, 0.6] });
    },
    G: () => {
      p.emit({ sprite: ["leaf", "leaf2"], mode: "tumble", add: 0, at: low, n: 41, box, out: [0.3, 1.6], up: [0.9, 2.4], life: [1.1, 2.1], size: [0.084, 0.163], a: hdr(0xb0c24a), b: hdr(0x8a5a2a), drag: 1.8, gravity: 1.6, turb: 0.4, spin: 5, floor: 2, delay: [0.05, 0.5] });
      p.emit({ sprite: "ember", at: low, n: 31, box, up: [0.3, 1.2], life: [0.9, 1.8], size: [0.024, 0.0562], a: hue.alt, b: hue.main, turb: 0.5, delay: [0.2, 0.6] });
    },
    C: () => p.emit({ sprite: ["shard1", "chip0", "square"], mode: "tumble", add: 0, at: low, n: 41, box, out: [0.4, 2.2], up: [1, 3], life: [0.7, 1.3], size: [0.048, 0.125], a: hdr(0xc2ccd8, 1.1), b: hdr(0x7f8a99), gravity: 8, drag: 0.8, spin: 11, floor: 1, delay: [0.05, 0.45] }),
    M: () => {
      for (const c of colors) remains[c]();
    },
  };
  act.at(0.02, remains[key]);
  act.span(0, 0.72, (k) => {
    const jolt = kit.calm ? 0 : Math.sin(k * 60) * 0.035 * (1 - part(k, 0, 0.35));
    group.position.set(at.x + jolt, at.y + 0.22 * outCubic(k), at.z);
    if (!kit.calm) tip(rest, 0.12 * outCubic(k), 0.08 * outCubic(k));
    kit.heat(card, 0.6 * (1 - part(k, 0, 0.25)), hue.core);
    card.setDissolve(part(k, 0.06, 1), edge);
    if (k === 1) rest.settle(false);
  });
  return kit.play(act);
}

export function banish(kit: Kit, card: CardObject): Promise<void> {
  const rest = new Rest(card), { at } = rest, { group } = card, hue = { ...HUES.C, main: hdr(0xbfd4ff, 2), core: hdr(0xf6f8ff, 3) }, p = kit.particles;
  const act = new Act(0.66, 1.2).finally(() => rest.settle(false)), top = at.clone().setY(at.y + (kit.calm ? 0.1 : 0.75));
  const seal = kit.own(act, "seal"), beam = kit.own(act, "pillar");
  seal.colors(hue.main, hdr(0x6a7cff, 1.4), 0.8);
  seal.p.x = 6;
  seal.mesh.position.set(at.x, 0.05, at.z);
  beam.colors(hue.core, hue.main);
  beam.p.set(1, 1, 0.1, 0);
  beam.mesh.position.set(at.x, 0.05, at.z);
  act.at(0, () => {
    kit.pool(at, hue, 1.7, 1, 0.5);
    p.emit({ sprite: "streak", mode: "streak", at: top, n: 40, radius: 1.6, rim: true, up: [-0.4, 1.2], speed: [0, 0], life: [0.4, 0.62], size: [0.022, 0.04], stretch: 0.07, a: hue.main, b: hue.core, to: top, pull: 1.7, swirl: 3.4, delay: [0, 0.1], fadeIn: 0.3 });
  });
  act.span(0, 1.1, (k) => {
    seal.k = outCubic(part(k, 0, 0.3));
    seal.fade = 1 - part(k, 0.55, 1);
    seal.mesh.scale.setScalar(1.35 * (1 - 0.75 * inCubic(part(k, 0.25, 0.6))));
  });
  // The card turns edge-on, thins to a line of light and is pulled upward.
  act.span(0, 0.62, (k) => {
    group.position.lerpVectors(at, top, outCubic(k));
    const fold = inCubic(part(k, 0.3, 1));
    group.scale.set(rest.scale.x * Math.max(0.012, 1 - fold), rest.scale.y * (1 + fold * 0.5), rest.scale.z);
    kit.heat(card, part(k, 0.1, 0.85), hue.core);
    if (k === 1) rest.settle(false);
  });
  act.span(0.44, 0.92, (k) => {
    beam.fade = bump(k, 0.3) * 1.2;
    beam.mesh.scale.set(0.42 * (1 - outCubic(k)) + 0.02, 6.5, 1);
  });
  act.at(0.6, () => {
    kit.flare(top, hue, 1.4, 0.34);
    kit.light(top, hue.main, 16, 0.35);
    kit.shock(at.clone().setY(0.05), 1.8, hue.main.clone().multiplyScalar(0.45), 0.5, 0.2);
    p.emit({ sprite: "glint", at: top, n: 22, cone: 3, speed: [0.6, 3], life: [0.4, 1], size: [0.05, 0.14], a: hue.core, b: hdr(0x90a8ff, 2), drag: 2.6 });
  });
  return kit.play(act);
}
