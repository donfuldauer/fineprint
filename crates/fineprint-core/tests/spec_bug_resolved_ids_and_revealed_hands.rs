// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The id in a resolution event, and cards that leave a revealed hand (REQ-NET-004, REQ-CORE-004;
//! CR 402.3, 608.2, 701.20a).
#[path = "spec_api_casting_leads_support.rs"]
mod support;
use fineprint_core::api::IRulesEngine;
use fineprint_core::view::Viewer;
use fineprint_core::zones::ZoneId;
use serde_json::{Value, json};
use support::*;

fn events(t: &Table, v: Viewer) -> Vec<Value> {
    json!(t.engine.get_domain_events(t.session, v).unwrap())
        .as_array()
        .unwrap()
        .clone()
}
/// P1 resolves the public object on top; every viewer should be told which one it was.
fn resolves(spell: Option<&str>) {
    let mut t = game(vec![
        card("test.plain", "Creature", &[], "{0}", json!([])),
        sorcery("test.gain", Value::Null, json!([gain(1)]), &[]),
        console(&[("gain", json!([gain(1)]))]),
    ]);
    match spell {
        Some(id) => {
            let o = in_hand(&mut t, id);
            cast(&mut t, o, "NORMAL");
        }
        None => {
            let c = field(&mut t, CONSOLE);
            activate(&mut t, c, "gain");
        }
    }
    finish(&mut t);
    let on_stack = t.view()["zones"]["stack"][0]["objectId"].clone();
    assert!(on_stack.is_string());
    let mut seen = false;
    let mut wrong = vec![];
    for _ in 0..4 {
        submit(&mut t, R::PassPriority);
        for v in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
            for e in events(&t, v)
                .iter()
                .filter(|e| e["type"] == "StackResolvedEvent")
            {
                seen = true;
                if e["objectId"] != on_stack {
                    wrong.push(format!("{v:?}: {e}"));
                }
            }
        }
        if seen {
            break;
        }
    }
    assert!(seen, "no StackResolvedEvent");
    assert!(wrong.is_empty(), "{on_stack} resolved, but {wrong:#?}");
}
#[test]
fn the_id_of_a_resolved_permanent_spell_is_told() {
    resolves(Some("test.plain"));
}
#[test]
fn the_id_of_a_resolved_sorcery_is_told() {
    resolves(Some("test.gain"));
}
#[test]
fn the_id_of_a_resolved_ability_is_told() {
    resolves(None);
}

/// Whether P1 knows the card in P2's hand, and after it was put into the library.
fn hand_to_library(revealed: bool) -> (bool, bool, String) {
    let law = json!([{"type": "RULE", "kind": "ZONE_RULE", "action": "REVEAL_HAND", "zone": "HAND",
        "players": {"ref": "EACH_OPPONENT"}}]);
    let mut t = game(vec![
        card(
            "test.open_hands",
            "Enchantment",
            &[],
            "{0}",
            json!([fixed("law", law)]),
        ),
        card("test.shown", "Creature", &[], "{0}", json!([])),
        console(&[(
            "tuck",
            json!([{"op": "MOVE",
            "objects": {"zones": ["HAND"], "pred": "IS_CREATURE"},
            "toZone": "LIBRARY", "position": "TOP"}]),
        )]),
    ]);
    let c = field(&mut t, CONSOLE);
    if revealed {
        field(&mut t, "test.open_hands");
    }
    put(&mut t, "test.shown", ZoneId::Hand(P2), P2);
    let zone =
        |t: &Table, z: &str| seen_by(t, Viewer::Player(P1))["zones"][z]["PLAYER_2"].to_string();
    let before = zone(&t, "hands").contains("test.shown");
    activate(&mut t, c, "tuck");
    complete(&mut t);
    assert!(
        t.view()["zones"]["libraries"]["PLAYER_2"]
            .to_string()
            .contains("test.shown")
    );
    let after = zone(&t, "libraries");
    (
        before,
        after.contains("test.shown"),
        format!("{after} hand {}", zone(&t, "hands")),
    )
}
#[test]
fn a_card_that_leaves_a_revealed_hand_stays_known() {
    let (before, after, view) = hand_to_library(true);
    assert!(before, "P1 sees the card in the revealed hand");
    assert!(
        after,
        "P1 watched the card leave the revealed hand, but knows only {view}"
    );
}
#[test]
fn a_card_that_leaves_a_hidden_hand_stays_unknown() {
    let (before, after, _) = hand_to_library(false);
    assert_eq!((before, after), (false, false));
}
