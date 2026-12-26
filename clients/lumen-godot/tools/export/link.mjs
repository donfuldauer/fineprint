// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Import settings for exported files. Every material of a model that has a file of its name in
// <folder>/materials is replaced by it. Models get no levels of detail (they would tear leaves) and
// no tangents. Textures get mipmaps and compression for 3D. Run Godot's import before and after.
//   node tools/export/link.mjs battlefields/<id> | companions/<id>
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const project = fileURLToPath(new URL("../..", import.meta.url)), folder = process.argv[2]?.replace(/\/$/, "");
if (!folder || !existsSync(join(project, folder))) throw new Error("Usage: node tools/export/link.mjs battlefields/<id>");
const set = (text, values) => Object.entries(values).reduce((s, [key, value]) => s.replace(new RegExp(`^${key}=.*$`, "m"), () => `${key}=${value}`), text);
const files = (dir, end) => existsSync(join(project, folder, dir)) ? readdirSync(join(project, folder, dir)).filter((f) => f.endsWith(end)).map((f) => resolve(project, folder, dir, f)) : [];

/** The JSON part of a GLB. */
function json(file) {
  const data = readFileSync(file);
  return JSON.parse(data.subarray(20, 20 + data.readUInt32LE(12)).toString());
}

for (const file of files("models", ".glb.import")) {
  const names = [...new Set((json(file.replace(/\.import$/, "")).materials ?? []).map((m) => m.name))];
  const own = names.filter((n) => existsSync(join(project, folder, "materials", n + ".tres")));
  const materials = own.map((n) => `"${n}": {\n"use_external/enabled": true,\n"use_external/fallback_path": "res://${folder}/materials/${n}.tres",\n"use_external/path": "res://${folder}/materials/${n}.tres"\n}`);
  let text = readFileSync(file, "utf8").replace(/^_subresources=\{[\s\S]*?^(?=gltf\/)/m, "_subresources={}\n");
  text = set(text, { "meshes/ensure_tangents": false, "meshes/generate_lods": false, _subresources: `{\n"materials": {\n${materials.join(",\n")}\n}\n}` });
  writeFileSync(file, text);
  console.log(`${file}  ${own.join(", ")}${own.length < names.length ? "   without a file: " + names.filter((n) => !own.includes(n)).join(", ") : ""}`);
}
for (const end of [".png.import", ".webp.import", ".exr.import"]) for (const file of files("textures", end)) {
  const light = end === ".exr.import", data = file.includes("grain");
  // Half floats for reflections, exact bytes for the stone grain, block compression for the rest.
  writeFileSync(file, set(readFileSync(file, "utf8"), {
    "compress/mode": light ? 3 : data ? 0 : 2, "compress/high_quality": !light && !data, "mipmaps/generate": !light, "detect_3d/compress_to": 0, "process/fix_alpha_border": false,
  }));
  console.log(file);
}
