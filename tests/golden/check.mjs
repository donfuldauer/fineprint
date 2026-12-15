// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// REQ-CORE-006 / REQ-NFR-003. Run from bindings/wasm-js with its package built.
import { chromium, firefox, webkit } from "@playwright/test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import assert from "node:assert/strict";

const root = process.argv[2];
const manifest = JSON.parse(readFileSync(join(root, "manifest.json"), "utf8"));
if (manifest.modes) {
  assert.ok(manifest.modes.includes("multiplayer"));
  assert.equal(new Set(manifest.modes).size, manifest.modes.length);
  assert.deepEqual(manifest.cases.map(c => c.name).sort(),
    [...manifest.modes.map(id => "play-" + id), "leave-1", "leave-2", "leave-3", "leave-4"].sort());
} else assert.deepEqual(manifest.cases.map((c) => c.name),
  ["bot", "bot-max", "timeout-concede", "timeout-deckout"]);
for (const entry of manifest.cases) {
  entry.bytes = Array.from(readFileSync(join(root, entry.name + ".fpreplay")));
}

// Serialized into each browser context, hence no closure over Node globals.
async function replay({ cards, cases }) {
  const { default: init, RulesEngine } = await import("./dist/index.js");
  await init();
  const results = [];
  for (const entry of cases) {
    const engine = new RulesEngine();
    try {
      const report = engine.registerCardDefinitions(cards);
      if (report.rejected.length || report.accepted.length !== cards.length)
        throw new Error("card registration failure");
      const result = engine.loadReplayLog(Uint8Array.from(entry.bytes));
      if (result.session == null || result.drift.length ||
          result.appliedActions !== entry.actions || result.stateHash !== entry.hash)
        throw new Error(entry.name + ": replay mismatch " + result.stateHash);
      if (entry.seats) {
        const end = engine.getGameOver(result.session);
        if (!end || end.reason !== entry.reason ||
            JSON.stringify(end.winners.map(Number)) !== JSON.stringify(entry.winners) ||
            JSON.stringify(end.losers.map(Number)) !== JSON.stringify(entry.losers))
          throw new Error(entry.name + ": terminal result mismatch");
      }
      results.push([entry.name, result.stateHash]);
    } finally {
      engine.free();
    }
  }
  return results;
}

console.log("Node", await replay(manifest));
for (const runtime of [chromium, firefox, webkit]) {
  const browser = await runtime.launch();
  try {
    const page = await browser.newPage();
    await page.route("**/*", (route) => {
      const url = route.request().url();
      if (url === "http://localhost/")
        return route.fulfill({ contentType: "text/html", body: "<!doctype html>" });
      const path = new URL(url).pathname;
      if (!["/dist/index.js", "/dist/fineprint.js", "/dist/fineprint.wasm"].includes(path))
        return route.abort();
      return route.fulfill({
        contentType: path.endsWith(".wasm") ? "application/wasm" : "text/javascript",
        body: readFileSync("." + path),
      });
    });
    await page.goto("http://localhost/");
    console.log(runtime.name(), await page.evaluate(replay, manifest));
  } finally {
    await browser.close();
  }
}
