// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for `NativeRegistry::check_definition` (REQ-DSL-015, SRS §14.8; acceptance
//! criterion "Unknown `id@version` is rejected at definition load"). Black-box: written from
//! the work-item brief only. Synthetic definitions with neutral names (R5), built as JSON in the
//! shape of tests/fixtures/cards and decoded with serde.
//!
//! The typed `CardDefinitionDSL` refuses nesting beyond the DSL depth budget, so the depth test
//! builds the deepest typed definition the budget allows; the walk is required to be iterative
//! (any depth), which a typed definition cannot exceed (see the test's comment).

mod spec_native_support;

use fineprint_core::native::{NativeError, NativeRegistry, NativeUsage};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use spec_native_support::*;

fn load(r: &NativeRegistry, effects: Vec<Value>) -> Result<NativeUsage, Vec<NativeError>> {
    r.check_definition(&def_of(effects))
}

fn errors_of(r: &NativeRegistry, effects: Vec<Value>) -> Vec<NativeError> {
    match load(r, effects) {
        Err(e) => e,
        Ok(u) => panic!("expected load errors, got usage {:?}", pairs(&u)),
    }
}

const ALPHA: &str = "native.t.alpha";
const BETA: &str = "native.t.beta";
const GAMMA: &str = "native.t.gamma";

/// REQ-DSL-015: a definition with no native node loads with an empty usage.
#[test]
fn req_dsl_015_load_without_natives_is_ok_and_empty() {
    let r = def_registry();
    let u = load(&r, vec![draw_instruction()]).expect("loads");
    assert!(u.is_empty());
    assert_eq!(u.total(), 0);
    assert_eq!(u.distinct(), 0);
    let u = load(&r, vec![]).expect("loads");
    assert!(u.is_empty());
    // Even an empty registry accepts a definition with no natives.
    let u = load(&NativeRegistry::new(), vec![draw_instruction()]).expect("loads");
    assert!(u.is_empty());
}

/// REQ-DSL-015: one known native is counted once.
#[test]
fn req_dsl_015_load_one_known_native_counts_once() {
    let r = def_registry();
    let u = load(&r, vec![draw_instruction(), node(ALPHA, 1)]).expect("loads");
    assert_eq!(u.get(&key(ALPHA, 1)), 1);
    assert_eq!(u.total(), 1);
    assert_eq!(u.distinct(), 1);
    assert!(!u.is_empty());
    assert_eq!(u.get(&key(BETA, 1)), 0);
    assert_eq!(pairs(&u), vec![(key(ALPHA, 1), 1)]);
}

/// REQ-DSL-015: the same native twice in one ability counts twice (once per occurrence).
#[test]
fn req_dsl_015_load_same_native_twice_counts_twice() {
    let r = def_registry();
    let u = load(&r, vec![node(ALPHA, 1), draw_instruction(), node(ALPHA, 1)]).expect("loads");
    assert_eq!(u.get(&key(ALPHA, 1)), 2);
    assert_eq!(u.total(), 2);
    assert_eq!(u.distinct(), 1);
}

/// REQ-DSL-015: occurrences in different abilities and different faces all count.
#[test]
fn req_dsl_015_load_counts_across_abilities_and_faces() {
    let r = def_registry();
    let def = def_faces(&[
        vec![vec![node(ALPHA, 1)], vec![node(ALPHA, 1), node(BETA, 2)]],
        vec![vec![node(ALPHA, 1)], vec![draw_instruction()]],
    ]);
    let u = r.check_definition(&def).expect("loads");
    assert_eq!(u.get(&key(ALPHA, 1)), 3);
    assert_eq!(u.get(&key(BETA, 2)), 1);
    assert_eq!(u.total(), 4);
    assert_eq!(u.distinct(), 2);
    // Two faces, one occurrence each.
    let def = def_faces(&[vec![vec![node(BETA, 1)]], vec![vec![node(BETA, 1)]]]);
    let u = r.check_definition(&def).expect("loads");
    assert_eq!(u.get(&key(BETA, 1)), 2);
}

/// REQ-DSL-015: two different natives give two keys; two versions of one id are two keys.
#[test]
fn req_dsl_015_load_two_different_natives_two_keys() {
    let r = def_registry();
    let u = load(&r, vec![node(BETA, 2), node(ALPHA, 1), node(BETA, 1)]).expect("loads");
    assert_eq!(u.distinct(), 3);
    assert_eq!(u.total(), 3);
    assert_eq!(
        pairs(&u),
        vec![(key(ALPHA, 1), 1), (key(BETA, 1), 1), (key(BETA, 2), 1)]
    );
}

/// REQ-DSL-015, acceptance "Unknown `id@version` is rejected at definition load": an unknown
/// native is exactly one `Unknown` error carrying its key.
#[test]
fn req_dsl_015_load_rejects_an_unknown_native() {
    let r = def_registry();
    let errs = errors_of(&r, vec![node("native.t.nothing", 1)]);
    assert_eq!(errs, vec![NativeError::Unknown(key("native.t.nothing", 1))]);
    assert_eq!(
        texts(&errs),
        vec!["unknown native effect native.t.nothing@1".to_string()]
    );
    // The same definition with a known native instead loads (failing twin).
    assert!(load(&r, vec![node(ALPHA, 1)]).is_ok());
    // An empty registry knows nothing, not even the builtin ids.
    let errs = NativeRegistry::new()
        .check_definition(&def_of(vec![node("native.turn.restart_game", 1)]))
        .expect_err("rejected");
    assert_eq!(
        errs,
        vec![NativeError::Unknown(key("native.turn.restart_game", 1))]
    );
}

/// REQ-DSL-015: a known id at an unregistered version is rejected.
#[test]
fn req_dsl_015_load_rejects_a_registered_id_at_the_wrong_version() {
    let r = def_registry();
    let errs = errors_of(&r, vec![node(ALPHA, 2)]);
    assert_eq!(errs, vec![NativeError::Unknown(key(ALPHA, 2))]);
    let errs = errors_of(&r, vec![node(BETA, 3)]);
    assert_eq!(errs, vec![NativeError::Unknown(key(BETA, 3))]);
    // Registered versions of beta load.
    assert!(load(&r, vec![node(BETA, 1), node(BETA, 2)]).is_ok());
}

/// REQ-DSL-015: the walk never stops at the first error: two unknown natives and a known one
/// give both errors, sorted by their `Display` string, whatever the document order.
#[test]
fn req_dsl_015_load_reports_every_unknown_sorted_by_display() {
    let r = def_registry();
    let zed = node("native.t.zzz", 1);
    let mid = node("native.t.mmm", 4);
    for effects in [
        vec![zed.clone(), node(ALPHA, 1), mid.clone()],
        vec![mid.clone(), node(ALPHA, 1), zed.clone()],
        vec![node(ALPHA, 1), zed.clone(), mid.clone()],
    ] {
        let errs = errors_of(&r, effects);
        assert_eq!(
            errs,
            vec![
                NativeError::Unknown(key("native.t.mmm", 4)),
                NativeError::Unknown(key("native.t.zzz", 1)),
            ]
        );
        let shown = texts(&errs);
        let mut sorted = shown.clone();
        sorted.sort();
        assert_eq!(shown, sorted);
    }
}

/// REQ-DSL-015: an unknown native that appears twice is reported once (de-duplicated); two
/// different versions of an unknown id are two errors.
#[test]
fn req_dsl_015_load_deduplicates_repeated_errors() {
    let r = def_registry();
    let errs = errors_of(
        &r,
        vec![
            node("native.t.nothing", 1),
            node("native.t.nothing", 1),
            node("native.t.nothing", 1),
        ],
    );
    assert_eq!(errs, vec![NativeError::Unknown(key("native.t.nothing", 1))]);
    let errs = errors_of(
        &r,
        vec![node("native.t.nothing", 2), node("native.t.nothing", 1)],
    );
    assert_eq!(
        errs,
        vec![
            NativeError::Unknown(key("native.t.nothing", 1)),
            NativeError::Unknown(key("native.t.nothing", 2)),
        ]
    );
    // Duplicates across faces collapse too.
    let def = def_faces(&[
        vec![vec![node("native.t.nothing", 1)]],
        vec![vec![node("native.t.nothing", 1)]],
    ]);
    assert_eq!(
        r.check_definition(&def).expect_err("rejected"),
        vec![NativeError::Unknown(key("native.t.nothing", 1))]
    );
}

/// REQ-DSL-015: a look-alike `{"op":"NATIVE_EFFECT",..}` inside a native's `params` is opaque
/// data: not counted and not an error, even when it names an unregistered native.
#[test]
fn req_dsl_015_load_does_not_descend_into_params() {
    let r = def_registry();
    let lookalike =
        json!({"op": "NATIVE_EFFECT", "id": "native.t.nope", "version": 9, "params": {}});
    let params = json!({"inner": lookalike.clone(), "list": [lookalike.clone(), {"deeper": lookalike.clone()}]});
    let u = load(&r, vec![node_with(ALPHA, 1, params.clone())]).expect("loads");
    assert_eq!(pairs(&u), vec![(key(ALPHA, 1), 1)]);
    assert_eq!(u.total(), 1);
    // A look-alike of a REGISTERED native in params is not counted either.
    let known_lookalike = json!({"op": "NATIVE_EFFECT", "id": BETA, "version": 1, "params": {}});
    let u = load(&r, vec![node_with(ALPHA, 1, json!({"x": known_lookalike}))]).expect("loads");
    assert_eq!(pairs(&u), vec![(key(ALPHA, 1), 1)]);
    // The params of an unknown native are skipped as well: one error, the outer one.
    let errs = errors_of(&r, vec![node_with("native.t.outer", 1, params)]);
    assert_eq!(errs, vec![NativeError::Unknown(key("native.t.outer", 1))]);
    // Failing twin: the same look-alike as a real node IS rejected.
    let errs = errors_of(&r, vec![lookalike]);
    assert_eq!(errs, vec![NativeError::Unknown(key("native.t.nope", 9))]);
}

/// REQ-DSL-015, SRS §14.8: a native that declares a layer or kind its registration lacks is
/// `UndeclaredAffect`; a narrower claim loads.
#[test]
fn req_dsl_015_load_rejects_undeclared_affects() {
    let r = def_registry();
    let errs = errors_of(&r, vec![node_declaring(GAMMA, 1, &["5"], &[])]);
    assert_eq!(errs.len(), 1);
    assert!(
        matches!(&errs[0], NativeError::UndeclaredAffect { key: k, .. } if *k == key(GAMMA, 1)),
        "{errs:?}"
    );
    let errs = errors_of(&r, vec![node_declaring(GAMMA, 1, &[], &["PROHIBITION"])]);
    assert!(
        matches!(&errs[0], NativeError::UndeclaredAffect { key: k, .. } if *k == key(GAMMA, 1)),
        "{errs:?}"
    );
    // A native with an empty declaration lacks every layer.
    let errs = errors_of(&r, vec![node_declaring(ALPHA, 1, &["4"], &[])]);
    assert!(
        matches!(&errs[0], NativeError::UndeclaredAffect { .. }),
        "{errs:?}"
    );
    // The declared claims load and are counted.
    let u = load(
        &r,
        vec![
            node_declaring(GAMMA, 1, &["4"], &["COST_INCREASE"]),
            node_declaring(GAMMA, 1, &["4"], &[]),
            node(GAMMA, 1),
        ],
    )
    .expect("loads");
    assert_eq!(u.get(&key(GAMMA, 1)), 3);
}

/// REQ-DSL-015: errors of different kinds are all reported, sorted by `Display`.
#[test]
fn req_dsl_015_load_mixed_errors_are_sorted_by_display() {
    let r = def_registry();
    let errs = errors_of(
        &r,
        vec![
            node("native.t.zzz", 1),
            node_declaring(GAMMA, 1, &["5"], &[]),
            node(ALPHA, 7),
            node("native.t.aaa", 1),
        ],
    );
    assert_eq!(errs.len(), 4, "{errs:?}");
    let shown = texts(&errs);
    let mut sorted = shown.clone();
    sorted.sort();
    assert_eq!(shown, sorted, "sorted by Display");
    assert!(errs.contains(&NativeError::Unknown(key("native.t.zzz", 1))));
    assert!(errs.contains(&NativeError::Unknown(key("native.t.aaa", 1))));
    assert!(errs.contains(&NativeError::Unknown(key(ALPHA, 7))));
    assert!(
        errs.iter()
            .any(|e| matches!(e, NativeError::UndeclaredAffect { .. }))
    );
}

/// REQ-DSL-015: natives nested in control-flow bodies are found (and counted) wherever they sit.
#[test]
fn req_dsl_015_load_finds_nested_natives() {
    let r = def_registry();
    let nested = json!({
        "op": "MAY",
        "player": {"players": "ALL_PLAYERS"},
        "body": [
            draw_instruction(),
            {"op": "MAY", "player": {"players": "ALL_PLAYERS"}, "body": [node(BETA, 2)]}
        ]
    });
    let u = load(&r, vec![node(ALPHA, 1), nested]).expect("loads");
    assert_eq!(pairs(&u), vec![(key(ALPHA, 1), 1), (key(BETA, 2), 1)]);
    // An unknown one at depth is rejected.
    let bad = json!({
        "op": "MAY",
        "player": {"players": "ALL_PLAYERS"},
        "body": [{"op": "MAY", "player": {"players": "ALL_PLAYERS"}, "body": [node("native.t.deep", 1)]}]
    });
    assert_eq!(
        errors_of(&r, vec![bad]),
        vec![NativeError::Unknown(key("native.t.deep", 1))]
    );
}

fn may_chain(levels: usize, leaf: Value) -> Value {
    let mut v = leaf;
    for _ in 0..levels {
        v = json!({"op": "MAY", "player": {"players": "ALL_PLAYERS"}, "body": [v]});
    }
    v
}

/// The largest chain the typed definition accepts (found by trying, from the DSL depth budget).
fn deepest_chain_def(leaf: Value) -> (usize, CardDefinitionDSL) {
    for levels in (1..=62usize).rev() {
        let doc = card_json(&[vec![vec![may_chain(levels, leaf.clone())]]]);
        if let Ok(def) = serde_json::from_value::<CardDefinitionDSL>(doc) {
            return (levels, def);
        }
    }
    panic!("no chain decodes");
}

/// REQ-DSL-015: a native at the bottom of the deepest nesting the typed definition allows is
/// found. The typed API cannot nest beyond the DSL depth budget (it rejects deeper JSON when
/// decoding), so the "any depth, no stack overflow" clause is exercised at that maximum; the
/// walk is also run on a run of the same shape repeated many times wide.
#[test]
fn req_dsl_015_load_walks_the_deepest_typed_nesting() {
    let r = def_registry();
    let (levels, def) = deepest_chain_def(node(BETA, 2));
    assert!(
        levels >= 20,
        "the budget allows a deep chain (got {levels})"
    );
    let u = r.check_definition(&def).expect("loads");
    assert_eq!(pairs(&u), vec![(key(BETA, 2), 1)]);
    let (_, def) = deepest_chain_def(node("native.t.bottom", 3));
    assert_eq!(
        r.check_definition(&def).expect_err("rejected"),
        vec![NativeError::Unknown(key("native.t.bottom", 3))]
    );
    // Wide: many natives in one ability, each counted.
    let many: Vec<Value> = (0..500).map(|_| node(ALPHA, 1)).collect();
    let u = load(&r, many).expect("loads");
    assert_eq!(u.get(&key(ALPHA, 1)), 500);
}

/// REQ-DSL-015, REQ-CORE-006: the result depends only on the definition and the registry: it is
/// repeatable, ignores the `definitionHash`, and does not change the definition.
#[test]
fn req_dsl_015_load_is_pure_and_ignores_the_hash() {
    let r = def_registry();
    let mut def = def_of(vec![node(ALPHA, 1), node("native.t.nothing", 1)]);
    let first = r.check_definition(&def);
    assert_eq!(first, r.check_definition(&def));
    let before = def.clone();
    def.definition_hash = "ff".repeat(32);
    let second = r.check_definition(&def);
    assert_eq!(first, second);
    def.definition_hash = before.definition_hash.clone();
    assert_eq!(def, before);
    // A clone of the registry answers the same.
    assert_eq!(r.clone().check_definition(&def), first);
}
