// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of the loop detector: mandatory-loop draws (CR 104.4b, CR 733.4), choices that
//! cannot break a loop (CR 733.5, CR 733.6) and the `K_max` step budget (REQ-LOOP-001 items 2,
//! 3 and 5; REQ-CORE-006). Synthetic states only: the host component `pos` stands for the
//! position of the engine in a choice-free chain.

use fineprint_base::encode::encode_to_vec;
use fineprint_base::hash::Digest;

use super::*;
use crate::state::GameState;

/// A two-player game with seed 3 and 20 life.
fn game() -> GameState {
    GameState::new(3, 2, 20).unwrap()
}

/// The host components of chain position `n`.
fn at(n: u64) -> LoopComponents {
    let mut c = LoopComponents::new();
    c.insert("pos".to_owned(), encode_to_vec(&n));
    c
}

/// Observes position `n` of `g`.
fn obs(d: &mut LoopDetector, g: &GameState, n: u64) -> LoopVerdict {
    d.observe(g, &at(n)).unwrap()
}

/// The full hash of position `n`.
fn hash_at(g: &GameState, n: u64) -> Digest {
    rules_relevant_hash(g, &at(n)).unwrap()
}

/// A detector with budget `k`.
fn with_budget(k: u64) -> LoopDetector {
    LoopDetector::new(LoopConfig::new(k).unwrap())
}

fn answer(g: &GameState, n: u64, relation: AnswerRelation) -> ChoiceAnswer {
    ChoiceAnswer {
        resulting_hash: hash_at(g, n),
        relation,
    }
}

/// A detector that has observed positions 0, 1, 2 (a three-step window).
fn three_step_window(g: &GameState) -> LoopDetector {
    let mut d = LoopDetector::default();
    for n in 0..3 {
        assert_eq!(obs(&mut d, g, n), LoopVerdict::Continue);
    }
    d
}

/// REQ-LOOP-001 item 2, CR 104.4b, CR 733.4: the first repeat in the window is a mandatory
/// loop with the exact indices; the window is left unchanged (cycle of length 3).
#[test]
fn req_loop_001_draw_on_first_repeat_cycle_of_three() {
    let g = game();
    let mut d = three_step_window(&g);
    let v = obs(&mut d, &g, 0);
    assert_eq!(
        v,
        LoopVerdict::MandatoryLoop(LoopDraw {
            hash: hash_at(&g, 0),
            first_seen_step: 0,
            repeated_at_step: 3,
        })
    );
    assert_eq!(d.steps(), 3);
    assert_eq!(d.visited_len(), 3);
    // Repeating again gives the same verdict: nothing was recorded.
    assert_eq!(obs(&mut d, &g, 0), v);
    // A repeat of a later position names its own first index.
    let LoopVerdict::MandatoryLoop(draw) = obs(&mut d, &g, 2) else {
        panic!("expected a mandatory loop");
    };
    assert_eq!((draw.first_seen_step, draw.repeated_at_step), (2, 3));
    assert_eq!(draw.repeated_at_step - draw.first_seen_step, 1);
}

/// REQ-LOOP-001 item 2, CR 104.4b, CR 733.4: the same state twice is a cycle of length 1.
#[test]
fn req_loop_001_draw_on_cycle_of_one() {
    let g = game();
    let mut d = LoopDetector::default();
    assert_eq!(obs(&mut d, &g, 5), LoopVerdict::Continue);
    assert_eq!(
        obs(&mut d, &g, 5),
        LoopVerdict::MandatoryLoop(LoopDraw {
            hash: hash_at(&g, 5),
            first_seen_step: 0,
            repeated_at_step: 1,
        })
    );
}

/// REQ-LOOP-001 item 2, CR 104.4b: a repeat of the game part alone (no host components) is
/// detected too, and a changed game value is a new state.
#[test]
fn req_loop_001_draw_on_game_state_repeat() {
    let mut g = game();
    let empty = LoopComponents::new();
    let mut d = LoopDetector::default();
    assert_eq!(d.observe(&g, &empty).unwrap(), LoopVerdict::Continue);
    g.player_mut(fineprint_base::ids::PlayerId::new(1))
        .unwrap()
        .set_life(19);
    assert_eq!(d.observe(&g, &empty).unwrap(), LoopVerdict::Continue);
    g.player_mut(fineprint_base::ids::PlayerId::new(1))
        .unwrap()
        .set_life(20);
    // Monotonic bookkeeping moved on, the rules-relevant state did not.
    g.issue_timestamp().unwrap();
    assert!(matches!(
        d.observe(&g, &empty).unwrap(),
        LoopVerdict::MandatoryLoop(LoopDraw {
            first_seen_step: 0,
            repeated_at_step: 2,
            ..
        })
    ));
}

/// REQ-LOOP-001 items 2 and 5: a long finite chain of 2,000 distinct states with the default
/// `K_max` is never drawn and never faults.
#[test]
fn req_loop_001_long_finite_chain_runs_to_completion() {
    let g = game();
    let mut d = LoopDetector::default();
    assert_eq!(d.config().k_max(), DEFAULT_K_MAX);
    for n in 0..2_000 {
        assert_eq!(obs(&mut d, &g, n), LoopVerdict::Continue, "step {n}");
    }
    assert_eq!(d.steps(), 2_000);
    assert_eq!(d.visited_len(), 2_000);
}

/// REQ-LOOP-001 item 5: a zero budget is refused; the default is 10^6.
#[test]
fn req_loop_001_budget_configuration() {
    assert_eq!(LoopConfig::new(0), Err(LoopError::ZeroBudget));
    assert_eq!(LoopConfig::new(1).unwrap().k_max(), 1);
    assert_eq!(LoopConfig::default().k_max(), 1_000_000);
    assert_eq!(DEFAULT_K_MAX, 1_000_000);
    assert_eq!(LoopDetector::default().config(), LoopConfig::default());
    assert_eq!(STEP_BUDGET_EXCEEDED, "STEP_BUDGET_EXCEEDED");
}

/// REQ-LOOP-001 item 5: the limits of a run of checks are part of the configuration; a limit of 0
/// is refused, and the other values stay.
#[test]
fn req_loop_001_run_limit_configuration() {
    let run = |c: LoopConfig| (c.k_max(), c.run_checks(), c.run_creating_checks());
    assert_eq!(run(LoopConfig::default()), (1_000_000, 10_000, 500));
    assert_eq!(run(LoopConfig::new(5).unwrap()), (5, 10_000, 500));
    let config = LoopConfig::new(5).unwrap();
    let changed = config.with_run_limits(3, 7).unwrap();
    assert_eq!(run(changed), (5, 3, 7));
    assert_eq!(run(LoopDetector::new(changed).config()), (5, 3, 7));
    for (checks, creating) in [(0, 1), (1, 0), (0, 0)] {
        let refused = config.with_run_limits(checks, creating);
        assert_eq!(refused, Err(LoopError::ZeroBudget));
    }
    assert!(
        LoopError::ZeroBudget
            .to_string()
            .contains("limits of a run")
    );
}

/// REQ-LOOP-001 item 5, SRS 12.1 item 5: with `K_max` = 5, observes 1 to 5 continue and the
/// 6th distinct one raises the `STEP_BUDGET_EXCEEDED` fault (not a mandatory loop); the window
/// then restarts and the detector keeps working.
#[test]
fn req_loop_001_step_budget_fault_and_window_restart() {
    let g = game();
    let mut d = with_budget(5);
    for n in 0..5 {
        assert_eq!(obs(&mut d, &g, n), LoopVerdict::Continue);
    }
    let v = obs(&mut d, &g, 5);
    let LoopVerdict::StepBudgetExceeded(fault) = v else {
        panic!("expected the step budget fault, got {v:?}");
    };
    assert_eq!(fault.kind, STEP_BUDGET_EXCEEDED);
    assert!(fault.details.contains('5'), "{}", fault.details);
    assert!(fault.details.contains('6'), "{}", fault.details);
    assert_eq!(fault, EngineFault::step_budget_exceeded(5, 6));
    assert_eq!(d.steps(), 0);
    assert_eq!(d.visited_len(), 0);
    // The window restarted: an earlier state is new again.
    assert_eq!(obs(&mut d, &g, 0), LoopVerdict::Continue);
    assert_eq!(d.steps(), 1);
    // And a repeat in the new window still draws.
    assert!(matches!(obs(&mut d, &g, 0), LoopVerdict::MandatoryLoop(_)));
}

/// REQ-LOOP-001 items 2 and 5: a repeat is judged before the budget.
#[test]
fn req_loop_001_repeat_is_judged_before_the_budget() {
    let g = game();
    let mut d = with_budget(2);
    assert_eq!(obs(&mut d, &g, 0), LoopVerdict::Continue);
    assert_eq!(obs(&mut d, &g, 1), LoopVerdict::Continue);
    assert!(matches!(obs(&mut d, &g, 1), LoopVerdict::MandatoryLoop(_)));
    assert_eq!(d.steps(), 2);
    let mut one = with_budget(1);
    assert_eq!(obs(&mut one, &g, 0), LoopVerdict::Continue);
    assert!(matches!(
        obs(&mut one, &g, 0),
        LoopVerdict::MandatoryLoop(_)
    ));
    assert!(matches!(
        obs(&mut one, &g, 1),
        LoopVerdict::StepBudgetExceeded(_)
    ));
}

/// REQ-LOOP-001 item 2: `hash_of` records nothing; `reset` clears the window.
#[test]
fn req_loop_001_hash_of_records_nothing_and_reset_clears() {
    let g = game();
    let mut d = three_step_window(&g);
    assert_eq!(d.hash_of(&g, &at(9)).unwrap(), hash_at(&g, 9));
    assert_eq!(d.steps(), 3);
    d.reset();
    assert_eq!((d.steps(), d.visited_len()), (0, 0));
    assert_eq!(obs(&mut d, &g, 0), LoopVerdict::Continue);
}

/// REQ-LOOP-001 item 3, SRS 12.1 item 3: every answer the loop calls for leads back into the
/// window, so the choice is mandatory, the window is kept and the loop then draws.
#[test]
fn req_loop_001_choice_with_all_answers_in_window_is_mandatory() {
    let g = game();
    let mut d = three_step_window(&g);
    let answers = [
        answer(&g, 0, AnswerRelation::CalledForByLoop),
        answer(&g, 1, AnswerRelation::CalledForByLoop),
    ];
    assert_eq!(d.judge_choice(&answers), ChoiceClass::Mandatory);
    assert_eq!(d.choice_answered(&answers, 1), Ok(ChoiceClass::Mandatory));
    assert_eq!((d.steps(), d.visited_len()), (3, 3));
    assert!(matches!(obs(&mut d, &g, 1), LoopVerdict::MandatoryLoop(_)));
}

/// REQ-LOOP-001 item 3: an answer the loop calls for that leads outside the window makes the
/// choice optional; answering it clears the window.
#[test]
fn req_loop_001_choice_with_an_escape_is_optional() {
    let g = game();
    let mut d = three_step_window(&g);
    let answers = [
        answer(&g, 0, AnswerRelation::CalledForByLoop),
        answer(&g, 7, AnswerRelation::CalledForByLoop),
    ];
    assert_eq!(d.judge_choice(&answers), ChoiceClass::Optional);
    // Even taking the looping answer clears the window: a choice was available.
    assert_eq!(d.choice_answered(&answers, 0), Ok(ChoiceClass::Optional));
    assert_eq!((d.steps(), d.visited_len()), (0, 0));
    assert_eq!(obs(&mut d, &g, 0), LoopVerdict::Continue);
}

/// REQ-LOOP-001 item 3, CR 733.5: an unrelated action that would end the loop does not make
/// the choice optional; when it is not taken the loop still draws.
#[test]
fn req_loop_001_unrelated_action_does_not_break_the_loop() {
    let g = game();
    let mut d = three_step_window(&g);
    let answers = [
        answer(&g, 0, AnswerRelation::CalledForByLoop),
        answer(&g, 50, AnswerRelation::Unrelated),
    ];
    assert_eq!(d.judge_choice(&answers), ChoiceClass::Mandatory);
    assert_eq!(d.choice_answered(&answers, 0), Ok(ChoiceClass::Mandatory));
    assert!(matches!(obs(&mut d, &g, 0), LoopVerdict::MandatoryLoop(_)));
}

/// REQ-LOOP-001 item 3, CR 733.5: a player may still take the unrelated action; then the
/// window is cleared and no draw follows.
#[test]
fn req_loop_001_unrelated_action_taken_clears_the_window() {
    let g = game();
    let mut d = three_step_window(&g);
    let answers = [
        answer(&g, 0, AnswerRelation::CalledForByLoop),
        answer(&g, 50, AnswerRelation::Unrelated),
    ];
    assert_eq!(d.choice_answered(&answers, 1), Ok(ChoiceClass::Optional));
    assert_eq!((d.steps(), d.visited_len()), (0, 0));
    assert_eq!(obs(&mut d, &g, 50), LoopVerdict::Continue);
    assert_eq!(obs(&mut d, &g, 0), LoopVerdict::Continue);
}

/// REQ-LOOP-001 item 3, CR 733.6: "[A] unless [B]" with [B] declined continues as though [A]
/// were mandatory, and the loop draws.
#[test]
fn req_loop_001_unless_declined_is_mandatory() {
    let g = game();
    let mut d = three_step_window(&g);
    let answers = [
        answer(&g, 1, AnswerRelation::CalledForByLoop),
        answer(&g, 60, AnswerRelation::UnlessAlternative),
    ];
    assert_eq!(d.judge_choice(&answers), ChoiceClass::Mandatory);
    assert_eq!(d.choice_answered(&answers, 0), Ok(ChoiceClass::Mandatory));
    assert!(matches!(
        obs(&mut d, &g, 1),
        LoopVerdict::MandatoryLoop(LoopDraw {
            first_seen_step: 1,
            repeated_at_step: 3,
            ..
        })
    ));
}

/// REQ-LOOP-001 item 3, CR 733.6: a player who chooses [B] breaks the loop: the window is
/// cleared.
#[test]
fn req_loop_001_unless_chosen_clears_the_window() {
    let g = game();
    let mut d = three_step_window(&g);
    let answers = [
        answer(&g, 1, AnswerRelation::CalledForByLoop),
        answer(&g, 60, AnswerRelation::UnlessAlternative),
    ];
    assert_eq!(d.choice_answered(&answers, 1), Ok(ChoiceClass::Optional));
    assert_eq!((d.steps(), d.visited_len()), (0, 0));
}

/// REQ-LOOP-001 item 3, CR 733.6 (docs/DECISIONS.md): a [B] that cannot be performed is not
/// offered, so only the loop's own answer remains and the choice is mandatory.
#[test]
fn req_loop_001_unperformable_unless_is_omitted_and_mandatory() {
    let g = game();
    let mut d = three_step_window(&g);
    let answers = [answer(&g, 2, AnswerRelation::CalledForByLoop)];
    assert_eq!(d.judge_choice(&answers), ChoiceClass::Mandatory);
    assert_eq!(d.choice_answered(&answers, 0), Ok(ChoiceClass::Mandatory));
    assert!(matches!(obs(&mut d, &g, 2), LoopVerdict::MandatoryLoop(_)));
}

/// REQ-LOOP-001 item 3: a choice with no answer the loop calls for (no answers, or only
/// unrelated or "unless" answers) is optional and clears the window when answered.
#[test]
fn req_loop_001_choice_without_loop_answers_is_optional() {
    let g = game();
    let d = three_step_window(&g);
    assert_eq!(d.judge_choice(&[]), ChoiceClass::Optional);
    let only_other = [
        answer(&g, 0, AnswerRelation::Unrelated),
        answer(&g, 1, AnswerRelation::UnlessAlternative),
    ];
    assert_eq!(d.judge_choice(&only_other), ChoiceClass::Optional);
    let mut d2 = d.clone();
    assert_eq!(
        d2.choice_answered(&only_other, 0),
        Ok(ChoiceClass::Optional)
    );
    assert_eq!(d2.visited_len(), 0);
    // Nothing observed yet: no answer can be in the window.
    let empty = LoopDetector::default();
    assert_eq!(
        empty.judge_choice(&[answer(&g, 0, AnswerRelation::CalledForByLoop)]),
        ChoiceClass::Optional
    );
}

/// REQ-LOOP-001 item 3, R12: an out-of-range chosen index is an error and changes nothing.
#[test]
fn req_loop_001_chosen_out_of_range_is_an_error() {
    let g = game();
    let mut d = three_step_window(&g);
    let answers = [answer(&g, 7, AnswerRelation::CalledForByLoop)];
    assert_eq!(
        d.choice_answered(&answers, 1),
        Err(LoopError::ChosenOutOfRange { chosen: 1, len: 1 })
    );
    assert_eq!(
        d.choice_answered(&[], 0),
        Err(LoopError::ChosenOutOfRange { chosen: 0, len: 0 })
    );
    assert_eq!((d.steps(), d.visited_len()), (3, 3));
}

/// REQ-LOOP-001: errors display a message and are `std::error::Error`.
#[test]
fn req_loop_001_errors_display() {
    let errors = [
        LoopError::ZeroBudget,
        LoopError::InvalidComponentName("a/b".to_owned()),
        LoopError::ChosenOutOfRange { chosen: 4, len: 2 },
    ];
    let texts: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert!(texts[0].contains("K_max"));
    assert!(texts[1].contains("a/b"));
    assert!(texts[2].contains('4') && texts[2].contains('2'));
    let boxed: Box<dyn std::error::Error> = Box::new(LoopError::ZeroBudget);
    assert!(!boxed.to_string().is_empty());
}

/// REQ-CORE-006, REQ-LOOP-001 item 2: the same observation sequence gives identical verdicts
/// across 10 runs.
#[test]
fn req_core_006_identical_verdicts_across_runs() {
    let run = || {
        let g = game();
        let mut d = with_budget(4);
        [0, 1, 2, 1, 3, 4, 5, 0]
            .iter()
            .map(|&n| obs(&mut d, &g, n))
            .collect::<Vec<_>>()
    };
    let first = run();
    assert!(matches!(first[3], LoopVerdict::MandatoryLoop(_)));
    assert!(matches!(first[5], LoopVerdict::StepBudgetExceeded(_)));
    for _ in 0..9 {
        assert_eq!(run(), first);
    }
}
