// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! THE LEAK PROPERTY TEST (REQ-CORE-004; REQ-NET-001, REQ-NET-002): views compared with the
//! omniscient state over many deterministic random games and random component worlds.
//! Black-box: written from the FP-078 brief only (requirement F).
//!
//! For every viewer in {Player 1, Player 2, Spectator}, at game start and after every accepted
//! answer, the checker of `spec_view_support.rs` asserts on the JSON text AND the MessagePack
//! bytes: (1) no identifying token of an object the viewer cannot identify (OBJ_/CARD_ ids,
//! numeric ids under id keys, cardDefId, name, definitionHash, memory) unless visible through
//! another identified object; (2) every OBJ_ id is of an object the viewer may see; (3) every
//! count is true; (4) knownContents is sorted set knowledge; (5) the spectator identifies
//! nothing hidden; (6) the public fields equal the omniscient state's. A mutation check proves
//! the checker detects an injected leak.
//!
//! Facade games track the cards seen and bottomed by each player independently of the host.
//! Decks: seat 1 draws mostly from
//! definitions 1-6, seat 2 from 7-12, so many cards stay in hidden zones for long stretches.

#[path = "spec_view_support.rs"]
mod support;

use fineprint_core::api::MatchConfig;
use fineprint_core::api::Viewer;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::format::TimeoutPolicy;
use serde_json::json;
use support::*;

/// Games per test function (4 functions: 200 games).
const GAMES_PER_TEST: u64 = 50;
/// Answer cap per game.
const STEP_CAP: usize = 300;

#[derive(Default)]
struct Tally {
    games: u64,
    conceded: u64,
    timed_out: u64,
    natural: u64,
    answers: u64,
}

/// One random game: random decks, random policy, random answers from the pending request's
/// options; ends naturally, by `concede`, or by `submit_timeout`. Checks every view at start
/// and after every accepted answer (and after the ending call).
fn leak_game(seed: u64, t: &mut Tally) {
    let defs = catalog();
    let mut g = Gen::new(seed.wrapping_mul(0x9E37_79B9).wrapping_add(17));
    let policy = match g.below(3) {
        0 => TimeoutPolicy::AutoPass,
        1 => TimeoutPolicy::AutoPassThenDefaultChoice,
        _ => TimeoutPolicy::GameLoss,
    };
    let config = MatchConfig {
        format: tiny_format(policy),
        decks: vec![random_deck(&mut g, 0), random_deck(&mut g, 1)],
        starting_player: None,
    };
    // 0: play on; 1: concede at a random step; 2: time out at a random step.
    let ending = g.below(3);
    let end_at = g.range(0, 60);
    let mut e = view_engine();
    let s = e.create_match(config, g.next_u64()).expect("create_match");
    let mut knowledge = FacadeKnowledge::default();
    check_facade(
        e.as_ref(),
        s,
        &defs,
        &mut knowledge,
        &format!("seed {seed} start"),
    );
    let mut log = Vec::new();
    t.games += 1;
    for step in 0..STEP_CAP {
        let Some(req) = pending(e.as_ref(), s) else {
            t.natural += 1;
            return;
        };
        let hand = FacadeKnowledge::hand(e.as_ref(), s, &req);
        if ending != 0 && step == end_at {
            let before = version_of(e.as_ref(), s);
            let r = if ending == 1 {
                let ps = facade_players(e.as_ref(), s);
                t.conceded += 1;
                e.concede(s, ps[g.below(2)]).expect("concede")
            } else {
                t.timed_out += 1;
                e.submit_timeout(s, req.chooser).expect("submit_timeout")
            };
            if ending == 2 && policy != TimeoutPolicy::GameLoss {
                knowledge.accepted(&req, &hand, &req.default_on_timeout);
            }
            assert!(version_of(e.as_ref(), s) > before);
            check_facade(
                e.as_ref(),
                s,
                &defs,
                &mut knowledge,
                &format!("seed {seed} after ending call"),
            );
            if r.game_over.is_some() {
                return;
            }
            continue;
        }
        let r = random_step(e.as_mut(), s, &mut g, &mut log).expect("step");
        knowledge.accepted(&req, &hand, &log.last().expect("accepted answer").response);
        t.answers += 1;
        check_facade(
            e.as_ref(),
            s,
            &defs,
            &mut knowledge,
            &format!("seed {seed} step {step}"),
        );
        if r.game_over.is_some() {
            t.natural += 1;
            return;
        }
    }
}

fn leak_batch(first: u64) -> Tally {
    let mut t = Tally::default();
    for seed in first..first + GAMES_PER_TEST {
        leak_game(seed, &mut t);
    }
    assert_eq!(t.games, GAMES_PER_TEST);
    assert!(t.conceded > 0, "the batch includes games ended by concede");
    assert!(
        t.timed_out > 0,
        "the batch includes games with submit_timeout"
    );
    assert!(
        t.answers > GAMES_PER_TEST * 5,
        "games make progress: {} answers",
        t.answers
    );
    t
}

/// REQ-CORE-004, REQ-NET-001, REQ-NET-002: leak property, facade games 1-50.
#[test]
fn view_leak_property_facade_games_batch_1() {
    leak_batch(1);
}

/// REQ-CORE-004, REQ-NET-001, REQ-NET-002: leak property, facade games 51-100.
#[test]
fn view_leak_property_facade_games_batch_2() {
    leak_batch(1 + GAMES_PER_TEST);
}

/// REQ-CORE-004, REQ-NET-001, REQ-NET-002: leak property, facade games 101-150.
#[test]
fn view_leak_property_facade_games_batch_3() {
    leak_batch(1 + 2 * GAMES_PER_TEST);
}

/// REQ-CORE-004, REQ-NET-001, REQ-NET-002: leak property, facade games 151-200.
#[test]
fn view_leak_property_facade_games_batch_4() {
    leak_batch(1 + 3 * GAMES_PER_TEST);
}

/// REQ-CORE-004, REQ-NET-002: both players reshuffle twice, then keep. At each
/// intermediate step and on a fresh engine, check both private views and the spectator.
/// Cards reshuffled out of hand remain set knowledge without a position. Only the two
/// deliberately bottomed cards in each library have known positions.
#[test]
fn view_leak_mulligan_knowledge_survives_restore() {
    let defs = catalog();
    let mut engine = view_engine();
    let s = engine
        .create_match(fixed_config(TimeoutPolicy::AutoPass), 23)
        .expect("match");
    let mut knowledge = FacadeKnowledge::default();
    for round in 0..3 {
        for _ in 0..2 {
            let req = pending(engine.as_ref(), s).expect("pending mulligan");
            let ChoicePayload::MulliganDecision {
                hand, to_bottom, ..
            } = &req.payload
            else {
                panic!("unexpected request");
            };
            assert_eq!(*to_bottom, round);
            let before = FacadeKnowledge::hand(engine.as_ref(), s, &req);
            let answer = if round < 2 {
                ChoiceResponse::TakeMulligan
            } else {
                ChoiceResponse::KeepHand {
                    bottom: vec![hand[2], hand[0]],
                }
            };
            respond(
                engine.as_mut(),
                s,
                req.chooser,
                req.request_id,
                answer.clone(),
            )
            .expect("accepted");
            knowledge.accepted(&req, &before, &answer);
            check_facade(
                engine.as_ref(),
                s,
                &defs,
                &mut knowledge,
                "after mulligan decision",
            );
        }
    }
    let bytes = engine.serialize_state(s).expect("serialize");
    let mut restored = view_engine();
    let copy = restored.deserialize_state(&bytes).expect("restore");
    check_facade(
        restored.as_ref(),
        copy,
        &defs,
        &mut knowledge,
        "after restoring mulligans",
    );
    for p in facade_players(restored.as_ref(), copy) {
        let view = restored
            .get_player_view(copy, Viewer::Player(p))
            .expect("view");
        let data = parse(&view.to_json().expect("json"));
        let positions = data["zones"]["libraries"][pstr(p)]["knownPositions"]
            .as_object()
            .expect("known positions");
        assert_eq!(positions.len(), 2);
        assert!(positions.contains_key("3") && positions.contains_key("4"));
    }
}

/// REQ-CORE-004: leak property over random component worlds built with `ViewSource`, where
/// hidden knowledge comes from `Knowledge` operations (reveal an opponent's hand card to one
/// player, reveal to all, look at the top of a library and record the positions, look at an
/// opponent's library, shuffle, face-down permanents, hidden exile with look permissions); each
/// path is exercised at least 100 times in random combinations; the oracle is exactly
/// `Knowledge::can_identify` / `position_known`.
#[test]
fn view_leak_property_component_worlds() {
    let mut paths = Paths::default();
    let mut worlds = 0;
    for seed in 0..400u64 {
        let w = random_world(seed, &mut paths);
        worlds += 1;
        let omni = omni_json(&w.omni());
        for v in w.viewers() {
            let bad = check_all(&w.oracle(v), &w.view(v), &omni);
            assert!(bad.is_empty(), "world seed {seed} {v:?}: {bad:#?}");
        }
        if paths.min() >= 100 && worlds >= 150 {
            break;
        }
    }
    assert!(
        paths.min() >= 100,
        "every hidden-information path >= 100 times: {paths:?}"
    );
}

/// The mutation check: the checker is not vacuous. A correct view passes; the same view with
/// one hidden object's cardDefId, name, definitionHash, `OBJ_<n>`, `CARD_<n>` or numeric id
/// injected is flagged, in JSON and in MessagePack (REQ-CORE-004).
#[test]
fn view_leak_checker_detects_injected_leaks() {
    // Facade: P1 at game start cannot see P2's hand or any library.
    let defs = catalog();
    let mut e = view_engine();
    let s = e
        .create_match(fixed_config(TimeoutPolicy::AutoPass), 5)
        .expect("create_match");
    let omni = omni_json(&e.get_omniscient_state(s).expect("omni"));
    let ps = facade_players(e.as_ref(), s);
    for v in [
        Viewer::Player(ps[0]),
        Viewer::Player(ps[1]),
        Viewer::Spectator,
    ] {
        let o = oracle_from_omni(&omni, v, &defs);
        let view = e.get_player_view(s, v).expect("view");
        assert!(
            check_all(&o, &view, &omni).is_empty(),
            "the correct view passes"
        );
        assert_eq!(
            mutate_all(&o, &parse(&view.to_json().expect("json"))),
            6,
            "{v:?}: every mutation applies at game start"
        );
    }
    // Component world: knowledge-derived hidden information.
    let mut paths = Paths::default();
    let mut applied = 0;
    for seed in 0..10u64 {
        let w = random_world(seed, &mut paths);
        for v in w.viewers() {
            let o = w.oracle(v);
            applied += mutate_all(&o, &parse(&w.view(v).to_json().expect("json")));
        }
    }
    assert!(
        applied >= 60,
        "component-world mutations applied: {applied}"
    );
}

/// Applies every mutation the oracle allows; returns how many were applied (each one asserted
/// detected).
fn mutate_all(o: &Oracle, view: &serde_json::Value) -> usize {
    let mut n = 0;
    if let Some(x) = leakable(o) {
        assert_detected(o, view, "cardDefId", json!(x.def_id));
        assert_detected(o, view, "testName", json!(x.name));
        assert_detected(o, view, "definitionHash", json!(x.hash));
        n += 3;
    }
    if let Some(h) = hidden_obj(o) {
        assert_detected(o, view, "objectId", json!(format!("OBJ_{}", h.id)));
        assert_detected(o, view, "cardId", json!(format!("CARD_{}", h.card)));
        // A numeric id under an id key.
        let m = inject(view, o, "attachedTo", json!(h.id));
        let text = serde_json::to_string(&m).expect("json");
        assert!(
            !check_view(o, &m, text.as_bytes()).is_empty(),
            "mutation check: a numeric hidden ObjectId must be detected"
        );
        let mp = rmp_serde::to_vec_named(&m).expect("msgpack");
        assert!(
            !check_view(o, view, &mp).is_empty(),
            "mutation check: a numeric hidden ObjectId in MessagePack must be detected"
        );
        n += 3;
    }
    n
}
