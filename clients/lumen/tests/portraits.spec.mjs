// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The portraits belong to Lumen: cards without illustrations must not change what can be chosen.
import { expect, test } from "@playwright/test";
import { createServer } from "vite";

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
}

test("every portrait is offered and painted with imported cards", async ({ page }) => {
  await fixture(page);
  const names = await page.evaluate(async () => {
    await import("/src/ui/index.ts");
    const { createMenus } = await import("/src/ui/menus.ts");
    const { readPack, printed } = await import("/src/game/pack.ts");
    const { restore, save } = await import("/src/game/store.ts");
    const { PORTRAITS } = await import("/src/portraits.ts");
    const pack = readPack({ decks: [{ name: "Own deck", deck: { main: [{ cardDefId: "own.a", count: 60 }], sideboard: [] } }],
      cards: { "own.a": { name: "Somebody", types: ["Creature"], rarity: "mythic" }, "own.b": { name: "Anybody", types: ["Creature"], rarity: "rare" } } });
    const saved = restore();
    const menus = createMenus(document.body, {
      sound: { sfx() {} }, artUrl: (slug) => `/art/${slug}.webp`, manaGlyph: () => document.createElement("span"),
      portrait: async () => document.createElement("canvas"), battlefields: [], sleeves: [], companions: [],
    }, { preview() {}, loadout: (loadout) => save({ ...saved, loadout }) });
    menus.show("cosmetics", { ...saved, collection: "Fixture", formats: [], decks: pack.decks, decksFor: () => pack.decks,
      cards: Object.keys(pack.cards).map((id) => printed(id, pack)), resumable: false });
    return PORTRAITS.map((p) => p.name);
  });
  const faces = page.getByRole("radiogroup", { name: "Portrait" }).getByRole("radio");
  await expect(faces).toHaveText(names);
  for (const face of await faces.all()) {
    await face.scrollIntoViewIfNeeded();
    await expect(face.locator(".lx-art")).toHaveClass(/ready/);
  }
  await faces.filter({ hasText: "Ember Fox" }).click();
  await expect(faces.filter({ hasText: "Ember Fox" })).toHaveAttribute("aria-checked", "true");
  const kept = () => page.evaluate(async () => (await import("/src/game/store.ts")).restore().loadout.avatar);
  expect(await kept()).toBe("ember_fox");
  // What an older version stored for a card without an illustration.
  await page.evaluate(() => {
    for (const [key, text] of Object.entries(localStorage)) localStorage.setItem(key, text.replace("ember_fox", "gone"));
  });
  expect(await kept()).toBe("ixaru");
});

test("everyone at the table has a face of their own", async ({ page }) => {
  await fixture(page);
  const picked = await page.evaluate(async () => {
    const { freePortrait, PORTRAITS } = await import("/src/portraits.ts");
    const all = PORTRAITS.map((p) => p.id);
    return {
      hero: freePortrait(["ixaru", "ash_smith"], new Set()), taken: freePortrait(["ixaru", "ash_smith"], new Set(["ixaru"])),
      unknown: freePortrait(["", undefined, "gone"], new Set(all.slice(0, 3))), fourth: all[3],
    };
  });
  expect(picked).toEqual({ hero: "ixaru", taken: "ash_smith", unknown: picked.fourth, fourth: picked.fourth });
});
