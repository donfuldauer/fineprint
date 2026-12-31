// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the counter family of effect instructions (REQ-DSL-010, REQ-DSL-011,
// REQ-SUB-002, REQ-EVENT-001, REQ-CORE-006): PUT_COUNTERS, REMOVE_COUNTERS, MOVE_COUNTERS,
// PROLIFERATE, `ensure_counter_rules` and `resolve_rad_counters`. The test host `THost`
// (shared with tokens_tests.rs) wraps the zone tests' `Host` (real GameState, Zones,
// Permanents, EventState, LkiStore, Knowledge and ReplacementRegistry; `emit` runs the real
// `replacement::process_batch`) and adds the `TokenHost` seam: full characteristics per card,
// token flags, subtype grants and copy-token cards. Synthetic cards only (`test.*` names).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::encode::encode_to_vec;
use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{CardId, EffectId, ObjectId, PlayerId};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::{DurationAST, Instruction};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, ReferenceAST, SelectorFilter, ValueExpressionAST, Zone,
};
use fineprint_dsl::vocab::RulesVocabulary;

use super::zones_tests::{Def, Host, ctx_with, err_text, lit, objs, other, p, random_spec, select};
use super::*;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceResponse, ChoiceSession, ChoiceType, Interrupt,
    PendingChoiceRequest, Status,
};
use crate::events::{
    CounterTarget, DamageTarget, EventBatch, EventContext, GameEvent, History, ZoneChangeCause,
};
use crate::interp::{EvalContext, InterpEnv, ObjectView, PlayerStat, Referent};
use crate::knowledge::Knowledge;
use crate::layers::CopyException;
use crate::memory::{CharacteristicsProvider, Memory};
use crate::objects::Characteristics;
use crate::replacement::{
    Action, BusEventKind, BusReport, EventMatcher, ReplacementEffect, ReplacementRegistry,
    process_batch,
};
use crate::txn::Transactional;
use crate::zones::{MoveRequest, ZoneId, ZoneKind, Zones};

// ---------------------------------------------------------------------------------------------
// The token-capable test host
// ---------------------------------------------------------------------------------------------

/// Characteristics with the given values (R5: synthetic names only).
pub(super) fn chars(
    name: &str,
    types: &[&str],
    subtypes: &[&str],
    pt: Option<(i64, i64)>,
) -> Characteristics {
    let set = |xs: &[&str]| {
        xs.iter()
            .map(|s| (*s).to_owned())
            .collect::<BTreeSet<String>>()
    };
    Characteristics {
        names: BTreeSet::from([name.to_owned()]),
        mana_cost: None,
        color_indicator: None,
        colors: ColorBitmask::NONE,
        supertypes: BTreeSet::new(),
        card_types: set(types),
        subtypes: set(subtypes),
        rules_text: TextTokenStream::default(),
        abilities: Vec::new(),
        power: pt.map(|(x, _)| ValueExpressionAST::Literal(x)),
        toughness: pt.map(|(_, y)| ValueExpressionAST::Literal(y)),
        loyalty: None,
        defense: None,
        hand_modifier: None,
        life_modifier: None,
    }
}

/// The color bits of color words.
pub(super) fn bits_of(words: &[String]) -> ColorBitmask {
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
    ColorBitmask::new(bits).unwrap()
}

/// The characteristics of a token face (CR 111.3).
pub(super) fn face_chars(f: &TokenFaceSpec) -> Characteristics {
    let set = |xs: &[String]| xs.iter().cloned().collect::<BTreeSet<String>>();
    Characteristics {
        names: BTreeSet::from([f.name.clone()]),
        colors: bits_of(&f.colors),
        supertypes: set(&f.supertypes),
        card_types: set(&f.card_types),
        subtypes: set(&f.subtypes),
        power: f.power.map(ValueExpressionAST::Literal),
        toughness: f.toughness.map(ValueExpressionAST::Literal),
        ..chars("", &[], &[], None)
    }
}

fn literal(c: &Option<ValueExpressionAST>) -> Option<i64> {
    match c {
        Some(ValueExpressionAST::Literal(n)) => Some(*n),
        _ => None,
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

/// The characteristics snapshot the bus uses for LKI capture.
struct Provider<'a> {
    zones: Zones,
    cards: &'a BTreeMap<CardId, Def>,
    chars: &'a BTreeMap<CardId, Characteristics>,
}

impl CharacteristicsProvider for Provider<'_> {
    fn characteristics(&self, id: ObjectId) -> Option<Characteristics> {
        let card = self.zones.object(id)?.card;
        self.chars
            .get(&card)
            .cloned()
            .or_else(|| self.cards.get(&card).map(Def::characteristics))
    }
}

/// The zone tests' host plus the `TokenHost` records.
#[derive(Clone, Debug)]
pub(super) struct THost {
    pub(super) h: Host,
    /// Full characteristics by card (tokens and cards with subtypes); others use `h.cards`.
    pub(super) chars: BTreeMap<CardId, Characteristics>,
    /// The spec each registered token card was created from.
    pub(super) specs: BTreeMap<CardId, TokenSpec>,
    /// Host token definitions (`tokenDef`).
    pub(super) defs: BTreeMap<String, TokenSpec>,
    /// Subtypes granted by `grant_subtype`.
    pub(super) granted: BTreeMap<ObjectId, BTreeSet<String>>,
    /// Every `grant_subtype` call.
    pub(super) grant_calls: Vec<(ObjectId, String)>,
    /// Every `copy_token_card` call.
    pub(super) copy_calls: Vec<(ObjectId, Vec<CopyException>)>,
    /// Sources `copy_token_card` refuses (CR 111.12).
    pub(super) uncopyable: BTreeSet<ObjectId>,
}

impl THost {
    /// Two players, player 1 active.
    pub(super) fn new() -> THost {
        THost {
            h: Host::new(),
            chars: BTreeMap::new(),
            specs: BTreeMap::new(),
            defs: BTreeMap::new(),
            granted: BTreeMap::new(),
            grant_calls: Vec::new(),
            copy_calls: Vec::new(),
            uncopyable: BTreeSet::new(),
        }
    }

    /// A synthetic object with full characteristics in a zone of `kind`.
    pub(super) fn obj(
        &mut self,
        owner: u64,
        controller: u64,
        kind: ZoneKind,
        c: Characteristics,
    ) -> ObjectId {
        let types: Vec<&str> = c.card_types.iter().map(String::as_str).collect();
        let pt = literal(&c.power).zip(literal(&c.toughness));
        let id = self.h.create_full(owner, controller, kind, &types, pt);
        let card = self.h.card_of(id);
        self.chars.insert(card, c);
        id
    }

    /// A synthetic 2/2 creature on the battlefield.
    pub(super) fn creature(&mut self, controller: u64) -> ObjectId {
        self.h.creature(controller, 2, 2)
    }

    /// Executes `event` directly (no bus), for setup.
    pub(super) fn setup(&mut self, event: GameEvent) {
        self.h.setup(event);
    }

    /// Puts `n` counters of `kind` on `target` directly (setup).
    pub(super) fn give(&mut self, target: CounterTarget, kind: &str, n: i64) {
        self.setup(GameEvent::AddCounters {
            target,
            kind: kind.to_owned(),
            amount: n,
        });
    }

    pub(super) fn ocount(&self, o: ObjectId, kind: &str) -> i64 {
        self.h.events.markers().counter(o, kind)
    }

    pub(super) fn pcount(&self, n: u64, kind: &str) -> i64 {
        self.h.game.player(p(n)).unwrap().counter(kind)
    }

    /// The registry effects (description, source), ascending id.
    pub(super) fn effects(&self) -> Vec<(String, Option<ObjectId>)> {
        self.h
            .registry
            .ids()
            .into_iter()
            .filter_map(|id| self.h.registry.get(id))
            .map(|e| (e.description.clone(), e.source))
            .collect()
    }

    /// Every submitted batch, as events.
    pub(super) fn submitted(&self) -> Vec<Vec<GameEvent>> {
        self.h
            .submitted
            .iter()
            .map(|b| b.events().iter().map(|i| i.event().clone()).collect())
            .collect()
    }

    /// The tokens on the battlefield, ascending.
    pub(super) fn tokens(&self) -> Vec<ObjectId> {
        let set: BTreeSet<ObjectId> = self
            .h
            .zones
            .contents(ZoneId::Battlefield)
            .into_iter()
            .filter(|id| {
                let card = self.h.zones.object(*id).unwrap().card;
                self.h.events.markers().is_token(card)
            })
            .collect();
        set.into_iter().collect()
    }

    fn view(&self, id: ObjectId) -> Option<ObjectView> {
        let r = self.h.zones.object(id)?;
        let mut v = match self.chars.get(&r.card) {
            Some(c) => {
                let mut v = ObjectView::new(id, zone_of(r.zone), r.owner, c.clone());
                v.controller = r.rules_controller();
                v.power = literal(&c.power);
                v.toughness = literal(&c.toughness);
                v.face_down = r.face_down;
                v.tapped = self
                    .h
                    .permanents
                    .get(id)
                    .is_some_and(|pm| pm.status().tapped);
                v
            }
            None => self.h.object(id)?,
        };
        v.is_token = self.h.events.markers().is_token(r.card);
        v.counters = self.h.events.markers().counters(id);
        if let Some(extra) = self.granted.get(&id) {
            v.characteristics.subtypes.extend(extra.iter().cloned());
        }
        Some(v)
    }
}

impl Transactional for THost {
    fn state_hash(&self) -> Digest {
        let mut bytes = encode_to_vec(&self.h.state_hash());
        bytes.extend(
            format!(
                "{:?}",
                (
                    &self.chars,
                    &self.specs,
                    &self.granted,
                    &self.grant_calls,
                    &self.copy_calls,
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

impl InterpEnv for THost {
    fn players(&self) -> Vec<PlayerId> {
        self.h.players()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.h.active_player()
    }
    fn turn_number(&self) -> u64 {
        self.h.turn_number()
    }
    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        self.h.objects_in(zone)
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        if self.h.abilities.contains_key(&id) {
            return self.h.object(id);
        }
        self.view(id)
    }
    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        self.h.lki(id)
    }
    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64> {
        self.h.player_stat(player, stat)
    }
    fn devotion(&self, player: PlayerId, colors: &[String]) -> i64 {
        self.h.devotion(player, colors)
    }
    fn has_max_speed(&self, player: PlayerId) -> bool {
        self.h.has_max_speed(player)
    }
    fn history(&self) -> &History {
        self.h.history()
    }
    fn attached_to(&self, object: ObjectId) -> Option<Referent> {
        self.h.attached_to(object)
    }
    fn defending_player(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.h.defending_player(attacker)
    }
    fn memory(&self, object: ObjectId) -> Option<&Memory> {
        self.h.memory(object)
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        self.h.spells_cast_this_turn()
    }
    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        self.h.creatures_died_this_turn()
    }
    fn mana_spent_to_cast(&self, spell: ObjectId, color: Option<&str>) -> i64 {
        self.h.mana_spent_to_cast(spell, color)
    }
    fn text_token_value(&self, source: ObjectId, token_id: &str) -> Option<String> {
        self.h.text_token_value(source, token_id)
    }
}

impl EffectHost for THost {
    fn zones(&self) -> &Zones {
        &self.h.zones
    }
    fn knowledge(&self) -> &Knowledge {
        &self.h.knowledge
    }
    fn knowledge_mut(&mut self) -> &mut Knowledge {
        &mut self.h.knowledge
    }
    fn emit(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        self.h.submitted.push(batch.clone());
        let provider = Provider {
            zones: self.h.zones.clone(),
            cards: &self.h.cards,
            chars: &self.chars,
        };
        let mut ctx = EventContext {
            game: &mut self.h.game,
            zones: &mut self.h.zones,
            ids: &mut self.h.ids,
            permanents: &mut self.h.permanents,
            memories: &mut self.h.memories,
            lki: &mut self.h.lki,
            events: &mut self.h.events,
            provider: &provider,
        };
        process_batch(&mut ctx, &mut self.h.registry, &batch, false, choices)
            .map_err(Interrupt::from)
    }
    fn registry_mut(&mut self) -> &mut ReplacementRegistry {
        &mut self.h.registry
    }
    fn next_effect_id(&mut self) -> EffectId {
        self.h.next_effect_id()
    }
    fn random_below(&mut self, n: u64) -> u64 {
        self.h.random_below(n)
    }
    fn shuffle_library(&mut self, player: PlayerId) -> Result<(), ChoiceError> {
        self.h.shuffle_library(player)
    }
    fn prohibited(&self, what: &Prohibited) -> bool {
        EffectHost::prohibited(&self.h, what)
    }
    fn duration_already_ended(&self, duration: &DurationAST, source: Option<ObjectId>) -> bool {
        self.h.duration_already_ended(duration, source)
    }
    fn grant_play_permission(
        &mut self,
        grant: PlayPermission,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.h.grant_play_permission(grant, duration)
    }
    fn schedule_exile_return(
        &mut self,
        ret: ExileReturn,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.h.schedule_exile_return(ret, duration)
    }
    fn expire_effect(
        &mut self,
        effect: EffectId,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.h.expire_effect(effect, duration)
    }
    fn clear_damage_and_remove_from_combat(&mut self, object: ObjectId) -> Result<(), ChoiceError> {
        self.h.clear_damage_and_remove_from_combat(object)
    }
    fn pay_unless_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        self.h.pay_unless_cost(choices, payer, cost, source)
    }
}

impl TokenHost for THost {
    fn vocabulary(&self) -> &RulesVocabulary {
        RulesVocabulary::bundled().unwrap()
    }
    fn object_counters(&self, object: ObjectId) -> BTreeMap<String, i64> {
        if self.h.zones.object(object).is_none() {
            return BTreeMap::new();
        }
        self.h.events.markers().counters(object)
    }
    fn player_counters(&self, player: PlayerId) -> BTreeMap<String, i64> {
        self.h
            .game
            .player(player)
            .map(|pl| pl.counters().clone())
            .unwrap_or_default()
    }
    fn token_definition(&self, id: &str) -> Option<TokenSpec> {
        self.defs.get(id).cloned()
    }
    fn register_token_card(&mut self, spec: &TokenSpec) -> Result<CardId, ChoiceError> {
        self.h.next_card += 1;
        let card = CardId::new(self.h.next_card);
        self.chars.insert(card, face_chars(&spec.front));
        self.specs.insert(card, spec.clone());
        Ok(card)
    }
    fn copy_token_card(
        &mut self,
        source: ObjectId,
        exceptions: &[CopyException],
    ) -> Result<Option<CardId>, ChoiceError> {
        self.copy_calls.push((source, exceptions.to_vec()));
        if self.uncopyable.contains(&source) {
            return Ok(None);
        }
        let Some(r) = self.h.zones.object(source) else {
            return Ok(None);
        };
        // CR 707.2: copiable values only (the printed characteristics), never counters or
        // status.
        let mut c = self
            .chars
            .get(&r.card)
            .cloned()
            .or_else(|| self.h.cards.get(&r.card).map(Def::characteristics))
            .unwrap();
        for e in exceptions {
            match e {
                CopyException::SetNames(n) => c.names = n.clone(),
                CopyException::SetColors(b) => c.colors = *b,
                CopyException::SetSupertypes(s) => c.supertypes = s.clone(),
                CopyException::SetCardTypes(s) => c.card_types = s.clone(),
                CopyException::SetSubtypes(s) => c.subtypes = s.clone(),
                CopyException::AddSupertypes(s) => c.supertypes.extend(s.iter().cloned()),
                CopyException::RemoveSupertypes(s) => c.supertypes.retain(|name| !s.contains(name)),
                CopyException::AddCardTypes(s) => c.card_types.extend(s.iter().cloned()),
                CopyException::AddSubtypes(s) => c.subtypes.extend(s.iter().cloned()),
                CopyException::SetPower(v) => c.power = Some(v.clone()),
                CopyException::SetToughness(v) => c.toughness = Some(v.clone()),
                _ => {}
            }
        }
        self.h.next_card += 1;
        let card = CardId::new(self.h.next_card);
        self.chars.insert(card, c);
        Ok(Some(card))
    }
    fn grant_subtype(&mut self, object: ObjectId, subtype: &str) -> Result<(), ChoiceError> {
        self.grant_calls.push((object, subtype.to_owned()));
        self.granted
            .entry(object)
            .or_default()
            .insert(subtype.to_owned());
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Drivers
// ---------------------------------------------------------------------------------------------

/// The entry function under test.
pub(super) type TExec =
    fn(&mut THost, &mut ChoiceContext<'_>, &EvalContext, &Instruction) -> Result<(), Interrupt>;

pub(super) fn counter_exec(
    h: &mut THost,
    ch: &mut ChoiceContext<'_>,
    c: &EvalContext,
    i: &Instruction,
) -> Result<(), Interrupt> {
    execute_counter_instruction(h, ch, c, i)
}

pub(super) fn token_exec(
    h: &mut THost,
    ch: &mut ChoiceContext<'_>,
    c: &EvalContext,
    i: &Instruction,
) -> Result<(), Interrupt> {
    execute_token_instruction(h, ch, c, i)
}

/// The result of a session run.
#[derive(Debug)]
pub(super) enum TRun {
    Done(Box<THost>, Digest),
    Pending(Box<PendingChoiceRequest>),
    Failed(ChoiceError),
}

impl TRun {
    pub(super) fn done(self) -> THost {
        match self {
            TRun::Done(h, _) => *h,
            other => panic!("expected done, got {other:?}"),
        }
    }
    pub(super) fn hash(&self) -> Digest {
        match self {
            TRun::Done(_, d) => *d,
            other => panic!("expected done, got {other:?}"),
        }
    }
    pub(super) fn pending(self) -> PendingChoiceRequest {
        match self {
            TRun::Pending(r) => *r,
            other => panic!("expected pending, got {other:?}"),
        }
    }
}

/// Runs `ins` through a `ChoiceSession` replay with `answers`.
pub(super) fn trun(
    exec: TExec,
    host: &THost,
    ctx: &EvalContext,
    ins: &Instruction,
    answers: &[ChoiceResponse],
) -> TRun {
    let c = ctx.clone();
    let i = ins.clone();
    let proc = move |h: &mut THost, ch: &mut ChoiceContext<'_>| exec(h, ch, &c, &i);
    match ChoiceSession::replay(host.clone(), proc, answers) {
        Ok(session) => {
            let hash = session.state_hash();
            match session.status() {
                Status::Done { state, .. } => TRun::Done(Box::new(state.clone()), hash),
                Status::Pending(r) => TRun::Pending(Box::new(r.clone())),
            }
        }
        Err(e) => TRun::Failed(e),
    }
}

/// Runs `ins` once, answering every question with its default; returns the host and the
/// result.
pub(super) fn tdirect(
    exec: TExec,
    host: &THost,
    ctx: &EvalContext,
    ins: &Instruction,
) -> (THost, Result<(), Interrupt>) {
    let mut h = host.clone();
    let mut ch = ChoiceContext::auto_default();
    let r = exec(&mut h, &mut ch, ctx, ins);
    (h, r)
}

/// Asserts that a step-by-step session reaches the same state hash as a one-shot replay of
/// the same answers (REQ-CORE-006).
pub(super) fn assert_tresume(
    exec: TExec,
    host: &THost,
    ctx: &EvalContext,
    ins: &Instruction,
    answers: &[ChoiceResponse],
) {
    let c = ctx.clone();
    let i = ins.clone();
    let proc = move |h: &mut THost, ch: &mut ChoiceContext<'_>| exec(h, ch, &c, &i);
    let mut session = ChoiceSession::start(host.clone(), proc).unwrap();
    for a in answers {
        let id = session.pending().expect("a pending request").request_id;
        session.submit(id, a.clone()).unwrap();
    }
    assert!(session.pending().is_none());
    let replayed = trun(exec, host, ctx, ins, answers);
    assert_eq!(session.state_hash(), replayed.hash());
}

/// A context controlled by `controller` with `$objs` bound to `refs`.
pub(super) fn ctx_refs(controller: u64, refs: Vec<Referent>) -> EvalContext {
    let mut c = EvalContext::new(p(controller));
    c.bindings.insert("$objs".to_owned(), refs);
    c
}

fn put(kind: &str, n: i64) -> Instruction {
    Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects: objs(),
        kind: kind.to_owned(),
        count: lit(n),
    }
}

fn remove(kind: &str, n: i64) -> Instruction {
    Instruction::RemoveCounters {
        objects: objs(),
        kind: kind.to_owned(),
        count: lit(n),
    }
}

fn mv(kind: &str, n: i64) -> Instruction {
    Instruction::MoveCounters {
        from: objs(),
        to: other(),
        kind: kind.to_owned(),
        count: lit(n),
    }
}

fn prolif(choice: Option<ChoiceSpec>) -> Instruction {
    Instruction::Proliferate { choice }
}

pub(super) fn obj_t(o: ObjectId) -> CounterTarget {
    CounterTarget::Object(o)
}

fn pl_t(n: u64) -> CounterTarget {
    CounterTarget::Player(p(n))
}

pub(super) fn add_ev(target: CounterTarget, kind: &str, amount: i64) -> GameEvent {
    GameEvent::AddCounters {
        target,
        kind: kind.to_owned(),
        amount,
    }
}

fn rm_ev(target: CounterTarget, kind: &str, amount: i64) -> GameEvent {
    GameEvent::RemoveCounters {
        target,
        kind: kind.to_owned(),
        amount,
    }
}

fn to_graveyard(h: &mut THost, o: ObjectId) {
    h.setup(GameEvent::ZoneChange {
        object: o,
        request: MoveRequest::new(ZoneKind::Graveyard),
        cause: ZoneChangeCause::Other,
    });
}

// ---------------------------------------------------------------------------------------------
// PUT_COUNTERS
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-SUB-002 (CR 122.1, CR 101.4): counters on a creature and on players in one
/// batch, players first in APNAP order, then objects.
#[test]
fn put_on_creature_and_players_one_batch_players_first() {
    let mut h = THost::new();
    let c = h.creature(1);
    let ctx = ctx_refs(
        1,
        vec![
            Referent::Object(c),
            Referent::Player(p(2)),
            Referent::Player(p(1)),
        ],
    );
    let (h2, r) = tdirect(counter_exec, &h, &ctx, &put("+1/+1", 2));
    r.unwrap();
    assert_eq!(
        h2.submitted(),
        vec![vec![
            add_ev(pl_t(1), "+1/+1", 2),
            add_ev(pl_t(2), "+1/+1", 2),
            add_ev(obj_t(c), "+1/+1", 2),
        ]]
    );
    assert_eq!(h2.ocount(c, "+1/+1"), 2);
    assert_eq!(h2.pcount(1, "+1/+1"), 2);
    assert_eq!(
        h2.object_counters(c),
        BTreeMap::from([("+1/+1".to_owned(), 2)])
    );
}

#[test]
fn req_dsl_010_divided_counters_resume_as_one_batch() {
    use crate::choice::ChoiceTarget;
    let mut host = THost::new();
    let first = host.creature(1);
    let second = host.creature(1);
    let ctx = ctx_refs(1, vec![Referent::Object(first), Referent::Object(second)]);
    let op = Instruction::PutCounters {
        objects: objs(),
        kind: "charge".into(),
        count: lit(5),
        maximum_total: None,
        up_to: false,
        divided: Some(true),
    };
    let answer = ChoiceResponse::SubmitDivision {
        assignments: vec![
            (ChoiceTarget::Object(first), 2),
            (ChoiceTarget::Object(second), 3),
        ],
    };
    let result = trun(
        counter_exec,
        &host,
        &ctx,
        &op,
        std::slice::from_ref(&answer),
    )
    .done();
    assert_eq!(
        result.submitted(),
        vec![vec![
            add_ev(obj_t(first), "charge", 2),
            add_ev(obj_t(second), "charge", 3)
        ]]
    );
    assert_tresume(counter_exec, &host, &ctx, &op, &[answer]);
}

#[test]
fn req_dsl_010_copy_counters_locks_each_amount_before_one_batch() {
    let mut host = THost::new();
    let first = host.creature(1);
    let second = host.creature(1);
    host.give(obj_t(first), "charge", 2);
    host.give(obj_t(first), "+1/+1", 1);
    host.give(obj_t(second), "charge", 5);
    host.give(pl_t(1), "energy", 4);
    let ctx = ctx_refs(
        1,
        vec![
            Referent::Object(second),
            Referent::Player(p(1)),
            Referent::Object(first),
        ],
    );
    let op = Instruction::CopyCounters {
        each: None,
        or_remove: false,
        from: None,
        objects: objs(),
        kind: None,
    };
    let (result, ok) = tdirect(counter_exec, &host, &ctx, &op);
    ok.unwrap();
    assert_eq!(
        result.submitted(),
        vec![vec![
            add_ev(pl_t(1), "energy", 4),
            add_ev(obj_t(first), "+1/+1", 1),
            add_ev(obj_t(first), "charge", 2),
            add_ev(obj_t(second), "charge", 5)
        ]]
    );
    assert_eq!(result.ocount(second, "charge"), 10);
    let mut ctx = ctx_refs(1, vec![Referent::Object(second)]);
    ctx.source = Some(first);
    let op = Instruction::CopyCounters {
        each: None,
        or_remove: false,
        from: Some(fineprint_dsl::expr::ObjectSelectorAST::Ref(
            fineprint_dsl::expr::ReferenceAST::SelfRef,
        )),
        objects: objs(),
        kind: Some("charge".into()),
    };
    let (result, ok) = tdirect(counter_exec, &host, &ctx, &op);
    ok.unwrap();
    assert_eq!(result.ocount(second, "charge"), 7);
    assert_eq!(result.ocount(second, "+1/+1"), 0);
    assert_eq!(result.ocount(first, "charge"), 2);
}

/// REQ-SUB-002 (CR 122.1, CR 107.14, CR 107.17): open counter kinds (energy, experience, ticket,
/// any string) go on players and objects and register no effect.
#[test]
fn put_open_kinds() {
    let mut h = THost::new();
    let c = h.creature(1);
    let ctx = ctx_refs(1, vec![Referent::Player(p(1)), Referent::Object(c)]);
    for kind in [
        "test.kind",
        "energy",
        "experience",
        "ticket",
        "poison",
        "rad",
    ] {
        let (next, r) = tdirect(counter_exec, &h, &ctx, &put(kind, 3));
        r.unwrap();
        h = next;
        assert_eq!(h.pcount(1, kind), 3);
        assert_eq!(h.ocount(c, kind), 3);
    }
    assert!(h.effects().is_empty());
    assert_eq!(h.player_counters(p(1)).len(), 6);
}

/// REQ-DSL-010 (CR 608.2h, CR 122.1): a count of 0 or less emits nothing.
#[test]
fn put_zero_or_negative_emits_nothing() {
    let mut h = THost::new();
    let c = h.creature(1);
    let ctx = ctx_refs(1, vec![Referent::Object(c), Referent::Player(p(1))]);
    for n in [0, -3] {
        let (h2, r) = tdirect(counter_exec, &h, &ctx, &put("+1/+1", n));
        r.unwrap();
        assert!(h2.submitted().is_empty());
    }
}

/// REQ-DSL-010 (CR 101.3): a gone object is ignored; nothing left means no batch.
#[test]
fn put_ignores_gone_objects() {
    let mut h = THost::new();
    let c = h.creature(1);
    let d = h.creature(1);
    to_graveyard(&mut h, c);
    let ctx = ctx_refs(1, vec![Referent::Object(c), Referent::Object(d)]);
    let (h2, r) = tdirect(counter_exec, &h, &ctx, &put("+1/+1", 1));
    r.unwrap();
    assert_eq!(h2.submitted(), vec![vec![add_ev(obj_t(d), "+1/+1", 1)]]);
    let ctx = ctx_refs(1, vec![Referent::Object(c)]);
    let (h3, r) = tdirect(counter_exec, &h, &ctx, &put("+1/+1", 1));
    r.unwrap();
    assert!(h3.submitted().is_empty());
}

/// REQ-DSL-010 (CR 122.3, CR 704.5q): the instruction does not annihilate +1/+1 and -1/-1
/// counters (that is a state-based action).
#[test]
fn plus_and_minus_counters_are_not_annihilated() {
    let mut h = THost::new();
    let c = h.creature(1);
    h.give(obj_t(c), "+1/+1", 2);
    let ctx = ctx_refs(1, vec![Referent::Object(c)]);
    let (h2, r) = tdirect(counter_exec, &h, &ctx, &put("-1/-1", 1));
    r.unwrap();
    assert_eq!(h2.ocount(c, "+1/+1"), 2);
    assert_eq!(h2.ocount(c, "-1/-1"), 1);
}

/// REQ-SUB-002 (CR 122.1b, CR 613.1f): a keyword counter can be put on a card in a zone other
/// than the battlefield; no replacement effect is registered for it.
#[test]
fn keyword_counter_off_the_battlefield() {
    let mut h = THost::new();
    let g = h.h.card(1, ZoneKind::Graveyard);
    let ctx = ctx_refs(1, vec![Referent::Object(g)]);
    let (h2, r) = tdirect(counter_exec, &h, &ctx, &put("flying", 1));
    r.unwrap();
    assert_eq!(h2.ocount(g, "flying"), 1);
    assert_eq!(h2.object(g).unwrap().counters.get("flying"), Some(&1));
    assert!(h2.effects().is_empty());
}

/// REQ-DSL-010: a filter selector names battlefield objects.
#[test]
fn put_with_filter_selector() {
    let mut h = THost::new();
    let a = h.creature(1);
    let b = h.creature(2);
    let ins = Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects: ObjectSelectorAST::Filter(SelectorFilter {
            zones: None,
            count: None,
            ordering: None,
            predicate: None,
        }),
        kind: "test.kind".to_owned(),
        count: lit(1),
    };
    let (h2, r) = tdirect(counter_exec, &h, &ctx_with(1, &[], &[]), &ins);
    r.unwrap();
    assert_eq!(
        (h2.ocount(a, "test.kind"), h2.ocount(b, "test.kind")),
        (1, 1)
    );
}

// ---------------------------------------------------------------------------------------------
// REMOVE_COUNTERS
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (CR 122.1): removing more than held removes what is held; a target without the
/// kind gets no event.
#[test]
fn remove_more_than_held_and_skip_targets_without_the_kind() {
    let mut h = THost::new();
    let c = h.creature(1);
    let d = h.creature(1);
    h.give(obj_t(c), "test.kind", 2);
    h.give(pl_t(2), "test.kind", 1);
    let ctx = ctx_refs(
        1,
        vec![
            Referent::Object(c),
            Referent::Object(d),
            Referent::Player(p(1)),
            Referent::Player(p(2)),
        ],
    );
    let (h2, r) = tdirect(counter_exec, &h, &ctx, &remove("test.kind", 5));
    r.unwrap();
    assert_eq!(
        h2.submitted(),
        vec![vec![
            rm_ev(pl_t(2), "test.kind", 5),
            rm_ev(obj_t(c), "test.kind", 5)
        ]]
    );
    assert_eq!(h2.ocount(c, "test.kind"), 0);
    assert_eq!(h2.pcount(2, "test.kind"), 0);
    // Nobody holds the kind any more: no batch; a count of 0 or less: no batch.
    let (h3, r) = tdirect(counter_exec, &h2, &ctx, &remove("test.kind", 1));
    r.unwrap();
    assert_eq!(h3.submitted().len(), 1);
    let (h4, r) = tdirect(counter_exec, &h, &ctx, &remove("test.kind", 0));
    r.unwrap();
    assert!(h4.submitted().is_empty());
}

// ---------------------------------------------------------------------------------------------
// MOVE_COUNTERS
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (CR 122.5): a partial move takes min(count, held); removal and put are separate
/// batches.
#[test]
fn move_partial_min_of_count_and_held() {
    let mut h = THost::new();
    let a = h.creature(1);
    let b = h.creature(1);
    h.give(obj_t(a), "+1/+1", 2);
    let ctx = ctx_with(1, &[a], &[b]);
    let (h2, r) = tdirect(counter_exec, &h, &ctx, &mv("+1/+1", 5));
    r.unwrap();
    assert_eq!(h2.ocount(a, "+1/+1"), 0);
    assert_eq!(h2.ocount(b, "+1/+1"), 2);
    assert_eq!(
        h2.submitted(),
        vec![
            vec![rm_ev(obj_t(a), "+1/+1", 2)],
            vec![add_ev(obj_t(b), "+1/+1", 2)],
        ]
    );
    let (h3, r) = tdirect(counter_exec, &h, &ctx, &mv("+1/+1", 1));
    r.unwrap();
    assert_eq!((h3.ocount(a, "+1/+1"), h3.ocount(b, "+1/+1")), (1, 1));
}

/// REQ-DSL-010 (CR 122.5): the impossible cases leave both objects unchanged: same object,
/// missing kind, gone destination, gone source, empty selection, count 0.
#[test]
fn move_impossible_cases_change_nothing() {
    let mut h = THost::new();
    let a = h.creature(1);
    let b = h.creature(1);
    let gone = h.creature(1);
    h.give(obj_t(a), "+1/+1", 2);
    h.give(obj_t(gone), "+1/+1", 2);
    to_graveyard(&mut h, gone);
    let cases: Vec<(EvalContext, &str, i64)> = vec![
        (ctx_with(1, &[a], &[a]), "+1/+1", 1),
        (ctx_with(1, &[b], &[a]), "+1/+1", 1),
        (ctx_with(1, &[a], &[b]), "test.kind", 1),
        (ctx_with(1, &[a], &[gone]), "+1/+1", 1),
        (ctx_with(1, &[gone], &[b]), "+1/+1", 1),
        (ctx_with(1, &[], &[b]), "+1/+1", 1),
        (ctx_with(1, &[a], &[]), "+1/+1", 1),
        (ctx_with(1, &[a], &[b]), "+1/+1", 0),
    ];
    for (ctx, kind, n) in cases {
        let (h2, r) = tdirect(counter_exec, &h, &ctx, &mv(kind, n));
        r.unwrap();
        assert!(h2.submitted().is_empty(), "{kind} {n}");
        assert_eq!((h2.ocount(a, "+1/+1"), h2.ocount(b, "+1/+1")), (2, 0));
    }
}

/// REQ-DSL-010, REQ-EVENT-001 (CR 122.5, CR 614.1): a replacement that skips the removal
/// prevents the put.
#[test]
fn move_replaced_removal_prevents_the_put() {
    let mut h = THost::new();
    let a = h.creature(1);
    let b = h.creature(1);
    h.give(obj_t(a), "+1/+1", 2);
    h.h.add(ReplacementEffect::new(
        EffectId::new(1),
        EventMatcher::new(BusEventKind::RemoveCounters),
        Action::Instead(vec![]),
    ));
    let ctx = ctx_with(1, &[a], &[b]);
    let (h2, r) = tdirect(counter_exec, &h, &ctx, &mv("+1/+1", 1));
    r.unwrap();
    assert_eq!(h2.submitted().len(), 1);
    assert_eq!((h2.ocount(a, "+1/+1"), h2.ocount(b, "+1/+1")), (2, 0));
}

/// REQ-SUB-002 (CR 122.5, CR 122.1c): moving a shield counter registers its effects on the
/// destination.
#[test]
fn move_shield_counter_registers_effects() {
    let mut h = THost::new();
    let a = h.creature(1);
    let b = h.creature(1);
    h.give(obj_t(a), "shield", 1);
    let ctx = ctx_with(1, &[a], &[b]);
    let (h2, r) = tdirect(counter_exec, &h, &ctx, &mv("shield", 1));
    r.unwrap();
    assert_eq!(h2.ocount(b, "shield"), 1);
    assert_eq!(
        h2.effects(),
        vec![
            ("shield counter: destruction".to_owned(), Some(b)),
            ("shield counter: damage".to_owned(), Some(b)),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// PROLIFERATE
// ---------------------------------------------------------------------------------------------

/// A board for proliferate: `a` with +1/+1 x2 and shield x1, `b` with nothing, `c` with
/// test.kind x1, player 1 energy x1, player 2 poison x2.
fn prolif_board() -> (THost, ObjectId, ObjectId, ObjectId) {
    let mut h = THost::new();
    let a = h.creature(1);
    let b = h.creature(2);
    let c = h.creature(2);
    h.give(obj_t(a), "+1/+1", 2);
    h.give(obj_t(a), "shield", 1);
    h.give(obj_t(c), "test.kind", 1);
    h.give(pl_t(1), "energy", 1);
    h.give(pl_t(2), "poison", 2);
    (h, a, b, c)
}

/// REQ-DSL-010, REQ-DSL-011 (CR 701.34a, CR 608.2d): one OBJECTS choice over the permanents
/// with counters (min 0), then one YES_NO per player with counters in APNAP order; each chosen
/// holder gets one more of each kind it has, in one batch; resumed and replayed runs agree.
#[test]
fn proliferate_objects_then_players() {
    let (h, a, _b, c) = prolif_board();
    let ctx = ctx_with(1, &[], &[]);
    let ins = prolif(None);
    let req = trun(counter_exec, &h, &ctx, &ins, &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::SelectObjectsFromZone);
    assert_eq!(req.chooser, p(1));
    assert_eq!((req.min, req.max), (0, 2));
    assert_eq!(req.reason.cr, "CR 701.34a");
    let req = trun(counter_exec, &h, &ctx, &ins, &[select(&[a])]).pending();
    assert_eq!(req.choice_type, ChoiceType::ChooseOptionalTrigger);
    assert_eq!(req.chooser, p(1));
    let answers = [select(&[a]), ChoiceResponse::Yes, ChoiceResponse::No];
    let h2 = trun(counter_exec, &h, &ctx, &ins, &answers).done();
    assert_eq!(
        h2.submitted(),
        vec![vec![
            add_ev(pl_t(1), "energy", 1),
            add_ev(obj_t(a), "+1/+1", 1),
            add_ev(obj_t(a), "shield", 1),
        ]]
    );
    assert_eq!(h2.ocount(a, "+1/+1"), 3);
    assert_eq!(h2.ocount(a, "shield"), 2);
    assert_eq!(h2.ocount(c, "test.kind"), 1);
    assert_eq!(h2.pcount(1, "energy"), 2);
    assert_eq!(h2.pcount(2, "poison"), 2);
    assert_eq!(h2.effects().len(), 2);
    assert_tresume(counter_exec, &h, &ctx, &ins, &answers);
}

/// REQ-DSL-010 (CR 701.34a): choosing nothing is legal and emits nothing.
#[test]
fn proliferate_zero_chosen() {
    let (h, ..) = prolif_board();
    let ctx = ctx_with(1, &[], &[]);
    let answers = [select(&[]), ChoiceResponse::No, ChoiceResponse::No];
    let h2 = trun(counter_exec, &h, &ctx, &prolif(None), &answers).done();
    assert!(h2.submitted().is_empty());
}

/// REQ-DSL-011 (CR 608.2d): the spec's chooser decides; a board without counters asks
/// nothing.
#[test]
fn proliferate_chooser_and_empty_board() {
    let (h, ..) = prolif_board();
    let ctx = ctx_with(1, &[], &[]);
    let spec = ChoiceSpec::new(
        PlayerSelectorAST::Ref(ReferenceAST::EachOpponent),
        ChoiceKind::Objects,
    );
    let req = trun(counter_exec, &h, &ctx, &prolif(Some(spec.clone())), &[]).pending();
    assert_eq!(req.chooser, p(2));
    let req = trun(counter_exec, &h, &ctx, &prolif(Some(spec)), &[select(&[])]).pending();
    assert_eq!(req.chooser, p(2));
    let empty = THost::new();
    let h2 = trun(counter_exec, &empty, &ctx, &prolif(None), &[]).done();
    assert!(h2.submitted().is_empty());
}

/// REQ-DSL-011, REQ-CORE-006 (R3): a random spec asks nothing and is repeatable for a seed.
#[test]
fn proliferate_random_is_deterministic() {
    let (h, ..) = prolif_board();
    let ctx = ctx_with(1, &[], &[]);
    let ins = prolif(Some(random_spec(ChoiceKind::Objects)));
    let r1 = trun(counter_exec, &h, &ctx, &ins, &[]);
    let r2 = trun(counter_exec, &h, &ctx, &ins, &[]);
    assert_eq!(r1.hash(), r2.hash());
    let h1 = r1.done();
    assert!(!h1.h.random_calls.is_empty());
}

/// REQ-DSL-010 (CR 701.34a, CR 608.2h): with no permanent candidate the first question is the
/// player's YES_NO; every kind the player has gets one more.
#[test]
fn proliferate_players_only_each_kind_plus_one() {
    let mut h = THost::new();
    h.give(pl_t(2), "poison", 1);
    h.give(pl_t(2), "rad", 1);
    let ctx = ctx_with(1, &[], &[]);
    let req = trun(counter_exec, &h, &ctx, &prolif(None), &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::ChooseOptionalTrigger);
    let h2 = trun(
        counter_exec,
        &h,
        &ctx,
        &prolif(None),
        &[ChoiceResponse::Yes],
    )
    .done();
    assert_eq!(
        h2.submitted(),
        vec![vec![
            add_ev(pl_t(2), "poison", 1),
            add_ev(pl_t(2), "rad", 1)
        ]]
    );
}

/// REQ-DSL-011: an answer of the wrong shape is a failure.
#[test]
fn proliferate_bad_answer_fails() {
    let (h, ..) = prolif_board();
    let ctx = ctx_with(1, &[], &[]);
    match trun(
        counter_exec,
        &h,
        &ctx,
        &prolif(None),
        &[ChoiceResponse::Yes],
    ) {
        TRun::Failed(e) => assert!(matches!(e, ChoiceError::Invalid { .. }), "{e:?}"),
        other => panic!("expected a failure, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Shield, stun, finality
// ---------------------------------------------------------------------------------------------

fn destroy_ins() -> Instruction {
    Instruction::Destroy {
        objects: objs(),
        no_regeneration: None,
    }
}

/// REQ-SUB-002 (CR 122.1c): two puts of shield counters register exactly one destruction and
/// one damage effect.
#[test]
fn shield_registered_once() {
    let mut h = THost::new();
    let c = h.creature(1);
    let ctx = ctx_refs(1, vec![Referent::Object(c)]);
    let (h2, r) = tdirect(counter_exec, &h, &ctx, &put("shield", 1));
    r.unwrap();
    let (mut h3, r) = tdirect(counter_exec, &h2, &ctx, &put("shield", 1));
    r.unwrap();
    assert_eq!(h3.ocount(c, "shield"), 2);
    assert_eq!(
        h3.effects(),
        vec![
            ("shield counter: destruction".to_owned(), Some(c)),
            ("shield counter: damage".to_owned(), Some(c)),
        ]
    );
    ensure_counter_rules(&mut h3, c, "shield").unwrap();
    assert_eq!(h3.h.registry.len(), 2);
}

/// REQ-SUB-002 (CR 122.1c, CR 701.8a): an effect's destruction removes a shield counter
/// instead.
#[test]
fn shield_replaces_destroy() {
    let mut h = THost::new();
    let c = h.creature(1);
    let ctx = ctx_refs(1, vec![Referent::Object(c)]);
    let (mut h2, r) = tdirect(counter_exec, &h, &ctx, &put("shield", 1));
    r.unwrap();
    let mut ch = ChoiceContext::auto_default();
    execute_damage_instruction(&mut h2, &mut ch, &ctx, &destroy_ins()).unwrap();
    assert!(h2.h.zones.object(c).is_some());
    assert_eq!(h2.ocount(c, "shield"), 0);
    // A second destruction without a shield counter destroys it.
    execute_damage_instruction(&mut h2, &mut ch, &ctx, &destroy_ins()).unwrap();
    assert!(h2.h.zones.object(c).is_none());
    assert_eq!(h2.h.zone(ZoneId::Graveyard(p(1))).len(), 1);
}

/// REQ-SUB-002 (CR 122.1c, CR 615.1): damage is prevented and a shield counter removed.
#[test]
fn shield_prevents_damage() {
    let mut h = THost::new();
    let c = h.creature(1);
    let src = h.creature(2);
    let ctx = ctx_refs(1, vec![Referent::Object(c)]);
    let (mut h2, r) = tdirect(counter_exec, &h, &ctx, &put("shield", 2));
    r.unwrap();
    let mut ch = ChoiceContext::auto_default();
    h2.emit(
        &mut ch,
        EventBatch::from_events(vec![GameEvent::Damage {
            source: Some(src),
            source_controller: Some(p(2)),
            target: DamageTarget::Object(c),
            amount: 3,
            combat: false,
        }]),
    )
    .unwrap();
    assert_eq!(h2.h.events.markers().damage(c), 0);
    assert_eq!(h2.ocount(c, "shield"), 1);
    assert!(h2.h.zones.object(c).is_some());
}

/// REQ-SUB-002 (CR 122.1c, CR 704.1): a state-based destruction is not replaced.
#[test]
fn shield_does_not_replace_state_based_destruction() {
    let mut h = THost::new();
    let c = h.creature(1);
    let ctx = ctx_refs(1, vec![Referent::Object(c)]);
    let (mut h2, r) = tdirect(counter_exec, &h, &ctx, &put("shield", 1));
    r.unwrap();
    let mut ch = ChoiceContext::auto_default();
    h2.emit(
        &mut ch,
        EventBatch::from_events(vec![GameEvent::ZoneChange {
            object: c,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause: ZoneChangeCause::StateBasedDestroy,
        }]),
    )
    .unwrap();
    assert!(h2.h.zones.object(c).is_none());
    assert_eq!(h2.h.zone(ZoneId::Graveyard(p(1))).len(), 1);
}

/// REQ-SUB-002 (CR 122.1d, CR 701.26b): an untap becomes removing a stun counter; an untapped
/// permanent keeps its counter.
#[test]
fn stun_replaces_untap() {
    let mut h = THost::new();
    let c = h.creature(1);
    let u = h.creature(1);
    h.setup(GameEvent::Tap { object: c });
    let ctx = ctx_refs(1, vec![Referent::Object(c), Referent::Object(u)]);
    let (mut h2, r) = tdirect(counter_exec, &h, &ctx, &put("stun", 1));
    r.unwrap();
    assert_eq!(
        h2.effects(),
        vec![
            ("stun counter".to_owned(), Some(c)),
            ("stun counter".to_owned(), Some(u))
        ]
    );
    let mut ch = ChoiceContext::auto_default();
    h2.emit(
        &mut ch,
        EventBatch::from_events(vec![
            GameEvent::Untap { object: c },
            GameEvent::Untap { object: u },
        ]),
    )
    .unwrap();
    assert!(h2.object(c).unwrap().tapped);
    assert_eq!(h2.ocount(c, "stun"), 0);
    assert!(!h2.object(u).unwrap().tapped);
    assert_eq!(h2.ocount(u, "stun"), 1);
    // Without the counter the untap happens.
    h2.emit(
        &mut ch,
        EventBatch::from_events(vec![GameEvent::Untap { object: c }]),
    )
    .unwrap();
    assert!(!h2.object(c).unwrap().tapped);
}

/// REQ-SUB-002 (CR 122.1h): a permanent with a finality counter that would die is exiled.
#[test]
fn finality_exiles_instead() {
    let mut h = THost::new();
    let c = h.creature(1);
    let card = h.h.card_of(c);
    let ctx = ctx_refs(1, vec![Referent::Object(c)]);
    let (mut h2, r) = tdirect(counter_exec, &h, &ctx, &put("finality", 1));
    r.unwrap();
    assert_eq!(h2.effects(), vec![("finality counter".to_owned(), Some(c))]);
    let mut ch = ChoiceContext::auto_default();
    execute_damage_instruction(&mut h2, &mut ch, &ctx, &destroy_ins()).unwrap();
    assert_eq!(h2.h.where_is(card), Some(ZoneId::Exile));
}

/// REQ-SUB-002 (CR 122.1b, CR 122.1f): other kinds register nothing.
#[test]
fn ensure_counter_rules_other_kinds_noop() {
    let mut h = THost::new();
    let c = h.creature(1);
    for kind in [
        "flying",
        "+1/+1",
        "poison",
        "energy",
        "test.kind",
        "rad",
        "ticket",
    ] {
        ensure_counter_rules(&mut h, c, kind).unwrap();
    }
    assert!(h.effects().is_empty());
}

// ---------------------------------------------------------------------------------------------
// Rad counters
// ---------------------------------------------------------------------------------------------

fn run_rad(h: &THost, player: u64) -> THost {
    let mut h2 = h.clone();
    let mut ch = ChoiceContext::auto_default();
    resolve_rad_counters(&mut h2, &mut ch, p(player)).unwrap();
    h2
}

/// A library for player 1 (top first): nonland, land, nonland, nonland; `rad` rad counters.
fn rad_board(rad: i64) -> THost {
    let mut h = THost::new();
    h.h.card(1, ZoneKind::Library);
    h.h.create_full(1, 1, ZoneKind::Library, &["Land"], None);
    h.h.card(1, ZoneKind::Library);
    h.h.card(1, ZoneKind::Library);
    if rad > 0 {
        h.give(pl_t(1), "rad", rad);
    }
    h
}

/// REQ-SUB-002 (CR 729.1, CR 729.1a): N rad counters mill N; k nonland cards milled: lose k
/// life and remove k rad counters.
#[test]
fn rad_mills_and_loses_life_per_nonland() {
    let h = rad_board(3);
    let h2 = run_rad(&h, 1);
    assert_eq!(h2.h.zone(ZoneId::Graveyard(p(1))).len(), 3);
    assert_eq!(h2.h.zone(ZoneId::Library(p(1))).len(), 1);
    assert_eq!(h2.h.life(1), 18);
    assert_eq!(h2.pcount(1, "rad"), 1);
    let batches = h2.submitted();
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0].len(), 3);
    assert!(batches[0].iter().all(|e| matches!(
        e,
        GameEvent::ZoneChange {
            cause: ZoneChangeCause::Mill,
            ..
        }
    )));
    assert_eq!(
        batches[1],
        vec![
            GameEvent::LifeChange {
                player: p(1),
                delta: -2
            },
            rm_ev(pl_t(1), "rad", 2)
        ]
    );
}

/// REQ-SUB-002 (CR 729.1, CR 701.17b): a short library mills what there is.
#[test]
fn rad_short_library() {
    let h = rad_board(6);
    let h2 = run_rad(&h, 1);
    assert_eq!(h2.h.zone(ZoneId::Library(p(1))).len(), 0);
    assert_eq!(h2.h.life(1), 17);
    assert_eq!(h2.pcount(1, "rad"), 3);
}

/// REQ-SUB-002 (CR 729.1): no rad counters, an empty library or an unknown player does
/// nothing.
#[test]
fn rad_none_does_nothing() {
    let h = rad_board(0);
    let h2 = run_rad(&h, 1);
    assert!(h2.submitted().is_empty());
    let mut e = THost::new();
    e.give(pl_t(2), "rad", 2);
    let e2 = run_rad(&e, 2);
    assert!(e2.submitted().is_empty());
    assert_eq!(e2.pcount(2, "rad"), 2);
    let e3 = run_rad(&e, 9);
    assert!(e3.submitted().is_empty());
}

/// REQ-SUB-002 (CR 729.1, CR 119.8, CR 101.2): a player who can't lose life still removes the
/// rad counters.
#[test]
fn rad_honours_cant_lose_life() {
    let mut h = rad_board(3);
    h.h.prohibited.insert(Prohibited::LoseLife(p(1)));
    let h2 = run_rad(&h, 1);
    assert_eq!(h2.h.life(1), 20);
    assert_eq!(h2.pcount(1, "rad"), 1);
}

/// REQ-SUB-002 (CR 729.1): only lands milled: no life loss, no counter removed.
#[test]
fn rad_only_lands() {
    let mut h = THost::new();
    h.h.create_full(1, 1, ZoneKind::Library, &["Land"], None);
    h.give(pl_t(1), "rad", 1);
    let h2 = run_rad(&h, 1);
    assert_eq!(h2.submitted().len(), 1);
    assert_eq!(h2.h.life(1), 20);
    assert_eq!(h2.pcount(1, "rad"), 1);
}

/// REQ-SUB-002, REQ-EVENT-001 (CR 729.1, CR 614.1): a replaced life loss still removes the
/// counters for the nonland cards milled.
#[test]
fn rad_replaced_life_loss_still_removes_counters() {
    let mut h = rad_board(3);
    h.h.add(ReplacementEffect::new(
        EffectId::new(1),
        EventMatcher::new(BusEventKind::LifeChange),
        Action::Instead(vec![]),
    ));
    let h2 = run_rad(&h, 1);
    assert_eq!(h2.h.life(1), 20);
    assert_eq!(h2.pcount(1, "rad"), 1);
}

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010: other instructions are refused with the pinned wrong-family text.
#[test]
fn wrong_family_error_text() {
    let h = THost::new();
    let ctx = ctx_with(1, &[], &[]);
    let ins = Instruction::Draw {
        player: super::zones_tests::controller(),
        count: lit(1),
    };
    let (_, r) = tdirect(counter_exec, &h, &ctx, &ins);
    assert_eq!(
        err_text(r),
        "wrong instruction family: DRAW is not a counter instruction"
    );
    let (_, r) = tdirect(counter_exec, &h, &ctx, &Instruction::Populate);
    assert_eq!(
        err_text(r),
        "wrong instruction family: POPULATE is not a counter instruction"
    );
}

/// REQ-DSL-014, CR 701.39a. The affected controller breaks ties.
#[test]
fn req_dsl_014_bolster_ties() {
    use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
    let mut host = THost::new();
    let first = host.creature(1);
    let second = host.creature(1);
    let opponent = host.creature(2);
    let ctx = ctx_with(1, &[], &[]);
    let mut k = KeywordInstanceAST::new(AbilityBase::new("test.bolster"), "BOLSTER");
    k.params = Some(BTreeMap::from([("n".into(), 2.into())]));
    let ins = crate::keywords::expand_action(&k).expect("expand");
    let req = trun(counter_exec, &host, &ctx, &ins[0], &[]).pending();
    assert_eq!(req.chooser, p(1));
    let result = trun(counter_exec, &host, &ctx, &ins[0], &[select(&[second])]).done();
    assert_eq!(result.ocount(first, "+1/+1"), 0);
    assert_eq!(result.ocount(second, "+1/+1"), 2);
    assert_eq!(result.ocount(opponent, "+1/+1"), 0);
}

/// REQ-DSL-010. Select only available kinds, choose how many of the
/// first kind to remove, and remove them together after the choices.
#[test]
fn req_dsl_010_selected_removal_resumes_before_one_batch() {
    let mut host = THost::new();
    let object = host.creature(1);
    host.give(obj_t(object), "charge", 2);
    host.give(obj_t(object), "flux", 3);
    let ctx = ctx_refs(1, vec![Referent::Object(object)]);
    let op = Instruction::RemoveSelectedCounters {
        objects: objs(),
        kind: None,
        count: Some(lit(4)),
        up_to: Some(true),
    };
    let number = |n| ChoiceResponse::SubmitChoiceValue {
        value: crate::choice::ChoiceValue::Number(n),
    };
    let answers = [
        number(3),
        ChoiceResponse::SelectModes { modes: vec![1] },
        number(2),
    ];
    let out = trun(counter_exec, &host, &ctx, &op, &answers).done();
    assert_eq!(out.ocount(object, "charge"), 1);
    assert_eq!(out.ocount(object, "flux"), 1);
    assert_eq!(out.submitted().len(), 1);
    assert_eq!(out.submitted()[0].len(), 2);
    assert_tresume(counter_exec, &host, &ctx, &op, &answers);
    let none = trun(counter_exec, &host, &ctx, &op, &[number(0)]).done();
    assert!(none.submitted().is_empty());
}

#[test]
fn req_dsl_010_selected_removal_handles_missing_kinds_and_groups() {
    let mut host = THost::new();
    let a = host.creature(1);
    let b = host.creature(2);
    host.give(obj_t(a), "charge", 3);
    host.give(obj_t(b), "other", 1);
    host.give(obj_t(b), "charge", 2);
    let ctx = ctx_refs(1, vec![Referent::Object(a), Referent::Object(b)]);
    for kind in [None, Some("charge"), Some("absent")] {
        let op = Instruction::RemoveSelectedCounters {
            objects: objs(),
            kind: kind.map(str::to_string),
            count: None,
            up_to: None,
        };
        let (out, r) = tdirect(counter_exec, &host, &ctx, &op);
        r.unwrap();
        let present = kind != Some("absent");
        assert_eq!(out.submitted().len(), usize::from(present));
        assert_eq!(out.ocount(a, "charge"), if present { 0 } else { 3 });
        assert_eq!(out.ocount(b, "other"), i64::from(kind.is_some()));
        assert_eq!(out.ocount(b, "charge"), if present { 0 } else { 2 });
    }
}
