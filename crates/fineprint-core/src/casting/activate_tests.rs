// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of activating an ability (`casting::activate`, compiled as the `activate_tests`
// module of `casting`): REQ-CAST-001 (activation through the casting procedure, CR 602.2,
// 602.2b; restrictions CR 602.1b, 602.5a-602.5e, 307.5, 117.1a; loyalty CR 606.3-606.6;
// summoning sickness from continuous control CR 302.6, 702.10c; rollback CR 734.1, 734.2) and
// REQ-DSL-007 (every non-mana CostAST node paid or refused atomically, CR 601.2h, 118.3). A
// synthetic in-test host with neutral ids only (R5).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_base::prng::Pcg64Dxsm;
use fineprint_dsl::ability::Layer;
use fineprint_dsl::ability::{
    ActivationLimit, ActivationTiming, CostAST, RuleKind, RuleModification,
};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter,
    ValueExpressionAST, Zone,
};
use fineprint_dsl::mana::ManaCostDSL;

use super::activate::{MAX_EARLY_SYMBOLS, cost_candidates, pay_composite_with_choices};
use super::*;
use crate::actions::TimingContext;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceResponse, ChoiceSession, ChoiceTarget, Interrupt, Status,
};
use crate::events::Phase;
use crate::layers::{
    CostStages, EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect,
    RuleEntry, RuleSet, build_rule_set,
};
use crate::mana::{ManaPool, ManaType, ManaUnit, SpendPurpose};
use crate::memory::SpellHistory;
use crate::permanent::Permanents;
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

fn lit(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// The ability's source.
const SOURCE: u64 = 11;
/// The first stack id.
const STACK: u64 = 100;

fn self_sel() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

fn any_sel() -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: None,
        count: None,
        ordering: None,
        predicate: None,
    })
}

fn creature_sel() -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: None,
        count: None,
        ordering: None,
        predicate: Some(Box::new(PredicateAST::IsCreature)),
    })
}

/// Matches nothing in the fake.
fn none_sel() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::Controller)
}

fn ids(v: &[u64]) -> Vec<ObjectId> {
    v.iter().map(|n| o(*n)).collect()
}

fn set(v: &[u64]) -> BTreeSet<ObjectId> {
    ids(v).into_iter().collect()
}

fn mana(text: &str) -> ManaCostDSL {
    ManaCostDSL::parse(text).expect("mana cost")
}

/// Every player matches.
struct Env;

impl PostLayerEnvironment for Env {
    fn players(&self) -> Vec<PlayerId> {
        vec![p(1), p(2)]
    }

    fn matches_player(
        &self,
        _selector: &PlayerSelectorAST,
        _controller: PlayerId,
        _source: Option<ObjectId>,
        _candidate: PlayerId,
    ) -> bool {
        true
    }
}

/// A rule set with one `PROHIBITION` on `"ACTIVATE"` for player 1.
fn prohibit_activate() -> RuleSet {
    let mut reg = PostLayerEffects::new();
    let mut m = RuleModification::new(RuleKind::Prohibition);
    m.params.insert("action".to_owned(), "ACTIVATE".into());
    reg.register_rule(
        EffectId::new(7),
        RuleEffect {
            source: Some(o(900)),
            controller: p(2),
            timestamp: Timestamp::new(1),
            origin: EffectOrigin::Static { granted_at: None },
            players: PlayerAffected::Fixed(vec![p(1)].into_iter().collect()),
            modification: m,
        },
    )
    .expect("register rule");
    build_rule_set(&reg, &Env)
}

fn timing(active: u64, phase: Phase, stack_empty: bool) -> TimingContext {
    TimingContext {
        player: p(1),
        active_player: Some(p(active)),
        phase: Some(phase),
        step: None,
        stack_empty,
    }
}

/// Facts that allow activation: player 1 controls the source, instant timing, no limits.
fn facts() -> ActivationFacts {
    ActivationFacts {
        controller: p(1),
        timing: None,
        limits: None,
        uses_this_turn: 0,
        uses_this_game: 0,
        permitted_activators: None,
        only_if_met: true,
        is_loyalty: false,
        loyalty_activated_this_turn: false,
        requires_tap_symbol: false,
        is_creature: true,
        has_haste: false,
        controlled_since_turn: 1,
        controller_turn: 3,
        timing_context: timing(1, Phase::PrecombatMain, true),
    }
}

fn request() -> CastRequest {
    CastRequest {
        caster: p(1),
        object: o(SOURCE),
        kind: CastKind::Ability {
            ability_id: "a0".to_owned(),
        },
    }
}

/// A counter that clones share. It isn't part of the state, so `Debug`, from which the hash is
/// made, leaves the count out.
#[derive(Clone, Default)]
struct Scratches(Arc<AtomicUsize>);

impl std::fmt::Debug for Scratches {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Scratches")
    }
}

/// What is still to be paid. It isn't part of the state either.
#[derive(Clone, Default)]
struct Ahead(Option<ItemsAhead>);

impl std::fmt::Debug for Ahead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ahead")
    }
}

/// The synthetic host. Player 1 controls the battlefield objects 11 (the source, a creature),
/// 12 (a creature), 13 (an artifact) and 14 (a Food); hand 20-22; graveyard 30-32 (mana values
/// 1, 2, 3); library 40-41.
#[derive(Clone, Debug)]
pub(super) struct Fake {
    ahead: Ahead,
    rules: RuleSet,
    priority: Option<PlayerId>,
    facts: ActivationFacts,
    basis: CostBasis,
    stages: CostStages,
    reductions: Vec<ReductionStep>,
    slots: Vec<TargetSlotSpec>,
    stack: Vec<ObjectId>,
    next_object: u64,
    pub(super) battlefield: BTreeSet<ObjectId>,
    tapped: BTreeSet<ObjectId>,
    creatures: BTreeSet<ObjectId>,
    tappers: BTreeSet<ObjectId>,
    foods: BTreeSet<ObjectId>,
    hand: Vec<ObjectId>,
    graveyard: Vec<ObjectId>,
    library: Vec<ObjectId>,
    exile: Vec<ObjectId>,
    revealed: BTreeSet<ObjectId>,
    counters: BTreeMap<(ObjectId, String), i64>,
    mana_values: BTreeMap<ObjectId, u64>,
    life: i64,
    energy: i64,
    can_lose_life: bool,
    pool: ManaPool,
    prng: Pcg64Dxsm,
    fail_apply: bool,
    /// Actions on these objects fail, although they are listed.
    pub(super) refused: BTreeSet<ObjectId>,
    /// Whether an effect may keep what a payment moves.
    pub(super) replaced: bool,
    /// Paying a cost item fails with this error.
    fault: Option<ChoiceError>,
    noted: Vec<ChoiceError>,
    random_repeat: bool,
    /// This object can be picked only while the source is untapped.
    shy: Option<ObjectId>,
    /// Whether the host tracks the own symbols of a whole cost, and what it tracks.
    tracks: bool,
    symbols: Option<OwnSymbols>,
    /// While set, actions are only recorded here.
    deferred: Option<Vec<(CostAction, Vec<ObjectId>)>>,
    /// What the host says about the permanents that change others.
    movers: Option<Vec<ObjectId>>,
    /// An item, and the only object that pays it.
    announced: Option<(CostAST, ObjectId)>,
    /// How often a pick looked at a scratch copy, over all clones of this host.
    scratches: Scratches,
    /// How often a selector was evaluated, over all clones of this host.
    evaluated: Scratches,
    history: Option<SpellHistory>,
    recorded: u32,
    log: Vec<String>,
}

impl Fake {
    pub(super) fn new() -> Fake {
        let mut counters = BTreeMap::new();
        counters.insert((o(SOURCE), "loyalty".to_owned()), 3);
        counters.insert((o(12), "charge".to_owned()), 2);
        let mut mana_values = BTreeMap::new();
        for (id, mv) in [(30, 1), (31, 2), (32, 3)] {
            mana_values.insert(o(id), mv);
        }
        Fake {
            ahead: Ahead::default(),
            rules: RuleSet::default(),
            priority: Some(p(1)),
            facts: facts(),
            basis: CostBasis::free(vec![CostAST::TapSource]),
            stages: CostStages::default(),
            reductions: Vec::new(),
            slots: Vec::new(),
            stack: Vec::new(),
            next_object: STACK,
            battlefield: set(&[11, 12, 13, 14]),
            tapped: BTreeSet::new(),
            creatures: set(&[11, 12]),
            tappers: set(&[11, 12, 13]),
            foods: set(&[14]),
            hand: ids(&[20, 21, 22]),
            graveyard: ids(&[30, 31, 32]),
            library: ids(&[40, 41]),
            exile: Vec::new(),
            revealed: BTreeSet::new(),
            counters,
            mana_values,
            life: 20,
            energy: 3,
            can_lose_life: true,
            pool: ManaPool::new(),
            prng: Pcg64Dxsm::from_u64_seed(5),
            fail_apply: false,
            refused: BTreeSet::new(),
            replaced: false,
            fault: None,
            noted: Vec::new(),
            random_repeat: false,
            shy: None,
            tracks: false,
            symbols: None,
            deferred: None,
            movers: None,
            announced: None,
            scratches: Scratches::default(),
            evaluated: Scratches::default(),
            history: None,
            recorded: 0,
            log: Vec::new(),
        }
    }

    fn with_cost(mut self, other: Vec<CostAST>) -> Fake {
        self.basis = CostBasis::free(other);
        self
    }

    fn loyalty(&self) -> i64 {
        self.counter(SOURCE, "loyalty")
    }

    fn counter(&self, id: u64, kind: &str) -> i64 {
        self.counters
            .get(&(o(id), kind.to_owned()))
            .copied()
            .unwrap_or(0)
    }

    fn set_loyalty(&mut self, n: i64) {
        self.counters.insert((o(SOURCE), "loyalty".to_owned()), n);
    }

    fn matches(&self, source: ObjectId, selector: Option<&ObjectSelectorAST>, x: ObjectId) -> bool {
        if self.shy == Some(x) && self.tapped.contains(&source) {
            return false;
        }
        match selector {
            None => false,
            Some(ObjectSelectorAST::Ref(ReferenceAST::SelfRef)) => x == source,
            Some(ObjectSelectorAST::Ref(_)) => false,
            Some(ObjectSelectorAST::Filter(f)) => {
                f.predicate.as_deref().is_none_or(|p| self.holds(p, x))
            }
        }
    }

    fn holds(&self, predicate: &PredicateAST, x: ObjectId) -> bool {
        match predicate {
            PredicateAST::And(all) => all.iter().all(|p| self.holds(p, x)),
            PredicateAST::Not(p) => !self.holds(p, x),
            PredicateAST::IsCreature => self.creatures.contains(&x),
            PredicateAST::Tapped => self.tapped.contains(&x),
            PredicateAST::Untapped => !self.tapped.contains(&x),
            PredicateAST::HasCounter { kind, .. } => self.counter(x.get(), kind) > 0,
            _ => true,
        }
    }

    /// The same board for a search that may assume nothing about it (`None`), or that only these
    /// permanents change others.
    pub(super) fn with_movers(&self, movers: Option<Vec<ObjectId>>) -> Fake {
        let mut fake = self.clone();
        fake.movers = movers;
        fake
    }

    /// The host tracks the own symbols of `items`, or doesn't.
    pub(super) fn tracking(mut self, items: Option<&[CostAST]>) -> Fake {
        self.tracks = items.is_some();
        self.symbols = items.map(|items| OwnSymbols::of(o(SOURCE), items));
        self
    }

    /// What is still to be paid, which the host then keeps.
    pub(super) fn looking_ahead(mut self, ahead: ItemsAhead) -> Fake {
        self.ahead = Ahead(Some(ahead));
        self
    }

    /// Some permanents tapped, some counters of two kinds, some resources and mana. `below` draws
    /// a number less than its argument.
    pub(super) fn shuffled(below: &mut dyn FnMut(u64) -> u64) -> Fake {
        let mut fake = Fake::new();
        for id in [11, 12, 13, 14] {
            if below(4) == 0 {
                fake.tapped.insert(o(id));
            }
            if below(3) == 0 {
                fake.creatures.insert(o(id));
            }
            for kind in ["a", "b"] {
                let n = i64::try_from(below(4)).expect("small") - 1;
                fake.counters.insert((o(id), kind.to_owned()), n.max(0));
            }
        }
        if below(4) == 0 {
            fake.foods.insert(o(11));
        }
        let life = [0, 3, 6, 20];
        fake.life = life[usize::try_from(below(4)).expect("small")];
        fake.can_lose_life = below(5) > 0;
        for i in 0..below(3) {
            let unit = ManaUnit::new(ManaType::Colorless, o(60 + i));
            fake.pool.add(unit);
        }
        fake
    }

    fn zone_list(&self, zone: Zone) -> Vec<ObjectId> {
        match zone {
            Zone::Graveyard => self.graveyard.clone(),
            Zone::Library => self.library.clone(),
            Zone::Hand => self.hand.clone(),
            Zone::Battlefield => self.battlefield.iter().copied().collect(),
            _ => Vec::new(),
        }
    }

    fn remove_from(&mut self, zone: Zone, x: ObjectId) {
        match zone {
            Zone::Graveyard => self.graveyard.retain(|y| *y != x),
            Zone::Library => self.library.retain(|y| *y != x),
            Zone::Hand => self.hand.retain(|y| *y != x),
            Zone::Battlefield => {
                self.battlefield.remove(&x);
            }
            _ => {}
        }
    }
}

impl Transactional for Fake {
    fn state_hash(&self) -> Digest {
        sha256(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.priority
    }

    /// CR 734.1: a card moved from the library to exile stays moved.
    fn carry_durable(mut restored: Self, before: &Self, after: &Self) -> Self {
        for x in &before.library {
            if !after.library.contains(x) && restored.library.contains(x) {
                restored.library.retain(|y| y != x);
                restored.exile.push(*x);
            }
        }
        restored
    }
}

impl CastState for Fake {
    fn rule_set(&self) -> &RuleSet {
        &self.rules
    }

    fn are_opponents(&self, a: PlayerId, b: PlayerId) -> bool {
        a != b
    }

    fn target_controller(&self, t: ChoiceTarget) -> PlayerId {
        match t {
            ChoiceTarget::Player(x) => x,
            ChoiceTarget::Object(_) => p(1),
        }
    }

    fn mode_spec(&self, _req: &CastRequest) -> Option<ModeSpec> {
        None
    }

    fn cost_spec(&self, _req: &CastRequest, _modes: &[u32]) -> CostSpec {
        CostSpec::default()
    }

    fn target_slots(
        &self,
        _req: &CastRequest,
        _modes: &[u32],
        _costs: &CostChoice,
    ) -> Vec<TargetSlotSpec> {
        self.slots.clone()
    }

    fn division_total(&self, _req: &CastRequest, _proposal: &Proposal) -> Option<u64> {
        None
    }

    fn put_on_stack(&mut self, _req: &CastRequest) -> ObjectId {
        let id = o(self.next_object);
        self.next_object += 1;
        self.stack.push(id);
        id
    }

    fn source_has_quality(&self, _r: &CastRequest, _s: ObjectId, _q: &str) -> bool {
        false
    }

    fn prohibition_applies(
        &self,
        _entry: &RuleEntry,
        _req: &CastRequest,
        _stack_object: ObjectId,
        _proposal: &Proposal,
    ) -> bool {
        true
    }

    fn prohibition_could_lapse(&self, _entry: &RuleEntry, _req: &CastRequest) -> bool {
        false
    }
}

impl PayState for Fake {
    fn mana_pool(&self, _player: PlayerId) -> &ManaPool {
        &self.pool
    }

    fn mana_pool_mut(&mut self, _player: PlayerId) -> &mut ManaPool {
        &mut self.pool
    }

    fn available_mana_abilities(&self, _player: PlayerId) -> Vec<(ObjectId, String)> {
        Vec::new()
    }

    fn activate_mana_ability(
        &mut self,
        _player: PlayerId,
        _source: ObjectId,
        _ability_id: &str,
    ) -> Result<ManaActivation, PayError> {
        Err(PayError::Unpayable)
    }

    fn cost_is_late(&self, _player: PlayerId, item: &CostAST) -> bool {
        cost_node_is_late(item)
    }

    fn items_ahead(&self) -> Option<&ItemsAhead> {
        self.ahead.0.as_ref()
    }

    /// Only if the test began to look ahead.
    fn set_items_ahead(&mut self, ahead: Option<ItemsAhead>) {
        if self.ahead.0.is_some() {
            self.ahead = Ahead(ahead);
        }
    }

    fn pay_cost_item(
        &mut self,
        player: PlayerId,
        _stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        pay_cost_node(self, player, o(SOURCE), item)
    }

    fn pay_cost_item_with_choices(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        if let Some(e) = &self.fault {
            // What was paid before the error is taken back too.
            self.tapped.insert(o(SOURCE));
            return Err(e.clone().into());
        }
        Ok(self.pay_cost_item(player, stack_object, item))
    }

    fn note_work_limit(&mut self, limit: &crate::choice::WorkLimit) {
        let e = ChoiceError::WorkLimit(Box::new(limit.clone()));
        self.noted.push(e);
    }

    fn note_definition_error(&mut self, e: &crate::choice::DefinitionError) {
        self.noted.push(e.clone().into());
    }

    fn pay_life(&mut self, _player: PlayerId, amount: u64) -> Result<(), PayError> {
        let a = i64::try_from(amount).map_err(|_| PayError::Unpayable)?;
        if self.life < a {
            return Err(PayError::Unpayable);
        }
        self.life -= a;
        Ok(())
    }

    fn payment_methods(
        &self,
        _player: PlayerId,
        _stack_object: ObjectId,
        _cost: &LockedCost,
    ) -> Vec<PaymentMethodOffer> {
        Vec::new()
    }

    fn apply_payment_method(
        &mut self,
        _player: PlayerId,
        _stack_object: ObjectId,
        _offer: &PaymentMethodOffer,
        _objects: &[ObjectId],
        _remaining: &ManaComponent,
    ) -> Result<ManaComponent, PayError> {
        Err(PayError::Unpayable)
    }

    fn record_cast(&mut self, _player: PlayerId, _stack_object: ObjectId, history: SpellHistory) {
        self.history = Some(history);
    }

    fn queue_cast_triggers(&mut self, _player: PlayerId, stack_object: ObjectId) {
        self.log.push(format!("triggers {}", stack_object.get()));
    }

    fn purpose(&self, _player: PlayerId, _stack_object: ObjectId) -> SpendPurpose {
        SpendPurpose::new(["ability"])
    }
}

impl CostHost for Fake {
    fn payments_are_replaced(&self) -> bool {
        self.replaced
    }

    fn own_symbols(&self) -> Option<&OwnSymbols> {
        self.symbols.as_ref()
    }

    fn set_own_symbols(&mut self, symbols: Option<OwnSymbols>) {
        if self.tracks {
            self.symbols = symbols;
        }
    }

    fn pick_rule(
        &self,
        _: PlayerId,
        _: ObjectId,
        _: ObjectId,
        item: &CostAST,
        _: &dyn Fn() -> usize,
    ) -> PickRule {
        match &self.announced {
            Some((announced, id)) if announced == item => PickRule::Only(vec![*id]),
            _ => PickRule::Any,
        }
    }

    fn movers(&self, _: PlayerId, _: Layer) -> Option<Vec<ObjectId>> {
        self.movers.clone()
    }

    fn is_tapped(&self, object: ObjectId) -> bool {
        self.tapped.contains(&object)
    }

    fn counters_on(&self, object: ObjectId, kind: &str) -> i64 {
        self.counter(object.get(), kind)
    }

    fn with_status_changed(&self, _: PlayerId) -> Option<Fake> {
        let mut fake = self.clone();
        fake.tapped = self.battlefield.difference(&self.tapped).copied().collect();
        Some(fake)
    }

    fn defers_actions(&self) -> bool {
        self.deferred.is_some()
    }

    fn act_at_once(&mut self) {
        self.scratches.0.fetch_add(1, Ordering::Relaxed);
        self.deferred = None;
    }

    fn amount(
        &self,
        _player: PlayerId,
        _source: ObjectId,
        expr: &ValueExpressionAST,
    ) -> Option<i64> {
        match expr {
            ValueExpressionAST::Literal(n) => Some(*n),
            _ => None,
        }
    }

    fn eligible(
        &self,
        _player: PlayerId,
        source: ObjectId,
        action: &CostAction,
        selector: Option<&ObjectSelectorAST>,
    ) -> Vec<ObjectId> {
        self.evaluated.0.fetch_add(1, Ordering::Relaxed);
        let pick = |list: Vec<ObjectId>| -> Vec<ObjectId> {
            list.into_iter()
                .filter(|x| self.matches(source, selector, *x))
                .collect()
        };
        match action {
            CostAction::Tap | CostAction::Untap => {
                let want_tapped = *action == CostAction::Untap;
                let ok = |x: &ObjectId| {
                    self.battlefield.contains(x) && self.tapped.contains(x) == want_tapped
                };
                match selector {
                    None => [source].into_iter().filter(|x| ok(x)).collect(),
                    Some(_) => pick(self.battlefield.iter().copied().filter(|x| ok(x)).collect()),
                }
            }
            CostAction::ExileToGraveyard => pick(self.exile.clone()),
            CostAction::Detach => vec![], // This fixture has no attachments.
            CostAction::Sacrifice | CostAction::ReturnToHand | CostAction::PutCounters { .. } => {
                pick(self.battlefield.iter().copied().collect())
            }
            CostAction::Behold { .. } => {
                pick(self.hand.iter().chain(&self.battlefield).copied().collect())
            }
            CostAction::Discard { .. } | CostAction::Reveal => pick(self.hand.clone()),
            CostAction::PutInLibrary { zone, .. } => pick(self.zone_list(*zone)),
            CostAction::Exile { zone } => match selector {
                None if *zone == Zone::Graveyard => self.graveyard.clone(),
                None => Vec::new(),
                Some(_) => pick(self.zone_list(*zone)),
            },
            CostAction::RemoveCounters { kind, amount } => pick(
                self.battlefield
                    .iter()
                    .copied()
                    .filter(|x| u64::try_from(self.counter(x.get(), kind)).unwrap_or(0) >= *amount)
                    .collect(),
            ),
        }
    }

    fn mana_value(&self, object: ObjectId) -> u64 {
        self.mana_values.get(&object).copied().unwrap_or(0)
    }

    fn waterbend_tappers(&self, _player: PlayerId, _creatures: bool) -> Vec<ObjectId> {
        self.tappers
            .iter()
            .copied()
            .filter(|x| self.battlefield.contains(x) && !self.tapped.contains(x))
            .collect()
    }

    fn foods(&self, _player: PlayerId) -> Vec<ObjectId> {
        self.foods
            .iter()
            .copied()
            .filter(|x| self.battlefield.contains(x))
            .collect()
    }

    fn choose_random(
        &mut self,
        _player: PlayerId,
        _source: ObjectId,
        eligible: &[ObjectId],
        count: u64,
    ) -> Vec<ObjectId> {
        self.log.push("random".to_owned());
        if self.random_repeat {
            return eligible.iter().take(1).cycle().take(2).copied().collect();
        }
        let mut v = eligible.to_vec();
        self.prng.shuffle(&mut v);
        v.truncate(usize::try_from(count).unwrap_or(usize::MAX));
        v
    }

    fn resource(&self, _player: PlayerId, source: ObjectId, res: CostResource) -> i64 {
        match res {
            CostResource::Life => self.life.max(0),
            CostResource::Energy => self.energy,
            CostResource::Loyalty => self.counter(source.get(), "loyalty"),
        }
    }

    fn can_lose_life(&self, _player: PlayerId) -> bool {
        self.can_lose_life
    }

    fn apply(
        &mut self,
        _player: PlayerId,
        _source: ObjectId,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Result<ManaActivation, PayError> {
        if self.fail_apply || objects.iter().any(|id| self.refused.contains(id)) {
            return Err(PayError::Illegal("refused".to_owned()));
        }
        if let Some(actions) = &mut self.deferred {
            actions.push((action.clone(), objects.to_vec()));
            return Ok(ManaActivation::default());
        }
        let names: Vec<String> = objects.iter().map(|x| x.get().to_string()).collect();
        self.log.push(format!("{action:?} {}", names.join(",")));
        for x in objects {
            match action {
                CostAction::Tap => {
                    self.tapped.insert(*x);
                }
                CostAction::Untap => {
                    self.tapped.remove(x);
                }
                CostAction::Sacrifice => {
                    self.remove_from(Zone::Battlefield, *x);
                    self.graveyard.push(*x);
                }
                CostAction::Discard { .. } => {
                    self.remove_from(Zone::Hand, *x);
                    self.graveyard.push(*x);
                }
                CostAction::Exile { zone } => {
                    self.remove_from(*zone, *x);
                    self.exile.push(*x);
                }
                CostAction::RemoveCounters { kind, amount } => {
                    let n = self.counters.entry((*x, kind.clone())).or_insert(0);
                    *n -= i64::try_from(*amount).unwrap_or(i64::MAX);
                }
                CostAction::PutCounters { kind, amount } => {
                    let n = self.counters.entry((*x, kind.clone())).or_insert(0);
                    *n += i64::try_from(*amount).unwrap_or(0);
                }
                CostAction::PutInLibrary { zone, bottom } => {
                    self.remove_from(*zone, *x);
                    if *bottom {
                        self.library.push(*x);
                    } else {
                        self.library.insert(0, *x);
                    }
                }
                CostAction::ExileToGraveyard => {
                    self.remove_from(Zone::Exile, *x);
                    self.graveyard.push(*x);
                }
                CostAction::Detach => unreachable!("no attached objects"),
                CostAction::ReturnToHand => {
                    self.remove_from(Zone::Battlefield, *x);
                    self.hand.push(*x);
                }
                CostAction::Behold { exile } => {
                    let zone = if self.hand.contains(x) {
                        self.revealed.insert(*x);
                        Zone::Hand
                    } else {
                        Zone::Battlefield
                    };
                    if *exile {
                        self.remove_from(zone, *x);
                        self.exile.push(*x);
                    }
                }
                CostAction::Reveal => {
                    self.revealed.insert(*x);
                }
            }
        }
        Ok(ManaActivation::default())
    }

    fn adjust_resource(
        &mut self,
        _player: PlayerId,
        source: ObjectId,
        res: CostResource,
        delta: i64,
    ) -> Result<(), PayError> {
        let slot = match res {
            CostResource::Life => &mut self.life,
            CostResource::Energy => &mut self.energy,
            CostResource::Loyalty => self
                .counters
                .entry((source, "loyalty".to_owned()))
                .or_insert(0),
        };
        let next = slot.checked_add(delta).ok_or(PayError::Unpayable)?;
        if res != CostResource::Life && next < 0 {
            return Err(PayError::Unpayable);
        }
        *slot = next;
        Ok(())
    }
}

impl ActivateState for Fake {
    fn activation_facts(&self, _request: &CastRequest) -> ActivationFacts {
        self.facts.clone()
    }

    fn cost_basis(&self, _r: &CastRequest, _s: ObjectId, _p: &Proposal) -> CostBasis {
        self.basis.clone()
    }

    fn additional_cost_bases(
        &self,
        _r: &CastRequest,
        _s: ObjectId,
        _p: &Proposal,
    ) -> Vec<CostBasis> {
        Vec::new()
    }

    fn cost_stages(&self) -> &CostStages {
        &self.stages
    }

    fn reduction_order(&self, _r: &CastRequest, _s: ObjectId, _p: &Proposal) -> Vec<ReductionStep> {
        self.reductions.clone()
    }

    fn base_history(&self, _r: &CastRequest, _s: ObjectId, _p: &Proposal) -> SpellHistory {
        SpellHistory::default()
    }

    fn record_activation(&mut self, _request: &CastRequest, _stack_object: ObjectId) {
        self.recorded += 1;
        self.facts.uses_this_turn += 1;
        self.facts.uses_this_game += 1;
        if self.facts.is_loyalty {
            self.facts.loyalty_activated_this_turn = true;
        }
    }
}

/// Runs `activate` through a session with `answers`; the final state and outcome.
fn run(fake: &Fake, req: &CastRequest, answers: &[ChoiceResponse]) -> (Fake, ActivateOutcome) {
    let req = req.clone();
    let session = ChoiceSession::replay(
        fake.clone(),
        move |s: &mut Fake, ctx: &mut ChoiceContext<'_>| activate(s, ctx, &req),
        answers,
    )
    .expect("session");
    match session.status().clone() {
        Status::Done { state, output } => (state, output),
        Status::Pending(r) => panic!("unexpected pending request {r:?}"),
    }
}

fn go(fake: &Fake) -> (Fake, ActivateOutcome) {
    run(fake, &request(), &[])
}

fn auto_pay() -> ChoiceResponse {
    ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: Vec::new(),
        mana_abilities: Vec::new(),
    }
}

fn rolled(out: &ActivateOutcome) -> ActivateRolledBack {
    match out {
        ActivateOutcome::RolledBack(rb) => *rb,
        other => panic!("expected a rollback, got {other:?}"),
    }
}

/// Pays `node` on a fresh copy of `fake`.
fn pay(fake: &Fake, node: &CostAST) -> (Fake, Result<ManaActivation, PayError>) {
    let mut s = fake.clone();
    let r = pay_cost_node(&mut s, p(1), o(SOURCE), node);
    (s, r)
}

/// Asserts that `node` is unpayable on `fake` and leaves it byte-identical.
fn assert_unpayable(fake: &Fake, node: &CostAST) {
    let (s, r) = pay(fake, node);
    assert_eq!(r, Err(PayError::Unpayable), "{node:?}");
    assert_eq!(format!("{s:?}"), format!("{fake:?}"), "{node:?}");
}

/// A basis with mana cost `text` and the non-mana items `other`.
fn mana_basis(text: &str, other: Vec<CostAST>) -> CostBasis {
    CostBasis::from_mana_cost(Some(&mana(text)), None, &[], other).expect("basis")
}

// ---------------------------------------------------------------------------------------------
// check_activation (REQ-CAST-001; CR 602.2, 602.5, 602.1b, 606.3, 302.6)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001, CR 602.2: only the controller may activate.
#[test]
fn refusal_not_controller() {
    let f = ActivationFacts {
        controller: p(2),
        ..facts()
    };
    assert_eq!(
        check_activation(&request(), &f),
        Some(ActivationRefusal::NotController)
    );
    assert_eq!(check_activation(&request(), &facts()), None);
}

/// REQ-CAST-001, CR 602.5d-e, 307.5, 117.1a: activation timings inside and outside their windows.
#[test]
fn timings_in_and_out_of_window() {
    let main_own = timing(1, Phase::PrecombatMain, true);
    let main_own_busy = timing(1, Phase::PostcombatMain, false);
    let combat_own = timing(1, Phase::Combat, true);
    let main_opp = timing(2, Phase::PrecombatMain, true);
    let combat_opp = timing(2, Phase::Combat, false);
    use crate::events::Step;
    let step = |n, phase, step| TimingContext {
        step: Some(step),
        ..timing(n, phase, false)
    };
    let upkeep = step(1, Phase::Beginning, Step::Upkeep);
    let opponent = step(2, Phase::Beginning, Step::Upkeep);
    let start = step(1, Phase::Combat, Step::BeginningOfCombat);
    let attackers = step(1, Phase::Combat, Step::DeclareAttackers);
    let blockers = step(2, Phase::Combat, Step::DeclareBlockers);
    let end = step(2, Phase::Combat, Step::EndOfCombat);
    let cases = [
        (ActivationTiming::YourUpkeep, upkeep, true),
        (
            ActivationTiming::YourDraw,
            step(1, Phase::Beginning, Step::Draw),
            true,
        ),
        (
            ActivationTiming::YourDraw,
            step(2, Phase::Beginning, Step::Draw),
            false,
        ),
        (ActivationTiming::YourDraw, upkeep, false),
        (ActivationTiming::YourUpkeep, opponent, false),
        (ActivationTiming::OpponentUpkeep, opponent, true),
        (ActivationTiming::OpponentUpkeep, upkeep, false),
        (ActivationTiming::Upkeep, opponent, true),
        (ActivationTiming::Upkeep, main_own, false),
        (ActivationTiming::YourTurnBeforeAttackers, main_own, true),
        (ActivationTiming::YourTurnBeforeAttackers, start, true),
        (ActivationTiming::YourTurnBeforeAttackers, attackers, false),
        (ActivationTiming::YourTurnBeforeAttackers, main_opp, false),
        (
            ActivationTiming::YourTurnBeforeAttackers,
            main_own_busy,
            false,
        ),
        (ActivationTiming::DeclareAttackers, attackers, true),
        (ActivationTiming::DeclareAttackers, blockers, false),
        (ActivationTiming::DeclareBlockers, attackers, false),
        (ActivationTiming::DeclareBlockers, blockers, true),
        (ActivationTiming::EndOfCombat, end, true),
        (ActivationTiming::EndOfCombat, blockers, false),
        (ActivationTiming::Instant, main_own, true),
        (ActivationTiming::Instant, combat_opp, true),
        (ActivationTiming::Sorcery, main_own, true),
        (ActivationTiming::Sorcery, main_own_busy, false),
        (ActivationTiming::Sorcery, combat_own, false),
        (ActivationTiming::Sorcery, main_opp, false),
        (ActivationTiming::YourTurn, combat_own, true),
        (ActivationTiming::YourTurn, main_opp, false),
        (ActivationTiming::OpponentTurn, main_opp, true),
        (ActivationTiming::OpponentTurn, main_own, false),
        (ActivationTiming::CombatOnly, combat_opp, true),
        (ActivationTiming::CombatOnly, main_own, false),
    ];
    for (t, ctx, ok) in cases {
        let f = ActivationFacts {
            timing: Some(t),
            timing_context: ctx,
            ..facts()
        };
        let expected = if ok {
            None
        } else {
            Some(ActivationRefusal::Timing(t))
        };
        assert_eq!(check_activation(&request(), &f), expected, "{t:?} {ctx:?}");
    }
    // `None` is INSTANT.
    let f = ActivationFacts {
        timing: None,
        timing_context: combat_opp,
        ..facts()
    };
    assert_eq!(check_activation(&request(), &f), None);
}

/// REQ-CAST-001, CR 602.5b: per-turn and per-game limits, n-1 allowed, n refused.
#[test]
fn limits_boundaries() {
    let turn = |uses| ActivationFacts {
        limits: Some(ActivationLimit {
            group: None,
            per_turn: Some(2),
            per_game: None,
        }),
        uses_this_turn: uses,
        uses_this_game: 50,
        ..facts()
    };
    assert_eq!(check_activation(&request(), &turn(1)), None);
    assert_eq!(
        check_activation(&request(), &turn(2)),
        Some(ActivationRefusal::LimitPerTurn)
    );
    let game = |uses| ActivationFacts {
        limits: Some(ActivationLimit {
            group: None,
            per_turn: None,
            per_game: Some(3),
        }),
        uses_this_turn: 0,
        uses_this_game: uses,
        ..facts()
    };
    assert_eq!(check_activation(&request(), &game(2)), None);
    assert_eq!(
        check_activation(&request(), &game(3)),
        Some(ActivationRefusal::LimitPerGame)
    );
}

/// REQ-CAST-001, CR 602.1b: "activate only if".
#[test]
fn only_if() {
    let f = ActivationFacts {
        only_if_met: false,
        ..facts()
    };
    assert_eq!(
        check_activation(&request(), &f),
        Some(ActivationRefusal::OnlyIfNotMet)
    );
}

/// REQ-CAST-001, CR 606.3: loyalty abilities need sorcery timing and are once per permanent per
/// turn (any player's earlier loyalty activation refuses); the ability's own timing applies
/// too.
#[test]
fn loyalty_restrictions() {
    let loyal = |ctx, used, t| ActivationFacts {
        is_loyalty: true,
        loyalty_activated_this_turn: used,
        timing: t,
        timing_context: ctx,
        ..facts()
    };
    let ok_ctx = timing(1, Phase::PrecombatMain, true);
    assert_eq!(
        check_activation(&request(), &loyal(ok_ctx, false, None)),
        None
    );
    for bad in [
        timing(1, Phase::PrecombatMain, false),
        timing(1, Phase::Combat, true),
        timing(2, Phase::PrecombatMain, true),
    ] {
        assert_eq!(
            check_activation(&request(), &loyal(bad, false, None)),
            Some(ActivationRefusal::LoyaltyTiming)
        );
    }
    assert_eq!(
        check_activation(&request(), &loyal(ok_ctx, true, None)),
        Some(ActivationRefusal::LoyaltyAlreadyUsed)
    );
    // Both the ability's timing and the loyalty timing are required.
    assert_eq!(
        check_activation(
            &request(),
            &loyal(ok_ctx, false, Some(ActivationTiming::CombatOnly))
        ),
        Some(ActivationRefusal::Timing(ActivationTiming::CombatOnly))
    );
    let your_turn_busy = timing(1, Phase::PrecombatMain, false);
    assert_eq!(
        check_activation(
            &request(),
            &loyal(your_turn_busy, false, Some(ActivationTiming::YourTurn))
        ),
        Some(ActivationRefusal::LoyaltyTiming)
    );
}

/// REQ-CAST-001: the check order, first failing wins.
#[test]
fn check_order() {
    let mut f = ActivationFacts {
        controller: p(2),
        timing: Some(ActivationTiming::CombatOnly),
        limits: Some(ActivationLimit {
            group: None,
            per_turn: Some(1),
            per_game: Some(1),
        }),
        uses_this_turn: 1,
        uses_this_game: 1,
        permitted_activators: None,
        only_if_met: false,
        is_loyalty: true,
        loyalty_activated_this_turn: true,
        requires_tap_symbol: true,
        is_creature: true,
        has_haste: false,
        controlled_since_turn: 3,
        controller_turn: 3,
        timing_context: timing(2, Phase::Beginning, false),
    };
    let r = |f: &ActivationFacts| check_activation(&request(), f);
    assert_eq!(r(&f), Some(ActivationRefusal::NotController));
    f.controller = p(1);
    assert_eq!(
        r(&f),
        Some(ActivationRefusal::Timing(ActivationTiming::CombatOnly))
    );
    f.timing = None;
    assert_eq!(r(&f), Some(ActivationRefusal::LoyaltyTiming));
    f.timing_context = timing(1, Phase::PrecombatMain, true);
    assert_eq!(r(&f), Some(ActivationRefusal::LoyaltyAlreadyUsed));
    f.loyalty_activated_this_turn = false;
    assert_eq!(r(&f), Some(ActivationRefusal::LimitPerTurn));
    f.uses_this_turn = 0;
    assert_eq!(r(&f), Some(ActivationRefusal::LimitPerGame));
    f.uses_this_game = 0;
    assert_eq!(r(&f), Some(ActivationRefusal::OnlyIfNotMet));
    f.only_if_met = true;
    assert_eq!(r(&f), Some(ActivationRefusal::SummoningSick));
    f.has_haste = true;
    assert_eq!(r(&f), None);
}

/// REQ-CAST-001, CR 602.5a, 302.6, 702.10c: the summoning-sickness boundary table, using the
/// continuous-control tracking input.
#[test]
fn summoning_sickness_table() {
    for (since, turn, sick) in [(3, 4, false), (4, 4, true), (5, 4, true)] {
        for creature in [true, false] {
            for tap in [true, false] {
                for haste in [true, false] {
                    let f = ActivationFacts {
                        requires_tap_symbol: tap,
                        is_creature: creature,
                        has_haste: haste,
                        controlled_since_turn: since,
                        controller_turn: turn,
                        ..facts()
                    };
                    let expected = (sick && creature && tap && !haste)
                        .then_some(ActivationRefusal::SummoningSick);
                    assert_eq!(
                        check_activation(&request(), &f),
                        expected,
                        "since {since} turn {turn} creature {creature} tap {tap} haste {haste}"
                    );
                }
            }
        }
    }
}

/// REQ-CAST-001, CR 302.6 (property): the summoning-sickness check agrees with
/// `Permanent::controlled_continuously_since_start_of` for every (since, turn) pair, and
/// `check_activation` is pure (same answer twice, facts unchanged).
#[test]
fn property_sickness_agrees_with_continuous_control() {
    for since in 0..24u64 {
        let mut perms = Permanents::new();
        perms.enter(o(1), p(1), since).expect("enter");
        let perm = perms.get(o(1)).expect("permanent");
        for turn in 0..24u64 {
            let f = ActivationFacts {
                requires_tap_symbol: true,
                controlled_since_turn: since,
                controller_turn: turn,
                ..facts()
            };
            let before = f.clone();
            let first = check_activation(&request(), &f);
            assert_eq!(first, check_activation(&request(), &f));
            assert_eq!(f, before);
            assert_eq!(
                first.is_none(),
                perm.controlled_continuously_since_start_of(turn),
                "since {since} turn {turn}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// pay_cost_node: one payment and one failure test per node (REQ-DSL-007; CR 601.2h, 118.3)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-007: PAY_MANA never reaches a payer.
#[test]
fn node_pay_mana_is_illegal() {
    let fake = Fake::new();
    let (s, r) = pay(&fake, &CostAST::PayMana { mana: mana("{1}") });
    assert!(matches!(r, Err(PayError::Illegal(_))));
    assert_eq!(format!("{s:?}"), format!("{fake:?}"));
}

/// REQ-DSL-007, CR 118.3b, 119.4, 119.8: PAY_LIFE.
#[test]
fn node_pay_life() {
    let fake = Fake::new();
    let (s, r) = pay(&fake, &CostAST::PayLife { amount: lit(20) });
    assert_eq!(r, Ok(ManaActivation::default()));
    assert_eq!(s.life, 0);
    assert_unpayable(&fake, &CostAST::PayLife { amount: lit(21) });
    // 0 life is always payable, even when the player can't lose life.
    let mut locked_life = Fake::new();
    locked_life.can_lose_life = false;
    let (s, r) = pay(&locked_life, &CostAST::PayLife { amount: lit(0) });
    assert!(r.is_ok());
    assert_eq!(s.life, 20);
    assert_unpayable(&locked_life, &CostAST::PayLife { amount: lit(1) });
    // Negative and unevaluable amounts.
    assert_unpayable(&fake, &CostAST::PayLife { amount: lit(-1) });
    assert_unpayable(
        &fake,
        &CostAST::PayLife {
            amount: ValueExpressionAST::X,
        },
    );
}

/// REQ-DSL-007, CR 107.14: PAY_ENERGY.
#[test]
fn node_pay_energy() {
    let fake = Fake::new();
    let (s, r) = pay(&fake, &CostAST::PayEnergy { amount: lit(3) });
    assert!(r.is_ok());
    assert_eq!(s.energy, 0);
    let (s, r) = pay(&fake, &CostAST::PayEnergy { amount: lit(0) });
    assert!(r.is_ok());
    assert_eq!(s.energy, 3);
    assert_unpayable(&fake, &CostAST::PayEnergy { amount: lit(4) });
    assert_unpayable(&fake, &CostAST::PayEnergy { amount: lit(-2) });
}

/// REQ-DSL-007, CR 107.5, 701.26a: TAP_SOURCE.
#[test]
fn node_tap_source() {
    let fake = Fake::new();
    let (s, r) = pay(&fake, &CostAST::TapSource);
    assert!(r.is_ok());
    assert!(s.tapped.contains(&o(SOURCE)));
    // An already tapped permanent can't be tapped again.
    assert_unpayable(&s, &CostAST::TapSource);
}

/// REQ-DSL-007, CR 107.6, 701.26b: UNTAP_SOURCE.
#[test]
fn node_untap_source() {
    let fake = Fake::new();
    assert_unpayable(&fake, &CostAST::UntapSource);
    let mut tapped = Fake::new();
    tapped.tapped.insert(o(SOURCE));
    let (s, r) = pay(&tapped, &CostAST::UntapSource);
    assert!(r.is_ok());
    assert!(!s.tapped.contains(&o(SOURCE)));
}

/// REQ-DSL-007, CR 701.26a: TAP_OBJECTS picks the lowest eligible ids.
#[test]
fn node_tap_objects() {
    let fake = Fake::new();
    let node = |n| CostAST::TapObjects {
        selector: creature_sel(),
        count: lit(n),
    };
    let (s, r) = pay(&fake, &node(2));
    assert!(r.is_ok());
    assert_eq!(s.tapped, set(&[11, 12]));
    assert_unpayable(&fake, &node(3));
    let (s, r) = pay(&fake, &node(0));
    assert!(r.is_ok());
    assert!(s.tapped.is_empty());
}

/// REQ-DSL-007, CR 701.21a: SACRIFICE.
#[test]
fn node_sacrifice() {
    let fake = Fake::new();
    let node = |sel, n| CostAST::Sacrifice {
        selector: sel,
        count: lit(n),
    };
    let (s, r) = pay(&fake, &node(any_sel(), 2));
    assert!(r.is_ok());
    assert_eq!(s.battlefield, set(&[13, 14]));
    assert_eq!(s.graveyard, ids(&[30, 31, 32, 11, 12]));
    assert_unpayable(&fake, &node(any_sel(), 5));
    assert_unpayable(&fake, &node(none_sel(), 1));
}

/// REQ-DSL-007, CR 701.9a: DISCARD, chosen (lowest ids).
#[test]
fn node_discard() {
    let fake = Fake::new();
    let node = |n, random| CostAST::Discard {
        selector: any_sel(),
        count: lit(n),
        random,
    };
    let (s, r) = pay(&fake, &node(2, None));
    assert!(r.is_ok());
    assert_eq!(s.hand, ids(&[22]));
    let (s, r) = pay(&fake, &node(1, Some(false)));
    assert!(r.is_ok());
    assert_eq!(s.hand, ids(&[21, 22]));
    assert!(!s.log.contains(&"random".to_owned()));
    assert_unpayable(&fake, &node(4, None));
}

/// REQ-DSL-007, CR 701.9b, R3: a random discard draws from the state's PRNG through
/// `choose_random`; the same seed gives the same cards.
#[test]
fn node_discard_random_uses_prng() {
    let fake = Fake::new();
    let node = |n| CostAST::Discard {
        selector: any_sel(),
        count: lit(n),
        random: Some(true),
    };
    let (s, r) = pay(&fake, &node(2));
    assert!(r.is_ok());
    assert!(s.log.contains(&"random".to_owned()));
    assert_ne!(s.prng, fake.prng);
    assert_eq!(s.hand.len(), 1);
    let (again, _) = pay(&fake, &node(2));
    assert_eq!(again.hand, s.hand);
    assert_unpayable(&fake, &node(4));
    let (s, r) = pay(&fake, &node(0));
    assert!(r.is_ok());
    assert_eq!(s.hand.len(), 3);
}

/// REQ-DSL-007, R12: a random choice that repeats an object is refused (state unchanged).
#[test]
fn node_discard_random_rejects_bad_choice() {
    let mut fake = Fake::new();
    fake.random_repeat = true;
    let (s, r) = pay(
        &fake,
        &CostAST::Discard {
            selector: any_sel(),
            count: lit(2),
            random: Some(true),
        },
    );
    assert_eq!(r, Err(PayError::Unpayable));
    assert_eq!(s.hand, fake.hand);
    assert_eq!(s.prng, fake.prng);
}

/// REQ-DSL-007, CR 701.13a, 118.3, 734.1: EXILE_FROM_ZONE with a count and with a minimum total
/// mana value (exact boundary); a library exile is library-touching.
#[test]
fn node_exile_from_zone() {
    let fake = Fake::new();
    let by_count = |zone, n| CostAST::ExileFromZone {
        zone,
        selector: any_sel(),
        count: Some(lit(n)),
        min_total_mv: None,
    };
    let by_mv = |n| CostAST::ExileFromZone {
        zone: Zone::Graveyard,
        selector: any_sel(),
        count: None,
        min_total_mv: Some(lit(n)),
    };
    let (s, r) = pay(&fake, &by_count(Zone::Graveyard, 2));
    assert_eq!(r, Ok(ManaActivation::default()));
    assert_eq!(s.exile, ids(&[30, 31]));
    assert_unpayable(&fake, &by_count(Zone::Graveyard, 4));
    // Library: library-touching (CR 734.1).
    let (s, r) = pay(&fake, &by_count(Zone::Library, 1));
    assert_eq!(
        r,
        Ok(ManaActivation {
            library_touching: true
        })
    );
    assert_eq!(s.library, ids(&[41]));
    // minTotalMV: 1 + 2 reaches 3 exactly.
    let (s, r) = pay(&fake, &by_mv(3));
    assert!(r.is_ok());
    assert_eq!(s.exile, ids(&[30, 31]));
    let (s, r) = pay(&fake, &by_mv(6));
    assert!(r.is_ok());
    assert_eq!(s.exile, ids(&[30, 31, 32]));
    let (s, r) = pay(&fake, &by_mv(0));
    assert!(r.is_ok());
    assert!(s.exile.is_empty());
    assert_unpayable(&fake, &by_mv(7));
    assert_unpayable(&fake, &by_mv(-1));
    // Neither of count and minTotalMV: unpayable.
    assert_unpayable(
        &fake,
        &CostAST::ExileFromZone {
            zone: Zone::Graveyard,
            selector: any_sel(),
            count: None,
            min_total_mv: None,
        },
    );
}

/// REQ-DSL-007, CR 122.1, 118.3: REMOVE_COUNTERS from one object.
#[test]
fn node_remove_counters() {
    let fake = Fake::new();
    let node = |n| CostAST::RemoveCounters {
        from: any_sel(),
        kind: "charge".to_owned(),
        amount: lit(n),
    };
    let (s, r) = pay(&fake, &node(2));
    assert!(r.is_ok());
    assert_eq!(s.counter(12, "charge"), 0);
    assert_unpayable(&fake, &node(3));
    let (s, r) = pay(&fake, &node(0));
    assert!(r.is_ok());
    assert_eq!(s.counter(12, "charge"), 2);
}

/// REQ-DSL-007, CR 122.1: PUT_COUNTERS on one object.
#[test]
fn node_put_counters() {
    let fake = Fake::new();
    let node = |sel, n| CostAST::PutCounters {
        on: sel,
        kind: "charge".to_owned(),
        amount: lit(n),
    };
    let (s, r) = pay(&fake, &node(self_sel(), 1));
    assert!(r.is_ok());
    assert_eq!(s.counter(SOURCE, "charge"), 1);
    let (s, r) = pay(&fake, &node(self_sel(), 0));
    assert!(r.is_ok());
    assert_eq!(s.counter(SOURCE, "charge"), 0);
    let nobody = ObjectSelectorAST::Ref(ReferenceAST::Owner);
    assert_unpayable(&fake, &node(nobody, 1));
    // CR 122.1. On the CONTROLLER they are counters of the player who pays.
    let (s, r) = pay(
        &fake,
        &node(ObjectSelectorAST::Ref(ReferenceAST::Controller), 1),
    );
    assert!(r.is_ok());
    assert_eq!(s.counter(SOURCE, "charge"), 0);
    assert_unpayable(&fake, &node(self_sel(), -1));
}

/// REQ-DSL-007, CR 400.3: RETURN_TO_HAND.
#[test]
fn node_return_to_hand() {
    let fake = Fake::new();
    let (s, r) = pay(
        &fake,
        &CostAST::ReturnToHand {
            selector: creature_sel(),
        },
    );
    assert!(r.is_ok());
    assert_eq!(s.hand, ids(&[20, 21, 22, 11]));
    assert_unpayable(
        &fake,
        &CostAST::ReturnToHand {
            selector: none_sel(),
        },
    );
}

/// REQ-DSL-007, CR 701.20a-b: REVEAL keeps the card where it is.
#[test]
fn node_reveal() {
    let fake = Fake::new();
    let (s, r) = pay(
        &fake,
        &CostAST::Reveal {
            selector: any_sel(),
        },
    );
    assert!(r.is_ok());
    assert_eq!(s.revealed, set(&[20]));
    assert_eq!(s.hand, fake.hand);
    let mut empty = Fake::new();
    empty.hand.clear();
    assert_unpayable(
        &empty,
        &CostAST::Reveal {
            selector: any_sel(),
        },
    );
}

/// REQ-DSL-007, CR 701.59a-b: COLLECT_EVIDENCE (n == 0, exact boundary, too few).
#[test]
fn node_collect_evidence() {
    let fake = Fake::new();
    let node = |n| CostAST::CollectEvidence { n: lit(n) };
    let (s, r) = pay(&fake, &node(0));
    assert!(r.is_ok());
    assert!(s.exile.is_empty());
    let (s, r) = pay(&fake, &node(3));
    assert!(r.is_ok());
    assert_eq!(s.exile, ids(&[30, 31]));
    let (s, r) = pay(&fake, &node(4));
    assert!(r.is_ok());
    assert_eq!(s.exile, ids(&[30, 31, 32]));
    assert_unpayable(&fake, &node(7));
}

/// REQ-DSL-007, CR 701.61a: FORAGE: three graveyard cards, else a Food, else unpayable.
#[test]
fn node_forage() {
    let fake = Fake::new();
    let (s, r) = pay(&fake, &CostAST::Forage);
    assert!(r.is_ok());
    assert_eq!(s.exile, ids(&[30, 31, 32]));
    assert!(s.battlefield.contains(&o(14)));
    let mut short = Fake::new();
    short.graveyard.pop();
    let (s, r) = pay(&short, &CostAST::Forage);
    assert!(r.is_ok());
    assert!(!s.battlefield.contains(&o(14)));
    assert!(s.exile.is_empty());
    let mut neither = short.clone();
    neither.foods.clear();
    assert_unpayable(&neither, &CostAST::Forage);
}

/// REQ-DSL-007, CR 701.67a-b: WATERBEND pays from the pool first, then taps artifacts and
/// creatures for generic mana only.
#[test]
fn node_waterbend() {
    let mut fake = Fake::new();
    fake.pool.add(ManaUnit::new(ManaType::Colorless, o(60)));
    let (s, r) = pay(
        &fake,
        &CostAST::Waterbend {
            mana: mana("{2}"),
            creatures_only: false,
        },
    );
    assert!(r.is_ok());
    assert!(s.pool.is_empty());
    assert_eq!(s.tapped, set(&[11]));
    // The pool alone: nothing is tapped.
    let (s, r) = pay(
        &fake,
        &CostAST::Waterbend {
            mana: mana("{1}"),
            creatures_only: false,
        },
    );
    assert!(r.is_ok());
    assert!(s.pool.is_empty());
    assert!(s.tapped.is_empty());
    // Colored mana is never paid by tapping.
    let empty = Fake::new();
    assert_unpayable(
        &empty,
        &CostAST::Waterbend {
            mana: mana("{1}{U}"),
            creatures_only: false,
        },
    );
    let mut blue = Fake::new();
    blue.pool.add(ManaUnit::new(ManaType::Blue, o(61)));
    let (s, r) = pay(
        &blue,
        &CostAST::Waterbend {
            mana: mana("{2}{U}"),
            creatures_only: false,
        },
    );
    assert!(r.is_ok());
    assert!(s.pool.is_empty());
    assert_eq!(s.tapped, set(&[11, 12]));
    // Too few tappers.
    assert_unpayable(
        &empty,
        &CostAST::Waterbend {
            mana: mana("{4}"),
            creatures_only: false,
        },
    );
    // A variable cost can't be converted.
    assert_unpayable(
        &empty,
        &CostAST::Waterbend {
            mana: mana("{X}"),
            creatures_only: false,
        },
    );
}

/// REQ-DSL-007, CR 606.4, 606.6: LOYALTY +d, -d with exactly d counters, -d with d-1.
#[test]
fn node_loyalty() {
    let fake = Fake::new();
    let node = |d| CostAST::Loyalty { delta: lit(d) };
    let (s, r) = pay(&fake, &node(2));
    assert!(r.is_ok());
    assert_eq!(s.loyalty(), 5);
    let (s, r) = pay(&fake, &node(-3));
    assert!(r.is_ok());
    assert_eq!(s.loyalty(), 0);
    let (s, r) = pay(&fake, &node(0));
    assert!(r.is_ok());
    assert_eq!(s.loyalty(), 3);
    assert_unpayable(&fake, &node(-4));
    assert_unpayable(&fake, &node(i64::MIN));
    assert_unpayable(
        &fake,
        &CostAST::Loyalty {
            delta: ValueExpressionAST::X,
        },
    );
}

/// REQ-DSL-007, CR 601.2h, 118.3: COMPOSITE is all or nothing.
#[test]
fn node_composite_atomic() {
    let fake = Fake::new();
    let ok = CostAST::Composite {
        costs: vec![CostAST::TapSource, CostAST::PayLife { amount: lit(2) }],
    };
    let (s, r) = pay(&fake, &ok);
    assert!(r.is_ok());
    assert!(s.tapped.contains(&o(SOURCE)));
    assert_eq!(s.life, 18);
    // The second part fails: the first part is undone.
    assert_unpayable(
        &fake,
        &CostAST::Composite {
            costs: vec![
                CostAST::TapSource,
                CostAST::Sacrifice {
                    selector: none_sel(),
                    count: lit(1),
                },
            ],
        },
    );
}

/// REQ-DSL-007, CR 601.2h: {T} and sacrifice self are payable in either listed order, and the
/// tap comes first in both.
#[test]
fn node_composite_order() {
    for costs in [
        vec![CostAST::TapSource, sacrifice(self_sel(), 1)],
        vec![sacrifice(self_sel(), 1), CostAST::TapSource],
    ] {
        let (s, r) = pay(&Fake::new(), &CostAST::Composite { costs });
        assert!(r.is_ok());
        assert!(!s.battlefield.contains(&o(SOURCE)));
        assert_eq!(s.log, ["Tap 11", "Sacrifice 11"]);
    }
}

fn sacrifice(selector: ObjectSelectorAST, n: i64) -> CostAST {
    CostAST::Sacrifice {
        selector,
        count: lit(n),
    }
}

fn composite(costs: Vec<CostAST>) -> CostAST {
    CostAST::Composite { costs }
}

fn status_sel(predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: None,
        count: None,
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// The source is the only permanent (a creature and a Food); the graveyard is empty.
fn alone() -> Fake {
    let mut fake = Fake::new();
    fake.battlefield = set(&[SOURCE]);
    fake.foods = set(&[SOURCE]);
    fake.graveyard.clear();
    fake.mana_values.insert(o(SOURCE), 2);
    fake
}

/// REQ-DSL-007, REQ-CAST-001, CR 601.2h, 107.5, 107.6: every pick that moves permanents can take
/// the source while its own {T} or {Q} is unpaid, which is then paid immediately before; at top
/// level of a COMPOSITE, nested, and with the symbol first.
#[test]
fn own_symbol_is_paid_before_the_source_moves() {
    let exile = |count, min_total_mv| CostAST::ExileFromZone {
        zone: Zone::Battlefield,
        selector: any_sel(),
        count,
        min_total_mv,
    };
    let exiled = "Exile { zone: Battlefield } 11";
    for (node, moved) in [
        (sacrifice(any_sel(), 1), "Sacrifice 11"),
        (
            CostAST::ReturnToHand {
                selector: any_sel(),
            },
            "ReturnToHand 11",
        ),
        (exile(Some(lit(1)), None), exiled),
        (exile(None, Some(lit(2))), exiled),
        (CostAST::Forage, "Sacrifice 11"),
    ] {
        for (symbol, name, tapped) in [
            (CostAST::TapSource, "Tap 11", false),
            (CostAST::UntapSource, "Untap 11", true),
        ] {
            let mut fake = alone();
            if tapped {
                fake.tapped = set(&[SOURCE]);
            }
            for cost in [
                composite(vec![node.clone(), symbol.clone()]),
                composite(vec![symbol.clone(), node.clone()]),
                composite(vec![
                    composite(vec![node.clone()]),
                    composite(vec![composite(vec![symbol.clone()])]),
                ]),
            ] {
                let (s, r) = pay(&fake, &cost);
                assert!(r.is_ok(), "{cost:?}");
                assert_eq!(s.log, [name, moved], "{cost:?}");
                // A source that can't pay its symbol pays nothing.
                let mut other = fake.clone();
                other.tapped = if tapped { set(&[]) } else { set(&[SOURCE]) };
                assert_unpayable(&other, &cost);
            }
        }
    }
}

/// REQ-DSL-007, CR 601.2h: the source comes last while its symbol is unpaid, and also once it is
/// paid (#448). A minimum total mana value and a Food are taken in the same order.
#[test]
fn own_symbol_puts_the_source_last() {
    let mut fake = Fake::new();
    fake.foods = set(&[SOURCE, 14]);
    fake.graveyard.clear();
    fake.mana_values.extend([(o(SOURCE), 1), (o(12), 1)]);
    let min_mv = |n| CostAST::ExileFromZone {
        zone: Zone::Battlefield,
        selector: creature_sel(),
        count: None,
        min_total_mv: Some(lit(n)),
    };
    let tap = || CostAST::TapSource;
    for (costs, log) in [
        (
            vec![sacrifice(creature_sel(), 1), tap()],
            vec!["Sacrifice 12", "Tap 11"],
        ),
        (
            vec![tap(), sacrifice(creature_sel(), 1)],
            vec!["Tap 11", "Sacrifice 12"],
        ),
        (
            vec![sacrifice(creature_sel(), 2), tap()],
            vec!["Tap 11", "Sacrifice 12,11"],
        ),
        (
            vec![min_mv(1), tap()],
            vec!["Exile { zone: Battlefield } 12", "Tap 11"],
        ),
        (
            vec![min_mv(2), tap()],
            vec!["Tap 11", "Exile { zone: Battlefield } 12,11"],
        ),
        (vec![CostAST::Forage, tap()], vec!["Sacrifice 14", "Tap 11"]),
        // Two picks that both want the source: the second gets it.
        (
            vec![
                sacrifice(creature_sel(), 1),
                sacrifice(creature_sel(), 1),
                tap(),
            ],
            vec!["Sacrifice 12", "Tap 11", "Sacrifice 11"],
        ),
    ] {
        let (s, r) = pay(&fake, &composite(costs.clone()));
        assert!(r.is_ok(), "{costs:?}");
        assert_eq!(s.log, log, "{costs:?}");
    }
    assert_unpayable(&fake, &composite(vec![sacrifice(creature_sel(), 3), tap()]));
    // Nothing moves for a total of 0.
    let (s, r) = pay(&fake, &composite(vec![min_mv(0), tap()]));
    assert!(r.is_ok());
    assert_eq!(s.log, ["Tap 11"]);
}

/// REQ-DSL-007, CR 701.26a, 701.67a: a pick that taps never uses up the source while it can pay
/// its own symbol. If the source has to be tapped before its {Q} can be paid, it may be picked.
#[test]
fn own_symbol_keeps_the_source_from_tap_picks() {
    let tap_one = || CostAST::TapObjects {
        selector: creature_sel(),
        count: lit(1),
    };
    let bend = || CostAST::Waterbend {
        mana: mana("{1}"),
        creatures_only: false,
    };
    let mut fake = alone();
    for pick in [tap_one(), bend()] {
        assert_unpayable(&fake, &composite(vec![pick.clone(), CostAST::TapSource]));
        let (s, r) = pay(&fake, &composite(vec![pick, CostAST::UntapSource]));
        assert!(r.is_ok());
        assert_eq!(s.log, ["Tap 11", "Untap 11"]);
    }
    // The next symbol decides, not a later one that could be paid now.
    let costs = vec![tap_one(), CostAST::UntapSource, CostAST::TapSource];
    let (s, r) = pay(&fake, &composite(costs));
    assert!(r.is_ok());
    assert_eq!(s.log, ["Tap 11", "Untap 11", "Tap 11"]);
    fake.battlefield.insert(o(12));
    for pick in [tap_one(), bend()] {
        let (s, r) = pay(&fake, &composite(vec![pick, CostAST::TapSource]));
        assert!(r.is_ok());
        assert_eq!(s.log, ["Tap 12", "Tap 11"]);
    }
    // One other creature is enough for both picks if the source is sacrificed (#448).
    let all = || vec![sacrifice(creature_sel(), 1), tap_one(), CostAST::TapSource];
    let (s, r) = pay(&fake, &composite(all()));
    assert!(r.is_ok());
    assert_eq!(s.log, ["Tap 11", "Sacrifice 11", "Tap 12"]);
    fake.battlefield.remove(&o(12));
    assert_unpayable(&fake, &composite(all()));
}

/// REQ-DSL-007, CR 601.2h, 107.5, 107.6: the source fits the pick as it is once its symbols are
/// paid; all of them are paid, each listed one once.
#[test]
fn own_symbols_are_paid_once_and_decide_what_fits() {
    let tap = || CostAST::TapSource;
    let untap = || CostAST::UntapSource;
    let fake = alone();
    let mut tapped = alone();
    tapped.tapped = set(&[SOURCE]);
    let untapped_only = || sacrifice(status_sel(PredicateAST::Untapped), 1);
    let tapped_only = || sacrifice(status_sel(PredicateAST::Tapped), 1);
    for (fake, costs, symbols) in [
        (&fake, vec![tapped_only(), tap()], vec!["Tap 11"]),
        (
            &fake,
            vec![untapped_only(), tap(), untap()],
            vec!["Tap 11", "Untap 11"],
        ),
        (
            &tapped,
            vec![tapped_only(), untap(), tap()],
            vec!["Untap 11", "Tap 11"],
        ),
        (&tapped, vec![untapped_only(), untap()], vec!["Untap 11"]),
        (
            &fake,
            vec![tap(), untapped_only(), untap()],
            vec!["Tap 11", "Untap 11"],
        ),
    ] {
        let (s, r) = pay(fake, &composite(costs.clone()));
        assert!(r.is_ok(), "{costs:?}");
        let mut log = symbols;
        log.push("Sacrifice 11");
        assert_eq!(s.log, log, "{costs:?}");
    }
    for (fake, costs) in [
        (&fake, vec![untapped_only(), tap()]),
        (&tapped, vec![tapped_only(), untap()]),
        (&fake, vec![sacrifice(any_sel(), 1), tap(), tap()]),
        (&fake, vec![tap(), sacrifice(any_sel(), 1), tap()]),
        (&fake, vec![sacrifice(any_sel(), 1), untap(), tap()]),
    ] {
        assert_unpayable(fake, &composite(costs));
    }
}

/// The first `n` of {T}, {Q}, {T}, {Q}, ...
fn symbols(n: usize) -> Vec<CostAST> {
    let both = [CostAST::TapSource, CostAST::UntapSource];
    both.into_iter().cycle().take(n).collect()
}

/// REQ-DSL-007, REQ-CAST-001, CR 601.2h: a cost with up to `MAX_EARLY_SYMBOLS` symbols has them
/// paid early for a source that moves. With more, each is paid when its item comes: the source is
/// left out of a moving pick while its next symbol can be paid, and nothing is tried on a scratch
/// copy.
#[test]
fn own_symbols_are_paid_early_up_to_a_limit() {
    for n in 1..=MAX_EARLY_SYMBOLS + 2 {
        let within = n <= MAX_EARLY_SYMBOLS;
        let sequence: Vec<_> = ["Tap 11", "Untap 11"].into_iter().cycle().take(n).collect();
        let cost = |first: CostAST| composite([vec![first], symbols(n)].concat());
        // The source alone.
        let mut fake = alone();
        fake.movers = Some(vec![]);
        let (s, r) = pay(&fake, &cost(sacrifice(any_sel(), 1)));
        assert_eq!(r.is_ok(), within, "{n}");
        if within {
            assert_eq!(s.log, [&sequence[..], &["Sacrifice 11"]].concat());
        }
        // The symbols first: then the source can move in any case.
        let (s, r) = pay(
            &fake,
            &composite([symbols(n), vec![sacrifice(any_sel(), 1)]].concat()),
        );
        assert!(r.is_ok(), "{n}");
        assert_eq!(s.log.last().expect("paid"), "Sacrifice 11");
        assert_eq!(
            fake.scratches.0.load(Ordering::Relaxed),
            usize::from(within),
            "{n}"
        );
        // Another object: the source pays its symbols where they are listed.
        let mut fake = alone();
        fake.battlefield.insert(o(12));
        let (s, r) = pay(&fake, &cost(sacrifice(any_sel(), 1)));
        assert!(r.is_ok(), "{n}");
        assert_eq!(s.log, [&["Sacrifice 12"], &sequence[..]].concat());
        // A pick that taps leaves the source out on both sides of the limit.
        let tap_one = CostAST::TapObjects {
            selector: any_sel(),
            count: lit(1),
        };
        let (s, r) = pay(&fake, &cost(tap_one));
        assert!(r.is_ok(), "{n}");
        assert_eq!(s.log, [&["Tap 12"], &sequence[..]].concat());
        // The list for the question.
        fake.symbols = Some(OwnSymbols::of(o(SOURCE), &symbols(n)));
        let list = |fake: &Fake| {
            let action = CostAction::Sacrifice;
            cost_candidates(fake, p(1), o(SOURCE), &action, &any_sel())
        };
        let both = ids(&[12, SOURCE]);
        assert_eq!(list(&fake), both[..if within { 2 } else { 1 }], "{n}");
        // While its next symbol can't be paid the source is no candidate, or an ordinary one.
        fake.tapped = set(&[SOURCE]);
        let listed = if within {
            ids(&[12])
        } else {
            ids(&[SOURCE, 12])
        };
        assert_eq!(list(&fake), listed, "{n}");
        // Moving it pays nothing early above the limit.
        let own = fake.symbols.as_mut().expect("tracked");
        let early = own.pay_early(&CostAction::Sacrifice, &ids(&[SOURCE]));
        assert_eq!(early.len(), if within { n } else { 0 });
        assert_eq!(own.is_due(), !within);
    }
}

/// REQ-DSL-007, REQ-CAST-001, CR 601.2h: the number that counts is that of the whole cost, not of
/// the symbols still unpaid or of the item being paid.
#[test]
fn own_symbols_are_counted_over_the_whole_cost() {
    let mut fake = alone();
    fake.tracks = true;
    fake.symbols = Some(OwnSymbols::of(o(SOURCE), &symbols(MAX_EARLY_SYMBOLS + 1)));
    let mut s = fake.clone();
    for symbol in symbols(MAX_EARLY_SYMBOLS) {
        s = pay(&s, &symbol).0;
    }
    assert!(s.symbols.as_ref().expect("tracked").is_due());
    assert_unpayable(&s, &sacrifice(any_sel(), 1));
    let (s, r) = pay(&s, &CostAST::TapSource);
    assert!(r.is_ok());
    assert!(pay(&s, &sacrifice(any_sel(), 1)).1.is_ok());
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: a pick that finds enough other objects doesn't try the
/// source on a scratch copy; the question for the payer does, since the payer may prefer it.
#[test]
fn own_symbols_are_tried_only_if_the_source_is_needed() {
    let min_mv = |n| CostAST::ExileFromZone {
        zone: Zone::Battlefield,
        selector: any_sel(),
        count: None,
        min_total_mv: Some(lit(n)),
    };
    for (node, scratches, moved) in [
        (sacrifice(any_sel(), 2), 0, "Sacrifice 12,13"),
        (sacrifice(any_sel(), 3), 1, "Sacrifice 12,13,11"),
        (min_mv(2), 0, "Exile { zone: Battlefield } 12,13"),
        (min_mv(3), 1, "Exile { zone: Battlefield } 12,13,11"),
        (CostAST::Forage, 0, "Sacrifice 13"),
    ] {
        let mut fake = alone();
        fake.battlefield = set(&[SOURCE, 12, 13]);
        fake.foods = set(&[SOURCE, 13]);
        fake.mana_values.extend([(o(12), 1), (o(13), 1)]);
        let (s, r) = pay(&fake, &composite(vec![node.clone(), CostAST::TapSource]));
        assert!(r.is_ok(), "{node:?}");
        assert!(s.log.contains(&moved.to_owned()), "{node:?} {:?}", s.log);
        let count = || fake.scratches.0.load(Ordering::Relaxed);
        assert_eq!(count(), scratches, "{node:?}");
    }
    let mut fake = Fake::new();
    fake.symbols = Some(OwnSymbols::of(o(SOURCE), &[CostAST::TapSource]));
    let action = CostAction::Sacrifice;
    let list = cost_candidates(&fake, p(1), o(SOURCE), &action, &creature_sel());
    assert_eq!(list, ids(&[12, SOURCE]));
    assert_eq!(fake.scratches.0.load(Ordering::Relaxed), 1);
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: a source that its paid symbols left as it was comes last
/// in picks that would use it up, so that a later part of the cost still finds it.
#[test]
fn own_symbols_paid_in_full_leave_the_source_last() {
    let list = |paid: usize, tapped: bool, action| {
        let mut fake = Fake::new();
        fake.tracks = true;
        fake.symbols = Some(OwnSymbols::of(o(SOURCE), &symbols(paid)));
        for symbol in symbols(paid) {
            fake = pay(&fake, &symbol).0;
        }
        assert_eq!(fake.tapped.contains(&o(SOURCE)), tapped);
        cost_candidates(&fake, p(1), o(SOURCE), &action, &creature_sel())
    };
    let exile = |zone| CostAction::Exile { zone };
    let moves = [
        CostAction::Sacrifice,
        CostAction::ReturnToHand,
        exile(Zone::Battlefield),
    ];
    for action in moves {
        assert_eq!(list(2, false, action.clone()), ids(&[12, SOURCE]));
        assert_eq!(list(6, false, action.clone()), ids(&[12, SOURCE]));
        // Also if they left it tapped (#448). Above the limit it keeps its place.
        assert_eq!(list(1, true, action.clone()), ids(&[12, SOURCE]));
        assert_eq!(list(3, true, action.clone()), ids(&[12, SOURCE]));
        assert_eq!(list(5, true, action), ids(&[SOURCE, 12]));
    }
    assert_eq!(list(2, false, CostAction::Tap), ids(&[12, SOURCE]));
    let put = CostAction::PutCounters {
        kind: "test".to_owned(),
        amount: 1,
    };
    assert_eq!(list(2, false, put), ids(&[SOURCE, 12]));
    // Early payments count like listed ones, also if a replacement keeps the source in play.
    for (n, listed) in [(1, 0), (2, 0), (1, 1)] {
        let mut fake = Fake::new();
        fake.tracks = true;
        fake.symbols = Some(OwnSymbols::of(o(SOURCE), &symbols(n)));
        for symbol in symbols(listed) {
            fake = pay(&fake, &symbol).0;
        }
        let own = fake.symbols.as_mut().expect("tracked");
        let early = own.pay_early(&CostAction::Sacrifice, &ids(&[SOURCE]));
        assert_eq!(early.len(), n - listed);
        let action = CostAction::Sacrifice;
        let list = cost_candidates(&fake, p(1), o(SOURCE), &action, &creature_sel());
        assert_eq!(list, ids(&[12, SOURCE]), "{n} {listed}");
    }
}

/// REQ-CAST-001, CR 118.3: what was picked together with the source must still fit once the
/// source's symbol is paid; otherwise nothing is paid.
#[test]
fn own_symbol_paid_early_is_followed_by_a_check() {
    let mut fake = Fake::new();
    let cost = composite(vec![sacrifice(creature_sel(), 2), CostAST::TapSource]);
    assert!(pay(&fake, &cost).1.is_ok());
    fake.shy = Some(o(12));
    assert_unpayable(&fake, &cost);
}

/// REQ-DSL-007, CR 601.2h: a random discard and a library exile keep their place after the first
/// group when the symbol is in the late group.
#[test]
fn own_symbol_of_the_late_group_is_paid_early() {
    let late = composite(vec![
        CostAST::ExileFromZone {
            zone: Zone::Library,
            selector: any_sel(),
            count: Some(lit(1)),
            min_total_mv: None,
        },
        CostAST::TapSource,
    ]);
    let (s, r) = pay(
        &Fake::new(),
        &composite(vec![late, sacrifice(self_sel(), 1)]),
    );
    assert!(r.expect("paid").library_touching);
    assert_eq!(
        s.log,
        ["Tap 11", "Sacrifice 11", "Exile { zone: Library } 40"]
    );
}

/// REQ-DSL-007, CR 601.2h: a host that tracks the symbols of a whole cost gets them paid across
/// items: an early {T} is skipped once when its item comes, and an unpayable item changes nothing.
#[test]
fn own_symbols_of_a_tracking_host_span_items() {
    let mut fake = alone();
    fake.tracks = true;
    let costs = [
        composite(vec![sacrifice(self_sel(), 1)]),
        CostAST::TapSource,
    ];
    fake.symbols = Some(OwnSymbols::of(o(SOURCE), &costs));
    let (s, r) = pay(&fake, &costs[0]);
    assert!(r.is_ok());
    assert_eq!(s.log, ["Tap 11", "Sacrifice 11"]);
    assert!(
        !s.symbols.as_ref().expect("tracked").is_due(),
        "paid early is paid"
    );
    let (s, r) = pay(&s, &costs[1]);
    assert!(r.is_ok());
    assert_eq!(s.log.len(), 2, "not paid twice");
    assert_eq!(pay(&s, &costs[1]).1, Err(PayError::Unpayable));
    // The listed symbol first: the source is no longer kept back.
    let (s, r) = pay(&fake, &costs[1]);
    assert!(r.is_ok() && !s.symbols.as_ref().expect("tracked").is_due());
    assert!(pay(&s, &costs[0]).1.is_ok());
    assert_unpayable(
        &fake,
        &composite(vec![sacrifice(self_sel(), 1), sacrifice(any_sel(), 1)]),
    );
}

/// REQ-DSL-007, CR 701.67a: what the host tracks for the source counts for an item paid by the
/// ability itself, unless that item has symbols of its own.
#[test]
fn own_symbols_of_another_payer() {
    let mut fake = alone();
    fake.tracks = true;
    fake.symbols = Some(OwnSymbols::of(o(SOURCE), &[CostAST::TapSource]));
    let bend = CostAST::Waterbend {
        mana: mana("{1}"),
        creatures_only: false,
    };
    let by = |fake: &Fake, payer, node: &CostAST| {
        let mut s = fake.clone();
        let r = pay_cost_node(&mut s, p(1), o(payer), node);
        (s, r)
    };
    assert_eq!(by(&fake, STACK, &bend).1, Err(PayError::Unpayable));
    fake.battlefield.insert(o(12));
    let own = composite(vec![sacrifice(self_sel(), 1), CostAST::TapSource]);
    let (s, r) = by(&fake, 12, &own);
    assert!(r.is_ok());
    assert_eq!(s.log, ["Tap 12", "Sacrifice 12"]);
    assert_eq!(s.symbols, fake.symbols, "those of the source are kept");
}

/// REQ-DSL-007, CR 118.11: a host that records the actions gets the symbol before the move, and a
/// source is judged as it will be, although nothing has happened yet.
#[test]
fn own_symbol_is_recorded_before_the_move() {
    let mut fake = alone();
    fake.deferred = Some(Vec::new());
    let of = |predicate| sacrifice(status_sel(predicate), 1);
    let (s, r) = pay(
        &fake,
        &composite(vec![of(PredicateAST::Tapped), CostAST::TapSource]),
    );
    assert!(r.is_ok());
    assert_eq!(
        s.deferred.expect("recorded"),
        [
            (CostAction::Tap, ids(&[SOURCE])),
            (CostAction::Sacrifice, ids(&[SOURCE]))
        ]
    );
    let stays = composite(vec![of(PredicateAST::Untapped), CostAST::TapSource]);
    assert_unpayable(&fake, &stays);
}

/// REQ-DSL-007, REQ-CAST-001, CR 601.2h: a COMPOSITE paid with choices outside an activation
/// tracks its symbols while it is paid, and leaves nothing behind.
#[test]
fn own_symbols_of_a_composite_paid_with_choices() {
    let mut fake = alone();
    fake.tracks = true;
    let pay = |costs: Vec<CostAST>| {
        let mut s = fake.clone();
        let ctx = &mut ChoiceContext::auto_default();
        let r = pay_composite_with_choices(&mut s, ctx, p(1), o(STACK), o(SOURCE), &costs);
        (s, r.expect("no question"))
    };
    let (s, r) = pay(vec![sacrifice(self_sel(), 1), CostAST::TapSource]);
    assert!(r.is_ok());
    assert_eq!(s.log, ["Tap 11", "Sacrifice 11"]);
    assert_eq!(s.symbols, None);
    let (s, r) = pay(vec![
        sacrifice(self_sel(), 1),
        CostAST::TapSource,
        CostAST::TapSource,
    ]);
    assert!(r.is_err());
    assert_eq!(format!("{s:?}"), format!("{fake:?}"));
}

/// REQ-CAST-001, CR 118.3: the source isn't listed if its symbol can't be paid now.
#[test]
fn cost_candidates_leave_out_a_source_that_cannot_pay() {
    let mut fake = Fake::new();
    fake.symbols = Some(OwnSymbols::of(o(SOURCE), &[CostAST::TapSource]));
    let list =
        |fake: &Fake, action| cost_candidates(fake, p(1), o(SOURCE), &action, &creature_sel());
    assert_eq!(list(&fake, CostAction::Sacrifice), ids(&[12, SOURCE]));
    assert_eq!(list(&fake, CostAction::Tap), ids(&[12]));
    let put = CostAction::PutCounters {
        kind: "test".to_owned(),
        amount: 1,
    };
    assert_eq!(list(&fake, put), ids(&[SOURCE, 12]));
    fake.fail_apply = true;
    assert_eq!(list(&fake, CostAction::Sacrifice), ids(&[12]));
    fake.fail_apply = false;
    fake.tapped = set(&[SOURCE]);
    assert_eq!(list(&fake, CostAction::Sacrifice), ids(&[12]));
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 734.1: a whole activation pays the {T} first, lists the
/// paid costs in their order, and takes an early {T} back when a later item can't be paid.
#[test]
fn activate_pays_its_symbol_early_or_reverses() {
    let me = || sacrifice(self_sel(), 1);
    let (s, out) = go(&alone().with_cost(vec![composite(vec![me(), CostAST::TapSource])]));
    assert!(matches!(out, ActivateOutcome::Activated { .. }), "{out:?}");
    assert_eq!(&s.log[..2], ["Tap 11", "Sacrifice 11"]);
    let mut fake = alone().with_cost(vec![me(), CostAST::TapSource]);
    fake.tracks = true;
    fake.symbols = Some(OwnSymbols::of(o(SOURCE), fake.basis.other.as_slice()));
    let (s, out) = go(&fake);
    assert!(matches!(out, ActivateOutcome::Activated { .. }), "{out:?}");
    let paid = s.history.expect("recorded").costs_paid;
    assert_eq!(paid, ["mana", "sacrifice", "tap_source"]);
    fake.basis.other.push(CostAST::PayEnergy { amount: lit(4) });
    let before = fake.state_hash();
    let (s, out) = go(&fake);
    assert_eq!(rolled(&out).state_hash, before);
    assert_eq!(s.state_hash(), before);
}

/// REQ-DSL-007, CR 601.2h: inside a COMPOSITE, the random discard (group 2) is paid after the
/// group-1 parts even when listed first; a library exile makes it library-touching.
#[test]
fn node_composite_groups() {
    let fake = Fake::new();
    let (s, r) = pay(
        &fake,
        &CostAST::Composite {
            costs: vec![
                CostAST::Discard {
                    selector: any_sel(),
                    count: lit(1),
                    random: Some(true),
                },
                CostAST::ExileFromZone {
                    zone: Zone::Library,
                    selector: any_sel(),
                    count: Some(lit(1)),
                    min_total_mv: None,
                },
                CostAST::TapSource,
            ],
        },
    );
    assert_eq!(
        r,
        Ok(ManaActivation {
            library_touching: true
        })
    );
    let tap = s.log.iter().position(|l| l.starts_with("Tap"));
    let random = s.log.iter().position(|l| l == "random");
    assert!(tap.is_some() && tap < random, "{:?}", s.log);
}

/// REQ-DSL-007, REQ-CAST-001, CR 606.5, 606.6: the LOYALTY parts of a COMPOSITE (also nested)
/// combine.
#[test]
fn node_composite_loyalty_merge() {
    let mut one = Fake::new();
    one.set_loyalty(1);
    let node = CostAST::Composite {
        costs: vec![
            CostAST::Loyalty { delta: lit(1) },
            CostAST::Composite {
                costs: vec![CostAST::Loyalty { delta: lit(-2) }, CostAST::TapSource],
            },
        ],
    };
    let (s, r) = pay(&one, &node);
    assert!(r.is_ok());
    assert_eq!(s.loyalty(), 0);
    assert!(s.tapped.contains(&o(SOURCE)));
    let mut zero = Fake::new();
    zero.set_loyalty(0);
    // Paid one by one, +1 then -2 would succeed; combined, -1 needs a counter.
    assert_unpayable(&zero, &node);
    // An unevaluable part makes the whole COMPOSITE unpayable.
    assert_unpayable(
        &one,
        &CostAST::Composite {
            costs: vec![
                CostAST::TapSource,
                CostAST::Loyalty {
                    delta: ValueExpressionAST::X,
                },
            ],
        },
    );
}

/// REQ-DSL-007: a host error is unpayable and leaves the state unchanged.
#[test]
fn node_host_error_is_unpayable() {
    let mut fake = Fake::new();
    fake.fail_apply = true;
    assert_unpayable(&fake, &CostAST::TapSource);
    assert_unpayable(&fake, &CostAST::Forage);
    assert_unpayable(&fake, &CostAST::CollectEvidence { n: lit(1) });
}

/// REQ-DSL-007, CR 601.2h: the second-group truth table.
#[test]
fn late_truth_table() {
    let discard = |random| CostAST::Discard {
        selector: any_sel(),
        count: lit(1),
        random,
    };
    let exile = |zone| CostAST::ExileFromZone {
        zone,
        selector: any_sel(),
        count: Some(lit(1)),
        min_total_mv: None,
    };
    assert!(cost_node_is_late(&discard(Some(true))));
    assert!(!cost_node_is_late(&discard(Some(false))));
    assert!(!cost_node_is_late(&discard(None)));
    assert!(cost_node_is_late(&exile(Zone::Library)));
    assert!(!cost_node_is_late(&exile(Zone::Graveyard)));
    assert!(cost_node_is_late(&CostAST::Composite {
        costs: vec![CostAST::TapSource, exile(Zone::Library)],
    }));
    assert!(!cost_node_is_late(&CostAST::Composite {
        costs: vec![CostAST::TapSource],
    }));
    assert!(!cost_node_is_late(&CostAST::Forage));
    assert!(!cost_node_is_late(&CostAST::CollectEvidence { n: lit(3) }));
    assert!(!cost_node_is_late(&CostAST::TapSource));
}

// ---------------------------------------------------------------------------------------------
// activate end to end (REQ-CAST-001; CR 602.2, 602.2b, 601.2f-601.2i, 734.1, 734.2)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001, CR 602.2a-b, 601.2i, 602.5b: a successful activation; the use is counted once.
#[test]
fn activate_success() {
    let fake = Fake::new();
    let (s, out) = go(&fake);
    match out {
        ActivateOutcome::Activated {
            stack_object,
            spent,
            ..
        } => {
            assert_eq!(stack_object, o(STACK));
            assert!(spent.is_empty());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(s.recorded, 1);
    assert_eq!(s.stack, ids(&[STACK]));
    assert!(s.tapped.contains(&o(SOURCE)));
    let h = s.history.clone().expect("history");
    assert!(h.costs_paid.contains(&"tap_source".to_owned()), "{h:?}");
    // CR 602.5b: the use is counted; a per-turn limit of 1 now refuses.
    let mut again = s.clone();
    again.facts.limits = Some(ActivationLimit {
        group: None,
        per_turn: Some(1),
        per_game: None,
    });
    let (after, out) = go(&again);
    assert_eq!(
        out,
        ActivateOutcome::Refused {
            reason: ActivationRefusal::LimitPerTurn
        }
    );
    assert_eq!(format!("{after:?}"), format!("{again:?}"));
}

/// REQ-CAST-001, CR 601.2g-h: an activation with a mana cost asks once and spends from the pool.
#[test]
fn activate_with_mana() {
    let mut fake = Fake::new();
    fake.pool.add(ManaUnit::new(ManaType::Red, o(60)));
    fake.basis = mana_basis("{1}", vec![CostAST::TapSource]);
    let (s, out) = run(&fake, &request(), &[auto_pay()]);
    assert!(
        matches!(out, ActivateOutcome::Activated { ref spent, .. } if spent.len() == 1),
        "{out:?}"
    );
    assert!(s.pool.is_empty());
    assert_eq!(s.recorded, 1);
}

/// REQ-CAST-001, REQ-CORE-001: a suspended activation leaves the state untouched.
#[test]
fn activate_pending_leaves_state() {
    let mut fake = Fake::new();
    fake.pool.add(ManaUnit::new(ManaType::Red, o(60)));
    fake.basis = mana_basis("{1}", Vec::new());
    let mut session =
        ChoiceSession::start(fake.clone(), |s: &mut Fake, ctx: &mut ChoiceContext<'_>| {
            let before = format!("{s:?}");
            let r = activate(s, ctx, &request());
            if matches!(r, Err(Interrupt::Pending(_))) {
                assert_eq!(format!("{s:?}"), before);
            }
            r
        })
        .expect("session");
    assert!(session.pending().is_some());
    assert_eq!(session.state_hash(), fake.state_hash());
    let id = session.pending().expect("pending").request_id;
    session.submit(id, auto_pay()).expect("submit");
    assert!(matches!(
        session.status(),
        Status::Done {
            output: ActivateOutcome::Activated { .. },
            ..
        }
    ));
}

/// REQ-CAST-001: a request that is not an ability is a protocol error.
#[test]
fn activate_rejects_spell_request() {
    let fake = Fake::new();
    let req = CastRequest {
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "normal".to_owned(),
        },
        ..request()
    };
    let result = ChoiceSession::start(fake, move |s: &mut Fake, ctx: &mut ChoiceContext<'_>| {
        activate(s, ctx, &req)
    });
    assert!(result.is_err());
}

/// REQ-CAST-001, CR 602.2: a refused activation leaves the state byte-identical.
#[test]
fn activate_refused_untouched() {
    let mut fake = Fake::new();
    fake.facts.controller = p(2);
    let (s, out) = go(&fake);
    assert_eq!(
        out,
        ActivateOutcome::Refused {
            reason: ActivationRefusal::NotController
        }
    );
    assert_eq!(format!("{s:?}"), format!("{fake:?}"));
}

/// REQ-CAST-001, CR 601.3: a PROHIBITION on ACTIVATE refuses before anything changes.
#[test]
fn activate_not_started() {
    let mut fake = Fake::new();
    fake.rules = prohibit_activate();
    let (s, out) = go(&fake);
    assert_eq!(
        out,
        ActivateOutcome::NotStarted {
            reason: StopReason::Prohibited {
                by: EffectId::new(7)
            }
        }
    );
    assert_eq!(format!("{s:?}"), format!("{fake:?}"));
}

/// REQ-CAST-001, CR 601.2c, 734.1, 734.2: an illegal announce step reverses the activation.
#[test]
fn activate_announce_rollback() {
    let mut fake = Fake::new();
    fake.slots = vec![TargetSlotSpec {
        distinct_groups: false,
        constraint: None,
        previous: None,
        groups: Vec::new(),
        min: 1,
        max: 1,
        candidates: Vec::new(),
    }];
    let (s, out) = go(&fake);
    let rb = rolled(&out);
    assert_eq!(
        rb.reason,
        ActivateStopReason::Announce {
            step: CastStep::Targets,
            reason: StopReason::MissingTarget { slot: 0 }
        }
    );
    assert_eq!(rb.state_hash, fake.state_hash());
    assert_eq!(rb.priority_player, Some(p(1)));
    assert_eq!(s.state_hash(), fake.state_hash());
}

/// REQ-CAST-001, CR 601.2f: a cost that can't be determined reverses the activation.
#[test]
fn activate_cost_calculation_error() {
    let mut fake = Fake::new();
    fake.reductions = vec![ReductionStep {
        id: EffectId::new(99),
        hybrid_halves: Vec::new(),
    }];
    let (s, out) = go(&fake);
    let rb = rolled(&out);
    assert_eq!(rb.reason, ActivateStopReason::CostCalculation);
    assert_eq!(rb.state_hash, fake.state_hash());
    assert_eq!(rb.priority_player, Some(p(1)));
    assert_eq!(s.state_hash(), fake.state_hash());
}

/// REQ-CAST-001, CR 601.2h, 118.3, 734.1, 734.2: an unpayable non-mana node reverses the whole
/// activation with the same hash and priority player.
#[test]
fn activate_unpayable_node() {
    let fake = Fake::new().with_cost(vec![
        CostAST::TapSource,
        CostAST::Sacrifice {
            selector: none_sel(),
            count: lit(1),
        },
    ]);
    let (s, out) = go(&fake);
    let rb = rolled(&out);
    assert_eq!(rb.reason, ActivateStopReason::UnpayableMana);
    assert_eq!(rb.state_hash, fake.state_hash());
    assert_eq!(rb.priority_player, Some(p(1)));
    assert_eq!(format!("{s:?}"), format!("{fake:?}"));
    assert_eq!(s.recorded, 0);
}

/// REQ-CAST-001, CR 118.6: an unpayable mana part is UnpayableCost.
#[test]
fn activate_unpayable_mana_part() {
    let mut fake = Fake::new();
    fake.basis = CostBasis::from_mana_cost(None, None, &[], Vec::new()).expect("basis");
    let (s, out) = go(&fake);
    let rb = rolled(&out);
    assert_eq!(rb.reason, ActivateStopReason::UnpayableCost);
    assert_eq!(rb.state_hash, fake.state_hash());
    assert_eq!(s.state_hash(), fake.state_hash());
}

/// REQ-CAST-001, CR 734.1: the player cancels at the mana-ability window.
#[test]
fn activate_cancelled() {
    let mut fake = Fake::new();
    fake.pool.add(ManaUnit::new(ManaType::Red, o(60)));
    fake.basis = mana_basis("{1}", vec![CostAST::TapSource]);
    let (s, out) = run(&fake, &request(), &[ChoiceResponse::CancelAndRollback]);
    let rb = rolled(&out);
    assert_eq!(rb.reason, ActivateStopReason::Cancelled);
    assert_eq!(rb.state_hash, fake.state_hash());
    assert_eq!(rb.priority_player, Some(p(1)));
    assert_eq!(s.state_hash(), fake.state_hash());
}

/// REQ-CAST-001, CR 606.5, 606.6: separate LOYALTY items combine into one cost.
#[test]
fn activate_loyalty_items_combine() {
    let mut fake = Fake::new().with_cost(vec![
        CostAST::Loyalty { delta: lit(1) },
        CostAST::Loyalty { delta: lit(-2) },
    ]);
    fake.facts.is_loyalty = true;
    fake.set_loyalty(1);
    let (s, out) = go(&fake);
    assert!(matches!(out, ActivateOutcome::Activated { .. }), "{out:?}");
    assert_eq!(s.loyalty(), 0);
    assert!(s.facts.loyalty_activated_this_turn);
    let h = s.history.expect("history");
    assert_eq!(
        h.costs_paid,
        vec![
            "mana".to_owned(),
            "loyalty".to_owned(),
            "loyalty".to_owned()
        ]
    );
    // With no counter, the net -1 is unpayable before anything is paid.
    let mut zero = fake.clone();
    zero.set_loyalty(0);
    let (s, out) = go(&zero);
    let rb = rolled(&out);
    assert_eq!(rb.reason, ActivateStopReason::LoyaltyUnpayable);
    assert_eq!(rb.state_hash, zero.state_hash());
    assert_eq!(rb.priority_player, Some(p(1)));
    assert_eq!(s.state_hash(), zero.state_hash());
    // An unevaluable delta makes a loyalty activation unpayable.
    let mut unknown = fake.clone();
    unknown.basis = CostBasis::free(vec![CostAST::Loyalty {
        delta: ValueExpressionAST::X,
    }]);
    let (s, out) = go(&unknown);
    assert_eq!(rolled(&out).reason, ActivateStopReason::LoyaltyUnpayable);
    assert_eq!(s.state_hash(), unknown.state_hash());
}

/// REQ-CAST-001, CR 606.5: a LOYALTY item and a COMPOSITE with a LOYALTY part combine too, and
/// the net is paid once.
#[test]
fn activate_loyalty_item_and_composite_combine() {
    let mut fake = Fake::new().with_cost(vec![
        CostAST::Loyalty { delta: lit(2) },
        CostAST::Composite {
            costs: vec![CostAST::Loyalty { delta: lit(-3) }, CostAST::TapSource],
        },
    ]);
    fake.facts.is_loyalty = true;
    fake.set_loyalty(1);
    let (s, out) = go(&fake);
    assert!(matches!(out, ActivateOutcome::Activated { .. }), "{out:?}");
    assert_eq!(s.loyalty(), 0);
    assert!(s.tapped.contains(&o(SOURCE)));
    // A COMPOSITE of LOYALTY parts only.
    let mut only = Fake::new().with_cost(vec![CostAST::Composite {
        costs: vec![
            CostAST::Loyalty { delta: lit(1) },
            CostAST::Loyalty { delta: lit(1) },
        ],
    }]);
    only.facts.is_loyalty = true;
    let (s, out) = go(&only);
    assert!(matches!(out, ActivateOutcome::Activated { .. }), "{out:?}");
    assert_eq!(s.loyalty(), 5);
    // A non-loyalty ability with an unevaluable LOYALTY item fails at payment.
    let odd = Fake::new().with_cost(vec![CostAST::Loyalty {
        delta: ValueExpressionAST::X,
    }]);
    let (s, out) = go(&odd);
    assert_eq!(rolled(&out).reason, ActivateStopReason::UnpayableMana);
    assert_eq!(s.state_hash(), odd.state_hash());
    // The rest of a loyalty-bearing item failing reverses the loyalty change too.
    let mut rest_fails = Fake::new().with_cost(vec![CostAST::Composite {
        costs: vec![
            CostAST::Loyalty { delta: lit(1) },
            CostAST::Sacrifice {
                selector: none_sel(),
                count: lit(1),
            },
        ],
    }]);
    rest_fails.facts.is_loyalty = true;
    let (s, out) = go(&rest_fails);
    assert_eq!(rolled(&out).reason, ActivateStopReason::UnpayableMana);
    assert_eq!(s.state_hash(), rest_fails.state_hash());
}

/// REQ-CAST-001, CR 601.2h, 734.1: a library-touching exile survives the rollback as a durable
/// step; the rest is reversed.
#[test]
fn activate_library_exile_is_durable() {
    let fake = Fake::new().with_cost(vec![
        CostAST::TapSource,
        CostAST::ExileFromZone {
            zone: Zone::Library,
            selector: any_sel(),
            count: Some(lit(1)),
            min_total_mv: None,
        },
        CostAST::Discard {
            selector: any_sel(),
            count: lit(5),
            random: Some(true),
        },
    ]);
    let (s, out) = go(&fake);
    let rb = rolled(&out);
    assert_eq!(rb.reason, ActivateStopReason::UnpayableMana);
    assert_eq!(s.library, ids(&[41]));
    assert_eq!(s.exile, ids(&[40]));
    assert!(!s.tapped.contains(&o(SOURCE)));
    assert!(s.stack.is_empty());
    assert_eq!(rb.state_hash, s.state_hash());
    assert_eq!(rb.priority_player, Some(p(1)));
}

/// REQ-CAST-001, REQ-CORE-001: two replays of the same activation (with a random discard)
/// reach the same final state hash.
#[test]
fn activate_replay_determinism() {
    let mut fake = Fake::new();
    fake.pool.add(ManaUnit::new(ManaType::Red, o(60)));
    fake.basis = mana_basis(
        "{1}",
        vec![CostAST::Discard {
            selector: any_sel(),
            count: lit(2),
            random: Some(true),
        }],
    );
    let (a, out_a) = run(&fake, &request(), &[auto_pay()]);
    let (b, out_b) = run(&fake, &request(), &[auto_pay()]);
    assert!(matches!(out_a, ActivateOutcome::Activated { .. }));
    assert_eq!(out_a, out_b);
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(a.hand.len(), 1);
}

/// REQ-CAST-001, REQ-CORE-005, CR 734.1, 734.2 (property, seeded loop): whatever the cost, a
/// reversed or refused activation leaves the state hash and priority player as before.
#[test]
fn property_rollback_restores_hash() {
    let nodes = [
        CostAST::TapSource,
        CostAST::UntapSource,
        CostAST::PayLife { amount: lit(25) },
        CostAST::PayLife { amount: lit(3) },
        CostAST::PayEnergy { amount: lit(2) },
        CostAST::Sacrifice {
            selector: any_sel(),
            count: lit(3),
        },
        CostAST::Discard {
            selector: any_sel(),
            count: lit(2),
            random: Some(true),
        },
        CostAST::ExileFromZone {
            zone: Zone::Graveyard,
            selector: any_sel(),
            count: None,
            min_total_mv: Some(lit(4)),
        },
        CostAST::RemoveCounters {
            from: any_sel(),
            kind: "charge".to_owned(),
            amount: lit(1),
        },
        CostAST::Forage,
        CostAST::CollectEvidence { n: lit(5) },
        CostAST::Loyalty { delta: lit(-2) },
        CostAST::Loyalty { delta: lit(1) },
        CostAST::Waterbend {
            mana: mana("{2}"),
            creatures_only: false,
        },
    ];
    let mut rng = Pcg64Dxsm::from_u64_seed(56);
    let mut rollbacks = 0;
    let mut activated = 0;
    for _ in 0..300 {
        let n = rng.next_bounded(5).expect("bound");
        let mut cost = Vec::new();
        for _ in 0..n {
            let k = rng.next_bounded(nodes.len() as u64).expect("bound");
            cost.push(nodes[usize::try_from(k).expect("index")].clone());
        }
        let mut fake = Fake::new().with_cost(cost);
        fake.facts.is_loyalty = rng.next_bounded(2) == Some(1);
        fake.set_loyalty(i64::try_from(rng.next_bounded(3).expect("bound")).expect("small"));
        if rng.next_bounded(8) == Some(0) {
            fake.facts.controller = p(2);
        }
        let before = fake.state_hash();
        let (s, out) = go(&fake);
        match out {
            ActivateOutcome::RolledBack(rb) => {
                rollbacks += 1;
                assert_eq!(rb.state_hash, before);
                assert_eq!(rb.priority_player, Some(p(1)));
                assert_eq!(s.state_hash(), before);
            }
            ActivateOutcome::Refused { .. } | ActivateOutcome::NotStarted { .. } => {
                assert_eq!(s.state_hash(), before);
            }
            ActivateOutcome::Activated { .. } => {
                activated += 1;
                assert_eq!(s.recorded, 1);
            }
        }
    }
    assert!(rollbacks > 0 && activated > 0);
}

/// REQ-CAST-001, REQ-API-002; CR 602.2b, 734.1: an activation whose cost exceeds a work limit or
/// can't be paid for a definition error is reversed, not refused with an error. The use isn't
/// counted, and the host is told the error once, unchanged.
#[test]
fn activate_with_a_fault_of_its_cost_is_reversed() {
    let kind = crate::choice::WorkLimitKind::BusDepth;
    let limit = crate::choice::WorkLimit::new(kind, 65, 64);
    let odd = crate::choice::DefinitionError::new("odd cost").of_ability("odd");
    for (e, reason) in [
        (
            ChoiceError::WorkLimit(Box::new(limit)),
            ActivateStopReason::WorkLimit,
        ),
        (odd.into(), ActivateStopReason::DefinitionError),
    ] {
        let mut fake = Fake::new();
        fake.fault = Some(e.clone());
        let before = fake.state_hash();
        let (mut s, out) = go(&fake);
        let ActivateOutcome::RolledBack(r) = out else {
            panic!("{out:?}")
        };
        assert_eq!((r.reason, r.state_hash), (reason, before));
        assert_eq!(r.priority_player, fake.priority);
        // The hash of this host covers its notes.
        assert_eq!(std::mem::take(&mut s.noted), [e]);
        assert_eq!((s.recorded, s.stack.len()), (0, 0));
        assert!(s.tapped.is_empty());
        assert_eq!(s.state_hash(), before);
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 118.3: the parts of a COMPOSITE get the first objects that
/// pay all of them, whatever the host says about its board: that nothing changes others, that one
/// permanent might, or that it doesn't know.
#[test]
fn composite_picks_leave_later_parts_their_objects() {
    let exile = |count: Option<i64>, total: Option<i64>| CostAST::ExileFromZone {
        zone: Zone::Graveyard,
        selector: any_sel(),
        count: count.map(lit),
        min_total_mv: total.map(lit),
    };
    let tap_two = || CostAST::TapObjects {
        selector: creature_sel(),
        count: lit(2),
    };
    let bend = |text| CostAST::Waterbend {
        mana: mana(text),
        creatures_only: false,
    };
    let evidence = CostAST::CollectEvidence { n: lit(3) };
    let graveyard = "Exile { zone: Graveyard }";
    for (costs, log) in [
        (
            vec![sacrifice(any_sel(), 3), sacrifice(creature_sel(), 1)],
            vec!["Sacrifice 11,13,14".to_owned(), "Sacrifice 12".to_owned()],
        ),
        // The exile takes the third card, because the first two leave one.
        (
            vec![exile(None, Some(3)), exile(Some(2), None)],
            vec![format!("{graveyard} 32"), format!("{graveyard} 30,31")],
        ),
        (vec![CostAST::Forage, sacrifice(any_sel(), 4)], {
            let all = "Sacrifice 11,12,13,14".to_owned();
            vec![format!("{graveyard} 30,31,32"), all]
        }),
        (
            vec![bend("{1}"), tap_two()],
            vec!["Tap 13".to_owned(), "Tap 11,12".to_owned()],
        ),
        // A tapped creature can still be sacrificed.
        (
            vec![tap_two(), sacrifice(creature_sel(), 2)],
            vec!["Tap 11,12".to_owned(), "Sacrifice 11,12".to_owned()],
        ),
    ] {
        for movers in [None, Some(vec![]), Some(ids(&[13])), Some(ids(&[30, 12]))] {
            let mut fake = Fake::new();
            fake.movers = movers.clone();
            let (s, r) = pay(&fake, &composite(costs.clone()));
            assert!(r.is_ok(), "{movers:?} {costs:?}");
            assert_eq!(s.log, log, "{movers:?} {costs:?}");
        }
    }
    for costs in [
        vec![sacrifice(any_sel(), 4), sacrifice(creature_sel(), 1)],
        vec![evidence, exile(Some(3), None)],
        vec![bend("{2}"), tap_two()],
        vec![CostAST::Forage, CostAST::Forage, CostAST::Forage],
        vec![sacrifice(creature_sel(), 2), tap_two()],
    ] {
        for movers in [None, Some(vec![]), Some(ids(&[13]))] {
            let mut fake = Fake::new();
            fake.movers = movers;
            assert_unpayable(&fake, &composite(costs.clone()));
        }
    }
}

/// REQ-CAST-001, REQ-CORE-004, CR 601.2h: a pick from a library lists every candidate, also one
/// that would leave the next item without a card, because the payer doesn't see which it is. The
/// default is still one that pays all.
#[test]
fn req_core_004_a_pick_from_a_library_tells_nothing() {
    let exile = |selector| CostAST::ExileFromZone {
        zone: Zone::Library,
        selector,
        count: Some(lit(1)),
        min_total_mv: None,
    };
    let costs = [exile(any_sel()), exile(creature_sel())];
    let items: Vec<&CostAST> = costs.iter().collect();
    let mut fake = Fake::new();
    fake.creatures.insert(o(40));
    fake.movers = Some(vec![]);
    let mut ahead = ItemsAhead::new(&fake, p(1), o(SOURCE), o(SOURCE), &items);
    ahead = ahead.after_first();
    let asked = fake.looking_ahead(ahead);
    let usable = usable(&asked, p(1), &costs[0], ids(&[40, 41]), ids(&[40])).expect("payable");
    assert_eq!((usable.listed, usable.first), (ids(&[40, 41]), ids(&[41])));
}

/// REQ-CORE-006, REQ-CAST-001, CR 601.2h: where only scratch boards tell, a cost that some 260 of
/// them show to be unpayable isn't payable. With one more creature it is.
#[test]
fn req_core_006_some_hundred_scratch_boards_are_looked_at() {
    let mut costs = vec![sacrifice(any_sel(), 1); 3];
    costs.push(sacrifice(creature_sel(), 2));
    let items: Vec<&CostAST> = costs.iter().collect();
    for (creatures, expected) in [(&[13][..], false), (&[13, 14], true)] {
        let mut fake = Fake::new();
        fake.battlefield = (11..18).map(o).collect();
        fake.creatures = set(creatures);
        fake.movers = None;
        let source = o(SOURCE);
        let got = payable(&fake, p(1), source, source, &items, &mut Budget::new());
        assert_eq!(got, expected, "{creatures:?}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: with one object that changes others, a question about a
/// hundred objects looks at a few scratch boards, not at some for each object.
#[test]
fn req_cast_001_a_question_looks_at_few_scratch_boards() {
    let mut fake = Fake::new();
    fake.battlefield.extend((200..300).map(o));
    fake.creatures = (290..300).map(o).collect();
    fake.movers = Some(ids(&[12]));
    let costs = [sacrifice(any_sel(), 1), sacrifice(creature_sel(), 1)];
    let items: Vec<&CostAST> = costs.iter().collect();
    let ahead = ItemsAhead::new(&fake, p(1), o(SOURCE), o(SOURCE), &items).after_first();
    let asked = fake.clone().looking_ahead(ahead);
    let all: Vec<ObjectId> = (11..15).chain(200..300).map(o).collect();
    let before = fake.scratches.0.load(Ordering::Relaxed);
    let got = usable(&asked, p(1), &costs[0], all.clone(), all[..1].to_vec());
    let boards = fake.scratches.0.load(Ordering::Relaxed) - before;
    let first = all[..1].to_vec();
    assert_eq!(got, Some(Usable { listed: all, first }));
    assert!((1..=4).contains(&boards), "{boards}");
}

/// REQ-CORE-006, REQ-CAST-001, CR 601.2h: a cost that the search can't decide counts as payable for
/// an offer and as not payable for a default answer. A cost that it decides is the same for both.
#[test]
fn req_core_006_an_undecided_cost_is_no_proof() {
    let source = o(SOURCE);
    let has = |kind: &str| {
        let selector = ObjectSelectorAST::Filter(SelectorFilter {
            zones: None,
            count: None,
            ordering: None,
            predicate: Some(Box::new(PredicateAST::HasCounter {
                kind: kind.to_owned(),
                compare: None,
            })),
        });
        sacrifice(selector, 1)
    };
    // On scratch boards, and in the model: twelve items with their own sets of objects. With an
    // object that changes others the model looks first.
    let all = vec![sacrifice(any_sel(), 1); 4];
    let own: Vec<CostAST> = (0..12).map(|i| has(&format!("k{i}"))).collect();
    for (mut costs, movers) in [
        (all, None),
        (own.clone(), Some(vec![])),
        (own, Some(ids(&[13]))),
    ] {
        costs.push(sacrifice(creature_sel(), 2));
        for (creatures, both) in [(&[13][..], false), (&[13, 14], true)] {
            let mut fake = Fake::new();
            fake.battlefield = (11..25).map(o).collect();
            fake.creatures = set(creatures);
            fake.movers = movers.clone();
            for (i, k) in (11..25).flat_map(|i| (0..12).map(move |k| (i, k))) {
                if i != 11 + k {
                    fake.counters.insert((o(i), format!("k{k}")), 1);
                }
            }
            let answer = |costs: &[CostAST], if_unknown| {
                let items: Vec<&CostAST> = costs.iter().collect();
                let mut budget = Budget::answering(if_unknown);
                payable(&fake, p(1), source, source, &items, &mut budget)
            };
            if both {
                assert!(answer(&costs, true) && answer(&costs, false), "{movers:?}");
            } else {
                assert!(answer(&costs, true), "undecided: {movers:?}");
                assert!(!answer(&costs, false), "undecided: {movers:?}");
            }
            let short = &costs[costs.len() - 1..];
            assert_eq!((answer(short, true), answer(short, false)), (both, both));
        }
    }
}

/// REQ-CAST-001, CR 601.2b, 601.2h: an object announced for a later item is not listed for this one,
/// although the later one's selector finds enough others.
#[test]
fn req_cast_001_an_announced_object_is_kept_for_its_item() {
    let costs = [sacrifice(any_sel(), 1), sacrifice(creature_sel(), 1)];
    let items: Vec<&CostAST> = costs.iter().collect();
    let mut fake = Fake::new();
    fake.battlefield.extend((200..210).map(o));
    fake.creatures = fake.battlefield.iter().copied().collect();
    fake.movers = Some(vec![]);
    fake.announced = Some((costs[1].clone(), o(203)));
    let ahead = ItemsAhead::new(&fake, p(1), o(SOURCE), o(SOURCE), &items).after_first();
    let asked = fake.looking_ahead(ahead);
    let all = ids(&[202, 203, 204]);
    let usable = usable(&asked, p(1), &costs[0], all, ids(&[202])).expect("payable");
    assert_eq!(
        (usable.listed, usable.first),
        (ids(&[202, 204]), ids(&[202]))
    );
}

/// REQ-CAST-001, CR 606.5, 601.2h: loyalty counts for an offer although it picks nothing: it is
/// paid before the parts whose objects are searched.
#[test]
fn req_cast_001_loyalty_counts_in_a_search() {
    let remove = CostAST::RemoveCounters {
        from: any_sel(),
        kind: "loyalty".to_owned(),
        amount: lit(1),
    };
    for (delta, other, payable_now) in [
        (-3, sacrifice(any_sel(), 1), true),
        (-4, sacrifice(any_sel(), 1), false),
        (-2, remove.clone(), true),
        (-3, remove, false),
    ] {
        let cost = composite(vec![other, CostAST::Loyalty { delta: lit(delta) }]);
        for movers in [None, Some(vec![])] {
            let mut fake = Fake::new();
            fake.movers = movers;
            let got = payable(
                &fake,
                p(1),
                o(SOURCE),
                o(SOURCE),
                &[&cost],
                &mut Budget::new(),
            );
            assert_eq!(got, payable_now, "{delta} {cost:?}");
        }
    }
}

/// REQ-CAST-001, CR 701.67a: a host that doesn't look ahead answers for the waterbend items alone,
/// which share the pool and the permanents.
#[test]
fn req_cast_001_a_pool_for_two_waterbend_items() {
    let bend = CostAST::Waterbend {
        mana: mana("{2}"),
        creatures_only: false,
    };
    let life = CostAST::PayLife { amount: lit(50) };
    let mut fake = Fake::new();
    let pays = |fake: &Fake, items: &[&CostAST]| fake.pool_pays_items(p(1), o(SOURCE), items);
    assert!(pays(&fake, &[&bend, &life]));
    assert!(!pays(&fake, &[&bend, &bend]));
    fake.pool.add(ManaUnit::new(ManaType::Colorless, o(60)));
    assert!(pays(&fake, &[&bend, &bend]));
}

/// REQ-CAST-001, CR 118.3, 118.11, 601.2h: an offer counts only what the host really performs. If it
/// refuses to move the objects with the lowest ids, others may do; if it refuses all, nothing pays.
#[test]
fn req_cast_001_an_offer_is_paid_on_a_scratch_board() {
    let cost = composite(vec![sacrifice(any_sel(), 1), sacrifice(creature_sel(), 1)]);
    for movers in [Some(vec![]), Some(ids(&[12])), Some(ids(&[11, 12])), None] {
        for (refused, payable_now) in [
            (vec![], true),
            (vec![13], true),
            (vec![13, 14], true),
            (vec![12, 13, 14], false),
            (vec![11, 12], false),
        ] {
            let mut fake = Fake::new();
            fake.movers = movers.clone();
            fake.refused = set(&refused);
            let got = payable(
                &fake,
                p(1),
                o(SOURCE),
                o(SOURCE),
                &[&cost],
                &mut Budget::new(),
            );
            assert_eq!(got, payable_now, "{movers:?} {refused:?}");
        }
    }
}

/// REQ-CAST-001, CR 601.2h, 118.3: "remove an a counter, {T}, remove two a counters from a tapped
/// permanent" with two a counters on the source and on another permanent. Taking the first counter
/// from the source and taking it from the other one leave the same counters on the board, but only
/// the source is tapped, so only the second pays.
#[test]
fn req_cast_001_the_source_is_not_like_another_object() {
    let remove = |from, amount| CostAST::RemoveCounters {
        from,
        kind: "a".to_owned(),
        amount: lit(amount),
    };
    let tapped = status_sel(PredicateAST::Tapped);
    let costs = [remove(any_sel(), 1), CostAST::TapSource, remove(tapped, 2)];
    let items: Vec<&CostAST> = costs.iter().collect();
    for movers in [Some(vec![]), None] {
        let mut fake = Fake::new();
        fake.movers = movers;
        for id in [SOURCE, 13] {
            fake.counters.insert((o(id), "a".to_owned()), 2);
        }
        let source = o(SOURCE);
        assert!(payable(
            &fake,
            p(1),
            source,
            source,
            &items,
            &mut Budget::new()
        ));
        fake.counters.insert((o(13), "a".to_owned()), 0);
        assert!(!payable(
            &fake,
            p(1),
            source,
            source,
            &items,
            &mut Budget::new()
        ));
    }
}

/// REQ-CAST-001, CR 601.2h: the work for the questions of one payment grows with the
/// number of its items, not with its square: each selector is evaluated once for the payment, and
/// a question looks again only at the items that can run short.
#[test]
fn req_cast_001_a_question_does_not_evaluate_every_later_item() {
    let selector = |i: usize| {
        let tests = vec![PredicateAST::Not(Box::new(PredicateAST::IsCreature)); i];
        status_sel(PredicateAST::And(tests))
    };
    let evaluations = |n: usize, scarce: bool, reveal: bool| {
        let mut costs: Vec<CostAST> = (1..=n)
            .map(|i| match reveal {
                true => CostAST::Reveal {
                    selector: selector(i),
                },
                false => sacrifice(selector(i), 1),
            })
            .collect();
        if scarce {
            costs.push(sacrifice(status_sel(PredicateAST::IsCreature), 1));
        }
        costs.push(CostAST::PayLife { amount: lit(1) });
        let items: Vec<&CostAST> = costs.iter().collect();
        let mut fake = Fake::new();
        fake.movers = Some(vec![]);
        fake.battlefield.extend((200..400).map(o));
        fake.creatures = set(&[12]);
        let ahead = ItemsAhead::new(&fake, p(1), o(SOURCE), o(SOURCE), &items);
        fake = fake.looking_ahead(ahead);
        for (i, item) in costs.iter().enumerate().take(n + usize::from(scarce)) {
            assign::take_turn(&mut fake, item);
            let all = match (reveal, i < n) {
                (_, false) => ids(&[12]),
                (true, true) => ids(&[20, 21, 22]),
                (false, true) => (200..400).map(o).skip(i).collect(),
            };
            let got = usable(&fake, p(1), item, all.clone(), vec![all[0]]);
            let want = Usable {
                first: vec![all[0]],
                listed: all.clone(),
            };
            assert_eq!(got, Some(want), "{n} {i}");
            if !reveal {
                fake.battlefield.remove(&all[0]);
            }
        }
        fake.evaluated.0.load(Ordering::Relaxed)
    };
    for scarce in [false, true] {
        for reveal in [false, true] {
            for n in [10, 40, 80] {
                let count = evaluations(n, scarce, reveal);
                // If nothing can run short, no question has anything to look at.
                let most = if scarce { 4 * n + 4 } else { n };
                assert!(count <= most, "{n} {scarce} {reveal}: {count}");
            }
        }
    }
}
