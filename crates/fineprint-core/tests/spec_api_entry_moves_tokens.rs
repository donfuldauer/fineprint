// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Created tokens enter with the tapped status and the counters that the effect gives them (issue
//! #403; CR 603.2e, 603.6d, 614.1c, 122.6a; REQ-EVENT-001, REQ-EVENT-002, REQ-DSL-010).
//! Black-box, public match API; synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

const WATCHER: &str = "test.watcher";
const DOUBLER: &str = "test.doubler";
const SOURCE: &str = "test.source";
const MAKE: &str = "test.make";

/// "Whenever a permanent becomes tapped, gain 100 life. Whenever a permanent with a `kind` counter
/// enters, gain 1 life."
fn watcher(kind: &str) -> CardDefinitionDSL {
    let marked = json!({"zones": ["BATTLEFIELD"], "pred": "HAS_COUNTER", "kind": kind,
        "cmp": "GE", "value": lit(1)});
    card(
        WATCHER,
        "Enchantment",
        &[],
        "{0}",
        json!([
            triggered("turned", json!({"kind": "TAPPED"}), json!([gain(100)])),
            triggered(
                "entered",
                json!({"kind": "ENTERS", "subject": marked}),
                json!([gain(1)])
            ),
        ]),
    )
}
/// "If counters would be put on a permanent, put twice as many instead."
fn doubler() -> CardDefinitionDSL {
    card(
        DOUBLER,
        "Artifact",
        &[],
        "{0}",
        json!([replacing(
            "twice",
            "COUNTERS_PUT",
            anything(),
            json!([{"op": "MODIFY_EVENT", "set": {"multiply": 2}}])
        )]),
    )
}
/// REQ-EVENT-001, REQ-EVENT-002, REQ-DSL-010; CR 603.2e, 603.6d, 614.1c, 122.6a: a token created
/// tapped or with counters enters so. It never becomes tapped, an entering trigger already sees
/// the counters, and an effect that doubles counters still does.
#[test]
fn req_event_001_created_tokens_enter_tapped_and_with_their_counters() {
    let inline = json!({"name": "Body", "cardTypes": ["Creature"], "power": 1, "toughness": 1});
    let with = json!({"tapped": true, "counters": {"charge": 2}});
    let created = json!({"op": "CREATE_TOKEN", "count": lit(2), "inline": inline,
        "modifiers": with});
    let copied = json!({"op": "CREATE_COPY_TOKEN", "of": within("BATTLEFIELD", has_type("Creature")),
        "except": with});
    let incubated = json!({"op": "INCUBATE", "n": lit(2)});
    let rows = [
        ("created", created, "charge", true, 2),
        ("copied", copied, "charge", true, 1),
        ("incubated", incubated, "+1/+1", false, 1),
    ];
    let cases = rows.into_iter().flat_map(|(name, op, kind, tapped, n)| {
        [false, true].map(|double| {
            (
                format!("{name}, doubled: {double}"),
                (op.clone(), kind, tapped, n, double),
            )
        })
    });
    each_case(cases, |(op, kind, tapped, n, double)| {
        let mut l = open(&[
            watcher(kind),
            doubler(),
            bear(SOURCE, json!([])),
            ritual(MAKE, json!([op])),
        ]);
        field(&mut l.t, SOURCE);
        field(&mut l.t, WATCHER);
        if double {
            field(&mut l.t, DOUBLER);
        }
        let before = l.t.view()["zones"]["battlefield"].as_array().unwrap().len();
        l.play(MAKE);
        let v = l.t.view();
        assert_eq!(
            v["zones"]["battlefield"].as_array().unwrap().len(),
            before + n
        );
        let counters = if double { 4 } else { 2 };
        let expected = vec![(tapped, counters); n];
        let new = |l: &Live| {
            let v = l.t.view();
            let all = v["zones"]["battlefield"].as_array().unwrap();
            all.iter()
                .filter(|o| o["counters"][kind].is_i64())
                .map(|o| {
                    (
                        o["status"]["tapped"] == true,
                        o["counters"][kind].as_i64().unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(new(&l), expected);
        assert_eq!(l.life().0, 20 + i64::try_from(n).unwrap());
        assert_eq!(l.counted(), (0, 0));
        let again = l.restored();
        assert_eq!((new(&again), again.hash()), (expected, l.hash()));
    });
}
