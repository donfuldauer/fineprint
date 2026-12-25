// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { BoxGeometry, Color, Matrix4, Path, PlaneGeometry, Shape, Vector2, Vector3, type BufferGeometry } from "three";
import { bar, crown, frond, Leaves, limb, plate, pointedArch, rosette, Sculpt, sprout, turned, worn, boulder, type LeafStyle } from "../ziggurat/kit/geo";
import { fbm, rng } from "../ziggurat/kit/random";
import type { Spot } from "../ziggurat/kit/scene";

export const GROUND = -1.5;
type V3 = [number, number, number];
const C = (r: number, g: number, b: number) => new Color(r, g, b);
const STONE = 0x6d6a7c, PALE = 0x8a8698, DARK = 0x4a4857, IRON = 0x4b474d;

export const SKY = /* glsl */ `
  uniform float uMoon;
  vec3 sky(vec3 d) {
    vec3 at = normalize(vec3(0.375, 0.172, -1.0));
    float up = max(d.y, 0.0), m = dot(d, at);
    vec3 c = mix(vec3(0.46, 0.145, 0.175), vec3(0.150, 0.090, 0.225), smoothstep(0.0, 0.17, up));
    c = mix(c, vec3(0.020, 0.028, 0.085), smoothstep(0.12, 0.62, up));
    // Stars.
    vec2 g = d.xz / (0.35 + abs(d.y)) * 60.0; vec2 h = hash2(floor(g) + 300.0);
    c += vec3(0.8, 0.85, 1.0) * smoothstep(0.10, 0.0, length(fract(g) - 0.2 - 0.6 * h)) * step(0.955, hash1(floor(g) + 77.0)) * smoothstep(0.22, 0.5, up) * 1.4;
    // The moon: low, enormous, scarred.
    float r = acos(clamp(m, -1.0, 1.0)) / 0.118;
    vec3 x = normalize(cross(vec3(0.0, 1.0, 0.0), at)), y = cross(at, x);
    vec2 q = vec2(dot(d, x), dot(d, y)) / 0.118;
    c += vec3(0.62, 0.50, 0.68) * exp(-max(r - 1.0, 0.0) * 1.55) * 0.55 * uMoon + vec3(0.30, 0.20, 0.36) * exp(-max(r - 1.0, 0.0) * 0.36) * 0.45 * uMoon;
    float seas = smoothstep(0.45, 0.66, fbm(q * 1.5 + 12.0, 5)), pits = smoothstep(0.30, 0.05, cells(q * 2.3 + 40.0 + fbm(q * 4.0 + 9.0, 3) * 0.5, 512.0).x) * 0.13;
    vec3 face = vec3(0.50, 0.44, 0.42) * (1.0 - 0.52 * seas - pits) * (0.72 + 0.28 * sqrt(max(0.0, 1.0 - r * r)));
    c = mix(c, face * uMoon, smoothstep(1.0, 0.985, r));
    // Long bars of cloud, lit from behind.
    vec2 k = vec2(atan(d.x, -d.z) * 2.6, d.y * 15.0);
    float cloud = smoothstep(0.50, 0.74, fbm(k + vec2(5.0, 40.0), 5)) * smoothstep(0.015, 0.06, up) * smoothstep(0.62, 0.22, up);
    vec3 lit = mix(vec3(0.075, 0.045, 0.105), vec3(0.62, 0.36, 0.42), exp(-max(r - 0.6, 0.0) * 0.75) * uMoon);
    c = mix(c, lit, cloud * 0.82);
    return mix(c, vec3(0.030, 0.026, 0.045), smoothstep(0.01, -0.2, d.y));
  }`;

/** Tall windows in the direction of the moon, for the light they throw on the table. */
export const WINDOW_LIGHT = /* glsl */ `
  float lancet(vec2 p, float w, float s) {
    p.x = abs(p.x);
    float body = max(p.x - w, max(-p.y - s, p.y));
    float top = length(p - vec2(-w, 0.0)) - 2.0 * w; top = max(top, -p.y);
    return min(body, top);
  }
  void main() {
    vec2 p = (vUv - 0.5) * vec2(26.0, 20.0);
    p.x += p.y * 0.34;
    float o = 0.0;
    for (int i = -1; i <= 1; i++) {
      vec2 q = p - vec2(float(i) * 6.6, 0.0); q.y = -q.y;
      float big = lancet(q - vec2(0.0, 1.8), 2.45, 7.6);
      float bars = smoothstep(0.05, 0.20, abs(q.x));
      vec2 sub = vec2(abs(q.x) - 1.22, q.y - 0.4);
      float two = lancet(sub, 1.02, 7.0);
      float eye = length(q - vec2(0.0, 3.25)) - 0.92;
      float lead = smoothstep(0.03, 0.10, abs(mod(q.y + 20.0, 1.9) - 0.95));
      float open = max(smoothstep(0.14, -0.14, two) * lead, smoothstep(0.12, -0.12, eye) * smoothstep(0.02, 0.10, abs(abs(fract(atan(q.x, q.y - 3.25) / 6.28318 * 3.0) - 0.5) - 0.0)));
      o = max(o, open * smoothstep(0.1, -0.1, big) * bars);
    }
    gl_FragColor = vec4(vec3(o), 1.0);
  }`;

export const LEAVES: Record<"hedge" | "ivy" | "grass" | "rose" | "dark", LeafStyle> = {
  hedge: { length: 0.34, width: 0.2, belly: 0.42, droop: 0.5, fold: 0.25, segments: 2, base: C(0.012, 0.030, 0.018), tip: C(0.050, 0.092, 0.044) },
  ivy: { length: 0.3, width: 0.26, belly: 0.3, droop: 0.5, fold: 0.2, segments: 3, base: C(0.012, 0.032, 0.020), tip: C(0.055, 0.095, 0.045), vein: C(0.14, 0.19, 0.12) },
  grass: { length: 0.6, width: 0.05, belly: 0.3, droop: 1.0, fold: 0.3, segments: 3, base: C(0.020, 0.030, 0.024), tip: C(0.10, 0.12, 0.085) },
  rose: { length: 0.17, width: 0.19, belly: 0.68, droop: -0.9, fold: 0.25, segments: 3, base: C(0.10, 0.004, 0.012), tip: C(0.52, 0.018, 0.045), vein: C(0.30, 0.010, 0.030) },
  dark: { length: 0.5, width: 0.22, belly: 0.4, droop: 0.4, fold: 0.2, segments: 2, base: C(0.008, 0.016, 0.014), tip: C(0.028, 0.045, 0.036) },
};

/** A garden rose: a tight spiral that opens outward. */
export function roseHead(): Leaves {
  const out = new Leaves();
  for (let i = 0; i < 14; i++) {
    const k = i / 13, yaw = i * 2.39996, d = 0.012 + 0.075 * (1 - k);
    out.leaf(LEAVES.rose, sprout([Math.sin(yaw) * d, 0.0 + 0.03 * k, Math.cos(yaw) * d], yaw, 0.35 + 1.2 * k, 0, 1.12 - 0.55 * k), 0.12, 0.65 + 0.5 * (1 - k));
  }
  for (let i = 0; i < 5; i++) out.leaf({ length: 0.16, width: 0.05, segments: 2, droop: 1.2, base: C(0.03, 0.06, 0.03), tip: C(0.07, 0.12, 0.05) }, sprout([0, -0.01, 0], i * 1.257, 0.1), 0.1);
  return out;
}

export function plants() {
  const fern = new Leaves(), one = frond(0.9, 0.22, 9, 1.4, C(0.012, 0.030, 0.022), C(0.060, 0.095, 0.055)), r = rng(5);
  for (let i = 0; i < 6; i++) fern.stamp(one, sprout([0, 0, 0], i * 2.4, 0.5 + i * 0.1, 0, r.range(0.8, 1.1)), 0.8 + 0.3 * r());
  return {
    hedge: crown(170, 41, LEAVES.hedge, 0.9), dark: crown(170, 43, LEAVES.dark, 1.5),
    grass: rosette(LEAVES.grass, 11, 21, { pitch: [0.8, 1.4], size: [0.6, 1.2], bend: 0.6 }).build(), fern: fern.build(), rose: roseHead().build(),
  };
}

/** Ivy that climbs walls: strands of leaves on a plane with a normal along yaw. */
export function ivy(list: { at: V3; yaw: number; height: number; width: number; count: number }[]): BufferGeometry {
  const out = new Leaves(), r = rng(19), m = new Matrix4();
  for (const p of list) for (let i = 0; i < p.count; i++) {
    const k = r() ** 0.7, x = (r() - 0.5) * p.width * (1 - k * 0.6) + Math.sin(k * 7 + i) * 0.15, y = k * p.height;
    m.makeRotationY(p.yaw).setPosition(p.at[0] + Math.cos(p.yaw) * x, p.at[1] + y, p.at[2] - Math.sin(p.yaw) * x);
    m.multiply(new Matrix4().makeTranslation(0, 0, 0.04 + r() * 0.12)).multiply(new Matrix4().makeRotationZ(Math.PI + r.range(-1, 1))).multiply(new Matrix4().makeRotationX(-0.35 + r.range(-0.3, 0.3)));
    out.leaf(LEAVES.ivy, m.clone().scale(scale(r.range(0.7, 1.5))), 0.35, 0.65 + 0.5 * r());
  }
  return out.build();
}
const scale = (s: number) => new Vector3(s, s, s);

/** Wall panel with pointed openings. Lies in XY, faces +Z. */
export function arcade(bays: number, bay: number, height: number, open: number, springing: number, depth: number, sharp = 1): BufferGeometry {
  const w = bays * bay, s = new Shape([[-w / 2, 0], [w / 2, 0], [w / 2, height], [-w / 2, height]].map(([x, y]) => new Vector2(x, y)));
  for (let i = 0; i < bays; i++) {
    const x = -w / 2 + bay * (i + 0.5), hole = new Path(pointedArch(open, springing, sharp).getPoints(10).map((p) => p.clone().add(new Vector2(x, 0.02))));
    s.holes.push(hole);
  }
  return plate(s, depth, 0.05, 8);
}

/** Moulded ribs around one pointed opening. */
const rib = (width: number, straight: number, radius: number, sharp = 1) => {
  const pts = pointedArch(width, straight, sharp).getPoints(9);
  return bar(pts.slice(0, -1).map((p) => [p.x, p.y, 0] as V3), radius, 24, 5);
};

export function spire(s: Sculpt, x: number, y: number, z: number, w: number, h: number, color: number) {
  s.add(turned([[w * 0.72, 0], [w * 0.60, h * 0.18], [w * 0.30, h * 0.62], [w * 0.05, h], [0.001, h * 1.02]], 8), { at: [x, y, z], rot: [0, Math.PI / 8, 0], color, vary: 0.2 });
  // Crockets along the edges and a finial.
  for (let e = 0; e < 4; e++) for (let i = 0; i < 6; i++) {
    const k = 0.08 + i * 0.15, rad = w * 0.68 * (1 - k), a = Math.PI / 8 + (e * Math.PI) / 2;
    s.add(new BoxGeometry(w * 0.09, w * 0.16, w * 0.09), { at: [x + Math.sin(a) * rad, y + h * k, z + Math.cos(a) * rad], rot: [0.5, a, 0.4], color });
  }
  s.add(turned([[0.001, 0], [w * 0.1, w * 0.12], [w * 0.03, w * 0.2], [w * 0.14, w * 0.36], [0.001, w * 0.6]], 8), { at: [x, y + h, z], color });
}

/** Courtyard, cloister and cathedral. */
export function court(): { near: BufferGeometry; far: BufferGeometry; glass: BufferGeometry; place: Matrix4 } {
  const near = new Sculpt(), far = new Sculpt(), glass = new Sculpt(), r = rng(57);
  let seed = 1200;
  const floor = new PlaneGeometry(110, 70, 55, 46).rotateX(-Math.PI / 2).translate(0, 0, -20), pos = floor.attributes.position;
  for (let i = 0; i < pos.count; i++) pos.setY(i, GROUND + (fbm(pos.getX(i) * 0.3 + 9, 1, pos.getZ(i) * 0.3) - 0.5) * 0.35);
  floor.computeVertexNormals();
  near.add(floor, { color: 0x3b3945, moss: 0.25 });
  // Cobbles where the camera can see them, beside and behind the table.
  for (let i = 0; i < 150; i++) {
    const side = i % 3, x = side === 2 ? r.range(-13, 13) : (side ? 1 : -1) * r.range(9.6, 13), z = side === 2 ? r.range(-9.4, -7.6) : r.range(-8, 6);
    near.add(worn(r.range(0.4, 0.75), 0.3, r.range(0.35, 0.6), { r: 0.1, seed: seed++, seg: 0, chip: 0.4 }), { at: [x, GROUND + 0.09 + r() * 0.05, z], rot: [0, r() * 0.6 - 0.3, 0], color: r() < 0.5 ? DARK : STONE, vary: 0.35, ground: [GROUND - 0.05, GROUND + 0.18] });
  }
  // Plinths for the candles and other pieces.
  const plinth = (x: number, z: number, w: number, d: number, top: number, turn = 0) => {
    near.add(worn(w, top - GROUND + 0.2, d, { r: 0.05, seed: seed++, seg: 1.6 }), { at: [x, (top + GROUND) / 2 - 0.1, z], rot: [0, turn, 0], color: STONE, ground: [GROUND, -0.3], moss: 0.15 });
    near.add(worn(w + 0.12, 0.12, d + 0.12, { r: 0.04, seed: seed++ }), { at: [x, top - 0.02, z], rot: [0, turn, 0], color: PALE });
  };
  plinth(-9.72, -1.75, 0.8, 1.05, -0.12, 0.05);
  plinth(-9.66, 0.2, 0.7, 0.9, -0.18, -0.08);
  plinth(9.74, -1.75, 0.8, 1.0, -0.12, -0.06);
  plinth(9.62, 0.95, 0.66, 0.8, -0.18, 0.05);
  plinth(-10.95, -5.95, 1.9, 1.6, -0.25, 0.4);
  plinth(10.95, -6.05, 2.1, 1.5, -0.35, -0.38);
  // Headstones lean in the grass on the right.
  const stoneAt = (x: number, z: number, w: number, h: number, turn: number, lean: number) => near.add(plate(pointedArch(w, h, 0.72), 0.16, 0.035, 8), { at: [x, GROUND + 0.5, z], rot: [lean, turn, lean * 0.4], color: 0x7d7a8c, moss: 0.35, ground: [GROUND + 0.4, -0.2], vary: 0.25 });
  stoneAt(10.5, -3.2, 0.95, 1.05, -0.5, -0.1);
  stoneAt(12.0, -4.3, 0.85, 0.9, -0.3, 0.08);
  stoneAt(12.4, -1.0, 0.9, 1.0, -0.7, -0.05);
  stoneAt(-12.3, -4.4, 0.9, 1.0, 0.5, 0.06);
  stoneAt(-12.6, -0.9, 0.8, 0.9, 0.7, -0.1);
  for (let i = 0; i < 8; i++) near.add(boulder(i + 30, 0.6, 5), { at: [(i % 2 ? 1 : -1) * r.range(11, 13.5), GROUND + 0.05, r.range(-7, 6)], rot: [0, r() * 6, 0], scale: r.range(0.4, 0.9), color: DARK, moss: 0.4 });
  // Shepherd's crooks for the lanterns.
  for (const x of [-1, 1]) {
    const px = x * 11.05, z = x < 0 ? -3.35 : -0.9;
    near.add(bar([[px, GROUND, z], [px, 0.4, z], [px, 1.25, z], [px - x * 0.28, 1.68, z], [px - x * 0.75, 1.62, z], [px - x * 0.92, 1.30, z]], 0.045, 30, 7), { color: IRON, metal: 1 });
    near.add(bar([[px, 0.85, z], [px - x * 0.22, 1.12, z], [px - x * 0.46, 1.18, z], [px - x * 0.42, 1.34, z], [px - x * 0.30, 1.28, z]], 0.026, 18, 5), { color: IRON, metal: 1 });
    near.add(turned([[0.2, 0], [0.2, 0.08], [0.09, 0.16], [0.07, 0.3], [0.045, 0.36]], 8), { at: [px, GROUND + 0.1, z], color: IRON, metal: 1 });
  }

  // Cloister: a pierced wall across the back with an open gate, and wings to the sides.
  const wall = (x: number, z: number, bays: number, turn: number) => {
    const c = Math.cos(turn), sn = Math.sin(turn), bay = 3.1, w = bays * bay;
    const put = (lx: number, ly: number, lz: number): V3 => [x + lx * c + lz * sn, GROUND + ly, z - lx * sn + lz * c];
    near.add(arcade(bays, bay, 5.0, 2.1, 1.9, 0.6), { at: put(0, 0, 0), rot: [0, turn, 0], color: STONE, ground: [GROUND - 0.6, GROUND + 2], vary: 0.2, moss: 0.12 });
    near.add(worn(w + 0.3, 0.28, 0.95, { r: 0.05, seed: seed++, seg: 0.6 }), { at: put(0, 5.05, 0.3), rot: [0, turn, 0], color: PALE });
    near.add(worn(w + 0.2, 0.16, 0.8, { r: 0.04, seed: seed++, seg: 0.6 }), { at: put(0, 4.45, 0.35), rot: [0, turn, 0], color: PALE });
    for (let i = 0; i < bays; i++) {
      const lx = -w / 2 + bay * (i + 0.5);
      near.add(rib(2.12, 1.92, 0.085), { at: put(lx, 0, 0.68), rot: [0, turn, 0], color: PALE });
      near.add(rib(1.86, 1.92, 0.05), { at: put(lx, 0, 0.45), rot: [0, turn, 0], color: PALE });
      // Trefoil eye above each bay's shaft.
      near.add(bar([...Array(12)].map((_, k) => { const a = (k / 12) * 6.283, q = 0.26 + 0.09 * Math.cos(3 * a); return [Math.sin(a) * q, Math.cos(a) * q, 0] as V3; }), 0.035, 30, 5, true), { at: put(lx + bay / 2, 3.75, 0.66), rot: [0, turn, 0], color: PALE });
      for (let k = 0; k < 3; k++) near.add(worn(0.5, 0.42, 0.55, { r: 0.05, seed: seed++, seg: 0 }), { at: put(lx - bay / 2 + 0.52 + k * 1.03, 5.4, 0.3), rot: [0, turn, 0], color: STONE });
    }
    for (let i = 0; i <= bays; i++) {
      const lx = -w / 2 + bay * i;
      near.add(turned([[0.26, 0], [0.26, 0.18], [0.17, 0.28], [0.14, 0.4], [0.14, 1.65], [0.17, 1.72], [0.15, 1.78], [0.26, 2.0], [0.27, 2.1]], 10), { at: put(lx, 0, 0.72), color: PALE, ground: [GROUND, GROUND + 0.6] });
      near.add(worn(0.55, 5.9, 0.5, { r: 0.05, seed: seed++, seg: 0.8 }), { at: put(lx, 2.9, -0.2), rot: [0, turn, 0], color: STONE });
      spire(near, put(lx, 5.8, -0.1)[0], GROUND + 5.8, put(lx, 5.8, -0.1)[2], 0.55, 1.6, PALE);
    }
  };
  wall(-11.4, -12.6, 4, 0);
  wall(11.4, -12.6, 4, 0);
  wall(-17.4, -6.2, 4, Math.PI / 2);
  wall(17.4, -6.2, 4, -Math.PI / 2);
  // Gate piers with iron leaves standing open.
  for (const x of [-1, 1]) {
    near.add(worn(1.2, 7.2, 1.2, { r: 0.08, seed: seed++, seg: 1 }), { at: [x * 4.4, GROUND + 3.4, -12.3], color: STONE, ground: [GROUND, GROUND + 2] });
    near.add(worn(1.5, 0.3, 1.5, { r: 0.05, seed: seed++ }), { at: [x * 4.4, GROUND + 7.0, -12.3], color: PALE });
    spire(near, x * 4.4, GROUND + 7.1, -12.3, 1.1, 3.0, PALE);
    const gate = new Sculpt();
    for (let i = 0; i < 8; i++) {
      const lx = 0.2 + i * 0.34, h = 3.2 + 1.1 * Math.sin((i / 7) * Math.PI * 0.5);
      gate.add(turned([[0.03, 0], [0.03, h], [0.075, h + 0.06], [0.03, h + 0.12], [0.08, h + 0.24], [0.001, h + 0.5]], 5), { at: [lx, 0, 0], color: IRON, metal: 1 });
      if (i < 7) gate.add(bar([...Array(8)].map((_, k) => [Math.sin((k / 8) * 6.283) * 0.14, Math.cos((k / 8) * 6.283) * 0.14, 0] as V3), 0.02, 16, 4, true), { at: [lx + 0.17, 2.2, 0], color: IRON, metal: 1 });
    }
    for (const y of [0.25, 1.98, 2.42]) gate.add(new BoxGeometry(2.6, 0.06, 0.05), { at: [1.39, y, 0], color: IRON, metal: 1 });
    near.add(gate.build(), { at: [x * 3.75, GROUND + 0.1, -12.1], rot: [0, x < 0 ? -0.95 : Math.PI + 0.95, 0], color: IRON, metal: 1, vary: 0 });
  }

  // The cathedral.
  const cz = -40, by = -3;
  const box = (x: number, y: number, z: number, w: number, h: number, d: number, color = STONE, ground?: [number, number]) => far.add(worn(w, h, d, { r: 0.12, seed: seed++, seg: 0.35 }), { at: [x, by + y + h / 2, z], color, vary: 0.22, ground });
  box(0, 0, cz - 6, 15, 17, 12, STONE, [by, by + 9]);
  // Windows burn low and deep, brightest near the sill where the candles stand.
  const lit = (y0: number, h: number) => (p: Vector3, _n: Vector3, out: Color) => { const k = (p.y - y0) / h; out.setRGB(1.0 - 0.45 * k, 0.36 - 0.26 * k, 0.09 - 0.02 * k); };
  const mullion = (x: number, y: number, z: number, w: number, h: number) => {
    const n = w > 2 ? 3 : 1;
    for (let i = 0; i < n; i++) far.add(new BoxGeometry(0.1, h, 0.08), { at: [x + (i - (n - 1) / 2) * (w / (n + 1)), y + h / 2, z], color: DARK });
    for (let k = 1; k < h / 0.9; k++) far.add(new BoxGeometry(w * 0.98, 0.05, 0.06), { at: [x, y + k * 0.9, z], color: DARK });
  };
  const gable = new Shape();
  gable.moveTo(-7.9, 0); gable.lineTo(7.9, 0); gable.lineTo(0, 8.6); gable.closePath();
  far.add(plate(gable, 11, 0.2), { at: [0, by + 16.8, cz - 11.6], color: STONE });
  for (const x of [-1, 1]) far.add(bar([[x * 8.2, by + 16.7, cz + 0.2], [0, by + 25.9, cz + 0.2]], 0.28, 8, 6), { color: PALE });
  for (const x of [-1, 1]) {
    // Towers in three stages, then spires.
    box(x * 10.2, 0, cz - 2, 5.6, 14, 5.6, STONE, [by, by + 8]);
    box(x * 10.2, 13.9, cz - 2, 6.1, 0.6, 6.1, PALE);
    box(x * 10.2, 14.4, cz - 2, 4.9, 8.5, 4.9);
    box(x * 10.2, 22.8, cz - 2, 5.4, 0.6, 5.4, PALE);
    spire(far, x * 10.2, by + 23.3, cz - 2, 4.4, x < 0 ? 14.5 : 12.5, STONE);
    for (const a of [-1, 1]) for (const b of [-1, 1]) spire(far, x * 10.2 + a * 2.35, by + 23.2, cz - 2 + b * 2.35, 0.95, 4, PALE);
    // Buttresses.
    for (const a of [-1, 1]) for (let k = 0; k < 3; k++) box(x * 10.2 + a * 2.75, 0, cz + 0.9 - k * 0.0 + 0.2 - k * 0.32, 0.95, 6 + k * 4.2, 1.5 - k * 0.3, PALE, [by, by + 7]);
    for (let k = 0; k < 2; k++) {
      const wx = x * 10.2 + (k ? 1 : -1) * 1.05;
      glass.add(plate(pointedArch(1.05, 3.6), 0.02, 0), { at: [wx, by + 15.8, cz + 0.52], color: lit(by + 15.8, 5), glow: 0.75, vary: 0.4 });
      mullion(wx, by + 15.8, cz + 0.56, 1.05, 4.4);
      far.add(rib(1.25, 3.6, 0.13), { at: [wx, by + 15.7, cz + 0.55], color: PALE });
    }
    glass.add(plate(pointedArch(1.5, 4.6), 0.02, 0), { at: [x * 10.2, by + 6.2, cz + 0.86], color: lit(by + 6.2, 6), glow: 0.7, vary: 0.4 });
    mullion(x * 10.2, by + 6.2, cz + 0.9, 1.5, 5.8);
    far.add(rib(1.8, 4.6, 0.17), { at: [x * 10.2, by + 6.1, cz + 0.92], color: PALE });
    // Aisles with flying buttresses.
    box(x * 16.6, 0, cz - 8, 8, 8, 9, DARK, [by, by + 6]);
    for (let k = 0; k < 2; k++) {
      far.add(bar([[x * 12.6, by + 16 - k * 3, cz - 6 - k * 3], [x * 16, by + 14.4 - k * 3, cz - 6 - k * 3], [x * 19.6, by + 9.4 - k * 2, cz - 6 - k * 3]], 0.42, 14, 6), { color: STONE });
      box(x * 19.8, 0, cz - 6 - k * 3, 1.3, 11 - k * 2, 1.6, STONE, [by, by + 6]);
      spire(far, x * 19.8, by + 11 - k * 2, cz - 6 - k * 3, 1.2, 4, PALE);
    }
  }
  // Portal.
  for (let k = 0; k < 4; k++) far.add(rib(4.2 + k * 0.62, 3.0, 0.17), { at: [0, by, cz + 0.55 + k * 0.28], color: k % 2 ? PALE : STONE });
  glass.add(plate(pointedArch(3.9, 3.0), 0.02, 0), { at: [0, by, cz + 0.35], color: lit(by - 1, 7), glow: 0.8, vary: 0.3 });
  mullion(0, by, cz + 0.4, 3.9, 6.2);
  for (const x of [-1, 1]) far.add(bar([[x * 3.9, by + 4.4, cz + 1.7], [0, by + 9.4, cz + 1.7]], 0.22, 6, 6), { color: PALE });
  // Gallery of niches under the rose.
  for (let i = -5; i <= 5; i++) { far.add(rib(0.85, 1.3, 0.09), { at: [i * 1.15, by + 9.0, cz + 0.2], color: PALE }); glass.add(plate(pointedArch(0.7, 1.25), 0.02, 0), { at: [i * 1.15, by + 9.05, cz + 0.12], color: C(0.55, 0.16, 0.13), glow: 0.55, vary: 0.8 }); }
  // Frame of the rose window.
  for (const [q, t] of [[4.05, 0.26], [4.5, 0.16]]) far.add(bar([...Array(24)].map((_, k) => [Math.sin((k / 24) * 6.283) * q, Math.cos((k / 24) * 6.283) * q, 0] as V3), t, 72, 7, true), { at: [0, by + 15.4, cz + 0.45], color: PALE });
  // Town roofs and dead hills to the sides.
  for (let i = 0; i < 22; i++) {
    const side = i % 2 ? 1 : -1, x = side * r.range(24, 52), z = -r.range(38, 66), w = r.range(4, 8), h = r.range(6, 12);
    far.add(new BoxGeometry(w, h, 6), { at: [x, by + h / 2, z], color: DARK });
    const roof = new Shape(); roof.moveTo(-w * 0.58, 0); roof.lineTo(w * 0.58, 0); roof.lineTo(0, w * 0.95); roof.closePath();
    far.add(plate(roof, 6, 0.05), { at: [x, by + h, z - 3], color: 0x35313f });
    if (r() < 0.75) for (let k = 0; k < 2; k++) glass.add(new PlaneGeometry(0.5, 0.95), { at: [x + (k ? 1 : -1) * w * 0.2, by + h * r.range(0.45, 0.85), z + 3.05], color: C(1.0, 0.45, 0.14), glow: 0.8 });
  }
  // Broad steps lead up to the portal.
  for (let i = 0; i < 5; i++) far.add(new BoxGeometry(12 - i * 1.3, 0.32, 1.1), { at: [0, by + 0.1 + i * 0.26, cz + 6.4 - i * 0.95], color: i % 2 ? PALE : STONE });
  const place = new Matrix4().makeTranslation(0, GROUND - 0.1, -45).scale(new Vector3(0.7, 0.7, 0.7)).multiply(new Matrix4().makeTranslation(0, -by, -cz));
  const out = { near: near.build(), far: far.build().applyMatrix4(place), glass: glass.build().applyMatrix4(place), place };
  return out;
}

/** Bare trees whose twigs cut across the moon. */
export function deadTrees(): BufferGeometry {
  const s = new Sculpt(), r = rng(83);
  const grow = (p: Vector3, dir: Vector3, len: number, w: number, depth: number) => {
    const mid = p.clone().addScaledVector(dir, len * 0.5).add(new Vector3(r.range(-1, 1), r.range(-0.4, 0.6), r.range(-1, 1)).multiplyScalar(len * 0.13));
    const end = p.clone().addScaledVector(dir, len).add(new Vector3(r.range(-1, 1), 0.4, r.range(-1, 1)).multiplyScalar(len * 0.12));
    s.add(limb([p.toArray() as V3, mid.toArray() as V3, end.toArray() as V3], w, w * 0.62, { sides: depth > 2 ? 8 : 4, segments: depth > 1 ? 6 : 3, seed: r() * 50, knots: 0.6 }), { color: 0x2c2733, vary: 0.3 });
    if (!depth) return;
    const n = depth > 2 ? 3 : 2 + (r() < 0.45 ? 1 : 0);
    for (let i = 0; i < n; i++) {
      const turn = new Vector3(r.range(-1, 1), r.range(-0.15, 0.7), r.range(-1, 1)).normalize();
      grow(end, dir.clone().multiplyScalar(0.75).addScaledVector(turn, 0.72).normalize(), len * r.range(0.62, 0.82), w * 0.58, depth - 1);
    }
  };
  grow(new Vector3(-14.4, GROUND - 0.2, -9.6), new Vector3(0.12, 1, 0.05).normalize(), 3.9, 0.55, 5);
  grow(new Vector3(14.8, GROUND - 0.2, -10.2), new Vector3(-0.2, 1, 0.1).normalize(), 3.4, 0.5, 5);
  return s.build();
}

export function planting() {
  const r = rng(111), hedge: Spot[] = [], dark: Spot[] = [], grass: Spot[] = [], fern: Spot[] = [], roses: Spot[] = [];
  const tint = () => { const k = r.range(0.75, 1.3); return C(k, k, k * r.range(0.9, 1.2)); };
  const bush = (x: number, y: number, z: number, s: number, n: number) => {
    hedge.push({ at: [x, y, z], scale: s, yaw: r() * 6.28, tint: tint() });
    for (let i = 0; i < n; i++) {
      const a = r() * 6.28, e = r.range(0.35, 1.35), q = s * r.range(0.9, 1.02), k = r.range(0.75, 1.25);
      roses.push({ at: [x + Math.cos(a) * Math.cos(e) * q, y + Math.sin(e) * q * 0.92, z + Math.sin(a) * Math.cos(e) * q], scale: s * r.range(1.0, 1.7), yaw: r() * 6.28, tilt: r.range(0.2, 0.9), tint: C(k, k * r.range(0.8, 1.3), k) });
    }
  };
  // Rose hedges line both sides. Left deep, right broken by graves.
  for (let i = 0; i < 13; i++) { const z = -7.6 + i * 1.08; if (Math.abs(z + 5.9) > 1.2) bush(-r.range(11.3, 12.0), -0.85 + r.range(-0.1, 0.15), z, r.range(0.85, 1.1), 11); }
  for (let i = 0; i < 9; i++) { const z = -4.4 + i * 1.2; if (Math.abs(z + 3.2) > 0.9) bush(r.range(11.4, 12.2), -0.95 + r.range(-0.1, 0.15), z, r.range(0.75, 1.0), 10); }
  for (let i = 0; i < 15; i++) if (Math.abs(i - 7) > 1) bush(-13 + i * 1.86, -1.0, -9.9 - r() * 0.6, r.range(0.8, 1.05), 8);
  for (let i = 0; i < 46; i++) { const s = r() < 0.5 ? -1 : 1; grass.push({ at: [s * r.range(10.0, 13), GROUND + 0.05, r.range(-8, 6.5)], scale: r.range(0.7, 1.3), yaw: r() * 6.28, tint: tint() }); }
  for (let i = 0; i < 16; i++) { const s = i % 2 ? -1 : 1; fern.push({ at: [s * r.range(10.2, 11.4), GROUND + 0.1, r.range(-7.6, 5)], scale: r.range(0.7, 1.1), yaw: r() * 6.28, tint: tint() }); }
  // Yews: narrow, stacked crowns.
  for (const [x, z, h] of [[-8.2, -16.5, 7], [8.0, -16.5, 7.4], [-20, -17, 9], [20.5, -18, 9], [-13.5, -21, 8], [13.8, -21, 8.4], [-25, -30, 9], [25, -30, 10]])
    for (let i = 0; i < 5; i++) { const k = i / 4; dark.push({ at: [x + r.range(-0.1, 0.1), GROUND + 0.8 + k * h * 0.8, z], scale: 1.75 * (1 - k * 0.66), yaw: r() * 6.28, tint: tint() }); }
  return { hedge, dark, grass, fern, roses };
}
