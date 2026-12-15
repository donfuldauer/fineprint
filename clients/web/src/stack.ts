// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { DemoStackEntry, View } from "@fineprint/wasm";
import { landscape } from "./art";
import { card, phaseDisplay } from "./card";
import type { Pack } from "./main";
import { el, name, seat, visible } from "./ui";
import "./stack.css";

/** Show projected entries in resolution order. Never look up a withheld identity. */
export function stackPanel(view: View, pack: Pack, entries: DemoStackEntry[]) {
  const phase = phaseDisplay(view, pack);
  const remaining = new Map(view.zones.stack.map(c => [c.objectId, c]));
  if (!entries.length && !remaining.size) return phase;
  const panel = el("section", "stack-panel", phase);
  phase.querySelector(".stack-summary")?.remove();
  const count = phase.querySelector("span:last-of-type")!;
  count.classList.add("pending");
  const names = new Map(view.players.map(p => [p.playerId, seat(p.playerId)]));
  const cards = new Map(visible(view).map(c => [c.objectId, c]));
  for (const c of cards.values()) {
    names.set(c.objectId, c.status.faceDown ? "Face down" :
      (c.cardDefId && pack.cards?.[c.cardDefId]?.name) || name(c));
  }
  const counts = new Map<string, number>();
  for (const label of names.values()) counts.set(label, (counts.get(label) ?? 0) + 1);
  const unique = (id: string, label: string) =>
    id.startsWith("OBJ_") && counts.get(label)! > 1 ? label + " #" + id.slice(4) : label;
  const rows = entries.map((entry, index) => {
    const key = entry.object ?? "STACK_" + index;
    const spell = entry.kind === "spell";
    const sourceId = (spell ? entry.object : entry.source) ?? "";
    const label = names.get(sourceId) ??
      (spell ? "Spell" : "Source unavailable");
    const kind = spell ? "Spell" : entry.kind === "triggered" ? "Triggered ability" : "Activated ability";
    const row = el("article", "stack-entry");
    row.dataset.entry = key;
    row.tabIndex = 0;
    const projected = remaining.get(key);
    if (projected) {
      const tile = spell ? card(projected, pack) :
        card(projected, pack, [kind], label);
      tile.dataset.object = key;
      tile.querySelector("small")!.textContent = "#" + key.slice(4);
      if (!spell) {
        const source = cards.get(entry.source ?? "");
        const a = source && !source.status.faceDown ? source.evaluatedCharacteristics : undefined;
        const art = a ? landscape(label, a.colors[0] ?? "", a.cardTypes[0]) :
          el("div", "art ability-icon", "✧");
        tile.querySelector(".art")!.replaceWith(art);
      }
      tile.setAttribute("aria-label", label + " " + key.replace("OBJ_", "#"));
      row.append(tile);
      remaining.delete(key);
    }
    const position = index === 0 ? "Top" : "#" + (index + 1);
    row.append(el("div", "stack-origin",
      el("small", "", position + " · " + kind),
      el("b", "stack-summary", seat(entry.controller) + " · " + unique(sourceId, label))));
    return { row, key, kind, label };
  });
  for (const [id, label] of names) names.set(id, unique(id, label));
  // Name all stack destinations before drawing any forward references.
  rows.forEach(({ key, label, kind }, index) => {
    names.set(key, "#" + (index + 1) + " " + label + (kind === "Spell" ? "" : " · " + kind));
  });
  rows.forEach(({ row }, index) => {
    const targets = entries[index].targets;
    const list = el("div", "stack-targets", targets.length ? null : "No targets");
    targets.forEach(id => {
      const target = el("span", "", (id && names.get(id)) || "Target unavailable");
      if (id && names.has(id)) target.dataset.to = id;
      list.append(target);
    });
    row.append(list);
    panel.append(row);
  });
  // A projected proposal can appear before its stack entry is finalized.
  for (const [id, c] of remaining) {
    const tile = card(c, pack);
    tile.dataset.object = id;
    tile.querySelector("small")!.textContent = "#" + id.slice(4);
    tile.setAttribute("aria-label", names.get(id) + " " + id.replace("OBJ_", "#"));
    panel.append(el("div", "stack-entry", tile, el("b", "stack-summary",
      seat(c.controllerId) + " · " + names.get(id))));
  }
  count.textContent = "Stack · " + (entries.length + remaining.size);
  return panel;
}

const svgNS = "http://www.w3.org/2000/svg";
const svg = <K extends keyof SVGElementTagNameMap>(tag: K) =>
  document.createElementNS(svgNS, tag);

// Start on the source edge and approach the target perpendicular to its border.
// Stack-to-stack links travel along a reserved gutter, outside the text.
function route(origin: DOMRect, from: DOMRect, to: DOMRect, inStack: boolean, lane: number) {
  const x = from.left - origin.left;
  const y = from.top - origin.top;
  const tx = to.left - origin.left;
  const ty = to.top - origin.top;
  if (inStack) {
    const right = x + from.width;
    const edge = tx + to.width + 2;
    const a = y + from.height * 0.36;
    const b = ty + to.height * 0.66;
    const cx = Math.max(right, edge) + 20 + lane * 3;
    return `M${right} ${a} C${cx} ${a} ${cx} ${b} ${edge} ${b}`;
  }
  const down = ty > y;
  const a = x + from.width / 2;
  const b = y + (down ? from.height : 0);
  const side = a > tx + to.width ? 1 : -1;
  const edge = tx + (side === 1 ? to.width : 0);
  const c = edge + side * 6;
  const d = ty + (down ? -6 : to.height + 6);
  // With little vertical room, arc toward the near side of the card.
  // Keep the arrowhead clear of both the outline and the intervening row.
  const gap = (a - c) * side;
  if (gap > 24 && gap > Math.abs(b - d)) {
    const end = ty + to.height * ((down ? 0.24 : 0.76) + lane * 0.04);
    const rise = (down ? 1 : -1) * Math.max(18, Math.abs(end - b) * 0.85);
    return `M${a} ${b} C${a - side * gap * 0.18} ${b + rise} ${c + side * gap * 0.4} ${end} ${c} ${end}`;
  }
  const dest = tx + to.width * (0.5 + lane * 0.06);
  const mid = (b + d) / 2;
  const bend = Math.abs(a - dest) < 38 ? Math.min(48, Math.abs(b - d) * 0.32) : 0;
  return `M${a} ${b} C${a + bend} ${mid} ${dest + bend} ${mid} ${dest} ${d}`;
}

// A mobile player can be at the decision panel with the whole stack offscreen.
// Repeat only public summary text and jump to the board for inspection.
function stackJump(mat: HTMLElement, rows: NodeListOf<HTMLElement>) {
  const rail = mat.parentElement?.querySelector(".rail");
  if (!rail || !rows.length) return;
  const jump = el("button", "stack-jump", el("small", "", "Stack · " + rows.length + "   ↑ View on board"));
  jump.type = "button";
  for (const row of rows) {
    const labels = row.querySelectorAll(".stack-targets span");
    const text = labels.length ? Array.from(labels, node => node.textContent).join(", ") : "No targets";
    jump.append(el("span", "", row.querySelector(".stack-summary")?.textContent, " → ", text));
  }
  jump.onclick = () => {
    if (!mat.isConnected) return;
    rows[0].scrollIntoView({ block: "center" });
    rows[0].focus({ preventScroll: true });
  };
  const anchor = rail.querySelector(":scope > .decision");
  if (anchor) anchor.before(jump);
  else rail.firstElementChild?.after(jump);
  return jump;
}

/** Bind noninteractive arrows to this board only. Dispose before a viewer change. */
export function connectStack(mat: HTMLElement): () => void {
  const endpoints = new Map<string, HTMLElement>();
  for (const node of mat.querySelectorAll<HTMLElement>(".card[data-object], .hud[data-player]"))
    endpoints.set(node.dataset.object ?? node.dataset.player!, node);
  const rows = mat.querySelectorAll<HTMLElement>(".stack-entry[data-entry]");
  for (const row of rows) endpoints.set(row.dataset.entry!, row);
  const overlay = svg("svg");
  overlay.classList.add("stack-links");
  overlay.setAttribute("aria-hidden", "true");
  const marker = svg("marker");
  marker.id = "stack-tip";
  marker.setAttribute("markerUnits", "userSpaceOnUse");
  marker.setAttribute("markerWidth", "12");
  marker.setAttribute("markerHeight", "12");
  marker.setAttribute("refX", "11");
  marker.setAttribute("refY", "6");
  marker.setAttribute("orient", "auto");
  const tip = svg("path");
  tip.setAttribute("d", "M0 0 L11 6 L0 12 L2 6 Z");
  tip.setAttribute("fill", "#ffd388");
  marker.append(tip);
  overlay.append(marker);
  const links: {
    from: HTMLElement;
    to: HTMLElement;
    arrow: SVGPathElement;
    label: HTMLElement;
  }[] = [];
  for (const from of rows) {
    for (const label of from.querySelectorAll<HTMLElement>(".stack-targets [data-to]")) {
      const to = endpoints.get(label.dataset.to!);
      if (!to) continue;
      const arrow = svg("path");
      arrow.classList.add("stack-arrow");
      arrow.dataset.from = from.dataset.entry;
      arrow.dataset.to = label.dataset.to;
      arrow.setAttribute("marker-end", "url(#stack-tip)");
      to.classList.add("stack-target");
      overlay.append(arrow);
      links.push({ from, to, arrow, label });
    }
  }
  const jump = stackJump(mat, rows);
  if (!links.length) return () => jump?.remove();
  mat.append(overlay);
  const nodes = new Set(links.flatMap(({ from, to }) => [from, to]));
  const addedFocus = [...nodes].filter(node => !node.hasAttribute("tabindex") && node.tabIndex < 0);
  for (const node of addedFocus) node.tabIndex = 0;
  const scope = new AbortController();
  const { signal } = scope;
  let frame = 0;
  const draw = () => {
    frame = 0;
    const origin = overlay.getBoundingClientRect();
    const bounds = new Map<HTMLElement, DOMRect>();
    for (const node of nodes) {
      const rect = node.getBoundingClientRect();
      if (!rect.width || !rect.height || node.closest("details:not([open])")) continue;
      const scroller = node.closest(".cards");
      if (scroller) {
        const area = scroller.getBoundingClientRect();
        if (rect.right <= area.left || rect.left >= area.right) continue;
      }
      bounds.set(node, rect);
    }
    links.forEach(({ from, to, arrow, label }, index) => {
      const a = bounds.has(from) && label.getBoundingClientRect();
      const b = bounds.get(to);
      if (a && b) arrow.setAttribute("d", route(origin, a, b, to.dataset.entry != null, index % 4));
      else arrow.removeAttribute("d");
    });
  };
  function refresh() {
    if (!frame && !signal.aborted) frame = requestAnimationFrame(draw);
  }
  const resize = new ResizeObserver(refresh);
  resize.observe(mat);
  for (const node of nodes) resize.observe(node);
  window.addEventListener("resize", refresh, { signal });
  mat.addEventListener("scroll", refresh, { signal, capture: true });
  mat.addEventListener("toggle", refresh, { signal, capture: true });
  mat.addEventListener("transitionend", refresh, { signal });

  let hovered: HTMLElement | undefined, focused: HTMLElement | undefined;
  function highlight() {
    const active = hovered ?? focused;
    const related = new Set<HTMLElement>();
    for (const { from, to, arrow, label } of links) {
      const match = active === from || active === to;
      arrow.classList.toggle("related", match);
      arrow.classList.toggle("unrelated", !!active && !match);
      label.classList.toggle("related", match);
      if (match) {
        related.add(from);
        related.add(to);
      }
    }
    for (const node of nodes) node.classList.toggle("stack-related", related.has(node));
    refresh();
  }
  for (const node of nodes) {
    node.addEventListener("pointerenter", () => { hovered = node; highlight(); }, { signal });
    node.addEventListener("pointerleave", () => { hovered = undefined; highlight(); }, { signal });
    node.addEventListener("focusin", () => { focused = node; highlight(); }, { signal });
    node.addEventListener("focusout", () => { focused = undefined; highlight(); }, { signal });
  }
  draw();
  return () => {
    scope.abort();
    resize.disconnect();
    cancelAnimationFrame(frame);
    overlay.remove();
    jump?.remove();
    for (const node of addedFocus) node.removeAttribute("tabindex");
    for (const node of nodes) node.classList.remove("stack-target", "stack-related");
    for (const { label } of links) label.classList.remove("related");
  };
}
