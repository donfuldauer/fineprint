// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Cost items that ask more than for a fixed number of objects: which way of FORAGE
//! (CR 701.61a), and which cards for COLLECT_EVIDENCE (CR 701.59a). As for every other item, a
//! question names only what leaves the rest of the cost payable, and its default pays all of it
//! (CR 601.2h; docs/DECISIONS.md, "#448").

use super::*;
use crate::choice::*;
use std::collections::BTreeSet;

impl World {
    /// Whether FORAGE can be paid by `way`, one of its two, together with the rest of the cost.
    /// `item` is the FORAGE item, whose turn it is.
    pub(super) fn forage_way_is_payable(
        &self,
        p: PlayerId,
        source: ObjectId,
        item: &CostAST,
        way: &CostAST,
    ) -> bool {
        let (action, selector, n) = match way {
            CostAST::Sacrifice { selector, .. } => (CostAction::Sacrifice, selector, 1),
            CostAST::ExileFromZone { zone, selector, .. } => {
                (CostAction::Exile { zone: *zone }, selector, 3)
            }
            _ => return false,
        };
        let candidates = cost_candidates(self, p, source, &action, selector);
        let Some(first) = candidates.get(..n).map(<[_]>::to_vec) else {
            return false;
        };
        let ahead = self.play.items_ahead.as_ref();
        let Some(ahead) = ahead.and_then(|ahead| ahead.with_way(item, way)) else {
            return true;
        };
        let mut board = self.clone();
        board.play.items_ahead = Some(ahead);
        usable(&board, p, way, candidates, first).is_some()
    }

    /// From now on `way` is what is paid for the item `item`, whose turn it is.
    pub(super) fn take_way(&mut self, item: &CostAST, way: &CostAST) {
        let ahead = self.play.items_ahead.as_ref();
        if let Some(ahead) = ahead.and_then(|ahead| ahead.with_way(item, way)) {
            self.play.items_ahead = Some(ahead);
        }
    }

    /// The cards that `p` exiles for the COLLECT_EVIDENCE `item`, with a total mana value of at
    /// least `required`. Empty if they can't be paid together with the rest of the cost.
    pub(super) fn choose_cost_evidence(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        source: ObjectId,
        item: &CostAST,
        required: i64,
    ) -> Result<Vec<ObjectId>, Interrupt> {
        let zone = Zone::Graveyard;
        let candidates = self.eligible(p, source, &CostAction::Exile { zone }, None);
        let Some(casting::Usable { listed, first }) = usable(self, p, item, candidates, vec![])
        else {
            return Ok(vec![]);
        };
        if first.is_empty() {
            // The rest of the cost decides nothing.
            let context = context(p, source);
            return crate::effects::choose_evidence(self, ctx, &context, None, listed, required);
        }
        let value =
            |id: &ObjectId| i64::try_from(CostHost::mana_value(self, *id)).unwrap_or(i64::MAX);
        let mut remaining: BTreeSet<ObjectId> = listed.into_iter().collect();
        let mut picked = BTreeSet::new();
        let mut total = 0i64;
        while total < required {
            // CR 701.59a. The question is asked again until the cards are enough.
            let wanted: Vec<_> = first.iter().filter(|id| remaining.contains(id)).collect();
            let default: Vec<ObjectId> = match wanted.is_empty() {
                true => remaining.first().copied().into_iter().collect(),
                false => wanted.into_iter().copied().collect(),
            };
            if default.is_empty() {
                return Ok(vec![]);
            }
            let objects = if remaining.len() == 1 {
                default
            } else {
                let max = remaining.len() as u64;
                let request = PendingChoiceRequest {
                    request_id: ctx.next_request_id(),
                    chooser: p,
                    choice_type: ChoiceType::SelectObjectsFromZone,
                    reason: ChoiceReason {
                        cr: "CR 701.59a".into(),
                        source: Some(source),
                    },
                    min: 1,
                    max,
                    hidden: false,
                    reveal_to: vec![],
                    default_on_timeout: ChoiceResponse::SubmitObjectSelection { objects: default },
                    options: ChoiceOptions::Validator(ValidatorContract {
                        min: 1,
                        max,
                        rule: ValidatorRule::Payload,
                    }),
                    payload: ChoicePayload::SelectObjectsFromZone {
                        candidates: remaining.iter().copied().collect(),
                    },
                };
                let answer = ctx.ask(request.clone())?;
                request.validate(&answer).map_err(failure)?;
                let ChoiceResponse::SubmitObjectSelection { objects } = answer else {
                    return Err(failure("expected evidence cards".into()));
                };
                objects
            };
            for id in objects {
                if remaining.remove(&id) {
                    total = total.saturating_add(value(&id));
                    picked.insert(id);
                }
            }
        }
        Ok(picked.into_iter().collect())
    }
}
