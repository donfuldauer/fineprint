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
    trigger: (label) => ({ name: "Synthetic " + label, text: "Do it.", face: null, about: label === "b" ? ["Second player"] : [] }),
    effect: (name) => ({ name, text: "" }), cardNames: () => ["Test Alpha", "Test Beta"], casting: null, preview: other?.preview, send: (a) => { window.answer = a; },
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
  expect([await pressed("Regular cost"), await pressed("First"), await pressed("Second")]).toEqual(["false", "false", "true"]);
  expect([await pressed("None"), await pressed("OBJ_7"), await pressed("OBJ_8")]).toEqual(["false", "false", "true"]);
  await expect(page.getByRole("spinbutton")).toHaveValue("3");
  await expect(page.getByRole("slider")).toHaveValue("3");
  await expect(page.getByRole("radio", { name: "Blue" })).toHaveAttribute("aria-checked", "true");
  expect(await confirm(page)).toEqual({ configureCosts: start });

  // Every part can still be changed, back to the regular cost too.
  await ask(page, { configureCosts: start });
  await page.getByRole("button", { name: "Regular cost", exact: true }).click();
  await page.getByRole("button", { name: "Extra", exact: true }).click();
  await page.getByRole("button", { name: "None", exact: true }).click();
  expect(await confirm(page)).toEqual({ configureCosts: { ...start, alternative: null, additional: [], harmonize: null } });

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

test("REQ-CAST-001: a payment preview is offered and only sent on its own button", async ({ page }) => {
  await page.goto("about:blank");
  await page.addScriptTag({ content: script });
  const answer = { payCosts: { auto_pay: true, methods: [], mana_abilities: [[5, "a0"], [9, "a1"]] } };
  await ask(page, "passPriority", null, {
    q: { choiceType: "PAY_MANA_AND_COSTS", payload: { lockedTotal: "{1}{G}", methods: [], manaAbilities: [[5, "a0"], [9, "a1"]], autoPay: true, optional: false, cancellable: true } },
    preview: { answer, sources: ["OBJ_5", "OBJ_9"] },
  });
  await expect(page.getByText("Taps OBJ_5, OBJ_9.")).toBeVisible();
  expect(await page.evaluate(() => window.answer ?? null)).toBeNull();
  await page.getByRole("button", { name: "Tap these lands and pay" }).click();
  expect(await page.evaluate(() => window.answer)).toEqual(answer);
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
