// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-010, REQ-LAYER-002. A resolved rule effect that names the enchanted or equipped
//! object keeps to the one it named when it was applied (CR 608.2h), in live games.

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::choice::ChoicePayload;
use hand::*;
use serde_json::{Value, json};

/// Which creatures may attack after the Equipment on `test.a` resolved "`reference` can't attack
/// this turn" (unless `lock` is false) and then its ability `after`.
fn attackers(reference: &str, lock: bool, after: Option<&str>) -> Vec<String> {
    let haste = json!([{"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"}]);
    let named = |n: &str| {
        json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
            {"pred": "IS_CREATURE"}, {"pred": "HAS_SUBTYPE", "value": {"name": n}}]})
    };
    let ability = |id: &str, effect: Value| {
        json!({"kind": "ACTIVATED", "abilityId": id,
            "cost": [{"cost": "PAY_MANA", "mana": "{0}"}], "effect": [effect]})
    };
    let to = |n: &str| json!({"op": "ATTACH", "objects": {"ref": "SELF"}, "to": named(n)});
    let gear = json!([
        ability("to_a", to("Fish")),
        ability("to_b", to("Bird")),
        ability("gone", json!({"op": "DESTROY", "objects": {"ref": "SELF"}})),
        ability(
            "lock",
            json!({"op": "CREATE_CONTINUOUS_EFFECT",
            "duration": {"kind": "UNTIL_END_OF_TURN"}, "effects": [{"type": "RULE",
                "kind": "ATTACK_RESTRICTION", "attackers": {"ref": reference}}]})
        ),
    ]);
    let creatures = ["test.a", "test.b"];
    let mut t = Table::new(
        &[
            (
                card("test.a", "Creature", &["Fish"], "{0}", haste.clone()),
                1,
            ),
            (card("test.b", "Creature", &["Bird"], "{0}", haste), 1),
            (
                card("test.gear", "Artifact", &["Equipment"], "{0}", gear),
                1,
            ),
        ],
        2,
        0,
    );
    for n in ["test.a", "test.b", "test.gear"] {
        t.act(n, None);
    }
    let steps = [
        (!reference.is_empty()).then_some("to_a"),
        lock.then_some("lock"),
        after,
    ];
    for step in steps.into_iter().flatten() {
        t.act("test.gear", Some(step));
    }
    for _ in 0..40 {
        if let ChoicePayload::DeclareAttackers { attackers, .. } = t.request().payload {
            let legal: Vec<_> = attackers
                .iter()
                .map(|a| format!("OBJ_{}", a.0.get()))
                .collect();
            return creatures
                .into_iter()
                .filter(|n| {
                    let id = &t.objects("battlefield", n)[0]["objectId"];
                    legal.iter().any(|l| id == l)
                })
                .map(str::to_owned)
                .collect();
        }
        t.step();
    }
    panic!("no declaration of attackers");
}

#[test]
fn req_dsl_010_cr_608_2h_restriction_names_the_attached_object() {
    assert_eq!(attackers("EQUIPPED", false, None), ["test.a", "test.b"]);
    for reference in ["EQUIPPED", "ENCHANTED", "ATTACHED_TO"] {
        assert_eq!(attackers(reference, true, None), ["test.b"]);
    }
}

#[test]
fn req_dsl_010_cr_608_2h_restriction_stays_when_the_attachment_moves() {
    for reference in ["EQUIPPED", "ENCHANTED", "ATTACHED_TO"] {
        assert_eq!(attackers(reference, true, Some("to_b")), ["test.b"]);
    }
}

#[test]
fn req_dsl_010_cr_608_2h_restriction_stays_when_the_attachment_leaves() {
    assert_eq!(attackers("EQUIPPED", true, Some("gone")), ["test.b"]);
}
