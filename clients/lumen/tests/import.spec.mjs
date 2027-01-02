// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// REQ-API-002, REQ-ING-008, REQ-CORE-004, REQ-NFR-003. Importing cards, keeping them, and the lines that the engine does not read.
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { createServer } from "vite";

const file = (name) => readFileSync(new URL("../public/data/" + name, import.meta.url));
const pack = JSON.parse(file("lumen.json"));
const FAST = "quality=low&ratio=0.25&steps=12";
const button = (root, name) => root.getByRole("button", { name, exact: typeof name === "string" });
const inUse = (page) => page.locator(".who small");

/** Holds the engine's work back while `window.hold` is true or names the worker, and answers for unread lines in `window.gaps`. */
function control() {
  const post = Worker.prototype.postMessage, waiting = [];
  Worker.prototype.postMessage = function (data, ...rest) {
    const send = () => post.call(this, data, ...rest);
    if (data?.method === "begin" && data.args[1] !== null && sessionStorage.getItem("holdStart")) window.hold = this;
    if (data?.method === "work" && (window.hold === true || window.hold === this)) return void waiting.push(send);
    if (data?.method === "gaps" && window.gaps) {
      const value = Object.fromEntries(Object.entries(window.gaps).filter(([id]) => data.args[0].includes(id)));
      return void queueMicrotask(() => this.dispatchEvent(new MessageEvent("message", { data: { id: data.id, value } })));
    }
    return send();
  };
  window.release = () => {
    window.hold = false;
    for (const send of waiting.splice(0)) send();
  };
}
async function open(page, query = "") {
  await page.goto("/?" + FAST + query);
  await page.locator("#loading").waitFor({ state: "detached", timeout: 120_000 });
}
async function choose(page, database = file("lumen.fpdb")) {
  const settings = button(page, /^Settings/);
  if (await settings.isVisible()) await settings.click();
  await page.getByLabel("Card database").setInputFiles({ name: "my_cards.fpdb", mimeType: "application/octet-stream", buffer: database });
  await page.getByLabel("Deck list").setInputFiles({ name: "decks.json", mimeType: "application/json", buffer: file("lumen.json") });
}
/** Reads or replaces what the browser keeps. The app has opened the storage before. */
const stored = (page, put) => page.evaluate((put) => new Promise((resolve, reject) => {
  const request = indexedDB.open("fineprint.lumen.collection", 1);
  request.onerror = () => reject(request.error);
  request.onupgradeneeded = () => request.result.createObjectStore("last");
  request.onsuccess = () => {
    const db = request.result, work = db.transaction("last", put ? "readwrite" : "readonly"), store = work.objectStore("last");
    const got = put ? store.put({ ...put, ...(put.database ? { database: new Uint8Array(put.database) } : {}) }, 0) : store.get(0);
    work.oncomplete = () => {
      db.close();
      const { label, receipt } = (put ? null : got.result) ?? {};
      resolve(label ? { label, receipt: typeof receipt } : null);
    };
    work.onabort = () => reject(work.error);
  };
}), put);
const KEPT = { label: "My Cards", receipt: "string" };

test.beforeEach(({ page }) => page.addInitScript(control));

test("REQ-NFR-003, REQ-API-002: an import shows its steps and progress and can be cancelled", async ({ page }) => {
  await open(page);
  await choose(page);
  await page.evaluate(() => { window.hold = true; });
  await button(page, "Import").focus();
  await page.keyboard.press("Enter");
  const steps = page.locator(".import-steps li"), bar = page.getByRole("progressbar", { name: "Import progress" });
  await expect(steps).toHaveText(["Reading the files", "Checking the file", "Reading the cards", "Checking the cards", "Trying out the cards", "Adding the cards", "Checking your decks"]);
  await expect(page.locator('.import-steps [aria-current="step"]')).toHaveText("Checking the file");
  await expect(steps.first()).toHaveClass("done");
  await expect(bar).toHaveAttribute("aria-valuemin", "0");
  await expect(bar).toHaveAttribute("aria-valuemax", String(file("lumen.fpdb").length));
  await expect(bar).toHaveAttribute("aria-valuenow", /^\d+$/);
  await expect(page.locator(".importing .lx-count")).toHaveText(/^0\.0 of 0\.\d MB$/);
  await expect(page.getByRole("status").filter({ hasText: "Step 2 of 7: Checking the file" })).toHaveCount(1);
  await expect(button(page, "Import")).toBeHidden();
  await expect(button(page, "Use the showcase set")).toBeDisabled();
  await expect(button(page, "Cancel")).toBeFocused();
  // It goes on without the settings.
  await button(page, "Back to the main menu").click();
  await button(page, /^Settings/).click();
  await expect(steps).toHaveCount(7);
  await button(page, "Cancel").click();
  await expect(steps.first()).toBeHidden();
  await expect(button(page, "Import")).toBeVisible();
  await expect(page.getByText("In use: Showcase set")).toBeVisible();
  expect(await stored(page)).toBeNull();
  await page.evaluate(() => window.release());
  await expect(page.getByText("In use: Showcase set")).toBeVisible();
});

test("REQ-API-002, REQ-NFR-003: imported cards are remembered until the showcase set is chosen", async ({ page }) => {
  await open(page);
  await choose(page);
  await button(page, "Import").click();
  await expect(page.getByText("In use: My Cards")).toBeVisible();
  await expect.poll(() => stored(page)).toEqual(KEPT);
  await page.reload();
  await page.locator("#loading").waitFor({ state: "detached", timeout: 120_000 });
  await expect(inUse(page)).toHaveText("My Cards");
  await button(page, /^Settings/).click();
  await expect(page.getByText("also forgets the cards you imported")).toBeVisible();
  await button(page, "Use the showcase set").click();
  await expect(page.getByText("In use: Showcase set")).toBeVisible();
  await expect.poll(() => stored(page)).toBeNull();
  await page.reload();
  await page.locator("#loading").waitFor({ state: "detached", timeout: 120_000 });
  await expect(inUse(page)).toHaveText("Showcase set");
});

test("REQ-ING-017: a card update renews the imported cards and keeps the saved decks", async ({ page }) => {
  const extra = (name) => ({ name, mimeType: "application/octet-stream", buffer: readFileSync(new URL("data/" + name, import.meta.url)) });
  const update = page.getByLabel("Card update"), note = page.locator(".card .alert[role=alert]");
  await open(page);
  await button(page, /^Settings/).click();
  // The showcase set takes none.
  await expect(update).toHaveCount(0);
  await choose(page, extra("earlier.fpdb").buffer);
  await button(page, "Import").click();
  await expect(page.getByText("In use: My Cards")).toBeVisible();
  await expect.poll(() => stored(page)).toEqual(KEPT);
  await button(page, "Back to the main menu").click();
  await button(page, /^Deck builder/).click();
  await button(page, "New deck").click();
  const builder = page.getByRole("dialog", { name: "Deck builder", exact: true });
  await builder.getByLabel("Deck name").fill("Kept deck");
  await button(builder, /^Add .* to the main deck/).first().click();
  await button(builder, "Save deck").click();
  await expect(builder).toHaveCount(0);
  await button(page, "Back to the main menu").click();
  await button(page, /^Settings/).click();
  await update.setInputFiles({ ...extra("lumen.fpup"), buffer: Buffer.from("no update") });
  await expect(note).toContainText("not a card update");
  await expect(page.getByText("In use: My Cards")).toBeVisible();
  await update.setInputFiles(extra("lumen.fpup"));
  await expect(note).toHaveText("1 card updated.");
  await expect(note).toHaveClass(/good/);
  await expect(page.getByText("In use: My Cards")).toBeVisible();
  await expect.poll(() => stored(page)).toEqual(KEPT);
  for (const again of [false, true]) {
    if (again) {
      await page.reload();
      await page.locator("#loading").waitFor({ state: "detached", timeout: 120_000 });
      await expect(inUse(page)).toHaveText("My Cards");
      await button(page, /^Settings/).click();
      await update.setInputFiles(extra("lumen.fpup"));
      await expect(note).toHaveText("Your cards already have this update.");
    }
    await button(page, "Back to the main menu").click();
    await button(page, /^Deck builder/).click();
    await expect(page.getByText("Kept deck").first()).toBeVisible();
    await button(page, "Back to the main menu").click();
    if (!again) await button(page, /^Settings/).click();
  }
});

test("REQ-ING-014: cards that are whole but do not open stay on the device", async ({ page }) => {
  await open(page);
  const whole = { label: "Whole", database: [...file("lumen.fpdb")], decks: "{}", receipt: null };
  await stored(page, whole);
  await page.reload();
  await page.locator("#loading").waitFor({ state: "detached", timeout: 120_000 });
  await expect(page.getByRole("alert")).toContainText("They are still on this device");
  await expect(inUse(page)).toHaveText("Showcase set");
  expect(await stored(page)).toEqual({ label: "Whole", receipt: "object" });
});

test("REQ-API-002: a damaged or partly cleared store falls back to the showcase set with a message", async ({ page }) => {
  await open(page);
  for (const record of [{ label: "Damaged", database: [1, 2, 3], decks: JSON.stringify(pack), receipt: "{}" }, { label: "Partly cleared", decks: "{}" }]) {
    await stored(page, record);
    await page.reload();
    await page.locator("#loading").waitFor({ state: "detached", timeout: 120_000 });
    await expect(page.getByRole("alert")).toContainText("Import the files again");
    await expect(inUse(page)).toHaveText("Showcase set");
    await expect.poll(() => stored(page)).toBeNull();
  }
});

test("REQ-NFR-003: a long start offers the showcase set and keeps the imported cards", async ({ page }) => {
  await open(page);
  await choose(page);
  await button(page, "Import").click();
  await expect.poll(() => stored(page)).toEqual(KEPT);
  await page.evaluate(() => sessionStorage.setItem("holdStart", "1"));
  await page.reload();
  const loading = page.locator("#loading");
  await expect(loading.getByRole("status")).toHaveText("Checking the file");
  await expect(loading.getByRole("progressbar")).toHaveAttribute("aria-valuenow", /^\d+$/);
  await expect(loading.getByRole("status").getByRole("button")).toHaveCount(0);
  await button(loading, "Start with the showcase set").click();
  await loading.waitFor({ state: "detached", timeout: 120_000 });
  await expect(inUse(page)).toHaveText("Showcase set");
  expect(await stored(page)).toEqual(KEPT);
  await page.evaluate(() => sessionStorage.removeItem("holdStart"));
  await page.reload();
  await loading.waitFor({ state: "detached", timeout: 120_000 });
  await expect(inUse(page)).toHaveText("My Cards");
});

test("REQ-API-002: cards that cannot be kept are used all the same", async ({ page }) => {
  await page.addInitScript(() => { IDBObjectStore.prototype.put = () => { throw new DOMException("No room", "QuotaExceededError"); }; });
  await open(page);
  await choose(page);
  await button(page, "Import").click();
  await expect(page.getByText("In use: My Cards")).toBeVisible();
  await expect(page.getByRole("alert")).toContainText("could not be kept on this device");
});

test("REQ-NFR-003: cards that arrive during a match wait until it is left", async ({ page }) => {
  await open(page, "&seed=5");
  await choose(page);
  await page.evaluate(() => { window.hold = true; });
  await button(page, "Import").click();
  await button(page, "Back to the main menu").click();
  await button(page, /^Play/).click();
  await button(page, /Start the match/).click();
  await expect(button(page, /Keep hand/)).toBeVisible();
  await page.evaluate(() => window.release());
  await expect(page.locator(".lx-toasts")).toContainText("when you leave the match");
  // The opening hand covers the menu of the match.
  await button(page, /Keep hand/).click();
  await button(page, "Match menu").click();
  await button(page, /Main menu/).click();
  await expect(inUse(page)).toHaveText("Showcase set");
  await button(page, /^Settings/).click();
  await expect(page.getByText("They will be used when you leave the match.", { exact: false }).first()).toBeVisible();
  await expect(button(page, "Cancel")).toBeEnabled();
  await button(page, "Back to the main menu").click();
  await button(page, /^Resume/).click();
  await button(page, "Match menu").click();
  await button(page, "Concede").click();
  await button(page, "Concede").last().click();
  await button(page.getByRole("dialog"), "Main menu").click();
  await expect(inUse(page)).toHaveText("My Cards");
  await expect.poll(() => stored(page)).toEqual(KEPT);
});

test("REQ-NFR-003: cards that arrive while the deck builder is open wait until it is left", async ({ page }) => {
  await open(page);
  const builder = page.getByRole("dialog", { name: "Deck builder", exact: true }), notice = builder.locator(".db-held").first();
  const draft = async (name) => {
    await choose(page);
    await page.evaluate(() => { window.hold = true; });
    await button(page, "Import").click();
    await button(page, "Back to the main menu").click();
    await button(page, /^Deck builder/).click();
    await button(page, "New deck").click();
    await builder.getByLabel("Deck name").fill(name);
    await page.evaluate(() => window.release());
    await expect(notice).toContainText("They will be used when you leave the deck builder.");
    await expect(builder.getByLabel("Deck name")).toHaveValue(name);
  };
  const leave = async () => {
    await button(builder, "Close deck builder").click();
    await expect(builder).toHaveCount(0);
    await button(page, "Back to the main menu").click();
  };
  await draft("First draft");
  await button(notice, "Cancel import").click();
  await expect(notice).toBeEmpty();
  await expect(builder.getByLabel("Deck name")).toHaveValue("First draft");
  await leave();
  await expect(inUse(page)).toHaveText("Showcase set");
  await draft("Second draft");
  await leave();
  await expect(inUse(page)).toHaveText("My Cards");
  await expect.poll(() => stored(page)).toEqual(KEPT);
});

const GAP = { status: "PARTIAL", knownGaps: [], faults: [], residue: [{ line: 0, text: "First line.\nSecond line.", tokens: [] }] };

test("REQ-ING-008: the play screen and the gallery name unread lines", async ({ page }) => {
  const id = pack.decks[0].deck.main[0].cardDefId, { name } = pack.cards[id];
  await open(page);
  await page.evaluate((gaps) => { window.gaps = gaps; }, { [id]: GAP });
  await button(page, /^Play/).click();
  const note = page.locator(".warning details");
  await expect(note.locator("summary")).toHaveText("1 card in these decks is not fully read. Its unread lines do nothing.");
  await expect(button(page, /Start the match/)).toBeEnabled();
  await expect(note.locator("ul")).toBeHidden();
  await note.locator("summary").click();
  await expect(note.locator("li b")).toHaveText(name);
  await expect(note.locator("li")).toContainText("Not read: “First line. Second line.”");
  await button(page, "Back to the main menu").click();
  await button(page, /^Gallery/).click();
  await page.getByRole("searchbox", { name: "Search cards" }).fill(name);
  await page.locator(`[data-id="${id}"]`).click();
  await expect(page.getByRole("dialog").locator(".unread")).toContainText("Not read: “First line. Second line.”");
});

/* ------------------------------------------------ the UI alone, without a scene */

let server;
test.beforeAll(async ({}, info) => {
  server = await createServer({
    logLevel: "error", cacheDir: info.outputPath("vite"), server: { hmr: false, host: "127.0.0.1", port: 0 },
  });
  await server.listen();
});
test.afterAll(() => server?.close());

async function fixture(page) {
  await page.route("**/fixture", (route) => route.fulfill({ contentType: "text/html", body: "<!doctype html><body></body>" }));
  await page.goto(server.resolvedUrls.local[0] + "fixture");
  await page.evaluate(async () => {
    const { createHud, createMenus } = await import("/src/ui/index.ts");
    const { restore } = await import("/src/game/store.ts");
    const deps = {
      sound: { sfx() {} }, artUrl: () => "", manaGlyph: () => document.createElementNS("http://www.w3.org/2000/svg", "svg"),
      portrait: async () => document.createElement("canvas"), battlefields: [], sleeves: [], companions: [],
    };
    const card = (name) => ({ id: "test." + name, name, cost: "", colors: [], types: ["ARTIFACT"], typeLine: "Artifact", text: "", power: null, toughness: null,
      basePower: null, baseToughness: null, rarity: "common", art: "", style: "standard", foil: false, landColors: [], token: false });
    Object.assign(window, { deps, card, createHud, createMenus, saved: restore() });
  });
}

test("REQ-CORE-004, REQ-ING-008: an enlarged card in a match shows its own unread lines and hints at no others", async ({ page }) => {
  await fixture(page);
  await page.evaluate(() => {
    window.hud = window.createHud(document.body, window.deps, {});
    window.hud.show();
    window.hud.inspect(window.card("Alpha"), { x: 20, y: 20 }, ["1", "2", "3", "4", "5", "6"], ["Head", "Not read: “One.\nTwo.”"]);
  });
  const peek = page.locator(".lx-inspect");
  await expect(peek.locator(".note")).toHaveText(["1", "2", "3", "4", "5", "Head", "Not read: “One. Two.”"]);
  expect(await peek.locator(".unread").last().evaluate((n) => getComputedStyle(n).whiteSpace)).toMatch(/pre-line|preserve-breaks/);
  await page.evaluate(() => window.hud.inspect(window.card("Beta"), { x: 20, y: 20 }, [], []));
  await expect(peek.locator(".side")).toHaveCount(0);

  // The sheet looks the lines up for each card that it shows.
  await page.evaluate(() => window.hud.zone("Exile", [window.card("Alpha"), window.card("Beta")], [], [["Not read: “One.”"], []]));
  await button(page, "Alpha").click();
  const sheet = page.locator(".lx-detail");
  await expect(sheet.locator(".unread li")).toHaveText(["Not read: “One.”"]);
  await button(sheet, "Next card").click();
  await expect(sheet.locator("h2")).toHaveText("Beta");
  await expect(sheet.locator(".unread")).toHaveCount(0);
  await expect(sheet).not.toContainText("Not fully read");
  await button(sheet, "Next card").click();
  await expect(sheet.locator(".unread")).toHaveCount(1);
  await button(sheet, "Close").click();
  await page.evaluate(() => window.hud.detail(window.card("Gamma"), ["Tapped"], []));
  await expect(sheet.locator(".notes")).toHaveText(["Tapped"]);
  await expect(sheet).not.toContainText("Not fully read");
});

test("REQ-NFR-003: an open pile shows which of its cards can be played, and plays them", async ({ page }) => {
  await fixture(page);
  await page.evaluate(() => {
    window.hud = window.createHud(document.body, window.deps, {});
    window.hud.show();
    window.played = [];
    window.hud.zone("Graveyard", ["Alpha", "Beta", "Gamma"].map(window.card), [], [], [null, () => window.played.push("Beta"), null]);
  });
  const pile = page.locator(".lx-zone"), detail = page.locator(".lx-detail");
  await expect(pile.locator(".playable")).toHaveCount(1);
  // The right button reads a card that a click would play.
  await button(pile, "Beta, Can be played").click({ button: "right" });
  await expect(detail.locator("h2")).toHaveText("Beta");
  await button(detail, "Close").click();
  expect(await page.evaluate(() => window.played)).toEqual([]);
  await button(pile, "Alpha").click();
  await expect(detail.locator("h2")).toHaveText("Alpha");
  await button(detail, "Close").click();
  await button(pile, "Beta, Can be played").click();
  await expect(pile).toHaveCount(0);
  expect(await page.evaluate(() => window.played)).toEqual(["Beta"]);
});

test("REQ-ING-008, REQ-NFR-003: a late answer for an earlier deck is dropped, and progress leaves the page alone", async ({ page }) => {
  await fixture(page);
  await page.evaluate((gap) => {
    const deck = (name) => ({ name, description: "", deck: { main: [], sideboard: [] } }), decks = [deck("Deck A"), deck("Deck B")];
    const { loadout, settings } = window.saved, answers = window.answers = [];
    window.gap = gap;
    window.menus = window.createMenus(document.body, window.deps, { preview() {}, loadout() {}, settings() {} });
    window.menus.show("play", {
      loadout: { ...loadout, deck: 0 }, settings, collection: "Fixture", resumable: false, decks, decksFor: () => ({ decks, defaults: [0, 1] }),
      formats: [{ id: "core-duel", name: "Duel", blurb: "", min: 2, max: 2 }], cards: [window.card("Alpha"), window.card("Beta")],
      gaps: { decks: (_format, choices) => new Promise((done) => answers.push({ choices, done })), cards: async () => ({}) },
    });
  }, GAP);
  await page.getByRole("radio", { name: /Deck B/ }).click();
  expect(await page.evaluate(() => window.answers.map((a) => a.choices))).toEqual([[0, 1], [1, 1]]);
  await page.evaluate(() => window.answers[1].done({ "test.Alpha": window.gap, "test.Beta": window.gap }));
  const note = page.locator(".warning summary");
  await expect(note).toHaveText("2 cards in these decks are not fully read. Those lines do nothing.");
  await page.evaluate(() => window.answers[0].done({ "test.Alpha": window.gap }));
  await page.evaluate(() => new Promise((done) => setTimeout(done)));
  await expect(note).toHaveText(/^2 cards/);

  await button(page, "Back to the main menu").click();
  await button(page, /^Settings/).click();
  const heading = page.getByRole("heading", { name: "Settings" }), mute = page.getByRole("slider").first();
  await heading.evaluate((n) => { n.dataset.mark = "same"; });
  await mute.focus();
  const at = (current, done, total) => page.evaluate(([current, done, total]) => window.menus.importing({ steps: ["Reading the cards", "Checking your decks"], current, done, total, unit: "cards" }, ""), [current, done, total]);
  const bar = page.getByRole("progressbar"), said = page.getByRole("status").filter({ hasText: "Step" });
  await at(0, 0, 0);
  await expect(bar).not.toHaveAttribute("aria-valuenow");
  await at(0, 12345, 36668);
  await expect(bar).toHaveAttribute("aria-valuenow", "12345");
  await expect(page.getByText("12,345 of 36,668 cards")).toBeVisible();
  await expect(said).toHaveText("Step 1 of 2: Reading the cards");
  await at(1, 1, 2);
  await expect(said).toHaveText("Step 2 of 2: Checking your decks");
  await expect(mute).toBeFocused();
  await expect(heading).toHaveAttribute("data-mark", "same");
});

test("REQ-ING-014, REQ-ING-017: the settings count the cards that wait for an update, and an update takes the note away", async ({ page }) => {
  await fixture(page);
  await page.evaluate(() => {
    const { loadout, settings } = window.saved;
    window.picked = [];
    window.menus = window.createMenus(document.body, window.deps, { preview() {}, loadout() {}, settings() {}, updateCollection: (file) => window.picked.push(file.name) });
    window.state = { loadout, settings, collection: "Fixture", aside: 1446, resumable: false, decks: [], decksFor: () => ({ decks: [], defaults: [] }), formats: [], cards: [] };
    window.menus.show("settings", window.state);
  });
  const note = page.getByText("1,446 cards need a card update for this version of Lumen.");
  await expect(note).toBeVisible();
  await page.getByLabel("Card update").setInputFiles({ name: "new.fpup", mimeType: "application/octet-stream", buffer: Buffer.from("x") });
  expect(await page.evaluate(() => window.picked)).toEqual(["new.fpup"]);
  await page.evaluate(() => {
    window.menus.update({ ...window.state, aside: 0 });
    window.menus.importing(null, "1,446 cards updated.", true);
  });
  await expect(note).toHaveCount(0);
  await expect(page.getByText("1,446 cards updated.")).toBeVisible();
  await page.evaluate(() => window.menus.update({ ...window.state, collection: "Showcase set", aside: null }));
  await expect(page.getByLabel("Card update")).toHaveCount(0);
});
