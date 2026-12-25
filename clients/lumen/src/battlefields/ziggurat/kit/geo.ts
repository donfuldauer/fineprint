// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  BoxGeometry, BufferAttribute, BufferGeometry, Color, Euler, ExtrudeGeometry, LatheGeometry, Matrix4,
  Quaternion, Shape, Vector2, Vector3, CatmullRomCurve3, TubeGeometry,
} from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { clamp01, fbm, noise, rng, smooth } from "./random";

export interface Placed {
  at?: [number, number, number];
  rot?: [number, number, number];
  scale?: number | [number, number, number];
  color?: Color | number | ((p: Vector3, n: Vector3, out: Color) => void);
  /** Darkens from full at the first height to nothing at the second: painted contact shade. */
  ground?: [number, number];
  metal?: number;
  /** Emission as a multiple of the vertex color. */
  glow?: number;
  moss?: number;
  /** Maps a vertex to baked table coordinates (x, z, weight). */
  carve?: (p: Vector3, n: Vector3) => [number, number, number];
  /** Strength of random tint per part and across the part. */
  vary?: number;
}

const tmpColor = new Color(), P = new Vector3(), N = new Vector3();

/** Collects static parts into one geometry: one draw call for a whole world of stone, wood and iron. */
export class Sculpt {
  private parts: BufferGeometry[] = [];
  private seed = 1;

  add(source: BufferGeometry, o: Placed = {}): this {
    const g = source.index ? source.clone() : source.clone().setIndex([...Array(source.attributes.position.count).keys()]);
    for (const name of Object.keys(g.attributes)) if (name !== "position" && name !== "normal") g.deleteAttribute(name);
    g.clearGroups();
    const s = o.scale ?? 1;
    g.applyMatrix4(new Matrix4().compose(
      new Vector3(...(o.at ?? [0, 0, 0])), new Quaternion().setFromEuler(new Euler(...(o.rot ?? [0, 0, 0]))),
      Array.isArray(s) ? new Vector3(...s) : new Vector3(s, s, s)));
    const pos = g.attributes.position, nor = g.attributes.normal, n = pos.count;
    const color = new Float32Array(n * 3), fx = new Float32Array(n * 3), tuv = new Float32Array(n * 3);
    const base = typeof o.color === "function" ? null : new Color(o.color ?? 0xffffff);
    const vary = o.vary ?? 0.14, shade = 1 + (rng(this.seed++ * 7919)() - 0.5) * vary * 1.6;
    for (let i = 0; i < n; i++) {
      P.fromBufferAttribute(pos, i);
      N.fromBufferAttribute(nor, i);
      if (base) tmpColor.copy(base);
      else (o.color as (p: Vector3, n: Vector3, out: Color) => void)(P, N, tmpColor);
      let k = shade * (1 + (fbm(P.x * 0.9, P.y * 0.9, P.z * 0.9) - 0.5) * vary * 3);
      if (o.ground) k *= 0.32 + 0.68 * smooth(o.ground[0], o.ground[1], P.y);
      color.set([tmpColor.r * k, tmpColor.g * k, tmpColor.b * k], i * 3);
      fx.set([o.metal ?? 0, o.glow ?? 0, o.moss ?? 0], i * 3);
      if (o.carve) tuv.set(o.carve(P, N), i * 3);
    }
    g.setAttribute("color", new BufferAttribute(color, 3));
    g.setAttribute("fx", new BufferAttribute(fx, 3));
    g.setAttribute("tuv", new BufferAttribute(tuv, 3));
    this.parts.push(g);
    return this;
  }

  build(): BufferGeometry {
    const out = mergeGeometries(this.parts);
    for (const p of this.parts) p.dispose();
    this.parts = [];
    out.computeBoundingSphere();
    return out;
  }
}

/**
 * A worn block: rounded edges that catch light, chipped corners and a slightly wobbly body.
 * Origin at the centre. `seg` 0 makes a light version for paving and rubble.
 */
export function worn(w: number, h: number, d: number, o: { r?: number; seg?: number; chip?: number; seed?: number } = {}): BufferGeometry {
  const r = Math.min(o.r ?? 0.06, w / 2.2, h / 2.2, d / 2.2), chip = o.chip ?? 0.5, seed = o.seed ?? 0;
  const lite = o.seg === 0;
  const count = (l: number) => lite ? 3 : 4 + Math.min(6, Math.max(1, Math.round(l * (o.seg ?? 1.2))));
  const cx = count(w), cy = count(h), cz = count(d);
  const g = new BoxGeometry(1, 1, 1, cx, cy, cz);
  const pos = g.attributes.position, nor = g.attributes.normal;
  // Two rings of vertices share the rounded edge, the rest spread over the flat face.
  const remap = (v: number, c: number, l: number) => {
    const i = Math.round((v + 0.5) * c), half = l / 2;
    if (lite) return i === 0 ? -half : i === 1 ? -half + r : i === 2 ? half - r : half;
    if (i === 0) return -half;
    if (i === 1) return -half + r * 0.45;
    if (i === c) return half;
    if (i === c - 1) return half - r * 0.45;
    return -half + r + ((l - 2 * r) * (i - 2)) / (c - 4);
  };
  const q = new Vector3(), dir = new Vector3();
  for (let i = 0; i < pos.count; i++) {
    P.set(remap(pos.getX(i), cx, w), remap(pos.getY(i), cy, h), remap(pos.getZ(i), cz, d));
    q.set(Math.max(-w / 2 + r, Math.min(w / 2 - r, P.x)), Math.max(-h / 2 + r, Math.min(h / 2 - r, P.y)), Math.max(-d / 2 + r, Math.min(d / 2 - r, P.z)));
    dir.copy(P).sub(q);
    const edge = (Math.abs(dir.x) > 1e-5 ? 1 : 0) + (Math.abs(dir.y) > 1e-5 ? 1 : 0) + (Math.abs(dir.z) > 1e-5 ? 1 : 0);
    if (dir.lengthSq() > 1e-10) dir.normalize();
    else dir.fromBufferAttribute(nor, i);
    P.copy(q).addScaledVector(dir, r);
    const nx = P.x + seed * 3.7, nz = P.z + seed * 1.9;
    let move = (noise(nx * 2.2, P.y * 2.2, nz * 2.2) - 0.5) * r * 0.5;
    if (edge > 1) move -= smooth(0.55, 0.9, noise(nx * 3.1 + 7, P.y * 3.1, nz * 3.1)) * r * 1.9 * chip;
    P.addScaledVector(dir, move);
    pos.setXYZ(i, P.x, P.y, P.z);
    nor.setXYZ(i, dir.x, dir.y, dir.z);
  }
  return g;
}

/** Solid of revolution from (radius, height) pairs, in either order. The outside always faces out. */
export function turned(points: [number, number][], segments = 24): BufferGeometry {
  let area = 0;
  for (let i = 1; i < points.length; i++) area += (points[i][1] - points[i - 1][1]) * (points[i][0] + points[i - 1][0]);
  const flat = Math.abs(area) < 1e-9 && points[points.length - 1][0] > points[0][0];
  const list = area < 0 || flat ? [...points].reverse() : points;
  return new LatheGeometry(list.map(([x, y]) => new Vector2(Math.max(x, 0.0001), y)), segments);
}

/** Round bar through points. */
export const bar = (points: [number, number, number][], radius: number, segments = points.length * 6, sides = 6, closed = false) =>
  new TubeGeometry(new CatmullRomCurve3(points.map((p) => new Vector3(...p)), closed), segments, radius, sides, closed);

/** Tapered, wobbling bar for roots, branches and thorny stems. */
export function limb(points: [number, number, number][], from: number, to: number, o: { segments?: number; sides?: number; knots?: number; seed?: number } = {}) {
  const segments = o.segments ?? points.length * 5, sides = o.sides ?? 8;
  const g = bar(points, 1, segments, sides);
  const curve = new CatmullRomCurve3(points.map((p) => new Vector3(...p)));
  const pos = g.attributes.position, c = new Vector3();
  for (let i = 0; i <= segments; i++) {
    curve.getPointAt(i / segments, c);
    const k = i / segments, base = from + (to - from) * k;
    for (let j = 0; j <= sides; j++) {
      const at = i * (sides + 1) + j;
      P.fromBufferAttribute(pos, at).sub(c);
      const a = (j % sides) / sides;
      const size = base * (1 + (noise(k * points.length * 1.7 + (o.seed ?? 0), a * 4, a * 7) - 0.5) * (o.knots ?? 0.5));
      P.multiplyScalar(size).add(c);
      pos.setXYZ(at, P.x, P.y, P.z);
    }
  }
  g.computeVertexNormals();
  return g;
}

/** Bevelled plate cut from a shape, lying in XY with its face toward +Z. */
export const plate = (shape: Shape, depth: number, bevel = 0.02, curveSegments = 8) =>
  new ExtrudeGeometry(shape, { depth, bevelEnabled: bevel > 0, bevelSize: bevel, bevelThickness: bevel, bevelSegments: 2, curveSegments });

/** A pointed arch outline: width, height of the straight part. The apex is width * 0.866 above it. */
export function pointedArch(width: number, straight: number, sharp = 1): Shape {
  const s = new Shape(), h = width / 2, r = width * sharp;
  const top = Math.sqrt(Math.max(0.01, r * r - (r - h) * (r - h)));
  s.moveTo(-h, 0);
  s.lineTo(-h, straight);
  const a = Math.asin(top / r);
  s.absarc(-h + r, straight, r, Math.PI, Math.PI - a, true);
  s.absarc(h - r, straight, r, a, 0, true);
  s.lineTo(h, 0);
  s.closePath();
  return s;
}
export const archTop = (width: number, straight: number, sharp = 1) => {
  const r = width * sharp, h = width / 2;
  return straight + Math.sqrt(Math.max(0.01, r * r - (r - h) * (r - h)));
};

/** Irregular boulder. */
export function boulder(seed: number, squash = 0.75, detail = 10): BufferGeometry {
  const g = new BoxGeometry(1, 1, 1, detail, detail, detail);
  const pos = g.attributes.position;
  for (let i = 0; i < pos.count; i++) {
    P.fromBufferAttribute(pos, i);
    const flat = P.clone().multiplyScalar(0.9);
    P.normalize().multiplyScalar(0.62).lerp(flat, 0.45);
    const k = 0.82 + (fbm(P.x * 2 + seed * 7.3, P.y * 2, P.z * 2) - 0.5) * 0.9;
    pos.setXYZ(i, P.x * k, P.y * k * squash, P.z * k);
  }
  g.computeVertexNormals();
  return weldNormals(g);
}

/** Averages normals of coincident vertices so displaced boxes have no seams. */
export function weldNormals(g: BufferGeometry): BufferGeometry {
  const pos = g.attributes.position, nor = g.attributes.normal, map = new Map<string, Vector3>();
  const key = (i: number) => `${Math.round(pos.getX(i) * 2000)},${Math.round(pos.getY(i) * 2000)},${Math.round(pos.getZ(i) * 2000)}`;
  for (let i = 0; i < pos.count; i++) {
    const k = key(i), sum = map.get(k);
    if (sum) sum.add(N.fromBufferAttribute(nor, i));
    else map.set(k, new Vector3().fromBufferAttribute(nor, i));
  }
  for (let i = 0; i < pos.count; i++) {
    N.copy(map.get(key(i))!).normalize();
    nor.setXYZ(i, N.x, N.y, N.z);
  }
  return g;
}

/* ---------------------------------------------------------------- foliage */

export interface LeafStyle {
  length: number;
  width: number;
  /** Where the blade is widest, 0 base .. 1 tip. */
  belly?: number;
  /** Radians of downward curl over the length. */
  droop?: number;
  /** Upward V fold of the blade. */
  fold?: number;
  /** Depth of cuts into the edge, 0..1, and their number. */
  cuts?: number;
  teeth?: number;
  segments?: number;
  stem?: number;
  base: Color;
  tip: Color;
  vein?: Color;
}

/** Raw triangles for foliage. `bend` is how far a vertex may sway. */
export class Leaves {
  private p: number[] = [];
  private n: number[] = [];
  private c: number[] = [];
  private b: number[] = [];
  private l: number[] = [];

  private push(p: Vector3, n: Vector3, c: Color, bend: number, s: number, k: number) {
    this.p.push(p.x, p.y, p.z);
    this.n.push(n.x, n.y, n.z);
    this.c.push(c.r, c.g, c.b);
    this.b.push(bend);
    this.l.push(s, k);
  }

  /** One blade. The frame maps +Y to the growth direction and +Z to the upper face. */
  leaf(style: LeafStyle, frame: Matrix4, bend = 1, shade = 1): this {
    const seg = style.segments ?? 6, droop = style.droop ?? 0.8, fold = style.fold ?? 0.25, belly = style.belly ?? 0.4;
    const vein = style.vein ?? style.tip, stem = style.stem ?? 0;
    const spine: { at: Vector3; up: Vector3; w: number; k: number }[] = [];
    const at = new Vector3(), step = style.length / seg;
    if (stem) at.set(0, stem, 0);
    for (let i = 0; i <= seg; i++) {
      const k = i / seg, a = droop * k * k;
      if (i) at.add(new Vector3(0, Math.cos(a) * step, -Math.sin(a) * step));
      const e = Math.pow(k, Math.log(0.5) / Math.log(belly));
      let w = Math.pow(Math.max(0, Math.sin(Math.PI * Math.min(1, e))), 0.75) * style.width * 0.5;
      if (style.cuts && i > 0 && i < seg && i % 2 === 0) w *= 1 - style.cuts;
      spine.push({ at: at.clone(), up: new Vector3(0, Math.sin(a), Math.cos(a)), w, k });
    }
    const normal = new Vector3(), side = new Vector3();
    const point = (i: number, s: number) => {
      const q = spine[i];
      // Cut edges sweep toward the tip, which reads as a split leaf.
      const sweep = style.cuts && i > 0 && i < seg && i % 2 ? step * 0.55 : 0;
      const v = new Vector3(s * q.w, Math.abs(s) * sweep, 0).add(q.at).addScaledVector(q.up, Math.abs(s) * q.w * fold);
      side.set(s * -fold, 0, 0);
      normal.copy(q.up).add(side).normalize();
      const col = new Color().lerpColors(style.base, style.tip, clamp01(q.k * 0.8 + Math.abs(s) * 0.35));
      if (s === 0) col.lerp(vein, 0.55);
      col.multiplyScalar(shade * (0.55 + 0.45 * smooth(0, 0.35, q.k)));
      return { v: v.applyMatrix4(frame), n: normal.clone().transformDirection(frame), c: col, b: bend * (0.15 + q.k * q.k), s, k: q.k };
    };
    const tri = (a: ReturnType<typeof point>, b: ReturnType<typeof point>, c: ReturnType<typeof point>) => {
      for (const x of [a, b, c]) this.push(x.v, x.n, x.c, x.b, x.s, x.k);
    };
    for (let i = 0; i < seg; i++) for (const s of [-1, 1]) {
      const a = point(i, 0), b = point(i, s), c = point(i + 1, s), d = point(i + 1, 0);
      if (s > 0) { if (i) tri(a, b, c); if (i < seg - 1) tri(a, c, d); }
      else { if (i) tri(a, c, b); if (i < seg - 1) tri(a, d, c); }
    }
    if (stem) {
      const w = style.width * 0.035 + 0.006, c = style.base;
      const q = (x: number, y: number) => ({ v: new Vector3(x, y, 0).applyMatrix4(frame), n: new Vector3(0, 0, 1).transformDirection(frame), c, b: bend * 0.05, s: 0, k: 0 });
      tri(q(-w, 0), q(w, 0), q(w * 0.7, stem));
      tri(q(-w, 0), q(w * 0.7, stem), q(-w * 0.7, stem));
    }
    return this;
  }

  /** Appends another set, transformed. */
  stamp(o: Leaves, m: Matrix4, shade = 1, bend = 1): this {
    for (let i = 0; i < o.b.length; i++) {
      P.fromArray(o.p, i * 3).applyMatrix4(m);
      N.fromArray(o.n, i * 3).transformDirection(m);
      this.p.push(P.x, P.y, P.z);
      this.n.push(N.x, N.y, N.z);
      this.c.push(o.c[i * 3] * shade, o.c[i * 3 + 1] * shade, o.c[i * 3 + 2] * shade);
      this.b.push(o.b[i] * bend);
      this.l.push(o.l[i * 2], o.l[i * 2 + 1]);
    }
    return this;
  }
  get triangles() { return this.b.length / 3; }

  build(): BufferGeometry {
    const g = new BufferGeometry();
    g.setAttribute("position", new BufferAttribute(new Float32Array(this.p), 3));
    g.setAttribute("normal", new BufferAttribute(new Float32Array(this.n), 3));
    g.setAttribute("color", new BufferAttribute(new Float32Array(this.c), 3));
    // Sway, then position on the blade: across -1..1 and along 0..1, for the veins.
    const bend = new Float32Array(this.b.length * 3);
    for (let i = 0; i < this.b.length; i++) bend.set([this.b[i], this.l[i * 2], this.l[i * 2 + 1]], i * 3);
    g.setAttribute("bend", new BufferAttribute(bend, 3));
    g.computeBoundingSphere();
    return g;
  }
}

/** Frame at a point whose +Y points along `yaw`/`pitch` (0 = horizontal, PI/2 = up), face upward. */
export function sprout(at: [number, number, number], yaw: number, pitch: number, roll = 0, scale = 1): Matrix4 {
  const y = new Vector3(Math.sin(yaw) * Math.cos(pitch), Math.sin(pitch), Math.cos(yaw) * Math.cos(pitch));
  const z = new Vector3(-Math.sin(yaw) * Math.sin(pitch), Math.cos(pitch), -Math.cos(yaw) * Math.sin(pitch));
  const x = new Vector3().crossVectors(y, z);
  const m = new Matrix4().makeBasis(x, y, z);
  if (roll) m.multiply(new Matrix4().makeRotationY(roll));
  m.scale(new Vector3(scale, scale, scale));
  return m.setPosition(...at);
}

/** Rosette of blades around a crown. */
export function rosette(style: LeafStyle, count: number, seed: number, o: { pitch?: [number, number]; size?: [number, number]; bend?: number } = {}): Leaves {
  const r = rng(seed), out = new Leaves(), [lo, hi] = o.pitch ?? [0.35, 1.25], [a, b] = o.size ?? [0.7, 1.1];
  for (let i = 0; i < count; i++) {
    const k = i / count, yaw = i * 2.39996 + r() * 0.5;
    out.leaf(style, sprout([Math.sin(yaw) * 0.03, 0, Math.cos(yaw) * 0.03], yaw, lo + (hi - lo) * k + r() * 0.12, (r() - 0.5) * 0.5, r.range(a, b)), o.bend ?? 1, 0.7 + 0.4 * k);
  }
  return out;
}

/** A frond with leaflets, for ferns and palms. */
export function frond(length: number, leaflet: number, pairs: number, droop: number, base: Color, tip: Color): Leaves {
  const out = new Leaves(), at = new Vector3(), step = length / pairs;
  const style: LeafStyle = { length: leaflet, width: leaflet * 0.34, segments: 2, droop: 0.5, fold: 0.15, base, tip };
  for (let i = 0; i < pairs; i++) {
    const k = i / (pairs - 1), a = droop * k * k;
    at.add(new Vector3(0, Math.cos(a) * step, -Math.sin(a) * step));
    const size = Math.sin(Math.PI * (0.12 + 0.83 * k)) ** 0.7;
    const lie = new Matrix4().makeRotationX(-a);
    for (const s of [-1, 1]) {
      const m = lie.clone().multiply(new Matrix4().makeRotationZ(-s * (1.25 - k * 0.65))).scale(new Vector3(size, size, size));
      m.setPosition(at);
      out.leaf(style, m, 0.3 + k, 0.75 + 0.3 * k);
    }
  }
  return out;
}

/** Ball of leaves with outward normals: the crown of a distant tree or a hedge. */
export function crown(count: number, seed: number, leaf: LeafStyle, squash = 0.75): BufferGeometry {
  const r = rng(seed), out = new Leaves(), m = new Matrix4(), dir = new Vector3(), up = new Vector3(0, 1, 0);
  for (let i = 0; i < count; i++) {
    const y = 1 - (1.7 * (i + 0.5)) / count, a = i * 2.39996, s = Math.sqrt(Math.max(0, 1 - y * y));
    dir.set(Math.cos(a) * s, y, Math.sin(a) * s);
    const lump = 0.72 + 0.42 * noise(dir.x * 2 + seed, dir.y * 2, dir.z * 2);
    const pos = dir.clone().multiplyScalar(lump);
    const face = dir.clone().addScaledVector(new Vector3(r() - 0.5, r() - 0.5, r() - 0.5), 0.9).normalize();
    const q = new Quaternion().setFromUnitVectors(new Vector3(0, 0, 1), face)
      .multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 0, 1), r() * 6.28));
    m.compose(pos, q, new Vector3(1, 1, 1).multiplyScalar(r.range(0.8, 1.3)));
    out.leaf(leaf, m, 0.5, 0.35 + 0.65 * smooth(-0.6, 0.8, y) * (0.6 + 0.6 * smooth(0.75, 1.1, lump)));
  }
  const g = out.build(), pos = g.attributes.position, nor = g.attributes.normal;
  for (let i = 0; i < pos.count; i++) {
    N.fromBufferAttribute(pos, i).normalize().addScaledVector(up, 0.25);
    N.lerp(P.fromBufferAttribute(nor, i), 0.25).normalize();
    nor.setXYZ(i, N.x, N.y, N.z);
    pos.setY(i, pos.getY(i) * squash);
  }
  g.computeBoundingSphere();
  return g;
}
