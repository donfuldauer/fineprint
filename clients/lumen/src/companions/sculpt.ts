// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Sculpting. Characters are signed distance fields with smooth blends, meshed once with
// surface nets, plus a few bevelled parts. Everything ends up in one skinned geometry.
import {
  BufferAttribute, BufferGeometry, CatmullRomCurve3, Color, Euler, Matrix4, Quaternion, Vector3,
} from "three";
import type { Rig } from "./rig";

export type V3 = readonly [number, number, number];
export type V4 = readonly [number, number, number, number];

/** Surface of a part. Masks are free channels that the character's shader reads. */
export interface Paint {
  bone: string;
  color?: number;
  rough?: number;
  metal?: number;
  glow?: number;
  mask?: V4;
}

interface Prim {
  dist(x: number, y: number, z: number): number;
  c: V3;
  r: number;
  k: number;
  carve: boolean;
  paint: Paint;
}

interface Raw {
  position: number[];
  normal: number[];
  color: number[];
  surf: number[];
  mask: number[];
  skinIndex: number[];
  skinWeight: number[];
  index: number[];
}
const RAW = { position: 3, normal: 3, color: 3, surf: 4, mask: 4, skinIndex: 4, skinWeight: 4 } as const;

const linear = new Map<number, V3>();
function rgb(hex: number): V3 {
  let c = linear.get(hex);
  if (!c) {
    const k = new Color(hex);
    linear.set(hex, (c = [k.r, k.g, k.b]));
  }
  return c;
}

interface Placement {
  /** Blend distance with what is already there. */
  k?: number;
  rot?: V3;
  carve?: boolean;
}

/** One blended solid. */
export class Sculpt {
  readonly prims: Prim[] = [];

  private add(prim: Omit<Prim, "k" | "carve">, o: Placement = {}) {
    this.prims.push({ ...prim, k: o.k ?? 0.05, carve: o.carve ?? false });
    return this;
  }

  blob(c: V3, r: V3, paint: Paint, o: Placement = {}) {
    const [cx, cy, cz] = c;
    const m = o.rot ? new Matrix4().makeRotationFromEuler(new Euler(...o.rot)).transpose().elements : null;
    const [rx, ry, rz] = r;
    const least = Math.min(rx, ry, rz);
    return this.add({
      c, r: Math.max(rx, ry, rz), paint,
      dist(px, py, pz) {
        let x = px - cx, y = py - cy, z = pz - cz;
        if (m) {
          const a = m[0] * x + m[4] * y + m[8] * z, b = m[1] * x + m[5] * y + m[9] * z;
          z = m[2] * x + m[6] * y + m[10] * z;
          x = a;
          y = b;
        }
        x /= rx; y /= ry; z /= rz;
        const k0 = Math.hypot(x, y, z);
        const k1 = Math.hypot(x / rx, y / ry, z / rz);
        return k1 < 1e-6 ? -least : (k0 * (k0 - 1)) / k1;
      },
    }, o);
  }

  /** Round cone from a to b. `flat` above 1 thins it along z. */
  limb(a: V3, b: V3, ra: number, rb: number, paint: Paint, o: Placement & { flat?: number } = {}) {
    const f = o.flat ?? 1;
    const bx = b[0] - a[0], by = b[1] - a[1], bz = (b[2] - a[2]) * f;
    const ll = bx * bx + by * by + bz * bz, l = Math.sqrt(ll);
    return this.add({
      c: [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2, (a[2] + b[2]) / 2],
      r: l / 2 + Math.max(ra, rb), paint,
      dist(px, py, pz) {
        const x = px - a[0], y = py - a[1];
        // Thin around the axis, not around the origin.
        const t0 = Math.min(1, Math.max(0, (x * bx + y * by) / (bx * bx + by * by + 1e-6)));
        const z = f === 1 ? pz - a[2] : (pz - a[2] - (b[2] - a[2]) * t0) * f + bz * t0;
        const h = Math.min(1, Math.max(0, (x * bx + y * by + z * bz) / ll));
        // Smooth taper.
        const d = Math.hypot(x - bx * h, y - by * h, z - bz * h) - (ra + (rb - ra) * h);
        return f === 1 ? d : d / Math.sqrt(f);
      },
    }, o);
  }

  /** A faceted boulder: an ellipsoid cut by softened planes. */
  boulder(c: V3, r: V3, seed: number, paint: Paint, o: Placement & { cut?: number; soft?: number } = {}) {
    const next = random(seed);
    const planes: V4[] = [];
    const n = 16;
    for (let i = 0; i < n; i++) {
      const y = 1 - ((i + 0.5) / n) * 2, a = i * 2.39996 + next() * 0.7, s = Math.sqrt(1 - y * y);
      planes.push([Math.cos(a) * s, y, Math.sin(a) * s, (o.cut ?? 0.86) + next() * 0.09]);
    }
    const least = Math.min(...r), soft = o.soft ?? 0.07;
    // Moss asks for the rock below it at the same place.
    let mx = NaN, my = NaN, mz = NaN, md = 0;
    return this.add({
      c, r: Math.max(...r), paint,
      dist(px, py, pz) {
        if (px === mx && py === my && pz === mz) return md;
        const x = (px - c[0]) / r[0], y = (py - c[1]) / r[1], z = (pz - c[2]) / r[2];
        const k0 = Math.hypot(x, y, z);
        let d = k0 - 1;
        for (let i = 0; i < n; i++) {
          const q = planes[i], v = x * q[0] + y * q[1] + z * q[2] - q[3];
          if (v > d - soft) d = -smin(-d, -v, soft);
        }
        // Scale along the ray, so the shape keeps its proportions.
        const real = Math.hypot(px - c[0], py - c[1], pz - c[2]);
        [mx, my, mz] = [px, py, pz];
        return md = d * (k0 > 1e-4 ? real / k0 : least) * 0.9;
      },
    }, o);
  }

  ring(c: V3, big: number, small: number, paint: Paint, o: Placement & { squash?: V3 } = {}) {
    const m = o.rot ? new Matrix4().makeRotationFromEuler(new Euler(...o.rot)).transpose().elements : null;
    const [sx, sy] = o.squash ?? [1, 1, 1];
    return this.add({
      c, r: big * Math.max(sx, sy) + small, paint,
      dist(px, py, pz) {
        let x = px - c[0], y = py - c[1], z = pz - c[2];
        if (m) {
          const a = m[0] * x + m[4] * y + m[8] * z, b = m[1] * x + m[5] * y + m[9] * z;
          z = m[2] * x + m[6] * y + m[10] * z;
          x = a;
          y = b;
        }
        return Math.hypot(Math.hypot(x / sx, y / sy) * Math.min(sx, sy) - big * Math.min(sx, sy), z) - small;
      },
    }, o);
  }

  custom(c: V3, r: number, dist: Prim["dist"], paint: Paint, o: Placement = {}) {
    return this.add({ c, r, dist, paint }, o);
  }

  at(x: number, y: number, z: number): number {
    let d = 10;
    for (const p of this.prims) {
      const far = Math.hypot(x - p.c[0], y - p.c[1], z - p.c[2]) - p.r * 1.05;
      if (p.carve) {
        if (far > p.k - d) continue;
        d = -smin(-d, p.dist(x, y, z), p.k);
      } else if (far < d + p.k) d = smin(d, p.dist(x, y, z), p.k);
    }
    return d;
  }
}

export function smin(a: number, b: number, k: number): number {
  if (k <= 0) return Math.min(a, b);
  const h = Math.max(k - Math.abs(a - b), 0) / k;
  return Math.min(a, b) - h * h * k * 0.25;
}

/** Small seeded generator (mulberry32). */
export function random(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export type Weights = (x: number, y: number, z: number) => [string, number][];

/** Collects parts, then bakes occlusion and returns one geometry. */
export class Assembly {
  private raw: Raw = { position: [], normal: [], color: [], surf: [], mask: [], skinIndex: [], skinWeight: [], index: [] };
  private solids: Sculpt[] = [];
  /** Occlusion strength. */
  shade = 1;

  constructor(private rig: Rig) {}

  private bones(weights: [string, number][]) {
    const top = weights.filter((w) => w[1] > 0.004).sort((a, b) => b[1] - a[1]).slice(0, 4);
    const sum = top.reduce((s, w) => s + w[1], 0);
    for (let i = 0; i < 4; i++) {
      this.raw.skinIndex.push(top[i] ? this.rig.index(top[i][0]) : 0);
      this.raw.skinWeight.push(top[i] ? top[i][1] / sum : 0);
    }
  }

  /** Meshes a solid with surface nets. `soft` is the skin blend width. */
  sculpt(s: Sculpt, cell: number, soft = 0.05) {
    this.solids.push(s);
    const lo = [9, 9, 9], hi = [-9, -9, -9];
    for (const p of s.prims) {
      if (p.carve) continue;
      for (let i = 0; i < 3; i++) {
        lo[i] = Math.min(lo[i], p.c[i] - p.r - cell * 3);
        hi[i] = Math.max(hi[i], p.c[i] + p.r + cell * 3);
      }
    }
    const [nx, ny, nz] = lo.map((l, i) => Math.ceil((hi[i] - l) / cell) + 1);
    const grid = new Float32Array(nx * ny * nz);
    const B = 6, reach = (B * cell * Math.sqrt(3)) / 2;
    for (let bz = 0; bz < nz; bz += B) for (let by = 0; by < ny; by += B) for (let bx = 0; bx < nx; bx += B) {
      const mid = s.at(lo[0] + (bx + B / 2) * cell, lo[1] + (by + B / 2) * cell, lo[2] + (bz + B / 2) * cell);
      const skip = Math.abs(mid) > reach * 1.8 + 0.02;
      for (let z = bz; z < Math.min(bz + B, nz); z++) for (let y = by; y < Math.min(by + B, ny); y++) {
        for (let x = bx; x < Math.min(bx + B, nx); x++) {
          grid[x + nx * (y + ny * z)] = skip ? mid : s.at(lo[0] + x * cell, lo[1] + y * cell, lo[2] + z * cell);
        }
      }
    }
    const ids = new Int32Array(grid.length).fill(-1);
    const { raw } = this;
    const at = (x: number, y: number, z: number) => x + nx * (y + ny * z);
    const corner = [0, 1, nx, nx + 1, nx * ny, nx * ny + 1, nx * ny + nx, nx * ny + nx + 1];
    const edges = [[0, 1], [2, 3], [4, 5], [6, 7], [0, 2], [1, 3], [4, 6], [5, 7], [0, 4], [1, 5], [2, 6], [3, 7]];
    const e = cell * 0.4;
    const n = new Vector3();
    const slope = (x: number, y: number, z: number, h: number) => n.set(
      s.at(x + h, y, z) - s.at(x - h, y, z), s.at(x, y + h, z) - s.at(x, y - h, z), s.at(x, y, z + h) - s.at(x, y, z - h),
    ).normalize();
    for (let z = 0; z < nz - 1; z++) for (let y = 0; y < ny - 1; y++) for (let x = 0; x < nx - 1; x++) {
      const i = at(x, y, z);
      let sx = 0, sy = 0, sz = 0, count = 0;
      for (const [a, b] of edges) {
        const da = grid[i + corner[a]], db = grid[i + corner[b]];
        if (da < 0 === db < 0) continue;
        const t = da / (da - db);
        sx += (a & 1) + ((b & 1) - (a & 1)) * t;
        sy += ((a >> 1) & 1) + (((b >> 1) & 1) - ((a >> 1) & 1)) * t;
        sz += (a >> 2) + ((b >> 2) - (a >> 2)) * t;
        count++;
      }
      if (!count) continue;
      let px = lo[0] + (x + sx / count) * cell, py = lo[1] + (y + sy / count) * cell, pz = lo[2] + (z + sz / count) * cell;
      for (let k = 0; k < 2; k++) {
        slope(px, py, pz, e);
        const d = Math.max(-cell * 0.4, Math.min(cell * 0.4, s.at(px, py, pz)));
        px -= n.x * d; py -= n.y * d; pz -= n.z * d;
      }
      ids[i] = raw.position.length / 3;
      slope(px, py, pz, cell * 0.6);
      raw.position.push(px, py, pz);
      raw.normal.push(n.x, n.y, n.z);
      this.paint(s, px, py, pz, soft, cell);
    }
    const quad = (a: number, b: number, c: number, d: number, flip: boolean) => {
      if (a < 0 || b < 0 || c < 0 || d < 0) return;
      const { position: p } = raw;
      const long = (i: number, j: number) => Math.hypot(p[i * 3] - p[j * 3], p[i * 3 + 1] - p[j * 3 + 1], p[i * 3 + 2] - p[j * 3 + 2]);
      if (flip) [b, d] = [d, b];
      if (long(a, c) < long(b, d)) raw.index.push(a, b, c, a, c, d);
      else raw.index.push(a, b, d, b, c, d);
    };
    for (let z = 1; z < nz - 1; z++) for (let y = 1; y < ny - 1; y++) for (let x = 1; x < nx - 1; x++) {
      const i = at(x, y, z), inside = grid[i] < 0;
      if (inside !== grid[i + 1] < 0) quad(ids[at(x, y - 1, z - 1)], ids[at(x, y, z - 1)], ids[i], ids[at(x, y - 1, z)], !inside);
      if (inside !== grid[i + nx] < 0) quad(ids[at(x - 1, y, z - 1)], ids[at(x - 1, y, z)], ids[i], ids[at(x, y, z - 1)], !inside);
      if (inside !== grid[i + nx * ny] < 0) quad(ids[at(x - 1, y - 1, z)], ids[at(x, y - 1, z)], ids[i], ids[at(x - 1, y, z)], !inside);
    }
    return this;
  }

  private paint(s: Sculpt, x: number, y: number, z: number, soft: number, cell: number) {
    const near = s.prims.filter((p) => !p.carve).map((p) => [p, p.dist(x, y, z)] as const);
    const least = Math.min(...near.map((p) => p[1]));
    const skin = new Map<string, number>();
    const c = [0, 0, 0], u = [0, 0, 0], m = [0, 0, 0, 0];
    let sum = 0;
    for (const [p, d] of near) {
      const over = d - least;
      if (over > soft * 6) continue;
      const w = Math.exp(-over / soft);
      skin.set(p.paint.bone, (skin.get(p.paint.bone) ?? 0) + w);
      const k = Math.exp(-over / (cell * 0.45));
      if (k < 1e-4) continue;
      sum += k;
      const t = rgb(p.paint.color ?? 0xffffff);
      for (let i = 0; i < 3; i++) c[i] += t[i] * k;
      u[0] += (p.paint.rough ?? 0.6) * k;
      u[1] += (p.paint.metal ?? 0) * k;
      u[2] += (p.paint.glow ?? 0) * k;
      for (let i = 0; i < 4; i++) m[i] += (p.paint.mask?.[i] ?? 0) * k;
    }
    this.raw.color.push(...c.map((v) => v / sum));
    this.raw.surf.push(...u.map((v) => v / sum), 1);
    this.raw.mask.push(...m.map((v) => v / sum));
    this.bones([...skin]);
  }

  /** Adds an ordinary geometry in rest space. It is consumed. `local` gives masks from its own coordinates. */
  part(g: BufferGeometry, paint: Paint, o: { at?: V3; rot?: V3; scale?: V3 | number; weights?: Weights; local?: (x: number, y: number, z: number) => V4 } = {}) {
    const before = g.getAttribute("position"), masks: V4[] | null = o.local ? [] : null;
    if (masks) for (let i = 0; i < before.count; i++) masks.push(o.local!(before.getX(i), before.getY(i), before.getZ(i)));
    const s = typeof o.scale === "number" ? [o.scale, o.scale, o.scale] : (o.scale ?? [1, 1, 1]);
    g.applyMatrix4(new Matrix4().compose(
      new Vector3(...(o.at ?? [0, 0, 0])), new Quaternion().setFromEuler(new Euler(...(o.rot ?? [0, 0, 0]))), new Vector3(s[0], s[1], s[2]),
    ));
    const mirrored = s[0] * s[1] * s[2] < 0;
    const { raw } = this, base = raw.position.length / 3;
    const p = g.getAttribute("position"), n = g.getAttribute("normal");
    for (let i = 0; i < p.count; i++) {
      const x = p.getX(i), y = p.getY(i), z = p.getZ(i);
      raw.position.push(x, y, z);
      raw.normal.push(n.getX(i), n.getY(i), n.getZ(i));
      raw.color.push(...rgb(paint.color ?? 0xffffff));
      raw.surf.push(paint.rough ?? 0.6, paint.metal ?? 0, paint.glow ?? 0, 1);
      raw.mask.push(...(masks?.[i] ?? paint.mask ?? [0, 0, 0, 0]));
      this.bones(o.weights?.(x, y, z) ?? [[paint.bone, 1]]);
    }
    const count = g.index ? g.index.count : p.count;
    const get = (i: number) => base + (g.index ? g.index.getX(i) : i);
    for (let i = 0; i < count; i += 3) {
      raw.index.push(get(i), get(i + (mirrored ? 2 : 1)), get(i + (mirrored ? 1 : 2)));
    }
    g.dispose();
    return this;
  }

  /** Occlusion from every solid goes to surf.w. */
  finish(): Baked {
    const { raw } = this;
    const steps = [0.02, 0.05, 0.1, 0.18, 0.3];
    for (let i = 0; i < raw.position.length / 3; i++) {
      const [x, y, z] = raw.position.slice(i * 3, i * 3 + 3), [a, b, c] = raw.normal.slice(i * 3, i * 3 + 3);
      let shade = 0, weight = 1, total = 0;
      for (const h of steps) {
        let d = 1;
        for (const s of this.solids) d = Math.min(d, s.at(x + a * h, y + b * h, z + c * h));
        shade += weight * Math.min(1, Math.max(0, (h - d) / h));
        total += weight;
        weight *= 0.82;
      }
      raw.surf[i * 4 + 3] = Math.max(0.2, 1 - (shade / total) * 1.1 * this.shade);
    }
    const data = Object.fromEntries(Object.keys(RAW).map((k) => {
      const v = raw[k as keyof typeof RAW];
      return [k, k === "skinIndex" ? new Uint16Array(v) : new Float32Array(v)];
    })) as Baked["data"];
    return { data, index: new Uint32Array(raw.index) };
  }
}

export interface Baked {
  data: Record<keyof typeof RAW, Float32Array | Uint16Array>;
  index: Uint32Array;
  extra?: Record<string, [values: Float32Array, size: number]>;
}

export function bufferGeometry(b: Baked): BufferGeometry {
  const g = new BufferGeometry();
  for (const [k, size] of Object.entries(RAW)) {
    const name = k === "surf" || k === "mask" ? "a" + k[0].toUpperCase() + k.slice(1) : k;
    g.setAttribute(name, new BufferAttribute(b.data[k as keyof typeof RAW], size));
  }
  for (const [name, [values, size]] of Object.entries(b.extra ?? {})) g.setAttribute(name, new BufferAttribute(values, size));
  g.setIndex(new BufferAttribute(b.index, 1));
  return g;
}

/** Bodies of flame for `flameMaterial`: tubes along a chain of bones and loose licks. */
export class Blaze {
  private readonly parts: Assembly;
  private readonly flame: number[] = [];
  private readonly root: number[] = [];
  constructor(rig: Rig) {
    this.parts = new Assembly(rig);
  }

  private static mesh(pos: number[], nor: number[], idx: number[]): BufferGeometry {
    const g = new BufferGeometry();
    g.setAttribute("position", new BufferAttribute(new Float32Array(pos), 3));
    g.setAttribute("normal", new BufferAttribute(new Float32Array(nor), 3));
    g.setIndex(idx);
    return g;
  }

  /** `bones` links named chain0, chain1 ... sit at the first points. `lively` scales the turbulence. */
  tube(points: V3[], radius: (u: number) => number, chain: string, bones: number, rows: number, around: number, lively: number, seed: number) {
    const curve = new CatmullRomCurve3(points.map((p) => new Vector3(...p)));
    const pos: number[] = [], nor: number[] = [], idx: number[] = [];
    const side = new Vector3(1, 0, 0), up = new Vector3(), t = new Vector3(), n = new Vector3(), c = new Vector3();
    for (let i = 0; i <= rows; i++) {
      const u = i / rows, r = radius(u), slope = (radius(Math.min(1, u + 0.01)) - radius(Math.max(0, u - 0.01))) / 0.02;
      curve.getPointAt(u, c);
      curve.getTangentAt(u, t);
      up.crossVectors(t, side).normalize();
      side.crossVectors(up, t).normalize();
      for (let j = 0; j < around; j++) {
        const w = (j / around) * Math.PI * 2;
        n.copy(side).multiplyScalar(Math.cos(w)).addScaledVector(up, Math.sin(w));
        pos.push(c.x + n.x * r, c.y + n.y * r, c.z + n.z * r);
        n.addScaledVector(t, -slope * 0.8).normalize();
        nor.push(n.x, n.y, n.z);
        this.flame.push(u, lively, seed, 0);
        this.root.push(c.x, c.y, c.z);
        if (i < rows) {
          const k = i * around, q = (j + 1) % around;
          idx.push(k + j, k + around + q, k + around + j, k + j, k + q, k + around + q);
        }
      }
    }
    this.parts.part(Blaze.mesh(pos, nor, idx), { bone: chain + "0" }, {
      weights: (x, y, z) => points.map((p, i) => [chain + Math.min(i, bones - 1), Math.exp(-Math.hypot(x - p[0], y - p[1], z - p[2]) / 0.06)]),
    });
  }

  /** One drop that is born at `at`, moves `way` (1 up, -1 down) and fades. */
  lick(at: V3, u: number, seed: number, bone: string, way: number, size = 1) {
    const pos: number[] = [], nor: number[] = [], idx: number[] = [], rows = 7, around = 8;
    for (let y = 0; y <= rows; y++) for (let j = 0; j < around; j++) {
      const v = y / rows, q = (j / around) * Math.PI * 2, r = size * 0.062 * Math.pow(Math.sin(Math.PI * Math.pow(v, 0.62)), 0.9);
      pos.push(at[0] + Math.cos(q) * r, at[1] + way * size * (v * 0.24 - 0.04), at[2] + Math.sin(q) * r);
      nor.push(Math.cos(q), way * (v - 0.35), Math.sin(q));
      this.flame.push(u, 1, seed, 1);
      this.root.push(...at);
      if (y < rows) {
        const k = y * around, n = (j + 1) % around;
        if (way > 0) idx.push(k + j, k + around + j, k + around + n, k + j, k + around + n, k + n);
        else idx.push(k + j, k + around + n, k + around + j, k + j, k + n, k + around + n);
      }
    }
    this.parts.part(Blaze.mesh(pos, nor, idx), { bone });
  }

  finish(): Baked {
    return { ...this.parts.finish(), extra: { aFlame: [new Float32Array(this.flame), 4], aRoot: [new Float32Array(this.root), 3] } };
  }
}

const done = new Map<string, Baked>();
/** The arrays are shared by every instance of a character, the GPU buffers are not. */
export function baked(id: string, build: () => Baked): BufferGeometry {
  let b = done.get(id);
  if (!b) done.set(id, (b = build()));
  return bufferGeometry(b);
}

/* ------------------------------------------------------------- shapes --- */

/** A pillow from a star-shaped outline in XY, thick along Z, then bent by `bend`. */
export function pillow(
  outline: (a: number) => [number, number],
  o: { depth: number; rings?: number; around?: number; edge?: number; bend?: (p: Vector3) => void },
): BufferGeometry {
  const rings = o.rings ?? 6, around = o.around ?? 28, edge = o.edge ?? 3;
  const pos: number[] = [], index: number[] = [];
  const v = new Vector3();
  const push = (x: number, y: number, z: number) => {
    v.set(x, y, z);
    o.bend?.(v);
    pos.push(v.x, v.y, v.z);
  };
  const side = (s: number) => {
    const base = pos.length / 3;
    push(0, 0, s * o.depth);
    for (let r = 1; r <= rings; r++) {
      // Denser toward the rim, where the bevel is.
      const k = Math.sin((r / rings) * Math.PI * 0.5);
      for (let i = 0; i < around; i++) {
        const [x, y] = outline((i / around) * Math.PI * 2);
        push(x * k, y * k, s * o.depth * Math.pow(Math.max(0, 1 - Math.pow(k, edge)), 0.5));
      }
    }
    for (let i = 0; i < around; i++) {
      const j = (i + 1) % around;
      const tri = (a: number, b: number, c: number) => index.push(base + a, base + (s > 0 ? b : c), base + (s > 0 ? c : b));
      tri(0, 1 + i, 1 + j);
      for (let r = 0; r < rings - 1; r++) {
        const a = 1 + r * around;
        tri(a + i, a + around + i, a + around + j);
        tri(a + i, a + around + j, a + j);
      }
    }
  };
  side(1);
  side(-1);
  const g = new BufferGeometry();
  g.setAttribute("position", new BufferAttribute(new Float32Array(pos), 3));
  g.setIndex(index);
  g.computeVertexNormals();
  return g;
}

/** Pointed leaf or feather outline: base at the origin, tip at (0, length). */
export const leaf = (width: number, length: number, belly = 0.45, point = 1) => (a: number): [number, number] => {
  // a = 0 at the tip.
  const s = (1 - Math.cos(a)) / 2, y = 1 - s;
  const w = Math.pow(Math.max(0, y < belly ? Math.sin((y / belly) * Math.PI * 0.5) : Math.cos(((y - belly) / (1 - belly)) * Math.PI * 0.5)), y < belly ? 0.7 : point);
  return [-Math.sign(Math.sin(a)) * w * width * 0.5, y * length - length * 0.5];
};
