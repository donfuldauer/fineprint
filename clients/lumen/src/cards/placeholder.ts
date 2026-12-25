// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardFace } from "../contracts";
import { canvas, hues, mix, seeded, alpha, type Hue } from "./palette";

const W = 512, H = 717;
interface Scheme { sky: [string, string, string]; light: string; far: string; near: string; spark: string }
const SCHEMES: Record<Hue, Scheme> = {
  W: { sky: ["#5f86b5", "#e9c68e", "#fff0c9"], light: "#fff3cf", far: "#c9b494", near: "#3d3140", spark: "#ffe9a8" },
  U: { sky: ["#081a3c", "#1d5f9e", "#7fd0ea"], light: "#d5f6ff", far: "#2f6f9f", near: "#06142c", spark: "#8fe6ff" },
  B: { sky: ["#120a20", "#4a2561", "#c06a8f"], light: "#f5c9d8", far: "#533264", near: "#0b0612", spark: "#d49bff" },
  R: { sky: ["#25080f", "#a5301a", "#ffb04d"], light: "#ffe2a0", far: "#7e2a1f", near: "#160609", spark: "#ffb24a" },
  G: { sky: ["#0c2a26", "#3e8453", "#e8f0a0"], light: "#fbffd2", far: "#3f7a53", near: "#07170f", spark: "#dcff8f" },
  C: { sky: ["#1b222e", "#66788c", "#dfe6ea"], light: "#ffffff", far: "#69788a", near: "#12161d", spark: "#cfe6ff" },
  M: { sky: ["#1e1236", "#9a5a3c", "#ffe1a0"], light: "#fff2c8", far: "#80604c", near: "#150e18", spark: "#ffd980" },
};
type Ctx = CanvasRenderingContext2D;

/**
 * A finished little painting for a card without an illustration: layered scenery in the card's
 * colors with a subject for its type. Deterministic per card. Depth is painted alongside.
 */
export function paintPlaceholder(face: CardFace): { art: HTMLCanvasElement; depth: HTMLCanvasElement } {
  const [art, a] = canvas(W, H, true), [depth, d] = canvas(W / 4, H / 4, true);
  // Coarse on purpose: soft depth bends the picture and never tears it.
  d.scale(0.25, 0.25);
  const random = seeded(face.art + "|" + face.name), set = hues(face);
  const one = SCHEMES[set[0]], two = SCHEMES[set[set.length - 1]];
  const s: Scheme = set.length === 1 ? one : {
    sky: [one.sky[0], mix(one.sky[1], two.sky[1], 0.55), two.sky[2]], light: mix(one.light, two.light, 0.5),
    far: mix(one.far, two.far, 0.5), near: mix(one.near, two.near, 0.5), spark: two.spark,
  };
  const pick = (x: number, y: number) => x + (y - x) * random();
  const layer = (path: Path2D, fill: string | CanvasGradient, z: number) => {
    a.fillStyle = fill;
    a.fill(path, "evenodd");
    const v = Math.round(z * 255);
    d.fillStyle = `rgb(${v},${v},${v})`;
    d.fill(path, "evenodd");
  };
  const down = (y0: number, y1: number, ...stops: string[]) => {
    const g = a.createLinearGradient(0, y0, 0, y1);
    stops.forEach((c, i) => g.addColorStop(i / (stops.length - 1), c));
    return g;
  };
  const glow = (x: number, y: number, r: number, color: string, k = 1) => {
    a.save();
    a.globalCompositeOperation = "lighter";
    const g = a.createRadialGradient(x, y, 0, x, y, r);
    g.addColorStop(0, alpha(color, k));
    g.addColorStop(0.35, alpha(color, k * 0.35));
    g.addColorStop(1, alpha(color, 0));
    a.fillStyle = g;
    a.fillRect(x - r, y - r, r * 2, r * 2);
    a.restore();
  };

  // Sky and its light.
  a.fillStyle = down(0, H * 0.72, ...s.sky);
  a.fillRect(0, 0, W, H);
  const dg = d.createLinearGradient(0, 0, 0, H);
  dg.addColorStop(0, "#080808");
  dg.addColorStop(1, "#404040");
  d.fillStyle = dg;
  d.fillRect(0, 0, W, H);
  const sx = W * pick(0.36, 0.64), sy = H * pick(0.24, 0.34), sr = pick(50, 92);
  // Brushed clouds: many soft strokes that thicken away from the light.
  for (let i = 0; i < 210; i++) {
    const y = H * Math.pow(random(), 1.2) * 0.75, x = random() * W, w = pick(50, 210), h = pick(4, 22);
    const near = Math.exp(-Math.hypot(x - sx, y - sy) / 190);
    a.save();
    a.translate(x, y);
    a.rotate((x - sx) * 0.0006 + pick(-0.12, 0.12));
    a.scale(w, h);
    const g = a.createRadialGradient(0, 0, 0, 0, 0, 1), c = random() < 0.35 + near * 0.6 ? s.light : random() < 0.5 ? s.sky[0] : s.sky[1];
    g.addColorStop(0, alpha(c, 0.05 + near * 0.15));
    g.addColorStop(1, alpha(c, 0));
    a.fillStyle = g;
    a.fillRect(-1, -1, 2, 2);
    a.restore();
  }
  glow(sx, sy, 330, s.sky[2], 0.65);
  const disc = new Path2D();
  disc.arc(sx, sy, sr, 0, 7);
  if (set[0] === "B" || set[0] === "U" || set[0] === "C") {
    a.fillStyle = down(sy - sr, sy + sr, s.light, mix(s.light, s.sky[1], 0.45));
    a.fill(disc);
    a.save();
    a.clip(disc);
    for (let i = 0; i < 14; i++) {
      a.fillStyle = alpha(s.sky[1], 0.16);
      a.beginPath();
      a.arc(sx + pick(-sr, sr), sy + pick(-sr, sr), pick(4, sr * 0.35), 0, 7);
      a.fill();
    }
    a.restore();
  } else {
    glow(sx, sy, sr * 1.7, "#ffffff", 1);
    a.save();
    a.globalCompositeOperation = "lighter";
    for (let i = 0; i < 26; i++) {
      const t = random() * 6.3, w = pick(0.012, 0.05), l = pick(240, 620);
      const g = a.createRadialGradient(sx, sy, 20, sx, sy, l);
      g.addColorStop(0, alpha(s.light, 0.2));
      g.addColorStop(1, alpha(s.light, 0));
      a.fillStyle = g;
      a.beginPath();
      a.moveTo(sx, sy);
      a.lineTo(sx + Math.cos(t - w) * l, sy + Math.sin(t - w) * l);
      a.lineTo(sx + Math.cos(t + w) * l, sy + Math.sin(t + w) * l);
      a.fill();
    }
    a.restore();
  }

  // Four receding layers of terrain. Haze grows with distance.
  const hue = set[0], flip = random() < 0.5 ? -1 : 1;
  for (let n = 0; n < 4; n++) {
    const k = n / 3, base = H * (0.47 + n * 0.095), z = 0.26 + n * 0.12;
    const p = new Path2D();
    const color = mix(mix(s.far, s.sky[2], 0.42 * (1 - k)), s.near, k * 0.86);
    p.moveTo(-10, H);
    const steps = hue === "R" || hue === "U" || hue === "C" ? 9 : 26, phase = random() * 9;
    for (let i = 0; i <= steps; i++) {
      const x = (i / steps) * (W + 20) - 10, valley = Math.pow(Math.abs(x / W - 0.5) * 2, 1.5) * (90 - n * 8);
      const jag = steps < 12 ? (i % 2 ? -1 : 0.2) * pick(40, 105) * (1 - k * 0.45) : Math.sin(i * 0.5 + phase) * 17 + pick(-6, 6);
      p.lineTo(x, base - valley + jag);
    }
    p.lineTo(W + 10, H);
    p.closePath();
    layer(p, down(base - 130, base + 150, mix(color, s.light, 0.24 * (1 - k)), color, mix(color, s.sky[2], 0.3 * (1 - k))), z);
    const post = new Path2D();
    const count = 4 + n * 2;
    for (let i = 0; i < count; i++) {
      // Structures keep to the sides so the subject stays clear.
      const side = i % 2 ? 1 : -1, x = W / 2 + side * pick(0.17 + k * 0.1, 0.56) * W, y = base - Math.pow(Math.abs(x / W - 0.5) * 2, 1.5) * 70 + 28;
      const h = pick(70, 190) * (0.65 + k * 0.75), w = h * pick(0.09, 0.15);
      if (hue === "G") {
        post.moveTo(x - w * 0.3, y);
        post.quadraticCurveTo(x, y - h * 0.5, x - w * 0.15, y - h);
        post.lineTo(x + w * 0.15, y - h);
        post.quadraticCurveTo(x + w * 0.2, y - h * 0.5, x + w * 0.5, y);
        for (let q = 0; q < 9; q++) post.ellipse(x + pick(-1, 1) * w * 2.2, y - h * pick(0.75, 1.15), w * pick(0.8, 1.7), w * pick(0.4, 0.9), 0, 0, 7), post.closePath();
      } else if (hue === "B") {
        post.moveTo(x - w * 0.35, y);
        const branch = (x: number, y: number, t: number, l: number, w: number, deep: number) => {
          const ex = x + Math.cos(t) * l, ey = y + Math.sin(t) * l;
          post.moveTo(x - w, y); post.lineTo(ex, ey); post.lineTo(x + w, y); post.closePath();
          if (deep) for (const o of [-0.55, 0.5]) branch(x + (ex - x) * 0.55, y + (ey - y) * 0.55, t + o + pick(-0.2, 0.2), l * 0.55, w * 0.5, deep - 1);
        };
        branch(x, y, -1.57 + pick(-0.15, 0.15), h, w * 0.4, 3);
      } else if (hue === "W" || hue === "M") {
        post.rect(x - w * 0.5, y - h * 0.7, w, h);
        post.moveTo(x - w * 0.72, y - h * 0.7); post.lineTo(x, y - h * 1.18); post.lineTo(x + w * 0.72, y - h * 0.7); post.closePath();
      } else {
        const lean = pick(-0.25, 0.25) * h;
        post.moveTo(x - w * 0.8, y); post.lineTo(x + lean * 0.7 - w * 0.6, y - h * 0.7); post.lineTo(x + lean, y - h); post.lineTo(x + lean * 0.8 + w * 0.6, y - h * 0.62); post.lineTo(x + w * 0.9, y); post.closePath();
      }
    }
    layer(post, down(base - 190, base + 40, mix(color, s.near, 0.18), mix(color, s.near, 0.35)), z + 0.03);
    // Mist between layers.
    a.fillStyle = down(base - 10, base + 110, alpha(s.sky[2], 0), alpha(s.sky[2], 0.34 * (1 - k * 0.8)), alpha(s.sky[2], 0));
    a.fillRect(0, base - 10, W, 120);
  }

  subject();

  // Dark foreground sprigs at the lower corners frame the picture.
  for (const side of [-1, 1]) {
    const p = new Path2D();
    for (let i = 0; i < 16; i++) {
      const x = W / 2 + side * pick(0.24, 0.56) * W, h = pick(90, 260), t = -1.57 + side * pick(-0.5, 0.15), w = pick(5, 14);
      const ex = x + Math.cos(t) * h, ey = H * 0.98 + Math.sin(t) * h;
      p.moveTo(x - w, H); p.quadraticCurveTo(x - w, H - h * 0.6, ex, ey); p.quadraticCurveTo(x + w * 1.4, H - h * 0.5, x + w, H); p.closePath();
    }
    a.fillStyle = down(H * 0.68, H, mix(s.near, s.sky[1], 0.2), s.near);
    a.fill(p);
    d.fillStyle = "#f2f2f2";
    d.fill(p);
  }
  a.fillStyle = down(H * 0.62, H, alpha(s.near, 0), alpha(s.near, 0.8));
  a.fillRect(0, H * 0.62, W, H * 0.38);
  for (let i = 0; i < 60; i++) glow(random() * W, H * pick(0.1, 0.85), pick(3, 13), s.spark, pick(0.3, 1));
  // Canvas tooth.
  const px = a.getImageData(0, 0, W, H), q = px.data;
  for (let i = 0; i < q.length; i += 4) {
    const v = (random() - 0.5) * 13;
    q[i] += v; q[i + 1] += v; q[i + 2] += v;
  }
  a.putImageData(px, 0, 0);
  return { art, depth };

  function subject() {
    const cx = W * 0.5, cy = H * 0.4, z = 0.84, has = (t: string) => face.types.includes(t);
    const lit = (x0: number, x1: number) => {
      const g = a.createLinearGradient(x0, 0, x1, 0);
      const from = flip > 0 ? [0, 1] : [1, 0];
      g.addColorStop(from[0], mix(s.near, s.sky[1], 0.72));
      g.addColorStop(0.45, mix(s.near, s.sky[1], 0.2));
      g.addColorStop(from[1], s.near);
      return g;
    };
    const rimmed = (p: Path2D, fill: string | CanvasGradient, z: number) => {
      a.save();
      a.shadowColor = alpha(s.light, 0.9);
      a.shadowBlur = 24;
      layer(p, fill, z);
      a.restore();
      a.save();
      a.clip(p, "evenodd");
      a.strokeStyle = alpha(s.light, 0.75);
      a.lineWidth = 5;
      a.translate(-2.5 * flip, 2);
      a.stroke(p);
      a.restore();
    };
    if (has("LAND")) return;
    if (has("CREATURE") || has("LUMINARY")) {
      if (/\bflying\b/i.test(face.text)) {
        // A drake crossing the light, wings wide.
        const g = 1.02, at = (x: number, y: number) => `${cx + (x * 0.97 - y * 0.24) * g * flip} ${cy - 14 + (y * 0.97 + x * 0.24) * g}`;
        let p = `M${at(-150, 6)}C${at(-118, -26)} ${at(-60, -20)} ${at(-26, -16)}`;
        const wing = (m: number, reach: number) => {
          let w = `C${at(-10, m * 60)} ${at(-6, m * 128)} ${at(-46, m * reach)}`;
          const tips = [[30, 0.8], [66, 0.64], [92, 0.46], [104, 0.28]];
          let px = -46, py = reach;
          for (const [x, y] of tips) { w += `Q${at((px + x) / 2 + 2, m * ((py + reach * y) / 2 - 26))} ${at(x, m * reach * y)}`; px = x; py = reach * y; }
          return w + `Q${at(74, m * 24)} ${at(52, m * 13)}`;
        };
        p += wing(-1, 226) + `C${at(110, -8)} ${at(170, -14)} ${at(236, 26)}C${at(176, 6)} ${at(120, 10)} ${at(52, 14)}`;
        // The other wing is drawn back to the shoulder.
        p += `L${at(52, 13)}Q${at(74, 24)} ${at(104, 62)}Q${at(94, 66)} ${at(92, 100)}Q${at(76, 96)} ${at(66, 142)}Q${at(44, 132)} ${at(30, 178)}Q${at(2, 160)} ${at(-46, 222)}C${at(-6, 128)} ${at(-10, 60)} ${at(-26, 16)}C${at(-60, 14)} ${at(-96, 14)} ${at(-126, 26)}L${at(-120, 14)}L${at(-166, 16)}Z`;
        rimmed(new Path2D(p), lit(cx - 220, cx + 220), 0.86);
        a.strokeStyle = alpha(s.sky[2], 0.3);
        a.lineWidth = 2.4;
        for (const m of [-1, 1]) for (const [x, y] of [[30, 178], [66, 142], [92, 100]]) a.stroke(new Path2D(`M${at(-24, m * 26)}Q${at(x * 0.3, m * y * 0.7)} ${at(x, m * y * 0.97)}`));
        glow(cx + (-138 * 0.97 - 8 * 0.24) * g * flip, cy - 14 + (8 * 0.97 - 138 * 0.24) * g, 16, s.spark, 1);
        return;
      }
      // A small traveller on a ledge gives the scene its scale.
      const g = (face.power ?? 2) + (face.toughness ?? 2) > 7 ? 1.02 : 0.84, foot = H * 0.6;
      const at = (x: number, y: number) => `${cx + x * g * flip} ${foot + (y - 196) * g}`;
      const ledge = new Path2D(`M${cx - 210} ${H}L${cx - 176} ${foot + 44}L${cx - 120} ${foot + 8}L${cx - 40} ${foot - 8}L${cx + 74} ${foot - 4}L${cx + 132} ${foot + 20}L${cx + 188} ${foot + 66}L${cx + 226} ${H}Z`);
      layer(ledge, down(foot - 10, foot + 170, mix(s.near, s.sky[1], 0.5), s.near), 0.74);
      a.strokeStyle = alpha(s.light, 0.5);
      a.lineWidth = 3;
      a.stroke(new Path2D(`M${cx - 176} ${foot + 44}L${cx - 120} ${foot + 9}L${cx - 40} ${foot - 7}L${cx + 74} ${foot - 3}L${cx + 132} ${foot + 21}L${cx + 188} ${foot + 66}`));
      glow(cx - 20, foot - 110 * g, 170, s.sky[2], 0.55);
      // Cloak thrown sideways by the wind.
      rimmed(new Path2D(`M${at(-22, -62)}C${at(-90, -40)} ${at(-140, 10)} ${at(-214, 4)}C${at(-190, 30)} ${at(-206, 44)} ${at(-236, 62)}C${at(-190, 66)} ${at(-170, 84)} ${at(-182, 112)}C${at(-130, 92)} ${at(-92, 128)} ${at(-78, 162)}C${at(-52, 130)} ${at(-26, 96)} ${at(4, 60)}Z`), lit(cx - 220, cx + 60), 0.78);
      a.strokeStyle = alpha(s.sky[2], 0.26);
      a.lineWidth = 2.4;
      for (const [x, y] of [[-206, 8], [-214, 56], [-170, 96], [-88, 146]]) a.stroke(new Path2D(`M${at(-20, -44)}C${at(-60, -10)} ${at(x * 0.6, y * 0.55)} ${at(x, y)}`));
      rimmed(new Path2D(`M${at(-2, -134)}C${at(18, -136)} ${at(26, -110)} ${at(20, -86)}C${at(44, -74)} ${at(48, -20)} ${at(42, 30)}C${at(46, 90)} ${at(58, 150)} ${at(76, 194)}C${at(52, 184)} ${at(36, 200)} ${at(10, 191)}C${at(-14, 202)} ${at(-36, 185)} ${at(-60, 196)}C${at(-46, 140)} ${at(-40, 80)} ${at(-37, 30)}C${at(-43, -20)} ${at(-40, -70)} ${at(-20, -84)}C${at(-30, -108)} ${at(-22, -134)} ${at(-2, -134)}Z`), lit(cx - 70, cx + 70), z);
      a.strokeStyle = alpha(s.sky[2], 0.22);
      for (const [x, y] of [[-34, 184], [2, 186], [40, 184]]) a.stroke(new Path2D(`M${at(x * 0.35, -30)}Q${at(x * 0.3, 80)} ${at(x, y)}`));
      rimmed(new Path2D(`M${at(34, -48)}L${at(80, -34)}L${at(82, -20)}L${at(32, -22)}Z`), mix(s.near, s.sky[1], 0.25), 0.88);
      rimmed(new Path2D(`M${at(74, -176)}L${at(80, -176)}L${at(88, 196)}L${at(80, 196)}Z`), s.near, 0.9);
      const lx = cx + 77 * g * flip, ly = foot - 376 * g;
      glow(lx, ly, 110, s.spark, 1);
      glow(lx, ly, 34, "#ffffff", 1);
      return;
    }
    if (has("ARTIFACT")) {
      glow(cx, cy, 230, s.spark, 0.45);
      const n = 6, top = new Path2D(`M${cx} ${cy - 150}L${cx + 82} ${cy - 40}L${cx} ${cy + 160}L${cx - 82} ${cy - 40}Z`);
      rimmed(top, lit(cx - 82, cx + 82), z);
      for (let i = 0; i < n; i++) {
        const x0 = cx - 82 + (164 * i) / n, x1 = cx - 82 + (164 * (i + 1)) / n, c = mix(s.sky[1], i % 2 ? s.light : s.near, 0.25 + random() * 0.4);
        const inside = (x: number) => cy - 40 - 110 * (1 - Math.abs(x - cx) / 82) * 0.02;
        layer(new Path2D(`M${cx} ${cy - 150}L${x1} ${inside(x1)}L${x0} ${inside(x0)}Z`), c, 0.86);
        layer(new Path2D(`M${cx} ${cy + 160}L${x1} ${inside(x1)}L${x0} ${inside(x0)}Z`), mix(c, s.near, 0.42), 0.8);
      }
      ringAt(cx, cy, 150, 34, -0.3);
      glow(cx, cy - 20, 80, "#ffffff", 0.25);
      return;
    }
    if (has("ENCHANTMENT") || has("SORCERY")) {
      glow(cx, cy, 250, s.spark, 0.4);
      a.fillStyle = alpha(s.near, 0.5);
      a.beginPath();
      a.arc(cx, cy, 158, 0, 7);
      a.fill();
      for (const [r, n, z] of [[158, 24, 0.7], [118, 12, 0.76], [70, 6, 0.84]]) {
        const p = new Path2D();
        p.arc(cx, cy, r, 0, 7);
        p.closePath();
        p.moveTo(cx + r - 5, cy);
        p.arc(cx, cy, r - 5, 0, 7);
        p.closePath();
        for (let i = 0; i < n; i++) {
          const t = (i / n) * 6.2832, q = r - 16;
          p.moveTo(cx + Math.cos(t) * (q + 8), cy + Math.sin(t) * (q + 8));
          p.lineTo(cx + Math.cos(t + 0.07) * q, cy + Math.sin(t + 0.07) * q);
          p.lineTo(cx + Math.cos(t) * (q - 9), cy + Math.sin(t) * (q - 9));
          p.lineTo(cx + Math.cos(t - 0.07) * q, cy + Math.sin(t - 0.07) * q);
          p.closePath();
        }
        a.save();
        a.shadowColor = s.spark;
        a.shadowBlur = 18;
        layer(p, mix(s.light, s.spark, 0.35), z);
        a.restore();
      }
      const star = new Path2D(), points = 5 + Math.floor(random() * 4);
      for (let i = 0; i < points * 2; i++) {
        const t = (i * Math.PI) / points - 1.57, r = i % 2 ? 20 : 62;
        star.lineTo(cx + Math.cos(t) * r, cy + Math.sin(t) * r);
      }
      star.closePath();
      rimmed(star, mix(s.light, s.spark, 0.25), 0.92);
      glow(cx, cy, 130, s.spark, 0.6);
      return;
    }
    // Instants and everything unknown: a bolt of raw color.
    glow(cx, cy, 260, s.spark, 0.6);
    for (let i = 0; i < 46; i++) {
      const t = random() * 6.2832, r0 = pick(20, 60), r1 = r0 + pick(50, 230), w = pick(0.008, 0.05), z = pick(0.5, 0.95);
      const p = new Path2D(`M${cx + Math.cos(t - w * 2) * r0} ${cy + Math.sin(t - w * 2) * r0}L${cx + Math.cos(t) * r1} ${cy + Math.sin(t) * r1}L${cx + Math.cos(t + w * 2) * r0} ${cy + Math.sin(t + w * 2) * r0}Z`);
      a.globalAlpha = 0.75;
      layer(p, random() < 0.5 ? s.light : s.spark, z);
      a.globalAlpha = 1;
    }
    glow(cx, cy, 120, "#ffffff", 0.7);
  }
  function ringAt(x: number, y: number, rx: number, ry: number, tilt: number) {
    a.save();
    a.strokeStyle = s.light;
    a.shadowColor = s.spark;
    a.shadowBlur = 20;
    a.lineWidth = 5;
    a.beginPath();
    a.ellipse(x, y, rx, ry, tilt, 0, 7);
    a.stroke();
    a.restore();
    d.strokeStyle = "#e8e8e8";
    d.lineWidth = 7;
    d.beginPath();
    d.ellipse(x, y, rx, ry, tilt, 0, 7);
    d.stroke();
  }
}
