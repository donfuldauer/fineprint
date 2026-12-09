// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Adventure and Omen cast modes and where such a spell goes when it leaves the stack
//! (CR 716.3, 721.3, 601.2b) (REQ-OBJ-002).

use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};

use crate::layouts::CastChoice;

/// How a card is cast: normally, as an Adventure (CR 716.3) or as an Omen (CR 721.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CastMode {
    /// With its normal characteristics.
    Normal,
    /// As an Adventure (CR 716.3).
    Adventure,
    /// As an Omen (CR 721.3).
    Omen,
}

/// The permission the card is being cast under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastPermission {
    /// Any permission that doesn't restrict the mode.
    Normal,
    /// The permission to play a card exiled by a resolving Adventure: not as an Adventure
    /// (CR 716.3d).
    ExiledNotAsAdventure,
}

/// The modes `def` may be cast in under `permission`, `Normal` first: `Adventure` for an
/// ADVENTURER definition and `Omen` for an OMEN definition, only with
/// [`CastPermission::Normal`] (CR 716.3, 721.3, 716.3d).
///
/// The mode is chosen as the spell is cast; a spell uses one alternative method of casting
/// (CR 601.2b). Which zones a card may be cast from is the caller's decision.
#[must_use]
pub fn cast_modes(def: &CardDefinitionDSL, permission: CastPermission) -> Vec<CastMode> {
    let mut out = vec![CastMode::Normal];
    // CR 716.3d: a card exiled by its Adventure can't be cast as an Adventure that way.
    if permission != CastPermission::Normal {
        return out;
    }
    match def.layout {
        // CR 716.3: the player chooses to play it normally or as an Adventure.
        LayoutBehavior::Adventurer => out.push(CastMode::Adventure),
        // CR 721.3: the player chooses to cast it normally or as an Omen.
        LayoutBehavior::Omen => out.push(CastMode::Omen),
        _ => {}
    }
    out
}

/// The [`CastChoice`] that selects the stack characteristics of a spell cast in `mode`
/// (CR 716.3b, 721.3b).
#[must_use]
pub fn cast_choice(mode: CastMode) -> CastChoice {
    match mode {
        CastMode::Normal => CastChoice::None,
        CastMode::Adventure => CastChoice::Adventure,
        CastMode::Omen => CastChoice::Omen,
    }
}

/// How a spell leaves the stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackExit {
    /// It resolves.
    Resolved,
    /// It is countered.
    Countered,
    /// It leaves the stack another way.
    LeftStack,
}

/// Where a spell goes as it leaves the stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpellDestination {
    /// Onto the battlefield (a resolving permanent spell).
    Battlefield,
    /// Exiled by its controller, who may play it but not as an Adventure
    /// ([`CastPermission::ExiledNotAsAdventure`], CR 716.3d).
    ExileWithPermission,
    /// Shuffled by its controller into its owner's library (CR 721.3d).
    ShuffleIntoLibrary,
    /// Wherever the normal rules put it; applied by the caller.
    Normal,
}

/// Where a spell cast in `mode` goes as it leaves the stack by `exit`.
///
/// A resolving Adventure is exiled with permission (CR 716.3d); a resolving Omen is shuffled
/// into its owner's library (CR 721.3d). An Adventure or Omen that is countered or otherwise
/// leaves the stack follows the normal rules. A spell cast normally goes onto the battlefield if
/// it is a resolving permanent spell, otherwise wherever the normal rules put it.
#[must_use]
pub fn spell_destination(
    mode: CastMode,
    is_permanent_spell: bool,
    exit: StackExit,
) -> SpellDestination {
    match (mode, exit) {
        // CR 716.3d: instead of its owner's graveyard, its controller exiles it.
        (CastMode::Adventure, StackExit::Resolved) => SpellDestination::ExileWithPermission,
        // CR 721.3d: its controller shuffles it into its owner's library.
        (CastMode::Omen, StackExit::Resolved) => SpellDestination::ShuffleIntoLibrary,
        (CastMode::Normal, StackExit::Resolved) if is_permanent_spell => {
            SpellDestination::Battlefield
        }
        _ => SpellDestination::Normal,
    }
}
