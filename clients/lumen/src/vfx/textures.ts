// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Every picture the effects use, painted by code once at start-up.
import {
  ClampToEdgeWrapping, DataTexture, LinearFilter, LinearMipmapLinearFilter, RepeatWrapping, RGBAFormat,
  UnsignedByteType, type Texture,
} from "three";
import { clamp01, lerp, Rand, smooth } from "./util";

const TAU = Math.PI * 2;
const step = (a: number, b: number, x: number) => smooth(clamp01((x - a) / (b - a)));

function texture(data: Uint8Array, w: number, h: number, repeat: boolean, mips = true): DataTexture {
  const t = new DataTexture(data, w, h, RGBAFormat, UnsignedByteType);
  t.wrapS = t.wrapT = repeat ? RepeatWrapping : ClampToEdgeWrapping;
  t.magFilter = LinearFilter;
  t.minFilter = mips ? LinearMipmapLinearFilter : LinearFilter;
  t.generateMipmaps = mips;
  t.anisotropy = 4;
  t.needsUpdate = true;
  return t;
}

/* --------------------------------------------------------------- noise -- */

const LATTICE = 64;
/** Tileable value noise with period 1 in x and y at any power-of-two frequency. */
class Noise {
  private grid: Float32Array;
  constructor(seed: number) {
    const r = new Rand(seed);
    this.grid = Float32Array.from({ length: LATTICE * LATTICE }, r.next);
  }
  at(x: number, y: number, freq: number) {
    const { grid } = this, px = x * freq, py = y * freq, ix = Math.floor(px), iy = Math.floor(py);
    let fx = px - ix, fy = py - iy;
    fx *= fx * (3 - 2 * fx);
    fy *= fy * (3 - 2 * fy);
    // Every frequency in use is a power of two, so wrapping is a mask.
    const m = Math.min(freq, LATTICE) - 1, x0 = ix & m, x1 = (ix + 1) & m, y0 = (iy & m) * LATTICE, y1 = ((iy + 1) & m) * LATTICE;
    const top = grid[y0 + x0] + (grid[y0 + x1] - grid[y0 + x0]) * fx, low = grid[y1 + x0] + (grid[y1 + x1] - grid[y1 + x0]) * fx;
    return top + (low - top) * fy;
  }
  fbm(x: number, y: number, freq: number, octaves: number) {
    let sum = 0, amp = 0.5, total = 0;
    for (let i = 0; i < octaves; i++, freq *= 2, amp *= 0.5) {
      sum += this.at(x, y, freq) * amp;
      total += amp;
    }
    return sum / total;
  }
}

/** R soft fbm, G coarse fbm, B ridged veins, A fine grain. */
function noiseTexture() {
  const S = 256, d = new Uint8Array(S * S * 4), a = new Noise(11), b = new Noise(23), c = new Noise(37);
  for (let y = 0; y < S; y++) for (let x = 0; x < S; x++) {
    const u = x / S, v = y / S, i = (y * S + x) * 4;
    const spread = (n: number) => clamp01((n - 0.5) * 1.9 + 0.5);
    d[i] = 255 * spread(a.fbm(u, v, 8, 4));
    d[i + 1] = 255 * spread(b.fbm(u, v, 4, 3));
    let ridge = 0;
    for (let o = 0, f = 4, w = 0.55; o < 4; o++, f *= 2, w *= 0.5) ridge += (1 - Math.abs(c.at(u + o * 0.13, v, f) * 2 - 1)) * w;
    d[i + 2] = 255 * clamp01(ridge ** 2);
    d[i + 3] = 255 * spread(b.fbm(u, v, 32, 2));
  }
  return texture(d, S, S, true);
}

/* --------------------------------------------------------------- atlas -- */

const NAMES = [
  "glow", "ember", "streak", "glint", "ring", "bubble", "drop", "flake",
  "smoke0", "smoke1", "smoke2", "smoke3", "petal", "petal2", "leaf", "leaf2",
  "feather", "shard0", "shard1", "shard2", "chip0", "chip1", "coin", "paper",
  "moth", "bat", "thorn", "ash", "wisp0", "wisp1", "star", "square",
  "rune0", "rune1", "rune2", "rune3", "rune4", "rune5", "rune6", "rune7",
] as const;
export type Sprite = (typeof NAMES)[number];
export const SPRITE = Object.fromEntries(NAMES.map((n, i) => [n, i])) as Record<Sprite, number>;
/** Cells per atlas edge. */
export const ATLAS = 8;

interface Dab { a: number; h?: number; s?: number }
type Painter = (x: number, y: number) => Dab;
const segment = (x: number, y: number, ax: number, ay: number, bx: number, by: number) => {
  const dx = bx - ax, dy = by - ay, k = clamp01(((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy || 1));
  return Math.hypot(x - ax - dx * k, y - ay - dy * k);
};
const aa = 0.03;
const inside = (d: number) => step(aa, -aa, d);

function painters(): Record<Sprite, Painter> {
  const n = new Noise(5), rand = new Rand(99);
  const smoke = (k: number): Painter => (x, y) => {
    const r = Math.hypot(x, y), u = x * 0.25 + k * 0.31 + 0.5, v = y * 0.25 + k * 0.17 + 0.5;
    const warp = n.fbm(u, v, 8, 3) - 0.5, f = n.fbm(u + warp * 0.12, v - warp * 0.12, 8, 5);
    const body = 1 - r * 1.1 + (f - 0.5) * 1.3;
    return { a: step(0.02, 1.05, body) * step(1, 0.55, r), h: Math.sqrt(Math.max(0, 1 - r * r)) * 0.55 + f * 0.9, s: 0.62 + f * 0.6 };
  };
  const wisp = (k: number): Painter => (x, y) => {
    const u = x * 0.2 + 0.5 + k * 0.4, v = y * 0.08 + 0.5;
    const bend = (n.fbm(u * 0.4, y * 0.12 + k * 0.3 + 0.5, 8, 2) - 0.5) * 1.1;
    const f = n.fbm(u + bend * 0.2, v, 16, 3), d = Math.abs(x + bend) / 0.42;
    return { a: Math.max(0, 1 - d * d) * step(1, 0.35, Math.abs(y)) * step(0.25, 0.7, f), h: f, s: 1 };
  };
  const petal = (w: number, notch: number): Painter => (x, y) => {
    const t = (y + 0.9) / 1.8, half = w * Math.sin(Math.PI * clamp01(t) ** 0.75) ** 0.8;
    const top = 0.9 - notch * Math.exp(-(x * x) / 0.02);
    const d = Math.max(Math.abs(x) - half, y - top, -0.9 - y);
    const vein = Math.abs(Math.sin(Math.atan2(x, y + 1.3) * 26)) * 0.1;
    return { a: inside(d), h: (1 - (x / (half + 0.05)) ** 2) * 0.55 + y * y * 0.25, s: 0.72 + t * 0.34 - vein * (1 - t * 0.5) + 0.2 * step(0.25, 0, t) };
  };
  const leaf = (w: number, teeth: number): Painter => (x, y) => {
    const t = clamp01((y + 0.88) / 1.76), half = w * Math.sin(Math.PI * t ** 0.8) * (1 + teeth * 0.16 * ((t * 9) % 1));
    const stem = Math.max(Math.abs(x) - 0.025, y + 0.6, -0.98 - y), d = Math.min(Math.max(Math.abs(x) - half, Math.abs(y) - 0.88), stem);
    const mid = Math.exp(-(x * x) / 0.0025), side = Math.abs(Math.sin((y - Math.abs(x) * 0.9) * 11));
    return { a: inside(d), h: Math.abs(x) * 0.9 + side * 0.09, s: 0.78 + mid * 0.45 + (side > 0.93 ? 0.16 : 0) - Math.abs(x) * 0.25 };
  };
  const shard = (points: [number, number][], cx: number, cy: number): Painter => (x, y) => {
    // `best` is 1 at the ridge point and 0 on the nearest edge.
    let d = 9, face = 0, best = 9;
    for (let i = 0; i < points.length; i++) {
      const [ax, ay] = points[i], [bx, by] = points[(i + 1) % points.length], len = Math.hypot(bx - ax, by - ay);
      const from = (px: number, py: number) => ((px - ax) * (by - ay) - (py - ay) * (bx - ax)) / len;
      const c = from(cx, cy), e = from(x, y) * Math.sign(c);
      d = Math.min(d, e);
      if (e / Math.abs(c) < best) { best = e / Math.abs(c); face = i; }
    }
    const edge = step(0.12, 0.0, best) * 0.9;
    return { a: inside(-d), h: best * 0.6 * (0.6 + (face % 3) * 0.4), s: 0.45 + ((face * 0.37) % 1) * 0.65 + edge };
  };
  const chip = (seed: number): Painter => (x, y) => {
    const a = Math.atan2(y, x) / TAU + 0.5, r = Math.hypot(x, y), f = n.fbm(a, seed * 0.21, 8, 2);
    const rock = n.fbm(x * 0.3 + seed * 0.3 + 0.5, y * 0.3 + 0.5, 8, 4);
    return { a: inside(r - 0.55 - f * 0.35), h: Math.sqrt(Math.max(0, 0.8 - r * r)) + rock * 0.7, s: 0.55 + rock * 0.8 };
  };
  /** Mirrored winged creature: polygon of the right half plus a body. */
  const winged = (wing: [number, number][], body: number, long: number): Painter => (x, y) => {
    const px = Math.abs(x);
    let odd = false, d = 9;
    for (let i = 0, j = wing.length - 1; i < wing.length; j = i++) {
      const [ax, ay] = wing[i], [bx, by] = wing[j];
      if (ay > y !== by > y && px < ((bx - ax) * (y - ay)) / (by - ay) + ax) odd = !odd;
      d = Math.min(d, segment(px, y, ax, ay, bx, by));
    }
    const trunk = Math.hypot(px / body, y / long) - 1;
    const f = n.fbm(px * 0.3, y * 0.3 + 0.5, 16, 2);
    return { a: Math.max(inside(odd ? -d : d), inside(trunk * 0.1)), h: d * 0.3, s: 0.55 + f * 0.35 + step(0.07, 0, d) * 0.5 };
  };
  const rune = (): Painter => {
    const pts: [number, number][] = [[-0.4, -0.62], [0, -0.7], [0.4, -0.62], [-0.42, 0], [0, 0], [0.42, 0], [-0.4, 0.62], [0, 0.7], [0.4, 0.62]];
    const lines: [number, number][] = [[1, rand.next() < 0.5 ? 4 : 7]];
    for (let i = 0; i < 4; i++) {
      const a = Math.floor(rand.next() * 9);
      let b = Math.floor(rand.next() * 9);
      if (a === b) b = (b + 4) % 9;
      lines.push([a, b]);
    }
    return (x, y) => {
      let d = 9;
      for (const [a, b] of lines) d = Math.min(d, segment(x, y, pts[a][0], pts[a][1], pts[b][0], pts[b][1]));
      return { a: clamp01(step(0.075, 0.035, d) + 0.42 * Math.exp(-d * 9) * step(1, 0.8, Math.hypot(x, y))), s: 1 };
    };
  };
  const round = (f: (r: number) => number): Painter => (x, y) => {
    const r = Math.hypot(x, y);
    return { a: f(r), h: 0, s: 1 };
  };
  return {
    glow: round((r) => clamp01(1 - r) ** 2.4),
    ember: round((r) => clamp01(step(0.42, 0.12, r) + 0.4 * clamp01(1 - r) ** 2.5)),
    streak: (x, y) => {
      const w = 0.32 * (0.25 + 0.75 * step(-1, 0.7, y)), d = Math.abs(x) / w;
      return { a: clamp01(Math.max(0, 1 - d) ** 1.6 * step(-1, 0.3, y) * step(1, 0.72, y)), s: 1 };
    },
    glint: (x, y) => {
      const r = Math.hypot(x, y), arm = (p: number, q: number) => Math.max(0, 1 - Math.abs(q)) ** 2 * Math.exp(-Math.abs(p) * (18 + 30 * Math.abs(q)));
      return { a: clamp01(arm(x, y) + arm(y, x) + 0.7 * Math.exp(-r * 9)) * step(1, 0.8, r), s: 1 };
    },
    ring: round((r) => clamp01(Math.exp(-(((r - 0.74) / 0.07) ** 2)) + 0.25 * Math.exp(-(((r - 0.7) / 0.18) ** 2)))),
    bubble: (x, y) => {
      const r = Math.hypot(x, y);
      return { a: clamp01(step(0.55, 0.84, r) ** 2 * step(0.92, 0.86, r) + 0.09 * step(0.9, 0.8, r) + Math.exp(-((x + 0.35) ** 2 + (y - 0.4) ** 2) * 40)), s: 1 };
    },
    drop: (x, y) => {
      const t = (y + 0.9) / 1.8, w = 0.4 * Math.sqrt(Math.max(0, 1 - t)) * step(-0.02, 0.25, t);
      return { a: inside(Math.abs(x) - w), h: 1 - (x / 0.4) ** 2, s: 0.6 + step(0.2, 0, Math.hypot(x + 0.12, y + 0.4)) + 0.3 * t };
    },
    flake: (x, y) => {
      const a = Math.atan2(y, x), r = Math.hypot(x, y), s = Math.abs(((a / (Math.PI / 3)) % 1 + 1) % 1 - 0.5) * (Math.PI / 3);
      const px = r * Math.cos(Math.PI / 6 - s), py = Math.abs(r * Math.sin(Math.PI / 6 - s));
      const d = Math.min(Math.max(py, px - 0.86), segment(px, py, 0.4, 0, 0.6, 0.18), segment(px, py, 0.62, 0, 0.78, 0.13));
      return { a: clamp01(step(0.05, 0.015, d) + 0.35 * Math.exp(-r * 4)), s: 1 };
    },
    smoke0: smoke(0), smoke1: smoke(1), smoke2: smoke(2), smoke3: smoke(3),
    petal: petal(0.56, 0.16), petal2: petal(0.4, 0), leaf: leaf(0.42, 0), leaf2: leaf(0.52, 1),
    feather: (x, y) => {
      const t = clamp01((y + 0.95) / 1.9), bend = x - 0.14 * Math.sin(t * 2.6) + 0.07;
      const half = t < 0.18 ? 0.018 : 0.27 * Math.sin(Math.PI * ((t - 0.18) / 0.82) ** 0.62) ** 0.7;
      const barb = Math.sin((y - Math.abs(bend) * 1.5) * 58) * 0.5 + 0.5, tear = n.at(y * 0.5 + 0.5, 0.3, 16) > 0.77 ? 0.12 : 0;
      return { a: inside(Math.max(Math.abs(bend) - half + tear * step(0.05, 0.2, Math.abs(bend)), Math.abs(y) - 0.95)), h: Math.abs(bend) + barb * 0.07, s: 0.72 + barb * 0.2 + Math.exp(-(bend * bend) / 0.0009) * 0.4 };
    },
    shard0: shard([[-0.28, -0.75], [-0.45, 0.1], [0.02, 0.95], [0.42, 0.2], [0.2, -0.85]], -0.05, 0.05),
    shard1: shard([[-0.6, -0.6], [-0.2, 0.7], [0.7, 0.1]], -0.1, 0.05),
    shard2: shard([[-0.14, -0.95], [-0.22, 0.3], [0.05, 0.95], [0.2, -0.1]], 0, 0.05),
    chip0: chip(1), chip1: chip(2),
    coin: (x, y) => {
      const r = Math.hypot(x, y), star = Math.abs(Math.atan2(y, x) / (TAU / 6) - Math.round(Math.atan2(y, x) / (TAU / 6)));
      return { a: inside(r - 0.88), h: step(0.88, 0.78, r) * 0.2 + step(0.7, 0.76, r) * 0.3 + step(0.55, 0.45, r + star * 0.7) * 0.4, s: 0.95 };
    },
    paper: (x, y) => ({ a: inside(Math.max(Math.abs(x) - 0.45, Math.abs(y) - 0.85)), h: Math.sin(y * 3) * 0.35, s: 0.95 }),
    moth: winged([[0.04, 0.25], [0.35, 0.72], [0.85, 0.78], [0.93, 0.5], [0.7, 0.12], [0.42, -0.02], [0.66, -0.32], [0.58, -0.66], [0.32, -0.6], [0.04, -0.15]], 0.09, 0.5),
    bat: winged([[0.03, 0.22], [0.25, 0.3], [0.42, 0.52], [0.72, 0.42], [0.96, 0.06], [0.8, 0.08], [0.68, -0.12], [0.54, 0.02], [0.4, -0.2], [0.26, -0.06], [0.05, -0.3]], 0.1, 0.36),
    thorn: (x, y) => {
      const t = (y + 0.92) / 1.84, d = Math.abs(x + Math.sin(t * 2.6) * 0.18 - 0.1) - 0.24 * (1 - t) ** 0.8;
      return { a: inside(Math.max(d, Math.abs(y) - 0.92)), h: 1 - (d + 0.24) * 2, s: 0.6 + t * 0.7 };
    },
    ash: chip(3), wisp0: wisp(0), wisp1: wisp(1),
    star: (x, y) => {
      const r = Math.hypot(x, y), a = Math.atan2(y, x), k = Math.abs(((a / (TAU / 5) + 0.25) % 1 + 1) % 1 - 0.5) * 2;
      return { a: clamp01(inside(r - lerp(0.36, 0.86, k ** 1.4)) + 0.25 * Math.exp(-r * 3)), h: k * 0.3, s: 0.9 };
    },
    square: (x, y) => {
      const d = Math.max(Math.abs(x), Math.abs(y));
      return { a: clamp01(step(0.6, 0.52, d) * (0.45 + 0.55 * step(0.3, 0.5, d)) + 0.35 * step(1, 0.5, d) ** 2), s: 1 };
    },
    rune0: rune(), rune1: rune(), rune2: rune(), rune3: rune(), rune4: rune(), rune5: rune(), rune6: rune(), rune7: rune(),
  };
}

/** R shade (halved), GB normal, A alpha. */
function atlasTexture() {
  const C = 128, S = C * ATLAS, d = new Uint8Array(S * S * 4), all = painters(), h = new Float32Array(C * C);
  NAMES.forEach((name, cell) => {
    const ox = (cell % ATLAS) * C, oy = Math.floor(cell / ATLAS) * C;
    const p = all[name], dabs: Dab[] = [];
    for (let y = 0; y < C; y++) for (let x = 0; x < C; x++) {
      const dab = p(((x + 0.5) / C) * 2.08 - 1.04, ((y + 0.5) / C) * 2.08 - 1.04);
      dabs.push(dab);
      h[y * C + x] = dab.h ?? 0;
    }
    for (let y = 0; y < C; y++) for (let x = 0; x < C; x++) {
      const at = (yy: number, xx: number) => h[Math.min(C - 1, Math.max(0, yy)) * C + Math.min(C - 1, Math.max(0, xx))];
      const nx = (at(y, x - 1) - at(y, x + 1)) * C * 0.16, ny = (at(y - 1, x) - at(y + 1, x)) * C * 0.16;
      const l = Math.hypot(nx, ny, 1), i = ((oy + y) * S + ox + x) * 4, q = dabs[y * C + x];
      const edge = x < 2 || y < 2 || x > C - 3 || y > C - 3 ? 0 : 1;
      d[i] = 255 * clamp01((q.s ?? 1) * 0.5);
      d[i + 1] = 255 * ((nx / l) * 0.5 + 0.5);
      d[i + 2] = 255 * ((ny / l) * 0.5 + 0.5);
      d[i + 3] = 255 * clamp01(q.a) * edge;
    }
  });
  const t = texture(d, S, S, false);
  t.anisotropy = 1;
  return t;
}

/* ------------------------------------------------------ painted canvases -- */

type Draw = (g: CanvasRenderingContext2D) => void;
/** Rasterises strokes to one channel, bottom row first. The canvas is centred, y up, 1 unit = `unit` px. */
function raster(w: number, h: number, unit: number, draw: Draw) {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const g = c.getContext("2d", { willReadFrequently: true })!;
  g.fillStyle = "#000";
  g.fillRect(0, 0, w, h);
  g.setTransform(unit, 0, 0, -unit, w / 2, h / 2);
  g.lineCap = g.lineJoin = "round";
  g.fillStyle = g.strokeStyle = "#fff";
  draw(g);
  const src = g.getImageData(0, 0, w, h).data, out = new Float32Array(w * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) out[(h - 1 - y) * w + x] = src[(y * w + x) * 4] / 255;
  return out;
}
/** Three box passes: close to a gaussian and independent of canvas filter support. */
function blur(src: Float32Array, w: number, h: number, r: number) {
  let a = src.slice(), b = new Float32Array(src.length);
  const pass = (n: number, m: number, sn: number, sm: number) => {
    for (let j = 0; j < m; j++) {
      let sum = 0;
      const get = (i: number) => a[j * sm + Math.min(n - 1, Math.max(0, i)) * sn];
      for (let i = -r; i <= r; i++) sum += get(i);
      for (let i = 0; i < n; i++) {
        b[j * sm + i * sn] = sum / (2 * r + 1);
        sum += get(i + r + 1) - get(i - r);
      }
    }
    [a, b] = [b, a];
  };
  for (let k = 0; k < 3; k++) {
    pass(w, h, 1, w);
    pass(h, w, w, 1);
  }
  return a;
}
function pack(w: number, h: number, ...ch: (Float32Array | number)[]) {
  const d = new Uint8Array(w * h * 4);
  for (let i = 0; i < w * h; i++) for (let c = 0; c < 4; c++) {
    const v = ch[c] ?? 1;
    d[i * 4 + c] = 255 * clamp01(typeof v === "number" ? v : v[i]);
  }
  return texture(d, w, h, false);
}

/** Radial fracture: R crack, G wide glow, B plate shade, A narrow glow. */
function crackTexture() {
  const S = 512, r = new Rand(71);
  type P = [number, number];
  const runs: { pts: P[]; w: number }[] = [];
  const grow = (x: number, y: number, a: number, len: number, w: number, depth: number) => {
    const pts: P[] = [[x, y]];
    const n = Math.ceil(len / 0.06);
    for (let i = 0; i < n; i++) {
      a += r.range(-0.42, 0.42);
      x += Math.cos(a) * 0.06;
      y += Math.sin(a) * 0.06;
      pts.push([x, y]);
      if (depth < 3 && r.next() < 0.24) grow(x, y, a + r.sign() * r.range(0.5, 1.1), (len - i * 0.06) * r.range(0.35, 0.7), w * 0.55 * (1 - i / n) + 0.004, depth + 1);
    }
    runs.push({ pts, w });
  };
  for (let i = 0; i < 9; i++) grow(0, 0, (i / 9) * TAU + r.range(-0.25, 0.25), r.range(0.55, 0.95), 0.05, 0);
  const line = raster(S, S, S / 2, (g) => {
    for (const { pts, w } of runs) for (let i = 1; i < pts.length; i++) {
      g.lineWidth = Math.max(0.004, w * (1 - i / pts.length) ** 0.8);
      g.beginPath();
      g.moveTo(...pts[i - 1]);
      g.lineTo(...pts[i]);
      g.stroke();
    }
    for (let i = 0; i < 9; i++) {
      const a = (i / 9) * TAU, b = a + r.range(0.1, 0.25);
      g.beginPath();
      g.moveTo(0, 0);
      g.lineTo(Math.cos(a) * 0.13, Math.sin(a) * 0.13);
      g.lineTo(Math.cos(b) * 0.13, Math.sin(b) * 0.13);
      g.fill();
    }
  });
  const n = new Noise(8), shade = new Float32Array(S * S);
  for (let y = 0; y < S; y++) for (let x = 0; x < S; x++) shade[y * S + x] = n.fbm(x / S, y / S, 16, 4);
  const wide = blur(line, S, S, 14).map((v) => v * 3.2), near = blur(line, S, S, 3).map((v) => v * 1.6);
  return pack(S, S, line, wide, shade, near);
}

/** Carved sun disc: R height, G inlay that glows, B wear, A mask. */
function sunTexture() {
  const S = 512, U = S / 2;
  const ring = (g: CanvasRenderingContext2D, r: number, w: number, v: number) => {
    g.strokeStyle = `rgb(${v},${v},${v})`;
    g.lineWidth = w;
    g.beginPath();
    g.arc(0, 0, r, 0, TAU);
    g.stroke();
  };
  const spikes = (g: CanvasRenderingContext2D, n: number, r0: number, r1: number, half: number, v: number, off = 0) => {
    g.fillStyle = `rgb(${v},${v},${v})`;
    for (let i = 0; i < n; i++) {
      const a = ((i + off) / n) * TAU, p = (r: number, b: number): [number, number] => [Math.cos(a + b) * r, Math.sin(a + b) * r];
      g.beginPath();
      g.moveTo(...p(r0, -half));
      g.lineTo(...p(r1, 0));
      g.lineTo(...p(r0, half));
      g.fill();
    }
  };
  const blocks = (g: CanvasRenderingContext2D, n: number, r0: number, r1: number, half: number, v: number, off = 0) => {
    g.strokeStyle = `rgb(${v},${v},${v})`;
    g.lineCap = "butt";
    g.lineWidth = r1 - r0;
    for (let i = 0; i < n; i++) {
      const a = ((i + off) / n) * TAU;
      g.beginPath();
      g.arc(0, 0, (r0 + r1) / 2, a - half, a + half);
      g.stroke();
    }
  };
  const mask = raster(S, S, U, (g) => {
    spikes(g, 12, 0.66, 0.99, 0.16, 255);
    spikes(g, 12, 0.66, 0.86, 0.1, 255, 0.5);
    g.beginPath();
    g.arc(0, 0, 0.72, 0, TAU);
    g.fill();
  });
  const height = raster(S, S, U, (g) => {
    spikes(g, 12, 0.66, 0.96, 0.13, 130);
    spikes(g, 12, 0.7, 0.9, 0.05, 230);
    spikes(g, 12, 0.66, 0.83, 0.08, 150, 0.5);
    g.fillStyle = "rgb(120,120,120)";
    g.beginPath();
    g.arc(0, 0, 0.7, 0, TAU);
    g.fill();
    ring(g, 0.68, 0.035, 235);
    blocks(g, 24, 0.56, 0.635, 0.085, 200);
    blocks(g, 24, 0.58, 0.61, 0.03, 90);
    ring(g, 0.52, 0.03, 245);
    spikes(g, 16, 0.34, 0.49, 0.13, 190);
    spikes(g, 16, 0.36, 0.44, 0.06, 80);
    ring(g, 0.32, 0.04, 250);
    g.fillStyle = "rgb(165,165,165)";
    g.beginPath();
    g.arc(0, 0, 0.29, 0, TAU);
    g.fill();
    blocks(g, 8, 0.17, 0.25, 0.24, 215);
    g.fillStyle = "#fff";
    g.beginPath();
    g.arc(0, 0, 0.12, 0, TAU);
    g.fill();
  });
  const glow = raster(S, S, U, (g) => {
    ring(g, 0.645, 0.012, 255);
    ring(g, 0.545, 0.014, 255);
    ring(g, 0.3, 0.014, 255);
    spikes(g, 16, 0.37, 0.43, 0.05, 255);
    spikes(g, 12, 0.72, 0.8, 0.03, 200, 0.5);
    blocks(g, 24, 0.59, 0.6, 0.03, 255);
    blocks(g, 8, 0.2, 0.215, 0.18, 255);
    g.fillStyle = "#fff";
    g.beginPath();
    g.arc(0, 0, 0.09, 0, TAU);
    g.fill();
  });
  const h = blur(height, S, S, 1), g = blur(glow, S, S, 1);
  return pack(S, S, h, g, blur(glow, S, S, 9).map((v) => v * 1.7), blur(mask, S, S, 1));
}

/** Winged noblewoman seen from above. R body, G bright lines, B soft glow, A inner shade. Head up. */
function wraithTexture() {
  const W = 768, H = 480, U = 225;
  type P = [number, number];
  // Finger tips of the right wing, wrist outward, then the scalloped trailing edge.
  const wrist: P = [0.62, 0.52], tips: P[] = [[1.62, 0.6], [1.5, 0.02], [1.14, -0.36], [0.72, -0.5], [0.3, -0.42]];
  const wing = (g: CanvasRenderingContext2D, s: number) => {
    g.beginPath();
    g.moveTo(0.06 * s, 0.26);
    g.quadraticCurveTo(0.3 * s, 0.28, wrist[0] * s, wrist[1]);
    g.quadraticCurveTo(1.15 * s, 0.86, tips[0][0] * s, tips[0][1]);
    for (let i = 1; i < tips.length; i++) {
      const [ax, ay] = tips[i - 1], [bx, by] = tips[i];
      g.quadraticCurveTo(((ax + bx) / 2 - (ax + bx) * 0.07) * s, (ay + by) / 2 + 0.17, bx * s, by);
    }
    g.quadraticCurveTo(0.2 * s, -0.12, 0.04 * s, -0.1);
    g.closePath();
  };
  const gown = (g: CanvasRenderingContext2D) => {
    g.beginPath();
    g.moveTo(-0.1, 0.3);
    g.bezierCurveTo(-0.13, 0, -0.1, -0.2, -0.3, -0.62);
    const hem = [[-0.36, -0.98], [-0.22, -0.7], [-0.17, -1.03], [-0.07, -0.76], [0.02, -1.05], [0.1, -0.76], [0.2, -1.0], [0.23, -0.7], [0.37, -0.95], [0.3, -0.62]];
    for (const [x, y] of hem) g.lineTo(x, y);
    g.bezierCurveTo(0.1, -0.2, 0.13, 0, 0.1, 0.3);
    g.closePath();
  };
  const head = (g: CanvasRenderingContext2D) => {
    g.beginPath();
    g.ellipse(0, 0.47, 0.085, 0.115, 0, 0, TAU);
    g.closePath();
  };
  const crown = (g: CanvasRenderingContext2D) => {
    g.beginPath();
    g.moveTo(-0.075, 0.55);
    for (const [x, y] of [[-0.085, 0.635], [-0.045, 0.6], [-0.03, 0.675], [0, 0.615], [0.03, 0.675], [0.045, 0.6], [0.085, 0.635], [0.075, 0.55]]) g.lineTo(x, y);
    g.closePath();
  };
  /** Hair that streams back over the shoulders. */
  const hair = (g: CanvasRenderingContext2D) => {
    g.beginPath();
    g.moveTo(0, 0.6);
    g.bezierCurveTo(-0.17, 0.6, -0.11, 0.36, -0.2, 0.2);
    g.quadraticCurveTo(-0.16, 0.12, -0.21, -0.02);
    g.quadraticCurveTo(-0.08, 0.06, -0.06, 0.22);
    g.lineTo(0.06, 0.22);
    g.quadraticCurveTo(0.08, 0.06, 0.21, -0.02);
    g.quadraticCurveTo(0.16, 0.12, 0.2, 0.2);
    g.bezierCurveTo(0.11, 0.36, 0.17, 0.6, 0, 0.6);
    g.closePath();
  };
  /** Bare arms that reach along the wing bones. */
  const arms = (g: CanvasRenderingContext2D, w: number) => {
    g.lineWidth = w;
    for (const s of [-1, 1]) {
      g.beginPath();
      g.moveTo(0.07 * s, 0.24);
      g.quadraticCurveTo(0.3 * s, 0.2, 0.46 * s, 0.4);
      g.stroke();
    }
  };
  const body = raster(W, H, U, (g) => {
    for (const s of [-1, 1]) { wing(g, s); g.fill(); }
    for (const f of [gown, hair, head, crown]) { f(g); g.fill(); }
    arms(g, 0.055);
  });
  const lines = raster(W, H, U, (g) => {
    g.lineWidth = 0.009;
    for (const s of [-1, 1]) {
      wing(g, s);
      g.stroke();
      g.lineWidth = 0.015;
      for (const [x, y] of tips) {
        g.beginPath();
        g.moveTo(wrist[0] * s, wrist[1]);
        g.quadraticCurveTo((wrist[0] * 0.45 + x * 0.55) * s, (wrist[1] + y) / 2 + 0.1, x * s, y);
        g.stroke();
      }
      g.lineWidth = 0.009;
    }
    g.fillStyle = "#000";
    gown(g); g.fill(); g.stroke();
    g.lineWidth = 0.008;
    for (const x of [-0.2, -0.1, 0, 0.1, 0.2]) {
      g.beginPath();
      g.moveTo(x * 0.25, 0.1);
      g.quadraticCurveTo(x * 0.5, -0.4, x * 1.25, -0.85);
      g.stroke();
    }
    g.strokeStyle = "#fff";
    arms(g, 0.055);
    g.strokeStyle = "#000";
    arms(g, 0.03);
    g.strokeStyle = "#fff";
    g.lineWidth = 0.011;
    for (const f of [hair, crown]) { f(g); g.fill(); g.stroke(); }
    // Strands fall from the parting.
    g.lineWidth = 0.006;
    for (const x of [-0.13, -0.07, 0.07, 0.13]) {
      g.beginPath();
      g.moveTo(x * 0.15, 0.56);
      g.bezierCurveTo(x * 0.9, 0.52, x * 0.7, 0.32, x * 1.25, 0.12);
      g.stroke();
    }
  });
  return pack(W, H, blur(body, W, H, 1), lines, blur(body, W, H, 12), blur(body, W, H, 30));
}

/** 8 x 8 invented glyphs for the data rain. */
function glyphTexture() {
  const S = 256, C = S / 8, r = new Rand(404);
  const c = raster(S, S, 1, (g) => {
    g.lineCap = "square";
    g.lineWidth = 3.4;
    for (let i = 0; i < 64; i++) {
      const x = ((i % 8) + 0.5) * C - S / 2, y = (Math.floor(i / 8) + 0.5) * C - S / 2;
      const q = () => [x + (Math.floor(r.next() * 3) - 1) * 8, y + (Math.floor(r.next() * 3) - 1) * 9.5] as const;
      for (let k = 0; k < 3; k++) {
        const [ax, ay] = q(), [bx, by] = q();
        g.beginPath();
        g.moveTo(ax, ay);
        if (r.next() < 0.7) g.lineTo(bx, ay);
        g.lineTo(bx, by);
        g.stroke();
      }
      if (r.next() < 0.4) g.fillRect(x - 9, y + 8, 5, 5);
    }
  });
  return pack(S, S, c, blur(c, S, S, 2), 0, 1);
}

export interface Textures {
  noise: Texture;
  atlas: Texture;
  crack: Texture;
  sun: Texture;
  wraith: Texture;
  glyphs: Texture;
}
export const createTextures = (): Textures => ({
  noise: noiseTexture(), atlas: atlasTexture(), crack: crackTexture(),
  sun: sunTexture(), wraith: wraithTexture(), glyphs: glyphTexture(),
});
