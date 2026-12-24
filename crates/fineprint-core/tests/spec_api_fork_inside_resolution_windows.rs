// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Forks, saves and edits at the cascade window, at the window in which a card is cast during
//! a search, and at the questions that follow them (REQ-API-004, REQ-CORE-001, REQ-API-003;
//! CR 702.85b, 734.1).
#[path = "spec_api_fork_inside_resolution_support.rs"]
mod inside;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::IRulesEngine;
use inside::hand::{P1, P2};
use inside::*;

/// REQ-API-004, REQ-CORE-001, REQ-API-003 (CR 702.85b, 500.7).
#[test]
fn req_api_004_cascade_window() {
    for found_adds in [false, true] {
        let scenario = cascading(found_adds, 2);
        for cast in [true, false] {
            let what = format!("found_adds={found_adds} cast={cast}");
            let mut t = scenario.stop();
            let (_, worth) = found_card(&t);
            let s = t.session;
            let reference = play(&mut t, s, cast);
            let turns = if found_adds && !cast { 1 } else { 2 };
            assert_eq!(reference.own_turns(), turns, "{what}");
            let own = if found_adds { 20 } else { 0 };
            let may = if found_adds && cast { 10 } else { 0 };
            let found = if cast { worth } else { 0 };
            assert_eq!(reference.life, [20 + own + may + found, 20], "{what}");
            for way in WAYS {
                let mut t = scenario.stop();
                let before = asked(&t, t.session);
                let s = way.apply(&mut t, &scenario.prior());
                assert_eq!(asked(&t, s), before, "{what} {way:?}: the question");
                let run = play(&mut t, s, cast);
                assert_eq!(run.own_turns(), turns, "{what} {way:?}");
                assert_same_run(&run, &reference, way, &what);
            }
        }
    }
}

/// REQ-API-004, REQ-CORE-001, REQ-API-003 (CR 702.85a, 702.85b): the next question of the same
/// cascade, asked once the window was passed.
#[test]
fn req_api_004_question_after_the_cascade_window() {
    for found_adds in [false, true] {
        let scenario = cascading(found_adds, 2);
        for cast in [true, false] {
            let what = format!("found_adds={found_adds} cast={cast}");
            let mut t = scenario.stop_at(CASCADE_HIT, false);
            let s = t.session;
            let reference = play(&mut t, s, cast);
            let turns = if found_adds && !cast { 1 } else { 2 };
            assert_eq!(reference.own_turns(), turns, "{what}");
            for way in WAYS {
                let mut t = scenario.stop_at(CASCADE_HIT, false);
                let before = asked(&t, t.session);
                let s = way.apply(&mut t, &scenario.prior());
                assert_eq!(asked(&t, s), before, "{what} {way:?}: the question");
                let run = play(&mut t, s, cast);
                assert_eq!(run.own_turns(), turns, "{what} {way:?}");
                assert_same_run(&run, &reference, way, &what);
            }
        }
    }
}

/// REQ-API-004, REQ-CORE-001, REQ-API-003 (CR 702.85b, 608.2d): the card that was cast adds the
/// turn and then asks.
#[test]
fn req_api_004_question_of_the_card_cascade_cast() {
    let scenario = cascading(true, 2);
    let mut t = scenario.stop();
    let s = t.session;
    let reference = play(&mut t, s, true);
    assert_eq!(reference.own_turns(), 2);
    for way in WAYS {
        let mut t = scenario.stop_later(true);
        let before = asked(&t, t.session);
        let s = way.apply(&mut t, &scenario.prior());
        assert_eq!(asked(&t, s), before, "{way:?}: the question");
        let run = play(&mut t, s, false);
        assert_eq!(run.own_turns(), 2, "{way:?}");
        assert_same_run(&run, &reference, way, "later");
    }
}

/// REQ-API-004, REQ-CORE-001, REQ-API-003 (CR 734.1, 701.23a): the window is hidden from
/// player 2, so a fork for that player may show the next question of the search instead.
#[test]
fn req_api_004_search_window() {
    for added in ADDED {
        let scenario = searching(added, 2);
        for cast in [true, false] {
            let what = format!("{added:?} cast={cast}");
            let mut t = scenario.stop();
            let s = t.session;
            let reference = play(&mut t, s, cast);
            assert_eq!(added.times(&reference), 1, "{what}");
            let more = [Way::Determinized(P1, 2), Way::Determinized(P2, 2)];
            for way in WAYS.into_iter().chain(more) {
                let mut t = scenario.stop();
                let before = asked(&t, t.session);
                let s = way.apply(&mut t, &scenario.prior());
                let now = asked(&t, s);
                let hidden = way.viewer() == Some(P2);
                if hidden {
                    assert_eq!(now.0, P1, "{what} {way:?}");
                    let either = [SEARCH, "CR 701.23a"].contains(&now.2.as_str());
                    assert!(either, "{what} {way:?}: {now:?}");
                } else {
                    assert_eq!(now, before, "{what} {way:?}: the question");
                }
                let can_cast = !hidden || !now.3.is_empty();
                let run = play(&mut t, s, cast && can_cast);
                assert_eq!(added.times(&run), 1, "{what} {way:?}: {:?}", run.trace);
                assert_eq!(run.trace, reference.trace, "{what} {way:?}");
                if way.edits() {
                    assert_eq!(run.life[1], EDITED_LIFE, "{what} {way:?}");
                }
                if way.viewer().is_none() {
                    assert_same_run(&run, &reference, way, &what);
                }
            }
        }
    }
}

/// REQ-API-004, REQ-CORE-001 (CR 734.1): the property over samples and answers.
#[test]
fn req_api_004_every_sample_of_a_search_goes_on() {
    let scenario = searching(Added::Turn, 2);
    for cast in [true, false] {
        for viewer in [P1, P2] {
            for salt in 0..10 {
                let mut t = scenario.stop();
                let way = Way::Determinized(viewer, salt);
                let s = way.apply(&mut t, &scenario.prior());
                let can_cast = !offered(&t, s).is_empty();
                assert!(
                    can_cast || viewer == P2,
                    "{way:?}: player 1 sees the window"
                );
                let run = play(&mut t, s, cast && can_cast);
                let own = t.session;
                let reference = play(&mut t, own, cast);
                assert_eq!(reference.own_turns(), 2);
                assert_eq!(run.own_turns(), 2, "{way:?} cast={cast}");
                assert_eq!(run.trace, reference.trace, "{way:?} cast={cast}");
            }
        }
    }
}

/// REQ-API-004, REQ-CORE-001, REQ-API-003 (CR 734.1, 608.2d): the question after the search.
#[test]
fn req_api_004_question_after_a_search() {
    for added in ADDED {
        let scenario = searching(added, 2);
        for cast in [true, false] {
            let what = format!("{added:?} cast={cast}");
            let mut t = scenario.stop();
            let s = t.session;
            let reference = play(&mut t, s, cast);
            for way in WAYS {
                let mut t = scenario.stop_later(cast);
                let before = asked(&t, t.session);
                let s = way.apply(&mut t, &scenario.prior());
                assert_eq!(asked(&t, s), before, "{what} {way:?}: the question");
                let run = play(&mut t, s, false);
                assert_eq!(added.times(&run), 1, "{what} {way:?}: {:?}", run.trace);
                if way.viewer() == Some(P2) {
                    // The card found by the search is hidden, but nothing else can differ.
                    assert_eq!(run.trace, reference.trace, "{what} {way:?}");
                } else {
                    assert_same_run(&run, &reference, way, &what);
                }
            }
        }
    }
}

/// REQ-API-004 (CR 734.1): neither a fork for player 2 nor its error names a card of the
/// searched library that the prior leaves out.
#[test]
fn req_api_004_a_fork_during_a_search_reveals_no_card() {
    let scenario = searching(Added::Turn, 2);
    let t = scenario.stop();
    let hidden = offered(&t, t.session);
    assert!(!hidden.is_empty() && !hidden.contains(&String::new()));
    for salt in 0..6 {
        let mut t = scenario.stop();
        let s = t.salted_fork(Some(P2), &[(COSTLY, 60)], salt);
        let zones = &omniscient(&t, s)["zones"];
        let own = ["hands", "libraries"].map(|z| zones[z]["PLAYER_1"].to_string());
        let text = format!("{own:?}{:?}", question(&t, s));
        for id in &hidden {
            assert!(!text.contains(id.as_str()), "salt {salt} names {id}");
        }
        assert_eq!(play(&mut t, s, false).own_turns(), 2, "salt {salt}");
    }
}

/// REQ-API-004, REQ-CORE-001 (CR 702.85b, 734.1, 800.4a): a player who is not asked concedes.
#[test]
fn req_core_001_a_concession_at_a_window_keeps_the_resolution() {
    for scenario in [cascading(false, 3), searching(Added::Turn, 3)] {
        for cast in [true, false] {
            for leaver in [P2, PlayerId::new(3)] {
                let what = format!("{} cast={cast} {leaver:?}", scenario.window);
                let mut t = scenario.stop();
                let s = t.session;
                let before = asked(&t, s);
                let r = t.engine.concede(s, leaver).expect("a concession");
                assert!(r.game_over.is_none(), "{what}: two players are left");
                assert_eq!(asked(&t, s), before, "{what}: the question");
                let run = play(&mut t, s, cast);
                assert_eq!(run.own_turns(), 2, "{what}: {:?}", run.trace);
                let gone = format!("PLAYER_{}", leaver.get());
                assert!(run.trace.iter().all(|m| m.active != gone), "{what}");
            }
        }
    }
}

/// REQ-CORE-001, REQ-API-003 (CR 702.85b, 734.1): a match edited at a window replays.
#[test]
fn req_core_001_a_match_edited_at_a_window_replays() {
    for scenario in [cascading(false, 2), searching(Added::Turn, 2)] {
        for (cast, sba) in [(true, true), (true, false), (false, true), (false, false)] {
            let what = format!("{} cast={cast} sba={sba}", scenario.window);
            let cards = scenario.definitions();
            let mut t = scenario.stop();
            let s = t.session;
            edit(&mut t, s, sba).expect("the edit");
            assert_same_match(&replayed(&t, &cards, None), &t, &what);
            assert_eq!(play(&mut t, s, cast).own_turns(), 2, "{what}");
            assert_same_match(&replayed(&t, &cards, None), &t, &what);
        }
    }
}
