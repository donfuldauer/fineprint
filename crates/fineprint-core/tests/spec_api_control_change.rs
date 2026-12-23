// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Instructions that look at "a permanent you control" use the controller after layer 2
//! (REQ-DSL-010, REQ-SUB-001; CR 613.1b, 701.21a, 701.36a, 701.47a), driven through the public API.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);

/// P1 casts a free instant with the effect `script`; the controllers of the battlefield
/// objects once it has resolved.
fn controllers_after(script: &Value) -> Vec<String> {
    let mut card = def(GREEN_2_2);
    card.card_def_id = "test.control_script".into();
    let face = &mut card.faces[0];
    face.card_types = vec!["Instant".into()];
    face.subtypes.clear();
    face.power = None;
    face.toughness = None;
    face.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    face.abilities = vec![
        serde_json::from_value(json!({"kind":"SPELL","abilityId":"run","effect":script}))
            .expect("script"),
    ];
    let card = card.seal().expect("seal");
    let mut config = cfg();
    config.starting_player = Some(P1);
    config.format.deck.max_copies = 6;
    config.decks = vec![deck(&[(&card.card_def_id, 6)]); 2];
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![card]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let s = start(&mut engine, config, 78);
    let mut cast = false;
    for _ in 0..100 {
        let req = pending(&engine, s).expect("decision");
        let view = engine.get_player_view(s, Viewer::Player(P1)).expect("view");
        let mut answer = scripted_answer(&req);
        if let ChoicePayload::PriorityAction { actions, .. } = &req.payload {
            if cast && view.zones.stack.is_empty() {
                return view
                    .zones
                    .battlefield
                    .iter()
                    .map(|o| o.controller_id.clone())
                    .collect();
            }
            if !cast
                && req.chooser == P1
                && let Some(action) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            {
                cast = true;
                answer = action.clone();
            }
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer).expect("answer");
    }
    panic!("did not resolve {script}");
}

fn you() -> Value {
    json!({"ref":"CONTROLLER"})
}
fn opponent() -> Value {
    json!({"ref":"EACH_OPPONENT"})
}
fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
/// A creature token of `subtype` for `player`.
fn token(subtype: &str, player: Value) -> Value {
    json!({"op":"CREATE_TOKEN","controller":player,"count":{"LITERAL":1},
        "inline":{"cardTypes":["Creature"],"subtypes":[subtype],"colors":["blue"],
            "power":2,"toughness":2}})
}
/// `player` gains control of every creature.
fn control(player: Value) -> Value {
    json!({"op":"GAIN_CONTROL","objects":creatures(),"player":player,
        "duration":{"kind":"UNTIL_END_OF_TURN"}})
}
fn sacrifice(player: Value) -> Value {
    json!({"op":"SACRIFICE","player":player,"selector":creatures(),"count":{"LITERAL":1}})
}

/// REQ-DSL-010, CR 613.1b, 701.21a: the new controller sacrifices the creature, the former
/// controller cannot.
#[test]
fn req_dsl_010_sacrifice_uses_the_current_controller() {
    let stolen = [token("Fish", opponent()), control(you())];
    assert_eq!(controllers_after(&json!(stolen)), ["PLAYER_1"]);
    let [t, c] = stolen;
    assert!(controllers_after(&json!([t, c, sacrifice(you())])).is_empty());
    assert_eq!(
        controllers_after(&json!([t, c, sacrifice(opponent())])),
        ["PLAYER_1"]
    );
}

/// REQ-DSL-010, REQ-SUB-001, CR 613.1b, 701.36a: a stolen token can be populated, a token given
/// away cannot.
#[test]
fn req_dsl_010_populate_uses_the_current_controller() {
    assert_eq!(
        controllers_after(&json!([
            token("Fish", opponent()),
            control(you()),
            {"op":"POPULATE"}
        ])),
        ["PLAYER_1", "PLAYER_1"]
    );
    assert_eq!(
        controllers_after(&json!([
            token("Fish", you()),
            control(opponent()),
            {"op":"POPULATE"}
        ])),
        ["PLAYER_2"]
    );
}

/// REQ-DSL-010, REQ-SUB-001, CR 613.1b, 701.47a: amass uses a stolen Army; an Army given away
/// does not count, so a new one is created.
#[test]
fn req_dsl_010_amass_uses_the_current_controller() {
    let amass = json!({"op":"AMASS","n":{"LITERAL":1}});
    assert_eq!(
        controllers_after(&json!([token("Army", opponent()), control(you()), amass])),
        ["PLAYER_1"]
    );
    let mut given = controllers_after(&json!([token("Army", you()), control(opponent()), amass]));
    given.sort();
    assert_eq!(given, ["PLAYER_1", "PLAYER_2"]);
}
