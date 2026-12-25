// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The work limits of a resolution (REQ-DSL-010, REQ-EVENT-001; docs/DECISIONS.md "#409 — What a
//! match does when a work limit is exceeded").

use core::fmt;

use fineprint_base::ids::{EffectId, ObjectId};

/// Which work limit was exceeded (REQ-DSL-010, REQ-EVENT-001, REQ-EVENT-002).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum WorkLimitKind {
    /// The count of one token instruction.
    TokenCount,
    /// The count of one DRAW.
    DrawCount,
    /// The count of one REPEAT.
    RepeatCount,
    /// The `maxIter` of a REPEAT_WHILE.
    RepeatWhile,
    /// The instructions of one resolution, nested ones included.
    Instructions,
    /// The objects created in one resolution.
    CreatedObjects,
    /// The events of one bus call.
    BusEvents,
    /// The nesting of replaced events.
    BusDepth,
    /// The replacements of one event.
    BusRepeats,
    /// The objects created by one event batch, replacements included.
    BatchObjects,
    /// The triggered abilities waiting to be put on the stack.
    Triggers,
    /// The range of a life total, a number of counters or marked damage. The number stays at the
    /// end of the range.
    Number,
}

/// A work limit that was exceeded: an engine capacity, never a rule of the game
/// (REQ-API-002). A live match leaves out what exceeded it and goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkLimit {
    /// Which limit.
    pub kind: WorkLimitKind,
    /// The wire name of the instruction concerned, if it is known.
    pub instruction: Option<&'static str>,
    /// The replacement or prevention effect that crossed a limit of the bus, if one did.
    pub effect: Option<EffectId>,
    /// The object whose instruction it is, if any.
    pub object: Option<ObjectId>,
    /// The count reached or asked for.
    pub count: u64,
    /// The limit.
    pub limit: u64,
}

impl WorkLimit {
    /// The limit `kind` of `limit`, exceeded by `count`, with nothing else known.
    #[must_use]
    pub fn new(kind: WorkLimitKind, count: u64, limit: u64) -> WorkLimit {
        WorkLimit {
            kind,
            instruction: None,
            effect: None,
            object: None,
            count,
            limit,
        }
    }

    /// With the wire name of the instruction concerned.
    #[must_use]
    pub fn of_instruction(mut self, name: &'static str) -> WorkLimit {
        self.instruction = Some(name);
        self
    }

    /// With the effect that crossed the limit.
    #[must_use]
    pub fn of_effect(mut self, effect: Option<EffectId>) -> WorkLimit {
        self.effect = effect;
        self
    }

    /// The text of the engine fault, for the trusted host only (REQ-CORE-004): the message,
    /// then every known member in a fixed order.
    #[must_use]
    pub fn details(&self) -> String {
        let mut text = format!("{self};");
        if let Some(name) = self.instruction {
            text.push_str(&format!(" instruction={name}"));
        }
        text.push_str(&format!(" count={} limit={}", self.count, self.limit));
        if let Some(object) = self.object {
            text.push_str(&format!(" object={}", object.get()));
        }
        if let Some(effect) = self.effect {
            text.push_str(&format!(" effect={}", effect.get()));
        }
        text
    }
}

impl fmt::Display for WorkLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let WorkLimit { count, limit, .. } = self;
        match self.kind {
            WorkLimitKind::TokenCount => {
                write!(f, "token count {count} is above the limit of {limit}")
            }
            WorkLimitKind::DrawCount => write!(f, "DRAW count {count} is above the limit {limit}"),
            WorkLimitKind::RepeatCount => {
                write!(f, "REPEAT count {count} is above the limit {limit}")
            }
            WorkLimitKind::RepeatWhile => {
                write!(f, "engine fault: REPEAT_WHILE exceeded maxIter {limit}")
            }
            WorkLimitKind::Instructions => {
                write!(f, "more than {limit} instructions in one resolution")
            }
            WorkLimitKind::CreatedObjects => {
                write!(f, "more than {limit} objects created in one resolution")
            }
            WorkLimitKind::BusEvents => {
                write!(f, "more than {limit} events taken up by one bus call")
            }
            WorkLimitKind::BusDepth => write!(f, "child events nested deeper than {limit}"),
            WorkLimitKind::BusRepeats => {
                write!(f, "more than {limit} replacement applications to one event")
            }
            WorkLimitKind::BatchObjects => {
                write!(f, "more than {limit} objects created by one event batch")
            }
            WorkLimitKind::Triggers => {
                write!(f, "trigger limit exceeded: more than {limit} waiting")
            }
            WorkLimitKind::Number => write!(f, "a number is outside the range up to {limit}"),
        }
    }
}

impl std::error::Error for WorkLimit {}

impl From<WorkLimit> for super::ChoiceError {
    fn from(e: WorkLimit) -> super::ChoiceError {
        super::ChoiceError::WorkLimit(Box::new(e))
    }
}

impl From<WorkLimit> for super::Interrupt {
    fn from(e: WorkLimit) -> super::Interrupt {
        super::Interrupt::Error(e.into())
    }
}
