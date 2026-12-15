// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-API-002, REQ-CAST-002/003. Two seats interact during an Aura cast.
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ApiError, IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceTarget};
use fineprint_core::view::{HandEntryView, Viewer};
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use serde_json::json;
use support::*;
const FIRST: PlayerId = PlayerId::new(1);
const SECOND: PlayerId = PlayerId::new(2);

fn synthetic(id: &str, ty: &str, ability: serde_json::Value) -> CardDefinitionDSL {
    let mut card = def(GREEN_2_2);
    card.card_def_id = id.into();
    let f = &mut card.faces[0];
    f.card_types = vec![ty.into()];
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    if ty == "Enchantment" {
        f.subtypes = vec!["Aura".into()];
    }
    f.abilities = vec![serde_json::from_value(ability).expect("ability")];
    card.seal().expect("seal")
}

fn play(copy: bool) -> String {
    let mut engine = RulesEngine::new();
    let aura = synthetic(
        "test.enchant_player",
        "Enchantment",
        json!({
            "kind":"KEYWORD","abilityId":"enchant","keyword":"ENCHANT","params":{"object":{"player":true}}
        }),
    );
    let mut effect = json!({"op":"CHANGE_TARGETS","objects":{"ref":"TARGET","slot":0}});
    if copy {
        effect["op"] = json!("COPY_SPELL_OR_ABILITY");
        effect["newTargets"] = json!(true);
    }
    let instant = synthetic(
        "test.response",
        "Instant",
        json!({
            "kind":"SPELL","abilityId":"respond",
            "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"]}}],
            "effect":[effect]
        }),
    );
    let mut config = cfg();
    config.starting_player = Some(FIRST);
    config.format.deck.max_copies = 6;
    config.decks = vec![
        deck(&[(&aura.card_def_id, 6)]),
        deck(&[(&instant.card_def_id, 6)]),
    ];
    let report = engine.register_card_definitions(vec![aura, instant]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut s = start(&mut engine, config, 78);
    let mut casts = 0;
    let mut prompts = 0;
    for _ in 0..100 {
        let req = pending(&engine, s).expect("decision");
        let view = engine
            .get_player_view(s, Viewer::Player(FIRST))
            .expect("view");
        assert!(
            view.zones.hands["PLAYER_2"].iter().all(
                |v| matches!(v,HandEntryView::Hidden(h) if h.hidden && h.card_def_id.is_none())
            )
        );
        if casts == 2 && prompts == 3 && view.zones.stack.is_empty() {
            let board = view.zones.battlefield;
            assert_eq!(board.len(), if copy { 2 } else { 1 });
            assert!(
                board
                    .iter()
                    .any(|o| o.attached_to.as_deref() == Some("PLAYER_2")
                        && o.controller_id == if copy { "PLAYER_2" } else { "PLAYER_1" })
            );
            if copy {
                assert!(board.iter().any(|o| o.controller_id == "PLAYER_1"
                    && o.attached_to.as_deref() == Some("PLAYER_1")));
            }
            return view.state_hash;
        }
        let mut answer = scripted_answer(&req);
        if let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && ((casts == 0 && req.chooser == FIRST) || (casts == 1 && req.chooser == SECOND))
            && let Some(action) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            answer = action.clone();
            casts += 1;
        }
        if let ChoicePayload::ChooseTargets { slots, .. } = &req.payload {
            assert_eq!(req.chooser, if prompts == 0 { FIRST } else { SECOND });
            let before = bytes(&engine, s);
            let bad = respond(
                &mut engine,
                s,
                req.chooser,
                req.request_id,
                ChoiceResponse::PassPriority,
            );
            assert!(matches!(bad, Err(ApiError::IllegalResponse(_))));
            assert_eq!(before, bytes(&engine, s));
            let mut restored = RulesEngine::new();
            s = restored
                .deserialize_state(&before)
                .expect("restore target prompt");
            engine = restored;
            assert_eq!(pending(&engine, s), Some(req.clone()));
            assert_eq!(before, bytes(&engine, s));
            let target = match prompts {
                0 => ChoiceTarget::Player(FIRST),
                1 => *slots[0]
                    .legal
                    .iter()
                    .find(|t| matches!(t, ChoiceTarget::Object(_)))
                    .expect("Aura spell"),
                2 => ChoiceTarget::Player(SECOND),
                _ => panic!("extra target decision"),
            };
            assert!(slots[0].legal.contains(&target));
            answer = ChoiceResponse::SelectTargets {
                targets: vec![vec![target]],
            };
            prompts += 1;
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer).expect("legal action");
    }
    panic!("did not resolve, {casts} casts, {prompts} prompts")
}

#[test]
fn req_cast_003_both_seats_can_retarget_and_replay() {
    for copy in [false, true] {
        assert_eq!(play(copy), play(copy));
    }
}

#[test]
fn req_cast_002_nested_cast_and_card_copy_pay_their_own_costs() {
    for (copy, free) in [(false, false), (false, true), (true, true)] {
        let objects = json!({"zones":["HAND"],"pred":"IS_CREATURE","count":{"LITERAL":1}});
        let effect = if copy {
            json!({"op":"NATIVE_EFFECT","id":"native.copy.cast_copy_of_card","version":1,"params":{"objects":objects,"withoutPaying":true}})
        } else if free {
            json!({"op":"CAST_FROM","objects":objects,"withoutPaying":true})
        } else {
            json!({"op":"CAST_FROM","objects":objects,"altCost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]})
        };
        let spell = synthetic(
            "test.nested",
            "Instant",
            json!({
                "kind":"SPELL","abilityId":"nest","effect":[effect]
            }),
        );
        let mut engine = RulesEngine::new();
        let mut config = cfg();
        config.starting_player = Some(FIRST);
        config.format.starting_hand_size = 5;
        config.format.deck.max_copies = 6;
        config.decks = vec![
            deck(&[(&spell.card_def_id, 3), (ID_GREEN_2_2, 3)]),
            deck(&[(&spell.card_def_id, 6)]),
        ];
        let report = engine.register_card_definitions(vec![def(GREEN_2_2), spell]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let s = start(&mut engine, config, 91);
        let req = run_until(&mut engine, s, |r| {
            r.chooser == FIRST
                && matches!(&r.payload,ChoicePayload::PriorityAction{actions,..} if actions.iter().any(|a|matches!(a,ChoiceResponse::InitiateCast{..})))
        });
        let ChoicePayload::PriorityAction { actions, .. } = req.payload else {
            panic!("expected cast")
        };
        let action = actions
            .into_iter()
            .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            .expect("cast");
        let hand = engine
            .get_player_view(s, Viewer::Player(FIRST))
            .expect("view")
            .zones
            .hands["PLAYER_1"]
            .len();
        respond(&mut engine, s, FIRST, req.request_id, action).expect("cast");
        let mut saw_nested = false;
        for _ in 0..30 {
            let view = engine
                .get_player_view(s, Viewer::Player(FIRST))
                .expect("view");
            saw_nested |= view
                .zones
                .stack
                .iter()
                .any(|o| o.card_def_id.as_deref() == Some(ID_GREEN_2_2));
            if !view.zones.battlefield.is_empty() {
                break;
            }
            step(&mut engine, s);
        }
        let view = engine
            .get_player_view(s, Viewer::Player(FIRST))
            .expect("view");
        assert!(saw_nested);
        assert_eq!(
            view.zones.battlefield[0].card_def_id.as_deref(),
            Some(ID_GREEN_2_2)
        );
        assert_eq!(view.players[0].life, if free { 20 } else { 18 });
        assert_eq!(
            view.zones.hands["PLAYER_1"].len(),
            hand - if copy { 1 } else { 2 }
        );
    }
}
