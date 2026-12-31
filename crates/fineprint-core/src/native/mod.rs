// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Native effects: the measured escape hatch of SRS §14.8 (REQ-DSL-015).
//!
//! A card that the schema cannot express calls a native effect,
//! `{"op":"NATIVE_EFFECT","id":"native.…","version":N,"params":{…}}`, registered in the
//! engine under a stable `id@version` ([`NativeKey`]) in a [`NativeRegistry`].
//!
//! - **Invocation contract.** A native is a [`NativeFn`]: a pure function of the host state,
//!   its params and the state's PRNG (REQ-CORE-001, R3). It changes the game only through
//!   [`EffectHost::emit`](crate::effects::EffectHost::emit), which runs the replacement bus, so
//!   every replacement and trigger still applies (REQ-EVENT-001), or through the procedure
//!   seams of [`NativeHost`]. [`NativeRegistry::invoke`] runs one call and returns a
//!   [`NativeReport`].
//! - **Conservative dependency.** Each native declares the layers and RuleSet kinds it may
//!   affect ([`NativeDeclaration`]); it cannot be trial-applied, so a dependency consumer asks
//!   [`NativeDeclaration::may_interact`] on [`NativeRegistry::effective_declaration`], which is
//!   always the registered declaration in full (SRS §6.2).
//! - **Load-time rejection.** [`NativeRegistry::check_definition`] rejects a definition that
//!   calls an unknown `id@version` or claims an undeclared layer or kind.
//! - **Usage counting.** [`NativeUsage`] and [`NativeUsageSummary`] count native calls for the
//!   coverage report (REQ-ING-013), separately from support status.
//! - **Serialization.** [`NativeRecord`] carries `id@version` and the params into state and
//!   replay (REQ-API-005).
//! - **First natives.** `native.turn.restart_game@1` ([`run_restart_game`]) and
//!   `native.turn.control_player@1` ([`run_control_player`]) wrap the turn-control procedures
//!   (REQ-TURN-003).
//!
//! No card-specific branch (R4); ordered containers and integer arithmetic only (R3); untrusted
//! keys, definitions and params never panic (R12).

#![deny(missing_docs)]

mod builtin;
mod declaration;
mod host;
mod key;
mod load;
mod record;
mod registry;
mod turn;
mod usage;

#[cfg(test)]
mod test_host;

#[cfg(test)]
mod declaration_tests;
#[cfg(test)]
mod invoke_tests;
#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod load_tests;
#[cfg(test)]
mod property_tests;
#[cfg(test)]
mod record_tests;
#[cfg(test)]
mod registry_tests;
#[cfg(test)]
mod turn_tests;
#[cfg(test)]
mod usage_tests;

pub use declaration::NativeDeclaration;
pub use host::{NativeCall, NativeFn, NativeHost, NativeOutput};
pub use key::{NativeError, NativeKey};
pub use record::NativeRecord;
pub use registry::{NativeRegistry, NativeReport, NativeSpec};
pub(crate) use turn::{ATTACK_OTHERS, ONLY_ATTACKERS, phase_opening_fault};
pub use turn::{CONTROL_PLAYER_ID, RESTART_GAME_ID, run_control_player, run_restart_game};
pub use usage::{NativeUsage, NativeUsageSummary};
