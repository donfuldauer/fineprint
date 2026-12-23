// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Delayed triggers that move a captured permanent (REQ-DSL-014, REQ-EVENT-002).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
use hand::*;
use serde_json::{Value, json};

fn creature_target() -> Value {
    json!([{"slot": 0, "min": 1, "max": 1,
        "selector": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}}])
}
/// A land that earthbends a target land, can leave the battlefield, and gains its controller
/// life whenever a permanent becomes tapped.
fn bender(leave: &Value) -> Table {
    let mut kw = KeywordInstanceAST::new(AbilityBase::new("bend"), "EARTHBEND");
    kw.params =
        serde_json::from_value(json!({"n": 2, "objects": {"ref": "TARGET", "slot": 0}})).unwrap();
    let effect = fineprint_core::keywords::expand_action(&kw).unwrap();
    let free = json!([{"cost": "PAY_MANA", "mana": "{0}"}]);
    let land = card(
        "test.bender",
        "Land",
        &[],
        "",
        json!([
            {"kind": "ACTIVATED", "abilityId": "bend", "cost": free, "effect": effect,
                "targets": [{"slot": 0, "min": 1, "max": 1, "selector": of_type("Land")}]},
            {"kind": "ACTIVATED", "abilityId": "leave", "cost": free, "effect": [leave]},
        ]),
    );
    let watcher = card(
        "test.watcher",
        "Enchantment",
        &[],
        "{0}",
        json!([{"kind": "TRIGGERED", "abilityId": "tapped",
            "trigger": {"mode": "EVENT", "event": {"kind": "TAPPED"}},
            "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
                "amount": {"LITERAL": 1}}]}]),
    );
    Table::new(&[(land, 1), (watcher, 1)], 2, 0)
}

/// REQ-DSL-014, CR 701.66a, 400.7e, 603.2e. An earthbent land that dies or is exiled comes
/// back tapped, as a new object without the earthbending, and does not become tapped.
#[test]
fn earthbent_land_returns_tapped() {
    for leave in [
        json!({"op": "DESTROY", "objects": {"ref": "SELF"}}),
        json!({"op": "MOVE", "objects": {"ref": "SELF"}, "toZone": "EXILE"}),
    ] {
        let mut t = bender(&leave);
        t.act("test.watcher", None);
        t.act("test.bender", None);
        t.act("test.bender", Some("bend"));
        let bent = t.objects("battlefield", "test.bender").remove(0);
        t.act("test.bender", Some("leave"));
        let back = t.objects("battlefield", "test.bender");
        assert_eq!(back.len(), 1, "{leave}");
        assert_ne!(back[0]["objectId"], bent["objectId"]);
        assert_eq!(back[0]["status"]["tapped"], true, "{}", back[0]);
        assert!(!back[0].to_string().contains("+1/+1"), "{}", back[0]);
        assert_eq!(t.life(1), 20);
        // CR 603.7b. Both delayed triggers belonged to the first object.
        t.act("test.bender", Some("leave"));
        assert_eq!(t.count("battlefield", "test.bender"), 0);
    }
}

/// REQ-EVENT-002, CR 603.7c. An unrelated delayed trigger does not follow an object that
/// already changed zones.
#[test]
fn timed_delayed_move_does_not_follow_the_captured_object() {
    let delayed = json!([{"op": "CREATE_DELAYED_TRIGGER", "oneShot": true,
        "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": {"ref": "CONTROLLER"}},
        "captures": {"$it": {"ref": "TARGET", "slot": 0}},
        "effect": [{"op": "MOVE", "objects": {"ref": "BOUND", "var": "$it"}, "toZone": "HAND"}]}]);
    let wipe = json!([{"op": "DESTROY", "objects": of_type("Creature")}]);
    let mut t = Table::new(
        &[
            (card("test.bear", "Creature", &[], "{0}", json!([])), 1),
            (sorcery("test.later", creature_target(), delayed, &[]), 1),
            (sorcery("test.wipe", Value::Null, wipe, &[]), 1),
        ],
        2,
        0,
    );
    for name in ["test.bear", "test.later", "test.wipe"] {
        t.act(name, None);
    }
    t.accept = false;
    // The trigger resolves in the end step.
    let mut stacked = false;
    while t.view()["turnInfo"]["step"] != "CLEANUP" && t.view()["turnInfo"]["turnNumber"] == 1 {
        stacked |= t.view()["zones"]["stack"] != json!([]);
        t.step();
    }
    assert!(stacked);
    assert_eq!(t.count("graveyards", "test.bear"), 1);
}
