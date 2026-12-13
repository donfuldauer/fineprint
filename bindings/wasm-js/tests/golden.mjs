// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";

mkdirSync("target", { recursive: true });
const bytes = execFileSync(
  "cargo",
  [
    "run",
    "--quiet",
    "--locked",
    "-p",
    "fineprint-bindings",
    "--example",
    "native_golden",
  ],
  { maxBuffer: 8 * 1024 * 1024 },
);
writeFileSync("target/native.json", bytes);
