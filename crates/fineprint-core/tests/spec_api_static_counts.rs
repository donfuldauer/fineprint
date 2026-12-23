// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! P/T operands of static abilities that count objects (REQ-LAYER-001, REQ-DSL-003),
//! observed through the public API (CR 604.7, 611.3a, 613.1, 613.4c).

#![allow(dead_code)]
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
/// The first player casts one spell on turn 1; returns their view with the stack empty again,
/// at the first priority of turn `until` or later.
fn play(defs: Vec<CardDefinitionDSL>, decks: [Vec<(&str, u32)>; 2], until: u64) -> Value {
    let p1 = PlayerId::new(1);
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(defs);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = cfg();
    config.starting_player = Some(p1);
    config.format.deck.max_copies = 6;
    config.format.starting_hand_size = 6;
    config.decks = decks.iter().map(|d| deck(d)).collect();
    let s = start(&mut engine, config, 78);
    let mut cast = false;
    for _ in 0..200 {
        let req = pending(&engine, s).expect("decision");
        let view = json!(engine.get_player_view(s, Viewer::Player(p1)).unwrap());
        let priority = matches!(req.payload, ChoicePayload::PriorityAction { .. });
        let turn = view["turnInfo"]["turnNumber"].as_u64().unwrap();
        let stack = view["zones"]["stack"].as_array().unwrap();
        if cast && priority && turn >= until && stack.is_empty() {
            return view;
        }
        let mut answer = scripted_answer(&req);
        if let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && !cast
            && req.chooser == p1
            && let Some(a) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            cast = true;
            answer = a.clone();
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("submit_action failed: {e:?}"));
    }
    panic!("not finished");
}
fn permanent<'a>(view: &'a Value, id: &str) -> &'a Value {
    view["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["cardDefId"] == id)
        .expect("permanent")
}
/// 0/5 artifact creature, "gets +X/+0, X = number of creatures you control".
fn lord(count: Value) -> CardDefinitionDSL {
    card(
        "test.count_lord",
        &["Artifact", "Creature"],
        Some((0, 5)),
        json!({"kind":"STATIC","abilityId":"a0","effects":[
        {"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},"modification":{"op":"MODIFY_PT","power":{"COUNT":count},"toughness":0}}]}),
    )
}
fn creatures_you_control() -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":you()}]})
}
fn deploy() -> Value {
    json!({"op":"MOVE","objects":{"zones":["HAND"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},"toZone":"BATTLEFIELD"})
}
fn lord_power(count: Value, ops: Vec<Value>, until: u64) -> Value {
    let animator = card(
        "test.count_animator",
        &["Artifact"],
        None,
        json!({"kind":"STATIC","abilityId":"a0","effects":[
        {"type":"CHAR","layer":"4","affected":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},"modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}},
        {"type":"CHAR","layer":"7b","affected":{"sameAsLayer":"4"},"modification":{"op":"SET_BASE_PT","power":3,"toughness":3}}]}),
    );
    let filler = def(GREEN_2_2);
    let view = play(
        vec![
            spell("test.count_spell", json!(ops)),
            lord(count),
            animator,
            filler,
        ],
        [
            vec![
                ("test.count_spell", 4),
                ("test.count_lord", 1),
                ("test.count_animator", 1),
            ],
            vec![(ID_GREEN_2_2, 6)],
        ],
        until,
    );
    permanent(&view, "test.count_lord")["evaluatedCharacteristics"]["power"].clone()
}

fn steal() -> Value {
    json!({"op":"GAIN_CONTROL","objects":theirs(),"duration":{"kind":"UNTIL_END_OF_TURN"},"player":you()})
}
fn opponent() -> Value {
    json!({"ref":"EACH_OPPONENT"})
}

/// REQ-LAYER-001, CR 613.4c: an ordinary creature and the counting creature itself.
#[test]
fn req_layer_001_static_count_includes_a_plain_creature() {
    let ops = vec![token("Creature", you()), deploy()];
    assert_eq!(lord_power(creatures_you_control(), ops, 1), 2);
}

/// REQ-LAYER-001, CR 613.1b, 613.4c: layer 2 decides who controls a counted creature.
#[test]
fn req_layer_001_static_count_reads_layer_2_control() {
    let ops = vec![token("Creature", opponent()), steal(), deploy()];
    assert_eq!(lord_power(creatures_you_control(), ops, 1), 2);
}

/// REQ-LAYER-001, CR 613.1d, 613.4c: a land animated in layer 4 is a creature in layer 7c.
#[test]
fn req_layer_001_static_count_reads_layer_4_types() {
    let ops = vec![token("Land", you()), deploy()];
    assert_eq!(lord_power(creatures_you_control(), ops, 1), 2);
}

/// REQ-LAYER-001, CR 611.3a, 613.5: the count follows control changes that move no object,
/// both when the effect starts and when it ends.
#[test]
fn req_layer_001_static_count_is_not_locked_in() {
    let ops = vec![token("Creature", opponent()), deploy(), steal()];
    assert_eq!(lord_power(creatures_you_control(), ops.clone(), 1), 2);
    assert_eq!(lord_power(creatures_you_control(), ops, 2), 1);
}

/// REQ-DSL-003, CR 109.2: a filter without `zones` counts permanents, as with explicit `BATTLEFIELD`.
#[test]
fn req_dsl_003_static_count_defaults_to_the_battlefield() {
    let mut count = creatures_you_control();
    count.as_object_mut().unwrap().remove("zones");
    let ops = vec![token("Creature", you()), deploy()];
    assert_eq!(lord_power(count, ops, 1), 2);
}
