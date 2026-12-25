// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  CanvasTexture, DataTexture, LinearFilter, LinearMipmapLinearFilter, NoColorSpace, RGBAFormat, SRGBColorSpace, Texture, UnsignedByteType,
} from "three";
import type { CardFace } from "../contracts";
import { canvas, hues } from "./palette";
import { paintPlaceholder } from "./placeholder";

/** Shares values by key. Unused ones stay warm until the limit, oldest leaves first. */
export class Pool<T> {
  private readonly all = new Map<string, { value: T; uses: number }>();
  constructor(private readonly limit: number, private readonly drop: (value: T) => void) {}
  take(key: string, make: () => T): T {
    let e = this.all.get(key);
    if (!e) e = { value: make(), uses: 0 };
    e.uses++;
    this.all.delete(key);
    this.all.set(key, e);
    return e.value;
  }
  has(key: string) { return this.all.has(key); }
  give(key: string) {
    const e = this.all.get(key);
    if (!e) return;
    e.uses = Math.max(0, e.uses - 1);
    let idle = 0;
    for (const x of this.all.values()) if (!x.uses) idle++;
    for (const [k, x] of this.all) {
      if (idle <= this.limit) break;
      if (x.uses) continue;
      this.drop(x.value);
      this.all.delete(k);
      idle--;
    }
  }
  clear() {
    for (const e of this.all.values()) this.drop(e.value);
    this.all.clear();
  }
}

export interface Art {
  art: Texture;
  depth: Texture;
  /** Stained glass: RGB pane color, A distance to the lead. Built when first needed. */
  cells?: Texture;
  source: CanvasImageSource;
  painted: boolean;
}

const base = import.meta.env.BASE_URL;
const missing = new Set<string>();
const image = async (url: string) => {
  const i = new Image();
  i.decoding = "async";
  i.src = url;
  await i.decode();
  return i;
};

function texture<T extends Texture>(t: T, color: boolean, anisotropy: number): T {
  t.colorSpace = color ? SRGBColorSpace : NoColorSpace;
  t.minFilter = LinearMipmapLinearFilter;
  t.magFilter = LinearFilter;
  t.generateMipmaps = true;
  t.anisotropy = anisotropy;
  t.needsUpdate = true;
  return t;
}

export const artKey = (f: CardFace) => (missing.has(f.art) || !legal(f.art) ? placeholderKey(f) : f.art);
export const placeholderKey = (f: CardFace) => "~" + JSON.stringify([f.art, f.name, hues(f), f.types, f.power, f.toughness, /\bflying\b/i.test(f.text)]);
/** Slugs come from card data, which is untrusted: only plain file names are fetched. */
const legal = (slug: string) => /^[a-z0-9][a-z0-9_-]{0,63}$/.test(slug) && !missing.has(slug);

/** Loads the illustration and its depth, or null when there is none. */
export async function loadArt(slug: string, anisotropy: number): Promise<Art | null> {
  if (!legal(slug)) return null;
  try {
    const [a, d] = await Promise.all([image(`${base}art/${slug}.webp`), image(`${base}art/${slug}.d.webp`)]);
    return { art: texture(new Texture(a), true, anisotropy), depth: texture(new Texture(d), false, 4), source: a, painted: true };
  } catch {
    missing.add(slug);
    return null;
  }
}
export function placeholderArt(face: CardFace, anisotropy: number): Art {
  const { art, depth } = paintPlaceholder(face);
  return { art: texture(new CanvasTexture(art), true, anisotropy), depth: texture(new CanvasTexture(depth), false, 4), source: art, painted: false };
}
export function dropArt(a: Art) {
  a.art.dispose();
  a.depth.dispose();
  a.cells?.dispose();
}

/**
 * Cuts the picture into glass panes that follow its shapes (superpixels), and measures the
 * distance to the nearest joint so the shader can lay lead of any width.
 */
export function cutGlass(art: Art): Texture {
  if (art.cells) return art.cells;
  const W = 288, H = 403, S = 25;
  const [, c] = canvas(W, H, true);
  c.drawImage(art.source, 0, 0, W, H);
  const px = c.getImageData(0, 0, W, H).data, n = W * H;
  const sites: { x: number; y: number; r: number; g: number; b: number }[] = [];
  for (let j = 0, y = S / 2; y < H; y += S * 0.88, j++) for (let x = j % 2 ? S : S / 2; x < W + S / 2; x += S) {
    const sx = Math.min(W - 1, x + Math.sin(x * 12.9 + y * 4.1) * 6), sy = Math.min(H - 1, Math.max(0, y + Math.sin(x * 3.7 + y * 9.3) * 6));
    const i = ((sy | 0) * W + (sx | 0)) * 4;
    sites.push({ x: sx, y: sy, r: px[i], g: px[i + 1], b: px[i + 2] });
  }
  const label = new Int16Array(n), best = new Float32Array(n);
  for (let round = 0; round < 6; round++) {
    best.fill(1e12);
    sites.forEach((s, id) => {
      const x0 = Math.max(0, (s.x - S * 1.5) | 0), x1 = Math.min(W, s.x + S * 1.5), y0 = Math.max(0, (s.y - S * 1.5) | 0), y1 = Math.min(H, s.y + S * 1.5);
      for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) {
        const i = y * W + x, q = i * 4, dr = px[q] - s.r, dg = px[q + 1] - s.g, db = px[q + 2] - s.b, dx = x - s.x, dy = y - s.y;
        const d = dr * dr + dg * dg * 1.6 + db * db * 0.8 + (dx * dx + dy * dy) * 7.5;
        if (d < best[i]) { best[i] = d; label[i] = id; }
      }
    });
    const sum = sites.map(() => [0, 0, 0, 0, 0, 0]);
    for (let i = 0; i < n; i++) {
      const s = sum[label[i]], q = i * 4;
      s[0] += i % W; s[1] += (i / W) | 0; s[2] += px[q]; s[3] += px[q + 1]; s[4] += px[q + 2]; s[5]++;
    }
    sum.forEach((s, k) => { if (s[5]) sites[k] = { x: s[0] / s[5], y: s[1] / s[5], r: s[2] / s[5], g: s[3] / s[5], b: s[4] / s[5] }; });
  }
  // Majority vote rounds ragged joints.
  for (let round = 0; round < 3; round++) {
    const from = label.slice();
    for (let y = 2; y < H - 2; y++) for (let x = 2; x < W - 2; x++) {
      const i = y * W + x, a = from[i];
      let same = 0, other = a, votes = 0;
      for (const o of [-W - 1, -W, -W + 1, -1, 1, W - 1, W, W + 1, -2, 2, -2 * W, 2 * W]) {
        const b = from[i + o];
        if (b === a) same++; else if (b === other) votes++; else if (!votes) { other = b; votes = 1; } else votes--;
      }
      if (same < 6 && other !== a) label[i] = other;
    }
  }
  // Slivers join the pane beside them.
  const seen = new Uint8Array(n), stack: number[] = [], part: number[] = [];
  for (let start = 0; start < n; start++) {
    if (seen[start]) continue;
    const own = label[start];
    let beside = own;
    part.length = 0;
    stack.push(start);
    seen[start] = 1;
    while (stack.length) {
      const i = stack.pop()!, x = i % W;
      part.push(i);
      for (const j of [x > 0 ? i - 1 : -1, x < W - 1 ? i + 1 : -1, i - W, i + W]) {
        if (j < 0 || j >= n) continue;
        if (label[j] !== own) beside = label[j]; else if (!seen[j]) { seen[j] = 1; stack.push(j); }
      }
    }
    if (part.length < 130) for (const i of part) label[i] = beside;
  }
  let far = new Float32Array(n).fill(99);
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
    const i = y * W + x;
    if ((x + 1 < W && label[i] !== label[i + 1]) || (y + 1 < H && label[i] !== label[i + W])) far[i] = 0;
  }
  const relax = (i: number, j: number, d: number) => { if (far[j] + d < far[i]) far[i] = far[j] + d; };
  for (let y = 1; y < H; y++) for (let x = 1; x < W - 1; x++) { const i = y * W + x; relax(i, i - 1, 1); relax(i, i - W, 1); relax(i, i - W - 1, 1.414); relax(i, i - W + 1, 1.414); }
  for (let y = H - 2; y >= 0; y--) for (let x = W - 2; x > 0; x--) { const i = y * W + x; relax(i, i + 1, 1); relax(i, i + W, 1); relax(i, i + W + 1, 1.414); relax(i, i + W - 1, 1.414); }
  // A little blur turns pixel steps into drawn curves.
  for (let round = 0; round < 3; round++) {
    const to = far.slice();
    for (let y = 1; y < H - 1; y++) for (let x = 1; x < W - 1; x++) {
      const i = y * W + x;
      to[i] = (far[i] * 4 + (far[i - 1] + far[i + 1] + far[i - W] + far[i + W]) * 2 + far[i - W - 1] + far[i - W + 1] + far[i + W - 1] + far[i + W + 1]) / 16;
    }
    far = to;
  }
  const data = new Uint8Array(n * 4);
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
    const i = y * W + x, o = ((H - 1 - y) * W + x) * 4, s = sites[label[i]];
    data[o] = s.r; data[o + 1] = s.g; data[o + 2] = s.b;
    data[o + 3] = Math.min(255, Math.max(0, far[i] - 0.45) * 24);
  }
  art.cells = texture(new DataTexture(data, W, H, RGBAFormat, UnsignedByteType), false, 4);
  return art.cells;
}
