// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardFace, CardStyle, Rarity } from "../contracts";
import { BODY, TITLE, UI } from "./fonts";
import { drawGlyph, drawGlyphs, drawMark, SYMBOLS } from "./glyphs";
import { alpha, canvas, GLASS, hues, MANA, METAL, mix, seeded, type Hue } from "./palette";
import { drawFit, drawRules } from "./text";

/** All frame painting uses a 640 x 896 sheet and is scaled to the texture. */
export const W = 640, H = 896;
type Ctx = CanvasRenderingContext2D;

/**
 * The frame is painted twice from the same paths: `ink` per card (color and text), and once per
 * style and layout the relief channels that the shader lights: height, metal and frosted glass.
 */
interface Sheet { ink?: Ctx; height?: Ctx; metal?: Ctx; glass?: Ctx }
export type Layout = "unit" | "spell" | "land";
export const layoutOf = (f: CardFace): Layout =>
  f.types.includes("LAND") ? "land" : f.power !== null || f.toughness !== null || (f.loyalty ?? null) !== null ? "unit" : "spell";

export const RARITY: Record<Rarity, string> = { common: "#aeb8c4", uncommon: "#8fd0e8", rare: "#f3c65a", mythic: "#ff7a3c" };

/** Rounded rectangle with cut or ogee corners. */
/** The title line has room for the front of a card with two sides, or for the first half of a split one. */
const titleOf = (face: CardFace) => face.name.split(" // ")[0];

function plate(x: number, y: number, w: number, h: number, r: number, kind: "round" | "cut" | "ogee" = "round"): Path2D {
  const p = new Path2D();
  if (kind === "round") p.roundRect(x, y, w, h, r);
  else {
    p.moveTo(x + r, y);
    p.lineTo(x + w - r, y);
    if (kind === "cut") p.lineTo(x + w, y + r); else p.quadraticCurveTo(x + w - r, y + r, x + w, y + r);
    p.lineTo(x + w, y + h - r);
    if (kind === "cut") p.lineTo(x + w - r, y + h); else p.quadraticCurveTo(x + w - r, y + h - r, x + w - r, y + h);
    p.lineTo(x + r, y + h);
    if (kind === "cut") p.lineTo(x, y + h - r); else p.quadraticCurveTo(x + r, y + h - r, x, y + h - r);
    p.lineTo(x, y + r);
    if (kind === "cut") p.closePath(); else { p.quadraticCurveTo(x + r, y + r, x + r, y); p.closePath(); }
  }
  return p;
}
/** Horizontal blend of the card's colors. */
function band(ctx: Ctx, set: Hue[], table: Record<Hue, string>, x0 = 40, x1 = 600, shade?: (c: string) => string): CanvasGradient | string {
  const f = shade ?? ((c: string) => c);
  if (set.length === 1) return f(table[set[0]]);
  const g = ctx.createLinearGradient(x0, 0, x1, 0);
  set.forEach((h, i) => {
    const c = f(table[h]), n = set.length;
    g.addColorStop(Math.max(0, (i + 0.28) / n), c);
    g.addColorStop(Math.min(1, (i + 0.72) / n), c);
  });
  return g;
}
/** A raised metal line. */
function wire(s: Sheet, path: Path2D, width: number, color: string | CanvasGradient) {
  if (s.ink) {
    const c = s.ink;
    c.lineJoin = "round";
    c.strokeStyle = "rgba(0,0,0,.62)";
    c.lineWidth = width + 4.5;
    c.stroke(path);
    c.strokeStyle = color;
    c.lineWidth = width;
    c.stroke(path);
    c.strokeStyle = "rgba(255,250,235,.5)";
    c.lineWidth = Math.max(1, width * 0.24);
    c.stroke(path);
  }
  for (const [c, v] of [[s.height, "#fff"], [s.metal, "#fff"], [s.glass, "#000"]] as const) if (c) {
    c.lineJoin = "round";
    c.strokeStyle = v;
    c.lineWidth = width + (c === s.height ? 1 : 0);
    c.stroke(path);
  }
}
/** Smoked glass: tinted here, blurred by the shader. */
function pane(s: Sheet, path: Path2D, fill: string | CanvasGradient, amount = 1, raise = 0) {
  if (s.ink) { s.ink.fillStyle = fill; s.ink.fill(path, "evenodd"); }
  if (s.glass) { s.glass.fillStyle = `rgb(${amount * 255},0,0)`; s.glass.fill(path, "evenodd"); }
  if (s.height && raise) { s.height.fillStyle = `rgba(255,255,255,${raise})`; s.height.fill(path, "evenodd"); }
}
/** A faceted gem in the rarity color. */
function gemstone(s: Sheet, x: number, y: number, r: number, rarity: Rarity) {
  const color = RARITY[rarity];
  const p = new Path2D(`M${x} ${y - r}L${x + r} ${y}L${x} ${y + r}L${x - r} ${y}Z`);
  if (s.ink) {
    const c = s.ink, tri = (a: number[], fill: string) => {
      c.beginPath();
      c.moveTo(x + a[0] * r, y + a[1] * r);
      c.lineTo(x + a[2] * r, y + a[3] * r);
      c.lineTo(x + a[4] * r, y + a[5] * r);
      c.closePath();
      c.fillStyle = fill;
      c.fill();
    };
    c.save();
    c.shadowColor = rarity === "common" ? "rgba(0,0,0,.8)" : alpha(color, 0.9);
    c.shadowBlur = r * 0.9;
    c.fillStyle = color;
    c.fill(p);
    c.restore();
    tri([0, -1, 1, 0, 0, 0], mix(color, "#ffffff", 0.35));
    tri([0, -1, -1, 0, 0, 0], mix(color, "#ffffff", 0.72));
    tri([-1, 0, 0, 1, 0, 0], color);
    tri([1, 0, 0, 1, 0, 0], mix(color, "#120a14", 0.42));
    tri([0, -0.45, 0.45, 0, 0, 0.45], mix(color, "#ffffff", 0.25));
    tri([0, -0.45, -0.45, 0, 0, 0.45], mix(color, "#ffffff", 0.5));
  }
  wire(s, p, r * 0.2, "#e8dcc0");
}

/**
 * Cost gems from the left edge, because a fanned hand hides the right side of every card.
 * Returns where the name can start.
 */
function costLeft(c: Ctx, face: CardFace, left: number, y: number, r: number): number {
  const symbols = (face.cost.match(/\{[^{}\s]{1,6}\}/g) ?? []).slice(0, 9);
  const step = r * (symbols.length > 6 ? 1.75 : 2.16);
  symbols.forEach((s, i) => drawGlyph(c, s, left + r + i * step, y, r));
  return symbols.length ? left + r * 2 + (symbols.length - 1) * step + r * 0.62 : left;
}
/** Cost gems against the right edge. Returns where the name must end. */
function cost(c: Ctx, face: CardFace, right: number, y: number, r: number): number {
  const symbols = (face.cost.match(/\{[^{}\s]{1,6}\}/g) ?? []).slice(0, 9);
  const step = r * (symbols.length > 6 ? 1.75 : 2.16);
  symbols.forEach((s, i) => drawGlyph(c, s, right - r - (symbols.length - 1 - i) * step, y, r));
  return symbols.length ? right - r * 2 - (symbols.length - 1) * step - r * 0.6 : right;
}
export function statText(face: CardFace): string {
  if ((face.loyalty ?? null) !== null) return String(face.loyalty);
  return `${face.power ?? 0}/${face.toughness ?? 0}`;
}
export function statTone(now: number | null, base: number | null | undefined): "even" | "up" | "down" {
  if (now === null || base === null || base === undefined || now === base) return "even";
  return now > base ? "up" : "down";
}
const TONES = { even: "#fffaf0", up: "#93ffa6", down: "#ff8a74" };
/** Power / toughness with each number in its own tone, centred on (x, y). */
export function drawStats(
  c: Ctx, face: CardFace, x: number, y: number, size: number, width: number, damage = 0,
  tones: Record<"even" | "up" | "down", string> = TONES, outline = "rgba(0,0,0,.85)", family = TITLE,
) {
  const parts: [string, string][] = (face.loyalty ?? null) !== null ? [[String(face.loyalty), tones.even]] : [
    [String(face.power ?? 0), tones[statTone(face.power, face.basePower)]],
    ["/", tones.even],
    [String((face.toughness ?? 0) - damage), damage > 0 ? tones.down : tones[statTone(face.toughness, face.baseToughness)]],
  ];
  const font = (px: number) => `900 ${px}px ${family}`;
  const measure = (px: number) => parts.map(([t]) => { c.font = font(t === "/" ? px * 0.72 : px); return c.measureText(t).width; });
  let widths = measure(size), total = widths.reduce((a, b) => a + b, 0);
  if (total > width) { size *= width / total; widths = measure(size); total = widths.reduce((a, b) => a + b, 0); }
  c.save();
  c.textAlign = "left";
  c.textBaseline = "alphabetic";
  c.lineJoin = "round";
  c.font = font(size);
  const m = c.measureText("8"), base = y + (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2;
  let at = x - total / 2;
  parts.forEach(([t, fill], i) => {
    const slash = t === "/";
    c.font = font(slash ? size * 0.72 : size);
    c.globalAlpha = slash ? 0.75 : 1;
    if (outline) {
      c.strokeStyle = outline;
      c.lineWidth = size * 0.16;
      c.strokeText(t, at, base - (slash ? size * 0.04 : 0));
    }
    c.fillStyle = fill;
    c.fillText(t, at, base - (slash ? size * 0.04 : 0));
    at += widths[i];
  });
  c.restore();
}

const shadowed = (c: Ctx, blur: number, color = "rgba(0,0,0,.9)", y = 2) => {
  c.shadowColor = color;
  c.shadowBlur = blur;
  c.shadowOffsetY = y;
};
/** Path of the plaque that carries power and toughness: a shallow keystone shield. */
const shield = (x: number, y: number, w: number, h: number) =>
  new Path2D(`M${x + 14} ${y}H${x + w - 14}L${x + w} ${y + 14}V${y + h * 0.58}Q${x + w - 4} ${y + h * 0.86} ${x + w / 2} ${y + h}Q${x + 4} ${y + h * 0.86} ${x} ${y + h * 0.58}V${y + 14}Z`);

/* ------------------------------------------------------------- standard -- */

function standard(s: Sheet, face: CardFace, layout: Layout) {
  const set = hues(face), c = s.ink;
  const metal = c ? band(c, set, METAL) : "#fff";
  const land = layout === "land";
  const win = land ? plate(30, 96, 580, 690, 26, "ogee") : plate(30, 98, 580, 452, 26, "ogee");
  const frame = new Path2D();
  frame.rect(0, 0, W, H);
  frame.addPath(win);
  let tint: string | CanvasGradient = "#000";
  if (c) tint = band(c, set, GLASS, 40, 600, (x) => alpha(x, 0.8));
  pane(s, frame, tint, 1);
  if (c) {
    // Depth inside the glass: light at the top, weight at the bottom.
    const g = c.createLinearGradient(0, 0, 0, H);
    g.addColorStop(0, "rgba(255,255,255,.10)");
    g.addColorStop(0.14, "rgba(255,255,255,0)");
    g.addColorStop(0.62, "rgba(0,0,0,.12)");
    g.addColorStop(1, "rgba(0,0,0,.42)");
    c.fillStyle = g;
    c.fill(frame, "evenodd");
  }
  if (!land) {
    const box = plate(34, 606, 572, 256, 14);
    if (c) {
      const g = c.createLinearGradient(0, 606, 0, 862);
      g.addColorStop(0, "rgba(6,6,12,.62)");
      g.addColorStop(1, "rgba(6,6,12,.44)");
      c.fillStyle = g;
      c.fill(box);
      c.strokeStyle = band(c, set, METAL, 40, 600, (x) => alpha(x, 0.38));
      c.lineWidth = 1.6;
      c.stroke(box);
    }
  }
  wire(s, win, 5.5, metal);
  // Corner drops where the ogee turns.
  const top = 98, bottom = land ? 786 : 550;
  for (const x of [38, 602]) for (const y of land ? [bottom - 8] : [bottom - 8, top + 8]) {
    const drop = new Path2D(`M${x} ${y - 9}L${x + 9} ${y}L${x} ${y + 9}L${x - 9} ${y}Z`);
    if (c) { c.fillStyle = metal; c.fill(drop); }
    wire(s, drop, 2.4, metal);
  }
  const typeY = land ? 786 : 556;
  const typePlate = plate(22, typeY, 596, 48, 14, "cut");
  const titlePlate = plate(22, 26, 596, 68, 18, "cut");
  for (const p of [titlePlate, typePlate]) {
    if (c) {
      const g = c.createLinearGradient(0, p === titlePlate ? 26 : typeY, 0, p === titlePlate ? 94 : typeY + 48);
      g.addColorStop(0, "rgba(22,22,32,.9)");
      g.addColorStop(0.5, "rgba(9,9,15,.93)");
      g.addColorStop(1, "rgba(4,4,8,.95)");
      c.fillStyle = g;
      c.fill(p);
      c.save();
      c.clip(p);
      c.fillStyle = band(c, set, METAL, 40, 600, (x) => alpha(x, 0.2));
      c.fillRect(0, 0, W, H);
      c.restore();
    }
    pane({ glass: s.glass, height: s.height }, p, "", 1, 0.45);
    wire(s, p, 3.8, metal);
  }
  if (c) {
    const left = costLeft(c, face, 38, 60, 21.5);
    c.save();
    c.textBaseline = "alphabetic";
    shadowed(c, 5);
    c.fillStyle = "#fff6e2";
    drawFit(c, titleOf(face), Math.max(left, 44), 73, 598 - Math.max(left, 44), 37, 18, (px) => `700 ${px}px ${TITLE}`);
    c.fillStyle = "#efe6d2";
    drawFit(c, face.typeLine, 44, typeY + 33, 490, 26, 15, (px) => `600 ${px}px ${BODY}`);
    c.restore();
    if (!land) drawRules(c, face.text, face.flavor, { family: BODY, color: "#f7f1e4", strong: mix(METAL[set[0]], "#ffffff", 0.35) },
      { x: 58, y: 616, w: 524, h: 236 }, 38, 17, "center", (y) => ornament(c, y, metal), layout === "unit" ? { w: 372, y: 800 } : undefined);
  }
  gemstone(s, 590, typeY + 24, 14, face.rarity);
  if (land) {
    const set0 = set[0];
    if (c) {
      c.save();
      shadowed(c, 26, alpha(MANA[set0], 0.9), 0);
      drawGlyphs(c, face.landColors ?? [], 320, 858, 20);
      c.restore();
    }
  }
  if (layout === "unit") plaque(s, face, 440, 806, 178, 76, metal, set);
}
function ornament(c: Ctx, y: number, color: string | CanvasGradient) {
  c.save();
  const g = c.createLinearGradient(140, 0, 500, 0);
  g.addColorStop(0, "rgba(255,240,210,0)");
  g.addColorStop(0.5, "rgba(255,240,210,.75)");
  g.addColorStop(1, "rgba(255,240,210,0)");
  c.fillStyle = g;
  c.fillRect(140, y - 0.8, 360, 1.6);
  c.fillStyle = color;
  c.beginPath();
  c.moveTo(320, y - 6); c.lineTo(328, y); c.lineTo(320, y + 6); c.lineTo(312, y);
  c.fill();
  c.restore();
}
function plaque(s: Sheet, face: CardFace, x: number, y: number, w: number, h: number, metal: string | CanvasGradient, set: Hue[]) {
  const p = shield(x, y, w, h), c = s.ink;
  if (c) {
    c.save();
    shadowed(c, 14, "rgba(0,0,0,.95)", 4);
    const g = c.createLinearGradient(0, y, 0, y + h);
    g.addColorStop(0, mix(GLASS[set[0]], "#1c1c26", 0.35));
    g.addColorStop(1, mix(GLASS[set[set.length - 1]], "#040408", 0.75));
    c.fillStyle = g;
    c.fill(p);
    c.restore();
  }
  pane({ glass: s.glass, height: s.height }, p, "", 0, 0.7);
  wire(s, p, 5, metal);
  if (c) drawStats(c, face, x + w / 2, y + h * 0.46, h * 0.74, w - 34);
}

/* ----------------------------------------------------------- borderless -- */

function borderless(s: Sheet, face: CardFace, layout: Layout) {
  const set = hues(face), c = s.ink;
  const light = c ? band(c, set, METAL, 40, 600, (x) => mix(x, "#ffffff", 0.35)) : "#fff";
  // Two hairlines that never close: the picture is the frame.
  const y = layout === "land" ? 780 : 560;
  if (c) {
    let g = c.createLinearGradient(0, 0, 0, 170);
    g.addColorStop(0, "rgba(4,5,10,.72)");
    g.addColorStop(1, "rgba(4,5,10,0)");
    c.fillStyle = g;
    c.fillRect(0, 0, W, 170);
    g = c.createLinearGradient(0, y - 130, 0, H);
    g.addColorStop(0, "rgba(4,5,10,0)");
    g.addColorStop(0.32, "rgba(4,5,10,.52)");
    g.addColorStop(1, "rgba(4,5,10,.82)");
    c.fillStyle = g;
    c.fillRect(0, y - 130, W, H);
  }
  if (s.glass) {
    const g = s.glass.createLinearGradient(0, y - 40, 0, y + 110);
    g.addColorStop(0, "#000");
    g.addColorStop(1, "#f00");
    s.glass.fillStyle = g;
    s.glass.fillRect(0, y - 40, W, H);
  }
  const line = (y: number) => {
    const p = new Path2D(`M36 ${y}H292L304 ${y - 7}L320 ${y + 7}L336 ${y - 7}L348 ${y}H604`);
    wire(s, p, 2.6, light);
  };
  line(98);
  line(y + 50);
  if (c) {
    const left = costLeft(c, face, 34, 60, 22);
    c.save();
    shadowed(c, 9);
    c.fillStyle = "#ffffff";
    drawFit(c, titleOf(face), left, 76, 606 - left, 44, 20, (px) => `700 ${px}px ${TITLE}`);
    c.fillStyle = "#f3ecdd";
    drawFit(c, face.typeLine, 36, y + 34, layout === "land" ? 550 - (face.landColors?.length ?? 0) * 48 : 520, 27, 15, (px) => `600 ${px}px ${BODY}`);
    if (layout !== "land") drawRules(c, face.text, face.flavor, { family: BODY, color: "#ffffff", strong: mix(METAL[set[0]], "#ffffff", 0.45), weight: 600 },
      { x: 44, y: y + 68, w: 552, h: 240 }, 38, 18, "center", (y) => ornament(c, y, light), layout === "unit" ? { w: 380, y: 796 } : undefined);
    c.restore();
    if (layout === "land") drawGlyphs(c, face.landColors ?? [], 578, y + 24, 22, "right");
    if (layout === "unit") {
      c.save();
      shadowed(c, 20, "rgba(0,0,0,1)", 3);
      drawStats(c, face, 532, 832, 74, 170);
      c.restore();
    }
  }
  if (layout !== "land") gemstone(s, 592, y + 25, 13, face.rarity);
}

/* ---------------------------------------------------------------- comic -- */

function comic(s: Sheet, face: CardFace, layout: Layout) {
  const set = hues(face), c = s.ink, random = seeded(face.id + face.name);
  const land = layout === "land";
  const main = land ? "M26 92L614 74L612 868L30 862Z" : layout === "unit" ? "M26 92L614 74L612 566L30 600Z" : "M26 92L614 74L612 584L30 560Z";
  const win = new Path2D(main);
  if (c) {
    const paper = new Path2D();
    paper.rect(0, 0, W, H);
    paper.addPath(win);
    c.fillStyle = "#f6efdc";
    c.fill(paper, "evenodd");
    // Printed dots fall away from the corner in the card's color.
    c.save();
    c.clip(paper, "evenodd");
    for (let y = 0; y < H; y += 13) for (let x = (y / 13) % 2 ? 6.5 : 0; x < W; x += 13) {
      const k = Math.max(0, 1 - Math.hypot(W - x, H - y) / 760) ** 1.2 * 7.4 + Math.max(0, 1 - Math.hypot(x, y) / 420) * 5;
      if (k < 0.7) continue;
      c.fillStyle = MANA[set[x > W / 2 ? set.length - 1 : 0]];
      c.beginPath();
      c.arc(x, y, k, 0, 7);
      c.fill();
    }
    c.restore();
    c.lineJoin = "miter";
    c.strokeStyle = "#120d14";
    c.lineWidth = 10;
    c.stroke(win);
  }
  if (s.height) { s.height.strokeStyle = "#fff"; s.height.lineWidth = 8; s.height.stroke(win); }
  if (!c) return;
  const box = (d: string, fill: string | CanvasGradient, drop = 8) => {
    const p = new Path2D(d);
    c.save();
    c.translate(drop, drop);
    c.fillStyle = "#120d14";
    c.fill(p);
    c.restore();
    c.fillStyle = fill;
    c.fill(p);
    c.lineJoin = "miter";
    c.strokeStyle = "#120d14";
    c.lineWidth = 6;
    c.stroke(p);
  };
  const loud = band(c, set, MANA, 40, 600, (x) => mix(x, "#ffffff", 0.12));
  const type = land ? 796 : 566;
  box("M16 24L622 16L614 94L24 100Z", loud);
  if (!land) box(`M40 ${type + 66}L604 ${type + 58}L600 866L36 860Z`, "#fffdf4");
  box(`M22 ${type + 6}L${land ? 520 : 470} ${type - 4}L${land ? 508 : 458} ${type + 48}L28 ${type + 54}Z`, "#ffe36e", 6);
  const left = costLeft(c, face, 32, 58, 23);
  c.save();
  c.lineJoin = "round";
  c.strokeStyle = "#120d14";
  c.lineWidth = 9;
  c.translate(Math.max(left, 38), 76);
  c.transform(1, -0.012, -0.14, 1, 0, 0);
  c.fillStyle = "#fffdf4";
  drawFit(c, titleOf(face).toUpperCase(), 6, 0, 592 - Math.max(left, 38), 42, 17, (px) => `800 ${px}px ${UI}`, 1);
  c.restore();
  c.save();
  c.translate(42, type + 38);
  c.transform(1, -0.02, -0.12, 1, 0, 0);
  c.fillStyle = "#120d14";
  drawFit(c, face.typeLine.toUpperCase(), 0, 0, land ? 440 : 392, 24, 12, (px) => `800 ${px}px ${UI}`);
  c.restore();
  if (!land) drawRules(c, face.text, face.flavor, { family: UI, color: "#17111a", strong: mix(MANA[set[0]], "#1a0f1c", set[0] === "C" || set[0] === "W" ? 0.72 : 0.5), weight: 600, strongWeight: 800, leading: 1.26 },
    { x: 60, y: type + 74, w: 520, h: 216 }, 33, 15, "center", (y) => {
      c.fillStyle = "#120d14";
      for (let i = -3; i <= 3; i++) { c.beginPath(); c.arc(320 + i * 15, y, 2.6, 0, 7); c.fill(); }
    }, layout === "unit" ? { w: 378, y: 752 } : undefined);
  // Rarity is a printer's star.
  const star = (x: number, y: number, r: number, n: number, inner: number, wobble = 0) => {
    let d = "";
    for (let i = 0; i < n * 2; i++) {
      const a = (i * Math.PI) / n - Math.PI / 2, q = (i % 2 ? inner : 1 + (random() - 0.5) * wobble) * r;
      d += `${i ? "L" : "M"}${x + Math.cos(a) * q * 1.18} ${y + Math.sin(a) * q}`;
    }
    return d + "Z";
  };
  box(star(land ? 560 : 556, type + 22, 21, 5, 0.46), RARITY[face.rarity], 4);
  if (land) drawGlyphs(c, face.landColors ?? [], 90, 158, 34, "left");
  if (layout === "unit") {
    box(star(524, 822, 78, 13, 0.76, 0.24), loud, 7);
    drawStats(c, face, 524, 822, 68, 150, 0, { even: "#fffdf4", up: "#b8ffb0", down: "#ff9a86" }, "#120d14", UI);
  }
}

/* ---------------------------------------------------------------- glass -- */

function glass(s: Sheet, face: CardFace, layout: Layout) {
  const set = hues(face), c = s.ink, land = layout === "land";
  const lead = "#4a4a55";
  // A lancet arch with a rose on each side, all in lead.
  const foot = land ? 784 : 566;
  const arch = new Path2D(`M34 ${foot}V270C34 150 150 76 320 40C490 76 606 150 606 270V${foot}Z`);
  const outside = new Path2D();
  outside.rect(0, 0, W, H);
  outside.addPath(arch);
  if (c) {
    c.fillStyle = band(c, set, GLASS, 40, 600, (x) => alpha(mix(x, "#15131d", 0.25), 0.72));
    c.fill(outside, "evenodd");
  }
  if (s.glass) { s.glass.fillStyle = "#900"; s.glass.fill(outside, "evenodd"); }
  const leadLine = (d: string | Path2D, w: number) => {
    const p = typeof d === "string" ? new Path2D(d) : d;
    if (c) {
      c.lineJoin = c.lineCap = "round";
      c.strokeStyle = "#08080c";
      c.lineWidth = w + 5;
      c.stroke(p);
      c.strokeStyle = lead;
      c.lineWidth = w;
      c.stroke(p);
      c.strokeStyle = "rgba(205,212,232,.42)";
      c.lineWidth = w * 0.26;
      c.stroke(p);
    }
    for (const [x, v] of [[s.height, "#fff"], [s.metal, "#999"], [s.glass, "#000"]] as const) if (x) {
      x.lineJoin = x.lineCap = "round";
      x.strokeStyle = v;
      x.lineWidth = w + 2;
      x.stroke(p);
    }
  };
  for (const [x, m] of [[84, 1], [556, -1]] as const) {
    if (c) {
      const g = c.createRadialGradient(x, 150, 4, x, 150, 46);
      const hue = MANA[set[m > 0 ? 0 : set.length - 1]];
      g.addColorStop(0, mix(hue, "#ffffff", 0.6));
      g.addColorStop(1, alpha(hue, 0.65));
      c.fillStyle = g;
      c.beginPath();
      c.arc(x, 150, 44, 0, 7);
      c.fill();
    }
    for (let i = 0; i < 6; i++) {
      const a = (i * Math.PI) / 3;
      leadLine(`M${x + Math.cos(a) * 14} ${150 + Math.sin(a) * 14}L${x + Math.cos(a) * 44} ${150 + Math.sin(a) * 44}`, 3.4);
    }
    leadLine(`M${x + 14} 150a14 14 0 1 1 -28 0a14 14 0 1 1 28 0Z`, 3.4);
    leadLine(`M${x + 44} 150a44 44 0 1 1 -88 0a44 44 0 1 1 88 0Z`, 5);
  }
  leadLine(arch, 9);
  if (!land) {
    const box = plate(34, 622, 572, 242, 8);
    if (c) {
      const g = c.createLinearGradient(0, 622, 0, 864);
      g.addColorStop(0, "#f7eed6");
      g.addColorStop(1, "#dccba6");
      c.fillStyle = g;
      c.fill(box);
      // Thin joints keep the text pane part of the window.
      c.save();
      c.clip(box);
      c.strokeStyle = "rgba(70,60,60,.26)";
      c.lineWidth = 2;
      c.stroke(new Path2D("M34 690L120 622M34 800L100 864M606 690L520 622M606 760L560 864"));
      c.restore();
    }
    if (s.glass) { s.glass.fillStyle = "#000"; s.glass.fill(box); }
    leadLine(box, 6);
  }
  const strip = (y: number, h: number) => {
    const p = plate(20, y, 600, h, h / 2);
    if (c) {
      const g = c.createLinearGradient(0, y, 0, y + h);
      g.addColorStop(0, "#1f1c2a");
      g.addColorStop(1, "#0c0a12");
      c.fillStyle = g;
      c.fill(p);
    }
    leadLine(p, 5);
  };
  strip(26, 66);
  strip(foot, 48);
  if (c) {
    const left = costLeft(c, face, 32, 59, 21);
    c.save();
    shadowed(c, 6, alpha(MANA[set[0]], 0.8), 0);
    c.fillStyle = "#fff3d2";
    drawFit(c, titleOf(face), Math.max(left, 48), 72, 594 - Math.max(left, 48), 37, 18, (px) => `700 ${px}px ${TITLE}`);
    c.restore();
    c.fillStyle = "#e9dfc8";
    drawFit(c, face.typeLine, 48, foot + 33, 480, 25, 14, (px) => `600 ${px}px ${BODY}`);
    if (!land) drawRules(c, face.text, face.flavor, { family: BODY, color: "#241a20", strong: mix(MANA[set[0]], "#1c0c18", set[0] === "C" || set[0] === "W" ? 0.76 : 0.62), weight: 600 },
      { x: 58, y: 630, w: 524, h: 226 }, 38, 17, "center", (y) => ornament(c, y, "#4a3b45"), layout === "unit" ? { w: 372, y: 796 } : undefined);
    else drawGlyphs(c, face.landColors ?? [], 320, 857, 19);
  }
  gemstone(s, 588, foot + 24, 13, face.rarity);
  if (layout === "unit") plaque(s, face, 440, 802, 178, 80, lead, set);
}

/* ---------------------------------------------------------------- retro -- */

const PAPER: Record<Hue, [string, string]> = {
  W: ["#efe2bf", "#a08a5a"], U: ["#a9c4cf", "#35617e"], B: ["#a89aa6", "#3f3344"], R: ["#dfa988", "#8c3a24"],
  G: ["#b5c49a", "#48663a"], C: ["#cfc8bb", "#6b655c"], M: ["#e3c98d", "#8a6a2c"],
};
function retro(s: Sheet, face: CardFace, layout: Layout) {
  const set = hues(face), c = s.ink, land = layout === "land";
  const win = new Path2D();
  const wy = 108, wh = land ? 640 : 436;
  win.rect(62, wy, 516, wh);
  if (c) {
    const random = seeded("paper" + face.id), sheet = new Path2D();
    sheet.rect(0, 0, W, H);
    sheet.addPath(win);
    c.save();
    c.clip(sheet, "evenodd");
    c.fillStyle = band(c, set, { ...MANA, ...Object.fromEntries(Object.entries(PAPER).map(([k, v]) => [k, v[0]])) } as Record<Hue, string>);
    c.fillRect(0, 0, W, H);
    // Mottling, fibres and foxing.
    for (let i = 0; i < 170; i++) {
      const x = random() * W, y = random() * H, r = 14 + random() * 90;
      const g = c.createRadialGradient(x, y, 0, x, y, r);
      g.addColorStop(0, random() < 0.5 ? "rgba(255,248,225,.13)" : "rgba(70,40,20,.10)");
      g.addColorStop(1, "rgba(120,80,40,0)");
      c.fillStyle = g;
      c.fillRect(x - r, y - r, r * 2, r * 2);
    }
    c.lineWidth = 0.8;
    for (let i = 0; i < 900; i++) {
      const x = random() * W, y = random() * H, a = random() * 6.3, l = 3 + random() * 11;
      c.strokeStyle = random() < 0.5 ? "rgba(255,250,235,.24)" : "rgba(60,36,18,.17)";
      c.beginPath();
      c.moveTo(x, y);
      c.quadraticCurveTo(x + Math.cos(a) * l * 0.5 + 2, y + Math.sin(a) * l * 0.5, x + Math.cos(a) * l, y + Math.sin(a) * l);
      c.stroke();
    }
    const edge = c.createLinearGradient(0, 0, 0, H);
    edge.addColorStop(0, "rgba(255,250,230,.22)");
    edge.addColorStop(1, "rgba(50,26,10,.30)");
    c.fillStyle = edge;
    c.fillRect(0, 0, W, H);
    c.restore();
  }
  const dark = PAPER[set[0]][1], ink = mix(dark, "#140a06", 0.72);
  const rule = (x: number, y: number, w: number, h: number, line: number, color: string) => {
    if (c) { c.strokeStyle = color; c.lineWidth = line; c.strokeRect(x, y, w, h); }
    if (s.height) { s.height.strokeStyle = "#ccc"; s.height.lineWidth = line; s.height.strokeRect(x, y, w, h); }
  };
  if (s.height) { s.height.fillStyle = "rgba(255,255,255,.35)"; s.height.fillRect(0, 0, W, H); s.height.fillStyle = "#000"; s.height.fill(win); }
  rule(57, wy - 5, 526, wh + 10, 7, ink);
  rule(49, wy - 13, 542, wh + 26, 2, alpha(ink, 0.7));
  rule(26, 26, 588, 844, 2.4, alpha(ink, 0.65));
  if (!c) return;
  // Engraved corner fans.
  c.strokeStyle = alpha(ink, 0.6);
  c.lineWidth = 1.7;
  for (const [x, y, a] of [[26, 26, 0], [614, 26, 1], [614, 870, 2], [26, 870, 3]]) for (let r = 7; r <= 28; r += 7) {
    c.beginPath();
    c.arc(x, y, r, (a * Math.PI) / 2, ((a + 1) * Math.PI) / 2);
    c.stroke();
  }
  const right = cost(c, face, 588, 65, 19.5);
  c.fillStyle = ink;
  drawFit(c, titleOf(face), 54, 78, right - 60, 38, 20, (px) => `600 ${px}px ${BODY}`);
  const type = wy + wh + 48;
  drawFit(c, face.typeLine, 60, type, 440, 28, 15, (px) => `600 ${px}px ${BODY}`);
  const gem = new Path2D(`M566 ${type - 20}l11 11l-11 11l-11 -11Z`);
  c.fillStyle = mix(RARITY[face.rarity], "#3a2010", face.rarity === "common" ? 0.65 : 0.12);
  c.fill(gem);
  c.strokeStyle = ink;
  c.lineWidth = 2.4;
  c.stroke(gem);
  if (land) {
    c.globalAlpha = 0.85;
    const made = face.landColors ?? [];
    made.forEach((m, i) => drawMark(c, SYMBOLS[m], 320 + (i - (made.length - 1) / 2) * 62, 836, 26, ink));
    c.globalAlpha = 1;
    return;
  }
  const box = { x: 62, y: type + 18, w: 516, h: 852 - type - 18 };
  c.fillStyle = "rgba(255,250,232,.5)";
  c.fillRect(box.x, box.y, box.w, box.h);
  rule(box.x, box.y, box.w, box.h, 2.6, alpha(ink, 0.85));
  drawRules(c, face.text, face.flavor, { family: BODY, color: "#1d120b", strong: mix(dark, "#200a04", 0.45), leading: 1.16 },
    { x: 80, y: box.y + 8, w: 480, h: box.h - 16 }, 36, 16, "left", (y) => {
      c.fillStyle = alpha(ink, 0.5);
      c.fillRect(80, y, 480, 1.4);
    }, layout === "unit" ? { w: 350, y: 806 } : undefined);
  if (layout === "unit") {
    c.fillStyle = PAPER[set[set.length - 1]][0];
    c.fillRect(440, 812, 154, 62);
    c.fillStyle = "rgba(255,248,226,.45)";
    c.fillRect(440, 812, 154, 62);
    rule(440, 812, 154, 62, 5, ink);
    rule(447, 819, 140, 48, 1.4, alpha(ink, 0.6));
    drawStats(c, face, 517, 843, 52, 128, 0, { even: ink, up: "#1f6a2c", down: "#a3220f" }, "", BODY);
  }
}

const PAINT: Record<CardStyle, (s: Sheet, f: CardFace, l: Layout) => void> = { standard, borderless, comic, glass, retro };

/** The color and text layer of the full card. */
export function paintInk(face: CardFace, width: number): HTMLCanvasElement {
  const [c, ctx] = canvas(width, width * 1.4);
  ctx.scale(width / W, width / W);
  const layout = layoutOf(face);
  (PAINT[face.style] ?? standard)({ ink: ctx }, face, layout);
  if (layout !== "land" && !face.text.trim() && !face.flavor) {
    // Nothing to read: the card's own symbol, pressed into the empty panel.
    const set = hues(face), dark = face.style === "standard" || face.style === "borderless";
    set.forEach((h, i) => {
      const x = 320 + (i - (set.length - 1) / 2) * 130;
      ctx.globalAlpha = dark ? 0.2 : 0.16;
      drawMark(ctx, SYMBOLS[h] ?? SYMBOLS.C, x, 722, 62, dark ? METAL[h] : "#2a1c18");
      ctx.globalAlpha = 1;
    });
  }
  return c;
}

/** RG normal, B metal, A frosted glass, for one style and layout. Row 0 is the bottom. */
export function paintRelief(style: CardStyle, layout: Layout): { data: Uint8Array<ArrayBuffer>; width: number; height: number } {
  const make = () => {
    const [, ctx] = canvas(W, H, true);
    ctx.fillStyle = "#000";
    ctx.fillRect(0, 0, W, H);
    return ctx;
  };
  const sheet = { height: make(), metal: make(), glass: make() };
  const blank: CardFace = {
    id: "", name: "", cost: "", colors: [], types: [], typeLine: "", text: "", power: 0, toughness: 0, rarity: "common", art: "", style, foil: false,
  };
  (PAINT[style] ?? standard)(sheet, blank, layout);
  const soft = make();
  soft.filter = "blur(1.6px)";
  soft.drawImage(sheet.height.canvas, 0, 0);
  const h = soft.getImageData(0, 0, W, H).data, m = sheet.metal.getImageData(0, 0, W, H).data, g = sheet.glass.getImageData(0, 0, W, H).data;
  const data = new Uint8Array(W * H * 4);
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
    const at = (y * W + x) * 4, out = ((H - 1 - y) * W + x) * 4;
    const l = h[(y * W + Math.max(0, x - 1)) * 4], r = h[(y * W + Math.min(W - 1, x + 1)) * 4];
    const u = h[(Math.max(0, y - 1) * W + x) * 4], d = h[(Math.min(H - 1, y + 1) * W + x) * 4];
    data[out] = Math.max(0, Math.min(255, 128 + (l - r) * 0.8));
    data[out + 1] = Math.max(0, Math.min(255, 128 + (d - u) * 0.8));
    data[out + 2] = m[at];
    data[out + 3] = g[at];
  }
  return { data, width: W, height: H };
}
