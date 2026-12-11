// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for choices that cannot break a loop (REQ-LOOP-001 item 3; CR 733.5, CR 733.6,
//! CR 104.4b "Loops that contain an optional action don't result in a draw"). Black-box:
//! written from the work-item brief only.

#[path = "spec_loops_support.rs"]
mod support;

use fineprint_base::hash::Digest;
use fineprint_core::loops::{
    AnswerRelation, ChoiceAnswer, ChoiceClass, LoopDetector, LoopDraw, LoopError, LoopVerdict,
};
use fineprint_core::state::GameState;
use support::*;

/// A window holding h0, h1, h2 (toy states 0, 1, 2), plus the hashes and an unvisited hash.
struct Fixture {
    game: GameState,
    d: LoopDetector,
    h: [Digest; 3],
    unvisited: Digest,
}

fn fixture() -> Fixture {
    let game = base_state();
    let mut d = LoopDetector::default();
    for i in 0..3 {
        assert_eq!(obs(&mut d, &game, &toy(i)), LoopVerdict::Continue);
    }
    let h = [lh(&game, &toy(0)), lh(&game, &toy(1)), lh(&game, &toy(2))];
    let unvisited = lh(&game, &toy(99));
    Fixture {
        game,
        d,
        h,
        unvisited,
    }
}

fn draw_at_3(f: &Fixture) -> LoopVerdict {
    LoopVerdict::MandatoryLoop(LoopDraw {
        hash: f.h[0],
        first_seen_step: 0,
        repeated_at_step: 3,
    })
}

/// The loop continues to toy state 0: a repeat of h0.
fn continue_loop(f: &mut Fixture) -> LoopVerdict {
    obs(&mut f.d, &f.game, &toy(0))
}

fn assert_window(f: &Fixture, steps: u64) {
    assert_eq!(f.d.steps(), steps);
    assert_eq!(f.d.visited_len() as u64, steps);
}

/// REQ-LOOP-001 item 3 (a): every called-for answer leads back into the visited window, so the
/// choice is mandatory, the window is kept, and the loop still draws (CR 104.4b, CR 733.4).
#[test]
fn all_called_for_answers_visited_is_mandatory_req_loop_001() {
    let mut f = fixture();
    let answers = [called(f.h[1]), called(f.h[2])];
    assert_eq!(f.d.judge_choice(&answers), ChoiceClass::Mandatory);
    assert_eq!(f.d.choice_answered(&answers, 1), Ok(ChoiceClass::Mandatory));
    assert_window(&f, 3);
    assert_eq!(continue_loop(&mut f), draw_at_3(&f));
}

/// REQ-LOOP-001 item 3 (b); CR 104.4b "Loops that contain an optional action don't result in a
/// draw": a called-for answer that leaves the window makes the choice optional; answering it
/// clears the window, and the cycle needs a full new window before drawing.
#[test]
fn unvisited_called_for_answer_is_optional_req_loop_001() {
    let mut f = fixture();
    let answers = [called(f.h[1]), called(f.unvisited)];
    assert_eq!(f.d.judge_choice(&answers), ChoiceClass::Optional);
    // Even the answer that stays in the loop clears the window: the choice was optional.
    assert_eq!(f.d.choice_answered(&answers, 0), Ok(ChoiceClass::Optional));
    assert_window(&f, 0);
    for i in 0..3 {
        assert_eq!(
            obs(&mut f.d, &f.game, &toy(i)),
            LoopVerdict::Continue,
            "{i}"
        );
    }
    assert_eq!(continue_loop(&mut f), draw_at_3(&f));

    let mut g = fixture();
    assert_eq!(g.d.choice_answered(&answers, 1), Ok(ChoiceClass::Optional));
    assert_window(&g, 0);
    assert_eq!(continue_loop(&mut g), LoopVerdict::Continue);
}

/// REQ-LOOP-001 item 3 (c); CR 733.5 ("No player can be forced to perform an action that would
/// end a loop other than actions called for by objects involved in the loop."): an unrelated
/// way out is ignored when judging, so the choice is mandatory and taking the loop's answer
/// keeps the window; actually taking the unrelated action clears it.
#[test]
fn unrelated_answer_does_not_break_the_loop_req_loop_001() {
    let mut f = fixture();
    let answers = [called(f.h[1]), unrelated(f.unvisited)];
    assert_eq!(f.d.judge_choice(&answers), ChoiceClass::Mandatory);
    assert_eq!(f.d.choice_answered(&answers, 0), Ok(ChoiceClass::Mandatory));
    assert_window(&f, 3);
    assert_eq!(continue_loop(&mut f), draw_at_3(&f));

    let mut g = fixture();
    assert_eq!(g.d.judge_choice(&answers), ChoiceClass::Mandatory);
    assert_eq!(g.d.choice_answered(&answers, 1), Ok(ChoiceClass::Optional));
    assert_window(&g, 0);
    assert_eq!(continue_loop(&mut g), LoopVerdict::Continue);

    // Order of the answers does not matter.
    let swapped = [unrelated(f.unvisited), called(f.h[2])];
    assert_eq!(f.d.judge_choice(&swapped), ChoiceClass::Mandatory);
}

/// REQ-LOOP-001 item 3 (d); CR 733.6 ("no player can be forced to perform [B] to break the loop.
/// If no player chooses to perform [B], the loop will continue as though [A] were mandatory."):
/// declining B keeps the loop mandatory and it draws; choosing B clears the window; a B that
/// cannot be performed is omitted and the choice is mandatory.
#[test]
fn unless_alternative_does_not_break_the_loop_req_loop_001() {
    let mut f = fixture();
    let answers = [called(f.h[1]), unless_b(f.unvisited)];
    assert_eq!(f.d.judge_choice(&answers), ChoiceClass::Mandatory);
    assert_eq!(f.d.choice_answered(&answers, 0), Ok(ChoiceClass::Mandatory));
    assert_window(&f, 3);
    assert_eq!(continue_loop(&mut f), draw_at_3(&f));

    let mut g = fixture();
    assert_eq!(g.d.choice_answered(&answers, 1), Ok(ChoiceClass::Optional));
    assert_window(&g, 0);
    assert_eq!(continue_loop(&mut g), LoopVerdict::Continue);

    let mut h = fixture();
    let only_a = [called(h.h[1])];
    assert_eq!(h.d.judge_choice(&only_a), ChoiceClass::Mandatory);
    assert_eq!(h.d.choice_answered(&only_a, 0), Ok(ChoiceClass::Mandatory));
    assert_window(&h, 3);
    assert_eq!(continue_loop(&mut h), draw_at_3(&h));
}

/// REQ-LOOP-001 item 3 (e): no called-for answer at all means the choice is optional.
#[test]
fn no_called_for_answer_is_optional_req_loop_001() {
    let f = fixture();
    assert_eq!(f.d.judge_choice(&[]), ChoiceClass::Optional);
    let others = [unrelated(f.h[1]), unless_b(f.h[2])];
    assert_eq!(f.d.judge_choice(&others), ChoiceClass::Optional);
    assert_eq!(
        f.d.judge_choice(&[unrelated(f.h[0])]),
        ChoiceClass::Optional
    );
    assert_eq!(f.d.judge_choice(&[unless_b(f.h[0])]), ChoiceClass::Optional);

    let mut g = fixture();
    assert_eq!(g.d.choice_answered(&others, 0), Ok(ChoiceClass::Optional));
    assert_window(&g, 0);
    let mut h = fixture();
    assert_eq!(h.d.choice_answered(&others, 1), Ok(ChoiceClass::Optional));
    assert_window(&h, 0);
}

/// REQ-LOOP-001 item 3 (f), R12: `chosen` out of range is an error and changes nothing.
#[test]
fn chosen_out_of_range_is_an_error_req_loop_001() {
    let mut f = fixture();
    let answers = [called(f.h[1]), called(f.unvisited)];
    assert_eq!(
        f.d.choice_answered(&answers, 2),
        Err(LoopError::ChosenOutOfRange { chosen: 2, len: 2 })
    );
    assert_eq!(
        f.d.choice_answered(&answers, 99),
        Err(LoopError::ChosenOutOfRange { chosen: 99, len: 2 })
    );
    assert_eq!(
        f.d.choice_answered(&[], 0),
        Err(LoopError::ChosenOutOfRange { chosen: 0, len: 0 })
    );
    assert_eq!(
        f.d.choice_answered(&answers, usize::MAX),
        Err(LoopError::ChosenOutOfRange {
            chosen: usize::MAX,
            len: 2
        })
    );
    assert_window(&f, 3);
    assert_eq!(continue_loop(&mut f), draw_at_3(&f));
}

/// REQ-LOOP-001 item 3 (g): `judge_choice` is pure.
#[test]
fn judge_choice_is_pure_req_loop_001() {
    let mut f = fixture();
    for answers in [
        vec![called(f.h[1]), called(f.h[2])],
        vec![called(f.h[1]), called(f.unvisited)],
        vec![],
    ] {
        let first = f.d.judge_choice(&answers);
        let second = f.d.judge_choice(&answers);
        assert_eq!(first, second);
        assert_window(&f, 3);
    }
    assert_eq!(continue_loop(&mut f), draw_at_3(&f));
}

/// The brief's rule for `judge_choice`, as a model.
fn model_judge(visited: &[Digest], answers: &[ChoiceAnswer]) -> ChoiceClass {
    let called: Vec<&ChoiceAnswer> = answers
        .iter()
        .filter(|a| a.relation == AnswerRelation::CalledForByLoop)
        .collect();
    if !called.is_empty() && called.iter().all(|a| visited.contains(&a.resulting_hash)) {
        ChoiceClass::Mandatory
    } else {
        ChoiceClass::Optional
    }
}

/// REQ-LOOP-001 item 3; CR 733.5, CR 733.6: property test over seeded random answer sets and
/// windows: `judge_choice` matches the stated rule, and `choice_answered` keeps the window
/// exactly when the choice is mandatory and the chosen answer is called for by the loop.
#[test]
fn choice_rules_property_req_loop_001() {
    let game = base_state();
    let pool: Vec<Digest> = (0..8).map(|i| lh(&game, &toy(i))).collect();
    let mut rng = Lcg::new(733);
    for case in 0..1_500 {
        let window = rng.below(6);
        let mut d = LoopDetector::default();
        for i in 0..window {
            assert_eq!(obs(&mut d, &game, &toy(i)), LoopVerdict::Continue);
        }
        let visited = &pool[..window as usize];
        let len = rng.below(5) as usize;
        let answers: Vec<ChoiceAnswer> = (0..len)
            .map(|_| ChoiceAnswer {
                resulting_hash: pool[rng.below(8) as usize],
                relation: match rng.below(3) {
                    0 => AnswerRelation::CalledForByLoop,
                    1 => AnswerRelation::Unrelated,
                    _ => AnswerRelation::UnlessAlternative,
                },
            })
            .collect();
        let expected = model_judge(visited, &answers);
        assert_eq!(d.judge_choice(&answers), expected, "case {case}");
        assert_eq!(d.steps(), window);
        let chosen = rng.below(len as u64 + 1) as usize;
        let result = d.choice_answered(&answers, chosen);
        if chosen >= len {
            assert_eq!(result, Err(LoopError::ChosenOutOfRange { chosen, len }));
            assert_eq!(d.steps(), window);
            assert_eq!(d.visited_len() as u64, window);
            continue;
        }
        let keep = expected == ChoiceClass::Mandatory
            && answers[chosen].relation == AnswerRelation::CalledForByLoop;
        if keep {
            assert_eq!(result, Ok(ChoiceClass::Mandatory), "case {case}");
            assert_eq!(d.steps(), window);
            assert_eq!(d.visited_len() as u64, window);
        } else {
            assert_eq!(result, Ok(ChoiceClass::Optional), "case {case}");
            assert_eq!(d.steps(), 0);
            assert_eq!(d.visited_len(), 0);
        }
    }
}

/// REQ-LOOP-001 item 3: the choice driver used by the determinism repetition produces the
/// expected classes.
#[test]
fn choice_driver_shape_req_loop_001() {
    let seq = run_choices();
    // 8 shapes x 4 entries.
    assert_eq!(seq.len(), 32);
    let classes: Vec<(&str, &str)> = seq
        .chunks(4)
        .map(|c| (c[0].as_str(), c[1].as_str()))
        .collect();
    assert_eq!(
        classes,
        vec![
            ("Mandatory", "Ok(Mandatory)"),
            ("Optional", "Ok(Optional)"),
            ("Mandatory", "Ok(Mandatory)"),
            ("Mandatory", "Ok(Optional)"),
            ("Mandatory", "Ok(Mandatory)"),
            ("Mandatory", "Ok(Optional)"),
            ("Mandatory", "Ok(Mandatory)"),
            ("Optional", "Ok(Optional)"),
        ]
    );
}
