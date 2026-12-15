// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { clearCardPreview } from "./card";
import { button, el } from "./ui";

const dragType = "application/x-fineprint-block";

/** REQ-API-002. The rail owns every assignment. Picking a tile only narrows
 * the offered pairs, and assigning a pair always uses its existing control. */
export function connectDraft(mat: HTMLElement, form: HTMLFormElement, signal: AbortSignal) {
  const status = form.querySelector<HTMLElement>(".block-status")!;
  const tiles = new Map(Array.from(
    mat.querySelectorAll<HTMLButtonElement>(".battlefield .card[data-object]"),
    tile => [tile.dataset.object!, tile] as const,
  ));
  const pairs = new Map<string, Map<string, HTMLButtonElement>>();
  const blockers = new Set<string>();
  function add(id: string, partner: string, control: HTMLButtonElement) {
    if (!pairs.has(id)) pairs.set(id, new Map());
    pairs.get(id)!.set(partner, control);
  }
  for (const control of form.querySelectorAll<HTMLButtonElement>('button[data-direct="block"]')) {
    const { object, attacker } = control.dataset;
    if (!object || !attacker) continue;
    blockers.add(object);
    add(object, attacker, control);
    add(attacker, object, control);
  }
  mat.dataset.blockDraft = "true";
  // Keep this strip the same height throughout a drag. The confirmation
  // remains in the decision panel alongside the full pairing summary.
  const summary = el("span");
  const review = button("Review blocks ↓", () => {
    if (!live()) return;
    const confirm = form.querySelector<HTMLButtonElement>('button[type="submit"]');
    confirm?.scrollIntoView({ block: "center" });
    confirm?.focus({ preventScroll: true });
  });
  const strip = el("div", "block-jump", summary, review);
  mat.querySelector(".phase")?.after(strip);
  signal.addEventListener("abort", () => strip.remove());
  let pick: string | undefined;
  let dragging: string | undefined;
  let over: string | undefined;
  let touch: PointerEvent | undefined;
  let suppress = false;
  const live = () => !signal.aborted && mat.isConnected && form.isConnected;
  const allowed = (a: string, b: string) => pairs.get(a)?.get(b)?.disabled === false;
  const pressed = (control: HTMLButtonElement) => control.getAttribute("aria-pressed") === "true";
  function paint() {
    const current = dragging ?? pick;
    for (const [id, tile] of tiles) {
      if (!pairs.has(id)) continue;
      tile.classList.toggle("block-pick", current === id);
      tile.classList.toggle("block-compatible", !!current && allowed(current, id));
      tile.classList.toggle("block-over", over === id);
      tile.classList.toggle("dragging", dragging === id);
    }
    if (!current) {
      const n = form.querySelectorAll('button[data-direct="block"][aria-pressed="true"]').length;
      summary.textContent = n ? n + (n === 1 ? " block" : " blocks") + " drafted" :
        pairs.size ? "Tap a pair or drag to block" : "No blocks available";
      status.textContent = pairs.size ? "Choose a creature to see its matches." : "No blocks available.";
      return;
    }
    const tile = tiles.get(current)!;
    const label = tile.querySelector("b")?.textContent || "Creature";
    const stats = tile.querySelector(".stats")?.textContent;
    const matches = [...pairs.get(current)!.values()].filter(c => !c.disabled).length;
    summary.textContent = label + " #" + current.slice(4) +
      " · " + matches + (matches === 1 ? " match" : " matches");
    status.textContent = label + " #" + current.slice(4) + (stats ? " · " + stats : "") +
      " · " + matches + (matches === 1 ? " match" : " matches") +
      (dragging ? " · Drop on a highlight" : " · Tap again to cancel");
  }
  function reset() {
    pick = dragging = over = undefined;
    touch = undefined;
    paint();
  }
  function sync() {
    reset();
    for (const [id, options] of pairs) {
      const tile = tiles.get(id);
      if (!tile) continue;
      const selected = [...options].filter(([, control]) => pressed(control)).map(([key]) => key);
      if (blockers.has(id)) tile.dataset.draftBlocking = selected.join(" ");
      tile.classList.toggle("selected", !!selected.length);
      tile.setAttribute("aria-pressed", String(!!selected.length));
    }
    mat.dispatchEvent(new Event("blockchange"));
  }
  function assign(a: string, b: string) {
    const control = pairs.get(a)?.get(b);
    if (live() && control?.isConnected && !control.disabled &&
        tiles.get(a)?.isConnected && tiles.get(b)?.isConnected) control.click();
  }
  function start(id: string) {
    suppress = true;
    clearCardPreview();
    dragging = id;
    pick = undefined;
    paint();
  }
  function hover(id?: string) {
    const next = dragging && id && allowed(dragging, id) ? id : undefined;
    if (over === next) return;
    over = next;
    paint();
  }
  function finish(id?: string) {
    const from = dragging;
    reset();
    if (from && id) assign(from, id);
  }
  function hit(event: PointerEvent) {
    const node = document.elementFromPoint(event.clientX, event.clientY);
    const card = node?.closest<HTMLElement>(".card[data-object]");
    return card && mat.contains(card) ? card.dataset.object : undefined;
  }
  for (const [id, options] of pairs) {
    const tile = tiles.get(id);
    if (!tile || ![...options.values()].some(c => !c.disabled)) continue;
    const inspect = tile.onclick;
    tile.classList.add("block-candidate");
    tile.onclick = () => {
      if (!live() || dragging) return;
      clearCardPreview();
      if (pick && allowed(pick, id)) assign(pick, id);
      else {
        pick = pick === id ? undefined : id;
        paint();
      }
    };
    signal.addEventListener("abort", () => {
      tile.onclick = inspect;
      tile.draggable = false;
      tile.classList.remove("block-candidate", "block-compatible", "block-pick", "block-over",
        "dragging", "selected");
      tile.removeAttribute("aria-pressed");
      delete tile.dataset.draftBlocking;
    });
    if (!blockers.has(id)) {
      tile.addEventListener("dragover", event => {
        if (!dragging || touch || !event.dataTransfer?.types.includes(dragType)) return;
        hover(id);
        if (!over) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "move";
      }, { signal });
      tile.addEventListener("dragleave", () => hover(), { signal });
      tile.addEventListener("drop", event => {
        event.preventDefault();
        if (!touch && event.dataTransfer?.getData(dragType) === "pair") finish(id);
      }, { signal });
      continue;
    }
    tile.draggable = true;
    tile.addEventListener("dragstart", event => {
      if (!event.dataTransfer || touch || !live()) {
        event.preventDefault();
        return;
      }
      event.dataTransfer.clearData();
      event.dataTransfer.setData(dragType, "pair");
      event.dataTransfer.effectAllowed = "move";
      start(id);
    }, { signal });
    tile.addEventListener("dragend", reset, { signal });
    tile.addEventListener("pointerdown", event => {
      if (!event.isPrimary || event.pointerType !== "touch" ||
          (event.target instanceof Element && event.target.closest(".inspect-icon"))) return;
      touch = event;
      tile.setPointerCapture(event.pointerId);
    }, { signal });
    tile.addEventListener("pointermove", event => {
      if (touch?.pointerId !== event.pointerId) return;
      if (!dragging && Math.abs(event.clientY - touch.clientY) >= 12) start(id);
      if (dragging) hover(hit(event));
    }, { signal });
    tile.addEventListener("touchmove", event => {
      if (dragging && event.cancelable && event.touches.length === 1) event.preventDefault();
    }, { passive: false, signal });
    tile.addEventListener("pointerup", event => {
      if (touch?.pointerId !== event.pointerId) return;
      touch = undefined;
      if (dragging) finish(hit(event));
    }, { signal });
    function cancel(event: PointerEvent) {
      if (touch?.pointerId === event.pointerId) reset();
    }
    tile.addEventListener("pointercancel", cancel, { signal });
    tile.addEventListener("lostpointercapture", cancel, { signal });
  }
  mat.addEventListener("pointerdown", () => { suppress = false; }, { capture: true, signal });
  mat.addEventListener("click", event => {
    if (suppress && event.detail) {
      event.preventDefault();
      event.stopImmediatePropagation();
    }
  }, { capture: true, signal });
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && live() && !document.querySelector("dialog[open]")) reset();
  }, { signal });
  signal.addEventListener("abort", () => { delete mat.dataset.blockDraft; });
  form.addEventListener("blockedit", sync, { signal });
  sync();
}
