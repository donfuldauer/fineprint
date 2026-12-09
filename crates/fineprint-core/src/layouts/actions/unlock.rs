// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! ROOM unlock (CR 116.2m, 709.5c-709.5j): the unlock special action, lock and unlock effects,
//! and the "unlock" and "fully unlock" triggers (REQ-OBJ-002).
//!
//! Entering the battlefield with the cast half unlocked is [`RoomDoors::on_enter`] (CR 709.5d);
//! [`entry_unlock_triggers`] gives the triggers that entry produces (CR 709.5h, 709.5i).

use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use fineprint_dsl::mana::ManaCostDSL;
use fineprint_dsl::vocab::RulesVocabulary;

use crate::layouts::faces::faces;
use crate::layouts::{LayoutError, RoomDoors, RoomLayout, RoomQuery};
use crate::objects::SplitHalf;
use crate::zones::ZoneKind;

/// The special-action kind that unlocks the left half of a Room (CR 116.2m, 709.5e).
pub const UNLOCK_LEFT: &str = "UNLOCK_LEFT";

/// The special-action kind that unlocks the right half of a Room (CR 116.2m, 709.5e).
pub const UNLOCK_RIGHT: &str = "UNLOCK_RIGHT";

/// The special-action kind that unlocks `half`: [`UNLOCK_LEFT`] or [`UNLOCK_RIGHT`].
#[must_use]
pub fn unlock_kind(half: SplitHalf) -> &'static str {
    match half {
        SplitHalf::Left => UNLOCK_LEFT,
        SplitHalf::Right => UNLOCK_RIGHT,
    }
}

/// The half a special-action kind unlocks: the exact inverse of [`unlock_kind`].
///
/// Untrusted input: every other string, including the half-less `"UNLOCK"` kind and `""`, is
/// `None`.
#[must_use]
pub fn parse_unlock_kind(kind: &str) -> Option<SplitHalf> {
    match kind {
        UNLOCK_LEFT => Some(SplitHalf::Left),
        UNLOCK_RIGHT => Some(SplitHalf::Right),
        _ => None,
    }
}

/// The facts about a player and the game that decide whether they may take the unlock special
/// action now (CR 116.2m, 709.5e).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnlockTiming {
    /// The player has priority.
    pub has_priority: bool,
    /// The stack is empty.
    pub stack_empty: bool,
    /// It is a main phase.
    pub main_phase: bool,
    /// It is the player's own turn.
    pub own_turn: bool,
    /// The player controls the Room permanent.
    pub controls_permanent: bool,
}

/// Why the unlock special action can't be taken; see [`can_unlock`] for the check order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnlockError {
    /// The object is not a permanent on the battlefield.
    NotOnBattlefield,
    /// The half is already unlocked.
    NotLocked,
    /// The player doesn't control the permanent.
    NotController,
    /// The player doesn't have priority.
    NoPriority,
    /// The stack is not empty.
    StackNotEmpty,
    /// It is not a main phase.
    NotMainPhase,
    /// It is not the player's turn.
    NotOwnTurn,
}

/// The unlock cost of `half` of a Room with definition `def`: that half's own printed mana
/// cost (CR 116.2m, 709.5e: "pay the mana cost of a locked half"). `None` if the half has no
/// mana cost.
///
/// # Errors
/// As the [`RoomLayout`] selection, in this order: [`LayoutError::LayoutMismatch`] unless `def`
/// is a ROOM definition; [`LayoutError::BadFaces`] unless its faces are exactly one left and one
/// right half with one shared type line (CR 709.5a); [`LayoutError::Object`] if a half's type
/// line is rejected by the bundled rules vocabulary ([`RulesVocabulary::bundled`], a write-once
/// memo of embedded data; DECISIONS.md, #65 FP-063).
pub fn unlock_cost(
    def: &CardDefinitionDSL,
    half: SplitHalf,
) -> Result<Option<ManaCostDSL>, LayoutError> {
    // The Room selection (CR 709.5a) with the same errors as `RoomLayout`; the pinned signature
    // has no vocabulary parameter, so the bundled vocabulary is used. It cannot fail to load (the
    // test suite guards the embedded file); if it did, only the face checks below would run.
    if let Ok(vocab) = RulesVocabulary::bundled() {
        RoomLayout.base_characteristics(def, &RoomQuery::new(ZoneKind::Hand), vocab)?;
    }
    let [left, right] = faces(
        LayoutBehavior::Room,
        def,
        [FaceKind::LeftHalf, FaceKind::RightHalf],
    )?;
    // CR 709.5e: the unlock cost is the mana cost of that half.
    let face = match half {
        SplitHalf::Left => left,
        SplitHalf::Right => right,
    };
    Ok(face.mana_cost.clone())
}

/// Whether the controller described by `timing` may unlock `half` of a Room permanent in `zone`
/// with `doors` now (CR 116.2m, 709.5e). Paying the cost is the caller's job.
///
/// # Errors
/// The first failing check, in this order: [`UnlockError::NotOnBattlefield`],
/// [`UnlockError::NotLocked`], [`UnlockError::NotController`], [`UnlockError::NoPriority`],
/// [`UnlockError::StackNotEmpty`], [`UnlockError::NotMainPhase`], [`UnlockError::NotOwnTurn`].
pub fn can_unlock(
    doors: RoomDoors,
    half: SplitHalf,
    zone: ZoneKind,
    timing: UnlockTiming,
) -> Result<(), UnlockError> {
    // CR 709.5c: the unlocked designations belong to a permanent on the battlefield.
    if zone != ZoneKind::Battlefield {
        return Err(UnlockError::NotOnBattlefield);
    }
    // CR 709.5e: only a locked half can be unlocked this way.
    if doors.is_unlocked(half) {
        return Err(UnlockError::NotLocked);
    }
    // CR 709.5e: "a player who controls a permanent".
    if !timing.controls_permanent {
        return Err(UnlockError::NotController);
    }
    // CR 116.2m, 709.5e: any time they have priority and the stack is empty during a main
    // phase of their turn.
    if !timing.has_priority {
        return Err(UnlockError::NoPriority);
    }
    if !timing.stack_empty {
        return Err(UnlockError::StackNotEmpty);
    }
    if !timing.main_phase {
        return Err(UnlockError::NotMainPhase);
    }
    if !timing.own_turn {
        return Err(UnlockError::NotOwnTurn);
    }
    Ok(())
}

/// The halves the player may unlock now, left before right: each half that is locked, whose
/// unlock cost is payable (`payable[0]` left, `payable[1]` right) and for which [`can_unlock`]
/// is `Ok` (CR 116.2m, 709.5e).
///
/// Each half is a separate special action, so with both halves locked and payable at a legal
/// time both are returned.
#[must_use]
pub fn unlockable_halves(
    doors: RoomDoors,
    zone: ZoneKind,
    timing: UnlockTiming,
    payable: [bool; 2],
) -> Vec<SplitHalf> {
    [
        (SplitHalf::Left, payable[0]),
        (SplitHalf::Right, payable[1]),
    ]
    .into_iter()
    .filter(|&(half, pay)| {
        pay && !doors.is_unlocked(half) && can_unlock(doors, half, zone, timing).is_ok()
    })
    .map(|(half, _)| half)
    .collect()
}

/// The result of unlocking or locking one half of a Room permanent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DoorChange {
    /// The half chosen.
    pub half: SplitHalf,
    /// The doors after the change.
    pub doors: RoomDoors,
    /// The designations changed.
    pub changed: bool,
    /// This change unlocked a half and both halves are now unlocked (CR 709.5i).
    pub fully_unlocked: bool,
}

/// Unlocks `half` (CR 709.5f): the permanent is given that half's unlocked designation.
///
/// Unlocking a half that is already unlocked changes nothing (`changed` and `fully_unlocked`
/// false, doors unchanged): there is no locked half to choose (DECISIONS.md, #65 FP-063).
#[must_use]
pub fn unlock_half(doors: RoomDoors, half: SplitHalf) -> DoorChange {
    if doors.is_unlocked(half) {
        return DoorChange {
            half,
            doors,
            changed: false,
            fully_unlocked: false,
        };
    }
    // CR 709.5f: the permanent is given the appropriate unlocked designation.
    let after = doors.with_unlocked(half, true);
    DoorChange {
        half,
        doors: after,
        changed: true,
        // CR 709.5i: it had one designation and gets the other.
        fully_unlocked: after.left_unlocked && after.right_unlocked,
    }
}

/// Locks `half` (CR 709.5g): the permanent loses that half's unlocked designation.
///
/// Locking a half that is already locked changes nothing (`changed` false, doors unchanged):
/// there is no unlocked half to choose (DECISIONS.md, #65 FP-063). `fully_unlocked` is always
/// false.
#[must_use]
pub fn lock_half(doors: RoomDoors, half: SplitHalf) -> DoorChange {
    let changed = doors.is_unlocked(half);
    // CR 709.5g: the permanent loses the appropriate unlocked designation.
    DoorChange {
        half,
        doors: doors.with_unlocked(half, false),
        changed,
        fully_unlocked: false,
    }
}

/// An "unlock" or "fully unlock" trigger event (CR 709.5h, 709.5i).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnlockTrigger {
    /// The permanent was given the unlocked designation of this half (CR 709.5h).
    Unlocked(SplitHalf),
    /// The permanent now has both unlocked designations, having had at most one (CR 709.5i).
    FullyUnlocked,
}

/// The trigger events of a [`DoorChange`]: none for a no-op or a lock; `[Unlocked(half)]` for
/// an unlock that leaves the other half locked; `[Unlocked(half), FullyUnlocked]` when the
/// unlock completed both (CR 709.5h, 709.5i).
#[must_use]
pub fn unlock_triggers(change: &DoorChange) -> Vec<UnlockTrigger> {
    if !change.changed || !change.doors.is_unlocked(change.half) {
        return Vec::new();
    }
    // CR 709.5h: an unlock trigger, whenever the designation is given.
    let mut out = vec![UnlockTrigger::Unlocked(change.half)];
    // CR 709.5i: it had one of the two designations and gets the other.
    if change.doors.left_unlocked && change.doors.right_unlocked {
        out.push(UnlockTrigger::FullyUnlocked);
    }
    out
}

/// The trigger events when a Room permanent enters the battlefield with `doors` (from
/// [`RoomDoors::on_enter`], CR 709.5d): `Unlocked(Left)` if the left half is unlocked, then
/// `Unlocked(Right)` if the right half is, then `FullyUnlocked` iff both are.
///
/// CR 709.5h: the triggers apply whether the designation was given while entering or after.
/// CR 709.5i: a permanent that had neither designation and gains both fully unlocks.
#[must_use]
pub fn entry_unlock_triggers(doors: RoomDoors) -> Vec<UnlockTrigger> {
    let mut out = Vec::new();
    for half in [SplitHalf::Left, SplitHalf::Right] {
        if doors.is_unlocked(half) {
            out.push(UnlockTrigger::Unlocked(half));
        }
    }
    if doors.left_unlocked && doors.right_unlocked {
        out.push(UnlockTrigger::FullyUnlocked);
    }
    out
}
