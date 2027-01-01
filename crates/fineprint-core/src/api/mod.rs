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
//! Two-player games run from opening hands through priority, spell and ability payment,
//! stack resolution, combat and state-based actions. The host offers only supported
//! action families. Rules parity remains [`ParityLevel::Partial`].
//!
//! # Views
//!
//! [`IRulesEngine::get_player_view`] returns the SRS 15.2 [`RedactedGameStateView`] of a
//! player or a spectator ([`Viewer`]), built by the `view` module on the projection `V(S, P)`;
//! [`IRulesEngine::get_omniscient_state`] returns the unredacted [`OmniscientGameState`] for
//! trusted hosts and tests only. The engine projects the live knowledge ledger for each viewer.
//! Send only [`StepResult::domain_events`] to the acting player. Project the same delta
//! for any other seat or spectator with [`IRulesEngine::get_domain_events`].

#![deny(missing_docs)]

pub mod artifact;
mod domain;
mod engine;
mod host;
pub(crate) use host::smoke::{SpellTrial, TrialRun};
#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use host::{
    TURN_DEEDS, check_chosen_x, check_cost_sizes, check_event_subjects, check_inline_tokens,
    check_mode_counts, conditional_ability, mana_value_source, melded_value_source, modal_query,
    names_activated_keyword, room_base, unplayable_keyword,
};
mod types;
mod wire;
pub(crate) use wire::ResponseWire;

#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod wire_tests;

pub use crate::fork::UnknownCardPrior;
pub use crate::view::{OmniscientGameState, RedactedGameStateView, ViewError, Viewer};
pub(crate) use engine::inspect::contributions;
pub use engine::inspect::{
    EvaluatedObjectBreakdown, LayerContribution, LegalityExplanation, RuleModifier,
};
pub use engine::{
    ForkOptions, IRulesEngine, MAX_LIBRARY_CARDS, MAX_SEATS, RulesEngine, SUPPORTED_SEATS,
};
pub use fineprint_base::ids::PlayerId;
pub use host::UNSUPPORTED;

/// Whether the live mana adapter recognizes this ability's cost and fixed output.
/// Registration and the in-game checks still apply.
#[must_use]
pub fn supports_fixed_mana(a: &fineprint_dsl::ability::ActivatedAbilityAST) -> bool {
    host::World::fixed_production(a).is_ok()
}
pub use types::{
    ApiError, CardDatabaseArtifact, CoverageReport, EngineInfo, GameOver, GameOverReason,
    MatchConfig, MatchSessionId, ParityLevel, ParityReport, PlayerAction, PriorityYieldConfig,
    RegistrationIssue, RegistrationReport, StepResult, YieldPoint,
};

#[cfg(test)]
mod play_tests;

#[cfg(test)]
mod effects_tests;

#[cfg(test)]
mod shortcut_tests;
