// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Last known information of a creature that died: that it entered this turn, and what was attached
//! to it (REQ-CORE-003, REQ-DSL-003, CR 608.2h, 700.9); and the controller of an ability on the stack
//! or countered by the same effect (CR 113.7a).
#[path = "spec_api_casting_leads_support.rs"]
mod support;
use serde_json::{Value, json};
use support::*;

fn pay() -> Value {
    json!([{"cost":"PAY_LIFE","amount":lit(1)}])
}
fn creatures(extra: Value) -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[has_type("Creature"), extra]})
}
fn died(p: Value) -> Value {
    json!([{"op":"GAIN_LIFE","player":you(),"amount":{"HISTORY":{"CREATURES_DIED_THIS_TURN":{"where":p}}}}])
}
fn destroy() -> Value {
    json!([{"op":"DESTROY","objects":creatures(json!({"pred":"IS_CREATURE"}))}])
}
fn play(t: &mut Table, id: &str) -> fineprint_base::ids::ObjectId {
    let c = in_hand(t, id);
    cast(t, c, "NORMAL");
    complete(t);
    found(t, "battlefield", id)
}
fn use_(t: &mut Table, c: fineprint_base::ids::ObjectId, id: &str) -> i64 {
    let before = t.life(1);
    activate(t, c, id);
    complete(t);
    t.life(1) - before + 1 // the 1 life paid
}

fn dies(late: bool, body: Vec<Value>, watcher: Vec<Value>, entered_history: bool) -> i64 {
    let fresh = json!({"pred":"ENTERED_THIS_TURN"});
    let mut t = game(vec![
        card("test.body", "Creature", &[], "{0}", json!(body)),
        card("test.watch", "Artifact", &[], "{0}", json!(watcher)),
        console(&[("kill", destroy()), ("fresh", died(fresh))]),
    ]);
    let c = play(&mut t, CONSOLE);
    play(&mut t, "test.watch");
    play(&mut t, "test.body");
    if late {
        until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
    }
    let k = use_(&mut t, c, "kill");
    if entered_history {
        use_(&mut t, c, "fresh")
    } else {
        k
    }
}
fn trig(subject: Value, bind: bool, iff: Value) -> Value {
    let mut v = json!({"kind":"TRIGGERED","abilityId":"w","trigger":{"mode":"EVENT","event":{"kind":"DIES","subject":subject}},
        "effect":[gain(5)]});
    if bind {
        v["trigger"]["event"]["bind"] = json!({"subject":"$it"});
    }
    if !iff.is_null() {
        v["interveningIf"] = iff;
    }
    v
}
#[test]
fn the_history_knows_that_a_dead_creature_entered_this_turn() {
    assert_eq!(dies(true, vec![], vec![], true), 0, "old creature");
    assert_eq!(dies(false, vec![], vec![], true), 1, "new creature");
}
#[test]
fn the_subject_of_a_dies_event_entered_this_turn() {
    let w = || {
        vec![trig(
            creatures(json!({"pred":"ENTERED_THIS_TURN"})),
            false,
            Value::Null,
        )]
    };
    assert_eq!(dies(true, vec![], w(), false), 0, "old creature");
    assert_eq!(dies(false, vec![], w(), false), 5, "new creature");
}
#[test]
fn a_creature_knows_that_it_entered_this_turn_as_it_dies() {
    let b = || vec![trig(itself(), false, json!({"pred":"ENTERED_THIS_TURN"}))];
    assert_eq!(dies(true, b(), vec![], false), 0, "old creature");
    assert_eq!(dies(false, b(), vec![], false), 5, "new creature");
}

fn dead_creature(which: &str, pred: Value) -> i64 {
    let att = |id: &str, sub: &str| {
        card(
            id,
            if sub == "Aura" {
                "Enchantment"
            } else {
                "Artifact"
            },
            &[sub],
            "{0}",
            json!([]),
        )
    };
    let mut t = game(vec![
        card("test.body", "Creature", &[], "{0}", json!([])),
        att("test.gear", "Equipment"),
        console(&[
            ("kill", destroy()),
            (
                "grow",
                json!([{"op":"PUT_COUNTERS","objects":creatures(json!({"pred":"IS_CREATURE"})),"kind":"+1/+1","count":lit(1)}]),
            ),
            (
                "attach",
                json!([{"op":"ATTACH","objects":within("BATTLEFIELD", json!({"pred":"HAS_SUBTYPE","value":{"name":"Equipment"}})),
                "to":creatures(json!({"pred":"IS_CREATURE"}))}]),
            ),
            (
                "scrap",
                json!([{"op":"MOVE","toZone":"EXILE",
                "objects":within("BATTLEFIELD", json!({"pred":"HAS_SUBTYPE","value":{"name":"Equipment"}}))}]),
            ),
            (
                "live",
                json!([{"op":"GAIN_LIFE","player":you(),"amount":{"COUNT":creatures(is("EQUIPPED"))}}]),
            ),
            ("ask", died(pred)),
        ]),
    ]);
    let c = play(&mut t, CONSOLE);
    play(&mut t, "test.body");
    if which.ends_with("gear") {
        play(&mut t, "test.gear");
        use_(&mut t, c, "attach");
        assert_eq!(use_(&mut t, c, "live"), 1, "attached while alive");
    }
    if which == "counter" {
        use_(&mut t, c, "grow");
    }
    use_(&mut t, c, "kill");
    if which == "lost gear" {
        use_(&mut t, c, "scrap");
    }
    assert!(find(&t, "graveyards", "test.body").is_some());
    let n = use_(&mut t, c, "ask");
    n
}
fn is(kind: &str) -> Value {
    json!({"pred":"HAS_DESIGNATION","kind":kind})
}
#[test]
fn a_dead_creature_had_counters() {
    assert_eq!(dead_creature("counter", is("HAS_COUNTERS")), 1);
}
#[test]
fn a_dead_creature_was_modified_by_a_counter() {
    assert_eq!(dead_creature("counter", is("MODIFIED")), 1);
}
#[test]
fn a_dead_creature_was_modified_by_an_equipment() {
    assert_eq!(dead_creature("gear", is("MODIFIED")), 1);
}
#[test]
fn a_dead_creature_was_equipped() {
    assert_eq!(dead_creature("gear", is("EQUIPPED")), 1);
}
#[test]
fn a_dead_creature_without_anything_was_not_modified() {
    assert_eq!(dead_creature("none", is("MODIFIED")), 0);
}

fn its_controller() -> Value {
    json!({"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":0}})
}
fn counter(kind: &str, counter: bool, first: bool) -> i64 {
    counter_as(kind, counter, first, its_controller())
}
fn counter_as(kind: &str, counter: bool, first: bool, who: Value) -> i64 {
    let lose = json!({"op":"LOSE_LIFE","player":who,"amount":lit(3)});
    let mut effect = vec![lose];
    if counter {
        let c = json!({"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0},"abilities":kind != "SPELL"});
        effect.insert(usize::from(first), c);
    }
    let mut slot = target(0, json!({"zones":["STACK"]}));
    slot["stackKind"] = json!(kind);
    let mut stop = activated("stop", pay(), json!(effect));
    stop["targets"] = json!([slot]);
    let mut t = game(vec![
        card("test.stop", "Artifact", &[], "{0}", json!([stop])),
        card("test.body", "Creature", &[], "{0}", json!([])),
        console(&[("noop", json!([gain(100)]))]),
    ]);
    let s = play(&mut t, "test.stop");
    let c = play(&mut t, CONSOLE);
    let b = in_hand(&mut t, "test.body");
    let mut before = t.life(1);
    if kind == "SPELL" {
        cast(&mut t, b, "NORMAL");
    } else {
        activate(&mut t, c, "noop");
        before -= 1;
    }
    finish(&mut t);
    assert_eq!(stack(&t), 1);
    activate(&mut t, s, "stop");
    finish(&mut t);
    settle(&mut t);
    before - 1 - t.life(1)
}
#[test]
fn the_controller_of_a_countered_spell() {
    assert_eq!(counter("SPELL", true, false), 3);
}
#[test]
fn the_controller_of_a_countered_ability() {
    assert_eq!(counter("ACTIVATED", true, false), 3);
}
#[test]
fn the_controller_of_an_ability_countered_later() {
    assert_eq!(counter("ACTIVATED", true, true), 3);
}
#[test]
fn the_controller_of_an_ability_on_the_stack() {
    assert_eq!(counter("ACTIVATED", false, false), 3 - 100);
}
#[test]
fn the_controller_of_the_countering_ability() {
    assert_eq!(counter_as("ACTIVATED", true, false, you()), 3);
}
/// What was attached counts as it was then, also after it left too.
#[test]
fn a_dead_creature_was_equipped_with_a_departed_equipment() {
    assert_eq!(dead_creature("lost gear", is("EQUIPPED")), 1);
    assert_eq!(dead_creature("lost gear", is("ENCHANTED")), 0);
}
