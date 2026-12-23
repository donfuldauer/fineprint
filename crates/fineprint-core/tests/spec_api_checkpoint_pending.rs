// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The match checkpoint covers effects that wait outside the game state (REQ-NFR-006,
//! REQ-CORE-006, REQ-API-005). Each pair of matches differs only in one answer.

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::IRulesEngine;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use hand::*;
use serde_json::{Value, json};

/// Casts `card` and resolves it. Every mode question is answered `mode` and every question for
/// a player `who`.
fn cast(t: &mut Table, card: &str, mode: u32, who: PlayerId) {
    let v = t.view();
    let hand = v["zones"]["hands"]["PLAYER_1"].as_array().unwrap();
    let id = &hand.iter().find(|o| o["cardDefId"] == card).unwrap()["objectId"];
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority")
    };
    let action = actions
        .into_iter()
        .find(|a| {
            matches!(a, R::InitiateCast { object, .. }
                if *id == format!("OBJ_{}", object.get()))
        })
        .unwrap();
    t.answer(action);
    for _ in 0..60 {
        let q = t.request();
        let modes = R::SelectModes { modes: vec![mode] };
        let player = R::SubmitPlayer { player: who };
        match &q.payload {
            ChoicePayload::PriorityAction { .. } => {
                if q.chooser == P1 && t.view()["zones"]["stack"] == json!([]) {
                    return;
                }
                t.answer(R::PassPriority);
            }
            ChoicePayload::ChooseTargets { .. } => t.answer(R::SelectTargets {
                targets: vec![vec![ChoiceTarget::Player(who)]],
            }),
            _ if q.validate(&modes).is_ok() => t.answer(modes),
            _ if q.validate(&player).is_ok() => t.answer(player),
            _ => t.step(),
        }
    }
    panic!("{card} does not resolve");
}

fn checkpoint(t: &Table) -> String {
    t.engine.replay_checkpoint(t.session).unwrap().unwrap()
}

/// An effect that lets its controller choose between `a` and `b`.
fn either(a: Value, b: Value) -> Value {
    json!([{"op": "CHOOSE_MODE", "chooser": {"ref": "CONTROLLER"}, "min": 1, "max": 1,
        "modes": [{"id": "a", "effect": [a]}, {"id": "b", "effect": [b]}]}])
}

/// Each run gives its checkpoint and what happens later. Equal answers give equal checkpoints.
fn assert_covered<T: PartialEq + std::fmt::Debug>(run: impl Fn(bool) -> (String, T)) {
    let (first, second) = (run(false), run(true));
    assert_eq!(first, run(false));
    assert_ne!(first.1, second.1, "the matches must go on differently");
    assert_ne!(first.0, second.0, "equal checkpoints, different futures");
}

/// CR 615.7: a prevention shield keeps the amount it can still prevent.
#[test]
fn req_nfr_006_remaining_shield_changes_the_checkpoint() {
    assert_covered(|large| {
        let shield = |n: i64| {
            json!({"op": "PREVENT", "duration": {"kind": "UNTIL_END_OF_TURN"},
                "amount": {"LITERAL": n}})
        };
        let bolt = json!([{"op": "DEAL_DAMAGE", "source": {"ref": "SELF"},
            "recipients": {"players": "ALL_PLAYERS"}, "amount": {"LITERAL": 5}}]);
        let shield = sorcery(
            "test.shield",
            Value::Null,
            either(shield(1), shield(4)),
            &[],
        );
        let bolt = sorcery("test.bolt", Value::Null, bolt, &[]);
        let mut t = Table::new(&[(shield, 4), (bolt, 4)], 2, 1);
        cast(&mut t, "test.shield", large.into(), P1);
        let state = checkpoint(&t);
        cast(&mut t, "test.bolt", 0, P1);
        (state, t.life(1))
    });
}

fn token_for_the_opponent() -> fineprint_dsl::card::CardDefinitionDSL {
    let token = json!([{"op": "CREATE_TOKEN", "controller": {"ref": "EACH_OPPONENT"},
        "count": {"LITERAL": 1}, "inline": {"cardTypes": ["Creature"], "subtypes": ["Fish"],
            "colors": ["blue"], "power": 2, "toughness": 2}}]);
    sorcery("test.token", Value::Null, token, &[])
}

/// CR 611.2a: the stated duration decides when a resolved effect ends.
#[test]
fn req_nfr_006_effect_duration_changes_the_checkpoint() {
    assert_covered(|long| {
        let gain = |kind: &str| {
            json!({"op": "GAIN_CONTROL", "player": {"ref": "CONTROLLER"},
                "objects": of_type("Creature"), "duration": {"kind": kind}})
        };
        let steal = either(gain("UNTIL_END_OF_TURN"), gain("UNTIL_YOUR_NEXT_TURN"));
        let steal = sorcery("test.steal", Value::Null, steal, &[]);
        let mut t = Table::new(&[(steal, 4), (token_for_the_opponent(), 4)], 2, 1);
        cast(&mut t, "test.token", 0, P1);
        cast(&mut t, "test.steal", long.into(), P1);
        let state = checkpoint(&t);
        t.advance_to(2, "MAIN");
        let holder = t.view()["zones"]["battlefield"][0]["controllerId"].clone();
        (state, holder)
    });
}

/// CR 603.7: a delayed triggered ability waits with its own instructions.
#[test]
fn req_nfr_006_delayed_trigger_changes_the_checkpoint() {
    assert_covered(|large| {
        let later = |n: i64| {
            json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true,
                "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": {"ref": "CONTROLLER"}},
                "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
                    "amount": {"LITERAL": n}}]})
        };
        let later = sorcery("test.later", Value::Null, either(later(1), later(5)), &[]);
        let mut t = Table::new(&[(later, 8)], 2, 5);
        cast(&mut t, "test.later", large.into(), P1);
        let state = checkpoint(&t);
        t.advance_to(2, "MAIN");
        (state, t.life(1))
    });
}

/// CR 310.9b: the protector chosen for a battle decides who can attack it.
#[test]
fn req_nfr_006_battle_protector_changes_the_checkpoint() {
    assert_covered(|third| {
        let mut siege = card("test.siege", "Battle", &["Siege"], "{0}", json!([]));
        siege.faces[0].defense = Some(3);
        let siege = siege.seal().unwrap();
        let mut t = Table::new(&[(siege, 4), (token_for_the_opponent(), 4)], 3, 1);
        cast(&mut t, "test.token", 0, P1);
        let protector = if third { PlayerId::new(3) } else { P2 };
        cast(&mut t, "test.siege", 0, protector);
        let state = checkpoint(&t);
        for _ in 0..80 {
            let q = t.request();
            if q.chooser == P2
                && let ChoicePayload::DeclareAttackers { .. } = &q.payload
            {
                return (state, format!("{:?}", q.payload));
            }
            t.step();
        }
        panic!("player 2 never attacks");
    });
}
