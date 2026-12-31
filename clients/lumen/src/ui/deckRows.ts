// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Slim rows for the cards of a deck, the large card beside the pointer, and dragging. The deck builder and
// the pause between two games share them.
import type { CardFace } from "../contracts";
import { frontName } from "./catalog";
import type { UiDeps } from "./contract";
import { attrs, button, el, hue, picture, rich, type Child } from "./dom";

export interface RowOptions {
  id: string;
  /** Missing when the collection doesn't hold the card. */
  face?: CardFace;
  count: number;
  /** What a click does, in words and in fact. */
  label: string;
  click(): void;
  inspect(): void;
  /** Between the name and the cost. */
  marks?: Child[];
  /** Appear when the pointer or the focus is on the row. */
  tools?: HTMLElement[];
}

export function deckRow(deps: UiDeps, { id, face, count, label, click, inspect, marks = [], tools = [] }: RowOptions): HTMLElement {
  const name = face ? frontName(face.name) : id;
  const main = attrs(button("db-label", click, el("b", "count", String(count)), el("span", "name", name), ...marks,
    face?.cost && el("span", "cost", rich(face.cost.split(" // ")[0], deps.manaGlyph, 15))), { "aria-label": label });
  const row = attrs(el("div", "db-row", main, tools.length > 0 && el("span", "tools", ...tools)), { role: "listitem" });
  row.dataset.id = id;
  row.style.setProperty("--hue", hue(face?.colors.length ? face.colors : face?.landColors?.filter((c) => c !== "C") ?? []));
  row.addEventListener("contextmenu", (e) => { e.preventDefault(); if (face) inspect(); });
  return row;
}

/** Shows the card of a row beside the row while the pointer rests on it. */
export function peek(sheet: HTMLElement, deps: UiDeps, root: HTMLElement, face: (id: string) => CardFace | undefined) {
  let box: HTMLElement | null = null, over = "", wait: ReturnType<typeof setTimeout> | undefined;
  const hide = () => { clearTimeout(wait); box?.remove(); box = null; over = ""; };
  root.addEventListener("pointerover", (e) => {
    if (e.pointerType === "touch") return;
    const row = (e.target as Element).closest<HTMLElement>(".db-row, [data-peek]"), id = row?.dataset.id ?? "";
    if (id === over) return;
    const quick = !!box;
    hide();
    const card = row && face(id);
    if (!card) return;
    over = id;
    wait = setTimeout(() => {
      if (!row.isConnected) return hide();
      const at = row.getBoundingClientRect(), rem = parseFloat(getComputedStyle(document.documentElement).fontSize);
      const width = Math.min(19 * rem, innerWidth * 0.4, (innerHeight - 24) / 1.4), left = at.left - width - 14;
      box = attrs(el("div", "db-peek", picture(deps.portrait, card, width)), { "aria-hidden": "true" });
      box.style.width = width + "px";
      box.style.left = (left > 8 ? left : Math.min(at.right + 14, innerWidth - width - 8)) + "px";
      box.style.top = Math.max(12, Math.min(at.top + at.height / 2 - width * 0.7, innerHeight - width * 1.4 - 12)) + "px";
      sheet.append(box);
    }, quick ? 0 : 140);
  });
  root.addEventListener("pointerleave", hide);
  root.addEventListener("scroll", hide, true);
  sheet.addEventListener("pointerdown", hide, true);
  sheet.addEventListener("close", hide);
  return hide;
}

/**
 * Dragging with the mouse or a pen. A finger scrolls instead, and every move also has a button.
 * Things to drag have `data-id`, and `data-from` on them or around them. Places have `data-drop`.
 */
export function dragging(sheet: HTMLElement, name: (id: string) => string, drop: (id: string, from: string, to: string | null) => void) {
  sheet.addEventListener("pointerdown", (down) => {
    const thing = (down.target as Element).closest<HTMLElement>("[data-id]"), from = thing?.closest<HTMLElement>("[data-from]")?.dataset.from;
    if (down.button || down.pointerType === "touch" || !thing || !from) return;
    const id = thing.dataset.id!;
    let ghost: HTMLElement | null = null, place: HTMLElement | null = null;
    const stop = new AbortController(), on = { signal: stop.signal };
    const end = () => {
      stop.abort();
      ghost?.remove();
      place?.classList.remove("over");
      delete sheet.dataset.dragging;
    };
    window.addEventListener("pointermove", (e) => {
      if (!ghost) {
        if (Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) < 7) return;
        ghost = attrs(el("div", "db-ghost", name(id)), { "aria-hidden": "true" });
        sheet.append(ghost);
        sheet.dataset.dragging = from;
      }
      ghost.style.translate = e.clientX + 12 + "px " + (e.clientY + 8) + "px";
      const next = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>("[data-drop]") ?? null;
      if (next === place) return;
      place?.classList.remove("over");
      place = next;
      if (place?.dataset.drop !== from) place?.classList.add("over");
    }, on);
    window.addEventListener("pointerup", () => {
      const moved = !!ghost, to = place?.dataset.drop ?? null;
      end();
      if (!moved) return;
      // The click that follows belongs to the drag.
      const swallow = (e: Event) => { e.stopPropagation(); e.preventDefault(); };
      window.addEventListener("click", swallow, { capture: true, once: true });
      setTimeout(() => window.removeEventListener("click", swallow, { capture: true }));
      if (to !== from) drop(id, from, to);
    }, on);
    window.addEventListener("pointercancel", end, on);
  });
  // A picture or text must not start the browser's own dragging.
  sheet.addEventListener("dragstart", (e) => e.preventDefault());
}
