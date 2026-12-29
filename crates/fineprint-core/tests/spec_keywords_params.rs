// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Robustness spec tests of keyword parameters (REQ-DSL-014, R12): missing, unknown, wrongly
//! typed, float, null, nested and huge parameter values give the right `KeywordError` and never
//! panic; a deterministic bounded random-JSON run over every macro never panics. Black-box:
//! written from the #70 FP-068 Independent Tester brief and the parameter schemas of
//! docs/DECISIONS.md "#70 FP-068 — Keyword macro registry". CR 702.21b: X stays unevaluated.

#[path = "spec_keywords_support.rs"]
mod kw;

use fineprint_core::keywords::{EVERGREEN_IDS, KeywordError, KeywordRegistry};
use kw::*;
use serde_json::{Map, Value, json};

/// The keywords that take no parameter at all.
const NO_PARAMS: [&str; 13] = [
    "DEATHTOUCH",
    "DEFENDER",
    "DOUBLE_STRIKE",
    "FIRST_STRIKE",
    "FLASH",
    "FLYING",
    "HASTE",
    "INDESTRUCTIBLE",
    "LIFELINK",
    "MENACE",
    "REACH",
    "SHROUD",
    "VIGILANCE",
];

/// `(keyword, the minimal valid params)` for the keywords with parameters.
fn with_params() -> Vec<(&'static str, Value)> {
    vec![
        ("WARD", json!({"cost": [life_cost(1)]})),
        ("EQUIP", json!({"cost": [mana_cost("{1}")]})),
        ("ENCHANT", json!({"object": {"pred": "IS_CREATURE"}})),
        ("HEXPROOF", json!({})),
        ("PROTECTION", json!({"from": [q_black()]})),
        ("TRAMPLE", json!({})),
    ]
}

fn ex(keyword: &str, params: Value) -> Result<fineprint_core::keywords::Expansion, KeywordError> {
    registry().expand(&inst("a1", keyword, Some(params)))
}

fn set(base: &Value, key: &str, v: Value) -> Value {
    let mut m = base.as_object().cloned().unwrap_or_default();
    m.insert(key.to_owned(), v);
    Value::Object(m)
}

fn is_bad(r: &Result<fineprint_core::keywords::Expansion, KeywordError>, k: &str, p: &str) -> bool {
    matches!(r, Err(KeywordError::BadParam { keyword, param, .. }) if keyword == k && param == p)
}

/// Nested arrays `depth` deep.
fn deep_array(depth: usize) -> Value {
    let mut v = json!(1);
    for _ in 0..depth {
        v = Value::Array(vec![v]);
    }
    v
}

/// A selector nested `depth` deep with NOT (a valid shape that is too deep to be sane).
fn deep_not(depth: usize) -> Value {
    let mut v = json!({"pred": "IS_CREATURE"});
    for _ in 0..depth {
        v = json!({"op": "NOT", "condition": v});
    }
    v
}

/// REQ-DSL-014: every keyword expands with its minimal valid params (the baseline the error
/// tests perturb); the parameterless keywords expand with none.
#[test]
fn req_dsl_014_minimal_params_expand() {
    for (k, p) in with_params() {
        assert!(ex(k, p).is_ok(), "{k}");
    }
    for k in NO_PARAMS {
        assert!(registry().expand(&bare(k)).is_ok(), "{k}");
    }
    let mut all: Vec<&str> = NO_PARAMS.to_vec();
    all.extend(with_params().iter().map(|(k, _)| *k));
    all.sort_unstable();
    let mut ids = EVERGREEN_IDS.to_vec();
    ids.sort_unstable();
    assert_eq!(all, ids, "every macro is covered");
}

/// REQ-DSL-014 (R12): any param on a parameterless keyword is `UnknownParam`, whatever its value.
#[test]
fn req_dsl_014_no_param_keyword_given_a_param() {
    for k in NO_PARAMS {
        for v in [
            json!(1),
            json!(null),
            json!(true),
            json!(1.5),
            json!({"x": [1]}),
            json!("s"),
        ] {
            let r = ex(k, json!({"from": v.clone()}));
            assert_eq!(
                r,
                Err(KeywordError::UnknownParam {
                    keyword: k.to_owned(),
                    param: "from".to_owned()
                }),
                "{k} {v}"
            );
        }
    }
}

/// REQ-DSL-014 (R12): an undeclared param next to valid ones is `UnknownParam`.
#[test]
fn req_dsl_014_unknown_param() {
    for (k, p) in with_params() {
        let r = ex(k, set(&p, "bogus", json!(1)));
        assert_eq!(
            r,
            Err(KeywordError::UnknownParam {
                keyword: k.to_owned(),
                param: "bogus".to_owned()
            }),
            "{k}"
        );
    }
}

/// REQ-DSL-014 (R12): an absent required param is `MissingParam` (no params object and an empty
/// one alike).
#[test]
fn req_dsl_014_missing_required_param() {
    for (k, p) in [
        ("WARD", "cost"),
        ("EQUIP", "cost"),
        ("ENCHANT", "object"),
        ("PROTECTION", "from"),
    ] {
        let want = Err(KeywordError::MissingParam {
            keyword: k.to_owned(),
            param: p.to_owned(),
        });
        assert_eq!(ex(k, json!({})), want, "{k} empty");
        assert_eq!(registry().expand(&inst("a1", k, None)), want, "{k} none");
        let only_optional = if k == "EQUIP" {
            json!({"luminary": true})
        } else {
            json!({})
        };
        assert_eq!(ex(k, only_optional), want, "{k} only optional");
    }
    // The optional ones may be absent.
    assert!(ex("HEXPROOF", json!({})).is_ok());
    assert!(ex("TRAMPLE", json!({})).is_ok());
}

/// The bad values for each `(keyword, param)`, by its JSON shape.
fn bad_values(k: &str, p: &str) -> Vec<Value> {
    let huge_str = Value::String("x".repeat(100_000));
    let huge_arr = Value::Array((0..10_000).map(|i| json!(i)).collect());
    let mut common = vec![
        json!(null),
        json!(1),
        json!(-1),
        json!(1.5),
        json!(-0.0),
        json!(1e300),
        deep_array(300),
        huge_arr,
        huge_str,
    ];
    match (k, p) {
        (_, "cost") => {
            common.extend([
                json!(true),
                json!("{2}"),
                json!([]),
                json!({}),
                json!([1]),
                json!([null]),
                json!([1.5]),
                json!([{"cost": "NOT_A_COST"}]),
                json!([{"cost": "PAY_LIFE", "amount": {"LITERAL": 1.5}}]),
                json!([{"type": "PAY_LIFE", "amount": 3}]),
            ]);
        }
        (_, "luminary" | "overLuminaries") => {
            common.extend([json!(0), json!("true"), json!([]), json!({}), json!([true])]);
        }
        ("EQUIP", "perTurn" | "perGame") => {
            common.retain(|v| v.as_u64() != Some(1));
            common.extend([json!(0), json!(true), json!(u64::MAX), json!("1")]);
        }
        ("EQUIP", "activationPrice") => {
            common.extend([
                json!(true),
                json!({}),
                json!({"op":"REDUCE","amount":{"LITERAL":1},"extra":true}),
                json!({"op":"OTHER","amount":{"LITERAL":1}}),
            ]);
        }
        (_, "restriction") => {
            common.extend([
                json!(true),
                json!("x"),
                json!([]),
                json!([q_red()]),
                json!({"pred": "NOT_A_PRED"}),
                json!({"pred": "HAS_COLOR", "value": 1.5}),
            ]);
        }
        ("ENCHANT", "object") => {
            common.extend([
                json!(true),
                json!("x"),
                json!([]),
                json!({"pred": "NOT_A_PRED"}),
                json!({"player": false}),
                json!({"player": 3}),
                json!({"player": 1.5}),
            ]);
        }
        ("HEXPROOF", "from") => {
            common.extend([
                json!(true),
                json!("x"),
                json!("EVERYTHING"),
                json!([]),
                json!({}),
                json!([1]),
                json!([null]),
                json!([1.5]),
                json!(["x"]),
                json!([{"pred": "NOT_A_PRED"}]),
            ]);
        }
        ("PROTECTION", "from") => {
            common.extend([
                json!(true),
                json!("x"),
                json!("EVERYTHING_ELSE"),
                json!([]),
                json!([1]),
                json!([null]),
                json!([1.5]),
                json!(["x"]),
                json!([{"pred": "NOT_A_PRED"}]),
                json!([{"player": 3}]),
                json!({"player": 1.5}),
            ]);
        }
        _ => panic!("no bad values for {k}.{p}"),
    }
    common
}

/// REQ-DSL-014 (R12): wrong types, floats, null, nested and huge values for every declared
/// param are `BadParam` naming that param; nothing panics.
#[test]
fn req_dsl_014_bad_values_are_bad_param() {
    let cases = [
        ("WARD", "cost"),
        ("EQUIP", "cost"),
        ("EQUIP", "luminary"),
        ("EQUIP", "restriction"),
        ("EQUIP", "perTurn"),
        ("EQUIP", "perGame"),
        ("EQUIP", "activationPrice"),
        ("ENCHANT", "object"),
        ("HEXPROOF", "from"),
        ("PROTECTION", "from"),
        ("TRAMPLE", "overLuminaries"),
    ];
    let base: std::collections::BTreeMap<&str, Value> = with_params().into_iter().collect();
    let mut failures = Vec::new();
    for (k, p) in cases {
        for v in bad_values(k, p) {
            let r = ex(k, set(&base[k], p, v.clone()));
            if !is_bad(&r, k, p) {
                let shown: String = v.to_string().chars().take(60).collect();
                failures.push(format!("{k}.{p} = {shown}: {r:?}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "not BadParam:\n{}",
        failures.join("\n")
    );
}

/// REQ-DSL-014 (R12): a valid-shaped but absurdly deep selector never panics (an error or an
/// expansion, both deterministic).
#[test]
fn req_dsl_014_deep_selectors_never_panic() {
    for depth in [8, 64, 200, 400] {
        for (k, p, base) in [
            ("ENCHANT", "object", json!({})),
            ("EQUIP", "restriction", json!({"cost": [mana_cost("{1}")]})),
        ] {
            let v = set(&base, p, deep_not(depth));
            let a = ex(k, v.clone());
            assert_eq!(a, ex(k, v), "{k} depth {depth}");
        }
        let v = json!({"from": [deep_not(depth)]});
        assert_eq!(ex("PROTECTION", v.clone()), ex("PROTECTION", v.clone()));
        assert_eq!(ex("HEXPROOF", v.clone()), ex("HEXPROOF", v));
    }
}

/// REQ-DSL-014 (CR 702.21b): an X ward cost is accepted and kept as written.
#[test]
fn req_dsl_014_ward_x_cost_accepted() {
    // CR 702.21b
    assert!(ex("WARD", json!({"cost": [mana_cost("{X}")]})).is_ok());
}

// ---------------------------------------------------------------------------------------------
// Bounded random JSON
// ---------------------------------------------------------------------------------------------

/// xorshift64* (fixed seed; no clock, R3/R7).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const KEYS: [&str; 14] = [
    "cost",
    "object",
    "from",
    "restriction",
    "luminary",
    "overLuminaries",
    "pred",
    "op",
    "conditions",
    "player",
    "value",
    "amount",
    "mana",
    "x",
];

const STRINGS: [&str; 12] = [
    "EVERYTHING",
    "PAY_LIFE",
    "PAY_MANA",
    "IS_CREATURE",
    "HAS_COLOR",
    "AND",
    "NOT",
    "{X}",
    "{2}{B}",
    "",
    "SELF",
    "\u{0}",
];

fn random_json(rng: &mut Rng, depth: u32) -> Value {
    let pick = if depth == 0 {
        rng.below(6)
    } else {
        rng.below(9)
    };
    match pick {
        0 => Value::Null,
        1 => Value::Bool(rng.below(2) == 0),
        2 => json!(rng.next() as i64),
        3 => {
            // A JSON float built from text (no float arithmetic in the test, R3).
            let text = format!("{}.{}e{}", rng.below(2001), rng.below(100), rng.below(5));
            serde_json::from_str(&text).unwrap_or(Value::Null)
        }
        4 => json!(STRINGS[rng.below(STRINGS.len() as u64) as usize]),
        5 => json!(rng.below(4)),
        6 | 7 => {
            let n = rng.below(4);
            let mut m = Map::new();
            for _ in 0..n {
                let k = KEYS[rng.below(KEYS.len() as u64) as usize];
                m.insert(k.to_owned(), random_json(rng, depth - 1));
            }
            Value::Object(m)
        }
        _ => {
            let n = rng.below(4);
            Value::Array((0..n).map(|_| random_json(rng, depth - 1)).collect())
        }
    }
}

/// REQ-DSL-014 (R12): random params on every macro never panic and are deterministic.
#[test]
fn req_dsl_014_random_params_never_panic() {
    let reg = KeywordRegistry::evergreen();
    let mut rng = Rng(0x00C0_FFEE_1234_5678);
    let mut ok = 0u32;
    let mut err = 0u32;
    for id in EVERGREEN_IDS {
        for _ in 0..400 {
            let mut m = Map::new();
            let n = rng.below(3);
            for _ in 0..n {
                let k = KEYS[rng.below(6) as usize];
                m.insert(k.to_owned(), random_json(&mut rng, 4));
            }
            let k = inst("a1", id, Some(Value::Object(m)));
            let a = reg.expand(&k);
            assert_eq!(a, reg.expand(&k), "{id}: deterministic");
            match a {
                Ok(_) => ok += 1,
                Err(_) => err += 1,
            }
            let _ = reg.expand_all(&[k.clone(), bare("FLYING"), k]);
        }
    }
    assert_eq!(ok + err, 400 * 19);
    assert!(err > 0);
}
