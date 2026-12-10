// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Mutate casting and merging (CR 702.140, 731.2, 731.3) (REQ-OBJ-002).
//!
//! Casting with mutate is an alternative cost (CR 702.140a, 601.2b): the caller chooses it as
//! the spell is cast and then checks the target with [`can_target_for_mutate`].

use fineprint_base::ids::{ObjectId, PlayerId};

use crate::layouts::{LayoutError, MergeSide, MergedComponent, MergedPermanent};

/// The creature a mutating creature spell targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MutateTarget {
    /// The object.
    pub object: ObjectId,
    /// It is on the battlefield.
    pub on_battlefield: bool,
    /// It is a creature.
    pub is_creature: bool,
    /// It has the Human creature type.
    pub is_human: bool,
    /// Its owner.
    pub owner: PlayerId,
}

/// Why an object is not a legal target of a mutating creature spell; see
/// [`can_target_for_mutate`] for the check order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutateError {
    /// It is not on the battlefield.
    NotOnBattlefield,
    /// It is not a creature.
    NotCreature,
    /// It is a Human.
    Human,
    /// Its owner is not the spell's owner.
    OwnerMismatch,
}

/// Whether `target` is a legal target for a mutating creature spell owned by `spell_owner`
/// (CR 702.140a: "a non-Human creature with the same owner as this spell").
///
/// # Errors
/// The first failing check, in this order: [`MutateError::NotOnBattlefield`],
/// [`MutateError::NotCreature`], [`MutateError::Human`], [`MutateError::OwnerMismatch`].
pub fn can_target_for_mutate(
    target: &MutateTarget,
    spell_owner: PlayerId,
) -> Result<(), MutateError> {
    // CR 702.140a: a creature (a permanent on the battlefield).
    if !target.on_battlefield {
        return Err(MutateError::NotOnBattlefield);
    }
    if !target.is_creature {
        return Err(MutateError::NotCreature);
    }
    // CR 702.140a: non-Human.
    if target.is_human {
        return Err(MutateError::Human);
    }
    // CR 702.140a: with the same owner as this spell.
    if target.owner != spell_owner {
        return Err(MutateError::OwnerMismatch);
    }
    Ok(())
}

/// How a mutating creature spell resolves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutateResolution {
    /// It merges with the target, on the chosen side (CR 702.140c).
    Merge {
        /// On top of or under the target.
        side: MergeSide,
    },
    /// It ceases to be a mutating creature spell and resolves as a creature spell, entering the
    /// battlefield under its controller's control (CR 702.140b).
    CreatureSpell,
}

/// How a mutating creature spell resolves: with an illegal target as a creature spell
/// (CR 702.140b); with a legal target it merges on the side its controller chose
/// (CR 702.140c).
#[must_use]
pub fn mutate_resolution(target_still_legal: bool, chosen_side: MergeSide) -> MutateResolution {
    if target_still_legal {
        // CR 702.140c: it merges; the controller chooses top or bottom.
        MutateResolution::Merge { side: chosen_side }
    } else {
        // CR 702.140b: it continues resolving as a creature spell.
        MutateResolution::CreatureSpell
    }
}

/// Merges the resolving mutating spell `spell` with `permanent` on `side` (CR 702.140c, 731.2).
///
/// The result is a mutated permanent: it has all abilities of each component (CR 702.140e) and
/// its other characteristics from the topmost (CR 702.140e, 731.2a). It is the same object,
/// has not entered the battlefield and keeps the effects that applied to it (CR 731.2b,
/// 731.2c). `permanent` is unchanged.
#[must_use]
pub fn mutate_merge<'a>(
    permanent: &MergedPermanent<'a>,
    spell: MergedComponent<'a>,
    side: MergeSide,
) -> MergedPermanent<'a> {
    // CR 731.2: place the object on top of or under the permanent.
    let merged = permanent.merge(spell, side);
    // CR 702.140c: the resulting permanent is a mutated permanent. `merge` keeps at least
    // three components, so `new` cannot fail; the fallback is unreachable.
    MergedPermanent::new(merged.components().to_vec(), true).unwrap_or(merged)
}

/// The first mutation of the creature `target` (a single component) by `spell`: `Over` puts the
/// spell on top, `Under` puts the target on top; the result is a mutated permanent
/// (CR 702.140c, 731.2).
///
/// # Errors
/// None in practice: two components always satisfy [`MergedPermanent::new`]; its error is
/// passed through.
pub fn first_mutation<'a>(
    target: MergedComponent<'a>,
    spell: MergedComponent<'a>,
    side: MergeSide,
) -> Result<MergedPermanent<'a>, LayoutError> {
    // CR 702.140c: the spell's controller chooses top or bottom.
    let components = match side {
        MergeSide::Over => vec![spell, target],
        MergeSide::Under => vec![target, spell],
    };
    MergedPermanent::new(components, true)
}

/// Whether "whenever a creature mutates" abilities trigger: only when the spell merged
/// (CR 702.140d).
#[must_use]
pub fn mutates_trigger(resolution: &MutateResolution) -> bool {
    matches!(resolution, MutateResolution::Merge { .. })
}

/// A merged permanent leaving the battlefield (CR 731.3).
#[derive(Clone, Debug)]
pub struct MergedLeave<'a> {
    /// The number of objects that left the battlefield: 1 (CR 731.3).
    pub objects_leaving: usize,
    /// Each component put into the new zone, top to bottom
    /// ([`MergedPermanent::components_leaving`]).
    pub components: Vec<MergedComponent<'a>>,
}

/// `permanent` leaving the battlefield: one permanent leaves and each component is put into the
/// appropriate zone (CR 731.3).
///
/// The caller's contract (CR 731.3a-731.3e): the owner may arrange the components put into a
/// graveyard or library; an exiling player determines their timestamp order; an effect that
/// finds the new object finds every component; a replacement effect applied to the object
/// applies to all components.
#[must_use]
pub fn leaves_as_components<'a>(permanent: &MergedPermanent<'a>) -> MergedLeave<'a> {
    // CR 731.3: one permanent leaves; each component moves.
    MergedLeave {
        objects_leaving: permanent.object_count(),
        components: permanent.components_leaving(),
    }
}
