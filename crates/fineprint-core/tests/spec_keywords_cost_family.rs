// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests of the cost and cast-modifying keyword macros (REQ-DSL-014, REQ-CAST-001,
//! REQ-CORE-007, REQ-TEST-001; SRS 14.7, 7.1, 2.6): the 25-id registry family and its link to
//! the rules vocabulary, one behavioural test per macro against the pinned expansion skeleton,
//! the "at most one alternative cost" check, combinations of every alternative cost with the
//! additional costs through the real total-cost determination (`determine_total_cost`), spell
//! history recording, parameters (R12) and determinism properties (R3).
//!
//! Black-box: written from the #72 FP-070 Independent Tester brief only (its pinned contract).
//! CR text: CR-2026-11-06 as quoted in that brief. Synthetic costs and ids only (R5).
//!
//! No `.pzl` scenario: the reference scenario host refuses casting actions, cost-choice
//! answers and battlefield objects with static, triggered or replacement abilities, so none of
//! these macros can be driven by the scenario format today (DECISIONS #72 tester).

#[path = "spec_keywords_cost_family_support.rs"]
mod fam;

use std::collections::{BTreeMap, BTreeSet};

use fam::*;
use fineprint_base::ids::{EffectId, PlayerId, Timestamp};
use fineprint_core::casting::{
    CostBasis, LockedCost, ManaComponent, ManaPart, ReductionStep, determine_total_cost,
};
use fineprint_core::keywords::{
    AdditionalPayment, COMBAT_IDS, COST_IDS, CostChoiceError, CostKind, EVERGREEN_IDS, Expansion,
    KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry, Multiplicity,
    check_cost_choice, cost_kind, paid_times, record_spell_history, register_combat,
    register_costs, register_evergreen, was_cast_with,
};
use fineprint_core::layers::{CostStages, RuleEntry};
use fineprint_core::memory::{Memory, SpellHistory};
use fineprint_dsl::ability::{CostAST, RuleKind, RuleModification};
use fineprint_dsl::mana::ManaCostDSL;
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Map, Value, json};

// =============================================================================================
// 1. Registry and vocabulary (REQ-DSL-014; SRS 14.7)
// =============================================================================================

/// REQ-DSL-014: `COST_IDS` is exactly the 25 ids in ascending order; `register_costs` on an
/// empty registry registers exactly them.
#[test]
fn req_dsl_014_cost_ids_are_the_twenty_five_ascending() {
    assert_eq!(COST_IDS.to_vec(), COST.to_vec());
    assert_eq!(COST_IDS.len(), 25);
    let mut sorted = COST_IDS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, COST_IDS.to_vec(), "ascending and distinct");
    let mut r = KeywordRegistry::new();
    assert_eq!(register_costs(&mut r), Ok(()));
    assert_eq!(
        r.ids(),
        COST.to_vec(),
        "costs alone registers exactly the 25"
    );
    for id in COST {
        assert_eq!(r.get(id).map(|m| m.id), Some(id), "{id} is get-able");
    }
}

/// REQ-DSL-014 (SRS 14.7: each macro carries its CR reference): every cost id is a keyword
/// ability of the rules vocabulary; each macro's `name` is the vocab name and its `cr_ref`
/// equals the vocab `ruleRef` and the brief's heading rule.
#[test]
fn req_dsl_014_cost_ids_are_vocab_keywords_with_matching_cr_ref() {
    let vocab = RulesVocabulary::bundled().expect("the bundled vocabulary loads");
    let r = reg();
    assert_eq!(CR_REFS.len(), COST.len());
    for (id, cr) in CR_REFS {
        let m = r.get(id).unwrap_or_else(|| panic!("{id} registered"));
        let k = vocab
            .keyword_ability(id)
            .unwrap_or_else(|| panic!("{id} is not a vocab keyword ability"));
        assert_eq!(m.cr_ref, k.rule_ref, "{id}: cr_ref = vocab ruleRef");
        assert_eq!(m.cr_ref, cr, "{id}: cr_ref = the brief's heading");
        assert_eq!(m.name, k.name, "{id}: name = vocab name");
    }
}

/// REQ-DSL-014 (SRS 14.7): `cr_rules` is non-empty and every entry is the macro's `cr_ref`
/// followed by a letter suffix.
#[test]
fn req_dsl_014_cost_cr_rules_are_lettered_sub_rules() {
    let r = reg();
    for id in COST {
        let m = r.get(id).expect("registered");
        assert!(!m.cr_rules.is_empty(), "{id}: cr_rules non-empty");
        for rule in m.cr_rules {
            let rest = rule.strip_prefix(m.cr_ref).unwrap_or("");
            assert!(
                !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase()),
                "{id}: {rule} is not {} followed by a letter suffix",
                m.cr_ref
            );
        }
    }
}

fn expand_nothing(_args: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(Expansion::default())
}

/// A synthetic macro squatting on an id (R5: not card data).
fn squatter(id: &'static str) -> KeywordMacro {
    KeywordMacro {
        id,
        name: "Test Squatter",
        cr_ref: "702.1",
        cr_rules: &["702.1b"],
        params: &[],
        multiplicity: Multiplicity::Redundant,
        expand: expand_nothing,
    }
}

/// REQ-DSL-014: a repeated id is `DuplicateMacro` (a second `register_costs`, or any one id
/// already held); the cost family shares no id with evergreen or combat and composes with them
/// in either order.
#[test]
fn req_dsl_014_register_costs_duplicates_and_composition() {
    let mut r = KeywordRegistry::new();
    register_costs(&mut r).expect("first");
    assert!(
        matches!(register_costs(&mut r), Err(KeywordError::DuplicateMacro(_))),
        "a second register_costs"
    );
    for id in COST {
        let mut r = KeywordRegistry::new();
        r.register(squatter(id)).expect("an empty registry");
        assert_eq!(
            register_costs(&mut r),
            Err(KeywordError::DuplicateMacro(id.to_owned())),
            "{id} already held"
        );
    }
    let others: BTreeSet<&str> = EVERGREEN_IDS
        .iter()
        .chain(COMBAT_IDS.iter())
        .copied()
        .collect();
    for id in COST {
        assert!(!others.contains(id), "{id} is also evergreen or combat");
    }
    // evergreen, combat, costs
    let mut a = KeywordRegistry::new();
    register_evergreen(&mut a).expect("evergreen");
    register_combat(&mut a).expect("combat");
    register_costs(&mut a).expect("costs after evergreen + combat");
    // costs, combat, evergreen
    let mut b = KeywordRegistry::new();
    register_costs(&mut b).expect("costs first");
    register_combat(&mut b).expect("combat after costs");
    register_evergreen(&mut b).expect("evergreen after costs");
    // costs then evergreen; evergreen then costs
    let mut c = KeywordRegistry::new();
    register_costs(&mut c).expect("costs");
    register_evergreen(&mut c).expect("evergreen after costs");
    let mut d = KeywordRegistry::evergreen();
    register_costs(&mut d).expect("costs after evergreen");
    assert_eq!(a.ids(), b.ids(), "either order gives the same ids");
    assert_eq!(c.ids(), d.ids(), "either order gives the same ids");
    let mut want: Vec<&str> = EVERGREEN_IDS
        .iter()
        .chain(COMBAT_IDS.iter())
        .chain(COST_IDS.iter())
        .copied()
        .collect();
    want.sort_unstable();
    assert_eq!(a.ids(), want);
}

/// REQ-DSL-014: `with_costs()` = evergreen, then combat, then costs; `evergreen()` and
/// `with_combat()` are unchanged (no cost id).
#[test]
fn req_dsl_014_with_costs_is_evergreen_combat_costs() {
    let mut want = KeywordRegistry::evergreen();
    register_combat(&mut want).expect("combat");
    register_costs(&mut want).expect("costs");
    let got = KeywordRegistry::with_costs();
    assert_eq!(got.ids(), want.ids());
    assert_eq!(
        got.ids().len(),
        EVERGREEN_IDS.len() + COMBAT_IDS.len() + COST_IDS.len()
    );
    let ev = KeywordRegistry::evergreen();
    let wc = KeywordRegistry::with_combat();
    assert_eq!(ev.ids().len(), EVERGREEN_IDS.len(), "evergreen() unchanged");
    assert_eq!(
        wc.ids().len(),
        EVERGREEN_IDS.len() + COMBAT_IDS.len(),
        "with_combat() unchanged"
    );
    for id in COST {
        assert!(ev.get(id).is_none(), "{id} not in evergreen()");
        assert!(wc.get(id).is_none(), "{id} not in with_combat()");
        let (m, n) = (
            got.get(id).expect("with_costs"),
            want.get(id).expect("want"),
        );
        assert_eq!(
            (m.name, m.cr_ref, m.cr_rules),
            (n.name, n.cr_ref, n.cr_rules)
        );
    }
}

/// Every valid params variant the brief names, per macro.
fn variants(k: &str) -> Vec<Value> {
    let costs = [mana("{1}{R}"), json!([mana_item("{2}{U}"), life_item(3)])];
    let mut out = Vec::new();
    match k {
        "BARGAIN" | "SPREE" => out.push(json!({})),
        "CASUALTY" => {
            for n in [1, 2, MAX_N] {
                out.push(json!({ "n": n }));
            }
        }
        "GIFT" => {
            for kind in GIFT_KINDS {
                out.push(json!({ "kind": kind }));
                out.push(json!({ "kind": kind, "permanent": false }));
                out.push(json!({ "kind": kind, "permanent": true }));
            }
        }
        "IMPENDING" => {
            for c in &costs {
                for n in [1, 4, MAX_N] {
                    out.push(json!({ "cost": c, "n": n }));
                }
            }
        }
        "KICKER" => {
            for c in &costs {
                out.push(json!({ "cost": c }));
                out.push(json!({ "cost": c, "multi": false }));
                out.push(json!({ "cost": c, "multi": true }));
            }
        }
        "ESCAPE" => {
            for c in &costs {
                out.push(json!({ "cost": c }));
                out.push(json!({ "cost": c, "counters": {"kind": "P1P1", "count": 1} }));
                out.push(json!({ "cost": c, "counters": {"kind": "SHIELD", "count": MAX_N} }));
            }
        }
        _ => {
            for c in &costs {
                out.push(json!({ "cost": c }));
            }
        }
    }
    out
}

/// REQ-DSL-014: all 25 macros are `Multiplicity::Independent`, and no expansion sets a
/// `KeywordFacts` flag (every variant).
#[test]
fn req_dsl_014_cost_macros_independent_without_facts() {
    let r = reg();
    for id in COST {
        let m = r.get(id).expect("registered");
        assert_eq!(m.multiplicity, Multiplicity::Independent, "{id}");
        for p in variants(id) {
            let e = ex(id, p.clone());
            assert_eq!(e.facts, KeywordFacts::default(), "{id} {p}: facts");
            assert_round_trips(&e, id);
        }
    }
    // BARGAIN and SPREE also expand with no params at all.
    for id in ["BARGAIN", "SPREE"] {
        let e = expand(&inst("a1", id, None));
        assert_eq!(e.facts, KeywordFacts::default(), "{id}");
    }
}

// =============================================================================================
// 2. One behavioural test per macro (REQ-DSL-014; the pinned skeleton)
// =============================================================================================

/// The two cost wire forms of the brief.
fn costs() -> Vec<Value> {
    vec![mana("{1}{R}"), json!([mana_item("{2}{U}"), life_item(3)])]
}

/// REQ-DSL-014 (CR 702.27a, 118.8a, 118.8b): BUYBACK = an optional additional cost and a
/// replacement ("put this spell into its owner's hand instead").
#[test]
fn req_dsl_014_buyback_optional_additional_cost_and_replacement() {
    // CR 702.27a, CR 118.8b, CR 614.1a
    for c in costs() {
        let e = ex("BUYBACK", json!({ "cost": c }));
        assert_ids(&e, "a1", 2, "BUYBACK");
        let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", "BUYBACK");
        has(&r, "cost", c.clone(), "BUYBACK");
        has(&r, "optional", json!(true), "BUYBACK");
        assert_kind(&e, 1, "REPLACEMENT", "BUYBACK");
        assert_round_trips(&e, "BUYBACK");
    }
}

/// REQ-DSL-014 (CR 702.33a, 702.33c, 702.33d): KICKER = one optional additional cost;
/// `multi` (multikicker) makes it repeatable; absent and false are not repeatable.
#[test]
fn req_dsl_014_kicker_multi_variants() {
    // CR 702.33a, CR 702.33c, CR 702.33d, CR 118.8a
    for c in costs() {
        for (multi, repeatable) in [(None, false), (Some(false), false), (Some(true), true)] {
            let mut p = Map::new();
            p.insert("cost".to_owned(), c.clone());
            if let Some(m) = multi {
                p.insert("multi".to_owned(), json!(m));
            }
            let e = ex("KICKER", Value::Object(p));
            let what = format!("KICKER multi={multi:?}");
            assert_ids(&e, "a1", 1, &what);
            let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", "KICKER");
            has(&r, "cost", c.clone(), &what);
            has(&r, "optional", json!(true), &what);
            has(&r, "repeatable", json!(repeatable), &what);
            assert_round_trips(&e, &what);
        }
    }
}

/// Whether the JSON value contains the integer `n` (as a number or `{"LITERAL":n}`).
fn contains_int(v: &Value, n: u64) -> bool {
    match v {
        Value::Number(x) => x.as_u64() == Some(n),
        Value::Array(a) => a.iter().any(|x| contains_int(x, n)),
        Value::Object(m) => m.values().any(|x| contains_int(x, n)),
        _ => false,
    }
}

/// REQ-DSL-014 (CR 702.153a, 702.153b): CASUALTY N = an optional sacrifice cost naming power
/// N, and a CAST trigger of SELF with an intervening-if (copy it if the cost was paid); n = 1,
/// 2 and 2^53 - 1.
#[test]
fn req_dsl_014_casualty_sacrifice_cost_and_cast_trigger() {
    // CR 702.153a, CR 702.153b, CR 601.2i
    for n in [1, 2, MAX_N] {
        let what = format!("CASUALTY {n}");
        let e = ex("CASUALTY", json!({ "n": n }));
        assert_ids(&e, "a1", 2, &what);
        let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", "CASUALTY");
        has(&r, "optional", json!(true), &what);
        let cost = r.get("cost").cloned().unwrap_or(Value::Null);
        let items = cost.as_array().cloned().unwrap_or_default();
        assert!(!items.is_empty(), "{what}: a non-empty cost: {cost}");
        let decoded = cost_items(&cost);
        assert!(
            decoded
                .iter()
                .any(|c| matches!(c, CostAST::Sacrifice { .. })),
            "{what}: a sacrifice cost: {cost}"
        );
        assert!(
            contains_int(&cost, n),
            "{what}: the cost names power {n}: {cost}"
        );
        trig(&e, 1, &["CAST"], true, true, &what);
        assert_round_trips(&e, &what);
    }
}

/// REQ-DSL-014 (CR 702.157a): SQUAD = a repeatable optional additional cost and an ENTERS
/// trigger of SELF with an intervening-if.
#[test]
fn req_dsl_014_squad_repeatable_cost_and_enters_trigger() {
    // CR 702.157a, CR 118.8a
    for c in costs() {
        let e = ex("SQUAD", json!({ "cost": c }));
        assert_ids(&e, "a1", 2, "SQUAD");
        let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", "SQUAD");
        has(&r, "cost", c.clone(), "SQUAD");
        has(&r, "optional", json!(true), "SQUAD");
        has(&r, "repeatable", json!(true), "SQUAD");
        trig(&e, 1, &["ENTERS"], true, true, "SQUAD");
        assert_round_trips(&e, "SQUAD");
    }
}

/// REQ-DSL-014 (CR 702.166a): BARGAIN = an optional additional sacrifice cost; one ability.
#[test]
fn req_dsl_014_bargain_optional_additional_cost() {
    // CR 702.166a, CR 118.8b
    for e in [
        ex("BARGAIN", json!({})),
        expand(&inst("a1", "BARGAIN", None)),
    ] {
        assert_ids(&e, "a1", 1, "BARGAIN");
        let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", "BARGAIN");
        has(&r, "optional", json!(true), "BARGAIN");
        let cost = r.get("cost").cloned().unwrap_or(Value::Null);
        assert!(
            cost.as_array().is_some_and(|a| !a.is_empty()),
            "BARGAIN: a non-empty cost: {cost}"
        );
        assert!(!cost_items(&cost).is_empty());
        assert_round_trips(&e, "BARGAIN");
    }
}

/// REQ-DSL-014 (CR 702.174a, 702.174b, 702.174j): GIFT = an optional "choose an opponent"
/// additional cost naming the gift kind (no `cost` member); on a permanent, an ENTERS trigger of
/// SELF with an intervening-if. Every kind, `permanent` true / false / absent.
#[test]
fn req_dsl_014_gift_kinds_and_permanent_variants() {
    // CR 702.174a, CR 702.174b, CR 702.174j, CR 702.174k
    for kind in GIFT_KINDS {
        for permanent in [None, Some(false), Some(true)] {
            let mut p = Map::new();
            p.insert("kind".to_owned(), json!(kind));
            if let Some(b) = permanent {
                p.insert("permanent".to_owned(), json!(b));
            }
            let what = format!("GIFT {kind} permanent={permanent:?}");
            let e = ex("GIFT", Value::Object(p));
            let n = if permanent == Some(true) { 2 } else { 1 };
            assert_ids(&e, "a1", n, &what);
            let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", "GIFT");
            has(&r, "optional", json!(true), &what);
            has(&r, "chooseOpponent", json!(true), &what);
            has(&r, "gift", json!(kind), &what);
            lacks(&r, "cost", &what);
            if n == 2 {
                trig(&e, 1, &["ENTERS"], true, true, &what);
            }
            assert_round_trips(&e, &what);
        }
    }
}

/// REQ-DSL-014 (CR 702.175a): OFFSPRING = an optional additional cost and an ENTERS trigger of
/// SELF with an intervening-if.
#[test]
fn req_dsl_014_offspring_optional_cost_and_enters_trigger() {
    // CR 702.175a, CR 118.8a
    for c in costs() {
        let e = ex("OFFSPRING", json!({ "cost": c }));
        assert_ids(&e, "a1", 2, "OFFSPRING");
        let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", "OFFSPRING");
        has(&r, "cost", c.clone(), "OFFSPRING");
        has(&r, "optional", json!(true), "OFFSPRING");
        trig(&e, 1, &["ENTERS"], true, true, "OFFSPRING");
        assert_round_trips(&e, "OFFSPRING");
    }
}

/// REQ-DSL-014 (CR 702.42a): ENTWINE = an optional additional cost for choosing all modes.
#[test]
fn req_dsl_014_entwine_all_modes_cost() {
    // CR 702.42a, CR 118.8a
    for c in costs() {
        let e = ex("ENTWINE", json!({ "cost": c }));
        assert_ids(&e, "a1", 1, "ENTWINE");
        let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", "ENTWINE");
        has(&r, "cost", c.clone(), "ENTWINE");
        has(&r, "optional", json!(true), "ENTWINE");
        has(&r, "allModes", json!(true), "ENTWINE");
        assert_round_trips(&e, "ENTWINE");
    }
}

/// REQ-DSL-014 (CR 702.120a): ESCALATE = a mandatory additional cost per mode beyond the first.
#[test]
fn req_dsl_014_escalate_per_extra_mode_cost() {
    // CR 702.120a, CR 118.8a
    for c in costs() {
        let e = ex("ESCALATE", json!({ "cost": c }));
        assert_ids(&e, "a1", 1, "ESCALATE");
        let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", "ESCALATE");
        has(&r, "cost", c.clone(), "ESCALATE");
        has(&r, "optional", json!(false), "ESCALATE");
        has(&r, "perExtraMode", json!(true), "ESCALATE");
        assert_round_trips(&e, "ESCALATE");
    }
}

/// REQ-DSL-014 (CR 702.172a): SPREE = the costs associated with the chosen modes (no `cost`
/// member).
#[test]
fn req_dsl_014_spree_mode_costs() {
    // CR 702.172a
    for e in [ex("SPREE", json!({})), expand(&inst("a1", "SPREE", None))] {
        assert_ids(&e, "a1", 1, "SPREE");
        let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", "SPREE");
        has(&r, "optional", json!(false), "SPREE");
        has(&r, "modeCosts", json!(true), "SPREE");
        lacks(&r, "cost", "SPREE");
        assert_round_trips(&e, "SPREE");
    }
}

/// REQ-DSL-014 (CR 702.34a): FLASHBACK = an alternative cost from the graveyard for instant and
/// sorcery spells, and an exile-instead replacement.
#[test]
fn req_dsl_014_flashback_graveyard_alternative_and_exile_replacement() {
    // CR 702.34a, CR 118.9a, CR 614.1a
    for c in costs() {
        let e = ex("FLASHBACK", json!({ "cost": c }));
        assert_ids(&e, "a1", 2, "FLASHBACK");
        let r = rule(&e, 0, "ALT_COST_GRANT", "FLASHBACK");
        has(&r, "cost", c.clone(), "FLASHBACK");
        has(&r, "from", json!(["GRAVEYARD"]), "FLASHBACK");
        has(&r, "spellTypes", json!(["Instant", "Sorcery"]), "FLASHBACK");
        assert_kind(&e, 1, "REPLACEMENT", "FLASHBACK");
        assert_round_trips(&e, "FLASHBACK");
    }
}

/// REQ-DSL-014 (CR 702.35a): MADNESS = an alternative cost from exile, a discard-to-exile
/// replacement and the "when exiled this way" trigger.
#[test]
fn req_dsl_014_madness_exile_alternative_replacement_and_trigger() {
    // CR 702.35a, CR 118.9a, CR 614.1a
    for c in costs() {
        let e = ex("MADNESS", json!({ "cost": c }));
        assert_ids(&e, "a1", 3, "MADNESS");
        let r = rule(&e, 0, "ALT_COST_GRANT", "MADNESS");
        has(&r, "cost", c.clone(), "MADNESS");
        has(&r, "from", json!(["EXILE"]), "MADNESS");
        assert_kind(&e, 1, "REPLACEMENT", "MADNESS");
        assert_kind(&e, 2, "TRIGGERED", "MADNESS");
        assert_round_trips(&e, "MADNESS");
    }
}

/// REQ-DSL-014 (CR 702.74a): EVOKE = an alternative cost (no zone restriction) and an ENTERS
/// sacrifice trigger of SELF with an intervening-if.
#[test]
fn req_dsl_014_evoke_alternative_and_enters_trigger() {
    // CR 702.74a, CR 118.9a
    for c in costs() {
        let e = ex("EVOKE", json!({ "cost": c }));
        assert_ids(&e, "a1", 2, "EVOKE");
        let r = rule(&e, 0, "ALT_COST_GRANT", "EVOKE");
        has(&r, "cost", c.clone(), "EVOKE");
        lacks(&r, "from", "EVOKE");
        trig(&e, 1, &["ENTERS"], true, true, "EVOKE");
        assert_round_trips(&e, "EVOKE");
    }
}

/// REQ-DSL-014 (CR 702.96a, 702.96b): OVERLOAD = an alternative cost under which the spell
/// requires no targets.
#[test]
fn req_dsl_014_overload_alternative_without_targets() {
    // CR 702.96a, CR 702.96b, CR 118.9a
    for c in costs() {
        let e = ex("OVERLOAD", json!({ "cost": c }));
        assert_ids(&e, "a1", 1, "OVERLOAD");
        let r = rule(&e, 0, "ALT_COST_GRANT", "OVERLOAD");
        has(&r, "cost", c.clone(), "OVERLOAD");
        has(&r, "noTargets", json!(true), "OVERLOAD");
        assert_round_trips(&e, "OVERLOAD");
    }
}

/// REQ-DSL-014 (CR 702.103a): BESTOW = an alternative cost with the BESTOW cast mode.
#[test]
fn req_dsl_014_bestow_alternative_cast_mode() {
    // CR 702.103a, CR 118.9a
    for c in costs() {
        let e = ex("BESTOW", json!({ "cost": c }));
        assert_ids(&e, "a1", 1, "BESTOW");
        let r = rule(&e, 0, "ALT_COST_GRANT", "BESTOW");
        has(&r, "cost", c.clone(), "BESTOW");
        has(&r, "castMode", json!("BESTOW"), "BESTOW");
        assert_round_trips(&e, "BESTOW");
    }
}

/// REQ-DSL-014 (CR 702.109a, 608.3g): DASH = an alternative cost, an ENTERS trigger of SELF
/// with an intervening-if (return at the next end step), and haste while the dash cost was paid
/// (a conditioned static ability that adds the keyword).
#[test]
fn req_dsl_014_dash_alternative_return_trigger_and_conditional_haste() {
    // CR 702.109a, CR 608.3g, CR 118.9a
    for c in costs() {
        let e = ex("DASH", json!({ "cost": c }));
        assert_ids(&e, "a1", 3, "DASH");
        let r = rule(&e, 0, "ALT_COST_GRANT", "DASH");
        has(&r, "cost", c.clone(), "DASH");
        trig(&e, 1, &["ENTERS"], true, true, "DASH");
        assert_eq!(
            ability(&e, 2, "DASH")["effects"],
            json!([{"type": "CHAR", "layer": "6", "affected": {"ref": "SELF"},
                    "modification": {"op": "ADD_KEYWORD", "keyword": "HASTE"}}]),
            "DASH.k2: haste"
        );
        assert!(
            non_empty(&ability(&e, 2, "DASH")["condition"]),
            "DASH.k2: a non-empty ability condition"
        );
        assert_round_trips(&e, "DASH");
    }
}

/// REQ-DSL-014 (CR 702.152a, 702.152b, 608.3g): BLITZ = an alternative cost, an ENTERS
/// trigger with an intervening-if (sacrifice at the next end step), conditioned haste, and a
/// conditioned graveyard-arrival trigger of SELF (draw a card).
#[test]
fn req_dsl_014_blitz_alternative_sacrifice_haste_and_draw() {
    // CR 702.152a, CR 702.152b, CR 608.3g, CR 118.9a
    for c in costs() {
        let e = ex("BLITZ", json!({ "cost": c }));
        assert_ids(&e, "a1", 4, "BLITZ");
        let r = rule(&e, 0, "ALT_COST_GRANT", "BLITZ");
        has(&r, "cost", c.clone(), "BLITZ");
        trig(&e, 1, &["ENTERS"], false, true, "BLITZ");
        assert_eq!(
            ability(&e, 2, "BLITZ")["effects"],
            json!([{"type": "CHAR", "layer": "6", "affected": {"ref": "SELF"},
                    "modification": {"op": "ADD_KEYWORD", "keyword": "HASTE"}}]),
            "BLITZ.k2: haste"
        );
        assert!(
            non_empty(&ability(&e, 2, "BLITZ")["condition"]),
            "BLITZ.k2: a non-empty ability condition"
        );
        let k3 = trig(
            &e,
            3,
            &["DIES", "PUT_INTO_GRAVEYARD", "ZONE_CHANGE"],
            true,
            false,
            "BLITZ",
        );
        assert!(
            non_empty(&k3["condition"]),
            "BLITZ.k3: a non-empty ability condition: {k3}"
        );
        assert_round_trips(&e, "BLITZ");
    }
}

/// REQ-DSL-014 (CR 702.138a-d, 614.1c): ESCAPE = an alternative cost from the graveyard; with
/// `counters`, an "escapes with" replacement; never an exile-instead replacement (the baseline
/// has none).
#[test]
fn req_dsl_014_escape_with_and_without_counters() {
    // CR 702.138a, CR 702.138c, CR 702.138d, CR 614.1c
    for c in costs() {
        let plain = ex("ESCAPE", json!({ "cost": c }));
        assert_ids(&plain, "a1", 1, "ESCAPE");
        let r = rule(&plain, 0, "ALT_COST_GRANT", "ESCAPE");
        has(&r, "cost", c.clone(), "ESCAPE");
        has(&r, "from", json!(["GRAVEYARD"]), "ESCAPE");
        assert!(plain.replacements().is_empty(), "ESCAPE: no replacement");
        assert_round_trips(&plain, "ESCAPE");
        for count in [1, 3, MAX_N] {
            let what = format!("ESCAPE counters {count}");
            let e = ex(
                "ESCAPE",
                json!({ "cost": c, "counters": {"kind": "P1P1", "count": count} }),
            );
            assert_ids(&e, "a1", 2, &what);
            let r = rule(&e, 0, "ALT_COST_GRANT", "ESCAPE");
            has(&r, "cost", c.clone(), &what);
            has(&r, "from", json!(["GRAVEYARD"]), &what);
            assert_kind(&e, 1, "REPLACEMENT", &what);
            assert_eq!(
                e.replacements().len(),
                1,
                "{what}: only the enters-with one"
            );
            assert_round_trips(&e, &what);
        }
    }
}

/// REQ-DSL-014 (CR 702.143a, 702.143b): FORETELL = an alternative cost from exile for a
/// foretold card, with a `specialAction` member (the foretell exile is a special action).
#[test]
fn req_dsl_014_foretell_exile_alternative_with_special_action() {
    // CR 702.143a, CR 702.143b, CR 118.9a
    for c in costs() {
        let e = ex("FORETELL", json!({ "cost": c }));
        assert_ids(&e, "a1", 1, "FORETELL");
        let r = rule(&e, 0, "ALT_COST_GRANT", "FORETELL");
        has(&r, "cost", c.clone(), "FORETELL");
        has(&r, "from", json!(["EXILE"]), "FORETELL");
        has(&r, "requires", json!("FORETOLD"), "FORETELL");
        assert!(r.contains_key("specialAction"), "FORETELL: specialAction");
        assert_round_trips(&e, "FORETELL");
    }
}

/// REQ-DSL-014 (CR 702.146a): DISTURB = an alternative cost from the graveyard, cast
/// transformed; no replacement (no exile rider in the baseline).
#[test]
fn req_dsl_014_disturb_transformed_from_graveyard() {
    // CR 702.146a, CR 118.9a
    for c in costs() {
        let e = ex("DISTURB", json!({ "cost": c }));
        assert_ids(&e, "a1", 1, "DISTURB");
        let r = rule(&e, 0, "ALT_COST_GRANT", "DISTURB");
        has(&r, "cost", c.clone(), "DISTURB");
        has(&r, "from", json!(["GRAVEYARD"]), "DISTURB");
        has(&r, "castMode", json!("TRANSFORMED"), "DISTURB");
        assert!(e.replacements().is_empty(), "DISTURB: no replacement");
        assert_round_trips(&e, "DISTURB");
    }
}

/// REQ-DSL-014 (CR 702.173a): FREERUNNING = an alternative cost gated on combat damage by an
/// Assassin or a leader this turn.
#[test]
fn req_dsl_014_freerunning_gated_alternative() {
    // CR 702.173a, CR 118.9a
    for c in costs() {
        let e = ex("FREERUNNING", json!({ "cost": c }));
        assert_ids(&e, "a1", 1, "FREERUNNING");
        let r = rule(&e, 0, "ALT_COST_GRANT", "FREERUNNING");
        has(&r, "cost", c.clone(), "FREERUNNING");
        has(
            &r,
            "requires",
            json!("COMBAT_DAMAGE_BY_ASSASSIN_OR_LEADER"),
            "FREERUNNING",
        );
        assert_round_trips(&e, "FREERUNNING");
    }
}

/// REQ-DSL-014 (CR 702.176a, 614.1c): IMPENDING N = an alternative cost, an enters-with-time-
/// counters replacement, a not-a-creature static and an end-step trigger.
#[test]
fn req_dsl_014_impending_alternative_counters_static_and_trigger() {
    // CR 702.176a, CR 614.1c, CR 118.9a
    for c in costs() {
        for n in [1, 4, MAX_N] {
            let what = format!("IMPENDING {n}");
            let e = ex("IMPENDING", json!({ "cost": c, "n": n }));
            assert_ids(&e, "a1", 4, &what);
            let r = rule(&e, 0, "ALT_COST_GRANT", "IMPENDING");
            has(&r, "cost", c.clone(), &what);
            assert_kind(&e, 1, "REPLACEMENT", &what);
            assert_kind(&e, 2, "STATIC", &what);
            assert_kind(&e, 3, "TRIGGERED", &what);
            assert_round_trips(&e, &what);
        }
    }
}

/// REQ-DSL-014 (CR 702.180a, 702.180b; SRS 14.7 row): HARMONIZE = an alternative cost from the
/// graveyard tapping up to one creature, a COST_REDUCTION static, and an exile-instead
/// replacement.
#[test]
fn req_dsl_014_harmonize_alternative_reduction_and_exile() {
    // CR 702.180a, CR 702.180b, CR 601.2f, CR 614.1a
    for c in costs() {
        let e = ex("HARMONIZE", json!({ "cost": c }));
        assert_ids(&e, "a1", 3, "HARMONIZE");
        let r = rule(&e, 0, "ALT_COST_GRANT", "HARMONIZE");
        has(&r, "cost", c.clone(), "HARMONIZE");
        has(&r, "from", json!(["GRAVEYARD"]), "HARMONIZE");
        has(&r, "tapUpToOneCreature", json!(true), "HARMONIZE");
        rule(&e, 1, "COST_REDUCTION", "HARMONIZE");
        assert_kind(&e, 2, "REPLACEMENT", "HARMONIZE");
        assert_round_trips(&e, "HARMONIZE");
    }
}

/// REQ-DSL-014 (CR 702.185a-c, 608.3g; SRS 14.7 row): WARP = an alternative cost from the hand,
/// an ENTERS trigger of SELF with an intervening-if (exile at the next end step), and a cast
/// permission from exile after this turn.
#[test]
fn req_dsl_014_warp_hand_alternative_exile_trigger_and_permission() {
    // CR 702.185a, CR 702.185b, CR 608.3g, CR 118.9a
    for c in costs() {
        let e = ex("WARP", json!({ "cost": c }));
        assert_ids(&e, "a1", 3, "WARP");
        let r = rule(&e, 0, "ALT_COST_GRANT", "WARP");
        has(&r, "cost", c.clone(), "WARP");
        has(&r, "from", json!(["HAND"]), "WARP");
        trig(&e, 1, &["ENTERS"], true, true, "WARP");
        let p = rule(&e, 2, "CAST_PERMISSION", "WARP");
        has(&p, "from", json!(["EXILE"]), "WARP");
        has(&p, "afterTurnEnded", json!(true), "WARP");
        assert_round_trips(&e, "WARP");
    }
}

/// REQ-DSL-014 (CR 702.170a, 702.170b, 702.170d): PLOT = a no-mana alternative cost (no `cost`
/// member, `withoutMana`) from exile
/// for a plotted card (with a `specialAction` member, the plot special action), and a
/// sorcery-timing cast permission from exile after the turn it became plotted.
#[test]
fn req_dsl_014_plot_free_alternative_and_sorcery_permission() {
    // CR 702.170a, CR 702.170b, CR 702.170d, CR 118.9a
    for c in costs() {
        let e = ex("PLOT", json!({ "cost": c }));
        assert_ids(&e, "a1", 2, "PLOT");
        let r = rule(&e, 0, "ALT_COST_GRANT", "PLOT");
        has(&r, "withoutMana", json!(true), "PLOT");
        has(&r, "from", json!(["EXILE"]), "PLOT");
        has(&r, "requires", json!("PLOTTED"), "PLOT");
        assert!(r.contains_key("specialAction"), "PLOT: specialAction");
        let p = rule(&e, 1, "CAST_PERMISSION", "PLOT");
        has(&p, "from", json!(["EXILE"]), "PLOT");
        has(&p, "timing", json!("SORCERY"), "PLOT");
        has(&p, "afterTurnBecamePlotted", json!(true), "PLOT");
        assert_round_trips(&e, "PLOT");
        // Amended contract (Orchestrator, R8): no `cost` member; `withoutMana` is the free cast
        // (the DSL refuses an empty RULE `cost`).
        lacks(&r, "cost", "PLOT");
    }
}

/// REQ-DSL-014 (SRS 14.7): generated abilities carry the instance's base with ids
/// "<instance ability id>.k<N>", for any instance id and base members.
#[test]
fn req_dsl_014_generated_ids_follow_the_instance_id() {
    for id in COST {
        for aid in ["a1", "x9", "abl_3"] {
            let p = valid_params(id);
            let e = expand(&inst(aid, id, Some(p)));
            let n = e.abilities.len();
            assert!(n >= 1, "{id}");
            assert_ids(&e, aid, n, id);
        }
    }
}

// =============================================================================================
// 3. Cost kinds and "at most one alternative cost" (REQ-DSL-014; CR 118.9a, 601.2b)
// =============================================================================================

/// REQ-DSL-014 (CR 118.8a, 118.9a): `cost_kind` classifies the 25 ids as the brief lists and is
/// `None` for anything else.
#[test]
fn req_dsl_014_cost_kind_classifies_the_family() {
    for k in ALTERNATIVE {
        assert_eq!(cost_kind(k), Some(CostKind::Alternative), "{k}");
    }
    for k in ADDITIONAL {
        assert_eq!(cost_kind(k), Some(CostKind::Additional), "{k}");
    }
    for k in MODE_COST {
        assert_eq!(cost_kind(k), Some(CostKind::ModeCost), "{k}");
    }
    assert_eq!(ALTERNATIVE.len() + ADDITIONAL.len() + MODE_COST.len(), 25);
    for k in COST {
        assert!(cost_kind(k).is_some(), "{k}");
    }
    for k in [
        "MULTIKICKER",
        "FLYING",
        "",
        "kicker",
        "warp",
        "Flashback",
        "KICKER ",
        "TRAMPLE",
    ] {
        assert_eq!(cost_kind(k), None, "{k:?}");
    }
}

fn ap(k: &str, times: u64) -> AdditionalPayment {
    AdditionalPayment {
        keyword: k.to_owned(),
        times,
    }
}

/// REQ-DSL-014 (CR 118.9a, 601.2b: "A player can't apply two alternative methods of casting or
/// two alternative costs to a single spell"): every pair of the 15 alternative keywords, in
/// both orders, is `MultipleAlternatives` with the ids in input order.
#[test]
fn req_dsl_014_two_alternative_costs_are_refused_in_both_orders() {
    // CR 118.9a, CR 601.2b
    let mut pairs = 0;
    for (i, a) in ALTERNATIVE.iter().enumerate() {
        for b in &ALTERNATIVE[i + 1..] {
            for (x, y) in [(a, b), (b, a)] {
                assert_eq!(
                    check_cost_choice(&[x, y], &[]),
                    Err(CostChoiceError::MultipleAlternatives(vec![
                        (*x).to_owned(),
                        (*y).to_owned()
                    ])),
                    "{x} + {y}"
                );
                // With additional costs too: still refused.
                assert_eq!(
                    check_cost_choice(&[x, y], &[ap("KICKER", 2), ap("BUYBACK", 1)]),
                    Err(CostChoiceError::MultipleAlternatives(vec![
                        (*x).to_owned(),
                        (*y).to_owned()
                    ])),
                    "{x} + {y} with additionals"
                );
            }
            pairs += 1;
        }
    }
    assert_eq!(pairs, 105);
    // The same id twice, and three alternatives.
    for a in ALTERNATIVE {
        assert_eq!(
            check_cost_choice(&[a, a], &[]),
            Err(CostChoiceError::MultipleAlternatives(vec![
                a.to_owned(),
                a.to_owned()
            ])),
            "{a} twice"
        );
    }
    assert_eq!(
        check_cost_choice(&["WARP", "DASH", "PLOT"], &[]),
        Err(CostChoiceError::MultipleAlternatives(vec![
            "WARP".to_owned(),
            "DASH".to_owned(),
            "PLOT".to_owned()
        ]))
    );
}

/// REQ-DSL-014 (CR 118.8a, 118.9d): each single alternative cost is accepted alone and with
/// every subset of the additional and mode costs (no other exclusion); no alternative is
/// accepted with every subset too.
#[test]
fn req_dsl_014_one_alternative_with_any_additional_subset_is_accepted() {
    // CR 118.8a, CR 118.9a, CR 118.9d
    let items = [
        ap("KICKER", 1),
        ap("KICKER", 3),
        ap("BUYBACK", 1),
        ap("CASUALTY", 1),
        ap("BARGAIN", 1),
        ap("GIFT", 1),
        ap("OFFSPRING", 1),
        ap("SQUAD", 2),
        ap("ENTWINE", 1),
        ap("ESCALATE", 2),
        ap("SPREE", 3),
    ];
    let alts: Vec<Vec<&str>> = std::iter::once(Vec::new())
        .chain(ALTERNATIVE.iter().map(|a| vec![*a]))
        .collect();
    for mask in 0u32..(1 << items.len()) {
        let subset: Vec<AdditionalPayment> = items
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, p)| p.clone())
            .collect();
        for alt in &alts {
            assert_eq!(
                check_cost_choice(alt, &subset),
                Ok(()),
                "{alt:?} + {subset:?}"
            );
        }
    }
    // Every additional / mode-cost keyword once, alone.
    for k in ADDITIONAL.iter().chain(MODE_COST.iter()) {
        assert_eq!(check_cost_choice(&[], &[ap(k, 1)]), Ok(()), "{k}");
    }
    // Repeatable ones any number of times.
    for k in REPEATABLE {
        for t in [2, 3, 17, u64::MAX] {
            assert_eq!(check_cost_choice(&[], &[ap(k, t)]), Ok(()), "{k} x{t}");
        }
    }
}

/// REQ-DSL-014 (R12): each error variant, and the pinned validation order: UnknownKeyword
/// (alternative ids first, then additional, input order), NotAlternative,
/// MultipleAlternatives, NotAdditional, ZeroTimes, NotRepeatable.
#[test]
fn req_dsl_014_cost_choice_errors_and_validation_order() {
    use CostChoiceError as E;
    let s = |x: &str| x.to_owned();
    // UnknownKeyword
    for unknown in ["MULTIKICKER", "FLYING", "", "kicker", "NOPE"] {
        assert_eq!(
            check_cost_choice(&[unknown], &[]),
            Err(E::UnknownKeyword(s(unknown))),
            "{unknown:?} as alternative"
        );
        assert_eq!(
            check_cost_choice(&[], &[ap(unknown, 1)]),
            Err(E::UnknownKeyword(s(unknown))),
            "{unknown:?} as additional"
        );
    }
    // Alternative ids first, then additional, in input order.
    assert_eq!(
        check_cost_choice(&["NOPE_A"], &[ap("NOPE_B", 1)]),
        Err(E::UnknownKeyword(s("NOPE_A")))
    );
    assert_eq!(
        check_cost_choice(
            &["FLASHBACK"],
            &[ap("KICKER", 1), ap("NOPE_X", 1), ap("NOPE_Y", 1)]
        ),
        Err(E::UnknownKeyword(s("NOPE_X")))
    );
    assert_eq!(
        check_cost_choice(&["DASH", "NOPE_2", "NOPE_1"], &[]),
        Err(E::UnknownKeyword(s("NOPE_2")))
    );
    // Unknown before every other check.
    assert_eq!(
        check_cost_choice(&["FLASHBACK", "DASH"], &[ap("NOPE", 1)]),
        Err(E::UnknownKeyword(s("NOPE"))),
        "unknown additional while two alternatives are listed"
    );
    assert_eq!(
        check_cost_choice(&["KICKER"], &[ap("NOPE", 0)]),
        Err(E::UnknownKeyword(s("NOPE")))
    );
    assert_eq!(
        check_cost_choice(&[], &[ap("WARP", 1), ap("NOPE", 0)]),
        Err(E::UnknownKeyword(s("NOPE")))
    );
    // NotAlternative: an additional or mode-cost id as the alternative.
    for k in ADDITIONAL.iter().chain(MODE_COST.iter()) {
        assert_eq!(
            check_cost_choice(&[k], &[]),
            Err(E::NotAlternative((*k).to_owned())),
            "{k}"
        );
    }
    // NotAlternative before MultipleAlternatives.
    assert_eq!(
        check_cost_choice(&["FLASHBACK", "KICKER"], &[]),
        Err(E::NotAlternative(s("KICKER")))
    );
    assert_eq!(
        check_cost_choice(&["KICKER", "DASH"], &[ap("WARP", 0)]),
        Err(E::NotAlternative(s("KICKER")))
    );
    // MultipleAlternatives before NotAdditional / ZeroTimes / NotRepeatable.
    assert_eq!(
        check_cost_choice(&["FLASHBACK", "DASH"], &[ap("WARP", 1)]),
        Err(E::MultipleAlternatives(vec![s("FLASHBACK"), s("DASH")]))
    );
    assert_eq!(
        check_cost_choice(&["FLASHBACK", "DASH"], &[ap("BUYBACK", 0), ap("GIFT", 2)]),
        Err(E::MultipleAlternatives(vec![s("FLASHBACK"), s("DASH")]))
    );
    // NotAdditional: an alternative id as an additional payment.
    for k in ALTERNATIVE {
        assert_eq!(
            check_cost_choice(&[], &[ap(k, 1)]),
            Err(E::NotAdditional(k.to_owned())),
            "{k}"
        );
        assert_eq!(
            check_cost_choice(&["DASH"], &[ap("KICKER", 1), ap(k, 1)]),
            Err(E::NotAdditional(k.to_owned())),
            "{k} after a valid one"
        );
    }
    // NotAdditional before ZeroTimes and NotRepeatable.
    assert_eq!(
        check_cost_choice(&[], &[ap("WARP", 0)]),
        Err(E::NotAdditional(s("WARP")))
    );
    assert_eq!(
        check_cost_choice(&[], &[ap("KICKER", 0), ap("WARP", 1)]),
        Err(E::NotAdditional(s("WARP")))
    );
    assert_eq!(
        check_cost_choice(&[], &[ap("BUYBACK", 2), ap("ESCAPE", 1)]),
        Err(E::NotAdditional(s("ESCAPE")))
    );
    // ZeroTimes for every additional and mode cost.
    for k in ADDITIONAL.iter().chain(MODE_COST.iter()) {
        assert_eq!(
            check_cost_choice(&[], &[ap(k, 0)]),
            Err(E::ZeroTimes((*k).to_owned())),
            "{k}"
        );
    }
    // ZeroTimes before NotRepeatable.
    assert_eq!(
        check_cost_choice(&[], &[ap("BUYBACK", 2), ap("KICKER", 0)]),
        Err(E::ZeroTimes(s("KICKER")))
    );
    // NotRepeatable: times > 1 for every non-repeatable additional keyword.
    for k in ADDITIONAL {
        if REPEATABLE.contains(&k) {
            continue;
        }
        for t in [2, 3, u64::MAX] {
            assert_eq!(
                check_cost_choice(&["WARP"], &[ap(k, t)]),
                Err(E::NotRepeatable {
                    keyword: k.to_owned(),
                    times: t
                }),
                "{k} x{t}"
            );
        }
    }
    // Empty choice is fine.
    assert_eq!(check_cost_choice(&[], &[]), Ok(()));
}

// =============================================================================================
// 4. Combinations through the real total-cost determination (REQ-CAST-001; CR 601.2f, 118.8,
//    118.9d)
// =============================================================================================

/// The alternative-cost params used for the combinations (distinct costs; two carry a non-mana
/// item to check the ordering of `other`).
fn alt_params(k: &str) -> Value {
    let c = match k {
        "FLASHBACK" => mana("{2}{R}"),
        "EVOKE" => mana("{U}"),
        "DASH" => mana("{1}{B}"),
        "BLITZ" => mana("{2}{B}{B}"),
        "ESCAPE" => json!([mana_item("{1}{G}"), life_item(3)]),
        "DISTURB" => mana("{1}{W}"),
        "FREERUNNING" => mana("{B}"),
        "IMPENDING" => mana("{1}{G}{G}"),
        "WARP" => mana("{U}{R}"),
        "HARMONIZE" => mana("{3}{G}"),
        "OVERLOAD" => mana("{4}{R}{R}"),
        "BESTOW" => mana("{2}{W}"),
        "MADNESS" => json!([mana_item("{R}"), life_item(1)]),
        "FORETELL" => mana("{1}{U}"),
        "PLOT" => mana("{2}{R}"),
        other => panic!("not an alternative: {other}"),
    };
    if k == "IMPENDING" {
        json!({ "cost": c, "n": 4 })
    } else {
        json!({ "cost": c })
    }
}

/// The alternative cost basis of a macro: from the expanded k0 RULE's `cost` (the macro's
/// `cost` param), or `CostBasis::free(vec![])` for PLOT (CR 702.170d: "without paying its mana
/// cost").
fn alt_basis(k: &str) -> CostBasis {
    if k == "PLOT" {
        return CostBasis::free(vec![]);
    }
    let e = ex(k, alt_params(k));
    let r = rule(&e, 0, "ALT_COST_GRANT", k);
    let cost = r.get("cost").expect("an alternative cost");
    assert_eq!(cost, &alt_params(k)["cost"], "{k}: the param, verbatim");
    basis_of(&cost_items(cost))
}

/// One additional cost choice: the keyword, its params and how many times it is paid.
struct Extra {
    name: &'static str,
    keyword: &'static str,
    params: Value,
    times: usize,
}

fn extras() -> Vec<Extra> {
    vec![
        Extra {
            name: "KICKER x1",
            keyword: "KICKER",
            params: json!({"cost": mana("{2}")}),
            times: 1,
        },
        Extra {
            name: "KICKER x3",
            keyword: "KICKER",
            params: json!({"cost": mana("{1}{G}"), "multi": true}),
            times: 3,
        },
        Extra {
            name: "BUYBACK",
            keyword: "BUYBACK",
            params: json!({"cost": mana("{3}")}),
            times: 1,
        },
        Extra {
            name: "SQUAD x2",
            keyword: "SQUAD",
            params: json!({"cost": mana("{1}{W}")}),
            times: 2,
        },
        Extra {
            name: "OFFSPRING",
            keyword: "OFFSPRING",
            params: json!({"cost": mana("{2}{U}")}),
            times: 1,
        },
        Extra {
            name: "CASUALTY",
            keyword: "CASUALTY",
            params: json!({"n": 2}),
            times: 1,
        },
        Extra {
            name: "BARGAIN",
            keyword: "BARGAIN",
            params: json!({}),
            times: 1,
        },
        Extra {
            name: "GIFT",
            keyword: "GIFT",
            params: json!({"kind": "CARD"}),
            times: 1,
        },
        Extra {
            name: "ENTWINE",
            keyword: "ENTWINE",
            params: json!({"cost": [mana_item("{1}{B}"), life_item(2)]}),
            times: 1,
        },
    ]
}

/// The additional cost bases of one choice: the expanded k0 RULE's `cost` (GIFT has none: a
/// free basis), once per payment.
fn extra_bases(x: &Extra) -> Vec<CostBasis> {
    let e = ex(x.keyword, x.params.clone());
    let r = rule(&e, 0, "ADDITIONAL_COST_REQUIRE", x.keyword);
    let b = match r.get("cost") {
        Some(c) => basis_of(&cost_items(c)),
        None => CostBasis::free(vec![]),
    };
    vec![b; x.times]
}

/// The oracle: the component-wise sum of the bases and their non-mana items in order.
fn expected(bases: &[&CostBasis]) -> (ManaComponent, Vec<CostAST>) {
    let mut m = ManaComponent::default();
    let mut other = Vec::new();
    for b in bases {
        if let ManaPart::Payable(c) = b.mana {
            add_comp(&mut m, &c);
        }
        other.extend(b.other.iter().cloned());
    }
    (m, other)
}

fn no_stages() -> CostStages {
    CostStages {
        grants: Vec::new(),
        increases: Vec::new(),
        reductions: Vec::new(),
        total_effects: Vec::new(),
    }
}

fn payable(l: &LockedCost) -> ManaComponent {
    match l.mana() {
        ManaPart::Payable(m) => *m,
        ManaPart::Unpayable => panic!("expected a payable total"),
    }
}

/// REQ-CAST-001, REQ-DSL-014 (CR 601.2f, 118.8a, 118.8d, 118.9c, 118.9d): every alternative
/// cost (14 from their `cost` param, PLOT free) combined with each additional cost (KICKER x1
/// and x3, BUYBACK, SQUAD x2, OFFSPRING, CASUALTY, BARGAIN, GIFT, ENTWINE) and with all of them
/// locks in the alternative cost plus the additional costs (mana summed component-wise,
/// non-mana items appended in order); the card's own mana cost basis is never changed.
#[test]
fn req_cast_001_alternative_plus_additional_costs_lock_in_the_sum() {
    // CR 601.2f, CR 118.8a, CR 118.8d, CR 118.9c, CR 118.9d
    let card = basis_of(&[CostAST::PayMana {
        mana: ManaCostDSL::parse("{5}{G}{G}").expect("parses"),
    }]);
    let card_before = card.clone();
    let xs = extras();
    for alt in ALTERNATIVE {
        let a = alt_basis(alt);
        let a_before = a.clone();
        // Each additional cost on its own.
        for x in &xs {
            let adds = extra_bases(x);
            let locked = determine_total_cost(&a, &adds, &no_stages(), &[]).expect("a total cost");
            let mut all: Vec<&CostBasis> = vec![&a];
            all.extend(adds.iter());
            let (m, other) = expected(&all);
            assert_eq!(payable(&locked), m, "{alt} + {}: mana", x.name);
            assert_eq!(
                locked.other(),
                other.as_slice(),
                "{alt} + {}: other",
                x.name
            );
            assert_eq!(locked.life_payment(), 0, "{alt} + {}", x.name);
            assert_ne!(
                payable(&locked),
                comp("{5}{G}{G}"),
                "{alt} + {}: the card's mana cost is not the basis",
                x.name
            );
        }
        // All of them together, in the listed order.
        let adds: Vec<CostBasis> = xs.iter().flat_map(extra_bases).collect();
        let locked = determine_total_cost(&a, &adds, &no_stages(), &[]).expect("a total cost");
        let mut all: Vec<&CostBasis> = vec![&a];
        all.extend(adds.iter());
        let (m, other) = expected(&all);
        assert_eq!(payable(&locked), m, "{alt} + all: mana");
        assert_eq!(locked.other(), other.as_slice(), "{alt} + all: other");
        // CR 118.9c, 118.8d: neither the alternative nor the card's mana cost changed.
        assert_eq!(a, a_before, "{alt}: alternative basis unchanged");
        assert_eq!(card, card_before, "{alt}: the card's mana cost unchanged");
    }
}

/// REQ-CAST-001 (CR 601.2f, 118.9d): concrete totals: FLASHBACK {2}{R} + KICKER {2} x1 =
/// {4}{R}; ESCAPE {1}{G} + 3 life + ENTWINE {1}{B} + 2 life + BUYBACK {3} = {5}{B}{G} with the
/// life items in order; PLOT (free) + SQUAD {1}{W} x2 = {2}{W}{W}; PLOT alone = {0}.
#[test]
fn req_cast_001_concrete_alternative_totals() {
    // CR 601.2f, CR 118.9d, CR 702.170d
    let xs = extras();
    let by = |n: &str| {
        xs.iter()
            .find(|x| x.name == n)
            .map(extra_bases)
            .expect("an extra")
    };
    let l = determine_total_cost(&alt_basis("FLASHBACK"), &by("KICKER x1"), &no_stages(), &[])
        .expect("total");
    assert_eq!(payable(&l), comp("{4}{R}"));
    assert!(l.other().is_empty());

    let mut adds = by("ENTWINE");
    adds.extend(by("BUYBACK"));
    let l = determine_total_cost(&alt_basis("ESCAPE"), &adds, &no_stages(), &[]).expect("total");
    assert_eq!(payable(&l), comp("{5}{B}{G}"));
    let lives: Vec<Value> = l
        .other()
        .iter()
        .map(|c| serde_json::to_value(c).expect("ser"))
        .collect();
    assert_eq!(lives, vec![life_item(3), life_item(2)], "alternative first");

    let l = determine_total_cost(&alt_basis("PLOT"), &by("SQUAD x2"), &no_stages(), &[])
        .expect("total");
    assert_eq!(payable(&l), comp("{2}{W}{W}"));
    let l = determine_total_cost(&alt_basis("PLOT"), &[], &no_stages(), &[]).expect("total");
    assert!(payable(&l).is_zero(), "PLOT alone is {{0}}");
    let l =
        determine_total_cost(&alt_basis("PLOT"), &by("GIFT"), &no_stages(), &[]).expect("total");
    assert!(payable(&l).is_zero(), "PLOT + GIFT is {{0}}");
}

/// A generic `COST_REDUCTION` entry of `{amount}` (a HARMONIZE-style reduction by the tapped
/// creature's power).
fn reduction(id: u64, amount: u64) -> RuleEntry {
    let mut modification = RuleModification::new(RuleKind::CostReduction);
    modification.cost = Some(vec![CostAST::PayMana {
        mana: ManaCostDSL::parse(&format!("{{{amount}}}")).expect("parses"),
    }]);
    RuleEntry {
        id: EffectId::new(id),
        players: BTreeSet::from([PlayerId::new(1)]),
        controller: PlayerId::new(1),
        source: None,
        timestamp: Timestamp::new(id),
        modification,
    }
}

fn reduced(a: &CostBasis, adds: &[CostBasis], power: u64) -> ManaComponent {
    let st = CostStages {
        grants: Vec::new(),
        increases: Vec::new(),
        reductions: vec![reduction(7, power)],
        total_effects: Vec::new(),
    };
    let step = ReductionStep {
        id: EffectId::new(7),
        hybrid_halves: Vec::new(),
    };
    payable(&determine_total_cost(a, adds, &st, &[step]).expect("a total cost"))
}

/// REQ-CAST-001, REQ-DSL-014 (CR 702.180b, 601.2f: "It can't be reduced to less than {0}"):
/// a HARMONIZE-style generic reduction by power 2 and by power 0 reduces generic mana only,
/// after the additional costs are added, and never below {0}.
#[test]
fn req_cast_001_harmonize_reduction_generic_only_never_below_zero() {
    // CR 702.180b, CR 601.2f, CR 118.9d
    let h = alt_basis("HARMONIZE"); // {3}{G}
    let xs = extras();
    let kicker = extra_bases(&xs[0]); // {2}
    assert_eq!(reduced(&h, &[], 2), comp("{1}{G}"));
    assert_eq!(reduced(&h, &[], 0), comp("{3}{G}"));
    assert_eq!(
        reduced(&h, &kicker, 2),
        comp("{3}{G}"),
        "reduction after additional"
    );
    assert_eq!(reduced(&h, &kicker, 0), comp("{5}{G}"));
    // Generic part smaller than the power: generic floors at 0, colored untouched.
    let small = basis_of(&cost_items(&mana("{1}{G}")));
    assert_eq!(reduced(&small, &[], 2), comp("{G}"));
    let only_colored = basis_of(&cost_items(&mana("{G}{G}")));
    assert_eq!(reduced(&only_colored, &[], 2), comp("{G}{G}"));
    // Reduced to nothing: {0}.
    let one = basis_of(&cost_items(&mana("{1}")));
    let z = reduced(&one, &[], 2);
    assert!(z.is_zero(), "{{1}} - 2 = {{0}}");
    assert_eq!(z, ManaComponent::default());
    for power in 0..8u64 {
        let r = reduced(&h, &kicker, power);
        assert_eq!(r.green, 1, "power {power}: colored untouched");
        assert_eq!(r.generic, 5u64.saturating_sub(power), "power {power}");
    }
}

/// REQ-CAST-001 (CR 601.2f, 118.8a; property): the order of the additional costs does not
/// change the locked mana total (fixed-seed shuffles, every alternative).
#[test]
fn req_cast_001_prop_additional_cost_order_does_not_change_mana() {
    // CR 601.2f, CR 118.8a
    let xs = extras();
    let mut rng = Rng(0x0072_C057_0000_0072);
    for alt in ALTERNATIVE {
        let a = alt_basis(alt);
        let mut adds: Vec<CostBasis> = xs.iter().flat_map(extra_bases).collect();
        let base = payable(&determine_total_cost(&a, &adds, &no_stages(), &[]).expect("total"));
        for _ in 0..40 {
            rng.shuffle(&mut adds);
            let take = rng.below(adds.len() as u64 + 1) as usize;
            let got = payable(&determine_total_cost(&a, &adds, &no_stages(), &[]).expect("total"));
            assert_eq!(got, base, "{alt}: shuffled");
            // A random prefix in two different orders gives the same mana too.
            let mut part: Vec<CostBasis> = adds[..take].to_vec();
            let one = payable(&determine_total_cost(&a, &part, &no_stages(), &[]).expect("t"));
            part.reverse();
            let two = payable(&determine_total_cost(&a, &part, &no_stages(), &[]).expect("t"));
            assert_eq!(one, two, "{alt}: prefix of {take} reversed");
        }
    }
}

// =============================================================================================
// 5. Spell history (REQ-CORE-007; CR 400.7d, 607.2i, 707.10, 601.2i)
// =============================================================================================

fn hist(alt: Option<&str>, adds: &[AdditionalPayment]) -> SpellHistory {
    let mut h = SpellHistory::default();
    record_spell_history(&mut h, alt, adds);
    h
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn flags(items: &[&str]) -> BTreeMap<String, bool> {
    items.iter().map(|s| ((*s).to_owned(), true)).collect()
}

/// REQ-CORE-007 (CR 400.7d, 607.2i, 702.33d): kicked once and three times, buyback, squad x2
/// and gifted record the lowercase key once per payment and the declared intent.
#[test]
fn req_core_007_additional_costs_recorded() {
    // CR 400.7d, CR 607.2i, CR 702.33d
    let h = hist(None, &[ap("KICKER", 1)]);
    assert_eq!(h.costs_paid, strings(&["kicker"]));
    assert_eq!(h.additional_costs, flags(&["kicker"]));
    assert_eq!(h.cast_face, None);
    assert_eq!(paid_times(&h, "kicker"), 1);
    assert!(was_cast_with(&h, "kicker"));

    let h = hist(None, &[ap("KICKER", 3)]);
    assert_eq!(h.costs_paid, strings(&["kicker", "kicker", "kicker"]));
    assert_eq!(h.additional_costs, flags(&["kicker"]));
    assert_eq!(paid_times(&h, "kicker"), 3);

    let h = hist(None, &[ap("BUYBACK", 1)]);
    assert_eq!(h.costs_paid, strings(&["buyback"]));
    assert_eq!(h.additional_costs, flags(&["buyback"]));
    assert!(was_cast_with(&h, "buyback"));

    let h = hist(None, &[ap("SQUAD", 2)]);
    assert_eq!(h.costs_paid, strings(&["squad", "squad"]));
    assert_eq!(paid_times(&h, "squad"), 2);

    let h = hist(None, &[ap("GIFT", 1)]);
    assert_eq!(h.costs_paid, strings(&["gift"]));
    assert_eq!(h.additional_costs, flags(&["gift"]));
    assert!(was_cast_with(&h, "gift"), "gifted (CR 702.174k)");

    // Mode costs record like additional ones.
    let h = hist(None, &[ap("ESCALATE", 2), ap("SPREE", 1)]);
    assert_eq!(h.costs_paid, strings(&["escalate", "escalate", "spree"]));
    assert_eq!(h.additional_costs, flags(&["escalate", "spree"]));

    // Several in input order.
    let h = hist(None, &[ap("BUYBACK", 1), ap("KICKER", 2), ap("GIFT", 1)]);
    assert_eq!(
        h.costs_paid,
        strings(&["buyback", "kicker", "kicker", "gift"])
    );
    assert_eq!(h.additional_costs, flags(&["buyback", "gift", "kicker"]));
}

/// REQ-CORE-007 (CR 400.7d, 702.185c): an alternative cost pushes its key once and never
/// touches `additional_costs`; only BESTOW and DISTURB set `cast_face`.
#[test]
fn req_core_007_alternative_costs_recorded() {
    // CR 400.7d, CR 702.185c, CR 702.103a, CR 702.146a
    for alt in ALTERNATIVE {
        let key = alt.to_ascii_lowercase();
        let h = hist(Some(alt), &[]);
        assert_eq!(h.costs_paid, vec![key.clone()], "{alt}");
        assert!(h.additional_costs.is_empty(), "{alt}: no additional flag");
        assert_eq!(paid_times(&h, &key), 1, "{alt}");
        assert!(was_cast_with(&h, &key), "{alt}");
        let want_face = matches!(alt, "BESTOW" | "DISTURB").then(|| key.clone());
        assert_eq!(h.cast_face, want_face, "{alt}: cast_face");
        // A preset face is overwritten only by BESTOW / DISTURB.
        let mut h = SpellHistory {
            cast_face: Some("front".to_owned()),
            ..SpellHistory::default()
        };
        record_spell_history(&mut h, Some(alt), &[]);
        let want = if matches!(alt, "BESTOW" | "DISTURB") {
            Some(key.clone())
        } else {
            Some("front".to_owned())
        };
        assert_eq!(h.cast_face, want, "{alt}: preset face");
    }
    // The named cases of the brief.
    assert!(was_cast_with(&hist(Some("WARP"), &[]), "warp"), "warped");
    assert!(
        was_cast_with(&hist(Some("ESCAPE"), &[]), "escape"),
        "escaped"
    );
    assert_eq!(
        hist(Some("BESTOW"), &[]).cast_face,
        Some("bestow".to_owned())
    );
    assert_eq!(
        hist(Some("DISTURB"), &[]).cast_face,
        Some("disturb".to_owned())
    );
    assert_eq!(hist(Some("FLASHBACK"), &[]).cast_face, None);
    assert_eq!(hist(Some("PLOT"), &[]).cast_face, None);
}

/// REQ-CORE-007 (CR 400.7d, 118.9d): an alternative plus additional costs together; x_value
/// and mana_spent are never touched; calling twice appends; the Memory round-trip.
#[test]
fn req_core_007_combined_history_preserves_other_fields() {
    // CR 400.7d, CR 118.9d, CR 601.2i
    let mut mana = BTreeMap::new();
    mana.insert(("R".to_owned(), "LAND".to_owned()), 2i64);
    mana.insert(("C".to_owned(), "ARTIFACT".to_owned()), 1i64);
    let mut h = SpellHistory {
        x_value: Some(4),
        mana_spent: mana.clone(),
        ..SpellHistory::default()
    };
    record_spell_history(&mut h, Some("DASH"), &[ap("KICKER", 2), ap("BUYBACK", 1)]);
    let mut sorted = h.costs_paid.clone();
    sorted.sort();
    assert_eq!(sorted, strings(&["buyback", "dash", "kicker", "kicker"]));
    let adds: Vec<&String> = h.costs_paid.iter().filter(|k| *k != "dash").collect();
    assert_eq!(
        adds,
        vec!["kicker", "kicker", "buyback"],
        "additional in input order"
    );
    assert_eq!(h.additional_costs, flags(&["buyback", "kicker"]));
    assert_eq!(h.x_value, Some(4), "x_value untouched");
    assert_eq!(h.mana_spent, mana, "mana_spent untouched");
    assert_eq!(h.cast_face, None);
    assert!(h.exiled_to_pay.is_empty());
    assert_eq!(paid_times(&h, "dash"), 1);
    assert_eq!(paid_times(&h, "kicker"), 2);
    assert_eq!(paid_times(&h, "buyback"), 1);

    // Calling twice appends.
    let before = h.costs_paid.len();
    record_spell_history(&mut h, None, &[ap("KICKER", 1)]);
    assert_eq!(h.costs_paid.len(), before + 1);
    assert_eq!(h.costs_paid.last(), Some(&"kicker".to_owned()));
    assert_eq!(paid_times(&h, "kicker"), 3);
    assert_eq!(h.x_value, Some(4));

    // Memory round-trip.
    let mut m = Memory::new();
    assert_eq!(m.spell_history(), None);
    m.set_spell_history(h.clone());
    assert_eq!(m.spell_history(), Some(&h));

    // Records what it is given, without validation (two alternatives, zero times).
    let mut raw = SpellHistory::default();
    record_spell_history(&mut raw, Some("WARP"), &[ap("BUYBACK", 0)]);
    assert_eq!(raw.costs_paid, strings(&["warp"]));
    assert_eq!(raw.additional_costs, flags(&["buyback"]));
    assert_eq!(paid_times(&raw, "buyback"), 0);
    assert!(was_cast_with(&raw, "buyback"), "declared intent counts");
}

/// REQ-CORE-007 (CR 607.2i): `was_cast_with` is false for an unpaid or unknown keyword and
/// reads the declared intent; `paid_times` counts occurrences.
#[test]
fn req_core_007_was_cast_with_and_paid_times() {
    // CR 607.2i, CR 400.7d
    let empty = SpellHistory::default();
    for k in ["kicker", "warp", "gift", "escape", "nope", ""] {
        assert!(!was_cast_with(&empty, k), "{k}");
        assert_eq!(paid_times(&empty, k), 0, "{k}");
    }
    let h = hist(Some("WARP"), &[ap("KICKER", 1)]);
    assert!(!was_cast_with(&h, "buyback"), "unpaid");
    assert!(!was_cast_with(&h, "nope"), "unknown");
    assert_eq!(paid_times(&h, "buyback"), 0);
    // A declared-false intent with no payment is not cast-with.
    let mut f = SpellHistory::default();
    f.additional_costs.insert("kicker".to_owned(), false);
    assert!(!was_cast_with(&f, "kicker"));
    // A declared intent with no recorded payment is.
    let mut t = SpellHistory::default();
    t.additional_costs.insert("gift".to_owned(), true);
    assert!(was_cast_with(&t, "gift"));
    assert_eq!(paid_times(&t, "gift"), 0);
    // A payment with no flag is (e.g. an alternative).
    let mut p = SpellHistory::default();
    p.costs_paid.push("escape".to_owned());
    p.costs_paid.push("escape".to_owned());
    assert!(was_cast_with(&p, "escape"));
    assert_eq!(paid_times(&p, "escape"), 2);
}

/// REQ-CORE-007 (CR 607.2i, 707.10): `additional_costs` is the same for any order of the same
/// payments, `costs_paid` the same multiset, and a clone (a copy copies the decisions) compares
/// equal.
#[test]
fn req_core_007_order_independence_and_copies() {
    // CR 607.2i, CR 707.10
    let pays = vec![
        ap("KICKER", 2),
        ap("BUYBACK", 1),
        ap("GIFT", 1),
        ap("SQUAD", 3),
        ap("CASUALTY", 1),
    ];
    let base = hist(Some("BLITZ"), &pays);
    let mut base_sorted = base.costs_paid.clone();
    base_sorted.sort();
    let mut rng = Rng(0x0072_0707_1000_0072);
    for _ in 0..60 {
        let mut p = pays.clone();
        rng.shuffle(&mut p);
        let h = hist(Some("BLITZ"), &p);
        assert_eq!(h.additional_costs, base.additional_costs, "{p:?}");
        let mut s = h.costs_paid.clone();
        s.sort();
        assert_eq!(s, base_sorted, "{p:?}");
        for k in ["kicker", "buyback", "gift", "squad", "casualty", "blitz"] {
            assert_eq!(paid_times(&h, k), paid_times(&base, k), "{k}");
        }
    }
    let copy = base.clone();
    assert_eq!(
        copy, base,
        "a copy of the spell copies the decisions (CR 707.10)"
    );
    for k in ["kicker", "squad", "blitz"] {
        assert_eq!(paid_times(&copy, k), paid_times(&base, k));
        assert_eq!(was_cast_with(&copy, k), was_cast_with(&base, k));
    }
}

// =============================================================================================
// 6. Parameters (REQ-DSL-014; R12)
// =============================================================================================

/// REQ-DSL-014 (R12): an undeclared param is `UnknownParam`, the ascending-first one reported.
#[test]
fn req_dsl_014_cost_unknown_params() {
    for k in COST {
        let mut p = valid_map(k);
        p.insert("zzz".to_owned(), json!(1));
        assert_eq!(
            reg().expand(&inst_map("a1", k, p.clone())),
            Err(KeywordError::UnknownParam {
                keyword: k.to_owned(),
                param: "zzz".to_owned()
            }),
            "{k}"
        );
        p.insert("aaa".to_owned(), json!(null));
        p.insert("mmm".to_owned(), json!("x"));
        assert_eq!(
            reg().expand(&inst_map("a1", k, p)),
            Err(KeywordError::UnknownParam {
                keyword: k.to_owned(),
                param: "aaa".to_owned()
            }),
            "{k}: ascending"
        );
    }
    // Params another family uses are unknown here.
    for (k, extra) in [
        ("BARGAIN", "cost"),
        ("SPREE", "cost"),
        ("BUYBACK", "multi"),
        ("FLASHBACK", "n"),
        ("GIFT", "cost"),
        ("CASUALTY", "cost"),
        ("WARP", "counters"),
    ] {
        let mut p = valid_map(k);
        p.insert(extra.to_owned(), json!(1));
        assert_eq!(
            reg().expand(&inst_map("a1", k, p)),
            Err(KeywordError::UnknownParam {
                keyword: k.to_owned(),
                param: extra.to_owned()
            }),
            "{k}.{extra}"
        );
    }
}

/// REQ-DSL-014 (R12): a missing required param is `MissingParam` (absent and empty params).
#[test]
fn req_dsl_014_cost_missing_params() {
    for k in COST {
        for (name, required) in declared(k) {
            if !required {
                continue;
            }
            let mut p = valid_map(k);
            p.remove(name);
            assert_eq!(
                reg().expand(&inst_map("a1", k, p)),
                Err(KeywordError::MissingParam {
                    keyword: k.to_owned(),
                    param: name.to_owned()
                }),
                "{k}: no {name}"
            );
        }
        let required: Vec<&str> = declared(k)
            .into_iter()
            .filter(|(_, r)| *r)
            .map(|(n, _)| n)
            .collect();
        if required.len() == 1 {
            let want = KeywordError::MissingParam {
                keyword: k.to_owned(),
                param: required[0].to_owned(),
            };
            assert_eq!(err_of(k, None), want, "{k}: absent params");
            assert_eq!(err_of(k, Some(json!({}))), want, "{k}: empty params");
        } else if required.len() > 1 {
            assert!(
                matches!(err_of(k, None), KeywordError::MissingParam { .. }),
                "{k}: absent params"
            );
        }
    }
}

/// The macros with a `cost` param.
fn with_cost() -> Vec<&'static str> {
    COST.iter()
        .copied()
        .filter(|k| declared(k).iter().any(|(n, _)| *n == "cost"))
        .collect()
}

/// REQ-DSL-014 (R12): a `cost` that is null, not an array, empty, or holds a non-CostAST
/// element (including the `{"type":"PAY_LIFE","amount":3}` shorthand) is `BadParam`.
#[test]
fn req_dsl_014_bad_cost_is_bad_param() {
    let bad = vec![
        Value::Null,
        json!(1),
        json!("{1}{R}"),
        json!(true),
        json!({}),
        mana_item("{1}{R}"),
        json!([]),
        json!([1]),
        json!([null]),
        json!(["{1}{R}"]),
        json!([[]]),
        json!([{}]),
        json!([{"type": "PAY_LIFE", "amount": 3}]),
        json!([mana_item("{1}{R}"), {"type": "PAY_LIFE", "amount": 3}]),
        json!([{"cost": "PAY_MANA", "mana": "not mana"}]),
        json!([{"cost": "PAY_MANA"}]),
        json!([{"cost": "NOT_A_COST"}]),
        json!([{"cost": "PAY_LIFE", "amount": "three"}]),
    ];
    let ks = with_cost();
    assert_eq!(
        ks.len(),
        21,
        "every macro but BARGAIN, CASUALTY, GIFT, SPREE"
    );
    for k in ks {
        for v in &bad {
            let mut p = valid_map(k);
            p.insert("cost".to_owned(), v.clone());
            let e = reg()
                .expand(&inst_map("a1", k, p))
                .expect_err(&format!("{k}: cost {v} should be refused"));
            assert!(is_bad(&e, k, "cost"), "{k}: cost {v}: {e:?}");
        }
    }
}

/// REQ-DSL-014 (R12): `n` that is not an integer in 1..=2^53-1 is `BadParam` (CASUALTY,
/// IMPENDING); 1 and 2^53 - 1 are accepted.
#[test]
fn req_dsl_014_bad_n_is_bad_param() {
    let float: Value = serde_json::from_str("1.5").expect("json");
    let bad = vec![
        json!(0),
        json!(-1),
        float,
        json!("1"),
        Value::Null,
        json!(true),
        json!([1]),
        json!(1u64 << 53),
        json!(u64::MAX),
        json!(i64::MIN),
        json!({"LITERAL": 1}),
    ];
    for k in ["CASUALTY", "IMPENDING"] {
        for v in &bad {
            let mut p = valid_map(k);
            p.insert("n".to_owned(), v.clone());
            let e = reg()
                .expand(&inst_map("a1", k, p))
                .expect_err(&format!("{k}: n {v} should be refused"));
            assert!(is_bad(&e, k, "n"), "{k}: n {v}: {e:?}");
        }
        for v in [json!(1), json!(MAX_N)] {
            let mut p = valid_map(k);
            p.insert("n".to_owned(), v.clone());
            assert!(reg().expand(&inst_map("a1", k, p)).is_ok(), "{k}: n {v}");
        }
    }
}

/// REQ-DSL-014 (R12): KICKER `multi` and GIFT `permanent` not a boolean, a GIFT `kind` outside
/// the six names, and a malformed ESCAPE `counters` are `BadParam`.
#[test]
fn req_dsl_014_bad_flags_kinds_and_counters() {
    for v in [
        json!("true"),
        json!(1),
        json!(0),
        Value::Null,
        json!([]),
        json!({}),
    ] {
        let mut p = valid_map("KICKER");
        p.insert("multi".to_owned(), v.clone());
        let e = reg()
            .expand(&inst_map("a1", "KICKER", p))
            .expect_err("bad multi");
        assert!(is_bad(&e, "KICKER", "multi"), "multi {v}: {e:?}");
        let mut p = valid_map("GIFT");
        p.insert("permanent".to_owned(), v.clone());
        let e = reg()
            .expand(&inst_map("a1", "GIFT", p))
            .expect_err("bad permanent");
        assert!(is_bad(&e, "GIFT", "permanent"), "permanent {v}: {e:?}");
    }
    for v in [
        json!("food"),
        json!("Food"),
        json!(""),
        json!("CLUE"),
        json!("FOOD "),
        json!(1),
        Value::Null,
        json!(["FOOD"]),
        json!({"kind": "FOOD"}),
    ] {
        let e = err_of("GIFT", Some(json!({ "kind": v })));
        assert!(is_bad(&e, "GIFT", "kind"), "kind {v}: {e:?}");
    }
    let bad_counters = vec![
        Value::Null,
        json!(1),
        json!("P1P1"),
        json!([]),
        json!({}),
        json!({"kind": "P1P1"}),
        json!({"count": 1}),
        json!({"kind": "", "count": 1}),
        json!({"kind": 1, "count": 1}),
        json!({"kind": null, "count": 1}),
        json!({"kind": "P1P1", "count": 0}),
        json!({"kind": "P1P1", "count": -1}),
        json!({"kind": "P1P1", "count": "1"}),
        json!({"kind": "P1P1", "count": 1u64 << 53}),
        json!({"kind": "P1P1", "count": null}),
        json!({"kind": "P1P1", "count": [1]}),
        json!({"kind": "P1P1", "count": serde_json::from_str::<Value>("1.5").expect("j")}),
    ];
    for v in bad_counters {
        let mut p = valid_map("ESCAPE");
        p.insert("counters".to_owned(), v.clone());
        let e = reg()
            .expand(&inst_map("a1", "ESCAPE", p))
            .expect_err(&format!("counters {v}"));
        assert!(is_bad(&e, "ESCAPE", "counters"), "counters {v}: {e:?}");
    }
}

const PKEYS: [&str; 10] = [
    "cost",
    "n",
    "multi",
    "kind",
    "permanent",
    "counters",
    "count",
    "mana",
    "amount",
    "zzz",
];

const PSTRINGS: [&str; 12] = [
    "PAY_MANA",
    "PAY_LIFE",
    "{1}{R}",
    "FOOD",
    "",
    "LITERAL",
    "\u{0}",
    "\u{FFFF}",
    "SACRIFICE",
    "{X}",
    "P1P1",
    "{9999999999}",
];

fn random_json(rng: &mut Rng, depth: u32) -> Value {
    let pick = if depth == 0 {
        rng.below(7)
    } else {
        rng.below(11)
    };
    match pick {
        0 => Value::Null,
        1 => Value::Bool(rng.below(2) == 0),
        2 => json!(rng.next_u64()),
        3 => json!(rng.next_u64() as i64),
        4 => {
            // A JSON float built from text (no float arithmetic in the test, R3).
            let text = format!("{}.{}e{}", rng.below(70), rng.below(100), rng.below(300));
            serde_json::from_str(&text).unwrap_or(Value::Null)
        }
        5 => json!(PSTRINGS[rng.below(PSTRINGS.len() as u64) as usize]),
        6 => json!(rng.below(10) as i64 - 3),
        7 => mana_item(PSTRINGS[rng.below(PSTRINGS.len() as u64) as usize]),
        8 | 9 => {
            let mut m = Map::new();
            for _ in 0..rng.below(4) {
                let k = PKEYS[rng.below(PKEYS.len() as u64) as usize];
                m.insert(k.to_owned(), random_json(rng, depth - 1));
            }
            Value::Object(m)
        }
        _ => Value::Array(
            (0..rng.below(4))
                .map(|_| random_json(rng, depth - 1))
                .collect(),
        ),
    }
}

/// Nested arrays and objects to `depth`.
fn deep(depth: u32) -> Value {
    let mut v = json!(1);
    for i in 0..depth {
        v = if i % 2 == 0 {
            json!([v])
        } else {
            json!({ "cost": v })
        };
    }
    v
}

/// The special hostile values of the brief.
fn hostile() -> Vec<Value> {
    let mut wide = Map::new();
    for i in 0..10_000 {
        wide.insert(format!("m{i:05}"), json!(i));
    }
    vec![
        Value::Null,
        json!(true),
        json!(false),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(-1),
        serde_json::from_str("1e308").expect("json"),
        serde_json::from_str("-0.0").expect("json"),
        json!(""),
        json!("x".repeat(4096)),
        deep(64),
        json!([deep(63)]),
        Value::Object(wide),
        json!([[], {}, null]),
    ]
}

fn assert_ok_or_param_error(r: &Result<Expansion, KeywordError>, k: &str, what: &str) {
    match r {
        Ok(_) => {}
        Err(
            KeywordError::MissingParam { keyword, .. }
            | KeywordError::UnknownParam { keyword, .. }
            | KeywordError::BadParam { keyword, .. },
        ) => assert_eq!(keyword, k, "{what}: the error names the keyword"),
        Err(e) => panic!("{k}: {what}: unexpected error {e:?}"),
    }
}

/// REQ-DSL-014 (R12): hostile values (huge and negative numbers, floats, long strings,
/// 64-deep nesting, a 10 000-member object) as each param value and as whole params never
/// panic, and are `Ok` or a `KeywordError` naming the keyword.
#[test]
fn req_dsl_014_hostile_params_never_panic() {
    let r = reg();
    for k in COST {
        for v in hostile() {
            for (name, _) in declared(k) {
                let mut p = valid_map(k);
                p.insert(name.to_owned(), v.clone());
                let res = r.expand(&inst_map("a1", k, p));
                assert_ok_or_param_error(&res, k, name);
            }
            // As the whole params object (when it is one) and under an undeclared key.
            if let Value::Object(m) = &v {
                let res = r.expand(&inst_map("a1", k, m.clone().into_iter().collect()));
                assert_ok_or_param_error(&res, k, "whole params");
            }
            let mut p = valid_map(k);
            p.insert("zzz".to_owned(), v.clone());
            assert!(
                matches!(
                    r.expand(&inst_map("a1", k, p)),
                    Err(KeywordError::UnknownParam { .. })
                ),
                "{k}: undeclared key"
            );
        }
    }
}

/// REQ-DSL-014 (R12; bounded random run, fixed seed): random JSON as params objects and as
/// each declared param value never panics, is deterministic and is `Ok` or a `KeywordError`
/// naming the keyword.
#[test]
fn req_dsl_014_prop_random_params_never_panic() {
    let r = reg();
    let mut rng = Rng(0x5EED_0072_C057_B00C);
    let (mut ok, mut err) = (0u32, 0u32);
    for k in COST {
        let names = declared(k);
        for _ in 0..200 {
            // A random params object.
            let mut m = Map::new();
            for _ in 0..rng.below(4) {
                let key = PKEYS[rng.below(PKEYS.len() as u64) as usize];
                m.insert(key.to_owned(), random_json(&mut rng, 5));
            }
            let i = inst("a1", k, Some(Value::Object(m)));
            let a = r.expand(&i);
            assert_eq!(a, r.expand(&i), "{k}: deterministic");
            assert_ok_or_param_error(&a, k, "random params");
            if a.is_ok() {
                ok += 1;
            } else {
                err += 1;
            }
            // A random value for one declared param, the others valid.
            if !names.is_empty() {
                let (name, _) = names[rng.below(names.len() as u64) as usize];
                let mut p = valid_map(k);
                p.insert(name.to_owned(), random_json(&mut rng, 5));
                let i = inst_map("a1", k, p);
                let a = r.expand(&i);
                assert_eq!(a, r.expand(&i), "{k}.{name}: deterministic");
                assert_ok_or_param_error(&a, k, name);
                if let Ok(e) = &a {
                    assert_round_trips(e, k);
                }
            }
        }
    }
    assert!(
        ok > 0 && err > 0,
        "both outcomes exercised: ok {ok} err {err}"
    );
}

// =============================================================================================
// 7. Determinism (REQ-DSL-014; R3)
// =============================================================================================

/// REQ-DSL-014 (R3): expanding every macro (every variant) 10 times gives equal expansions and
/// byte-identical canonical JSON.
#[test]
fn req_dsl_014_repeat_expansions_are_identical() {
    for k in COST {
        for p in variants(k) {
            let first = ex(k, p.clone());
            let bytes = canon(&first);
            for _ in 0..10 {
                let again = reg()
                    .expand(&inst("a1", k, Some(p.clone())))
                    .expect("expands");
                assert_eq!(again, first, "{k} {p}");
                assert_eq!(canon(&again), bytes, "{k} {p}: canonical bytes");
            }
        }
    }
}

fn mixed() -> Vec<fineprint_dsl::ability::KeywordInstanceAST> {
    vec![
        inst("a1", "KICKER", Some(json!({"cost": mana("{2}")}))),
        inst("a2", "KICKER", Some(json!({"cost": mana("{2}")}))),
        inst("a3", "FLASHBACK", Some(json!({"cost": mana("{3}{R}")}))),
        inst("a4", "SQUAD", Some(json!({"cost": mana("{1}{W}")}))),
        inst("a5", "WARP", Some(json!({"cost": mana("{U}")}))),
    ]
}

/// REQ-DSL-014 (R3; CR 118.8a): `expand_all` of KICKER, KICKER, FLASHBACK, SQUAD, WARP gives
/// the abilities in input order with ids `.k0..` per instance (two identical KICKERs both add:
/// Independent), equal on every run.
#[test]
fn req_dsl_014_expand_all_mixed_in_input_order() {
    // CR 118.8a, CR 702.33d
    let r = reg();
    let ks = mixed();
    let all = r.expand_all(&ks).expect("expands");
    let ids: Vec<String> = all
        .abilities
        .iter()
        .map(|a| a.base().ability_id.clone())
        .collect();
    assert_eq!(
        ids,
        strings(&[
            "a1.k0", "a2.k0", "a3.k0", "a3.k1", "a4.k0", "a4.k1", "a5.k0", "a5.k1", "a5.k2"
        ])
    );
    let mut concat = Vec::new();
    for k in &ks {
        concat.extend(r.expand(k).expect("expands").abilities);
    }
    assert_eq!(all.abilities, concat, "the concatenation of the expansions");
    assert_eq!(all.facts, KeywordFacts::default());
    for _ in 0..10 {
        assert_eq!(r.expand_all(&ks).expect("expands"), all);
    }
}

/// REQ-DSL-014 (R3): `expand_all` of any permutation of independent instances yields the same
/// multiset of abilities (canonical JSON).
#[test]
fn req_dsl_014_prop_expand_all_permutation_same_multiset() {
    let r = reg();
    let mut ks = mixed();
    for (i, k) in ["GIFT", "ESCAPE", "PLOT", "BARGAIN", "IMPENDING"]
        .iter()
        .enumerate()
    {
        ks.push(inst(&format!("b{i}"), k, Some(valid_params(k))));
    }
    let sorted = |e: &Expansion| {
        let mut v = canon(e);
        v.sort();
        v
    };
    let want = sorted(&r.expand_all(&ks).expect("expands"));
    let mut rng = Rng(0x0072_9E27_0000_0072);
    for _ in 0..50 {
        rng.shuffle(&mut ks);
        let got = r.expand_all(&ks).expect("expands");
        assert_eq!(sorted(&got), want, "same multiset");
        // Still in input order: instance ids appear in the shuffled order.
        let order: Vec<String> = ks.iter().map(|k| k.base.ability_id.clone()).collect();
        let mut seen: Vec<String> = Vec::new();
        for a in &got.abilities {
            let owner = a
                .base()
                .ability_id
                .rsplit_once(".k")
                .map(|(o, _)| o.to_owned())
                .expect("an expansion id");
            if seen.last() != Some(&owner) {
                seen.push(owner);
            }
        }
        assert_eq!(seen, order, "input order");
    }
}
