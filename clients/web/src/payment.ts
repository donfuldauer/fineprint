// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { choiceAdvice, type Answer, type Integer, type PendingChoice, type RulesEngine } from "@fineprint/wasm";

type Payment = Extract<PendingChoice, { choiceType: "PAY_MANA_AND_COSTS" }>;

// REQ-CAST-001, REQ-API-002. The user authorizes at most one round of taps
// and one payment for the same spell. The engine decides how and whether
// to pay at each prompt. Leave all other choices to the player.
export function payDroppedSpell(
  engine: RulesEngine,
  session: Integer,
  chooser: Integer,
  submit: (q: Payment, answer: Answer) => void,
) {
  const first = engine.getPendingChoice(session);
  if (first?.choiceType !== "PAY_MANA_AND_COSTS" || first.chooser !== chooser ||
      first.hidden || first.reason.source == null) return;
  const { payment } = choiceAdvice(engine, session, chooser, first.requestId);
  if (!payment || typeof payment !== "object" || !("payCosts" in payment)) return;
  submit(first, payment);
  if (payment.payCosts.auto_pay) return;

  const next = engine.getPendingChoice(session);
  if (next?.choiceType !== "PAY_MANA_AND_COSTS" || next.chooser !== chooser ||
      next.hidden || next.requestId === first.requestId || !next.payload.autoPay ||
      next.reason.source !== first.reason.source || next.payload.lockedTotal !== first.payload.lockedTotal) return;
  const followup = choiceAdvice(engine, session, chooser, next.requestId).payment;
  if (followup && typeof followup === "object" && "payCosts" in followup &&
      followup.payCosts.auto_pay) submit(next, followup);
}
