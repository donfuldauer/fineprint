// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Integer } from "@fineprint/wasm";
import { attrs, button, el, still } from "./dom";
import { icon } from "./icons";

/** A whole number with buttons. Decimal text keeps values beyond 2^53 exact. */
export function stepper(label: string, min: Integer, max: Integer, value: Integer, change: (v: bigint | null) => void) {
  const low = BigInt(min), high = BigInt(max);
  let now: bigint | null = BigInt(value);
  const input = attrs(el("input"), { type: "text", inputmode: "numeric", autocomplete: "off", "aria-label": label, role: "spinbutton", "aria-valuemin": String(low), "aria-valuemax": String(high) });
  const nudge = (by: bigint) => {
    const next = (now ?? low) + by;
    set(next < low ? low : next > high ? high : next);
  };
  const less = button("lx-round small", () => nudge(-1n), icon("minus"));
  const more = button("lx-round small", () => nudge(1n), icon("plus"));
  less.setAttribute("aria-label", "Less: " + label);
  more.setAttribute("aria-label", "More: " + label);
  const paint = () => {
    less.disabled = now !== null && now <= low;
    more.disabled = now !== null && now >= high;
    input.classList.toggle("bad", now === null);
    attrs(input, { "aria-invalid": now === null, "aria-valuenow": now === null ? null : String(now) });
  };
  function set(v: bigint, quiet = false) {
    now = v;
    input.value = String(v);
    paint();
    if (!quiet) change(now);
  }
  input.oninput = () => {
    const text = input.value.trim();
    const v = /^-?\d{1,24}$/.test(text) ? BigInt(text) : null;
    now = v !== null && v >= low && v <= high ? v : null;
    paint();
    change(now);
  };
  input.addEventListener("keydown", (e) => {
    if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
    e.preventDefault();
    nudge(e.key === "ArrowUp" ? 1n : -1n);
  });
  set(BigInt(value), true);
  return { element: el("span", "lx-stepper", less, input, more), set, get value() { return now; }, more };
}

/**
 * Drag and keyboard ordering across one or more lanes. `nodes` are moved, never rebuilt, so
 * focus and pictures survive. `lanes` is the state and is edited in place.
 */
export function sortable<T>(lanes: { box: HTMLElement; items: T[] }[], node: (item: T) => HTMLElement, vertical: boolean, change: () => void) {
  const where = (item: T) => {
    for (const [lane, l] of lanes.entries()) { const at = l.items.indexOf(item); if (at >= 0) return { lane, at }; }
    return { lane: 0, at: 0 };
  };
  const place = () => {
    for (const { box, items } of lanes) items.forEach((item, i) => { const n = node(item); if (box.children[i] !== n) box.insertBefore(n, box.children[i] ?? null); });
  };
  function move(item: T, lane: number, at: number, quiet = false) {
    const from = where(item);
    lanes[from.lane].items.splice(from.at, 1);
    const to = lanes[lane].items;
    to.splice(Math.max(0, Math.min(at, to.length)), 0, item);
    const focused = document.activeElement as HTMLElement | null;
    place();
    if (focused && node(item).contains(focused)) focused.focus();
    if (!quiet || from.lane !== lane || from.at !== at) change();
  }
  function step(item: T, by: number) {
    const { lane, at } = where(item);
    if (at + by >= 0 && at + by < lanes[lane].items.length) move(item, lane, at + by);
  }
  function hop(item: T, by: number) {
    const { lane } = where(item);
    if (lanes[lane + by]) move(item, lane + by, lanes[lane + by].items.length);
  }
  for (const item of lanes.flatMap((l) => l.items)) {
    const n = node(item);
    n.addEventListener("keydown", (e) => {
      const along = vertical ? { ArrowUp: -1, ArrowDown: 1 }[e.key] : { ArrowLeft: -1, ArrowRight: 1 }[e.key];
      const across = vertical ? undefined : { ArrowUp: -1, ArrowDown: 1 }[e.key];
      if (!along && !across) return;
      e.preventDefault();
      e.stopPropagation();
      if (along) step(item, along);
      else hop(item, across!);
    });
    n.addEventListener("pointerdown", (down) => {
      if (down.button || (down.target as Element).closest("button")) return;
      const box = n.getBoundingClientRect(), gx = down.clientX - box.left, gy = down.clientY - box.top;
      let live = false;
      const control = new AbortController(), { signal } = control;
      const drag = (e: PointerEvent) => {
        if (e.pointerId !== down.pointerId) return;
        if (!live && Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) < 7) return;
        live = true;
        n.classList.add("dragging");
        const lane = lanes.reduce((best, l, i) => {
          const r = l.box.getBoundingClientRect(), d = Math.max(0, r.top - e.clientY, e.clientY - r.bottom) + Math.max(0, r.left - e.clientX, e.clientX - r.right);
          return d < best.d ? { d, i } : best;
        }, { d: Infinity, i: 0 }).i;
        const others = lanes[lane].items.filter((x) => x !== item);
        let at = others.length;
        for (const [i, x] of others.entries()) {
          const r = node(x).getBoundingClientRect();
          if (vertical ? e.clientY < r.top + r.height / 2 : e.clientY < r.bottom && e.clientX < r.left + r.width / 2) { at = i; break; }
        }
        const now = where(item);
        if (now.lane !== lane || now.at !== at) move(item, lane, at, true);
        n.style.transform = "";
        const r = n.getBoundingClientRect();
        n.style.transform = `translate(${vertical ? 0 : e.clientX - gx - r.left}px, ${e.clientY - gy - r.top}px)` + (still() || vertical ? "" : " rotate(2deg)");
      };
      const end = (e: PointerEvent) => {
        if (e.pointerId !== down.pointerId) return;
        control.abort();
        n.classList.remove("dragging");
        n.style.transform = "";
      };
      addEventListener("pointermove", drag, { signal });
      addEventListener("pointerup", end, { signal });
      addEventListener("pointercancel", end, { signal });
    });
  }
  place();
  return { move, step, hop, where };
}
