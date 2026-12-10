// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests of the triggered and static keyword family (REQ-DSL-014, REQ-DOC-001,
//! REQ-NFR-008; SRS 14.7): the fifteen macros AFFINITY (CR 702.41), ANNIHILATOR (702.86),
//! CASCADE (702.85), CHANGELING (702.73), DEVOID (702.114), EVOLVE (702.100), INCREMENT
//! (702.191), INFECT (702.90), MODULAR (702.43), PERSIST (702.79), PROWESS (702.108), STORM
//! (702.40), TOXIC (702.164), UNDYING (702.93) and WITHER (702.80): registration and metadata,
//! one behavioural test per macro (its expansion shape), the characteristic-defining abilities
//! (CR 604.3, 613.3), parameter validation, multiple instances (CR 113.2c, 702.80d, 702.90f),
//! the new keyword facts, seeded property tests and hostile-params robustness (R12).
//!
//! Black-box: written from the #74 FP-072 Independent Tester brief only (its pinned contract).
//! CR text: CR-2026-11-06 as quoted in that brief. Synthetic ability ids and bare selectors only
//! (R5). The macros only emit AST and facts; damage, casting and layer evaluation are not tested
//! here (their consumers are a follow-up issue).
//!
//! No `.pzl` scenario: the reference scenario host cannot drive casting, attacking or damage
//! yet (precedent: #73), so no trigger of this family can fire from a scenario today.
//! Property tests are seeded deterministic `SplitMix64` loops (the crate has no proptest
//! dev-dependency; DECISIONS "#74 FP-072 — Independent Tester: trigger-family spec-test
//! readings").

#[path = "spec_keywords_trigger_family_support.rs"]
mod trig_support;

use fineprint_core::keywords::{
    Expansion, KeywordError, KeywordFacts, KeywordRegistry, Multiplicity, ParamKind, ParamSpec,
    TRIGGER_IDS, register_triggers,
};
use fineprint_dsl::ability::{AbilityAST, EventKind, Layer, RuleKind, StaticEffect};
use fineprint_dsl::expr::ObjectSelectorAST;
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};
use trig_support::*;

/// The largest integer the DSL's value expressions carry (2^53 - 1).
const MAX_SAFE: u64 = (1u64 << 53) - 1;

// =============================================================================================
// 1. Registration and metadata (REQ-DSL-014, REQ-DOC-001)
// =============================================================================================

/// REQ-DSL-014: `TRIGGER_IDS` is exactly the fifteen ids, ascending; `with_triggers()` is
/// `with_payment()` plus those ids with no duplicate; `register_triggers` on an empty registry
/// registers exactly them; `with_payment()` holds none of them.
#[test]
fn req_dsl_014_trigger_ids_and_with_triggers_registry() {
    assert_eq!(TRIGGER_IDS.to_vec(), TRIGGERS.to_vec());
    let mut sorted = TRIGGER_IDS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, TRIGGER_IDS.to_vec(), "ascending, distinct");

    let payment = KeywordRegistry::with_payment();
    for id in TRIGGERS {
        assert!(
            payment.get(id).is_none(),
            "with_payment() must not hold {id}"
        );
    }
    let mut want: Vec<&str> = payment.ids();
    want.extend(TRIGGERS);
    want.sort_unstable();
    let got = KeywordRegistry::with_triggers().ids();
    assert_eq!(
        got, want,
        "with_triggers() = earlier families + trigger family"
    );
    let mut dedup = got.clone();
    dedup.dedup();
    assert_eq!(dedup, got, "no duplicate id");

    // Every earlier family is included.
    for earlier in [
        KeywordRegistry::evergreen(),
        KeywordRegistry::with_combat(),
        KeywordRegistry::with_costs(),
        payment,
    ] {
        for id in earlier.ids() {
            assert!(got.contains(&id), "with_triggers() holds {id}");
        }
    }

    let mut fresh = KeywordRegistry::new();
    register_triggers(&mut fresh).expect("register_triggers on an empty registry");
    assert_eq!(fresh.ids(), TRIGGERS.to_vec());
}

/// REQ-DSL-014: `register_triggers` twice is `DuplicateMacro(<first id>)` ("AFFINITY"); with any
/// one of the ids already registered it is `DuplicateMacro(<that id>)`.
#[test]
fn req_dsl_014_register_triggers_twice_is_refused() {
    let mut twice = KeywordRegistry::new();
    register_triggers(&mut twice).expect("first registration");
    assert_eq!(
        register_triggers(&mut twice),
        Err(KeywordError::DuplicateMacro("AFFINITY".to_owned()))
    );
    let mut full = KeywordRegistry::with_triggers();
    assert_eq!(
        register_triggers(&mut full),
        Err(KeywordError::DuplicateMacro("AFFINITY".to_owned()))
    );
    for id in TRIGGERS {
        let m = *reg().get(id).expect("registered");
        let mut r = KeywordRegistry::new();
        r.register(m).expect("first registration");
        assert_eq!(
            register_triggers(&mut r),
            Err(KeywordError::DuplicateMacro(id.to_owned())),
            "{id}"
        );
    }
}

/// REQ-DSL-014, REQ-DOC-001 (CR 702.40-702.191 as listed; 702.80d and 702.90f redundancy,
/// 113.2c independence): id, name, cr_ref, cr_rules and multiplicity of each macro.
#[test]
fn req_dsl_014_req_doc_001_cr_702_80d_702_90f_metadata() {
    let r = reg();
    for m in &METAS {
        let got = r.get(m.id).unwrap_or_else(|| panic!("{} registered", m.id));
        assert_eq!(got.id, m.id);
        assert_eq!(got.name, m.name, "{}", m.id);
        assert_eq!(got.cr_ref, m.cr_ref, "{}", m.id);
        assert_eq!(got.cr_rules.to_vec(), m.cr_rules.to_vec(), "{}", m.id);
        let want = if m.redundant {
            Multiplicity::Redundant
        } else {
            Multiplicity::Independent
        };
        assert_eq!(got.multiplicity, want, "{}", m.id);
    }
}

/// REQ-DSL-014 (CR 702.86a, 702.43a, 702.164a, 702.41a): the parameter specs: one required
/// Count `n` for ANNIHILATOR, MODULAR and TOXIC; one required Quality `quality` for AFFINITY;
/// none for the other eleven.
#[test]
fn req_dsl_014_cr_702_86a_702_43a_702_164a_702_41a_param_specs() {
    let r = reg();
    let n = [ParamSpec {
        name: "n",
        kind: ParamKind::Count,
        required: true,
    }];
    for id in COUNT_IDS {
        assert_eq!(
            r.get(id).expect("registered").params.to_vec(),
            n.to_vec(),
            "{id}"
        );
    }
    let q = [ParamSpec {
        name: "quality",
        kind: ParamKind::Quality,
        required: true,
    }];
    assert_eq!(
        r.get("AFFINITY").expect("registered").params.to_vec(),
        q.to_vec()
    );
    for id in NO_PARAM_IDS {
        assert!(
            r.get(id).expect("registered").params.is_empty(),
            "{id}: no params"
        );
    }
    assert_eq!(COUNT_IDS.len() + 1 + NO_PARAM_IDS.len(), TRIGGERS.len());
}

// =============================================================================================
// 8. Cross-checks of the CR text (REQ-DOC-001)
// =============================================================================================

/// REQ-DOC-001, REQ-DSL-014 (SRS 14.7: each macro carries its CR reference): every macro's
/// `cr_ref` equals the vocab `ruleRef` of its keyword ability, and every `cr_rules` entry is
/// `cr_ref` followed by one lowercase letter.
#[test]
fn req_doc_001_cr_ref_matches_vocab_and_cr_rules_are_sub_rules() {
    let vocab = RulesVocabulary::bundled().expect("the bundled vocabulary loads");
    let r = reg();
    for id in TRIGGERS {
        let m = r.get(id).unwrap_or_else(|| panic!("{id} registered"));
        let k = vocab
            .keyword_ability(id)
            .unwrap_or_else(|| panic!("{id} is not a vocab keyword ability"));
        assert_eq!(m.cr_ref, k.rule_ref, "{id}: cr_ref = vocab ruleRef");
        assert!(!m.cr_rules.is_empty(), "{id}: cr_rules non-empty");
        for rule in m.cr_rules {
            let rest = rule
                .strip_prefix(m.cr_ref)
                .unwrap_or_else(|| panic!("{id}: {rule} does not start with {}", m.cr_ref));
            assert!(
                rest.len() == 1 && rest.chars().all(|c| c.is_ascii_lowercase()),
                "{id}: {rule} is {} followed by one letter",
                m.cr_ref
            );
        }
    }
}

// =============================================================================================
// 2. One behavioural test per macro (REQ-DSL-014)
// =============================================================================================

/// REQ-DSL-014 (CR 702.40a, 702.40b): STORM is one TRIGGERED ability `<id>.k0` on CAST of
/// itself (subject SELF), no intervening-if, not optional, whose effect copies the spell
/// (COPY_SPELL_OR_ABILITY). Narrative: three spells cast before a storm spell give three copies
/// (one per other spell cast before it, 702.40a), not four; the count is the consumer's job.
#[test]
fn req_dsl_014_cr_702_40a_storm_expansion() {
    let e = expand("STORM");
    assert_eq!(e.facts, KeywordFacts::default());
    assert_eq!(e.abilities.len(), 1);
    let t = trig(&e.abilities[0], "STORM");
    assert_eq!(t.base.ability_id, format!("{AID}.k0"));
    assert_event(t, EventKind::Cast, "STORM");
    assert_subject_self(t, "STORM");
    assert!(t.intervening_if.is_none(), "no intervening-if");
    assert_ne!(t.optional, Some(true), "not optional");
    assert!(!t.effect.is_empty(), "non-empty effect");
    let ops = effect_ops(t);
    assert!(ops.iter().any(|o| o == "COPY_SPELL_OR_ABILITY"), "{ops:?}");
    assert_round_trips(&e, "STORM");
}

/// REQ-DSL-014 (CR 702.41a): AFFINITY is one STATIC ability with exactly one effect, a RULE of
/// kind COST_REDUCTION whose params carry `"keyword":"AFFINITY"`; the quality selector appears
/// in the serialized ability.
#[test]
fn req_dsl_014_cr_702_41a_affinity_expansion() {
    for q in [quality_a(), quality_b()] {
        let e = expand_with("AFFINITY", Some(json!({"quality": q.clone()})));
        assert_eq!(e.facts, KeywordFacts::default());
        assert_eq!(e.abilities.len(), 1);
        let AbilityAST::Static(s) = &e.abilities[0] else {
            panic!("AFFINITY: a STATIC ability, got {}", e.abilities[0].kind());
        };
        assert_eq!(s.base.ability_id, format!("{AID}.k0"));
        assert_eq!(s.effects.len(), 1, "exactly one effect");
        let StaticEffect::Rule(rule) = &s.effects[0] else {
            panic!("AFFINITY: a RULE effect");
        };
        assert_eq!(rule.kind, RuleKind::CostReduction);
        assert_eq!(rule.params.get("keyword"), Some(&json!("AFFINITY")));
        let v = aj(&e.abilities[0]);
        let normalised = serde_json::to_value(
            serde_json::from_value::<ObjectSelectorAST>(q.clone()).expect("a valid selector"),
        )
        .expect("selector serializes");
        assert!(
            has_value(&v, &q) || has_value(&v, &normalised),
            "the quality {q} appears in {v}"
        );
        assert_round_trips(&e, "AFFINITY");
    }
    // The two qualities give different abilities.
    assert_ne!(
        expand_with("AFFINITY", Some(json!({"quality": quality_a()}))),
        expand_with("AFFINITY", Some(json!({"quality": quality_b()})))
    );
}

/// REQ-DSL-014 (CR 702.86a): ANNIHILATOR n is one TRIGGERED ability on ATTACKS of itself (subject
/// SELF) whose effect has a SACRIFICE carrying n; the effect changes with n.
#[test]
fn req_dsl_014_cr_702_86a_annihilator_expansion() {
    let mut effects = Vec::new();
    for n in [1u64, 2, 7] {
        let e = expand_with("ANNIHILATOR", Some(json!({"n": n})));
        assert_eq!(e.facts, KeywordFacts::default(), "n={n}");
        assert_eq!(e.abilities.len(), 1, "n={n}");
        let t = trig(&e.abilities[0], "ANNIHILATOR");
        assert_eq!(t.base.ability_id, format!("{AID}.k0"));
        assert_event(t, EventKind::Attacks, "ANNIHILATOR");
        assert_subject_self(t, "ANNIHILATOR");
        let ops = effect_ops(t);
        assert!(ops.iter().any(|o| o == "SACRIFICE"), "n={n}: {ops:?}");
        let ev = serde_json::to_value(&t.effect).expect("effect serializes");
        assert!(has_number(&ev, n), "n={n} appears in {ev}");
        effects.push(ev);
        assert_round_trips(&e, "ANNIHILATOR");
    }
    assert_ne!(effects[0], effects[1]);
    assert_ne!(effects[1], effects[2]);
    assert_ne!(effects[0], effects[2]);
}

/// REQ-DSL-014 (CR 702.85a, 702.85c): CASCADE is one TRIGGERED ability on CAST of itself, no
/// intervening-if, not optional, whose effect exiles until (EXILE_UNTIL), offers a cast
/// (CAST_FROM), then puts the rest on the bottom of the library (MOVE or PUT_ON_TOP_OR_BOTTOM),
/// in that order.
#[test]
fn req_dsl_014_cr_702_85a_cascade_expansion() {
    let e = expand("CASCADE");
    assert_eq!(e.facts, KeywordFacts::default());
    assert_eq!(e.abilities.len(), 1);
    let t = trig(&e.abilities[0], "CASCADE");
    assert_eq!(t.base.ability_id, format!("{AID}.k0"));
    assert_event(t, EventKind::Cast, "CASCADE");
    assert_subject_self(t, "CASCADE");
    assert!(t.intervening_if.is_none(), "no intervening-if");
    assert_ne!(t.optional, Some(true), "not optional");
    let ops = effect_ops(t);
    let exile = ops
        .iter()
        .position(|o| o == "EXILE_UNTIL")
        .unwrap_or_else(|| panic!("EXILE_UNTIL in {ops:?}"));
    let cast = ops
        .iter()
        .position(|o| o == "CAST_FROM")
        .unwrap_or_else(|| panic!("CAST_FROM in {ops:?}"));
    let bottom = ops
        .iter()
        .rposition(|o| o == "MOVE" || o == "PUT_ON_TOP_OR_BOTTOM")
        .unwrap_or_else(|| panic!("MOVE or PUT_ON_TOP_OR_BOTTOM in {ops:?}"));
    assert!(
        exile < cast && cast < bottom,
        "order EXILE_UNTIL, CAST_FROM, bottom: {ops:?}"
    );
    let ev = serde_json::to_value(&t.effect).expect("effect serializes");
    assert!(has_string(&ev, "LIBRARY"), "the library is named: {ev}");
    assert_round_trips(&e, "CASCADE");
}

/// The single CHAR effect of a one-static-ability expansion.
fn only_char(e: &Expansion, what: &str) -> fineprint_dsl::ability::CharacteristicEffect {
    assert_eq!(e.abilities.len(), 1, "{what}: one ability");
    let AbilityAST::Static(s) = &e.abilities[0] else {
        panic!("{what}: a STATIC ability, got {}", e.abilities[0].kind());
    };
    assert_eq!(s.base.ability_id, format!("{AID}.k0"), "{what}");
    assert_eq!(s.effects.len(), 1, "{what}: exactly one effect");
    let StaticEffect::Char(c) = &s.effects[0] else {
        panic!("{what}: a CHAR effect");
    };
    c.clone()
}

/// REQ-DSL-014 (CR 702.73a, 604.3, 613.1d, 613.3): CHANGELING is one STATIC ability with exactly
/// one CHAR effect in layer 4 flagged `isCDA` (a characteristic-defining ability).
#[test]
fn req_dsl_014_cr_702_73a_changeling_expansion() {
    let e = expand("CHANGELING");
    assert_eq!(e.facts, KeywordFacts::default());
    let c = only_char(&e, "CHANGELING");
    assert_eq!(c.layer, Layer::L4);
    assert_eq!(c.is_cda, Some(true));
    assert_round_trips(&e, "CHANGELING");
}

/// REQ-DSL-014 (CR 702.114a, 604.3, 613.1e, 613.3): DEVOID is one STATIC ability with exactly
/// one CHAR effect in layer 5 flagged `isCDA`.
#[test]
fn req_dsl_014_cr_702_114a_devoid_expansion() {
    let e = expand("DEVOID");
    assert_eq!(e.facts, KeywordFacts::default());
    let c = only_char(&e, "DEVOID");
    assert_eq!(c.layer, Layer::L5);
    assert_eq!(c.is_cda, Some(true));
    assert_round_trips(&e, "DEVOID");
}

/// REQ-DSL-014 (CR 702.100a, 702.100d, 603.4): EVOLVE is one TRIGGERED ability on ENTERS with an
/// intervening-if, not optional, whose effect puts +1/+1 counters once (one PUT_COUNTERS).
#[test]
fn req_dsl_014_cr_702_100a_evolve_expansion() {
    let e = expand("EVOLVE");
    assert_eq!(e.facts, KeywordFacts::default());
    assert_eq!(e.abilities.len(), 1);
    let t = trig(&e.abilities[0], "EVOLVE");
    assert_eq!(t.base.ability_id, format!("{AID}.k0"));
    assert_event(t, EventKind::Enters, "EVOLVE");
    assert!(t.intervening_if.is_some(), "an intervening-if (CR 603.4)");
    assert_ne!(t.optional, Some(true), "not optional");
    let ops = effect_ops(t);
    assert_eq!(count_op(&ops, "PUT_COUNTERS"), 1, "{ops:?}");
    let ev = serde_json::to_value(&t.effect).expect("effect serializes");
    assert_eq!(counter_kinds(&ev), vec!["+1/+1".to_owned()]);
    assert_round_trips(&e, "EVOLVE");
}

/// REQ-DSL-014 (CR 702.191a, 702.191b, 603.4; SRS 14.7 INCREMENT row): INCREMENT is one
/// TRIGGERED ability on CAST with an intervening-if, not optional, whose effect puts a +1/+1
/// counter (one PUT_COUNTERS).
#[test]
fn req_dsl_014_cr_702_191a_increment_expansion() {
    let e = expand("INCREMENT");
    assert_eq!(e.facts, KeywordFacts::default());
    assert_eq!(e.abilities.len(), 1);
    let t = trig(&e.abilities[0], "INCREMENT");
    assert_eq!(t.base.ability_id, format!("{AID}.k0"));
    assert_event(t, EventKind::Cast, "INCREMENT");
    assert!(t.intervening_if.is_some(), "an intervening-if (CR 603.4)");
    assert_ne!(t.optional, Some(true), "not optional");
    let ops = effect_ops(t);
    assert_eq!(count_op(&ops, "PUT_COUNTERS"), 1, "{ops:?}");
    let ev = serde_json::to_value(&t.effect).expect("effect serializes");
    assert_eq!(counter_kinds(&ev), vec!["+1/+1".to_owned()]);
    assert_round_trips(&e, "INCREMENT");
}

/// REQ-DSL-014 (CR 702.90a-c, 702.90f): INFECT emits no ability; its only fact is
/// `infect = true`.
#[test]
fn req_dsl_014_cr_702_90b_702_90c_infect_is_a_fact() {
    let e = expand("INFECT");
    assert!(e.abilities.is_empty(), "no abilities");
    assert_eq!(
        e.facts,
        KeywordFacts {
            infect: true,
            ..KeywordFacts::default()
        }
    );
}

/// REQ-DSL-014 (CR 702.43a, 702.43b): MODULAR n is exactly two abilities: k0 the "enters with
/// n +1/+1 counters" part carrying n (STATIC or REPLACEMENT), and k1 a TRIGGERED ability on DIES
/// of itself, optional ("you may"), with one target slot, whose effect puts counters.
#[test]
fn req_dsl_014_cr_702_43a_modular_expansion() {
    let mut k0s = Vec::new();
    for n in [1u64, 2, 7] {
        let e = expand_with("MODULAR", Some(json!({"n": n})));
        assert_eq!(e.facts, KeywordFacts::default(), "n={n}");
        assert_eq!(e.abilities.len(), 2, "n={n}: two abilities");
        let k0 = &e.abilities[0];
        assert!(
            matches!(k0, AbilityAST::Static(_) | AbilityAST::Replacement(_)),
            "n={n}: k0 is STATIC or REPLACEMENT, got {}",
            k0.kind()
        );
        assert_eq!(k0.base().ability_id, format!("{AID}.k0"));
        let v0 = aj(k0);
        assert!(has_number(&v0, n), "n={n} appears in k0 {v0}");
        k0s.push(v0);

        let t = trig(&e.abilities[1], "MODULAR k1");
        assert_eq!(t.base.ability_id, format!("{AID}.k1"));
        assert_event(t, EventKind::Dies, "MODULAR k1");
        assert_subject_self(t, "MODULAR k1");
        assert_eq!(t.optional, Some(true), "\"you may\"");
        assert_eq!(t.targets.as_ref().map(Vec::len), Some(1), "one target slot");
        let ops = effect_ops(t);
        assert!(ops.iter().any(|o| o == "PUT_COUNTERS"), "{ops:?}");
        let ev = serde_json::to_value(&t.effect).expect("effect serializes");
        assert!(
            counter_kinds(&ev).iter().all(|k| k == "+1/+1"),
            "+1/+1 counters: {ev}"
        );
        assert_round_trips(&e, "MODULAR");
    }
    assert_ne!(k0s[0], k0s[1]);
    assert_ne!(k0s[1], k0s[2]);
}

/// Shared shape of PERSIST and UNDYING (CR 702.79a, 702.93a, 603.4, 603.10a): one TRIGGERED
/// ability on DIES of itself with an intervening-if, not optional, whose effect has a MOVE.
fn assert_return_shape(id: &str) -> Value {
    let e = expand(id);
    assert_eq!(e.facts, KeywordFacts::default(), "{id}");
    assert_eq!(e.abilities.len(), 1, "{id}");
    let t = trig(&e.abilities[0], id);
    assert_eq!(t.base.ability_id, format!("{AID}.k0"));
    assert_event(t, EventKind::Dies, id);
    assert_subject_self(t, id);
    assert!(
        t.intervening_if.is_some(),
        "{id}: an intervening-if (CR 603.4)"
    );
    assert_ne!(t.optional, Some(true), "{id}: not optional");
    let ops = effect_ops(t);
    assert!(ops.iter().any(|o| o == "MOVE"), "{id}: {ops:?}");
    assert_round_trips(&e, id);
    aj(&e.abilities[0])
}

/// REQ-DSL-014 (CR 702.79a): PERSIST returns itself with a -1/-1 counter if it had none.
#[test]
fn req_dsl_014_cr_702_79a_persist_expansion() {
    let v = assert_return_shape("PERSIST");
    assert!(
        v.to_string().contains("-1/-1"),
        "mentions the -1/-1 counter: {v}"
    );
}

/// REQ-DSL-014 (CR 702.93a): UNDYING returns itself with a +1/+1 counter if it had none; it
/// differs from PERSIST.
#[test]
fn req_dsl_014_cr_702_93a_undying_expansion() {
    let v = assert_return_shape("UNDYING");
    assert!(
        v.to_string().contains("+1/+1"),
        "mentions the +1/+1 counter: {v}"
    );
    let p = assert_return_shape("PERSIST");
    assert_ne!(v, p, "PERSIST and UNDYING differ");
}

/// REQ-DSL-014 (CR 702.108a, 702.108b): PROWESS is one TRIGGERED ability on CAST, no
/// intervening-if, whose effect gives +1/+1 (MODIFY_PT 1/1) until end of turn.
#[test]
fn req_dsl_014_cr_702_108a_prowess_expansion() {
    let e = expand("PROWESS");
    assert_eq!(e.facts, KeywordFacts::default());
    assert_eq!(e.abilities.len(), 1);
    let t = trig(&e.abilities[0], "PROWESS");
    assert_eq!(t.base.ability_id, format!("{AID}.k0"));
    assert_event(t, EventKind::Cast, "PROWESS");
    assert!(t.intervening_if.is_none(), "no intervening-if");
    let ev = serde_json::to_value(&t.effect).expect("effect serializes");
    assert!(
        ev.to_string().contains("UNTIL_END_OF_TURN"),
        "until end of turn: {ev}"
    );
    let pumps = find_objects(&ev, &|m| {
        m.get("op").and_then(Value::as_str) == Some("MODIFY_PT")
            && is_one(m.get("power"))
            && is_one(m.get("toughness"))
    });
    assert!(!pumps.is_empty(), "a +1/+1 stat change: {ev}");
    assert_round_trips(&e, "PROWESS");
}

/// REQ-DSL-014 (CR 702.164a-c): TOXIC n emits no ability; its only fact is `toxic = n`, up to
/// the shared Count bound 2^53 - 1 (above it, see the count-param validation test).
#[test]
fn req_dsl_014_cr_702_164b_toxic_is_a_fact() {
    for n in [1u64, 2, 7, MAX_SAFE] {
        let e = expand_with("TOXIC", Some(json!({"n": n})));
        assert!(e.abilities.is_empty(), "n={n}: no abilities");
        assert_eq!(
            e.facts,
            KeywordFacts {
                toxic: n,
                ..KeywordFacts::default()
            },
            "n={n}"
        );
    }
}

/// REQ-DSL-014 (CR 702.80a, 702.80d): WITHER emits no ability; its only fact is
/// `wither = true`.
#[test]
fn req_dsl_014_cr_702_80a_wither_is_a_fact() {
    let e = expand("WITHER");
    assert!(e.abilities.is_empty(), "no abilities");
    assert_eq!(
        e.facts,
        KeywordFacts {
            wither: true,
            ..KeywordFacts::default()
        }
    );
}

// =============================================================================================
// 3. Characteristic-defining abilities (REQ-DSL-014; CR 604.3, 613.3)
// =============================================================================================

/// REQ-DSL-014 (CR 604.3, 613.3, 702.73a, 702.114a): only CHANGELING (layer 4) and DEVOID
/// (layer 5) emit a CHAR effect flagged `isCDA`; every CHAR effect of the other thirteen macros
/// has `is_cda != Some(true)`; the serialized form carries `"isCDA": true`.
#[test]
fn req_dsl_014_cr_604_3_only_changeling_and_devoid_are_cdas() {
    for id in TRIGGERS {
        let e = expand(id);
        let chars: Vec<_> = e
            .abilities
            .iter()
            .filter_map(|a| match a {
                AbilityAST::Static(s) => Some(s),
                _ => None,
            })
            .flat_map(|s| s.effects.iter())
            .filter_map(|x| match x {
                StaticEffect::Char(c) => Some(c),
                _ => None,
            })
            .collect();
        match id {
            "CHANGELING" | "DEVOID" => {
                let layer = if id == "CHANGELING" {
                    Layer::L4
                } else {
                    Layer::L5
                };
                assert_eq!(chars.len(), 1, "{id}");
                assert_eq!(chars[0].layer, layer, "{id}");
                assert_eq!(chars[0].is_cda, Some(true), "{id}");
                let v = aj(&e.abilities[0]);
                let flagged = find_objects(&v, &|m| {
                    m.get("type").and_then(Value::as_str) == Some("CHAR")
                        && m.get("isCDA") == Some(&Value::Bool(true))
                });
                assert_eq!(flagged.len(), 1, "{id}: one CHAR with isCDA true in {v}");
            }
            _ => {
                for c in chars {
                    assert_ne!(c.is_cda, Some(true), "{id} must not be a CDA");
                }
                // Nor inside any nested CHAR effect (e.g. a continuous effect).
                for a in &e.abilities {
                    let v = aj(a);
                    let flagged = find_objects(&v, &|m| m.get("isCDA") == Some(&Value::Bool(true)));
                    assert!(flagged.is_empty(), "{id}: no isCDA true in {v}");
                }
            }
        }
    }
}

// =============================================================================================
// 4. Parameter validation (REQ-DSL-014, R12)
// =============================================================================================

fn is_bad(e: &KeywordError, keyword: &str, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { keyword: k, param: p, .. } if k == keyword && p == param)
}

/// REQ-DSL-014 (CR 702.86a, 702.43a, 702.164a): `n` accepts 1, 2, 7 and 2^53 - 1; refuses 0,
/// negatives, floats, strings, null and arrays with `BadParam { param: "n" }`; absent (no params
/// or empty params) is `MissingParam`; an extra param is `UnknownParam`. Every Count param
/// shares the bound 1 <= n <= 2^53 - 1, so 2^53 and u64::MAX are `BadParam { param: "n" }`
/// for all three (Orchestrator decision, BUSHIDO precedent #71).
#[test]
fn req_dsl_014_cr_702_86a_702_43a_702_164a_count_param_validation() {
    let r = reg();
    for k in COUNT_IDS {
        for n in [1u64, 2, 7, MAX_SAFE] {
            let e = r
                .expand(&inst(AID, k, Some(json!({"n": n}))))
                .unwrap_or_else(|e| panic!("{k}: n={n} is valid: {e:?}"));
            assert_round_trips(&e, k);
        }
        for n in [MAX_SAFE + 1, u64::MAX] {
            let err = r
                .expand(&inst(AID, k, Some(json!({"n": n}))))
                .expect_err(&format!("{k}: n={n} is above 2^53 - 1"));
            assert!(is_bad(&err, k, "n"), "{k}: n={n}: {err:?}");
        }
        let invalid = [
            json!(0),
            json!(-1),
            json!(i64::MIN),
            serde_json::from_str::<Value>("1.5").expect("json"),
            serde_json::from_str::<Value>("2.0").expect("json"),
            json!("1"),
            json!(""),
            Value::Null,
            json!([1]),
            json!([]),
        ];
        for v in invalid {
            let err = r
                .expand(&inst(AID, k, Some(json!({"n": v.clone()}))))
                .expect_err(&format!("{k}: n={v} must be refused"));
            assert!(is_bad(&err, k, "n"), "{k}: n={v}: {err:?}");
        }
        for params in [None, Some(json!({}))] {
            assert_eq!(
                r.expand(&inst(AID, k, params.clone())),
                Err(KeywordError::MissingParam {
                    keyword: k.to_owned(),
                    param: "n".to_owned(),
                }),
                "{k}: {params:?}"
            );
        }
        assert_eq!(
            r.expand(&inst(AID, k, Some(json!({"n": 2, "x": 1})))),
            Err(KeywordError::UnknownParam {
                keyword: k.to_owned(),
                param: "x".to_owned(),
            }),
            "{k}"
        );
        // Unknown params are refused before missing ones.
        assert_eq!(
            r.expand(&inst(AID, k, Some(json!({"quality": quality_a()})))),
            Err(KeywordError::UnknownParam {
                keyword: k.to_owned(),
                param: "quality".to_owned(),
            }),
            "{k}"
        );
    }
}

/// REQ-DSL-014 (CR 702.41a): AFFINITY's `quality` accepts a DSL object selector and refuses a
/// malformed one with `BadParam { param: "quality" }`; absent is `MissingParam`; an extra param
/// is `UnknownParam`.
#[test]
fn req_dsl_014_cr_702_41a_affinity_param_validation() {
    let r = reg();
    for q in [quality_a(), quality_b()] {
        assert!(
            r.expand(&inst(AID, "AFFINITY", Some(json!({"quality": q.clone()}))))
                .is_ok(),
            "{q}"
        );
    }
    let malformed = [
        json!({"pred": "NOT_A_PREDICATE_XYZ"}),
        json!({"zones": ["NOWHERE_XYZ"], "pred": "IS_CREATURE"}),
        json!(42),
        json!("not a selector"),
        Value::Null,
        json!(true),
        json!([quality_a()]),
    ];
    for q in malformed {
        assert!(
            serde_json::from_value::<ObjectSelectorAST>(q.clone()).is_err(),
            "precondition: {q} is not a selector"
        );
        let err = r
            .expand(&inst(AID, "AFFINITY", Some(json!({"quality": q.clone()}))))
            .expect_err(&format!("AFFINITY: quality {q} must be refused"));
        assert!(is_bad(&err, "AFFINITY", "quality"), "{q}: {err:?}");
    }
    for params in [None, Some(json!({}))] {
        assert_eq!(
            r.expand(&inst(AID, "AFFINITY", params.clone())),
            Err(KeywordError::MissingParam {
                keyword: "AFFINITY".to_owned(),
                param: "quality".to_owned(),
            }),
            "{params:?}"
        );
    }
    assert_eq!(
        r.expand(&inst(
            AID,
            "AFFINITY",
            Some(json!({"quality": quality_a(), "n": 1}))
        )),
        Err(KeywordError::UnknownParam {
            keyword: "AFFINITY".to_owned(),
            param: "n".to_owned(),
        })
    );
}

/// REQ-DSL-014: the eleven parameterless macros expand with absent or empty params and refuse
/// any param with `UnknownParam` naming it.
#[test]
fn req_dsl_014_parameterless_macros_refuse_any_param() {
    let r = reg();
    for k in NO_PARAM_IDS {
        let a = r.expand(&inst(AID, k, None)).expect("absent params");
        let b = r
            .expand(&inst(AID, k, Some(json!({}))))
            .expect("empty params");
        assert_eq!(a, b, "{k}: absent = empty");
        for (name, v) in [
            ("n", json!(1)),
            ("quality", quality_a()),
            ("x", Value::Null),
            ("count", json!({"LITERAL": 1})),
        ] {
            let mut p = serde_json::Map::new();
            p.insert(name.to_owned(), v);
            assert_eq!(
                r.expand(&inst(AID, k, Some(Value::Object(p)))),
                Err(KeywordError::UnknownParam {
                    keyword: k.to_owned(),
                    param: name.to_owned(),
                }),
                "{k} with {name}"
            );
        }
    }
}

// =============================================================================================
// 5. Redundancy and multiple instances (REQ-DSL-014; CR 113.2c, 702.80d, 702.90f)
// =============================================================================================

/// REQ-DSL-014 (CR 702.80d, 702.90f): two identical WITHER (or INFECT) instances give one
/// expansion's worth; absent and empty params count as identical.
#[test]
fn req_dsl_014_cr_702_80d_702_90f_redundant_instances() {
    let r = reg();
    for k in ["WITHER", "INFECT"] {
        let one = r.expand(&inst("test.card_x.a0", k, None)).expect("one");
        for second in [None, Some(json!({}))] {
            let both = r
                .expand_all(&[
                    inst("test.card_x.a0", k, None),
                    inst("test.card_x.a1", k, second.clone()),
                ])
                .expect("two");
            assert_eq!(both, one, "{k}: {second:?}");
        }
    }
    // WITHER and INFECT together: both facts, still no abilities (CR 120.3d reading).
    let both = r
        .expand_all(&[
            inst("test.card_x.a0", "WITHER", None),
            inst("test.card_x.a1", "INFECT", None),
            inst("test.card_x.a2", "WITHER", None),
        ])
        .expect("mixed");
    assert!(both.abilities.is_empty());
    assert_eq!(
        both.facts,
        KeywordFacts {
            wither: true,
            infect: true,
            ..KeywordFacts::default()
        }
    );
}

/// REQ-DSL-014 (CR 113.2c, 702.40b, 702.41b, 702.43b, 702.85c, 702.86b, 702.100d, 702.108b,
/// 702.191b): two instances (different ability ids) of each Independent keyword give two
/// expansions' worth of abilities, in input order.
#[test]
fn req_dsl_014_cr_113_2c_independent_instances_add() {
    let r = reg();
    for m in METAS.iter().filter(|m| !m.redundant) {
        let a = inst("test.card_x.a0", m.id, valid_params(m.id));
        let b = inst("test.card_x.a1", m.id, valid_params(m.id));
        let ea = r.expand(&a).expect("a");
        let eb = r.expand(&b).expect("b");
        let both = r.expand_all(&[a, b]).expect("both");
        let mut want = ea.abilities.clone();
        want.extend(eb.abilities.clone());
        assert_eq!(both.abilities, want, "{}", m.id);
        let mut facts = ea.facts;
        facts.merge(&eb.facts);
        assert_eq!(both.facts, facts, "{}", m.id);
        if m.id != "TOXIC" {
            assert_eq!(both.abilities.len(), 2 * ea.abilities.len(), "{}", m.id);
            assert!(!ea.abilities.is_empty(), "{}", m.id);
        }
    }
}

/// REQ-DSL-014 (CR 702.164b): two TOXIC instances (2 and 3) give a total toxic value of 5; two
/// at the largest valid N (2^53 - 1) sum exactly. Saturation at u64::MAX is reachable only
/// through `KeywordFacts::merge` (see `req_dsl_014_new_facts_default_and_merge`).
#[test]
fn req_dsl_014_cr_702_164b_toxic_instances_sum() {
    let r = reg();
    let e = r
        .expand_all(&[
            inst("test.card_x.a0", "TOXIC", Some(json!({"n": 2}))),
            inst("test.card_x.a1", "TOXIC", Some(json!({"n": 3}))),
        ])
        .expect("two toxic");
    assert!(e.abilities.is_empty());
    assert_eq!(
        e.facts,
        KeywordFacts {
            toxic: 5,
            ..KeywordFacts::default()
        }
    );
    // Same N twice still adds (Independent).
    let same = r
        .expand_all(&[
            inst("test.card_x.a0", "TOXIC", Some(json!({"n": 2}))),
            inst("test.card_x.a1", "TOXIC", Some(json!({"n": 2}))),
        ])
        .expect("same toxic");
    assert_eq!(same.facts.toxic, 4);
    let sat = r
        .expand_all(&[
            inst("test.card_x.a0", "TOXIC", Some(json!({"n": MAX_SAFE}))),
            inst("test.card_x.a1", "TOXIC", Some(json!({"n": MAX_SAFE}))),
        ])
        .expect("largest toxic");
    assert_eq!(sat.facts.toxic, 2 * MAX_SAFE);
}

/// REQ-DSL-014 (CR 702.41b): two AFFINITY instances with different qualities give two STATIC
/// abilities, each with its own quality.
#[test]
fn req_dsl_014_cr_702_41b_affinity_instances_each_apply() {
    let r = reg();
    let e = r
        .expand_all(&[
            inst(
                "test.card_x.a0",
                "AFFINITY",
                Some(json!({"quality": quality_a()})),
            ),
            inst(
                "test.card_x.a1",
                "AFFINITY",
                Some(json!({"quality": quality_b()})),
            ),
        ])
        .expect("two affinity");
    assert_eq!(e.abilities.len(), 2);
    for a in &e.abilities {
        assert!(matches!(a, AbilityAST::Static(_)), "STATIC: {}", a.kind());
    }
    assert_eq!(e.rules().len(), 2);
    assert_eq!(e.abilities[0].base().ability_id, "test.card_x.a0.k0");
    assert_eq!(e.abilities[1].base().ability_id, "test.card_x.a1.k0");
    assert_ne!(
        aj(&e.abilities[0])["effects"],
        aj(&e.abilities[1])["effects"]
    );
}

// =============================================================================================
// 6. Facts (REQ-DSL-014)
// =============================================================================================

/// REQ-DSL-014 (CR 702.80a, 702.90a, 702.164b): the new facts default to false, false, 0;
/// `merge` ORs `wither` and `infect` and saturating-sums `toxic`, leaving the other facts as
/// before.
#[test]
fn req_dsl_014_new_facts_default_and_merge() {
    let d = KeywordFacts::default();
    assert!(!d.wither);
    assert!(!d.infect);
    assert_eq!(d.toxic, 0);

    for (a, b) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut x = KeywordFacts {
            wither: a,
            infect: b,
            ..KeywordFacts::default()
        };
        let y = KeywordFacts {
            wither: b,
            infect: a,
            ..KeywordFacts::default()
        };
        x.merge(&y);
        assert_eq!(x.wither, a || b);
        assert_eq!(x.infect, a || b);
    }

    for (a, b, want) in [
        (0u64, 0u64, 0u64),
        (2, 3, 5),
        (u64::MAX, 1, u64::MAX),
        (u64::MAX - 1, 1, u64::MAX),
        (u64::MAX, u64::MAX, u64::MAX),
    ] {
        let mut x = KeywordFacts {
            toxic: a,
            ..KeywordFacts::default()
        };
        x.merge(&KeywordFacts {
            toxic: b,
            ..KeywordFacts::default()
        });
        assert_eq!(x.toxic, want, "{a} + {b}");
    }

    // The old facts still OR.
    let mut x = KeywordFacts {
        toxic: 1,
        ..KeywordFacts::default()
    };
    x.merge(&KeywordFacts {
        deathtouch: true,
        lifelink: true,
        ..KeywordFacts::default()
    });
    assert_eq!(
        x,
        KeywordFacts {
            deathtouch: true,
            lifelink: true,
            toxic: 1,
            ..KeywordFacts::default()
        }
    );
}

/// REQ-DSL-014: apart from WITHER, INFECT and TOXIC no macro of the family sets a fact; and every
/// earlier-family macro that expands without params expands identically in `with_triggers()`
/// and `with_payment()` and sets none of the new facts.
#[test]
fn req_dsl_014_no_other_macro_sets_new_facts() {
    for id in TRIGGERS {
        let e = expand(id);
        match id {
            "WITHER" | "INFECT" | "TOXIC" => {}
            _ => assert_eq!(e.facts, KeywordFacts::default(), "{id}"),
        }
    }
    let old = KeywordRegistry::with_payment();
    let new = reg();
    let mut checked = 0;
    for id in old.ids() {
        let k = inst(AID, id, None);
        let a = old.expand(&k);
        let b = new.expand(&k);
        assert_eq!(a, b, "{id}: same expansion in both registries");
        if let Ok(e) = b {
            checked += 1;
            assert!(!e.facts.wither, "{id}");
            assert!(!e.facts.infect, "{id}");
            assert_eq!(e.facts.toxic, 0, "{id}");
        }
    }
    assert!(checked > 0, "some earlier macros expand without params");
}

// =============================================================================================
// 7. Property tests (seeded deterministic loops; REQ-DSL-014, REQ-NFR-008, R3, R12)
// =============================================================================================

/// A random sequence of 0..=7 valid instances with distinct ability ids.
fn random_sequence(g: &mut Gen, round: usize) -> Vec<fineprint_dsl::ability::KeywordInstanceAST> {
    let n = g.below(8) as usize;
    (0..n)
        .map(|i| g.valid_instance(&format!("test.card_x.r{round}.a{i}")))
        .collect()
}

/// REQ-DSL-014, REQ-NFR-008 (R3; CR 113.2c): property (a): for random sequences of valid
/// instances, `expand_all` is deterministic across two runs and registries, its abilities are
/// the concatenation of the individual expansions (redundant repeats dropped), and its facts
/// equal the merge of the individual expansions' facts.
#[test]
fn req_dsl_014_req_nfr_008_property_expand_all_deterministic_and_merged() {
    let r1 = reg();
    let r2 = reg();
    for seed in SEEDS {
        let mut g = Gen::new(seed);
        for round in 0..200 {
            let seq = random_sequence(&mut g, round);
            let a = r1.expand_all(&seq).expect("valid sequence");
            let b = r2.expand_all(&seq).expect("valid sequence");
            assert_eq!(a, b, "seed {seed:#x} round {round}: deterministic");

            let mut facts = KeywordFacts::default();
            let mut abilities = Vec::new();
            let mut seen: Vec<(String, Value)> = Vec::new();
            for k in &seq {
                let e = r1.expand(k).expect("valid instance");
                facts.merge(&e.facts);
                let params = serde_json::to_value(k.params.clone().unwrap_or_default())
                    .expect("params serialize");
                let key = (k.keyword.clone(), params);
                let redundant =
                    r1.get(&k.keyword).expect("registered").multiplicity == Multiplicity::Redundant;
                if redundant && seen.contains(&key) {
                    continue;
                }
                if redundant {
                    seen.push(key);
                }
                abilities.extend(e.abilities);
            }
            assert_eq!(a.facts, facts, "seed {seed:#x} round {round}: facts");
            assert_eq!(
                a.abilities, abilities,
                "seed {seed:#x} round {round}: abilities"
            );
        }
    }
}

/// REQ-DSL-014 (CR 702.164b, 702.80d, 702.90f): property (b): the toxic total equals the sum of
/// the N values; `wither` and `infect` equal "an instance is present".
#[test]
fn req_dsl_014_property_toxic_sum_and_flags() {
    let r = reg();
    for seed in SEEDS {
        let mut g = Gen::new(seed ^ 0xb);
        for round in 0..200 {
            let seq = random_sequence(&mut g, round);
            let e = r.expand_all(&seq).expect("valid sequence");
            let toxic: u64 = seq
                .iter()
                .filter(|k| k.keyword == "TOXIC")
                .map(|k| {
                    k.params
                        .as_ref()
                        .and_then(|p| p.get("n"))
                        .and_then(Value::as_u64)
                        .expect("n")
                })
                .sum();
            assert_eq!(e.facts.toxic, toxic, "seed {seed:#x} round {round}");
            assert_eq!(e.facts.wither, seq.iter().any(|k| k.keyword == "WITHER"));
            assert_eq!(e.facts.infect, seq.iter().any(|k| k.keyword == "INFECT"));
        }
    }
}

/// REQ-DSL-014: property (c): every generated ability id is `"<instance ability id>.k<N>"`,
/// with N sequential from 0 per instance, in input order.
#[test]
fn req_dsl_014_property_generated_ability_ids() {
    let r = reg();
    for seed in SEEDS {
        let mut g = Gen::new(seed ^ 0xc);
        for round in 0..200 {
            let seq = random_sequence(&mut g, round);
            let e = r.expand_all(&seq).expect("valid sequence");
            let mut want = Vec::new();
            let mut seen: Vec<(String, Value)> = Vec::new();
            for k in &seq {
                let one = r.expand(k).expect("valid instance");
                let params = serde_json::to_value(k.params.clone().unwrap_or_default())
                    .expect("params serialize");
                let key = (k.keyword.clone(), params);
                if r.get(&k.keyword).expect("registered").multiplicity == Multiplicity::Redundant {
                    if seen.contains(&key) {
                        continue;
                    }
                    seen.push(key);
                }
                for (i, a) in one.abilities.iter().enumerate() {
                    assert_eq!(
                        a.base().ability_id,
                        format!("{}.k{i}", k.base.ability_id),
                        "{}",
                        k.keyword
                    );
                }
                want.extend(
                    (0..one.abilities.len()).map(|i| format!("{}.k{i}", k.base.ability_id)),
                );
            }
            let got: Vec<String> = e
                .abilities
                .iter()
                .map(|a| a.base().ability_id.clone())
                .collect();
            assert_eq!(got, want, "seed {seed:#x} round {round}");
        }
    }
}

/// REQ-DSL-014, REQ-NFR-008 (R12): property (d): hostile JSON params (random nested values, huge
/// numbers, wrong types, about 200 levels of nesting, empty objects) for every id never panic;
/// the result is `Ok` or a `KeywordError` naming the keyword; every `Ok` round-trips (e).
#[test]
fn req_dsl_014_req_nfr_008_property_hostile_params_never_panic() {
    let r = reg();
    let mut special: Vec<Value> = vec![
        json!({}),
        json!({"n": u64::MAX}),
        json!({"n": i64::MIN}),
        json!({"n": deep_object(200, json!(1))}),
        json!({"n": deep_array(200, json!(1))}),
        json!({"quality": deep_object(200, json!(1))}),
        json!({"quality": deep_array(200, quality_a())}),
        json!({"quality": {}}),
        json!({"quality": {"zones": [], "pred": "IS_CREATURE"}}),
        json!({"": 1}),
    ];
    special.push(serde_json::from_str(r#"{"n": 1e308}"#).expect("json"));
    for seed in SEEDS {
        let mut g = Gen::new(seed ^ 0xd);
        let mut cases = special.clone();
        for _ in 0..150 {
            let mut m = serde_json::Map::new();
            for _ in 0..g.below(4) {
                let k = g.key();
                let v = g.json(3);
                m.insert(k, v);
            }
            cases.push(Value::Object(m));
        }
        for id in TRIGGERS {
            for (i, p) in cases.iter().enumerate() {
                let k = inst(AID, id, Some(p.clone()));
                match r.expand(&k) {
                    Ok(e) => assert_round_trips(&e, &format!("{id} hostile case {i}")),
                    Err(
                        KeywordError::MissingParam { keyword, .. }
                        | KeywordError::UnknownParam { keyword, .. }
                        | KeywordError::BadParam { keyword, .. },
                    ) => assert_eq!(keyword, id, "the error names the keyword"),
                    Err(e) => panic!("{id}: case {i}: unexpected error {e:?}"),
                }
                // expand_all over the same instance twice also never panics.
                let _ = r.expand_all(&[k.clone(), k]);
            }
        }
    }
}

/// REQ-DSL-014 (R3): property (e): every successful expansion of a random valid instance
/// round-trips through the DSL canonical serialization with identical bytes twice; random
/// `expand_all` results do too.
#[test]
fn req_dsl_014_property_canonical_round_trip() {
    let r = reg();
    for id in TRIGGERS {
        assert_round_trips(&expand(id), id);
    }
    for seed in SEEDS {
        let mut g = Gen::new(seed ^ 0xe);
        for round in 0..100 {
            let seq = random_sequence(&mut g, round);
            let e = r.expand_all(&seq).expect("valid sequence");
            assert_round_trips(&e, &format!("seed {seed:#x} round {round}"));
        }
    }
}
