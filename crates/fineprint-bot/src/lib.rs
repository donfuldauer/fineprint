// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Reference bot players for the Fine Print rules engine.

// non-rules crate: REQ-CORE-006 applies to the rules crates only
#![allow(clippy::disallowed_types)]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod demo;
pub use demo::DemoBot;
mod sample;
use fineprint_base::prng::Pcg64Dxsm;
use fineprint_core::api::{ApiError, GameOver, IRulesEngine, MatchSessionId, PlayerAction};
use fineprint_core::choice::{
    AllowedValues, ChoiceOptions, ChoicePayload as P, ChoiceResponse as R, ChoiceValue,
    OrderDestination, PendingChoiceRequest, ValidatorRule,
};
use sample::{divide, indices, range, subset, with_extras};

/// Seeded client for automated games. Its private stream never advances the engine RNG.
///
/// Both enumerated and validator requests describe their domain in the payload and
/// bounds. Sampling is uniform over distinct selections (sets, multisets for repeatable
/// modes, ordered lists where order matters). For explicit payments the finite domain
/// uses each listed ability at most once, in activation order. A naming request needs
/// a client catalog, or uses its validated timeout name as a singleton.
/// Teamwork uses the engine's validated power-constrained default.
#[derive(Clone, Debug)]
pub struct RandomLegal {
    rng: Pcg64Dxsm,
    names: Vec<String>,
}

/// Failure to play a match. Keep the configuration and both seeds to reproduce a fault.
#[derive(Debug)]
pub enum PlayError {
    /// The engine rejected a call or reported a fault.
    Engine(ApiError),
    /// No valid response could be constructed for the given request id.
    Unanswerable(u64),
    /// A live game had no pending decision.
    NoDecision,
    /// Reached the caller's submission limit, including any rejected proposals.
    BudgetExceeded,
}

impl RandomLegal {
    /// Start an independent stream with a reproducible seed.
    pub fn new(seed: u64) -> Self {
        Self {
            rng: Pcg64Dxsm::from_u64_seed(seed),
            names: Vec::new(),
        }
    }

    /// Supply the legal card names known to this client. Order and duplicates do not matter.
    pub fn with_names(mut self, mut names: Vec<String>) -> Self {
        names.sort();
        names.dedup();
        self.names = names;
        self
    }

    /// Draw one response passing the request validator. Returns None for an empty or
    /// malformed domain or more than one million repeatable modes. The engine still
    /// checks combined constraints that are absent from the request, such as payment
    /// sufficiency and attack requirements.
    pub fn answer(&mut self, q: &PendingChoiceRequest) -> Option<R> {
        let (min, max) = (q.min, q.max);
        let rng = &mut self.rng;
        let answer = match &q.payload {
            P::PriorityAction {
                can_pass, actions, ..
            } => {
                let mut options = actions.clone();
                if *can_pass {
                    options.push(R::PassPriority);
                }
                options.sort();
                options.dedup();
                rng.choose(&options)?.clone()
            }
            P::ChooseModes {
                labels,
                repeats_allowed,
                ..
            } => R::SelectModes {
                modes: indices(rng, labels.len(), min, max, *repeats_allowed)?
                    .into_iter()
                    .map(|i| u32::try_from(i).ok())
                    .collect::<Option<_>>()?,
            },
            P::ChooseCostsAndX {
                alternative_costs,
                additional_costs,
                x_range,
                symbol_slots,
                harmonize_candidates,
            } => {
                let alt = range(rng, 0, alternative_costs.len() as u64)?;
                let h = range(rng, 0, harmonize_candidates.len() as u64)?;
                R::ConfigureCosts {
                    alternative: if alt == 0 {
                        None
                    } else {
                        Some(u32::try_from(alt - 1).ok()?)
                    },
                    additional: indices(rng, additional_costs.len(), 0, u64::MAX, false)?
                        .into_iter()
                        .map(|i| u32::try_from(i).ok())
                        .collect::<Option<_>>()?,
                    x: match x_range {
                        Some((lo, hi)) => Some(range(rng, *lo, *hi)?),
                        None => None,
                    },
                    symbol_options: symbol_slots
                        .iter()
                        .map(|s| u32::try_from(rng.next_bounded(s.len() as u64)?).ok())
                        .collect::<Option<_>>()?,
                    harmonize: harmonize_candidates.get(h as usize).copied(),
                }
            }
            P::ChooseTargets { slots, .. } if slots.iter().any(|s| s.previous.is_some()) => {
                q.default_on_timeout.clone()
            }
            P::ChooseTargets {
                slots,
                may_keep_illegal,
            } => R::SelectTargets {
                targets: slots
                    .iter()
                    .map(|s| {
                        let mut targets = s.legal.clone();
                        if *may_keep_illegal {
                            targets.extend_from_slice(&s.current);
                        }
                        targets.sort();
                        targets.dedup();
                        if s.distinct_groups {
                            let mut one_each = Vec::new();
                            for group in &s.groups {
                                let choices: Vec<_> = group
                                    .iter()
                                    .copied()
                                    .filter(|t| targets.binary_search(t).is_ok())
                                    .collect();
                                if !choices.is_empty() {
                                    let i = rng.next_bounded(choices.len() as u64)? as usize;
                                    one_each.push(choices[i]);
                                }
                            }
                            one_each.sort();
                            targets = one_each;
                        } else if !s.groups.is_empty() {
                            let group = s
                                .groups
                                .get(rng.next_bounded(s.groups.len() as u64)? as usize)?;
                            targets.retain(|t| group.contains(t));
                        }
                        let chosen = subset(rng, &targets, s.min, s.max)?;
                        if s.compatible(&chosen) {
                            Some(chosen)
                        } else {
                            Some(s.minimum_targets())
                        }
                    })
                    .collect::<Option<_>>()?,
            },
            P::DivideValue { total, recipients } => {
                let spare = recipients
                    .iter()
                    .try_fold(*total, |sum, (_, v)| sum.checked_sub(*v))?;
                R::SubmitDivision {
                    assignments: recipients
                        .iter()
                        .zip(divide(rng, spare, recipients.len())?)
                        .map(|(&(t, m), v)| (t, m + v))
                        .collect(),
                }
            }
            P::PayManaAndCosts {
                methods,
                mana_abilities,
                auto_pay,
                optional,
                cancellable,
                ..
            } => {
                let mut extras = vec![];
                if *auto_pay {
                    extras.push(R::PayCosts {
                        auto_pay: true,
                        methods: vec![],
                        mana_abilities: vec![],
                    });
                }
                if *optional {
                    extras.push(R::DeclineOptionalPayment);
                }
                if *cancellable {
                    extras.push(R::CancelAndRollback);
                }
                with_extras(rng, extras, |rng| {
                    let mut uses = vec![];
                    for (i, (_, items)) in methods.iter().enumerate() {
                        let chosen = subset(rng, items, 0, u64::MAX)?;
                        if !chosen.is_empty() {
                            uses.push((u32::try_from(i).ok()?, chosen));
                        }
                    }
                    let mut abilities = mana_abilities.clone();
                    rng.shuffle(&mut abilities);
                    // A length n-j ordered selection has n!/j! possibilities.
                    let n = abilities.len() as u64;
                    loop {
                        let skip = range(rng, 0, n)?;
                        if (2..=skip).all(|i| rng.next_bounded(i) == Some(0)) {
                            abilities.truncate((n - skip) as usize);
                            break;
                        }
                    }
                    let marker = uses.is_empty() && abilities.is_empty();
                    Some((
                        R::PayCosts {
                            auto_pay: false,
                            methods: uses,
                            mana_abilities: abilities,
                        },
                        marker,
                    ))
                })?
            }
            P::DeclareAttackers { attackers, .. } => {
                let mut attacks = vec![];
                for (id, targets) in attackers {
                    let i = range(rng, 0, targets.len() as u64)?;
                    if let Some(t) = targets.get(i as usize) {
                        attacks.push((*id, *t));
                    }
                }
                R::SubmitAttackers { attacks }
            }
            P::DeclareBlockers { blockers } => {
                let mut blocks = vec![];
                for (id, targets, cap) in blockers {
                    let chosen = subset(rng, targets, 0, *cap)?;
                    if !chosen.is_empty() {
                        blocks.push((*id, chosen));
                    }
                }
                R::SubmitBlockers { blocks }
            }
            P::OrderSimultaneousTriggers { triggers } => {
                let mut order: Vec<_> = (0..u32::try_from(triggers.len()).ok()?).collect();
                rng.shuffle(&mut order);
                R::OrderTriggers { order }
            }
            P::ChooseOptionalTrigger { .. } => {
                if rng.next_u64() & 1 == 0 && q.validate(&R::Yes).is_ok() {
                    R::Yes
                } else {
                    R::No
                }
            }
            P::ChooseReplacementEffect { effects, .. } => R::SelectReplacement {
                index: u32::try_from(rng.next_bounded(effects.len() as u64)?).ok()?,
            },
            // CR 702.194a. A count-valid subset need not supply enough power.
            P::SelectObjectsFromZone { .. } if matches!(&q.options, ChoiceOptions::Validator(c) if matches!(c.rule, ValidatorRule::TotalPower { .. })) => {
                q.default_on_timeout.clone()
            }
            P::SelectObjectsFromZone { candidates } => R::SubmitObjectSelection {
                objects: subset(rng, candidates, min, max)?,
            },
            P::OrderCards {
                cards,
                destinations,
            } => {
                let mut shuffled = cards.clone();
                rng.shuffle(&mut shuffled);
                let mut lists = [vec![], vec![], vec![]];
                let lengths = divide(rng, cards.len() as u64, destinations.len())?;
                let mut cards = shuffled.into_iter();
                for (dest, k) in destinations.iter().zip(lengths) {
                    let index = match dest {
                        OrderDestination::Top => 0,
                        OrderDestination::Bottom => 1,
                        OrderDestination::Graveyard => 2,
                    };
                    lists[index].extend(cards.by_ref().take(k as usize));
                }
                let [top, bottom, graveyard] = lists;
                R::SubmitOrdering {
                    top,
                    bottom,
                    graveyard,
                }
            }
            P::ChoosePlayer { players } => R::SubmitPlayer {
                player: *rng.choose(players)?,
            },
            P::ChooseOptionOrValue { allowed, .. } => R::SubmitChoiceValue {
                value: match allowed {
                    AllowedValues::Range => {
                        ChoiceValue::Number(range(rng, min, max.min(i64::MAX as u64))? as i64)
                    }
                    AllowedValues::Texts(values) => ChoiceValue::Text(rng.choose(values)?.clone()),
                },
            },
            P::ChooseCardName => {
                if self.names.is_empty() {
                    q.default_on_timeout.clone()
                } else {
                    let mut names = vec![];
                    for name in &self.names {
                        if let ChoiceOptions::Validator(c) = &q.options
                            && let ValidatorRule::CardName { max_bytes } = c.rule
                            && name.len() as u64 > max_bytes
                        {
                            continue;
                        }
                        let r = R::SubmitCardName { name: name.clone() };
                        if q.validate(&r).is_ok() {
                            names.push(r);
                        }
                    }
                    rng.choose(&names)?.clone()
                }
            }
            P::ChooseUntapSet { permanents } => R::SubmitSet {
                objects: subset(rng, permanents, min, max)?,
            },
            // CR 733.2b. Walk the sequence once so duplicate or reordered
            // menu entries cannot bias the draw. Accept is the final slot,
            // matching the legacy draw for a fully offered sequence.
            P::ShortcutResponse { sequence, .. }
                if matches!(q.options, ChoiceOptions::Enumerated(_)) =>
            {
                let legal: Vec<_> = (0..sequence.len() as u64)
                    .map(|at_index| R::Shorten { at_index })
                    .chain([R::Accept])
                    .filter(|answer| q.validate(answer).is_ok())
                    .collect();
                rng.choose(&legal)?.clone()
            }
            P::ShortcutResponse { sequence, .. } => {
                let at_index = range(rng, 0, sequence.len() as u64)?;
                if at_index == sequence.len() as u64 {
                    R::Accept
                } else {
                    R::Shorten { at_index }
                }
            }
            P::MulliganDecision {
                hand, to_bottom, ..
            } => {
                let extras = if q.validate(&R::TakeMulligan).is_ok() {
                    vec![R::TakeMulligan]
                } else {
                    vec![]
                };
                with_extras(rng, extras, |rng| {
                    let mut bottom = subset(rng, hand, *to_bottom, *to_bottom)?;
                    rng.shuffle(&mut bottom);
                    let marker = hand.starts_with(&bottom);
                    Some((R::KeepHand { bottom }, marker))
                })?
            }
            P::PregameAction { eligible } => R::SubmitPregame {
                objects: subset(rng, eligible, 0, u64::MAX)?,
            },
        };
        q.validate(&answer).ok()?;
        Some(answer)
    }

    /// As [`RandomLegal::answer`], for a request of which the engine has refused `refusals`
    /// answers. Few answers of a domain can be legal: an X that a target has to match, or a
    /// declaration of many creatures that all have to attack or block. The request's own default
    /// is then given from time to time, so that the refusals come to an end.
    pub fn retry(&mut self, q: &PendingChoiceRequest, refusals: usize) -> Option<R> {
        let period = match q.payload {
            P::ChooseOptionOrValue { .. } => 2,
            _ => 16,
        };
        if refusals % period == period - 1 {
            return Some(q.default_on_timeout.clone());
        }
        self.answer(q)
    }

    /// Play all seats in a live session through the public API until game over.
    /// Retry proposals rejected by procedure-level validators, counting each against
    /// the submission budget. Unsupported host actions and engine faults surface directly.
    pub fn play(
        &mut self,
        engine: &mut dyn IRulesEngine,
        session: MatchSessionId,
        budget: usize,
    ) -> Result<GameOver, PlayError> {
        let mut pending = engine
            .get_pending_choice(session)
            .map_err(PlayError::Engine)?;
        let mut refusals = 0;
        for _ in 0..budget {
            let q = pending.as_ref().ok_or(PlayError::NoDecision)?;
            let response = self
                .retry(q, refusals)
                .ok_or(PlayError::Unanswerable(q.request_id.get()))?;
            let action = PlayerAction::Respond {
                request_id: q.request_id,
                response,
            };
            match engine.submit_action(session, q.chooser, action) {
                Ok(step) => {
                    if let Some(over) = step.game_over {
                        return Ok(over);
                    }
                    pending = step.pending;
                    refusals = 0;
                }
                Err(ApiError::IllegalResponse(reason))
                    if !reason.starts_with(fineprint_core::api::UNSUPPORTED) =>
                {
                    refusals += 1;
                }
                Err(e) => return Err(PlayError::Engine(e)),
            }
        }
        Err(PlayError::BudgetExceeded)
    }
}

#[cfg(test)]
mod undefined_x_tests;
