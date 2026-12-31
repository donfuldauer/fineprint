// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of keyword family ext_a, CR 702.24 to 702.63 (REQ-DSL-014; REQ-DOC-001 for the CR
// citations; R3 determinism; R12 untrusted params). For every macro: its declaration (id, CR
// heading name and number, cr_rules present in cr-cache/rules.txt, params, multiplicity), the
// MissingParam / UnknownParam / BadParam cases, the multiplicity through `expand_all`, and the
// expansion shape; then the family surface and a seeded property test over hostile params.
// Synthetic data only (R5: no card data).

use std::collections::BTreeSet;

use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::{AbilityAST, KeywordInstanceAST};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    EXT_A_IDS, Expansion, KeywordError, KeywordFacts, KeywordRegistry, Multiplicity, ParamKind,
    register_ext_a,
};

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The synthetic card every instance is on.
const CARD: &str = "test.ext_a_2_2";

/// A registry with only the ext_a family.
fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::new();
    register_ext_a(&mut r).expect("register ext_a");
    r
}

/// The expansion of `keyword` with `params`; panics on an error.
fn ok(keyword: &str, params: Value) -> Expansion {
    reg()
        .expand(&kw(CARD, keyword, params))
        .unwrap_or_else(|e| panic!("{keyword} should expand: {e}"))
}

/// The error of expanding `keyword` with `params`.
fn err(keyword: &str, params: Value) -> KeywordError {
    match reg().expand(&kw(CARD, keyword, params.clone())) {
        Ok(_) => panic!("{keyword} {params} should fail"),
        Err(e) => e,
    }
}

/// The wire form of every generated ability.
fn wire(e: &Expansion) -> Value {
    serde_json::to_value(&e.abilities).expect("encode")
}

/// The ability kinds of an expansion, in order.
fn kinds(e: &Expansion) -> Vec<&'static str> {
    e.abilities.iter().map(AbilityAST::kind).collect()
}

/// The DSL encode/decode round trip of every generated ability: it encodes, has a canonical
/// form and decodes back equal.
fn round_trip(e: &Expansion) {
    for a in &e.abilities {
        let v = serde_json::to_value(a).expect("encode");
        to_canonical_vec(a).expect("canonical");
        let back: AbilityAST = serde_json::from_value(v).expect("decode");
        assert_eq!(&back, a);
    }
}

/// `value` at JSON `pointer` in the wire form of `e`; panics when absent.
fn at(e: &Expansion, pointer: &str) -> Value {
    wire(e)
        .pointer(pointer)
        .cloned()
        .unwrap_or_else(|| panic!("no {pointer} in {}", wire(e)))
}

/// A synthetic `PAY_MANA` cost.
fn mana(text: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": text})
}

/// The default synthetic cost.
fn cost() -> Value {
    mana("{2}")
}

/// A synthetic quality: a creature.
fn quality() -> Value {
    json!({"pred": "IS_CREATURE"})
}

/// A synthetic ACTIVATED ability: `{1}: draw a card`.
fn activated_ability() -> Value {
    json!({
        "kind": "ACTIVATED",
        "abilityId": "test.forecast_body",
        "cost": [mana("{1}")],
        "effect": [{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}}],
    })
}

/// Valid params for `id`.
fn valid(id: &str) -> Value {
    match id {
        "CUMULATIVE_UPKEEP" | "CYCLING" | "ECHO" | "MORPH" | "NINJUTSU" | "TRANSMUTE"
        | "REPLICATE" | "RECOVER" => json!({"cost": cost()}),
        "FADING" | "AMPLIFY" | "SOULSHIFT" | "DREDGE" | "BLOODTHIRST" | "GRAFT" | "RIPPLE"
        | "VANISHING" => json!({"n": 2}),
        "SPLICE" => json!({"quality": quality(), "cost": cost()}),
        "OFFERING" => json!({"quality": quality()}),
        "FORECAST" => json!({"ability": activated_ability()}),
        "SUSPEND" => json!({"n": 3, "cost": cost()}),
        _ => json!({}),
    }
}

/// What the brief's interface table declares for one macro.
struct Want {
    /// CR heading name (vocab).
    name: &'static str,
    /// CR heading number.
    cr_ref: &'static str,
    /// The implemented sub-rules.
    cr_rules: &'static [&'static str],
    /// `(name, kind, required)` per param.
    params: &'static [(&'static str, ParamKind, bool)],
    /// Multiplicity.
    multiplicity: Multiplicity,
    /// The ability kinds the expansion must contain.
    kinds: &'static [&'static str],
}

/// The required cost param.
const C: (&str, ParamKind, bool) = ("cost", ParamKind::Cost, true);
/// The required n param.
const NREQ: (&str, ParamKind, bool) = ("n", ParamKind::Count, true);
/// The required quality param.
const Q: (&str, ParamKind, bool) = ("quality", ParamKind::Quality, true);
/// Independent.
const IND: Multiplicity = Multiplicity::Independent;
/// Redundant.
const RED: Multiplicity = Multiplicity::Redundant;

/// The interface table, per id.
#[allow(clippy::too_many_lines)]
fn want(id: &str) -> Want {
    let w = |name, cr_ref, cr_rules, params, multiplicity, kinds| Want {
        name,
        cr_ref,
        cr_rules,
        params,
        multiplicity,
        kinds,
    };
    match id {
        "CUMULATIVE_UPKEEP" => w(
            "Cumulative Upkeep",
            "702.24",
            &["702.24a", "702.24b"],
            &[C],
            IND,
            &["TRIGGERED"],
        ),
        "PHASING" => w(
            "Phasing",
            "702.26",
            &["702.26a", "702.26p"],
            &[],
            RED,
            &["STATIC"],
        ),
        "CYCLING" => w(
            "Cycling",
            "702.29",
            &["702.29a", "702.29b", "702.29e", "702.29f"],
            &[C, ("quality", ParamKind::Quality, false)],
            IND,
            &["ACTIVATED"],
        ),
        "ECHO" => w("Echo", "702.30", &["702.30a"], &[C], IND, &["TRIGGERED"]),
        "FADING" => w(
            "Fading",
            "702.32",
            &["702.32a"],
            &[NREQ],
            IND,
            &["REPLACEMENT", "TRIGGERED"],
        ),
        "MORPH" => w(
            "Morph",
            "702.37",
            &["702.37a", "702.37b", "702.37c", "702.37d", "702.37e"],
            &[C, ("megamorph", ParamKind::Flag, false)],
            IND,
            &["STATIC"],
        ),
        "AMPLIFY" => w(
            "Amplify",
            "702.38",
            &["702.38a", "702.38b"],
            &[NREQ],
            IND,
            &["REPLACEMENT"],
        ),
        "SUNBURST" => w(
            "Sunburst",
            "702.44",
            &["702.44a", "702.44b", "702.44d"],
            &[],
            IND,
            &["REPLACEMENT"],
        ),
        "SOULSHIFT" => w(
            "Soulshift",
            "702.46",
            &["702.46a", "702.46b"],
            &[NREQ],
            IND,
            &["TRIGGERED"],
        ),
        "SPLICE" => w(
            "Splice",
            "702.47",
            &["702.47a", "702.47b"],
            &[Q, C],
            IND,
            &["STATIC"],
        ),
        "OFFERING" => w(
            "Offering",
            "702.48",
            &["702.48a", "702.48b", "702.48c"],
            &[Q],
            IND,
            &["STATIC"],
        ),
        "NINJUTSU" => w(
            "Ninjutsu",
            "702.49",
            &["702.49a", "702.49b", "702.49c", "702.49d"],
            &[C, ("leader", ParamKind::Flag, false)],
            IND,
            &["ACTIVATED"],
        ),
        "EPIC" => w(
            "Epic",
            "702.50",
            &["702.50a", "702.50b"],
            &[],
            IND,
            &["SPELL"],
        ),
        "DREDGE" => w(
            "Dredge",
            "702.52",
            &["702.52a", "702.52b"],
            &[NREQ],
            IND,
            &["REPLACEMENT"],
        ),
        "TRANSMUTE" => w(
            "Transmute",
            "702.53",
            &["702.53a", "702.53b"],
            &[C],
            IND,
            &["ACTIVATED"],
        ),
        "BLOODTHIRST" => w(
            "Bloodthirst",
            "702.54",
            &["702.54a", "702.54c"],
            &[NREQ],
            IND,
            &["REPLACEMENT"],
        ),
        "HAUNT" => w(
            "Haunt",
            "702.55",
            &["702.55a", "702.55b"],
            &[],
            IND,
            &["TRIGGERED"],
        ),
        "REPLICATE" => w(
            "Replicate",
            "702.56",
            &["702.56a", "702.56b"],
            &[C],
            IND,
            &["STATIC", "TRIGGERED"],
        ),
        "FORECAST" => w(
            "Forecast",
            "702.57",
            &["702.57a", "702.57b"],
            &[("ability", ParamKind::Instructions, true)],
            IND,
            &["ACTIVATED"],
        ),
        "GRAFT" => w(
            "Graft",
            "702.58",
            &["702.58a", "702.58b"],
            &[NREQ],
            IND,
            &["REPLACEMENT", "TRIGGERED"],
        ),
        "RECOVER" => w("Recover", "702.59", &["702.59a"], &[C], IND, &["TRIGGERED"]),
        "RIPPLE" => w(
            "Ripple",
            "702.60",
            &["702.60a", "702.60b"],
            &[NREQ],
            IND,
            &["TRIGGERED"],
        ),
        "SPLIT_SECOND" => w(
            "Split Second",
            "702.61",
            &["702.61a", "702.61b", "702.61c"],
            &[],
            RED,
            &["STATIC"],
        ),
        "SUSPEND" => w(
            "Suspend",
            "702.62",
            &["702.62a", "702.62b", "702.62c", "702.62d"],
            &[
                NREQ,
                C,
                ("counterCountFromX", ParamKind::Flag, false),
                ("countersOnly", ParamKind::Flag, false),
            ],
            IND,
            &["STATIC", "TRIGGERED"],
        ),
        "VANISHING" => w(
            "Vanishing",
            "702.63",
            &["702.63a", "702.63b", "702.63c"],
            &[("n", ParamKind::Count, false)],
            IND,
            &["REPLACEMENT", "TRIGGERED"],
        ),
        other => panic!("{other} is not in the interface table"),
    }
}

/// The rule numbers of cr-cache/rules.txt (the first token of each line, a trailing dot
/// removed), or `None` when the cache is absent.
fn cr_rule_numbers() -> Option<BTreeSet<String>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../cr-cache/rules.txt");
    let Ok(text) = std::fs::read_to_string(path) else {
        // FINEPRINT_REQUIRE_CR_CACHE=1 (the `cr` workflow) makes a missing cache a failure.
        assert!(
            std::env::var("FINEPRINT_REQUIRE_CR_CACHE").as_deref() != Ok("1"),
            "cr-cache/rules.txt is missing: run `cargo xtask cr fetch` (FINEPRINT_REQUIRE_CR_CACHE=1)"
        );
        return None;
    };
    Some(
        text.lines()
            .filter_map(|l| l.split_whitespace().next())
            .map(|t| t.trim_end_matches('.').to_owned())
            .collect(),
    )
}

// ---------------------------------------------------------------------------------------------
// Per-macro checks
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014, REQ-DOC-001: the macro is registered with the table's id, name, cr_ref,
/// cr_rules, params and multiplicity; its cr_ref and every cr_rules entry exist in
/// cr-cache/rules.txt; the expansion of valid params contains the table's ability kinds,
/// round-trips and is deterministic.
fn check_declaration(id: &str) {
    let r = reg();
    let m = r
        .get(id)
        .unwrap_or_else(|| panic!("{id} is not registered"));
    let w = want(id);
    assert_eq!(m.id, id);
    assert_eq!(m.name, w.name, "{id} name");
    assert_eq!(m.cr_ref, w.cr_ref, "{id} cr_ref");
    assert_eq!(m.cr_rules, w.cr_rules, "{id} cr_rules");
    assert_eq!(m.multiplicity, w.multiplicity, "{id} multiplicity");
    let params: Vec<_> = m
        .params
        .iter()
        .map(|p| (p.name, p.kind, p.required))
        .collect();
    assert_eq!(params, w.params.to_vec(), "{id} params");
    match cr_rule_numbers() {
        None => eprintln!("cr-cache/rules.txt absent: skipping the CR presence check of {id}"),
        Some(rules) => {
            assert!(
                rules.contains(m.cr_ref),
                "{id}: {} not in rules.txt",
                m.cr_ref
            );
            for rule in m.cr_rules {
                assert!(rules.contains(*rule), "{id}: {rule} not in rules.txt");
                assert!(
                    rule.starts_with(m.cr_ref),
                    "{id}: {rule} under {}",
                    m.cr_ref
                );
            }
        }
    }
    let e = ok(id, valid(id));
    let got = kinds(&e);
    for k in w.kinds {
        assert!(got.contains(k), "{id}: {k} missing from {got:?}");
    }
    assert_eq!(e.facts, KeywordFacts::default(), "{id}: no facts");
    round_trip(&e);
    assert_eq!(ok(id, valid(id)), e, "{id}: deterministic");
    for (i, a) in e.abilities.iter().enumerate() {
        assert_eq!(a.base().ability_id, format!("{CARD}.a0.k{i}"), "{id} ids");
    }
}

/// Wrong-shape values for a param of `kind`.
fn bad_values(kind: ParamKind) -> Vec<Value> {
    match kind {
        ParamKind::Cost => vec![
            json!("nope"),
            json!([cost()]),
            json!({"cost": "NOT_A_COST"}),
            json!({"cost": "PAY_LIFE", "amount": {"LITERAL": 1.5}}),
            Value::Null,
        ],
        ParamKind::Count => vec![
            json!("2"),
            json!(-1),
            json!(1.5),
            json!(0),
            json!(1_u64 << 53),
            json!(u64::MAX),
            Value::Null,
        ],
        ParamKind::Quality => vec![
            json!("nope"),
            json!(5),
            json!({"pred": "NOPE"}),
            Value::Null,
        ],
        ParamKind::Flag => vec![json!("yes"), json!(1), Value::Null],
        ParamKind::Instructions => vec![
            json!("nope"),
            json!([activated_ability()]),
            json!({"kind": "ACTIVATED"}),
            Value::Null,
        ],
        other => panic!("no bad values for {other:?}"),
    }
}

/// REQ-DSL-014, R12: an unknown param is `UnknownParam`; each missing required param is
/// `MissingParam`; each wrong-shape or out-of-range value of each param is `BadParam` naming
/// that param.
fn check_param_errors(id: &str) {
    let mut extra = valid(id);
    extra["bogus"] = json!(1);
    assert_eq!(
        err(id, extra),
        KeywordError::UnknownParam {
            keyword: id.to_owned(),
            param: "bogus".to_owned(),
        }
    );
    let w = want(id);
    for (name, kind, required) in w.params {
        if *required {
            let mut missing = valid(id);
            if let Value::Object(m) = &mut missing {
                m.remove(*name);
            }
            assert_eq!(
                err(id, missing),
                KeywordError::MissingParam {
                    keyword: id.to_owned(),
                    param: (*name).to_owned(),
                },
                "{id} missing {name}"
            );
        }
        for bad in bad_values(*kind) {
            let mut p = valid(id);
            p[*name] = bad.clone();
            match err(id, p) {
                KeywordError::BadParam { keyword, param, .. } => {
                    assert_eq!(keyword, id);
                    assert_eq!(param, *name, "{id} {name} {bad}");
                }
                other => panic!("{id} {name} {bad}: {other:?}"),
            }
        }
    }
}

/// REQ-DSL-014: two identical instances expanded together give one ability set for a Redundant
/// macro and two (`.a0.kN` then `.a1.kN`) for an Independent one.
fn check_multiplicity(id: &str) {
    let one = ok(id, valid(id));
    let first = kw(CARD, id, valid(id));
    let mut second = kw(CARD, id, valid(id));
    second.base.ability_id = format!("{CARD}.a1");
    let two = reg().expand_all(&[first, second]).expect("expand_all");
    match want(id).multiplicity {
        Multiplicity::Redundant => assert_eq!(two, one, "{id}: redundant"),
        Multiplicity::Independent => {
            let n = one.abilities.len();
            assert_eq!(two.abilities.len(), 2 * n, "{id}: independent");
            for (i, a) in two.abilities.iter().enumerate() {
                let want_id = format!("{CARD}.a{}.k{}", i / n, i % n);
                assert_eq!(a.base().ability_id, want_id, "{id}: input order");
            }
        }
    }
}

/// Generates the three per-macro tests.
macro_rules! keyword_tests {
    ($id:literal, $decl:ident, $errors:ident, $mult:ident) => {
        /// REQ-DSL-014, REQ-DOC-001: the declaration of the macro (see `check_declaration`).
        #[test]
        fn $decl() {
            check_declaration($id);
        }

        /// REQ-DSL-014, R12: the parameter errors of the macro (see `check_param_errors`).
        #[test]
        fn $errors() {
            check_param_errors($id);
        }

        /// REQ-DSL-014; CR 113.2c and the macro's own multiplicity rule: two instances (see
        /// `check_multiplicity`).
        #[test]
        fn $mult() {
            check_multiplicity($id);
        }
    };
}

// CR 702.24a, 702.24b
keyword_tests!(
    "CUMULATIVE_UPKEEP",
    req_dsl_014_cumulative_upkeep_declaration,
    req_dsl_014_cumulative_upkeep_param_errors,
    req_dsl_014_cumulative_upkeep_multiplicity
);
// CR 702.26a, 702.26p
keyword_tests!(
    "PHASING",
    req_dsl_014_phasing_declaration,
    req_dsl_014_phasing_param_errors,
    req_dsl_014_phasing_multiplicity
);
// CR 702.29a, 702.29b, 702.29e, 702.29f
keyword_tests!(
    "CYCLING",
    req_dsl_014_cycling_declaration,
    req_dsl_014_cycling_param_errors,
    req_dsl_014_cycling_multiplicity
);
// CR 702.30a
keyword_tests!(
    "ECHO",
    req_dsl_014_echo_declaration,
    req_dsl_014_echo_param_errors,
    req_dsl_014_echo_multiplicity
);
// CR 702.32a
keyword_tests!(
    "FADING",
    req_dsl_014_fading_declaration,
    req_dsl_014_fading_param_errors,
    req_dsl_014_fading_multiplicity
);
// CR 702.37a to 702.37e
keyword_tests!(
    "MORPH",
    req_dsl_014_morph_declaration,
    req_dsl_014_morph_param_errors,
    req_dsl_014_morph_multiplicity
);
// CR 702.38a, 702.38b
keyword_tests!(
    "AMPLIFY",
    req_dsl_014_amplify_declaration,
    req_dsl_014_amplify_param_errors,
    req_dsl_014_amplify_multiplicity
);
// CR 702.44a, 702.44b, 702.44d
keyword_tests!(
    "SUNBURST",
    req_dsl_014_sunburst_declaration,
    req_dsl_014_sunburst_param_errors,
    req_dsl_014_sunburst_multiplicity
);
// CR 702.46a, 702.46b
keyword_tests!(
    "SOULSHIFT",
    req_dsl_014_soulshift_declaration,
    req_dsl_014_soulshift_param_errors,
    req_dsl_014_soulshift_multiplicity
);
// CR 702.47a, 702.47b
keyword_tests!(
    "SPLICE",
    req_dsl_014_splice_declaration,
    req_dsl_014_splice_param_errors,
    req_dsl_014_splice_multiplicity
);
// CR 702.48a to 702.48c
keyword_tests!(
    "OFFERING",
    req_dsl_014_offering_declaration,
    req_dsl_014_offering_param_errors,
    req_dsl_014_offering_multiplicity
);
// CR 702.49a
keyword_tests!(
    "NINJUTSU",
    req_dsl_014_ninjutsu_declaration,
    req_dsl_014_ninjutsu_param_errors,
    req_dsl_014_ninjutsu_multiplicity
);
// CR 702.50a, 702.50b
keyword_tests!(
    "EPIC",
    req_dsl_014_epic_declaration,
    req_dsl_014_epic_param_errors,
    req_dsl_014_epic_multiplicity
);
// CR 702.52a, 702.52b
keyword_tests!(
    "DREDGE",
    req_dsl_014_dredge_declaration,
    req_dsl_014_dredge_param_errors,
    req_dsl_014_dredge_multiplicity
);
// CR 702.53a, 702.53b
keyword_tests!(
    "TRANSMUTE",
    req_dsl_014_transmute_declaration,
    req_dsl_014_transmute_param_errors,
    req_dsl_014_transmute_multiplicity
);
// CR 702.54a, 702.54c
keyword_tests!(
    "BLOODTHIRST",
    req_dsl_014_bloodthirst_declaration,
    req_dsl_014_bloodthirst_param_errors,
    req_dsl_014_bloodthirst_multiplicity
);
// CR 702.55a, 702.55b
keyword_tests!(
    "HAUNT",
    req_dsl_014_haunt_declaration,
    req_dsl_014_haunt_param_errors,
    req_dsl_014_haunt_multiplicity
);
// CR 702.56a, 702.56b
keyword_tests!(
    "REPLICATE",
    req_dsl_014_replicate_declaration,
    req_dsl_014_replicate_param_errors,
    req_dsl_014_replicate_multiplicity
);
// CR 702.57a, 702.57b
keyword_tests!(
    "FORECAST",
    req_dsl_014_forecast_declaration,
    req_dsl_014_forecast_param_errors,
    req_dsl_014_forecast_multiplicity
);
// CR 702.58a, 702.58b
keyword_tests!(
    "GRAFT",
    req_dsl_014_graft_declaration,
    req_dsl_014_graft_param_errors,
    req_dsl_014_graft_multiplicity
);
// CR 702.59a
keyword_tests!(
    "RECOVER",
    req_dsl_014_recover_declaration,
    req_dsl_014_recover_param_errors,
    req_dsl_014_recover_multiplicity
);
// CR 702.60a, 702.60b
keyword_tests!(
    "RIPPLE",
    req_dsl_014_ripple_declaration,
    req_dsl_014_ripple_param_errors,
    req_dsl_014_ripple_multiplicity
);
// CR 702.61a to 702.61c
keyword_tests!(
    "SPLIT_SECOND",
    req_dsl_014_split_second_declaration,
    req_dsl_014_split_second_param_errors,
    req_dsl_014_split_second_multiplicity
);
// CR 702.62a to 702.62d
keyword_tests!(
    "SUSPEND",
    req_dsl_014_suspend_declaration,
    req_dsl_014_suspend_param_errors,
    req_dsl_014_suspend_multiplicity
);
// CR 702.63a to 702.63c
keyword_tests!(
    "VANISHING",
    req_dsl_014_vanishing_declaration,
    req_dsl_014_vanishing_param_errors,
    req_dsl_014_vanishing_multiplicity
);

// ---------------------------------------------------------------------------------------------
// Expansion shapes
// ---------------------------------------------------------------------------------------------

/// `{"ref":"SELF"}`.
fn s() -> Value {
    json!({"ref": "SELF"})
}

/// The upkeep trigger wire form.
fn upkeep() -> Value {
    json!({"mode": "PHASE_STEP", "step": "UPKEEP", "whose": {"ref": "CONTROLLER"}})
}

/// The "sacrifice it" wire form.
fn sacrifice_self() -> Value {
    json!({"op": "SACRIFICE", "player": {"ref": "CONTROLLER"}, "selector": s(),
        "count": {"LITERAL": 1}})
}

/// `COMPARE GE lhs {"LITERAL": n}`.
fn ge(lhs: Value, n: i64) -> Value {
    json!({"pred": "COMPARE", "cmp": "GE", "lhs": lhs, "rhs": {"LITERAL": n}})
}

/// `{"ATTR":{SELF, {"COUNTERS": kind}}}`.
fn self_counters(kind: &str) -> Value {
    json!({"ATTR": {"ref": "SELF", "attr": {"COUNTERS": kind}}})
}

/// The "enters with" REPLACEMENT wire form of ability `k`.
fn enters_with(k: usize, kind: &str, n: i64) -> Value {
    json!({
        "kind": "REPLACEMENT",
        "abilityId": format!("{CARD}.a0.k{k}"),
        "match": {"event": "ENTERS", "affected": s()},
        "replaceWith": [{"op": "MODIFY_EVENT", "set": {"counterKind": kind, "counterCount": n}}],
    })
}

/// REQ-DSL-014; CR 702.24a: an upkeep trigger, intervening if on the battlefield, that adds an
/// age counter then sacrifices unless the cost is paid.
#[test]
fn req_dsl_014_cumulative_upkeep_expansion_shape() {
    let e = ok("CUMULATIVE_UPKEEP", json!({"cost": mana("{1}")}));
    assert_eq!(kinds(&e), ["TRIGGERED"]);
    assert_eq!(at(&e, "/0/trigger"), upkeep());
    assert_eq!(
        at(&e, "/0/interveningIf"),
        ge(
            json!({"COUNT": {"zones": ["BATTLEFIELD"], "pred": "SAME_AS", "ref": "SELF"}}),
            1
        )
    );
    assert_eq!(
        at(&e, "/0/effect"),
        json!([
            {"op": "PUT_COUNTERS", "objects": s(), "kind": "age", "count": {"LITERAL": 1}},
            {"op": "UNLESS", "payer": {"ref": "CONTROLLER"}, "cost": [mana("{1}")],
                "costTimes": {"ATTR": {"ref": "SELF", "attr": {"COUNTERS": "age"}}},
                "body": [sacrifice_self()]},
        ])
    );
}

/// REQ-DSL-014; CR 702.26a: a STATIC UNTAP_RULE marking the phasing permanent.
#[test]
fn req_dsl_014_phasing_expansion_shape() {
    let e = ok("PHASING", json!({}));
    assert_eq!(
        at(&e, "/0/effects"),
        json!([{"type": "RULE", "kind": "UNTAP_RULE", "keyword": "PHASING", "objects": s(),
            "phasing": true}])
    );
}

/// REQ-DSL-014; CR 702.29a, 702.29b, 702.29e: an ACTIVATED ability functioning in the hand,
/// cost then discard this card; draw a card, or with a quality search, then shuffle.
#[test]
fn req_dsl_014_cycling_expansion_shape() {
    let e = ok("CYCLING", json!({"cost": mana("{1}")}));
    assert_eq!(at(&e, "/0/functionsIn"), json!(["HAND"]));
    assert_eq!(
        at(&e, "/0/cost"),
        json!([mana("{1}"), {"cost": "DISCARD", "selector": s(), "count": {"LITERAL": 1}}])
    );
    assert_eq!(
        at(&e, "/0/effect"),
        json!([{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}}])
    );
    assert!(wire(&e).pointer("/0/timing").is_none());
    // CR 702.29e: typecycling; the quality is the search selector as given (SEARCH_LIBRARY
    // already searches the library).
    for q in [
        json!({"pred": "IS_LAND"}),
        json!({"zones": ["LIBRARY"], "pred": "IS_LAND"}),
        json!({"ref": "SELF"}),
    ] {
        let t = ok(
            "CYCLING",
            json!({"cost": mana("{1}"), "quality": q.clone()}),
        );
        assert_eq!(at(&t, "/0/effect/0/selector"), q);
        assert_eq!(at(&t, "/0/effect/0/op"), json!("SEARCH_LIBRARY"));
        assert_eq!(at(&t, "/0/effect/0/toZone"), json!("HAND"));
        assert_eq!(at(&t, "/0/effect/1/op"), json!("SHUFFLE"));
        assert_eq!(at(&t, "/0/cost"), at(&e, "/0/cost"));
    }
}

/// REQ-DSL-014; CR 702.30a: an upkeep trigger with the "came under your control" intervening
/// if, sacrificing unless the echo cost is paid.
#[test]
fn req_dsl_014_echo_expansion_shape() {
    let e = ok("ECHO", json!({"cost": mana("{3}")}));
    assert_eq!(at(&e, "/0/trigger"), upkeep());
    assert_eq!(
        at(&e, "/0/interveningIf"),
        ge(
            json!({"MEMORY": "history.cameUnderControlSinceLastUpkeep"}),
            1
        )
    );
    assert_eq!(
        at(&e, "/0/effect"),
        json!([{"op": "UNLESS", "payer": {"ref": "CONTROLLER"}, "cost": [mana("{3}")],
            "body": [sacrifice_self()]}])
    );
}

/// REQ-DSL-014; CR 702.32a: enters with N fade counters; at upkeep remove one, or sacrifice.
#[test]
fn req_dsl_014_fading_expansion_shape() {
    let e = ok("FADING", json!({"n": 4}));
    assert_eq!(at(&e, "/0"), enters_with(0, "fade", 4));
    assert_eq!(at(&e, "/1/trigger"), upkeep());
    assert_eq!(
        at(&e, "/1/effect"),
        json!([{"op": "IF", "cond": ge(self_counters("fade"), 1),
            "then": [{"op": "REMOVE_COUNTERS", "objects": s(), "kind": "fade",
                "count": {"LITERAL": 1}}],
            "else": [sacrifice_self()]}])
    );
}

/// REQ-DSL-014; CR 702.37a, 702.37c, 702.37e, 702.37b: an ALT_COST_GRANT of {3} face down with
/// the TURN_FACE_UP special action for the morph cost; megamorph adds the +1/+1 counter
/// replacement.
#[test]
fn req_dsl_014_morph_expansion_shape() {
    let e = ok("MORPH", json!({"cost": mana("{4}")}));
    assert_eq!(kinds(&e), ["STATIC"]);
    let rule = at(&e, "/0/effects/0");
    assert_eq!(rule["kind"], json!("ALT_COST_GRANT"));
    assert_eq!(rule["cost"], json!([mana("{3}")]));
    assert_eq!(rule["castFaceDown"], json!(true));
    assert_eq!(
        rule["specialAction"],
        json!({"action": "TURN_FACE_UP", "cost": [mana("{4}")], "from": ["BATTLEFIELD"],
            "timing": "INSTANT", "megamorph": false})
    );
    let m = ok("MORPH", json!({"cost": mana("{4}"), "megamorph": true}));
    assert_eq!(kinds(&m), ["STATIC", "REPLACEMENT"]);
    assert_eq!(at(&m, "/0/effects/0/specialAction/megamorph"), json!(true));
    assert_eq!(at(&m, "/1/match/event"), json!("TURNED_FACE_UP"));
    assert_eq!(
        at(&m, "/1/condition"),
        ge(json!({"MEMORY": "costPaid.megamorph"}), 1)
    );
    assert_eq!(
        at(&m, "/1/replaceWith/0/set"),
        json!({"counterKind": "+1/+1", "counterCount": 1})
    );
    // megamorph: false is plain morph.
    assert_eq!(
        ok("MORPH", json!({"cost": mana("{4}"), "megamorph": false})),
        e
    );
}

/// REQ-DSL-014; CR 702.38a: reveal any number of other cards from your hand, then N +1/+1
/// counters for each.
#[test]
fn req_dsl_014_amplify_expansion_shape() {
    let e = ok("AMPLIFY", json!({"n": 3}));
    assert_eq!(
        at(&e, "/0/match"),
        json!({"event": "ENTERS", "affected": s()})
    );
    assert_eq!(at(&e, "/0/replaceWith/0/op"), json!("CHOOSE"));
    assert_eq!(at(&e, "/0/replaceWith/0/store"), json!("amplify.revealed"));
    assert_eq!(
        at(&e, "/0/replaceWith/0/choice/revealTo"),
        json!({"players": "ALL_PLAYERS"})
    );
    assert_eq!(
        at(&e, "/0/replaceWith/1/set"),
        json!({"counterKind": "+1/+1", "counterCount": 3,
            "counterMultiplier": "amplify.revealed"})
    );
}

/// REQ-DSL-014; CR 702.44a, 702.44b: +1/+1 counters as a creature, charge counters otherwise,
/// per color spent, only from the stack as a resolving spell.
#[test]
fn req_dsl_014_sunburst_expansion_shape() {
    let e = ok("SUNBURST", json!({}));
    assert_eq!(kinds(&e), ["REPLACEMENT", "REPLACEMENT"]);
    for (k, creature, kind) in [(0, true, "+1/+1"), (1, false, "charge")] {
        assert_eq!(
            at(&e, &format!("/{k}/match/filters")),
            json!({"from": "STACK", "resolving": true, "asCreature": creature})
        );
        assert_eq!(
            at(&e, &format!("/{k}/replaceWith/0/set")),
            json!({"counterKind": kind, "counterCount": 1,
                "counterMultiplier": "COLORS_SPENT_TO_CAST"})
        );
    }
}

/// REQ-DSL-014; CR 702.46a: a may-trigger when it dies returning a Spirit card with mana value N
/// or less from your graveyard.
#[test]
fn req_dsl_014_soulshift_expansion_shape() {
    let e = ok("SOULSHIFT", json!({"n": 5}));
    assert_eq!(
        at(&e, "/0/trigger/event"),
        json!({"kind": "DIES", "subject": s()})
    );
    assert_eq!(at(&e, "/0/optional"), json!(true));
    assert_eq!(
        at(&e, "/0/targets/0/selector"),
        json!({"zones": ["GRAVEYARD"], "op": "AND", "conditions": [
            {"pred": "HAS_SUBTYPE", "value": {"name": "Spirit"}},
            {"pred": "MANA_VALUE", "cmp": "LE", "value": {"LITERAL": 5}},
            {"pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}},
        ]})
    );
    assert_eq!(
        at(&e, "/0/effect"),
        json!([{"op": "MOVE", "objects": {"ref": "TARGET", "slot": 0}, "toZone": "HAND"}])
    );
}

/// REQ-DSL-014; CR 702.47a, 702.47b: from the hand, an optional additional cost on a [quality]
/// spell you cast that gains this card's rules text, once per spell.
#[test]
fn req_dsl_014_splice_expansion_shape() {
    let e = ok(
        "SPLICE",
        json!({"quality": {"pred": "IS_LAND"}, "cost": mana("{1}")}),
    );
    assert_eq!(at(&e, "/0/functionsIn"), json!(["HAND"]));
    let rule = at(&e, "/0/effects/0");
    assert_eq!(rule["kind"], json!("ADDITIONAL_COST_REQUIRE"));
    assert_eq!(rule["cost"], json!([mana("{1}")]));
    assert_eq!(
        rule["objects"],
        json!({"zones": ["STACK"], "op": "AND", "conditions": [{"pred": "IS_LAND"},
            {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}]})
    );
    assert_eq!(rule["source"], s());
    for flag in ["optional", "reveal", "gainsRulesText", "oncePerSpell"] {
        assert_eq!(rule[flag], json!(true), "{flag}");
    }
}

/// REQ-DSL-014; CR 702.47a: a reference quality becomes `SAME_AS` on the stack; a filter
/// quality keeps its count and ordering, its zones become the stack.
#[test]
fn req_dsl_014_splice_quality_forms() {
    let e = ok(
        "SPLICE",
        json!({"quality": {"ref": "SELF"}, "cost": cost()}),
    );
    assert_eq!(
        at(&e, "/0/effects/0/objects"),
        json!({"zones": ["STACK"], "op": "AND", "conditions": [{"pred": "SAME_AS", "ref": "SELF"},
            {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}]})
    );
    let counted = json!({"zones": ["HAND"], "count": {"LITERAL": 1}});
    let e = ok("SPLICE", json!({"quality": counted, "cost": cost()}));
    assert_eq!(
        at(&e, "/0/effects/0/objects"),
        json!({"zones": ["STACK"], "count": {"LITERAL": 1},
            "pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}})
    );
}

/// REQ-DSL-014; CR 702.48a, 702.48c: on the stack, an optional sacrifice of a [quality]
/// permanent you control, the reduction and the instant timing while it was paid.
#[test]
fn req_dsl_014_offering_expansion_shape() {
    let e = ok("OFFERING", json!({"quality": {"pred": "IS_LAND"}}));
    assert_eq!(kinds(&e), ["STATIC", "STATIC", "STATIC"]);
    for k in 0..3 {
        assert_eq!(at(&e, &format!("/{k}/functionsIn")), json!(["STACK"]));
    }
    assert_eq!(
        at(&e, "/0/effects/0/cost"),
        json!([{"cost": "SACRIFICE", "selector": {"zones": ["BATTLEFIELD"], "op": "AND",
            "conditions": [{"pred": "IS_LAND"},
                {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}]},
            "count": {"LITERAL": 1}}])
    );
    assert_eq!(at(&e, "/0/effects/0/optional"), json!(true));
    let paid = ge(json!({"MEMORY": "costPaid.offering"}), 1);
    assert_eq!(at(&e, "/1/condition"), paid);
    assert_eq!(at(&e, "/1/effects/0/kind"), json!("COST_REDUCTION"));
    assert_eq!(at(&e, "/2/condition"), paid);
    assert_eq!(at(&e, "/2/effects/0/kind"), json!("TIMING_PERMISSION"));
    assert_eq!(at(&e, "/2/effects/0/timing"), json!("INSTANT"));
}

/// REQ-DSL-014; CR 702.49a: from the hand, cost, reveal and return an attacking creature you
/// control; this card enters tapped.
#[test]
fn req_dsl_014_ninjutsu_expansion_shape() {
    // CR 702.49d. Only this variant functions in the command zone.
    let variant = ok("NINJUTSU", json!({"cost": mana("{1}"),"leader":true}));
    assert_eq!(at(&variant, "/0/functionsIn"), json!(["HAND", "COMMAND"]));
    let e = ok("NINJUTSU", json!({"cost": mana("{1}")}));
    assert_eq!(at(&e, "/0/functionsIn"), json!(["HAND"]));
    assert_eq!(at(&e, "/0/cost/0"), mana("{1}"));
    assert_eq!(
        at(&e, "/0/cost/1"),
        json!({"cost": "REVEAL", "selector": s()})
    );
    assert_eq!(at(&e, "/0/cost/2/cost"), json!("RETURN_TO_HAND"));
    assert_eq!(
        at(&e, "/0/cost/2/selector/conditions"),
        json!([{"pred": "IS_CREATURE"}, {"pred": "ATTACKING"},
            {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}])
    );
    assert_eq!(
        at(&e, "/0/effect"),
        json!([{"op": "MOVE", "objects": s(), "toZone": "BATTLEFIELD", "tapped": true}])
    );
}

/// REQ-DSL-014; CR 702.50a: two SPELL abilities: no more spells for the rest of the game, and a
/// copy of this spell at each of your upkeeps.
#[test]
fn req_dsl_014_epic_expansion_shape() {
    let e = ok("EPIC", json!({}));
    assert_eq!(kinds(&e), ["SPELL", "SPELL"]);
    assert_eq!(at(&e, "/0/effect/0/op"), json!("CREATE_CONTINUOUS_EFFECT"));
    assert_eq!(at(&e, "/0/effect/0/duration"), json!({"kind": "PERMANENT"}));
    assert_eq!(
        at(&e, "/0/effect/0/effects/0"),
        json!({"type": "RULE", "kind": "PROHIBITION", "keyword": "EPIC", "objects": s(),
            "players": {"ref": "CONTROLLER"}, "action": "CAST"})
    );
    assert_eq!(
        at(&e, "/1/effect/0"),
        json!({"op": "CREATE_DELAYED_TRIGGER", "trigger": upkeep(),
            "effect": [{"op": "COPY_SPELL_OR_ABILITY",
                "objects": {"ref": "BOUND", "var": "$epicSpell"}, "newTargets": true}],
            "captures": {"$epicSpell": s()}, "oneShot": false})
    );
}

/// REQ-DSL-014; CR 702.52a, 702.52b: from the graveyard, with at least N cards in your library,
/// a draw may be replaced by mill N and returning this card to your hand.
#[test]
fn req_dsl_014_dredge_expansion_shape() {
    let e = ok("DREDGE", json!({"n": 6}));
    assert_eq!(at(&e, "/0/functionsIn"), json!(["GRAVEYARD"]));
    assert_eq!(
        at(&e, "/0/condition"),
        ge(
            json!({"PLAYER_ATTR": {"ref": "CONTROLLER", "attr": "LIBRARY_SIZE"}}),
            6
        )
    );
    assert_eq!(at(&e, "/0/optional"), json!(true));
    assert_eq!(
        at(&e, "/0/match"),
        json!({"event": "DRAWN", "affected": {"ref": "CONTROLLER"}})
    );
    assert_eq!(
        at(&e, "/0/replaceWith"),
        json!([{"op": "INSTEAD", "instructions": [
            {"op": "MILL", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 6}},
            {"op": "MOVE", "objects": s(), "toZone": "HAND"},
        ]}])
    );
}

/// REQ-DSL-014; CR 702.53a: from the hand at sorcery speed, cost and discard; search for a card
/// with the same mana value, then shuffle.
#[test]
fn req_dsl_014_transmute_expansion_shape() {
    let e = ok("TRANSMUTE", json!({"cost": mana("{1}")}));
    assert_eq!(at(&e, "/0/functionsIn"), json!(["HAND"]));
    assert_eq!(at(&e, "/0/timing"), json!("SORCERY"));
    assert_eq!(at(&e, "/0/cost/1/cost"), json!("DISCARD"));
    assert_eq!(
        at(&e, "/0/effect/0/selector"),
        json!({"zones": ["LIBRARY"], "pred": "MANA_VALUE", "cmp": "EQ",
            "value": {"ATTR": {"ref": "SOURCE_LKI", "attr": "MANA_VALUE"}}})
    );
    assert_eq!(at(&e, "/0/effect/1/op"), json!("SHUFFLE"));
}

/// REQ-DSL-014; CR 702.54a: enters with N +1/+1 counters if an opponent was dealt damage this
/// turn.
#[test]
fn req_dsl_014_bloodthirst_expansion_shape() {
    let e = ok("BLOODTHIRST", json!({"n": 2}));
    let mut want = enters_with(0, "+1/+1", 2);
    want["condition"] = ge(json!({"MEMORY": "history.opponentDealtDamageThisTurn"}), 1);
    assert_eq!(at(&e, "/0"), want);
}

/// REQ-DSL-014; CR 702.55a, 702.55b: as a permanent dies, or as a spell goes to the graveyard
/// while resolving, exile it haunting target creature.
#[test]
fn req_dsl_014_haunt_expansion_shape() {
    let e = ok("HAUNT", json!({}));
    assert_eq!(kinds(&e), ["TRIGGERED", "TRIGGERED"]);
    assert_eq!(
        at(&e, "/0/trigger/event"),
        json!({"kind": "DIES", "subject": s()})
    );
    assert_eq!(
        at(&e, "/1/trigger/event/filters"),
        json!({"from": "STACK", "to": "GRAVEYARD", "resolving": true})
    );
    for k in 0..2 {
        assert_eq!(
            at(&e, &format!("/{k}/targets/0/selector")),
            json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
        );
        assert_eq!(
            at(&e, &format!("/{k}/effect")),
            json!([{"op": "MOVE", "objects": s(), "toZone": "EXILE"},
                {"op": "REMEMBER", "key": "haunt.haunted", "into": "LINKED",
                    "objects": {"ref": "TARGET", "slot": 0}}])
        );
    }
}

/// REQ-DSL-014; CR 702.56a: a repeatable optional additional cost and a cast trigger copying the
/// spell once per payment.
#[test]
fn req_dsl_014_replicate_expansion_shape() {
    let e = ok("REPLICATE", json!({"cost": mana("{1}")}));
    assert_eq!(kinds(&e), ["STATIC", "TRIGGERED"]);
    assert_eq!(at(&e, "/0/effects/0/repeatable"), json!(true));
    assert_eq!(at(&e, "/0/effects/0/cost"), json!([mana("{1}")]));
    assert_eq!(
        at(&e, "/1/trigger/event"),
        json!({"kind": "CAST", "subject": s()})
    );
    assert_eq!(
        at(&e, "/1/interveningIf"),
        ge(
            json!({"MEMORY": format!("costPaid.replicate@{CARD}.a0.k0")}),
            1
        )
    );
    assert_eq!(
        at(&e, "/1/effect"),
        json!([{"op": "REPEAT", "times": {"MEMORY": format!("costPaid.replicate@{CARD}.a0.k0")},
            "body": [{"op": "COPY_SPELL_OR_ABILITY", "objects": s(), "newTargets": true}]}])
    );
}

/// REQ-DSL-014; CR 702.57a, 702.57b: the given activated ability, from the hand, during your
/// turn, once each turn; a non-ACTIVATED ability or a fixed timing is refused.
#[test]
fn req_dsl_014_forecast_expansion_shape() {
    let e = ok("FORECAST", json!({"ability": activated_ability()}));
    assert_eq!(at(&e, "/0/abilityId"), json!(format!("{CARD}.a0.k0")));
    assert_eq!(at(&e, "/0/functionsIn"), json!(["HAND"]));
    assert_eq!(at(&e, "/0/timing"), json!("YOUR_TURN"));
    assert_eq!(at(&e, "/0/limits"), json!([{"perTurn": 1}]));
    assert_eq!(at(&e, "/0/cost"), json!([mana("{1}")]));
    assert_eq!(at(&e, "/0/effect/0/op"), json!("DRAW"));
    // An own limit and condition are kept.
    let mut body = activated_ability();
    body["limits"] = json!([{"perGame": 2}]);
    body["condition"] = json!({"pred": "IS_CREATURE"});
    body["timing"] = json!("INSTANT");
    let k = ok("FORECAST", json!({"ability": body}));
    assert_eq!(at(&k, "/0/limits"), json!([{"perGame": 2}, {"perTurn": 1}]));
    assert_eq!(at(&k, "/0/condition"), json!({"pred": "IS_CREATURE"}));
    // Not ACTIVATED, or a timing forecast would override.
    let mut sorcery = activated_ability();
    sorcery["timing"] = json!("SORCERY");
    let triggered = json!({"kind": "TRIGGERED", "abilityId": "x",
        "trigger": {"mode": "PHASE_STEP", "step": "UPKEEP", "whose": {"ref": "CONTROLLER"}},
        "effect": [{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}}]});
    for bad in [sorcery, triggered] {
        assert!(matches!(
            err("FORECAST", json!({"ability": bad})),
            KeywordError::BadParam { ref param, .. } if param == "ability"
        ));
    }
}

/// REQ-DSL-014; CR 702.58a: enters with N +1/+1 counters; when another creature enters, if it
/// has a +1/+1 counter, you may move one onto that creature.
#[test]
fn req_dsl_014_graft_expansion_shape() {
    let e = ok("GRAFT", json!({"n": 2}));
    assert_eq!(at(&e, "/0"), enters_with(0, "+1/+1", 2));
    assert_eq!(
        at(&e, "/1/trigger/event"),
        json!({"kind": "ENTERS", "subject": {"op": "AND", "conditions": [
            {"pred": "IS_CREATURE"}, {"op": "NOT", "condition": {"pred": "SAME_AS", "ref": "SELF"}}]},
            "bind": {"object": "$graftCreature"}})
    );
    assert_eq!(at(&e, "/1/optional"), json!(true));
    assert_eq!(at(&e, "/1/interveningIf"), ge(self_counters("+1/+1"), 1));
    assert_eq!(
        at(&e, "/1/effect"),
        json!([{"op": "MOVE_COUNTERS", "from": s(),
            "to": {"ref": "BOUND", "var": "$graftCreature"}, "kind": "+1/+1",
            "count": {"LITERAL": 1}}])
    );
}

/// REQ-DSL-014; CR 702.59a: from the graveyard, when a creature is put into your graveyard from
/// the battlefield, pay to return this card to your hand, otherwise exile it.
#[test]
fn req_dsl_014_recover_expansion_shape() {
    let e = ok("RECOVER", json!({"cost": mana("{2}")}));
    assert_eq!(at(&e, "/0/functionsIn"), json!(["GRAVEYARD"]));
    assert_eq!(
        at(&e, "/0/trigger/event"),
        json!({"kind": "DIES", "subject": {"op": "AND", "conditions": [
            {"pred": "IS_CREATURE"}, {"pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}}]}})
    );
    assert_eq!(
        at(&e, "/0/effect"),
        json!([
            {"op": "UNLESS", "payer": {"ref": "CONTROLLER"}, "cost": [mana("{2}")],
                "body": [{"op": "MOVE", "objects": s(), "toZone": "EXILE"}]},
            {"op": "IF", "cond": ge(json!({"COUNT": {"zones": ["GRAVEYARD"],
                    "pred": "SAME_AS", "ref": "SELF"}}), 1),
                "then": [{"op": "MOVE", "objects": s(), "toZone": "HAND"}]},
        ])
    );
}

/// REQ-DSL-014; CR 702.60a: on the stack, a may cast trigger revealing the top N cards, casting
/// revealed cards free and putting the rest on the bottom.
#[test]
fn req_dsl_014_ripple_expansion_shape() {
    let e = ok("RIPPLE", json!({"n": 4}));
    assert_eq!(at(&e, "/0/functionsIn"), json!(["STACK"]));
    assert_eq!(
        at(&e, "/0/trigger/event"),
        json!({"kind": "CAST", "subject": s()})
    );
    assert_eq!(at(&e, "/0/optional"), json!(true));
    assert_eq!(
        at(&e, "/0/effect/0/objects"),
        json!({"zones": ["LIBRARY"], "count": {"LITERAL": 4},
            "ordering": {"by": "ZONE_POSITION", "direction": "ASC"},
            "pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}})
    );
    let ops: Vec<Value> = (0..4)
        .map(|i| at(&e, &format!("/0/effect/{i}/op")))
        .collect();
    assert_eq!(
        ops,
        [
            json!("REMEMBER"),
            json!("REVEAL"),
            json!("CAST_FROM"),
            json!("MOVE")
        ]
    );
    assert_eq!(at(&e, "/0/effect/2/withoutPaying"), json!(true));
    assert_eq!(at(&e, "/0/effect/3/position"), json!("BOTTOM"));
}

/// REQ-DSL-014; CR 702.61a, 702.61b: on the stack, no player casts spells or activates non-mana
/// abilities.
#[test]
fn req_dsl_014_split_second_expansion_shape() {
    let e = ok("SPLIT_SECOND", json!({}));
    assert_eq!(at(&e, "/0/functionsIn"), json!(["STACK"]));
    assert_eq!(at(&e, "/0/effects/0/kind"), json!("PROHIBITION"));
    assert_eq!(at(&e, "/0/effects/0/action"), json!("CAST"));
    assert_eq!(at(&e, "/0/effects/1/action"), json!("ACTIVATE"));
    assert_eq!(at(&e, "/0/effects/1/exceptManaAbilities"), json!(true));
    assert_eq!(
        at(&e, "/0/effects/1/players"),
        json!({"players": "ALL_PLAYERS"})
    );
}

/// REQ-DSL-014; CR 702.62a, 702.62b, 702.62d: the SUSPEND special action from the hand; in
/// exile, an upkeep tick while suspended and the free cast on the last time counter; haste for
/// a creature spell cast this way.
#[test]
fn req_dsl_014_suspend_expansion_shape() {
    let e = ok("SUSPEND", json!({"n": 3, "cost": mana("{R}")}));
    assert_eq!(kinds(&e), ["STATIC", "TRIGGERED", "TRIGGERED", "STATIC"]);
    assert_eq!(at(&e, "/0/functionsIn"), json!(["HAND"]));
    assert_eq!(
        at(&e, "/0/effects/0/specialAction"),
        json!({"action": "SUSPEND", "cost": [mana("{R}")], "from": ["HAND"],
            "timing": "INSTANT", "ifCouldBeginToCast": true, "counterKind": "time",
            "counterCount": 3})
    );
    assert_eq!(at(&e, "/1/functionsIn"), json!(["EXILE"]));
    assert_eq!(at(&e, "/1/trigger"), upkeep());
    assert_eq!(at(&e, "/1/interveningIf"), ge(self_counters("time"), 1));
    assert_eq!(at(&e, "/2/functionsIn"), json!(["EXILE"]));
    assert_eq!(
        at(&e, "/2/trigger/event"),
        json!({"kind": "COUNTERS_REMOVED", "subject": s(),
            "filters": {"kind": "time", "remaining": 0}})
    );
    assert_eq!(
        at(&e, "/2/effect"),
        json!([{"op": "CAST_FROM", "objects": s(), "withoutPaying": true}])
    );
    assert_eq!(
        at(&e, "/3/condition"),
        ge(json!({"MEMORY": "costPaid.suspend"}), 1)
    );
    assert_eq!(at(&e, "/3/effects/0/kind"), json!("HASTE_AS_THOUGH"));
}

/// REQ-DSL-014; CR 702.63a, 702.63b: with N, enters with N time counters; the upkeep removal and
/// the sacrifice on the last time counter; without N only the two triggers.
#[test]
fn req_dsl_014_vanishing_expansion_shape() {
    let e = ok("VANISHING", json!({"n": 3}));
    assert_eq!(kinds(&e), ["REPLACEMENT", "TRIGGERED", "TRIGGERED"]);
    assert_eq!(at(&e, "/0"), enters_with(0, "time", 3));
    assert_eq!(at(&e, "/1/trigger"), upkeep());
    assert_eq!(at(&e, "/1/interveningIf"), ge(self_counters("time"), 1));
    assert_eq!(at(&e, "/2/effect"), json!([sacrifice_self()]));
    // CR 702.63b: vanishing without a number.
    let bare = ok("VANISHING", json!({}));
    assert_eq!(kinds(&bare), ["TRIGGERED", "TRIGGERED"]);
    assert_eq!(at(&bare, "/0/abilityId"), json!(format!("{CARD}.a0.k0")));
    assert_eq!(at(&bare, "/0/trigger"), upkeep());
    assert_eq!(at(&bare, "/1/abilityId"), json!(format!("{CARD}.a0.k1")));
    assert_eq!(at(&bare, "/1/effect"), json!([sacrifice_self()]));
    round_trip(&bare);
}

/// REQ-DSL-014; CR 702.24a, 702.32a, 702.63a and the other count keywords: the count is carried
/// verbatim at both bounds (1 and 2^53 - 1).
#[test]
fn req_dsl_014_count_bounds_accepted() {
    let max = (1_i64 << 53) - 1;
    for id in [
        "FADING",
        "AMPLIFY",
        "SOULSHIFT",
        "DREDGE",
        "BLOODTHIRST",
        "GRAFT",
        "RIPPLE",
    ] {
        for n in [1, max] {
            let e = ok(id, json!({"n": n}));
            assert!(wire(&e).to_string().contains(&n.to_string()), "{id} {n}");
            round_trip(&e);
        }
    }
    for n in [1, max] {
        round_trip(&ok("SUSPEND", json!({"n": n, "cost": cost()})));
        round_trip(&ok("VANISHING", json!({"n": n})));
    }
}

// ---------------------------------------------------------------------------------------------
// Family surface
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014: EXT_A_IDS is exactly the registered ids, ascending without duplicates; every
/// interface-table id is in it; registering twice is DuplicateMacro.
#[test]
fn req_dsl_014_ext_a_ids_match_registration() {
    let r = reg();
    assert_eq!(r.ids(), EXT_A_IDS.to_vec());
    assert!(
        EXT_A_IDS.windows(2).all(|w| w[0] < w[1]),
        "ascending, no duplicates"
    );
    assert_eq!(EXT_A_IDS.len(), 25);
    for id in EXT_A_IDS {
        let _ = want(id);
    }
    let mut again = reg();
    assert_eq!(
        register_ext_a(&mut again),
        Err(KeywordError::DuplicateMacro(EXT_A_IDS[0].to_owned()))
    );
    assert_eq!(again.ids(), EXT_A_IDS.to_vec(), "unchanged");
}

/// REQ-DSL-014; SRS 14.7: every macro is a RulesVocabulary keyword ability with the same name
/// and heading rule.
#[test]
fn req_dsl_014_ext_a_macros_match_vocabulary() {
    let vocab = RulesVocabulary::bundled().expect("bundled vocab");
    for m in reg().iter() {
        let k = vocab
            .keyword_ability(m.id)
            .unwrap_or_else(|| panic!("{} is not a vocab keyword ability", m.id));
        assert_eq!(k.name, m.name, "{}", m.id);
        assert_eq!(k.rule_ref, m.cr_ref, "{}", m.id);
    }
}

/// REQ-DSL-014: the family composes with every other family (`with_all` contains every ext_a
/// macro, expanding identically).
#[test]
fn req_dsl_014_ext_a_in_with_all() {
    let all = KeywordRegistry::with_all();
    for id in EXT_A_IDS {
        let k = kw(CARD, id, valid(id));
        assert_eq!(all.expand(&k), reg().expand(&k), "{id}");
    }
}

/// REQ-DSL-014; CR 702.26p, 702.61c: redundant instances with different params are not
/// deduplicated by accident (there are no params), and a redundant instance after an
/// independent one still adds nothing.
#[test]
fn req_dsl_014_ext_a_mixed_instances() {
    let ks: Vec<KeywordInstanceAST> = [
        ("PHASING", json!({})),
        ("ECHO", valid("ECHO")),
        ("PHASING", json!({})),
        ("SPLIT_SECOND", json!({})),
        ("SPLIT_SECOND", Value::Null),
    ]
    .into_iter()
    .map(|(id, p)| kw(CARD, id, p))
    .collect();
    let e = reg().expand_all(&ks).expect("expand_all");
    assert_eq!(kinds(&e), ["STATIC", "TRIGGERED", "STATIC"]);
}

// ---------------------------------------------------------------------------------------------
// Property test
// ---------------------------------------------------------------------------------------------

/// A value below `n` (n > 0).
fn below(rng: &mut SplitMix64, n: u64) -> u64 {
    rng.next_u64() % n
}

/// A random JSON value: scalars, long strings, deep nesting (up to depth 200), DSL-like objects
/// (cost, selector, ability and ref shapes).
fn random_value(rng: &mut SplitMix64, depth: u32) -> Value {
    let pick = if depth == 0 {
        below(rng, 6)
    } else {
        below(rng, 11)
    };
    match pick {
        0 => Value::Null,
        1 => Value::Bool(below(rng, 2) == 0),
        2 => json!(rng.next_u64() >> below(rng, 64)),
        3 => json!(-i64::try_from(below(rng, 1 << 40)).unwrap_or(0)),
        4 => json!(2.5),
        5 => {
            let pool = ["SELF", "PAY_MANA", "{2}", "ACTIVATED", "", "\u{fdd0}", "x"];
            let s = pool[usize::try_from(below(rng, 7)).unwrap_or(0)];
            if below(rng, 8) == 0 {
                Value::String(s.repeat(5000))
            } else {
                Value::String(s.to_owned())
            }
        }
        6 => {
            let mut v = random_value(rng, 0);
            for _ in 0..below(rng, 201) {
                v = if below(rng, 2) == 0 {
                    json!([v])
                } else {
                    json!({"op": "NOT", "condition": v})
                };
            }
            v
        }
        7 => {
            let len = if below(rng, 10) == 0 {
                2000
            } else {
                below(rng, 4)
            };
            Value::Array((0..len).map(|_| random_value(rng, 0)).collect())
        }
        8 => {
            let mut v = match below(rng, 4) {
                0 => cost(),
                1 => quality(),
                2 => activated_ability(),
                _ => json!({"ref": "SELF"}),
            };
            if let Value::Object(m) = &mut v
                && below(rng, 2) == 0
            {
                m.insert("extra".to_owned(), random_value(rng, depth - 1));
            }
            v
        }
        _ => {
            let keys = [
                "kind", "cost", "pred", "op", "mana", "ref", "count", "effect",
            ];
            let mut m = serde_json::Map::new();
            for _ in 0..below(rng, 4) {
                let k = keys[usize::try_from(below(rng, 8)).unwrap_or(0)];
                m.insert(k.to_owned(), random_value(rng, depth - 1));
            }
            Value::Object(m)
        }
    }
}

/// REQ-DSL-014; R3, R12: random JSON (seeded, no wall clock) as every param of every macro
/// never panics; every result is deterministic (expanding twice gives the same result) and
/// every `Ok` round-trips canonically; every `Err` is a param error of that keyword.
#[test]
fn req_dsl_014_ext_a_hostile_params_never_panic() {
    let r = reg();
    let mut oks = 0_u32;
    let mut errs = 0_u32;
    for seed in [0x5EED_00A1_u64, 0x0702_0024, 0x0702_0063] {
        let mut rng = SplitMix64::new(seed);
        for round in 0..30 {
            for id in EXT_A_IDS {
                let m = r.get(id).expect("macro");
                // Every param random, then each param random with the others valid.
                let mut all = serde_json::Map::new();
                for p in m.params {
                    all.insert(p.name.to_owned(), random_value(&mut rng, 4));
                }
                let mut cases = vec![Value::Object(all)];
                for p in m.params {
                    let mut one = valid(id);
                    one[p.name] = random_value(&mut rng, 4);
                    cases.push(one);
                }
                for params in cases {
                    let k = kw(CARD, id, params);
                    let first = r.expand(&k);
                    match &first {
                        Ok(e) => {
                            oks += 1;
                            round_trip(e);
                        }
                        Err(
                            KeywordError::BadParam { keyword, .. }
                            | KeywordError::MissingParam { keyword, .. }
                            | KeywordError::UnknownParam { keyword, .. },
                        ) => {
                            errs += 1;
                            assert_eq!(keyword, id, "round {round}");
                        }
                        Err(other) => panic!("{id} round {round}: {other:?}"),
                    }
                    assert_eq!(r.expand(&k), first, "{id} round {round}");
                }
            }
        }
    }
    assert!(oks > 0 && errs > 0, "oks {oks}, errs {errs}");
}
