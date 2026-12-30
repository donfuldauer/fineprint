// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests of keyword family R5 (REQ-DSL-014, REQ-DOC-001, REQ-NFR-008; SRS 14.7): the
//! seventeen macros EXHAUST (CR 702.177), MAX_SPEED (702.178), START_YOUR_ENGINES (702.179),
//! MOBILIZE (702.181), JOB_SELECT (702.182), TIERED (702.183), STATION (702.184), INFINITY
//! (702.186), MAYHEM (702.187), WEB_SLINGING (702.188), FIREBENDING (702.189), SNEAK (702.190),
//! PARADIGM (702.192), POWER_UP (702.193), TEAMWORK (702.194), STORIED (702.195) and BEAM_ME_UP
//! (702.196): registration, metadata against the CR text and the vocabulary, parameters,
//! multiplicity (CR 113.2c), determinism (R3), hostile-params robustness (R12) and one
//! CR-derived semantic check per keyword.
//!
//! Black-box: written from the #76 FP-074 R5 Independent Tester brief (its interface table and
//! the CR 2026-11-06 text it quotes) only; the implementation was not read. Synthetic ability ids
//! only (R5). No `.pzl` scenario: no engine consumer of these macros exists yet (brief, "SCOPE
//! RULES"). Property tests are seeded deterministic `SplitMix64` loops (no wall clock, R7).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_core::keywords::{
    EXT_E_IDS, Expansion, KeywordError, KeywordRegistry, Multiplicity, ParamKind, register_ext_e,
};
use fineprint_dsl::ability::{AbilityAST, AbilityBase, CostAST, KeywordInstanceAST};
use serde_json::{Map, Value, json};

/// 2^53 - 1, the largest accepted `n`.
const MAX_N: u64 = (1u64 << 53) - 1;

/// The id of the instance every test expands (synthetic, R5).
const INST: &str = "test.card.a0";

// =============================================================================================
// The interface table (brief, "INTERFACE TABLE")
// =============================================================================================

/// One row of the interface table.
struct Row {
    /// Keyword id.
    id: &'static str,
    /// CR heading rule.
    cr_ref: &'static str,
    /// Declared params: (name, required).
    params: &'static [(&'static str, bool)],
    /// Ability kinds the expansion must contain.
    kinds: &'static [&'static str],
    /// Whether the multiplicity is Redundant (none in this table).
    redundant: bool,
}

const S: &str = "STATIC";
const T: &str = "TRIGGERED";
const A: &str = "ACTIVATED";
const R: &str = "REPLACEMENT";
const P: &str = "SPELL";

/// The table, ascending by id.
const TABLE: [Row; 17] = [
    // CR 702.196a: two static abilities, the second a leave-the-stack replacement.
    Row {
        id: "BEAM_ME_UP",
        cr_ref: "702.196",
        params: &[("cost", true)],
        kinds: &[S, R],
        redundant: false,
    },
    // CR 702.177a: "[Cost]: [Effect]. Activate only once."
    Row {
        id: "EXHAUST",
        cr_ref: "702.177",
        params: &[("cost", true), ("effect", true)],
        kinds: &[A],
        redundant: false,
    },
    // CR 702.189a: "Whenever this creature attacks, add N {R}."
    Row {
        id: "FIREBENDING",
        cr_ref: "702.189",
        params: &[("n", true)],
        kinds: &[T],
        redundant: false,
    },
    // CR 702.186a-b: a static ability granting [ability] while harnessed.
    Row {
        id: "INFINITY",
        cr_ref: "702.186",
        params: &[("ability", true)],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.182a: "When this Equipment enters, ..."
    Row {
        id: "JOB_SELECT",
        cr_ref: "702.182",
        params: &[],
        kinds: &[T],
        redundant: false,
    },
    // CR 702.178a: "As long as your speed is 4, this object has '[Ability].'"
    Row {
        id: "MAX_SPEED",
        cr_ref: "702.178",
        params: &[("ability", true)],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.187a-c: static, in the graveyard; with (187b) or without (187c) a cost.
    Row {
        id: "MAYHEM",
        cr_ref: "702.187",
        params: &[("cost", false)],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.181a: "Whenever this creature attacks, create N 1/1 red Warrior creature tokens."
    Row {
        id: "MOBILIZE",
        cr_ref: "702.181",
        params: &[("n", true)],
        kinds: &[T],
        redundant: false,
    },
    // CR 702.192a: "Paradigm represents two spell abilities".
    Row {
        id: "PARADIGM",
        cr_ref: "702.192",
        params: &[],
        kinds: &[P],
        redundant: false,
    },
    // CR 702.193a: "[Cost]: [Effect]. ... Activate this ability only once."
    Row {
        id: "POWER_UP",
        cr_ref: "702.193",
        params: &[("cost", true), ("effect", false), ("ability", false)],
        kinds: &[A],
        redundant: false,
    },
    // CR 702.190a: static, alternative cost while on the stack.
    Row {
        id: "SNEAK",
        cr_ref: "702.190",
        params: &[("cost", true)],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.179a: "Start your engines! is a static ability."
    Row {
        id: "START_YOUR_ENGINES",
        cr_ref: "702.179",
        params: &[],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.184a: "Station is an activated ability."
    Row {
        id: "STATION",
        cr_ref: "702.184",
        params: &[],
        kinds: &[A],
        redundant: false,
    },
    // CR 702.195a: "Storied is a static ability."
    Row {
        id: "STORIED",
        cr_ref: "702.195",
        params: &[],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.194a: static, optional additional cost while on the stack.
    Row {
        id: "TEAMWORK",
        cr_ref: "702.194",
        params: &[("n", true)],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.183a: static, on the stack; additional cost tied to the chosen mode.
    Row {
        id: "TIERED",
        cr_ref: "702.183",
        params: &[],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.188a: static, alternative cost while on the stack.
    Row {
        id: "WEB_SLINGING",
        cr_ref: "702.188",
        params: &[("cost", true)],
        kinds: &[S],
        redundant: false,
    },
];

// =============================================================================================
// Helpers
// =============================================================================================

/// The registry under test: an empty registry plus `register_ext_e` only.
fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::new();
    register_ext_e(&mut r).expect("register_ext_e on an empty registry");
    r
}

/// A keyword instance with ability id `id` and the given params (None = no params member).
fn inst(id: &str, keyword: &str, params: Option<BTreeMap<String, Value>>) -> KeywordInstanceAST {
    let mut k = KeywordInstanceAST::new(AbilityBase::new(id), keyword);
    k.params = params;
    k
}

/// A params map from `(name, value)` pairs.
fn map(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

/// One CostAST object (brief, "PARAMETER NAME CONVENTION").
fn cost_a() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{2}{U}"})
}

/// A second, different cost.
fn cost_b() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{5}"})
}

/// One AbilityAST object (a synthetic keyword ability).
fn ability_a() -> Value {
    json!({"abilityId": "test.granted.a0", "kind": "KEYWORD", "keyword": "FLYING"})
}

/// A second, different ability.
fn ability_b() -> Value {
    json!({"abilityId": "test.granted.a0", "kind": "KEYWORD", "keyword": "VIGILANCE"})
}

/// A non-empty array of Instruction objects.
fn effect_a() -> Value {
    json!([{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}}])
}

/// A second, different effect.
fn effect_b() -> Value {
    json!([{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 2}}])
}

/// A valid value for parameter `name`.
fn valid(param: &str) -> Value {
    match param {
        "cost" => cost_a(),
        "n" => json!(3),
        "ability" => ability_a(),
        "effect" => effect_a(),
        other => panic!("no valid value for param {other}"),
    }
}

/// A value of the wrong JSON type for parameter `name`.
fn wrong_type(param: &str) -> Value {
    match param {
        "cost" | "ability" => json!(5),
        "n" => json!("3"),
        "effect" => json!("DRAW"),
        other => panic!("no wrong value for param {other}"),
    }
}

/// The params of `row` restricted to the required ones (None when there are none, so the
/// instance carries no params member).
fn required_params(row: &Row) -> Option<BTreeMap<String, Value>> {
    let m: BTreeMap<String, Value> = row
        .params
        .iter()
        .filter(|(_, req)| *req)
        .map(|(n, _)| ((*n).to_owned(), valid(n)))
        .collect();
    if m.is_empty() { None } else { Some(m) }
}

/// Every declared param of `row` with a valid value.
fn all_params(row: &Row) -> BTreeMap<String, Value> {
    if row.id == "POWER_UP" {
        let cost = cost_a();
        let body =
            json!({"kind":"ACTIVATED","abilityId":"test.power","cost":[cost],"effect":effect_a()});
        return map(&[("cost", cost), ("ability", body)]);
    }
    row.params
        .iter()
        .map(|(n, _)| ((*n).to_owned(), valid(n)))
        .collect()
}

/// Expands `keyword` with `params` on the instance [`INST`].
fn ex(keyword: &str, params: Option<BTreeMap<String, Value>>) -> Result<Expansion, KeywordError> {
    reg().expand(&inst(INST, keyword, params))
}

/// Expands, panicking with the keyword on error.
fn ok(keyword: &str, params: Option<BTreeMap<String, Value>>) -> Expansion {
    ex(keyword, params).unwrap_or_else(|e| panic!("{keyword}: expected Ok, got {e:?}"))
}

/// The serialised abilities.
fn json_of(e: &Expansion) -> Value {
    Value::Array(
        e.abilities
            .iter()
            .map(|a| serde_json::to_value(a).expect("an ability serialises"))
            .collect(),
    )
}

/// The `kind` of every ability, in order.
fn kinds(e: &Expansion) -> Vec<String> {
    e.abilities
        .iter()
        .map(|a| {
            serde_json::to_value(a).expect("serialises")["kind"]
                .as_str()
                .expect("kind is a string")
                .to_owned()
        })
        .collect()
}

/// Whether `needle` occurs anywhere inside `v` (as a whole value).
fn has_value(v: &Value, needle: &Value) -> bool {
    if v == needle {
        return true;
    }
    match v {
        Value::Array(a) => a.iter().any(|x| has_value(x, needle)),
        Value::Object(m) => m.values().any(|x| has_value(x, needle)),
        _ => false,
    }
}

/// Whether the string `s` occurs as a whole string value or key anywhere inside `v`.
fn has_string(v: &Value, s: &str) -> bool {
    match v {
        Value::String(x) => x == s,
        Value::Array(a) => a.iter().any(|x| has_string(x, s)),
        Value::Object(m) => m.iter().any(|(k, x)| k == s || has_string(x, s)),
        _ => false,
    }
}

/// Whether the integer `n` occurs anywhere inside `v`.
fn has_number(v: &Value, n: u64) -> bool {
    has_value(v, &json!(n))
}

/// The DSL's normal form of a cost (so the check survives harmless re-serialisation).
fn norm_cost(v: &Value) -> Value {
    let c: CostAST = serde_json::from_value(v.clone()).expect("fixture cost decodes");
    serde_json::to_value(&c).expect("cost serialises")
}

/// Whether `e` is `BadParam` for `keyword` / `param`.
fn is_bad(e: &KeywordError, keyword: &str, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { keyword: k, param: p, .. } if k == keyword && p == param)
}

/// Asserts the expansion is not empty, has no ACTIVATED and no SPELL ability: the CR calls the
/// keyword a static or triggered ability, which is never activated or a spell ability.
fn assert_not_activated_or_spell(e: &Expansion, what: &str) {
    let k = kinds(e);
    assert!(!k.is_empty(), "{what}: non-empty");
    assert!(
        !k.iter().any(|x| x == A || x == P),
        "{what}: no ACTIVATED or SPELL ability, got {k:?}"
    );
}

/// The kinds of `keyword`'s expansion with its required params contain `want`.
fn assert_has_kind(e: &Expansion, want: &str, what: &str) {
    let k = kinds(e);
    assert!(
        k.iter().any(|x| x == want),
        "{what}: contains {want}, got {k:?}"
    );
}

/// A cost keyword's expansion carries the cost passed, and a different cost gives a different
/// expansion.
fn assert_cost_carried(keyword: &str, extra: &[(&str, Value)]) {
    let mut pa = extra.to_vec();
    pa.push(("cost", cost_a()));
    let mut pb = extra.to_vec();
    pb.push(("cost", cost_b()));
    let ea = ok(keyword, Some(map(&pa)));
    let eb = ok(keyword, Some(map(&pb)));
    assert!(
        has_value(&json_of(&ea), &norm_cost(&cost_a())),
        "{keyword}: the expansion carries the cost passed: {}",
        json_of(&ea)
    );
    assert!(
        has_value(&json_of(&eb), &norm_cost(&cost_b())),
        "{keyword}: the expansion carries the second cost"
    );
    assert_ne!(
        ea, eb,
        "{keyword}: different costs give different expansions"
    );
}

/// An N keyword's expansion carries N, and different N give different expansions.
fn assert_n_carried(keyword: &str) {
    let e7 = ok(keyword, Some(map(&[("n", json!(7))])));
    let e9 = ok(keyword, Some(map(&[("n", json!(9))])));
    assert!(has_number(&json_of(&e7), 7), "{keyword}: N=7 appears");
    assert!(has_number(&json_of(&e9), 9), "{keyword}: N=9 appears");
    assert_ne!(e7, e9, "{keyword}: different N give different expansions");
}

/// An ability-wrapper keyword's expansion carries the granted ability, and a different ability
/// gives a different expansion.
fn assert_ability_carried(keyword: &str) {
    let ea = ok(keyword, Some(map(&[("ability", ability_a())])));
    let eb = ok(keyword, Some(map(&[("ability", ability_b())])));
    assert!(
        has_string(&json_of(&ea), "FLYING"),
        "{keyword}: the granted ability appears: {}",
        json_of(&ea)
    );
    assert!(
        has_string(&json_of(&eb), "VIGILANCE"),
        "{keyword}: the second granted ability appears"
    );
    assert_ne!(
        ea, eb,
        "{keyword}: different abilities give different expansions"
    );
}

/// SplitMix64, a seeded deterministic generator (R7: no wall clock).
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
    /// A random JSON value of nesting depth at most `depth`.
    fn json(&mut self, depth: u32) -> Value {
        let pick = if depth == 0 {
            self.below(6)
        } else {
            self.below(9)
        };
        match pick {
            0 => Value::Null,
            1 => Value::Bool(self.below(2) == 0),
            2 => {
                const EDGE: [i64; 6] = [0, 1, -1, i64::MIN, i64::MAX, 1 << 53];
                if self.below(2) == 0 {
                    json!(EDGE[self.below(6) as usize])
                } else {
                    json!(self.next())
                }
            }
            3 => {
                // A non-integer JSON number, built from text (no float type in this crate).
                let text = format!(
                    "-{}.{}e{}",
                    self.below(1000),
                    self.below(10),
                    self.below(40)
                );
                serde_json::from_str(&text).unwrap_or(Value::Null)
            }
            4 => {
                const STRS: [&str; 8] = [
                    "", "PAY_MANA", "{2}{U}", "KEYWORD", "DRAW", "STATIC", "\u{0}", "FLYING",
                ];
                json!(STRS[self.below(8) as usize])
            }
            5 => {
                // A near-valid object: a real shape with random members.
                let mut m = Map::new();
                m.insert("cost".into(), json!("PAY_MANA"));
                m.insert("kind".into(), json!("KEYWORD"));
                m.insert("op".into(), json!("DRAW"));
                m.insert("mana".into(), self.json(0));
                m.insert("abilityId".into(), self.json(0));
                Value::Object(m)
            }
            6 => Value::Array((0..self.below(4)).map(|_| self.json(depth - 1)).collect()),
            7 => {
                // A deep chain (depth up to 64).
                let d = self.below(u64::from(depth.min(64)) + 1);
                let mut v = self.json(0);
                for i in 0..d {
                    v = if i % 2 == 0 {
                        json!([v])
                    } else {
                        json!({"k": v})
                    };
                }
                v
            }
            _ => {
                let mut m = Map::new();
                const KEYS: [&str; 7] = ["cost", "kind", "op", "mana", "keyword", "count", "x"];
                for _ in 0..self.below(4) {
                    m.insert(
                        KEYS[self.below(7) as usize].to_owned(),
                        self.json(depth - 1),
                    );
                }
                Value::Object(m)
            }
        }
    }
}

// =============================================================================================
// 1. Registration (REQ-DSL-014)
// =============================================================================================

/// REQ-DSL-014 (CR 702.177-702.196, SRS 14.7): `EXT_E_IDS` equals the table's ids exactly,
/// ascending and distinct; `register_ext_e` on an empty registry registers exactly them; every
/// table id is present; `ids()` is ascending.
#[test]
fn req_dsl_014_ext_e_all_keywords_registered() {
    let want: Vec<&str> = TABLE.iter().map(|r| r.id).collect();
    assert_eq!(EXT_E_IDS.to_vec(), want, "EXT_E_IDS = the table's ids");
    let mut sorted = EXT_E_IDS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, EXT_E_IDS.to_vec(), "ascending, no duplicates");

    let r = reg();
    for row in &TABLE {
        assert!(r.get(row.id).is_some(), "{} registered", row.id);
    }
    let ids = r.ids();
    assert_eq!(ids, want, "the family registers exactly the table");
    let mut asc = ids.clone();
    asc.sort_unstable();
    assert_eq!(asc, ids, "ids() ascending");
    let iter_ids: Vec<&str> = r.iter().map(|m| m.id).collect();
    assert_eq!(iter_ids, ids, "iter() in ascending id order");
}

/// REQ-DSL-014: registering the family a second time is `DuplicateMacro` naming a table id.
#[test]
fn req_dsl_014_ext_e_all_keywords_register_twice_is_duplicate() {
    let mut r = reg();
    match register_ext_e(&mut r) {
        Err(KeywordError::DuplicateMacro(id)) => {
            assert!(
                EXT_E_IDS.contains(&id.as_str()),
                "duplicate {id} is a table id"
            );
        }
        other => panic!("expected DuplicateMacro, got {other:?}"),
    }
    // Each id alone already present is refused too.
    for row in &TABLE {
        let m = *reg().get(row.id).expect("registered");
        let mut one = KeywordRegistry::new();
        one.register(m).expect("first registration");
        assert!(
            matches!(
                register_ext_e(&mut one),
                Err(KeywordError::DuplicateMacro(_))
            ),
            "{}: register_ext_e with it present is DuplicateMacro",
            row.id
        );
    }
}

// =============================================================================================
// 2. Metadata (REQ-DSL-014, REQ-DOC-001)
// =============================================================================================

/// The rule numbers of `cr-cache/rules.txt` (headings without their trailing dot).
/// Returns `None` when the git-ignored cache is absent (only the rule-exists checks are then
/// skipped); with `FINEPRINT_REQUIRE_CR_CACHE=1` (the `cr` workflow's convention, docs/DECISIONS.md
/// "#15 FP-014") a missing cache is a failure.
fn cr_rules_in_cache() -> Option<BTreeSet<String>> {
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
            .filter_map(|l| {
                let l = l.trim_start_matches('\u{feff}').trim();
                let tok = l.split_whitespace().next()?;
                let tok = tok.trim_end_matches('.');
                (tok.starts_with(|c: char| c.is_ascii_digit()) && tok.contains('.'))
                    .then(|| tok.to_owned())
            })
            .collect(),
    )
}

/// True when `rule` is in the CR cache, or when the cache is absent (existence check skipped).
fn in_cr(rules: &Option<BTreeSet<String>>, rule: &str) -> bool {
    rules.as_ref().is_none_or(|r| r.contains(rule))
}

/// The vocab keyword-ability names by id (crates/fineprint-dsl/data/vocab.json).
fn vocab_names() -> BTreeMap<String, String> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../fineprint-dsl/data/vocab.json"
    );
    let text = std::fs::read_to_string(path).expect("vocab.json readable");
    let v: Value = serde_json::from_str(&text).expect("vocab.json is JSON");
    v["keywordAbilities"]
        .as_array()
        .expect("keywordAbilities is an array")
        .iter()
        .map(|k| {
            (
                k["id"].as_str().expect("id").to_owned(),
                k["name"].as_str().expect("name").to_owned(),
            )
        })
        .collect()
}

/// REQ-DSL-014, REQ-DOC-001 (CR 702.177-702.196 headings): id, cr_ref = the table heading,
/// cr_rules non-empty, each in the CR text and a sub-rule of cr_ref, and name = the vocab name
/// (INFINITY: "∞ (Infinity)", CR 702.186).
#[test]
fn req_dsl_014_req_doc_001_ext_e_all_keywords_metadata() {
    let rules = cr_rules_in_cache();
    assert!(in_cr(&rules, "702.177a"), "the CR cache holds 702.177a");
    let names = vocab_names();
    let r = reg();
    for row in &TABLE {
        let m = r
            .get(row.id)
            .unwrap_or_else(|| panic!("{} registered", row.id));
        assert_eq!(m.id, row.id);
        assert_eq!(m.cr_ref, row.cr_ref, "{}: cr_ref", row.id);
        assert!(
            in_cr(&rules, m.cr_ref),
            "{}: {} is a CR rule",
            row.id,
            m.cr_ref
        );
        assert!(!m.cr_rules.is_empty(), "{}: cr_rules non-empty", row.id);
        for rule in m.cr_rules {
            assert!(
                in_cr(&rules, rule),
                "{}: {rule} exists in the CR text",
                row.id
            );
            let rest = rule
                .strip_prefix(m.cr_ref)
                .unwrap_or_else(|| panic!("{}: {rule} does not start with {}", row.id, m.cr_ref));
            assert!(
                rest.chars().all(|c| c.is_ascii_lowercase()),
                "{}: {rule} is {} or one of its sub-rules",
                row.id,
                m.cr_ref
            );
        }
        let want = names
            .get(row.id)
            .unwrap_or_else(|| panic!("{} is a vocab keyword ability", row.id));
        assert_eq!(m.name, want, "{}: name = vocab name", row.id);
    }
    assert_eq!(
        r.get("INFINITY").expect("registered").name,
        "∞ (Infinity)",
        "CR 702.186 vocab name"
    );
}

// =============================================================================================
// 3. Parameters (REQ-DSL-014)
// =============================================================================================

/// REQ-DSL-014: every macro's declared params (name, required) equal the table, order-insensitive;
/// the conventional kinds hold (`cost` Cost, `n` Count, `effect` Instructions).
#[test]
fn req_dsl_014_ext_e_all_keywords_param_specs() {
    let r = reg();
    for row in &TABLE {
        let m = r.get(row.id).expect("registered");
        let got: BTreeSet<(&str, bool)> = m.params.iter().map(|p| (p.name, p.required)).collect();
        let want: BTreeSet<(&str, bool)> = row.params.iter().copied().collect();
        assert_eq!(got, want, "{}: params", row.id);
        assert_eq!(
            m.params.len(),
            row.params.len(),
            "{}: no duplicate param",
            row.id
        );
        for p in m.params {
            let param = p.name;
            let want_kind = match param {
                "cost" => Some(ParamKind::Cost),
                "n" => Some(ParamKind::Count),
                "effect" => Some(ParamKind::Instructions),
                _ => None,
            };
            if let Some(k) = want_kind {
                assert_eq!(p.kind, k, "{}: kind of {}", row.id, p.name);
            }
        }
    }
}

/// REQ-DSL-014: the fixture values are valid DSL values (so a failure below is not the fixture's).
#[test]
fn req_dsl_014_ext_e_all_keywords_fixtures_decode() {
    for c in [cost_a(), cost_b()] {
        serde_json::from_value::<CostAST>(c).expect("cost fixture decodes");
    }
    for a in [ability_a(), ability_b()] {
        serde_json::from_value::<AbilityAST>(a).expect("ability fixture decodes");
    }
}

/// REQ-DSL-014: with the required params (and with every declared param) each macro expands Ok,
/// non-empty, containing at least the table's kinds.
#[test]
fn req_dsl_014_ext_e_all_keywords_expand_with_required_params() {
    for row in &TABLE {
        for params in [required_params(row), Some(all_params(row))] {
            let e = ok(row.id, params.clone());
            assert!(!e.abilities.is_empty(), "{}: non-empty abilities", row.id);
            for k in row.kinds {
                assert_has_kind(&e, k, row.id);
            }
        }
    }
}

/// REQ-DSL-014: omitting each required param in turn is `MissingParam` naming it.
#[test]
fn req_dsl_014_ext_e_all_keywords_missing_param() {
    for row in &TABLE {
        for (name, _) in row.params.iter().filter(|(_, r)| *r) {
            let mut p = all_params(row);
            p.remove(*name);
            let got = ex(row.id, Some(p));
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
        if row.params.iter().any(|(_, r)| *r) {
            assert!(
                matches!(ex(row.id, None), Err(KeywordError::MissingParam { .. })),
                "{}: no params at all is MissingParam",
                row.id
            );
        }
    }
}

/// REQ-DSL-014: an undeclared param is `UnknownParam` naming it.
#[test]
fn req_dsl_014_ext_e_all_keywords_unknown_param() {
    for row in &TABLE {
        let mut p = all_params(row);
        p.insert("zzz_undeclared".to_owned(), json!(1));
        assert_eq!(
            ex(row.id, Some(p)),
            Err(KeywordError::UnknownParam {
                keyword: row.id.to_owned(),
                param: "zzz_undeclared".to_owned()
            }),
            "{}",
            row.id
        );
    }
}

/// REQ-DSL-014, R12: a wrong-typed value for each declared param is `BadParam` naming it; an
/// empty `effect` array and a malformed ability object are refused too.
#[test]
fn req_dsl_014_ext_e_all_keywords_wrong_type_is_bad_param() {
    for row in &TABLE {
        for (param, _) in row.params {
            let mut bads = vec![wrong_type(param), Value::Null, json!([]), json!({})];
            if *param == "ability" {
                bads.push(json!({"abilityId": "test.granted.a0", "kind": "NOT_A_KIND"}));
            }
            if *param == "effect" {
                bads.push(json!([{"op": "NOT_AN_OP"}]));
            }
            if *param == "cost" {
                bads.push(json!({"cost": "NOT_A_COST"}));
            }
            for bad in bads {
                let mut p = all_params(row);
                p.insert((*param).to_owned(), bad.clone());
                let got = ex(row.id, Some(p));
                match got {
                    Err(e) => assert!(
                        is_bad(&e, row.id, param),
                        "{}: {param}={bad}: {e:?}",
                        row.id
                    ),
                    Ok(_) => panic!("{}: {param}={bad} must be BadParam", row.id),
                }
            }
        }
    }
}

/// REQ-DSL-014 (count_n convention): every `n` rejects 0, 2^53, -1, 1.5 and "1" with BadParam and
/// accepts 1 and 2^53-1 (MOBILIZE 702.181a, FIREBENDING 702.189a, TEAMWORK 702.194a).
#[test]
fn req_dsl_014_mobilize_firebending_teamwork_n_bounds() {
    for row in TABLE
        .iter()
        .filter(|r| r.params.iter().any(|(n, _)| *n == "n"))
    {
        for bad in [
            json!(0),
            json!(1u64 << 53),
            json!(-1),
            json!(1.5),
            json!("1"),
        ] {
            let got = ex(row.id, Some(map(&[("n", bad.clone())])));
            match got {
                Err(e) => assert!(is_bad(&e, row.id, "n"), "{}: n={bad}: {e:?}", row.id),
                Ok(_) => panic!("{}: n={bad} must be BadParam", row.id),
            }
        }
        for good in [1, MAX_N] {
            ok(row.id, Some(map(&[("n", json!(good))])));
        }
    }
}

// =============================================================================================
// 4. Multiplicity (REQ-DSL-014; CR 113.2c)
// =============================================================================================

/// REQ-DSL-014 (CR 113.2c; no redundancy rule in CR 702.177-702.196): each multiplicity equals
/// the table (all Independent).
#[test]
fn req_dsl_014_ext_e_all_keywords_multiplicity() {
    let r = reg();
    for row in &TABLE {
        let want = if row.redundant {
            Multiplicity::Redundant
        } else {
            Multiplicity::Independent
        };
        assert_eq!(
            r.get(row.id).expect("registered").multiplicity,
            want,
            "{}",
            row.id
        );
    }
}

/// REQ-DSL-014 (CR 113.2c): `expand_all` of two identical instances gives the abilities of one
/// (Redundant) or of both in input order (Independent); with two instance ids, each instance's
/// abilities carry its own "<instance id>.k<N>" ids, in input order.
#[test]
fn req_dsl_014_ext_e_all_keywords_expand_all_two_instances() {
    let r = reg();
    for row in &TABLE {
        let one = inst(INST, row.id, required_params(row));
        let single = r.expand(&one).expect("one instance");
        let both = r
            .expand_all(&[one.clone(), one.clone()])
            .expect("two instances");
        if row.redundant {
            assert_eq!(both.abilities, single.abilities, "{}: redundant", row.id);
        } else {
            let mut want = single.abilities.clone();
            want.extend(single.abilities.clone());
            assert_eq!(both.abilities, want, "{}: independent, both", row.id);
        }

        let other = inst("test.card.a1", row.id, required_params(row));
        let second = r.expand(&other).expect("second instance");
        let pair = r.expand_all(&[one.clone(), other]).expect("two ids");
        let mut want = single.abilities.clone();
        want.extend(second.abilities.clone());
        assert_eq!(pair.abilities, want, "{}: input order", row.id);
        let ids: Vec<String> = json_of(&pair)
            .as_array()
            .expect("array")
            .iter()
            .map(|a| a["abilityId"].as_str().expect("abilityId").to_owned())
            .collect();
        let mut want_ids: Vec<String> = (0..single.abilities.len())
            .map(|i| format!("{INST}.k{i}"))
            .collect();
        want_ids.extend((0..second.abilities.len()).map(|i| format!("test.card.a1.k{i}")));
        assert_eq!(ids, want_ids, "{}: generated ids", row.id);
    }
}

// =============================================================================================
// 5. Determinism and robustness (R3, R12)
// =============================================================================================

/// REQ-DSL-014, R3: expanding the same instance twice (and on a fresh registry) is equal, and the
/// generated ids are "<instance id>.k0", ".k1", ... in order.
#[test]
fn req_dsl_014_ext_e_all_keywords_deterministic() {
    for row in &TABLE {
        for params in [required_params(row), Some(all_params(row))] {
            let a = ok(row.id, params.clone());
            let b = ok(row.id, params.clone());
            assert_eq!(a, b, "{}: deterministic", row.id);
            assert_eq!(json_of(&a), json_of(&b), "{}: same JSON", row.id);
            let ids: Vec<Value> = json_of(&a)
                .as_array()
                .expect("array")
                .iter()
                .map(|x| x["abilityId"].clone())
                .collect();
            let want: Vec<Value> = (0..ids.len())
                .map(|i| json!(format!("{INST}.k{i}")))
                .collect();
            assert_eq!(ids, want, "{}: ability ids", row.id);
        }
    }
}

/// REQ-DSL-014, R12: random JSON values (null, bool, numbers incl. huge and negative, strings,
/// nested arrays/objects, depth up to 64) as each param and as all params of every macro: never a
/// panic, and any error is a parameter error of that keyword.
#[test]
fn req_dsl_014_ext_e_all_keywords_random_params_never_panic() {
    let r = reg();
    let mut g = Gen(0x5EED_0076_00E5);
    for round in 0..300 {
        for row in &TABLE {
            for (name, _) in row.params {
                let mut p = all_params(row);
                p.insert((*name).to_owned(), g.json(64));
                check_param_result(&r, row, Some(p), round);
            }
            let p: BTreeMap<String, Value> = row
                .params
                .iter()
                .map(|(n, _)| ((*n).to_owned(), g.json(64)))
                .collect();
            check_param_result(&r, row, Some(p), round);
            // A random extra member is always UnknownParam.
            let mut p = all_params(row);
            p.insert(format!("junk{round}"), g.json(8));
            assert!(
                matches!(
                    r.expand(&inst(INST, row.id, Some(p))),
                    Err(KeywordError::UnknownParam { .. })
                ),
                "{}: junk param",
                row.id
            );
        }
    }
    // Explicit depth-64 chains.
    let mut deep_a = json!(1);
    let mut deep_o = json!(1);
    for _ in 0..64 {
        deep_a = json!([deep_a]);
        deep_o = json!({"cost": deep_o});
    }
    for row in &TABLE {
        for (name, _) in row.params {
            for d in [&deep_a, &deep_o] {
                let mut p = all_params(row);
                p.insert((*name).to_owned(), d.clone());
                let got = r.expand(&inst(INST, row.id, Some(p)));
                assert!(
                    matches!(&got, Err(e) if is_bad(e, row.id, name)),
                    "{}: deep {name} is BadParam: {got:?}",
                    row.id
                );
            }
        }
    }
}

fn check_param_result(
    r: &KeywordRegistry,
    row: &Row,
    p: Option<BTreeMap<String, Value>>,
    round: u32,
) {
    match r.expand(&inst(INST, row.id, p)) {
        Ok(e) => assert!(
            !e.abilities.is_empty(),
            "{} round {round}: Ok is non-empty",
            row.id
        ),
        Err(KeywordError::BadParam { keyword, .. }) => {
            assert_eq!(keyword, row.id, "round {round}");
        }
        Err(e) => panic!("{} round {round}: unexpected {e:?}", row.id),
    }
}

// =============================================================================================
// 6. Unknown keyword (REQ-DSL-014)
// =============================================================================================

/// REQ-DSL-014: an id not in this family is `UnknownKeyword` on the family's registry.
#[test]
fn req_dsl_014_ext_e_all_keywords_unknown_keyword() {
    let r = reg();
    for id in ["FLYING", "PROTOTYPE", "NOT_A_KEYWORD", "", "exhaust"] {
        assert_eq!(
            r.expand(&inst(INST, id, None)),
            Err(KeywordError::UnknownKeyword(id.to_owned())),
            "{id}"
        );
        assert!(r.get(id).is_none(), "{id} not registered");
    }
}

// =============================================================================================
// 7. Per-keyword semantic checks (REQ-DSL-014)
// =============================================================================================

/// REQ-DSL-014 (CR 702.177a: "“Exhaust — [Cost]: [Effect]” means “[Cost]: [Effect]. Activate
/// only once.”"): an ACTIVATED ability carrying the cost and the effect passed.
#[test]
fn req_dsl_014_exhaust_activated_with_cost_and_effect() {
    let e = ok(
        "EXHAUST",
        Some(map(&[("cost", cost_a()), ("effect", effect_a())])),
    );
    assert_has_kind(&e, A, "EXHAUST");
    assert!(
        has_string(&json_of(&e), "DRAW"),
        "EXHAUST: the effect appears"
    );
    assert_cost_carried("EXHAUST", &[("effect", effect_a())]);
    let e2 = ok(
        "EXHAUST",
        Some(map(&[("cost", cost_a()), ("effect", effect_b())])),
    );
    assert_ne!(
        e, e2,
        "EXHAUST: different effects give different expansions"
    );
}

/// REQ-DSL-014 (CR 702.178a: "A max speed ability is a static ability. ... this object has
/// ‘[Ability].’"): static, carrying the granted ability; no ACTIVATED or SPELL ability.
#[test]
fn req_dsl_014_max_speed_static_grants_ability() {
    let e = ok("MAX_SPEED", Some(map(&[("ability", ability_a())])));
    assert_has_kind(&e, S, "MAX_SPEED");
    assert_not_activated_or_spell(&e, "MAX_SPEED");
    assert_ability_carried("MAX_SPEED");
}

/// REQ-DSL-014 (CR 702.179a: "Start your engines! is a static ability."): static; never an
/// ACTIVATED or SPELL ability.
#[test]
fn req_dsl_014_start_your_engines_static() {
    let e = ok("START_YOUR_ENGINES", None);
    assert_has_kind(&e, S, "START_YOUR_ENGINES");
    assert_not_activated_or_spell(&e, "START_YOUR_ENGINES");
    // No params: empty params map is the same as none.
    assert_eq!(e, ok("START_YOUR_ENGINES", Some(BTreeMap::new())));
}

/// REQ-DSL-014 (CR 702.181a: "Mobilize is a triggered ability. ... “Whenever this creature
/// attacks, create N ...”"): a TRIGGERED ability on an attack event carrying N.
#[test]
fn req_dsl_014_mobilize_attack_trigger_carries_n() {
    let e = ok("MOBILIZE", Some(map(&[("n", json!(3))])));
    assert_has_kind(&e, T, "MOBILIZE");
    assert_not_activated_or_spell(&e, "MOBILIZE");
    assert!(
        has_string(&json_of(&e), "ATTACKS"),
        "MOBILIZE: attack event"
    );
    assert_n_carried("MOBILIZE");
}

/// REQ-DSL-014 (CR 702.182a: "Job select is a triggered ability. “Job select” means “When this
/// Equipment enters, ...”"): a TRIGGERED ability on an enters event.
#[test]
fn req_dsl_014_job_select_enters_trigger() {
    let e = ok("JOB_SELECT", None);
    assert_has_kind(&e, T, "JOB_SELECT");
    assert_not_activated_or_spell(&e, "JOB_SELECT");
    assert!(
        has_string(&json_of(&e), "ENTERS"),
        "JOB_SELECT: enters event"
    );
}

/// REQ-DSL-014 (CR 702.183a: "Tiered is a static ability found on some modal spells ... that
/// applies while the spell is on the stack."): static; no ACTIVATED or SPELL ability.
#[test]
fn req_dsl_014_tiered_static() {
    let e = ok("TIERED", None);
    assert_has_kind(&e, S, "TIERED");
    assert_not_activated_or_spell(&e, "TIERED");
}

/// REQ-DSL-014 (CR 702.184a: "“Tap another untapped creature you control: Put a number of charge
/// counters on this permanent ... Activate only as a sorcery.”"; SRS 14.7 shape
/// ACTIVATED{TAP_OBJECTS; PUT_COUNTERS; SORCERY}): the cost taps objects, the effect puts
/// counters, at sorcery timing.
#[test]
fn req_dsl_014_station_activated_tap_put_counters_sorcery() {
    let e = ok("STATION", None);
    assert_has_kind(&e, A, "STATION");
    let j = json_of(&e);
    assert!(has_string(&j, "TAP_OBJECTS"), "STATION: tap cost: {j}");
    assert!(has_string(&j, "PUT_COUNTERS"), "STATION: put counters: {j}");
    assert!(has_string(&j, "SORCERY"), "STATION: sorcery timing: {j}");
}

/// REQ-DSL-014 (CR 702.186a-b: "Together, they represent a static ability." "As long as this
/// permanent is harnessed, it has [ability]."): static, carrying the granted ability.
#[test]
fn req_dsl_014_infinity_static_grants_ability() {
    let e = ok("INFINITY", Some(map(&[("ability", ability_a())])));
    assert_has_kind(&e, S, "INFINITY");
    assert_not_activated_or_spell(&e, "INFINITY");
    assert_ability_carried("INFINITY");
}

/// REQ-DSL-014 (CR 702.187a-c: static in the graveyard; "Mayhem [cost]" (187b) and "Mayhem"
/// without a cost (187c)): both forms expand; the cost form carries the cost and differs from
/// the cost-less form.
#[test]
fn req_dsl_014_mayhem_with_and_without_cost() {
    let bare = ok("MAYHEM", None);
    assert_has_kind(&bare, S, "MAYHEM");
    assert_not_activated_or_spell(&bare, "MAYHEM");
    let costed = ok("MAYHEM", Some(map(&[("cost", cost_a())])));
    assert_has_kind(&costed, S, "MAYHEM cost");
    assert_ne!(bare, costed, "MAYHEM: 187b and 187c differ");
    assert_cost_carried("MAYHEM", &[]);
}

/// REQ-DSL-014 (CR 702.188a: "Web-slinging is a static ability ... by paying [cost] and returning
/// a tapped creature you control ..."): static, carrying the cost.
#[test]
fn req_dsl_014_web_slinging_static_carries_cost() {
    let e = ok("WEB_SLINGING", Some(map(&[("cost", cost_a())])));
    assert_has_kind(&e, S, "WEB_SLINGING");
    assert_not_activated_or_spell(&e, "WEB_SLINGING");
    assert_cost_carried("WEB_SLINGING", &[]);
}

/// REQ-DSL-014 (CR 702.189a: "Firebending is a triggered ability. “Firebending N” means
/// “Whenever this creature attacks, add N {R}. ...”"): a TRIGGERED ability on an attack event
/// carrying N.
#[test]
fn req_dsl_014_firebending_attack_trigger_carries_n() {
    let e = ok("FIREBENDING", Some(map(&[("n", json!(3))])));
    assert_has_kind(&e, T, "FIREBENDING");
    assert_not_activated_or_spell(&e, "FIREBENDING");
    assert!(
        has_string(&json_of(&e), "ATTACKS"),
        "FIREBENDING: attack event"
    );
    assert_n_carried("FIREBENDING");
}

/// REQ-DSL-014 (CR 702.190a: "Sneak is a keyword that represents a static ability ... by paying
/// [cost] and returning an unblocked creature ..."): static, carrying the cost.
#[test]
fn req_dsl_014_sneak_static_carries_cost() {
    let e = ok("SNEAK", Some(map(&[("cost", cost_a())])));
    assert_has_kind(&e, S, "SNEAK");
    assert_not_activated_or_spell(&e, "SNEAK");
    assert_cost_carried("SNEAK", &[]);
}

/// REQ-DSL-014 (CR 702.192a: "Paradigm represents two spell abilities, one of which creates a
/// delayed triggered ability."): at least two SPELL abilities.
#[test]
fn req_dsl_014_paradigm_two_spell_abilities() {
    let e = ok("PARADIGM", None);
    let k = kinds(&e);
    assert!(
        k.iter().filter(|x| *x == P).count() >= 2,
        "PARADIGM: two spell abilities, got {k:?}"
    );
}

/// REQ-DSL-014 (CR 702.193a: "“Power-up — [Cost]: [Effect]” means “[Cost]: [Effect]. ...
/// Activate this ability only once.”"): an ACTIVATED ability carrying the cost.
#[test]
fn req_dsl_014_power_up_activated_carries_cost() {
    let e = ok("POWER_UP", Some(map(&[("cost", cost_a())])));
    assert_has_kind(&e, A, "POWER_UP");
    assert_cost_carried("POWER_UP", &[]);
}

/// REQ-DSL-014 (CR 702.194a: "Teamwork represents a static ability ... tap any number of
/// creatures you control with total power N or more."): static, carrying N.
#[test]
fn req_dsl_014_teamwork_static_carries_n() {
    let e = ok("TEAMWORK", Some(map(&[("n", json!(3))])));
    assert_has_kind(&e, S, "TEAMWORK");
    assert_not_activated_or_spell(&e, "TEAMWORK");
    assert_n_carried("TEAMWORK");
}

/// REQ-DSL-014 (CR 702.195a: "Storied is a static ability."): static; no ACTIVATED or SPELL
/// ability.
#[test]
fn req_dsl_014_storied_static() {
    let e = ok("STORIED", None);
    assert_has_kind(&e, S, "STORIED");
    assert_not_activated_or_spell(&e, "STORIED");
}

/// REQ-DSL-014 (CR 702.196a: "It represents two static abilities ... by paying [cost] and
/// returning a creature you control ..." and "exile this card instead of putting it anywhere
/// else any time it would leave the stack."): STATIC and REPLACEMENT, carrying the cost, and the
/// replacement exiles.
#[test]
fn req_dsl_014_beam_me_up_static_and_replacement() {
    let e = ok("BEAM_ME_UP", Some(map(&[("cost", cost_a())])));
    assert_has_kind(&e, S, "BEAM_ME_UP");
    assert_has_kind(&e, R, "BEAM_ME_UP");
    assert_not_activated_or_spell(&e, "BEAM_ME_UP");
    assert!(
        has_string(&json_of(&e), "EXILE"),
        "BEAM_ME_UP: the replacement exiles: {}",
        json_of(&e)
    );
    assert_cost_carried("BEAM_ME_UP", &[]);
}
