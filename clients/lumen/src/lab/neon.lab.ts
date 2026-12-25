// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//   m=neon                     the table           cam=menu | corner | left | right | prop:<n>
//   poke=0@0.5,3@1             click props at times (props=1 lists them)
//   event=signature@0.5        turn, theirs, cast, enter, signature, attack, impact, heavy, death, life, gain, sweep, won, lost
//   cards=1                    dummy cards for readability
//   info=1, leak=1             renderer counts, load and dispose repeatedly
import { Mesh, MeshStandardMaterial, Raycaster, Vector2, Vector3 } from "three";
import type { BattlefieldInfo, StageEvent } from "../contracts";
import { info } from "../battlefields/neon";
import { block } from "../battlefields/neon/kit";
import { TABLE_POSE } from "../stage/stage";
import type { Lab } from "./main";

const at = new Vector3(1.2, 0.1, 2);
const EVENTS: Record<string, StageEvent> = {
  turn: { type: "turn", mine: true, turn: 3 }, theirs: { type: "turn", mine: false, turn: 4 },
  cast: { type: "cast", colors: ["U", "R"], mine: true }, enter: { type: "enter", colors: ["R"], mine: true, at },
  signature: { type: "enter", colors: ["U", "R"], mine: true, at, signature: "storm" },
  attack: { type: "attack", count: 3, mine: true }, impact: { type: "impact", power: 3, at, mine: true },
  heavy: { type: "impact", power: 7, at, mine: false }, death: { type: "death", colors: ["B"], mine: true, at },
  life: { type: "life", delta: -6, mine: true, at: new Vector3(0, 0, 6) }, gain: { type: "life", delta: 4, mine: true, at: new Vector3(0, 0, 6) },
  sweep: { type: "sweep", at: new Vector3() }, won: { type: "gameover", won: true }, lost: { type: "gameover", won: false },
};

export async function show(which: BattlefieldInfo, lab: Lab) {
  const { stage, params } = lab;
  const began = performance.now();
  const field = await which.load(stage, lab.sound);
  stage.setMood(field.mood);
  stage.scene.add(field.group);
  stage.add(field);
  const cam = params.get("cam") ?? "table", pose = (p: number[], t: number[], fov = 36) => ({ position: new Vector3(...p), target: new Vector3(...t), fov });
  const poses: Record<string, typeof TABLE_POSE> = {
    table: TABLE_POSE, menu: pose([0, 3.2, 15], [0, 1.6, -6]),
    corner: pose([4.5, 5.5, 3], [10, -0.2, -4]), left: pose([-4.2, 4.6, 5], [-10, -0.4, -1.4]), right: pose([4.2, 4.6, 5], [10, -0.4, -1.4]),
    back: pose([0, 4.6, 1], [0, 0, -7.5]), centre: pose([0, 6, 5], [0, 0, 0]), rim: pose([13, 3, 11], [7, 0, 4]),
  };
  if (cam.startsWith("prop:")) {
    field.group.updateMatrixWorld(true);
    const p = field.props[Number(cam.slice(5))].object.getWorldPosition(new Vector3());
    stage.rig.move({ position: p.clone().add(new Vector3(-Math.sign(p.x) * 1.6, 3.4, 4.2)), target: p, fov: 34 }, 0);
  } else stage.rig.move(poses[cam] ?? TABLE_POSE, 0);
  if (params.has("still0")) stage.rig.drift = 0;
  const jobs = (name: string) => (params.get(name) ?? "").split(",").filter(Boolean).map((s) => { const [id, when] = s.split("@"); return { id, when: Number(when ?? 0.4) }; });
  for (const j of jobs("poke")) lab.onStep((t) => {
    if (t < j.when) return;
    const p = field.props[Number(j.id)];
    if (p) p.poke(p.object.getWorldPosition(new Vector3()));
    j.when = Infinity;
  });
  for (const j of jobs("event")) lab.onStep((t) => {
    if (t < j.when) return;
    field.react(EVENTS[j.id]);
    j.when = Infinity;
  });
  if (params.has("cards")) {
    const tint = [0x8a4a3a, 0x3a5a8a, 0x6a5a8a, 0x4a7a5a, 0xa08a5a];
    for (const [z, n] of [[4.3, 6], [2, 5], [-1.7, 4], [-3.9, 5]]) for (let i = 0; i < n; i++) {
      const m = new Mesh(block(1, 0.04, 1, 0.02), new MeshStandardMaterial({ color: tint[(i + n) % 5], roughness: 0.5 }));
      m.position.set((i - (n - 1) / 2) * 1.35, 0.08, z);
      m.castShadow = true;
      stage.scene.add(m);
    }
  }
  if (params.has("props")) {
    // Which props can be hit from this camera, and where.
    const ray = new Raycaster();
    stage.camera.updateMatrixWorld();
    field.group.updateMatrixWorld(true);
    console.warn(field.props.map((p, i) => {
      const w = p.object.getWorldPosition(new Vector3()), s = w.clone().project(stage.camera);
      ray.setFromCamera(new Vector2(s.x, s.y), stage.camera);
      const first = ray.intersectObjects(field.props.map((q) => q.object))[0]?.object;
      return `${i} ${p.label} (${s.x.toFixed(2)}, ${s.y.toFixed(2)}) ${first === p.object ? "ok" : "covered"}`;
    }).join("\n"));
  }
  console.warn(`${which.id} loaded in ${Math.round(performance.now() - began)} ms`);
  if (params.has("leak")) {
    // Loads and disposes a few times; the counts must not grow.
    for (let i = 0; i < 3; i++) {
      const f = await which.load(stage, lab.sound);
      stage.scene.add(f.group);
      f.update(1 / 60, 0);
      stage.draw();
      f.dispose();
      console.warn("after dispose", JSON.stringify(stage.renderer.info.memory));
    }
  }
  const draw = stage.draw.bind(stage);
  stage.draw = () => { draw(); if (params.has("info")) console.warn(JSON.stringify(stage.renderer.info.render), JSON.stringify(stage.renderer.info.memory)); };
}
export const run = (lab: Lab) => show(info, lab);
