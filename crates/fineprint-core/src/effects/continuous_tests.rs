// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the continuous-effect family of effect instructions (REQ-DSL-010,
// REQ-LAYER-003, REQ-EVENT-001, REQ-EVENT-002, REQ-CORE-006): CREATE_CONTINUOUS_EFFECT,
// CREATE_DELAYED_TRIGGER, REFLEXIVE_TRIGGER and the duration table (`expiry_hook`,
// `hook_expires`). The test host `CHost` wraps the counter tests' `THost` (real GameState,
// Zones, Permanents, EventState, LkiStore, Knowledge and ReplacementRegistry; `emit` runs the
// real `replacement::process_batch`) and implements `StateHost`, `ContinuousHost` and (in
// flow_tests.rs) `FlowHost` with recording stubs. Synthetic cards only (`test.*` names).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::encode::encode_to_vec;
use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{CardId, EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::ability::{
    Affected as DslAffected, CharacteristicEffect, CostAST, EventKind, EventMatcher, Layer,
    Modification, PlayerEffect, RuleKind, RuleModification, StaticEffect, StepId, Trigger,
    TriggeredAbilityAST,
};
use fineprint_dsl::effect::{DurationAST, Instruction, MemoryStore, TapAction};
use fineprint_dsl::expr::{
    Cmp, ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST, Zone,
};
use fineprint_dsl::text::RewritableCategory;
use fineprint_dsl::vocab::RulesVocabulary;

use super::counters_tests::THost;
use super::zones_tests::{
    Host, all_players, controller, ctx_with, err_text, limit_text, lit, objs, p,
};
use super::*;
use crate::choice::{ChoiceContext, ChoiceError, ChoiceResponse, ChoiceSession, Interrupt, Status};
use crate::events::{EventBatch, GameEvent, History, ZoneChangeCause};
use crate::interp::{EvalContext, InterpEnv, ObjectView, PlayerStat, Referent};
use crate::knowledge::Knowledge;
use crate::layers::{
    Affected, ContinuousEffect, CopyException, EffectOrigin, ForAsLongAsWindow, LayerModification,
    PlayerAffected, PlayerPassEffect, RuleEffect,
};
use crate::memory::Memory;
use crate::replacement::{BusReport, ReplacementRegistry};
use crate::triggers::{
    DelayedTriggerId, DelayedTriggers, EventField, PendingTrigger, TriggerOrigin,
};
use crate::txn::Transactional;
use crate::zones::{MoveRequest, ZoneKind, Zones};

// ---------------------------------------------------------------------------------------------
// The continuous- and flow-capable test host
// ---------------------------------------------------------------------------------------------

/// One recorded `register_delayed_trigger` call.
pub(super) type DelayedCall = (
    ObjectId,
    PlayerId,
    TriggeredAbilityAST,
    BTreeMap<String, EventField>,
    bool,
);

/// One recorded `remember` call.
pub(super) type RememberCall = (Option<ObjectId>, String, MemoryStore, Remembered);

/// One recorded layer group: its parts and window.
pub(super) type GroupCall = (Vec<(EffectId, ContinuousEffect)>, Option<ForAsLongAsWindow>);

/// The counter tests' host plus recording `StateHost`, `ContinuousHost` and `FlowHost` stubs.
#[derive(Clone, Debug)]
pub(super) struct CHost {
    pub(super) t: THost,
    /// Every seam call, in order (`group`, `player <id>`, `rule <id>`, `expire <id>`, ...).
    pub(super) log: Vec<String>,
    /// Every `register_layer_group` call.
    pub(super) groups: Vec<GroupCall>,
    /// Registered player effects.
    pub(super) players: Vec<(EffectId, PlayerPassEffect)>,
    /// Registered rule effects.
    pub(super) rules: Vec<(EffectId, RuleEffect)>,
    /// `compile_modification` fails.
    pub(super) fail_compile: bool,
    /// `register_layer_group` fails.
    pub(super) fail_group: bool,
    /// `register_layer_group` answers Ok(false) even without a window.
    pub(super) group_refuses: bool,
    /// What `rule_effect_players` returns.
    pub(super) rule_players: PlayerAffected,
    /// The last timestamp handed out.
    pub(super) next_ts: u64,
    /// Every `register_delayed_trigger` call.
    pub(super) delayed: Vec<DelayedCall>,
    /// Every queued trigger batch.
    pub(super) queued: Vec<Vec<PendingTrigger>>,
    /// The occurrences `action_occurrences_since` reports (`None`: count submitted batches).
    pub(super) occurrences: Option<u32>,
    /// Every `execute_nested` call: the op and the context's bindings.
    pub(super) nested: Vec<(String, BTreeMap<String, Vec<Referent>>)>,
    /// Every `remember` call.
    pub(super) remembered: Vec<RememberCall>,
}

impl CHost {
    /// Two players, player 1 active.
    pub(super) fn new() -> CHost {
        CHost::wrap(THost::new())
    }

    /// `n` players, player `active` active.
    pub(super) fn with_players(n: usize, active: u64) -> CHost {
        let mut t = THost::new();
        t.h = Host::with(n, active, 7);
        CHost::wrap(t)
    }

    fn wrap(t: THost) -> CHost {
        CHost {
            t,
            log: Vec::new(),
            groups: Vec::new(),
            players: Vec::new(),
            rules: Vec::new(),
            fail_compile: false,
            fail_group: false,
            group_refuses: false,
            rule_players: PlayerAffected::Selector(all_players()),
            next_ts: 500,
            delayed: Vec::new(),
            queued: Vec::new(),
            occurrences: None,
            nested: Vec::new(),
            remembered: Vec::new(),
        }
    }

    /// A synthetic 2/2 creature on the battlefield.
    pub(super) fn creature(&mut self, controller: u64) -> ObjectId {
        self.t.creature(controller)
    }

    /// Moves `id` to its owner's graveyard directly (setup).
    pub(super) fn kill(&mut self, id: ObjectId) {
        self.t.setup(GameEvent::ZoneChange {
            object: id,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause: ZoneChangeCause::Other,
        });
    }

    /// Player `n`'s life total.
    pub(super) fn life(&self, n: u64) -> i64 {
        self.t.h.life(n)
    }

    /// The registered ids (groups that did something, players, rules), ascending.
    fn registered(&self) -> Vec<EffectId> {
        let mut v: Vec<EffectId> = self
            .groups
            .iter()
            .filter(|(_, w)| w.is_none_or(ForAsLongAsWindow::effect_does_something))
            .flat_map(|(parts, _)| parts.iter().map(|(id, _)| *id))
            .chain(self.players.iter().map(|(id, _)| *id))
            .chain(self.rules.iter().map(|(id, _)| *id))
            .collect();
        v.sort_unstable();
        v
    }

    /// The `expire_effect` calls, in call order.
    fn expiries(&self) -> Vec<(EffectId, DurationAST)> {
        self.t.h.expiries.clone()
    }
}

impl Transactional for CHost {
    fn state_hash(&self) -> Digest {
        let mut bytes = encode_to_vec(&self.t.state_hash());
        bytes.extend(
            format!(
                "{:?}",
                (
                    &self.log,
                    &self.groups,
                    &self.players,
                    &self.rules,
                    &self.delayed,
                    &self.queued,
                    &self.nested,
                    &self.remembered,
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

impl InterpEnv for CHost {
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
        self.t.object(id)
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
        self.t.attached_to(object)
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

impl EffectHost for CHost {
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
        self.log.push(format!("expire {}", effect.get()));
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

impl TokenHost for CHost {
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

/// Inert `StateHost` stubs: this unit reaches them only through nested instructions.
impl StateHost for CHost {
    fn is_phased_out(&self, _object: ObjectId) -> bool {
        false
    }
    fn double_faced(&self, _object: ObjectId) -> Option<DoubleFaced> {
        None
    }
    fn flip_blocked_by_once_rule(&self, _object: ObjectId, _ctx: &EvalContext) -> bool {
        false
    }
    fn flip_face(&mut self, _object: ObjectId, _convert: bool) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn cannot_turn_face_down(&self, _object: ObjectId) -> bool {
        false
    }
    fn face_down_is_instant_or_sorcery(&self, _object: ObjectId) -> bool {
        false
    }
    fn set_face_down_profile(
        &mut self,
        _object: ObjectId,
        _profile: &str,
    ) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn attachments_of(&self, _host: ObjectId) -> Vec<ObjectId> {
        Vec::new()
    }
    fn can_attach(&self, _attachment: ObjectId, _target: ObjectId) -> bool {
        false
    }
    fn phase_out(&mut self, _object: ObjectId, _indirect: bool) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn change_control(
        &mut self,
        _changes: &[(ObjectId, PlayerId)],
        _duration: &DurationAST,
        _source: Option<ObjectId>,
    ) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn goaded_by(&self, _object: ObjectId) -> BTreeSet<PlayerId> {
        BTreeSet::new()
    }
    fn goad(&mut self, _object: ObjectId, _by: PlayerId) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn can_meld(&self, _first: ObjectId, _second: ObjectId) -> bool {
        false
    }
    fn meld(&mut self, first: ObjectId, _second: ObjectId) -> Result<ObjectId, ChoiceError> {
        Ok(first)
    }
    fn merge(
        &mut self,
        _spell: ObjectId,
        onto: ObjectId,
        _on_top: bool,
    ) -> Result<ObjectId, ChoiceError> {
        Ok(onto)
    }
    fn note_keyword_action(&mut self, _action: KeywordAction) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn generic_mana_in(&self, _cost: &[CostAST]) -> u32 {
        0
    }
    fn pay_cost_reduced(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _payer: PlayerId,
        _cost: &[CostAST],
        _generic_tapped: u32,
    ) -> Result<bool, Interrupt> {
        Ok(false)
    }
    fn cast_free(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _player: PlayerId,
        _card: ObjectId,
        _max_mana_value: i64,
    ) -> Result<bool, Interrupt> {
        Ok(false)
    }
}

impl ContinuousHost for CHost {
    fn register_layer_group(
        &mut self,
        parts: Vec<(EffectId, ContinuousEffect)>,
        window: Option<ForAsLongAsWindow>,
    ) -> Result<bool, ChoiceError> {
        self.log.push("group".to_owned());
        if self.fail_group {
            return Err(ChoiceError::Procedure("test.group failure".to_owned()));
        }
        let does =
            !self.group_refuses && window.is_none_or(ForAsLongAsWindow::effect_does_something);
        self.groups.push((parts, window));
        Ok(does)
    }
    fn register_player_effect(
        &mut self,
        id: EffectId,
        effect: PlayerPassEffect,
    ) -> Result<(), ChoiceError> {
        self.log.push(format!("player {}", id.get()));
        self.players.push((id, effect));
        Ok(())
    }
    fn register_rule_effect(
        &mut self,
        id: EffectId,
        effect: RuleEffect,
    ) -> Result<(), ChoiceError> {
        self.log.push(format!("rule {}", id.get()));
        self.rules.push((id, effect));
        Ok(())
    }
    fn compile_modification(
        &self,
        _layer: Layer,
        modification: &Modification,
        ctx: &EvalContext,
    ) -> Result<LayerModification, ChoiceError> {
        if self.fail_compile {
            return Err(ChoiceError::Procedure("test.compile failure".to_owned()));
        }
        // The stub reads X now, once (CR 611.2d).
        let x = ctx.x.unwrap_or(0);
        Ok(match modification.op.as_str() {
            "MODIFY_PT" => LayerModification::ModifyPt {
                power: x,
                toughness: x,
            },
            _ => LayerModification::RemoveAllAbilities,
        })
    }
    fn rule_effect_players(
        &self,
        _ctx: &EvalContext,
        _modification: &RuleModification,
    ) -> Result<PlayerAffected, ChoiceError> {
        Ok(self.rule_players.clone())
    }
    fn new_timestamp(&mut self) -> Timestamp {
        self.next_ts += 1;
        self.log.push(format!("timestamp {}", self.next_ts));
        Timestamp::new(self.next_ts)
    }
    fn register_delayed_trigger(
        &mut self,
        source: ObjectId,
        controller: PlayerId,
        ability: TriggeredAbilityAST,
        captured: BTreeMap<String, EventField>,
        one_shot: bool,
    ) -> Result<DelayedTriggerId, ChoiceError> {
        self.delayed.push((
            source,
            controller,
            ability.clone(),
            captured.clone(),
            one_shot,
        ));
        let mut store = DelayedTriggers::new();
        Ok(store.register(source, controller, ability, captured, one_shot))
    }
    fn event_mark(&self) -> u64 {
        u64::try_from(self.t.h.submitted.len()).unwrap()
    }
    fn action_occurrences_since(&self, mark: u64, _instructions: &[Instruction]) -> u32 {
        self.occurrences.unwrap_or_else(|| {
            let since = self
                .t
                .h
                .submitted
                .iter()
                .skip(usize::try_from(mark).unwrap())
                .count();
            u32::try_from(since).unwrap()
        })
    }
    fn queue_triggers(&mut self, triggers: Vec<PendingTrigger>) -> Result<(), ChoiceError> {
        self.log.push(format!("queue {}", triggers.len()));
        self.queued.push(triggers);
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Drivers and AST helpers
// ---------------------------------------------------------------------------------------------

/// Runs a continuous instruction once with the auto-default context.
fn cdirect(host: &CHost, ctx: &EvalContext, ins: &Instruction) -> (CHost, Result<(), Interrupt>) {
    let mut h = host.clone();
    let mut ch = ChoiceContext::auto_default();
    let r = execute_continuous_instruction(&mut h, &mut ch, ctx, ins);
    (h, r)
}

/// A context controlled by `controller` with `$objs` bound and the given source.
pub(super) fn sctx(controller: u64, source: Option<ObjectId>, bound: &[ObjectId]) -> EvalContext {
    let mut c = ctx_with(controller, bound, &[]);
    c.source = source;
    c
}

fn char_part(layer: Layer, affected: DslAffected, op: &str, is_cda: Option<bool>) -> StaticEffect {
    StaticEffect::Char(CharacteristicEffect {
        layer,
        affected,
        modification: Modification::new(op),
        is_cda,
    })
}

fn pt_part() -> StaticEffect {
    char_part(Layer::L7c, DslAffected::Selector(objs()), "MODIFY_PT", None)
}

fn player_part(affected: PlayerSelectorAST) -> StaticEffect {
    StaticEffect::Player(PlayerEffect {
        affected,
        modification: Modification::new("TEST_PLAYER_OP"),
    })
}

fn rule_part() -> StaticEffect {
    StaticEffect::Rule(RuleModification::new(RuleKind::ALL[0]))
}

fn cce(effects: Vec<StaticEffect>, duration: DurationAST, lock: Option<bool>) -> Instruction {
    Instruction::CreateContinuousEffect {
        effects,
        duration,
        lock_affected_set: lock,
    }
}

fn e(n: u64) -> EffectId {
    EffectId::new(n)
}

/// A predicate that holds (`1 EQ 1`) or not (`1 NE 1`).
pub(super) fn truth(holds: bool) -> PredicateAST {
    PredicateAST::Compare {
        cmp: if holds { Cmp::Eq } else { Cmp::Ne },
        lhs: Box::new(lit(1)),
        rhs: Box::new(lit(1)),
    }
}

/// A selector that names nobody (no "that player" in the context).
pub(super) fn nobody() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::ThatPlayer)
}

pub(super) fn gain(n: i64) -> Instruction {
    Instruction::GainLife {
        player: controller(),
        amount: lit(n),
    }
}

fn all_durations(pred: PredicateAST) -> Vec<DurationAST> {
    vec![
        DurationAST::UntilEndOfTurn,
        DurationAST::UntilYourNextTurn,
        DurationAST::UntilEndOfCombat,
        DurationAST::Until {
            step: StepId::End,
            whose: controller(),
        },
        DurationAST::ForAsLongAs { predicate: pred },
        DurationAST::WhileSourceOnBattlefield,
        DurationAST::WhileControlledBy {
            player: controller(),
        },
        DurationAST::Permanent,
        DurationAST::Perpetual,
        DurationAST::UntilEndOfYourNextTurn,
    ]
}

fn hook_err(h: &CHost, c: &EvalContext, d: &DurationAST) -> String {
    match expiry_hook(h, c, d) {
        Err(Interrupt::Error(ChoiceError::Procedure(m))) => m,
        other => panic!("expected an error, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// The duration table (REQ-DSL-010; CR 514.2, 500.4, 500.5a, 611.2a, 611.2b)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010: `expiry_hook` maps each duration kind (CR 514.2, 500.4, 500.5a,
/// 611.2a, 611.2b).
#[test]
fn expiry_hook_maps_every_duration_kind() {
    let mut h = CHost::new();
    h.t.h.game.set_turn_number(5);
    let src = h.creature(1);
    let c = sctx(1, Some(src), &[]);
    let hooks: Vec<ExpiryHook> = all_durations(truth(true))
        .iter()
        .map(|d| expiry_hook(&h, &c, d).unwrap())
        .collect();
    assert_eq!(
        hooks,
        vec![
            ExpiryHook::EndOfTurnCleanup,
            ExpiryHook::BeginningOfNextTurnOf {
                player: p(1),
                after_turn: 5
            },
            ExpiryHook::EndOfCombatPhase,
            ExpiryHook::BeginningOfStep {
                step: StepId::End,
                player: p(1)
            },
            ExpiryHook::WhilePredicateHolds(truth(true)),
            ExpiryHook::SourceLeavesBattlefield(src),
            ExpiryHook::PlayerStopsControlling {
                player: p(1),
                object: src
            },
            ExpiryHook::Never,
            ExpiryHook::Never,
            ExpiryHook::CleanupOfNextTurnOf {
                player: p(1),
                after_turn: 5
            },
        ]
    );
}

/// REQ-DSL-010: the pinned errors of `expiry_hook`.
#[test]
fn expiry_hook_errors() {
    let mut h = CHost::new();
    let c = sctx(1, None, &[]);
    assert_eq!(
        hook_err(&h, &c, &DurationAST::WhileSourceOnBattlefield),
        "WHILE_SOURCE_ON_BATTLEFIELD needs a source"
    );
    assert_eq!(
        hook_err(
            &h,
            &c,
            &DurationAST::WhileControlledBy {
                player: controller()
            }
        ),
        "WHILE_CONTROLLED_BY needs a source"
    );
    assert_eq!(
        hook_err(
            &h,
            &c,
            &DurationAST::Until {
                step: StepId::Upkeep,
                whose: nobody()
            }
        ),
        "UNTIL names no player"
    );
    let src = h.creature(1);
    assert_eq!(
        hook_err(
            &h,
            &sctx(1, Some(src), &[]),
            &DurationAST::WhileControlledBy { player: nobody() }
        ),
        "WHILE_CONTROLLED_BY names no player"
    );
}

/// REQ-DSL-010: `UNTIL{step, whose}` names the first player of the selector (an opponent
/// here; CR 500.4).
#[test]
fn expiry_hook_until_uses_the_named_player() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let hook = expiry_hook(
        &h,
        &c,
        &DurationAST::Until {
            step: StepId::Upkeep,
            whose: PlayerSelectorAST::Ref(ReferenceAST::EachOpponent),
        },
    )
    .unwrap();
    assert_eq!(
        hook,
        ExpiryHook::BeginningOfStep {
            step: StepId::Upkeep,
            player: p(2)
        }
    );
}

/// Every event kind the table distinguishes, for `players` and `objects`.
fn all_events(players: &[PlayerId], objects: &[ObjectId]) -> Vec<TurnEvent> {
    let mut v = vec![TurnEvent::CleanupStep, TurnEvent::CombatPhaseEnds];
    for step in StepId::ALL.iter().copied() {
        for pl in players {
            v.push(TurnEvent::StepBegins {
                step,
                active_player: *pl,
            });
        }
    }
    for pl in players {
        for turn in 0..8 {
            v.push(TurnEvent::TurnBegins { player: *pl, turn });
        }
    }
    for o in objects {
        v.push(TurnEvent::LeftBattlefield(*o));
        v.push(TurnEvent::ControlChanged {
            object: *o,
            new_controller: None,
        });
        for pl in players {
            v.push(TurnEvent::ControlChanged {
                object: *o,
                new_controller: Some(*pl),
            });
        }
    }
    v
}

/// Every hook over the same small domain.
fn all_hooks(players: &[PlayerId], objects: &[ObjectId]) -> Vec<ExpiryHook> {
    let mut hooks = vec![
        ExpiryHook::EndOfTurnCleanup,
        ExpiryHook::EndOfCombatPhase,
        ExpiryHook::WhilePredicateHolds(truth(true)),
        ExpiryHook::Never,
    ];
    for step in StepId::ALL.iter().copied() {
        for pl in players {
            hooks.push(ExpiryHook::BeginningOfStep { step, player: *pl });
        }
    }
    for pl in players {
        for n in 0..6 {
            hooks.push(ExpiryHook::BeginningOfNextTurnOf {
                player: *pl,
                after_turn: n,
            });
        }
    }
    for o in objects {
        hooks.push(ExpiryHook::SourceLeavesBattlefield(*o));
        for pl in players {
            hooks.push(ExpiryHook::PlayerStopsControlling {
                player: *pl,
                object: *o,
            });
        }
    }
    hooks
}

/// REQ-DSL-010: the expiry table, exhaustively over a small domain (property: each hook ends
/// at exactly the events the brief lists, and the answer is pure; CR 514.2, 500.4, 500.5a,
/// 611.2b).
#[test]
fn hook_expires_table_is_exact() {
    let players = [p(1), p(2), p(3)];
    let objects = [ObjectId::new(10), ObjectId::new(11)];
    let events = all_events(&players, &objects);
    for hook in &all_hooks(&players, &objects) {
        for ev in &events {
            let expected = match (hook, ev) {
                (ExpiryHook::EndOfTurnCleanup, TurnEvent::CleanupStep)
                | (ExpiryHook::EndOfCombatPhase, TurnEvent::CombatPhaseEnds) => true,
                (
                    ExpiryHook::BeginningOfStep { step, player },
                    TurnEvent::StepBegins {
                        step: s,
                        active_player,
                    },
                ) => step == s && player == active_player,
                (
                    ExpiryHook::BeginningOfNextTurnOf { player, after_turn },
                    TurnEvent::TurnBegins { player: q, turn },
                ) => player == q && turn > after_turn,
                (ExpiryHook::SourceLeavesBattlefield(o), TurnEvent::LeftBattlefield(l)) => o == l,
                (
                    ExpiryHook::PlayerStopsControlling { player, object },
                    TurnEvent::ControlChanged {
                        object: x,
                        new_controller,
                    },
                ) => object == x && *new_controller != Some(*player),
                _ => false,
            };
            assert_eq!(hook_expires(hook, ev), expected, "{hook:?} at {ev:?}");
            // Pure: the same answer twice (REQ-CORE-006).
            assert_eq!(hook_expires(hook, ev), hook_expires(hook, ev));
        }
    }
}

/// REQ-DSL-010: CR 500.5a: "until end of combat" ends at the end of the combat phase, not at
/// the beginning of the end of combat step; CR 514.2: "until end of turn" ends in the cleanup
/// step's actions, not as the end step or cleanup step begins.
#[test]
fn end_of_combat_and_end_of_turn_end_at_the_right_moment() {
    let combat = ExpiryHook::EndOfCombatPhase;
    assert!(!hook_expires(
        &combat,
        &TurnEvent::StepBegins {
            step: StepId::EndOfCombat,
            active_player: p(1)
        }
    ));
    assert!(hook_expires(&combat, &TurnEvent::CombatPhaseEnds));
    assert!(!hook_expires(&combat, &TurnEvent::CleanupStep));
    let eot = ExpiryHook::EndOfTurnCleanup;
    for step in [StepId::End, StepId::Cleanup] {
        assert!(!hook_expires(
            &eot,
            &TurnEvent::StepBegins {
                step,
                active_player: p(1)
            }
        ));
    }
    assert!(hook_expires(&eot, &TurnEvent::CleanupStep));
    assert!(!hook_expires(&eot, &TurnEvent::CombatPhaseEnds));
}

/// REQ-DSL-010: UNTIL_YOUR_NEXT_TURN created during the controller's own turn lasts until the
/// following turn of that player; an opponent's turn does not end it, and a skipped turn sends
/// no TurnBegins event (DECISIONS "#63 FP-061 - UNTIL_YOUR_NEXT_TURN end point").
#[test]
fn until_your_next_turn_ends_at_the_controllers_next_turn() {
    let mut h = CHost::new();
    h.t.h.game.set_turn_number(3);
    let c = sctx(1, None, &[]);
    let hook = expiry_hook(&h, &c, &DurationAST::UntilYourNextTurn).unwrap();
    assert!(!hook_expires(
        &hook,
        &TurnEvent::TurnBegins {
            player: p(1),
            turn: 3
        }
    ));
    assert!(!hook_expires(
        &hook,
        &TurnEvent::TurnBegins {
            player: p(2),
            turn: 4
        }
    ));
    assert!(hook_expires(
        &hook,
        &TurnEvent::TurnBegins {
            player: p(1),
            turn: 5
        }
    ));
}

// ---------------------------------------------------------------------------------------------
// CREATE_CONTINUOUS_EFFECT (REQ-DSL-010, REQ-LAYER-003)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-LAYER-003: CHAR parts form one group with ascending fresh ids, one shared
/// timestamp, origin Resolved, the context's source and controller, the DSL affected set
/// mapped and `is_cda` defaulting to false; each id then gets `expire_effect` (CR 611.2c,
/// 611.2d, 613.6, 613.7b).
#[test]
fn char_parts_register_as_one_group() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let src = h.creature(1);
    let mut c = sctx(1, Some(src), &[a]);
    c.x = Some(3);
    let ins = cce(
        vec![
            pt_part(),
            char_part(
                Layer::L6,
                DslAffected::SameAsLayer(Layer::L7c),
                "REMOVE_ALL_ABILITIES",
                Some(true),
            ),
        ],
        DurationAST::UntilEndOfTurn,
        None,
    );
    let (h, r) = cdirect(&h, &c, &ins);
    r.unwrap();
    assert_eq!(h.groups.len(), 1);
    let (parts, window) = &h.groups[0];
    assert_eq!(*window, None);
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].0, e(1001));
    assert_eq!(parts[1].0, e(1002));
    let ts = Timestamp::new(501);
    assert_eq!(
        parts[0].1,
        ContinuousEffect {
            source: Some(src),
            controller: p(1),
            timestamp: ts,
            layer: Layer::L7c,
            is_cda: false,
            origin: EffectOrigin::Resolved,
            affected: Affected::Selector(objs()),
            modification: LayerModification::ModifyPt {
                power: 3,
                toughness: 3
            },
        }
    );
    assert_eq!(parts[1].1.timestamp, ts);
    assert!(parts[1].1.is_cda);
    assert_eq!(parts[1].1.affected, Affected::SameAsLayer(Layer::L7c));
    assert_eq!(
        h.expiries(),
        vec![
            (e(1001), DurationAST::UntilEndOfTurn),
            (e(1002), DurationAST::UntilEndOfTurn)
        ]
    );
    assert_eq!(
        h.log.iter().filter(|l| l.starts_with("timestamp")).count(),
        1
    );
}

/// REQ-DSL-010, REQ-LAYER-003: `lockAffectedSet` absent means true: a PLAYER part names the
/// players affected now (CR 611.2c); `false` keeps the selector; RULE parts are never locked.
#[test]
fn player_parts_lock_by_default_and_rule_parts_never_lock() {
    let h = CHost::with_players(3, 1);
    let c = sctx(1, None, &[]);
    let opps = PlayerSelectorAST::Ref(ReferenceAST::EachOpponent);
    for (lock, expected) in [
        (
            None,
            PlayerAffected::Fixed([p(2), p(3)].into_iter().collect()),
        ),
        (
            Some(true),
            PlayerAffected::Fixed([p(2), p(3)].into_iter().collect()),
        ),
        (Some(false), PlayerAffected::Selector(opps.clone())),
    ] {
        let ins = cce(
            vec![player_part(opps.clone()), rule_part()],
            DurationAST::Permanent,
            lock,
        );
        let (out, r) = cdirect(&h, &c, &ins);
        r.unwrap();
        assert!(out.groups.is_empty());
        assert_eq!(out.players.len(), 1);
        assert_eq!(out.players[0].1.affected, expected);
        assert_eq!(out.players[0].1.origin, EffectOrigin::Resolved);
        assert_eq!(out.players[0].1.controller, p(1));
        assert_eq!(
            out.players[0].1.modification,
            Modification::new("TEST_PLAYER_OP")
        );
        // CR 611.2c: the RULE part keeps what the host gives, locked or not.
        assert_eq!(out.rules.len(), 1);
        assert_eq!(out.rules[0].1.players, h.rule_players);
        assert_eq!(
            out.rules[0].1.modification,
            RuleModification::new(RuleKind::ALL[0])
        );
        assert_eq!(out.rules[0].1.timestamp, out.players[0].1.timestamp);
        // PERMANENT is still handed to expire_effect (its hook is Never).
        assert_eq!(
            out.expiries(),
            vec![
                (e(1001), DurationAST::Permanent),
                (e(1002), DurationAST::Permanent)
            ]
        );
    }
}

/// REQ-DSL-010, REQ-LAYER-003: a mixed effect: the CHAR group is registered first, then the
/// other parts in list order, then expiries in ascending id order; each part is decided
/// independently (CR 611.2c last sentence).
#[test]
fn mixed_effect_registration_order() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let c = sctx(1, None, &[a]);
    let ins = cce(
        vec![rule_part(), pt_part(), player_part(controller()), pt_part()],
        DurationAST::UntilEndOfTurn,
        None,
    );
    let (h, r) = cdirect(&h, &c, &ins);
    r.unwrap();
    assert_eq!(
        h.log,
        vec![
            "timestamp 501",
            "group",
            "rule 1001",
            "player 1003",
            "expire 1001",
            "expire 1002",
            "expire 1003",
            "expire 1004",
        ]
    );
    let ids: Vec<EffectId> = h.groups[0].0.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, vec![e(1002), e(1004)]);
    assert_eq!(
        h.players[0].1.affected,
        PlayerAffected::Fixed([p(1)].into_iter().collect())
    );
    assert_eq!(h.registered(), vec![e(1001), e(1002), e(1003), e(1004)]);
}

/// REQ-DSL-010, REQ-DSL-012: REPLACE_TEXT_WORD is compiled by this unit (CR 612.1, 613.1c); a
/// LayerError is the pinned procedure error and nothing is registered or scheduled.
#[test]
fn replace_text_word_is_compiled_here() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let c = sctx(1, None, &[a]);
    let text = |layer: Layer| {
        StaticEffect::Char(CharacteristicEffect {
            layer,
            affected: DslAffected::Selector(objs()),
            modification: Modification::replace_text_word(
                RewritableCategory::ColorWord,
                "test_from",
                "test_to",
            ),
            is_cda: None,
        })
    };
    let (ok, r) = cdirect(
        &h,
        &c,
        &cce(vec![text(Layer::L3)], DurationAST::UntilEndOfTurn, None),
    );
    r.unwrap();
    assert_eq!(
        ok.groups[0].0[0].1.modification,
        LayerModification::ReplaceTextWord {
            category: RewritableCategory::ColorWord,
            from: "test_from".to_owned(),
            to: "test_to".to_owned()
        }
    );
    let (bad, r) = cdirect(
        &h,
        &c,
        &cce(
            vec![player_part(controller()), text(Layer::L6)],
            DurationAST::UntilEndOfTurn,
            None,
        ),
    );
    assert_eq!(
        err_text(r),
        "registering a continuous effect: unsupported: REPLACE_TEXT_WORD outside layer 3 (CR 613.1c)"
    );
    assert!(bad.groups.is_empty() && bad.players.is_empty() && bad.expiries().is_empty());
}

/// REQ-DSL-010: a host compile failure or group registration failure propagates unchanged and
/// nothing else is registered or scheduled; a group that does nothing stops the rest.
#[test]
fn host_failures_propagate_and_register_nothing() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let c = sctx(1, None, &[a]);
    let ins = cce(
        vec![player_part(controller()), pt_part()],
        DurationAST::UntilEndOfTurn,
        None,
    );
    let mut fc = h.clone();
    fc.fail_compile = true;
    let (out, r) = cdirect(&fc, &c, &ins);
    assert_eq!(err_text(r), "test.compile failure");
    assert!(out.groups.is_empty() && out.players.is_empty() && out.expiries().is_empty());
    let mut fg = h.clone();
    fg.fail_group = true;
    let (out, r) = cdirect(&fg, &c, &ins);
    assert_eq!(err_text(r), "test.group failure");
    assert!(out.players.is_empty() && out.expiries().is_empty());
    h.group_refuses = true;
    let (out, r) = cdirect(&h, &c, &ins);
    r.unwrap();
    assert!(out.players.is_empty() && out.expiries().is_empty());
}

/// REQ-DSL-010, REQ-LAYER-003: every duration kind schedules the expiry of every registered
/// part (CR 611.2a), PERMANENT and PERPETUAL included.
#[test]
fn every_duration_schedules_each_part() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let src = h.creature(1);
    let c = sctx(1, Some(src), &[a]);
    for d in all_durations(truth(true)) {
        let ins = cce(vec![pt_part(), rule_part()], d.clone(), None);
        let (out, r) = cdirect(&h, &c, &ins);
        r.unwrap();
        assert_eq!(
            out.expiries(),
            vec![(e(1001), d.clone()), (e(1002), d.clone())],
            "{d:?}"
        );
    }
}

/// REQ-DSL-010, REQ-LAYER-003: FOR_AS_LONG_AS{predicate}: the window starts iff the predicate
/// holds now (controller as subject); a duration that never starts makes the effect do
/// nothing (CR 611.2b), with or without CHAR parts.
#[test]
fn for_as_long_as_window() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let c = sctx(1, None, &[a]);
    for holds in [true, false] {
        let d = DurationAST::ForAsLongAs {
            predicate: truth(holds),
        };
        let (out, r) = cdirect(&h, &c, &cce(vec![pt_part(), rule_part()], d.clone(), None));
        r.unwrap();
        assert_eq!(
            out.groups[0].1,
            Some(ForAsLongAsWindow {
                starts: holds,
                ended_before_first_application: false,
                begins_again: false
            })
        );
        assert_eq!(out.rules.len(), usize::from(holds));
        assert_eq!(out.expiries().len(), if holds { 2 } else { 0 });
        // Without CHAR parts the window is decided here.
        let (out, r) = cdirect(&h, &c, &cce(vec![rule_part()], d, None));
        r.unwrap();
        assert!(out.groups.is_empty());
        assert_eq!(out.rules.len(), usize::from(holds));
        assert_eq!(out.expiries().len(), usize::from(holds));
    }
    // The predicate's subject is the controller (a player).
    let d = DurationAST::ForAsLongAs {
        predicate: PredicateAST::IsPlayer,
    };
    let (out, r) = cdirect(&h, &c, &cce(vec![rule_part()], d, None));
    r.unwrap();
    assert_eq!(out.rules.len(), 1);
}

/// REQ-DSL-010, REQ-LAYER-003: WHILE_SOURCE_ON_BATTLEFIELD starts iff the source is on the
/// battlefield now (CR 611.2b); it needs a source.
#[test]
fn while_source_on_battlefield_window() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let src = h.creature(1);
    let gy = h.t.h.card(1, ZoneKind::Graveyard);
    let d = DurationAST::WhileSourceOnBattlefield;
    let ins = cce(vec![pt_part()], d.clone(), None);
    let (out, r) = cdirect(&h, &sctx(1, Some(src), &[a]), &ins);
    r.unwrap();
    assert!(out.groups[0].1.unwrap().starts);
    assert_eq!(out.expiries(), vec![(e(1001), d.clone())]);
    let (out, r) = cdirect(&h, &sctx(1, Some(gy), &[a]), &ins);
    r.unwrap();
    assert!(!out.groups[0].1.unwrap().starts);
    assert!(out.expiries().is_empty());
    let (out, r) = cdirect(&h, &sctx(1, None, &[a]), &ins);
    assert_eq!(err_text(r), "WHILE_SOURCE_ON_BATTLEFIELD needs a source");
    assert!(out.groups.is_empty());
}

/// REQ-DSL-010, REQ-LAYER-003: WHILE_CONTROLLED_BY starts iff the player controls the source
/// now (CR 611.2b); it needs a source.
#[test]
fn while_controlled_by_window() {
    let mut h = CHost::new();
    let src = h.creature(1);
    for (who, starts) in [
        (controller(), true),
        (PlayerSelectorAST::Ref(ReferenceAST::EachOpponent), false),
    ] {
        let d = DurationAST::WhileControlledBy { player: who };
        let (out, r) = cdirect(
            &h,
            &sctx(1, Some(src), &[]),
            &cce(vec![rule_part()], d, None),
        );
        r.unwrap();
        assert_eq!(out.rules.len(), usize::from(starts));
    }
    let d = DurationAST::WhileControlledBy {
        player: controller(),
    };
    let (_, r) = cdirect(&h, &sctx(1, None, &[]), &cce(vec![rule_part()], d, None));
    assert_eq!(err_text(r), "WHILE_CONTROLLED_BY needs a source");
}

/// REQ-DSL-010: an "until" duration that already ended makes the effect do nothing; the
/// FOR_AS_LONG_AS kinds do not consult it (DECISIONS "#63 FP-061 - duration_already_ended
/// handling").
#[test]
fn duration_already_ended_means_nothing_happens() {
    let mut h = CHost::new();
    let a = h.creature(1);
    h.t.h.ended = true;
    let c = sctx(1, None, &[a]);
    let (out, r) = cdirect(
        &h,
        &c,
        &cce(vec![pt_part()], DurationAST::UntilEndOfTurn, None),
    );
    r.unwrap();
    assert!(out.groups.is_empty() && out.expiries().is_empty());
    let (out, r) = cdirect(
        &h,
        &c,
        &cce(
            vec![pt_part()],
            DurationAST::ForAsLongAs {
                predicate: truth(true),
            },
            None,
        ),
    );
    r.unwrap();
    assert_eq!(out.groups.len(), 1);
    assert_eq!(out.expiries().len(), 1);
}

/// REQ-DSL-010: any other op is refused with the pinned wrong-family error.
#[test]
fn wrong_family_is_refused() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let (_, r) = cdirect(&h, &c, &gain(1));
    assert_eq!(
        err_text(r),
        "wrong instruction family: GAIN_LIFE is not a continuous instruction"
    );
    let (_, r) = cdirect(
        &h,
        &c,
        &Instruction::Repeat {
            with_x: None,
            times: lit(1),
            body: vec![gain(1)],
        },
    );
    assert_eq!(
        err_text(r),
        "wrong instruction family: REPEAT is not a continuous instruction"
    );
}

/// REQ-CORE-006: the same effect from the same state gives the same state, twice.
#[test]
fn continuous_effect_is_deterministic() {
    let mut h = CHost::with_players(3, 2);
    let a = h.creature(1);
    let b = h.creature(2);
    let c = sctx(1, Some(a), &[b, a]);
    let ins = cce(
        vec![
            player_part(all_players()),
            pt_part(),
            rule_part(),
            player_part(controller()),
        ],
        DurationAST::UntilYourNextTurn,
        None,
    );
    let (x, r1) = cdirect(&h, &c, &ins);
    let (y, r2) = cdirect(&h, &c, &ins);
    r1.unwrap();
    r2.unwrap();
    assert_eq!(x.state_hash(), y.state_hash());
    assert_eq!(
        x.players[0].1.affected,
        PlayerAffected::Fixed([p(1), p(2), p(3)].into_iter().collect())
    );
}

// ---------------------------------------------------------------------------------------------
// CREATE_DELAYED_TRIGGER (REQ-DSL-010, REQ-EVENT-002)
// ---------------------------------------------------------------------------------------------

fn test_trigger() -> Trigger {
    Trigger::Event(EventMatcher::new(EventKind::ALL[0]))
}

/// REQ-DSL-010, REQ-EVENT-002: captures are fixed now by current id, ascending: the first
/// under `name`, the k-th under `name#k`; an empty capture stores nothing; source and
/// controller follow CR 603.7d-e; the ability is the given trigger and effect.
#[test]
fn delayed_trigger_captures_objects_now() {
    let mut h = CHost::new();
    let src = h.creature(1);
    let a = h.creature(1);
    let b = h.creature(2);
    let d = h.creature(2);
    let mut c = sctx(2, Some(src), &[d, a, b]);
    c.bindings.insert("$empty".to_owned(), Vec::new());
    let mut captures = BTreeMap::new();
    captures.insert("$many".to_owned(), objs());
    captures.insert(
        "$none".to_owned(),
        ObjectSelectorAST::Ref(ReferenceAST::Bound {
            var: "$empty".to_owned(),
        }),
    );
    let ins = Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: test_trigger(),
        effect: vec![gain(1)],
        captures: Some(captures),
        one_shot: true,
        this_turn: None,
        duration: None,
    };
    let (out, r) = cdirect(&h, &c, &ins);
    r.unwrap();
    assert_eq!(out.delayed.len(), 1);
    let (s, ctl, ability, captured, one_shot) = &out.delayed[0];
    assert_eq!((*s, *ctl, *one_shot), (src, p(2), true));
    let mut ids = [a, b, d];
    ids.sort_unstable();
    let expected: BTreeMap<String, EventField> = [
        ("$many".to_owned(), EventField::Object(ids[0])),
        ("$many#1".to_owned(), EventField::Object(ids[1])),
        ("$many#2".to_owned(), EventField::Object(ids[2])),
    ]
    .into_iter()
    .collect();
    assert_eq!(*captured, expected);
    assert_eq!(ability.base.ability_id, "delayed");
    assert_eq!(ability.trigger, test_trigger());
    assert_eq!(ability.effect, vec![gain(1)]);
    assert!(ability.intervening_if.is_none() && ability.optional.is_none());
    assert!(ability.limit.is_none() && ability.targets.is_none() && ability.modes.is_none());
}

/// REQ-DSL-010, REQ-EVENT-002: without captures nothing is captured; `oneShot` false passes
/// through; an object gone from its zone is captured after the others, for its last known
/// information only (CR 603.7c, 400.7, 608.2h).
#[test]
fn delayed_trigger_without_captures_and_gone_objects() {
    let mut h = CHost::new();
    let src = h.creature(1);
    let gone = h.creature(1);
    let kept = h.creature(1);
    h.kill(gone);
    let c = sctx(1, Some(src), &[gone, kept]);
    let (out, r) = cdirect(
        &h,
        &c,
        &Instruction::CreateDelayedTrigger {
            terms: None,
            targets: None,
            trigger: test_trigger(),
            effect: vec![gain(1)],
            captures: None,
            one_shot: false,
            this_turn: None,
            duration: None,
        },
    );
    r.unwrap();
    assert!(out.delayed[0].3.is_empty());
    assert!(!out.delayed[0].4);
    let mut captures = BTreeMap::new();
    captures.insert("$x".to_owned(), objs());
    let (out, r) = cdirect(
        &h,
        &c,
        &Instruction::CreateDelayedTrigger {
            terms: None,
            targets: None,
            trigger: test_trigger(),
            effect: vec![gain(1)],
            captures: Some(captures),
            one_shot: true,
            this_turn: None,
            duration: None,
        },
    );
    r.unwrap();
    let expected: BTreeMap<String, EventField> = [
        ("$x".to_owned(), EventField::Object(kept)),
        ("$x#1".to_owned(), EventField::Object(gone)),
    ]
    .into_iter()
    .collect();
    assert_eq!(out.delayed[0].3, expected);
}

/// REQ-DSL-010, REQ-EVENT-002; CR 603.7c: the players that a capture names are fixed now, after
/// its objects and by ascending id, each once.
#[test]
fn delayed_trigger_captures_players_now() {
    let mut h = CHost::new();
    let src = h.creature(1);
    let gone = h.creature(1);
    let kept = h.creature(1);
    h.kill(gone);
    let mut c = sctx(1, Some(src), &[]);
    let player = |n| Referent::Player(p(n));
    c.bindings.insert(
        "$mixed".to_owned(),
        vec![
            player(2),
            Referent::Object(gone),
            player(1),
            Referent::Object(kept),
            player(2),
        ],
    );
    let bound = |var: &str| ReferenceAST::Bound {
        var: var.to_owned(),
    };
    let captures = BTreeMap::from([
        ("$all".to_owned(), ObjectSelectorAST::Ref(bound("$mixed"))),
        (
            "$me".to_owned(),
            ObjectSelectorAST::Ref(ReferenceAST::Controller),
        ),
    ]);
    let (out, r) = cdirect(
        &h,
        &c,
        &Instruction::CreateDelayedTrigger {
            terms: None,
            targets: None,
            trigger: test_trigger(),
            effect: vec![gain(1)],
            captures: Some(captures),
            one_shot: true,
            this_turn: None,
            duration: None,
        },
    );
    r.unwrap();
    let expected = BTreeMap::from([
        ("$all".to_owned(), EventField::Object(kept)),
        ("$all#1".to_owned(), EventField::Object(gone)),
        ("$all#2".to_owned(), EventField::Player(p(1))),
        ("$all#3".to_owned(), EventField::Player(p(2))),
        ("$me".to_owned(), EventField::Player(p(1))),
    ]);
    assert_eq!(out.delayed[0].3, expected);
}

/// REQ-DSL-010, REQ-EVENT-002: a delayed trigger needs a source (CR 603.7d-e).
#[test]
fn delayed_trigger_needs_a_source() {
    let h = CHost::new();
    let (out, r) = cdirect(
        &h,
        &sctx(1, None, &[]),
        &Instruction::CreateDelayedTrigger {
            terms: None,
            targets: None,
            trigger: test_trigger(),
            effect: vec![gain(1)],
            captures: None,
            one_shot: true,
            this_turn: None,
            duration: None,
        },
    );
    assert_eq!(err_text(r), "CREATE_DELAYED_TRIGGER needs a source");
    assert!(out.delayed.is_empty());
}

// ---------------------------------------------------------------------------------------------
// REFLEXIVE_TRIGGER (REQ-DSL-010, REQ-EVENT-002)
// ---------------------------------------------------------------------------------------------

fn reflexive(if_action_taken: Vec<Instruction>) -> Instruction {
    Instruction::ReflexiveTrigger {
        payment: None,
        modes: None,
        targets: None,
        if_action_taken,
        effect: vec![gain(5)],
    }
}

/// REQ-DSL-010, REQ-EVENT-001, REQ-EVENT-002: the action runs first (through the bus), then
/// one reflexive trigger per occurrence is queued with the source and controller (CR 603.12,
/// 603.12a).
#[test]
fn reflexive_trigger_once_per_occurrence() {
    let mut h = CHost::new();
    let src = h.creature(1);
    let c = sctx(1, Some(src), &[]);
    let (out, r) = cdirect(&h, &c, &reflexive(vec![gain(2), gain(3)]));
    r.unwrap();
    assert_eq!(out.life(1), h.life(1) + 5);
    assert_eq!(out.queued.len(), 1);
    let batch = &out.queued[0];
    assert_eq!(batch.len(), 2);
    for t in batch {
        assert_eq!(t.origin, TriggerOrigin::Reflexive);
        assert_eq!(t.controller, p(1));
        assert_eq!(t.source, Some(src));
        assert_eq!(t.ability_id, "delayed");
        assert!(t.bindings.is_empty());
    }
    h.occurrences = Some(1);
    let (out, r) = cdirect(&h, &c, &reflexive(vec![gain(2), gain(3)]));
    r.unwrap();
    assert_eq!(out.queued[0].len(), 1);
}

/// REQ-DSL-010, REQ-EVENT-002: no occurrence queues nothing (queue_triggers is not called).
#[test]
fn reflexive_trigger_without_occurrence_queues_nothing() {
    let mut h = CHost::new();
    let src = h.creature(1);
    h.occurrences = Some(0);
    let (out, r) = cdirect(&h, &sctx(1, Some(src), &[]), &reflexive(vec![gain(2)]));
    r.unwrap();
    assert!(out.queued.is_empty());
    assert!(!out.log.iter().any(|l| l.starts_with("queue")));
}

/// REQ-DSL-010: a reflexive trigger needs a source and runs nothing without one.
#[test]
fn reflexive_trigger_needs_a_source() {
    let h = CHost::new();
    let (out, r) = cdirect(&h, &sctx(1, None, &[]), &reflexive(vec![gain(2)]));
    assert_eq!(err_text(r), "REFLEXIVE_TRIGGER needs a source");
    assert_eq!(out.life(1), h.life(1));
    assert!(out.nested.is_empty() && out.queued.is_empty());
}

/// REQ-DSL-010: `ifActionTaken` runs in order through `FlowHost::execute_nested`, every family
/// included (zone, damage, counter, token, state, continuous, flow; CR 608.2c), before the
/// occurrences are counted (DECISIONS "#63 FP-061 - ContinuousHost and FlowHost seams and
/// nested dispatch").
#[test]
fn reflexive_trigger_runs_actions_through_execute_nested() {
    let mut h = CHost::new();
    let src = h.creature(1);
    let a = h.creature(1);
    h.occurrences = Some(0);
    let c = sctx(1, Some(src), &[a]);
    let actions = vec![
        Instruction::Shuffle {
            player: controller(),
        },
        gain(1),
        Instruction::PutCounters {
            maximum_total: None,
            up_to: false,
            divided: None,
            objects: objs(),
            kind: "+1/+1".to_owned(),
            count: lit(1),
        },
        Instruction::Populate,
        Instruction::TapOrUntap {
            objects: objs(),
            action: TapAction::Tap,
        },
        cce(vec![rule_part()], DurationAST::UntilEndOfTurn, None),
        Instruction::Repeat {
            with_x: None,
            times: lit(2),
            body: vec![gain(1)],
        },
    ];
    let (out, r) = cdirect(&h, &c, &reflexive(actions));
    r.unwrap();
    let ops: Vec<&str> = out.nested.iter().map(|(op, _)| op.as_str()).collect();
    assert_eq!(
        ops,
        vec![
            "SHUFFLE",
            "GAIN_LIFE",
            "PUT_COUNTERS",
            "POPULATE",
            "TAP_OR_UNTAP",
            "CREATE_CONTINUOUS_EFFECT",
            "REPEAT",
            "GAIN_LIFE",
            "GAIN_LIFE",
        ]
    );
    assert_eq!(out.life(1), h.life(1) + 3);
    assert_eq!(out.t.ocount(a, "+1/+1"), 1);
    assert_eq!(out.rules.len(), 1);
    assert!(out.t.h.shuffles.contains(&p(1)));
}

/// REQ-DSL-010: a failing action propagates unchanged and nothing is queued.
#[test]
fn reflexive_trigger_action_failure_propagates() {
    let mut h = CHost::new();
    let src = h.creature(1);
    let (out, r) = cdirect(
        &h,
        &sctx(1, Some(src), &[]),
        &reflexive(vec![Instruction::Repeat {
            with_x: None,
            times: lit(5000),
            body: vec![gain(1)],
        }]),
    );
    assert_eq!(limit_text(r), "REPEAT count 5000 is above the limit 4096");
    assert!(out.queued.is_empty());
}

/// REQ-CORE-006: a session that suspends inside `ifActionTaken` resumes to the same state as a
/// one-shot replay (the ChoiceSession contract).
#[test]
fn reflexive_trigger_resume_is_deterministic() {
    let mut h = CHost::new();
    let src = h.creature(1);
    let a = h.creature(1);
    let b = h.creature(1);
    let c = sctx(1, Some(src), &[a, b]);
    let ins = reflexive(vec![Instruction::Sacrifice {
        player: controller(),
        selector: objs(),
        count: lit(1),
        choice: None,
    }]);
    let proc = move |x: &mut CHost, ch: &mut ChoiceContext<'_>| {
        execute_continuous_instruction(x, ch, &c, &ins)
    };
    let mut session = ChoiceSession::start(h.clone(), proc.clone()).unwrap();
    let req = session.pending().expect("a sacrifice choice").clone();
    let answer = ChoiceResponse::SubmitObjectSelection { objects: vec![b] };
    session.submit(req.request_id, answer.clone()).unwrap();
    assert!(session.pending().is_none());
    let replay = ChoiceSession::replay(h.clone(), proc, &[answer]).unwrap();
    assert_eq!(session.state_hash(), replay.state_hash());
    match replay.status() {
        Status::Done { state, .. } => {
            assert_eq!(state.queued.len(), 1);
            assert!(state.zones().object(b).is_none());
        }
        Status::Pending(r) => panic!("unexpected pending {r:?}"),
    }
    let _ = &mut h;
}

/// REQ-DSL-010. A next-turn permission outlasts this cleanup and all
/// intervening turns, including extra turns taken by the other team.
#[test]
fn next_turn_permission_reaches_cleanup() {
    let h = ExpiryHook::CleanupOfNextTurnOf {
        player: p(1),
        after_turn: 5,
    };
    let cleanup = |n, seats: Vec<PlayerId>| TurnEvent::PlayerCleanup {
        active: seats,
        turn: n,
    };
    assert!(!hook_expires(&h, &cleanup(5, vec![p(1)])));
    assert!(!hook_expires(&h, &cleanup(6, vec![p(2)])));
    assert!(!hook_expires(
        &h,
        &TurnEvent::TurnBegins {
            player: p(1),
            turn: 7
        }
    ));
    assert!(hook_expires(&h, &cleanup(7, vec![p(3), p(1)])));
    assert!(hook_expires(
        &ExpiryHook::EndOfTurnCleanup,
        &cleanup(5, vec![p(2)])
    ));
}

/// REQ-EVENT-002. A payment creates a distinct trigger with the outer
/// subject and player, without aliasing targets or other private choices.
#[test]
fn req_event_002_reflexive_payment_keeps_the_event_subject() {
    for accept in [true, false] {
        let mut h = CHost::new();
        let src = h.creature(1);
        let attacker = h.creature(2);
        let mut ctx = sctx(1, Some(src), &[]);
        ctx.bindings
            .insert("$triggerSubject".into(), vec![Referent::Object(attacker)]);
        ctx.bindings
            .insert("$eventPlayer".into(), vec![Referent::Player(p(2))]);
        ctx.bindings
            .insert("$secret".into(), vec![Referent::Object(src)]);
        let mut ins = reflexive(Vec::new());
        let Instruction::ReflexiveTrigger { payment, .. } = &mut ins else {
            unreachable!()
        };
        *payment = Some(vec![CostAST::PayLife { amount: lit(1) }]);
        let mut session = ChoiceSession::start(h, move |x, ch| {
            execute_continuous_instruction(x, ch, &ctx, &ins)
        })
        .unwrap();
        let request = session.pending().unwrap().request_id;
        session
            .submit(
                request,
                if accept {
                    ChoiceResponse::Yes
                } else {
                    ChoiceResponse::No
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected prompt")
        };
        if accept {
            assert_eq!(
                state.queued[0][0].bindings,
                BTreeMap::from([
                    ("$triggerSubject".into(), EventField::Object(attacker)),
                    ("$eventPlayer".into(), EventField::Player(p(2))),
                ])
            );
        } else {
            assert!(state.queued.is_empty());
        }
    }
}
