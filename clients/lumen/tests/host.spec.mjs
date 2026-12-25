// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The match host without a page: privacy, take-backs and shared devices.
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { createServer } from "vite";

const root = new URL("..", import.meta.url).pathname;
let server, MatchHost, pack, database;

test.beforeAll(async ({}, info) => {
  // Nothing here depends on a browser, so one project is enough.
  test.skip(info.project.name !== "chromium");
  server = await createServer({
    root, logLevel: "error", appType: "custom", cacheDir: info.outputPath("vite"),
    server: { middlewareMode: true, hmr: false, watch: null, ws: false }, ssr: { external: ["@fineprint/wasm"] },
  });
  const { default: init } = await import("@fineprint/wasm");
  await init();
  ({ MatchHost } = await server.ssrLoadModule("/src/host/host.ts"));
  pack = JSON.parse(readFileSync(root + "public/data/lumen.json", "utf8"));
  database = new Uint8Array(readFileSync(root + "public/data/lumen.fpdb"));
});
test.afterAll(() => server?.close());

function match(seats, options = {}) {
  const host = new MatchHost();
  host.load(database);
  const frame = host.create({
    format: "core-duel", seed: 11n, decks: [pack.decks[0].deck, pack.decks[1].deck],
    seats: seats.map((human) => ({ human, difficulty: "adept" })),
    preferences: { autoPass: true, autoTap: true }, ...options,
  });
  return { host, frame };
}
/** Plays automatic moments until somebody must act. */
function settle(host, frame) {
  while (frame.mode === "auto") frame = host.next();
  return frame;
}
const open = (frame, seat) => (frame.view.zones.hands[seat] ?? []).filter((c) => c.cardDefId).length;

test("REQ-CORE-004: a player sees only their own hand", () => {
  const { host, frame } = match([true, false]);
  const now = settle(host, frame);
  expect(now.mode).toBe("human");
  expect(open(now, "PLAYER_1")).toBe(7);
  expect(open(now, "PLAYER_2")).toBe(0);
});

test("REQ-CORE-004: a shared device hides every hand until its owner confirms", () => {
  const { host, frame } = match([true, true]);
  const pass = settle(host, frame);
  expect(pass.mode).toBe("handoff");
  expect(pass.pending).toBeNull();
  expect(open(pass, "PLAYER_1") + open(pass, "PLAYER_2")).toBe(0);
  const shown = host.reveal();
  expect(shown.mode).toBe("human");
  expect(open(shown, shown.chooser)).toBe(7);
  const other = shown.chooser === "PLAYER_1" ? "PLAYER_2" : "PLAYER_1";
  expect(open(shown, other)).toBe(0);
  const next = settle(host, host.answer({ keepHand: { bottom: [] } }));
  expect(next.mode).toBe("handoff");
  expect(open(next, "PLAYER_1") + open(next, "PLAYER_2")).toBe(0);
});

test("REQ-CAST-001: an announced spell can be taken back", () => {
  // Payment stays manual, so the announcement waits at its cost.
  const { host, frame } = match([true, false], { preferences: { autoPass: true, autoTap: false } });
  let now = settle(host, frame);
  for (let i = 0; i < 400; i++) {
    const q = now.pending;
    if (now.mode === "over") break;
    if (q.choiceType === "MULLIGAN_DECISION") now = host.answer({ keepHand: { bottom: [] } });
    else if (q.choiceType === "PRIORITY_ACTION") {
      const land = q.payload.actions.find((a) => a.playLand), cast = q.payload.actions.find((a) => a.initiateCast);
      if (land) now = host.answer(land);
      else if (cast) {
        const hand = now.view.zones.hands.PLAYER_1.length, board = now.view.zones.battlefield.length;
        now = host.answer(cast);
        expect(now.casting).not.toBeNull();
        expect(now.canCancel).toBe(true);
        now = host.cancel();
        expect(now.casting).toBeNull();
        expect(now.pending.choiceType).toBe("PRIORITY_ACTION");
        expect(now.view.zones.stack).toHaveLength(0);
        expect(now.view.zones.hands.PLAYER_1).toHaveLength(hand);
        expect(now.view.zones.battlefield).toHaveLength(board);
        return;
      } else now = host.answer("passPriority");
    } else now = host.answer(q.defaultOnTimeout);
    now = settle(host, now);
  }
  throw new Error("No spell could be cast.");
});

test("a conceding player ends a duel", () => {
  const { host, frame } = match([true, false]);
  settle(host, frame);
  const end = host.concede();
  expect(end.mode).toBe("over");
  expect(end.over.losers.map(Number)).toEqual([1]);
});

test("a shared table goes on after one player concedes", () => {
  const { host, frame } = match([true, true, false], { format: "multiplayer", seed: 1n, decks: [0, 1, 2].map((i) => pack.decks[i].deck) });
  settle(host, frame);
  const first = host.reveal().chooser;
  const next = settle(host, host.concede());
  expect(next.mode).toBe("handoff");
  expect(next.chooser).not.toBe(first);
  const shown = host.reveal();
  expect(shown.mode).toBe("human");
  expect(open(shown, shown.chooser)).toBe(7);
});

test("REQ-CORE-004: frames for the next person carry public events only", () => {
  const { host, frame } = match([true, true]);
  // Rebuilds what a spectator would get for every step.
  const engine = host.engine, real = engine.submitAction.bind(engine);
  let expected = [];
  engine.submitAction = (session, ...rest) => {
    const step = real(session, ...rest);
    expected.push(...engine.getDomainEvents(session, "SPECTATOR"));
    return step;
  };
  const text = (events) => JSON.stringify(events, (_k, v) => (typeof v === "bigint" ? String(v) : v));
  let now = frame, covered = 0;
  for (let i = 0; i < 80 && now.mode !== "over"; i++) {
    expected = [];
    if (now.mode === "auto") now = host.next();
    else if (now.mode === "handoff") now = host.reveal();
    else now = host.answer(now.pending.choiceType === "MULLIGAN_DECISION" ? { keepHand: { bottom: [] } }
      : now.pending.choiceType === "PRIORITY_ACTION" ? "passPriority" : now.pending.defaultOnTimeout);
    if (now.mode !== "handoff") continue;
    expect(text(now.events)).toBe(text(expected));
    covered += now.events.length;
  }
  expect(covered).toBeGreaterThan(0);
});
