// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// How far the import of a card database is, in words and as a bar.
import type { LoadStep } from "../host/protocol";
import type { ImportProgress } from "./contract";
import { attrs, el } from "./dom";

const BEFORE = "Reading the files", AFTER = "Checking your decks";
const WORDS: Record<Exclude<LoadStep["step"], "DONE">, string> = {
  VERIFY: "Checking the file", READ: "Reading the cards", CHECK: "Checking the cards", TRY: "Trying out the cards", FINISH: "Adding the cards",
};
const wordsOf = (steps: LoadStep["steps"]) =>
  [BEFORE, ...steps.filter((s): s is keyof typeof WORDS => Object.hasOwn(WORDS, s)).map((s) => WORDS[s]), AFTER];

/** What the finished cards wait for. */
export const HELD: Record<NonNullable<ImportProgress["held"]>, string> = {
  match: "The new cards are ready. They will be used when you leave the match.",
  builder: "The new cards are ready. They will be used when you leave the deck builder.",
};
/** Before the engine has said anything. */
export const READING: ImportProgress = { steps: wordsOf(["VERIFY", "READ", "CHECK", "TRY", "FINISH"]), current: 0, done: 0, total: 0, unit: "bytes" };
/** Where the engine stands, among the client's own steps. */
export function engineProgress({ step, steps, done, total }: LoadStep): ImportProgress {
  const words = wordsOf(steps);
  if (step === "DONE") return { steps: words, current: words.length - 1, done: 0, total: 0, unit: "formats" };
  return { steps: words, current: Math.max(0, words.indexOf(WORDS[step])), done, total, unit: step === "VERIFY" ? "bytes" : "cards" };
}

export const count = (n: number, what: string) => n.toLocaleString("en-US") + " " + what + (n === 1 ? "" : "s");
/** What an import says about the cards that the engine has set aside. */
export const asideText = (n: number) =>
  `${count(n, "card")} ${n === 1 ? "needs" : "need"} a card update for this version of Lumen. All other cards work as before.`;

/** "12,345 of 36,668 cards". Empty while the end is unknown. */
export function countText({ done, total, unit }: ImportProgress): string {
  if (!total) return "";
  const say = (n: number) => unit === "bytes" ? (n / 1048576).toFixed(1) : n.toLocaleString("en-US");
  return say(done) + " of " + say(total) + " " + (unit === "bytes" ? "MB" : unit);
}

/** A bar and the count under it. The numbers are no live region. */
export function progressBar(label: string) {
  const bar = attrs(el("div", "lx-bar", el("i")), { role: "progressbar", "aria-label": label, "aria-valuemin": 0 });
  const count = el("small", "lx-count");
  return {
    bar, count,
    paint(p: ImportProgress) {
      const text = countText(p), done = Math.min(p.done, p.total);
      attrs(bar, { "aria-valuemax": p.total || 100, "aria-valuenow": p.total ? done : null, "aria-valuetext": text || null });
      bar.classList.toggle("unknown", !p.total);
      bar.style.setProperty("--at", String(p.total ? done / p.total : 0));
      count.textContent = text;
    },
  };
}
