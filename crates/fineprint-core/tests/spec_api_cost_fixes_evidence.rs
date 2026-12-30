// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! COLLECT_EVIDENCE and FORAGE as costs in a live match (issue #482; REQ-CAST-001, REQ-DSL-007,
//! REQ-CORE-001; CR 701.59a, 701.61a, 118.3). Public match API only; synthetic cards only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use support::*;

fn evidence(n: i64) -> Value {
    json!([{"cost":"COLLECT_EVIDENCE","n":lit(n)}])
}
fn forage() -> Value {
    json!([{"cost":"FORAGE"}])
}
/// "go" for `cost`, with a graveyard of `own` cards of mana value 2 each. The opponent has
/// plenty.
fn table(cost: &Value, own: usize) -> (Game, ObjectId) {
    let (mut g, id, _) = Game::board_of(cost, &[], &[]);
    for _ in 0..own {
        g.put(SMALL, ZoneId::Graveyard(P1));
    }
    for _ in 0..5 {
        g.sandbox(SandboxCommand::SpawnCard {
            card_def_id: LARGE.into(),
            zone: ZoneId::Graveyard(P2),
            position: Position::Top,
            owner: P2,
            controller: P2,
            face_down: false,
        });
    }
    (g, id)
}
fn opponents(g: &Game) -> usize {
    let view = g.view();
    let graveyard = &view["zones"]["graveyards"]["PLAYER_2"];
    let cards = graveyard.as_array().unwrap().iter();
    cards.filter(|o| o["cardDefId"] == LARGE).count()
}

/// REQ-CAST-001, REQ-DSL-007, CR 701.59a, 701.61a, 118.3: both costs are offered exactly when the
/// payer's own graveyard can pay them, and paying exiles cards from it only.
#[test]
fn req_cast_001_evidence_and_forage_are_paid_from_the_own_graveyard() {
    // The cost, the cards in the graveyard, and how many of them pay (none: it isn't offered).
    let rows = [
        (evidence(2), 0, None),
        (evidence(2), 1, Some(1)),
        (evidence(2), 3, Some(1)),
        (evidence(3), 1, None),
        (evidence(3), 2, Some(2)),
        (evidence(4), 2, Some(2)),
        (evidence(4), 3, Some(2)),
        (evidence(7), 3, None),
        (forage(), 0, None),
        (forage(), 2, None),
        (forage(), 3, Some(3)),
        (forage(), 5, Some(3)),
    ];
    for (cost, own, paid) in rows {
        let what = format!("{cost} with {own}");
        let (mut g, id) = table(&cost, own);
        assert_eq!(g.offered(id, "go"), paid.is_some(), "{what}");
        let Some(paid) = paid else { continue };
        g.pay(id);
        assert_eq!(g.exiled(SMALL), paid, "{what}: exiled");
        assert_eq!(g.count("graveyards", SMALL), own - paid, "{what}: left");
        assert_eq!((opponents(&g), g.exiled(LARGE)), (5, 0), "{what}");
        // The second time only if enough is left.
        assert_eq!(
            g.offered(id, "go"),
            table(&cost, own - paid).0.offered(id, "go"),
            "{what}: again"
        );
    }
}

/// REQ-CAST-001, CR 701.59a: the player picks the cards for evidence; more than necessary is
/// allowed, and with too little the payment asks again.
#[test]
fn req_cast_001_the_player_picks_the_evidence() {
    let (mut g, id) = table(&evidence(3), 4);
    g.begin(id);
    let r = g.next_pick().expect("a pick");
    let listed = candidates(&r);
    assert_eq!(listed.len(), 4);
    g.answer(pick(&listed[..1]));
    // Mana value 2 is too little, so the question is asked again for the rest.
    let r = g.next_pick().expect("another pick");
    assert_eq!(candidates(&r), listed[1..]);
    assert_eq!(g.exiled(SMALL), 0);
    g.answer(pick(&listed[2..]));
    g.settle();
    assert_eq!((g.exiled(SMALL), g.count("graveyards", SMALL)), (3, 1));
    assert_eq!(g.newest("graveyards", SMALL), listed[1]);
}

/// REQ-CORE-001, REQ-CORE-006, CR 701.59a, 701.61a: a payment that was saved while it asks goes on
/// in the loaded match exactly as in the original one.
#[test]
fn req_core_006_an_open_evidence_or_forage_payment_can_be_saved() {
    for cost in [evidence(3), forage()] {
        let (mut g, id) = table(&cost, 5);
        g.begin(id);
        g.next_pick().unwrap_or_else(|| panic!("{cost}: no pick"));
        let copy = g.e.serialize_state(g.s).unwrap();
        let copy = g.e.deserialize_state(&copy).unwrap();
        let ends = [g.s, copy].map(|session| {
            g.s = session;
            g.settle();
            assert!(g.exiled(SMALL) >= 2, "{cost}: paid");
            assert_eq!(g.life(), 21, "{cost}: resolved");
            g.state_hash()
        });
        assert_eq!(ends[0], ends[1], "{cost}");
    }
}
