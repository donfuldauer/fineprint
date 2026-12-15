// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import "./block-links.css";

const cards = ".battlefield .card[data-object]";
const pairs = ".combat-pair[data-attacker]";
const ns = "http://www.w3.org/2000/svg";
let sequence = 0;

type Link = {
  from: HTMLElement;
  to: HTMLElement;
  arrow: SVGPathElement;
};

// The viewport may show just one end on a small display. Keep that link
// available while scrolling the page, but never point out of a clipped lane.
function bounds(node: HTMLElement, mat: HTMLElement) {
  const rect = node.getBoundingClientRect();
  if (!node.isConnected || !rect.width || !rect.height ||
      getComputedStyle(node).visibility !== "visible" || node.closest("details:not([open])")) return;
  for (let parent = node.parentElement; parent && parent !== mat; parent = parent.parentElement) {
    const style = getComputedStyle(parent);
    if (style.overflowX === "visible" && style.overflowY === "visible") continue;
    const clip = parent.getBoundingClientRect();
    if (style.overflowX !== "visible" && (rect.left < clip.left || rect.right > clip.right)) return;
    if (style.overflowY !== "visible" && (rect.top < clip.top || rect.bottom > clip.bottom)) return;
  }
  return rect;
}

// Spread links along the facing edges so a second blocker never obscures
// the first one's arrowhead. Cards in opposing lanes normally face vertically.
function route(
  origin: DOMRect, from: DOMRect, to: DOMRect, start: number, end: number,
  lowerEdge?: number,
) {
  const up = to.top < from.top;
  const sign = up ? -1 : 1;
  const x1 = from.left + start * from.width - origin.left;
  const x2 = to.left + end * to.width - origin.left;
  const y1 = (up ? from.top : from.bottom) + sign * 4 - origin.top;
  const y2 = (up ? to.bottom : to.top) - sign * 5 - origin.top;
  // The upper creature may have cards tucked under it. Approach its lower
  // corner along the outside of the strips and leave their labels unobstructed.
  if (lowerEdge != null) {
    const upper = up ? to : from;
    const lane = up ? end : start;
    const opposite = up ? x1 : x2;
    const right = lane === 0.5 ? opposite >= upper.left + upper.width / 2 - origin.left : lane > 0.5;
    const edge = (right ? upper.right : upper.left) - origin.left;
    const side = edge + (right ? 4 : -4);
    const tip = upper.bottom + 3 - origin.top;
    const turn = lowerEdge + 6 - origin.top;
    const near = (turn + (up ? y1 : y2)) / 2;
    return up
      ? `M${x1},${y1} C${x1},${near} ${side},${near} ${side},${turn} Q${side},${tip + 10} ${edge},${tip}`
      : `M${edge},${tip} Q${side},${tip + 10} ${side},${turn} C${side},${near} ${x2},${near} ${x2},${y2}`;
  }
  const mid = (y1 + y2) / 2;
  const bow = Math.abs(x1 - x2) < 25 ? Math.min(30, Math.abs(y2 - y1) * 0.32) : 0;
  return `M${x1},${y1} C${x1 + bow},${mid} ${x2 + bow},${mid} ${x2},${y2}`;
}

function marker(id: string, color: string) {
  const tip = document.createElementNS(ns, "marker");
  tip.id = id;
  tip.setAttribute("markerUnits", "userSpaceOnUse");
  tip.setAttribute("markerWidth", "11");
  tip.setAttribute("markerHeight", "11");
  tip.setAttribute("refX", "10");
  tip.setAttribute("refY", "5.5");
  tip.setAttribute("orient", "auto");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", "M0 0 L10 5.5 L0 11 L2 5.5 Z");
  path.setAttribute("fill", color);
  tip.append(path);
  return tip;
}

/** Connect visible combatants for one mounted viewer. Dispose on board replacement. */
export function connectBlocks(mat: HTMLElement): () => void {
  if (mat.dataset.blockDraft !== "true" &&
      !mat.querySelector(".battlefield .attacking, .battlefield [data-blocking], .battlefield [data-draft-blocking]"))
    return () => {};
  const root = mat.parentElement ?? mat;
  const scope = new AbortController();
  const { signal } = scope;
  const overlay = document.createElementNS(ns, "svg");
  overlay.classList.add("block-links");
  overlay.setAttribute("aria-hidden", "true");
  const id = "block-tip-" + ++sequence;
  const draft = marker(id + "-draft", "#9decca");
  const confirmed = marker(id + "-confirmed", "#93d9ff");
  const links: Link[] = [];
  let hovered: HTMLElement | null = null;
  let focused: HTMLElement | null = null;
  let frame = 0;

  function highlight() {
    const active = hovered ?? focused;
    const key = active?.dataset.object ?? active?.dataset.attacker;
    const related = new Set<string>();
    if (key) related.add(key);
    for (const { arrow } of links) {
      const { from, to } = arrow.dataset;
      const match = !!key && (key === from || key === to);
      arrow.classList.toggle("block-related", match);
      arrow.classList.toggle("block-muted", !!key && !match);
      if (match) {
        related.add(from!);
        related.add(to!);
      }
    }
    for (const node of root.querySelectorAll<HTMLElement>(cards + ", " + pairs))
      node.classList.toggle("block-related", related.has((node.dataset.object ?? node.dataset.attacker)!));
  }

  function draw() {
    frame = 0;
    if (!mat.isConnected || signal.aborted) return;
    const origin = overlay.getBoundingClientRect();
    const boxes = new Map<HTMLElement, DOMRect | undefined>();
    const lanes = new Map<HTMLElement, Link[]>();
    for (const link of links) {
      for (const endpoint of [link.from, link.to]) {
        if (!boxes.has(endpoint)) boxes.set(endpoint, bounds(endpoint, mat));
        if (!lanes.has(endpoint)) lanes.set(endpoint, []);
        lanes.get(endpoint)!.push(link);
      }
    }
    function position(node: HTMLElement, link: Link) {
      const lane = lanes.get(node)!;
      return (lane.indexOf(link) + 1) / (lane.length + 1);
    }
    for (const link of links) {
      const { from, to, arrow } = link;
      const a = boxes.get(from), b = boxes.get(to);
      if (a && b) {
        const upper = a.top < b.top ? from : to;
        const group = upper.closest(".attachment-group")?.getBoundingClientRect();
        arrow.setAttribute("d", route(origin, a, b, position(from, link), position(to, link), group?.bottom));
        // A path must have geometry before joining the SVG. The browser may
        // inspect the overlay between a draft change and this animation frame.
        if (!arrow.parentNode) overlay.append(arrow);
      } else arrow.remove();
    }
  }
  function schedule() {
    if (links.length && !frame && !signal.aborted) frame = requestAnimationFrame(draw);
  }
  const resize = new ResizeObserver(schedule);

  function sync() {
    links.length = 0;
    resize.disconnect();
    overlay.replaceChildren(draft, confirmed);
    const tiles = new Map(Array.from(mat.querySelectorAll<HTMLElement>(cards),
      (node) => [node.dataset.object!, node]));
    for (const [key, from] of tiles) {
      const locked = new Set(from.dataset.blocking?.split(/\s+/));
      const choices = mat.dataset.blockDraft === "true" ? from.dataset.draftBlocking : "";
      for (const target of new Set([...locked, ...(choices?.split(/\s+/) ?? [])])) {
        const pending = !locked.has(target);
        const to = tiles.get(target);
        if (!to || to === from) continue;
        const arrow = document.createElementNS(ns, "path");
        arrow.classList.add("block-arrow", pending ? "draft" : "confirmed");
        arrow.dataset.from = key;
        arrow.dataset.to = target;
        arrow.setAttribute("marker-end", "url(#" + (pending ? draft.id : confirmed.id) + ")");
        links.push({ from, to, arrow });
      }
    }
    if (links.length) {
      if (overlay.parentElement !== mat) mat.append(overlay);
      resize.observe(mat);
      for (const node of mat.querySelectorAll(".field-zone, .stack-panel, .battlefield, " + cards))
        resize.observe(node);
    } else overlay.remove();
    highlight();
    schedule();
  }

  function candidate(element: EventTarget | null) {
    if (!(element instanceof Element)) return null;
    const node = element.closest<HTMLElement>(cards + ", " + pairs);
    if (!node || !root.contains(node)) return null;
    if (node.matches(pairs) || node.classList.contains("attacking") ||
        node.dataset.blockers != null || links.some(({ from, to }) => from === node || to === node))
      return node;
    return null;
  }

  function track(event: Event) {
    const leaving = event.type === "pointerout" || event.type === "focusout";
    const next = candidate(leaving ? (event as FocusEvent | PointerEvent).relatedTarget : event.target);
    if (event.type.startsWith("focus")) {
      if (focused === next) return;
      focused = next;
    } else {
      if (hovered === next) return;
      hovered = next;
    }
    highlight();
    schedule();
  }

  mat.addEventListener("blockchange", sync, { signal });
  for (const event of ["pointerover", "pointerout", "focusin", "focusout"])
    root.addEventListener(event, track, { signal });
  window.addEventListener("resize", schedule, { signal });
  mat.addEventListener("scroll", schedule, { capture: true, signal });
  mat.addEventListener("toggle", schedule, { capture: true, signal });
  mat.addEventListener("transitionend", schedule, { signal });
  sync();

  return () => {
    scope.abort();
    resize.disconnect();
    cancelAnimationFrame(frame);
    overlay.remove();
    root.querySelectorAll(".block-related").forEach((node) => node.classList.remove("block-related"));
  };
}
