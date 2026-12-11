// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for mandatory-loop detection (REQ-LOOP-001 items 2 and 5; CR 104.4b, 733.4,
//! 104.1): a toy engine cycling a host component draws once a hash repeats with no choice in
//! between; a pre-loop prefix shifts the indices; a re-stamping loop is still a loop; a long
//! finite chain is never drawn. Black-box: written from the work-item brief only.

#[path = "spec_loops_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::layers::StampReason;
use fineprint_core::loops::{LoopDetector, LoopDraw, LoopVerdict};
use support::*;

/// Runs the toy loop and checks Continue for the pre-loop prefix and the first `n` cycle
/// states, then the draw at the repeat.
fn check_toy_loop(n: u64, prefix: u64) {
    let game = base_state();
    let mut d = LoopDetector::default();
    for p in 0..prefix {
        assert_eq!(
            obs(&mut d, &game, &toy(1_000 + p)),
            LoopVerdict::Continue,
            "prefix {p}"
        );
    }
    for i in 0..n {
        assert_eq!(
            obs(&mut d, &game, &toy(i)),
            LoopVerdict::Continue,
            "n={n} iteration {i}"
        );
    }
    assert_eq!(d.steps(), prefix + n);
    assert_eq!(d.visited_len() as u64, prefix + n);
    let expected = LoopVerdict::MandatoryLoop(LoopDraw {
        hash: lh(&game, &toy(0)),
        first_seen_step: prefix,
        repeated_at_step: prefix + n,
    });
    // CR 104.4b, CR 733.4: the repeat is a draw verdict, never a panic or an Err.
    assert_eq!(
        obs(&mut d, &game, &toy(0)),
        expected,
        "n={n} prefix={prefix}"
    );
    // Nothing is recorded by the repeat; observing it again reports the same draw.
    assert_eq!(d.steps(), prefix + n);
    assert_eq!(d.visited_len() as u64, prefix + n);
    assert_eq!(obs(&mut d, &game, &toy(0)), expected);
}

/// REQ-LOOP-001 item 2; CR 104.4b, CR 733.4: cycles of length 1, 2 and 7 from the start of the
/// window draw at `first_seen_step == 0`, `repeated_at_step == N`.
#[test]
fn toy_mandatory_loop_draws_req_loop_001() {
    for n in [1, 2, 7] {
        check_toy_loop(n, 0);
    }
}

/// REQ-LOOP-001 item 2; CR 104.4b, CR 733.4: after 4 distinct pre-loop states the draw reports
/// `first_seen_step == 4`, `repeated_at_step == 4 + N`.
#[test]
fn toy_mandatory_loop_after_prefix_req_loop_001() {
    for n in [1, 2, 7] {
        check_toy_loop(n, 4);
    }
}

/// REQ-LOOP-001 item 2; CR 733.4: a repeat of a state in the middle of the cycle reports the
/// index where that state was first recorded.
#[test]
fn repeat_reports_first_index_of_that_hash_req_loop_001() {
    let game = base_state();
    let mut d = LoopDetector::default();
    for i in 0..5 {
        assert_eq!(obs(&mut d, &game, &toy(i)), LoopVerdict::Continue);
    }
    assert_eq!(
        obs(&mut d, &game, &toy(3)),
        LoopVerdict::MandatoryLoop(LoopDraw {
            hash: lh(&game, &toy(3)),
            first_seen_step: 3,
            repeated_at_step: 5,
        })
    );
}

/// REQ-LOOP-001 items 1 and 2; CR 104.4b, CR 733.4: a cycle in which every iteration re-stamps
/// two objects in the same relative order and issues fresh ids (monotonic bookkeeping keeps
/// advancing) is still detected as a loop, because the bookkeeping is excluded from the hash.
#[test]
fn restamping_loop_is_still_a_loop_req_loop_001() {
    let a = ObjectId::new(21);
    let b = ObjectId::new(22);
    let mut game = base_state();
    game.stamp_object(a, StampReason::EntersZone).unwrap();
    game.stamp_object(b, StampReason::EntersZone).unwrap();
    let first_state_hash = game.state_hash();
    let first_loop_hash = lh(&game, &toy(0));
    let mut d = LoopDetector::default();
    let n = 3_u64;
    let mut verdicts = Vec::new();
    for i in 0..=n {
        if i > 0 {
            // One iteration of the loop: an effect re-stamps both objects (A then B again),
            // fresh ids are issued, and the toy counter advances around its cycle.
            game.issue_effect_id().unwrap();
            game.issue_object_id().unwrap();
            game.stamp_object(a, StampReason::Attached).unwrap();
            game.stamp_object(b, StampReason::Attached).unwrap();
        }
        verdicts.push(obs(&mut d, &game, &toy(i % n)));
    }
    assert_ne!(
        game.state_hash(),
        first_state_hash,
        "the full state really advanced"
    );
    assert_eq!(
        verdicts,
        vec![
            LoopVerdict::Continue,
            LoopVerdict::Continue,
            LoopVerdict::Continue,
            LoopVerdict::MandatoryLoop(LoopDraw {
                hash: first_loop_hash,
                first_seen_step: 0,
                repeated_at_step: n,
            }),
        ]
    );
}

/// REQ-LOOP-001 item 1: a cycle whose iterations swap the relative timestamp order is NOT a
/// repeat of the earlier order (relative order is rules-relevant).
#[test]
fn swapping_relative_order_is_progress_req_loop_001() {
    let a = ObjectId::new(31);
    let b = ObjectId::new(32);
    let mut game = base_state();
    game.stamp_object(a, StampReason::EntersZone).unwrap();
    game.stamp_object(b, StampReason::EntersZone).unwrap();
    let mut d = LoopDetector::default();
    let c = toy(0);
    assert_eq!(obs(&mut d, &game, &c), LoopVerdict::Continue);
    // Re-stamp A only: now B before A.
    game.stamp_object(a, StampReason::EntersZone).unwrap();
    assert_eq!(obs(&mut d, &game, &c), LoopVerdict::Continue);
    // Re-stamp B only: A before B again, a repeat of step 0.
    game.stamp_object(b, StampReason::EntersZone).unwrap();
    match obs(&mut d, &game, &c) {
        LoopVerdict::MandatoryLoop(draw) => {
            assert_eq!(draw.first_seen_step, 0);
            assert_eq!(draw.repeated_at_step, 2);
        }
        other => panic!("expected the A-before-B order to repeat, got {other:?}"),
    }
}

/// REQ-LOOP-001 items 2 and 5 (SRS 12.1 item 5: long finite chains must be allowed to
/// finish): 2,000 distinct choice-free steps under the default budget are all Continue.
#[test]
fn long_finite_chain_is_not_drawn_req_loop_001() {
    let game = base_state();
    let mut d = LoopDetector::default();
    for i in 0..2_000_u64 {
        assert_eq!(
            obs(&mut d, &game, &toy(i)),
            LoopVerdict::Continue,
            "step {i}"
        );
    }
    assert_eq!(d.steps(), 2_000);
    assert_eq!(d.visited_len(), 2_000);
}

/// REQ-LOOP-001 items 2 and 5: a 20,000-step finite chain is all Continue (no draw, no fault).
#[test]
fn longer_finite_chain_is_not_drawn_req_loop_001() {
    let seq = run_long_chain(20_000);
    let (last, verdicts) = seq.split_last().unwrap();
    assert!(verdicts.iter().all(|v| v == "continue"), "{verdicts:?}");
    assert_eq!(last, "20000:20000");
}

/// REQ-LOOP-001 item 2: `reset` empties the window, so a former repeat is a new first visit.
#[test]
fn reset_clears_the_window_req_loop_001() {
    let game = base_state();
    let mut d = LoopDetector::default();
    for i in 0..3 {
        obs(&mut d, &game, &toy(i));
    }
    d.reset();
    assert_eq!(d.steps(), 0);
    assert_eq!(d.visited_len(), 0);
    assert_eq!(obs(&mut d, &game, &toy(0)), LoopVerdict::Continue);
    assert_eq!(
        obs(&mut d, &game, &toy(0)),
        LoopVerdict::MandatoryLoop(LoopDraw {
            hash: lh(&game, &toy(0)),
            first_seen_step: 0,
            repeated_at_step: 1,
        })
    );
}

/// REQ-LOOP-001 item 2: the toy driver's verdict sequence matches the stated shape (used by
/// the determinism repetition in `spec_loops_budget.rs`).
#[test]
fn toy_driver_shape_req_loop_001() {
    let seq = run_toy_loop(2, 4);
    assert_eq!(seq.len(), 7);
    assert!(seq[..6].iter().all(|v| v == "continue"));
    assert!(
        seq[6].starts_with("draw:") && seq[6].ends_with(":4:6"),
        "{}",
        seq[6]
    );
}
