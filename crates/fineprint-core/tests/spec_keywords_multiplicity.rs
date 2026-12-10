// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests of `expand_all` multiplicity and fact merging (REQ-DSL-014; CR 113.2c, 702.2f,
//! 702.3c, 702.4e, 702.7d, 702.8b, 702.9c, 702.10d, 702.11f, 702.11h, 702.12c, 702.15f,
//! 702.16g, 702.16m, 702.17c, 702.18b, 702.19g, 702.20c, 702.111c, 702.5c, 702.6d).
//! Black-box: written from the #70 FP-068 Independent Tester brief.

#[path = "spec_keywords_support.rs"]
mod kw;

use fineprint_core::combat::Trample;
use fineprint_core::keywords::{Expansion, KeywordFacts};
use fineprint_dsl::ability::{KeywordInstanceAST, RuleKind};
use kw::*;
use serde_json::{Value, json};

/// Every parameterless keyword whose own rule makes multiple instances redundant.
const REDUNDANT_BARE: [&str; 14] = [
    "DEATHTOUCH",     // CR 702.2f
    "DEFENDER",       // CR 702.3c
    "DOUBLE_STRIKE",  // CR 702.4e
    "FIRST_STRIKE",   // CR 702.7d
    "FLASH",          // CR 702.8b
    "FLYING",         // CR 702.9c
    "HASTE",          // CR 702.10d
    "HEXPROOF",       // CR 702.11h
    "INDESTRUCTIBLE", // CR 702.12c
    "LIFELINK",       // CR 702.15f
    "MENACE",         // CR 702.111c
    "REACH",          // CR 702.17c
    "SHROUD",         // CR 702.18b
    "VIGILANCE",      // CR 702.20c
];

fn all(ks: &[KeywordInstanceAST]) -> Expansion {
    registry().expand_all(ks).expect("expands")
}

fn qualities(e: &Expansion) -> Vec<Value> {
    rules_of(e, RuleKind::TargetingRule)
        .iter()
        .filter_map(|r| r.params.get("quality").and_then(Value::as_str))
        .map(quality_json)
        .collect()
}

/// REQ-DSL-014 (the per-keyword "multiple instances are redundant" rules): two instances of a
/// redundant parameterless keyword expand exactly as one, whatever their ability ids; an empty
/// params object is the same as none.
#[test]
fn flying_and_every_redundant_keyword_twice_is_once() {
    // CR 702.9c, CR 702.2f, CR 702.3c, CR 702.4e, CR 702.7d, CR 702.8b, CR 702.10d,
    // CR 702.11h, CR 702.12c, CR 702.15f, CR 702.111c, CR 702.17c, CR 702.18b, CR 702.20c
    for k in REDUNDANT_BARE {
        let once = all(&[inst("a1", k, None)]);
        let twice = all(&[inst("a1", k, None), inst("a2", k, None)]);
        assert_eq!(once, twice, "{k}");
        let empty = all(&[inst("a1", k, None), inst("a2", k, Some(json!({})))]);
        assert_eq!(once, empty, "{k}: empty params = none");
    }
}

/// REQ-DSL-014 (CR 702.11h, 702.11f): hexproof from a quality twice is once; from different
/// qualities, both apply; plain hexproof and hexproof from a quality are different abilities.
#[test]
fn hexproof_multiplicity() {
    // CR 702.11h, CR 702.11f
    let hb = |id: &str| inst(id, "HEXPROOF", Some(json!({"from": [q_black()]})));
    let hr = |id: &str| inst(id, "HEXPROOF", Some(json!({"from": [q_red()]})));
    assert_eq!(all(&[hb("a1"), hb("a2")]), all(&[hb("a1")]));
    let both = all(&[hb("a1"), hr("a2")]);
    assert_eq!(qualities(&both), vec![q_black(), q_red()]);
    let mixed = all(&[inst("a1", "HEXPROOF", None), hb("a2")]);
    assert_eq!(rules_of(&mixed, RuleKind::TargetingRule).len(), 2);
}

/// REQ-DSL-014 (CR 702.16m, 702.16g): protection from the same quality twice is once; from
/// different qualities, both.
#[test]
fn protection_multiplicity() {
    // CR 702.16m, CR 702.16g
    let pb = |id: &str| inst(id, "PROTECTION", Some(json!({"from": [q_black()]})));
    let pr = |id: &str| inst(id, "PROTECTION", Some(json!({"from": [q_red()]})));
    assert_eq!(all(&[pb("a1"), pb("a2")]), all(&[pb("a1")]));
    let both = all(&[pb("a1"), pr("a2")]);
    assert_eq!(qualities(&both), vec![q_black(), q_red()]);
    assert_eq!(rules_of(&both, RuleKind::BlockRestriction).len(), 2);
    assert_eq!(both.replacements().len(), 2);
    // One instance listing two qualities = two instances of one each (CR 702.16g).
    let listed = all(&[inst(
        "a1",
        "PROTECTION",
        Some(json!({"from": [q_black(), q_red()]})),
    )]);
    assert_eq!(abilities_json(&listed).len(), abilities_json(&both).len());
    assert_eq!(qualities(&listed), qualities(&both));
}

/// REQ-DSL-014 (CR 113.2c, 702.5c, 702.6d): WARD, ENCHANT and EQUIP instances each add, even
/// when identical.
#[test]
fn ward_enchant_equip_instances_each_add() {
    // CR 113.2c, CR 702.21a, CR 702.5c, CR 702.6d
    let ward = |id: &str| inst(id, "WARD", Some(json!({"cost": [life_cost(1)]})));
    assert_eq!(all(&[ward("a1"), ward("a2")]).triggered().len(), 2);
    assert_eq!(all(&[ward("a1"), ward("a1")]).triggered().len(), 2);
    let ench = |id: &str| {
        inst(
            id,
            "ENCHANT",
            Some(json!({"object": {"pred": "IS_CREATURE"}})),
        )
    };
    assert_eq!(
        rules_of(&all(&[ench("a1"), ench("a2")]), RuleKind::SbaRule).len(),
        2
    );
    let equip = |id: &str| inst(id, "EQUIP", Some(json!({"cost": [mana_cost("{1}")]})));
    assert_eq!(all(&[equip("a1"), equip("a2")]).activated().len(), 2);
}

/// REQ-DSL-014: `expand_all` concatenates in input order and merges the facts.
#[test]
fn expand_all_concatenates_in_order_and_merges_facts() {
    // CR 113.2c
    let ks = [
        inst("a1", "FLYING", None),
        inst("a2", "DEATHTOUCH", None),
        inst("a3", "MENACE", None),
        inst("a4", "LIFELINK", None),
    ];
    let e = all(&ks);
    let mut want = Vec::new();
    for k in &ks {
        want.extend(expand(k).abilities);
    }
    assert_eq!(e.abilities, want);
    assert_eq!(
        e.facts,
        KeywordFacts {
            deathtouch: true,
            lifelink: true,
            ..no_facts()
        }
    );
    let reversed: Vec<KeywordInstanceAST> = ks.iter().rev().cloned().collect();
    assert_eq!(all(&reversed).facts, e.facts, "merge is order-free");
}

/// REQ-DSL-014 (CR 702.19c, 702.19g): when trample and trample over planeswalkers are both
/// present the merged fact is trample over planeswalkers, in either order; trample beats none.
#[test]
fn trample_over_planeswalkers_wins_the_merge() {
    // CR 702.19c, CR 702.19g
    let t = inst("a1", "TRAMPLE", None);
    let o = inst("a2", "TRAMPLE", Some(json!({"overPlaneswalkers": true})));
    let f = inst("a3", "FLYING", None);
    assert_eq!(
        all(&[t.clone(), o.clone()]).facts.trample,
        Trample::OverPlaneswalkers
    );
    assert_eq!(
        all(&[o.clone(), t.clone()]).facts.trample,
        Trample::OverPlaneswalkers
    );
    assert_eq!(all(&[f.clone(), t.clone()]).facts.trample, Trample::Trample);
    assert_eq!(all(&[t.clone(), f]).facts.trample, Trample::Trample);
    let plain = KeywordFacts {
        trample: Trample::Trample,
        ..no_facts()
    };
    let over = KeywordFacts {
        trample: Trample::OverPlaneswalkers,
        ..no_facts()
    };
    let mut a = plain;
    a.merge(&over);
    assert_eq!(a.trample, Trample::OverPlaneswalkers);
    let mut b = over;
    b.merge(&plain);
    assert_eq!(b.trample, Trample::OverPlaneswalkers);
    let mut c = no_facts();
    c.merge(&plain);
    assert_eq!(c.trample, Trample::Trample);
    let mut d = plain;
    d.merge(&no_facts());
    assert_eq!(d.trample, Trample::Trample);
    // Both nodes survive (they differ), but the fact read now is the stronger one.
    let e = all(&[t, o]);
    assert_eq!(rules_of(&e, RuleKind::DamageAssignment).len(), 2);
}

/// REQ-DSL-014: merging facts is a field-wise OR of the flags.
#[test]
fn facts_merge_is_field_wise_or() {
    // CR 113.2c
    let flags = [
        "FIRST_STRIKE",
        "DOUBLE_STRIKE",
        "DEATHTOUCH",
        "LIFELINK",
        "INDESTRUCTIBLE",
        "FLASH",
        "DEFENDER",
        "VIGILANCE",
    ];
    let mut acc = no_facts();
    for k in flags {
        let f = expand(&bare(k)).facts;
        assert_ne!(f, no_facts(), "{k} sets a flag");
        acc.merge(&f);
    }
    let want = KeywordFacts {
        first_strike: true,
        double_strike: true,
        deathtouch: true,
        lifelink: true,
        indestructible: true,
        flash: true,
        defender: true,
        vigilance: true,
        trample: Trample::None,
        wither: false,
        infect: false,
        toxic: 0,
    };
    assert_eq!(acc, want);
    let ks: Vec<KeywordInstanceAST> = flags.iter().map(|k| bare(k)).collect();
    assert_eq!(all(&ks).facts, want);
}
