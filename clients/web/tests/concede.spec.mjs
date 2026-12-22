// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { test, expect } from "@playwright/test";
import { build } from "vite";

// The starter decks do not reliably reach a multiplayer combat before a concession.
// Run the real table over an engine with one attack that departs with Player 1.
const wasm = `
  export class RulesEngine {
    state = { gone: false, request: 1 };
    registerCardDatabase() { return { rejected: [] }; }
    serializeState() { return new TextEncoder().encode(JSON.stringify(this.state)); }
    deserializeState(bytes) {
      this.state = JSON.parse(new TextDecoder().decode(bytes));
      return 1;
    }
    free() {}
    getGameOver() { return null; }
    getPendingChoice() {
      return {
        requestId: this.state.request, chooser: this.state.gone ? 2 : 1, hidden: false,
        choiceType: "PRIORITY_ACTION", reason: {}, payload: { canPass: true, actions: [] },
      };
    }
    getPlayerView(_, viewer) {
      const { gone } = this.state;
      const attacker = {
        objectId: "OBJ_7", cardDefId: "test.attacker", name: "Attacker",
        controllerId: "PLAYER_1", ownerId: "PLAYER_1", markedDamage: 0,
        status: { faceDown: false }, counters: {}, attachments: [],
        combatState: { attacking: "PLAYER_3", blocking: [], blocked: null },
      };
      return {
        viewerId: viewer === "SPECTATOR" ? null : "PLAYER_" + viewer, stateHash: "",
        turnInfo: { turnNumber: 1, step: "DECLARE_ATTACKERS" },
        players: [1, 2, 3].map((i) => ({
          playerId: "PLAYER_" + i, life: 20, inGame: i !== 1 || !gone,
          manaPool: [], handCount: 0, libraryCount: 0,
        })),
        zones: {
          battlefield: gone ? [] : [attacker], stack: [], command: [], exile: [],
          graveyards: { PLAYER_1: [], PLAYER_2: [], PLAYER_3: [] },
          hands: { PLAYER_1: [], PLAYER_2: [], PLAYER_3: [] },
          libraries: { PLAYER_1: {}, PLAYER_2: {}, PLAYER_3: {} },
        },
      };
    }
    step() {
      this.state.request++;
      return { events: [], pending: this.getPendingChoice(), gameOver: null };
    }
    concede() {
      this.state.gone = true;
      return this.step();
    }
    submitAction() { return this.step(); }
  }
  export const demoStack = () => [];
  export const choiceAdvice = () => ({ passWindow: null });
`;

test("REQ-API-002 · a concession updates the combat report for the next player", async ({ page }) => {
  const bundle = await build({
    configFile: false, publicDir: false, logLevel: "error",
    plugins: [{
      name: "synthetic-engine", enforce: "pre",
      resolveId: (id) => (id === "@fineprint/wasm" ? "\0engine" : undefined),
      load: (id) => (id === "\0engine" ? wasm : undefined),
      // Expose the engine that the table's own snapshots also use.
      transform: (code, id) => (id.endsWith("/src/table.ts")
        ? code + '\nexport { RulesEngine } from "@fineprint/wasm";' : undefined),
    }],
    build: {
      write: false,
      lib: { entry: "src/table.ts", formats: ["iife"], name: "Table" },
    },
  });
  const { output } = Array.isArray(bundle) ? bundle[0] : bundle;
  await page.setContent("<main id=app></main>");
  await page.addScriptTag({ content: output.find((item) => item.type === "chunk").code });
  page.on("dialog", (dialog) => dialog.accept());
  await page.evaluate(() => Table.play({
    app: document.querySelector("#app"), engine: new Table.RulesEngine(), database: new Uint8Array(),
    session: 1, players: [1, 2, 3], humans: new Set([1, 2]), seed: 1, format: "test",
    info() {}, restart() {}, pack: {},
  }));
  const button = (name) => page.getByRole("button", { name, exact: true });
  await button("Show my hand").click();
  await button("Concede").click();
  await button("Show my hand").click();
  await expect(page.locator(".combat-outcome")).toContainText("left the battlefield");
});
