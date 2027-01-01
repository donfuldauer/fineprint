// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { expect, test } from "@playwright/test";

// Software renderers are slow, so tests draw few pixels and play several steps per picture.
const FAST = "quality=low&ratio=0.25&steps=12";
const button = (page, name) => page.getByRole("button", { name });
const state = (page) => page.evaluate(() => ({ ...document.body.dataset }));
let problems;

test.beforeEach(({ page }) => {
  problems = [];
  page.on("pageerror", (e) => problems.push(String(e.stack ?? e)));
  page.on("console", (m) => m.type() === "error" && problems.push(m.text()));
});
test.afterEach(() => expect(problems).toEqual([]));

async function open(page, query = "") {
  await page.goto("/?" + FAST + query);
  await page.locator("#loading").waitFor({ state: "detached", timeout: 120_000 });
}
async function start(page) {
  await button(page, /^Play/).click();
  await button(page, /Start the match/).click();
}
/** What a stalled match was waiting for. */
const scene = (page) => page.evaluate(() => {
  const text = (n) => n?.textContent?.trim().replace(/\s+/g, " ").slice(0, 80) ?? null;
  const main = document.querySelector(".lx-decision .lx-primary");
  return {
    ...document.body.dataset, title: text(document.querySelector(".lx-decision h2")), main: text(main), ready: main ? !main.disabled : null,
    alert: text(document.querySelector(".lx-decision .alert")), focus: document.activeElement?.outerHTML.slice(0, 120), dialog: text(document.querySelector("dialog[open]")),
    toasts: [...document.querySelectorAll("[role=alert], [role=status]")].map(text), visible: document.visibilityState, focused: document.hasFocus(),
  };
});
/** Plays the suggested answer until something holds. */
async function until(page, done) {
  const seen = [];
  for (const end = Date.now() + 120_000; Date.now() < end;) {
    const now = await state(page);
    if (done(now)) return now;
    if (seen.at(-1) !== JSON.stringify(now)) seen.push(JSON.stringify(now));
    // The cover may be gone already while the page still says so.
    const cover = button(page, /Show my cards/);
    if (now.state === "handoff" && await cover.isVisible()) await cover.click({ timeout: 5000 }).catch(() => {});
    // Discarding has no suggested answer, so the first card goes.
    if (now.choice === "SELECT_OBJECTS_FROM_ZONE") await page.locator(".lx-decision .cards button").first().click();
    if (now.state === "human") await page.keyboard.press("Space");
    await page.waitForTimeout(250);
  }
  throw new Error("The match did not get there. Last states:\n" + seen.slice(-12).join("\n") + "\nNow: " + JSON.stringify(await scene(page), null, 1));
}

test("REQ-NFR-003: a person plays turns with the keyboard, pauses and concedes", async ({ page }) => {
  await open(page, "&seed=5");
  await start(page);
  await expect(button(page, /Keep hand/)).toBeVisible();
  await until(page, (s) => Number(s.turn) >= 3);
  await until(page, (s) => s.state === "human");
  await button(page, "Match menu").click();
  await button(page, /Main menu/).click();
  await button(page, /^Resume/).click();
  await button(page, "Match menu").click();
  await button(page, "Concede").click();
  await button(page, "Concede").last().click();
  await expect.poll(async () => (await state(page)).state).toBe("over");
  await expect(page.getByRole("dialog")).toContainText("Defeat");
});

test("REQ-NFR-003: a click on a glowing hand card plays it", async ({ page }) => {
  await open(page, "&seed=5");
  await start(page);
  await button(page, /Keep hand/).click();
  await expect.poll(async () => (await state(page)).choice, { timeout: 90_000 }).toBe("PRIORITY_ACTION");
  const before = (await state(page)).decisions;
  // The fan spans the lower middle of the window. At least one of the seven cards is a land.
  for (let x = 340; x <= 940 && (await state(page)).decisions === before; x += 60) {
    await page.mouse.move(x, 690);
    await page.waitForTimeout(500);
    await page.mouse.click(x, 690);
    await page.waitForTimeout(1500);
  }
  expect((await state(page)).decisions).not.toBe(before);
});

test("REQ-CORE-004: a shared device covers the hand between players", async ({ page }) => {
  await open(page);
  await button(page, /^Play/).click();
  await page.getByText("Person", { exact: true }).first().click();
  await button(page, /Start the match/).click();
  await expect.poll(async () => (await state(page)).state).toBe("handoff");
  const cover = page.getByRole("dialog");
  await expect(cover).toBeVisible();
  await cover.getByRole("button").first().click();
  await expect(button(page, /Keep hand/)).toBeVisible();
});

/** The opening hand covers the menu, so the game goes on until a player may act. */
async function concede(page) {
  await until(page, (s) => s.choice === "PRIORITY_ACTION" && s.state === "human");
  await button(page, "Match menu").click();
  await button(page, "Concede").click();
  await expect(page.getByRole("dialog").last()).toContainText("Concede this game?");
  await button(page, "Concede").last().click();
  await expect.poll(async () => (await state(page)).state).toBe("over");
}

test("a match of three games stops for sideboarding and ends with two wins", async ({ page }) => {
  await open(page, "&seed=5");
  await button(page, /^Play/).click();
  await page.getByText("Best of 3", { exact: true }).click();
  await button(page, /Start the match/).click();
  await concede(page);
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("leads 1–0");
  await expect(page.locator(".lx-hud")).toContainText("Games won 1");
  await button(page, /Next game/).click();
  await expect(dialog).toContainText("Before game 2");
  // The engine checks every change. A main deck that is one card short cannot start.
  const ready = button(page, /Start game 2/);
  await expect(ready).toBeEnabled();
  await button(page, /^Move one .* to the sideboard/).first().click();
  await expect(dialog).toContainText("Sideboard · 1");
  await expect(ready).toBeDisabled();
  await expect(dialog.getByRole("status")).not.toContainText("Checking");
  await button(page, /^Move one .* to the main deck/).click();
  await expect(ready).toBeEnabled();
  await button(page, /^Move one .* to the sideboard/).first().click();
  await button(page, "Reset to original deck").click();
  await expect(dialog).toContainText("Sideboard · 0");
  await expect(ready).toBeEnabled();
  // The loser of the last game chooses.
  await dialog.getByText(/ goes first$/).click();
  await ready.click();
  await expect(page.locator(".lx-hud")).toContainText("Games won 1");
  await expect(page.locator(".lx-hud")).toContainText("Game 2, best of 3");
  await concede(page);
  await expect(dialog).toContainText("wins the match 2–0");
  await button(page, /Play again/).click();
  await expect(page.locator(".lx-hud")).toContainText("Game 1, best of 3");
  await expect(page.locator(".lx-hud")).not.toContainText("Games won 1");
});

test("REQ-CORE-004: sideboarding on a shared device covers each deck", async ({ page }) => {
  await open(page, "&seed=5");
  await button(page, /^Play/).click();
  await page.getByText("Best of 3", { exact: true }).click();
  await page.getByText("Person", { exact: true }).first().click();
  await button(page, /Start the match/).click();
  await expect.poll(async () => (await state(page)).state).toBe("handoff");
  const dialog = page.getByRole("dialog");
  await concede(page);
  await button(page, /Next game/).click();
  for (const go of [/Done/, /Start game 2/]) {
    await expect(dialog).toContainText("Pass the device to");
    await expect(dialog).not.toContainText("Main deck");
    await button(page, /Show my deck/).click();
    await expect(dialog).toContainText("Main deck");
    await button(page, go).click();
  }
  await expect.poll(async () => (await state(page)).state).toBe("handoff");
});

test("computer players finish a match", async ({ page }) => {
  await open(page, "&watch&seed=300&decks=1,3&skip=330");
  await expect.poll(async () => (await state(page)).state, { timeout: 200_000 }).toBe("over");
  await expect(page.getByRole("dialog")).toContainText(/wins|Draw/i);
});

test("settings and cosmetics survive a reload", async ({ page }) => {
  await open(page);
  const name = page.getByRole("textbox").first();
  await button(page, /^Atelier/).click();
  await name.fill("Tester");
  await name.blur();
  await page.reload();
  await page.locator("#loading").waitFor({ state: "detached", timeout: 120_000 });
  await expect(page.locator("#ui")).toContainText("Tester");
});

test("a damaged collection is refused and play goes on", async ({ page }) => {
  await open(page);
  await button(page, /^Settings/).click();
  const files = page.locator("input[type=file]");
  await files.nth(0).setInputFiles({ name: "x.fpdb", mimeType: "application/octet-stream", buffer: Buffer.from("nope") });
  await files.nth(1).setInputFiles({ name: "x.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify({ decks: [{ name: "A", deck: { main: [{ cardDefId: "a", count: 60 }], sideboard: [] } }] })) });
  const load = button(page, /Load|Import/).last();
  if (await load.isEnabled()) await load.click();
  await expect(page.getByRole("alert").first()).toBeVisible();
});
