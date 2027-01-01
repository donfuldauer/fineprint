// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Brings the content that both versions of Lumen share into this project as shared/. Godot reads
// files inside the project only, and the repository keeps one copy.
//   cargo xtask lumen-db, or `npm run data` in clients/lumen, must have run before.
import { cpSync, existsSync, mkdirSync, readdirSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";

const at = (path) => fileURLToPath(new URL(path, import.meta.url));
const web = at("../../lumen/"), out = at("../shared/");
if (!existsSync(web + "public/data/lumen.fpdb")) throw new Error("Build the card database first: npm run data in clients/lumen");
mkdirSync(out + "art", { recursive: true });
const art = readdirSync(web + "public/art").filter((f) => f.endsWith(".webp"));
// Godot keeps its import settings beside each file, so files that stayed the same are left alone.
for (const f of readdirSync(out + "art")) if (!art.includes(f.replace(/\.import$/, ""))) rmSync(out + "art/" + f);
for (const f of art) cpSync(web + "public/art/" + f, out + "art/" + f, { preserveTimestamps: true });
cpSync(web + "public/data", out + "data", { recursive: true, preserveTimestamps: true });
cpSync(web + "src/portraits.json", out + "data/portraits.json");
console.log(`shared: ${art.length} pictures and the card database`);
