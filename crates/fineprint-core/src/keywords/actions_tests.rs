// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the keyword actions (REQ-DSL-014; REQ-DOC-001 for the CR citations; CR 701.1):
// the registry test against the bundled RulesVocabulary (every keyword action resolves to exactly
// one implementation), one behavioural test per macro, every error path, the canonical round trip
// of every expansion and a seeded property test over hostile params. Synthetic data only (R5: no
// card data).

use std::collections::BTreeSet;

use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::KeywordInstanceAST;
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::effect::{Instruction, NativeEffectAST};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    ACTION_IDS, ACTION_MACRO_IDS, ActionImpl, KeywordError, action_impl, action_macro,
    expand_action,
};

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The synthetic card every instance is on.
const CARD: &str = "test.actor_2_2";

/// The instance of action `id` with `params` on the synthetic card.
fn inst(id: &str, params: Value) -> KeywordInstanceAST {
    kw(CARD, id, params)
}

/// The expansion of `id` with `params`; panics on an error (test helper).
fn ex(id: &str, params: Value) -> Vec<Instruction> {
    expand_action(&inst(id, params.clone()))
        .unwrap_or_else(|e| panic!("{id} {params} should expand: {e}"))
}

/// The error of expanding `id` with `params`.
fn err(id: &str, params: Value) -> KeywordError {
    match expand_action(&inst(id, params.clone())) {
        Ok(v) => panic!("{id} {params} should fail, got {v:?}"),
        Err(e) => e,
    }
}

/// The `BadParam` parameter name of `e`, or a panic.
fn bad_param(e: &KeywordError) -> &str {
    match e {
        KeywordError::BadParam { param, .. } => param,
        other => panic!("expected BadParam, got {other:?}"),
    }
}

/// Whether `e` is `MissingParam` naming `name`.
fn is_missing(e: &KeywordError, name: &str) -> bool {
    matches!(e, KeywordError::MissingParam { param, .. } if param == name)
}

/// The wire form of `v`.
fn wire(v: &[Instruction]) -> Value {
    serde_json::to_value(v).expect("encode")
}

/// Every `op` (an element of `Instruction::NAMES`) in `v`, pre-order, at any depth.
fn ops(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    collect_ops(v, &mut out);
    out
}

/// Pre-order walk of [`ops`].
fn collect_ops(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            if let Some(Value::String(op)) = m.get("op")
                && Instruction::NAMES.contains(&op.as_str())
            {
                out.push(op.clone());
            }
            for x in m.values() {
                collect_ops(x, out);
            }
        }
        Value::Array(items) => {
            for x in items {
                collect_ops(x, out);
            }
        }
        _ => {}
    }
}

/// Asserts the expansion's ops include `expected` with first occurrences in that order, that
/// its serialization contains every string of `strings`, and that it round-trips.
fn assert_row(id: &str, out: &[Instruction], expected: &[&str], strings: &[&str]) {
    let w = wire(out);
    let found = ops(&w);
    let mut last = None;
    for op in expected {
        let at = found
            .iter()
            .position(|o| o == op)
            .unwrap_or_else(|| panic!("{id}: {op} missing in {found:?}"));
        if let Some(l) = last {
            assert!(at > l, "{id}: {op} out of order in {found:?}");
        }
        last = Some(at);
    }
    let text = w.to_string();
    for s in strings {
        assert!(text.contains(s), "{id}: {s:?} missing in {text}");
    }
    assert_round_trip(out);
}

/// Asserts every instruction serializes canonically and re-decodes to an equal value with
/// identical canonical bytes.
fn assert_round_trip(out: &[Instruction]) {
    for i in out {
        let bytes = to_canonical_vec(i).expect("canonical");
        let back: Instruction = serde_json::from_slice(&bytes).expect("decode");
        assert_eq!(&back, i);
        assert_eq!(to_canonical_vec(&back).expect("canonical"), bytes);
    }
}

/// A valid params object for every macro.
fn valid(id: &str) -> Value {
    match id {
        "BEHOLD" => json!({"quality": {"zones": ["HAND"], "pred": "IS_CREATURE"}}),
        "CLASH" => json!({"opponent": {"ref": "TARGET", "slot": 0}}),
        "HEAL" | "SUSPECT" | "DETAIN" | "AIRBEND" | "ASSIMILATE" | "EXERT" | "HARNESS" => {
            json!({"objects": {"ref": "TARGET", "slot": 0}})
        }
        "SCRY" | "SURVEIL" => json!({"n": 3, "player": {"ref": "TARGET", "slot": 1}}),
        "FATESEAL" => json!({"n": 2, "opponent": {"ref": "TARGET", "slot": 2}}),
        "DOUBLE" | "TRIPLE" => json!({"what": "POWER", "objects": {"ref": "TARGET", "slot": 0}}),
        "MONSTROSITY" | "BOLSTER" | "SUPPORT" | "ADAPT" | "COLLECT_EVIDENCE" => json!({"n": 4}),
        "ENDURE" => json!({"n": 5, "objects": {"ref": "TARGET", "slot": 0}}),
        "EARTHBEND" => json!({"n": 6, "objects": {"ref": "TARGET", "slot": 0}}),
        "FACE_A_VILLAINOUS_CHOICE" => json!({
            "optionA": [{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 2}}],
            "optionB": [{"op": "MILL", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 3}}],
            "player": {"ref": "EACH_OPPONENT"}
        }),
        _ => json!({}),
    }
}

// ---------------------------------------------------------------------------------------------
// Registry (acceptance criterion)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014, SRS 14.4.5; CR 701.1, 701.2 to 701.72: every keyword action of the bundled
/// vocabulary resolves to exactly one implementation (an instruction or a macro, never both),
/// the id lists agree with the vocabulary and each macro carries the vocabulary's name and rule.
#[test]
fn registry_every_vocabulary_action_has_exactly_one_implementation() {
    let vocab = RulesVocabulary::bundled().expect("bundled vocabulary");
    let vocab_ids: BTreeSet<&str> = vocab
        .keyword_actions
        .iter()
        .map(|k| k.id.as_str())
        .collect();
    assert_eq!(vocab_ids.len(), 71);
    assert_eq!(
        ACTION_IDS.iter().copied().collect::<BTreeSet<_>>(),
        vocab_ids
    );
    assert_eq!(ACTION_IDS.len(), 71);
    assert!(
        ACTION_IDS.windows(2).all(|w| w[0] < w[1]),
        "ACTION_IDS ascending"
    );
    assert_eq!(ACTION_MACRO_IDS.len(), 35);
    assert!(
        ACTION_MACRO_IDS.windows(2).all(|w| w[0] < w[1]),
        "macro ids ascending"
    );

    let mut macros = BTreeSet::new();
    let mut direct = BTreeSet::new();
    let mut natives = BTreeSet::new();
    for k in &vocab.keyword_actions {
        match action_impl(&k.id) {
            Some(ActionImpl::Macro(id)) => {
                assert_eq!(id, k.id);
                let m = action_macro(id).expect("macro");
                assert_eq!(m.id, k.id);
                assert_eq!(m.cr_ref, k.rule_ref, "{id} cr_ref");
                assert_eq!(m.name, k.name, "{id} name");
                assert!(!m.cr_rules.is_empty(), "{id} cr_rules");
                for r in m.cr_rules {
                    let letter = r.strip_prefix(m.cr_ref).expect("cr rule prefix");
                    assert_eq!(letter.len(), 1, "{id} {r}");
                    assert!(letter.bytes().all(|b| b.is_ascii_lowercase()), "{id} {r}");
                }
                macros.insert(id);
                for i in ex(id, valid(id)) {
                    if let Instruction::NativeEffect(n) = i {
                        assert!(natives.insert(n.id.clone()), "native id {} shared", n.id);
                    }
                }
            }
            Some(ActionImpl::Instruction(op)) => {
                assert!(Instruction::NAMES.contains(&op), "{} -> {op}", k.id);
                assert!(action_macro(&k.id).is_none(), "{} has a macro too", k.id);
                direct.insert(k.id.as_str());
            }
            None => panic!("{} has no implementation", k.id),
        }
    }
    assert_eq!(
        macros,
        ACTION_MACRO_IDS.iter().copied().collect::<BTreeSet<_>>()
    );
    assert_eq!(direct.len(), 36);
    assert!(macros.is_disjoint(&direct));
    assert_eq!(macros.len() + direct.len(), vocab_ids.len());
    assert_eq!(natives.len(), 12);
}

/// REQ-DSL-014, SRS 14.4.5; CR 701.1: the 36 direct mappings, exactly; anything else
/// has no implementation.
#[test]
fn registry_direct_mappings_are_exact() {
    let table = [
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
    assert_eq!(table.len(), 36);
    for (id, op) in table {
        assert_eq!(action_impl(id), Some(ActionImpl::Instruction(op)), "{id}");
        assert!(action_macro(id).is_none());
    }
    for id in ["", "FLYING", "scry", "Scry", "SCRY ", "NOT_AN_ACTION"] {
        assert_eq!(action_impl(id), None, "{id:?}");
        assert!(action_macro(id).is_none(), "{id:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// The NATIVE group
// ---------------------------------------------------------------------------------------------

/// The single NATIVE_EFFECT of `out`.
fn single_native(out: &[Instruction]) -> &NativeEffectAST {
    match out {
        [Instruction::NativeEffect(n)] => n,
        other => panic!("expected one NATIVE_EFFECT, got {other:?}"),
    }
}

/// REQ-DSL-014; CR 701.2a, 701.33b, 701.45a, 701.48a, 701.51b, 701.31b, 701.52a, 701.32b,
/// 701.56a: the parameterless natives emit `native.action.<id>` version 1 with params `{}`.
#[test]
fn native_group_without_params() {
    for id in [
        "ACTIVATE",
        "ABANDON",
        "ASSEMBLE",
        "LEARN",
        "OPEN_AN_ATTRACTION",
        "PLANESWALK",
        "ROLL_TO_VISIT_YOUR_ATTRACTIONS",
        "SET_IN_MOTION",
        "TIME_TRAVEL",
    ] {
        for params in [Value::Null, json!({})] {
            let out = ex(id, params);
            let n = single_native(&out);
            assert_eq!(n.id, format!("native.action.{}", id.to_ascii_lowercase()));
            assert_eq!(n.version, 1);
            assert!(n.params.is_empty());
            assert!(n.layers.is_none() && n.rule_kinds.is_none());
            assert_round_trip(&out);
        }
        assert!(matches!(
            err(id, json!({"n": 1})),
            KeywordError::UnknownParam { ref param, .. } if param == "n"
        ));
    }
    let out = ex("ROLL_TO_VISIT_YOUR_ATTRACTIONS", json!({}));
    assert_eq!(
        single_native(&out).id,
        "native.action.roll_to_visit_your_attractions"
    );
}

/// REQ-DSL-014; CR 701.4a, 701.30a, 701.30b, 701.69a: behold, clash and heal pass their params
/// through as given, after decoding them.
#[test]
fn native_group_with_params() {
    let q = json!({"zones": ["HAND"], "pred": "IS_CREATURE"});
    let out = ex("BEHOLD", json!({"quality": q}));
    let n = single_native(&out);
    assert_eq!(n.id, "native.action.behold");
    assert_eq!(n.params.get("quality"), Some(&q));
    assert_eq!(n.params.len(), 1);
    assert_round_trip(&out);

    let out = ex("CLASH", json!({}));
    assert!(single_native(&out).params.is_empty());
    let opp = json!({"ref": "TARGET", "slot": 0});
    let out = ex("CLASH", json!({"opponent": opp}));
    assert_eq!(single_native(&out).id, "native.action.clash");
    assert_eq!(single_native(&out).params.get("opponent"), Some(&opp));

    let objs = json!({"ref": "TARGET", "slot": 1});
    let out = ex("HEAL", json!({"objects": objs}));
    assert_eq!(single_native(&out).id, "native.action.heal");
    assert_eq!(single_native(&out).params.get("objects"), Some(&objs));

    assert_eq!(bad_param(&err("BEHOLD", json!({"quality": 3}))), "quality");
    assert_eq!(
        bad_param(&err("CLASH", json!({"opponent": {"ref": "NOPE"}}))),
        "opponent"
    );
    assert_eq!(bad_param(&err("HEAL", json!({"objects": []}))), "objects");
    assert!(is_missing(&err("BEHOLD", json!({})), "quality"));
    assert!(is_missing(&err("HEAL", Value::Null), "objects"));
}

// ---------------------------------------------------------------------------------------------
// The COMPOSED group
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014; CR 701.16a: investigate is exactly one CREATE_PREDEFINED_TOKEN Clue.
#[test]
fn investigate_creates_a_clue() {
    let out = ex("INVESTIGATE", json!({}));
    assert_eq!(
        out,
        vec![Instruction::CreatePredefinedToken {
            kind: "Clue".to_owned(),
            count: None,
        }]
    );
    assert_row("INVESTIGATE", &out, &["CREATE_PREDEFINED_TOKEN"], &["Clue"]);
}

/// REQ-DSL-014; CR 701.22a: scry N looks at the top N of the player's library and puts them on
/// the top or bottom; the default player is the controller.
#[test]
fn scry_looks_then_top_or_bottom() {
    let out = ex(
        "SCRY",
        json!({"n": 3, "player": {"ref": "TARGET", "slot": 1}}),
    );
    assert_row(
        "SCRY",
        &out,
        &["LOOK_AT", "PUT_ON_TOP_OR_BOTTOM"],
        &["LIBRARY", "\"TARGET\"", "{\"LITERAL\":3}"],
    );
    let out = ex("SCRY", json!({"n": 1}));
    assert_row(
        "SCRY",
        &out,
        &["LOOK_AT", "PUT_ON_TOP_OR_BOTTOM"],
        &["CONTROLLER"],
    );
}

/// REQ-DSL-014; CR 701.25a: surveil N looks, moves the chosen cards to the graveyard and leaves
/// the rest on top.
#[test]
fn surveil_looks_then_graveyard() {
    let out = ex("SURVEIL", json!({"n": 2}));
    assert_row(
        "SURVEIL",
        &out,
        &["LOOK_AT", "MOVE", "PUT_ON_TOP_OR_BOTTOM"],
        &["GRAVEYARD", "LIBRARY", "{\"LITERAL\":2}"],
    );
    let w = wire(&out).to_string();
    assert!(w.contains("\"kind\":\"OBJECTS\""), "{w}");
}

/// REQ-DSL-014; CR 701.29a: fateseal N reads the opponent's library; the controller decides.
#[test]
fn fateseal_reads_the_opponents_library() {
    let out = ex(
        "FATESEAL",
        json!({"n": 2, "opponent": {"ref": "EACH_OPPONENT"}}),
    );
    assert_row(
        "FATESEAL",
        &out,
        &["LOOK_AT", "PUT_ON_TOP_OR_BOTTOM"],
        &["LIBRARY", "EACH_OPPONENT", "CONTROLLER", "{\"LITERAL\":2}"],
    );
    assert!(is_missing(&err("FATESEAL", json!({"n": 2})), "opponent"));
    assert_eq!(
        bad_param(&err("FATESEAL", json!({"n": 2, "opponent": "X"}))),
        "opponent"
    );
}

/// REQ-DSL-014; CR 701.10a, 701.10b, 701.10c, 701.11a, 701.11b, 701.11c: doubling and tripling
/// power and/or toughness is a layer 7c MODIFY_PT continuous effect; the default duration is
/// until end of turn.
#[test]
fn double_and_triple_power_toughness() {
    let objs = json!({"ref": "SELF"});
    for id in ["DOUBLE", "TRIPLE"] {
        for what in ["POWER", "TOUGHNESS", "POWER_AND_TOUGHNESS"] {
            let out = ex(id, json!({"what": what, "objects": objs}));
            assert_row(
                id,
                &out,
                &["CREATE_CONTINUOUS_EFFECT"],
                &["MODIFY_PT", "UNTIL_END_OF_TURN", "\"7c\""],
            );
            let w = wire(&out).to_string();
            assert_eq!(w.contains("\"MUL\""), id == "TRIPLE", "{id} {w}");
            let out = ex(
                id,
                json!({"what": what, "objects": objs,
                       "duration": {"kind": "UNTIL_YOUR_NEXT_TURN"}}),
            );
            assert_row(
                id,
                &out,
                &["CREATE_CONTINUOUS_EFFECT"],
                &["UNTIL_YOUR_NEXT_TURN"],
            );
        }
        assert!(is_missing(&err(id, json!({"what": "POWER"})), "objects"));
        assert_eq!(
            bad_param(&err(
                id,
                json!({"what": "POWER", "objects": objs, "duration": 1})
            )),
            "duration"
        );
        for what in [
            json!("MANA"),
            json!("DAMAGE"),
            json!(""),
            json!(2),
            json!(null),
        ] {
            assert_eq!(
                bad_param(&err(id, json!({"what": what, "objects": objs}))),
                "what"
            );
        }
        assert!(is_missing(&err(id, json!({"objects": objs})), "what"));
    }
    assert_eq!(
        bad_param(&err(
            "DOUBLE",
            json!({"what": "POWER", "objects": objs, "kind": "x"})
        )),
        "kind"
    );
    assert_eq!(
        bad_param(&err(
            "DOUBLE",
            json!({"what": "POWER", "objects": objs, "player": {"ref": "CONTROLLER"}})
        )),
        "player"
    );
    for what in ["LIFE", "COUNTERS"] {
        assert_eq!(
            bad_param(&err("TRIPLE", json!({"what": what, "objects": objs}))),
            "what"
        );
    }
    assert!(matches!(
        err("TRIPLE", json!({"what": "POWER", "objects": objs, "kind": "x"})),
        KeywordError::UnknownParam { ref param, .. } if param == "kind"
    ));
}

/// REQ-DSL-014; CR 701.10d: doubling a life total gains (or, below zero, loses) the current
/// total; a player group is iterated.
#[test]
fn double_life() {
    let out = ex("DOUBLE", json!({"what": "LIFE"}));
    assert_row(
        "DOUBLE",
        &out,
        &["IF", "GAIN_LIFE", "LOSE_LIFE"],
        &["LIFE", "CONTROLLER"],
    );
    let out = ex(
        "DOUBLE",
        json!({"what": "LIFE", "player": {"players": "ALL_PLAYERS"}}),
    );
    assert_row(
        "DOUBLE",
        &out,
        &["FOR_EACH", "IF", "GAIN_LIFE", "LOSE_LIFE"],
        &["ALL_PLAYERS"],
    );
    for (name, params) in [
        (
            "objects",
            json!({"what": "LIFE", "objects": {"ref": "SELF"}}),
        ),
        ("kind", json!({"what": "LIFE", "kind": "x"})),
        (
            "duration",
            json!({"what": "LIFE", "duration": {"kind": "PERMANENT"}}),
        ),
    ] {
        assert_eq!(bad_param(&err("DOUBLE", params)), name);
    }
    assert_eq!(
        bad_param(&err("DOUBLE", json!({"what": "LIFE", "player": 1}))),
        "player"
    );
}

/// REQ-DSL-014; CR 701.10e: doubling counters puts as many counters of the kind as there are.
#[test]
fn double_counters() {
    let objs = json!({"ref": "SELF"});
    let out = ex(
        "DOUBLE",
        json!({"what": "COUNTERS", "objects": objs, "kind": "gleam"}),
    );
    assert_row("DOUBLE", &out, &["PUT_COUNTERS"], &["gleam", "COUNTERS"]);
    assert!(is_missing(
        &err("DOUBLE", json!({"what": "COUNTERS", "objects": objs})),
        "kind"
    ));
    assert!(is_missing(
        &err("DOUBLE", json!({"what": "COUNTERS", "kind": "gleam"})),
        "objects"
    ));
    for kind in [json!(""), json!(3), json!(["gleam"]), json!("\u{fdd0}")] {
        assert_eq!(
            bad_param(&err(
                "DOUBLE",
                json!({"what": "COUNTERS", "objects": objs, "kind": kind})
            )),
            "kind"
        );
    }
    let ctrl = json!({"ref": "CONTROLLER"});
    assert_eq!(
        bad_param(&err(
            "DOUBLE",
            json!({"what": "COUNTERS", "objects": objs, "kind": "gleam", "player": ctrl})
        )),
        "player"
    );
    let forever = json!({"kind": "PERMANENT"});
    assert_eq!(
        bad_param(&err(
            "DOUBLE",
            json!({"what": "COUNTERS", "objects": objs, "kind": "gleam", "duration": forever})
        )),
        "duration"
    );
}

/// REQ-DSL-014; CR 701.35a: detain is a RULE-only continuous effect until your next turn.
#[test]
fn detain_until_your_next_turn() {
    let out = ex("DETAIN", valid("DETAIN"));
    assert_row(
        "DETAIN",
        &out,
        &["CREATE_CONTINUOUS_EFFECT"],
        &[
            "UNTIL_YOUR_NEXT_TURN",
            "ATTACK_RESTRICTION",
            "BLOCK_RESTRICTION",
            "PROHIBITION",
        ],
    );
}

/// REQ-DSL-014; CR 701.37a, 701.37b: monstrosity N is conditional on not being monstrous.
#[test]
fn monstrosity_once() {
    let out = ex("MONSTROSITY", json!({"n": 4}));
    assert_row(
        "MONSTROSITY",
        &out,
        &["IF", "PUT_COUNTERS", "SET_DESIGNATION"],
        &["Monstrous", "+1/+1", "{\"LITERAL\":4}"],
    );
}

/// REQ-DSL-014; CR 701.39a, 701.41a, 701.46a: bolster, support and adapt put +1/+1 counters.
#[test]
fn bolster_support_adapt() {
    let out = ex("BOLSTER", json!({"n": 4}));
    assert_row(
        "BOLSTER",
        &out,
        &["PUT_COUNTERS"],
        &["+1/+1", "TOUGHNESS", "{\"LITERAL\":4}"],
    );
    let out = ex("SUPPORT", json!({"n": 2}));
    assert_row(
        "SUPPORT",
        &out,
        &["PUT_COUNTERS"],
        &["+1/+1", "{\"LITERAL\":2}"],
    );
    let out = ex("ADAPT", json!({"n": 3}));
    assert_row(
        "ADAPT",
        &out,
        &["IF", "PUT_COUNTERS"],
        &["+1/+1", "{\"LITERAL\":3}"],
    );
}

/// REQ-DSL-014; CR 701.43a, 701.43b: exert is an UNTAP_RULE effect; the default is SELF.
#[test]
fn exert_skips_the_next_untap() {
    let out = ex("EXERT", json!({}));
    assert_row(
        "EXERT",
        &out,
        &["CREATE_CONTINUOUS_EFFECT"],
        &["UNTAP_RULE", "\"SELF\"", "UPKEEP"],
    );
    let out = ex("EXERT", valid("EXERT"));
    assert_row(
        "EXERT",
        &out,
        &["CREATE_CONTINUOUS_EFFECT"],
        &["UNTAP_RULE", "TARGET"],
    );
}

/// REQ-DSL-014; CR 701.70a: recruit draws, discards and maybe creates a Human Soldier.
#[test]
fn recruit_draw_discard_token() {
    let out = ex("RECRUIT", json!({}));
    assert_row(
        "RECRUIT",
        &out,
        &["DRAW", "DISCARD", "CREATE_TOKEN"],
        &["Human", "Soldier", "white"],
    );
}

/// REQ-DSL-014; CR 701.62a: manifest dread looks at two, manifests one, bins the other.
#[test]
fn manifest_dread_shape() {
    let out = ex("MANIFEST_DREAD", json!({}));
    assert_row(
        "MANIFEST_DREAD",
        &out,
        &["LOOK_AT", "MANIFEST", "MOVE"],
        &["GRAVEYARD", "{\"LITERAL\":2}"],
    );
}

/// REQ-DSL-014; CR 701.63a: endure N is counters or an N/N Spirit, the controller's choice.
#[test]
fn endure_counters_or_spirit() {
    let out = ex("ENDURE", json!({"n": 5}));
    assert_row(
        "ENDURE",
        &out,
        &["CHOOSE_MODE", "PUT_COUNTERS", "CREATE_TOKEN"],
        &["Spirit", "+1/+1", "{\"LITERAL\":5}", "\"SELF\""],
    );
    let out = ex("ENDURE", valid("ENDURE"));
    assert_row("ENDURE", &out, &["CHOOSE_MODE"], &["TARGET"]);
}

/// REQ-DSL-014; CR 701.64a, 701.64b, 701.60a, 701.60b: harness and suspect set designations.
#[test]
fn harness_and_suspect() {
    let out = ex("HARNESS", json!({}));
    assert_row("HARNESS", &out, &["IF", "SET_DESIGNATION"], &["Harnessed"]);
    let out = ex("SUSPECT", valid("SUSPECT"));
    assert_row("SUSPECT", &out, &["SET_DESIGNATION"], &["Suspected"]);
    assert!(is_missing(&err("SUSPECT", json!({})), "objects"));
}

/// REQ-DSL-014; CR 701.65a: airbend exiles, then grants the {2} cast.
#[test]
fn airbend_exiles_with_alt_cost() {
    let out = ex("AIRBEND", valid("AIRBEND"));
    assert_row(
        "AIRBEND",
        &out,
        &["MOVE", "CREATE_CONTINUOUS_EFFECT"],
        &["EXILE", "ALT_COST_GRANT", "{2}"],
    );
}

/// REQ-DSL-014; CR 701.66a: earthbend animates, adds counters and sets up the return.
#[test]
fn earthbend_shape() {
    let out = ex("EARTHBEND", valid("EARTHBEND"));
    assert_row(
        "EARTHBEND",
        &out,
        &[
            "CREATE_CONTINUOUS_EFFECT",
            "PUT_COUNTERS",
            "CREATE_DELAYED_TRIGGER",
        ],
        &["+1/+1", "HASTE", "DIES", "EXILED", "{\"LITERAL\":6}"],
    );
    assert!(is_missing(&err("EARTHBEND", json!({"n": 1})), "objects"));
}

/// REQ-DSL-014; CR 701.72a: assimilate gains control and puts a counter.
#[test]
fn assimilate_shape() {
    let out = ex("ASSIMILATE", valid("ASSIMILATE"));
    assert_row(
        "ASSIMILATE",
        &out,
        &["GAIN_CONTROL", "PUT_COUNTERS", "CREATE_CONTINUOUS_EFFECT"],
        &["+1/+1", "Borg", "Artifact"],
    );
}

/// REQ-DSL-014; CR 701.59a, 701.61a: collect evidence and forage exile from the graveyard.
#[test]
fn collect_evidence_and_forage() {
    let out = ex("COLLECT_EVIDENCE", json!({"n": 4}));
    assert_row(
        "COLLECT_EVIDENCE",
        &out,
        &["MOVE"],
        &["EXILE", "GRAVEYARD", "{\"LITERAL\":4}"],
    );
    let out = ex("FORAGE", json!({}));
    assert_row(
        "FORAGE",
        &out,
        &["IF", "CHOOSE_MODE"],
        &["Food", "EXILE", "GRAVEYARD"],
    );
    let [Instruction::If { then, .. }] = out.as_slice() else {
        panic!("graveyard condition")
    };
    let [Instruction::If { then, .. }] = then.as_slice() else {
        panic!("food condition")
    };
    assert_row(
        "FORAGE",
        then,
        &["CHOOSE_MODE", "MOVE", "SACRIFICE"],
        &["Food", "EXILE", "GRAVEYARD"],
    );
}

/// REQ-DSL-014; CR 701.55a: a villainous choice is a one-of-two CHOOSE_MODE, A then B.
#[test]
fn villainous_choice_modes() {
    let id = "FACE_A_VILLAINOUS_CHOICE";
    let out = ex(id, valid(id));
    assert_row(
        id,
        &out,
        &["CHOOSE_MODE", "DRAW", "MILL"],
        &["EACH_OPPONENT"],
    );
    let [Instruction::ForEach { body, .. }] = out.as_slice() else {
        panic!("{out:?}");
    };
    match body.as_slice() {
        [
            Instruction::ChooseMode {
                min, max, modes, ..
            },
        ] => {
            assert_eq!((*min, *max), (1, 1));
            assert_eq!(modes.len(), 2);
            assert_eq!(modes[0].effect[0].name(), "DRAW");
            assert_eq!(modes[1].effect[0].name(), "MILL");
        }
        other => panic!("{other:?}"),
    }
    let draw = json!([{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}}]);
    let out = ex(id, json!({"optionA": draw, "optionB": draw}));
    assert_row(id, &out, &["CHOOSE_MODE"], &["CONTROLLER"]);
    for bad in [
        json!([]),
        json!({}),
        json!([{"op": "NOPE"}]),
        json!("DRAW"),
        json!([1]),
    ] {
        assert_eq!(
            bad_param(&err(id, json!({"optionA": bad, "optionB": draw}))),
            "optionA"
        );
        assert_eq!(
            bad_param(&err(id, json!({"optionA": draw, "optionB": bad}))),
            "optionB"
        );
    }
    assert!(is_missing(&err(id, json!({"optionA": draw})), "optionB"));
    assert_eq!(
        bad_param(&err(
            id,
            json!({"optionA": draw, "optionB": draw, "player": "SELF"})
        )),
        "player"
    );
}

/// REQ-DSL-014; CR 701.2 to 701.72: every macro expands with its valid params, round-trips and
/// expands identically a second time (R3).
#[test]
fn every_macro_expands_and_round_trips() {
    for id in ACTION_MACRO_IDS {
        let out = ex(id, valid(id));
        assert!(!out.is_empty(), "{id}");
        assert_round_trip(&out);
        assert_eq!(ex(id, valid(id)), out, "{id}");
    }
}

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014; CR 701.1: a direct-mapped action, a keyword ability, the empty string and a
/// lower-case id have no macro.
#[test]
fn unknown_keyword_errors() {
    for id in ["DESTROY", "WATERBEND", "FLYING", "", "scry"] {
        assert_eq!(
            err(id, json!({"n": 1})),
            KeywordError::UnknownKeyword(id.to_owned())
        );
    }
}

/// REQ-DSL-014: an unknown param is refused first (ascending name), then a missing one.
#[test]
fn unknown_then_missing_params() {
    assert_eq!(
        err("SCRY", json!({"zeta": 1, "alpha": 2})),
        KeywordError::UnknownParam {
            keyword: "SCRY".to_owned(),
            param: "alpha".to_owned()
        }
    );
    assert_eq!(
        err("SCRY", json!({"zeta": 1})),
        KeywordError::UnknownParam {
            keyword: "SCRY".to_owned(),
            param: "zeta".to_owned()
        }
    );
    assert_eq!(
        err("SCRY", json!({})),
        KeywordError::MissingParam {
            keyword: "SCRY".to_owned(),
            param: "n".to_owned()
        }
    );
    assert_eq!(
        err("FATESEAL", Value::Null),
        KeywordError::MissingParam {
            keyword: "FATESEAL".to_owned(),
            param: "n".to_owned()
        }
    );
}

/// REQ-DSL-014; CR 701.22a, 701.25a, 701.29a, 701.37a, 701.39a, 701.41a, 701.46a, 701.59a,
/// 701.63a, 701.66a: every `n` is an integer from 1 to 2^53 - 1.
#[test]
fn n_bounds() {
    let max = (1_u64 << 53) - 1;
    let mut checked = 0;
    for id in ACTION_MACRO_IDS {
        let base = valid(id);
        if base.get("n").is_none() {
            continue;
        }
        checked += 1;
        let with = |n: Value| {
            let mut p = base.clone();
            p["n"] = n;
            p
        };
        let out = ex(id, with(json!(max)));
        assert!(wire(&out).to_string().contains(&max.to_string()), "{id}");
        assert_round_trip(&out);
        for bad in [
            json!(0),
            json!(max + 1),
            json!(u64::MAX),
            json!(-1),
            serde_json::from_str::<Value>("1.5").expect("float"),
            json!("3"),
            json!(null),
            json!([3]),
        ] {
            assert_eq!(bad_param(&err(id, with(bad.clone()))), "n", "{id} {bad}");
        }
    }
    assert_eq!(checked, 10);
}

/// REQ-DSL-014: a player, objects or duration the DSL decoder refuses is BadParam naming it.
#[test]
fn bad_selectors_name_the_param() {
    assert_eq!(
        bad_param(&err("SCRY", json!({"n": 1, "player": {"ref": "SELFISH"}}))),
        "player"
    );
    assert_eq!(
        bad_param(&err("SURVEIL", json!({"n": 1, "player": []}))),
        "player"
    );
    assert_eq!(bad_param(&err("EXERT", json!({"objects": 7}))), "objects");
    assert_eq!(
        bad_param(&err("ENDURE", json!({"n": 1, "objects": "SELF"}))),
        "objects"
    );
    assert_eq!(
        bad_param(&err("DETAIN", json!({"objects": {"zones": []}}))),
        "objects"
    );
}

/// REQ-DSL-014; R12: a param nested deeper than the DSL's depth budget is refused, never a
/// panic.
#[test]
fn deep_params_are_refused() {
    let mut deep = json!({"ref": "SELF"});
    for _ in 0..300 {
        deep = json!({"op": "NOT", "condition": deep});
    }
    assert_eq!(
        bad_param(&err("HEAL", json!({"objects": deep.clone()}))),
        "objects"
    );
    assert_eq!(
        bad_param(&err("BEHOLD", json!({"quality": deep}))),
        "quality"
    );
}

/// REQ-DSL-014; R3: a selector that decodes alone but is too deep once nested in the
/// expansion is a BadParam on that param, not an unreloadable result.
#[test]
fn near_budget_params_never_yield_unreloadable_output() {
    for depth in 100..140 {
        let mut pred = json!({"pred": "IS_CREATURE"});
        for _ in 0..depth {
            pred = json!({"op": "NOT", "condition": pred});
        }
        let mut sel = json!({"zones": ["BATTLEFIELD"]});
        if let (Value::Object(s), Value::Object(p)) = (&mut sel, pred) {
            s.extend(p);
        }
        for id in ["HEAL", "SUSPECT", "DETAIN", "AIRBEND", "EARTHBEND"] {
            let mut params = valid(id);
            params["objects"] = sel.clone();
            match expand_action(&inst(id, params)) {
                Ok(out) => assert_round_trip(&out),
                Err(e) => assert_eq!(bad_param(&e), "objects", "{id} {depth}"),
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Property test
// ---------------------------------------------------------------------------------------------

/// A value below `n` (n > 0).
fn below(rng: &mut SplitMix64, n: u64) -> u64 {
    rng.next_u64() % n
}

/// An index below `n` (n > 0).
fn idx(rng: &mut SplitMix64, n: usize) -> usize {
    usize::try_from(below(rng, u64::try_from(n).unwrap_or(1))).unwrap_or(0)
}

/// A random JSON value: scalars, long strings, huge arrays, DSL-like objects and nesting up to
/// depth 200.
fn random_value(rng: &mut SplitMix64, depth: u32) -> Value {
    let pick = if depth == 0 {
        below(rng, 6)
    } else {
        below(rng, 10)
    };
    match pick {
        0 => Value::Null,
        1 => Value::Bool(below(rng, 2) == 0),
        2 => json!(rng.next_u64() >> below(rng, 64)),
        3 => json!(-i64::try_from(below(rng, 1 << 40)).unwrap_or(0)),
        4 => serde_json::from_str::<Value>("2.5").unwrap_or(Value::Null),
        5 => {
            let pool = [
                "SELF",
                "CONTROLLER",
                "POWER",
                "LIFE",
                "COUNTERS",
                "",
                "\u{fdd0}",
                "x",
            ];
            let s = pool[idx(rng, pool.len())];
            if below(rng, 8) == 0 {
                Value::String(s.repeat(5000))
            } else {
                Value::String(s.to_owned())
            }
        }
        6 => {
            let mut v = random_value(rng, 0);
            for _ in 0..below(rng, 201) {
                v = if below(rng, 2) == 0 {
                    json!([v])
                } else {
                    json!({"op": "NOT", "condition": v})
                };
            }
            v
        }
        7 => {
            let len = if below(rng, 10) == 0 {
                5000
            } else {
                below(rng, 4)
            };
            Value::Array((0..len).map(|_| random_value(rng, 0)).collect())
        }
        8 => {
            let refs = [
                "SELF",
                "CONTROLLER",
                "TARGET",
                "EACH_OPPONENT",
                "BOUND",
                "NOPE",
            ];
            let mut m = serde_json::Map::new();
            m.insert("ref".to_owned(), json!(refs[idx(rng, refs.len())]));
            if below(rng, 2) == 0 {
                m.insert("slot".to_owned(), random_value(rng, 0));
            }
            Value::Object(m)
        }
        _ => {
            let keys = [
                "kind", "zones", "pred", "op", "players", "ref", "count", "what",
            ];
            let mut m = serde_json::Map::new();
            for _ in 0..below(rng, 4) {
                let k = keys[idx(rng, keys.len())];
                m.insert(k.to_owned(), random_value(rng, depth - 1));
            }
            Value::Object(m)
        }
    }
}

/// REQ-DSL-014; R3, R12; CR 701.1: random JSON (nesting up to depth 200, long strings, huge
/// arrays) as every param of every macro never panics, and any `Ok` round-trips canonically
/// and expands identically a second time.
#[test]
fn property_hostile_params_never_panic() {
    let mut oks = 0_u32;
    for seed in [0x5EED_0001_u64, 0xACE5, 0x7071_0073] {
        let mut rng = SplitMix64::new(seed);
        for round in 0..40 {
            for id in ACTION_MACRO_IDS {
                let m = action_macro(id).expect("macro");
                // Every param random, then each param random with the others valid.
                let mut all = serde_json::Map::new();
                for p in m.params {
                    all.insert(p.name.to_owned(), random_value(&mut rng, 4));
                }
                let mut cases = vec![Value::Object(all)];
                for p in m.params {
                    let mut one = valid(id);
                    if let Value::Object(map) = &mut one {
                        map.insert(p.name.to_owned(), random_value(&mut rng, 4));
                    }
                    cases.push(one);
                }
                for params in cases {
                    let k = inst(id, params);
                    let first = expand_action(&k);
                    if let Ok(out) = &first {
                        oks += 1;
                        assert_round_trip(out);
                    }
                    assert_eq!(expand_action(&k), first, "{id} round {round}");
                }
            }
        }
    }
    assert!(oks > 0);
}

/// REQ-DSL-014, CR 701.37a. Leave the announced value for resolution.
#[test]
fn req_dsl_014_action_monstrosity_x() {
    let out = ex("MONSTROSITY", json!({"n":"X"}));
    assert_row(
        "MONSTROSITY",
        &out,
        &["IF", "PUT_COUNTERS", "SET_DESIGNATION"],
        &["Monstrous", "\"X\""],
    );
}
