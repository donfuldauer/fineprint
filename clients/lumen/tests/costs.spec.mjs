// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The panel for the costs of a spell, without a match.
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
const ask = (page, defaultOnTimeout) => page.evaluate((defaultOnTimeout) => {
  const payload = {
    alternativeCosts: ["First", "Second"], additionalCosts: ["Boost", "Extra"], xRange: [1, 5], symbolSlots: [["Red", "Blue"]], harmonizeCandidates: [7, 8],
  };
  const q = {
    choiceType: "CHOOSE_COSTS_AND_X", payload, requestId: 1, chooser: 1, reason: { cr: "", source: null }, min: 1, max: 1,
    hidden: false, revealTo: [], defaultOnTimeout, options: {},
  };
  const panel = Decisions.createDecision(q, {
    label: (id) => id, face: () => null, portrait: async () => document.createElement("canvas"), manaGlyph: () => document.createElementNS("http://www.w3.org/2000/svg", "svg"),
    sound: { sfx() {} }, ability: () => "", legal: async () => true, casting: null, send: (a) => { window.answer = a; },
  });
  document.body.replaceChildren(panel.element);
}, defaultOnTimeout);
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
