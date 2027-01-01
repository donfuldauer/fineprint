// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared fake host and drivers for the activation spec tests (REQ-CAST-001, REQ-DSL-007;
//! CR 602.2, 602.2a-b, 601.2f-i, 734.1, 734.2). Black-box: written from the work-item brief
//! only, against the pinned public API of `fineprint_core::casting` (activation).
//!
//! `spec_casting_activate.rs` and `spec_casting_activate_property.rs` include this file with
//! `#[path]`; on its own it is an empty test target. Nothing here names a real card (R5):
//! objects are bare numbers, every label is `test.*`, counter kinds are `test.counter_*`.
//!
//! The fake host keeps every observable piece of its state in plain fields (`Vec`, `BTreeMap`,
//! `BTreeSet`) and hashes its whole `Debug` text (R3), so any change not undone is visible in
//! `state_hash()`. Every mutating `CostHost` call is appended to `calls`, so "the state is
//! unchanged" also means "no mutating host call survived". Its PRNG is a counter-based LCG
//! stored in the state (`rng`, `rng_draws`).
//!
//! Zones: every object has an owner, a controller and one `Zone`; the CR 734.1 durable steps
//! carried over a rollback are the objects that left the library (`carry_durable`).

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_core::actions::TimingContext;
use fineprint_core::casting::ManaComponent;
use fineprint_core::casting::{
    ActivateOutcome, ActivateState, ActivationFacts, CastKind, CastRequest, CastState, CostAction,
    CostBasis, CostChoice, CostHost, CostResource, CostSpec, LockedCost, ManaActivation, ModeSpec,
    PayError, PayState, PaymentMethodOffer, Proposal, ReductionStep, TargetSlotSpec, activate,
    cost_node_is_late, pay_cost_node,
};
use fineprint_core::choice::{
    ChoiceContext, ChoiceError, ChoiceResponse, ChoiceSession, ChoiceTarget, Interrupt, Status,
};
use fineprint_core::events::{Phase, Step};
use fineprint_core::layers::{
    CostStages, EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect,
    RuleEntry, RuleSet, build_rule_set,
};
use fineprint_core::mana::{ManaPool, ManaType, ManaUnit, SpendPurpose};
use fineprint_core::memory::SpellHistory;
use fineprint_core::txn::Transactional;
use fineprint_dsl::ability::{CostAST, RuleKind, RuleModification};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST, ValueExpressionAST, Zone};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------------
// ids and small builders
// ---------------------------------------------------------------------------------------------

/// Player 1: the default activating player, controller of the source and priority holder.
pub const P1: PlayerId = PlayerId::new(1);
/// Player 2: an opponent.
pub const P2: PlayerId = PlayerId::new(2);

/// The source of the ability (on the battlefield, controlled by P1).
pub const SOURCE: u64 = 10;
/// The raw id `put_on_stack` allocates first.
pub const FIRST_STACK_ID: u64 = 100;
/// The ability id of the default request.
pub const ABILITY_ID: &str = "test.ability_a";
/// The counter kind the fake keeps loyalty in (CR 606.4).
pub const LOYALTY_KIND: &str = "test.loyalty";
/// A neutral counter kind.
pub const COUNTER_A: &str = "test.counter_a";

pub fn oid(n: u64) -> ObjectId {
    ObjectId::new(n)
}

pub fn eid(n: u64) -> EffectId {
    EffectId::new(n)
}

/// `ValueExpressionAST::Literal(n)`.
pub fn lit(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// An amount the fake host cannot evaluate (`amount` returns `None`).
pub fn unevaluable() -> ValueExpressionAST {
    ValueExpressionAST::X
}

/// Distinct neutral selectors (only their identity matters to the fake). Index 0..=6.
pub fn sel(i: usize) -> ObjectSelectorAST {
    let preds = [
        "IS_CREATURE",
        "IS_LAND",
        "IS_PERMANENT",
        "IS_TOKEN",
        "IS_CARD_OR_TOKEN",
        "IS_COLORLESS",
        "IS_MULTICOLORED",
    ];
    let v = json!({"zones": ["BATTLEFIELD"], "pred": preds[i % preds.len()]});
    serde_json::from_value(v).expect("a valid selector")
}

pub fn mana(s: &str) -> ManaCostDSL {
    ManaCostDSL::parse(s).expect("a valid mana cost")
}

pub fn unit(t: ManaType, src: u64) -> ManaUnit {
    ManaUnit::new(t, oid(src))
}

/// The default activation request: P1 activates [`ABILITY_ID`] of [`SOURCE`].
pub fn request() -> CastRequest {
    CastRequest {
        caster: P1,
        object: oid(SOURCE),
        kind: CastKind::Ability {
            ability_id: ABILITY_ID.to_owned(),
        },
    }
}

/// A timing context for `P1`: its own turn or not, the phase (a matching step is chosen) and
/// whether the stack is empty.
pub fn timing(own_turn: bool, phase: Option<Phase>, stack_empty: bool) -> TimingContext {
    let step = match phase {
        Some(Phase::Beginning) => Some(Step::Upkeep),
        Some(Phase::Combat) => Some(Step::DeclareAttackers),
        Some(Phase::Ending) => Some(Step::End),
        _ => None,
    };
    TimingContext {
        player: P1,
        active_player: Some(if own_turn { P1 } else { P2 }),
        phase,
        step,
        stack_empty,
    }
}

/// Sorcery timing for P1: own turn, precombat main, empty stack (CR 307.5).
pub fn sorcery_ctx() -> TimingContext {
    timing(true, Some(Phase::PrecombatMain), true)
}

/// Facts under which every check of S1 passes: P1 controls, instant timing, no limits, the
/// only-if condition holds, not a loyalty ability, no {T}/{Q}, sorcery timing.
pub fn ok_facts() -> ActivationFacts {
    ActivationFacts {
        controller: P1,
        timing: None,
        limits: None,
        uses_this_turn: 0,
        uses_this_game: 0,
        permitted_activators: None,
        only_if_met: true,
        is_loyalty: false,
        loyalty_activated_this_turn: false,
        requires_tap_symbol: false,
        is_creature: false,
        has_haste: false,
        controlled_since_turn: 1,
        controller_turn: 5,
        timing_context: sorcery_ctx(),
    }
}

// ---------------------------------------------------------------------------------------------
// rule sets (ACTIVATE prohibitions, CR 602.5, 601.3)
// ---------------------------------------------------------------------------------------------

/// The post-layer environment: two players, fixed player sets only.
pub struct TwoPlayers;

impl PostLayerEnvironment for TwoPlayers {
    fn players(&self) -> Vec<PlayerId> {
        vec![P1, P2]
    }

    fn matches_player(
        &self,
        _selector: &PlayerSelectorAST,
        _controller: PlayerId,
        _source: Option<ObjectId>,
        _candidate: PlayerId,
    ) -> bool {
        false
    }
}

/// A rule set with one `PROHIBITION` entry (`id`) with `params`, affecting `players`.
pub fn prohibition_rules(id: u64, params: Value, players: &[PlayerId]) -> RuleSet {
    let mut reg = PostLayerEffects::new();
    let mut m = RuleModification::new(RuleKind::Prohibition);
    m.params = match params {
        Value::Object(map) => map.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    let effect = RuleEffect {
        source: Some(oid(900 + id)),
        controller: P2,
        timestamp: Timestamp::new(1),
        origin: EffectOrigin::Static { granted_at: None },
        players: PlayerAffected::Fixed(players.iter().copied().collect::<BTreeSet<_>>()),
        modification: m,
    };
    reg.register_rule(eid(id), effect)
        .expect("register a synthetic rule effect");
    build_rule_set(&reg, &TwoPlayers)
}

/// "Abilities of object `source` can't be activated" for P1 (announce module convention).
pub fn activate_prohibition(id: u64, source: u64) -> RuleSet {
    prohibition_rules(id, json!({"action": "ACTIVATE", "object": source}), &[P1])
}

// ---------------------------------------------------------------------------------------------
// the fake host
// ---------------------------------------------------------------------------------------------

/// One object of the fake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Obj {
    pub owner: PlayerId,
    pub controller: PlayerId,
    pub zone: Zone,
    pub tapped: bool,
    pub revealed: bool,
    pub counters: BTreeMap<String, u64>,
    pub mana_value: u64,
    /// A Food (forage, CR 701.61a).
    pub food: bool,
    /// An artifact or creature (waterbend, CR 701.67a).
    pub tapper: bool,
}

impl Obj {
    /// An untapped object owned and controlled by `p` in `zone`.
    pub fn new(p: PlayerId, zone: Zone) -> Obj {
        Obj {
            owner: p,
            controller: p,
            zone,
            tapped: false,
            revealed: false,
            counters: BTreeMap::new(),
            mana_value: 0,
            food: false,
            tapper: false,
        }
    }

    fn counter(&self, kind: &str) -> u64 {
        self.counters.get(kind).copied().unwrap_or(0)
    }
}

/// A toy game state implementing every seam of the activation (Transactional, CastState,
/// PayState, CostHost, ActivateState).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fake {
    pub priority: Option<PlayerId>,
    pub objects: BTreeMap<u64, Obj>,
    pub life: BTreeMap<PlayerId, i64>,
    pub energy: BTreeMap<PlayerId, i64>,
    pub cannot_lose_life: BTreeSet<PlayerId>,
    pub pools: BTreeMap<PlayerId, ManaPool>,
    pub empty_pool: ManaPool,
    /// Selector -> the objects it matches (before the action's own filter).
    pub selectors: Vec<(ObjectSelectorAST, BTreeSet<u64>)>,
    /// The fake PRNG state (an LCG) and the number of draws so far.
    pub rng: u64,
    pub rng_draws: u64,
    /// `apply` / `adjust_resource` refuse everything (a host error).
    pub fail_apply: bool,
    pub fail_adjust: bool,
    /// Every mutating host call, in order.
    pub calls: Vec<String>,
    /// Number of objects moved out of a library (carried by `carry_durable`).
    pub library_moves: u64,
    // CastState
    pub rules: RuleSet,
    pub stack: Vec<ObjectId>,
    pub stack_sources: BTreeMap<u64, u64>,
    pub next_id: u64,
    pub target_slots: Vec<TargetSlotSpec>,
    // ActivateState
    pub facts: ActivationFacts,
    pub basis: CostBasis,
    pub additional: Vec<CostBasis>,
    pub stages: CostStages,
    pub reductions: Vec<ReductionStep>,
    pub uses_turn: BTreeMap<(u64, String), u32>,
    pub uses_game: BTreeMap<(u64, String), u32>,
    pub loyalty_used: BTreeSet<u64>,
    pub record_calls: u32,
    pub histories: BTreeMap<u64, SpellHistory>,
    pub queued_triggers: Vec<u64>,
}

impl Default for Fake {
    fn default() -> Fake {
        Fake::new()
    }
}

impl Fake {
    /// P1 has priority and 20 life, no energy; the source is on the battlefield under P1's
    /// control, untapped; the ability costs nothing (`{0}`); every check passes.
    pub fn new() -> Fake {
        let mut objects = BTreeMap::new();
        objects.insert(SOURCE, Obj::new(P1, Zone::Battlefield));
        let mut life = BTreeMap::new();
        life.insert(P1, 20);
        life.insert(P2, 20);
        let mut energy = BTreeMap::new();
        energy.insert(P1, 0);
        energy.insert(P2, 0);
        let mut pools = BTreeMap::new();
        pools.insert(P1, ManaPool::default());
        Fake {
            priority: Some(P1),
            objects,
            life,
            energy,
            cannot_lose_life: BTreeSet::new(),
            pools,
            empty_pool: ManaPool::default(),
            selectors: Vec::new(),
            rng: 0x5eed,
            rng_draws: 0,
            fail_apply: false,
            fail_adjust: false,
            calls: Vec::new(),
            library_moves: 0,
            rules: RuleSet::default(),
            stack: Vec::new(),
            stack_sources: BTreeMap::new(),
            next_id: FIRST_STACK_ID,
            target_slots: Vec::new(),
            facts: ok_facts(),
            basis: CostBasis::free(Vec::new()),
            additional: Vec::new(),
            stages: CostStages::default(),
            reductions: Vec::new(),
            uses_turn: BTreeMap::new(),
            uses_game: BTreeMap::new(),
            loyalty_used: BTreeSet::new(),
            record_calls: 0,
            histories: BTreeMap::new(),
            queued_triggers: Vec::new(),
        }
    }

    /// Adds (or replaces) object `id`.
    pub fn with_obj(mut self, id: u64, o: Obj) -> Fake {
        self.objects.insert(id, o);
        self
    }

    /// Adds objects `ids` owned and controlled by P1 in `zone`.
    pub fn with_objs(mut self, ids: &[u64], zone: Zone) -> Fake {
        for &id in ids {
            self.objects.insert(id, Obj::new(P1, zone));
        }
        self
    }

    /// Selector `sel(i)` matches `ids`.
    pub fn with_selector(mut self, i: usize, ids: &[u64]) -> Fake {
        self.selectors
            .push((sel(i), ids.iter().copied().collect::<BTreeSet<_>>()));
        self
    }

    /// The activation cost is `{0}` plus `other` (CR 602.2b, 118.5).
    pub fn with_free_cost(mut self, other: Vec<CostAST>) -> Fake {
        self.basis = CostBasis::free(other);
        self
    }

    /// The activation cost is the mana cost `cost` plus `other`.
    pub fn with_mana_cost(mut self, cost: &str, other: Vec<CostAST>) -> Fake {
        self.basis =
            CostBasis::from_mana_cost(Some(&mana(cost)), None, &[], other).expect("a basis");
        self
    }

    pub fn with_units(mut self, units: &[ManaUnit]) -> Fake {
        let pool = self.pools.entry(P1).or_default();
        for u in units {
            pool.add(u.clone());
        }
        self
    }

    pub fn with_facts(mut self, facts: ActivationFacts) -> Fake {
        self.facts = facts;
        self
    }

    /// Sets `n` loyalty counters on the source.
    pub fn with_loyalty(mut self, n: u64) -> Fake {
        self.objects
            .get_mut(&SOURCE)
            .expect("source")
            .counters
            .insert(LOYALTY_KIND.to_owned(), n);
        self
    }

    pub fn obj(&self, id: u64) -> &Obj {
        &self.objects[&id]
    }

    pub fn zone(&self, id: u64) -> Zone {
        self.objects[&id].zone
    }

    pub fn loyalty(&self) -> u64 {
        self.objects[&SOURCE].counter(LOYALTY_KIND)
    }

    pub fn life_of(&self, p: PlayerId) -> i64 {
        self.life.get(&p).copied().unwrap_or(0)
    }

    pub fn energy_of(&self, p: PlayerId) -> i64 {
        self.energy.get(&p).copied().unwrap_or(0)
    }

    pub fn pool_units(&self) -> Vec<ManaUnit> {
        self.mana_pool(P1).units().to_vec()
    }

    /// Whether `action` can be performed on object `id` by `player` now.
    fn action_allows(&self, player: PlayerId, id: u64, action: &CostAction) -> bool {
        let Some(o) = self.objects.get(&id) else {
            return false;
        };
        let on_bf_controlled = o.zone == Zone::Battlefield && o.controller == player;
        match action {
            CostAction::ExileToGraveyard => o.zone == Zone::Exile,
            CostAction::Detach => false, // This fixture has no attachments.
            CostAction::Tap => on_bf_controlled && !o.tapped,
            CostAction::Untap => on_bf_controlled && o.tapped,
            CostAction::Sacrifice | CostAction::ReturnToHand | CostAction::PutCounters { .. } => {
                on_bf_controlled
            }
            CostAction::RemoveCounters { kind, amount } => {
                on_bf_controlled && o.counter(kind) >= *amount
            }
            CostAction::Behold { .. } => {
                on_bf_controlled || (o.zone == Zone::Hand && o.owner == player)
            }
            CostAction::Discard { .. } | CostAction::Reveal => {
                o.zone == Zone::Hand && o.owner == player
            }
            CostAction::PutInLibrary { zone, .. } => {
                o.zone == *zone
                    && if *zone == Zone::Battlefield {
                        on_bf_controlled
                    } else {
                        o.owner == player
                    }
            }
            CostAction::Exile { zone } => o.zone == *zone && o.owner == player,
        }
    }

    fn next_random(&mut self) -> u64 {
        self.rng = self
            .rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.rng_draws += 1;
        self.rng >> 33
    }
}

fn action_label(a: &CostAction) -> String {
    format!("{a:?}")
}

fn res_label(r: CostResource) -> &'static str {
    match r {
        CostResource::Life => "life",
        CostResource::Energy => "energy",
        CostResource::Loyalty => "loyalty",
    }
}

/// The log entry of an `apply` call.
pub fn apply_call(action: &CostAction, ids: &[u64]) -> String {
    format!("apply:{}:{ids:?}", action_label(action))
}

/// The log entry of an `adjust_resource` call.
pub fn adjust_call(res: CostResource, delta: i64) -> String {
    format!("adjust:{}:{delta}", res_label(res))
}

impl Transactional for Fake {
    fn state_hash(&self) -> Digest {
        sha256(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.priority
    }

    /// CR 734.1: moves out of a library are not reversed.
    fn carry_durable(mut restored: Fake, before: &Fake, after: &Fake) -> Fake {
        for (id, b) in &before.objects {
            if let Some(a) = after.objects.get(id)
                && b.zone == Zone::Library
                && a.zone != Zone::Library
                && let Some(r) = restored.objects.get_mut(id)
            {
                r.zone = a.zone;
            }
        }
        restored.library_moves = restored
            .library_moves
            .saturating_add(after.library_moves.saturating_sub(before.library_moves));
        restored
    }
}

impl CostHost for Fake {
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
        player: PlayerId,
        source: ObjectId,
        action: &CostAction,
        selector: Option<&ObjectSelectorAST>,
    ) -> Vec<ObjectId> {
        let base: Vec<u64> = match selector {
            None => match action {
                CostAction::Tap | CostAction::Untap => vec![source.get()],
                CostAction::Exile {
                    zone: Zone::Graveyard,
                } => self.objects.keys().copied().collect(),
                _ => Vec::new(),
            },
            Some(s) => self
                .selectors
                .iter()
                .find(|(k, _)| k == s)
                .map(|(_, ids)| ids.iter().copied().collect())
                .unwrap_or_default(),
        };
        base.into_iter()
            .filter(|&id| self.action_allows(player, id, action))
            .map(oid)
            .collect()
    }

    fn mana_value(&self, object: ObjectId) -> u64 {
        self.objects
            .get(&object.get())
            .map(|o| o.mana_value)
            .unwrap_or(0)
    }

    fn waterbend_tappers(&self, player: PlayerId, _creatures: bool) -> Vec<ObjectId> {
        self.objects
            .iter()
            .filter(|(_, o)| {
                o.tapper && !o.tapped && o.zone == Zone::Battlefield && o.controller == player
            })
            .map(|(id, _)| oid(*id))
            .collect()
    }

    fn foods(&self, player: PlayerId) -> Vec<ObjectId> {
        self.objects
            .iter()
            .filter(|(_, o)| o.food && o.zone == Zone::Battlefield && o.controller == player)
            .map(|(id, _)| oid(*id))
            .collect()
    }

    fn choose_random(
        &mut self,
        _player: PlayerId,
        _source: ObjectId,
        eligible: &[ObjectId],
        count: u64,
    ) -> Vec<ObjectId> {
        let mut pool: Vec<ObjectId> = eligible.to_vec();
        pool.sort();
        pool.dedup();
        let n = usize::try_from(count).unwrap_or(usize::MAX).min(pool.len());
        let mut out = Vec::new();
        for _ in 0..n {
            let r = self.next_random();
            let len = u64::try_from(pool.len()).expect("small");
            let k = usize::try_from(r % len).expect("small");
            out.push(pool.remove(k));
        }
        out.sort();
        self.calls.push(format!(
            "random:{:?}",
            out.iter().map(|o| o.get()).collect::<Vec<_>>()
        ));
        out
    }

    fn resource(&self, player: PlayerId, source: ObjectId, res: CostResource) -> i64 {
        match res {
            CostResource::Life => self.life_of(player),
            CostResource::Energy => self.energy_of(player),
            CostResource::Loyalty => self
                .objects
                .get(&source.get())
                .map(|o| i64::try_from(o.counter(LOYALTY_KIND)).unwrap_or(i64::MAX))
                .unwrap_or(0),
        }
    }

    fn can_lose_life(&self, player: PlayerId) -> bool {
        !self.cannot_lose_life.contains(&player)
    }

    fn apply(
        &mut self,
        player: PlayerId,
        _source: ObjectId,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Result<ManaActivation, PayError> {
        if self.fail_apply {
            return Err(PayError::Unpayable);
        }
        let ids: Vec<u64> = objects.iter().map(|o| o.get()).collect();
        let distinct: BTreeSet<u64> = ids.iter().copied().collect();
        if distinct.len() != ids.len()
            || !ids.iter().all(|&id| self.action_allows(player, id, action))
        {
            return Err(PayError::Unpayable);
        }
        let library_touching = matches!(
            action,
            CostAction::Exile {
                zone: Zone::Library
            }
        );
        if library_touching {
            self.library_moves += u64::try_from(ids.len()).expect("small");
        }
        for &id in &ids {
            let o = self.objects.get_mut(&id).expect("checked");
            match action {
                CostAction::ExileToGraveyard => o.zone = Zone::Graveyard,
                CostAction::Detach => unreachable!("no attached objects"),
                CostAction::Tap => o.tapped = true,
                CostAction::Untap => o.tapped = false,
                CostAction::Sacrifice | CostAction::Discard { .. } => {
                    o.zone = Zone::Graveyard;
                    o.tapped = false;
                }
                CostAction::Exile { .. } => {
                    o.zone = Zone::Exile;
                    o.tapped = false;
                }
                CostAction::RemoveCounters { kind, amount } => {
                    let c = o.counters.entry(kind.clone()).or_insert(0);
                    *c -= *amount;
                }
                CostAction::PutCounters { kind, amount } => {
                    let c = o.counters.entry(kind.clone()).or_insert(0);
                    *c = c.saturating_add(*amount);
                }
                CostAction::PutInLibrary { .. } => {
                    o.zone = Zone::Library;
                    o.tapped = false;
                }
                CostAction::ReturnToHand => {
                    o.zone = Zone::Hand;
                    o.tapped = false;
                }
                CostAction::Behold { exile } => {
                    if o.zone == Zone::Hand {
                        o.revealed = true;
                    }
                    if *exile {
                        o.zone = Zone::Exile;
                    }
                }
                CostAction::Reveal => o.revealed = true,
            }
        }
        self.calls.push(apply_call(action, &ids));
        Ok(ManaActivation { library_touching })
    }

    fn adjust_resource(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        res: CostResource,
        delta: i64,
    ) -> Result<(), PayError> {
        if self.fail_adjust {
            return Err(PayError::Unpayable);
        }
        let cur = self.resource(player, source, res);
        let Some(new) = cur.checked_add(delta) else {
            return Err(PayError::Unpayable);
        };
        match res {
            CostResource::Life => {
                self.life.insert(player, new);
            }
            CostResource::Energy => {
                if new < 0 {
                    return Err(PayError::Unpayable);
                }
                self.energy.insert(player, new);
            }
            CostResource::Loyalty => {
                let Ok(n) = u64::try_from(new) else {
                    return Err(PayError::Unpayable);
                };
                let Some(o) = self.objects.get_mut(&source.get()) else {
                    return Err(PayError::Unpayable);
                };
                o.counters.insert(LOYALTY_KIND.to_owned(), n);
            }
        }
        self.calls.push(adjust_call(res, delta));
        Ok(())
    }
}

impl PayState for Fake {
    fn mana_pool(&self, player: PlayerId) -> &ManaPool {
        self.pools.get(&player).unwrap_or(&self.empty_pool)
    }

    fn mana_pool_mut(&mut self, player: PlayerId) -> &mut ManaPool {
        self.pools.entry(player).or_default()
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
        Err(PayError::Illegal("test: no mana abilities".to_owned()))
    }

    fn cost_is_late(&self, _player: PlayerId, item: &CostAST) -> bool {
        cost_node_is_late(item)
    }

    fn pay_cost_item(
        &mut self,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        // The stack object of an activation is the ability; its cost is paid for its source.
        let source = self
            .stack_sources
            .get(&stack_object.get())
            .copied()
            .map(oid)
            .unwrap_or(stack_object);
        pay_cost_node(self, player, source, item)
    }

    fn pay_life(&mut self, player: PlayerId, amount: u64) -> Result<(), PayError> {
        let a = i64::try_from(amount).map_err(|_| PayError::Unpayable)?;
        if self.life_of(player) < a || !self.can_lose_life(player) {
            return Err(PayError::Unpayable);
        }
        self.life.insert(player, self.life_of(player) - a);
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
        Err(PayError::Illegal("test: no payment methods".to_owned()))
    }

    fn record_cast(&mut self, _player: PlayerId, stack_object: ObjectId, history: SpellHistory) {
        self.histories.insert(stack_object.get(), history);
    }

    fn queue_cast_triggers(&mut self, _player: PlayerId, stack_object: ObjectId) {
        self.queued_triggers.push(stack_object.get());
    }

    fn purpose(&self, _player: PlayerId, _stack_object: ObjectId) -> SpendPurpose {
        SpendPurpose::new(["test.ability"])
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
            ChoiceTarget::Player(p) => p,
            ChoiceTarget::Object(o) => self
                .objects
                .get(&o.get())
                .map(|x| x.controller)
                .unwrap_or(P2),
        }
    }

    fn mode_spec(&self, _req: &CastRequest) -> Option<ModeSpec> {
        None
    }

    fn cost_spec(&self, _req: &CastRequest, _modes: &[u32]) -> CostSpec {
        CostSpec {
            alternative_costs: Vec::new(),
            additional_costs: Vec::new(),
            x_range: None,
            symbol_slots: Vec::new(),
            harmonize_candidates: Vec::new(),
        }
    }

    fn target_slots(
        &self,
        _req: &CastRequest,
        _modes: &[u32],
        _costs: &CostChoice,
    ) -> Vec<TargetSlotSpec> {
        self.target_slots.clone()
    }

    fn division_total(&self, _req: &CastRequest, _proposal: &Proposal) -> Option<u64> {
        None
    }

    fn put_on_stack(&mut self, req: &CastRequest) -> ObjectId {
        let id = self.next_id;
        self.next_id += 1;
        self.stack.push(oid(id));
        self.stack_sources.insert(id, req.object.get());
        oid(id)
    }

    fn source_has_quality(
        &self,
        _req: &CastRequest,
        _stack_object: ObjectId,
        _quality: &str,
    ) -> bool {
        false
    }

    fn prohibition_applies(
        &self,
        _entry: &RuleEntry,
        _req: &CastRequest,
        _stack_object: ObjectId,
        _proposal: &Proposal,
    ) -> bool {
        false
    }

    fn prohibition_could_lapse(&self, _entry: &RuleEntry, _req: &CastRequest) -> bool {
        false
    }
}

impl ActivateState for Fake {
    fn activation_facts(&self, request: &CastRequest) -> ActivationFacts {
        let mut f = self.facts.clone();
        let key = key_of(request);
        f.uses_this_turn = f
            .uses_this_turn
            .saturating_add(self.uses_turn.get(&key).copied().unwrap_or(0));
        f.uses_this_game = f
            .uses_this_game
            .saturating_add(self.uses_game.get(&key).copied().unwrap_or(0));
        f.loyalty_activated_this_turn =
            f.loyalty_activated_this_turn || self.loyalty_used.contains(&request.object.get());
        f
    }

    fn cost_basis(
        &self,
        _request: &CastRequest,
        _stack_object: ObjectId,
        _proposal: &Proposal,
    ) -> CostBasis {
        self.basis.clone()
    }

    fn additional_cost_bases(
        &self,
        _request: &CastRequest,
        _stack_object: ObjectId,
        _proposal: &Proposal,
    ) -> Vec<CostBasis> {
        self.additional.clone()
    }

    fn cost_stages(&self) -> &CostStages {
        &self.stages
    }

    fn reduction_order(
        &self,
        _request: &CastRequest,
        _stack_object: ObjectId,
        _proposal: &Proposal,
    ) -> Vec<ReductionStep> {
        self.reductions.clone()
    }

    fn base_history(
        &self,
        _request: &CastRequest,
        _stack_object: ObjectId,
        _proposal: &Proposal,
    ) -> SpellHistory {
        SpellHistory::default()
    }

    /// S4: counts at commit (CR 601.2i).
    fn record_activation(&mut self, request: &CastRequest, _stack_object: ObjectId) {
        self.record_calls += 1;
        let key = key_of(request);
        *self.uses_turn.entry(key.clone()).or_insert(0) += 1;
        *self.uses_game.entry(key).or_insert(0) += 1;
        if self.facts.is_loyalty {
            self.loyalty_used.insert(request.object.get());
        }
    }
}

fn key_of(request: &CastRequest) -> (u64, String) {
    let id = match &request.kind {
        CastKind::Ability { ability_id } => ability_id.clone(),
        CastKind::Spell { cast_mode, .. } => cast_mode.clone(),
    };
    (request.object.get(), id)
}

// ---------------------------------------------------------------------------------------------
// drivers
// ---------------------------------------------------------------------------------------------

/// What one run of `activate` did, observed on the run's own state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observed {
    pub before: Digest,
    pub after: Digest,
    pub priority_before: Option<PlayerId>,
    pub priority_after: Option<PlayerId>,
    pub record_calls_before: u32,
    /// `Ok` outcome, or the `Interrupt::Error` (captured so the state can be inspected).
    pub outcome: Result<ActivateOutcome, ChoiceError>,
}

pub type Proc = Box<dyn Fn(&mut Fake, &mut ChoiceContext<'_>) -> Result<Observed, Interrupt>>;

/// The session procedure: `activate` on the run's state, with the state observed around it.
pub fn procedure(req: CastRequest) -> Proc {
    Box::new(move |s: &mut Fake, ctx: &mut ChoiceContext<'_>| {
        let before = s.state_hash();
        let priority_before = s.priority_player();
        let record_calls_before = s.record_calls;
        let outcome = match activate(s, ctx, &req) {
            Ok(o) => Ok(o),
            Err(Interrupt::Pending(p)) => return Err(Interrupt::Pending(p)),
            Err(Interrupt::Error(e)) => Err(e),
        };
        Ok(Observed {
            before,
            after: s.state_hash(),
            priority_before,
            priority_after: s.priority_player(),
            record_calls_before,
            outcome,
        })
    })
}

pub type Session = ChoiceSession<Fake, Observed, Proc>;

/// Starts a session on `state` for `req` and answers each pending request in turn (answers
/// left over once the procedure finished are not used).
pub fn drive_req(state: Fake, req: CastRequest, answers: &[ChoiceResponse]) -> Session {
    let mut s = ChoiceSession::start(state, procedure(req)).expect("starts");
    for a in answers {
        let Some(pending) = s.pending() else {
            break;
        };
        let id = pending.request_id;
        s.submit(id, a.clone()).expect("a valid answer");
    }
    s
}

/// [`drive_req`] with the default request.
pub fn drive(state: Fake, answers: &[ChoiceResponse]) -> Session {
    drive_req(state, request(), answers)
}

/// The final state and observation of a finished session.
pub fn done(s: &Session) -> (&Fake, &Observed) {
    match s.status() {
        Status::Done { state, output } => (state, output),
        Status::Pending(r) => panic!("still pending: {:?}", r.payload),
    }
}

/// Runs to completion with `answers` and returns the final state and observation.
pub fn run(state: Fake, answers: &[ChoiceResponse]) -> (Fake, Observed) {
    let s = drive(state, answers);
    let (f, o) = done(&s);
    (f.clone(), o.clone())
}

/// The plain `PAY_MANA_AND_COSTS` answer: pay from the pool, no abilities, no methods.
pub fn pay_plain() -> ChoiceResponse {
    ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: Vec::new(),
        mana_abilities: Vec::new(),
    }
}

/// The outcome, which must be `Ok`.
pub fn outcome(o: &Observed) -> &ActivateOutcome {
    o.outcome.as_ref().expect("activate returned Ok")
}

/// The non-mana `costs_paid` entries of the history recorded for `stack_object` (without
/// `"mana"`, `"life"` and `"method.*"`).
pub fn non_mana_costs_paid(f: &Fake, stack_object: u64) -> Vec<String> {
    f.histories
        .get(&stack_object)
        .expect("a history was recorded")
        .costs_paid
        .iter()
        .filter(|c| *c != "mana" && *c != "life" && !c.starts_with("method."))
        .cloned()
        .collect()
}

/// A simple seeded generator for the deterministic "property" loops (R3; no proptest).
#[derive(Clone, Debug)]
pub struct Gen(pub u64);

impl Gen {
    pub fn draw(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.draw() % n }
    }

    pub fn bool(&mut self) -> bool {
        self.draw() & 1 == 1
    }

    pub fn pick<T: Clone>(&mut self, xs: &[T]) -> T {
        let k =
            usize::try_from(self.below(u64::try_from(xs.len()).expect("small"))).expect("small");
        xs[k].clone()
    }
}
