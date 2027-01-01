// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Completeness tests for the keyword registry (REQ-DSL-014, REQ-DOC-001): the macro registry
//! and the bundled rules vocabulary stay in step. Every CR 702 keyword ability is either a
//! registered macro or a documented deferral (SRS 14.7); neither list holds an id outside the
//! vocabulary. Synthetic instances only (R5).
//!
//! CR-cache convention (docs/DECISIONS.md, "#15 FP-014"): only the "rule exists in the CR text"
//! checks need `cr-cache/rules.txt`; they are skipped with a note when the file is absent unless
//! `FINEPRINT_REQUIRE_CR_CACHE` is set. Every other assertion runs unconditionally.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    COMBAT_IDS, COST_IDS, DEFERRED_KEYWORDS, DIGITAL_IDS, EVERGREEN_IDS, EXT_A_IDS, EXT_B_IDS,
    EXT_C_IDS, EXT_D_IDS, EXT_E_IDS, KeywordError, KeywordMacro, KeywordRegistry, PAYMENT_IDS,
    ParamKind, TRIGGER_IDS, deferred_keyword, register_combat, register_costs, register_digital,
    register_evergreen, register_ext_a, register_ext_b, register_ext_c, register_ext_d,
    register_ext_e, register_payment, register_triggers,
};

/// The synthetic card every instance is on.
const CARD: &str = "test.completeness";

/// The bundled vocabulary's keyword ability ids, ascending, with their name and rule ref.
fn vocab() -> BTreeMap<String, (String, String)> {
    let v = RulesVocabulary::bundled().expect("the bundled vocabulary loads");
    v.keyword_abilities
        .iter()
        .map(|k| (k.id.clone(), (k.name.clone(), k.rule_ref.clone())))
        .collect()
}

/// The set of rule numbers in `cr-cache/rules.txt` (CR rule lines start with the number, with or
/// without a trailing dot), or `None` when the cache is absent. With
/// `FINEPRINT_REQUIRE_CR_CACHE` set an absent cache fails the test.
fn cr_rules() -> Option<BTreeSet<String>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../cr-cache/rules.txt");
    match std::fs::read_to_string(path) {
        Ok(text) => Some(
            text.lines()
                .filter_map(|l| l.split_whitespace().next())
                .map(|t| t.trim_end_matches('.').to_owned())
                .collect(),
        ),
        Err(e) => {
            assert!(
                std::env::var_os("FINEPRINT_REQUIRE_CR_CACHE").is_none(),
                "FINEPRINT_REQUIRE_CR_CACHE is set but {path} is unreadable: {e}"
            );
            eprintln!("note: {path} absent; skipping the rule-exists-in-the-CR checks");
            None
        }
    }
}

/// Whether `rule` is `cr_ref` itself or one of its lettered sub-rules (`702.7` -> `702.7a`, not
/// `702.70a`).
fn is_sub_rule_of(rule: &str, cr_ref: &str) -> bool {
    rule.strip_prefix(cr_ref)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_lowercase()))
}

/// A registry holding exactly one family.
fn family(f: fn(&mut KeywordRegistry) -> Result<(), KeywordError>) -> Vec<&'static str> {
    let mut r = KeywordRegistry::new();
    f(&mut r).expect("a family registers into an empty registry");
    r.ids()
}

/// REQ-DSL-014, REQ-DOC-001: every vocabulary keyword ability is registered or deferred, never
/// both, and the two counts add up to the vocabulary's.
#[test]
fn req_dsl_014_completeness_every_vocabulary_keyword_is_registered_or_deferred() {
    let vocab = vocab();
    let reg = KeywordRegistry::with_all();
    let mut registered = 0;
    let mut deferred = 0;
    for id in vocab.keys() {
        let is_reg = reg.get(id).is_some();
        let is_def = deferred_keyword(id).is_some();
        assert!(
            is_reg != is_def,
            "{id}: registered={is_reg} deferred={is_def}; exactly one must hold"
        );
        registered += usize::from(is_reg);
        deferred += usize::from(is_def);
    }
    assert_eq!(registered, reg.ids().len());
    assert_eq!(deferred, DEFERRED_KEYWORDS.len());
    assert_eq!(registered + deferred, vocab.len());
}

/// REQ-DSL-014: nothing registered or deferred lies outside the vocabulary's keyword abilities.
#[test]
fn req_dsl_014_completeness_no_id_outside_the_vocabulary() {
    let vocab = vocab();
    for id in KeywordRegistry::with_all().ids() {
        assert!(
            vocab.contains_key(id),
            "registered {id} is not in the vocabulary"
        );
    }
    for d in DEFERRED_KEYWORDS {
        assert!(
            vocab.contains_key(d.id),
            "deferred {} is not in the vocabulary",
            d.id
        );
    }
    let reg = KeywordRegistry::with_all();
    for d in DEFERRED_KEYWORDS {
        assert!(
            reg.get(d.id).is_none(),
            "deferred {} also has a macro",
            d.id
        );
    }
}

/// REQ-DSL-014, REQ-DOC-001: each macro's name and CR reference are the vocabulary's; its
/// `cr_rules` are non-empty, distinct and sub-rules of its `cr_ref`; with the CR cache present
/// every one exists in the CR.
#[test]
fn req_dsl_014_completeness_macro_citations_match_the_vocabulary() {
    let vocab = vocab();
    let cr = cr_rules();
    for m in KeywordRegistry::with_all().iter() {
        let (name, rule_ref) = &vocab[m.id];
        assert_eq!(m.name, name, "{}: name", m.id);
        assert_eq!(m.cr_ref, rule_ref, "{}: cr_ref", m.id);
        if m.cr_ref == fineprint_dsl::vocab::EXTENSION_REF {
            assert!(DIGITAL_IDS.contains(&m.id) && m.cr_rules.is_empty());
            continue;
        }
        assert!(!m.cr_rules.is_empty(), "{}: cr_rules is empty", m.id);
        let distinct: BTreeSet<_> = m.cr_rules.iter().collect();
        assert_eq!(
            distinct.len(),
            m.cr_rules.len(),
            "{}: duplicate cr_rules",
            m.id
        );
        for r in m.cr_rules {
            assert!(
                is_sub_rule_of(r, m.cr_ref),
                "{}: {r} is not under {}",
                m.id,
                m.cr_ref
            );
            if let Some(cr) = &cr {
                assert!(cr.contains(*r), "{}: {r} is not a CR rule", m.id);
            }
        }
        if let Some(cr) = &cr {
            assert!(
                cr.contains(m.cr_ref),
                "{}: {} is not a CR rule",
                m.id,
                m.cr_ref
            );
        }
    }
}

/// REQ-DSL-014: each family's ids constant is what its register function adds, the families are
/// pairwise disjoint and their union is `with_all()`.
#[test]
fn req_dsl_014_completeness_family_constants_match_registration() {
    type Register = fn(&mut KeywordRegistry) -> Result<(), KeywordError>;
    let families: [(&str, &[&str], Register); 11] = [
        ("evergreen", EVERGREEN_IDS, register_evergreen),
        ("combat", COMBAT_IDS, register_combat),
        ("costs", COST_IDS, register_costs),
        ("payment", PAYMENT_IDS, register_payment),
        ("triggers", TRIGGER_IDS, register_triggers),
        ("ext_a", EXT_A_IDS, register_ext_a),
        ("ext_b", EXT_B_IDS, register_ext_b),
        ("ext_c", EXT_C_IDS, register_ext_c),
        ("ext_d", EXT_D_IDS, register_ext_d),
        ("ext_e", EXT_E_IDS, register_ext_e),
        ("digital", DIGITAL_IDS, register_digital),
    ];
    let mut union = BTreeSet::new();
    for (name, ids, f) in families {
        let registered: BTreeSet<&str> = family(f).into_iter().collect();
        let constant: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(
            constant.len(),
            ids.len(),
            "{name}: duplicate ids in the constant"
        );
        assert_eq!(registered, constant, "{name}: constant versus registration");
        for id in &constant {
            assert!(
                union.insert(*id),
                "{name}: {id} is also in an earlier family"
            );
        }
    }
    let all: BTreeSet<&str> = KeywordRegistry::with_all().ids().into_iter().collect();
    assert_eq!(union, all);
}

/// The overrides of the generic builder: required parameters whose shape their `ParamKind`
/// cannot express (REQ-DSL-014). Keyed by keyword id, then parameter name (`_` = any keyword).
fn override_param(id: &str, param: &str) -> Option<Value> {
    match (id, param) {
        // The granted or forecast ability is an `AbilityAST` object (nearest kind
        // `Instructions`); an ACTIVATED one is valid for every macro that takes one.
        (_, "ability") => Some(json!({
            "kind": "ACTIVATED",
            "abilityId": "test.completeness_body",
            "cost": [{"cost": "TAP_SOURCE"}],
            "effect": [{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}}],
        })),
        ("GIFT", "kind") => Some(json!("FOOD")),
        ("LANDWALK", "types") => Some(json!(["Island"])),
        _ => None,
    }
}

/// A valid value for a required parameter of kind `kind`.
fn generic_param(kind: ParamKind) -> Value {
    let one_cost = json!({"cost": "PAY_MANA", "mana": "{1}{R}"});
    match kind {
        ParamKind::Cost => one_cost,
        ParamKind::CostList => json!([one_cost]),
        ParamKind::Quality => json!({"pred": "IS_CREATURE"}),
        ParamKind::QualityList => json!([{"pred": "IS_CREATURE"}]),
        ParamKind::Selector => json!({"ref": "SELF"}),
        ParamKind::Flag => json!(true),
        ParamKind::Count => json!(1),
        ParamKind::Value => json!({"LITERAL":1}),
        ParamKind::ActivationPrice => json!({"op":"REDUCE","amount":{"LITERAL":1}}),
        ParamKind::Player => json!({"ref": "CONTROLLER"}),
        ParamKind::Name => json!("x"),
        ParamKind::Duration => json!("UNTIL_END_OF_TURN"),
        ParamKind::Instructions => {
            json!([{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}}])
        }
    }
}

/// The minimal valid instance of `m`: every required parameter.
fn minimal_instance(m: &KeywordMacro) -> fineprint_dsl::ability::KeywordInstanceAST {
    let mut params = serde_json::Map::new();
    // The number of bushido is `n` or an expression.
    if m.id == "BUSHIDO" {
        params.insert("n".into(), generic_param(ParamKind::Count));
    }
    // CR 702.34a. Exactly one of two mutually exclusive prices is mandatory.
    if m.id == "FLASHBACK" {
        params.insert("cost".into(), generic_param(ParamKind::CostList));
    }
    for p in m.params.iter().filter(|p| p.required) {
        let v = override_param(m.id, p.name).unwrap_or_else(|| generic_param(p.kind));
        params.insert(p.name.to_owned(), v);
    }
    kw(CARD, m.id, Value::Object(params))
}

/// REQ-DSL-014: every registered macro expands from a minimal instance built from its declared
/// parameters, deterministically, and refuses an undeclared parameter.
#[test]
fn req_dsl_014_completeness_every_macro_expands_a_minimal_instance() {
    let reg = KeywordRegistry::with_all();
    let mut bad = Vec::new();
    for m in reg.iter() {
        let k = minimal_instance(m);
        let first = match reg.expand(&k) {
            Ok(e) => e,
            Err(e) => {
                bad.push(format!("{} {:?}: {e}", m.id, k.params));
                continue;
            }
        };
        let second = reg.expand(&k).expect("a second expansion succeeds");
        assert_eq!(first, second, "{}: expansion is not deterministic", m.id);

        let mut extra = k.clone();
        extra
            .params
            .get_or_insert_with(BTreeMap::new)
            .insert("zz_undeclared".to_owned(), json!(1));
        assert_eq!(
            reg.expand(&extra),
            Err(KeywordError::UnknownParam {
                keyword: m.id.to_owned(),
                param: "zz_undeclared".to_owned(),
            }),
            "{}: an undeclared parameter",
            m.id
        );
    }
    assert!(
        bad.is_empty(),
        "minimal instances that do not expand:\n{}",
        bad.join("\n")
    );
}

/// REQ-DSL-014, REQ-ACT-001: the live host lists every macro that states an activated ability,
/// so it offers the ability or refuses the card, and never accepts the card without it.
#[test]
fn req_dsl_014_completeness_activated_keywords_reach_the_host() {
    let reg = KeywordRegistry::with_all();
    for m in reg.iter() {
        let e = reg.expand(&minimal_instance(m)).expect("expands");
        assert_eq!(
            crate::api::names_activated_keyword(m.id),
            !e.activated().is_empty(),
            "{}",
            m.id
        );
    }
}

/// REQ-DSL-014, REQ-DOC-001: deferred keywords carry a reason and a milestone, cite CR rules
/// under their own heading, and expand to UNKNOWN_KEYWORD (the UNSUPPORTED binding, SRS 14.7).
#[test]
fn req_dsl_014_completeness_deferred_keywords_are_unsupported() {
    let vocab = vocab();
    let cr = cr_rules();
    let reg = KeywordRegistry::with_all();
    for d in DEFERRED_KEYWORDS {
        assert!(!d.reason.is_empty(), "{}: empty reason", d.id);
        assert!(!d.milestone.is_empty(), "{}: empty milestone", d.id);
        assert!(!d.cr_rules.is_empty(), "{}: empty cr_rules", d.id);
        let (name, rule_ref) = &vocab[d.id];
        assert_eq!(d.name, name, "{}: name", d.id);
        assert_eq!(d.cr_ref, rule_ref, "{}: cr_ref", d.id);
        if let Some(cr) = &cr {
            assert!(
                cr.contains(d.cr_ref),
                "{}: {} is not a CR rule",
                d.id,
                d.cr_ref
            );
            for r in d.cr_rules {
                assert!(cr.contains(*r), "{}: {r} is not a CR rule", d.id);
            }
        }
        assert_eq!(
            reg.expand(&kw(CARD, d.id, Value::Null)),
            Err(KeywordError::UnknownKeyword(d.id.to_owned())),
            "{}: a deferred keyword must be UNSUPPORTED",
            d.id
        );
    }
}
