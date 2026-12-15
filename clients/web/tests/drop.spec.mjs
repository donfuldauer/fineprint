// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { test, expect } from "@playwright/test";

async function ready(page, seed = 42, source = "Red Source") {
  await page.goto("/");
  await page.getByRole("textbox", { name: "Seed" }).fill(String(seed));
  await page.getByRole("checkbox", { name: "Streamlined play", exact: true }).uncheck();
  await page.getByRole("button", { name: "Start game" }).click();
  const button = (name) => page.locator(".decision").getByRole("button", { name }).first();
  await button("Keep hand").click();
  // The starting player varies by seed. Stop at our first land play.
  const option = page.getByRole("checkbox", { name: "Auto-pass when I have no actions", exact: true });
  const play = button(new RegExp("^Play " + source));
  await option.check();
  await expect(play).toBeVisible();
  await option.uncheck();
  await play.click();
  const field = page.locator(".side.mine > .battlefield");
  const land = field.locator(".card").filter({ hasText: source });
  await expect(land).toBeVisible();
  return {
    field, land, button, option,
    phase: page.locator(".phase"),
    spell: page.locator(".hand .card").filter({ hasText: "Heat Arc" }).first(),
  };
}

test("REQ-CAST-001 REQ-API-002 · drop a spell, confirm a target, then auto-tap", async ({ page }) => {
  const { button, spell, field, land, phase } = await ready(page);
  await spell.dragTo(page.locator('.side[data-seat="PLAYER_2"]'));
  await expect(button(/^Cast Heat Arc/)).toBeVisible();
  await expect(page.locator(".dragging, .drag-over")).toHaveCount(0);
  await expect(land).not.toContainText("Tapped");

  await spell.dragTo(field);
  await button("Confirm targets").click();
  await expect(page.locator(".decision [role=alert]")).toContainText("Choose at least 1");
  await button("Player 2").click();
  await expect(land).not.toContainText("Tapped");
  await expect(phase).toContainText("Stack · 0");
  await button("Confirm targets").click();
  await expect(button("Pass priority")).toBeVisible();
  await expect(phase).toContainText("Stack · 1");
  await expect(land).toContainText("Tapped");
  await expect(spell).toHaveCount(0);
  await expect(page.locator(".decision [data-direct=mana]")).toHaveCount(0);
});

test.describe("Drop cancellation on a touch-capable device", () => {
  test.use({ hasTouch: true });

  test("REQ-CAST-001 · canceling a drop leaves the next tap on manual payment", async ({ page }) => {
    const { button, spell, field, land, phase } = await ready(page);
    await spell.dragTo(field);
    await button("Player 2").tap();
    await button("Cancel cast").tap();
    await expect(spell).toHaveClass(/\bplayable\b/);
    await expect(land).not.toContainText("Tapped");
    await expect(phase).toContainText("Stack · 0");
    await spell.tap();
    await expect(button("Player 2")).toHaveAttribute("aria-pressed", "false");
    await button("Player 2").tap();
    await button("Confirm targets").tap();
    await expect(page.locator(".decision [data-direct=mana]")).toHaveAttribute("aria-pressed", "false");
    await expect(land).not.toContainText("Tapped");
    await land.tap();
    await button("Pay selected").tap();
    await button("Auto-pay").tap();
    await expect(land).toContainText("Tapped");
    await expect(phase).toContainText("Stack · 1");
  });
});

test("REQ-CAST-001 REQ-API-005 · untargeted drops auto-tap one and two sources", async ({ page }) => {
  const { button, field, land, phase, option } = await ready(page, 3, "White Source");
  await expect(phase).toContainText("Turn 2");
  const first = page.locator(".hand .card.playable").filter({ hasText: "Scout" }).first();
  await first.dragTo(field);
  await expect(button("Pass priority")).toBeVisible();
  await expect(phase).toContainText("Stack · 1");
  await expect(land).toContainText("Tapped");

  await option.check();
  await expect(button(/^Play Red Source/)).toBeVisible();
  await expect(field).toContainText("Scout");
  await expect(phase).toContainText("Turn 4");
  await option.uncheck();
  await button(/^Play Red Source/).click();
  await page.locator(".hand .card.playable").filter({ hasText: "Sprinter" }).first().dragTo(field);
  await expect(button("Pass priority")).toBeVisible();
  await expect(phase).toContainText("Stack · 1");
  await expect(land).toContainText("Tapped");
  await expect(field.locator(".card").filter({ hasText: "Red Source" })).toContainText("Tapped");
});
