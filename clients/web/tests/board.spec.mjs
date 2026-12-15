// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { test, expect } from "@playwright/test";
import { build } from "vite";

async function opening(page, seed) {
  await page.goto("/");
  await page.getByRole("textbox", { name: "Seed" }).fill(String(seed));
  const click = (name) => page.getByRole("button", { name }).first().click();
  await click(/^Start game/);
  await click("Keep hand");
  const play = (name) => page.locator(".hand .card.playable").filter({ hasText: name }).first().click();
  await play("White Source");
  await play("Scout");
  return {
    play, click,
    field: page.locator(".side.mine > .battlefield"),
    scout: page.locator(".side.mine .battlefield .card").filter({ hasText: "Scout" }),
  };
}

// Check the rendered endpoint in screen coordinates, including SVG transforms.
async function reaches(arrow, target) {
  await expect(arrow).toHaveCount(1);
  await expect(arrow).toHaveAttribute("marker-end", /url\(/);
  await expect(arrow).toHaveCSS("pointer-events", "none");
  await expect.poll(async () => {
    const endpoint = await arrow.evaluate((path) => {
      // Geometry can arrive a frame after the path mounts or is replaced.
      if (!path.isConnected || !path.getAttribute("d")?.trim()) return null;
      const transform = path.getScreenCTM();
      const length = path.getTotalLength();
      if (!transform || !(length > 0)) return null;
      const point = path.getPointAtLength(length).matrixTransform(transform);
      return { x: point.x, y: point.y };
    });
    if (!endpoint) return Infinity;
    const { x, y } = endpoint;
    const box = await target.boundingBox();
    if (!box) return Infinity;
    return Math.max(0, box.x - x, x - box.x - box.width, box.y - y, y - box.y - box.height);
  }).toBeLessThan(8);
}

test("REQ-CAST-002 REQ-API-002 · a stack target becomes a linked attachment on resolution", async ({ page }) => {
  const { play, field, scout, click } = await opening(page, 4);
  await play("White Source");
  await play("Sun Mantle");
  await scout.click();
  const pass = page.getByRole("checkbox", { name: "Auto-pass when I have no actions" });
  await pass.uncheck();
  await click("Confirm targets");
  await expect(page.locator(".phase")).toContainText("Stack · 1");
  const entry = page.locator(".stack-entry");
  await expect(entry.locator(".stack-summary")).toContainText("Sun Mantle");
  await expect(entry.locator(".stack-targets")).toContainText("Scout");
  await expect(scout).toHaveClass(/\bstack-target\b/);
  const host = await scout.getAttribute("data-object");
  const source = await entry.getAttribute("data-entry");
  const arrow = page.locator(`.stack-arrow[data-from="${source}"][data-to="${host}"]`);
  await reaches(arrow, scout);
  await page.setViewportSize({ width: 860, height: 880 });
  await reaches(arrow, scout);
  await pass.check();
  await expect(page.getByRole("button", { name: "Declare attackers" })).toBeVisible();
  await expect(page.locator(".stack-entry,.stack-arrow,.stack-target")).toHaveCount(0);
  await expect(field.locator('[data-zone="lands"] .card')).toHaveCount(2);
  const group = field.locator('[data-zone="creatures"] .attachment-group');
  const aura = group.locator(`.card.attached[data-host="${host}"]`);
  await expect(group.locator(".card")).toHaveCount(2);
  await expect(aura).toContainText("Sun Mantle");
  await expect(field.locator(".card")).toHaveCount(4);

  // The attachment strip remains independently reachable below its host.
  await expect.poll(async () => {
    const a = await aura.boundingBox();
    const b = await scout.boundingBox();
    return a.y + a.height > b.y + b.height;
  }).toBe(true);
  for (const [card, other] of [[aura, "Scout"], [scout, "Sun Mantle"]]) {
    await card.hover({ position: { x: 16, y: (await card.boundingBox()).height - 10 } });
    await expect(group.locator(".card.linked")).toHaveCount(2);
    await expect(page.locator(".card-preview")).toContainText(other);
    await page.locator(".phase").hover();
    await expect(group.locator(".linked")).toHaveCount(0);
  }
  await aura.focus();
  await expect(group.locator(".card.linked")).toHaveCount(2);
  await aura.press("i");
  await expect(page.locator("dialog.inspect")).toContainText("Scout");
});

test("REQ-API-002 REQ-NFR-003 · bot blocking pauses before combat damage", async ({ page }) => {
  const { play, scout, click } = await opening(page, 3);
  await play("Red Source");
  await play("Sprinter");
  await expect(page.getByRole("button", { name: "Declare attackers" })).toBeVisible();
  await scout.click();
  await click("Declare attackers");

  const pause = page.locator(".combat-pause");
  const resume = pause.getByRole("button", { name: "Continue combat" });
  await expect(resume).toBeVisible();
  const guard = page.locator('.side[data-seat="PLAYER_2"] .battlefield .card').filter({ hasText: "Trail Guard" });
  await expect(page.locator(".phase")).toContainText("Declare Blockers");
  await expect(scout).toHaveClass(/\bblocked\b/);
  await expect(guard).toHaveClass(/\bblocking\b/);
  await expect(guard).not.toContainText("1 damage");
  await expect(guard).toHaveAttribute("data-blocking", await scout.getAttribute("data-object"));
  await expect(scout).toHaveAttribute("data-blockers", await guard.getAttribute("data-object"));
  const from = await guard.getAttribute("data-object");
  const to = await scout.getAttribute("data-object");
  const link = page.locator(`.block-arrow.confirmed[data-from="${from}"][data-to="${to}"]`);
  await reaches(link, scout);
  await guard.hover();
  await expect(scout).toHaveClass(/\bblock-related\b/);
  for (const name of ["Scout", "Trail Guard"])
    await expect(page.locator(".combat-summary")).toContainText(name);

  await pause.getByRole("button", { name: "Hold priority" }).click();
  await resume.click();
  await expect(page.locator(".phase")).toContainText("Declare Blockers");
  await expect(scout).toBeVisible();
  await click("Pass priority");
  await expect(page.locator(".phase")).toContainText("Combat Damage");
  await expect(scout).toHaveCount(0);
  await expect(guard).toContainText("1 damage");
  await expect(page.locator(".combat-outcome")).toContainText("Scout");
  await expect(resume).toHaveCount(0);
  await expect(page.locator(".block-arrow")).toHaveCount(0);
});

test("REQ-NFR-003 · a long activity log scrolls independently of the board", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: /^Start game/ }).click();
  await page.getByRole("button", { name: "Keep hand" }).click();
  await expect(page.locator(".decision [data-direct=play]").first()).toBeVisible();
  for (const width of [1360, 390]) {
    await page.setViewportSize({ width, height: 844 });
    const sizes = await page.locator(".events").evaluate(async (log) => {
      await document.fonts.ready;
      const board = document.querySelector(".mat");
      const height = () => board.getBoundingClientRect().height;
      const original = [...log.childNodes];
      const row = log.firstElementChild;
      log.replaceChildren(row.cloneNode(true));
      const initial = height();
      for (let i = 0; i < 200; i++) {
        const line = row.cloneNode(true);
        line.textContent = "Player 1 · Decision made";
        log.append(line);
      }
      const expanded = height();
      const y = window.scrollY;
      log.scrollTop = log.scrollHeight;
      const result = {
        initial, expanded,
        scroll: log.scrollTop, pageMoved: window.scrollY !== y,
        overflow: getComputedStyle(log).overflowY,
      };
      log.replaceChildren(...original);
      return result;
    });
    expect(sizes.expanded).toBe(sizes.initial);
    expect(sizes.overflow).toMatch(/auto|scroll/);
    expect(sizes.scroll).toBeGreaterThan(0);
    expect(sizes.pageMoved).toBe(false);
  }
});

async function loadRenderer(page, entry, name) {
  const result = await build({
    configFile: false, publicDir: false, logLevel: "error",
    build: {
      write: false,
      lib: { entry, formats: ["iife"], name },
    },
  });
  const { output } = Array.isArray(result) ? result[0] : result;
  for (const asset of output.filter((item) => item.fileName.endsWith(".css")))
    await page.addStyleTag({ content: asset.source });
  await page.addScriptTag({ content: output.find((item) => item.type === "chunk").code });
}

// The starter decks do not reliably produce simultaneous targeting abilities.
// Exercise the same panel with a deliberately withheld target between two public ones.
test("REQ-NET-002 REQ-NET-003 REQ-CAST-002 · ability links respect ordered public stack targets", async ({ page }) => {
  await page.setContent(`
    <main class="mat" style="position: relative; padding: 24px">
      <button class="hud" data-player="PLAYER_2">Player 2</button>
      <section style="margin: 64px 0"></section>
      <button class="hud" data-player="PLAYER_1">Player 1</button>
    </main>`);
  await loadRenderer(page, "src/stack.ts", "Stack");
  await page.evaluate(() => {
    const mat = document.querySelector("main");
    const view = {
      viewerId: null, players: [{ playerId: "PLAYER_1" }, { playerId: "PLAYER_2" }],
      turnInfo: { turnNumber: 3, step: "UPKEEP" },
      zones: {
        battlefield: [], hands: {}, graveyards: {}, command: [], exile: [], stack: [],
      },
    };
    const entries = [
      { kind: "activated", controller: "PLAYER_1", object: null, source: null, targets: ["PLAYER_2", null, "STACK_2"] },
      { kind: "triggered", controller: "PLAYER_2", object: null, source: null, targets: ["PLAYER_1"] },
      { kind: "activated", controller: "PLAYER_2", object: null, source: null, targets: [] },
    ];
    mat.querySelector("section").append(Stack.stackPanel(view, {}, entries));
    window.disconnect = Stack.connectStack(mat);
  });
  await expect(page.locator(".phase")).toContainText("Stack · 3");
  const rows = page.locator(".stack-entry");
  expect(await rows.evaluateAll((nodes) => nodes.map((node) => node.dataset.entry)))
    .toEqual(["STACK_0", "STACK_1", "STACK_2"]);
  await expect(rows.first().locator(".stack-targets")).toContainText(/Player 2.*Target unavailable.*[a-z]/is);
  await expect(rows.last()).toContainText("No targets");
  await expect(page.locator(".mat")).not.toContainText(/OBJ_|null|undefined/);
  const arrows = page.locator(".stack-arrow");
  await expect(arrows).toHaveCount(3);
  const player = page.locator('.hud[data-player="PLAYER_2"]');
  const link = page.locator('.stack-arrow[data-from="STACK_0"][data-to="PLAYER_2"]');
  await reaches(link, player);
  await reaches(page.locator('.stack-arrow[data-from="STACK_0"][data-to="STACK_2"]'), rows.last());
  await player.hover();
  await expect(link).toHaveClass(/\brelated\b/);
  await expect(page.locator('.stack-arrow[data-from="STACK_1"]')).toHaveClass(/\bunrelated\b/);
  await page.locator(".phase").hover();
  await rows.nth(1).focus();
  await expect(link).toHaveClass(/\bunrelated\b/);
  await page.evaluate(() => window.disconnect());
  await page.setViewportSize({ width: 900, height: 720 });
  await expect(page.locator(".stack-arrow,.stack-target")).toHaveCount(0);
});

test("REQ-API-002 REQ-NET-003 · projected types occupy distinct rows without duplicating mixed cards", async ({ page }) => {
  await loadRenderer(page, "src/board.ts", "Board");
  await page.evaluate(() => {
    const playerId = "PLAYER_1";
    const players = [playerId, "PLAYER_2"].map((id) => ({
      playerId: id, life: 20, inGame: true, handCount: 0, libraryCount: 45,
      manaPool: [], landsPlayedThisTurn: 0, landPlaysAllowed: 1,
    }));
    function tile(id, name, ...cardTypes) {
      return {
        objectId: "OBJ_" + id, controllerId: playerId, ownerId: playerId,
        status: { tapped: false }, counters: {},
        evaluatedCharacteristics: { name, cardTypes, colors: [], abilities: [] },
      };
    }
    const battlefield = [
      tile(1, "Automaton", "ARTIFACT", "CREATURE"),
      tile(2, "Mist", "ENCHANTMENT"),
      tile(3, "Gear", "ARTIFACT"),
      tile(4, "Spark", "PLANESWALKER"),
      tile(5, "Contest", "BATTLE"),
      tile(6, "White Source", "LAND"),
      { ...tile(7, "Steel Harness", "ARTIFACT"), attachedTo: "OBJ_1" },
      { ...tile(8, "Sun Mantle", "ENCHANTMENT"), attachedTo: "OBJ_1" },
    ];
    const view = {
      players, viewerId: playerId,
      turnInfo: { turnNumber: 3, step: "UPKEEP", activePlayerId: playerId, priorityPlayerId: playerId },
      zones: {
        battlefield, command: [], hands: { PLAYER_1: [], PLAYER_2: [] },
        graveyards: { PLAYER_1: [], PLAYER_2: [] }, libraries: { PLAYER_1: {}, PLAYER_2: {} }, exile: [], stack: [],
      },
    };
    document.body.append(Board.board(view, { decks: [] }, new Set([1]), "standard", []));
  });
  const field = page.locator(".side.mine > .battlefield");
  await expect(field.locator(".card")).toHaveCount(8);
  const zones = ["creatures", "enchantments", "artifacts", "planeswalkers", "battles", "lands"];
  for (const [i, zone] of zones.entries()) {
    const row = field.locator(`.field-zone[data-zone="${zone}"]`);
    await expect(row.locator(`.card[data-object="OBJ_${i + 1}"]`)).toBeVisible();
  }
  const group = field.locator(".attachment-group");
  await expect(group.locator('.card.attached[data-host="OBJ_1"]')).toHaveCount(2);
  await group.locator('.card[data-object="OBJ_7"]').focus();
  await expect(page.locator(".card-preview")).toContainText("Automaton");
  await expect(group.locator('.card[data-object="OBJ_1"]')).toHaveClass(/\blinked\b/);
  await group.locator('.card[data-object="OBJ_1"]').focus();
  await expect(page.locator(".card-preview")).toContainText("Steel Harness");
  await expect(page.locator(".card-preview")).toContainText("Sun Mantle");
  await expect(group.locator(".card.linked")).toHaveCount(3);
});

// Playwright's touchscreen exposes taps on all engines. Chromium additionally
// supports a continuous touch sequence, including a real pointer cancellation.
async function swipe(session, blocker, attacker, cancel) {
  const center = async (tile) => {
    const { x, y, width, height } = await tile.boundingBox();
    return { x: x + width / 2, y: y + height / 2 };
  };
  const from = await center(blocker);
  const to = await center(attacker);
  const send = (type, touchPoints) => session.send("Input.dispatchTouchEvent", { type, touchPoints });
  await send("touchStart", [from]);
  for (let i = 1; i <= 4; i++) {
    await send("touchMove", [{
      x: from.x + (to.x - from.x) * i / 4,
      y: from.y + (to.y - from.y) * i / 4,
    }]);
  }
  await send(cancel ? "touchCancel" : "touchEnd", []);
}

test.describe("Defending a bot attack", () => {
  test.use({ hasTouch: true, viewport: { width: 1366, height: 900 } });

  test("REQ-API-002 REQ-NET-003 REQ-NFR-003 · draft and confirm two blockers against one attacker", async ({
    page, browserName,
  }) => {
    const { play, scout, field, click } = await opening(page, 3);
    await play("Red Source");
    await play("Sprinter");
    // Keep both creatures back. The bot attacks with Trail Guard on turn 5.
    await click("Declare attackers");
    const declare = page.getByRole("button", { name: "Declare blockers", exact: true });
    await expect(declare).toBeVisible();
    const guard = page.locator(".battlefield .card.attacking").filter({ hasText: "Trail Guard" });
    const sprinter = field.locator(".card").filter({ hasText: "Sprinter" });
    const attacker = await guard.getAttribute("data-object");
    const pair = page.locator(`.combat-summary[data-draft=true] .combat-pair[data-attacker="${attacker}"]`);
    const arrows = page.locator(`.block-arrow.draft[data-to="${attacker}"]`);
    await expect(pair).toHaveAttribute("data-state", "unblocked");
    await expect(pair).toContainText(/unblocked/i);
    await expect(pair).toContainText("Trail Guard");

    await scout.dragTo(sprinter);
    await expect(scout).toHaveAttribute("data-draft-blocking", "");
    await expect(arrows).toHaveCount(0);
    await scout.dragTo(guard);
    await expect(scout).toHaveAttribute("data-draft-blocking", attacker);
    await reaches(arrows, guard);
    await expect(pair).toContainText("Scout");
    await expect(pair).toHaveAttribute("data-state", "draft");
    await click("Undo block");
    await expect(pair).toHaveAttribute("data-state", "unblocked");
    await expect(arrows).toHaveCount(0);

    await guard.tap();
    await expect(scout).toHaveClass(/\bblock-compatible\b/);
    await expect(sprinter).toHaveClass(/\bblock-compatible\b/);
    await expect(arrows).toHaveCount(0);
    await scout.tap();
    await expect(arrows).toHaveCount(1);
    if (browserName === "chromium") {
      const session = await page.context().newCDPSession(page);
      await swipe(session, sprinter, guard, true);
      await expect(sprinter).toHaveAttribute("data-draft-blocking", "");
      await expect(arrows).toHaveCount(1);
      await swipe(session, sprinter, guard, false);
      await session.detach();
    } else {
      await sprinter.tap();
      await expect(guard).toHaveClass(/\bblock-compatible\b/);
      await guard.tap();
    }
    await expect(arrows).toHaveCount(2);
    for (const blocker of [scout, sprinter]) {
      const id = await blocker.getAttribute("data-object");
      await expect(page.locator(`.block-arrow.draft[data-from="${id}"][data-to="${attacker}"]`)).toHaveCount(1);
    }
    await expect(pair).toContainText("Scout");
    await expect(pair).toContainText("Sprinter");
    await expect(guard.locator(".combat-badge")).toHaveCount(1);
    await expect(declare).toBeVisible();

    await page.getByRole("checkbox", { name: "Auto-pass when I have no actions" }).uncheck();
    await declare.click();
    await expect(declare).toHaveCount(0);
    await expect(arrows).toHaveCount(0);
    await expect(page.locator(`.block-arrow.confirmed[data-to="${attacker}"]`)).toHaveCount(2);
  });
});
