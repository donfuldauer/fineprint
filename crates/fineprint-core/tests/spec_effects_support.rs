// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared synthetic host and helpers for the `fineprint_core::effects` spec tests
//! (REQ-DSL-010, REQ-DSL-011, REQ-EVENT-001, REQ-CORE-004, REQ-CORE-006). Black-box: written
//! from the work-item brief only, against the pinned public API.
//!
//! Each `spec_effects_*.rs` test file includes this file with `mod spec_effects_support;`; on
//! its own it is an empty test target. Every card here is synthetic and neutrally named (R5).
//!
//! [`Host`] owns the real components (game state with its PRNG, zones, permanents, event
//! state, memories, LKI, knowledge, replacement registry), implements `InterpEnv` over them and
//! `EffectHost::emit` with the real replacement bus (`process_batch`, `sba = false`). It
//! records every batch it is asked to emit, every bus report and every host-seam call, so the
//! tests can assert them. Every run goes through a [`ChoiceSession`], the only source of a
//! `ChoiceContext`.

#![allow(dead_code, unused_imports)]

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::encode::CanonicalEncode;
use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{CardId, EffectId, IdGenerator, ObjectId, PlayerId, Timestamp};
use fineprint_core::choice::{
    ChoiceContext, ChoiceError, ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget,
    Interrupt, PendingChoiceRequest, Status,
};
use fineprint_core::effects::{
    EffectHost, ExileReturn, PlayPermission, Prohibited, execute_damage_instruction,
    execute_zone_instruction,
};
use fineprint_core::events::{
    DamageTarget, EventBatch, EventContext, EventState, ExecutedEvent, GameEvent, History, Outcome,
    ZoneChangeCause,
};
use fineprint_core::interp::{EvalContext, InterpEnv, ObjectView, PlayerStat, Referent};
use fineprint_core::knowledge::Knowledge;
use fineprint_core::memory::{CharacteristicsProvider, LkiStore, Memory, MemoryTable};
use fineprint_core::objects::Characteristics;
use fineprint_core::permanent::Permanents;
use fineprint_core::replacement::{
    Action, BusEventKind, BusInterrupt, BusReport, EventMatcher, ReplacementEffect,
    ReplacementRegistry, process_batch,
};
use fineprint_core::state::GameState;
use fineprint_core::txn::Transactional;
use fineprint_core::zones::{MoveRequest, ZoneId, ZoneKind, Zones, ZonesConfig};
pub use fineprint_dsl::ability::{CostAST, EventSubject};
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
pub use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
pub use fineprint_dsl::effect::{DurationAST, Instruction, Position as DslPosition};
pub use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter,
    ValueExpressionAST, Zone,
};

// ---------------------------------------------------------------------------------------------
// ids
// ---------------------------------------------------------------------------------------------

/// `GameState::new` issues players `1..=player_count` in seat order.
pub const P1: PlayerId = PlayerId::new(1);
pub const P2: PlayerId = PlayerId::new(2);
pub const P3: PlayerId = PlayerId::new(3);

pub const STARTING_LIFE: i64 = 20;

/// Effect ids the host issues start here, far above the ids the tests give their own effects.
pub const HOST_EFFECT_BASE: u64 = 1_000;

pub fn eid(n: u64) -> EffectId {
    EffectId::new(n)
}

// ---------------------------------------------------------------------------------------------
// synthetic cards (R5)
// ---------------------------------------------------------------------------------------------

/// The synthetic card kinds the tests use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    /// `test.creature_<p>_<t>`.
    Creature(i64, i64),
    /// `test.land`.
    Land,
    /// `test.instant_spell`.
    Instant,
    /// `test.artifact`.
    Artifact,
    /// `test.luminary`.
    Luminary,
    /// `test.battle`.
    Battle,
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// The synthetic characteristics of `card`.
pub fn chars_of(card: Card) -> Characteristics {
    let (name, types, pt): (String, &[&str], Option<(i64, i64)>) = match card {
        Card::Creature(p, t) => (
            format!("test.creature_{p}_{t}"),
            &["Creature"],
            Some((p, t)),
        ),
        Card::Land => ("test.land".to_string(), &["Land"], None),
        Card::Instant => ("test.instant_spell".to_string(), &["Instant"], None),
        Card::Artifact => ("test.artifact".to_string(), &["Artifact"], None),
        Card::Luminary => ("test.luminary".to_string(), &["Luminary"], None),
        Card::Battle => ("test.battle".to_string(), &["Battle"], None),
    };
    Characteristics {
        names: set(&[name.as_str()]),
        mana_cost: None,
        color_indicator: None,
        colors: ColorBitmask::NONE,
        supertypes: BTreeSet::new(),
        card_types: set(types),
        subtypes: BTreeSet::new(),
        rules_text: TextTokenStream::default(),
        abilities: Vec::new(),
        power: pt.map(|(p, _)| ValueExpressionAST::Literal(p)),
        toughness: pt.map(|(_, t)| ValueExpressionAST::Literal(t)),
        loyalty: None,
        defense: None,
        hand_modifier: None,
        life_modifier: None,
    }
}

fn literal(v: Option<&ValueExpressionAST>) -> Option<i64> {
    match v {
        Some(ValueExpressionAST::Literal(n)) => Some(*n),
        _ => None,
    }
}

/// A provider snapshot: the characteristics of every object in a zone, by its current id.
#[derive(Clone, Debug, Default)]
pub struct SnapshotProvider {
    by_object: BTreeMap<ObjectId, Characteristics>,
}

impl CharacteristicsProvider for SnapshotProvider {
    fn characteristics(&self, id: ObjectId) -> Option<Characteristics> {
        Some(
            self.by_object
                .get(&id)
                .cloned()
                .unwrap_or_else(|| chars_of(Card::Artifact)),
        )
    }

    fn counters(&self, _id: ObjectId) -> BTreeMap<String, i64> {
        BTreeMap::new()
    }

    fn attached_here(&self, _id: ObjectId) -> Vec<ObjectId> {
        Vec::new()
    }
}

// ---------------------------------------------------------------------------------------------
// recorded host calls
// ---------------------------------------------------------------------------------------------

/// A host-seam call, recorded in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostCall {
    Shuffle(PlayerId),
    Grant {
        object: ObjectId,
        who: PlayerId,
        also_as: Option<String>,
        source: Option<ObjectId>,
        granted_by: PlayerId,
        duration: DurationAST,
    },
    ScheduleReturn {
        object: ObjectId,
        owner: PlayerId,
        return_to: ZoneKind,
        source: Option<ObjectId>,
        face_down: bool,
        duration: DurationAST,
    },
    Expire(EffectId, DurationAST),
    ClearDamage(ObjectId),
    PayUnless {
        payer: PlayerId,
        cost: Vec<CostAST>,
        source: Option<ObjectId>,
    },
    DurationCheck(DurationAST, Option<ObjectId>),
}

/// A prohibition the host reports (mirror of `Prohibited`, comparable and ordered).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ban {
    GainLife(PlayerId),
    LoseLife(PlayerId),
    Draw(PlayerId),
    Sacrifice(ObjectId),
    Discard(PlayerId),
    Counter(ObjectId),
    Regenerate(ObjectId),
    Destroy(ObjectId),
}

fn ban_of(p: &Prohibited) -> Ban {
    match p {
        Prohibited::GainLife(x) => Ban::GainLife(*x),
        Prohibited::LoseLife(x) => Ban::LoseLife(*x),
        Prohibited::Draw(x) => Ban::Draw(*x),
        Prohibited::Sacrifice(x) => Ban::Sacrifice(*x),
        Prohibited::Discard(x) => Ban::Discard(*x),
        Prohibited::Counter(x) => Ban::Counter(*x),
        Prohibited::Regenerate(x) => Ban::Regenerate(*x),
        Prohibited::Destroy(x) => Ban::Destroy(*x),
    }
}

// ---------------------------------------------------------------------------------------------
// the host
// ---------------------------------------------------------------------------------------------

/// The synthetic effect host over the real components.
#[derive(Clone)]
pub struct Host {
    pub game: GameState,
    pub zones: Zones,
    pub ids: IdGenerator<ObjectId>,
    pub permanents: Permanents,
    pub memories: MemoryTable,
    pub lki: LkiStore,
    pub events: EventState,
    pub knowledge: Knowledge,
    pub registry: ReplacementRegistry,
    /// The synthetic definition of every card.
    pub cards: BTreeMap<CardId, Card>,
    next_card: u64,
    next_effect: u64,
    // --- test knobs ---
    pub bans: BTreeSet<Ban>,
    pub duration_ended: bool,
    pub unless_pays: bool,
    // --- recordings ---
    /// Every batch handed to `emit`, in order.
    pub emitted: Vec<EventBatch>,
    /// Every report `emit` returned, in order.
    pub reports: Vec<BusReport>,
    /// Every host-seam call, in order.
    pub calls: Vec<HostCall>,
    /// Every `random_below(n)` call's `n`, in order.
    pub random_calls: Vec<u64>,
}

impl Host {
    /// Two players (P1 active), turn 1.
    pub fn new() -> Host {
        Host::with(2, P1, 0x5EED_0057)
    }

    /// Three players (P1, P2, P3 in seat order), `active` active.
    pub fn three(active: PlayerId) -> Host {
        Host::with(3, active, 0x5EED_0357)
    }

    pub fn with(players: usize, active: PlayerId, seed: u64) -> Host {
        let mut game = GameState::new(seed, players, STARTING_LIFE).expect("valid players");
        game.set_turn_number(1);
        game.set_active_player(Some(active)).expect("known player");
        let ids: Vec<PlayerId> = (1..=players as u64).map(PlayerId::new).collect();
        Host {
            game,
            zones: Zones::new(&ids, ZonesConfig::default()),
            ids: IdGenerator::new(),
            permanents: Permanents::new(),
            memories: MemoryTable::new(),
            lki: LkiStore::new(),
            events: EventState::new(),
            knowledge: Knowledge::new(),
            registry: ReplacementRegistry::new(),
            cards: BTreeMap::new(),
            next_card: 1,
            next_effect: HOST_EFFECT_BASE,
            bans: BTreeSet::new(),
            duration_ended: false,
            unless_pays: false,
            emitted: Vec::new(),
            reports: Vec::new(),
            calls: Vec::new(),
            random_calls: Vec::new(),
        }
    }

    // ----- setup -----

    /// A new `card` object owned by `owner` in the zone of kind `kind` (on top of an ordered
    /// zone); a battlefield object also enters the permanents.
    pub fn add(&mut self, kind: ZoneKind, owner: PlayerId, card: Card) -> ObjectId {
        self.add_controlled(kind, owner, None, card)
    }

    /// As [`Host::add`] with an explicit controller (battlefield or stack only).
    pub fn add_controlled(
        &mut self,
        kind: ZoneKind,
        owner: PlayerId,
        controller: Option<PlayerId>,
        card: Card,
    ) -> ObjectId {
        let cid = CardId::new(self.next_card);
        self.next_card += 1;
        self.cards.insert(cid, card);
        let mut req = MoveRequest::new(kind);
        req.controller = controller;
        let id = self
            .zones
            .create_object(&mut self.ids, cid, owner, req)
            .expect("create succeeds");
        if kind == ZoneKind::Battlefield {
            let turn = self.game.turn().turn_number();
            let ctrl = self.zones.object(id).expect("present").controller;
            self.permanents.enter(id, ctrl, turn).expect("enters");
        }
        id
    }

    /// A library for `owner`, listed top first.
    pub fn library(&mut self, owner: PlayerId, cards: &[Card]) -> Vec<ObjectId> {
        // `add` puts on top, so add bottom first.
        let mut ids: Vec<ObjectId> = cards
            .iter()
            .rev()
            .map(|c| self.add(ZoneKind::Library, owner, *c))
            .collect();
        ids.reverse();
        ids
    }

    /// Changes the synthetic definition behind `object` (e.g. it stops being a creature).
    pub fn redefine(&mut self, object: ObjectId, card: Card) {
        let cid = self.zones.object(object).expect("present").card;
        self.cards.insert(cid, card);
    }

    /// The card behind `object` (current object or LKI).
    pub fn card_of(&self, object: ObjectId) -> CardId {
        match self.zones.object(object) {
            Some(r) => r.card,
            None => self.lki.get(object).expect("lki").card(),
        }
    }

    /// The current object of the card that `object` was.
    pub fn now(&self, object: ObjectId) -> Option<ObjectId> {
        self.zones.object_of_card(self.card_of(object))
    }

    /// Test setup through the plain event layer (no bus, nothing recorded).
    pub fn setup(&mut self, event: GameEvent) {
        let provider = self.provider();
        let mut cx = EventContext {
            game: &mut self.game,
            zones: &mut self.zones,
            ids: &mut self.ids,
            permanents: &mut self.permanents,
            memories: &mut self.memories,
            lki: &mut self.lki,
            events: &mut self.events,
            provider: &provider,
        };
        cx.execute(event).expect("setup event executes");
    }

    /// Test setup: moves `object` to `to` (LKI is captured); returns its new id.
    pub fn setup_move(&mut self, object: ObjectId, to: ZoneKind) -> ObjectId {
        let card = self.card_of(object);
        self.setup(GameEvent::ZoneChange {
            object,
            request: MoveRequest::new(to),
            cause: ZoneChangeCause::Other,
        });
        self.zones.object_of_card(card).expect("moved")
    }

    /// Registers a test effect; panics if it is rejected.
    pub fn register(&mut self, effect: ReplacementEffect) {
        let id = effect.id;
        if let Err(e) = self.registry.add(effect) {
            panic!("effect {id:?} rejected: {e:?}");
        }
    }

    pub fn ban(&mut self, b: Ban) {
        self.bans.insert(b);
    }

    fn provider(&self) -> SnapshotProvider {
        let mut by_object = BTreeMap::new();
        for id in self.zones.all_object_ids() {
            if let Some(r) = self.zones.object(id) {
                let card = self.cards.get(&r.card).copied().unwrap_or(Card::Artifact);
                by_object.insert(id, chars_of(card));
            }
        }
        SnapshotProvider { by_object }
    }

    // ----- reads -----

    pub fn life(&self, p: PlayerId) -> i64 {
        self.game.player(p).expect("known player").life()
    }

    pub fn contents(&self, zone: ZoneId) -> Vec<ObjectId> {
        self.zones.contents(zone)
    }

    /// The cards (not object ids) in `zone`, in zone order.
    pub fn cards_in(&self, zone: ZoneId) -> Vec<CardId> {
        self.contents(zone)
            .iter()
            .map(|id| self.zones.object(*id).expect("present").card)
            .collect()
    }

    /// The zone the card behind `object` is in now.
    pub fn zone_of_card(&self, object: ObjectId) -> Option<ZoneId> {
        self.now(object)
            .and_then(|o| self.zones.object(o))
            .map(|r| r.zone)
    }

    pub fn damage(&self, object: ObjectId) -> i64 {
        self.events.markers().damage(object)
    }

    pub fn tapped(&self, object: ObjectId) -> bool {
        self.permanents
            .get(object)
            .expect("a permanent")
            .status()
            .tapped
    }

    pub fn known_to(&self, object: ObjectId) -> BTreeSet<PlayerId> {
        self.knowledge
            .known_to(&self.zones, object)
            .expect("object in a zone")
    }

    pub fn can_identify(&self, viewer: PlayerId, object: ObjectId) -> bool {
        self.knowledge
            .can_identify(&self.zones, viewer, object)
            .expect("known object and viewer")
    }

    /// Every event handed to `emit`, flattened, in order.
    pub fn emitted_events(&self) -> Vec<GameEvent> {
        self.emitted
            .iter()
            .flat_map(|b| b.events().iter().map(|i| i.event().clone()))
            .collect()
    }

    /// Every executed event of every report, in order.
    pub fn executed(&self) -> Vec<ExecutedEvent> {
        self.reports
            .iter()
            .flat_map(|r| r.executed.iter().flat_map(|b| b.events.iter().cloned()))
            .collect()
    }

    /// The executed game events, in order.
    pub fn executed_events(&self) -> Vec<GameEvent> {
        self.executed()
            .iter()
            .map(|e| e.instance.event().clone())
            .collect()
    }

    /// Every replacement application of every report, in order.
    pub fn applications(&self) -> Vec<EffectId> {
        self.reports
            .iter()
            .flat_map(|r| r.applications.iter().copied())
            .collect()
    }

    /// The `Expire` calls.
    pub fn expired(&self) -> Vec<(EffectId, DurationAST)> {
        self.calls
            .iter()
            .filter_map(|c| match c {
                HostCall::Expire(id, d) => Some((*id, d.clone())),
                _ => None,
            })
            .collect()
    }

    /// The calls of one kind (by a predicate).
    pub fn calls_where(&self, f: impl Fn(&HostCall) -> bool) -> Vec<HostCall> {
        self.calls.iter().filter(|c| f(c)).cloned().collect()
    }

    /// Every object is in exactly one zone and every zone lists only known objects.
    pub fn assert_zones_consistent(&self) {
        let mut seen: BTreeMap<ObjectId, ZoneId> = BTreeMap::new();
        let mut zones = vec![
            ZoneId::Battlefield,
            ZoneId::Stack,
            ZoneId::Exile,
            ZoneId::Command,
        ];
        for p in self.zones.players() {
            zones.push(ZoneId::Library(p));
            zones.push(ZoneId::Hand(p));
            zones.push(ZoneId::Graveyard(p));
        }
        for z in zones {
            for id in self.zones.contents(z) {
                if let Some(prev) = seen.insert(id, z) {
                    panic!("object {id:?} is in {prev:?} and {z:?}");
                }
                let rec = self.zones.object(id).expect("listed object has a record");
                assert_eq!(rec.zone, z, "record zone of {id:?}");
            }
        }
        let all: BTreeSet<ObjectId> = self.zones.all_object_ids().into_iter().collect();
        let listed: BTreeSet<ObjectId> = seen.keys().copied().collect();
        assert_eq!(all, listed, "every object is in exactly one zone");
        let mut cards = BTreeSet::new();
        for id in &all {
            let c = self.zones.object(*id).expect("record").card;
            assert!(cards.insert(c), "card {c:?} has two objects");
        }
    }

    /// Every component in canonical form (plus the recordings, via `Debug`).
    pub fn canonical(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(self.game.state_hash().as_bytes());
        out.extend(self.ids.last_issued().to_le_bytes());
        for part in [
            bytes(&self.zones),
            bytes(&self.permanents),
            bytes(&self.memories),
            bytes(&self.lki),
            bytes(&self.events),
            bytes(&self.knowledge),
            bytes(&self.registry),
            format!(
                "{:?}|{:?}|{:?}|{:?}",
                self.emitted, self.calls, self.random_calls, self.next_effect
            )
            .into_bytes(),
        ] {
            out.extend((part.len() as u64).to_le_bytes());
            out.extend(part);
        }
        out
    }

    pub fn hash(&self) -> Digest {
        sha256(&self.canonical())
    }

    /// The canonical bytes of the game components only (no recordings).
    pub fn world_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(self.game.state_hash().as_bytes());
        for part in [
            bytes(&self.zones),
            bytes(&self.permanents),
            bytes(&self.lki),
            bytes(&self.events),
            bytes(&self.knowledge),
            bytes(&self.registry),
        ] {
            out.extend((part.len() as u64).to_le_bytes());
            out.extend(part);
        }
        out
    }
}

impl Default for Host {
    fn default() -> Host {
        Host::new()
    }
}

/// The canonical bytes of `v`.
pub fn bytes<T: CanonicalEncode + ?Sized>(v: &T) -> Vec<u8> {
    let mut out = Vec::new();
    v.encode_canonical(&mut out);
    out
}

impl Transactional for Host {
    fn state_hash(&self) -> Digest {
        self.hash()
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.game.turn().active_player()
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

/// The DSL zone of a zone kind.
pub fn dsl_zone(kind: ZoneKind) -> Zone {
    match kind {
        ZoneKind::Library => Zone::Library,
        ZoneKind::Hand => Zone::Hand,
        ZoneKind::Battlefield => Zone::Battlefield,
        ZoneKind::Graveyard => Zone::Graveyard,
        ZoneKind::Stack => Zone::Stack,
        ZoneKind::Exile => Zone::Exile,
        ZoneKind::Command => Zone::Command,
    }
}

fn zone_kind(zone: Zone) -> Option<ZoneKind> {
    match zone {
        Zone::Library => Some(ZoneKind::Library),
        Zone::Hand => Some(ZoneKind::Hand),
        Zone::Battlefield => Some(ZoneKind::Battlefield),
        Zone::Graveyard => Some(ZoneKind::Graveyard),
        Zone::Stack => Some(ZoneKind::Stack),
        Zone::Exile => Some(ZoneKind::Exile),
        Zone::Command => Some(ZoneKind::Command),
        Zone::Ante | Zone::OutsideGame => None,
    }
}

impl Host {
    fn view(&self, id: ObjectId) -> Option<ObjectView> {
        let r = self.zones.object(id)?;
        let card = self.cards.get(&r.card).copied().unwrap_or(Card::Artifact);
        let ch = chars_of(card);
        let power = literal(ch.power.as_ref());
        let toughness = literal(ch.toughness.as_ref());
        let mut v = ObjectView::new(id, dsl_zone(r.zone.kind()), r.owner, ch);
        v.controller = r.rules_controller();
        v.power = power;
        v.toughness = toughness;
        v.face_down = r.face_down;
        if r.zone.kind().is_ordered() {
            let pos = self.zones.contents(r.zone).iter().position(|x| *x == id);
            v.zone_position = pos.map_or(0, |p| u32::try_from(p).expect("fits"));
        }
        if let Some(perm) = self.permanents.get(id) {
            v.tapped = perm.status().tapped;
        }
        v.counters = self.events.markers().counters(id);
        Some(v)
    }
}

impl InterpEnv for Host {
    fn players(&self) -> Vec<PlayerId> {
        self.game.turn_order().to_vec()
    }

    fn active_player(&self) -> Option<PlayerId> {
        self.game.turn().active_player()
    }

    fn turn_number(&self) -> u64 {
        self.game.turn().turn_number()
    }

    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        let Some(kind) = zone_kind(zone) else {
            return Vec::new();
        };
        if kind.is_per_player() {
            self.game
                .turn_order()
                .iter()
                .flat_map(|p| self.zones.contents(ZoneId::of(kind, *p)))
                .collect()
        } else {
            self.zones.contents(ZoneId::of(kind, P1))
        }
    }

    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        self.view(id)
    }

    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        let rec = self.lki.get(id)?;
        let ch = rec.characteristics().clone();
        let power = literal(ch.power.as_ref());
        let toughness = literal(ch.toughness.as_ref());
        let mut v = ObjectView::new(id, dsl_zone(rec.zone().kind()), rec.owner(), ch);
        v.controller = rec.controller();
        v.power = power;
        v.toughness = toughness;
        v.face_down = rec.face_down();
        v.counters = rec.counters().clone();
        Some(v)
    }

    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64> {
        let ps = self.game.player(player)?;
        Some(match stat {
            PlayerStat::Life => ps.life(),
            PlayerStat::HandSize => self.zones.len(ZoneId::Hand(player)) as i64,
            PlayerStat::LibrarySize => self.zones.len(ZoneId::Library(player)) as i64,
            PlayerStat::GraveyardSize => self.zones.len(ZoneId::Graveyard(player)) as i64,
            PlayerStat::Counters(k) => ps.counter(k),
            PlayerStat::UnspentMana(_) | PlayerStat::CommandCasts | PlayerStat::LifeAtTurnStart => {
                0
            }
            PlayerStat::Speed => 0,
        })
    }

    fn devotion(&self, _player: PlayerId, _colors: &[String]) -> i64 {
        0
    }

    fn has_max_speed(&self, _player: PlayerId) -> bool {
        false
    }

    fn history(&self) -> &History {
        self.events.history()
    }

    fn attached_to(&self, _object: ObjectId) -> Option<Referent> {
        None
    }

    fn defending_player(&self, _attacker: ObjectId) -> Option<PlayerId> {
        None
    }

    fn memory(&self, object: ObjectId) -> Option<&Memory> {
        self.memories.get(object)
    }

    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        Vec::new()
    }

    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        Vec::new()
    }

    fn mana_spent_to_cast(&self, _spell: ObjectId, _color: Option<&str>) -> i64 {
        0
    }

    fn text_token_value(&self, _source: ObjectId, _token_id: &str) -> Option<String> {
        None
    }
}

impl EffectHost for Host {
    fn zones(&self) -> &Zones {
        &self.zones
    }

    fn knowledge(&self) -> &Knowledge {
        &self.knowledge
    }

    fn knowledge_mut(&mut self) -> &mut Knowledge {
        &mut self.knowledge
    }

    fn emit(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        self.emitted.push(batch.clone());
        let provider = self.provider();
        let mut cx = EventContext {
            game: &mut self.game,
            zones: &mut self.zones,
            ids: &mut self.ids,
            permanents: &mut self.permanents,
            memories: &mut self.memories,
            lki: &mut self.lki,
            events: &mut self.events,
            provider: &provider,
        };
        let report = process_batch(&mut cx, &mut self.registry, &batch, false, choices)
            .map_err(Interrupt::from)?;
        self.reports.push(report.clone());
        Ok(report)
    }

    fn registry_mut(&mut self) -> &mut ReplacementRegistry {
        &mut self.registry
    }

    fn next_effect_id(&mut self) -> EffectId {
        let id = EffectId::new(self.next_effect);
        self.next_effect += 1;
        id
    }

    fn random_below(&mut self, n: u64) -> u64 {
        self.random_calls.push(n);
        if n == 0 {
            return 0;
        }
        self.game.prng_mut().next_u64() % n
    }

    fn shuffle_library(&mut self, player: PlayerId) -> Result<(), ChoiceError> {
        self.calls.push(HostCall::Shuffle(player));
        self.knowledge
            .shuffle_library(&self.zones, player, &[])
            .map_err(|e| ChoiceError::Procedure(format!("test host shuffle: {e:?}")))
    }

    fn prohibited(&self, what: &Prohibited) -> bool {
        self.bans.contains(&ban_of(what))
    }

    fn duration_already_ended(&self, _duration: &DurationAST, _source: Option<ObjectId>) -> bool {
        self.duration_ended
    }

    fn grant_play_permission(
        &mut self,
        grant: PlayPermission,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.calls.push(HostCall::Grant {
            object: grant.object,
            who: grant.who,
            also_as: grant.also_as.clone(),
            source: grant.source,
            granted_by: grant.granted_by,
            duration: duration.clone(),
        });
        Ok(())
    }

    fn schedule_exile_return(
        &mut self,
        ret: ExileReturn,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.calls.push(HostCall::ScheduleReturn {
            object: ret.object,
            owner: ret.owner,
            return_to: ret.return_to,
            source: ret.source,
            face_down: ret.face_down,
            duration: duration.clone(),
        });
        Ok(())
    }

    fn expire_effect(
        &mut self,
        effect: EffectId,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.calls.push(HostCall::Expire(effect, duration.clone()));
        Ok(())
    }

    fn clear_damage_and_remove_from_combat(&mut self, object: ObjectId) -> Result<(), ChoiceError> {
        self.calls.push(HostCall::ClearDamage(object));
        Ok(())
    }

    fn pay_unless_cost(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        self.calls.push(HostCall::PayUnless {
            payer,
            cost: cost.to_vec(),
            source,
        });
        Ok(self.unless_pays)
    }
}

// ---------------------------------------------------------------------------------------------
// running instructions
// ---------------------------------------------------------------------------------------------

/// Which entry point runs the instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Zone,
    Damage,
}

/// A run's output: `Ok(())` or the procedure's error, kept as data.
pub type Out = Result<(), ChoiceError>;

/// The session procedure running `instr` with `ctx` through the `family` entry point.
pub fn procedure(
    family: Family,
    ctx: EvalContext,
    instr: Instruction,
) -> impl Fn(&mut Host, &mut ChoiceContext<'_>) -> Result<Out, Interrupt> + Clone {
    move |h: &mut Host, c: &mut ChoiceContext<'_>| {
        let r = match family {
            Family::Zone => execute_zone_instruction(h, c, &ctx, &instr),
            Family::Damage => execute_damage_instruction(h, c, &ctx, &instr),
        };
        match r {
            Ok(()) => Ok(Ok(())),
            Err(Interrupt::Pending(p)) => Err(Interrupt::Pending(p)),
            Err(Interrupt::Error(e)) => Ok(Err(e)),
        }
    }
}

/// The result of one run driven to completion.
pub struct Run {
    pub before: Host,
    pub after: Host,
    pub requests: Vec<PendingChoiceRequest>,
    pub answers: Vec<ChoiceResponse>,
    pub out: Out,
    pub hash: Digest,
}

impl Run {
    /// Panics unless the run succeeded.
    pub fn ok(self) -> Run {
        if let Err(e) = &self.out {
            panic!("expected success, got {e:?}");
        }
        self
    }

    /// The procedure error message (`ChoiceError::Procedure`); panics otherwise.
    pub fn procedure_error(&self) -> String {
        match &self.out {
            Err(ChoiceError::Procedure(m)) => m.clone(),
            other => panic!("expected a ChoiceError::Procedure, got {other:?}"),
        }
    }

    /// The executed events of this run only.
    pub fn executed_events(&self) -> Vec<GameEvent> {
        let skip = self.before.reports.len();
        self.after.reports[skip..]
            .iter()
            .flat_map(|r| r.executed.iter().flat_map(|b| b.events.iter()))
            .map(|e| e.instance.event().clone())
            .collect()
    }

    /// The executed events (with outcomes) of this run only.
    pub fn executed(&self) -> Vec<ExecutedEvent> {
        let skip = self.before.reports.len();
        self.after.reports[skip..]
            .iter()
            .flat_map(|r| r.executed.iter().flat_map(|b| b.events.iter().cloned()))
            .collect()
    }

    /// The batches emitted by this run only.
    pub fn emitted(&self) -> Vec<EventBatch> {
        self.after.emitted[self.before.emitted.len()..].to_vec()
    }

    /// The events of the batches emitted by this run only, per batch.
    pub fn emitted_events(&self) -> Vec<Vec<GameEvent>> {
        self.emitted()
            .iter()
            .map(|b| b.events().iter().map(|i| i.event().clone()).collect())
            .collect()
    }

    /// The applications of this run only.
    pub fn applications(&self) -> Vec<EffectId> {
        let skip = self.before.reports.len();
        self.after.reports[skip..]
            .iter()
            .flat_map(|r| r.applications.iter().copied())
            .collect()
    }

    /// The host calls of this run only.
    pub fn calls(&self) -> Vec<HostCall> {
        self.after.calls[self.before.calls.len()..].to_vec()
    }

    /// The game components did not change (recordings aside).
    pub fn assert_world_unchanged(&self) {
        assert!(
            self.after.world_bytes() == self.before.world_bytes(),
            "the game state changed"
        );
    }
}

/// The most requests one run may publish.
pub const MAX_REQUESTS: usize = 200;

/// Drives `instr` on `base` to completion, answering the `i`-th request with `answer(i, req)`.
pub fn drive(
    base: Host,
    family: Family,
    ctx: &EvalContext,
    instr: &Instruction,
    mut answer: impl FnMut(usize, &PendingChoiceRequest) -> ChoiceResponse,
) -> Run {
    let before = base.clone();
    let mut session =
        match ChoiceSession::start(base, procedure(family, ctx.clone(), instr.clone())) {
            Ok(s) => s,
            Err(e) => panic!("session start failed: {e:?}"),
        };
    let mut requests = Vec::new();
    while let Some(req) = session.pending().cloned() {
        assert!(requests.len() < MAX_REQUESTS, "too many requests");
        let response = answer(requests.len(), &req);
        if let Err(e) = session.submit(req.request_id, response.clone()) {
            panic!("answer {response:?} to {req:?} rejected: {e:?}");
        }
        requests.push(req);
    }
    let hash = session.state_hash();
    let answers = session.answers().to_vec();
    match session.status() {
        Status::Done { state, output } => Run {
            before,
            after: state.clone(),
            requests,
            answers,
            out: output.clone(),
            hash,
        },
        Status::Pending(_) => unreachable!("loop ends only when done"),
    }
}

/// Runs `instr` expecting no question at all.
pub fn run(base: Host, family: Family, ctx: &EvalContext, instr: &Instruction) -> Run {
    drive(base, family, ctx, instr, |i, req| {
        panic!("unexpected request #{i}: {req:?}")
    })
}

/// Runs `instr`, answering the requests with `answers` in order (exactly that many).
pub fn run_with(
    base: Host,
    family: Family,
    ctx: &EvalContext,
    instr: &Instruction,
    answers: &[ChoiceResponse],
) -> Run {
    let r = drive(base, family, ctx, instr, |i, req| match answers.get(i) {
        Some(a) => a.clone(),
        None => panic!("unexpected request #{i}: {req:?}"),
    });
    assert_eq!(r.requests.len(), answers.len(), "number of requests");
    r
}

/// Runs `instr`, answering every request with its `default_on_timeout`.
pub fn run_defaults(base: Host, family: Family, ctx: &EvalContext, instr: &Instruction) -> Run {
    drive(base, family, ctx, instr, |_, req| {
        req.default_on_timeout.clone()
    })
}

/// Starts a session and returns its first pending request (panics if none).
pub fn first_request(
    base: Host,
    family: Family,
    ctx: &EvalContext,
    instr: &Instruction,
) -> PendingChoiceRequest {
    let s = ChoiceSession::start(base, procedure(family, ctx.clone(), instr.clone()))
        .expect("session starts");
    s.pending().cloned().expect("a pending request")
}

/// The choice-protocol checks of brief item 4. Returns the first request and the final state
/// after checking that (a) the visible state while pending is the base state, (b) `bad` is
/// rejected and leaves the session unchanged, (c) answering `answers` one by one finishes with
/// the same state hash as `ChoiceSession::replay` with the same answers, and (d) the run
/// succeeded.
pub fn protocol_check(
    base: Host,
    family: Family,
    ctx: &EvalContext,
    instr: &Instruction,
    answers: &[ChoiceResponse],
    bad: &ChoiceResponse,
) -> (PendingChoiceRequest, Host) {
    let base_hash = base.hash();
    let proc_ = procedure(family, ctx.clone(), instr.clone());
    let mut session = ChoiceSession::start(base.clone(), proc_.clone()).expect("session starts");
    let first = session
        .pending()
        .cloned()
        .expect("the instruction asks a question");
    // A suspended run changes nothing in the session's base state.
    assert_eq!(
        session.base().hash(),
        base_hash,
        "base changed while pending"
    );
    assert_eq!(session.state_hash(), base_hash, "visible state is the base");
    // An answer outside the bounds is rejected; the session is unchanged.
    let err = session.submit(first.request_id, bad.clone());
    assert!(
        matches!(err, Err(ChoiceError::Invalid { .. })),
        "bad answer {bad:?} must be rejected, got {err:?}"
    );
    assert_eq!(
        session.pending(),
        Some(&first),
        "still pending the same request"
    );
    assert!(session.answers().is_empty());
    for a in answers {
        let id = session.pending().expect("pending").request_id;
        session.submit(id, a.clone()).expect("answer accepted");
    }
    assert!(session.pending().is_none(), "done after the answers");
    let hash_stepwise = session.state_hash();
    let replayed = ChoiceSession::replay(base, proc_, answers).expect("replay succeeds");
    assert!(replayed.pending().is_none());
    assert_eq!(
        replayed.state_hash(),
        hash_stepwise,
        "replay equals stepwise"
    );
    let final_state = match session.status() {
        Status::Done { state, output } => {
            assert_eq!(output, &Ok(()), "the run succeeded");
            state.clone()
        }
        Status::Pending(_) => unreachable!(),
    };
    (first, final_state)
}

// ---------------------------------------------------------------------------------------------
// contexts and AST builders
// ---------------------------------------------------------------------------------------------

/// `EvalContext::new(controller)`.
pub fn ctx(controller: PlayerId) -> EvalContext {
    EvalContext::new(controller)
}

/// A context with a source.
pub fn ctx_src(controller: PlayerId, source: ObjectId) -> EvalContext {
    let mut c = EvalContext::new(controller);
    c.source = Some(source);
    c
}

/// Binds `var` to `referents` in `c`.
pub fn bind(mut c: EvalContext, var: &str, referents: Vec<Referent>) -> EvalContext {
    c.bindings.insert(var.to_string(), referents);
    c
}

pub fn ro(ids: &[ObjectId]) -> Vec<Referent> {
    ids.iter().map(|o| Referent::Object(*o)).collect()
}

pub fn rp(ps: &[PlayerId]) -> Vec<Referent> {
    ps.iter().map(|p| Referent::Player(*p)).collect()
}

pub fn lit(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// `BOUND($var)` as an object selector.
pub fn sel(var: &str) -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::Bound {
        var: var.to_string(),
    })
}

/// `BOUND($var)` as a player selector.
pub fn psel(var: &str) -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::Bound {
        var: var.to_string(),
    })
}

/// `SELF` as an object selector.
pub fn self_sel() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

/// `CONTROLLER` as a player selector.
pub fn you() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::Controller)
}

/// `ALL_PLAYERS`.
pub fn all_players() -> PlayerSelectorAST {
    PlayerSelectorAST::Players(PlayerGroup::AllPlayers)
}

/// A filter selector over `zones` (`None`: the battlefield default) with `predicate`.
pub fn filter(zones: Option<Vec<Zone>>, predicate: Option<PredicateAST>) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones,
        count: None,
        ordering: None,
        predicate: predicate.map(Box::new),
    })
}

/// A plain choice spec of `kind` for `chooser` (every optional member absent).
pub fn spec(chooser: PlayerSelectorAST, kind: ChoiceKind) -> ChoiceSpec {
    ChoiceSpec {
        chooser,
        kind,
        candidates: None,
        min: None,
        max: None,
        up_to: None,
        hidden: None,
        random: None,
        reveal_to: None,
        total: None,
    }
}

/// `{"kind":"UNTIL_END_OF_TURN"}`.
pub fn eot() -> DurationAST {
    DurationAST::UntilEndOfTurn
}

// ---------------------------------------------------------------------------------------------
// answers
// ---------------------------------------------------------------------------------------------

pub fn pick(objects: &[ObjectId]) -> ChoiceResponse {
    ChoiceResponse::SubmitObjectSelection {
        objects: objects.to_vec(),
    }
}

/// The candidates of a `SelectObjectsFromZone` request, sorted.
pub fn candidates(req: &PendingChoiceRequest) -> Vec<ObjectId> {
    match &req.payload {
        ChoicePayload::SelectObjectsFromZone { candidates } => {
            let mut c = candidates.clone();
            c.sort();
            c
        }
        other => panic!("expected a SelectObjectsFromZone payload, got {other:?}"),
    }
}

/// The cards of an `OrderCards` request, sorted.
pub fn order_cards(req: &PendingChoiceRequest) -> Vec<ObjectId> {
    match &req.payload {
        ChoicePayload::OrderCards { cards, .. } => {
            let mut c = cards.clone();
            c.sort();
            c
        }
        other => panic!("expected an OrderCards payload, got {other:?}"),
    }
}

/// An answer to an `OrderCards` request: the request's cards sorted by their position in
/// `preferred` (top first), all in the list of the request's first offered destination.
pub fn order_answer(req: &PendingChoiceRequest, preferred: &[ObjectId]) -> ChoiceResponse {
    use fineprint_core::choice::OrderDestination;
    let ChoicePayload::OrderCards {
        cards,
        destinations,
    } = &req.payload
    else {
        panic!("expected an OrderCards payload, got {req:?}")
    };
    let mut ordered = cards.clone();
    ordered.sort_by_key(|c| preferred.iter().position(|p| p == c).unwrap_or(usize::MAX));
    let (mut top, mut bottom, mut graveyard) = (Vec::new(), Vec::new(), Vec::new());
    match destinations.first() {
        Some(OrderDestination::Bottom) => bottom = ordered,
        Some(OrderDestination::Graveyard) => graveyard = ordered,
        _ => top = ordered,
    }
    ChoiceResponse::SubmitOrdering {
        top,
        bottom,
        graveyard,
    }
}

/// The `(total, recipients)` of a `DivideValue` request.
pub fn division(req: &PendingChoiceRequest) -> (u64, Vec<(ChoiceTarget, u64)>) {
    match &req.payload {
        ChoicePayload::DivideValue { total, recipients } => (*total, recipients.clone()),
        other => panic!("expected a DivideValue payload, got {other:?}"),
    }
}

pub fn divide(assignments: &[(ChoiceTarget, u64)]) -> ChoiceResponse {
    ChoiceResponse::SubmitDivision {
        assignments: assignments.to_vec(),
    }
}

// ---------------------------------------------------------------------------------------------
// events and effects
// ---------------------------------------------------------------------------------------------

/// A test effect `id` of `matcher` and `action`.
pub fn fx(id: u64, matcher: EventMatcher, action: Action) -> ReplacementEffect {
    ReplacementEffect::new(eid(id), matcher, action).with_description(format!("test.effect_{id}"))
}

pub fn m(kind: BusEventKind) -> EventMatcher {
    EventMatcher::new(kind)
}

/// A ZoneChange matcher for the given cause.
pub fn m_cause(cause: ZoneChangeCause) -> EventMatcher {
    EventMatcher {
        cause: Some(cause),
        ..EventMatcher::new(BusEventKind::ZoneChange)
    }
}

pub fn dmg(
    source: Option<ObjectId>,
    ctrl: Option<PlayerId>,
    to: DamageTarget,
    n: i64,
) -> GameEvent {
    GameEvent::Damage {
        source,
        source_controller: ctrl,
        target: to,
        amount: n,
        combat: false,
    }
}

/// The `(object, request, cause)` of every ZoneChange in `events`.
pub fn zone_changes(events: &[GameEvent]) -> Vec<(ObjectId, MoveRequest, ZoneChangeCause)> {
    events
        .iter()
        .filter_map(|e| match e {
            GameEvent::ZoneChange {
                object,
                request,
                cause,
            } => Some((*object, *request, *cause)),
            _ => None,
        })
        .collect()
}

/// Runs `events` as one batch through the real bus on `host` (a test step, not an effect).
pub fn bus(host: Host, events: Vec<GameEvent>) -> (Host, BusReport) {
    let batch = EventBatch::from_events(events);
    let procedure = move |h: &mut Host, c: &mut ChoiceContext<'_>| h.emit(c, batch.clone());
    let s = ChoiceSession::start(host, procedure).expect("bus run");
    match s.status() {
        Status::Done { state, output } => (state.clone(), output.clone()),
        Status::Pending(r) => panic!("unexpected request {r:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// deterministic pseudo-random numbers for property tests (R3: seeded, no system source)
// ---------------------------------------------------------------------------------------------

/// A 64-bit linear congruential generator (Knuth MMIX constants).
#[derive(Clone, Debug)]
pub struct Lcg(u64);

impl Lcg {
    pub fn new(seed: u64) -> Lcg {
        Lcg(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }

    /// A value in `0..n` (n > 0).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// A value in `lo..=hi`.
    pub fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + i64::try_from(self.below(u64::try_from(hi - lo + 1).expect("range"))).expect("fits")
    }

    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        let i = usize::try_from(self.below(items.len() as u64)).expect("fits");
        items[i]
    }
}
