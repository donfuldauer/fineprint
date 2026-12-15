// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ZONE-002. Explicit child play, nested return and save replay.
#[path = "spec_api_support.rs"]
mod support;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::json;
use support::*;

/// REQ-ZONE-002, REQ-API-002. Multiple nested children must unwind only
/// one parent at a time, with no concession leaking into the parent.
#[test]
fn req_zone_002_play_two_children_and_resume() {
    nested(false);
}

/// REQ-API-004. A sampled child must also unwind both enclosing games.
#[test]
fn req_api_004_fork_two_children_and_resume() {
    nested(true);
}

fn nested(fork: bool) {
    let mut engine = RulesEngine::new();
    let mut spell = def(GREEN_2_2);
    spell.card_def_id = "test.inner_spell".into();
    let face = &mut spell.faces[0];
    face.card_types = vec!["Instant".into()];
    face.power = None;
    face.toughness = None;
    face.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    face.abilities = vec![
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"inner","effect":[
            {"op":"NATIVE_EFFECT","id":"native.subgame.start","version":1,"params":{}},
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        }))
        .unwrap(),
    ];
    let mut cfg = cfg();
    cfg.format.deck.max_copies = 24;
    cfg.format.deck.max_main = Some(24);
    cfg.decks = vec![deck(&[(&spell.card_def_id, 24)]); 2];
    assert!(
        engine
            .register_card_definitions(vec![spell.seal().unwrap()])
            .rejected
            .is_empty()
    );
    assert!(engine.create_match(cfg.clone(), 7).is_err());
    cfg.format.format_id = "subgame".into();
    cfg.format.starting_hand_size = 7;
    cfg.format.deck_lists_open = fork;
    let mut id = start(&mut engine, cfg, 7);
    for depth in 1..=2 {
        let mut cast = false;
        for _ in 0..30 {
            let q = pending(&engine, id).unwrap();
            if q.reason.cr.starts_with(&format!("Subgame {depth} ")) {
                break;
            }
            let mut response = scripted_answer(&q);
            if !cast
                && let ChoicePayload::PriorityAction { actions, .. } = &q.payload
                && let Some(a) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            {
                response = a.clone();
                cast = true;
            }
            respond(&mut engine, id, q.chooser, q.request_id, response).unwrap();
        }
        let q = pending(&engine, id).unwrap();
        assert!(
            q.reason.cr.starts_with(&format!("Subgame {depth} ")),
            "{q:?}"
        );
        assert!(matches!(q.payload, ChoicePayload::MulliganDecision { .. }));
        let save = bytes(&engine, id);
        id = engine.deserialize_state(&save).unwrap();
        assert_eq!(pending(&engine, id).unwrap(), q);
    }
    if fork {
        let viewer = pending(&engine, id).unwrap().chooser;
        id = engine
            .fork_match(
                id,
                fineprint_core::api::ForkOptions {
                    determinize_for: Some(viewer),
                    ..Default::default()
                },
            )
            .unwrap();
        id = engine.deserialize_state(&bytes(&engine, id)).unwrap();
    }
    for remaining in [1, 0] {
        let q = pending(&engine, id).unwrap();
        let result = engine.concede(id, q.chooser).unwrap();
        assert!(result.game_over.is_none());
        let next = result.pending.unwrap();
        assert_eq!(next.reason.cr.starts_with("Subgame "), remaining == 1);
        let save = bytes(&engine, id);
        id = engine.deserialize_state(&save).unwrap();
        assert_eq!(pending(&engine, id).unwrap(), next);
    }
}
