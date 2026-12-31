// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of copying spells and abilities on the stack and of changing targets:
// REQ-CAST-003 (CR 707.10, 707.10c-707.10e, 707.2, 115.7a-115.7f, 115.8, 601.2i, 603.2),
// REQ-NET-003 (CHOOSE_TARGETS with may_keep_illegal), REQ-CORE-001 (replay determinism).
// A fake host with synthetic ids only (R5).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_base::prng::Pcg64Dxsm;

use super::*;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceOptions, ChoicePayload, ChoiceResponse, ChoiceSession,
    ChoiceTarget, ChoiceType, Interrupt, PendingChoiceRequest, Status,
};
use crate::txn::Transactional;

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

fn o(n: u64) -> ObjectId {
    ObjectId::new(n)
}

fn tp(n: u64) -> ChoiceTarget {
    ChoiceTarget::Player(p(n))
}

fn to(n: u64) -> ChoiceTarget {
    ChoiceTarget::Object(o(n))
}

const ORIGINAL: u64 = 100;

/// One object on the fake stack.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    view: StackObjectView,
    /// A copy (CR 707.10), and of which original (the source link of CR 707.10b).
    copy_of: Option<ObjectId>,
}

/// The fake host. `log` records every call that reaches it; it is shared between clones and
/// is not part of the state hash.
#[derive(Clone, Debug)]
struct Host {
    stack: Vec<Entry>,
    /// Target slots per stack object, for any controller.
    slots: BTreeMap<ObjectId, Vec<TargetSlotSpec>>,
    /// Overrides per (object, controller).
    slots_for: BTreeMap<(ObjectId, PlayerId), Vec<TargetSlotSpec>>,
    combination_ok: bool,
    next_id: u64,
    log: Rc<RefCell<Vec<String>>>,
}

impl Host {
    fn new(original: StackObjectView, slots: Vec<TargetSlotSpec>) -> Host {
        let mut map = BTreeMap::new();
        map.insert(original.id, slots);
        Host {
            stack: vec![Entry {
                view: original,
                copy_of: None,
            }],
            slots: map,
            slots_for: BTreeMap::new(),
            combination_ok: true,
            next_id: 1000,
            log: Rc::new(RefCell::new(Vec::new())),
        }
    }

    fn top(&self) -> &Entry {
        self.stack.last().expect("stack")
    }

    fn entry(&self, id: ObjectId) -> &Entry {
        self.stack.iter().find(|e| e.view.id == id).expect("entry")
    }

    fn calls(&self) -> Vec<String> {
        self.log.borrow().clone()
    }

    fn record(&self, s: &str) {
        self.log.borrow_mut().push(s.to_owned());
    }
}

impl Transactional for Host {
    fn state_hash(&self) -> Digest {
        sha256(
            format!(
                "{:?}|{:?}|{:?}|{}|{}",
                self.stack, self.slots, self.slots_for, self.combination_ok, self.next_id
            )
            .as_bytes(),
        )
    }

    fn priority_player(&self) -> Option<PlayerId> {
        Some(p(1))
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl CopyState for Host {
    fn stack_object(&self, id: ObjectId) -> Option<StackObjectView> {
        self.record("stack_object");
        self.stack
            .iter()
            .find(|e| e.view.id == id)
            .map(|e| e.view.clone())
    }

    fn target_slots(&self, original: ObjectId, controller: PlayerId) -> Vec<TargetSlotSpec> {
        self.record("target_slots");
        self.slots_for
            .get(&(original, controller))
            .or_else(|| self.slots.get(&original))
            .cloned()
            .unwrap_or_default()
    }

    fn targets_change_legal(
        &self,
        _original: ObjectId,
        _controller: PlayerId,
        final_targets: &[Vec<ChoiceTarget>],
        changed: &[(usize, ChoiceTarget)],
    ) -> bool {
        self.record(&format!(
            "targets_change_legal {final_targets:?} {changed:?}"
        ));
        self.combination_ok
    }

    fn put_copy_on_stack(
        &mut self,
        original: ObjectId,
        controller: PlayerId,
        proposal: &Proposal,
    ) -> ObjectId {
        self.record("put_copy_on_stack");
        let kind = self.entry(original).view.kind;
        let id = o(self.next_id);
        self.next_id += 1;
        self.stack.push(Entry {
            view: StackObjectView {
                id,
                kind,
                controller,
                proposal: proposal.clone(),
            },
            copy_of: Some(original),
        });
        id
    }

    fn retarget(&mut self, id: ObjectId, targets: &[Vec<ChoiceTarget>]) {
        self.record("retarget");
        let e = self
            .stack
            .iter_mut()
            .find(|e| e.view.id == id)
            .expect("retarget entry");
        e.view.proposal.targets = targets.to_vec();
    }
}

fn spec(min: u64, max: u64, candidates: Vec<ChoiceTarget>) -> TargetSlotSpec {
    TargetSlotSpec {
        distinct_groups: false,
        constraint: None,
        previous: None,
        groups: Vec::new(),
        min,
        max,
        candidates,
    }
}

fn full_costs() -> CostChoice {
    CostChoice {
        alternative: Some(1),
        additional: vec![0, 2],
        x: Some(4),
        symbol_options: vec![1, 0],
        harmonize: Some(o(7)),
    }
}

fn view(kind: StackObjectKind, targets: Vec<Vec<ChoiceTarget>>) -> StackObjectView {
    StackObjectView {
        id: o(ORIGINAL),
        kind,
        controller: p(1),
        proposal: Proposal {
            modes: vec![0, 2],
            costs: full_costs(),
            targets,
            division: None,
        },
    }
}

fn with_division(mut v: StackObjectView, d: Vec<(ChoiceTarget, u64)>) -> StackObjectView {
    v.proposal.division = Some(d);
    v
}

fn copy_req(new_targets: NewTargets) -> CopyRequest {
    CopyRequest {
        original: o(ORIGINAL),
        copier: p(2),
        new_targets,
    }
}

fn select(targets: Vec<Vec<ChoiceTarget>>) -> ChoiceResponse {
    ChoiceResponse::SelectTargets { targets }
}

type Proc<O> = Box<dyn Fn(&mut Host, &mut ChoiceContext<'_>) -> Result<O, Interrupt>>;

/// A session of `copy_spell_or_ability` that also checks, inside the procedure, that a
/// suspended or failed run left the state unchanged (CR 734).
fn copy_session(
    host: &Host,
    req: CopyRequest,
) -> ChoiceSession<Host, CopyOutcome, Proc<CopyOutcome>> {
    let f: Proc<CopyOutcome> = Box::new(move |s: &mut Host, ctx: &mut ChoiceContext<'_>| {
        let before = s.state_hash();
        let out = copy_spell_or_ability(s, ctx, &req);
        if out.is_err() {
            assert_eq!(s.state_hash(), before, "a failed run changed the state");
        }
        out
    });
    ChoiceSession::start(host.clone(), f).expect("start")
}

fn copy_done(host: &Host, req: CopyRequest, answers: &[ChoiceResponse]) -> (Host, CopyOutcome) {
    let mut s = copy_session(host, req);
    for a in answers {
        let id = s.pending().expect("pending").request_id;
        s.submit(id, a.clone()).expect("submit");
    }
    match s.status() {
        Status::Done { state, output } => (state.clone(), output.clone()),
        Status::Pending(r) => panic!("unexpected pending {r:?}"),
    }
}

fn copied(out: &CopyOutcome) -> (ObjectId, Proposal) {
    match out {
        CopyOutcome::Copied { copy, proposal } => (*copy, proposal.clone()),
        other => panic!("not copied: {other:?}"),
    }
}

fn targets_of(r: &PendingChoiceRequest) -> (&Vec<crate::choice::TargetSlot>, bool) {
    match &r.payload {
        ChoicePayload::ChooseTargets {
            slots,
            may_keep_illegal,
        } => (slots, *may_keep_illegal),
        other => panic!("not CHOOSE_TARGETS: {other:?}"),
    }
}

fn mutations(calls: &[String]) -> Vec<String> {
    calls
        .iter()
        .filter(|c| !c.starts_with("stack_object") && !c.starts_with("target_slots"))
        .filter(|c| !c.starts_with("targets_change_legal"))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------------------------
// COPY_SPELL_OR_ABILITY (CR 707.10, 707.2)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-003, CR 707.10, 707.2: the copy keeps modes, costs, X and division; its controller
/// is the copier; it is a new object on top of the stack.
#[test]
fn req_cast_003_copy_preserves_decisions_and_copier_controls() {
    let v = with_division(
        view(StackObjectKind::Spell, vec![vec![to(10), to(20)]]),
        vec![(to(10), 2), (to(20), 1)],
    );
    let original = v.proposal.clone();
    let host = Host::new(v, vec![spec(1, 2, vec![to(10), to(20)])]);
    let (after, out) = copy_done(&host, copy_req(NewTargets::Keep), &[]);
    let (copy, proposal) = copied(&out);
    assert_eq!(proposal, original);
    assert_eq!(proposal.costs, full_costs());
    assert_eq!(proposal.costs.x, Some(4));
    assert_eq!(after.stack.len(), 2);
    let top = after.top();
    assert_eq!(top.view.id, copy);
    assert_ne!(copy, o(ORIGINAL));
    assert_eq!(top.view.controller, p(2));
    assert_eq!(top.view.kind, StackObjectKind::Spell);
    assert_eq!(top.view.proposal, original);
    assert_eq!(top.copy_of, Some(o(ORIGINAL)));
    // The original is untouched.
    assert_eq!(after.entry(o(ORIGINAL)).view.controller, p(1));
}

/// REQ-CAST-003, CR 707.10: a copy of an ability is an ability controlled by the copier, with
/// the original's decisions; the source link (CR 707.10b) is the host's.
#[test]
fn req_cast_003_copy_of_ability() {
    let host = Host::new(
        view(StackObjectKind::Ability, vec![vec![tp(1)]]),
        vec![spec(1, 1, vec![tp(1), tp(2)])],
    );
    let (after, out) = copy_done(&host, copy_req(NewTargets::Keep), &[]);
    let (copy, proposal) = copied(&out);
    assert_eq!(proposal.modes, vec![0, 2]);
    let top = after.entry(copy);
    assert_eq!(top.view.kind, StackObjectKind::Ability);
    assert_eq!(top.view.controller, p(2));
    assert_eq!(top.copy_of, Some(o(ORIGINAL)));
}

/// REQ-CAST-003, CR 707.10: `Keep` asks nothing and keeps targets that are illegal now.
#[test]
fn req_cast_003_keep_asks_nothing_and_keeps_illegal_targets() {
    // to(10) is no longer a candidate: an illegal target, kept anyway.
    let host = Host::new(
        view(StackObjectKind::Spell, vec![vec![to(10)]]),
        vec![spec(1, 1, vec![to(20)])],
    );
    let s = copy_session(&host, copy_req(NewTargets::Keep));
    assert!(s.pending().is_none());
    let (_, out) = copy_done(&host, copy_req(NewTargets::Keep), &[]);
    assert_eq!(copied(&out).1.targets, vec![vec![to(10)]]);
    assert!(!host.calls().iter().any(|c| c == "target_slots"));
}

/// REQ-CAST-003, CR 707.10: an original not on the stack creates nothing.
#[test]
fn req_cast_003_original_not_on_stack() {
    let host = Host::new(view(StackObjectKind::Spell, vec![]), vec![]);
    for nt in [
        NewTargets::Keep,
        NewTargets::MayChoose,
        NewTargets::Specified(tp(1)),
    ] {
        let mut req = copy_req(nt);
        req.original = o(999);
        let (after, out) = copy_done(&host, req, &[]);
        assert_eq!(
            out,
            CopyOutcome::NotCreated {
                reason: CopyRefusal::OriginalNotOnStack
            }
        );
        assert_eq!(after.state_hash(), host.state_hash());
    }
}

// ---------------------------------------------------------------------------------------------
// MayChoose (CR 707.10c, 115.7d, 115.7e)
// ---------------------------------------------------------------------------------------------

fn two_slot_host() -> Host {
    // Slot 0 held to(10), now illegal; slot 1 holds to(20), still legal.
    Host::new(
        view(StackObjectKind::Spell, vec![vec![to(10)], vec![to(20)]]),
        vec![
            spec(1, 1, vec![to(11), to(12)]),
            spec(1, 1, vec![to(21), to(20)]),
        ],
    )
}

/// REQ-CAST-003, REQ-NET-003, CR 707.10c: one CHOOSE_TARGETS request with may_keep_illegal,
/// the copier as chooser, the original as source, the original targets as `current` and as
/// the default.
#[test]
fn req_cast_003_may_choose_request_shape() {
    let host = two_slot_host();
    let s = copy_session(&host, copy_req(NewTargets::MayChoose));
    let r = s.pending().expect("pending");
    assert_eq!(r.request_id.get(), 0);
    assert_eq!(r.choice_type, ChoiceType::ChooseTargets);
    assert_eq!(r.chooser, p(2));
    assert_eq!(r.reason.cr, "CR 707.10c");
    assert_eq!(r.reason.source, Some(o(ORIGINAL)));
    assert_eq!(
        r.default_on_timeout,
        select(vec![vec![to(10)], vec![to(20)]])
    );
    assert!(matches!(r.options, ChoiceOptions::Enumerated(_)));
    let (slots, keep) = targets_of(r);
    assert!(keep);
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0].legal, vec![to(11), to(12)]);
    assert_eq!(slots[0].current, vec![to(10)]);
    assert_eq!(slots[1].legal, vec![to(20), to(21)]);
    assert_eq!((slots[1].min, slots[1].max), (1, 1));
    // Suspended: the state is the base state.
    assert_eq!(s.state_hash(), host.state_hash());
    assert!(mutations(&host.calls()).is_empty());
}

/// REQ-CAST-003, CR 707.10c, 115.7d: every target kept, even an illegal one.
#[test]
fn req_cast_003_may_choose_keep_all_even_illegal() {
    let host = two_slot_host();
    let (_, out) = copy_done(
        &host,
        copy_req(NewTargets::MayChoose),
        &[select(vec![vec![to(10)], vec![to(20)]])],
    );
    assert_eq!(copied(&out).1.targets, vec![vec![to(10)], vec![to(20)]]);
    // Nothing changed, so no combination check was needed.
    assert!(
        !host
            .calls()
            .iter()
            .any(|c| c.starts_with("targets_change_legal"))
    );
}

/// REQ-CAST-003, CR 707.10c, 115.7d, 115.7e: one target changed to a legal one; the final set
/// and the change are given to the host.
#[test]
fn req_cast_003_may_choose_change_one_to_legal() {
    let host = two_slot_host();
    let (after, out) = copy_done(
        &host,
        copy_req(NewTargets::MayChoose),
        &[select(vec![vec![to(10)], vec![to(21)]])],
    );
    let (copy, proposal) = copied(&out);
    assert_eq!(proposal.targets, vec![vec![to(10)], vec![to(21)]]);
    assert_eq!(proposal.modes, vec![0, 2]);
    assert_eq!(proposal.costs, full_costs());
    assert_eq!(after.entry(copy).view.proposal, proposal);
    // The original keeps its targets.
    assert_eq!(
        after.entry(o(ORIGINAL)).view.proposal.targets,
        vec![vec![to(10)], vec![to(20)]]
    );
    let calls = host.calls();
    assert!(calls.contains(&format!(
        "targets_change_legal {:?} {:?}",
        vec![vec![to(10)], vec![to(21)]],
        vec![(1usize, to(21))]
    )));
}

/// REQ-CAST-003, CR 707.10c, 115.7d: a new target must be legal.
#[test]
fn req_cast_003_may_choose_illegal_new_target_rejected() {
    let host = two_slot_host();
    let mut s = copy_session(&host, copy_req(NewTargets::MayChoose));
    let id = s.pending().expect("pending").request_id;
    let err = s
        .submit(id, select(vec![vec![to(30)], vec![to(20)]]))
        .expect_err("illegal");
    assert!(matches!(err, ChoiceError::Invalid { .. }));
    // A target kept in another slot is not "current" there.
    let err = s
        .submit(id, select(vec![vec![to(20)], vec![to(20)]]))
        .expect_err("illegal");
    assert!(matches!(err, ChoiceError::Invalid { .. }));
    assert_eq!(s.state_hash(), host.state_hash());
}

/// REQ-CAST-003, CR 115.7d, 115.7e: the host rejects the final set: Invalid, state unchanged.
#[test]
fn req_cast_003_may_choose_combination_rejected() {
    let mut host = two_slot_host();
    host.combination_ok = false;
    let mut s = copy_session(&host, copy_req(NewTargets::MayChoose));
    let id = s.pending().expect("pending").request_id;
    let err = s
        .submit(id, select(vec![vec![to(11)], vec![to(20)]]))
        .expect_err("rejected");
    assert!(matches!(err, ChoiceError::Invalid { request_id, .. } if request_id == id));
    assert_eq!(s.state_hash(), host.state_hash());
    assert!(mutations(&host.calls()).is_empty());
    // Keeping every target needs no combination check and succeeds.
    s.submit(id, select(vec![vec![to(10)], vec![to(20)]]))
        .expect("keep");
    assert!(matches!(s.status(), Status::Done { .. }));
}

/// REQ-CAST-003, CR 707.10c: an original without targets asks nothing.
#[test]
fn req_cast_003_may_choose_without_targets() {
    let host = Host::new(view(StackObjectKind::Spell, vec![]), vec![]);
    let (_, out) = copy_done(&host, copy_req(NewTargets::MayChoose), &[]);
    assert!(copied(&out).1.targets.is_empty());
}

/// REQ-CAST-003: a host that reports the wrong number of slots is a procedure error.
#[test]
fn req_cast_003_slot_count_mismatch_is_error() {
    let host = Host::new(
        view(StackObjectKind::Spell, vec![vec![to(10)]]),
        vec![spec(1, 1, vec![to(10)]), spec(1, 1, vec![to(20)])],
    );
    let copy = ChoiceSession::start(host.clone(), |s: &mut Host, ctx: &mut ChoiceContext<'_>| {
        copy_spell_or_ability(s, ctx, &copy_req(NewTargets::MayChoose))
    });
    assert!(matches!(copy, Err(ChoiceError::Procedure(_))));
    let change = ChoiceSession::start(host, |s: &mut Host, ctx: &mut ChoiceContext<'_>| {
        change_targets(s, ctx, &change_req(ChangeMode::Any))
    });
    assert!(matches!(change, Err(ChoiceError::Procedure(_))));
}

/// REQ-CAST-003, CR 707.10c: without a division the final targets are the answer as given; a
/// target already in the slot counts as kept wherever it stands.
#[test]
fn req_cast_003_may_choose_answer_order_kept_without_division() {
    let host = Host::new(
        view(StackObjectKind::Spell, vec![vec![to(10), to(20), to(40)]]),
        vec![spec(1, 3, vec![to(10), to(20), to(30)])],
    );
    let (_, out) = copy_done(
        &host,
        copy_req(NewTargets::MayChoose),
        &[select(vec![vec![to(30), to(20), to(10)]])],
    );
    assert_eq!(copied(&out).1.targets, vec![vec![to(30), to(20), to(10)]]);
    assert!(host.calls().contains(&format!(
        "targets_change_legal {:?} {:?}",
        vec![vec![to(30), to(20), to(10)]],
        vec![(0usize, to(30))]
    )));
}

// ---------------------------------------------------------------------------------------------
// Division (CR 115.7f, 601.2d)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-003: even without division, optional slots retain the announced counts.
#[test]
fn req_cast_003_copy_keeps_variable_target_counts() {
    let host = Host::new(
        view(StackObjectKind::Spell, vec![vec![to(10)], vec![]]),
        vec![spec(0, 2, vec![to(11), to(12)]), spec(0, 2, vec![to(13)])],
    );
    let mut s = copy_session(&host, copy_req(NewTargets::MayChoose));
    let r = s.pending().expect("pending");
    let id = r.request_id;
    let (slots, _) = targets_of(r);
    assert_eq!((slots[0].min, slots[0].max), (1, 1));
    assert_eq!((slots[1].min, slots[1].max), (0, 0));
    for bad in [
        vec![vec![], vec![]],
        vec![vec![to(11), to(12)], vec![]],
        vec![vec![], vec![to(13)]],
        vec![vec![to(99)], vec![]],
    ] {
        s.submit(id, select(bad)).expect_err("invalid replacement");
        assert_eq!(s.state_hash(), host.state_hash());
        assert_eq!(s.pending().unwrap().request_id, id);
    }
    for target in [to(10), to(11)] {
        let answer = vec![vec![target], vec![]];
        let run = || {
            copy_done(
                &host,
                copy_req(NewTargets::MayChoose),
                &[select(answer.clone())],
            )
        };
        let (first, out) = run();
        assert_eq!(copied(&out).1.targets, answer);
        assert_eq!(first.state_hash(), run().0.state_hash());
    }
}

fn division_host() -> Host {
    Host::new(
        with_division(
            view(StackObjectKind::Spell, vec![vec![to(10), to(20)]]),
            vec![(to(10), 2), (to(20), 1)],
        ),
        vec![spec(1, 3, vec![to(10), to(20), to(30), to(40)])],
    )
}

/// REQ-CAST-003, CR 115.7f: with a division, a different number of targets is Invalid.
#[test]
fn req_cast_003_division_slot_count_fixed() {
    let host = division_host();
    let mut s = copy_session(&host, copy_req(NewTargets::MayChoose));
    let id = s.pending().expect("pending").request_id;
    for bad in [vec![vec![to(30)]], vec![vec![to(10), to(20), to(30)]]] {
        let err = s.submit(id, select(bad)).expect_err("count");
        assert!(matches!(err, ChoiceError::Invalid { .. }));
    }
    assert_eq!(s.state_hash(), host.state_hash());
}

/// REQ-CAST-003, CR 115.7f: with the same count, the shares stay with their position.
#[test]
fn req_cast_003_division_shares_stay_in_position() {
    let host = division_host();
    let (_, out) = copy_done(
        &host,
        copy_req(NewTargets::MayChoose),
        &[select(vec![vec![to(40), to(20)]])],
    );
    let proposal = copied(&out).1;
    assert_eq!(proposal.targets, vec![vec![to(40), to(20)]]);
    assert_eq!(proposal.division, Some(vec![(to(40), 2), (to(20), 1)]));
    let (_, out) = copy_done(
        &host,
        copy_req(NewTargets::MayChoose),
        &[select(vec![vec![to(10), to(30)]])],
    );
    assert_eq!(
        copied(&out).1.division,
        Some(vec![(to(10), 2), (to(30), 1)])
    );
}

/// REQ-CAST-003, CR 115.7f, 115.7d: with a division, a target at another position is a change
/// of that position: allowed when legal (it takes that position's share), Invalid when illegal.
#[test]
fn req_cast_003_division_moved_target_is_a_change() {
    // to(10) is illegal now; to(20) is legal.
    let host = Host::new(
        with_division(
            view(StackObjectKind::Spell, vec![vec![to(10), to(20)]]),
            vec![(to(10), 2), (to(20), 1)],
        ),
        vec![spec(1, 3, vec![to(20), to(30), to(40)])],
    );
    let (_, out) = copy_done(
        &host,
        copy_req(NewTargets::MayChoose),
        &[select(vec![vec![to(20), to(30)]])],
    );
    let proposal = copied(&out).1;
    assert_eq!(proposal.targets, vec![vec![to(20), to(30)]]);
    assert_eq!(proposal.division, Some(vec![(to(20), 2), (to(30), 1)]));
    let mut s = copy_session(&host, copy_req(NewTargets::MayChoose));
    let id = s.pending().expect("pending").request_id;
    for bad in [vec![vec![to(20), to(10)]], vec![vec![to(30), to(10)]]] {
        let err = s.submit(id, select(bad)).expect_err("illegal move");
        assert!(matches!(err, ChoiceError::Invalid { .. }));
    }
    assert_eq!(s.state_hash(), host.state_hash());
}

/// REQ-CAST-003, CR 115.7f: a recipient in two slots cannot get two replacements, and two
/// recipients cannot merge into one.
#[test]
fn req_cast_003_division_conflicts_rejected() {
    let host = Host::new(
        with_division(
            view(StackObjectKind::Spell, vec![vec![to(10)], vec![to(10)]]),
            vec![(to(10), 3)],
        ),
        vec![
            spec(1, 1, vec![to(10), to(30)]),
            spec(1, 1, vec![to(10), to(40)]),
        ],
    );
    let mut s = copy_session(&host, copy_req(NewTargets::MayChoose));
    let id = s.pending().expect("pending").request_id;
    let err = s
        .submit(id, select(vec![vec![to(30)], vec![to(40)]]))
        .expect_err("two replacements");
    assert!(matches!(err, ChoiceError::Invalid { .. }));
    let host = Host::new(
        with_division(
            view(StackObjectKind::Spell, vec![vec![to(10)], vec![to(20)]]),
            vec![(to(10), 2), (to(20), 1)],
        ),
        vec![
            spec(1, 1, vec![to(10), to(30)]),
            spec(1, 1, vec![to(20), to(30)]),
        ],
    );
    let mut s = copy_session(&host, copy_req(NewTargets::MayChoose));
    let id = s.pending().expect("pending").request_id;
    let err = s
        .submit(id, select(vec![vec![to(30)], vec![to(30)]]))
        .expect_err("merged shares");
    assert!(matches!(err, ChoiceError::Invalid { .. }));
}

// ---------------------------------------------------------------------------------------------
// Specified (CR 707.10e)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-003, CR 707.10e: a legal specified target becomes every target; no question.
#[test]
fn req_cast_003_specified_legal_target() {
    let host = Host::new(
        view(StackObjectKind::Spell, vec![vec![to(10)], vec![tp(1)]]),
        vec![
            spec(1, 1, vec![tp(2), to(10)]),
            spec(1, 2, vec![tp(1), tp(2)]),
        ],
    );
    let (after, out) = copy_done(&host, copy_req(NewTargets::Specified(tp(2))), &[]);
    let (copy, proposal) = copied(&out);
    assert_eq!(proposal.targets, vec![vec![tp(2)], vec![tp(2)]]);
    assert_eq!(proposal.costs, full_costs());
    assert_eq!(after.entry(copy).view.controller, p(2));
}

/// REQ-CAST-003, CR 707.10e: illegal for one of two slots: no copy, nothing changes.
#[test]
fn req_cast_003_specified_illegal_in_one_slot() {
    let host = Host::new(
        view(StackObjectKind::Spell, vec![vec![to(10)], vec![tp(1)]]),
        vec![spec(1, 1, vec![to(10), to(20)]), spec(1, 1, vec![tp(1)])],
    );
    let (after, out) = copy_done(&host, copy_req(NewTargets::Specified(to(20))), &[]);
    assert_eq!(
        out,
        CopyOutcome::NotCreated {
            reason: CopyRefusal::SpecifiedTargetNotLegal
        }
    );
    assert_eq!(after.state_hash(), host.state_hash());
    assert!(mutations(&host.calls()).is_empty());
}

/// REQ-CAST-003, CR 707.10e: a slot that allows no target, a slot that needs two, or no slot
/// at all: no copy.
#[test]
fn req_cast_003_specified_unsatisfiable_slots() {
    for slots in [
        vec![spec(0, 0, vec![to(20)])],
        vec![spec(2, 2, vec![to(20), to(30)])],
        vec![],
    ] {
        let targets = slots.iter().map(|_| vec![to(10)]).collect();
        let host = Host::new(view(StackObjectKind::Spell, targets), slots);
        let (_, out) = copy_done(&host, copy_req(NewTargets::Specified(to(20))), &[]);
        assert_eq!(
            out,
            CopyOutcome::NotCreated {
                reason: CopyRefusal::SpecifiedTargetNotLegal
            }
        );
    }
}

/// REQ-CAST-003, CR 707.10e, 601.2d: a divided total goes entirely to the one target.
#[test]
fn req_cast_003_specified_with_division() {
    let host = division_host();
    let (_, out) = copy_done(&host, copy_req(NewTargets::Specified(to(30))), &[]);
    let proposal = copied(&out).1;
    assert_eq!(proposal.targets, vec![vec![to(30)]]);
    assert_eq!(proposal.division, Some(vec![(to(30), 3)]));
}

// ---------------------------------------------------------------------------------------------
// Copy for each (CR 707.10d)
// ---------------------------------------------------------------------------------------------

fn each_session(
    host: &Host,
    req: CopyForEachRequest,
) -> ChoiceSession<Host, CopyForEachOutcome, Proc<CopyForEachOutcome>> {
    let f: Proc<CopyForEachOutcome> = Box::new(move |s: &mut Host, ctx: &mut ChoiceContext<'_>| {
        let before = s.state_hash();
        let out = copy_for_each(s, ctx, &req);
        if out.is_err() {
            assert_eq!(s.state_hash(), before, "a suspended run changed the state");
        }
        out
    });
    ChoiceSession::start(host.clone(), f).expect("start")
}

fn each_req(candidates: Vec<ChoiceTarget>) -> CopyForEachRequest {
    CopyForEachRequest {
        original: o(ORIGINAL),
        copier: p(2),
        candidates,
    }
}

fn each_host() -> Host {
    // Two instances of "target"; to(20) is legal only for the first.
    Host::new(
        view(StackObjectKind::Spell, vec![vec![to(10)], vec![to(10)]]),
        vec![
            spec(1, 1, vec![tp(2), to(10), to(20), to(30)]),
            spec(1, 1, vec![tp(2), to(10), to(30)]),
        ],
    )
}

/// Drives a copy-for-each session, answering each question with `picks` in turn; returns the
/// final state, the outcome and the requests asked.
fn each_done(
    host: &Host,
    req: CopyForEachRequest,
    picks: &[ChoiceTarget],
) -> (Host, CopyForEachOutcome, Vec<PendingChoiceRequest>) {
    let mut s = each_session(host, req);
    let mut asked = Vec::new();
    for &t in picks {
        let r = s.pending().expect("pending").clone();
        assert_eq!(s.state_hash(), host.state_hash());
        s.submit(r.request_id, select(vec![vec![t]]))
            .expect("submit");
        asked.push(r);
    }
    match s.status() {
        Status::Done { state, output } => (state.clone(), output.clone(), asked),
        Status::Pending(r) => panic!("unexpected pending {r:?}"),
    }
}

/// REQ-CAST-003, CR 707.10d: legal candidates get a copy each, in the copier's order; an
/// illegal one is skipped; duplicates count once.
#[test]
fn req_cast_003_copy_for_each_order_follows_answers() {
    let host = each_host();
    let cands = vec![to(30), to(20), tp(2), to(10), to(30)];
    for order in [[to(30), tp(2), to(10)], [to(10), to(30), tp(2)]] {
        let (after, out, asked) = each_done(&host, each_req(cands.clone()), &order[..2]);
        assert_eq!(asked.len(), 2);
        let made: Vec<ChoiceTarget> = out.copies.iter().map(|(t, _)| *t).collect();
        assert_eq!(made, order.to_vec());
        // Stack order is creation order.
        let ids: Vec<ObjectId> = after.stack[1..].iter().map(|e| e.view.id).collect();
        assert_eq!(
            ids,
            out.copies.iter().map(|(_, id)| *id).collect::<Vec<_>>()
        );
        for (t, id) in &out.copies {
            let e = after.entry(*id);
            assert_eq!(e.view.proposal.targets, vec![vec![*t], vec![*t]]);
            assert_eq!(e.view.proposal.modes, vec![0, 2]);
            assert_eq!(e.view.proposal.costs, full_costs());
            assert_eq!(e.view.controller, p(2));
        }
        // The questions: CR 707.10d, the copier, one slot of exactly one, remaining ascending.
        for (i, r) in asked.iter().enumerate() {
            assert_eq!(r.request_id.get(), u64::try_from(i).unwrap());
            assert_eq!(r.reason.cr, "CR 707.10d");
            assert_eq!(r.reason.source, Some(o(ORIGINAL)));
            assert_eq!(r.chooser, p(2));
            let (slots, keep) = targets_of(r);
            assert!(!keep);
            assert_eq!(slots.len(), 1);
            assert_eq!((slots[0].min, slots[0].max), (1, 1));
        }
        assert_eq!(
            targets_of(&asked[0]).0[0].legal,
            vec![tp(2), to(10), to(30)]
        );
        let mut second = vec![tp(2), to(10), to(30)];
        second.retain(|t| *t != order[0]);
        assert_eq!(targets_of(&asked[1]).0[0].legal, second);
    }
}

/// REQ-CAST-003, CR 707.10d: a single remaining candidate needs no question; none remaining
/// gives no copies and no change.
#[test]
fn req_cast_003_copy_for_each_one_or_none() {
    let host = each_host();
    let (after, out, _) = each_done(&host, each_req(vec![to(20), to(30)]), &[]);
    assert_eq!(out.copies.len(), 1);
    assert_eq!(out.copies[0].0, to(30));
    assert_eq!(after.stack.len(), 2);
    let (after, out, _) = each_done(&host, each_req(vec![to(20), to(99)]), &[]);
    assert!(out.copies.is_empty());
    assert_eq!(after.state_hash(), host.state_hash());
    let mut gone = each_req(vec![to(30)]);
    gone.original = o(999);
    let (after, out, _) = each_done(&host, gone, &[]);
    assert!(out.copies.is_empty());
    assert_eq!(after.state_hash(), host.state_hash());
}

/// REQ-CAST-003, CR 707.10d: an invalid order answer is rejected with the state unchanged.
#[test]
fn req_cast_003_copy_for_each_invalid_answer() {
    let host = each_host();
    let mut s = each_session(&host, each_req(vec![to(10), to(30)]));
    let id = s.pending().expect("pending").request_id;
    for bad in [vec![vec![to(20)]], vec![vec![to(10), to(30)]], vec![vec![]]] {
        let err = s.submit(id, select(bad)).expect_err("invalid");
        assert!(matches!(err, ChoiceError::Invalid { .. }));
    }
    assert_eq!(s.state_hash(), host.state_hash());
}

// ---------------------------------------------------------------------------------------------
// CHANGE_TARGETS (CR 115.7a-115.7c, 115.7e, 115.7f, 115.8)
// ---------------------------------------------------------------------------------------------

fn change_req(mode: ChangeMode) -> ChangeRequest {
    ChangeRequest {
        object: o(ORIGINAL),
        chooser: p(2),
        mode,
    }
}

fn change_session(
    host: &Host,
    req: ChangeRequest,
) -> ChoiceSession<Host, ChangeOutcome, Proc<ChangeOutcome>> {
    let f: Proc<ChangeOutcome> = Box::new(move |s: &mut Host, ctx: &mut ChoiceContext<'_>| {
        let before = s.state_hash();
        let out = change_targets(s, ctx, &req);
        if out.is_err() {
            assert_eq!(s.state_hash(), before, "a failed run changed the state");
        }
        out
    });
    ChoiceSession::start(host.clone(), f).expect("start")
}

fn change_host() -> Host {
    // to(20) is an illegal target now (not a candidate).
    let mut host = Host::new(
        view(StackObjectKind::Spell, vec![vec![to(10)], vec![to(20)]]),
        vec![
            spec(1, 1, vec![to(10), to(11)]),
            spec(1, 1, vec![to(21), to(22)]),
        ],
    );
    // The legality is judged for the object's controller, not the chooser.
    host.slots_for.insert(
        (o(ORIGINAL), p(2)),
        vec![spec(1, 1, vec![]), spec(1, 1, vec![])],
    );
    host
}

fn change_result(
    host: &Host,
    mode: ChangeMode,
    answer: Vec<Vec<ChoiceTarget>>,
) -> Result<(Host, ChangeOutcome), ChoiceError> {
    let mut s = change_session(host, change_req(mode));
    let id = s.pending().expect("pending").request_id;
    s.submit(id, select(answer))?;
    match s.status() {
        Status::Done { state, output } => Ok((state.clone(), output.clone())),
        Status::Pending(r) => panic!("unexpected pending {r:?}"),
    }
}

/// REQ-CAST-003, REQ-NET-003, CR 115.7a-115.7c: the request: chooser, CR by mode, legal =
/// other legal targets, counts fixed, may_keep_illegal, default unchanged.
#[test]
fn req_cast_003_change_targets_request_shape() {
    let host = change_host();
    for (mode, cr) in [
        (ChangeMode::All, "CR 115.7a"),
        (ChangeMode::One, "CR 115.7b"),
        (ChangeMode::Any, "CR 115.7c"),
    ] {
        let s = change_session(&host, change_req(mode));
        let r = s.pending().expect("pending");
        assert_eq!(r.reason.cr, cr);
        assert_eq!(r.chooser, p(2));
        assert_eq!(r.reason.source, Some(o(ORIGINAL)));
        assert_eq!(r.choice_type, ChoiceType::ChooseTargets);
        assert_eq!(
            r.default_on_timeout,
            select(vec![vec![to(10)], vec![to(20)]])
        );
        let (slots, keep) = targets_of(r);
        assert!(keep);
        assert_eq!(slots[0].legal, vec![to(11)]);
        assert_eq!(slots[0].current, vec![to(10)]);
        assert_eq!(slots[1].legal, vec![to(21), to(22)]);
        assert_eq!((slots[0].min, slots[0].max), (1, 1));
    }
}

/// REQ-CAST-003, CR 115.7a: all or none: changing only one of two is Invalid.
#[test]
fn req_cast_003_change_targets_all_or_none() {
    let host = change_host();
    let err = change_result(&host, ChangeMode::All, vec![vec![to(11)], vec![to(20)]])
        .expect_err("only one");
    assert!(matches!(err, ChoiceError::Invalid { .. }));
    let (after, out) =
        change_result(&host, ChangeMode::All, vec![vec![to(11)], vec![to(22)]]).expect("all");
    assert_eq!(
        out,
        ChangeOutcome::Changed {
            targets: vec![vec![to(11)], vec![to(22)]]
        }
    );
    assert_eq!(
        after.entry(o(ORIGINAL)).view.proposal.targets,
        vec![vec![to(11)], vec![to(22)]]
    );
    // The modes and costs are not touched (CR 115.8).
    assert_eq!(after.entry(o(ORIGINAL)).view.proposal.modes, vec![0, 2]);
    let (_, out) =
        change_result(&host, ChangeMode::All, vec![vec![to(10)], vec![to(20)]]).expect("none");
    assert_eq!(out, ChangeOutcome::Unchanged);
}

/// REQ-CAST-003, CR 115.7b: at most one target changes.
#[test]
fn req_cast_003_change_targets_one() {
    let host = change_host();
    let err =
        change_result(&host, ChangeMode::One, vec![vec![to(11)], vec![to(21)]]).expect_err("two");
    assert!(matches!(err, ChoiceError::Invalid { .. }));
    let (after, out) =
        change_result(&host, ChangeMode::One, vec![vec![to(11)], vec![to(20)]]).expect("one");
    assert_eq!(
        out,
        ChangeOutcome::Changed {
            targets: vec![vec![to(11)], vec![to(20)]]
        }
    );
    // CR 115.7a: the unchanged illegal target stays.
    assert_eq!(
        after.entry(o(ORIGINAL)).view.proposal.targets[1],
        vec![to(20)]
    );
}

/// REQ-CAST-003, CR 115.7c, 115.7a: any number; unchanged illegal targets remain.
#[test]
fn req_cast_003_change_targets_any() {
    let host = change_host();
    let (_, out) =
        change_result(&host, ChangeMode::Any, vec![vec![to(11)], vec![to(21)]]).expect("both");
    assert_eq!(
        out,
        ChangeOutcome::Changed {
            targets: vec![vec![to(11)], vec![to(21)]]
        }
    );
    let (_, out) =
        change_result(&host, ChangeMode::Any, vec![vec![to(10)], vec![to(22)]]).expect("one");
    assert_eq!(
        out,
        ChangeOutcome::Changed {
            targets: vec![vec![to(10)], vec![to(22)]]
        }
    );
    // A new target must be another legal target.
    let err = change_result(&host, ChangeMode::Any, vec![vec![to(30)], vec![to(20)]])
        .expect_err("illegal");
    assert!(matches!(err, ChoiceError::Invalid { .. }));
}

/// REQ-CAST-003, CR 115.7a: nothing changed: `Unchanged` and no `retarget` call.
#[test]
fn req_cast_003_change_targets_unchanged_no_retarget() {
    let host = change_host();
    let (after, out) =
        change_result(&host, ChangeMode::Any, vec![vec![to(10)], vec![to(20)]]).expect("keep");
    assert_eq!(out, ChangeOutcome::Unchanged);
    assert_eq!(after.state_hash(), host.state_hash());
    assert!(mutations(&host.calls()).is_empty());
}

/// REQ-CAST-003, CR 115.7a: not on the stack; no targets at all asks nothing.
#[test]
fn req_cast_003_change_targets_not_on_stack_or_no_targets() {
    let host = change_host();
    let mut req = change_req(ChangeMode::All);
    req.object = o(999);
    let s = change_session(&host, req);
    assert!(matches!(
        s.status(),
        Status::Done {
            output: ChangeOutcome::NotOnStack,
            ..
        }
    ));
    let host = Host::new(
        view(StackObjectKind::Spell, vec![vec![]]),
        vec![spec(0, 1, vec![to(1)])],
    );
    let s = change_session(&host, change_req(ChangeMode::Any));
    assert!(matches!(
        s.status(),
        Status::Done {
            output: ChangeOutcome::Unchanged,
            ..
        }
    ));
}

/// REQ-CAST-003, CR 115.7e: the host rejects the final set: Invalid, no retarget.
#[test]
fn req_cast_003_change_targets_combination_rejected() {
    let mut host = change_host();
    host.combination_ok = false;
    let err = change_result(&host, ChangeMode::Any, vec![vec![to(11)], vec![to(20)]])
        .expect_err("rejected");
    assert!(matches!(err, ChoiceError::Invalid { .. }));
    assert!(mutations(&host.calls()).is_empty());
}

/// REQ-CAST-003, CR 115.7f: with a division, positions are kept and a kept target cannot move.
#[test]
fn req_cast_003_change_targets_with_division() {
    let host = division_host();
    let (after, out) =
        change_result(&host, ChangeMode::Any, vec![vec![to(30), to(20)]]).expect("position");
    assert_eq!(
        out,
        ChangeOutcome::Changed {
            targets: vec![vec![to(30), to(20)]]
        }
    );
    // The division is not touched by the procedure.
    assert_eq!(
        after.entry(o(ORIGINAL)).view.proposal.division,
        Some(vec![(to(10), 2), (to(20), 1)])
    );
    let err = change_result(&host, ChangeMode::Any, vec![vec![to(20), to(10)]]).expect_err("moved");
    assert!(matches!(err, ChoiceError::Invalid { .. }));
}

// ---------------------------------------------------------------------------------------------
// The host sees no cast or activation (CR 707.10, 601.2i, 603.2)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-003, CR 707.10, 601.2i, 603.2: only reads, `put_copy_on_stack` and `retarget`
/// reach the host: a copy is never cast or activated.
#[test]
fn req_cast_003_only_copy_and_retarget_reach_host() {
    let host = two_slot_host();
    let _ = copy_done(&host, copy_req(NewTargets::Keep), &[]);
    let _ = copy_done(
        &host,
        copy_req(NewTargets::MayChoose),
        &[select(vec![vec![to(11)], vec![to(21)]])],
    );
    let _ = copy_done(&host, copy_req(NewTargets::Specified(to(21))), &[]);
    let each = each_host();
    let _ = each_done(&each, each_req(vec![to(10), to(30)]), &[to(30)]);
    let ch = change_host();
    let _ = change_result(&ch, ChangeMode::Any, vec![vec![to(11)], vec![to(20)]]);
    for calls in [host.calls(), each.calls(), ch.calls()] {
        for c in mutations(&calls) {
            assert!(
                c == "put_copy_on_stack" || c == "retarget",
                "unexpected host call {c}"
            );
        }
    }
    assert!(mutations(&ch.calls()).contains(&"retarget".to_owned()));
    assert!(mutations(&host.calls()).contains(&"put_copy_on_stack".to_owned()));
    assert!(mutations(&each.calls()).contains(&"put_copy_on_stack".to_owned()));
}

/// REQ-CAST-003, REQ-CORE-001: a replayed session gives the identical state and outcome.
#[test]
fn req_cast_003_replay_is_deterministic() {
    let host = each_host();
    let a = each_done(
        &host,
        each_req(vec![to(30), tp(2), to(10)]),
        &[to(10), tp(2)],
    );
    let b = each_done(
        &host,
        each_req(vec![to(10), to(30), tp(2)]),
        &[to(10), tp(2)],
    );
    assert_eq!(a.0.state_hash(), b.0.state_hash());
    assert_eq!(a.1, b.1);
    assert_eq!(a.2, b.2);
}

// ---------------------------------------------------------------------------------------------
// Property tests (REQ-CAST-003, REQ-CORE-001, REQ-CORE-005)
// ---------------------------------------------------------------------------------------------

fn bounded(rng: &mut Pcg64Dxsm, n: u64) -> u64 {
    if n == 0 { 0 } else { rng.next_u64() % n }
}

const POOL: [u64; 7] = [1, 2, 10, 20, 30, 40, 50];

fn pool_target(i: u64) -> ChoiceTarget {
    let n = POOL[usize::try_from(i).unwrap_or(0) % POOL.len()];
    if n < 10 { tp(n) } else { to(n) }
}

fn random_targets(rng: &mut Pcg64Dxsm, max: u64) -> Vec<ChoiceTarget> {
    let n = bounded(rng, max + 1);
    (0..n).map(|_| pool_target(bounded(rng, 7))).collect()
}

fn random_host(rng: &mut Pcg64Dxsm) -> Host {
    let n_slots = bounded(rng, 3);
    let slots: Vec<TargetSlotSpec> = (0..n_slots)
        .map(|_| {
            let mut c = random_targets(rng, 6);
            c.sort_unstable();
            c.dedup();
            let min = bounded(rng, 3);
            let max = min + bounded(rng, 2);
            spec(min, max, c)
        })
        .collect();
    let targets = slots.iter().map(|_| vec![to(10)]).collect();
    Host::new(view(StackObjectKind::Spell, targets), slots)
}

/// REQ-CAST-003, CR 707.10d: (a) no copy has a target outside a slot's candidates;
/// (c) duplicates and order of the candidate list do not change the result.
#[test]
fn req_cast_003_property_copy_for_each() {
    let mut rng = Pcg64Dxsm::from_u64_seed(0x0066_0001);
    for _ in 0..300 {
        let host = random_host(&mut rng);
        let cands = random_targets(&mut rng, 8);
        let mut shuffled = cands.clone();
        let extra: Vec<ChoiceTarget> = cands
            .iter()
            .copied()
            .filter(|_| bounded(&mut rng, 2) == 0)
            .collect();
        shuffled.extend(extra);
        rng.shuffle(&mut shuffled);
        let run = |c: Vec<ChoiceTarget>| {
            let mut s = each_session(&host, each_req(c));
            while let Some(r) = s.pending() {
                assert_eq!(s.state_hash(), host.state_hash());
                let id = r.request_id;
                s.submit_default(id).expect("default");
            }
            match s.status() {
                Status::Done { state, output } => (output.clone(), state.clone()),
                Status::Pending(_) => unreachable!(),
            }
        };
        let (out1, state1) = run(cands.clone());
        let (out2, state2) = run(shuffled);
        assert_eq!(state1.state_hash(), state2.state_hash());
        assert_eq!(out1, out2);
        let specs = &host.slots[&o(ORIGINAL)];
        for (t, id) in &out1.copies {
            let e = state1.entry(*id);
            assert_eq!(e.view.proposal.targets.len(), specs.len());
            for (slot, s) in e.view.proposal.targets.iter().zip(specs) {
                assert_eq!(slot, &vec![*t]);
                assert!(s.candidates.contains(t));
            }
        }
        if out1.copies.is_empty() {
            assert_eq!(state1.state_hash(), host.state_hash());
        }
    }
}

/// REQ-CAST-003, REQ-CORE-005: (b) a suspended or rejected run leaves the state unchanged;
/// random answers either finish or are rejected, never panic.
#[test]
fn req_cast_003_property_rollback_and_suspension() {
    let mut rng = Pcg64Dxsm::from_u64_seed(0x0066_0002);
    for _ in 0..300 {
        let mut host = random_host(&mut rng);
        host.combination_ok = bounded(&mut rng, 2) == 0;
        if bounded(&mut rng, 2) == 0 {
            host.stack[0].view.proposal.division = Some(vec![(to(10), 2)]);
        }
        let base = host.state_hash();
        let random_answer = |rng: &mut Pcg64Dxsm, r: &PendingChoiceRequest| {
            let n = targets_of(r).0.len();
            select((0..n).map(|_| random_targets(rng, 2)).collect())
        };
        let mut s = copy_session(&host, copy_req(NewTargets::MayChoose));
        if let Some(r) = s.pending().cloned() {
            assert_eq!(s.state_hash(), base);
            let a = random_answer(&mut rng, &r);
            if s.submit(r.request_id, a).is_err() {
                assert_eq!(s.state_hash(), base);
                assert!(s.pending().is_some());
            }
        }
        let mode = [ChangeMode::All, ChangeMode::One, ChangeMode::Any]
            [usize::try_from(bounded(&mut rng, 3)).unwrap_or(0)];
        let mut s = change_session(&host, change_req(mode));
        if let Some(r) = s.pending().cloned() {
            assert_eq!(s.state_hash(), base);
            let a = random_answer(&mut rng, &r);
            if s.submit(r.request_id, a).is_err() {
                assert_eq!(s.state_hash(), base);
            } else if let Status::Done {
                output: ChangeOutcome::Unchanged,
                state,
            } = s.status()
            {
                assert_eq!(state.state_hash(), base);
            }
        }
    }
}

/// REQ-CAST-003: the auto-default context drives a MayChoose copy to the unchanged targets.
#[test]
fn req_cast_003_auto_default_keeps_targets() {
    let mut host = two_slot_host();
    let mut ctx = ChoiceContext::auto_default();
    let out = copy_spell_or_ability(&mut host, &mut ctx, &copy_req(NewTargets::MayChoose))
        .expect("copied");
    assert_eq!(copied(&out).1.targets, vec![vec![to(10)], vec![to(20)]]);
    let mut ctx = ChoiceContext::auto_default();
    let out = change_targets(&mut host, &mut ctx, &change_req(ChangeMode::All)).expect("kept");
    assert_eq!(out, ChangeOutcome::Unchanged);
}

/// REQ-CAST-003. CR 115.7a. No alternative means no prompt and no
/// replacement. Otherwise an unchanged target is not an answer.
#[test]
fn req_cast_003_stack_targets_mandatory_failure_and_replay() {
    for available in [false, true] {
        let mut candidates = vec![to(10)];
        if available {
            candidates.extend([to(11), to(12)]);
        }
        let base = Host::new(
            view(StackObjectKind::Spell, vec![vec![to(10)]]),
            vec![spec(1, 1, candidates)],
        );
        let start = || {
            ChoiceSession::start(base.clone(), |s: &mut Host, ctx: &mut ChoiceContext<'_>| {
                super::change_targets_with_requirement(
                    s,
                    ctx,
                    &change_req(ChangeMode::One),
                    true,
                    None,
                )
            })
            .unwrap()
        };
        let mut session = start();
        if available {
            let request = session.pending().unwrap().clone();
            assert!(request.validate(&select(vec![vec![to(10)]])).is_err());
            let mut replay = start();
            assert_eq!(replay.pending(), Some(&request));
            for s in [&mut session, &mut replay] {
                s.submit(request.request_id, select(vec![vec![to(12)]]))
                    .unwrap();
                let Status::Done { output, .. } = s.status() else {
                    panic!("unexpected prompt")
                };
                assert_eq!(
                    output,
                    &ChangeOutcome::Changed {
                        targets: vec![vec![to(12)]]
                    }
                );
            }
        } else {
            assert!(matches!(
                session.status(),
                Status::Done {
                    output: ChangeOutcome::Unchanged,
                    ..
                }
            ));
        }
    }
}
