// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { copyFileSync, mkdirSync } from "node:fs";
import { resolve } from "node:path";

mkdirSync("public/demo", { recursive: true });
for (const name of ["demo.fpdb", "decks.json"])
  copyFileSync(
    resolve("../../target/demo", name),
    resolve("public/demo", name),
  );
