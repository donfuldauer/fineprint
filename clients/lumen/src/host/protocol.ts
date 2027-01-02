// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Answer, CardCatalog, CardView, ChoiceAdvice, Deck, DemoStackEntry, GameOver, ImportStepName, PendingChoice, UpdateSummary, View } from "@fineprint/wasm";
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
  /**
   * Cards this decision lets the viewer look at and that the view does not hold, by object id: from a
   * library, from another hand, or moved by the effect that is still at work. Left out when there are none.
   */
  revealed?: Record<string, CardView>;
  /** Those of `revealed` that lie beside the candidates but can't be chosen. */
  beside?: string[];
  /** For a choice of modes: place in the printed list and length of that list, one entry per label. */
  modePlaces?: [number, number][];
  /** Taps that would pay the cost, when the engine proposes no payment itself. Never sent by itself. */
  paymentPreview?: PaymentPreview;
  /**
   * Chosen modes of the stack objects whose announcement the view tells: the place of each in its
   * list, from 0, and the length of that list. Left out when there are none.
   */
  modes?: Record<string, [number, number][]>;
  /** The viewer may propose that everyone passes until the end of their turn, with passTurn(). */
  canPassTurn?: true;
  /** The last cancel() could not take the action back. */
  notCancelled?: true;
}
export interface PaymentPreview {
  answer: Answer;
  /** Permanents that would be tapped, in order. */
  sources: string[];
}
/** What the engine says about an answer before it is given. */
export interface Verdict {
  legal: boolean;
  /** The engine's own reasons. */
  failures: ({ kind: string } & Record<string, unknown>)[];
  /** Something the player may not see also counts. */
  redacted: boolean;
  invalidChoice: boolean;
}
/** `size` is the smallest main deck. */
export interface HostFormat { id: string; min: number; max: number; size: number }
/** Where an import stands. */
export interface LoadStep {
  step: ImportStepName;
  /** Bytes in VERIFY, cards in the other steps. `total` is 0 while unknown. */
  done: number;
  total: number;
  /** The steps of this import in order. They can change after VERIFY. */
  steps: ImportStepName[];
  /** Only with DONE. */
  formats?: HostFormat[];
  /** Only with DONE. Null when the next import of the same file must check everything. */
  receipt?: string | null;
  /** Only with DONE. Cards without abilities until an update brings a definition that this engine can use. */
  aside?: number;
  /** Only from begin() with an update. */
  update?: UpdateSummary;
  /** Only from begin() with an update that changed something: the database to keep from now on. */
  database?: Uint8Array;
}
export interface Preferences {
  autoPass: boolean;
  autoTap: boolean;
  /** Ask for the order of cards that go to a graveyard together. */
  orderGraveyard: boolean;
  /** No automatic pass while the player's own spell or ability is on top of the stack. */
  stopOwnSpell: boolean;
  /** No automatic pass in the end step. */
  stopEndStep: boolean;
}
export interface MatchRequest {
  format: string;
  seed: bigint;
  decks: Deck[];
  /** Seat that starts, from 0. Left to chance without it. */
  first?: number | null;
  seats: { human: boolean; difficulty: Difficulty }[];
  preferences: Partial<Preferences>;
}
/** One finding of the engine's deck check, word for word. */
export interface DeckIssue { code: string; severity: string; cardDefId: string | null; message: string }
/** What the engine cannot do yet for one card. */
export interface CardGaps { status: string; knownGaps: string[]; residue: Record<string, unknown>[]; faults: string[] }
export interface DeckCheck {
  valid: boolean;
  errors: DeckIssue[];
  warnings: DeckIssue[];
  /** By card id: cards of the deck with incomplete support. */
  gaps: Record<string, CardGaps>;
}
export interface HostApi {
  checkDeck(format: string, deck: Deck): DeckCheck;
  /** Begins an import. The cards in use stay until work() returns DONE. `receipt` comes from an earlier import of the same file on this device. `update` is a card update for it. */
  begin(database: Uint8Array, receipt: string | null, update?: Uint8Array): LoadStep;
  /** Goes on with the import for about this long. */
  work(milliseconds: number): LoadStep;
  /** A whole import in one call. */
  load(database: Uint8Array): { formats: HostFormat[] };
  /** What the engine cannot do yet for these cards. Cards that it can play in full are left out. */
  gaps(ids: string[]): Record<string, CardGaps>;
  /**
   * The words that the cards print for subtypes the engine knows by other names, by the engine's
   * name. Takes the printed subtypes of some cards by card id.
   */
  kinds(printed: Record<string, string[]>): Record<string, string>;
  /** Legality and status of every card of the database. */
  catalog(): CardCatalog;
  /** Would the engine accept these decks, one per seat? */
  valid(format: string, decks: Deck[]): boolean;
  create(request: MatchRequest): Frame;
  next(): Frame;
  answer(response: Answer): Frame;
  cancel(): Frame;
  /** Proposes that everyone passes until the turn ends. The other players accept it or stop it earlier. */
  passTurn(): Frame;
  reveal(): Frame;
  concede(): Frame;
  legal(response: Answer): Verdict;
  /** A missing key counts as its default. */
  preferences(p: Partial<Preferences>): void;
  replay(): Uint8Array;
}
export type Call = { [K in keyof HostApi]: { id: number; method: K; args: Parameters<HostApi[K]> } }[keyof HostApi];
export type Reply = { id: number; value: unknown } | { id: number; error: string };
