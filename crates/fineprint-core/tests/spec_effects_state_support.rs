// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared synthetic host and helpers for the state-instruction spec tests of
//! `fineprint_core::effects` (REQ-DSL-010, REQ-DSL-011, REQ-OBJ-002, REQ-OBJ-003,
//! REQ-ZONE-001, REQ-EVENT-001, REQ-CORE-006). Black-box: written from the work-item brief only
//! (#61 FP-059), against the pinned public API.
//!
//! The `spec_effects_state*.rs` test files include this file with
//! `mod spec_effects_state_support;`; on its own it is an empty test target. It reuses the
//! committed token-unit host (`spec_effects_tokens_support.rs`, whose `emit` runs the real
//! replacement bus, `process_batch`, `sba = false`) and wraps it in [`SHost`], which adds the
//! [`StateHost`] seam: every seam read is answered from a table the test controls, and every
//! seam call is recorded, in order, in [`SHost::log`]. Every card is synthetic and neutrally
//! named (R5).

#![allow(dead_code, unused_imports)]

#[path = "spec_effects_tokens_support.rs"]
pub mod base;

pub use base::*;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{CardId, EffectId, ObjectId, PlayerId};
pub use fineprint_core::effects::{
    DoubleFaced, KeywordAction, StateHost, execute_state_instruction,
};
pub use fineprint_core::events::ExecutedEvent;
use fineprint_core::knowledge::Knowledge;
use fineprint_core::layers::CopyException;
use fineprint_core::memory::Memory;
pub use fineprint_core::permanent::AttachTarget;
use fineprint_core::txn::Transactional;
pub use fineprint_core::zones::Position as ZPos;
pub use fineprint_dsl::effect::{Position as DslPosition, TapAction};

/// The counter kind of -1/-1 counters.
pub const MINUS: &str = "-1/-1";

/// The first id [`SHost::meld`] / [`SHost::merge`] return (far above any id the tests issue).
pub const FRESH_BASE: u64 = 900_000;

// ---------------------------------------------------------------------------------------------
// recorded seam calls
// ---------------------------------------------------------------------------------------------

/// A `StateHost` seam call, recorded in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// `flip_face(object, convert)`.
    Flip(ObjectId, bool),
    /// `set_face_down_profile(object, profile)`.
    Profile(ObjectId, String),
    /// `phase_out(object, indirect)`.
    PhaseOut(ObjectId, bool),
    /// `change_control(changes, duration, source)`.
    Control(Vec<(ObjectId, PlayerId)>, DurationAST, Option<ObjectId>),
    /// `goad(object, by)`.
    Goad(ObjectId, PlayerId),
    /// `meld(first, second)` and the id returned.
    Meld(ObjectId, ObjectId, ObjectId),
    /// `merge(spell, onto, on_top)` and the id returned.
    Merge(ObjectId, ObjectId, bool, ObjectId),
    /// `note_keyword_action(action)`.
    Action(KeywordAction),
    /// `pay_cost_reduced(payer, cost, generic_tapped)`.
    Pay(PlayerId, Vec<CostAST>, u32),
    /// `cast_free(player, card, max_mana_value)`.
    Cast(PlayerId, ObjectId, i64),
}

// ---------------------------------------------------------------------------------------------
// the state host
// ---------------------------------------------------------------------------------------------

/// The token-unit host plus the `StateHost` tables and recordings.
#[derive(Clone)]
pub struct SHost {
    /// The wrapped host (real components, real bus).
    pub h: Host,
    // --- tables the tests set ---
    /// `is_phased_out`.
    pub phased: BTreeSet<ObjectId>,
    /// `double_faced`: present = Some, value = `other_face_is_instant_or_sorcery`.
    pub dfc: BTreeMap<ObjectId, bool>,
    /// `flip_blocked_by_once_rule`: objects for which the host answers true.
    pub once_blocked: BTreeSet<ObjectId>,
    /// S3 mode: when true, `flip_blocked_by_once_rule(o, ctx)` is also true when `o` has
    /// flipped in this host before and `ctx.source == Some(o)` (an ability of the permanent
    /// itself, CR 701.27g); a spell or another object's ability is never blocked.
    pub once_rule_by_source: bool,
    /// The objects whose other face is up now (toggled by `flip_face`).
    pub back_up: BTreeSet<ObjectId>,
    /// How many times each object flipped.
    pub flips: BTreeMap<ObjectId, u32>,
    /// `cannot_turn_face_down`.
    pub no_face_down: BTreeSet<ObjectId>,
    /// `face_down_is_instant_or_sorcery`.
    pub fd_instant: BTreeSet<ObjectId>,
    /// `can_attach(attachment, target)` pairs that are legal.
    pub attachable: BTreeSet<(ObjectId, ObjectId)>,
    /// Controller overrides (set by `change_control` or the test).
    pub control: BTreeMap<ObjectId, PlayerId>,
    /// `goaded_by`.
    pub goads: BTreeMap<ObjectId, BTreeSet<PlayerId>>,
    /// `can_meld` pairs (either order).
    pub meldable: BTreeSet<(ObjectId, ObjectId)>,
    /// Mana values by card.
    pub mv: BTreeMap<CardId, i64>,
    /// Extra subtypes by card.
    pub subtypes: BTreeMap<CardId, BTreeSet<String>>,
    /// `generic_mana_in`.
    pub generic: u32,
    /// `pay_cost_reduced` result.
    pub pay_ok: bool,
    /// `cast_free` result.
    pub cast_ok: bool,
    /// `duration_already_ended`.
    pub duration_ended: bool,
    next_fresh: u64,
    // --- recordings ---
    /// Every seam call, in order.
    pub log: Vec<Call>,
    /// For every batch handed to `emit`, `log.len()` at that moment (orders batches against
    /// seam calls).
    pub emits_at: Vec<usize>,
}

impl SHost {
    /// Two players (P1 active).
    pub fn new() -> SHost {
        SHost::wrap(Host::new())
    }

    /// Two players, `active` active, PRNG `seed`.
    pub fn two(active: PlayerId, seed: u64) -> SHost {
        SHost::wrap(Host::with(2, active, seed))
    }

    pub fn wrap(h: Host) -> SHost {
        SHost {
            h,
            phased: BTreeSet::new(),
            dfc: BTreeMap::new(),
            once_blocked: BTreeSet::new(),
            once_rule_by_source: false,
            back_up: BTreeSet::new(),
            flips: BTreeMap::new(),
            no_face_down: BTreeSet::new(),
            fd_instant: BTreeSet::new(),
            attachable: BTreeSet::new(),
            control: BTreeMap::new(),
            goads: BTreeMap::new(),
            meldable: BTreeSet::new(),
            mv: BTreeMap::new(),
            subtypes: BTreeMap::new(),
            generic: 0,
            pay_ok: true,
            cast_ok: true,
            duration_ended: false,
            next_fresh: FRESH_BASE,
            log: Vec::new(),
            emits_at: Vec::new(),
        }
    }

    // ----- setup -----

    /// A battlefield permanent of `card` owned and controlled by `owner`.
    pub fn perm(&mut self, owner: PlayerId, card: Card) -> ObjectId {
        self.h.add(ZoneKind::Battlefield, owner, card)
    }

    /// A battlefield permanent of `card` owned by `owner`, controlled by `controller`.
    pub fn perm_ctl(&mut self, owner: PlayerId, controller: PlayerId, card: Card) -> ObjectId {
        self.h
            .add_controlled(ZoneKind::Battlefield, owner, Some(controller), card)
    }

    /// A 2/2 creature on the battlefield owned and controlled by `owner`.
    pub fn creature(&mut self, owner: PlayerId) -> ObjectId {
        self.perm(owner, Card::Creature(2, 2))
    }

    /// A card in a zone.
    pub fn card_in(&mut self, kind: ZoneKind, owner: PlayerId, card: Card) -> ObjectId {
        self.h.add(kind, owner, card)
    }

    /// A library listed top first; `mvs[i]` is the mana value of card `i`.
    pub fn library_mv(&mut self, owner: PlayerId, cards: &[(Card, i64)]) -> Vec<ObjectId> {
        let plain: Vec<Card> = cards.iter().map(|(c, _)| *c).collect();
        let ids = self.h.library(owner, &plain);
        for (id, (_, mv)) in ids.iter().zip(cards) {
            let cid = self.h.card_of(*id);
            self.mv.insert(cid, *mv);
        }
        ids
    }

    /// Sets the mana value of the card behind `object`.
    pub fn set_mv(&mut self, object: ObjectId, mv: i64) {
        let cid = self.h.card_of(object);
        self.mv.insert(cid, mv);
    }

    /// Adds subtype `s` to the card behind `object`.
    pub fn add_subtype(&mut self, object: ObjectId, s: &str) {
        let cid = self.h.card_of(object);
        self.subtypes.entry(cid).or_default().insert(s.to_string());
    }

    /// Test setup: taps `object` (plain event layer).
    pub fn tap(&mut self, object: ObjectId) {
        self.h.tap(object);
    }

    /// Test setup: turns `object` face down (plain event layer).
    pub fn face_down(&mut self, object: ObjectId) {
        self.h.setup(GameEvent::TurnFaceDown { object });
    }

    /// Test setup: attaches `attachment` to the permanent `target` (plain event layer).
    pub fn attach(&mut self, attachment: ObjectId, target: ObjectId) {
        self.h.setup(GameEvent::Attach {
            attachment,
            target: AttachTarget::Permanent(target),
        });
    }

    /// Test setup: moves `object` to `to`; returns its new id (the old id is then gone, its
    /// last known information kept).
    pub fn kill(&mut self, object: ObjectId, to: ZoneKind) -> ObjectId {
        self.h.setup_move(object, to)
    }

    /// Goaded by `by` (test setup).
    pub fn set_goaded(&mut self, object: ObjectId, by: PlayerId) {
        self.goads.entry(object).or_default().insert(by);
    }

    // ----- reads -----

    pub fn tapped(&self, object: ObjectId) -> bool {
        self.h.tapped(object)
    }

    pub fn is_face_down(&self, object: ObjectId) -> bool {
        self.h.zones.object(object).expect("present").face_down
    }

    pub fn now(&self, object: ObjectId) -> Option<ObjectId> {
        self.h.now(object)
    }

    pub fn zone_kind_of(&self, object: ObjectId) -> Option<ZoneKind> {
        self.h.zone_kind_of(object)
    }

    pub fn contents(&self, zone: ZoneId) -> Vec<ObjectId> {
        self.h.contents(zone)
    }

    pub fn counter(&self, object: ObjectId, kind: &str) -> i64 {
        self.h.counter(object, kind)
    }

    /// The players whose stored KnownTo holds the card behind `object` (current id).
    pub fn known_to(&self, object: ObjectId) -> BTreeSet<PlayerId> {
        self.h
            .knowledge
            .known_to(&self.h.zones, object)
            .expect("object in a zone")
    }

    /// The keyword actions noted, in order.
    pub fn actions(&self) -> Vec<KeywordAction> {
        self.log
            .iter()
            .filter_map(|c| match c {
                Call::Action(a) => Some(a.clone()),
                _ => None,
            })
            .collect()
    }

    /// Canonical bytes: the wrapped host plus every table and recording (via `Debug`).
    pub fn canonical(&self) -> Vec<u8> {
        let mut out = self.h.canonical();
        let part = format!(
            "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
            self.phased,
            self.dfc,
            self.once_blocked,
            self.once_rule_by_source,
            self.back_up,
            self.flips,
            self.no_face_down,
            self.fd_instant,
            self.attachable,
            self.control,
            self.goads,
            self.meldable,
            self.mv,
            self.subtypes,
            self.generic,
            self.pay_ok,
            self.cast_ok,
            self.duration_ended,
            self.next_fresh,
            (&self.log, &self.emits_at)
        )
        .into_bytes();
        out.extend((part.len() as u64).to_le_bytes());
        out.extend(part);
        out
    }

    pub fn hash(&self) -> Digest {
        sha256(&self.canonical())
    }

    fn patch(&self, mut v: ObjectView) -> ObjectView {
        if let Some(p) = self.control.get(&v.id) {
            v.controller = Some(*p);
        }
        let card = match self.h.zones.object(v.id) {
            Some(r) => Some(r.card),
            None => self.h.lki.get(v.id).map(|r| r.card()),
        };
        if let Some(card) = card {
            if let Some(mv) = self.mv.get(&card) {
                v.mana_value = *mv;
            }
            if let Some(extra) = self.subtypes.get(&card) {
                v.characteristics.subtypes.extend(extra.iter().cloned());
            }
        }
        v
    }
}

impl Default for SHost {
    fn default() -> SHost {
        SHost::new()
    }
}

impl Transactional for SHost {
    fn state_hash(&self) -> Digest {
        self.hash()
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.h.game.turn().active_player()
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl InterpEnv for SHost {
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
        self.h.object(id).map(|v| self.patch(v))
    }

    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        self.h.lki(id).map(|v| self.patch(v))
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

    /// What `object` is attached to, from the real permanents container.
    fn attached_to(&self, object: ObjectId) -> Option<Referent> {
        self.h.permanents.attached_to(object).map(|t| match t {
            AttachTarget::Permanent(o) | AttachTarget::Card(o) => Referent::Object(o),
            AttachTarget::Player(p) => Referent::Player(p),
        })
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

impl EffectHost for SHost {
    fn zones(&self) -> &Zones {
        EffectHost::zones(&self.h)
    }

    fn knowledge(&self) -> &Knowledge {
        EffectHost::knowledge(&self.h)
    }

    fn knowledge_mut(&mut self) -> &mut Knowledge {
        self.h.knowledge_mut()
    }

    fn emit(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        self.emits_at.push(self.log.len());
        self.h.emit(choices, batch)
    }

    fn registry_mut(&mut self) -> &mut ReplacementRegistry {
        self.h.registry_mut()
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
        self.h.prohibited(what)
    }

    fn duration_already_ended(&self, _duration: &DurationAST, _source: Option<ObjectId>) -> bool {
        self.duration_ended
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

impl TokenHost for SHost {
    fn vocabulary(&self) -> &RulesVocabulary {
        self.h.vocabulary()
    }

    fn object_counters(&self, object: ObjectId) -> BTreeMap<String, i64> {
        self.h.object_counters(object)
    }

    fn player_counters(&self, player: PlayerId) -> BTreeMap<String, i64> {
        self.h.player_counters(player)
    }

    fn token_definition(&self, id: &str) -> Option<TokenSpec> {
        self.h.token_definition(id)
    }

    fn register_token_card(&mut self, spec: &TokenSpec) -> Result<CardId, ChoiceError> {
        self.h.register_token_card(spec)
    }

    fn copy_token_card(
        &mut self,
        source: ObjectId,
        exceptions: &[CopyException],
    ) -> Result<Option<CardId>, ChoiceError> {
        self.h.copy_token_card(source, exceptions)
    }

    fn grant_subtype(&mut self, object: ObjectId, subtype: &str) -> Result<(), ChoiceError> {
        self.h.grant_subtype(object, subtype)
    }
}

impl StateHost for SHost {
    fn is_phased_out(&self, object: ObjectId) -> bool {
        self.phased.contains(&object)
    }

    fn double_faced(&self, object: ObjectId) -> Option<DoubleFaced> {
        self.dfc.get(&object).map(|instant| DoubleFaced {
            other_face_is_instant_or_sorcery: *instant,
        })
    }

    fn flip_blocked_by_once_rule(&self, object: ObjectId, ctx: &EvalContext) -> bool {
        if self.once_blocked.contains(&object) {
            return true;
        }
        self.once_rule_by_source
            && self.flips.get(&object).copied().unwrap_or(0) > 0
            && ctx.source == Some(object)
    }

    fn flip_face(&mut self, object: ObjectId, convert: bool) -> Result<(), ChoiceError> {
        self.log.push(Call::Flip(object, convert));
        *self.flips.entry(object).or_insert(0) += 1;
        if !self.back_up.remove(&object) {
            self.back_up.insert(object);
        }
        Ok(())
    }

    fn cannot_turn_face_down(&self, object: ObjectId) -> bool {
        self.no_face_down.contains(&object)
    }

    fn face_down_is_instant_or_sorcery(&self, object: ObjectId) -> bool {
        self.fd_instant.contains(&object)
    }

    fn set_face_down_profile(
        &mut self,
        object: ObjectId,
        profile: &str,
    ) -> Result<(), ChoiceError> {
        self.log.push(Call::Profile(object, profile.to_string()));
        Ok(())
    }

    fn attachments_of(&self, host: ObjectId) -> Vec<ObjectId> {
        self.h
            .permanents
            .attachments_of(AttachTarget::Permanent(host))
    }

    fn can_attach(&self, attachment: ObjectId, target: ObjectId) -> bool {
        self.attachable.contains(&(attachment, target))
    }

    fn phase_out(&mut self, object: ObjectId, indirect: bool) -> Result<(), ChoiceError> {
        self.log.push(Call::PhaseOut(object, indirect));
        self.phased.insert(object);
        Ok(())
    }

    fn change_control(
        &mut self,
        changes: &[(ObjectId, PlayerId)],
        duration: &DurationAST,
        source: Option<ObjectId>,
    ) -> Result<(), ChoiceError> {
        self.log
            .push(Call::Control(changes.to_vec(), duration.clone(), source));
        for (o, p) in changes {
            self.control.insert(*o, *p);
        }
        Ok(())
    }

    fn goaded_by(&self, object: ObjectId) -> BTreeSet<PlayerId> {
        self.goads.get(&object).cloned().unwrap_or_default()
    }

    fn goad(&mut self, object: ObjectId, by: PlayerId) -> Result<(), ChoiceError> {
        self.log.push(Call::Goad(object, by));
        self.goads.entry(object).or_default().insert(by);
        Ok(())
    }

    fn can_meld(&self, first: ObjectId, second: ObjectId) -> bool {
        self.meldable.contains(&(first, second)) || self.meldable.contains(&(second, first))
    }

    fn meld(&mut self, first: ObjectId, second: ObjectId) -> Result<ObjectId, ChoiceError> {
        let id = ObjectId::new(self.next_fresh);
        self.next_fresh += 1;
        self.log.push(Call::Meld(first, second, id));
        Ok(id)
    }

    fn merge(
        &mut self,
        spell: ObjectId,
        onto: ObjectId,
        on_top: bool,
    ) -> Result<ObjectId, ChoiceError> {
        let id = ObjectId::new(self.next_fresh);
        self.next_fresh += 1;
        self.log.push(Call::Merge(spell, onto, on_top, id));
        Ok(id)
    }

    fn note_keyword_action(&mut self, action: KeywordAction) -> Result<(), ChoiceError> {
        self.log.push(Call::Action(action));
        Ok(())
    }

    fn generic_mana_in(&self, _cost: &[CostAST]) -> u32 {
        self.generic
    }

    fn pay_cost_reduced(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        generic_tapped: u32,
    ) -> Result<bool, Interrupt> {
        self.log
            .push(Call::Pay(payer, cost.to_vec(), generic_tapped));
        Ok(self.pay_ok)
    }

    fn cast_free(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        card: ObjectId,
        max_mana_value: i64,
    ) -> Result<bool, Interrupt> {
        self.log.push(Call::Cast(player, card, max_mana_value));
        Ok(self.cast_ok)
    }
}

// ---------------------------------------------------------------------------------------------
// running instructions
// ---------------------------------------------------------------------------------------------

/// The session procedure running `instr` with `ctx` through `execute_state_instruction`.
pub fn state_procedure(
    ctx: EvalContext,
    instr: Instruction,
) -> impl Fn(&mut SHost, &mut ChoiceContext<'_>) -> Result<Out, Interrupt> + Clone {
    move |h: &mut SHost, c: &mut ChoiceContext<'_>| match execute_state_instruction(
        h, c, &ctx, &instr,
    ) {
        Ok(()) => Ok(Ok(())),
        Err(Interrupt::Pending(p)) => Err(Interrupt::Pending(p)),
        Err(Interrupt::Error(e)) => Ok(Err(e)),
    }
}

/// The result of one run driven to completion.
pub struct SRun {
    pub before: SHost,
    pub after: SHost,
    pub requests: Vec<PendingChoiceRequest>,
    pub answers: Vec<ChoiceResponse>,
    pub out: Out,
    pub hash: Digest,
}

impl SRun {
    /// Panics unless the run succeeded.
    pub fn ok(self) -> SRun {
        if let Err(e) = &self.out {
            panic!("expected success, got {e:?}");
        }
        self
    }

    /// The batches' events emitted by this run, per batch.
    pub fn batches(&self) -> Vec<Vec<GameEvent>> {
        self.after.h.emitted[self.before.h.emitted.len()..]
            .iter()
            .map(|b| b.events().iter().map(|i| i.event().clone()).collect())
            .collect()
    }

    /// Every event emitted by this run, flattened.
    pub fn events(&self) -> Vec<GameEvent> {
        self.batches().into_iter().flatten().collect()
    }

    /// The executed events of this run only.
    pub fn executed_events(&self) -> Vec<GameEvent> {
        let skip = self.before.h.reports.len();
        self.after.h.reports[skip..]
            .iter()
            .flat_map(|r| r.executed.iter().flat_map(|b| b.events.iter()))
            .map(|e| e.instance.event().clone())
            .collect()
    }

    /// The executed events (with outcomes) of this run only.
    pub fn executed(&self) -> Vec<ExecutedEvent> {
        let skip = self.before.h.reports.len();
        self.after.h.reports[skip..]
            .iter()
            .flat_map(|r| r.executed.iter().flat_map(|b| b.events.iter().cloned()))
            .collect()
    }

    /// The seam calls of this run only.
    pub fn calls(&self) -> Vec<Call> {
        self.after.log[self.before.log.len()..].to_vec()
    }

    /// The keyword actions of this run only.
    pub fn actions(&self) -> Vec<KeywordAction> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Action(a) => Some(a),
                _ => None,
            })
            .collect()
    }

    /// The seam calls of this run other than keyword actions.
    pub fn non_action_calls(&self) -> Vec<Call> {
        self.calls()
            .into_iter()
            .filter(|c| !matches!(c, Call::Action(_)))
            .collect()
    }

    /// The procedure error message (`ChoiceError::Procedure`); panics otherwise.
    pub fn procedure_error(&self) -> String {
        match &self.out {
            Err(ChoiceError::Procedure(m)) => m.clone(),
            other => panic!("expected a ChoiceError::Procedure, got {other:?}"),
        }
    }

    /// The index in `calls()` of the first call matching `f`.
    pub fn call_index(&self, f: impl Fn(&Call) -> bool) -> Option<usize> {
        self.calls().iter().position(f)
    }

    /// For every batch of this run, how many of this run's seam calls came before it.
    pub fn batch_positions(&self) -> Vec<usize> {
        let base = self.before.log.len();
        self.after.emits_at[self.before.emits_at.len()..]
            .iter()
            .map(|n| n - base)
            .collect()
    }

    /// The last seam call of this run is `action`, and it comes after every batch.
    pub fn assert_action_last(&self, action: &KeywordAction) {
        let calls = self.calls();
        assert_eq!(
            calls.last(),
            Some(&Call::Action(action.clone())),
            "calls {calls:?}"
        );
        let at = calls.len() - 1;
        assert!(
            self.batch_positions().iter().all(|p| *p <= at),
            "the action comes after every event batch"
        );
    }

    /// Nothing emitted and no seam call made.
    pub fn assert_nothing_done(&self) {
        assert!(
            self.batches().is_empty(),
            "no batch expected, got {:?}",
            self.batches()
        );
        assert!(
            self.calls().is_empty(),
            "no seam call expected, got {:?}",
            self.calls()
        );
        assert!(
            self.after.h.world_bytes() == self.before.h.world_bytes(),
            "the game state changed"
        );
    }
}

/// Drives `instr` on `base` to completion, answering the `i`-th request with `answer(i, req)`.
pub fn sdrive(
    base: SHost,
    ctx: &EvalContext,
    instr: &Instruction,
    mut answer: impl FnMut(usize, &PendingChoiceRequest) -> ChoiceResponse,
) -> SRun {
    let before = base.clone();
    let mut session = match ChoiceSession::start(base, state_procedure(ctx.clone(), instr.clone()))
    {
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
        Status::Done { state, output } => SRun {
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
pub fn srun(base: SHost, ctx: &EvalContext, instr: &Instruction) -> SRun {
    sdrive(base, ctx, instr, |i, req| {
        panic!("unexpected request #{i}: {req:?}")
    })
}

/// Runs `instr`, answering the requests with `answers` in order (exactly that many).
pub fn srun_with(
    base: SHost,
    ctx: &EvalContext,
    instr: &Instruction,
    answers: &[ChoiceResponse],
) -> SRun {
    let r = sdrive(base, ctx, instr, |i, req| match answers.get(i) {
        Some(a) => a.clone(),
        None => panic!("unexpected request #{i}: {req:?}"),
    });
    assert_eq!(r.requests.len(), answers.len(), "number of requests");
    r
}

/// REQ-DSL-011 / REQ-CORE-006: the first question leaves the base state untouched; answering
/// `answers` one by one and `ChoiceSession::replay` with the same answers end with the same
/// state hash and the same events. Returns the stepwise run.
pub fn sreplay_check(
    base: SHost,
    ctx: &EvalContext,
    instr: &Instruction,
    answers: &[ChoiceResponse],
) -> SRun {
    let base_hash = base.hash();
    let proc_ = state_procedure(ctx.clone(), instr.clone());
    let session = ChoiceSession::start(base.clone(), proc_.clone()).expect("session starts");
    assert!(
        session.pending().is_some(),
        "the instruction asks a question"
    );
    assert_eq!(
        session.base().hash(),
        base_hash,
        "base changed while pending"
    );
    let stepwise = srun_with(base.clone(), ctx, instr, answers);
    let replayed = ChoiceSession::replay(base, proc_, answers).expect("replay succeeds");
    assert!(replayed.pending().is_none(), "replay finished");
    assert_eq!(
        replayed.state_hash(),
        stepwise.hash,
        "resumed-from-answers equals from-scratch"
    );
    match replayed.status() {
        Status::Done { state, .. } => {
            let replay_events: Vec<Vec<GameEvent>> = state.h.emitted
                [stepwise.before.h.emitted.len()..]
                .iter()
                .map(|b| b.events().iter().map(|i| i.event().clone()).collect())
                .collect();
            assert_eq!(replay_events, stepwise.batches(), "identical events");
            assert_eq!(
                state.log[stepwise.before.log.len()..],
                stepwise.calls()[..],
                "identical seam calls"
            );
        }
        Status::Pending(_) => unreachable!(),
    }
    stepwise
}

// ---------------------------------------------------------------------------------------------
// builders and answers
// ---------------------------------------------------------------------------------------------

/// A context for `controller` binding `$x` to `objects`.
pub fn cx(controller: PlayerId, objects: &[ObjectId]) -> EvalContext {
    bind(ctx(controller), "x", ro(objects))
}

/// As [`cx`] with a source.
pub fn cx_src(controller: PlayerId, source: ObjectId, objects: &[ObjectId]) -> EvalContext {
    let mut c = cx(controller, objects);
    c.source = Some(source);
    c
}

/// `BOUND($x)`.
pub fn x() -> ObjectSelectorAST {
    sel("x")
}

pub fn yes() -> ChoiceResponse {
    ChoiceResponse::Yes
}

pub fn no() -> ChoiceResponse {
    ChoiceResponse::No
}

/// Whether `req` is a YES_NO question (CHOOSE_OPTIONAL_TRIGGER).
pub fn is_yes_no(req: &PendingChoiceRequest) -> bool {
    req.choice_type == ChoiceType::ChooseOptionalTrigger
}

/// The `(object, request, cause)` of every ZoneChange in `events`.
pub fn zcs(events: &[GameEvent]) -> Vec<(ObjectId, MoveRequest, ZoneChangeCause)> {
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

/// A move request to `to` on top, face up, no controller.
pub fn req_to(to: ZoneKind) -> MoveRequest {
    MoveRequest::new(to)
}

/// The battlefield request `{to: Battlefield, position: Top, face_down, controller}`.
pub fn bf_req(face_down: bool, controller: PlayerId) -> MoveRequest {
    let mut r = MoveRequest::new(ZoneKind::Battlefield);
    r.face_down = face_down;
    r.controller = Some(controller);
    r
}

pub fn add_counters(object: ObjectId, kind: &str, amount: i64) -> GameEvent {
    GameEvent::AddCounters {
        target: CounterTarget::Object(object),
        kind: kind.to_string(),
        amount,
    }
}
