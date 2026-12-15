// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { RulesEngine, type Answer, type Integer, type PendingChoice } from "@fineprint/wasm";

// REQ-CAST-001. Explore a human's announcement on a disposable copy. Neither
// abandoning it nor accepting it replaces the live session or its bot stream.
export class CastDraft {
  readonly engine = new RulesEngine();
  readonly session: Integer;
  readonly answers: { choice: PendingChoice; response: Answer }[] = [];

  constructor(state: Uint8Array, database: Uint8Array) {
    try {
      const report = this.engine.registerCardDatabase(database);
      if (report.rejected.length) throw new Error(report.rejected[0].reason);
      this.session = this.engine.deserializeState(state);
    } catch (err) {
      this.engine.free();
      throw err;
    }
  }

  // Payment (including its native cancellation), a change of chooser, or
  // anything beyond the announcement must be handled by the live engine.
  stillChoosing(choice: PendingChoice, response: Answer): boolean {
    const step = this.engine.submitAction(this.session, choice.chooser, {
      requestId: choice.requestId,
      response,
    });
    this.answers.push({ choice, response });
    const next = step.pending;
    return !!next && !step.gameOver && !step.events.length &&
      next.chooser === choice.chooser && !next.hidden &&
      (next.choiceType === "CHOOSE_MODES" ||
        next.choiceType === "CHOOSE_COSTS_AND_X" ||
        next.choiceType === "CHOOSE_TARGETS" ||
        next.choiceType === "DIVIDE_VALUE");
  }
}
