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
