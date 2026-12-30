// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardFace, ManaColor } from "../contracts";

export type Hue = ManaColor | "C" | "M";
export type Rgb = [number, number, number];

/** Fixed mana hues (DESIGN.md) as CSS colors. */
export const MANA: Record<Hue, string> = {
  W: "#f6e3a8", U: "#4da3ff", B: "#a06cd5", R: "#ff6a3d", G: "#5fce6b", C: "#c9d2dc", M: "#e2b65b",
};
/** Metal of the frame: the hue as an alloy. */
export const METAL: Record<Hue, string> = {
  W: "#f0dcae", U: "#6fa9e6", B: "#a98bcb", R: "#ea8258", G: "#7fc07a", C: "#c3ccd8", M: "#ecc370",
};
/** Tint of the smoked glass. */
export const GLASS: Record<Hue, string> = {
  W: "#5c4d2c", U: "#0f3566", B: "#2c1746", R: "#64200f", G: "#143f22", C: "#2b333e", M: "#4d3a14",
};
export const ORDER: ManaColor[] = ["W", "U", "B", "R", "G"];

export function rgb(hex: string): Rgb {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}
export function mix(a: string, b: string, k: number): string {
  const x = rgb(a), y = rgb(b);
  return "#" + x.map((v, i) => Math.round(v + (y[i] - v) * k).toString(16).padStart(2, "0")).join("");
}
export function alpha(hex: string, a: number): string {
  const [r, g, b] = rgb(hex);
  return `rgba(${r},${g},${b},${a})`;
}

/** Colors that identify a card, in a fixed order. Never empty. A land takes the colors of its mana: up to three, then gold. */
export function hues(face: CardFace): Hue[] {
  const own = face.colors.length > 0, from: readonly string[] = own ? face.colors : face.landColors ?? [];
  const out = ORDER.filter((c) => from.includes(c));
  if (!own && out.length > 3) return ["M"];
  return out.length ? out : ["C"];
}

/** Small seeded generator, so every painting is the same every time. */
export function seeded(text: string): () => number {
  let h = 1779033703 ^ text.length;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 3432918353), (h = (h << 13) | (h >>> 19));
  return () => {
    h = Math.imul(h ^ (h >>> 16), 2246822507);
    h = Math.imul(h ^ (h >>> 13), 3266489909);
    return ((h ^= h >>> 16) >>> 0) / 4294967296;
  };
}

export function canvas(width: number, height: number, read = false): [HTMLCanvasElement, CanvasRenderingContext2D] {
  const c = document.createElement("canvas");
  c.width = Math.round(width);
  c.height = Math.round(height);
  return [c, c.getContext("2d", { willReadFrequently: read })!];
}
