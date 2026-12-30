// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Replay header pins of definitions that existed only in a subgame that has ended
//! (REQ-API-005, REQ-API-002, REQ-ZONE-002, REQ-CORE-001, REQ-CORE-004; issue #437). Black-box:
//! public API and DSL JSON only; synthetic cards.

#[path = "spec_replay_dropped_definitions_support.rs"]
mod dropped;

use dropped::hand::support::{respond, scripted_answer};
use dropped::hand::{P1, P2, card};
use dropped::*;
use fineprint_core::api::{ApiError, IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoiceResponse as R, RequestId};
use fineprint_core::replay::{DriftEntry, ReplayLog, ReplayRecorder};
use fineprint_core::sandbox::SandboxCommand;
use fineprint_core::view::Viewer;
use fineprint_core::zones::{Position, ZoneId};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::json;

const CHILD: &str = "test.child";
const A: &str = "test.maker_a";
const B: &str = "test.maker_b";

fn cards() -> Vec<CardDefinitionDSL> {
    vec![
        spell(CHILD, json!([child(), life("GAIN_LIFE", 1)])),
        spell(A, json!([token(1)])),
        spell(B, json!([token(2)])),
    ]
}

/// One finished subgame that made its own token, and a few more decisions.
struct Finished {
    g: Game,
    log: ReplayLog,
    token: String,
    /// The number of actions after which the token is there.
    made: usize,
    /// The number of actions after which the subgame is over.
    ended: usize,
}

fn finished_in(mut g: Game) -> Finished {
    g.enter(CHILD);
    let token = g.make(A);
    let made = g.actions();
    g.step();
    g.end_child();
    let ended = g.actions();
    assert_eq!(g.on_battlefield(), Vec::<String>::new(), "main game");
    g.step();
    g.step();
    let log = g.export();
    Finished {
        g,
        log,
        token,
        made,
        ended,
    }
}

fn finished() -> Finished {
    finished_in(Game::nested(&cards()))
}

// ---------------------------------------------------------------------------------------------
// 1-4: subgames.

/// Item 1, 9. REQ-API-005, REQ-ZONE-002: the token of a finished subgame stays pinned, the pins only
/// grow, and every prefix loads.
#[test]
fn req_api_005_finished_subgame_keeps_its_pin() {
    let f = finished();
    assert_eq!(derived(&f.log), std::slice::from_ref(&f.token));
    assert!(f.g.pins[f.made].contains_key(&f.token));
    f.g.check();
}

/// Item 1. REQ-API-005, REQ-ZONE-002: a token that the main game makes too, after the subgame.
#[test]
fn req_api_005_token_made_again_in_the_main_game() {
    let mut f = finished();
    assert_eq!(f.g.make(A), f.token, "the same definition");
    f.g.check();
}

/// Item 1. REQ-API-005, REQ-ZONE-002: one action makes the token and ends the subgame, so no state
/// between two actions ever shows the definition.
#[test]
fn req_api_005_token_made_by_the_action_that_ends_the_subgame() {
    let last = "test.last_gasp";
    let mut defs = cards();
    defs.push(spell(last, json!([token(5), life("LOSE_LIFE", 1000)])));
    let mut g = Game::nested(&defs);
    g.enter(CHILD);
    g.play(last);
    assert_eq!(g.depth(), 0, "the subgame is over");
    assert!(!g.seen.iter().any(|id| is_derived(id)), "never seen");
    let made: Vec<_> = derived(&g.export());
    assert_eq!(made.len(), 1, "the token of the last action is pinned");
    let log = g.check();
    assert_eq!(g.check_old(&log, &made, |_| vec![]), 0);
}

/// Item 1. REQ-API-005: the same through a subgame that ends by itself, without a concession.
#[test]
fn req_api_005_subgame_that_ends_by_itself() {
    let end = "test.end";
    let mut defs = cards();
    defs.push(spell(end, json!([life("LOSE_LIFE", 1000)])));
    let mut g = Game::nested(&defs);
    g.enter(CHILD);
    let token = g.make(A);
    g.play(end);
    assert_eq!(g.depth(), 0, "the subgame is over");
    assert_eq!(derived(&g.export()), [token]);
    g.check();
}

/// Item 2. REQ-API-005, REQ-ZONE-002: nested subgames, each with its own token.
#[test]
fn req_api_005_nested_subgames_keep_their_pins() {
    let mut g = Game::nested(&cards());
    g.enter(CHILD);
    let a = g.make(A);
    g.enter(CHILD);
    assert_eq!(g.depth(), 2);
    let b = g.make(B);
    assert_ne!(a, b);
    let inner = g.actions();
    g.end_child();
    assert_eq!(
        g.on_battlefield(),
        std::slice::from_ref(&a),
        "the outer subgame"
    );
    g.step();
    let outer = g.actions();
    g.end_child();
    g.step();
    let log = g.check();
    assert_eq!(derived(&log).len(), 2);

    // An old log lacks both pins.
    let first = |id: &str| g.pins.iter().position(|p| p.contains_key(id)).unwrap();
    let (first_a, first_b) = (first(&a), first(&b));
    let refused = g.check_old(&log, &[a.clone(), b.clone()], |n| {
        let mut held = vec![];
        // The state of the subgame around the running one was never checked.
        if (first_a..=outer).contains(&n) && g.depths[n] == 1 {
            held.push(a.clone());
        }
        if (first_b..=inner).contains(&n) {
            held.push(b.clone());
        }
        held
    });
    assert!(refused > 0);
    // One that was exported in the outer subgame, or by the fixed engine without the inner pin.
    let refused = g.check_old(&log, std::slice::from_ref(&b), |n| {
        if (first_b..=inner).contains(&n) {
            vec![b.clone()]
        } else {
            vec![]
        }
    });
    assert!(refused > 0);
}

/// Item 2. REQ-API-005, REQ-ZONE-002: only the innermost game makes a token.
#[test]
fn req_api_005_token_only_in_the_innermost_subgame() {
    let mut g = Game::nested(&cards());
    g.enter(CHILD);
    g.enter(CHILD);
    let a = g.make(A);
    g.end_child();
    assert!(g.export().header.definition_hashes.contains_key(&a));
    g.end_child();
    assert_eq!(derived(&g.export()), [a]);
    g.check();
}

/// Item 3. REQ-API-005: a token of the main game, exported during the subgame and after it.
#[test]
fn req_api_005_main_game_token_is_pinned_during_and_after_a_subgame() {
    let mut g = Game::nested(&cards());
    let a = g.make(A);
    g.enter(CHILD);
    g.step();
    assert_eq!(g.on_battlefield(), Vec::<String>::new(), "a new game");
    let during = g.check();
    assert_eq!(
        derived(&during),
        std::slice::from_ref(&a),
        "during the subgame"
    );
    // 10: older exporters left out the games around the running subgame.
    let first = g.pins.iter().position(|p| p.contains_key(&a)).unwrap();
    let refused = g.check_old(&during, std::slice::from_ref(&a), |n| {
        if n >= first && g.depths[n] == 0 {
            vec![a.clone()]
        } else {
            vec![]
        }
    });
    assert!(refused > 0);
    let b = g.make(B);
    g.end_child();
    assert_eq!(
        g.on_battlefield(),
        std::slice::from_ref(&a),
        "the main game goes on"
    );
    let log = g.check();
    assert!(derived(&log).contains(&a) && derived(&log).contains(&b));

    // 11: the main game still has the token.
    let old = without(&log, std::slice::from_ref(&a));
    assert_refused(&old, &g.defs, None);
}

/// Item 4. REQ-API-005, REQ-ZONE-002: two subgames after one another.
#[test]
fn req_api_005_two_subgames_in_one_match() {
    let mut f = finished();
    f.g.enter(CHILD);
    let b = f.g.make(B);
    f.g.end_child();
    let log = f.g.check();
    let mut want = vec![f.token, b];
    want.sort();
    assert_eq!(derived(&log), want);
}

/// Item 4. REQ-API-005, REQ-ZONE-002: one spell starts two subgames, with a token of the main game
/// before, between and after them.
#[test]
fn req_api_005_two_subgames_of_one_spell() {
    let twice = "test.twice";
    let mut defs = cards();
    let effect = json!([token(6), child(), token(7), child(), token(8)]);
    defs.push(spell(twice, effect));
    let mut g = Game::nested(&defs);
    g.enter(twice);
    let a = g.make(A);
    let p = g.request().chooser;
    g.e.concede(g.s, p).expect("concede");
    // The next subgame starts in the same call: `end_child` would expect the main game.
    let mut g = resumed(g);
    assert_eq!(g.depth(), 1, "the second subgame has started");
    assert_eq!(g.on_battlefield(), Vec::<String>::new(), "a new game");
    let b = g.make(B);
    assert_ne!(a, b);
    g.end_child();
    assert_eq!(g.on_battlefield().len(), 3, "the spell has resolved");
    assert_eq!(derived(&g.check()).len(), 5);
}

/// Notes the call made past the harness.
fn resumed(mut g: Game) -> Game {
    g.noted();
    g
}

// ---------------------------------------------------------------------------------------------
// 5: failed calls.

/// Makes calls that are refused; the header, the actions and the save stay as they were.
fn refuse(g: &mut Game) {
    let log = g.export();
    let saved = g.e.serialize_state(g.s).unwrap();
    let q = g.request();
    let good = scripted_answer(&q);
    let bystander = other(q.chooser);
    let unknown = RequestId::new(q.request_id.get() + 1000);
    let bad = R::SelectModes {
        modes: vec![9, 9, 9],
    };
    assert!(respond(&mut *g.e, g.s, q.chooser, q.request_id, bad).is_err());
    assert!(respond(&mut *g.e, g.s, q.chooser, unknown, good.clone()).is_err());
    assert!(respond(&mut *g.e, g.s, bystander, q.request_id, good).is_err());
    assert!(g.e.submit_timeout(g.s, bystander).is_err());
    let stranger = fineprint_base::ids::PlayerId::new(77);
    assert!(g.e.concede(g.s, stranger).is_err());
    assert_eq!(g.export(), log, "a refused call leaves no trace");
    assert_eq!(g.e.serialize_state(g.s).unwrap(), saved);
}

/// Item 5. REQ-API-002, REQ-API-005: refused calls before, in, at the end of and after a subgame.
#[test]
fn req_api_002_failed_calls_leave_the_recording_unchanged() {
    // The subgame ends into a question of the main game: nothing but the answer to it completes
    // the resolution. `last` makes a token before it asks.
    let last = "test.last_question";
    let parent = "test.child_then_ask";
    let mut defs = cards();
    defs[0] = spell(parent, json!([child(), token(4), may()]));
    let effect = json!([token(5), may(), life("LOSE_LIFE", 1000)]);
    defs.push(spell(last, effect));
    let mut g = Game::nested(&defs);
    refuse(&mut g);
    g.enter(parent);
    refuse(&mut g);
    let a = g.make(A);
    refuse(&mut g);
    // Up to the question in the middle of the spell that ends the subgame.
    g.cast(last);
    refuse(&mut g);
    while g.request().validate(&R::Yes).is_err() {
        g.step();
        assert_eq!(g.depth(), 1);
    }
    refuse(&mut g);
    g.answer(R::Yes);
    assert_eq!(g.depth(), 0, "the answer ends the subgame");
    assert!(g.request().validate(&R::No).is_ok(), "the parent asks");
    refuse(&mut g);
    g.answer(R::No);
    refuse(&mut g);
    assert_eq!(g.on_battlefield().len(), 1, "the token of the main game");
    let log = g.check();
    assert_eq!(derived(&log).len(), 3);
    assert!(derived(&log).contains(&a));
}

/// Item 5. REQ-API-002, REQ-API-005: a sandbox command that fails while a subgame is running pins
/// nothing, although its card is registered.
#[test]
fn req_api_002_failed_spawn_in_a_subgame_pins_nothing() {
    let extra = card("test.extra", "Creature", &[], "{0}", json!([]));
    let mut defs = cards();
    defs.push(extra);
    let mut f = subgame_format();
    f.allow_engine_undo = true;
    let mut g = Game::new(f, &defs, 3, 27, 14);
    g.enter(CHILD);
    let token = g.make(A);
    let spawn = |card: &str, owner| SandboxCommand::SpawnCard {
        card_def_id: card.into(),
        zone: ZoneId::Battlefield,
        position: Position::Top,
        owner,
        controller: owner,
        face_down: false,
    };
    let nobody = fineprint_base::ids::PlayerId::new(9);
    for command in [
        spawn("test.extra", nobody),
        spawn("test.unknown", P1),
        SandboxCommand::RewindToSnapshot { ticks: 100_000 },
    ] {
        let before = g.export();
        assert!(g.try_sandbox(command).is_err());
        let after = g.export();
        assert_eq!(
            after.header.definition_hashes,
            before.header.definition_hashes
        );
        assert_eq!(after.actions, before.actions);
        assert_eq!(after.state_hashes, before.state_hashes);
    }
    g.end_child();
    let log = g.check();
    assert_eq!(derived(&log), [token]);
    assert!(!log.header.definition_hashes.contains_key("test.extra"));
}

// ---------------------------------------------------------------------------------------------
// 6: rewinds.

/// Item 6. REQ-API-005: a token rewound away inside a subgame, which then ends.
#[test]
fn req_api_005_rewind_inside_a_subgame() {
    for again in [false, true] {
        let mut g = Game::nested_with(&cards(), true);
        g.enter(CHILD);
        let a = g.make(A);
        for _ in 0..30 {
            if g.on_battlefield().is_empty() && g.open() {
                break;
            }
            g.rewind();
        }
        assert_eq!(g.on_battlefield(), Vec::<String>::new(), "rewound");
        assert_eq!(g.depth(), 1, "still in the subgame");
        let mut want = vec![a];
        if again {
            want.push(g.make(B));
        }
        g.end_child();
        g.step();
        want.sort();
        assert_eq!(derived(&g.check()), want);
    }
}

/// Item 6. REQ-API-005: a rewind from the main game to a point in the finished subgame, and another
/// play from there.
#[test]
fn req_api_005_rewind_into_a_finished_subgame() {
    let mut f = finished_in(Game::nested_with(&cards(), true));
    back_to_the_token(&mut f);
    f.g.play(B);
    assert_eq!(f.g.on_battlefield().len(), 2);
    let log = f.g.check();
    assert!(derived(&log).contains(&f.token));
    assert_eq!(derived(&log).len(), 2);
}

fn back_to_the_token(f: &mut Finished) {
    for _ in 0..30 {
        if f.g.on_battlefield() == [f.token.clone()] {
            return;
        }
        f.g.rewind();
    }
    panic!("not back in the subgame");
}

/// Item 6. REQ-API-005: a rewind through the subgame to before it started, with and without another
/// one.
#[test]
fn req_api_005_rewind_to_before_a_subgame() {
    for again in [false, true] {
        let mut f = finished_in(Game::nested_with(&cards(), true));
        back_to_the_token(&mut f);
        let mut cast = false;
        for _ in 0..60 {
            let stack = f.g.view()["zones"]["stack"].to_string();
            cast |= stack.contains(CHILD);
            if cast && stack == "[]" {
                break;
            }
            f.g.rewind();
        }
        assert!(cast && f.g.open(), "before the spell was cast");
        assert_eq!(f.g.depth(), 0);
        let mut want = vec![f.token];
        if again {
            f.g.enter(CHILD);
            want.push(f.g.make(B));
            f.g.end_child();
        }
        want.sort();
        assert_eq!(derived(&f.g.check()), want);
    }
}

// ---------------------------------------------------------------------------------------------
// 9: random play.

/// Item 9. REQ-API-005, REQ-ZONE-002: whatever is played, the pins only grow and every prefix loads.
#[test]
fn req_api_005_random_play_keeps_every_pin() {
    let mut defs = cards();
    defs.push(spell(
        "test.both",
        json!([token(3), child(), token(4), child()]),
    ));
    defs.push(spell(
        "test.gasp",
        json!([token(5), life("LOSE_LIFE", 1000)]),
    ));
    let mut dropped = 0;
    for seed in 1..=8 {
        let undo = seed % 2 == 0;
        let mut g = Game::nested_with(&defs, undo);
        // The main game must not end at once.
        g.enter(CHILD);
        wander(&mut g, seed, 30, undo, &[CHILD, "test.both"]);
        // A walk seldom ends a subgame by itself while a token is there.
        if g.depth() > 0 && !g.on_battlefield().is_empty() {
            g.end_child();
        }
        dropped += (1..g.depths.len())
            .filter(|&k| g.depths[k] < g.depths[k - 1] && !g.boards[k - 1].is_empty())
            .count();
        // Replaying takes long: every fourth prefix, and the whole log.
        g.check_prefixes(|n| n % 4 == 0);
    }
    assert!(dropped >= 2, "subgames with tokens that ended: {dropped}");
}

// ---------------------------------------------------------------------------------------------
// 10, 11: logs of older exporters and altered pins.

/// Item 10. REQ-API-005: an old log loads as a whole and says which definition has no pin; a prefix
/// that ends in the subgame with the token is refused.
#[test]
fn req_api_005_old_log_of_a_finished_subgame() {
    let f = finished();
    let first = f.g.pins.iter().position(|p| p.contains_key(&f.token));
    assert_eq!(first, Some(f.made), "the last pass makes the token");
    let token = [f.token.clone()];
    let refused = f.g.check_old(&f.log, &token, |n| {
        if (f.made..f.ended).contains(&n) {
            token.to_vec()
        } else {
            vec![]
        }
    });
    assert_eq!(refused, f.ended - f.made);
}

/// Item 10. REQ-API-005: several unpinned definitions are ascending, whatever order they were made in.
#[test]
fn req_api_005_unpinned_definitions_are_ascending() {
    let mut defs = cards();
    for power in 10..16 {
        defs.push(spell(&format!("test.maker_{power}"), json!([token(power)])));
    }
    let mut g = Game::nested(&defs);
    g.enter(CHILD);
    let made: Vec<_> = (10..16)
        .map(|power| g.make(&format!("test.maker_{power}")))
        .collect();
    assert!(!made.is_sorted(), "the test needs another order: {made:?}");
    g.end_child();
    let (_, _, r) = g.loaded(&without(&g.export(), &made), None);
    let mut want = made;
    want.sort();
    assert_eq!(r.unpinned_definitions, want);
}

/// Item 10. REQ-API-005: the session of an old log exports the complete header.
#[test]
fn req_api_005_old_log_is_exported_with_every_pin() {
    let f = finished();
    let old = without(&f.log, std::slice::from_ref(&f.token));
    let (e, s, _) = f.g.loaded(&old, None);
    assert_eq!(e.export_replay_log(s).unwrap(), f.log);
}

/// Item 11. REQ-API-005: a wrong hash for a dropped definition is drift, not a missing pin.
#[test]
fn req_api_005_wrong_hash_of_a_dropped_definition_is_refused() {
    let f = finished();
    let bad = roundtrip(&with_wrong_hash(&f.log, &f.token));
    for n in f.made..=bad.actions.len() {
        assert_refused(&bad, &f.g.defs, Some(n));
    }
    assert_refused(&bad, &f.g.defs, None);
    let r = load(&bad, &f.g.defs, None).1.expect("drift is Ok");
    let want = DriftEntry::DefinitionChanged {
        card_def_id: f.token.clone(),
        recorded: bad.header.definition_hashes[&f.token].clone(),
        loaded: f.log.header.definition_hashes[&f.token].clone(),
    };
    assert_eq!(r.drift.entries, [want]);
}

/// Item 11. REQ-API-005: pins in use, by the match or by a deck, are required after a subgame too.
#[test]
fn req_api_005_missing_pin_in_use_is_refused() {
    let mut g = Game::nested(&cards());
    g.enter(CHILD);
    let gone = g.make(A);
    let running = g.export();
    assert_refused(
        &without(&running, std::slice::from_ref(&gone)),
        &g.defs,
        None,
    );
    g.end_child();
    let kept = g.make(B);
    let log = g.export();
    for id in [kept.as_str(), CHILD, A, B] {
        assert_refused(&without(&log, &[id.to_owned()]), &g.defs, None);
        // Also when the dropped pin is missing as well.
        let old = without(&log, &[id.to_owned(), gone.clone()]);
        assert_refused(&old, &g.defs, None);
    }
    for id in [kept.as_str(), CHILD] {
        assert_refused(&with_wrong_hash(&log, id), &g.defs, None);
    }
}

/// Item 11. REQ-API-005: a dropped definition that comes back in the main game is in use again.
#[test]
fn req_api_005_dropped_definition_in_use_again_is_required() {
    let mut f = finished();
    assert_eq!(f.g.make(A), f.token);
    let log = without(&f.g.export(), std::slice::from_ref(&f.token));
    assert_refused(&log, &f.g.defs, None);
}

/// Item 10, 11. REQ-API-005: a rewound timeline was pinned by older exporters, so its pin is required.
#[test]
fn req_api_005_pin_of_a_rewound_timeline_is_required() {
    let mut g = Game::nested_with(&cards(), true);
    let a = g.make(A);
    for _ in 0..30 {
        if g.on_battlefield().is_empty() {
            break;
        }
        g.rewind();
    }
    assert_eq!(g.on_battlefield(), Vec::<String>::new(), "rewound");
    let log = g.check();
    assert_refused(&without(&log, &[a]), &g.defs, None);
}

/// Item 11. REQ-API-005: other drift is reported with an empty list.
#[test]
fn req_api_005_drift_lists_no_unpinned_definition() {
    let f = finished();
    let mut old = without(&f.log, std::slice::from_ref(&f.token));
    old.header.engine_version = "0.0.0-test".into();
    assert_refused(&old, &f.g.defs, None);
    let mut defs = f.g.defs.clone();
    defs[1] = spell(A, json!([token(9)]));
    let old = without(&f.log, std::slice::from_ref(&f.token));
    assert_refused(&old, &defs, None);
    assert_refused(&f.log, &defs, None);
}

// ---------------------------------------------------------------------------------------------
// 12-14.

/// Item 12. REQ-API-005: the bytes of the log carry the pin, and the decoded log loads.
#[test]
fn req_api_005_encoded_log_carries_the_pin() {
    let f = finished();
    let back = ReplayLog::decode(&f.log.encode().unwrap()).unwrap();
    assert!(back.header.definition_hashes.contains_key(&f.token));
    let (_, _, r) = f.g.loaded(&back, Some(f.made));
    assert_eq!(r.unpinned_definitions, Vec::<String>::new());
    let (_, _, r) = f.g.loaded(&back, None);
    assert_eq!(r.unpinned_definitions, Vec::<String>::new());
    // The old log has another header and otherwise the same content.
    let old = roundtrip(&without(&f.log, std::slice::from_ref(&f.token)));
    assert_eq!(old.actions, back.actions);
    let (_, _, r) = f.g.loaded(&old, None);
    assert_eq!(r.unpinned_definitions, [f.token]);
}

/// Item 12. REQ-API-005: the recorder exports the same pins as the engine.
#[test]
fn req_api_005_recorder_keeps_the_pin() {
    let mut format = subgame_format();
    format.banlist_ref = None;
    format.deck.min_main = 1;
    format.deck.max_copies = 200;
    format.deck.max_main = Some(200);
    format.starting_hand_size = 14;
    let recorder = Box::new(ReplayRecorder::new(RulesEngine::new()));
    let f = finished_in(Game::on(recorder, format, &cards(), 3, 27));
    assert_eq!(derived(&f.log), std::slice::from_ref(&f.token));
    assert_eq!(f.g.check(), finished().log);
}

/// Item 13. REQ-CORE-004: after the subgame no viewer is told anything about its token.
#[test]
fn req_core_004_views_and_events_do_not_name_a_dropped_token() {
    let mut f = finished();
    let viewers = [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator];
    let hash = f.g.pins[f.made][&f.token].clone();
    let hex = f.token.strip_prefix("inline.").unwrap().to_owned();
    let old = without(&f.log, std::slice::from_ref(&f.token));
    let (e, s, _) = f.g.loaded(&old, None);
    let silent = |e: &dyn IRulesEngine, s| {
        for v in viewers {
            let view = json!(e.get_player_view(s, v).unwrap()).to_string();
            let events = json!(e.get_domain_events(s, v).unwrap()).to_string();
            for text in [view, events] {
                for secret in [&hash, &hex] {
                    assert!(!text.contains(secret.as_str()), "{v:?}: {text}");
                }
            }
        }
    };
    silent(&e, s);
    for _ in 0..12 {
        silent(&*f.g.e, f.g.s);
        f.g.step();
    }
    let q = f.g.request();
    let bad = R::SelectModes { modes: vec![9] };
    let error: ApiError =
        respond(&mut *f.g.e, f.g.s, q.chooser, q.request_id, bad).expect_err("refused");
    assert!(!format!("{error} {error:?}").contains(&hex));

    // The call that ends the subgame.
    let (e, s, _) = f.g.loaded(&f.log, Some(f.ended));
    silent(&e, s);
}

/// Item 14. REQ-CORE-001, REQ-API-005: equal matches give equal bytes and equal loads.
#[test]
fn req_core_001_export_and_load_are_deterministic() {
    let (one, two) = (finished(), finished());
    let bytes = one.log.encode().unwrap();
    assert_eq!(bytes, two.log.encode().unwrap());
    assert_eq!(bytes, one.g.export().encode().unwrap());
    assert_eq!(one.g.pins, two.g.pins);
    let old = without(&one.log, std::slice::from_ref(&one.token));
    for log in [&one.log, &old] {
        for n in [Some(one.made), Some(one.ended), None] {
            let results = [0, 1].map(|_| load(log, &one.g.defs, n).1);
            assert_eq!(results[0], results[1], "{n:?}");
        }
        let results = [0, 1].map(|_| {
            let (e, s, _) = one.g.loaded(log, None);
            let bytes = e.export_replay_log(s).unwrap().encode().unwrap();
            (bytes, e.serialize_state(s).unwrap())
        });
        assert_eq!(results[0], results[1]);
        assert_eq!(results[0].0, bytes);
    }
}
