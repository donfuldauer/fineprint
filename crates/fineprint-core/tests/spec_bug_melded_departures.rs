// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-CORE-003, REQ-EVENT-002, REQ-DSL-003. CR 202.3b, 202.3c, 608.2h, 731.3a: the last known mana
//! value of a permanent with its back face up or melded, and the two cards of a melded permanent
//! that left.

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;
use fineprint_dsl::card::{FaceKind, LayoutBehavior};
use fineprint_dsl::mana::ManaCostDSL;
use live::hand::support::def;
use live::*;

const ONE: &str = "test.pair_one";
const TWO: &str = "test.pair_two";
const DFC: &str = "test.dfc";

fn bound(v: &str) -> Value {
    json!({"ref": "BOUND", "var": v})
}

fn pair(costs: [&str; 2]) -> Vec<CardDefinitionDSL> {
    [
        include_str!("../../../tests/fixtures/cards/layouts/pair_one.json"),
        include_str!("../../../tests/fixtures/cards/layouts/pair_two.json"),
    ]
    .into_iter()
    .zip(costs)
    .map(|(s, c)| {
        let mut d = def(s);
        d.faces[0].mana_cost = Some(ManaCostDSL::parse(c).unwrap());
        for f in &mut d.faces {
            f.abilities.clear();
        }
        d.seal().unwrap()
    })
    .collect()
}

fn dfc() -> CardDefinitionDSL {
    let mut c = card(DFC, "Creature", &[], "{3}", json!([]));
    c.layout = LayoutBehavior::DfcNonmodal;
    let mut back = c.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.dfc_back".into();
    back.mana_cost = None;
    c.faces.push(back);
    c.seal().unwrap()
}

fn dies(effect: Value) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": "dies", "effect": effect,
        "trigger": {"mode": "EVENT", "event": {"kind": "DIES",
            "subject": {"pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}},
            "bind": {"object": "$old", "objectAfter": "$triggerSubject"}}}})
}

fn table(more: Vec<Value>, cards: Vec<CardDefinitionDSL>, play: &[&str], ramp: bool) -> Table {
    let fuse = json!({"op": "FOLLOW_MOVE", "bind": "$m", "body": [
        {"op": "MOVE", "objects": of_type("Creature"), "toZone": "EXILE"},
        {"op": "MELD", "objects": bound("$m")}]});
    let mut b = vec![
        button("fuse", json!([fuse])),
        button(
            "kill",
            json!([{"op": "DESTROY", "objects": of_type("Creature")}]),
        ),
        button(
            "flip",
            json!([{"op": "TRANSFORM", "objects": of_type("Creature")}]),
        ),
        button(
            "ramp",
            json!([native("native.mana.add", json!({"mana": "{C}{C}{C}"}))]),
        ),
    ];
    b.extend(more);
    let mut t = staged_with(2, b, cards);
    for c in play {
        if ramp {
            press(&mut t, "ramp", &[]);
        }
        t.act(c, None);
        assert_eq!(t.count("battlefield", c), 1, "setup: {c}");
    }
    t
}

fn at(t: &Table, zone: &str) -> (usize, usize) {
    (t.count(zone, ONE), t.count(zone, TWO))
}

fn last_mana_value(t: &mut Table, change: Option<&str>) -> i64 {
    if let Some(c) = change {
        press(t, c, &[]);
    }
    let before = t.life(1);
    press(t, "live", &[]);
    let live = t.life(1) - before;
    let before = t.life(1);
    press(t, "kill", &[]);
    assert_eq!(t.life(1) - before, live, "as it was on the battlefield");
    live
}

fn mv_table(cards: Vec<CardDefinitionDSL>, play: &[&str]) -> Table {
    let gain = |r: Value| {
        let mut r = r;
        r["attr"] = json!("MANA_VALUE");
        json!({"op": "GAIN_LIFE", "player": you(), "amount": {"ATTR": r}})
    };
    let live = json!([{"op": "FOR_EACH", "iterator": of_type("Creature"), "bind": "$c",
        "body": [gain(bound("$c"))]}]);
    let more = vec![dies(json!([gain(bound("$old"))])), button("live", live)];
    table(more, cards, play, true)
}

#[test]
fn last_mana_value_of_a_front_face() {
    assert_eq!(last_mana_value(&mut mv_table(vec![dfc()], &[DFC]), None), 3);
}

#[test]
fn last_mana_value_of_a_back_face() {
    assert_eq!(
        last_mana_value(&mut mv_table(vec![dfc()], &[DFC]), Some("flip")),
        3
    );
}

#[test]
fn last_mana_value_of_a_melded_permanent() {
    let mut t = mv_table(pair(["{2}", "{3}"]), &[ONE, TWO]);
    assert_eq!(last_mana_value(&mut t, Some("fuse")), 5);
}

fn returned(melded: bool) -> ((usize, usize), (usize, usize)) {
    let back = dies(json!([{"op": "MOVE", "objects": bound("$triggerSubject"), "toZone": "HAND"}]));
    let mut t = table(vec![back], pair(["{0}", "{0}"]), &[ONE, TWO], false);
    if melded {
        press(&mut t, "fuse", &[]);
        assert_eq!(at(&t, "battlefield"), (1, 0), "melded");
    }
    let hand = at(&t, "hands");
    press(&mut t, "kill", &[]);
    let now = at(&t, "hands");
    ((now.0 - hand.0, now.1 - hand.1), at(&t, "graveyards"))
}

#[test]
fn two_dead_creatures_return() {
    assert_eq!(returned(false), ((1, 1), (0, 0)));
}

#[test]
fn both_cards_of_a_dead_melded_creature_return() {
    assert_eq!(returned(true), ((1, 1), (0, 0)));
}

fn graves(from: Value) -> Value {
    let mut s = json!({"zones": ["GRAVEYARD"], "pred": "PUT_INTO_ZONE_THIS_TURN"});
    if !from.is_null() {
        s["from"] = from;
    }
    s
}

fn gained(melded: bool, button_id: &str) -> i64 {
    let moves = |body: Value| {
        json!([{"op": "GAIN_LIFE", "player": you(),
            "amount": {"HISTORY": {"ZONE_CHANGES_THIS_TURN": body}}}])
    };
    let count = |s: Value| json!([{"op": "GAIN_LIFE", "player": you(), "amount": {"COUNT": s}}]);
    let any = json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}});
    let more = vec![
        button("put", count(graves(Value::Null))),
        button("put_from", count(graves(json!("BATTLEFIELD")))),
        button(
            "arrived",
            moves(json!({"to": "GRAVEYARD", "where": any, "as": "ARRIVED"})),
        ),
        button("moved", moves(json!({"to": "GRAVEYARD"}))),
        button(
            "left",
            moves(json!({"from": "BATTLEFIELD", "to": "GRAVEYARD"})),
        ),
    ];
    let mut t = table(more, pair(["{0}", "{0}"]), &[ONE, TWO], false);
    if melded {
        press(&mut t, "fuse", &[]);
    }
    press(&mut t, "kill", &[]);
    assert_eq!(at(&t, "graveyards"), (1, 1), "both cards are there");
    let before = t.life(1);
    press(&mut t, button_id, &[]);
    t.life(1) - before
}

#[test]
fn two_dead_creatures_count_twice() {
    for b in ["put", "put_from", "arrived", "moved", "left"] {
        assert_eq!(gained(false, b), 2, "{b}");
    }
}

#[test]
fn both_cards_of_a_melded_creature_were_put_into_the_graveyard() {
    for b in ["put", "put_from", "arrived", "moved"] {
        assert_eq!(gained(true, b), 2, "{b}");
    }
}

#[test]
fn a_melded_creature_is_one_permanent_that_left() {
    assert_eq!(gained(true, "left"), 1);
}
