// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { exercise } from "./exercise.mjs";
test("REQ-NFR-002/003 Node replays every native checkpoint and plays both seats", async () => {
  const golden = JSON.parse(readFileSync("target/native.json", "utf8"));
  assert.equal(await exercise(golden), golden.hashes.at(-1));
});
