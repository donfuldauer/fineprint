// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of resolution (REQ-CAST-002; CR 608) against a scripted fake host. Synthetic ids
//! only (R5).

use std::cell::RefCell;
use std::collections::BTreeMap;

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::effect::Instruction;

use super::*;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceResponse, ChoiceSession, ChoiceTarget, Interrupt, Status,
};
use crate::triggers::{PendingTrigger, TriggerOrigin, ask_optional_trigger};
use crate::txn::Transactional;

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

fn o(n: u64) -> ObjectId {
    ObjectId::new(n)
}

fn rec(slot: u32, target: ChoiceTarget) -> TargetRecord {
    TargetRecord { slot, target }
}

fn obj(slot: u32, n: u64) -> TargetRecord {
    rec(slot, ChoiceTarget::Object(o(n)))
}

/// A query the resolver made of the host.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Query {
    SourceZone,
    TargetZone(TargetRecord),
    TargetMatches(TargetRecord, SourceView),
    InterveningIf(SourceView),
}

/// A host action the resolver performed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Exec {
        index: usize,
        entry: ObjectId,
        targets: TargetCheck,
        source: SourceView,
    },
    Remove(ObjectId),
    Move(ObjectId, SpellDestination),
    Enter(ObjectId, EntryMode),
    Merge(ObjectId, ObjectId),
}

/// The scripted fake host: a Vec stack (last = top), scripted query answers and recorded calls.
#[derive(Clone, Debug)]
struct Fake {
    stack: Vec<StackEntry>,
    /// Stack ids that `stack_entry` does not know (host bug).
    unknown: Vec<ObjectId>,
    source_in_zone: bool,
    out_of_zone: Vec<TargetRecord>,
    /// Targets that no longer match under any source view.
    mismatch: Vec<TargetRecord>,
    /// Targets that match only with the source's last known information.
    match_only_lki: Vec<TargetRecord>,
    if_holds: bool,
    can_enter: bool,
    /// The instruction index whose hook asks a yes/no question (and fails on No).
    ask_at: Option<usize>,
    /// The instruction index whose hook takes the object off the stack.
    leave_at: Option<usize>,
    /// The instruction index whose hook moves the source out of its zone.
    source_leaves_at: Option<usize>,
    /// The instruction index whose hook fails with an error (after logging).
    fail_at: Option<usize>,
    /// Whether the merge hook asks a yes/no question.
    merge_asks: bool,
    log: Vec<Call>,
    queries: RefCell<Vec<Query>>,
}

impl Fake {
    fn new(stack: Vec<StackEntry>) -> Fake {
        Fake {
            stack,
            unknown: Vec::new(),
            source_in_zone: true,
            out_of_zone: Vec::new(),
            mismatch: Vec::new(),
            match_only_lki: Vec::new(),
            if_holds: true,
            can_enter: true,
            ask_at: None,
            leave_at: None,
            source_leaves_at: None,
            fail_at: None,
            merge_asks: false,
            log: Vec::new(),
            queries: RefCell::new(Vec::new()),
        }
    }

    fn queries(&self) -> Vec<Query> {
        self.queries.borrow().clone()
    }

    fn query(&self, q: Query) {
        self.queries.borrow_mut().push(q);
    }

    fn take_off_stack(&mut self, id: ObjectId) {
        self.stack.retain(|e| e.id != id);
    }

    fn execs(&self) -> Vec<usize> {
        self.log
            .iter()
            .filter_map(|c| match c {
                Call::Exec { index, .. } => Some(*index),
                _ => None,
            })
            .collect()
    }

    fn non_exec(&self) -> Vec<Call> {
        self.log
            .iter()
            .filter(|c| !matches!(c, Call::Exec { .. }))
            .cloned()
            .collect()
    }
}

/// A yes/no question asked from inside a hook (CR 608.2d), in the shape of the optional-trigger
/// request.
fn ask_yes_no(ctx: &mut ChoiceContext<'_>, chooser: PlayerId) -> Result<bool, Interrupt> {
    let question = trigger(chooser, None, true);
    ask_optional_trigger(ctx, &question)
}

impl Transactional for Fake {
    fn state_hash(&self) -> Digest {
        // The query log is bookkeeping of the fake, not state.
        let mut c = self.clone();
        c.queries = RefCell::new(Vec::new());
        sha256(format!("{c:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        None
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl ResolveState for Fake {
    fn stack_top(&self) -> Option<ObjectId> {
        self.stack.last().map(|e| e.id)
    }

    fn stack_entry(&self, id: ObjectId) -> Option<StackEntry> {
        if self.unknown.contains(&id) {
            return None;
        }
        self.stack.iter().find(|e| e.id == id).cloned()
    }

    fn source_in_original_zone(&self, entry: &StackEntry) -> bool {
        assert!(entry.source.is_some(), "asked only when there is a source");
        self.query(Query::SourceZone);
        self.source_in_zone
    }

    fn target_in_original_zone(&self, _entry: &StackEntry, target: &TargetRecord) -> bool {
        self.query(Query::TargetZone(*target));
        !self.out_of_zone.contains(target)
    }

    fn target_still_matches(
        &self,
        _entry: &StackEntry,
        target: &TargetRecord,
        source: SourceView,
    ) -> bool {
        assert!(
            !self.out_of_zone.contains(target),
            "asked only for a target in its original zone"
        );
        self.query(Query::TargetMatches(*target, source));
        if self.mismatch.contains(target) {
            return false;
        }
        if self.match_only_lki.contains(target) {
            return source == SourceView::LastKnown;
        }
        true
    }

    fn intervening_if_holds(&self, entry: &StackEntry, source: SourceView) -> bool {
        assert!(matches!(entry.kind, EntryKind::Triggered(_)));
        assert!(entry.has_intervening_if);
        self.query(Query::InterveningIf(source));
        self.if_holds
    }

    fn execute_instruction(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        entry: &StackEntry,
        index: usize,
        targets: &TargetCheck,
        source: SourceView,
    ) -> Result<(), Interrupt> {
        self.log.push(Call::Exec {
            index,
            entry: entry.id,
            targets: targets.clone(),
            source,
        });
        if self.fail_at == Some(index) {
            return Err(Interrupt::Error(ChoiceError::Procedure(
                "scripted failure".to_owned(),
            )));
        }
        if self.ask_at == Some(index) && !ask_yes_no(ctx, entry.controller)? {
            return Err(Interrupt::Error(ChoiceError::Procedure(
                "scripted refusal".to_owned(),
            )));
        }
        if self.leave_at == Some(index) {
            self.take_off_stack(entry.id);
        }
        if self.source_leaves_at == Some(index) {
            self.source_in_zone = false;
        }
        Ok(())
    }

    fn remove_ability(&mut self, id: ObjectId) {
        self.log.push(Call::Remove(id));
        self.take_off_stack(id);
    }

    fn move_spell(&mut self, id: ObjectId, to: SpellDestination) {
        self.log.push(Call::Move(id, to));
        self.take_off_stack(id);
    }

    fn enter_battlefield(&mut self, id: ObjectId, mode: EntryMode) -> bool {
        self.log.push(Call::Enter(id, mode));
        if self.can_enter {
            self.take_off_stack(id);
        }
        self.can_enter
    }

    fn merge_with(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        spell: ObjectId,
        target: ObjectId,
    ) -> Result<(), Interrupt> {
        if self.merge_asks {
            // CR 702.140c: over or under.
            ask_yes_no(ctx, p(1))?;
        }
        self.log.push(Call::Merge(spell, target));
        self.take_off_stack(spell);
        Ok(())
    }
}

/// A minimal host that keeps the default `execute_instruction`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Minimal {
    stack: Vec<StackEntry>,
    removed: Vec<ObjectId>,
}

impl Transactional for Minimal {
    fn state_hash(&self) -> Digest {
        sha256(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        None
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl ResolveState for Minimal {
    fn stack_top(&self) -> Option<ObjectId> {
        self.stack.last().map(|e| e.id)
    }

    fn stack_entry(&self, id: ObjectId) -> Option<StackEntry> {
        self.stack.iter().find(|e| e.id == id).cloned()
    }

    fn source_in_original_zone(&self, _entry: &StackEntry) -> bool {
        true
    }

    fn target_in_original_zone(&self, _entry: &StackEntry, _target: &TargetRecord) -> bool {
        true
    }

    fn target_still_matches(
        &self,
        _entry: &StackEntry,
        _target: &TargetRecord,
        _source: SourceView,
    ) -> bool {
        true
    }

    fn intervening_if_holds(&self, _entry: &StackEntry, _source: SourceView) -> bool {
        true
    }

    fn remove_ability(&mut self, id: ObjectId) {
        self.removed.push(id);
        self.stack.retain(|e| e.id != id);
    }

    fn move_spell(&mut self, _id: ObjectId, _to: SpellDestination) {}

    fn enter_battlefield(&mut self, _id: ObjectId, _mode: EntryMode) -> bool {
        true
    }

    fn merge_with(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        _spell: ObjectId,
        _target: ObjectId,
    ) -> Result<(), Interrupt> {
        Ok(())
    }
}

fn instructions(n: usize) -> Vec<Instruction> {
    (0..n)
        .map(|i| match i % 3 {
            0 => Instruction::Populate,
            1 => Instruction::Venture,
            _ => Instruction::RingTempts,
        })
        .collect()
}

fn trigger(controller: PlayerId, source: Option<ObjectId>, optional: bool) -> PendingTrigger {
    PendingTrigger {
        snapshot: None,
        occurrences: Vec::new(),
        origin: TriggerOrigin::Event,
        controller,
        source,
        ability_id: "test.trigger_ability".to_owned(),
        bindings: BTreeMap::new(),
        optional,
        responds_to_trigger: false,
        targets: Vec::new(),
        modes: None,
    }
}

fn spell(id: u64, facts: SpellFacts, targets: Vec<TargetRecord>, n: usize) -> StackEntry {
    StackEntry {
        id: o(id),
        controller: p(1),
        owner: p(2),
        source: None,
        kind: EntryKind::Spell(facts),
        targets,
        has_intervening_if: false,
        instructions: instructions(n),
    }
}

fn activated(id: u64, source: u64, targets: Vec<TargetRecord>, n: usize) -> StackEntry {
    StackEntry {
        id: o(id),
        controller: p(1),
        owner: p(1),
        source: Some(o(source)),
        kind: EntryKind::Activated,
        targets,
        has_intervening_if: false,
        instructions: instructions(n),
    }
}

fn triggered(
    id: u64,
    optional: bool,
    has_if: bool,
    targets: Vec<TargetRecord>,
    n: usize,
) -> StackEntry {
    StackEntry {
        id: o(id),
        controller: p(1),
        owner: p(1),
        source: Some(o(900)),
        kind: EntryKind::Triggered(trigger(p(1), Some(o(900)), optional)),
        targets,
        has_intervening_if: has_if,
        instructions: instructions(n),
    }
}

/// Runs `resolve_top` once on `fake` with a context that answers every ask with its default.
fn run_default(fake: &mut Fake) -> Result<ResolveOutcome, Interrupt> {
    let mut ctx = ChoiceContext::auto_default();
    resolve_top(fake, &mut ctx)
}

/// The session procedure: `resolve_top`, asserting that an interrupted run leaves its own
/// state unchanged (REQ-NET-003).
fn checked(s: &mut Fake, ctx: &mut ChoiceContext<'_>) -> Result<ResolveOutcome, Interrupt> {
    let before = s.state_hash();
    let result = resolve_top(s, ctx);
    if result.is_err() {
        assert_eq!(s.state_hash(), before, "an interrupted run changes nothing");
    }
    result
}

type Procedure = fn(&mut Fake, &mut ChoiceContext<'_>) -> Result<ResolveOutcome, Interrupt>;
type Session = ChoiceSession<Fake, ResolveOutcome, Procedure>;

/// Drives `resolve_top` through a session with `answers`.
fn try_drive(fake: Fake, answers: &[ChoiceResponse]) -> Result<Session, ChoiceError> {
    ChoiceSession::replay(fake, checked as Procedure, answers)
}

/// As [`try_drive`]; the session must not fail.
fn drive(fake: Fake, answers: &[ChoiceResponse]) -> Session {
    match try_drive(fake, answers) {
        Ok(session) => session,
        Err(e) => panic!("session failed: {e:?}"),
    }
}

fn done(session: &Session) -> (Fake, ResolveOutcome) {
    match session.status() {
        Status::Done { state, output } => (state.clone(), *output),
        Status::Pending(r) => panic!("unexpected pending request {r:?}"),
    }
}

fn resolved(id: u64, route: FinalRoute) -> ResolveOutcome {
    ResolveOutcome::Resolved {
        object: o(id),
        route,
    }
}

fn not_resolved(id: u64, reason: NoResolveReason, route: FinalRoute) -> ResolveOutcome {
    ResolveOutcome::DidNotResolve {
        object: o(id),
        reason,
        route,
    }
}

// --- REQ 1: CR 608.1 -------------------------------------------------------------------------

/// REQ-CAST-002; CR 608.1: an empty stack resolves nothing and changes nothing.
#[test]
fn empty_stack_changes_nothing() {
    let mut fake = Fake::new(Vec::new());
    let before = fake.state_hash();
    assert_eq!(run_default(&mut fake), Ok(ResolveOutcome::EmptyStack));
    assert_eq!(fake.state_hash(), before);
    assert!(fake.log.is_empty());
}

/// REQ-CAST-002; CR 608.1: only the top object resolves.
#[test]
fn only_the_top_object_resolves() {
    let bottom = activated(10, 500, Vec::new(), 1);
    let top = activated(11, 501, Vec::new(), 1);
    let mut fake = Fake::new(vec![bottom, top]);
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(11, FinalRoute::AbilityCeased))
    );
    assert_eq!(fake.stack.len(), 1);
    assert_eq!(fake.stack[0].id, o(10));
}

/// REQ-CAST-002; CR 608.1: a top id without a stack entry is a host bug.
#[test]
fn top_without_entry_is_a_procedure_error() {
    let mut fake = Fake::new(vec![activated(10, 500, Vec::new(), 1)]);
    fake.unknown.push(o(10));
    let before = fake.state_hash();
    assert!(matches!(
        run_default(&mut fake),
        Err(Interrupt::Error(ChoiceError::Procedure(_)))
    ));
    assert_eq!(fake.state_hash(), before);
}

// --- REQ 2: CR 608.2b, 113.7a, 608.2h --------------------------------------------------------

/// REQ-CAST-002; CR 608.2b: no chosen target -> both lists empty, not all illegal.
#[test]
fn no_target_is_not_all_illegal() {
    let fake = Fake::new(Vec::new());
    let entry = activated(10, 500, Vec::new(), 0);
    let check = recheck_targets(&fake, &entry);
    assert_eq!(check, TargetCheck::default());
    assert!(!check.all_illegal());
}

/// REQ-CAST-002; CR 608.2b: the match query is not asked for a target that left its zone.
#[test]
fn match_not_asked_when_out_of_zone() {
    let a = obj(0, 20);
    let b = obj(1, 21);
    let mut fake = Fake::new(Vec::new());
    fake.out_of_zone.push(a);
    let entry = activated(10, 500, vec![a, b], 0);
    let check = recheck_targets(&fake, &entry);
    assert_eq!(check.legal, vec![b]);
    assert_eq!(check.illegal, vec![a]);
    assert_eq!(
        fake.queries(),
        vec![
            Query::SourceZone,
            Query::TargetZone(a),
            Query::TargetZone(b),
            Query::TargetMatches(b, SourceView::Current),
        ]
    );
}

/// REQ-CAST-002; CR 608.2b, 113.7a: a source that left its zone gives the last known view.
#[test]
fn source_left_zone_uses_last_known_information() {
    let a = obj(0, 20);
    let mut fake = Fake::new(Vec::new());
    fake.match_only_lki.push(a);
    let entry = activated(10, 500, vec![a], 0);
    // In zone: Current view, the target fails.
    assert!(recheck_targets(&fake, &entry).all_illegal());
    // Left the zone: LastKnown view, the target matches.
    fake.source_in_zone = false;
    let check = recheck_targets(&fake, &entry);
    assert_eq!(check.legal, vec![a]);
    assert!(
        fake.queries()
            .contains(&Query::TargetMatches(a, SourceView::LastKnown))
    );
}

/// REQ-CAST-002; CR 608.2b: a spell has no source and always gets the current view; the
/// source-zone query is never asked.
#[test]
fn spell_always_gets_current_view() {
    let a = obj(0, 20);
    let mut fake = Fake::new(Vec::new());
    fake.source_in_zone = false;
    let entry = spell(10, SpellFacts::instant_or_sorcery(), vec![a], 0);
    let _ = recheck_targets(&fake, &entry);
    assert_eq!(
        fake.queries(),
        vec![
            Query::TargetZone(a),
            Query::TargetMatches(a, SourceView::Current)
        ]
    );
}

/// REQ-CAST-002; CR 608.2b: each instance of "target" is checked on its own: the same object
/// in two slots can be legal in one and illegal in the other.
#[test]
fn same_target_in_two_slots_checked_per_slot() {
    let a0 = obj(0, 20);
    let a1 = obj(1, 20);
    let mut fake = Fake::new(Vec::new());
    fake.mismatch.push(a1);
    let entry = activated(10, 500, vec![a0, a1], 0);
    let check = recheck_targets(&fake, &entry);
    assert_eq!(check.legal, vec![a0]);
    assert_eq!(check.illegal, vec![a1]);
    assert!(!check.all_illegal());
}

/// REQ-CAST-002; CR 608.2b: `all_illegal` truth table.
#[test]
fn all_illegal_truth_table() {
    let a = obj(0, 1);
    assert!(!TargetCheck::default().all_illegal());
    let only_legal = TargetCheck {
        legal: vec![a],
        illegal: Vec::new(),
    };
    assert!(!only_legal.all_illegal());
    let only_illegal = TargetCheck {
        legal: Vec::new(),
        illegal: vec![a],
    };
    assert!(only_illegal.all_illegal());
    let mixed = TargetCheck {
        legal: vec![a],
        illegal: vec![obj(1, 2)],
    };
    assert!(!mixed.all_illegal());
}

// --- REQ 3: CR 608.2b ------------------------------------------------------------------------

/// REQ-CAST-002; CR 608.2b: an ability whose every target is illegal is removed; nothing runs.
#[test]
fn ability_all_targets_illegal_is_removed() {
    let a = obj(0, 20);
    let b = rec(1, ChoiceTarget::Player(p(2)));
    let mut fake = Fake::new(vec![activated(10, 500, vec![a, b], 3)]);
    fake.out_of_zone.push(a);
    fake.mismatch.push(b);
    assert_eq!(
        run_default(&mut fake),
        Ok(not_resolved(
            10,
            NoResolveReason::AllTargetsIllegal,
            FinalRoute::AbilityCeased
        ))
    );
    assert_eq!(fake.log, vec![Call::Remove(o(10))]);
}

/// REQ-CAST-002; CR 608.2b: a spell whose every target is illegal goes to the graveyard, even
/// with resolution-only facts (Adventure, buyback).
#[test]
fn spell_all_targets_illegal_goes_to_graveyard() {
    let a = obj(0, 20);
    let mut facts = SpellFacts::instant_or_sorcery();
    facts.buyback_paid = true;
    facts.adventure = true;
    let mut fake = Fake::new(vec![spell(10, facts, vec![a], 2)]);
    fake.mismatch.push(a);
    assert_eq!(
        run_default(&mut fake),
        Ok(not_resolved(
            10,
            NoResolveReason::AllTargetsIllegal,
            FinalRoute::Graveyard
        ))
    );
    assert_eq!(
        fake.log,
        vec![Call::Move(o(10), SpellDestination::Graveyard)]
    );
}

/// REQ-CAST-002; CR 608.2b, 702.34a, 702.180a: a flashback or harmonize spell that does not
/// resolve is exiled ("any time it would leave the stack").
#[test]
fn spell_all_targets_illegal_with_flashback_style_is_exiled() {
    for (kw, reason) in [
        (ExileInstead::Flashback, ExileReason::Flashback),
        (ExileInstead::Harmonize, ExileReason::Harmonize),
    ] {
        let a = obj(0, 20);
        let mut facts = SpellFacts::instant_or_sorcery();
        facts.exile_instead = Some(kw);
        let mut fake = Fake::new(vec![spell(10, facts, vec![a], 2)]);
        fake.out_of_zone.push(a);
        assert_eq!(
            run_default(&mut fake),
            Ok(not_resolved(
                10,
                NoResolveReason::AllTargetsIllegal,
                FinalRoute::Exile(reason)
            ))
        );
        assert_eq!(fake.log, vec![Call::Move(o(10), SpellDestination::Exile)]);
    }
}

/// REQ-CAST-002; CR 608.2b: partially illegal targets: it resolves and every instruction gets
/// the same legal and illegal lists, so only the legal targets are affected.
#[test]
fn partially_illegal_targets_only_legal_affected() {
    let a0 = obj(0, 20);
    let a1 = obj(1, 20);
    let b = obj(1, 21);
    let c = rec(2, ChoiceTarget::Player(p(2)));
    let mut fake = Fake::new(vec![spell(
        10,
        SpellFacts::instant_or_sorcery(),
        vec![a0, a1, b, c],
        3,
    )]);
    fake.mismatch.push(a1);
    fake.out_of_zone.push(c);
    let out = run_default(&mut fake);
    assert_eq!(out, Ok(resolved(10, FinalRoute::Graveyard)));
    let expected = TargetCheck {
        legal: vec![a0, b],
        illegal: vec![a1, c],
    };
    assert_eq!(fake.log.len(), 4);
    for (i, call) in fake.log.iter().take(3).enumerate() {
        assert_eq!(
            call,
            &Call::Exec {
                index: i,
                entry: o(10),
                targets: expected.clone(),
                source: SourceView::Current,
            }
        );
    }
    assert_eq!(fake.log[3], Call::Move(o(10), SpellDestination::Graveyard));
}

/// REQ-CAST-002; CR 608.2b: an object with no target resolves.
#[test]
fn no_target_resolves() {
    let mut fake = Fake::new(vec![activated(10, 500, Vec::new(), 2)]);
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(10, FinalRoute::AbilityCeased))
    );
    assert_eq!(fake.execs(), vec![0, 1]);
}

/// REQ-CAST-002; CR 608.2b, 608.2h, 113.7a: the instruction hook gets the last known view
/// when the source left its zone.
#[test]
fn hook_gets_last_known_view() {
    let mut fake = Fake::new(vec![activated(10, 500, Vec::new(), 1)]);
    fake.source_in_zone = false;
    run_default(&mut fake).unwrap();
    assert!(matches!(
        fake.log[0],
        Call::Exec {
            source: SourceView::LastKnown,
            ..
        }
    ));
}

/// REQ-CAST-002; CR 608.2h: the source view is determined as each instruction is applied.
#[test]
fn source_view_follows_the_source_mid_resolution() {
    let mut fake = Fake::new(vec![activated(10, 500, Vec::new(), 3)]);
    fake.source_leaves_at = Some(0);
    run_default(&mut fake).unwrap();
    let views: Vec<SourceView> = fake
        .log
        .iter()
        .filter_map(|c| match c {
            Call::Exec { source, .. } => Some(*source),
            _ => None,
        })
        .collect();
    assert_eq!(
        views,
        vec![
            SourceView::Current,
            SourceView::LastKnown,
            SourceView::LastKnown
        ]
    );
}

// --- REQ 4: CR 608.2a, 603.4 -----------------------------------------------------------------

/// REQ-CAST-002; CR 608.2a, 603.4: a false intervening "if" removes the ability; no target
/// query and no instruction.
#[test]
fn intervening_if_false_removes_ability() {
    let a = obj(0, 20);
    let mut fake = Fake::new(vec![triggered(10, false, true, vec![a], 2)]);
    fake.if_holds = false;
    assert_eq!(
        run_default(&mut fake),
        Ok(not_resolved(
            10,
            NoResolveReason::InterveningIfFalse,
            FinalRoute::AbilityCeased
        ))
    );
    assert_eq!(fake.log, vec![Call::Remove(o(10))]);
    assert!(
        fake.queries()
            .iter()
            .all(|q| matches!(q, Query::SourceZone | Query::InterveningIf(_)))
    );
}

/// REQ-CAST-002; CR 608.2a: the intervening "if" is checked before the targets; when both
/// would fail the reason is InterveningIfFalse.
#[test]
fn intervening_if_has_priority_over_targets() {
    let a = obj(0, 20);
    let mut fake = Fake::new(vec![triggered(10, false, true, vec![a], 1)]);
    fake.if_holds = false;
    fake.out_of_zone.push(a);
    assert_eq!(
        run_default(&mut fake),
        Ok(not_resolved(
            10,
            NoResolveReason::InterveningIfFalse,
            FinalRoute::AbilityCeased
        ))
    );
    // If it holds, the target recheck runs after it.
    let mut fake = Fake::new(vec![triggered(10, false, true, vec![a], 1)]);
    fake.out_of_zone.push(a);
    assert_eq!(
        run_default(&mut fake),
        Ok(not_resolved(
            10,
            NoResolveReason::AllTargetsIllegal,
            FinalRoute::AbilityCeased
        ))
    );
    let qs = fake.queries();
    let if_pos = qs
        .iter()
        .position(|q| matches!(q, Query::InterveningIf(_)))
        .unwrap();
    let target_pos = qs
        .iter()
        .position(|q| matches!(q, Query::TargetZone(_)))
        .unwrap();
    assert!(if_pos < target_pos);
}

/// REQ-CAST-002; CR 608.2a, 113.7a: the intervening "if" gets the last known view when the
/// source left its zone; a true condition lets the ability resolve.
#[test]
fn intervening_if_true_resolves_with_view() {
    let mut fake = Fake::new(vec![triggered(10, false, true, Vec::new(), 1)]);
    fake.source_in_zone = false;
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(10, FinalRoute::AbilityCeased))
    );
    assert!(
        fake.queries()
            .contains(&Query::InterveningIf(SourceView::LastKnown))
    );
    assert_eq!(fake.execs(), vec![0]);
}

/// REQ-CAST-002; CR 608.2a: activated abilities, spells and triggers without the clause never
/// ask the intervening-if query.
#[test]
fn intervening_if_only_for_triggered_with_clause() {
    let mut act = activated(10, 500, Vec::new(), 1);
    act.has_intervening_if = true;
    let mut sp = spell(11, SpellFacts::instant_or_sorcery(), Vec::new(), 1);
    sp.has_intervening_if = true;
    for entry in [act, sp, triggered(12, false, false, Vec::new(), 1)] {
        let mut fake = Fake::new(vec![entry]);
        fake.if_holds = false;
        let out = run_default(&mut fake).unwrap();
        assert!(matches!(out, ResolveOutcome::Resolved { .. }));
        assert!(
            !fake
                .queries()
                .iter()
                .any(|q| matches!(q, Query::InterveningIf(_)))
        );
    }
}

// --- REQ 5: CR 603.5 -------------------------------------------------------------------------

/// REQ-CAST-002; CR 603.5: an optional trigger asks; YES resolves it.
#[test]
fn optional_trigger_yes_resolves() {
    let fake = Fake::new(vec![triggered(10, true, false, Vec::new(), 2)]);
    let session = drive(fake.clone(), &[]);
    let req = session.pending().expect("asks the may");
    assert_eq!(req.chooser, p(1));
    assert_eq!(session.state_hash(), fake.state_hash());
    let session = drive(fake, &[ChoiceResponse::Yes]);
    let (state, out) = done(&session);
    assert_eq!(out, resolved(10, FinalRoute::AbilityCeased));
    assert_eq!(state.execs(), vec![0, 1]);
}

/// REQ-CAST-002; CR 603.5: an optional trigger declined is removed and does nothing.
#[test]
fn optional_trigger_no_is_removed() {
    let fake = Fake::new(vec![triggered(10, true, false, Vec::new(), 2)]);
    let session = drive(fake, &[ChoiceResponse::No]);
    let (state, out) = done(&session);
    assert_eq!(
        out,
        not_resolved(
            10,
            NoResolveReason::OptionalDeclined,
            FinalRoute::AbilityCeased
        )
    );
    assert_eq!(state.log, vec![Call::Remove(o(10))]);
}

/// REQ-CAST-002; CR 603.5: the may is asked only after the rechecks pass.
#[test]
fn optional_trigger_not_asked_when_targets_illegal() {
    let a = obj(0, 20);
    let mut fake = Fake::new(vec![triggered(10, true, false, vec![a], 1)]);
    fake.out_of_zone.push(a);
    let session = drive(fake, &[]);
    let (_, out) = done(&session);
    assert_eq!(
        out,
        not_resolved(
            10,
            NoResolveReason::AllTargetsIllegal,
            FinalRoute::AbilityCeased
        )
    );
}

/// REQ-CAST-002; CR 603.5: non-optional triggers, activated abilities and spells ask nothing.
#[test]
fn non_optional_entries_ask_nothing() {
    for entry in [
        triggered(10, false, false, Vec::new(), 1),
        activated(10, 500, Vec::new(), 1),
        spell(10, SpellFacts::instant_or_sorcery(), Vec::new(), 1),
        spell(
            10,
            SpellFacts::permanent(PermanentSpellKind::Plain),
            Vec::new(),
            1,
        ),
    ] {
        let session = drive(Fake::new(vec![entry]), &[]);
        assert!(session.pending().is_none());
    }
}

// --- REQ 6, 7, 8: CR 608.2c, 608.2m, 608.2n --------------------------------------------------

/// REQ-CAST-002; CR 608.2c: the instructions run in order, each exactly once, on the entry
/// snapshot.
#[test]
fn instructions_run_in_order_exactly_once() {
    let entry = spell(10, SpellFacts::instant_or_sorcery(), Vec::new(), 5);
    let mut fake = Fake::new(vec![entry]);
    run_default(&mut fake).unwrap();
    assert_eq!(fake.execs(), vec![0, 1, 2, 3, 4]);
    assert!(fake.log.iter().all(|c| match c {
        Call::Exec { entry, .. } => *entry == o(10),
        _ => true,
    }));
}

/// REQ-CAST-002; CR 608.2c: the default hook does nothing and the object still resolves.
#[test]
fn default_hook_does_nothing() {
    let mut state = Minimal {
        stack: vec![activated(10, 500, vec![obj(0, 20)], 3)],
        removed: Vec::new(),
    };
    let mut ctx = ChoiceContext::auto_default();
    assert_eq!(
        resolve_top(&mut state, &mut ctx),
        Ok(resolved(10, FinalRoute::AbilityCeased))
    );
    assert_eq!(state.removed, vec![o(10)]);
    assert!(state.stack.is_empty());
    // The other trivial hooks of the minimal host.
    let entry = activated(11, 500, Vec::new(), 0);
    assert!(state.source_in_original_zone(&entry));
    assert!(state.intervening_if_holds(&entry, SourceView::Current));
    state.move_spell(o(11), SpellDestination::Hand);
    assert!(state.enter_battlefield(
        o(11),
        EntryMode {
            attach_to: None,
            as_token: false
        }
    ));
    assert_eq!(state.merge_with(&mut ctx, o(11), o(20)), Ok(()));
    assert_eq!(state.priority_player(), None);
    let copy = state.clone();
    assert_eq!(Minimal::carry_durable(copy.clone(), &copy, &copy), state);
}

/// REQ-CAST-002; CR 608.2d, 608.2m; REQ-NET-003: a choice in an instruction suspends; the
/// caller's state is untouched; the answer replays to the same result.
#[test]
fn pending_in_hook_leaves_state_untouched_and_replays() {
    let mut fake = Fake::new(vec![spell(
        10,
        SpellFacts::instant_or_sorcery(),
        Vec::new(),
        3,
    )]);
    fake.ask_at = Some(1);
    // The session's procedure asserts the hash on the interrupted run.
    let session = drive(fake.clone(), &[]);
    assert!(session.pending().is_some());
    assert_eq!(session.state_hash(), fake.state_hash());
    let a = drive(fake.clone(), &[ChoiceResponse::Yes]);
    let b = drive(fake.clone(), &[ChoiceResponse::Yes]);
    let (sa, oa) = done(&a);
    let (sb, ob) = done(&b);
    assert_eq!(oa, ob);
    assert_eq!(sa.state_hash(), sb.state_hash());
    assert_eq!(oa, resolved(10, FinalRoute::Graveyard));
    assert_eq!(sa.execs(), vec![0, 1, 2]);
    // Incremental submit gives the same result as replay.
    let mut c = drive(fake, &[]);
    let id = c.pending().unwrap().request_id;
    c.submit(id, ChoiceResponse::Yes).unwrap();
    assert_eq!(c.state_hash(), sa.state_hash());
}

/// REQ-CAST-002; REQ-NET-003: an error from a hook leaves the caller's state untouched.
#[test]
fn error_in_hook_leaves_state_untouched() {
    let mut fake = Fake::new(vec![spell(
        10,
        SpellFacts::instant_or_sorcery(),
        Vec::new(),
        3,
    )]);
    fake.fail_at = Some(2);
    let before = fake.state_hash();
    assert!(matches!(
        run_default(&mut fake),
        Err(Interrupt::Error(ChoiceError::Procedure(_)))
    ));
    assert_eq!(fake.state_hash(), before);
    assert!(fake.log.is_empty());
    assert!(matches!(
        try_drive(fake, &[]),
        Err(ChoiceError::Procedure(_))
    ));
}

/// REQ-CAST-002; CR 608.2m: an object that leaves the stack mid-resolution keeps resolving;
/// the final step then does nothing.
#[test]
fn leaving_the_stack_mid_resolution() {
    for entry in [
        spell(10, SpellFacts::instant_or_sorcery(), Vec::new(), 3),
        activated(10, 500, Vec::new(), 3),
        triggered(10, false, false, Vec::new(), 3),
    ] {
        let mut fake = Fake::new(vec![entry]);
        fake.leave_at = Some(0);
        assert_eq!(
            run_default(&mut fake),
            Ok(resolved(10, FinalRoute::LeftTheStack))
        );
        assert_eq!(fake.execs(), vec![0, 1, 2]);
        assert!(fake.non_exec().is_empty());
    }
}

/// REQ-CAST-002; CR 608.2n: a resolved ability is removed; a resolved instant or sorcery is
/// moved exactly once.
#[test]
fn final_step_ability_and_spell() {
    let mut fake = Fake::new(vec![triggered(10, false, false, Vec::new(), 1)]);
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(10, FinalRoute::AbilityCeased))
    );
    assert_eq!(fake.non_exec(), vec![Call::Remove(o(10))]);

    let mut fake = Fake::new(vec![spell(
        10,
        SpellFacts::instant_or_sorcery(),
        Vec::new(),
        1,
    )]);
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(10, FinalRoute::Graveyard))
    );
    assert_eq!(
        fake.non_exec(),
        vec![Call::Move(o(10), SpellDestination::Graveyard)]
    );
}

// --- REQ 9: spell routes ---------------------------------------------------------------------

/// Resolves an instant or sorcery with `facts` and returns the outcome and the moves.
fn resolve_spell(facts: SpellFacts) -> (ResolveOutcome, Vec<Call>) {
    let mut fake = Fake::new(vec![spell(10, facts, Vec::new(), 1)]);
    let out = run_default(&mut fake).unwrap();
    (out, fake.non_exec())
}

/// REQ-CAST-002; CR 608.2n, 702.34a, 702.180a, 716.3d, 721.3d, 702.192a, 702.27a: each final
/// route of a resolved instant or sorcery with synthetic facts.
#[test]
fn each_instant_route() {
    let base = SpellFacts::instant_or_sorcery();
    let cases: Vec<(SpellFacts, FinalRoute, SpellDestination)> = vec![
        (
            base.clone(),
            FinalRoute::Graveyard,
            SpellDestination::Graveyard,
        ),
        (
            SpellFacts {
                exile_instead: Some(ExileInstead::Flashback),
                ..base.clone()
            },
            FinalRoute::Exile(ExileReason::Flashback),
            SpellDestination::Exile,
        ),
        (
            SpellFacts {
                exile_instead: Some(ExileInstead::Harmonize),
                ..base.clone()
            },
            FinalRoute::Exile(ExileReason::Harmonize),
            SpellDestination::Exile,
        ),
        (
            SpellFacts {
                adventure: true,
                ..base.clone()
            },
            FinalRoute::Exile(ExileReason::Adventure),
            SpellDestination::Exile,
        ),
        (
            SpellFacts {
                paradigm: true,
                ..base.clone()
            },
            FinalRoute::Exile(ExileReason::Paradigm),
            SpellDestination::Exile,
        ),
        (
            SpellFacts {
                omen: true,
                ..base.clone()
            },
            FinalRoute::ShuffleIntoLibrary,
            SpellDestination::ShuffleIntoLibrary,
        ),
        (
            SpellFacts {
                buyback_paid: true,
                ..base.clone()
            },
            FinalRoute::Hand,
            SpellDestination::Hand,
        ),
        (
            SpellFacts {
                is_copy: true,
                ..base.clone()
            },
            FinalRoute::Graveyard,
            SpellDestination::Graveyard,
        ),
    ];
    for (facts, route, dest) in cases {
        let (out, calls) = resolve_spell(facts.clone());
        assert_eq!(out, resolved(10, route), "{facts:?}");
        assert_eq!(calls, vec![Call::Move(o(10), dest)], "{facts:?}");
    }
}

/// The precedence table of `spell_route`, written out independently.
fn expected_route(facts: &SpellFacts, resolved: bool) -> FinalRoute {
    if facts.exile_instead == Some(ExileInstead::Flashback) {
        return FinalRoute::Exile(ExileReason::Flashback);
    }
    if facts.exile_instead == Some(ExileInstead::Harmonize) {
        return FinalRoute::Exile(ExileReason::Harmonize);
    }
    if !resolved || facts.permanent.is_some() {
        return FinalRoute::Graveyard;
    }
    let ordered = [
        (facts.adventure, FinalRoute::Exile(ExileReason::Adventure)),
        (facts.omen, FinalRoute::ShuffleIntoLibrary),
        (facts.paradigm, FinalRoute::Exile(ExileReason::Paradigm)),
        (facts.buyback_paid, FinalRoute::Hand),
    ];
    ordered
        .iter()
        .find(|(on, _)| *on)
        .map_or(FinalRoute::Graveyard, |(_, r)| *r)
}

/// REQ-CAST-002; CR 608.2n, 702.34a, 702.180a, 716.3d, 721.3d, 702.192a, 702.27a, 608.3e:
/// every combination of the precedence table.
#[test]
fn spell_route_every_combination() {
    let exiles = [
        None,
        Some(ExileInstead::Flashback),
        Some(ExileInstead::Harmonize),
    ];
    let perms = [
        None,
        Some(PermanentSpellKind::Plain),
        Some(PermanentSpellKind::Aura),
        Some(PermanentSpellKind::BestowedAura),
        Some(PermanentSpellKind::Mutating),
    ];
    let mut count = 0;
    for exile in exiles {
        for permanent in perms {
            for bits in 0u32..64 {
                let facts = SpellFacts {
                    permanent,
                    is_copy: bits & 1 != 0,
                    exile_instead: exile,
                    adventure: bits & 2 != 0,
                    omen: bits & 4 != 0,
                    paradigm: bits & 8 != 0,
                    buyback_paid: bits & 16 != 0,
                };
                let resolved = bits & 32 != 0;
                assert_eq!(
                    spell_route(&facts, resolved),
                    expected_route(&facts, resolved),
                    "{facts:?} resolved={resolved}"
                );
                count += 1;
            }
        }
    }
    assert_eq!(count, 3 * 5 * 64);
}

/// REQ-CAST-002; CR 716.3d, 721.3d, 702.192a, 702.27a: spot checks of the precedence order.
#[test]
fn spell_route_precedence_spot_checks() {
    let all = SpellFacts {
        adventure: true,
        omen: true,
        paradigm: true,
        buyback_paid: true,
        ..SpellFacts::instant_or_sorcery()
    };
    assert_eq!(
        spell_route(&all, true),
        FinalRoute::Exile(ExileReason::Adventure)
    );
    assert_eq!(spell_route(&all, false), FinalRoute::Graveyard);
    let no_adv = SpellFacts {
        adventure: false,
        ..all.clone()
    };
    assert_eq!(spell_route(&no_adv, true), FinalRoute::ShuffleIntoLibrary);
    let para_buy = SpellFacts {
        omen: false,
        ..no_adv.clone()
    };
    assert_eq!(
        spell_route(&para_buy, true),
        FinalRoute::Exile(ExileReason::Paradigm)
    );
    let buy = SpellFacts {
        paradigm: false,
        ..para_buy
    };
    assert_eq!(spell_route(&buy, true), FinalRoute::Hand);
    let fb = SpellFacts {
        exile_instead: Some(ExileInstead::Flashback),
        ..all
    };
    assert_eq!(
        spell_route(&fb, false),
        FinalRoute::Exile(ExileReason::Flashback)
    );
    assert_eq!(
        spell_route(&SpellFacts::permanent(PermanentSpellKind::Plain), true),
        FinalRoute::Graveyard
    );
}

/// REQ-CAST-002: the constructors set every flag off.
#[test]
fn spell_facts_constructors() {
    let i = SpellFacts::instant_or_sorcery();
    assert_eq!(i.permanent, None);
    assert!(!i.is_copy && !i.adventure && !i.omen && !i.paradigm && !i.buyback_paid);
    assert_eq!(i.exile_instead, None);
    let pm = SpellFacts::permanent(PermanentSpellKind::Aura);
    assert_eq!(pm.permanent, Some(PermanentSpellKind::Aura));
    assert_eq!(
        SpellFacts {
            permanent: None,
            ..pm
        },
        i
    );
}

// --- REQ 10: CR 608.3 ------------------------------------------------------------------------

fn perm(id: u64, kind: PermanentSpellKind, targets: Vec<TargetRecord>) -> StackEntry {
    spell(id, SpellFacts::permanent(kind), targets, 2)
}

/// REQ-CAST-002; CR 608.3a: a permanent spell with no target enters; no instruction runs.
#[test]
fn plain_permanent_enters() {
    let mut fake = Fake::new(vec![perm(10, PermanentSpellKind::Plain, Vec::new())]);
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(
            10,
            FinalRoute::Battlefield {
                token: false,
                attached_to: None
            }
        ))
    );
    assert_eq!(
        fake.log,
        vec![Call::Enter(
            o(10),
            EntryMode {
                attach_to: None,
                as_token: false
            }
        )]
    );
    assert!(fake.queries().is_empty());
}

/// REQ-CAST-002; CR 608.3a, 608.3b: a plain permanent spell with a legal target enters
/// unattached.
#[test]
fn plain_permanent_with_legal_target_enters() {
    let mut fake = Fake::new(vec![perm(10, PermanentSpellKind::Plain, vec![obj(0, 20)])]);
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(
            10,
            FinalRoute::Battlefield {
                token: false,
                attached_to: None
            }
        ))
    );
}

/// REQ-CAST-002; CR 608.3c: an Aura enters attached to its target, object or player.
#[test]
fn aura_enters_attached() {
    for target in [ChoiceTarget::Object(o(20)), ChoiceTarget::Player(p(2))] {
        let mut fake = Fake::new(vec![perm(
            10,
            PermanentSpellKind::Aura,
            vec![rec(0, target)],
        )]);
        assert_eq!(
            run_default(&mut fake),
            Ok(resolved(
                10,
                FinalRoute::Battlefield {
                    token: false,
                    attached_to: Some(target)
                }
            ))
        );
        assert_eq!(
            fake.log,
            vec![Call::Enter(
                o(10),
                EntryMode {
                    attach_to: Some(target),
                    as_token: false
                }
            )]
        );
    }
}

/// REQ-CAST-002; CR 608.3c: with several records, the lowest-slot legal one is attached to.
#[test]
fn aura_attaches_to_lowest_slot_legal() {
    let a = obj(0, 20);
    let b = obj(1, 21);
    let c = obj(1, 22);
    let mut fake = Fake::new(vec![perm(
        10,
        PermanentSpellKind::BestowedAura,
        vec![a, b, c],
    )]);
    fake.mismatch.push(a);
    let out = run_default(&mut fake).unwrap();
    assert_eq!(
        out,
        resolved(
            10,
            FinalRoute::Battlefield {
                token: false,
                attached_to: Some(ChoiceTarget::Object(o(21)))
            }
        )
    );
}

/// REQ-CAST-002; CR 608.3b: a plain or Aura permanent spell with every target illegal does
/// not resolve and goes to the graveyard.
#[test]
fn plain_and_aura_all_illegal_go_to_graveyard() {
    for kind in [PermanentSpellKind::Plain, PermanentSpellKind::Aura] {
        let a = obj(0, 20);
        let mut fake = Fake::new(vec![perm(10, kind, vec![a])]);
        fake.out_of_zone.push(a);
        assert_eq!(
            run_default(&mut fake),
            Ok(not_resolved(
                10,
                NoResolveReason::AllTargetsIllegal,
                FinalRoute::Graveyard
            ))
        );
        assert_eq!(
            fake.log,
            vec![Call::Move(o(10), SpellDestination::Graveyard)]
        );
    }
}

/// REQ-CAST-002; CR 608.3b, 702.103e, 702.140b: a bestowed Aura or mutating spell with an
/// illegal target resolves as a creature spell.
#[test]
fn bestowed_and_mutating_illegal_become_creatures() {
    for kind in [
        PermanentSpellKind::BestowedAura,
        PermanentSpellKind::Mutating,
    ] {
        let a = obj(0, 20);
        let mut fake = Fake::new(vec![perm(10, kind, vec![a])]);
        fake.mismatch.push(a);
        assert_eq!(
            run_default(&mut fake),
            Ok(resolved(
                10,
                FinalRoute::Battlefield {
                    token: false,
                    attached_to: None
                }
            ))
        );
        assert_eq!(
            fake.log,
            vec![Call::Enter(
                o(10),
                EntryMode {
                    attach_to: None,
                    as_token: false
                }
            )]
        );
    }
}

/// REQ-CAST-002; CR 608.3d, 702.140c: a mutating spell with a legal target merges and does
/// not enter; the merge hook may ask (over or under) and replays.
#[test]
fn mutating_legal_merges() {
    let a = obj(0, 20);
    let mut fake = Fake::new(vec![perm(10, PermanentSpellKind::Mutating, vec![a])]);
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(10, FinalRoute::Merged { into: o(20) }))
    );
    assert_eq!(fake.log, vec![Call::Merge(o(10), o(20))]);

    let mut asking = Fake::new(vec![perm(10, PermanentSpellKind::Mutating, vec![a])]);
    asking.merge_asks = true;
    let session = drive(asking.clone(), &[]);
    assert!(session.pending().is_some());
    assert_eq!(session.state_hash(), asking.state_hash());
    let session = drive(asking, &[ChoiceResponse::No]);
    let (state, out) = done(&session);
    assert_eq!(out, resolved(10, FinalRoute::Merged { into: o(20) }));
    assert_eq!(state.log, vec![Call::Merge(o(10), o(20))]);
}

/// REQ-CAST-002; CR 702.140c: a mutating spell targeting a player is a definition error.
#[test]
fn mutating_player_target_is_error() {
    let mut fake = Fake::new(vec![perm(
        10,
        PermanentSpellKind::Mutating,
        vec![rec(0, ChoiceTarget::Player(p(2)))],
    )]);
    let before = fake.state_hash();
    assert!(matches!(
        run_default(&mut fake),
        Err(Interrupt::Error(ChoiceError::Definition(_)))
    ));
    assert_eq!(fake.state_hash(), before);
}

/// REQ-CAST-002; CR 608.3f, 707.10f: a copy of a permanent spell enters as a token.
#[test]
fn copy_of_permanent_spell_becomes_token() {
    let facts = SpellFacts {
        is_copy: true,
        ..SpellFacts::permanent(PermanentSpellKind::Plain)
    };
    let mut fake = Fake::new(vec![spell(10, facts, Vec::new(), 0)]);
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(
            10,
            FinalRoute::Battlefield {
                token: true,
                attached_to: None
            }
        ))
    );
    assert_eq!(
        fake.log,
        vec![Call::Enter(
            o(10),
            EntryMode {
                attach_to: None,
                as_token: true
            }
        )]
    );
    // A copy of an Aura spell becomes an attached token.
    let facts = SpellFacts {
        is_copy: true,
        ..SpellFacts::permanent(PermanentSpellKind::Aura)
    };
    let mut fake = Fake::new(vec![spell(10, facts, vec![obj(0, 20)], 0)]);
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(
            10,
            FinalRoute::Battlefield {
                token: true,
                attached_to: Some(ChoiceTarget::Object(o(20)))
            }
        ))
    );
}

/// REQ-CAST-002; CR 608.3e: a permanent that cannot be put onto the battlefield goes to the
/// graveyard.
#[test]
fn cannot_enter_goes_to_graveyard() {
    let mut fake = Fake::new(vec![perm(10, PermanentSpellKind::Plain, Vec::new())]);
    fake.can_enter = false;
    assert_eq!(
        run_default(&mut fake),
        Ok(resolved(10, FinalRoute::Graveyard))
    );
    assert_eq!(
        fake.log,
        vec![
            Call::Enter(
                o(10),
                EntryMode {
                    attach_to: None,
                    as_token: false
                }
            ),
            Call::Move(o(10), SpellDestination::Graveyard)
        ]
    );
}

/// REQ-CAST-002; CR 608.3: permanent spells never ask the intervening-if or optional queries
/// and run no instructions.
#[test]
fn permanent_spells_skip_ability_steps() {
    let mut entry = perm(10, PermanentSpellKind::Plain, Vec::new());
    entry.has_intervening_if = true;
    let mut fake = Fake::new(vec![entry]);
    fake.if_holds = false;
    let session = drive(fake, &[]);
    let (state, out) = done(&session);
    assert!(matches!(out, ResolveOutcome::Resolved { .. }));
    assert_eq!(state.execs(), Vec::<usize>::new());
    assert!(state.queries().is_empty());
}

// --- Property tests (deterministic generator) -------------------------------------------------

/// A small deterministic generator (an LCG with a fixed seed); no external crate.
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).unwrap()).unwrap()
    }

    fn flip(&mut self) -> bool {
        self.below(2) == 1
    }
}

fn gen_target(g: &mut Gen) -> TargetRecord {
    let slot = u32::try_from(g.below(3)).unwrap();
    let target = if g.flip() {
        ChoiceTarget::Object(o(20 + u64::try_from(g.below(4)).unwrap()))
    } else {
        ChoiceTarget::Player(p(1 + u64::try_from(g.below(2)).unwrap()))
    };
    rec(slot, target)
}

fn gen_fake(g: &mut Gen) -> Fake {
    let n_targets = g.below(5);
    let mut targets: Vec<TargetRecord> = (0..n_targets).map(|_| gen_target(g)).collect();
    targets.sort_by_key(|t| t.slot);
    let n = g.below(4);
    let kinds = [
        PermanentSpellKind::Plain,
        PermanentSpellKind::Aura,
        PermanentSpellKind::BestowedAura,
        PermanentSpellKind::Mutating,
    ];
    let entry = match g.below(5) {
        0 => activated(10, 500, targets.clone(), n),
        1 => triggered(10, false, g.flip(), targets.clone(), n),
        2 => {
            let mut facts = SpellFacts::instant_or_sorcery();
            facts.adventure = g.flip();
            facts.omen = g.flip();
            facts.buyback_paid = g.flip();
            spell(10, facts, targets.clone(), n)
        }
        3 => {
            let mut facts = SpellFacts::permanent(kinds[g.below(4)]);
            facts.is_copy = g.flip();
            spell(10, facts, targets.clone(), n)
        }
        _ => triggered(10, true, false, targets.clone(), n),
    };
    let mut fake = Fake::new(vec![activated(9, 501, Vec::new(), 1), entry]);
    for t in &targets {
        match g.below(4) {
            0 => fake.out_of_zone.push(*t),
            1 => fake.mismatch.push(*t),
            2 => fake.match_only_lki.push(*t),
            _ => {}
        }
    }
    fake.source_in_zone = g.flip();
    fake.if_holds = g.flip();
    fake.can_enter = g.below(4) != 0;
    if n > 0 && g.flip() {
        fake.leave_at = Some(g.below(n));
    }
    fake
}

/// The legality of one record by the fake's script (an oracle independent of the resolver).
fn oracle_legal(fake: &Fake, entry: &StackEntry, t: &TargetRecord) -> bool {
    let lki = entry.source.is_some() && !fake.source_in_zone;
    !fake.out_of_zone.contains(t)
        && !fake.mismatch.contains(t)
        && (!fake.match_only_lki.contains(t) || lki)
}

/// REQ-CAST-002; CR 608.2b: legal and illegal always partition the targets in order, and
/// `all_illegal` iff there are targets and none is legal.
#[test]
fn property_recheck_partitions_targets() {
    let mut g = Gen(0x5eed_0056);
    for _ in 0..2000 {
        let fake = gen_fake(&mut g);
        let entry = fake.stack.last().unwrap().clone();
        let check = recheck_targets(&fake, &entry);
        let legal: Vec<TargetRecord> = entry
            .targets
            .iter()
            .filter(|t| oracle_legal(&fake, &entry, t))
            .copied()
            .collect();
        let illegal: Vec<TargetRecord> = entry
            .targets
            .iter()
            .filter(|t| !oracle_legal(&fake, &entry, t))
            .copied()
            .collect();
        assert_eq!(check.legal, legal);
        assert_eq!(check.illegal, illegal);
        assert_eq!(check.legal.len() + check.illegal.len(), entry.targets.len());
        assert_eq!(
            check.all_illegal(),
            !entry.targets.is_empty() && check.legal.is_empty()
        );
    }
}

/// REQ-CAST-002; CR 608.2m; REQ-NET-003, R3: resolve_top is deterministic: the same inputs
/// give the same outcome and the same final state hash.
#[test]
fn property_resolve_is_deterministic() {
    let mut g = Gen(0x0d15_ea5e);
    for _ in 0..1000 {
        let fake = gen_fake(&mut g);
        let mut a = fake.clone();
        let mut b = fake.clone();
        let ra = run_default(&mut a);
        let rb = run_default(&mut b);
        assert_eq!(ra, rb);
        assert_eq!(a.state_hash(), b.state_hash());
        if ra.is_err() {
            assert_eq!(a.state_hash(), fake.state_hash());
        } else {
            // The object below the top is never touched.
            assert_eq!(a.stack.first().map(|e| e.id), Some(o(9)));
        }
    }
}

/// REQ-CAST-002; REQ-NET-003: on any interrupt (pending or error) the state hash is untouched.
#[test]
fn property_interrupt_leaves_state_untouched() {
    let mut g = Gen(0xfeed_beef);
    let (mut pending, mut errors) = (0, 0);
    for _ in 0..1000 {
        let mut fake = gen_fake(&mut g);
        let n = fake.stack.last().unwrap().instructions.len();
        if n > 0 {
            let at = g.below(n);
            if g.flip() {
                fake.fail_at = Some(at);
            } else {
                fake.ask_at = Some(at);
            }
        }
        fake.merge_asks = g.flip();
        // Pending: the session's procedure asserts the hash on every interrupted run.
        if let Ok(session) = try_drive(fake.clone(), &[])
            && session.pending().is_some()
        {
            pending += 1;
            assert_eq!(session.state_hash(), fake.state_hash());
        }
        // Error: a direct call with a defaulting context.
        let mut direct = fake.clone();
        let before = direct.state_hash();
        if run_default(&mut direct).is_err() {
            errors += 1;
            assert_eq!(direct.state_hash(), before);
        }
    }
    assert!(pending > 0 && errors > 0);
}
