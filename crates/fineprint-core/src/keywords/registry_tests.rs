// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the keyword macro registry API (REQ-DSL-014) and of its citation coverage
// (REQ-DOC-001): registration, deterministic iteration, parameter errors, multiplicity, fact
// merging, determinism and no panic on hostile parameters. Synthetic keyword instances only
// (R5).

use std::collections::BTreeMap;

use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::test_support::{expand, kw};
use super::{
    EVERGREEN_IDS, Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro,
    KeywordRegistry, Multiplicity, ParamKind, ParamSpec, register_evergreen,
};
use crate::combat::damage::Trample;

/// A synthetic test macro with one optional count parameter (R5: not a real keyword).
fn test_macro(id: &'static str) -> KeywordMacro {
    KeywordMacro {
        id,
        name: "Test Keyword",
        cr_ref: "702.2",
        cr_rules: &["702.2a"],
        params: &[ParamSpec {
            name: "n",
            kind: ParamKind::Count,
            required: false,
        }],
        multiplicity: Multiplicity::Independent,
        expand: |a: &KeywordArgs<'_>| {
            a.count("n")?;
            Ok(Expansion::default())
        },
    }
}

/// REQ-DSL-014: `new` is empty; `evergreen` registers exactly the nineteen ids, ascending, and
/// `ids`/`iter` are in ascending order.
#[test]
fn req_dsl_014_registry_contents_and_order() {
    let empty = KeywordRegistry::new();
    assert!(empty.ids().is_empty());
    assert_eq!(empty.iter().count(), 0);
    let reg = KeywordRegistry::evergreen();
    assert_eq!(EVERGREEN_IDS.len(), 19);
    let mut sorted = EVERGREEN_IDS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted,
        EVERGREEN_IDS.to_vec(),
        "EVERGREEN_IDS ascending, distinct"
    );
    assert_eq!(reg.ids(), EVERGREEN_IDS.to_vec());
    let iter_ids: Vec<&str> = reg.iter().map(|m| m.id).collect();
    assert_eq!(iter_ids, EVERGREEN_IDS.to_vec());
    for id in EVERGREEN_IDS {
        assert_eq!(reg.get(id).map(|m| m.id), Some(*id));
    }
    assert!(reg.get("NOT_A_KEYWORD").is_none());
}

/// REQ-DSL-014: registration order does not change iteration order.
#[test]
fn req_dsl_014_iteration_independent_of_registration_order() {
    let mut a = KeywordRegistry::new();
    let mut b = KeywordRegistry::new();
    for id in ["TEST_C", "TEST_A", "TEST_B"] {
        a.register(test_macro(id)).expect("register");
    }
    for id in ["TEST_B", "TEST_C", "TEST_A"] {
        b.register(test_macro(id)).expect("register");
    }
    assert_eq!(a.ids(), vec!["TEST_A", "TEST_B", "TEST_C"]);
    assert_eq!(a.ids(), b.ids());
}

/// REQ-DSL-014: a repeated id is DuplicateMacro and leaves the registry unchanged; registering
/// the evergreen family twice fails.
#[test]
fn req_dsl_014_duplicate_macro() {
    let mut reg = KeywordRegistry::new();
    reg.register(test_macro("TEST_KW")).expect("first");
    let mut other = test_macro("TEST_KW");
    other.name = "Other";
    assert_eq!(
        reg.register(other),
        Err(KeywordError::DuplicateMacro("TEST_KW".to_owned()))
    );
    assert_eq!(reg.get("TEST_KW").map(|m| m.name), Some("Test Keyword"));
    let mut reg = KeywordRegistry::evergreen();
    assert_eq!(
        register_evergreen(&mut reg),
        Err(KeywordError::DuplicateMacro("DEATHTOUCH".to_owned()))
    );
    assert_eq!(reg.ids().len(), 19);
}

/// REQ-DSL-014: the extension pattern: a later family registers on the same registry.
#[test]
fn req_dsl_014_extension_family() {
    let mut reg = KeywordRegistry::evergreen();
    reg.register(test_macro("TEST_FAMILY_KW")).expect("extend");
    assert_eq!(reg.ids().len(), 20);
    let e = reg
        .expand(&kw("test.any_1_1", "TEST_FAMILY_KW", json!({"n": 3})))
        .expect("expand");
    assert_eq!(e, Expansion::default());
}

/// REQ-DSL-014; SRS 14.7: every macro's id, name and cr_ref are its RulesVocabulary keyword
/// ability entry.
#[test]
fn req_dsl_014_macros_match_vocabulary() {
    let vocab = RulesVocabulary::bundled().expect("bundled vocab");
    for m in KeywordRegistry::evergreen().iter() {
        let k = vocab
            .keyword_ability(m.id)
            .unwrap_or_else(|| panic!("{} is not a vocab keyword ability", m.id));
        assert_eq!(k.name, m.name, "{}", m.id);
        assert_eq!(k.rule_ref, m.cr_ref, "{}", m.id);
    }
}

/// Whether `rule` is `cr_ref` or a sub-rule of it (`cr_ref` then one or two letters).
fn is_sub_rule(rule: &str, cr_ref: &str) -> bool {
    rule.strip_prefix(cr_ref).is_some_and(|rest| {
        !rest.is_empty() && rest.len() <= 2 && rest.bytes().all(|b| b.is_ascii_lowercase())
    })
}

/// REQ-DOC-001, REQ-DSL-014: every macro's cr_ref and cr_rules are non-empty, the rules are
/// sub-rules of cr_ref, and each has an entry in docs/cr-citations.json cited from this module.
#[test]
fn req_doc_001_every_macro_rule_is_indexed() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/cr-citations.json");
    let text = std::fs::read_to_string(&path).expect("read docs/cr-citations.json");
    let index: Value = serde_json::from_str(&text).expect("citation index JSON");
    let citations = &index["citations"];
    for m in KeywordRegistry::evergreen().iter() {
        assert!(!m.cr_ref.is_empty(), "{} cr_ref", m.id);
        assert!(!m.cr_rules.is_empty(), "{} cr_rules", m.id);
        for rule in std::iter::once(&m.cr_ref).chain(m.cr_rules.iter()) {
            if rule != &m.cr_ref {
                assert!(
                    is_sub_rule(rule, m.cr_ref),
                    "{}: {rule} under {}",
                    m.id,
                    m.cr_ref
                );
            }
            let locations = citations[*rule]["locations"]
                .as_array()
                .unwrap_or_else(|| panic!("{}: {rule} is not in the citation index", m.id));
            assert!(
                locations.iter().any(|l| l
                    .as_str()
                    .is_some_and(|s| s.starts_with("crates/fineprint-core/src/keywords/"))),
                "{}: {rule} is not cited from the keywords module",
                m.id
            );
        }
    }
}

/// REQ-DSL-014: an unregistered keyword is UnknownKeyword.
#[test]
fn req_dsl_014_unknown_keyword() {
    let reg = KeywordRegistry::evergreen();
    assert_eq!(
        reg.expand(&kw("test.any_1_1", "TEST_NOT_REGISTERED", Value::Null)),
        Err(KeywordError::UnknownKeyword(
            "TEST_NOT_REGISTERED".to_owned()
        ))
    );
    assert_eq!(
        KeywordRegistry::new().expand(&kw("test.any_1_1", "FLYING", Value::Null)),
        Err(KeywordError::UnknownKeyword("FLYING".to_owned()))
    );
}

/// REQ-DSL-014: any param on a no-param macro is UnknownParam; an undeclared param beside
/// declared ones is UnknownParam; empty params are fine.
#[test]
fn req_dsl_014_unknown_params() {
    let reg = KeywordRegistry::evergreen();
    for m in reg.iter().filter(|m| m.params.is_empty()) {
        let k = kw("test.any_1_1", m.id, json!({"extra": 1}));
        assert_eq!(
            reg.expand(&k),
            Err(KeywordError::UnknownParam {
                keyword: m.id.to_owned(),
                param: "extra".to_owned()
            }),
            "{}",
            m.id
        );
        let mut empty = kw("test.any_1_1", m.id, Value::Null);
        empty.params = Some(BTreeMap::new());
        assert!(reg.expand(&empty).is_ok(), "{} with empty params", m.id);
    }
    let k = kw(
        "test.warded_2_2",
        "WARD",
        json!({"cost": [{"cost": "PAY_LIFE", "amount": {"LITERAL": 2}}], "amount": 2}),
    );
    assert_eq!(
        reg.expand(&k),
        Err(KeywordError::UnknownParam {
            keyword: "WARD".to_owned(),
            param: "amount".to_owned()
        })
    );
}

/// REQ-DSL-014: a missing required param is MissingParam (ward and equip cost, enchant object,
/// protection from).
#[test]
fn req_dsl_014_missing_params() {
    let reg = KeywordRegistry::evergreen();
    for (keyword, param) in [
        ("WARD", "cost"),
        ("EQUIP", "cost"),
        ("ENCHANT", "object"),
        ("PROTECTION", "from"),
    ] {
        assert_eq!(
            reg.expand(&kw("test.any_1_1", keyword, Value::Null)),
            Err(KeywordError::MissingParam {
                keyword: keyword.to_owned(),
                param: param.to_owned()
            }),
            "{keyword}"
        );
    }
    // Missing is reported even when another (declared) param is present.
    assert_eq!(
        reg.expand(&kw("test.any_1_1", "EQUIP", json!({"luminary": true}))),
        Err(KeywordError::MissingParam {
            keyword: "EQUIP".to_owned(),
            param: "cost".to_owned()
        })
    );
}

/// Asserts `BadParam` for `param` of `keyword` with `params`.
fn assert_bad(keyword: &str, param: &str, params: Value) {
    let reg = KeywordRegistry::evergreen();
    let got = reg.expand(&kw("test.any_1_1", keyword, params.clone()));
    assert!(
        matches!(&got, Err(KeywordError::BadParam { keyword: k, param: p, .. }) if k == keyword && p == param),
        "{keyword} {params}: {got:?}"
    );
}

/// REQ-DSL-014: values of the wrong type are BadParam.
#[test]
fn req_dsl_014_bad_param_types() {
    assert_bad("WARD", "cost", json!({"cost": []}));
    assert_bad(
        "WARD",
        "cost",
        json!({"cost": {"cost": "PAY_LIFE", "amount": 3}}),
    );
    assert_bad("WARD", "cost", json!({"cost": [{"cost": "NOT_A_COST"}]}));
    assert_bad("WARD", "cost", json!({"cost": "3 life"}));
    // The amount is a value expression, not a bare integer.
    assert_bad(
        "WARD",
        "cost",
        json!({"cost": [{"cost": "PAY_LIFE", "amount": 3}]}),
    );
    assert_bad("EQUIP", "cost", json!({"cost": [1]}));
    assert_bad(
        "EQUIP",
        "luminary",
        json!({"cost": [{"cost": "TAP_SOURCE"}], "luminary": "yes"}),
    );
    assert_bad("TRAMPLE", "overLuminaries", json!({"overLuminaries": 1}));
    assert_bad("HEXPROOF", "abilitiesOnly", json!({"abilitiesOnly":false}));
    assert_bad("HEXPROOF", "abilitiesOnly", json!({"abilitiesOnly":"yes"}));
    assert_bad(
        "HEXPROOF",
        "abilitiesOnly",
        json!({"abilitiesOnly":true,"from":[{"pred":"IS_CREATURE"}]}),
    );
    assert_bad("HEXPROOF", "from", json!({"from": []}));
    assert_bad("HEXPROOF", "from", json!({"from": "EVERYTHING"}));
    assert_bad(
        "HEXPROOF",
        "from",
        json!({"from": [{"pred": "NOT_A_PRED"}]}),
    );
    assert_bad("PROTECTION", "from", json!({"from": []}));
    assert_bad("PROTECTION", "from", json!({"from": 7}));
    assert_bad("PROTECTION", "from", json!({"from": "everything"}));
    assert_bad("PROTECTION", "from", json!({"from": {"player": 1}}));
    assert_bad("ENCHANT", "object", json!({"object": {"player": false}}));
    assert_bad("ENCHANT", "object", json!({"object": "creature"}));
    assert_bad("ENCHANT", "object", json!({"object": {}}));
}

/// REQ-DSL-014; CR 702.9c, 702.11h, 702.16m, 702.19g, 702.21a, 702.5c, 702.6d, 113.2c:
/// multiplicity per macro, and what expand_all does with repeats.
#[test]
fn req_dsl_014_multiplicity() {
    let reg = KeywordRegistry::evergreen();
    for m in reg.iter() {
        let want = if ["WARD", "ENCHANT", "EQUIP"].contains(&m.id) {
            Multiplicity::Independent
        } else {
            Multiplicity::Redundant
        };
        assert_eq!(m.multiplicity, want, "{}", m.id);
    }
    // Redundant: a second identical instance adds nothing.
    let fly = |card: &str| {
        let mut k = kw(card, "FLYING", Value::Null);
        k.base = AbilityBase::new(format!("{card}.a1"));
        k
    };
    let mut first = kw("test.flier_2_2", "FLYING", Value::Null);
    first.params = Some(BTreeMap::new());
    let e = reg
        .expand_all(&[first.clone(), fly("test.flier_2_2")])
        .expect("expand");
    assert_eq!(e, reg.expand(&first).expect("one"));
    // Redundant with different params: both add (hexproof from two different qualities).
    let red = json!({"from": [{"pred": "HAS_COLOR", "value": {"name": "test_red"}}]});
    let blue = json!({"from": [{"pred": "HAS_COLOR", "value": {"name": "test_blue"}}]});
    let mut h2 = kw("test.shy_1_1", "HEXPROOF", blue);
    h2.base = AbilityBase::new("test.shy_1_1.a1");
    let e = reg
        .expand_all(&[kw("test.shy_1_1", "HEXPROOF", red), h2])
        .expect("expand");
    assert_eq!(e.rules().len(), 2);
    // Independent: two identical wards are two triggers.
    let cost = json!({"cost": [{"cost": "PAY_LIFE", "amount": {"LITERAL": 2}}]});
    let mut w2 = kw("test.warded_2_2", "WARD", cost.clone());
    w2.base = AbilityBase::new("test.warded_2_2.a1");
    let e = reg
        .expand_all(&[kw("test.warded_2_2", "WARD", cost), w2])
        .expect("expand");
    let ids: Vec<&str> = e
        .triggered()
        .iter()
        .map(|t| t.base.ability_id.as_str())
        .collect();
    assert_eq!(ids, vec!["test.warded_2_2.a0.k0", "test.warded_2_2.a1.k0"]);
}

/// REQ-DSL-014: expand_all concatenates abilities in input order, merges facts, and reports the
/// first error in input order.
#[test]
fn req_dsl_014_expand_all_order_facts_errors() {
    let reg = KeywordRegistry::evergreen();
    let mut menace = kw("test.beast_3_3", "MENACE", Value::Null);
    menace.base = AbilityBase::new("test.beast_3_3.a1");
    let mut ts = kw("test.beast_3_3", "TRAMPLE", Value::Null);
    ts.base = AbilityBase::new("test.beast_3_3.a2");
    let list = [
        kw("test.beast_3_3", "FLYING", Value::Null),
        menace,
        ts,
        kw("test.beast_3_3", "DEATHTOUCH", Value::Null),
    ];
    let e = reg.expand_all(&list).expect("expand");
    let ids: Vec<&str> = e
        .abilities
        .iter()
        .map(|a| a.base().ability_id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec![
            "test.beast_3_3.a0.k0",
            "test.beast_3_3.a1.k0",
            "test.beast_3_3.a2.k0"
        ]
    );
    assert!(e.facts.deathtouch);
    assert_eq!(e.facts.trample, Trample::Trample);
    let bad = [
        kw("test.beast_3_3", "FLYING", Value::Null),
        kw("test.beast_3_3", "TEST_UNKNOWN", Value::Null),
        kw("test.beast_3_3", "WARD", Value::Null),
    ];
    assert_eq!(
        reg.expand_all(&bad),
        Err(KeywordError::UnknownKeyword("TEST_UNKNOWN".to_owned()))
    );
    assert_eq!(reg.expand_all(&[]), Ok(Expansion::default()));
}

/// REQ-DSL-014: merge is the OR of the flags; trample OverLuminaries > Trample > None, in
/// both orders.
#[test]
fn req_dsl_014_facts_merge() {
    let flags = KeywordFacts {
        first_strike: true,
        double_strike: true,
        deathtouch: true,
        lifelink: true,
        indestructible: true,
        flash: true,
        defender: true,
        vigilance: true,
        trample: Trample::None,
        wither: true,
        infect: true,
        toxic: 0,
    };
    let mut a = KeywordFacts::default();
    a.merge(&flags);
    assert_eq!(a, flags);
    a.merge(&KeywordFacts::default());
    assert_eq!(a, flags, "merging nothing keeps every flag");
    let t = |trample| KeywordFacts {
        trample,
        ..KeywordFacts::default()
    };
    for (x, y, want) in [
        (Trample::None, Trample::Trample, Trample::Trample),
        (
            Trample::Trample,
            Trample::OverLuminaries,
            Trample::OverLuminaries,
        ),
        (
            Trample::None,
            Trample::OverLuminaries,
            Trample::OverLuminaries,
        ),
        (Trample::None, Trample::None, Trample::None),
    ] {
        let mut m = t(x);
        m.merge(&t(y));
        assert_eq!(m.trample, want);
        let mut m = t(y);
        m.merge(&t(x));
        assert_eq!(m.trample, want);
    }
    // Both trample variants on one creature through expand_all.
    let mut over = kw(
        "test.stomper_4_4",
        "TRAMPLE",
        json!({"overLuminaries": true}),
    );
    over.base = AbilityBase::new("test.stomper_4_4.a1");
    let e = KeywordRegistry::evergreen()
        .expand_all(&[kw("test.stomper_4_4", "TRAMPLE", Value::Null), over])
        .expect("expand");
    assert_eq!(e.facts.trample, Trample::OverLuminaries);
    assert_eq!(e.rules().len(), 2);
}

/// A representative valid instance of every evergreen macro.
fn samples() -> Vec<KeywordInstanceAST> {
    let red = json!({"pred": "HAS_COLOR", "value": {"name": "test_red"}});
    EVERGREEN_IDS
        .iter()
        .map(|id| {
            let params = match *id {
                "WARD" => json!({"cost": [{"cost": "PAY_MANA", "mana": "{X}"}]}),
                "EQUIP" => {
                    json!({"cost": [{"cost": "PAY_MANA", "mana": "{1}"}], "luminary": false})
                }
                "ENCHANT" => json!({"object": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}}),
                "HEXPROOF" | "PROTECTION" => json!({"from": [red.clone()]}),
                "TRAMPLE" => json!({"overLuminaries": true}),
                _ => Value::Null,
            };
            kw("test.any_1_1", id, params)
        })
        .collect()
}

/// REQ-DSL-014, REQ-CORE-001: expanding twice gives equal results, and every generated ability
/// id is `<instance id>.k<N>` with N counting from 0, in order.
#[test]
fn req_dsl_014_determinism_and_ids() {
    let reg = KeywordRegistry::evergreen();
    for k in samples() {
        let a = reg.expand(&k).expect("expand");
        let b = reg.expand(&k).expect("expand");
        assert_eq!(a, b, "{}", k.keyword);
        assert_eq!(
            serde_json::to_vec(&a.abilities).expect("json"),
            serde_json::to_vec(&b.abilities).expect("json")
        );
        for (n, ab) in a.abilities.iter().enumerate() {
            assert_eq!(ab.base().ability_id, format!("test.any_1_1.a0.k{n}"));
        }
    }
    let all = reg.expand_all(&samples()).expect("all");
    assert_eq!(all, reg.expand_all(&samples()).expect("all"));
}

/// REQ-DSL-014, REQ-DSL-005: every generated ability is a valid DSL ability: it serializes and
/// decodes back equal.
#[test]
fn req_dsl_014_generated_abilities_round_trip() {
    for k in samples() {
        for a in expand(&k).abilities {
            let text =
                serde_json::to_string(&a).unwrap_or_else(|e| panic!("{} writes: {e}", k.keyword));
            let back: fineprint_dsl::ability::AbilityAST = serde_json::from_str(&text)
                .unwrap_or_else(|e| panic!("{} reads back: {e}\n{text}", k.keyword));
            assert_eq!(back, a, "{}", k.keyword);
        }
    }
}

/// REQ-DSL-014: the generated abilities keep the instance envelope (only the id changes).
#[test]
fn req_dsl_014_generated_base_keeps_envelope() {
    let mut k = kw("test.flier_2_2", "FLYING", Value::Null);
    k.base.text_span = Some((3, 9));
    k.base.ability_word = Some("test_word".to_owned());
    let e = expand(&k);
    let base = e.abilities[0].base();
    assert_eq!(base.ability_id, "test.flier_2_2.a0.k0");
    assert_eq!(base.text_span, Some((3, 9)));
    assert_eq!(base.ability_word.as_deref(), Some("test_word"));
}

/// A deeply nested array, built without recursion.
fn deep_array(depth: usize) -> Value {
    let mut v = Value::Array(Vec::new());
    for _ in 0..depth {
        v = Value::Array(vec![v]);
    }
    v
}

/// The hostile values of the no-panic table.
fn hostile_values() -> Vec<Value> {
    vec![
        Value::Null,
        json!(true),
        json!(""),
        json!("EVERYTHING"),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(1.5),
        json!(-0.0),
        json!([]),
        json!([null]),
        json!([[[[]]]]),
        deep_array(300),
        json!({}),
        json!({"player": null}),
        json!({"player": {"player": true}}),
        json!({"ref": ""}),
        json!({"cost": "PAY_LIFE", "amount": 1.5}),
        json!([{"cost": "PAY_LIFE", "amount": u64::MAX}]),
        json!([{"pred": "HAS_COLOR"}]),
        json!({"zones": [], "pred": "IS_CREATURE"}),
        json!({"\u{fffe}": 1}),
    ]
}

/// REQ-DSL-014, R12: no params value panics, whatever the keyword and parameter: every result
/// is Ok or a KeywordError (unknown keywords included).
#[test]
fn req_dsl_014_hostile_params_never_panic() {
    let reg = KeywordRegistry::evergreen();
    let mut names: Vec<&str> = reg
        .iter()
        .flat_map(|m| m.params.iter().map(|p| p.name))
        .collect();
    names.extend(["", "extra", "from\u{0}"]);
    let mut keywords: Vec<&str> = EVERGREEN_IDS.to_vec();
    keywords.push("TEST_UNKNOWN");
    let mut outcomes = 0usize;
    for keyword in &keywords {
        for name in &names {
            for v in hostile_values() {
                let mut k = kw("test.any_1_1", keyword, Value::Null);
                k.params = Some(BTreeMap::from([((*name).to_owned(), v)]));
                let r = reg.expand(&k);
                if let Err(e) = &r {
                    assert!(!e.to_string().is_empty());
                }
                let _ = reg.expand_all(std::slice::from_ref(&k));
                outcomes += 1;
            }
        }
    }
    assert!(outcomes > 1000);
}

/// REQ-DSL-014: Display and std::error::Error of every KeywordError variant.
#[test]
fn req_dsl_014_error_display() {
    let errors = [
        KeywordError::UnknownKeyword("TEST_A".to_owned()),
        KeywordError::DuplicateMacro("TEST_B".to_owned()),
        KeywordError::MissingParam {
            keyword: "TEST_C".to_owned(),
            param: "p".to_owned(),
        },
        KeywordError::UnknownParam {
            keyword: "TEST_D".to_owned(),
            param: "q".to_owned(),
        },
        KeywordError::BadParam {
            keyword: "TEST_E".to_owned(),
            param: "r".to_owned(),
            reason: "why".to_owned(),
        },
    ];
    for (e, needle) in errors
        .iter()
        .zip(["TEST_A", "TEST_B", "TEST_C", "TEST_D", "why"])
    {
        let text = e.to_string();
        assert!(text.contains(needle), "{text}");
        let dynamic: &dyn std::error::Error = e;
        assert!(dynamic.source().is_none());
    }
}

/// REQ-DSL-014: the KeywordArgs accessors directly (absent values, counts, costs).
#[test]
fn req_dsl_014_args_accessors() {
    let k = kw(
        "test.any_1_1",
        "TEST_ARGS",
        json!({"n": 4, "neg": -1, "c": {"cost": "TAP_SOURCE"}, "b": true, "s": {"ref": "SELF"}}),
    );
    let a = KeywordArgs::new(&k);
    assert_eq!(a.keyword(), "TEST_ARGS");
    assert_eq!(a.count("n"), Ok(Some(4)));
    assert_eq!(a.count("absent"), Ok(None));
    assert!(a.count("neg").is_err());
    assert!(a.cost("c").expect("cost").is_some());
    assert_eq!(a.cost("absent"), Ok(None));
    assert!(a.cost("n").is_err());
    assert_eq!(a.flag("b"), Ok(Some(true)));
    assert!(a.selector("s").expect("selector").is_some());
    assert_eq!(a.cost_list("absent"), Ok(None));
    assert_eq!(a.quality_list("absent"), Ok(None));
    assert_eq!(a.raw("n"), Some(&json!(4)));
    assert_eq!(
        a.missing("x"),
        KeywordError::MissingParam {
            keyword: "TEST_ARGS".to_owned(),
            param: "x".to_owned()
        }
    );
    assert_eq!(a.ability_id(7), "test.any_1_1.a0.k7");
}
