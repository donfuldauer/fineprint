// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Cancelling the payment of a block cost takes the declaration back and asks for blockers again
//! (REQ-TURN-002, REQ-NET-004; CR 509.1, 734.1; the counterpart of issue #517). Synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_core::zones::ZoneId;
use support::*;

const RUNNER: &str = "test.runner";
const GUARD: &str = "test.guard";
const ROCK: &str = "test.rock";

/// A creature that can't block unless its controller pays {1}.
fn guard() -> CardDefinitionDSL {
    let toll = json!({"kind": "STATIC", "abilityId": "toll", "effects": [{"type": "RULE",
        "kind": "BLOCK_COST", "blockers": itself(), "cost": [mana("{1}")]}]});
    bear(GUARD, json!([toll]))
}
fn asks_for_blockers(l: &Live) -> bool {
    matches!(l.t.request().payload, ChoicePayload::DeclareBlockers { .. })
}
fn tapped(l: &Live, id: &str) -> bool {
    l.permanent(id)["status"]["tapped"] == true
}
/// Player 1's runner attacks; player 2, with the guard and one mana source, is asked for blockers.
fn at_block() -> (Live, ObjectId, ObjectId) {
    let mut l = open(&[bear(RUNNER, json!([haste()])), guard(), rock(ROCK, "{G}")]);
    let runner = field(&mut l.t, RUNNER);
    let guard = put(&mut l.t, GUARD, ZoneId::Battlefield, P2);
    put(&mut l.t, ROCK, ZoneId::Battlefield, P2);
    for _ in 0..30 {
        if asks_for_blockers(&l) {
            return (l, runner, guard);
        }
        if matches!(
            l.t.request().payload,
            ChoicePayload::DeclareAttackers { .. }
        ) {
            let attacks = vec![(runner, ChoiceTarget::Player(P2))];
            l.send(R::SubmitAttackers { attacks });
        } else {
            l.advance();
        }
    }
    panic!("no block: {:?}", l.t.request());
}
fn block(l: &mut Live, runner: ObjectId, guard: ObjectId) {
    let blocks = vec![(guard, vec![runner])];
    l.send(R::SubmitBlockers { blocks });
    let window = l.t.request().payload;
    assert!(
        matches!(
            window,
            ChoicePayload::PayManaAndCosts {
                cancellable: true,
                ..
            }
        ),
        "{window:?}"
    );
}
#[track_caller]
fn taken_back(l: &Live) {
    assert!(asks_for_blockers(l), "{:?}", l.t.request());
    assert!(!tapped(l, ROCK));
    assert_eq!(l.t.view()["players"][1]["manaPool"], json!([]));
}

/// REQ-TURN-002, CR 509.1, 734.1: after a cancelled payment the player can block, or not.
#[test]
fn req_turn_002_a_cancelled_block_cost_asks_for_blockers_again() {
    for again in [true, false] {
        let (mut l, runner, guard) = at_block();
        for _ in 0..2 {
            block(&mut l, runner, guard);
            l.send(R::CancelAndRollback);
            taken_back(&l);
        }
        let restored = l.restored();
        assert_eq!(restored.t.request(), l.t.request());
        assert_eq!(restored.hash(), l.hash());
        let life = l.life();
        if again {
            block(&mut l, runner, guard);
            while matches!(l.t.request().payload, ChoicePayload::PayManaAndCosts { .. }) {
                let pay = reply(&l.t.request(), true);
                l.send(pay);
            }
            assert!(tapped(&l, ROCK), "paid");
        } else {
            l.send(R::SubmitBlockers { blocks: vec![] });
            assert!(!tapped(&l, ROCK));
        }
        l.until(2, "PRECOMBAT_MAIN", P2, false);
        let dealt = if again { 0 } else { 2 };
        assert_eq!(l.life(), (life.0, life.1 - dealt), "again: {again}");
    }
}

/// REQ-TURN-002, REQ-NET-004: a timeout of the payment cancels it; a timeout of the declaration that
/// is then asked again blocks with nothing, so the match goes on.
#[test]
fn req_turn_002_timeouts_of_a_block_cost_end() {
    let (mut l, runner, guard) = at_block();
    block(&mut l, runner, guard);
    assert_eq!(l.t.request().default_on_timeout, R::CancelAndRollback);
    l.timeout();
    taken_back(&l);
    l.timeout();
    assert!(!asks_for_blockers(&l), "{:?}", l.t.request());
    l.until(2, "PRECOMBAT_MAIN", P2, false);
    assert_eq!(l.life(), (20, 18));
    assert!(l.faults.is_empty(), "{:?}", l.faults);
}
