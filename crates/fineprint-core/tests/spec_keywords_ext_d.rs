// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the keyword macros of family R4 (#76 FP-074; REQ-DSL-014,
//! REQ-DOC-001, R3): CR 702.137 Spectacle, 702.139 Companion, 702.140 Mutate, 702.141 Encore,
//! 702.142 Boast, 702.144 Demonstrate, 702.145 Daybound and Nightbound, 702.147 Decayed,
//! 702.148 Cleave, 702.150 Remade, 702.151 Reconfigure, 702.154 Enlist (702.154d: instances
//! function independently), 702.155 Read Ahead (702.155c: instances are redundant), 702.156
//! Ravenous, 702.158 Space Sculptor, 702.160 Prototype, 702.161 Living Metal, 702.162 More Than
//! Meets the Eye, 702.163 Arm Reinforcements, 702.165 Backup, 702.167 Craft, 702.168 Disguise,
//! 702.169 Solved and 702.171 Saddle. CR 702.159 (Visit) is deferred and has no macro. Every
//! other keyword's instances function independently (CR 113.2c). CR 603.4 is the
//! intervening "if" clause rule (Ravenous).
//!
//! Written from the Independent Tester brief alone (interface table, pinned public API and the
//! quoted CR 2026-11-06 text); the implementation was not read. Synthetic values only (R5):
//! every ability id and condition is `test.*`. The random-value runs use a seeded SplitMix64
//! generator, never the clock (R3, R7).

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::OnceLock;

use fineprint_core::keywords::{
    EXT_D_IDS, Expansion, KeywordError, KeywordMacro, KeywordRegistry, Multiplicity, ParamKind,
    ParamSpec, register_ext_d,
};
use fineprint_dsl::ability::{AbilityAST, AbilityBase, CostAST, KeywordInstanceAST};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ObjectSelectorAST;
use serde_json::{Map, Number, Value, json};

// ---------------------------------------------------------------------------------------------
// The interface table of the brief
// ---------------------------------------------------------------------------------------------

/// 2^53 - 1: the largest accepted `n` (the `count_n` convention).
const MAX_N: u64 = (1u64 << 53) - 1;

/// The value class of a table parameter (how the tests build valid and wrong values).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum P {
    /// `cost`: one CostAST object.
    Cost,
    /// `condition`: a non-empty string.
    Condition,
    /// `effect`: a non-empty array of Instruction objects.
    Effect,
    /// `n`: an integer in 1..=2^53-1.
    N,
    /// CRAFT `sharingCardType`: an integer in 2..=2^53-1, never together with `atLeast`.
    Sharing,
    /// PROTOTYPE power / toughness: an integer in 0..=2^53-1.
    NZero,
    /// `ability`: one AbilityAST object.
    Ability,
    /// `materials`: a quality list.
    Materials,
}

/// One row of the interface table.
struct Row {
    id: &'static str,
    /// The CR heading rule.
    cr: &'static str,
    /// (name, required, class).
    params: &'static [(&'static str, bool, P)],
    /// AbilityAST kinds the expansion must contain (empty = just non-empty).
    kinds: &'static [&'static str],
    redundant: bool,
}

const S: &str = "STATIC";
const T: &str = "TRIGGERED";
const A: &str = "ACTIVATED";
const R: &str = "REPLACEMENT";

const COST: (&str, bool, P) = ("cost", true, P::Cost);

/// The interface table, in CR order.
const TABLE: &[Row] = &[
    // CR 702.137a: static, alternative cost on the stack.
    Row {
        id: "SPECTACLE",
        cr: "702.137",
        params: &[COST],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.139a: functions outside the game.
    Row {
        id: "COMPANION",
        cr: "702.139",
        params: &[("condition", true, P::Condition)],
        kinds: &[],
        redundant: false,
    },
    // CR 702.140a.
    Row {
        id: "MUTATE",
        cr: "702.140",
        params: &[COST],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.141a.
    Row {
        id: "ENCORE",
        cr: "702.141",
        params: &[COST],
        kinds: &[A],
        redundant: false,
    },
    // CR 702.142a.
    Row {
        id: "BOAST",
        cr: "702.142",
        params: &[COST, ("effect", true, P::Effect)],
        kinds: &[A],
        redundant: false,
    },
    // CR 702.144a.
    Row {
        id: "DEMONSTRATE",
        cr: "702.144",
        params: &[],
        kinds: &[T],
        redundant: false,
    },
    // CR 702.145b, 702.145e.
    Row {
        id: "DAYBOUND_AND_NIGHTBOUND",
        cr: "702.145",
        params: &[],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.147a.
    Row {
        id: "DECAYED",
        cr: "702.147",
        params: &[],
        kinds: &[S, T],
        redundant: false,
    },
    // CR 702.148a.
    Row {
        id: "CLEAVE",
        cr: "702.148",
        params: &[COST],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.150a.
    Row {
        id: "REMADE",
        cr: "702.150",
        params: &[],
        kinds: &[],
        redundant: false,
    },
    // CR 702.151a.
    Row {
        id: "RECONFIGURE",
        cr: "702.151",
        params: &[COST],
        kinds: &[A],
        redundant: false,
    },
    // CR 702.154a, 702.154d.
    Row {
        id: "ENLIST",
        cr: "702.154",
        params: &[],
        kinds: &[S, T],
        redundant: false,
    },
    // CR 702.155a-c.
    Row {
        id: "READ_AHEAD",
        cr: "702.155",
        params: &[],
        kinds: &[],
        redundant: true,
    },
    // CR 702.156a.
    Row {
        id: "RAVENOUS",
        cr: "702.156",
        params: &[],
        kinds: &[R, T],
        redundant: false,
    },
    // CR 702.158a-e.
    Row {
        id: "SPACE_SCULPTOR",
        cr: "702.158",
        params: &[],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.160a.
    Row {
        id: "PROTOTYPE",
        cr: "702.160",
        params: &[
            COST,
            ("power", true, P::NZero),
            ("toughness", true, P::NZero),
        ],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.161a.
    Row {
        id: "LIVING_METAL",
        cr: "702.161",
        params: &[],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.162a.
    Row {
        id: "MORE_THAN_MEETS_THE_EYE",
        cr: "702.162",
        params: &[COST],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.163a.
    Row {
        id: "ARM_REINFORCEMENTS",
        cr: "702.163",
        params: &[],
        kinds: &[T],
        redundant: false,
    },
    // CR 702.165a.
    Row {
        id: "BACKUP",
        cr: "702.165",
        params: &[("n", true, P::N), ("ability", false, P::Ability)],
        kinds: &[T],
        redundant: false,
    },
    // CR 702.167a.
    Row {
        id: "CRAFT",
        cr: "702.167",
        params: &[
            COST,
            ("materials", true, P::Materials),
            ("atLeast", false, P::N),
            ("sharingCardType", false, P::Sharing),
        ],
        kinds: &[A],
        redundant: false,
    },
    // CR 702.168a.
    Row {
        id: "DISGUISE",
        cr: "702.168",
        params: &[COST],
        kinds: &[S],
        redundant: false,
    },
    // CR 702.169a-d.
    Row {
        id: "SOLVED",
        cr: "702.169",
        params: &[("ability", true, P::Ability)],
        kinds: &[],
        redundant: false,
    },
    // CR 702.171a.
    Row {
        id: "SADDLE",
        cr: "702.171",
        params: &[("n", true, P::N)],
        kinds: &[A],
        redundant: false,
    },
];

fn row(id: &str) -> &'static Row {
    TABLE
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("{id} is not in the R4 table"))
}

// ---------------------------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------------------------

/// A mana cost item.
fn cost_a() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{2}{R}"})
}

/// A second, different cost item.
fn cost_b() -> Value {
    json!({"cost": "PAY_LIFE", "amount": {"LITERAL": 3}})
}

/// `DRAW n` for the controller.
fn draw(n: i64) -> Value {
    json!({"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": n}})
}

/// A synthetic activated ability `{T}: draw n` (the `ability` parameter).
fn granted(id: &str, n: i64) -> Value {
    json!({
        "kind": "ACTIVATED",
        "abilityId": id,
        "cost": [{"cost": "TAP_SOURCE"}],
        "effect": [draw(n)]
    })
}

/// A synthetic keyword-instance ability (also an AbilityAST).
fn granted_keyword() -> Value {
    json!({"kind": "KEYWORD", "abilityId": "test.granted.k", "keyword": "FLYING"})
}

/// The quality "artifact".
fn q_artifact() -> Value {
    json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}})
}

/// A valid value for parameter `name` of class `p`.
fn valid(param: &str, p: P) -> Value {
    match p {
        P::Cost => cost_a(),
        P::Condition => json!("test.condition.even_mana_values"),
        P::Effect => json!([draw(1)]),
        P::N | P::Sharing => json!(3),
        P::NZero => {
            if param == "power" {
                json!(4)
            } else {
                json!(5)
            }
        }
        P::Ability => granted("test.granted.a0", 1),
        P::Materials => json!([q_artifact()]),
    }
}

/// Wrong-typed or wrong-shaped values for class `p` (each must give BadParam).
fn wrong(p: P) -> Vec<Value> {
    match p {
        P::Cost => vec![
            json!(7),
            json!("test"),
            json!(true),
            json!({"cost": "NO_SUCH_COST"}),
        ],
        P::Condition => vec![json!(5), json!(""), json!(true), json!(["test"])],
        P::Effect => vec![
            json!(5),
            json!("test"),
            json!([]),
            json!([{"op": "NO_SUCH_OP"}]),
        ],
        P::N => vec![
            json!("2"),
            json!(-1),
            json!(1.5),
            json!(true),
            json!(0),
            json!(1u64 << 53),
            json!(u64::MAX),
        ],
        P::Sharing => vec![
            json!("2"),
            json!(-1),
            json!(2.5),
            json!(true),
            json!(0),
            json!(1),
            json!(u64::MAX),
        ],
        P::NZero => vec![
            json!("2"),
            json!(-1),
            json!(1.5),
            json!(true),
            json!(1u64 << 53),
            json!(u64::MAX),
        ],
        P::Ability => vec![
            json!(1),
            json!("test"),
            json!([]),
            json!({"kind": "NO_SUCH_KIND"}),
        ],
        P::Materials => vec![json!(3), json!(true), json!([])],
    }
}

/// The required parameters of `id` with valid values.
fn valid_params(id: &str) -> Map<String, Value> {
    row(id)
        .params
        .iter()
        .filter(|(_, req, _)| *req)
        .map(|(n, _, p)| ((*n).to_owned(), valid(n, *p)))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Registry helpers
// ---------------------------------------------------------------------------------------------

/// A registry holding only this family.
fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::new();
    register_ext_d(&mut r).expect("register_ext_d on an empty registry");
    r
}

/// An instance with ability id `aid` and the given params object.
fn inst(aid: &str, keyword: &str, params: Map<String, Value>) -> KeywordInstanceAST {
    let mut k = KeywordInstanceAST::new(AbilityBase::new(aid), keyword);
    k.params = Some(params.into_iter().collect::<BTreeMap<String, Value>>());
    k
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        other => panic!("not an object: {other}"),
    }
}

/// Expands `keyword` with params `p` (ability id `test.card.a0`), panicking on error.
fn ex(keyword: &str, p: Value) -> Expansion {
    let k = inst("test.card.a0", keyword, obj(p));
    reg()
        .expand(&k)
        .unwrap_or_else(|e| panic!("{keyword} should expand: {e:?}"))
}

/// Expands with the valid params of the table.
fn ex_valid(keyword: &str) -> Expansion {
    ex(keyword, Value::Object(valid_params(keyword)))
}

/// The result of expanding `keyword` with params `p`.
fn try_ex(keyword: &str, p: Map<String, Value>) -> Result<Expansion, KeywordError> {
    reg().expand(&inst("test.card.a0", keyword, p))
}

/// The JSON of the generated abilities.
fn js(e: &Expansion) -> Value {
    serde_json::to_value(&e.abilities).expect("generated abilities serialize")
}

/// The JSON of one ability.
fn ajs(a: &AbilityAST) -> Value {
    serde_json::to_value(a).expect("an ability serializes")
}

/// Whether `needle` is `hay` or a sub-value of it.
fn contains(hay: &Value, needle: &Value) -> bool {
    hay == needle
        || match hay {
            Value::Array(a) => a.iter().any(|x| contains(x, needle)),
            Value::Object(o) => o.values().any(|x| contains(x, needle)),
            _ => false,
        }
}

fn kinds(e: &Expansion) -> Vec<&'static str> {
    e.abilities.iter().map(AbilityAST::kind).collect()
}

fn count_kind(e: &Expansion, k: &str) -> usize {
    kinds(e).iter().filter(|x| **x == k).count()
}

fn abilities_of<'a>(e: &'a Expansion, k: &str) -> Vec<&'a AbilityAST> {
    e.abilities.iter().filter(|a| a.kind() == k).collect()
}

fn ability_id(a: &AbilityAST) -> String {
    ajs(a)
        .get("abilityId")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .expect("every ability has an abilityId")
}

// ---------------------------------------------------------------------------------------------
// Repository data: CR rules and the vocabulary
// ---------------------------------------------------------------------------------------------

fn repo(parts: &[&str]) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    for x in parts {
        p = p.join(x);
    }
    p
}

/// Every rule number in cr-cache/rules.txt (e.g. "702.137", "702.137a").
///
/// `None` when the git-ignored cache is absent (only the rule-exists checks are then skipped);
/// with `FINEPRINT_REQUIRE_CR_CACHE=1` (the `cr` workflow's convention, docs/DECISIONS.md
/// "#15 FP-014") a missing cache is a failure.
fn cr_rules() -> &'static Option<BTreeSet<String>> {
    static RULES: OnceLock<Option<BTreeSet<String>>> = OnceLock::new();
    RULES.get_or_init(|| {
        let path = repo(&["cr-cache", "rules.txt"]);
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
        let mut out = BTreeSet::new();
        for line in text.lines() {
            let line = line.trim_start_matches('\u{feff}').trim();
            let Some(tok) = line.split_whitespace().next() else {
                continue;
            };
            let tok = tok.trim_end_matches('.');
            let Some((major, minor)) = tok.split_once('.') else {
                continue;
            };
            let digits = minor.trim_end_matches(|c: char| c.is_ascii_lowercase());
            if major.len() == 3
                && major.bytes().all(|b| b.is_ascii_digit())
                && !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
            {
                out.insert(tok.to_owned());
            }
        }
        assert!(
            out.contains("702.1"),
            "{} does not look like the CR: run `cargo xtask cr fetch`",
            path.display()
        );
        Some(out)
    })
}

/// True when `rule` is in the CR cache, or when the cache is absent (existence check skipped).
fn in_cr(rule: &str) -> bool {
    cr_rules().as_ref().is_none_or(|r| r.contains(rule))
}

/// keywordAbilities of crates/fineprint-dsl/data/vocab.json: id -> name.
fn vocab_names() -> &'static BTreeMap<String, String> {
    static V: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    V.get_or_init(|| {
        let path = repo(&["crates", "fineprint-dsl", "data", "vocab.json"]);
        let bytes =
            std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        let doc: Value = serde_json::from_slice(&bytes).expect("vocab.json is JSON");
        doc.get("keywordAbilities")
            .and_then(Value::as_array)
            .expect("vocab.json has keywordAbilities")
            .iter()
            .filter_map(|k| {
                Some((
                    k.get("id")?.as_str()?.to_owned(),
                    k.get("name")?.as_str()?.to_owned(),
                ))
            })
            .collect()
    })
}

// ---------------------------------------------------------------------------------------------
// Per-keyword checks (requirements 2 to 5)
// ---------------------------------------------------------------------------------------------

/// Requirement 2: metadata (CR heading, sub-rules present in the CR, vocab name).
fn check_metadata(id: &str) {
    let r = reg();
    let m: &KeywordMacro = r.get(id).unwrap_or_else(|| panic!("{id} is registered"));
    let t = row(id);
    assert_eq!(m.id, id);
    assert_eq!(m.cr_ref, t.cr, "{id}: cr_ref is the CR heading rule");
    assert!(in_cr(m.cr_ref), "{id}: {} is a CR rule", m.cr_ref);
    assert!(!m.cr_rules.is_empty(), "{id}: cr_rules is non-empty");
    for rule in m.cr_rules {
        assert!(in_cr(rule), "{id}: cr_rules entry {rule} is not in the CR");
        let rest = rule.strip_prefix(m.cr_ref).unwrap_or_else(|| {
            panic!(
                "{id}: cr_rules entry {rule} does not start with {}",
                m.cr_ref
            )
        });
        assert!(
            rest.bytes().all(|b| b.is_ascii_lowercase()),
            "{id}: cr_rules entry {rule} is not {} or one of its sub-rules",
            m.cr_ref
        );
    }
    let name = vocab_names()
        .get(id)
        .unwrap_or_else(|| panic!("{id} is a vocab keyword"));
    assert_eq!(m.name, name, "{id}: name is the vocab name");
}

/// Requirement 3: parameters, missing / unknown / bad params, n bounds, required kinds.
fn check_params(id: &str) {
    let r = reg();
    let m = r.get(id).unwrap_or_else(|| panic!("{id} is registered"));
    let t = row(id);
    let declared: BTreeSet<(&str, bool)> = m
        .params
        .iter()
        .map(|p: &ParamSpec| (p.name, p.required))
        .collect();
    let table: BTreeSet<(&str, bool)> = t.params.iter().map(|(n, req, _)| (*n, *req)).collect();
    assert_eq!(declared, table, "{id}: declared params (name, required)");
    assert_eq!(m.params.len(), t.params.len(), "{id}: no duplicate params");
    // Valid params expand to non-empty abilities containing the table's kinds.
    let e = ex_valid(id);
    assert!(!e.abilities.is_empty(), "{id}: non-empty expansion");
    let ks = kinds(&e);
    for k in t.kinds {
        assert!(ks.contains(k), "{id}: expansion {ks:?} contains {k}");
    }
    // Every optional param too, except the one that another excludes.
    let mut all = valid_params(id);
    for (n, req, p) in t.params {
        if !req && !matches!(p, P::Sharing) {
            all.insert((*n).to_owned(), valid(n, *p));
        }
    }
    let full = try_ex(id, all.clone()).unwrap_or_else(|e| panic!("{id} with every param: {e:?}"));
    for k in t.kinds {
        assert!(
            kinds(&full).contains(k),
            "{id}: full expansion contains {k}"
        );
    }
    // Missing each required param.
    for (n, req, _) in t.params {
        if !req {
            continue;
        }
        let mut p = valid_params(id);
        p.remove(*n);
        assert_eq!(
            try_ex(id, p).err(),
            Some(KeywordError::MissingParam {
                keyword: id.to_owned(),
                param: (*n).to_owned()
            }),
            "{id}: omitting {n}"
        );
    }
    // An undeclared param.
    let mut p = all.clone();
    p.insert("test_undeclared".to_owned(), json!(1));
    assert_eq!(
        try_ex(id, p).err(),
        Some(KeywordError::UnknownParam {
            keyword: id.to_owned(),
            param: "test_undeclared".to_owned()
        }),
        "{id}: undeclared param"
    );
    // Wrong values for every declared param.
    for (n, _, class) in t.params {
        for w in wrong(*class) {
            let mut p = all.clone();
            p.insert((*n).to_owned(), w.clone());
            match try_ex(id, p) {
                Err(KeywordError::BadParam { keyword, param, .. }) => {
                    assert_eq!(keyword, id);
                    assert_eq!(param, *n, "{id}: BadParam names {n} for {w}");
                }
                other => panic!("{id}: {n} = {w} should be BadParam, got {other:?}"),
            }
        }
        // n bounds (REQ-DSL-014 parameter convention).
        let accepted: &[u64] = match class {
            P::N => &[1, MAX_N],
            P::Sharing => &[2, MAX_N],
            P::NZero => &[0, 1, MAX_N],
            _ => &[],
        };
        for v in accepted {
            let mut p = all.clone();
            if matches!(class, P::Sharing) {
                p.remove("atLeast");
            }
            p.insert((*n).to_owned(), json!(*v));
            assert!(try_ex(id, p).is_ok(), "{id}: {n} = {v} is accepted");
        }
    }
}

/// Requirement 4: multiplicity and expand_all.
fn check_multiplicity(id: &str) {
    let r = reg();
    let m = r.get(id).unwrap_or_else(|| panic!("{id} is registered"));
    let t = row(id);
    let want = if t.redundant {
        Multiplicity::Redundant
    } else {
        Multiplicity::Independent
    };
    assert_eq!(m.multiplicity, want, "{id}: multiplicity");
    let a = inst("test.card.a0", id, valid_params(id));
    let b = inst("test.card.a1", id, valid_params(id));
    let one_a = r.expand(&a).expect("first instance expands");
    let one_b = r.expand(&b).expect("second instance expands");
    let both = r.expand_all(&[a.clone(), b.clone()]).expect("expand_all");
    if t.redundant {
        // CR 702.155c: a second identical instance adds nothing.
        assert_eq!(both.abilities, one_a.abilities, "{id}: redundant");
        let twice = r.expand_all(&[a.clone(), a]).expect("expand_all");
        assert_eq!(
            twice.abilities, one_a.abilities,
            "{id}: redundant (same ids)"
        );
    } else {
        // CR 113.2c (and 702.154d for enlist): each instance functions independently.
        let mut want = one_a.abilities.clone();
        want.extend(one_b.abilities.iter().cloned());
        assert_eq!(both.abilities, want, "{id}: independent, input order");
        let n = one_a.abilities.len();
        for (i, x) in both.abilities.iter().enumerate() {
            let prefix = if i < n {
                "test.card.a0.k"
            } else {
                "test.card.a1.k"
            };
            let aid = ability_id(x);
            assert!(
                aid.starts_with(prefix),
                "{id}: ability {i} id {aid} starts with {prefix}"
            );
        }
    }
    // Ability ids: "<instance id>.k<N>", distinct, N from 0.
    let ids: Vec<String> = one_a.abilities.iter().map(ability_id).collect();
    let distinct: BTreeSet<&String> = ids.iter().collect();
    assert_eq!(
        distinct.len(),
        ids.len(),
        "{id}: distinct generated ids {ids:?}"
    );
    for aid in &ids {
        let n = aid
            .strip_prefix("test.card.a0.k")
            .unwrap_or_else(|| panic!("{id}: generated id {aid}"));
        assert!(
            !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()),
            "{id}: generated id {aid}"
        );
    }
    assert!(
        ids.iter().any(|x| x == "test.card.a0.k0"),
        "{id}: ids start at k0: {ids:?}"
    );
}

/// Requirement 5: determinism.
fn check_deterministic(id: &str) {
    let k = inst("test.card.a0", id, valid_params(id));
    let a = reg().expand(&k).expect("expands");
    let b = reg().expand(&k).expect("expands");
    let c = reg().expand(&k.clone()).expect("expands");
    assert_eq!(a, b, "{id}: same instance, same expansion");
    assert_eq!(a, c, "{id}: cloned instance, same expansion");
    assert_eq!(js(&a), js(&b), "{id}: same JSON");
}

// ---------------------------------------------------------------------------------------------
// Seeded random JSON (R3, R7: no clock)
// ---------------------------------------------------------------------------------------------

/// SplitMix64.
struct Rng(u64);

impl Rng {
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

    fn number(&mut self) -> Value {
        match self.below(12) {
            0 => json!(0),
            1 => json!(1),
            2 => json!(-1),
            3 => json!(u64::MAX),
            4 => json!(i64::MIN),
            5 => json!(1u64 << 53),
            6 => json!(MAX_N),
            7 => json!(self.next()),
            8 => json!(self.next() as i64),
            9 => Number::from_f64(1e308).map_or(Value::Null, Value::Number),
            10 => Number::from_f64(-0.5).map_or(Value::Null, Value::Number),
            _ => json!(self.below(10)),
        }
    }

    fn string(&mut self) -> Value {
        const WORDS: &[&str] = &[
            "",
            "test",
            "PAY_MANA",
            "{2}{R}",
            "ACTIVATED",
            "STATIC",
            "KEYWORD",
            "DRAW",
            "SELF",
            "CONTROLLER",
            "\u{0}",
            "\u{feff}x",
            "Artifact",
            "HAS_CARD_TYPE",
            "LITERAL",
        ];
        let w = WORDS[usize::try_from(self.below(WORDS.len() as u64)).unwrap_or(0)];
        json!(w)
    }

    fn key(&mut self) -> String {
        const KEYS: &[&str] = &[
            "cost",
            "mana",
            "kind",
            "abilityId",
            "effect",
            "op",
            "player",
            "count",
            "pred",
            "value",
            "name",
            "amount",
            "LITERAL",
            "ref",
            "keyword",
            "params",
            "x",
        ];
        KEYS[usize::try_from(self.below(KEYS.len() as u64)).unwrap_or(0)].to_owned()
    }

    /// A random JSON value nested at most `depth` levels.
    fn value(&mut self, depth: u32) -> Value {
        let leaf = depth == 0 || self.below(4) == 0;
        if leaf {
            return match self.below(4) {
                0 => Value::Null,
                1 => json!(self.below(2) == 0),
                2 => self.number(),
                _ => self.string(),
            };
        }
        let width = if depth > 56 {
            1 + self.below(3)
        } else {
            self.below(2) + 1
        };
        if self.below(2) == 0 {
            Value::Array((0..width).map(|_| self.value(depth - 1)).collect())
        } else {
            let mut m = Map::new();
            for _ in 0..width {
                let k = self.key();
                m.insert(k, self.value(depth - 1));
            }
            Value::Object(m)
        }
    }

    /// A random value with a random depth bound in 0..=64.
    fn any(&mut self) -> Value {
        let d = u32::try_from(self.below(65)).unwrap_or(0);
        self.value(d)
    }
}

/// A value nested exactly 64 levels deep (arrays or objects).
fn deep(objects: bool) -> Value {
    let mut v = json!(1);
    for _ in 0..64 {
        v = if objects {
            json!({ "x": v })
        } else {
            json!([v])
        };
    }
    v
}

/// Expands without letting a panic escape; panics with the input if one occurs.
fn no_panic(r: &KeywordRegistry, id: &str, p: Map<String, Value>) {
    let k = inst("test.card.a0", id, p);
    let res = catch_unwind(AssertUnwindSafe(|| {
        let _ = r.expand(&k);
        let _ = r.expand_all(std::slice::from_ref(&k));
    }));
    assert!(
        res.is_ok(),
        "{id}: expansion panicked on params {:?}",
        k.params
    );
}

/// Requirement 5: random JSON as every param of the macro never panics.
fn check_random_params(id: &str) {
    let r = reg();
    let t = row(id);
    // A stable per-keyword seed (FNV-1a of the id).
    let seed = id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let mut rng = Rng(seed);
    for (n, _, _) in t.params {
        for v in [deep(false), deep(true)] {
            let mut p = valid_params(id);
            p.insert((*n).to_owned(), v);
            no_panic(&r, id, p);
        }
        for _ in 0..96 {
            let mut p = valid_params(id);
            p.insert((*n).to_owned(), rng.any());
            no_panic(&r, id, p);
        }
    }
    for _ in 0..64 {
        let mut p = Map::new();
        for (n, _, _) in t.params {
            if rng.below(4) != 0 {
                p.insert((*n).to_owned(), rng.any());
            }
        }
        if rng.below(4) == 0 {
            let k = rng.key();
            p.insert(k, rng.any());
        }
        no_panic(&r, id, p);
    }
}

macro_rules! keyword_suite {
    ($($m:ident => $id:literal;)*) => {
        $(
            /// REQ-DSL-014, REQ-DOC-001, R3: requirements 2 to 5 for one keyword of the table.
            mod $m {
                /// REQ-DSL-014, REQ-DOC-001: metadata (CR heading, CR sub-rules, vocab name).
                #[test]
                fn metadata() {
                    super::check_metadata($id);
                }

                /// REQ-DSL-014: declared params, MissingParam, UnknownParam, BadParam, n bounds,
                /// table kinds.
                #[test]
                fn params() {
                    super::check_params($id);
                }

                /// REQ-DSL-014: multiplicity (CR 113.2c; CR 702.155c; CR 702.154d) and ids.
                #[test]
                fn multiplicity() {
                    super::check_multiplicity($id);
                }

                /// REQ-DSL-014, R3: the same instance gives the same expansion.
                #[test]
                fn deterministic() {
                    super::check_deterministic($id);
                }

                /// REQ-DSL-014, R12: seeded random JSON params never panic.
                #[test]
                fn random_params_never_panic() {
                    super::check_random_params($id);
                }
            }
        )*
    };
}

keyword_suite! {
    req_dsl_014_spectacle => "SPECTACLE";
    req_dsl_014_companion => "COMPANION";
    req_dsl_014_mutate => "MUTATE";
    req_dsl_014_encore => "ENCORE";
    req_dsl_014_boast => "BOAST";
    req_dsl_014_demonstrate => "DEMONSTRATE";
    req_dsl_014_daybound_and_nightbound => "DAYBOUND_AND_NIGHTBOUND";
    req_dsl_014_decayed => "DECAYED";
    req_dsl_014_cleave => "CLEAVE";
    req_dsl_014_remade => "REMADE";
    req_dsl_014_reconfigure => "RECONFIGURE";
    req_dsl_014_enlist => "ENLIST";
    req_dsl_014_read_ahead => "READ_AHEAD";
    req_dsl_014_ravenous => "RAVENOUS";
    req_dsl_014_space_sculptor => "SPACE_SCULPTOR";
    req_dsl_014_prototype => "PROTOTYPE";
    req_dsl_014_living_metal => "LIVING_METAL";
    req_dsl_014_more_than_meets_the_eye => "MORE_THAN_MEETS_THE_EYE";
    req_dsl_014_arm_reinforcements => "ARM_REINFORCEMENTS";
    req_dsl_014_backup => "BACKUP";
    req_dsl_014_craft => "CRAFT";
    req_dsl_014_disguise => "DISGUISE";
    req_dsl_014_solved => "SOLVED";
    req_dsl_014_saddle => "SADDLE";
}

// ---------------------------------------------------------------------------------------------
// Requirements 1 and 6: registration and unknown keywords
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014: every keyword of the R4 table (CR 702.137 to 702.171, without the deferred
/// 702.159) is registered; EXT_D_IDS is exactly the table, ascending, no duplicates.
#[test]
fn req_dsl_014_ext_d_every_r4_keyword_registered_and_ids_match_table() {
    let r = reg();
    let mut want: Vec<&str> = TABLE.iter().map(|t| t.id).collect();
    want.sort_unstable();
    assert_eq!(want.len(), 24);
    assert_eq!(
        EXT_D_IDS,
        want.as_slice(),
        "EXT_D_IDS is the table's ids, ascending"
    );
    assert!(
        EXT_D_IDS.windows(2).all(|w| w[0] < w[1]),
        "EXT_D_IDS strictly ascending"
    );
    for id in &want {
        assert!(r.get(id).is_some(), "{id} is registered");
    }
    let ids = r.ids();
    assert!(
        ids.windows(2).all(|w| w[0] < w[1]),
        "ids() ascending: {ids:?}"
    );
    assert_eq!(ids, want, "the family registers exactly the table");
    let iter_ids: Vec<&str> = r.iter().map(|m| m.id).collect();
    let mut sorted = iter_ids.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, want, "iter() yields every macro once");
}

/// REQ-DSL-014: registering the family twice is DuplicateMacro.
#[test]
fn req_dsl_014_ext_d_every_r4_keyword_register_twice_is_duplicate() {
    let mut r = reg();
    match register_ext_d(&mut r) {
        Err(KeywordError::DuplicateMacro(id)) => {
            assert!(
                EXT_D_IDS.contains(&id.as_str()),
                "duplicate id {id} is one of the family"
            );
        }
        other => panic!("second register_ext_d should be DuplicateMacro, got {other:?}"),
    }
}

/// REQ-DSL-014: VISIT (CR 702.159, deferred) and keywords of other families are unknown here.
#[test]
fn req_dsl_014_ext_d_visit_and_foreign_keywords_unknown() {
    let r = reg();
    for id in ["VISIT", "FLYING", "TEST_NO_SUCH_KEYWORD"] {
        assert!(r.get(id).is_none(), "{id} is not registered by this family");
        assert_eq!(
            r.expand(&KeywordInstanceAST::new(
                AbilityBase::new("test.card.a0"),
                id
            )),
            Err(KeywordError::UnknownKeyword(id.to_owned())),
            "{id}"
        );
    }
    let ks = [
        inst("test.card.a0", "SADDLE", obj(json!({"n": 2}))),
        KeywordInstanceAST::new(AbilityBase::new("test.card.a1"), "VISIT"),
    ];
    assert_eq!(
        r.expand_all(&ks),
        Err(KeywordError::UnknownKeyword("VISIT".to_owned()))
    );
}

/// REQ-DSL-014: the fixture values of this file are valid DSL and round-trip unchanged, so
/// the "value appears in the expansion" checks are sound. Covers every keyword's valid params.
#[test]
fn req_dsl_014_ext_d_every_keyword_fixture_values_are_valid_dsl() {
    for c in [cost_a(), cost_b()] {
        let d: CostAST = serde_json::from_value(c.clone()).expect("a CostAST");
        assert_eq!(serde_json::to_value(&d).expect("serializes"), c);
    }
    for e in [json!([draw(1)]), json!([draw(2)])] {
        let d: Vec<Instruction> = serde_json::from_value(e.clone()).expect("Instructions");
        assert_eq!(serde_json::to_value(&d).expect("serializes"), e);
    }
    for a in [
        granted("test.granted.a0", 1),
        granted("test.granted.a1", 2),
        granted_keyword(),
    ] {
        let d: AbilityAST = serde_json::from_value(a.clone()).expect("an AbilityAST");
        assert_eq!(ajs(&d), a);
    }
    let q: ObjectSelectorAST = serde_json::from_value(q_artifact()).expect("a quality");
    assert_eq!(serde_json::to_value(&q).expect("serializes"), q_artifact());
    // Every declared ParamKind is one of the closed set (compile-time) and the table covers it.
    let r = reg();
    for m in r.iter() {
        for p in m.params {
            let _: ParamKind = p.kind;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Requirement 7: per-keyword semantic checks
// ---------------------------------------------------------------------------------------------

/// Asserts the expansion carries `v` somewhere and that a different value gives a different
/// expansion.
fn carries_and_varies(id: &str, param: &str, a: Value, b: Value) {
    let mut pa = valid_params(id);
    pa.insert(param.to_owned(), a.clone());
    let mut pb = valid_params(id);
    pb.insert(param.to_owned(), b.clone());
    let ea = try_ex(id, pa).unwrap_or_else(|e| panic!("{id}: {e:?}"));
    let eb = try_ex(id, pb).unwrap_or_else(|e| panic!("{id}: {e:?}"));
    assert!(
        contains(&js(&ea), &a),
        "{id}: {param} = {a} appears in {}",
        js(&ea)
    );
    assert!(
        contains(&js(&eb), &b),
        "{id}: {param} = {b} appears in {}",
        js(&eb)
    );
    assert_ne!(
        ea, eb,
        "{id}: different {param} gives a different expansion"
    );
}

/// The expansion has no ability of kind `k`.
fn none_of(id: &str, e: &Expansion, k: &str) {
    assert_eq!(
        count_kind(e, k),
        0,
        "{id}: no {k} ability in {:?}",
        kinds(e)
    );
}

/// Whether the ability's JSON contains the string `s` as a value.
fn has_str(a: &AbilityAST, s: &str) -> bool {
    contains(&ajs(a), &json!(s))
}

/// CR 702.137a: "Spectacle [cost]" means "You may pay [cost] rather than pay this spell's mana
/// cost if an opponent lost life this turn": a static ability carrying the cost.
#[test]
fn req_dsl_014_spectacle_carries_cost() {
    carries_and_varies("SPECTACLE", "cost", cost_a(), cost_b());
    let e = ex_valid("SPECTACLE");
    none_of("SPECTACLE", &e, A);
}

/// CR 702.139a: written "Companion—[Condition]"; the condition is carried.
#[test]
fn req_dsl_014_companion_carries_condition() {
    carries_and_varies(
        "COMPANION",
        "condition",
        json!("test.condition.even_mana_values"),
        json!("test.condition.no_repeated_types"),
    );
}

/// CR 702.140a: "Mutate [cost]" means "You may pay [cost] rather than pay this spell's mana
/// cost ...": the cost is carried.
#[test]
fn req_dsl_014_mutate_carries_cost() {
    carries_and_varies("MUTATE", "cost", cost_a(), cost_b());
    none_of("MUTATE", &ex_valid("MUTATE"), A);
}

/// CR 702.141a: encore is an activated ability that functions while the card is in a
/// graveyard: "[Cost], Exile this card from your graveyard: ... Activate only as a sorcery."
#[test]
fn req_dsl_014_encore_activated_from_graveyard_as_sorcery() {
    carries_and_varies("ENCORE", "cost", cost_a(), cost_b());
    let e = ex_valid("ENCORE");
    let acts = abilities_of(&e, A);
    assert!(!acts.is_empty());
    assert!(
        acts.iter().any(|a| contains(&ajs(a), &cost_a())),
        "ENCORE: an activated ability carries the cost"
    );
    for a in acts {
        assert!(
            has_str(a, "SORCERY"),
            "ENCORE: activate only as a sorcery: {}",
            ajs(a)
        );
        assert!(
            has_str(a, "GRAVEYARD"),
            "ENCORE: functions from the graveyard: {}",
            ajs(a)
        );
    }
}

/// CR 702.142a: "Boast — [Cost]: [Effect]" means "[Cost]: [Effect]. Activate only if this
/// creature attacked this turn and only once each turn."
#[test]
fn req_dsl_014_boast_activated_once_each_turn_with_cost_and_effect() {
    carries_and_varies("BOAST", "cost", cost_a(), cost_b());
    carries_and_varies("BOAST", "effect", json!([draw(1)]), json!([draw(2)]));
    let e = ex_valid("BOAST");
    let acts = e.activated();
    assert!(!acts.is_empty());
    let a = acts[0];
    let aj = serde_json::to_value(a).expect("serializes");
    assert!(
        contains(&aj, &draw(1)),
        "BOAST: the activated ability carries the effect"
    );
    assert!(
        contains(&aj, &cost_a()),
        "BOAST: the activated ability carries the cost"
    );
    let once = a
        .limits
        .as_ref()
        .is_some_and(|ls| ls.iter().any(|l| l.per_turn == Some(1)));
    assert!(once, "BOAST: only once each turn");
}

/// CR 702.144a: demonstrate is a triggered ability ("When you cast this spell, you may copy
/// it ...").
#[test]
fn req_dsl_014_demonstrate_is_triggered_with_effect() {
    let e = ex_valid("DEMONSTRATE");
    let ts = e.triggered();
    assert!(!ts.is_empty(), "DEMONSTRATE: triggered");
    assert!(
        ts.iter().any(|t| !t.effect.is_empty()),
        "DEMONSTRATE: the trigger does something"
    );
    none_of("DEMONSTRATE", &e, A);
}

/// CR 702.145b, 702.145e: daybound represents three static abilities and nightbound two;
/// none of them is activated or a spell ability.
#[test]
fn req_dsl_014_daybound_and_nightbound_static_only() {
    let e = ex_valid("DAYBOUND_AND_NIGHTBOUND");
    assert!(count_kind(&e, S) >= 1);
    none_of("DAYBOUND_AND_NIGHTBOUND", &e, A);
    none_of("DAYBOUND_AND_NIGHTBOUND", &e, "SPELL");
}

/// CR 702.147a: decayed represents a static ability ("This creature can't block") and a
/// triggered ability ("When this creature attacks, sacrifice it at end of combat").
#[test]
fn req_dsl_014_decayed_static_and_triggered() {
    let e = ex_valid("DECAYED");
    assert!(count_kind(&e, S) >= 1, "DECAYED: can't block");
    assert!(count_kind(&e, T) >= 1, "DECAYED: attack trigger");
    assert!(
        e.triggered().iter().any(|t| !t.effect.is_empty()),
        "DECAYED: sacrifice"
    );
    none_of("DECAYED", &e, A);
}

/// CR 702.148a: "Cleave [cost]" means "You may cast this spell by paying [cost] rather than
/// paying its mana cost" and a text-changing effect: static abilities carrying the cost.
#[test]
fn req_dsl_014_cleave_carries_cost() {
    carries_and_varies("CLEAVE", "cost", cost_a(), cost_b());
    none_of("CLEAVE", &ex_valid("CLEAVE"), A);
}

/// CR 702.150a: remade is a static ability (it changes how the permanent enters); it is
/// neither activated nor a spell ability.
#[test]
fn req_dsl_014_remade_not_activated() {
    let e = ex_valid("REMADE");
    none_of("REMADE", &e, A);
    none_of("REMADE", &e, "SPELL");
}

/// CR 702.151a: reconfigure represents two activated abilities ("[Cost]: Attach ... Activate
/// only as a sorcery" and "[Cost]: Unattach ... only as a sorcery").
#[test]
fn req_dsl_014_reconfigure_two_sorcery_activated_with_cost() {
    carries_and_varies("RECONFIGURE", "cost", cost_a(), cost_b());
    let e = ex_valid("RECONFIGURE");
    let acts = abilities_of(&e, A);
    assert!(
        acts.len() >= 2,
        "RECONFIGURE: two activated abilities, got {:?}",
        kinds(&e)
    );
    for a in acts {
        assert!(
            contains(&ajs(a), &cost_a()),
            "RECONFIGURE: each pays the cost: {}",
            ajs(a)
        );
        assert!(
            has_str(a, "SORCERY"),
            "RECONFIGURE: only as a sorcery: {}",
            ajs(a)
        );
    }
}

/// CR 702.154a, 702.154b: enlist represents a static ability (an optional attack cost) and a
/// linked triggered ability; CR 702.154d: instances function independently.
#[test]
fn req_dsl_014_enlist_static_and_triggered_independent() {
    let e = ex_valid("ENLIST");
    assert!(count_kind(&e, S) >= 1);
    assert!(count_kind(&e, T) >= 1);
    none_of("ENLIST", &e, A);
    let r = reg();
    let k = |aid: &str| inst(aid, "ENLIST", Map::new());
    let two = r
        .expand_all(&[k("test.card.a0"), k("test.card.a1")])
        .expect("expand_all");
    assert_eq!(
        two.abilities.len(),
        2 * e.abilities.len(),
        "CR 702.154d: independent"
    );
    assert_eq!(
        count_kind(&two, T),
        2 * count_kind(&e, T),
        "one trigger per instance"
    );
}

/// CR 702.155a-c: read ahead; CR 702.155c: multiple instances on the same object are
/// redundant (also when the params are absent rather than empty).
#[test]
fn req_dsl_014_read_ahead_redundant_not_activated() {
    let r = reg();
    let e = ex_valid("READ_AHEAD");
    none_of("READ_AHEAD", &e, A);
    none_of("READ_AHEAD", &e, "SPELL");
    let a = KeywordInstanceAST::new(AbilityBase::new("test.card.a0"), "READ_AHEAD");
    let b = inst("test.card.a1", "READ_AHEAD", Map::new());
    let one = r.expand(&a).expect("expands");
    let three = r.expand_all(&[a.clone(), b, a]).expect("expand_all");
    assert_eq!(three.abilities, one.abilities, "CR 702.155c: redundant");
}

/// CR 702.156a: ravenous represents a replacement effect ("This permanent enters with X +1/+1
/// counters on it") and a triggered ability ("When this permanent enters, if X is 5 or more,
/// draw a card"), whose "if" is an intervening "if" clause (CR 603.4).
#[test]
fn req_dsl_014_ravenous_replacement_and_intervening_if_trigger() {
    let e = ex_valid("RAVENOUS");
    assert!(
        !e.replacements().is_empty(),
        "RAVENOUS: enters-with replacement"
    );
    let ts = e.triggered();
    assert!(!ts.is_empty(), "RAVENOUS: enters trigger");
    assert!(
        ts.iter()
            .any(|t| t.intervening_if.is_some() || t.base.condition.is_some()),
        "RAVENOUS: the trigger has the 'if X is 5 or more' condition"
    );
    none_of("RAVENOUS", &e, A);
}

/// CR 702.158a-c: space sculptor gives sector designations (a state-based choice, CR
/// 704.5u); it is not an activated or spell ability.
#[test]
fn req_dsl_014_space_sculptor_static_only() {
    let e = ex_valid("SPACE_SCULPTOR");
    assert!(count_kind(&e, S) >= 1);
    none_of("SPACE_SCULPTOR", &e, A);
    none_of("SPACE_SCULPTOR", &e, "SPELL");
}

/// CR 702.160a: prototype gives a secondary set of power, toughness and mana cost
/// characteristics; each of the three is carried and changes the expansion.
#[test]
fn req_dsl_014_prototype_carries_cost_power_toughness() {
    carries_and_varies("PROTOTYPE", "cost", cost_a(), cost_b());
    carries_and_varies("PROTOTYPE", "power", json!(7), json!(11));
    carries_and_varies("PROTOTYPE", "toughness", json!(13), json!(17));
    let e = ex(
        "PROTOTYPE",
        json!({"cost": cost_a(), "power": 0, "toughness": 0}),
    );
    assert!(count_kind(&e, S) >= 1, "PROTOTYPE 0/0 is accepted");
    none_of("PROTOTYPE", &e, A);
}

/// CR 702.161a: "During your turn, this permanent is an artifact creature in addition to its
/// other types": a static effect, not activated.
#[test]
fn req_dsl_014_living_metal_static_only() {
    let e = ex_valid("LIVING_METAL");
    assert!(count_kind(&e, S) >= 1);
    none_of("LIVING_METAL", &e, A);
    none_of("LIVING_METAL", &e, "SPELL");
}

/// CR 702.162a: "More Than Meets the Eye [cost]" means "You may cast this card converted by
/// paying [cost] rather than its mana cost": the cost is carried.
#[test]
fn req_dsl_014_more_than_meets_the_eye_carries_cost() {
    carries_and_varies("MORE_THAN_MEETS_THE_EYE", "cost", cost_a(), cost_b());
    none_of(
        "MORE_THAN_MEETS_THE_EYE",
        &ex_valid("MORE_THAN_MEETS_THE_EYE"),
        A,
    );
}

/// CR 702.163a: Arm Reinforcements is a triggered ability ("When this Equipment enters, create a
/// 2/2 red Rebel creature token, then attach this Equipment to it").
#[test]
fn req_dsl_014_arm_reinforcements_is_triggered() {
    let e = ex_valid("ARM_REINFORCEMENTS");
    let ts = e.triggered();
    assert!(!ts.is_empty());
    assert!(
        ts.iter().any(|t| !t.effect.is_empty()),
        "ARM_REINFORCEMENTS: creates and attaches"
    );
    none_of("ARM_REINFORCEMENTS", &e, A);
}

/// CR 702.165a: "Backup N" means "When this creature enters, put N +1/+1 counters on target
/// creature. If that's another creature, it also gains the non-backup abilities ... until end
/// of turn": N is carried, the trigger targets, and the granted ability changes the expansion.
#[test]
fn req_dsl_014_backup_carries_n_targets_and_grants_ability() {
    carries_and_varies("BACKUP", "n", json!(7), json!(11));
    let plain = ex_valid("BACKUP");
    let ts = plain.triggered();
    assert!(!ts.is_empty());
    assert!(
        ts.iter()
            .any(|t| t.targets.as_ref().is_some_and(|v| !v.is_empty())),
        "BACKUP: put N counters on target creature"
    );
    none_of("BACKUP", &plain, A);
    let mut p = valid_params("BACKUP");
    p.insert("ability".to_owned(), granted("test.granted.a0", 2));
    let with = try_ex("BACKUP", p).expect("BACKUP with an ability");
    assert_ne!(
        with, plain,
        "BACKUP: the granted ability changes the expansion"
    );
    assert!(
        contains(&js(&with), &draw(2)),
        "BACKUP: the granted ability is carried"
    );
    let mut p = valid_params("BACKUP");
    p.insert("ability".to_owned(), granted_keyword());
    let kw = try_ex("BACKUP", p).expect("BACKUP granting a keyword ability");
    assert!(
        contains(&js(&kw), &json!("FLYING")),
        "BACKUP: the granted keyword is carried"
    );
}

/// CR 702.167a: "Craft with [materials] [cost]" means "[Cost], Exile this permanent, Exile
/// [materials] ...: Return this card to the battlefield transformed ... Activate only as a
/// sorcery."
#[test]
fn req_dsl_014_craft_activated_sorcery_with_cost_and_materials() {
    carries_and_varies("CRAFT", "cost", cost_a(), cost_b());
    let e = ex_valid("CRAFT");
    let acts = abilities_of(&e, A);
    assert!(!acts.is_empty());
    let a = acts[0];
    assert!(contains(&ajs(a), &cost_a()), "CRAFT: pays the cost");
    assert!(
        contains(&ajs(a), &q_artifact()),
        "CRAFT: exiles the materials"
    );
    assert!(has_str(a, "SORCERY"), "CRAFT: only as a sorcery");
    let mut p = valid_params("CRAFT");
    p.insert(
        "materials".to_owned(),
        json!([{"pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}}]),
    );
    assert_ne!(
        try_ex("CRAFT", p).expect("expands"),
        e,
        "CRAFT: materials change the expansion"
    );
}

/// CR 702.168a: "Disguise [cost]" lets the card be cast face down; CR 702.168d turns it face
/// up by paying the disguise cost: the cost is carried.
#[test]
fn req_dsl_014_disguise_carries_cost() {
    carries_and_varies("DISGUISE", "cost", cost_a(), cost_b());
}

/// CR 702.169a, 702.169d: "Solved" is followed by ability text; for an activated ability it
/// means "[Ability text]. Activate only if this Case is solved."
#[test]
fn req_dsl_014_solved_wraps_given_ability() {
    // R10 correction (tester brief R4-test.md: "Generated ability ids are <instance ability
    // id>.k<N>"; R2-test.md requirement 7: do not assert node field names the brief does not
    // give): CR 702.169d "[Ability text]. Activate only if this Case is solved." adds a
    // restriction and the id is re-issued, so the given ability cannot appear verbatim as a
    // subtree (the former carries_and_varies call required that). The assertions below keep the
    // brief's "carries the given value, different values differ" and prove the restriction.
    let cost = json!([{"cost": "TAP_SOURCE"}]);
    let mut expansions = Vec::new();
    for (aid, n) in [("test.granted.a0", 1), ("test.granted.a1", 2)] {
        let given = granted(aid, n);
        let mut p = valid_params("SOLVED");
        p.insert("ability".to_owned(), given.clone());
        let e = try_ex("SOLVED", p).unwrap_or_else(|e| panic!("SOLVED: {e:?}"));
        assert!(
            contains(&js(&e), &cost),
            "SOLVED: the given cost appears in {}",
            js(&e)
        );
        assert!(
            contains(&js(&e), &json!([draw(n)])),
            "SOLVED: the given effect draw({n}) appears in {}",
            js(&e)
        );
        // The generated ACTIVATED ability is not the given one re-identified as
        // "<instance ability id>.k0": a CR 702.169d restriction was added.
        let mut reidentified = given;
        reidentified["abilityId"] = json!("test.card.a0.k0");
        let acts = abilities_of(&e, A);
        assert!(
            !acts.is_empty() && acts.iter().all(|a| ajs(a) != reidentified),
            "SOLVED: the ACTIVATED ability carries an added restriction (702.169d): {}",
            js(&e)
        );
        expansions.push(e);
    }
    assert_ne!(
        expansions[0], expansions[1],
        "SOLVED: different abilities give different expansions"
    );
    let e = ex_valid("SOLVED");
    let acts = abilities_of(&e, A);
    assert!(
        !acts.is_empty(),
        "SOLVED: an activated ability stays activated (702.169d)"
    );
    assert!(
        acts.iter().any(|a| contains(&ajs(a), &draw(1))),
        "SOLVED: the ability text is carried"
    );
}

/// CR 702.171a: "Saddle N" means "Tap any number of other untapped creatures you control with
/// total power N or greater: This permanent becomes saddled until end of turn. Activate only
/// as a sorcery."
#[test]
fn req_dsl_014_saddle_activated_sorcery_carries_n() {
    carries_and_varies("SADDLE", "n", json!(7), json!(11));
    let e = ex_valid("SADDLE");
    let acts = abilities_of(&e, A);
    assert!(!acts.is_empty());
    assert!(
        acts.iter().all(|a| has_str(a, "SORCERY")),
        "SADDLE: only as a sorcery"
    );
}
