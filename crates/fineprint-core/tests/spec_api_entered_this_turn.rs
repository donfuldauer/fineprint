// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-003, CR 400.7, CR 110.2: ENTERED_THIS_TURN in a live game follows the entry, not control.
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

fn card(id: &str, types: &[&str], pt: Option<(i64, i64)>, ability: Value) -> CardDefinitionDSL {
    let mut c = def(GREEN_2_2);
    c.card_def_id = id.into();
    let f = &mut c.faces[0];
    f.name = id.into();
    f.card_types = types.iter().map(|t| (*t).to_string()).collect();
    let v = |n: i64| Some(serde_json::from_value(json!({"LITERAL":n})).unwrap());
    f.power = pt.and_then(|p| v(p.0));
    f.toughness = pt.and_then(|p| v(p.1));
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = vec![serde_json::from_value(ability).unwrap()];
    c.seal().unwrap()
}
fn spell(id: &str, effect: Value) -> CardDefinitionDSL {
    card(
        id,
        &["Instant"],
        None,
        json!({"kind":"SPELL","abilityId":"run","effect":effect}),
    )
}
fn you() -> Value {
    json!({"ref":"CONTROLLER"})
}
fn token(ty: &str, who: Value) -> Value {
    let mut inline = json!({"cardTypes":[ty],"subtypes":[],"colors":["blue"]});
    if ty == "Creature" {
        inline["power"] = json!(2);
        inline["toughness"] = json!(2);
    }
    json!({"op":"CREATE_TOKEN","inline":inline,"count":{"LITERAL":1},"controller":who})
}
fn theirs() -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"op":"NOT","condition":{"pred":"CONTROLLED_BY","player":you()}}]})
}
/// Each seat in `casters` casts its first castable spell once, on its own turn; returns the final view.
fn play(
    defs: Vec<CardDefinitionDSL>,
    decks: [Vec<(&str, u32)>; 2],
    hand: u32,
    casters: &[u64],
) -> Value {
    let p1 = PlayerId::new(1);
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(defs);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = cfg();
    config.starting_player = Some(p1);
    config.format.deck.max_copies = 6;
    config.format.starting_hand_size = hand;
    config.decks = decks.iter().map(|d| deck(d)).collect();
    let s = start(&mut engine, config, 78);
    let mut next = 0;
    for _ in 0..200 {
        let req = pending(&engine, s).expect("decision");
        let view = json!(engine.get_player_view(s, Viewer::Player(p1)).unwrap());
        let priority = matches!(req.payload, ChoicePayload::PriorityAction { .. });
        if next == casters.len()
            && priority
            && view["zones"]["stack"].as_array().unwrap().is_empty()
        {
            return view;
        }
        let mut answer = scripted_answer(&req);
        if let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && next < casters.len()
            && req.chooser == PlayerId::new(casters[next])
            && view["turnInfo"]["turnNumber"] == casters[next]
            && let Some(a) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            next += 1;
            answer = a.clone();
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("submit_action failed: {e:?}"));
    }
    panic!("not finished");
}
/// P1 makes a creature on turn 1. On turn 2 P2 casts a spell that marks creatures that entered this turn.
fn charge(first: Vec<Value>) -> Value {
    let mut ops = first;
    ops.push(json!({"op":"PUT_COUNTERS","objects":{"zones":["BATTLEFIELD"],"pred":"ENTERED_THIS_TURN"},"kind":"charge","count":{"LITERAL":1}}));
    let view = play(
        vec![
            spell("test.entered_make", json!([token("Creature", you())])),
            spell("test.entered_mark", json!(ops)),
        ],
        [
            vec![("test.entered_make", 6)],
            vec![("test.entered_mark", 6)],
        ],
        3,
        &[1, 2],
    );
    json!(
        view["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["counters"].clone())
            .collect::<Vec<_>>()
    )
}
/// Control: untouched, the turn 1 creature is not marked; a new token is.
#[test]
fn req_dsl_003_new_creature_entered_this_turn() {
    assert_eq!(charge(vec![]), json!([{}]));
    assert_eq!(
        charge(vec![token("Creature", you())]),
        json!([{}, {"charge":1}])
    );
}
/// CR 400.7: a control change is not a zone change; the creature did not enter this turn.
#[test]
fn req_dsl_003_stolen_creature_did_not_enter_this_turn() {
    let steal = json!({"op":"GAIN_CONTROL","objects":theirs(),"duration":{"kind":"UNTIL_END_OF_TURN"},"player":you()});
    assert_eq!(charge(vec![steal]), json!([{}]));
}
