// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A bestowed or mutating spell whose target is illegal enters as a creature, with the
//! replacements of its entry (REQ-CAST-002, REQ-EVENT-001; CR 608.3b, 614.12, 702.103e, 702.140b),
//! driven through the public API.

#[path = "spec_api_casting_leads_support.rs"]
mod support;
use serde_json::{Value, json};
use support::*;

fn cards() -> Vec<fineprint_dsl::card::CardDefinitionDSL> {
    let enters = |set: Value| {
        json!({"kind":"REPLACEMENT","abilityId":"r","match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":set}]})
    };
    let two = enters(json!({"counterKind":"+1/+1","counterCount":2}));
    let mut spirit = card(
        "test.spirit",
        "Creature",
        &[],
        "{2}",
        json!([
            keyword("be", "BESTOW", json!({"cost":[mana("{1}")]})),
            two.clone()
        ]),
    );
    spirit.faces[0].card_types = vec!["Enchantment".into(), "Creature".into()];
    let ooze = card(
        "test.ooze",
        "Creature",
        &["Ooze"],
        "{2}",
        json!([keyword("mu", "MUTATE", json!({"cost":[mana("{1}")]})), two]),
    );
    // "Creatures enter tapped."
    let law = card(
        "test.law",
        "Enchantment",
        &[],
        "{0}",
        json!([{"kind":"REPLACEMENT","abilityId":"law","functionsIn":["BATTLEFIELD"],
            "match":{"event":"ENTERS","affected":{"pred":"IS_CREATURE"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"tapped":true}}]}]),
    );
    vec![
        law,
        spirit.seal().unwrap(),
        ooze,
        card("test.bear", "Creature", &["Bear"], "{0}", json!([])),
        console(&[(
            "kill",
            json!([{"op":"DESTROY","objects":within("BATTLEFIELD",
            json!({"pred":"HAS_SUBTYPE","value":{"name":"Bear"}}))}]),
        )]),
    ]
}
/// The counters and the tapped status of `id` cast with `mode`, its target gone if `kill`.
fn run(id: &str, mode: &str, kill: bool) -> (Value, bool) {
    let mut t = game(cards());
    field(&mut t, "test.law");
    let bear = field(&mut t, "test.bear");
    let c = field(&mut t, CONSOLE);
    let it = in_hand(&mut t, id);
    pool(&mut t, units(2, &[]));
    cast(&mut t, it, mode);
    if mode != "NORMAL" {
        for _ in 0..5 {
            let q = t.request();
            if q.choice_type == fineprint_core::choice::ChoiceType::ChooseTargets {
                break;
            }
            submit(&mut t, reply(&q, true));
        }
        choose_targets(&mut t, &[bear]);
    }
    finish(&mut t);
    assert_eq!(stack(&t), 1);
    if kill {
        respond_with(&mut t, c, "kill");
        assert_eq!(t.count("battlefield", "test.bear"), 0);
    }
    settle(&mut t);
    let on = t.objects("battlefield", id);
    assert_eq!(on.len(), 1, "{}", t.view()["zones"]);
    (on[0]["counters"].clone(), on[0]["status"]["tapped"] == true)
}
#[test]
fn a_normal_cast_enters_with_its_counters() {
    assert_eq!(
        run("test.spirit", "NORMAL", false),
        (json!({"+1/+1":2}), true)
    );
    assert_eq!(
        run("test.ooze", "NORMAL", false),
        (json!({"+1/+1":2}), true)
    );
}
#[test]
fn a_bestowed_aura_enters_with_its_counters() {
    assert_eq!(
        run("test.spirit", "BESTOW", false),
        (json!({"+1/+1":2}), false)
    );
}
#[test]
fn a_bestowed_spell_without_a_legal_target_enters_with_its_counters() {
    assert_eq!(
        run("test.spirit", "BESTOW", true),
        (json!({"+1/+1":2}), true)
    );
}
#[test]
fn a_mutating_spell_without_a_legal_target_enters_with_its_counters() {
    assert_eq!(run("test.ooze", "MUTATE", true), (json!({"+1/+1":2}), true));
}
/// CR 702.140c. A merge is no entry.
#[test]
fn a_mutating_spell_with_a_legal_target_gives_no_counters() {
    let mut t = game(cards());
    let bear = field(&mut t, "test.bear");
    let it = in_hand(&mut t, "test.ooze");
    pool(&mut t, units(2, &[]));
    cast(&mut t, it, "MUTATE");
    for _ in 0..5 {
        let q = t.request();
        if q.choice_type == fineprint_core::choice::ChoiceType::ChooseTargets {
            break;
        }
        submit(&mut t, reply(&q, true));
    }
    choose_targets(&mut t, &[bear]);
    settle(&mut t);
    let v = t.view()["zones"]["battlefield"].clone();
    assert!(
        v.as_array()
            .unwrap()
            .iter()
            .all(|o| o["counters"] == json!({})),
        "{v}"
    );
}
