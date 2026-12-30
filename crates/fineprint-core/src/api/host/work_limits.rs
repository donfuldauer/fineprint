// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a live match does when a work limit is exceeded (REQ-API-002, REQ-DSL-010,
//! REQ-EVENT-001, REQ-EVENT-002; docs/DECISIONS.md "#409 — What a match does when a work limit is
//! exceeded"), or when a definition can't be carried out (docs/DECISIONS.md "#412 — What a match
//! does when a definition can't be carried out"): the smallest unit concerned is left out whole,
//! one public fault says so, and the match goes on.
use super::*;
use crate::choice::{DefinitionError, WorkLimit, WorkLimitKind};
use crate::loops::{DEFINITION_ERROR, WORK_LIMIT_EXCEEDED};
use crate::replacement::MAX_CREATED_OBJECTS;
use crate::view::OmniscientEvent;
use fineprint_dsl::effect::Instruction;

/// The most triggered abilities that wait to be put on the stack after an event batch that
/// added one.
pub(super) use crate::triggers::MAX_WAITING_TRIGGERS;

/// The work of the running scope: a resolution or, outside one, the outermost instruction or
/// event batch. All of it is derived: the outermost scope starts it afresh, and a choice re-runs
/// that scope from its start, which gives the same values. It is never read between two
/// decisions, so it is neither encoded nor hashed (REQ-CORE-006).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Work {
    /// How many scopes are open.
    depth: u32,
    /// Instructions carried out, nested ones included.
    steps: u64,
    /// Whether the instruction budget is used up.
    spent: bool,
    /// Whether a fault for a work limit was published.
    reported: bool,
    /// Whether a fault for a definition was published.
    definition_reported: bool,
    /// New objects: tokens, copies and conjured cards. An object that only changes zones is not
    /// one.
    created: u64,
    /// Whether the last check of state-based actions created an object. The heartbeat reads it
    /// right after that check, never after a decision.
    check_created: bool,
}

#[cfg(test)]
thread_local! {
    /// Smaller limits of a run of checks (all checks, those that create objects) for live matches
    /// in tests, because a full chain takes too long there.
    pub(crate) static RUN_LIMITS: std::cell::Cell<Option<(u64, u64)>> =
        const { std::cell::Cell::new(None) };
}

/// `config` with [`RUN_LIMITS`], if set.
#[cfg(test)]
pub(super) fn with_test_limits(config: crate::loops::LoopConfig) -> crate::loops::LoopConfig {
    RUN_LIMITS.get().map_or(config, |(checks, creating)| {
        config.with_run_limits(checks, creating).expect("limits")
    })
}

fn wide(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// Why something is left out: an error that never says that an answer is wrong.
#[derive(Clone, Debug)]
pub(super) enum Fault {
    /// A work limit is exceeded.
    Limit(WorkLimit),
    /// A definition can't be carried out.
    Definition(DefinitionError),
}

impl Fault {
    /// With the instruction and the object concerned, unless they are known.
    fn within(self, name: Option<&'static str>, object: Option<ObjectId>) -> Fault {
        match self {
            Fault::Limit(mut limit) => {
                limit.instruction = limit.instruction.or(name);
                limit.object = limit.object.or(object);
                Fault::Limit(limit)
            }
            Fault::Definition(mut e) => {
                e.instruction = e.instruction.or(name);
                e.object = e.object.or(object);
                Fault::Definition(e)
            }
        }
    }
}

/// The fault in `result`, or `result` unchanged. A plain procedure error is a broken invariant
/// and stays an error.
pub(super) fn fault_in<T>(result: Result<T, Interrupt>) -> Result<Result<T, Interrupt>, Fault> {
    match result {
        Err(Interrupt::Error(ChoiceError::WorkLimit(limit))) => Err(Fault::Limit(*limit)),
        Err(Interrupt::Error(ChoiceError::Definition(e))) => Err(Fault::Definition(*e)),
        other => Ok(other),
    }
}

/// Whether `kind` is a fault after which the match goes on.
pub(in crate::api) fn goes_on(kind: &str) -> bool {
    kind == WORK_LIMIT_EXCEEDED || kind == DEFINITION_ERROR
}

/// What to go back to when an instruction is left out: the world and the turns, phases and steps
/// planned so far (CR 500.7, 500.8, 500.9).
pub(super) struct Guard {
    world: World,
    plan: Option<crate::turn::TurnScheduler>,
}

impl World {
    /// Runs `f` as part of the open scope, or as a new one.
    pub(super) fn work_scope<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let depth = self.play.hooks.flow.work.depth;
        if depth == 0 {
            self.play.hooks.flow.work = Work::default();
        }
        self.play.hooks.flow.work.depth = depth.saturating_add(1);
        let result = f(self);
        // `f` can restore an earlier copy of the world.
        self.play.hooks.flow.work.depth = depth;
        result
    }

    /// Runs `check`, a check of state-based actions in an open scope, and notes whether it created
    /// an object (docs/DECISIONS.md "#436"). Objects that the scope created before don't count.
    pub(super) fn note_created(
        &mut self,
        check: impl FnOnce(&mut Self) -> Result<SbaOutcome, BusInterrupt>,
    ) -> Result<SbaOutcome, BusInterrupt> {
        let before = self.play.hooks.flow.work.created;
        let result = check(self);
        // The batch of the check itself doesn't pass through `emit_batch`.
        let token = result.as_ref().is_ok_and(|outcome| {
            let mut events = outcome.executed.iter().flat_map(|batch| &batch.events);
            events.any(|e| matches!(e.outcome, crate::events::Outcome::TokenCreated { .. }))
        });
        let work = &mut self.play.hooks.flow.work;
        work.check_created = token || work.created > before;
        result
    }

    /// Whether the last check of state-based actions created an object.
    pub(super) fn last_check_created(&self) -> bool {
        self.play.hooks.flow.work.check_created
    }

    /// SRS 12.1. Counts one instruction against the budget of the scope. Once it is used up no
    /// further instruction is carried out and the object finishes resolving.
    pub(super) fn take_step(&mut self, choices: &ChoiceContext<'_>, i: &Instruction) -> bool {
        if self.work_spent() {
            return false;
        }
        let limit = choices
            .loops
            .as_ref()
            .map_or(crate::loops::DEFAULT_K_MAX, |d| d.config().k_max());
        let work = &mut self.play.hooks.flow.work;
        work.steps = work.steps.saturating_add(1);
        let steps = work.steps;
        if steps <= limit {
            return true;
        }
        work.spent = true;
        self.report_limit(
            &WorkLimit::new(WorkLimitKind::Instructions, steps, limit).of_instruction(i.name()),
        );
        false
    }

    /// Whether the instruction budget of the scope is used up.
    pub(super) fn work_spent(&self) -> bool {
        self.play.hooks.flow.work.spent
    }

    /// Fails if `more` new objects would exceed the limit of the resolution.
    pub(super) fn check_objects(&self, more: usize) -> Result<(), Interrupt> {
        let work = &self.play.hooks.flow.work;
        let limit = wide(MAX_CREATED_OBJECTS);
        let count = work.created.saturating_add(wide(more));
        if work.depth > 0 && count > limit {
            return Err(WorkLimit::new(WorkLimitKind::CreatedObjects, count, limit).into());
        }
        Ok(())
    }

    /// Notes `more` new objects of the resolution.
    pub(super) fn count_objects(&mut self, more: usize) {
        let work = &mut self.play.hooks.flow.work;
        work.created = work.created.saturating_add(wide(more));
    }

    /// [`World::check_objects`], then [`World::count_objects`], before any of them is created.
    pub(super) fn reserve_objects(&mut self, more: usize) -> Result<(), Interrupt> {
        self.check_objects(more)?;
        self.count_objects(more);
        Ok(())
    }

    /// Publishes the fault of `limit`, at most once in a scope (REQ-NET-004). Its details reach
    /// only the trusted host (REQ-CORE-004).
    pub(super) fn report_limit(&mut self, limit: &WorkLimit) {
        let work = &mut self.play.hooks.flow.work;
        if work.depth > 0 && std::mem::replace(&mut work.reported, true) {
            return;
        }
        self.publish(OmniscientEvent::EngineFault {
            kind: WORK_LIMIT_EXCEEDED.to_owned(),
            details: limit.details(),
        });
    }

    /// Reports that a number reached the end of its range, where it stays (docs/DECISIONS.md
    /// "#412", point 11).
    pub(super) fn report_number(&mut self) {
        let limit = i64::MAX.unsigned_abs();
        self.report_limit(&WorkLimit::new(
            WorkLimitKind::Number,
            limit.saturating_add(1),
            limit,
        ));
    }

    /// [`World::report_number`], if an executed event made a number reach that end.
    pub(super) fn report_saturation(&mut self) {
        if self.events.take_saturated() {
            self.report_number();
        }
    }

    /// Publishes the fault of the definition error `e`, at most once in a scope (REQ-NET-004), and
    /// tells whether it did. Its details reach only the trusted host (REQ-CORE-004).
    pub(super) fn report_definition(&mut self, e: &DefinitionError) -> bool {
        let work = &mut self.play.hooks.flow.work;
        if work.depth > 0 && std::mem::replace(&mut work.definition_reported, true) {
            return false;
        }
        self.publish(OmniscientEvent::EngineFault {
            kind: DEFINITION_ERROR.to_owned(),
            details: e.details(),
        });
        true
    }

    /// Publishes `fault`.
    pub(super) fn report(&mut self, fault: &Fault) {
        match fault {
            Fault::Limit(limit) => self.report_limit(limit),
            Fault::Definition(e) => {
                self.report_definition(e);
            }
        }
    }

    /// The details of the first fault after which the match went on, of those published since the
    /// last decision.
    pub(super) fn work_fault(&self) -> Option<&str> {
        self.left_out().map(|(_, details)| details)
    }

    /// [`World::work_fault`], and whether a definition caused it and not a work limit.
    pub(super) fn left_out(&self) -> Option<(bool, &str)> {
        self.play.domain.iter().find_map(|(_, event)| match event {
            OmniscientEvent::EngineFault { kind, details } if goes_on(kind) => {
                Some((kind == DEFINITION_ERROR, details.as_str()))
            }
            _ => None,
        })
    }

    /// A copy to go back to if what comes next is left out.
    pub(super) fn guard(&self, choices: &ChoiceContext<'_>) -> Box<Guard> {
        Box::new(Guard {
            world: self.clone(),
            plan: choices.plan.clone(),
        })
    }

    /// [`World::guard`] for `i`, unless `i` only runs other instructions, each of which has its
    /// own.
    pub(super) fn instruction_guard(
        &self,
        choices: &ChoiceContext<'_>,
        i: &Instruction,
    ) -> Option<Box<Guard>> {
        (!is_flow(i)).then(|| self.guard(choices))
    }

    /// CR 101.3, 609.3 by analogy: the instruction does nothing. Its costs, the answers already
    /// given and the random generator stay as they are.
    pub(super) fn leave_out(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        guard: Option<Box<Guard>>,
        fault: Fault,
        name: Option<&'static str>,
        object: Option<ObjectId>,
    ) {
        if let Some(guard) = guard {
            choices.plan = guard.plan;
            self.go_back(guard.world);
        }
        self.report(&fault.within(name, object));
    }

    /// Restores `earlier` except for what must never be undone: the position of the random
    /// generator, the work done, a chosen X and the faults already published.
    pub(super) fn go_back(&mut self, earlier: World) {
        let prng = self.game.prng().clone();
        let work = self.play.hooks.flow.work;
        let skipped = std::mem::take(&mut self.play.hooks.skipped_statics);
        let x = self.play.hooks.resolving_x.take();
        let faults: Vec<_> = self
            .play
            .domain
            .iter()
            .skip(earlier.play.domain.len())
            .filter(
                |(_, e)| matches!(e, OmniscientEvent::EngineFault { kind, .. } if goes_on(kind)),
            )
            .map(|(_, e)| e.clone())
            .collect();
        *self = earlier;
        *self.game.prng_mut() = prng;
        let created = self.play.hooks.flow.work.created;
        self.play.hooks.flow.work = Work { created, ..work };
        self.play.hooks.skipped_statics = skipped;
        self.forget_skipped();
        // CR 107.3f. An X already chosen for this resolution is not asked again.
        self.play.hooks.resolving_x = x;
        for fault in faults {
            self.publish(fault);
        }
    }

    /// CR 734.1. An action that exceeds a work limit or that its definition makes impossible is
    /// reversed, not refused: the player keeps priority and can pass.
    pub(super) fn reversing(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<(), Interrupt>,
    ) -> Result<(), Interrupt> {
        let before = self.clone();
        fault_in(f(self)).unwrap_or_else(|fault| {
            self.go_back(before);
            self.report(&fault);
            self.play.reversed = true;
            Ok(())
        })
    }

    /// Runs `f`, a unit smaller than an instruction or outside of one, which is left out whole if
    /// it fails for a fault. Any other error propagates.
    pub(super) fn leaving_out(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        name: Option<&'static str>,
        object: Option<ObjectId>,
        f: impl FnOnce(&mut Self, &mut ChoiceContext<'_>) -> Result<(), Interrupt>,
    ) -> Result<(), Interrupt> {
        let guard = self.guard(choices);
        fault_in(f(self, choices)).unwrap_or_else(|fault| {
            self.leave_out(choices, Some(guard), fault, name, object);
            Ok(())
        })
    }

    /// How many triggered abilities wait: those with an ability, and the inherent ones.
    pub(super) fn waiting_triggers(&self) -> (usize, usize) {
        (self.play.waiting.len(), self.play.inherent.len())
    }

    /// Judges the event batch that found `before` waiting: if it added a trigger and more than
    /// [`MAX_WAITING_TRIGGERS`] wait now, exactly the triggers it added are removed. This departs
    /// from CR 603.3; the uses of limited and one-shot delayed triggers stay spent.
    pub(super) fn judge_triggers(&mut self, before: (usize, usize)) {
        let now = self.waiting_triggers();
        if (now.0 > before.0 || now.1 > before.1) && now.0 > MAX_WAITING_TRIGGERS {
            self.play.waiting.truncate(before.0);
            self.play.inherent.truncate(before.1);
            let object = self.play.hooks.current.as_ref().and_then(|c| c.source);
            let mut limit = WorkLimit::new(
                WorkLimitKind::Triggers,
                wide(now.0),
                wide(MAX_WAITING_TRIGGERS),
            );
            limit.object = object;
            self.report_limit(&limit);
        }
    }
}

/// Whether `i` only runs other instructions, each of which is left out on its own.
fn is_flow(i: &Instruction) -> bool {
    matches!(
        i,
        Instruction::If { .. }
            | Instruction::FollowDamage { .. }
            | Instruction::FollowMove { .. }
            | Instruction::ChooseFrom { .. }
            | Instruction::ForEach { .. }
            | Instruction::Repeat { .. }
            | Instruction::RepeatWhile { .. }
            | Instruction::May { .. }
            | Instruction::ChooseMode { .. }
            | Instruction::Vote { .. }
            | Instruction::Remember { .. }
            | Instruction::ReflexiveTrigger { .. }
    )
}

#[cfg(test)]
#[path = "work_limits_tests.rs"]
pub(super) mod tests;
