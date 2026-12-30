// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! DESTROY looks at the abilities that a permanent has now (REQ-DSL-009, CR 613.1f, 702.12b).
//! Black-box, synthetic cards.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use serde_json::{Value, json};
use support::*;

const PLAIN: &str = "test.plain_beast";
const HARD: &str = "test.hard_beast";

fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
fn until_end_of_turn(modification: Value) -> Value {
    json!([{"op": "CREATE_CONTINUOUS_EFFECT",
        "effects": [{"type": "CHAR", "layer": "6", "affected": creatures(),
            "modification": modification}],
        "duration": {"kind": "UNTIL_END_OF_TURN"}}])
}

/// REQ-DSL-009, CR 613.1f, 702.12b: a granted ability protects, and a lost one doesn't.
#[test]
fn req_dsl_009_destroy_reads_the_abilities_a_permanent_has_now() {
    let grant = json!({"op": "ADD_ABILITY", "ability":
        {"kind": "KEYWORD", "abilityId": "granted", "keyword": "INDESTRUCTIBLE"}});
    let strip = json!({"op": "REMOVE_ALL_ABILITIES"});
    let destroy = json!([{"op": "DESTROY", "objects": creatures()}]);
    for (before, plain, hard) in [(None, 0, 1), (Some("grant"), 1, 1), (Some("strip"), 0, 0)] {
        let mut t = game(vec![
            card(PLAIN, "Creature", &[], "{0}", json!([])),
            card(
                HARD,
                "Creature",
                &[],
                "{0}",
                json!([keyword("hard", "INDESTRUCTIBLE", json!({}))]),
            ),
            console(&[
                ("grant", until_end_of_turn(grant.clone())),
                ("strip", until_end_of_turn(strip.clone())),
                ("destroy", destroy.clone()),
            ]),
        ]);
        let c = field(&mut t, CONSOLE);
        field(&mut t, PLAIN);
        field(&mut t, HARD);
        for ability in before.into_iter().chain(["destroy"]) {
            activate(&mut t, c, ability);
            finish(&mut t);
            settle(&mut t);
        }
        let left = [PLAIN, HARD].map(|id| t.count("battlefield", id));
        assert_eq!(left, [plain, hard], "{before:?}");
    }
}
