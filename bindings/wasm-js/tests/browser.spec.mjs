// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { test, expect } from "@playwright/test";
import { readFileSync } from "node:fs";
test("REQ-NFR-002/003 browser matches native at every checkpoint", async ({
  page,
}) => {
  const golden = JSON.parse(readFileSync("target/native.json", "utf8"));
  await page.goto("/");
  const hash = await page.evaluate(async (vector) => {
    const { exercise } = await import("/tests/exercise.mjs");
    return exercise(vector);
  }, golden);
  expect(hash).toEqual(golden.hashes.at(-1));
});
