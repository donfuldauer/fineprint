// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The support report on definitions that have or grant a keyword the engine cannot play
//! (REQ-DSL-014, REQ-ING-016; CR 702.65, 702.193, 702.178, 702.186).

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use serde_json::{Value, json};

#[path = "spec_api_hand_support.rs"]
mod hand;

use hand::*;

/// The keywords the engine cannot play: id, inline token spelling.
const UNPLAYABLE: [(&str, &str); 1] = [("POWER_UP", "power up")];
/// The keywords that grant an ability under a condition: id, inline token spelling.
const CONDITIONAL: [(&str, &str); 2] = [("MAX_SPEED", "max speed"), ("INFINITY", "infinity")];
/// A comparable keyword that is supported.
const CONTROL: (&str, &str) = ("FLYING", "flying");

fn free() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{0}"})
}
fn gain() -> Value {
    json!({"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 1}})
}
fn params(id: &str) -> Value {
    match id {
        "AURA_SWAP" | "POWER_UP" => json!({"cost": free()}),
        "MAX_SPEED" | "INFINITY" => json!({"ability": {"kind": "ACTIVATED", "abilityId": "in",
            "cost": [free()], "effect": [gain()]}}),
        _ => Value::Null,
    }
}
/// The keyword instance `id` as an ability.
fn instance(id: &str) -> Value {
    let mut k = json!({"kind": "KEYWORD", "abilityId": "kw", "keyword": id});
    let p = params(id);
    if !p.is_null() {
        k["params"] = p;
    }
    k
}
fn add_keyword(id: &str) -> Value {
    let mut m = json!({"op": "ADD_KEYWORD", "keyword": id});
    let p = params(id);
    if !p.is_null() {
        m["params"] = p;
    }
    m
}
fn add_ability(id: &str) -> Value {
    json!({"op": "ADD_ABILITY", "ability": instance(id)})
}
fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
fn change(modification: Value) -> Value {
    json!({"type": "CHAR", "layer": "6", "affected": creatures(), "modification": modification})
}
fn static_grant(modification: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": "s", "effects": [change(modification)]})
}
fn until_end_of_turn(modification: Value) -> Value {
    json!({"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [change(modification)]})
}
fn token(spelling: &str) -> Value {
    json!({"op": "CREATE_TOKEN", "count": {"LITERAL": 1}, "inline":
        {"cardTypes": ["Creature"], "power": 1, "toughness": 1, "abilities": [spelling]}})
}
fn creature(abilities: Value) -> CardDefinitionDSL {
    card("test.subject", "Creature", &[], "{0}", abilities)
}
fn spell(effect: Value) -> CardDefinitionDSL {
    sorcery("test.subject", Value::Null, json!([effect]), &[])
}

/// The status of `d` once registered and the faults reported for it.
fn registered(d: CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let id = d.card_def_id.clone();
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![d]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let entries: Vec<_> = engine
        .get_card_support_report()
        .into_iter()
        .filter(|e| e.card_def_id == id)
        .collect();
    let faults = entries.iter().flat_map(|e| e.faults.clone()).collect();
    let status = entries.first().map_or_else(
        || engine.card_definition(&id).unwrap().support_status,
        |e| e.status,
    );
    (status, faults)
}

/// `shape` is supported with the control keyword and UNSUPPORTED, with a fault, with each
/// unplayable one.
fn check(shape: impl Fn(&str, &str) -> CardDefinitionDSL) {
    let (status, faults) = registered(shape(CONTROL.0, CONTROL.1));
    assert!(
        status != SupportStatus::Unsupported && faults.is_empty(),
        "control: {status:?} {faults:?}"
    );
    let missed: Vec<String> = UNPLAYABLE
        .iter()
        .filter_map(|(id, spelling)| {
            let (status, faults) = registered(shape(id, spelling));
            (status != SupportStatus::Unsupported || faults.is_empty())
                .then(|| format!("{id}: {status:?} {faults:?}"))
        })
        .collect();
    assert!(missed.is_empty(), "not reported: {missed:#?}");
}

/// REQ-ING-016, CR 702.65a. The paid exchange has an executable
/// expansion whether printed or granted.
#[test]
fn req_ing_016_aura_swap_instances_are_playable() {
    for ability in [
        instance("AURA_SWAP"),
        static_grant(add_keyword("AURA_SWAP")),
        static_grant(add_ability("AURA_SWAP")),
    ] {
        let (status, faults) = registered(creature(json!([ability])));
        assert_ne!(status, SupportStatus::Unsupported, "{faults:?}");
        assert!(faults.is_empty(), "{faults:?}");
    }
}

/// REQ-DSL-014, REQ-ING-016, CR 702.178a, 702.186b (#386). The keywords that grant an ability while
/// a condition is true are playable, printed or granted. A phrase of an inline token can't say
/// which ability, and an ability that is granted where the condition can't be followed is
/// UNSUPPORTED.
#[test]
fn req_ing_016_conditional_keywords_are_playable_with_their_ability() {
    for (id, spelling) in CONDITIONAL {
        for ability in [
            instance(id),
            static_grant(add_keyword(id)),
            static_grant(add_ability(id)),
        ] {
            let (status, faults) = registered(creature(json!([ability])));
            assert_ne!(status, SupportStatus::Unsupported, "{ability}: {faults:?}");
            assert!(faults.is_empty(), "{ability}: {faults:?}");
        }
        let solved = json!({"kind": "KEYWORD", "abilityId": "kw", "keyword": "SOLVED",
            "params": {"ability": instance(id)}});
        let mut in_hand = instance(id);
        in_hand["params"]["ability"]["functionsIn"] = json!(["HAND"]);
        let mut nowhere = instance(id);
        nowhere.as_object_mut().unwrap().remove("params");
        for d in [
            spell(token(spelling)),
            creature(json!([solved])),
            creature(json!([in_hand])),
            creature(json!([static_grant(
                json!({"op": "ADD_KEYWORD", "keyword": id})
            )])),
            creature(json!([nowhere])),
        ] {
            let (status, faults) = registered(d);
            assert_eq!(status, SupportStatus::Unsupported, "{id}: {faults:?}");
            assert!(faults[0].contains(id), "{id}: {faults:?}");
        }
    }
}

/// REQ-DSL-014, REQ-ING-016; CR 702.178a, 702.186a, 702.193a: a printed keyword.
#[test]
fn req_ing_016_printed_keyword() {
    check(|id, _| creature(json!([instance(id)])));
}

/// REQ-DSL-014, REQ-ING-016; CR 702.186b: the keyword inside another keyword's
/// parameters, one and two levels deep.
#[test]
fn req_ing_016_keyword_nested_in_parameters() {
    let solved = |a: Value| {
        json!({"kind": "KEYWORD", "abilityId": "kw", "keyword": "SOLVED",
            "params": {"ability": a}})
    };
    check(|id, _| creature(json!([solved(instance(id))])));
    check(|id, _| creature(json!([solved(solved(instance(id)))])));
    check(|id, _| creature(json!([solved(static_grant(add_keyword(id)))])));
}

/// REQ-DSL-014, REQ-ING-016; CR 702.178a, 702.193a: a static ability grants the keyword.
#[test]
fn req_ing_016_static_grant_of_keyword() {
    check(|id, _| creature(json!([static_grant(add_keyword(id))])));
}

/// REQ-DSL-014, REQ-ING-016; CR 702.178a, 702.193a: a static ability grants the ability.
#[test]
fn req_ing_016_static_grant_of_ability() {
    check(|id, _| creature(json!([static_grant(add_ability(id))])));
}

/// REQ-DSL-014, REQ-ING-016; CR 611.2: a resolving spell or ability grants it.
#[test]
fn req_ing_016_resolved_continuous_effect() {
    check(|id, _| spell(until_end_of_turn(add_keyword(id))));
    check(|id, _| spell(until_end_of_turn(add_ability(id))));
    check(|id, _| {
        creature(
            json!([{"kind": "ACTIVATED", "abilityId": "a", "cost": [free()],
            "effect": [until_end_of_turn(add_keyword(id))]}]),
        )
    });
}

/// REQ-DSL-014, REQ-ING-016; CR 111.4: an inline token has the keyword.
#[test]
fn req_ing_016_inline_token_ability() {
    check(|_, spelling| spell(token(spelling)));
}

/// REQ-DSL-014, REQ-ING-016; CR 603.7, 603.12: delayed and reflexive triggers.
#[test]
fn req_ing_016_delayed_and_reflexive_triggers() {
    let later = |effect: Value| {
        json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true,
            "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": {"ref": "CONTROLLER"}},
            "effect": [effect]})
    };
    check(|id, _| spell(later(until_end_of_turn(add_keyword(id)))));
    check(|_, spelling| spell(later(token(spelling))));
    check(|id, _| {
        spell(json!({"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [gain()],
            "effect": [until_end_of_turn(add_ability(id))]}))
    });
    check(|id, _| {
        spell(json!({"op": "REFLEXIVE_TRIGGER",
            "ifActionTaken": [until_end_of_turn(add_keyword(id))], "effect": [gain()]}))
    });
}

/// REQ-DSL-014, REQ-ING-016; CR 700.2: a mode of a modal spell or of a resolving choice.
#[test]
fn req_ing_016_mode() {
    let modes =
        |effect: Value| json!([{"id": "a", "effect": [gain()]}, {"id": "b", "effect": [effect]}]);
    check(|id, _| {
        spell(
            json!({"op": "CHOOSE_MODE", "chooser": {"ref": "CONTROLLER"}, "min": 1, "max": 1,
            "modes": modes(until_end_of_turn(add_keyword(id)))}),
        )
    });
    check(|id, _| {
        let spell = json!({"kind": "SPELL", "abilityId": "run", "effect": [],
            "modes": {"min": 1, "max": 1, "modes": modes(until_end_of_turn(add_ability(id)))}});
        card("test.subject", "Sorcery", &[], "{0}", json!([spell]))
    });
}

/// Cards that only ask whether an object has the keyword `id`.
fn askers(id: &str) -> Vec<(&'static str, CardDefinitionDSL)> {
    let with = json!({"zones": ["BATTLEFIELD"], "pred": "HAS_KEYWORD", "keyword": id});
    let boost = json!({"type": "CHAR", "layer": "7c", "affected": with,
        "modification": {"op": "MODIFY_PT", "power": 1, "toughness": 1}});
    vec![
        (
            "static",
            creature(json!([{"kind": "STATIC", "abilityId": "s", "effects": [boost]}])),
        ),
        (
            "trigger",
            creature(
                json!([{"kind": "TRIGGERED", "abilityId": "t", "effect": [gain()],
                "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS",
                    "subject": {"pred": "HAS_KEYWORD", "keyword": id}}}}]),
            ),
        ),
        ("effect", spell(json!({"op": "DESTROY", "objects": with}))),
    ]
}

/// REQ-DSL-014, REQ-ING-016; CR 702.178a: asking whether an object has the keyword is not
/// having or granting it. The control keyword shows which of these shapes the engine plays.
#[test]
fn req_ing_016_has_keyword_predicate_is_not_a_grant() {
    let playable: Vec<&str> = askers(CONTROL.0)
        .into_iter()
        .filter_map(|(shape, d)| {
            let (status, faults) = registered(d);
            (status != SupportStatus::Unsupported && faults.is_empty()).then_some(shape)
        })
        .collect();
    assert!(!playable.is_empty(), "control: no shape is supported");
    for (id, _) in UNPLAYABLE.into_iter().chain(CONDITIONAL) {
        for (shape, d) in askers(id) {
            if playable.contains(&shape) {
                let (status, faults) = registered(d);
                assert!(
                    status != SupportStatus::Unsupported && faults.is_empty(),
                    "{id} in a {shape}: {status:?} {faults:?}"
                );
            }
        }
    }
}
