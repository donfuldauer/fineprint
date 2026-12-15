// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Actions and procedures of the multi-part layouts (REQ-OBJ-002).
//!
//! - Room unlock: the unlock special action, lock and unlock effects and
//!   the unlock / fully-unlock triggers (CR 116.2m, 709.5c-709.5j).
//! - Meld: melding a meld pair and a melded permanent leaving the battlefield (CR 701.42,
//!   713.1a, 713.6, 713.8).
//! - Station: the station ability and the station symbols it feeds (CR 702.184, 722.2, 722.4).
//! - Preparation: creating and casting a prepare copy and the prepared designation
//!   (CR 723.3, 704.5e, 601.2i).
//! - Mutate: targeting, resolving and merging a mutating creature spell, and a merged permanent
//!   leaving the battlefield (CR 702.140, 731.2, 731.3).
//! - Adventure and Omen cast modes and where such a spell goes when it leaves the stack
//!   (CR 716.3, 721.3, 601.2b).
//!
//! # Room unlock
//!
//! Each half of a Room is a separate special-action kind ([`UNLOCK_LEFT`], [`UNLOCK_RIGHT`],
//! registered in [`crate::actions::SpecialActionRegistry`]), so a Room with both halves locked
//! and both unlock costs payable offers two distinct responses.
//!
//! **Standalone scope.** Like the rest of [`crate::layouts`], this module is pure and is not
//! wired into `GameState`: every input (zone, timing facts, counters, controllers) is supplied by
//! the caller, and every function is deterministic, integer-only and panic-free.

mod cast_mode;
mod meld;
mod mutate;
mod prepare;
mod station;
mod unlock;

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod cast_mode_tests;
#[cfg(test)]
mod meld_tests;
#[cfg(test)]
mod mutate_tests;
#[cfg(test)]
mod prepare_tests;
#[cfg(test)]
mod station_tests;
#[cfg(test)]
mod unlock_tests;

pub use cast_mode::{
    CastMode, CastPermission, SpellDestination, StackExit, cast_choice, cast_modes,
    spell_destination,
};
pub use meld::{
    LeaveZone, LeavingCard, MeldCard, MeldLeave, MeldRefusal, OrderRule, can_meld, meld,
    melded_leaves,
};
pub use mutate::{
    MergedLeave, MutateError, MutateResolution, MutateTarget, can_target_for_mutate,
    first_mutation, leaves_as_components, mutate_merge, mutate_resolution, mutates_trigger,
};
pub use prepare::{
    PrepareCastError, PrepareCopyState, can_cast_prepare_copy, cast_from_card_allowed,
    copy_survives, create_prepare_copy, prepared_after_cast, prepared_after_unprepare,
};
pub use station::{
    StationActivation, StationCreature, StationError, StationView, station_activate, station_view,
};
pub use unlock::{
    DoorChange, UNLOCK_LEFT, UNLOCK_RIGHT, UnlockError, UnlockTiming, UnlockTrigger, can_unlock,
    entry_unlock_triggers, lock_half, parse_unlock_kind, unlock_cost, unlock_half, unlock_kind,
    unlock_triggers, unlockable_halves,
};
