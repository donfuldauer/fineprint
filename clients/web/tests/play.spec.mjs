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
  const preset = page.getByRole("checkbox", { name: "Streamlined play", exact: true });
  if (await preset.isEnabled()) await preset.uncheck();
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
    if (
      [
        "Multiplayer",
        "Leader",
        "Short Leader",
        "Spell Leader",
        "Paired Teams",
      ].includes(format)
    )
      expect(n).toBe(4);
    for (let i = 0; i < n; i++)
      await seats(page).nth(i).getByRole("button", { name: "Human" }).click();
    await start(page);
    const seen = new Set();
    // The World Tour deal can leave a seat without a land. Use real
    // mulligans, preserving at least one land after a paid redraw.
    let redrawing;
    for (let i = 0; i < 8 * n && seen.size < n; i++) {
      // Only an immediate redraw for the same player can omit the curtain.
      let key;
      if (redrawing && !(await page.locator(".handoff").isVisible())) {
        key = redrawing;
        await expect(page.locator("main")).toHaveAttribute("data-viewer", key);
      } else {
        key = await openSeat(page);
      }
      await expect(page.locator(".hand")).toHaveAttribute("data-hand", key);
      const hand = page.locator(".hand .card small");
      const lands = hand.filter({ hasText: /\bLand\b/ });
      if (!(await lands.count())) {
        redrawing = key;
        await page.getByRole("button", { name: "Take mulligan" }).click();
        continue;
      }
      redrawing = undefined;
      const required = page.locator(".decision .selection + small");
      if (await required.count()) {
        const count = Number((await required.textContent()).match(/choose (\d+)/)[1]);
        const cards = await hand.allTextContents();
        const options = page.locator(".decision .selection button");
        await expect(options).toHaveCount(cards.length);
        const keep = cards.findIndex((text) => /\bLand\b/.test(text));
        for (let j = 0; j < count; j++)
          await options.nth(j < keep ? j : j + 1).click();
      }
      seen.add(key);
      await page.getByRole("button", { name: "Keep hand" }).click();
      while (await page.locator('[data-choice="PREGAME_ACTION"]').isVisible()) {
        await page.getByRole("button", { name: "Confirm selection" }).click();
      }
    }
    expect(seen.size).toEqual(n);
    // Only click the table's controls, including every private handoff.
    const controllers = await page.evaluate((n) => {
      for (let step = 0; step < 64 * n; step++) {
        const next = document.querySelector(".handoff button.primary");
        if (next) {
          if (document.querySelector(".hand,.card,.decision,dialog"))
            throw new Error("Private view survived the handoff");
          next.click();
        }
        const viewer = document.querySelector("main").dataset.viewer;
        const [hand, extra] = document.querySelectorAll(".hand");
        if (!hand || extra || hand.dataset.hand !== viewer)
          throw new Error("Expected only the choosing player's hand");
        const controllers = Array.from(document.querySelectorAll(".side"))
          .filter((side) =>
            [...side.querySelectorAll(":scope > .cards .card small")].some(
              (text) => /\bLand\b/.test(text.textContent),
            ),
          )
          .map((side) => side.dataset.seat);
        if (controllers.length === n) return controllers;
        const actions = document.querySelectorAll(".decision button");
        const land = [...actions].find((b) => /^Play /.test(b.textContent));
        const pass = document.querySelector(".decision button.primary");
        if (!land && !pass) throw new Error("Expected a playable action");
        (land ?? pass).click();
        const error = document.querySelector(".error:not(:empty)");
        if (error) throw new Error(error.textContent);
      }
      throw new Error(
        "Not all seats played a land within the opening decision budget",
      );
    }, n);
    expect(new Set(controllers), format).toEqual(seen);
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

test("REQ-NFR-003 · five private seats can continue after an opening concession", async ({
  page,
}) => {
  await lobby(page);
  await page.getByLabel("Format").selectOption({ label: "Multiplayer" });
  await page
    .getByRole("combobox", { name: "Players" })
    .selectOption({ label: "5" });
  await expect(seats(page)).toHaveCount(5);
  for (let i = 1; i < 5; i++)
    await seats(page).nth(i).getByRole("button", { name: "Human" }).click();
  await start(page);
  const departed = await openSeat(page);
  page.once("dialog", (dialog) => dialog.accept());
  await page.getByRole("button", { name: "Concede" }).click();
  const remaining = new Set();
  for (let i = 0; i < 4; i++) {
    const key = await openSeat(page);
    expect(key).not.toBe(departed);
    remaining.add(key);
    await page.getByRole("button", { name: "Keep hand" }).click();
    while (await page.locator('[data-choice="PREGAME_ACTION"]').isVisible()) {
      await page.getByRole("button", { name: "Confirm selection" }).click();
    }
  }
  expect(remaining.size).toBe(4);
});

test("REQ-NFR-003 · mixed multiplayer clears the previous hand before a bot turn", async ({
  page,
}) => {
  await lobby(page);
  await page.getByLabel("Format").selectOption({ label: "Multiplayer" });
  await seats(page).nth(2).getByRole("button", { name: "Human" }).click();
  await start(page);
  const seen = new Set();
  for (let i = 0; i < 2; i++) {
    seen.add(await openSeat(page));
    await page.getByRole("button", { name: "Keep hand" }).click();
    while (await page.locator('[data-choice="PREGAME_ACTION"]').isVisible()) {
      await page.getByRole("button", { name: "Confirm selection" }).click();
    }
    await expect(page.locator(".hand")).toHaveCount(0);
  }
  expect(seen).toEqual(new Set(["PLAYER_1", "PLAYER_3"]));

  // REQ-TURN-001. Both humans must be able to act during a bot's turn.
  const responded = new Set();
  for (let step = 0; step < 64 && responded.size < seen.size; step++) {
    await expect(page.locator(".handoff, .decision")).toBeVisible();
    if (await page.locator(".handoff").isVisible()) await openSeat(page);
    const viewer = await page.locator("main").getAttribute("data-viewer");
    expect(seen.has(viewer)).toBe(true);
    await expect(page.locator(".hand")).toHaveAttribute("data-hand", viewer);
    const active = await page.locator(".side[data-active]").getAttribute("data-seat");
    const pass = page.getByRole("button", { name: "Pass priority" });
    if (!seen.has(active) && await pass.isVisible()) {
      await expect(page.locator(".side[data-priority]")).toHaveAttribute(
        "data-seat", viewer,
      );
      await pass.click();
      responded.add(viewer);
    } else {
      await page.locator(".decision button.primary").click();
    }
    await expect(page.locator(".error:not(:empty)")).toHaveCount(0);
  }
  expect(responded).toEqual(seen);
});

function display(value) {
  return value.replace(/([a-z])([A-Z])/g, "$1 $2").replace(/[_.-]/g, " ")
    .toLowerCase().replace(/\b\w/g, (ch) => ch.toUpperCase());
}

// REQ-TEST-001, REQ-NFR-002/003. The Rust runner enumerates the public format
// registry independently. A missing browser entry or empty reference must fail.
test("REQ-CORE-006 · each registered table completes at its native outcome", async ({page}) => {
  test.setTimeout(2_700_000);
  const { matrix, ...golden } = JSON.parse(readFileSync("target/parity.json", "utf8"));
  expect(matrix.length).toBeGreaterThanOrEqual(18);
  await lobby(page);
  const formats = await page.getByLabel("Format").locator("option").allTextContents();
  expect(formats).toEqual(matrix.map(({mode}) => display(mode)));
  expect(new Set(formats).size).toBe(formats.length);
  // Play the default without touching the picker, then each remaining mode.
  // The default's full seed-42 game must satisfy both native expectations.
  const initial = await page.getByLabel("Format").evaluate((el) => el.selectedIndex);
  expect(initial).toBeGreaterThanOrEqual(0);
  const first = matrix[initial];
  expect(first.mode).toBe("core-duel");
  expect(first.game).toEqual(golden);
  await expect(page.getByText("Demo collection", { exact: true })).toBeVisible();
  expect(golden.seed).toBe(42);
  for (const {mode, seats: count, game} of [first, ...matrix.filter((entry) => entry !== first)]) {
    await test.step(mode, async () => {
      const isDefault = mode === first.mode;
      expect(game.seed).toBe(42);
      expect(game.decisions).toBeGreaterThan(0);
      expect(game.result.winners.length).toBeGreaterThan(0);
      expect(game.result.reason).toBeTruthy();
      expect(game.hash).toMatch(/^0x[0-9a-f]{64}$/);
      if (!isDefault) {
        // New match normally retains the imported collection. Use the
        // visible loader on the first switch or after any lobby reset.
        const active = page.getByText("matrix.fpdb", { exact: true });
        if (!(await active.isVisible())) {
          await page.getByText("Import a collection").click();
          const dir = "../../target/client-matrix/";
          await page.getByLabel("Card database").setInputFiles(dir + "matrix.fpdb");
          await page.getByLabel("Deck lists").setInputFiles(dir + "decks.json");
          await page.getByRole("button", { name: "Load collection" }).click();
        }
        await expect(active).toBeVisible();
        await expect(page.getByLabel("Format").locator("option")).toHaveText(formats);
        await page.getByLabel("Format").selectOption({ label: display(mode) });
      }
      await expect(seats(page)).toHaveCount(count);
      await seats(page).first().getByRole("button", {name:"Bot"}).click();
      const seed = isDefault
        ? page.getByRole("textbox", { name: "Seed" })
        : page.getByLabel("Seed", { exact: true });
      await seed.fill(String(game.seed));
      const preset = page.getByRole("checkbox", { name: "Streamlined play", exact: true });
      await expect(preset).toBeDisabled();
      await expect(preset).not.toBeChecked();
      await start(page);
      await expect(page.locator("main")).toHaveAttribute("data-format", mode);
      await expect(page.locator("main")).toHaveAttribute("data-viewer", "SPECTATOR");
      await expect(page.getByRole("checkbox", { name: "Auto-tap on click" })).toHaveCount(0);
      await expect(page.locator(".hand, .decision")).toHaveCount(0);
      const terminal = page.locator(".hash, .error:not(:empty)");
      if (isDefault) {
        await expect(page.locator(".hash,.auto + .error:not(:empty)")).toHaveText(
          golden.hash,
          { timeout: 280_000 },
        );
        await expect(page.locator(".events li").first()).toBeVisible();
        await expect(page.locator(".result")).toContainText(
          golden.decisions + " decisions",
        );
        for (const winner of golden.result.winners)
          await expect(page.locator(".result h2")).toContainText("Player " + winner);
      }
      await expect(terminal).toBeVisible({timeout: 420_000});
      await expect(terminal).toHaveText(game.hash);
      await expect(page.locator(".events li").first()).toBeVisible();
      const names = game.result.winners.map((winner) => "Player " + winner);
      const verdict = names.length
        ? names.join(" & ") + (names.length > 1 ? " win" : " wins")
        : "Draw";
      await expect(page.locator(".result h2")).toHaveText(verdict);
      await expect(page.locator(".result p")).toHaveText(
        display(game.result.reason) + " · " + game.decisions + " decisions",
      );
      await page.getByText("New match").click();
      await expect(page.locator("main.lobby")).toBeVisible();
      await expect(page.locator(".hand,.result,.events")).toHaveCount(0);
    });
  }
});

// REQ-FMT-003. Start a fresh table for each departing seat. Concession
// must work whether or not that seat is the game's starting player.
test("REQ-NET-002 · each seat can leave every table in private", async ({page}) => {
  test.setTimeout(900_000);
  await lobby(page);
  const picker = page.getByLabel("Format");
  const formats = await picker.locator("option").allTextContents();
  expect(formats.length).toBeGreaterThan(0);
  for (const format of formats) {
    await picker.selectOption({ label: format });
    const count = await seats(page).count();
    expect(count).toBeGreaterThanOrEqual(2);
    for (let i = 1; i <= count; i++) {
      await test.step(format + " · Player " + i, async () => {
        await picker.selectOption({ label: format });
        for (let j = 1; j < count; j++)
          await seats(page).nth(j).getByText("Human").click();
        await start(page);
        for (let step = 0; step < count; step++) {
          const key = await openSeat(page);
          if (key === "PLAYER_" + i) break;
          await page.getByRole("button", { name: "Keep hand" }).click();
          while (await page.locator('[data-choice="PREGAME_ACTION"]').isVisible())
            await page.getByRole("button", { name: "Confirm selection" }).click();
        }
        await expect(page.locator(".hand")).toHaveAttribute("data-hand", "PLAYER_" + i);
        page.once("dialog", (dialog) => dialog.accept());
        await page.getByRole("button", { name: "Concede" }).click();
        await expect(page.locator(".error:not(:empty),.hand,.decision,dialog")).toHaveCount(0);
        if (await page.locator(".result").count()) {
          await expect(page.locator(".result h2")).not.toContainText("Player " + i);
          await page.getByText("New match").click();
        } else {
          await expect(page.locator(".handoff")).toBeVisible();
          await expect(page.locator(".handoff h2")).not.toContainText("Player " + i);
          await page.getByRole("button", {name:"End match"}).click();
        }
        await expect(page.locator("main.lobby")).toBeVisible();
      });
    }
  }
});

function autoPass(page) {
  return page.getByRole("checkbox", { name: "Auto-pass when I have no actions" });
}

test("REQ-CAST-001 · cancel targeting above a bot spell, then recast and pay", async ({
  page,
}) => {
  await lobby(page);
  await start(page);
  const form = page.locator(".decision");
  const button = (name) => form.getByRole("button", { name }).first();
  const phase = page.locator(".phase");
  await button("Keep hand").click();

  // Seed 42. Leave the bot's Sentinel on the stack and respond with Heat Arc.
  for (let step = 0; step < 40; step++) {
    await expect(form).toBeVisible();
    if ((await phase.textContent()).includes("Stack · 1")) break;
    const land = button(/^Play Red Source/);
    await (await land.isVisible() ? land : button("Pass priority")).click();
  }
  await expect(phase).toContainText("Turn 4");
  await expect(phase).toContainText("Stack · 1");
  await expect(page.locator(".side[data-active]")).toHaveAttribute("data-seat", "PLAYER_2");
  await expect(button(/^Cast Heat Arc/)).toBeVisible();
  const original = await page.locator("main").innerText();
  const cancel = button("Cancel cast");
  await button(/^Cast Heat Arc/).click();
  await button("Confirm targets").click();
  await expect(form.getByRole("alert")).toContainText("Choose at least 1");
  await cancel.click();
  await expect(button(/^Cast Heat Arc/)).toBeVisible();
  expect(await page.locator("main").innerText()).toBe(original);

  await button(/^Cast Heat Arc/).click();
  await button("Player 2").click();
  await cancel.click();
  await expect(button(/^Cast Heat Arc/)).toBeVisible();
  expect(await page.locator("main").innerText()).toBe(original);

  await button(/^Cast Heat Arc/).click();
  await button("Player 2").click();
  await button("Confirm targets").click();
  await button(/^Red Source/).click();
  await button("Pay selected").click();
  await button("Auto-pay").click();
  await expect(phase).toContainText("Stack · 2");
  const entries = page.locator(".stack-entry");
  await expect(entries).toHaveCount(2);
  await expect(entries.first().locator(".stack-summary")).toContainText("Heat Arc");
  await expect(entries.last().locator(".stack-summary")).toContainText("Sentinel");
  await expect(entries.first().locator(".stack-targets")).toContainText("Player 2");
  await expect(entries.last().locator(".stack-targets")).toContainText("No targets");
  await expect(page.locator('.hud[data-player="PLAYER_2"]')).toHaveClass(/\bstack-target\b/);
  await expect(page.locator('.stack-arrow[data-to="PLAYER_2"]')).toHaveCount(1);
  await expect(page.locator(".hand")).not.toContainText("Heat Arc");
  await expect(page.locator('[data-seat="PLAYER_1"] .card').filter({ hasText: "Tapped" })).toHaveCount(1);
  await expect(button("Pass priority")).toBeVisible();
  await expect(button(/^Cancel/)).toHaveCount(0);
});

test("REQ-API-002 REQ-API-005 · auto-pass empty priority and return to manual play", async ({
  page,
}) => {
  await lobby(page);
  await start(page);
  const option = autoPass(page);
  const form = page.locator(".decision");
  const pass = form.getByRole("button", { name: "Pass priority" });
  await expect(option).not.toBeChecked();
  await form.getByRole("button", { name: "Keep hand" }).click();
  await expect(pass).toBeVisible();
  await expect(page.locator(".phase")).toContainText("Upkeep");
  await expect(form.getByRole("button")).toHaveCount(1);
  await option.check();
  const land = form.getByRole("button", { name: /^Play Red Source/ }).first();
  await expect(land).toBeVisible();
  await expect(option).toBeChecked();
  await land.click();
  await form.getByRole("button", { name: /^Cast Heat Arc/ }).click();
  await expect(form.getByRole("button", { name: "Confirm targets" })).toBeVisible();
  await form.getByRole("button", { name: "Cancel cast" }).click();
  await expect(option).toBeChecked();
  await option.uncheck();
  await form.getByRole("button", { name: /^Cast Heat Arc/ }).click();
  await form.getByRole("button", { name: "Player 2" }).click();
  await form.getByRole("button", { name: "Confirm targets" }).click();
  await form.getByRole("button", { name: /^Red Source/ }).click();
  await form.getByRole("button", { name: "Pay selected" }).click();
  await form.getByRole("button", { name: "Auto-pay" }).click();
  await expect(pass).toBeVisible();
  await expect(form.getByRole("button")).toHaveCount(1);
  await expect(page.locator(".phase")).toContainText("Stack · 1");
  await expect(option).not.toBeChecked();
});

test("REQ-NET-003 REQ-API-002 · auto-pass belongs to one private seat", async ({
  page,
}) => {
  await lobby(page);
  await seats(page).nth(1).getByRole("button", { name: "Human" }).click();
  await start(page);
  const option = autoPass(page);
  expect(await openSeat(page)).toBe("PLAYER_1");
  await option.check();
  await page.getByRole("button", { name: "Keep hand" }).click();
  await expect(option).toHaveCount(0);
  expect(await openSeat(page)).toBe("PLAYER_2");
  await expect(option).not.toBeChecked();
  await page.getByRole("button", { name: "Keep hand" }).click();
  // Player 1's empty upkeep priority passes privately. Player 2 must still act.
  await expect(page.locator(".handoff h2")).toHaveText("Pass to Player 2");
  expect(await openSeat(page)).toBe("PLAYER_2");
  await expect(page.getByRole("button", { name: "Pass priority" })).toBeVisible();
  await expect(page.locator(".hand")).toHaveAttribute("data-hand", "PLAYER_2");
  await expect(option).not.toBeChecked();
  await page.getByRole("button", { name: "Pass priority" }).click();
  expect(await openSeat(page)).toBe("PLAYER_1");
  await expect(option).toBeChecked();
  await expect(page.getByRole("button", { name: /^Play Red Source/ }).first()).toBeVisible();
});

const inHand = (page, name) => page.locator(".hand .card").filter({ hasText: name });
const myLands = (page) => page.locator(".side.mine > .battlefield .card").filter({ hasText: "Red Source" });

async function firstMain(page) {
  await lobby(page);
  await start(page);
  await page.getByRole("button", { name: "Keep hand" }).click();
  await page.getByRole("button", { name: "Pass priority" }).click();
  await expect(page.locator(".decision [data-direct=play]").first()).toBeVisible();
}

test("REQ-API-002 REQ-NFR-003 · Table controls drop a land only on its owner's battlefield", async ({ page }) => {
  await firstMain(page);
  const lands = inHand(page, "Red Source");
  const land = lands.first();
  const field = page.locator(".side.mine > .battlefield");
  // Seed 42 has two copies. A zone change gives the played land a new identity.
  await expect(land).toHaveAttribute("data-object", "OBJ_123");
  await expect(lands.nth(1)).toHaveAttribute("data-object", "OBJ_127");
  const count = await lands.count();
  await land.dragTo(page.locator('.side[data-seat="PLAYER_2"]'));
  await expect(lands).toHaveCount(count);
  await expect(myLands(page)).toHaveCount(0);
  await expect(page.locator(".drag-over, .dragging")).toHaveCount(0);

  await land.dragTo(field);
  await expect(myLands(page)).toHaveAttribute("data-object", "OBJ_135");
  await expect(page.locator('.card[data-object="OBJ_123"]')).toHaveCount(0);
  await expect(lands).toHaveAttribute("data-object", "OBJ_127");
  await expect(lands).toHaveCount(count - 1);
  await expect(page.locator(".drag-over, .dragging")).toHaveCount(0);
  // After using the land play, the other land is inspectable only.
  await expect(land).not.toHaveClass(/\bplayable\b/);
  await land.click();
  await expect(page.locator("dialog.inspect")).toContainText("Red Source");
  await page.keyboard.press("Escape");
  await expect(myLands(page)).toHaveCount(1);
  await expect(lands).toHaveCount(count - 1);
});

test("REQ-CAST-001 REQ-API-002 · Table controls synchronize targeting, cancellation and mana", async ({ page }) => {
  await firstMain(page);
  await inHand(page, "Red Source").first().click();
  const spell = inHand(page, "Heat Arc");
  const opponent = page.locator('.hud[data-player="PLAYER_2"]');
  const form = page.locator(".decision");
  const button = (name) => form.getByRole("button", { name });
  const target = form.locator('[data-direct="target"][data-player="PLAYER_2"]');
  await expect(spell).toHaveClass(/\bplayable\b/);
  await spell.hover();
  await expect(page.locator(".card-preview")).toContainText("Heat Arc");
  await spell.click();
  await opponent.click();
  await expect(target).toHaveAttribute("aria-pressed", "true");
  await expect(opponent).toHaveClass(/\bselected\b/);
  await target.click();
  await expect(opponent).not.toHaveClass(/\bselected\b/);
  await expect(target).toHaveAttribute("aria-pressed", "false");
  await opponent.click();
  const staleOpponent = await opponent.elementHandle();
  await button("Cancel cast").click();
  await expect(page.locator(".phase")).toContainText("Stack · 0");
  await expect(spell).toHaveClass(/\bplayable\b/);
  await spell.focus();
  await expect(page.locator(".card-preview")).toContainText("Heat Arc");
  await spell.press("Enter");
  await expect(target).toHaveAttribute("aria-pressed", "false");
  // A late click from the old decision must not select a target on the new cast.
  await staleOpponent.evaluate((node) => node.click());
  await expect(target).toHaveAttribute("aria-pressed", "false");
  await opponent.click();
  await button("Confirm targets").click();
  const source = form.locator("[data-direct=mana]");
  const land = myLands(page);
  await expect(source).toHaveAttribute("aria-pressed", "false");
  await land.click();
  await expect(source).toHaveAttribute("aria-pressed", "true");
  await expect(land).toHaveClass(/\bselected\b/);
  await button("Clear sources").click();
  await expect(land).not.toHaveClass(/\bselected\b/);
  await expect(source).toHaveAttribute("aria-pressed", "false");
  await land.click();
  await button("Pay selected").click();
  await button("Auto-pay").click();
  await expect(page.locator(".phase")).toContainText("Stack · 1");
  await expect(spell).toHaveCount(0);
  await expect(land).toContainText("Tapped");
});

test("REQ-NET-003 · Table controls discard private previews before handoff", async ({ page }) => {
  await lobby(page);
  await seats(page).nth(1).getByRole("button", { name: "Human" }).click();
  await start(page);
  expect(await openSeat(page)).toBe("PLAYER_1");
  await inHand(page, "Heat Arc").hover();
  await expect(page.locator(".card-preview")).toContainText("Heat Arc");
  // Submit without moving the pointer, so cleanup cannot rely on mouseleave.
  await page.getByRole("button", { name: "Keep hand" }).evaluate((node) => node.click());
  await expect(page.locator(".handoff")).toBeVisible();
  await expect(page.locator(".card-preview, dialog.inspect")).toHaveCount(0);
  await expect(page.locator("body")).not.toContainText("Heat Arc");
  expect(await openSeat(page)).toBe("PLAYER_2");
  await expect(page.locator(".card-preview")).toHaveCount(0);
});

test.describe("Table controls on touch screens", () => {
  test.use({ hasTouch: true, viewport: { width: 390, height: 844 } });

  test("REQ-NFR-003 REQ-API-002 · tap to inspect, play and activate a land", async ({ page }) => {
    await firstMain(page);
    const land = inHand(page, "Red Source").first();
    await land.locator(".inspect-icon").tap();
    await expect(page.locator("dialog.inspect")).toContainText("Red Source");
    await expect(myLands(page)).toHaveCount(0);
    await page.keyboard.press("Escape");
    await land.tap();
    await expect(myLands(page)).toHaveCount(1);
    await expect(page.locator(".decision [data-direct=activate]")).toBeVisible();
    await myLands(page).tap();
    await expect(myLands(page)).toContainText("Tapped");
    await expect(page.locator(".decision [data-direct=activate]")).toHaveCount(0);
    await expect(page.locator(".card-preview, dialog.inspect")).toHaveCount(0);
  });
});
