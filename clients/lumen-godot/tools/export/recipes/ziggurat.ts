// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Vector3, type Mesh, type Object3D } from "three";
import type { Battlefield } from "@lumen/contracts";
import type { Recipe } from "../page";

// In the order in which the web version builds them. A material keeps the first name it gets.
const ORDER: [string, string?][] = [
  ["Bursts"], ["Glows"], ["Table", "table"], ["Ruins", "stone"], ["Trees"], ["Pyramid", "distant_stone"],
  ["Broad", "leaf"], ["Banana"], ["Fern"], ["Grass"], ["Crown", "distant_leaf"], ["Tuft"], ["Canopy"], ["Vines"],
  ["Sky"], ["Channel", "water"], ["Falls", "falls"], ["Drift1"], ["Drift2"], ["Drift3"], ["Drift4"], ["Drift5"], ["Shafts", "shafts"],
  ["Runes", "prop_stone"], ["Face0", "rune"], ["Face1", "rune"], ["Face2", "rune"], ["Face3", "rune"], ["Face4", "rune"],
  ["Head"], ["Jaw"], ["EyeL", "eye"], ["PupilL", "pupil"], ["LidUpperL"], ["LidLowerL"], ["EyeR"], ["PupilR"], ["LidUpperR"], ["LidLowerR"],
  ["Petal"], ["Calyx"], ["Heart"], ["Frame"], ["Disc"],
  ["Whole", "clay"], ...Array.from({ length: 15 }, (_, i): [string] => ["Shard" + i]), ["Pads"], ["Body"], ["Fins"],
];
const SHARDS = Array.from({ length: 15 }, (_, i) => "Shard" + i);

export default {
  // Shattering puts every shard where it belongs in the whole urn.
  prepare: (made) => (made as Battlefield).props.find((p) => p.label === "Painted urn")!.poke(new Vector3()),
  name(_root: Object3D, drawables: Mesh[]) {
    if (drawables.length !== ORDER.length) throw new Error(`Expected ${ORDER.length} meshes, found ${drawables.length}. Update recipes/ziggurat.ts.`);
    drawables.forEach((d, i) => {
      const [name, material] = ORDER[i];
      d.name = name;
      if (material && !Array.isArray(d.material)) d.material.name = material;
    });
    const parent = (name: string, group: string) => { const p = drawables.find((d) => d.name === name)!.parent!; p.name = group; return p; };
    parent("Head", "Idol");
    parent("Jaw", "Chin");
    for (const s of ["L", "R"]) parent("Eye" + s, "Ball" + s).parent!.name = "Socket" + s;
    parent("Disc", "Hang");
    parent("Body", "Carp");
  },
  // Moss of the stone, and the place along a leaf.
  alpha: { fx: 2, bend: 2 },
  models: [
    { file: "models/table", nodes: ["Table"] },
    { file: "models/ruins", nodes: ["Ruins", "Trees", "Pyramid"] },
    { file: "models/foliage", nodes: ["Broad", "Banana", "Fern", "Grass", "Crown", "Tuft", "Canopy", "Vines"] },
    { file: "models/air", nodes: ["Channel", "Falls", "Shafts"] },
    { file: "models/runes", nodes: ["Runes"] },
    { file: "models/idol", nodes: ["Idol"], centre: true },
    { file: "models/bloom", nodes: ["Heart", "Calyx", "Petal"], centre: true },
    { file: "models/gong", nodes: ["Frame"], centre: true },
    { file: "models/urn", nodes: ["Whole", ...SHARDS], centre: true },
    { file: "models/lilies", nodes: ["Pads", "Carp"] },
  ],
  pictures(found, uniforms) {
    const u = uniforms("table");
    return [
      { file: "textures/environment", texture: found.get("environment")! },
      { file: "textures/grain", texture: u.uDetail.value },
      { file: "textures/canopy", texture: u.uGobo.value, channels: 1 },
      { file: "textures/table_albedo", texture: u.tAlbedo.value, format: "webp", quality: 0.78 },
      { file: "textures/table_relief", texture: u.tRelief.value, format: "webp", quality: 0.64 },
      // Occlusion, metal and glow. The glow map is smaller, so it is stretched here.
      { file: "textures/table_masks", texture: u.tRelief.value, format: "webp", quality: 0.7, swizzle: "vec4(t.a, texture(more0, uv).a, texture(more1, uv).r, 1.0)", more: [u.tAlbedo.value, u.tGlow.value] },
    ];
  },
} satisfies Recipe;
