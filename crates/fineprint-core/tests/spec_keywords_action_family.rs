// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests of the keyword actions (REQ-DSL-014, REQ-DOC-001; SRS 14.4.5, 14.7; CR 701):
//! every one of the 71 keyword actions of the bundled `RulesVocabulary` resolves to exactly one
//! implementation (an existing DSL instruction or an action macro); the 35 action macros carry
//! their CR references and parameters, refuse bad input with the pinned errors (R12), expand to
//! the pinned shapes, round-trip and are deterministic.
//!
//! Black-box: written from the #75 FP-073 Independent Tester brief only (its pinned contract).
//! CR text: CR-2026-11-06 as quoted in that brief. Synthetic ability ids and selectors only
//! (R5). Property and hostile runs are seeded deterministic `SplitMix64` loops (the crate has
//! no proptest dev-dependency). No `.pzl` scenario: the macros only emit AST; executing them
//! is not part of this unit.

#[path = "spec_keywords_action_family_support.rs"]
mod support;

use std::collections::BTreeSet;

use fineprint_core::keywords::{
    ACTION_IDS, ACTION_MACRO_IDS, ActionImpl, ActionMacro, KeywordError, KeywordRegistry,
    ParamSpec, action_impl, action_macro, expand_action,
};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Map, Value, json};
use support::*;

fn vocab() -> &'static RulesVocabulary {
    RulesVocabulary::bundled().expect("bundled vocabulary loads")
}

fn mac(id: &str) -> &'static ActionMacro {
    action_macro(id).unwrap_or_else(|| panic!("{id} has an action macro"))
}

fn params_of(id: &str) -> Vec<(&'static str, bool)> {
    let specs: &[ParamSpec] = mac(id).params;
    specs.iter().map(|p| (p.name, p.required)).collect()
}

// =============================================================================================
// A. Resolution (REQ-DSL-014 acceptance criterion; SRS 14.4.5)
// =============================================================================================

/// REQ-DSL-014 (A1; CR 701.2 to 701.72): `ACTION_IDS` is the set of vocabulary keyword-action
/// ids (71, ACTIVATE 701.2 first to ASSIMILATE 701.72 last), strictly ascending in byte order.
#[test]
fn req_dsl_014_a1_action_ids_are_the_vocabulary_actions() {
    let v = vocab();
    assert_eq!(v.keyword_actions.len(), 71, "71 vocabulary keyword actions");
    let first = v.keyword_actions.first().expect("first");
    let last = v.keyword_actions.last().expect("last");
    assert_eq!(
        (first.id.as_str(), first.rule_ref.as_str()),
        ("ACTIVATE", "701.2")
    );
    assert_eq!(
        (last.id.as_str(), last.rule_ref.as_str()),
        ("ASSIMILATE", "701.72")
    );

    let vocab_ids: BTreeSet<&str> = v.keyword_actions.iter().map(|k| k.id.as_str()).collect();
    let ids: BTreeSet<&str> = ACTION_IDS.iter().copied().collect();
    assert_eq!(ACTION_IDS.len(), 71, "71 ids");
    assert_eq!(ids, vocab_ids, "ACTION_IDS equals the vocabulary as a set");
    for w in ACTION_IDS.windows(2) {
        assert!(
            w[0].as_bytes() < w[1].as_bytes(),
            "strictly ascending: {} then {}",
            w[0],
            w[1]
        );
    }
}

/// REQ-DSL-014 (A2; SRS 14.4.5): every vocabulary action resolves to the pinned table: 36
/// direct instructions, 35 macros under their own id.
#[test]
fn req_dsl_014_a2_every_action_resolves_to_the_pinned_implementation() {
    assert_eq!(DIRECT.len() + MACROS.len(), 71);
    for k in &vocab().keyword_actions {
        assert!(action_impl(&k.id).is_some(), "{} resolves", k.id);
    }
    for (id, op) in DIRECT {
        assert_eq!(
            action_impl(id),
            Some(ActionImpl::Instruction(op)),
            "{id} maps to {op}"
        );
    }
    for id in MACROS {
        assert_eq!(
            action_impl(id),
            Some(ActionImpl::Macro(id)),
            "{id} is a macro"
        );
    }
}

/// REQ-DSL-014 (A3; SRS 14.4.5 "exactly one instruction or macro"): each action is exactly one
/// variant; `ACTION_MACRO_IDS` is the 35 ids, ascending, disjoint from the direct ids; ops are
/// real instruction names and distinct; macros exist only for macro ids.
#[test]
fn req_dsl_014_a3_exactly_one_implementation_per_action() {
    assert_eq!(
        ACTION_MACRO_IDS.to_vec(),
        MACROS.to_vec(),
        "the 35 macro ids"
    );
    for w in ACTION_MACRO_IDS.windows(2) {
        assert!(
            w[0].as_bytes() < w[1].as_bytes(),
            "ascending: {} {}",
            w[0],
            w[1]
        );
    }
    let direct: BTreeSet<&str> = DIRECT.iter().map(|(id, _)| *id).collect();
    let macros: BTreeSet<&str> = ACTION_MACRO_IDS.iter().copied().collect();
    assert!(
        direct.is_disjoint(&macros),
        "direct and macro ids are disjoint"
    );

    let mut ops = BTreeSet::new();
    let mut n_instr = 0;
    let mut n_macro = 0;
    for id in ACTION_IDS {
        match action_impl(id) {
            Some(ActionImpl::Instruction(op)) => {
                n_instr += 1;
                assert!(
                    Instruction::NAMES.contains(&op),
                    "{id}: {op} is an instruction"
                );
                assert!(ops.insert(op), "{id}: op {op} shared with another action");
                assert!(!macros.contains(id), "{id} is not also a macro");
                assert!(
                    action_macro(id).is_none(),
                    "{id}: no macro for a direct action"
                );
            }
            Some(ActionImpl::Macro(m)) => {
                n_macro += 1;
                assert_eq!(m, *id, "{id}: macro under its own id");
                assert!(ACTION_MACRO_IDS.contains(&m), "{id}: in ACTION_MACRO_IDS");
                assert!(action_macro(m).is_some(), "{id}: action_macro is Some");
                assert!(!direct.contains(id), "{id} is not also direct");
            }
            None => panic!("{id} does not resolve"),
        }
    }
    assert_eq!((n_instr, n_macro), (36, 35));
    assert_eq!(ops.len(), 36, "36 distinct ops");
}

/// REQ-DSL-014 (A4; R12): ids outside the 71 resolve to nothing, including near misses and
/// 1000 seeded random strings.
#[test]
fn req_dsl_014_a4_unknown_ids_resolve_to_none() {
    let fixed = ["FLYING", "FIRST_STRIKE", "", "scry", "SCRY ", "701.22"];
    for id in fixed {
        assert_eq!(action_impl(id), None, "{id:?}");
        assert!(action_macro(id).is_none(), "{id:?}");
    }
    let mut g = Gen::new(0x75a4);
    let mut tried = 0;
    while tried < 1000 {
        let s = match g.below(3) {
            0 => g.string(24),
            1 => {
                // A near miss: a real id with a mutation.
                let base = g.pick(ACTION_IDS);
                match g.below(3) {
                    0 => format!("{base}_"),
                    1 => base.to_lowercase(),
                    _ => format!(" {base}"),
                }
            }
            _ => String::from_utf8_lossy(&g.bytes(16)).into_owned(),
        };
        if ACTION_IDS.contains(&s.as_str()) {
            continue;
        }
        tried += 1;
        assert_eq!(action_impl(&s), None, "{s:?}");
        assert!(action_macro(&s).is_none(), "{s:?}");
    }
}

/// REQ-DSL-014, REQ-DOC-001 (A5; SRS 14.7 "each macro carries its CR reference"): id, name and
/// cr_ref match the vocabulary; cr_rules are `cr_ref` plus one lowercase letter, distinct, and
/// hold the pinned sub-rules (CR 701.22a, 701.25a, 701.29a, 701.16a, 701.37a, 701.39a,
/// 701.41a, 701.46a, 701.63a, 701.66a, 701.59a, 701.70a, 701.61a, 701.62a, 701.64a, 701.35a,
/// 701.43a, 701.65a, 701.72a, 701.60a, 701.55a, 701.10a-e, 701.11a).
#[test]
fn req_dsl_014_a5_macro_metadata_and_cr_rules() {
    for id in MACROS {
        let m = mac(id);
        let k = vocab()
            .keyword_action(id)
            .unwrap_or_else(|| panic!("{id} in vocab"));
        assert_eq!(m.id, id);
        assert_eq!(m.name, k.name, "{id}: name");
        assert_eq!(m.cr_ref, k.rule_ref, "{id}: cr_ref");
        assert!(!m.cr_rules.is_empty(), "{id}: cr_rules non-empty");
        let mut seen = BTreeSet::new();
        for r in m.cr_rules {
            let tail = r
                .strip_prefix(m.cr_ref)
                .unwrap_or_else(|| panic!("{id}: {r} starts with {}", m.cr_ref));
            let b = tail.as_bytes();
            assert!(
                b.len() == 1 && b[0].is_ascii_lowercase(),
                "{id}: {r} is cr_ref + one lowercase letter"
            );
            assert!(seen.insert(*r), "{id}: {r} repeated");
        }
        for want in pinned_rules(id) {
            assert!(m.cr_rules.contains(want), "{id}: cr_rules has {want}");
        }
    }
}

/// REQ-DSL-014 (A6): each macro's params have exactly the pinned names and required flags.
#[test]
fn req_dsl_014_a6_macro_params_match_the_table() {
    for id in MACROS {
        let got: std::collections::BTreeMap<&str, bool> = params_of(id).into_iter().collect();
        assert_eq!(got.len(), params_of(id).len(), "{id}: param names distinct");
        let want: std::collections::BTreeMap<&str, bool> =
            param_table(id).iter().copied().collect();
        assert_eq!(got, want, "{id}: params (name -> required)");
    }
}

// =============================================================================================
// B. Errors (R12: never a panic)
// =============================================================================================

/// REQ-DSL-014 (B1): direct actions, non-actions and wrong case are `UnknownKeyword` for
/// `expand_action`, with or without params.
#[test]
fn req_dsl_014_b1_non_macro_keywords_are_unknown() {
    let mut kws: Vec<&str> = DIRECT.iter().map(|(id, _)| *id).collect();
    kws.extend(["FLYING", "", "scry"]);
    for kw in kws {
        for params in [None, Some(json!({})), Some(json!({"n": 1}))] {
            assert_eq!(
                run(kw, params.clone()),
                Err(KeywordError::UnknownKeyword(kw.to_owned())),
                "{kw:?} {params:?}"
            );
        }
    }
}

/// REQ-DSL-014 (B2): a macro without params refuses any given param and accepts `None` or `{}`.
#[test]
fn req_dsl_014_b2_no_param_macros_refuse_extra_params() {
    let no_param: Vec<&str> = MACROS
        .iter()
        .copied()
        .filter(|id| param_table(id).is_empty())
        .collect();
    assert_eq!(
        no_param.len(),
        13,
        "9 native + INVESTIGATE, RECRUIT, MANIFEST_DREAD, FORAGE"
    );
    for id in no_param {
        ok(id, None);
        ok(id, Some(json!({})));
        assert_unknown(&run(id, Some(json!({"bogus": 1}))), &["bogus"], id);
        assert_unknown(
            &run(id, Some(json!({"zz": 1, "aa": {"ref": "SELF"}}))),
            &["zz", "aa"],
            id,
        );
        assert_unknown(&run(id, Some(json!({"n": 2}))), &["n"], id);
    }
}

/// REQ-DSL-014 (B3): a missing required param is `MissingParam` naming the first required param
/// in declaration order; an unknown param is refused before a missing one.
#[test]
fn req_dsl_014_b3_missing_required_params() {
    // Pinned declaration orders.
    let first_req = |id: &str| params_of(id).into_iter().find(|p| p.1).map(|p| p.0);
    assert_eq!(first_req("EARTHBEND"), Some("n"));
    assert_eq!(first_req("DOUBLE"), Some("what"));
    assert_eq!(first_req("TRIPLE"), Some("what"));
    assert_eq!(first_req("FACE_A_VILLAINOUS_CHOICE"), Some("optionA"));
    let ea = params_of("EARTHBEND");
    let pos = |v: &[(&str, bool)], n: &str| v.iter().position(|p| p.0 == n).expect("param");
    assert!(
        pos(&ea, "n") < pos(&ea, "objects"),
        "EARTHBEND: n before objects"
    );
    let fv = params_of("FACE_A_VILLAINOUS_CHOICE");
    assert!(
        pos(&fv, "optionA") < pos(&fv, "optionB"),
        "optionA before optionB"
    );

    let mut checked = 0;
    for id in MACROS {
        let Some(req) = first_req(id) else { continue };
        checked += 1;
        assert_missing(&run(id, None), req, id);
        assert_missing(&run(id, Some(json!({}))), req, id);
        assert_unknown(
            &run(id, Some(json!({"bogus_extra": 1}))),
            &["bogus_extra"],
            id,
        );
    }
    assert_eq!(checked, 19, "19 macros have a required param");

    // The second required param is reported once the first is present.
    assert_missing(
        &run("EARTHBEND", Some(json!({"n": 2}))),
        "objects",
        "EARTHBEND",
    );
    assert_missing(
        &run("FATESEAL", Some(json!({"n": 2}))),
        "opponent",
        "FATESEAL",
    );
    assert_missing(
        &run(
            "FACE_A_VILLAINOUS_CHOICE",
            Some(json!({"optionA": [shuffle_instr()]})),
        ),
        "optionB",
        "FACE_A_VILLAINOUS_CHOICE",
    );
}

/// Include optional counts explicitly in the boundary and variation checks.
/// Keep the ordinary parameter generator testing omission (CR 701.55a, CR 701.55c).
fn counted_params(id: &str, n: u64) -> Option<Value> {
    let mut params = obj(valid_params(id, n));
    params.insert("n".into(), json!(n));
    Some(Value::Object(params))
}

/// REQ-DSL-014 (B4; CR 701.22b, 701.25c, 701.63b: N of 0 does nothing, so 0 is refused): every
/// `n` accepts 1, 2, 7 and 2^53 - 1 and refuses 0, 2^53, 2^64 - 1, -1, 1.5 and non-integers.
#[test]
fn req_dsl_014_b4_n_bounds_and_shape() {
    assert_eq!(
        N_IDS.iter().copied().collect::<BTreeSet<_>>(),
        MACROS
            .iter()
            .copied()
            .filter(|id| param_table(id).iter().any(|p| p.0 == "n"))
            .collect::<BTreeSet<_>>()
    );
    let good = [1u64, 2, 7, MAX_SAFE];
    let bad: Vec<Value> = vec![
        json!(0),
        json!(MAX_SAFE + 1),
        json!(u64::MAX),
        json!(-1),
        serde_json::from_str("1.5").expect("float"),
        json!("2"),
        json!(true),
        Value::Null,
        json!([2]),
        json!({"LITERAL": 2}),
    ];
    for id in N_IDS {
        for n in good {
            let r = ok(id, counted_params(id, n));
            check_shape(id, &obj(counted_params(id, n)), &r);
        }
        for b in &bad {
            let mut p = obj(valid_params(id, 2));
            p.insert("n".into(), b.clone());
            assert_bad(
                &run(id, Some(Value::Object(p))),
                "n",
                &format!("{id} n={b}"),
            );
        }
    }
}

/// The DSL-refused selector values of B5.
fn refused_values() -> Vec<Value> {
    vec![
        json!(5),
        json!("x"),
        json!([]),
        json!({"ref": "NO_SUCH_REF"}),
        json!({}),
    ]
}

/// REQ-DSL-014 (B5; R12): a selector or player param the DSL decoder refuses is `BadParam`
/// naming that param.
#[test]
fn req_dsl_014_b5_refused_selectors_are_bad_params() {
    // (macro, param, base params, decoder is a player selector?)
    let mut cases: Vec<(&str, &str, Map<String, Value>, bool)> = Vec::new();
    for id in MACROS {
        for &(param, _) in param_table(id) {
            let player = match param {
                "objects" | "quality" => false,
                "player" | "opponent" => true,
                _ => continue,
            };
            let mut base = obj(valid_params(id, 2));
            if id == "DOUBLE" && param == "player" {
                // `player` belongs to the LIFE form (CR 701.10d).
                base = obj(Some(json!({"what": "LIFE"})));
            }
            cases.push((id, param, base, player));
        }
    }
    assert_eq!(cases.len(), 18, "selector and player params in the table");
    let mut asserted = 0;
    for (id, name, base, player) in cases {
        for v in refused_values() {
            let refused = if player {
                serde_json::from_value::<PlayerSelectorAST>(v.clone()).is_err()
            } else {
                serde_json::from_value::<ObjectSelectorAST>(v.clone()).is_err()
            };
            if !refused {
                continue;
            }
            asserted += 1;
            let mut p = base.clone();
            p.insert(name.into(), v.clone());
            assert_bad(
                &run(id, Some(Value::Object(p))),
                name,
                &format!("{id} {name}={v}"),
            );
        }
    }
    assert!(asserted > 0, "at least one refused value per run");
}

/// REQ-DSL-014 (B6; CR 701.10d, 701.10e, 701.11a): DOUBLE and TRIPLE conditional params.
#[test]
fn req_dsl_014_b6_double_triple_conditionals() {
    for id in ["DOUBLE", "TRIPLE"] {
        assert_missing(&run(id, Some(json!({"objects": rf("SELF")}))), "what", id);
        for w in [
            json!("MANA"),
            json!("DAMAGE"),
            json!("power"),
            json!(5),
            Value::Null,
        ] {
            assert_bad(
                &run(id, Some(json!({"what": w, "objects": rf("SELF")}))),
                "what",
                &format!("{id} what={w}"),
            );
        }
        for w in PT_WHATS {
            assert_missing(&run(id, Some(json!({"what": w}))), "objects", id);
        }
    }
    // CR 701.11a: TRIPLE has only P/T forms.
    assert_bad(
        &run("TRIPLE", Some(json!({"what": "LIFE"}))),
        "what",
        "TRIPLE LIFE",
    );
    assert_bad(
        &run(
            "TRIPLE",
            Some(json!({"what": "COUNTERS", "objects": rf("SELF")})),
        ),
        "what",
        "TRIPLE COUNTERS",
    );
    // P/T forms refuse kind and player.
    for w in PT_WHATS {
        assert_bad(
            &run(
                "DOUBLE",
                Some(json!({"what": w, "objects": rf("SELF"), "kind": "+1/+1"})),
            ),
            "kind",
            w,
        );
        assert_bad(
            &run(
                "DOUBLE",
                Some(json!({"what": w, "objects": rf("SELF"), "player": rf("CONTROLLER")})),
            ),
            "player",
            w,
        );
    }
    // CR 701.10d: LIFE refuses objects, kind, duration.
    for (k, v) in [
        ("objects", rf("SELF")),
        ("kind", json!("+1/+1")),
        ("duration", json!({"kind": "UNTIL_END_OF_TURN"})),
    ] {
        let mut p = Map::new();
        p.insert("what".into(), json!("LIFE"));
        p.insert(k.into(), v);
        assert_bad(&run("DOUBLE", Some(Value::Object(p))), k, "DOUBLE LIFE");
    }
    // CR 701.10e: COUNTERS refuses player and duration; needs a non-empty string kind.
    let counters = || {
        let mut p = Map::new();
        p.insert("what".into(), json!("COUNTERS"));
        p.insert("objects".into(), rf("SELF"));
        p.insert("kind".into(), json!("+1/+1"));
        p
    };
    for (k, v) in [
        ("player", rf("CONTROLLER")),
        ("duration", json!({"kind": "UNTIL_END_OF_TURN"})),
    ] {
        let mut p = counters();
        p.insert(k.into(), v);
        assert_bad(&run("DOUBLE", Some(Value::Object(p))), k, "DOUBLE COUNTERS");
    }
    let mut p = counters();
    p.remove("kind");
    assert_missing(
        &run("DOUBLE", Some(Value::Object(p))),
        "kind",
        "DOUBLE COUNTERS",
    );
    for k in [json!(""), json!(5)] {
        let mut p = counters();
        p.insert("kind".into(), k.clone());
        assert_bad(
            &run("DOUBLE", Some(Value::Object(p))),
            "kind",
            &format!("kind={k}"),
        );
    }
}

/// REQ-DSL-014 (B7; CR 701.55a): villainous-choice options must be non-empty arrays of valid
/// instructions.
#[test]
fn req_dsl_014_b7_villainous_choice_options_are_checked() {
    let id = "FACE_A_VILLAINOUS_CHOICE";
    let bad_option = |v: &Value| norm_instr(v).is_none();
    assert!(bad_option(&json!({"op": "NO_SUCH_OP"})));
    assert!(bad_option(&json!(5)));
    let bads = vec![
        json!([]),
        shuffle_instr(),
        json!(5),
        json!("SHUFFLE"),
        json!({}),
        json!([{"op": "NO_SUCH_OP"}]),
        json!([shuffle_instr(), 5]),
        json!([shuffle_instr(), {"op": "SHUFFLE"}]),
    ];
    for k in ["optionA", "optionB"] {
        for b in &bads {
            let mut p = obj(valid_params(id, 2));
            p.insert(k.into(), b.clone());
            assert_bad(&run(id, Some(Value::Object(p))), k, &format!("{k}={b}"));
        }
    }
}

/// REQ-DSL-014 (B8; R12): seeded hostile params never panic; every `Ok` round-trips (D).
#[test]
fn req_dsl_014_b8_hostile_params_never_panic() {
    let mut oks = 0u32;
    let mut errs = 0u32;
    for seed in SEEDS {
        let mut g = Gen::new(seed);
        for id in MACROS {
            for _ in 0..40 {
                let mut p = Map::new();
                for &(name, _) in param_table(id) {
                    if g.chance(1, 5) {
                        continue;
                    }
                    let v = g.hostile(3);
                    p.insert(name.to_owned(), v);
                }
                if g.chance(1, 4) {
                    let k = g.key();
                    let v = g.hostile(2);
                    p.insert(k, v);
                }
                let params = if p.is_empty() && g.chance(1, 2) {
                    None
                } else {
                    Some(Value::Object(p))
                };
                let k = inst(id, params);
                match expand_action(&k) {
                    Ok(r) => {
                        oks += 1;
                        check_d(&k, &r);
                    }
                    Err(e) => {
                        errs += 1;
                        // Never UnknownKeyword or DuplicateMacro for a macro id.
                        assert!(
                            !matches!(
                                e,
                                KeywordError::UnknownKeyword(_) | KeywordError::DuplicateMacro(_)
                            ),
                            "{id}: {e:?}"
                        );
                    }
                }
            }
        }
    }
    assert!(
        oks > 0 && errs > 0,
        "both outcomes reached: {oks} ok, {errs} err"
    );
}

// =============================================================================================
// C. Expansion shapes
// =============================================================================================

/// REQ-DSL-014 (C1; CR 701.2, 701.33, 701.45, 701.48, 701.51, 701.31, 701.52, 701.32, 701.56,
/// 701.4, 701.30, 701.69): the NATIVE group is one NATIVE_EFFECT `native.action.<id>` v1.
#[test]
fn req_dsl_014_c1_native_group() {
    let mut ids = BTreeSet::new();
    for id in NATIVE_NO_PARAM {
        for params in [None, Some(json!({}))] {
            let r = ok(id, params.clone());
            check_native(id, &obj(params), &r, id);
        }
        ids.insert(format!("native.action.{}", id.to_lowercase()));
    }
    // The selector values used here are DSL normal forms, so "as given" and "normalized" agree.
    for v in [bare_sel(), rf("SELF")] {
        assert_eq!(norm_obj(&v).as_ref(), Some(&v), "normal form {v}");
    }
    for r in PLAYER_REFS {
        assert_eq!(norm_player(&rf(r)), Some(rf(r)), "normal form {r}");
    }
    for q in [bare_sel(), rf("SELF")] {
        let p = json!({ "quality": q });
        let r = ok("BEHOLD", Some(p.clone()));
        check_native("BEHOLD", &obj(Some(p)), &r, "BEHOLD");
    }
    for p in [None, Some(json!({}))] {
        let r = ok("CLASH", p.clone());
        check_native("CLASH", &obj(p), &r, "CLASH");
    }
    for o in PLAYER_REFS {
        let p = json!({"opponent": rf(o)});
        let r = ok("CLASH", Some(p.clone()));
        check_native("CLASH", &obj(Some(p)), &r, "CLASH");
    }
    for o in [rf("SELF"), bare_sel()] {
        let p = json!({ "objects": o });
        let r = ok("HEAL", Some(p.clone()));
        check_native("HEAL", &obj(Some(p)), &r, "HEAL");
    }
    for id in ["BEHOLD", "CLASH", "HEAL"] {
        ids.insert(format!("native.action.{}", id.to_lowercase()));
    }
    assert_eq!(ids.len(), 12, "12 distinct native ids");
    assert!(ids.contains("native.action.roll_to_visit_your_attractions"));
}

/// REQ-DSL-014 (C2): each COMPOSED macro with its base params has the pinned ops and strings
/// (CR 701.22a, 701.25a, 701.29a, 701.35a, 701.37a, 701.39a, 701.41a, 701.43a, 701.46a,
/// 701.70a, 701.62a, 701.63a, 701.64a, 701.60a, 701.65a, 701.66a, 701.72a, 701.59a, 701.61a,
/// 701.55a).
#[test]
fn req_dsl_014_c2_composed_shapes() {
    for id in MACROS {
        if NATIVE.contains(&id) {
            continue;
        }
        let p = valid_params(id, 2);
        let r = ok(id, p.clone());
        check_shape(id, &obj(p), &r);
    }
}

/// REQ-DSL-014 (C2; CR 701.22a, 701.25a, 701.29a, 701.37a, 701.39a, 701.41a, 701.46a, 701.63a,
/// 701.66a, 701.59a): n appears, and n = 1, 2, 7 give three different expansions.
#[test]
fn req_dsl_014_c2_n_appears_and_matters() {
    for id in N_IDS {
        let rs: Vec<Vec<Instruction>> = [1u64, 2, 7]
            .iter()
            .map(|&n| {
                let r = ok(id, counted_params(id, n));
                assert!(has_number(&Value::Array(vals(&r)), n), "{id}: {n} appears");
                r
            })
            .collect();
        assert_ne!(rs[0], rs[1], "{id}: n=1 vs n=2");
        assert_ne!(rs[0], rs[2], "{id}: n=1 vs n=7");
        assert_ne!(rs[1], rs[2], "{id}: n=2 vs n=7");
    }
}

/// REQ-DSL-014 (C2; CR 701.55a): the villainous choice is one CHOOSE_MODE (min 1, max 1) with
/// option A then option B; the two option instructions decode as DSL instructions.
#[test]
fn req_dsl_014_c2_villainous_choice_modes() {
    assert!(norm_instr(&shuffle_instr()).is_some(), "SHUFFLE decodes");
    assert!(norm_instr(&draw_instr()).is_some(), "DRAW decodes");
    let id = "FACE_A_VILLAINOUS_CHOICE";
    let p = valid_params(id, 2);
    let r = ok(id, p.clone());
    check_shape(id, &obj(p), &r);
    // Swapped options swap the modes.
    let swapped = json!({"optionA": [draw_instr()], "optionB": [shuffle_instr()]});
    let r2 = ok(id, Some(swapped.clone()));
    check_shape(id, &obj(Some(swapped)), &r2);
    assert_ne!(r, r2, "option order matters");
}

/// REQ-DSL-014 (C3; CR 701.16a): INVESTIGATE is exactly one CREATE_PREDEFINED_TOKEN Clue.
#[test]
fn req_dsl_014_c3_investigate_creates_a_clue() {
    for p in [None, Some(json!({}))] {
        let r = ok("INVESTIGATE", p.clone());
        check_shape("INVESTIGATE", &obj(p), &r);
        assert_eq!(r.len(), 1);
    }
}

/// REQ-DSL-014 (C4; CR 701.11a, 613.4c via 701.11a): DOUBLE and TRIPLE P/T forms create a
/// MODIFY_PT continuous effect, until end of turn by default; the three forms differ.
#[test]
fn req_dsl_014_c4_double_triple_power_toughness() {
    for id in ["DOUBLE", "TRIPLE"] {
        let mut forms = Vec::new();
        for w in PT_WHATS {
            let p = json!({"what": w, "objects": rf("SELF")});
            let r = ok(id, Some(p.clone()));
            check_shape(id, &obj(Some(p)), &r);
            assert!(
                text(&r).contains("UNTIL_END_OF_TURN"),
                "{id} {w}: default duration"
            );
            let p2 = json!({
                "what": w,
                "objects": rf("SELF"),
                "duration": {"kind": "UNTIL_YOUR_NEXT_TURN"}
            });
            let r2 = ok(id, Some(p2.clone()));
            check_shape(id, &obj(Some(p2)), &r2);
            let t2 = text(&r2);
            assert!(
                t2.contains("UNTIL_YOUR_NEXT_TURN"),
                "{id} {w}: given duration"
            );
            assert!(
                !t2.contains("UNTIL_END_OF_TURN"),
                "{id} {w}: default replaced"
            );
            forms.push(r);
        }
        assert_ne!(forms[0], forms[1], "{id}: POWER vs TOUGHNESS");
        assert_ne!(forms[0], forms[2], "{id}: POWER vs POWER_AND_TOUGHNESS");
        assert_ne!(forms[1], forms[2], "{id}: TOUGHNESS vs POWER_AND_TOUGHNESS");
    }
}

/// REQ-DSL-014 (C4; CR 701.10d): DOUBLE LIFE gains or loses life; the player defaults to the
/// controller and a given player appears.
#[test]
fn req_dsl_014_c4_double_life() {
    let p = json!({"what": "LIFE"});
    let r = ok("DOUBLE", Some(p.clone()));
    check_shape("DOUBLE", &obj(Some(p)), &r);
    assert!(text(&r).contains("CONTROLLER"));
    for pl in PLAYER_REFS {
        let p = json!({"what": "LIFE", "player": rf(pl)});
        let r = ok("DOUBLE", Some(p.clone()));
        check_shape("DOUBLE", &obj(Some(p)), &r);
        assert!(text(&r).contains(pl), "player {pl} appears");
    }
}

/// REQ-DSL-014 (C4; CR 701.10e): DOUBLE COUNTERS puts counters of the given kind.
#[test]
fn req_dsl_014_c4_double_counters() {
    for k in COUNTER_KINDS {
        let p = json!({"what": "COUNTERS", "objects": rf("SELF"), "kind": k});
        let r = ok("DOUBLE", Some(p.clone()));
        check_shape("DOUBLE", &obj(Some(p)), &r);
        assert!(ops(&r).iter().any(|o| o == "PUT_COUNTERS"));
        assert!(text(&r).contains(k), "kind {k} appears");
    }
}

/// REQ-DSL-014 (C5; CR 701.43a, 701.64a, 701.63a, 701.22a, 701.25a, 701.10d, 701.55a): absent
/// optional objects default to SELF, absent optional player to CONTROLLER; a given value
/// appears.
#[test]
fn req_dsl_014_c5_defaults_and_overrides() {
    let given = rf("ACTIVE_PLAYER");
    for (id, base) in [
        ("EXERT", None),
        ("HARNESS", None),
        ("ENDURE", Some(json!({"n": 2}))),
    ] {
        let r = ok(id, base.clone());
        assert!(text(&r).contains("SELF"), "{id}: default objects SELF");
        if norm_obj(&given).is_some() {
            let mut p = obj(base.clone());
            p.insert("objects".into(), given.clone());
            let r = ok(id, Some(Value::Object(p)));
            assert!(
                text(&r).contains("ACTIVE_PLAYER"),
                "{id}: given objects appear"
            );
        }
    }
    for (id, base) in [
        ("SCRY", json!({"n": 2})),
        ("SURVEIL", json!({"n": 2})),
        ("DOUBLE", json!({"what": "LIFE"})),
        (
            "FACE_A_VILLAINOUS_CHOICE",
            json!({"optionA": [shuffle_instr()], "optionB": [draw_instr()]}),
        ),
    ] {
        let r = ok(id, Some(base.clone()));
        assert!(
            text(&r).contains("CONTROLLER"),
            "{id}: default player CONTROLLER"
        );
        let mut p = obj(Some(base));
        p.insert("player".into(), given.clone());
        let r = ok(id, Some(Value::Object(p)));
        assert!(
            text(&r).contains("ACTIVE_PLAYER"),
            "{id}: given player appears"
        );
    }
}

// =============================================================================================
// D, E. Round trip, determinism, property
// =============================================================================================

/// REQ-DSL-014 (D): every macro's base expansion is non-empty, deterministic and round-trips
/// through JSON and canonical bytes (checked by `ok` for every successful expansion here).
#[test]
fn req_dsl_014_d_round_trip_and_determinism() {
    for id in MACROS {
        let p = valid_params(id, 7);
        let k = inst(id, p);
        let a = expand_action(&k).unwrap_or_else(|e| panic!("{id}: {e:?}"));
        check_d(&k, &a);
        let b = expand_action(&k.clone()).expect("again");
        assert_eq!(a, b, "{id}: deterministic");
    }
}

/// REQ-DSL-014 (E): 200 seeded random valid parameter sets per macro satisfy C and D.
#[test]
fn req_dsl_014_e_property_random_valid_params() {
    let mut g = Gen::new(0x75e0);
    for id in MACROS {
        for _ in 0..200 {
            let p = g.valid(id);
            let r = ok(id, p.clone());
            check_shape(id, &obj(p), &r);
        }
    }
}

// =============================================================================================
// F. Existing behaviour unchanged
// =============================================================================================

/// REQ-DSL-014 (F): the keyword-ability registry and the action surface are independent: no
/// registry id is an action id, and registry expansions are unchanged by `expand_action` calls.
#[test]
fn req_dsl_014_f_keyword_registry_unchanged() {
    let reg = KeywordRegistry::with_triggers();
    let ids = reg.ids();
    assert!(!ids.is_empty());
    for id in &ids {
        assert!(!ACTION_IDS.contains(id), "{id} is not a keyword action");
    }
    let expand_all = || -> Vec<_> { ids.iter().map(|id| reg.expand(&inst(id, None))).collect() };
    let before = expand_all();
    for id in MACROS {
        let _ = expand_action(&inst(id, valid_params(id, 3)));
    }
    for id in ACTION_IDS {
        let _ = expand_action(&inst(id, None));
    }
    let after = expand_all();
    assert_eq!(before, after, "registry expansions unchanged");
    assert!(
        before.iter().any(Result::is_ok),
        "some keyword abilities expand without params"
    );
    // And a fresh registry agrees.
    let fresh = KeywordRegistry::with_triggers();
    let again: Vec<_> = ids.iter().map(|id| fresh.expand(&inst(id, None))).collect();
    assert_eq!(before, again);
}
