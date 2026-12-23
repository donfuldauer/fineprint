// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Targets of an Aura's own abilities (REQ-SUB-001).

#[path = "spec_api_hand_support.rs"]
mod hand;

use hand::*;
use serde_json::{Value, json};

fn enchant() -> Value {
    json!({"kind": "KEYWORD", "abilityId": "enchant", "keyword": "ENCHANT",
        "params": {"object": of_type("Creature")}})
}

/// REQ-SUB-001, CR 702.5a, 608.2b, 113.7a. Enchant restricts the Aura spell, not an ability
/// of the Aura, also when the Aura was sacrificed to pay for that ability.
#[test]
fn sacrificed_aura_ability_keeps_its_own_target() {
    let sacrifice = json!({"kind": "ACTIVATED", "abilityId": "sac",
        "cost": [{"cost": "SACRIFICE", "selector": {"ref": "SELF"}, "count": {"LITERAL": 1}}],
        "targets": [{"slot": 0, "min": 1, "max": 1, "selector": of_type("Artifact")}],
        "effect": [{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]});
    let mut t = Table::new(
        &[
            (card("test.bear", "Creature", &[], "{0}", json!([])), 1),
            (card("test.relic", "Artifact", &[], "{0}", json!([])), 1),
            (
                card(
                    "test.aura",
                    "Enchantment",
                    &["Aura"],
                    "{0}",
                    json!([enchant(), sacrifice]),
                ),
                1,
            ),
        ],
        2,
        0,
    );
    for name in ["test.bear", "test.relic", "test.aura"] {
        t.act(name, None);
        assert_eq!(t.count("battlefield", name), 1);
    }
    t.act("test.aura", Some("sac"));
    assert_eq!(t.count("graveyards", "test.aura"), 1);
    assert_eq!(t.count("graveyards", "test.relic"), 1);
    assert_eq!(t.count("battlefield", "test.bear"), 1);
}

/// REQ-SUB-001, CR 702.5a, 603.10a. A trigger of an Aura in the graveyard can target a player.
#[test]
fn departed_aura_trigger_targets_a_player() {
    let gone = json!({"kind": "TRIGGERED", "abilityId": "gone",
        "trigger": {"mode": "EVENT", "event": {"kind": "DIES", "subject": {"ref": "SELF"}}},
        "targets": [{"slot": 0, "min": 1, "max": 1, "selector": {"pred": "IS_PLAYER"}}],
        "effect": [{"op": "LOSE_LIFE", "player": {"ref": "TARGET", "slot": 0},
            "amount": {"LITERAL": 3}}]});
    let mut t = Table::new(
        &[
            (card("test.bear", "Creature", &[], "{0}", json!([])), 1),
            (
                card(
                    "test.aura",
                    "Enchantment",
                    &["Aura"],
                    "{0}",
                    json!([enchant(), gone]),
                ),
                1,
            ),
            (
                sorcery(
                    "test.wipe",
                    Value::Null,
                    json!([{"op": "DESTROY", "objects": of_type("Enchantment")}]),
                    &[],
                ),
                1,
            ),
        ],
        2,
        0,
    );
    for name in ["test.bear", "test.aura", "test.wipe"] {
        t.act(name, None);
    }
    assert_eq!(t.count("graveyards", "test.aura"), 1);
    assert_eq!(t.life(1) + t.life(2), 37);
}
