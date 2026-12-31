// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests of keyword family R2 (REQ-DSL-014, REQ-DOC-001; SRS 14.7): the keyword macros of
//! CR 702.64 to 702.99 registered by `register_ext_b`: ABSORB (CR 702.64), AURA_SWAP (702.65),
//! FORTIFY (702.67), FRENZY (702.68), GRAVESTORM (702.69), POISONOUS (702.70), TRANSFIGURE
//! (702.71), CHAMPION (702.72), HIDEAWAY (702.75), PROWL (702.76), REINFORCE (702.77), CONSPIRE
//! (702.78), RETRACE (702.81), DEVOUR (702.82), UNEARTH (702.84), LEVEL_UP (702.87), REBOUND
//! (702.88), UMBRA_ARMOR (702.89), BATTLE_CRY (702.91), LIVING_WEAPON (702.92), MIRACLE (702.94),
//! SOULBOND (702.95), SCAVENGE (702.97), UNLEASH (702.98) and CIPHER (702.99). Multiple
//! instances: CR 113.2c, 702.64c, 702.67c, 702.68b, 702.69b, 702.70b, 702.78b, 702.88c, 702.91b.
//!
//! Black-box: written from the #76 FP-074 R2 Independent Tester brief (its interface table and
//! pinned public API) and the CR 2026-11-06 text quoted in its rules answer; nothing here reads
//! the implementation. Synthetic ability ids (`test.card.*`) and bare selectors only (R5).
//! The macros only emit AST; no engine consumer exists yet, so there is no `.pzl` scenario.
//! Property runs are seeded deterministic SplitMix64 loops (R3, R7; no wall clock).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_core::keywords::{
    EXT_B_IDS, Expansion, KeywordError, KeywordMacro, KeywordRegistry, Multiplicity, ParamKind,
    ParamSpec, register_ext_b,
};
use fineprint_dsl::ability::{AbilityAST, AbilityBase, CostAST, KeywordInstanceAST};
use fineprint_dsl::expr::ObjectSelectorAST;
use serde_json::{Map, Value, json};

// =============================================================================================
// The interface table of the brief
// =============================================================================================

const R: &str = "REPLACEMENT";
const A: &str = "ACTIVATED";
const T: &str = "TRIGGERED";
const S: &str = "STATIC";
const P: &str = "SPELL";

/// One row of the brief's interface table.
struct Row {
    id: &'static str,
    /// The heading rule "(702.N)".
    cr_ref: &'static str,
    /// (name, required).
    params: &'static [(&'static str, bool)],
    /// The ability kinds the expansion must contain (empty = "any", just non-empty).
    kinds: &'static [&'static str],
    redundant: bool,
}

const fn row(
    id: &'static str,
    cr_ref: &'static str,
    params: &'static [(&'static str, bool)],
    kinds: &'static [&'static str],
    redundant: bool,
) -> Row {
    Row {
        id,
        cr_ref,
        params,
        kinds,
        redundant,
    }
}

const NONE: &[(&str, bool)] = &[];
const N: &[(&str, bool)] = &[("n", true)];
const COST: &[(&str, bool)] = &[("cost", true)];

/// The table, ascending by id.
const TABLE: &[Row] = &[
    row("ABSORB", "702.64", N, &[R], false),
    row("AURA_SWAP", "702.65", COST, &[A], false),
    row("BATTLE_CRY", "702.91", NONE, &[T], false),
    row("CHAMPION", "702.72", &[("quality", true)], &[T], false),
    row("CIPHER", "702.99", NONE, &[P], false),
    row("CONSPIRE", "702.78", NONE, &[S, T], false),
    row(
        "DEVOUR",
        "702.82",
        &[("n", true), ("quality", false), ("timesDevoured", false)],
        &[R],
        false,
    ),
    row("FORTIFY", "702.67", COST, &[A], false),
    row("FRENZY", "702.68", N, &[T], false),
    row("GRAVESTORM", "702.69", NONE, &[T], false),
    row("HIDEAWAY", "702.75", N, &[T], false),
    row("LEVEL_UP", "702.87", COST, &[A], false),
    row("LIVING_WEAPON", "702.92", NONE, &[T], false),
    row("MIRACLE", "702.94", COST, &[S, T], false),
    row("POISONOUS", "702.70", N, &[T], false),
    row("PROWL", "702.76", COST, &[S], false),
    row("REBOUND", "702.88", NONE, &[], true),
    row(
        "REINFORCE",
        "702.77",
        &[("n", true), ("cost", true)],
        &[A],
        false,
    ),
    row("RETRACE", "702.81", NONE, &[S], false),
    row("SCAVENGE", "702.97", COST, &[A], false),
    row("SOULBOND", "702.95", NONE, &[T], false),
    row("TRANSFIGURE", "702.71", COST, &[A], false),
    row("UMBRA_ARMOR", "702.89", NONE, &[R], false),
    row("UNEARTH", "702.84", COST, &[A], false),
    row("UNLEASH", "702.98", NONE, &[R], false),
];

/// The largest integer the DSL's value expressions carry (2^53 - 1).
const MAX_SAFE: u64 = (1u64 << 53) - 1;

/// The ability id of the test instances.
const IID: &str = "test.card.a0";

// =============================================================================================
// Helpers
// =============================================================================================

fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::new();
    register_ext_b(&mut r).expect("register_ext_b on an empty registry");
    r
}

fn get<'a>(r: &'a KeywordRegistry, id: &str) -> &'a KeywordMacro {
    r.get(id)
        .unwrap_or_else(|| panic!("{id} must be registered by register_ext_b"))
}

/// A keyword instance with ability id `id` (pattern of spec_keywords_support.rs).
fn inst(id: &str, keyword: &str, params: Option<Value>) -> KeywordInstanceAST {
    let mut k = KeywordInstanceAST::new(AbilityBase::new(id), keyword);
    k.params = params.map(|v| match v {
        Value::Object(m) => m.into_iter().collect::<BTreeMap<String, Value>>(),
        _ => BTreeMap::new(),
    });
    k
}

/// A quality: creatures on the battlefield.
fn quality_a() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}

/// A second quality: lands on the battlefield.
fn quality_b() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_LAND"})
}

/// `{"cost":"PAY_MANA","mana":text}`.
fn mana_cost(text: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": text})
}

/// `{"cost":"PAY_LIFE","amount":{"LITERAL":n}}`.
fn life_cost(n: i64) -> Value {
    json!({"cost": "PAY_LIFE", "amount": {"LITERAL": n}})
}

/// A valid value of a parameter by its conventional name.
fn valid_value(param: &str) -> Value {
    match param {
        "n" => json!(2),
        "cost" => mana_cost("{2}"),
        "quality" => quality_a(),
        "timesDevoured" => json!(true),
        other => panic!("the table has no parameter {other}"),
    }
}

/// The params object with every required parameter of `row` set to a valid value (None when
/// the row has no parameters).
fn required_params(row: &Row) -> Option<Value> {
    if row.params.is_empty() {
        return None;
    }
    let mut m = Map::new();
    for (name, required) in row.params {
        if *required {
            m.insert((*name).to_owned(), valid_value(name));
        }
    }
    Some(Value::Object(m))
}

/// `required_params` with `name` set to `v`.
fn with_param(row: &Row, name: &str, v: Value) -> Value {
    let mut m = match required_params(row) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    m.insert(name.to_owned(), v);
    Value::Object(m)
}

fn expand_ok(r: &KeywordRegistry, k: &KeywordInstanceAST) -> Expansion {
    r.expand(k)
        .unwrap_or_else(|e| panic!("{} should expand: {e:?}", k.keyword))
}

/// Expands `keyword` with `params` (instance id [`IID`]).
fn ex(keyword: &str, params: Option<Value>) -> Expansion {
    expand_ok(&reg(), &inst(IID, keyword, params))
}

/// Expands a row with only its required parameters.
fn ex_row(row: &Row) -> Expansion {
    ex(row.id, required_params(row))
}

fn row_of(id: &str) -> &'static Row {
    TABLE
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("{id} is in the table"))
}

/// The JSON of the generated abilities.
fn aj(e: &Expansion) -> Value {
    serde_json::to_value(&e.abilities).expect("the abilities serialize")
}

/// The JSON of every generated ability of `kind`.
fn of_kind(e: &Expansion, kind: &str) -> Vec<Value> {
    e.abilities
        .iter()
        .filter(|a| a.kind() == kind)
        .map(|a| serde_json::to_value(a).expect("an ability serializes"))
        .collect()
}

fn count_kind(e: &Expansion, kind: &str) -> usize {
    e.abilities.iter().filter(|a| a.kind() == kind).count()
}

fn kinds(e: &Expansion) -> BTreeSet<&'static str> {
    e.abilities.iter().map(AbilityAST::kind).collect()
}

/// Whether `v` contains `needle` as a sub-value (equal JSON).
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

/// Whether `v` contains the integer `n` anywhere.
fn has_number(v: &Value, n: u64) -> bool {
    match v {
        Value::Number(x) => x.as_u64() == Some(n),
        Value::Object(m) => m.values().any(|x| has_number(x, n)),
        Value::Array(a) => a.iter().any(|x| has_number(x, n)),
        _ => false,
    }
}

/// Whether some JSON string value in `v` contains `needle`, ignoring ASCII case.
fn has_text(v: &Value, needle: &str) -> bool {
    match v {
        Value::String(s) => s
            .to_ascii_lowercase()
            .contains(&needle.to_ascii_lowercase()),
        Value::Object(m) => m.values().any(|x| has_text(x, needle)),
        Value::Array(a) => a.iter().any(|x| has_text(x, needle)),
        _ => false,
    }
}

/// Whether some JSON object key or string value in `v` contains `needle`, ignoring ASCII case.
/// (The DSL's `ReplacementOp` has no node that performs an instruction alongside an event, so
/// a macro may name an instruction as a key of a `MODIFY_EVENT` `set` map.)
fn names_text(v: &Value, needle: &str) -> bool {
    let n = needle.to_ascii_lowercase();
    match v {
        Value::String(s) => s.to_ascii_lowercase().contains(&n),
        Value::Object(m) => m
            .iter()
            .any(|(k, x)| k.to_ascii_lowercase().contains(&n) || names_text(x, needle)),
        Value::Array(a) => a.iter().any(|x| names_text(x, needle)),
        _ => false,
    }
}

/// The canonical JSON of the predicate of a quality selector (`{"pred": ..}`).
fn quality_pred(quality: &Value) -> Value {
    let q = canon_quality(quality);
    let pred = q.get("pred").cloned().expect("a quality with a pred");
    json!({"pred": pred})
}

/// The DSL's canonical JSON of a cost value.
fn canon_cost(v: &Value) -> Value {
    let c: CostAST = serde_json::from_value(v.clone()).expect("a valid CostAST");
    serde_json::to_value(&c).expect("a cost serializes")
}

/// The DSL's canonical JSON of a quality value.
fn canon_quality(v: &Value) -> Value {
    let q: ObjectSelectorAST = serde_json::from_value(v.clone()).expect("a valid quality");
    serde_json::to_value(&q).expect("a selector serializes")
}

/// Whether one of `abilities` contains the cost `cost` (in the DSL canonical form).
fn any_has_cost(abilities: &[Value], cost: &Value) -> bool {
    let c = canon_cost(cost);
    abilities
        .iter()
        .any(|a| has_value(a, &c) || has_value(a, cost))
}

/// The generated top-level ability ids.
fn ids_of(e: &Expansion) -> Vec<String> {
    e.abilities
        .iter()
        .map(|a| a.base().ability_id.clone())
        .collect()
}

fn want_ids(iid: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{iid}.k{i}")).collect()
}

fn is_bad(res: &Result<Expansion, KeywordError>, keyword: &str, param: &str) -> bool {
    matches!(res, Err(KeywordError::BadParam { keyword: k, param: p, .. }) if k == keyword && p == param)
}

// =============================================================================================
// 1. Registration (REQ-DSL-014)
// =============================================================================================

/// REQ-DSL-014 (SRS 14.7): EXT_B_IDS is exactly the table's ids, ascending and distinct;
/// register_ext_b registers exactly them on an empty registry; ids() is ascending.
#[test]
fn req_dsl_014_ext_b_all_keywords_registered_ids_ascending() {
    let table: Vec<&str> = TABLE.iter().map(|r| r.id).collect();
    let mut sorted = table.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted, table,
        "the test table itself is ascending and distinct"
    );
    assert_eq!(EXT_B_IDS.to_vec(), table, "EXT_B_IDS = the table's ids");

    let r = reg();
    for id in &table {
        assert!(r.get(id).is_some(), "{id} registered");
    }
    let ids = r.ids();
    assert_eq!(ids, table, "register_ext_b registers exactly the table");
    let mut asc = ids.clone();
    asc.sort_unstable();
    assert_eq!(asc, ids, "ids() ascending");
    let iter_ids: Vec<&str> = r.iter().map(|m| m.id).collect();
    assert_eq!(iter_ids, ids, "iter() in ascending id order");
}

/// REQ-DSL-014: registering the family a second time is DuplicateMacro.
#[test]
fn req_dsl_014_ext_b_all_keywords_register_twice_is_duplicate() {
    let mut r = reg();
    let res = register_ext_b(&mut r);
    assert!(
        matches!(&res, Err(KeywordError::DuplicateMacro(id)) if EXT_B_IDS.contains(&id.as_str())),
        "second register_ext_b: {res:?}"
    );
    // Any one macro already present is refused by name.
    let full = reg();
    for row in TABLE {
        let mut one = KeywordRegistry::new();
        one.register(*get(&full, row.id))
            .expect("first registration");
        let res = register_ext_b(&mut one);
        assert!(
            matches!(&res, Err(KeywordError::DuplicateMacro(_))),
            "{}: {res:?}",
            row.id
        );
    }
}

// =============================================================================================
// 2. Metadata (REQ-DSL-014, REQ-DOC-001)
// =============================================================================================

/// Every rule number of cr-cache/rules.txt (heading and sub-rule numbers, trailing dot removed).
/// Returns `None` when the git-ignored cache is absent (only the rule-exists checks are then
/// skipped); with `FINEPRINT_REQUIRE_CR_CACHE=1` (the `cr` workflow's convention, docs/DECISIONS.md
/// "#15 FP-014") a missing cache is a failure.
fn cr_rule_numbers() -> Option<BTreeSet<String>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../cr-cache/rules.txt");
    let Ok(text) = std::fs::read_to_string(path) else {
        let msg = format!("cr-cache/rules.txt is missing at {path}: run `cargo xtask cr fetch`");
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
            .map(|t| t.trim_end_matches('.').to_owned())
            .filter(|t| {
                t.chars().next().is_some_and(|c| c.is_ascii_digit())
                    && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
            })
            .collect(),
    )
}

/// True when `rule` is in the CR cache, or when the cache is absent (existence check skipped).
fn in_cr(rules: &Option<BTreeSet<String>>, rule: &str) -> bool {
    rules.as_ref().is_none_or(|r| r.contains(rule))
}

/// The vocab names of the keyword abilities (crates/fineprint-dsl/data/vocab.json).
fn vocab_names() -> BTreeMap<String, (String, String)> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../fineprint-dsl/data/vocab.json"
    );
    let text = std::fs::read_to_string(path).expect("vocab.json readable");
    let v: Value = serde_json::from_str(&text).expect("vocab.json is JSON");
    v.get("keywordAbilities")
        .and_then(Value::as_array)
        .expect("keywordAbilities array")
        .iter()
        .filter_map(|k| {
            Some((
                k.get("id")?.as_str()?.to_owned(),
                (
                    k.get("name")?.as_str()?.to_owned(),
                    k.get("ruleRef")?.as_str()?.to_owned(),
                ),
            ))
        })
        .collect()
}

/// REQ-DSL-014, REQ-DOC-001 (CR 702.64 to 702.99 headings): id, cr_ref (the table's heading
/// rule), cr_rules (non-empty, every entry exists in the CR and starts with cr_ref) and name
/// (the vocab name) of every macro.
#[test]
fn req_dsl_014_req_doc_001_ext_b_all_keywords_metadata() {
    let rules = cr_rule_numbers();
    let vocab = vocab_names();
    let r = reg();
    for row in TABLE {
        let m = get(&r, row.id);
        assert_eq!(m.id, row.id);
        assert_eq!(m.cr_ref, row.cr_ref, "{}: cr_ref", row.id);
        assert!(in_cr(&rules, row.cr_ref), "{}: heading in CR", row.id);
        assert!(!m.cr_rules.is_empty(), "{}: cr_rules non-empty", row.id);
        for rule in m.cr_rules {
            assert!(
                in_cr(&rules, rule),
                "{}: cr_rules entry {rule} is not a rule of cr-cache/rules.txt",
                row.id
            );
            let rest = rule
                .strip_prefix(m.cr_ref)
                .unwrap_or_else(|| panic!("{}: {rule} does not start with {}", row.id, m.cr_ref));
            assert!(
                rest.chars().all(|c| c.is_ascii_lowercase()),
                "{}: {rule} is a sub-rule of {} (not of a longer number)",
                row.id,
                m.cr_ref
            );
        }
        let (name, rule_ref) = vocab
            .get(row.id)
            .unwrap_or_else(|| panic!("{} is a vocab keyword ability", row.id));
        assert_eq!(m.name, name, "{}: name = vocab name", row.id);
        assert_eq!(rule_ref, row.cr_ref, "{}: vocab ruleRef", row.id);
    }
}

// =============================================================================================
// 3. Parameters (REQ-DSL-014; R12)
// =============================================================================================

/// The conventional kind of each parameter name (brief: PARAMETER NAME CONVENTION).
fn conventional_kind(param: &str) -> ParamKind {
    match param {
        "n" => ParamKind::Count,
        "cost" => ParamKind::Cost,
        "quality" => ParamKind::Quality,
        "timesDevoured" => ParamKind::Flag,
        other => panic!("no conventional kind for {other}"),
    }
}

/// REQ-DSL-014 (CR 702.64a, 702.65a, 702.67a, 702.68a, 702.70a, 702.71a, 702.72a, 702.75a,
/// 702.76a, 702.77a, 702.82a, 702.82c, 702.84a, 702.87a, 702.94a, 702.97a): the declared
/// parameter names and required flags equal the table (order-insensitive); `n` is a Count,
/// `cost` a Cost, `quality` a Quality.
#[test]
fn req_dsl_014_ext_b_all_keywords_param_specs() {
    let r = reg();
    for row in TABLE {
        let m = get(&r, row.id);
        let got: BTreeSet<(&str, bool)> = m.params.iter().map(|p| (p.name, p.required)).collect();
        let want: BTreeSet<(&str, bool)> = row.params.iter().copied().collect();
        assert_eq!(got, want, "{}: params (name, required)", row.id);
        assert_eq!(
            m.params.len(),
            row.params.len(),
            "{}: no duplicates",
            row.id
        );
        for p in m.params {
            let spec: &ParamSpec = p;
            assert_eq!(
                spec.kind,
                conventional_kind(spec.name),
                "{}: kind of {}",
                row.id,
                spec.name
            );
        }
    }
}

/// REQ-DSL-014: with all required params each macro expands Ok to non-empty abilities that
/// contain at least the table's kinds, with ids "<instance id>.k0", ".k1", ... in order.
#[test]
fn req_dsl_014_ext_b_all_keywords_valid_instances_expand_with_table_kinds() {
    let r = reg();
    for row in TABLE {
        let e = expand_ok(&r, &inst(IID, row.id, required_params(row)));
        assert!(!e.abilities.is_empty(), "{}: non-empty", row.id);
        let got = kinds(&e);
        for k in row.kinds {
            assert!(
                got.contains(k),
                "{}: must contain a {k}; got {got:?}",
                row.id
            );
        }
        assert_eq!(
            ids_of(&e),
            want_ids(IID, e.abilities.len()),
            "{}: generated ids",
            row.id
        );
        // Parameterless rows: an empty params object is the same as none.
        if row.params.is_empty() {
            let e2 = expand_ok(&r, &inst(IID, row.id, Some(json!({}))));
            assert_eq!(e2, e, "{}: {{}} params = no params", row.id);
        }
    }
    // DEVOUR with its optional quality also expands (CR 702.82c).
    let e = expand_ok(
        &r,
        &inst(IID, "DEVOUR", Some(json!({"n": 2, "quality": quality_a()}))),
    );
    assert!(kinds(&e).contains(R), "DEVOUR [quality]: a REPLACEMENT");
    let e = expand_ok(
        &r,
        &inst(IID, "DEVOUR", Some(json!({"n": 1, "timesDevoured": true}))),
    );
    assert!(kinds(&e).contains(R), "DEVOUR X: a REPLACEMENT");
}

/// REQ-DSL-014: omitting each required param in turn is MissingParam naming it.
#[test]
fn req_dsl_014_ext_b_all_keywords_missing_required_param() {
    let r = reg();
    for row in TABLE {
        for (name, required) in row.params {
            if !*required {
                continue;
            }
            let mut m = match required_params(row) {
                Some(Value::Object(m)) => m,
                _ => unreachable!("a row with a required param has params"),
            };
            m.remove(*name);
            let res = r.expand(&inst(IID, row.id, Some(Value::Object(m))));
            assert_eq!(
                res,
                Err(KeywordError::MissingParam {
                    keyword: row.id.to_owned(),
                    param: (*name).to_owned(),
                }),
                "{} without {name}",
                row.id
            );
        }
        if row.params.iter().any(|(_, req)| *req) {
            let res = r.expand(&inst(IID, row.id, None));
            assert!(
                matches!(res, Err(KeywordError::MissingParam { .. })),
                "{} with no params: {res:?}",
                row.id
            );
        }
    }
}

/// REQ-DSL-014: an undeclared param is UnknownParam naming it.
#[test]
fn req_dsl_014_ext_b_all_keywords_unknown_param() {
    let r = reg();
    for row in TABLE {
        for extra in ["test_extra", "zzz", "N", "Cost"] {
            let p = with_param(row, extra, json!(1));
            let res = r.expand(&inst(IID, row.id, Some(p)));
            assert_eq!(
                res,
                Err(KeywordError::UnknownParam {
                    keyword: row.id.to_owned(),
                    param: extra.to_owned(),
                }),
                "{} with {extra}",
                row.id
            );
        }
    }
}

/// Wrong-typed values for a parameter of conventional name `name`.
fn wrong_values(param: &str) -> Vec<Value> {
    let mut v = vec![
        Value::Null,
        json!([]),
        json!({"test": 1}),
        json!([valid_value(param)]),
    ];
    match param {
        "n" => v.extend([
            json!(true),
            json!("2"),
            json!("seven"),
            json!(-1),
            json!(2.5),
            json!({"LITERAL": "x"}),
        ]),
        "cost" => v.extend([
            json!(true),
            json!(5),
            json!("{2}"),
            json!({"cost": "NOT_A_COST"}),
        ]),
        "quality" => v.extend([
            json!(true),
            json!(5),
            json!("creature"),
            json!({"pred": "NOT_A_PRED"}),
        ]),
        "timesDevoured" => v.extend([json!(1), json!("true")]),
        _ => {}
    }
    v
}

/// REQ-DSL-014, R12: a wrong-typed value of each declared param (a string for a count, a
/// number for a cost, a quality or a flag, null, arrays, objects ...) is BadParam naming it, never a
/// panic.
#[test]
fn req_dsl_014_ext_b_all_keywords_wrong_typed_params_are_bad_param() {
    let r = reg();
    for row in TABLE {
        for (name, _) in row.params {
            for w in wrong_values(name) {
                let res = r.expand(&inst(IID, row.id, Some(with_param(row, name, w.clone()))));
                assert!(
                    is_bad(&res, row.id, name),
                    "{} {name} = {w}: want BadParam, got {res:?}",
                    row.id
                );
            }
        }
    }
}

/// REQ-DSL-014 (count convention, as `count_n`): every `n` rejects 0 and 2^53 with BadParam
/// and accepts 1 and 2^53 - 1 (ABSORB 702.64a, FRENZY 702.68a, POISONOUS 702.70a, HIDEAWAY
/// 702.75a, REINFORCE 702.77a, DEVOUR 702.82a).
#[test]
fn req_dsl_014_ext_b_absorb_frenzy_poisonous_hideaway_reinforce_devour_n_bounds() {
    let r = reg();
    let with_n: Vec<&Row> = TABLE
        .iter()
        .filter(|row| row.params.iter().any(|(n, _)| *n == "n"))
        .collect();
    let names: Vec<&str> = with_n.iter().map(|r| r.id).collect();
    assert_eq!(
        names,
        [
            "ABSORB",
            "DEVOUR",
            "FRENZY",
            "HIDEAWAY",
            "POISONOUS",
            "REINFORCE"
        ]
    );
    for row in with_n {
        for bad in [0u64, 1u64 << 53, u64::MAX] {
            let res = r.expand(&inst(IID, row.id, Some(with_param(row, "n", json!(bad)))));
            assert!(
                is_bad(&res, row.id, "n"),
                "{} n = {bad}: want BadParam, got {res:?}",
                row.id
            );
        }
        for good in [1u64, 2, MAX_SAFE] {
            let res = r.expand(&inst(IID, row.id, Some(with_param(row, "n", json!(good)))));
            let e = res.unwrap_or_else(|e| panic!("{} n = {good}: {e:?}", row.id));
            assert!(!e.abilities.is_empty(), "{} n = {good}", row.id);
        }
    }
}

// =============================================================================================
// 4. Multiplicity (REQ-DSL-014; CR 113.2c, 702.88c)
// =============================================================================================

/// REQ-DSL-014 (CR 702.88c "Multiple instances of rebound on the same spell are redundant";
/// CR 113.2c otherwise): multiplicity of every macro equals the table.
#[test]
fn req_dsl_014_ext_b_all_keywords_multiplicity_rebound_redundant() {
    let r = reg();
    for row in TABLE {
        let want = if row.redundant {
            Multiplicity::Redundant
        } else {
            Multiplicity::Independent
        };
        assert_eq!(get(&r, row.id).multiplicity, want, "{}", row.id);
    }
}

/// REQ-DSL-014 (CR 113.2c, 702.64c, 702.67c, 702.68b, 702.69b, 702.70b, 702.78b, 702.91b,
/// 702.88c): expand_all of two identical instances. Redundant: the same abilities as one
/// instance (also when the second instance has another ability id). Independent: the abilities
/// of both, in input order, each with its own instance's ids "<id>.k0...".
#[test]
fn req_dsl_014_ext_b_all_keywords_expand_all_two_instances() {
    let r = reg();
    let a1 = "test.card.a1";
    let a2 = "test.card.a2";
    for row in TABLE {
        let p = required_params(row);
        let one = expand_ok(&r, &inst(a1, row.id, p.clone()));
        let same = r
            .expand_all(&[inst(a1, row.id, p.clone()), inst(a1, row.id, p.clone())])
            .unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
        let other = r
            .expand_all(&[inst(a1, row.id, p.clone()), inst(a2, row.id, p.clone())])
            .unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
        if row.redundant {
            assert_eq!(same.abilities, one.abilities, "{}: redundant", row.id);
            assert_eq!(other.abilities, one.abilities, "{}: redundant", row.id);
        } else {
            let mut both = one.abilities.clone();
            both.extend(one.abilities.clone());
            assert_eq!(same.abilities, both, "{}: independent (same id)", row.id);
            let two = expand_ok(&r, &inst(a2, row.id, p.clone()));
            let mut want = one.abilities.clone();
            want.extend(two.abilities.clone());
            assert_eq!(
                other.abilities, want,
                "{}: independent, input order",
                row.id
            );
            let mut ids = want_ids(a1, one.abilities.len());
            ids.extend(want_ids(a2, two.abilities.len()));
            assert_eq!(ids_of(&other), ids, "{}: ids of each instance", row.id);
        }
    }
}

// =============================================================================================
// 5. Determinism and robustness (R3, R12)
// =============================================================================================

/// REQ-DSL-014, R3: expanding the same instance twice (and in two registries) is equal.
#[test]
fn req_dsl_014_ext_b_all_keywords_deterministic() {
    let r1 = reg();
    let r2 = reg();
    for row in TABLE {
        let k = inst(IID, row.id, required_params(row));
        let a = expand_ok(&r1, &k);
        let b = expand_ok(&r1, &k);
        let c = expand_ok(&r2, &k);
        assert_eq!(a, b, "{}: twice", row.id);
        assert_eq!(a, c, "{}: two registries", row.id);
        assert_eq!(
            serde_json::to_string(&a.abilities).expect("serializes"),
            serde_json::to_string(&c.abilities).expect("serializes"),
            "{}: same bytes",
            row.id
        );
    }
}

/// SplitMix64, seeded (R3, R7: no wall clock).
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<'a, X>(&mut self, xs: &'a [X]) -> &'a X {
        &xs[usize::try_from(self.below(xs.len() as u64)).expect("small index")]
    }

    fn leaf(&mut self) -> Value {
        match self.below(14) {
            0 => Value::Null,
            1 => json!(self.below(2) == 0),
            2 => json!(self.below(10)),
            3 => json!(-i64::try_from(self.below(1000)).expect("small") - 1),
            4 => json!(i64::MIN),
            5 => json!(u64::MAX),
            6 => json!(1u64 << 53),
            7 => json!(MAX_SAFE),
            8 => json!(1.0e300),
            9 => json!(-0.5),
            10 => json!(*self.pick(&[
                "",
                "{2}",
                "{X}",
                "PAY_MANA",
                "IS_CREATURE",
                "SELF",
                "\u{1F600}",
                "n",
                "zzz",
            ])),
            11 => valid_value(self.pick(&["n", "cost", "quality"])),
            12 => life_cost(i64::try_from(self.below(30)).expect("small") - 5),
            _ => json!(self.next()),
        }
    }

    /// A random JSON value nested up to `depth` levels (single-child containers below the top
    /// few levels keep the size bounded).
    fn json(&mut self, depth: u32) -> Value {
        if depth == 0 || self.below(5) == 0 {
            return self.leaf();
        }
        let width = if depth > 6 { 1 } else { self.below(4) };
        if self.below(2) == 0 {
            Value::Array((0..width).map(|_| self.json(depth - 1)).collect())
        } else {
            let mut m = Map::new();
            for _ in 0..width {
                let k = (*self.pick(&[
                    "cost", "mana", "amount", "LITERAL", "pred", "zones", "op", "ref", "value",
                    "name", "n", "quality", "",
                ]))
                .to_owned();
                m.insert(k, self.json(depth - 1));
            }
            Value::Object(m)
        }
    }

    fn deep(&mut self) -> Value {
        let depth = u32::try_from(self.below(65)).expect("small");
        // Force the full depth half of the time.
        if self.below(2) == 0 {
            let mut v = self.leaf();
            for _ in 0..depth {
                v = if self.below(2) == 0 {
                    json!([v])
                } else {
                    json!({ "cost": v })
                };
            }
            v
        } else {
            self.json(depth)
        }
    }
}

const SEEDS: [u64; 4] = [0x7642, 0x0074_b002, 0xfeed_7602, 0x1234_5678_9abc_def0];

/// REQ-DSL-014, R12 (property): random JSON (null, bool, huge and negative numbers, strings,
/// nested arrays and objects to depth 64) as every declared param of every macro never panics;
/// with exactly the declared params the result is Ok (non-empty, table kinds) or BadParam naming
/// a declared param; the same instance expands to the same result twice.
#[test]
fn req_dsl_014_ext_b_all_keywords_random_params_never_panic() {
    let r = reg();
    for seed in SEEDS {
        let mut g = Gen(seed);
        for _ in 0..40 {
            for row in TABLE {
                let mut m = Map::new();
                for (name, required) in row.params {
                    if !*required && g.below(2) == 0 {
                        continue;
                    }
                    let v = if g.below(4) == 0 {
                        valid_value(name)
                    } else {
                        g.deep()
                    };
                    m.insert((*name).to_owned(), v);
                }
                if row.params.is_empty() && g.below(2) == 0 {
                    // Parameterless: any param is UnknownParam.
                    m.insert("n".to_owned(), g.deep());
                    let res = r.expand(&inst(IID, row.id, Some(Value::Object(m))));
                    assert!(
                        matches!(res, Err(KeywordError::UnknownParam { .. })),
                        "{}: {res:?}",
                        row.id
                    );
                    continue;
                }
                let k = inst(IID, row.id, Some(Value::Object(m)));
                let res = r.expand(&k);
                assert_eq!(res, r.expand(&k), "{}: deterministic", row.id);
                match &res {
                    Ok(e) => {
                        assert!(!e.abilities.is_empty(), "{}", row.id);
                        for want in row.kinds {
                            assert!(kinds(e).contains(want), "{}: {want}", row.id);
                        }
                    }
                    Err(KeywordError::BadParam { keyword, param, .. }) => {
                        assert_eq!(keyword, row.id);
                        assert!(
                            row.params.iter().any(|(n, _)| n == param),
                            "{}: BadParam names a declared param, got {param}",
                            row.id
                        );
                    }
                    Err(e) => panic!("{}: unexpected {e:?}", row.id),
                }
                // A random extra key as well: never a panic.
                let mut extra = k.clone();
                if let Some(ps) = extra.params.as_mut() {
                    ps.insert(format!("test_{}", g.below(100)), g.deep());
                }
                let res = r.expand(&extra);
                assert!(
                    matches!(res, Err(KeywordError::UnknownParam { .. })),
                    "{}: extra key: {res:?}",
                    row.id
                );
                // And a whole random instance list through expand_all.
                let _ = r.expand_all(&[k, extra]);
            }
        }
    }
}

/// REQ-DSL-014, R12: maximally nested values (64 levels of arrays and of objects) as every
/// declared param are BadParam, never a panic.
#[test]
fn req_dsl_014_ext_b_all_keywords_deep_params_bad_param() {
    let r = reg();
    let mut deep_a = json!(1);
    let mut deep_o = json!(1);
    for _ in 0..64 {
        deep_a = json!([deep_a]);
        deep_o = json!({ "cost": deep_o });
    }
    for row in TABLE {
        for (name, _) in row.params {
            for v in [&deep_a, &deep_o] {
                let res = r.expand(&inst(IID, row.id, Some(with_param(row, name, v.clone()))));
                assert!(is_bad(&res, row.id, name), "{} {name}: {res:?}", row.id);
            }
        }
    }
}

// =============================================================================================
// 6. Unknown keyword (REQ-DSL-014)
// =============================================================================================

/// REQ-DSL-014: an id outside this family is UnknownKeyword (in expand and expand_all).
#[test]
fn req_dsl_014_ext_b_unknown_keyword_storm_flying_test() {
    let r = reg();
    for id in ["STORM", "FLYING", "TEST_NOT_A_KEYWORD", "absorb", ""] {
        assert_eq!(
            r.expand(&inst(IID, id, None)),
            Err(KeywordError::UnknownKeyword(id.to_owned())),
            "{id:?}"
        );
        let all = r.expand_all(&[inst(IID, "BATTLE_CRY", None), inst(IID, id, None)]);
        assert_eq!(all, Err(KeywordError::UnknownKeyword(id.to_owned())));
    }
}

// =============================================================================================
// 7. Per-keyword semantic checks (REQ-DSL-014; the CR rule of each in its doc comment)
// =============================================================================================

/// Two different values of `n` give different expansions, each carrying its value.
fn assert_n_shown(id: &str, kind: &str) {
    let row = row_of(id);
    let e37 = ex(id, Some(with_param(row, "n", json!(37))));
    let e41 = ex(id, Some(with_param(row, "n", json!(41))));
    assert_ne!(e37, e41, "{id}: n = 37 and n = 41 differ");
    assert!(
        of_kind(&e37, kind).iter().any(|a| has_number(a, 37)),
        "{id}: a {kind} carries n = 37: {}",
        aj(&e37)
    );
    assert!(
        of_kind(&e41, kind).iter().any(|a| has_number(a, 41)),
        "{id}: a {kind} carries n = 41"
    );
}

/// Two different costs give different expansions; a `kind` ability carries the given cost.
fn assert_cost_shown(id: &str, kind: &str) {
    let row = row_of(id);
    for c in [mana_cost("{3}"), life_cost(7)] {
        let e = ex(id, Some(with_param(row, "cost", c.clone())));
        assert!(
            any_has_cost(&of_kind(&e, kind), &c),
            "{id}: a {kind} carries the cost {c}: {}",
            aj(&e)
        );
    }
    assert_ne!(
        ex(id, Some(with_param(row, "cost", mana_cost("{3}")))),
        ex(id, Some(with_param(row, "cost", life_cost(7)))),
        "{id}: different costs, different expansions"
    );
}

/// Two instances give twice the `kind` abilities of one (each triggers / applies separately).
fn assert_each_separately(id: &str, kind: &str) {
    let r = reg();
    let p = required_params(row_of(id));
    let one = expand_ok(&r, &inst("test.card.a1", id, p.clone()));
    let two = r
        .expand_all(&[
            inst("test.card.a1", id, p.clone()),
            inst("test.card.a2", id, p),
        ])
        .expect("two instances expand");
    assert!(count_kind(&one, kind) >= 1, "{id}: one {kind}");
    assert_eq!(
        count_kind(&two, kind),
        2 * count_kind(&one, kind),
        "{id}: each instance has its own {kind}"
    );
}

fn assert_text(id: &str, e: &Expansion, needle: &str) {
    assert!(
        has_text(&aj(e), needle),
        "{id}: the expansion names {needle:?}: {}",
        aj(e)
    );
}

/// REQ-DSL-014 (CR 702.64a "prevent N of that damage", 702.64c "each applies separately"):
/// the REPLACEMENT carries N, different N differ, it concerns damage, two instances give two.
#[test]
fn req_dsl_014_absorb_cr_702_64_n_damage_each_separately() {
    assert_n_shown("ABSORB", R);
    assert_text("ABSORB", &ex_row(row_of("ABSORB")), "damage");
    assert_each_separately("ABSORB", R);
}

/// REQ-DSL-014 (CR 702.65a "[Cost]: You may exchange this permanent with an Aura card"): the
/// ACTIVATED carries the cost and the expansion names an Aura.
#[test]
fn req_dsl_014_aura_swap_cr_702_65_cost_aura() {
    assert_cost_shown("AURA_SWAP", A);
    assert_text("AURA_SWAP", &ex_row(row_of("AURA_SWAP")), "aura");
}

/// REQ-DSL-014 (CR 702.67a "[Cost]: Attach this Fortification to target land you control",
/// 702.67c "any of its fortify abilities may be used"): the ACTIVATED carries the cost, names a
/// land, and each instance gives its own ACTIVATED.
#[test]
fn req_dsl_014_fortify_cr_702_67_cost_land_each_usable() {
    assert_cost_shown("FORTIFY", A);
    assert_text("FORTIFY", &ex_row(row_of("FORTIFY")), "land");
    assert_each_separately("FORTIFY", A);
}

/// REQ-DSL-014 (CR 702.68a "Whenever this creature attacks and isn't blocked, it gets +N/+0",
/// 702.68b "each triggers separately"): the TRIGGERED carries N; two instances, two triggers.
#[test]
fn req_dsl_014_frenzy_cr_702_68_n_unblocked_each_triggers() {
    assert_n_shown("FRENZY", T);
    assert_text("FRENZY", &ex_row(row_of("FRENZY")), "unblocked");
    assert_each_separately("FRENZY", T);
}

/// REQ-DSL-014 (CR 702.69a "When you cast this spell, copy it for each permanent that was put
/// into a graveyard from the battlefield this turn", 702.69b "each triggers separately";
/// 702.40a storm counts spells instead): a TRIGGERED that copies, two instances two triggers,
/// and it differs from STORM's expansion (what is counted differs).
#[test]
fn req_dsl_014_gravestorm_cr_702_69_copy_trigger_differs_from_storm() {
    let e = ex_row(row_of("GRAVESTORM"));
    assert!(count_kind(&e, T) >= 1, "GRAVESTORM: a TRIGGERED");
    assert_text("GRAVESTORM", &e, "copy");
    assert_each_separately("GRAVESTORM", T);
    let storm = KeywordRegistry::with_triggers()
        .expand(&inst(IID, "STORM", None))
        .expect("STORM expands in the trigger family");
    assert_ne!(
        aj(&e),
        aj(&storm),
        "GRAVESTORM must count permanents put into a graveyard, not spells cast (702.69a)"
    );
}

/// REQ-DSL-014 (CR 702.70a "that player gets N poison counters", 702.70b "each triggers
/// separately"): the TRIGGERED carries N and names poison; two instances, two triggers.
#[test]
fn req_dsl_014_poisonous_cr_702_70_n_poison_each_triggers() {
    assert_n_shown("POISONOUS", T);
    assert_text("POISONOUS", &ex_row(row_of("POISONOUS")), "poison");
    assert_each_separately("POISONOUS", T);
}

/// REQ-DSL-014 (CR 702.71a "[Cost], Sacrifice this permanent: Search your library"): the
/// ACTIVATED carries the cost and a sacrifice.
#[test]
fn req_dsl_014_transfigure_cr_702_71_cost_sacrifice() {
    assert_cost_shown("TRANSFIGURE", A);
    let e = ex_row(row_of("TRANSFIGURE"));
    assert!(
        of_kind(&e, A).iter().any(|a| has_text(a, "sacrifice")),
        "TRANSFIGURE: the ACTIVATED includes the sacrifice: {}",
        aj(&e)
    );
}

/// REQ-DSL-014 (CR 702.72a "Champion represents two triggered abilities ... exile another
/// [object] you control"): at least two TRIGGERED, the quality is carried, different qualities
/// differ, and it exiles.
#[test]
fn req_dsl_014_champion_cr_702_72_two_triggers_quality() {
    let ea = ex("CHAMPION", Some(json!({"quality": quality_a()})));
    let eb = ex("CHAMPION", Some(json!({"quality": quality_b()})));
    assert!(
        count_kind(&ea, T) >= 2,
        "CHAMPION: two TRIGGERED: {}",
        aj(&ea)
    );
    assert_ne!(ea, eb, "CHAMPION: different qualities differ");
    // R10 correction (tester brief R2-test.md requirement 7: "do not assert node field names the
    // brief does not give"): CR 702.72a "sacrifice it unless you exile another [object] you
    // control" makes the selector "[quality], not this, controlled by you", so the whole
    // quality selector cannot appear verbatim; its predicate does.
    let qa = quality_pred(&quality_a());
    assert!(
        of_kind(&ea, T).iter().any(|a| has_value(a, &qa)),
        "CHAMPION: a TRIGGERED carries the quality predicate: {}",
        aj(&ea)
    );
    assert_text("CHAMPION", &ea, "exile");
}

/// REQ-DSL-014 (CR 702.75a "look at the top N cards of your library. Exile one of them face
/// down"): the TRIGGERED carries N, different N differ, and it exiles.
#[test]
fn req_dsl_014_hideaway_cr_702_75_n_exile() {
    assert_n_shown("HIDEAWAY", T);
    assert_text("HIDEAWAY", &ex_row(row_of("HIDEAWAY")), "exile");
}

/// REQ-DSL-014 (CR 702.76a "You may pay [cost] rather than pay this spell's mana cost"): the
/// STATIC carries the cost; different costs differ.
#[test]
fn req_dsl_014_prowl_cr_702_76_static_alternative_cost() {
    assert_cost_shown("PROWL", S);
}

/// REQ-DSL-014 (CR 702.77a "[Cost], Discard this card: Put N +1/+1 counters on target
/// creature"): the ACTIVATED carries both N and the cost, names +1/+1 counters and a discard.
#[test]
fn req_dsl_014_reinforce_cr_702_77_n_and_cost() {
    assert_n_shown("REINFORCE", A);
    assert_cost_shown("REINFORCE", A);
    let e = ex_row(row_of("REINFORCE"));
    assert_text("REINFORCE", &e, "+1/+1");
    assert_text("REINFORCE", &e, "discard");
}

/// REQ-DSL-014 (CR 702.78a "tap two untapped creatures you control" additional cost and a
/// copy trigger; 702.78b "each is paid separately and triggers based on its own payment"):
/// each instance gives its own STATIC and TRIGGERED; it names a tap and a copy.
#[test]
fn req_dsl_014_conspire_cr_702_78_each_paid_and_triggers_separately() {
    assert_each_separately("CONSPIRE", S);
    assert_each_separately("CONSPIRE", T);
    let e = ex_row(row_of("CONSPIRE"));
    assert_text("CONSPIRE", &e, "tap");
    assert_text("CONSPIRE", &e, "copy");
}

/// REQ-DSL-014 (CR 702.81a "You may cast this card from your graveyard by discarding a land
/// card as an additional cost"): the STATIC names a land and the graveyard.
#[test]
fn req_dsl_014_retrace_cr_702_81_land_graveyard() {
    let e = ex_row(row_of("RETRACE"));
    assert!(
        of_kind(&e, S)
            .iter()
            .any(|a| has_text(a, "land") && has_text(a, "graveyard")),
        "RETRACE: a STATIC names a land card and the graveyard: {}",
        aj(&e)
    );
}

/// REQ-DSL-014 (CR 702.82a "you may sacrifice any number of creatures ... enters with N +1/+1
/// counters", 702.82c "Devour [quality] N"): the REPLACEMENT carries N, names a sacrifice and
/// +1/+1 counters; the optional quality is carried and changes the expansion.
#[test]
fn req_dsl_014_devour_cr_702_82_n_quality_sacrifice() {
    assert_n_shown("DEVOUR", R);
    let plain = ex("DEVOUR", Some(json!({"n": 2})));
    // R10 correction (R2-test.md requirement 7: "do not assert node field names the brief does
    // not give"): the CR 702.82a sacrifice is an object key of the MODIFY_EVENT set (the DSL has
    // no node that performs an instruction alongside ENTERS), not a string value.
    assert!(
        names_text(&aj(&plain), "sacrifice"),
        "DEVOUR: the expansion names a sacrifice: {}",
        aj(&plain)
    );
    assert_text("DEVOUR", &plain, "+1/+1");
    let q = ex("DEVOUR", Some(json!({"n": 2, "quality": quality_b()})));
    assert_ne!(plain, q, "DEVOUR [quality] differs from DEVOUR");
    // R10 correction (same clause; CR 702.82a, 702.82c "Devour [quality] N"): the quality is
    // folded into AND[IS_PERMANENT, <quality predicate>, CONTROLLED_BY CONTROLLER], so the
    // quality's canonical predicate (not the whole selector) appears in the REPLACEMENT.
    let qb = quality_pred(&quality_b());
    assert!(
        of_kind(&q, R).iter().any(|a| has_value(a, &qb)),
        "DEVOUR: the REPLACEMENT carries the quality predicate: {}",
        aj(&q)
    );
}

/// REQ-DSL-014 (CR 702.84a "Return this card from your graveyard to the battlefield. It gains
/// haste. Exile it at the beginning of the next end step"): the ACTIVATED carries the cost and
/// the expansion names haste and exile.
#[test]
fn req_dsl_014_unearth_cr_702_84_cost_haste_exile() {
    assert_cost_shown("UNEARTH", A);
    let e = ex_row(row_of("UNEARTH"));
    assert_text("UNEARTH", &e, "haste");
    assert_text("UNEARTH", &e, "exile");
}

/// REQ-DSL-014 (CR 702.87a "[Cost]: Put a level counter on this permanent"): the ACTIVATED
/// carries the cost and names a level counter.
#[test]
fn req_dsl_014_level_up_cr_702_87_cost_level_counter() {
    assert_cost_shown("LEVEL_UP", A);
    let e = ex_row(row_of("LEVEL_UP"));
    assert!(
        of_kind(&e, A).iter().any(|a| has_text(a, "level")),
        "LEVEL_UP: the ACTIVATED puts a level counter: {}",
        aj(&e)
    );
}

/// REQ-DSL-014 (CR 702.88a "exile it and, at the beginning of your next upkeep, you may cast
/// this card from exile", 702.88c redundant): non-empty, names exile; two instances with
/// different ids give the first instance's abilities only.
#[test]
fn req_dsl_014_rebound_cr_702_88_exile_redundant() {
    let r = reg();
    let e = ex_row(row_of("REBOUND"));
    assert!(!e.abilities.is_empty());
    assert_text("REBOUND", &e, "exile");
    let one = expand_ok(&r, &inst("test.card.a1", "REBOUND", None));
    let three = r
        .expand_all(&[
            inst("test.card.a1", "REBOUND", None),
            inst("test.card.a2", "REBOUND", Some(json!({}))),
            inst("test.card.a3", "REBOUND", None),
        ])
        .expect("expands");
    assert_eq!(three.abilities, one.abilities, "REBOUND: redundant");
}

/// REQ-DSL-014 (CR 702.89a "If enchanted permanent would be destroyed, instead remove all
/// damage marked on it and destroy this Aura"): a REPLACEMENT about destruction; independent.
#[test]
fn req_dsl_014_umbra_armor_cr_702_89_destroy_replacement() {
    let e = ex_row(row_of("UMBRA_ARMOR"));
    assert!(
        of_kind(&e, R).iter().any(|a| has_text(a, "destroy")),
        "UMBRA_ARMOR: the REPLACEMENT replaces a destruction: {}",
        aj(&e)
    );
    assert_each_separately("UMBRA_ARMOR", R);
}

/// REQ-DSL-014 (CR 702.91a "Whenever this creature attacks, each other attacking creature gets
/// +1/+0", 702.91b "each triggers separately"): an attack TRIGGERED; two instances, two.
#[test]
fn req_dsl_014_battle_cry_cr_702_91_attack_each_triggers() {
    let e = ex_row(row_of("BATTLE_CRY"));
    assert!(
        of_kind(&e, T).iter().any(|a| has_text(a, "attack")),
        "BATTLE_CRY: an attack trigger: {}",
        aj(&e)
    );
    assert_each_separately("BATTLE_CRY", T);
}

/// REQ-DSL-014 (CR 702.92a "create a 0/0 black Augmented Germ creature token, then attach this
/// Equipment to it"): the TRIGGERED names the Augmented Germ token.
#[test]
fn req_dsl_014_living_weapon_cr_702_92_germ_token() {
    let e = ex_row(row_of("LIVING_WEAPON"));
    let t = of_kind(&e, T);
    assert!(
        t.iter()
            .any(|a| has_text(a, "Germ") && has_text(a, "Augmented")),
        "LIVING_WEAPON: the trigger creates an Augmented Germ: {}",
        aj(&e)
    );
}

/// REQ-DSL-014 (CR 702.94a "static ability linked to a triggered ability ... cast it by paying
/// [cost] rather than its mana cost"): STATIC and TRIGGERED; the cost is carried; different
/// costs differ.
#[test]
fn req_dsl_014_miracle_cr_702_94_cost_static_and_trigger() {
    let row = row_of("MIRACLE");
    for c in [mana_cost("{3}"), life_cost(7)] {
        let e = ex("MIRACLE", Some(with_param(row, "cost", c.clone())));
        assert!(count_kind(&e, S) >= 1 && count_kind(&e, T) >= 1);
        assert!(
            any_has_cost(&[aj(&e)], &c),
            "MIRACLE carries the cost {c}: {}",
            aj(&e)
        );
    }
    assert_ne!(
        ex("MIRACLE", Some(json!({"cost": mana_cost("{3}")}))),
        ex("MIRACLE", Some(json!({"cost": life_cost(7)})))
    );
}

/// REQ-DSL-014 (CR 702.95a "Soulbond is a keyword that represents two triggered abilities ...
/// When this creature enters ... Whenever another creature you control enters"): two TRIGGERED
/// enters triggers.
#[test]
fn req_dsl_014_soulbond_cr_702_95_two_enters_triggers() {
    let e = ex_row(row_of("SOULBOND"));
    let t = of_kind(&e, T);
    assert!(t.len() >= 2, "SOULBOND: two TRIGGERED: {}", aj(&e));
    assert!(
        t.iter().filter(|a| has_text(a, "enter")).count() >= 2,
        "SOULBOND: both trigger on entering: {}",
        aj(&e)
    );
}

/// REQ-DSL-014 (CR 702.97a "[Cost], Exile this card from your graveyard: Put a number of +1/+1
/// counters equal to the power of the card you exiled on target creature"): the ACTIVATED
/// carries the cost, an exile and +1/+1 counters.
#[test]
fn req_dsl_014_scavenge_cr_702_97_cost_exile_counters() {
    assert_cost_shown("SCAVENGE", A);
    let e = ex_row(row_of("SCAVENGE"));
    let a = of_kind(&e, A);
    assert!(
        a.iter()
            .any(|x| has_text(x, "exile") && has_text(x, "+1/+1")),
        "SCAVENGE: exile cost and +1/+1 counters in the ACTIVATED: {}",
        aj(&e)
    );
}

/// REQ-DSL-014 (CR 702.98a "Unleash is a keyword that represents two static abilities ... enter
/// with an additional +1/+1 counter ... can't block as long as it has a +1/+1 counter"): at
/// least two abilities, naming +1/+1 counters and blocking.
#[test]
fn req_dsl_014_unleash_cr_702_98_two_abilities_counter_block() {
    let e = ex_row(row_of("UNLEASH"));
    assert!(e.abilities.len() >= 2, "UNLEASH: two abilities: {}", aj(&e));
    assert_text("UNLEASH", &e, "+1/+1");
    assert_text("UNLEASH", &e, "block");
}

/// REQ-DSL-014 (CR 702.99a "It represents two abilities. The first is a spell ability ... The
/// second is a static ability ... you may exile this card encoded on a creature you control"):
/// a SPELL and at least two abilities; it names exile.
#[test]
fn req_dsl_014_cipher_cr_702_99_spell_and_static_exile() {
    let e = ex_row(row_of("CIPHER"));
    assert!(count_kind(&e, P) >= 1, "CIPHER: a SPELL ability");
    assert!(e.abilities.len() >= 2, "CIPHER: two abilities: {}", aj(&e));
    assert_text("CIPHER", &e, "exile");
}

// =============================================================================================
// Self-check of the test inputs (REQ-DSL-014): independent of the family under test
// =============================================================================================

/// REQ-DSL-014: the inputs these tests treat as valid really are valid DSL values (the costs
/// and qualities decode), the CR file holds every table heading and its 702.64a..702.99c
/// sub-rules, the vocab holds every id, and the wrong values really are wrong for the DSL.
#[test]
fn req_dsl_014_ext_b_all_keywords_test_inputs_are_sound() {
    for c in [mana_cost("{2}"), mana_cost("{3}"), life_cost(7)] {
        let _ = canon_cost(&c);
    }
    for q in [quality_a(), quality_b()] {
        let _ = canon_quality(&q);
    }
    assert_ne!(canon_quality(&quality_a()), canon_quality(&quality_b()));
    let rules = cr_rule_numbers();
    for sub in [
        "702.64a", "702.64c", "702.82c", "702.88c", "702.99c", "113.2c",
    ] {
        assert!(in_cr(&rules, sub), "{sub} in the CR file");
    }
    let vocab = vocab_names();
    for row in TABLE {
        assert!(in_cr(&rules, row.cr_ref), "{}", row.cr_ref);
        assert!(vocab.contains_key(row.id), "{}", row.id);
    }
    for w in wrong_values("cost") {
        assert!(serde_json::from_value::<CostAST>(w.clone()).is_err(), "{w}");
    }
    for w in wrong_values("quality") {
        assert!(
            serde_json::from_value::<ObjectSelectorAST>(w.clone()).is_err(),
            "{w}"
        );
    }
}
