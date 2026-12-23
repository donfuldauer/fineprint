// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Daybound and nightbound in live matches (REQ-DSL-014, REQ-SUB-003).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use hand::*;
use serde_json::{Value, json};

/// A trigger that gains `n` life when its permanent enters.
fn entering(id: &str, n: i64) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": id,
        "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS", "subject": {"ref": "SELF"}}},
        "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
            "amount": {"LITERAL": n}}]})
}

/// A two-faced creature: 2/2 `id`, then 4/4 `test.back`, both with `abilities`.
fn two_faced(id: &str, front: Value, back: Value) -> CardDefinitionDSL {
    let mut d = card(id, "Creature", &[], "{0}", front);
    d.layout = LayoutBehavior::DfcNonmodal;
    let large = support::def(support::GREEN_4_4).faces[0].clone();
    let mut face = d.faces[0].clone();
    face.face_kind = FaceKind::Back;
    face.name = "test.back".into();
    face.mana_cost = None;
    face.power = large.power;
    face.toughness = large.toughness;
    face.abilities = serde_json::from_value(back).unwrap();
    d.faces.push(face);
    d.seal().unwrap()
}

fn wolf() -> CardDefinitionDSL {
    let keyword = |id: &str| json!({"kind": "KEYWORD", "abilityId": id, "keyword": "DAYBOUND_AND_NIGHTBOUND"});
    two_faced(
        "test.k",
        json!([keyword("day"), entering("one", 1)]),
        json!([keyword("night"), entering("ten", 10)]),
    )
}

fn becomes(value: &str) -> CardDefinitionDSL {
    sorcery(
        &format!("test.{value}"),
        Value::Null,
        json!([{"op": "SET_DESIGNATION", "kind": "dayNight", "value": value}]),
        &[],
    )
}

fn transform() -> CardDefinitionDSL {
    sorcery(
        "test.turn",
        Value::Null,
        json!([{"op": "TRANSFORM",
            "objects": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}}]),
        &[],
    )
}

fn day_night(t: &Table) -> Value {
    t.view()["turnInfo"]["dayNight"].clone()
}

/// Whether the only permanent of `card` has its back face up.
fn back_up(t: &Table, card: &str) -> bool {
    let found = t.objects("battlefield", card);
    assert_eq!(found.len(), 1, "{found:?}");
    found[0].to_string().contains("test.back")
}

// REQ-DSL-014, REQ-SUB-003. CR 702.145c, 702.145d, 702.145f.
#[test]
fn req_dsl_014_daybound_starts_the_day_and_follows_the_designation() {
    let mut t = Table::new(
        &[(wolf(), 1), (becomes("NIGHT"), 1), (becomes("DAY"), 1)],
        2,
        0,
    );
    assert_eq!(day_night(&t), Value::Null);
    t.act("test.k", None);
    assert_eq!(day_night(&t), "DAY");
    assert!(!back_up(&t, "test.k"));
    t.act("test.NIGHT", None);
    assert_eq!(day_night(&t), "NIGHT");
    assert!(back_up(&t, "test.k"));
    t.act("test.DAY", None);
    assert_eq!(day_night(&t), "DAY");
    assert!(!back_up(&t, "test.k"));
    // It entered once, and transforming is not entering.
    assert_eq!(t.life(1), 21);
}

// REQ-DSL-014, REQ-SUB-003, REQ-EVENT-001. CR 702.145b, 614.12, 616.1d.
#[test]
fn req_dsl_014_daybound_enters_transformed_at_night() {
    let mut t = Table::new(&[(wolf(), 1), (becomes("NIGHT"), 1)], 2, 0);
    t.act("test.NIGHT", None);
    t.act("test.k", None);
    assert_eq!(day_night(&t), "NIGHT");
    assert!(back_up(&t, "test.k"));
    // The face it entered with supplies its abilities.
    assert_eq!(t.life(1), 30);
}

// REQ-DSL-014, REQ-SUB-003, REQ-TURN-001. CR 502.2, 702.145c, 732.2a.
#[test]
fn req_dsl_014_daybound_transforms_after_a_turn_without_spells() {
    let filler = card("test.filler", "Creature", &[], "{9}", json!([]));
    let mut t = Table::new(&[(wolf(), 4), (filler, 4)], 2, 4);
    t.act("test.k", None);
    // The active player of turn 1 cast a spell.
    t.advance_to(2, "MAIN");
    assert_eq!(day_night(&t), "DAY");
    assert!(!back_up(&t, "test.k"));
    // The active player of turn 2 did not.
    t.advance_to(3, "MAIN");
    assert_eq!(day_night(&t), "NIGHT");
    assert!(back_up(&t, "test.k"));
}

// REQ-DSL-014, REQ-DSL-010. CR 702.145b, 702.145e, 701.28g.
#[test]
fn req_dsl_014_other_effects_do_not_transform_daybound_or_nightbound() {
    let plain = two_faced("test.plain", json!([]), json!([]));
    let mut t = Table::new(
        &[
            (wolf(), 1),
            (plain, 1),
            (transform(), 2),
            (becomes("NIGHT"), 1),
        ],
        2,
        0,
    );
    t.act("test.k", None);
    t.act("test.plain", None);
    t.act("test.turn", None);
    assert!(back_up(&t, "test.plain"), "control");
    assert!(!back_up(&t, "test.k"));
    t.act("test.NIGHT", None);
    t.act("test.turn", None);
    assert!(!back_up(&t, "test.plain"), "control");
    assert!(back_up(&t, "test.k"));
}
