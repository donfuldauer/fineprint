// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LOOP-001. A trigger chain bounded by a trigger limit terminates, so it is
//! not a mandatory loop and must not end the game in a draw (CR 104.4b).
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

/// Casts one zero-cost artifact and passes until the stack is empty again or the game ends.
/// Returns (reason if the game ended, controller's life, highest life seen).
fn run(limit: Option<Value>, bystander: Option<Value>) -> (Option<String>, i64) {
    let you = json!({"ref":"CONTROLLER"});
    let gain = json!([{"op":"GAIN_LIFE","player":you,"amount":{"LITERAL":1}}]);
    let lose = json!([{"op":"LOSE_LIFE","player":you,"amount":{"LITERAL":1}}]);
    let trig = |id: &str, event: Value, effect: &Value| {
        json!({"kind":"TRIGGERED","abilityId":id,"functionsIn":["BATTLEFIELD"],
            "trigger":{"mode":"EVENT","event":event},"effect":effect})
    };
    let mut back = trig(
        "back",
        json!({"kind":"LIFE_LOST","subject":{"players":"ALL_PLAYERS"}}),
        &gain,
    );
    if let Some(l) = limit {
        back["limit"] = l;
    }
    let mut card = def(GREEN_2_2);
    card.card_def_id = "test.chain".into();
    let f = &mut card.faces[0];
    f.card_types = vec!["Artifact".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    f.abilities = [
        trig(
            "enter",
            json!({"kind":"ENTERS","subject":{"ref":"SELF"}}),
            &gain,
        ),
        trig(
            "forth",
            json!({"kind":"LIFE_GAINED","subject":{"players":"ALL_PLAYERS"}}),
            &lose,
        ),
        back,
    ]
    .into_iter()
    .map(|a| serde_json::from_value(a).expect("ability"))
    .collect();
    // Counts up beside the chain without ever changing its course.
    if let Some(l) = bystander {
        let mut extra = trig(
            "beside",
            json!({"kind":"LIFE_LOST","subject":{"players":"ALL_PLAYERS"}}),
            &json!([{"op":"GAIN_LIFE","player":you,"amount":{"LITERAL":0}}]),
        );
        extra["limit"] = l;
        f.abilities
            .push(serde_json::from_value(extra).expect("ability"));
    }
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
    for _ in 0..200 {
        let req = pending(&engine, s).expect("decision");
        let view = engine.get_player_view(s, Viewer::Player(P1)).expect("view");
        let life = json!(view)["players"][0]["life"].as_i64().expect("life");
        if cast
            && view.zones.stack.is_empty()
            && matches!(req.payload, ChoicePayload::PriorityAction { .. })
        {
            return (None, life);
        }
        let mut answer = scripted_answer(&req);
        if !cast
            && req.chooser == P1
            && let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && let Some(a) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            answer = a.clone();
            cast = true;
        }
        let r = respond(&mut engine, s, req.chooser, req.request_id, answer).expect("legal");
        if let Some(over) = r.game_over {
            return (Some(format!("{:?}", over.reason)), life);
        }
    }
    panic!("chain did not end");
}

/// REQ-LOOP-001, CR 104.4b, CR 733.4: with no limit the chain never ends, so the game is a draw.
#[test]
fn req_loop_001_unlimited_chain_is_a_draw() {
    assert_eq!(run(None, None).0.as_deref(), Some("Draw"));
}

/// REQ-LOOP-001, CR 104.4b: a chain that a per-game limit ends is finite.
#[test]
fn req_loop_001_per_game_limited_chain_is_not_a_draw() {
    assert_eq!(run(Some(json!({"perGame":6})), None), (None, 20));
}

/// REQ-LOOP-001, CR 104.4b: a chain that a per-turn limit ends is finite.
#[test]
fn req_loop_001_per_turn_limited_chain_is_not_a_draw() {
    assert_eq!(run(Some(json!({"perTurn":6})), None), (None, 20));
}

/// REQ-LOOP-001: a limit reached before any position repeats also ends the chain.
#[test]
fn req_loop_001_limit_of_one_ends_the_chain() {
    assert_eq!(run(Some(json!({"perTurn":1})), None), (None, 20));
}

/// REQ-LOOP-001, CR 104.4b, CR 733.4: once a limited ability beside the loop is used up, the
/// positions repeat and the endless chain is still a draw.
#[test]
fn req_loop_001_exhausted_bystander_does_not_hide_an_endless_chain() {
    for limit in [json!({"perTurn":3}), json!({"perGame":3})] {
        assert_eq!(run(None, Some(limit)).0.as_deref(), Some("Draw"));
    }
}
