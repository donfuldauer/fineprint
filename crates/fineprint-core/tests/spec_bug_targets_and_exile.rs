// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A target selector that names a target is refused at registration, and a card face down in exile
//! can be turned face up (REQ-ING-008, REQ-ZONE-001; CR 601.2c, 406.3).
#[path = "spec_api_board_support.rs"]
mod support;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_dsl::card::SupportStatus;
use serde_json::{Value, json};
use support::*;

fn status(d: fineprint_dsl::card::CardDefinitionDSL) -> SupportStatus {
    let mut e = RulesEngine::new();
    let id = d.card_def_id.clone();
    let r = e.register_card_definitions(vec![d]);
    assert!(r.rejected.is_empty(), "{r:?}");
    e.card_definition(&id).unwrap().support_status
}

/// A spell whose second target is narrowed by `pred`.
fn two_targets(pred: Value) -> fineprint_dsl::card::CardDefinitionDSL {
    let second =
        json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},pred]});
    card(
        "test.spell",
        &["Sorcery"],
        None,
        vec![json!({"kind":"SPELL","abilityId":"run",
        "targets":[{"slot":0,"min":1,"max":1,"selector":creatures()},
            {"slot":1,"min":1,"max":1,"selector":second}],
        "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":1}}]})],
    )
}

#[test]
fn a_target_selector_that_names_a_target_is_unsupported() {
    let weaker = json!({"pred":"POWER","cmp":"LT","value":{"ATTR":{"ref":"TARGET","slot":0,"attr":"POWER"}}});
    for pred in [
        weaker.clone(),
        json!({"op":"NOT","condition":weaker}),
        json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"TARGET","slot":0}}),
        json!({"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":0}}}),
    ] {
        assert_eq!(
            status(two_targets(pred.clone())),
            SupportStatus::Unsupported,
            "{pred}"
        );
    }
    let plain = json!({"pred":"CONTROLLED_BY","player":you()});
    assert_eq!(status(two_targets(plain)), SupportStatus::AutoParsed);
}

/// A card from the hand is exiled face down, then turned face up.
#[test]
fn turn_face_up_shows_the_card_to_the_opponent() {
    let exiled = json!({"zones":["EXILE"],"pred":"OWNED_BY","player":you()});
    let device = card(
        "test.device",
        &["Artifact"],
        None,
        vec![
            act(
                "hide",
                free(),
                json!([{"op":"MOVE","objects":{"zones":["HAND"],"pred":"OWNED_BY","player":you()},"toZone":"EXILE","faceDown":true}]),
            ),
            act(
                "show",
                free(),
                json!([{"op":"TURN_FACE_UP","objects":exiled}]),
            ),
            act(
                "count",
                free(),
                json!([{"op":"GAIN_LIFE","player":you(),"amount":{"COUNT":exiled}}]),
            ),
        ],
    );
    let mut g = Game::new(vec![device, bear()]);
    g.cast("test.device");
    g.activate("hide");
    let seen = |g: &Game| -> Value {
        let v = json!(
            g.e.get_player_view(
                g.s,
                fineprint_core::view::Viewer::Player(fineprint_base::ids::PlayerId::new(2))
            )
            .unwrap()
        );
        v["zones"]["exile"][0].clone()
    };
    println!("opponent before: {}", seen(&g));
    assert_eq!(seen(&g)["cardDefId"], Value::Null);
    let before = g.life();
    g.activate("count");
    assert_eq!(
        g.life(),
        before,
        "the selector finds the exiled card (gain 1, pay 1)"
    );
    g.activate("show");
    let after = seen(&g);
    println!("opponent after: {after}");
    assert_eq!(
        after["cardDefId"],
        json!("test.ref_bear"),
        "TURN_FACE_UP left the exiled card face down: {after}"
    );
}
