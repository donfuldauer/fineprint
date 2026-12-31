// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A spell whose own ability sets its total cost or a minimum for it (REQ-CAST-001, REQ-LAYER-004;
//! CR 113.6b, 601.2f).

#[path = "spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn game(cost: &str, rules: &[Value]) -> Game {
    let mut d = card(
        "test.spell",
        &["Sorcery"],
        None,
        vec![
            json!({"kind":"STATIC","abilityId":"price","functionsIn":["STACK"],"effects":rules}),
            json!({"kind":"SPELL","abilityId":"run","effect":[
            {"op":"GAIN_LIFE","player":you(),"amount":{"LITERAL":1}}]}),
        ],
    );
    d.faces[0].mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    Game::new(vec![d.seal().unwrap()])
}
fn offered(g: &Game) -> bool {
    let ChoicePayload::PriorityAction { actions, .. } = pending(&g.e, g.s).unwrap().payload else {
        panic!()
    };
    let cast = |a: &ChoiceResponse| matches!(a, ChoiceResponse::InitiateCast { .. });
    actions.iter().any(cast)
}
fn set(cost: &str) -> Value {
    json!({"type":"RULE","kind":"COST_SET","objects":{"ref":"SELF"},
        "cost":[{"cost":"PAY_MANA","mana":cost}]})
}
fn minimum(n: u32) -> Value {
    json!({"type":"RULE","kind":"COST_MINIMUM","objects":{"ref":"SELF"},"minimum":n})
}

#[test]
fn a_spell_sets_its_own_total_cost() {
    let mut g = game("{2}", &[set("{0}")]);
    assert!(offered(&g));
    g.cast("test.spell");
    assert_eq!(g.life(), 21);
    assert!(!offered(&game("{0}", &[set("{2}")])));
}

#[test]
fn a_spell_has_its_own_minimum_cost() {
    assert!(!offered(&game("{0}", &[minimum(2)])));
    assert!(offered(&game("{0}", &[minimum(0)])));
}

/// The minimum applies first, whatever the order of the abilities, as for other objects' rules.
#[test]
fn the_set_cost_applies_after_the_minimum() {
    assert!(offered(&game("{2}", &[set("{0}"), minimum(2)])));
    assert!(offered(&game("{2}", &[minimum(2), set("{0}")])));
}
