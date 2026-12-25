// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Projectiles, combat hits, mana and the plain bursts.
import { Color, Vector3 } from "three";
import type { BurstKind, ManaColor } from "../contracts";
import { Act } from "./act";
import type { Kit } from "./kit";
import type { Spray } from "./particles";
import { Trail } from "./ribbons";
import { clamp01, hdr, HUES, inCubic, inOut, lerp, outCubic, part, V, type Hue, type HueKey } from "./util";

const UP = V(0, 1, 0);

/* -------------------------------------------------------------- bursts -- */

type Recipe = Omit<Spray, "at" | "n"> & { n: number; add?: 0 | 1 };
/** Each burst is a few layers: a body, a glow and a slower residue. */
const BURSTS: Record<BurstKind, { hue: Hue; layers: Recipe[] }> = {
  spark: { hue: HUES.R, layers: [
    { sprite: "streak", mode: "streak", n: 26, cone: 1.4, speed: [4, 11], life: [0.18, 0.5], size: [0.035, 0.06], stretch: 0.045, a: hdr(0xffe0a0, 4), b: hdr(0xff6a1c, 2.4), drag: 3, gravity: 12, floor: 1 },
    { sprite: "ember", n: 10, cone: 1.6, speed: [1, 4], life: [0.4, 0.9], size: [0.025, 0.05], a: hdr(0xffc060, 3), b: hdr(0xff4010, 1.5), drag: 2.4, gravity: 5, floor: 1 },
  ] },
  ember: { hue: HUES.R, layers: [
    { sprite: "ember", n: 30, cone: 1.3, speed: [0.6, 2.8], life: [0.7, 1.6], size: [0.025, 0.07], a: hdr(0xffb040, 3.5), b: hdr(0xf02808, 1.6), drag: 1.8, gravity: -1.1, turb: 0.35 },
    { sprite: ["smoke0", "smoke2"], add: 0, n: 5, cone: 1, speed: [0.3, 0.9], life: [0.8, 1.4], size: [0.2, 0.35], grow: 2.2, a: hdr(0x4a3630), alpha: 0.4, drag: 1, gravity: -0.5, spin: 0.6 },
  ] },
  petal: { hue: HUES.W, layers: [
    { sprite: ["petal", "petal2"], mode: "tumble", add: 0, n: 22, cone: 1.4, speed: [1.2, 3.4], life: [1.2, 2.2], size: [0.07, 0.13], a: hdr(0xffd9d2), b: hdr(0xffe9c8), drag: 2.4, gravity: 1.7, turb: 0.3, spin: 5, floor: 2 },
    { sprite: "glint", n: 8, cone: 2, speed: [0.5, 2], life: [0.4, 0.9], size: [0.08, 0.16], a: hdr(0xffe9b0, 2.2), drag: 3 },
  ] },
  shard: { hue: HUES.U, layers: [
    { sprite: ["shard0", "shard1", "shard2"], mode: "tumble", add: 0, n: 20, cone: 1.4, speed: [2, 5.5], life: [0.7, 1.3], size: [0.05, 0.14], a: hdr(0xa9dcff, 1.3), b: hdr(0x5a8cf0), drag: 1.6, gravity: 9, spin: 11, floor: 1 },
    { sprite: "glint", n: 10, cone: 2, speed: [1, 4], life: [0.25, 0.6], size: [0.1, 0.2], a: hdr(0xd8f2ff, 2.8), b: hdr(0x4a9cff, 2), drag: 3 },
  ] },
  smoke: { hue: HUES.B, layers: [
    { sprite: ["smoke0", "smoke1", "smoke2", "smoke3"], add: 0, n: 12, cone: 1.6, speed: [0.4, 1.5], life: [0.9, 1.7], size: [0.22, 0.42], grow: 2.4, a: hdr(0x8a8794), b: hdr(0x5a5866), alpha: 0.55, drag: 1.8, gravity: -0.5, spin: 0.7 },
  ] },
  dust: { hue: HUES.C, layers: [
    { sprite: ["smoke0", "smoke1", "smoke3"], add: 0, n: 16, radius: 0.35, out: [1.4, 3.2], up: [0.1, 0.5], life: [0.6, 1.2], size: [0.14, 0.28], grow: 2.8, a: hdr(0xc4b49c), b: hdr(0x9c8e7c), alpha: 0.42, drag: 3.2, spin: 0.9 },
    { sprite: ["chip0", "chip1"], mode: "tumble", add: 0, n: 8, cone: 1.2, speed: [1.5, 3.5], life: [0.5, 0.9], size: [0.02, 0.045], a: hdr(0xa8957c), gravity: 11, spin: 14, floor: 1 },
  ] },
  holy: { hue: HUES.W, layers: [
    { sprite: "glint", n: 16, radius: 0.55, up: [0.6, 2.2], life: [0.6, 1.4], size: [0.07, 0.2], a: hdr(0xfff0c0, 3), b: hdr(0xffb840, 1.8), drag: 1.2, turb: 0.12, delay: [0, 0.2] },
    { sprite: "feather", mode: "tumble", add: 0, n: 7, cone: 1.2, speed: [1, 2.4], life: [1.2, 2], size: [0.12, 0.2], a: hdr(0xfff6e4, 1.2), drag: 2.4, gravity: 1.1, turb: 0.35, spin: 2.6 },
    { sprite: "streak", mode: "streak", n: 12, radius: 0.5, up: [2.5, 5], speed: [0, 0], life: [0.35, 0.7], size: [0.03, 0.05], stretch: 0.14, a: hdr(0xffe3a0, 2.6), drag: 2 },
  ] },
  toxic: { hue: HUES.G, layers: [
    { sprite: "bubble", n: 16, cone: 1, speed: [0.4, 1.8], life: [0.6, 1.3], size: [0.05, 0.14], grow: 1.4, a: hdr(0xb8ff5a, 1.8), b: hdr(0x3cc83c, 1.2), drag: 1.6, gravity: -1.2, turb: 0.2 },
    { sprite: ["smoke1", "smoke2"], add: 0, n: 7, cone: 1.4, speed: [0.3, 1.1], life: [0.9, 1.5], size: [0.2, 0.34], grow: 2, a: hdr(0x6fb03a), b: hdr(0x2c5a2c), alpha: 0.5, drag: 1.5, gravity: -0.3, spin: 0.7 },
  ] },
  frost: { hue: HUES.U, layers: [
    { sprite: "flake", mode: "tumble", n: 16, cone: 1.5, speed: [0.8, 3], life: [0.7, 1.5], size: [0.06, 0.13], a: hdr(0xe4f7ff, 2), b: hdr(0x7cc4ff, 1.3), drag: 2.4, gravity: 0.9, turb: 0.2, spin: 2 },
    { sprite: "smoke0", add: 0, n: 7, radius: 0.3, out: [0.6, 1.4], life: [0.7, 1.3], size: [0.18, 0.3], grow: 2.2, a: hdr(0xcfe8ff), alpha: 0.35, drag: 2.4, spin: 0.5 },
  ] },
  arcane: { hue: HUES.B, layers: [
    { sprite: ["rune0", "rune1", "rune2", "rune3", "rune4", "rune5"], n: 11, radius: 0.5, up: [0.5, 1.6], life: [0.7, 1.4], size: [0.09, 0.16], a: hdr(0xd9a8ff, 2.2), b: hdr(0x7a3cf0, 2), drag: 1.4, turb: 0.12, delay: [0, 0.18] },
    { sprite: "ember", n: 18, cone: 1.6, speed: [0.8, 2.6], life: [0.5, 1.1], size: [0.02, 0.05], a: hdr(0xe0b8ff, 2.6), b: hdr(0x7a2cff, 2), drag: 2, turb: 0.4 },
  ] },
  blood: { hue: HUES.B, layers: [
    { sprite: "drop", mode: "streak", add: 0, n: 18, cone: 1.2, speed: [1.8, 4.6], life: [0.4, 0.8], size: [0.03, 0.07], stretch: 0.02, a: hdr(0xc81430), b: hdr(0x640814), drag: 1.4, gravity: 10, floor: 2 },
    { sprite: "wisp0", n: 7, cone: 0.8, speed: [0.4, 1.4], life: [0.5, 1], size: [0.18, 0.3], grow: 1.5, a: hdr(0xff2848, 1.3), b: hdr(0x5a0a40, 1), alpha: 0.6, drag: 1.6 },
  ] },
  leaf: { hue: HUES.G, layers: [
    { sprite: ["leaf", "leaf2"], mode: "tumble", add: 0, n: 20, cone: 1.4, speed: [1.2, 3.6], life: [1.1, 2], size: [0.07, 0.14], a: hdr(0x8fd04a), b: hdr(0x5c9c34), drag: 2.2, gravity: 1.9, turb: 0.35, spin: 5, floor: 2 },
    { sprite: "ember", n: 10, cone: 1.5, speed: [0.4, 1.8], life: [0.6, 1.4], size: [0.02, 0.045], a: hdr(0xe8ff8a, 2.4), b: hdr(0x60d850, 1.6), drag: 1.8, turb: 0.4, gravity: -0.4 },
  ] },
  coin: { hue: HUES.M, layers: [
    { sprite: "coin", mode: "tumble", add: 0, n: 14, cone: 0.7, speed: [2.4, 4.8], life: [0.9, 1.4], size: [0.06, 0.09], a: hdr(0xffc850, 1.2), drag: 0.5, gravity: 9, spin: 14, floor: 1 },
    { sprite: "glint", n: 8, cone: 1.4, speed: [1, 3], life: [0.3, 0.7], size: [0.08, 0.16], a: hdr(0xffe7a0, 2.6), drag: 2 },
  ] },
  confetti: { hue: HUES.M, layers: [0xffcf5a, 0xff7a6a, 0x6ab8ff, 0x8fe08a, 0xd59cff].map((c): Recipe => (
    { sprite: "paper", mode: "tumble", add: 0, n: 12, cone: 0.8, speed: [3, 7], life: [1.6, 2.8], size: [0.045, 0.075], a: hdr(c), drag: 2, gravity: 2.6, turb: 0.4, spin: 9, floor: 2 })) },
};

export function burst(kit: Kit, kind: BurstKind, at: Vector3, o: { count?: number; power?: number; color?: Color; direction?: Vector3 } = {}) {
  const { layers } = BURSTS[kind], power = o.power ?? 1, total = layers.reduce((n, l) => n + l.n, 0);
  for (const l of layers) {
    const push = 0.6 + power * 0.4;
    const spray: Spray = { ...l, at, size: [l.size[0] * 1.25, l.size[1] * 1.25], n: o.count ? (l.n * o.count) / total : l.n * (0.5 + power * 0.5) };
    if (l.speed) spray.speed = [l.speed[0] * push, l.speed[1] * push];
    if (o.direction) {
      spray.dir = o.direction;
      spray.cone = (l.cone ?? 0.6) * 0.45;
    }
    if (o.color) {
      const bright = Math.max(l.a.r, l.a.g, l.a.b), top = Math.max(o.color.r, o.color.g, o.color.b, 0.001);
      spray.a = o.color.clone().multiplyScalar(bright / top);
      spray.b = spray.a.clone().multiplyScalar(0.6);
    }
    kit.particles.emit(spray);
  }
}

/* -------------------------------------------------------------- impact -- */

export function impact(kit: Kit, at: Vector3, direction: Vector3, power: number) {
  const f = clamp01(power / 8), dir = direction.clone().normalize();
  if (!dir.lengthSq()) dir.set(0, 1, 0);
  const spray = dir.clone().multiplyScalar(0.9).add(V(0, 0.55, 0)).normalize(), spot = at.clone().setY(Math.max(at.y, 0.25));
  const hot = { core: hdr(0xfff1cc, 3), main: hdr(0xff8a30, 2.6) };
  const p = kit.particles, size = 0.75 + f * 1.1;
  // A hard fan along the blow, a thin ring of slow sparks and matter that stays a little longer.
  p.emit({ sprite: "streak", mode: "streak", at: spot, n: 26 + f * 60, dir: spray, cone: 0.55, speed: [5, 11 + f * 10], life: [0.16, 0.42 + f * 0.2], size: [0.03, 0.055 + f * 0.03], stretch: 0.045, a: hdr(0xfff0c4, 5), b: hdr(0xff5a14, 2.6), drag: 3.6, gravity: 11, floor: 1 });
  p.emit({ sprite: "ember", at: spot, n: 12 + f * 30, dir: spray, cone: 1.3, speed: [1, 5 + f * 3], life: [0.4, 1], size: [0.02, 0.05], a: hdr(0xffb850, 3.4), b: hdr(0xf03008, 1.6), drag: 2.4, gravity: 6, turb: 0.15, floor: 1 });
  p.emit({ sprite: ["chip0", "chip1"], mode: "tumble", add: 0, at: spot, n: 5 + f * 20, dir: spray, cone: 0.9, speed: [2, 6 + f * 3], life: [0.5, 1], size: [0.025, 0.05 + f * 0.05], a: hdr(0x9a8672), drag: 0.8, gravity: 13, spin: 15, floor: 1 });
  p.emit({ sprite: ["smoke0", "smoke1", "smoke2", "smoke3"], add: 0, at: spot.clone().setY(0.15), n: 14 + f * 24, radius: 0.35, out: [1.2, 2.6 + f * 3], up: [0.1, 0.5], life: [0.5, 1 + f * 0.4], size: [0.12, 0.22 + f * 0.14], grow: 2.8, a: hdr(0xc9b8a2), b: hdr(0x958878), alpha: 0.42, drag: 3.4, spin: 1 });
  kit.flare(spot, hot, size * 1.15, 0.2 + f * 0.12);
  kit.shock(at.clone().setY(0.05), 1 + f * 2.2, hdr(0xffd9a4, 1.1), 0.36 + f * 0.24, 0.3, hdr(0xb06a3a, 0.8));
  kit.light(spot.clone().setY(0.9), hdr(0xffa050), 10 + f * 22, 0.28 + f * 0.2);
  if (power >= 3) {
    const act = new Act(0, 0.24), cut = kit.own(act, "slash"), cam = V().setFromMatrixColumn(kit.ctx.camera.matrixWorld, 0), up = V().setFromMatrixColumn(kit.ctx.camera.matrixWorld, 1);
    cut.colors(hdr(0xfff0d0, 3), hdr(0xff6a28, 2.4));
    cut.p.w = Math.atan2(dir.dot(up), dir.dot(cam)) + Math.PI / 2 + kit.rand.range(-0.4, 0.4);
    cut.mesh.position.copy(spot);
    act.span(0, 0.24, (k) => {
      cut.k = outCubic(k);
      cut.fade = kit.calm ? 0.4 : 1;
      cut.mesh.scale.setScalar(size * 1.35);
    });
    void kit.play(act);
  }
  if (power >= 6) {
    crackOpen(kit, at, 1.1 + f * 0.9, hot.main, hdr(0xa02808, 1), 0.9, 0.5);
    kit.rocks.throw(at, 5 + Math.round(f * 5), { size: [0.05, 0.13], speed: [1.5, 3.4], up: [2.4, 4.6], tint: hdr(0x7a6a5a), glow: 0.6, life: 1 });
  }
  kit.ctx.shake(0.16 + f * 0.5);
  if (power >= 4) kit.ctx.flash(0.08 + f * 0.18, hdr(0xffd9a8));
}

/** Fractured table that glows, cools and heals. */
export function crackOpen(kit: Kit, at: Vector3, radius: number, a: Color, b: Color, seconds: number, heat = 1, open = 0.12) {
  const act = new Act(0, seconds), c = kit.own(act, "crack");
  c.colors(a, b);
  c.mesh.position.set(at.x, 0.026, at.z);
  c.mesh.rotation.y = kit.rand.range(0, 6);
  c.mesh.scale.setScalar(radius);
  act.span(0, seconds, (k, _dt, t) => {
    c.k = outCubic(clamp01(t / open));
    c.p.x = heat * (1 - part(k, 0.25, 0.95));
    c.fade = 1 - part(k, 0.6, 1);
  });
  void kit.play(act);
}

/* --------------------------------------------------------------- bolts -- */

/** Curve from one point to the other that leaves the table. */
function arc(from: Vector3, to: Vector3, lift: number, side: number) {
  const flat = V(to.x - from.x, 0, to.z - from.z), across = V(-flat.z, 0, flat.x).normalize().multiplyScalar(side);
  return (k: number, out: Vector3) => {
    const h = 4 * k * (1 - k);
    return out.lerpVectors(from, to, k).addScaledVector(across, h).add(V(0, h * lift, 0));
  };
}

function strike(kit: Kit, at: Vector3, key: HueKey, power: number) {
  const hue = HUES[key], f = clamp01(power / 7), s = 1 + f * 0.9;
  const kinds: Record<HueKey, BurstKind[]> = { W: ["holy"], U: ["shard", "frost"], B: ["arcane", "smoke"], R: ["spark", "ember"], G: ["leaf", "toxic"], C: ["shard"], M: ["spark", "arcane"] };
  const spot = at.clone().setY(Math.max(0.3, at.y));
  for (const kind of kinds[key]) burst(kit, kind, spot, { power: 0.8 + f * 1.4 });
  kit.particles.emit({ sprite: "streak", mode: "streak", at: spot, n: 18 + f * 26, cone: 2, up: [0, 2], speed: [4, 9 + f * 5], life: [0.18, 0.45], size: [0.03, 0.055], stretch: 0.045, a: hue.core, b: hue.main, drag: 4, gravity: 6, floor: 1 });
  kit.flare(spot, hue, 1.1 * s, 0.34);
  kit.shock(at.clone().setY(0.05), 1.3 * s, hue.main.clone().multiplyScalar(0.55), 0.5, 0.26, hue.deep);
  kit.pool(at, hue, 1.7 * s, 0.7);
  kit.light(spot.clone().setY(1), hue.main, 14 + f * 18, 0.4);
  kit.ctx.shake(0.12 + f * 0.35);
  kit.ctx.flash(0.08 + f * 0.2, hue.main);
}

export function bolt(kit: Kit, from: Vector3, to: Vector3, o: { colors?: ManaColor[]; power?: number } = {}): Promise<void> {
  const colors = o.colors ?? [], key: HueKey = colors.length > 1 ? "M" : (colors[0] ?? "C"), hue = HUES[key], power = o.power ?? 2;
  const a = from.clone(), b = to.clone(), far = a.distanceTo(b), big = 0.8 + clamp01(power / 7) * 0.7;
  a.y = Math.max(a.y, 0.35);
  b.y = Math.max(b.y, 0.2);
  if (kit.calm) {
    const act = new Act(0.25, 0.3);
    act.span(0, 0.3, (k) => kit.ribbons.line([a, b], { color: hue.main, width: 0.1, alpha: 1 - k })).at(0.2, () => strike(kit, b, key, power));
    return kit.play(act);
  }
  const p = kit.particles, rib = kit.ribbons, head = V(), tmp = V();
  const spray = (dt: number, rate: number, s: Omit<Spray, "n" | "at">) => p.emit({ ...s, at: head, n: rate * dt });

  if (key === "W") {
    // Charge, then a lance that crosses in a blink and leaves a line of light.
    const act = new Act(0.36, 0.72), dir = V().subVectors(b, a).normalize(), start = V(), end = V();
    p.emit({ sprite: "streak", mode: "streak", at: a, n: 18, cone: 3, speed: [1.5, 3], life: [0.18, 0.24], size: [0.03, 0.05], stretch: 0.06, a: hue.main, b: hue.core, to: a, pull: 1.5 });
    kit.flare(a, hue, 0.9 * big, 0.3);
    act.span(0.14, 0.36, (k, dt) => {
      const e = inCubic(k);
      end.lerpVectors(a, b, clamp01(e * 1.05));
      start.copy(end).addScaledVector(dir, -Math.min(3.4, far * 0.6) * Math.min(1, e * 3));
      if (start.distanceTo(end) > a.distanceTo(end)) start.copy(a);
      const mid = tmp.lerpVectors(start, end, 0.55).clone();
      rib.line([start, mid, end], { color: hue.main, width: 0.05, end: 0.34 * big, startAlpha: 0 });
      rib.line([mid, end], { color: hue.core, width: 0.02, end: 0.13 * big });
      head.copy(end);
      spray(dt, 160, { sprite: "glint", cone: 3, speed: [0.2, 1], life: [0.3, 0.7], size: [0.05, 0.14], a: hue.core, b: hue.main, drag: 2 });
      spray(dt, 40, { sprite: "feather", mode: "tumble", add: 0, cone: 3, speed: [0.4, 1.2], life: [0.8, 1.4], size: [0.1, 0.17], a: hdr(0xfff4e0, 1.2), gravity: 0.7, drag: 1.5, spin: 2, turb: 0.2 });
    });
    act.at(0.36, () => strike(kit, b, key, power));
    act.span(0.36, 0.72, (k) => rib.line([a, tmp.lerpVectors(a, b, 0.5).clone(), b], { color: hue.main, width: 0.12 * (1 - k), end: 0.22 * big * (1 - k), alpha: (1 - k) * 0.6 }));
    return kit.play(act);
  }

  const time = { U: 0.4, B: 0.52, R: 0.42, G: 0.48, C: 0.36, M: 0.48 }[key] * lerp(0.8, 1.15, clamp01(far / 10));
  const act = new Act(time, time + 0.4), side = kit.rand.range(-0.8, 0.8);
  const path = arc(a, b, { U: 0.7, B: 0.35, R: 1.5, G: 0.9, C: 0.6, M: 1 }[key] * clamp01(far / 5), key === "B" ? side * 1.6 : side);
  const trails: Trail[] = [], ends: Vector3[] = [];
  const u = V(), v = V(), w = V();
  /** Point on a helix around the flight path. */
  const wind = (k: number, turn: number, r: number, out: Vector3) => {
    path(clamp01(k), out);
    u.subVectors(path(clamp01(k + 0.02), v), path(clamp01(k - 0.02), w)).normalize();
    v.crossVectors(u, UP).normalize();
    w.crossVectors(v, u);
    return out.addScaledVector(v, Math.cos(turn) * r).addScaledVector(w, Math.sin(turn) * r);
  };
  const strands: number = { U: 3, B: 4, R: 2, G: 3, C: 1, M: Math.max(3, colors.length) }[key];
  for (let i = 0; i < strands; i++) {
    trails.push(new Trail({ U: 0.2, B: 0.3, R: 0.24, G: 0.3, C: 0.16, M: 0.26 }[key]));
    ends.push(V());
  }
  const draw = (fade: number) => trails.forEach((trail, i) => {
    const pts = trail.points;
    if (key === "U") {
      if (i < 2) rib.line(pts, { style: "water", color: i ? hue.alt : hue.main, width: 0.01, end: 0.15 * big, alpha: fade, startAlpha: 0, seed: i * 0.3 });
      else rib.line(pts, { color: hue.core, width: 0.02, end: 0.14 * big, alpha: fade * 0.4, startAlpha: 0 });
    } else if (key === "B") rib.line(pts, { style: "shade", color: hdr(0x140822), tint: i % 2 ? hue.alt : hue.main, width: 0.02, end: (0.3 - i * 0.04) * big, alpha: fade, startAlpha: 0.2, seed: i * 0.23 });
    else if (key === "R") rib.line(pts, { style: "fire", color: hue.main, tint: hue.deep, width: 0.1, end: (i ? 0.22 : 0.42) * big, alpha: fade * 0.7, seed: i * 0.4 });
    else if (key === "G") rib.line(pts, { style: "vine", color: hdr(0x4c8a34), tint: hue.alt.clone().multiplyScalar(0.7), width: 0.01, end: 0.075 * big, alpha: fade, startAlpha: 0, seed: i * 0.3 });
    else if (!colors.length) rib.line(pts, { color: hue.main, width: 0.02, end: 0.24 * big, alpha: fade, startAlpha: 0 });
    else rib.line(pts, { color: HUES[colors[i % colors.length]].main, width: 0.02, end: 0.17 * big, alpha: fade * 0.7, startAlpha: 0 });
  });
  act.span(0, time, (raw, dt, t) => {
    const k = lerp(inOut(raw), raw * raw, 0.55);
    path(k, head);
    const open = Math.sin(Math.PI * Math.min(1, raw * 1.02)) ** 0.7;
    trails.forEach((trail, i) => {
      const r = { U: i < 2 ? 0.24 : 0.03, B: 0.2 + i * 0.07, R: 0.05, G: 0.22, C: 0, M: 0.26 }[key] * open * big;
      const turn = t * { U: 26, B: 9 + i * 3, R: 20, G: 15, C: 0, M: 22 }[key] + (i / strands) * Math.PI * 2;
      trail.push(wind(k, turn, r, ends[i]), dt);
    });
    draw(1);
    if (key === "U") {
      spray(dt, 120, { sprite: "drop", mode: "streak", add: 0, cone: 3, speed: [0.5, 2], life: [0.3, 0.6], size: [0.025, 0.05], stretch: 0.03, a: hdr(0xa8e4ff, 1.4), gravity: 7, drag: 1 });
      spray(dt, 60, { sprite: "glow", cone: 3, speed: [0, 0.4], life: [0.2, 0.35], size: [0.16, 0.3], grow: 0.3, a: hue.main, alpha: 0.3 });
      if (Math.floor(t * 40) % 2) rib.lightning(ends[0], ends[1], { color: hue.core, width: 0.05, seed: Math.floor(t * 40) * 0.13, jag: 0.12, branches: 0 });
    } else if (key === "B") {
      spray(dt, 90, { sprite: ["smoke0", "smoke1", "smoke2"], add: 0, cone: 3, speed: [0.1, 0.6], life: [0.4, 0.8], size: [0.12, 0.24], grow: 1.8, a: hdr(0x2a1838), b: hdr(0x120a1c), alpha: 0.7, spin: 1.5, drag: 1 });
      spray(dt, 80, { sprite: "ember", cone: 3, speed: [0.3, 1.4], life: [0.4, 0.8], size: [0.02, 0.04], a: hue.main, b: hue.alt, turb: 0.4, drag: 1.4 });
    } else if (key === "R") {
      spray(dt, 130, { sprite: ["smoke1", "smoke3", "wisp0"], cone: 3, speed: [0.1, 0.7], life: [0.18, 0.4], size: [0.16 * big, 0.3 * big], grow: 0.5, a: hue.main, b: hue.deep, alpha: 0.4, spin: 3 });
      spray(dt, 110, { sprite: "ember", cone: 3, speed: [0.4, 2], life: [0.4, 1], size: [0.02, 0.05], a: hue.core, b: hue.main, gravity: 1.5, turb: 0.3, drag: 1.6 });
      spray(dt, 30, { sprite: ["smoke0", "smoke2"], add: 0, cone: 3, speed: [0.1, 0.4], life: [0.6, 1], size: [0.14, 0.24], grow: 2, a: hdr(0x3a2a26), alpha: 0.4, spin: 0.8 });
      spray(dt, 70, { sprite: "glow", cone: 0, speed: [0, 0], life: [0.06, 0.09], size: [0.36 * big, 0.44 * big], a: hue.alt, alpha: 0.6 });
    } else if (key === "G") {
      spray(dt, 90, { sprite: "thorn", mode: "streak", add: 0, cone: 1.4, dir: u, speed: [2, 6], life: [0.25, 0.5], size: [0.07, 0.13], stretch: 0.01, a: hdr(0x7a9c3c), b: hdr(0xc8dc7a), drag: 3 });
      spray(dt, 60, { sprite: ["leaf", "leaf2"], mode: "tumble", add: 0, cone: 3, speed: [0.4, 1.4], life: [0.6, 1.2], size: [0.05, 0.1], a: hdr(0x86c846), gravity: 1.6, drag: 1.5, spin: 6, turb: 0.2 });
      spray(dt, 60, { sprite: "ember", cone: 3, speed: [0.2, 1], life: [0.4, 0.9], size: [0.02, 0.04], a: hue.alt, b: hue.main, turb: 0.3 });
    } else {
      spray(dt, 90, { sprite: "glint", cone: 3, speed: [0.2, 1.2], life: [0.3, 0.7], size: [0.05, 0.12], a: key === "M" ? HUES[colors[Math.floor(t * 60) % colors.length]].main : hue.main, drag: 2 });
      spray(dt, 60, { sprite: "glow", cone: 0, speed: [0, 0], life: [0.06, 0.1], size: [0.24 * big, 0.32 * big], a: hue.main, alpha: 0.35 });
    }
  });
  act.at(time, () => strike(kit, b, key, power));
  act.span(time, time + 0.25, (k, dt) => {
    trails.forEach((trail) => trail.push(b, dt));
    draw(1 - k);
  });
  return kit.play(act);
}

/* ---------------------------------------------------------------- mana -- */

export function mana(kit: Kit, from: Vector3, to: Vector3, color: ManaColor | "C") {
  const hue = HUES[color], a = from.clone().setY(Math.max(from.y, 0.2)), b = to.clone().setY(Math.max(to.y, 0.2)), far = a.distanceTo(b);
  const time = 0.34 + clamp01(far / 12) * 0.2, act = new Act(time, time + 0.3), path = arc(a, b, 0.5 + far * 0.1, kit.rand.range(-1, 1) * (0.3 + far * 0.08));
  const trail = new Trail(0.22), head = V();
  const motif: Record<ManaColor | "C", Partial<Spray>> = {
    W: { sprite: "glint" }, U: { sprite: "bubble" }, B: { sprite: ["wisp0", "ember"] }, R: { sprite: "ember", gravity: -1 }, G: { sprite: ["leaf", "ember"], mode: "tumble" }, C: { sprite: "glint" },
  };
  kit.particles.emit({ sprite: "ring", mode: "flat", at: a.clone().setY(0.08), n: 1 / kit.particles.density, speed: [0, 0], life: [0.35, 0.35], size: [0.2, 0.2], grow: 2.6, a: hue.main, alpha: 0.5 });
  act.span(0, time, (raw, dt) => {
    const k = inOut(raw) * 0.6 + raw * 0.4;
    trail.push(path(k, head), dt);
    kit.ribbons.line(trail.points, { color: hue.main, width: 0.01, end: 0.13, startAlpha: 0 });
    kit.particles.emit({ at: head, n: dt * 70, cone: 3, speed: [0.1, 0.6], life: [0.25, 0.6], size: [0.03, 0.08], a: hue.core, b: hue.main, drag: 1.5, sprite: "ember", ...motif[color] });
    kit.particles.emit({ sprite: "glow", at: head, n: dt * 60, speed: [0, 0], life: [0.05, 0.08], size: [0.17, 0.22], a: hue.main, alpha: 0.5 });
  });
  act.at(time, () => {
    kit.particles.emit({ sprite: "streak", mode: "streak", at: b, n: 9, cone: 3, speed: [1, 3], life: [0.15, 0.3], size: [0.02, 0.04], stretch: 0.06, a: hue.core, b: hue.main, drag: 4 });
    kit.flare(b, hue, 0.55, 0.25);
  });
  act.span(time, time + 0.22, (k, dt) => {
    trail.push(b, dt);
    kit.ribbons.line(trail.points, { color: hue.main, width: 0.01, end: 0.13, alpha: 1 - k, startAlpha: 0 });
  });
  void kit.play(act);
}
