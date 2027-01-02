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

const dialog = (page) => page.getByRole("dialog", { name: "Deck builder", exact: true });
/** Opens the decks page and there one tile, by default a copy of the first supplied deck. */
async function open(page, tile = "Edit a copy of " + pack.decks[0].name) {
  await mount(page);
  await button(page, /^Deck builder/).click();
  await button(page, tile).first().click();
  return dialog(page);
}
const count = pack.decks[0].deck.main.reduce((n, row) => n + row.count, 0);
const zone = (builder, name) => button(builder, name);

test("REQ-API-002: editing a copy checks counts, persists and starts a match", async ({ page }) => {
  const builder = await open(page);
  await builder.getByLabel("Deck name").fill("Local copy");
  await button(builder, "Remove one " + first + " from the main deck").click();
  await expect(zone(builder, "Main deck · " + (count - 1))).toBeVisible();
  await expect(builder.locator(".db-status")).toContainText("Not ready to play");
  await builder.getByRole("searchbox").fill(first);
  await button(builder, "Add " + first + " to the main deck").click();
  await expect(zone(builder, "Main deck · " + count)).toBeVisible();
  await zone(builder, "Sideboard · 0").click();
  await button(builder, "Add " + first + " to the sideboard").click();
  await expect(zone(builder, "Sideboard · 1")).toBeVisible();
  await button(builder, "Save deck").click();
  await expect(builder).toHaveCount(0);
  await button(page, "Back to the main menu").click();
  await button(page, /^Play/).click();
  const selected = page.getByRole("radio", { name: /Local copy/ });
  await expect(selected).toHaveAttribute("aria-checked", "true");
  await mount(page);
  await button(page, /^Play/).click();
  await expect(selected).toHaveAttribute("aria-checked", "true");
  await button(page, /Start the match/).click();
  await expect(page.locator("body")).toHaveAttribute("data-started", /human|auto/);
});

test("REQ-NFR-003: import preview, file errors, keyboard cancellation, the draft and mobile layout", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const builder = await open(page, "New deck");
  await expect(builder).toBeVisible();
  expect(await builder.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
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
  await expect(builder.locator(".db-status")).toContainText("Ready to play");
  await page.keyboard.press("Escape");
  await expect(builder).toHaveCount(0);
  // The draft is still there after a reload, and another deck doesn't push it aside silently.
  await mount(page);
  await button(page, /^Deck builder/).click();
  await button(page, "New deck").click();
  await button(page.getByRole("dialog", { name: "You have an unsaved deck" }), "Continue unsaved deck").click();
  await expect(builder.getByLabel("Deck name")).toHaveValue("Tested list");
  await expect(zone(builder, "Main deck · " + count)).toBeVisible();
  await page.keyboard.press("Escape");
  await button(page, "Discard the unsaved deck").click();
  await button(page, "Discard").click();
  await expect(button(page, "Continue Tested list")).toHaveCount(0);
  await button(page, "Back to the main menu").click();
  await button(page, /^Play/).click();
  await expect(page.getByRole("radio", { name: /Tested list/ })).toHaveCount(0);
});

test("REQ-FMT-001: one long wall with filters, inspection and leader selection", async ({ page }) => {
  const builder = await open(page, "New deck");
  const results = builder.getByRole("region", { name: "Collection results" });
  const cells = results.locator("[data-id]");
  await expect(cells.first()).toBeVisible();
  // Only what is near the visible part exists.
  const before = await cells.first().getAttribute("data-id");
  await results.evaluate((el) => { el.scrollTop = el.scrollHeight; });
  await expect(results.locator(`[data-id="${before}"]`)).toHaveCount(0);
  await builder.locator("summary", { hasText: "Type" }).first().click();
  await button(builder, "Creature").click();
  await page.keyboard.press("Escape");
  await expect(builder).toBeVisible();
  await builder.getByRole("searchbox").fill(first);
  await expect(builder.getByText("No card fits.")).toBeVisible();
  await button(builder, "Reset filters").first().click();
  await builder.getByRole("searchbox").fill(first);
  await button(results, "View " + first).press("Enter");
  const detail = page.getByRole("dialog", { name: first, exact: true });
  await expect(detail).toBeVisible();
  await button(detail, "Close").click();
  await button(builder, "Close deck builder").click();
  // A closed dialog leaves the page a moment later.
  await expect(page.getByLabel("Deck format")).toHaveCount(1);
  await page.getByLabel("Deck format").selectOption("leader");
  const supplied = pack.byFormat.leader[0], leader = pack.cards[supplied.deck.commandZone[0]].name;
  await button(page, "Edit a copy of " + supplied.name).click();
  await expect(zone(builder, "Command zone · 1")).toBeVisible();
  await button(builder, "Remove one " + leader + " from the command zone").click();
  await expect(zone(builder, "Command zone · 0")).toBeVisible();
  await button(builder, "Remove one " + leader + " from the main deck").hover();
  await button(builder, "Command zone · " + leader).click();
  await expect(zone(builder, "Command zone · 1")).toBeVisible();
  await expect(builder.locator(".db-status")).toContainText("Ready to play");
});

test("REQ-FMT-001: findings name their card, and an unfinished deck is saved but not played", async ({ page }) => {
  const builder = await open(page);
  // A fifth copy breaks a rule, and the finding opens the card. Of basic lands any number is legal.
  await expect(builder.locator(".db-status")).toContainText("Ready to play");
  // An animation that is cancelled, as when its element goes away, rejects `finished`. It is over too.
  await builder.evaluate((el) => Promise.allSettled(el.getAnimations({ subtree: true }).filter((a) => a.effect.getTiming().iterations < 9).map((a) => a.finished)).then(() => {}));
  const top = () => zone(builder, /^Main deck/).boundingBox().then((box) => box.y), before = await top();
  const limited = pack.decks[0].deck.main.map((row) => pack.cards[row.cardDefId]).find((c) => !c.typeLine.startsWith("Basic ")).name;
  await builder.getByRole("searchbox").fill(limited);
  for (let i = 0; i < 4; i++) await button(builder, "Add " + limited + " to the main deck").click();
  await expect(builder.locator(".db-status")).toContainText("Not ready to play");
  expect(await top(), "the rows stay under the pointer").toBe(before);
  await builder.getByText(/^Show what was found/).click();
  const finding = builder.locator(".db-finding").filter({ hasText: limited });
  await button(finding.first(), "Read " + limited).click();
  const detail = page.getByRole("dialog", { name: limited, exact: true });
  await expect(detail).toBeVisible();
  await button(detail, "Close").click();
  await builder.getByLabel("Deck name").fill("Half done");
  await button(builder, "Save deck").click();
  await expect(button(page, "Edit Half done")).toContainText("Not ready to play");
  await button(page, "Back to the main menu").click();
  await button(page, /^Play/).click();
  await expect(page.getByRole("radio", { name: /Half done/ })).toBeDisabled();
});

test("REQ-NFR-003: a draft outlives its deck, and deleting a deck keeps the choice on the play page", async ({ page }) => {
  const builder = await open(page), decks = page.getByRole("article");
  const save = async (name) => {
    await builder.getByLabel("Deck name").fill(name);
    await expect(builder.locator(".db-status")).toContainText("Ready to play");
    await button(builder, /^Save/).click();
    await expect(builder).toHaveCount(0);
  };
  const remove = async (name) => {
    await button(page, "Delete " + name).click();
    await button(page.getByRole("dialog"), "Delete").click();
    await expect(button(page, "Edit " + name)).toHaveCount(0);
  };
  await save("Older deck");
  await button(page, "Edit a copy of " + pack.decks[0].name).click();
  await save("Newer deck");
  await decks.filter({ has: button(page, "Edit Newer deck") }).getByRole("button", { name: "Play", exact: true }).click();
  await expect(button(page, /Start the match/)).toContainText("Newer deck");
  await button(page, "Back to the main menu").click();
  await button(page, /^Deck builder/).click();
  await remove("Older deck");
  await button(page, "Back to the main menu").click();
  await button(page, /^Play/).click();
  await expect(button(page, /Start the match/)).toContainText("Newer deck");
  await button(page, "Back to the main menu").click();
  await button(page, /^Deck builder/).click();
  await button(page, "Edit Newer deck").click();
  await builder.getByLabel("Deck name").fill("Kept work");
  await button(builder, "Close deck builder").click();
  await remove("Newer deck");
  await button(page, "Continue Kept work").click();
  await save("Kept work");
  await expect(button(page, "Edit Kept work")).toBeVisible();
  await expect(button(page, "Continue Kept work")).toHaveCount(0);
});

test("REQ-NFR-003: undo, basic lands, dragging, piles, a sample hand and the copied list", async ({ page, context, browserName }) => {
  if (browserName === "chromium") await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const builder = await open(page);
  const row = button(builder, "Remove one " + first + " from the main deck");
  await row.click();
  await page.keyboard.press("Control+z");
  await expect(zone(builder, "Main deck · " + count)).toBeVisible();
  await button(builder, "Redo").click();
  await expect(zone(builder, "Main deck · " + (count - 1))).toBeVisible();
  await button(builder, "Undo").click();
  await row.dragTo(zone(builder, "Sideboard · 0"));
  await expect(zone(builder, "Sideboard · 1")).toBeVisible();
  await expect(zone(builder, "Main deck · " + (count - 1))).toBeVisible();
  await button(builder, "Undo").click();
  await button(builder, "Suggest lands").click();
  await expect(zone(builder, /^Main deck · /)).toBeVisible();
  await builder.getByRole("radio", { name: "My deck" }).click();
  await expect(builder.getByRole("region", { name: "Deck as pictures" }).locator(".db-stack").first()).toBeVisible();
  await button(builder, "Sample hand").click();
  const hand = page.getByRole("dialog", { name: "Sample hand" });
  await expect(hand.locator(".db-stack")).toHaveCount(7);
  await button(hand, "Draw a card").click();
  await expect(hand.locator(".db-stack")).toHaveCount(8);
  await button(hand, "Close").click();
  if (browserName !== "chromium") return;
  await button(builder, "Copy list").click();
  await expect(button(builder, "Copied")).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toMatch(/^Name .+\n\nDeck\n\d+ /);
});

test("REQ-FMT-001: search order, typed searches, legality and suggested lands", async ({ page }) => {
  await mount(page);
  const got = await page.evaluate(async () => {
    const { Catalog, noFilters, suggestLands, statsOf, deckText, basicLands, coverOf } = await import("/src/ui/catalog.ts");
    const card = (id, name, typeLine, cost, more = {}) => ({
      id, name, typeLine, cost, colors: ["W", "U", "B", "R", "G"].filter((c) => cost.includes(c)), types: typeLine.split(" \u2014 ")[0].toUpperCase().split(" ").filter((t) => t !== "BASIC"),
      text: "", rarity: "common", power: null, toughness: null, landColors: [], token: false, ...more,
    });
    const cards = new Catalog([
      card("a", "Ember", "Instant", "{R}"), card("b", "Ember Fox", "Creature \u2014 Fox", "{1}{R}", { power: 2, toughness: 1 }), card("c", "Emberly Grown", "Sorcery", "{G}"),
      card("d", "Old Ember", "Artifact", "{4}"), card("e", "Remembered", "Creature \u2014 Elf", "{2}{G}{G}", { power: 4, toughness: 4, rarity: "rare" }),
      card("f", "Quiet Pool", "Enchantment", "{U}", { text: "Ember tokens draw a card." }), card("g", "Fire or Ash", "Sorcery", "{B}{R}"), card("h", "\u00c9lan Vital // Echo", "Creature \u2014 Elf", "{X}{W} // {5}", { power: 1, toughness: 1 }),
      card("m", "Red Rock", "Basic Land \u2014 Rock", "", { landColors: ["R"] }), card("n", "Green Rock", "Basic Land \u2014 Rock", "", { landColors: ["G"] }),
    ]);
    cards.learn({ formats: ["club"], cards: { a: "LF", b: "BF", c: "RP", d: "NF", e: "LU" } });
    const find = (text, more = {}) => { const { cards: found, odd } = cards.find({ ...noFilters(), legal: false, text, ...more }, "club"); return found.map((e) => e.id).join("") + (odd.length ? "?" + odd.join(" ") : ""); };
    const deck = { main: [{ cardDefId: "b", count: 20 }, { cardDefId: "e", count: 5 }], sideboard: [{ cardDefId: "c", count: 2 }], commandZone: [] };
    return {
      ember: find("ember"), type: find("t:elf mv<=1"), not: find("t:creature -t:elf"), either: find("(t:elf or t:fox) c:g"), name: find("fire or ash"), accent: find("elan"), odd: find("mv:many ember fox"),
      power: find("pow>=4"), rare: find("r>=rare"), identity: find("id:g t:sorcery"), only: find("", { colors: new Set(["R"]) }), any: find("", { colors: new Set(["R"]), only: false }), values: find("", { values: new Set([4]) }),
      legal: find("ember", { legal: true }), read: find("", { read: true, types: new Set(["SORCERY"]) }), typed: find("banned:club"),
      findings: cards.findings(deck, "club"), lands: suggestLands(deck.main, cards, 40), basics: Object.values(basicLands(cards, deck, "club")).map((e) => e.id),
      curve: statsOf(deck.main, cards).curve.map((c) => c.creatures).join(), text: deckText("Test", deck, cards, false), cover: coverOf(deck, cards)?.id,
    };
  });
  expect(got).toEqual({
    ember: "abcdef", type: "h", not: "b", either: "e", name: "g", accent: "h", odd: "b?mv:many",
    power: "e", rare: "e", identity: "c", only: "abm", any: "abgm", values: "ed",
    legal: "ace", read: "g", typed: "b",
    findings: [{ id: "b", text: "Banned in this format." }, { id: "c", text: "Restricted in this format: only one copy." }],
    lands: { W: 0, U: 0, B: 0, R: 10, G: 5 }, basics: ["m", "n"],
    curve: "0,0,20,0,5,0,0,0", text: "Name Test\n\nDeck\n20 Ember Fox\n5 Remembered\n\nSideboard\n2 Emberly Grown\n", cover: "e",
  });
});
