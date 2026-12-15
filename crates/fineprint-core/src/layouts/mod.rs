// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Base characteristics per layout and zone (REQ-OBJ-002).
//!
//! Given a card definition, the zone an object is in, how it was cast and its status
//! ([`LayoutQuery`]), a [`Layout`] returns the object's **base characteristics**, before any
//! layer effect, and its **mana value** (CR 202.3). Alternative characteristics (Adventure,
//! Omen, Prototype, the flipped half of a flip card) are plain definition data selected here; no
//! function in this module creates or returns a layer effect.
//!
//! Twelve layouts are supported, one unit struct each: [`NormalLayout`], [`SplitLayout`]
//! (CR 709), [`FlipLayout`] (CR 710), [`DfcNonmodalLayout`] and [`DfcModalLayout`] (CR 712),
//! [`AdventurerLayout`] (CR 716), [`OmenLayout`] (CR 721), [`PrototypeLayout`] (CR 719), and
//! [`LevelerLayout`] (CR 711), [`SagaLayout`] (CR 715), [`ClassLayout`] (CR 717) and
//! [`CaseLayout`] (CR 720), which select their printed characteristics in every zone and expose
//! their gating abilities as [`Gating`] data only. [`layout_for`] maps a
//! [`LayoutBehavior`](fineprint_dsl::card::LayoutBehavior) to its layout; every other behavior
//! is [`LayoutError::UnsupportedLayout`].
//!
//! Each layout requires an exact set of face kinds (looked up by kind, never by index), and the
//! cast choice is consulted only on the stack and, for a prototype card, the battlefield. Errors
//! are checked in the order [`LayoutError::LayoutMismatch`], [`LayoutError::BadFaces`],
//! [`LayoutError::InvalidCast`], [`LayoutError::Object`]. No function panics on any definition
//! shape.
//!
//! Mana value and colors are computed by [`crate::objects`] ([`crate::objects::mana_value`],
//! [`crate::objects::base_colors`]); nothing here reimplements that arithmetic.
//!
//! **Standalone scope.** This module is not wired into `GameState`, its Merkle layout or its wire
//! form; the integration unit does that. It is integer-only and uses no hash-ordered container
//! (REQ-CORE-006).
//!
//! **Composite layouts.** ROOM, MELD, STATION, PREPARATION and MUTATE are implemented as
//! dedicated APIs, not through [`layout_for`] (which still returns
//! [`LayoutError::UnsupportedLayout`] for them until the integration unit wires them in):
//! [`RoomLayout`] with [`RoomQuery`] and [`RoomDoors`] (CR 709.5); [`MeldLayout`] and
//! [`MeldedPair`] (CR 713); [`StationLayout`] and [`active_station_symbols`] (CR 722);
//! [`PreparationLayout`], [`prepare_spell_characteristics`] and [`become_prepared`] (CR 723);
//! [`MutateLayout`] and [`MergedPermanent`] (CR 702.140, 731). Their actions are in
//! [`actions`] (re-exported here): the Room unlock special action, lock and unlock effects and
//! their triggers (CR 116.2m, 709.5c-709.5j); melding and a melded permanent leaving the
//! battlefield (CR 701.42, 713.8); the station ability (CR 702.184); creating and casting a
//! prepare copy (CR 723.3); mutating and a merged permanent leaving the battlefield
//! (CR 702.140, 731.3); and the Adventure and Omen cast modes (CR 716.3, 721.3).
//!
//! **Out of scope here** (later work): the ATTRACTION layout, tokens (TOKEN, DFC_TOKEN),
//! variant layouts (PLANAR, SCHEME, VANGUARD, CONSPIRACY, DUNGEON), applying face-down status
//! (the [`FaceDownProfile`] data and the reveal rule [`must_reveal_on_leave`] are here, CR 708.2,
//! 708.9; the layer-1b effect is [`crate::layers::face_down_effect`]), copy
//! effects (only the `copying_back_face` mana-value flag is modelled), level/lore counters and
//! designations, and the layer system.

pub mod actions;
mod alternative;
mod dfc;
mod facedown;
mod faces;
mod flip;
mod meld;
mod merged;
mod preparation;
mod printed;
mod room;
mod split;
mod station;
mod types;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_composite;

use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};
use fineprint_dsl::vocab::RulesVocabulary;

pub use actions::{
    CastMode, CastPermission, DoorChange, LeaveZone, LeavingCard, MeldCard, MeldLeave, MeldRefusal,
    MergedLeave, MutateError, MutateResolution, MutateTarget, OrderRule, PrepareCastError,
    PrepareCopyState, SpellDestination, StackExit, StationActivation, StationCreature,
    StationError, StationView, UNLOCK_LEFT, UNLOCK_RIGHT, UnlockError, UnlockTiming, UnlockTrigger,
    can_cast_prepare_copy, can_meld, can_target_for_mutate, can_unlock, cast_choice,
    cast_from_card_allowed, cast_modes, copy_survives, create_prepare_copy, entry_unlock_triggers,
    first_mutation, leaves_as_components, lock_half, meld, melded_leaves, mutate_merge,
    mutate_resolution, mutates_trigger, parse_unlock_kind, prepared_after_cast,
    prepared_after_unprepare, spell_destination, station_activate, station_view, unlock_cost,
    unlock_half, unlock_kind, unlock_triggers, unlockable_halves,
};
pub use alternative::{AdventurerLayout, OmenLayout, PrototypeLayout};
pub use dfc::{DfcModalLayout, DfcNonmodalLayout};
pub use facedown::{FaceDownCause, FaceDownProfile, must_reveal_on_leave};
pub use flip::FlipLayout;
pub use meld::{MeldLayout, MeldedPair};
pub use merged::{MergeSide, MergedComponent, MergedPermanent, MutateLayout};
pub use preparation::{
    PREPARED_DESIGNATION, PreparationLayout, become_prepared, prepare_spell_characteristics,
};
pub use printed::{CaseLayout, ClassLayout, LevelerLayout, NormalLayout, SagaLayout};
pub use room::{RoomDoors, RoomLayout, RoomQuery};
pub use split::SplitLayout;
pub use station::{StationLayout, StationSymbol, active_station_symbols};
pub use types::{CastChoice, FaceUp, Gating, Layout, LayoutError, LayoutQuery, LayoutStatus};

use crate::objects::{Characteristics, ManaValueContext};

/// The layout object for `behavior`.
///
/// # Errors
/// [`LayoutError::UnsupportedLayout`] for every behavior outside the twelve supported layouts.
pub fn layout_for(behavior: LayoutBehavior) -> Result<&'static dyn Layout, LayoutError> {
    Ok(match behavior {
        LayoutBehavior::Normal => &NormalLayout,
        LayoutBehavior::Split => &SplitLayout,
        LayoutBehavior::Flip => &FlipLayout,
        LayoutBehavior::DfcNonmodal => &DfcNonmodalLayout,
        LayoutBehavior::DfcModal => &DfcModalLayout,
        LayoutBehavior::Adventurer => &AdventurerLayout,
        LayoutBehavior::Omen => &OmenLayout,
        LayoutBehavior::Prototype => &PrototypeLayout,
        LayoutBehavior::Leveler => &LevelerLayout,
        LayoutBehavior::Saga => &SagaLayout,
        LayoutBehavior::Class => &ClassLayout,
        LayoutBehavior::Case => &CaseLayout,
        LayoutBehavior::Room
        | LayoutBehavior::Meld
        | LayoutBehavior::Attraction
        | LayoutBehavior::Station
        | LayoutBehavior::Preparation
        | LayoutBehavior::Mutate
        | LayoutBehavior::Token
        | LayoutBehavior::DfcToken
        | LayoutBehavior::Planar
        | LayoutBehavior::Scheme
        | LayoutBehavior::Vanguard
        | LayoutBehavior::Conspiracy
        | LayoutBehavior::Dungeon => return Err(LayoutError::UnsupportedLayout(behavior)),
    })
}

/// The base characteristics of an object with definition `def`, using the layout `def.layout`
/// ([`Layout::base_characteristics`]).
///
/// # Errors
/// [`LayoutError::UnsupportedLayout`], then as [`Layout::base_characteristics`].
pub fn base_characteristics(
    def: &CardDefinitionDSL,
    query: &LayoutQuery,
    vocab: &RulesVocabulary,
) -> Result<Characteristics, LayoutError> {
    layout_for(def.layout)?.base_characteristics(def, query, vocab)
}

/// The mana value of an object with definition `def`, using the layout `def.layout`
/// ([`Layout::mana_value`]).
///
/// # Errors
/// [`LayoutError::UnsupportedLayout`], then as [`Layout::mana_value`].
pub fn mana_value(
    def: &CardDefinitionDSL,
    query: &LayoutQuery,
    ctx: ManaValueContext,
    vocab: &RulesVocabulary,
) -> Result<i64, LayoutError> {
    layout_for(def.layout)?.mana_value(def, query, ctx, vocab)
}

/// The gating data of `def`, using the layout `def.layout` ([`Layout::gating`]).
///
/// # Errors
/// [`LayoutError::UnsupportedLayout`], then as [`Layout::gating`].
pub fn gating(def: &CardDefinitionDSL) -> Result<Option<Gating>, LayoutError> {
    layout_for(def.layout)?.gating(def)
}
