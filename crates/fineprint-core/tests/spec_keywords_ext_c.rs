// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the keyword macros of family R3, CR 702.101 to 702.136 (REQ-DSL-014,
//! REQ-DOC-001, REQ-NFR-008; determinism R3). Black-box: written from the #76 FP-074 family R3
//! Independent Tester brief (its interface table and pinned public API) and the CR 2026-11-06
//! text only; nothing here reads the implementation.
//!
//! CR rules covered: 702.101 (extort), 702.102 (fuse), 702.104 (tribute), 702.105 (dethrone),
//! 702.107 (outlast), 702.110 (exploit), 702.112 (renown), 702.113 (awaken), 702.115 (ingest),
//! 702.116 (myriad), 702.117 (surge), 702.119 (emerge), 702.121 (melee), 702.122 (crew),
//! 702.123 (fabricate), 702.125 (undaunted), 702.127 (aftermath), 702.128 (embalm),
//! 702.129 (eternalize), 702.131 (ascend), 702.133 (jump-start), 702.135 (afterlife),
//! 702.136 (riot); multiple instances CR 113.2c. Deferred (no macro): 702.106 (hidden agenda),
//! 702.124 (partner).
//!
//! Nothing here is card data (R5): ability ids are invented (`test.card.a0`), costs and
//! qualities are bare DSL wire forms.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_core::keywords::{
    EXT_C_IDS, Expansion, KeywordError, KeywordMacro, KeywordRegistry, Multiplicity, register_ext_c,
};
use fineprint_dsl::ability::{AbilityAST, AbilityBase, CostAST, KeywordInstanceAST, Trigger};
use fineprint_dsl::expr::ObjectSelectorAST;
use serde_json::{Map, Value, json};

// ---------------------------------------------------------------------------------------------
// The interface table of the brief
// ---------------------------------------------------------------------------------------------

/// The value shape of a declared parameter (brief: PARAMETER NAME CONVENTION).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum P {
    /// `n`: a non-negative JSON integer, 1..=2^53-1.
    N,
    /// `cost`: one CostAST object.
    Cost,
    /// `quality`: one ObjectSelectorAST.
    Quality,
}

/// One row of the interface table.
struct Row {
    id: &'static str,
    cr_ref: &'static str,
    /// `(name, required, shape)`.
    params: &'static [(&'static str, bool, P)],
    /// The ability kinds the expansion must contain (`AbilityAST::kind` strings); empty = "any".
    kinds: &'static [&'static str],
    redundant: bool,
}

const S: &str = "STATIC";
const T: &str = "TRIGGERED";
const A: &str = "ACTIVATED";
const R: &str = "REPLACEMENT";
const SP: &str = "SPELL";

const NONE: &[(&str, bool, P)] = &[];
const N_REQ: &[(&str, bool, P)] = &[("n", true, P::N)];
const COST_REQ: &[(&str, bool, P)] = &[("cost", true, P::Cost)];

/// The table, in ascending id order (brief: INTERFACE TABLE).
const TABLE: [Row; 23] = [
    // CR 702.135a-b.
    Row {
        id: "AFTERLIFE",
        cr_ref: "702.135",
        params: N_REQ,
        kinds: &[T],
        redundant: false,
    },
    // CR 702.127a.
    Row {
        id: "AFTERMATH",
        cr_ref: "702.127",
        params: NONE,
        kinds: &[S],
        redundant: false,
    },
    // CR 702.131a-d.
    Row {
        id: "ASCEND",
        cr_ref: "702.131",
        params: NONE,
        kinds: &[],
        redundant: false,
    },
    // CR 702.113a-b.
    Row {
        id: "AWAKEN",
        cr_ref: "702.113",
        params: &[("n", true, P::N), ("cost", true, P::Cost)],
        kinds: &[S, SP],
        redundant: false,
    },
    // CR 702.122a-e.
    Row {
        id: "CREW",
        cr_ref: "702.122",
        params: &[("n", true, P::N), ("perTurn", false, P::N)],
        kinds: &[A],
        redundant: false,
    },
    // CR 702.105a-b.
    Row {
        id: "DETHRONE",
        cr_ref: "702.105",
        params: NONE,
        kinds: &[T],
        redundant: false,
    },
    // CR 702.128a-b.
    Row {
        id: "EMBALM",
        cr_ref: "702.128",
        params: COST_REQ,
        kinds: &[A],
        redundant: false,
    },
    // CR 702.119a-c.
    Row {
        id: "EMERGE",
        cr_ref: "702.119",
        params: &[("cost", true, P::Cost), ("quality", false, P::Quality)],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.129a.
    Row {
        id: "ETERNALIZE",
        cr_ref: "702.129",
        params: COST_REQ,
        kinds: &[A],
        redundant: false,
    },
    // CR 702.110a-b.
    Row {
        id: "EXPLOIT",
        cr_ref: "702.110",
        params: NONE,
        kinds: &[T],
        redundant: false,
    },
    // CR 702.101a-b.
    Row {
        id: "EXTORT",
        cr_ref: "702.101",
        params: NONE,
        kinds: &[T],
        redundant: false,
    },
    // CR 702.123a-b.
    Row {
        id: "FABRICATE",
        cr_ref: "702.123",
        params: N_REQ,
        kinds: &[T],
        redundant: false,
    },
    // CR 702.102a-d.
    Row {
        id: "FUSE",
        cr_ref: "702.102",
        params: NONE,
        kinds: &[S],
        redundant: false,
    },
    // CR 702.115a-b.
    Row {
        id: "INGEST",
        cr_ref: "702.115",
        params: NONE,
        kinds: &[T],
        redundant: false,
    },
    // CR 702.133a.
    Row {
        id: "JUMP_START",
        cr_ref: "702.133",
        params: NONE,
        kinds: &[S],
        redundant: false,
    },
    // CR 702.121a-b.
    Row {
        id: "MELEE",
        cr_ref: "702.121",
        params: NONE,
        kinds: &[T],
        redundant: false,
    },
    // CR 702.116a-b.
    Row {
        id: "MYRIAD",
        cr_ref: "702.116",
        params: NONE,
        kinds: &[T],
        redundant: false,
    },
    // CR 702.107a.
    Row {
        id: "OUTLAST",
        cr_ref: "702.107",
        params: COST_REQ,
        kinds: &[A],
        redundant: false,
    },
    // CR 702.112a-c.
    Row {
        id: "RENOWN",
        cr_ref: "702.112",
        params: N_REQ,
        kinds: &[T],
        redundant: false,
    },
    // CR 702.136a-b.
    Row {
        id: "RIOT",
        cr_ref: "702.136",
        params: NONE,
        kinds: &[R],
        redundant: false,
    },
    // CR 702.117a.
    Row {
        id: "SURGE",
        cr_ref: "702.117",
        params: COST_REQ,
        kinds: &[S],
        redundant: false,
    },
    // CR 702.104a-b.
    Row {
        id: "TRIBUTE",
        cr_ref: "702.104",
        params: N_REQ,
        kinds: &[R],
        redundant: false,
    },
    // CR 702.125a-c (702.125c: each instance applies; cumulative, not redundant).
    Row {
        id: "UNDAUNTED",
        cr_ref: "702.125",
        params: NONE,
        kinds: &[S],
        redundant: false,
    },
];

/// The synthetic instance ability id of the brief.
const AID: &str = "test.card.a0";
/// A second synthetic instance ability id.
const AID2: &str = "test.card.a1";
/// 2^53 - 1, the largest accepted `n`.
const MAX_N: u64 = (1u64 << 53) - 1;

fn row(id: &str) -> &'static Row {
    TABLE
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("{id} is not a table row"))
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The registry under test: an empty registry plus family R3 only.
fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::new();
    register_ext_c(&mut r).unwrap_or_else(|e| panic!("register_ext_c: {e:?}"));
    r
}

/// The macro `id` of the registry under test.
fn mac(r: &KeywordRegistry, id: &str) -> KeywordMacro {
    *r.get(id)
        .unwrap_or_else(|| panic!("{id} is registered by register_ext_c"))
}

/// A keyword instance (brief pattern): `params` is a JSON object or `None` (absent).
fn inst(aid: &str, keyword: &str, params: Option<Value>) -> KeywordInstanceAST {
    let mut k = KeywordInstanceAST::new(AbilityBase::new(aid), keyword);
    k.params = params.map(|v| match v {
        Value::Object(m) => m.into_iter().collect::<BTreeMap<String, Value>>(),
        other => panic!("params must be an object, got {other}"),
    });
    k
}

/// A mana cost object (CostAST wire form).
fn mana_cost(text: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": text})
}

/// A life cost object (CostAST wire form).
fn life_cost(n: i64) -> Value {
    json!({"cost": "PAY_LIFE", "amount": {"LITERAL": n}})
}

/// The first test cost.
fn cost_a() -> Value {
    mana_cost("{2}{W}")
}

/// A second, different test cost.
fn cost_b() -> Value {
    life_cost(3)
}

/// A synthetic quality: a creature on the battlefield.
fn quality_a() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}

/// A second synthetic quality: an artifact.
fn quality_b() -> Value {
    json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}})
}

/// A valid value of shape `p`.
fn valid_value(p: P) -> Value {
    match p {
        P::N => json!(2),
        P::Cost => cost_a(),
        P::Quality => quality_a(),
    }
}

/// Wrong-typed values of shape `p` (brief req 3: a string for a count, a number for a cost ...).
fn wrong_values(p: P) -> Vec<Value> {
    match p {
        P::N => vec![
            json!("2"),
            json!(-1),
            json!(1.5),
            json!(true),
            json!(null),
            json!([2]),
            json!({"LITERAL": 2}),
        ],
        P::Cost => vec![
            json!(3),
            json!("{2}{W}"),
            json!(true),
            json!(null),
            json!({"cost": "TEST_NOT_A_COST"}),
            json!({"cost": "PAY_LIFE", "amount": {"LITERAL": 1.5}}),
        ],
        P::Quality => vec![json!(3), json!(true), json!(null), json!({"pred": 7})],
    }
}

/// The params with every required param of `id` (valid values); `None` when it has none.
fn required_params(id: &str) -> Option<Value> {
    let r = row(id);
    let mut m = Map::new();
    for (name, required, p) in r.params {
        if *required {
            m.insert((*name).to_owned(), valid_value(*p));
        }
    }
    if m.is_empty() {
        None
    } else {
        Some(Value::Object(m))
    }
}

/// Expands `id` with `params` at `aid`; panics with the error.
fn expand_at(aid: &str, id: &str, params: Option<Value>) -> Expansion {
    reg()
        .expand(&inst(aid, id, params.clone()))
        .unwrap_or_else(|e| panic!("{id} {params:?} should expand: {e:?}"))
}

/// Expands `id` with its required params at [`AID`].
fn expand(id: &str) -> Expansion {
    expand_at(AID, id, required_params(id))
}

/// Expands `id` with its required params overridden by `extra`.
fn expand_with(id: &str, extra: &[(&str, Value)]) -> Expansion {
    let mut m = match required_params(id) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    for (k, v) in extra {
        m.insert((*k).to_owned(), v.clone());
    }
    expand_at(AID, id, Some(Value::Object(m)))
}

/// The expansion of `id` with `extra`, or its error.
fn try_with(id: &str, extra: &[(&str, Value)]) -> Result<Expansion, KeywordError> {
    let mut m = match required_params(id) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    for (k, v) in extra {
        m.insert((*k).to_owned(), v.clone());
    }
    reg().expand(&inst(AID, id, Some(Value::Object(m))))
}

/// The JSON of the whole expansion's abilities.
fn ej(e: &Expansion) -> Value {
    serde_json::to_value(&e.abilities).expect("the abilities serialize")
}

/// The kind strings of the expansion's abilities.
fn kinds(e: &Expansion) -> BTreeSet<&'static str> {
    e.abilities.iter().map(AbilityAST::kind).collect()
}

/// Whether `v` contains `needle` anywhere (equal JSON).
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

/// Whether `v` contains the integer `n` anywhere (bare or inside a value expression).
fn has_number(v: &Value, n: u64) -> bool {
    match v {
        Value::Number(x) => x.as_u64() == Some(n),
        Value::Object(m) => m.values().any(|x| has_number(x, n)),
        Value::Array(a) => a.iter().any(|x| has_number(x, n)),
        _ => false,
    }
}

/// Asserts the serialised expansion contains the cost `cost` (raw or as the DSL re-encodes it).
fn assert_has_cost(e: &Expansion, cost: &Value, what: &str) {
    let v = ej(e);
    let canonical = serde_json::from_value::<CostAST>(cost.clone())
        .ok()
        .and_then(|c| serde_json::to_value(c).ok());
    let found = has_value(&v, cost) || canonical.as_ref().is_some_and(|c| has_value(&v, c));
    assert!(found, "{what}: the expansion carries the cost {cost}: {v}");
}

/// Asserts the expansion has no TRIGGERED and no ACTIVATED ability.
fn assert_no_trigger_or_activation(e: &Expansion, what: &str) {
    let k = kinds(e);
    assert!(!k.contains(T), "{what}: no TRIGGERED ability: {k:?}");
    assert!(!k.contains(A), "{what}: no ACTIVATED ability: {k:?}");
}

/// Asserts at least one TRIGGERED ability is a "when/whenever" EVENT trigger.
fn assert_event_trigger(e: &Expansion, what: &str) {
    let t = e.triggered();
    assert!(!t.is_empty(), "{what}: a TRIGGERED ability");
    assert!(
        t.iter().any(|t| matches!(t.trigger, Trigger::Event(_))),
        "{what}: a when/whenever (EVENT) trigger"
    );
}

/// Asserts expand_all of two instances of `id` yields twice the TRIGGERED abilities of one
/// ("each triggers separately").
fn assert_each_triggers_separately(id: &str) {
    let one = expand(id);
    let two = reg()
        .expand_all(&[
            inst(AID, id, required_params(id)),
            inst(AID2, id, required_params(id)),
        ])
        .unwrap_or_else(|e| panic!("{id} x2: {e:?}"));
    assert!(!one.triggered().is_empty(), "{id}: triggers");
    assert_eq!(
        two.triggered().len(),
        2 * one.triggered().len(),
        "{id}: each instance triggers separately"
    );
}

/// Asserts two different `n` give different expansions and each carries its `n`.
fn assert_n_observable(id: &str) {
    let e7 = expand_with(id, &[("n", json!(7))]);
    let e11 = expand_with(id, &[("n", json!(11))]);
    assert!(has_number(&ej(&e7), 7), "{id}: n = 7 appears: {}", ej(&e7));
    assert!(
        has_number(&ej(&e11), 11),
        "{id}: n = 11 appears: {}",
        ej(&e11)
    );
    assert_ne!(e7, e11, "{id}: different n, different expansions");
}

/// Asserts two different costs give different expansions and each carries its cost.
fn assert_cost_observable(id: &str) {
    let ea = expand_with(id, &[("cost", cost_a())]);
    let eb = expand_with(id, &[("cost", cost_b())]);
    assert_has_cost(&ea, &cost_a(), id);
    assert_has_cost(&eb, &cost_b(), id);
    assert_ne!(ea, eb, "{id}: different costs, different expansions");
}

/// The rule numbers in cr-cache/rules.txt (the first token of each line, without a trailing dot).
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
            .filter(|t| t.starts_with(|c: char| c.is_ascii_digit()))
            .map(|t| t.trim_end_matches('.').to_owned())
            .collect(),
    )
}

/// True when `rule` is in the CR cache, or when the cache is absent (existence check skipped).
fn in_cr(rules: &Option<BTreeSet<String>>, rule: &str) -> bool {
    rules.as_ref().is_none_or(|r| r.contains(rule))
}

/// The vocab.json keywordAbilities names by id.
fn vocab_names() -> BTreeMap<String, String> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../fineprint-dsl/data/vocab.json"
    );
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let v: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {path}: {e}"));
    v.get("keywordAbilities")
        .and_then(Value::as_array)
        .expect("vocab.json keywordAbilities is an array")
        .iter()
        .filter_map(|k| {
            Some((
                k.get("id")?.as_str()?.to_owned(),
                k.get("name")?.as_str()?.to_owned(),
            ))
        })
        .collect()
}

/// REQ-DSL-014: the test's own cost and quality values (used for every keyword with a `cost`
/// or `quality`) are valid DSL wire forms, and its wrong-typed cost and quality values are not,
/// so the parameter tests below test the macros and not the fixtures.
#[test]
fn req_dsl_014_ext_c_all_keywords_fixture_values_decode() {
    for c in [cost_a(), cost_b()] {
        assert!(
            serde_json::from_value::<CostAST>(c.clone()).is_ok(),
            "{c} is a CostAST"
        );
    }
    for q in [quality_a(), quality_b()] {
        assert!(
            serde_json::from_value::<ObjectSelectorAST>(q.clone()).is_ok(),
            "{q} is an ObjectSelectorAST"
        );
    }
    for c in wrong_values(P::Cost) {
        assert!(
            serde_json::from_value::<CostAST>(c.clone()).is_err(),
            "{c} is not a CostAST"
        );
    }
    for q in wrong_values(P::Quality) {
        assert!(
            serde_json::from_value::<ObjectSelectorAST>(q.clone()).is_err(),
            "{q} is not an ObjectSelectorAST"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 1. Registration (REQ-DSL-014)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014: EXT_C_IDS is exactly the table (ascending, no duplicates); every id of the table
/// (CR 702.101 to 702.136, without 702.106 and 702.124) is registered; r.ids() is ascending.
#[test]
fn req_dsl_014_ext_c_all_keywords_registered_and_ids_exact() {
    let table: Vec<&str> = TABLE.iter().map(|r| r.id).collect();
    let mut sorted = table.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted, table,
        "the test table itself is ascending and distinct"
    );
    assert_eq!(EXT_C_IDS, table.as_slice(), "EXT_C_IDS equals the table");
    let r = reg();
    for id in &table {
        assert!(r.get(id).is_some(), "{id} registered");
    }
    let ids = r.ids();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "r.ids() ascending");
    assert_eq!(ids, table, "register_ext_c registers exactly the table");
    let via_iter: Vec<&str> = r.iter().map(|m| m.id).collect();
    assert_eq!(via_iter, table, "r.iter() in ascending id order");
}

/// REQ-DSL-014: the deferred HIDDEN_AGENDA (CR 702.106) and PARTNER (CR 702.124) have no macro.
#[test]
fn req_dsl_014_ext_c_hidden_agenda_and_partner_not_registered() {
    let r = reg();
    for id in ["HIDDEN_AGENDA", "PARTNER"] {
        assert!(r.get(id).is_none(), "{id} is deferred");
        assert!(!EXT_C_IDS.contains(&id), "{id} not in EXT_C_IDS");
    }
}

/// REQ-DSL-014: registering family R3 twice fails with DuplicateMacro naming a table id.
#[test]
fn req_dsl_014_ext_c_register_twice_is_duplicate_macro() {
    let mut r = reg();
    match register_ext_c(&mut r) {
        Err(KeywordError::DuplicateMacro(id)) => {
            assert!(
                EXT_C_IDS.contains(&id.as_str()),
                "duplicate {id} is a table id"
            );
        }
        other => panic!("second register_ext_c: expected DuplicateMacro, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// 2. Metadata (REQ-DSL-014, REQ-DOC-001)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014, REQ-DOC-001: id, cr_ref (the table heading, CR 702.101 to 702.136), cr_rules
/// (non-empty, existing CR rules, under cr_ref) and the vocab name of every macro.
#[test]
fn req_dsl_014_ext_c_every_keyword_metadata_matches_cr_and_vocab() {
    let rules = cr_rule_numbers();
    let names = vocab_names();
    let r = reg();
    for row in &TABLE {
        let m = mac(&r, row.id);
        assert_eq!(m.id, row.id, "{}: id", row.id);
        assert_eq!(m.cr_ref, row.cr_ref, "{}: cr_ref", row.id);
        assert!(in_cr(&rules, row.cr_ref), "{}: heading exists", row.id);
        assert!(!m.cr_rules.is_empty(), "{}: cr_rules non-empty", row.id);
        for rule in m.cr_rules {
            assert!(
                in_cr(&rules, rule),
                "{}: cr_rules entry {rule} exists in cr-cache/rules.txt",
                row.id
            );
            let rest = rule.strip_prefix(m.cr_ref).unwrap_or_else(|| {
                panic!("{}: cr_rules entry {rule} starts with {}", row.id, m.cr_ref)
            });
            assert!(
                rest.chars().all(|c| c.is_ascii_lowercase()),
                "{}: {rule} is a sub-rule of {}",
                row.id,
                m.cr_ref
            );
        }
        let want = names
            .get(row.id)
            .unwrap_or_else(|| panic!("{} is a vocab.json keyword ability", row.id));
        assert_eq!(m.name, want, "{}: vocab name", row.id);
    }
}

// ---------------------------------------------------------------------------------------------
// 3. Parameters (REQ-DSL-014; untrusted params R12)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014: every keyword's declared params (name, required) equal the table.
#[test]
fn req_dsl_014_ext_c_every_keyword_declares_table_params() {
    let r = reg();
    for row in &TABLE {
        let m = mac(&r, row.id);
        let got: BTreeSet<(&str, bool)> = m.params.iter().map(|p| (p.name, p.required)).collect();
        let want: BTreeSet<(&str, bool)> = row.params.iter().map(|(n, q, _)| (*n, *q)).collect();
        assert_eq!(got, want, "{}: declared params", row.id);
        assert_eq!(m.params.len(), row.params.len(), "{}: no repeats", row.id);
    }
}

/// REQ-DSL-014: with all required params every keyword expands to non-empty abilities containing
/// the table's kinds, with ids "<instance id>.k0..." in order.
#[test]
fn req_dsl_014_ext_c_every_keyword_expands_to_table_kinds() {
    for row in &TABLE {
        let e = expand(row.id);
        assert!(!e.abilities.is_empty(), "{}: non-empty expansion", row.id);
        let got = kinds(&e);
        for k in row.kinds {
            assert!(got.contains(k), "{}: contains {k}; got {got:?}", row.id);
        }
        for (i, a) in e.abilities.iter().enumerate() {
            assert_eq!(
                a.base().ability_id,
                format!("{AID}.k{i}"),
                "{}: ability {i} id",
                row.id
            );
        }
    }
}

/// REQ-DSL-014: the optional EMERGE quality (CR 702.119b) expands too, with the table kinds.
#[test]
fn req_dsl_014_ext_c_emerge_with_optional_quality_expands() {
    let e = expand_with("EMERGE", &[("quality", quality_a())]);
    assert!(kinds(&e).contains(S), "EMERGE from [quality]: STATIC");
}

/// REQ-DSL-014: omitting each required param in turn is MissingParam naming it.
#[test]
fn req_dsl_014_ext_c_every_keyword_missing_required_param() {
    let r = reg();
    for row in &TABLE {
        for (name, required, _) in row.params.iter().filter(|p| p.1) {
            assert!(*required);
            let Some(Value::Object(mut m)) = required_params(row.id) else {
                panic!("{}: has required params", row.id);
            };
            m.remove(*name);
            let got = r.expand(&inst(AID, row.id, Some(Value::Object(m))));
            assert_eq!(
                got,
                Err(KeywordError::MissingParam {
                    keyword: row.id.to_owned(),
                    param: (*name).to_owned()
                }),
                "{}: missing {name}",
                row.id
            );
        }
        // Absent params entirely: the first required param is missing.
        if let Some((first, _, _)) = row.params.iter().find(|p| p.1) {
            let got = r.expand(&inst(AID, row.id, None));
            assert!(
                matches!(got, Err(KeywordError::MissingParam { ref param, .. }) if row.params.iter().any(|p| p.1 && p.0 == param)),
                "{}: no params -> MissingParam (first declared {first}): {got:?}",
                row.id
            );
        }
    }
}

/// REQ-DSL-014: an undeclared param is UnknownParam naming it.
#[test]
fn req_dsl_014_ext_c_every_keyword_unknown_param() {
    for row in &TABLE {
        let got = try_with(row.id, &[("test_extra", json!(1))]);
        assert_eq!(
            got,
            Err(KeywordError::UnknownParam {
                keyword: row.id.to_owned(),
                param: "test_extra".to_owned()
            }),
            "{}: undeclared param",
            row.id
        );
    }
}

/// REQ-DSL-014, R12: a wrong-typed value for every declared param is BadParam naming it.
#[test]
fn req_dsl_014_ext_c_every_keyword_wrong_typed_param_is_bad_param() {
    for row in &TABLE {
        for (name, _, p) in row.params {
            for bad in wrong_values(*p) {
                match try_with(row.id, &[(name, bad.clone())]) {
                    Err(KeywordError::BadParam { keyword, param, .. }) => {
                        assert_eq!(keyword, row.id, "{}: keyword", row.id);
                        assert_eq!(param, *name, "{}: param for {bad}", row.id);
                    }
                    other => panic!(
                        "{}: {name} = {bad}: expected BadParam, got {other:?}",
                        row.id
                    ),
                }
            }
        }
    }
}

/// REQ-DSL-014: every `n` (AFTERLIFE, AWAKEN, CREW, FABRICATE, RENOWN, TRIBUTE) rejects 0 and
/// 2^53 and accepts 1 and 2^53-1.
#[test]
fn req_dsl_014_ext_c_n_keywords_bounds_afterlife_awaken_crew_fabricate_renown_tribute() {
    let n_ids: Vec<&str> = TABLE
        .iter()
        .filter(|r| r.params.iter().any(|p| p.2 == P::N))
        .map(|r| r.id)
        .collect();
    assert_eq!(
        n_ids,
        [
            "AFTERLIFE",
            "AWAKEN",
            "CREW",
            "FABRICATE",
            "RENOWN",
            "TRIBUTE"
        ]
    );
    for id in n_ids {
        for bad in [0u64, MAX_N + 1] {
            match try_with(id, &[("n", json!(bad))]) {
                Err(KeywordError::BadParam { param, .. }) => assert_eq!(param, "n", "{id}"),
                other => panic!("{id}: n = {bad}: expected BadParam, got {other:?}"),
            }
        }
        for good in [1u64, MAX_N] {
            let e = try_with(id, &[("n", json!(good))])
                .unwrap_or_else(|e| panic!("{id}: n = {good} accepted: {e:?}"));
            assert!(!e.abilities.is_empty(), "{id}: n = {good}: non-empty");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 4. Multiplicity (REQ-DSL-014; CR 113.2c)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014: every keyword's multiplicity equals the table (all Independent).
#[test]
fn req_dsl_014_ext_c_every_keyword_multiplicity_matches_table() {
    let r = reg();
    for row in &TABLE {
        let want = if row.redundant {
            Multiplicity::Redundant
        } else {
            Multiplicity::Independent
        };
        assert_eq!(mac(&r, row.id).multiplicity, want, "{}", row.id);
    }
}

/// REQ-DSL-014, CR 113.2c: expand_all of two identical instances (same ability id): Redundant =>
/// one instance's abilities; Independent => both, in input order.
#[test]
fn req_dsl_014_ext_c_every_keyword_two_identical_instances() {
    let r = reg();
    for row in &TABLE {
        let k = inst(AID, row.id, required_params(row.id));
        let one = r.expand(&k).unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
        let two = r
            .expand_all(&[k.clone(), k.clone()])
            .unwrap_or_else(|e| panic!("{} x2: {e:?}", row.id));
        let mut want = one.abilities.clone();
        if !row.redundant {
            want.extend(one.abilities.clone());
        }
        assert_eq!(two.abilities, want, "{}: two identical instances", row.id);
    }
}

/// REQ-DSL-014, CR 113.2c: two instances (ids a0, a1, same params): Independent => the abilities
/// of a0 then of a1, each with its own "<instance id>.k<N>" ids from k0.
#[test]
fn req_dsl_014_ext_c_every_keyword_two_instances_ids_in_input_order() {
    let r = reg();
    for row in &TABLE {
        let a = inst(AID, row.id, required_params(row.id));
        let b = inst(AID2, row.id, required_params(row.id));
        let ea = r.expand(&a).unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
        let eb = r.expand(&b).unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
        let both = r
            .expand_all(&[a, b])
            .unwrap_or_else(|e| panic!("{} x2: {e:?}", row.id));
        let mut want = ea.abilities.clone();
        want.extend(eb.abilities.clone());
        assert_eq!(both.abilities, want, "{}: input order", row.id);
        let ids: Vec<String> = both
            .abilities
            .iter()
            .map(|x| x.base().ability_id.clone())
            .collect();
        let mut want_ids: Vec<String> = (0..ea.abilities.len())
            .map(|i| format!("{AID}.k{i}"))
            .collect();
        want_ids.extend((0..eb.abilities.len()).map(|i| format!("{AID2}.k{i}")));
        assert_eq!(ids, want_ids, "{}: ability ids", row.id);
    }
}

// ---------------------------------------------------------------------------------------------
// 5. Determinism and robustness (R3, R7, R12)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014, R3: expanding the same instance twice (and from two registries) is equal, and
/// the expansions serialize to identical JSON.
#[test]
fn req_dsl_014_ext_c_every_keyword_expansion_is_deterministic() {
    let r1 = reg();
    let r2 = reg();
    for row in &TABLE {
        let k = inst(AID, row.id, required_params(row.id));
        let a = r1
            .expand(&k)
            .unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
        let b = r1
            .expand(&k)
            .unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
        let c = r2
            .expand(&k)
            .unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
        assert_eq!(a, b, "{}: same registry", row.id);
        assert_eq!(a, c, "{}: fresh registry", row.id);
        assert_eq!(ej(&a), ej(&c), "{}: same JSON", row.id);
    }
}

/// A deterministic SplitMix64 generator (fixed seeds, no wall clock; R3, R7).
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
    /// A random JSON value of nesting depth at most `depth` (<= 64).
    fn json(&mut self, depth: u32) -> Value {
        let top = if depth == 0 { 10 } else { 13 };
        match self.below(top) {
            0 => Value::Null,
            1 => Value::Bool(self.below(2) == 0),
            2 => json!(self.below(2000) as i64 - 1000),
            3 => json!(u64::MAX - self.below(4)),
            4 => json!(i64::MIN + self.below(4) as i64),
            5 => json!([MAX_N, MAX_N + 1, 0u64, 1u64][self.below(4) as usize]),
            6 => serde_json::from_str(["1.5", "1e308", "-0.0", "2.0"][self.below(4) as usize])
                .expect("float literal"),
            7 => json!(
                [
                    "",
                    "n",
                    "SELF",
                    "PAY_MANA",
                    "{2}{W}",
                    "IS_CREATURE",
                    "\u{0}",
                    "\u{1F600}"
                ][self.below(8) as usize]
            ),
            8 => [cost_a(), cost_b(), quality_a(), quality_b()][self.below(4) as usize].clone(),
            9 => Value::Object(Map::new()),
            10 => {
                // A deep chain up to `depth` levels.
                let d = self.below(u64::from(depth) + 1);
                let mut v = self.json(0);
                for _ in 0..d {
                    v = if self.below(2) == 0 {
                        json!([v])
                    } else {
                        json!({"cost": v})
                    };
                }
                v
            }
            11 => Value::Array((0..self.below(4)).map(|_| self.json(depth - 1)).collect()),
            _ => {
                const KEYS: [&str; 10] = [
                    "cost", "mana", "amount", "LITERAL", "pred", "zones", "value", "name", "op",
                    "n",
                ];
                let mut m = Map::new();
                for _ in 0..self.below(4) {
                    let k = KEYS[self.below(KEYS.len() as u64) as usize];
                    m.insert(k.to_owned(), self.json(depth - 1));
                }
                Value::Object(m)
            }
        }
    }
}

/// REQ-DSL-014, R12: random JSON (depth up to 64) as every param of every macro, alone or with
/// the other params valid, never panics; errors are BadParam / UnknownParam / MissingParam.
#[test]
fn req_dsl_014_ext_c_every_keyword_random_params_never_panic() {
    let r = reg();
    for seed in [0x7601u64, 0x7602, 0xdead_7676, 0x0c0c_0303] {
        let mut g = Gen(seed);
        for _ in 0..40 {
            for row in &TABLE {
                // Each declared param random, the others valid.
                for (name, _, _) in row.params {
                    let depth = g.below(65) as u32;
                    let v = g.json(depth);
                    let k = {
                        let mut m = match required_params(row.id) {
                            Some(Value::Object(m)) => m,
                            _ => Map::new(),
                        };
                        m.insert((*name).to_owned(), v);
                        inst(AID, row.id, Some(Value::Object(m)))
                    };
                    check_outcome(&r, &k);
                }
                // Every declared param random at once, plus sometimes a junk key.
                let mut m = Map::new();
                for (name, _, _) in row.params {
                    if g.below(4) != 0 {
                        let depth = g.below(65) as u32;
                        m.insert((*name).to_owned(), g.json(depth));
                    }
                }
                if g.below(5) == 0 {
                    m.insert("test_junk".to_owned(), g.json(3));
                }
                check_outcome(&r, &inst(AID, row.id, Some(Value::Object(m))));
            }
        }
    }
}

/// Expands `k`; an error must be a parameter error for `k`'s keyword; Ok must be deterministic.
fn check_outcome(r: &KeywordRegistry, k: &KeywordInstanceAST) {
    match r.expand(k) {
        Ok(e) => {
            assert_eq!(r.expand(k), Ok(e), "{}: deterministic", k.keyword);
        }
        Err(
            KeywordError::BadParam { keyword, .. }
            | KeywordError::UnknownParam { keyword, .. }
            | KeywordError::MissingParam { keyword, .. },
        ) => assert_eq!(keyword, k.keyword),
        Err(other) => panic!("{}: unexpected error {other:?}", k.keyword),
    }
}

// ---------------------------------------------------------------------------------------------
// 6. Unknown keyword (REQ-DSL-014)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014: ids outside family R3 (deferred CR 702.106, 702.124, another family, invented)
/// are UnknownKeyword in the family-only registry.
#[test]
fn req_dsl_014_ext_c_unknown_keyword_outside_family() {
    let r = reg();
    for id in [
        "HIDDEN_AGENDA",
        "PARTNER",
        "FLYING",
        "TEST_NOT_A_KEYWORD",
        "",
    ] {
        assert_eq!(
            r.expand(&inst(AID, id, None)),
            Err(KeywordError::UnknownKeyword(id.to_owned())),
            "{id}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 7. Per-keyword semantic checks (REQ-DSL-014)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014, CR 702.101a-b: extort is a "whenever" trigger; each instance triggers separately.
#[test]
fn req_dsl_014_ext_c_extort_event_trigger_each_triggers_separately() {
    assert_event_trigger(&expand("EXTORT"), "EXTORT");
    assert_each_triggers_separately("EXTORT");
}

/// REQ-DSL-014, CR 702.102a: fuse is a static ability; no trigger, no activated ability.
#[test]
fn req_dsl_014_ext_c_fuse_static_only() {
    assert_no_trigger_or_activation(&expand("FUSE"), "FUSE");
}

/// REQ-DSL-014, CR 702.104a: tribute N carries N; different N differ; it is static (as the
/// creature enters), not triggered or activated.
#[test]
fn req_dsl_014_ext_c_tribute_n_observable_not_triggered() {
    assert_n_observable("TRIBUTE");
    assert_no_trigger_or_activation(&expand("TRIBUTE"), "TRIBUTE");
}

/// REQ-DSL-014, CR 702.105a-b: dethrone is a "whenever ... attacks" trigger; each instance
/// triggers separately.
#[test]
fn req_dsl_014_ext_c_dethrone_event_trigger_each_triggers_separately() {
    assert_event_trigger(&expand("DETHRONE"), "DETHRONE");
    assert_each_triggers_separately("DETHRONE");
}

/// REQ-DSL-014, CR 702.107a: outlast "[Cost], {T}:" carries the given cost and the tap symbol
/// in its activated ability; different costs differ.
#[test]
fn req_dsl_014_ext_c_outlast_cost_and_tap_in_activated() {
    assert_cost_observable("OUTLAST");
    let e = expand("OUTLAST");
    let act = e.activated();
    assert!(!act.is_empty(), "OUTLAST: ACTIVATED");
    let tap = json!({"cost": "TAP_SOURCE"});
    assert!(
        act.iter().any(|a| {
            let v = serde_json::to_value(a).expect("serializes");
            has_value(&v, &tap) && has_value(&v, &cost_a())
        }),
        "OUTLAST: an activated ability costs [cost] and {{T}}: {}",
        ej(&e)
    );
}

/// REQ-DSL-014, CR 702.110a: exploit is a "when ... enters" trigger; the sacrifice is not an
/// activation.
#[test]
fn req_dsl_014_ext_c_exploit_event_trigger_not_activated() {
    let e = expand("EXPLOIT");
    assert_event_trigger(&e, "EXPLOIT");
    assert!(!kinds(&e).contains(A), "EXPLOIT: no ACTIVATED ability");
}

/// REQ-DSL-014, CR 702.112a,c: renown N is a "when" trigger carrying N; different N differ;
/// each instance triggers separately.
#[test]
fn req_dsl_014_ext_c_renown_n_observable_event_trigger() {
    assert_event_trigger(&expand("RENOWN"), "RENOWN");
    assert_n_observable("RENOWN");
    assert_each_triggers_separately("RENOWN");
}

/// REQ-DSL-014, CR 702.113a: awaken N—[cost] carries both N and the cost; different N and
/// different costs give different expansions.
#[test]
fn req_dsl_014_ext_c_awaken_n_and_cost_observable() {
    assert_n_observable("AWAKEN");
    assert_cost_observable("AWAKEN");
    let e = expand("AWAKEN");
    assert!(!kinds(&e).contains(A), "AWAKEN: not an activated ability");
}

/// REQ-DSL-014, CR 702.115a-b: ingest is a "whenever" trigger; each instance triggers
/// separately.
#[test]
fn req_dsl_014_ext_c_ingest_event_trigger_each_triggers_separately() {
    assert_event_trigger(&expand("INGEST"), "INGEST");
    assert_each_triggers_separately("INGEST");
}

/// REQ-DSL-014, CR 702.116a-b: myriad is a "whenever ... attacks" trigger; each instance
/// triggers separately.
#[test]
fn req_dsl_014_ext_c_myriad_event_trigger_each_triggers_separately() {
    assert_event_trigger(&expand("MYRIAD"), "MYRIAD");
    assert_each_triggers_separately("MYRIAD");
}

/// REQ-DSL-014, CR 702.117a: surge [cost] carries its cost; it is static (not activated or
/// triggered); different costs differ.
#[test]
fn req_dsl_014_ext_c_surge_cost_observable_static() {
    assert_cost_observable("SURGE");
    assert_no_trigger_or_activation(&expand("SURGE"), "SURGE");
}

/// REQ-DSL-014, CR 702.119a-b: emerge [cost] carries its cost; "emerge from [quality]" carries
/// the quality and differs from plain emerge; both are static.
#[test]
fn req_dsl_014_ext_c_emerge_cost_and_quality_observable() {
    assert_cost_observable("EMERGE");
    let plain = expand("EMERGE");
    let from_a = expand_with("EMERGE", &[("quality", quality_a())]);
    let from_b = expand_with("EMERGE", &[("quality", quality_b())]);
    // The macro may combine the quality with "permanent" and other conditions (CR 702.119b
    // "sacrificing a [quality] permanent"), so only a quality with no zone filter is required
    // to appear verbatim; quality A shows up through the differences below.
    assert!(
        has_value(&ej(&from_b), &quality_b()),
        "EMERGE from [quality]: the quality appears: {}",
        ej(&from_b)
    );
    assert!(
        !has_value(&ej(&plain), &quality_b()),
        "plain EMERGE does not carry the quality"
    );
    assert_ne!(plain, from_a, "EMERGE: quality changes the expansion");
    assert_ne!(from_a, from_b, "EMERGE: different qualities differ");
    assert_no_trigger_or_activation(&plain, "EMERGE");
    assert_no_trigger_or_activation(&from_a, "EMERGE from [quality]");
}

/// REQ-DSL-014, CR 702.121a-b: melee is a "whenever ... attacks" trigger; each instance
/// triggers separately.
#[test]
fn req_dsl_014_ext_c_melee_event_trigger_each_triggers_separately() {
    assert_event_trigger(&expand("MELEE"), "MELEE");
    assert_each_triggers_separately("MELEE");
}

/// REQ-DSL-014, CR 702.122a: crew N is an activated ability carrying N; different N differ; its
/// cost taps other creatures, not the Vehicle itself ({T} is not part of the cost).
#[test]
fn req_dsl_014_ext_c_crew_n_observable_no_tap_symbol() {
    assert_n_observable("CREW");
    let e = expand("CREW");
    let act = e.activated();
    assert!(!act.is_empty(), "CREW: ACTIVATED");
    let tap = json!({"cost": "TAP_SOURCE"});
    for a in act {
        let v = serde_json::to_value(a).expect("serializes");
        assert!(!has_value(&v, &tap), "CREW: no {{T}} in the cost: {v}");
    }
}

/// REQ-DSL-014, CR 702.123a-b: fabricate N is a "when ... enters" trigger carrying N; each
/// instance triggers separately.
#[test]
fn req_dsl_014_ext_c_fabricate_n_observable_each_triggers_separately() {
    assert_event_trigger(&expand("FABRICATE"), "FABRICATE");
    assert_n_observable("FABRICATE");
    assert_each_triggers_separately("FABRICATE");
}

/// REQ-DSL-014, CR 702.125a,c: undaunted is static; with multiple instances "each of them
/// applies", so two instances give twice the static abilities of one.
#[test]
fn req_dsl_014_ext_c_undaunted_static_cumulative() {
    let one = expand("UNDAUNTED");
    assert_no_trigger_or_activation(&one, "UNDAUNTED");
    let two = reg()
        .expand_all(&[inst(AID, "UNDAUNTED", None), inst(AID2, "UNDAUNTED", None)])
        .expect("UNDAUNTED x2");
    assert_eq!(
        two.abilities.len(),
        2 * one.abilities.len(),
        "UNDAUNTED: each instance applies"
    );
}

/// REQ-DSL-014, CR 702.127a: aftermath represents static abilities only; no trigger, no
/// activated ability.
#[test]
fn req_dsl_014_ext_c_aftermath_static_only() {
    assert_no_trigger_or_activation(&expand("AFTERMATH"), "AFTERMATH");
}

/// REQ-DSL-014, CR 702.128a: embalm [cost] is an activated ability carrying the cost; different
/// costs differ; with the same cost it differs from eternalize (CR 702.129a: different token).
#[test]
fn req_dsl_014_ext_c_embalm_cost_observable_differs_from_eternalize() {
    assert_cost_observable("EMBALM");
    let em = expand("EMBALM");
    let et = expand("ETERNALIZE");
    assert_ne!(ej(&em), ej(&et), "EMBALM and ETERNALIZE expand differently");
}

/// REQ-DSL-014, CR 702.129a: eternalize [cost] is an activated ability carrying the cost; the
/// token is 4/4, so 4 appears in the expansion.
#[test]
fn req_dsl_014_ext_c_eternalize_cost_observable_four_four() {
    assert_cost_observable("ETERNALIZE");
    let e = expand("ETERNALIZE");
    assert!(
        e.activated()
            .iter()
            .any(|a| has_value(&serde_json::to_value(a).expect("serializes"), &cost_a())),
        "ETERNALIZE: the activated ability carries the cost"
    );
    assert!(
        has_number(&ej(&e), 4),
        "ETERNALIZE: 4/4 appears: {}",
        ej(&e)
    );
}

/// REQ-DSL-014, CR 702.131a-b: ascend is a spell ability or a static ability, never a trigger
/// or an activated ability.
#[test]
fn req_dsl_014_ext_c_ascend_not_triggered_or_activated() {
    assert_no_trigger_or_activation(&expand("ASCEND"), "ASCEND");
}

/// REQ-DSL-014, CR 702.133a: jump-start represents two static abilities; no trigger, no
/// activated ability.
#[test]
fn req_dsl_014_ext_c_jump_start_static_only() {
    assert_no_trigger_or_activation(&expand("JUMP_START"), "JUMP_START");
}

/// REQ-DSL-014, CR 702.135a-b: afterlife N is a "when" trigger carrying N; different N differ;
/// each instance triggers separately.
#[test]
fn req_dsl_014_ext_c_afterlife_n_observable_each_triggers_separately() {
    assert_event_trigger(&expand("AFTERLIFE"), "AFTERLIFE");
    assert_n_observable("AFTERLIFE");
    assert_each_triggers_separately("AFTERLIFE");
}

/// REQ-DSL-014, CR 702.136a-b: riot is static (no trigger, no activated ability); multiple
/// instances each work separately, so two instances give twice the abilities of one.
#[test]
fn req_dsl_014_ext_c_riot_static_each_works_separately() {
    let one = expand("RIOT");
    assert_no_trigger_or_activation(&one, "RIOT");
    let two = reg()
        .expand_all(&[inst(AID, "RIOT", None), inst(AID2, "RIOT", None)])
        .expect("RIOT x2");
    assert_eq!(
        two.replacements().len(),
        2 * one.replacements().len(),
        "RIOT: each instance works separately"
    );
}
