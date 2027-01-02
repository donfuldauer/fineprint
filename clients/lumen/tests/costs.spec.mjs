// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Panels for announcing a spell, without a match.
import { expect, test } from "@playwright/test";
import { build } from "vite";

const root = new URL("..", import.meta.url).pathname;
let script;

test.beforeAll(async () => {
  const lib = { entry: root + "src/ui/decision.ts", formats: ["iife"], name: "Decisions", fileName: () => "decision.js" };
  const [out] = await build({ root, configFile: false, publicDir: false, logLevel: "error", build: { write: false, lib } });
  script = out.output[0].code;
});

/** Shows the panel for a question with this default answer. */
const ask = (page, defaultOnTimeout, slot, other) => page.evaluate(({ defaultOnTimeout, slot, other }) => {
  const payload = {
    alternativeCosts: ["First", "Second"], additionalCosts: ["Boost", "Extra"], xRange: [1, 5], symbolSlots: [["Red", "Blue"]], harmonizeCandidates: [7, 8],
  };
  const q = {
    choiceType: "CHOOSE_COSTS_AND_X", payload, requestId: 1, chooser: 1, reason: { cr: "", source: null }, min: 1, max: 1,
    hidden: false, revealTo: [], defaultOnTimeout, options: {},
  };
  if (slot) {
    q.choiceType = "CHOOSE_TARGETS";
    q.payload = { slots: [slot], mayKeepIllegal: false };
  }
  if (other) Object.assign(q, other.q);
  const panel = Decisions.createDecision(q, {
    label: (id) => id, face: () => null, portrait: async () => document.createElement("canvas"), manaGlyph: () => document.createElementNS("http://www.w3.org/2000/svg", "svg"),
    sound: { sfx() {} }, ability: () => "", legal: async () => ({ legal: true, failures: [], redacted: false, invalidChoice: false }),
    trigger: (label) => other?.plain ? null : ({ name: "Synthetic " + label, text: "Do it.", face: null, about: label === "b" ? ["Second player"] : [] }),
    effect: (name) => ({ name, text: "" }), cardNames: () => ["Test Alpha", "Test Beta"], casting: null, preview: other?.preview, ...other?.ctx,
    cost: other?.costs && ((label) => other.costs[label] ?? [label]), side: other?.sides && ((_, i) => other.sides[i]), send: (a) => { window.answer = a; },
  });
  document.body.replaceChildren(panel.element);
  window.pick = (id) => panel.pick({ object: "OBJ_" + id });
}, { defaultOnTimeout, slot, other });
const confirm = async (page) => {
  await page.locator(".lx-primary").click();
  return JSON.parse(await page.evaluate(() => JSON.stringify(window.answer, (_, v) => (typeof v === "bigint" ? Number(v) : v))));
};

// CR 601.2b: a cast for an alternative cost names it, so the panel starts from the default answer.
test("REQ-CAST-001: the cost panel starts from the default answer", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const start = { alternative: 1, additional: [1], x: 3, symbol_options: [1], harmonize: 8 };
  await ask(page, { configureCosts: start });
  const pressed = (name) => page.getByRole("button", { name, exact: true }).getAttribute("aria-pressed");
  expect([await pressed("First"), await pressed("Second")]).toEqual(["false", "true"]);
  await expect(page.getByRole("button", { name: "Regular cost", exact: true })).toHaveCount(0);
  expect([await pressed("None"), await pressed("OBJ_7"), await pressed("OBJ_8")]).toEqual(["false", "false", "true"]);
  await expect(page.getByRole("spinbutton")).toHaveValue("3");
  await expect(page.getByRole("slider")).toHaveValue("3");
  await expect(page.getByRole("radio", { name: "Blue" })).toHaveAttribute("aria-checked", "true");
  expect(await confirm(page)).toEqual({ configureCosts: start });

  // Every part can still be changed, but a cast for another cost has no way back to the regular one.
  await ask(page, { configureCosts: start });
  await page.getByRole("button", { name: "First", exact: true }).click();
  await page.getByRole("button", { name: "Extra", exact: true }).click();
  await page.getByRole("button", { name: "None", exact: true }).click();
  expect(await confirm(page)).toEqual({ configureCosts: { ...start, alternative: 0, additional: [], harmonize: null } });

  const regular = { alternative: null, additional: [], x: 1, symbol_options: [0], harmonize: null };
  await ask(page, { configureCosts: regular });
  expect(await confirm(page)).toEqual({ configureCosts: regular });

  // A default answer of another form.
  await ask(page, "passPriority");
  expect(await confirm(page)).toEqual({ configureCosts: regular });
});

test("REQ-CAST-001 checks a total after negative power offsets another target", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const legal = [{ object: 21 }, { object: 22 }];
  await ask(page, { selectTargets: { targets: [[]] } }, {
    min: 0, max: 2, legal, current: [],
    total: { metric: "POWER", max: 3, values: legal.map((target, i) => ({ target, value: [5, -2][i] })) },
  });
  await page.evaluate(() => window.pick(21));
  await expect(page.locator(".lx-primary")).toBeDisabled();
  await expect(page.getByText("Total power 5 of 3 · Over the limit")).toBeVisible();
  await page.evaluate(() => window.pick(22));
  await expect(page.getByText("Total power 3 of 3")).toBeVisible();
  expect(await confirm(page)).toEqual({ selectTargets: { targets: [legal] } });
});

test("REQ-CAST-001 narrows choices to a shared subtype", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const legal = [{ object: 21 }, { object: 22 }, { object: 23 }];
  await ask(page, { selectTargets: { targets: [legal.slice(0, 2)] } }, {
    min: 2, max: 2, legal, current: [], group: "SHARED_CREATURE_TYPE",
    groups: [legal.slice(0, 2), legal.slice(1)],
  });
  await expect(page.getByText("Choose targets that share a creature type.")).toBeVisible();
  expect(await page.evaluate(() => [window.pick(21), window.pick(23), window.pick(22)])).toEqual([true, false, true]);
  expect(await confirm(page)).toEqual({ selectTargets: { targets: [legal.slice(0, 2)] } });
});

test("REQ-CAST-001: a part of a spell without a target this time is not shown", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const slot = (count, ...ids) => ({ min: count, max: count, legal: ids.map((object) => ({ object })), current: [] });
  const payload = { slots: [slot(0), slot(1, 21, 22)], mayKeepIllegal: false };
  await ask(page, null, undefined, { q: { choiceType: "CHOOSE_TARGETS", payload } });
  await expect(page.getByRole("heading", { name: "Choose a target", exact: true })).toBeVisible();
  await expect(page.getByText("Nothing can be targeted here.")).toHaveCount(0);
  await page.evaluate(() => window.pick(22));
  expect(await confirm(page)).toEqual({ selectTargets: { targets: [[], [{ object: 22 }]] } });
});

test("REQ-API-002: triggers stand in resolving order and the answer is in stack order", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const order = { q: { choiceType: "ORDER_SIMULTANEOUS_TRIGGERS", payload: { triggers: ["a", "b", "c"] } } };
  await ask(page, "passPriority", null, order);
  const rows = page.locator(".lx-trigger");
  // The last ability put on the stack resolves first.
  await expect(rows.first()).toContainText("Synthetic c");
  await expect(rows.first()).toContainText("Resolves first");
  await expect(rows.nth(1)).toContainText("for Second player");
  await expect(rows.getByText("Resolves first").filter({ visible: true })).toHaveCount(1);
  expect(await confirm(page)).toEqual({ orderTriggers: { order: [0, 1, 2] } });

  await ask(page, "passPriority", null, order);
  await page.getByRole("button", { name: /^Move up: Synthetic a/ }).click();
  expect(await confirm(page)).toEqual({ orderTriggers: { order: [1, 0, 2] } });
});

test("REQ-CAST-001: a payment preview is the main button and never sent by itself", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const answer = { payCosts: { auto_pay: true, methods: [], mana_abilities: [[5, "a0"], [9, "a1"]] } };
  await ask(page, "passPriority", null, {
    q: { choiceType: "PAY_MANA_AND_COSTS", payload: { lockedTotal: "{1}{G}", methods: [], manaAbilities: [[5, "a0"], [9, "a1"]], autoPay: true, optional: false, cancellable: true } },
    preview: { answer, sources: ["OBJ_5", "OBJ_9"] },
  });
  await expect(page.getByText("Taps OBJ_5, OBJ_9.")).toBeVisible();
  expect(await page.evaluate(() => window.answer ?? null)).toBeNull();
  expect(await confirm(page)).toEqual(answer);
  // Mana that floats already can pay without the shown taps.
  await ask(page, "passPriority", null, {
    q: { choiceType: "PAY_MANA_AND_COSTS", payload: { lockedTotal: "{1}{G}", methods: [], manaAbilities: [[5, "a0"], [9, "a1"]], autoPay: true, optional: false, cancellable: true } },
    preview: { answer, sources: ["OBJ_5", "OBJ_9"] },
  });
  await page.getByRole("button", { name: "Use mana pool only" }).click();
  expect(await page.evaluate(() => window.answer.payCosts.mana_abilities)).toEqual([]);
});

test("REQ-API-002: a card name can be picked from the loaded cards or typed freely", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const name = { q: { choiceType: "CHOOSE_CARD_NAME", payload: {} } };
  await ask(page, "passPriority", null, name);
  await page.getByRole("textbox", { name: "Card name" }).fill("bet");
  await expect(page.getByRole("button", { name: "Test Alpha" })).toHaveCount(0);
  await page.getByRole("button", { name: "Test Beta" }).click();
  expect(await confirm(page)).toEqual({ submitCardName: { name: "Test Beta" } });
  await ask(page, "passPriority", null, name);
  await page.getByRole("textbox", { name: "Card name" }).fill("Test Gamma");
  expect(await confirm(page)).toEqual({ submitCardName: { name: "Test Gamma" } });
});

/** The heading and the text above a choice. */
const heads = async (page) => ({ title: await page.locator("h2").textContent(), says: await page.locator(".head .says").count() ? await page.locator(".head .says").textContent() : "" });
const about = { name: "Test Alpha", text: "Look at two cards, then keep one." };

test("REQ-API-002: every question names the asking card and what it says", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  await ask(page, "passPriority", { min: 1, max: 1, legal: [{ object: 21 }], current: [] }, { ctx: { about } });
  await expect(page.locator(".head .from")).toHaveText("Test Alpha");
  expect(await heads(page)).toEqual({ title: "Choose a target", says: about.text });

  // A deed that costs something stands on its own button.
  const may = (description, cr = "") => ({ q: { choiceType: "CHOOSE_OPTIONAL_TRIGGER", payload: { description }, reason: { cr, source: null } }, ctx: { about }, plain: true });
  await ask(page, "no", null, may("Pay 2 life", "CR 616.1"));
  expect(await heads(page)).toEqual({ title: "Pay 2 life?", says: about.text });
  await page.getByRole("button", { name: "Pay 2 life" }).click();
  expect(await page.evaluate(() => window.answer)).toBe("yes");
  await ask(page, "no", null, may(""));
  expect(await heads(page)).toEqual({ title: "Use this ability?", says: about.text });
  await ask(page, "no", null, may("", "CR 701.44a"));
  expect((await heads(page)).title).toBe("Put the revealed card into the graveyard?");

  // A price without mana.
  await ask(page, "passPriority", null, { ctx: { about }, q: { choiceType: "PAY_MANA_AND_COSTS", payload: { lockedTotal: "{0}, DISCARD", methods: [], manaAbilities: [[5, "a0"]], autoPay: true, optional: true, cancellable: false } } });
  expect(await heads(page)).toEqual({ title: "Discard?", says: about.text });
  await expect(page.getByText("Mana sources")).toHaveCount(0);
  await expect(page.locator(".lx-primary")).toHaveText("Discard");
});

test("REQ-CAST-001: extra costs, modes and sides are told in the words of the card", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const cost = (additionalCosts, alternativeCosts = []) => ({
    q: { payload: { additionalCosts, alternativeCosts, xRange: null, symbolSlots: [], harmonizeCandidates: [] } },
    costs: { BOOST: ["Boost {4}"], "Give 1 (otherwise Take 1)": ["Give a card", "Take a card"] },
  });
  const plain = { configureCosts: { alternative: null, additional: [], x: null, symbol_options: [], harmonize: null } };
  await ask(page, plain, null, cost(["BOOST"]));
  await expect(page.locator(".lx-primary")).toHaveText("Cast without it");
  await page.getByRole("button", { name: /^Boost/ }).click();
  await expect(page.locator(".lx-primary")).toHaveText("Cast with it");
  expect((await confirm(page)).configureCosts.additional).toEqual([0]);

  // One cost or the other: exactly one of two rows.
  await ask(page, plain, null, cost(["Give 1 (otherwise Take 1)"]));
  const pressed = (name) => page.getByRole("button", { name }).getAttribute("aria-pressed");
  expect([await pressed("Give a card"), await pressed("Take a card")]).toEqual(["false", "true"]);
  await page.getByRole("button", { name: "Give a card" }).click();
  expect((await confirm(page)).configureCosts.additional).toEqual([0]);

  const modes = { q: { choiceType: "CHOOSE_MODES", payload: { labels: ["a.m0", "a.m2"], repeatsAllowed: false, modeCosts: [] } }, ctx: { modes: ["Draw a card.", "Gain 2 life."] } };
  await ask(page, "passPriority", null, modes);
  await page.getByRole("button", { name: "Gain 2 life." }).click();
  expect(await confirm(page)).toEqual({ selectModes: { modes: [1] } });

  const actions = [{ initiateCast: { object: 5, face_index: 1, cast_mode: "NORMAL" } }, { playLand: { object: 5, face_index: 0 } }];
  await ask(page, "passPriority", null, { sides: ["Test Front", "Test Back"], q: { choiceType: "PRIORITY_ACTION", payload: { canPass: false, actions } } });
  await expect(page.locator(".lx-option b")).toHaveText(["Cast Test Back", "Play Test Front"]);
});

test("REQ-CORE-004: a choice of cards says what it is for and shows what else is seen", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const select = (cr, candidates, ctx = {}, change = {}) => ({ q: { choiceType: "SELECT_OBJECTS_FROM_ZONE", payload: { candidates }, min: 0, max: 1, reason: { cr, source: null }, ...change }, ctx });
  await ask(page, "no", null, select("CR 401.4", [5]));
  expect((await heads(page)).title).toBe("Put on the bottom?");
  await ask(page, "no", null, select("CR 704.5j", [5, 6]));
  expect((await heads(page)).title).toBe("Choose which one to keep");
  await ask(page, "no", null, select("CR 608.2d", [5], { about: { name: "Test Alpha", text: "Surveil 1." } }));
  expect((await heads(page)).title).toBe("Put into the graveyard?");
  await ask(page, "no", null, select("CR 701.9b", [5, 6], { beside: ["OBJ_7", "HAND_2_1"] }));
  await expect(page.getByRole("list", { name: "You also see" }).getByRole("listitem")).toHaveCount(2);
  expect(await page.evaluate(() => window.pick(7))).toBe(false);
});

test("REQ-API-002: a list of creature types uses the words of the cards", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const q = { choiceType: "CHOOSE_OPTION_OR_VALUE", payload: { optionType: "creature type", allowed: ["Angel", "Kin001", "Kin002", "Scout"] } };
  await ask(page, null, undefined, { q, ctx: { kinds: { Kin002: "Bramblekin" } } });
  expect(await page.locator(".lx-decision .list button").allInnerTexts()).toEqual(["Angel", "Bramblekin", "Scout"]);
  await page.getByText("Bramblekin").click();
  expect(await page.evaluate(() => window.answer)).toEqual({ submitChoiceValue: { value: { text: "Kin002" } } });
});
