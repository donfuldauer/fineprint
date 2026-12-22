// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-TURN-003, CR 725.1a: an inherent trigger that is waiting when an effect
//! ends the turn ceases to exist, like any other waiting trigger.
#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

/// Casts one free artifact whose enters trigger runs the script. Returns (its controller's speed
/// in turn 2, whether anything was on the stack after the enters trigger resolved).
fn exercise(script: Value) -> (Value, bool) {
    let mut engine = RulesEngine::new();
    let active = PlayerId::new(1);
    let mut card = def(GREEN_2_2);
    card.card_def_id = "test.end_turn_script".into();
    let f = &mut card.faces[0];
    f.card_types = vec!["Artifact".into()];
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = vec![
        serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"run","effect":script,
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}}
        }))
        .unwrap(),
    ];
    let card = card.seal().unwrap();
    let mut config = cfg();
    config.starting_player = Some(active);
    config.format.deck.max_copies = 6;
    config.decks = vec![deck(&[(&card.card_def_id, 6)]); 2];
    let report = engine.register_card_definitions(vec![card]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let s = start(&mut engine, config, 78);
    let (mut cast, mut run_seen, mut inherent) = (false, false, false);
    for _ in 0..100 {
        let req = pending(&engine, s).expect("decision");
        let view = json!(engine.get_player_view(s, Viewer::Player(active)).unwrap());
        // Life 19 means that the ability "run" has resolved.
        run_seen |= view["players"][1]["life"] == 19;
        if view["turnInfo"]["turnNumber"] == 2 {
            assert!(run_seen);
            return (
                view["players"][0]["designations"]["speed"].clone(),
                inherent,
            );
        }
        let stacked = !view["zones"]["stack"].as_array().unwrap().is_empty();
        inherent |= run_seen && stacked;
        let mut answer = scripted_answer(&req);
        if !cast
            && req.chooser == active
            && let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && let Some(a) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            cast = true;
            answer = a.clone();
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer).unwrap();
    }
    panic!("turn 2 was not reached");
}

fn steps() -> Vec<Value> {
    vec![
        json!({"op":"INCREASE_SPEED","player":{"ref":"CONTROLLER"}}),
        json!({"op":"LOSE_LIFE","player":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":1}}),
    ]
}

#[test]
fn req_turn_003_speed_trigger_resolves_when_the_turn_continues() {
    assert_eq!(exercise(json!(steps())), (json!(2), true));
}

#[test]
fn req_turn_003_waiting_inherent_trigger_ceases_when_the_turn_ends() {
    let mut script = steps();
    script.push(json!({"op":"NATIVE_EFFECT","id":"native.turn.end_turn","version":1,"params":{}}));
    // CR 725.1a: the speed trigger never reaches the stack.
    assert_eq!(exercise(json!(script)), (json!(1), false));
}
