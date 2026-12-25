// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//   m=companions&id=ember|tock|pip|umbra|all   who
//   &view=close|table|menu|back|side|top       camera
//   &emote=hello|cheer|...                     plays at 0.5 s (&every=3 repeats)
//   &poke=4                                    pokes in a row from 0.5 s
//   &event=impact|sweep|win|...                a stage event at 0.5 s
//   &look=x,y,z                                gaze target, &fidget=n forces an idle act
//   &sheet=all&span=0.9                       eight copies, one per emote, at that moment (pokes: sheet=pokes)
//   &sheet=cheer&n=8&span=2.4                  not a camera: eight copies, each further in time
// Live, the page has buttons for everything.
import { CircleGeometry, Mesh, MeshStandardMaterial, Vector3 } from "three";
import type { Companion, Emote, StageEvent } from "../contracts";
import { COMPANIONS } from "../companions";
import type { Lab } from "./main";

const EMOTES: Emote[] = ["hello", "cheer", "gasp", "taunt", "sad", "think", "win", "lose"];
const AT = new Vector3(-3, 0, 2);
const EVENTS: Record<string, StageEvent> = {
  turn: { type: "turn", mine: true, turn: 1 }, cast: { type: "cast", colors: ["R"], mine: true }, enter: { type: "enter", colors: ["G"], mine: true, at: AT },
  signature: { type: "enter", colors: ["G"], mine: true, at: AT, signature: "titan" }, attack: { type: "attack", count: 2, mine: true }, defend: { type: "attack", count: 2, mine: false },
  impact: { type: "impact", power: 4, at: AT, mine: false }, death: { type: "death", colors: ["B"], mine: true, at: AT }, hurt: { type: "life", delta: -3, mine: true, at: AT },
  heal: { type: "life", delta: 3, mine: true, at: AT }, sweep: { type: "sweep", at: AT }, win: { type: "gameover", won: true }, lose: { type: "gameover", won: false },
};

export async function run({ stage, params, ui, sound, onStep }: Lab) {
  const floor = new Mesh(new CircleGeometry(30, 64), new MeshStandardMaterial({ color: 0x3a4152, roughness: 0.85 }));
  floor.rotation.x = -Math.PI / 2;
  floor.receiveShadow = true;
  stage.scene.add(floor);
  if (params.has("dark")) stage.fill.intensity = 0.35;

  const id = params.get("id") ?? "all", sheet = params.get("sheet");
  const list = COMPANIONS.filter((c) => id === "all" || c.id === id);
  const cast: Companion[] = [];
  const step = sheet ? Number(params.get("span") ?? 2.4) / Number(params.get("n") ?? 8) : 0;
  const copies = sheet ? Number(params.get("n") ?? 8) : 1;
  const started = performance.now();
  for (let i = 0; i < copies; i++) for (const c of list) cast.push(stage.add(await c.load(stage, sound)));
  const took = performance.now() - started;
  const wide = sheet ? 1.75 : 2.1;
  const row = sheet ? Math.ceil(copies / 2) : cast.length;
  cast.forEach((c, i) => {
    c.group.position.set(((i % row) - (row - 1) / 2) * wide, 0, sheet ? (i < row ? -1.6 : 1.6) : 0);
    stage.scene.add(c.group);
  });

  const view = params.get("view") ?? (sheet ? "sheet" : "close");
  const d = cast.length > 1 && !sheet ? 9.5 : 5;
  const poses: Record<string, [Vector3, Vector3, number]> = {
    close: [new Vector3(0, 1.75, d), new Vector3(0, 0.82, 0), 26], face: [new Vector3(0.3, 1.3, 3), new Vector3(0, 0.95, 0), 24],
    side: [new Vector3(d, 1.6, 0.4), new Vector3(0, 0.82, 0), 26], back: [new Vector3(-1.5, 1.9, -d), new Vector3(0, 0.82, 0), 26],
    quarter: [new Vector3(d * 0.62, 2.1, d * 0.75), new Vector3(0, 0.82, 0), 26], table: [new Vector3(0, 14.2, 10.6), new Vector3(0, 0, 0.9), 36],
    menu: [new Vector3(0, 3.2, 15), new Vector3(0, 1.6, -6), 36], top: [new Vector3(0, 4.4, 3.3), new Vector3(0, 0.7, 0), 26],
    sheet: [new Vector3(0, 6, 9.5), new Vector3(0, 0.55, 0.1), 28],
  };
  const [position, target, fov] = poses[view] ?? poses.close;
  if (view === "table") cast.forEach((c, i) => {
    c.group.position.set(i % 2 ? 8.9 : -8.9, 0, i < 2 ? 3.4 : -4.6);
    c.group.rotation.y = i % 2 ? -0.5 : 0.5;
  });
  stage.rig.move({ position, target, fov }, 0);
  stage.rig.drift = 0;
  const look = params.get("look")?.split(",").map(Number);
  if (look) for (const c of cast) c.lookAt(new Vector3(look[0], look[1], look[2]));

  const emote = params.get("emote") as Emote | null, event = params.get("event"), pokes = Number(params.get("poke") ?? 0);
  const fidget = params.get("fidget"), every = Number(params.get("every") ?? 1e9);
  let next = 0.5, poked = 0;
  if (sheet) {
    // Copies are started one after the other: a filmstrip in one picture.
    const go = (c: Companion) => {
      if (sheet.startsWith("poke")) {
        const n = Number(sheet.slice(4) || 1);
        for (let k = 0; k < n; k++) c.poke();
      } else if (EVENTS[sheet] && !EMOTES.includes(sheet as Emote)) c.react(EVENTS[sheet]);
      else if (sheet.startsWith("fidget")) force(c, Number(sheet.slice(6)));
      else c.emote(sheet as Emote);
    };
    const all = sheet === "all" || sheet === "pokes", span = Number(params.get("span") ?? 0.9);
    cast.forEach((c, i) => {
      for (let t = 0; t < (all ? span : (i + 0.6) * step); t += 1 / 60) {
        if (!t && sheet === "all") c.emote(EMOTES[i % 8]);
        else if (!t && sheet === "pokes") for (let k = 0; k <= i % 4; k++) c.poke();
        else if (!t) go(c);
        c.update(1 / 60, t);
      }
    });
  }
  onStep((t) => {
    if (t >= next) {
      next += every;
      for (const c of cast) {
        if (emote) c.emote(emote);
        if (event) c.react(EVENTS[event]);
        if (fidget !== null) force(c, Number(fidget));
      }
    }
    if (poked < pokes && t >= 0.5 + poked * 0.3) {
      poked++;
      for (const c of cast) c.poke();
    }
  });

  if (!params.has("manual")) buttons(ui, cast);
  // &recycle: load and dispose twice first, then report what is left on the GPU.
  if (params.has("recycle")) {
    stage.draw();
    const { memory } = stage.renderer.info, before = `${memory.geometries} geometries, ${memory.textures} textures`;
    for (let i = 0; i < 2; i++) for (const c of COMPANIONS) {
      const extra = stage.add(await c.load(stage, sound));
      stage.scene.add(extra.group);
      extra.update(1 / 60, 0);
      stage.draw();
      extra.dispose();
    }
    console.warn(`companions: before ${before}, after ${memory.geometries} geometries, ${memory.textures} textures`);
  }
  let logged = false;
  onStep((t) => {
    if (logged || t < 0.05) return;
    logged = true;
    stage.draw();
    const { render } = stage.renderer.info;
    console.warn(`companions: ${cast.length} loaded in ${took.toFixed(0)} ms, scene with floor and post: ${render.calls} calls, ${render.triangles} triangles`);
    cast.slice(0, list.length).forEach((c) => {
      let calls = 0, tris = 0;
      c.group.traverse((o) => {
        const g = (o as Mesh).geometry;
        if (!g) return;
        calls++;
        if ((o as Mesh).isMesh) tris += (g.index?.count ?? 0) / 3;
      });
      console.warn(`  ${c.id}: ${calls} calls + 1 shadow, ${tris} triangles`);
    });
  });
}

function force(c: Companion, n: number) {
  const inner = c as unknown as { play(a: unknown, name: string): void; fidgets: unknown[] };
  inner.play(inner.fidgets[n % inner.fidgets.length], "fidget");
}

function buttons(ui: HTMLElement, cast: Companion[]) {
  const bar = document.createElement("div");
  bar.style.cssText = "position:fixed;left:12px;bottom:12px;display:flex;flex-wrap:wrap;gap:6px;max-width:70vw;pointer-events:auto";
  const add = (label: string, run: () => void) => {
    const b = document.createElement("button");
    b.textContent = label;
    b.style.cssText = "font:12px sans-serif;padding:6px 10px;border:1px solid #c9a35a88;border-radius:8px;background:#141821cc;color:#f3e6cc;cursor:pointer";
    b.onclick = run;
    bar.append(b);
  };
  for (const e of EMOTES) add(e, () => cast.forEach((c) => c.emote(e)));
  add("poke", () => cast.forEach((c) => c.poke()));
  for (const e in EVENTS) add("event " + e, () => cast.forEach((c) => c.react(EVENTS[e])));
  ui.append(bar);
}
