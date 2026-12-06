// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for `NativeRecord`, the serde record of a native call that is serialized into the
//! state and the replay (REQ-DSL-015, REQ-API-005, REQ-CORE-006; SRS §14.8 "Its id@version is
//! serialized into the state and the replay"). Black-box: written from the work-item brief
//! only. Synthetic ids only (R5).

mod spec_native_support;

use std::collections::BTreeMap;

use fineprint_core::native::NativeRecord;
use serde_json::{Value, json};
use spec_native_support::*;

fn params(v: Value) -> BTreeMap<String, Value> {
    match v {
        Value::Object(m) => m.into_iter().collect(),
        other => panic!("not an object: {other}"),
    }
}

fn reject(text: &str) {
    let r = serde_json::from_str::<NativeRecord>(text);
    assert!(r.is_err(), "{text} must be rejected, got {r:?}");
}

/// REQ-DSL-015: a record round-trips through JSON, with and without params.
#[test]
fn req_dsl_015_record_serde_round_trip() {
    for rec in [
        NativeRecord::new(key("native.a", 1), BTreeMap::new()),
        NativeRecord::new(key("native.a.b", 4_294_967_295), params(json!({"x": 1}))),
        NativeRecord::new(
            key("native.c", 7),
            params(
                json!({"a": [1, 2, {"k": "v"}], "b": null, "c": {"d": {"e": true}}, "s": "txt"}),
            ),
        ),
    ] {
        let text = serde_json::to_string(&rec).expect("serializes");
        let back: NativeRecord = serde_json::from_str(&text).expect("deserializes");
        assert_eq!(back, rec);
        let value = serde_json::to_value(&rec).expect("value");
        assert_eq!(
            serde_json::from_value::<NativeRecord>(value).expect("from value"),
            back
        );
    }
}

/// REQ-DSL-015, REQ-API-005: the exact JSON text of one record: members `id`, `version`,
/// `params`, in that order, params keys ordered.
#[test]
fn req_dsl_015_record_exact_json_text() {
    let rec = NativeRecord::new(key("native.turn.restart_game", 1), BTreeMap::new());
    assert_eq!(
        serde_json::to_string(&rec).expect("serializes"),
        r#"{"id":"native.turn.restart_game","version":1,"params":{}}"#
    );
    // Inserted out of order; the text lists the keys ascending.
    let mut p = BTreeMap::new();
    p.insert("zeta".to_string(), json!(3));
    p.insert("alpha".to_string(), json!([1, 2]));
    p.insert("lookBack".to_string(), json!({"a": 1, "b": 2}));
    let rec = NativeRecord::new(key("native.x.y", 12), p);
    assert_eq!(
        serde_json::to_string(&rec).expect("serializes"),
        r#"{"id":"native.x.y","version":12,"params":{"alpha":[1,2],"lookBack":{"a":1,"b":2},"zeta":3}}"#
    );
}

/// REQ-DSL-015, REQ-CORE-006: two independently built equal records serialize to the same text,
/// whatever the insertion order of the params.
#[test]
fn req_dsl_015_record_text_is_deterministic() {
    let mut a = BTreeMap::new();
    for (k, v) in [("one", 1), ("two", 2), ("three", 3), ("four", 4)] {
        a.insert(k.to_string(), json!(v));
    }
    let mut b = BTreeMap::new();
    for (k, v) in [("four", 4), ("three", 3), ("two", 2), ("one", 1)] {
        b.insert(k.to_string(), json!(v));
    }
    let ra = NativeRecord::new(key("native.d", 2), a);
    let rb = NativeRecord::new(key("native.d", 2), b);
    assert_eq!(ra, rb);
    assert_eq!(
        serde_json::to_string(&ra).expect("a"),
        serde_json::to_string(&rb).expect("b")
    );
    assert_eq!(
        serde_json::to_string(&ra).expect("a"),
        serde_json::to_string(&ra.clone()).expect("a again")
    );
}

/// REQ-DSL-015: `from_ast` takes the key and the params of the call (the declared layers and
/// kinds are not part of the record).
#[test]
fn req_dsl_015_record_from_ast() {
    let mut a = ast("native.q", 3);
    a.params = params(json!({"n": 5, "deep": {"x": [1]}}));
    a.layers = Some(vec![fineprint_dsl::ability::Layer::L4]);
    let rec = NativeRecord::from_ast(&a);
    assert_eq!(rec.key, key("native.q", 3));
    assert_eq!(rec.params, a.params);
    assert_eq!(rec, NativeRecord::new(key("native.q", 3), a.params.clone()));
    // The layers do not change the record.
    let plain = NativeRecord::from_ast(&{
        let mut b = a.clone();
        b.layers = None;
        b
    });
    assert_eq!(plain, rec);
    assert_eq!(
        serde_json::to_string(&rec).expect("serializes"),
        r#"{"id":"native.q","version":3,"params":{"deep":{"x":[1]},"n":5}}"#
    );
}

/// REQ-DSL-015: nested params round-trip unchanged, including a `lookBack`-named key: inside
/// opaque params it is data.
#[test]
fn req_dsl_015_record_nested_params_round_trip_unchanged() {
    let p = params(json!({
        "lookBack": {"lookBack": [1, {"lookBack": "x"}]},
        "list": [[], [[1]], {}],
        "text": "a \"quoted\" \u{e9} string",
        "big": 9007199254740991i64,
        "neg": -9007199254740991i64,
        "nothing": null
    }));
    let rec = NativeRecord::new(key("native.n", 1), p.clone());
    let text = serde_json::to_string(&rec).expect("serializes");
    let back: NativeRecord = serde_json::from_str(&text).expect("deserializes");
    assert_eq!(back.params, p);
    assert_eq!(back, rec);
    assert_eq!(serde_json::to_string(&back).expect("again"), text);
}

/// REQ-DSL-015, R12: an unknown member, a missing member, an invalid key and wrong member types
/// are all rejected.
#[test]
fn req_dsl_015_record_deserialize_rejects_bad_input() {
    // Unknown member.
    reject(r#"{"id":"native.a","version":1,"params":{},"extra":1}"#);
    reject(r#"{"id":"native.a","version":1,"params":{},"layers":["4"]}"#);
    // A missing member, each in turn.
    reject(r#"{"version":1,"params":{}}"#);
    reject(r#"{"id":"native.a","params":{}}"#);
    reject(r#"{"id":"native.a","version":1}"#);
    reject("{}");
    // An invalid key.
    reject(r#"{"id":"Native.a","version":1,"params":{}}"#);
    reject(r#"{"id":"native","version":1,"params":{}}"#);
    reject(r#"{"id":"native.a@1","version":1,"params":{}}"#);
    reject(r#"{"id":"","version":1,"params":{}}"#);
    reject(r#"{"id":"native.a","version":0,"params":{}}"#);
    reject(r#"{"id":"native.a","version":4294967296,"params":{}}"#);
    reject(r#"{"id":"native.a","version":-1,"params":{}}"#);
    // Wrong member types.
    reject(r#"{"id":5,"version":1,"params":{}}"#);
    reject(r#"{"id":null,"version":1,"params":{}}"#);
    reject(r#"{"id":"native.a","version":"1","params":{}}"#);
    reject(r#"{"id":"native.a","version":1.5,"params":{}}"#);
    reject(r#"{"id":"native.a","version":null,"params":{}}"#);
    reject(r#"{"id":"native.a","version":1,"params":[]}"#);
    reject(r#"{"id":"native.a","version":1,"params":null}"#);
    reject(r#"{"id":"native.a","version":1,"params":"x"}"#);
    // Not an object at all.
    for bad in ["null", "[]", "5", "\"native.a@1\"", "true", ""] {
        reject(bad);
    }
    // The good shape is accepted (failing twin).
    let ok: NativeRecord =
        serde_json::from_str(r#"{"id":"native.a","version":1,"params":{}}"#).expect("accepted");
    assert_eq!(ok, NativeRecord::new(key("native.a", 1), BTreeMap::new()));
}

/// REQ-DSL-015: member order on input does not matter.
#[test]
fn req_dsl_015_record_member_order_on_input_is_free() {
    let a: NativeRecord =
        serde_json::from_str(r#"{"params":{"k":1},"version":2,"id":"native.a"}"#).expect("a");
    let b: NativeRecord =
        serde_json::from_str(r#"{"id":"native.a","version":2,"params":{"k":1}}"#).expect("b");
    assert_eq!(a, b);
}
