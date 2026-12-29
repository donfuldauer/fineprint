// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { MANA, mix } from "./palette";
import { UI } from "./fonts";

// Lumen's own symbols, drawn in a 100 x 100 box. Holes use the even-odd rule.
function burst(): string {
  let d = "M50 34A16 16 0 1 1 49.99 34Z";
  for (let i = 0; i < 12; i++) {
    const a = (i * Math.PI) / 6, long = i % 2 ? 33 : 45, w = i % 2 ? 0.1 : 0.17;
    const at = (r: number, t: number) => `${(50 + Math.sin(t) * r).toFixed(2)} ${(50 - Math.cos(t) * r).toFixed(2)}`;
    d += `M${at(21, a - w * 1.6)}L${at(long, a)}L${at(21, a + w * 1.6)}Z`;
  }
  return d;
}
export const SYMBOLS: Record<string, string> = {
  W: burst(),
  U: "M7 56C20 55 24 20 55 17C78 15 93 31 92 48C91 61 78 68 68 61C76 59 78 50 71 44C58 34 45 48 43 60C56 68 78 70 93 62C88 73 74 79 58 77C36 75 26 66 7 56ZM10 72C28 86 60 95 90 78C78 95 34 99 10 72Z",
  B: "M58 9A41 41 0 1 0 91 66A33 33 0 1 1 58 9ZM72 22L76 34L88 38L76 42L72 54L68 42L56 38L68 34Z",
  R: "M55 5C57 25 82 36 82 63C82 82 68 95 50 95C32 95 18 82 18 64C18 48 28 42 31 27C39 32 42 39 42 47C51 39 57 23 55 5ZM50 87C60 87 66 80 66 71C66 62 58 57 55 47C51 59 35 61 35 73C35 81 41 87 50 87Z",
  G: "M89 9C93 56 75 88 42 87C36 87 31 85 28 82L16 95L8 88L21 74C9 42 40 13 89 9ZM74 25C54 37 39 53 30 72L34 76C46 58 58 43 76 29Z",
  C: "M50 6L86 50L50 94L14 50ZM50 21L27 50L50 50ZM55 55L55 78L73 55Z",
  // Tap: a card lying on its side below the arc it turned through.
  T: "M17 60H69V92H17ZM25 68V84H61V68ZM24 50C26 27 43 12 64 14L62 4L92 22L70 45L67 33C52 32 42 38 39 50Z",
};
/** Keyword marks, same box. */
export const MARKS: Record<string, string> = {
  FLYING: "M8 66C16 34 46 14 92 12C82 24 74 30 62 33C72 34 78 34 84 32C76 46 64 52 50 52C58 56 64 56 70 55C58 70 38 72 26 68C20 74 16 82 14 90C6 84 5 76 8 66Z",
  DEATHTOUCH: "M50 6C62 28 78 44 78 62C78 80 66 93 50 93C34 93 22 80 22 62C22 44 38 28 50 6ZM38 54A7 7 0 1 0 38.01 54ZM62 54A7 7 0 1 0 62.01 54ZM44 76H56V82H44Z",
  LIFELINK: "M50 90C20 68 8 52 8 34C8 20 18 12 29 12C39 12 46 18 50 27C54 18 61 12 71 12C82 12 92 20 92 34C92 52 80 68 50 90ZM45 32V43H34V53H45V66H55V53H66V43H55V32Z",
  INDESTRUCTIBLE: "M50 5L89 27V73L50 95L11 73V27ZM50 20L25 34V66L50 80L75 66V34Z",
  HEXPROOF: "M50 6L88 20V48C88 70 72 86 50 95C28 86 12 70 12 48V20ZM50 22L27 31V48C27 62 36 72 50 79Z",
  SHROUD: "M50 6C74 10 86 34 88 90C76 84 68 84 62 92C56 84 44 84 38 92C32 84 24 84 12 90C14 34 26 10 50 6ZM50 28C40 28 35 38 35 50C44 56 56 56 65 50C65 38 60 28 50 28Z",
  FIRST_STRIKE: "M90 8L84 38L44 74L52 82L44 90L31 77L16 93L7 84L23 69L10 56L18 48L26 56L62 14Z",
  DOUBLE_STRIKE: "M94 6L88 34L62 57L43 38L66 12ZM6 6L34 12L88 66L94 60L98 70L88 80L98 90L90 98L80 88L70 98L60 94L66 88L12 34ZM34 58L42 66L34 74L40 82L34 88L24 80L10 96L4 90L18 76L10 66L16 60L24 66Z",
  TRAMPLE: "M20 8H44L48 44L60 50L56 60L92 66V84L80 92H12L10 78L24 60L16 48L24 42Z",
  HASTE: "M58 4L16 56H44L34 96L84 38H54L70 4Z",
  VIGILANCE: "M4 50C18 26 34 18 50 18C66 18 82 26 96 50C82 74 66 82 50 82C34 82 18 74 4 50ZM50 30A20 20 0 1 0 50.01 30ZM50 40A10 10 0 1 1 49.99 40Z",
  MENACE: "M10 8C8 36 22 46 36 48C42 46 58 46 64 48C78 46 92 36 90 8C80 24 70 26 62 28C54 24 46 24 38 28C30 26 20 24 10 8ZM28 56C34 84 44 92 50 94C56 92 66 84 72 56C62 58 56 62 50 70C44 62 38 58 28 56Z",
  REACH: "M46 4L58 20H51V44C66 46 76 58 76 72C76 84 70 92 62 96V84C66 80 66 76 66 72C66 62 58 54 46 54C34 54 26 62 26 72C26 76 26 80 30 84V96C22 92 16 84 16 72C16 58 26 46 41 44V20H34Z",
  DEFENDER: "M10 14H28V26H41V14H59V26H72V14H90V40H82V90H60V68C60 56 40 56 40 68V90H18V40H10Z",
  WARD: "M50 4L62 38L96 50L62 62L50 96L38 62L4 50L38 38ZM50 34A16 16 0 1 0 50.01 34Z",
  PROWESS: "M50 4L64 34L94 30L74 52L88 80L58 70L38 96L38 64L8 52L38 42Z",
  FLASH: "M50 4A46 46 0 1 1 49.99 4ZM50 16A34 34 0 1 0 50.01 16ZM45 26H55V48L70 58L64 66L45 53Z",
  CREATURE: "M50 8C62 8 70 18 70 30C70 42 62 52 50 52C38 52 30 42 30 30C30 18 38 8 50 8ZM14 92C16 70 30 58 50 58C70 58 84 70 86 92Z",
  ARTIFACT: "M42 6H58L61 18L72 23L83 16L94 28L86 39L90 50V58L78 62L72 74L78 86L64 94L55 84H45L36 94L22 86L28 74L22 62L10 58V46L14 39L6 28L17 16L28 23L39 18ZM50 34A16 16 0 1 0 50.01 34Z",
  ENCHANTMENT: "M50 4A46 46 0 1 1 49.99 4ZM50 14A36 36 0 1 0 50.01 14ZM50 22L57 43L78 50L57 57L50 78L43 57L22 50L43 43Z",
  LUMINARY: "M50 4L60 32L88 18L74 46L98 56L70 62L74 92L50 74L26 92L30 62L2 56L26 46L12 18L40 32Z",
};
const paths = new Map<string, Path2D>();
/** A symbol centred on (x, y) with half-size r. */
export function drawMark(ctx: CanvasRenderingContext2D, d: string, x: number, y: number, r: number, fill: string | CanvasGradient) {
  let path = paths.get(d);
  if (!path) paths.set(d, (path = new Path2D(d)));
  ctx.save();
  ctx.translate(x - r, y - r);
  ctx.scale(r / 50, r / 50);
  ctx.fillStyle = fill;
  ctx.fill(path, "evenodd");
  ctx.restore();
}

interface Gem { fill: string; edge: string; ink: string; mark?: string; text?: string; second?: string }

/** Meaning of one brace symbol. Unknown input becomes plain text in a grey gem. */
function gem(symbol: string): Gem {
  const s = symbol.replace(/[{}]/g, "").toUpperCase().slice(0, 4);
  const hue = (c: string) => MANA[c as keyof typeof MANA];
  if (s.length === 1 && "WUBRG".includes(s)) return { fill: hue(s), edge: mix(hue(s), "#0a0810", 0.55), ink: mix(hue(s), "#08060c", 0.88), mark: SYMBOLS[s] };
  if (s === "C") return { fill: "#dfe6ee", edge: "#5d6875", ink: "#1a2028", mark: SYMBOLS.C };
  if (s === "T" || s === "TAP") return { fill: "#c9d2dc", edge: "#4a5461", ink: "#141a22", mark: SYMBOLS.T };
  const [a, b] = s.split("/");
  if (b && "WUBRG".includes(a) && "WUBRG".includes(b)) return { fill: hue(a), second: hue(b), edge: "#241d2c", ink: "#120e18", mark: SYMBOLS[a] };
  return { fill: "#b9c2cd", edge: "#4a5461", ink: "#12171e", text: s || "?" };
}

/** Mana gem on a canvas. */
export function drawGlyph(ctx: CanvasRenderingContext2D, symbol: string, x: number, y: number, r: number) {
  const g = gem(symbol);
  ctx.save();
  ctx.beginPath();
  ctx.arc(x, y + r * 0.09, r * 1.06, 0, 7);
  ctx.fillStyle = "rgba(0,0,0,.55)";
  ctx.fill();
  const rim = ctx.createLinearGradient(0, y - r, 0, y + r);
  rim.addColorStop(0, mix(g.fill, "#ffffff", 0.75));
  rim.addColorStop(0.45, g.edge);
  rim.addColorStop(1, mix(g.fill, "#ffffff", 0.2));
  ctx.beginPath();
  ctx.arc(x, y, r, 0, 7);
  ctx.fillStyle = rim;
  ctx.fill();
  const body = ctx.createRadialGradient(x - r * 0.25, y - r * 0.4, r * 0.05, x, y, r);
  body.addColorStop(0, mix(g.fill, "#ffffff", 0.55));
  body.addColorStop(0.55, g.fill);
  body.addColorStop(1, mix(g.fill, "#0a0810", 0.28));
  ctx.beginPath();
  ctx.arc(x, y, r * 0.9, 0, 7);
  ctx.fillStyle = body;
  ctx.fill();
  if (g.second) {
    ctx.beginPath();
    ctx.arc(x, y, r * 0.9, -0.785, 2.356);
    ctx.fillStyle = g.second;
    ctx.fill();
  }
  if (g.mark) drawMark(ctx, g.mark, x, y, r * 0.68, g.ink);
  else {
    const n = g.text!.length;
    ctx.fillStyle = g.ink;
    ctx.font = `800 ${r * (n > 2 ? 0.72 : n > 1 ? 1.15 : 1.42)}px ${UI}`;
    ctx.textAlign = "center";
    ctx.textBaseline = "alphabetic";
    const m = ctx.measureText(g.text!);
    ctx.fillText(g.text!, x, y + (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2);
  }
  ctx.restore();
}

/** Several gems in a row, placed by the row's centre, left or right end. */
export function drawGlyphs(ctx: CanvasRenderingContext2D, symbols: readonly string[], x: number, y: number, r: number, align: "center" | "left" | "right" = "center") {
  const step = r * 2.2, wide = (symbols.length - 1) * step;
  const from = align === "left" ? x : align === "right" ? x - wide : x - wide / 2;
  symbols.forEach((s, i) => drawGlyph(ctx, `{${s}}`, from + i * step, y, r));
}

const NS = "http://www.w3.org/2000/svg";
let serial = 0;
const node = (name: string, attributes: Record<string, string | number>, ...children: Element[]) => {
  const e = document.createElementNS(NS, name);
  for (const [k, v] of Object.entries(attributes)) e.setAttribute(k, String(v));
  e.append(...children);
  return e;
};

/** Mana gem as inline SVG. `symbol` is "W", "{2}", "T", … Decorative: hidden from readers. */
export function manaGlyph(symbol: string, size: number): SVGSVGElement {
  const g = gem(symbol), id = "lumen-gem-" + serial++;
  const svg = node("svg", { width: size, height: size, viewBox: "0 0 100 100", "aria-hidden": "true", focusable: "false" }) as SVGSVGElement;
  svg.append(
    node("defs", {},
      node("radialGradient", { id, cx: 0.38, cy: 0.3, r: 0.72 },
        node("stop", { offset: 0, "stop-color": mix(g.fill, "#ffffff", 0.55) }),
        node("stop", { offset: 0.55, "stop-color": g.fill }),
        node("stop", { offset: 1, "stop-color": mix(g.fill, "#0a0810", 0.28) })),
      node("linearGradient", { id: id + "e", x1: 0, y1: 0, x2: 0, y2: 1 },
        node("stop", { offset: 0, "stop-color": mix(g.fill, "#ffffff", 0.75) }),
        node("stop", { offset: 0.45, "stop-color": g.edge }),
        node("stop", { offset: 1, "stop-color": mix(g.fill, "#ffffff", 0.2) }))),
    node("circle", { cx: 50, cy: 50, r: 49, fill: `url(#${id}e)` }),
    node("circle", { cx: 50, cy: 50, r: 44, fill: `url(#${id})` }),
  );
  if (g.second) svg.append(node("path", { d: "M81.1 18.9A44 44 0 0 1 18.9 81.1Z", fill: g.second }));
  if (g.mark) svg.append(node("path", { d: g.mark, fill: g.ink, "fill-rule": "evenodd", transform: "translate(16 16) scale(.68)" }));
  else {
    const n = g.text!.length;
    const text = node("text", {
      x: 50, y: 50, fill: g.ink, "text-anchor": "middle", "dominant-baseline": "central",
      "font-family": UI, "font-weight": 800, "font-size": n > 2 ? 34 : n > 1 ? 54 : 68,
    });
    text.textContent = g.text!;
    svg.append(text);
  }
  return svg;
}
