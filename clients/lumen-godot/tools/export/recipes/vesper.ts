// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { BufferAttribute, BufferGeometry, Mesh, type Object3D } from "three";
import type { Battlefield } from "@lumen/contracts";
import type { Recipe } from "../page";

// In the order in which the web version builds them. A material keeps the first name it gets.
const ORDER: [string, string?][] = [
  ["Bursts"], ["Glows"], ["Table", "table"], ["Court", "stone"], ["Ground"], ["Cloister"], ["WingLeft"], ["WingRight"], ["Cathedral", "distant_stone"], ["Panes"], ["Trees"], ["RoseWindow", "rose_window"],
  ["Hedge", "leaf"], ["Yew"], ["Grass"], ["Fern"], ["Rose"], ["Ivy"],
  ["Sky"], ["Drift1"], ["Drift2"], ["Drift3"], ["Drift4"], ["Drift5"], ["Drift6"], ["Drift7"], ["Shafts", "shafts"],
  ["Wax", "prop_stone"], ["Iron"], ["Glass", "lantern_glass"], ["Iron2"], ["Glass2"],
  ["Frame"], ["Bronze"], ["Tongue"],
  ["Beast"], ["Skull"], ["Chops"], ["EyeL", "ember"], ["EyeR"],
  ["Bird"], ["Crest"], ["FeathersL"], ["FeathersR"], ["Tail"], ["Folded"],
  ["Bush"], ["BushRoses"],
];

// Its place among the children of the group.
const COURT = 3;
/**
 * The court is one mesh on the web. Here its parts are culled on their own, and the ground and the
 * side wings cast no shadow, because nobody could see it.
 */
function split(court: Mesh) {
  const whole = court.geometry, at = whole.attributes.position, index = whole.index, count = index?.count ?? at.count;
  const parts: number[][] = [[], [], [], [], []];
  for (let i = 0; i < count; i += 3) {
    const corners = [0, 1, 2].map((k) => index?.getX(i + k) ?? i + k), mean = (axis: number) => corners.reduce((sum, v) => sum + at.getComponent(v, axis), 0) / 3;
    const x = mean(0), part = x < -15.5 ? 3 : x > 15.5 ? 4 : mean(2) < -11 ? 2 : mean(1) < -1.2 ? 1 : 0;
    parts[part].push(...corners);
  }
  const [near, ...others] = parts.map((corners) => {
    const g = new BufferGeometry();
    for (const [name, a] of Object.entries(whole.attributes)) g.setAttribute(name, new BufferAttribute(Float32Array.from({ length: corners.length * a.itemSize }, (_, i) => a.getComponent(corners[Math.floor(i / a.itemSize)], i % a.itemSize)), a.itemSize));
    return g;
  });
  court.geometry = near;
  for (const g of others) court.add(new Mesh(g, court.material));
}

export default {
  prepare: (made) => split((made as Battlefield).group.children[COURT] as Mesh),
  name(_root: Object3D, drawables: Mesh[]) {
    if (drawables.length !== ORDER.length) throw new Error(`Expected ${ORDER.length} meshes, found ${drawables.length}. Update recipes/vesper.ts.`);
    drawables.forEach((d, i) => {
      const [name, material] = ORDER[i];
      d.name = name;
      if (material && !Array.isArray(d.material)) d.material.name = material;
    });
    const parents = {
      Iron: "Lantern", Frame: "Cote", Bronze: "Swing", Tongue: "Clapper", Beast: "Gargoyle", Skull: "Head", Chops: "Jaw",
      Bird: "Raven", Crest: "Neck", FeathersL: "WingL", FeathersR: "WingR",
    };
    for (const [name, parent] of Object.entries(parents)) drawables.find((d) => d.name === name)!.parent!.name = parent;
  },
  // Moss of the stone, and the place along a leaf.
  alpha: { fx: 2, bend: 2 },
  models: [
    { file: "models/table", nodes: ["Table"] },
    { file: "models/court", nodes: ["Court", "Trees", "Cathedral", "Panes", "RoseWindow"] },
    { file: "models/foliage", nodes: ["Hedge", "Yew", "Grass", "Fern", "Rose", "Ivy", "BushRoses"] },
    { file: "models/air", nodes: ["Shafts"] },
    { file: "models/candles", nodes: ["Wax"] },
    { file: "models/lantern", nodes: ["Lantern"], centre: true },
    { file: "models/bell", nodes: ["Cote"], centre: true },
    { file: "models/gargoyle", nodes: ["Gargoyle"], centre: true },
    { file: "models/raven", nodes: ["Raven"], centre: true },
    { file: "models/bush", nodes: ["Bush"], centre: true },
  ],
  pictures(found, uniforms) {
    const u = uniforms("table");
    return [
      { file: "textures/environment", texture: found.get("environment")! },
      { file: "textures/grain", texture: u.uDetail.value },
      { file: "textures/windows", texture: u.uGobo.value, channels: 1 },
      { file: "textures/table_albedo", texture: u.tAlbedo.value, format: "webp", quality: 0.78 },
      { file: "textures/table_relief", texture: u.tRelief.value, format: "webp", quality: 0.8 },
      // Occlusion, metal and glow. The glow map is smaller, so it is stretched here.
      { file: "textures/table_masks", texture: u.tRelief.value, format: "webp", quality: 0.7, swizzle: "vec4(t.a, texture(more0, uv).a, texture(more1, uv).r, 1.0)", more: [u.tAlbedo.value, u.tGlow.value] },
    ];
  },
} satisfies Recipe;
