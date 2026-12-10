// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the cost and cast-modifying keyword macro spec tests (REQ-DSL-014,
//! REQ-CAST-001, REQ-CORE-007, REQ-TEST-001). Black-box: written from the #72 FP-070
//! Independent Tester brief (its pinned contract) only; nothing here reads the implementation
//! of the macros.
//!
//! `spec_keywords_cost_family.rs` includes this file with `#[path]`; on its own it is an empty
//! test target. Nothing here is card data (R5): costs are bare mana and life amounts, ability
//! ids are invented.

#![allow(dead_code)]

use std::collections::BTreeMap;

use fineprint_core::casting::{CostBasis, ManaComponent, ManaPart};
use fineprint_core::keywords::{Expansion, KeywordError, KeywordRegistry};
use fineprint_dsl::ability::{AbilityAST, AbilityBase, CostAST, KeywordInstanceAST};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Map, Value, json};

/// The 25 cost-family ids of the brief, ascending.
pub const COST: [&str; 25] = [
    "BARGAIN",
    "BESTOW",
    "BLITZ",
    "BUYBACK",
    "CASUALTY",
    "DASH",
    "DISTURB",
    "ENTWINE",
    "ESCALATE",
    "ESCAPE",
    "EVOKE",
    "FLASHBACK",
    "FORETELL",
    "FREERUNNING",
    "GIFT",
    "HARMONIZE",
    "IMPENDING",
    "KICKER",
    "MADNESS",
    "OFFSPRING",
    "OVERLOAD",
    "PLOT",
    "SPREE",
    "SQUAD",
    "WARP",
];

/// The fifteen alternative-cost keywords of the brief (`cost_kind` = Alternative), ascending.
pub const ALTERNATIVE: [&str; 15] = [
    "BESTOW",
    "BLITZ",
    "DASH",
    "DISTURB",
    "ESCAPE",
    "EVOKE",
    "FLASHBACK",
    "FORETELL",
    "FREERUNNING",
    "HARMONIZE",
    "IMPENDING",
    "MADNESS",
    "OVERLOAD",
    "PLOT",
    "WARP",
];

/// The eight additional-cost keywords of the brief (`cost_kind` = Additional), ascending.
pub const ADDITIONAL: [&str; 8] = [
    "BARGAIN",
    "BUYBACK",
    "CASUALTY",
    "ENTWINE",
    "GIFT",
    "KICKER",
    "OFFSPRING",
    "SQUAD",
];

/// The two mode-cost keywords of the brief (`cost_kind` = ModeCost).
pub const MODE_COST: [&str; 2] = ["ESCALATE", "SPREE"];

/// The additional / mode-cost keywords whose `times` may exceed 1.
pub const REPEATABLE: [&str; 4] = ["ESCALATE", "KICKER", "SPREE", "SQUAD"];

/// The heading rule of each macro (= its vocab `ruleRef`), as the brief lists it.
pub const CR_REFS: [(&str, &str); 25] = [
    ("BUYBACK", "702.27"),
    ("KICKER", "702.33"),
    ("FLASHBACK", "702.34"),
    ("MADNESS", "702.35"),
    ("ENTWINE", "702.42"),
    ("EVOKE", "702.74"),
    ("OVERLOAD", "702.96"),
    ("BESTOW", "702.103"),
    ("DASH", "702.109"),
    ("ESCALATE", "702.120"),
    ("ESCAPE", "702.138"),
    ("FORETELL", "702.143"),
    ("DISTURB", "702.146"),
    ("BLITZ", "702.152"),
    ("CASUALTY", "702.153"),
    ("SQUAD", "702.157"),
    ("BARGAIN", "702.166"),
    ("PLOT", "702.170"),
    ("SPREE", "702.172"),
    ("FREERUNNING", "702.173"),
    ("GIFT", "702.174"),
    ("OFFSPRING", "702.175"),
    ("IMPENDING", "702.176"),
    ("HARMONIZE", "702.180"),
    ("WARP", "702.185"),
];

/// The six GIFT kinds of the brief.
pub const GIFT_KINDS: [&str; 6] = [
    "FOOD",
    "CARD",
    "TAPPED_FISH",
    "EXTRA_TURN",
    "TREASURE",
    "OCTOPUS",
];

/// 2^53 - 1, the largest accepted `n` / `count`.
pub const MAX_N: u64 = (1u64 << 53) - 1;

/// The registry the brief prescribes: `KeywordRegistry::with_costs()`.
pub fn reg() -> KeywordRegistry {
    KeywordRegistry::with_costs()
}

/// A keyword instance with ability id `id` and optional params (a JSON object; any other JSON
/// value is stored as no params).
pub fn inst(id: &str, keyword: &str, params: Option<Value>) -> KeywordInstanceAST {
    let params = params.map(|v| match v {
        Value::Object(m) => m.into_iter().collect::<BTreeMap<String, Value>>(),
        _ => BTreeMap::new(),
    });
    let mut k = KeywordInstanceAST::new(AbilityBase::new(id), keyword);
    k.params = params;
    k
}

/// A keyword instance whose params map is given directly.
pub fn inst_map(id: &str, keyword: &str, params: BTreeMap<String, Value>) -> KeywordInstanceAST {
    let mut k = KeywordInstanceAST::new(AbilityBase::new(id), keyword);
    k.params = Some(params);
    k
}

/// `[{"cost":"PAY_MANA","mana":text}]` (the brief's cost wire form).
pub fn mana(text: &str) -> Value {
    json!([{"cost": "PAY_MANA", "mana": text}])
}

/// `{"cost":"PAY_MANA","mana":text}`.
pub fn mana_item(text: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": text})
}

/// `{"cost":"PAY_LIFE","amount":{"LITERAL":n}}`.
pub fn life_item(n: i64) -> Value {
    json!({"cost": "PAY_LIFE", "amount": {"LITERAL": n}})
}

/// `[{"cost":"PAY_LIFE","amount":{"LITERAL":n}}]` (the brief's cost wire form).
pub fn life(n: i64) -> Value {
    json!([life_item(n)])
}

/// The params a macro is declared with (brief): `(name, required)`.
pub fn declared(k: &str) -> Vec<(&'static str, bool)> {
    match k {
        "BARGAIN" | "SPREE" => vec![],
        "KICKER" => vec![("cost", true), ("multi", false)],
        "CASUALTY" => vec![("n", true)],
        "GIFT" => vec![("kind", true), ("permanent", false)],
        "ESCAPE" => vec![("cost", true), ("counters", false)],
        "IMPENDING" => vec![("cost", true), ("n", true)],
        _ => vec![("cost", true)],
    }
}

/// A valid params object for each macro (every required param, no optional one).
pub fn valid_params(k: &str) -> Value {
    match k {
        "BARGAIN" | "SPREE" => json!({}),
        "CASUALTY" => json!({"n": 2}),
        "GIFT" => json!({"kind": "CARD"}),
        "IMPENDING" => json!({"cost": mana("{1}{G}"), "n": 4}),
        _ => json!({"cost": mana("{1}{R}")}),
    }
}

/// `valid_params(k)` as a map.
pub fn valid_map(k: &str) -> BTreeMap<String, Value> {
    match valid_params(k) {
        Value::Object(m) => m.into_iter().collect(),
        _ => BTreeMap::new(),
    }
}

/// Expands one instance with [`reg`]; panics with the error.
pub fn expand(k: &KeywordInstanceAST) -> Expansion {
    reg()
        .expand(k)
        .unwrap_or_else(|e| panic!("{} should expand: {e:?}", k.keyword))
}

/// Expands `keyword` with ability id `a1` and `params`.
pub fn ex(keyword: &str, params: Value) -> Expansion {
    expand(&inst("a1", keyword, Some(params)))
}

/// The error of expanding `keyword` with `params` (panics if it expands).
pub fn err_of(keyword: &str, params: Option<Value>) -> KeywordError {
    match reg().expand(&inst("a1", keyword, params.clone())) {
        Err(e) => e,
        Ok(x) => panic!("{keyword} {params:?} should fail, expanded to {x:?}"),
    }
}

/// Whether `e` is `BadParam` for `keyword` / `param`.
pub fn is_bad(e: &KeywordError, keyword: &str, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { keyword: k, param: p, .. } if k == keyword && p == param)
}

/// The JSON of every generated ability.
pub fn abilities_json(e: &Expansion) -> Vec<Value> {
    e.abilities
        .iter()
        .map(|a| serde_json::to_value(a).expect("an ability serializes"))
        .collect()
}

/// `{"ref":"SELF"}`.
pub fn s() -> Value {
    json!({"ref": "SELF"})
}

/// Asserts the ability ids are `"<id>.k0"`, `"<id>.k1"`, ... in order and the count is `n`.
pub fn assert_ids(e: &Expansion, id: &str, n: usize, what: &str) {
    let ids: Vec<String> = e
        .abilities
        .iter()
        .map(|a| a.base().ability_id.clone())
        .collect();
    let want: Vec<String> = (0..n).map(|i| format!("{id}.k{i}")).collect();
    assert_eq!(ids, want, "{what}: ability ids / count");
}

/// The `kind` member of every generated ability, in order.
pub fn kinds(e: &Expansion) -> Vec<String> {
    abilities_json(e)
        .iter()
        .map(|a| a["kind"].as_str().unwrap_or("").to_owned())
        .collect()
}

/// Ability `i` is a STATIC ability with exactly one effect, a RULE of kind `kind` carrying
/// `"keyword": keyword` and `"objects": {"ref":"SELF"}`; returns the RULE as a JSON object.
pub fn rule(e: &Expansion, i: usize, kind: &str, keyword: &str) -> Map<String, Value> {
    let all = abilities_json(e);
    let a = all
        .get(i)
        .unwrap_or_else(|| panic!("{keyword}: no ability k{i} in {all:?}"));
    assert_eq!(a["kind"], json!("STATIC"), "{keyword}.k{i}: STATIC");
    let effects = a["effects"]
        .as_array()
        .unwrap_or_else(|| panic!("{keyword}.k{i}: effects array in {a}"));
    assert_eq!(effects.len(), 1, "{keyword}.k{i}: a single effect: {a}");
    let r = effects[0]
        .as_object()
        .unwrap_or_else(|| panic!("{keyword}.k{i}: effect object"))
        .clone();
    assert_eq!(r.get("type"), Some(&json!("RULE")), "{keyword}.k{i}: RULE");
    assert_eq!(r.get("kind"), Some(&json!(kind)), "{keyword}.k{i}: kind");
    assert_eq!(
        r.get("keyword"),
        Some(&json!(keyword)),
        "{keyword}.k{i}: keyword member"
    );
    assert_eq!(
        r.get("objects"),
        Some(&s()),
        "{keyword}.k{i}: objects = SELF"
    );
    r
}

/// Asserts the RULE has `member` equal to `want`.
pub fn has(r: &Map<String, Value>, member: &str, want: Value, what: &str) {
    assert_eq!(r.get(member), Some(&want), "{what}: {member}");
}

/// Asserts the RULE has no `member`.
pub fn lacks(r: &Map<String, Value>, member: &str, what: &str) {
    assert!(r.get(member).is_none(), "{what}: no {member} member: {r:?}");
}

/// Ability `i` as JSON (panics when absent).
pub fn ability(e: &Expansion, i: usize, what: &str) -> Value {
    abilities_json(e)
        .get(i)
        .cloned()
        .unwrap_or_else(|| panic!("{what}: no ability k{i}"))
}

/// Ability `i` has the JSON kind `kind`.
pub fn assert_kind(e: &Expansion, i: usize, kind: &str, what: &str) {
    assert_eq!(
        ability(e, i, what)["kind"],
        json!(kind),
        "{what}.k{i}: {kind}"
    );
}

/// Whether a predicate-valued member is present and non-empty (not null, not `{}`, not `[]`).
pub fn non_empty(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Object(m) => !m.is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => true,
    }
}

/// Ability `i` is TRIGGERED on an EVENT trigger whose event kind is one of `events`; when
/// `subject_self`, the event's `subject` is SELF; when `intervening`, it has a non-empty
/// `interveningIf`. Returns the ability JSON.
pub fn trig(
    e: &Expansion,
    i: usize,
    events: &[&str],
    subject_self: bool,
    intervening: bool,
    what: &str,
) -> Value {
    let a = ability(e, i, what);
    assert_eq!(a["kind"], json!("TRIGGERED"), "{what}.k{i}: TRIGGERED: {a}");
    assert_eq!(a["trigger"]["mode"], json!("EVENT"), "{what}.k{i}: EVENT");
    let ev = &a["trigger"]["event"];
    let kind = ev["kind"].as_str().unwrap_or("");
    assert!(
        events.contains(&kind),
        "{what}.k{i}: event kind {kind:?} not one of {events:?}: {a}"
    );
    if subject_self {
        assert_eq!(ev["subject"], s(), "{what}.k{i}: subject SELF: {a}");
    }
    if intervening {
        assert!(
            non_empty(&a["interveningIf"]),
            "{what}.k{i}: an intervening-if: {a}"
        );
    }
    a
}

/// Every ability round-trips through the DSL's canonical encoding (decode(encode(a)) = a, and
/// re-encoding gives the same bytes).
pub fn assert_round_trips(e: &Expansion, what: &str) {
    for a in &e.abilities {
        let bytes = to_canonical_vec(a).unwrap_or_else(|err| panic!("{what}: encodes: {err:?}"));
        let back: AbilityAST = serde_json::from_slice(&bytes).unwrap_or_else(|err| {
            panic!("{what}: decodes {}: {err}", String::from_utf8_lossy(&bytes))
        });
        assert_eq!(&back, a, "{what}: decode(encode(a)) = a");
        assert_eq!(
            to_canonical_vec(&back).expect("re-encodes"),
            bytes,
            "{what}: canonical bytes stable"
        );
    }
}

/// The canonical bytes of every ability.
pub fn canon(e: &Expansion) -> Vec<Vec<u8>> {
    e.abilities
        .iter()
        .map(|a| to_canonical_vec(a).expect("encodes"))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Cost bases (CR 601.2f)
// ---------------------------------------------------------------------------------------------

/// Decodes a JSON cost list into `CostAST`s.
pub fn cost_items(v: &Value) -> Vec<CostAST> {
    serde_json::from_value::<Vec<CostAST>>(v.clone())
        .unwrap_or_else(|e| panic!("the DSL decodes the cost {v}: {e}"))
}

/// Adds `b` into `a`, field by field.
pub fn add_comp(a: &mut ManaComponent, b: &ManaComponent) {
    a.generic += b.generic;
    a.white += b.white;
    a.blue += b.blue;
    a.black += b.black;
    a.red += b.red;
    a.green += b.green;
    a.colorless += b.colorless;
    a.snow += b.snow;
}

/// The payable component of a mana text.
pub fn comp(text: &str) -> ManaComponent {
    let mc = ManaCostDSL::parse(text).expect("test mana text parses");
    match CostBasis::from_mana_cost(Some(&mc), None, &[], Vec::new())
        .expect("basis builds")
        .mana
    {
        ManaPart::Payable(m) => m,
        ManaPart::Unpayable => panic!("payable text"),
    }
}

/// A cost basis from a list of cost items (the brief: mana from the PAY_MANA items, every
/// non-mana item into `other`, in order).
pub fn basis_of(items: &[CostAST]) -> CostBasis {
    let mut mana = ManaComponent::default();
    let mut other = Vec::new();
    for item in items {
        match item {
            CostAST::PayMana { mana: m } => {
                let b = CostBasis::from_mana_cost(Some(m), None, &[], Vec::new())
                    .expect("a fixed mana cost");
                match b.mana {
                    ManaPart::Payable(c) => add_comp(&mut mana, &c),
                    ManaPart::Unpayable => panic!("payable"),
                }
            }
            other_item => other.push(other_item.clone()),
        }
    }
    CostBasis {
        mana: ManaPart::Payable(mana),
        phyrexian_life: 0,
        other,
    }
}

// ---------------------------------------------------------------------------------------------
// Deterministic randomness (fixed seed; no clock, R3/R7)
// ---------------------------------------------------------------------------------------------

/// xorshift64*.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// Fisher-Yates.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i as u64 + 1) as usize;
            items.swap(i, j);
        }
    }
}
