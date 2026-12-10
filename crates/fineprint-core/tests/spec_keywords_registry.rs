// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the keyword macro registry (REQ-DSL-014; SRS 14.7; CR 702.1b, 702.1d):
//! the evergreen id set, its link to the rules vocabulary, CR references, registration errors,
//! extension with a synthetic macro, unknown keywords and determinism. Black-box: written from
//! the #70 FP-068 Independent Tester brief only.

#[path = "spec_keywords_support.rs"]
mod kw;

use fineprint_core::keywords::{
    EVERGREEN_IDS, Expansion, KeywordArgs, KeywordError, KeywordMacro, KeywordRegistry,
    Multiplicity,
};
use fineprint_dsl::vocab::RulesVocabulary;
use kw::*;
use serde_json::json;

/// The nineteen evergreen ids of the brief, ascending.
const EXPECTED: [&str; 19] = [
    "DEATHTOUCH",
    "DEFENDER",
    "DOUBLE_STRIKE",
    "ENCHANT",
    "EQUIP",
    "FIRST_STRIKE",
    "FLASH",
    "FLYING",
    "HASTE",
    "HEXPROOF",
    "INDESTRUCTIBLE",
    "LIFELINK",
    "MENACE",
    "PROTECTION",
    "REACH",
    "SHROUD",
    "TRAMPLE",
    "VIGILANCE",
    "WARD",
];

/// The expansion of the synthetic test macro: nothing.
fn expand_nothing(_args: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(Expansion::default())
}

/// A synthetic macro (not a CR keyword; R5: neutral name).
fn test_macro() -> KeywordMacro {
    KeywordMacro {
        id: "TEST_KEYWORD",
        name: "Test Keyword",
        cr_ref: "702.1",
        cr_rules: &["702.1b"],
        params: &[],
        multiplicity: Multiplicity::Redundant,
        expand: expand_nothing,
    }
}

/// REQ-DSL-014: `evergreen()` registers exactly the nineteen ids, ascending, nothing else, and
/// `EVERGREEN_IDS` is the same list.
#[test]
fn req_dsl_014_evergreen_registers_exactly_the_nineteen_ids() {
    let r = KeywordRegistry::evergreen();
    assert_eq!(r.ids(), EXPECTED.to_vec());
    let mut sorted = EVERGREEN_IDS.to_vec();
    sorted.sort_unstable();
    assert_eq!(sorted, EXPECTED.to_vec());
    assert_eq!(r.iter().count(), 19);
    let iter_ids: Vec<&str> = r.iter().map(|m| m.id).collect();
    assert_eq!(iter_ids, EXPECTED.to_vec(), "iter() is ascending");
    for id in EXPECTED {
        assert_eq!(r.get(id).map(|m| m.id), Some(id));
    }
    assert!(KeywordRegistry::new().ids().is_empty());
}

/// REQ-DSL-014 (CR 702.1d): every macro id is a keyword ability of the rules vocabulary and its
/// `cr_ref` is that keyword's `ruleRef`.
#[test]
fn req_dsl_014_ids_and_cr_refs_match_the_vocabulary() {
    let vocab = RulesVocabulary::bundled().expect("the bundled vocabulary loads");
    for m in KeywordRegistry::evergreen().iter() {
        let k = vocab
            .keyword_ability(m.id)
            .unwrap_or_else(|| panic!("{} is not a vocab keyword ability", m.id));
        assert_eq!(m.cr_ref, k.rule_ref, "{}: cr_ref", m.id);
        assert!(!m.name.is_empty(), "{}: name", m.id);
    }
}

/// REQ-DSL-014, REQ-DOC-001: cr_ref and cr_rules are non-empty; every cr_rules entry is a
/// sub-rule of cr_ref.
#[test]
fn req_dsl_014_cr_rules_are_sub_rules_of_cr_ref() {
    for m in KeywordRegistry::evergreen().iter() {
        assert!(!m.cr_ref.is_empty(), "{}", m.id);
        assert!(!m.cr_rules.is_empty(), "{}", m.id);
        for r in m.cr_rules {
            assert!(
                r.starts_with(m.cr_ref),
                "{}: {r} does not start with {}",
                m.id,
                m.cr_ref
            );
            // A sub-rule of 702.1 must not be read as a sub-rule of 702.10 etc.: the next
            // character after the heading is a lowercase letter.
            let rest = &r[m.cr_ref.len()..];
            assert!(
                rest.chars().all(|c| c.is_ascii_lowercase()) && !rest.is_empty(),
                "{}: {r} is not a lettered sub-rule of {}",
                m.id,
                m.cr_ref
            );
        }
    }
}

/// REQ-DSL-014: the multiplicity is Redundant for every evergreen macro except WARD, ENCHANT and
/// EQUIP (CR 113.2c: no redundancy sub-rule for those).
#[test]
fn req_dsl_014_multiplicity_per_macro() {
    for m in KeywordRegistry::evergreen().iter() {
        let want = if matches!(m.id, "WARD" | "ENCHANT" | "EQUIP") {
            Multiplicity::Independent
        } else {
            Multiplicity::Redundant
        };
        assert_eq!(m.multiplicity, want, "{}", m.id);
    }
}

/// REQ-DSL-014: registering an id twice is `DuplicateMacro` and leaves the registry unchanged.
#[test]
fn req_dsl_014_duplicate_registration_is_refused() {
    let mut r = KeywordRegistry::evergreen();
    let flying = *r.get("FLYING").expect("FLYING");
    assert_eq!(
        r.register(flying),
        Err(KeywordError::DuplicateMacro("FLYING".to_owned()))
    );
    assert_eq!(r.ids(), EXPECTED.to_vec());
    r.register(test_macro()).expect("first registration");
    assert_eq!(
        r.register(test_macro()),
        Err(KeywordError::DuplicateMacro("TEST_KEYWORD".to_owned()))
    );
}

/// REQ-DSL-014 (extension pattern): a synthetic macro registers, sorts in by id and expands.
#[test]
fn req_dsl_014_custom_macro_registers_and_sorts_in() {
    let mut r = KeywordRegistry::evergreen();
    r.register(test_macro()).expect("registers");
    let ids = r.ids();
    assert_eq!(ids.len(), 20);
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted, "ascending");
    let pos = ids
        .iter()
        .position(|i| *i == "TEST_KEYWORD")
        .expect("listed");
    assert_eq!(ids[pos - 1], "SHROUD");
    assert_eq!(ids[pos + 1], "TRAMPLE");
    let e = r.expand(&bare("TEST_KEYWORD")).expect("expands");
    assert_eq!(e, Expansion::default());
    // A fresh registry with only the custom macro does not know FLYING.
    let mut lone = KeywordRegistry::new();
    lone.register(test_macro()).expect("registers");
    assert_eq!(
        lone.expand(&bare("FLYING")),
        Err(KeywordError::UnknownKeyword("FLYING".to_owned()))
    );
}

/// REQ-DSL-014: an unregistered keyword (including a lowercase spelling and the empty string)
/// is `UnknownKeyword`, from both `expand` and `expand_all`.
#[test]
fn req_dsl_014_unknown_keyword() {
    let r = KeywordRegistry::evergreen();
    for k in ["NOT_A_KEYWORD", "flying", "", "TEST_KEYWORD"] {
        assert_eq!(
            r.expand(&bare(k)),
            Err(KeywordError::UnknownKeyword(k.to_owned())),
            "{k:?}"
        );
        assert_eq!(
            r.expand_all(&[bare("FLYING"), bare(k)]),
            Err(KeywordError::UnknownKeyword(k.to_owned())),
            "{k:?}"
        );
    }
}

/// REQ-DSL-014 (R3): two expansions of the same input are equal, for every macro, and two
/// registries agree.
#[test]
fn req_dsl_014_expansion_is_deterministic() {
    let inputs = vec![
        bare("DEATHTOUCH"),
        bare("DEFENDER"),
        bare("DOUBLE_STRIKE"),
        inst(
            "a1",
            "ENCHANT",
            Some(json!({"object": {"pred": "IS_CREATURE"}})),
        ),
        inst("a1", "EQUIP", Some(json!({"cost": [mana_cost("{2}")]}))),
        bare("FIRST_STRIKE"),
        bare("FLASH"),
        bare("FLYING"),
        bare("HASTE"),
        inst(
            "a1",
            "HEXPROOF",
            Some(json!({"from": [q_black(), q_red()]})),
        ),
        bare("INDESTRUCTIBLE"),
        bare("LIFELINK"),
        bare("MENACE"),
        inst(
            "a1",
            "PROTECTION",
            Some(json!({"from": [q_black(), "EVERYTHING"]})),
        ),
        bare("REACH"),
        bare("SHROUD"),
        inst("a1", "TRAMPLE", Some(json!({"overPlaneswalkers": true}))),
        bare("VIGILANCE"),
        inst("a1", "WARD", Some(json!({"cost": [life_cost(2)]}))),
    ];
    let a = KeywordRegistry::evergreen();
    let b = KeywordRegistry::evergreen();
    for k in &inputs {
        let x = a
            .expand(k)
            .unwrap_or_else(|e| panic!("{}: {e:?}", k.keyword));
        assert_eq!(a.expand(k).as_ref(), Ok(&x), "{}", k.keyword);
        assert_eq!(b.expand(k).as_ref(), Ok(&x), "{}", k.keyword);
    }
    assert_eq!(a.expand_all(&inputs), b.expand_all(&inputs));
    let covered: Vec<&str> = inputs.iter().map(|k| k.keyword.as_str()).collect();
    assert_eq!(covered, EXPECTED.to_vec(), "every macro is exercised");
}

/// REQ-DSL-014: generated ability ids are `"<instance abilityId>.k<N>"` from N = 0, in order.
#[test]
fn req_dsl_014_generated_ability_ids() {
    let e = expand(&inst(
        "x7",
        "PROTECTION",
        Some(json!({"from": [q_black(), q_red()]})),
    ));
    let ids: Vec<String> = e
        .abilities
        .iter()
        .map(|a| a.base().ability_id.clone())
        .collect();
    let want: Vec<String> = (0..ids.len()).map(|n| format!("x7.k{n}")).collect();
    assert_eq!(ids, want);
    assert!(ids.len() >= 2);
    let e = expand(&inst("b2", "FLYING", None));
    let ids: Vec<String> = e
        .abilities
        .iter()
        .map(|a| a.base().ability_id.clone())
        .collect();
    assert_eq!(ids, vec!["b2.k0".to_owned()]);
}
