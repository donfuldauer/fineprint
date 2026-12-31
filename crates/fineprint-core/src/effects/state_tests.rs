// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the state and designations family of effect instructions (REQ-DSL-010,
// REQ-DSL-011, REQ-EVENT-001, REQ-OBJ-002, REQ-OBJ-003, REQ-ZONE-001, REQ-CORE-006):
// TAP_OR_UNTAP, TRANSFORM, CONVERT, TURN_FACE_UP, TURN_FACE_DOWN, PHASE_OUT, ATTACH,
// GAIN_CONTROL, EXCHANGE_CONTROL, GOAD, MELD, MUTATE_MERGE, MANIFEST, CLOAK, EXPLORE, CONNIVE,
// DISCOVER, BLIGHT and WATERBEND. The test host `SHost` wraps the token tests' `THost` (real
// GameState, Zones, Permanents, EventState, LkiStore, Knowledge and ReplacementRegistry; `emit`
// runs the real `replacement::process_batch`) and implements `StateHost` with recording stubs.
// Synthetic cards only (`test.*` names).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::encode::encode_to_vec;
use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{CardId, EffectId, ObjectId, PlayerId};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::effect::{DurationAST, Instruction, TapAction};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST, ReferenceAST, Zone};
use fineprint_dsl::vocab::RulesVocabulary;

use super::counters_tests::{THost, chars};
use super::zones_tests::{Host, ctx_with, err_text, lit, objs, other, p, select};
use super::*;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceResponse, ChoiceSession, ChoiceType, Interrupt,
    PendingChoiceRequest, Status,
};
use crate::events::{CounterTarget, EventBatch, GameEvent, History, ZoneChangeCause};
use crate::interp::{EvalContext, InterpEnv, ObjectView, PlayerStat, Referent};
use crate::knowledge::Knowledge;
use crate::layers::CopyException;
use crate::memory::Memory;
use crate::permanent::AttachTarget;
use crate::replacement::{
    Action, BusEventKind, BusReport, EventMatcher, ReplacementEffect, ReplacementRegistry,
};
use crate::txn::Transactional;
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind, Zones};

// ---------------------------------------------------------------------------------------------
// The state-capable test host
// ---------------------------------------------------------------------------------------------

/// One recorded `change_control` call: the changes, the duration and the source.
type ControlCall = (Vec<(ObjectId, PlayerId)>, DurationAST, Option<ObjectId>);

/// The token tests' host plus recording `StateHost` stubs.
#[derive(Clone, Debug)]
struct SHost {
    t: THost,
    /// Mana values by card (default 0).
    mana_values: BTreeMap<CardId, i64>,
    phased: BTreeSet<ObjectId>,
    dfc: BTreeMap<ObjectId, DoubleFaced>,
    /// Objects whose own abilities are blocked by the once rule.
    once_blocked: BTreeSet<ObjectId>,
    flips: Vec<(ObjectId, bool)>,
    fail_flip: bool,
    no_face_down: BTreeSet<ObjectId>,
    instant_face_down: BTreeSet<ObjectId>,
    profiles: Vec<(ObjectId, String)>,
    attachable: BTreeSet<ObjectId>,
    illegal: BTreeSet<(ObjectId, ObjectId)>,
    phase_calls: Vec<(ObjectId, bool)>,
    control_calls: Vec<ControlCall>,
    goads: BTreeMap<ObjectId, BTreeSet<PlayerId>>,
    goad_calls: Vec<(ObjectId, PlayerId)>,
    meld_pairs: BTreeSet<(ObjectId, ObjectId)>,
    meld_calls: Vec<(ObjectId, ObjectId)>,
    merge_calls: Vec<(ObjectId, ObjectId, bool)>,
    notes: Vec<KeywordAction>,
    generic: u32,
    pay_ok: bool,
    pay_calls: Vec<(PlayerId, u32)>,
    cast_ok: bool,
    cast_calls: Vec<(PlayerId, ObjectId, i64)>,
}

impl SHost {
    /// Two players, player 1 active.
    fn new() -> SHost {
        SHost::wrap(THost::new())
    }

    fn wrap(t: THost) -> SHost {
        SHost {
            t,
            mana_values: BTreeMap::new(),
            phased: BTreeSet::new(),
            dfc: BTreeMap::new(),
            once_blocked: BTreeSet::new(),
            flips: Vec::new(),
            fail_flip: false,
            no_face_down: BTreeSet::new(),
            instant_face_down: BTreeSet::new(),
            profiles: Vec::new(),
            attachable: BTreeSet::new(),
            illegal: BTreeSet::new(),
            phase_calls: Vec::new(),
            control_calls: Vec::new(),
            goads: BTreeMap::new(),
            goad_calls: Vec::new(),
            meld_pairs: BTreeSet::new(),
            meld_calls: Vec::new(),
            merge_calls: Vec::new(),
            notes: Vec::new(),
            generic: 0,
            pay_ok: true,
            pay_calls: Vec::new(),
            cast_ok: true,
            cast_calls: Vec::new(),
        }
    }

    /// A synthetic 2/2 creature on the battlefield.
    fn creature(&mut self, controller: u64) -> ObjectId {
        self.t.creature(controller)
    }

    /// A synthetic permanent of `types` on the battlefield.
    fn perm(&mut self, controller: u64, types: &[&str]) -> ObjectId {
        self.t
            .h
            .create_full(controller, controller, ZoneKind::Battlefield, types, None)
    }

    /// A synthetic card of `types` in `kind` (bottom of an ordered zone) with mana value `mv`.
    fn card(&mut self, owner: u64, kind: ZoneKind, types: &[&str], mv: i64) -> ObjectId {
        let id = self.t.h.create_full(owner, owner, kind, types, None);
        let card = self.t.h.card_of(id);
        self.mana_values.insert(card, mv);
        id
    }

    fn setup(&mut self, event: GameEvent) {
        self.t.setup(event);
    }

    /// Moves `id` to its owner's graveyard directly (setup): it is gone, with LKI.
    fn kill(&mut self, id: ObjectId) {
        self.setup(GameEvent::ZoneChange {
            object: id,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause: ZoneChangeCause::Other,
        });
    }

    fn submitted(&self) -> Vec<Vec<GameEvent>> {
        self.t.submitted()
    }

    fn zone(&self, z: ZoneId) -> Vec<ObjectId> {
        self.t.h.zone(z)
    }

    fn where_is(&self, card: CardId) -> Option<ZoneId> {
        self.t.h.where_is(card)
    }

    fn card_of(&self, id: ObjectId) -> CardId {
        self.t.h.card_of(id)
    }

    fn now(&self, card: CardId) -> ObjectId {
        self.t.h.now(card).unwrap()
    }

    fn view(&self, id: ObjectId) -> ObjectView {
        InterpEnv::object(self, id).unwrap()
    }

    fn add(&mut self, effect: ReplacementEffect) {
        self.t.h.add(effect);
    }
}

impl Transactional for SHost {
    fn state_hash(&self) -> Digest {
        let mut bytes = encode_to_vec(&self.t.state_hash());
        bytes.extend(
            format!(
                "{:?}",
                (
                    &self.phased,
                    &self.flips,
                    &self.profiles,
                    &self.phase_calls,
                    &self.control_calls,
                    &self.goads,
                    &self.goad_calls,
                    &self.meld_calls,
                    &self.merge_calls,
                    &self.notes,
                    &self.pay_calls,
                    &self.cast_calls,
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

impl InterpEnv for SHost {
    fn players(&self) -> Vec<PlayerId> {
        self.t.players()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.t.active_player()
    }
    fn turn_number(&self) -> u64 {
        self.t.turn_number()
    }
    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        self.t.objects_in(zone)
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        let mut v = self.t.object(id)?;
        if let Some(r) = self.t.h.zones.object(id) {
            v.mana_value = self.mana_values.get(&r.card).copied().unwrap_or(0);
        }
        Some(v)
    }
    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        self.t.lki(id)
    }
    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64> {
        self.t.player_stat(player, stat)
    }
    fn devotion(&self, player: PlayerId, colors: &[String]) -> i64 {
        self.t.devotion(player, colors)
    }
    fn has_max_speed(&self, player: PlayerId) -> bool {
        self.t.has_max_speed(player)
    }
    fn history(&self) -> &History {
        self.t.history()
    }
    fn attached_to(&self, object: ObjectId) -> Option<Referent> {
        match self.t.h.permanents.attached_to(object)? {
            AttachTarget::Permanent(x) | AttachTarget::Card(x) => Some(Referent::Object(x)),
            AttachTarget::Player(pl) => Some(Referent::Player(pl)),
        }
    }
    fn defending_player(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.t.defending_player(attacker)
    }
    fn memory(&self, object: ObjectId) -> Option<&Memory> {
        self.t.memory(object)
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        self.t.spells_cast_this_turn()
    }
    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        self.t.creatures_died_this_turn()
    }
    fn mana_spent_to_cast(&self, spell: ObjectId, color: Option<&str>) -> i64 {
        self.t.mana_spent_to_cast(spell, color)
    }
    fn text_token_value(&self, source: ObjectId, token_id: &str) -> Option<String> {
        self.t.text_token_value(source, token_id)
    }
}

impl EffectHost for SHost {
    fn zones(&self) -> &Zones {
        self.t.zones()
    }
    fn knowledge(&self) -> &Knowledge {
        self.t.knowledge()
    }
    fn knowledge_mut(&mut self) -> &mut Knowledge {
        self.t.knowledge_mut()
    }
    fn emit(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        self.t.emit(choices, batch)
    }
    fn registry_mut(&mut self) -> &mut ReplacementRegistry {
        self.t.registry_mut()
    }
    fn next_effect_id(&mut self) -> EffectId {
        self.t.next_effect_id()
    }
    fn random_below(&mut self, n: u64) -> u64 {
        self.t.random_below(n)
    }
    fn shuffle_library(&mut self, player: PlayerId) -> Result<(), ChoiceError> {
        self.t.shuffle_library(player)
    }
    fn prohibited(&self, what: &Prohibited) -> bool {
        EffectHost::prohibited(&self.t, what)
    }
    fn duration_already_ended(&self, duration: &DurationAST, source: Option<ObjectId>) -> bool {
        self.t.duration_already_ended(duration, source)
    }
    fn grant_play_permission(
        &mut self,
        grant: PlayPermission,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.t.grant_play_permission(grant, duration)
    }
    fn schedule_exile_return(
        &mut self,
        ret: ExileReturn,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.t.schedule_exile_return(ret, duration)
    }
    fn expire_effect(
        &mut self,
        effect: EffectId,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.t.expire_effect(effect, duration)
    }
    fn clear_damage_and_remove_from_combat(&mut self, object: ObjectId) -> Result<(), ChoiceError> {
        self.t.clear_damage_and_remove_from_combat(object)
    }
    fn pay_unless_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        self.t.pay_unless_cost(choices, payer, cost, source)
    }
}

impl TokenHost for SHost {
    fn vocabulary(&self) -> &RulesVocabulary {
        self.t.vocabulary()
    }
    fn object_counters(&self, object: ObjectId) -> BTreeMap<String, i64> {
        self.t.object_counters(object)
    }
    fn player_counters(&self, player: PlayerId) -> BTreeMap<String, i64> {
        self.t.player_counters(player)
    }
    fn token_definition(&self, id: &str) -> Option<TokenSpec> {
        self.t.token_definition(id)
    }
    fn register_token_card(&mut self, spec: &TokenSpec) -> Result<CardId, ChoiceError> {
        self.t.register_token_card(spec)
    }
    fn copy_token_card(
        &mut self,
        source: ObjectId,
        exceptions: &[CopyException],
    ) -> Result<Option<CardId>, ChoiceError> {
        self.t.copy_token_card(source, exceptions)
    }
    fn grant_subtype(&mut self, object: ObjectId, subtype: &str) -> Result<(), ChoiceError> {
        self.t.grant_subtype(object, subtype)
    }
}

impl StateHost for SHost {
    fn is_phased_out(&self, object: ObjectId) -> bool {
        self.phased.contains(&object)
    }
    fn double_faced(&self, object: ObjectId) -> Option<DoubleFaced> {
        self.dfc.get(&object).copied()
    }
    fn flip_blocked_by_once_rule(&self, object: ObjectId, ctx: &EvalContext) -> bool {
        ctx.source == Some(object) && self.once_blocked.contains(&object)
    }
    fn flip_face(&mut self, object: ObjectId, convert: bool) -> Result<(), ChoiceError> {
        if self.fail_flip {
            return Err(ChoiceError::Procedure("test.flip failure".to_owned()));
        }
        self.flips.push((object, convert));
        Ok(())
    }
    fn cannot_turn_face_down(&self, object: ObjectId) -> bool {
        self.no_face_down.contains(&object)
    }
    fn face_down_is_instant_or_sorcery(&self, object: ObjectId) -> bool {
        self.instant_face_down.contains(&object)
    }
    fn set_face_down_profile(
        &mut self,
        object: ObjectId,
        profile: &str,
    ) -> Result<(), ChoiceError> {
        self.profiles.push((object, profile.to_owned()));
        Ok(())
    }
    fn attachments_of(&self, host: ObjectId) -> Vec<ObjectId> {
        let mut v = self
            .t
            .h
            .permanents
            .attachments_of(AttachTarget::Permanent(host));
        v.sort_unstable();
        v
    }
    fn can_attach(&self, attachment: ObjectId, target: ObjectId) -> bool {
        self.attachable.contains(&attachment)
            && attachment != target
            && !self.illegal.contains(&(attachment, target))
    }
    fn phase_out(&mut self, object: ObjectId, indirect: bool) -> Result<(), ChoiceError> {
        self.phase_calls.push((object, indirect));
        self.phased.insert(object);
        Ok(())
    }
    fn change_control(
        &mut self,
        changes: &[(ObjectId, PlayerId)],
        duration: &DurationAST,
        source: Option<ObjectId>,
    ) -> Result<(), ChoiceError> {
        self.control_calls
            .push((changes.to_vec(), duration.clone(), source));
        let turn = self.t.h.game.turn().turn_number();
        for (id, pl) in changes {
            self.t.h.zones.set_controller(*id, *pl).unwrap();
            self.t.h.permanents.set_controller(*id, *pl, turn).unwrap();
        }
        Ok(())
    }
    fn goaded_by(&self, object: ObjectId) -> BTreeSet<PlayerId> {
        self.goads.get(&object).cloned().unwrap_or_default()
    }
    fn goad(&mut self, object: ObjectId, by: PlayerId) -> Result<(), ChoiceError> {
        self.goad_calls.push((object, by));
        self.goads.entry(object).or_default().insert(by);
        Ok(())
    }
    fn can_meld(&self, first: ObjectId, second: ObjectId) -> bool {
        self.meld_pairs.contains(&(first, second))
    }
    fn meld(&mut self, first: ObjectId, second: ObjectId) -> Result<ObjectId, ChoiceError> {
        self.meld_calls.push((first, second));
        Ok(first)
    }
    fn merge(
        &mut self,
        spell: ObjectId,
        onto: ObjectId,
        on_top: bool,
    ) -> Result<ObjectId, ChoiceError> {
        self.merge_calls.push((spell, onto, on_top));
        Ok(onto)
    }
    fn note_keyword_action(&mut self, action: KeywordAction) -> Result<(), ChoiceError> {
        self.notes.push(action);
        Ok(())
    }
    fn generic_mana_in(&self, _cost: &[CostAST]) -> u32 {
        self.generic
    }
    fn pay_cost_reduced(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        _cost: &[CostAST],
        generic_tapped: u32,
    ) -> Result<bool, Interrupt> {
        self.pay_calls.push((payer, generic_tapped));
        Ok(self.pay_ok)
    }
    fn cast_free(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        card: ObjectId,
        max_mana_value: i64,
    ) -> Result<bool, Interrupt> {
        self.cast_calls.push((player, card, max_mana_value));
        Ok(self.cast_ok)
    }
}

// ---------------------------------------------------------------------------------------------
// Drivers and AST helpers
// ---------------------------------------------------------------------------------------------

fn exec(
    h: &mut SHost,
    ch: &mut ChoiceContext<'_>,
    c: &EvalContext,
    i: &Instruction,
) -> Result<(), Interrupt> {
    execute_state_instruction(h, ch, c, i)
}

/// The result of a session run.
#[derive(Debug)]
enum SRun {
    Done(Box<SHost>, Digest),
    Pending(Box<PendingChoiceRequest>),
}

impl SRun {
    fn done(self) -> SHost {
        match self {
            SRun::Done(h, _) => *h,
            other => panic!("expected done, got {other:?}"),
        }
    }
    fn hash(&self) -> Digest {
        match self {
            SRun::Done(_, d) => *d,
            other => panic!("expected done, got {other:?}"),
        }
    }
    fn pending(self) -> PendingChoiceRequest {
        match self {
            SRun::Pending(r) => *r,
            other => panic!("expected pending, got {other:?}"),
        }
    }
}

/// Runs `ins` through a `ChoiceSession` replay with `answers`.
fn run(host: &SHost, ctx: &EvalContext, ins: &Instruction, answers: &[ChoiceResponse]) -> SRun {
    let c = ctx.clone();
    let i = ins.clone();
    let proc = move |h: &mut SHost, ch: &mut ChoiceContext<'_>| exec(h, ch, &c, &i);
    match ChoiceSession::replay(host.clone(), proc, answers) {
        Ok(session) => {
            let hash = session.state_hash();
            match session.status() {
                Status::Done { state, .. } => SRun::Done(Box::new(state.clone()), hash),
                Status::Pending(r) => SRun::Pending(Box::new(r.clone())),
            }
        }
        Err(e) => panic!("the session failed: {e:?}"),
    }
}

/// Runs `ins` once, answering every question with its default.
fn direct(host: &SHost, ctx: &EvalContext, ins: &Instruction) -> (SHost, Result<(), Interrupt>) {
    let mut h = host.clone();
    let mut ch = ChoiceContext::auto_default();
    let r = exec(&mut h, &mut ch, ctx, ins);
    (h, r)
}

/// Asserts that a step-by-step session reaches the same state hash as a one-shot replay of
/// the same answers (REQ-CORE-006).
fn assert_resume(host: &SHost, ctx: &EvalContext, ins: &Instruction, answers: &[ChoiceResponse]) {
    let c = ctx.clone();
    let i = ins.clone();
    let proc = move |h: &mut SHost, ch: &mut ChoiceContext<'_>| exec(h, ch, &c, &i);
    let mut session = ChoiceSession::start(host.clone(), proc).unwrap();
    for a in answers {
        let id = session.pending().expect("a pending request").request_id;
        session.submit(id, a.clone()).unwrap();
    }
    assert!(session.pending().is_none());
    let replayed = run(host, ctx, ins, answers);
    assert_eq!(session.state_hash(), replayed.hash());
}

/// A context controlled by `c` with `$objs` and `$other` bound.
fn cx(c: u64, objs: &[ObjectId], other: &[ObjectId]) -> EvalContext {
    ctx_with(c, objs, other)
}

fn tap(action: TapAction) -> Instruction {
    Instruction::TapOrUntap {
        objects: objs(),
        action,
    }
}

fn face_down(profile: Option<&str>) -> Instruction {
    Instruction::TurnFaceDown {
        objects: objs(),
        profile: profile.map(str::to_owned),
    }
}

fn face_up(profile: Option<&str>) -> Instruction {
    Instruction::TurnFaceUp {
        objects: objs(),
        profile: profile.map(str::to_owned),
    }
}

fn gain(duration: DurationAST, player: Option<PlayerSelectorAST>) -> Instruction {
    Instruction::GainControl {
        objects: objs(),
        duration,
        player,
    }
}

fn exchange() -> Instruction {
    Instruction::ExchangeControl {
        first: objs(),
        second: other(),
    }
}

fn attach_ins() -> Instruction {
    Instruction::Attach {
        objects: objs(),
        to: other(),
    }
}

fn mutate() -> Instruction {
    Instruction::MutateMerge {
        objects: objs(),
        onto: other(),
    }
}

fn waterbend_ins() -> Instruction {
    Instruction::Waterbend {
        cost: vec![CostAST::TapSource],
    }
}

fn explore() -> Instruction {
    Instruction::Explore { objects: objs() }
}

fn connive() -> Instruction {
    Instruction::Connive {
        n: None,
        objects: objs(),
    }
}

fn discover(n: i64) -> Instruction {
    Instruction::Discover { n: lit(n) }
}

fn tap_ev(o: ObjectId) -> GameEvent {
    GameEvent::Tap { object: o }
}

fn counters_ev(o: ObjectId, kind: &str, n: i64) -> GameEvent {
    GameEvent::AddCounters {
        target: CounterTarget::Object(o),
        kind: kind.to_owned(),
        amount: n,
    }
}

fn zc(o: ObjectId, request: MoveRequest, cause: ZoneChangeCause) -> GameEvent {
    GameEvent::ZoneChange {
        object: o,
        request,
        cause,
    }
}

fn to_zone(kind: ZoneKind) -> MoveRequest {
    MoveRequest::new(kind)
}

fn bottom() -> MoveRequest {
    MoveRequest {
        position: Position::Bottom,
        ..MoveRequest::new(ZoneKind::Library)
    }
}

fn stop(h: &mut SHost, id: u64, matcher: EventMatcher) {
    h.add(ReplacementEffect::new(
        EffectId::new(id),
        matcher,
        Action::Instead(vec![]),
    ));
}

fn counter(h: &SHost, o: ObjectId, kind: &str) -> i64 {
    h.t.ocount(o, kind)
}

fn library(h: &SHost, n: u64) -> Vec<ObjectId> {
    h.zone(ZoneId::Library(p(n)))
}

fn no_counter_events(h: &SHost) -> bool {
    h.submitted()
        .iter()
        .flatten()
        .all(|ev| !matches!(ev, GameEvent::AddCounters { .. }))
}

// ---------------------------------------------------------------------------------------------
// Family and errors
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (C1): instructions of other families, and the state-family instructions that
/// are not in this unit, are `wrong instruction family` errors.
#[test]
fn other_families_are_wrong_family() {
    let h = SHost::new();
    let cases = [
        (
            Instruction::Draw {
                player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                count: lit(1),
            },
            "DRAW",
        ),
        (Instruction::Venture, "VENTURE"),
        (Instruction::RingTempts, "RING_TEMPTS"),
        (Instruction::EmpowerAlly { n: lit(1) }, "EMPOWER_ALLY"),
    ];
    for (ins, op) in cases {
        let (h2, r) = direct(&h, &cx(1, &[], &[]), &ins);
        assert_eq!(
            err_text(r),
            format!("wrong instruction family: {op} is not a state instruction")
        );
        assert!(h2.submitted().is_empty());
    }
}

/// REQ-DSL-010 (S20): a malformed selector (an unbound variable) is an interpreter failure,
/// also for EXPLORE's last-known-information selection.
#[test]
fn malformed_selector_is_interpreter_failure() {
    let h = SHost::new();
    let unbound = ObjectSelectorAST::Ref(ReferenceAST::Bound {
        var: "$test_missing".to_owned(),
    });
    for ins in [
        Instruction::Goad {
            objects: unbound.clone(),
            ends: false,
        },
        Instruction::Explore { objects: unbound },
    ] {
        let (_, r) = direct(&h, &cx(1, &[], &[]), &ins);
        assert!(err_text(r).starts_with("interpreter:"));
    }
}

/// REQ-DSL-010 (C4): a host `ChoiceError` is `Interrupt::Error` unchanged.
#[test]
fn host_error_propagates() {
    let mut h = SHost::new();
    let a = h.creature(1);
    dfc(&mut h, a, false);
    h.fail_flip = true;
    let (_, r) = direct(
        &h,
        &cx(1, &[a], &[]),
        &Instruction::Transform { objects: objs() },
    );
    assert_eq!(err_text(r), "test.flip failure");
}

// ---------------------------------------------------------------------------------------------
// TAP_OR_UNTAP
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-EVENT-001 (CR 701.26a, CR 609.3): TAP emits one batch of Tap events for the
/// untapped, phased-in battlefield permanents, ascending; tapped, phased-out, gone and
/// non-battlefield objects are skipped.
#[test]
fn tap_untapped_permanents_in_one_batch() {
    let mut h = SHost::new();
    let a = h.creature(1);
    let b = h.creature(1);
    let tapped = h.creature(1);
    h.setup(tap_ev(tapped));
    let phased = h.creature(1);
    h.phased.insert(phased);
    let gone = h.creature(1);
    h.kill(gone);
    let in_hand = h.card(1, ZoneKind::Hand, &["Creature"], 0);
    let ctx = cx(1, &[b, tapped, phased, gone, in_hand, a], &[]);
    let out = run(&h, &ctx, &tap(TapAction::Tap), &[]).done();
    assert_eq!(out.submitted(), vec![vec![tap_ev(a), tap_ev(b)]]);
    assert!(out.view(a).tapped && out.view(b).tapped);
    // Everything already tapped: no batch at all.
    let again = run(&out, &cx(1, &[a, b], &[]), &tap(TapAction::Tap), &[]).done();
    assert_eq!(again.submitted().len(), 1);
}

/// REQ-DSL-010, REQ-EVENT-001 (CR 701.26b): UNTAP emits Untap only for tapped permanents.
#[test]
fn untap_tapped_permanents_only() {
    let mut h = SHost::new();
    let a = h.creature(1);
    let b = h.creature(2);
    h.setup(tap_ev(b));
    let out = run(&h, &cx(1, &[a, b], &[]), &tap(TapAction::Untap), &[]).done();
    assert_eq!(out.submitted(), vec![vec![GameEvent::Untap { object: b }]]);
    assert!(!out.view(b).tapped);
    let out2 = run(&h, &cx(1, &[a], &[]), &tap(TapAction::Untap), &[]).done();
    assert!(out2.submitted().is_empty());
}

// ---------------------------------------------------------------------------------------------
// TRANSFORM, CONVERT
// ---------------------------------------------------------------------------------------------

fn dfc(h: &mut SHost, id: ObjectId, instant: bool) {
    h.dfc.insert(
        id,
        DoubleFaced {
            other_face_is_instant_or_sorcery: instant,
        },
    );
}

/// The transform/convert fixture: a flippable DFC, a non-DFC (a meld card is the same: the
/// host says None), a DFC with an instant/sorcery other face, a DFC blocked by the once rule
/// (the source), a face-down DFC, a phased-out DFC and a gone DFC.
fn flip_fixture() -> (SHost, Vec<ObjectId>, ObjectId, ObjectId) {
    let mut h = SHost::new();
    let ok = h.creature(1);
    dfc(&mut h, ok, false);
    let plain = h.creature(1);
    let instant = h.creature(1);
    dfc(&mut h, instant, true);
    let blocked = h.creature(1);
    dfc(&mut h, blocked, false);
    h.once_blocked.insert(blocked);
    let down = h.creature(1);
    dfc(&mut h, down, false);
    h.setup(GameEvent::TurnFaceDown { object: down });
    let phased = h.creature(1);
    dfc(&mut h, phased, false);
    h.phased.insert(phased);
    let gone = h.creature(1);
    dfc(&mut h, gone, false);
    h.kill(gone);
    let all = vec![gone, phased, down, blocked, instant, plain, ok];
    (h, all, ok, blocked)
}

/// REQ-DSL-010, REQ-OBJ-002 (CR 701.27a, CR 701.27d, CR 701.27e, CR 701.27g, CR 712.12a,
/// CR 713.1c): TRANSFORM flips only the face-up DFC whose other face is a permanent face and
/// that the once rule does not block; no bus event.
#[test]
fn transform_flips_eligible_dfc_only() {
    let (h, all, ok, blocked) = flip_fixture();
    let mut ctx = cx(1, &all, &[]);
    ctx.source = Some(blocked);
    let out = run(&h, &ctx, &Instruction::Transform { objects: objs() }, &[]).done();
    assert_eq!(out.flips, vec![(ok, false)]);
    assert!(out.submitted().is_empty());
}

/// REQ-DSL-010, REQ-OBJ-002 (CR 701.28a, CR 701.28f): CONVERT follows the same rules, the
/// once rule included, and flips with `convert == true`.
#[test]
fn convert_flips_eligible_dfc_only() {
    let (h, all, ok, blocked) = flip_fixture();
    let mut ctx = cx(1, &all, &[]);
    ctx.source = Some(blocked);
    let out = run(&h, &ctx, &Instruction::Convert { objects: objs() }, &[]).done();
    assert_eq!(out.flips, vec![(ok, true)]);
    assert!(out.submitted().is_empty());
    // Another source's ability is not blocked (the host's answer).
    let out2 = run(
        &h,
        &cx(1, &[blocked], &[]),
        &Instruction::Convert { objects: objs() },
        &[],
    )
    .done();
    assert_eq!(out2.flips, vec![(blocked, true)]);
}

// ---------------------------------------------------------------------------------------------
// TURN_FACE_DOWN, TURN_FACE_UP
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-OBJ-003 (CR 708.2a, CR 708.2b, CR 712.13, CR 613.2b): TURN_FACE_DOWN
/// emits one TurnFaceDown batch for face-up permanents that can be turned face down, then sets
/// the DEFAULT (or the instruction's) profile; already face-down and "can't" permanents are
/// skipped.
#[test]
fn turn_face_down_with_profiles() {
    let mut h = SHost::new();
    let a = h.creature(1);
    let b = h.creature(1);
    let already = h.creature(1);
    h.setup(GameEvent::TurnFaceDown { object: already });
    let cannot = h.creature(1);
    h.no_face_down.insert(cannot);
    let ctx = cx(1, &[b, already, cannot, a], &[]);
    let out = run(&h, &ctx, &face_down(None), &[]).done();
    assert_eq!(
        out.submitted(),
        vec![vec![
            GameEvent::TurnFaceDown { object: a },
            GameEvent::TurnFaceDown { object: b }
        ]]
    );
    assert_eq!(
        out.profiles,
        vec![(a, "DEFAULT".to_owned()), (b, "DEFAULT".to_owned())]
    );
    assert!(out.view(a).face_down);
    let out2 = run(&h, &cx(1, &[a], &[]), &face_down(Some("test.profile")), &[]).done();
    assert_eq!(out2.profiles, vec![(a, "test.profile".to_owned())]);
}

/// REQ-DSL-010, REQ-EVENT-001 (CR 614.1a): a replacement that stops the TurnFaceDown leaves
/// the permanent face up and no profile is set.
#[test]
fn turn_face_down_replaced_sets_no_profile() {
    let mut h = SHost::new();
    let a = h.creature(1);
    stop(&mut h, 1, EventMatcher::new(BusEventKind::TurnFaceDown));
    let out = run(&h, &cx(1, &[a], &[]), &face_down(None), &[]).done();
    assert_eq!(out.submitted().len(), 1);
    assert!(out.profiles.is_empty());
    assert!(!out.view(a).face_down);
}

/// REQ-DSL-010, REQ-OBJ-003 (CR 708.8, CR 701.40g, CR 701.58g): TURN_FACE_UP turns face-down
/// permanents up in one batch; an instant or sorcery card stays face down with no event; a
/// face-up one is skipped; the profile is ignored.
#[test]
fn turn_face_up_skips_instant_or_sorcery() {
    let mut h = SHost::new();
    let a = h.creature(1);
    let inst = h.creature(1);
    let up = h.creature(1);
    for o in [a, inst] {
        h.setup(GameEvent::TurnFaceDown { object: o });
    }
    h.instant_face_down.insert(inst);
    let out = run(
        &h,
        &cx(1, &[up, inst, a], &[]),
        &face_up(Some("test.profile")),
        &[],
    )
    .done();
    assert_eq!(
        out.submitted(),
        vec![vec![GameEvent::TurnFaceUp { object: a }]]
    );
    assert!(!out.view(a).face_down);
    assert!(out.view(inst).face_down);
    assert!(out.profiles.is_empty());
    let only_inst = run(&h, &cx(1, &[inst], &[]), &face_up(None), &[]).done();
    assert!(only_inst.submitted().is_empty());
}

// ---------------------------------------------------------------------------------------------
// PHASE_OUT
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (CR 702.26b, CR 702.26d, CR 702.26g, CR 702.26h): the selected permanents
/// phase out directly; an Aura on one and an Aura on that Aura phase out indirectly; an Aura
/// both selected and attached phases out only indirectly; a phased-out one is ignored; indirect
/// calls come first, then direct ones, each ascending; no bus event.
#[test]
fn phase_out_direct_and_nested_indirect() {
    let mut h = SHost::new();
    let c = h.creature(1);
    let aura = h.perm(1, &["Enchantment"]);
    let nested = h.perm(1, &["Enchantment"]);
    let other_c = h.creature(2);
    let already = h.creature(2);
    h.phased.insert(already);
    h.setup(GameEvent::Attach {
        attachment: aura,
        target: AttachTarget::Permanent(c),
    });
    h.setup(GameEvent::Attach {
        attachment: nested,
        target: AttachTarget::Permanent(aura),
    });
    let ctx = cx(1, &[aura, already, other_c, c], &[]);
    let out = run(
        &h,
        &ctx,
        &Instruction::PhaseOut {
            until_visit_roll: None,
            objects: objs(),
            until_source_leaves: false,
            until_source_untaps: false,
            tap_on_phase_in: false,
        },
        &[],
    )
    .done();
    assert_eq!(
        out.phase_calls,
        vec![(aura, true), (nested, true), (c, false), (other_c, false)]
    );
    assert!(out.submitted().is_empty());
}

// ---------------------------------------------------------------------------------------------
// ATTACH
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-EVENT-001 (CR 701.3a, CR 701.3b, CR 701.3c, CR 701.3d): legal attachments
/// get one Attach batch (one moves from its old host); one already attached to the target, an
/// illegal one and a non-attachment get nothing.
#[test]
fn attach_legal_skips_same_illegal_and_non_attachment() {
    let mut h = SHost::new();
    let c = h.creature(1);
    let first = h.perm(1, &["Artifact"]);
    let second = h.perm(1, &["Artifact"]);
    let illegal = h.perm(1, &["Enchantment"]);
    let same = h.perm(1, &["Enchantment"]);
    let non = h.perm(1, &["Artifact"]);
    let old_host = h.creature(1);
    for a in [first, second, illegal, same] {
        h.attachable.insert(a);
    }
    h.illegal.insert((illegal, c));
    h.setup(GameEvent::Attach {
        attachment: same,
        target: AttachTarget::Permanent(c),
    });
    h.setup(GameEvent::Attach {
        attachment: second,
        target: AttachTarget::Permanent(old_host),
    });
    let ctx = cx(1, &[non, same, illegal, second, first], &[c]);
    let out = run(&h, &ctx, &attach_ins(), &[]).done();
    assert_eq!(
        out.submitted(),
        vec![vec![
            GameEvent::Attach {
                attachment: first,
                target: AttachTarget::Permanent(c)
            },
            GameEvent::Attach {
                attachment: second,
                target: AttachTarget::Permanent(c)
            },
        ]]
    );
    assert_eq!(out.attached_to(second), Some(Referent::Object(c)));
    assert_eq!(out.attached_to(illegal), None);
    assert_eq!(out.attached_to(non), None);
    // Attaching again to the same host: no event.
    let again = run(&out, &cx(1, &[first], &[c]), &attach_ins(), &[]).done();
    assert_eq!(again.submitted().len(), 1);
}

/// REQ-DSL-010 (CR 701.3b, CR 609.3): `to` naming nothing or two permanents: nothing happens.
#[test]
fn attach_to_nothing_or_two_things() {
    let mut h = SHost::new();
    let a = h.perm(1, &["Artifact"]);
    h.attachable.insert(a);
    let c1 = h.creature(1);
    let c2 = h.creature(2);
    let gone = h.creature(1);
    h.kill(gone);
    for to in [vec![], vec![c1, c2], vec![gone]] {
        let out = run(&h, &cx(1, &[a], &to), &attach_ins(), &[]).done();
        assert!(out.submitted().is_empty());
    }
}

// ---------------------------------------------------------------------------------------------
// GAIN_CONTROL, EXCHANGE_CONTROL
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-ZONE-001 (CR 613.1b, CR 611.2c, CR 302.6): GAIN_CONTROL makes one
/// change_control call with every selected permanent, ascending, those the new controller already
/// controls included (CR 611.2a, CR 613.7b: this effect has its own duration and timestamp); the
/// continuous-control turn restarts only for a permanent whose controller changes.
#[test]
fn gain_control_one_call_with_already_controlled() {
    let mut h = SHost::new();
    h.t.h.game.set_turn_number(3);
    let x = h.creature(2);
    let y = h.creature(2);
    let mine = h.creature(1);
    let mut ctx = cx(1, &[y, mine, x], &[]);
    ctx.source = Some(mine);
    let out = run(&h, &ctx, &gain(DurationAST::UntilEndOfTurn, None), &[]).done();
    assert_eq!(
        out.control_calls,
        vec![(
            vec![(x, p(1)), (y, p(1)), (mine, p(1))],
            DurationAST::UntilEndOfTurn,
            Some(mine)
        )]
    );
    let since = |h: &SHost, id| h.t.h.permanents.get(id).unwrap().controlled_since_turn();
    assert_eq!(since(&out, mine), since(&h, mine));
    assert_eq!(out.view(x).controller, Some(p(1)));
    assert_eq!(
        out.t.h.permanents.get(x).unwrap().controlled_since_turn(),
        3
    );
    assert!(out.submitted().is_empty());
    // Every one already controlled: the effect still applies.
    let kept = run(
        &h,
        &cx(1, &[mine], &[]),
        &gain(DurationAST::Permanent, None),
        &[],
    )
    .done();
    assert_eq!(
        kept.control_calls,
        vec![(vec![(mine, p(1))], DurationAST::Permanent, None)]
    );
}

/// REQ-DSL-010 (CR 613.1b, CR 611.2a): the `player` selector names the new controller; a
/// selector naming no player does nothing; an ended duration does nothing.
#[test]
fn gain_control_player_and_ended_duration() {
    let mut h = SHost::new();
    let mine = h.creature(1);
    let theirs = h.creature(2);
    let ctx = cx(1, &[mine, theirs], &[]);
    let opp = PlayerSelectorAST::Ref(ReferenceAST::EachOpponent);
    let out = run(&h, &ctx, &gain(DurationAST::Permanent, Some(opp)), &[]).done();
    assert_eq!(
        out.control_calls,
        vec![(
            vec![(mine, p(2)), (theirs, p(2))],
            DurationAST::Permanent,
            None
        )]
    );
    let nobody = PlayerSelectorAST::Ref(ReferenceAST::ThatPlayer);
    let out = run(&h, &ctx, &gain(DurationAST::Permanent, Some(nobody)), &[]).done();
    assert!(out.control_calls.is_empty());
    h.t.h.ended = true;
    let out = run(&h, &ctx, &gain(DurationAST::UntilYourNextTurn, None), &[]).done();
    assert!(out.control_calls.is_empty());
}

/// REQ-DSL-010, REQ-CORE-001. CR 115.3, 608.2b, 701.12a–b.
#[test]
fn exchange_control_one_group_requires_both_live_targets() {
    let mut h = SHost::new();
    let a = h.creature(1);
    let b = h.creature(2);
    let c = h.creature(1);
    let gone = h.creature(2);
    h.kill(gone);
    let pair = ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 });
    let ins = Instruction::ExchangeControl {
        first: pair.clone(),
        second: pair,
    };
    for (ids, can) in [
        (vec![a, b], true),
        (vec![b, a], true),
        (vec![a, c], false),
        (vec![a], false),
        (vec![a, gone], false),
        (vec![a, b, c], false),
    ] {
        let mut ctx = cx(1, &[], &[]);
        for id in ids {
            ctx.add_target(0, crate::interp::Referent::Object(id));
        }
        let out = run(&h, &ctx, &ins, &[]).done();
        assert_eq!(out.control_calls.len(), usize::from(can));
        assert_eq!(out.view(a).controller, Some(p(if can { 2 } else { 1 })));
        assert_eq!(out.view(b).controller, Some(p(if can { 1 } else { 2 })));
    }
}

/// REQ-DSL-010 (CR 701.12a, CR 701.12b): EXCHANGE_CONTROL swaps the controllers of two
/// permanents of different controllers for the rest of the game; same controller, a missing
/// side or a side with two permanents: nothing.
#[test]
fn exchange_control_cases() {
    let mut h = SHost::new();
    let a = h.creature(1);
    let b = h.creature(2);
    let c = h.creature(1);
    let gone = h.creature(2);
    h.kill(gone);
    let out = run(&h, &cx(1, &[a], &[b]), &exchange(), &[]).done();
    assert_eq!(
        out.control_calls,
        vec![(vec![(a, p(2)), (b, p(1))], DurationAST::Permanent, None)]
    );
    assert_eq!(out.view(a).controller, Some(p(2)));
    assert_eq!(out.view(b).controller, Some(p(1)));
    for (first, second) in [
        (vec![a], vec![c]),
        (vec![a], vec![gone]),
        (vec![], vec![b]),
        (vec![a, c], vec![b]),
    ] {
        let out = run(&h, &cx(1, &first, &second), &exchange(), &[]).done();
        assert!(out.control_calls.is_empty());
    }
}

// ---------------------------------------------------------------------------------------------
// GOAD
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (CR 701.15a, CR 701.15c, CR 701.15d): GOAD goads each creature by the
/// controller; again by the same player has no effect; another goader doesn't block it;
/// non-creatures are skipped.
#[test]
fn goad_by_one_and_two_players() {
    let mut h = SHost::new();
    let x = h.creature(2);
    let y = h.creature(2);
    let art = h.perm(2, &["Artifact"]);
    h.goads.insert(y, BTreeSet::from([p(2)]));
    let ins = Instruction::Goad {
        objects: objs(),
        ends: false,
    };
    let out = run(&h, &cx(1, &[art, y, x], &[]), &ins, &[]).done();
    assert_eq!(out.goad_calls, vec![(x, p(1)), (y, p(1))]);
    assert_eq!(out.goaded_by(y), BTreeSet::from([p(1), p(2)]));
    let twice = run(&out, &cx(1, &[x, y], &[]), &ins, &[]).done();
    assert_eq!(twice.goad_calls.len(), 2);
}

// ---------------------------------------------------------------------------------------------
// MELD, MUTATE_MERGE
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (CR 701.42a, CR 701.42b, CR 701.42c): two cards of a meld pair meld and the
/// action is recorded; a wrong pair, one object or three objects: nothing.
#[test]
fn meld_pair_only() {
    let mut h = SHost::new();
    let a = h.creature(1);
    let b = h.card(1, ZoneKind::Hand, &["Creature"], 0);
    let c = h.creature(1);
    h.meld_pairs.insert((a, b));
    let ins = Instruction::Meld { objects: objs() };
    let out = run(&h, &cx(1, &[b, a], &[]), &ins, &[]).done();
    assert_eq!(out.meld_calls, vec![(a, b)]);
    assert_eq!(out.notes, vec![KeywordAction::Melded { object: a }]);
    assert!(out.submitted().is_empty());
    for sel in [vec![a, c], vec![a], vec![a, b, c]] {
        let out = run(&h, &cx(1, &sel, &[]), &ins, &[]).done();
        assert!(out.meld_calls.is_empty() && out.notes.is_empty());
    }
}

fn mutate_fixture() -> (SHost, ObjectId, ObjectId) {
    let mut h = SHost::new();
    let spell =
        h.t.h
            .create_full(1, 1, ZoneKind::Stack, &["Creature"], Some((3, 3)));
    let target = h.creature(1);
    (h, spell, target)
}

/// REQ-DSL-010, REQ-DSL-011 (CR 702.140c, CR 702.140d, CR 731.2b): a legal target: the
/// controller answers YES_NO "on top?" before the merge; yes merges on top, no under; the
/// mutate is recorded; no zone change. T3: suspend/resume equals a one-shot replay.
#[test]
fn mutate_merge_over_and_under() {
    let (h, spell, target) = mutate_fixture();
    let ctx = cx(1, &[spell], &[target]);
    let req = run(&h, &ctx, &mutate(), &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::ChooseOptionalTrigger);
    assert_eq!(req.chooser, p(1));
    for (answer, on_top) in [(ChoiceResponse::Yes, true), (ChoiceResponse::No, false)] {
        let out = run(&h, &ctx, &mutate(), &[answer]).done();
        assert_eq!(out.merge_calls, vec![(spell, target, on_top)]);
        assert_eq!(out.notes, vec![KeywordAction::Mutated { object: target }]);
        assert!(out.submitted().is_empty());
    }
    assert_resume(&h, &ctx, &mutate(), &[ChoiceResponse::Yes]);
}

/// REQ-DSL-010 (CR 702.140a, CR 702.140b, CR 608.2b): an illegal target (a Human, another
/// owner's creature, a non-creature, a gone one) makes the spell resolve as a creature spell
/// onto the battlefield under the spell's controller; no merge. No spell: nothing.
#[test]
fn mutate_illegal_target_resolves_as_creature_spell() {
    let (mut h, spell, _) = mutate_fixture();
    let human = h.t.obj(
        1,
        1,
        ZoneKind::Battlefield,
        chars("test.human", &["Creature"], &["Human"], Some((1, 1))),
    );
    let foreign = h.creature(2);
    let art = h.perm(1, &["Artifact"]);
    let gone = h.creature(1);
    h.kill(gone);
    let card = h.card_of(spell);
    let request = MoveRequest {
        controller: Some(p(1)),
        ..to_zone(ZoneKind::Battlefield)
    };
    for t in [human, foreign, art, gone] {
        let out = run(&h, &cx(1, &[spell], &[t]), &mutate(), &[]).done();
        assert_eq!(
            out.submitted(),
            vec![vec![zc(spell, request, ZoneChangeCause::Other)]]
        );
        assert_eq!(out.where_is(card), Some(ZoneId::Battlefield));
        assert_eq!(out.view(out.now(card)).controller, Some(p(1)));
        assert!(out.merge_calls.is_empty() && out.notes.is_empty());
    }
    let out = run(&h, &cx(1, &[], &[human]), &mutate(), &[]).done();
    assert!(out.submitted().is_empty());
}

// ---------------------------------------------------------------------------------------------
// MANIFEST, CLOAK
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-OBJ-003 (CR 701.40a, CR 701.40e, CR 400.7): MANIFEST puts each card onto
/// the battlefield face down under the controller's control, one batch per card in selector
/// order, then sets the MANIFEST profile on the new id and records the action; a permanent is
/// not manifested.
#[test]
fn manifest_one_at_a_time() {
    let mut h = SHost::new();
    let lib = [
        h.card(1, ZoneKind::Library, &["Sorcery"], 0),
        h.card(1, ZoneKind::Library, &["Creature"], 0),
    ];
    let on_bf = h.creature(1);
    let cards: Vec<CardId> = lib.iter().map(|o| h.card_of(*o)).collect();
    let ins = Instruction::Manifest {
        shuffled: false,
        tapped: false,
        player: None,
        objects: objs(),
    };
    let out = run(&h, &cx(1, &[lib[1], on_bf, lib[0]], &[]), &ins, &[]).done();
    let request = MoveRequest {
        face_down: true,
        controller: Some(p(1)),
        ..to_zone(ZoneKind::Battlefield)
    };
    assert_eq!(
        out.submitted(),
        vec![
            vec![zc(lib[1], request, ZoneChangeCause::Other)],
            vec![zc(lib[0], request, ZoneChangeCause::Other)],
        ]
    );
    let new1 = out.now(cards[1]);
    let new0 = out.now(cards[0]);
    assert_eq!(
        out.profiles,
        vec![(new1, "MANIFEST".to_owned()), (new0, "MANIFEST".to_owned())]
    );
    assert_eq!(
        out.notes,
        vec![
            KeywordAction::Manifested {
                object: new1,
                player: p(1)
            },
            KeywordAction::Manifested {
                object: new0,
                player: p(1)
            },
        ]
    );
    assert!(out.view(new0).face_down);
    assert_eq!(out.view(new0).controller, Some(p(1)));
}

/// REQ-DSL-010 (CR 701.58a, CR 701.58e, CR 701.58f, CR 701.40f): CLOAK sets the CLOAK profile;
/// a replaced move leaves the card where it was with no profile and no record; an empty
/// selection does nothing.
#[test]
fn cloak_and_prohibited_and_empty() {
    let mut h = SHost::new();
    let card = h.card(2, ZoneKind::Graveyard, &["Creature"], 0);
    let cid = h.card_of(card);
    let ins = Instruction::Cloak {
        player: None,
        shuffled: false,
        tapped: false,
        objects: objs(),
    };
    let out = run(&h, &cx(1, &[card], &[]), &ins, &[]).done();
    let new = out.now(cid);
    assert_eq!(out.profiles, vec![(new, "CLOAK".to_owned())]);
    assert_eq!(
        out.notes,
        vec![KeywordAction::Cloaked {
            object: new,
            player: p(1)
        }]
    );
    let empty = run(&h, &cx(1, &[], &[]), &ins, &[]).done();
    assert!(empty.submitted().is_empty() && empty.notes.is_empty());
    let mut stopped = h.clone();
    stop(
        &mut stopped,
        1,
        EventMatcher {
            to: Some(ZoneKind::Battlefield),
            ..EventMatcher::new(BusEventKind::ZoneChange)
        },
    );
    let manifest = Instruction::Manifest {
        shuffled: false,
        tapped: false,
        player: None,
        objects: objs(),
    };
    for i in [&ins, &manifest] {
        let out = run(&stopped, &cx(1, &[card], &[]), i, &[]).done();
        assert_eq!(out.submitted().len(), 1);
        assert_eq!(out.where_is(cid), Some(ZoneId::Graveyard(p(2))));
        assert!(out.profiles.is_empty() && out.notes.is_empty());
    }
}

// ---------------------------------------------------------------------------------------------
// EXPLORE
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (CR 701.44a, CR 701.44b): a revealed land goes to the hand, no counter, no
/// question; the card is revealed to all; the explore is recorded.
#[test]
fn explore_land_to_hand() {
    let mut h = SHost::new();
    let e = h.creature(1);
    let land = h.card(1, ZoneKind::Library, &["Land"], 0);
    let cid = h.card_of(land);
    let out = run(&h, &cx(1, &[e], &[]), &explore(), &[]).done();
    assert_eq!(
        out.submitted(),
        vec![vec![zc(
            land,
            to_zone(ZoneKind::Hand),
            ZoneChangeCause::Other
        )]]
    );
    assert_eq!(out.where_is(cid), Some(ZoneId::Hand(p(1))));
    assert_eq!(counter(&out, e, "+1/+1"), 0);
    let now = out.now(cid);
    assert_eq!(
        out.knowledge().known_to(out.zones(), now).unwrap(),
        BTreeSet::from([p(1), p(2)])
    );
    assert_eq!(
        out.notes,
        vec![KeywordAction::Explored {
            object: e,
            controller: p(1)
        }]
    );
}

/// REQ-DSL-010, REQ-DSL-011 (CR 701.44a): a nonland card: a +1/+1 counter, then a YES_NO by
/// the controller: no keeps the card on top, yes puts it into the graveyard.
#[test]
fn explore_nonland_keep_or_graveyard() {
    let mut h = SHost::new();
    let e = h.creature(1);
    let card = h.card(1, ZoneKind::Library, &["Sorcery"], 0);
    let cid = h.card_of(card);
    let ctx = cx(1, &[e], &[]);
    let req = run(&h, &ctx, &explore(), &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::ChooseOptionalTrigger);
    assert_eq!(req.chooser, p(1));
    let keep = run(&h, &ctx, &explore(), &[ChoiceResponse::No]).done();
    assert_eq!(counter(&keep, e, "+1/+1"), 1);
    assert_eq!(keep.where_is(cid), Some(ZoneId::Library(p(1))));
    assert_eq!(keep.submitted(), vec![vec![counters_ev(e, "+1/+1", 1)]]);
    let gy = run(&h, &ctx, &explore(), &[ChoiceResponse::Yes]).done();
    assert_eq!(counter(&gy, e, "+1/+1"), 1);
    assert_eq!(gy.where_is(cid), Some(ZoneId::Graveyard(p(1))));
    assert_eq!(gy.notes.len(), 1);
}

/// REQ-DSL-010 (CR 701.44a, CR 609.3): an empty library: the counter, no question, recorded.
#[test]
fn explore_empty_library() {
    let mut h = SHost::new();
    let e = h.creature(1);
    let out = run(&h, &cx(1, &[e], &[]), &explore(), &[]).done();
    assert_eq!(out.submitted(), vec![vec![counters_ev(e, "+1/+1", 1)]]);
    assert_eq!(out.notes.len(), 1);
}

/// REQ-DSL-010 (CR 701.44c, CR 702.26b): the explorer is gone: last known information names
/// the controller; no counter, but the reveal and graveyard parts still run. A phased-out
/// explorer or a card in another zone does not explore.
#[test]
fn explore_explorer_gone() {
    let mut h = SHost::new();
    let e = h.creature(2);
    let card = h.card(2, ZoneKind::Library, &["Sorcery"], 0);
    let cid = h.card_of(card);
    h.kill(e);
    let ctx = cx(1, &[e], &[]);
    let req = run(&h, &ctx, &explore(), &[]).pending();
    assert_eq!(req.chooser, p(2));
    let out = run(&h, &ctx, &explore(), &[ChoiceResponse::Yes]).done();
    assert_eq!(out.where_is(cid), Some(ZoneId::Graveyard(p(2))));
    assert!(no_counter_events(&out));
    assert_eq!(
        out.notes,
        vec![KeywordAction::Explored {
            object: e,
            controller: p(2)
        }]
    );
    let mut h2 = SHost::new();
    let ph = h2.creature(1);
    h2.phased.insert(ph);
    let in_hand = h2.card(1, ZoneKind::Hand, &["Creature"], 0);
    let out = run(&h2, &cx(1, &[ph, in_hand], &[]), &explore(), &[]).done();
    assert!(out.notes.is_empty() && out.submitted().is_empty());
}

/// REQ-DSL-010, REQ-DSL-011 (CR 701.44d): two explorers of one controller: the controller
/// chooses which explores first (OBJECTS, min 1, max 1); the other follows without a choice.
/// T3: a suspend/resume run equals a one-shot replay.
#[test]
fn explore_two_explorers_one_controller_choice() {
    let mut h = SHost::new();
    let e1 = h.creature(1);
    let e2 = h.creature(1);
    let ctx = cx(1, &[e1, e2], &[]);
    let req = run(&h, &ctx, &explore(), &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::SelectObjectsFromZone);
    assert_eq!(req.chooser, p(1));
    assert_eq!((req.min, req.max), (1, 1));
    let out = run(&h, &ctx, &explore(), &[select(&[e2])]).done();
    assert_eq!(
        out.notes,
        vec![
            KeywordAction::Explored {
                object: e2,
                controller: p(1)
            },
            KeywordAction::Explored {
                object: e1,
                controller: p(1)
            },
        ]
    );
    assert_eq!(
        out.submitted(),
        vec![
            vec![counters_ev(e2, "+1/+1", 1)],
            vec![counters_ev(e1, "+1/+1", 1)]
        ]
    );
    let _ = h.card(1, ZoneKind::Library, &["Sorcery"], 0);
    let _ = h.card(1, ZoneKind::Library, &["Sorcery"], 0);
    assert_resume(
        &h,
        &ctx,
        &explore(),
        &[select(&[e1]), ChoiceResponse::Yes, ChoiceResponse::No],
    );
}

/// REQ-DSL-010 (CR 701.44d, CR 101.4): explorers of two controllers explore in APNAP order,
/// the active player's first, with no choice.
#[test]
fn explore_two_controllers_apnap() {
    for active in [1, 2] {
        let mut h = SHost::wrap(THost {
            h: Host::with(2, active, 7),
            ..THost::new()
        });
        let theirs = h.creature(2);
        let mine = h.creature(1);
        let out = run(&h, &cx(1, &[theirs, mine], &[]), &explore(), &[]).done();
        let first = KeywordAction::Explored {
            object: mine,
            controller: p(1),
        };
        let second = KeywordAction::Explored {
            object: theirs,
            controller: p(2),
        };
        let expected = if active == 1 {
            vec![first, second]
        } else {
            vec![second, first]
        };
        assert_eq!(out.notes, expected);
    }
}

// ---------------------------------------------------------------------------------------------
// CONNIVE
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-DSL-011 (CR 701.50a): draw, then the controller chooses a card to discard
/// (OBJECTS, min 1, max 1 over the hand); a land discard gives no counter, a nonland discard
/// a +1/+1 counter; the connive is recorded.
#[test]
fn connive_land_and_nonland() {
    let mut h = SHost::new();
    let c = h.creature(1);
    let land = h.card(1, ZoneKind::Hand, &["Land"], 0);
    let drawn = h.card(1, ZoneKind::Library, &["Sorcery"], 0);
    let drawn_card = h.card_of(drawn);
    let ctx = cx(1, &[c], &[]);
    let req = run(&h, &ctx, &connive(), &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::SelectObjectsFromZone);
    assert_eq!((req.min, req.max), (1, 1));
    let out = run(&h, &ctx, &connive(), &[select(&[land])]).done();
    assert_eq!(
        out.submitted(),
        vec![
            vec![GameEvent::Draw { player: p(1) }],
            vec![zc(
                land,
                to_zone(ZoneKind::Graveyard),
                ZoneChangeCause::Discard
            )],
        ]
    );
    assert_eq!(counter(&out, c, "+1/+1"), 0);
    let drawn_id = out.now(drawn_card);
    let out = run(&h, &ctx, &connive(), &[select(&[drawn_id])]).done();
    assert_eq!(counter(&out, c, "+1/+1"), 1);
    assert_eq!(out.where_is(drawn_card), Some(ZoneId::Graveyard(p(1))));
    assert_eq!(
        out.notes,
        vec![KeywordAction::Connived {
            object: c,
            controller: p(1)
        }]
    );
}

/// REQ-DSL-010 (CR 608.2d, CR 609.3, CR 701.50f): an empty library still emits the draw; an
/// empty hand skips the discard; one card in hand is discarded without a choice; the connive
/// is recorded.
#[test]
fn connive_empty_library_and_hand() {
    let mut h = SHost::new();
    let c = h.creature(1);
    let out = run(&h, &cx(1, &[c], &[]), &connive(), &[]).done();
    assert_eq!(
        out.submitted(),
        vec![vec![GameEvent::Draw { player: p(1) }]]
    );
    assert_eq!(counter(&out, c, "+1/+1"), 0);
    assert_eq!(out.notes.len(), 1);
    let mut h2 = SHost::new();
    let c2 = h2.creature(1);
    let only = h2.card(1, ZoneKind::Hand, &["Sorcery"], 0);
    let oc = h2.card_of(only);
    let out = run(&h2, &cx(1, &[c2], &[]), &connive(), &[]).done();
    assert_eq!(out.submitted().len(), 3);
    assert_eq!(out.where_is(oc), Some(ZoneId::Graveyard(p(1))));
    assert_eq!(counter(&out, c2, "+1/+1"), 1);
    // A "can't draw" effect stops the draw event only (as for DRAW).
    let mut h3 = h2.clone();
    h3.t.h.prohibited.insert(Prohibited::Draw(p(1)));
    let out = run(&h3, &cx(1, &[c2], &[]), &connive(), &[]).done();
    assert_eq!(out.submitted().len(), 2);
    assert_eq!(out.where_is(oc), Some(ZoneId::Graveyard(p(1))));
}

/// REQ-DSL-010 (CR 701.50b): the conniver is gone: the draw and discard happen for its last
/// known controller, no counter, the connive is recorded.
#[test]
fn connive_conniver_gone() {
    let mut h = SHost::new();
    let c = h.creature(2);
    let card = h.card(2, ZoneKind::Hand, &["Sorcery"], 0);
    let cid = h.card_of(card);
    h.kill(c);
    let out = run(&h, &cx(1, &[c], &[]), &connive(), &[]).done();
    assert_eq!(out.where_is(cid), Some(ZoneId::Graveyard(p(2))));
    assert!(no_counter_events(&out));
    assert_eq!(
        out.notes,
        vec![KeywordAction::Connived {
            object: c,
            controller: p(2)
        }]
    );
}

// ---------------------------------------------------------------------------------------------
// DISCOVER
// ---------------------------------------------------------------------------------------------

/// A library (top first): a land, a nonland with mana value 5, a nonland with mana value 2,
/// one more card.
fn discover_fixture() -> (SHost, Vec<CardId>) {
    let mut h = SHost::new();
    let ids = [
        h.card(1, ZoneKind::Library, &["Land"], 0),
        h.card(1, ZoneKind::Library, &["Sorcery"], 5),
        h.card(1, ZoneKind::Library, &["Sorcery"], 2),
        h.card(1, ZoneKind::Library, &["Creature"], 1),
    ];
    let cards = ids.iter().map(|o| h.card_of(*o)).collect();
    (h, cards)
}

fn is_exile_batch(batch: &[GameEvent]) -> bool {
    batch.len() == 1
        && matches!(&batch[0], GameEvent::ZoneChange { cause, .. } if *cause == ZoneChangeCause::Exile)
}

/// REQ-DSL-010, REQ-DSL-011 (CR 701.57a, CR 701.57c): exile one at a time until a nonland card
/// with mana value at most N (a land and a higher value before it); YES_NO "cast it"; yes casts
/// it free with N as the limit; the others go to the bottom; the discovered card is recorded.
#[test]
fn discover_found_and_cast() {
    let (h, cards) = discover_fixture();
    let ctx = cx(1, &[], &[]);
    let req = run(&h, &ctx, &discover(3), &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::ChooseOptionalTrigger);
    let out = run(&h, &ctx, &discover(3), &[ChoiceResponse::Yes]).done();
    let hit = out.now(cards[2]);
    assert_eq!(out.where_is(cards[2]), Some(ZoneId::Exile));
    assert_eq!(out.cast_calls, vec![(p(1), hit, 3)]);
    let exiles = out.submitted().iter().filter(|b| is_exile_batch(b)).count();
    assert_eq!(exiles, 3);
    // The land and the 5 went to the bottom, under the untouched card.
    let lib: Vec<CardId> = library(&out, 1).iter().map(|o| out.card_of(*o)).collect();
    assert_eq!(lib.len(), 3);
    assert_eq!(lib[0], cards[3]);
    assert_eq!(
        lib[1..].iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([cards[0], cards[1]])
    );
    assert_eq!(
        out.notes,
        vec![KeywordAction::Discovered {
            player: p(1),
            discovered: Some(hit)
        }]
    );
}

/// REQ-DSL-010 (CR 701.57a): not cast (answer no, or the host does not cast it): the card goes
/// to the hand.
#[test]
fn discover_found_not_cast_goes_to_hand() {
    let (mut h, cards) = discover_fixture();
    let ctx = cx(1, &[], &[]);
    let out = run(&h, &ctx, &discover(3), &[ChoiceResponse::No]).done();
    assert!(out.cast_calls.is_empty());
    assert_eq!(out.where_is(cards[2]), Some(ZoneId::Hand(p(1))));
    h.cast_ok = false;
    let out = run(&h, &ctx, &discover(3), &[ChoiceResponse::Yes]).done();
    assert_eq!(out.cast_calls.len(), 1);
    assert_eq!(out.where_is(cards[2]), Some(ZoneId::Hand(p(1))));
}

/// REQ-DSL-010 (CR 701.57a, CR 701.57b): none found: every exiled card goes back to the bottom,
/// no question, recorded with no discovered card. N = 0 finds a nonland card with mana value
/// 0. An empty library: only the record.
#[test]
fn discover_none_found_and_zero() {
    let (h, cards) = discover_fixture();
    let out = run(&h, &cx(1, &[], &[]), &discover(0), &[]).done();
    assert_eq!(library(&out, 1).len(), 4);
    assert!(
        cards
            .iter()
            .all(|c| out.where_is(*c) == Some(ZoneId::Library(p(1))))
    );
    assert_eq!(
        out.notes,
        vec![KeywordAction::Discovered {
            player: p(1),
            discovered: None
        }]
    );
    let mut h0 = SHost::new();
    let land = h0.card(1, ZoneKind::Library, &["Land"], 0);
    let zero = h0.card(1, ZoneKind::Library, &["Sorcery"], 0);
    let zero_card = h0.card_of(zero);
    let land_card = h0.card_of(land);
    let out = run(&h0, &cx(1, &[], &[]), &discover(0), &[ChoiceResponse::No]).done();
    assert_eq!(out.where_is(zero_card), Some(ZoneId::Hand(p(1))));
    assert_eq!(out.where_is(land_card), Some(ZoneId::Library(p(1))));
    assert!(matches!(
        out.notes[0],
        KeywordAction::Discovered {
            discovered: Some(_),
            ..
        }
    ));
    let empty = run(&SHost::new(), &cx(1, &[], &[]), &discover(3), &[]).done();
    assert!(empty.submitted().is_empty());
    assert_eq!(empty.notes.len(), 1);
}

/// REQ-DSL-010, REQ-CORE-006 (CR 701.57a, R3): the random bottom order is a Fisher-Yates
/// permutation from the state's PRNG (one draw per swap, from the last index down to 1): the
/// same seed gives the same order and the same events (T4); one batch per bottom move.
#[test]
fn discover_random_bottom_order_is_deterministic() {
    let mut h = SHost::new();
    for _ in 0..5 {
        h.card(1, ZoneKind::Library, &["Land"], 0);
    }
    let ctx = cx(1, &[], &[]);
    let a = run(&h, &ctx, &discover(3), &[]);
    let b = run(&h, &ctx, &discover(3), &[]);
    assert_eq!(a.hash(), b.hash());
    let a = a.done();
    let b = b.done();
    assert_eq!(a.submitted(), b.submitted());
    assert_eq!(library(&a, 1), library(&b, 1));
    assert_eq!(a.t.h.random_calls, vec![5, 4, 3, 2]);
    let bottoms = a
        .submitted()
        .iter()
        .filter(|batch| {
            batch.len() == 1
                && matches!(&batch[0], GameEvent::ZoneChange { request, .. } if *request == bottom())
        })
        .count();
    assert_eq!(bottoms, 5);
}

/// REQ-DSL-010 (CR 609.3): a replacement that keeps the top card in the library stops the
/// exiling (no endless loop); the discover is still recorded.
#[test]
fn discover_exile_replaced_stops() {
    let (mut h, _) = discover_fixture();
    stop(
        &mut h,
        1,
        EventMatcher {
            to: Some(ZoneKind::Exile),
            ..EventMatcher::new(BusEventKind::ZoneChange)
        },
    );
    let out = run(&h, &cx(1, &[], &[]), &discover(3), &[]).done();
    assert_eq!(out.submitted().len(), 1);
    assert_eq!(out.notes.len(), 1);
}

// ---------------------------------------------------------------------------------------------
// BLIGHT
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (CR 701.68b, CR 701.68d): no creature they control (an opponent's and a
/// phased-out one don't count), or N <= 0: no counters, the blight is recorded with no
/// creature.
#[test]
fn blight_cannot() {
    let mut h = SHost::new();
    let _theirs = h.creature(2);
    let ph = h.creature(1);
    h.phased.insert(ph);
    let none = vec![KeywordAction::Blighted {
        player: p(1),
        creature: None,
    }];
    let out = run(
        &h,
        &cx(1, &[], &[]),
        &Instruction::Blight {
            n: lit(2),
            player: None,
        },
        &[],
    )
    .done();
    assert!(out.submitted().is_empty());
    assert_eq!(out.notes, none);
    let _mine = h.creature(1);
    for n in [0, -1] {
        let out = run(
            &h,
            &cx(1, &[], &[]),
            &Instruction::Blight {
                n: lit(n),
                player: None,
            },
            &[],
        )
        .done();
        assert!(out.submitted().is_empty());
        assert_eq!(out.notes, none);
    }
}

/// REQ-DSL-010, REQ-DSL-011 (CR 701.68a, CR 701.68c): the player chooses one creature they
/// control (OBJECTS, min 1, max 1) and puts N -1/-1 counters on it; one creature needs no
/// choice.
#[test]
fn blight_chosen() {
    let mut h = SHost::new();
    let _c1 = h.creature(1);
    let c2 = h.creature(1);
    let _ = h.creature(2);
    let _ = h.perm(1, &["Artifact"]);
    let ins = Instruction::Blight {
        n: lit(2),
        player: None,
    };
    let req = run(&h, &cx(1, &[], &[]), &ins, &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::SelectObjectsFromZone);
    assert_eq!((req.min, req.max), (1, 1));
    let out = run(&h, &cx(1, &[], &[]), &ins, &[select(&[c2])]).done();
    assert_eq!(out.submitted(), vec![vec![counters_ev(c2, "-1/-1", 2)]]);
    assert_eq!(counter(&out, c2, "-1/-1"), 2);
    assert_eq!(
        out.notes,
        vec![KeywordAction::Blighted {
            player: p(1),
            creature: Some(c2)
        }]
    );
    let mut one = SHost::new();
    let only = one.creature(1);
    let out = run(&one, &cx(1, &[], &[]), &ins, &[]).done();
    assert_eq!(counter(&out, only, "-1/-1"), 2);
}

// ---------------------------------------------------------------------------------------------
// WATERBEND
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (CR 701.67a, CR 701.67c): with no generic mana there is no choice; the host
/// pays with 0 tapped and the waterbend is recorded.
#[test]
fn waterbend_zero_generic() {
    let mut h = SHost::new();
    let _ = h.creature(1);
    let out = run(&h, &cx(1, &[], &[]), &waterbend_ins(), &[]).done();
    assert_eq!(out.pay_calls, vec![(p(1), 0)]);
    assert!(out.submitted().is_empty());
    assert_eq!(out.notes, vec![KeywordAction::Waterbended { player: p(1) }]);
}

/// REQ-DSL-010, REQ-DSL-011 (CR 701.67a, CR 701.26a): the payer chooses up to G untapped
/// artifacts and creatures they control (OBJECTS, min 0, max G); paid: the chosen are tapped
/// in one batch after payment.
#[test]
fn waterbend_partial_tapping() {
    let mut h = SHost::new();
    h.generic = 2;
    let art = h.perm(1, &["Artifact"]);
    let cr = h.creature(1);
    let tapped = h.creature(1);
    h.setup(tap_ev(tapped));
    let _land = h.perm(1, &["Land"]);
    let _theirs = h.creature(2);
    let ctx = cx(1, &[], &[]);
    let req = run(&h, &ctx, &waterbend_ins(), &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::SelectObjectsFromZone);
    assert_eq!((req.min, req.max), (0, 2));
    let out = run(&h, &ctx, &waterbend_ins(), &[select(&[art])]).done();
    assert_eq!(out.pay_calls, vec![(p(1), 1)]);
    assert_eq!(out.submitted(), vec![vec![tap_ev(art)]]);
    assert!(out.view(art).tapped && !out.view(cr).tapped);
    assert_eq!(out.notes, vec![KeywordAction::Waterbended { player: p(1) }]);
}

/// REQ-DSL-010 (CR 701.67a): the payment is refused: nothing is tapped, nothing recorded.
#[test]
fn waterbend_refused_taps_nothing() {
    let mut h = SHost::new();
    h.generic = 1;
    h.pay_ok = false;
    let art = h.perm(1, &["Artifact"]);
    let out = run(&h, &cx(1, &[], &[]), &waterbend_ins(), &[select(&[art])]).done();
    assert_eq!(out.pay_calls, vec![(p(1), 1)]);
    assert!(out.submitted().is_empty());
    assert!(!out.view(art).tapped);
    assert!(out.notes.is_empty());
}

// ---------------------------------------------------------------------------------------------
// Determinism
// ---------------------------------------------------------------------------------------------

/// REQ-CORE-006 (T4): the same instruction run twice from identical hosts gives identical
/// event lists and state hashes, for a choice-free and a choice-asking instruction.
#[test]
fn identical_hosts_identical_events() {
    let mut h = SHost::new();
    let a = h.creature(1);
    let b = h.creature(2);
    let _ = h.card(1, ZoneKind::Library, &["Sorcery"], 0);
    for (ctx, ins, answers) in [
        (cx(1, &[b, a], &[]), tap(TapAction::Tap), vec![]),
        (cx(1, &[a], &[]), explore(), vec![ChoiceResponse::Yes]),
    ] {
        let x = run(&h, &ctx, &ins, &answers);
        let y = run(&h, &ctx, &ins, &answers);
        assert_eq!(x.hash(), y.hash());
        assert_eq!(x.done().submitted(), y.done().submitted());
    }
}
