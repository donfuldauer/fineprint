// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for copying spells and abilities on the stack and changing targets
//! (REQ-CAST-003; CR 707.10, 707.10a, 707.10c, 707.10d, 707.10e, 707.2, 704.5e, 115.7a-f, 115.8,
//! 601.2i, 603.2).
//!
//! Black-box: written from the work-item brief only, against the pinned public API of
//! `fineprint_core::casting`, driven through `ChoiceSession` with a procedure that calls the
//! operation directly on the run's state. Synthetic objects and neutral labels only (R5).
//!
//! `.pzl` scenarios are not applicable to this unit: the copy procedures are driven through the
//! `CopyState` seam, which the `.pzl` runner's host does not provide yet.

#[path = "spec_casting_copies_support.rs"]
mod support;

/// The SBA spec-test helpers, used only by the 704.5e test (the same public `sba` API and
/// harness the SBA spec tests use for a copy of a spell).
#[path = "spec_sba_support.rs"]
mod sba_support;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::casting::{
    ChangeMode, ChangeOutcome, CopyOutcome, CopyRefusal, CostChoice, NewTargets, Proposal,
    StackObjectKind, TargetSlotSpec,
};
use fineprint_core::choice::{ChoiceError, ChoiceResponse, ChoiceTarget};
use fineprint_core::txn::Transactional;
use support::*;

// ---------------------------------------------------------------------------------------------
// fixtures
// ---------------------------------------------------------------------------------------------

/// A modal proposal with every casting decision made: modes [0, 2], an alternative cost, two
/// additional costs, X = 5, symbol options, a harmonize creature, two target slots and a
/// division of 4 among the first slot's two targets.
fn rich_proposal() -> Proposal {
    Proposal {
        modes: vec![0, 2],
        costs: CostChoice {
            alternative: Some(1),
            additional: vec![0, 2],
            x: Some(5),
            symbol_options: vec![1, 0, 2],
            harmonize: Some(oid(30)),
        },
        targets: vec![vec![to(10), to(11)], vec![tp(2)]],
        division: Some(vec![(to(10), 3), (to(11), 1)]),
    }
}

/// The target slots of [`rich_proposal`]'s original.
fn rich_slots() -> Vec<TargetSlotSpec> {
    vec![slot(1, 2, &tos(&[10, 11, 12])), slot(1, 1, &[tp(1), tp(2)])]
}

/// Two one-target slots over objects 10, 11, 12; the original targets 10 (legal) and 13 (not a
/// candidate of any slot, i.e. illegal now).
fn illegal_kept_fake() -> FakeStack {
    FakeStack::with_original(
        plain(vec![vec![to(10)], vec![to(13)]]),
        vec![
            slot(1, 1, &tos(&[10, 11, 12])),
            slot(1, 1, &tos(&[10, 11, 12])),
        ],
    )
}

/// Two one-target slots over 10, 11, 12 with current targets 10 and 11 (for `change_targets`).
fn two_slot_change_fake() -> FakeStack {
    FakeStack::with_original(
        plain(vec![vec![to(10)], vec![to(11)]]),
        vec![
            slot(1, 1, &tos(&[10, 11, 12])),
            slot(1, 1, &tos(&[10, 11, 12])),
        ],
    )
}

/// Two one-target slots over 10, 11, 12 (for `copy_for_each`).
fn for_each_fake() -> FakeStack {
    FakeStack::with_original(
        plain(vec![vec![to(10)], vec![to(10)]]),
        vec![
            slot(1, 1, &tos(&[10, 11, 12])),
            slot(1, 1, &tos(&[10, 11, 12])),
        ],
    )
}

/// The `Changed` targets of a run, or a panic.
fn changed_targets(run: &Run) -> Vec<Vec<ChoiceTarget>> {
    match change_outcome(run) {
        ChangeOutcome::Changed { targets } => targets,
        other => panic!("expected Changed, got {other:?}"),
    }
}

/// Asserts the error of a rejection is `ChoiceError::Invalid`.
fn assert_invalid(rej: &Rejected, label: &str) {
    assert!(
        matches!(rej.error, ChoiceError::Invalid { .. }),
        "{label}: expected Invalid, got {:?}",
        rej.error
    );
}

/// Asserts a copy was put on the stack once, by `copier`, with `proposal`, as the new topmost
/// object with the next id.
fn assert_one_copy(run: &Run, base: &FakeStack, copier: PlayerId, proposal: &Proposal) {
    let (copy, got) = copied(run);
    assert_eq!(&got, proposal, "the outcome's proposal");
    assert_eq!(copy, oid(base.next_id), "the copy has a new id");
    assert_ne!(copy, oid(ORIGINAL));
    assert_eq!(
        mutations(run),
        &[Call::PutCopyOnStack {
            original: oid(ORIGINAL),
            controller: copier,
            proposal: proposal.clone(),
        }],
        "exactly one put_copy_on_stack call"
    );
    let top = run.state.stack.last().expect("the stack is not empty");
    assert_eq!(top.id, copy, "the copy is topmost");
    assert_eq!(
        top.controller, copier,
        "the copy is controlled by the copier"
    );
    assert_eq!(&top.proposal, proposal);
    assert_eq!(run.state.stack.len(), base.stack.len() + 1);
    // CR 707.10: copying does not touch the original.
    assert_eq!(
        run.state.original(),
        base.original(),
        "the original is untouched"
    );
}

// ---------------------------------------------------------------------------------------------
// 2. copies preserve decisions (CR 707.10, 707.2)
// ---------------------------------------------------------------------------------------------

// REQ-CAST-003, CR 707.10, 707.2: a copy of a modal spell keeps the modes, the alternative and
// additional costs, X, the symbol options, the targets and the division; it gets a new id and the
// copier (not the original's controller) controls it.
#[test]
fn req_cast_003_copy_preserves_modes_costs_x_targets_division_cr_707_10_707_2() {
    let base = FakeStack::with_original(rich_proposal(), rich_slots());
    let run = drive(&base, &copy_op(ORIGINAL, P2, NewTargets::Keep), &[]);
    assert!(run.requests.is_empty());
    assert_one_copy(&run, &base, P2, &rich_proposal());
    assert_eq!(base.original().controller, P1);
    assert_not_cast(&run, &base, "keep");
}

// REQ-CAST-003, CR 707.10: an activated or triggered ability on the stack is copied the same way;
// the copy is an ability, controlled by the copier.
#[test]
fn req_cast_003_copy_of_ability_preserves_decisions_cr_707_10() {
    let base =
        FakeStack::with_original_kind(StackObjectKind::Ability, rich_proposal(), rich_slots());
    let run = drive(&base, &copy_op(ORIGINAL, P2, NewTargets::Keep), &[]);
    assert_one_copy(&run, &base, P2, &rich_proposal());
    assert!(matches!(
        run.state.stack.last().expect("copy").kind,
        StackObjectKind::Ability
    ));
    assert_not_cast(&run, &base, "ability");
}

// REQ-CAST-003, CR 707.10: the original's controller may copy its own spell; the copy is still a
// new object controlled by that player.
#[test]
fn req_cast_003_copy_by_the_originals_controller_cr_707_10() {
    let base = FakeStack::with_original(rich_proposal(), rich_slots());
    let run = drive(&base, &copy_op(ORIGINAL, P1, NewTargets::Keep), &[]);
    assert_one_copy(&run, &base, P1, &rich_proposal());
}

// ---------------------------------------------------------------------------------------------
// 3. resolution-time choices are not copied (CR 707.10)
// ---------------------------------------------------------------------------------------------

// REQ-CAST-003, CR 707.10, 707.2: the copy's proposal is exactly the original's modes, costs,
// targets and division, field by field (the exhaustive destructuring fails to compile if the
// proposal ever grows a field), and that proposal is the only thing passed to the host.
#[test]
fn req_cast_003_resolution_choices_not_copied_cr_707_10() {
    let base = FakeStack::with_original(rich_proposal(), rich_slots());
    base.calls.reset();
    let run = drive(&base, &copy_op(ORIGINAL, P2, NewTargets::Keep), &[]);
    let (_, got) = copied(&run);
    let Proposal {
        modes,
        costs,
        targets,
        division,
    } = got.clone();
    let original = rich_proposal();
    assert_eq!(modes, original.modes);
    assert_eq!(costs, original.costs);
    assert_eq!(costs.alternative, Some(1));
    assert_eq!(costs.additional, vec![0, 2]);
    assert_eq!(costs.x, Some(5));
    assert_eq!(costs.symbol_options, vec![1, 0, 2]);
    assert_eq!(costs.harmonize, Some(oid(30)));
    assert_eq!(targets, original.targets);
    assert_eq!(division, original.division);
    let puts: Vec<Call> = base
        .calls
        .get()
        .into_iter()
        .filter(|c| matches!(c, Call::PutCopyOnStack { .. }))
        .collect();
    assert_eq!(
        puts,
        vec![Call::PutCopyOnStack {
            original: oid(ORIGINAL),
            controller: P2,
            proposal: got,
        }]
    );
}

// ---------------------------------------------------------------------------------------------
// 4. copies are not cast or activated (CR 707.10, 601.2i, 603.2)
// ---------------------------------------------------------------------------------------------

// REQ-CAST-003, CR 707.10, 601.2i, 603.2: no copy operation (Keep, MayChoose, Specified,
// copy-for-each) casts or activates anything: the cast/activate event log stays empty and the
// only mutating host calls are put_copy_on_stack.
#[test]
fn req_cast_003_copies_do_not_trigger_cast_triggers_cr_707_10_601_2i_603_2() {
    let cases: Vec<(&str, FakeStack, Op, Vec<ChoiceResponse>)> = vec![
        (
            "keep",
            illegal_kept_fake(),
            copy_op(ORIGINAL, P2, NewTargets::Keep),
            vec![],
        ),
        (
            "may choose",
            illegal_kept_fake(),
            copy_op(ORIGINAL, P2, NewTargets::MayChoose),
            vec![select(&[&[to(11)], &[to(13)]])],
        ),
        (
            "specified",
            illegal_kept_fake(),
            copy_op(ORIGINAL, P2, NewTargets::Specified(to(12))),
            vec![],
        ),
        (
            "for each",
            for_each_fake(),
            for_each_op(ORIGINAL, P2, &tos(&[10, 11])),
            vec![pick(to(11))],
        ),
    ];
    for (label, base, op, answers) in cases {
        base.calls.reset();
        let run = drive(&base, &op, &answers);
        assert_not_cast(&run, &base, label);
        assert!(!run.state.mutations.is_empty(), "{label}: a copy was made");
        assert!(
            run.state
                .mutations
                .iter()
                .all(|c| matches!(c, Call::PutCopyOnStack { .. })),
            "{label}: {:?}",
            run.state.mutations
        );
        assert!(
            base.calls
                .get()
                .iter()
                .all(|c| !matches!(c, Call::Retarget { .. })),
            "{label}: a copy operation retargeted something"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 5. NewTargets::Keep (CR 707.10)
// ---------------------------------------------------------------------------------------------

// REQ-CAST-003, CR 707.10: Keep raises no request (the session completes in one run) and keeps
// an original target that is illegal now.
#[test]
fn req_cast_003_keep_copies_illegal_target_without_asking_cr_707_10() {
    let base = illegal_kept_fake();
    let session = start(&base, &copy_op(ORIGINAL, P2, NewTargets::Keep));
    assert!(session.pending().is_none(), "Keep asks nothing");
    let run = drive(&base, &copy_op(ORIGINAL, P2, NewTargets::Keep), &[]);
    let (_, p) = copied(&run);
    assert_eq!(p.targets, vec![vec![to(10)], vec![to(13)]]);
}

// ---------------------------------------------------------------------------------------------
// 6. NewTargets::MayChoose (CR 707.10c, 115.7d, 115.7e)
// ---------------------------------------------------------------------------------------------

// REQ-CAST-003, CR 707.10c, 115.7d: MayChoose asks exactly one CHOOSE_TARGETS request of the
// copier with may_keep_illegal set, each slot's legal list being the copier's candidates and its
// current list the original's targets of that slot.
#[test]
fn req_cast_003_may_choose_request_shape_cr_707_10c() {
    let base = illegal_kept_fake();
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    let p = pending_after(&base, &op, &[]);
    assert_eq!(p.chooser, P2, "the copier chooses");
    let (slots, may_keep_illegal) = targets_payload(&p);
    assert!(may_keep_illegal, "may_keep_illegal");
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0].legal, tos(&[10, 11, 12]));
    assert_eq!(slots[0].current, tos(&[10]));
    assert_eq!(slots[1].legal, tos(&[10, 11, 12]));
    assert_eq!(slots[1].current, tos(&[13]));
    // Exactly one request.
    let run = drive(&base, &op, &[select(&[&[to(10)], &[to(13)]])]);
    assert_eq!(run.requests.len(), 1);
}

// REQ-CAST-003, CR 707.10c, 115.7d: answering with every current target, one of them illegal, is
// accepted; the copy has exactly those targets (and the original's other decisions).
#[test]
fn req_cast_003_may_choose_keeps_illegal_target_cr_707_10c() {
    let base = illegal_kept_fake();
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    let run = drive(&base, &op, &[select(&[&[to(10)], &[to(13)]])]);
    let want = plain(vec![vec![to(10)], vec![to(13)]]);
    assert_one_copy(&run, &base, P2, &want);
}

// REQ-CAST-003, CR 707.10c, 115.7d, 115.7e: changing one target to a legal one while keeping the
// illegal other is accepted.
#[test]
fn req_cast_003_may_choose_change_one_keep_illegal_other_cr_707_10c_115_7d() {
    let base = illegal_kept_fake();
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    let run = drive(&base, &op, &[select(&[&[to(11)], &[to(13)]])]);
    let want = plain(vec![vec![to(11)], vec![to(13)]]);
    assert_one_copy(&run, &base, P2, &want);
    // Changing the illegal one to a legal one, too.
    let run = drive(&base, &op, &[select(&[&[to(10)], &[to(12)]])]);
    assert_one_copy(&run, &base, P2, &plain(vec![vec![to(10)], vec![to(12)]]));
}

// REQ-CAST-003, CR 707.10c, 115.7d: a new target outside the legal list is rejected and nothing
// changes; so is an illegal current target of another slot.
#[test]
fn req_cast_003_may_choose_new_illegal_target_rejected_cr_707_10c_115_7d() {
    let base = illegal_kept_fake();
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    for (label, answer) in [
        ("outside every list", select(&[&[to(14)], &[to(13)]])),
        (
            "other slot's illegal current",
            select(&[&[to(13)], &[to(13)]]),
        ),
        ("player not legal", select(&[&[tp(1)], &[to(13)]])),
    ] {
        assert_rejected(&base, &op, &[answer], label);
    }
}

// REQ-CAST-003, CR 707.10c: brief clause "the final targets are the answer": with a slot of two
// targets and no division, the copy's targets are the answer as given, in the answer's order.
#[test]
fn req_cast_003_may_choose_copy_targets_are_the_answer_cr_707_10c() {
    let base = FakeStack::with_original(
        plain(vec![vec![to(10), to(11)]]),
        vec![slot(1, 2, &tos(&[10, 11, 12]))],
    );
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    let run = drive(&base, &op, &[select(&[&[to(12), to(10)]])]);
    assert_one_copy(&run, &base, P2, &plain(vec![vec![to(12), to(10)]]));
}

// REQ-CAST-003, CR 115.7d, 115.7e: when something changed and the host says the final set is
// not legal, the answer is Invalid and nothing changes; with no change the host's answer is
// irrelevant and the copy is made.
#[test]
fn req_cast_003_may_choose_final_set_illegal_rejected_cr_115_7d_115_7e() {
    let mut base = illegal_kept_fake();
    base.change_legal = false;
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    let rej = assert_rejected(&base, &op, &[select(&[&[to(11)], &[to(13)]])], "changed");
    assert_invalid(&rej, "changed");
    let run = drive(&base, &op, &[select(&[&[to(10)], &[to(13)]])]);
    assert_one_copy(&run, &base, P2, &plain(vec![vec![to(10)], vec![to(13)]]));
}

// REQ-CAST-003, CR 601.2c, 707.10, 707.10c, 115.7d. The original count
// is copied independently for each slot, even without division. The second
// slot keeps its now-illegal target throughout.
#[test]
fn req_cast_003_may_choose_preserves_slot_counts_cr_707_10c() {
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    for original in [vec![], tos(&[10]), tos(&[10, 11])] {
        let base = FakeStack::with_original(
            plain(vec![original.clone(), vec![to(13)]]),
            vec![
                slot(0, 2, &tos(&[10, 11, 12])),
                slot(1, 1, &tos(&[10, 11, 12])),
            ],
        );
        let request = pending_after(&base, &op, &[]);
        let (slots, keep) = targets_payload(&request);
        assert!(keep);
        assert_eq!(slots.len(), 2);
        let n = original.len() as u64;
        assert_eq!((slots[0].min, slots[0].max), (n, n));
        assert_eq!(slots[0].current, original);
        assert_eq!((slots[1].min, slots[1].max), (1, 1));
        for first in [
            vec![],
            tos(&[10]),
            tos(&[12]),
            tos(&[10, 11]),
            tos(&[11, 12]),
        ] {
            let answer = select(&[&first, &[to(13)]]);
            if first.len() == original.len() {
                let run = drive(&base, &op, &[answer]);
                assert_one_copy(&run, &base, P2, &plain(vec![first, vec![to(13)]]));
            } else {
                let label = format!("original {original:?}, proposed {first:?}");
                assert_invalid(&assert_rejected(&base, &op, &[answer], &label), &label);
            }
        }
    }
    // Keeping the total constant cannot transfer a target between slots.
    let pair = FakeStack::with_original(
        plain(vec![vec![to(10)], vec![to(11)]]),
        vec![slot(0, 2, &tos(&[10, 11])); 2],
    );
    let shifted = select(&[&[], &[to(10), to(11)]]);
    assert_invalid(
        &assert_rejected(&pair, &op, &[shifted], "redistributed"),
        "redistributed",
    );

    for min in [0, 1] {
        let mut base = illegal_kept_fake();
        base.slots.get_mut(&ORIGINAL).unwrap()[0].min = min;
        let label = format!("min {min}");
        let rejected = assert_rejected(&base, &op, &[select(&[&[], &[to(13)]])], &label);
        assert_invalid(&rejected, &label);
    }
}

// REQ-CAST-003, CR 707.10c, R12: malformed answers (wrong number of lists, duplicate targets,
// targets in no list, a different answer kind) are rejected and change nothing.
#[test]
fn req_cast_003_may_choose_malformed_answers_rejected_cr_707_10c() {
    let mut base = illegal_kept_fake();
    base.slots.insert(
        ORIGINAL,
        vec![
            slot(1, 2, &tos(&[10, 11, 12])),
            slot(1, 1, &tos(&[10, 11, 12])),
        ],
    );
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    for (label, answer) in [
        ("one list", select(&[&[to(10)]])),
        ("three lists", select(&[&[to(10)], &[to(13)], &[to(11)]])),
        ("no lists", select(&[])),
        ("duplicate", select(&[&[to(10), to(10)], &[to(13)]])),
        ("in no list", select(&[&[to(99)], &[to(13)]])),
        ("too many", select(&[&[to(10), to(11), to(12)], &[to(13)]])),
        ("wrong kind", ChoiceResponse::SelectModes { modes: vec![0] }),
    ] {
        assert_rejected(&base, &op, &[answer], label);
    }
}

// REQ-CAST-003, CR 707.10, 707.10c: MayChoose keeps the modes and costs of a modal spell.
#[test]
fn req_cast_003_may_choose_keeps_modes_and_costs_cr_707_10c() {
    let base = FakeStack::with_original(rich_proposal(), rich_slots());
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    let run = drive(&base, &op, &[select(&[&[to(10), to(11)], &[tp(1)]])]);
    let mut want = rich_proposal();
    want.targets = vec![vec![to(10), to(11)], vec![tp(1)]];
    assert_one_copy(&run, &base, P2, &want);
}

// ---------------------------------------------------------------------------------------------
// 7. division (CR 115.7f, 601.2d)
// ---------------------------------------------------------------------------------------------

// REQ-CAST-003, CR 115.7f, 601.2d: with the same number of targets, the copy's division keeps
// the same shares in the same order, the recipients replaced in position by the new targets.
#[test]
fn req_cast_003_division_kept_with_new_recipients_cr_115_7f() {
    let base = FakeStack::with_original(rich_proposal(), rich_slots());
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    let run = drive(&base, &op, &[select(&[&[to(12), to(11)], &[tp(2)]])]);
    let mut want = rich_proposal();
    want.targets = vec![vec![to(12), to(11)], vec![tp(2)]];
    want.division = Some(vec![(to(12), 3), (to(11), 1)]);
    assert_one_copy(&run, &base, P2, &want);
}

// REQ-CAST-003, CR 115.7f, 601.2d: brief clause "with equal counts the copy's division has the
// same shares in the same order, recipients replaced by the new targets in position" (only a
// count change is Invalid): a kept target answered in another position takes that position's
// share. (Rules question reported: whether 115.7f forbids this as a change of the division.)
#[test]
fn req_cast_003_division_recipients_replaced_in_position_cr_115_7f() {
    let base = FakeStack::with_original(rich_proposal(), rich_slots());
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    let run = drive(&base, &op, &[select(&[&[to(11), to(12)], &[tp(2)]])]);
    let mut want = rich_proposal();
    want.targets = vec![vec![to(11), to(12)], vec![tp(2)]];
    want.division = Some(vec![(to(11), 3), (to(12), 1)]);
    assert_one_copy(&run, &base, P2, &want);
}

// REQ-CAST-003, CR 115.7f: a change that alters the number of targets of a divided spell is
// Invalid and changes nothing.
#[test]
fn req_cast_003_division_count_change_invalid_cr_115_7f() {
    let mut base = FakeStack::with_original(rich_proposal(), rich_slots());
    base.slots.insert(
        ORIGINAL,
        vec![slot(1, 3, &tos(&[10, 11, 12])), slot(1, 1, &[tp(1), tp(2)])],
    );
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    for (label, answer) in [
        ("fewer", select(&[&[to(10)], &[tp(2)]])),
        ("more", select(&[&[to(10), to(11), to(12)], &[tp(2)]])),
    ] {
        let rej = assert_rejected(&base, &op, &[answer], label);
        assert_invalid(&rej, label);
    }
}

// ---------------------------------------------------------------------------------------------
// 8. NewTargets::Specified (CR 707.10e)
// ---------------------------------------------------------------------------------------------

/// Slot 0 over 10, 11; slot 1 over 11, 12; the original targets 10 and 12.
fn specified_fake() -> FakeStack {
    FakeStack::with_original(
        plain(vec![vec![to(10)], vec![to(12)]]),
        vec![slot(1, 1, &tos(&[10, 11])), slot(1, 1, &tos(&[11, 12]))],
    )
}

// REQ-CAST-003, CR 707.10e: a specified target legal for every slot becomes every slot's only
// target; nothing is asked.
#[test]
fn req_cast_003_specified_target_in_every_slot_cr_707_10e() {
    let base = specified_fake();
    let run = drive(
        &base,
        &copy_op(ORIGINAL, P2, NewTargets::Specified(to(11))),
        &[],
    );
    assert!(run.requests.is_empty());
    assert_one_copy(&run, &base, P2, &plain(vec![vec![to(11)], vec![to(11)]]));
}

// REQ-CAST-003, CR 707.10e: a specified target that is not legal for every instance of "target"
// creates no copy and changes nothing.
#[test]
fn req_cast_003_specified_target_not_legal_everywhere_not_created_cr_707_10e() {
    let base = specified_fake();
    for t in [to(10), to(12), to(13), tp(1)] {
        let run = drive(&base, &copy_op(ORIGINAL, P2, NewTargets::Specified(t)), &[]);
        assert_eq!(
            run.out(),
            &Out::Copy(CopyOutcome::NotCreated {
                reason: CopyRefusal::SpecifiedTargetNotLegal
            }),
            "{t:?}"
        );
        assert!(run.requests.is_empty());
        assert_unchanged(&run, &base, "specified not legal");
    }
}

// REQ-CAST-003, CR 707.10e: a slot that cannot take exactly one target (min 2) creates no copy.
#[test]
fn req_cast_003_specified_slot_needing_two_targets_not_created_cr_707_10e() {
    let mut base = specified_fake();
    base.slots.insert(
        ORIGINAL,
        vec![slot(2, 2, &tos(&[10, 11])), slot(1, 1, &tos(&[10, 11]))],
    );
    let run = drive(
        &base,
        &copy_op(ORIGINAL, P2, NewTargets::Specified(to(10))),
        &[],
    );
    assert_eq!(
        run.out(),
        &Out::Copy(CopyOutcome::NotCreated {
            reason: CopyRefusal::SpecifiedTargetNotLegal
        })
    );
    assert_unchanged(&run, &base, "min 2");
}

// REQ-CAST-003, CR 707.10: an original that is not on the stack is not copied, whatever the new
// targets rule; nothing is asked or changed.
#[test]
fn req_cast_003_original_not_on_stack_cr_707_10() {
    let base = specified_fake();
    for nt in [
        NewTargets::Keep,
        NewTargets::MayChoose,
        NewTargets::Specified(to(11)),
    ] {
        let run = drive(&base, &copy_op(NOT_ON_STACK, P2, nt), &[]);
        assert_eq!(
            run.out(),
            &Out::Copy(CopyOutcome::NotCreated {
                reason: CopyRefusal::OriginalNotOnStack
            }),
            "{nt:?}"
        );
        assert!(run.requests.is_empty(), "{nt:?}");
        assert_unchanged(&run, &base, "not on stack");
    }
}

// ---------------------------------------------------------------------------------------------
// 9. controller dependence (CR 707.10)
// ---------------------------------------------------------------------------------------------

// REQ-CAST-003, CR 707.10, 707.10e: legality is judged for the copier: X is legal for player 1
// but not player 2, so a copy by player 2 with Specified(X) is not created and one by player 1
// is; the host is asked about the copier.
#[test]
fn req_cast_003_specified_legality_is_for_the_copier_cr_707_10_707_10e() {
    let mut base =
        FakeStack::with_original(plain(vec![vec![to(11)]]), vec![slot(1, 1, &tos(&[10, 11]))]);
    base.slots_for
        .insert((ORIGINAL, P2.get()), vec![slot(1, 1, &tos(&[11]))]);
    let op2 = copy_op(ORIGINAL, P2, NewTargets::Specified(to(10)));
    base.calls.reset();
    let run = drive(&base, &op2, &[]);
    assert_eq!(
        run.out(),
        &Out::Copy(CopyOutcome::NotCreated {
            reason: CopyRefusal::SpecifiedTargetNotLegal
        })
    );
    let asked: Vec<Call> = base
        .calls
        .get()
        .into_iter()
        .filter(|c| matches!(c, Call::TargetSlots { .. }))
        .collect();
    assert!(!asked.is_empty(), "target_slots was consulted");
    assert!(
        asked.iter().all(|c| c
            == &Call::TargetSlots {
                original: oid(ORIGINAL),
                controller: P2,
            }),
        "{asked:?}"
    );

    let op1 = copy_op(ORIGINAL, P1, NewTargets::Specified(to(10)));
    let run = drive(&base, &op1, &[]);
    assert_one_copy(&run, &base, P1, &plain(vec![vec![to(10)]]));
}

// REQ-CAST-003, CR 707.10c: the MayChoose legal lists are the copier's candidates.
#[test]
fn req_cast_003_may_choose_legal_lists_are_the_copiers_cr_707_10c() {
    let mut base =
        FakeStack::with_original(plain(vec![vec![to(11)]]), vec![slot(1, 1, &tos(&[10, 11]))]);
    base.slots_for
        .insert((ORIGINAL, P2.get()), vec![slot(1, 1, &tos(&[11, 12]))]);
    let op = copy_op(ORIGINAL, P2, NewTargets::MayChoose);
    let (slots, _) = targets_payload(&pending_after(&base, &op, &[]));
    assert_eq!(slots[0].legal, tos(&[11, 12]));
    let op = copy_op(ORIGINAL, P1, NewTargets::MayChoose);
    let (slots, _) = targets_payload(&pending_after(&base, &op, &[]));
    assert_eq!(slots[0].legal, tos(&[10, 11]));
}

// ---------------------------------------------------------------------------------------------
// 10. copy_for_each (CR 707.10d)
// ---------------------------------------------------------------------------------------------

/// Asserts the copies of a copy-for-each run: in `order`, ids allocated in sequence, every slot
/// `[candidate]`, controlled by `copier`, the original's modes and costs kept, stacked in that
/// order on top.
fn assert_for_each(run: &Run, base: &FakeStack, copier: PlayerId, order: &[ChoiceTarget]) {
    let copies = for_each_copies(run);
    let want: Vec<(ChoiceTarget, ObjectId)> = order
        .iter()
        .enumerate()
        .map(|(i, &t)| (t, oid(base.next_id + i as u64)))
        .collect();
    assert_eq!(copies, want, "copies in creation order");
    let slots = base.slots[&ORIGINAL].len();
    let orig = base.original().proposal.clone();
    let mut want_calls = Vec::new();
    for (i, (t, id)) in copies.iter().enumerate() {
        let v = &run.state.stack[base.stack.len() + i];
        assert_eq!(v.id, *id, "stack order");
        assert_eq!(v.controller, copier);
        assert_eq!(
            v.proposal.targets,
            vec![vec![*t]; slots],
            "every slot is [candidate]"
        );
        assert_eq!(v.proposal.modes, orig.modes, "modes kept (CR 707.10)");
        assert_eq!(v.proposal.costs, orig.costs, "costs kept (CR 707.10)");
        want_calls.push(Call::PutCopyOnStack {
            original: oid(ORIGINAL),
            controller: copier,
            proposal: v.proposal.clone(),
        });
    }
    assert_eq!(run.state.stack.len(), base.stack.len() + order.len());
    assert_eq!(mutations(run), want_calls.as_slice());
    assert_eq!(run.state.original(), base.original());
}

/// Asserts a copy-for-each pick request: chooser, one slot 1..=1, may_keep_illegal false, legal
/// = `legal`.
fn assert_pick_request(
    p: &fineprint_core::choice::PendingChoiceRequest,
    copier: PlayerId,
    legal: &[ChoiceTarget],
) {
    assert_eq!(p.chooser, copier, "the copier chooses");
    let (slots, may_keep_illegal) = targets_payload(p);
    assert!(!may_keep_illegal, "may_keep_illegal is false");
    assert_eq!(slots.len(), 1, "one slot");
    assert_eq!(slots[0].min, 1);
    assert_eq!(slots[0].max, 1);
    assert_eq!(slots[0].legal, legal, "the remaining candidates, ascending");
}

// REQ-CAST-003, CR 707.10d: three candidates legal for every slot: two questions (the second
// over the two remaining candidates) and the copies are put on the stack in the order answered,
// for two different answer orders; no new-target question is raised.
#[test]
fn req_cast_003_copy_for_each_order_of_controllers_choice_cr_707_10d() {
    let base = for_each_fake();
    let op = for_each_op(ORIGINAL, P2, &tos(&[10, 11, 12]));
    for (picks, rest, order) in [
        ([11, 12], vec![10, 12], [11, 12, 10]),
        ([12, 10], vec![10, 11], [12, 10, 11]),
        ([10, 11], vec![11, 12], [10, 11, 12]),
    ] {
        let run = drive(&base, &op, &[pick(to(picks[0])), pick(to(picks[1]))]);
        assert_eq!(run.requests.len(), 2, "two questions");
        assert_pick_request(&run.requests[0], P2, &tos(&[10, 11, 12]));
        assert_pick_request(&run.requests[1], P2, &tos(&rest));
        assert_for_each(&run, &base, P2, &tos(&order));
        assert_not_cast(&run, &base, "for each");
    }
}

// REQ-CAST-003, CR 707.10d, R12: a pick outside the remaining candidates, two picks or none are
// rejected and change nothing.
#[test]
fn req_cast_003_copy_for_each_bad_pick_rejected_cr_707_10d() {
    let base = for_each_fake();
    let op = for_each_op(ORIGINAL, P2, &tos(&[10, 11, 12]));
    for (label, answers) in [
        ("not a candidate", vec![pick(to(13))]),
        ("two", vec![select(&[&[to(10), to(11)]])]),
        ("none", vec![select(&[&[]])]),
        ("two lists", vec![select(&[&[to(10)], &[to(11)]])]),
        ("already copied", vec![pick(to(11)), pick(to(11))]),
    ] {
        assert_rejected(&base, &op, &answers, label);
    }
}

// REQ-CAST-003, CR 707.10d: a candidate that is not a legal target for every instance of
// "target" gets no copy (and no error).
#[test]
fn req_cast_003_copy_for_each_skips_candidate_not_legal_everywhere_cr_707_10d() {
    let mut base = for_each_fake();
    base.slots.insert(
        ORIGINAL,
        vec![slot(1, 1, &tos(&[10, 11, 13])), slot(1, 1, &tos(&[10, 11]))],
    );
    let run = drive(&base, &for_each_op(ORIGINAL, P2, &tos(&[10, 13])), &[]);
    assert!(run.requests.is_empty(), "one candidate left: no question");
    assert_for_each(&run, &base, P2, &tos(&[10]));

    let op = for_each_op(ORIGINAL, P2, &tos(&[13, 11, 10]));
    let p = pending_after(&base, &op, &[]);
    assert_pick_request(&p, P2, &tos(&[10, 11]));
}

// REQ-CAST-003, CR 707.10d: a slot that cannot take exactly one target makes every candidate
// ineligible: no copies, no questions, no change.
#[test]
fn req_cast_003_copy_for_each_slot_needing_two_targets_cr_707_10d() {
    let mut base = for_each_fake();
    base.slots.insert(
        ORIGINAL,
        vec![
            slot(2, 2, &tos(&[10, 11, 12])),
            slot(1, 1, &tos(&[10, 11, 12])),
        ],
    );
    let run = drive(&base, &for_each_op(ORIGINAL, P2, &tos(&[10, 11, 12])), &[]);
    assert!(for_each_copies(&run).is_empty());
    assert!(run.requests.is_empty());
    assert_unchanged(&run, &base, "min 2");
}

// REQ-CAST-003, CR 707.10d, R3: duplicated and unsorted candidates give the same result as the
// sorted, deduplicated list.
#[test]
fn req_cast_003_copy_for_each_dedups_and_sorts_candidates_cr_707_10d() {
    let base = for_each_fake();
    let answers = [pick(to(12)), pick(to(10))];
    let sorted = drive(
        &base,
        &for_each_op(ORIGINAL, P2, &tos(&[10, 11, 12])),
        &answers,
    );
    for messy in [
        vec![12, 10, 12, 11, 10],
        vec![11, 11, 11, 12, 10],
        vec![12, 11, 10],
    ] {
        let run = drive(&base, &for_each_op(ORIGINAL, P2, &tos(&messy)), &answers);
        assert_eq!(run.requests, sorted.requests, "{messy:?}");
        assert_eq!(run.out(), sorted.out(), "{messy:?}");
        assert_eq!(run.final_hash, sorted.final_hash, "{messy:?}");
    }
    assert_for_each(&sorted, &base, P2, &tos(&[12, 10, 11]));
}

// REQ-CAST-003, CR 707.10d: no remaining candidate: empty result, no question, no change.
#[test]
fn req_cast_003_copy_for_each_no_candidate_cr_707_10d() {
    let base = for_each_fake();
    for cands in [vec![], tos(&[13, 14]), vec![tp(1), tp(2)]] {
        let run = drive(&base, &for_each_op(ORIGINAL, P2, &cands), &[]);
        assert!(for_each_copies(&run).is_empty(), "{cands:?}");
        assert!(run.requests.is_empty(), "{cands:?}");
        assert_unchanged(&run, &base, "no candidate");
    }
}

// REQ-CAST-003, CR 707.10d: exactly one remaining candidate is copied without a question.
#[test]
fn req_cast_003_copy_for_each_single_candidate_not_asked_cr_707_10d() {
    let base = for_each_fake();
    let run = drive(&base, &for_each_op(ORIGINAL, P2, &tos(&[12, 12, 14])), &[]);
    assert!(run.requests.is_empty());
    assert_for_each(&run, &base, P2, &tos(&[12]));
}

// REQ-CAST-003, CR 707.10d: suspending on the first or second question leaves the state as it
// was (checked by the harness at every suspension and here on the session).
#[test]
fn req_cast_003_copy_for_each_suspension_changes_nothing_cr_707_10d() {
    let base = for_each_fake();
    let op = for_each_op(ORIGINAL, P2, &tos(&[10, 11, 12]));
    let s = start(&base, &op);
    assert!(s.pending().is_some());
    assert_eq!(s.state_hash(), base.state_hash());
    assert_eq!(s.base(), &base);
    let p = pending_after(&base, &op, &[pick(to(11))]);
    assert_pick_request(&p, P2, &tos(&[10, 12]));
}

// REQ-CAST-003, CR 707.10d: the copies of a copy-for-each are controlled by the copier, whose
// candidates decide legality.
#[test]
fn req_cast_003_copy_for_each_uses_copiers_candidates_cr_707_10d() {
    let mut base = for_each_fake();
    base.slots_for.insert(
        (ORIGINAL, P1.get()),
        vec![slot(1, 1, &tos(&[10])), slot(1, 1, &tos(&[10, 11]))],
    );
    let run = drive(&base, &for_each_op(ORIGINAL, P1, &tos(&[10, 11, 12])), &[]);
    assert_for_each(&run, &base, P1, &tos(&[10]));
}

// ---------------------------------------------------------------------------------------------
// 11. change_targets (CR 115.7a-c, 115.7e, 115.8)
// ---------------------------------------------------------------------------------------------

// REQ-CAST-003, CR 115.7a: the change request: one CHOOSE_TARGETS of the chooser, may_keep_illegal
// set, per slot legal = the object's controller's candidates without the slot's current targets,
// current = the current targets, min = max = their count.
#[test]
fn req_cast_003_change_targets_request_shape_cr_115_7a() {
    let mut base = two_slot_change_fake();
    // The object's controller (P1) has a narrower table than the chooser (P2) would.
    base.slots_for.insert(
        (ORIGINAL, P1.get()),
        vec![
            slot(1, 1, &tos(&[10, 11, 12, 14])),
            slot(1, 1, &tos(&[10, 11])),
        ],
    );
    for mode in [ChangeMode::All, ChangeMode::One, ChangeMode::Any] {
        let p = pending_after(&base, &change_op(ORIGINAL, P2, mode), &[]);
        assert_eq!(p.chooser, P2, "{mode:?}");
        let (slots, may_keep_illegal) = targets_payload(&p);
        assert!(may_keep_illegal, "{mode:?}");
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].legal, tos(&[11, 12, 14]), "{mode:?}");
        assert_eq!(slots[0].current, tos(&[10]));
        assert_eq!((slots[0].min, slots[0].max), (1, 1));
        assert_eq!(slots[1].legal, tos(&[10]), "{mode:?}");
        assert_eq!(slots[1].current, tos(&[11]));
        assert_eq!((slots[1].min, slots[1].max), (1, 1));
    }
}

// REQ-CAST-003, CR 115.7a: "change the target(s)": all changed is Changed; only one changed is
// Invalid; none changed is Unchanged with no retarget.
#[test]
fn req_cast_003_change_all_cr_115_7a() {
    let base = two_slot_change_fake();
    let op = change_op(ORIGINAL, P2, ChangeMode::All);
    let run = drive(&base, &op, &[select(&[&[to(12)], &[to(10)]])]);
    assert_eq!(changed_targets(&run), vec![vec![to(12)], vec![to(10)]]);
    assert_eq!(
        mutations(&run),
        &[Call::Retarget {
            id: oid(ORIGINAL),
            targets: vec![vec![to(12)], vec![to(10)]],
        }]
    );
    assert_eq!(
        run.state.original().proposal.targets,
        vec![vec![to(12)], vec![to(10)]]
    );

    for (label, answer) in [
        ("first only", select(&[&[to(12)], &[to(11)]])),
        ("second only", select(&[&[to(10)], &[to(12)]])),
    ] {
        let rej = assert_rejected(&base, &op, &[answer], label);
        assert_invalid(&rej, label);
    }

    let run = drive(&base, &op, &[select(&[&[to(10)], &[to(11)]])]);
    assert_eq!(change_outcome(&run), ChangeOutcome::Unchanged);
    assert_unchanged(&run, &base, "none changed");
    assert!(mutations(&run).is_empty(), "no retarget");
}

// REQ-CAST-003, CR 115.7b: "change a target": one changed is Changed; two is Invalid; none is
// Unchanged.
#[test]
fn req_cast_003_change_one_cr_115_7b() {
    let base = two_slot_change_fake();
    let op = change_op(ORIGINAL, P2, ChangeMode::One);
    let run = drive(&base, &op, &[select(&[&[to(10)], &[to(12)]])]);
    assert_eq!(changed_targets(&run), vec![vec![to(10)], vec![to(12)]]);
    assert_eq!(mutations(&run).len(), 1);
    let rej = assert_rejected(&base, &op, &[select(&[&[to(12)], &[to(10)]])], "two");
    assert_invalid(&rej, "two");
    let run = drive(&base, &op, &[select(&[&[to(10)], &[to(11)]])]);
    assert_eq!(change_outcome(&run), ChangeOutcome::Unchanged);
    assert_unchanged(&run, &base, "none");
}

// REQ-CAST-003, CR 115.7c: "change any targets": one, two or none changed are all accepted.
#[test]
fn req_cast_003_change_any_cr_115_7c() {
    let base = two_slot_change_fake();
    let op = change_op(ORIGINAL, P2, ChangeMode::Any);
    for answer in [
        vec![vec![to(12)], vec![to(11)]],
        vec![vec![to(10)], vec![to(12)]],
        vec![vec![to(12)], vec![to(10)]],
        vec![vec![to(11)], vec![to(12)]],
    ] {
        let run = drive(&base, &op, &[select_vec(answer.clone())]);
        assert_eq!(changed_targets(&run), answer);
        assert_eq!(
            mutations(&run),
            &[Call::Retarget {
                id: oid(ORIGINAL),
                targets: answer.clone(),
            }]
        );
    }
    let run = drive(&base, &op, &[select(&[&[to(10)], &[to(11)]])]);
    assert_eq!(change_outcome(&run), ChangeOutcome::Unchanged);
    assert_unchanged(&run, &base, "none");
}

// REQ-CAST-003, CR 115.7a, 115.7c: a current target that is already illegal and is not changed
// stays, even when another target changes.
#[test]
fn req_cast_003_change_any_keeps_illegal_unchanged_target_cr_115_7a_115_7c() {
    let mut base = two_slot_change_fake();
    base.stack
        .iter_mut()
        .find(|v| v.id == oid(ORIGINAL))
        .expect("original")
        .proposal
        .targets = vec![vec![to(13)], vec![to(11)]];
    let op = change_op(ORIGINAL, P2, ChangeMode::Any);
    let p = pending_after(&base, &op, &[]);
    let (slots, _) = targets_payload(&p);
    assert_eq!(slots[0].current, tos(&[13]));
    assert_eq!(slots[0].legal, tos(&[10, 11, 12]));
    let run = drive(&base, &op, &[select(&[&[to(13)], &[to(12)]])]);
    assert_eq!(changed_targets(&run), vec![vec![to(13)], vec![to(12)]]);
    // One, too.
    let run = drive(
        &base,
        &change_op(ORIGINAL, P2, ChangeMode::One),
        &[select(&[&[to(13)], &[to(10)]])],
    );
    assert_eq!(changed_targets(&run), vec![vec![to(13)], vec![to(10)]]);
}

// REQ-CAST-003, CR 115.7a, R12: a new target outside the legal list, a duplicate of a current
// target, a wrong count or a wrong list count is rejected and changes nothing.
#[test]
fn req_cast_003_change_bad_new_target_rejected_cr_115_7a() {
    let mut base = FakeStack::with_original(
        plain(vec![vec![to(10), to(11)]]),
        vec![slot(1, 2, &tos(&[10, 11, 12]))],
    );
    base.change_legal = true;
    let op = change_op(ORIGINAL, P2, ChangeMode::Any);
    for (label, answer) in [
        ("outside legal", select(&[&[to(14), to(11)]])),
        ("duplicate current", select(&[&[to(11), to(11)]])),
        ("duplicate new", select(&[&[to(12), to(12)]])),
        ("fewer", select(&[&[to(10)]])),
        ("more", select(&[&[to(10), to(11), to(12)]])),
        ("two lists", select(&[&[to(10), to(11)], &[to(12)]])),
        ("no lists", select(&[])),
        ("a player", select(&[&[tp(1), to(11)]])),
    ] {
        assert_rejected(&base, &op, &[answer], label);
    }
    let run = drive(&base, &op, &[select(&[&[to(12), to(11)]])]);
    assert_eq!(changed_targets(&run), vec![vec![to(12), to(11)]]);
    assert_eq!(
        mutations(&run),
        &[Call::Retarget {
            id: oid(ORIGINAL),
            targets: vec![vec![to(12), to(11)]],
        }]
    );
}

// REQ-CAST-003, CR 115.7e: when the host says the final set is illegal, a change is Invalid and
// changes nothing; it is consulted with the final set and the changed positions.
#[test]
fn req_cast_003_change_final_set_illegal_cr_115_7e() {
    let mut base = two_slot_change_fake();
    base.change_legal = false;
    let op = change_op(ORIGINAL, P2, ChangeMode::Any);
    base.calls.reset();
    let rej = assert_rejected(
        &base,
        &op,
        &[select(&[&[to(10)], &[to(12)]])],
        "illegal set",
    );
    assert_invalid(&rej, "illegal set");
    let consulted: Vec<Call> = base
        .calls
        .get()
        .into_iter()
        .filter(|c| matches!(c, Call::TargetsChangeLegal { .. }))
        .collect();
    assert!(!consulted.is_empty(), "targets_change_legal consulted");
    for c in &consulted {
        let Call::TargetsChangeLegal {
            final_targets,
            changed,
            ..
        } = c
        else {
            unreachable!()
        };
        assert_eq!(final_targets, &vec![vec![to(10)], vec![to(12)]]);
        assert!(!changed.is_empty(), "the change is reported");
    }
    let run = drive(&base, &op, &[select(&[&[to(10)], &[to(11)]])]);
    assert_eq!(change_outcome(&run), ChangeOutcome::Unchanged);
}

// REQ-CAST-003, CR 115.7a: an object that is not on the stack is NotOnStack, with no question.
#[test]
fn req_cast_003_change_not_on_stack_cr_115_7a() {
    let base = two_slot_change_fake();
    for mode in [ChangeMode::All, ChangeMode::One, ChangeMode::Any] {
        let run = drive(&base, &change_op(NOT_ON_STACK, P2, mode), &[]);
        assert_eq!(change_outcome(&run), ChangeOutcome::NotOnStack);
        assert!(run.requests.is_empty());
        assert_unchanged(&run, &base, "not on stack");
    }
}

// REQ-CAST-003, CR 115.8, 115.7f: changing targets never changes the modes, the costs or the
// division; retarget receives only the targets.
#[test]
fn req_cast_003_change_keeps_modes_and_division_cr_115_8_115_7f() {
    let base = FakeStack::with_original(rich_proposal(), rich_slots());
    let op = change_op(ORIGINAL, P2, ChangeMode::Any);
    let run = drive(&base, &op, &[select(&[&[to(12), to(11)], &[tp(1)]])]);
    let want = vec![vec![to(12), to(11)], vec![tp(1)]];
    assert_eq!(changed_targets(&run), want);
    assert_eq!(
        mutations(&run),
        &[Call::Retarget {
            id: oid(ORIGINAL),
            targets: want.clone(),
        }]
    );
    let after = run.state.original();
    assert_eq!(after.proposal.modes, rich_proposal().modes);
    assert_eq!(after.proposal.costs, rich_proposal().costs);
    assert_eq!(after.proposal.division, rich_proposal().division);
    assert_eq!(after.proposal.targets, want);
    assert_eq!(after.controller, P1);
    assert_eq!(run.state.stack.len(), base.stack.len());
}

// ---------------------------------------------------------------------------------------------
// 12. determinism (R3)
// ---------------------------------------------------------------------------------------------

// REQ-CAST-003, CR 707.10, 707.10c, 707.10d, 115.7c: the same inputs and answers give the same
// outcome, requests and final state hash.
#[test]
fn req_cast_003_runs_are_deterministic_cr_707_10() {
    let cases: Vec<(FakeStack, Op, Vec<ChoiceResponse>)> = vec![
        (
            FakeStack::with_original(rich_proposal(), rich_slots()),
            copy_op(ORIGINAL, P2, NewTargets::MayChoose),
            vec![select(&[&[to(12), to(11)], &[tp(1)]])],
        ),
        (
            for_each_fake(),
            for_each_op(ORIGINAL, P2, &tos(&[12, 10, 11])),
            vec![pick(to(12)), pick(to(11))],
        ),
        (
            two_slot_change_fake(),
            change_op(ORIGINAL, P1, ChangeMode::Any),
            vec![select(&[&[to(12)], &[to(11)]])],
        ),
        (
            specified_fake(),
            copy_op(ORIGINAL, P1, NewTargets::Specified(to(11))),
            vec![],
        ),
    ];
    for (base, op, answers) in cases {
        let a = drive(&base, &op, &answers);
        let b = drive(&base, &op, &answers);
        assert_eq!(a, b, "{op:?}");
        assert_eq!(a.final_hash, b.final_hash);
        let replayed = fineprint_core::choice::ChoiceSession::replay(
            base.clone(),
            Box::new(procedure(op.clone())) as Proc,
            &answers,
        )
        .expect("replay");
        assert_eq!(replayed.state_hash(), a.final_hash, "{op:?}: replay hash");
    }
}

// ---------------------------------------------------------------------------------------------
// 14. 704.5e
// ---------------------------------------------------------------------------------------------

// REQ-CAST-003, CR 704.5e, 707.10a: a copy of a spell in a zone other than the stack ceases to
// exist as a state-based action; on the stack it stays (the SBA module's public API).
#[test]
fn req_cast_003_copy_of_spell_outside_the_stack_ceases_cr_704_5e() {
    use fineprint_core::zones::ZoneKind;
    use sba_support::{P1 as S1, P2 as S2, Sim, finding, obj, run_sba};
    let mut s = Sim::new();
    let gy = s.spell_copy(S1, ZoneKind::Graveyard);
    let exile = s.spell_copy(S2, ZoneKind::Exile);
    let stack = s.spell_copy(S1, ZoneKind::Stack);
    let expected = vec![finding("704.5e", obj(gy)), finding("704.5e", obj(exile))];
    assert_eq!(s.check(), expected);
    let r = run_sba(s);
    assert_eq!(r.outcome().findings, expected);
    assert_eq!(r.outcome().ceased, vec![gy, exile]);
    assert_eq!(r.after.zone_of(gy), None);
    assert_eq!(r.after.zone_of(exile), None);
    assert_eq!(r.after.zone_of(stack), Some(ZoneKind::Stack));
}

// REQ-CAST-003, CR 115.7b: within one slot of two targets, replacing one target and keeping the
// other is one change: accepted by "change a target"; the result is the answer as given (no
// re-sorting); a pure reorder of the current targets changes nothing.
#[test]
fn req_cast_003_change_one_within_a_slot_cr_115_7b() {
    let base = FakeStack::with_original(
        plain(vec![vec![to(10), to(11)]]),
        vec![slot(1, 2, &tos(&[10, 11, 12, 14]))],
    );
    let op = change_op(ORIGINAL, P2, ChangeMode::One);
    let run = drive(&base, &op, &[select(&[&[to(12), to(11)]])]);
    assert_eq!(changed_targets(&run), vec![vec![to(12), to(11)]]);
    assert_eq!(
        mutations(&run),
        &[Call::Retarget {
            id: oid(ORIGINAL),
            targets: vec![vec![to(12), to(11)]],
        }]
    );
    let run = drive(&base, &op, &[select(&[&[to(10), to(12)]])]);
    assert_eq!(changed_targets(&run), vec![vec![to(10), to(12)]]);
    // Both replaced is two changes: Invalid for "change a target".
    let rej = assert_rejected(&base, &op, &[select(&[&[to(12), to(14)]])], "both");
    assert_invalid(&rej, "both");
    // A pure reorder of the current targets changes nothing.
    let run = drive(&base, &op, &[select(&[&[to(11), to(10)]])]);
    assert_eq!(change_outcome(&run), ChangeOutcome::Unchanged);
    assert_unchanged(&run, &base, "reorder");
}
