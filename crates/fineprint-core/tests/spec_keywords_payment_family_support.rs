// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the payment-method keyword spec tests (REQ-DSL-014, REQ-CAST-001,
//! REQ-DOC-001; CR 601.2f, 601.2h, 702.51, 702.126, 702.66, 702.132, 701.67). Black-box:
//! written from the #73 FP-071 Independent Tester brief (its pinned contract) only; nothing here
//! reads the implementation of the macros or of the payment helpers.
//!
//! `spec_keywords_payment_family.rs` includes this file with `#[path]`; on its own it is an
//! empty test target. Nothing here is card data (R5): costs are bare mana, objects are bare ids,
//! ability ids are invented.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use fineprint_base::ids::ObjectId;
use fineprint_base::prng::Pcg64Dxsm;
use fineprint_core::casting::{
    CostBasis, LockedCost, ManaComponent, ManaPart, determine_total_cost,
};
use fineprint_core::keywords::{Expansion, KeywordRegistry, MethodUse, Pays};
use fineprint_core::layers::CostStages;
use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, CostAST, KeywordInstanceAST, RuleModification,
};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::mana::{Color, ManaCostDSL};
use serde_json::{Map, Value};

/// The four payment-method macro ids of the brief, ascending.
pub const PAYMENT: [&str; 4] = ["ASSIST", "CONVOKE", "DELVE", "IMPROVISE"];

/// The expected metadata of one macro: id, name, cr_ref, cr_rules, redundant?
pub struct Meta {
    pub id: &'static str,
    pub name: &'static str,
    pub cr_ref: &'static str,
    pub cr_rules: &'static [&'static str],
    pub redundant: bool,
    /// The `"method"` label.
    pub label: &'static str,
    /// The `"action"` param.
    pub action: &'static str,
    /// The `"objectKind"` param.
    pub object_kind: &'static str,
    /// The `"pays"` param.
    pub pays: &'static [&'static str],
}

/// The pinned table of the brief (semantics items 1 and 2).
pub const METAS: [Meta; 4] = [
    // CR 702.132a (no multiple-instance sub-rule: independent).
    Meta {
        id: "ASSIST",
        name: "Assist",
        cr_ref: "702.132",
        cr_rules: &["702.132a"],
        redundant: false,
        label: "assist",
        action: "OTHER_PLAYER_PAYS",
        object_kind: "PLAYER",
        pays: &["GENERIC"],
    },
    // CR 702.51a-d.
    Meta {
        id: "CONVOKE",
        name: "Convoke",
        cr_ref: "702.51",
        cr_rules: &["702.51a", "702.51b", "702.51c", "702.51d"],
        redundant: true,
        label: "convoke",
        action: "TAP",
        object_kind: "CREATURE",
        pays: &["COLORED", "GENERIC"],
    },
    // CR 702.66a-c.
    Meta {
        id: "DELVE",
        name: "Delve",
        cr_ref: "702.66",
        cr_rules: &["702.66a", "702.66b", "702.66c"],
        redundant: true,
        label: "delve",
        action: "EXILE",
        object_kind: "CARD_IN_OWN_GRAVEYARD",
        pays: &["GENERIC"],
    },
    // CR 702.126a-c.
    Meta {
        id: "IMPROVISE",
        name: "Improvise",
        cr_ref: "702.126",
        cr_rules: &["702.126a", "702.126b", "702.126c"],
        redundant: true,
        label: "improvise",
        action: "TAP",
        object_kind: "ARTIFACT",
        pays: &["GENERIC"],
    },
];

/// The registry under test.
pub fn reg() -> KeywordRegistry {
    KeywordRegistry::with_payment()
}

/// A keyword instance with ability id `id` and optional params (a JSON object; any other JSON
/// value is stored as an empty params map).
pub fn inst(id: &str, keyword: &str, params: Option<Value>) -> KeywordInstanceAST {
    let params = params.map(|v| match v {
        Value::Object(m) => m.into_iter().collect::<BTreeMap<String, Value>>(),
        _ => BTreeMap::new(),
    });
    KeywordInstanceAST {
        base: AbilityBase::new(id),
        keyword: keyword.to_owned(),
        params,
    }
}

/// Expands one parameterless instance (ability id `p1`); panics with the error.
pub fn expand(keyword: &str) -> Expansion {
    reg()
        .expand(&inst("p1", keyword, None))
        .unwrap_or_else(|e| panic!("{keyword} should expand: {e:?}"))
}

/// Every generated RULE node.
pub fn rules(e: &Expansion) -> Vec<RuleModification> {
    e.rules().into_iter().cloned().collect()
}

/// Every ability round-trips through the DSL's canonical encoding.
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
            "{what}: stable bytes"
        );
    }
}

/// An object id.
pub fn oid(n: u64) -> ObjectId {
    ObjectId::new(n)
}

/// A use paying one generic mana with object `n` (no colors).
pub fn g(n: u64) -> MethodUse {
    MethodUse {
        object: oid(n),
        colors: Vec::new(),
        pays: Pays::Generic,
    }
}

/// A use paying one generic mana with object `n` that has `colors`.
pub fn g_col(n: u64, colors: &[Color]) -> MethodUse {
    MethodUse {
        object: oid(n),
        colors: colors.to_vec(),
        pays: Pays::Generic,
    }
}

/// A use paying one mana of `pay` with object `n` that has `colors`.
pub fn c(n: u64, colors: &[Color], pay: Color) -> MethodUse {
    MethodUse {
        object: oid(n),
        colors: colors.to_vec(),
        pays: Pays::Color(pay),
    }
}

/// The mana component of a plain mana cost text such as `"{3}{G}{G}"`.
pub fn mana(text: &str) -> ManaComponent {
    let dsl = ManaCostDSL::parse(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
    let basis = CostBasis::from_mana_cost(Some(&dsl), None, &[], Vec::new())
        .unwrap_or_else(|e| panic!("{text}: {e:?}"));
    match basis.mana {
        ManaPart::Payable(m) => m,
        ManaPart::Unpayable => panic!("{text} is unpayable"),
    }
}

/// A basis from a mana cost text with non-mana items.
pub fn basis(text: &str, other: Vec<CostAST>) -> CostBasis {
    let dsl = ManaCostDSL::parse(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
    CostBasis::from_mana_cost(Some(&dsl), None, &[], other)
        .unwrap_or_else(|e| panic!("{text}: {e:?}"))
}

/// The locked total cost of `basis` plus `additional`, with no cost effects (CR 601.2f).
pub fn lock(basis: &CostBasis, additional: &[CostBasis]) -> LockedCost {
    determine_total_cost(basis, additional, &CostStages::default(), &[])
        .unwrap_or_else(|e| panic!("the total cost locks: {e:?}"))
}

/// The payable mana part of a locked cost.
pub fn locked_mana(l: &LockedCost) -> ManaComponent {
    match l.mana() {
        ManaPart::Payable(m) => *m,
        ManaPart::Unpayable => panic!("unpayable"),
    }
}

/// The eight fields in canonical order (generic, W, U, B, R, G, colorless, snow).
pub fn fields(m: &ManaComponent) -> [u64; 8] {
    [
        m.generic,
        m.white,
        m.blue,
        m.black,
        m.red,
        m.green,
        m.colorless,
        m.snow,
    ]
}

/// Whether `a <= b` in every component.
pub fn leq(a: &ManaComponent, b: &ManaComponent) -> bool {
    fields(a).iter().zip(fields(b).iter()).all(|(x, y)| x <= y)
}

/// The `citations` object of docs/cr-citations.json (a test-time read of a repository file,
/// not a rules path).
pub fn citations() -> Map<String, Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("docs")
        .join("cr-citations.json");
    let bytes =
        std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let doc: Value = serde_json::from_slice(&bytes).expect("cr-citations.json is JSON");
    doc.get("citations")
        .and_then(Value::as_object)
        .cloned()
        .expect("a citations object")
}

// ---------------------------------------------------------------------------------------------
// Seeded random generation (R3: Pcg64Dxsm with fixed seeds only; the crate has no proptest
// dev-dependency)
// ---------------------------------------------------------------------------------------------

/// Fixed seeds of the property loops.
pub const SEEDS: [u64; 4] = [0x7301, 0x7302, 0xdead_0073, 0x0f0f_7373];

/// A deterministic generator.
pub struct Gen(pub Pcg64Dxsm);

impl Gen {
    pub fn new(seed: u64) -> Gen {
        Gen(Pcg64Dxsm::from_u64_seed(seed))
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.0.next_bounded(n).unwrap_or(0)
    }
    pub fn chance(&mut self, num: u64, den: u64) -> bool {
        self.below(den) < num
    }
    pub fn color(&mut self) -> Color {
        Color::ALL[self.below(5) as usize]
    }
    /// A remaining component with small amounts (0..=3 each).
    pub fn remaining(&mut self) -> ManaComponent {
        ManaComponent {
            generic: self.below(4),
            white: self.below(4),
            blue: self.below(4),
            black: self.below(4),
            red: self.below(4),
            green: self.below(4),
            colorless: self.below(3),
            snow: self.below(3),
        }
    }
    /// A random set of colors (possibly empty), ascending, distinct.
    pub fn colors(&mut self) -> Vec<Color> {
        Color::ALL
            .iter()
            .copied()
            .filter(|_| self.chance(1, 3))
            .collect()
    }
    /// Up to `max` random uses (valid or not) over object ids `1..=ids`.
    pub fn uses(&mut self, max: u64, ids: u64) -> Vec<MethodUse> {
        let n = self.below(max + 1);
        (0..n)
            .map(|_| {
                let object = oid(1 + self.below(ids));
                let colors = self.colors();
                let pays = if self.chance(1, 2) {
                    Pays::Generic
                } else {
                    Pays::Color(self.color())
                };
                MethodUse {
                    object,
                    colors,
                    pays,
                }
            })
            .collect()
    }
    /// Random bytes of length `0..max`.
    pub fn bytes(&mut self, max: u64) -> Vec<u8> {
        let n = self.below(max);
        (0..n).map(|_| self.below(256) as u8).collect()
    }
    /// A random JSON value of bounded depth.
    pub fn json(&mut self, depth: u32) -> Value {
        let top = if depth == 0 { 5 } else { 7 };
        match self.below(top) {
            0 => Value::Null,
            1 => Value::Bool(self.chance(1, 2)),
            2 => Value::from(self.below(1000) as i64 - 500),
            3 => Value::String(
                ["SELF", "GENERIC", "x", "", "keyword"][self.below(5) as usize].to_owned(),
            ),
            4 => Value::String(String::from_utf8_lossy(&self.bytes(8)).into_owned()),
            5 => Value::Array((0..self.below(3)).map(|_| self.json(depth - 1)).collect()),
            _ => {
                let mut m = Map::new();
                for _ in 0..self.below(3) {
                    let k = self.key();
                    m.insert(k, self.json(depth - 1));
                }
                Value::Object(m)
            }
        }
    }
    /// A random params key: sometimes one of the generated param names, sometimes junk.
    pub fn key(&mut self) -> String {
        const KEYS: [&str; 10] = [
            "keyword",
            "objects",
            "method",
            "changesTotalCost",
            "timing",
            "action",
            "objectKind",
            "pays",
            "cost",
            "n",
        ];
        if self.chance(3, 4) {
            KEYS[self.below(KEYS.len() as u64) as usize].to_owned()
        } else {
            String::from_utf8_lossy(&self.bytes(6)).into_owned()
        }
    }
}
