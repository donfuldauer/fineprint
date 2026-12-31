// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the zone family of effect instructions (REQ-DSL-010, REQ-DSL-011,
// REQ-EVENT-001, REQ-CORE-004, REQ-CORE-006): DRAW, MILL, DISCARD, MOVE, SEARCH_LIBRARY, SHUFFLE,
// REVEAL, LOOK_AT, PUT_ON_TOP_OR_BOTTOM, EXILE_UNTIL, PLAY_PERMISSION_GRANT. The test host
// (`Host`, shared with damage_tests.rs) implements `EffectHost` over the real GameState, Zones,
// Permanents, EventState, MemoryTable, LkiStore, Knowledge and ReplacementRegistry, and its
// `emit` runs the real `replacement::process_batch`. Synthetic cards only (`test.*` names).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::encode::encode_to_vec;
use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{CardId, EffectId, IdGenerator, ObjectId, PlayerId};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::{DurationAST, Instruction, Position as DslPosition};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter,
    ValueExpressionAST, Zone,
};

use super::*;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceReason, ChoiceResponse, ChoiceSession, ChoiceType, Generated,
    Interrupt, PendingChoiceRequest, ResolvedCandidates, ResolvedChoice, Status, generate_request,
};
use crate::events::{EventBatch, EventContext, EventState, GameEvent, History, ZoneChangeCause};
use crate::interp::{EvalContext, InterpEnv, ObjectView, PlayerStat, Referent};
use crate::knowledge::Knowledge;
use crate::memory::{CharacteristicsProvider, LkiStore, Memory, MemoryTable};
use crate::objects::Characteristics;
use crate::permanent::Permanents;
use crate::replacement::{
    Action, BusEventKind, BusReport, EventMatcher, Modification, ReplacementEffect,
    ReplacementRegistry, Shield, process_batch,
};
use crate::state::GameState;
use crate::txn::Transactional;
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind, Zones, ZonesConfig};

// ---------------------------------------------------------------------------------------------
// Synthetic card table and the test host
// ---------------------------------------------------------------------------------------------

pub(super) fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

/// A synthetic card definition (R5: neutral `test.*` names only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Def {
    pub(super) name: String,
    pub(super) types: Vec<String>,
    pub(super) power: Option<i64>,
    pub(super) toughness: Option<i64>,
}

impl Def {
    pub(super) fn characteristics(&self) -> Characteristics {
        Characteristics {
            names: BTreeSet::from([self.name.clone()]),
            mana_cost: None,
            color_indicator: None,
            colors: ColorBitmask::NONE,
            supertypes: BTreeSet::new(),
            card_types: self.types.iter().cloned().collect(),
            subtypes: BTreeSet::new(),
            rules_text: TextTokenStream::default(),
            abilities: Vec::new(),
            power: self.power.map(ValueExpressionAST::Literal),
            toughness: self.toughness.map(ValueExpressionAST::Literal),
            loyalty: None,
            defense: None,
            hand_modifier: None,
            life_modifier: None,
        }
    }
}

/// The characteristics snapshot the bus uses for LKI capture.
struct SnapProvider {
    zones: Zones,
    cards: BTreeMap<CardId, Def>,
}

impl CharacteristicsProvider for SnapProvider {
    fn characteristics(&self, id: ObjectId) -> Option<Characteristics> {
        let card = self.zones.object(id)?.card;
        self.cards.get(&card).map(Def::characteristics)
    }
}

fn zone_of(z: ZoneId) -> Zone {
    match z.kind() {
        ZoneKind::Library => Zone::Library,
        ZoneKind::Hand => Zone::Hand,
        ZoneKind::Battlefield => Zone::Battlefield,
        ZoneKind::Graveyard => Zone::Graveyard,
        ZoneKind::Stack => Zone::Stack,
        ZoneKind::Exile => Zone::Exile,
        ZoneKind::Command => Zone::Command,
    }
}

fn literal(c: &Option<ValueExpressionAST>) -> Option<i64> {
    match c {
        Some(ValueExpressionAST::Literal(n)) => Some(*n),
        _ => None,
    }
}

/// The real components plus the host-side records the tests inspect.
#[derive(Clone, Debug)]
pub(super) struct Host {
    pub(super) game: GameState,
    pub(super) zones: Zones,
    pub(super) ids: IdGenerator<ObjectId>,
    pub(super) permanents: Permanents,
    pub(super) memories: MemoryTable,
    pub(super) lki: LkiStore,
    pub(super) events: EventState,
    pub(super) registry: ReplacementRegistry,
    pub(super) knowledge: Knowledge,
    pub(super) cards: BTreeMap<CardId, Def>,
    pub(super) next_card: u64,
    pub(super) next_effect: u64,
    pub(super) prohibited: BTreeSet<Prohibited>,
    pub(super) ended: bool,
    /// Every batch submitted to `emit`, in order.
    pub(super) submitted: Vec<EventBatch>,
    pub(super) grants: Vec<(PlayPermission, DurationAST)>,
    pub(super) returns: Vec<(ExileReturn, DurationAST)>,
    pub(super) expiries: Vec<(EffectId, DurationAST)>,
    pub(super) cleaned: Vec<ObjectId>,
    pub(super) shuffles: Vec<PlayerId>,
    pub(super) random_calls: Vec<u64>,
    pub(super) unless_asks: Vec<PlayerId>,
    /// Cardless stack objects (abilities, CR 113.9) the interpreter sees but the zones do not.
    pub(super) abilities: BTreeMap<ObjectId, ObjectView>,
}

impl Host {
    /// `n` players at 20 life, turn 1, player `active` active, PRNG seed `seed`.
    pub(super) fn with(n: usize, active: u64, seed: u64) -> Host {
        let mut game = GameState::new(seed, n, 20).unwrap();
        game.set_turn_number(1);
        game.set_active_player(Some(p(active))).unwrap();
        let players: Vec<PlayerId> = game.turn_order().to_vec();
        Host {
            game,
            zones: Zones::new(&players, ZonesConfig::default()),
            ids: IdGenerator::new(),
            permanents: Permanents::new(),
            memories: MemoryTable::new(),
            lki: LkiStore::new(),
            events: EventState::new(),
            registry: ReplacementRegistry::new(),
            knowledge: Knowledge::new(),
            cards: BTreeMap::new(),
            next_card: 100,
            next_effect: 1000,
            prohibited: BTreeSet::new(),
            ended: false,
            submitted: Vec::new(),
            grants: Vec::new(),
            returns: Vec::new(),
            expiries: Vec::new(),
            cleaned: Vec::new(),
            shuffles: Vec::new(),
            random_calls: Vec::new(),
            unless_asks: Vec::new(),
            abilities: BTreeMap::new(),
        }
    }

    /// Two players, player 1 active.
    pub(super) fn new() -> Host {
        Host::with(2, 1, 7)
    }

    /// A new synthetic object in a zone of `kind` (bottom of an ordered zone); on the
    /// battlefield and the stack it is controlled by `controller`.
    pub(super) fn create_full(
        &mut self,
        owner: u64,
        controller: u64,
        kind: ZoneKind,
        types: &[&str],
        pt: Option<(i64, i64)>,
    ) -> ObjectId {
        self.next_card += 1;
        let card = CardId::new(self.next_card);
        self.cards.insert(
            card,
            Def {
                name: format!("test.card_{}", self.next_card),
                types: types.iter().map(|s| (*s).to_owned()).collect(),
                power: pt.map(|(pw, _)| pw),
                toughness: pt.map(|(_, t)| t),
            },
        );
        let mut req = MoveRequest::new(kind);
        req.position = Position::Bottom;
        if matches!(kind, ZoneKind::Battlefield | ZoneKind::Stack) {
            req.controller = Some(p(controller));
        }
        let id = self
            .zones
            .create_object(&mut self.ids, card, p(owner), req)
            .unwrap();
        if kind == ZoneKind::Battlefield {
            self.permanents.enter(id, p(controller), 1).unwrap();
        }
        id
    }

    /// A synthetic non-permanent card (`test.card_*`) in a zone.
    pub(super) fn card(&mut self, owner: u64, kind: ZoneKind) -> ObjectId {
        self.create_full(owner, owner, kind, &["Sorcery"], None)
    }

    /// A synthetic creature `power`/`toughness` on the battlefield.
    pub(super) fn creature(&mut self, controller: u64, power: i64, toughness: i64) -> ObjectId {
        self.create_full(
            controller,
            controller,
            ZoneKind::Battlefield,
            &["Creature"],
            Some((power, toughness)),
        )
    }

    /// Executes `event` directly (no bus), for setup.
    pub(super) fn setup(&mut self, event: GameEvent) {
        let provider = SnapProvider {
            zones: self.zones.clone(),
            cards: self.cards.clone(),
        };
        let mut ctx = EventContext {
            game: &mut self.game,
            zones: &mut self.zones,
            ids: &mut self.ids,
            permanents: &mut self.permanents,
            memories: &mut self.memories,
            lki: &mut self.lki,
            events: &mut self.events,
            provider: &provider,
        };
        ctx.execute(event).unwrap();
    }

    pub(super) fn add(&mut self, effect: ReplacementEffect) {
        self.registry.add(effect).unwrap();
    }

    pub(super) fn life(&self, n: u64) -> i64 {
        self.game.player(p(n)).unwrap().life()
    }

    pub(super) fn zone(&self, z: ZoneId) -> Vec<ObjectId> {
        self.zones.contents(z)
    }

    pub(super) fn card_of(&self, id: ObjectId) -> CardId {
        self.zones.object(id).unwrap().card
    }

    /// The current object of a card, if any.
    pub(super) fn now(&self, card: CardId) -> Option<ObjectId> {
        self.zones.object_of_card(card)
    }

    /// The zone the card is in now.
    pub(super) fn where_is(&self, card: CardId) -> Option<ZoneId> {
        self.now(card)
            .and_then(|id| self.zones.object(id))
            .map(|r| r.zone)
    }

    /// Every submitted event, flattened, in submission order.
    pub(super) fn submitted_events(&self) -> Vec<GameEvent> {
        self.submitted
            .iter()
            .flat_map(|b| b.events().iter().map(|i| i.event().clone()))
            .collect()
    }

    fn view(&self, id: ObjectId) -> Option<ObjectView> {
        if let Some(v) = self.abilities.get(&id) {
            return Some(v.clone());
        }
        let r = self.zones.object(id)?;
        let def = self.cards.get(&r.card)?;
        let mut v = ObjectView::new(id, zone_of(r.zone), r.owner, def.characteristics());
        v.controller = r.rules_controller();
        v.power = def.power;
        v.toughness = def.toughness;
        v.face_down = r.face_down;
        v.tapped = self.permanents.get(id).is_some_and(|pm| pm.status().tapped);
        Some(v)
    }
}

impl Transactional for Host {
    fn state_hash(&self) -> Digest {
        let mut bytes = encode_to_vec(&self.game.state_hash());
        bytes.extend(encode_to_vec(&self.zones));
        bytes.extend(encode_to_vec(&self.permanents));
        bytes.extend(encode_to_vec(&self.memories));
        bytes.extend(encode_to_vec(&self.lki));
        bytes.extend(encode_to_vec(&self.events));
        bytes.extend(encode_to_vec(&self.registry));
        bytes.extend(encode_to_vec(&self.knowledge));
        bytes.extend(
            format!(
                "{:?}",
                (
                    &self.grants,
                    &self.returns,
                    &self.expiries,
                    &self.cleaned,
                    &self.shuffles,
                    &self.random_calls,
                    &self.unless_asks,
                    &self.submitted,
                )
            )
            .into_bytes(),
        );
        leaf_digest(&bytes)
    }

    fn priority_player(&self) -> Option<PlayerId> {
        None
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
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
        let players = self.players();
        let zones: Vec<ZoneId> = match zone {
            Zone::Library => players.iter().map(|q| ZoneId::Library(*q)).collect(),
            Zone::Hand => players.iter().map(|q| ZoneId::Hand(*q)).collect(),
            Zone::Graveyard => players.iter().map(|q| ZoneId::Graveyard(*q)).collect(),
            Zone::Battlefield => vec![ZoneId::Battlefield],
            Zone::Stack => vec![ZoneId::Stack],
            Zone::Exile => vec![ZoneId::Exile],
            Zone::Command => vec![ZoneId::Command],
            Zone::Ante | Zone::OutsideGame => Vec::new(),
        };
        let mut out: Vec<ObjectId> = zones
            .into_iter()
            .flat_map(|z| self.zones.contents(z))
            .collect();
        if zone == Zone::Stack {
            out.extend(self.abilities.keys().copied());
        }
        out
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        self.view(id)
    }
    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        let r = self.lki.get(id)?;
        let c = r.characteristics().clone();
        let mut v = ObjectView::new(id, zone_of(r.zone()), r.owner(), c.clone());
        v.controller = r.controller();
        v.power = literal(&c.power);
        v.toughness = literal(&c.toughness);
        Some(v)
    }
    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64> {
        let pl = self.game.player(player)?;
        let len = |z: ZoneId| i64::try_from(self.zones.len(z)).unwrap();
        Some(match stat {
            PlayerStat::Life => pl.life(),
            PlayerStat::HandSize => len(ZoneId::Hand(player)),
            PlayerStat::LibrarySize => len(ZoneId::Library(player)),
            PlayerStat::GraveyardSize => len(ZoneId::Graveyard(player)),
            PlayerStat::Speed
            | PlayerStat::Counters(_)
            | PlayerStat::UnspentMana(_)
            | PlayerStat::CommandCasts
            | PlayerStat::LifeAtTurnStart => 0,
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
    fn memory(&self, _object: ObjectId) -> Option<&Memory> {
        None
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
        self.submitted.push(batch.clone());
        let provider = SnapProvider {
            zones: self.zones.clone(),
            cards: self.cards.clone(),
        };
        let mut ctx = EventContext {
            game: &mut self.game,
            zones: &mut self.zones,
            ids: &mut self.ids,
            permanents: &mut self.permanents,
            memories: &mut self.memories,
            lki: &mut self.lki,
            events: &mut self.events,
            provider: &provider,
        };
        process_batch(&mut ctx, &mut self.registry, &batch, false, choices).map_err(Interrupt::from)
    }
    fn registry_mut(&mut self) -> &mut ReplacementRegistry {
        &mut self.registry
    }
    fn next_effect_id(&mut self) -> EffectId {
        self.next_effect += 1;
        EffectId::new(self.next_effect)
    }
    fn random_below(&mut self, n: u64) -> u64 {
        self.random_calls.push(n);
        self.game.prng_mut().next_bounded(n).unwrap_or(0)
    }
    fn shuffle_library(&mut self, player: PlayerId) -> Result<(), ChoiceError> {
        self.shuffles.push(player);
        let mut cards = self.zones.contents(ZoneId::Library(player));
        self.game.prng_mut().shuffle(&mut cards);
        for id in cards {
            let req = MoveRequest {
                position: Position::Bottom,
                ..MoveRequest::new(ZoneKind::Library)
            };
            self.zones
                .move_object(&mut self.ids, id, req)
                .map_err(|e| ChoiceError::Procedure(format!("{e:?}")))?;
        }
        self.knowledge
            .shuffle_library(&self.zones, player, &[])
            .map_err(|e| ChoiceError::Procedure(format!("{e:?}")))
    }
    fn prohibited(&self, what: &Prohibited) -> bool {
        self.prohibited.contains(what)
    }
    fn duration_already_ended(&self, _duration: &DurationAST, _source: Option<ObjectId>) -> bool {
        self.ended
    }
    fn grant_play_permission(
        &mut self,
        grant: PlayPermission,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.grants.push((grant, duration.clone()));
        Ok(())
    }
    fn schedule_exile_return(
        &mut self,
        ret: ExileReturn,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.returns.push((ret, duration.clone()));
        Ok(())
    }
    fn expire_effect(
        &mut self,
        effect: EffectId,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.expiries.push((effect, duration.clone()));
        Ok(())
    }
    fn clear_damage_and_remove_from_combat(&mut self, object: ObjectId) -> Result<(), ChoiceError> {
        self.cleaned.push(object);
        Ok(())
    }
    fn pay_unless_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        _cost: &[CostAST],
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        self.unless_asks.push(payer);
        let spec = ChoiceSpec::new(
            PlayerSelectorAST::Ref(ReferenceAST::Controller),
            ChoiceKind::YesNo,
        );
        let resolved = ResolvedChoice {
            chooser: payer,
            candidates: ResolvedCandidates::None,
            min: 1,
            max: 1,
            reveal_to: Vec::new(),
            division: None,
            default: None,
            reason: ChoiceReason {
                cr: "CR 118.12a".to_owned(),
                source,
            },
        };
        let Generated::Ask(req) = generate_request(choices.next_request_id(), &spec, resolved)?
        else {
            unreachable!("not random")
        };
        Ok(choices.ask(req)? == ChoiceResponse::Yes)
    }
}

// ---------------------------------------------------------------------------------------------
// Drivers and AST helpers
// ---------------------------------------------------------------------------------------------

/// The entry function under test.
pub(super) type Exec =
    fn(&mut Host, &mut ChoiceContext<'_>, &EvalContext, &Instruction) -> Result<(), Interrupt>;

pub(super) fn zone_exec(
    h: &mut Host,
    ch: &mut ChoiceContext<'_>,
    c: &EvalContext,
    i: &Instruction,
) -> Result<(), Interrupt> {
    execute_zone_instruction(h, ch, c, i)
}

pub(super) fn damage_exec(
    h: &mut Host,
    ch: &mut ChoiceContext<'_>,
    c: &EvalContext,
    i: &Instruction,
) -> Result<(), Interrupt> {
    execute_damage_instruction(h, ch, c, i)
}

/// The result of a session run.
#[derive(Debug)]
pub(super) enum Run {
    Done(Box<Host>, Digest),
    Pending(Box<PendingChoiceRequest>),
    Failed(ChoiceError),
}

impl Run {
    pub(super) fn done(self) -> Host {
        match self {
            Run::Done(h, _) => *h,
            other => panic!("expected done, got {other:?}"),
        }
    }
    pub(super) fn hash(&self) -> Digest {
        match self {
            Run::Done(_, d) => *d,
            other => panic!("expected done, got {other:?}"),
        }
    }
    pub(super) fn pending(self) -> PendingChoiceRequest {
        match self {
            Run::Pending(r) => *r,
            other => panic!("expected pending, got {other:?}"),
        }
    }
}

/// Runs `ins` through a `ChoiceSession` replay with `answers`.
pub(super) fn run_with(
    exec: Exec,
    host: &Host,
    ctx: &EvalContext,
    ins: &Instruction,
    answers: &[ChoiceResponse],
) -> Run {
    let c = ctx.clone();
    let i = ins.clone();
    let proc = move |h: &mut Host, ch: &mut ChoiceContext<'_>| exec(h, ch, &c, &i);
    match ChoiceSession::replay(host.clone(), proc, answers) {
        Ok(session) => {
            let hash = session.state_hash();
            match session.status() {
                Status::Done { state, .. } => Run::Done(Box::new(state.clone()), hash),
                Status::Pending(r) => Run::Pending(Box::new(r.clone())),
            }
        }
        Err(e) => Run::Failed(e),
    }
}

/// Runs a zone instruction with `answers`.
pub(super) fn zrun(
    host: &Host,
    ctx: &EvalContext,
    ins: &Instruction,
    answers: &[ChoiceResponse],
) -> Run {
    run_with(zone_exec, host, ctx, ins, answers)
}

/// Runs `ins` once with the auto-default test context; returns the host and the result.
pub(super) fn direct(
    exec: Exec,
    host: &Host,
    ctx: &EvalContext,
    ins: &Instruction,
) -> (Host, Result<(), Interrupt>) {
    let mut h = host.clone();
    let mut ch = ChoiceContext::auto_default();
    let r = exec(&mut h, &mut ch, ctx, ins);
    (h, r)
}

/// Asserts that a step-by-step session (start, then one submit per answer) reaches the same
/// state hash as a one-shot replay of the same answers (resume determinism, REQ-CORE-006).
pub(super) fn assert_resume_matches(
    exec: Exec,
    host: &Host,
    ctx: &EvalContext,
    ins: &Instruction,
    answers: &[ChoiceResponse],
) {
    let c = ctx.clone();
    let i = ins.clone();
    let proc = move |h: &mut Host, ch: &mut ChoiceContext<'_>| exec(h, ch, &c, &i);
    let mut session = ChoiceSession::start(host.clone(), proc).unwrap();
    for a in answers {
        let id = session.pending().expect("a pending request").request_id;
        session.submit(id, a.clone()).unwrap();
    }
    assert!(session.pending().is_none());
    let replayed = run_with(exec, host, ctx, ins, answers);
    assert_eq!(session.state_hash(), replayed.hash());
}

pub(super) fn lit(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

pub(super) fn controller() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::Controller)
}

pub(super) fn all_players() -> PlayerSelectorAST {
    PlayerSelectorAST::Players(PlayerGroup::AllPlayers)
}

pub(super) fn opponents() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::EachOpponent)
}

/// The objects bound to `$objs` in the context.
pub(super) fn objs() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::Bound {
        var: "$objs".to_owned(),
    })
}

/// The objects bound to `$other`.
pub(super) fn other() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::Bound {
        var: "$other".to_owned(),
    })
}

pub(super) fn self_ref() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

/// A filter selector over `zones` with an optional predicate.
pub(super) fn filter(zones: &[Zone], predicate: Option<PredicateAST>) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(zones.to_vec()),
        count: None,
        ordering: None,
        predicate: predicate.map(Box::new),
    })
}

/// A context controlled by `controller` with `$objs` and `$other` bound.
pub(super) fn ctx_with(controller: u64, objs: &[ObjectId], other: &[ObjectId]) -> EvalContext {
    let mut c = EvalContext::new(p(controller));
    c.bindings.insert(
        "$objs".to_owned(),
        objs.iter().map(|o| Referent::Object(*o)).collect(),
    );
    c.bindings.insert(
        "$other".to_owned(),
        other.iter().map(|o| Referent::Object(*o)).collect(),
    );
    c
}

pub(super) fn ctx1() -> EvalContext {
    ctx_with(1, &[], &[])
}

pub(super) fn spec(chooser: PlayerSelectorAST, kind: ChoiceKind) -> ChoiceSpec {
    ChoiceSpec::new(chooser, kind)
}

pub(super) fn random_spec(kind: ChoiceKind) -> ChoiceSpec {
    ChoiceSpec {
        random: Some(true),
        ..ChoiceSpec::new(controller(), kind)
    }
}

pub(super) fn select(objects: &[ObjectId]) -> ChoiceResponse {
    ChoiceResponse::SubmitObjectSelection {
        objects: objects.to_vec(),
    }
}

pub(super) fn zc_matcher(cause: ZoneChangeCause) -> EventMatcher {
    EventMatcher {
        cause: Some(cause),
        ..EventMatcher::new(BusEventKind::ZoneChange)
    }
}

pub(super) fn e(n: u64) -> EffectId {
    EffectId::new(n)
}

/// The message of the typed work limit in `r` (docs/DECISIONS.md #409).
pub(super) fn limit_text(r: Result<(), Interrupt>) -> String {
    match r {
        Err(Interrupt::Error(ChoiceError::WorkLimit(limit))) => limit.to_string(),
        other => panic!("expected a work limit, got {other:?}"),
    }
}

/// The procedure error text of a failed direct run.
pub(super) fn err_text(r: Result<(), Interrupt>) -> String {
    match r {
        Err(Interrupt::Error(ChoiceError::Procedure(m))) => m,
        other => panic!("expected a procedure error, got {other:?}"),
    }
}

fn draw(player: PlayerSelectorAST, n: i64) -> Instruction {
    Instruction::Draw {
        player,
        count: lit(n),
    }
}

fn library(h: &mut Host, owner: u64, n: usize) -> Vec<ObjectId> {
    (0..n).map(|_| h.card(owner, ZoneKind::Library)).collect()
}

fn hand(h: &mut Host, owner: u64, n: usize) -> Vec<ObjectId> {
    (0..n).map(|_| h.card(owner, ZoneKind::Hand)).collect()
}

fn move_ins(to: Zone) -> Instruction {
    Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects: objs(),
        to_zone: to,
        position: None,
        face_down: None,
        tapped: None,
        under_control_of: None,
        transformed: None,
        choice: None,
    }
}

// ---------------------------------------------------------------------------------------------
// DRAW
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, CR 121.1, CR 121.2: DRAW 2 emits one Draw event per card, each in its own
/// batch, and moves the top two cards into the hand.
#[test]
fn draw_happy_path_one_batch_per_card() {
    let mut h = Host::new();
    let lib = library(&mut h, 1, 3);
    let cards: Vec<CardId> = lib.iter().map(|o| h.card_of(*o)).collect();
    let out = zrun(&h, &ctx1(), &draw(controller(), 2), &[]).done();
    assert_eq!(out.submitted.len(), 2);
    for b in &out.submitted {
        assert_eq!(b.events().len(), 1);
        assert_eq!(b.events()[0].event(), &GameEvent::Draw { player: p(1) });
    }
    assert_eq!(out.where_is(cards[0]), Some(ZoneId::Hand(p(1))));
    assert_eq!(out.where_is(cards[1]), Some(ZoneId::Hand(p(1))));
    assert_eq!(out.where_is(cards[2]), Some(ZoneId::Library(p(1))));
}

/// REQ-DSL-010, REQ-EVENT-001, CR 121.6b, CR 614.11: a replaced draw inside a 3-card draw is
/// completed before the next draw: the replacement mills the top card, and the two remaining
/// draws then take the next two cards.
#[test]
fn draw_replacement_completes_before_next_draw() {
    let mut h = Host::new();
    let lib = library(&mut h, 1, 4);
    let cards: Vec<CardId> = lib.iter().map(|o| h.card_of(*o)).collect();
    h.add(
        ReplacementEffect::new(
            e(1),
            EventMatcher::new(BusEventKind::Draw),
            Action::Instead(vec![GameEvent::ZoneChange {
                object: lib[0],
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Mill,
            }]),
        )
        .with_shield(Shield::Uses(1)),
    );
    let out = zrun(&h, &ctx1(), &draw(controller(), 3), &[]).done();
    assert_eq!(out.submitted.len(), 3);
    assert_eq!(out.where_is(cards[0]), Some(ZoneId::Graveyard(p(1))));
    assert_eq!(out.where_is(cards[1]), Some(ZoneId::Hand(p(1))));
    assert_eq!(out.where_is(cards[2]), Some(ZoneId::Hand(p(1))));
    assert_eq!(out.where_is(cards[3]), Some(ZoneId::Library(p(1))));
}

/// REQ-DSL-010, CR 121.6a, CR 121.4: a draw from an empty library is still emitted, and a
/// replacement effect still applies to it.
#[test]
fn draw_from_empty_library_is_emitted_and_replaceable() {
    let h = Host::new();
    let out = zrun(&h, &ctx1(), &draw(controller(), 1), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![GameEvent::Draw { player: p(1) }]
    );
    assert_eq!(out.events.empty_library_draws(), vec![p(1)]);

    let mut h = Host::new();
    h.add(ReplacementEffect::new(
        e(1),
        EventMatcher::new(BusEventKind::Draw),
        Action::Instead(vec![GameEvent::LifeChange {
            player: p(1),
            delta: 1,
        }]),
    ));
    let out = zrun(&h, &ctx1(), &draw(controller(), 1), &[]).done();
    assert_eq!(out.life(1), 21);
    assert!(out.events.empty_library_draws().is_empty());
}

/// REQ-DSL-010, CR 121.2c, CR 101.4: several players draw in APNAP order (active player first,
/// then turn order); a count of 0 or less emits nothing; "can't draw" skips a player (CR 101.2).
#[test]
fn draw_apnap_order_zero_count_and_prohibition() {
    let mut h = Host::with(3, 2, 7);
    for owner in 1..=3 {
        library(&mut h, owner, 2);
    }
    let out = zrun(&h, &ctx1(), &draw(all_players(), 1), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![
            GameEvent::Draw { player: p(2) },
            GameEvent::Draw { player: p(3) },
            GameEvent::Draw { player: p(1) },
        ]
    );
    let out = zrun(&h, &ctx1(), &draw(all_players(), 0), &[]).done();
    assert!(out.submitted.is_empty());
    let out = zrun(&h, &ctx1(), &draw(all_players(), -2), &[]).done();
    assert!(out.submitted.is_empty());
    h.prohibited.insert(Prohibited::Draw(p(3)));
    let out = zrun(&h, &ctx1(), &draw(all_players(), 1), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![
            GameEvent::Draw { player: p(2) },
            GameEvent::Draw { player: p(1) }
        ]
    );
}

/// REQ-DSL-010; CR 121.2, 121.4: a DRAW count above the repetition limit draws the library and
/// once more (docs/DECISIONS.md #409).
#[test]
fn draw_count_above_limit_draws_library_and_once_more() {
    let count = MAX_REPEATED_EVENTS + 1;
    let out = zrun(&Host::new(), &ctx1(), &draw(controller(), count), &[]).done();
    assert_eq!(
        out.submitted_events(),
        vec![GameEvent::Draw { player: p(1) }]
    );
}

/// REQ-DSL-010: a DRAW count above the repetition limit is refused, not truncated, if a
/// replacement effect could apply to one of the draws.
#[test]
fn draw_count_above_limit_is_refused() {
    let mut h = Host::new();
    h.registry
        .add(ReplacementEffect::new(
            e(1),
            EventMatcher::new(BusEventKind::Draw),
            Action::Instead(Vec::new()),
        ))
        .expect("effect");
    let (_, r) = direct(
        zone_exec,
        &h,
        &ctx1(),
        &draw(controller(), MAX_REPEATED_EVENTS + 1),
    );
    assert!(limit_text(r).contains("above the limit"));
}

// ---------------------------------------------------------------------------------------------
// MILL
// ---------------------------------------------------------------------------------------------

/// CR 404.3: only the expected owners may be asked, in the given order.
/// No default is supplied for a discard selection or a duplicate prompt.
fn ordered_graveyards(h: &Host, ins: &Instruction, owners: &[u64]) -> Run {
    let mut answers = Vec::new();
    for &owner in owners {
        let request = zrun(h, &ctx1(), ins, &answers).pending();
        assert_eq!(request.chooser, p(owner));
        assert_eq!(request.choice_type, ChoiceType::OrderCards);
        assert_eq!(request.reason.cr, "CR 404.3");
        assert!(!request.hidden);
        answers.push(request.default_on_timeout);
    }
    zrun(h, &ctx1(), ins, &answers)
}

/// REQ-DSL-010, CR 701.17a: MILL 2 puts the top two cards into the graveyard in one batch,
/// top card first, cause Mill.
#[test]
fn mill_happy_path() {
    let mut h = Host::new();
    let lib = library(&mut h, 1, 3);
    let ins = Instruction::Mill {
        player: controller(),
        count: lit(2),
    };
    let out = ordered_graveyards(&h, &ins, &[1]).done();
    assert_eq!(out.submitted.len(), 1);
    assert_eq!(
        out.submitted_events(),
        vec![
            GameEvent::ZoneChange {
                object: lib[0],
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Mill
            },
            GameEvent::ZoneChange {
                object: lib[1],
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Mill
            },
        ]
    );
    assert_eq!(out.zone(ZoneId::Graveyard(p(1))).len(), 2);
    assert_eq!(out.zone(ZoneId::Library(p(1))).len(), 1);
}

/// REQ-DSL-010, CR 701.17b: MILL 5 from a 3-card library mills 3, with no loss flag.
#[test]
fn mill_more_than_library_mills_all() {
    let mut h = Host::new();
    library(&mut h, 1, 3);
    let ins = Instruction::Mill {
        player: controller(),
        count: lit(5),
    };
    let out = ordered_graveyards(&h, &ins, &[1]).done();
    assert_eq!(out.zone(ZoneId::Graveyard(p(1))).len(), 3);
    assert!(out.zone(ZoneId::Library(p(1))).is_empty());
    assert!(out.events.empty_library_draws().is_empty());
}

/// REQ-EVENT-001, CR 614.6: a replacement effect sees the mill events (milled cards go to
/// exile instead).
#[test]
fn mill_replaced() {
    let mut h = Host::new();
    library(&mut h, 1, 2);
    h.add(ReplacementEffect::new(
        e(1),
        zc_matcher(ZoneChangeCause::Mill),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let ins = Instruction::Mill {
        player: controller(),
        count: lit(2),
    };
    let out = zrun(&h, &ctx1(), &ins, &[]).done();
    assert!(out.zone(ZoneId::Graveyard(p(1))).is_empty());
    assert_eq!(out.zone(ZoneId::Exile).len(), 2);
}

// ---------------------------------------------------------------------------------------------
// DISCARD
// ---------------------------------------------------------------------------------------------

fn discard(n: i64, choice: Option<ChoiceSpec>) -> Instruction {
    Instruction::Discard {
        player: controller(),
        count: lit(n),
        choice,
    }
}

/// REQ-DSL-010, REQ-DSL-011, CR 701.9a, CR 701.9b, CR 608.2d: DISCARD 1 from a 3-card hand
/// asks the discarding player an OBJECTS choice (min = max = 1) over the hand and discards the
/// answer, cause Discard; resuming matches an uninterrupted replay.
#[test]
fn discard_asks_the_player() {
    let mut h = Host::new();
    let cards = hand(&mut h, 1, 3);
    let ins = discard(1, None);
    let req = zrun(&h, &ctx1(), &ins, &[]).pending();
    assert_eq!(req.chooser, p(1));
    assert_eq!(req.choice_type, ChoiceType::SelectObjectsFromZone);
    assert_eq!((req.min, req.max), (1, 1));
    let out = zrun(&h, &ctx1(), &ins, &[select(&[cards[1]])]).done();
    assert_eq!(
        out.submitted_events(),
        vec![GameEvent::ZoneChange {
            object: cards[1],
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause: ZoneChangeCause::Discard
        }]
    );
    assert_eq!(out.zone(ZoneId::Hand(p(1))).len(), 2);
    assert_resume_matches(zone_exec, &h, &ctx1(), &ins, &[select(&[cards[1]])]);
}

/// REQ-DSL-010, CR 701.9b, CR 609.3: discarding more than the hand holds discards the whole
/// hand without asking which cards to discard.
#[test]
fn discard_more_than_hand_discards_all_without_asking() {
    let mut h = Host::new();
    hand(&mut h, 1, 2);
    let out = ordered_graveyards(&h, &discard(5, None), &[1]).done();
    assert!(out.zone(ZoneId::Hand(p(1))).is_empty());
    assert_eq!(out.zone(ZoneId::Graveyard(p(1))).len(), 2);
}

/// REQ-DSL-011, CR 701.9b: a spec chooser other than the discarding player decides.
#[test]
fn discard_other_chooser() {
    let mut h = Host::new();
    hand(&mut h, 1, 3);
    let ins = discard(1, Some(spec(opponents(), ChoiceKind::Objects)));
    let req = zrun(&h, &ctx1(), &ins, &[]).pending();
    assert_eq!(req.chooser, p(2));
}

/// REQ-DSL-011, REQ-CORE-006, CR 701.9b: a random discard selects cards using only the
/// host's PRNG and is deterministic for a seed.
#[test]
fn discard_random_is_deterministic() {
    let mut h = Host::new();
    hand(&mut h, 1, 5);
    let ins = discard(2, Some(random_spec(ChoiceKind::Objects)));
    let a = ordered_graveyards(&h, &ins, &[1]).done();
    let b = ordered_graveyards(&h, &ins, &[1]).done();
    assert_eq!(a.submitted, b.submitted);
    assert_eq!(a.random_calls, vec![5, 4]);
    assert_eq!(a.zone(ZoneId::Graveyard(p(1))).len(), 2);
}

/// REQ-EVENT-001, CR 614.6: a replacement effect sees the discard events.
#[test]
fn discard_replaced() {
    let mut h = Host::new();
    hand(&mut h, 1, 2);
    h.add(ReplacementEffect::new(
        e(1),
        zc_matcher(ZoneChangeCause::Discard),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let out = zrun(&h, &ctx1(), &discard(2, None), &[]).done();
    assert_eq!(out.zone(ZoneId::Exile).len(), 2);
}

/// The moves of the only submitted batch, as (object, cause).
fn one_batch(run: &Host) -> Vec<(ObjectId, ZoneChangeCause)> {
    assert_eq!(run.submitted.len(), 1);
    run.submitted_events()
        .iter()
        .map(|e| match e {
            GameEvent::ZoneChange { object, cause, .. } => (*object, *cause),
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

/// REQ-DSL-010, REQ-EVENT-001, CR 101.4, CR 608.2e: every player discards; all questions are
/// asked before any card moves, in APNAP order, and then every card is discarded in one batch,
/// in that order.
#[test]
fn discard_each_player_asks_first() {
    let mut h = Host::new();
    let h1 = hand(&mut h, 1, 2);
    let h2 = hand(&mut h, 2, 2);
    let ins = Instruction::Discard {
        player: all_players(),
        count: lit(1),
        choice: None,
    };
    let req = zrun(&h, &ctx1(), &ins, &[select(&[h1[0]])]).pending();
    assert_eq!(req.chooser, p(2));
    let out = zrun(&h, &ctx1(), &ins, &[select(&[h1[0]]), select(&[h2[1]])]).done();
    assert_eq!(
        one_batch(&out),
        vec![
            (h1[0], ZoneChangeCause::Discard),
            (h2[1], ZoneChangeCause::Discard)
        ]
    );
    assert_eq!(out.zone(ZoneId::Graveyard(p(1))).len(), 1);
    assert_eq!(out.zone(ZoneId::Graveyard(p(2))).len(), 1);
}

/// REQ-DSL-010, REQ-EVENT-001, CR 608.2f, CR 701.17b: with player 3 active, "each player mills
/// two" is one batch in the order 3, 1, 2, each player's top card first; a short library mills
/// what it has and an empty one nothing.
#[test]
fn mill_each_player_is_one_batch() {
    let mut h = Host::with(4, 3, 7);
    let l1 = library(&mut h, 1, 1);
    let l2 = library(&mut h, 2, 3);
    let l3 = library(&mut h, 3, 3);
    let ins = Instruction::Mill {
        player: all_players(),
        count: lit(2),
    };
    let out = ordered_graveyards(&h, &ins, &[3, 2]).done();
    let milled = [l3[0], l3[1], l1[0], l2[0], l2[1]];
    assert_eq!(
        one_batch(&out),
        milled.map(|id| (id, ZoneChangeCause::Mill)).to_vec()
    );
    assert_eq!(out.events.log().batches().len(), 1);
    assert_eq!(out.zone(ZoneId::Library(p(2))), vec![l2[2]]);
}

/// REQ-CORE-006, REQ-EVENT-001, CR 101.4, CR 701.9b: random discards of several players use the
/// PRNG in APNAP order, before anything moves, and make one batch.
#[test]
fn discard_each_player_random_draw_order() {
    let mut h = Host::with(3, 2, 7);
    hand(&mut h, 1, 3);
    hand(&mut h, 2, 4);
    hand(&mut h, 3, 5);
    let ins = Instruction::Discard {
        player: all_players(),
        count: lit(1),
        choice: Some(random_spec(ChoiceKind::Objects)),
    };
    let out = zrun(&h, &ctx1(), &ins, &[]).done();
    assert_eq!(out.random_calls, vec![4, 5, 3]);
    let owners: Vec<PlayerId> = one_batch(&out)
        .into_iter()
        .map(|(id, _)| h.zones.object(id).unwrap().owner)
        .collect();
    assert_eq!(owners, vec![p(2), p(3), p(1)]);
}

// ---------------------------------------------------------------------------------------------
// MOVE
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, CR 400.3, CR 400.7: MOVE puts the objects into the owner's zone in one batch
/// (cause Other; Exile into exile), with position and face-down flags.
#[test]
fn move_happy_path() {
    let mut h = Host::new();
    let gy = h.card(2, ZoneKind::Graveyard);
    let c = h.card_of(gy);
    let ctx = ctx_with(1, &[gy], &[]);
    let out = zrun(&h, &ctx, &move_ins(Zone::Hand), &[]).done();
    // CR 400.3: the owner's hand, not the controller's.
    assert_eq!(out.where_is(c), Some(ZoneId::Hand(p(2))));
    assert_eq!(
        out.submitted_events(),
        vec![GameEvent::ZoneChange {
            object: gy,
            request: MoveRequest::new(ZoneKind::Hand),
            cause: ZoneChangeCause::Other
        }]
    );

    let ins = Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects: objs(),
        to_zone: Zone::Exile,
        position: None,
        face_down: Some(true),
        tapped: None,
        under_control_of: None,
        transformed: None,
        choice: None,
    };
    let out = zrun(&h, &ctx, &ins, &[]).done();
    let GameEvent::ZoneChange { request, cause, .. } = &out.submitted_events()[0] else {
        panic!()
    };
    assert!(request.face_down);
    assert_eq!(*cause, ZoneChangeCause::Exile);

    let lib = library(&mut h, 1, 2);
    let ctx = ctx_with(1, &[lib[0]], &[]);
    let ins = Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects: objs(),
        to_zone: Zone::Library,
        position: Some(DslPosition::Bottom),
        face_down: None,
        tapped: None,
        under_control_of: None,
        transformed: None,
        choice: None,
    };
    let out = zrun(&h, &ctx, &ins, &[]).done();
    assert_eq!(out.zone(ZoneId::Library(p(1))), vec![lib[1], lib[0]]);
}

/// REQ-DSL-010: MOVE to the battlefield under another player's control.
#[test]
fn move_under_control_of() {
    let mut h = Host::new();
    let gy = h.create_full(1, 1, ZoneKind::Graveyard, &["Creature"], Some((2, 2)));
    let c = h.card_of(gy);
    let ctx = ctx_with(1, &[gy], &[]);
    let ins = Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects: objs(),
        to_zone: Zone::Battlefield,
        position: None,
        face_down: None,
        tapped: None,
        under_control_of: Some(opponents()),
        transformed: None,
        choice: None,
    };
    let out = zrun(&h, &ctx, &ins, &[]).done();
    let id = out.now(c).unwrap();
    assert_eq!(out.zones.object(id).unwrap().controller, p(2));
}

/// REQ-DSL-011, CR 608.2d: a MOVE spec lets the chooser pick which candidates move.
#[test]
fn move_with_choice_spec() {
    let mut h = Host::new();
    let a = h.card(1, ZoneKind::Graveyard);
    let b = h.card(1, ZoneKind::Graveyard);
    let ctx = ctx_with(1, &[a, b], &[]);
    let s = ChoiceSpec {
        min: Some(lit(1)),
        max: Some(lit(1)),
        ..spec(opponents(), ChoiceKind::Objects)
    };
    let ins = Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects: objs(),
        to_zone: Zone::Exile,
        position: None,
        face_down: None,
        tapped: None,
        under_control_of: None,
        transformed: None,
        choice: Some(s),
    };
    let req = zrun(&h, &ctx, &ins, &[]).pending();
    assert_eq!(req.chooser, p(2));
    assert_eq!((req.min, req.max), (1, 1));
    let out = zrun(&h, &ctx, &ins, &[select(&[b])]).done();
    assert_eq!(out.zone(ZoneId::Graveyard(p(1))), vec![a]);
    assert_eq!(out.zone(ZoneId::Exile).len(), 1);
    assert_resume_matches(zone_exec, &h, &ctx, &ins, &[select(&[b])]);
}

/// REQ-EVENT-001, CR 614.6: a replacement effect sees the move (it is skipped).
#[test]
fn move_replaced() {
    let mut h = Host::new();
    let gy = h.card(1, ZoneKind::Graveyard);
    h.add(ReplacementEffect::new(
        e(1),
        EventMatcher {
            to: Some(ZoneKind::Hand),
            ..EventMatcher::new(BusEventKind::ZoneChange)
        },
        Action::Skip,
    ));
    let out = zrun(&h, &ctx_with(1, &[gy], &[]), &move_ins(Zone::Hand), &[]).done();
    assert_eq!(out.zone(ZoneId::Graveyard(p(1))), vec![gy]);
    assert_eq!(out.submitted.len(), 1);
}

/// REQ-DSL-010: MOVE `tapped`, `transformed` and a non-zone destination return the pinned
/// "unsupported by effects" errors; objects that are gone are ignored (CR 101.3).
#[test]
fn move_unsupported_parts_and_gone_objects() {
    let mut h = Host::new();
    let gy = h.card(1, ZoneKind::Graveyard);
    let ctx = ctx_with(1, &[gy], &[]);
    let mut ins = move_ins(Zone::Battlefield);
    if let Instruction::Move { tapped, .. } = &mut ins {
        *tapped = Some(true);
    }
    assert_eq!(
        err_text(direct(zone_exec, &h, &ctx, &ins).1),
        "unsupported by effects: tapped"
    );
    let mut ins = move_ins(Zone::Battlefield);
    if let Instruction::Move { transformed, .. } = &mut ins {
        *transformed = Some(true);
    }
    assert_eq!(
        err_text(direct(zone_exec, &h, &ctx, &ins).1),
        "unsupported by effects: transformed"
    );
    let text = err_text(direct(zone_exec, &h, &ctx, &move_ins(Zone::Ante)).1);
    assert!(text.starts_with("unsupported by effects: "));
    // A gone object (bound to an id no zone holds) is ignored.
    let ctx = ctx_with(1, &[ObjectId::new(9999)], &[]);
    let out = zrun(&h, &ctx, &move_ins(Zone::Hand), &[]).done();
    assert!(out.submitted.is_empty());
}

/// REQ-DSL-009, REQ-DSL-010, CR 112.1, CR 405.1, CR 601.2a: an effect sends an object to one of six
/// zones. The stack stays a zone that a selector or a filter can name.
#[test]
fn req_dsl_010_destinations_leave_out_the_stack() {
    for (zone, kind) in [
        (Zone::Library, Some(ZoneKind::Library)),
        (Zone::Hand, Some(ZoneKind::Hand)),
        (Zone::Battlefield, Some(ZoneKind::Battlefield)),
        (Zone::Graveyard, Some(ZoneKind::Graveyard)),
        (Zone::Exile, Some(ZoneKind::Exile)),
        (Zone::Command, Some(ZoneKind::Command)),
        (Zone::Stack, None),
        (Zone::Ante, None),
        (Zone::OutsideGame, None),
    ] {
        let expected = kind.ok_or_else(|| format!("MOVE to {}", zone.as_str()));
        assert_eq!(destination("MOVE", zone), expected);
    }
    assert_eq!(zone_kind(Zone::Stack), Some(ZoneKind::Stack));
}

/// REQ-DSL-010, CR 112.1, CR 601.2a: a MOVE or a SEARCH_LIBRARY to the stack, ante or outside the
/// game is refused before anything moves and before anyone is asked.
#[test]
fn req_dsl_010_nothing_moves_to_a_zone_that_is_no_destination() {
    let mut h = Host::new();
    let victim = h.creature(1, 2, 2);
    library(&mut h, 1, 2);
    let ctx = ctx_with(1, &[victim], &[]);
    for zone in [Zone::Stack, Zone::Ante, Zone::OutsideGame] {
        let mut find = search(filter(&[Zone::Library], None), 1, None);
        if let Instruction::SearchLibrary { to_zone, .. } = &mut find {
            *to_zone = zone;
        }
        for (op, i) in [("MOVE", move_ins(zone)), ("SEARCH_LIBRARY", find)] {
            let (after, result) = direct(zone_exec, &h, &ctx, &i);
            // Only a card of a library can be anted, and by MOVE alone.
            let why = if (op, zone) == ("MOVE", Zone::Ante) {
                " from outside a library"
            } else {
                ""
            };
            let expected = format!("unsupported by effects: {op} to {}{why}", zone.as_str());
            assert_eq!(err_text(result), expected);
            assert_eq!(after.zones, h.zones);
            assert!(after.submitted.is_empty());
        }
    }
}

// ---------------------------------------------------------------------------------------------
// SEARCH_LIBRARY, SHUFFLE
// ---------------------------------------------------------------------------------------------

fn search(selector: ObjectSelectorAST, count: i64, choice: Option<ChoiceSpec>) -> Instruction {
    Instruction::SearchLibrary {
        attached_to: None,
        entry_counters: None,
        face_down: None,
        link_id: None,
        different_names: None,
        shares: None,
        max_total_mana_value: None,
        one_of_each: None,
        named_as_each: None,
        aura_for: None,
        remainder_zone: None,
        split_chooser: None,
        split_count: None,
        remainder_tapped: None,
        shuffle_first: None,
        include_graveyard: None,
        include_hand: None,
        under_control_of: None,
        tapped: None,
        reveal: None,
        player: controller(),
        selector,
        count: lit(count),
        to_zone: Zone::Hand,
        position: None,
        choice,
    }
}

/// REQ-DSL-010, REQ-EVENT-001, REQ-ZONE-001, CR 701.23i, CR 101.4, CR 401.4: with player 2
/// active, every player searches and puts cards on the bottom of their library: the finds are
/// chosen, moved (in one batch) and arranged in the order 2, 1.
#[test]
fn search_each_player_is_one_batch() {
    let mut h = Host::with(2, 2, 7);
    let l1 = library(&mut h, 1, 3);
    let l2 = library(&mut h, 2, 3);
    let ins = Instruction::SearchLibrary {
        attached_to: None,
        entry_counters: None,
        face_down: None,
        link_id: None,
        different_names: None,
        shares: None,
        max_total_mana_value: None,
        one_of_each: None,
        named_as_each: None,
        aura_for: None,
        remainder_zone: None,
        split_chooser: None,
        split_count: None,
        remainder_tapped: None,
        shuffle_first: None,
        include_graveyard: None,
        include_hand: None,
        under_control_of: None,
        tapped: None,
        reveal: None,
        player: all_players(),
        selector: filter(&[Zone::Library], None),
        count: lit(2),
        to_zone: Zone::Library,
        position: Some(DslPosition::Bottom),
        choice: None,
    };
    let mut answers = Vec::new();
    for (chooser, found) in [(2, [l2[0], l2[1]]), (1, [l1[0], l1[1]])] {
        let req = zrun(&h, &ctx1(), &ins, &answers).pending();
        assert_eq!(req.chooser, p(chooser));
        assert_eq!(req.choice_type, ChoiceType::SelectObjectsFromZone);
        answers.push(select(&found));
    }
    for owner in [2, 1] {
        let req = zrun(&h, &ctx1(), &ins, &answers).pending();
        assert_eq!(
            (req.chooser, req.reason.cr.as_str()),
            (p(owner), "CR 401.4")
        );
        answers.push(req.default_on_timeout);
    }
    let out = zrun(&h, &ctx1(), &ins, &answers).done();
    let moved: Vec<ObjectId> = one_batch(&out).into_iter().map(|(id, _)| id).collect();
    assert_eq!(moved, vec![l2[0], l2[1], l1[0], l1[1]]);
}

/// REQ-DSL-010, REQ-CORE-004, CR 701.23a, CR 701.23b, CR 701.23e: a search for a creature card
/// asks the searcher (min 0) over the matching cards of their library, moves the found card,
/// and the searcher alone learns every card of the library: the found card is not revealed.
#[test]
fn search_library_happy_path_and_knowledge() {
    let mut h = Host::new();
    let other_card = h.card(1, ZoneKind::Library);
    let beast = h.create_full(1, 1, ZoneKind::Library, &["Creature"], Some((2, 2)));
    let foe_lib = h.create_full(2, 2, ZoneKind::Library, &["Creature"], Some((1, 1)));
    let ins = search(
        filter(&[Zone::Library], Some(PredicateAST::IsCreature)),
        1,
        None,
    );
    let req = zrun(&h, &ctx1(), &ins, &[]).pending();
    assert_eq!(req.chooser, p(1));
    assert_eq!((req.min, req.max), (0, 1));
    let out = zrun(&h, &ctx1(), &ins, &[select(&[beast])]).done();
    let beast_card = h.card_of(beast);
    assert_eq!(out.where_is(beast_card), Some(ZoneId::Hand(p(1))));
    let now = out.now(beast_card).unwrap();
    assert_eq!(
        out.knowledge.known_to(&out.zones, now).unwrap(),
        BTreeSet::from([p(1)])
    );
    assert_eq!(
        out.knowledge.known_to(&out.zones, other_card).unwrap(),
        BTreeSet::from([p(1)])
    );
    // The opponent's library is not searched.
    assert!(
        out.knowledge
            .known_to(&out.zones, foe_lib)
            .unwrap()
            .is_empty()
    );
    // No shuffle (SHUFFLE is a separate instruction).
    assert!(out.shuffles.is_empty());
    assert_resume_matches(zone_exec, &h, &ctx1(), &ins, &[select(&[beast])]);
}

/// REQ-DSL-010, CR 701.23b: a search for a stated quality may find nothing; a library with no
/// match asks nothing and finds nothing.
#[test]
fn search_may_find_nothing() {
    let mut h = Host::new();
    let beast = h.create_full(1, 1, ZoneKind::Library, &["Creature"], Some((2, 2)));
    let ins = search(
        filter(&[Zone::Library], Some(PredicateAST::IsCreature)),
        1,
        None,
    );
    let out = zrun(&h, &ctx1(), &ins, &[select(&[])]).done();
    assert_eq!(out.zone(ZoneId::Library(p(1))), vec![beast]);
    assert!(out.submitted.is_empty());
    // CR 701.23a: still looked at.
    assert_eq!(
        out.knowledge.known_to(&out.zones, beast).unwrap(),
        BTreeSet::from([p(1)])
    );

    let mut h = Host::new();
    h.card(1, ZoneKind::Library);
    let out = zrun(&h, &ctx1(), &ins, &[]).done();
    assert!(out.submitted.is_empty());
}

/// REQ-DSL-010, CR 701.23d: a search for a plain quantity must find that many (as many as
/// possible).
#[test]
fn search_plain_quantity_must_find() {
    let mut h = Host::new();
    library(&mut h, 1, 3);
    let ins = search(filter(&[Zone::Library], None), 2, None);
    let req = zrun(&h, &ctx1(), &ins, &[]).pending();
    assert_eq!((req.min, req.max), (2, 2));
    let mut h = Host::new();
    library(&mut h, 1, 1);
    let out = zrun(&h, &ctx1(), &ins, &[]).done();
    assert_eq!(out.zone(ZoneId::Hand(p(1))).len(), 1);
}

/// REQ-EVENT-001, CR 614.6: the found card's move is seen by replacement effects.
#[test]
fn search_move_replaced() {
    let mut h = Host::new();
    let beast = h.create_full(1, 1, ZoneKind::Library, &["Creature"], Some((2, 2)));
    h.add(ReplacementEffect::new(
        e(1),
        EventMatcher {
            to: Some(ZoneKind::Hand),
            ..EventMatcher::new(BusEventKind::ZoneChange)
        },
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let ins = search(
        filter(&[Zone::Library], Some(PredicateAST::IsCreature)),
        1,
        None,
    );
    let out = zrun(&h, &ctx1(), &ins, &[select(&[beast])]).done();
    assert_eq!(out.zone(ZoneId::Exile).len(), 1);
}

/// REQ-DSL-010, CR 701.24a, CR 701.24e: SHUFFLE calls the host for each player in APNAP order,
/// even for libraries of 0 or 1 cards; no game event is emitted; same seed, same order.
#[test]
fn shuffle_calls_host_even_for_small_libraries() {
    let mut h = Host::with(3, 2, 11);
    library(&mut h, 2, 1);
    library(&mut h, 3, 6);
    let ins = Instruction::Shuffle {
        player: all_players(),
    };
    let a = zrun(&h, &ctx1(), &ins, &[]).done();
    assert_eq!(a.shuffles, vec![p(2), p(3), p(1)]);
    assert!(a.submitted.is_empty());
    let b = zrun(&h, &ctx1(), &ins, &[]).done();
    assert_eq!(a.zone(ZoneId::Library(p(3))), b.zone(ZoneId::Library(p(3))));
}

// ---------------------------------------------------------------------------------------------
// REVEAL, LOOK_AT
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-CORE-004, CR 701.20a, CR 701.20b: REVEAL without `to` shows the card to all
/// players; it stays in its zone and no event is emitted.
#[test]
fn reveal_to_all() {
    let mut h = Host::with(3, 1, 7);
    let c = h.card(1, ZoneKind::Hand);
    let ins = Instruction::Reveal {
        objects: objs(),
        to: None,
        choice: None,
    };
    let out = zrun(&h, &ctx_with(1, &[c], &[]), &ins, &[]).done();
    assert_eq!(
        out.knowledge.known_to(&out.zones, c).unwrap(),
        BTreeSet::from([p(1), p(2), p(3)])
    );
    assert_eq!(out.zone(ZoneId::Hand(p(1))), vec![c]);
    assert!(out.submitted.is_empty());
}

/// REQ-DSL-010, REQ-CORE-004, CR 701.20a: REVEAL `to` a player shows it to that player only.
#[test]
fn reveal_to_players_only() {
    let mut h = Host::with(3, 1, 7);
    let c = h.card(1, ZoneKind::Hand);
    let ins = Instruction::Reveal {
        objects: objs(),
        to: Some(PlayerSelectorAST::Ref(ReferenceAST::ActivePlayer)),
        choice: None,
    };
    let out = zrun(&h, &ctx_with(2, &[c], &[]), &ins, &[]).done();
    assert_eq!(
        out.knowledge.known_to(&out.zones, c).unwrap(),
        BTreeSet::from([p(1)])
    );
}

/// REQ-DSL-011, CR 701.20a: a REVEAL spec lets the chooser pick which card is revealed.
#[test]
fn reveal_with_choice() {
    let mut h = Host::new();
    let a = h.card(1, ZoneKind::Hand);
    let b = h.card(1, ZoneKind::Hand);
    let ctx = ctx_with(1, &[a, b], &[]);
    let ins = Instruction::Reveal {
        objects: objs(),
        to: None,
        choice: Some(ChoiceSpec {
            min: Some(lit(1)),
            max: Some(lit(1)),
            ..spec(controller(), ChoiceKind::Objects)
        }),
    };
    let req = zrun(&h, &ctx, &ins, &[]).pending();
    assert_eq!(req.chooser, p(1));
    let out = zrun(&h, &ctx, &ins, &[select(&[b])]).done();
    assert_eq!(
        out.knowledge.known_to(&out.zones, b).unwrap(),
        BTreeSet::from([p(1), p(2)])
    );
    assert!(out.knowledge.known_to(&out.zones, a).unwrap().is_empty());
    assert_resume_matches(zone_exec, &h, &ctx, &ins, &[select(&[b])]);
}

/// REQ-DSL-010, REQ-CORE-004, CR 701.20e: LOOK_AT tells only the looking player.
#[test]
fn look_at_only_the_player() {
    let mut h = Host::with(3, 1, 7);
    let top = library(&mut h, 2, 2);
    let ins = Instruction::LookAt {
        objects: objs(),
        player: controller(),
    };
    let out = zrun(&h, &ctx_with(3, &[top[0]], &[]), &ins, &[]).done();
    assert_eq!(
        out.knowledge.known_to(&out.zones, top[0]).unwrap(),
        BTreeSet::from([p(3)])
    );
    assert!(
        out.knowledge
            .known_to(&out.zones, top[1])
            .unwrap()
            .is_empty()
    );
    assert!(out.submitted.is_empty());
}

// ---------------------------------------------------------------------------------------------
// PUT_ON_TOP_OR_BOTTOM
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-DSL-011, CR 401.4, CR 608.2d: the player picks the bottom cards, the owner
/// orders the top group (hidden ORDER choice); a single bottom card needs no order; one batch.
#[test]
fn put_on_top_or_bottom_happy_path() {
    let mut h = Host::new();
    let lib = library(&mut h, 1, 4); // a b c d
    let (a, b, c, d) = (lib[0], lib[1], lib[2], lib[3]);
    let ctx = ctx_with(1, &[a, b, c], &[]);
    let ins = Instruction::PutOnTopOrBottom {
        objects: objs(),
        player: controller(),
        choice: None,
    };
    let req = zrun(&h, &ctx, &ins, &[]).pending();
    assert_eq!(req.chooser, p(1));
    assert_eq!((req.min, req.max), (0, 3));
    let req = zrun(&h, &ctx, &ins, &[select(&[b])]).pending();
    assert_eq!(req.choice_type, ChoiceType::OrderCards);
    assert!(req.hidden);
    let order = ChoiceResponse::SubmitOrdering {
        top: vec![c, a],
        bottom: vec![],
        graveyard: vec![],
    };
    let out = zrun(&h, &ctx, &ins, &[select(&[b]), order.clone()]).done();
    assert_eq!(out.zone(ZoneId::Library(p(1))), vec![c, a, d, b]);
    assert_eq!(out.submitted.len(), 1);
    assert_resume_matches(zone_exec, &h, &ctx, &ins, &[select(&[b]), order]);
}

/// REQ-DSL-010, CR 401.4, CR 400.3: a card from a hand put on the bottom of its owner's library.
#[test]
fn put_on_bottom_from_hand() {
    let mut h = Host::new();
    let lib = library(&mut h, 2, 1);
    let c = h.card(2, ZoneKind::Hand);
    let card = h.card_of(c);
    let ctx = ctx_with(1, &[c], &[]);
    let ins = Instruction::PutOnTopOrBottom {
        objects: objs(),
        player: controller(),
        choice: None,
    };
    let out = zrun(&h, &ctx, &ins, &[select(&[c])]).done();
    let lib2 = out.zone(ZoneId::Library(p(2)));
    assert_eq!(lib2[0], lib[0]);
    assert_eq!(out.zones.object(lib2[1]).unwrap().card, card);
}

// ---------------------------------------------------------------------------------------------
// EXILE_UNTIL, PLAY_PERMISSION_GRANT
// ---------------------------------------------------------------------------------------------

fn exile_until() -> Instruction {
    Instruction::ExileUntil {
        objects: objs(),
        duration: DurationAST::WhileSourceOnBattlefield,
        face_down: None,
        host: None,
    }
}

/// REQ-DSL-010, CR 610.3, CR 610.3c, CR 400.7: EXILE_UNTIL exiles the object (cause Exile) and
/// schedules its return with its new exile id, its owner and the zone it left.
#[test]
fn exile_until_schedules_return() {
    let mut h = Host::new();
    let src = h.creature(1, 1, 1);
    let victim = h.creature(2, 2, 2);
    let card = h.card_of(victim);
    let mut ctx = ctx_with(1, &[victim], &[]);
    ctx.source = Some(src);
    let out = zrun(&h, &ctx, &exile_until(), &[]).done();
    let new = out.now(card).unwrap();
    assert_eq!(out.zones.object(new).unwrap().zone, ZoneId::Exile);
    assert_eq!(
        out.returns,
        vec![(
            ExileReturn {
                object: new,
                owner: p(2),
                return_to: ZoneKind::Battlefield,
                source: Some(src),
                face_down: false,
            },
            DurationAST::WhileSourceOnBattlefield
        )]
    );
    let GameEvent::ZoneChange { cause, .. } = &out.submitted_events()[0] else {
        panic!()
    };
    assert_eq!(*cause, ZoneChangeCause::Exile);
}

/// REQ-DSL-010, CR 610.3a, CR 610.3b: if the "until" event already happened, nothing moves.
#[test]
fn exile_until_already_ended_does_not_move() {
    let mut h = Host::new();
    let victim = h.creature(2, 2, 2);
    h.ended = true;
    let out = zrun(&h, &ctx_with(1, &[victim], &[]), &exile_until(), &[]).done();
    assert_eq!(out.zone(ZoneId::Battlefield), vec![victim]);
    assert!(out.submitted.is_empty());
    assert!(out.returns.is_empty());
}

/// REQ-DSL-010, CR 610.3, CR 112.1, CR 601.2a: a spell can't return to the stack, so nothing is
/// exiled if one of the objects is there, unless the "until" event already happened (CR 610.3a) or
/// the exile never ends.
#[test]
fn req_dsl_010_exile_until_leaves_spells_alone() {
    let mut h = Host::new();
    let victim = h.creature(2, 2, 2);
    let spell = h.card(2, ZoneKind::Stack);
    let ctx = ctx_with(1, &[victim, spell], &[]);
    let (after, result) = direct(zone_exec, &h, &ctx, &exile_until());
    assert_eq!(
        err_text(result),
        "unsupported by effects: EXILE_UNTIL from STACK"
    );
    assert_eq!(after.zones, h.zones);
    assert!(after.submitted.is_empty() && after.returns.is_empty());
    for lasting in [DurationAST::Permanent, DurationAST::Perpetual] {
        assert!(never_returns(&lasting));
        assert_eq!(expiry_hook(&h, &ctx, &lasting), Ok(ExpiryHook::Never));
        let mut i = exile_until();
        if let Instruction::ExileUntil { duration, .. } = &mut i {
            *duration = lasting;
        }
        let out = zrun(&h, &ctx, &i, &[]).done();
        assert_eq!(out.zone(ZoneId::Exile).len(), 2);
    }
    assert!(!never_returns(&DurationAST::UntilEndOfTurn));
    h.ended = true;
    let out = zrun(&h, &ctx, &exile_until(), &[]).done();
    assert!(out.submitted.is_empty());
}

/// REQ-EVENT-001, CR 614.6: the exile is seen by a replacement effect; an object that did not
/// arrive in exile gets no return.
#[test]
fn exile_until_replaced_schedules_nothing() {
    let mut h = Host::new();
    let victim = h.creature(2, 2, 2);
    h.add(ReplacementEffect::new(
        e(1),
        zc_matcher(ZoneChangeCause::Exile),
        Action::Modify(Modification::SetDestination(ZoneKind::Graveyard)),
    ));
    let out = zrun(&h, &ctx_with(1, &[victim], &[]), &exile_until(), &[]).done();
    assert_eq!(out.zone(ZoneId::Graveyard(p(2))).len(), 1);
    assert!(out.returns.is_empty());
}

/// REQ-DSL-010, CR 601.3, CR 609.4, CR 611.2a, CR 701.18b: one play permission per (object,
/// player) with the duration and the unchanged `alsoAs`; no event.
#[test]
fn play_permission_grant_records_permissions() {
    let mut h = Host::with(3, 1, 7);
    let a = h.card(2, ZoneKind::Exile);
    let b = h.card(3, ZoneKind::Exile);
    let mut ctx = ctx_with(1, &[a, b], &[]);
    let src = h.creature(1, 1, 1);
    ctx.source = Some(src);
    let ins = Instruction::PlayPermissionGrant {
        until_next_grant: None,
        enters_tapped: None,
        only_if: None,
        limit: None,
        exile_on_graveyard: None,
        objects: objs(),
        duration: DurationAST::UntilEndOfTurn,
        who: controller(),
        also_as: Some("test.as_though_any_type".to_owned()),
    };
    let out = zrun(&h, &ctx, &ins, &[]).done();
    assert!(out.submitted.is_empty());
    assert_eq!(out.grants.len(), 2);
    for (g, d) in &out.grants {
        assert_eq!(g.who, p(1));
        assert_eq!(g.granted_by, p(1));
        assert_eq!(g.source, Some(src));
        assert_eq!(g.also_as.as_deref(), Some("test.as_though_any_type"));
        assert_eq!(*d, DurationAST::UntilEndOfTurn);
    }
    assert_eq!(out.grants[0].0.object, a);
    assert_eq!(out.grants[1].0.object, b);
}

// ---------------------------------------------------------------------------------------------
// Family errors and determinism
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010: the zone entry function refuses an instruction of the other family and any
/// other op with the pinned error.
#[test]
fn zone_entry_rejects_other_families() {
    let h = Host::new();
    let gain = Instruction::GainLife {
        player: controller(),
        amount: lit(1),
    };
    assert!(
        err_text(direct(zone_exec, &h, &ctx1(), &gain).1).starts_with("wrong instruction family: ")
    );
    let counters = Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects: objs(),
        kind: "test.counter".to_owned(),
        count: lit(1),
    };
    assert!(
        err_text(direct(zone_exec, &h, &ctx1(), &counters).1)
            .starts_with("wrong instruction family: ")
    );
}

/// REQ-CORE-006, CR 101.4: the same instruction on cloned hosts gives identical event logs and
/// hashes; several players act in APNAP order.
#[test]
fn zone_runs_are_deterministic() {
    let mut h = Host::with(3, 3, 5);
    for owner in 1..=3 {
        library(&mut h, owner, 3);
        hand(&mut h, owner, 2);
    }
    let ins = Instruction::Mill {
        player: all_players(),
        count: lit(2),
    };
    let a = ordered_graveyards(&h, &ins, &[3, 1, 2]);
    let b = ordered_graveyards(&h.clone(), &ins, &[3, 1, 2]);
    assert_eq!(a.hash(), b.hash());
    let (a, b) = (a.done(), b.done());
    assert_eq!(a.events.log(), b.events.log());
    // APNAP: player 3 (active) first, then 1, then 2, in one batch (CR 608.2f).
    let owners: Vec<PlayerId> = one_batch(&a)
        .into_iter()
        .map(|(id, _)| h.zones.object(id).unwrap().owner)
        .collect();
    assert_eq!(owners, vec![p(3), p(3), p(1), p(1), p(2), p(2)]);
}

/// REQ-DSL-011: a malformed spec (upTo with min) is refused by request generation; the run
/// fails and changes nothing.
#[test]
fn malformed_spec_fails_cleanly() {
    let mut h = Host::new();
    let a = h.card(1, ZoneKind::Graveyard);
    let ctx = ctx_with(1, &[a], &[]);
    let ins = Instruction::Move {
        attacking: None,
        face_down_as: None,
        enter_as: None,
        attached_to: None,
        entry_counters: None,
        objects: objs(),
        to_zone: Zone::Exile,
        position: None,
        face_down: None,
        tapped: None,
        under_control_of: None,
        transformed: None,
        choice: Some(ChoiceSpec {
            min: Some(lit(0)),
            max: Some(lit(1)),
            up_to: Some(true),
            ..spec(controller(), ChoiceKind::Objects)
        }),
    };
    assert!(matches!(
        zrun(&h, &ctx, &ins, &[]),
        Run::Failed(ChoiceError::InvalidSpec(_))
    ));
}

/// REQ-DSL-003, REQ-DSL-010: a malformed expression (X without a value) is an interpreter
/// error, not an ignored part.
#[test]
fn malformed_expression_is_an_error() {
    let h = Host::new();
    let ins = Instruction::Draw {
        player: controller(),
        count: ValueExpressionAST::X,
    };
    assert!(err_text(direct(zone_exec, &h, &ctx1(), &ins).1).starts_with("interpreter: "));
}

/// REQ-DSL-010, REQ-DSL-011, CR 701.23a: a search by reference, a spec's `revealTo` passed to
/// the request, and a search to a non-zone destination refused as unsupported.
#[test]
fn search_by_reference_reveal_to_and_unsupported_destination() {
    let mut h = Host::new();
    let lib = library(&mut h, 1, 3);
    let ctx = ctx_with(1, &[lib[1], lib[2]], &[]);
    let s = ChoiceSpec {
        reveal_to: Some(opponents()),
        ..spec(controller(), ChoiceKind::Objects)
    };
    let ins = search(objs(), 1, Some(s));
    let req = zrun(&h, &ctx, &ins, &[]).pending();
    assert_eq!((req.min, req.max), (0, 1));
    assert_eq!(req.reveal_to, vec![p(2)]);
    let out = zrun(&h, &ctx, &ins, &[select(&[lib[2]])]).done();
    assert_eq!(out.zone(ZoneId::Hand(p(1))).len(), 1);
    let bad = Instruction::SearchLibrary {
        attached_to: None,
        entry_counters: None,
        face_down: None,
        link_id: None,
        different_names: None,
        shares: None,
        max_total_mana_value: None,
        one_of_each: None,
        named_as_each: None,
        aura_for: None,
        remainder_zone: None,
        split_chooser: None,
        split_count: None,
        remainder_tapped: None,
        shuffle_first: None,
        include_graveyard: None,
        include_hand: None,
        under_control_of: None,
        tapped: None,
        reveal: None,
        player: controller(),
        selector: objs(),
        count: lit(1),
        to_zone: Zone::OutsideGame,
        position: None,
        choice: None,
    };
    assert!(err_text(direct(zone_exec, &h, &ctx, &bad).1).starts_with("unsupported by effects: "));
}

/// REQ-DSL-011, REQ-CORE-006: a random search picks with the host's PRNG only.
#[test]
fn search_random_uses_prng() {
    let mut h = Host::new();
    library(&mut h, 1, 4);
    let ins = search(
        filter(&[Zone::Library], None),
        2,
        Some(random_spec(ChoiceKind::Objects)),
    );
    let a = zrun(&h, &ctx1(), &ins, &[]).done();
    let b = zrun(&h, &ctx1(), &ins, &[]).done();
    assert_eq!(a.random_calls, vec![4, 3]);
    assert_eq!(a.submitted, b.submitted);
    assert_eq!(a.zone(ZoneId::Hand(p(1))).len(), 2);
}

/// REQ-DSL-014. Surveil allows the rest to be reordered but none to be put on bottom.
#[test]
fn req_dsl_014_surveil_orders_the_rest_on_top() {
    let mut h = Host::new();
    let lib = library(&mut h, 1, 3);
    let ctx = ctx_with(1, &lib[..2], &[]);
    let mut choice = ChoiceSpec::new(controller(), ChoiceKind::Objects);
    choice.max = Some(ValueExpressionAST::Literal(0));
    let ins = Instruction::PutOnTopOrBottom {
        objects: objs(),
        player: controller(),
        choice: Some(choice),
    };
    let request = zrun(&h, &ctx, &ins, &[]).pending();
    assert_eq!(request.choice_type, ChoiceType::OrderCards);
    let order = ChoiceResponse::SubmitOrdering {
        top: vec![lib[1], lib[0]],
        bottom: vec![],
        graveyard: vec![],
    };
    let out = zrun(&h, &ctx, &ins, &[order]).done();
    assert_eq!(
        out.zone(ZoneId::Library(p(1))),
        vec![lib[1], lib[0], lib[2]]
    );
}

/// REQ-DSL-010, REQ-CORE-004. Reveal only the cards chosen in the search,
/// keeping the selected card known in hand across the new object identity.
#[test]
fn search_reveal_preserves_private_library() {
    let mut h = Host::new();
    let hidden = h.card(1, ZoneKind::Library);
    let show = h.card(1, ZoneKind::Library);
    let mut action = search(filter(&[Zone::Library], None), 1, None);
    if let Instruction::SearchLibrary { reveal, .. } = &mut action {
        *reveal = Some(true);
    }
    let input = [select(&[show])];
    let out = zrun(&h, &ctx1(), &action, &input).done();
    let id = out.now(h.card_of(show)).unwrap();
    assert_eq!(
        out.knowledge.known_to(&out.zones, id).unwrap(),
        BTreeSet::from([p(1), p(2)])
    );
    assert_eq!(
        out.knowledge.known_to(&out.zones, hidden).unwrap(),
        BTreeSet::from([p(1)])
    );
    assert_resume_matches(zone_exec, &h, &ctx1(), &action, &input);
}

/// REQ-DSL-010, CR 608.2h, 121.2c. Individual counts include zero.
#[test]
fn req_dsl_010_recipient_counts_draw_mill_and_discard() {
    let mut h = Host::new();
    hand(&mut h, 2, 1);
    library(&mut h, 1, 3);
    library(&mut h, 2, 3);
    let count = ValueExpressionAST::PlayerAttr {
        reference: ReferenceAST::Bound {
            var: "$effectRecipient".to_owned(),
        },
        attr: fineprint_dsl::expr::PlayerAttr::HandSize,
    };
    let draw = Instruction::Draw {
        player: all_players(),
        count: count.clone(),
    };
    let out = zrun(&h, &ctx1(), &draw, &[]).done();
    assert!(out.zone(ZoneId::Hand(p(1))).is_empty());
    assert_eq!(out.zone(ZoneId::Hand(p(2))).len(), 2);
    let mill = Instruction::Mill {
        player: all_players(),
        count: count.clone(),
    };
    let out = zrun(&h, &ctx1(), &mill, &[]).done();
    assert!(out.zone(ZoneId::Graveyard(p(1))).is_empty());
    assert_eq!(out.zone(ZoneId::Graveyard(p(2))).len(), 1);
    let discard = Instruction::Discard {
        player: all_players(),
        count,
        choice: None,
    };
    let out = zrun(&h, &ctx1(), &discard, &[]).done();
    assert!(out.zone(ZoneId::Hand(p(2))).is_empty());
    assert_eq!(out.zone(ZoneId::Graveyard(p(2))).len(), 1);
}

/// REQ-DSL-010. CR 201.2b, 701.23b. Finding nothing is legal.
/// Once one card has been found, its names leave the next candidate set.
#[test]
fn req_dsl_010_search_distinct_candidates_and_split_after_reveal() {
    use crate::choice::{ChoiceOption, ChoiceOptions};
    let mut h = Host::new();
    let cards = library(&mut h, 1, 3);
    let [one, two, three] = [
        h.card_of(cards[0]),
        h.card_of(cards[1]),
        h.card_of(cards[2]),
    ];
    let name = h.cards[&one].name.clone();
    h.cards.get_mut(&two).unwrap().name = name;
    let mut ins = search(filter(&[Zone::Library], None), 3, None);
    let Instruction::SearchLibrary {
        different_names,
        reveal,
        remainder_zone,
        split_chooser,
        ..
    } = &mut ins
    else {
        unreachable!()
    };
    *different_names = Some(true);
    *reveal = Some(true);
    *remainder_zone = Some(Zone::Graveyard);
    *split_chooser = Some(opponents());
    let args = ctx1();
    let out = zrun(&h, &args, &ins, &[select(&[])]).done();
    assert_eq!(out.zone(ZoneId::Library(p(1))), cards);
    let mut answers = vec![select(&[cards[0]])];
    let next = zrun(&h, &args, &ins, &answers).pending();
    assert_eq!((next.chooser, next.min, next.max), (p(1), 0, 1));
    assert_eq!(
        next.options,
        ChoiceOptions::Enumerated(vec![ChoiceOption::Object(cards[2])])
    );
    answers.push(select(&[cards[2]]));
    let next = zrun(&h, &args, &ins, &answers).pending();
    assert_eq!((next.chooser, next.min, next.max), (p(2), 1, 1));
    answers.push(select(&[cards[2]]));
    let out = zrun(&h, &args, &ins, &answers).done();
    assert_eq!(out.submitted.len(), 1);
    assert_eq!(out.where_is(three), Some(ZoneId::Hand(p(1))));
    assert_eq!(out.where_is(one), Some(ZoneId::Graveyard(p(1))));
    assert_eq!(out.where_is(two), Some(ZoneId::Library(p(1))));
    assert_eq!(
        out.knowledge
            .known_to(&out.zones, out.now(three).unwrap())
            .unwrap(),
        BTreeSet::from([p(1), p(2)])
    );
    assert_eq!(
        out.knowledge.known_to(&out.zones, cards[1]).unwrap(),
        BTreeSet::from([p(1)])
    );
    assert_resume_matches(zone_exec, &h, &args, &ins, &answers);
}

/// REQ-DSL-010. CR 609.3, 701.23d. The first destination still
/// applies when there aren't enough cards to fill both destinations.
#[test]
fn req_dsl_010_search_split_one_card_has_one_destination() {
    let mut h = Host::new();
    let card = h.card(1, ZoneKind::Library);
    let mut ins = search(filter(&[Zone::Library], None), 2, None);
    let Instruction::SearchLibrary { remainder_zone, .. } = &mut ins else {
        unreachable!()
    };
    *remainder_zone = Some(Zone::Graveyard);
    let out = zrun(&h, &ctx1(), &ins, &[]).done();
    assert_eq!(out.where_is(h.card_of(card)), Some(ZoneId::Hand(p(1))));
    assert!(out.zone(ZoneId::Graveyard(p(1))).is_empty());
}

/// REQ-DSL-010, CR 701.23a. A different player searches the library.
/// Only the chooser learns the identities of the unselected cards.
#[test]
fn req_dsl_010_search_opposing_library_is_private() {
    let mut h = Host::new();
    let own = h.card(1, ZoneKind::Library);
    let spell = h.card(2, ZoneKind::Library);
    let other = h.card(2, ZoneKind::Library);
    let mut pick = ChoiceSpec::new(controller(), ChoiceKind::Objects);
    pick.hidden = Some(true);
    pick.reveal_to = Some(controller());
    let mut ins = search(filter(&[Zone::Library], None), 1, Some(pick));
    if let Instruction::SearchLibrary {
        player, to_zone, ..
    } = &mut ins
    {
        *player = opponents();
        *to_zone = Zone::Exile;
    }
    let req = zrun(&h, &ctx1(), &ins, &[]).pending();
    assert_eq!(req.chooser, p(1));
    assert_eq!(req.reveal_to, [p(1)]);
    assert!(req.hidden);
    assert_eq!((req.min, req.max), (1, 1));
    let out = zrun(&h, &ctx1(), &ins, &[select(&[spell])]).done();
    assert_eq!(
        out.knowledge.known_to(&out.zones, other).unwrap(),
        BTreeSet::from([p(1)])
    );
    assert!(out.knowledge.known_to(&out.zones, own).unwrap().is_empty());
    assert!(!out.zones.contents(ZoneId::Library(p(2))).contains(&spell));
    assert_resume_matches(zone_exec, &h, &ctx1(), &ins, &[select(&[spell])]);
}

/// REQ-DSL-010, REQ-CORE-006. CR 608.2d, 609.3. A targeted player
/// chooses privately among their own cards. Exact choices clamp to
/// the available cards and never include the caster's hand.
#[test]
fn req_dsl_010_targeted_exile_preserves_chooser_privacy_and_count() {
    let mut h = Host::new();
    let own = hand(&mut h, 1, 2);
    let theirs = hand(&mut h, 2, 3);
    let mut ctx = ctx1();
    ctx.targets.push(Some(Referent::Player(p(2))));
    let ins: Instruction = serde_json::from_value(serde_json::json!({
        "op":"MOVE","toZone":"EXILE",
        "objects":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"TARGET","slot":0}},
        "choice":{"kind":"OBJECTS","chooser":{"ref":"TARGET","slot":0},
            "min":{"LITERAL":2},"max":{"LITERAL":2},"hidden":true}
    }))
    .unwrap();
    let req = zrun(&h, &ctx, &ins, &[]).pending();
    assert_eq!(req.chooser, p(2));
    assert!(req.hidden);
    assert_eq!((req.min, req.max), (2, 2));
    let picks = [select(&theirs[..2])];
    let out = zrun(&h, &ctx, &ins, &picks).done();
    assert_resume_matches(zone_exec, &h, &ctx, &ins, &picks);
    assert_eq!(out.zone(ZoneId::Hand(p(2))), vec![theirs[2]]);
    let final_state = zrun(&out, &ctx, &ins, &[]).done();
    assert!(final_state.zone(ZoneId::Hand(p(2))).is_empty());
    assert_eq!(final_state.zone(ZoneId::Hand(p(1))), own);
    assert_eq!(final_state.zone(ZoneId::Exile).len(), 3);
}

/// REQ-DSL-010, REQ-CORE-006. CR 400.3, 401.4. A stolen object goes
/// to the owner's library. The chooser is specified independently.
#[test]
fn req_dsl_010_library_end_choice_checks_owner_and_decider() {
    for from in [ZoneKind::Battlefield, ZoneKind::Stack, ZoneKind::Graveyard] {
        let mut h = Host::new();
        let original = library(&mut h, 2, 1)[0];
        let object = h.create_full(2, 1, from, &["Artifact"], None);
        let card = h.card_of(object);
        let mut ctx = ctx1();
        ctx.targets.push(Some(Referent::Object(object)));
        let target = ReferenceAST::Target { slot: 0 };
        for chooser in [1, 2] {
            let player = if chooser == 1 {
                controller()
            } else {
                PlayerSelectorAST::Ref(ReferenceAST::OwnerOf {
                    of: Box::new(target.clone()),
                })
            };
            let ins = Instruction::PutOnTopOrBottom {
                objects: ObjectSelectorAST::Ref(target.clone()),
                player,
                choice: None,
            };
            let req = zrun(&h, &ctx, &ins, &[]).pending();
            assert_eq!(req.chooser, p(chooser));
            assert_eq!((req.min, req.max), (0, 1));
            for bottom in [false, true] {
                let answer = [if bottom {
                    select(&[object])
                } else {
                    select(&[])
                }];
                let out = zrun(&h, &ctx, &ins, &answer).done();
                let new = out.zone(ZoneId::Library(p(2)));
                assert_eq!(new.len(), 2);
                assert_eq!(new[usize::from(!bottom)], original);
                assert_eq!(out.card_of(new[usize::from(bottom)]), card);
                assert_resume_matches(zone_exec, &h, &ctx, &ins, &answer);
            }
        }
    }
}

/// REQ-DSL-010. CR 110.2a, 701.23. Enter under the stated
/// controller while retaining the original ownership.
#[test]
fn req_dsl_010_search_controller_of_entry() {
    let mut h = Host::new();
    let old = h.create_full(1, 1, ZoneKind::Library, &["Creature"], Some((2, 2)));
    let card = h.card_of(old);
    let mut ins = search(filter(&[Zone::Library], None), 1, None);
    if let Instruction::SearchLibrary {
        to_zone,
        under_control_of,
        ..
    } = &mut ins
    {
        *to_zone = Zone::Battlefield;
        *under_control_of = Some(opponents());
    }
    let out = zrun(&h, &ctx1(), &ins, &[]).done();
    let current = out.zones.object(out.now(card).unwrap()).unwrap();
    assert_eq!(current.controller, p(2));
    assert_eq!(current.owner, p(1));
    if let Instruction::SearchLibrary { to_zone, .. } = &mut ins {
        *to_zone = Zone::Hand;
    }
    assert!(serde_json::to_value(ins).is_err());
}
