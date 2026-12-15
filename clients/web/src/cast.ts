// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  RulesEngine,
  type Answer,
  type Integer,
  type PendingChoice,
  type PlayerAction,
  type StepResult,
} from "@fineprint/wasm";

type Match = { engine: RulesEngine; session: Integer };
type Input = "bot" | { concede: Integer } | { chooser: Integer; action: PlayerAction };
type Recorder = (step: StepResult, choice: PendingChoice) => void;

function restore(state: Uint8Array, database: Uint8Array): Match {
  const engine = new RulesEngine();
  try {
    const report = engine.registerCardDatabase(database);
    if (report.rejected.length) throw new Error(report.rejected[0].reason);
    return { engine, session: engine.deserializeState(state) };
  } catch (err) {
    engine.free();
    throw err;
  }
}

// REQ-CAST-001. The live engine is authoritative and is never replaced. At
// most one other engine exists. It follows accepted inputs until it is used
// to try a cast, then stays ahead until commitment or disposal.
export class CastMirror {
  private readonly live: Match;
  private initial?: Uint8Array;
  private readonly history: Input[] = [];
  private copy?: Match;
  private temporary = false;
  private readonly pending: { choice: PendingChoice; response: Answer }[] = [];

  constructor(
    engine: RulesEngine,
    session: Integer,
    private readonly database: Uint8Array,
    private readonly seed: Integer,
  ) {
    this.live = { engine, session };
    try {
      this.initial = engine.serializeState(session);
      this.copy = restore(this.initial, database);
    } catch {
      // Optional acceleration. A cast can still request an isolated snapshot.
      this.invalidate();
    }
  }

  get draft() {
    return this.pending.length ? this.copy : undefined;
  }

  private invalidate() {
    this.copy?.engine.free();
    this.copy = undefined;
    this.temporary = false;
    this.pending.length = 0;
  }

  cancel() {
    if (this.draft) this.invalidate();
  }

  dispose() {
    this.invalidate();
    this.initial = undefined;
    this.history.length = 0;
  }

  private apply({ engine, session }: Match, input: Input) {
    if (input === "bot") return engine.demoBotStep(session, this.seed);
    if ("concede" in input) return engine.concede(session, input.concede);
    return engine.submitAction(session, input.chooser, input.action);
  }

  private accept(input: Input, alreadyTried = false) {
    const step = this.apply(this.live, input);
    // Keep only inputs, never views. Beyond the normal match safety limit,
    // use one-off snapshots for any subsequent cast.
    if (this.initial && this.history.length < 100_000) this.history.push(input);
    else {
      this.initial = undefined;
      this.history.length = 0;
    }
    if (this.copy && !alreadyTried) {
      try {
        this.apply(this.copy, input);
      } catch {
        // A failed sync must never turn an accepted action into a retry.
        this.invalidate();
      }
    }
    return step;
  }

  botStep() {
    return this.accept("bot");
  }

  concede(player: Integer) {
    // A failed concession must leave an outstanding proposal usable.
    const drafting = !!this.draft;
    this.accept({ concede: player }, drafting);
    if (drafting) this.invalidate();
  }

  private begin() {
    const state = this.live.engine.serializeState(this.live.session);
    try {
      if (!this.copy && this.initial) {
        // After cancellation, replay once on demand. Bot randomness belongs
        // to a session, so reproduce the seeded calls from the very start.
        this.copy = restore(this.initial, this.database);
        for (const input of this.history) this.apply(this.copy, input);
      }
      if (this.copy) {
        const bytes = this.copy.engine.serializeState(this.copy.session);
        if (bytes.length === state.length && bytes.every((b, i) => b === state[i])) return;
      }
    } catch {
      // Fall through to a fresh, single-use copy of the current state.
    }
    this.invalidate();
    this.copy = restore(state, this.database);
    this.temporary = true;
  }

  answer(choice: PendingChoice, response: Answer, record: Recorder) {
    const input = { chooser: choice.chooser, action: { requestId: choice.requestId, response } };
    if (!this.draft) {
      if (choice.choiceType !== "PRIORITY_ACTION" ||
          typeof response !== "object" || !("initiateCast" in response)) {
        record(this.accept(input), choice);
        return;
      }
      this.begin();
    }
    try {
      const step = this.apply(this.copy!, input);
      this.pending.push({ choice, response });
      const next = step.pending;
      // Leave payment (including native cancellation), chooser changes and
      // everything beyond the announcement to the live engine.
      if (next && !step.gameOver && !step.events.length &&
          next.chooser === choice.chooser && !next.hidden &&
          (next.choiceType === "CHOOSE_MODES" ||
            next.choiceType === "CHOOSE_COSTS_AND_X" ||
            next.choiceType === "CHOOSE_TARGETS" ||
            next.choiceType === "DIVIDE_VALUE")) return;

      for (const { choice: q, response } of this.pending) {
        const action = { requestId: q.requestId, response };
        record(this.accept({ chooser: q.chooser, action }, true), q);
      }
      this.pending.length = 0;
      if (this.temporary) this.invalidate();
    } catch (err) {
      // Never reapply a successfully committed prefix after a partial failure.
      this.invalidate();
      throw err;
    }
  }
}
