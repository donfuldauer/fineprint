// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the meld keyword action of `fineprint_core::layouts::actions` (REQ-OBJ-002).
//! Black-box: written from the work-item brief only; every card is synthetic (R5).
//!
//! Only two cards of the same meld pair meld; tokens and non-pairs don't (CR 701.42b); a refused
//! meld leaves the objects where they are (CR 701.42c); the result is one object represented by
//! two cards (CR 701.42a, 713.1a, 713.6) and leaves the battlefield as one object and two cards
//! (CR 713.8, 713.8a, 713.8b, 713.8e).

#[path = "spec_layouts_composite_support.rs"]
mod composite;

use composite::support::{self, chars};
use composite::{MELD_A, MELD_B, MELD_C, meld_a, meld_a_front, meld_b, meld_result, with_ids};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::layouts::actions::{
    LeaveZone, MeldCard, MeldRefusal, OrderRule, can_meld, meld, melded_leaves,
};
use fineprint_core::layouts::{LayoutError, MeldedPair};
use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);

fn card(n: u64, def: &CardDefinitionDSL, is_token: bool) -> MeldCard<'_> {
    MeldCard {
        object: ObjectId::new(n),
        def,
        is_token,
    }
}

/// A meld card naming A as its partner while A names B: not a pair with A (CR 701.42b).
fn meld_c() -> CardDefinitionDSL {
    with_ids(
        composite::support::def(LayoutBehavior::Meld, vec![meld_a_front()]),
        MELD_C,
        Some(MELD_A),
    )
}

/// A NORMAL card: not a meld card (CR 701.42b).
fn non_meld() -> CardDefinitionDSL {
    with_ids(
        support::sample(LayoutBehavior::Normal),
        "test.not_meld",
        Some(MELD_A),
    )
}

fn ids(cards: [&CardDefinitionDSL; 2]) -> [String; 2] {
    [cards[0].card_def_id.clone(), cards[1].card_def_id.clone()]
}

/// The brief's order for `can_meld`: the reference oracle (CR 701.42b).
fn expected_meld(first: &MeldCard, second: &MeldCard) -> Result<(), MeldRefusal> {
    if first.object == second.object {
        return Err(MeldRefusal::SameObject);
    }
    if first.is_token || second.is_token {
        return Err(MeldRefusal::Token);
    }
    MeldedPair::new(first.def, second.def)
        .map(|_| ())
        .map_err(MeldRefusal::NotPair)
}

/// REQ-OBJ-002: a meld pair melds in both argument orders into one object represented by two
/// cards with the combined back face's characteristics (CR 701.42a, 713.1a, 713.6).
#[test]
fn req_obj_002_meld_pair_both_orders() {
    let (a, b) = (meld_a(), meld_b());
    let ca = card(1, &a, false);
    let cb = card(2, &b, false);
    for (first, second) in [(&ca, &cb), (&cb, &ca)] {
        assert_eq!(can_meld(first, second), Ok(()));
        let pair = meld(first, second).expect("a meld pair melds");
        assert_eq!(pair.object_count(), 1);
        assert_eq!(pair.card_count(), 2);
        assert_eq!(
            pair.characteristics(support::vocab()),
            Ok(chars(&meld_result()))
        );
        let mut got = ids(pair.cards_on_leaving()).to_vec();
        got.sort();
        assert_eq!(got, vec![MELD_A.to_owned(), MELD_B.to_owned()]);
    }
}

/// REQ-OBJ-002: a card that is not the partner, or not a meld card, can't be melded: NotPair
/// with the pairing error (CR 701.42b, 701.42c).
#[test]
fn req_obj_002_meld_not_pair() {
    let (a, b, c, n) = (meld_a(), meld_b(), meld_c(), non_meld());
    // C names A, but A names B.
    for (x, y) in [(&a, &c), (&c, &a), (&b, &c), (&c, &b)] {
        let r = can_meld(&card(1, x, false), &card(2, y, false));
        assert_eq!(
            r,
            Err(MeldRefusal::NotPair(LayoutError::NotMeldPair)),
            "{}",
            x.card_def_id
        );
        assert_eq!(
            meld(&card(1, x, false), &card(2, y, false)).map(|_| ()),
            Err(MeldRefusal::NotPair(LayoutError::NotMeldPair))
        );
    }
    // A non-meld card.
    let mismatch = LayoutError::LayoutMismatch {
        expected: LayoutBehavior::Meld,
        found: LayoutBehavior::Normal,
    };
    for (x, y) in [(&a, &n), (&n, &a)] {
        assert_eq!(
            can_meld(&card(1, x, false), &card(2, y, false)),
            Err(MeldRefusal::NotPair(mismatch.clone()))
        );
    }
    // Two copies of the same meld card (different objects) are not a pair.
    assert_eq!(
        can_meld(&card(1, &a, false), &card(2, &a, false)),
        Err(MeldRefusal::NotPair(LayoutError::NotMeldPair))
    );
}

/// REQ-OBJ-002: a token can't be melded (CR 701.42b); the same object twice can't either.
#[test]
fn req_obj_002_meld_token_and_same_object() {
    let (a, b) = (meld_a(), meld_b());
    for (ta, tb) in [(true, false), (false, true), (true, true)] {
        assert_eq!(
            can_meld(&card(1, &a, ta), &card(2, &b, tb)),
            Err(MeldRefusal::Token),
            "{ta} {tb}"
        );
        assert_eq!(
            meld(&card(1, &a, ta), &card(2, &b, tb)).map(|_| ()),
            Err(MeldRefusal::Token)
        );
    }
    assert_eq!(
        can_meld(&card(7, &a, false), &card(7, &b, false)),
        Err(MeldRefusal::SameObject)
    );
    assert_eq!(
        meld(&card(7, &a, false), &card(7, &b, false)).map(|_| ()),
        Err(MeldRefusal::SameObject)
    );
}

/// REQ-OBJ-002: the refusals come in the stated order: SameObject, Token, NotPair
/// (CR 701.42b).
#[test]
fn req_obj_002_meld_refusal_order() {
    let (a, b, c) = (meld_a(), meld_b(), meld_c());
    // SameObject before Token.
    assert_eq!(
        can_meld(&card(3, &a, true), &card(3, &b, false)),
        Err(MeldRefusal::SameObject)
    );
    // SameObject before NotPair.
    assert_eq!(
        can_meld(&card(3, &a, false), &card(3, &c, false)),
        Err(MeldRefusal::SameObject)
    );
    // Token before NotPair.
    assert_eq!(
        can_meld(&card(3, &a, false), &card(4, &c, true)),
        Err(MeldRefusal::Token)
    );
    // Exhaustive over objects, token flags and definitions.
    let defs = [meld_a(), meld_b(), meld_c(), non_meld()];
    for (i, x) in defs.iter().enumerate() {
        for (j, y) in defs.iter().enumerate() {
            for same in [false, true] {
                for ta in [false, true] {
                    for tb in [false, true] {
                        let f = card(10, x, ta);
                        let s = card(if same { 10 } else { 11 }, y, tb);
                        assert_eq!(can_meld(&f, &s), expected_meld(&f, &s), "{i} {j} {same}");
                        assert_eq!(meld(&f, &s).map(|_| ()), expected_meld(&f, &s));
                    }
                }
            }
        }
    }
}

/// REQ-OBJ-002: melding has no owner, controller or zone condition (CR 701.42b states none): two
/// cards of a pair meld whoever owns them, and the leaving cards go to their own owners
/// (CR 713.8).
#[test]
fn req_obj_002_meld_no_owner_check() {
    let (a, b) = (meld_a(), meld_b());
    let pair = meld(&card(1, &a, false), &card(2, &b, false)).expect("pair");
    for owners in [[P1, P2], [P2, P1], [P1, P1], [P2, P2]] {
        let leave = melded_leaves(&pair, owners, LeaveZone::Graveyard);
        assert_eq!(leave.cards[0].owner, owners[0]);
        assert_eq!(leave.cards[1].owner, owners[1]);
    }
}

/// REQ-OBJ-002: a melded permanent leaving the battlefield is one object and two cards, in
/// `cards_on_leaving()` order with each card's owner; the owner arranges them in a graveyard or
/// library, the exiler picks their timestamps, otherwise no choice (CR 713.8, 713.8a, 713.8b,
/// 713.8e).
#[test]
fn req_obj_002_melded_leaves() {
    let (a, b) = (meld_a(), meld_b());
    let ca = card(1, &a, false);
    let cb = card(2, &b, false);
    for (first, second) in [(&ca, &cb), (&cb, &ca)] {
        let pair = meld(first, second).expect("pair");
        let order = pair.cards_on_leaving();
        for owners in [[P1, P2], [P2, P1]] {
            let cases = [
                (LeaveZone::Graveyard, OrderRule::OwnerArranges),
                (LeaveZone::Library, OrderRule::OwnerArranges),
                (LeaveZone::Exile, OrderRule::ExilerChoosesTimestamps),
                (LeaveZone::Other, OrderRule::NoChoice),
            ];
            for (zone, rule) in cases {
                let leave = melded_leaves(&pair, owners, zone);
                // CR 713.8, 713.8e: one object, two cards.
                assert_eq!(leave.objects_leaving, 1);
                assert_eq!(leave.cards_moved, 2);
                assert_eq!(leave.order, rule);
                for i in 0..2 {
                    assert!(std::ptr::eq(leave.cards[i].def, order[i]), "card {i}");
                    assert_eq!(leave.cards[i].owner, owners[i]);
                }
            }
        }
    }
}

/// REQ-OBJ-002 (R3): identical inputs give identical outputs (CR 701.42b, 713.8).
#[test]
fn req_obj_002_meld_determinism() {
    let (a, b, c) = (meld_a(), meld_b(), meld_c());
    let (ca, cb, cc) = (card(1, &a, false), card(2, &b, false), card(3, &c, false));
    assert_eq!(can_meld(&ca, &cb), can_meld(&ca, &cb));
    assert_eq!(can_meld(&ca, &cc), can_meld(&ca, &cc));
    let p1 = meld(&ca, &cb).expect("pair");
    let p2 = meld(&ca, &cb).expect("pair");
    assert_eq!(ids(p1.cards_on_leaving()), ids(p2.cards_on_leaving()));
    let l1 = melded_leaves(&p1, [P1, P2], LeaveZone::Exile);
    let l2 = melded_leaves(&p2, [P1, P2], LeaveZone::Exile);
    assert_eq!(l1.order, l2.order);
    assert_eq!(
        (l1.objects_leaving, l1.cards_moved),
        (l2.objects_leaving, l2.cards_moved)
    );
    for i in 0..2 {
        assert_eq!(l1.cards[i].owner, l2.cards[i].owner);
        assert_eq!(l1.cards[i].def.card_def_id, l2.cards[i].def.card_def_id);
    }
}
