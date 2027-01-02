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

/** Plays until the person has announced a spell. Payment stays manual, so it waits at its cost. */
function announce() {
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
        return { host, now: host.answer(cast), hand, board };
      } else now = host.answer("passPriority");
    } else now = host.answer(q.defaultOnTimeout);
    now = settle(host, now);
  }
  throw new Error("No spell could be cast.");
}

test("REQ-CAST-001: an announced spell can be taken back", () => {
  const { host, now, hand, board } = announce();
  expect(now.casting).not.toBeNull();
  expect(now.canCancel).toBe(true);
  const back = host.cancel();
  expect(back.casting).toBeNull();
  expect(back.pending.choiceType).toBe("PRIORITY_ACTION");
  expect(back.view.zones.stack).toHaveLength(0);
  expect(back.view.zones.hands.PLAYER_1).toHaveLength(hand);
  expect(back.view.zones.battlefield).toHaveLength(board);
  expect("notCancelled" in back).toBe(false);
});

test("REQ-CAST-001: a take-back that did not restore the position says so and keeps its events", () => {
  const { host } = announce();
  // As if a card had left the hand on the way.
  host.casting.before.hand += 1;
  const kept = { type: "LifeChangedEvent", playerId: "PLAYER_1", delta: -1 };
  host.events.push(kept);
  const now = host.cancel();
  expect(now.notCancelled).toBe(true);
  expect(now.events).toContainEqual(kept);
  expect("notCancelled" in host.frame()).toBe(false);
});

test("REQ-CAST-001: a take-back never passes priority", () => {
  const { host } = announce();
  host.cancel();
  // As if the spell had been announced without a payment, so that its caster has priority again.
  const asked = host.pending;
  expect(asked.choiceType).toBe("PRIORITY_ACTION");
  host.casting = { chooser: asked.chooser, before: { ...host.position(asked.chooser), stack: -1 } };
  const now = host.cancel();
  expect(host.pending).toBe(asked);
  expect(now.casting).toBeNull();
  expect(now.notCancelled).toBe(true);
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

test("REQ-NFR-003: no pile lies under the raised edge of a table or on another pile", async () => {
  const { pile, seating } = await server.ssrLoadModule("/src/game/layout.ts");
  const { INNER } = await server.ssrLoadModule("/src/battlefields/ziggurat/table.ts");
  const { OUTLINE: deck, inside } = await server.ssrLoadModule("/src/battlefields/neon/deck.ts");
  const { OUTLINE: slab } = await server.ssrLoadModule("/src/battlefields/meridian/table.ts");
  for (const tall of [false, true]) for (const count of [2, 3, 4]) {
    const players = Array.from({ length: count }, (_, i) => ({ playerId: `p${i}` }));
    const seats = seating({ players }, "p0", tall), seen = [];
    for (const { playerId } of players) for (const zone of ["library", "graveyard", "exile", "command"]) {
      const { position: { x, z }, scale } = pile(playerId, seats, zone), w = scale / 2, h = scale * 0.7;
      const name = `${tall ? "tall" : "wide"}, ${count} players, ${playerId}: ${zone}`;
      expect(Math.abs(x) + w, name).toBeLessThan(INNER[0]);
      expect(Math.abs(z) + h, name).toBeLessThan(INNER[1]);
      // The frame of these two reaches 0.2 inwards.
      for (const outline of [deck, slab]) for (const dx of [-w - 0.2, w + 0.2]) for (const dz of [-h - 0.2, h + 0.2])
        expect(inside(outline, x + dx, z + dz), name).toBe(true);
      for (const o of seen) expect(Math.abs(x - o.x) >= w + o.w || Math.abs(z - o.z) >= h + o.h, `${name} and ${o.name}`).toBe(true);
      seen.push({ name, x, z, w, h });
    }
  }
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

/* The frames below ask made-up questions at a real position, so no special cards are needed. */
/** A person at their first decision after the opening hand. */
function seated(prefs = {}) {
  const { host, frame } = match([true, false], { preferences: { autoPass: true, autoTap: true, ...prefs } });
  const now = settle(host, frame);
  const next = settle(host, host.answer({ keepHand: { bottom: [] } }));
  expect(now.mode + next.mode).toBe("humanhuman");
  expect(next.pending.choiceType).toBe("PRIORITY_ACTION");
  return { host, now: next };
}
const number = (id) => Number(id.slice(4));

test("REQ-CORE-004: a library search shows its candidates and nothing else", () => {
  const { host, now } = seated();
  const all = host.engine.getOmniscientState(host.session).zones;
  const library = all.libraries.PLAYER_1, [mine] = now.view.zones.hands.PLAYER_1, [theirs] = all.hands.PLAYER_2;
  expect("revealed" in now).toBe(false);
  const real = host.pending;
  const ids = [library[3], library[5], mine, theirs].map((c) => number(c.objectId));
  host.pending = { ...real, choiceType: "SELECT_OBJECTS_FROM_ZONE", payload: { candidates: ids }, min: 0, max: 1 };
  const search = host.frame();
  expect(search.mode).toBe("human");
  expect(Object.keys(search.revealed).sort()).toEqual([library[3].objectId, library[5].objectId].sort());
  expect(search.revealed[library[3].objectId]).toEqual(library[3]);
  // The rest of the frame still names no other library card.
  expect(JSON.stringify(search.view, (_k, v) => (typeof v === "bigint" ? String(v) : v))).not.toContain('"' + library[4].objectId + '"');

  // Face-down cards and anything unknown stay out.
  const omniscient = host.engine.getOmniscientState.bind(host.engine);
  host.engine.getOmniscientState = (session) => {
    const state = structuredClone(omniscient(session));
    state.zones.libraries.PLAYER_1[3].status.faceDown = true;
    delete state.zones.libraries.PLAYER_1[5].status;
    return state;
  };
  expect("revealed" in host.frame()).toBe(false);
  host.engine.getOmniscientState = omniscient;

  // Nobody but the chooser gets them.
  host.viewer = null;
  const cover = host.frame();
  expect(cover.mode).toBe("handoff");
  expect("revealed" in cover).toBe(false);
  host.humans.clear();
  const watched = host.frame();
  expect(watched.mode).toBe("auto");
  expect("revealed" in watched).toBe(false);
});

test("REQ-CORE-004: an order shows only as many copies as the player knows", () => {
  const { host } = seated();
  const { libraries } = host.engine.getOmniscientState(host.session).zones;
  const library = libraries.PLAYER_1;
  // Two copies of one card. The player knows of one.
  const twins = library.map((c) => library.filter((d) => d.cardDefId === c.cardDefId)).find((l) => l.length > 1);
  const view = host.engine.getPlayerView.bind(host.engine);
  let known = [twins[0].cardDefId];
  host.engine.getPlayerView = (...args) => {
    const v = structuredClone(view(...args));
    v.zones.libraries.PLAYER_1.knownContents = known;
    return v;
  };
  host.pending = { ...host.pending, choiceType: "ORDER_CARDS", payload: { cards: twins.slice(0, 2).map((c) => number(c.objectId)), destinations: ["Top", "Bottom"] } };
  expect(Object.keys(host.frame().revealed)).toEqual([twins[0].objectId]);
  known = [];
  expect("revealed" in host.frame()).toBe(false);
});

test("REQ-CAST-001: automatic passing stops for floating mana and where the player asked for it", () => {
  const { host } = seated();
  const q = host.pending, view = host.engine.getPlayerView.bind(host.engine);
  let change = () => {};
  host.engine.getPlayerView = (...args) => {
    const v = structuredClone(view(...args));
    change(v);
    return v;
  };
  const own = (v) => { v.zones.stack = [{ objectId: "OBJ_1", controllerId: "PLAYER_1" }]; };
  const ending = (v) => {
    v.zones.stack = [];
    Object.assign(v.turnInfo, { phase: "ENDING", step: "END", activePlayerId: "PLAYER_1" });
  };
  change = own;
  expect(host.obvious(q)).toBe("passPriority");
  host.preferences({ autoPass: true, autoTap: true, stopOwnSpell: true });
  expect(host.obvious(q)).toBeNull();
  // Keys that are left out are off.
  host.preferences({ autoPass: true, autoTap: true });
  expect(host.obvious(q)).toBe("passPriority");
  change = ending;
  expect(host.obvious(q)).toBe("passPriority");
  host.preferences({ stopEndStep: true });
  expect(host.obvious(q)).toBeNull();
  host.preferences({});
  change = (v) => {
    ending(v);
    v.players.find((p) => p.playerId === "PLAYER_1").manaPool = [{ color: "GREEN", amount: 1, restrictions: [] }];
  };
  expect(host.obvious(q)).toBeNull();
  // Mana of somebody else is no reason to stop.
  change = (v) => {
    ending(v);
    v.players.find((p) => p.playerId === "PLAYER_2").manaPool = [{ color: "GREEN", amount: 1, restrictions: [] }];
  };
  expect(host.obvious(q)).toBe("passPriority");
});

test("REQ-CAST-001: the graveyard order is only asked for on request", () => {
  const { host } = seated({ autoPass: false });
  const answer = { submitOrdering: { top: [], bottom: [], graveyard: [1, 2] } };
  const q = { ...host.pending, choiceType: "ORDER_CARDS", payload: { cards: [1, 2], destinations: ["Graveyard"] }, defaultOnTimeout: answer };
  expect(host.obvious(q)).toEqual(answer);
  expect(host.obvious({ ...q, payload: { ...q.payload, destinations: ["Top", "Graveyard"] } })).toBeNull();
  host.preferences({ orderGraveyard: true });
  expect(host.obvious(q)).toBeNull();
});

test("REQ-API-002: subtypes are told in the words of the cards", async () => {
  const { host } = seated();
  const { faceOf, kindSamples } = await server.ssrLoadModule("/src/game/pack.ts");
  const known = { a: ["Kin001", "Scout"], b: ["Kin002", "Kin003"] };
  host.engine.getCardDefinition = (id) => {
    if (!known[id]) throw new Error("unknown card");
    return { faces: [{ subtypes: known[id] }] };
  };
  const cards = {
    a: { name: "A", typeLine: "Creature — Glimmerling Scout", types: ["CREATURE"] }, b: { name: "B", typeLine: "Creature — Duskling Dawnling" },
    c: { name: "C", typeLine: "Creature — Scout" }, d: { name: "D", typeLine: "Creature — Scout Glimmerling Ghostling" }, e: { name: "E", typeLine: "Instant" },
  };
  const samples = kindSamples({ decks: [], cards });
  expect(samples).toEqual({ c: ["Scout"], a: ["Glimmerling", "Scout"], b: ["Duskling", "Dawnling"], d: ["Scout", "Glimmerling", "Ghostling"] });
  // Two unknown words could be meant either way.
  const kinds = host.kinds(samples);
  expect(kinds).toEqual({ Kin001: "Glimmerling" });
  const view = { cardDefId: "a", counters: {}, evaluatedCharacteristics: { name: "A", cardTypes: ["CREATURE"], subtypes: ["Kin001", "Scout"], colors: [], abilities: [], power: 1, toughness: 1 } };
  expect(faceOf(view, { decks: [], cards, kinds }).typeLine).toBe("Creature — Glimmerling Scout");
});

test("REQ-API-002: questions with a single answer answer themselves", () => {
  const { host } = seated({ autoPass: false });
  const ask = (choiceType, payload, other) => host.obvious({ ...host.pending, choiceType, min: 1n, max: 1n, payload, ...other });
  const modes = (labels, modeCosts) => ask("CHOOSE_MODES", { labels, modeCosts, repeatsAllowed: false });
  const enters = (effects, event = "ZONE_CHANGE") => ask("CHOOSE_REPLACEMENT_EFFECT", { event, effects });
  const own = (alternative) => ({ configureCosts: { alternative, additional: [], x: null, symbol_options: [], harmonize: null } });
  const cost = (alternativeCosts, xRange, alternative) => ask("CHOOSE_COSTS_AND_X", { alternativeCosts, additionalCosts: [], xRange, symbolSlots: [], harmonizeCandidates: [] }, { defaultOnTimeout: own(alternative) });
  const targets = (...ids) => ask("CHOOSE_TARGETS", { slots: [{ min: 1n, max: 1n, legal: ids.map((player) => ({ player })), current: [] }], mayKeepIllegal: false });
  const may = (max) => ask("CHOOSE_OPTIONAL_TRIGGER", { description: "Swap it" }, { max });
  expect(may(0n)).toBe("no");
  expect(targets(2n)).toEqual({ selectTargets: { targets: [[{ player: 2n }]] } });
  expect(modes(["One"], [""])).toEqual({ selectModes: { modes: [0] } });
  expect(ask("CHOOSE_PLAYER", { players: [2n] })).toEqual({ submitPlayer: { player: 2n } });
  expect(enters(["7:f0a0.entry.0", "7:f0a0.entry.1"])).toEqual({ selectReplacement: { index: 0 } });
  expect(enters(["7:f0a0", "7:f0a0.t"])).toEqual({ selectReplacement: { index: 0 } });
  expect(cost(["Free"], null, 0)).toEqual(own(0));
  for (const open of [may(1n), targets(1n, 2n), modes(["One", "Two"], ["", ""]), modes(["One"], ["{2}"]), ask("CHOOSE_PLAYER", { players: [1n, 2n] }),
    enters(["7:f0a0", "7:f0a1"]), enters(["7:f0a0", "8:f0a0"]), enters(["7:f0a0.entry.0", "7:f0a0.entry.1"], "DAMAGE"),
    cost(["Free", "Trade"], null, 0), cost(["Free"], [0n, 4n], 0), cost(["Free"], null, null)]) expect(open).toBeNull();
});

test("REQ-API-002: a dry run returns the engine's reasons", async () => {
  const { host } = seated();
  expect(host.legal("passPriority")).toEqual({ legal: true, failures: [], redacted: false, invalidChoice: false });
  const failures = [{ kind: "TIMING", required: "OWN_TURN" }];
  host.engine.explainLegality = () => ({ legal: false, failures, redacted: true, invalidChoice: false, permissions: [] });
  const verdict = host.legal("passPriority");
  expect(verdict).toEqual({ legal: false, failures, redacted: true, invalidChoice: false });
  const { verdictText } = await server.ssrLoadModule("/src/ui/reasons.ts");
  expect(verdictText(verdict)).toBe("Only on your turn. Something hidden also affects this.");
  expect(verdictText({ legal: false, failures: [], redacted: false, invalidChoice: true })).toBe("That choice isn't allowed.");
  host.pending = null;
  expect(host.legal("passPriority")).toEqual({ legal: false, failures: [], redacted: false, invalidChoice: false });
});

test("REQ-CAST-001: a payment preview is a legal answer and is never sent by itself", async () => {
  const { host } = seated();
  const { manaPart } = await server.ssrLoadModule("/src/host/host.ts");
  expect(manaPart("{2}{G}{G}, TAP_SOURCE")).toEqual({ generic: 2, green: 2 });
  expect(manaPart("{0}")).toBeNull();
  expect(manaPart("{1}{G/W}")).toBeNull();

  host.pending = { ...host.pending, choiceType: "PAY_MANA_AND_COSTS", payload: { lockedTotal: "{1}{G}", methods: [], manaAbilities: [], autoPay: true, optional: false, cancellable: true } };
  const asked = [], sent = [];
  host.engine.submitAction = (...args) => sent.push(args);
  host.engine.previewAutoTap = (_session, _seat, cost) => {
    asked.push(cost);
    return [{ activations: [] }, { activations: [{ source: 8, abilityId: "bad" }] }, { activations: [{ source: 5, abilityId: "a0" }, { source: 5, abilityId: "a1" }] }];
  };
  host.engine.explainLegality = (_session, _seat, { response }) => ({ legal: response.payCosts.mana_abilities[0][1] !== "bad", failures: [], redacted: false, invalidChoice: false });
  expect(host.frame().paymentPreview).toEqual({
    answer: { payCosts: { auto_pay: true, methods: [], mana_abilities: [[5, "a0"], [5, "a1"]] } }, sources: ["OBJ_5"],
  });
  expect(asked[0]).toEqual({ generic: 1, green: 1 });
  expect(sent).toEqual([]);
  host.engine.explainLegality = () => ({ legal: false, failures: [], redacted: false, invalidChoice: false });
  expect("paymentPreview" in host.frame()).toBe(false);
  host.engine.previewAutoTap = () => { throw new Error("no plan"); };
  expect("paymentPreview" in host.frame()).toBe(false);
});

test("REQ-FMT-001: the deck check names the card, the rule and the missing support", () => {
  const { host } = match([true, false]);
  const deck = structuredClone(pack.decks[0].deck), [first] = deck.main;
  first.count--;
  deck.main.push({ cardDefId: "test.absent", count: 1 });
  const report = host.engine.getCardSupportReport.bind(host.engine);
  host.engine.getCardSupportReport = (filter) => filter.cardDefId === first.cardDefId
    ? [{ cardDefId: first.cardDefId, status: "PARTIAL", knownGaps: ["test gap"], residue: [], lints: [], faults: ["test fault"], stale: false }]
    : report(filter);
  const check = host.checkDeck("core-duel", deck);
  expect(Object.keys(check).sort()).toEqual(["errors", "gaps", "valid", "warnings"]);
  expect(check.valid).toBe(false);
  for (const issue of [...check.errors, ...check.warnings]) {
    expect(typeof issue.code).toBe("string");
    expect(typeof issue.message).toBe("string");
  }
  expect(check.errors.some((e) => e.cardDefId === "test.absent")).toBe(true);
  expect(check.gaps[first.cardDefId]).toEqual({ status: "PARTIAL", knownGaps: ["test gap"], residue: [], faults: ["test fault"] });
});

test("saving a replay or asking a question keeps the moment that is already played", () => {
  let played = 0, planned = null;
  const host = { next: () => ({ mode: "auto", seq: ++played }), replay: () => new Uint8Array([1]), legal: () => ({ legal: true }) };
  const replies = [];
  const ahead = new Ahead(host, (reply) => replies.push(reply), (task) => {
    planned = task;
    return () => { planned = null; };
  });
  const call = (method) => ahead.handle({ id: replies.length, method, args: [] });
  call("next");
  planned();
  expect(played).toBe(2);
  call("replay");
  call("legal");
  call("next");
  expect(replies.at(-1).value.seq).toBe(2);
});

test("the requested seat starts a game", () => {
  for (const first of [0, 1]) {
    let { host, frame } = match([false, false], { first });
    while (!frame.view.turnInfo.activePlayerId) frame = host.next();
    expect(frame.view.turnInfo.activePlayerId).toBe("PLAYER_" + (first + 1));
  }
});

test("a match of three games counts wins, and a drawn game is played again", async () => {
  const { newSeries, record, goesOn, score } = await server.ssrLoadModule("/src/game/series.ts");
  const names = ["Wren", "Tamsin"], decks = [pack.decks[0].deck, pack.decks[1].deck];
  const series = newSeries(3, 1n, [], decks);
  record(series, []);
  expect([series.wins, series.chooser, goesOn(series)]).toEqual([[0, 0], null, true]);
  record(series, [0]);
  expect(series.chooser).toBe(1);
  expect(score(series, names, 0)).toBe("You lead 1–0");
  // The start still belongs to the last player who lost.
  record(series, []);
  expect([series.wins, series.chooser]).toEqual([[1, 0], 1]);
  record(series, [1]);
  expect([score(series, names, null), series.chooser, goesOn(series)]).toEqual(["The match is tied 1–1", 0, true]);
  record(series, [1]);
  expect([score(series, names, 0), goesOn(series)]).toEqual(["Tamsin wins the match 2–1", false]);
  // One game, or a table for more than two, has no match to count.
  expect(goesOn(newSeries(1, 1n, [], decks))).toBe(false);
  expect(newSeries(3, 1n, [], [...decks, decks[0]]).bestOf).toBe(1);
});

test("a land shows every color it makes and a searching land shows none", async () => {
  const { landColors } = await server.ssrLoadModule("/src/game/reading.ts");
  expect(landColors([], "{T}: Add {G} or {W}.")).toEqual(["W", "G"]);
  expect(landColors(["Island", "Swamp"], "")).toEqual(["U", "B"]);
  expect(landColors([], "{T}: Add one mana of any color.")).toEqual(["W", "U", "B", "R", "G"]);
  expect(landColors([], "{T}: Add {C}.\n{T}, Pay 1 life: Add {R}.")).toEqual(["R", "C"]);
  // Symbols of a cost and names of land types that are only searched for do not count.
  expect(landColors([], "{G}, {T}, Sacrifice this land: Search your library for a Forest or Plains card.")).toEqual([]);
});

test("REQ-API-002: a token that an effect defines has the name that the engine gives", async () => {
  const { faceOf } = await server.ssrLoadModule("/src/game/pack.ts");
  const named = (cardDefId, name) => faceOf({ cardDefId, counters: {}, evaluatedCharacteristics: {
    name, manaCost: null, cardTypes: ["CREATURE"], subtypes: ["Warrior"], colors: ["R"], power: 1, toughness: 1, abilities: [] } },
  { cards: { "test.known": { name: "Known Scout" } } }).name;
  expect(named("inline." + "c4d3".repeat(16), "Warrior Token")).toBe("Warrior Token");
  expect(named("test.known", "test.known")).toBe("Known Scout");
  expect(named("test.new_scout", "test.new_scout")).toBe("New Scout");
});

test("REQ-API-002: trigger labels are read without showing an id", async () => {
  const { abilityText, parseTrigger } = await server.ssrLoadModule("/src/game/reading.ts");
  expect(parseTrigger("object 12 ability a1")).toEqual({ source: "OBJ_12", ability: "a1", about: [] });
  expect(parseTrigger("player 2 ability a3")).toEqual({ source: "PLAYER_2", ability: "a3", about: [] });
  expect(parseTrigger("hidden card ability a1")).toEqual({ source: null, ability: "a1", about: [] });
  expect(parseTrigger("object 12 ability a1 with who=player 2, what=object 31")).toEqual({ source: "OBJ_12", ability: "a1", about: ["PLAYER_2", "OBJ_31"] });
  expect(parseTrigger("Draw a card.")).toBeNull();

  // Matched by id and place in the text, not by the order of the list.
  const text = "Vigilance\nWhen this enters, draw a card.\nWhenever this attacks, gain 1 life.";
  const abilities = [
    { abilityId: "late", kind: "TRIGGERED", textSpan: [43, 80] }, { abilityId: "word", kind: "KEYWORD", textSpan: [0, 9] },
    { abilityId: "early", kind: "TRIGGERED", textSpan: [10, 42] },
  ];
  expect(abilityText(text, abilities, "late")).toBe("Whenever this attacks, gain 1 life.");
  expect(abilityText(text, abilities, "early")).toBe("When this enters, draw a card.");
  expect(abilityText(text, abilities, "absent")).toBe("");

  // The chapters of a story start with their numbers.
  const story = "(Add a counter after your draw step.)\nI — Draw a card.\nII, III — Gain 1 life.";
  const chapters = [["c1", [0, 0]], ["c2", [1, 4]], ["c3", [1, 4]]].map(([abilityId, textSpan]) => ({ abilityId, kind: "TRIGGERED", textSpan }));
  expect(chapters.map((c) => abilityText(story, chapters, c.abilityId))).toEqual(["I — Draw a card.", "II, III — Gain 1 life.", "II, III — Gain 1 life."]);
});

test("REQ-API-002: chosen modes are told in the words of the card", async () => {
  const { chosenModes } = await server.ssrLoadModule("/src/game/reading.ts");
  const { modePlaces } = await server.ssrLoadModule("/src/host/host.ts");
  const text = "Choose one or both:\n• Draw a card.\n• Gain 2 life.";
  expect(chosenModes(text, [[1, 2]])).toEqual(["Gain 2 life."]);
  expect(chosenModes(text, [[0, 2], [1, 2]])).toEqual(["Draw a card.", "Gain 2 life."]);
  expect(chosenModes(text + "\nVigilance\n• One.\n• Two.", [[0, 2]])).toEqual(["Option 1"]);
  expect(chosenModes(text, [[2, 3]])).toEqual(["Option 3"]);
  // Modes that each have a price of their own.
  expect(chosenModes("Choose some.\n+ {1} — Draw a card.\n+ {2}{U} — Gain 2 life.", [[0, 2], [1, 2]])).toEqual(["Draw a card.", "Gain 2 life."]);

  // Ids are opaque. Two abilities may use the same ones.
  const list = (...ids) => ({ min: 1, max: 1, modes: ids.map((id) => ({ id })) });
  const card = { faces: [{ abilities: [{ id: "a", modes: list("x", "y") }, { id: "b", modes: list("y", "z", "x") }] }] };
  expect(modePlaces(card, "a", ["y"])).toEqual([[1, 2]]);
  expect(modePlaces(card, "b", ["x"])).toEqual([[2, 3]]);
  expect(modePlaces(card, null, ["z"])).toEqual([[1, 3]]);
  expect(modePlaces(card, null, ["x"])).toEqual([]);
});

test("REQ-CORE-004: the history tells more and stays silent about unseen cards", async () => {
  const { narrate } = await server.ssrLoadModule("/src/game/narrate.ts");
  const { UNKNOWN } = await server.ssrLoadModule("/src/game/reading.ts");
  const view = { zones: { battlefield: [], stack: [] } };
  const names = { PLAYER_1: "First", PLAYER_2: "Second", OBJ_1: "Synthetic Card" };
  const lines = narrate([
    { type: "ZoneChangedEvent", objectId: "OBJ_1", from: "BATTLEFIELD", to: "EXILE" },
    { type: "ZoneChangedEvent", objectId: "OBJ_9", from: "HAND", to: "LIBRARY" },
    { type: "CardRevealedEvent", objectId: "OBJ_9" },
    { type: "DamageDealtEvent", target: { kind: "PLAYER", id: "PLAYER_2" }, amount: 3 },
    { type: "LifeChangedEvent", playerId: "PLAYER_2", delta: -3 },
    { type: "LifeChangedEvent", playerId: "PLAYER_1", delta: 2 },
    { type: "EngineFaultEvent", kind: "BUDGET_EXCEEDED", details: null },
    { type: "PlayerLeftGameEvent", playerId: "PLAYER_2", reason: "CONCEDED" },
  ], view, view, (id) => names[id] ?? UNKNOWN).map((l) => l.text);
  expect(lines).toEqual([
    "Synthetic Card goes from the battlefield to exile.", "Second takes 3 damage.", "First gains 2 life.",
    "The rules engine could not carry something out and went on (budget exceeded).", "Second concedes and leaves the game.",
  ]);
  expect(lines.join(" ")).not.toMatch(/OBJ_|PLAYER_/);
});

test("REQ-API-002: the rest of the own turn can be passed at once", () => {
  const { host, frame } = match([true, false], { preferences: { autoPass: false, autoTap: true } });
  let now = settle(host, frame);
  expect(() => host.passTurn()).toThrow();
  for (let i = 0; i < 200 && !now.canPassTurn; i++) now = settle(host, host.answer(now.pending.choiceType === "PRIORITY_ACTION" ? "passPriority" : now.pending.defaultOnTimeout));
  expect(now.canPassTurn).toBe(true);
  expect(now.view.turnInfo.activePlayerId).toBe("PLAYER_1");
  expect(now.view.zones.stack).toEqual([]);
  const turn = now.view.turnInfo.turnNumber, asked = now.decisions;
  const seen = [];
  now = host.passTurn();
  for (seen.push(...now.events); now.mode === "auto"; seen.push(...now.events)) now = host.next();
  expect(seen.some((e) => e.type === "ShortcutAppliedEvent" && e.playerId === "PLAYER_1")).toBe(true);
  // It ends with the turn, or earlier at a choice that is not a pass.
  expect(now.mode === "over" || now.view.turnInfo.turnNumber > turn || now.pending.choiceType !== "PRIORITY_ACTION").toBe(true);
  expect(now.decisions).toBeGreaterThan(asked);
});

test("REQ-CORE-004: results of chance and votes are told and marked", async () => {
  const { narrate } = await server.ssrLoadModule("/src/game/narrate.ts");
  const view = { zones: { battlefield: [], stack: [] } };
  const names = { PLAYER_1: "First", PLAYER_2: "Second" };
  const lines = narrate([
    { type: "DieRolledEvent", playerId: "PLAYER_1", sides: 20, natural: 12, result: 14 },
    { type: "DieRolledEvent", playerId: "PLAYER_1", sides: 6, natural: 3, result: 3 },
    { type: "CoinFlippedEvent", playerId: "PLAYER_2", heads: true, won: false },
    { type: "VoteCastEvent", playerId: "PLAYER_1", targetId: "PLAYER_2", label: null },
    { type: "VoteCastEvent", playerId: "PLAYER_2", targetId: null, label: "MERCY" },
  ], view, view, (id) => names[id]);
  expect(lines.map((l) => l.text)).toEqual([
    "First rolls 12 on a 20-sided die, which counts as 14.", "First rolls 3 on a 6-sided die.",
    "Second flips a coin: heads, and loses the flip.", "First votes for Second.", "Second votes for mercy.",
  ]);
  expect(lines.every((l) => l.loud)).toBe(true);
});

test("REQ-API-002: options that stand for cards are recognised", async () => {
  const { cardOption } = await server.ssrLoadModule("/src/ui/words.ts");
  expect(cardOption("2. Synthetic Card [test.card]")).toEqual({ name: "Synthetic Card", id: "test.card", about: "" });
  expect(cardOption("3. Synthetic Card [test.card] (companion)")).toEqual({ name: "Synthetic Card", id: "test.card", about: "Companion" });
  expect(cardOption("Decline")).toBeNull();
});

/** Runs an import one engine call at a time. */
function slices(host, first) {
  const seen = [first];
  while (seen.at(-1).step !== "DONE") seen.push(host.work(0));
  return seen;
}
const names = (seen) => [...new Set(seen.map((s) => s.step))];

test("REQ-ING-017: a card update changes an older database once, and its receipt goes on", () => {
  const extra = (name) => new Uint8Array(readFileSync(new URL("data/" + name, import.meta.url)));
  const host = new MatchHost(), old = extra("earlier.fpdb"), update = extra("lumen.fpup");
  const { receipt } = slices(host, host.begin(old, null)).at(-1);
  const first = host.begin(old, receipt, update);
  expect(first.update).toEqual({ replaced: 1, added: 0, current: 0, kept: 0 });
  const done = slices(host, first).at(-1);
  const cards = (h) => JSON.stringify(h.engine.getCardSupportReport().concat(Object.keys(pack.cards).map((id) => h.engine.getCardDefinition(id))));
  const newest = new MatchHost();
  newest.load(database);
  expect(cards(host)).toBe(cards(newest));
  expect(done.aside).toBe(0);
  expect(slices(host, host.begin(first.database, done.receipt)).some((s) => s.step === "CHECK")).toBe(false);
  const again = host.begin(first.database, done.receipt, update);
  expect(again.update).toEqual({ replaced: 0, added: 0, current: 1, kept: 0 });
  expect(again.database).toBeUndefined();
  expect(() => host.begin(old, null, database)).toThrow();
});

test("REQ-API-002: an import goes through its steps in slices, and a receipt shortens the next one", () => {
  const host = new MatchHost();
  const seen = slices(host, host.begin(database, null)), done = seen.at(-1);
  expect(names(seen)).toEqual(["VERIFY", "READ", "CHECK", "TRY", "FINISH", "DONE"]);
  expect(seen.length).toBeGreaterThan(names(seen).length);
  for (const { step, done: n, total, steps, ...rest } of seen) {
    expect(steps).toContain(step);
    expect(n).toBeLessThanOrEqual(total);
    if (step !== "DONE") expect(rest).toEqual({});
  }
  expect(done.formats.some((f) => f.id === "core-duel" && f.min === 2)).toBe(true);
  expect(typeof done.receipt).toBe("string");
  expect(() => host.work(0)).toThrow("No import is running.");

  const again = slices(host, host.begin(database, done.receipt));
  expect(names(again)).toEqual(["VERIFY", "READ", "FINISH", "DONE"]);
  expect(again.at(-1).formats).toEqual(done.formats);

  const bad = slices(host, host.begin(database, "not a receipt"));
  expect(names(bad)).toEqual(names(seen));
  expect(bad.at(-1).formats).toEqual(done.formats);
});

test("REQ-API-002: the cards in use stay until an import is complete", () => {
  const { host } = match([true, false]);
  const { engine } = host;
  const works = () => host.engine === engine && host.checkDeck("core-duel", pack.decks[0].deck).valid;
  host.begin(database, null);
  host.work(0);
  expect(works()).toBe(true);
  // A second import takes the place of the first.
  expect(host.begin(database, null).step).toBe("VERIFY");
  const damaged = database.slice();
  damaged[damaged.length >> 1] ^= 1;
  expect(() => slices(host, host.begin(damaged, null))).toThrow();
  expect(works()).toBe(true);
  expect(() => host.begin(new Uint8Array([1, 2, 3]), null)).toThrow();
  expect(works()).toBe(true);
  host.begin(database, null);
  host.filling.engine.continueCardDatabase = () => ({ step: "DONE", done: 1, total: 1, steps: ["DONE"], report: { rejected: [{ cardDefId: "test.card", reason: "test reason" }] }, receipt: null });
  expect(() => host.work(0)).toThrow("test.card: test reason");
  expect(works()).toBe(true);
  slices(host, host.begin(database, null));
  expect(host.engine).not.toBe(engine);
});

test("REQ-API-002: an import sizes its engine calls by measured time", () => {
  const host = new MatchHost(), budgets = [], real = performance.now;
  let clock = 0, left = 400;
  host.begin(database, null);
  host.filling.engine.continueCardDatabase = (n) => {
    budgets.push(n);
    clock += n * 5;
    left -= n;
    return { step: "TRY", done: 400 - left, total: 400, steps: ["TRY", "DONE"], report: null, receipt: null };
  };
  performance.now = () => clock;
  try {
    host.work(200);
  } finally {
    performance.now = real;
  }
  expect(budgets[0]).toBe(1);
  expect(budgets.at(-1)).toBe(10);
  expect(Math.max(...budgets)).toBe(10);
  expect(clock).toBeGreaterThanOrEqual(200);
  expect(clock).toBeLessThanOrEqual(250);
});

test("REQ-NFR-003: the steps of an import read as words and numbers", async () => {
  const { engineProgress, countText, READING } = await server.ssrLoadModule("/src/ui/progress.ts");
  const all = ["VERIFY", "READ", "CHECK", "TRY", "FINISH", "DONE"];
  const words = ["Reading the files", "Checking the file", "Reading the cards", "Checking the cards", "Trying out the cards", "Adding the cards", "Checking your decks"];
  expect(READING.steps).toEqual(words);
  const at = (step, steps = all, done = 12345, total = 36668) => engineProgress({ step, steps, done, total });
  expect(all.map((step) => words[at(step).current])).toEqual(words.slice(1));
  expect(at("FINISH", ["VERIFY", "READ", "FINISH", "DONE"])).toMatchObject({ steps: [words[0], words[1], words[2], words[5], words[6]], current: 3 });
  expect(countText(at("TRY"))).toBe("12,345 of 36,668 cards");
  expect(countText(at("VERIFY", all, 1048576, 2621440))).toBe("1.0 of 2.5 MB");
  expect(countText(at("READ", all, 0, 0))).toBe("");
});

test("REQ-ING-008: unread lines are looked up and told in the words of the card", async () => {
  const { gapLines, unreadNote } = await server.ssrLoadModule("/src/ui/reasons.ts");
  const { host } = match([true, false]);
  const [part, full] = pack.decks[0].deck.main.map((row) => row.cardDefId);
  const report = host.engine.getCardSupportReport.bind(host.engine), asked = [];
  host.engine.getCardSupportReport = (filter) => {
    asked.push(filter.cardDefId);
    return filter.cardDefId === part ? [{ cardDefId: part, status: "PARTIAL", knownGaps: [], faults: [], lints: [], stale: false,
      residue: [{ line: 0, text: "First line.\nSecond {G} line.", tokens: [{ text: "First" }] }, { tokens: [{ text: "old" }, { text: "words" }] }] }] : report(filter);
  };
  const gaps = host.gaps([part, full, part, "test.absent"]);
  expect(Object.keys(gaps)).toEqual([part]);
  expect(asked).toEqual([part, full, "test.absent"]);
  expect(gapLines(gaps[part])).toEqual(["Some of this card does not work yet.", "Not read: “First line.\nSecond {G} line.”", "Not understood: “old words”"]);
  // The engine's own wording of a printed line is left out, everything else stays.
  const repeated = { ...gaps[part], knownGaps: ["f0a1: This creature's second line.", "No token art"] };
  expect(gapLines(repeated)).toEqual(["Some of this card does not work yet.", "Known gap: No token art", ...gapLines(gaps[part]).slice(1)]);
  expect(gapLines({ ...gaps[part], knownGaps: ["f0a0: First line.", "f0a2: unsupported operations"] })[1]).toBe("One ability needs something that the engine cannot do yet.");
  expect(gapLines({ ...gaps[part], residue: [{ text: "x".repeat(1200) }] })[1]).toBe("Not read: “" + "x".repeat(1000) + "…”");
  expect(gapLines({ ...repeated, residue: [] })).toEqual(["Some of this card does not work yet.", "Known gap: This creature's second line.", "Known gap: No token art"]);
  expect(host.checkDeck("core-duel", pack.decks[0].deck).gaps).toEqual(gaps);
  expect(unreadNote(1)).toBe("1 card in these decks is not fully read. Its unread lines do nothing.");
  expect(unreadNote(3)).toBe("3 cards in these decks are not fully read. Those lines do nothing.");
});

test("REQ-CORE-004, REQ-ING-008: a hidden or face-down card has no unread lines", async () => {
  const { unreadOf } = await server.ssrLoadModule("/src/game/pack.ts");
  const unread = new Map([["test.card", ["Not read: “A line.”"]]]);
  const card = { cardDefId: "test.card", evaluatedCharacteristics: {}, status: { faceDown: false } };
  expect(unreadOf(card, unread)).toEqual(["Not read: “A line.”"]);
  expect(unreadOf({ ...card, status: { faceDown: true } }, unread)).toEqual([]);
  expect(unreadOf({ ...card, cardDefId: undefined }, unread)).toEqual([]);
  expect(unreadOf({ ...card, evaluatedCharacteristics: undefined }, unread)).toEqual([]);
  expect(unreadOf({ ...card, cardDefId: "test.other" }, unread)).toEqual([]);
  expect(unreadOf(undefined, unread)).toEqual([]);
});

test("REQ-ING-008: asking for unread lines keeps the moment that is already played", () => {
  let played = 0, planned = null;
  const replies = [];
  const ahead = new Ahead({ next: () => ({ mode: "auto", seq: ++played }), gaps: () => ({}) }, (reply) => replies.push(reply), (task) => {
    planned = task;
    return () => { planned = null; };
  });
  ahead.handle({ id: 1, method: "next", args: [] });
  planned();
  ahead.handle({ id: 2, method: "gaps", args: [[]] });
  ahead.handle({ id: 3, method: "next", args: [] });
  expect(replies.map((r) => r.value.seq)).toEqual([1, undefined, 2]);
});
