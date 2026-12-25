// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { drawGlyph } from "./glyphs";

const KEYWORDS = new RegExp("\\b(" + [
  "flying", "deathtouch", "lifelink", "indestructible", "hexproof", "shroud", "first strike", "double strike", "trample",
  "haste", "vigilance", "menace", "reach", "defender", "ward", "flash", "prowess", "enters", "tap",
].join("|") + ")\\b", "gi");

interface Run { text?: string; glyph?: string; bold: boolean; italic: boolean; width: number; space: number }
export interface TextStyle {
  family: string;
  color: string;
  strong: string;
  /** Weight of the running text. */
  weight?: number;
  strongWeight?: number;
  leading?: number;
}
interface Line { runs: Run[]; width: number; gap: number }

const fontOf = (s: TextStyle, size: number, bold: boolean, italic: boolean) =>
  `${italic ? "italic " : ""}${bold ? s.strongWeight ?? 600 : s.weight ?? 400} ${size}px ${s.family}`;

/** Splits rules text into words, glyphs and emphasis. The input is untrusted and only ever measured and drawn. */
function parse(text: string): { word: string; bold: boolean; italic: boolean; glue: boolean }[][] {
  return text.slice(0, 1600).split(/\n+/).filter((p) => p.trim()).map((paragraph) => {
    const strong: [number, number][] = [];
    for (const m of paragraph.matchAll(KEYWORDS)) strong.push([m.index, m.index + m[0].length]);
    const out: { word: string; bold: boolean; italic: boolean; glue: boolean }[] = [];
    let depth = 0, end = 0;
    for (const m of paragraph.matchAll(/\{[^{}\s]{1,6}\}|[^\s{]+|\{/g)) {
      const word = m[0], at = m.index;
      if (word[0] === "(") depth = 1;
      out.push({ word, bold: strong.some(([a, b]) => at >= a && at < b), italic: depth > 0, glue: at === end && at > 0 });
      if (word.includes(")")) depth = 0;
      end = at + word.length;
    }
    return out;
  });
}

function lay(ctx: CanvasRenderingContext2D, words: ReturnType<typeof parse>, style: TextStyle, size: number, widthAt: (y: number) => number, italic: boolean): Line[] {
  const lines: Line[] = [], tall = size * (style.leading ?? 1.2);
  let down = 0, width = widthAt(tall);
  words.forEach((paragraph, index) => {
    let line: Line = { runs: [], width: 0, gap: index ? size * 0.42 : 0 };
    for (const w of paragraph) {
      const glyph = /^\{[^{}]+\}$/.test(w.word) ? w.word : undefined;
      ctx.font = fontOf(style, size, w.bold, w.italic || italic);
      const own = glyph ? size * 0.94 : ctx.measureText(w.word).width;
      const space = line.runs.length === 0 ? 0 : w.glue ? size * (glyph ? 0.06 : 0) : ctx.measureText(" ").width;
      if (line.width + space + own > width && line.runs.length && !w.glue) {
        lines.push(line);
        down += tall + line.gap;
        width = widthAt(down + tall);
        line = { runs: [], width: 0, gap: 0 };
        line.runs.push({ text: glyph ? undefined : w.word, glyph, bold: w.bold, italic: w.italic || italic, width: own, space: 0 });
        line.width = own;
      } else {
        line.runs.push({ text: glyph ? undefined : w.word, glyph, bold: w.bold, italic: w.italic || italic, width: own, space });
        line.width += space + own;
      }
    }
    lines.push(line);
    down += tall + line.gap;
    width = widthAt(down + tall * 1.4);
  });
  return lines;
}

/**
 * Draws rules text and flavor centred in a box, at the largest size that fits. Flavor
 * is dropped when it would push the rules below a comfortable size. Lines that reach below
 * `notch.y` are only `notch.w` wide, so text flows around the plaque.
 */
export function drawRules(
  ctx: CanvasRenderingContext2D, rules: string, flavor: string | undefined, style: TextStyle,
  box: { x: number; y: number; w: number; h: number }, max: number, min: number, align: "center" | "left",
  rule: (y: number) => void, notch?: { w: number; y: number },
) {
  const body = parse(rules), quote = flavor ? parse(flavor) : [];
  const lead = style.leading ?? 1.2;
  let size = max, lines: Line[] = [], tail: Line[] = [], height = 0;
  // Whether every line has room at the height where it will be drawn.
  const settled = (small: number) => {
    if (!notch) return true;
    let y = box.y + Math.max(0, (box.h - height) / 2);
    const clear = (l: Line, s: number) => {
      const ok = l.width <= (y + l.gap + s * lead > notch.y ? notch.w : box.w) + 0.5;
      y += l.gap + s * lead;
      return ok;
    };
    const top = lines.every((l) => clear(l, size));
    if (tail.length && lines.length) y += size * 1.05;
    return top && tail.every((l) => clear(l, small));
  };
  for (let use = quote.length > 0; ; use = false) {
    let fits = 0;
    for (size = max; size >= min; size -= 1) {
      const small = Math.max(min, size * 0.86);
      // Where the block starts depends on its height, so settle in two passes.
      // Close to the plaque the passes can alternate between two answers. Then the one that has room counts.
      let good: [Line[], Line[], number] | null = null, ok = false;
      for (let pass = 0, top = 0; pass < 3; pass++, top = Math.max(0, (box.h - height) / 2)) {
        const widthAt = (from: number) => (y: number) => (notch && box.y + top + from + y > notch.y ? notch.w : box.w);
        lines = lay(ctx, body, style, size, widthAt(0), false);
        const above = lines.reduce((h, l) => h + size * lead + l.gap, 0) + (use && lines.length ? size * 1.05 : 0);
        tail = use ? lay(ctx, quote, style, small, widthAt(above), true) : [];
        height = above + tail.reduce((h, l) => h + small * lead + l.gap, 0);
        ok = settled(small);
        if (ok) good = [lines, tail, height];
      }
      if (!ok && good) [lines, tail, height] = good;
      if (height > box.h || (!good && size > min)) continue;
      // Give up a little size to avoid one word alone on the last line.
      const lone = [lines, tail].some((x) => x.length > 1 && x[x.length - 1].runs.length === 1 && !x[x.length - 1].gap);
      if (!lone || (fits ||= size) - size > 4) break;
    }
    if (!use || size >= Math.max(min, max * 0.7)) break;
  }
  size = Math.max(size, min);
  const small = Math.max(min, size * 0.86);
  let y = box.y + Math.max(0, (box.h - height) / 2);
  ctx.save();
  ctx.textBaseline = "alphabetic";
  ctx.textAlign = "left";
  const draw = (line: Line, s: number, color: string) => {
    y += line.gap;
    const room = notch && y + s * lead > notch.y ? notch.w : box.w;
    let x = align === "center" ? box.x + (room - line.width) / 2 : box.x;
    for (const r of line.runs) {
      x += r.space;
      if (r.glyph) drawGlyph(ctx, r.glyph, x + r.width / 2, y + s * lead * 0.5 + s * 0.02, s * 0.45);
      else {
        ctx.font = fontOf(style, s, r.bold, r.italic);
        ctx.fillStyle = r.bold ? style.strong : color;
        ctx.fillText(r.text!, x, y + s * (lead * 0.5 + 0.31));
      }
      x += r.width;
    }
    y += s * lead;
  };
  for (const l of lines) if (y < box.y + box.h) draw(l, size, style.color);
  if (tail.length) {
    if (lines.length) {
      rule(y + size * 0.52);
      y += size * 1.05;
    }
    ctx.globalAlpha *= 0.82;
    for (const l of tail) draw(l, small, style.color);
  }
  ctx.restore();
}

/** One line shrunk, then cut, to fit. Returns the size used. */
export function drawFit(ctx: CanvasRenderingContext2D, text: string, x: number, y: number, width: number, size: number, min: number, font: (px: number) => string, stroke?: number): number {
  let s = text.replace(/\s+/g, " ").slice(0, 120), px = size;
  ctx.font = font(px);
  const w = ctx.measureText(s).width;
  if (w > width) px = Math.max(min, (px * width) / w);
  ctx.font = font(px);
  while (s.length > 2 && ctx.measureText(s).width > width + 0.5) s = s.replace(/.…?$/u, "…");
  if (stroke) ctx.strokeText(s, x, y);
  ctx.fillText(s, x, y);
  return px;
}
