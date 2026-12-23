// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! HAUNT on instants and sorceries in live matches (REQ-DSL-014, CR 702.55).

#[path = "spec_api_hand_support.rs"]
mod hand;

use hand::*;
use serde_json::{Value, json};

fn token() -> Value {
    json!({"op": "CREATE_TOKEN", "count": {"LITERAL": 1},
        "inline": {"cardTypes": ["Creature"], "power": 2, "toughness": 2}})
}
fn creature_target() -> Value {
    json!([{"slot": 0, "min": 1, "max": 1,
        "selector": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}}])
}
fn haunt() -> Value {
    json!({"kind": "KEYWORD", "abilityId": "haunt", "keyword": "HAUNT"})
}

/// REQ-DSL-014, CR 702.55a, 608.2n. The last step of its resolution puts a sorcery with haunt
/// into the graveyard, and the trigger exiles it.
#[test]
fn resolved_sorcery_with_haunt_is_exiled() {
    let spell = sorcery("test.haunt", Value::Null, json!([token()]), &[haunt()]);
    let mut t = Table::new(&[(spell, 1)], 2, 0);
    t.act("test.haunt", None);
    assert_eq!(t.count("graveyards", "test.haunt"), 0);
    assert_eq!(t.count("exile", "test.haunt"), 1);
}

/// REQ-DSL-014, CR 702.55a, 608.2b, 701.6a. A sorcery with haunt that does not resolve, or
/// that is countered, stays in the graveyard.
#[test]
fn unresolved_sorcery_with_haunt_stays_in_the_graveyard() {
    let destroy = json!([{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]);
    let instant = |effect: Value, targets: Value| {
        let mut spell = json!({"kind": "SPELL", "abilityId": "run", "effect": effect});
        if !targets.is_null() {
            spell["targets"] = targets;
        }
        card("test.answer", "Instant", &[], "{0}", json!([spell]))
    };
    let counter = instant(
        json!([{"op": "COUNTER_SPELL", "objects": {"ref": "TARGET", "slot": 0}}]),
        json!([{"slot": 0, "min": 1, "max": 1, "selector": {"zones": ["STACK"]}}]),
    );
    let wipe = instant(
        json!([{"op": "DESTROY", "objects": {"zones": ["BATTLEFIELD"], "pred": "HAS_SUBTYPE",
            "value": {"name": "Beast"}}}]),
        Value::Null,
    );
    for answer in [counter, wipe] {
        let mut t = Table::new(
            &[
                (
                    card("test.beast", "Creature", &["Beast"], "{0}", json!([])),
                    1,
                ),
                (card("test.bear", "Creature", &[], "{0}", json!([])), 1),
                (
                    sorcery("test.haunt", creature_target(), destroy.clone(), &[haunt()]),
                    1,
                ),
                (answer, 1),
            ],
            2,
            0,
        );
        t.act("test.beast", None);
        t.act("test.bear", None);
        t.begin("test.haunt", None);
        t.act("test.answer", None);
        assert_eq!(t.count("battlefield", "test.bear"), 1);
        assert_eq!(t.count("graveyards", "test.haunt"), 1);
        assert_eq!(t.count("exile", "test.haunt"), 0);
    }
}
