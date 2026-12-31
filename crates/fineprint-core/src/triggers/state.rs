// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! State triggers (REQ-EVENT-002, CR 603.8, SRS 8.2 item 4): abilities that trigger as soon
//! as a game state matches their condition, and do not trigger again until the existing
//! instance has left the stack.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::ObjectId;
use fineprint_dsl::ability::Trigger;

use super::detect::{TriggerEnv, TriggerRegistration, WaitingTrigger};
use super::event::EventField;
use super::lookback::StateView;
use crate::memory::MemoryTable;

/// The reserved binding with the object that an instance of a [`Trigger::StateEach`] is about.
pub(crate) const STATE_OBJECT: &str = "$stateObject";
/// What stands between the [`TriggerEnv::limit_key`] and the object in the key of such an instance.
pub(crate) const STATE_OBJECT_MARK: &str = "|on.";

/// The key of the instance with these `bindings` of the ability with the limit key `limit`.
pub(crate) fn state_key(limit: &str, bindings: &BTreeMap<String, EventField>) -> String {
    match bindings.get(STATE_OBJECT) {
        Some(EventField::Object(id)) => format!("{limit}{STATE_OBJECT_MARK}{}", id.get()),
        _ => limit.to_owned(),
    }
}

/// The state-trigger tracker (REQ-EVENT-002, CR 603.8): which state-trigger instances are
/// outstanding.
///
/// An instance is (source, [`TriggerEnv::limit_key`]), as listed by
/// [`TriggerEnv::registrations`]; the key is the ability id unless the environment names the
/// copies of one ability apart. Separate instances are independent (CR 113.2c). An instance is **outstanding** from the moment it
/// triggers until the caller reports with [`StateTriggers::instance_left_stack`] that it
/// resolved, was countered, was removed (including at placement for having no legal choice)
/// or otherwise left the stack; while outstanding it does not trigger again (CR 603.8).
/// Counting the time it waits to be put on the stack as outstanding is an inference from
/// CR 603.8 (docs/DECISIONS.md, "#31 FP-030 — Inferences and choices").
///
/// Stateful hosts use check_with_memory to share event counters and the current turn.
/// A standalone tracker owns a single-turn ledger for check.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateTriggers {
    ledger: MemoryTable,
    outstanding: BTreeSet<(ObjectId, String)>,
}

crate::rename::rename_ids!(StateTriggers { ledger, outstanding } keep {});

impl StateTriggers {
    /// No outstanding instance.
    #[must_use]
    pub fn new() -> StateTriggers {
        StateTriggers::default()
    }

    /// Checks every state trigger once (REQ-EVENT-002, CR 603.8).
    ///
    /// Lists [`TriggerEnv::registrations`] for [`StateView::PostEvent`] (an instance whose
    /// object is no longer listed, i.e. no longer in the same zone, does not trigger, CR 603.8),
    /// keeps the [`Trigger::State`] ones in (source, ability id) order and skips outstanding
    /// instances. An instance triggers iff its condition holds
    /// ([`TriggerEnv::condition_holds`] with no bindings) and, if it has an intervening "if"
    /// clause, that holds too (CR 603.4, the trigger-time check; the resolution-time check is
    /// the resolution unit's). A triggered instance is marked outstanding and returned as a
    /// [`WaitingTrigger`] with no look-back category, no event indices and no bindings. A false
    /// intervening "if" leaves the instance not outstanding.
    pub fn check<E: TriggerEnv + ?Sized>(&mut self, env: &E) -> Vec<WaitingTrigger> {
        let mut memory = std::mem::take(&mut self.ledger);
        let waiting = self.check_with_memory(env, &mut memory, 0);
        self.ledger = memory;
        waiting
    }

    /// Check with the event detector's ledger (REQ-EVENT-002, CR 603.2h).
    pub fn check_with_memory<E: TriggerEnv + ?Sized>(
        &mut self,
        env: &E,
        memory: &mut MemoryTable,
        turn: u64,
    ) -> Vec<WaitingTrigger> {
        self.check_allowed(env, memory, turn, |_| true)
    }

    /// [`StateTriggers::check_with_memory`] without the abilities that `allowed` keeps from
    /// triggering: those are not outstanding and use up no limit (CR 603.2h, 603.8).
    pub(crate) fn check_allowed<E: TriggerEnv + ?Sized>(
        &mut self,
        env: &E,
        memory: &mut MemoryTable,
        turn: u64,
        mut allowed: impl FnMut(&TriggerRegistration) -> bool,
    ) -> Vec<WaitingTrigger> {
        let mut regs = env.registrations(StateView::PostEvent);
        regs.sort_by(|a, b| {
            (a.source, &a.ability.base.ability_id).cmp(&(b.source, &b.ability.base.ability_id))
        });
        let mut out = Vec::new();
        for reg in &regs {
            // What it triggers for: the state as a whole, or each object that is in the state.
            let (pred, cases) = match &reg.ability.trigger {
                Trigger::State(pred) => (Some(pred), vec![BTreeMap::new()]),
                Trigger::StateEach { each, bind } => {
                    let mut ids = env.objects_in_state(StateView::PostEvent, reg, each);
                    ids.sort_unstable();
                    ids.dedup();
                    let case = |id| {
                        [bind.as_str(), STATE_OBJECT]
                            .map(|var| (var.to_owned(), EventField::Object(id)))
                            .into()
                    };
                    (None, ids.into_iter().map(case).collect())
                }
                _ => continue,
            };
            // CR 113.2c: a copy is told from the others by what granted it, not by its place
            // among them, which changes as they come and go.
            let limit = env.limit_key(StateView::PostEvent, reg);
            for bindings in cases {
                let key = (reg.source, state_key(&limit, &bindings));
                // CR 603.8: no new instance while the existing one has not left the stack.
                if self.outstanding.contains(&key) {
                    continue;
                }
                // CR 603.8: triggers as soon as the game state matches the condition.
                if pred.is_some_and(|pred| {
                    !env.condition_holds(StateView::PostEvent, reg, pred, &bindings)
                }) {
                    continue;
                }
                // CR 603.4: the intervening "if" clause is checked when the trigger event occurs.
                if let Some(cond) = &reg.ability.intervening_if
                    && !env.condition_holds(StateView::PostEvent, reg, cond, &bindings)
                {
                    continue;
                }
                if !allowed(reg) || !reg.count_if_allowed(memory, &limit, turn) {
                    continue;
                }
                self.outstanding.insert(key);
                out.push(WaitingTrigger {
                    source: reg.source,
                    controller: reg.controller,
                    ability_id: reg.ability.base.ability_id.clone(),
                    look_back: None,
                    event_indices: Vec::new(),
                    bindings,
                });
            }
        }
        out
    }

    /// Reports that the instance (`source`, `ability_id`; its [`TriggerEnv::limit_key`] from when
    /// it triggered, if that differs) resolved, was countered, was removed
    /// (including at placement for having no legal choice) or otherwise left the stack
    /// (CR 603.8). Returns true iff it was outstanding. The next [`StateTriggers::check`]
    /// re-checks it: it triggers again only if its object is still listed (still in the same
    /// zone) and the condition still holds (CR 603.8).
    pub fn instance_left_stack(&mut self, source: ObjectId, ability_id: &str) -> bool {
        self.outstanding.remove(&(source, ability_id.to_owned()))
    }

    /// Drops the outstanding entry of an instance whose object left its zone (cleanup); true
    /// iff it was present.
    pub fn forget(&mut self, source: ObjectId, ability_id: &str) -> bool {
        self.outstanding.remove(&(source, ability_id.to_owned()))
    }

    /// The outstanding instances, each with its source and its [`TriggerEnv::limit_key`], in
    /// ascending order. One can be used up: a trigger that was left out for its definition stays
    /// outstanding without being anywhere (docs/DECISIONS.md "#412").
    pub(crate) fn outstanding(&self) -> impl Iterator<Item = &(ObjectId, String)> {
        self.outstanding.iter()
    }

    /// Whether the instance (`source`, `ability_id`) is outstanding (waiting or on the stack).
    #[must_use]
    pub fn is_outstanding(&self, source: ObjectId, ability_id: &str) -> bool {
        self.outstanding.contains(&(source, ability_id.to_owned()))
    }
}
