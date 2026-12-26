// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// What the recipes of Ember and Tock share: small vertices, and the acting as sampled clips.
// The web version acts in code. This plays every performance on its own, takes away what the animal
// does anyway (breath, idle tail, clockwork), and writes what is left of each bone at 60 Hz to
// acting.json, which acting.gd turns into an AnimationLibrary.
import { BufferAttribute, type Bone, type BufferGeometry, type Euler, type Mesh, type Object3D, Vector3 } from "three";
import type { Companion, StageEvent } from "@lumen/contracts";
import { perform, rest, type Performance, type Pose } from "@lumen/companions/acting";

/** The parts of the web version's Performer that matter here. */
interface Inner {
  ctx: unknown; sound: unknown; rand: () => number;
  acts: Record<string, Performance>; fidgets: Performance[]; pokes: Performance[];
  rig: { bones: Bone[]; rest: Vector3[]; reset(): void };
  play(act: Performance, name: string): void;
  measure(p: Pose, dt: number): void;
  pose(p: Pose, dt: number, t: number): void;
  react(e: StageEvent): void;
  after(seconds: number, run: () => void): void;
  dispose(): void;
}

const DT = 1 / 60;
/** Pictures of the web lab start a performance at half a second, so clips do too. */
const START = 0.5;
/** Springs may swing this long after a performance has ended. */
const SETTLE = 1.4;
const FACE = ["lid", "low", "anger", "happy", "pupil", "eyeX", "eyeY", "smile", "open", "glow", "special", "hold"] as const;

/** The small answers to the match aren't exported, but an animal plays them when something happens. */
function answers(pet: Inner): Record<string, Performance> {
  const found: Record<string, Performance> = {}, at = new Vector3(), mine = true, colors: [] = [];
  const events: [string, StageEvent][] = [
    ["turn", { type: "turn", mine, turn: 1 }], ["nod", { type: "enter", colors, mine, at }], ["charge", { type: "attack", count: 1, mine }],
    ["brace", { type: "attack", count: 1, mine: false }], ["wince", { type: "death", colors, mine, at }], ["smirk", { type: "death", colors, mine: false, at }],
    ["glad", { type: "life", delta: 2, mine, at }], ["duck", { type: "sweep", at }],
  ];
  const play = pet.play, rand = pet.rand;
  pet.rand = () => 0;
  for (const [name, event] of events) {
    pet.play = (act) => { found[name] = act; };
    pet.react(event);
    if (!found[name]) throw new Error("No answer to " + name);
  }
  Object.assign(pet, { play, rand });
  return found;
}

/** `live` names bones that the scene moves by itself. */
export function bake(made: Companion, fidgets: string[], live: string[] = []) {
  const pet = made as unknown as Inner, make = made.constructor as new (ctx: unknown, sound: unknown) => Inner;
  const acts: Record<string, Performance> = { ...pet.acts, ...answers(pet) };
  if (pet.fidgets.length !== fidgets.length) throw new Error("Name every fidget");
  pet.fidgets.forEach((act, i) => { acts["fidget_" + fidgets[i]] = act; });
  pet.pokes.forEach((act, i) => { acts["poke_" + (i + 1)] = act; });
  const clips = Object.entries(acts).map(([name, act]) => {
    const actor = new make(pet.ctx, pet.sound), calm = new make(pet.ctx, pet.sound);
    const step = (who: Inner, p: Pose, t: number) => { who.measure(p, DT); who.rig.reset(); who.pose(p, DT, t); };
    for (let t = DT; t < START + 1e-6; t += DT) for (const who of [actor, calm]) step(who, rest(), t);
    const bones = actor.rig.bones.map((b) => ({ name: b.name, order: "", rotation: [0, 0, 0], position: [0, 0, 0], scale: [0, 0, 0] }));
    const face = Object.fromEntries(FACE.map((c) => [c, [0] as number[]])), frames = Math.ceil((act.seconds + SETTLE) / DT);
    for (let i = 1; i <= frames; i++) {
      const t = i * DT, p = rest();
      if (t < act.seconds) perform(act, t, p, Math.min(1, t / 0.07));
      for (const c of FACE) face[c].push(p[c]);
      if (p.nod > 0) p.nod *= 0.62;
      step(actor, p, START + t);
      step(calm, rest(), START + t);
      actor.rig.bones.forEach((a, k) => {
        const b = calm.rig.bones[k], into = bones[k], minus = (x: Vector3 | Euler, y: Vector3 | Euler) => [x.x - y.x, x.y - y.y, x.z - y.z];
        into.order = a.rotation.order;
        into.rotation.push(...minus(a.rotation, b.rotation));
        into.position.push(...minus(a.position, b.position));
        into.scale.push(...minus(a.scale, b.scale));
      });
    }
    actor.dispose();
    calm.dispose();
    return { name, seconds: act.seconds, cues: act.cues ?? [], face, bones: bones.filter((b) => !live.includes(b.name)) };
  });
  const text = JSON.stringify({ rate: 60, clips }, (_, v) => (typeof v === "number" ? Math.round(v * 1e5) / 1e5 : v));
  void save("acting.json", btoa(text));
}

/** Half the bytes for each vertex. Masks are -1..2 in the web version and 0..1 in the file. */
export function slim(root: Object3D) {
  root.traverse((o) => {
    const g = (o as Mesh).geometry as BufferGeometry | undefined;
    if (!g) return;
    const { skinIndex, skinWeight, aMask, aSurf, aFlame } = g.attributes as Record<string, BufferAttribute>;
    if (skinIndex) {
      g.setAttribute("skinIndex", new BufferAttribute(Uint8Array.from(skinIndex.array), 4));
      const weights = new Uint8Array(skinWeight.array.length);
      for (let i = 0; i < skinWeight.count; i++) {
        const w = [0, 1, 2, 3].map((k) => Math.round(skinWeight.getComponent(i, k) * 255));
        w[w.indexOf(Math.max(...w))] += 255 - w.reduce((a, b) => a + b);
        weights.set(w, i * 4);
      }
      g.setAttribute("skinWeight", new BufferAttribute(weights, 4, true));
    }
    if (aFlame) for (const name of ["color", "aSurf", "aMask"]) g.deleteAttribute(name);
    else if (aMask) {
      g.setAttribute("aMask", new BufferAttribute(new Float32Array(aMask.array).map((v) => (v + 1) / 3), 4));
      // Occlusion goes to the alpha of the color. Nothing keeps its glow: the shaders paint it.
      const surf = new Float32Array(aSurf.count * 3);
      for (let i = 0; i < aSurf.count; i++) surf.set([aSurf.getX(i), aSurf.getY(i), aSurf.getW(i)], i * 3);
      g.setAttribute("aSurf", new BufferAttribute(surf, 3));
    }
  });
}

/** Names meshes and their materials in the order in which they were built. */
export function names(...list: [mesh: string, material: string][]) {
  return (_root: Object3D, drawables: Mesh[]) => {
    if (drawables.length !== list.length) throw new Error(`Expected ${list.length} meshes, found ${drawables.length}`);
    drawables.forEach((d, i) => { [d.name] = list[i]; (d.material as { name: string }).name = list[i][1]; });
  };
}

/** Bones in their rest pose. */
export const settle = (made: Companion) => (made as unknown as Inner).rig.reset();
