// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Dash and blitz give haste itself (REQ-DSL-014; CR 702.109a, 702.152a), and a chain that the
//! turn's history or an ability's number of resolutions will end is no mandatory loop
//! (REQ-LOOP-001; CR 104.4b, 603.4, 608.2c, 707.10b).
#[path = "spec_api_casting_leads_support.rs"]
mod support;
use fineprint_base::ids::ObjectId;
use fineprint_core::choice::ChoicePayload;
use serde_json::{Value, json};
use support::*;

const C: &str = "test.creature";
fn tapper() -> Value {
    activated("tapgain", json!([tap()]), json!([gain(3)]))
}
fn to_attack(t: &mut Table) -> Vec<ObjectId> {
    for _ in 0..200 {
        if let ChoicePayload::DeclareAttackers { attackers, .. } = t.request().payload {
            return attackers.into_iter().map(|a| a.0).collect();
        }
        let q = t.request();
        let a = if has_priority(t) {
            R::PassPriority
        } else {
            reply(&q, true)
        };
        submit(t, a);
    }
    panic!("no attack")
}
fn abilities(t: &Table, o: ObjectId) -> String {
    t.view()["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["objectId"] == format!("OBJ_{}", o.get()))
        .unwrap()["evaluatedCharacteristics"]
        .to_string()
}

fn quick(name: &str) -> (Table, ObjectId) {
    let k = if name == "HASTE" {
        keyword("k", name, Value::Null)
    } else {
        keyword("k", name, json!({"cost":[mana("{1}")]}))
    };
    let mut t = game(vec![card(
        C,
        "Creature",
        &["Elf"],
        "{0}",
        json!([k, tapper()]),
    )]);
    let c = in_hand(&mut t, C);
    pool(&mut t, units(1, &[]));
    cast(&mut t, c, if name == "HASTE" { "NORMAL" } else { name });
    complete(&mut t);
    let c = found(&t, "battlefield", C);
    (t, c)
}
#[test]
fn req_dsl_014_haste_lets_a_new_creature_use_a_tap_ability() {
    let (t, c) = quick("HASTE");
    assert!(ability_offered(&t, c, "tapgain"));
    assert!(abilities(&t, c).contains("HASTE\""));
}
fn check_haste(name: &str) {
    let (mut t, c) = quick(name);
    let offered = ability_offered(&t, c, "tapgain");
    let haste = abilities(&t, c).contains("HASTE\"");
    let attacks = to_attack(&mut t).contains(&c);
    assert_eq!(
        (offered, haste, attacks),
        (true, true, true),
        "{name}: (tap ability offered, has haste, may attack)"
    );
}
#[test]
fn req_dsl_014_a_dashed_creature_has_haste() {
    check_haste("DASH");
}
#[test]
fn req_dsl_014_a_blitzed_creature_has_haste() {
    check_haste("BLITZ");
}

fn on(id: &str, event: &str, effect: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":id,
        "trigger":{"mode":"EVENT","event":{"kind":event,"subject":you()}},"effect":effect})
}
fn lose() -> Value {
    json!({"op":"LOSE_LIFE","player":you(),"amount":lit(1)})
}
fn leave() -> Value {
    json!({"op":"MOVE","objects":itself(),"toZone":"EXILE"})
}
fn gained(n: i64) -> Value {
    at_least(
        json!({"HISTORY":{"LIFE_GAINED_THIS_TURN":{"player":you()}}}),
        "GE",
        n,
    )
}
fn at_least(lhs: Value, cmp: &str, n: i64) -> Value {
    json!({"pred":"COMPARE","cmp":cmp,"lhs":lhs,"rhs":lit(n)})
}
/// (drawn or over, engine still on the battlefield)
fn chain(abilities: Vec<Value>) -> (Option<String>, bool) {
    let mut t = game(vec![
        card("test.engine", "Artifact", &[], "{0}", json!(abilities)),
        console(&[("kick", json!([gain(1)]))]),
    ]);
    field(&mut t, "test.engine");
    let c = field(&mut t, CONSOLE);
    activate(&mut t, c, "kick");
    for _ in 0..400 {
        let q = t.request();
        if has_priority(&t) && stack(&t) == 0 {
            return (None, find(&t, "battlefield", "test.engine").is_some());
        }
        let a = if has_priority(&t) {
            R::PassPriority
        } else {
            reply(&q, true)
        };
        let r = submit(&mut t, a);
        if let Some(over) = r.game_over {
            return (Some(format!("{over:?}")), true);
        }
    }
    panic!("no end")
}
fn history_chain(n: i64, inside: bool) -> (Option<String>, bool) {
    let cond = gained(n);
    let mut stop = on("c", "LIFE_GAINED", json!([leave()]));
    if inside {
        stop["effect"] = json!([{"op":"IF","cond":cond,"then":[leave()]}]);
    } else {
        stop["interveningIf"] = cond;
    }
    chain(vec![
        on("a", "LIFE_GAINED", json!([lose()])),
        on("b", "LIFE_LOST", json!([gain(1)])),
        stop,
    ])
}
#[test]
fn req_loop_001_a_chain_that_a_low_history_threshold_ends_is_no_draw() {
    assert_eq!(history_chain(2, false), (None, false));
}
#[test]
fn req_loop_001_a_chain_that_a_history_threshold_ends_is_no_draw() {
    assert_eq!(history_chain(5, false), (None, false));
}
#[test]
fn req_loop_001_a_history_threshold_in_an_effect_counts() {
    assert_eq!(history_chain(5, true), (None, false));
}
/// "Whenever you lose life, gain 1. Then if you gained 5 or more this turn, exile this."
#[test]
fn req_loop_001_a_history_threshold_inside_the_chain_counts() {
    let cond = gained(5);
    let b = json!([gain(1), {"op":"IF","cond":cond,"then":[leave()]}]);
    assert_eq!(
        chain(vec![
            on("a", "LIFE_GAINED", json!([lose()])),
            on("b", "LIFE_LOST", b)
        ]),
        (None, false)
    );
}
fn resolution_chain(n: i64) -> (Option<String>, bool) {
    let nth = at_least(json!({"MEMORY":"ability.resolutionThisTurn.b"}), "EQ", n);
    chain(vec![
        on("a", "LIFE_GAINED", json!([lose()])),
        on(
            "b",
            "LIFE_LOST",
            json!([gain(1), {"op":"IF","cond":nth,"then":[leave()]}]),
        ),
    ])
}
#[test]
fn req_loop_001_a_chain_that_its_first_resolution_ends_is_no_draw() {
    assert_eq!(resolution_chain(1), (None, false));
}
#[test]
fn req_loop_001_a_chain_that_its_fourth_resolution_ends_is_no_draw() {
    assert_eq!(resolution_chain(4), (None, false));
}
