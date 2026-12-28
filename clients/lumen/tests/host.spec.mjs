// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The match host without a page: privacy, take-backs and shared devices.
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { createServer } from "vite";

const root = new URL("..", import.meta.url).pathname;
let server, MatchHost, Ahead, pack, database;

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
  ({ Ahead } = await server.ssrLoadModule("/src/host/ahead.ts"));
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

for (const late of [true, false])
  test(`every moment arrives once when the page asks ${late ? "before" : "after"} the next one is ready`, () => {
    const { host, frame } = match([true, false], { seed: 5n });
    const replies = [];
    // Stands in for the worker's timers, so that the test decides when they fire.
    const timers = new Set();
    const ahead = new Ahead(host, (reply) => replies.push(reply), (task) => {
      timers.add(task);
      return () => timers.delete(task);
    });
    const fire = (tasks) => tasks.forEach((task) => timers.delete(task) && task());
    const call = (method, ...args) => {
      const waiting = [...timers];
      ahead.handle({ id: replies.length, method, args });
      const reply = replies.at(-1);
      // Late: only the timers that this call overtook fire now. Otherwise the new one does.
      fire(late ? waiting : [...timers]);
      if ("error" in reply) throw new Error(reply.error);
      return reply.value;
    };
    let now = frame, last = 0, asked = 0;
    for (let i = 0; i < 400 && asked < 12 && now.mode !== "over"; i++) {
      if (now.mode === "auto") now = call("next");
      else {
        asked++;
        const q = now.pending;
        now = call("answer", q.choiceType === "MULLIGAN_DECISION" ? { keepHand: { bottom: [] } }
          : q.choiceType === "SELECT_OBJECTS_FROM_ZONE" ? { submitObjectSelection: { objects: q.payload.candidates.slice(0, Number(q.min)) } }
          : q.choiceType === "PRIORITY_ACTION" ? "passPriority" : q.defaultOnTimeout);
      }
      expect(now.seq).toBeGreaterThan(last);
      last = now.seq;
    }
    expect(asked).toBe(12);
  });

test("card text keeps clear of the power and toughness plaque", async () => {
  const { drawRules } = await server.ssrLoadModule("/src/cards/text.ts");
  const box = { x: 44, y: 566, w: 552, h: 240 }, notch = { w: 380, y: 756 };
  let widest = 0, plaque = 0, left = Infinity;
  // Letters of one width are enough: the layout only knows what it measures.
  const pen = {
    font: "", globalAlpha: 1, save() {}, restore() {},
    size() { return Number(/([\d.]+)px/.exec(this.font)[1]); },
    measureText(s) { return { width: s.length * this.size() * 0.47 }; },
    fillText(s, x, y) {
      const end = x + this.measureText(s).width;
      left = Math.min(left, x);
      widest = Math.max(widest, end);
      if (y > notch.y + this.size() * 1.2) plaque = Math.max(plaque, end);
    },
  };
  for (const { description, flavor } of Object.values(pack.cards))
    for (let max = 30; max <= 44; max++)
      drawRules(pen, (description ?? "").replace(/\{[^}]*\}/g, "X"), flavor, { family: "x", color: "", strong: "" }, box, max, 18, "center", () => {}, notch);
  expect(left).toBeGreaterThanOrEqual(box.x - 1);
  expect(widest).toBeLessThanOrEqual(box.x + box.w + 1);
  expect(plaque).toBeLessThanOrEqual(box.x + notch.w + 1);
});

test("REQ-NFR-003: a tall window gets a narrow table with large cards", async () => {
  const { arrange, pile, seating } = await server.ssrLoadModule("/src/game/layout.ts");
  const creature = (seat, i) => ({
    objectId: `${seat}-${i}`, cardDefId: "x", controllerId: seat, status: { tapped: false }, evaluatedCharacteristics: { cardTypes: ["CREATURE"] },
  });
  const view = {
    players: [{ playerId: "a" }, { playerId: "b" }],
    zones: { stack: [], battlefield: ["a", "b"].flatMap((seat) => Array.from({ length: 9 }, (_, i) => creature(seat, i))) },
  };
  const seats = seating(view, "a", true), slots = [...arrange(view, seats).values()];
  expect(slots).toHaveLength(18);
  for (const { pose } of slots) expect(Math.abs(pose.position.x) + pose.scale / 2).toBeLessThanOrEqual(4.6);
  for (const seat of ["a", "b"]) for (const zone of ["library", "graveyard", "exile"]) expect(Math.abs(pile(seat, seats, zone).position.x)).toBeLessThan(4.6);
});

test("REQ-FMT-001: validating drafts never changes the active match", async () => {
  const { host, frame } = match([true, false]);
  const draft = structuredClone(pack.decks[0].deck);
  expect(host.checkDeck("core-duel", draft)).toMatchObject({ valid: true, errors: [] });
  draft.main[0].count--;
  const report = host.checkDeck("core-duel", draft);
  expect(report.valid).toBe(false);
  expect(report.errors[0]).toBeTruthy();
  expect(() => host.checkDeck("unknown", draft)).toThrow(/format/);
  expect(open(settle(host, frame), "PLAYER_1")).toBe(7);
});

test("REQ-NFR-003: imported metadata cannot populate local decks or trust invalid fields", async () => {
  const { readPack, printed } = await server.ssrLoadModule("/src/game/pack.ts");
  const cards = {
    "test.first": { name: "<script>", description: {}, types: [{}, "land"], mtgoId: 42,
      collectorNumber: "13a", colors: ["X", "W"], art: "/../asset", arenaId: -2, rarity: "bad" },
    "test.second": null,
  };
  const collection = readPack({ cards, decks: pack.decks, saved: { fake: true } });
  expect(collection.saved).toBeUndefined();
  expect(collection.cards["test.first"]).toMatchObject({ mtgoId: 42, collectorNumber: "13a", arenaId: undefined });
  expect(printed("test.first", collection)).toMatchObject({
    name: "<script>", text: "", types: ["LAND"], colors: ["W"], art: "asset", rarity: "common",
  });
  expect(printed("test.second", collection).name).toBe("Second");
  const bad = { ...pack.decks[0].deck, commandZone: [{}] };
  expect(() => readPack({ decks: [{ name: "Invalid command", deck: bad }] })).toThrow(/deck/);
});
