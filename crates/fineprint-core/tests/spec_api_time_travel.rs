// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-010. Time travel (CR 701.56a) does not see phased-out permanents (CR 702.26b).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::choice::ChoiceResponse as R;
use hand::*;
use serde_json::{Value, json};

/// Whether time travel offered P1's creature with two time counters, and its counters after.
fn time_travel(phase: bool) -> (bool, Value) {
    let mut make = vec![
        json!({"op": "CREATE_TOKEN", "count": {"LITERAL": 1}, "inline": {"cardTypes": ["Creature"],
            "subtypes": ["Fish"], "colors": ["blue"], "power": 2, "toughness": 2}}),
        json!({"op": "PUT_COUNTERS", "objects": of_type("Creature"), "kind": "time",
            "count": {"LITERAL": 2}}),
    ];
    if phase {
        make.push(json!({"op": "PHASE_OUT", "objects": of_type("Creature")}));
    }
    let travel = json!([{"op": "NATIVE_EFFECT", "id": "native.action.time_travel", "version": 1,
        "params": {}}]);
    let mut t = Table::new(
        &[
            (sorcery("test.make", Value::Null, json!(make), &[]), 1),
            (sorcery("test.travel", Value::Null, travel, &[]), 1),
        ],
        2,
        0,
    );
    t.act("test.make", None);
    let status = &t.view()["zones"]["battlefield"][0]["status"];
    assert_eq!(status["phasedOut"], phase);
    t.begin("test.travel", None);
    let mut offered = false;
    while t.view()["zones"]["stack"] != json!([]) {
        let q = t.request();
        let objects = hand::support::request_objects(&q);
        let all = R::SubmitObjectSelection {
            objects: objects.clone(),
        };
        if !objects.is_empty() && q.validate(&all).is_ok() {
            offered = true;
            t.answer(all);
        } else {
            t.step();
        }
    }
    let counters = &t.view()["zones"]["battlefield"][0]["counters"]["time"];
    (offered, counters.clone())
}

#[test]
fn req_dsl_010_cr_701_56a_time_travel_offers_a_phased_in_permanent() {
    assert_eq!(time_travel(false), (true, json!(3)));
}

#[test]
fn req_dsl_010_cr_702_26b_time_travel_ignores_a_phased_out_permanent() {
    assert_eq!(time_travel(true), (false, json!(2)));
}
