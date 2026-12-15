// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { test, expect } from "@playwright/test";

function controls(page) {
  const option = (name) => page.getByRole("checkbox", { name, exact: true });
  return {
    empty: option("Auto-pass when I have no actions"),
    abilities: option("Auto-pass when only abilities are available"),
    hold: page.getByRole("button", { name: "Hold priority", exact: true }),
    answer: (name) => page.locator(".decision").getByRole("button", { name }).first(),
  };
}

// Interrupt a scheduled pass without racing the browser or relying on wall time.
async function freezeTimers(page) {
  await page.clock.install({ time: new Date("2025-01-01T00:00:00Z") });
  await page.clock.pauseAt(new Date("2025-01-01T01:00:00Z"));
}

test("REQ-API-005 · skip empty and mana-only priority but stop at mixed actions", async ({ page }) => {
  const { empty, abilities, hold, answer } = controls(page);
  await page.goto("/");
  await page.getByRole("checkbox", { name: "Streamlined play", exact: true }).uncheck();
  await page.getByRole("button", { name: "Start game" }).click();
  await expect(empty).not.toBeChecked();
  await expect(abilities).not.toBeChecked();
  await abilities.check();
  await answer("Keep hand").click();
  await expect(answer("Pass priority")).toBeVisible();
  await expect(page.locator(".phase")).toContainText("Upkeep");
  await expect(hold).toHaveCount(0);
  await empty.check();
  await answer(/^Play Red Source/).click();

  // Both options are enabled. A cast alongside the land activation must still stop.
  const activation = page.locator(".decision [data-direct=activate]");
  await expect(activation).toBeVisible();
  await expect(hold).toHaveCount(0);
  await answer(/^Cast Heat Arc/).click();
  await answer("Player 2").click();
  await abilities.uncheck();
  await expect(answer("Player 2")).toHaveAttribute("aria-pressed", "true");
  await answer("Confirm targets").click();
  await answer(/^Red Source/).click();
  await answer("Pay selected").click();
  await answer("Auto-pay").click();

  // The first option alone crosses turn 3's mana-only upkeep but stops
  // at a land play alongside the same untapped source.
  const land = answer(/^Play Red Source/);
  await expect(land).toBeVisible();
  await expect(activation).toBeVisible();
  await expect(page.locator(".phase")).toContainText("Turn 3");
  await expect(page.locator(".phase")).toContainText("Precombat Main");
  await expect(empty).toBeChecked();
  await expect(abilities).not.toBeChecked();
  await expect(hold).toHaveCount(0);

  // The second land leaves two mana activations and no payable spells.
  await freezeTimers(page);
  await land.evaluate((button) => button.click());
  await expect(activation).toHaveCount(2);
  await expect(hold).toBeVisible();
  await hold.evaluate((button) => button.click());
  await page.clock.fastForward(60_000);
  await expect(empty).not.toBeChecked();
  await expect(abilities).not.toBeChecked();
  await expect(page.locator(".phase")).toContainText("Precombat Main");
  await expect(activation).toHaveCount(2);

  // The broader ability preference can still advance independently.
  await abilities.evaluate((box) => box.click());
  await expect(hold).toBeVisible();
  await expect(abilities).toBeChecked();
  await expect(empty).not.toBeChecked();
  await page.clock.resume();
  await expect(page.locator(".phase")).not.toContainText("Precombat Main");
});

test("REQ-NET-003 REQ-API-005 · hold from a private handoff resets only the passing seat", async ({ page }) => {
  const { empty, abilities, hold, answer } = controls(page);
  await page.goto("/");
  await page.getByRole("group", { name: "Player 2 control" })
    .getByRole("button", { name: "Human" }).click();
  await page.getByRole("button", { name: "Start game" }).click();
  const open = page.getByRole("button", { name: "Show my hand" });
  await open.click();
  await empty.check();
  await abilities.check();
  await answer("Keep hand").click();
  await open.click();
  await expect(page.locator("main")).toHaveAttribute("data-viewer", "PLAYER_2");
  await expect(empty).not.toBeChecked();
  await expect(abilities).not.toBeChecked();
  await abilities.check();

  await freezeTimers(page);
  await answer("Keep hand").evaluate((button) => button.click());
  await expect(hold).toBeVisible();
  await expect(page.locator(".hand, .card, .decision, [data-viewer]")).toHaveCount(0);
  await hold.evaluate((button) => button.click());
  await page.clock.fastForward(60_000);
  await expect(page.locator(".handoff h2")).toHaveText("Pass to Player 1");
  await expect(page.locator(".hand, .card, .decision, [data-viewer]")).toHaveCount(0);
  await page.clock.resume();
  await open.click();
  await expect(empty).not.toBeChecked();
  await expect(abilities).not.toBeChecked();
  await answer("Pass priority").click();
  await open.click();
  await expect(page.locator("main")).toHaveAttribute("data-viewer", "PLAYER_2");
  await expect(abilities).toBeChecked();
  await expect(empty).not.toBeChecked();
  await expect(answer("Pass priority")).toBeVisible();
});
