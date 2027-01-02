// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Card text and engine labels in plain words, without a page. Synthetic cards only.
import { expect, test } from "@playwright/test";
import { build } from "vite";

const root = new URL("..", import.meta.url).pathname;
const load = async (path) => {
  const lib = { entry: root + path, formats: ["es"], fileName: () => "out.js" };
  const [out] = await build({ root, configFile: false, publicDir: false, logLevel: "error", build: { write: false, minify: false, lib } });
  return import("data:text/javascript," + encodeURIComponent(out.output[0].code));
};
let read;
test.beforeAll(async () => { read = await load("src/game/reading.ts"); });

test("REQ-CAST-001: a cost is the printed line behind the engine's label", () => {
  const text = "As an additional cost to cast this spell, you may gather proof 8. (Exile cards worth 8.)\nBoost {4} (You may pay an additional {4}.)\nDraw a card.";
  expect(read.costLines(text, [], "ADDITIONAL.a0")).toEqual(["Gather proof 8"]);
  expect(read.costLines(text, [], "BOOST")).toEqual(["Boost {4}"]);
  expect(read.costLines(text, [], "JUMP_START")).toEqual(["Jump start"]);
  expect(read.costLines(text, [], "{1}{R}")).toEqual(["{1}{R}"]);
  const either = "As an additional cost to cast this spell, sacrifice a creature or discard a card.";
  expect(read.costLines(either, [], "Sacrifice 1 (otherwise Discard 1)")).toEqual(["Sacrifice a creature", "Discard a card"]);
  expect(read.costLines("", [], "Sacrifice 1 (otherwise Discard 1)")).toEqual(["Sacrifice 1", "Discard 1"]);
});

test("REQ-API-002: modes and mana are told in words", () => {
  const text = "Choose two —\n• First.\n• Second.\n• Third.";
  expect(read.modeWords(text, ["a.m0", "a.m2"], [[0, 3], [2, 3]])).toEqual(["First.", "Third."]);
  expect(read.modeWords(text, ["a.m0", "a.m2"], undefined)).toEqual(["Option 1", "Option 3"]);
  expect(read.modeWords("", ["W", "UR", "UU", "Fly high", "UNTAP", "counters"], undefined)).toEqual(["{W} White", "{U}{R} Blue and red", "{U}{U} Blue", "Fly high", "Untap", "Counters"]);
  expect(["a1.mana.r", "intrinsic:Forest", "token0:W", "a1"].map(read.madeMana)).toEqual(["Add {R}", "Add {G}", "Add {W}", ""]);
});

test("REQ-API-002: a card with two sides reads as the side that shows", () => {
  const name = "Test Front // Test Back", text = "Flying\n//\nTrample";
  expect(read.shownSide(name, text, "Test Back")).toEqual({ name: "Test Back", text: "Trample" });
  expect(read.shownSide(name, text, "Test Front")).toEqual({ name: "Test Front", text: "Flying" });
  expect(read.shownSide(name, text, name)).toEqual({ name, text });
  expect(read.enterLines("Flying\nAs this land enters, you may pay 2 life.\nWhen this land enters, draw a card.")).toBe("As this land enters, you may pay 2 life.");
  expect(read.onlyTrigger("Flying\nWhenever you gain life, draw a card. (Once.)")).toBe("Whenever you gain life, draw a card.");
});

// REQ-CAST-001. Only a tap without any other price is made without a question.
test("REQ-CAST-001: a free tap is told from one that costs something", async () => {
  const { freeTap } = await load("src/host/taps.ts");
  const add = { op: "NATIVE_EFFECT", id: "native.mana.add", params: {} };
  const land = (cost, effect) => ({ faces: [{ abilities: [{ abilityId: "a1", cost, effect }] }] });
  const tap = { cost: "TAP_SOURCE" };
  expect(freeTap(null, "intrinsic:Island")).toBe(true);
  expect(freeTap(land([tap], [add]), "a1")).toBe(true);
  expect(freeTap(land([tap], [{ op: "CHOOSE_MODE", modes: [{ id: "W", effect: [add] }] }]), "a1.mana.w")).toBe(true);
  expect(freeTap(land([tap, { cost: "PAY_LIFE" }], [add]), "a1")).toBe(false);
  expect(freeTap(land([tap], [add, { op: "DEAL_DAMAGE" }]), "a1")).toBe(false);
  expect(freeTap(land([tap], [{ ...add, params: { spellBenefit: "haste" } }]), "a1")).toBe(false);
  expect(freeTap(land([tap], [add]), "a2")).toBe(false);
});

test("REQ-EVENT-002: an ability whose source was its price keeps the name of that card", async () => {
  const { Sources } = await load("src/game/narrate.ts");
  const card = (objectId, cardDefId) => ({ objectId, cardDefId, controllerId: "PLAYER_1" });
  const view = (battlefield, stack) => ({ viewerId: "PLAYER_1", zones: { battlefield, stack, command: [], exile: [], graveyards: {} } });
  const show = (sources, controllerId) => {
    sources.attribute({ view: view([card("OBJ_1", "test.path")], []), stack: [], events: [] }, null, () => "");
    sources.start({ source: "OBJ_1", ability: "a0" });
    const after = view([], [{ objectId: "OBJ_9", cardDefId: null, controllerId }]);
    sources.attribute({ view: after, stack: [{ kind: "activated", source: null }], events: [] }, null, () => "");
    return [after.zones.stack[0].cardDefId, sources.ability("OBJ_9")];
  };
  expect(show(new Sources(), "PLAYER_1")).toEqual(["test.path", "a0"]);
  // An ability of someone else is not taken for it.
  expect(show(new Sources(), "PLAYER_2")).toEqual([null, undefined]);
});
