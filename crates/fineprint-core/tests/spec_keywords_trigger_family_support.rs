// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the triggered and static keyword spec tests (REQ-DSL-014, REQ-DOC-001,
//! REQ-NFR-008; CR 702.40, 702.41, 702.43, 702.73, 702.79, 702.80, 702.85, 702.86, 702.90,
//! 702.93, 702.100, 702.108, 702.114, 702.164, 702.191). Black-box: written from the #74 FP-072
//! Independent Tester brief (its pinned contract) only; nothing here reads the implementation.
//!
//! `spec_keywords_trigger_family.rs` includes this file with `#[path]`; on its own it is an
//! empty test target. Nothing here is card data (R5): ability ids are invented
//! (`test.card_x.a0`), selectors are bare predicates.

#![allow(dead_code)]

use std::collections::BTreeMap;

use fineprint_base::prng::SplitMix64;
use fineprint_core::keywords::{Expansion, KeywordRegistry};
use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, EventKind, EventMatcher, KeywordInstanceAST, Trigger,
    TriggeredAbilityAST,
};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::effect::Instruction;
use serde_json::{Map, Value, json};

/// The fifteen macro ids of the brief, ascending.
pub const TRIGGERS: [&str; 15] = [
    "AFFINITY",
    "ANNIHILATOR",
    "CASCADE",
    "CHANGELING",
    "DEVOID",
    "EVOLVE",
    "INCREMENT",
    "INFECT",
    "MODULAR",
    "PERSIST",
    "PROWESS",
    "STORM",
    "TOXIC",
    "UNDYING",
    "WITHER",
];

/// The macros with one required count `n` (CR 702.86a, 702.43a, 702.164a).
pub const COUNT_IDS: [&str; 3] = ["ANNIHILATOR", "MODULAR", "TOXIC"];

/// The macros with no params.
pub const NO_PARAM_IDS: [&str; 11] = [
    "CASCADE",
    "CHANGELING",
    "DEVOID",
    "EVOLVE",
    "INCREMENT",
    "INFECT",
    "PERSIST",
    "PROWESS",
    "STORM",
    "UNDYING",
    "WITHER",
];

/// The expected metadata of one macro: id, name, cr_ref, cr_rules, redundant?
pub struct Meta {
    pub id: &'static str,
    pub name: &'static str,
    pub cr_ref: &'static str,
    pub cr_rules: &'static [&'static str],
    pub redundant: bool,
}

/// The pinned metadata table of the brief.
pub const METAS: [Meta; 15] = [
    // CR 702.41a-b.
    Meta {
        id: "AFFINITY",
        name: "Affinity",
        cr_ref: "702.41",
        cr_rules: &["702.41a", "702.41b"],
        redundant: false,
    },
    // CR 702.86a-b.
    Meta {
        id: "ANNIHILATOR",
        name: "Annihilator",
        cr_ref: "702.86",
        cr_rules: &["702.86a", "702.86b"],
        redundant: false,
    },
    // CR 702.85a-c.
    Meta {
        id: "CASCADE",
        name: "Cascade",
        cr_ref: "702.85",
        cr_rules: &["702.85a", "702.85b", "702.85c"],
        redundant: false,
    },
    // CR 702.73a.
    Meta {
        id: "CHANGELING",
        name: "Changeling",
        cr_ref: "702.73",
        cr_rules: &["702.73a"],
        redundant: false,
    },
    // CR 702.114a.
    Meta {
        id: "DEVOID",
        name: "Devoid",
        cr_ref: "702.114",
        cr_rules: &["702.114a"],
        redundant: false,
    },
    // CR 702.100a-d.
    Meta {
        id: "EVOLVE",
        name: "Evolve",
        cr_ref: "702.100",
        cr_rules: &["702.100a", "702.100b", "702.100c", "702.100d"],
        redundant: false,
    },
    // CR 702.191a-b.
    Meta {
        id: "INCREMENT",
        name: "Increment",
        cr_ref: "702.191",
        cr_rules: &["702.191a", "702.191b"],
        redundant: false,
    },
    // CR 702.90a-f (702.90f: redundant).
    Meta {
        id: "INFECT",
        name: "Infect",
        cr_ref: "702.90",
        cr_rules: &[
            "702.90a", "702.90b", "702.90c", "702.90d", "702.90e", "702.90f",
        ],
        redundant: true,
    },
    // CR 702.43a-b.
    Meta {
        id: "MODULAR",
        name: "Modular",
        cr_ref: "702.43",
        cr_rules: &["702.43a", "702.43b"],
        redundant: false,
    },
    // CR 702.79a.
    Meta {
        id: "PERSIST",
        name: "Persist",
        cr_ref: "702.79",
        cr_rules: &["702.79a"],
        redundant: false,
    },
    // CR 702.108a-b.
    Meta {
        id: "PROWESS",
        name: "Prowess",
        cr_ref: "702.108",
        cr_rules: &["702.108a", "702.108b"],
        redundant: false,
    },
    // CR 702.40a-b.
    Meta {
        id: "STORM",
        name: "Storm",
        cr_ref: "702.40",
        cr_rules: &["702.40a", "702.40b"],
        redundant: false,
    },
    // CR 702.164a-c.
    Meta {
        id: "TOXIC",
        name: "Toxic",
        cr_ref: "702.164",
        cr_rules: &["702.164a", "702.164b", "702.164c"],
        redundant: false,
    },
    // CR 702.93a.
    Meta {
        id: "UNDYING",
        name: "Undying",
        cr_ref: "702.93",
        cr_rules: &["702.93a"],
        redundant: false,
    },
    // CR 702.80a-d (702.80d: redundant).
    Meta {
        id: "WITHER",
        name: "Wither",
        cr_ref: "702.80",
        cr_rules: &["702.80a", "702.80b", "702.80c", "702.80d"],
        redundant: true,
    },
];

/// The synthetic instance ability id of the brief.
pub const AID: &str = "test.card_x.a0";

/// The registry under test.
pub fn reg() -> KeywordRegistry {
    KeywordRegistry::with_triggers()
}

/// A synthetic quality selector: a creature on the battlefield (no card data, R5).
pub fn quality_a() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}

/// A second synthetic quality selector: a land on the battlefield.
pub fn quality_b() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_LAND"})
}

/// A keyword instance with ability id `id` and `params` (a JSON object; any other JSON value is
/// stored as an empty params map; `None` is absent params).
pub fn inst(id: &str, keyword: &str, params: Option<Value>) -> KeywordInstanceAST {
    let params = params.map(|v| match v {
        Value::Object(m) => m.into_iter().collect::<BTreeMap<String, Value>>(),
        _ => BTreeMap::new(),
    });
    let mut k = KeywordInstanceAST::new(AbilityBase::new(id), keyword);
    k.params = params;
    k
}

/// Valid params for `keyword` (n = 2 for the count macros, quality A for AFFINITY).
pub fn valid_params(keyword: &str) -> Option<Value> {
    match keyword {
        "ANNIHILATOR" | "MODULAR" | "TOXIC" => Some(json!({"n": 2})),
        "AFFINITY" => Some(json!({"quality": quality_a()})),
        _ => None,
    }
}

/// Expands `keyword` with valid params at ability id [`AID`]; panics with the error.
pub fn expand(keyword: &str) -> Expansion {
    expand_with(keyword, valid_params(keyword))
}

/// Expands `keyword` with `params` at ability id [`AID`]; panics with the error.
pub fn expand_with(keyword: &str, params: Option<Value>) -> Expansion {
    reg()
        .expand(&inst(AID, keyword, params.clone()))
        .unwrap_or_else(|e| panic!("{keyword} {params:?} should expand: {e:?}"))
}

/// The JSON form of an ability.
pub fn aj(a: &AbilityAST) -> Value {
    serde_json::to_value(a).unwrap_or_else(|e| panic!("ability serializes: {e}; {a:?}"))
}

/// The ability as TRIGGERED, or a panic naming `what`.
pub fn trig<'a>(a: &'a AbilityAST, what: &str) -> &'a TriggeredAbilityAST {
    match a {
        AbilityAST::Triggered(t) => t,
        other => panic!("{what}: expected a TRIGGERED ability, got {}", other.kind()),
    }
}

/// The event matcher of an EVENT trigger, or a panic naming `what`.
pub fn event<'a>(t: &'a TriggeredAbilityAST, what: &str) -> &'a EventMatcher {
    match &t.trigger {
        Trigger::Event(m) => m,
        other => panic!("{what}: expected an EVENT trigger, got {other:?}"),
    }
}

/// Asserts the event kind of `t`.
pub fn assert_event(t: &TriggeredAbilityAST, kind: EventKind, what: &str) {
    assert_eq!(event(t, what).kind, kind, "{what}: event kind");
}

/// Asserts the trigger subject is `{"ref":"SELF"}`.
pub fn assert_subject_self(t: &TriggeredAbilityAST, what: &str) {
    let m = event(t, what);
    let got = serde_json::to_value(&m.subject).expect("subject serializes");
    assert_eq!(got, json!({"ref": "SELF"}), "{what}: subject SELF");
}

/// Every instruction `op` in `v`, in pre-order (arrays in order). Only names of
/// [`Instruction::NAMES`] count, so selector and modification `op`s are skipped.
pub fn instr_ops(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    walk_ops(v, &mut out);
    out
}

fn walk_ops(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            if let Some(Value::String(op)) = m.get("op")
                && Instruction::NAMES.contains(&op.as_str())
            {
                out.push(op.clone());
            }
            for x in m.values() {
                walk_ops(x, out);
            }
        }
        Value::Array(a) => {
            for x in a {
                walk_ops(x, out);
            }
        }
        _ => {}
    }
}

/// The instruction ops of the effect of `t`.
pub fn effect_ops(t: &TriggeredAbilityAST) -> Vec<String> {
    let v = serde_json::to_value(&t.effect).expect("effect serializes");
    instr_ops(&v)
}

/// How many times `op` occurs in `ops`.
pub fn count_op(ops: &[String], op: &str) -> usize {
    ops.iter().filter(|o| o.as_str() == op).count()
}

/// Every JSON object in `v` (pre-order) for which `pred` holds.
pub fn find_objects<'a>(
    v: &'a Value,
    pred: &dyn Fn(&Map<String, Value>) -> bool,
) -> Vec<&'a Value> {
    let mut out = Vec::new();
    walk_objects(v, pred, &mut out);
    out
}

fn walk_objects<'a>(
    v: &'a Value,
    pred: &dyn Fn(&Map<String, Value>) -> bool,
    out: &mut Vec<&'a Value>,
) {
    match v {
        Value::Object(m) => {
            if pred(m) {
                out.push(v);
            }
            for x in m.values() {
                walk_objects(x, pred, out);
            }
        }
        Value::Array(a) => {
            for x in a {
                walk_objects(x, pred, out);
            }
        }
        _ => {}
    }
}

/// Whether `v` contains the integer `n` anywhere (bare or inside a value expression).
pub fn has_number(v: &Value, n: u64) -> bool {
    match v {
        Value::Number(x) => x.as_u64() == Some(n),
        Value::Object(m) => m.values().any(|x| has_number(x, n)),
        Value::Array(a) => a.iter().any(|x| has_number(x, n)),
        _ => false,
    }
}

/// Whether `v` contains the sub-value `needle` anywhere (equal JSON).
pub fn has_value(v: &Value, needle: &Value) -> bool {
    if v == needle {
        return true;
    }
    match v {
        Value::Object(m) => m.values().any(|x| has_value(x, needle)),
        Value::Array(a) => a.iter().any(|x| has_value(x, needle)),
        _ => false,
    }
}

/// Whether `v` contains the string `s` as a JSON string value anywhere.
pub fn has_string(v: &Value, s: &str) -> bool {
    match v {
        Value::String(x) => x == s,
        Value::Object(m) => m.values().any(|x| has_string(x, s)),
        Value::Array(a) => a.iter().any(|x| has_string(x, s)),
        _ => false,
    }
}

/// Whether a value expression or bare JSON is the literal integer 1.
pub fn is_one(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        Some(Value::Object(m)) => {
            m.len() == 1 && m.get("LITERAL").and_then(Value::as_i64) == Some(1)
        }
        _ => false,
    }
}

/// The `kind` member of every `PUT_COUNTERS` instruction in `v`.
pub fn counter_kinds(v: &Value) -> Vec<String> {
    find_objects(v, &|m| {
        m.get("op").and_then(Value::as_str) == Some("PUT_COUNTERS")
    })
    .into_iter()
    .filter_map(|o| o.get("kind").and_then(Value::as_str).map(str::to_owned))
    .collect()
}

/// Every ability round-trips through the DSL canonical encoding, with stable bytes.
pub fn assert_round_trips(e: &Expansion, what: &str) {
    for a in &e.abilities {
        let bytes = to_canonical_vec(a).unwrap_or_else(|err| panic!("{what}: encodes: {err:?}"));
        let again = to_canonical_vec(a).unwrap_or_else(|err| panic!("{what}: encodes: {err:?}"));
        assert_eq!(bytes, again, "{what}: identical bytes twice");
        let back: AbilityAST = serde_json::from_slice(&bytes).unwrap_or_else(|err| {
            panic!("{what}: decodes {}: {err}", String::from_utf8_lossy(&bytes))
        });
        assert_eq!(&back, a, "{what}: decode(encode(a)) = a");
        assert_eq!(
            to_canonical_vec(&back).expect("re-encodes"),
            bytes,
            "{what}: stable bytes"
        );
    }
}

/// `depth` nested single-member objects around `leaf`.
pub fn deep_object(depth: usize, leaf: Value) -> Value {
    let mut v = leaf;
    for _ in 0..depth {
        let mut m = Map::new();
        m.insert("a".to_owned(), v);
        v = Value::Object(m);
    }
    v
}

/// `depth` nested arrays around `leaf`.
pub fn deep_array(depth: usize, leaf: Value) -> Value {
    let mut v = leaf;
    for _ in 0..depth {
        v = Value::Array(vec![v]);
    }
    v
}

// ---------------------------------------------------------------------------------------------
// Seeded random generation (R3: SplitMix64 with fixed seeds only; the crate has no proptest
// dev-dependency)
// ---------------------------------------------------------------------------------------------

/// Fixed seeds of the property loops.
pub const SEEDS: [u64; 4] = [0x7401, 0x7402, 0xdead_0074, 0x0f0f_7474];

/// A deterministic generator.
pub struct Gen(pub SplitMix64);

impl Gen {
    pub fn new(seed: u64) -> Gen {
        Gen(SplitMix64::new(seed))
    }
    /// A value in `0..n` (`n > 0`; modulo bias is irrelevant to these tests).
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.0.next_u64() % n }
    }
    pub fn chance(&mut self, num: u64, den: u64) -> bool {
        self.below(den) < num
    }
    /// A valid instance of a random trigger-family keyword with ability id `id`.
    pub fn valid_instance(&mut self, id: &str) -> KeywordInstanceAST {
        let k = TRIGGERS[self.below(TRIGGERS.len() as u64) as usize];
        let params = match k {
            "ANNIHILATOR" | "MODULAR" | "TOXIC" => Some(json!({"n": 1 + self.below(20)})),
            "AFFINITY" => {
                Some(json!({"quality": if self.chance(1, 2) { quality_a() } else { quality_b() }}))
            }
            _ => {
                // Absent or empty params (the registry treats them alike).
                if self.chance(1, 2) {
                    None
                } else {
                    Some(json!({}))
                }
            }
        };
        inst(id, k, params)
    }
    /// Random bytes of length `0..max`.
    pub fn bytes(&mut self, max: u64) -> Vec<u8> {
        let n = self.below(max);
        (0..n).map(|_| self.below(256) as u8).collect()
    }
    /// A random hostile JSON value of bounded depth.
    pub fn json(&mut self, depth: u32) -> Value {
        let top = if depth == 0 { 9 } else { 13 };
        match self.below(top) {
            0 => Value::Null,
            1 => Value::Bool(self.chance(1, 2)),
            2 => Value::from(self.below(1000) as i64 - 500),
            3 => Value::from(u64::MAX - self.below(3)),
            4 => Value::from(i64::MIN + self.below(3) as i64),
            5 => {
                serde_json::from_str(["1.5", "1e308", "-0.0", "0.1", "2.0"][self.below(5) as usize])
                    .expect("float literal")
            }
            6 => Value::String(
                ["SELF", "n", "", "IS_CREATURE", "BATTLEFIELD", "1"][self.below(6) as usize]
                    .to_owned(),
            ),
            7 => Value::String(String::from_utf8_lossy(&self.bytes(8)).into_owned()),
            8 => Value::Object(Map::new()),
            9 => quality_a(),
            10 => Value::Array((0..self.below(4)).map(|_| self.json(depth - 1)).collect()),
            11 => {
                let leaf = self.json(0);
                if self.chance(1, 2) {
                    deep_object(200, leaf)
                } else {
                    deep_array(200, leaf)
                }
            }
            _ => {
                let mut m = Map::new();
                for _ in 0..self.below(4) {
                    let k = self.key();
                    m.insert(k, self.json(depth - 1));
                }
                Value::Object(m)
            }
        }
    }
    /// A random params key: mostly a real param or selector member name, sometimes junk.
    pub fn key(&mut self) -> String {
        const KEYS: [&str; 8] = [
            "n",
            "quality",
            "zones",
            "pred",
            "ref",
            "op",
            "conditions",
            "count",
        ];
        if self.chance(3, 4) {
            KEYS[self.below(KEYS.len() as u64) as usize].to_owned()
        } else {
            String::from_utf8_lossy(&self.bytes(6)).into_owned()
        }
    }
}
