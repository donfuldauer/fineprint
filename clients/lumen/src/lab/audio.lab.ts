// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { createSound } from "../audio";
import { RECIPES } from "../audio/sfx";
import type { MusicId, SfxName, Volumes } from "../contracts";
import type { Lab } from "./main";

/** Soundboard: every scene, every effect, the mix and the intensity of a match. */
export function run({ ui, params }: Lab) {
  const sound = createSound();
  const el = <K extends keyof HTMLElementTagNameMap>(tag: K, text = "", parent?: HTMLElement) => {
    const n = document.createElement(tag);
    n.textContent = text;
    parent?.append(n);
    return n;
  };
  const css = el("style", `
    .board{position:absolute;inset:0;overflow:auto;padding:22px 28px;box-sizing:border-box;color:#e9e2d0;font:13px/1.4 "Manrope Variable",system-ui,sans-serif;background:radial-gradient(120% 90% at 50% 0,#1d2432,#0b0e14)}
    .board h1{font:500 22px/1 "Cinzel Variable",Georgia,serif;letter-spacing:.08em;color:#e8c98a;margin:0 0 14px}
    .board h2{font-size:11px;letter-spacing:.16em;text-transform:uppercase;color:#8d97a8;margin:16px 0 6px;font-weight:600}
    .board .row{display:flex;flex-wrap:wrap;gap:6px}
    .board button{appearance:none;border:1px solid #e8c98a40;border-radius:7px;padding:6px 11px;background:#ffffff0a;color:inherit;font:inherit;cursor:pointer;transition:background .15s,border-color .15s}
    .board button:hover{background:#e8c98a26;border-color:#e8c98a}
    .board button[aria-pressed=true]{background:#e8c98a;color:#14181f}
    .board label{display:inline-flex;align-items:center;gap:8px;margin-right:22px;color:#b9c0cc}
    .board input{accent-color:#e8c98a;width:150px}`);
  const board = el("div");
  board.className = "board";
  ui.append(css, board);
  el("h1", "Lumen soundboard", board);

  const row = (title: string) => {
    el("h2", title, board);
    const r = el("div", "", board);
    r.className = "row";
    return r;
  };
  const scenes = row("Scene");
  const buttons = new Map<MusicId | null, HTMLButtonElement>();
  const enter = (id: MusicId | null) => {
    void sound.unlock();
    sound.scene(id);
    buttons.forEach((b, k) => b.setAttribute("aria-pressed", String(k === id)));
  };
  for (const id of ["menu", "ziggurat", "vesper", "neon", "meridian", null] as const) {
    const b = el("button", id ?? "silence", scenes);
    b.onclick = () => enter(id);
    buttons.set(id, b);
  }
  const pause = el("button", "pause", scenes);
  pause.setAttribute("aria-pressed", "false");
  pause.onclick = () => {
    const on = pause.getAttribute("aria-pressed") !== "true";
    pause.setAttribute("aria-pressed", String(on));
    sound.pause(on);
  };
  const mix = row("Mix");
  const slider = (name: string, value: number, change: (v: number) => void) => {
    const l = el("label", name, mix), i = el("input", "", l);
    Object.assign(i, { type: "range", min: "0", max: "1", step: "0.01" });
    i.value = String(value);
    i.oninput = () => change(Number(i.value));
    return Number(i.value);
  };
  slider("intensity", 0.2, (v) => sound.intensity(v));
  const v: Volumes = { master: 0.9, music: 0.8, effects: 0.9, ambience: 0.7 };
  for (const k of ["master", "music", "effects", "ambience"] as const) slider(k, v[k], (x) => { v[k] = x; sound.volumes(v); });
  const place = { pan: 0, pitch: 1 };
  slider("pan", 0.5, (x) => { place.pan = x * 2 - 1; });
  slider("pitch", 0.5, (x) => { place.pitch = 2 ** (x * 2 - 1); });

  const groups = new Map<string, SfxName[]>();
  for (const name of Object.keys(RECIPES) as SfxName[]) {
    const [family, rest] = name.split(".");
    const key = rest && family !== "draw" ? family : "moments";
    groups.set(key, [...(groups.get(key) ?? []), name]);
  }
  for (const [title, names] of groups) {
    const r = row(title);
    for (const name of names) {
      const b = el("button", name.includes(".") && title !== "moments" ? name.split(".")[1] : name, r);
      b.onclick = () => { void sound.unlock().then(() => sound.sfx(name, place)); };
    }
  }
  const combos = row("Combinations");
  const combo = (name: string, list: [SfxName, number, number?][]) => {
    el("button", name, combos).onclick = () => { void sound.unlock().then(() => list.forEach(([n, delay, pan]) => sound.sfx(n, { delay, pan }))); };
  };
  combo("signature arrival", [["cast.W", 0], ["signature.rise", 0.5], ["signature.hit", 2.45]]);
  combo("combat of five", [["attack.declare", 0], ...[0, 1, 2, 3, 4].flatMap((i): [SfxName, number, number][] => [["attack.whoosh", 0.7 + i * 0.22, i / 2 - 1], [i % 2 ? "hit.heavy" : "hit.light", 0.95 + i * 0.22, i / 2 - 1]]), ["life.loss", 2.1]]);
  combo("board wipe", [["cast.B", 0], ["sweep", 0.7], ...[0, 1, 2, 3, 4, 5].map((i): [SfxName, number, number] => ["death", 1.6 + i * 0.09, i / 2.5 - 1])]);
  combo("opening hand", [["card.shuffle", 0], ...[0, 1, 2, 3, 4, 5, 6].map((i): [SfxName, number, number] => ["card.draw", 1.8 + i * 0.12, i / 6 - 0.5])]);

  if (params.get("id")) enter(params.get("id") as MusicId);
  (window as unknown as { sound: typeof sound }).sound = sound;
}
