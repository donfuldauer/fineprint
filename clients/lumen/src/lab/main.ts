// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Development only. Opens one module on a real stage with a manual clock, so a picture of
// a given moment is repeatable even on a slow software renderer.
//   /lab.html?m=battlefields&id=ziggurat&q=high          live
//   node tools/shot.mjs "m=battlefields&id=ziggurat" out.png --at 0.5,1.2
import { Color, Vector3 } from "three";
import type { Mood, QualityTier, SfxName, Sound } from "../contracts";
import { Stage } from "../stage/stage";

export interface Lab {
  stage: Stage;
  params: URLSearchParams;
  ui: HTMLElement;
  /** Silent stand-in. Calls are recorded in `heard`. */
  sound: Sound & { heard: SfxName[] };
  /** Called with the lab clock before each fixed step. Use it to trigger moments. */
  onStep(fn: (t: number) => void): void;
}
type Entry = { run(lab: Lab): void | Promise<void> };

const neutral: Mood = {
  background: new Color(0x11151c),
  fog: { color: new Color(0x11151c), near: 40, far: 120 },
  key: { color: new Color(0xfff1dc), intensity: 3.2, position: new Vector3(-7, 15, 6) },
  fill: { sky: new Color(0x9fb6d8), ground: new Color(0x2a2320), intensity: 1.1 },
  rim: { color: new Color(0x8fb4ff), intensity: 1.2, position: new Vector3(8, 6, -12) },
  exposure: 1,
  bloom: { strength: 0.45, radius: 0.6, threshold: 1 },
  grade: { lift: new Color(0, 0, 0), gain: new Color(1, 1, 1), saturation: 1.05, vignette: 0.3 },
  accent: ["#e8c98a", "#7fb0ff"],
};

const modules = import.meta.glob<Entry>("./*.lab.ts");
const params = new URLSearchParams(location.search);
const canvas = document.querySelector("canvas")!;
const stage = new Stage(canvas, (params.get("q") as QualityTier | null) ?? "high");
stage.setMood(neutral);
stage.reducedMotion = params.has("still");
const size = () => stage.resize(innerWidth, innerHeight);
addEventListener("resize", size);
size();

const steps: ((t: number) => void)[] = [];
const heard: SfxName[] = [];
const sound: Lab["sound"] = {
  heard, unlock: async () => {}, scene() {}, intensity() {}, volumes() {}, pause() {},
  sfx(name) { heard.push(name); },
};
const STEP = 1 / 60;
function advance(seconds: number) {
  const n = Math.round(seconds / STEP);
  for (let i = 0; i < n; i++) {
    for (const fn of steps) fn(stage.time);
    stage.advance(STEP);
  }
}
declare global {
  interface Window {
    lab: { ready: boolean; error?: string; seek(t: number): Promise<void>; stage: Stage; heard: SfxName[] };
  }
}
window.lab = {
  ready: false, stage, heard,
  async seek(t) {
    // Promise-driven sequences need a turn of the event loop between steps.
    while (stage.time + 1e-6 < t) {
      advance(STEP);
      await Promise.resolve();
    }
    await new Promise((r) => setTimeout(r));
    stage.draw();
  },
};
try {
  const load = modules["./" + params.get("m") + ".lab.ts"];
  if (!load) throw new Error("Unknown lab module. Have " + Object.keys(modules).join(", "));
  await (await load()).run({ stage, params, ui: document.querySelector("#ui")!, sound, onStep: (f) => steps.push(f) });
  window.lab.ready = true;
  if (!params.has("manual")) {
    let last = performance.now();
    const loop = (now: number) => {
      advance(Math.min(0.1, (now - last) / 1000));
      last = now;
      stage.draw();
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
  }
} catch (err) {
  console.error(err);
  window.lab.error = String(err instanceof Error ? err.stack : err);
}
