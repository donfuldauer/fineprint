// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared fake host and drivers for the resolution spec tests (REQ-CAST-002, REQ-NET-003;
//! CR 608.1, 608.2a-n, 608.3a-f, 603.4, 603.5, 113.7a). Black-box: written from the work-item
//! brief only, against the pinned public API of `fineprint_core::resolve`.
//!
//! Each `spec_resolve_*.rs` test file includes this file with `#[path]`; on its own it is an
//! empty test target. Nothing here names a real card (R5): objects are bare numbers and every
//! label is `test.*`.
//!
//! The fake host keeps every observable piece of its state in plain fields (`Vec`, `BTreeMap`,
//! `BTreeSet` only; R3) and hashes its `Debug` text, so any change a resolution makes and does
//! not undo is visible in `state_hash()`. The call log and the probe are shared by every clone
//! of a fake (the session's copies included) and are NOT observable state: their `Debug` text is
//! constant and any two compare equal. The session procedure clears both at the start of every
//! run, so after a run they hold that run's calls only, whatever clones the implementation makes
//! and whichever clone it queries.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::choice::{
    ChoiceContext, ChoiceError, ChoiceOption, ChoiceOptions, ChoicePayload, ChoiceReason,
    ChoiceResponse, ChoiceSession, ChoiceTarget, ChoiceType, Interrupt, PendingChoiceRequest,
    Status,
};
use fineprint_core::resolve::*;
use fineprint_core::triggers::{PendingTrigger, TriggerOrigin};
use fineprint_core::txn::Transactional;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PlayerGroup, PlayerSelectorAST};

// ---------------------------------------------------------------------------------------------
// ids
// ---------------------------------------------------------------------------------------------

/// Player 1 (the default controller and owner).
pub const P1: PlayerId = PlayerId::new(1);
/// Player 2.
pub const P2: PlayerId = PlayerId::new(2);

/// The default id of the resolving object.
pub const TOP: u64 = 100;
/// The default source of an ability.
pub const SOURCE: u64 = 7;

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

/// One target record.
pub fn rec(slot: u32, target: ChoiceTarget) -> TargetRecord {
    TargetRecord { slot, target }
}

// ---------------------------------------------------------------------------------------------
// entries
// ---------------------------------------------------------------------------------------------

/// `n` cheap instructions (`SHUFFLE{all players}`); the fake never interprets them.
pub fn instructions(n: usize) -> Vec<Instruction> {
    (0..n)
        .map(|_| Instruction::Shuffle {
            player: PlayerSelectorAST::Players(PlayerGroup::AllPlayers),
        })
        .collect()
}

/// A pending trigger controlled by P1 from `source`, optional or not, with no targets or modes.
pub fn pending_trigger(source: Option<ObjectId>, optional: bool) -> PendingTrigger {
    PendingTrigger {
        snapshot: None,
        occurrences: Vec::new(),
        origin: TriggerOrigin::Event,
        controller: P1,
        source,
        ability_id: "test.ability".to_owned(),
        bindings: BTreeMap::new(),
        optional,
        responds_to_trigger: false,
        targets: Vec::new(),
        modes: None,
    }
}

/// A spell `id` controlled and owned by P1 with `facts`, no targets, two instructions.
pub fn spell(id: u64, facts: SpellFacts) -> StackEntry {
    StackEntry {
        id: oid(id),
        controller: P1,
        owner: P1,
        source: None,
        kind: EntryKind::Spell(facts),
        targets: Vec::new(),
        has_intervening_if: false,
        instructions: instructions(2),
    }
}

/// An instant or sorcery spell `id` (no targets, two instructions).
pub fn instant(id: u64) -> StackEntry {
    spell(id, SpellFacts::instant_or_sorcery())
}

/// A permanent spell `id` of `kind` (no targets, two instructions).
pub fn permanent(id: u64, kind: PermanentSpellKind) -> StackEntry {
    spell(id, SpellFacts::permanent(kind))
}

/// An activated ability `id` of [`SOURCE`] controlled by P1 (no targets, two instructions).
pub fn activated(id: u64) -> StackEntry {
    StackEntry {
        id: oid(id),
        controller: P1,
        owner: P1,
        source: Some(oid(SOURCE)),
        kind: EntryKind::Activated,
        targets: Vec::new(),
        has_intervening_if: false,
        instructions: instructions(2),
    }
}

/// A triggered ability `id` controlled by P1 from `source` (no targets, two instructions).
pub fn triggered(
    id: u64,
    source: Option<u64>,
    optional: bool,
    has_intervening_if: bool,
) -> StackEntry {
    let source = source.map(oid);
    StackEntry {
        id: oid(id),
        controller: P1,
        owner: P1,
        source,
        kind: EntryKind::Triggered(pending_trigger(source, optional)),
        targets: Vec::new(),
        has_intervening_if,
        instructions: instructions(2),
    }
}

/// `entry` with these target records (in this order).
pub fn with_targets(mut entry: StackEntry, targets: &[(u32, ChoiceTarget)]) -> StackEntry {
    entry.targets = targets.iter().map(|&(s, t)| rec(s, t)).collect();
    entry
}

/// `entry` with `n` instructions.
pub fn with_instructions(mut entry: StackEntry, n: usize) -> StackEntry {
    entry.instructions = instructions(n);
    entry
}

/// `entry` (a spell) with its facts changed by `f`.
pub fn with_facts(mut entry: StackEntry, f: impl FnOnce(&mut SpellFacts)) -> StackEntry {
    if let EntryKind::Spell(facts) = &mut entry.kind {
        f(facts);
    }
    entry
}

// ---------------------------------------------------------------------------------------------
// call log
// ---------------------------------------------------------------------------------------------

/// One host call, in call order.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::large_enum_variant,
    reason = "a short test-only call log; boxing would only obscure the patterns"
)]
pub enum Call {
    SourceZone(ObjectId),
    TargetZone(TargetRecord),
    TargetMatch(TargetRecord, SourceView),
    InterveningIf(ObjectId, SourceView),
    Execute {
        index: usize,
        entry: StackEntry,
        targets: TargetCheck,
        source: SourceView,
    },
    RemoveAbility(ObjectId),
    MoveSpell(ObjectId, SpellDestination),
    Enter(ObjectId, EntryMode),
    Merge(ObjectId, ObjectId),
}

impl Call {
    /// A final-step call (CR 608.2n, 608.3).
    pub fn is_final_step(&self) -> bool {
        matches!(
            self,
            Call::RemoveAbility(_) | Call::MoveSpell(..) | Call::Enter(..) | Call::Merge(..)
        )
    }

    /// A target query.
    pub fn is_target_query(&self) -> bool {
        matches!(self, Call::TargetZone(_) | Call::TargetMatch(..))
    }
}

/// What one run of the session procedure saw around its `resolve_top` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    pub before: Digest,
    pub after: Digest,
    pub result: Result<ResolveOutcome, Interrupt>,
}

#[derive(Default)]
struct Shared {
    calls: Vec<Call>,
    probe: Option<Probe>,
}

/// The call log and probe, shared by every clone; not observable state.
#[derive(Clone, Default)]
pub struct Log(Rc<RefCell<Shared>>);

impl Log {
    pub fn calls(&self) -> Vec<Call> {
        self.0.borrow().calls.clone()
    }

    pub fn probe(&self) -> Option<Probe> {
        self.0.borrow().probe.clone()
    }

    pub fn clear(&self) {
        let mut s = self.0.borrow_mut();
        s.calls.clear();
        s.probe = None;
    }

    fn push(&self, call: Call) {
        self.0.borrow_mut().calls.push(call);
    }

    fn set_probe(&self, probe: Probe) {
        self.0.borrow_mut().probe = Some(probe);
    }
}

impl fmt::Debug for Log {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Log")
    }
}

impl PartialEq for Log {
    fn eq(&self, _other: &Log) -> bool {
        true
    }
}

impl Eq for Log {}

// ---------------------------------------------------------------------------------------------
// the fake host
// ---------------------------------------------------------------------------------------------

/// What `execute_instruction` does at one index, after recording the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hook {
    /// Removes the resolving object from the fake's stack (CR 608.2m).
    LeaveStack,
    /// Asks the entry's controller a YES/NO question (CR 608.2d) and records the answer.
    Ask,
    /// Rewrites the resolving object's stored entry (targets cleared, controller P2, one
    /// instruction more), so a later `stack_entry` differs from the snapshot.
    RewriteEntry,
}

/// A toy game state implementing [`Transactional`] and [`ResolveState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fake {
    /// The stack, bottom first (the top is the last entry).
    pub stack: Vec<StackEntry>,
    /// If set, `stack_top` returns this id instead of the last entry's.
    pub phantom_top: Option<ObjectId>,
    /// `source_in_original_zone`.
    pub source_in_zone: bool,
    /// `target_in_original_zone` per record (absent: true).
    pub target_zone: BTreeMap<TargetRecord, bool>,
    /// `target_still_matches` per record with `SourceView::Current` (absent: true).
    pub match_current: BTreeMap<TargetRecord, bool>,
    /// `target_still_matches` per record with `SourceView::LastKnown` (absent: true).
    pub match_last_known: BTreeMap<TargetRecord, bool>,
    /// `intervening_if_holds` with `SourceView::Current`.
    pub if_current: bool,
    /// `intervening_if_holds` with `SourceView::LastKnown`.
    pub if_last_known: bool,
    /// `enter_battlefield`'s answer.
    pub enter_ok: bool,
    /// Per instruction index: what the hook does.
    pub hooks: BTreeMap<usize, Hook>,
    /// Whether `merge_with` asks a YES/NO question before merging.
    pub merge_asks: bool,
    /// Instruction indices executed (in order).
    pub executed: Vec<usize>,
    /// Answers the hook received: (instruction index, yes).
    pub hook_answers: Vec<(usize, bool)>,
    /// Abilities removed.
    pub removed: Vec<ObjectId>,
    /// Spells moved and where.
    pub moved: Vec<(ObjectId, SpellDestination)>,
    /// Objects put onto the battlefield and how.
    pub battlefield: Vec<(ObjectId, EntryMode)>,
    /// Spells merged (spell, target).
    pub merged: Vec<(ObjectId, ObjectId)>,
    /// An unrelated field.
    pub marker: u64,
    /// The call log (not observable state).
    pub log: Log,
}

impl Default for Fake {
    fn default() -> Fake {
        Fake::new()
    }
}

impl Fake {
    /// Empty stack; every source and target in its zone and matching; intervening "if"s hold;
    /// entering succeeds; no hooks.
    pub fn new() -> Fake {
        Fake {
            stack: Vec::new(),
            phantom_top: None,
            source_in_zone: true,
            target_zone: BTreeMap::new(),
            match_current: BTreeMap::new(),
            match_last_known: BTreeMap::new(),
            if_current: true,
            if_last_known: true,
            enter_ok: true,
            hooks: BTreeMap::new(),
            merge_asks: false,
            executed: Vec::new(),
            hook_answers: Vec::new(),
            removed: Vec::new(),
            moved: Vec::new(),
            battlefield: Vec::new(),
            merged: Vec::new(),
            marker: 0,
            log: Log::default(),
        }
    }

    /// A fake whose stack holds exactly `entry`.
    pub fn with(entry: StackEntry) -> Fake {
        Fake {
            stack: vec![entry],
            ..Fake::new()
        }
    }

    /// Makes `record` illegal by leaving its zone.
    pub fn gone(mut self, slot: u32, target: ChoiceTarget) -> Fake {
        self.target_zone.insert(rec(slot, target), false);
        self
    }

    /// Makes `record` illegal by no longer matching (with either source view).
    pub fn mismatch(mut self, slot: u32, target: ChoiceTarget) -> Fake {
        self.match_current.insert(rec(slot, target), false);
        self.match_last_known.insert(rec(slot, target), false);
        self
    }

    pub fn hook(mut self, index: usize, hook: Hook) -> Fake {
        self.hooks.insert(index, hook);
        self
    }

    fn top_entry_mut(&mut self, id: ObjectId) -> Option<&mut StackEntry> {
        self.stack.iter_mut().find(|e| e.id == id)
    }

    fn take_off_stack(&mut self, id: ObjectId) {
        self.stack.retain(|e| e.id != id);
    }
}

/// A YES/NO request to `chooser` (shaped like the optional-trigger ask; reason CR 608.2d).
pub fn yes_no_request(
    ctx: &ChoiceContext<'_>,
    chooser: PlayerId,
    description: String,
) -> PendingChoiceRequest {
    PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser,
        choice_type: ChoiceType::ChooseOptionalTrigger,
        reason: ChoiceReason {
            cr: "CR 608.2d".to_owned(),
            source: None,
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::No,
        options: ChoiceOptions::Enumerated(vec![ChoiceOption::Yes, ChoiceOption::No]),
        payload: ChoicePayload::ChooseOptionalTrigger { description },
    }
}

impl Transactional for Fake {
    fn state_hash(&self) -> Digest {
        sha256(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        Some(P1)
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl ResolveState for Fake {
    fn stack_top(&self) -> Option<ObjectId> {
        self.phantom_top.or_else(|| self.stack.last().map(|e| e.id))
    }

    fn stack_entry(&self, id: ObjectId) -> Option<StackEntry> {
        self.stack.iter().find(|e| e.id == id).cloned()
    }

    fn source_in_original_zone(&self, entry: &StackEntry) -> bool {
        self.log.push(Call::SourceZone(entry.id));
        self.source_in_zone
    }

    fn target_in_original_zone(&self, _entry: &StackEntry, target: &TargetRecord) -> bool {
        self.log.push(Call::TargetZone(*target));
        self.target_zone.get(target).copied().unwrap_or(true)
    }

    fn target_still_matches(
        &self,
        _entry: &StackEntry,
        target: &TargetRecord,
        source: SourceView,
    ) -> bool {
        self.log.push(Call::TargetMatch(*target, source));
        let map = match source {
            SourceView::Current => &self.match_current,
            SourceView::LastKnown => &self.match_last_known,
        };
        map.get(target).copied().unwrap_or(true)
    }

    fn intervening_if_holds(&self, entry: &StackEntry, source: SourceView) -> bool {
        self.log.push(Call::InterveningIf(entry.id, source));
        match source {
            SourceView::Current => self.if_current,
            SourceView::LastKnown => self.if_last_known,
        }
    }

    fn execute_instruction(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        entry: &StackEntry,
        index: usize,
        targets: &TargetCheck,
        source: SourceView,
    ) -> Result<(), Interrupt> {
        self.log.push(Call::Execute {
            index,
            entry: entry.clone(),
            targets: targets.clone(),
            source,
        });
        self.executed.push(index);
        match self.hooks.get(&index).copied() {
            None => {}
            Some(Hook::LeaveStack) => self.take_off_stack(entry.id),
            Some(Hook::Ask) => {
                let req = yes_no_request(ctx, entry.controller, format!("test.hook {index}"));
                let yes = matches!(ctx.ask(req)?, ChoiceResponse::Yes);
                self.hook_answers.push((index, yes));
            }
            Some(Hook::RewriteEntry) => {
                if let Some(e) = self.top_entry_mut(entry.id) {
                    e.targets.clear();
                    e.controller = P2;
                    e.instructions.extend(instructions(1));
                }
            }
        }
        Ok(())
    }

    fn remove_ability(&mut self, id: ObjectId) {
        self.log.push(Call::RemoveAbility(id));
        self.removed.push(id);
        self.take_off_stack(id);
    }

    fn move_spell(&mut self, id: ObjectId, to: SpellDestination) {
        self.log.push(Call::MoveSpell(id, to));
        self.moved.push((id, to));
        self.take_off_stack(id);
    }

    fn enter_battlefield(&mut self, id: ObjectId, mode: EntryMode) -> bool {
        self.log.push(Call::Enter(id, mode));
        if self.enter_ok {
            self.battlefield.push((id, mode));
            self.take_off_stack(id);
        }
        self.enter_ok
    }

    fn merge_with(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        spell: ObjectId,
        target: ObjectId,
    ) -> Result<(), Interrupt> {
        self.log.push(Call::Merge(spell, target));
        if self.merge_asks {
            let req = yes_no_request(ctx, P1, "test.merge".to_owned());
            ctx.ask(req)?;
        }
        self.merged.push((spell, target));
        self.take_off_stack(spell);
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// session drivers
// ---------------------------------------------------------------------------------------------

/// The session procedure: clears the shared log, then calls `resolve_top` directly on the run's
/// state and records the hash around the call in the probe.
pub fn procedure(s: &mut Fake, ctx: &mut ChoiceContext<'_>) -> Result<ResolveOutcome, Interrupt> {
    s.log.clear();
    let before = s.state_hash();
    let result = resolve_top(s, ctx);
    let after = s.state_hash();
    s.log.set_probe(Probe {
        before,
        after,
        result: result.clone(),
    });
    result
}

pub type Proc = Box<dyn Fn(&mut Fake, &mut ChoiceContext<'_>) -> Result<ResolveOutcome, Interrupt>>;

pub type Session = ChoiceSession<Fake, ResolveOutcome, Proc>;

pub fn boxed() -> Proc {
    Box::new(procedure)
}

pub fn start(fake: &Fake) -> Result<Session, ChoiceError> {
    ChoiceSession::start(fake.clone(), boxed())
}

pub fn replay(fake: &Fake, answers: &[ChoiceResponse]) -> Result<Session, ChoiceError> {
    ChoiceSession::replay(fake.clone(), boxed(), answers)
}

/// A finished run.
#[derive(Clone, Debug)]
pub struct Run {
    /// Every request asked, in order.
    pub requests: Vec<PendingChoiceRequest>,
    /// The final state.
    pub state: Fake,
    /// The final state's hash.
    pub final_hash: Digest,
    /// The outcome.
    pub outcome: ResolveOutcome,
    /// The host calls of the final (complete) run, in order.
    pub calls: Vec<Call>,
    /// The probe of the final run.
    pub probe: Probe,
}

impl Run {
    pub fn count(&self, f: impl Fn(&Call) -> bool) -> usize {
        self.calls.iter().filter(|c| f(c)).count()
    }

    /// The indices of the `Execute` calls, in order.
    pub fn executed(&self) -> Vec<usize> {
        self.calls
            .iter()
            .filter_map(|c| match c {
                Call::Execute { index, .. } => Some(*index),
                _ => None,
            })
            .collect()
    }

    /// The final-step calls, in order.
    pub fn final_steps(&self) -> Vec<Call> {
        self.calls
            .iter()
            .filter(|c| c.is_final_step())
            .cloned()
            .collect()
    }
}

/// Drives a session answering each pending request with the next answer (one at a time).
/// While a request is pending, asserts the visible state is the untouched base (REQ-NET-003)
/// and that the suspended run left its own state unchanged. Panics if the session fails, an
/// answer is rejected, the answers run out, or answers remain.
pub fn drive(fake: &Fake, answers: &[ChoiceResponse]) -> Run {
    match try_drive(fake, answers) {
        Ok(run) => run,
        Err(e) => panic!("the session failed: {e}"),
    }
}

/// As [`drive`], but returns the session error instead of panicking on it.
pub fn try_drive(fake: &Fake, answers: &[ChoiceResponse]) -> Result<Run, ChoiceError> {
    let base_hash = fake.state_hash();
    let mut session = start(fake)?;
    let mut requests = Vec::new();
    let mut next = answers.iter();
    loop {
        match session.status() {
            Status::Pending(p) => {
                let p = p.clone();
                assert_eq!(
                    session.state_hash(),
                    base_hash,
                    "the base hash changed while request {} was pending",
                    p.request_id
                );
                let probe = fake.log.probe().expect("the pending run left a probe");
                assert!(
                    matches!(probe.result, Err(Interrupt::Pending(_))),
                    "pending session but the run returned {:?}",
                    probe.result
                );
                assert_eq!(
                    probe.before, probe.after,
                    "resolve_top changed the caller's state before suspending"
                );
                let Some(a) = next.next() else {
                    panic!(
                        "out of answers at request {}: {:?}",
                        p.request_id, p.payload
                    );
                };
                requests.push(p.clone());
                session.submit(p.request_id, a.clone())?;
            }
            Status::Done { state, output } => {
                assert!(
                    next.next().is_none(),
                    "answers remain after resolution finished with {output:?}"
                );
                return Ok(Run {
                    requests,
                    state: state.clone(),
                    final_hash: session.state_hash(),
                    outcome: *output,
                    calls: fake.log.calls(),
                    probe: fake.log.probe().expect("the run left a probe"),
                });
            }
        }
    }
}

/// Runs a session expected to fail with an `Interrupt::Error`; returns the probe of the
/// failing run and asserts the caller's state was left unchanged.
pub fn expect_error(fake: &Fake) -> Probe {
    let r = start(fake);
    assert!(r.is_err(), "expected the session to fail");
    let probe = fake.log.probe().expect("the run left a probe");
    assert!(
        matches!(probe.result, Err(Interrupt::Error(_))),
        "expected Interrupt::Error, got {:?}",
        probe.result
    );
    assert_eq!(
        probe.before, probe.after,
        "resolve_top changed the caller's state on error"
    );
    probe
}

// ---------------------------------------------------------------------------------------------
// expectations
// ---------------------------------------------------------------------------------------------

/// The source view the brief specifies for `entry` given the fake (S2).
pub fn expected_view(fake: &Fake, entry: &StackEntry) -> SourceView {
    if entry.source.is_some() && !fake.source_in_zone {
        SourceView::LastKnown
    } else {
        SourceView::Current
    }
}

/// The destination resolve_top passes to `move_spell` for a route (S9).
pub fn destination_of(route: FinalRoute) -> Option<SpellDestination> {
    match route {
        FinalRoute::Graveyard => Some(SpellDestination::Graveyard),
        FinalRoute::Exile(_) => Some(SpellDestination::Exile),
        FinalRoute::ShuffleIntoLibrary => Some(SpellDestination::ShuffleIntoLibrary),
        FinalRoute::Hand => Some(SpellDestination::Hand),
        _ => None,
    }
}

/// A `TargetCheck` from slices.
pub fn check(legal: &[(u32, ChoiceTarget)], illegal: &[(u32, ChoiceTarget)]) -> TargetCheck {
    TargetCheck {
        legal: legal.iter().map(|&(s, t)| rec(s, t)).collect(),
        illegal: illegal.iter().map(|&(s, t)| rec(s, t)).collect(),
    }
}

/// Asserts every `Execute` call of `run` received `entry`, `targets` and `view`, and that the
/// indices are exactly `0..entry.instructions.len()` in order.
pub fn assert_all_executed(run: &Run, entry: &StackEntry, targets: &TargetCheck, view: SourceView) {
    let n = entry.instructions.len();
    assert_eq!(
        run.executed(),
        (0..n).collect::<Vec<_>>(),
        "instruction order"
    );
    for c in &run.calls {
        if let Call::Execute {
            entry: e,
            targets: t,
            source,
            ..
        } = c
        {
            assert_eq!(
                e, entry,
                "execute_instruction got a different entry snapshot"
            );
            assert_eq!(
                t, targets,
                "execute_instruction got a different TargetCheck"
            );
            assert_eq!(
                *source, view,
                "execute_instruction got a different SourceView"
            );
        }
    }
}
