// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Plays whole bot matches through the real match host, without a browser.
//   node tools/play.mjs [--dir public/data --name lumen] [--games 4] [--seed 1] [--format core-duel]
import { readFileSync } from "node:fs";
import { createServer } from "vite";

const args = process.argv.slice(2);
const option = (name, value) => (args.includes("--" + name) ? args[args.indexOf("--" + name) + 1] : value);
const dir = option("dir", "public/data"), name = option("name", "lumen");
const root = new URL("..", import.meta.url).pathname;
const server = await createServer({
  root, logLevel: "error", appType: "custom", cacheDir: "/tmp/lumen-play-" + process.pid,
  server: { middlewareMode: true, hmr: false, watch: null, ws: false },
  ssr: { external: ["@fineprint/wasm"] },
});
const { default: init } = await import("@fineprint/wasm");
await init();
const { MatchHost } = await server.ssrLoadModule("/src/host/host.ts");
const pack = JSON.parse(readFileSync(`${dir}/${option("json", name)}.json`, "utf8"));
const host = new MatchHost();
const { formats } = host.load(new Uint8Array(readFileSync(`${dir}/${name}.fpdb`)));
const format = option("format", "core-duel");
const info = formats.find((f) => f.id === format);
const pool = pack.byFormat?.[format] ?? pack.decks;
const first = Number(option("seed", "1"));
let failures = 0;
for (let g = 0; g < Number(option("games", "4")); g++) {
  const n = Math.max(info.min, format === "core-duel" ? 2 : Math.min(info.max, pool.length));
  const decks = Array.from({ length: n }, (_, i) => pool[(g + i * (1 + (g >> 2))) % pool.length]);
  const started = performance.now();
  let frame = host.create({
    format, seed: BigInt(first + g), decks: decks.map((d) => d.deck),
    seats: decks.map(() => ({ human: false, difficulty: "adept" })), preferences: { autoPass: true, autoTap: true },
  });
  const seen = {};
  let frames = 0;
  try {
    while (frame.mode !== "over") {
      frame = host.next();
      frames++;
      for (const e of frame.events) seen[e.type] = (seen[e.type] ?? 0) + 1;
    }
    console.log(JSON.stringify({
      seed: first + g, decks: decks.map((d) => d.name), winners: frame.over.winners, reason: frame.over.reason,
      turns: frame.view.turnInfo.turnNumber, decisions: frame.decisions, frames, ms: Math.round(performance.now() - started),
      life: frame.view.players.map((p) => p.life), ...(args.includes("--events") ? { seen } : {}),
    }, (_k, v) => (typeof v === "bigint" ? Number(v) : v)));
  } catch (e) {
    failures++;
    console.error("seed " + (first + g), e);
  }
}
await server.close();
process.exit(failures ? 1 : 0);
