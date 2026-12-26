// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// What the recipes of pip and umbra share: a compact skinned model that still knows its rest shape,
// and every performance of the web version, played by its own performer and written down as keys.
// pets2_library.gd in this folder turns the keys into an AnimationLibrary.
import { BufferAttribute, Quaternion, SkinnedMesh, Vector3, type BufferGeometry, type Mesh, type Object3D } from "three";
import type { Battlefield, Companion, StageEvent } from "@lumen/contracts";
import { CHANNELS, perform, rest, type Performance, type Pose } from "@lumen/companions/acting";
import type { Rig } from "@lumen/companions/rig";
import type { Recipe } from "../page";

/** The parts of a performer that TypeScript hides. */
interface Performer {
  rig: Rig;
  acts: Record<string, Performance>;
  fidgets: Performance[];
  pokes: Performance[];
  playing: { act: Performance }[];
  rand(): number;
  pose(p: Pose, dt: number, t: number): void;
  measure(p: Pose, dt: number): void;
  react(event: StageEvent): void;
}

const STEP = 1 / 60;
/** Springs swing on for a while after a performance. */
const TAIL = 0.6;
/** What the scripts in Godot need to know besides the bones. */
const VALUES: (keyof Pose)[] = ["x", "y", "z", "nod", "sway", "ears", "wag", "lid", "low", "anger", "happy", "pupil", "eyeX", "eyeY", "smile", "open", "glow", "special", "hide", "hold"];

/* -------------------------------------------------------------- model --- */

const pack = (v: number, from: number, to: number) => Math.min(1, Math.max(0, (v - from) / (to - from)));
/** Masks lie between -1 and 4, places at rest between -1 and 2. */
const mask = (v: number) => pack(v, -1, 4), place = (v: number) => pack(v, -1, 2);
const exact = (v: number) => Math.round(v * 65535) / 65535;

function octahedron(x: number, y: number, z: number): [number, number] {
  const l = Math.abs(x) + Math.abs(y) + Math.abs(z);
  let a = x / l, b = y / l;
  if (z < 0) [a, b] = [(1 - Math.abs(b)) * (a < 0 ? -1 : 1), (1 - Math.abs(a)) * (b < 0 ? -1 : 1)];
  return [exact(a * 0.5 + 0.5), exact(b * 0.5 + 0.5)];
}
function direction(a: number, b: number): Vector3 {
  const n = new Vector3(a * 2 - 1, b * 2 - 1, 0);
  n.z = 1 - Math.abs(n.x) - Math.abs(n.y);
  const t = Math.max(-n.z, 0);
  n.x += n.x >= 0 ? -t : t;
  n.y += n.y >= 0 ? -t : t;
  return n.normalize();
}

/**
 * Godot skins a mesh before the shader runs, so the place and normal at rest travel along. The
 * tangent is a fixed function of the normal at rest (rest_frame in toy.gdshaderinc): what became
 * of it tells the shader how a bone has turned. `plain` models get all their colors from the shader.
 */
function compact(mesh: Mesh, plain: boolean) {
  const g: BufferGeometry = mesh.geometry, a = g.attributes, count = a.position.count;
  const pairs: number[][] = [], tangent = new Float32Array(count * 4), skinned = mesh instanceof SkinnedMesh;
  for (let i = 0; i < count; i++) {
    const at = [0, 1, 2].map((k) => place(a.position.getComponent(i, k)));
    const n = octahedron(a.normal.getX(i), a.normal.getY(i), a.normal.getZ(i)), d = direction(...n);
    const lean = 1 / (1 + d.y + 1e-4);
    tangent.set([1 - d.x * d.x * lean, -d.x, -d.x * d.z * lean, 1], i * 4);
    const t = new Vector3(tangent[i * 4], tangent[i * 4 + 1], tangent[i * 4 + 2]).normalize();
    t.toArray(tangent, i * 4);
    if (a.aFlame) {
      const root = [0, 1, 2].map((k) => place(a.aRoot.getComponent(i, k)));
      pairs.push([a.aFlame.getX(i), a.aFlame.getY(i), a.aFlame.getZ(i), a.aFlame.getW(i), root[0], root[1], root[2], at[0], at[1], at[2], ...n]);
    } else {
      const m = [0, 1, 2, 3].map((k) => mask(a.aMask.getComponent(i, k)));
      // A plain model has no roughness of its own either, which saves the last pair.
      const [x, y, z] = skinned ? at : [0, 0, 0];
      pairs.push([plain && skinned ? z : a.aSurf.getX(i), a.aSurf.getW(i), ...m, x, y, ...(skinned ? n : [0, 0]), plain ? 0 : z, 0]);
    }
  }
  for (const name of ["aSurf", "aMask", "aFlame", "aRoot", ...(plain ? ["color"] : [])]) g.deleteAttribute(name);
  for (let k = 0; k < 6; k++) g.setAttribute("pair" + k, new BufferAttribute(Float32Array.from({ length: count * 2 }, (_, i) => pairs[i >> 1][k * 2 + (i & 1)]), 2));
  if (!skinned) return;
  g.setAttribute("tangent", new BufferAttribute(tangent, 4));
  g.setAttribute("skinIndex", new BufferAttribute(Uint8Array.from(a.skinIndex.array), 4));
  const weights = new Uint8Array(count * 4);
  for (let i = 0; i < count; i++) {
    const w = [0, 1, 2, 3].map((k) => Math.round(a.skinWeight.getComponent(i, k) * 255));
    w[0] += 255 - w[0] - w[1] - w[2] - w[3];
    weights.set(w, i * 4);
  }
  g.setAttribute("skinWeight", new BufferAttribute(weights, 4, true));
}

/* ------------------------------------------------------------- acting --- */

type Keys = number[][];
/** Fractions of a power of two pack well, and these are finer than any tolerance here. */
const coarse = (v: number) => Math.round(v * 4096) / 4096;
/** Keeps the keys that a straight line between their neighbours doesn't give. */
function thin(keys: Keys, tolerance: number): Keys {
  const kept = [keys[0]];
  for (let a = 0; a < keys.length - 1;) {
    let b = a + 1;
    for (let c = a + 2; c < keys.length; c++) {
      const from = keys[a], to = keys[c];
      let straight = true;
      for (let i = a + 1; i < c && straight; i++) {
        const k = (keys[i][0] - from[0]) / (to[0] - from[0]);
        for (let j = 1; j < from.length; j++) if (Math.abs(from[j] + (to[j] - from[j]) * k - keys[i][j]) > tolerance) { straight = false; break; }
      }
      if (!straight) break;
      b = c;
    }
    kept.push(keys[b]);
    a = b;
  }
  return kept.map((k) => k.map(coarse));
}
const same = (a: number[], b: number[], tolerance: number) => a.every((v, i) => Math.abs(v - b[i]) <= tolerance);
const LIMITS = { position: 8e-4, rotation: 2.2e-3, scale: 1.5e-3 } as const;
type Channel = keyof typeof LIMITS;

function bake(actor: Performer): string {
  const { rig } = actor, turned = new Quaternion();
  // Oscillations that belong to the clock and not to a performance are played live in Godot. The clock
  // reads NaN here, and that is where they end.
  const sine = Math.sin;
  Math.sin = (x) => (Number.isNaN(x) ? 0 : sine(x));
  const step = (p: Pose) => {
    if (p.nod > 0) p.nod *= 0.62;
    rig.reset();
    actor.measure(p, STEP);
    actor.pose(p, STEP, NaN);
  };
  const settle = () => { for (let i = 0; i < 400; i++) step(rest()); };
  const read = () => rig.bones.map((b) => ({ position: b.position.toArray(), rotation: turned.setFromEuler(b.rotation).toArray() as number[], scale: b.scale.toArray() }));
  settle();
  const neutral = read();
  const clips: Record<string, unknown> = {};
  for (const [name, act] of Object.entries(performances(actor))) {
    settle();
    const frames = Math.round((act.seconds + TAIL) / STEP);
    const tracks = rig.bones.map(() => ({ position: [] as Keys, rotation: [] as Keys, scale: [] as Keys })), values = VALUES.map(() => [] as Keys);
    for (let f = 0; f <= frames; f++) {
      const t = f * STEP, p = rest();
      if (t < act.seconds) perform(act, t, p, 1);
      VALUES.forEach((v, i) => values[i].push([t, p[v]]));
      if (f) step(p);
      const now = f ? read() : neutral;
      now.forEach((b, i) => {
        const before = tracks[i].rotation.at(-1);
        if (before && before.slice(1).reduce((s, v, k) => s + v * b.rotation[k], 0) < 0) b.rotation = b.rotation.map((v) => -v);
        for (const c of Object.keys(LIMITS) as Channel[]) tracks[i][c].push([t, ...b[c]]);
      });
    }
    const bones: Record<string, Partial<Record<Channel, Keys>>> = {};
    tracks.forEach((track, i) => {
      for (const c of Object.keys(LIMITS) as Channel[]) {
        if (track[c].every((k) => same(k.slice(1), neutral[i][c], LIMITS[c]))) continue;
        (bones[rig.bones[i].name] ??= {})[c] = thin(track[c], LIMITS[c]);
      }
    });
    clips[name] = {
      seconds: act.seconds, length: frames * STEP, cues: act.cues ?? [], bones,
      values: Object.fromEntries(VALUES.map((v, i) => [snake(v), values[i]] as const).filter(([, k]) => k.some((x) => x[1] !== 0)).map(([v, k]) => [v, thin(k, 4e-3)])),
    };
  }
  Math.sin = sine;
  rig.reset();
  return JSON.stringify({ neutral: Object.fromEntries(rig.bones.map((b, i) => [b.name, neutral[i]])), values: VALUES.map(snake), clips });
}
const snake = (name: string) => name.replace(/[A-Z]/g, (c) => "_" + c.toLowerCase());

function performances(actor: Performer): Record<string, Performance> {
  const all: Record<string, Performance> = { ...actor.acts };
  actor.fidgets.forEach((f, i) => (all["fidget_" + (i + 1)] = f));
  actor.pokes.forEach((f, i) => (all["poke_" + (i + 1)] = f));
  // The small answers are private to the performer: ask for each and look what it plays.
  const at = new Vector3(), luck = actor.rand;
  actor.rand = () => 0.1;
  const answers: Record<string, StageEvent> = {
    turn: { type: "turn", mine: true, turn: 1 }, nod: { type: "enter", colors: [], mine: true, at }, charge: { type: "attack", count: 1, mine: true }, brace: { type: "attack", count: 1, mine: false },
    wince: { type: "death", colors: [], mine: true, at }, smirk: { type: "death", colors: [], mine: false, at }, glad: { type: "life", delta: 1, mine: true, at }, duck: { type: "sweep", at },
  };
  for (const [name, event] of Object.entries(answers)) {
    actor.playing = [];
    actor.react(event);
    all[name] = actor.playing[0].act;
  }
  actor.playing = [];
  actor.rand = luck;
  return all;
}

/* ------------------------------------------------------------- recipe --- */

export function recipe(id: string): Recipe {
  let keys = "";
  return {
    prepare(made: Battlefield | Companion) {
      const actor = made as unknown as Performer;
      keys = bake(actor);
      // Export the shape as it was modelled.
      actor.rig.reset();
    },
    name(_root: Object3D, drawables: Mesh[]) {
      const names = drawables.map((d) => (d.renderOrder === 1 ? "Ground" : d.renderOrder === 3 ? "Shadow" : d instanceof SkinnedMesh ? "Body" : "Eyes"));
      drawables.forEach((d, i) => {
        d.name = names[i];
        (d.material as { name: string }).name = names[i].toLowerCase();
        if (names[i] !== "Ground") compact(d, id === "umbra" || names[i] === "Eyes");
      });
    },
    order: Array.from({ length: 6 }, (_, i) => "pair" + i),
    models: [{ file: "models/" + id, nodes: id === "umbra" ? ["root", "Body", "Shadow"] : ["root", "Body"] }],
    // Both reflect the same little photo studio, which has no fine detail.
    pictures: (found) => [{ file: "../shared/pets2/textures/studio", texture: found.get("environment")!, scale: 0.5 }],
    files: () => ({ ["../../.godot/pets2/" + id + ".json"]: keys }),
  };
}
