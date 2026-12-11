// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests: `concede` and `submit_timeout` of the public engine API (REQ-API-002).
//! Black-box: written from the FP-077 brief only.
//!
//! Concede is legal at any time (CR 104.3a, SRS 13.2); in a two-player game the other player
//! wins. A timeout applies the format's `TimeoutPolicy`; the engine never reads a clock, so the
//! tests only compare call sequences.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ApiError, IRulesEngine, MatchConfig, MatchSessionId};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_core::format::TimeoutPolicy;
use support::*;

/// The points of the game the tests visit.
#[derive(Clone, Copy, Debug)]
enum Point {
    /// Right after create_match, before any answer.
    Start,
    /// After the first mulligan answer.
    MidMulligan,
    /// At the first priority decision, after a few passes.
    MidTurn,
}

const POINTS: [Point; 3] = [Point::Start, Point::MidMulligan, Point::MidTurn];

fn reach(e: &mut dyn IRulesEngine, s: MatchSessionId, p: Point) {
    match p {
        Point::Start => {}
        Point::MidMulligan => {
            let r = step(e, s);
            assert!(r.game_over.is_none());
        }
        Point::MidTurn => {
            run_until(e, s, |r| {
                matches!(r.payload, ChoicePayload::PriorityAction { .. })
            });
            let _ = run_steps(e, s, 3);
            assert!(pending(e, s).is_some());
        }
    }
}

fn setup(
    policy: TimeoutPolicy,
    seed: u64,
    p: Point,
) -> (Box<dyn IRulesEngine>, MatchSessionId, [PlayerId; 2]) {
    let mut e = new_engine();
    let make = move || config(policy);
    let ps = players(e.as_mut(), make, seed);
    let s = start(e.as_mut(), make(), seed);
    reach(e.as_mut(), s, p);
    (e, s, ps)
}

/// REQ-API-002 (CR 104.3a): either player concedes at any point, whether or not that player
/// has the pending choice; the other player wins with reason Concede and the game is over.
#[test]
fn concede_by_either_player_at_every_point() {
    for point in POINTS {
        for seat in 0..2 {
            for seed in [1u64, 2] {
                let (mut e, s, ps) = setup(TimeoutPolicy::AutoPass, seed, point);
                let who = ps[seat];
                let r = e.concede(s, who).expect("concede is legal at any time");
                assert_over(&r, other(ps, who), who, "Concede");
                assert_finished(e.as_mut(), s, ps);
            }
        }
    }
}

/// REQ-API-002 (CR 104.3a): the player WITHOUT the pending choice may concede while the other
/// must answer; and so may the chooser.
#[test]
fn concede_by_chooser_and_by_non_chooser() {
    for point in POINTS {
        for chooser_concedes in [true, false] {
            let (mut e, s, ps) = setup(TimeoutPolicy::AutoPassThenDefaultChoice, 3, point);
            let req = pending(e.as_ref(), s).expect("pending");
            let who = if chooser_concedes {
                req.chooser
            } else {
                other(ps, req.chooser)
            };
            let r = e.concede(s, who).expect("concede");
            assert_over(&r, other(ps, who), who, "Concede");
            assert!(matches!(e.get_pending_choice(s), Ok(None)));
        }
    }
}

/// REQ-API-002: a second concede (by either player) and every call after game over give
/// `GameOver`; an unknown session or player gives `UnknownSession` / `UnknownPlayer`.
#[test]
fn concede_errors() {
    let (mut e, s, ps) = setup(TimeoutPolicy::AutoPass, 4, Point::Start);
    assert!(matches!(
        e.concede(unknown_session(), ps[0]),
        Err(ApiError::UnknownSession)
    ));
    let before = bytes(e.as_ref(), s);
    assert!(matches!(
        e.concede(s, stranger(ps)),
        Err(ApiError::UnknownPlayer)
    ));
    assert_eq!(bytes(e.as_ref(), s), before);
    e.concede(s, ps[1]).expect("first concede");
    assert!(matches!(e.concede(s, ps[1]), Err(ApiError::GameOver)));
    assert!(matches!(e.concede(s, ps[0]), Err(ApiError::GameOver)));
    assert_finished(e.as_mut(), s, ps);
}

/// REQ-API-002: concede after a natural game over gives `GameOver`.
#[test]
fn concede_after_natural_game_over() {
    let (mut e, s, ps) = setup(TimeoutPolicy::AutoPass, 5, Point::Start);
    let rs = run_to_end(e.as_mut(), s);
    assert_scripted_finish(&rs, ps);
    assert!(matches!(e.concede(s, ps[0]), Err(ApiError::GameOver)));
    assert!(matches!(e.concede(s, ps[1]), Err(ApiError::GameOver)));
}

/// Drives until `target` has the pending choice and the choice is (or is not) a priority
/// decision.
fn until_chooser(
    e: &mut dyn IRulesEngine,
    s: MatchSessionId,
    target: PlayerId,
    priority: bool,
) -> PendingChoiceRequest {
    run_until(e, s, |r| {
        r.chooser == target && matches!(r.payload, ChoicePayload::PriorityAction { .. }) == priority
    })
}

/// Twin sessions (same config and seed) brought to the same point.
fn twins(
    policy: TimeoutPolicy,
    seed: u64,
) -> (
    Box<dyn IRulesEngine>,
    MatchSessionId,
    MatchSessionId,
    [PlayerId; 2],
) {
    let mut e = new_engine();
    let make = move || -> MatchConfig { config(policy) };
    let ps = players(e.as_mut(), make, seed);
    let a = start(e.as_mut(), make(), seed);
    let b = start(e.as_mut(), make(), seed);
    (e, a, b, ps)
}

/// Asserts `submit_timeout` on `a` equals submitting `answer` on twin `b`.
fn timeout_equals(
    e: &mut dyn IRulesEngine,
    a: MatchSessionId,
    b: MatchSessionId,
    req: &PendingChoiceRequest,
    answer: ChoiceResponse,
) {
    assert_eq!(bytes(e, a), bytes(e, b));
    let rt = e.submit_timeout(a, req.chooser).expect("timeout accepted");
    let rb = respond(e, b, req.chooser, req.request_id, answer).expect("answer accepted");
    assert_eq!(fp(&rt), fp(&rb));
    assert_eq!(bytes(e, a), bytes(e, b));
}

/// REQ-API-002: under AUTO_PASS and AUTO_PASS_THEN_DEFAULT_CHOICE, a timed-out priority
/// decision passes priority, and any other timed-out decision takes the request's default
/// answer; checked for both players, against a twin session answering explicitly.
#[test]
fn auto_pass_policies_pass_or_take_the_default() {
    for policy in [
        TimeoutPolicy::AutoPass,
        TimeoutPolicy::AutoPassThenDefaultChoice,
    ] {
        for seed in [6u64, 7] {
            for seat in 0..2 {
                // Non-priority (mulligan) decision of this seat.
                let (mut e, a, b, ps) = twins(policy, seed);
                let target = ps[seat];
                let req = until_chooser(e.as_mut(), a, target, false);
                let rb = until_chooser(e.as_mut(), b, target, false);
                assert_eq!(req, rb);
                assert!(req.validate(&req.default_on_timeout).is_ok());
                let def = req.default_on_timeout.clone();
                timeout_equals(e.as_mut(), a, b, &req, def);

                // Priority decision of this seat.
                let (mut e, a, b, _) = twins(policy, seed);
                let req = until_chooser(e.as_mut(), a, target, true);
                let _ = until_chooser(e.as_mut(), b, target, true);
                timeout_equals(e.as_mut(), a, b, &req, ChoiceResponse::PassPriority);
            }
        }
    }
}

/// REQ-API-002: a whole game where every decision is a timeout under an auto-pass policy ends
/// exactly like the scripted keep-and-pass game when the default keeps the hand.
#[test]
fn timeouts_alone_drive_a_game_to_its_end() {
    for policy in [
        TimeoutPolicy::AutoPass,
        TimeoutPolicy::AutoPassThenDefaultChoice,
    ] {
        let mut e = new_engine();
        let make = move || config(policy);
        let ps = players(e.as_mut(), make, 8);
        let s = start(e.as_mut(), make(), 8);
        let mut done = false;
        for _ in 0..STEP_BOUND {
            let req = pending(e.as_ref(), s).expect("pending");
            let r = e.submit_timeout(s, req.chooser).expect("timeout");
            assert_eq!(r.pending, pending(e.as_ref(), s));
            if let Some(g) = &r.game_over {
                assert_eq!(g.winners.len(), 1);
                assert_eq!(g.losers.len(), 1);
                assert!(ps.contains(&g.winners[0]) && ps.contains(&g.losers[0]));
                done = true;
                break;
            }
        }
        assert!(done, "{policy:?}: game finished by timeouts alone");
        assert_finished(e.as_mut(), s, ps);
    }
}

/// REQ-API-002: under GAME_LOSS the timed-out player loses and the other wins with reason
/// Timeout, for both seats, at every point, and for both priority and non-priority decisions.
#[test]
fn game_loss_policy() {
    for seat in 0..2 {
        for point in POINTS {
            let (mut e, s, ps) = setup(TimeoutPolicy::GameLoss, 9, point);
            let target = ps[seat];
            let req = run_until(e.as_mut(), s, |r| r.chooser == target);
            let r = e.submit_timeout(s, req.chooser).expect("timeout");
            assert_over(&r, other(ps, target), target, "Timeout");
            assert_finished(e.as_mut(), s, ps);
        }
        for priority in [false, true] {
            let (mut e, s, ps) = setup(TimeoutPolicy::GameLoss, 10, Point::Start);
            let target = ps[seat];
            let req = until_chooser(e.as_mut(), s, target, priority);
            let r = e.submit_timeout(s, req.chooser).expect("timeout");
            assert_over(&r, other(ps, target), target, "Timeout");
        }
    }
}

/// REQ-API-002: a timeout for a player who has no pending choice gives `NoPendingChoice` and
/// changes nothing, under every policy; unknown session / player and game over are refused.
#[test]
fn timeout_errors() {
    for policy in [
        TimeoutPolicy::AutoPass,
        TimeoutPolicy::AutoPassThenDefaultChoice,
        TimeoutPolicy::GameLoss,
    ] {
        for point in POINTS {
            let (mut e, s, ps) = setup(policy, 11, point);
            let req = pending(e.as_ref(), s).expect("pending");
            let idle = other(ps, req.chooser);
            let before = bytes(e.as_ref(), s);
            let r = e.submit_timeout(s, idle);
            assert!(
                matches!(r, Err(ApiError::NoPendingChoice)),
                "{policy:?} {point:?}: {r:?}"
            );
            assert_eq!(bytes(e.as_ref(), s), before);
            assert!(matches!(
                e.submit_timeout(unknown_session(), req.chooser),
                Err(ApiError::UnknownSession)
            ));
            assert!(matches!(
                e.submit_timeout(s, stranger(ps)),
                Err(ApiError::UnknownPlayer)
            ));
            assert_eq!(bytes(e.as_ref(), s), before);
            e.concede(s, idle).expect("concede");
            assert!(matches!(
                e.submit_timeout(s, req.chooser),
                Err(ApiError::GameOver)
            ));
            assert!(matches!(e.submit_timeout(s, idle), Err(ApiError::GameOver)));
        }
    }
}

/// REQ-API-001: the same call sequence of timeouts gives the same results (no clock).
#[test]
fn timeouts_are_deterministic() {
    for policy in [
        TimeoutPolicy::AutoPass,
        TimeoutPolicy::AutoPassThenDefaultChoice,
        TimeoutPolicy::GameLoss,
    ] {
        let run = || {
            let mut e = new_engine();
            let s = start(e.as_mut(), config(policy), 12);
            let mut out = Vec::new();
            for _ in 0..40 {
                let Some(req) = pending(e.as_ref(), s) else {
                    break;
                };
                let r = e.submit_timeout(s, req.chooser).expect("timeout");
                out.push(fp(&r));
            }
            (out, bytes(e.as_ref(), s))
        };
        assert_eq!(run(), run(), "{policy:?}");
    }
}
