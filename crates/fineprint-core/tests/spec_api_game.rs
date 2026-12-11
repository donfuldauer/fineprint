// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests: a complete two-player game between scripted players through the public engine
//! API alone (REQ-API-001, REQ-API-002). Black-box: written from the FP-077 brief only.
//!
//! The scripted players keep every hand and pass priority every time; the tiny format (hand 3,
//! deck 6) makes the game end when a player must draw from an empty library. Every call goes
//! through `&mut dyn IRulesEngine`, which also proves the trait is object-safe.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_core::api::IRulesEngine;
use fineprint_core::choice::ChoicePayload;
use support::*;

/// REQ-API-001, REQ-API-002: the trait is object-safe and the whole game runs through it.
#[test]
fn scripted_game_runs_to_a_finish_through_the_trait_object() {
    let mut boxed = new_engine();
    let e: &mut dyn IRulesEngine = boxed.as_mut();
    let ps = players(e, cfg, 7);
    let s = start(e, cfg(), 7);
    assert!(
        pending(e, s).is_some(),
        "create_match stops at a pending choice"
    );
    let rs = run_to_end(e, s);
    assert!(rs.len() < STEP_BOUND);
    assert_scripted_finish(&rs, ps);
    assert_finished(e, s, ps);
}

/// REQ-API-002: create_match runs the game start and stops at the first decision, a mulligan
/// decision in a fresh game.
#[test]
fn first_pending_choice_is_a_mulligan_decision() {
    let mut e = new_engine();
    let s = start(e.as_mut(), cfg(), 3);
    let req = pending(e.as_ref(), s).expect("pending");
    match &req.payload {
        ChoicePayload::MulliganDecision {
            hand,
            mulligans_taken,
            ..
        } => {
            assert_eq!(
                hand.len(),
                HAND_SIZE as usize,
                "opening hand of the format's size"
            );
            assert_eq!(*mulligans_taken, 0);
        }
        other => panic!("expected a mulligan decision, got {other:?}"),
    }
}

/// REQ-API-001: running the same game twice (fresh engines) gives identical step results and
/// identical final bytes.
#[test]
fn same_seed_same_history_across_engines() {
    let run = || {
        let mut e = new_engine();
        let s = start(e.as_mut(), cfg(), 11);
        let rs = run_to_end(e.as_mut(), s);
        (fps(&rs), bytes(e.as_ref(), s))
    };
    let (a, ab) = run();
    let (b, bb) = run();
    assert_eq!(a, b, "identical event sequences");
    assert_eq!(ab, bb, "identical final bytes");
}

/// REQ-API-001: two sessions of one engine with the same config and seed evolve identically,
/// interleaved.
#[test]
fn same_seed_same_history_within_one_engine_interleaved() {
    let mut e = new_engine();
    let a = start(e.as_mut(), cfg(), 5);
    let b = start(e.as_mut(), cfg(), 5);
    assert_ne!(a, b, "distinct session ids");
    for _ in 0..STEP_BOUND {
        assert_eq!(bytes(e.as_ref(), a), bytes(e.as_ref(), b));
        let ra = step(e.as_mut(), a);
        let rb = step(e.as_mut(), b);
        assert_eq!(fp(&ra), fp(&rb));
        if ra.game_over.is_some() {
            assert_eq!(bytes(e.as_ref(), a), bytes(e.as_ref(), b));
            return;
        }
    }
    panic!("did not finish");
}

/// REQ-API-002: different seeds change the shuffles: across a set of literal seeds the opening
/// hands (and the whole histories) are not all identical.
#[test]
fn different_seeds_give_different_histories() {
    let mut e = new_engine();
    let mut openings = Vec::new();
    let mut histories = Vec::new();
    for seed in 0..12u64 {
        let s = start(e.as_mut(), cfg(), seed);
        let req = pending(e.as_ref(), s).expect("pending");
        openings.push(format!("{:?}|{:?}", req.chooser, req.payload));
        histories.push(fps(&run_to_end(e.as_mut(), s)));
    }
    openings.sort();
    openings.dedup();
    assert!(openings.len() > 1, "opening hands differ between seeds");
    histories.sort();
    histories.dedup();
    assert!(histories.len() > 1, "event streams differ between seeds");
}

/// REQ-API-001, REQ-API-002: property loop over 30 literal seeds: every scripted game
/// terminates with one winner and one loser (the player who decked), nothing pending, every
/// further call refused, and a repeat run of the same seed is identical.
#[test]
fn property_scripted_games_over_literal_seeds() {
    let mut e = new_engine();
    for seed in [
        0u64,
        1,
        2,
        3,
        4,
        5,
        6,
        8,
        13,
        21,
        34,
        55,
        89,
        144,
        233,
        377,
        610,
        987,
        1_597,
        2_584,
        4_181,
        6_765,
        10_946,
        0xDEAD_BEEF,
        0x0123_4567_89AB_CDEF,
        u64::MAX,
        u64::MAX - 1,
        1 << 32,
        1 << 63,
        42,
    ] {
        let ps = players(e.as_mut(), cfg, seed);
        let s = start(e.as_mut(), cfg(), seed);
        let rs = run_to_end(e.as_mut(), s);
        assert_scripted_finish(&rs, ps);
        assert_finished(e.as_mut(), s, ps);
        let again = start(e.as_mut(), cfg(), seed);
        let rs2 = run_to_end(e.as_mut(), again);
        assert_eq!(fps(&rs), fps(&rs2), "seed {seed}: repeat run identical");
        assert_eq!(bytes(e.as_ref(), s), bytes(e.as_ref(), again));
    }
}

/// REQ-API-002: each StepResult reports the next pending choice for exactly one of the two
/// players, and the chooser of a non-final step is a match player.
#[test]
fn pending_choices_belong_to_match_players() {
    let mut e = new_engine();
    let ps = players(e.as_mut(), cfg, 9);
    let s = start(e.as_mut(), cfg(), 9);
    for r in run_to_end(e.as_mut(), s) {
        if let Some(p) = &r.pending {
            assert!(ps.contains(&p.chooser));
            assert!(r.game_over.is_none());
        }
    }
}
