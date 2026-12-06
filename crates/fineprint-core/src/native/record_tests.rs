// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of `NativeRecord` (REQ-DSL-015, REQ-API-005, R12).

use std::collections::BTreeMap;

use fineprint_dsl::effect::NativeEffectAST;
use serde_json::json;

use super::{NativeKey, NativeRecord};

fn record() -> NativeRecord {
    let mut params = BTreeMap::new();
    params.insert("zeta".to_owned(), json!(1));
    params.insert("alpha".to_owned(), json!({"b": [1, 2], "a": "x"}));
    NativeRecord::new(NativeKey::new("native.turn.control_player", 1), params)
}

#[test]
fn req_dsl_015_record_serde_round_trip_and_wire_form() {
    // REQ-DSL-015: `{"id","version","params"}`, deterministic text, round trip.
    let r = record();
    let text = serde_json::to_string(&r).unwrap();
    assert_eq!(
        text,
        r#"{"id":"native.turn.control_player","version":1,"params":{"alpha":{"a":"x","b":[1,2]},"zeta":1}}"#
    );
    assert_eq!(serde_json::to_string(&r.clone()).unwrap(), text);
    assert_eq!(serde_json::from_str::<NativeRecord>(&text).unwrap(), r);
    let empty = NativeRecord::new(NativeKey::new("native.a", 7), BTreeMap::new());
    let back: NativeRecord = serde_json::from_str(&serde_json::to_string(&empty).unwrap()).unwrap();
    assert_eq!(back, empty);
}

#[test]
fn req_dsl_015_record_from_ast() {
    // REQ-DSL-015: the record of a node is its key and params.
    let mut ast = NativeEffectAST::new("native.a.b", 4);
    ast.params.insert("n".to_owned(), json!(3));
    let r = NativeRecord::from_ast(&ast);
    assert_eq!(r.key, NativeKey::new("native.a.b", 4));
    assert_eq!(r.params, ast.params);
}

#[test]
fn req_dsl_015_record_rejects_bad_wire_forms() {
    // REQ-DSL-015, R12: unknown member, missing member, bad key, bad version type.
    for text in [
        r#"{"id":"native.a","version":1,"params":{},"extra":0}"#,
        r#"{"id":"native.a","version":1}"#,
        r#"{"id":"native.a","params":{}}"#,
        r#"{"version":1,"params":{}}"#,
        r#"{"id":"native.A","version":1,"params":{}}"#,
        r#"{"id":"native.a@1","version":1,"params":{}}"#,
        r#"{"id":"native.a","version":0,"params":{}}"#,
        r#"{"id":"native.a","version":-1,"params":{}}"#,
        r#"{"id":"native.a","version":4294967296,"params":{}}"#,
        r#"{"id":"native.a","version":1.5,"params":{}}"#,
        r#"{"id":"native.a","version":"1","params":{}}"#,
        r#"{"id":"native.a","version":1,"params":[]}"#,
        r#"["native.a",0,{}]"#,
        r#"["native.a",1]"#,
        r#"null"#,
    ] {
        assert!(
            serde_json::from_str::<NativeRecord>(text).is_err(),
            "{text} must be rejected"
        );
    }
}

#[test]
fn req_dsl_015_record_round_trips_through_the_state_encoding() {
    // REQ-DSL-015, REQ-API-005: the state encoding (MessagePack, named or positional) round
    // trips; the positional form is why a sequence of (id, version, params) is accepted too.
    let r = record();
    let named = rmp_serde::to_vec_named(&r).unwrap();
    assert_eq!(rmp_serde::from_slice::<NativeRecord>(&named).unwrap(), r);
    let positional = rmp_serde::to_vec(&r).unwrap();
    assert_eq!(
        rmp_serde::from_slice::<NativeRecord>(&positional).unwrap(),
        r
    );
    let back: NativeRecord = serde_json::from_str(r#"["native.a",1,{}]"#).unwrap();
    assert_eq!(back.key, NativeKey::new("native.a", 1));
}
