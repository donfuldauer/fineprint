// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { test, expect } from "@playwright/test";
import { build } from "vite";

test.beforeAll(async () => {
  await build({
    configFile: false,
    publicDir: false,
    build: {
      outDir: "target/control",
      lib: {
        entry: "src/choices.ts",
        formats: ["iife"],
        name: "Controls",
        fileName: () => "choices.js",
      },
    },
  });
});

// Exercise the production renderer with one payload for every wire choice, including
// choices absent from the starter decks. The playable game tests use real engine requests.
test("REQ-NFR-002 · each choice produces its typed response", async ({
  page,
}) => {
  await page.addScriptTag({ path: "target/control/choices.js" });
  const target = { player: 2 };
  const cases = [
    [
      "PRIORITY_ACTION",
      { canPass: true, actions: [{ playLand: { object: 5, face_index: 0 } }] },
      ["Play Card #5"],
      { playLand: { object: 5, face_index: 0 } },
    ],
    [
      "CHOOSE_MODES",
      { labels: ["A", "B"], modeCosts: [], repeatsAllowed: true },
      ["A", "A", "Choose modes"],
      { selectModes: { modes: [0, 0] } },
    ],
    [
      "CHOOSE_COSTS_AND_X",
      {
        alternativeCosts: [],
        additionalCosts: ["Boost"],
        xRange: [1, 5],
        symbolSlots: [["R", "U"]],
        harmonizeCandidates: [],
      },
      ["Boost", "Confirm cost"],
      {
        configureCosts: {
          alternative: null,
          additional: [0],
          x: 1,
          symbol_options: [0],
          harmonize: null,
        },
      },
    ],
    [
      "CHOOSE_TARGETS",
      {
        slots: [{ min: 1, max: 1, legal: [target], current: [] }],
        mayKeepIllegal: false,
      },
      ["Player 2", "Confirm targets"],
      { selectTargets: { targets: [[target]] } },
    ],
    [
      "DIVIDE_VALUE",
      { total: 3, recipients: [[target, 3]] },
      ["Assign"],
      { submitDivision: { assignments: [[target, 3]] } },
    ],
    [
      "PAY_MANA_AND_COSTS",
      {
        lockedTotal: "2",
        methods: [["Tap", [1]]],
        manaAbilities: [[2, "a1"]],
        autoPay: true,
        optional: true,
        cancellable: true,
      },
      ["Card #1", "Card #2 · a1", "Pay selected"],
      {
        payCosts: {
          auto_pay: false,
          methods: [[0, [1]]],
          mana_abilities: [[2, "a1"]],
        },
      },
    ],
    [
      "DECLARE_ATTACKERS",
      { attackers: [[1, [target]]] },
      ["Declare attackers"],
      { submitAttackers: { attacks: [[1, target]] } },
    ],
    [
      "DECLARE_BLOCKERS",
      { blockers: [[3, [2], 1]] },
      ["Card #2", "Declare blockers"],
      { submitBlockers: { blocks: [[3, [2]]] } },
    ],
    [
      "ORDER_SIMULTANEOUS_TRIGGERS",
      { triggers: ["First", "Second"] },
      ["Move down", "Confirm order"],
      { orderTriggers: { order: [1, 0] } },
    ],
    ["CHOOSE_OPTIONAL_TRIGGER", { description: "Use?" }, ["Yes"], "yes"],
    [
      "CHOOSE_REPLACEMENT_EFFECT",
      { event: "Move", effects: ["Return", "Discard"] },
      ["Return"],
      { selectReplacement: { index: 0 } },
    ],
    [
      "SELECT_OBJECTS_FROM_ZONE",
      { candidates: [6, 7] },
      ["Card #7", "Select"],
      { submitObjectSelection: { objects: [7] } },
    ],
    [
      "ORDER_CARDS",
      { cards: [3, 5], destinations: ["Top", "Bottom"] },
      ["Move down", "Place cards"],
      { submitOrdering: { top: [5], bottom: [3], graveyard: [] } },
    ],
    [
      "CHOOSE_PLAYER",
      { players: [1, 2] },
      ["Player 2"],
      { submitPlayer: { player: 2 } },
    ],
    [
      "CHOOSE_OPTION_OR_VALUE",
      { optionType: "Number", allowed: null },
      ["Confirm value"],
      { submitChoiceValue: { value: { number: 0 } } },
    ],
    [
      "CHOOSE_CARD_NAME",
      {},
      ["Name card"],
      { submitCardName: { name: "Demo" } },
    ],
    [
      "CHOOSE_UNTAP_SET",
      { permanents: [9] },
      ["Card #9", "Untap"],
      { submitSet: { objects: [9] } },
    ],
    ["SHORTCUT_RESPONSE", { sequence: ["Pass"] }, ["Accept"], "accept"],
    [
      "MULLIGAN_DECISION",
      { hand: [4, 5], mulligansTaken: 1, toBottom: 1 },
      ["Card #4", "Keep hand"],
      { keepHand: { bottom: [4] } },
    ],
    [
      "PREGAME_ACTION",
      { eligible: [3] },
      ["Card #3", "Confirm selection"],
      { submitPregame: { objects: [3] } },
    ],
  ];
  expect(cases.length).toBe(20);
  for (const [choiceType, payload, clicks, expected] of cases) {
    await page.evaluate(
      ({ choiceType, payload }) => {
        const view = {
          zones: {
            battlefield: [],
            stack: [],
            command: [],
            exile: [],
            hands: {},
            graveyards: {},
          },
        };
        const q = {
          choiceType,
          payload,
          chooser: 1,
          min: 0,
          max: 4,
          reason: { source: null },
        };
        window.answer = null;
        document.body.replaceChildren(
          Controls.decision(q, view, (a) => {
            window.answer = a;
          }),
        );
      },
      { choiceType, payload },
    );
    if (choiceType === "DECLARE_ATTACKERS" || choiceType === "ORDER_CARDS")
      await page.locator("select").first().selectOption({ index: 1 });
    if (choiceType === "CHOOSE_CARD_NAME")
      await page.getByLabel("Card name").fill("Demo");
    for (const text of clicks)
      await page
        .getByRole("button", { name: text, exact: true })
        .first()
        .click();
    const answer = await page.evaluate(() =>
      JSON.stringify(window.answer, (_, v) =>
        typeof v === "bigint" ? Number(v) : v,
      ),
    );
    expect(JSON.parse(answer), choiceType).toEqual(expected);
  }
});

// CR 601.2b: a cast for an alternative cost names it, so the form starts from the default answer.
test("REQ-CAST-001 · the cost form starts from the default answer", async ({ page }) => {
  await page.addScriptTag({ path: "target/control/choices.js" });
  const start = { alternative: 1, additional: [1], x: 3, symbol_options: [1], harmonize: 8 };
  const ask = (defaultOnTimeout) => page.evaluate((defaultOnTimeout) => {
    const zones = { battlefield: [], stack: [], command: [], exile: [], hands: {}, graveyards: {} };
    const payload = {
      alternativeCosts: ["First", "Second"],
      additionalCosts: ["Boost", "Extra"],
      xRange: [1, 5],
      symbolSlots: [["R", "U"]],
      harmonizeCandidates: [7, 8],
    };
    const q = { choiceType: "CHOOSE_COSTS_AND_X", payload, chooser: 1, min: 1, max: 1, reason: { source: null }, defaultOnTimeout };
    document.body.replaceChildren(Controls.decision(q, { zones }, (a) => { window.answer = a; }));
  }, defaultOnTimeout);
  const confirm = async () => {
    await page.getByRole("button", { name: "Confirm cost" }).click();
    return JSON.parse(await page.evaluate(() =>
      JSON.stringify(window.answer, (_, v) => (typeof v === "bigint" ? Number(v) : v))));
  };
  await ask({ configureCosts: start });
  expect(await confirm()).toEqual({ configureCosts: start });
  // Every part can still be changed, back to the regular cost too.
  await page.locator("select").first().selectOption("Regular cost");
  await page.getByRole("button", { name: "Extra", exact: true }).click();
  await page.locator("select").last().selectOption("None");
  expect(await confirm()).toEqual({ configureCosts: { ...start, alternative: null, additional: [], harmonize: null } });
  const regular = { alternative: null, additional: [], x: 1, symbol_options: [0], harmonize: null };
  await ask({ configureCosts: regular });
  expect(await confirm()).toEqual({ configureCosts: regular });
  // A default answer of another form.
  await ask("passPriority");
  expect(await confirm()).toEqual({ configureCosts: regular });
});

// REQ-NET-002, REQ-NET-003. Card identities come only from the current viewer.
test("REQ-NFR-003 · companion selection uses private labels only for its seat", async ({page}) => {
  await page.addScriptTag({ path: "target/control/choices.js" });
  for (const viewerId of ["PLAYER_1", "PLAYER_2"]) {
    await page.evaluate((viewerId) => {
      const view = {
        viewerId,
        players: [
          { playerId: "PLAYER_1", designations: { companionOptions: { OBJ_8: "test.guide" } } },
          { playerId: "PLAYER_2", designations: {} },
        ],
        zones: { battlefield: [], stack: [], command: [], exile: [], hands: {}, graveyards: {} },
      };
      const request = {
        choiceType: "PREGAME_ACTION", chooser: 1, min: 0, max: 1,
        payload: { eligible: [8] }, reason: { cr: "103.2b", source: null },
      };
      document.body.replaceChildren(Controls.decision(
        request, view, (a) => { window.answer = a; }, { "test.guide": { name: "Trail guide" } },
      ));
    }, viewerId);
    if (viewerId === "PLAYER_1") {
      await page.getByRole("button", { name: "Trail guide #8" }).click();
      await page.getByRole("button", { name: "Confirm selection" }).click();
      expect(await page.evaluate(() => window.answer)).toEqual({submitPregame: {objects: [8]}});
    } else {
      await expect(page.locator("body")).not.toContainText("Trail guide");
    }
  }
});

async function showChoice(page, request, { authorized, canMulligan = false } = {}) {
  await page.evaluate(({ request, authorized, canMulligan }) => {
    window.answer = null;
    window.authorized = authorized;
    window.checkedAnswer = null;
    const legal = authorized === undefined ? undefined : (answer) => {
      window.checkedAnswer = answer;
      return window.authorized;
    };
    const view = {
      zones: { battlefield: [], stack: [], command: [], exile: [], hands: {}, graveyards: {} },
    };
    document.body.replaceChildren(Controls.decision(
      { chooser: 2, min: 1, max: 1, reason: { source: null }, ...request },
      view, (value) => { window.answer = value; }, undefined, undefined, legal, canMulligan,
    ));
  }, { request, authorized, canMulligan });
}

// REQ-LOOP-001, REQ-NET-003, CR 733.2b.
test("shortcut endpoints keep their absolute indices", async ({ page }) => {
  await page.addScriptTag({ path: "target/control/choices.js" });
  const show = (options) => showChoice(page, {
    choiceType: "SHORTCUT_RESPONSE",
    payload: { sequence: ["Other", "Pass", "Other", "Pass"] },
    options,
  });
  const buttons = page.getByRole("button");
  await show({ enumerated: ["yes", { number: 3 }, { number: 1 }, { number: 3 },
    null, { number: "0" }, { number: 2.5 }, { number: 4 }] });
  await expect(buttons).toHaveText(["Accept", "Stop at Pass (step 2)", "Stop at Pass (step 4)"]);
  for (const [position, at_index] of [[1, 1], [2, 3]]) {
    await buttons.nth(position).click();
    expect(await page.evaluate(() => window.answer)).toEqual({ shorten: { at_index } });
  }
  await show({ enumerated: ["yes"] });
  await expect(buttons).toHaveText(["Accept"]);
  await buttons.first().click();
  expect(await page.evaluate(() => window.answer)).toBe("accept");
  await show({ enumerated: ["yes", { number: 0 }] });
  await buttons.last().click();
  expect(await page.evaluate(() => window.answer)).toEqual({ shorten: { at_index: 0 } });
  await show({ validator: { rule: "payload" } });
  await expect(buttons).toHaveCount(5);
});

// REQ-NET-003, REQ-TEST-001, CR 702.194a.
test("Teamwork checks signed combined power before sending", async ({ page }) => {
  await page.addScriptTag({ path: "target/control/choices.js" });
  const show = (minimum, powers, authorized) => showChoice(page, {
    choiceType: "SELECT_OBJECTS_FROM_ZONE",
    min: 1, max: 3, payload: { candidates: [21, 22, 23] },
    options: { validator: { rule: { totalPower: { minimum, powers } } } },
  }, { authorized });
  await show(3, [[21, 3], [22, -1], [23, 1]], false);
  await expect(page.locator(".hint")).toContainText("total power at least 3");
  const select = page.getByRole("button", { name: "Select", exact: true });
  await page.getByText("Card #21 · Power 3").click();
  await page.getByText("Card #22 · Power -1").click();
  await expect(page.locator("small")).toContainText("Total power 2");
  await select.click();
  await expect(page.getByRole("alert")).toContainText("at least 3");
  expect(await page.evaluate(() => window.answer)).toBeNull();
  expect(await page.evaluate(() => window.checkedAnswer)).toEqual({
    submitObjectSelection: { objects: [21, 22] },
  });
  await page.getByText("Card #23 · Power 1").click();
  await expect(page.locator("small")).toContainText("Total power 3");
  // The displayed total alone cannot authorize this selection.
  await select.click();
  expect(await page.evaluate(() => window.answer)).toBeNull();
  expect(await page.evaluate(() => window.checkedAnswer)).toEqual({
    submitObjectSelection: { objects: [21, 22, 23] },
  });
  await page.evaluate(() => { window.authorized = true; });
  await select.click();
  expect(await page.evaluate(() => window.answer)).toEqual({
    submitObjectSelection: { objects: [21, 22, 23] },
  });
  await show(1, [[21, 9007199254740992n], [22, 1], [23, -9007199254740992n]], true);
  for (const button of await page.locator(".option").all()) await button.click();
  await expect(page.locator("small")).toContainText("Total power 1");
  await select.click();
  expect(await page.evaluate(() => window.answer)).toEqual({
    submitObjectSelection: { objects: [21, 22, 23] },
  });
  await show(1, [[21, 3], [21, 1], [23, 1]]);
  await expect(page.getByRole("alert")).toContainText("Invalid power");
  await expect(select).toHaveCount(0);
});

test("REQ-API-002 REQ-NFR-003 · Table controls require confirmation after combat shortcuts", async ({ page }) => {
  await page.addScriptTag({ path: "target/control/choices.js" });
  for (const holdBack of [true, false]) {
    await page.evaluate(() => {
      const target = { player: 2 };
      const request = {
        choiceType: "DECLARE_ATTACKERS",
        payload: { attackers: [[1, [target]], [3, [target]]] },
        chooser: 1, min: 0, max: 2, reason: { source: null },
      };
      const view = {
        zones: { battlefield: [], stack: [], command: [], exile: [], hands: {}, graveyards: {} },
      };
      window.answer = null;
      document.body.replaceChildren(Controls.decision(request, view, (a) => {
        window.answer = a;
      }));
    });
    await page.getByRole("button", { name: "Attack all" }).click();
    expect(await page.evaluate(() => window.answer)).toBeNull();
    if (holdBack) {
      await page.getByRole("button", { name: "Hold back all" }).click();
      expect(await page.evaluate(() => window.answer)).toBeNull();
    }
    await page.getByRole("button", { name: "Declare attackers" }).click();
    const answer = await page.evaluate(() =>
      JSON.stringify(window.answer, (_, v) => typeof v === "bigint" ? Number(v) : v),
    );
    expect(JSON.parse(answer)).toEqual({
      submitAttackers: { attacks: holdBack ? [] : [[1, { player: 2 }], [3, { player: 2 }]] },
    });
  }
});

test("REQ-API-002 REQ-NET-003 · mulligan availability follows advice for the current request", async ({ page }) => {
  await page.addScriptTag({ path: "target/control/choices.js" });
  const request = {
    choiceType: "MULLIGAN_DECISION",
    payload: { hand: [4, 5], mulligansTaken: 2, toBottom: 1 },
  };
  const take = page.getByRole("button", { name: "Take mulligan" });
  await showChoice(page, request, { canMulligan: true });
  await take.click();
  expect(await page.evaluate(() => window.answer)).toBe("takeMulligan");

  await showChoice(page, { ...request, payload: { ...request.payload, mulligansTaken: 0, toBottom: 0 } },
    { canMulligan: false });
  await expect(take).toHaveCount(0);
  await page.getByRole("button", { name: "Keep hand" }).click();
  expect(await page.evaluate(() => window.answer)).toEqual({ keepHand: { bottom: [] } });
});
