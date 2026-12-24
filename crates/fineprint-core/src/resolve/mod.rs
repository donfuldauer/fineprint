// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolution of spells and abilities: the top object of the stack resolves (REQ-CAST-002;
//! CR 608.1, 608.2, 608.2a-608.2n, 608.3, 608.3a-608.3f, 603.4, 603.5, 113.7a).
//!
//! [`resolve_top`] is one deterministic, suspendable procedure (a
//! [`ChoiceSession`](crate::choice::ChoiceSession) procedure) written against the narrow,
//! card-agnostic host seam [`ResolveState`]. It works on a clone of the state and writes the
//! caller's state back only when it finishes, so a suspended or failed run changes nothing.
//!
//! # Steps
//!
//! For an instant spell, a sorcery spell or an ability (CR 608.2):
//!
//! 1. **Intervening "if"** (CR 608.2a, 603.4): a triggered ability with an intervening "if"
//!    clause checks it first; if it is false, the ability is removed and does nothing.
//! 2. **Target recheck** ([`recheck_targets`]; CR 608.2b, 113.7a): each chosen target, per
//!    instance of the word "target", is illegal if it left its zone or no longer matches; the
//!    source's last known information is used if the source left its zone. If every target is
//!    illegal, the object does not resolve: an ability is removed, a spell goes to its owner's
//!    graveyard (or exile, for a paid flashback-style cost, CR 702.34a, 702.180a). Otherwise
//!    illegal targets are not affected.
//! 3. **Optional trigger** (CR 603.5): the "may" of an optional triggered ability is asked now
//!    with [`ask_optional_trigger`](crate::triggers::ask_optional_trigger); declining removes it.
//! 4. **Instructions** (CR 608.2c, 608.2d, 608.2h): each instruction runs once, in the order
//!    written, through [`ResolveState::execute_instruction`], with the [`TargetCheck`]. They all
//!    run even if the object leaves the stack meanwhile (CR 608.2m).
//! 5. **Final step** (CR 608.2n): an ability ceases to exist; a spell leaves the stack along
//!    [`spell_route`]: flashback or harmonize exile (CR 702.34a, 702.180a), Adventure exile
//!    (CR 716.3d), Omen shuffle (CR 721.3d), paradigm exile (CR 702.192a), buyback to hand
//!    (CR 702.27a), else the graveyard. An object that already left the stack has nothing left
//!    to do ([`FinalRoute::LeftTheStack`]).
//!
//! For a permanent spell (CR 608.3): with no target it enters the battlefield (CR 608.3a); with
//! targets it rechecks them (CR 608.3b): all illegal sends it to the graveyard, except a
//! bestowed Aura or mutating creature spell, which resolves as a creature spell (CR 702.103e,
//! 702.140b). An Aura enters attached to its target (CR 608.3c); a mutating creature spell with
//! a legal target merges with it through [`ResolveState::merge_with`] (CR 608.3d, 702.140c). A
//! permanent that cannot be put onto the battlefield goes to the graveyard (CR 608.3e). A copy
//! of a permanent spell enters as a token (CR 608.3f, 707.10f).
//!
//! # Out of scope
//!
//! The implementation of [`ResolveState`] on the real game state (the state has no stack or
//! ability registry yet; the integration unit owns it, docs/DECISIONS.md "#31 FP-030 —
//! Real-state environments belong to the integration unit") and its wiring to the heartbeat's
//! `HeartbeatHost::resolve_top`; the effect instructions (the effects units override
//! [`ResolveState::execute_instruction`]); rebound and cipher (they need delayed triggers and an
//! encode registry; the effects/keywords units); copies of spells (#66 FP-064), whose cleanup
//! off the stack is a state-based action (CR 704.5e).
//!
//! **Determinism.** No floats, no hash-ordered containers, no clock or I/O (R3): the outcome is
//! a function of the state and the recorded answers.

#![deny(missing_docs)]

mod procedure;
mod types;

#[cfg(test)]
mod tests;

pub(crate) use procedure::abandon_top;
pub use procedure::{ResolveState, recheck_targets, resolve_top, spell_route};
pub use types::{
    EntryKind, EntryMode, ExileInstead, ExileReason, FinalRoute, NoResolveReason,
    PermanentSpellKind, ResolveOutcome, SourceView, SpellDestination, SpellFacts, StackEntry,
    TargetCheck, TargetRecord,
};
