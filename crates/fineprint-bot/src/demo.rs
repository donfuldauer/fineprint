// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::{P, PendingChoiceRequest, R, RandomLegal};
use fineprint_base::ids::PlayerId;
use fineprint_core::choice::{ChoiceTarget, RequestId};
use std::collections::{BTreeMap, BTreeSet};

/// Seeded aggressive bot for the two synthetic demo decks (REQ-TEST-001).
/// Uses only the chooser's request. One instance can play both seats.
#[derive(Clone, Debug)]
pub struct DemoBot {
    fallback: RandomLegal,
    last: Option<RequestId>,
    attempted: BTreeMap<PlayerId, BTreeSet<R>>,
}

impl DemoBot {
    /// Start an independent decision stream. The demo sweep uses the complement of the match seed.
    pub fn new(seed: u64) -> Self {
        Self {
            fallback: RandomLegal::new(seed),
            last: None,
            attempted: BTreeMap::new(),
        }
    }

    /// As [`DemoBot::answer`], for a request of which the engine has refused `refusals` answers
    /// (see [`RandomLegal::retry`]).
    pub fn retry(&mut self, q: &PendingChoiceRequest, refusals: usize) -> Option<R> {
        if refusals == 0 {
            self.answer(q)
        } else {
            self.fallback.retry(q, refusals)
        }
    }

    /// Prefer lands, affordable casts and non-mana abilities, then attack with all
    /// eligible creatures. On repeated requests after a rejection, vary the proposal.
    pub fn answer(&mut self, q: &PendingChoiceRequest) -> Option<R> {
        if self.last.replace(q.request_id) == Some(q.request_id) {
            return self.fallback.answer(q);
        }
        let response = match &q.payload {
            P::MulliganDecision {
                hand, to_bottom, ..
            } => R::KeepHand {
                bottom: hand
                    .iter()
                    .copied()
                    .take(usize::try_from(*to_bottom).ok()?)
                    .collect(),
            },
            P::PriorityAction {
                actions, can_pass, ..
            } => {
                // Do not keep announcing a cancelled spell or moving equipment
                // back and forth while the same priority window is open.
                let seen = self.attempted.entry(q.chooser).or_default();
                let mut choices = actions
                    .iter()
                    .filter_map(|a| {
                        if seen.contains(a) {
                            return None;
                        }
                        let rank = match a {
                            R::PlayLand { .. } => 0,
                            R::InitiateCast { .. } => 1,
                            R::Activate { ability_id, .. }
                                if !ability_id.starts_with("intrinsic:") =>
                            {
                                2
                            }
                            _ => return None,
                        };
                        Some((rank, a))
                    })
                    .collect::<Vec<_>>();
                choices.sort_unstable();
                if let Some(&(rank, _)) = choices.first() {
                    let best = choices.partition_point(|(value, _)| *value == rank);
                    let action = self.fallback.rng.choose(&choices[..best])?.1.clone();
                    seen.insert(action.clone());
                    action
                } else if *can_pass {
                    seen.clear();
                    R::PassPriority
                } else {
                    return self.fallback.answer(q);
                }
            }
            // The demo lands each produce one color. Tap inside the payment
            // window so floating mana stays available for the next spell.
            P::PayManaAndCosts {
                auto_pay,
                mana_abilities,
                ..
            } => R::PayCosts {
                auto_pay: *auto_pay,
                methods: vec![],
                mana_abilities: if *auto_pay {
                    vec![]
                } else {
                    mana_abilities.clone()
                },
            },
            P::DeclareAttackers { attackers, .. } => R::SubmitAttackers {
                attacks: attackers
                    .iter()
                    .filter_map(|(source, targets)| Some((*source, *targets.first()?)))
                    .collect(),
            },
            P::ChooseTargets { slots, .. } if slots.len() == 1 => {
                let opponent = slots[0]
                    .legal
                    .iter()
                    .find(|t| matches!(t, ChoiceTarget::Player(p) if *p != q.chooser));
                let Some(&target) = opponent else {
                    return self.fallback.answer(q);
                };
                R::SelectTargets {
                    targets: vec![vec![target]],
                }
            }
            _ => return self.fallback.answer(q),
        };
        if q.validate(&response).is_ok() {
            Some(response)
        } else {
            self.fallback.answer(q)
        }
    }
}
