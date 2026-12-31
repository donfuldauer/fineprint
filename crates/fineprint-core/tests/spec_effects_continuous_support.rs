// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared synthetic host and helpers for the continuous-effect and control-flow spec tests of
//! `fineprint_core::effects` (REQ-DSL-010, REQ-DSL-011, REQ-EVENT-001, REQ-EVENT-002,
//! REQ-LAYER-003, REQ-CORE-006). Black-box: written from the #63 FP-061 brief only, against the
//! pinned public API (`ContinuousHost`, `FlowHost`, `execute_continuous_instruction`,
//! `execute_flow_instruction`, `expiry_hook`, `hook_expires`).
//!
//! The `spec_effects_continuous*.rs` files include this file with
//! `mod spec_effects_continuous_support;` and the `spec_effects_flow*.rs` files reach it through
//! `spec_effects_flow_support.rs`; on its own it is an empty test target. It reuses the
//! committed state-unit host (`spec_effects_state_support.rs`, which wraps the token-unit host
//! whose `emit` runs the real replacement bus) and wraps its `SHost` in [`CHost`], which adds
//! the `ContinuousHost` and `FlowHost` seams:
//!
//! - layer groups go to the real `ContinuousEffects::register_group` /
//!   `register_group_for_as_long_as` with a test `LayerEnvironment` built from the battlefield
//!   (selectors match through the [`CHost::layer_matches`] table), so a resolved selector part
//!   is locked by the real registry (CR 611.2c);
//! - player and rule parts go to the real `PostLayerEffects`;
//! - delayed triggers go to the real `DelayedTriggers::register`;
//! - `execute_nested` routes the instruction to the real entry point of its family (zone,
//!   damage, counter, token, state, continuous, flow);
//! - every seam call, every `next_effect_id`, every `pay_unless_cost` and every
//!   `player_stat` read is recorded, in order, in [`CHost::log`].
//!
//! Every card is synthetic and neutrally named (R5).

#![allow(dead_code, unused_imports)]

#[path = "spec_effects_state_support.rs"]
pub mod sbase;

pub use sbase::*;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, sha256};
pub use fineprint_base::ids::{CardId, EffectId, ObjectId, PlayerId, Timestamp};
pub use fineprint_core::choice::{
    ChoiceReason, Generated, ResolvedCandidates, ResolvedChoice, generate_request,
};
pub use fineprint_core::effects::{
    ContinuousHost, ExpiryHook, FlowHost, Remembered, TurnEvent, VoteChoice,
    execute_continuous_instruction, execute_flow_instruction, execute_zone_instruction,
    expiry_hook, hook_expires,
};
pub use fineprint_core::interp::eval_value;
use fineprint_core::knowledge::Knowledge;
pub use fineprint_core::layers::{
    Affected as LAffected, ContinuousEffect, ContinuousEffects, EffectOrigin, ForAsLongAsWindow,
    LayerEnvironment, LayerModification, MatchContext, ObjectBase, PlayerAffected,
    PlayerPassEffect, PostLayerEffects, RuleEffect,
};
use fineprint_core::memory::Memory;
pub use fineprint_core::triggers::{
    DelayedTriggerId, DelayedTriggers, EventField, PendingTrigger, TriggerOrigin,
};
use fineprint_core::txn::Transactional;
pub use fineprint_dsl::ability::{
    Affected as DAffected, CharacteristicEffect, Layer, Modification, PlayerEffect, PtValue,
    RuleKind, RuleModification, StaticEffect, StepId, Trigger, TriggeredAbilityAST,
};
pub use fineprint_dsl::choice::ChoiceCandidates;
pub use fineprint_dsl::effect::{InstructionMode, MemoryStore, RememberSource};
pub use fineprint_dsl::expr::Cmp;
pub use fineprint_dsl::text::RewritableCategory;

// ---------------------------------------------------------------------------------------------
// recorded calls
// ---------------------------------------------------------------------------------------------

/// A seam call (or counted read), recorded in order.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // a log of a few calls
pub enum CCall {
    /// `EffectHost::next_effect_id` and the id returned.
    NextEffectId(EffectId),
    /// `new_timestamp` and the timestamp returned.
    NewTimestamp(Timestamp),
    /// `compile_modification(layer, modification, ..)`.
    Compile(Layer, Modification),
    /// `rule_effect_players(.., modification)`.
    RulePlayers(RuleModification),
    /// `register_layer_group(parts, window)` and whether the host registered the group
    /// (`Err` = the host's error message).
    LayerGroup {
        parts: Vec<(EffectId, ContinuousEffect)>,
        window: Option<ForAsLongAsWindow>,
        result: Result<bool, String>,
    },
    /// `register_player_effect(id, effect)`.
    PlayerEffect(EffectId, PlayerPassEffect),
    /// `register_rule_effect(id, effect)`.
    RuleEffect(EffectId, RuleEffect),
    /// `EffectHost::expire_effect(id, duration)`.
    Expire(EffectId, DurationAST),
    /// `register_delayed_trigger(source, controller, ability, captured, one_shot)`.
    Delayed {
        source: ObjectId,
        controller: PlayerId,
        ability: TriggeredAbilityAST,
        captured: BTreeMap<String, EventField>,
        one_shot: bool,
    },
    /// `event_mark()` and the mark returned.
    EventMark(u64),
    /// `action_occurrences_since(mark, instructions)` and the count returned.
    Occurrences(u64, Vec<Instruction>, u32),
    /// `queue_triggers(triggers)`.
    Queue(Vec<PendingTrigger>),
    /// `execute_nested(.., ctx, instruction)`: the instruction and the context's bindings.
    Nested(Instruction, BTreeMap<String, Vec<Referent>>),
    /// `remember(source, key, into, value)`.
    Remember(Option<ObjectId>, String, MemoryStore, Remembered),
    /// `EffectHost::pay_unless_cost(payer, cost, source)`.
    PayUnless(PlayerId, Vec<CostAST>, Option<ObjectId>),
    /// `InterpEnv::player_stat(player, ..)` (a counted read).
    StatRead(PlayerId),
}

/// One recorded `register_layer_group` call: parts, window, result.
pub type GroupCall = (
    Vec<(EffectId, ContinuousEffect)>,
    Option<ForAsLongAsWindow>,
    Result<bool, String>,
);

/// What `pay_unless_cost` answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayKnob {
    /// Ok(true): the payer paid.
    Paid,
    /// Ok(false): the payer did not pay.
    Unpaid,
    /// Asks the payer a YES_NO question through the choice protocol (yes = paid), so
    /// `Interrupt::Pending` crosses the seam.
    Ask,
}

// ---------------------------------------------------------------------------------------------
// the continuous / flow host
// ---------------------------------------------------------------------------------------------

/// The state-unit host plus the `ContinuousHost` / `FlowHost` tables, real registries and
/// recordings.
#[derive(Clone)]
pub struct CHost {
    /// The wrapped host (real components, real bus).
    pub s: SHost,
    // --- tables the tests set ---
    /// The test `LayerEnvironment`'s selector table: a candidate matches a selector iff it is in
    /// the set listed for that selector (no entry: nothing matches).
    pub layer_matches: Vec<(ObjectSelectorAST, BTreeSet<ObjectId>)>,
    /// What `rule_effect_players` returns.
    pub rule_players: PlayerAffected,
    /// What `action_occurrences_since` returns; `None` = the number of events emitted since
    /// the mark.
    pub occurrences: Option<u32>,
    /// How `pay_unless_cost` answers.
    pub pay: PayKnob,
    /// The last timestamp issued.
    pub next_ts: u64,
    // --- real components ---
    /// The layer registry.
    pub layers: ContinuousEffects,
    /// The post-layer registry.
    pub post: PostLayerEffects,
    /// The delayed-trigger store.
    pub delayed: DelayedTriggers,
    /// Every trigger queued, in order.
    pub queued: Vec<PendingTrigger>,
    /// Every remembered value, in order.
    pub memory: Vec<(Option<ObjectId>, String, MemoryStore, Remembered)>,
    /// Player effects the real post-layer registry refused, with its message.
    pub post_refusals: Vec<(EffectId, String)>,
    // --- recordings ---
    /// Every recorded call, in order.
    pub log: RefCell<Vec<CCall>>,
}

impl CHost {
    /// Two players (P1 active), turn 1.
    pub fn new() -> CHost {
        CHost::wrap(SHost::new())
    }

    /// Three players (P1, P2, P3 in seat order), `active` active.
    pub fn three(active: PlayerId) -> CHost {
        CHost::wrap(SHost::wrap(Host::three(active)))
    }

    /// `players` players, `active` active, PRNG `seed`.
    pub fn with(players: usize, active: PlayerId, seed: u64) -> CHost {
        CHost::wrap(SHost::wrap(Host::with(players, active, seed)))
    }

    pub fn wrap(s: SHost) -> CHost {
        CHost {
            s,
            layer_matches: Vec::new(),
            rule_players: PlayerAffected::Selector(PlayerSelectorAST::Players(
                PlayerGroup::AllPlayers,
            )),
            occurrences: None,
            pay: PayKnob::Unpaid,
            next_ts: 100,
            layers: ContinuousEffects::new(),
            post: PostLayerEffects::new(),
            delayed: DelayedTriggers::new(),
            queued: Vec::new(),
            memory: Vec::new(),
            post_refusals: Vec::new(),
            log: RefCell::new(Vec::new()),
        }
    }

    fn rec(&self, c: CCall) {
        self.log.borrow_mut().push(c);
    }

    /// A copy of the log.
    pub fn calls(&self) -> Vec<CCall> {
        self.log.borrow().clone()
    }

    // ----- setup -----

    /// A 2/2 creature on the battlefield owned and controlled by `owner`.
    pub fn creature(&mut self, owner: PlayerId) -> ObjectId {
        self.s.creature(owner)
    }

    /// A battlefield artifact owned and controlled by `owner`.
    pub fn artifact(&mut self, owner: PlayerId) -> ObjectId {
        self.s.perm(owner, Card::Artifact)
    }

    /// Test setup: moves `object` to `to`; returns its new id.
    pub fn kill(&mut self, object: ObjectId, to: ZoneKind) -> ObjectId {
        self.s.kill(object, to)
    }

    /// Sets the turn number.
    pub fn set_turn(&mut self, n: u64) {
        self.s.h.game.set_turn_number(n);
    }

    /// Sets the controller override of `object` (the `ObjectView.controller` the unit reads).
    pub fn set_controller(&mut self, object: ObjectId, p: PlayerId) {
        self.s.control.insert(object, p);
    }

    /// The selector `sel` matches exactly `objects` in the test layer environment.
    pub fn layer_match(&mut self, sel: ObjectSelectorAST, objects: &[ObjectId]) {
        self.layer_matches
            .push((sel, objects.iter().copied().collect()));
    }

    /// The life total of `p`.
    pub fn life(&self, p: PlayerId) -> i64 {
        self.s.h.life(p)
    }

    /// The test layer environment as of now: every battlefield object with its current view.
    pub fn env(&self) -> CEnv {
        let mut bases = BTreeMap::new();
        for id in self.s.h.objects_in(Zone::Battlefield) {
            if let Some(v) = InterpEnv::object(self, id) {
                bases.insert(
                    id,
                    ObjectBase {
                        characteristics: v.characteristics.clone(),
                        controller: v.controller,
                        on_battlefield: true,
                    },
                );
            }
        }
        CEnv {
            bases,
            matches: self.layer_matches.clone(),
        }
    }

    /// Canonical bytes: the wrapped host plus every table, registry and recording (`Debug`).
    pub fn canonical(&self) -> Vec<u8> {
        let mut out = self.s.canonical();
        let part = format!(
            "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
            self.layer_matches,
            self.rule_players,
            self.occurrences,
            self.pay,
            self.next_ts,
            self.layers,
            self.post,
            self.delayed,
            self.queued,
            (&self.memory, &self.post_refusals),
            self.log.borrow()
        )
        .into_bytes();
        out.extend((part.len() as u64).to_le_bytes());
        out.extend(part);
        out
    }

    pub fn hash(&self) -> Digest {
        sha256(&self.canonical())
    }
}

impl Default for CHost {
    fn default() -> CHost {
        CHost::new()
    }
}

/// The test `LayerEnvironment`: a snapshot of the battlefield and the selector table.
pub struct CEnv {
    pub bases: BTreeMap<ObjectId, ObjectBase>,
    pub matches: Vec<(ObjectSelectorAST, BTreeSet<ObjectId>)>,
}

impl LayerEnvironment for CEnv {
    fn objects(&self) -> Vec<ObjectId> {
        self.bases.keys().copied().collect()
    }

    fn base(&self, id: ObjectId) -> Option<ObjectBase> {
        self.bases.get(&id).cloned()
    }

    fn matches(&self, selector: &ObjectSelectorAST, ctx: &MatchContext<'_>) -> bool {
        self.matches
            .iter()
            .find(|(s, _)| s == selector)
            .is_some_and(|(_, set)| set.contains(&ctx.candidate))
    }
}

impl Transactional for CHost {
    fn state_hash(&self) -> Digest {
        self.hash()
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.s.h.game.turn().active_player()
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl InterpEnv for CHost {
    fn players(&self) -> Vec<PlayerId> {
        self.s.players()
    }

    fn active_player(&self) -> Option<PlayerId> {
        self.s.active_player()
    }

    fn turn_number(&self) -> u64 {
        self.s.turn_number()
    }

    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        self.s.objects_in(zone)
    }

    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        InterpEnv::object(&self.s, id)
    }

    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        InterpEnv::lki(&self.s, id)
    }

    /// Counted: every read is recorded as [`CCall::StatRead`].
    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64> {
        self.rec(CCall::StatRead(player));
        self.s.player_stat(player, stat)
    }

    fn devotion(&self, player: PlayerId, colors: &[String]) -> i64 {
        self.s.devotion(player, colors)
    }

    fn has_max_speed(&self, player: PlayerId) -> bool {
        self.s.has_max_speed(player)
    }

    fn history(&self) -> &History {
        self.s.history()
    }

    fn attached_to(&self, object: ObjectId) -> Option<Referent> {
        self.s.attached_to(object)
    }

    fn defending_player(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.s.defending_player(attacker)
    }

    fn memory(&self, object: ObjectId) -> Option<&Memory> {
        self.s.memory(object)
    }

    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        self.s.spells_cast_this_turn()
    }

    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        self.s.creatures_died_this_turn()
    }

    fn mana_spent_to_cast(&self, spell: ObjectId, color: Option<&str>) -> i64 {
        self.s.mana_spent_to_cast(spell, color)
    }

    fn text_token_value(&self, source: ObjectId, token_id: &str) -> Option<String> {
        self.s.text_token_value(source, token_id)
    }
}

impl EffectHost for CHost {
    fn zones(&self) -> &Zones {
        EffectHost::zones(&self.s)
    }

    fn knowledge(&self) -> &Knowledge {
        EffectHost::knowledge(&self.s)
    }

    fn knowledge_mut(&mut self) -> &mut Knowledge {
        self.s.knowledge_mut()
    }

    fn emit(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        self.s.emit(choices, batch)
    }

    fn registry_mut(&mut self) -> &mut ReplacementRegistry {
        self.s.registry_mut()
    }

    fn next_effect_id(&mut self) -> EffectId {
        let id = self.s.next_effect_id();
        self.rec(CCall::NextEffectId(id));
        id
    }

    fn random_below(&mut self, n: u64) -> u64 {
        self.s.random_below(n)
    }

    fn shuffle_library(&mut self, player: PlayerId) -> Result<(), ChoiceError> {
        self.s.shuffle_library(player)
    }

    fn prohibited(&self, what: &Prohibited) -> bool {
        self.s.prohibited(what)
    }

    fn duration_already_ended(&self, duration: &DurationAST, source: Option<ObjectId>) -> bool {
        self.s.duration_already_ended(duration, source)
    }

    fn grant_play_permission(
        &mut self,
        grant: PlayPermission,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.s.grant_play_permission(grant, duration)
    }

    fn schedule_exile_return(
        &mut self,
        ret: ExileReturn,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.s.schedule_exile_return(ret, duration)
    }

    fn expire_effect(
        &mut self,
        effect: EffectId,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.rec(CCall::Expire(effect, duration.clone()));
        Ok(())
    }

    fn clear_damage_and_remove_from_combat(&mut self, object: ObjectId) -> Result<(), ChoiceError> {
        self.s.clear_damage_and_remove_from_combat(object)
    }

    fn pay_unless_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        self.rec(CCall::PayUnless(payer, cost.to_vec(), source));
        match self.pay {
            PayKnob::Paid => Ok(true),
            PayKnob::Unpaid => Ok(false),
            PayKnob::Ask => {
                let s = spec(you(), ChoiceKind::YesNo);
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
                match generate_request(choices.next_request_id(), &s, resolved)? {
                    Generated::Ask(req) => Ok(choices.ask(req)? == ChoiceResponse::Yes),
                    Generated::Random => Ok(false),
                }
            }
        }
    }
}

impl TokenHost for CHost {
    fn vocabulary(&self) -> &RulesVocabulary {
        self.s.vocabulary()
    }

    fn object_counters(&self, object: ObjectId) -> BTreeMap<String, i64> {
        self.s.object_counters(object)
    }

    fn player_counters(&self, player: PlayerId) -> BTreeMap<String, i64> {
        self.s.player_counters(player)
    }

    fn token_definition(&self, id: &str) -> Option<TokenSpec> {
        self.s.token_definition(id)
    }

    fn register_token_card(&mut self, spec: &TokenSpec) -> Result<CardId, ChoiceError> {
        self.s.register_token_card(spec)
    }

    fn copy_token_card(
        &mut self,
        source: ObjectId,
        exceptions: &[fineprint_core::layers::CopyException],
    ) -> Result<Option<CardId>, ChoiceError> {
        self.s.copy_token_card(source, exceptions)
    }

    fn grant_subtype(&mut self, object: ObjectId, subtype: &str) -> Result<(), ChoiceError> {
        self.s.grant_subtype(object, subtype)
    }
}

impl StateHost for CHost {
    fn is_phased_out(&self, object: ObjectId) -> bool {
        self.s.is_phased_out(object)
    }

    fn double_faced(&self, object: ObjectId) -> Option<DoubleFaced> {
        self.s.double_faced(object)
    }

    fn flip_blocked_by_once_rule(&self, object: ObjectId, ctx: &EvalContext) -> bool {
        self.s.flip_blocked_by_once_rule(object, ctx)
    }

    fn flip_face(&mut self, object: ObjectId, convert: bool) -> Result<(), ChoiceError> {
        self.s.flip_face(object, convert)
    }

    fn cannot_turn_face_down(&self, object: ObjectId) -> bool {
        self.s.cannot_turn_face_down(object)
    }

    fn face_down_is_instant_or_sorcery(&self, object: ObjectId) -> bool {
        self.s.face_down_is_instant_or_sorcery(object)
    }

    fn set_face_down_profile(
        &mut self,
        object: ObjectId,
        profile: &str,
    ) -> Result<(), ChoiceError> {
        self.s.set_face_down_profile(object, profile)
    }

    fn attachments_of(&self, host: ObjectId) -> Vec<ObjectId> {
        self.s.attachments_of(host)
    }

    fn can_attach(&self, attachment: ObjectId, target: ObjectId) -> bool {
        self.s.can_attach(attachment, target)
    }

    fn phase_out(&mut self, object: ObjectId, indirect: bool) -> Result<(), ChoiceError> {
        self.s.phase_out(object, indirect)
    }

    fn change_control(
        &mut self,
        changes: &[(ObjectId, PlayerId)],
        duration: &DurationAST,
        source: Option<ObjectId>,
    ) -> Result<(), ChoiceError> {
        self.s.change_control(changes, duration, source)
    }

    fn goaded_by(&self, object: ObjectId) -> BTreeSet<PlayerId> {
        self.s.goaded_by(object)
    }

    fn goad(&mut self, object: ObjectId, by: PlayerId) -> Result<(), ChoiceError> {
        self.s.goad(object, by)
    }

    fn can_meld(&self, first: ObjectId, second: ObjectId) -> bool {
        self.s.can_meld(first, second)
    }

    fn meld(&mut self, first: ObjectId, second: ObjectId) -> Result<ObjectId, ChoiceError> {
        self.s.meld(first, second)
    }

    fn merge(
        &mut self,
        spell: ObjectId,
        onto: ObjectId,
        on_top: bool,
    ) -> Result<ObjectId, ChoiceError> {
        self.s.merge(spell, onto, on_top)
    }

    fn note_keyword_action(&mut self, action: KeywordAction) -> Result<(), ChoiceError> {
        self.s.note_keyword_action(action)
    }

    fn generic_mana_in(&self, cost: &[CostAST]) -> u32 {
        self.s.generic_mana_in(cost)
    }

    fn pay_cost_reduced(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        generic_tapped: u32,
    ) -> Result<bool, Interrupt> {
        self.s
            .pay_cost_reduced(choices, payer, cost, generic_tapped)
    }

    fn cast_free(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        card: ObjectId,
        max_mana_value: i64,
    ) -> Result<bool, Interrupt> {
        self.s.cast_free(choices, player, card, max_mana_value)
    }
}

/// The integer of a typed power or toughness, evaluated now through the interpreter.
fn pt_value(h: &CHost, ctx: &EvalContext, v: Option<&PtValue>) -> Result<i64, ChoiceError> {
    match v {
        None => Ok(0),
        Some(PtValue::Int(n)) => Ok(*n),
        Some(PtValue::Expr(e)) => eval_value(h, ctx, e)
            .map_err(|e| ChoiceError::Procedure(format!("test host value: {e:?}"))),
    }
}

impl ContinuousHost for CHost {
    fn register_layer_group(
        &mut self,
        parts: Vec<(EffectId, ContinuousEffect)>,
        window: Option<ForAsLongAsWindow>,
    ) -> Result<bool, ChoiceError> {
        let env = self.env();
        let result = match window {
            None => self
                .layers
                .register_group(&env, parts.clone())
                .map(|()| true),
            Some(w) => self
                .layers
                .register_group_for_as_long_as(&env, w, parts.clone()),
        };
        // The host reports a registry refusal with the phrase the brief pins for it, whether
        // or not the unit wraps it again (docs/DECISIONS.md "#63 FP-061 tester - ...").
        let result = result.map_err(|e| format!("registering a continuous effect: {e}"));
        self.rec(CCall::LayerGroup {
            parts,
            window,
            result: result.clone(),
        });
        result.map_err(ChoiceError::Procedure)
    }

    fn register_player_effect(
        &mut self,
        id: EffectId,
        effect: PlayerPassEffect,
    ) -> Result<(), ChoiceError> {
        self.rec(CCall::PlayerEffect(id, effect.clone()));
        // The real post-layer registry refuses a resolved player effect that keeps its
        // selector (`lockAffectedSet: false`); the brief pins that the unit passes such a part
        // as `PlayerAffected::Selector`, so the spec host records the refusal and goes on
        // (docs/DECISIONS.md "#63 FP-061 tester - Unlocked PLAYER parts and the real
        // post-layer registry").
        if let Err(e) = self.post.register_player(id, effect) {
            self.post_refusals.push((id, e.to_string()));
        }
        Ok(())
    }

    fn register_rule_effect(
        &mut self,
        id: EffectId,
        effect: RuleEffect,
    ) -> Result<(), ChoiceError> {
        self.rec(CCall::RuleEffect(id, effect.clone()));
        self.post
            .register_rule(id, effect)
            .map_err(|e| ChoiceError::Procedure(format!("test host rule effect: {e}")))
    }

    /// `MODIFY_PT` -> `ModifyPt` (values evaluated now), `SET_PT` -> `SetPt`, `ADD_SUBTYPE`
    /// (param `subtype`) -> `AddTypes`, `GAIN_CONTROL` -> `SetController(ctx.controller)`;
    /// anything else is refused.
    fn compile_modification(
        &self,
        layer: Layer,
        modification: &Modification,
        ctx: &EvalContext,
    ) -> Result<LayerModification, ChoiceError> {
        self.rec(CCall::Compile(layer, modification.clone()));
        match modification.op.as_str() {
            "MODIFY_PT" => Ok(LayerModification::ModifyPt {
                power: pt_value(self, ctx, modification.power.as_ref())?,
                toughness: pt_value(self, ctx, modification.toughness.as_ref())?,
            }),
            "SET_PT" => Ok(LayerModification::SetPt {
                power: Some(pt_value(self, ctx, modification.power.as_ref())?),
                toughness: Some(pt_value(self, ctx, modification.toughness.as_ref())?),
            }),
            "ADD_SUBTYPE" => {
                let sub = match modification.params.get("subtype") {
                    Some(Value::String(s)) => s.clone(),
                    _ => "TestKind".to_owned(),
                };
                Ok(LayerModification::AddTypes {
                    supertypes: BTreeSet::new(),
                    card_types: BTreeSet::new(),
                    subtypes: [sub].into_iter().collect(),
                })
            }
            "GAIN_CONTROL" => Ok(LayerModification::SetController(ctx.controller)),
            other => Err(ChoiceError::Procedure(format!(
                "test host cannot compile {other}"
            ))),
        }
    }

    fn rule_effect_players(
        &self,
        _ctx: &EvalContext,
        modification: &RuleModification,
    ) -> Result<PlayerAffected, ChoiceError> {
        self.rec(CCall::RulePlayers(modification.clone()));
        Ok(self.rule_players.clone())
    }

    fn new_timestamp(&mut self) -> Timestamp {
        self.next_ts += 1;
        let t = Timestamp::new(self.next_ts);
        self.rec(CCall::NewTimestamp(t));
        t
    }

    fn register_delayed_trigger(
        &mut self,
        source: ObjectId,
        controller: PlayerId,
        ability: TriggeredAbilityAST,
        captured: BTreeMap<String, EventField>,
        one_shot: bool,
    ) -> Result<DelayedTriggerId, ChoiceError> {
        self.rec(CCall::Delayed {
            source,
            controller,
            ability: ability.clone(),
            captured: captured.clone(),
            one_shot,
        });
        Ok(self
            .delayed
            .register(source, controller, ability, captured, one_shot))
    }

    /// The number of batches emitted so far.
    fn event_mark(&self) -> u64 {
        let m = self.s.h.emitted.len() as u64;
        self.rec(CCall::EventMark(m));
        m
    }

    fn action_occurrences_since(&self, mark: u64, instructions: &[Instruction]) -> u32 {
        let n = match self.occurrences {
            Some(n) => n,
            None => {
                let from = usize::try_from(mark).unwrap_or(usize::MAX);
                let events: usize = self
                    .s
                    .h
                    .emitted
                    .iter()
                    .skip(from)
                    .map(|b| b.events().len())
                    .sum();
                u32::try_from(events).unwrap_or(u32::MAX)
            }
        };
        self.rec(CCall::Occurrences(mark, instructions.to_vec(), n));
        n
    }

    fn queue_triggers(&mut self, triggers: Vec<PendingTrigger>) -> Result<(), ChoiceError> {
        self.rec(CCall::Queue(triggers.clone()));
        self.queued.extend(triggers);
        Ok(())
    }
}

/// Whether `r` is the pinned "wrong instruction family" refusal of `instruction`.
fn refused_family(r: &Result<(), Interrupt>, instruction: &Instruction) -> bool {
    match r {
        Err(Interrupt::Error(ChoiceError::Procedure(m))) => m.starts_with(&format!(
            "wrong instruction family: {} is not a",
            instruction.name()
        )),
        _ => false,
    }
}

impl FlowHost for CHost {
    /// Records the call, then offers the instruction to the real entry points in the order
    /// zone, damage, counter, token, state, continuous, flow; an entry point that refuses the
    /// instruction as another family's hands it to the next one.
    fn execute_nested(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        instruction: &Instruction,
    ) -> Result<(), Interrupt> {
        self.rec(CCall::Nested(instruction.clone(), ctx.bindings.clone()));
        let r = execute_zone_instruction(self, choices, ctx, instruction);
        if !refused_family(&r, instruction) {
            return r;
        }
        let r = execute_damage_instruction(self, choices, ctx, instruction);
        if !refused_family(&r, instruction) {
            return r;
        }
        let r = execute_counter_instruction(self, choices, ctx, instruction);
        if !refused_family(&r, instruction) {
            return r;
        }
        let r = execute_token_instruction(self, choices, ctx, instruction);
        if !refused_family(&r, instruction) {
            return r;
        }
        let r = execute_state_instruction(self, choices, ctx, instruction);
        if !refused_family(&r, instruction) {
            return r;
        }
        let r = execute_continuous_instruction(self, choices, ctx, instruction);
        if !refused_family(&r, instruction) {
            return r;
        }
        execute_flow_instruction(self, choices, ctx, instruction)
    }

    fn remember(
        &mut self,
        source: Option<ObjectId>,
        key: &str,
        into: MemoryStore,
        value: Remembered,
    ) -> Result<(), ChoiceError> {
        self.rec(CCall::Remember(source, key.to_owned(), into, value.clone()));
        self.memory.push((source, key.to_owned(), into, value));
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// running instructions
// ---------------------------------------------------------------------------------------------

/// Which entry point runs the instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// `execute_continuous_instruction`.
    Continuous,
    /// `execute_flow_instruction`.
    Flow,
}

/// The session procedure running `instr` with `ctx` through `entry`.
pub fn c_procedure(
    entry: Entry,
    ctx: EvalContext,
    instr: Instruction,
) -> impl Fn(&mut CHost, &mut ChoiceContext<'_>) -> Result<Out, Interrupt> + Clone {
    move |h: &mut CHost, c: &mut ChoiceContext<'_>| {
        let r = match entry {
            Entry::Continuous => execute_continuous_instruction(h, c, &ctx, &instr),
            Entry::Flow => execute_flow_instruction(h, c, &ctx, &instr),
        };
        match r {
            Ok(()) => Ok(Ok(())),
            Err(Interrupt::Pending(p)) => Err(Interrupt::Pending(p)),
            Err(Interrupt::Error(e)) => Ok(Err(e)),
        }
    }
}

/// The result of one run driven to completion.
pub struct CRun {
    pub before: CHost,
    pub after: CHost,
    pub requests: Vec<PendingChoiceRequest>,
    pub answers: Vec<ChoiceResponse>,
    pub out: Out,
    pub hash: Digest,
}

impl CRun {
    /// Panics unless the run succeeded.
    pub fn ok(self) -> CRun {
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

    /// The recorded calls of this run only.
    pub fn calls(&self) -> Vec<CCall> {
        let skip = self.before.log.borrow().len();
        self.after.log.borrow()[skip..].to_vec()
    }

    /// The recorded calls of this run other than counted reads and `next_effect_id`.
    pub fn seam_calls(&self) -> Vec<CCall> {
        self.calls()
            .into_iter()
            .filter(|c| !matches!(c, CCall::StatRead(_) | CCall::NextEffectId(_)))
            .collect()
    }

    /// The effect ids `next_effect_id` returned during this run, in order.
    pub fn issued_ids(&self) -> Vec<EffectId> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                CCall::NextEffectId(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    /// The timestamps `new_timestamp` returned during this run, in order.
    pub fn timestamps(&self) -> Vec<Timestamp> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                CCall::NewTimestamp(t) => Some(t),
                _ => None,
            })
            .collect()
    }

    /// The `expire_effect` calls of this run, in order.
    pub fn expiries(&self) -> Vec<(EffectId, DurationAST)> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                CCall::Expire(id, d) => Some((id, d)),
                _ => None,
            })
            .collect()
    }

    /// The `register_layer_group` calls of this run, in order.
    pub fn groups(&self) -> Vec<GroupCall> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                CCall::LayerGroup {
                    parts,
                    window,
                    result,
                } => Some((parts, window, result)),
                _ => None,
            })
            .collect()
    }

    /// The `register_player_effect` calls of this run, in order.
    pub fn player_effects(&self) -> Vec<(EffectId, PlayerPassEffect)> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                CCall::PlayerEffect(id, e) => Some((id, e)),
                _ => None,
            })
            .collect()
    }

    /// The `register_rule_effect` calls of this run, in order.
    pub fn rule_effects(&self) -> Vec<(EffectId, RuleEffect)> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                CCall::RuleEffect(id, e) => Some((id, e)),
                _ => None,
            })
            .collect()
    }

    /// The `compile_modification` calls of this run, in order.
    pub fn compiles(&self) -> Vec<(Layer, Modification)> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                CCall::Compile(l, m) => Some((l, m)),
                _ => None,
            })
            .collect()
    }

    /// The `execute_nested` calls of this run, in order (instruction, bindings).
    pub fn nested(&self) -> Vec<(Instruction, BTreeMap<String, Vec<Referent>>)> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                CCall::Nested(i, b) => Some((i, b)),
                _ => None,
            })
            .collect()
    }

    /// The `remember` calls of this run, in order.
    pub fn remembered(&self) -> Vec<(Option<ObjectId>, String, MemoryStore, Remembered)> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                CCall::Remember(s, k, m, v) => Some((s, k, m, v)),
                _ => None,
            })
            .collect()
    }

    /// The counted `player_stat` reads of this run.
    pub fn stat_reads(&self) -> usize {
        self.calls()
            .iter()
            .filter(|c| matches!(c, CCall::StatRead(_)))
            .count()
    }

    /// The registration calls of this run (layer groups, player and rule effects) in order,
    /// each as a short tag with its ids: `("G", ids)`, `("P", [id])`, `("R", [id])`.
    pub fn registration_order(&self) -> Vec<(&'static str, Vec<EffectId>)> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                CCall::LayerGroup { parts, .. } => {
                    Some(("G", parts.iter().map(|(id, _)| *id).collect()))
                }
                CCall::PlayerEffect(id, _) => Some(("P", vec![id])),
                CCall::RuleEffect(id, _) => Some(("R", vec![id])),
                _ => None,
            })
            .collect()
    }

    /// The batches' events emitted by this run, per batch.
    pub fn batches(&self) -> Vec<Vec<GameEvent>> {
        self.after.s.h.emitted[self.before.s.h.emitted.len()..]
            .iter()
            .map(|b| b.events().iter().map(|i| i.event().clone()).collect())
            .collect()
    }

    /// Every event emitted by this run, flattened.
    pub fn events(&self) -> Vec<GameEvent> {
        self.batches().into_iter().flatten().collect()
    }

    /// Every `LifeChange` of this run as `(player, delta)`, in order.
    pub fn life_changes(&self) -> Vec<(PlayerId, i64)> {
        self.events()
            .into_iter()
            .filter_map(|e| match e {
                GameEvent::LifeChange { player, delta } => Some((player, delta)),
                _ => None,
            })
            .collect()
    }

    /// The `random_below` calls of this run.
    pub fn random_calls(&self) -> Vec<u64> {
        self.after.s.h.random_calls[self.before.s.h.random_calls.len()..].to_vec()
    }

    /// Nothing emitted, no seam call made (counted reads and issued ids aside), game state
    /// unchanged.
    pub fn assert_nothing_done(&self) {
        assert!(
            self.batches().is_empty(),
            "no batch expected, got {:?}",
            self.batches()
        );
        assert!(
            self.seam_calls().is_empty(),
            "no seam call expected, got {:?}",
            self.seam_calls()
        );
        assert!(
            self.after.s.h.world_bytes() == self.before.s.h.world_bytes(),
            "the game state changed"
        );
    }
}

/// Drives `instr` on `base` through `entry` to completion, answering the `i`-th request with
/// `answer(i, req)`.
pub fn cdrive(
    base: CHost,
    entry: Entry,
    ctx: &EvalContext,
    instr: &Instruction,
    mut answer: impl FnMut(usize, &PendingChoiceRequest) -> ChoiceResponse,
) -> CRun {
    let before = base.clone();
    let mut session =
        match ChoiceSession::start(base, c_procedure(entry, ctx.clone(), instr.clone())) {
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
        Status::Done { state, output } => CRun {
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
pub fn crun(base: CHost, entry: Entry, ctx: &EvalContext, instr: &Instruction) -> CRun {
    cdrive(base, entry, ctx, instr, |i, req| {
        panic!("unexpected request #{i}: {req:?}")
    })
}

/// Runs `instr`, answering the requests with `answers` in order (exactly that many).
pub fn crun_with(
    base: CHost,
    entry: Entry,
    ctx: &EvalContext,
    instr: &Instruction,
    answers: &[ChoiceResponse],
) -> CRun {
    let r = cdrive(base, entry, ctx, instr, |i, req| match answers.get(i) {
        Some(a) => a.clone(),
        None => panic!("unexpected request #{i}: {req:?}"),
    });
    assert_eq!(r.requests.len(), answers.len(), "number of requests");
    r
}

/// Runs `instr`, answering every request with its `default_on_timeout`.
pub fn crun_defaults(base: CHost, entry: Entry, ctx: &EvalContext, instr: &Instruction) -> CRun {
    cdrive(base, entry, ctx, instr, |_, req| {
        req.default_on_timeout.clone()
    })
}

/// REQ-DSL-011 / REQ-CORE-006: the first question leaves the base state untouched; answering
/// `answers` one by one and `ChoiceSession::replay` with the same answers end with the same
/// state hash, the same events and the same recorded calls. Returns the stepwise run.
pub fn creplay_check(
    base: CHost,
    entry: Entry,
    ctx: &EvalContext,
    instr: &Instruction,
    answers: &[ChoiceResponse],
) -> CRun {
    let base_hash = base.hash();
    let proc_ = c_procedure(entry, ctx.clone(), instr.clone());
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
    let stepwise = crun_with(base.clone(), entry, ctx, instr, answers);
    let replayed = ChoiceSession::replay(base, proc_, answers).expect("replay succeeds");
    assert!(replayed.pending().is_none(), "replay finished");
    assert_eq!(
        replayed.state_hash(),
        stepwise.hash,
        "resumed-from-answers equals from-scratch"
    );
    match replayed.status() {
        Status::Done { state, output } => {
            assert_eq!(output, &stepwise.out, "identical output");
            let replay_events: Vec<Vec<GameEvent>> = state.s.h.emitted
                [stepwise.before.s.h.emitted.len()..]
                .iter()
                .map(|b| b.events().iter().map(|i| i.event().clone()).collect())
                .collect();
            assert_eq!(replay_events, stepwise.batches(), "identical events");
            let skip = stepwise.before.log.borrow().len();
            assert_eq!(
                state.log.borrow()[skip..],
                stepwise.calls()[..],
                "identical recorded calls"
            );
        }
        Status::Pending(_) => unreachable!(),
    }
    stepwise
}

// ---------------------------------------------------------------------------------------------
// builders
// ---------------------------------------------------------------------------------------------

/// A context for `controller` with source `source`.
pub fn sctx(controller: PlayerId, source: ObjectId) -> EvalContext {
    let mut c = ctx(controller);
    c.source = Some(source);
    c
}

/// `GAIN_LIFE{CONTROLLER, n}`: a nested marker instruction (damage family) whose `LifeChange`
/// event records that it ran.
pub fn gain(n: i64) -> Instruction {
    Instruction::GainLife {
        player: you(),
        amount: lit(n),
    }
}

/// `GAIN_LIFE{player, n}`.
pub fn gain_for(player: PlayerSelectorAST, n: i64) -> Instruction {
    Instruction::GainLife {
        player,
        amount: lit(n),
    }
}

/// `NATIVE_EFFECT` of an unregistered synthetic id: no family runs it.
pub fn native() -> Instruction {
    Instruction::NativeEffect(fineprint_dsl::effect::NativeEffectAST::new(
        "test.unknown_native",
        1,
    ))
}

/// `DRAW{CONTROLLER, 1}` (a zone instruction).
pub fn draw1() -> Instruction {
    Instruction::Draw {
        player: you(),
        count: lit(1),
    }
}

/// The controller's life total as a value (`PLAYER_ATTR{CONTROLLER, LIFE}`; a counted read).
pub fn my_life() -> ValueExpressionAST {
    ValueExpressionAST::PlayerAttr {
        reference: ReferenceAST::Controller,
        attr: PlayerAttr::Life,
    }
}

/// `COMPARE{cmp, lhs, rhs}`.
pub fn compare(cmp: Cmp, lhs: ValueExpressionAST, rhs: ValueExpressionAST) -> PredicateAST {
    PredicateAST::Compare {
        cmp,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

/// A predicate that is always true (`1 == 1`).
pub fn truth() -> PredicateAST {
    compare(Cmp::Eq, lit(1), lit(1))
}

/// A predicate that is always false (`1 == 0`).
pub fn falsity() -> PredicateAST {
    compare(Cmp::Eq, lit(1), lit(0))
}

/// `{"players":"ALL_PLAYERS"}` as a player selector.
pub fn all_players() -> PlayerSelectorAST {
    PlayerSelectorAST::Players(PlayerGroup::AllPlayers)
}

/// A CHAR effect.
pub fn char_fx(layer: Layer, affected: DAffected, modification: Modification) -> StaticEffect {
    StaticEffect::Char(CharacteristicEffect {
        layer,
        affected,
        modification,
        is_cda: None,
    })
}

/// `MODIFY_PT{power, toughness}` (integers).
pub fn modify_pt(p: i64, t: i64) -> Modification {
    let mut m = Modification::new("MODIFY_PT");
    m.power = Some(PtValue::Int(p));
    m.toughness = Some(PtValue::Int(t));
    m
}

/// `ADD_SUBTYPE{subtype}` (opaque here; the test host compiles it in layer 4).
pub fn add_subtype(s: &str) -> Modification {
    let mut m = Modification::new("ADD_SUBTYPE");
    m.params.insert("subtype".to_owned(), json!(s));
    m
}

/// A PLAYER effect on `affected` with an opaque op.
pub fn player_fx(affected: PlayerSelectorAST) -> StaticEffect {
    StaticEffect::Player(PlayerEffect {
        affected,
        modification: Modification::new("TEST_PLAYER_OP"),
    })
}

/// A RULE effect (`COST_INCREASE`, no params).
pub fn rule_fx() -> StaticEffect {
    StaticEffect::Rule(RuleModification::new(RuleKind::CostIncrease))
}

/// `CREATE_CONTINUOUS_EFFECT{effects, duration, lockAffectedSet?}`.
pub fn cce(effects: Vec<StaticEffect>, duration: DurationAST, lock: Option<bool>) -> Instruction {
    Instruction::CreateContinuousEffect {
        effects,
        duration,
        lock_affected_set: lock,
    }
}

/// The modes of the test layer selector `TARGET{slot}` (an opaque selector for the layer
/// table).
pub fn lsel(slot: u32) -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::Target { slot })
}

/// Every one of the nine DurationAST kinds, for `whose`/`player` naming CONTROLLER.
pub fn all_durations() -> Vec<DurationAST> {
    vec![
        DurationAST::UntilEndOfTurn,
        DurationAST::UntilYourNextTurn,
        DurationAST::UntilEndOfCombat,
        DurationAST::Until {
            step: StepId::End,
            whose: you(),
        },
        DurationAST::ForAsLongAs { predicate: truth() },
        DurationAST::WhileSourceOnBattlefield,
        DurationAST::WhileControlledBy { player: you() },
        DurationAST::Permanent,
        DurationAST::Perpetual,
    ]
}
