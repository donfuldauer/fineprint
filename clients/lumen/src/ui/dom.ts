// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardFace, ManaColor, Sound } from "../contracts";
import { faceArt } from "../portraits";
import { icon, type IconName } from "./icons";

export type Child = Node | string | null | undefined | false;

/** Creates an element. Strings always become text nodes, so untrusted labels are safe. */
export function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", ...children: Child[]) {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  for (const child of children) if (child) node.append(child);
  return node;
}

export function button(cls: string, onclick: (event: MouseEvent) => void, ...children: Child[]) {
  const node = el("button", cls, ...children);
  node.type = "button";
  node.onclick = onclick;
  return node;
}

/** Icon-only button with an accessible name and a tooltip. */
export function iconButton(name: IconName, label: string, onclick: () => void, cls = "") {
  const node = button("lx-round " + cls, onclick, icon(name));
  node.setAttribute("aria-label", label);
  node.title = label;
  return node;
}

export function attrs<T extends Element>(node: T, values: Record<string, string | number | boolean | null>) {
  for (const [key, value] of Object.entries(values))
    if (typeof value === "boolean" && key.startsWith("aria-")) node.setAttribute(key, String(value));
    else if (value === null || value === false) node.removeAttribute(key);
    else node.setAttribute(key, value === true ? "" : String(value));
  return node;
}

/** "DECLARE_BLOCKERS" or "someId" to words with a leading capital. */
export function words(text: unknown) {
  const s = String(text).replace(/([a-z])([A-Z])/g, "$1 $2").replace(/[_.]+/g, " ").trim().toLowerCase();
  return s.charAt(0).toUpperCase() + s.slice(1);
}

export const plural = (n: number | bigint, one: string, many = one + "s") => n + " " + (BigInt(n) === 1n ? one : many);

let lastInput: "pointer" | "key" = "pointer";
if (typeof document !== "undefined") {
  document.addEventListener("pointerdown", () => { lastInput = "pointer"; }, true);
  document.addEventListener("keydown", () => { lastInput = "key"; }, true);
}
/** True while the player drives the page from the keyboard. */
export const byKeyboard = () => lastInput === "key";

export const still = () =>
  document.documentElement.dataset.lxStill === "true" || matchMedia("(prefers-reduced-motion: reduce)").matches;

export type Glyphs = (symbol: string, size: number) => SVGSVGElement;

/** Text in which "{G}" and friends become glyphs. Everything else stays literal text. */
export function rich(text: string, glyph: Glyphs, size = 16): DocumentFragment {
  const out = document.createDocumentFragment();
  let at = 0;
  // The symbols of one price stay on one line, with the mark that ends the sentence.
  let run: HTMLElement | null = null;
  for (const m of text.matchAll(/\{([^{}\s]{1,6})\}/g)) {
    if (m.index > at) out.append(text.slice(at, m.index));
    if (!run || m.index > at) out.append((run = el("span", "lx-cost")));
    const svg = glyph(m[1], size);
    svg.classList.add("lx-mana");
    svg.removeAttribute("aria-hidden");
    attrs(svg, { role: "img", "aria-label": manaName(m[1]) });
    run.append(svg);
    at = m.index + m[0].length;
  }
  const end = run && /^[.,:;)]/.exec(text.slice(at))?.[0];
  if (end) { run!.append(end); at += 1; }
  if (at < text.length) out.append(text.slice(at));
  return out;
}

const COLOR_NAMES: Record<string, string> = { W: "white", U: "blue", B: "black", R: "red", G: "green", C: "colorless", T: "tap" };
export const manaName = (symbol: string) =>
  COLOR_NAMES[symbol] ?? (/^\d+$/.test(symbol) ? symbol + " generic" : symbol.split("/").map((s) => COLOR_NAMES[s] ?? s).join(" or "));
export const colorName = (c: ManaColor | "C") => words(COLOR_NAMES[c]);

export const HUES: Record<string, string> = {
  W: "#f6e3a8", U: "#4da3ff", B: "#a06cd5", R: "#ff6a3d", G: "#5fce6b", C: "#c9d2dc", M: "#e2b65b",
};
/** One hue for a set of colors: gold for several, steel for none. */
export const hue = (colors: readonly string[]) => HUES[colors.length > 1 ? "M" : colors[0] ?? "C"];

/** A framed picture of an illustration. The painted ground stays if the file is missing. */
export function artwork(url: string, cls: string, colors: readonly string[] = [], lazy = false) {
  const ground = el("span", "lx-art " + cls);
  ground.style.setProperty("--hue", hue(colors));
  const img = el("img");
  img.alt = "";
  img.decoding = "async";
  if (lazy) img.loading = "lazy";
  img.draggable = false;
  img.onload = () => ground.classList.add("ready");
  img.onerror = () => img.remove();
  img.src = url;
  ground.append(img);
  return ground;
}

/** The face of a player. Lazy, because the picker holds many. */
export const playerFace = (artUrl: (slug: string) => string, id: string) => artwork(artUrl(faceArt(id)), "avatar", [], true);

export type Portrait = (face: CardFace, width: number) => Promise<HTMLCanvasElement>;

/**
 * A card picture that keeps its shape while it is painted. `width` is what the caller expects. When
 * the picture turns out larger on screen, it is painted again at that size, so it stays sharp. The
 * factory may hand the same cached canvas to several callers, so this draws a copy.
 */
export function picture(portrait: Portrait, face: CardFace | null, width: number, cls = "") {
  const box = el("span", "lx-card " + cls);
  if (!face) {
    box.classList.add("back", "ready");
    box.append(icon("lens"));
    return box;
  }
  box.style.setProperty("--hue", hue(face.colors));
  if (face.foil) box.classList.add("foil");
  const canvas = el("canvas");
  canvas.setAttribute("aria-hidden", "true");
  box.append(canvas, el("span", "lx-glare"));
  let asked = 0, shown = 0;
  const paint = (size: number) => {
    const pixels = Math.round(size * Math.min(devicePixelRatio || 1, 2));
    if (pixels <= asked * 1.05) return;
    asked = pixels;
    portrait(face, pixels).then((source) => {
      if (pixels < shown) return;
      shown = pixels;
      canvas.width = source.width;
      canvas.height = source.height;
      canvas.getContext("2d")?.drawImage(source, 0, 0);
      box.classList.add("ready");
    }, () => {
      if (shown || box.classList.contains("failed")) return;
      box.classList.add("ready", "failed");
      box.append(el("b", "", face.name));
    });
  };
  paint(width);
  let wait: ReturnType<typeof setTimeout> | undefined;
  new ResizeObserver(([{ contentRect }]) => {
    clearTimeout(wait);
    wait = setTimeout(() => { if (box.isConnected) paint(contentRect.width); }, 120);
  }).observe(box);
  return box;
}

/** Makes `node` lean toward the pointer. Children read --mx and --my (-1..1) for parallax. */
export function tilt(node: HTMLElement, degrees = 9) {
  node.classList.add("lx-tilt");
  node.style.setProperty("--tilt", degrees + "deg");
  let frame = 0;
  node.addEventListener("pointermove", (e) => {
    if (still() || e.pointerType === "touch" || frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      const r = node.getBoundingClientRect();
      node.style.setProperty("--mx", (((e.clientX - r.left) / r.width) * 2 - 1).toFixed(3));
      node.style.setProperty("--my", (((e.clientY - r.top) / r.height) * 2 - 1).toFixed(3));
      node.classList.add("leaning");
    });
  });
  node.addEventListener("pointerleave", () => {
    cancelAnimationFrame(frame);
    frame = 0;
    node.classList.remove("leaning");
    node.style.setProperty("--mx", "0");
    node.style.setProperty("--my", "0");
  });
  return node;
}

/** Delegated hover, click and toggle sounds for everything interactive under `root`. */
export function sounds(root: HTMLElement, sound: Sound) {
  let over: Element | null = null;
  root.addEventListener("pointerover", (e) => {
    const hit = (e.target as Element).closest("button:not(:disabled), a, .lx-hoverable");
    if (hit === over) return;
    over = hit;
    if (hit && e.pointerType !== "touch") sound.sfx(hit.querySelector(".lx-card") ? "card.hover" : "ui.hover", { gain: 0.5 });
  });
  root.addEventListener("click", (e) => {
    const hit = (e.target as Element).closest<HTMLElement>("button:not(:disabled)");
    if (hit) sound.sfx(hit.dataset.sfx === "back" ? "ui.back" : hit.hasAttribute("aria-pressed") || hit.getAttribute("role") ? "ui.toggle" : "ui.click");
  });
}

/** A modal sheet on the top layer. The browser traps focus and restores it. */
export function modal(host: HTMLElement, cls: string, label: string, onclose?: () => void) {
  const node = el("dialog", "lx lx-modal " + cls);
  node.setAttribute("aria-label", label);
  node.addEventListener("click", (e) => { if (e.target === node && !node.dataset.sticky) node.close(); });
  node.addEventListener("cancel", (e) => { if (node.dataset.sticky) e.preventDefault(); });
  // Keys belong to the sheet while it is open, not to the table behind it.
  node.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && node.dataset.sticky) e.preventDefault();
    e.stopPropagation();
  });
  node.addEventListener("close", () => {
    // Some platforms close a dialog on a second Escape or a back gesture no matter what.
    if (node.dataset.sticky && !node.dataset.done && node.isConnected) return node.showModal();
    node.remove();
    onclose?.();
  });
  host.append(node);
  return node;
}

/** Closes a sheet, a sticky one too. */
export function dismiss(node: HTMLDialogElement | null) {
  if (!node) return;
  node.dataset.done = "true";
  if (node.open) node.close();
  else node.remove();
}

/** Segmented single choice with arrow-key support (a radio group). */
export function segmented<T>(
  label: string, items: { value: T; text: string; node?: Node }[], value: T, change: (value: T) => void, cls = "",
) {
  const group = el("div", "lx-segments " + cls);
  attrs(group, { role: "radiogroup", "aria-label": label });
  const buttons = items.map((item, i) => {
    const b = button("", () => { select(i); change(item.value); }, item.node, item.text);
    b.setAttribute("role", "radio");
    group.append(b);
    return b;
  });
  const select = (at: number) => buttons.forEach((b, i) => {
    b.setAttribute("aria-checked", String(i === at));
    b.tabIndex = i === at || (at < 0 && i === 0) ? 0 : -1;
  });
  group.addEventListener("keydown", (e) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    e.stopPropagation();
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const next = buttons[(at + step + buttons.length) % buttons.length];
    next.focus();
    next.click();
  });
  select(items.findIndex((item) => item.value === value));
  return group;
}

export function toggle(label: string, on: boolean, change: (on: boolean) => void, hint = "") {
  const b = button("lx-toggle", () => {
    on = !on;
    b.setAttribute("aria-checked", String(on));
    change(on);
  }, el("span", "text", el("b", "", label), hint && el("small", "", hint)), el("i", "lx-switch"));
  attrs(b, { role: "switch", "aria-checked": on });
  return b;
}

export function divider(text = "") {
  return el("div", "lx-divider", el("i"), text ? el("span", "", text) : icon("diamond"), el("i"));
}
