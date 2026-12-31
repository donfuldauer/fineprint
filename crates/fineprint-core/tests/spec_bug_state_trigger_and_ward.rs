// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-EVENT-002: a state trigger triggers as soon as its state is there, also in the middle of a
//! resolution (CR 603.8), and a spell that ward counters is a countered spell (CR 702.21a, 701.6a).

// Both support files include the shared helpers.
#![allow(clippy::duplicate_mod)]

#[path = "spec_api_384_support.rs"]
mod board;
#[path = "spec_api_casting_leads_support.rs"]
mod leads;

use serde_json::json;

/// A match with "when you have no cards in hand, you gain 7 life" on the battlefield.
fn empty_hand() -> board::Game {
    use board::*;
    let hand = json!({"zones": ["HAND"], "pred": "OWNED_BY", "player": you()});
    let empty = json!({"pred": "COMPARE", "cmp": "EQ", "lhs": {"COUNT": hand}, "rhs": lit(0)});
    let watch = triggered(
        "w",
        json!({"mode": "STATE", "state": empty}),
        json!([gain(lit(7))]),
    );
    let watcher = card(
        "test.watcher",
        "Artifact",
        &["Equipment"],
        "{0}",
        json!([watch]),
    );
    let dump = json!({"op": "DISCARD", "player": you(), "count": lit(30)});
    let draw = json!({"op": "DRAW", "player": you(), "count": lit(1)});
    let find = json!({"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
        has_subtype("Equipment"), {"pred": "OWNED_BY", "player": you()}]});
    let mut g = Game::new(
        2,
        vec![watcher],
        vec![
            button("put", &[], json!([move_to(find, "BATTLEFIELD")])),
            button("wheel", &[], json!([dump, draw])),
            button("dump", &[], json!([dump])),
        ],
    );
    g.run("put", &[]);
    assert_eq!(g.permanents("test.watcher").len(), 1);
    g
}

#[test]
fn a_state_that_passes_during_a_resolution_triggers_once() {
    for what in ["dump", "wheel"] {
        let mut g = empty_hand();
        let life = g.life(1);
        g.press(what, &[]);
        assert_eq!(g.stack().len(), 1, "{what}");
        if what == "wheel" {
            g.settle();
            assert_eq!(g.life(1), life + 7);
        }
    }
}

/// The life after a spell was countered, with "whenever a spell is countered, you gain 7 life".
fn countered(by_ward: bool) -> i64 {
    use leads::*;
    let cost = json!({"cost": [{"cost": "PAY_MANA", "mana": "{5}"}]});
    let ward = if by_ward {
        json!([keyword("w", "WARD", cost)])
    } else {
        json!([])
    };
    let watch = json!([{"kind": "TRIGGERED", "abilityId": "saw", "trigger": {"mode": "EVENT",
        "event": {"kind": "COUNTERED"}}, "effect": [gain(7)]}]);
    let zap = json!([{"kind": "SPELL", "abilityId": "z",
        "targets": [target(0, of_type("Creature"))],
        "effect": [{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]}]);
    let stop = json!([{"op": "COUNTER_SPELL", "objects": {"zones": ["STACK"],
        "pred": "HAS_CARD_TYPE", "value": {"name": "Sorcery"}}}]);
    let mut t = game(vec![
        card("test.guard", "Creature", &[], "{0}", ward),
        card("test.watch", "Enchantment", &[], "{0}", watch),
        card("test.zap", "Sorcery", &[], "{0}", zap),
        console(&[("stop", stop)]),
    ]);
    let field_zone = fineprint_core::zones::ZoneId::Battlefield;
    let guard = put(&mut t, "test.guard", field_zone, P2);
    field(&mut t, "test.watch");
    let c = field(&mut t, CONSOLE);
    let it = in_hand(&mut t, "test.zap");
    cast(&mut t, it, "NORMAL");
    choose_targets(&mut t, &[guard]);
    finish(&mut t);
    if !by_ward {
        respond_with(&mut t, c, "stop");
    }
    settle(&mut t);
    assert_eq!(t.count("graveyards", "test.zap"), 1);
    assert!(
        t.view()["zones"]["battlefield"]
            .to_string()
            .contains("test.guard")
    );
    t.life(1)
}

#[test]
fn a_spell_countered_by_ward_is_seen_as_countered() {
    assert_eq!(countered(true), 27);
    assert_eq!(countered(false), 26);
}
