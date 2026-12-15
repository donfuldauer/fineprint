// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

const output = execFileSync(
  "cargo",
  [
    "run",
    "--release",
    "--quiet",
    "--locked",
    "-p",
    "fineprint-bindings",
    "--example",
    "web_parity",
    "--",
    resolve("public/demo"),
    "--matrix",
  ],
  { stderr: "inherit" },
);
if (!JSON.parse(output).hash) throw new Error("Missing native hash");
mkdirSync("target", { recursive: true });
writeFileSync("target/parity.json", output);
