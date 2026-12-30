// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// REQ-API-002, REQ-FMT-001, REQ-NFR-003. Exercise the shipped menus and rules worker.
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { createServer } from "vite";

const button = (root, name) => root.getByRole("button", { name, exact: typeof name === "string" });
const pack = JSON.parse(readFileSync(new URL("../public/data/lumen.json", import.meta.url), "utf8"));
const list = pack.decks[0].deck.main.map((row) => row.count + " " + pack.cards[row.cardDefId].name).join("\n");
const first = pack.cards[pack.decks[0].deck.main[0].cardDefId].name;

// Mount the public menu API with the real rules worker. These tests need no WebGL scene.
let server;
test.beforeAll(async ({}, info) => {
  server = await createServer({
    logLevel: "error", cacheDir: info.outputPath("vite"), server: { hmr: false, host: "127.0.0.1", port: 0 },
  });
  await server.listen();
});
test.afterAll(() => server?.close());

async function mount(page) {
  await page.route("**/fixture", (route) => route.fulfill({ contentType: "text/html", body: "<!doctype html><body></body>" }));
  await page.goto(server.resolvedUrls.local[0] + "fixture");
  await page.evaluate(async () => {
    await import("/src/ui/index.ts");
    const { createMenus } = await import("/src/ui/menus.ts");
    const { readPack, printed } = await import("/src/game/pack.ts");
    const { deckLibrary } = await import("/src/game/deckLibrary.ts");
    const { describe, decksFor, seatDecks } = await import("/src/game/formats.ts");
    const { restore, save } = await import("/src/game/store.ts");
    const { connect } = await import("/src/host/client.ts");
    const host = connect();
    const database = new Uint8Array(await (await fetch("/data/lumen.fpdb")).arrayBuffer());
    const pack = readPack(await (await fetch("/data/lumen.json")).json());
    const formats = (await host.load(database)).formats.filter((f) => ["core-duel", "leader"].includes(f.id)).map(describe);
    formats.sort((a, b) => a.id.localeCompare(b.id));
    const editor = await deckLibrary({ pack, database }, formats, host);
    const saved = restore();
    const menus = createMenus(document.body, {
      sound: { sfx() {} }, artUrl: () => "", manaGlyph: () => document.createElement("span"),
      portrait: async () => document.createElement("canvas"), battlefields: [], sleeves: [], companions: [],
    }, {
      preview() {}, loadout: (loadout) => save({ ...saved, loadout }),
      async start({ format, seed, seats }) {
        const frame = await host.create({ format, seed, seats, decks: seatDecks(pack, format, seats.map((s) => s.deck)),
          preferences: { autoPass: true, autoTap: true } });
        document.body.dataset.started = frame.mode;
      },
    });
    menus.show("home", { ...saved, collection: "Fixture", formats, editor, decks: pack.decks, decksFor: (f) => decksFor(pack, f),
      cards: Object.keys(pack.cards).map((id) => printed(id, pack)), resumable: false });
  });
}

async function open(page) {
  await mount(page);
  await button(page, /^Deck builder/).click();
  return page.getByRole("dialog", { name: "Deck builder", exact: true });
}

test("REQ-API-002: editing a copy checks counts, persists and starts a match", async ({ page }) => {
  const builder = await open(page);
  await builder.getByLabel("Deck name").fill("Local copy");
  await button(builder, "Remove one " + first).click();
  await expect(builder.locator(".db-report")).toContainText("59");
  await expect(button(builder, "Save deck")).toBeDisabled();
  await builder.getByRole("searchbox").fill(first);
  await button(builder, "Add " + first + " to main").click();
  await expect(button(builder, "Main · 60")).toBeVisible();
  await button(builder, "Sideboard · 0").click();
  await button(builder, "Add " + first + " to sideboard").click();
  await expect(button(builder, "Sideboard · 1")).toBeVisible();
  await button(builder, "Save deck").click();
  const selected = page.getByRole("radio", { name: /Local copy/ });
  await expect(selected).toHaveAttribute("aria-checked", "true");
  await mount(page);
  await button(page, /^Play/).click();
  await expect(selected).toHaveAttribute("aria-checked", "true");
  await button(page, /Start the match/).click();
  await expect(page.locator("body")).toHaveAttribute("data-started", /human|auto/);
});

test("REQ-NFR-003: import preview, file errors, keyboard cancellation and mobile layout", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const builder = await open(page);
  await expect(builder).toBeVisible();
  expect(await builder.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  await builder.getByLabel("Starting deck").selectOption("-1");
  await expect(button(builder, "Save deck")).toBeDisabled();
  await button(builder, "Import list").click();
  const importer = page.getByRole("dialog", { name: "Import deck list" });
  const input = importer.getByRole("textbox", { name: "Deck list" });
  await input.fill("1 Unknown synthetic card");
  await button(importer, "Preview list").click();
  await expect(importer.locator(".db-preview")).toContainText(/missing|unknown/i);
  await expect(button(importer, "Use deck list")).toBeDisabled();
  await importer.getByLabel("Open deck file").setInputFiles({
    name: "list.txt", mimeType: "text/plain", buffer: Buffer.from("\ufeffName Tested list\nDeck\n" + list, "utf16le"),
  });
  await expect(importer.locator(".db-preview")).toContainText(first);
  await button(importer, "Use deck list").click();
  await expect(builder.getByLabel("Deck name")).toHaveValue("Tested list");
  await expect(button(builder, "Save deck")).toBeEnabled();
  await page.keyboard.press("Escape");
  await button(page, "Discard").click();
  await expect(builder).toHaveCount(0);
  await button(page, /^Play/).click();
  await expect(page.getByRole("radio", { name: /Tested list/ })).toHaveCount(0);
});

test("REQ-FMT-001: filtered catalog inspection and leader selection", async ({ page }) => {
  const builder = await open(page);
  const results = builder.getByRole("region", { name: "Collection results" });
  await expect(button(results, /^View /)).toHaveCount(12);
  await button(builder, "Next cards").click();
  await expect(builder.getByRole("status")).toContainText("13–24");
  await builder.getByLabel("Filter by type").selectOption("LAND");
  await builder.getByRole("searchbox").fill(first);
  await button(results, "View " + first).press("Enter");
  const detail = page.getByRole("dialog", { name: first, exact: true });
  await expect(detail).toBeVisible();
  await button(detail, "Close").click();
  await builder.getByLabel("Deck format").selectOption("leader");
  const leader = pack.cards[pack.byFormat.leader[0].deck.commandZone[0]].name;
  const crown = button(builder, "Command zone · " + leader);
  await expect(crown).toHaveAttribute("aria-pressed", "true");
  await crown.click();
  await expect(crown).toHaveAttribute("aria-pressed", "false");
  await crown.click();
  await expect(button(builder, "Save deck")).toBeEnabled();
});

test("REQ-FMT-001: findings name their card, and the command zone has its own tab", async ({ page }) => {
  const builder = await open(page);
  await expect(builder.getByText("Ban list: not checked")).toBeVisible();
  await expect(builder.getByText(/Rules preset: /)).toBeVisible();
  // A fifth copy breaks a rule, and the finding opens the card. Of basic lands any number is legal.
  const limited = pack.decks[0].deck.main.map((row) => pack.cards[row.cardDefId]).find((c) => !c.typeLine.startsWith("Basic ")).name;
  await builder.getByRole("searchbox").fill(limited);
  for (let i = 0; i < 4; i++) await button(builder, "Add " + limited + " to main").click();
  const finding = builder.locator(".db-finding").filter({ hasText: limited });
  await expect(finding.first()).toBeVisible();
  await button(finding.first(), "Read " + limited).click();
  const detail = page.getByRole("dialog", { name: limited, exact: true });
  await expect(detail).toBeVisible();
  await button(detail, "Close").click();

  await builder.getByLabel("Deck format").selectOption("leader");
  if (await button(page, "Discard").isVisible()) await button(page, "Discard").click();
  const leader = pack.cards[pack.byFormat.leader[0].deck.commandZone[0]].name;
  await button(builder, /^Command zone · 1$/).click();
  await button(builder, "Remove one " + leader).click();
  await expect(button(builder, /^Command zone · 0$/)).toBeVisible();
  await builder.getByRole("searchbox").fill(leader);
  const add = button(builder, "Add " + leader + " to the command zone");
  await add.click();
  await expect(button(builder, /^Command zone · 1$/)).toBeVisible();
  // The check of the first change is done.
  await expect(button(builder, "Save deck")).toBeEnabled();
  await add.click();
  await expect(builder.locator(".db-report")).toContainText("Already in the command zone.");
  await expect(button(builder, /^Command zone · 1$/)).toBeVisible();
});
