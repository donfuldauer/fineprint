// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { BufferAttribute, BufferGeometry, DataTexture, LinearFilter, LinearMipmapLinearFilter, RepeatWrapping, RGBAFormat, UnsignedByteType } from "three";

export const HALF_W = 0.5, HALF_H = 0.7, RADIUS = 0.055, CHAMFER = 0.15, BEVEL = 0.015, THICK = 0.021;

/** Outline of the card at a given inset, counter-clockwise. */
function outline(token: boolean, d: number): [number, number][] {
  const w = HALF_W - d, h = HALF_H - d, out: [number, number][] = [];
  if (token) {
    const c = CHAMFER - d * (2 - Math.SQRT2), soft = 0.018;
    // Each cut corner keeps two softened points so the rim catches light.
    for (const [x, y, ax, ay, bx, by] of [
      [w, h - c, 0, -1, -Math.SQRT1_2, Math.SQRT1_2], [w - c, h, Math.SQRT1_2, -Math.SQRT1_2, -1, 0],
      [-w + c, h, 1, 0, -Math.SQRT1_2, -Math.SQRT1_2], [-w, h - c, Math.SQRT1_2, Math.SQRT1_2, 0, -1],
      [-w, -h + c, 0, 1, Math.SQRT1_2, -Math.SQRT1_2], [-w + c, -h, -Math.SQRT1_2, Math.SQRT1_2, 1, 0],
      [w - c, -h, -1, 0, Math.SQRT1_2, Math.SQRT1_2], [w, -h + c, -Math.SQRT1_2, -Math.SQRT1_2, 0, 1],
    ]) out.push([x + ax * soft, y + ay * soft], [x + bx * soft, y + by * soft]);
    return out;
  }
  const r = RADIUS - d, n = 6;
  for (const [cx, cy, a] of [[w - r, h - r, 0], [-w + r, h - r, 1], [-w + r, -h + r, 2], [w - r, -h + r, 3]])
    for (let i = 0; i <= n; i++) {
      const t = ((a + i / n) * Math.PI) / 2;
      out.push([cx + Math.cos(t) * r, cy + Math.sin(t) * r]);
    }
  return out;
}

/**
 * Card body with a bevelled edge. The vertex shader keeps corners round when a mesh is scaled
 * from card to tile, so one geometry serves every shape.
 */
export function bodyGeometry(token: boolean): BufferGeometry {
  const position: number[] = [], normal: number[] = [], index: number[] = [];
  const ring = (d: number, z: number, out: number, up: number) => {
    const at = position.length / 3, points = outline(token, d), n = points.length;
    points.forEach(([x, y], i) => {
      const [ax, ay] = points[(i + n - 1) % n], [bx, by] = points[(i + 1) % n];
      const l = Math.hypot(bx - ax, by - ay) || 1;
      position.push(x, y, z);
      normal.push(((by - ay) / l) * out, (-(bx - ax) / l) * out, up);
    });
    return [at, n];
  };
  const cap = (d: number, z: number, up: number) => {
    const [at, n] = ring(d, z, 0, up), centre = position.length / 3;
    position.push(0, 0, z);
    normal.push(0, 0, up);
    for (let i = 0; i < n; i++) {
      const j = (i + 1) % n;
      if (up > 0) index.push(centre, at + i, at + j); else index.push(centre, at + j, at + i);
    }
  };
  const wall = ([a, n]: number[], [b]: number[]) => {
    for (let i = 0; i < n; i++) {
      const j = (i + 1) % n;
      index.push(a + i, b + i, b + j, a + i, b + j, a + j);
    }
  };
  const S = Math.SQRT1_2;
  cap(BEVEL, THICK, 1);
  const top = ring(BEVEL, THICK, 0.5, 0.866), turn = ring(BEVEL * 0.28, THICK - BEVEL * 0.3, S, S), high = ring(0, THICK - BEVEL, 1, 0.12);
  const low = ring(0, -THICK + BEVEL, 1, -0.12), under = ring(BEVEL, -THICK, 0.5, -0.866);
  wall(top, turn);
  wall(turn, high);
  wall(high, low);
  wall(low, under);
  cap(BEVEL, -THICK, -1);
  const g = new BufferGeometry();
  g.setAttribute("position", new BufferAttribute(new Float32Array(position), 3));
  g.setAttribute("normal", new BufferAttribute(new Float32Array(normal), 3));
  g.setIndex(index);
  g.computeBoundingSphere();
  return g;
}

/* ------------------------------------------------------- shared noise -- */

/** Tiling 512 texture: R soft fbm, G ridged fbm, B distance to a crack network, A white noise. */
export function noiseTexture(): DataTexture {
  const N = 512, data = new Uint8Array(N * N * 4);
  const hash = (x: number, y: number, s: number) => {
    let h = Math.imul(x, 374761393) ^ Math.imul(y, 668265263) ^ Math.imul(s, 1274126177);
    h = Math.imul(h ^ (h >>> 13), 1274126177);
    return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
  };
  const octave = (freq: number, seed: number) => {
    const lattice = new Float32Array(freq * freq);
    for (let i = 0; i < lattice.length; i++) lattice[i] = hash(i % freq, (i / freq) | 0, seed);
    return (x: number, y: number) => {
      const u = (x / N) * freq, v = (y / N) * freq, i = Math.floor(u), j = Math.floor(v);
      let a = u - i, b = v - j;
      a = a * a * (3 - 2 * a);
      b = b * b * (3 - 2 * b);
      const i1 = (i + 1) % freq, j1 = (j + 1) % freq, r = j * freq, s = j1 * freq;
      return (lattice[r + i] * (1 - a) + lattice[r + i1] * a) * (1 - b) + (lattice[s + i] * (1 - a) + lattice[s + i1] * a) * b;
    };
  };
  const soft = [4, 8, 16, 32, 64].map((f, i) => octave(f, 11 + i)), rough = [5, 10, 20, 40, 80].map((f, i) => octave(f, 71 + i));
  const cells = 9;
  for (let y = 0; y < N; y++) for (let x = 0; x < N; x++) {
    let a = 0, b = 0, w = 0.5;
    for (let o = 0; o < 5; o++) {
      a += soft[o](x, y) * w;
      b += (1 - Math.abs(rough[o](x, y) * 2 - 1)) * w;
      w *= 0.5;
    }
    // Cracks: second minus first nearest site, bent by the noise.
    const u = (x / N) * cells + (a - 0.5) * 0.7, v = (y / N) * cells + (b - 0.5) * 0.7, i = Math.floor(u), j = Math.floor(v);
    let d1 = 9, d2 = 9;
    for (let q = -1; q <= 1; q++) for (let p = -1; p <= 1; p++) {
      const ci = (((i + p) % cells) + cells) % cells, cj = (((j + q) % cells) + cells) % cells;
      const d = Math.hypot(i + p + 0.1 + 0.8 * hash(ci, cj, 5) - u, j + q + 0.1 + 0.8 * hash(ci, cj, 6) - v);
      if (d < d1) { d2 = d1; d1 = d; } else if (d < d2) d2 = d;
    }
    const at = (y * N + x) * 4;
    data[at] = Math.min(255, Math.max(0, (a - 0.5) * 1.5 + 0.5) * 255);
    data[at + 1] = Math.min(255, b * 262);
    data[at + 2] = Math.min(255, (d2 - d1) * 420);
    data[at + 3] = hash(x, y, 99) * 255;
  }
  const t = new DataTexture(data, N, N, RGBAFormat, UnsignedByteType);
  t.wrapS = t.wrapT = RepeatWrapping;
  t.magFilter = LinearFilter;
  t.minFilter = LinearMipmapLinearFilter;
  t.generateMipmaps = true;
  t.needsUpdate = true;
  return t;
}
