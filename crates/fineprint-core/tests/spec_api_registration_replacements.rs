// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Registration reports a replacement ability that no part of a match reads, and a printed power or
//! toughness that has no value in play; what a match does read stays supported (REQ-ING-007,
//! REQ-ING-008, REQ-ING-010a; issue #406). Public API only; synthetic cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use support::*;

fn set(fields: Value) -> Value {
    json!([{"op": "MODIFY_EVENT", "set": fields}])
}
fn instead(instructions: Value) -> Value {
    json!([{"op": "INSTEAD", "instructions": instructions}])
}
fn doubled(event: &str, affected: Value) -> Value {
    replacing("r", event, affected, set(json!({"multiply": 2})))
}
fn to_graveyard(with: Value) -> Value {
    let mut r = replacing("r", "ZONE_CHANGE", itself(), with);
    r["match"]["filters"] = json!({"from": "ANY", "to": "GRAVEYARD"});
    r
}

/// REQ-ING-007, REQ-ING-008, REQ-ING-010a: replacements that nothing reads.
#[test]
fn req_ing_007_008_010a_unread_replacements_are_refused() {
    let mut filtered = doubled("LIFE_GAINED", you());
    filtered["match"]["filters"] = json!({"unheardOf": true});
    let rows = [
        (
            "LIFE_LOST",
            replacing("r", "LIFE_LOST", you(), instead(json!([gain(1)]))),
        ),
        ("ZONE_CHANGE", to_graveyard(json!([{"op": "SKIP"}]))),
        (
            "LIFE_GAINED",
            replacing("r", "LIFE_GAINED", you(), instead(json!([gain(1)]))),
        ),
        ("LIFE_GAINED", filtered),
    ];
    each_case(
        rows.map(|(event, a)| (a.to_string(), (event, a))),
        |(event, a)| {
            refused(
                &thing(json!([a])),
                &["REPLACEMENT ability r", "a match never replaces", event],
            );
        },
    );
}

/// REQ-ING-008: control. The shapes that a match reads.
#[test]
fn req_ing_008_control_read_replacements_are_accepted() {
    let mut choice = replacing("r", "DAMAGE_DEALT", itself(), json!([{"op": "PREVENT"}]));
    choice["optional"] = json!(true);
    let rows = [
        doubled("LIFE_GAINED", you()),
        doubled("LIFE_LOST", you()),
        doubled("LIFE_LOST", json!({"ref": "EACH_OPPONENT"})),
        replacing("r", "DRAWN", you(), instead(json!([gain(1)]))),
        replacing("r", "DRAWN", you(), json!([{"op": "SKIP"}])),
        to_graveyard(instead(json!([gain(1)]))),
        replacing("r", "DAMAGE_DEALT", itself(), json!([{"op": "PREVENT"}])),
        doubled("DAMAGE_DEALT", itself()),
        doubled("COUNTERS_PUT", itself()),
        choice,
    ];
    each_case(rows.map(|a| (a.to_string(), a)), |a| {
        accepted(&thing(json!([a])));
    });
}

/// REQ-ING-008, REQ-EVENT-001: what is accepted does apply.
#[test]
fn req_ing_008_an_accepted_replacement_applies() {
    let mut l = open(&[
        thing(json!([doubled("LIFE_GAINED", you())])),
        ritual("test.gain", json!([gain(3)])),
    ]);
    l.play(THING);
    l.play("test.gain");
    assert_eq!((l.life(), l.counted()), ((26, 20), (0, 0)));
}

/// REQ-EVENT-001, REQ-ING-008, CR 701.8b: a match reads a destruction replacement that a static
/// ability grants, as it reads a printed one.
#[test]
fn req_event_001_a_granted_destruction_replacement_applies() {
    const BEAR: &str = "test.bear";
    let heal = json!([{"op": "NATIVE_EFFECT", "id": "native.damage.remove_all", "version": 1,
        "params": {"objects": itself()}}]);
    let saved = json!({"kind": "REPLACEMENT", "abilityId": "inner",
        "match": {"event": "DESTROYED", "affected": itself()}, "replaceWith": instead(heal)});
    let granting = thing(json!([stat("own", grant(creatures(), saved))]));
    accepted(&granting);
    let destroy = json!([{"op": "DESTROY", "objects": creatures()}]);
    for (granted, left) in [(false, 0), (true, 1)] {
        let mut l = open(&[
            granting.clone(),
            bear(BEAR, json!([])),
            ritual("test.destroy", destroy.clone()),
        ]);
        l.play(BEAR);
        if granted {
            l.play(THING);
        }
        l.play("test.destroy");
        assert_eq!(l.t.count("battlefield", BEAR), left);
        assert_eq!(l.counted(), (0, 0));
    }
}

/// REQ-ING-007, REQ-ING-008, CR 614.12: an entry replacement that a static ability grants is read
/// about the receiving object itself and about others. One about itself has no filters; with them it
/// is reported.
#[test]
fn req_ing_008_a_filtered_granted_entry_replacement_is_refused() {
    let charged = json!({"kind": "REPLACEMENT", "abilityId": "inner",
        "match": {"event": "ENTERS", "affected": itself()},
        "replaceWith": set(json!({"counterKind": "charge", "counterCount": 2}))});
    let granting = |given: &Value| thing(json!([stat("own", grant(creatures(), given.clone()))]));
    let mut others = charged.clone();
    others["match"]["affected"] = creatures();
    let mut filtered = charged.clone();
    filtered["match"]["filters"] = json!({"from": "HAND"});
    refused(&granting(&filtered), &["own", "REPLACEMENT ability inner"]);
    accepted(&granting(&others));
    accepted(&granting(&charged));
    accepted(&thing(json!([charged])));
}

/// REQ-ING-007, REQ-ING-008, CR 208.1, 613.4a: a printed size without a value in play would be 0.
#[test]
fn req_ing_007_008_printed_sizes() {
    let sized = |power: &Value| {
        let mut d = bear(THING, json!([]));
        d.faces[0].power = Some(serde_json::from_value(power.clone()).unwrap());
        d.seal().unwrap()
    };
    let bad = bad_values().map(|(name, value)| (name.to_owned(), value));
    each_case(bad, |value| {
        refused(&sized(&value), &[&format!("power of {THING}")]);
    });
    let good = [
        lit(3),
        math("ADD", lit(1), lit(2)),
        json!({"COUNT": creatures()}),
        math("ADD", json!({"COUNT": of_type("Land")}), lit(1)),
    ];
    each_case(good.map(|v| (v.to_string(), v)), |value| {
        accepted(&sized(&value));
    });
}
