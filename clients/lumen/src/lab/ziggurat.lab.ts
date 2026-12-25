// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { BoxGeometry, Color, InstancedMesh, Matrix4, MeshStandardMaterial, Vector3 } from "three";
import { info } from "../battlefields/ziggurat";
import type { BattlefieldInfo, StageEvent } from "../contracts";
import type { Lab } from "./main";

/** Moments that `react=name@time,…` can fire. */
export const EVENTS: Record<string, StageEvent> = {
  mine: { type: "turn", mine: true, turn: 3 }, theirs: { type: "turn", mine: false, turn: 4 },
  castR: { type: "cast", colors: ["R"], mine: true }, castU: { type: "cast", colors: ["U"], mine: false },
  enter: { type: "enter", colors: ["G"], mine: true, at: new Vector3(1.5, 0, 2) },
  signature: { type: "enter", colors: ["W"], mine: true, at: new Vector3(0, 0, 2), signature: "titan" },
  attack: { type: "attack", count: 3, mine: true }, impact: { type: "impact", power: 6, at: new Vector3(0, 0, -5), mine: true },
  death: { type: "death", colors: ["G"], mine: true, at: new Vector3(-2, 0, 2) },
  hurt: { type: "life", delta: -4, mine: true, at: new Vector3(0, 0, 6) }, heal: { type: "life", delta: 4, mine: true, at: new Vector3(0, 0, 6) },
  sweep: { type: "sweep", at: new Vector3(0, 0, 0) }, win: { type: "gameover", won: true }, lose: { type: "gameover", won: false },
};

/**
 * cam=table|menu|x,y,z,tx,ty,tz[,fov]   poke=0@1,3@1.5 (prop index @ seconds)   react=signature@1
 * bye=4 disposes the world at that time and prints what is left on the GPU.
 * cards=1 lays plain cards on the rows. Clicking a prop pokes it live.
 */
export async function runWorld(info: BattlefieldInfo, lab: Lab) {
  const { stage, params, sound, onStep } = lab, started = performance.now();
  const field = stage.add(await info.load(stage, sound));
  stage.scene.add(field.group);
  stage.setMood(field.mood);
  const cam = params.get("cam") ?? "table";
  if (cam === "menu") stage.rig.move({ position: new Vector3(0, 3.2, 15), target: new Vector3(0, 1.6, -6), fov: 36 }, 0);
  else if (cam !== "table") {
    const v = cam.split(",").map(Number);
    stage.rig.move({ position: new Vector3(v[0], v[1], v[2]), target: new Vector3(v[3], v[4], v[5]), fov: v[6] ?? 36 }, 0);
  }
  if (params.has("cards")) {
    const spots: number[][] = [];
    for (const [z, n] of [[4.3, 5], [2, 4], [-1.7, 4], [-3.9, 5]]) for (let i = 0; i < n; i++) spots.push([(i - (n - 1) / 2) * 1.35, z]);
    const cards = new InstancedMesh(new BoxGeometry(1, 0.03, 1), new MeshStandardMaterial({ roughness: 0.55 }), spots.length);
    spots.forEach(([x, z], i) => { cards.setMatrixAt(i, new Matrix4().makeTranslation(x, 0.09, z)); cards.setColorAt(i, new Color().setHSL((i * 0.618) % 1, 0.45, 0.4)); });
    cards.castShadow = cards.receiveShadow = true;
    stage.scene.add(cards);
  }
  const plan: { t: number; fn: () => void }[] = [];
  const list = (key: string) => (params.get(key) ?? "").split(",").filter(Boolean).map((s) => s.split("@"));
  for (const [i, t] of list("poke")) plan.push({ t: Number(t ?? 0.5), fn: () => { const p = field.props[Number(i)]; p.object.updateWorldMatrix(true, false); p.poke(new Vector3().setFromMatrixPosition(p.object.matrixWorld)); } });
  for (const [name, t] of list("react")) plan.push({ t: Number(t ?? 0.5), fn: () => field.react(EVENTS[name]) });
  if (params.has("bye")) plan.push({ t: Number(params.get("bye")), fn: () => {
    stage.remove(field);
    field.dispose();
    const { geometries, textures } = stage.renderer.info.memory;
    console.warn(`after dispose: ${geometries} geometries, ${textures} textures`);
  } });
  onStep((t) => { for (let i = plan.length - 1; i >= 0; i--) if (plan[i].t <= t) plan.splice(i, 1)[0].fn(); });
  const { Raycaster, Vector2 } = await import("three"), ray = new Raycaster(), at = new Vector2();
  stage.canvas.addEventListener("pointerdown", (e) => {
    at.set((e.clientX / innerWidth) * 2 - 1, 1 - (e.clientY / innerHeight) * 2);
    ray.setFromCamera(at, stage.camera);
    const hit = ray.intersectObjects(field.props.map((p) => p.object))[0];
    if (hit) field.props.find((p) => p.object === hit.object)?.poke(hit.point);
  });
  const advance = stage.draw.bind(stage);
  stage.draw = () => {
    advance();
    const { calls, triangles } = stage.renderer.info.render;
    console.warn(`${info.id}: ${calls} calls, ${triangles} triangles, load ${Math.round(performance.now() - started)} ms, props ${field.props.map((p, i) => i + ":" + p.label).join(" ")}`);
    if (params.has("parts")) field.group.traverse((o) => {
      const m = o as InstancedMesh, g = m.geometry;
      if (g) console.warn(`${((g.index?.count ?? g.attributes.position.count) / 3) * (m.count ?? 1)} tris${m.castShadow ? " +shadow" : ""} ${o.type}`);
    });
    if (!params.has("log")) stage.draw = advance;
  };
}
export const run = (lab: Lab) => runWorld(info, lab);
