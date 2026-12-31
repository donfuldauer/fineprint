// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Deck } from "@fineprint/wasm";
import type { BestOf, DeckListing } from "../ui/contract";

/** A match of one or more games between the same players. */
export interface Series {
  bestOf: BestOf;
  /** Seed of the first game. The names of the computer players follow it. */
  seed: bigint;
  /** What each seat chose, for names and pictures. */
  listings: DeckListing[];
  /** The decks at the start of the match, and as they are now after sideboarding. */
  original: Deck[];
  decks: Deck[];
  /** Games won by each seat. */
  wins: number[];
  /** Number of the game on the table, from 1. */
  game: number;
  /** Seat that decides who starts the next game: the loser of the last one that had a winner. */
  chooser: number | null;
  /** Seat that starts the game on the table. Null leaves it to chance. */
  first: number | null;
}

/** Only two seats can play more than one game. */
export const newSeries = (bestOf: BestOf, seed: bigint, listings: DeckListing[], decks: Deck[]): Series => ({
  bestOf: decks.length === 2 ? bestOf : 1, seed, listings, original: decks, decks: [...decks],
  wins: decks.map(() => 0), game: 1, chooser: null, first: null,
});

/** Another game follows. A drawn game counts for nobody and is played again. */
export const goesOn = (s: Series) => s.bestOf > 1 && Math.max(...s.wins) * 2 < s.bestOf;

/** Notes the end of a game. */
export function record(s: Series, winners: number[]) {
  if (s.bestOf === 1 || winners.length !== 1) return;
  s.wins[winners[0]]++;
  s.chooser = 1 - winners[0];
}

/** The score in words. `me` is the seat of the only person at the table, if there is one. */
export function score(s: Series, names: string[], me: number | null): string {
  const left = me ?? 0, [a, b] = [s.wins[left], s.wins[1 - left]];
  if (a === b) return `The match is tied ${a}–${b}`;
  const lead = a > b ? left : 1 - left, over = !goesOn(s), mine = lead === me;
  const games = `${Math.max(a, b)}–${Math.min(a, b)}`;
  return `${mine ? "You" : names[lead]} ${over ? (mine ? "win" : "wins") + " the match" : mine ? "lead" : "leads"} ${games}`;
}
