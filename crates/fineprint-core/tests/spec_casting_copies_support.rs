// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared fake host and drivers for the spec tests of copying spells and abilities on the stack
//! and changing targets (REQ-CAST-003; CR 707.10, 707.10c-e, 707.2, 115.7a-f, 115.8). Black-box:
//! written from the work-item brief only, against the pinned public API of
//! `fineprint_core::casting` (`CopyState`, `copy_spell_or_ability`, `copy_for_each`,
//! `change_targets`).
//!
//! Each `spec_casting_copies*.rs` test file includes this file with `#[path]`. Nothing here names
//! a real card (R5): objects are bare numbers and every label is `test.*`.
//!
//! The fake host keeps every observable piece of its state in plain fields and hashes all of
//! them (its `Debug` text, built only from `Vec`, `BTreeMap` and plain values; R3), so any
//! change made by `put_copy_on_stack` or `retarget` is visible in `state_hash()`. The read-only
//! calls (`stack_object`, `target_slots`, `targets_change_legal`) are recorded in a shared
//! [`CallRecorder`] that is NOT part of the observable state.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::casting::{
    ChangeMode, ChangeOutcome, ChangeRequest, CopyForEachOutcome, CopyForEachRequest, CopyOutcome,
    CopyRequest, CopyState, CostChoice, NewTargets, Proposal, StackObjectKind, StackObjectView,
    TargetSlotSpec, change_targets, copy_for_each, copy_spell_or_ability,
};
use fineprint_core::choice::{
    ChoiceContext, ChoiceError, ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget,
    ChoiceType, Interrupt, PendingChoiceRequest, Status, TargetSlot,
};
use fineprint_core::txn::Transactional;

// ---------------------------------------------------------------------------------------------
// ids
// ---------------------------------------------------------------------------------------------

/// Player 1 (the default controller of the original).
pub const P1: PlayerId = PlayerId::new(1);
/// Player 2 (the default copier, an opponent of P1).
pub const P2: PlayerId = PlayerId::new(2);

/// The raw id `put_copy_on_stack` allocates first in a fresh fake.
pub const FIRST_COPY_ID: u64 = 100;

/// The original spell on the stack.
pub const ORIGINAL: u64 = 50;
/// A second object on the stack (below the original), an ability.
pub const OTHER_ON_STACK: u64 = 40;
/// An id that is not on the stack.
pub const NOT_ON_STACK: u64 = 77;

pub fn oid(n: u64) -> ObjectId {
    ObjectId::new(n)
}

/// `ChoiceTarget::Object` from a raw id.
pub fn to(n: u64) -> ChoiceTarget {
    ChoiceTarget::Object(oid(n))
}

/// `ChoiceTarget::Player` from a raw id.
pub fn tp(n: u64) -> ChoiceTarget {
    ChoiceTarget::Player(PlayerId::new(n))
}

/// Object targets from raw ids.
pub fn tos(ns: &[u64]) -> Vec<ChoiceTarget> {
    ns.iter().map(|&n| to(n)).collect()
}

/// A target slot spec (one instance of the word "target").
pub fn slot(min: u64, max: u64, candidates: &[ChoiceTarget]) -> TargetSlotSpec {
    TargetSlotSpec {
        distinct_groups: false,
        constraint: None,
        previous: None,
        groups: Vec::new(),
        min,
        max,
        candidates: candidates.to_vec(),
    }
}

/// The cost choice when nothing is announced.
pub fn no_choice() -> CostChoice {
    CostChoice {
        alternative: None,
        additional: Vec::new(),
        x: None,
        symbol_options: Vec::new(),
        harmonize: None,
    }
}

/// A proposal with no modes, no costs and no division.
pub fn plain(targets: Vec<Vec<ChoiceTarget>>) -> Proposal {
    Proposal {
        modes: Vec::new(),
        costs: no_choice(),
        targets,
        division: None,
    }
}

/// A stack object view.
pub fn view(
    id: u64,
    kind: StackObjectKind,
    controller: PlayerId,
    proposal: Proposal,
) -> StackObjectView {
    StackObjectView {
        id: oid(id),
        kind,
        controller,
        proposal,
    }
}

// ---------------------------------------------------------------------------------------------
// call recording
// ---------------------------------------------------------------------------------------------

/// One `CopyState` call the fake received.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    StackObject(ObjectId),
    TargetSlots {
        original: ObjectId,
        controller: PlayerId,
    },
    TargetsChangeLegal {
        original: ObjectId,
        controller: PlayerId,
        final_targets: Vec<Vec<ChoiceTarget>>,
        changed: Vec<(usize, ChoiceTarget)>,
    },
    PutCopyOnStack {
        original: ObjectId,
        controller: PlayerId,
        proposal: Proposal,
    },
    Retarget {
        id: ObjectId,
        targets: Vec<Vec<ChoiceTarget>>,
    },
}

impl Call {
    /// Whether the call may change the host (only `put_copy_on_stack` and `retarget`).
    pub fn is_mutating(&self) -> bool {
        matches!(self, Call::PutCopyOnStack { .. } | Call::Retarget { .. })
    }
}

/// Records every `CopyState` call (reads included) in call order. It is shared by every clone
/// of the fake it belongs to (the session's copies included, so it accumulates over every
/// re-run of a session) and is NOT part of the observable state: its `Debug` text is constant
/// and any two recorders compare equal.
#[derive(Clone, Default)]
pub struct CallRecorder(Arc<Mutex<Vec<Call>>>);

impl CallRecorder {
    /// The calls so far, in call order.
    pub fn get(&self) -> Vec<Call> {
        self.0.lock().expect("recorder lock").clone()
    }

    /// Empties the recorder.
    pub fn reset(&self) {
        self.0.lock().expect("recorder lock").clear();
    }

    fn push(&self, c: Call) {
        self.0.lock().expect("recorder lock").push(c);
    }
}

impl fmt::Debug for CallRecorder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CallRecorder")
    }
}

impl PartialEq for CallRecorder {
    fn eq(&self, _other: &CallRecorder) -> bool {
        true
    }
}

impl Eq for CallRecorder {}

// ---------------------------------------------------------------------------------------------
// the fake host
// ---------------------------------------------------------------------------------------------

/// The fake host of the copy procedures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakeStack {
    /// The stack, bottom first (the last element is the topmost object).
    pub stack: Vec<StackObjectView>,
    /// Per original (raw id): the target slots, legal for any controller unless
    /// [`FakeStack::slots_for`] has an entry for that controller.
    pub slots: BTreeMap<u64, Vec<TargetSlotSpec>>,
    /// Per `(original raw id, controller raw id)`: the target slots for that controller.
    pub slots_for: BTreeMap<(u64, u64), Vec<TargetSlotSpec>>,
    /// The answer of `targets_change_legal`.
    pub change_legal: bool,
    /// The next id `put_copy_on_stack` allocates.
    pub next_id: u64,
    /// The cast/activate event log: only a cast or activate procedure would write it; nothing
    /// in the `CopyState` seam does (CR 707.10, 601.2i).
    pub cast_events: Vec<String>,
    /// The mutating calls of this run (part of the state; reverted with it).
    pub mutations: Vec<Call>,
    /// The priority holder (unchanged by every copy procedure).
    pub priority: Option<PlayerId>,
    /// Every call received (shared, not observable state).
    pub calls: CallRecorder,
}

impl Default for FakeStack {
    fn default() -> FakeStack {
        FakeStack {
            stack: Vec::new(),
            slots: BTreeMap::new(),
            slots_for: BTreeMap::new(),
            change_legal: true,
            next_id: FIRST_COPY_ID,
            cast_events: Vec::new(),
            mutations: Vec::new(),
            priority: Some(P1),
            calls: CallRecorder::default(),
        }
    }
}

impl FakeStack {
    /// A fake with the original spell [`ORIGINAL`] (controlled by `P1`, proposal `p`) on top of
    /// an ability [`OTHER_ON_STACK`], and `slots` as the original's target slots.
    pub fn with_original(p: Proposal, slots: Vec<TargetSlotSpec>) -> FakeStack {
        FakeStack::with_original_kind(StackObjectKind::Spell, p, slots)
    }

    /// As [`FakeStack::with_original`] with the original's kind.
    pub fn with_original_kind(
        kind: StackObjectKind,
        p: Proposal,
        slots: Vec<TargetSlotSpec>,
    ) -> FakeStack {
        let mut f = FakeStack::default();
        f.stack.push(view(
            OTHER_ON_STACK,
            StackObjectKind::Ability,
            P2,
            plain(vec![vec![tp(1)]]),
        ));
        f.stack.push(view(ORIGINAL, kind, P1, p));
        f.slots.insert(ORIGINAL, slots);
        f
    }

    /// The stack object `id`, if on the stack.
    pub fn find(&self, id: ObjectId) -> Option<&StackObjectView> {
        self.stack.iter().find(|v| v.id == id)
    }

    /// The view of [`ORIGINAL`].
    pub fn original(&self) -> &StackObjectView {
        self.find(oid(ORIGINAL))
            .expect("the original is on the stack")
    }
}

impl Transactional for FakeStack {
    fn state_hash(&self) -> Digest {
        sha256(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.priority
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl CopyState for FakeStack {
    fn stack_object(&self, id: ObjectId) -> Option<StackObjectView> {
        self.calls.push(Call::StackObject(id));
        self.find(id).cloned()
    }

    fn target_slots(&self, original: ObjectId, controller: PlayerId) -> Vec<TargetSlotSpec> {
        self.calls.push(Call::TargetSlots {
            original,
            controller,
        });
        self.slots_for
            .get(&(original.get(), controller.get()))
            .or_else(|| self.slots.get(&original.get()))
            .cloned()
            .unwrap_or_default()
    }

    fn targets_change_legal(
        &self,
        original: ObjectId,
        controller: PlayerId,
        final_targets: &[Vec<ChoiceTarget>],
        changed: &[(usize, ChoiceTarget)],
    ) -> bool {
        self.calls.push(Call::TargetsChangeLegal {
            original,
            controller,
            final_targets: final_targets.to_vec(),
            changed: changed.to_vec(),
        });
        self.change_legal
    }

    fn put_copy_on_stack(
        &mut self,
        original: ObjectId,
        controller: PlayerId,
        proposal: &Proposal,
    ) -> ObjectId {
        let c = Call::PutCopyOnStack {
            original,
            controller,
            proposal: proposal.clone(),
        };
        self.calls.push(c.clone());
        self.mutations.push(c);
        let id = oid(self.next_id);
        self.next_id += 1;
        let kind = self
            .find(original)
            .map_or(StackObjectKind::Spell, |v| v.kind);
        self.stack.push(StackObjectView {
            id,
            kind,
            controller,
            proposal: proposal.clone(),
        });
        id
    }

    fn retarget(&mut self, id: ObjectId, targets: &[Vec<ChoiceTarget>]) {
        let c = Call::Retarget {
            id,
            targets: targets.to_vec(),
        };
        self.calls.push(c.clone());
        self.mutations.push(c);
        if let Some(v) = self.stack.iter_mut().find(|v| v.id == id) {
            v.proposal.targets = targets.to_vec();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// operations and drivers
// ---------------------------------------------------------------------------------------------

/// One procedure call of the module under test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Copy(CopyRequest),
    ForEach(CopyForEachRequest),
    Change(ChangeRequest),
}

/// The outcome of an [`Op`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    Copy(CopyOutcome),
    ForEach(CopyForEachOutcome),
    Change(ChangeOutcome),
}

/// A copy request.
pub fn copy_op(original: u64, copier: PlayerId, new_targets: NewTargets) -> Op {
    Op::Copy(CopyRequest {
        original: oid(original),
        copier,
        new_targets,
    })
}

/// A copy-for-each request.
pub fn for_each_op(original: u64, copier: PlayerId, candidates: &[ChoiceTarget]) -> Op {
    Op::ForEach(CopyForEachRequest {
        original: oid(original),
        copier,
        candidates: candidates.to_vec(),
    })
}

/// A change-targets request.
pub fn change_op(object: u64, chooser: PlayerId, mode: ChangeMode) -> Op {
    Op::Change(ChangeRequest {
        object: oid(object),
        chooser,
        mode,
    })
}

/// What one run observed: the state hash right before and after the call, and the outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observed {
    pub before: Digest,
    pub after: Digest,
    pub out: Out,
}

/// The session procedure. It calls the operation directly on the run's state and asserts (by
/// panicking) that a suspension or an error leaves the state hash exactly as it was before the
/// call (brief: "Nothing is changed in the state if a question suspends or errors").
pub fn procedure(
    op: Op,
) -> impl Fn(&mut FakeStack, &mut ChoiceContext<'_>) -> Result<Observed, Interrupt> {
    move |s: &mut FakeStack, ctx: &mut ChoiceContext<'_>| {
        let before = s.state_hash();
        let snapshot = s.clone();
        let result = match &op {
            Op::Copy(r) => copy_spell_or_ability(s, ctx, r).map(Out::Copy),
            Op::ForEach(r) => copy_for_each(s, ctx, r).map(Out::ForEach),
            Op::Change(r) => change_targets(s, ctx, r).map(Out::Change),
        };
        match result {
            Ok(out) => Ok(Observed {
                before,
                after: s.state_hash(),
                out,
            }),
            Err(e) => {
                assert_eq!(
                    s.state_hash(),
                    before,
                    "the state hash changed on {e:?} of {op:?}"
                );
                assert_eq!(*s, snapshot, "the state changed on {e:?} of {op:?}");
                Err(e)
            }
        }
    }
}

/// The boxed session procedure.
pub type Proc = Box<dyn Fn(&mut FakeStack, &mut ChoiceContext<'_>) -> Result<Observed, Interrupt>>;

/// A session over the fake.
pub type Session = ChoiceSession<FakeStack, Observed, Proc>;

/// Starts a session.
pub fn start(fake: &FakeStack, op: &Op) -> Session {
    ChoiceSession::start(fake.clone(), Box::new(procedure(op.clone())) as Proc)
        .expect("session starts")
}

/// A finished run: every request asked (in order), the final state and the observation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub requests: Vec<PendingChoiceRequest>,
    pub state: FakeStack,
    pub final_hash: Digest,
    pub observed: Observed,
}

impl Run {
    pub fn out(&self) -> &Out {
        &self.observed.out
    }
}

/// A rejected answer: its index in the answer list, the error, the request it was submitted
/// for, and the session hash right after the rejection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejected {
    pub index: usize,
    pub error: ChoiceError,
    pub pending: PendingChoiceRequest,
    pub hash_after: Digest,
    pub still_pending: Option<PendingChoiceRequest>,
}

/// Drives a session answering each pending request with the next answer. Returns the first
/// rejection (the session is then checked to be unchanged by the caller through
/// [`Rejected::still_pending`] and [`Rejected::hash_after`]). Panics if the answers run out
/// while a request is pending or remain once the procedure is done.
pub fn try_drive(
    fake: &FakeStack,
    op: &Op,
    answers: &[ChoiceResponse],
) -> Result<Run, Box<Rejected>> {
    let mut session = start(fake, op);
    let mut requests = Vec::new();
    let mut next = answers.iter().enumerate();
    loop {
        match session.status() {
            Status::Pending(p) => {
                let p = p.clone();
                // While pending, the visible state is the untouched base (REQ-NET-003).
                assert_eq!(
                    session.state_hash(),
                    fake.state_hash(),
                    "the base hash changed while request {} was pending",
                    p.request_id
                );
                let Some((i, a)) = next.next() else {
                    panic!(
                        "out of answers at request {} ({}): {:?}",
                        p.request_id, p.choice_type, p.payload
                    );
                };
                requests.push(p.clone());
                if let Err(error) = session.submit(p.request_id, a.clone()) {
                    return Err(Box::new(Rejected {
                        index: i,
                        error,
                        pending: p,
                        hash_after: session.state_hash(),
                        still_pending: session.pending().cloned(),
                    }));
                }
            }
            Status::Done { state, output } => {
                assert!(
                    next.next().is_none(),
                    "answers remain after the procedure finished with {:?}",
                    output.out
                );
                return Ok(Run {
                    requests,
                    state: state.clone(),
                    final_hash: session.state_hash(),
                    observed: output.clone(),
                });
            }
        }
    }
}

/// As [`try_drive`], panicking on a rejected answer.
pub fn drive(fake: &FakeStack, op: &Op, answers: &[ChoiceResponse]) -> Run {
    match try_drive(fake, op, answers) {
        Ok(r) => r,
        Err(rej) => panic!(
            "answer #{} rejected: {:?} (request {:?})",
            rej.index, rej.error, rej.pending.payload
        ),
    }
}

/// Drives a run whose answer `rejected_at` must be rejected, and checks that the rejection left
/// the session unchanged: the same request is still pending and the hash is the base hash.
pub fn assert_rejected(
    fake: &FakeStack,
    op: &Op,
    answers: &[ChoiceResponse],
    label: &str,
) -> Rejected {
    let rej = match try_drive(fake, op, answers) {
        Ok(run) => panic!(
            "{label}: expected a rejection, the run finished with {:?}",
            run.out()
        ),
        Err(r) => *r,
    };
    assert_eq!(
        rej.index,
        answers.len() - 1,
        "{label}: the last answer is the rejected one"
    );
    assert_eq!(
        rej.hash_after,
        fake.state_hash(),
        "{label}: hash after the rejection"
    );
    assert_eq!(
        rej.still_pending.as_ref(),
        Some(&rej.pending),
        "{label}: the request is still pending"
    );
    rej
}

/// The first (pending) request of a run of `op` with `answers` already given.
pub fn pending_after(
    fake: &FakeStack,
    op: &Op,
    answers: &[ChoiceResponse],
) -> PendingChoiceRequest {
    let s = ChoiceSession::replay(
        fake.clone(),
        Box::new(procedure(op.clone())) as Proc,
        answers,
    )
    .expect("replay succeeds");
    s.pending().cloned().expect("a request is pending")
}

/// The slots and `may_keep_illegal` of a `CHOOSE_TARGETS` request.
pub fn targets_payload(p: &PendingChoiceRequest) -> (Vec<TargetSlot>, bool) {
    assert_eq!(p.choice_type, ChoiceType::ChooseTargets, "choice type");
    match &p.payload {
        ChoicePayload::ChooseTargets {
            slots,
            may_keep_illegal,
        } => (slots.clone(), *may_keep_illegal),
        other => panic!("expected ChooseTargets, got {other:?}"),
    }
}

/// A `SELECT_TARGETS` answer.
pub fn select(t: &[&[ChoiceTarget]]) -> ChoiceResponse {
    ChoiceResponse::SelectTargets {
        targets: t.iter().map(|s| s.to_vec()).collect(),
    }
}

/// A `SELECT_TARGETS` answer from owned lists.
pub fn select_vec(t: Vec<Vec<ChoiceTarget>>) -> ChoiceResponse {
    ChoiceResponse::SelectTargets { targets: t }
}

/// A one-slot, one-target answer (a copy-for-each pick).
pub fn pick(t: ChoiceTarget) -> ChoiceResponse {
    select(&[&[t]])
}

/// Unwraps `Copied`.
pub fn copied(run: &Run) -> (ObjectId, Proposal) {
    match run.out() {
        Out::Copy(CopyOutcome::Copied { copy, proposal }) => (*copy, proposal.clone()),
        other => panic!("expected Copied, got {other:?}"),
    }
}

/// Unwraps a copy-for-each outcome.
pub fn for_each_copies(run: &Run) -> Vec<(ChoiceTarget, ObjectId)> {
    match run.out() {
        Out::ForEach(o) => o.copies.clone(),
        other => panic!("expected a copy-for-each outcome, got {other:?}"),
    }
}

/// Unwraps a change outcome.
pub fn change_outcome(run: &Run) -> ChangeOutcome {
    match run.out() {
        Out::Change(o) => o.clone(),
        other => panic!("expected a change outcome, got {other:?}"),
    }
}

/// The mutating calls of a run's final state.
pub fn mutations(run: &Run) -> &[Call] {
    &run.state.mutations
}

/// Asserts that no copy was cast or activated (CR 707.10, 601.2i, 603.2): the cast/activate
/// event log is empty and every mutating call the host received is `put_copy_on_stack` or
/// `retarget`.
pub fn assert_not_cast(run: &Run, base: &FakeStack, label: &str) {
    assert!(
        run.state.cast_events.is_empty(),
        "{label}: cast/activate events {:?}",
        run.state.cast_events
    );
    assert_eq!(run.state.cast_events, base.cast_events, "{label}");
    for c in run.state.mutations.iter().chain(base.calls.get().iter()) {
        // Every call is one of the five `CopyState` methods by construction of `Call`; the
        // only mutating ones are `put_copy_on_stack` and `retarget`.
        match c {
            Call::StackObject(_)
            | Call::TargetSlots { .. }
            | Call::TargetsChangeLegal { .. }
            | Call::PutCopyOnStack { .. }
            | Call::Retarget { .. } => {}
        }
    }
    assert!(
        run.state.mutations.iter().all(Call::is_mutating),
        "{label}: {:?}",
        run.state.mutations
    );
    assert_eq!(run.state.priority, base.priority, "{label}: priority");
}

/// Asserts a run changed nothing at all.
pub fn assert_unchanged(run: &Run, base: &FakeStack, label: &str) {
    assert_eq!(&run.state, base, "{label}: the state changed");
    assert_eq!(run.final_hash, base.state_hash(), "{label}: final hash");
    assert_eq!(
        run.observed.before, run.observed.after,
        "{label}: hash around the call"
    );
}

// ---------------------------------------------------------------------------------------------
// seeded generator (R3)
// ---------------------------------------------------------------------------------------------

/// A small deterministic xorshift generator, seeded by the test.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// A value in `0..n` (`n > 0`).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    pub fn coin(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}
