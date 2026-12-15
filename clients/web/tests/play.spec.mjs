// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { test, expect } from "@playwright/test";
import { readFileSync } from "node:fs";

async function lobby(page) {
  await page.goto("/");
  await expect(
    page.getByRole("heading", { name: "Match setup" }),
  ).toBeVisible();
}
function seats(page) {
  return page.getByRole("group", { name: /^Player [0-9]+ control$/ });
}
async function start(page) {
  await page.getByRole("button", { name: "Start game" }).click();
  await expect(page.locator("main.table")).toBeVisible();
}
async function openSeat(page) {
  await expect(page.locator(".handoff")).toBeVisible();
  await expect(page.locator(".card,.decision,.hand,dialog")).toHaveCount(0);
  const number = (await page.locator(".handoff h2").textContent()).match(
    /\d+/,
  )[0];
  await page.getByRole("button", { name: "Show my hand" }).click();
  const key = "PLAYER_" + number;
  await expect(page.locator("main")).toHaveAttribute("data-viewer", key);
  await expect(page.locator(".hand")).toHaveCount(1);
  await expect(page.locator(".hand")).toHaveAttribute("data-hand", key);
  await expect(page.locator(".hand .card").first()).toBeVisible();
  return key;
}

test("REQ-NFR-002/003 · bot match ends at the native hash", async ({
  page,
}) => {
  const golden = JSON.parse(readFileSync("target/parity.json", "utf8"));
  await lobby(page);
  await seats(page).first().getByRole("button", { name: "Bot" }).click();
  await page.getByRole("textbox", { name: "Seed" }).fill(String(golden.seed));
  await start(page);
  await expect(page.locator("main")).toHaveAttribute(
    "data-viewer",
    "SPECTATOR",
  );
  await expect(page.locator(".hand,.decision")).toHaveCount(0);
  await expect(page.locator(".hash,.auto + .error:not(:empty)")).toHaveText(
    golden.hash,
    { timeout: 280000 },
  );
  await expect(page.locator(".events li").first()).toBeVisible();
  await expect(page.locator(".result")).toContainText(
    golden.decisions + " decisions",
  );
  for (const winner of golden.result.winners)
    await expect(page.locator(".result h2")).toContainText("Player " + winner);
  await page.getByText("New match").click();
  await expect(page.locator("main.lobby")).toBeVisible();
});

test("REQ-NFR-003 · every advertised format offers each seat its own private actions", async ({
  page,
}) => {
  await lobby(page);
  const formats = await page
    .getByLabel("Format")
    .locator("option")
    .allTextContents();
  expect(formats.length).toBeGreaterThan(0);
  for (const format of formats) {
    await page.getByLabel("Format").selectOption({ label: format });
    const n = await seats(page).count();
    for (let i = 0; i < n; i++)
      await seats(page).nth(i).getByRole("button", { name: "Human" }).click();
    await start(page);
    const seen = new Set();
    for (let i = 0; i < n; i++) {
      seen.add(await openSeat(page));
      await page.getByRole("button", { name: "Keep hand" }).click();
      while (await page.locator('[data-choice="PREGAME_ACTION"]').isVisible()) {
        await page.getByRole("button", { name: "Confirm selection" }).click();
      }
    }
    expect(seen.size).toEqual(n);
    await page.reload();
    await expect(page.locator("main.lobby")).toBeVisible();
  }
});

for (const seat of [1, 2]) {
  test(
    "REQ-NFR-002/003 · control player " + seat + " against a bot",
    async ({ page }) => {
      await lobby(page);
      await page.setViewportSize({ width: 390, height: 844 });
      for (let i = 0; i < 2; i++)
        await seats(page)
          .nth(i)
          .getByRole("button", { name: i + 1 === seat ? "Human" : "Bot" })
          .click();
      await start(page);
      await expect(page.locator(".hand")).toHaveAttribute(
        "data-hand",
        "PLAYER_" + seat,
      );
      await page.getByRole("button", { name: "Keep hand" }).click();
      for (let i = 0; i < 64; i++) {
        const form = page.locator(".decision");
        await expect(form).toBeVisible();
        const land = form.getByRole("button", { name: /^Play / }).first();
        if (await land.isVisible()) {
          await land.click();
          break;
        }
        await form.locator("button.primary").click();
      }
      await expect(
        page
          .locator('[data-seat="PLAYER_' + seat + '"] > .cards .card')
          .first(),
      ).toBeVisible();
      await expect(page.locator(".hand")).toHaveCount(1);
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth <= window.innerWidth,
        ),
      ).toBe(true);
      page.once("dialog", (d) => d.accept());
      await page.getByRole("button", { name: "Concede" }).click();
      await expect(page.locator(".result h2")).toContainText(
        "Player " + (3 - seat),
      );
    },
  );
}

test("REQ-NFR-002 · invalid files fail safely, a client-supplied database registers", async ({
  page,
}) => {
  await lobby(page);
  await page.getByText("Import a collection").click();
  const db = page.getByLabel("Card database");
  await db.setInputFiles({
    name: "broken.fpdb",
    mimeType: "application/octet-stream",
    buffer: Buffer.from([1, 2]),
  });
  await page.getByLabel("Deck lists").setInputFiles("public/demo/decks.json");
  await page.getByRole("button", { name: "Load collection" }).click();
  await expect(page.getByRole("alert")).toBeVisible();
  await db.setInputFiles("public/demo/demo.fpdb");
  await page.getByRole("button", { name: "Load collection" }).click();
  await expect(page.getByText("demo.fpdb", { exact: true })).toBeVisible();
  await start(page);
  await expect(page.locator(".hand")).toHaveCount(1);
});
