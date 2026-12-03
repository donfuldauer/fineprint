// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for resolving the top of the stack and the target recheck (REQ-CAST-002;
//! CR 608.1, 608.2b, 608.2h, 113.7a, 702.34a, 702.180a).
//!
//! Black-box: written from the work-item brief only, against the pinned public API of
//! `fineprint_core::resolve`, driven through `ChoiceSession` with a fake host. Synthetic objects
//! and neutral labels only (R5).

#[path = "spec_resolve_support.rs"]
mod support;

use fineprint_core::resolve::*;
use fineprint_core::txn::Transactional;
use support::*;

// ---------------------------------------------------------------------------------------------
// S1: CR 608.1
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, CR 608.1: an empty stack gives `EmptyStack` and changes nothing.
#[test]
fn empty_stack_is_empty_stack_and_no_change() {
    let fake = Fake::new();
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, ResolveOutcome::EmptyStack);
    assert_eq!(run.state, fake);
    assert_eq!(run.final_hash, fake.state_hash());
    assert_eq!(run.probe.before, run.probe.after);
    assert!(run.final_steps().is_empty());
    assert!(run.executed().is_empty());
}

/// REQ-CAST-002, CR 608.1: a top id with no stack entry is an `Interrupt::Error`, with no state
/// change.
#[test]
fn top_without_entry_is_an_error() {
    let mut fake = Fake::with(instant(TOP));
    fake.phantom_top = Some(oid(999));
    let probe = expect_error(&fake);
    assert_eq!(probe.before, fake.state_hash());
    assert!(fake.log.calls().iter().all(|c| !c.is_final_step()));
}

/// REQ-CAST-002, CR 608.1: the object on top resolves; the one beneath stays.
#[test]
fn resolves_the_top_object_only() {
    let mut fake = Fake::new();
    fake.stack = vec![instant(50), activated(TOP)];
    let run = drive(&fake, &[]);
    assert_eq!(
        run.outcome,
        ResolveOutcome::Resolved {
            object: oid(TOP),
            route: FinalRoute::AbilityCeased
        }
    );
    assert_eq!(run.final_steps(), vec![Call::RemoveAbility(oid(TOP))]);
    assert_eq!(run.state.stack, vec![instant(50)]);
}

// ---------------------------------------------------------------------------------------------
// S2: recheck_targets (CR 608.2b, 113.7a, 608.2h)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, CR 608.2b: with every target legal, `legal` is the list and `illegal` empty.
#[test]
fn recheck_all_legal() {
    let e = with_targets(activated(TOP), &[(0, to(1)), (1, tp(2))]);
    let fake = Fake::with(e.clone());
    let c = recheck_targets(&fake, &e);
    assert_eq!(c, check(&[(0, to(1)), (1, tp(2))], &[]));
    assert!(!c.all_illegal());
}

/// REQ-CAST-002, CR 608.2b: a target that left its zone is illegal, and `target_still_matches`
/// is not asked for it.
#[test]
fn recheck_zone_change_is_illegal_and_short_circuits() {
    let e = with_targets(activated(TOP), &[(0, to(1)), (1, to(2))]);
    let fake = Fake::with(e.clone()).gone(0, to(1));
    let c = recheck_targets(&fake, &e);
    assert_eq!(c, check(&[(1, to(2))], &[(0, to(1))]));
    let calls = fake.log.calls();
    assert!(calls.contains(&Call::TargetZone(rec(0, to(1)))));
    assert!(
        !calls
            .iter()
            .any(|c| matches!(c, Call::TargetMatch(r, _) if *r == rec(0, to(1)))),
        "target_still_matches asked for a target that left its zone: {calls:?}"
    );
    assert!(calls.contains(&Call::TargetZone(rec(1, to(2)))));
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, Call::TargetMatch(r, _) if *r == rec(1, to(2))))
    );
}

/// REQ-CAST-002, CR 608.2b: a target still in its zone that no longer matches is illegal.
#[test]
fn recheck_mismatch_is_illegal() {
    let e = with_targets(instant(TOP), &[(0, to(1)), (1, to(2)), (2, tp(1))]);
    let fake = Fake::with(e.clone()).mismatch(1, to(2));
    let c = recheck_targets(&fake, &e);
    assert_eq!(c, check(&[(0, to(1)), (2, tp(1))], &[(1, to(2))]));
    assert!(!c.all_illegal());
}

/// REQ-CAST-002, CR 608.2b: `legal` and `illegal` keep `entry.targets` order (not slot or id
/// order) and together are exactly that list.
#[test]
fn recheck_keeps_entry_order() {
    let e = with_targets(
        activated(TOP),
        &[(3, to(9)), (0, to(4)), (2, tp(2)), (1, to(1)), (5, to(3))],
    );
    let fake = Fake::with(e.clone()).gone(0, to(4)).mismatch(5, to(3));
    let c = recheck_targets(&fake, &e);
    assert_eq!(
        c,
        check(
            &[(3, to(9)), (2, tp(2)), (1, to(1))],
            &[(0, to(4)), (5, to(3))]
        )
    );
    // Records are judged in entry order.
    let zone_order: Vec<TargetRecord> = fake
        .log
        .calls()
        .iter()
        .filter_map(|c| match c {
            Call::TargetZone(r) => Some(*r),
            _ => None,
        })
        .collect();
    assert_eq!(zone_order, e.targets);
}

/// REQ-CAST-002, CR 608.2b: the same object chosen in two slots is two records judged
/// independently (legal in one, illegal in the other).
#[test]
fn recheck_same_target_two_slots_independent() {
    let e = with_targets(instant(TOP), &[(0, to(5)), (1, to(5))]);
    let fake = Fake::with(e.clone()).mismatch(1, to(5));
    let c = recheck_targets(&fake, &e);
    assert_eq!(c, check(&[(0, to(5))], &[(1, to(5))]));
    assert!(!c.all_illegal());
}

/// REQ-CAST-002, CR 608.2b: with no chosen target both lists are empty and `all_illegal` is
/// false.
#[test]
fn recheck_no_target() {
    for e in [
        instant(TOP),
        activated(TOP),
        triggered(TOP, Some(SOURCE), false, false),
    ] {
        let fake = Fake::with(e.clone());
        let c = recheck_targets(&fake, &e);
        assert_eq!(c, TargetCheck::default());
        assert!(!c.all_illegal());
    }
}

/// REQ-CAST-002, CR 608.2b: `all_illegal` is true iff there is at least one target and none
/// is legal.
#[test]
fn all_illegal_definition() {
    assert!(!TargetCheck::default().all_illegal());
    assert!(check(&[], &[(0, to(1))]).all_illegal());
    assert!(check(&[], &[(0, to(1)), (1, tp(1))]).all_illegal());
    assert!(!check(&[(0, to(1))], &[]).all_illegal());
    assert!(!check(&[(0, to(1))], &[(1, to(2))]).all_illegal());
}

/// REQ-CAST-002, CR 608.2b, 113.7a: an ability whose source left its zone is rechecked with
/// its last known information (`SourceView::LastKnown`).
#[test]
fn recheck_uses_last_known_source_when_source_left() {
    let e = with_targets(activated(TOP), &[(0, to(1)), (1, to(2))]);
    let mut fake = Fake::with(e.clone());
    fake.source_in_zone = false;
    // Current information would make slot 0 illegal; last known information keeps it legal.
    fake.match_current.insert(rec(0, to(1)), false);
    fake.match_last_known.insert(rec(1, to(2)), false);
    let c = recheck_targets(&fake, &e);
    assert_eq!(c, check(&[(0, to(1))], &[(1, to(2))]));
    let calls = fake.log.calls();
    assert!(calls.contains(&Call::SourceZone(oid(TOP))));
    for call in &calls {
        if let Call::TargetMatch(_, v) = call {
            assert_eq!(*v, SourceView::LastKnown);
        }
    }
}

/// REQ-CAST-002, CR 608.2b, 113.7a: an ability whose source is still in its zone uses current
/// information.
#[test]
fn recheck_uses_current_source_when_source_in_zone() {
    let e = with_targets(
        triggered(TOP, Some(SOURCE), false, false),
        &[(0, to(1)), (1, to(2))],
    );
    let mut fake = Fake::with(e.clone());
    fake.match_current.insert(rec(0, to(1)), false);
    fake.match_last_known.insert(rec(1, to(2)), false);
    let c = recheck_targets(&fake, &e);
    assert_eq!(c, check(&[(1, to(2))], &[(0, to(1))]));
    for call in fake.log.calls() {
        if let Call::TargetMatch(_, v) = call {
            assert_eq!(v, SourceView::Current);
        }
    }
}

/// REQ-CAST-002, CR 608.2b: a spell (no source) and a sourceless trigger always use current
/// information and never ask `source_in_original_zone`.
#[test]
fn recheck_without_source_is_current() {
    for e in [
        with_targets(instant(TOP), &[(0, to(1))]),
        with_targets(permanent(TOP, PermanentSpellKind::Aura), &[(0, to(1))]),
        with_targets(triggered(TOP, None, false, false), &[(0, to(1))]),
    ] {
        let mut fake = Fake::with(e.clone());
        fake.source_in_zone = false; // must not matter
        fake.match_last_known.insert(rec(0, to(1)), false);
        let c = recheck_targets(&fake, &e);
        assert_eq!(c, check(&[(0, to(1))], &[]), "{e:?}");
        let calls = fake.log.calls();
        assert!(
            !calls.iter().any(|c| matches!(c, Call::SourceZone(_))),
            "source_in_original_zone asked without a source: {calls:?}"
        );
        assert!(calls.contains(&Call::TargetMatch(rec(0, to(1)), SourceView::Current)));
    }
}

// ---------------------------------------------------------------------------------------------
// S3: all targets illegal / partial (CR 608.2b)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, CR 608.2b: an activated ability whose targets are all illegal does not
/// resolve: no instruction, removed once.
#[test]
fn ability_all_illegal_does_not_resolve() {
    let e = with_targets(activated(TOP), &[(0, to(1)), (1, tp(2))]);
    let fake = Fake::with(e).gone(0, to(1)).mismatch(1, tp(2));
    let run = drive(&fake, &[]);
    assert_eq!(
        run.outcome,
        ResolveOutcome::DidNotResolve {
            object: oid(TOP),
            reason: NoResolveReason::AllTargetsIllegal,
            route: FinalRoute::AbilityCeased
        }
    );
    assert!(run.executed().is_empty());
    assert_eq!(run.final_steps(), vec![Call::RemoveAbility(oid(TOP))]);
    assert!(run.state.stack.is_empty());
}

/// REQ-CAST-002, CR 608.2b: a triggered ability whose targets are all illegal does not resolve.
#[test]
fn trigger_all_illegal_does_not_resolve() {
    let e = with_targets(triggered(TOP, Some(SOURCE), false, false), &[(0, to(1))]);
    let fake = Fake::with(e).mismatch(0, to(1));
    let run = drive(&fake, &[]);
    assert_eq!(
        run.outcome,
        ResolveOutcome::DidNotResolve {
            object: oid(TOP),
            reason: NoResolveReason::AllTargetsIllegal,
            route: FinalRoute::AbilityCeased
        }
    );
    assert!(run.executed().is_empty());
    assert_eq!(run.final_steps(), vec![Call::RemoveAbility(oid(TOP))]);
}

/// REQ-CAST-002, CR 608.2b: an instant or sorcery whose targets are all illegal goes to its
/// owner's graveyard without running an instruction.
#[test]
fn spell_all_illegal_goes_to_graveyard() {
    let e = with_targets(instant(TOP), &[(0, to(1)), (0, to(2))]);
    let fake = Fake::with(e).gone(0, to(1)).gone(0, to(2));
    let run = drive(&fake, &[]);
    assert_eq!(
        run.outcome,
        ResolveOutcome::DidNotResolve {
            object: oid(TOP),
            reason: NoResolveReason::AllTargetsIllegal,
            route: FinalRoute::Graveyard
        }
    );
    assert!(run.executed().is_empty());
    assert_eq!(
        run.final_steps(),
        vec![Call::MoveSpell(oid(TOP), SpellDestination::Graveyard)]
    );
}

/// REQ-CAST-002, CR 608.2b, 702.34a, 702.180a: a flashback or harmonize spell whose targets
/// are all illegal is exiled instead ("any time it would leave the stack").
#[test]
fn spell_all_illegal_with_exile_instead_is_exiled() {
    for (kind, reason) in [
        (ExileInstead::Flashback, ExileReason::Flashback),
        (ExileInstead::Harmonize, ExileReason::Harmonize),
    ] {
        let e = with_facts(with_targets(instant(TOP), &[(0, to(1))]), |f| {
            f.exile_instead = Some(kind);
            f.buyback_paid = true;
            f.adventure = true;
        });
        let fake = Fake::with(e).mismatch(0, to(1));
        let run = drive(&fake, &[]);
        assert_eq!(
            run.outcome,
            ResolveOutcome::DidNotResolve {
                object: oid(TOP),
                reason: NoResolveReason::AllTargetsIllegal,
                route: FinalRoute::Exile(reason)
            }
        );
        assert!(run.executed().is_empty());
        assert_eq!(
            run.final_steps(),
            vec![Call::MoveSpell(oid(TOP), SpellDestination::Exile)]
        );
    }
}

/// REQ-CAST-002, CR 608.2b, 702.27a, 716.3d, 721.3d, 702.192a: the resolve-only routes
/// (buyback, Adventure, Omen, paradigm) do not apply to a spell that does not resolve: it goes
/// to the graveyard.
#[test]
fn spell_all_illegal_ignores_resolve_only_routes() {
    let setters: [fn(&mut SpellFacts); 4] = [
        |f| f.buyback_paid = true,
        |f| f.adventure = true,
        |f| f.omen = true,
        |f| f.paradigm = true,
    ];
    for set in setters {
        let e = with_facts(with_targets(instant(TOP), &[(0, to(1))]), set);
        let fake = Fake::with(e).gone(0, to(1));
        let run = drive(&fake, &[]);
        assert_eq!(
            run.outcome,
            ResolveOutcome::DidNotResolve {
                object: oid(TOP),
                reason: NoResolveReason::AllTargetsIllegal,
                route: FinalRoute::Graveyard
            }
        );
        assert_eq!(
            run.final_steps(),
            vec![Call::MoveSpell(oid(TOP), SpellDestination::Graveyard)]
        );
    }
}

/// REQ-CAST-002, CR 608.2b: with some target legal the spell resolves, and every instruction
/// sees the illegal targets in `targets.illegal` only (they are not affected).
#[test]
fn partial_illegal_spell_resolves_and_only_legal_targets_affected() {
    let e = with_instructions(
        with_targets(instant(TOP), &[(0, to(1)), (1, to(2)), (2, tp(2))]),
        3,
    );
    let fake = Fake::with(e.clone()).gone(1, to(2));
    let run = drive(&fake, &[]);
    assert_eq!(
        run.outcome,
        ResolveOutcome::Resolved {
            object: oid(TOP),
            route: FinalRoute::Graveyard
        }
    );
    let expected = check(&[(0, to(1)), (2, tp(2))], &[(1, to(2))]);
    assert_all_executed(&run, &e, &expected, SourceView::Current);
    for c in &run.calls {
        if let Call::Execute { targets, .. } = c {
            assert!(!targets.legal.contains(&rec(1, to(2))));
            assert!(targets.illegal.contains(&rec(1, to(2))));
        }
    }
}

/// REQ-CAST-002, CR 608.2b: a partially illegal ability resolves; the same object legal in one
/// slot and illegal in another is passed as one legal and one illegal record.
#[test]
fn partial_illegal_ability_same_target_two_slots() {
    let e = with_targets(activated(TOP), &[(0, to(5)), (1, to(5))]);
    let fake = Fake::with(e.clone()).mismatch(0, to(5));
    let run = drive(&fake, &[]);
    assert_eq!(
        run.outcome,
        ResolveOutcome::Resolved {
            object: oid(TOP),
            route: FinalRoute::AbilityCeased
        }
    );
    assert_all_executed(
        &run,
        &e,
        &check(&[(1, to(5))], &[(0, to(5))]),
        SourceView::Current,
    );
    assert_eq!(run.final_steps(), vec![Call::RemoveAbility(oid(TOP))]);
}

/// REQ-CAST-002, CR 608.2b: a spell or ability with no target resolves (it is not "all
/// targets illegal") and its instructions get an empty `TargetCheck`.
#[test]
fn no_target_resolves() {
    for e in [
        instant(TOP),
        activated(TOP),
        triggered(TOP, None, false, false),
    ] {
        let fake = Fake::with(e.clone());
        let run = drive(&fake, &[]);
        assert!(
            matches!(run.outcome, ResolveOutcome::Resolved { object, .. } if object == oid(TOP)),
            "{:?}",
            run.outcome
        );
        assert_all_executed(&run, &e, &TargetCheck::default(), SourceView::Current);
        assert_eq!(run.count(Call::is_target_query), 0);
    }
}

/// REQ-CAST-002, CR 608.2b, 608.2h, 113.7a: when the ability's source left its zone, the
/// recheck uses last known information, and the instructions receive `SourceView::LastKnown`
/// with the TargetCheck judged that way.
#[test]
fn source_left_lki_used_for_recheck_and_instructions() {
    let e = with_targets(activated(TOP), &[(0, to(1)), (1, to(2))]);
    let mut fake = Fake::with(e.clone());
    fake.source_in_zone = false;
    fake.match_current.insert(rec(0, to(1)), false);
    fake.match_current.insert(rec(1, to(2)), false);
    fake.match_last_known.insert(rec(1, to(2)), false);
    let run = drive(&fake, &[]);
    assert_eq!(
        run.outcome,
        ResolveOutcome::Resolved {
            object: oid(TOP),
            route: FinalRoute::AbilityCeased
        }
    );
    assert_all_executed(
        &run,
        &e,
        &check(&[(0, to(1))], &[(1, to(2))]),
        SourceView::LastKnown,
    );
    assert!(run.calls.contains(&Call::SourceZone(oid(TOP))));
}

/// REQ-CAST-002, CR 608.2b, 113.7a: a sourceless trigger never asks `source_in_original_zone`
/// and resolves with current information.
#[test]
fn sourceless_trigger_current_view() {
    let e = with_targets(triggered(TOP, None, false, false), &[(0, tp(2))]);
    let mut fake = Fake::with(e.clone());
    fake.source_in_zone = false;
    let run = drive(&fake, &[]);
    assert_eq!(
        run.outcome,
        ResolveOutcome::Resolved {
            object: oid(TOP),
            route: FinalRoute::AbilityCeased
        }
    );
    assert_eq!(run.count(|c| matches!(c, Call::SourceZone(_))), 0);
    assert_all_executed(&run, &e, &check(&[(0, tp(2))], &[]), SourceView::Current);
}
