// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Registration also resolves abilities that name an event, X, memory, an attached object, a variable
//! or a native effect, mana abilities, and abilities that function on the stack (REQ-ING-007,
//! REQ-ING-008, REQ-ING-010a; issue #428; CR 602.2, 603.3). Public API only; synthetic cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use support::*;

fn run(effect: Value) -> Value {
    activated("run", json!([tap()]), effect)
}
fn bound(var: &str) -> Value {
    json!({"ref": "BOUND", "var": var})
}
/// "Whenever a creature an opponent controls dies, `effect`."
fn dies(effect: Value) -> Value {
    let foe = json!({"pred": "CONTROLLED_BY", "player": foes()});
    triggered(
        "dies",
        json!({"kind": "DIES", "subject": both(&[json!({"pred": "IS_CREATURE"}), foe]),
            "bind": {"object": "$dead"}}),
        effect,
    )
}
fn on_stack(mut ability: Value) -> Value {
    ability["functionsIn"] = json!(["STACK"]);
    ability
}
/// A name, what makes an ability of instructions, and a sound instruction.
type Judged<'a> = (&'a str, fn(Value) -> Value, Value);

/// Each case with a sound first instruction, and with a broken one after it.
fn judged_with(cases: Vec<Judged<'_>>) {
    let all = cases
        .into_iter()
        .map(|(name, ability, sound)| (name.to_owned(), (ability, sound)));
    each_case(all, |(ability, sound)| {
        accepted(&thing(json!([ability(json!([sound.clone()]))])));
        let broken = json!([sound, gains(unknown_token())]);
        let ability = ability(broken);
        let id = ability["abilityId"].as_str().unwrap().to_owned();
        refused(&thing(json!([ability])), &[&id]);
    });
}

/// REQ-ING-007, REQ-ING-008, REQ-ING-010a (#428): what the trial sets up hides no error of the
/// definition, and is no fault itself.
#[test]
fn req_ing_007_008_010a_abilities_that_read_the_match_are_judged() {
    let power = json!({"ATTR": {"ref": "BOUND", "var": "$dead", "attr": "POWER"}});
    let counters =
        |to: Value| json!({"op": "PUT_COUNTERS", "kind": "charge", "count": lit(1), "objects": to});
    let heal = json!({"op": "NATIVE_EFFECT", "id": "native.damage.remove_all", "version": 1,
        "params": {"objects": itself()}});
    judged_with(vec![
        ("event object", dies, gains(power)),
        ("X", run, gains(json!("X"))),
        ("memory", run, gains(json!({"MEMORY": "test.count"}))),
        ("equipped", run, counters(json!({"ref": "EQUIPPED"}))),
        ("enchanted", run, counters(json!({"ref": "ENCHANTED"}))),
        ("native effect", run, heal),
    ]);
}

/// REQ-ING-008, REQ-ING-010a (#428): abilities that function on the stack and mana abilities.
#[test]
fn req_ing_008_010a_stack_and_mana_abilities_are_judged() {
    let cast = |effect: Value| {
        on_stack(triggered(
            "cast",
            json!({"kind": "CAST", "subject": itself()}),
            effect,
        ))
    };
    accepted(&bear(THING, json!([cast(json!([gain(1)]))])));
    refused(
        &bear(THING, json!([cast(json!([gains(unknown_token())]))])),
        &["cast"],
    );
    // "{T}: Add {C} for each of these."
    let mana = |each: Value| {
        let add = json!({"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
            "params": {"mana": "{C}"}});
        let mut a = run(json!([{"op": "REPEAT", "times": each, "body": [add]}]));
        a["isManaAbility"] = json!(true);
        a
    };
    accepted(&thing(json!([mana(json!({"COUNT": creatures()}))])));
    refused(&thing(json!([mana(unknown_token())])), &["run"]);
}

/// REQ-ING-008 (#428): a variable that neither the ability nor the engine binds is an error of the
/// definition. One that the event binds isn't, nor one that the engine gives.
#[test]
fn req_ing_008_an_unbound_variable_is_a_fault() {
    let lose = |var: &str| json!([{"op": "TAP_OR_UNTAP", "objects": bound(var), "action": "TAP"}]);
    refused(&thing(json!([run(lose("$nothing"))])), &["run", "$nothing"]);
    refused(
        &thing(json!([dies(lose("$nothing"))])),
        &["dies", "$nothing"],
    );
    accepted(&thing(json!([dies(lose("$dead"))])));
    accepted(&thing(json!([dies(lose("$triggerSubject"))])));
}

/// REQ-ING-008 (#428), CR 608.2h: the payment stores the qualities of the object that a cost takes.
/// The trial pays nothing, so reading them is no fault, unless no cost takes such an object.
#[test]
fn req_ing_008_qualities_of_a_paid_object_are_judged_by_the_costs() {
    let reads = |costs: Value, key: &str| {
        thing(json!([activated(
            "run",
            costs,
            json!([gains(json!({"MEMORY": key}))])
        )]))
    };
    let offer = json!([tap(), {"cost": "SACRIFICE", "selector": creatures(), "count": lit(1)}]);
    accepted(&reads(offer.clone(), "cost.object.sacrificed.power"));
    refused(&reads(offer, "cost.object.discarded.power"), &["run"]);
    refused(
        &reads(json!([tap()]), "cost.object.sacrificed.power"),
        &["run"],
    );
}
