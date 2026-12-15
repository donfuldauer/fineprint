// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the keyword-action spec tests (REQ-DSL-014, REQ-DOC-001; CR 701).
//! Black-box: written from the #75 FP-073 Independent Tester brief (its pinned contract) only;
//! nothing here reads the implementation.
//!
//! `spec_keywords_action_family.rs` includes this file with `#[path]`; on its own it is an
//! empty test target. Nothing here is card data (R5): the ability id is invented
//! (`test.card_x.a0`), selectors are references or bare zone filters, and the only instructions
//! are SHUFFLE and DRAW.

#![allow(dead_code)]

use std::collections::BTreeMap;

use fineprint_base::prng::SplitMix64;
use fineprint_core::keywords::{KeywordError, expand_action};
use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST};
use serde_json::{Map, Value, json};

/// The synthetic ability id every instance carries (R5).
pub const AID: &str = "test.card_x.a0";

/// The largest integer the DSL's value expressions carry (2^53 - 1).
pub const MAX_SAFE: u64 = (1u64 << 53) - 1;

/// The result of [`expand_action`].
pub type Res = Result<Vec<Instruction>, KeywordError>;

/// A2: the 36 vocabulary actions that map to an existing DSL instruction (id, op).
pub const DIRECT: [(&str, &str); 36] = [
    ("ATTACH", "ATTACH"),
    ("CAST", "CAST_FROM"),
    ("COUNTER", "COUNTER_SPELL"),
    ("CREATE", "CREATE_TOKEN"),
    ("DESTROY", "DESTROY"),
    ("DISCARD", "DISCARD"),
    ("EXCHANGE", "EXCHANGE_CONTROL"),
    ("EXILE", "MOVE"),
    ("FIGHT", "FIGHT"),
    ("GOAD", "GOAD"),
    ("MILL", "MILL"),
    ("PLAY", "PLAY_PERMISSION_GRANT"),
    ("REGENERATE", "REGENERATE"),
    ("REVEAL", "REVEAL"),
    ("SACRIFICE", "SACRIFICE"),
    ("SEARCH", "SEARCH_LIBRARY"),
    ("SHUFFLE", "SHUFFLE"),
    ("TAP_AND_UNTAP", "TAP_OR_UNTAP"),
    ("TRANSFORM", "TRANSFORM"),
    ("CONVERT", "CONVERT"),
    ("PROLIFERATE", "PROLIFERATE"),
    ("POPULATE", "POPULATE"),
    ("VOTE", "VOTE"),
    ("MANIFEST", "MANIFEST"),
    ("MELD", "MELD"),
    ("EXPLORE", "EXPLORE"),
    ("AMASS", "AMASS"),
    ("VENTURE_INTO_THE_DUNGEON", "VENTURE"),
    ("CONNIVE", "CONNIVE"),
    ("INCUBATE", "INCUBATE"),
    ("THE_RING_TEMPTS_YOU", "RING_TEMPTS"),
    ("DISCOVER", "DISCOVER"),
    ("CLOAK", "CLOAK"),
    ("WATERBEND", "WATERBEND"),
    ("BLIGHT", "BLIGHT"),
    ("EMPOWER_JACE", "EMPOWER_JACE"),
];

/// A2: the 35 action-macro ids, ascending in byte order.
pub const MACROS: [&str; 35] = [
    "ABANDON",
    "ACTIVATE",
    "ADAPT",
    "AIRBEND",
    "ASSEMBLE",
    "ASSIMILATE",
    "BEHOLD",
    "BOLSTER",
    "CLASH",
    "COLLECT_EVIDENCE",
    "DETAIN",
    "DOUBLE",
    "EARTHBEND",
    "ENDURE",
    "EXERT",
    "FACE_A_VILLAINOUS_CHOICE",
    "FATESEAL",
    "FORAGE",
    "HARNESS",
    "HEAL",
    "INVESTIGATE",
    "LEARN",
    "MANIFEST_DREAD",
    "MONSTROSITY",
    "OPEN_AN_ATTRACTION",
    "PLANESWALK",
    "RECRUIT",
    "ROLL_TO_VISIT_YOUR_ATTRACTIONS",
    "SCRY",
    "SET_IN_MOTION",
    "SUPPORT",
    "SURVEIL",
    "SUSPECT",
    "TIME_TRAVEL",
    "TRIPLE",
];

/// C1: the NATIVE group without params (CR 701.2, .33, .45, .48, .51, .31, .52, .32, .56).
pub const NATIVE_NO_PARAM: [&str; 9] = [
    "ACTIVATE",
    "ABANDON",
    "ASSEMBLE",
    "LEARN",
    "OPEN_AN_ATTRACTION",
    "PLANESWALK",
    "ROLL_TO_VISIT_YOUR_ATTRACTIONS",
    "SET_IN_MOTION",
    "TIME_TRAVEL",
];

/// C1: the whole NATIVE group (the nine above plus BEHOLD 701.4, CLASH 701.30, HEAL 701.69).
pub const NATIVE: [&str; 12] = [
    "ACTIVATE",
    "ABANDON",
    "ASSEMBLE",
    "LEARN",
    "OPEN_AN_ATTRACTION",
    "PLANESWALK",
    "ROLL_TO_VISIT_YOUR_ATTRACTIONS",
    "SET_IN_MOTION",
    "TIME_TRAVEL",
    "BEHOLD",
    "CLASH",
    "HEAL",
];

/// B4: the macros with an `n` param.
pub const N_IDS: [&str; 11] = [
    "FACE_A_VILLAINOUS_CHOICE",
    "SCRY",
    "SURVEIL",
    "FATESEAL",
    "MONSTROSITY",
    "BOLSTER",
    "SUPPORT",
    "ADAPT",
    "ENDURE",
    "EARTHBEND",
    "COLLECT_EVIDENCE",
];

/// The P/T forms of DOUBLE and TRIPLE (CR 701.10, 701.11a).
pub const PT_WHATS: [&str; 3] = ["POWER", "TOUGHNESS", "POWER_AND_TOUGHNESS"];

/// The durations E draws from.
pub const DURATIONS: [&str; 3] = [
    "UNTIL_END_OF_TURN",
    "UNTIL_YOUR_NEXT_TURN",
    "UNTIL_END_OF_COMBAT",
];

/// The counter kinds C4 tries.
pub const COUNTER_KINDS: [&str; 3] = ["+1/+1", "-1/-1", "shield"];

/// The player refs the brief names.
pub const PLAYER_REFS: [&str; 3] = ["CONTROLLER", "ACTIVE_PLAYER", "EACH_OPPONENT"];

/// A6: the PARAMETER TABLE, `(name, required)` per macro, in the brief's order.
pub fn param_table(id: &str) -> &'static [(&'static str, bool)] {
    match id {
        "BEHOLD" => &[("quality", true)],
        "CLASH" => &[("opponent", false)],
        "HEAL" | "DETAIN" | "SUSPECT" | "AIRBEND" | "ASSIMILATE" => &[("objects", true)],
        "SCRY" | "SURVEIL" => &[("n", true), ("player", false)],
        "FATESEAL" => &[("n", true), ("opponent", true)],
        "DOUBLE" => &[
            ("what", true),
            ("objects", false),
            ("player", false),
            ("kind", false),
            ("duration", false),
        ],
        "TRIPLE" => &[("what", true), ("objects", false), ("duration", false)],
        "MONSTROSITY" | "BOLSTER" | "SUPPORT" | "ADAPT" | "COLLECT_EVIDENCE" => &[("n", true)],
        "EXERT" | "HARNESS" => &[("objects", false)],
        "ENDURE" => &[("n", true), ("objects", false)],
        "EARTHBEND" => &[("n", true), ("objects", true)],
        "FACE_A_VILLAINOUS_CHOICE" => &[
            ("optionA", true),
            ("optionB", true),
            ("n", false),
            ("player", false),
        ],
        _ => &[],
    }
}

/// A5: the sub-rules pinned per macro (each must be in `cr_rules`).
pub fn pinned_rules(id: &str) -> &'static [&'static str] {
    match id {
        // CR 701.22a
        "SCRY" => &["701.22a"],
        // CR 701.25a
        "SURVEIL" => &["701.25a"],
        // CR 701.29a
        "FATESEAL" => &["701.29a"],
        // CR 701.16a
        "INVESTIGATE" => &["701.16a"],
        // CR 701.37a
        "MONSTROSITY" => &["701.37a"],
        // CR 701.39a
        "BOLSTER" => &["701.39a"],
        // CR 701.41a
        "SUPPORT" => &["701.41a"],
        // CR 701.46a
        "ADAPT" => &["701.46a"],
        // CR 701.63a
        "ENDURE" => &["701.63a"],
        // CR 701.66a
        "EARTHBEND" => &["701.66a"],
        // CR 701.59a
        "COLLECT_EVIDENCE" => &["701.59a"],
        // CR 701.70a
        "RECRUIT" => &["701.70a"],
        // CR 701.61a
        "FORAGE" => &["701.61a"],
        // CR 701.62a
        "MANIFEST_DREAD" => &["701.62a"],
        // CR 701.64a
        "HARNESS" => &["701.64a"],
        // CR 701.35a
        "DETAIN" => &["701.35a"],
        // CR 701.43a
        "EXERT" => &["701.43a"],
        // CR 701.65a
        "AIRBEND" => &["701.65a"],
        // CR 701.72a
        "ASSIMILATE" => &["701.72a"],
        // CR 701.60a
        "SUSPECT" => &["701.60a"],
        // CR 701.55a
        "FACE_A_VILLAINOUS_CHOICE" => &["701.55a"],
        // CR 701.10a-e
        "DOUBLE" => &["701.10a", "701.10b", "701.10c", "701.10d", "701.10e"],
        // CR 701.11a
        "TRIPLE" => &["701.11a"],
        _ => &[],
    }
}

// ---------------------------------------------------------------------------------------------
// Builders
// ---------------------------------------------------------------------------------------------

/// A keyword instance with `params` (a JSON object, or anything else meaning an empty map).
pub fn inst(keyword: &str, params: Option<Value>) -> KeywordInstanceAST {
    let params = params.map(|v| match v {
        Value::Object(m) => m.into_iter().collect::<BTreeMap<String, Value>>(),
        _ => BTreeMap::new(),
    });
    let mut k = KeywordInstanceAST::new(AbilityBase::new(AID), keyword);
    k.params = params;
    k
}

/// `expand_action` of `keyword` with `params`.
pub fn run(keyword: &str, params: Option<Value>) -> Res {
    expand_action(&inst(keyword, params))
}

/// `expand_action` that must succeed; also checks D1 to D3 on the result.
pub fn ok(keyword: &str, params: Option<Value>) -> Vec<Instruction> {
    let k = inst(keyword, params.clone());
    let r =
        expand_action(&k).unwrap_or_else(|e| panic!("{keyword} {params:?} should expand: {e:?}"));
    check_d(&k, &r);
    r
}

/// `{"ref": name}`.
pub fn rf(name: &str) -> Value {
    json!({ "ref": name })
}

/// The bare object selector the brief allows.
pub fn bare_sel() -> Value {
    json!({"zones": ["BATTLEFIELD"]})
}

/// The minimal option-A instruction (SHUFFLE).
pub fn shuffle_instr() -> Value {
    json!({"op": "SHUFFLE", "player": {"ref": "CONTROLLER"}})
}

/// The option-B instruction (DRAW one).
pub fn draw_instr() -> Value {
    json!({"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}})
}

/// A valid parameter set for every macro (n is used where the macro has `n`; `what` for
/// DOUBLE/TRIPLE is `POWER`).
pub fn valid_params(id: &str, n: u64) -> Option<Value> {
    match id {
        "BEHOLD" => Some(json!({"quality": bare_sel()})),
        "HEAL" | "DETAIN" | "SUSPECT" | "AIRBEND" | "ASSIMILATE" => {
            Some(json!({"objects": rf("SELF")}))
        }
        "SCRY" | "SURVEIL" | "MONSTROSITY" | "BOLSTER" | "SUPPORT" | "ADAPT" | "ENDURE"
        | "COLLECT_EVIDENCE" => Some(json!({ "n": n })),
        "FATESEAL" => Some(json!({"n": n, "opponent": rf("EACH_OPPONENT")})),
        "EARTHBEND" => Some(json!({"n": n, "objects": rf("SELF")})),
        "DOUBLE" | "TRIPLE" => Some(json!({"what": "POWER", "objects": rf("SELF")})),
        "FACE_A_VILLAINOUS_CHOICE" => {
            Some(json!({"optionA": [shuffle_instr()], "optionB": [draw_instr()]}))
        }
        _ => None,
    }
}

/// `params` as a mutable JSON map.
pub fn obj(v: Option<Value>) -> Map<String, Value> {
    match v {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// DSL normalization
// ---------------------------------------------------------------------------------------------

/// The DSL's normal form of an object selector, or `None` when the DSL refuses it.
pub fn norm_obj(v: &Value) -> Option<Value> {
    serde_json::from_value::<ObjectSelectorAST>(v.clone())
        .ok()
        .map(|s| serde_json::to_value(&s).expect("selector serializes"))
}

/// The DSL's normal form of a player selector, or `None` when the DSL refuses it.
pub fn norm_player(v: &Value) -> Option<Value> {
    serde_json::from_value::<PlayerSelectorAST>(v.clone())
        .ok()
        .map(|s| serde_json::to_value(&s).expect("selector serializes"))
}

/// The DSL's normal form of an instruction, or `None` when the DSL refuses it.
pub fn norm_instr(v: &Value) -> Option<Value> {
    serde_json::from_value::<Instruction>(v.clone())
        .ok()
        .map(|s| serde_json::to_value(&s).expect("instruction serializes"))
}

// ---------------------------------------------------------------------------------------------
// Result inspection (brief C: ops, text)
// ---------------------------------------------------------------------------------------------

/// Each instruction serialized.
pub fn vals(r: &[Instruction]) -> Vec<Value> {
    r.iter()
        .map(|i| serde_json::to_value(i).unwrap_or_else(|e| panic!("serializes: {e}; {i:?}")))
        .collect()
}

/// `text(result)`: all instructions as one JSON string.
pub fn text(r: &[Instruction]) -> String {
    serde_json::to_string(&vals(r)).expect("serializes")
}

/// `ops(result)`: every object whose `op` is in `Instruction::NAMES`, pre-order, any depth.
pub fn ops(r: &[Instruction]) -> Vec<String> {
    let mut out = Vec::new();
    for v in vals(r) {
        walk_ops(&v, &mut out);
    }
    out
}

/// `ops` of one JSON value.
pub fn ops_of(v: &Value) -> Vec<String> {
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

/// "Contains ops [a, b, c]": every op occurs and the first occurrences are in this order.
pub fn assert_ops_in_order(got: &[String], want: &[&str], what: &str) {
    let mut last: Option<usize> = None;
    for w in want {
        let pos = got
            .iter()
            .position(|g| g == w)
            .unwrap_or_else(|| panic!("{what}: ops {got:?} lack {w}"));
        if let Some(l) = last {
            assert!(
                pos > l,
                "{what}: first {w} (at {pos}) must follow the previous op (at {l}) in {got:?}"
            );
        }
        last = Some(pos);
    }
}

/// Every JSON object (at any depth) that satisfies `pred`, pre-order.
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

/// "n appears": the integer occurs bare or as `{"LITERAL": n}` anywhere.
pub fn has_number(v: &Value, n: u64) -> bool {
    match v {
        Value::Number(x) => x.as_u64() == Some(n),
        Value::Object(m) => m.values().any(|x| has_number(x, n)),
        Value::Array(a) => a.iter().any(|x| has_number(x, n)),
        _ => false,
    }
}

/// `needle` occurs as a sub-value of `v` (at any depth).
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

/// `1` or `{"LITERAL": 1}`.
pub fn is_one(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Number(n)) => n.as_u64() == Some(1),
        Some(Value::Object(m)) => {
            m.len() == 1 && m.get("LITERAL").and_then(Value::as_u64) == Some(1)
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------
// D: round trip and determinism
// ---------------------------------------------------------------------------------------------

/// D1 to D3 for one successful expansion of `k`.
pub fn check_d(k: &KeywordInstanceAST, r: &[Instruction]) {
    let what = format!("{} {:?}", k.keyword, k.params);
    // D3: non-empty.
    assert!(!r.is_empty(), "{what}: D3 the expansion is non-empty");
    // D1: deterministic.
    let again = expand_action(k).unwrap_or_else(|e| panic!("{what}: D1 second call failed: {e:?}"));
    assert_eq!(again.as_slice(), r, "{what}: D1 equal results twice");
    // D2: JSON and canonical round trip.
    for i in r {
        let v = serde_json::to_value(i).unwrap_or_else(|e| panic!("{what}: serializes: {e}"));
        let back: Instruction = serde_json::from_value(v.clone())
            .unwrap_or_else(|e| panic!("{what}: D2 decodes {v}: {e}"));
        assert_eq!(&back, i, "{what}: D2 decode(encode(i)) = i");
        let a = to_canonical_vec(i).unwrap_or_else(|e| panic!("{what}: canonical: {e:?}"));
        let b = to_canonical_vec(&back).unwrap_or_else(|e| panic!("{what}: canonical: {e:?}"));
        assert_eq!(a, b, "{what}: D2 identical canonical bytes");
    }
}

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

/// `MissingParam` naming `param`.
pub fn assert_missing(r: &Res, param: &str, what: &str) {
    match r {
        Err(KeywordError::MissingParam { param: p, .. }) => {
            assert_eq!(p, param, "{what}: MissingParam names the param");
        }
        other => panic!("{what}: expected MissingParam {{{param}}}, got {other:?}"),
    }
}

/// `UnknownParam` naming one of `keys`.
pub fn assert_unknown(r: &Res, keys: &[&str], what: &str) {
    match r {
        Err(KeywordError::UnknownParam { param, .. }) => assert!(
            keys.contains(&param.as_str()),
            "{what}: UnknownParam names {param:?}, not one of {keys:?}"
        ),
        other => panic!("{what}: expected UnknownParam in {keys:?}, got {other:?}"),
    }
}

/// `BadParam` naming `param`.
pub fn assert_bad(r: &Res, param: &str, what: &str) {
    match r {
        Err(KeywordError::BadParam { param: p, .. }) => {
            assert_eq!(p, param, "{what}: BadParam names the param");
        }
        other => panic!("{what}: expected BadParam {{{param}}}, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// C: expansion shape checks, for any valid parameter set
// ---------------------------------------------------------------------------------------------

fn s<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a Value> {
    p.get(k)
}

fn ref_name(v: &Value) -> Option<&str> {
    v.get("ref").and_then(Value::as_str)
}

fn assert_text(t: &str, needle: &str, what: &str) {
    assert!(
        t.contains(needle),
        "{what}: text must contain {needle:?}: {t}"
    );
}

/// C5: absent player means CONTROLLER; a given ref string appears.
fn check_player_default(p: &Map<String, Value>, key: &str, t: &str, what: &str) {
    match s(p, key) {
        None => assert_text(t, "CONTROLLER", &format!("{what} (default {key})")),
        Some(v) => {
            if let Some(name) = ref_name(v) {
                assert_text(t, name, &format!("{what} (given {key})"));
            }
        }
    }
}

/// C5: absent objects means SELF; a given ref string appears.
fn check_objects_default(p: &Map<String, Value>, t: &str, what: &str) {
    match s(p, "objects") {
        None => assert_text(t, "SELF", &format!("{what} (default objects)")),
        Some(v) => {
            if let Some(name) = ref_name(v) {
                assert_text(t, name, &format!("{what} (given objects)"));
            }
        }
    }
}

/// C1: the NATIVE_EFFECT shape.
pub fn check_native(id: &str, p: &Map<String, Value>, r: &[Instruction], what: &str) {
    assert_eq!(r.len(), 1, "{what}: exactly one instruction");
    let Instruction::NativeEffect(n) = &r[0] else {
        panic!("{what}: expected NATIVE_EFFECT, got {:?}", r[0]);
    };
    let want_id = format!("native.action.{}", id.to_lowercase());
    assert_eq!(n.id, want_id, "{what}: native id");
    assert_eq!(n.version, 1, "{what}: version 1");
    assert!(n.layers.is_none(), "{what}: no layers");
    assert!(n.rule_kinds.is_none(), "{what}: no ruleKinds");
    let v = &vals(r)[0];
    assert_eq!(v.get("op").and_then(Value::as_str), Some("NATIVE_EFFECT"));
    assert_eq!(v.get("id").and_then(Value::as_str), Some(want_id.as_str()));
    assert_eq!(v.get("version").and_then(Value::as_u64), Some(1));
    assert!(v.get("layers").is_none(), "{what}: no layers member");
    assert!(v.get("ruleKinds").is_none(), "{what}: no ruleKinds member");
    let mut want = Map::new();
    match id {
        "BEHOLD" => {
            let q = s(p, "quality").expect("BEHOLD has quality");
            want.insert("quality".into(), norm_obj(q).expect("valid quality"));
        }
        "CLASH" => {
            if let Some(o) = s(p, "opponent") {
                want.insert("opponent".into(), norm_player(o).expect("valid opponent"));
            }
        }
        "HEAL" => {
            let o = s(p, "objects").expect("HEAL has objects");
            want.insert("objects".into(), norm_obj(o).expect("valid objects"));
        }
        _ => {}
    }
    let got: Map<String, Value> = n.params.clone().into_iter().collect();
    assert_eq!(got, want, "{what}: native params");
    assert_eq!(
        v.get("params"),
        Some(&Value::Object(want)),
        "{what}: params member"
    );
}

/// C2 to C5: the shape of a successful expansion of `id` with the valid params `p`.
pub fn check_shape(id: &str, p: &Map<String, Value>, r: &[Instruction]) {
    let what = format!("{id} {}", Value::Object(p.clone()));
    let what = what.as_str();
    let t = text(r);
    let o = ops(r);
    let all = Value::Array(vals(r));
    let n = s(p, "n").and_then(Value::as_u64);
    if let Some(n) = n {
        assert!(has_number(&all, n), "{what}: n = {n} appears");
    }
    if NATIVE.contains(&id) {
        check_native(id, p, r, what);
        return;
    }
    match id {
        // CR 701.16a
        "INVESTIGATE" => {
            assert_eq!(r.len(), 1, "{what}: exactly one instruction");
            assert_eq!(o, vec!["CREATE_PREDEFINED_TOKEN".to_owned()], "{what}: ops");
            let v = &vals(r)[0];
            assert_eq!(
                v.get("kind").and_then(Value::as_str),
                Some("Clue"),
                "{what}: kind"
            );
            let c = v.get("count");
            assert!(
                c.is_none() || is_one(c),
                "{what}: count absent or 1, got {c:?}"
            );
        }
        // CR 701.22a
        "SCRY" => {
            assert_ops_in_order(&o, &["LOOK_AT", "PUT_ON_TOP_OR_BOTTOM"], what);
            assert_text(&t, "LIBRARY", what);
            check_player_default(p, "player", &t, what);
        }
        // CR 701.25a
        "SURVEIL" => {
            assert_ops_in_order(&o, &["LOOK_AT", "MOVE"], what);
            assert_text(&t, "GRAVEYARD", what);
            assert_text(&t, "LIBRARY", what);
            check_player_default(p, "player", &t, what);
        }
        // CR 701.29a
        "FATESEAL" => {
            assert_ops_in_order(&o, &["LOOK_AT", "PUT_ON_TOP_OR_BOTTOM"], what);
            assert_text(&t, "LIBRARY", what);
            let opp = s(p, "opponent").and_then(ref_name).expect("opponent ref");
            assert_text(&t, opp, what);
        }
        // CR 701.10d, 701.10e, 701.11a
        "DOUBLE" | "TRIPLE" => check_double_triple(p, &o, &t, what),
        // CR 701.35a
        "DETAIN" => {
            assert_ops_in_order(&o, &["CREATE_CONTINUOUS_EFFECT"], what);
            assert_text(&t, "UNTIL_YOUR_NEXT_TURN", what);
        }
        // CR 701.37a
        "MONSTROSITY" => {
            assert_ops_in_order(&o, &["IF", "PUT_COUNTERS", "SET_DESIGNATION"], what);
            assert_text(&t, "Monstrous", what);
            assert_text(&t, "+1/+1", what);
        }
        // CR 701.39a
        "BOLSTER" => {
            assert_ops_in_order(&o, &["PUT_COUNTERS"], what);
            assert_text(&t, "+1/+1", what);
            assert_text(&t, "TOUGHNESS", what);
        }
        // CR 701.41a
        "SUPPORT" => {
            assert_ops_in_order(&o, &["PUT_COUNTERS"], what);
            assert_text(&t, "+1/+1", what);
        }
        // CR 701.43a
        "EXERT" => {
            assert_ops_in_order(&o, &["CREATE_CONTINUOUS_EFFECT"], what);
            assert_text(&t, "UNTAP_RULE", what);
            check_objects_default(p, &t, what);
        }
        // CR 701.46a
        "ADAPT" => {
            assert_ops_in_order(&o, &["IF", "PUT_COUNTERS"], what);
            assert_text(&t, "+1/+1", what);
        }
        // CR 701.70a
        "RECRUIT" => {
            assert_ops_in_order(&o, &["DRAW", "DISCARD", "CREATE_TOKEN"], what);
            assert_text(&t, "Human", what);
            assert_text(&t, "Soldier", what);
        }
        // CR 701.62a
        "MANIFEST_DREAD" => {
            assert_ops_in_order(&o, &["LOOK_AT", "MANIFEST", "MOVE"], what);
            assert_text(&t, "GRAVEYARD", what);
        }
        // CR 701.63a
        "ENDURE" => {
            assert_ops_in_order(&o, &["CHOOSE_MODE", "PUT_COUNTERS", "CREATE_TOKEN"], what);
            assert_text(&t, "Spirit", what);
            assert_text(&t, "+1/+1", what);
            check_objects_default(p, &t, what);
        }
        // CR 701.64a
        "HARNESS" => {
            assert_ops_in_order(&o, &["IF", "SET_DESIGNATION"], what);
            assert_text(&t, "Harnessed", what);
            check_objects_default(p, &t, what);
        }
        // CR 701.60a
        "SUSPECT" => {
            assert_ops_in_order(&o, &["SET_DESIGNATION"], what);
            assert_text(&t, "Suspected", what);
        }
        // CR 701.65a
        "AIRBEND" => {
            assert_ops_in_order(&o, &["MOVE"], what);
            assert_text(&t, "EXILE", what);
        }
        // CR 701.66a
        "EARTHBEND" => {
            assert_ops_in_order(
                &o,
                &[
                    "CREATE_CONTINUOUS_EFFECT",
                    "PUT_COUNTERS",
                    "CREATE_DELAYED_TRIGGER",
                ],
                what,
            );
            assert_text(&t, "+1/+1", what);
        }
        // CR 701.72a
        "ASSIMILATE" => {
            assert_ops_in_order(&o, &["GAIN_CONTROL", "PUT_COUNTERS"], what);
            assert_text(&t, "+1/+1", what);
        }
        // CR 701.59a
        "COLLECT_EVIDENCE" => {
            assert_ops_in_order(&o, &["MOVE"], what);
            assert_text(&t, "EXILE", what);
            assert_text(&t, "GRAVEYARD", what);
        }
        // CR 701.61a
        "FORAGE" => {
            // CR 701.61a. The single available payment runs without a mode
            // prompt. Check the two-option branch separately, independent
            // of the serialization order of the surrounding IF branches.
            let tree = Value::Array(vals(r));
            let choices = find_objects(&tree, &|m| {
                m.get("op").and_then(Value::as_str) == Some("CHOOSE_MODE")
            });
            assert_eq!(choices.len(), 1, "{what}");
            let choice = choices[0];
            assert_eq!(
                ops_of(choice),
                ["CHOOSE_MODE", "MOVE", "SACRIFICE"],
                "{what}"
            );
            assert!(is_one(choice.get("min")) && is_one(choice.get("max")));
            let modes = choice["modes"].as_array().expect("payment modes");
            assert_eq!(modes.len(), 2);
            assert_eq!(ops_of(&modes[0]), ["MOVE"]);
            assert_eq!(ops_of(&modes[1]), ["SACRIFICE"]);
            assert_text(&modes[0].to_string(), "EXILE", what);
            assert_text(&modes[1].to_string(), "Food", what);
            for op in ["MOVE", "SACRIFICE"] {
                let payments =
                    find_objects(&tree, &|m| m.get("op").and_then(Value::as_str) == Some(op));
                assert_eq!(
                    payments.len(),
                    2,
                    "{what}: one forced and one optional {op}"
                );
                assert_eq!(payments[0], payments[1]);
            }
        }
        // CR 701.55a
        "FACE_A_VILLAINOUS_CHOICE" => check_villainous(p, r, &o, &t, what),
        other => panic!("no shape for {other}"),
    }
}

/// C4 (CR 701.10d, 701.10e, 701.11a).
fn check_double_triple(p: &Map<String, Value>, o: &[String], t: &str, what: &str) {
    let w = s(p, "what").and_then(Value::as_str).expect("what");
    match w {
        "POWER" | "TOUGHNESS" | "POWER_AND_TOUGHNESS" => {
            // CR 701.11a: a continuous effect that modifies P/T.
            assert_ops_in_order(o, &["CREATE_CONTINUOUS_EFFECT"], what);
            assert_text(t, "MODIFY_PT", what);
            match s(p, "duration")
                .and_then(|d| d.get("kind"))
                .and_then(Value::as_str)
            {
                None => assert_text(t, "UNTIL_END_OF_TURN", what),
                Some(k) => {
                    assert_text(t, k, what);
                    if k == "UNTIL_YOUR_NEXT_TURN" {
                        assert!(
                            !t.contains("UNTIL_END_OF_TURN"),
                            "{what}: a given duration replaces UNTIL_END_OF_TURN: {t}"
                        );
                    }
                }
            }
        }
        // CR 701.10d
        "LIFE" => {
            assert!(
                o.iter().any(|x| x == "GAIN_LIFE"),
                "{what}: GAIN_LIFE in {o:?}"
            );
            assert!(
                o.iter().any(|x| x == "LOSE_LIFE"),
                "{what}: LOSE_LIFE in {o:?}"
            );
            check_player_default(p, "player", t, what);
        }
        // CR 701.10e
        "COUNTERS" => {
            assert!(
                o.iter().any(|x| x == "PUT_COUNTERS"),
                "{what}: PUT_COUNTERS in {o:?}"
            );
            let k = s(p, "kind").and_then(Value::as_str).expect("kind");
            assert!(
                t.contains(&serde_json::to_string(k).expect("string")),
                "{what}: kind {k:?} appears: {t}"
            );
        }
        other => panic!("{what}: unexpected what {other}"),
    }
}

/// C2 for FACE_A_VILLAINOUS_CHOICE (CR 701.55a).
fn check_villainous(p: &Map<String, Value>, r: &[Instruction], o: &[String], t: &str, what: &str) {
    let all = Value::Array(vals(r));
    let opt = |k: &str| -> Vec<Value> {
        s(p, k)
            .and_then(Value::as_array)
            .expect("option array")
            .iter()
            .map(|i| norm_instr(i).expect("valid option instruction"))
            .collect()
    };
    let (a, b) = (opt("optionA"), opt("optionB"));
    let opt_ops: Vec<String> = a.iter().chain(b.iter()).flat_map(ops_of).collect();
    for x in &opt_ops {
        // CHOOSE_MODE, then every op of both options.
        assert_ops_in_order(o, &["CHOOSE_MODE", x.as_str()], what);
    }
    for i in a.iter().chain(b.iter()) {
        assert!(has_value(&all, i), "{what}: option instruction {i} appears");
    }
    let cm = find_objects(&all, &|m| {
        m.get("op").and_then(Value::as_str) == Some("CHOOSE_MODE")
    });
    let cm = cm[0];
    let inner = ops_of(cm);
    for x in &opt_ops {
        assert!(
            inner.contains(x),
            "{what}: option op {x} inside CHOOSE_MODE"
        );
    }
    assert!(is_one(cm.get("min")), "{what}: min 1");
    assert!(is_one(cm.get("max")), "{what}: max 1");
    let modes = cm
        .get("modes")
        .and_then(Value::as_array)
        .expect("modes array");
    assert_eq!(modes.len(), 2, "{what}: two modes");
    for i in &a {
        assert!(
            has_value(&modes[0], i),
            "{what}: option A is the first mode"
        );
    }
    for i in &b {
        assert!(
            has_value(&modes[1], i),
            "{what}: option B is the second mode"
        );
    }
    check_player_default(p, "player", t, what);
}

// ---------------------------------------------------------------------------------------------
// Seeded generators (SplitMix64; the crate has no proptest dependency)
// ---------------------------------------------------------------------------------------------

/// The fixed seeds of the property and hostile runs.
pub const SEEDS: [u64; 3] = [0x7501, 0xdead_0075, 0x0f0f_7575];

/// A seeded generator.
pub struct Gen(pub SplitMix64);

impl Gen {
    /// A generator from `seed`.
    pub fn new(seed: u64) -> Gen {
        Gen(SplitMix64::new(seed))
    }

    /// Uniform in `0..n` (0 when `n == 0`).
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.0.next_u64() % n }
    }

    /// True with probability `num / den`.
    pub fn chance(&mut self, num: u64, den: u64) -> bool {
        self.below(den) < num
    }

    /// One element of `xs`.
    pub fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len() as u64) as usize]
    }

    /// A valid `n`: the edges 1, 2, 7, 2^53 - 1, or uniform in 1..=2^53 - 1.
    pub fn n(&mut self) -> u64 {
        match self.below(5) {
            0 => 1,
            1 => 2,
            2 => 7,
            3 => MAX_SAFE,
            _ => 1 + self.below(MAX_SAFE),
        }
    }

    /// An accepted object selector.
    pub fn objects(&mut self) -> Value {
        if self.chance(1, 2) {
            rf("SELF")
        } else {
            bare_sel()
        }
    }

    /// An accepted player selector.
    pub fn player(&mut self) -> Value {
        rf(self.pick(&PLAYER_REFS))
    }

    /// A duration.
    pub fn duration(&mut self) -> Value {
        json!({"kind": self.pick(&DURATIONS)})
    }

    /// A random valid parameter set for macro `id` (E).
    pub fn valid(&mut self, id: &str) -> Option<Value> {
        let mut m = Map::new();
        for &(param, required) in param_table(id) {
            if id == "DOUBLE" || id == "TRIPLE" {
                break;
            }
            if !required && self.chance(1, 3) {
                continue;
            }
            let v = match param {
                "n" => json!(self.n()),
                "objects" | "quality" => self.objects(),
                "player" | "opponent" => self.player(),
                "optionA" => {
                    let mut a = vec![shuffle_instr()];
                    if self.chance(1, 2) {
                        a.push(json!({"op": "SHUFFLE", "player": self.player()}));
                    }
                    Value::Array(a)
                }
                "optionB" => {
                    let c = 1 + self.below(3);
                    Value::Array(vec![json!({
                        "op": "DRAW",
                        "player": self.player(),
                        "count": {"LITERAL": c}
                    })])
                }
                other => panic!("no generator for {other}"),
            };
            m.insert(param.to_owned(), v);
        }
        if id == "DOUBLE" || id == "TRIPLE" {
            let whats: &[&str] = if id == "DOUBLE" {
                &[
                    "POWER",
                    "TOUGHNESS",
                    "POWER_AND_TOUGHNESS",
                    "LIFE",
                    "COUNTERS",
                ]
            } else {
                &PT_WHATS
            };
            let w = self.pick(whats);
            m.insert("what".into(), json!(w));
            match w {
                "LIFE" => {
                    if self.chance(1, 2) {
                        m.insert("player".into(), self.player());
                    }
                }
                "COUNTERS" => {
                    m.insert("objects".into(), self.objects());
                    m.insert("kind".into(), json!(self.pick(&COUNTER_KINDS)));
                }
                _ => {
                    m.insert("objects".into(), self.objects());
                    if self.chance(1, 2) {
                        m.insert("duration".into(), self.duration());
                    }
                }
            }
        }
        if m.is_empty() && self.chance(1, 2) {
            None
        } else {
            Some(Value::Object(m))
        }
    }

    /// Random bytes, up to `max`.
    pub fn bytes(&mut self, max: u64) -> Vec<u8> {
        let n = self.below(max + 1);
        (0..n).map(|_| self.below(256) as u8).collect()
    }

    /// A random string of up to `max` chars (ASCII-heavy, some arbitrary UTF-8).
    pub fn string(&mut self, max: u64) -> String {
        if self.chance(1, 4) {
            return String::from_utf8_lossy(&self.bytes(max)).into_owned();
        }
        const ALPHA: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ_abcxyz0123456789 ./+-";
        let n = self.below(max + 1);
        (0..n).map(|_| char::from(self.pick(ALPHA))).collect()
    }

    /// A hostile JSON value (B8): scalars, extremes, long strings, deep nesting, huge arrays,
    /// and some valid pool values so deeper paths are reached.
    pub fn hostile(&mut self, depth: u32) -> Value {
        let top = if depth == 0 { 12 } else { 16 };
        match self.below(top) {
            0 => Value::Null,
            1 => Value::Bool(self.chance(1, 2)),
            2 => json!(self.below(20) as i64 - 10),
            3 => json!(u64::MAX - self.below(3)),
            4 => json!(i64::MIN + self.below(3) as i64),
            5 => json!(i64::MAX - self.below(3) as i64),
            6 => json!(MAX_SAFE + self.below(3)),
            7 => {
                serde_json::from_str(["1.5", "1e308", "-0.0", "0.1", "2.0"][self.below(5) as usize])
                    .expect("float literal")
            }
            8 => Value::String(self.string(4096)),
            9 => Value::String(
                [
                    "SELF",
                    "CONTROLLER",
                    "POWER",
                    "LIFE",
                    "COUNTERS",
                    "+1/+1",
                    "",
                    "UNTIL_END_OF_TURN",
                ][self.below(8) as usize]
                    .to_owned(),
            ),
            10 => match self.below(6) {
                0 => rf("SELF"),
                1 => bare_sel(),
                2 => self.player(),
                3 => self.duration(),
                4 => json!([shuffle_instr()]),
                _ => json!(self.n()),
            },
            11 => Value::Object(Map::new()),
            12 => Value::Array(
                (0..self.below(4))
                    .map(|_| self.hostile(depth - 1))
                    .collect(),
            ),
            13 => {
                let leaf = self.hostile(0);
                if self.chance(1, 2) {
                    deep_object(300, leaf)
                } else {
                    deep_array(300, leaf)
                }
            }
            14 => {
                let leaf = self.hostile(0);
                Value::Array(vec![leaf; 10_000])
            }
            _ => {
                let mut m = Map::new();
                for _ in 0..self.below(4) {
                    let k = self.key();
                    m.insert(k, self.hostile(depth - 1));
                }
                Value::Object(m)
            }
        }
    }

    /// A random member name (some known, some arbitrary).
    pub fn key(&mut self) -> String {
        const KEYS: [&str; 12] = [
            "n", "objects", "player", "opponent", "quality", "what", "kind", "duration", "optionA",
            "optionB", "ref", "op",
        ];
        if self.chance(2, 3) {
            self.pick(&KEYS).to_owned()
        } else {
            self.string(12)
        }
    }
}

/// `{"a": {"a": ... leaf}}`, `depth` levels.
pub fn deep_object(depth: usize, leaf: Value) -> Value {
    let mut v = leaf;
    for _ in 0..depth {
        let mut m = Map::new();
        m.insert("a".to_owned(), v);
        v = Value::Object(m);
    }
    v
}

/// `[[... leaf]]`, `depth` levels.
pub fn deep_array(depth: usize, leaf: Value) -> Value {
    let mut v = leaf;
    for _ in 0..depth {
        v = Value::Array(vec![v]);
    }
    v
}
