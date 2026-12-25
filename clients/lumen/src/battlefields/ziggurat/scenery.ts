// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { BoxGeometry, BufferGeometry, Color, Matrix4, PlaneGeometry, SphereGeometry } from "three";
import { crown, frond, Leaves, limb, rosette, Sculpt, sprout, turned, worn, boulder, type LeafStyle } from "./kit/geo";
import { fbm, noise, rng, smooth } from "./kit/random";
import type { Spot } from "./kit/scene";

export const GROUND = -1.5;
export const WATER = -0.42;

export const SKY = /* glsl */ `
  vec3 sky(vec3 d) {
    vec3 sun = normalize(vec3(-0.385, 0.205, -0.90));
    float up = max(d.y, 0.0), s = max(dot(d, sun), 0.0);
    vec3 c = mix(vec3(0.98, 0.52, 0.20), vec3(0.50, 0.54, 0.42), smoothstep(0.0, 0.26, up));
    c = mix(c, vec3(0.07, 0.22, 0.30), smoothstep(0.10, 0.62, up));
    c += vec3(1.5, 0.75, 0.22) * pow(s, 6.0) * 0.45 + vec3(1.0, 0.6, 0.27) * pow(s, 70.0) + vec3(2.4, 1.7, 0.8) * smoothstep(0.9988, 0.9994, s);
    vec2 q = d.xz / (up + 0.22);
    float cloud = smoothstep(0.50, 0.78, fbm(q * 1.3 + vec2(30.0, 60.0), 5)) * smoothstep(0.02, 0.18, up) * smoothstep(1.0, 0.5, up);
    c = mix(c, vec3(1.35, 0.92, 0.55) * (0.65 + 0.9 * pow(s, 3.0)), cloud * 0.55);
    // Below the horizon: warm bounce from leaves and limestone.
    return mix(c, vec3(0.13, 0.12, 0.05), smoothstep(0.02, -0.25, d.y));
  }`;

const C = (r: number, g: number, b: number) => new Color(r, g, b);
export const LEAVES: Record<"broad" | "banana" | "fern" | "grass" | "crown" | "vine", LeafStyle> = {
  broad: { length: 1.25, width: 0.8, belly: 0.34, droop: 1.15, fold: 0.28, cuts: 0.14, segments: 8, stem: 0.3, base: C(0.016, 0.060, 0.014), tip: C(0.075, 0.180, 0.030), vein: C(0.22, 0.32, 0.08) },
  banana: { length: 2.3, width: 0.62, belly: 0.42, droop: 1.5, fold: 0.35, segments: 8, stem: 0.35, base: C(0.030, 0.085, 0.014), tip: C(0.165, 0.235, 0.035), vein: C(0.42, 0.44, 0.12) },
  fern: { length: 0.3, width: 0.1, base: C(0.022, 0.075, 0.016), tip: C(0.12, 0.215, 0.035) },
  grass: { length: 0.7, width: 0.06, belly: 0.3, droop: 1.0, fold: 0.3, segments: 3, base: C(0.03, 0.07, 0.01), tip: C(0.20, 0.26, 0.05) },
  crown: { length: 0.62, width: 0.36, belly: 0.45, droop: 0.4, fold: 0.2, segments: 2, base: C(0.022, 0.060, 0.012), tip: C(0.115, 0.180, 0.028) },
  vine: { length: 0.26, width: 0.2, belly: 0.3, droop: 0.5, fold: 0.2, segments: 2, base: C(0.03, 0.085, 0.016), tip: C(0.13, 0.22, 0.03) },
};

/** Low table-side planting and distant tree crowns. */
export function plants() {
  const banana = rosette(LEAVES.banana, 7, 11, { pitch: [0.75, 1.4], size: [0.75, 1.1], bend: 1.3 });
  const fern = new Leaves(), one = frond(1.15, 0.3, 11, 1.5, LEAVES.fern.base, LEAVES.fern.tip), r = rng(5);
  for (let i = 0; i < 8; i++) fern.stamp(one, sprout([0, 0, 0], i * 2.4 + r() * 0.4, 0.45 + (i / 8) * 0.7, (r() - 0.5) * 0.3, r.range(0.75, 1.1)), 0.75 + 0.3 * r());
  return {
    broad: rosette(LEAVES.broad, 8, 3, { pitch: [0.35, 1.2], size: [0.65, 1.1] }).build(),
    banana: banana.build(), fern: fern.build(),
    grass: rosette(LEAVES.grass, 12, 21, { pitch: [0.8, 1.4], size: [0.6, 1.2], bend: 0.6 }).build(),
    crown: crown(190, 7, { ...LEAVES.crown, length: 0.48, width: 0.27 }), tuft: crown(88, 9, LEAVES.crown), canopy: crown(300, 19, { ...LEAVES.crown, length: 0.4, width: 0.22 }),
  };
}

/** Hanging vines, all in one geometry. */
export function vines(list: { at: [number, number, number]; length: number }[]): BufferGeometry {
  const out = new Leaves(), r = rng(77);
  for (const v of list) {
    const steps = Math.round(v.length / 0.17);
    let [x, y, z] = v.at;
    const lean = r.range(-0.03, 0.03);
    for (let i = 0; i < steps; i++) {
      const k = i / steps;
      y -= 0.17;
      x += lean + (r() - 0.5) * 0.05;
      z += (r() - 0.5) * 0.05;
      const size = r.range(0.7, 1.25) * (1 - 0.45 * k);
      out.leaf(LEAVES.vine, sprout([x, y, z], r() * 6.28, r.range(-0.7, 0.3), 0, size), 0.4 + 3.2 * k, 0.65 + 0.5 * r());
      const w = 0.018 * (1 - k * 0.5);
      out.leaf({ length: 0.2, width: w * 2.4, segments: 1, base: C(0.05, 0.045, 0.02), tip: C(0.05, 0.06, 0.02) }, new Matrix4().makeRotationX(Math.PI).setPosition(x, y + 0.19, z), 0.4 + 3.2 * k);
    }
  }
  return out.build();
}

const STONE = 0x9a8560, DARK = 0x6e614a;

/** Everything that never moves, in one geometry. */
export function ruins(): { near: BufferGeometry; far: BufferGeometry; wood: BufferGeometry } {
  const near = new Sculpt(), far = new Sculpt(), wood = new Sculpt(), r = rng(31);
  let seed = 200;
  // Jungle floor. It dips behind the terrace into a hazy valley.
  const floor = new PlaneGeometry(70, 64, 70, 64).rotateX(-Math.PI / 2).translate(0, 0, -14);
  const pos = floor.attributes.position;
  for (let i = 0; i < pos.count; i++) {
    const x = pos.getX(i), z = pos.getZ(i);
    const table = smooth(11.5, 9, Math.max(Math.abs(x), Math.abs(z) + 1.5));
    pos.setY(i, GROUND + (fbm(x * 0.35 + 40, 0, z * 0.35 + 40) - 0.5) * 1.1 * (1 - table) - smooth(-14, -24, z) * 5.5 - table * 0.1);
  }
  floor.computeVertexNormals();
  near.add(floor, { color: (p, _n, out) => out.setRGB(0.10, 0.075, 0.04).lerp(new Color(0.055, 0.075, 0.02), noise(p.x, 0, p.z)), moss: 0.85 });

  // Bank of the channel on the right and at the back, laid from tired blocks.
  for (let i = 0; i < 13; i++) near.add(worn(0.75, 1.5, 1.32, { r: 0.1, seed: seed++, chip: 0.9, seg: 1.4 }), {
    at: [11.35 + (r() - 0.5) * 0.12, -0.84 + (r() - 0.5) * 0.16, -8 + i * 1.36], rot: [0, (r() - 0.5) * 0.1, (r() - 0.5) * 0.06], color: STONE, moss: 0.75, ground: [-1.4, -0.1],
  });
  for (let i = 0; i < 17; i++) near.add(worn(1.42, 1.5, 0.8, { r: 0.1, seed: seed++, chip: 0.9, seg: 1.4 }), {
    at: [-12.2 + i * 1.46, -0.86 + (r() - 0.5) * 0.16, -8.75 + (r() - 0.5) * 0.12], rot: [(r() - 0.5) * 0.06, (r() - 0.5) * 0.1, 0], color: STONE, moss: 0.75, ground: [-1.4, -0.1],
  });
  // Tumbled blocks on the left where the jungle took the wall.
  for (let i = 0; i < 15; i++) {
    const x = -r.range(11.0, 13.4), z = r.range(-7.5, 6), s = r.range(0.5, 1.0);
    near.add(worn(s * 1.2, s * 0.8, s, { r: 0.09, seed: seed++, chip: 1 }), { at: [x, GROUND + s * 0.32, z], rot: [r.range(-0.3, 0.3), r() * 3, r.range(-0.35, 0.35)], color: STONE, moss: 0.85, ground: [GROUND - 0.1, GROUND + 0.6] });
  }
  for (let i = 0; i < 12; i++) near.add(boulder(i, 0.7, 7), { at: [i % 2 ? r.range(12.4, 14.5) : -r.range(11.5, 14.5), GROUND + 0.1, r.range(-9, 7)], rot: [0, r() * 6, 0], scale: r.range(0.7, 1.7), color: DARK, moss: 0.9 });

  // Pier in the channel for the urn, and stepping stones.
  near.add(worn(1.15, 1.3, 1.15, { r: 0.1, seed: seed++, seg: 2 }), { at: [10.05, -0.83, -2.75], color: STONE, moss: 0.4, ground: [-0.8, -0.2] });
  near.add(worn(0.92, 0.14, 0.92, { r: 0.05, seed: seed++ }), { at: [10.05, -0.13, -2.75], color: 0xb09a72, moss: 0.2 });
  // Gong terrace, right rear corner.
  near.add(worn(2.2, 1.4, 1.5, { r: 0.12, seed: seed++, seg: 2 }), { at: [11.0, -0.75, -6.15], color: STONE, moss: 0.6 });
  // Idol terrace, left rear corner.
  near.add(worn(2.3, 1.2, 2.0, { r: 0.12, seed: seed++, seg: 2 }), { at: [-11.15, -1.15, -6.2], color: STONE, moss: 0.8 });
  near.add(worn(1.95, 0.35, 1.6, { r: 0.08, seed: seed++, seg: 2 }), { at: [-11.15, -0.42, -6.25], color: 0xa68f66, moss: 0.55 });

  // Broken colonnade that frames the pyramid.
  const drum = (at: [number, number, number], radius: number, height: number, tilt = 0) => near.add(turned([
    [0.001, 0], [radius * 0.93, 0], [radius, 0.06], [radius * 0.97, height * 0.5], [radius, height - 0.06], [radius * 0.93, height], [0.001, height],
  ], 18), { at, rot: [tilt, r() * 6, tilt * 0.6], color: STONE, moss: 0.6, ground: [GROUND, GROUND + 1.4], vary: 0.2 });
  for (const [x, z, n] of [[-9.6, -12.5, 5], [-14.2, -13.5, 3], [10.2, -12.5, 5], [14.8, -13.6, 4], [-18.5, -15, 5]] as const) {
    near.add(worn(2.1, 0.6, 2.1, { r: 0.1, seed: seed++ }), { at: [x, GROUND + 0.25, z], color: STONE, moss: 0.7 });
    let y = GROUND + 0.5;
    for (let i = 0; i < n; i++) { const h = r.range(1.0, 1.25); drum([x + (r() - 0.5) * 0.08, y, z + (r() - 0.5) * 0.08], 0.72 - i * 0.015, h); y += h + 0.01; }
    if (n === 5) near.add(worn(1.9, 0.5, 1.9, { r: 0.1, seed: seed++, chip: 0.9 }), { at: [x, y + 0.24, z], color: 0xa68f66, moss: 0.5 });
  }
  // A lintel fell from the right pair and leans on the left one.
  near.add(worn(6.4, 0.8, 1.2, { r: 0.12, seed: seed++, chip: 0.9 }), { at: [12.9, 4.0, -12.9], rot: [0, 0.13, -0.26], color: STONE, moss: 0.6 });

  // Trees with buttress roots, framing left and right.
  const tree = (x: number, z: number, h: number, w: number, lean: number) => {
    const s = seed++;
    wood.add(limb([[x, GROUND - 0.4, z], [x + lean * 0.3, h * 0.3, z], [x + lean * 0.5, h * 0.65, z + 0.3], [x + lean, h, z]], w, w * 0.45, { sides: 11, segments: 16, knots: 0.7, seed: s }), { color: 0x5b4630, moss: 0.55, vary: 0.25 });
    for (let i = 0; i < 6; i++) {
      const a = i * 1.05 + s, l = w * r.range(2.6, 4);
      wood.add(limb([[x + Math.cos(a) * w * 0.4, GROUND + w * 1.9, z + Math.sin(a) * w * 0.4], [x + Math.cos(a) * w * 1.25, GROUND + w * 0.7, z + Math.sin(a) * w * 1.25], [x + Math.cos(a + 0.2) * l, GROUND - 0.2, z + Math.sin(a + 0.2) * l]], w * 0.42, 0.06, { sides: 7, segments: 9, seed: i }), { color: 0x54402b, moss: 0.65 });
    }
    for (let i = 0; i < 4; i++) {
      const a = i * 1.7 + s * 1.3, y = h * (0.62 + i * 0.09);
      wood.add(limb([[x + lean * 0.6, y, z], [x + lean * 0.6 + Math.cos(a) * 2, y + 1.3, z + Math.sin(a) * 1.6], [x + lean * 0.6 + Math.cos(a) * 4.4, y + 1.9, z + Math.sin(a) * 3]], w * 0.32, 0.07, { sides: 6, segments: 8, seed: i }), { color: 0x54402b, moss: 0.3 });
    }
  };
  tree(-14.6, -8.6, 10, 0.85, 1.6);
  tree(15.6, -9.5, 11, 0.95, -1.8);
  tree(-17, 3, 11, 0.8, 1);
  tree(17.5, 2, 11, 0.8, -1);

  // The stepped pyramid.
  const px = 4.5, pz = -50, tiers = 8, th = 2.35, base = -7;
  for (let i = 0; i < tiers; i++) {
    const w = 40 - i * 4.4;
    far.add(worn(w, th, w * 0.8, { r: 0.35, seed: seed++, chip: 1.2, seg: 0.3 }), { at: [px, base + th * (i + 0.5), pz], color: i % 2 ? 0xa8875a : 0xb59565, moss: 0.62, vary: 0.35, ground: [base + th * i - 0.9, base + th * (i + 0.8)] });
    far.add(worn(w * 1.012, 0.42, w * 0.81, { r: 0.12, seed: seed++, chip: 1.5, seg: 0.3 }), { at: [px, base + th * (i + 1) - 0.1, pz], color: 0xcfae78, moss: 0.4 });
    // Niches along each tier.
    const n = Math.floor(w / 3.6);
    for (let j = 0; j < n; j++) {
      const x = px - w / 2 + (w / n) * (j + 0.5);
      if (Math.abs(x - px) > 3.8) far.add(new BoxGeometry(1.0, 1.25, 0.3), { at: [x, base + th * (i + 0.45), pz + w * 0.4 + 0.02], color: 0x3a2a1a });
    }
  }
  // Stair with balustrades.
  const steps = 34, top = base + tiers * th;
  for (let i = 0; i < steps; i++) {
    const k = i / steps, front = pz + 16 - (16 - (40 - 7 * 4.4) * 0.4) * k + 1.4;
    far.add(new BoxGeometry(5.6, (tiers * th) / steps + 0.06, 1.6), { at: [px, base + tiers * th * (k + 0.5 / steps), front - 0.4], color: i % 2 ? 0xb99a68 : 0xa3834f });
  }
  for (const s of [-1, 1]) far.add(new BoxGeometry(1.1, 0.9, Math.hypot(tiers * th, 13) + 0.5), { at: [px + s * 3.3, base + (tiers * th) / 2 + 0.5, pz + 11.3], rot: [Math.atan2(tiers * th, 12.3), 0, 0], color: 0xc4a470, moss: 0.4 });
  // Temple with a lit doorway and a comb of stone.
  far.add(worn(7.4, 3.2, 5.6, { r: 0.2, seed: seed++, seg: 0.5 }), { at: [px, top + 1.6, pz], color: 0xb59565, moss: 0.35 });
  far.add(worn(8.4, 0.6, 6.4, { r: 0.15, seed: seed++, seg: 0.5 }), { at: [px, top + 3.4, pz], color: 0xcfae78, moss: 0.4 });
  far.add(new BoxGeometry(1.7, 2.3, 0.3), { at: [px, top + 1.2, pz + 2.75], color: 0xffa24a, glow: 2.4 });
  for (const x of [-2.5, 2.5]) far.add(new BoxGeometry(0.7, 1.1, 0.3), { at: [px + x, top + 1.7, pz + 2.75], color: 0xff8a3a, glow: 1.2 });
  for (let i = 0; i < 5; i++) far.add(worn(1.15, 2.6 - Math.abs(i - 2) * 0.65, 0.9, { r: 0.1, seed: seed++, chip: 1.2 }), { at: [px - 2.8 + i * 1.4, top + 4.8 - Math.abs(i - 2) * 0.32, pz], color: 0xb59565, moss: 0.4 });

  // Cliffs: the right one carries the waterfall.
  const cliff = (x: number, z: number, h: number, w: number) => {
    for (let i = 0; i < 9; i++) far.add(boulder(seed++, 1, 9), {
      at: [x + (r() - 0.5) * w, -7 + h * r.range(0.25, 0.5), z + (r() - 0.5) * 4], rot: [0, r() * 6, r.range(-0.1, 0.1)], scale: [w * r.range(0.5, 0.75), h * r.range(0.75, 1.15), 7], color: 0x7d6a4c, moss: 0.75, vary: 0.3,
    });
  };
  cliff(-27, -44, 20, 14);
  cliff(-17, -52, 13, 10);
  // Left and right shoulders of the fall.
  for (const [x, w, h] of [[21, 7, 22], [33, 9, 25], [27, 8, 18.5]] as const) for (let i = 0; i < 3; i++) far.add(boulder(seed++, 1, 10), {
    at: [x + (r() - 0.5) * 2, -7 + h * 0.42, -42 - (x === 27 ? 4.5 : 0) + (r() - 0.5) * 2], rot: [0, r() * 6, 0], scale: [w, h * r.range(0.8, 1), 8], color: 0x7d6a4c, moss: 0.7, vary: 0.3,
  });
  // Hazy ridges.
  for (let k = 0; k < 2; k++) {
    const ridge = new SphereGeometry(1, 40, 10, 0, Math.PI * 2, 0, Math.PI / 2), q = ridge.attributes.position;
    for (let i = 0; i < q.count; i++) { const n = 0.7 + 0.9 * fbm(q.getX(i) * 5 + k * 9, q.getY(i) * 3, 3); q.setXYZ(i, q.getX(i), q.getY(i) * n, q.getZ(i)); }
    ridge.computeVertexNormals();
    far.add(ridge, { at: [k ? 46 : -44, -8, -96], scale: [52, k ? 24 : 25, 14], color: 0x4a5a38, vary: 0.05 });
  }
  return { near: near.build(), far: far.build(), wood: wood.build() };
}

/** Where plants grow. Seeds are fixed, prop positions stay clear. */
export function planting() {
  const r = rng(91), broad: Spot[] = [], banana: Spot[] = [], fern: Spot[] = [], grass: Spot[] = [], trees: Spot[] = [], canopies: Spot[] = [];
  const tint = () => { const k = r.range(0.75, 1.3); return C(k * r.range(0.85, 1.25), k, k * r.range(0.7, 1.1)); };
  const clear: [number, number, number][] = [[-11.1, -5.7, 1.55], [-10.7, -3.3, 0.8], [11, -6.1, 1.6], [10.05, -2.75, 0.9]];
  const free = (x: number, z: number, pad = 0) => clear.every(([a, b, c]) => Math.hypot(x - a, z - b) > c + pad);
  // Left bank: thick growth that leans over the rim.
  for (let i = 0; i < 40; i++) {
    const x = -r.range(10.45, 13.0), z = -8 + i * 0.4 + r.range(-0.3, 0.3);
    if (free(x, z, 0.35)) broad.push({ at: [x, GROUND + r.range(0, 0.35), z], scale: r.range(0.9, 1.5), yaw: r() * 6.28, tint: tint() });
  }
  for (let i = 0; i < 24; i++) {
    const x = -r.range(10.1, 11.8), z = -7.6 + i * 0.62 + r.range(-0.3, 0.3);
    if (free(x, z, 0.2)) fern.push({ at: [x, GROUND + 0.15, z], scale: r.range(0.8, 1.2), yaw: r() * 6.28, tint: tint() });
  }
  // Right bank, behind the channel.
  for (let i = 0; i < 34; i++) (i % 3 ? broad : fern).push({ at: [r.range(11.3, 13.2), -0.35 + r.range(-0.4, 0.1), -7.5 + i * 0.45], scale: r.range(0.85, 1.4), yaw: r() * 6.28, tint: tint() });
  // Far bank.
  for (let i = 0; i < 26; i++) { const x = -13 + i * 1.0 + r.range(-0.3, 0.3); (i % 2 ? broad : fern).push({ at: [x, -0.5 + r.range(-0.3, 0.1), -9.3 - r() * 1.2], scale: r.range(0.7, 1.15), yaw: r() * 6.28, tint: tint() }); }
  for (const [x, z, s] of [[-13.2, -5.5, 1.1], [-13.4, 1.5, 1.2], [13.6, -4, 1.1], [13.2, 0.5, 1.0], [-11.5, -10.5, 1.3], [12.6, -10.2, 1.3], [-6.5, -11, 0.9], [6.4, -10.8, 1.0], [-17, -12, 1.6], [18, -13, 1.6]])
    banana.push({ at: [x, GROUND + 0.4, z], scale: s, yaw: r() * 6.28, tint: tint() });
  for (let i = 0; i < 40; i++) { const side = r() < 0.6 ? -1 : 1, x = side * r.range(side < 0 ? 9.9 : 11.2, 13), z = r.range(-8.6, 7); if (free(x, z)) grass.push({ at: [x, side < 0 ? GROUND : -0.3, z], scale: r.range(0.7, 1.3), yaw: r() * 6.28, tint: tint() }); }
  // Canopy: overhead frame, valley floor and the pyramid's green tiers.
  const grow = (x: number, y: number, z: number, s: number) => trees.push({ at: [x, y, z], scale: s, yaw: r() * 6.28, tint: tint() });
  for (const [x, y, z] of [[-13.4, 10.4, -8.8], [14.6, 11, -9.6]]) for (let i = 0; i < 13; i++)
    canopies.push({ at: [x + r.range(-4.2, 4.2), y + r.range(-1.4, 2.2), z + r.range(-3.2, 2.4)], scale: r.range(1.5, 2.6), yaw: r() * 6.28, tint: tint() });
  // Two walls of forest leave a view of the stair.
  for (let i = 0; i < 74; i++) {
    const side = i % 2 ? 1 : -1, z = -r.range(17, 40), x = 4 * ((-z - 14) / 26) + side * (r.range(5, 26) + (-z - 17) * 0.24), out = Math.min(1, Math.abs(x) / 24);
    grow(x, -3.6 + out * 6.5 + r.range(-1.6, 1.4) + (z + 17) * 0.05, z, r.range(1.9, 3.4));
  }
  for (let i = 0; i < 24; i++) grow(r.range(-60, 62), -3 + r.range(-1, 3), -r.range(62, 80), r.range(4, 7));
  for (let i = 0; i < 44; i++) { const t = Math.floor(r() * 8), w = 20 - t * 2.2, s = r() < 0.5 ? -1 : 1; grow(4.5 + s * w * r.range(0.24, 1), -7 + 2.35 * (t + 1) + 0.25, -50 + w * 0.76, r.range(0.6, 1.5) * (1 - t * 0.05)); }
  for (const x of [19, 21, 23, 31, 33, 35, -22, -30, -26, -20, -33]) grow(x, x > 0 ? 11.5 + r() * 3 : 7.5 + r() * 3, -41, r.range(2.4, 3.6));
  return { broad, banana, fern, grass, trees, canopies };
}

/** Vines from the trees and the ruined lintel. */
export function vineList() {
  const r = rng(13), out: { at: [number, number, number]; length: number }[] = [];
  for (let i = 0; i < 9; i++) out.push({ at: [-r.range(8.5, 15.5), r.range(8.5, 10), -r.range(7.5, 11)], length: r.range(2.4, 5.5) });
  for (let i = 0; i < 9; i++) out.push({ at: [r.range(10.5, 17), r.range(9, 11), -r.range(8, 11)], length: r.range(2.4, 6) });
  for (let i = 0; i < 6; i++) out.push({ at: [10.8 + i * 0.75, 4.4 - i * 0.18, -12.2], length: r.range(0.9, 2.4) });
  return out;
}
