// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// All results of a search as one wall that scrolls. Only the cards near the visible part exist.
import type { CardFace } from "../contracts";
import type { UiDeps } from "./contract";
import { attrs, el, picture } from "./dom";

const GAP = 12, RATIO = 1.4;

export interface Wall {
  node: HTMLElement;
  show(faces: CardFace[], keep?: boolean): void;
  /** Least width of a card in CSS pixels. The cards grow until the row is full. */
  size(width: number): void;
  /** Runs `paint` again for every card on the wall. */
  refresh(): void;
  readonly results: CardFace[];
  dispose(): void;
}

/** `paint` fills in a new cell or brings it up to date. It finds the picture in `.picture`. */
export function cardWall(deps: UiDeps, label: string, paint: (cell: HTMLElement, face: CardFace) => void): Wall {
  const node = attrs(el("div", "db-wall"), { role: "region", "aria-label": label });
  const space = attrs(el("div", "space"), { role: "list" });
  node.append(space);
  const cells = new Map<string, { node: HTMLElement; width: number }>();
  let faces: CardFace[] = [], least = 180, columns = 1, width = 180, frame = 0;

  function measure() {
    const room = node.clientWidth - GAP * 2;
    if (room <= 0) return;
    columns = Math.max(1, Math.min(Math.floor((room + GAP) / (least + GAP)), 40));
    width = Math.floor((room - GAP * (columns - 1)) / columns);
    space.style.setProperty("--card", width + "px");
  }
  const step = () => Math.ceil(width * RATIO) + GAP;
  function layout() {
    frame = 0;
    const tall = step(), rows = Math.ceil(faces.length / columns);
    space.style.height = rows * tall + GAP + "px";
    const first = Math.max(0, Math.floor(node.scrollTop / tall) - 1) * columns;
    const last = Math.min(faces.length, (Math.ceil((node.scrollTop + node.clientHeight) / tall) + 1) * columns);
    const wanted = new Set<string>();
    let after: HTMLElement | null = null;
    const place = (i: number) => {
      const face = faces[i];
      if (wanted.has(face.id)) return;
      wanted.add(face.id);
      let cell = cells.get(face.id);
      if (!cell) {
        cell = { node: attrs(el("div", "db-tile"), { role: "listitem", "aria-setsize": faces.length }), width: 0 };
        cell.node.dataset.id = face.id;
        cell.node.append(el("span", "picture"));
        cells.set(face.id, cell);
        paint(cell.node, face);
      }
      if (cell.width !== width) {
        const { node: tile } = cell, size = cell.width = width, spot = tile.querySelector(".picture")!;
        if (!spot.firstChild) spot.append(el("span", "wait", face.name));
        // Cards that only fly by while scrolling are not worth painting.
        setTimeout(() => {
          if (tile.isConnected && cells.get(face.id)?.width === size) spot.replaceChildren(el("span", "wait", face.name), picture(deps.portrait, face, size));
        }, 60);
      }
      cell.node.dataset.at = String(i);
      attrs(cell.node, { "aria-posinset": i + 1, "aria-setsize": faces.length });
      cell.node.style.translate = GAP + (i % columns) * (width + GAP) + "px " + (GAP + Math.floor(i / columns) * tall) + "px";
      // The order in the page is the order for the Tab key.
      const next: Element | null = after ? after.nextElementSibling : space.firstElementChild;
      if (next !== cell.node && !cell.node.contains(document.activeElement)) space.insertBefore(cell.node, next);
      after = cell.node;
    };
    for (let i = first; i < last; i++) place(i);
    for (const [id, cell] of cells) {
      if (wanted.has(id)) continue;
      // The focused card stays, or the focus would be lost by scrolling.
      if (cell.node.contains(document.activeElement) && faces[Number(cell.node.dataset.at)]?.id === id) continue;
      cell.node.remove();
      cells.delete(id);
    }
  }
  const soon = () => { frame ||= requestAnimationFrame(layout); };
  const watcher = new ResizeObserver(() => {
    const top = Math.floor(node.scrollTop / step()) * columns;
    measure();
    node.scrollTop = Math.floor(top / columns) * step();
    layout();
  });
  watcher.observe(node);
  node.addEventListener("scroll", soon, { passive: true });
  node.addEventListener("keydown", (e) => {
    const tile = (e.target as HTMLElement).closest<HTMLElement>(".db-tile");
    const by = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: columns, ArrowUp: -columns }[e.key];
    if (!tile || !by) return;
    e.preventDefault();
    const to = Number(tile.dataset.at) + by;
    if (!faces[to]) return;
    const top = GAP + Math.floor(to / columns) * step();
    if (top < node.scrollTop) node.scrollTop = top - GAP;
    if (top + step() > node.scrollTop + node.clientHeight) node.scrollTop = top + step() - node.clientHeight;
    layout();
    cells.get(faces[to].id)?.node.querySelector("button")?.focus({ preventScroll: true });
  });
  return {
    node,
    show(next, keep = false) {
      faces = next;
      if (!keep) node.scrollTop = 0;
      if (!space.style.getPropertyValue("--card")) measure();
      layout();
    },
    size(next) {
      const top = Math.floor(node.scrollTop / step()) * columns;
      least = next;
      measure();
      layout();
      node.scrollTop = Math.floor(top / columns) * step();
      soon();
    },
    refresh() { for (const [id, cell] of cells) { const face = faces[Number(cell.node.dataset.at)]; if (face?.id === id) paint(cell.node, face); } },
    get results() { return faces; },
    dispose() { watcher.disconnect(); cancelAnimationFrame(frame); },
  };
}
