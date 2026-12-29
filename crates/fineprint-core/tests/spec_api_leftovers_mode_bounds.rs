// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! "Choose one. If ..., choose ... instead": the bounds of a triggered ability are settled as it is
//! put onto the stack, and a printed additional cost buys the second mode of a spell (REQ-DSL-005,
//! REQ-DSL-014, REQ-CAST-002; CR 601.2b, 603.3c, 700.2b). Public match API only; synthetic cards
//! only.

#[path = "spec_api_registration_support.rs"]
mod support;

use fineprint_core::choice::{ChoicePayload, PendingChoiceRequest};
use support::*;

const CARD: &str = "test.subject";

fn two_modes(when: Value, min: u32) -> Value {
    json!({"min": 1, "max": 1, "conditional": {"when": when, "min": min, "max": 2},
        "modes": [{"id": "small", "effect": [gain(1)]}, {"id": "large", "effect": [gain(10)]}]})
}
/// The most modes that `q` allows, and the answer that takes that many.
fn all_modes(q: &PendingChoiceRequest) -> Option<(u32, R)> {
    let ChoicePayload::ChooseModes { labels, .. } = &q.payload else {
        return None;
    };
    assert_eq!(labels.len(), 2);
    let max = u32::try_from(q.max).unwrap();
    Some((
        max,
        R::SelectModes {
            modes: (0..max).collect(),
        },
    ))
}
fn life(t: &Table) -> i64 {
    t.view()["players"][0]["life"].as_i64().unwrap()
}

/// REQ-DSL-005, REQ-DSL-014, CR 603.3c, 700.2b: the condition is read when the trigger is put onto
/// the stack: with an artifact one or both modes, without it exactly one.
#[test]
fn req_dsl_005_a_trigger_settles_its_mode_bounds_on_placement() {
    let when = json!({"pred": "CONTROLS",
        "selector": within("BATTLEFIELD", has_type("Artifact"))});
    let trigger = json!({"kind": "TRIGGERED", "abilityId": "enter", "effect": [],
        "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS", "subject": {"ref": "SELF"}}},
        "modes": two_modes(when, 1)});
    let subject = card(CARD, "Creature", &[], "{0}", json!([trigger]));
    accepted(&subject);
    for (helped, most, gained) in [(false, 1, 1), (true, 2, 11)] {
        let mut t = game(vec![
            subject.clone(),
            card(THING, "Artifact", &[], "{0}", json!([])),
        ]);
        if helped {
            field(&mut t, THING);
        }
        let id = in_hand(&mut t, CARD);
        let before = life(&t);
        cast(&mut t, id, "NORMAL");
        let mut asked = 0;
        for _ in 0..40 {
            let q = t.request();
            if let Some((max, answer)) = all_modes(&q) {
                assert_eq!((q.min, max), (1, most), "helped: {helped}");
                asked += 1;
                submit(&mut t, answer);
            } else if !has_priority(&t) {
                submit(&mut t, reply(&q, true));
            } else if stack(&t) == 0 {
                break;
            } else {
                submit(&mut t, R::PassPriority);
            }
        }
        assert_eq!((asked, life(&t)), (1, before + gained), "helped: {helped}");
    }
}

/// REQ-CAST-002, REQ-DSL-014, CR 601.2b: the cost is announced together with both modes; without it
/// only one mode can be chosen and nothing is discarded.
#[test]
fn req_cast_002_a_printed_cost_buys_both_modes() {
    let paid = json!({"pred": "COMPARE", "cmp": "GE",
        "lhs": {"MEMORY": "costPaid.printed"}, "rhs": lit(1)});
    let set = two_modes(paid, 2);
    let subject = card(
        CARD,
        "Sorcery",
        &[],
        "{0}",
        json!([
            {"kind": "STATIC", "abilityId": "cost", "functionsIn": ["STACK"], "effects": [{
                "type": "RULE", "kind": "ADDITIONAL_COST_REQUIRE", "costInstance": "printed",
                "keyword": "ADDITIONAL.cost", "optional": true,
                "cost": [{"cost": "DISCARD", "selector": {"zones": ["HAND"]}, "count": lit(1)}]}]},
            {"kind": "SPELL", "abilityId": "spell", "effect": [], "modes": set}
        ]),
    );
    accepted(&subject);
    for (paying, gained) in [(false, 1), (true, 11)] {
        let mut t = game(vec![subject.clone()]);
        let id = in_hand(&mut t, CARD);
        let cards = |t: &Table| t.view()["players"][0]["handCount"].as_i64().unwrap();
        let (hand, before) = (cards(&t), life(&t));
        cast(&mut t, id, "NORMAL");
        let q = t.request();
        let ChoicePayload::ChooseCostsAndX {
            additional_costs, ..
        } = &q.payload
        else {
            panic!("no cost question: {q:?}")
        };
        assert_eq!(additional_costs.len(), 1);
        assert!(additional_costs[0].starts_with("Additional cost (both modes)"));
        let mut answer = q.default_on_timeout.clone();
        if let R::ConfigureCosts { additional, .. } = &mut answer {
            *additional = if paying { vec![0] } else { vec![] };
        }
        submit(&mut t, answer);
        complete(&mut t);
        let discarded = i64::from(paying);
        assert_eq!(cards(&t), hand - 1 - discarded, "paying: {paying}");
        assert_eq!(life(&t), before + gained, "paying: {paying}");
    }
}
