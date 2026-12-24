// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The registration smoke test finds targets for permanents of any type and for selectors that
//! use X (REQ-ING-010a, REQ-CAST-001; CR 107.3a, 107.3b, 601.2b, 601.2c, 608.2b). Synthetic
//! cards only.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

/// A sorcery with this mana cost and one target.
fn aimed(cost: &str, selector: Value) -> CardDefinitionDSL {
    let effect = json!([gain(1)]);
    let spell = json!([{"kind": "SPELL", "abilityId": "run", "targets": [target(0, selector)],
        "effect": effect}]);
    card("test.aimed", "Sorcery", &[], cost, spell)
}
fn is_creature() -> Value {
    json!({"pred": "IS_CREATURE"})
}
fn accepted(d: CardDefinitionDSL, what: &str) {
    assert_eq!(registered(d), (true, vec![]), "{what}");
}
fn refused(d: CardDefinitionDSL, what: &str) {
    let (ok, faults) = registered(d);
    assert!(!ok && !faults.is_empty(), "{what}: {ok} {faults:?}");
}

/// REQ-ING-010a, CR 601.2c: control. IS_CREATURE alone is accepted in both zones.
#[test]
fn req_ing_010a_is_creature_alone_registers() {
    for zone in ["BATTLEFIELD", "STACK"] {
        accepted(aimed("{0}", within(zone, is_creature())), zone);
    }
}

/// REQ-ING-010a, CR 601.2c: HAS_CARD_TYPE Creature is the same requirement as IS_CREATURE, for
/// permanents.
#[test]
fn req_ing_010a_creature_type_on_the_battlefield() {
    let s = within("BATTLEFIELD", has_type("Creature"));
    accepted(aimed("{0}", s), "alone");
}

/// REQ-ING-010a, CR 601.2c: the same for spells on the stack.
#[test]
fn req_ing_010a_creature_type_on_the_stack() {
    accepted(
        aimed("{0}", within("STACK", has_type("Creature"))),
        "a spell",
    );
}

/// REQ-ING-010a, CR 601.2c: both spellings are recognised inside AND, in either position, on the
/// battlefield and on the stack.
#[test]
fn req_ing_010a_creature_inside_and() {
    for zone in ["BATTLEFIELD", "STACK"] {
        for spelled in [has_type("Creature"), is_creature()] {
            let any = json!({"op": "NOT", "condition": has_type("Land")});
            for order in [
                [spelled.clone(), any.clone()],
                [any.clone(), spelled.clone()],
            ] {
                accepted(
                    aimed("{0}", within(zone, both(&order))),
                    &format!("{zone} {order:?}"),
                );
            }
        }
    }
}

/// REQ-ING-010a, CR 601.2c: a creature with a power comparison against a literal number.
#[test]
fn req_ing_010a_creature_with_a_literal_power_comparison() {
    for spelled in [is_creature(), has_type("Creature")] {
        for order in [
            [spelled.clone(), power("LE", lit(3))],
            [power("LE", lit(3)), spelled.clone()],
        ] {
            accepted(
                aimed("{0}", within("BATTLEFIELD", both(&order))),
                &format!("{order:?}"),
            );
        }
    }
}

/// REQ-ING-010a, CR 601.2c: every other permanent type a target may need has a helper.
#[test]
fn req_ing_010a_other_permanent_types() {
    let failures: Vec<_> = ["Artifact", "Enchantment", "Luminary", "Battle", "Land"]
        .into_iter()
        .flat_map(|kind| {
            let mine = json!({"op": "NOT", "condition": has_type("Creature")});
            [
                (kind, within("BATTLEFIELD", has_type(kind))),
                (kind, within("BATTLEFIELD", both(&[has_type(kind), mine]))),
            ]
        })
        .map(|(kind, s)| (kind, registered(aimed("{0}", s))))
        .filter(|(_, r)| *r != (true, vec![]))
        .collect();
    assert!(failures.is_empty(), "{failures:?}");
}

/// REQ-ING-010a, CR 305.9: a selector nothing can satisfy is still rejected: a contradiction, and
/// "counter target land spell", because a land is never a spell.
#[test]
fn req_ing_010a_unsupported_selectors_stay_rejected() {
    let never = json!({"op": "NOT", "condition": is_creature()});
    refused(
        aimed("{0}", within("BATTLEFIELD", both(&[is_creature(), never]))),
        "a contradiction",
    );
    let counter = |predicate: Value| {
        let spell = json!([{"kind": "SPELL", "abilityId": "run",
            "targets": [target(0, within("STACK", predicate))],
            "effect": [{"op": "COUNTER_SPELL", "objects": {"ref": "TARGET", "slot": 0}}]}]);
        card("test.counter", "Instant", &[], "{0}", spell)
    };
    accepted(counter(is_creature()), "control: a creature spell");
    refused(counter(has_type("Land")), "HAS_CARD_TYPE Land");
    refused(counter(json!({"pred": "IS_LAND"})), "IS_LAND");
}

/// REQ-ING-010a, REQ-CAST-001, CR 107.3a, 601.2b, 601.2c: "power X or less" registers for a
/// spell, for both spellings of a creature.
#[test]
fn req_ing_010a_power_x_or_less_registers_for_a_spell() {
    for spelled in [is_creature(), has_type("Creature")] {
        let s = within("BATTLEFIELD", both(&[spelled, power("LE", json!("X"))]));
        accepted(aimed("{X}", s.clone()), &s.to_string());
    }
}

/// REQ-ING-010a, REQ-CAST-001, CR 107.3a, 107.3k, 602.2b: the same for an activated ability.
#[test]
fn req_ing_010a_power_x_or_less_registers_for_an_ability() {
    let s = within(
        "BATTLEFIELD",
        both(&[is_creature(), power("LE", json!("X"))]),
    );
    let mut go = activated("go", json!([mana("{X}")]), json!([gain(1)]));
    go["targets"] = json!([target(0, s)]);
    accepted(
        card("test.device", "Artifact", &[], "{0}", json!([go])),
        "an ability",
    );
}

/// REQ-ING-010a, REQ-CAST-001, CR 107.3a, 608.2b: X = 1 is tried first, then X = 0, and the
/// candidates, the proposal and the resolution use the same X. No other X is tried.
#[test]
fn req_ing_010a_x_is_one_and_then_zero() {
    let only = |n: i64| {
        let equal = json!({"pred": "COMPARE", "cmp": "EQ", "lhs": "X", "rhs": lit(n)});
        aimed("{X}", within("BATTLEFIELD", both(&[is_creature(), equal])))
    };
    accepted(only(1), "only X = 1 has a target");
    accepted(only(0), "only X = 0 has a target");
    refused(only(7), "neither has a target");
}
