// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The public engine API facade (REQ-API-001, REQ-API-002, REQ-ARCH-000; SRS 13.1, 13.2).
//!
//! [`IRulesEngine`] is the Rust rendering of the SRS 13.2 interface for the methods of this
//! unit (`getEngineInfo`, `registerCardDatabase`, `validateDeck`, `createMatch`,
//! `submitAction`, `concede`, `submitTimeout`, `setPlayerYields`, `getPendingChoice`,
//! `serializeState` / `deserializeState`, `getPlayerView`, `getOmniscientState`);
//! [`RulesEngine`] implements it. The FFI, .NET and
//! WebAssembly bindings wrap this trait later.
//!
//! # A synchronous state-transition library
//!
//! The engine does no I/O, reads no clock and no environment, and keeps no global state
//! (REQ-API-001, R3). The host calls [`IRulesEngine::submit_action`]; the engine applies the
//! answer and advances through every turn-based action, state-based action and step until a
//! player must decide or the game ends, and returns a [`StepResult`]. Time limits are the
//! host's: it calls [`IRulesEngine::submit_timeout`].
//!
//! # How a match runs
//!
//! A match is a sequence of runs of one procedure over the engine components (see the
//! `host` submodule): the game start, then one run per turn. Each run is a
//! [`ChoiceSession`](crate::choice::ChoiceSession): a decision suspends it, and an accepted
//! answer re-runs it from its base state with every answer so far (the choice protocol's
//! deterministic re-execution). When a run finishes, the next starts from its final state.
//! Request ids are counted across the whole match.
//!
//! # Scope of this version
//!
//! Passing priority, the game start and mulligans, the turn structure, drawing (and losing by
//! drawing from an empty library), state-based actions, concessions, timeouts and the end of a
//! game of two work. Playing lands, casting spells, activating abilities and special actions
//! are refused with an [`ApiError::IllegalResponse`] whose message starts
//! `unsupported by the engine host:`. Rules parity is reported as
//! [`ParityLevel::Partial`] with the missing areas listed.
//!
//! # Views
//!
//! [`IRulesEngine::get_player_view`] returns the SRS 15.2 [`RedactedGameStateView`] of a
//! player or a spectator ([`Viewer`]), built by the `view` module on the projection `V(S, P)`;
//! [`IRulesEngine::get_omniscient_state`] returns the unredacted [`OmniscientGameState`] for
//! trusted hosts and tests only. The engine host tracks no knowledge beyond the implicit
//! entitlements yet (public information, the own hand, the controller of a face-down
//! permanent), so views withhold anything else. The events of a [`StepResult`] are omniscient
//! and are never client-safe.

#![deny(missing_docs)]

mod engine;
mod host;
mod types;
mod wire;

#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod wire_tests;

pub use crate::view::{OmniscientGameState, RedactedGameStateView, ViewError, Viewer};
pub use engine::{IRulesEngine, MAX_LIBRARY_CARDS, RulesEngine, SUPPORTED_SEATS};
pub use fineprint_base::ids::PlayerId;
pub use host::UNSUPPORTED;
pub use types::{
    ApiError, CardDatabaseArtifact, CoverageReport, EngineInfo, GameOver, GameOverReason,
    MatchConfig, MatchSessionId, ParityLevel, ParityReport, PlayerAction, PriorityYieldConfig,
    RegistrationIssue, RegistrationReport, StepResult, YieldPoint,
};
