// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! MIRACLE and other triggers that function in a hand (REQ-DSL-014, CR 702.94).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_base::ids::PlayerId;
use fineprint_core::choice::ChoiceResponse;
use hand::*;
use serde_json::{Value, json};

fn miracle_table() -> Table {
    let gain = json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
        "amount": {"LITERAL": 3}}]);
    let miracle = json!({"kind": "KEYWORD", "abilityId": "m", "keyword": "MIRACLE",
        "params": {"cost": {"cost": "PAY_MANA", "mana": "{0}"}}});
    let mut spell = sorcery("test.miracle", Value::Null, gain, &[miracle]);
    spell.faces[0].mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{5}").unwrap());
    Table::new(&[(spell.seal().unwrap(), 10)], 2, 7)
}
fn second_hand(t: &Table, viewer: PlayerId) -> String {
    t.hand_view(viewer)["zones"]["hands"]["PLAYER_2"].to_string()
}

/// REQ-DSL-014, CR 702.94a. Only the first card drawn in a turn can be revealed, and only the
/// player who drew it is asked. The revealed card can be cast for its miracle cost.
#[test]
fn first_draw_of_the_turn_offers_miracle() {
    let mut t = miracle_table();
    assert!(t.asked.iter().all(|(_, cr, _)| cr != "CR 702.94a"));
    while t.request().reason.cr != "CR 702.94a" {
        t.step();
    }
    let q = t.request();
    assert_eq!(q.chooser, P2);
    assert!(q.hidden);
    assert_eq!(q.default_on_timeout, ChoiceResponse::No);
    t.answer(ChoiceResponse::Yes);
    assert!(second_hand(&t, P1).contains("test.miracle"));
    t.advance_to(2, "MAIN");
    assert_eq!(t.life(2), 23);
    assert_eq!(t.view()["players"][1]["handCount"], 3);
}

/// REQ-DSL-014, CR 702.94a. A declined reveal triggers nothing and shows nothing.
#[test]
fn declined_miracle_reveal_stays_hidden() {
    let mut t = miracle_table();
    t.accept = false;
    t.advance_to(2, "MAIN");
    let offers = t.asked.iter().filter(|(_, cr, _)| cr == "CR 702.94a");
    assert_eq!(offers.count(), 1);
    assert_eq!(t.life(2), 20);
    assert_eq!(t.view()["players"][1]["handCount"], 4);
    assert!(!second_hand(&t, P1).contains("test.miracle"));
}

/// REQ-DSL-014, CR 702.94a. The second card drawn in a turn is no miracle.
#[test]
fn second_draw_of_the_turn_offers_no_miracle() {
    let miracle = json!({"kind": "KEYWORD", "abilityId": "m", "keyword": "MIRACLE",
        "params": {"cost": {"cost": "PAY_MANA", "mana": "{0}"}}});
    let draw = json!([{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 2}}]);
    let mut t = Table::new(
        &[(sorcery("test.draw", Value::Null, draw, &[miracle]), 10)],
        2,
        9,
    );
    t.accept = false;
    t.act("test.draw", None);
    assert_eq!(t.count("hands", "test.draw"), 2);
    let offers = t.asked.iter().filter(|(_, cr, _)| cr == "CR 702.94a");
    assert_eq!(offers.count(), 1);
}

/// REQ-DSL-003, CR 113.6. A trigger that functions in a hand sees its own card being drawn,
/// but not the opening hands (CR 103.5).
#[test]
fn trigger_that_functions_in_hand_sees_the_draw() {
    let drawn = json!({"kind": "TRIGGERED", "abilityId": "drawn", "functionsIn": ["HAND"],
        "trigger": {"mode": "EVENT", "event": {"kind": "DRAWN", "subject": {"ref": "SELF"}}},
        "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
            "amount": {"LITERAL": 1}}]});
    let c = card("test.drawn", "Creature", &[], "{5}", json!([drawn]));
    let mut t = Table::new(&[(c, 10)], 2, 7);
    t.advance_to(2, "MAIN");
    assert_eq!((t.life(1), t.life(2)), (20, 21));
}
