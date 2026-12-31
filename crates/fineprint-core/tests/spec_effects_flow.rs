// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the control-flow family of `fineprint_core::effects`
//! (`execute_flow_instruction`; REQ-DSL-010, REQ-DSL-011, REQ-EVENT-001, REQ-CORE-006),
//! written from the #63 FP-061 brief only: requirements 10-19 (IF, FOR_EACH, REPEAT,
//! REPEAT_WHILE, MAY, UNLESS, CHOOSE_MODE, VOTE, REMEMBER). Nested instructions run through the
//! host's `execute_nested`, which the spec host routes to the real entry points, so their
//! events go through the real replacement bus. The property tests are in
//! `spec_effects_flow_property.rs`. No `.pzl` scenarios (docs/DECISIONS.md, "#63 FP-061
//! tester - No .pzl scenarios").

mod spec_effects_flow_support;

use fineprint_base::ids::{ObjectId, PlayerId};
use spec_effects_flow_support::*;

fn obj_it(o: ObjectId) -> Option<Vec<Referent>> {
    Some(vec![Referent::Object(o)])
}

fn player_it(p: PlayerId) -> Option<Vec<Referent>> {
    Some(vec![Referent::Player(p)])
}

fn tap_it(var: &str) -> Instruction {
    Instruction::TapOrUntap {
        objects: sel(var),
        action: TapAction::Tap,
    }
}

// ---------------------------------------------------------------------------------------------
// IF (requirement 10)
// ---------------------------------------------------------------------------------------------

/// Requirement 10 (REQ-DSL-010; CR 608.2c): a true condition runs `then` in order through
/// `execute_nested`; a false one runs `else`; a false one without `else` runs nothing.
#[test]
fn if1_then_else_and_order_req_dsl_010_cr_608_2c() {
    let i = if_(truth(), vec![gain(1), gain(2)], Some(vec![gain(9)]));
    let r = frun(CHost::new(), &ctx(P1), &i).ok();
    assert_eq!(gained(&r.nested()), vec![Some(1), Some(2)]);
    assert_eq!(r.life_changes(), vec![(P1, 1), (P1, 2)]);

    let i = if_(
        falsity(),
        vec![gain(1), gain(2)],
        Some(vec![gain(9), gain(8)]),
    );
    let r = frun(CHost::new(), &ctx(P1), &i).ok();
    assert_eq!(gained(&r.nested()), vec![Some(9), Some(8)]);
    assert_eq!(r.life_changes(), vec![(P1, 9), (P1, 8)]);

    let i = if_(falsity(), vec![gain(1)], None);
    let r = frun(CHost::new(), &ctx(P1), &i).ok();
    assert!(r.nested().is_empty());
    r.assert_nothing_done();
}

/// Requirement 10 (REQ-DSL-010; CR 608.2c, CR 608.2h): the condition is evaluated once, before
/// the branch runs, even when the branch changes what it reads.
#[test]
fn if2_condition_evaluated_once_req_dsl_010_cr_608_2h() {
    let i = if_(
        compare(Cmp::Ge, my_life(), lit(20)),
        vec![gain(1), gain(1)],
        Some(vec![gain(7)]),
    );
    let r = frun(CHost::new(), &ctx(P1), &i).ok();
    let calls = r.calls();
    let first_nested = calls
        .iter()
        .position(|c| matches!(c, CCall::Nested(..)))
        .expect("the branch ran");
    let reads_before = calls[..first_nested]
        .iter()
        .filter(|c| matches!(c, CCall::StatRead(_)))
        .count();
    assert_eq!(reads_before, 1, "one evaluation before the branch");
    assert_eq!(r.stat_reads(), 1, "never re-evaluated");
    assert_eq!(gained(&r.nested()), vec![Some(1), Some(1)]);
}

/// Requirement 10 (REQ-DSL-010; DECISIONS "IF predicate subject = controller"): the controller
/// is the predicate's subject: "SAME_AS ACTIVE_PLAYER" holds for an active controller only.
#[test]
fn if3_controller_is_the_subject_req_dsl_010_cr_608_2c() {
    let cond = PredicateAST::SameAs {
        reference: ReferenceAST::ActivePlayer,
    };
    let i = if_(cond, vec![gain(1)], Some(vec![gain(2)]));
    let r = frun(CHost::new(), &ctx(P1), &i).ok();
    assert_eq!(gained(&r.nested()), vec![Some(1)]);
    let r = frun(CHost::new(), &ctx(P2), &i).ok();
    assert_eq!(gained(&r.nested()), vec![Some(2)]);
}

/// Requirement 19 (REQ-DSL-010): a failing nested instruction propagates unchanged; a nested
/// question (`Interrupt::Pending`) propagates and the run resumes identically.
#[test]
fn if4_nested_failure_and_pending_propagate_req_dsl_010_req_core_006() {
    let r = frun(CHost::new(), &ctx(P1), &if_(truth(), vec![native()], None));
    assert!(r.out.is_err(), "{:?}", r.out);

    let c = bind(ctx(P1), "p", rp(&[P2]));
    let i = if_(truth(), vec![may(psel("p"), vec![gain(4)])], None);
    let r = creplay_check(CHost::new(), Entry::Flow, &c, &i, &[yes()]);
    assert_eq!(r.requests[0].chooser, P2);
    assert_eq!(r.life_changes(), vec![(P1, 4)]);
}

// ---------------------------------------------------------------------------------------------
// FOR_EACH (requirement 11)
// ---------------------------------------------------------------------------------------------

/// Requirement 11 (REQ-DSL-010; CR 608.2h): FOR_EACH over objects visits them in ascending
/// ObjectId whatever the selector order, binding `$it` (default) to each, and a nested
/// instruction reading `$it` sees that object.
#[test]
fn fe1_objects_ascending_default_it_req_dsl_010_cr_608_2h() {
    let mut h = CHost::new();
    let o1 = h.creature(P1);
    let o2 = h.creature(P2);
    let o3 = h.creature(P1);
    let c = bind(ctx(P1), "x", ro(&[o3, o1, o2]));
    let i = for_each(EventSubject::Object(sel("x")), None, vec![tap_it("$it")]);
    let r = frun(h, &c, &i).ok();
    let n = r.nested();
    assert_eq!(n.len(), 3);
    assert_eq!(bound(&n, "$it"), vec![obj_it(o1), obj_it(o2), obj_it(o3)]);
    let taps: Vec<GameEvent> = r.events();
    assert_eq!(
        taps,
        vec![
            GameEvent::Tap { object: o1 },
            GameEvent::Tap { object: o2 },
            GameEvent::Tap { object: o3 }
        ]
    );
}

/// Requirement 11 (REQ-DSL-010): an explicit `bind` names the variable; an earlier value of
/// that key in the context is replaced for the body.
#[test]
fn fe2_explicit_bind_and_replacement_of_earlier_value_req_dsl_010() {
    let mut h = CHost::new();
    let o1 = h.creature(P1);
    let o2 = h.creature(P1);
    let old = h.creature(P2);
    let c = bind(bind(ctx(P1), "x", ro(&[o2, o1])), "$c", ro(&[old]));
    let i = for_each(
        EventSubject::Object(sel("x")),
        Some("$c"),
        vec![tap_it("$c")],
    );
    let r = frun(h, &c, &i).ok();
    let n = r.nested();
    assert_eq!(bound(&n, "$c"), vec![obj_it(o1), obj_it(o2)]);
    assert!(!r.events().contains(&GameEvent::Tap { object: old }));

    let mut h = CHost::new();
    let o1 = h.creature(P1);
    let other = h.creature(P2);
    let c = bind(bind(ctx(P1), "x", ro(&[o1])), "$it", ro(&[other]));
    let r = frun(
        h,
        &c,
        &for_each(EventSubject::Object(sel("x")), None, vec![tap_it("$it")]),
    )
    .ok();
    assert_eq!(bound(&r.nested(), "$it"), vec![obj_it(o1)]);
    assert_eq!(r.events(), vec![GameEvent::Tap { object: o1 }]);
}

/// Requirement 11 (REQ-DSL-010; CR 608.2e APNAP order): FOR_EACH over a player group visits
/// the players in APNAP order, starting with a non-first active player.
#[test]
fn fe3_players_in_apnap_order_req_dsl_010_cr_608_2e() {
    let h = CHost::three(P2);
    let i = for_each(
        EventSubject::Players(PlayerGroup::AllPlayers),
        None,
        vec![gain_for(psel("$it"), 1)],
    );
    let r = frun(h, &ctx(P1), &i).ok();
    assert_eq!(
        bound(&r.nested(), "$it"),
        vec![player_it(P2), player_it(P3), player_it(P1)]
    );
    assert_eq!(r.life_changes(), vec![(P2, 1), (P3, 1), (P1, 1)]);

    let h = CHost::three(P3);
    let r = frun(h, &ctx(P1), &i).ok();
    assert_eq!(
        bound(&r.nested(), "$it"),
        vec![player_it(P3), player_it(P1), player_it(P2)]
    );
}

/// Requirement 11 (REQ-DSL-010; CR 101.3, CR 400.7, CR 608.2h): the elements are fixed once;
/// an object that is no longer in its zone when its turn comes is skipped.
#[test]
fn fe4_object_gone_before_its_turn_is_skipped_req_dsl_010_cr_101_3_cr_608_2h() {
    let mut h = CHost::new();
    let o1 = h.creature(P1);
    let o2 = h.creature(P1);
    let o3 = h.creature(P2);
    let c = bind(ctx(P1), "x", ro(&[o1, o2, o3]));
    // The first iteration destroys every element.
    let body = vec![Instruction::Destroy {
        objects: sel("x"),
        no_regeneration: None,
    }];
    // CR 404.3: only P1 has two simultaneous arrivals.
    use fineprint_core::choice::{ChoiceType, OrderDestination};
    let answer = ChoiceResponse::SubmitOrdering {
        top: vec![],
        bottom: vec![],
        graveyard: vec![o1, o2],
    };
    let r = frun_with(
        h,
        &c,
        &for_each(EventSubject::Object(sel("x")), None, body),
        &[answer],
    )
    .ok();
    assert_eq!(r.requests.len(), 1);
    let req = &r.requests[0];
    assert_eq!(req.chooser, P1);
    assert_eq!(req.choice_type, ChoiceType::OrderCards);
    assert_eq!(req.reason.cr, "CR 404.3");
    assert_eq!((req.min, req.max), (2, 2));
    assert!(!req.hidden);
    assert_eq!(
        req.payload,
        ChoicePayload::OrderCards {
            cards: vec![o1, o2],
            destinations: vec![OrderDestination::Graveyard],
        }
    );
    let after = &r.after.s;
    assert_eq!(
        after.contents(ZoneId::Graveyard(P1)),
        [o1, o2].map(|o| after.now(o).unwrap())
    );
    assert_eq!(
        after.contents(ZoneId::Graveyard(P2)),
        [after.now(o3).unwrap()]
    );
    let n = r.nested();
    assert_eq!(
        n.len(),
        1,
        "o2 and o3 are gone when their turn comes: {n:?}"
    );
    assert_eq!(bound(&n, "$it"), vec![obj_it(o1)]);
}

/// Requirement 11 (REQ-DSL-010): an empty iterator runs nothing.
#[test]
fn fe5_empty_iterator_runs_nothing_req_dsl_010() {
    let c = bind(ctx(P1), "x", vec![]);
    let r = frun(
        CHost::new(),
        &c,
        &for_each(EventSubject::Object(sel("x")), None, vec![gain(1)]),
    )
    .ok();
    assert!(r.nested().is_empty());
    r.assert_nothing_done();
}

/// Requirement 11 (REQ-DSL-010; CR 608.2c): each element runs the whole body, in order, before
/// the next element.
#[test]
fn fe6_body_in_order_per_element_req_dsl_010_cr_608_2c() {
    let mut h = CHost::new();
    let o1 = h.creature(P1);
    let o2 = h.creature(P1);
    let c = bind(ctx(P1), "x", ro(&[o2, o1]));
    let r = frun(
        h,
        &c,
        &for_each(EventSubject::Object(sel("x")), None, vec![gain(1), gain(2)]),
    )
    .ok();
    let n = r.nested();
    assert_eq!(gained(&n), vec![Some(1), Some(2), Some(1), Some(2)]);
    assert_eq!(
        bound(&n, "$it"),
        vec![obj_it(o1), obj_it(o1), obj_it(o2), obj_it(o2)]
    );
}

// ---------------------------------------------------------------------------------------------
// REPEAT (requirement 12)
// ---------------------------------------------------------------------------------------------

/// Requirement 12 (REQ-DSL-010): REPEAT runs its body `times` times in order; zero or a
/// negative count runs nothing.
#[test]
fn rp1_repeat_counts_req_dsl_010_cr_608_2c() {
    for (n, want) in [(0i64, 0usize), (-2, 0), (1, 1), (5, 5)] {
        let r = frun(
            CHost::new(),
            &ctx(P1),
            &repeat(lit(n), vec![gain(1), gain(2)]),
        )
        .ok();
        assert_eq!(r.nested().len(), want * 2, "REPEAT {n}");
        assert_eq!(r.life_changes().len(), want * 2, "REPEAT {n}");
        if want > 0 {
            assert_eq!(gained(&r.nested())[..2], [Some(1), Some(2)]);
        }
    }
}

/// Requirement 12 (REQ-DSL-010, R3 bounded work): more than 4096 is refused before anything
/// runs with the pinned message; 4096 itself runs.
#[test]
fn rp2_repeat_limit_4096_req_dsl_010() {
    let r = frun(CHost::new(), &ctx(P1), &repeat(lit(4097), vec![gain(1)]));
    let msg = r.work_limit_error();
    assert!(msg.contains("above the limit 4096"), "{msg}");
    assert_eq!(msg, "REPEAT count 4097 is above the limit 4096");
    assert!(r.nested().is_empty());
    r.assert_nothing_done();

    let r = frun(
        CHost::new(),
        &ctx(P1),
        &repeat(lit(i64::MAX), vec![gain(1)]),
    );
    assert!(r.work_limit_error().contains("above the limit 4096"));
    assert!(r.nested().is_empty());

    // gain(0) emits no event, so 4096 runs stay cheap.
    let r = frun(CHost::new(), &ctx(P1), &repeat(lit(4096), vec![gain(0)])).ok();
    assert_eq!(r.nested().len(), 4096);
}

/// Requirement 12 (REQ-DSL-010; CR 608.2h): `times` is evaluated once even when the body
/// changes what it reads.
#[test]
fn rp3_times_evaluated_once_req_dsl_010_cr_608_2h() {
    let times = ValueExpressionAST::Math {
        op: fineprint_dsl::expr::MathOp::Sub,
        lhs: Box::new(my_life()),
        rhs: Box::new(lit(17)),
    };
    let r = frun(CHost::new(), &ctx(P1), &repeat(times, vec![gain(1)])).ok();
    assert_eq!(r.stat_reads(), 1);
    assert_eq!(r.nested().len(), 3);
    assert_eq!(r.after.life(P1), 23);
}

// ---------------------------------------------------------------------------------------------
// REPEAT_WHILE (requirement 13)
// ---------------------------------------------------------------------------------------------

/// The REPEAT_WHILE of the tests: while the controller's life is below `20 + k`, gain 1.
fn counting_loop(k: i64, max_iter: u32) -> Instruction {
    repeat_while(
        compare(Cmp::Lt, my_life(), lit(20 + k)),
        max_iter,
        vec![gain(1)],
    )
}

/// Requirement 13 (REQ-DSL-010; SRS §14.4.5 loop safety): a loop that ends by itself before
/// maxIter is fine; one that ends after exactly maxIter iterations is fine; the condition is
/// re-evaluated before every iteration.
#[test]
fn rw1_stops_by_itself_req_dsl_010() {
    for (k, m) in [(0i64, 1u32), (3, 5), (5, 5), (1, 1)] {
        let r = frun(CHost::new(), &ctx(P1), &counting_loop(k, m)).ok();
        let runs = usize::try_from(k).expect("k >= 0");
        assert_eq!(r.nested().len(), runs, "k {k} maxIter {m}");
        assert_eq!(r.after.life(P1), 20 + k);
        assert_eq!(
            r.stat_reads(),
            runs + 1,
            "checked before every iteration and once more"
        );
    }
}

/// Requirement 13 (REQ-DSL-010; SRS §14.4.5 "Exceeding it raises an EngineFault, never a
/// silent truncation"): a condition still true after maxIter runs is the pinned engine fault;
/// the body ran exactly maxIter times first.
#[test]
fn rw2_exceeding_max_iter_is_an_engine_fault_req_dsl_010() {
    for (k, m) in [(6i64, 5u32), (100, 1), (3, 2)] {
        let r = frun(CHost::new(), &ctx(P1), &counting_loop(k, m));
        assert_eq!(
            r.work_limit_error(),
            format!("engine fault: REPEAT_WHILE exceeded maxIter {m}"),
            "k {k}"
        );
        assert_eq!(r.nested().len(), m as usize, "k {k}");
        assert_eq!(r.life_changes().len(), m as usize, "k {k}");
    }
    // An always-true condition.
    let r = frun(
        CHost::new(),
        &ctx(P1),
        &repeat_while(truth(), 7, vec![gain(0)]),
    );
    assert_eq!(
        r.work_limit_error(),
        "engine fault: REPEAT_WHILE exceeded maxIter 7"
    );
    assert_eq!(r.nested().len(), 7);
}

// ---------------------------------------------------------------------------------------------
// MAY (requirement 14)
// ---------------------------------------------------------------------------------------------

/// Requirement 14 (REQ-DSL-010, REQ-DSL-011; CR 608.2d, CR 603.5): MAY asks a YES_NO of the
/// first player `player` names while applying the effect; yes runs the body, no runs nothing.
#[test]
fn may1_yes_no_asked_of_the_named_player_req_dsl_010_req_dsl_011_cr_608_2d_cr_603_5() {
    let c = bind(ctx(P1), "p", rp(&[P2]));
    let i = may(psel("p"), vec![gain(3), gain(4)]);
    let r = frun_with(CHost::new(), &c, &i, &[yes()]).ok();
    assert_eq!(r.requests.len(), 1);
    let req = &r.requests[0];
    assert_eq!(req.chooser, P2);
    assert!(is_yes_no(req), "{req:?}");
    assert!(req.reason.cr.contains("608.2d"), "{:?}", req.reason);
    assert_eq!(gained(&r.nested()), vec![Some(3), Some(4)]);
    assert_eq!(r.life_changes(), vec![(P1, 3), (P1, 4)]);

    let r = frun_with(CHost::new(), &c, &i, &[no()]).ok();
    assert!(r.nested().is_empty());
    assert!(r.batches().is_empty());
}

/// Requirement 14 (REQ-DSL-010; CR 101.3): a MAY whose `player` names nobody is ignored: no
/// question, nothing runs.
#[test]
fn may2_no_player_is_ignored_req_dsl_010_cr_101_3() {
    let c = bind(ctx(P1), "p", vec![]);
    let r = frun(CHost::new(), &c, &may(psel("p"), vec![gain(1)])).ok();
    assert!(r.requests.is_empty());
    assert!(r.nested().is_empty());
    r.assert_nothing_done();
}

/// Requirement 14, 19 (REQ-DSL-011, REQ-CORE-006): the question suspends the run before any
/// state change; resuming with the answer equals a replay from the base state.
#[test]
fn may3_pending_then_resume_same_result_req_dsl_011_req_core_006_cr_608_2d() {
    let c = bind(ctx(P1), "p", rp(&[P1]));
    let i = may(psel("p"), vec![gain(2)]);
    let r = creplay_check(CHost::new(), Entry::Flow, &c, &i, &[yes()]);
    assert_eq!(r.life_changes(), vec![(P1, 2)]);
    let r = creplay_check(CHost::new(), Entry::Flow, &c, &i, &[no()]);
    assert!(r.life_changes().is_empty());
}

// ---------------------------------------------------------------------------------------------
// UNLESS (requirement 15)
// ---------------------------------------------------------------------------------------------

fn pay_calls(r: &CRun) -> Vec<CCall> {
    r.calls()
        .into_iter()
        .filter(|c| matches!(c, CCall::PayUnless(..)))
        .collect()
}

/// Requirement 15 (REQ-DSL-010; CR 118.12a): `pay_unless_cost(payer, cost, ctx.source)` is
/// asked of the first player `payer` names; paid = the body is skipped; not paid = the body
/// runs, after the payment decision.
#[test]
fn ul1_paid_skips_unpaid_runs_req_dsl_010_cr_118_12a() {
    let cost = vec![pay_life(2)];
    for (knob, runs) in [(PayKnob::Paid, false), (PayKnob::Unpaid, true)] {
        let mut h = CHost::new();
        let src = h.artifact(P1);
        h.pay = knob;
        let c = bind(sctx(P1, src), "p", rp(&[P2]));
        let r = frun(h, &c, &unless(psel("p"), cost.clone(), vec![gain(5)])).ok();
        assert_eq!(
            pay_calls(&r),
            vec![CCall::PayUnless(P2, cost.clone(), Some(src))],
            "{knob:?}"
        );
        if runs {
            assert_eq!(gained(&r.nested()), vec![Some(5)]);
            let calls = r.calls();
            let pay_at = calls
                .iter()
                .position(|c| matches!(c, CCall::PayUnless(..)))
                .expect("asked");
            let body_at = calls
                .iter()
                .position(|c| matches!(c, CCall::Nested(..)))
                .expect("ran");
            assert!(pay_at < body_at, "the payment decision comes first");
            assert_eq!(r.life_changes(), vec![(P1, 5)]);
        } else {
            assert!(r.nested().is_empty());
            assert!(r.batches().is_empty());
        }
    }
}

/// Requirement 15 (REQ-DSL-010; CR 118.12a, CR 101.3): with no payer named, nobody can pay:
/// the body runs and `pay_unless_cost` is not called.
#[test]
fn ul2_no_payer_body_runs_req_dsl_010_cr_118_12a() {
    let mut h = CHost::new();
    h.pay = PayKnob::Paid;
    let c = bind(ctx(P1), "p", vec![]);
    let r = frun(h, &c, &unless(psel("p"), vec![pay_life(1)], vec![gain(2)])).ok();
    assert!(pay_calls(&r).is_empty());
    assert_eq!(gained(&r.nested()), vec![Some(2)]);
}

/// Requirement 15, 19 (REQ-DSL-010, REQ-CORE-006; CR 118.12a): a question asked inside
/// `pay_unless_cost` suspends the run (`Interrupt::Pending` propagates); yes = paid = body
/// skipped, no = body runs; resuming equals a replay.
#[test]
fn ul3_pending_from_payment_propagates_req_dsl_010_req_core_006_cr_118_12a() {
    let mut h = CHost::new();
    h.pay = PayKnob::Ask;
    let src = h.artifact(P1);
    let c = bind(sctx(P1, src), "p", rp(&[P2]));
    let i = unless(psel("p"), vec![pay_life(3)], vec![gain(6)]);
    let r = creplay_check(h.clone(), Entry::Flow, &c, &i, &[yes()]);
    assert_eq!(r.requests[0].chooser, P2);
    assert!(r.nested().is_empty());
    let r = creplay_check(h, Entry::Flow, &c, &i, &[no()]);
    assert_eq!(r.life_changes(), vec![(P1, 6)]);
}

// ---------------------------------------------------------------------------------------------
// CHOOSE_MODE (requirement 16)
// ---------------------------------------------------------------------------------------------

fn abc() -> Vec<InstructionMode> {
    vec![
        mode("m_a", vec![gain(1)]),
        mode("m_b", vec![gain(2)]),
        mode("m_c", vec![gain(3)]),
    ]
}

/// Requirement 16 (REQ-DSL-010, REQ-DSL-011; CR 608.2d, CR 700.2d by analogy): a MODE request
/// of the named chooser with the mode ids in listed order and min/max as given; the
/// `SelectModes` answer runs the chosen modes in ascending listed order, each once.
#[test]
fn cm1_mode_request_and_ascending_order_req_dsl_010_req_dsl_011_cr_608_2d() {
    let c = bind(ctx(P1), "p", rp(&[P2]));
    let i = choose_mode(psel("p"), 1, 2, abc());
    let r = frun_with(CHost::new(), &c, &i, &[modes(&[2, 0])]).ok();
    let req = &r.requests[0];
    assert_eq!(req.chooser, P2);
    assert_eq!(req.choice_type, ChoiceType::ChooseModes);
    assert_eq!((req.min, req.max), (1, 2));
    match &req.payload {
        ChoicePayload::ChooseModes { labels, .. } => {
            assert_eq!(
                labels,
                &vec!["m_a".to_owned(), "m_b".to_owned(), "m_c".to_owned()]
            );
        }
        other => panic!("expected a CHOOSE_MODES payload, got {other:?}"),
    }
    assert_eq!(gained(&r.nested()), vec![Some(1), Some(3)]);
    assert_eq!(r.life_changes(), vec![(P1, 1), (P1, 3)]);

    let r = frun_with(CHost::new(), &c, &i, &[modes(&[1])]).ok();
    assert_eq!(gained(&r.nested()), vec![Some(2)]);
}

/// Requirement 16 (REQ-DSL-010): nothing is asked when `min == max == modes.len()` (all run, in
/// listed order) or when `max == 0` (nothing runs).
#[test]
fn cm2_all_or_none_asks_nothing_req_dsl_010_cr_608_2d() {
    let r = frun(CHost::new(), &ctx(P1), &choose_mode(you(), 3, 3, abc())).ok();
    assert!(r.requests.is_empty());
    assert_eq!(gained(&r.nested()), vec![Some(1), Some(2), Some(3)]);

    let r = frun(CHost::new(), &ctx(P1), &choose_mode(you(), 0, 0, abc())).ok();
    assert!(r.requests.is_empty());
    assert!(r.nested().is_empty());
    r.assert_nothing_done();
}

/// Requirement 16 (REQ-DSL-010): a chooser selector naming nobody defaults to the controller.
#[test]
fn cm3_chooser_defaults_to_controller_req_dsl_010_cr_608_2d() {
    let c = bind(ctx(P2), "p", vec![]);
    let r = frun_with(
        CHost::new(),
        &c,
        &choose_mode(psel("p"), 1, 1, abc()),
        &[modes(&[0])],
    )
    .ok();
    assert_eq!(r.requests[0].chooser, P2);
    let r = frun_with(
        CHost::new(),
        &ctx(P2),
        &choose_mode(you(), 1, 1, abc()),
        &[modes(&[0])],
    )
    .ok();
    assert_eq!(r.requests[0].chooser, P2);
}

/// Requirement 16, 19 (REQ-DSL-011, REQ-CORE-006): CHOOSE_MODE suspends before any state
/// change; resuming equals a replay.
#[test]
fn cm4_pending_then_resume_req_dsl_011_req_core_006_cr_608_2d() {
    let r = creplay_check(
        CHost::new(),
        Entry::Flow,
        &ctx(P1),
        &choose_mode(you(), 1, 3, abc()),
        &[modes(&[2, 1])],
    );
    assert_eq!(gained(&r.nested()), vec![Some(2), Some(3)]);
}

// ---------------------------------------------------------------------------------------------
// VOTE (requirement 17)
// ---------------------------------------------------------------------------------------------

fn votes_of(r: &CRun) -> Vec<(Option<ObjectId>, String, MemoryStore, Remembered)> {
    r.remembered()
}

/// Requirement 17 (REQ-DSL-010, REQ-DSL-011; CR 701.38a): OBJECTS votes: one request per voter
/// in APNAP order (active player P2 first), each with that voter as chooser and exactly one
/// object; the votes are remembered in voting order under `store` in Memory.
#[test]
fn vt1_objects_votes_apnap_req_dsl_010_req_dsl_011_cr_701_38a() {
    let mut h = CHost::three(P2);
    let src = h.artifact(P1);
    let o1 = h.creature(P1);
    let o2 = h.creature(P3);
    let c = bind(sctx(P1, src), "x", ro(&[o2, o1]));
    let mut s = spec(you(), ChoiceKind::Objects);
    s.candidates = Some(ChoiceCandidates::Selector(sel("x")));
    let i = vote(all_players(), s, "test.votes");
    let r = frun_with(h, &c, &i, &[pick(&[o2]), pick(&[o1]), pick(&[o2])]).ok();
    let choosers: Vec<PlayerId> = r.requests.iter().map(|q| q.chooser).collect();
    assert_eq!(choosers, vec![P2, P3, P1]);
    for q in &r.requests {
        assert!(is_objects(q));
        assert_eq!(candidates(q), vec![o1, o2]);
        assert_eq!((q.min, q.max), (1, 1));
    }
    assert_eq!(
        votes_of(&r),
        vec![(
            Some(src),
            "test.votes".to_owned(),
            MemoryStore::Memory,
            Remembered::Votes(vec![
                (P2, VoteChoice::Object(o2)),
                (P3, VoteChoice::Object(o1)),
                (P1, VoteChoice::Object(o2)),
            ])
        )]
    );
}

/// Requirement 17 (REQ-DSL-010, REQ-DSL-011; CR 701.38a, CR 701.38b): PLAYER votes with
/// explicit candidates and without (every player); the spec's own chooser is not used, each
/// request's chooser is the voter.
#[test]
fn vt2_player_votes_req_dsl_010_req_dsl_011_cr_701_38b() {
    for with_candidates in [true, false] {
        let mut h = CHost::three(P1);
        let src = h.artifact(P1);
        let c = bind(sctx(P1, src), "q", rp(&[P3]));
        let mut s = spec(psel("q"), ChoiceKind::Player);
        if with_candidates {
            s.candidates = Some(ChoiceCandidates::Players(all_players()));
        }
        let i = vote(all_players(), s, "test.votes");
        let r = frun_with(
            h,
            &c,
            &i,
            &[submit_player(P3), submit_player(P3), submit_player(P1)],
        )
        .ok();
        let choosers: Vec<PlayerId> = r.requests.iter().map(|q| q.chooser).collect();
        assert_eq!(choosers, vec![P1, P2, P3], "candidates {with_candidates}");
        for q in &r.requests {
            assert_eq!(q.choice_type, ChoiceType::ChoosePlayer);
            match &q.payload {
                ChoicePayload::ChoosePlayer { players } => {
                    assert_eq!(players, &vec![P1, P2, P3]);
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(
            votes_of(&r)[0].3,
            Remembered::Votes(vec![
                (P1, VoteChoice::Player(P3)),
                (P2, VoteChoice::Player(P3)),
                (P3, VoteChoice::Player(P1)),
            ])
        );
    }
}

/// Requirement 17 (REQ-DSL-010, REQ-DSL-011; CR 701.38b words with no rules meaning): MODE
/// votes over ENUM labels, answered in the mode shape; YES_NO votes.
#[test]
fn vt3_mode_and_yes_no_votes_req_dsl_010_req_dsl_011_cr_701_38b() {
    let mut h = CHost::new();
    let src = h.artifact(P1);
    let mut s = spec(you(), ChoiceKind::Mode);
    s.candidates = Some(ChoiceCandidates::Enum(vec![
        "alpha".to_owned(),
        "beta".to_owned(),
    ]));
    let r = frun_with(
        h,
        &sctx(P1, src),
        &vote(all_players(), s, "test.word"),
        &[modes(&[1]), modes(&[0])],
    )
    .ok();
    for q in &r.requests {
        assert_eq!(q.choice_type, ChoiceType::ChooseModes);
        match &q.payload {
            ChoicePayload::ChooseModes { labels, .. } => {
                assert_eq!(labels, &vec!["alpha".to_owned(), "beta".to_owned()]);
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        votes_of(&r)[0].3,
        Remembered::Votes(vec![
            (P1, VoteChoice::Mode("beta".to_owned())),
            (P2, VoteChoice::Mode("alpha".to_owned())),
        ])
    );

    let mut h = CHost::new();
    let src = h.artifact(P1);
    let r = frun_with(
        h,
        &sctx(P1, src),
        &vote(all_players(), spec(you(), ChoiceKind::YesNo), "test.yn"),
        &[no(), yes()],
    )
    .ok();
    assert!(r.requests.iter().all(is_yes_no));
    assert_eq!(
        votes_of(&r),
        vec![(
            Some(src),
            "test.yn".to_owned(),
            MemoryStore::Memory,
            Remembered::Votes(vec![
                (P1, VoteChoice::YesNo(false)),
                (P2, VoteChoice::YesNo(true)),
            ])
        )]
    );
}

/// Requirement 17 (REQ-DSL-010): any other kind is the pinned Procedure error; nothing is
/// remembered.
#[test]
fn vt4_unsupported_kind_req_dsl_010() {
    for kind in [ChoiceKind::Number, ChoiceKind::Order, ChoiceKind::CardName] {
        let mut h = CHost::new();
        let src = h.artifact(P1);
        let r = frun(
            h,
            &sctx(P1, src),
            &vote(all_players(), spec(you(), kind), "test.votes"),
        );
        let msg = r.procedure_error();
        assert!(
            msg.contains("unsupported by effects: VOTE kind"),
            "{kind:?}: {msg}"
        );
        assert!(r.remembered().is_empty());
    }
}

/// Requirement 17 (REQ-DSL-010, REQ-DSL-011): a `random` spec asks nothing and draws from the
/// state's PRNG (`random_below`); the votes are still remembered in voting order.
#[test]
fn vt5_random_votes_use_random_below_req_dsl_010_req_dsl_011_req_core_006() {
    let mut h = CHost::three(P2);
    let src = h.artifact(P1);
    let mut s = spec(you(), ChoiceKind::Player);
    s.candidates = Some(ChoiceCandidates::Players(all_players()));
    s.random = Some(true);
    let i = vote(all_players(), s, "test.votes");
    let r = frun(h.clone(), &sctx(P1, src), &i).ok();
    assert!(r.requests.is_empty());
    assert!(!r.random_calls().is_empty(), "random_below was used");
    match &votes_of(&r)[..] {
        [(_, key, MemoryStore::Memory, Remembered::Votes(v))] => {
            assert_eq!(key, "test.votes");
            let voters: Vec<PlayerId> = v.iter().map(|(p, _)| *p).collect();
            assert_eq!(voters, vec![P2, P3, P1]);
            assert!(v.iter().all(|(_, c)| matches!(c, VoteChoice::Player(_))));
        }
        other => panic!("{other:?}"),
    }
    // Same seed, same votes (R3).
    let again = frun(h, &sctx(P1, src), &i).ok();
    assert_eq!(again.remembered(), r.remembered());
}

/// Requirement 17 (REQ-DSL-011): `hidden` is honoured through `generate_request`.
#[test]
fn vt6_hidden_flag_honoured_req_dsl_011_cr_701_38a() {
    let mut h = CHost::new();
    let src = h.artifact(P1);
    let mut s = spec(you(), ChoiceKind::YesNo);
    s.hidden = Some(true);
    let r = frun_with(
        h,
        &sctx(P1, src),
        &vote(all_players(), s, "test.votes"),
        &[yes(), yes()],
    )
    .ok();
    assert!(r.requests.iter().all(|q| q.hidden));
}

/// Requirement 17, 19 (REQ-DSL-011, REQ-CORE-006): VOTE suspends before any state change;
/// resuming equals a replay.
#[test]
fn vt7_pending_then_resume_req_dsl_011_req_core_006_cr_701_38a() {
    let mut h = CHost::three(P3);
    let src = h.artifact(P1);
    let r = creplay_check(
        h,
        Entry::Flow,
        &sctx(P1, src),
        &vote(all_players(), spec(you(), ChoiceKind::YesNo), "test.votes"),
        &[yes(), no(), yes()],
    );
    assert_eq!(
        votes_of(&r)[0].3,
        Remembered::Votes(vec![
            (P3, VoteChoice::YesNo(true)),
            (P1, VoteChoice::YesNo(false)),
            (P2, VoteChoice::YesNo(true)),
        ])
    );
}

// ---------------------------------------------------------------------------------------------
// REMEMBER (requirement 18)
// ---------------------------------------------------------------------------------------------

/// Requirement 18 (REQ-DSL-010; CR 607.1, CR 607.2d): REMEMBER evaluates its value once and
/// writes it to the source's Memory or Linked Store under `key`.
#[test]
fn rm1_value_once_both_stores_req_dsl_010_cr_607_2d() {
    for into in [MemoryStore::Memory, MemoryStore::Linked] {
        let mut h = CHost::new();
        let src = h.artifact(P1);
        let r = frun(
            h,
            &sctx(P1, src),
            &remember("test.n", into, RememberSource::Value(my_life())),
        )
        .ok();
        assert_eq!(r.stat_reads(), 1);
        assert_eq!(
            r.remembered(),
            vec![(Some(src), "test.n".to_owned(), into, Remembered::Value(20))]
        );
        assert!(r.batches().is_empty());
    }
}

/// Requirement 18 (REQ-DSL-010; CR 607.2d): REMEMBER of objects stores them ascending without
/// duplicates.
#[test]
fn rm2_objects_ascending_distinct_req_dsl_010_cr_607_2d() {
    for into in [MemoryStore::Memory, MemoryStore::Linked] {
        let mut h = CHost::new();
        let src = h.artifact(P1);
        let o1 = h.creature(P1);
        let o2 = h.creature(P2);
        let o3 = h.creature(P1);
        let c = bind(sctx(P1, src), "x", ro(&[o3, o1, o3, o2]));
        let r = frun(
            h,
            &c,
            &remember("test.objs", into, RememberSource::Objects(sel("x"))),
        )
        .ok();
        assert_eq!(
            r.remembered(),
            vec![(
                Some(src),
                "test.objs".to_owned(),
                into,
                Remembered::Objects(vec![o1, o2, o3])
            )]
        );
    }
}

// ---------------------------------------------------------------------------------------------
// common
// ---------------------------------------------------------------------------------------------

/// Common (REQ-DSL-010): an instruction of another family is rejected with the pinned message
/// and nothing is done.
#[test]
fn fl1_wrong_family_req_dsl_010() {
    let r = frun(CHost::new(), &ctx(P1), &draw1());
    assert_eq!(
        r.procedure_error(),
        "wrong instruction family: DRAW is not a flow instruction"
    );
    r.assert_nothing_done();
    for i in [
        gain(1),
        cce(vec![rule_fx()], DurationAST::Permanent, None),
        Instruction::ReflexiveTrigger {
            payment: None,
            modes: None,
            targets: None,
            if_action_taken: vec![gain(1)],
            effect: vec![gain(1)],
        },
        native(),
    ] {
        let r = frun(CHost::new(), &ctx(P1), &i);
        assert_eq!(
            r.procedure_error(),
            format!(
                "wrong instruction family: {} is not a flow instruction",
                i.name()
            )
        );
        r.assert_nothing_done();
    }
}

/// Requirement 19, REQ-CORE-006: the same instruction tree and answers on two fresh identical
/// hosts give identical recorded calls, events and state hash.
#[test]
fn fl2_deterministic_on_fresh_hosts_req_core_006_req_dsl_010() {
    let make = || {
        let mut h = CHost::three(P2);
        let src = h.artifact(P1);
        let o1 = h.creature(P1);
        let o2 = h.creature(P3);
        let c = bind(sctx(P1, src), "x", ro(&[o2, o1]));
        let i = for_each(
            EventSubject::Players(PlayerGroup::AllPlayers),
            Some("$p"),
            vec![
                may(psel("$p"), vec![gain_for(psel("$p"), 2)]),
                if_(truth(), vec![repeat(lit(2), vec![gain(1)])], None),
                remember(
                    "test.k",
                    MemoryStore::Memory,
                    RememberSource::Objects(sel("x")),
                ),
            ],
        );
        frun_with(h, &c, &i, &[yes(), no(), yes()]).ok()
    };
    let (a, b) = (make(), make());
    assert_eq!(a.calls(), b.calls());
    assert_eq!(a.batches(), b.batches());
    assert_eq!(a.hash, b.hash);
    assert_eq!(
        a.requests.iter().map(|q| q.chooser).collect::<Vec<_>>(),
        vec![P2, P3, P1]
    );
}
