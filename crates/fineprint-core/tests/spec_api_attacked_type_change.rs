// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-TURN-002, REQ-TEST-001. An attacked permanent that trades the type it is attacked as for
//! the other one in a single change is removed from combat (CR 506.4). The exception of CR 506.4e
//! is for a permanent that was both a luminary and a battle while it was attacked. Black-box:
//! written from the brief of issue #384 (decision 5).

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use serde_json::{Value, json};
use support::*;

/// A 2/2 with haste.
const FISH: &str = "test.fish";
/// The attacked permanent, with five loyalty and five defense counters whatever it is.
const IDOL: &str = "test.idol";
const LUMINARY: &str = "Luminary";
const BATTLE: &str = "Battle";
const REMOVED: &str = "REMOVED";

/// The ability of the console that makes the idol exactly `types` until end of turn.
fn becomes(types: &[&str]) -> &'static str {
    match types {
        [LUMINARY] => "luminary",
        [BATTLE] => "battle",
        [LUMINARY, BATTLE] => "both",
        _ => panic!("{types:?}"),
    }
}

/// Player 1 attacks an idol with the fish. The idol is printed with `types` and `subtypes` under
/// the control of `controller`, and `before` are the types it has in turn before the attack.
fn attack(types: &[&str], subtypes: &[&str], controller: &str, before: &[&[&str]]) -> Game {
    let mut idol = card(IDOL, types[0], subtypes, "{0}", json!([]));
    let face = &mut idol.faces[0];
    face.card_types = types.iter().map(|t| (*t).to_owned()).collect();
    if types.contains(&LUMINARY) {
        face.loyalty = Some(5);
    }
    if types.contains(&BATTLE) {
        face.defense = Some(5);
    }
    let idol = idol.seal().unwrap();
    let haste = json!([{"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"}]);
    let fish = card(FISH, "Creature", &["Fish"], "{0}", haste);
    let either = json!({"zones": ["BATTLEFIELD"], "op": "OR", "conditions": [
        {"pred": "HAS_CARD_TYPE", "value": {"name": LUMINARY}},
        {"pred": "HAS_CARD_TYPE", "value": {"name": BATTLE}}]});
    let retype = |types: &[&str]| {
        let set = json!({"op": "SET_TYPES", "cardTypes": types});
        let effect = lasting(
            "UNTIL_END_OF_TURN",
            json!([char_effect("4", either.clone(), set)]),
        );
        button(becomes(types), &[], json!([effect]))
    };
    let put = json!([{"op": "MOVE", "toZone": "BATTLEFIELD", "underControlOf": target(0),
        "objects": {"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
            {"op": "OR", "conditions": either["conditions"]},
            {"pred": "OWNED_BY", "player": target(0)}]}}]);
    // Whatever the idol did not enter with.
    let missing = if types.contains(&LUMINARY) && types.contains(&BATTLE) {
        json!([gain(lit(0))])
    } else if types.contains(&LUMINARY) {
        json!([counters(either.clone(), "defense", 5)])
    } else {
        json!([counters(either.clone(), "loyalty", 5)])
    };
    let buttons = vec![
        deploy("fish", "Fish"),
        button("idol", &[a_player()], put),
        button("fill", &[], missing),
        retype(&[LUMINARY]),
        retype(&[BATTLE]),
        retype(&[LUMINARY, BATTLE]),
    ];
    let mut g = Game::new(2, vec![idol, fish], buttons);
    g.press("fish", &["PLAYER_1", "PLAYER_1"]);
    g.press("idol", &[controller]);
    g.press("fill", &[]);
    assert_eq!(filled(&g), [5, 5]);
    for types in before {
        g.press(becomes(types), &[]);
        assert_types(&g, types);
    }
    g.until("the declaration of attackers", |g| {
        matches!(
            g.t.request().payload,
            ChoicePayload::DeclareAttackers { .. }
        )
    });
    g.answer(R::SubmitAttackers {
        attacks: vec![(g.id(FISH), ChoiceTarget::Object(g.id(IDOL)))],
    });
    g.until("priority", Game::has_priority);
    assert_eq!(attacked(&g), g.wire(IDOL).as_str(), "control: it attacks");
    g
}

/// What the fish attacks.
fn attacked(g: &Game) -> Value {
    g.permanent(FISH)["combatState"]["attacking"].clone()
}
/// The loyalty and defense counters of the idol.
fn filled(g: &Game) -> [i64; 2] {
    let c = g.permanent(IDOL)["counters"].clone();
    ["loyalty", "defense"].map(|k| c[k].as_i64().unwrap_or(0))
}
fn assert_types(g: &Game, types: &[&str]) {
    let shown = g.permanent(IDOL)["evaluatedCharacteristics"]["cardTypes"].clone();
    let mut shown: Vec<_> = shown
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_lowercase())
        .collect();
    shown.sort();
    let mut types: Vec<_> = types.iter().map(|t| t.to_lowercase()).collect();
    types.sort();
    assert_eq!(shown, types);
}
/// Turns the idol into `types` in one change.
fn turn(g: &mut Game, types: &[&str]) {
    g.press(becomes(types), &[]);
    assert_types(g, types);
    assert_eq!(g.t.view()["turnInfo"]["step"], "DECLARE_ATTACKERS");
}
/// The unblocked fish deals combat damage: gives what the idol lost of loyalty and defense, and
/// the life player 2 lost.
fn damage(g: &mut Game) -> ([i64; 2], i64) {
    let life = [g.life(1), g.life(2)];
    let had = filled(g);
    g.until("the end of combat", |g| {
        g.has_priority() && g.t.view()["turnInfo"]["phase"] == "POSTCOMBAT_MAIN"
    });
    assert_eq!(g.permanents(FISH).len(), 1, "the fish survives");
    assert_eq!(g.life(1), life[0]);
    let has = filled(g);
    ([had[0] - has[0], had[1] - has[1]], life[1] - g.life(2))
}

/// The idol `was` one type and becomes the other in one change: removed for good.
fn removed(was: &str, is: &str) {
    for restore in [false, true] {
        let mut g = attack(&[was], &[], "PLAYER_2", &[]);
        turn(&mut g, &[is]);
        assert_eq!(attacked(&g), REMOVED, "{was} to {is}: attacks nothing");
        if restore {
            turn(&mut g, &[was]);
            assert_eq!(attacked(&g), REMOVED, "the attack is not restored");
        }
        assert_eq!(damage(&mut g), ([0, 0], 0), "restored: {restore}");
    }
}

/// REQ-TURN-002, CR 506.4, 506.4c, 510.1b: an attacked luminary becomes a battle and nothing else.
/// The attacker goes on attacking, attacks nothing and deals no damage, also if the luminary is
/// one again.
#[test]
fn req_turn_002_cr_506_4_luminary_becomes_only_a_battle() {
    removed(LUMINARY, BATTLE);
}

/// REQ-TURN-002, CR 506.4, 506.4c, 510.1b: the reverse.
#[test]
fn req_turn_002_cr_506_4_battle_becomes_only_a_luminary() {
    removed(BATTLE, LUMINARY);
}

/// REQ-TURN-002, CR 506.4, 506.4e: that the permanent was both before it was attacked does not
/// matter.
#[test]
fn req_turn_002_cr_506_4e_both_only_before_the_attack() {
    for (was, is) in [(LUMINARY, BATTLE), (BATTLE, LUMINARY)] {
        let before: [&[&str]; 2] = [&[LUMINARY, BATTLE], &[was]];
        let mut g = attack(&[was], &[], "PLAYER_2", &before);
        turn(&mut g, &[is]);
        assert_eq!(attacked(&g), REMOVED, "{was} to {is}");
        assert_eq!(damage(&mut g), ([0, 0], 0), "{was} to {is}");
    }
}

/// Control, REQ-TURN-002, CR 506.4: the same attack without a change, and with a change to the
/// type the permanent already has.
#[test]
fn req_turn_002_control_the_attack_deals_damage() {
    for (is, lost) in [(LUMINARY, [2, 0]), (BATTLE, [0, 2])] {
        for change in [false, true] {
            let mut g = attack(&[is], &[], "PLAYER_2", &[]);
            if change {
                turn(&mut g, &[is]);
            }
            assert_eq!(attacked(&g), g.wire(IDOL).as_str());
            assert_eq!(damage(&mut g), (lost, 0), "{is}, changed: {change}");
        }
    }
}

/// Control, REQ-TURN-002, CR 506.4e: a permanent that is both loses one type. As a battle it is
/// still attacked; as a luminary too, because its protector controls it.
#[test]
fn req_turn_002_cr_506_4e_permanent_that_is_both_loses_one_type() {
    for (is, lost) in [(BATTLE, [0, 2]), (LUMINARY, [2, 0])] {
        let mut g = attack(&[LUMINARY, BATTLE], &[], "PLAYER_2", &[]);
        turn(&mut g, &[is]);
        assert_eq!(attacked(&g), g.wire(IDOL).as_str(), "only a {is}");
        assert_eq!(damage(&mut g), (lost, 0), "only a {is}");
    }
}

/// Control, REQ-TURN-002, CR 506.4e: a Siege is attacked under its controller's opponent's
/// protection. As a battle it is still attacked; as a luminary its protector does not control it
/// and it is removed.
#[test]
fn req_turn_002_cr_506_4e_protector_does_not_control_it() {
    let attack = || attack(&[LUMINARY, BATTLE], &["Siege"], "PLAYER_1", &[]);
    let mut g = attack();
    turn(&mut g, &[BATTLE]);
    assert_eq!(attacked(&g), g.wire(IDOL).as_str());
    assert_eq!(damage(&mut g), ([0, 2], 0));
    let mut g = attack();
    turn(&mut g, &[LUMINARY]);
    assert_eq!(attacked(&g), REMOVED);
    assert_eq!(damage(&mut g), ([0, 0], 0));
}

/// REQ-TURN-002, CR 506.4e: a permanent of one type becomes both while it is attacked, and then
/// loses the first type. It was both at an earlier check, so it is still attacked.
#[test]
fn req_turn_002_cr_506_4e_two_changes_through_both() {
    for (was, is, lost) in [(LUMINARY, BATTLE, [0, 2]), (BATTLE, LUMINARY, [2, 0])] {
        let mut g = attack(&[was], &[], "PLAYER_2", &[]);
        turn(&mut g, &[LUMINARY, BATTLE]);
        assert_eq!(attacked(&g), g.wire(IDOL).as_str(), "{was}, now both");
        turn(&mut g, &[is]);
        assert_eq!(attacked(&g), g.wire(IDOL).as_str(), "{was}, now {is}");
        assert_eq!(damage(&mut g), (lost, 0), "{was}, now {is}");
    }
}
