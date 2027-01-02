// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec test: the keyword registry is complete against the rules vocabulary (REQ-DSL-014,
//! SRS 14.7, issue #76). Every CR 702 keyword ability of the vocabulary is a registered macro or a
//! documented deferred keyword (CR 702; deferred: CR 315.1, 702.106a, 702.124a, 702.159a, 718.1),
//! never both. Every assertion except 1g runs unconditionally; the rule-exists-in-rules.txt check
//! skips (eprintln) when `cr-cache/rules.txt` is absent unless `FINEPRINT_REQUIRE_CR_CACHE` is set
//! (docs/DECISIONS.md "#15 FP-014").

use std::collections::BTreeSet;
use std::path::PathBuf;

use fineprint_core::keywords::{
    DEFERRED_KEYWORDS, KeywordError, KeywordRegistry, deferred_keyword,
};
use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
use fineprint_dsl::vocab::RulesVocabulary;

fn vocab() -> &'static RulesVocabulary {
    RulesVocabulary::bundled().expect("bundled vocabulary")
}

/// REQ-DSL-014, CR 702: registered and deferred partition the vocabulary's keyword abilities.
#[test]
fn req_dsl_014_registry_and_deferred_partition_the_vocabulary() {
    let reg = KeywordRegistry::with_all();
    let vocab_ids: BTreeSet<&str> = vocab()
        .keyword_abilities
        .iter()
        .map(|k| k.id.as_str())
        .collect();
    assert_eq!(
        vocab_ids.len(),
        vocab().keyword_abilities.len(),
        "vocabulary ids are unique"
    );
    let registered: BTreeSet<&str> = reg.ids().into_iter().collect();
    let deferred: BTreeSet<&str> = DEFERRED_KEYWORDS.iter().map(|d| d.id).collect();
    assert_eq!(deferred.len(), DEFERRED_KEYWORDS.len());
    assert!(
        registered.is_disjoint(&deferred),
        "both registered and deferred: {:?}",
        registered.intersection(&deferred).collect::<Vec<_>>()
    );
    let uncovered: Vec<_> = vocab_ids
        .iter()
        .filter(|id| !registered.contains(**id) && !deferred.contains(**id))
        .collect();
    assert!(
        uncovered.is_empty(),
        "keywords neither macro nor deferred: {uncovered:?}"
    );
    let foreign: Vec<_> = registered
        .iter()
        .chain(deferred.iter())
        .filter(|id| !vocab_ids.contains(**id))
        .collect();
    assert!(
        foreign.is_empty(),
        "ids outside the vocabulary: {foreign:?}"
    );
    assert_eq!(registered.len() + deferred.len(), vocab_ids.len());
}

/// REQ-DSL-014, CR 702: name and heading rule match the vocabulary for macros and deferred entries.
#[test]
fn req_dsl_014_names_and_cr_refs_match_the_vocabulary() {
    let reg = KeywordRegistry::with_all();
    let find = |id: &str| {
        vocab()
            .keyword_abilities
            .iter()
            .find(|k| k.id == id)
            .unwrap_or_else(|| panic!("{id} not in vocabulary"))
    };
    for m in reg.iter() {
        let v = find(m.id);
        assert_eq!(m.name, v.name, "name of {}", m.id);
        assert_eq!(m.cr_ref, v.rule_ref, "cr_ref of {}", m.id);
    }
    for d in DEFERRED_KEYWORDS {
        let v = find(d.id);
        assert_eq!(d.name, v.name, "name of deferred {}", d.id);
        assert_eq!(d.cr_ref, v.rule_ref, "cr_ref of deferred {}", d.id);
    }
}

/// REQ-DSL-014, CR 315.1, 702.106a, 702.124a, 702.159a, 718.1: shape of the deferred table.
#[test]
fn req_dsl_014_deferred_table_is_well_formed() {
    assert!(!DEFERRED_KEYWORDS.is_empty());
    for w in DEFERRED_KEYWORDS.windows(2) {
        assert!(
            w[0].id < w[1].id,
            "not strictly ascending: {} then {}",
            w[0].id,
            w[1].id
        );
    }
    for d in DEFERRED_KEYWORDS {
        assert!(!d.reason.trim().is_empty(), "{} has no reason", d.id);
        assert!(!d.milestone.trim().is_empty(), "{} has no milestone", d.id);
        assert!(!d.cr_rules.is_empty(), "{} has no cr_rules", d.id);
        // Brief clause 1c says every rule starts with cr_ref, but the brief also lists CR 718.1
        // (the Venue rule justifying the VISIT deferral) as a cited rule, which cannot start
        // with 702.159. Cross-references outside the keyword's own 702 block are therefore
        // allowed only from this pinned list; every other rule must start with cr_ref, and at
        // least one must.
        const CROSS_REFERENCES: [&str; 2] = ["315.1", "718.1"];
        for r in d.cr_rules {
            assert!(
                r.starts_with(d.cr_ref) || CROSS_REFERENCES.contains(r),
                "{}: rule {r} does not start with {}",
                d.id,
                d.cr_ref
            );
        }
        assert!(
            d.cr_rules.iter().any(|r| r.starts_with(d.cr_ref)),
            "{}: no rule under {}",
            d.id,
            d.cr_ref
        );
    }
    let ids: Vec<&str> = DEFERRED_KEYWORDS.iter().map(|d| d.id).collect();
    assert_eq!(ids, ["HIDDEN_AGENDA", "PARTNER", "VISIT"]);
}

/// REQ-DSL-014: lookup of deferred keywords.
#[test]
fn req_dsl_014_deferred_keyword_lookup() {
    let reg = KeywordRegistry::with_all();
    for d in DEFERRED_KEYWORDS {
        assert_eq!(deferred_keyword(d.id), Some(d), "{}", d.id);
    }
    for id in reg.ids() {
        assert!(
            deferred_keyword(id).is_none(),
            "registered {id} is deferred"
        );
    }
    assert!(deferred_keyword("NO_SUCH_KEYWORD").is_none());
    assert!(deferred_keyword("").is_none());
}

/// REQ-DSL-014, SRS 14.7: a deferred keyword is UNSUPPORTED (UnknownKeyword on expansion).
#[test]
fn req_dsl_014_deferred_keywords_do_not_expand() {
    let reg = KeywordRegistry::with_all();
    for d in DEFERRED_KEYWORDS {
        let k = KeywordInstanceAST::new(AbilityBase::new("a1"), d.id);
        assert_eq!(
            reg.expand(&k).map(|_| ()),
            Err(KeywordError::UnknownKeyword(d.id.to_owned())),
            "{}",
            d.id
        );
    }
}

/// REQ-DSL-014: ids are ascending and unique; re-registering any macro is DuplicateMacro.
#[test]
fn req_dsl_014_ids_ascending_and_duplicates_refused() {
    let reg = KeywordRegistry::with_all();
    let ids = reg.ids();
    for w in ids.windows(2) {
        assert!(
            w[0] < w[1],
            "not strictly ascending: {} then {}",
            w[0],
            w[1]
        );
    }
    assert_eq!(ids.len(), reg.iter().count());
    for m in reg.iter() {
        let mut copy = reg.clone();
        assert_eq!(
            copy.register(*m),
            Err(KeywordError::DuplicateMacro(m.id.to_owned())),
            "{}",
            m.id
        );
    }
}

/// REQ-DSL-014, CR 702: every cited rule exists in cr-cache/rules.txt (skipped when absent unless
/// FINEPRINT_REQUIRE_CR_CACHE is set).
#[test]
fn req_dsl_014_every_cited_rule_exists_in_the_cr_text() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("cr-cache")
        .join("rules.txt");
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            assert!(
                std::env::var_os("FINEPRINT_REQUIRE_CR_CACHE").is_none(),
                "FINEPRINT_REQUIRE_CR_CACHE is set but {} is unreadable: {e}",
                path.display()
            );
            eprintln!("skipping: {} absent ({e})", path.display());
            return;
        }
    };
    let numbers: BTreeSet<&str> = text
        .lines()
        .filter_map(|l| {
            let first = l.split_whitespace().next()?;
            Some(first.strip_suffix('.').unwrap_or(first))
        })
        .collect();
    let reg = KeywordRegistry::with_all();
    let mut missing = Vec::new();
    let mut check = |owner: &str, rule: &str| {
        // A keyword of docs/EXT-DIGITAL.md: the CR doesn't have it.
        if rule != fineprint_dsl::vocab::EXTENSION_REF && !numbers.contains(rule) {
            missing.push(format!("{owner}: {rule}"));
        }
    };
    for m in reg.iter() {
        check(m.id, m.cr_ref);
        for r in m.cr_rules {
            check(m.id, r);
        }
    }
    for d in DEFERRED_KEYWORDS {
        check(d.id, d.cr_ref);
        for r in d.cr_rules {
            check(d.id, r);
        }
    }
    assert!(missing.is_empty(), "rules not in rules.txt: {missing:?}");
}
