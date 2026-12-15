// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The invocation contract of a native effect: the call, the output, the host seam and the
//! function type (REQ-DSL-015, SRS §14.8, REQ-EVENT-001).

use std::collections::BTreeMap;

use fineprint_base::ids::{ObjectId, PlayerId};
use serde_json::Value;

use super::NativeKey;
use crate::choice::{ChoiceContext, Interrupt};
use crate::effects::EffectHost;
use crate::replacement::BusReport;
use crate::turn::{PlayerControl, RestartHost};

/// One call of a native effect (REQ-DSL-015).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeCall<'a> {
    /// The registered key called.
    pub key: &'a NativeKey,
    /// The call's opaque parameters (untrusted: the native checks them, R12).
    pub params: &'a BTreeMap<String, Value>,
    /// The controller of the spell or ability whose effect calls the native.
    pub controller: PlayerId,
    /// The source object of that spell or ability, if any.
    pub source: Option<ObjectId>,
}

/// What a native effect did (REQ-DSL-015, REQ-EVENT-001).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeOutput {
    /// The report of every [`EffectHost::emit`] call the native made, in call order.
    pub bus: Vec<BusReport>,
}

/// The game as a native effect sees and changes it (REQ-DSL-015): an [`EffectHost`] (whose
/// [`EffectHost::emit`] runs the replacement bus) plus optional procedure seams. Every seam
/// defaults to `None`, so a host that offers none needs only `impl NativeHost for X {}`.
pub trait NativeHost: EffectHost {
    /// Execute a version-one keyword action through the host's game procedures.
    ///
    /// # Errors
    /// A missing host or invalid arguments are procedure errors. Pending decisions propagate.
    fn keyword_action(
        &mut self,
        call: &NativeCall<'_>,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<NativeOutput, Interrupt> {
        Err(Interrupt::Error(crate::choice::ChoiceError::Procedure(
            format!("no action host for {}", call.key),
        )))
    }

    /// CR 707.12: create a card copy and cast it.
    ///
    /// # Errors
    /// Invalid arguments, unavailable casts and pending decisions propagate.
    fn cast_copy_of_card(
        &mut self,
        _call: &NativeCall<'_>,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<NativeOutput, Interrupt> {
        Err(Interrupt::Error(crate::choice::ChoiceError::Procedure(
            "card copy casting unavailable".into(),
        )))
    }
    /// The player-controlling effects (REQ-TURN-003), if this host has them.
    fn player_control_mut(&mut self) -> Option<&mut PlayerControl> {
        None
    }

    /// Resolution seam for CR 725.1 and CR 725.2.
    fn end_turn_host(&mut self) -> Option<&mut dyn crate::turn::EndTurnHost> {
        None
    }

    /// The game-restart seam (REQ-TURN-003), if this host has it.
    fn restart_host(&mut self) -> Option<&mut dyn RestartHost> {
        None
    }
}

/// A native effect (REQ-DSL-015, SRS §14.8, REQ-CORE-001).
///
/// Contract:
/// - It is a pure function of the host state, its params and the state's PRNG
///   ([`EffectHost::random_below`]); it reads and writes nothing else: no clock, no globals, no
///   I/O (R3).
/// - It changes the game ONLY through [`EffectHost::emit`] (so every replacement, prevention
///   and trigger applies, REQ-EVENT-001) or through the procedure seams of [`NativeHost`].
/// - It returns the [`BusReport`] of each of its own `emit` calls in [`NativeOutput::bus`], in
///   order.
/// - It asks its choices before it mutates wherever it can, and is re-runnable from the base
///   state with the recorded answers (the [`ChoiceSession`](crate::choice::ChoiceSession)
///   contract); [`Interrupt::Pending`] propagates unchanged.
/// - It treats its params as untrusted (R12) and never panics on them.
pub type NativeFn = fn(
    &mut dyn NativeHost,
    &NativeCall<'_>,
    &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt>;
