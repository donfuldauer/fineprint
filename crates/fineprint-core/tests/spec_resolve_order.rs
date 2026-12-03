// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the order of resolution: intervening-"if" recheck, optional triggers,
//! instruction order, leaving the stack mid-resolution, and suspend/replay (REQ-CAST-002,
//! REQ-NET-003; CR 608.2, 608.2a, 608.2b, 608.2c, 608.2d, 608.2m, 603.4, 603.5, 113.7a).
//!
//! Black-box: written from the work-item brief only, against the pinned public API of
//! `fineprint_core::resolve`, driven through `ChoiceSession` with a fake host. Synthetic objects
//! and neutral labels only (R5).

#[path = "spec_resolve_support.rs"]
mod support;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceType, Status};
use fineprint_core::resolve::*;
use fineprint_core::txn::Transactional;
use support::*;

fn ceased(reason: NoResolveReason) -> ResolveOutcome {
    ResolveOutcome::DidNotResolve {
        object: oid(TOP),
        reason,
        route: FinalRoute::AbilityCeased,
    }
}

fn resolved_ability() -> ResolveOutcome {
    ResolveOutcome::Resolved {
        object: oid(TOP),
        route: FinalRoute::AbilityCeased,
    }
}

// ---------------------------------------------------------------------------------------------
// S4: intervening "if" (CR 608.2a, 603.4)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, CR 608.2a, 603.4: a false intervening "if" removes the ability; no target is
/// queried and no instruction runs.
#[test]
fn intervening_if_false_removes_without_target_queries() {
    let e = with_targets(triggered(TOP, Some(SOURCE), false, true), &[(0, to(1))]);
    let mut fake = Fake::with(e);
    fake.if_current = false;
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, ceased(NoResolveReason::InterveningIfFalse));
    assert_eq!(run.count(Call::is_target_query), 0);
    assert!(run.executed().is_empty());
    assert_eq!(run.final_steps(), vec![Call::RemoveAbility(oid(TOP))]);
    assert_eq!(
        run.count(|c| matches!(c, Call::InterveningIf(..))),
        1,
        "{:?}",
        run.calls
    );
    assert!(run.state.stack.is_empty());
}

/// REQ-CAST-002, CR 608.2a, 608.2b: when the condition is false AND every target is illegal,
/// the reason is `InterveningIfFalse` (608.2a is followed first).
#[test]
fn intervening_if_false_wins_over_all_targets_illegal() {
    let e = with_targets(triggered(TOP, Some(SOURCE), false, true), &[(0, to(1))]);
    let mut fake = Fake::with(e).gone(0, to(1));
    fake.if_current = false;
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, ceased(NoResolveReason::InterveningIfFalse));
    assert_eq!(run.count(Call::is_target_query), 0);
    assert_eq!(run.final_steps(), vec![Call::RemoveAbility(oid(TOP))]);
}

/// REQ-CAST-002, CR 608.2a, 608.2b: when the condition holds, the target recheck follows it
/// (every target query comes after the intervening-if query) and decides.
#[test]
fn intervening_if_true_then_targets_rechecked() {
    let e = with_targets(triggered(TOP, Some(SOURCE), false, true), &[(0, to(1))]);
    let fake = Fake::with(e).gone(0, to(1));
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, ceased(NoResolveReason::AllTargetsIllegal));
    let if_at = run
        .calls
        .iter()
        .position(|c| matches!(c, Call::InterveningIf(..)))
        .expect("the intervening if was checked");
    let first_target = run
        .calls
        .iter()
        .position(Call::is_target_query)
        .expect("targets were rechecked");
    assert!(if_at < first_target, "{:?}", run.calls);
}

/// REQ-CAST-002, CR 608.2a: a true intervening "if" with legal targets resolves normally.
#[test]
fn intervening_if_true_resolves() {
    let e = with_targets(triggered(TOP, Some(SOURCE), false, true), &[(0, to(1))]);
    let fake = Fake::with(e.clone());
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved_ability());
    assert_all_executed(&run, &e, &check(&[(0, to(1))], &[]), SourceView::Current);
    assert_eq!(run.final_steps(), vec![Call::RemoveAbility(oid(TOP))]);
}

/// REQ-CAST-002, CR 608.2a, 603.4, 113.7a: with the source gone, the condition is checked with
/// the source's last known information.
#[test]
fn intervening_if_uses_last_known_source() {
    let e = triggered(TOP, Some(SOURCE), false, true);
    let mut fake = Fake::with(e);
    fake.source_in_zone = false;
    fake.if_current = false; // would remove it with current information
    fake.if_last_known = true;
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved_ability());
    assert!(
        run.calls
            .contains(&Call::InterveningIf(oid(TOP), SourceView::LastKnown))
    );
    assert_eq!(
        run.count(|c| matches!(c, Call::InterveningIf(_, SourceView::Current))),
        0
    );
}

/// REQ-CAST-002, CR 608.2a, 603.4: the condition with the source in its zone uses current
/// information.
#[test]
fn intervening_if_uses_current_source() {
    let e = triggered(TOP, Some(SOURCE), false, true);
    let mut fake = Fake::with(e);
    fake.if_current = false;
    fake.if_last_known = true;
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, ceased(NoResolveReason::InterveningIfFalse));
    assert!(
        run.calls
            .contains(&Call::InterveningIf(oid(TOP), SourceView::Current))
    );
}

/// REQ-CAST-002, CR 608.2a: a triggered ability without an intervening "if", a spell and an
/// activated ability never cause an intervening-if query (even with the flag set on a
/// non-trigger).
#[test]
fn no_intervening_if_query_outside_flagged_triggers() {
    let mut flagged_spell = instant(TOP);
    flagged_spell.has_intervening_if = true;
    let mut flagged_permanent = permanent(TOP, PermanentSpellKind::Plain);
    flagged_permanent.has_intervening_if = true;
    let mut flagged_activated = activated(TOP);
    flagged_activated.has_intervening_if = true;
    for e in [
        triggered(TOP, Some(SOURCE), false, false),
        instant(TOP),
        activated(TOP),
        flagged_spell,
        flagged_permanent,
        flagged_activated,
    ] {
        let mut fake = Fake::with(e.clone());
        fake.if_current = false;
        fake.if_last_known = false;
        let run = drive(&fake, &[]);
        assert_eq!(
            run.count(|c| matches!(c, Call::InterveningIf(..))),
            0,
            "{e:?}"
        );
        assert!(
            matches!(run.outcome, ResolveOutcome::Resolved { .. }),
            "{:?}",
            run.outcome
        );
    }
}

// ---------------------------------------------------------------------------------------------
// S5: optional triggers (CR 603.5)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, CR 603.5: an optional trigger asks its controller one CHOOSE_OPTIONAL_TRIGGER
/// request; YES resolves it.
#[test]
fn optional_yes_resolves() {
    let e = with_targets(triggered(TOP, Some(SOURCE), true, false), &[(0, to(1))]);
    let fake = Fake::with(e.clone());
    let run = drive(&fake, &[ChoiceResponse::Yes]);
    assert_eq!(run.requests.len(), 1);
    let req = &run.requests[0];
    assert_eq!(req.choice_type, ChoiceType::ChooseOptionalTrigger);
    assert_eq!(req.chooser, P1);
    assert_eq!(req.reason.cr, "CR 603.5");
    assert_eq!(req.reason.source, Some(oid(SOURCE)));
    assert_eq!(req.default_on_timeout, ChoiceResponse::No);
    assert!(matches!(
        req.payload,
        ChoicePayload::ChooseOptionalTrigger { .. }
    ));
    assert_eq!(run.outcome, resolved_ability());
    assert_all_executed(&run, &e, &check(&[(0, to(1))], &[]), SourceView::Current);
    assert_eq!(run.final_steps(), vec![Call::RemoveAbility(oid(TOP))]);
}

/// REQ-CAST-002, CR 603.5: NO removes the ability without running an instruction.
#[test]
fn optional_no_declines() {
    let e = triggered(TOP, Some(SOURCE), true, false);
    let fake = Fake::with(e);
    let run = drive(&fake, &[ChoiceResponse::No]);
    assert_eq!(run.requests.len(), 1);
    assert_eq!(run.outcome, ceased(NoResolveReason::OptionalDeclined));
    assert!(run.executed().is_empty());
    assert_eq!(run.final_steps(), vec![Call::RemoveAbility(oid(TOP))]);
    assert!(run.state.stack.is_empty());
}

/// REQ-CAST-002, CR 603.5: the controller of the trigger is asked (not a fixed player).
#[test]
fn optional_asks_the_controller() {
    let mut e = triggered(TOP, Some(SOURCE), true, false);
    e.controller = P2;
    e.owner = P2;
    if let EntryKind::Triggered(t) = &mut e.kind {
        t.controller = P2;
    }
    let fake = Fake::with(e);
    let run = drive(&fake, &[ChoiceResponse::Yes]);
    assert_eq!(run.requests[0].chooser, P2);
}

/// REQ-CAST-002, CR 603.5: a non-optional trigger, a spell and an activated ability ask
/// nothing.
#[test]
fn non_optional_asks_nothing() {
    for e in [
        triggered(TOP, Some(SOURCE), false, false),
        triggered(TOP, None, false, true),
        instant(TOP),
        permanent(TOP, PermanentSpellKind::Plain),
        activated(TOP),
    ] {
        let fake = Fake::with(e.clone());
        let run = drive(&fake, &[]);
        assert!(run.requests.is_empty(), "{e:?}");
        assert!(matches!(run.outcome, ResolveOutcome::Resolved { .. }));
    }
}

/// REQ-CAST-002, CR 603.5, 608.2a, 608.2b: no optional request when the ability does not
/// resolve because of the intervening "if" or because every target is illegal.
#[test]
fn optional_not_asked_when_not_resolving() {
    let e = triggered(TOP, Some(SOURCE), true, true);
    let mut fake = Fake::with(e);
    fake.if_current = false;
    let run = drive(&fake, &[]);
    assert!(run.requests.is_empty());
    assert_eq!(run.outcome, ceased(NoResolveReason::InterveningIfFalse));

    let e = with_targets(triggered(TOP, Some(SOURCE), true, false), &[(0, to(1))]);
    let fake = Fake::with(e).gone(0, to(1));
    let run = drive(&fake, &[]);
    assert!(run.requests.is_empty());
    assert_eq!(run.outcome, ceased(NoResolveReason::AllTargetsIllegal));
}

// ---------------------------------------------------------------------------------------------
// S6: instructions (CR 608.2c, 608.2d)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, CR 608.2c: every instruction runs exactly once, in printed order.
#[test]
fn instructions_in_order_exactly_once() {
    for n in [0usize, 1, 2, 5] {
        for e in [
            with_instructions(instant(TOP), n),
            with_instructions(activated(TOP), n),
            with_instructions(triggered(TOP, Some(SOURCE), false, false), n),
        ] {
            let fake = Fake::with(e.clone());
            let run = drive(&fake, &[]);
            assert_all_executed(&run, &e, &TargetCheck::default(), SourceView::Current);
            assert_eq!(run.state.executed, (0..n).collect::<Vec<_>>());
            // Every instruction runs before the final step.
            let last_exec = run
                .calls
                .iter()
                .rposition(|c| matches!(c, Call::Execute { .. }));
            let fin = run.calls.iter().position(Call::is_final_step).unwrap();
            if let Some(l) = last_exec {
                assert!(l < fin);
            }
        }
    }
}

/// REQ-CAST-002, CR 608.2c: every call gets the snapshot taken at the start, even after the
/// fake's stored entry changed.
#[test]
fn instructions_get_stable_snapshot() {
    let e = with_instructions(with_targets(activated(TOP), &[(0, to(1)), (1, to(2))]), 4);
    let fake = Fake::with(e.clone())
        .mismatch(1, to(2))
        .hook(0, Hook::RewriteEntry)
        .hook(2, Hook::RewriteEntry);
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved_ability());
    assert_all_executed(
        &run,
        &e,
        &check(&[(0, to(1))], &[(1, to(2))]),
        SourceView::Current,
    );
}

/// REQ-CAST-002, CR 608.2d, REQ-NET-003: an instruction that asks a choice suspends the
/// resolution (state unchanged while pending) and resumes with the answer; every instruction
/// still runs exactly once in the completed run.
#[test]
fn instruction_choice_suspends_and_resumes() {
    let e = with_instructions(instant(TOP), 3);
    let fake = Fake::with(e.clone()).hook(1, Hook::Ask);
    let run = drive(&fake, &[ChoiceResponse::Yes]);
    assert_eq!(run.requests.len(), 1);
    assert_eq!(run.requests[0].reason.cr, "CR 608.2d");
    assert_eq!(
        run.outcome,
        ResolveOutcome::Resolved {
            object: oid(TOP),
            route: FinalRoute::Graveyard
        }
    );
    assert_all_executed(&run, &e, &TargetCheck::default(), SourceView::Current);
    assert_eq!(run.state.hook_answers, vec![(1, true)]);
    assert_eq!(run.state.executed, vec![0, 1, 2]);
}

/// REQ-CAST-002, CR 608.2d: a pending hook propagates as `Interrupt::Pending` and leaves the
/// caller's state unchanged.
#[test]
fn instruction_pending_propagates() {
    let e = with_instructions(activated(TOP), 2);
    let fake = Fake::with(e).hook(0, Hook::Ask);
    let session = start(&fake).expect("session starts");
    assert!(session.pending().is_some());
    assert_eq!(session.state_hash(), fake.state_hash());
    let probe = fake.log.probe().unwrap();
    assert!(matches!(
        probe.result,
        Err(fineprint_core::choice::Interrupt::Pending(_))
    ));
    assert_eq!(probe.before, probe.after);
}

/// REQ-CAST-002, CR 603.5, 608.2d: an optional trigger with an asking instruction: the optional
/// ask comes first, then the instruction's.
#[test]
fn optional_then_instruction_choice() {
    let e = with_instructions(triggered(TOP, Some(SOURCE), true, false), 2);
    let fake = Fake::with(e.clone()).hook(1, Hook::Ask);
    let run = drive(&fake, &[ChoiceResponse::Yes, ChoiceResponse::No]);
    assert_eq!(run.requests.len(), 2);
    assert_eq!(run.requests[0].reason.cr, "CR 603.5");
    assert_eq!(run.requests[1].reason.cr, "CR 608.2d");
    assert_eq!(run.state.hook_answers, vec![(1, false)]);
    assert_eq!(run.outcome, resolved_ability());
    assert_all_executed(&run, &e, &TargetCheck::default(), SourceView::Current);
}

// ---------------------------------------------------------------------------------------------
// S7: leaving the stack mid-resolution (CR 608.2m)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, CR 608.2m: an instant that leaves the stack during an instruction keeps
/// resolving; the final step does nothing (`LeftTheStack`).
#[test]
fn spell_leaving_stack_keeps_resolving() {
    for at in [0usize, 1, 2] {
        let e = with_instructions(instant(TOP), 3);
        let fake = Fake::with(e.clone()).hook(at, Hook::LeaveStack);
        let run = drive(&fake, &[]);
        assert_eq!(
            run.outcome,
            ResolveOutcome::Resolved {
                object: oid(TOP),
                route: FinalRoute::LeftTheStack
            }
        );
        assert_all_executed(&run, &e, &TargetCheck::default(), SourceView::Current);
        assert_eq!(run.count(|c| matches!(c, Call::MoveSpell(..))), 0);
        assert_eq!(run.count(|c| matches!(c, Call::RemoveAbility(..))), 0);
        assert!(run.final_steps().is_empty());
        assert!(run.state.moved.is_empty());
    }
}

/// REQ-CAST-002, CR 608.2m: the same for an ability (activated and triggered), with flashback
/// on a spell making no difference.
#[test]
fn ability_leaving_stack_keeps_resolving() {
    let flashback = with_facts(with_instructions(instant(TOP), 3), |f| {
        f.exile_instead = Some(ExileInstead::Flashback)
    });
    for e in [
        with_instructions(activated(TOP), 3),
        with_instructions(triggered(TOP, Some(SOURCE), false, false), 3),
        flashback,
    ] {
        let fake = Fake::with(e.clone()).hook(0, Hook::LeaveStack);
        let run = drive(&fake, &[]);
        assert_eq!(
            run.outcome,
            ResolveOutcome::Resolved {
                object: oid(TOP),
                route: FinalRoute::LeftTheStack
            },
            "{e:?}"
        );
        assert_eq!(run.executed(), vec![0, 1, 2]);
        assert!(run.final_steps().is_empty());
        assert!(run.state.removed.is_empty());
    }
}

// ---------------------------------------------------------------------------------------------
// S11: suspend and replay (REQ-NET-003)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, REQ-NET-003: replaying all answers at once gives the same outcome and final
/// state as answering one at a time, and the base hash is unchanged while pending.
#[test]
fn replay_equals_stepwise() {
    let cases: Vec<(Fake, Vec<ChoiceResponse>)> = vec![
        (
            Fake::with(triggered(TOP, Some(SOURCE), true, false)),
            vec![ChoiceResponse::Yes],
        ),
        (
            Fake::with(triggered(TOP, Some(SOURCE), true, false)),
            vec![ChoiceResponse::No],
        ),
        (
            Fake::with(with_instructions(instant(TOP), 3))
                .hook(0, Hook::Ask)
                .hook(2, Hook::Ask),
            vec![ChoiceResponse::No, ChoiceResponse::Yes],
        ),
        (
            Fake::with(with_instructions(
                triggered(TOP, Some(SOURCE), true, false),
                2,
            ))
            .hook(1, Hook::Ask)
            .hook(0, Hook::LeaveStack),
            vec![ChoiceResponse::Yes, ChoiceResponse::Yes],
        ),
    ];
    for (fake, answers) in cases {
        let stepwise = drive(&fake, &answers);
        let session = replay(&fake, &answers).expect("replay succeeds");
        match session.status() {
            Status::Done { state, output } => {
                assert_eq!(*output, stepwise.outcome);
                assert_eq!(state, &stepwise.state);
                assert_eq!(state.state_hash(), stepwise.final_hash);
            }
            Status::Pending(p) => panic!("replay still pending: {p:?}"),
        }
        // Determinism: a second stepwise run is identical.
        let again = drive(&fake, &answers);
        assert_eq!(again.outcome, stepwise.outcome);
        assert_eq!(again.final_hash, stepwise.final_hash);
        assert_eq!(again.calls, stepwise.calls);
    }
}

/// REQ-CAST-002, REQ-NET-003: every prefix of the answers leaves the session pending with the
/// base state hash.
#[test]
fn hash_unchanged_while_pending() {
    let fake = Fake::with(with_instructions(
        triggered(TOP, Some(SOURCE), true, false),
        3,
    ))
    .hook(0, Hook::Ask)
    .hook(2, Hook::Ask);
    let answers = [ChoiceResponse::Yes, ChoiceResponse::Yes, ChoiceResponse::No];
    for k in 0..answers.len() {
        let s = replay(&fake, &answers[..k]).expect("replay succeeds");
        assert!(s.pending().is_some(), "pending after {k} answers");
        assert_eq!(s.state_hash(), fake.state_hash());
    }
    let s = replay(&fake, &answers).expect("replay succeeds");
    assert!(s.pending().is_none());
    assert_ne!(s.state_hash(), fake.state_hash());
}
