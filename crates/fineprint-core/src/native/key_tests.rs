// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of `NativeKey` and `NativeError` (REQ-DSL-015, R12).

use fineprint_dsl::effect::NativeEffectAST;

use super::{NativeError, NativeKey};

fn bad(text: &str) -> bool {
    matches!(NativeKey::parse(text), Err(NativeError::BadKey(_)))
}

#[test]
fn req_dsl_015_key_parse_display_round_trip() {
    // REQ-DSL-015: `id@version` round-trips through `parse` and `Display`.
    for text in [
        "native.a@1",
        "native.turn.restart_game@1",
        "native.x9_.y@4294967295",
        "native.subgame.start@2",
    ] {
        let k = NativeKey::parse(text).unwrap();
        assert_eq!(k.to_string(), text);
        assert!(k.is_valid());
    }
    let k = NativeKey::parse("native.a.b@12").unwrap();
    assert_eq!(k.id(), "native.a.b");
    assert_eq!(k.version(), 12);
    assert_eq!(k, NativeKey::new("native.a.b", 12));
}

#[test]
fn req_dsl_015_key_rejection_classes() {
    // REQ-DSL-015: every invalid shape is BadKey, never a panic (R12).
    let id_129 = format!("native.{}", "a".repeat(122));
    assert_eq!(id_129.len(), 129);
    let id_128 = format!("native.{}", "a".repeat(121));
    assert!(!bad(&format!("{id_128}@1")));
    for text in [
        "",
        "@",
        "native.a",
        "native.a@",
        "@1",
        "native.a@b@1",
        "native.A@1",
        "Native.a@1",
        "nativex.a@1",
        "native@1",
        "other.a@1",
        "native..a@1",
        "native.a.@1",
        "native.1a@1",
        "native._a@1",
        "native.a-b@1",
        "native.a@01",
        "native.a@+1",
        "native.a@-1",
        "native.a@0",
        "native.a@4294967296",
        "native.a@ 1",
        "native.a@1 ",
        " native.a@1",
        "native.a@1.0",
        "native.é@1",
        "native.a@١",
        &format!("{id_129}@1"),
    ] {
        assert!(bad(text), "{text:?} must be rejected");
    }
}

#[test]
fn req_dsl_015_key_bad_text_is_clipped_to_80_characters() {
    // REQ-DSL-015: the offending text is kept, at most 80 characters (never split).
    let long = "é".repeat(200);
    let Err(NativeError::BadKey(t)) = NativeKey::parse(&long) else {
        panic!("rejected");
    };
    assert_eq!(t.chars().count(), 80);
    let Err(NativeError::BadKey(t)) = NativeKey::parse("x@1") else {
        panic!("rejected");
    };
    assert_eq!(t, "x@1");
}

#[test]
fn req_dsl_015_key_order_is_id_then_version() {
    // REQ-DSL-015, R3: ordered by (id, version).
    let mut keys = [
        NativeKey::new("native.b", 1),
        NativeKey::new("native.a", 10),
        NativeKey::new("native.a", 2),
        NativeKey::new("native.a.b", 1),
    ];
    keys.sort();
    assert_eq!(
        keys.iter().map(ToString::to_string).collect::<Vec<_>>(),
        vec!["native.a@2", "native.a@10", "native.a.b@1", "native.b@1"]
    );
}

#[test]
fn req_dsl_015_key_serde_is_the_string_form() {
    // REQ-DSL-015, REQ-API-005: serialized as "id@version", deserialized through `parse`.
    let k = NativeKey::new("native.turn.control_player", 1);
    let json = serde_json::to_string(&k).unwrap();
    assert_eq!(json, "\"native.turn.control_player@1\"");
    assert_eq!(serde_json::from_str::<NativeKey>(&json).unwrap(), k);
    assert!(serde_json::from_str::<NativeKey>("\"native.a@0\"").is_err());
    assert!(serde_json::from_str::<NativeKey>("1").is_err());
}

#[test]
fn req_dsl_015_key_from_ast_and_validity_of_unchecked_keys() {
    // REQ-DSL-015: `from_ast` takes id and version as they are; `is_valid` checks them.
    let ast = NativeEffectAST::new("test.native_effect", 3);
    let k = NativeKey::from_ast(&ast);
    assert_eq!(k, NativeKey::new("test.native_effect", 3));
    assert!(!k.is_valid());
    assert!(!NativeKey::new("native.a", 0).is_valid());
}

#[test]
fn req_dsl_015_error_display() {
    // REQ-DSL-015: Unknown displays exactly; the others name the key.
    let k = NativeKey::new("native.a", 2);
    assert_eq!(
        NativeError::Unknown(k.clone()).to_string(),
        "unknown native effect native.a@2"
    );
    for e in [
        NativeError::Duplicate(k.clone()),
        NativeError::UndeclaredAffect {
            key: k.clone(),
            what: "layer 6".to_owned(),
        },
        NativeError::BadParams {
            key: k.clone(),
            message: "m".to_owned(),
        },
    ] {
        assert!(e.to_string().contains("native.a@2"), "{e}");
    }
    assert!(NativeError::BadKey("zz".into()).to_string().contains("zz"));
    assert!(
        NativeError::Malformed("mm".into())
            .to_string()
            .contains("mm")
    );
    let boxed: Box<dyn std::error::Error> = Box::new(NativeError::Unknown(k));
    assert!(boxed.to_string().starts_with("unknown native effect "));
}
