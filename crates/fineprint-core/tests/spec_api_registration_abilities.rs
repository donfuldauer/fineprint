// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Registration resolves every activated and triggered ability once, and refuses shapes that a match
//! would carry out wrongly without saying so (REQ-ING-007, REQ-ING-008, REQ-ING-010a, REQ-DSL-014;
//! issues #428, #473, #474, #475 and #485). Public API only; synthetic cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use support::*;

fn run(effect: Value) -> Value {
    activated("run", json!([tap()]), effect)
}
fn printed(kind: &str, ability: Value) -> CardDefinitionDSL {
    card(THING, kind, &[], "{0}", json!([ability]))
}
/// A spell with these own targets and modes.
fn modal(targets: Value, modes: Value) -> CardDefinitionDSL {
    let mut a = json!({"kind": "SPELL", "abilityId": "run", "effect": [], "modes": modes});
    if !targets.is_null() {
        a["targets"] = targets;
    }
    printed("Sorcery", a)
}
fn mode(id: &str, slot: Option<u32>) -> Value {
    let mut m = json!({"id": id, "effect": [gain(1)]});
    if let Some(slot) = slot {
        m["targets"] = json!([target(slot, creatures())]);
    }
    m
}

/// REQ-ING-007, REQ-ING-008, REQ-ING-010a (#428), CR 602.2, 603.3: an ability that can't resolve is
/// a fault on every kind of card, a land included.
#[test]
fn req_ing_007_008_010a_an_ability_that_cannot_resolve_is_refused() {
    let broken = json!([gains(unknown_token())]);
    for kind in ["Artifact", "Creature", "Enchantment", "Land"] {
        refused(&printed(kind, run(broken.clone())), &["run"]);
        refused(&printed(kind, enters(broken.clone())), &["enters"]);
        accepted(&printed(kind, run(json!([gain(1)]))));
        accepted(&printed(kind, enters(json!([gain(1)]))));
    }
}

/// REQ-ING-008 (#428): an ability in another zone is resolved too.
#[test]
fn req_ing_008_an_ability_of_another_zone_is_judged() {
    let from = |zone: &str, effect: Value| {
        let mut a = activated("run", json!([mana("{1}")]), effect);
        a["functionsIn"] = json!([zone]);
        printed("Creature", a)
    };
    for zone in ["HAND", "GRAVEYARD"] {
        refused(&from(zone, json!([gains(unknown_token())])), &["run"]);
        accepted(&from(zone, json!([gain(1)])));
    }
}

/// REQ-ING-008 (#428): a board without a legal target, a false condition, and a reference that only
/// a match can fill are no faults of the definition.
#[test]
fn req_ing_008_what_only_play_knows_is_no_fault() {
    let mut aimed = run(json!([{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]));
    aimed["targets"] = json!([target(0, both(&[has_type("Land"), has_type("Creature")]))]);
    let mut conditional = enters(json!([gain(1)]));
    conditional["interveningIf"] = always(false);
    let attached = run(
        json!([{"op": "PUT_COUNTERS", "kind": "charge", "count": lit(1),
        "objects": {"ref": "EQUIPPED"}}]),
    );
    let rows = [
        ("no target", aimed),
        ("condition", conditional),
        ("attached", attached),
    ];
    each_case(rows.map(|(n, a)| (n.to_owned(), a)), |a| {
        accepted(&thing(json!([a])));
    });
}

/// REQ-ING-007, REQ-ING-008 (#473), CR 601.2c, 603.3d: CHOOSE_MODE chooses on resolution, when no
/// target can be announced any more.
#[test]
fn req_ing_007_008_targets_of_a_mode_chosen_on_resolution() {
    let choose = |m: Value| {
        let i = json!({"op": "CHOOSE_MODE", "chooser": you(), "min": 1, "max": 1,
            "modes": [mode("plain", None), m]});
        [ritual(THING, json!([i])), thing(json!([run(json!([i]))]))]
    };
    for d in choose(mode("aimed", Some(0))) {
        refused(&d, &["CHOOSE_MODE: mode aimed has targets"]);
    }
    for d in choose(mode("other", None)) {
        accepted(&d);
    }
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-005 (#474), CR 601.2c: targets that are announced together need
/// slot numbers of their own.
#[test]
fn req_ing_007_008_dsl_005_shared_slot_numbers() {
    const SHARED: &str = "slot 0, so they can't be told apart";
    let set = |max: u32, second: u32| json!({"min": 1, "max": max, "modes": [mode("a", Some(0)), mode("b", Some(second))]});
    let own = |slot: u32| json!([target(slot, creatures())]);
    refused(&modal(Value::Null, set(2, 0)), &[SHARED]);
    refused(&modal(own(0), set(1, 1)), &[SHARED]);
    accepted(&modal(Value::Null, set(2, 1)));
    accepted(&modal(own(2), set(1, 1)));
    // Only one of them is ever chosen.
    accepted(&modal(Value::Null, set(1, 0)));

    let two = |second: u32| {
        let a = |id: &str, slot: u32| {
            json!({"kind": "SPELL", "abilityId": id, "targets": own(slot),
                "effect": [{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": slot}}]})
        };
        card(
            THING,
            "Sorcery",
            &[],
            "{0}",
            json!([a("a", 0), a("b", second)]),
        )
    };
    refused(&two(0), &["another spell ability", SHARED]);
    accepted(&two(1));
}

/// REQ-ING-007, REQ-ING-008, REQ-NFR-006, R12 (#475): the number of modes is bounded, and one above
/// the bound is refused before anything looks at every mode.
#[test]
fn req_ing_008_nfr_006_the_number_of_modes_is_bounded() {
    let with = |n: usize| {
        let modes: Vec<_> = (0..n).map(|i| mode(&format!("m{i}"), None)).collect();
        modal(Value::Null, json!({"min": 1, "max": 1, "modes": modes}))
    };
    accepted(&with(256));
    for n in [257, 20_000] {
        refused(
            &with(n),
            &[&format!("{n} modes are above the limit of 256")],
        );
    }
}

/// REQ-ING-007, REQ-ING-008 (#485): nothing watches the state of a delayed trigger.
#[test]
fn req_ing_007_008_a_delayed_state_trigger_is_refused() {
    let later = |trigger: Value| {
        let i = json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "trigger": trigger,
            "effect": [gain(1)]});
        [ritual(THING, json!([i])), thing(json!([run(json!([i]))]))]
    };
    for d in later(json!({"mode": "STATE", "state": always(true)})) {
        refused(&d, &["a delayed STATE trigger never triggers"]);
    }
    for d in later(json!({"mode": "PHASE_STEP", "step": "END", "whose": you()})) {
        accepted(&d);
    }
}
