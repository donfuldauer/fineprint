// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A match forked, saved or edited while DISCOVER asks whether to cast the found card goes on
//! with the same resolution, so a turn, phase or step is added once
//! (REQ-API-004, REQ-CORE-001, REQ-API-003; CR 701.57a, 500.7, 500.8, 500.9).
#[path = "spec_api_fork_inside_resolution_support.rs"]
mod inside;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::IRulesEngine;
use inside::hand::support::bytes;
use inside::hand::{P1, P2};
use inside::*;

const P3: PlayerId = PlayerId::new(3);

/// The untouched match, checked against the script itself.
fn untouched(scenario: &Scenario, added: Added, cast: bool) -> Run {
    let mut t = scenario.stop();
    assert_eq!(offered(&t, t.session).len(), 1, "one card was found");
    let (_, worth) = found_card(&t);
    let s = t.session;
    let run = play(&mut t, s, cast);
    assert_eq!(added.times(&run), 1, "{added:?} {:?}", run.trace);
    let found = if cast { worth } else { 0 };
    assert_eq!(run.life, [30 + found, 20]);
    run
}

fn at_the_window(added: Added) {
    let scenario = discovering(added, 2);
    for cast in [true, false] {
        let reference = untouched(&scenario, added, cast);
        for way in WAYS {
            let what = format!("{added:?} cast={cast}");
            let mut t = scenario.stop();
            let parent = t.session;
            let (before, payload) = (asked(&t, parent), t.request().payload);
            let s = way.apply(&mut t, &scenario.prior());
            assert_eq!(asked(&t, s), before, "{what} {way:?}: the question");
            if way.viewer().is_none() {
                assert_eq!(question(&t, s).payload, payload, "{what} {way:?}");
            }
            if way.edits() {
                let life = &omniscient(&t, s)["players"][1]["life"];
                assert_eq!(life, EDITED_LIFE, "{what} {way:?}");
            }
            let run = play(&mut t, s, cast);
            assert_eq!(added.times(&run), 1, "{what} {way:?}: {:?}", run.trace);
            assert_same_run(&run, &reference, way, &what);
            // The original is not disturbed by its copy.
            if s != parent {
                let edited = matches!(way, Way::EditedFork(_));
                let way = if edited { way } else { Way::Fork };
                let run = play(&mut t, parent, cast);
                assert_same_run(&run, &reference, way, &format!("{what} original"));
            }
        }
    }
}

/// REQ-API-004, REQ-CORE-001, REQ-API-003 (CR 701.57a, 500.7).
#[test]
fn req_api_004_discover_adds_a_turn_once() {
    at_the_window(Added::Turn);
}

/// REQ-API-004, REQ-CORE-001, REQ-API-003 (CR 701.57a, 500.8).
#[test]
fn req_api_004_discover_adds_a_phase_once() {
    at_the_window(Added::Phase);
}

/// REQ-API-004, REQ-CORE-001, REQ-API-003 (CR 701.57a, 500.9).
#[test]
fn req_api_004_discover_adds_a_step_once() {
    at_the_window(Added::Step);
}

/// REQ-API-004, REQ-CORE-001, REQ-API-003 (CR 701.57a, 608.2d): the question after the window.
#[test]
fn req_api_004_a_later_question_of_the_same_spell_goes_on() {
    for added in ADDED {
        let scenario = discovering(added, 2);
        for cast in [true, false] {
            let reference = untouched(&scenario, added, cast);
            for way in WAYS {
                let what = format!("{added:?} cast={cast}");
                let mut t = scenario.stop_later(cast);
                let before = asked(&t, t.session);
                let s = way.apply(&mut t, &scenario.prior());
                assert_eq!(asked(&t, s), before, "{what} {way:?}: the question");
                let run = play(&mut t, s, false);
                assert_eq!(added.times(&run), 1, "{what} {way:?}: {:?}", run.trace);
                assert_same_run(&run, &reference, way, &what);
            }
        }
    }
}

/// REQ-API-004, REQ-CORE-001: the property over samples, viewers and answers.
#[test]
fn req_api_004_every_sample_takes_as_many_turns_as_the_match() {
    let scenario = discovering(Added::Turn, 2);
    for cast in [true, false] {
        let mut t = scenario.stop();
        let parent = t.session;
        let copies: Vec<_> = (0..8)
            .flat_map(|salt| [(P1, salt), (P2, salt)])
            .map(|(p, salt)| {
                let way = Way::Determinized(p, salt);
                (way, way.apply(&mut t, &scenario.prior()))
            })
            .collect();
        let before = asked(&t, parent);
        let reference = play(&mut t, parent, cast);
        assert_eq!(reference.own_turns(), 2);
        for (way, s) in copies {
            assert_eq!(asked(&t, s), before, "{way:?}");
            let run = play(&mut t, s, cast);
            assert_eq!(run.own_turns(), 2, "{way:?} cast={cast}");
            // The life total names the card that was cast: it is public, so never resampled.
            assert_eq!(run.life, reference.life, "{way:?} cast={cast}");
        }
    }
}

/// REQ-API-004, REQ-CORE-001: the same salt gives the same sample.
#[test]
fn req_api_004_the_same_salt_gives_the_same_fork() {
    let scenario = discovering(Added::Turn, 2);
    for viewer in [P1, P2] {
        let mut t = scenario.stop();
        let way = Way::Determinized(viewer, 5);
        let [a, b] = [(); 2].map(|()| way.apply(&mut t, &scenario.prior()));
        let zones = |s| omniscient(&t, s)["zones"].clone();
        assert_eq!(zones(a), zones(b));
        assert_eq!(play(&mut t, a, true), play(&mut t, b, true));
    }
}

/// REQ-API-004, REQ-CORE-001 (CR 800.4a): a player who is not asked concedes at the question,
/// in the match or in a copy of it.
#[test]
fn req_core_001_a_concession_at_the_question_keeps_the_resolution() {
    for added in ADDED {
        let scenario = discovering(added, 3);
        for cast in [true, false] {
            for leaver in [P2, P3] {
                for way in [None, Some(Way::Fork), Some(Way::Determinized(P1, 1))] {
                    let what = format!("{added:?} cast={cast} {leaver:?} {way:?}");
                    let mut t = scenario.stop();
                    let before = asked(&t, t.session);
                    let (_, worth) = found_card(&t);
                    let s = way.map_or(t.session, |w| w.apply(&mut t, &scenario.prior()));
                    let r = t.engine.concede(s, leaver).expect("a concession");
                    assert!(r.game_over.is_none(), "{what}: two players are left");
                    assert_eq!(asked(&t, s), before, "{what}: the question");
                    let run = play(&mut t, s, cast);
                    assert_eq!(added.times(&run), 1, "{what}: {:?}", run.trace);
                    let gone = format!("PLAYER_{}", leaver.get());
                    assert!(run.trace.iter().all(|m| m.active != gone), "{what}");
                    let found = if cast { worth } else { 0 };
                    assert_eq!(run.life[0], 30 + found, "{what}");
                }
            }
        }
    }
}

/// REQ-CORE-001, REQ-API-003: a match edited at the question replays, whole and up to the edit.
#[test]
fn req_core_001_an_edited_match_replays() {
    for added in ADDED {
        let scenario = discovering(added, 2);
        for (cast, sba, later) in [
            (true, true, false),
            (true, false, false),
            (false, true, false),
            (false, false, false),
            (true, true, true),
            (false, false, true),
        ] {
            let what = format!("{added:?} cast={cast} sba={sba} later={later}");
            let mut t = if later {
                scenario.stop_later(cast)
            } else {
                scenario.stop()
            };
            let s = t.session;
            edit(&mut t, s, sba).expect("the edit");
            let cards = scenario.definitions();
            let mut at_the_edit = replayed(&t, &cards, None);
            assert_same_match(&at_the_edit, &t, &what);
            let run = play(&mut t, s, cast && !later);
            assert_eq!(added.times(&run), 1, "{what}: {:?}", run.trace);
            assert_same_match(&replayed(&t, &cards, None), &t, &what);
            // The replayed match goes on like the recorded one.
            let copy = at_the_edit.session;
            assert_eq!(play(&mut at_the_edit, copy, cast && !later), run, "{what}");
            assert_same_match(&at_the_edit, &t, &what);
        }
    }
}

/// REQ-API-004: a fork for player 2 holds no card of player 1's hand or library unless the
/// prior names it. The hand and library of player 1 hold cards the prior leaves out.
#[test]
fn req_api_004_a_fork_reveals_no_hidden_card() {
    let scenario = discovering(Added::Turn, 2);
    let mut t = scenario.stop();
    let (public, _) = found_card(&t);
    let hidden: Vec<_> = scenario
        .prior()
        .into_iter()
        .filter(|(id, _)| ![SPELL, COSTLY, public.as_str()].contains(id))
        .filter(|(id, _)| t.count("hands", id) + t.count("libraries", id) > 0)
        .collect();
    assert!(!hidden.is_empty(), "player 1 has a card player 2 never saw");
    let prior = [(COSTLY, 60)];
    let hidden_from = |text: &str, what: &str| {
        for (id, _) in &hidden {
            assert!(!text.contains(id), "{what} names {id}");
        }
    };
    for salt in 0..6 {
        let s = t.salted_fork(Some(P2), &prior, salt);
        let state = omniscient(&t, s);
        for zone in ["hands", "libraries"] {
            hidden_from(&state["zones"][zone]["PLAYER_1"].to_string(), zone);
        }
        hidden_from(&format!("{:?}", question(&t, s)), "the question");
        // A refused call in the fork does not name them either.
        let before = bytes(&t.engine, s);
        let wrong = t.engine.submit_action(
            s,
            P2,
            fineprint_core::api::PlayerAction::Respond {
                request_id: question(&t, s).request_id,
                response: fineprint_core::choice::ChoiceResponse::PassPriority,
            },
        );
        hidden_from(&format!("{:?}", wrong.unwrap_err()), "the error");
        assert_eq!(bytes(&t.engine, s), before);
        assert_eq!(play(&mut t, s, true).own_turns(), 2, "salt {salt}");
    }
}
