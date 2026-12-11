// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the K_max step budget (REQ-LOOP-001 item 5) and determinism of the loop
//! module (REQ-CORE-001, REQ-CORE-006, R3). The budget fault has no CR citation and is NOT a
//! game result (CR 104.1 lists the ways a game ends; a fault is none of them). Black-box:
//! written from the work-item brief only.

#[path = "spec_loops_support.rs"]
mod support;

use fineprint_core::loops::{
    DEFAULT_K_MAX, EngineFault, LoopConfig, LoopDetector, LoopDraw, LoopError, LoopVerdict,
    STEP_BUDGET_EXCEEDED,
};
use support::*;

/// REQ-LOOP-001 item 5: the budget configuration.
#[test]
fn budget_configuration_req_loop_001() {
    assert_eq!(LoopConfig::new(0), Err(LoopError::ZeroBudget));
    assert_eq!(DEFAULT_K_MAX, 1_000_000);
    assert_eq!(LoopConfig::default().k_max(), 1_000_000);
    assert_eq!(LoopConfig::new(5).unwrap().k_max(), 5);
    assert_eq!(LoopConfig::new(u64::MAX).unwrap().k_max(), u64::MAX);
    assert_eq!(STEP_BUDGET_EXCEEDED, "STEP_BUDGET_EXCEEDED");
    let cfg = LoopConfig::new(9).unwrap();
    assert_eq!(LoopDetector::new(cfg).config(), cfg);
    assert_eq!(LoopDetector::default().config(), LoopConfig::default());
    let d = LoopDetector::default();
    assert_eq!(d.steps(), 0);
    assert_eq!(d.visited_len(), 0);
}

fn expect_fault(v: LoopVerdict, k: u64, reached: u64) -> EngineFault {
    match v {
        LoopVerdict::StepBudgetExceeded(f) => {
            assert_eq!(f.kind, STEP_BUDGET_EXCEEDED);
            assert_eq!(f.kind, "STEP_BUDGET_EXCEEDED");
            assert!(f.details.contains(&k.to_string()), "{:?}", f.details);
            assert!(f.details.contains(&reached.to_string()), "{:?}", f.details);
            f
        }
        other => panic!("expected StepBudgetExceeded, got {other:?}"),
    }
}

/// REQ-LOOP-001 item 5 (SRS 12.1 item 5): with k_max = 5 and distinct states, observes 1-5
/// continue and observe 6 raises STEP_BUDGET_EXCEEDED, which is not a game result; the
/// window is then cleared and the detector keeps working.
#[test]
fn budget_fault_after_k_max_steps_req_loop_001() {
    let game = base_state();
    let mut d = detector(5);
    for i in 0..5 {
        assert_eq!(obs(&mut d, &game, &toy(i)), LoopVerdict::Continue, "{i}");
    }
    assert_eq!(d.steps(), 5);
    let v = obs(&mut d, &game, &toy(5));
    assert!(
        !matches!(v, LoopVerdict::MandatoryLoop(_)),
        "the budget is not a draw"
    );
    expect_fault(v, 5, 6);
    assert_eq!(d.steps(), 0);
    assert_eq!(d.visited_len(), 0);
    // A state seen in the old window is new in the fresh window ...
    assert_eq!(obs(&mut d, &game, &toy(0)), LoopVerdict::Continue);
    // ... and so is the state that triggered the fault.
    assert_eq!(obs(&mut d, &game, &toy(5)), LoopVerdict::Continue);
    // A repeat inside the new window is detected with new-window indices.
    assert_eq!(
        obs(&mut d, &game, &toy(0)),
        LoopVerdict::MandatoryLoop(LoopDraw {
            hash: lh(&game, &toy(0)),
            first_seen_step: 0,
            repeated_at_step: 2,
        })
    );
}

/// REQ-LOOP-001 item 5: the fault recurs every k_max + 1 distinct steps; the details carry
/// the decimal budget and step count for other budgets too.
#[test]
fn budget_fault_recurs_and_details_name_the_numbers_req_loop_001() {
    let game = base_state();
    let mut d = detector(37);
    let mut v = 0_u64;
    for round in 0..3 {
        for _ in 0..37 {
            assert_eq!(
                obs(&mut d, &game, &toy(v)),
                LoopVerdict::Continue,
                "{round}"
            );
            v += 1;
        }
        expect_fault(obs(&mut d, &game, &toy(v)), 37, 38);
        v += 1;
        assert_eq!(d.steps(), 0);
    }
    let mut d1 = detector(1);
    assert_eq!(obs(&mut d1, &game, &toy(0)), LoopVerdict::Continue);
    expect_fault(obs(&mut d1, &game, &toy(1)), 1, 2);
}

/// REQ-LOOP-001 items 2 and 5: a repeat on the would-be 6th observe is a MandatoryLoop, not
/// the fault (the repeat is judged before the budget; CR 104.4b, CR 733.4).
#[test]
fn repeat_is_judged_before_budget_req_loop_001() {
    let game = base_state();
    let mut d = detector(5);
    for i in 0..5 {
        assert_eq!(obs(&mut d, &game, &toy(i)), LoopVerdict::Continue);
    }
    assert_eq!(
        obs(&mut d, &game, &toy(2)),
        LoopVerdict::MandatoryLoop(LoopDraw {
            hash: lh(&game, &toy(2)),
            first_seen_step: 2,
            repeated_at_step: 5,
        })
    );
    assert_eq!(d.steps(), 5);
    assert_eq!(d.visited_len(), 5);
}

/// REQ-LOOP-001 item 5, REQ-CORE-006: two detectors fed the same sequence give identical
/// verdicts, faults included.
#[test]
fn two_detectors_agree_req_loop_001_req_core_006() {
    let game = base_state();
    let mut a = detector(4);
    let mut b = detector(4);
    let mut rng = Lcg::new(5);
    for _ in 0..300 {
        let c = toy(rng.below(9));
        assert_eq!(obs(&mut a, &game, &c), obs(&mut b, &game, &c));
        assert_eq!(a.steps(), b.steps());
        assert_eq!(a.visited_len(), b.visited_len());
    }
}

/// REQ-CORE-001, REQ-CORE-006, R3: running the hash walk (requirement 4), the toy loops
/// (requirement 5), the long chain (requirement 6), the budget (requirement 7) and the choice
/// shapes (requirement 8) ten times in one process yields identical digest and verdict
/// sequences (hex strings). No wall clock, no OS randomness, no hash-ordered containers.
#[test]
fn ten_runs_are_identical_req_core_001_req_core_006_req_loop_001() {
    let run = || {
        let mut all: Vec<String> = Vec::new();
        all.extend(run_incremental_walk(11, 520));
        for n in [1, 2, 7] {
            all.extend(run_toy_loop(n, 0));
            all.extend(run_toy_loop(n, 4));
        }
        all.extend(run_long_chain(2_000));
        all.extend(run_budget(5));
        all.extend(run_choices());
        all
    };
    let first = run();
    assert!(first.len() > 500);
    for i in 1..10 {
        assert_eq!(run(), first, "run {i} differs");
    }
}
