// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Shared Node and browser conformance script. Only the public npm API is used.
import init, { RulesEngine } from "../dist/index.js";
function check(condition, message) {
  if (!condition) throw new Error(message);
}
function rejects(f) {
  try {
    f();
  } catch (error) {
    check(error instanceof Error, "exception type");
    return;
  }
  throw new Error("accepted invalid input");
}
export async function exercise({ cards, bytes, hashes }) {
  await init();
  const e = new RulesEngine();
  try {
    check(e.getEngineInfo().cardCoverage.cardsTotal === 0, "empty registry");
    rejects(() => e.registerCardDatabase(new Uint8Array([42])));
    rejects(() => e.beginCardDatabase(new Uint8Array([42])));
    rejects(() => e.continueCardDatabase(1));
    rejects(() => e.updateCardDatabase(new Uint8Array([42])));
    rejects(() => e.pendingCardDatabase());
    e.cancelCardDatabase();
    check(
      e.registerCardDefinitions(cards).accepted.length === 2,
      "registration",
    );
    check(
      e.getCardDefinition(cards[0].cardDefId).definitionHash ===
        cards[0].definitionHash,
      "definition",
    );
    check(e.registerCardOverrides([]).rejected.length === 0, "overrides");
    check(Array.isArray(e.getCardSupportReport()), "support");
    check(e.getCardCatalog().cards[cards[0].cardDefId].length === e.getCardCatalog().formats.length + 1, "catalog");
    const wire = Uint8Array.from(bytes);
    const loaded = e.loadReplayLog(wire);
    check(
      !loaded.drift.length && loaded.appliedActions + 1 === hashes.length,
      "strict checkpoint replay",
    );
    check(loaded.stateHash === hashes.at(-1), "final native hash");
    const prefix = e.loadReplayLog(wire, 1);
    check(prefix.stateHash === hashes[1], "prefix hash");
    rejects(() => e.loadReplayLog(wire, -1));
    rejects(() => e.loadReplayLog(wire.slice(1)));
    const format = e.getFormats().find((f) => f.formatId === "core-duel");
    format.banlistRef = null;
    format.deck.minMain = 8;
    format.startingHandSize = 5;
    format.startingLife = 2;
    const deck = {
      main: cards.map((c) => ({ cardDefId: c.cardDefId, count: 4 })),
      sideboard: [],
    };
    check(e.validateDeck(deck, format).valid, "deck");
    const config = { format, decks: [deck, deck] };
    rejects(() => e.createMatch(config, Number.MAX_SAFE_INTEGER + 1));
    rejects(() => e.createMatch(config, 2n ** 64n));
    const seed = 2n ** 64n - 1n;
    const id = e.createMatch(config, seed);
    const seats = e.getPlayers(id);
    const q = e.getPendingChoice(id);
    check(seats.length === 2 && seats.includes(q.chooser), "seat choice");
    const view = e.getPlayerView(id, q.chooser);
    const spectator = e.getPlayerView(id, "SPECTATOR");
    check(
      view.viewerId === `PLAYER_${q.chooser}` && spectator.viewerId === null,
      "viewer",
    );
    check(
      Object.values(spectator.zones.hands)
        .flat()
        .every((c) => !("objectId" in c)),
      "private hand",
    );
    const omniscient = e.getOmniscientState(id);
    check(view.stateHash === omniscient.stateHash, "same state");
    const action = { requestId: q.requestId, response: q.defaultOnTimeout };
    rejects(() =>
      e.submitAction(
        id,
        seats.find((p) => p !== q.chooser),
        action,
      ),
    );
    e.setPlayerYields(id, q.chooser, { autoPassUntil: null });
    const initial = e.getDomainEvents(id, "SPECTATOR");
    check(
      initial.some((item) => item.type === "CardsDrawnEvent") &&
        !JSON.stringify(initial).includes("OBJ_"),
      "opening draws stay private",
    );
    const step = e.submitAction(id, q.chooser, action);
    check(step.domainEvents[0].type === "ChoiceMadeEvent", "decision event");
    rejects(() => e.submitAction(id, q.chooser, action));
    const save = e.serializeState(id);
    const restored = e.deserializeState(save);
    check(
      e.getPlayerView(restored, "SPECTATOR").stateHash ===
        e.getPlayerView(id, "SPECTATOR").stateHash,
      "restore",
    );
    rejects(() => e.deserializeState(save.slice(0, -1)));
    const fork = e.forkMatch(id);
    e.concede(fork, seats[0]);
    check(
      e.getGameOver(fork).winners[0] === seats[1] && !e.getGameOver(id),
      "independent fork",
    );
    e.submitTimeout(restored, e.getPendingChoice(restored).chooser);
    for (let i = 0; i < 512 && !e.getGameOver(id); ++i) e.botStep(id, 123n);
    check(e.getGameOver(id) && !e.getPendingChoice(id), "complete bot game");
    const result = e.loadReplayLog(e.exportReplayLog(id));
    check(
      result.stateHash === e.getPlayerView(id, "SPECTATOR").stateHash,
      "round trip",
    );
    return loaded.stateHash;
  } finally {
    e.free();
  }
}
