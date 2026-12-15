// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Melding a meld pair and a melded permanent leaving the battlefield (CR 701.42, 713.1a,
//! 713.6, 713.8) (REQ-OBJ-002).

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::card::CardDefinitionDSL;

use crate::layouts::{LayoutError, MeldedPair};

/// One object an effect instructs a player to meld.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeldCard<'a> {
    /// The object.
    pub object: ObjectId,
    /// Its card definition.
    pub def: &'a CardDefinitionDSL,
    /// The object is a token.
    pub is_token: bool,
}

/// Why two objects can't be melded; see [`can_meld`] for the check order.
///
/// A refused meld leaves both objects in their current zone (CR 701.42c): the caller moves
/// nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeldRefusal {
    /// Both arguments are the same object.
    SameObject,
    /// One of the objects is a token (CR 701.42b).
    Token,
    /// The cards aren't meld cards or don't form a meld pair (CR 701.42b); the selection error.
    NotPair(LayoutError),
}

/// Whether `first` and `second` can be melded (CR 701.42b).
///
/// Only the CR 701.42b conditions are checked: no owner, controller or zone check (those come
/// from the text of the ability that melds, not from the rule).
///
/// # Errors
/// In this order: [`MeldRefusal::SameObject`]; [`MeldRefusal::Token`] if either is a token;
/// [`MeldRefusal::NotPair`] with the [`MeldedPair::new`] error. A refused meld leaves the
/// objects where they are (CR 701.42c).
pub fn can_meld(first: &MeldCard<'_>, second: &MeldCard<'_>) -> Result<(), MeldRefusal> {
    pair(first, second).map(|_| ())
}

/// The checks of [`can_meld`], returning the pair.
fn pair<'a>(first: &MeldCard<'a>, second: &MeldCard<'a>) -> Result<MeldedPair<'a>, MeldRefusal> {
    // CR 701.42a: the two cards of a meld pair; one object is not two cards.
    if first.object == second.object {
        return Err(MeldRefusal::SameObject);
    }
    // CR 701.42b: tokens can't be melded.
    if first.is_token || second.is_token {
        return Err(MeldRefusal::Token);
    }
    // CR 701.42b: only two cards of the same meld pair can be melded.
    MeldedPair::new(first.def, second.def).map_err(MeldRefusal::NotPair)
}

/// Melds `first` and `second`: the melded permanent, one object represented by two cards that
/// enters the battlefield with the back faces up and combined (CR 701.42a, 713.1a, 713.6).
///
/// # Errors
/// As [`can_meld`]. On error nothing moves (CR 701.42c).
pub fn meld<'a>(
    first: &MeldCard<'a>,
    second: &MeldCard<'a>,
) -> Result<MeldedPair<'a>, MeldRefusal> {
    pair(first, second)
}

/// One card put into a zone when a melded permanent leaves the battlefield.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeavingCard<'a> {
    /// The card's definition.
    pub def: &'a CardDefinitionDSL,
    /// Its owner.
    pub owner: PlayerId,
}

/// The kind of zone a melded permanent leaves the battlefield for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaveZone {
    /// Its owner's graveyard.
    Graveyard,
    /// Its owner's library.
    Library,
    /// Exile.
    Exile,
    /// Any other zone.
    Other,
}

/// Who orders the cards when a melded permanent leaves the battlefield.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderRule {
    /// The owner may arrange the cards in any order; into a library the order is not revealed
    /// (CR 713.8a).
    OwnerArranges,
    /// The exiling player determines the cards' relative timestamp order (CR 713.8b).
    ExilerChoosesTimestamps,
    /// No ordering rule applies.
    NoChoice,
}

/// A melded permanent leaving the battlefield (CR 713.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeldLeave<'a> {
    /// The two cards put into the new zone, in [`MeldedPair::cards_on_leaving`] order.
    pub cards: [LeavingCard<'a>; 2],
    /// The number of objects that left the battlefield: 1 (CR 713.8e).
    pub objects_leaving: usize,
    /// The number of cards that changed zones: 2 (CR 713.8e).
    pub cards_moved: usize,
    /// Who orders the cards (CR 713.8a, 713.8b).
    pub order: OrderRule,
}

/// The melded permanent `pair` leaving the battlefield for `zone`: one permanent leaves and two
/// cards are put into that zone (CR 713.8). `owners[i]` is the owner of the i-th card of
/// [`MeldedPair::cards_on_leaving`].
///
/// The caller's contract (CR 713.8c, 713.8d): an effect that can find the new object finds both
/// cards and takes the same actions on each; a replacement effect applied to one card applies to
/// both.
#[must_use]
pub fn melded_leaves<'a>(
    pair: &MeldedPair<'a>,
    owners: [PlayerId; 2],
    zone: LeaveZone,
) -> MeldLeave<'a> {
    let [a, b] = pair.cards_on_leaving();
    let order = match zone {
        // CR 713.8a: the owner may arrange the two cards in any order.
        LeaveZone::Graveyard | LeaveZone::Library => OrderRule::OwnerArranges,
        // CR 713.8b: the exiling player determines the relative timestamp order.
        LeaveZone::Exile => OrderRule::ExilerChoosesTimestamps,
        LeaveZone::Other => OrderRule::NoChoice,
    };
    MeldLeave {
        cards: [
            LeavingCard {
                def: a,
                owner: owners[0],
            },
            LeavingCard {
                def: b,
                owner: owners[1],
            },
        ],
        // CR 713.8, 713.8e: one object leaves, two cards move.
        objects_leaving: pair.object_count(),
        cards_moved: pair.card_count(),
        order,
    }
}
