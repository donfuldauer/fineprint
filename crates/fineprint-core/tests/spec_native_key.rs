// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for `fineprint_core::native::NativeKey` (REQ-DSL-015, SRS §14.8: a native effect
//! is registered under a stable `id@version`, serialized into the state and the replay).
//! Black-box: written from the work-item brief only. Synthetic ids only (R5).

mod spec_native_support;

use std::collections::BTreeSet;

use fineprint_core::native::{NativeError, NativeKey};
use serde_json::{Value, json};
use spec_native_support::*;

fn bad_key(text: &str) {
    match NativeKey::parse(text) {
        Err(NativeError::BadKey(_)) => {}
        other => panic!("expected BadKey for {text:?}, got {other:?}"),
    }
}

fn good_key(text: &str) -> NativeKey {
    match NativeKey::parse(text) {
        Ok(k) => k,
        Err(e) => panic!("expected {text:?} to parse, got {e:?}"),
    }
}

/// An id of exactly `len` bytes: `native.` then `a`s.
fn id_of_len(len: usize) -> String {
    let mut s = String::from("native.");
    while s.len() < len {
        s.push('a');
    }
    assert_eq!(s.len(), len);
    s
}

/// REQ-DSL-015: `parse` and `Display` round trip, and the accessors read the parts.
#[test]
fn req_dsl_015_key_parse_display_round_trip() {
    for (text, id, version) in [
        ("native.a@1", "native.a", 1u32),
        ("native.turn.restart_game@1", "native.turn.restart_game", 1),
        ("native.a_b9.c0@42", "native.a_b9.c0", 42),
        ("native.x.y.z@4294967295", "native.x.y.z", 4_294_967_295),
    ] {
        let k = good_key(text);
        assert_eq!(k.id(), id);
        assert_eq!(k.version(), version);
        assert_eq!(k.to_string(), text);
        assert_eq!(good_key(&k.to_string()), k);
        assert_eq!(k, NativeKey::new(id, version));
    }
}

/// REQ-DSL-015: the key of an AST is its `id@version`, built without checking.
#[test]
fn req_dsl_015_key_from_ast_and_unchecked_new() {
    let a = ast("native.a", 7);
    let k = NativeKey::from_ast(&a);
    assert_eq!(k, key("native.a", 7));
    assert_eq!(k.to_string(), a.registry_key());
    // `new` does not validate: it keeps whatever it is given.
    let odd = NativeKey::new("Not A Key", 0);
    assert_eq!(odd.id(), "Not A Key");
    assert_eq!(odd.version(), 0);
    assert_eq!(odd.to_string(), "Not A Key@0");
}

/// REQ-DSL-015: every rejection class is a `BadKey`.
#[test]
fn req_dsl_015_key_rejection_classes() {
    let long_id = id_of_len(129);
    let cases: Vec<(&str, String)> = vec![
        ("empty", String::new()),
        ("no at sign", "native.a".to_string()),
        ("only at sign", "@".to_string()),
        ("empty id", "@1".to_string()),
        ("empty version", "native.a@".to_string()),
        (
            "at inside id (several at signs)",
            "native.a@b@1".to_string(),
        ),
        ("several at signs, all digits", "native.a@1@1".to_string()),
        ("at at the start", "@native.a@1".to_string()),
        ("uppercase letter", "native.Abc@1".to_string()),
        ("uppercase later in a segment", "native.a_B@1".to_string()),
        ("uppercase prefix", "Native.a@1".to_string()),
        ("no native prefix", "abc.def@1".to_string()),
        ("single word", "foo@1".to_string()),
        (
            "prefix is only a prefix of the first segment",
            "native_x.a@1".to_string(),
        ),
        ("bare native", "native@1".to_string()),
        ("trailing dot only", "native.@1".to_string()),
        ("empty middle segment", "native..a@1".to_string()),
        ("empty last segment", "native.a.@1".to_string()),
        ("segment starts with a digit", "native.1a@1".to_string()),
        (
            "later segment starts with a digit",
            "native.a.2b@1".to_string(),
        ),
        ("segment starts with underscore", "native._a@1".to_string()),
        ("hyphen in a segment", "native.a-b@1".to_string()),
        ("leading zero version", "native.a@01".to_string()),
        ("double zero version", "native.a@00".to_string()),
        ("plus sign version", "native.a@+1".to_string()),
        ("minus sign version", "native.a@-1".to_string()),
        ("version zero", "native.a@0".to_string()),
        ("version 2^32", "native.a@4294967296".to_string()),
        (
            "version far beyond u64",
            "native.a@99999999999999999999999".to_string(),
        ),
        ("space before the version", "native.a@ 1".to_string()),
        ("space after the version", "native.a@1 ".to_string()),
        ("space before the id", " native.a@1".to_string()),
        ("space inside the id", "native.a b@1".to_string()),
        ("tab inside the id", "native.a\tb@1".to_string()),
        ("newline at the end", "native.a@1\n".to_string()),
        ("decimal point in the version", "native.a@1.0".to_string()),
        ("exponent in the version", "native.a@1e3".to_string()),
        ("hex version", "native.a@0x1".to_string()),
        ("non-ASCII digit version", "native.a@\u{0661}".to_string()),
        ("non-ASCII letter in the id", "native.\u{e9}@1".to_string()),
        (
            "full-width letter in the id",
            "native.a\u{ff21}@1".to_string(),
        ),
        ("129-byte id", format!("{long_id}@1")),
        ("NUL byte", "native.a\u{0}@1".to_string()),
    ];
    for (why, text) in &cases {
        match NativeKey::parse(text) {
            Err(NativeError::BadKey(_)) => {}
            other => panic!("{why}: expected BadKey for {text:?}, got {other:?}"),
        }
    }
}

/// REQ-DSL-015: the accepted boundaries: a 128-byte id, the largest version, the smallest.
#[test]
fn req_dsl_015_key_accepted_boundaries() {
    let longest = id_of_len(128);
    let k = good_key(&format!("{longest}@4294967295"));
    assert_eq!(k.id(), longest);
    assert_eq!(k.version(), u32::MAX);
    let k = good_key("native.a@1");
    assert_eq!(k.version(), 1);
    // One byte more is rejected (failing twin of the 128-byte case).
    bad_key(&format!("{}@1", id_of_len(129)));
    bad_key(&format!("{}@4294967296", id_of_len(128)));
    // A short id that is a single segment of one letter.
    good_key("native.z@2");
    good_key("native.a0@2");
    good_key("native.a_@2");
}

/// REQ-DSL-015: the text is split at the LAST `@`, so an `@` earlier is part of the id and the
/// key is then rejected as an id; it never silently takes the first `@`.
#[test]
fn req_dsl_015_key_splits_at_the_last_at_sign() {
    bad_key("native.a@2@3");
    bad_key("native.a@@3");
    // The version side must be the digits after the last `@`.
    bad_key("native.a@3@");
}

/// REQ-DSL-015: keys order by (id, version); versions compare numerically, not as text.
#[test]
fn req_dsl_015_key_ordering_is_id_then_version() {
    let a1 = key("native.a", 1);
    let a2 = key("native.a", 2);
    let a10 = key("native.a", 10);
    let b1 = key("native.b", 1);
    assert!(a1 < a2);
    assert!(a2 < a10, "2 < 10 numerically");
    assert!(a10 < b1, "the id decides before the version");
    assert!(key("native.a", 4_294_967_295) < b1);
    // Id order is plain string order.
    assert!(key("native.a", 9) < key("native.a.b", 1));
    assert!(key("native.a.b", 1) < key("native.a_b", 1));

    let mut shuffled = vec![b1.clone(), a10.clone(), a1.clone(), a2.clone()];
    shuffled.sort();
    assert_eq!(shuffled, vec![a1.clone(), a2, a10, b1]);
    // Equal keys compare equal; hashing agrees with equality through a set of ordered keys.
    assert_eq!(a1, key("native.a", 1));
    let set: BTreeSet<NativeKey> = [a1.clone(), key("native.a", 1)].into_iter().collect();
    assert_eq!(set.len(), 1);
    assert_ne!(a1, key("native.a", 2));
    assert_ne!(a1, key("native.b", 1));
}

/// REQ-DSL-015, REQ-API-005: a key serializes as the JSON string `"id@version"` and deserializes
/// through `parse`.
#[test]
fn req_dsl_015_key_serde_string_round_trip() {
    let k = key("native.turn.restart_game", 1);
    let text = serde_json::to_string(&k).expect("serializes");
    assert_eq!(text, "\"native.turn.restart_game@1\"");
    assert_eq!(
        serde_json::to_value(&k).expect("value"),
        json!("native.turn.restart_game@1")
    );
    let back: NativeKey = serde_json::from_str(&text).expect("deserializes");
    assert_eq!(back, k);
    let back: NativeKey = serde_json::from_value(json!("native.a@4294967295")).expect("value");
    assert_eq!(back, key("native.a", u32::MAX));
}

/// REQ-DSL-015, R12: deserialization rejects an invalid string and every non-string.
#[test]
fn req_dsl_015_key_serde_rejects_bad_input() {
    for bad in [
        "\"bad\"",
        "\"native.a@0\"",
        "\"native.a@01\"",
        "\"Native.a@1\"",
        "\"\"",
        "5",
        "null",
        "true",
        "[]",
        "[\"native.a\",1]",
        "{\"id\":\"native.a\",\"version\":1}",
    ] {
        assert!(
            serde_json::from_str::<NativeKey>(bad).is_err(),
            "{bad} must be rejected"
        );
    }
    let value: Value = json!(["native.a@1"]);
    assert!(serde_json::from_value::<NativeKey>(value).is_err());
}

/// REQ-DSL-015: `NativeError::Display` of an unknown key reads `unknown native effect {key}`.
#[test]
fn req_dsl_015_error_display_text() {
    let e = NativeError::Unknown(key("native.a", 2));
    assert_eq!(e.to_string(), "unknown native effect native.a@2");
    let as_error: &dyn std::error::Error = &e;
    assert_eq!(as_error.to_string(), "unknown native effect native.a@2");
    assert_eq!(e.clone(), e);
}
