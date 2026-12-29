// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardFace } from "../contracts";
import { TITLE, UI } from "./fonts";
import { drawStats } from "./frame";
import { drawGlyphs, drawMark, MARKS } from "./glyphs";
import { alpha, canvas, GLASS, hues, MANA, METAL, mix } from "./palette";
import { drawFit } from "./text";

/** The parts of a live status that are printed on the tile. */
export interface TilePrint { damage: number; keywords: string[]; counters: Record<string, number>; flipped?: boolean; phasedOut?: boolean }

const TINT: Record<string, string> = {
  DEATHTOUCH: "#8dff6a", LIFELINK: "#ffd978", INDESTRUCTIBLE: "#ffe9b0", HEXPROOF: "#8fd4ff", SHROUD: "#b9c8ff",
  FIRST_STRIKE: "#f2f6ff", DOUBLE_STRIKE: "#ffe2c4", TRAMPLE: "#e7b98a", HASTE: "#ffb066", VIGILANCE: "#fff2b8",
  MENACE: "#ff8d8d", FLYING: "#cfeaff", REACH: "#b8f0a8", DEFENDER: "#d3dae4", WARD: "#d9b8ff",
};

export function tileKey(face: CardFace, s: TilePrint): string {
  return JSON.stringify([face.name, face.colors, face.landColors, face.types, face.power, face.toughness, face.basePower, face.baseToughness,
    face.loyalty, face.token, face.style, s.damage, s.keywords, s.counters, s.flipped, s.phasedOut]);
}

/** Name ribbon, numbers, counters and keyword pips. Painted on a 512 sheet over the square tile. */
export function paintTile(face: CardFace, s: TilePrint, width: number): HTMLCanvasElement {
  const [sheet, c] = canvas(width, width);
  c.scale(width / 512, width / 512);
  const set = hues(face), last = set[set.length - 1];
  const land = face.types.includes("LAND");
  const loyal = (face.loyalty ?? null) !== null;
  const unit = loyal || face.power !== null || face.toughness !== null;

  // The lower edge sinks so numbers always sit on dark.
  let g = c.createLinearGradient(0, 330, 0, 512);
  g.addColorStop(0, "rgba(4,4,9,0)");
  g.addColorStop(1, `rgba(4,4,9,${unit ? 0.72 : 0.4})`);
  c.fillStyle = g;
  c.fillRect(0, 330, 512, 182);

  // Ribbon.
  const inset = face.token ? 74 : 26, tall = 62;
  g = c.createLinearGradient(inset, 0, 512 - inset, 0);
  const body = (h: typeof set[number]) => mix(GLASS[h], "#07070c", 0.42);
  g.addColorStop(0, alpha(body(set[0]), 0.94));
  g.addColorStop(1, alpha(body(last), 0.94));
  const ribbon = new Path2D(`M${inset} 24H${512 - inset}V${24 + tall - 14}L${512 - inset - 14} ${24 + tall}H${inset + 14}L${inset} ${24 + tall - 14}Z`);
  c.save();
  c.shadowColor = "rgba(0,0,0,.8)";
  c.shadowBlur = 12;
  c.fillStyle = g;
  c.fill(ribbon);
  c.restore();
  c.strokeStyle = alpha(METAL[set[0]], 0.75);
  c.lineWidth = 3;
  c.stroke(ribbon);
  c.fillStyle = "#fff8ea";
  c.textAlign = "center";
  c.textBaseline = "alphabetic";
  c.font = `700 41px ${TITLE}`;
  drawFit(c, face.name, 256, 24 + tall / 2 + 14, 512 - inset * 2 - 30, 41, 29, (px) => `700 ${px}px ${TITLE}`);
  c.textAlign = "left";

  // States that no number tells.
  const states = [s.flipped && "Flipped", s.phasedOut && "Phased out"].filter((t) => typeof t === "string");
  states.forEach((text, i) => {
    const y = 104 + i * 50;
    c.font = `800 32px ${UI}`;
    const w = c.measureText(text).width + 32;
    const pill = new Path2D();
    pill.roundRect(inset, y, w, 44, 22);
    c.fillStyle = "rgba(9,9,16,.9)";
    c.fill(pill);
    c.strokeStyle = "#cfd8ff";
    c.lineWidth = 3;
    c.stroke(pill);
    c.fillStyle = "#eef1ff";
    c.fillText(text, inset + 16, y + 33);
  });

  // Keyword marks climb the left edge from the bottom.
  const marks = [...new Set(s.keywords)].filter((k) => MARKS[k] && k in TINT).slice(0, 5);
  const r = marks.length > 4 ? 32 : 36;
  marks.forEach((k, i) => {
    const x = 26 + r, y = (face.token ? 402 : 470) - r - i * (r * 2 + 4);
    c.save();
    c.shadowColor = "rgba(0,0,0,.9)";
    c.shadowBlur = 10;
    const b = c.createLinearGradient(0, y - r, 0, y + r);
    b.addColorStop(0, "#2a2a38");
    b.addColorStop(1, "#0a0a12");
    c.fillStyle = b;
    c.beginPath();
    c.arc(x, y, r, 0, 7);
    c.fill();
    c.restore();
    c.strokeStyle = TINT[k];
    c.lineWidth = 3.4;
    c.stroke();
    drawMark(c, MARKS[k], x, y, r * 0.66, TINT[k]);
  });

  // Counters hang from the upper right.
  const counters = Object.entries(s.counters).filter(([, n]) => n > 0).slice(0, 3);
  counters.forEach(([name, n], i) => {
    const up = /\+1\/\+1/.test(name), down = /-1\/-1/.test(name);
    const color = up ? "#6fe08a" : down ? "#c98bff" : "#ffd27a";
    const label = up || down ? `${up ? "+" : "-"}${n}` : String(n);
    const x = 442 - (face.token ? 14 : 0), y = 132 + i * 74;
    c.save();
    c.shadowColor = "rgba(0,0,0,.9)";
    c.shadowBlur = 12;
    const hex = new Path2D(`M${x} ${y - 38}L${x + 40} ${y - 18}V${y + 18}L${x} ${y + 38}L${x - 40} ${y + 18}V${y - 18}Z`);
    const b = c.createLinearGradient(0, y - 38, 0, y + 38);
    b.addColorStop(0, mix(color, "#ffffff", 0.35));
    b.addColorStop(1, mix(color, "#101018", 0.4));
    c.fillStyle = b;
    c.fill(hex);
    c.restore();
    c.strokeStyle = "#0c0c12";
    c.lineWidth = 3;
    c.stroke(hex);
    c.fillStyle = "#0b0b10";
    c.textAlign = "center";
    c.font = `800 ${label.length > 2 ? 34 : 42}px ${UI}`;
    c.fillText(label, x, y + 15);
  });

  if (unit) {
    // Numbers are the most read thing on the table: a third of the tile, always the same corner.
    const x = face.token ? 196 : 204, y = 350, w = face.token ? 254 : 288, h = 142;
    const plaque = loyal
      ? new Path2D(`M${x + 60} ${y}H${x + w - 20}L${x + w} ${y + 24}V${y + 84}L${x + w / 2 + 20} ${y + h}L${x + 40} ${y + 84}V${y + 24}Z`)
      : new Path2D(`M${x + 34} ${y}H${x + w}V${y + h - 26}Q${x + w} ${y + h} ${x + w - 26} ${y + h}H${x + 8}Q${x - 6} ${y + h} ${x} ${y + h - 14}L${x + 22} ${y + 10}Q${x + 25} ${y} ${x + 34} ${y}Z`);
    c.save();
    c.shadowColor = "rgba(0,0,0,.95)";
    c.shadowBlur = 20;
    let b = c.createLinearGradient(0, y, 0, y + h);
    b.addColorStop(0, mix(GLASS[last], "#20202c", 0.4));
    b.addColorStop(1, "#07070c");
    c.fillStyle = b;
    c.fill(plaque);
    c.restore();
    b = c.createLinearGradient(0, y, 0, y + h);
    b.addColorStop(0, mix(METAL[last], "#ffffff", 0.55));
    b.addColorStop(0.5, METAL[last]);
    b.addColorStop(1, mix(METAL[last], "#0a0810", 0.5));
    c.lineJoin = "round";
    c.strokeStyle = b;
    c.lineWidth = 7;
    c.stroke(plaque);
    drawStats(c, face, x + w / 2 + 6, y + h / 2 - (loyal ? 14 : 0), 112, w - 46, s.damage);
  } else if (land) {
    // One symbol for each kind of mana. A land that makes none shows none.
    const made = face.landColors ?? [];
    c.save();
    c.shadowColor = alpha(MANA[set[0]], 0.9);
    c.shadowBlur = 34;
    drawGlyphs(c, made, 256, 430, [48, 48, 48, 48, 42, 38, 33][made.length] ?? 33);
    c.restore();
  } else {
    const kind = ["ARTIFACT", "ENCHANTMENT", "LUMINARY"].find((t) => face.types.includes(t)) ?? "ENCHANTMENT";
    c.save();
    c.shadowColor = "rgba(0,0,0,.95)";
    c.shadowBlur = 18;
    c.beginPath();
    c.arc(436, 430, 46, 0, 7);
    c.fillStyle = "#12121b";
    c.fill();
    c.restore();
    c.strokeStyle = METAL[last];
    c.lineWidth = 6;
    c.stroke();
    drawMark(c, MARKS[kind], 436, 430, 29, mix(METAL[last], "#ffffff", 0.3));
  }
  return sheet;
}

const badges = new Map<number, HTMLCanvasElement>();
/** Order badge: a dark coin with a bright number. */
export function paintBadge(n: number): HTMLCanvasElement {
  let sheet = badges.get(n);
  if (sheet) return sheet;
  const [made, c] = canvas(128, 128);
  const g = c.createLinearGradient(0, 8, 0, 120);
  g.addColorStop(0, "#fff0c4");
  g.addColorStop(0.5, "#d9a441");
  g.addColorStop(1, "#7a4d14");
  c.beginPath();
  c.arc(64, 64, 58, 0, 7);
  c.fillStyle = g;
  c.fill();
  c.beginPath();
  c.arc(64, 64, 47, 0, 7);
  c.fillStyle = "#17131f";
  c.fill();
  c.fillStyle = "#fffaf0";
  c.textAlign = "center";
  c.font = `800 ${n > 99 ? 40 : n > 9 ? 54 : 68}px ${UI}`;
  const m = c.measureText(String(n));
  c.fillText(String(n), 64, 64 + (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2);
  badges.set(n, (sheet = made));
  return sheet;
}
