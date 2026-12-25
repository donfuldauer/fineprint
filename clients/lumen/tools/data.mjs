// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Build the showcase collection and copy it to public/data, which git ignores.
//   node tools/data.mjs [--copy]     --copy uses the files already in target/lumen
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = new URL("../../../", import.meta.url);
if (!process.argv.includes("--copy")) {
  execFileSync("cargo", ["run", "--locked", "-p", "xtask", "--", "lumen-db"], { cwd: fileURLToPath(root), stdio: "inherit" });
}
const target = new URL("../public/data/", import.meta.url);
mkdirSync(target, { recursive: true });
for (const file of ["lumen.fpdb", "lumen.json"]) {
  copyFileSync(new URL(`target/lumen/${file}`, root), new URL(file, target));
  console.log(`public/data/${file}`);
}
