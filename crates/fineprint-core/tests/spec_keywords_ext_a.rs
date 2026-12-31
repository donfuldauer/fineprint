// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests of keyword family R1 (`ext_a`, REQ-DSL-014, REQ-DOC-001; SRS 14.7): the classic
//! cost, counter and upkeep keywords CR 702.24 to 702.63. CUMULATIVE_UPKEEP (CR 702.24),
//! PHASING (702.26), CYCLING (702.29), ECHO (702.30), FADING (702.32), MORPH (702.37), AMPLIFY
//! (702.38), SUNBURST (702.44), SOULSHIFT (702.46), SPLICE (702.47), OFFERING (702.48), NINJUTSU
//! (702.49), EPIC (702.50), DREDGE (702.52), TRANSMUTE (702.53), BLOODTHIRST (702.54), HAUNT
//! (702.55), REPLICATE (702.56), FORECAST (702.57), GRAFT (702.58), RECOVER (702.59), RIPPLE
//! (702.60), SPLIT_SECOND (702.61), SUSPEND (702.62) and VANISHING (702.63).
//!
//! Covered: registration (EXT_A_IDS, DuplicateMacro, ascending ids), metadata (cr_ref, cr_rules
//! present in the CR text, vocab name), parameters (declared names and required flags,
//! MissingParam, UnknownParam, BadParam for wrong shapes, the `n` range 1..=2^53-1), the ability
//! kinds each expansion must contain, generated ability ids (`<instance id>.k<N>`), multiplicity
//! (CR 113.2c; redundant only for CR 702.26p and 702.61c), determinism, seeded hostile-params
//! robustness (R12) and one CR-derived semantic check per keyword.
//!
//! Black-box: written from the #76 FP-074 R1 Independent Tester brief (its interface table and
//! the verbatim CR 2026-11-06 text quoted for it) only; nothing here reads the implementation.
//! Synthetic ability ids (`test.card.*`) and bare selectors only (R5). No `.pzl` scenario: no
//! engine consumer of these macros exists yet (brief, "SCOPE RULES").

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use fineprint_base::prng::SplitMix64;
use fineprint_core::keywords::{
    EXT_A_IDS, Expansion, KeywordError, KeywordRegistry, Multiplicity, ParamKind, register_ext_a,
};
use fineprint_dsl::ability::{AbilityAST, AbilityBase, CostAST, KeywordInstanceAST};
use fineprint_dsl::expr::ObjectSelectorAST;
use serde_json::{Map, Value, json};

// ---------------------------------------------------------------------------------------------
// The interface table of the brief
// ---------------------------------------------------------------------------------------------

/// An ability kind the expansion must contain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum K {
    /// STATIC.
    S,
    /// TRIGGERED.
    T,
    /// ACTIVATED.
    A,
    /// REPLACEMENT.
    R,
    /// SPELL.
    P,
}

/// One row of the interface table.
struct Row {
    id: &'static str,
    /// The heading rule "(702.N)".
    cr_ref: &'static str,
    /// `(name, required)`.
    params: &'static [(&'static str, bool)],
    /// Kinds the expansion must contain.
    kinds: &'static [K],
    redundant: bool,
}

/// The interface table of the brief, ascending by id.
const TABLE: [Row; 25] = [
    // CR 702.38a-b: Amplify N; each instance works separately.
    Row {
        id: "AMPLIFY",
        cr_ref: "702.38",
        params: &[("n", true)],
        kinds: &[K::R],
        redundant: false,
    },
    // CR 702.54a-c: Bloodthirst N; each applies separately.
    Row {
        id: "BLOODTHIRST",
        cr_ref: "702.54",
        params: &[("n", true)],
        kinds: &[K::R],
        redundant: false,
    },
    // CR 702.24a-b: Cumulative upkeep [cost]; each triggers separately.
    Row {
        id: "CUMULATIVE_UPKEEP",
        cr_ref: "702.24",
        params: &[("cost", true)],
        kinds: &[K::T],
        redundant: false,
    },
    // CR 702.29a, 702.29e: Cycling [cost], typecycling's optional quality.
    Row {
        id: "CYCLING",
        cr_ref: "702.29",
        params: &[("cost", true), ("quality", false)],
        kinds: &[K::A],
        redundant: false,
    },
    // CR 702.52a: Dredge N.
    Row {
        id: "DREDGE",
        cr_ref: "702.52",
        params: &[("n", true)],
        kinds: &[K::R],
        redundant: false,
    },
    // CR 702.30a: Echo [cost].
    Row {
        id: "ECHO",
        cr_ref: "702.30",
        params: &[("cost", true)],
        kinds: &[K::T],
        redundant: false,
    },
    // CR 702.50a: Epic, two spell abilities.
    Row {
        id: "EPIC",
        cr_ref: "702.50",
        params: &[],
        kinds: &[K::P],
        redundant: false,
    },
    // CR 702.32a: Fading N, enters with fade counters plus an upkeep trigger.
    Row {
        id: "FADING",
        cr_ref: "702.32",
        params: &[("n", true)],
        kinds: &[K::R, K::T],
        redundant: false,
    },
    // CR 702.57a: Forecast — [Activated ability].
    Row {
        id: "FORECAST",
        cr_ref: "702.57",
        params: &[("ability", true)],
        kinds: &[K::A],
        redundant: false,
    },
    // CR 702.58a-b: Graft N, static enters-with plus a trigger; each works separately.
    Row {
        id: "GRAFT",
        cr_ref: "702.58",
        params: &[("n", true)],
        kinds: &[K::R, K::T],
        redundant: false,
    },
    // CR 702.55a: Haunt.
    Row {
        id: "HAUNT",
        cr_ref: "702.55",
        params: &[],
        kinds: &[K::T],
        redundant: false,
    },
    // CR 702.37a-b: Morph [cost], megamorph flag.
    Row {
        id: "MORPH",
        cr_ref: "702.37",
        params: &[("cost", true), ("megamorph", false)],
        kinds: &[K::S],
        redundant: false,
    },
    // CR 702.49a, 702.49d: Ninjutsu [cost] and its leader variant (CR-073).
    Row {
        id: "NINJUTSU",
        cr_ref: "702.49",
        params: &[("cost", true), ("leader", false)],
        kinds: &[K::A],
        redundant: false,
    },
    // CR 702.48a: [Quality] offering.
    Row {
        id: "OFFERING",
        cr_ref: "702.48",
        params: &[("quality", true)],
        kinds: &[K::S],
        redundant: false,
    },
    // CR 702.26a, 702.26p: Phasing; multiple instances are redundant.
    Row {
        id: "PHASING",
        cr_ref: "702.26",
        params: &[],
        kinds: &[K::S],
        redundant: true,
    },
    // CR 702.59a: Recover [cost].
    Row {
        id: "RECOVER",
        cr_ref: "702.59",
        params: &[("cost", true)],
        kinds: &[K::T],
        redundant: false,
    },
    // CR 702.56a-b: Replicate [cost], static plus trigger; each paid separately.
    Row {
        id: "REPLICATE",
        cr_ref: "702.56",
        params: &[("cost", true)],
        kinds: &[K::S, K::T],
        redundant: false,
    },
    // CR 702.60a-b: Ripple N; each triggers separately.
    Row {
        id: "RIPPLE",
        cr_ref: "702.60",
        params: &[("n", true)],
        kinds: &[K::T],
        redundant: false,
    },
    // CR 702.46a-b: Soulshift N; each triggers separately.
    Row {
        id: "SOULSHIFT",
        cr_ref: "702.46",
        params: &[("n", true)],
        kinds: &[K::T],
        redundant: false,
    },
    // CR 702.47a: Splice onto [quality] [cost].
    Row {
        id: "SPLICE",
        cr_ref: "702.47",
        params: &[("quality", true), ("cost", true)],
        kinds: &[K::S],
        redundant: false,
    },
    // CR 702.61a, 702.61c: Split second; multiple instances are redundant.
    Row {
        id: "SPLIT_SECOND",
        cr_ref: "702.61",
        params: &[],
        kinds: &[K::S],
        redundant: true,
    },
    // CR 702.44a, 702.44d: Sunburst; each works separately.
    Row {
        id: "SUNBURST",
        cr_ref: "702.44",
        params: &[],
        kinds: &[K::R],
        redundant: false,
    },
    // CR 702.62a: Suspend N—[cost], one static and two triggered abilities.
    Row {
        id: "SUSPEND",
        cr_ref: "702.62",
        params: &[("n", true), ("cost", true), ("counterCountFromX", false)],
        kinds: &[K::S, K::T],
        redundant: false,
    },
    // CR 702.53a: Transmute [cost].
    Row {
        id: "TRANSMUTE",
        cr_ref: "702.53",
        params: &[("cost", true)],
        kinds: &[K::A],
        redundant: false,
    },
    // CR 702.63a-c: Vanishing N, or without a number (702.63b); each works separately.
    Row {
        id: "VANISHING",
        cr_ref: "702.63",
        params: &[("n", false)],
        kinds: &[K::R, K::T],
        redundant: false,
    },
];

fn row(id: &str) -> &'static Row {
    TABLE
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("{id} is not in the table"))
}

// ---------------------------------------------------------------------------------------------
// Fixtures (synthetic, R5)
// ---------------------------------------------------------------------------------------------

/// The synthetic instance ability id of the brief.
const AID: &str = "test.card.a0";

/// The registry under test: only this family (brief, "PUBLIC API UNDER TEST").
fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::new();
    register_ext_a(&mut r).expect("register_ext_a on an empty registry");
    r
}

/// A cost: `{2}`.
fn cost_a() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{2}"})
}

/// A second cost: pay 3 life.
fn cost_b() -> Value {
    json!({"cost": "PAY_LIFE", "amount": {"LITERAL": 3}})
}

/// A quality: artifact.
fn quality_a() -> Value {
    json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}})
}

/// A second quality: black.
fn quality_b() -> Value {
    json!({"pred": "HAS_COLOR", "value": {"name": "black"}})
}

/// An ACTIVATED ability for FORECAST (synthetic id, cost `{1}`).
fn activated_a() -> Value {
    json!({"abilityId": "test.card.fc0", "kind": "ACTIVATED",
        "cost": [{"cost": "PAY_MANA", "mana": "{1}"}], "effect": [{"op": "POPULATE"}]})
}

/// A second ACTIVATED ability (cost: pay 3 life).
fn activated_b() -> Value {
    json!({"abilityId": "test.card.fc1", "kind": "ACTIVATED",
        "cost": [{"cost": "PAY_LIFE", "amount": {"LITERAL": 3}}], "effect": [{"op": "POPULATE"}]})
}

/// A SPELL ability: decodable, but not an ACTIVATED one.
fn spell_ability() -> Value {
    json!({"abilityId": "test.card.sp0", "kind": "SPELL", "effect": [{"op": "POPULATE"}]})
}

/// The canonical JSON of a cost value (decoded then re-encoded by the DSL).
fn canon_cost(v: &Value) -> Value {
    let c: CostAST = serde_json::from_value(v.clone()).expect("fixture cost decodes");
    serde_json::to_value(c).expect("cost encodes")
}

/// The canonical JSON of a quality value.
fn canon_quality(v: &Value) -> Value {
    let q: ObjectSelectorAST = serde_json::from_value(v.clone()).expect("fixture quality decodes");
    serde_json::to_value(q).expect("quality encodes")
}

/// A valid value for parameter `name` (variant 0 or 1).
fn valid_value(name: &str, variant: u8) -> Value {
    match (name, variant) {
        ("cost", 0) => cost_a(),
        ("cost", _) => cost_b(),
        // The ordinary fixtures pay fixed prices.
        ("counterCountFromX", _) => json!(false),
        ("n", 0) => json!(2),
        ("n", _) => json!(5),
        ("quality", 0) => quality_a(),
        ("quality", _) => quality_b(),
        ("megamorph" | "leader", 0) => json!(true),
        ("megamorph" | "leader", _) => json!(false),
        ("ability", 0) => activated_a(),
        ("ability", _) => activated_b(),
        _ => panic!("no fixture for parameter {name}"),
    }
}

/// Wrong-shaped values for parameter `name` (brief: "a string for a count, a number for a cost,
/// etc.").
fn wrong_values(param: &str) -> Vec<Value> {
    match param {
        "n" => vec![
            json!("2"),
            json!(-1),
            json!(1.5),
            Value::Null,
            json!([2]),
            json!({"LITERAL": 2}),
            json!(true),
        ],
        "cost" => vec![
            json!(3),
            json!("{2}"),
            Value::Null,
            json!(true),
            json!([cost_a()]),
            json!({"cost": "TEST_NOT_A_COST"}),
        ],
        "quality" => vec![json!(3), json!("IS_CREATURE"), Value::Null, json!(true)],
        "leader" | "counterCountFromX" => vec![
            json!("false"),
            json!("true"),
            json!(0),
            json!(1),
            Value::Null,
            json!({}),
            json!([true]),
        ],
        "megamorph" => vec![json!("true"), json!(1), Value::Null, json!({})],
        "ability" => vec![
            json!(3),
            json!("ACTIVATED"),
            Value::Null,
            json!({"kind": "ACTIVATED"}),
            spell_ability(),
        ],
        _ => panic!("no wrong values for parameter {param}"),
    }
}

/// The params map of `pairs`.
fn pmap(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

/// A keyword instance (the pattern of spec_keywords_support.rs `inst`).
fn inst(aid: &str, keyword: &str, params: Option<BTreeMap<String, Value>>) -> KeywordInstanceAST {
    let mut k = KeywordInstanceAST::new(AbilityBase::new(aid), keyword);
    k.params = params;
    k
}

/// Params with every required parameter of `id` (variant values), or `None` when none.
fn required_params(id: &str, variant: u8) -> Option<BTreeMap<String, Value>> {
    let m: BTreeMap<String, Value> = row(id)
        .params
        .iter()
        .filter(|(_, req)| *req)
        .map(|(n, _)| ((*n).to_owned(), valid_value(n, variant)))
        .collect();
    if m.is_empty() { None } else { Some(m) }
}

/// Params with every declared parameter of `id`.
fn all_params(id: &str, variant: u8) -> Option<BTreeMap<String, Value>> {
    let m: BTreeMap<String, Value> = row(id)
        .params
        .iter()
        .map(|(n, _)| ((*n).to_owned(), valid_value(n, variant)))
        .collect();
    if m.is_empty() { None } else { Some(m) }
}

/// Expands; panics with the error.
fn expand_ok(k: &KeywordInstanceAST) -> Expansion {
    reg()
        .expand(k)
        .unwrap_or_else(|e| panic!("{} {:?} should expand: {e:?}", k.keyword, k.params))
}

/// Expands `id` with its required params (variant 0) at [`AID`].
fn expand_req(id: &str) -> Expansion {
    expand_ok(&inst(AID, id, required_params(id, 0)))
}

/// Expands `id` with `params` at [`AID`].
fn expand_with(id: &str, pairs: &[(&str, Value)]) -> Expansion {
    expand_ok(&inst(AID, id, Some(pmap(pairs))))
}

/// The JSON of an expansion's abilities.
fn ej(e: &Expansion) -> Value {
    serde_json::to_value(&e.abilities).expect("abilities serialize")
}

fn kind_of(a: &AbilityAST) -> Option<K> {
    match a {
        AbilityAST::Static(_) => Some(K::S),
        AbilityAST::Triggered(_) => Some(K::T),
        AbilityAST::Activated(_) => Some(K::A),
        AbilityAST::Replacement(_) => Some(K::R),
        AbilityAST::Spell(_) => Some(K::P),
        AbilityAST::Keyword(_) => None,
    }
}

fn kinds(e: &Expansion) -> Vec<K> {
    e.abilities.iter().filter_map(kind_of).collect()
}

fn has_value(v: &Value, needle: &Value) -> bool {
    if v == needle {
        return true;
    }
    match v {
        Value::Object(m) => m.values().any(|x| has_value(x, needle)),
        Value::Array(a) => a.iter().any(|x| has_value(x, needle)),
        _ => false,
    }
}

fn has_number(v: &Value, n: u64) -> bool {
    match v {
        Value::Number(x) => x.as_u64() == Some(n),
        Value::Object(m) => m.values().any(|x| has_number(x, n)),
        Value::Array(a) => a.iter().any(|x| has_number(x, n)),
        _ => false,
    }
}

/// Whether `v` contains a JSON string equal to `s`, ignoring ASCII case.
fn has_string_ci(v: &Value, s: &str) -> bool {
    match v {
        Value::String(x) => x.eq_ignore_ascii_case(s),
        Value::Object(m) => m.values().any(|x| has_string_ci(x, s)),
        Value::Array(a) => a.iter().any(|x| has_string_ci(x, s)),
        _ => false,
    }
}

/// Asserts `e` contains every table kind of `id`, is non-empty, and every generated ability id
/// is `"<aid>.k<N>"`, N from 0 in order.
fn assert_shape(k: &KeywordInstanceAST, e: &Expansion) {
    let id = k.keyword.as_str();
    let aid = k.base.ability_id.as_str();
    assert!(!e.abilities.is_empty(), "{id}: empty expansion");
    let got = kinds(e);
    for kind in table_kinds(k) {
        assert!(
            got.contains(kind),
            "{id}: expansion lacks {kind:?}; has {got:?}"
        );
    }
    for (i, a) in e.abilities.iter().enumerate() {
        assert_eq!(
            a.base().ability_id,
            format!("{aid}.k{i}"),
            "{id}: ability id of generated ability {i}"
        );
    }
}

/// The kinds the expansion of instance `k` must contain: the table's kinds, except VANISHING
/// without `n`, which is TRIGGERED only (CR 702.63b: "Vanishing without a number means" only the
/// two triggered abilities).
fn table_kinds(k: &KeywordInstanceAST) -> &'static [K] {
    let has_n = k.params.as_ref().is_some_and(|p| p.contains_key("n"));
    if k.keyword == "VANISHING" && !has_n {
        &[K::T]
    } else {
        row(&k.keyword).kinds
    }
}

fn assert_bad(id: &str, param: &str, r: Result<Expansion, KeywordError>, what: &str) {
    match r {
        Err(KeywordError::BadParam {
            keyword, param: p, ..
        }) => {
            assert_eq!(keyword, id, "{id}: {what}: keyword of BadParam");
            assert_eq!(p, param, "{id}: {what}: param of BadParam");
        }
        other => panic!("{id}: {what}: expected BadParam({param}), got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Repository data: the CR text and the vocabulary
// ---------------------------------------------------------------------------------------------

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every rule number of cr-cache/rules.txt (heading "702.24." as "702.24", sub-rules as is), or
/// `None` when the git-ignored cache is absent. With `FINEPRINT_REQUIRE_CR_CACHE=1` (the `cr`
/// workflow's convention) a missing cache is a failure.
fn cr_rule_numbers() -> Option<BTreeSet<String>> {
    let path = repo_root().join("cr-cache/rules.txt");
    let Ok(text) = std::fs::read_to_string(&path) else {
        let msg = format!(
            "cr-cache/rules.txt is missing at {}: run `cargo xtask cr fetch`",
            path.display()
        );
        assert!(
            std::env::var("FINEPRINT_REQUIRE_CR_CACHE").as_deref() != Ok("1"),
            "{msg}"
        );
        eprintln!("{msg} (rule-existence check skipped)");
        return None;
    };
    Some(
        text.lines()
            .filter_map(|l| l.split_whitespace().next())
            .filter(|t| t.starts_with(|c: char| c.is_ascii_digit()))
            .map(|t| t.trim_end_matches('.').to_owned())
            .collect(),
    )
}

/// `keywordAbilities` of crates/fineprint-dsl/data/vocab.json: id -> name.
fn vocab_names() -> BTreeMap<String, String> {
    let path = repo_root().join("crates/fineprint-dsl/data/vocab.json");
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let v: Value = serde_json::from_str(&text).expect("vocab.json is JSON");
    v.get("keywordAbilities")
        .and_then(Value::as_array)
        .expect("vocab.json keywordAbilities")
        .iter()
        .filter_map(|k| {
            Some((
                k.get("id")?.as_str()?.to_owned(),
                k.get("name")?.as_str()?.to_owned(),
            ))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Fixture sanity: the values this file calls valid decode with the DSL's own decoders, and the
// wrong ones do not (so a failure below points at the macro, not at a fixture)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014 (CR 702.24a, 702.47a, 702.57a): the cost, quality and ability fixtures are valid
/// DSL values; the wrong-shaped cost, quality and ability values are refused by the DSL decoders.
#[test]
fn req_dsl_014_ext_a_fixtures_cycling_splice_forecast_decode() {
    for v in [cost_a(), cost_b()] {
        assert!(serde_json::from_value::<CostAST>(v.clone()).is_ok(), "{v}");
    }
    for v in [quality_a(), quality_b()] {
        assert!(
            serde_json::from_value::<ObjectSelectorAST>(v.clone()).is_ok(),
            "{v}"
        );
    }
    for v in [activated_a(), activated_b(), spell_ability()] {
        assert!(
            serde_json::from_value::<AbilityAST>(v.clone()).is_ok(),
            "{v}"
        );
    }
    for v in wrong_values("cost") {
        assert!(serde_json::from_value::<CostAST>(v.clone()).is_err(), "{v}");
    }
    // Every wrong `ability` value but the SPELL ability (decodable, wrong kind) is undecodable.
    for v in wrong_values("ability")
        .into_iter()
        .filter(|v| *v != spell_ability())
    {
        assert!(
            serde_json::from_value::<AbilityAST>(v.clone()).is_err(),
            "{v}"
        );
    }
    for v in wrong_values("quality") {
        assert!(
            serde_json::from_value::<ObjectSelectorAST>(v.clone()).is_err(),
            "{v}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 1. Registration
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014 (CR 702.24 to 702.63): every table id is registered; EXT_A_IDS is exactly the
/// table's ids, ascending, without duplicates; `ids()` is ascending.
#[test]
fn req_dsl_014_ext_a_all_keywords_registered() {
    let want: Vec<&str> = TABLE.iter().map(|r| r.id).collect();
    let mut sorted = want.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(want, sorted, "the test table itself is ascending");
    assert_eq!(EXT_A_IDS, want.as_slice(), "EXT_A_IDS equals the table");
    let r = reg();
    for id in &want {
        assert!(r.get(id).is_some(), "{id} registered");
    }
    let ids = r.ids();
    assert_eq!(ids, want, "register_ext_a registers exactly the table");
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "ids() ascending");
    let iter_ids: Vec<&str> = r.iter().map(|m| m.id).collect();
    assert_eq!(iter_ids, want, "iter() ascending");
}

/// REQ-DSL-014: registering the family a second time is DuplicateMacro.
#[test]
fn req_dsl_014_ext_a_all_keywords_duplicate_registration() {
    let mut r = reg();
    match register_ext_a(&mut r) {
        Err(KeywordError::DuplicateMacro(id)) => {
            assert!(EXT_A_IDS.contains(&id.as_str()), "{id} is a family id");
        }
        other => panic!("second register_ext_a: expected DuplicateMacro, got {other:?}"),
    }
    assert_eq!(r.ids().len(), TABLE.len(), "no macro lost or duplicated");
}

/// REQ-DSL-014: a keyword outside the family is UnknownKeyword in the family-only registry.
#[test]
fn req_dsl_014_ext_a_unknown_keyword_flying_and_invented() {
    let r = reg();
    for id in ["FLYING", "TEST_NOT_A_KEYWORD", "", "cycling"] {
        assert_eq!(
            r.expand(&inst(AID, id, None)),
            Err(KeywordError::UnknownKeyword(id.to_owned())),
            "{id:?}"
        );
        assert_eq!(
            r.expand_all(&[inst(AID, id, None)]),
            Err(KeywordError::UnknownKeyword(id.to_owned())),
            "{id:?} via expand_all"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 5. Determinism and robustness (family-wide fuzz)
// ---------------------------------------------------------------------------------------------

/// Fixed seeds (R3, R7: no clock).
const SEEDS: [u64; 4] = [0x7601, 0x7602, 0xa11c_0076, 0x0076_f00d];

struct Gen(SplitMix64);

impl Gen {
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.0.next_u64() % n }
    }

    fn key(&mut self) -> String {
        const KEYS: [&str; 9] = [
            "cost",
            "mana",
            "n",
            "quality",
            "pred",
            "kind",
            "abilityId",
            "LITERAL",
            "value",
        ];
        KEYS[self.below(KEYS.len() as u64) as usize].to_owned()
    }

    /// A random hostile JSON value; `depth` bounds the nesting (at most 64).
    fn json(&mut self, depth: u32) -> Value {
        let top = if depth == 0 { 11 } else { 15 };
        match self.below(top) {
            0 => Value::Null,
            1 => Value::Bool(self.below(2) == 0),
            2 => Value::from(self.below(2000) as i64 - 1000),
            3 => Value::from(u64::MAX - self.below(3)),
            4 => Value::from(i64::MIN + self.below(3) as i64),
            5 => Value::from((1u64 << 53) - 1 + self.below(3)),
            6 => serde_json::from_str(["1.5", "1e308", "-0.0", "2.0"][self.below(4) as usize])
                .expect("float literal"),
            7 => Value::String(
                [
                    "",
                    "{2}",
                    "IS_CREATURE",
                    "ACTIVATED",
                    "PAY_MANA",
                    "\u{0}",
                    "n",
                ][self.below(7) as usize]
                    .to_owned(),
            ),
            8 => [cost_a(), quality_a(), activated_a(), spell_ability()][self.below(4) as usize]
                .clone(),
            9 => json!({"cost": "PAY_MANA", "mana": self.below(5)}),
            10 => Value::Object(Map::new()),
            11 => Value::Array((0..self.below(4)).map(|_| self.json(depth - 1)).collect()),
            12 => {
                // A straight chain to the full depth.
                let mut v = self.json(0);
                for i in 0..depth {
                    v = if i % 2 == 0 {
                        Value::Array(vec![v])
                    } else {
                        let mut m = Map::new();
                        m.insert("a".to_owned(), v);
                        Value::Object(m)
                    };
                }
                v
            }
            _ => {
                let mut m = Map::new();
                for _ in 0..self.below(4) {
                    let k = self.key();
                    let v = self.json(depth.min(4) - 1);
                    m.insert(k, v);
                }
                Value::Object(m)
            }
        }
    }
}

/// REQ-DSL-014 (R12, R3): random hostile JSON as every param of every macro (one at a time with
/// the others valid, then all at once) never panics; a refusal is BadParam naming a declared
/// parameter of that keyword; an accepted value expands deterministically.
#[test]
fn req_dsl_014_ext_a_all_keywords_hostile_params_never_panic() {
    let r = reg();
    for seed in SEEDS {
        let mut g = Gen(SplitMix64::new(seed));
        for _ in 0..12 {
            for row in &TABLE {
                let declared: Vec<&str> = row.params.iter().map(|(n, _)| *n).collect();
                let mut cases: Vec<BTreeMap<String, Value>> = Vec::new();
                for name in &declared {
                    let mut m = all_params(row.id, 0).unwrap_or_default();
                    let depth = g.below(65) as u32;
                    m.insert((*name).to_owned(), g.json(depth));
                    cases.push(m);
                }
                if !declared.is_empty() {
                    let m = declared
                        .iter()
                        .map(|n| {
                            let depth = g.below(65) as u32;
                            ((*n).to_owned(), g.json(depth))
                        })
                        .collect();
                    cases.push(m);
                }
                for m in cases {
                    let k = inst(AID, row.id, Some(m));
                    match r.expand(&k) {
                        Ok(e) => {
                            assert_eq!(r.expand(&k), Ok(e.clone()), "{} deterministic", row.id);
                            assert_shape(&k, &e);
                        }
                        Err(KeywordError::BadParam { keyword, param, .. }) => {
                            assert_eq!(keyword, row.id);
                            assert!(
                                declared.contains(&param.as_str()),
                                "{}: BadParam names undeclared {param}",
                                row.id
                            );
                        }
                        Err(other) => panic!("{}: unexpected {other:?} for {:?}", row.id, k),
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Per-keyword checks 2 to 5 (generated per row; module names start with req_dsl_014_<keyword>)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014, REQ-DOC-001: metadata of `id` (requirement 2).
fn check_metadata(id: &str) {
    let r = reg();
    let m = r.get(id).unwrap_or_else(|| panic!("{id} registered"));
    let t = row(id);
    assert_eq!(m.id, id, "{id}: id");
    assert_eq!(m.cr_ref, t.cr_ref, "{id}: cr_ref");
    assert!(!m.cr_rules.is_empty(), "{id}: cr_rules non-empty");
    for rule in m.cr_rules {
        let rest = rule
            .strip_prefix(t.cr_ref)
            .unwrap_or_else(|| panic!("{id}: cr_rules entry {rule} does not start with cr_ref"));
        assert!(
            rest.chars().all(|c| c.is_ascii_lowercase()),
            "{id}: cr_rules entry {rule} is not {} or one of its sub-rules",
            t.cr_ref
        );
    }
    if let Some(numbers) = cr_rule_numbers() {
        assert!(numbers.contains(m.cr_ref), "{id}: {} in the CR", m.cr_ref);
        for rule in m.cr_rules {
            assert!(numbers.contains(*rule), "{id}: {rule} exists in the CR");
        }
    }
    let names = vocab_names();
    assert_eq!(
        names.get(id).map(String::as_str),
        Some(m.name),
        "{id}: name equals the vocab name"
    );
}

/// REQ-DSL-014: parameters of `id` (requirement 3).
fn check_params(id: &str) {
    let r = reg();
    let m = r.get(id).unwrap_or_else(|| panic!("{id} registered"));
    let t = row(id);
    let got: BTreeSet<(&str, bool)> = m.params.iter().map(|p| (p.name, p.required)).collect();
    let mut want: BTreeSet<(&str, bool)> = t.params.iter().copied().collect();
    if id == "SUSPEND" {
        // Excludes the others, so it isn't one of the parameters that the table combines.
        want.insert(("countersOnly", false));
    }
    assert_eq!(got, want, "{id}: declared params and required flags");
    assert_eq!(m.params.len(), want.len(), "{id}: no duplicate param");
    // The parameter name convention of the brief fixes these kinds.
    for p in m.params {
        let param = p.name;
        let want_kind = match param {
            "n" => Some(ParamKind::Count),
            "cost" => Some(ParamKind::Cost),
            "megamorph" | "leader" | "counterCountFromX" | "countersOnly" => Some(ParamKind::Flag),
            _ => None,
        };
        if let Some(k) = want_kind {
            assert_eq!(p.kind, k, "{id}: kind of {}", p.name);
        }
    }

    // Required params only, then every declared param: Ok, with the table kinds.
    for variant in [0, 1] {
        for k in [
            inst(AID, id, required_params(id, variant)),
            inst(AID, id, all_params(id, variant)),
        ] {
            let e = expand_ok(&k);
            assert_shape(&k, &e);
        }
    }
    // Absent and empty params are the same for a keyword without required params.
    if t.params.iter().all(|(_, req)| !req) {
        assert_eq!(
            r.expand(&inst(AID, id, None)),
            r.expand(&inst(AID, id, Some(BTreeMap::new()))),
            "{id}: absent = empty params"
        );
    }

    // Omitting each required param in turn: MissingParam naming it.
    for (name, _) in t.params.iter().filter(|(_, req)| *req) {
        let mut ps = all_params(id, 0).unwrap_or_default();
        ps.remove(*name);
        let params = if ps.is_empty() { None } else { Some(ps) };
        assert_eq!(
            r.expand(&inst(AID, id, params)),
            Err(KeywordError::MissingParam {
                keyword: id.to_owned(),
                param: (*name).to_owned(),
            }),
            "{id}: missing {name}"
        );
    }

    // An undeclared param: UnknownParam.
    for extra in ["test_extra", "N", "costs"] {
        let mut ps = all_params(id, 0).unwrap_or_default();
        ps.insert(extra.to_owned(), json!(1));
        assert_eq!(
            r.expand(&inst(AID, id, Some(ps))),
            Err(KeywordError::UnknownParam {
                keyword: id.to_owned(),
                param: extra.to_owned(),
            }),
            "{id}: undeclared {extra}"
        );
    }

    // A wrong-typed value for each declared param: BadParam naming it.
    for (name, _) in t.params {
        for bad in wrong_values(name) {
            let mut ps = all_params(id, 0).unwrap_or_default();
            ps.insert((*name).to_owned(), bad.clone());
            assert_bad(
                id,
                name,
                r.expand(&inst(AID, id, Some(ps))),
                &format!("{name} = {bad}"),
            );
        }
    }

    // `n`: 0 and 2^53 refused, 1 and 2^53-1 accepted (brief convention, as `count_n`).
    if t.params.iter().any(|(n, _)| *n == "n") {
        for bad in [0u64, 1u64 << 53, u64::MAX] {
            let mut ps = all_params(id, 0).unwrap_or_default();
            ps.insert("n".to_owned(), json!(bad));
            assert_bad(
                id,
                "n",
                r.expand(&inst(AID, id, Some(ps))),
                &format!("n = {bad}"),
            );
        }
        for good in [1u64, (1u64 << 53) - 1] {
            let mut ps = all_params(id, 0).unwrap_or_default();
            ps.insert("n".to_owned(), json!(good));
            let k = inst(AID, id, Some(ps));
            let e = r
                .expand(&k)
                .unwrap_or_else(|e| panic!("{id}: n = {good} accepted: {e:?}"));
            assert_shape(&k, &e);
        }
    }
}

/// REQ-DSL-014 (CR 113.2c; CR 702.26p, 702.61c for the redundant ones): multiplicity of `id`
/// (requirement 4).
fn check_multiplicity(id: &str) {
    let r = reg();
    let m = r.get(id).unwrap_or_else(|| panic!("{id} registered"));
    let t = row(id);
    let want = if t.redundant {
        Multiplicity::Redundant
    } else {
        Multiplicity::Independent
    };
    assert_eq!(m.multiplicity, want, "{id}: multiplicity");

    let one_a = expand_ok(&inst("test.card.a0", id, required_params(id, 0)));
    let one_b = expand_ok(&inst("test.card.a1", id, required_params(id, 0)));
    if t.redundant {
        // Two identical instances: the same abilities as one.
        let same = inst("test.card.a0", id, required_params(id, 0));
        let both = r.expand_all(&[same.clone(), same]).expect("expand_all");
        assert_eq!(both, one_a, "{id}: redundant identical instances");
        // Same keyword and params, different instance ids: still redundant.
        let both = r
            .expand_all(&[
                inst("test.card.a0", id, required_params(id, 0)),
                inst("test.card.a1", id, required_params(id, 0)),
            ])
            .expect("expand_all");
        assert_eq!(
            both.abilities, one_a.abilities,
            "{id}: redundant, first kept"
        );
    } else {
        let both = r
            .expand_all(&[
                inst("test.card.a0", id, required_params(id, 0)),
                inst("test.card.a1", id, required_params(id, 0)),
            ])
            .expect("expand_all");
        let mut want_abilities = one_a.abilities.clone();
        want_abilities.extend(one_b.abilities.clone());
        assert_eq!(both.abilities, want_abilities, "{id}: both, in input order");
        let n0 = one_a.abilities.len();
        for (i, a) in both.abilities.iter().enumerate() {
            let want_id = if i < n0 {
                format!("test.card.a0.k{i}")
            } else {
                format!("test.card.a1.k{}", i - n0)
            };
            assert_eq!(a.base().ability_id, want_id, "{id}: id of ability {i}");
        }
    }
}

/// REQ-DSL-014 (R3): determinism of `id` (requirement 5).
fn check_determinism(id: &str) {
    for params in [required_params(id, 0), all_params(id, 1)] {
        let k = inst(AID, id, params);
        let a = reg().expand(&k);
        let b = reg().expand(&k);
        assert!(a.is_ok(), "{id}: expands: {a:?}");
        assert_eq!(a, b, "{id}: two expansions equal");
        let r = reg();
        assert_eq!(r.expand(&k), r.expand(&k), "{id}: same registry twice");
        assert_eq!(
            ej(a.as_ref().expect("ok")),
            ej(b.as_ref().expect("ok")),
            "{id}: same JSON"
        );
    }
}

macro_rules! per_keyword {
    ($($module:ident => $id:literal;)*) => {
        $(
            mod $module {
                /// REQ-DSL-014, REQ-DOC-001: metadata (CR heading of the table row).
                #[test]
                fn metadata() {
                    super::check_metadata($id);
                }
                /// REQ-DSL-014 (R12): parameters, required flags, Missing/Unknown/BadParam.
                #[test]
                fn params() {
                    super::check_params($id);
                }
                /// REQ-DSL-014 (CR 113.2c): multiplicity.
                #[test]
                fn multiplicity() {
                    super::check_multiplicity($id);
                }
                /// REQ-DSL-014 (R3): determinism.
                #[test]
                fn determinism() {
                    super::check_determinism($id);
                }
            }
        )*
    };
}

per_keyword! {
    req_dsl_014_amplify => "AMPLIFY";
    req_dsl_014_bloodthirst => "BLOODTHIRST";
    req_dsl_014_cumulative_upkeep => "CUMULATIVE_UPKEEP";
    req_dsl_014_cycling => "CYCLING";
    req_dsl_014_dredge => "DREDGE";
    req_dsl_014_echo => "ECHO";
    req_dsl_014_epic => "EPIC";
    req_dsl_014_fading => "FADING";
    req_dsl_014_forecast => "FORECAST";
    req_dsl_014_graft => "GRAFT";
    req_dsl_014_haunt => "HAUNT";
    req_dsl_014_morph => "MORPH";
    req_dsl_014_ninjutsu => "NINJUTSU";
    req_dsl_014_offering => "OFFERING";
    req_dsl_014_phasing => "PHASING";
    req_dsl_014_recover => "RECOVER";
    req_dsl_014_replicate => "REPLICATE";
    req_dsl_014_ripple => "RIPPLE";
    req_dsl_014_soulshift => "SOULSHIFT";
    req_dsl_014_splice => "SPLICE";
    req_dsl_014_split_second => "SPLIT_SECOND";
    req_dsl_014_sunburst => "SUNBURST";
    req_dsl_014_suspend => "SUSPEND";
    req_dsl_014_transmute => "TRANSMUTE";
    req_dsl_014_vanishing => "VANISHING";
}

// ---------------------------------------------------------------------------------------------
// 7. Per-keyword semantic checks (from the quoted CR text)
// ---------------------------------------------------------------------------------------------

/// A distinctive N for "N appears in the expansion".
const BIG_N: u64 = 7919;

/// Asserts the `cost` value appears (canonically) in the expansion JSON of `id` built with
/// `pairs`, and that a different cost gives a different expansion.
fn assert_carries_cost(id: &str, other: &[(&str, Value)]) {
    let mut a: Vec<(&str, Value)> = other.to_vec();
    a.push(("cost", cost_a()));
    let mut b: Vec<(&str, Value)> = other.to_vec();
    b.push(("cost", cost_b()));
    let ea = expand_with(id, &a);
    let eb = expand_with(id, &b);
    assert!(
        has_value(&ej(&ea), &canon_cost(&cost_a())),
        "{id}: expansion carries the cost {}: {}",
        cost_a(),
        ej(&ea)
    );
    assert!(
        has_value(&ej(&eb), &canon_cost(&cost_b())),
        "{id}: expansion carries the cost {}",
        cost_b()
    );
    assert_ne!(ea, eb, "{id}: different costs, different expansions");
}

/// Asserts N appears in the expansion JSON of `id` and that two N differ.
fn assert_carries_n(id: &str, other: &[(&str, Value)]) {
    let mut a: Vec<(&str, Value)> = other.to_vec();
    a.push(("n", json!(BIG_N)));
    let mut b: Vec<(&str, Value)> = other.to_vec();
    b.push(("n", json!(3)));
    let ea = expand_with(id, &a);
    let eb = expand_with(id, &b);
    assert!(
        has_number(&ej(&ea), BIG_N),
        "{id}: expansion carries N = {BIG_N}: {}",
        ej(&ea)
    );
    assert_ne!(ea, eb, "{id}: different N, different expansions");
}

/// Every generated ability of `e` is of kind `k`.
fn assert_only(id: &str, e: &Expansion, k: K) {
    assert!(
        kinds(e).iter().all(|x| *x == k) && e.abilities.iter().all(|a| kind_of(a).is_some()),
        "{id}: only {k:?} abilities, got {:?}",
        kinds(e)
    );
}

/// REQ-DSL-014 (CR 702.24a): cumulative upkeep is a triggered ability that pays [cost] per age
/// counter: TRIGGERED, carries the cost, mentions the age counter.
#[test]
fn req_dsl_014_cumulative_upkeep_semantics() {
    let id = "CUMULATIVE_UPKEEP";
    assert!(
        !expand_req(id).triggered().is_empty(),
        "{id}: a TRIGGERED ability"
    );
    assert_carries_cost(id, &[]);
    assert!(
        has_string_ci(&ej(&expand_req(id)), "age"),
        "{id}: the age counter (CR 702.24a)"
    );
}

/// REQ-DSL-014 (CR 702.26a, 702.26p): phasing is a static ability with no parameter: only
/// STATIC abilities; any parameter is UnknownParam.
#[test]
fn req_dsl_014_phasing_semantics() {
    let id = "PHASING";
    assert_only(id, &expand_req(id), K::S);
    assert_eq!(
        reg().expand(&inst(AID, id, Some(pmap(&[("n", json!(1))])))),
        Err(KeywordError::UnknownParam {
            keyword: id.to_owned(),
            param: "n".to_owned()
        })
    );
}

/// REQ-DSL-014 (CR 702.29a, 702.29e): cycling is an activated ability "[Cost], Discard this
/// card"; typecycling names a [type]: ACTIVATED with the cost; with a quality, the quality is
/// carried and the expansion differs from plain cycling.
#[test]
fn req_dsl_014_cycling_semantics() {
    let id = "CYCLING";
    assert!(!expand_req(id).activated().is_empty(), "{id}: ACTIVATED");
    assert_carries_cost(id, &[]);
    let typed = expand_with(id, &[("cost", cost_a()), ("quality", quality_a())]);
    assert!(
        has_value(&ej(&typed), &canon_quality(&quality_a())),
        "{id}: typecycling carries the quality: {}",
        ej(&typed)
    );
    assert_ne!(
        typed,
        expand_req(id),
        "{id}: typecycling differs from cycling"
    );
}

/// REQ-DSL-014 (CR 702.30a): echo is a triggered upkeep ability "sacrifice it unless you pay
/// [cost]": TRIGGERED, carries the cost.
#[test]
fn req_dsl_014_echo_semantics() {
    let id = "ECHO";
    assert!(!expand_req(id).triggered().is_empty(), "{id}: TRIGGERED");
    assert_carries_cost(id, &[]);
}

/// REQ-DSL-014 (CR 702.32a): fading N enters with N fade counters and removes one each upkeep:
/// a REPLACEMENT and a TRIGGERED ability, N carried, the fade counter named.
#[test]
fn req_dsl_014_fading_semantics() {
    let id = "FADING";
    let e = expand_req(id);
    assert!(
        !e.replacements().is_empty() && !e.triggered().is_empty(),
        "{id}: R and T"
    );
    assert_carries_n(id, &[]);
    assert!(
        has_string_ci(&ej(&e), "fade"),
        "{id}: fade counters (CR 702.32a)"
    );
}

/// REQ-DSL-014 (CR 702.37a-b): morph is a static ability; megamorph adds a +1/+1 counter as the
/// permanent is turned face up: STATIC, carries the cost, megamorph differs and names +1/+1.
#[test]
fn req_dsl_014_morph_semantics() {
    let id = "MORPH";
    let plain = expand_req(id);
    assert!(
        plain
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityAST::Static(_))),
        "{id}: STATIC"
    );
    assert_carries_cost(id, &[]);
    let mega = expand_with(id, &[("cost", cost_a()), ("megamorph", json!(true))]);
    assert_ne!(mega, plain, "{id}: megamorph differs from morph");
    assert!(
        has_string_ci(&ej(&mega), "+1/+1"),
        "{id}: megamorph's +1/+1 counter (CR 702.37b): {}",
        ej(&mega)
    );
}

/// REQ-DSL-014 (CR 702.38a): amplify N enters with N +1/+1 counters per revealed card:
/// REPLACEMENT, N carried, +1/+1 named.
#[test]
fn req_dsl_014_amplify_semantics() {
    let id = "AMPLIFY";
    let e = expand_req(id);
    assert!(!e.replacements().is_empty(), "{id}: REPLACEMENT");
    assert_carries_n(id, &[]);
    assert!(has_string_ci(&ej(&e), "+1/+1"), "{id}: +1/+1 counters");
}

/// REQ-DSL-014 (CR 702.44a): sunburst enters with a +1/+1 counter (creature) or a charge
/// counter (otherwise) per color spent: REPLACEMENT naming both counter kinds.
#[test]
fn req_dsl_014_sunburst_semantics() {
    let id = "SUNBURST";
    let e = expand_req(id);
    assert!(!e.replacements().is_empty(), "{id}: REPLACEMENT");
    let v = ej(&e);
    assert!(has_string_ci(&v, "+1/+1"), "{id}: +1/+1 counter: {v}");
    assert!(has_string_ci(&v, "charge"), "{id}: charge counter: {v}");
}

/// REQ-DSL-014 (CR 702.46a): soulshift N is a triggered ability returning a card with mana
/// value N or less: TRIGGERED, N carried.
#[test]
fn req_dsl_014_soulshift_semantics() {
    let id = "SOULSHIFT";
    assert!(!expand_req(id).triggered().is_empty(), "{id}: TRIGGERED");
    assert_carries_n(id, &[]);
}

/// REQ-DSL-014 (CR 702.47a): "Splice onto [quality] [cost]": STATIC, carries the cost and the
/// quality; a different quality differs.
#[test]
fn req_dsl_014_splice_semantics() {
    let id = "SPLICE";
    assert_carries_cost(id, &[("quality", quality_a())]);
    let a = expand_with(id, &[("quality", quality_a()), ("cost", cost_a())]);
    let b = expand_with(id, &[("quality", quality_b()), ("cost", cost_a())]);
    assert!(
        has_value(&ej(&a), &canon_quality(&quality_a())),
        "{id}: carries the quality"
    );
    assert_ne!(a, b, "{id}: different qualities differ");
}

/// REQ-DSL-014 (CR 702.48a): "[Quality] offering" sacrifices a [quality] permanent: STATIC,
/// carries the quality; a different quality differs.
#[test]
fn req_dsl_014_offering_semantics() {
    let id = "OFFERING";
    let a = expand_with(id, &[("quality", quality_a())]);
    let b = expand_with(id, &[("quality", quality_b())]);
    assert!(
        a.abilities
            .iter()
            .any(|x| matches!(x, AbilityAST::Static(_))),
        "{id}: STATIC"
    );
    assert!(
        has_value(&ej(&a), &canon_quality(&quality_a())),
        "{id}: carries the quality: {}",
        ej(&a)
    );
    assert_ne!(a, b, "{id}: different qualities differ");
}

/// REQ-DSL-014 (CR 702.49a): ninjutsu is an activated ability "[Cost], Reveal this card ...":
/// ACTIVATED, carries the cost.
#[test]
fn req_dsl_014_ninjutsu_semantics() {
    let id = "NINJUTSU";
    assert!(!expand_req(id).activated().is_empty(), "{id}: ACTIVATED");
    assert_carries_cost(id, &[]);
}

/// REQ-DSL-014 (CR 702.49a, 702.49d). Leader ninjutsu extends activation
/// to the command zone while retaining the same costs and resolution.
#[test]
fn req_dsl_014_ninjutsu_leader_activation_zones() {
    let id = "NINJUTSU";
    let ordinary = expand_req(id);
    let flagged = |value: bool| expand_with(id, &[("cost", cost_a()), ("leader", json!(value))]);
    assert_eq!(flagged(false), ordinary);
    assert_carries_cost(id, &[("leader", json!(true))]);

    let mut expected = ej(&ordinary);
    assert_eq!(kinds(&ordinary), [K::A]);
    assert_eq!(expected[0]["functionsIn"], json!(["HAND"]));
    assert!(has_value(
        &expected[0]["cost"],
        &json!({"cost":"REVEAL","selector":{"ref":"SELF"}})
    ));
    expected[0]["functionsIn"] = json!(["HAND", "COMMAND"]);
    assert_eq!(ej(&flagged(true)), expected);
}

/// REQ-DSL-014 (CR 702.50a): epic represents two spell abilities: only SPELL abilities, no
/// parameter accepted.
#[test]
fn req_dsl_014_epic_semantics() {
    let id = "EPIC";
    let e = expand_req(id);
    assert_only(id, &e, K::P);
    assert_eq!(
        reg().expand(&inst(AID, id, Some(pmap(&[("cost", cost_a())])))),
        Err(KeywordError::UnknownParam {
            keyword: id.to_owned(),
            param: "cost".to_owned()
        })
    );
}

/// REQ-DSL-014 (CR 702.52a): dredge N replaces a draw with milling N: REPLACEMENT, N carried.
#[test]
fn req_dsl_014_dredge_semantics() {
    let id = "DREDGE";
    assert!(
        !expand_req(id).replacements().is_empty(),
        "{id}: REPLACEMENT"
    );
    assert_carries_n(id, &[]);
}

/// REQ-DSL-014 (CR 702.53a): transmute is an activated ability "[Cost], Discard this card":
/// ACTIVATED, carries the cost.
#[test]
fn req_dsl_014_transmute_semantics() {
    let id = "TRANSMUTE";
    assert!(!expand_req(id).activated().is_empty(), "{id}: ACTIVATED");
    assert_carries_cost(id, &[]);
}

/// REQ-DSL-014 (CR 702.54a): bloodthirst N enters with N +1/+1 counters: REPLACEMENT, N
/// carried, +1/+1 named.
#[test]
fn req_dsl_014_bloodthirst_semantics() {
    let id = "BLOODTHIRST";
    let e = expand_req(id);
    assert!(!e.replacements().is_empty(), "{id}: REPLACEMENT");
    assert_carries_n(id, &[]);
    assert!(has_string_ci(&ej(&e), "+1/+1"), "{id}: +1/+1 counters");
}

/// REQ-DSL-014 (CR 702.55a): haunt is a triggered ability that exiles the card haunting target
/// creature: TRIGGERED, the exile zone named, no parameter accepted.
#[test]
fn req_dsl_014_haunt_semantics() {
    let id = "HAUNT";
    let e = expand_req(id);
    assert!(!e.triggered().is_empty(), "{id}: TRIGGERED");
    assert!(
        has_string_ci(&ej(&e), "EXILE"),
        "{id}: exile (CR 702.55a): {}",
        ej(&e)
    );
    assert!(matches!(
        reg().expand(&inst(AID, id, Some(pmap(&[("n", json!(1))])))),
        Err(KeywordError::UnknownParam { .. })
    ));
}

/// REQ-DSL-014 (CR 702.56a): replicate is a static additional cost plus a cast trigger: STATIC
/// and TRIGGERED, carries the cost.
#[test]
fn req_dsl_014_replicate_semantics() {
    let id = "REPLICATE";
    let e = expand_req(id);
    assert!(
        e.abilities
            .iter()
            .any(|a| matches!(a, AbilityAST::Static(_)))
            && !e.triggered().is_empty(),
        "{id}: S and T"
    );
    assert_carries_cost(id, &[]);
}

/// REQ-DSL-014 (CR 702.57a): "Forecast — [Activated ability]": the expansion is ACTIVATED and
/// carries the given ability's cost; a non-ACTIVATED ability is BadParam.
#[test]
fn req_dsl_014_forecast_semantics() {
    let id = "FORECAST";
    let a = expand_with(id, &[("ability", activated_a())]);
    let b = expand_with(id, &[("ability", activated_b())]);
    assert!(!a.activated().is_empty(), "{id}: ACTIVATED");
    assert!(
        has_value(
            &ej(&a),
            &canon_cost(&json!({"cost": "PAY_MANA", "mana": "{1}"}))
        ),
        "{id}: carries the activated ability's cost: {}",
        ej(&a)
    );
    assert!(
        has_value(&ej(&b), &canon_cost(&cost_b())),
        "{id}: carries the second ability's cost"
    );
    assert_ne!(a, b, "{id}: different abilities differ");
    assert_bad(
        id,
        "ability",
        reg().expand(&inst(AID, id, Some(pmap(&[("ability", spell_ability())])))),
        "a SPELL ability",
    );
}

/// REQ-DSL-014 (CR 702.58a): graft N enters with N +1/+1 counters and moves one to another
/// entering creature: REPLACEMENT and TRIGGERED, N carried, +1/+1 named.
#[test]
fn req_dsl_014_graft_semantics() {
    let id = "GRAFT";
    let e = expand_req(id);
    assert!(
        !e.replacements().is_empty() && !e.triggered().is_empty(),
        "{id}: R and T"
    );
    assert_carries_n(id, &[]);
    assert!(has_string_ci(&ej(&e), "+1/+1"), "{id}: +1/+1 counters");
}

/// REQ-DSL-014 (CR 702.59a): recover is a triggered ability "you may pay [cost] ... Otherwise,
/// exile this card": TRIGGERED, carries the cost, exile named.
#[test]
fn req_dsl_014_recover_semantics() {
    let id = "RECOVER";
    let e = expand_req(id);
    assert!(!e.triggered().is_empty(), "{id}: TRIGGERED");
    assert_carries_cost(id, &[]);
    assert!(
        has_string_ci(&ej(&e), "EXILE"),
        "{id}: exile (CR 702.59a): {}",
        ej(&e)
    );
}

/// REQ-DSL-014 (CR 702.60a): ripple N reveals the top N cards when cast: TRIGGERED, N carried.
#[test]
fn req_dsl_014_ripple_semantics() {
    let id = "RIPPLE";
    assert!(!expand_req(id).triggered().is_empty(), "{id}: TRIGGERED");
    assert_carries_n(id, &[]);
}

/// REQ-DSL-014 (CR 702.61a, 702.61c): split second is a static ability with no parameter: only
/// STATIC abilities; any parameter is UnknownParam.
#[test]
fn req_dsl_014_split_second_semantics() {
    let id = "SPLIT_SECOND";
    assert_only(id, &expand_req(id), K::S);
    assert!(matches!(
        reg().expand(&inst(AID, id, Some(pmap(&[("n", json!(1))])))),
        Err(KeywordError::UnknownParam { .. })
    ));
}

/// REQ-DSL-014 (CR 702.62a): "Suspend N—[cost]" exiles with N time counters and removes one
/// each upkeep: STATIC and TRIGGERED, N and the cost carried, the time counter named.
#[test]
fn req_dsl_014_suspend_semantics() {
    let id = "SUSPEND";
    let e = expand_req(id);
    assert!(
        e.abilities
            .iter()
            .any(|a| matches!(a, AbilityAST::Static(_)))
            && !e.triggered().is_empty(),
        "{id}: S and T"
    );
    assert_carries_n(id, &[("cost", cost_a())]);
    assert_carries_cost(id, &[("n", json!(2))]);
    assert!(
        has_string_ci(&ej(&e), "time"),
        "{id}: time counters (CR 702.62a)"
    );
}

/// REQ-DSL-014 (CR 702.63a-b): vanishing N enters with N time counters (REPLACEMENT) and has
/// two triggers; vanishing without a number has only the two triggered abilities (no
/// enters-with replacement).
#[test]
fn req_dsl_014_vanishing_semantics() {
    let id = "VANISHING";
    let with_n = expand_with(id, &[("n", json!(2))]);
    assert!(
        !with_n.replacements().is_empty() && !with_n.triggered().is_empty(),
        "{id} N: R and T"
    );
    assert_carries_n(id, &[]);
    assert!(has_string_ci(&ej(&with_n), "time"), "{id}: time counters");
    let bare = expand_ok(&inst(AID, id, None));
    assert!(
        !bare.triggered().is_empty(),
        "{id} without N: TRIGGERED (CR 702.63b)"
    );
    assert!(
        bare.replacements().is_empty(),
        "{id} without N: no enters-with replacement (CR 702.63b)"
    );
    assert_ne!(bare, with_n, "{id}: with and without N differ");
    for (i, a) in bare.abilities.iter().enumerate() {
        assert_eq!(a.base().ability_id, format!("{AID}.k{i}"), "{id}: ids");
    }
}

/// REQ-DSL-014. CR 107.3, 702.62a. A variable count requires
/// a corresponding X in the mana fee.
#[test]
fn req_dsl_014_suspend_variable() {
    let build = |mana: &str| {
        inst(
            AID,
            "SUSPEND",
            Some(BTreeMap::from([
                ("n".into(), json!(1)),
                ("counterCountFromX".into(), json!(true)),
                ("cost".into(), json!({"cost":"PAY_MANA","mana":mana})),
            ])),
        )
    };
    assert!(reg().expand(&build("{4}")).is_err());
    let expanded = expand_ok(&build("{X}{3}"));
    assert!(has_string_ci(&ej(&expanded), "X"));
    assert!(ej(&expanded).to_string().contains("minimumX"));
}
