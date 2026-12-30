// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Plays matches in the web version's host, records what it was asked and what it answered, and
// lets the native host repeat them. Every member of every frame must be equal.
//   node tools/parity.mjs [--games 1] [--seed 1] [--format core-duel,leader] [--steps 100] [--record file.json]
// Duels are played to the end, other matches stop after --steps calls. WebAssembly is slow here:
// a duel takes a minute or two. --record only writes the file.
// Needs clients/lumen with its dependencies and data, and the wasm package built from this engine.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createRequire } from "node:module";

const at = (path) => fileURLToPath(new URL(path, import.meta.url));
const args = process.argv.slice(2);
const option = (name, value) => (args.includes("--" + name) ? args[args.indexOf("--" + name) + 1] : value);
const web = at("../../lumen/"), crate = at("../rust/");

const digits = (v) => {
  if (typeof v === "bigint") return v.toString();
  if (Array.isArray(v)) return "[" + v.map(digits).join() + "]";
  if (v && typeof v === "object")
    return "{" + Object.keys(v).filter((k) => v[k] !== undefined).sort().map((k) => JSON.stringify(k) + ":" + digits(v[k])).join() + "}";
  return JSON.stringify(v);
};
/** 32-bit FNV-1a of the JSON text with sorted members. */
function digest(value) {
  let h = 0x811c9dc5;
  for (const b of Buffer.from(digits(value))) h = Math.imul(h ^ b, 0x01000193);
  return h >>> 0;
}

// The packages belong to the web version.
const { resolve } = createRequire(web + "package.json");
const { createServer } = await import(pathToFileURL(resolve("vite")));
const cacheDir = mkdtempSync(join(tmpdir(), "lumen-parity-"));
const server = await createServer({
  root: web, logLevel: "error", appType: "custom", cacheDir,
  server: { middlewareMode: true, hmr: false, watch: null, ws: false }, ssr: { external: ["@fineprint/wasm"] },
});
const { default: init } = await import(pathToFileURL(web + "node_modules/@fineprint/wasm/dist/index.js"));
await init();
const { MatchHost } = await server.ssrLoadModule("/src/host/host.ts");
const pack = JSON.parse(readFileSync(web + "public/data/lumen.json", "utf8"));
const database = new Uint8Array(readFileSync(web + "public/data/lumen.fpdb"));
// A frame ends early when it took long. Without a clock it depends on the match alone.
performance.now = () => 0;

const host = new MatchHost();
const { formats } = host.load(database);

/** Plays one match. People play their first land or spell, change their mind at times, and some leave. */
function record(request, patience, limit) {
  const steps = [];
  const call = (op, ...arg) => {
    let value, result;
    try {
      value = host[op](...(op === "create" ? [request] : arg));
      result = value instanceof Uint8Array ? { digest: digest([...value]) } : op === "legal" ? value
        : { digests: Object.fromEntries(Object.entries(value).map(([k, v]) => [k, digest(v)])), state: value.view.stateHash, mode: value.mode };
    } catch (e) {
      result = { error: String(e instanceof Error ? e.message : e) };
    }
    steps.push({ op, arg: arg[0] ?? null, result });
    return value;
  };
  let frame = call("create"), casts = 0, sulking = false;
  for (let n = 0; frame.mode !== "over" && steps.length < limit; n++) {
    if (frame.mode === "auto") frame = call("next");
    else if (frame.mode === "handoff") frame = call("reveal");
    else if (n > patience) frame = call("concede");
    else {
      const q = frame.pending, actions = q.payload.actions ?? [];
      const land = actions.find((a) => a.playLand), cast = actions.findLast((a) => a.initiateCast);
      const plain = q.choiceType === "MULLIGAN_DECISION" ? { keepHand: { bottom: q.payload.hand.slice(0, Number(q.payload.toBottom)) } }
        : q.choiceType === "PRIORITY_ACTION" ? "passPriority"
        : q.choiceType === "SELECT_OBJECTS_FROM_ZONE" ? { submitObjectSelection: { objects: q.payload.candidates.slice(0, Number(q.min)) } }
        : q.choiceType === "CHOOSE_TARGETS" ? { selectTargets: { targets: q.payload.slots.map((s) => s.legal.slice(0, Number(s.min))) } }
        : q.choiceType === "DECLARE_ATTACKERS" ? { submitAttackers: { attacks: q.payload.attackers.filter(([, t]) => t.length).map(([id, t]) => [id, t[0]]) } }
        : q.defaultOnTimeout;
      const answer = land ?? (sulking ? undefined : cast) ?? plain;
      sulking = false;
      const legal = call("legal", answer);
      const next = call("answer", legal?.legal ? answer : q.defaultOnTimeout) ?? call("answer", q.defaultOnTimeout);
      if (!next) throw new Error("Stuck at " + digits(q));
      frame = next;
      if (answer === cast && frame.canCancel && ++casts % 3 === 0) {
        sulking = true;
        frame = call("cancel") ?? call("next");
      }
    }
  }
  call("replay");
  return { request, steps };
}

const only = option("format"), steps = Number(option("steps", "100")), games = Number(option("games", "1")), first = BigInt(option("seed", "1"));
const levels = ["apprentice", "adept", "archmage"];
const matches = [];
for (const { id, min, max } of formats) {
  if (only && !only.split(",").includes(id)) continue;
  const pool = pack.byFormat?.[id] ?? pack.decks;
  const count = Math.max(min, id === "core-duel" ? 2 : Math.min(max, pool.length));
  for (let g = 0; g < games; g++) {
    const decks = Array.from({ length: count }, (_, i) => pool[(g + i) % pool.length].deck);
    if (!host.valid(id, decks)) continue;
    // Computer players only, then one person, then a shared table with manual payment.
    for (const people of id === "core-duel" || g === 0 ? [0, 1, 2] : [0]) {
      // Seeds use all 64 bits.
      const seed = BigInt.asUintN(64, (first + BigInt(g)) * 0x9e3779b97f4a7c15n + BigInt(people));
      const match = record({
        format: id, seed, decks,
        seats: decks.map((_, i) => ({ human: i < people, difficulty: levels[(i + g + people) % 3] })),
        // Half of the matches with people use the stops and order their graveyard.
        preferences: { autoPass: true, autoTap: people < 2, orderGraveyard: g % 2 === 1 || people === 2, stopOwnSpell: people === 2, stopEndStep: people === 2 },
      }, 300, id === "core-duel" ? Infinity : steps);
      matches.push(match);
      const last = match.steps.at(-2);
      console.log(`${id} ${people} people, seed ${seed}: ${match.steps.length} steps, state ${last.result.state?.slice(0, 16)}`);
    }
  }
}
await server.close();
rmSync(cacheDir, { recursive: true, force: true });

const file = option("record", crate + "target/parity.json");
mkdirSync(crate + "target", { recursive: true });
writeFileSync(file, digits(matches));
if (!args.includes("--record"))
  execFileSync("cargo", ["test", "--locked", "--lib", "the_same_game_as_the_web_version", "--", "--ignored", "--nocapture"], {
    cwd: crate, stdio: "inherit", env: { ...process.env, LUMEN_PARITY: file },
  });
