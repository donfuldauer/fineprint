// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-003, REQ-DSL-014, REQ-API-002. Facts that a resolving script reads about objects in a
//! live game: a zero-cost synthetic red instant runs the script.
#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

/// Casts a red instant with `script`; the hand also holds one `{1}{G}` 2/2 with `abilities`.
fn run(script: Value, abilities: Value) -> Value {
    let mut engine = RulesEngine::new();
    let active = PlayerId::new(1);
    let mut card = def(GREEN_2_2);
    card.card_def_id = "test.script_spell".into();
    let f = &mut card.faces[0];
    f.card_types = vec!["Instant".into()];
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    f.color_indicator = Some(serde_json::from_value(json!(8)).expect("red"));
    f.abilities = vec![
        serde_json::from_value(json!({"kind":"SPELL","abilityId":"run","effect":script}))
            .expect("script"),
    ];
    let card = card.seal().expect("seal");
    let mut body = def(GREEN_2_2);
    body.card_def_id = "test.script_body".into();
    body.faces[0].abilities = serde_json::from_value(abilities).expect("abilities");
    let body = body.seal().expect("seal");
    let mut config = cfg();
    config.starting_player = Some(active);
    config.format.deck.max_copies = 6;
    config.format.starting_hand_size = 6;
    config.decks = vec![
        deck(&[(&card.card_def_id, 5), (&body.card_def_id, 1)]),
        deck(&[(&card.card_def_id, 6)]),
    ];
    let report = engine.register_card_definitions(vec![card, body]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let s = start(&mut engine, config, 78);
    let (mut cast, mut saw_stack) = (false, false);
    for _ in 0..60 {
        let req = pending(&engine, s).expect("decision");
        let view = engine
            .get_player_view(s, Viewer::Player(active))
            .expect("view");
        saw_stack |= !view.zones.stack.is_empty();
        if saw_stack
            && view.zones.stack.is_empty()
            && matches!(req.payload, ChoicePayload::PriorityAction { .. })
        {
            return json!(view);
        }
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
        respond(&mut engine, s, req.chooser, req.request_id, answer).expect("response");
    }
    panic!("did not resolve");
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
fn deploy() -> Value {
    json!({"op":"MOVE","objects":{"zones":["HAND"],"pred":"IS_CREATURE"},"toZone":"BATTLEFIELD"})
}
fn damaged(from: Value) -> usize {
    let v = run(
        json!([deploy(),
            {"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":creatures(),"amount":{"LITERAL":2}}]),
        json!([{"kind":"KEYWORD","abilityId":"p","keyword":"PROTECTION","params":{"from":from}}]),
    );
    v["zones"]["battlefield"].as_array().unwrap().len()
}

/// CR 702.16e: protection from a quality prevents damage from a spell, which is on the stack.
#[test]
fn req_dsl_014_protection_prevents_damage_from_a_spell() {
    let color = |name: &str| json!([{"pred":"HAS_COLOR","value":{"name":name}}]);
    assert_eq!(damaged(color("red")), 1);
    assert_eq!(damaged(color("blue")), 0);
    assert_eq!(damaged(json!("EVERYTHING")), 1);
}

/// CR 702.16e, 702.16k: the same for protection from a player.
#[test]
fn req_dsl_014_protection_from_a_player_prevents_damage_from_a_spell() {
    assert_eq!(damaged(json!([{"player":{"ref":"CONTROLLER"}}])), 1);
    assert_eq!(damaged(json!([{"player":{"ref":"EACH_OPPONENT"}}])), 0);
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":amount})
}
fn devotion(words: &[&str]) -> Value {
    let words: Vec<_> = words.iter().map(|w| json!({"name":w})).collect();
    let v = run(
        json!([
            deploy(),
            gain(json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"DEVOTION":words}}}))
        ]),
        json!([]),
    );
    v["players"][0]["life"].clone()
}

/// CR 700.5: devotion takes the canonical colour words as well as letters.
#[test]
fn req_dsl_003_devotion_accepts_color_words() {
    assert_eq!(devotion(&["green"]), 21);
    assert_eq!(devotion(&["red"]), 20);
    assert_eq!(devotion(&["black", "green"]), 21);
    assert_eq!(devotion(&["G"]), 21);
}

fn token() -> Value {
    json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Creature"],"power":2,"toughness":2},"count":{"LITERAL":1}})
}
fn died(condition: Value) -> Value {
    let v = run(
        json!([token(), {"op":"DESTROY","objects":creatures()},
            gain(json!({"HISTORY":{"CREATURES_DIED_THIS_TURN":{"where":condition}}}))]),
        json!([]),
    );
    v["players"][0]["life"].clone()
}

/// CR 608.2h, 111.6: last-known information keeps the fact that the creature was a token.
#[test]
fn req_dsl_003_dead_token_is_still_a_token() {
    assert_eq!(died(json!({"pred":"IS_CREATURE"})), 21);
    assert_eq!(died(json!({"pred":"IS_TOKEN"})), 21);
    assert_eq!(
        died(json!({"op":"NOT","condition":{"pred":"IS_TOKEN"}})),
        20
    );
}
