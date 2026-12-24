// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A definition that can't be carried out (REQ-API-002, REQ-NET-004; docs/DECISIONS.md "#412 —
//! What a match does when a definition can't be carried out").

use core::fmt;

use fineprint_base::ids::{EffectId, ObjectId};

use super::{ChoiceError, Interrupt};

/// A part of a definition that the engine can't carry out (REQ-API-002). It is raised where the
/// definition is read, so it never says that an answer is wrong. A live match leaves out the
/// smallest unit that contains the part and goes on.
///
/// The [`Display`](fmt::Display) text names nothing of the match or the definition, because it
/// can reach a player (REQ-CORE-004). [`DefinitionError::details`] is for the trusted host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionError {
    /// The wire name of the instruction concerned, if it is known.
    pub instruction: Option<&'static str>,
    /// The ability concerned, if it is known.
    pub ability: Option<String>,
    /// The object whose definition it is, if any.
    pub object: Option<ObjectId>,
    /// The replacement or prevention effect concerned, if there is one.
    pub effect: Option<EffectId>,
    /// What can't be carried out.
    pub message: String,
}

impl DefinitionError {
    /// The error `message`, with nothing else known.
    #[must_use]
    pub fn new(message: impl Into<String>) -> DefinitionError {
        DefinitionError {
            instruction: None,
            ability: None,
            object: None,
            effect: None,
            message: message.into(),
        }
    }

    /// With the wire name of the instruction concerned, unless one is known.
    #[must_use]
    pub fn of_instruction(mut self, name: &'static str) -> DefinitionError {
        self.instruction.get_or_insert(name);
        self
    }

    /// With the ability concerned, unless one is known.
    #[must_use]
    pub fn of_ability(mut self, ability: &str) -> DefinitionError {
        self.ability.get_or_insert_with(|| ability.to_owned());
        self
    }

    /// With the object concerned, unless one is known.
    #[must_use]
    pub fn of_object(mut self, object: Option<ObjectId>) -> DefinitionError {
        self.object = self.object.or(object);
        self
    }

    /// With the replacement or prevention effect concerned, unless one is known.
    #[must_use]
    pub fn of_effect(mut self, effect: Option<EffectId>) -> DefinitionError {
        self.effect = self.effect.or(effect);
        self
    }

    /// The text of the engine fault, for the trusted host only (REQ-CORE-004): the message, then
    /// every known member in a fixed order.
    #[must_use]
    pub fn details(&self) -> String {
        let mut text = format!("{};", self.message);
        if let Some(name) = self.instruction {
            text.push_str(&format!(" instruction={name}"));
        }
        if let Some(ability) = &self.ability {
            text.push_str(&format!(" ability={ability}"));
        }
        if let Some(object) = self.object {
            text.push_str(&format!(" object={}", object.get()));
        }
        if let Some(effect) = self.effect {
            text.push_str(&format!(" effect={}", effect.get()));
        }
        text
    }
}

/// `result` for a host that tells definition errors apart (`typed`) or not. For the first, a choice
/// that a definition describes wrongly is a definition error too, and `instruction` is named. The
/// second gets a plain procedure error with the same text.
pub(crate) fn definition_errors<T>(
    typed: bool,
    instruction: Option<&'static str>,
    result: Result<T, Interrupt>,
) -> Result<T, Interrupt> {
    let named = |mut e: DefinitionError| {
        e.instruction = e.instruction.or(instruction);
        ChoiceError::from(e)
    };
    result.map_err(|interrupt| match interrupt {
        Interrupt::Error(ChoiceError::Definition(e)) => Interrupt::Error(if typed {
            named(*e)
        } else {
            ChoiceError::Procedure(e.message)
        }),
        // Raised only while a request is built, before anyone is asked.
        Interrupt::Error(
            e @ (ChoiceError::InvalidSpec(_)
            | ChoiceError::MissingCandidates
            | ChoiceError::Unsatisfiable(_)
            | ChoiceError::NoDefault),
        ) if typed => Interrupt::Error(named(DefinitionError::new(e.to_string()))),
        other => other,
    })
}

impl fmt::Display for DefinitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a definition can't be carried out")
    }
}

impl std::error::Error for DefinitionError {}

impl From<DefinitionError> for ChoiceError {
    fn from(e: DefinitionError) -> ChoiceError {
        ChoiceError::Definition(Box::new(e))
    }
}

impl From<DefinitionError> for Interrupt {
    fn from(e: DefinitionError) -> Interrupt {
        Interrupt::Error(e.into())
    }
}
