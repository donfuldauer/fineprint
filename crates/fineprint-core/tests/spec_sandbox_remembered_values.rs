// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A sandbox edit inside a resolution keeps what the effect already remembered
//! (REQ-API-003, REQ-SBX-001, CR 608.2c, 608.2h).
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
use fineprint_core::view::Viewer;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::json;
use support::*;

const P1: PlayerId = PlayerId::new(1);

/// The trigger remembers 20 life and asks whether to gain that much. A life total set at the
/// question is either refused or leaves the remembered 20 alone.
#[test]
fn edit_at_a_nested_choice_keeps_the_remembered_value() {
    let you = json!({"ref":"CONTROLLER"});
    let mut card = def(GREEN_2_2);
    card.card_def_id = "test.memo".into();
    let f = &mut card.faces[0];
    f.card_types = vec!["Artifact".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = serde_json::from_value(json!([{
        "kind":"TRIGGERED","abilityId":"enter","functionsIn":["BATTLEFIELD"],
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[
            {"op":"REMEMBER","into":"MEMORY","key":"n",
                "value":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}}},
            {"op":"MAY","player":you,"body":[
                {"op":"GAIN_LIFE","player":you,"amount":{"MEMORY":"n"}}]}]}]))
    .unwrap();
    let card = card.seal().unwrap();
    let mut config = cfg();
    config.starting_player = Some(P1);
    config.format.deck.max_copies = 6;
    config.decks = vec![deck(&[(&card.card_def_id, 6)]); 2];
    let mut e = RulesEngine::new();
    assert!(e.register_card_definitions(vec![card]).rejected.is_empty());
    let s = start(&mut e, config, 78);
    let mut cast = false;
    let mut expected = None;
    for _ in 0..60 {
        let mut q = pending(&e, s).unwrap();
        let view = e.get_player_view(s, Viewer::Player(P1)).unwrap();
        let mut answer = scripted_answer(&q);
        if let ChoicePayload::PriorityAction { actions, .. } = &q.payload {
            if let Some(expected) = expected
                && view.zones.stack.is_empty()
            {
                assert_eq!(json!(view)["players"][0]["life"], expected);
                return;
            }
            if !cast
                && q.chooser == P1
                && let Some(a) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            {
                answer = a.clone();
                cast = true;
            }
        } else if q.validate(&ChoiceResponse::Yes).is_ok() {
            let set_life = |player| SandboxRequest {
                command: SandboxCommand::MutatePlayer {
                    player,
                    mutations: vec![PlayerMutation::SetLife(30)],
                },
                run_sba_and_triggers_after: false,
            };
            // The effect remembers nothing about the opponent.
            e.execute_sandbox_command(s, &set_life(PlayerId::new(2)))
                .unwrap();
            let accepted = e.execute_sandbox_command(s, &set_life(P1)).is_ok();
            expected = Some(if accepted { 50 } else { 40 });
            answer = ChoiceResponse::Yes;
            q = pending(&e, s).unwrap();
        }
        respond(&mut e, s, q.chooser, q.request_id, answer).unwrap();
    }
    panic!("the ability did not resolve");
}
