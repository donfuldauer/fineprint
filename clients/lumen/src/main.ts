// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import "./style.css";
import { App } from "./game/app";
import { button, el } from "./ui/dom";
import { progressBar } from "./ui/progress";

const loading = document.querySelector<HTMLElement>("#loading")!;
const text = loading.querySelector<HTMLElement>("p")!;
const { bar, count, paint } = progressBar("Opening your cards");
const opening = el("div", "lx opening", bar, count);
opening.hidden = true;
loading.append(opening);
let offer: HTMLButtonElement | null = null;

function fail(title: string, detail: string) {
  loading.classList.add("failed");
  loading.setAttribute("role", "alert");
  opening.hidden = true;
  loading.querySelector("h1")!.textContent = title;
  text.textContent = detail;
}
try {
  const app = new App(document.querySelector<HTMLCanvasElement>("#stage")!, document.querySelector<HTMLElement>("#ui")!);
  if (import.meta.env.DEV) Object.assign(window, { lumen: app });
  await app.boot((step, progress, skip) => {
    // Only a new step is announced.
    if (text.textContent !== step) text.textContent = step;
    opening.hidden = !progress;
    if (progress) paint(progress);
    if (skip && !offer) opening.append(offer = button("lx-button", skip, "Start with the showcase set"));
  });
  loading.classList.add("done");
  loading.addEventListener("transitionend", () => loading.remove(), { once: true });
  setTimeout(() => loading.remove(), 1500);
} catch (error) {
  console.error(error);
  if (!document.createElement("canvas").getContext("webgl2"))
    fail("Lumen needs WebGL 2", "Turn on hardware acceleration or use another browser. The plain web client works without it.");
  else fail("Lumen could not start", error instanceof Error ? error.message : String(error));
}
if ("serviceWorker" in navigator && import.meta.env.PROD && location.protocol === "https:")
  void navigator.serviceWorker.register("./sw.js").catch(() => {});
