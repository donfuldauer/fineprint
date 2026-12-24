// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a live match does when a work limit is exceeded (REQ-API-002, REQ-DSL-010,
//! REQ-EVENT-001, REQ-EVENT-002; docs/DECISIONS.md "#409 — What a match does when a work limit is
//! exceeded"): what exceeds the limit is left out whole, one public fault says so, and the match
//! goes on.
use super::*;
use crate::choice::{WorkLimit, WorkLimitKind};
use crate::loops::WORK_LIMIT_EXCEEDED;
use crate::replacement::MAX_CREATED_OBJECTS;
use crate::view::OmniscientEvent;
use fineprint_dsl::effect::Instruction;

/// The most triggered abilities that wait to be put on the stack after an event batch that
/// added one.
pub(super) const MAX_WAITING_TRIGGERS: usize = 4096;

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
    /// Whether a fault was published.
    reported: bool,
    /// New objects: tokens, copies and conjured cards. An object that only changes zones is not
    /// one.
    created: u64,
}

fn wide(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// The work limit in `result`, or `result` unchanged.
fn work_limit<T>(result: Result<T, Interrupt>) -> Result<Result<T, Interrupt>, WorkLimit> {
    match result {
        Err(Interrupt::Error(ChoiceError::WorkLimit(limit))) => Err(*limit),
        other => Ok(other),
    }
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

    /// The details of the first work-limit fault published since the last decision.
    pub(super) fn work_fault(&self) -> Option<&str> {
        self.play.domain.iter().find_map(|(_, event)| match event {
            OmniscientEvent::EngineFault { kind, details } if kind == WORK_LIMIT_EXCEEDED => {
                Some(details.as_str())
            }
            _ => None,
        })
    }

    /// A copy to go back to if `i` is left out, for an instruction that can find out only after
    /// a change that it creates too many objects: a replacement effect of the bus adds some.
    /// Every other limit is tested before anything changes.
    pub(super) fn creation_guard(&self, i: &Instruction) -> Option<Box<World>> {
        (self.replacements.creates_objects() && !is_flow(i)).then(|| Box::new(self.clone()))
    }

    /// CR 101.3, 609.3 by analogy: the instruction does nothing. Its costs, the answers already
    /// given and the random generator stay as they are.
    pub(super) fn leave_out(
        &mut self,
        guard: Option<Box<World>>,
        mut limit: WorkLimit,
        name: &'static str,
        object: Option<ObjectId>,
    ) {
        if let Some(guard) = guard {
            self.go_back(*guard);
        }
        limit.instruction = limit.instruction.or(Some(name));
        limit.object = limit.object.or(object);
        self.report_limit(&limit);
    }

    /// Restores `earlier` except for what must never be undone: the position of the random
    /// generator, the work done and the faults already published.
    fn go_back(&mut self, earlier: World) {
        let prng = self.game.prng().clone();
        let work = self.play.hooks.flow.work;
        let faults: Vec<_> = self
            .play
            .domain
            .iter()
            .skip(earlier.play.domain.len())
            .filter(|(_, e)| {
                matches!(e, OmniscientEvent::EngineFault { kind, .. } if kind == WORK_LIMIT_EXCEEDED)
            })
            .map(|(_, e)| e.clone())
            .collect();
        *self = earlier;
        *self.game.prng_mut() = prng;
        let created = self.play.hooks.flow.work.created;
        self.play.hooks.flow.work = Work { created, ..work };
        for fault in faults {
            self.publish(fault);
        }
    }

    /// CR 734.1. An action that exceeds a work limit is reversed, not refused: the player keeps
    /// priority and can pass.
    pub(super) fn reversing(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<(), Interrupt>,
    ) -> Result<(), Interrupt> {
        let before = self.clone();
        work_limit(f(self)).unwrap_or_else(|limit| {
            self.go_back(before);
            self.report_limit(&limit);
            self.play.reversed = true;
            Ok(())
        })
    }

    /// One step of a resolution that is not an instruction of its own. It tests its limits before
    /// it changes anything.
    pub(super) fn leaving_out(
        &mut self,
        name: &'static str,
        object: Option<ObjectId>,
        f: impl FnOnce(&mut Self) -> Result<(), Interrupt>,
    ) -> Result<(), Interrupt> {
        work_limit(f(self)).unwrap_or_else(|limit| {
            self.leave_out(None, limit, name, object);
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

/// `result`, with a work limit taken out of it.
pub(super) fn split_limit(
    result: Result<(), Interrupt>,
) -> (Result<(), Interrupt>, Option<WorkLimit>) {
    match work_limit(result) {
        Ok(result) => (result, None),
        Err(limit) => (Ok(()), Some(limit)),
    }
}

#[cfg(test)]
#[path = "work_limits_tests.rs"]
mod tests;
