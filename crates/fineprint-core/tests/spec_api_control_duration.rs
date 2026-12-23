// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-010, REQ-LAYER-001. A control effect on a permanent its controller already controls
//! has its own duration (CR 611.2a, 611.2c, 613.7b), in live games.

#[path = "spec_api_hand_support.rs"]
mod hand;

use hand::*;
use serde_json::{Value, json};

fn steal(duration: &Value) -> Value {
    json!({"op": "GAIN_CONTROL", "objects": of_type("Creature"), "player": {"ref": "CONTROLLER"},
        "duration": duration})
}

/// P1 takes P2's only creature once per duration, in order, on turn 1. Its controller on turn 2,
/// and how many times a control change was noticed on turn 1.
fn after_cleanup(durations: &[Value]) -> (String, Value) {
    let make = json!([{"op": "CREATE_TOKEN", "controller": {"ref": "EACH_OPPONENT"},
        "count": {"LITERAL": 1}, "inline": {"cardTypes": ["Creature"], "subtypes": ["Fish"],
        "colors": ["blue"], "power": 2, "toughness": 2}}]);
    let watcher = json!([{"kind": "TRIGGERED", "abilityId": "watch",
        "trigger": {"mode": "EVENT", "event": {"kind": "CONTROL_CHANGED", "subject": of_type("Creature")}},
        "effect": [{"op": "PUT_COUNTERS", "objects": {"ref": "SELF"}, "kind": "charge",
            "count": {"LITERAL": 1}}]}]);
    let mut cards = vec![
        (sorcery("test.make", Value::Null, make, &[]), 1),
        (card("test.watcher", "Artifact", &[], "{0}", watcher), 1),
    ];
    for (i, d) in durations.iter().enumerate() {
        let id = format!("test.steal{i}");
        cards.push((sorcery(&id, Value::Null, json!([steal(d)]), &[]), 1));
    }
    let mut t = Table::new(&cards, 2, 0);
    let controller = |t: &Table| {
        let v = t.view();
        let objects = v["zones"]["battlefield"].as_array().unwrap().clone();
        let token = objects.iter().find(|o| o["cardDefId"] != "test.watcher");
        token.unwrap()["controllerId"].as_str().unwrap().to_owned()
    };
    t.act("test.watcher", None);
    t.act("test.make", None);
    assert_eq!(controller(&t), "PLAYER_2");
    for i in 0..durations.len() {
        t.act(&format!("test.steal{i}"), None);
        assert_eq!(controller(&t), "PLAYER_1");
    }
    let changes = t.objects("battlefield", "test.watcher")[0]["counters"]["charge"].clone();
    t.advance_to(1, "END");
    while t.view()["turnInfo"]["turnNumber"] == 1 {
        t.step();
    }
    (controller(&t), changes)
}

#[test]
fn req_dsl_010_cr_611_2a_one_control_effect_lasts_its_own_duration() {
    let (permanent, turn) = (
        json!({"kind": "PERMANENT"}),
        json!({"kind": "UNTIL_END_OF_TURN"}),
    );
    assert_eq!(after_cleanup(&[permanent]), ("PLAYER_1".into(), json!(1)));
    assert_eq!(after_cleanup(&[turn]), ("PLAYER_2".into(), json!(1)));
}

/// CR 611.2a, 611.2c, 613.7b: the longer effect outlasts the shorter one in both orders, and the
/// second one changes nothing yet, so it is no control change.
#[test]
fn req_dsl_010_cr_611_2a_longer_control_effect_survives_the_shorter_one() {
    let (permanent, turn) = (
        json!({"kind": "PERMANENT"}),
        json!({"kind": "UNTIL_END_OF_TURN"}),
    );
    for durations in [[turn.clone(), permanent.clone()], [permanent, turn]] {
        assert_eq!(after_cleanup(&durations), ("PLAYER_1".into(), json!(1)));
    }
}
