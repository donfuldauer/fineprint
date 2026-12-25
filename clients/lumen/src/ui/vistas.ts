// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Small painted pictures for places, companions and sleeves, so a menu can show a choice
// before its 3D scene has loaded. Everything is seeded: a picture is the same every time.
import type { BattlefieldId, CompanionId, SleeveId } from "../contracts";
import { el, still } from "./dom";
import { icon, type IconName } from "./icons";

type Pen = CanvasRenderingContext2D;
function dice(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (s + 0x6d2b79f5) >>> 0;
    let t = Math.imul(s ^ (s >>> 15), 1 | s);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
function sky(c: Pen, w: number, h: number, stops: string[]) {
  const g = c.createLinearGradient(0, 0, 0, h);
  stops.forEach((s, i) => g.addColorStop(i / (stops.length - 1), s));
  c.fillStyle = g;
  c.fillRect(0, 0, w, h);
}
function glow(c: Pen, x: number, y: number, r: number, color: string, alpha = 1) {
  const g = c.createRadialGradient(x, y, 0, x, y, r);
  g.addColorStop(0, color);
  g.addColorStop(1, "transparent");
  c.save();
  c.globalCompositeOperation = "screen";
  c.globalAlpha = alpha;
  c.fillStyle = g;
  c.fillRect(x - r, y - r, r * 2, r * 2);
  c.restore();
}
function shape(c: Pen, fill: string | CanvasGradient, points: number[]) {
  c.fillStyle = fill;
  c.beginPath();
  for (let i = 0; i < points.length; i += 2) c.lineTo(points[i], points[i + 1]);
  c.closePath();
  c.fill();
}
const fade = (c: Pen, y0: number, y1: number, a: string, b: string) => {
  const g = c.createLinearGradient(0, y0, 0, y1);
  g.addColorStop(0, a);
  g.addColorStop(1, b);
  return g;
};

const PLACES: Record<BattlefieldId, (c: Pen, w: number, h: number, r: () => number) => void> = {
  ziggurat(c, w, h, r) {
    sky(c, w, h, ["#2f6f7a", "#e9b765", "#f6dc9c", "#7a8a4c"]);
    glow(c, w * 0.62, h * 0.36, h * 0.7, "#ffe9b0", 0.95);
    for (let k = 0; k < 3; k++) {
      const y = h * (0.52 + k * 0.05);
      const pts = [0, h];
      for (let i = 0; i <= 24; i++) pts.push((i / 24) * w, y - Math.sin(i * 0.9 + k * 2) * h * 0.03 - r() * h * 0.05);
      shape(c, ["#8fa06a", "#5c7d52", "#3d6245"][k], [...pts, w, h]);
    }
    const cx = w * 0.6;
    for (let i = 0; i < 6; i++) {
      const half = w * (0.27 - i * 0.04), top = h * (0.7 - i * 0.085), hh = h * 0.085;
      shape(c, fade(c, top, top + hh, "#e7c07c", "#7d6238"), [cx - half, top + hh, cx - half + w * 0.012, top, cx + half - w * 0.012, top, cx + half, top + hh]);
      shape(c, "#4d4a2c88", [cx, top + hh, cx, top, cx + half - w * 0.012, top, cx + half, top + hh]);
    }
    shape(c, "#fff1c4", [cx - w * 0.02, h * 0.79, cx - w * 0.012, h * 0.2, cx + w * 0.012, h * 0.2, cx + w * 0.02, h * 0.79]);
    glow(c, cx, h * 0.2, h * 0.24, "#ffe7a0", 0.9);
    for (let i = 0; i < 26; i++) {
      const side = i % 2 ? 0 : w, x = side + (side ? -1 : 1) * r() * w * 0.24, y = h * (0.05 + r() * 0.95);
      c.save();
      c.translate(x, y);
      c.rotate((side ? 1 : -1) * (0.3 + r()));
      c.fillStyle = ["#16352a", "#1f4a31", "#2c6238"][i % 3];
      c.beginPath();
      c.ellipse(0, 0, w * 0.035 + r() * w * 0.02, h * 0.2, 0, 0, 7);
      c.fill();
      c.restore();
    }
  },
  vesper(c, w, h, r) {
    sky(c, w, h, ["#161229", "#4a2c57", "#b05a5c", "#3c2036"]);
    glow(c, w * 0.3, h * 0.3, h * 0.34, "#ffdcb8", 0.8);
    c.fillStyle = "#f7e2c6";
    c.beginPath();
    c.arc(w * 0.3, h * 0.3, h * 0.085, 0, 7);
    c.fill();
    const spire = (x: number, base: number, bw: number, top: number, color: string) => {
      shape(c, color, [x - bw, base, x - bw, top + h * 0.2, x - bw * 1.2, top + h * 0.2, x, top, x + bw * 1.2, top + h * 0.2, x + bw, top + h * 0.2, x + bw, base]);
    };
    for (let i = 0; i < 9; i++) spire(w * (0.05 + i * 0.12), h, w * 0.022, h * (0.42 + r() * 0.15), "#4b2a4d");
    for (const [x, t, b] of [[0.68, 0.1, 0.045], [0.56, 0.28, 0.03], [0.8, 0.26, 0.03]]) spire(w * x, h, w * b, h * t, "#261832");
    shape(c, "#1d1229", [w * 0.5, h, w * 0.5, h * 0.62, w * 0.68, h * 0.5, w * 0.86, h * 0.62, w * 0.86, h]);
    glow(c, w * 0.68, h * 0.7, h * 0.24, "#ff9e4d", 0.8);
    c.fillStyle = "#ffc37a";
    c.beginPath();
    c.arc(w * 0.68, h * 0.69, h * 0.055, 0, 7);
    c.fill();
    shape(c, "#120c1c", [0, h, 0, h * 0.86, w * 0.4, h * 0.82, w, h * 0.88, w, h]);
    for (let i = 0; i < 7; i++) {
      const x = w * (0.04 + i * 0.075);
      c.fillStyle = "#120c1c";
      c.fillRect(x, h * 0.66, w * 0.006, h * 0.3);
      if (i % 3 === 1) { glow(c, x, h * 0.65, h * 0.14, "#ffb65c", 0.9); }
    }
    for (let i = 0; i < 30; i++) {
      c.fillStyle = i % 3 ? "#d6496388" : "#ffd9b0aa";
      c.fillRect(r() * w, r() * h, 1.5 + r() * 2, 1.5 + r() * 2);
    }
  },
  neon(c, w, h, r) {
    sky(c, w, h, ["#070b1e", "#1b1f52", "#6a2b7e", "#151233"]);
    glow(c, w * 0.5, h * 0.55, h * 0.7, "#ff3d9a", 0.5);
    for (let k = 0; k < 3; k++)
      for (let i = 0; i < 13 - k * 3; i++) {
        const bw = w * (0.05 + r() * 0.06 + k * 0.03), x = r() * w - bw / 2, top = h * (0.18 + k * 0.17 + r() * 0.25);
        c.fillStyle = fade(c, top, h, ["#3a3373", "#201d4c", "#0c0c24"][k], ["#5a3780", "#241a4a", "#090918"][k]);
        c.fillRect(x, top, bw, h - top);
        for (let y = top + 4; y < h; y += h * 0.05)
          for (let q = x + 3; q < x + bw - 3; q += w * 0.014)
            if (r() > 0.68) { c.fillStyle = r() > 0.5 ? "#6fe9ffaa" : "#ffc46aaa"; c.fillRect(q, y, w * 0.006, h * 0.018); }
        if (r() > 0.45) { c.fillStyle = ["#ff4fa8", "#45e6ff", "#ffb03a"][i % 3]; c.fillRect(x + bw * 0.42, top + h * 0.04, w * 0.009, h * 0.2); glow(c, x + bw * 0.45, top + h * 0.14, h * 0.2, ["#ff4fa8", "#45e6ff", "#ffb03a"][i % 3], 0.7); }
      }
    shape(c, "#06060f", [0, h, 0, h * 0.84, w, h * 0.78, w, h]);
    c.strokeStyle = "#9bd8ff33";
    c.lineWidth = 1;
    for (let i = 0; i < 70; i++) { const x = r() * w, y = r() * h; c.beginPath(); c.moveTo(x, y); c.lineTo(x - 3, y + h * 0.09); c.stroke(); }
  },
  meridian(c, w, h, r) {
    sky(c, w, h, ["#04040f", "#121a44", "#2b4b8f", "#0b0d26"]);
    for (let i = 0; i < 140; i++) { c.fillStyle = `rgba(220,235,255,${0.15 + r() * 0.8})`; c.fillRect(r() * w, r() * h * 0.8, 1 + r(), 1 + r()); }
    glow(c, w * 0.52, h * 0.38, h * 0.55, "#8a6cff", 0.65);
    c.fillStyle = "#05040e";
    c.beginPath();
    c.arc(w * 0.52, h * 0.38, h * 0.17, 0, 7);
    c.fill();
    c.strokeStyle = "#d9e8ff";
    c.lineWidth = Math.max(1.2, h * 0.012);
    c.beginPath();
    c.arc(w * 0.52, h * 0.38, h * 0.175, 2.6, 6.1);
    c.stroke();
    glow(c, w * 0.42, h * 0.27, h * 0.18, "#bfe4ff", 0.9);
    for (let i = 0; i < 13; i++) {
      const x = w * (0.02 + i * 0.08), top = h * (0.5 + Math.abs(i - 6) * -0.045 + r() * 0.22), b = w * (0.02 + r() * 0.025), lean = (i - 6) * w * 0.008;
      shape(c, fade(c, top, h, "#a9e6ff", "#26327c"), [x - b, h, x - b * 0.8 + lean, top + h * 0.1, x + lean, top, x, h]);
      shape(c, fade(c, top, h, "#6a7df0", "#141a4e"), [x, h, x + lean, top, x + b * 0.8 + lean, top + h * 0.13, x + b, h]);
    }
  },
};

export function placePicture(id: BattlefieldId, width = 480, height = 270) {
  const canvas = el("canvas", "lx-vista");
  canvas.width = width;
  canvas.height = height;
  canvas.setAttribute("aria-hidden", "true");
  const c = canvas.getContext("2d");
  if (c) PLACES[id]?.(c, width, height, dice(id.length * 7919 + id.charCodeAt(0)));
  return canvas;
}

export const COMPANION_LOOK: Record<CompanionId, { icon: IconName; hue: string }> = {
  ember: { icon: "flame", hue: "#ff8a45" },
  tock: { icon: "clock", hue: "#e8c06a" },
  pip: { icon: "sprout", hue: "#7ed47a" },
  umbra: { icon: "moon", hue: "#a58bff" },
};
export function medallion(id: CompanionId | null) {
  const look = id ? COMPANION_LOOK[id] : null;
  const node = el("span", "lx-medallion", icon(look?.icon ?? "close"));
  node.style.setProperty("--hue", look?.hue ?? "#8b8896");
  return node;
}

const SLEEVES: Record<SleeveId, [string, string, string]> = {
  ember: ["#2a0b07", "#c2431a", "#ffb35a"],
  umbral: ["#0d0a1a", "#3c2b66", "#b79bff"],
  prism: ["#16203a", "#6fb7d8", "#ffd0f2"],
  gilded: ["#241706", "#a87322", "#ffe6a0"],
  tidal: ["#04182a", "#15688f", "#9df0ff"],
  static: ["#08101c", "#2b3f6e", "#6ff6e4"],
};
/** The back of a sleeved card. The sheen moves in CSS. */
export function sleevePicture(id: SleeveId, width = 200) {
  const height = Math.round(width * 1.4), box = el("span", "lx-card lx-sleeve ready " + (still() ? "" : "live"));
  const canvas = el("canvas");
  canvas.width = width;
  canvas.height = height;
  canvas.setAttribute("aria-hidden", "true");
  const c = canvas.getContext("2d"), [deep, mid, lit] = SLEEVES[id] ?? SLEEVES.gilded, r = dice(id.charCodeAt(0) * 131 + id.length);
  if (c) {
    const u = width / 200, cx = width / 2, cy = height / 2;
    sky(c, width, height, [mid, deep, deep, mid]);
    glow(c, cx, cy, width * 0.75, mid, 0.9);
    c.save();
    c.globalCompositeOperation = "screen";
    if (id === "ember") for (let i = 0; i < 90; i++) glow(c, r() * width, height * (0.25 + r() * 0.85), u * (3 + r() * 16), i % 3 ? "#ff5a1f" : lit, 0.55);
    if (id === "umbral") for (let i = 0; i < 16; i++) glow(c, r() * width, r() * height, u * (20 + r() * 50), i % 2 ? "#4b3390" : "#1c1440", 0.6);
    if (id === "prism") for (let i = 0; i < 26; i++) {
      const x = r() * width, y = r() * height, s = u * (20 + r() * 46);
      c.globalAlpha = 0.22;
      shape(c, ["#7be0ff", "#ff9ee8", "#fff2a8", "#9d8bff"][i % 4], [x, y, x + s, y + (r() - 0.5) * s, x + (r() - 0.3) * s, y + s]);
    }
    if (id === "gilded") {
      c.strokeStyle = lit; c.globalAlpha = 0.32; c.lineWidth = u;
      for (let i = 0; i < 48; i++) { const a = (i / 48) * Math.PI * 2; c.beginPath(); c.moveTo(cx + Math.cos(a) * 34 * u, cy + Math.sin(a) * 34 * u); c.lineTo(cx + Math.cos(a) * 220 * u, cy + Math.sin(a) * 220 * u); c.stroke(); }
    }
    if (id === "tidal") {
      c.strokeStyle = lit; c.lineWidth = 1.4 * u;
      for (let k = 0; k < 17; k++) { c.globalAlpha = 0.14 + (k % 4) * 0.09; c.beginPath(); for (let x = 0; x <= width; x += 3) c.lineTo(x, k * 18 * u + Math.sin(x / (17 * u) + k * 1.1) * 7 * u); c.stroke(); }
    }
    if (id === "static") for (let i = 0; i < 70; i++) { c.globalAlpha = 0.12 + r() * 0.5; c.fillStyle = i % 4 ? "#4a6cd0" : lit; c.fillRect(Math.floor(r() * 20) * 10 * u, Math.floor(r() * 56) * 5 * u, (8 + r() * 44) * u, 1.6 * u); }
    c.restore();
    // Shared engraving: a double border and the lens emblem.
    c.strokeStyle = lit;
    for (const [inset, line, alpha] of [[9, 1.6, 0.9], [14, 0.7, 0.55]]) {
      c.globalAlpha = alpha; c.lineWidth = line * u;
      c.beginPath(); c.roundRect(inset * u, inset * u, width - 2 * inset * u, height - 2 * inset * u, 8 * u); c.stroke();
    }
    glow(c, cx, cy, 60 * u, lit, 0.5);
    c.globalAlpha = 1;
    const star = (k: number, inner: number, turn: number, n: number) => {
      const p: number[] = [];
      for (let i = 0; i < n * 2; i++) { const a = (i / n) * Math.PI + turn, d = (i % 2 ? inner : k) * u; p.push(cx + Math.sin(a) * d, cy - Math.cos(a) * d); }
      return p;
    };
    shape(c, deep, star(50, 16, 0, 4));
    shape(c, lit, star(46, 11, 0, 4));
    shape(c, mid, star(26, 8, Math.PI / 4, 4));
    c.fillStyle = deep; c.beginPath(); c.arc(cx, cy, 9 * u, 0, 7); c.fill();
    c.fillStyle = lit; c.beginPath(); c.arc(cx, cy, 5 * u, 0, 7); c.fill();
    c.strokeStyle = lit; c.lineWidth = 1.2 * u; c.beginPath(); c.arc(cx, cy, 33 * u, 0, 7); c.stroke();
  }
  box.append(canvas, el("span", "lx-glare"));
  return box;
}
