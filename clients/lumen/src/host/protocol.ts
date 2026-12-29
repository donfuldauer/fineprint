// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Answer, ChoiceAdvice, Deck, DemoStackEntry, GameOver, PendingChoice, View } from "@fineprint/wasm";
import type { Difficulty } from "../ui/contract";

export type DomainEvent = Record<string, unknown> & { type: string };

/**
 * One moment of the match as the current viewer may see it. The worker never sends another
 * seat's view, request or events, so nothing private reaches the page (REQ-CORE-004).
 */
export interface Frame {
  seq: number;
  view: View;
  events: DomainEvent[];
  stack: DemoStackEntry[];
  /** human: `pending` waits for an answer. auto: call next(). handoff: call reveal(). */
  mode: "human" | "auto" | "handoff" | "over";
  /** Seat that must act. */
  chooser: string | null;
  pending: PendingChoice | null;
  advice: ChoiceAdvice | null;
  over: GameOver | null;
  /** The spell a human is announcing, and whether it can still be taken back. */
  casting: string | null;
  canCancel: boolean;
  decisions: number;
}
export interface HostFormat { id: string; min: number; max: number }
export interface Preferences { autoPass: boolean; autoTap: boolean }
export interface MatchRequest {
  format: string;
  seed: bigint;
  decks: Deck[];
  seats: { human: boolean; difficulty: Difficulty }[];
  preferences: Preferences;
}
export interface DeckCheck {
  valid: boolean;
  errors: string[];
  warnings: string[];
}
export interface HostApi {
  checkDeck(format: string, deck: Deck): DeckCheck;
  load(database: Uint8Array): { formats: HostFormat[] };
  /** Would the engine accept these decks, one per seat? */
  valid(format: string, decks: Deck[]): boolean;
  create(request: MatchRequest): Frame;
  next(): Frame;
  answer(response: Answer): Frame;
  cancel(): Frame;
  reveal(): Frame;
  concede(): Frame;
  legal(response: Answer): boolean;
  preferences(p: Preferences): void;
  replay(): Uint8Array;
}
export type Call = { [K in keyof HostApi]: { id: number; method: K; args: Parameters<HostApi[K]> } }[keyof HostApi];
export type Reply = { id: number; value: unknown } | { id: number; error: string };
