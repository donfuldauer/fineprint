// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Answer, Integer, ManaCost, PendingChoice, RulesEngine } from "@fineprint/wasm";

// These are the fixed intrinsic taps in api/host/play.rs. Other offered
// activations can include additional costs such as a sacrifice.
const taps = new Set([
  "intrinsic:Plains", "intrinsic:Island", "intrinsic:Swamp",
  "intrinsic:Mountain", "intrinsic:Forest",
]);

export const isManaTap = (abilityId: string) => taps.has(abilityId);

const colors: Record<string, keyof ManaCost> = {
  W: "white", U: "blue", B: "black", R: "red", G: "green", C: "colorless", S: "snow",
};

// The payment request supplies a display string. Accept only a complete
// sequence of supported mana symbols. Life and other costs require the UI.
function manaOnly(text: string): ManaCost | undefined {
  const cost: Partial<Record<keyof ManaCost, number>> = {};
  let consumed = 0;
  for (const [token, symbol] of text.matchAll(/\{(\d+|[WUBRGCS])\}/gy)) {
    const key = colors[symbol] ?? "generic";
    const count = (cost[key] ?? 0) + (key === "generic" ? Number(symbol) : 1);
    if (!Number.isSafeInteger(count)) return;
    cost[key] = count;
    consumed += token.length;
  }
  if (consumed && consumed === text.length) return cost;
}

type Payment = Extract<PendingChoice, { choiceType: "PAY_MANA_AND_COSTS" }>;

function mandatory(q: PendingChoice | null, chooser: Integer): q is Payment {
  return q?.choiceType === "PAY_MANA_AND_COSTS" && q.chooser === chooser &&
    !q.hidden && q.reason.source != null && q.payload.cancellable &&
    !q.payload.optional && !q.payload.methods.length;
}

// REQ-CAST-001, REQ-API-002. A drop authorizes at most one round of taps
// followed by payment for that spell. All other prompts remain interactive.
export function payDroppedSpell(
  engine: RulesEngine,
  session: Integer,
  chooser: Integer,
  submit: (q: Payment, answer: Answer) => void,
) {
  const first = engine.getPendingChoice(session);
  if (!mandatory(first, chooser)) return;
  const cost = manaOnly(first.payload.lockedTotal);
  if (!cost) return;
  const pay: Answer = { payCosts: { auto_pay: true, methods: [], mana_abilities: [] } };
  if (first.payload.autoPay) return submit(first, pay);

  const offered = first.payload.manaAbilities;
  const plan = engine.previewAutoTap(session, chooser, cost).find(({ activations }) =>
    activations.length && activations.every(({ source, abilityId, output }) =>
      output === 0 && isManaTap(abilityId) &&
      offered.some(([id, ability]) => id === source && ability === abilityId)));
  if (!plan) return;
  submit(first, {
    payCosts: {
      auto_pay: false,
      methods: [],
      mana_abilities: plan.activations.map(({ source, abilityId }) => [source, abilityId]),
    },
  });
  const next = engine.getPendingChoice(session);
  if (mandatory(next, chooser) && next.requestId !== first.requestId &&
      next.reason.source === first.reason.source && next.payload.lockedTotal === first.payload.lockedTotal &&
      next.payload.autoPay) submit(next, pay);
}
