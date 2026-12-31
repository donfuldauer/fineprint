// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared synthetic host and helpers for the counter and token spec tests of
//! `fineprint_core::effects` (REQ-DSL-010, REQ-SUB-001, REQ-SUB-002, REQ-DSL-011,
//! REQ-EVENT-001, REQ-CORE-006). Black-box: written from the work-item brief only, against the
//! pinned public API.
//!
//! `spec_effects_counters.rs` and `spec_effects_tokens.rs` include this file with
//! `mod spec_effects_tokens_support;`; on its own it is an empty test target. Every card here is
//! synthetic and neutrally named (R5); token characteristics come only from the bundled
//! `RulesVocabulary` (CR 111.10) or from test-invented specs named `test.*`.
//!
//! [`Host`] owns the real components (game state with its PRNG, zones, permanents, event
//! state, memories, LKI, knowledge, replacement registry), implements `InterpEnv`,
//! `EffectHost` (whose `emit` runs the real replacement bus, `process_batch`, `sba = false`)
//! and `TokenHost`. It keeps the `TokenSpec` of every token card it registered, the copy
//! exceptions it was given and the subtypes it granted, inside itself so that a cloned base
//! state replays identically. Every run goes through a [`ChoiceSession`].

#![allow(dead_code, unused_imports)]

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::encode::CanonicalEncode;
use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{CardId, EffectId, IdGenerator, ObjectId, PlayerId};
pub use fineprint_core::choice::{
    ChoiceContext, ChoiceError, ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceType,
    Interrupt, PendingChoiceRequest, Status,
};
pub use fineprint_core::effects::{
    EffectHost, ExileReturn, PlayPermission, Prohibited, TokenFaceSpec, TokenHost, TokenSpec,
    ensure_counter_rules, execute_counter_instruction, execute_damage_instruction,
    execute_token_instruction, resolve_rad_counters, token_spec_from_vocabulary,
};
pub use fineprint_core::events::{
    CounterTarget, DamageTarget, EventBatch, EventContext, EventState, GameEvent, History, Outcome,
    ZoneChangeCause,
};
pub use fineprint_core::interp::{EvalContext, InterpEnv, ObjectView, PlayerStat, Referent};
use fineprint_core::knowledge::Knowledge;
use fineprint_core::layers::CopyException;
use fineprint_core::memory::{CharacteristicsProvider, LkiStore, Memory, MemoryTable};
use fineprint_core::objects::Characteristics;
use fineprint_core::permanent::Permanents;
pub use fineprint_core::replacement::{
    Action, BusEventKind, BusReport, EventMatcher, ReplacementEffect, ReplacementRegistry,
    process_batch,
};
use fineprint_core::state::GameState;
use fineprint_core::txn::Transactional;
pub use fineprint_core::zones::{MoveRequest, ZoneId, ZoneKind, Zones, ZonesConfig};
pub use fineprint_dsl::ability::{CostAST, EventSubject};
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
pub use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
pub use fineprint_dsl::effect::{DurationAST, Instruction, TokenSource};
pub use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerAttr, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST,
    SelectorFilter, ValueExpressionAST, Zone,
};
pub use fineprint_dsl::vocab::{PredefinedToken, RulesVocabulary};
pub use serde_json::{Value, json};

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

/// The counter kind of +1/+1 counters.
pub const PLUS: &str = "+1/+1";

pub fn eid(n: u64) -> EffectId {
    EffectId::new(n)
}

/// The bundled rules vocabulary (CR 111.10 tokens, counter kinds).
pub fn vocab() -> &'static RulesVocabulary {
    RulesVocabulary::bundled().expect("the bundled vocabulary loads")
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
    /// `test.sorcery_spell`.
    Sorcery,
    /// `test.artifact`.
    Artifact,
    /// `test.army_<zombie>`: a 1/1 creature with subtype Army (and Zombie when `true`).
    Army(bool),
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// `(name, card types, subtypes, power/toughness)` of a synthetic card.
type SyntheticDef = (
    String,
    &'static [&'static str],
    Vec<String>,
    Option<(i64, i64)>,
);

/// The synthetic definition of `card` in `TokenSpec` form (one face).
pub fn spec_of_card(card: Card) -> TokenSpec {
    let (name, types, subtypes, pt): SyntheticDef = match card {
        Card::Creature(p, t) => (
            format!("test.creature_{p}_{t}"),
            &["Creature"],
            Vec::new(),
            Some((p, t)),
        ),
        Card::Land => ("test.land".to_string(), &["Land"], Vec::new(), None),
        Card::Instant => (
            "test.instant_spell".to_string(),
            &["Instant"],
            Vec::new(),
            None,
        ),
        Card::Sorcery => (
            "test.sorcery_spell".to_string(),
            &["Sorcery"],
            Vec::new(),
            None,
        ),
        Card::Artifact => ("test.artifact".to_string(), &["Artifact"], Vec::new(), None),
        Card::Army(zombie) => (
            format!("test.army_{zombie}"),
            &["Creature"],
            if zombie {
                strings(&["Zombie", "Army"])
            } else {
                strings(&["Army"])
            },
            Some((1, 1)),
        ),
    };
    TokenSpec {
        front: TokenFaceSpec {
            mana_cost: None,
            name,
            colors: Vec::new(),
            supertypes: Vec::new(),
            card_types: strings(types),
            subtypes,
            power: pt.map(|(p, _)| p),
            toughness: pt.map(|(_, t)| t),
            abilities: Vec::new(),
        },
        back: None,
    }
}

/// A test-invented one-face token spec (`test.token_*`, R5).
pub fn test_face(
    name: &str,
    card_types: &[&str],
    subtypes: &[&str],
    pt: Option<(i64, i64)>,
) -> TokenFaceSpec {
    TokenFaceSpec {
        mana_cost: None,
        name: name.to_string(),
        colors: Vec::new(),
        supertypes: Vec::new(),
        card_types: strings(card_types),
        subtypes: strings(subtypes),
        power: pt.map(|(p, _)| p),
        toughness: pt.map(|(_, t)| t),
        abilities: Vec::new(),
    }
}

/// A one-face spec from [`test_face`].
pub fn test_spec(
    name: &str,
    card_types: &[&str],
    subtypes: &[&str],
    pt: Option<(i64, i64)>,
) -> TokenSpec {
    TokenSpec {
        front: test_face(name, card_types, subtypes, pt),
        back: None,
    }
}

fn color_mask(words: &[String]) -> ColorBitmask {
    let mut bits = 0u8;
    for w in words {
        bits |= match w.as_str() {
            "white" => 1,
            "blue" => 2,
            "black" => 4,
            "red" => 8,
            "green" => 16,
            _ => 0,
        };
    }
    ColorBitmask::new(bits).expect("five bits")
}

/// The characteristics of the front face of `spec`, plus `extra_subtypes`.
pub fn chars_of_spec(spec: &TokenSpec, extra_subtypes: &BTreeSet<String>) -> Characteristics {
    let f = &spec.front;
    let mut subtypes: BTreeSet<String> = f.subtypes.iter().cloned().collect();
    subtypes.extend(extra_subtypes.iter().cloned());
    let mut names = BTreeSet::new();
    names.insert(f.name.clone());
    Characteristics {
        names,
        mana_cost: None,
        color_indicator: None,
        colors: color_mask(&f.colors),
        supertypes: f.supertypes.iter().cloned().collect(),
        card_types: f.card_types.iter().cloned().collect(),
        subtypes,
        rules_text: TextTokenStream::default(),
        abilities: Vec::new(),
        power: f.power.map(ValueExpressionAST::Literal),
        toughness: f.toughness.map(ValueExpressionAST::Literal),
        loyalty: None,
        defense: None,
        hand_modifier: None,
        life_modifier: None,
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
                .unwrap_or_else(|| chars_of_spec(&spec_of_card(Card::Artifact), &BTreeSet::new())),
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
// prohibitions
// ---------------------------------------------------------------------------------------------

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

/// One `copy_token_card` call: the source and the exceptions it was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyCall {
    pub source: ObjectId,
    pub exceptions: Vec<CopyException>,
    /// The card issued, if any.
    pub card: Option<CardId>,
}

/// The synthetic effect and token host over the real components.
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
    /// The synthetic definition of every non-token card.
    pub cards: BTreeMap<CardId, Card>,
    /// The `TokenSpec` of every card issued by `register_token_card` / `copy_token_card`.
    pub specs: BTreeMap<CardId, TokenSpec>,
    /// The token definitions `token_definition` finds.
    pub token_defs: BTreeMap<String, TokenSpec>,
    next_card: u64,
    next_effect: u64,
    // --- test knobs ---
    pub bans: BTreeSet<Ban>,
    // --- recordings ---
    /// Every batch handed to `emit`, in order.
    pub emitted: Vec<EventBatch>,
    /// Every report `emit` returned, in order.
    pub reports: Vec<BusReport>,
    /// Every `register_token_card` call's spec and issued card, in order.
    pub registered: Vec<(TokenSpec, CardId)>,
    /// Every `copy_token_card` call, in order.
    pub copies: Vec<CopyCall>,
    /// Every `grant_subtype` call, in order.
    pub granted: Vec<(ObjectId, String)>,
    /// Every `random_below(n)` call's `n`, in order.
    pub random_calls: Vec<u64>,
}

impl Host {
    /// Two players (P1 active), turn 1.
    pub fn new() -> Host {
        Host::with(2, P1, 0x5EED_0058)
    }

    /// Three players (P1, P2, P3 in seat order), `active` active.
    pub fn three(active: PlayerId) -> Host {
        Host::with(3, active, 0x5EED_0358)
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
            specs: BTreeMap::new(),
            token_defs: BTreeMap::new(),
            next_card: 1,
            next_effect: HOST_EFFECT_BASE,
            bans: BTreeSet::new(),
            emitted: Vec::new(),
            reports: Vec::new(),
            registered: Vec::new(),
            copies: Vec::new(),
            granted: Vec::new(),
            random_calls: Vec::new(),
        }
    }

    fn fresh_card(&mut self) -> CardId {
        let cid = CardId::new(self.next_card);
        self.next_card += 1;
        cid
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
        let cid = self.fresh_card();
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

    /// A battlefield creature owned and controlled by `owner`.
    pub fn creature(&mut self, owner: PlayerId) -> ObjectId {
        self.add(ZoneKind::Battlefield, owner, Card::Creature(2, 2))
    }

    /// Test setup: a token of `spec` created by `owner` under `controller` (no bus).
    pub fn add_token(
        &mut self,
        owner: PlayerId,
        controller: Option<PlayerId>,
        spec: TokenSpec,
    ) -> ObjectId {
        let cid = self.fresh_card();
        self.specs.insert(cid, spec);
        self.setup(GameEvent::CreateToken {
            owner,
            card: cid,
            controller,
        });
        self.zones.object_of_card(cid).expect("token created")
    }

    /// A library for `owner`, listed top first.
    pub fn library(&mut self, owner: PlayerId, cards: &[Card]) -> Vec<ObjectId> {
        let mut ids: Vec<ObjectId> = cards
            .iter()
            .rev()
            .map(|c| self.add(ZoneKind::Library, owner, *c))
            .collect();
        ids.reverse();
        ids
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

    /// The zone kind the card behind `object` is in now.
    pub fn zone_kind_of(&self, object: ObjectId) -> Option<ZoneKind> {
        self.now(object)
            .and_then(|o| self.zones.object(o))
            .map(|r| r.zone.kind())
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

    /// Test setup: `n` counters of `kind` on `object` (plain event layer, no rules registered).
    pub fn give(&mut self, object: ObjectId, kind: &str, n: i64) {
        self.setup(GameEvent::AddCounters {
            target: CounterTarget::Object(object),
            kind: kind.to_string(),
            amount: n,
        });
    }

    /// Test setup: `n` counters of `kind` on `player`.
    pub fn give_player(&mut self, player: PlayerId, kind: &str, n: i64) {
        self.setup(GameEvent::AddCounters {
            target: CounterTarget::Player(player),
            kind: kind.to_string(),
            amount: n,
        });
    }

    /// Test setup: taps `object`.
    pub fn tap(&mut self, object: ObjectId) {
        self.setup(GameEvent::Tap { object });
    }

    /// Test setup: moves `object` to `to`; returns its new id.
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

    /// The spec behind a card: a registered token spec or the synthetic definition.
    pub fn spec_of(&self, card: CardId) -> TokenSpec {
        match self.specs.get(&card) {
            Some(s) => s.clone(),
            None => spec_of_card(self.cards.get(&card).copied().unwrap_or(Card::Artifact)),
        }
    }

    /// The subtypes granted to `object`.
    fn granted_to(&self, object: ObjectId) -> BTreeSet<String> {
        self.granted
            .iter()
            .filter(|(o, _)| *o == object)
            .map(|(_, s)| s.clone())
            .collect()
    }

    fn chars_of_object(&self, id: ObjectId, card: CardId) -> Characteristics {
        chars_of_spec(&self.spec_of(card), &self.granted_to(id))
    }

    fn provider(&self) -> SnapshotProvider {
        let mut by_object = BTreeMap::new();
        for id in self.zones.all_object_ids() {
            if let Some(r) = self.zones.object(id) {
                by_object.insert(id, self.chars_of_object(id, r.card));
            }
        }
        SnapshotProvider { by_object }
    }

    // ----- reads -----

    pub fn life(&self, p: PlayerId) -> i64 {
        self.game.player(p).expect("known player").life()
    }

    pub fn counters(&self, object: ObjectId) -> BTreeMap<String, i64> {
        self.events.markers().counters(object)
    }

    pub fn counter(&self, object: ObjectId, kind: &str) -> i64 {
        self.counters(object).get(kind).copied().unwrap_or(0)
    }

    pub fn pcounters(&self, player: PlayerId) -> BTreeMap<String, i64> {
        self.game
            .player(player)
            .expect("known player")
            .counters()
            .iter()
            .filter(|(_, n)| **n != 0)
            .map(|(k, n)| (k.clone(), *n))
            .collect()
    }

    pub fn pcounter(&self, player: PlayerId, kind: &str) -> i64 {
        self.game
            .player(player)
            .expect("known player")
            .counter(kind)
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

    pub fn contents(&self, zone: ZoneId) -> Vec<ObjectId> {
        self.zones.contents(zone)
    }

    pub fn battlefield(&self) -> Vec<ObjectId> {
        self.zones.contents(ZoneId::Battlefield)
    }

    /// The token objects on the battlefield, ascending.
    pub fn tokens(&self) -> Vec<ObjectId> {
        let mut out: Vec<ObjectId> = self
            .battlefield()
            .into_iter()
            .filter(|o| {
                let card = self.zones.object(*o).expect("present").card;
                self.events.markers().is_token(card)
            })
            .collect();
        out.sort();
        out
    }

    /// The owner and controller of `object`.
    pub fn owner_controller(&self, object: ObjectId) -> (PlayerId, Option<PlayerId>) {
        let r = self.zones.object(object).expect("present");
        (r.owner, r.rules_controller())
    }

    /// The `TokenSpec` registered for the card of `object`.
    pub fn token_spec(&self, object: ObjectId) -> TokenSpec {
        let card = self.zones.object(object).expect("present").card;
        self.specs
            .get(&card)
            .cloned()
            .unwrap_or_else(|| panic!("no spec registered for {object:?}"))
    }

    /// The registry effects whose description is `description`.
    pub fn effects_described(&self, description: &str) -> Vec<ReplacementEffect> {
        self.registry
            .ids()
            .into_iter()
            .filter_map(|id| self.registry.get(id).cloned())
            .filter(|e| e.description == description)
            .collect()
    }

    /// The registry effects whose description is `description` and source is `object`.
    pub fn effects_for(&self, description: &str, object: ObjectId) -> usize {
        self.effects_described(description)
            .iter()
            .filter(|e| e.source == Some(object))
            .count()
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
            }
        }
        let all: BTreeSet<ObjectId> = self.zones.all_object_ids().into_iter().collect();
        let listed: BTreeSet<ObjectId> = seen.keys().copied().collect();
        assert_eq!(all, listed, "every object is in exactly one zone");
    }

    /// Every component in canonical form plus the host state and recordings (via `Debug`).
    pub fn canonical(&self) -> Vec<u8> {
        let mut out = self.world_bytes();
        let part = format!(
            "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
            self.specs,
            self.emitted,
            self.registered,
            self.copies,
            self.granted,
            self.random_calls,
            self.next_effect,
            self.next_card
        )
        .into_bytes();
        out.extend((part.len() as u64).to_le_bytes());
        out.extend(part);
        out
    }

    pub fn hash(&self) -> Digest {
        sha256(&self.canonical())
    }

    /// The canonical bytes of the game components only (no host tables, no recordings).
    pub fn world_bytes(&self) -> Vec<u8> {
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
        let ch = self.chars_of_object(id, r.card);
        let spec = self.spec_of(r.card);
        let mut v = ObjectView::new(id, dsl_zone(r.zone.kind()), r.owner, ch);
        v.controller = r.rules_controller();
        v.power = spec.front.power;
        v.toughness = spec.front.toughness;
        v.face_down = r.face_down;
        v.is_token = self.events.markers().is_token(r.card);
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
        let power = match ch.power.as_ref() {
            Some(ValueExpressionAST::Literal(n)) => Some(*n),
            _ => None,
        };
        let toughness = match ch.toughness.as_ref() {
            Some(ValueExpressionAST::Literal(n)) => Some(*n),
            _ => None,
        };
        let mut v = ObjectView::new(id, dsl_zone(rec.zone().kind()), rec.owner(), ch);
        v.controller = rec.controller();
        v.power = power;
        v.toughness = toughness;
        v.face_down = rec.face_down();
        v.is_token = self.events.markers().is_token(rec.card());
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
        self.knowledge
            .shuffle_library(&self.zones, player, &[])
            .map_err(|e| ChoiceError::Procedure(format!("test host shuffle: {e:?}")))
    }

    fn prohibited(&self, what: &Prohibited) -> bool {
        self.bans.contains(&ban_of(what))
    }

    fn duration_already_ended(&self, _duration: &DurationAST, _source: Option<ObjectId>) -> bool {
        false
    }

    fn grant_play_permission(
        &mut self,
        _grant: PlayPermission,
        _duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        Ok(())
    }

    fn schedule_exile_return(
        &mut self,
        _ret: ExileReturn,
        _duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        Ok(())
    }

    fn expire_effect(
        &mut self,
        _effect: EffectId,
        _duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        Ok(())
    }

    fn clear_damage_and_remove_from_combat(
        &mut self,
        _object: ObjectId,
    ) -> Result<(), ChoiceError> {
        Ok(())
    }

    fn pay_unless_cost(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _payer: PlayerId,
        _cost: &[CostAST],
        _source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        Ok(false)
    }
}

impl TokenHost for Host {
    fn vocabulary(&self) -> &RulesVocabulary {
        vocab()
    }

    fn object_counters(&self, object: ObjectId) -> BTreeMap<String, i64> {
        self.events.markers().counters(object)
    }

    fn player_counters(&self, player: PlayerId) -> BTreeMap<String, i64> {
        self.game
            .player(player)
            .map(|p| p.counters().clone())
            .unwrap_or_default()
    }

    fn token_definition(&self, id: &str) -> Option<TokenSpec> {
        self.token_defs.get(id).cloned()
    }

    fn register_token_card(&mut self, spec: &TokenSpec) -> Result<CardId, ChoiceError> {
        let cid = self.fresh_card();
        self.specs.insert(cid, spec.clone());
        self.registered.push((spec.clone(), cid));
        Ok(cid)
    }

    fn copy_token_card(
        &mut self,
        source: ObjectId,
        exceptions: &[CopyException],
    ) -> Result<Option<CardId>, ChoiceError> {
        let Some(rec) = self.zones.object(source) else {
            self.copies.push(CopyCall {
                source,
                exceptions: exceptions.to_vec(),
                card: None,
            });
            return Ok(None);
        };
        let spec = self.spec_of(rec.card);
        let cid = self.fresh_card();
        self.specs.insert(cid, spec);
        self.copies.push(CopyCall {
            source,
            exceptions: exceptions.to_vec(),
            card: Some(cid),
        });
        Ok(Some(cid))
    }

    fn grant_subtype(&mut self, object: ObjectId, subtype: &str) -> Result<(), ChoiceError> {
        self.granted.push((object, subtype.to_string()));
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// running instructions
// ---------------------------------------------------------------------------------------------

/// Which entry point runs the instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// `execute_counter_instruction`.
    Counter,
    /// `execute_token_instruction`.
    Token,
    /// `execute_damage_instruction` (#59; DESTROY).
    Damage,
    /// `resolve_rad_counters` for this player (the instruction is ignored).
    Rad(PlayerId),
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
            Family::Counter => execute_counter_instruction(h, c, &ctx, &instr),
            Family::Token => execute_token_instruction(h, c, &ctx, &instr),
            Family::Damage => execute_damage_instruction(h, c, &ctx, &instr),
            Family::Rad(p) => resolve_rad_counters(h, c, p),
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

    /// The message of the typed work limit (`ChoiceError::WorkLimit`, docs/DECISIONS.md #409);
    /// panics otherwise.
    pub fn work_limit_error(&self) -> String {
        match &self.out {
            Err(ChoiceError::WorkLimit(limit)) => limit.to_string(),
            other => panic!("expected a ChoiceError::WorkLimit, got {other:?}"),
        }
    }

    /// The procedure error message (`ChoiceError::Procedure`); panics otherwise.
    pub fn procedure_error(&self) -> String {
        match &self.out {
            Err(ChoiceError::Procedure(m)) => m.clone(),
            other => panic!("expected a ChoiceError::Procedure, got {other:?}"),
        }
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

    /// The executed events of this run only.
    pub fn executed_events(&self) -> Vec<GameEvent> {
        let skip = self.before.reports.len();
        self.after.reports[skip..]
            .iter()
            .flat_map(|r| r.executed.iter().flat_map(|b| b.events.iter()))
            .map(|e| e.instance.event().clone())
            .collect()
    }

    /// The `copy_token_card` calls of this run only.
    pub fn copies(&self) -> Vec<CopyCall> {
        self.after.copies[self.before.copies.len()..].to_vec()
    }

    /// The `register_token_card` calls of this run only.
    pub fn registered(&self) -> Vec<(TokenSpec, CardId)> {
        self.after.registered[self.before.registered.len()..].to_vec()
    }

    /// The `grant_subtype` calls of this run only.
    pub fn granted(&self) -> Vec<(ObjectId, String)> {
        self.after.granted[self.before.granted.len()..].to_vec()
    }

    /// The tokens on the battlefield after the run that were not there before, ascending.
    pub fn new_tokens(&self) -> Vec<ObjectId> {
        let before: BTreeSet<ObjectId> = self.before.tokens().into_iter().collect();
        self.after
            .tokens()
            .into_iter()
            .filter(|o| !before.contains(o))
            .collect()
    }

    /// The game components did not change (recordings and host tables aside).
    pub fn assert_world_unchanged(&self) {
        assert!(
            self.after.world_bytes() == self.before.world_bytes(),
            "the game state changed"
        );
    }

    /// Nothing at all changed: game components, host tables and recordings.
    pub fn assert_nothing_changed(&self) {
        assert_eq!(
            self.after.hash(),
            self.before.hash(),
            "the host state changed: emitted {:?}, registered {:?}, copies {:?}",
            self.emitted_events(),
            self.registered(),
            self.copies()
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

/// REQ-CORE-006: runs `instr` from scratch answering `answers` one by one, checks that the base
/// state is unchanged while the first question is pending, then replays the same answers with
/// `ChoiceSession::replay` and checks both end with the same state hash. Returns the stepwise
/// run.
pub fn replay_check(
    base: Host,
    family: Family,
    ctx: &EvalContext,
    instr: &Instruction,
    answers: &[ChoiceResponse],
) -> Run {
    let base_hash = base.hash();
    let proc_ = procedure(family, ctx.clone(), instr.clone());
    let session = ChoiceSession::start(base.clone(), proc_.clone()).expect("session starts");
    if session.pending().is_some() {
        // Interrupt::Pending leaves the base state unchanged (nothing emitted before asking).
        assert_eq!(
            session.base().hash(),
            base_hash,
            "base changed while pending"
        );
        assert_eq!(session.state_hash(), base_hash, "visible state is the base");
    }
    let stepwise = run_with(base.clone(), family, ctx, instr, answers);
    let replayed = ChoiceSession::replay(base, proc_, answers).expect("replay succeeds");
    assert!(replayed.pending().is_none(), "replay finished");
    assert_eq!(
        replayed.state_hash(),
        stepwise.hash,
        "resumed-from-answers equals from-scratch"
    );
    stepwise
}

// ---------------------------------------------------------------------------------------------
// contexts and AST builders
// ---------------------------------------------------------------------------------------------

/// `EvalContext::new(controller)`.
pub fn ctx(controller: PlayerId) -> EvalContext {
    EvalContext::new(controller)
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

/// `CONTROLLER` as a player selector.
pub fn you() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::Controller)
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

/// Whether `req` is an OBJECTS selection.
pub fn is_objects(req: &PendingChoiceRequest) -> bool {
    matches!(req.payload, ChoicePayload::SelectObjectsFromZone { .. })
}

/// An inline JSON object (a `Value::Object`) as the opaque map the DSL carries.
pub fn obj(v: Value) -> BTreeMap<String, Value> {
    match v {
        Value::Object(m) => m.into_iter().collect(),
        other => panic!("expected a JSON object, got {other}"),
    }
}

/// A test effect `id` of `matcher` and `action`.
pub fn fx(id: u64, matcher: EventMatcher, action: Action) -> ReplacementEffect {
    ReplacementEffect::new(eid(id), matcher, action).with_description(format!("test.effect_{id}"))
}

pub fn m(kind: BusEventKind) -> EventMatcher {
    EventMatcher::new(kind)
}

pub fn dmg(to: ObjectId, n: i64) -> GameEvent {
    GameEvent::Damage {
        source: None,
        source_controller: None,
        target: DamageTarget::Object(to),
        amount: n,
        combat: false,
    }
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

/// Every `AddCounters` of `events` as `(target, kind, amount)`.
pub fn adds(events: &[GameEvent]) -> Vec<(CounterTarget, String, i64)> {
    events
        .iter()
        .filter_map(|e| match e {
            GameEvent::AddCounters {
                target,
                kind,
                amount,
            } => Some((*target, kind.clone(), *amount)),
            _ => None,
        })
        .collect()
}

/// Every `RemoveCounters` of `events` as `(target, kind, amount)`.
pub fn removes(events: &[GameEvent]) -> Vec<(CounterTarget, String, i64)> {
    events
        .iter()
        .filter_map(|e| match e {
            GameEvent::RemoveCounters {
                target,
                kind,
                amount,
            } => Some((*target, kind.clone(), *amount)),
            _ => None,
        })
        .collect()
}

/// Every `CreateToken` of `events` as `(owner, controller)`.
pub fn creates(events: &[GameEvent]) -> Vec<(PlayerId, Option<PlayerId>)> {
    events
        .iter()
        .filter_map(|e| match e {
            GameEvent::CreateToken {
                owner, controller, ..
            } => Some((*owner, *controller)),
            _ => None,
        })
        .collect()
}

pub fn ot(o: ObjectId) -> CounterTarget {
    CounterTarget::Object(o)
}

pub fn pt(p: PlayerId) -> CounterTarget {
    CounterTarget::Player(p)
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

    pub fn coin(&mut self) -> bool {
        self.below(2) == 1
    }

    pub fn pick<T: Clone>(&mut self, items: &[T]) -> T {
        let i = usize::try_from(self.below(items.len() as u64)).expect("fits");
        items[i].clone()
    }
}
