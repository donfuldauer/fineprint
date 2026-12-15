// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the definition-load check (REQ-DSL-015: "Unknown `id@version` is rejected at
// definition load"; R12). Synthetic definitions only (R5): `test.native_user` is invented.

use fineprint_dsl::ability::Layer;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

use super::registry_tests::spec;
use super::{
    CONTROL_PLAYER_ID, NativeDeclaration, NativeError, NativeKey, NativeRegistry, NativeUsage,
    RESTART_GAME_ID,
};

/// A synthetic sorcery whose spell ability runs `effect` (the fixture shape of
/// tests/fixtures/cards/spells; no real card data).
fn def(effect: Vec<Value>) -> CardDefinitionDSL {
    serde_json::from_value(json!({
        "cardDefId": "test.native_user",
        "colorIdentity": 0,
        "definitionHash": "0000000000000000000000000000000000000000000000000000000000000000",
        "digitalOnly": false,
        "dslVersion": "1.0",
        "faces": [{
            "abilities": [{
                "abilityId": "a0",
                "effect": effect,
                "kind": "SPELL",
                "textSpan": [0, 0]
            }],
            "cardTypes": ["Sorcery"],
            "faceKind": "MAIN",
            "manaCost": "{1}",
            "name": "test.native_user",
            "subtypes": [],
            "supertypes": [],
            "text": [{"id": "t0", "kind": "LITERAL", "text": "test ability 0"}]
        }],
        "layout": "NORMAL",
        "legalities": {"testformat": "LEGAL"},
        "source": {
            "oracleTextHash": "0000000000000000000000000000000000000000000000000000000000000000",
            "origin": "PARSER",
            "rulesBaseline": "test-baseline"
        },
        "supportStatus": "AUTO_PARSED"
    }))
    .unwrap()
}

fn native(id: &str, version: u32, params: Value) -> Value {
    json!({"op": "NATIVE_EFFECT", "id": id, "version": version, "params": params})
}

fn draw() -> Value {
    json!({"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}})
}

#[test]
fn req_dsl_015_known_natives_are_counted() {
    // REQ-DSL-015, REQ-ING-013: each valid node counts once per occurrence.
    let r = NativeRegistry::builtin();
    let d = def(vec![
        native(RESTART_GAME_ID, 1, json!({})),
        draw(),
        native(CONTROL_PLAYER_ID, 1, json!({"player": 2})),
        native(RESTART_GAME_ID, 1, json!({})),
    ]);
    let usage = r.check_definition(&d).unwrap();
    assert_eq!(usage.get(&NativeKey::new(RESTART_GAME_ID, 1)), 2);
    assert_eq!(usage.get(&NativeKey::new(CONTROL_PLAYER_ID, 1)), 1);
    assert_eq!(usage.total(), 3);
    assert_eq!(
        r.check_definition(&def(vec![draw()])).unwrap(),
        NativeUsage::new()
    );
}

#[test]
fn req_dsl_015_unknown_native_is_rejected_at_load() {
    // REQ-DSL-015 acceptance: an unknown id@version (or a known id at another version) is
    // rejected; every error is reported, sorted and de-duplicated.
    let r = NativeRegistry::builtin();
    let d = def(vec![native("native.zz.unknown", 3, json!({}))]);
    assert_eq!(
        r.check_definition(&d).unwrap_err(),
        vec![NativeError::Unknown(NativeKey::new("native.zz.unknown", 3))]
    );
    let d = def(vec![
        native("native.zz.unknown", 3, json!({})),
        native(RESTART_GAME_ID, 1, json!({})),
        native(RESTART_GAME_ID, 2, json!({})),
        native("native.aa.unknown", 1, json!({})),
        native("native.zz.unknown", 3, json!({})),
    ]);
    let errors = r.check_definition(&d).unwrap_err();
    assert_eq!(
        errors,
        vec![
            NativeError::Unknown(NativeKey::new("native.aa.unknown", 1)),
            NativeError::Unknown(NativeKey::new(RESTART_GAME_ID, 2)),
            NativeError::Unknown(NativeKey::new("native.zz.unknown", 3)),
        ]
    );
    let texts: Vec<String> = errors.iter().map(ToString::to_string).collect();
    let mut sorted = texts.clone();
    sorted.sort();
    assert_eq!(texts, sorted);
}

#[test]
fn req_dsl_015_undeclared_layer_is_rejected_at_load() {
    // REQ-DSL-015: a node may not claim more than the registration declares.
    let mut r = NativeRegistry::builtin();
    r.register(spec(
        "native.layered",
        1,
        NativeDeclaration::new([Layer::L6], []),
    ))
    .unwrap();
    let mut wide = native("native.layered", 1, json!({}));
    wide["layers"] = json!(["7a"]);
    let mut narrow = native("native.layered", 1, json!({}));
    narrow["layers"] = json!(["6"]);
    let errors = r
        .check_definition(&def(vec![wide, narrow.clone()]))
        .unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(matches!(errors[0], NativeError::UndeclaredAffect { .. }));
    assert_eq!(r.check_definition(&def(vec![narrow])).unwrap().total(), 1);
}

#[test]
fn req_dsl_015_look_alike_inside_native_params_is_data() {
    // REQ-DSL-015: NATIVE_EFFECT params are opaque; a look-alike inside them is not counted
    // and not checked.
    let r = NativeRegistry::builtin();
    let inner = native("native.zz.unknown", 9, json!({}));
    let d = def(vec![native(
        CONTROL_PLAYER_ID,
        1,
        json!({"player": 2, "nested": {"deeper": [inner]}}),
    )]);
    let usage = r.check_definition(&d).unwrap();
    assert_eq!(usage.total(), 1);
    assert_eq!(usage.distinct(), 1);
}

#[test]
fn req_dsl_015_nodes_outside_native_params_are_walked() {
    // REQ-DSL-015: only the `params` member of a NATIVE_EFFECT node is opaque; any other
    // object, whatever its position, is walked.
    let r = NativeRegistry::builtin();
    let tree = json!({
        "params": [native("native.zz.unknown", 1, json!({}))],
        "other": {"op": "DRAW", "params": {"x": native(RESTART_GAME_ID, 1, json!({}))}}
    });
    assert_eq!(
        r.check_value(&tree).unwrap_err(),
        vec![NativeError::Unknown(NativeKey::new("native.zz.unknown", 1))]
    );
    let tree = json!({"op": "DRAW", "params": {"x": native(RESTART_GAME_ID, 1, json!({}))}});
    assert_eq!(r.check_value(&tree).unwrap().total(), 1);
}

#[test]
fn req_dsl_015_malformed_node_is_reported() {
    // REQ-DSL-015, R12: a node that does not decode is Malformed; the walk goes on.
    let r = NativeRegistry::builtin();
    let tree = json!([
        {"op": "NATIVE_EFFECT", "id": RESTART_GAME_ID},
        {"op": "NATIVE_EFFECT", "id": RESTART_GAME_ID, "version": 0, "params": {}},
        native("native.zz.unknown", 1, json!({})),
        native(RESTART_GAME_ID, 1, json!({})),
    ]);
    let errors = r.check_value(&tree).unwrap_err();
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert_eq!(
        errors
            .iter()
            .filter(|e| matches!(e, NativeError::Malformed(_)))
            .count(),
        2
    );
    assert!(errors.contains(&NativeError::Unknown(NativeKey::new(
        "native.zz.unknown",
        1
    ))));
}

/// Drops a deep tree without recursion (serde_json's own drop recurses).
fn dismantle(v: Value) {
    let mut stack = vec![v];
    while let Some(v) = stack.pop() {
        match v {
            Value::Array(items) => stack.extend(items),
            Value::Object(map) => stack.extend(map.into_iter().map(|(_, c)| c)),
            _ => {}
        }
    }
}

#[test]
fn req_dsl_015_deep_nesting_does_not_overflow_the_stack() {
    // REQ-DSL-015, R12: the walk uses an explicit stack.
    let r = NativeRegistry::builtin();
    let mut tree = native("native.zz.deep", 1, json!({}));
    for i in 0..200_000u32 {
        tree = if i % 2 == 0 {
            Value::Array(vec![tree])
        } else {
            // Not `json!`: it would re-serialize the tree recursively.
            let mut map = serde_json::Map::new();
            map.insert("next".to_owned(), tree);
            Value::Object(map)
        };
    }
    let result = r.check_value(&tree);
    dismantle(tree);
    assert_eq!(
        result.unwrap_err(),
        vec![NativeError::Unknown(NativeKey::new("native.zz.deep", 1))]
    );
}
