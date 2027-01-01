// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Deck } from "@fineprint/wasm";
import type { DeckListing, FormatInfo } from "../ui/contract";
import { words, type Pack } from "./pack";

const TEXT: Record<string, [string, string]> = {
  "core-duel": ["Duel", "Two players, twenty life. The classic."],
  "frontier-duel": ["Frontier Duel", "A duel under the frontier deck rules."],
  "open-duel": ["Open Duel", "A duel with the widest card pool."],
  "heritage-duel": ["Heritage Duel", "A duel under the heritage deck rules."],
  "archive-duel": ["Archive Duel", "A duel under the archive deck rules."],
  multiplayer: ["Free-for-all", "Everyone for themselves. Three seats or more."],
  leader: ["Leader", "Your leader waits in the command zone. Leader damage is tracked."],
  "short-leader": ["Short Leader", "Leader rules with a quicker life total."],
  "spell-leader": ["Spell Leader", "A leader and a signature spell, both in the command zone."],
  "paired-teams": ["Paired Teams", "Two against two with a shared turn and life total."],
  "raid-boss": ["Raid Boss", "Seat 1 runs the schemes. The others stand together."],
  "world-tour": ["World Tour", "A deck of worlds bends the rules. Roll the planar die."],
  persona: ["Persona", "An avatar changes your starting hand and life."],
  intrigue: ["Intrigue", "Secret agendas are chosen before the first hand."],
  carnival: ["Carnival", "Venues to visit and stickers to earn."],
  digital: ["Digital", "Generated cards and private choices."],
  subgame: ["Subgame", "A game inside the game can take over the table."],
  ante: ["Ante", "Cards at stake, visible to all. Only this local game is affected."],
};
export function describe(f: { id: string; min: number; max: number; size: number }): FormatInfo {
  const [name, blurb] = TEXT[f.id] ?? [words(f.id), "Rules preset supplied by the engine."];
  return { ...f, name, blurb };
}

const same = (a: DeckListing, b: DeckListing) => a.name === b.name && JSON.stringify(a.deck) === JSON.stringify(b.deck);
/** Decks for a format without repeats, and which one each seat starts with. Both can be empty. */
export function decksFor(pack: Pack, format: string) {
  const listings = pack.fit?.get(format) ?? pack.byFormat?.[format] ?? pack.decks;
  const decks = listings.filter((d, i) => listings.findIndex((x) => same(x, d)) === i);
  decks.push(...pack.saved?.get(format) ?? []);
  return { decks, defaults: listings.map((d) => decks.findIndex((x) => same(x, d))) };
}
/** Decks as the engine wants them. The first raid seat always holds the schemes. */
export function seatDecks(pack: Pack, format: string, choices: number[]): Deck[] {
  const { decks } = decksFor(pack, format);
  const chosen = choices.map((i) => decks[i]?.deck ?? decks[0]?.deck ?? { main: [], sideboard: [] });
  if (format !== "raid-boss") return chosen;
  const schemes = decks.find((d) => d.deck.commandZone?.length)?.deck.commandZone;
  return chosen.map((d, i) => ({ ...d, commandZone: i === 0 ? schemes : [] }));
}
