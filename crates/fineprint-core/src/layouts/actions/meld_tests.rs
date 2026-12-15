// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of melding (REQ-OBJ-002; CR 701.42, 713.1a, 713.5c, 713.6, 713.8). Synthetic data
//! only (R5).

use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};

use super::test_support::{creature, meld_a, meld_b, o, p, vocab};
use super::*;
use crate::layouts::{LayoutError, MeldedPair};

fn card(object: u64, def: &CardDefinitionDSL, is_token: bool) -> MeldCard<'_> {
    MeldCard {
        object: o(object),
        def,
        is_token,
    }
}

fn ids(cards: [&CardDefinitionDSL; 2]) -> [&str; 2] {
    [cards[0].card_def_id.as_str(), cards[1].card_def_id.as_str()]
}

// REQ-OBJ-002, CR 701.42a, 713.1a, 713.5c, 713.6: a meld pair melds in either argument order
// into one object of two cards with the combined back face.
#[test]
fn req_obj_002_meld_pair_both_orders() {
    let (a, b) = (meld_a(), meld_b());
    let (ca, cb) = (card(1, &a, false), card(2, &b, false));
    for (x, y) in [(&ca, &cb), (&cb, &ca)] {
        assert_eq!(can_meld(x, y), Ok(()));
        let pair = meld(x, y).unwrap();
        assert_eq!(pair.object_count(), 1);
        assert_eq!(pair.card_count(), 2);
        let want = MeldedPair::new(x.def, y.def).unwrap();
        assert_eq!(ids(pair.cards_on_leaving()), ids(want.cards_on_leaving()));
        let chars = pair.characteristics(vocab()).unwrap();
        assert!(chars.names.contains("test.melded"));
    }
}

// REQ-OBJ-002, CR 701.42b, 701.42c: each refusal, and the order of simultaneous faults.
#[test]
fn req_obj_002_meld_refusals_and_order() {
    let (a, b) = (meld_a(), meld_b());
    let plain = creature("plain", LayoutBehavior::Normal, "{1}", 1);
    // SameObject, even for a token and a non-pair.
    assert_eq!(
        can_meld(&card(1, &a, true), &card(1, &plain, false)),
        Err(MeldRefusal::SameObject)
    );
    assert_eq!(
        meld(&card(1, &a, false), &card(1, &b, false)).unwrap_err(),
        MeldRefusal::SameObject
    );
    // Token beats NotPair; either side.
    assert_eq!(
        can_meld(&card(1, &a, true), &card(2, &b, false)),
        Err(MeldRefusal::Token)
    );
    assert_eq!(
        can_meld(&card(1, &a, false), &card(2, &b, true)),
        Err(MeldRefusal::Token)
    );
    assert_eq!(
        can_meld(&card(1, &plain, false), &card(2, &b, true)),
        Err(MeldRefusal::Token)
    );
    // Not a meld card.
    assert_eq!(
        can_meld(&card(1, &plain, false), &card(2, &b, false)),
        Err(MeldRefusal::NotPair(LayoutError::LayoutMismatch {
            expected: LayoutBehavior::Meld,
            found: LayoutBehavior::Normal
        }))
    );
    // Meld cards that don't form a pair: two copies of one card, and a wrong partner.
    let a2 = meld_a();
    assert_eq!(
        can_meld(&card(1, &a, false), &card(2, &a2, false)),
        Err(MeldRefusal::NotPair(LayoutError::NotMeldPair))
    );
    let mut stranger = meld_b();
    stranger.card_def_id = "test.meld_c".to_owned();
    assert_eq!(
        meld(&card(1, &a, false), &card(2, &stranger, false)).unwrap_err(),
        MeldRefusal::NotPair(LayoutError::NotMeldPair)
    );
    // A pair with no combined face.
    let mut b_no = meld_b();
    let mut a_no = meld_a();
    a_no.faces.retain(|f| f.face_kind == FaceKind::Main);
    b_no.meld_partner = Some(a_no.card_def_id.clone());
    assert_eq!(
        can_meld(&card(1, &a_no, false), &card(2, &b_no, false)),
        Err(MeldRefusal::NotPair(LayoutError::BadFaces {
            layout: LayoutBehavior::Meld
        }))
    );
}

// REQ-OBJ-002, CR 701.42b: no owner, controller or zone input exists; the result depends only
// on the objects, the token flags and the definitions.
#[test]
fn req_obj_002_meld_no_owner_dependence() {
    let (a, b) = (meld_a(), meld_b());
    for (x, y) in [(1, 2), (2, 1), (7, 900), (u64::MAX, 3)] {
        assert_eq!(can_meld(&card(x, &a, false), &card(y, &b, false)), Ok(()));
    }
}

// REQ-OBJ-002, CR 713.8, 713.8a, 713.8b, 713.8e: one object leaves, two cards move, in
// cards_on_leaving order, each with its owner; the order rule per zone.
#[test]
fn req_obj_002_melded_leaves() {
    let (a, b) = (meld_a(), meld_b());
    let zones = [
        (LeaveZone::Graveyard, OrderRule::OwnerArranges),
        (LeaveZone::Library, OrderRule::OwnerArranges),
        (LeaveZone::Exile, OrderRule::ExilerChoosesTimestamps),
        (LeaveZone::Other, OrderRule::NoChoice),
    ];
    for (x, y) in [(&a, &b), (&b, &a)] {
        let pair = meld(&card(1, x, false), &card(2, y, false)).unwrap();
        let order = pair.cards_on_leaving();
        for owners in [[p(1), p(2)], [p(2), p(1)], [p(1), p(1)]] {
            for (zone, rule) in zones {
                let leave = melded_leaves(&pair, owners, zone);
                assert_eq!(leave.objects_leaving, 1);
                assert_eq!(leave.cards_moved, 2);
                assert_eq!(leave.order, rule);
                for i in 0..2 {
                    assert_eq!(leave.cards[i].def, order[i]);
                    assert_eq!(leave.cards[i].owner, owners[i]);
                }
            }
        }
    }
}
