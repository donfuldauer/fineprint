// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-CORE-004, REQ-NET-004, REQ-TURN-002, issue #517: cancelling the payment of an attack cost
//! takes the declaration back and asks for attackers again (CR 508.1, 734.1). Synthetic cards
//! only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

const RUNNER: &str = "test.runner";
const ROCK: &str = "test.rock";

/// A creature that can't attack unless its controller pays {1}.
fn runner() -> CardDefinitionDSL {
    let toll = json!({"kind": "STATIC", "abilityId": "toll", "effects": [{"type": "RULE",
        "kind": "ATTACK_COST", "attackers": itself(), "cost": [mana("{1}")],
        "per": "EACH_ATTACKER"}]});
    bear(RUNNER, json!([toll, haste()]))
}
fn asks_for_attackers(l: &Live) -> bool {
    matches!(
        l.t.request().payload,
        ChoicePayload::DeclareAttackers { .. }
    )
}
fn asks_for_payment(l: &Live) -> bool {
    matches!(l.t.request().payload, ChoicePayload::PayManaAndCosts { .. })
}
/// The runner and one mana source, at the declaration of attackers.
fn at_attack() -> (Live, ObjectId) {
    let mut l = open(&[runner(), rock(ROCK, "{G}")]);
    let it = field(&mut l.t, RUNNER);
    field(&mut l.t, ROCK);
    for _ in 0..20 {
        if asks_for_attackers(&l) {
            return (l, it);
        }
        l.advance();
    }
    panic!("no attack: {:?}", l.t.request());
}
fn attack(l: &mut Live, it: ObjectId) {
    let attacks = vec![(it, ChoiceTarget::Player(P2))];
    l.send(R::SubmitAttackers { attacks });
    assert!(asks_for_payment(l), "{:?}", l.t.request());
}
fn tapped(l: &Live, id: &str) -> bool {
    l.permanent(id)["status"]["tapped"] == true
}
/// The declaration is open again and nothing of the first one is left.
#[track_caller]
fn taken_back(l: &Live) {
    assert!(asks_for_attackers(l), "{:?}", l.t.request());
    assert!(!tapped(l, RUNNER) && !tapped(l, ROCK));
    let state = l.permanent(RUNNER)["combatState"].clone();
    assert!(!state.to_string().contains("PLAYER_2"), "{state}");
    assert_eq!(l.t.view()["players"][0]["manaPool"], json!([]));
}

/// REQ-TURN-002, CR 734.1: after a cancelled payment the player can attack, or not.
#[test]
fn req_turn_002_a_cancelled_attack_cost_asks_for_attackers_again() {
    for again in [true, false] {
        let (mut l, it) = at_attack();
        // Twice: taking it back once doesn't use anything up.
        for _ in 0..2 {
            attack(&mut l, it);
            let window = l.t.request().payload;
            let ChoicePayload::PayManaAndCosts { cancellable, .. } = window else {
                panic!("{window:?}");
            };
            assert!(cancellable);
            l.send(R::CancelAndRollback);
            taken_back(&l);
        }
        // A match restored here asks the same.
        let restored = l.restored();
        assert_eq!(restored.t.request(), l.t.request());
        assert_eq!(restored.hash(), l.hash());
        let life = l.life();
        if again {
            attack(&mut l, it);
            let pay = reply(&l.t.request(), true);
            l.send(pay);
            for _ in 0..10 {
                if has_priority(&l.t) {
                    break;
                }
                l.advance();
            }
            assert!(tapped(&l, RUNNER) && tapped(&l, ROCK), "attacks");
        } else {
            l.send(R::SubmitAttackers { attacks: vec![] });
            assert!(!tapped(&l, RUNNER) && !tapped(&l, ROCK));
        }
        l.until(2, "PRECOMBAT_MAIN", P2, false);
        let dealt = if again { 2 } else { 0 };
        assert_eq!(l.life(), (life.0, life.1 - dealt), "again: {again}");
    }
}

/// REQ-TURN-002, REQ-NET-004: a timeout of the payment takes the default, which cancels; a timeout
/// of the declaration that is then asked again attacks with nothing, so the match goes on.
#[test]
fn req_turn_002_timeouts_of_an_attack_cost_end() {
    let (mut l, it) = at_attack();
    attack(&mut l, it);
    assert_eq!(l.t.request().default_on_timeout, R::CancelAndRollback);
    l.timeout();
    taken_back(&l);
    for _ in 0..40 {
        if l.t.view()["turnInfo"]["turnNumber"] == 2 {
            assert_eq!(l.life(), (20, 20));
            assert!(l.faults.is_empty(), "{:?}", l.faults);
            return;
        }
        l.timeout();
        assert!(!asks_for_payment(&l), "the declaration was repeated");
    }
    panic!("the turn doesn't end: {}", l.t.view()["turnInfo"]);
}
