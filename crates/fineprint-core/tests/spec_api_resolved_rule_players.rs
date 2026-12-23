// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LAYER-002, REQ-DSL-010. A resolved rule effect applies to the players it names, as the
//! same words do in a static ability (CR 611.2, 611.2c, 613.11), in live games.

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use hand::*;
use serde_json::{Value, json};

fn rule(players: Option<Value>, mut effect: Value) -> Value {
    effect["type"] = json!("RULE");
    if let Some(players) = players {
        effect["players"] = players;
    }
    json!([{"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "PERMANENT"},
        "effects": [effect]}])
}

/// Life totals after P1 resolved "`players` can't gain life" and then each player gains 1.
fn gains(targets: Value, players: Option<Value>) -> (i64, i64) {
    let gain = json!([{"op": "GAIN_LIFE", "player": {"players": "ALL_PLAYERS"},
        "amount": {"LITERAL": 1}}]);
    let stop = json!({"kind": "LIFE_RULE", "action": "CANT_GAIN_LIFE"});
    let mut t = Table::new(
        &[
            (sorcery("test.rule", targets, rule(players, stop), &[]), 1),
            (sorcery("test.gain", Value::Null, gain, &[]), 1),
        ],
        2,
        0,
    );
    t.act("test.rule", None);
    t.act("test.gain", None);
    (t.life(1), t.life(2))
}

#[test]
fn req_layer_002_cr_611_2_life_rule_binds_only_the_players_it_names() {
    let life = |players| gains(Value::Null, players);
    assert_eq!(life(None), (20, 20));
    assert_eq!(life(Some(json!({"players": "ALL_PLAYERS"}))), (20, 20));
    assert_eq!(life(Some(json!({"ref": "CONTROLLER"}))), (20, 21));
    assert_eq!(life(Some(json!({"ref": "EACH_OPPONENT"}))), (21, 20));
}

/// CR 608.2h: the target is known only while the spell resolves.
#[test]
fn req_layer_002_cr_608_2h_life_rule_binds_the_targeted_player() {
    let targets = json!([{"slot": 0, "min": 1, "max": 1, "selector": {"pred": "IS_PLAYER"}}]);
    let (p1, p2) = gains(targets, Some(json!({"ref": "TARGET", "slot": 0})));
    assert_eq!((p1.min(p2), p1.max(p2)), (20, 21));
}

/// The number of actions P2 has of kind `wanted` on its first turn after P1 resolved `effect`.
fn opponent_offers(effect: Value, wanted: fn(&R) -> bool) -> usize {
    let mut t = Table::new(
        &[
            (sorcery("test.rule", Value::Null, effect, &[]), 4),
            (card("test.bear", "Creature", &[], "{0}", json!([])), 4),
        ],
        2,
        2,
    );
    t.act("test.rule", None);
    t.advance_to(2, "MAIN");
    let q = t.request();
    assert_eq!(q.chooser, P2);
    let ChoicePayload::PriorityAction { actions, .. } = q.payload else {
        panic!("no priority")
    };
    actions.iter().filter(|a| wanted(a)).count()
}

#[test]
fn req_layer_002_cr_611_2_cast_prohibition_binds_only_the_players_it_names() {
    let casts = |players| {
        let stop = json!({"kind": "PROHIBITION", "action": "CAST"});
        opponent_offers(rule(Some(players), stop), |a| {
            matches!(a, R::InitiateCast { .. })
        })
    };
    assert!(casts(json!({"ref": "CONTROLLER"})) > 0);
    assert_eq!(casts(json!({"ref": "EACH_OPPONENT"})), 0);
}

/// Lands P1 and then P2 can play in one turn after P1 resolved an additional land play effect.
fn land_plays(players: Option<Value>) -> (usize, usize) {
    let extra = json!({"kind": "ADDITIONAL_LAND_PLAY"});
    let mut t = Table::new(
        &[
            (
                sorcery("test.rule", Value::Null, rule(players, extra), &[]),
                1,
            ),
            (card("test.land", "Land", &[], "", json!([])), 5),
        ],
        2,
        1,
    );
    let mut lands = |turn| {
        let mut played = 0;
        t.advance_to(turn, "MAIN");
        if turn == 1 {
            t.act("test.rule", None);
        }
        loop {
            let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
                panic!("no priority")
            };
            let land = actions
                .into_iter()
                .find(|a| matches!(a, R::PlayLand { .. }));
            let Some(land) = land else { return played };
            t.answer(land);
            played += 1;
        }
    };
    (lands(1), lands(2))
}

/// A permission that names nobody is its controller's, as in a static ability.
#[test]
fn req_layer_002_cr_305_2_additional_land_play_is_the_controllers() {
    assert_eq!(land_plays(None), (2, 1));
    assert_eq!(land_plays(Some(json!({"players": "ALL_PLAYERS"}))), (2, 2));
}
