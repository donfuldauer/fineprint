// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Two copies of one limited ability on a permanent are counted apart, whichever of the effects
//! that grant them ends (REQ-CAST-001, REQ-EVENT-002; CR 113.2c, 602.5c).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use hand::*;
use serde_json::{Value, json};

fn gain(n: i64) -> Value {
    json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": n}}])
}

/// A creature under `charms` enchantments that grant `ability` to creatures and can be
/// sacrificed.
fn table(ability: Value, charms: usize) -> Table {
    let charm = card(
        "test.charm",
        "Enchantment",
        &[],
        "{0}",
        json!([
            {"kind": "STATIC", "abilityId": "s", "effects": [{"type": "CHAR", "layer": "6",
                "affected": of_type("Creature"),
                "modification": {"op": "ADD_ABILITY", "ability": ability}}]},
            {"kind": "ACTIVATED", "abilityId": "sac",
                "cost": [{"cost": "SACRIFICE", "selector": {"ref": "SELF"},
                    "count": {"LITERAL": 1}}],
                "effect": [{"op": "LOSE_LIFE", "player": {"ref": "CONTROLLER"},
                    "amount": {"LITERAL": 0}}]}
        ]),
    );
    let bear = card("test.bear", "Creature", &[], "{0}", json!([]));
    let trinket = card("test.trinket", "Artifact", &[], "{0}", json!([]));
    let mut t = Table::new(&[(bear, 1), (charm, 2), (trinket, 3)], 2, 0);
    t.act("test.bear", None);
    for _ in 0..charms {
        t.act("test.charm", None);
    }
    t
}

fn activated() -> Table {
    table(
        json!({"kind": "ACTIVATED", "abilityId": "x", "limits": [{"perTurn": 1}],
        "cost": [{"cost": "PAY_LIFE", "amount": {"LITERAL": 1}}], "effect": gain(5)}),
        2,
    )
}

/// The offered copies of the granted ability.
fn offered(t: &Table) -> Vec<String> {
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority")
    };
    actions
        .iter()
        .filter_map(|a| match a {
            R::Activate { ability_id, .. } if ability_id.starts_with('x') => {
                Some(ability_id.clone())
            }
            _ => None,
        })
        .collect()
}

/// REQ-CAST-001, CR 113.2c, 602.5c: the copy of the older effect is used and that effect ends;
/// the other copy is still unused.
#[test]
fn req_cast_001_unused_copy_of_a_limited_ability_stays_usable() {
    let mut t = activated();
    assert_eq!(offered(&t).len(), 2);
    t.act("test.bear", Some("x"));
    assert_eq!(offered(&t).len(), 1);
    t.act("test.charm", Some("sac"));
    assert_eq!(offered(&t).len(), 1, "the unused copy is refused");
    let life = t.life(1);
    t.act("test.bear", Some("x"));
    assert_eq!(t.life(1), life + 4);
    assert_eq!(offered(&t), Vec::<String>::new());
}

/// REQ-CAST-001, CR 113.2c, 602.5c: the copy of the newer effect is used and the older effect
/// ends; no unused copy is left.
#[test]
fn req_cast_001_used_copy_of_a_limited_ability_stays_used() {
    let mut t = activated();
    let second = offered(&t).into_iter().find(|i| i != "x").unwrap();
    t.act("test.bear", Some(&second));
    assert_eq!(offered(&t), ["x"]);
    t.act("test.charm", Some("sac"));
    assert_eq!(offered(&t), Vec::<String>::new(), "the used copy is back");
}

/// REQ-EVENT-002, CR 113.2c: the copy of the older effect triggered this turn and that effect
/// ends; the copy of the newer effect has not triggered yet.
#[test]
fn req_event_002_copies_of_a_limited_trigger_are_counted_apart() {
    let trigger = json!({"kind": "TRIGGERED", "abilityId": "t", "limit": {"perTurn": 1},
        "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS", "subject": of_type("Artifact")}},
        "effect": gain(5)});
    let mut t = table(trigger, 1);
    let life = t.life(1);
    t.act("test.trinket", None);
    assert_eq!(t.life(1), life + 5, "the first copy");
    t.act("test.charm", None);
    t.act("test.charm", Some("sac"));
    t.act("test.trinket", None);
    assert_eq!(t.life(1), life + 10, "the second copy");
    t.act("test.trinket", None);
    assert_eq!(t.life(1), life + 10, "each copy triggers once");
}
