// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for SRS 7.1 steps 7-9 of casting: the mana-ability window, paying the locked
//! total cost and the commit, through `casting::pay_total_cost` on a fake host (REQ-CAST-001,
//! REQ-CORE-005; CR 601.2e-i, 603.3, 605.1a-b, 605.3a-c, 605.4a, 106.6, 118.3, 118.3a-c, 118.6,
//! 702.51b, 702.126b, 734.1, 734.2). Black-box: written from the work-item brief only. Every
//! name is invented and neutral (R5).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::casting::{
    CostBasis, LockedCost, ManaActivation, ManaComponent, PayError, PayOutcome, PayState,
    PayStopReason, PaymentMethodOffer, SymbolChoice, determine_total_cost, pay_total_cost,
};
use fineprint_core::choice::{
    ChoiceContext, ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceType, ChoiceValue,
    Interrupt, PendingChoiceRequest, Status,
};
use fineprint_core::layers::CostStages;
use fineprint_core::mana::{
    ManaPool, ManaRestriction, ManaRider, ManaType, ManaUnit, SpendPurpose,
};
use fineprint_core::memory::SpellHistory;
use fineprint_core::txn::{Transactional, Transactions};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::mana::ManaCostDSL;

// ---------------------------------------------------------------------------------------------
// The fake host
// ---------------------------------------------------------------------------------------------

const P1: PlayerId = PlayerId::new(1);
const SPELL: ObjectId = ObjectId::new(100);

fn obj(n: u64) -> ObjectId {
    ObjectId::new(n)
}

/// A scripted mana ability.
#[derive(Clone, Debug, Default)]
struct Script {
    /// Units added when it resolves.
    adds: Vec<ManaUnit>,
    alternate: Option<Vec<ManaUnit>>,
    /// A unit of this type is removed from the pool as its cost (a mana ability paid with mana).
    costs: Option<ManaType>,
    /// Reported as library-touching.
    library_touching: bool,
    /// Added to `library_mills` when it resolves.
    mills: u64,
    /// The cost includes {T}: once activated, the source is tapped, so the host no longer reports
    /// the ability as available and a second activation fails (CR 118.3).
    taps: bool,
    /// When it resolves, this source is untapped.
    untaps: Option<u64>,
    /// Available only while the pool holds a unit of the `costs` type (its mana cost is payable
    /// now).
    needs_pool: bool,
    /// Listed as available, but the host refuses every activation.
    refuse: bool,
}

/// How the host answers `PayState::last_activation_removed` (CR-016).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Report {
    /// The provided default: `None` (removal inferred by `casting::pay`).
    Off,
    /// The host reports exactly the pool indices its last activation removed.
    Honest,
    /// The host reports an invalid list (an index out of range).
    OutOfRange,
    /// The host reports an invalid list (a duplicate index).
    Duplicate,
}

/// How a non-mana cost item behaves when paid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItemMode {
    Ok,
    OkLibrary,
    Unpayable,
}

/// How the payment-method hook changes the remaining mana.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MethodMode {
    /// One generic less per object used (saturating).
    PerObject,
    /// Tries to make the remaining mana larger (a misbehaving method).
    Inflate,
}

/// The fake host. Every field takes part in the hash; `marks` and `library_mills` are the
/// fields `carry_durable` carries.
#[derive(Clone, Debug)]
struct FakeState {
    prio: Option<PlayerId>,
    pools: BTreeMap<PlayerId, ManaPool>,
    empty_pool: ManaPool,
    life: BTreeMap<PlayerId, u64>,
    waiting_triggers: Vec<String>,
    history: Option<SpellHistory>,
    /// Every host call that changes something, in order.
    calls: Vec<String>,
    activations: BTreeMap<(ObjectId, String), u32>,
    /// A log of effects; carried by `carry_durable` (appended suffix).
    marks: Vec<String>,
    /// A counter of library-touching effects; carried by `carry_durable` (delta).
    library_mills: u64,
    abilities: BTreeMap<(ObjectId, String), Script>,
    items: Vec<(CostAST, bool, ItemMode, String)>,
    purpose_tags: Vec<String>,
    offers: Vec<(String, Vec<ObjectId>)>,
    method_mode: MethodMode,
    used_for_methods: Vec<ObjectId>,
    cast_triggers: Vec<String>,
    /// Tapped sources (CR 118.3: a {T} cost needs an untapped source).
    tapped: BTreeSet<ObjectId>,
    /// When set, the offered method objects are only the untapped ones.
    offers_untapped_only: bool,
    /// When set, `carry_durable` also carries the changes to the pool, the tapped sources and
    /// the activation counts (the full effect of a mana ability that is not reversed).
    carry_mana: bool,
    /// How `last_activation_removed` answers (CR-016).
    report: Report,
    /// CR-016 transient bookkeeping of the last successful activation: the indices it removed.
    /// Excluded from `state_hash`.
    last_removed: Option<Vec<usize>>,
    /// Transient bookkeeping, excluded from `state_hash` (as `last_removed` is): one record per
    /// successful activation, in order, of the units it removed from the pool (by host identity)
    /// and the units it added (in order, with their identities). `carry_durable` replays the
    /// records of the carried step.
    step_records: Vec<StepRecord>,
    /// Test-host identity of every pool unit, in pool order (see `sync_unit_ids`), so a replayed
    /// step removes the occurrence it spent, not an equal unit. Excluded from `state_hash`.
    unit_ids: BTreeMap<PlayerId, Vec<(u64, ManaUnit)>>,
    /// The last unit identity issued. Excluded from `state_hash`.
    next_unit_id: u64,
}

/// What one activation did to the pool: the identities of the units it removed and the units it
/// added, in order, with their identities.
#[derive(Clone, Debug, Default)]
struct StepRecord {
    removed: Vec<u64>,
    added: Vec<(u64, ManaUnit)>,
}

/// Aligns the host identities `tagged` with `pool`: every unit the host tagged before keeps its
/// identity (the tags are matched in order), every other unit gets a fresh one from `next`. The
/// host's own pool changes (activations, durable replay) keep `tagged` in step with the pool, so
/// this only tags units the host did not track: the initial pool and the payment's spend through
/// `mana_pool_mut`, which no durable step replays. It is a pure function of its inputs, so every
/// clone of one state tags its units alike.
fn sync_unit_ids(tagged: &mut Vec<(u64, ManaUnit)>, next: &mut u64, pool: &[ManaUnit]) {
    if tagged.len() == pool.len() && tagged.iter().zip(pool).all(|((_, t), u)| t == u) {
        return;
    }
    let mut out = Vec::with_capacity(pool.len());
    let mut cursor = 0;
    for u in pool {
        let found = tagged
            .get(cursor..)
            .unwrap_or_default()
            .iter()
            .position(|(_, t)| t == u);
        if let Some(k) = found {
            out.push(tagged[cursor + k].clone());
            cursor += k + 1;
        } else {
            *next += 1;
            out.push((*next, u.clone()));
        }
    }
    *tagged = out;
}

impl FakeState {
    fn new() -> FakeState {
        let mut pools = BTreeMap::new();
        pools.insert(P1, ManaPool::default());
        let mut life = BTreeMap::new();
        life.insert(P1, 20);
        FakeState {
            prio: Some(P1),
            pools,
            empty_pool: ManaPool::default(),
            life,
            waiting_triggers: Vec::new(),
            history: None,
            calls: Vec::new(),
            activations: BTreeMap::new(),
            marks: Vec::new(),
            library_mills: 0,
            abilities: BTreeMap::new(),
            items: Vec::new(),
            purpose_tags: vec!["spell".to_owned()],
            offers: Vec::new(),
            method_mode: MethodMode::PerObject,
            used_for_methods: Vec::new(),
            cast_triggers: vec!["test.cast_trigger_a".to_owned()],
            tapped: BTreeSet::new(),
            offers_untapped_only: false,
            carry_mana: false,
            report: Report::Off,
            last_removed: None,
            step_records: Vec::new(),
            unit_ids: BTreeMap::new(),
            next_unit_id: 0,
        }
    }

    /// Tags the untracked units of `player`'s pool (`sync_unit_ids`).
    fn sync_ids(&mut self, player: PlayerId) {
        let pool = self.pools.entry(player).or_default();
        let tagged = self.unit_ids.entry(player).or_default();
        sync_unit_ids(tagged, &mut self.next_unit_id, pool.units());
    }

    /// The host identities of P1's pool units, in pool order.
    fn pool_ids(&self) -> Vec<u64> {
        let mut s = self.clone();
        s.sync_ids(P1);
        s.unit_ids[&P1].iter().map(|(id, _)| *id).collect()
    }

    fn with_tapped(mut self, source: u64) -> FakeState {
        self.tapped.insert(obj(source));
        self
    }

    fn with_units(mut self, units: &[ManaUnit]) -> FakeState {
        let pool = self.pools.entry(P1).or_default();
        for u in units {
            pool.add(u.clone());
        }
        self
    }

    fn with_ability(mut self, source: u64, id: &str, script: Script) -> FakeState {
        self.abilities.insert((obj(source), id.to_owned()), script);
        self
    }

    fn with_item(mut self, item: CostAST, late: bool, mode: ItemMode, label: &str) -> FakeState {
        self.items.push((item, late, mode, label.to_owned()));
        self
    }

    fn pool(&self) -> &ManaPool {
        &self.pools[&P1]
    }

    fn activation_count(&self, source: u64, id: &str) -> u32 {
        self.activations
            .get(&(obj(source), id.to_owned()))
            .copied()
            .unwrap_or(0)
    }

    /// The state without the carried fields, for "the rest equals the checkpoint".
    fn non_durable(&self) -> FakeState {
        let mut s = self.clone();
        s.marks.clear();
        s.library_mills = 0;
        s
    }

    fn item(&self, item: &CostAST) -> Option<&(CostAST, bool, ItemMode, String)> {
        self.items.iter().find(|(i, ..)| i == item)
    }
}

/// Removes the lowest-index unit of type `t`; returns its index.
fn remove_one(pool: &mut ManaPool, t: ManaType) -> Option<usize> {
    let k = pool.units().iter().position(|u| u.mana_type == t)?;
    remove_at(pool, k);
    Some(k)
}

fn remove_at(pool: &mut ManaPool, k: usize) {
    let units = pool.units().to_vec();
    let mut rebuilt = ManaPool::default();
    for (i, u) in units.into_iter().enumerate() {
        if i != k {
            rebuilt.add(u);
        }
    }
    *pool = rebuilt;
}

impl Transactional for FakeState {
    fn state_hash(&self) -> Digest {
        // CR-016: the removal report is transient bookkeeping, outside the hash.
        let mut s = self.clone();
        s.last_removed = None;
        s.step_records.clear();
        s.unit_ids.clear();
        s.next_unit_id = 0;
        leaf_digest(format!("{s:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.prio
    }

    fn carry_durable(mut restored: FakeState, before: &FakeState, after: &FakeState) -> FakeState {
        restored.library_mills = restored
            .library_mills
            .saturating_add(after.library_mills.saturating_sub(before.library_mills));
        restored
            .marks
            .extend_from_slice(after.marks.get(before.marks.len()..).unwrap_or_default());
        if after.carry_mana {
            // CR 734.1: the whole effect of a mana ability that is not reversed stays.
            for s in after.tapped.difference(&before.tapped) {
                restored.tapped.insert(*s);
            }
            for s in before.tapped.difference(&after.tapped) {
                restored.tapped.remove(s);
            }
            for (k, n) in &after.activations {
                let delta = n.saturating_sub(before.activations.get(k).copied().unwrap_or(0));
                if delta > 0 {
                    *restored.activations.entry(k.clone()).or_insert(0) += delta;
                }
            }
            // The step's own record, not a multiset difference: an activation that spends a unit
            // and adds an equal one moves it to the end of the pool. The removed units go first
            // (each the unit of the restored pool with the spent unit's host identity, never an
            // equal unit found by value), then the additions are appended in recorded order after
            // the survivors. A record whose spent unit is not in the restored pool (it came from
            // an activation that was reversed, which only a host breaking CR-016 lets happen)
            // leaves the pool unchanged: mana is never created from a spend that cannot be
            // replayed.
            let records = after
                .step_records
                .get(before.step_records.len()..)
                .unwrap_or_default();
            restored.sync_ids(P1);
            let tagged = restored.unit_ids.entry(P1).or_default();
            for record in records {
                let mut trial = tagged.clone();
                let mut complete = true;
                for gone in &record.removed {
                    match trial.iter().position(|(id, _)| id == gone) {
                        Some(k) => {
                            trial.remove(k);
                        }
                        None => complete = false,
                    }
                }
                if !complete {
                    continue;
                }
                trial.extend(record.added.iter().cloned());
                *tagged = trial;
            }
            let mut pool = ManaPool::default();
            for (_, u) in tagged.iter() {
                pool.add(u.clone());
            }
            restored.pools.insert(P1, pool);
            // Identities issued by the carried step are never issued again.
            restored.next_unit_id = restored.next_unit_id.max(after.next_unit_id);
        }
        restored
    }
}

impl PayState for FakeState {
    fn mana_pool(&self, player: PlayerId) -> &ManaPool {
        self.pools.get(&player).unwrap_or(&self.empty_pool)
    }

    fn mana_pool_mut(&mut self, player: PlayerId) -> &mut ManaPool {
        self.calls.push("pool_mut".to_owned());
        self.pools.entry(player).or_default()
    }

    fn available_mana_abilities(&self, _player: PlayerId) -> Vec<(ObjectId, String)> {
        self.abilities
            .iter()
            .filter(|((src, _), script)| !(script.taps && self.tapped.contains(src)))
            .filter(|(_, script)| {
                !(script.needs_pool && script.costs.is_some_and(|t| self.pool().count(t) == 0))
            })
            .map(|(k, _)| k.clone())
            .collect()
    }

    fn activate_mana_ability(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
    ) -> Result<ManaActivation, PayError> {
        self.activate_mana_ability_with_output(player, source, ability_id, 0)
    }

    fn mana_output_count(&self, _: PlayerId, source: ObjectId, ability: &str) -> usize {
        if self
            .abilities
            .get(&(source, ability.to_owned()))
            .is_some_and(|script| script.alternate.is_some())
        {
            2
        } else {
            1
        }
    }

    fn activate_mana_ability_with_output(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
        output: usize,
    ) -> Result<ManaActivation, PayError> {
        let key = (source, ability_id.to_owned());
        let Some(script) = self.abilities.get(&key).cloned() else {
            return Err(PayError::Illegal("test: unknown mana ability".to_owned()));
        };
        if script.refuse || (script.taps && self.tapped.contains(&source)) {
            return Err(PayError::Unpayable);
        }
        let mut removed = Vec::new();
        let mut record = StepRecord::default();
        self.sync_ids(player);
        if let Some(t) = script.costs {
            let pool = self.pools.entry(player).or_default();
            match remove_one(pool, t) {
                Some(k) => {
                    removed.push(k);
                    let tagged = self.unit_ids.entry(player).or_default();
                    record.removed.push(tagged.remove(k).0);
                }
                None => return Err(PayError::Unpayable),
            }
        }
        if script.taps {
            self.tapped.insert(source);
        }
        if let Some(u) = script.untaps {
            self.tapped.remove(&obj(u));
        }
        self.last_removed = match self.report {
            Report::Off => None,
            Report::Honest => Some(removed),
            Report::OutOfRange => Some(vec![99]),
            Report::Duplicate => Some(vec![0, 0]),
        };
        *self.activations.entry(key).or_insert(0) += 1;
        self.calls.push(format!("activate:{ability_id}"));
        self.marks.push(format!("activate:{ability_id}"));
        self.library_mills += script.mills;
        let pool = self.pools.entry(player).or_default();
        let tagged = self.unit_ids.entry(player).or_default();
        let produced = match output {
            0 => script.adds,
            1 => script.alternate.expect("valid alternate"),
            _ => panic!("unknown output index"),
        };
        for u in produced {
            self.next_unit_id += 1;
            tagged.push((self.next_unit_id, u.clone()));
            record.added.push((self.next_unit_id, u.clone()));
            pool.add(u);
        }
        self.step_records.push(record);
        Ok(ManaActivation {
            library_touching: script.library_touching,
        })
    }

    // CR-016: the host reports the pool units its last activation removed (`Report::Off` keeps
    // the provided default, `None`).
    fn last_activation_removed(&self, _player: PlayerId) -> Option<Vec<usize>> {
        self.last_removed.clone()
    }

    fn cost_is_late(&self, _player: PlayerId, item: &CostAST) -> bool {
        self.item(item).is_some_and(|(_, late, ..)| *late)
    }

    fn pay_cost_item(
        &mut self,
        _player: PlayerId,
        _stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        let Some((_, _, mode, label)) = self.item(item).cloned() else {
            return Err(PayError::Illegal("test: unknown cost item".to_owned()));
        };
        match mode {
            ItemMode::Unpayable => Err(PayError::Unpayable),
            ItemMode::Ok | ItemMode::OkLibrary => {
                self.calls.push(format!("item:{label}"));
                self.marks.push(format!("item:{label}"));
                let library_touching = mode == ItemMode::OkLibrary;
                if library_touching {
                    self.library_mills += 1;
                }
                Ok(ManaActivation { library_touching })
            }
        }
    }

    fn pay_life(&mut self, player: PlayerId, amount: u64) -> Result<(), PayError> {
        let life = self.life.entry(player).or_insert(0);
        if *life < amount {
            return Err(PayError::Unpayable);
        }
        *life -= amount;
        self.calls.push(format!("life:{amount}"));
        Ok(())
    }

    fn payment_methods(
        &self,
        _player: PlayerId,
        _stack_object: ObjectId,
        _cost: &LockedCost,
    ) -> Vec<PaymentMethodOffer> {
        self.offers
            .iter()
            .map(|(label, eligible)| PaymentMethodOffer {
                label: label.clone(),
                eligible: eligible
                    .iter()
                    .filter(|o| !(self.offers_untapped_only && self.tapped.contains(o)))
                    .copied()
                    .collect(),
            })
            .collect()
    }

    fn apply_payment_method(
        &mut self,
        _player: PlayerId,
        _stack_object: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<ManaComponent, PayError> {
        self.calls.push(format!("method:{}", offer.label));
        self.used_for_methods.extend_from_slice(objects);
        let mut r = *remaining;
        match self.method_mode {
            MethodMode::PerObject => {
                r.generic = r.generic.saturating_sub(objects.len() as u64);
            }
            MethodMode::Inflate => {
                r.generic = r.generic.saturating_add(5);
            }
        }
        Ok(r)
    }

    fn record_cast(&mut self, _player: PlayerId, _stack_object: ObjectId, history: SpellHistory) {
        self.calls.push("record_cast".to_owned());
        self.history = Some(history);
    }

    fn queue_cast_triggers(&mut self, _player: PlayerId, _stack_object: ObjectId) {
        self.calls.push("queue_cast_triggers".to_owned());
        let t = self.cast_triggers.clone();
        self.waiting_triggers.extend(t);
    }

    fn purpose(&self, _player: PlayerId, _stack_object: ObjectId) -> SpendPurpose {
        SpendPurpose::new(self.purpose_tags.iter().map(String::as_str))
    }
}

// ---------------------------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------------------------

fn red(src: u64) -> ManaUnit {
    ManaUnit::new(ManaType::Red, obj(src))
}

fn green(src: u64) -> ManaUnit {
    ManaUnit::new(ManaType::Green, obj(src))
}

fn locked_with(cost: &str, choices: &[SymbolChoice], other: Vec<CostAST>) -> LockedCost {
    let mc = ManaCostDSL::parse(cost).expect("parses");
    let basis = CostBasis::from_mana_cost(Some(&mc), None, choices, other).expect("basis");
    determine_total_cost(&basis, &[], &CostStages::default(), &[]).expect("locked")
}

fn locked(cost: &str) -> LockedCost {
    locked_with(cost, &[], Vec::new())
}

fn locked_unpayable() -> LockedCost {
    let basis = CostBasis::from_mana_cost(None, None, &[], Vec::new()).expect("basis");
    determine_total_cost(&basis, &[], &CostStages::default(), &[]).expect("locked")
}

fn base_history() -> SpellHistory {
    SpellHistory {
        x_value: Some(3),
        cast_face: Some("test.face_a".to_owned()),
        ..SpellHistory::default()
    }
}

/// What one run of the procedure left behind.
struct Run {
    result: Result<PayOutcome, Interrupt>,
    pre: FakeState,
    pre_hash: Digest,
    /// Open transactions after the call.
    depth: usize,
}

type Proc = Box<dyn Fn(&mut FakeState, &mut ChoiceContext<'_>) -> Result<Run, Interrupt>>;

/// The procedure: a cast checkpoint, then `pay_total_cost`. `Interrupt::Pending` propagates;
/// `Interrupt::Error` is captured in the output so the test can inspect the state.
fn procedure(lc: LockedCost) -> Proc {
    Box::new(move |state, ctx| {
        let pre = state.clone();
        let pre_hash = pre.state_hash();
        let mut txn = Transactions::new(state.clone());
        let cp = txn.checkpoint();
        let result = pay_total_cost(&mut txn, cp, ctx, P1, SPELL, &lc, base_history());
        let result = match result {
            Err(Interrupt::Pending(p)) => return Err(Interrupt::Pending(p)),
            other => other,
        };
        let depth = txn.depth();
        *state = txn.state().clone();
        Ok(Run {
            result,
            pre,
            pre_hash,
            depth,
        })
    })
}

type Session = ChoiceSession<FakeState, Run, Proc>;

fn start(state: FakeState, lc: &LockedCost) -> Session {
    ChoiceSession::start(state, procedure(lc.clone())).expect("starts")
}

/// Starts and answers each pending request in turn.
fn drive(state: FakeState, lc: &LockedCost, answers: &[ChoiceResponse]) -> Session {
    let mut s = start(state, lc);
    for a in answers {
        let id = s.pending().expect("a pending request").request_id;
        s.submit(id, a.clone()).expect("valid answer");
    }
    s
}

fn done(s: &Session) -> (&FakeState, &Run) {
    match s.status() {
        Status::Done { state, output } => (state, output),
        Status::Pending(r) => panic!("still pending: {:?}", r.payload),
    }
}

fn pay_with(abilities: &[(u64, &str)]) -> ChoiceResponse {
    ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: Vec::new(),
        mana_abilities: abilities
            .iter()
            .map(|(s, id)| (obj(*s), (*id).to_owned()))
            .collect(),
    }
}

fn pay_plain() -> ChoiceResponse {
    pay_with(&[])
}

struct Ask {
    locked_total: String,
    methods: Vec<(String, Vec<ObjectId>)>,
    mana_abilities: Vec<(ObjectId, String)>,
    auto_pay: bool,
    optional: bool,
    cancellable: bool,
}

fn ask_of(r: &PendingChoiceRequest) -> Ask {
    assert_eq!(r.choice_type, ChoiceType::PayManaAndCosts);
    assert_eq!(r.chooser, P1);
    match &r.payload {
        ChoicePayload::PayManaAndCosts {
            locked_total,
            methods,
            mana_abilities,
            auto_pay,
            optional,
            cancellable,
        } => Ask {
            locked_total: locked_total.clone(),
            methods: methods.clone(),
            mana_abilities: mana_abilities.clone(),
            auto_pay: *auto_pay,
            optional: *optional,
            cancellable: *cancellable,
        },
        other => panic!("unexpected payload {other:?}"),
    }
}

/// Asserts a rollback/cancel left exactly the pre-cast state (apart from carried fields when
/// `durable` is set), kept priority, queued no trigger and recorded no history.
fn assert_restored(state: &FakeState, run: &Run) {
    assert_eq!(run.depth, 0, "the cast checkpoint is closed");
    assert_eq!(state.prio, Some(P1), "CR 734.2: priority kept");
    assert_eq!(
        state.waiting_triggers, run.pre.waiting_triggers,
        "CR 734.1: no triggers"
    );
    assert!(state.history.is_none(), "no history recorded");
    assert_eq!(
        state.non_durable().state_hash(),
        run.pre.non_durable().state_hash()
    );
}

fn rolled_back(run: &Run) -> (&PayStopReason, Digest, Option<PlayerId>) {
    match &run.result {
        Ok(PayOutcome::RolledBack(rb)) => (&rb.reason, rb.state_hash, rb.priority_player),
        other => panic!("expected RolledBack, got {:?}", other.as_ref().err()),
    }
}

// ---------------------------------------------------------------------------------------------
// D1. Committed payment
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001: {1}{R} is paid from the pool: history recorded (CR 601.2i), `record_cast` then
/// `queue_cast_triggers` once each, the spent units reported, the excess left in the pool
/// (CR 118.3a), the state changed (CR 601.2h, 601.2i, 603.3).
#[test]
fn req_cast_001_committed_payment() {
    // CR 601.2h, CR 601.2i, CR 603.3, CR 118.3a
    let st = FakeState::new().with_units(&[red(1), green(2), green(2)]);
    let lc = locked("{1}{R}");
    let s = drive(st, &lc, &[pay_plain()]);
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed");
    };
    assert_eq!(spent, &vec![red(1), green(2)]);
    assert_eq!(state.pool().units(), &[green(2)], "excess mana stays");
    assert_eq!(run.depth, 0, "the cast checkpoint is committed");
    let rc: Vec<&String> = state
        .calls
        .iter()
        .filter(|c| *c == "record_cast" || *c == "queue_cast_triggers")
        .collect();
    assert_eq!(rc, vec!["record_cast", "queue_cast_triggers"]);
    assert_eq!(
        state.waiting_triggers,
        vec!["test.cast_trigger_a".to_owned()]
    );
    let h = state.history.as_ref().expect("history recorded");
    assert_eq!(h.x_value, Some(3), "built from base_history");
    assert_eq!(h.cast_face.as_deref(), Some("test.face_a"));
    assert!(!h.costs_paid.is_empty(), "the mana payment is a paid cost");
    assert_eq!(h.mana_spent.values().sum::<i64>(), 2);
    assert_eq!(h.mana_spent.len(), 2, "red and green are separate colors");
    assert_ne!(state.state_hash(), run.pre_hash);
}

/// REQ-CAST-001: mana spent is summed per (color, source type): two red units from one source
/// give one entry of 2 (CR 601.2i).
#[test]
fn req_cast_001_mana_spent_is_summed() {
    // CR 601.2i
    let st = FakeState::new().with_units(&[red(1), red(1)]);
    let s = drive(st, &locked("{R}{R}"), &[pay_plain()]);
    let (state, run) = done(&s);
    assert!(matches!(run.result, Ok(PayOutcome::Committed { .. })));
    let h = state.history.as_ref().expect("history");
    assert_eq!(h.mana_spent.len(), 1);
    assert_eq!(h.mana_spent.values().copied().collect::<Vec<_>>(), vec![2]);
    assert!(state.pool().is_empty());
}

// ---------------------------------------------------------------------------------------------
// D2. The mana-ability window
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001: with an empty pool the request lists the available mana abilities and offers
/// no auto-pay; activating one adds R and pays; it is activated exactly once; auto-pay is offered
/// when the pool already suffices (CR 601.2g, 605.3a, 605.3b, 118.3c).
#[test]
fn req_cast_001_mana_ability_window() {
    // CR 601.2g, CR 605.3a, CR 605.3b, CR 118.3c
    let st = FakeState::new()
        .with_ability(
            5,
            "test.ability_b",
            Script {
                adds: vec![green(5)],
                ..Script::default()
            },
        )
        .with_ability(
            3,
            "test.ability_a",
            Script {
                adds: vec![red(3)],
                ..Script::default()
            },
        );
    let lc = locked("{R}");
    let s = start(st.clone(), &lc);
    let ask = ask_of(s.pending().expect("asks"));
    assert_eq!(
        ask.mana_abilities,
        vec![
            (obj(3), "test.ability_a".to_owned()),
            (obj(5), "test.ability_b".to_owned())
        ]
    );
    assert_eq!(ask.mana_abilities, st.available_mana_abilities(P1));
    assert!(!ask.auto_pay, "the empty pool does not suffice");
    assert!(!ask.optional);
    assert!(ask.cancellable);
    assert!(ask.methods.is_empty(), "no offers: no methods");
    assert!(!ask.locked_total.is_empty());

    // CR-015: the activating answer is followed by a second request; the plain answer pays.
    let s = drive(
        st.clone(),
        &lc,
        &[pay_with(&[(3, "test.ability_a")]), pay_plain()],
    );
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed");
    };
    assert_eq!(spent, &vec![red(3)]);
    assert_eq!(state.activation_count(3, "test.ability_a"), 1);
    assert_eq!(state.activation_count(5, "test.ability_b"), 0);
    assert!(state.pool().is_empty());

    // Auto-pay is offered when the pool already suffices, and pays from it.
    let st2 = st.clone().with_units(&[red(9)]);
    let s2 = start(st2.clone(), &lc);
    assert!(ask_of(s2.pending().expect("asks")).auto_pay);
    let auto = ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: Vec::new(),
        mana_abilities: Vec::new(),
    };
    let s2 = drive(st2, &lc, &[auto]);
    let (state2, run2) = done(&s2);
    assert!(matches!(run2.result, Ok(PayOutcome::Committed { .. })));
    assert!(state2.pool().is_empty());
    assert_eq!(state2.activation_count(3, "test.ability_a"), 0);

    // Different locked totals display differently.
    let other = start(st, &locked("{R}{R}"));
    assert_ne!(
        ask_of(other.pending().expect("asks")).locked_total,
        ask.locked_total
    );
}

/// REQ-CAST-001: `{0}` asks nothing and commits (CR 118.5, 601.2g).
#[test]
fn req_cast_001_zero_mana_no_ask() {
    // CR 118.5, CR 601.2g
    let st = FakeState::new().with_units(&[red(1)]);
    let s = start(st, &locked("{0}"));
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed");
    };
    assert!(spent.is_empty());
    assert_eq!(state.pool().units(), &[red(1)]);
    assert!(state.history.is_some());
}

// ---------------------------------------------------------------------------------------------
// D3. ACCEPTANCE: an unpayable cost rolls back
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001, REQ-CORE-005 (acceptance): {R}{R} with one R rolls back: UnpayableMana, the
/// pre-cast hash, priority kept, no triggers, no history, and a non-library mana ability
/// activated in the window is reversed by default (CR 601.2h, 601.2e, 734.1, 734.2, 118.3).
#[test]
fn req_cast_001_unpayable_cost_rolls_back() {
    // CR 601.2h, CR 601.2e, CR 734.1, CR 734.2, CR 118.3
    let st = FakeState::new().with_units(&[red(1)]).with_ability(
        4,
        "test.ability_a",
        Script {
            adds: vec![green(4)],
            ..Script::default()
        },
    );
    let s = drive(
        st.clone(),
        &locked("{R}{R}"),
        // CR-015: a second (plain) answer ends the window.
        &[pay_with(&[(4, "test.ability_a")]), pay_plain()],
    );
    let (state, run) = done(&s);
    let (reason, hash, prio) = rolled_back(run);
    assert!(matches!(reason, PayStopReason::UnpayableMana), "{reason:?}");
    assert_eq!(hash, run.pre_hash);
    assert_eq!(
        state.state_hash(),
        run.pre_hash,
        "state equals the pre-cast state"
    );
    assert_eq!(state.state_hash(), st.state_hash());
    assert_eq!(prio, Some(P1));
    assert_restored(state, run);
    assert_eq!(state.activation_count(4, "test.ability_a"), 0, "reversed");
    assert_eq!(state.pool().units(), &[red(1)]);
    assert_eq!(state.library_mills, 0);
    assert!(state.marks.is_empty());

    // Without any activation, too.
    let s = drive(st.clone(), &locked("{R}{R}"), &[pay_plain()]);
    let (state, run) = done(&s);
    let (reason, hash, _) = rolled_back(run);
    assert!(matches!(reason, PayStopReason::UnpayableMana));
    assert_eq!(hash, st.state_hash());
    assert_eq!(state.state_hash(), st.state_hash());
}

// ---------------------------------------------------------------------------------------------
// D4. ACCEPTANCE: library-touching survives the rollback
// ---------------------------------------------------------------------------------------------

fn library_state(library_touching: bool) -> FakeState {
    FakeState::new()
        .with_units(&[red(1)])
        .with_ability(
            6,
            "test.ability_lib",
            Script {
                adds: vec![green(6)],
                library_touching,
                mills: 2,
                ..Script::default()
            },
        )
        .with_ability(
            7,
            "test.ability_plain",
            Script {
                adds: vec![green(7)],
                ..Script::default()
            },
        )
}

/// REQ-CAST-001, REQ-CORE-005 (acceptance): a library-touching mana-ability effect survives the
/// rollback of an unpayable cast (carried as a durable sub-transaction), the non-library mana
/// ability's effect and mana are gone, and the rest equals the checkpoint; with
/// `library_touching: false` the same effect is rolled back (CR 734.1, 605.1b, 601.2h).
#[test]
fn req_cast_001_library_touching_survives_rollback() {
    // CR 734.1 "Players may not reverse actions that moved cards to a library ...", CR 605.1b,
    // CR 601.2h
    let answer = pay_with(&[(7, "test.ability_plain"), (6, "test.ability_lib")]);
    let lc = locked("{R}{R}");

    let st = library_state(true);
    // CR-015: the activating answer is followed by a second request, answered plainly.
    let s = drive(st.clone(), &lc, &[answer.clone(), pay_plain()]);
    let (state, run) = done(&s);
    let (reason, _, prio) = rolled_back(run);
    assert!(matches!(reason, PayStopReason::UnpayableMana));
    assert_eq!(prio, Some(P1));
    assert_eq!(state.library_mills, 2, "the library effect is carried");
    assert_eq!(state.marks, vec!["activate:test.ability_lib".to_owned()]);
    assert_eq!(
        state.pool().units(),
        &[red(1)],
        "the non-library mana is gone"
    );
    assert_eq!(state.activation_count(7, "test.ability_plain"), 0);
    assert_restored(state, run);

    // Contrast: not library-touching, so reversed with the action.
    let st = library_state(false);
    let s = drive(st.clone(), &lc, &[answer, pay_plain()]);
    let (state, run) = done(&s);
    let (_, hash, _) = rolled_back(run);
    assert_eq!(state.library_mills, 0);
    assert!(state.marks.is_empty());
    assert_eq!(state.state_hash(), st.state_hash());
    assert_eq!(hash, st.state_hash());
}

/// REQ-CAST-001, REQ-CORE-005 (acceptance): a library-touching late cost item that was paid
/// survives the rollback caused by a later unpayable item; a non-library item does not
/// (CR 601.2h second pass, 734.1).
#[test]
fn req_cast_001_library_touching_cost_item_survives_rollback() {
    // CR 601.2h "Then they pay all remaining costs in any order.", CR 734.1
    for (mode, survives) in [(ItemMode::OkLibrary, true), (ItemMode::Ok, false)] {
        let st = FakeState::new()
            .with_units(&[red(1)])
            .with_item(CostAST::Forage, true, mode, "test.item_lib")
            .with_item(
                CostAST::UntapSource,
                true,
                ItemMode::Unpayable,
                "test.item_bad",
            );
        let lc = locked_with("{R}", &[], vec![CostAST::Forage, CostAST::UntapSource]);
        let s = drive(st.clone(), &lc, &[pay_plain()]);
        let (state, run) = done(&s);
        let (reason, _, prio) = rolled_back(run);
        assert!(matches!(reason, PayStopReason::UnpayableMana), "{reason:?}");
        assert_eq!(prio, Some(P1));
        assert_restored(state, run);
        assert_eq!(
            state.pool().units(),
            &[red(1)],
            "the mana payment is undone"
        );
        if survives {
            assert_eq!(state.library_mills, 1);
            assert_eq!(state.marks, vec!["item:test.item_lib".to_owned()]);
        } else {
            assert_eq!(state.library_mills, 0);
            assert!(state.marks.is_empty());
            assert_eq!(state.state_hash(), st.state_hash());
        }
    }
}

// ---------------------------------------------------------------------------------------------
// D5. Dependent activation (CR 734.1)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001, REQ-CORE-005: ability X (non-library) makes R that pays the cost of ability Y
/// (library-touching); after the unpayable-cost rollback Y's effect is retained and no mana
/// appears from nothing (CR 734.1; see docs/DECISIONS.md on the scope of this assertion).
#[test]
fn req_cast_001_dependent_activation_keeps_library_effect() {
    // CR 734.1 "... unless mana from those abilities ... was spent on another mana ability that
    // wasn't reversed."
    let st = FakeState::new()
        .with_ability(
            8,
            "test.ability_x",
            Script {
                adds: vec![red(8)],
                ..Script::default()
            },
        )
        .with_ability(
            9,
            "test.ability_y",
            Script {
                adds: vec![green(9)],
                costs: Some(ManaType::Red),
                library_touching: true,
                mills: 1,
                taps: false,
                ..Script::default()
            },
        );
    let s = drive(
        st.clone(),
        &locked("{R}{R}"),
        // CR-015: a second (plain) answer ends the window.
        &[
            pay_with(&[(8, "test.ability_x"), (9, "test.ability_y")]),
            pay_plain(),
        ],
    );
    let (state, run) = done(&s);
    let (reason, _, prio) = rolled_back(run);
    assert!(matches!(reason, PayStopReason::UnpayableMana));
    assert_eq!(prio, Some(P1));
    assert_eq!(state.library_mills, 1, "Y's library effect is retained");
    assert!(state.marks.contains(&"activate:test.ability_y".to_owned()));
    assert_eq!(state.pool(), st.pool(), "no mana appears from nothing");
    assert!(state.waiting_triggers.is_empty());
    assert!(state.history.is_none());
}

// ---------------------------------------------------------------------------------------------
// D6. Restricted mana and riders
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001 (acceptance): restricted mana can only be spent where allowed: with purpose
/// {"spell"} a unit restricted to {"ability"} is unused (and the payment rolls back if it is
/// needed); with purpose {"ability"} it is spent; riders of spent units are reported
/// (CR 106.6, 601.2h).
#[test]
fn req_cast_001_restricted_mana_only_where_allowed() {
    // CR 106.6, CR 601.2h
    let restricted = red(1)
        .restricted(ManaRestriction::only_for(["ability"]))
        .with_rider(ManaRider {
            id: "test.rider_restricted".to_owned(),
        });
    let plain = red(2).with_rider(ManaRider {
        id: "test.rider_plain".to_owned(),
    });
    let st = FakeState::new().with_units(&[restricted.clone(), plain.clone()]);

    // {R} under "spell": the plain unit is spent, the restricted one stays.
    let s = drive(st.clone(), &locked("{R}"), &[pay_plain()]);
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed {
        spent,
        riders_fired,
    }) = &run.result
    else {
        panic!("expected Committed");
    };
    assert_eq!(spent, &vec![plain.clone()]);
    assert_eq!(state.pool().units(), std::slice::from_ref(&restricted));
    let fired = format!("{riders_fired:?}");
    assert!(fired.contains("test.rider_plain"), "{fired}");
    assert!(!fired.contains("test.rider_restricted"), "{fired}");

    // {R}{R} under "spell": the restricted unit is needed, so the payment rolls back.
    let s = drive(st.clone(), &locked("{R}{R}"), &[pay_plain()]);
    let (state, run) = done(&s);
    let (reason, hash, _) = rolled_back(run);
    assert!(matches!(reason, PayStopReason::UnpayableMana));
    assert_eq!(hash, st.state_hash());
    assert_eq!(state.state_hash(), st.state_hash());

    // {R}{R} under "ability": both are spent, both riders reported.
    let mut st2 = st.clone();
    st2.purpose_tags = vec!["ability".to_owned()];
    let s = drive(st2, &locked("{R}{R}"), &[pay_plain()]);
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed {
        spent,
        riders_fired,
    }) = &run.result
    else {
        panic!("expected Committed");
    };
    assert_eq!(spent.len(), 2);
    assert!(state.pool().is_empty());
    let fired = format!("{riders_fired:?}");
    assert!(fired.contains("test.rider_plain") && fired.contains("test.rider_restricted"));
}

// ---------------------------------------------------------------------------------------------
// D7. Payment order and no partial payment
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001: late costs are paid only after every non-late cost (mana, life, other items);
/// if a late item is unpayable after the others were payable, nothing stays paid (CR 601.2h).
#[test]
fn req_cast_001_payment_order_and_no_partial_payment() {
    // CR 601.2h "First, they pay all costs that don't involve random elements or moving objects
    // from the library to a public zone, in any order. Then they pay all remaining costs in any
    // order. Partial payments are not allowed."
    let build = |late_mode: ItemMode| {
        FakeState::new()
            .with_units(&[red(1)])
            // Listed first, but late.
            .with_item(CostAST::Forage, true, late_mode, "test.item_late")
            .with_item(CostAST::TapSource, false, ItemMode::Ok, "test.item_early_a")
            .with_item(
                CostAST::UntapSource,
                false,
                ItemMode::Ok,
                "test.item_early_b",
            )
    };
    let lc = locked_with(
        "{R}{R/P}",
        &[SymbolChoice::Life],
        vec![CostAST::Forage, CostAST::TapSource, CostAST::UntapSource],
    );
    assert_eq!(lc.phyrexian_life(), 2);

    let s = drive(build(ItemMode::Ok), &lc, &[pay_plain()]);
    let (state, run) = done(&s);
    assert!(matches!(run.result, Ok(PayOutcome::Committed { .. })));
    let pos = |name: &str| {
        state
            .calls
            .iter()
            .position(|c| c == name)
            .unwrap_or_else(|| panic!("{name} not called: {:?}", state.calls))
    };
    let late = pos("item:test.item_late");
    assert!(pos("item:test.item_early_a") < late, "{:?}", state.calls);
    assert!(pos("item:test.item_early_b") < late, "{:?}", state.calls);
    assert!(pos("life:2") < late, "{:?}", state.calls);
    let last_pool = state
        .calls
        .iter()
        .rposition(|c| c == "pool_mut")
        .expect("mana spent from the pool");
    assert!(
        last_pool < late,
        "mana is a non-late cost: {:?}",
        state.calls
    );
    assert!(pos("record_cast") > late);
    assert_eq!(state.life[&P1], 18);
    assert!(state.pool().is_empty());

    // The late item is unpayable: nothing is spent, life unchanged.
    let st = build(ItemMode::Unpayable);
    let s = drive(st.clone(), &lc, &[pay_plain()]);
    let (state, run) = done(&s);
    let (reason, hash, _) = rolled_back(run);
    assert!(matches!(reason, PayStopReason::UnpayableMana), "{reason:?}");
    assert_eq!(hash, st.state_hash());
    assert_eq!(state.state_hash(), st.state_hash());
    assert_eq!(state.life[&P1], 20);
    assert_eq!(state.pool().units(), &[red(1)]);
    assert_restored(state, run);
}

// ---------------------------------------------------------------------------------------------
// D8. Life
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001: Phyrexian life is paid with `pay_life`; a player who cannot pay rolls back with
/// nothing paid (CR 118.3, 118.3b, 601.2h).
#[test]
fn req_cast_001_life_payment() {
    // CR 118.3, CR 118.3b, CR 601.2h
    // Mana {0} plus 2 life: nothing to ask; life is paid.
    let lc = locked_with("{R/P}", &[SymbolChoice::Life], Vec::new());
    let s = start(FakeState::new(), &lc);
    let (state, run) = done(&s);
    assert!(matches!(run.result, Ok(PayOutcome::Committed { .. })));
    assert_eq!(state.life[&P1], 18);
    assert!(state.calls.contains(&"life:2".to_owned()));

    // Not enough life: rolled back, nothing paid.
    let mut poor = FakeState::new().with_units(&[red(1)]);
    poor.life.insert(P1, 1);
    let lc = locked_with("{R}{R/P}", &[SymbolChoice::Life], Vec::new());
    let s = drive(poor.clone(), &lc, &[pay_plain()]);
    let (state, run) = done(&s);
    let (reason, hash, prio) = rolled_back(run);
    assert!(matches!(reason, PayStopReason::UnpayableMana), "{reason:?}");
    assert_eq!(hash, poor.state_hash());
    assert_eq!(prio, Some(P1));
    assert_eq!(state.life[&P1], 1);
    assert_eq!(state.pool().units(), &[red(1)]);
    assert_restored(state, run);
}

// ---------------------------------------------------------------------------------------------
// D9. Unpayable mana part
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001: a locked cost with no mana cost is unpayable: no ask, RolledBack(UnpayableCost),
/// state identical (CR 118.6, 601.2h, 734.1).
#[test]
fn req_cast_001_unpayable_mana_part() {
    // CR 118.6 "attempting to pay an unpayable cost is an illegal action.", CR 601.2h, CR 734.1
    let st =
        FakeState::new()
            .with_units(&[red(1)])
            .with_ability(3, "test.ability_a", Script::default());
    let s = start(st.clone(), &locked_unpayable());
    assert!(s.pending().is_none(), "no ask");
    let (state, run) = done(&s);
    let (reason, hash, prio) = rolled_back(run);
    assert!(matches!(reason, PayStopReason::UnpayableCost), "{reason:?}");
    assert_eq!(hash, st.state_hash());
    assert_eq!(prio, Some(P1));
    assert_eq!(state.state_hash(), st.state_hash());
    assert_restored(state, run);
}

// ---------------------------------------------------------------------------------------------
// D10. Cancel
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001, REQ-CORE-005: `CancelAndRollback` cancels: state equals the checkpoint,
/// priority kept, no triggers (CR 734.1, 734.2).
#[test]
fn req_cast_001_cancel_rolls_back() {
    // CR 734.1, CR 734.2
    let st = FakeState::new().with_units(&[red(1)]);
    let s = drive(
        st.clone(),
        &locked("{R}"),
        &[ChoiceResponse::CancelAndRollback],
    );
    let (state, run) = done(&s);
    let Ok(PayOutcome::Cancelled(rb)) = &run.result else {
        panic!("expected Cancelled");
    };
    assert_eq!(rb.state_hash, st.state_hash());
    assert_eq!(rb.priority_player, Some(P1));
    assert_eq!(state.state_hash(), st.state_hash());
    assert_restored(state, run);
}

/// REQ-CAST-001: the payment is not optional, so `DeclineOptionalPayment` is refused (CR 601.2h).
#[test]
fn req_cast_001_decline_is_refused() {
    // CR 601.2h
    let st = FakeState::new().with_units(&[red(1)]);
    let mut s = start(st, &locked("{R}"));
    let id = s.pending().expect("asks").request_id;
    assert!(
        s.submit(id, ChoiceResponse::DeclineOptionalPayment)
            .is_err()
    );
    assert!(s.pending().is_some(), "still waiting for a valid answer");
}

// ---------------------------------------------------------------------------------------------
// D11. Re-activation guard
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001: a mana ability resolves immediately (CR 605.3b), so a response listing a
/// repeatable ability (no {T}, no other limit) twice activates it twice and pays {R}{R}
/// (CR 605.3c bars only re-entrancy; CR 118.3c).
#[test]
fn req_cast_001_repeated_mana_ability_listing() {
    // CR 605.3b, CR 605.3c, CR 118.3c
    let st = FakeState::new().with_ability(
        3,
        "test.ability_a",
        Script {
            adds: vec![red(3)],
            ..Script::default()
        },
    );
    let lc = locked("{R}{R}");
    let s = drive(
        st,
        &lc,
        // CR-015: a second (plain) answer ends the window.
        &[
            pay_with(&[(3, "test.ability_a"), (3, "test.ability_a")]),
            pay_plain(),
        ],
    );
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed");
    };
    assert_eq!(state.activation_count(3, "test.ability_a"), 2);
    assert_eq!(spent, &vec![red(3), red(3)]);
    assert!(state.pool().units().is_empty(), "nothing left over");
}

/// REQ-CAST-001, REQ-CORE-005: an ability whose cost includes {T} cannot be activated a second
/// time (CR 118.3); listing it twice never double-applies the effect and leaves nothing
/// half-applied (CR 605.3c). Exactly two outcomes: the answer is rejected (still pending, state
/// unchanged), or it is accepted, followed by a second request (CR-015), and the cast either
/// commits with one activation ({R}) or rolls back completely with a closed checkpoint ({R}{R});
/// a procedure error is a failure (CR 734.1).
#[test]
fn req_cast_001_repeated_tap_ability_listing() {
    // CR 605.3c, CR 118.3
    let tap_ability = || {
        FakeState::new().with_ability(
            3,
            "test.ability_a",
            Script {
                adds: vec![red(3)],
                taps: true,
                ..Script::default()
            },
        )
    };
    let twice = pay_with(&[(3, "test.ability_a"), (3, "test.ability_a")]);

    for (cost, commits) in [("{R}{R}", false), ("{R}", true)] {
        let st = tap_ability();
        let lc = locked(cost);
        let mut s = start(st.clone(), &lc);
        let id = s.pending().expect("asks").request_id;
        if s.submit(id, twice.clone()).is_err() {
            // (i) Rejected before payment (R12): still pending, nothing activated.
            assert_eq!(s.pending().map(|r| r.request_id), Some(id), "{cost}");
            assert_eq!(s.state_hash(), st.state_hash(), "{cost}: state unchanged");
            assert_eq!(s.base().activation_count(3, "test.ability_a"), 0);
            assert!(s.answers().is_empty());
            continue;
        }
        // (ii) Accepted: CR-015, an answer that activated the ability is followed by a new
        // request; the plain answer ends the window.
        let id2 = s
            .pending()
            .expect("CR-015: a second request after the activating answer")
            .request_id;
        s.submit(id2, pay_plain()).expect("valid answer");
        let (state, run) = done(&s);
        if commits {
            // {R}: one activation suffices; the repeat is never applied.
            let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
                panic!(
                    "{cost}: expected Committed, got {:?}",
                    run.result.as_ref().err()
                );
            };
            assert_eq!(spent, &vec![red(3)]);
            assert_eq!(state.activation_count(3, "test.ability_a"), 1);
            assert!(state.pool().units().is_empty(), "no extra R in the pool");
            assert_eq!(run.depth, 0);
        } else {
            // {R}{R}: one R can never pay it; the rollback is complete and the checkpoint closed.
            let Ok(PayOutcome::RolledBack(rb)) = &run.result else {
                panic!(
                    "{cost}: expected RolledBack, got {:?}",
                    run.result.as_ref().err()
                );
            };
            assert!(
                matches!(rb.reason, PayStopReason::UnpayableMana),
                "{:?}",
                rb.reason
            );
            assert_eq!(rb.state_hash, run.pre_hash);
            assert_eq!(state.state_hash(), run.pre_hash, "no leftover tap or mana");
            assert_eq!(state.state_hash(), st.state_hash());
            assert_restored(state, run);
            assert_eq!(state.activation_count(3, "test.ability_a"), 0);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// D12. Payment-method hook
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001: a payment method applies in step 8, one generic less per object used; the locked
/// cost is unchanged; the offers appear as the request's methods (CR 601.2h, 702.51b, 702.126b,
/// 601.2f).
#[test]
fn req_cast_001_payment_method_hook() {
    // CR 601.2h, CR 702.51b, CR 702.126b, CR 601.2f "If effects would change the total cost
    // after this time, they have no effect."
    let mut st = FakeState::new().with_units(&[red(1), green(2)]);
    st.offers = vec![("test.method_a".to_owned(), vec![obj(11), obj(12)])];
    let lc = locked("{1}{R}");
    let before = lc.clone();
    let s = start(st.clone(), &lc);
    let ask = ask_of(s.pending().expect("asks"));
    assert_eq!(
        ask.methods,
        vec![("test.method_a".to_owned(), vec![obj(11), obj(12)])]
    );
    let answer = ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: vec![(0, vec![obj(11)])],
        mana_abilities: Vec::new(),
    };
    let s = drive(st.clone(), &lc, &[answer]);
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed");
    };
    assert_eq!(spent, &vec![red(1)], "the method paid the generic part");
    assert_eq!(state.pool().units(), &[green(2)]);
    assert_eq!(state.used_for_methods, vec![obj(11)]);
    assert_eq!(lc, before, "the locked cost is unchanged");

    // More objects than generic mana: clamped at zero (never underflows).
    let answer = ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: vec![(0, vec![obj(11), obj(12)])],
        mana_abilities: Vec::new(),
    };
    let s = drive(st.clone(), &locked("{R}"), &[answer]);
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed");
    };
    assert_eq!(spent, &vec![red(1)]);
    assert_eq!(state.pool().units(), &[green(2)]);
}

/// REQ-CAST-001: a method that tries to make the remaining mana larger than before is clamped:
/// the cast commits spending exactly the locked total, one red and one green, and leaves the rest
/// of the pool (CR 601.2f, 601.2h, 601.2i).
#[test]
fn req_cast_001_payment_method_cannot_inflate() {
    // CR 601.2f, CR 601.2h
    let mut st = FakeState::new().with_units(&[red(1), green(2), green(3), green(4), green(5)]);
    st.offers = vec![("test.method_a".to_owned(), vec![obj(11)])];
    st.method_mode = MethodMode::Inflate;
    let answer = ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: vec![(0, vec![obj(11)])],
        mana_abilities: Vec::new(),
    };
    let s = drive(st, &locked("{1}{R}"), &[answer]);
    let (state, run) = done(&s);
    // The inflation is clamped: the cast commits paying exactly {1}{R}, one red and one green
    // (the planner's tie-break: most restrictions first, then the lowest index).
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed, got {:?}", run.result.as_ref().err());
    };
    assert_eq!(spent.len(), 2, "spent {spent:?}");
    assert_eq!(
        spent
            .iter()
            .filter(|u| u.mana_type == ManaType::Red)
            .count(),
        1
    );
    assert_eq!(
        spent
            .iter()
            .filter(|u| u.mana_type == ManaType::Green)
            .count(),
        1
    );
    assert_eq!(spent, &vec![red(1), green(2)]);
    assert_eq!(state.pool().units(), &[green(3), green(4), green(5)]);
    assert_eq!(
        state.waiting_triggers,
        vec!["test.cast_trigger_a".to_owned()],
        "one cast trigger queued"
    );
    assert!(state.history.is_some(), "the history is recorded");
    assert_eq!(run.depth, 0);
}

// ---------------------------------------------------------------------------------------------
// D13. Precondition
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001, REQ-CORE-005: a cast checkpoint that is not the innermost open one is an error
/// and changes nothing (CR 734.1).
#[test]
fn req_cast_001_checkpoint_must_be_innermost() {
    // CR 734.1
    let st = FakeState::new().with_units(&[red(1)]);
    let lc = locked("{R}");
    let proc_ = move |state: &mut FakeState,
                      ctx: &mut ChoiceContext<'_>|
          -> Result<(bool, Digest, Digest, usize), Interrupt> {
        let mut txn = Transactions::new(state.clone());
        let outer = txn.checkpoint();
        let _inner = txn.checkpoint();
        let before = txn.state().state_hash();
        let r = pay_total_cost(&mut txn, outer, ctx, P1, SPELL, &lc, base_history());
        let is_error = matches!(r, Err(Interrupt::Error(_)));
        Ok((is_error, before, txn.state().state_hash(), txn.depth()))
    };
    let s = ChoiceSession::start(st, proc_).expect("starts");
    let Status::Done { output, .. } = s.status() else {
        panic!("must not ask");
    };
    let (is_error, before, after, depth) = *output;
    assert!(is_error, "Err(Interrupt::Error(_)) expected");
    assert_eq!(before, after, "state unchanged");
    assert_eq!(depth, 2, "no transaction closed");
}

// ---------------------------------------------------------------------------------------------
// D14. Determinism and replay
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001: the same recorded answers give the same outcome and state hash in 10 runs, and
/// suspend-then-resume equals a single replay (R3; CR 601.2g, 601.2h).
#[test]
fn req_cast_001_replay_is_deterministic() {
    // CR 601.2g, CR 601.2h
    let st = FakeState::new()
        .with_units(&[green(2), red(1)])
        .with_ability(
            3,
            "test.ability_a",
            Script {
                adds: vec![red(3).with_rider(ManaRider {
                    id: "test.rider_a".to_owned(),
                })],
                ..Script::default()
            },
        );
    let lc = locked("{1}{R}{R}");
    // CR-015: the activating answer is followed by a second request, answered plainly.
    let answers = vec![pay_with(&[(3, "test.ability_a")]), pay_plain()];
    let mut hashes = BTreeSet::new();
    let mut outcomes = BTreeSet::new();
    for _ in 0..10 {
        let s = ChoiceSession::replay(st.clone(), procedure(lc.clone()), &answers).expect("replay");
        let (state, run) = done(&s);
        hashes.insert(state.state_hash());
        outcomes.insert(format!("{:?}", run.result.as_ref().ok()));
        assert!(matches!(run.result, Ok(PayOutcome::Committed { .. })));
    }
    assert_eq!(hashes.len(), 1);
    assert_eq!(outcomes.len(), 1);

    // Suspend at the ask, then resume.
    let mut s = start(st.clone(), &lc);
    let pending = s.pending().expect("suspended").clone();
    assert_eq!(pending.choice_type, ChoiceType::PayManaAndCosts);
    s.submit(pending.request_id, answers[0].clone())
        .expect("resume");
    let second = s.pending().expect("CR-015: a second request").clone();
    assert_eq!(second.choice_type, ChoiceType::PayManaAndCosts);
    s.submit(second.request_id, answers[1].clone())
        .expect("resume");
    let (state, run) = done(&s);
    assert!(hashes.contains(&state.state_hash()));
    assert!(outcomes.contains(&format!("{:?}", run.result.as_ref().ok())));
    assert_eq!(s.answers(), answers.as_slice());
}

// ---------------------------------------------------------------------------------------------
// D15. Triggers
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001: no trigger is queued on a rolled-back or cancelled outcome (CR 734.1 "No
/// abilities trigger"); exactly the host's cast triggers on commit (CR 601.2i, 603.3).
#[test]
fn req_cast_001_triggers_only_on_commit() {
    // CR 734.1, CR 601.2i, CR 603.3
    let mut st = FakeState::new().with_units(&[red(1)]);
    st.cast_triggers = vec![
        "test.cast_trigger_a".to_owned(),
        "test.cast_trigger_b".to_owned(),
    ];
    let cases: Vec<(LockedCost, Vec<ChoiceResponse>, bool)> = vec![
        (locked("{R}"), vec![pay_plain()], true),
        (locked("{R}{R}"), vec![pay_plain()], false),
        (
            locked("{R}"),
            vec![ChoiceResponse::CancelAndRollback],
            false,
        ),
        (locked_unpayable(), Vec::new(), false),
    ];
    for (lc, answers, commits) in cases {
        let s = drive(st.clone(), &lc, &answers);
        let (state, run) = done(&s);
        if commits {
            assert!(matches!(run.result, Ok(PayOutcome::Committed { .. })));
            assert_eq!(
                state.waiting_triggers,
                vec![
                    "test.cast_trigger_a".to_owned(),
                    "test.cast_trigger_b".to_owned()
                ]
            );
            assert_eq!(
                state
                    .calls
                    .iter()
                    .filter(|c| *c == "queue_cast_triggers")
                    .count(),
                1
            );
        } else {
            assert!(!matches!(run.result, Ok(PayOutcome::Committed { .. })));
            assert!(state.waiting_triggers.is_empty());
            assert!(!state.calls.iter().any(|c| c == "queue_cast_triggers"));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R12: untrusted ability ids
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001 (R12): empty and very long mana-ability ids are passed through without a panic
/// (CR 605.3a).
#[test]
fn req_cast_001_odd_ability_ids() {
    // CR 605.3a
    let long = "a".repeat(50_000);
    let st = FakeState::new()
        .with_ability(
            3,
            "",
            Script {
                adds: vec![red(3)],
                ..Script::default()
            },
        )
        .with_ability(
            4,
            &long,
            Script {
                adds: vec![red(4)],
                ..Script::default()
            },
        );
    let lc = locked("{R}{R}");
    let s = start(st.clone(), &lc);
    let ask = ask_of(s.pending().expect("asks"));
    assert_eq!(ask.mana_abilities.len(), 2);
    // CR-015: a second (plain) answer ends the window.
    let s = drive(
        st,
        &lc,
        &[pay_with(&[(3, ""), (4, long.as_str())]), pay_plain()],
    );
    let (state, run) = done(&s);
    assert!(matches!(run.result, Ok(PayOutcome::Committed { .. })));
    assert_eq!(state.activation_count(3, ""), 1);
    assert_eq!(state.activation_count(4, &long), 1);
}

// ---------------------------------------------------------------------------------------------
// D16. CR-015: the mana-ability window is asked again after each activating answer
// ---------------------------------------------------------------------------------------------

fn colorless(src: u64) -> ManaUnit {
    ManaUnit::new(ManaType::Colorless, obj(src))
}

fn blue(src: u64) -> ManaUnit {
    ManaUnit::new(ManaType::Blue, obj(src))
}

fn ability(src: u64, id: &str) -> (ObjectId, String) {
    (obj(src), id.to_owned())
}

/// Source 10 starts tapped; `test.untapper` (source 14: {T}: add {C}, untap source 10) and
/// `test.tap_red` (source 10: {T}: add R). The method objects 14 and 15 are offered while
/// untapped.
fn untap_state() -> FakeState {
    let mut st = FakeState::new()
        .with_tapped(10)
        .with_ability(
            14,
            "test.untapper",
            Script {
                adds: vec![colorless(14)],
                taps: true,
                untaps: Some(10),
                ..Script::default()
            },
        )
        .with_ability(
            10,
            "test.tap_red",
            Script {
                adds: vec![red(10)],
                taps: true,
                ..Script::default()
            },
        );
    st.offers = vec![("test.method_a".to_owned(), vec![obj(14), obj(15)])];
    st.offers_untapped_only = true;
    st
}

/// REQ-CAST-001 (CR-015): an ability that becomes available only after an earlier activation of
/// the same window (its source is untapped by it) is offered in a later request: request 1 lists
/// only the untapper; an answer naming the not-yet-available ability is rejected (R12); after the
/// untapper a second request lists `tap_red` with refreshed methods and auto-pay; after it a third
/// lists no ability; the plain answer commits spending exactly the red from 10 (CR 601.2g,
/// 605.3a, 605.3b, 605.3c, 118.3).
#[test]
fn req_cast_001_window_reasked_after_untap() {
    // CR 601.2g "Mana abilities must be activated before costs are paid.", CR 605.3a, CR 605.3b,
    // CR 605.3c, CR 118.3
    let st = untap_state();
    let lc = locked("{R}");
    let mut s = start(st.clone(), &lc);

    // Request 1: only the untapper is available now.
    let r1 = s.pending().expect("asks").clone();
    let ask1 = ask_of(&r1);
    assert_eq!(ask1.mana_abilities, vec![ability(14, "test.untapper")]);
    assert!(!ask1.auto_pay, "the empty pool does not suffice");
    assert_eq!(
        ask1.methods,
        vec![("test.method_a".to_owned(), vec![obj(14), obj(15)])]
    );

    // R12: listing an ability the request does not list is rejected; nothing changes.
    let both = pay_with(&[(14, "test.untapper"), (10, "test.tap_red")]);
    assert!(s.submit(r1.request_id, both).is_err());
    assert_eq!(s.pending().map(|r| r.request_id), Some(r1.request_id));
    assert_eq!(s.state_hash(), st.state_hash(), "state unchanged");
    assert!(s.answers().is_empty());

    // Answer 1: the untapper; a second request lists `tap_red`, computed on the new state.
    s.submit(r1.request_id, pay_with(&[(14, "test.untapper")]))
        .expect("valid answer");
    let r2 = s.pending().expect("CR-015: a second request").clone();
    assert_ne!(r2.request_id, r1.request_id);
    let ask2 = ask_of(&r2);
    assert_eq!(ask2.mana_abilities, vec![ability(10, "test.tap_red")]);
    assert!(!ask2.auto_pay, "{{C}} does not pay {{R}}");
    assert_eq!(
        ask2.methods,
        vec![("test.method_a".to_owned(), vec![obj(15)])],
        "methods refreshed: 14 is tapped now"
    );
    assert_eq!(ask2.locked_total, ask1.locked_total);
    assert!(ask2.cancellable);
    assert!(!ask2.optional);
    // R12: the untapper is no longer listed, so naming it is rejected.
    assert!(
        s.submit(r2.request_id, pay_with(&[(14, "test.untapper")]))
            .is_err()
    );
    assert_eq!(s.pending().map(|r| r.request_id), Some(r2.request_id));
    assert_eq!(s.state_hash(), st.state_hash(), "nothing real changed yet");

    // Answer 2: `tap_red`; a third request lists no ability and offers auto-pay.
    s.submit(r2.request_id, pay_with(&[(10, "test.tap_red")]))
        .expect("valid answer");
    let r3 = s.pending().expect("CR-015: a third request").clone();
    let ask3 = ask_of(&r3);
    assert!(ask3.mana_abilities.is_empty(), "{:?}", ask3.mana_abilities);
    assert!(ask3.auto_pay, "the pool now pays {{R}}");
    assert_eq!(
        ask3.methods,
        vec![("test.method_a".to_owned(), vec![obj(15)])]
    );

    // Answer 3: plain; the cast commits.
    s.submit(r3.request_id, pay_plain()).expect("valid answer");
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed, got {:?}", run.result.as_ref().err());
    };
    assert_eq!(spent, &vec![red(10)]);
    assert_eq!(state.pool().units(), &[colorless(14)]);
    assert_eq!(state.activation_count(14, "test.untapper"), 1);
    assert_eq!(state.activation_count(10, "test.tap_red"), 1);
    assert_eq!(state.tapped, BTreeSet::from([obj(10), obj(14)]));
    assert_eq!(run.depth, 0);
    assert!(state.used_for_methods.is_empty());
    assert_eq!(
        state.waiting_triggers,
        vec!["test.cast_trigger_a".to_owned()]
    );

    // The same answers through a replay reach the same final state hash (R3).
    let answers = s.answers().to_vec();
    assert_eq!(answers.len(), 3);
    for _ in 0..3 {
        let replayed =
            ChoiceSession::replay(st.clone(), procedure(lc.clone()), &answers).expect("replay");
        assert_eq!(replayed.state_hash(), s.state_hash());
        let (_, rrun) = done(&replayed);
        assert_eq!(
            format!("{:?}", rrun.result.as_ref().ok()),
            format!("{:?}", run.result.as_ref().ok())
        );
    }
}

/// REQ-CAST-001 (CR-015): an ability whose mana cost becomes payable only with the mana an
/// earlier activation produced is offered in the next request: empty pool, A adds R, B spends {R}
/// and adds U, the spell costs {U}: requests [A], [B], [] and the cast commits with an empty pool
/// (CR 601.2g, 605.3a, 106.4).
#[test]
fn req_cast_001_window_reasked_after_payable() {
    // CR 601.2g, CR 605.3a, CR 106.4 "... it can be used to pay costs immediately ..."
    let st = FakeState::new()
        .with_ability(
            3,
            "test.ability_a",
            Script {
                adds: vec![red(3)],
                taps: true,
                ..Script::default()
            },
        )
        .with_ability(
            5,
            "test.ability_b",
            Script {
                adds: vec![blue(5)],
                costs: Some(ManaType::Red),
                needs_pool: true,
                ..Script::default()
            },
        );
    let lc = locked("{U}");
    let mut s = start(st.clone(), &lc);
    let r1 = s.pending().expect("asks").clone();
    assert_eq!(
        ask_of(&r1).mana_abilities,
        vec![ability(3, "test.ability_a")]
    );
    // R12: B is not available yet.
    assert!(
        s.submit(
            r1.request_id,
            pay_with(&[(3, "test.ability_a"), (5, "test.ability_b")])
        )
        .is_err()
    );
    s.submit(r1.request_id, pay_with(&[(3, "test.ability_a")]))
        .expect("valid answer");
    let r2 = s.pending().expect("CR-015: a second request").clone();
    let ask2 = ask_of(&r2);
    assert_eq!(ask2.mana_abilities, vec![ability(5, "test.ability_b")]);
    assert!(!ask2.auto_pay, "R does not pay U");
    s.submit(r2.request_id, pay_with(&[(5, "test.ability_b")]))
        .expect("valid answer");
    let r3 = s.pending().expect("CR-015: a third request").clone();
    let ask3 = ask_of(&r3);
    assert!(ask3.mana_abilities.is_empty());
    assert!(ask3.auto_pay);
    s.submit(r3.request_id, pay_plain()).expect("valid answer");
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed, got {:?}", run.result.as_ref().err());
    };
    assert_eq!(spent, &vec![blue(5)]);
    assert!(state.pool().is_empty());
    assert_eq!(state.activation_count(3, "test.ability_a"), 1);
    assert_eq!(state.activation_count(5, "test.ability_b"), 1);
}

fn repeatable_red() -> FakeState {
    FakeState::new().with_ability(
        3,
        "test.ability_a",
        Script {
            adds: vec![red(3)],
            ..Script::default()
        },
    )
}

/// REQ-CAST-001 (CR-015): an answer whose listed abilities none was activated ends the window
/// (no further request) and activates nothing; the window still pays the cost: the submission
/// succeeds and the cast commits spending exactly the red already in the pool (CR 601.2g, 605.3a,
/// 118.3c).
#[test]
fn req_cast_001_window_ends_when_nothing_activates() {
    // CR 601.2g "If the total cost includes a mana payment, the player then has a chance to
    // activate mana abilities", CR 605.3a, CR 118.3c "Activating mana abilities is not
    // mandatory, even if paying a cost is."
    let st = FakeState::new().with_units(&[red(1)]).with_ability(
        6,
        "test.ability_refused",
        Script {
            adds: vec![red(6)],
            refuse: true,
            ..Script::default()
        },
    );
    let lc = locked("{R}");
    let mut s = start(st.clone(), &lc);
    let r1 = s.pending().expect("asks").clone();
    assert_eq!(
        ask_of(&r1).mana_abilities,
        vec![ability(6, "test.ability_refused")]
    );
    s.submit(r1.request_id, pay_with(&[(6, "test.ability_refused")]))
        .expect("CR-015: the answer is valid and ends the window");
    assert!(s.pending().is_none(), "no further request");
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!(
            "expected Committed, got {:?} / {:?}",
            run.result.as_ref().ok(),
            run.result.as_ref().err()
        );
    };
    assert_eq!(spent, &vec![red(1)], "exactly the pool's red pays {{R}}");
    assert_eq!(state.activation_count(6, "test.ability_refused"), 0);
    assert!(
        !state.calls.iter().any(|c| c.starts_with("activate:")),
        "{:?}",
        state.calls
    );
    assert!(
        !state.marks.iter().any(|m| m.starts_with("activate:")),
        "{:?}",
        state.marks
    );
    assert!(state.pool().is_empty());
    assert_eq!(run.depth, 0, "the cast checkpoint is closed");
    assert!(state.history.is_some(), "the spell was cast");
    assert_eq!(
        state.waiting_triggers,
        vec!["test.cast_trigger_a".to_owned()]
    );
}

/// REQ-CAST-001 (CR-015): `auto_pay: true` in the second request ends the window and pays, and the
/// first round's activation took place; `CancelAndRollback` in the second request restores the
/// exact pre-cast state (CR 601.2g, 605.3a, 734.1, 734.2).
#[test]
fn req_cast_001_window_second_request_auto_pay_and_cancel() {
    // CR 601.2g, CR 605.3a, CR 734.1, CR 734.2
    let st = repeatable_red();
    let lc = locked("{R}");
    let auto = ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: Vec::new(),
        mana_abilities: Vec::new(),
    };
    let mut s = start(st.clone(), &lc);
    let r1 = s.pending().expect("asks").request_id;
    s.submit(r1, pay_with(&[(3, "test.ability_a")]))
        .expect("valid answer");
    let r2 = s.pending().expect("CR-015: a second request").clone();
    assert!(ask_of(&r2).auto_pay, "the produced R pays {{R}}");
    s.submit(r2.request_id, auto).expect("valid answer");
    assert!(s.pending().is_none(), "auto-pay ends the window");
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed, got {:?}", run.result.as_ref().err());
    };
    assert_eq!(spent, &vec![red(3)]);
    assert_eq!(state.activation_count(3, "test.ability_a"), 1);
    assert!(state.pool().is_empty());

    // Cancel in the second request.
    let s = drive(
        st.clone(),
        &lc,
        &[
            pay_with(&[(3, "test.ability_a")]),
            ChoiceResponse::CancelAndRollback,
        ],
    );
    let (state, run) = done(&s);
    let Ok(PayOutcome::Cancelled(rb)) = &run.result else {
        panic!("expected Cancelled, got {:?}", run.result.as_ref().err());
    };
    assert!(
        matches!(rb.reason, PayStopReason::Cancelled),
        "{:?}",
        rb.reason
    );
    assert_eq!(rb.state_hash, st.state_hash());
    assert_eq!(rb.priority_player, Some(P1));
    assert_eq!(state.state_hash(), st.state_hash());
    assert_eq!(state.activation_count(3, "test.ability_a"), 0);
    assert_restored(state, run);
}

/// Drives `answers` and returns the final state with the `Cancelled` stop of the run, after
/// asserting the cast was reversed: reason `Cancelled`, the cast checkpoint closed, priority
/// restored, no cast history, no waiting cast triggers, and the reported hash equal to the final
/// state's (CR 734.1).
fn cancelled(st: &FakeState, lc: &LockedCost, answers: &[ChoiceResponse]) -> Session {
    let s = drive(st.clone(), lc, answers);
    assert!(s.pending().is_none(), "the cancel ends the window");
    let (state, run) = done(&s);
    let Ok(PayOutcome::Cancelled(rb)) = &run.result else {
        panic!(
            "expected Cancelled, got {:?} / {:?}",
            run.result.as_ref().ok(),
            run.result.as_ref().err()
        );
    };
    assert!(
        matches!(rb.reason, PayStopReason::Cancelled),
        "{:?}",
        rb.reason
    );
    assert_eq!(rb.priority_player, Some(P1));
    assert_eq!(rb.state_hash, state.state_hash());
    assert_eq!(run.depth, 0, "the cast checkpoint is closed");
    assert_eq!(state.prio, Some(P1), "priority player restored");
    assert!(state.history.is_none(), "the spell was not cast");
    assert!(state.waiting_triggers.is_empty(), "no cast trigger waits");
    s
}

/// REQ-CORE-005, REQ-CAST-001 (CR-017): a cancel in the second request after a round that listed
/// the library-touching `test.ability_lib` keeps that activation (mills 2, its mark) and reverses
/// the spell, reaching the same state as the reversal of an unpayable cast at step 8 with the
/// same activation; a cancel in the first request, and a cancel after a non-library activation,
/// restore the exact pre-cast state (CR 734.1, 601.2g, 605.3a, 605.3b).
#[test]
fn req_core_005_window_cancel_after_library_activation() {
    // CR 734.1 "Players may not reverse actions that moved cards to a library, moved cards from a
    // library to any zone other than the stack, caused a library to be shuffled, or caused cards
    // from a library to be revealed."
    // CR 605.3b "...it resolves immediately after it is activated."
    let lc = locked("{R}{R}");
    let lib = pay_with(&[(6, "test.ability_lib")]);
    let st = library_state(true);

    // A. Reference: the same activation, then a plain answer; {R}{R} is unpayable (step 8).
    let s = drive(st.clone(), &lc, &[lib.clone(), pay_plain()]);
    let (path_a, run_a) = done(&s);
    let (reason, _, prio) = rolled_back(run_a);
    assert!(matches!(reason, PayStopReason::UnpayableMana), "{reason:?}");
    assert_eq!(prio, Some(P1));
    assert_eq!(path_a.library_mills, 2);
    assert_eq!(path_a.marks, vec!["activate:test.ability_lib".to_owned()]);

    // B. Cancel in the second request: the activation survives, the spell is reversed.
    let s = cancelled(&st, &lc, &[lib.clone(), ChoiceResponse::CancelAndRollback]);
    let (path_b, run_b) = done(&s);
    assert_eq!(
        path_b.library_mills, 2,
        "CR 734.1: the library action stays"
    );
    assert_eq!(path_b.marks, vec!["activate:test.ability_lib".to_owned()]);
    assert_restored(path_b, run_b);
    assert_eq!(
        path_b.state_hash(),
        path_a.state_hash(),
        "the same activation, the same reversal"
    );

    // C1. Cancel in the first request: an exact rollback.
    let s = cancelled(&st, &lc, &[ChoiceResponse::CancelAndRollback]);
    let (state, run) = done(&s);
    assert_eq!(state.library_mills, 0);
    assert!(state.marks.is_empty());
    assert_eq!(state.state_hash(), st.state_hash());
    assert_eq!(state.state_hash(), run.pre_hash);

    // C2. Not library-touching: the activation is reversed with the cast (exact restore).
    let plain_st = library_state(false);
    let s = cancelled(&plain_st, &lc, &[lib, ChoiceResponse::CancelAndRollback]);
    let (state, run) = done(&s);
    assert_eq!(state.library_mills, 0);
    assert!(state.marks.is_empty());
    assert_eq!(state.activation_count(6, "test.ability_lib"), 0);
    assert_eq!(state.state_hash(), plain_st.state_hash());
    assert_eq!(state.state_hash(), run.pre_hash);
}

/// REQ-CORE-005, REQ-CAST-001 (CR-017): rounds `[a]` (non-library, {T}: add R from 3) and `[lib]`
/// (library-touching, spends nothing), then a cancel: `lib` survives with its whole effect and `a`
/// is reversed (its source untapped, no activation count, its red gone): `lib` did not spend
/// `a`'s mana, so there is no dependency (CR 734.1).
#[test]
fn req_core_005_window_cancel_mixed_rounds() {
    // CR 734.1 "Players may not reverse actions that moved cards to a library, moved cards from a
    // library to any zone other than the stack, caused a library to be shuffled, or caused cards
    // from a library to be revealed."
    let lc = locked("{R}{R}");
    for report in [Report::Honest, Report::Off] {
        let mut st = library_state(true).with_ability(
            3,
            "test.ability_a",
            Script {
                adds: vec![red(3)],
                taps: true,
                ..Script::default()
            },
        );
        st.carry_mana = true;
        st.report = report;
        let s = cancelled(
            &st,
            &lc,
            &[
                pay_with(&[(3, "test.ability_a")]),
                pay_with(&[(6, "test.ability_lib")]),
                ChoiceResponse::CancelAndRollback,
            ],
        );
        let (state, _) = done(&s);
        assert_eq!(state.library_mills, 2, "{report:?}: lib survives");
        assert_eq!(
            state.marks,
            vec!["activate:test.ability_lib".to_owned()],
            "{report:?}"
        );
        assert_eq!(
            state.activation_count(6, "test.ability_lib"),
            1,
            "{report:?}"
        );
        assert_eq!(state.activation_count(3, "test.ability_a"), 0, "{report:?}");
        assert!(!state.tapped.contains(&obj(3)), "{report:?}: a is reversed");
        assert!(
            !state.pool().units().contains(&red(3)),
            "{report:?}: a's red is gone: {:?}",
            state.pool().units()
        );
        assert_eq!(state.pool().units(), &[red(1), green(6)], "{report:?}");
    }
}

/// REQ-CORE-005, REQ-CAST-001 (CR-017 with CR-015): rounds `[tap_red]`, `[convert]` (spends
/// `tap_red`'s red, library-touching) from an empty pool, then a cancel: both stay, exactly as the
/// step-8 reversal of the one answer `[tap_red, convert]` keeps them (CR 734.1).
#[test]
fn req_core_005_window_cancel_keeps_dependency() {
    // CR 734.1 "... unless mana from those abilities ... was spent on another mana ability that
    // wasn't reversed. Players may not reverse actions that moved cards to a library, moved cards
    // from a library to any zone other than the stack, caused a library to be shuffled, or caused
    // cards from a library to be revealed."
    for report in [Report::Honest, Report::Off] {
        let st = convert_state(&[], report);
        let s = cancelled(
            &st,
            &locked("{9}"),
            &[
                pay_with(&[(10, "test.tap_red")]),
                pay_with(&[(13, "test.convert")]),
                ChoiceResponse::CancelAndRollback,
            ],
        );
        let (state, _) = done(&s);
        assert_eq!(
            state.tapped,
            BTreeSet::from([obj(10), obj(13)]),
            "{report:?}: tap_red's mana was spent on convert"
        );
        assert_eq!(state.pool().units(), &[green(13)], "{report:?}");
        assert_eq!(state.library_mills, 1, "{report:?}");
        assert_eq!(state.activation_count(10, "test.tap_red"), 1, "{report:?}");
        assert_eq!(state.activation_count(13, "test.convert"), 1, "{report:?}");
        let pair = run_pair(
            convert_state(&[], report),
            (10, "test.tap_red"),
            (13, "test.convert"),
        );
        assert_eq!(retained(state), retained(&pair), "{report:?}");
    }
}

/// REQ-CAST-001 (CR-015): the methods of an answer that activated an ability are discarded; the
/// methods of the request that ends the window apply (CR 601.2g, 601.2h, 702.51b).
#[test]
fn req_cast_001_window_methods_of_activating_answer_discarded() {
    // CR 601.2g, CR 601.2h, CR 702.51b
    let mut st = repeatable_red().with_units(&[red(1), green(2)]);
    st.offers = vec![("test.method_a".to_owned(), vec![obj(11), obj(12)])];
    let lc = locked("{1}{R}");
    let with_method = |abilities: &[(u64, &str)]| ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: vec![(0, vec![obj(11)])],
        mana_abilities: abilities
            .iter()
            .map(|(s, id)| (obj(*s), (*id).to_owned()))
            .collect(),
    };

    // Method in the activating answer: discarded; the plain final answer pays {1} with mana.
    let s = drive(
        st.clone(),
        &lc,
        &[with_method(&[(3, "test.ability_a")]), pay_plain()],
    );
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed, got {:?}", run.result.as_ref().err());
    };
    assert_eq!(spent.len(), 2, "{spent:?}");
    assert!(
        state.used_for_methods.is_empty(),
        "the method was discarded"
    );
    assert!(!state.calls.iter().any(|c| c.starts_with("method:")));
    assert_eq!(state.activation_count(3, "test.ability_a"), 1);
    assert_eq!(state.pool().len(), 1);

    // Method in the final answer: applied.
    let s = drive(
        st,
        &lc,
        &[pay_with(&[(3, "test.ability_a")]), with_method(&[])],
    );
    let (state, run) = done(&s);
    let Ok(PayOutcome::Committed { spent, .. }) = &run.result else {
        panic!("expected Committed, got {:?}", run.result.as_ref().err());
    };
    assert_eq!(spent.len(), 1, "{spent:?}");
    assert_eq!(spent[0].mana_type, ManaType::Red);
    assert_eq!(state.used_for_methods, vec![obj(11)]);
    assert_eq!(state.pool().len(), 2);
}

/// A (source 3, {T}: add R, not library-touching) and B (source 5: spend {R}: add G, mills 1,
/// library-touching). `staged`: B is available only while the pool holds R.
fn cross_round_state(staged: bool) -> FakeState {
    let mut st = FakeState::new()
        .with_ability(
            3,
            "test.ability_a",
            Script {
                adds: vec![red(3)],
                taps: true,
                ..Script::default()
            },
        )
        .with_ability(
            5,
            "test.ability_b",
            Script {
                adds: vec![green(5)],
                costs: Some(ManaType::Red),
                needs_pool: staged,
                library_touching: true,
                mills: 1,
                ..Script::default()
            },
        );
    st.carry_mana = true;
    st
}

/// What a rollback retained: pool, tapped sources, activations, marks and library effects.
fn retained(st: &FakeState) -> String {
    format!(
        "{:?} {:?} {:?} {:?} {}",
        st.pool().units(),
        st.tapped,
        st.activations,
        st.marks,
        st.library_mills
    )
}

/// REQ-CAST-001, REQ-CORE-005 (CR-015 with CR 734.1): A in round 1, B (library-touching, spends
/// A's R) in round 2, then an unpayable cost: the rollback retains A and B exactly as one answer
/// [A, B] does (A's mana was spent on B, which is not reversed) (CR 734.1, 601.2g, 605.3a).
#[test]
fn req_cast_001_window_cross_round_durability() {
    // CR 734.1 "... unless mana from those abilities ... was spent on another mana ability that
    // wasn't reversed. Players may not reverse actions that moved cards to a library ...",
    // CR 601.2g, CR 605.3a
    let lc = locked("{G}{G}{G}");

    let staged = cross_round_state(true);
    let mut s = start(staged.clone(), &lc);
    let r1 = s.pending().expect("asks").clone();
    assert_eq!(
        ask_of(&r1).mana_abilities,
        vec![ability(3, "test.ability_a")]
    );
    s.submit(r1.request_id, pay_with(&[(3, "test.ability_a")]))
        .expect("valid answer");
    let r2 = s.pending().expect("CR-015: a second request").clone();
    assert_eq!(
        ask_of(&r2).mana_abilities,
        vec![ability(5, "test.ability_b")]
    );
    s.submit(r2.request_id, pay_with(&[(5, "test.ability_b")]))
        .expect("valid answer");
    let r3 = s.pending().expect("CR-015: a third request").request_id;
    s.submit(r3, pay_plain()).expect("valid answer");
    let (state, run) = done(&s);
    let (reason, _, prio) = rolled_back(run);
    assert!(matches!(reason, PayStopReason::UnpayableMana), "{reason:?}");
    assert_eq!(prio, Some(P1));
    assert_eq!(run.depth, 0);
    assert!(state.waiting_triggers.is_empty());
    assert!(state.history.is_none());
    assert_eq!(state.library_mills, 1, "B's library effect is retained");
    assert!(
        state.tapped.contains(&obj(3)),
        "A is retained: its mana was spent on B"
    );
    assert_eq!(state.pool().units(), &[green(5)]);

    // One answer [A, B] on a host that lists both.
    let flat = cross_round_state(false);
    let s1 = start(flat.clone(), &lc);
    assert_eq!(
        ask_of(s1.pending().expect("asks")).mana_abilities,
        vec![ability(3, "test.ability_a"), ability(5, "test.ability_b")]
    );
    let s1 = drive(
        flat,
        &lc,
        &[
            pay_with(&[(3, "test.ability_a"), (5, "test.ability_b")]),
            pay_plain(),
        ],
    );
    let (flat_state, flat_run) = done(&s1);
    let (flat_reason, _, _) = rolled_back(flat_run);
    assert!(matches!(flat_reason, PayStopReason::UnpayableMana));
    assert_eq!(retained(state), retained(flat_state));
}

// ---------------------------------------------------------------------------------------------
// D17. CR-016: the host reports which pool units an activation removed
// ---------------------------------------------------------------------------------------------

/// `test.tap_red` (source 10: {T}: add R from 10) and `test.convert` (source 13: {T} + spend {R}:
/// add G from 13, mills 1, library-touching = durable), with the given initial pool and report.
fn convert_state(pool: &[ManaUnit], report: Report) -> FakeState {
    let mut st = FakeState::new()
        .with_units(pool)
        .with_ability(
            10,
            "test.tap_red",
            Script {
                adds: vec![red(10)],
                taps: true,
                ..Script::default()
            },
        )
        .with_ability(
            13,
            "test.convert",
            Script {
                adds: vec![green(13)],
                costs: Some(ManaType::Red),
                taps: true,
                library_touching: true,
                mills: 1,
                ..Script::default()
            },
        );
    st.carry_mana = true;
    st.report = report;
    st
}

/// Answers `[first, second]`, then the CR-015 follow-up plainly, on an unpayable cost {9}; the
/// cast rolls back completely (closed checkpoint, priority kept, no trigger, no history).
fn run_pair(st: FakeState, first: (u64, &str), second: (u64, &str)) -> FakeState {
    let s = drive(
        st,
        &locked("{9}"),
        &[pay_with(&[first, second]), pay_plain()],
    );
    let (state, run) = done(&s);
    let (reason, _, prio) = rolled_back(run);
    assert!(matches!(reason, PayStopReason::UnpayableMana), "{reason:?}");
    assert_eq!(prio, Some(P1));
    assert_eq!(run.depth, 0, "the cast checkpoint is closed");
    assert!(state.waiting_triggers.is_empty());
    assert!(state.history.is_none());
    state.clone()
}

/// REQ-CAST-001, REQ-CORE-005 (CR-016, case A): the pool already holds a red unit equal in every
/// field to the one `tap_red` adds; `convert` spends the pre-existing one (the lowest index), so
/// `tap_red`'s mana was not spent on it and `tap_red` is reversed: only source 13 stays tapped,
/// the pool is [G from 13] and the mill is retained, with the reporting host and with the default
/// host (CR 734.1).
#[test]
fn req_core_005_removal_case_a_equal_unit() {
    // CR 734.1 "... unless mana from those abilities ... was spent on another mana ability that
    // wasn't reversed."
    for report in [Report::Honest, Report::Off] {
        let st = convert_state(&[red(10)], report);
        let state = run_pair(st, (10, "test.tap_red"), (13, "test.convert"));
        assert_eq!(state.tapped, BTreeSet::from([obj(13)]), "{report:?}");
        assert_eq!(state.pool().units(), &[green(13)], "{report:?}");
        assert_eq!(state.library_mills, 1, "{report:?}: the mill is retained");
        assert_eq!(state.activation_count(10, "test.tap_red"), 0, "{report:?}");
        assert_eq!(state.activation_count(13, "test.convert"), 1, "{report:?}");
    }
}

/// REQ-CAST-001, REQ-CORE-005 (CR-016): the control with a distinct pre-existing red (another
/// source) reverses `tap_red`; case C (empty pool: `convert` spends `tap_red`'s own red) retains
/// it, with the reporting host and with the default host (CR 734.1).
#[test]
fn req_core_005_removal_control_and_case_c() {
    // CR 734.1
    for report in [Report::Honest, Report::Off] {
        // Control: distinct red from source 20.
        let st = convert_state(&[red(20)], report);
        let state = run_pair(st, (10, "test.tap_red"), (13, "test.convert"));
        assert_eq!(state.tapped, BTreeSet::from([obj(13)]), "{report:?}");
        assert_eq!(state.pool().units(), &[green(13)], "{report:?}");
        assert_eq!(state.library_mills, 1);

        // Case C: empty pool.
        let st = convert_state(&[], report);
        let state = run_pair(st, (10, "test.tap_red"), (13, "test.convert"));
        assert_eq!(
            state.tapped,
            BTreeSet::from([obj(10), obj(13)]),
            "{report:?}: tap_red's mana was spent on convert"
        );
        assert_eq!(state.pool().units(), &[green(13)], "{report:?}");
        assert_eq!(state.library_mills, 1);
        assert_eq!(state.activation_count(10, "test.tap_red"), 1);
    }
}

/// `recycle` (source 10: spend {R}: add R from 10, mills 1, library-touching) with `tap_red`.
fn recycle_state(report: Report) -> FakeState {
    convert_state(&[], report).with_ability(
        10,
        "test.recycle",
        Script {
            adds: vec![red(10)],
            costs: Some(ManaType::Red),
            library_touching: true,
            mills: 1,
            ..Script::default()
        },
    )
}

/// REQ-CAST-001, REQ-CORE-005 (CR-016): `recycle` spends `tap_red`'s red and adds an equal red
/// (the pool is identical before and after). With the reporting host the dependency is seen and
/// `tap_red` is retained (source 10 tapped, the mill retained, the pool [R from 10]). The default
/// host cannot report it: per CR-016 "a host that spends and reproduces equal units MUST override
/// `last_activation_removed`", so only the absence of a panic and the conservation of mana are
/// asserted for it (CR 734.1).
#[test]
fn req_core_005_removal_spend_and_reproduce() {
    // CR 734.1 "... unless mana from those abilities ... was spent on another mana ability that
    // wasn't reversed."
    let st = recycle_state(Report::Honest);
    let state = run_pair(st, (10, "test.tap_red"), (10, "test.recycle"));
    assert!(state.tapped.contains(&obj(10)), "tap_red is retained");
    assert_eq!(state.activation_count(10, "test.tap_red"), 1);
    assert_eq!(state.library_mills, 1, "the mill is retained");
    assert_eq!(state.pool().units(), &[red(10)]);

    // Default host: no panic, mana conserved (at most the one red that was produced).
    let st = recycle_state(Report::Off);
    let state = run_pair(st, (10, "test.tap_red"), (10, "test.recycle"));
    assert_eq!(state.library_mills, 1, "the mill is retained");
    assert!(state.pool().len() <= 1, "{:?}", state.pool().units());
    assert!(state.pool().units().iter().all(|u| *u == red(10)));
    assert_eq!(
        state.tapped.contains(&obj(10)),
        !state.pool().is_empty(),
        "the red exists only if tap_red stays"
    );
}

/// REQ-CAST-001, REQ-CORE-005 (CR-016): an invalid report (an index out of range, or a duplicate
/// index) is ignored: the result is the inferred one, with no panic (R12; CR 734.1).
#[test]
fn req_core_005_removal_invalid_report_falls_back() {
    // CR 734.1
    for report in [Report::OutOfRange, Report::Duplicate] {
        let st = convert_state(&[red(10)], report);
        let state = run_pair(st, (10, "test.tap_red"), (13, "test.convert"));
        let st_off = convert_state(&[red(10)], Report::Off);
        let off = run_pair(st_off, (10, "test.tap_red"), (13, "test.convert"));
        assert_eq!(retained(&state), retained(&off), "{report:?}");
        assert_eq!(state.tapped, BTreeSet::from([obj(13)]), "{report:?}");

        let st = convert_state(&[], report);
        let state = run_pair(st, (10, "test.tap_red"), (13, "test.convert"));
        assert_eq!(
            state.tapped,
            BTreeSet::from([obj(10), obj(13)]),
            "{report:?}"
        );
        assert_eq!(state.pool().units(), &[green(13)], "{report:?}");
    }
}

/// REQ-CORE-005, REQ-CAST-001 (CR-016): the durable restore replays the step in recorded order.
/// From the pool `[R from 10, U from 2]`, `recycle` spends the red at index 0 and appends an equal
/// red, so after the rollback the pool is `[U from 2, R from 10]` (a multiset restore would keep
/// `[R, U]`); from `[U from 2]`, `[tap_red, recycle]` leaves `[U from 2, R from 10]` (CR 734.1).
#[test]
fn req_core_005_recycle_keeps_pool_order() {
    // CR 734.1 "Players may not reverse actions that moved cards to a library, moved cards from a
    // library to any zone other than the stack, caused a library to be shuffled, or caused cards
    // from a library to be revealed."
    for report in [Report::Honest, Report::Off] {
        let st = recycle_state(report).with_units(&[red(10), blue(2)]);
        let s = drive(
            st,
            &locked("{9}"),
            &[pay_with(&[(10, "test.recycle")]), pay_plain()],
        );
        let (state, run) = done(&s);
        let (reason, _, prio) = rolled_back(run);
        assert!(matches!(reason, PayStopReason::UnpayableMana), "{reason:?}");
        assert_eq!(prio, Some(P1));
        assert_eq!(run.depth, 0);
        assert_eq!(state.library_mills, 1, "{report:?}: the mill is retained");
        assert_eq!(
            state.pool().units(),
            &[blue(2), red(10)],
            "{report:?}: the red was spent at index 0 and an equal red appended"
        );
    }

    // [tap_red, recycle] from [U]: recycle spends tap_red's red (reported), both stay.
    let st = recycle_state(Report::Honest).with_units(&[blue(2)]);
    let state = run_pair(st, (10, "test.tap_red"), (10, "test.recycle"));
    assert_eq!(state.library_mills, 1);
    assert_eq!(state.activation_count(10, "test.tap_red"), 1);
    assert_eq!(state.pool().units(), &[blue(2), red(10)]);

    // Default host (CR-016: it cannot report the spend): the blue stays first, mana conserved.
    let st = recycle_state(Report::Off).with_units(&[blue(2)]);
    let state = run_pair(st, (10, "test.tap_red"), (10, "test.recycle"));
    assert_eq!(state.library_mills, 1);
    assert_eq!(state.pool().units().first(), Some(&blue(2)));
    assert!(state.pool().len() <= 2, "{:?}", state.pool().units());
}

/// `test.sink_red` (source 11: spend {R}, adds nothing; not library-touching, so reversible)
/// with `recycle_state`.
fn sink_recycle_state(report: Report) -> FakeState {
    recycle_state(report).with_ability(
        11,
        "test.sink_red",
        Script {
            costs: Some(ManaType::Red),
            ..Script::default()
        },
    )
}

/// REQ-CORE-005, REQ-CAST-001 (CR-016, CR-017; thread 4762813034, test host): the durable
/// restore replays a step on the unit occurrence it spent, not on the earliest equal unit. From
/// `[R1, U, R2, G]` (R1 and R2 equal by value, told apart only by host identity), the reversible
/// `sink_red` spends R1, then the durable `recycle` spends R2 and appends an equal red R3; the
/// cast rolls back, `sink_red` is reversed and `recycle` is kept, so the pool is `[R1, U, G, R3]`
/// by identity (`[R, U, G, R]` by value). The default host (CR-016: no removal report) keeps the
/// mill and conserves mana (CR 734.1).
#[test]
fn req_core_005_recycle_replays_spent_occurrence() {
    // CR 734.1 "Players may not reverse actions that moved cards to a library, moved cards from a
    // library to any zone other than the stack, caused a library to be shuffled, or caused cards
    // from a library to be revealed."
    let start = [red(10), blue(2), red(10), green(3)];
    for report in [Report::Honest, Report::Off] {
        let st = sink_recycle_state(report).with_units(&start);
        let ids = st.pool_ids();
        let state = run_pair(st, (11, "test.sink_red"), (10, "test.recycle"));
        assert_eq!(state.library_mills, 1, "{report:?}: the mill is retained");
        assert_eq!(state.activation_count(10, "test.recycle"), 1, "{report:?}");
        if report == Report::Off {
            // Mana conserved: sink_red reversed (R1 back), recycle's spend and add kept.
            assert_eq!(state.pool().len(), 4, "{:?}", state.pool().units());
            assert_eq!(state.pool().count(ManaType::Red), 2);
            assert_eq!(state.pool().count(ManaType::Blue), 1);
            assert_eq!(state.pool().count(ManaType::Green), 1);
            continue;
        }
        assert_eq!(
            state.activation_count(11, "test.sink_red"),
            0,
            "sink_red is reversed"
        );
        assert_eq!(
            state.pool().units(),
            &[red(10), blue(2), green(3), red(10)],
            "recycle spent R2, not R1"
        );
        // By identity: R1, U and G survive in order, then the red recycle added (a new unit).
        let after = state.pool_ids();
        assert_eq!(
            after.get(..3),
            Some(&[ids[0], ids[1], ids[3]][..]),
            "{after:?}"
        );
        assert!(
            !ids.contains(&after[3]),
            "the last red is the new one: {after:?}"
        );
    }
}

/// REQ-CAST-001, REQ-CORE-005. Only output one can fuel the durable activation.
/// Scratch selection, the producer probe and real rollback must all use the same index.
#[test]
fn req_core_005_selected_output_survives_durable_dependency() {
    let mut state = convert_state(&[], Report::Honest);
    let tap = state
        .abilities
        .get_mut(&ability(10, "test.tap_red"))
        .unwrap();
    tap.adds = vec![blue(10)];
    tap.alternate = Some(vec![red(10)]);
    let cost = locked("{9}");
    let mut session = drive(state.clone(), &cost, &[pay_with(&[(10, "test.tap_red")])]);
    let request = session.pending().unwrap().clone();
    let number = |n| ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Number(n),
    };
    assert_eq!(request.choice_type, ChoiceType::ChooseOptionOrValue);
    assert_eq!((request.min, request.max), (0, 1));
    assert_eq!(request.default_on_timeout, number(0));
    for bad in [
        number(-1),
        number(2),
        pay_plain(),
        ChoiceResponse::CancelAndRollback,
    ] {
        assert!(session.submit(request.request_id, bad).is_err());
        assert_eq!(session.pending(), Some(&request));
        assert_eq!(session.base().state_hash(), state.state_hash());
    }
    session.submit(request.request_id, number(1)).unwrap();
    let conversion = pay_with(&[(13, "test.convert")]);
    session
        .submit(session.pending().unwrap().request_id, conversion)
        .expect("red funds conversion");
    session
        .submit(
            session.pending().unwrap().request_id,
            ChoiceResponse::CancelAndRollback,
        )
        .unwrap();
    let (after, run) = done(&session);
    assert!(matches!(run.result, Ok(PayOutcome::Cancelled(_))));
    assert_eq!(after.tapped, BTreeSet::from([obj(10), obj(13)]));
    assert_eq!(after.pool().units(), &[green(13)]);
    assert_eq!(after.library_mills, 1);
    let replay = ChoiceSession::replay(state, procedure(cost), session.answers()).expect("replay");
    assert_eq!(done(&replay).0.state_hash(), after.state_hash());
}
