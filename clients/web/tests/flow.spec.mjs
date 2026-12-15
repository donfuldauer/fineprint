// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { test, expect } from "@playwright/test";
import { build } from "vite";

async function setup(page) {
  await page.goto("/");
  const option = (name) => page.getByRole("checkbox", { name, exact: true });
  const preset = option("Streamlined play");
  await expect(preset).toBeChecked();
  return {
    preset,
    pass: option("Auto-pass when I have no actions"),
    abilities: option("Auto-pass when only abilities are available"),
    tap: option("Auto-tap on click"),
    button: (name) => page.getByRole("button", { name, exact: true }),
  };
}

async function playLand(page) {
  const controls = await setup(page);
  const { button, pass, abilities, tap } = controls;
  await button(/^Start game\b/).click();
  await expect(pass).toBeChecked();
  await expect(tap).toBeChecked();
  await expect(abilities).not.toBeChecked();
  await button("Keep hand").click();
  const hand = page.locator(".hand .card");
  const phase = page.locator(".phase");
  await page.locator(".hand .card.playable").filter({ hasText: "Red Source" }).first().click();
  await expect(phase).toContainText("Turn 1");
  await expect(phase).toContainText("Precombat Main");
  const spell = hand.filter({ hasText: "Heat Arc" });
  await expect(spell).toHaveClass(/\bplayable\b/);
  await expect(page.locator(".flow-status")).toHaveCount(0);
  const land = page.locator(".side.mine .battlefield .card").filter({ hasText: "Red Source" });
  return { ...controls, spell, phase, land };
}

test("REQ-API-005 REQ-CAST-001 · streamlined clicks wait for targets and pay after confirmation", async ({ page }) => {
  const { button, spell, pass, phase, land } = await playLand(page);
  await spell.click();
  const target = page.locator(".decision").getByRole("button", { name: "Player 2" });
  await target.click();
  await button("Cancel cast").click();
  await expect(land).not.toContainText("Tapped");
  await expect(phase).toContainText("Stack · 0");

  await spell.click();
  await expect(target).toHaveAttribute("aria-pressed", "false");
  await target.click();
  await expect(land).not.toContainText("Tapped");
  // Stop on the pending spell so we can observe payment and the stack.
  await pass.uncheck();
  await expect(target).toHaveAttribute("aria-pressed", "true");
  await button("Confirm targets").click();
  await expect(button("Pass priority")).toBeVisible();
  await expect(phase).toContainText("Stack · 1");
  await expect(land).toContainText("Tapped");
  await expect(spell).toHaveCount(0);
});

test("REQ-CAST-001 REQ-API-002 · manual override preserves pending targets and offers sources", async ({ page }) => {
  const { button, spell, tap, land, pass } = await playLand(page);
  await spell.press("Enter");
  const target = page.locator(".decision").getByRole("button", { name: "Player 2" });
  await target.click();
  await tap.uncheck();
  await expect(pass).toBeChecked();
  await expect(target).toHaveAttribute("aria-pressed", "true");
  await button("Confirm targets").click();
  await expect(page.locator(".decision [data-direct=mana]")).toHaveAttribute("aria-pressed", "false");
  await expect(land).not.toContainText("Tapped");
});

test("REQ-API-005 REQ-NFR-003 · hold interrupts streamlined play before the queued pass", async ({ page }) => {
  const { button, pass, abilities, tap } = await setup(page);
  await button(/^Start game\b/).click();
  await abilities.check();
  await page.clock.install({ time: new Date("2025-01-01T00:00:00Z") });
  await page.clock.pauseAt(new Date("2025-01-01T01:00:00Z"));
  await button("Keep hand").evaluate((node) => node.click());
  const progress = page.locator(".flow-status");
  await expect(progress).toBeVisible();
  await expect(page.locator(".decision")).toHaveCount(0);
  await button("Hold priority").evaluate((node) => node.click());
  await page.clock.fastForward(60_000);
  await expect(progress).toHaveCount(0);
  await expect(pass).not.toBeChecked();
  await expect(abilities).not.toBeChecked();
  await expect(tap).toBeChecked();
  await expect(page.locator(".phase")).toContainText("Upkeep");
  await expect(button("Pass priority")).toBeVisible();
});

test("REQ-NET-003 · hotseat keeps setup manual and click payment private", async ({ page }) => {
  const { preset, button, tap, pass } = await setup(page);
  await page.getByRole("group", { name: "Player 2 control" })
    .getByRole("button", { name: "Human" }).click();
  await expect(preset).toBeDisabled();
  await expect(preset).not.toBeChecked();
  await button(/^Start game\b/).click();
  await button("Show my hand").click();
  await expect(tap).not.toBeChecked();
  await expect(pass).not.toBeChecked();
  await tap.check();
  await button("Keep hand").click();
  await expect(page.locator(".hand,.decision,.card,.flow-status")).toHaveCount(0);
  await expect(tap).toHaveCount(0);
  await button("Show my hand").click();
  await expect(page.locator("main")).toHaveAttribute("data-viewer", "PLAYER_2");
  await expect(tap).not.toBeChecked();
  await expect(pass).not.toBeChecked();
});

// Render the production decision controls and interaction handlers together.
// The fixture supplies legal candidates and intentionally omits the engine.
test.describe("Battlefield combat controls", () => {
  let scripts;
  test.beforeAll(async () => {
    scripts = [];
    for (const [entry, name] of [["choices", "Controls"], ["interactions", "Board"]]) {
      const bundle = await build({
        configFile: false, publicDir: false, logLevel: "error",
        build: {
          write: false,
          lib: { entry: "src/" + entry + ".ts", formats: ["iife"], name },
        },
      });
      const { output } = Array.isArray(bundle) ? bundle[0] : bundle;
      scripts.push(output.find((item) => item.type === "chunk").code);
    }
  });

  async function combat(page, choiceType, payload) {
    await page.setContent(`
      <main>
      <div class="side"><div class="battlefield cards">
        <button class="card" data-object="OBJ_2"><b>Opponent A</b></button>
        <button class="card" data-object="OBJ_4"><b>Opponent B</b></button>
        <button class="card" data-object="OBJ_6"><b>Opponent C</b></button>
      </div></div>
      <div class="mine side"><div class="battlefield cards">
        <button class="card" data-object="OBJ_1"><b>First</b></button>
        <button class="card" data-object="OBJ_3"><b>Second</b></button>
      </div></div></main>`);
    for (const content of scripts) await page.addScriptTag({ content });
    await page.evaluate(({ choiceType, payload }) => {
      const view = {
        zones: { battlefield: [], stack: [], command: [], exile: [], hands: {}, graveyards: {} },
      };
      const request = {
        choiceType, payload, chooser: 1, min: 0, max: 2, reason: { source: null },
      };
      window.answers = [];
      const form = Controls.decision(request, view, (answer) => window.answers.push(answer));
      document.body.append(form);
      window.disconnect = Board.connectBoard(document.querySelector("main"), form);
    }, { choiceType, payload });
    return {
      attacker: (id) => page.locator('.card[data-object="OBJ_' + id + '"]'),
      first: page.locator(".card[data-object=OBJ_1]"),
      second: page.locator(".card[data-object=OBJ_3]"),
      button: (name) => page.getByRole("button", { name, exact: true }),
      answers: () => page.evaluate(() =>
        JSON.parse(JSON.stringify(window.answers, (_, v) => typeof v === "bigint" ? Number(v) : v))),
    };
  }

  test("REQ-API-002 · attacker cards and defender controls synchronize before confirmation", async ({ page }) => {
    const target = { player: 2 };
    const { first, second, button, answers } = await combat(page, "DECLARE_ATTACKERS", {
      attackers: [[1, [target]], [3, [target]]],
    });
    const select = page.locator("select[data-attacker=OBJ_1]");
    await first.click();
    await expect(first).toHaveAttribute("aria-pressed", "true");
    expect(await select.evaluate((node) => node.selectedIndex)).toBe(1);
    await select.selectOption({ index: 0 });
    await expect(first).toHaveAttribute("aria-pressed", "false");
    await button("Attack all").click();
    await expect(page.locator(".card.selected")).toHaveCount(2);
    await button("Hold back all").click();
    await expect(page.locator(".card.selected")).toHaveCount(0);
    await second.press("Enter");
    await expect(second).toHaveClass(/\bselected\b/);
    expect(await answers()).toEqual([]);
    await button("Declare attackers").click();
    expect(await answers()).toEqual([{ submitAttackers: { attacks: [[3, target]] } }]);
  });

  test("REQ-API-002 · blocker toggles synchronize and wait for explicit declaration", async ({ page }) => {
    const { second, attacker, button, answers } = await combat(page, "DECLARE_BLOCKERS", {
      blockers: [[3, [2], 1]],
    });
    const control = button("Card #2");
    await second.click();
    await expect(control).toHaveAttribute("aria-pressed", "false");
    await expect(attacker(2)).toHaveClass(/\bblock-compatible\b/);
    await expect(attacker(4)).not.toHaveClass(/\bblock-compatible\b/);
    await attacker(2).click();
    await expect(control).toHaveAttribute("aria-pressed", "true");
    await expect(second).toHaveClass(/\bselected\b/);
    await control.click();
    await expect(second).toHaveAttribute("aria-pressed", "false");
    await expect(second).not.toHaveClass(/\bselected\b/);
    await attacker(2).click();
    await expect(second).toHaveClass(/\bblock-compatible\b/);
    await second.click();
    expect(await answers()).toEqual([]);
    await button("Declare blockers").click();
    expect(await answers()).toEqual([{ submitBlockers: { blocks: [[3, [2]]] } }]);
  });

  test("REQ-API-002 REQ-NFR-003 · keyboard picks, reassignment and multi-block capacities", async ({ page }) => {
    const { first, second, attacker, button, answers } = await combat(page, "DECLARE_BLOCKERS", {
      blockers: [[1, [2, 4], 1], [3, [2, 4, 6], 2]],
    });
    await first.press("Enter");
    await expect(first).toHaveClass(/\bblock-pick\b/);
    await page.keyboard.press("Escape");
    await expect(page.locator(".block-pick,.block-compatible")).toHaveCount(0);
    await expect(first).toHaveAttribute("data-draft-blocking", "");
    await first.press("Enter");
    await attacker(2).press("Space");
    await expect(first).toHaveAttribute("data-draft-blocking", "OBJ_2");
    await first.click();
    await attacker(4).click();
    await expect(first).toHaveAttribute("data-draft-blocking", "OBJ_4");
    await button("Undo block").click();
    await expect(first).toHaveAttribute("data-draft-blocking", "OBJ_2");

    for (const id of [2, 4]) {
      await second.click();
      await attacker(id).click();
    }
    await expect(second).toHaveAttribute("data-draft-blocking", "OBJ_2 OBJ_4");
    await expect(page.locator(".block-capacity").filter({ hasText: /2\s*\/\s*2/ })).toBeVisible();
    const extra = page.locator('[data-direct="block"][data-object="OBJ_3"][data-attacker="OBJ_6"]');
    await expect(extra).toBeDisabled();
    expect(await answers()).toEqual([]);
    await button("Declare blockers").click();
    expect(await answers()).toEqual([{ submitBlockers: { blocks: [[1, [2]], [3, [2, 4]]] } }]);
  });

  test("REQ-API-002 · clearing a draft still requires an explicit empty declaration", async ({ page }) => {
    const { first, second, attacker, button, answers } = await combat(page, "DECLARE_BLOCKERS", {
      blockers: [[1, [2], 1], [3, [2], 1]],
    });
    for (const tile of [first, second]) {
      await attacker(2).click();
      await tile.click();
      await expect(tile).toHaveAttribute("data-draft-blocking", "OBJ_2");
    }
    await button("No blocks").click();
    await expect(page.locator('[data-direct="block"][aria-pressed="true"]')).toHaveCount(0);
    await expect(page.locator('.card[data-draft-blocking=""]')).toHaveCount(2);
    expect(await answers()).toEqual([]);
    await button("Declare blockers").click();
    expect(await answers()).toEqual([{ submitBlockers: { blocks: [] } }]);
  });
});
