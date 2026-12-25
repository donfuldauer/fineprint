// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Replay header pins of definitions that were replaced by another one (SPECIALIZE,
//! docs/EXT-DIGITAL.md) or discarded by a game restart (REQ-API-005, REQ-API-002; issue #437).
//! Black-box: public API and DSL JSON only; synthetic cards.

#[path = "spec_replay_dropped_definitions_support.rs"]
mod dropped;

use dropped::hand::{P1, card, of_type};
use dropped::*;
use fineprint_core::choice::ChoicePayload;
use fineprint_core::sandbox::SandboxCommand;
use fineprint_core::zones::{Position, ZoneId};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

const CONJURE: &str = "test.conjure";
const SWITCH: &str = "test.switch";
const BOTH: &str = "test.conjure_and_switch";
const EDIT: &str = "test.edit";
const CHILD: &str = "test.child";
const PLAIN: &str = "test.plain";
const BLUE: &str = "test.variant_u";
const WHITE: &str = "test.variant_w";

fn conjure() -> Value {
    digital(json!({"kind": "CONJURE", "definition": PLAIN, "zone": "BATTLEFIELD"}))
}
/// Runs `effect` if there are five or more cards in hands, as there always are here. The smoke
/// test of the registration has fewer. It knows no card but the one it tests, so it would refuse
/// a card that conjures another one.
fn in_a_match(effect: Value) -> Value {
    json!([{"op": "IF", "cond": {"pred": "COMPARE", "cmp": "GE",
        "lhs": {"COUNT": {"zones": ["HAND"]}}, "rhs": {"LITERAL": 5}}, "then": effect}])
}
fn specialize(variants: Value) -> Value {
    digital(json!({"kind": "SPECIALIZE", "objects": of_type("Creature"), "variants": variants}))
}

/// The spells of the decks, then the three cards outside them.
fn cards() -> Vec<CardDefinitionDSL> {
    let two = json!({"U": BLUE, "W": WHITE});
    let edit = digital(
        json!({"kind": "PERPETUAL", "objects": of_type("Creature"), "power": 2, "toughness": 1}),
    );
    let mut all = vec![
        spell(CONJURE, in_a_match(json!([conjure()]))),
        spell(SWITCH, json!([specialize(two)])),
        spell(
            BOTH,
            in_a_match(json!([conjure(), specialize(json!({"U": BLUE}))])),
        ),
        spell(EDIT, json!([edit])),
        spell(CHILD, json!([child(), life("GAIN_LIFE", 1)])),
        spell("test.maker", json!([token(1)])),
    ];
    for id in [PLAIN, BLUE, WHITE] {
        all.push(card(id, "Creature", &[], "{0}", json!([])));
    }
    let digital_only = |mut d: CardDefinitionDSL| {
        d.digital_only = true;
        d.seal().unwrap()
    };
    all.into_iter().map(digital_only).collect()
}

fn game() -> Game {
    let mut f = digital_format();
    f.format_id = "subgame".into();
    f.allow_engine_undo = true;
    Game::new(f, &cards(), 6, 14, 20)
}

fn spawn(g: &mut Game) {
    g.try_sandbox(SandboxCommand::SpawnCard {
        card_def_id: PLAIN.into(),
        zone: ZoneId::Battlefield,
        position: Position::Top,
        owner: P1,
        controller: P1,
        face_down: false,
    })
    .expect("spawn");
}

/// Casts SWITCH, checks that it asks for the variant and gives the variant taken.
fn switch(g: &mut Game) -> String {
    assert_eq!(g.on_battlefield(), [PLAIN]);
    let before = g.actions();
    g.play(SWITCH);
    assert!(g.actions() > before + 2, "a cast, two passes and a choice");
    let mut now = g.on_battlefield();
    assert_eq!(now.len(), 1);
    let taken = now.remove(0);
    assert!([BLUE, WHITE].contains(&taken.as_str()), "{taken}");
    taken
}

fn present(g: &Game, id: &str) -> usize {
    g.pins
        .iter()
        .position(|p| p.contains_key(id))
        .unwrap_or_else(|| panic!("{id} is never pinned"))
}

/// The pin of PLAIN, which no card has any more after `gone` actions, in the header and in an old log.
fn check_replaced(g: &Game, gone: usize) {
    let log = g.check();
    let plain = g.defs.iter().find(|d| d.card_def_id == PLAIN).unwrap();
    assert_eq!(
        log.header.definition_hashes.get(PLAIN),
        Some(&plain.definition_hash)
    );
    let from = present(g, PLAIN);
    let dropped = [PLAIN.to_owned()];
    let refused = g.check_old(&log, &dropped, |n| {
        if (from..gone).contains(&n) {
            dropped.to_vec()
        } else {
            vec![]
        }
    });
    assert_eq!(refused, gone - from);
    assert_refused(&with_wrong_hash(&log, PLAIN), &g.defs, None);
}

/// Item 7. REQ-API-005: a conjured card that is specialized later.
#[test]
fn req_api_005_specialized_conjured_card_keeps_its_first_pin() {
    let mut g = game();
    g.play(CONJURE);
    let taken = switch(&mut g);
    let gone = g.actions();
    g.step();
    check_replaced(&g, gone);
    let log = g.export();
    assert!(log.header.definition_hashes.contains_key(&taken));
    let variant = without(&log, &[taken]);
    assert_refused(&variant, &g.defs, None);
}

/// Item 7. REQ-API-005: a spawned card that is specialized later.
#[test]
fn req_api_005_specialized_spawned_card_keeps_its_first_pin() {
    let mut g = game();
    while !(g.open() && matches!(g.request().payload, ChoicePayload::PriorityAction { .. })) {
        g.step();
    }
    spawn(&mut g);
    switch(&mut g);
    let gone = g.actions();
    g.step();
    check_replaced(&g, gone);
}

/// Item 7. REQ-API-005: one action conjures the card and specializes it, so no state between two
/// actions shows the first definition.
#[test]
fn req_api_005_card_conjured_and_specialized_by_one_action() {
    let mut g = game();
    g.play(BOTH);
    assert_eq!(g.on_battlefield(), [BLUE], "conjured and specialized");
    assert!(!g.seen.contains(PLAIN), "never seen");
    g.step();
    // An older exporter never had it, so every prefix of its logs loads.
    check_replaced(&g, present(&g, PLAIN));
}

/// Item 7. REQ-API-005: a specialized card, and a conjured one, of a subgame that ends.
#[test]
fn req_api_005_specialized_card_of_a_finished_subgame() {
    let mut g = game();
    g.enter(CHILD);
    g.play(CONJURE);
    let taken = switch(&mut g);
    g.end_child();
    g.step();
    let log = g.check();
    for id in [PLAIN, taken.as_str()] {
        assert!(log.header.definition_hashes.contains_key(id), "{id}");
    }
    // Neither id has the derived form; the list is ascending all the same.
    let mut dropped = vec![taken, PLAIN.to_owned()];
    let (_, _, r) = g.loaded(&without(&log, &dropped), None);
    dropped.sort();
    assert_eq!(r.unpinned_definitions, dropped);
}

/// Item 6, 7. REQ-API-005: a rewind to before the specialization, then another play.
#[test]
fn req_api_005_rewound_specialization() {
    let mut g = game();
    g.play(CONJURE);
    let taken = switch(&mut g);
    for _ in 0..30 {
        if g.on_battlefield() == [PLAIN] {
            break;
        }
        g.rewind();
    }
    assert_eq!(g.on_battlefield(), [PLAIN], "rewound");
    let log = g.check();
    assert!(log.header.definition_hashes.contains_key(&taken));
    assert_refused(&without(&log, &[taken]), &g.defs, None);
}

/// Item 1, 9. REQ-API-005: the pin of a dropped token and of a dropped card has the hash without the
/// perpetual edit.
#[test]
fn req_api_005_dropped_pin_is_without_a_perpetual_edit() {
    let mut g = game();
    g.enter(CHILD);
    let token = g.make("test.maker");
    let hash = g.pins[g.actions()][&token].clone();
    g.play(CONJURE);
    let power = |g: &Game| g.view()["zones"]["battlefield"].to_string();
    let before = power(&g);
    g.play(EDIT);
    assert_ne!(power(&g), before, "edited");
    g.end_child();
    let log = g.check();
    assert_eq!(log.header.definition_hashes.get(&token), Some(&hash));
    let plain = g.defs.iter().find(|d| d.card_def_id == PLAIN).unwrap();
    assert_eq!(
        log.header.definition_hashes.get(PLAIN),
        Some(&plain.definition_hash)
    );
}

// ---------------------------------------------------------------------------------------------
// 8: a game restart (CR 728).

fn restarting(effect: Value) -> Game {
    let defs = [
        spell("test.restart", effect),
        spell("test.maker", json!([token(1)])),
        spell("test.idle", json!([life("GAIN_LIFE", 1)])),
    ];
    let mut g = Game::new(dropped::hand::support::cfg().format, &defs, 3, 8, 12);
    g.play("test.idle");
    let life = |g: &Game| g.view()["players"][0]["life"].as_i64().unwrap();
    assert_eq!(life(&g), 21);
    g
}

/// Plays the restart, checks that it happened and gives the number of actions at which the new
/// game is running.
fn play_restart(g: &mut Game) -> usize {
    g.cast("test.restart");
    for _ in 0..60 {
        if g.open() {
            break;
        }
        g.step();
    }
    let v = g.view();
    assert_eq!(v["players"][0]["life"], 20, "a new game");
    assert_eq!(v["turnInfo"]["turnNumber"], 1);
    assert_eq!(g.on_battlefield(), Vec::<String>::new());
    let graves = v["zones"]["graveyards"].as_object().unwrap();
    assert!(graves.values().all(|z| z == &json!([])), "{graves:?}");
    g.actions()
}

/// Item 8. REQ-API-005: one spell makes a token and restarts the game (CR 728).
#[test]
fn req_api_005_token_discarded_by_a_restart_of_the_same_spell() {
    let mut g = restarting(json!([token(5), restart()]));
    play_restart(&mut g);
    g.step();
    let made = derived(&g.export());
    assert_eq!(made.len(), 1, "the discarded token is pinned");
    let log = g.check();
    let (_, _, r) = g.loaded(&without(&log, &made), None);
    assert_eq!(r.unpinned_definitions, made);
    assert_refused(&with_wrong_hash(&log, &made[0]), &g.defs, None);
}

/// Item 8. REQ-API-005: a token made some time before the restart (CR 728).
#[test]
fn req_api_005_earlier_token_discarded_by_a_restart() {
    let mut g = restarting(json!([restart()]));
    let token = g.make("test.maker");
    let made = g.actions();
    play_restart(&mut g);
    g.step();
    let log = g.check();
    assert_eq!(derived(&log), std::slice::from_ref(&token));
    let old = without(&log, std::slice::from_ref(&token));
    assert_refused(&old, &g.defs, Some(made));
    let (_, _, r) = g.loaded(&old, None);
    assert_eq!(r.unpinned_definitions, [token]);
}
