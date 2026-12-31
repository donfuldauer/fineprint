// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The continuous-effect and delayed-trigger family of effect instructions (REQ-DSL-010,
//! REQ-LAYER-003, REQ-EVENT-002, SRS §14.4.5): CREATE_CONTINUOUS_EFFECT, CREATE_DELAYED_TRIGGER
//! and REFLEXIVE_TRIGGER, the [`ContinuousHost`] seam they need beyond [`StateHost`], and the
//! duration table ([`ExpiryHook`], [`expiry_hook`], [`hook_expires`]).
//!
//! A continuous effect created by a resolving spell or ability is registered with the layer
//! registry (CHAR parts, one all-or-nothing group) or the post-layer passes (PLAYER and RULE
//! parts), and every registered part is handed to [`EffectHost::expire_effect`] so the host
//! removes it when its duration ends (CR 611.2a). Every value is read once, when the effect is
//! created (CR 611.2d, CR 608.2h). Nothing here branches on a card (R4); see docs/DECISIONS.md,
//! "#63 FP-061".

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::ability::{
    AbilityBase, Affected as DslAffected, Layer, Modification, RuleModification, StaticEffect,
    StepId, TargetSlotAST, Trigger, TriggeredAbilityAST,
};
use fineprint_dsl::effect::{DurationAST, Instruction};
use fineprint_dsl::expr::{
    Cmp, ObjectSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST, Zone,
};

use super::flow::FlowHost;
use super::state::StateHost;
use super::{
    EffectHost, broken, env, first_player, interp_err, objects_of, players_of, value_of,
    wrong_family,
};
use crate::choice::definition_errors;
use crate::choice::{ChoiceContext, ChoiceError, Interrupt};
use crate::interp::{EvalContext, Ignored, Referent, eval_predicate_player, resolve_reference};
use crate::layers::{
    Affected, ContinuousEffect, EffectOrigin, ForAsLongAsWindow, LayerModification, PlayerAffected,
    PlayerPassEffect, RuleEffect, compile_text_effect,
};
use crate::triggers::{DelayedTriggerId, EventField, PendingTrigger, reflexive_triggers};

/// When a duration ends, as data (CR 514.2, 500.4, 500.5, 500.5a, 611.2b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpiryHook {
    /// UNTIL_END_OF_TURN: ends at the cleanup step (CR 514.2).
    EndOfTurnCleanup,
    /// UNTIL_END_OF_COMBAT: ends at the end of the combat phase (CR 500.5a).
    EndOfCombatPhase,
    /// UNTIL{step, whose}: ends as that step begins on that player's turn (CR 500.4). `player`
    /// is the first player the `whose` selector names when the effect is created.
    BeginningOfStep {
        /// The step or main phase.
        step: StepId,
        /// Whose step.
        player: PlayerId,
    },
    /// UNTIL{step, whose, afterThisTurn}: ends as that step of a turn of `player` after turn number
    /// `after_turn` begins.
    BeginningOfLaterStep {
        /// The step or main phase.
        step: StepId,
        /// Whose step.
        player: PlayerId,
        /// The turn in which the effect was created.
        after_turn: u64,
    },
    /// UNTIL_YOUR_NEXT_TURN: ends as the next turn of `player` that begins after turn number
    /// `after_turn` begins (docs/DECISIONS.md "#63 FP-061 - UNTIL_YOUR_NEXT_TURN end point";
    /// nearest rules CR 724.1 and CR 701.15a).
    BeginningOfNextTurnOf {
        /// The effect's controller.
        player: PlayerId,
        /// The turn number when the effect was created.
        after_turn: u64,
    },
    /// At cleanup of the first subsequent turn this player takes.
    CleanupOfNextTurnOf {
        /// The player whose turn is observed.
        player: PlayerId,
        /// Turn on which the effect began.
        after_turn: u64,
    },
    /// At cleanup of the next turn, whoever takes it.
    CleanupOfNextTurn {
        /// Turn on which the effect began.
        after_turn: u64,
    },
    /// At the end of the first combat phase of the first subsequent turn this player takes, or at
    /// its cleanup if it had no combat phase.
    CombatOfNextTurnOf {
        /// The player whose turn is observed.
        player: PlayerId,
        /// Turn on which the effect began.
        after_turn: u64,
    },
    /// FOR_AS_LONG_AS{predicate}: the host re-checks the predicate; [`hook_expires`] is false
    /// for it (CR 611.2b).
    WhilePredicateHolds(PredicateAST),
    /// WHILE_SOURCE_ON_BATTLEFIELD: ends when this object leaves the battlefield (CR 611.2b).
    SourceLeavesBattlefield(ObjectId),
    /// WHILE_CONTROLLED_BY{player}: ends when `player` stops controlling `object` (CR 611.2b).
    PlayerStopsControlling {
        /// The controlling player.
        player: PlayerId,
        /// The controlled object (the effect's source).
        object: ObjectId,
    },
    /// UNTIL_EVENT{event, orEndOfTurn}: the host ends the effect when such an event happens;
    /// [`hook_expires`] knows only the end of the turn.
    EventHappens {
        /// The event, read for the source and the controller of the effect.
        event: Box<fineprint_dsl::ability::EventMatcher>,
        /// Ends at the cleanup step too.
        or_end_of_turn: bool,
    },
    /// UNTIL_BECOMES_MONARCH{player}: ends as one of `players` becomes the monarch.
    BecomesMonarch {
        /// The players, fixed as the effect began.
        players: Vec<PlayerId>,
    },
    /// PERMANENT and PERPETUAL: never ends (CR 611.2a for "no duration stated"; PERPETUAL is an
    /// extension, docs/DECISIONS.md "#63 FP-061 - PERPETUAL never expires").
    Never,
}

impl crate::rename::Rename for ExpiryHook {
    fn rename(&mut self, to: &mut dyn crate::rename::Names) {
        match self {
            Self::SourceLeavesBattlefield(a) => {
                a.rename(to);
            }
            Self::PlayerStopsControlling { player: _, object } => {
                object.rename(to);
            }
            Self::EndOfTurnCleanup
            | Self::CleanupOfNextTurn { after_turn: _ }
            | Self::EventHappens { .. }
            | Self::EndOfCombatPhase
            | Self::BeginningOfStep { step: _, player: _ }
            | Self::BeginningOfLaterStep {
                step: _,
                player: _,
                after_turn: _,
            }
            | Self::BeginningOfNextTurnOf {
                player: _,
                after_turn: _,
            }
            | Self::CleanupOfNextTurnOf {
                player: _,
                after_turn: _,
            }
            | Self::CombatOfNextTurnOf {
                player: _,
                after_turn: _,
            }
            | Self::WhilePredicateHolds(_)
            | Self::BecomesMonarch { players: _ }
            | Self::Never => (),
        }
    }
}

/// A game moment the host reports to [`hook_expires`] (CR 514.2, 500.4, 500.5a).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnEvent {
    /// A player has become the monarch.
    BecameMonarch(PlayerId),
    /// The cleanup step's simultaneous actions (CR 514.2).
    CleanupStep,
    /// The cleanup of a specific turn, including each active teammate.
    PlayerCleanup {
        /// Active players on this turn.
        active: Vec<PlayerId>,
        /// The turn now ending.
        turn: u64,
    },
    /// The combat phase ends (CR 500.5a).
    CombatPhaseEnds,
    /// The combat phase of a specific turn ends. Follows [`TurnEvent::CombatPhaseEnds`].
    PlayerCombatEnds {
        /// Active players on this turn.
        active: Vec<PlayerId>,
        /// The turn of that phase.
        turn: u64,
    },
    /// A step or main phase begins (CR 500.4).
    StepBegins {
        /// The step or main phase.
        step: StepId,
        /// The active player of that turn.
        active_player: PlayerId,
    },
    /// The same moment as [`TurnEvent::StepBegins`], with the number of the turn.
    TurnStepBegins {
        /// The step or main phase.
        step: StepId,
        /// The active player of that turn.
        active_player: PlayerId,
        /// The number of that turn.
        turn: u64,
    },
    /// A turn begins.
    TurnBegins {
        /// The player whose turn it is.
        player: PlayerId,
        /// The new turn's number.
        turn: u64,
    },
    /// An object left the battlefield (CR 400.7).
    LeftBattlefield(ObjectId),
    /// An object's controller changed.
    ControlChanged {
        /// The object.
        object: ObjectId,
        /// Its new controller (`None` if it has none now).
        new_controller: Option<PlayerId>,
    },
}

/// The parameter of a resolved rule that applies only once this player's turn after this turn
/// number has begun. An authored rule can't have it.
pub(crate) const FROM_TURN: &str = "$fromTurnOf";

/// The expiry hook of `duration` for an effect created now with `ctx` (CR 611.2a, 611.2b,
/// 514.2, 500.4, 500.5a).
///
/// # Errors
/// `Procedure("UNTIL names no player")` when `whose` names nobody;
/// `Procedure("WHILE_SOURCE_ON_BATTLEFIELD needs a source")` and
/// `Procedure("WHILE_CONTROLLED_BY needs a source")` without `ctx.source`;
/// `Procedure("WHILE_CONTROLLED_BY names no player")`; interpreter errors as
/// `Procedure("interpreter: ...")`.
pub fn expiry_hook<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    duration: &DurationAST,
) -> Result<ExpiryHook, Interrupt> {
    definition_errors(
        host.reports_definition_errors(),
        None,
        hook_of(host, ctx, duration),
    )
}

fn hook_of<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    duration: &DurationAST,
) -> Result<ExpiryHook, Interrupt> {
    Ok(match duration {
        // CR 514.2: "until end of turn" effects end in the cleanup step.
        DurationAST::UntilEndOfTurn => ExpiryHook::EndOfTurnCleanup,
        // No CR rule states this end point; DECISIONS "#63 FP-061 - UNTIL_YOUR_NEXT_TURN end
        // point" (nearest: CR 724.1, CR 701.15a).
        DurationAST::UntilEndOfYourNextTurn => ExpiryHook::CleanupOfNextTurnOf {
            player: ctx.controller,
            after_turn: host.turn_number(),
        },
        DurationAST::UntilEndOfNextTurn => ExpiryHook::CleanupOfNextTurn {
            after_turn: host.turn_number(),
        },
        DurationAST::UntilEndOfNextTurnOf {
            player,
            ends_with_combat: true,
            or_this_turn,
            ..
        } => {
            let player = first_player(host, ctx, player)?
                .ok_or_else(|| broken("UNTIL_END_OF_NEXT_TURN_OF names no player"))?;
            // CR 500.1. A combat phase of the turn in progress that is still to come is the next.
            let now = *or_this_turn && host.combat_ahead(player);
            ExpiryHook::CombatOfNextTurnOf {
                player,
                after_turn: host.turn_number().saturating_sub(u64::from(now)),
            }
        }
        DurationAST::UntilEndOfNextTurnOf { player, .. } => ExpiryHook::CleanupOfNextTurnOf {
            player: first_player(host, ctx, player)?
                .ok_or_else(|| broken("UNTIL_END_OF_NEXT_TURN_OF names no player"))?,
            after_turn: host.turn_number(),
        },
        DurationAST::UntilYourNextTurn => ExpiryHook::BeginningOfNextTurnOf {
            player: ctx.controller,
            after_turn: host.turn_number(),
        },
        DurationAST::UntilNextTurnOf { player } => ExpiryHook::BeginningOfNextTurnOf {
            player: first_player(host, ctx, player)?
                .ok_or_else(|| broken("UNTIL_YOUR_NEXT_TURN names no player"))?,
            after_turn: host.turn_number(),
        },
        // CR 500.5a: at the end of the combat phase, not the beginning of the end of combat
        // step.
        DurationAST::UntilEndOfCombat => ExpiryHook::EndOfCombatPhase,
        // CR 500.4: effects that last until a step expire as that step begins.
        DurationAST::Until { step, whose } => {
            let player =
                first_player(host, ctx, whose)?.ok_or_else(|| broken("UNTIL names no player"))?;
            ExpiryHook::BeginningOfStep {
                step: *step,
                player,
            }
        }
        DurationAST::UntilLater { step, whose } => ExpiryHook::BeginningOfLaterStep {
            step: *step,
            player: first_player(host, ctx, whose)?
                .ok_or_else(|| broken("UNTIL names no player"))?,
            after_turn: host.turn_number(),
        },
        // CR 611.2b: the host re-checks the condition.
        DurationAST::ForAsLongAs { predicate } => {
            ExpiryHook::WhilePredicateHolds(predicate.clone())
        }
        DurationAST::WhileSourceOnBattlefield => ExpiryHook::SourceLeavesBattlefield(
            ctx.source
                .ok_or_else(|| broken("WHILE_SOURCE_ON_BATTLEFIELD needs a source"))?,
        ),
        DurationAST::WhileControlledBy { player } => {
            let object = ctx
                .source
                .ok_or_else(|| broken("WHILE_CONTROLLED_BY needs a source"))?;
            let player = first_player(host, ctx, player)?
                .ok_or_else(|| broken("WHILE_CONTROLLED_BY names no player"))?;
            ExpiryHook::PlayerStopsControlling { player, object }
        }
        DurationAST::UntilBecomesMonarch { player } => ExpiryHook::BecomesMonarch {
            players: super::players_of(host, ctx, player)?,
        },
        // CR 611.2a: no stated end lasts until the end of the game; PERPETUAL is an extension.
        DurationAST::UntilEvent {
            event,
            or_end_of_turn,
        } => ExpiryHook::EventHappens {
            event: event.clone(),
            or_end_of_turn: *or_end_of_turn,
        },
        DurationAST::Permanent | DurationAST::Perpetual => ExpiryHook::Never,
    })
}

/// Whether `hook` ends at `event` (pure; CR 514.2, 500.4, 500.5a, 611.2b).
///
/// `EndOfTurnCleanup` at `CleanupStep`; `EndOfCombatPhase` at `CombatPhaseEnds` (not at the
/// start of the end of combat step); `BeginningOfStep{s, p}` at `StepBegins` of `s` with active
/// player `p`; `BeginningOfNextTurnOf{p, n}` at `TurnBegins` of `p` with a turn number above
/// `n`; `SourceLeavesBattlefield(o)` at `LeftBattlefield(o)`; `PlayerStopsControlling{p, o}` at
/// a `ControlChanged` of `o` to anyone but `p`. `WhilePredicateHolds` and `Never` never end at
/// an event.
#[must_use]
pub fn hook_expires(hook: &ExpiryHook, event: &TurnEvent) -> bool {
    match (hook, event) {
        // CR 514.2.
        (
            ExpiryHook::EndOfTurnCleanup
            | ExpiryHook::EventHappens {
                or_end_of_turn: true,
                ..
            },
            TurnEvent::CleanupStep | TurnEvent::PlayerCleanup { .. },
        ) => true,
        (
            ExpiryHook::CleanupOfNextTurnOf { player, after_turn },
            TurnEvent::PlayerCleanup { active, turn },
        ) => turn > after_turn && active.contains(player),
        (ExpiryHook::CleanupOfNextTurn { after_turn }, TurnEvent::PlayerCleanup { turn, .. }) => {
            turn > after_turn
        }
        (
            ExpiryHook::CombatOfNextTurnOf { player, after_turn },
            TurnEvent::PlayerCombatEnds { active, turn }
            | TurnEvent::PlayerCleanup { active, turn },
        ) => turn > after_turn && active.contains(player),
        (ExpiryHook::BecomesMonarch { players }, TurnEvent::BecameMonarch(p)) => {
            players.contains(p)
        }
        // CR 500.5a.
        (ExpiryHook::EndOfCombatPhase, TurnEvent::CombatPhaseEnds) => true,
        // CR 500.4.
        (
            ExpiryHook::BeginningOfStep { step, player },
            TurnEvent::StepBegins {
                step: s,
                active_player,
            },
        ) => step == s && player == active_player,
        (
            ExpiryHook::BeginningOfLaterStep {
                step,
                player,
                after_turn,
            },
            TurnEvent::TurnStepBegins {
                step: s,
                active_player,
                turn,
            },
        ) => step == s && player == active_player && turn > after_turn,
        (
            ExpiryHook::BeginningOfNextTurnOf { player, after_turn },
            TurnEvent::TurnBegins { player: p, turn },
        ) => player == p && turn > after_turn,
        (ExpiryHook::SourceLeavesBattlefield(o), TurnEvent::LeftBattlefield(left)) => o == left,
        (
            ExpiryHook::PlayerStopsControlling { player, object },
            TurnEvent::ControlChanged {
                object: changed,
                new_controller,
            },
        ) => object == changed && *new_controller != Some(*player),
        _ => false,
    }
}

/// The game as the continuous-effect and delayed-trigger instructions see and change it
/// (REQ-DSL-010, REQ-LAYER-003, REQ-EVENT-002): a [`StateHost`] plus the registries a lasting
/// effect is written to. The integration unit implements it on the real state.
pub trait ContinuousHost: StateHost {
    /// Registers one group of layer parts all or nothing with `ContinuousEffects::register_group` (the host's own LayerEnvironment locks resolved selector parts, CR 611.2c); with `Some(window)` it uses `register_group_for_as_long_as`. Ok(false) = nothing registered because the effect does nothing (CR 611.2b).
    ///
    /// # Errors
    /// A registration failure (nothing registered).
    fn register_layer_group(
        &mut self,
        parts: Vec<(EffectId, ContinuousEffect)>,
        window: Option<ForAsLongAsWindow>,
    ) -> Result<bool, ChoiceError>;
    /// End a resolving grant when the source is cast from exile
    /// (CR 601.2i). A source that already left exile cannot be cast
    /// from that incarnation.
    ///
    /// # Errors
    /// A host without cast-linked duration support.
    fn expire_on_source_cast(
        &mut self,
        _effect: EffectId,
        _source: ObjectId,
    ) -> Result<(), ChoiceError> {
        Err(ChoiceError::Procedure(
            "cast-linked grant unsupported".into(),
        ))
    }
    /// Registers a player effect applied in pass A (CR 613.10).
    ///
    /// # Errors
    /// A registration failure.
    fn register_player_effect(
        &mut self,
        id: EffectId,
        effect: PlayerPassEffect,
    ) -> Result<(), ChoiceError>;
    /// Registers a rule effect applied in pass B (CR 613.11).
    ///
    /// # Errors
    /// A registration failure.
    fn register_rule_effect(&mut self, id: EffectId, effect: RuleEffect)
    -> Result<(), ChoiceError>;
    /// Turns a DSL layer modification other than REPLACE_TEXT_WORD into the layer registry's (the DSL `Modification` is opaque: `op` + params). REPLACE_TEXT_WORD is compiled by this unit with `compile_text_effect`.
    ///
    /// # Errors
    /// A modification the host cannot compile.
    fn compile_modification(
        &self,
        layer: Layer,
        modification: &Modification,
        ctx: &EvalContext,
    ) -> Result<LayerModification, ChoiceError>;
    /// The players a RULE part applies to (the DSL RuleModification names none).
    ///
    /// # Errors
    /// A host failure.
    fn rule_effect_players(
        &self,
        ctx: &EvalContext,
        modification: &RuleModification,
    ) -> Result<PlayerAffected, ChoiceError>;
    /// A fresh timestamp for an effect created now (CR 613.7b).
    fn new_timestamp(&mut self) -> Timestamp;
    /// Registers a delayed triggered ability with its captured bindings (CR 603.7, CR 603.7a).
    ///
    /// # Errors
    /// A host failure.
    fn register_delayed_trigger(
        &mut self,
        source: ObjectId,
        controller: PlayerId,
        ability: TriggeredAbilityAST,
        captured: BTreeMap<String, EventField>,
        one_shot: bool,
    ) -> Result<DelayedTriggerId, ChoiceError>;
    /// An opaque, ascending mark of the host's event log.
    fn event_mark(&self) -> u64;
    /// How many times the action `instructions` describes happened since `mark` (the host reads its event log).
    fn action_occurrences_since(&self, mark: u64, instructions: &[Instruction]) -> u32;
    /// Queues pending triggers; they go on the stack the next time a player would receive priority (CR 603.3b; the host owns that).
    ///
    /// # Errors
    /// A host failure.
    fn queue_triggers(&mut self, triggers: Vec<PendingTrigger>) -> Result<(), ChoiceError>;
}

/// Runs one instruction of the continuous-effect family (REQ-DSL-010): CREATE_CONTINUOUS_EFFECT
/// (CR 611.2a, 611.2b, 611.2c, 611.2d, 613.6, 613.7b), CREATE_DELAYED_TRIGGER (CR 603.7,
/// 603.7a, 603.7b, 603.7c, 603.7d, 603.7e) or REFLEXIVE_TRIGGER (CR 603.12, 603.12a).
///
/// The host is a [`FlowHost`] because REFLEXIVE_TRIGGER runs its `ifActionTaken` instructions,
/// of any family, through [`FlowHost::execute_nested`] (docs/DECISIONS.md "#63 FP-061 -
/// ContinuousHost and FlowHost seams and nested dispatch"); the other two instructions use only
/// the [`ContinuousHost`] seam.
///
/// # Errors
/// `Procedure("wrong instruction family: <OP> is not a continuous instruction")` for any other
/// op; the pinned procedure errors of each instruction; [`Interrupt::Pending`] and host errors
/// propagate unchanged.
pub fn execute_continuous_instruction<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    let result = dispatch(host, choices, ctx, instruction);
    let typed = host.reports_definition_errors();
    definition_errors(typed, Some(instruction.name()), result)
}

fn dispatch<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    match instruction {
        Instruction::CreateContinuousEffect {
            effects,
            duration,
            lock_affected_set,
        } => create_continuous(
            host,
            ctx,
            effects,
            duration,
            lock_affected_set.unwrap_or(true),
        ),
        Instruction::CreateDelayedTrigger {
            trigger,
            effect,
            targets,
            captures,
            one_shot,
            this_turn,
            duration,
            terms,
        } => create_delayed(
            host,
            ctx,
            trigger,
            effect,
            targets.as_deref(),
            captures.as_ref(),
            (
                *one_shot,
                *this_turn == Some(true),
                duration.as_ref(),
                terms.as_deref(),
            ),
        ),
        Instruction::ReflexiveTrigger {
            if_action_taken,
            payment,
            effect,
            targets,
            modes,
        } => {
            let mut ability = delayed_ability(&reflexive_placeholder(), effect, targets.as_deref());
            ability.modes = modes.as_deref().cloned();
            reflexive(
                host,
                choices,
                ctx,
                if_action_taken,
                payment.as_deref(),
                ability,
            )
        }
        other => Err(wrong_family("continuous", other.name())),
    }
}

// ---------------------------------------------------------------------------------------------
// CREATE_CONTINUOUS_EFFECT
// ---------------------------------------------------------------------------------------------

/// A host failure as an interrupt.
fn host_err(e: ChoiceError) -> Interrupt {
    Interrupt::Error(e)
}

/// The "for as long as" window of `duration` (CR 611.2b), or `None` for every other kind.
/// `starts` is whether the condition holds now; the duration cannot have ended before the
/// first application, because the effect is registered at once.
pub(crate) fn for_as_long_as_window<H: ContinuousHost>(
    host: &H,
    ctx: &EvalContext,
    hook: &ExpiryHook,
) -> Result<Option<ForAsLongAsWindow>, Interrupt> {
    let starts = match hook {
        ExpiryHook::WhilePredicateHolds(pred) => {
            eval_predicate_player(env(host), ctx, pred, ctx.controller).map_err(interp_err)?
        }
        ExpiryHook::SourceLeavesBattlefield(source) => host
            .object(*source)
            .is_some_and(|v| v.zone == Zone::Battlefield),
        ExpiryHook::PlayerStopsControlling { player, object } => host
            .object(*object)
            .is_some_and(|v| v.controller == Some(*player)),
        _ => return Ok(None),
    };
    Ok(Some(ForAsLongAsWindow {
        starts,
        ended_before_first_application: false,
        begins_again: false,
    }))
}

/// One non-CHAR part, ready to register.
enum PostPart {
    /// A PLAYER part (pass A, CR 613.10).
    Player(EffectId, PlayerPassEffect),
    /// A RULE part (pass B, CR 613.11).
    Rule(EffectId, RuleEffect),
}

/// CREATE_CONTINUOUS_EFFECT (CR 611.2a, 611.2b, 611.2c, 611.2d, 613.6, 613.7b): every part is
/// built first (values read once), then the CHAR group is registered all or nothing, then the
/// PLAYER and RULE parts in list order, then every registered id is handed to
/// `expire_effect` in ascending order.
fn create_continuous<H: ContinuousHost>(
    host: &mut H,
    ctx: &EvalContext,
    effects: &[StaticEffect],
    duration: &DurationAST,
    lock: bool,
) -> Result<(), Interrupt> {
    let hook = expiry_hook(host, ctx, duration)?;
    let window = for_as_long_as_window(host, ctx, &hook)?;
    // DECISIONS "#63 FP-061 - duration_already_ended handling": an "until" duration that already
    // ended makes the effect do nothing; "for as long as" kinds use the window instead.
    if window.is_none() && host.duration_already_ended(duration, ctx.source) {
        return Ok(());
    }
    // CR 613.7b: one timestamp per effect, shared by all of its parts.
    let ids: Vec<EffectId> = effects.iter().map(|_| host.next_effect_id()).collect();
    let timestamp = host.new_timestamp();
    let mut cast_linked = BTreeSet::new();
    let mut group: Vec<(EffectId, ContinuousEffect)> = Vec::new();
    let mut post: Vec<PostPart> = Vec::new();
    for (id, effect) in ids.iter().copied().zip(effects) {
        match effect {
            StaticEffect::Char(c) => {
                if let Some((power, toughness)) =
                    crate::layers::statics::double_stats(c).map_err(broken)?
                {
                    // CR 608.2h, 701.10b-c. Sample all current values before
                    // any part of the group changes a creature. Repeating
                    // the instruction later takes a new snapshot.
                    let DslAffected::Selector(selector) = &c.affected else {
                        return Err(broken("no selector for doubling"));
                    };
                    let mut first = Some(id);
                    for object in objects_of(host, ctx, selector)? {
                        let Some(view) = host.object(object) else {
                            continue;
                        };
                        if !view.characteristics.card_types.contains("Creature") {
                            continue;
                        }
                        let change = LayerModification::ModifyPt {
                            power: if power { view.power.unwrap_or(0) } else { 0 },
                            toughness: if toughness {
                                view.toughness.unwrap_or(0)
                            } else {
                                0
                            },
                        };
                        group.push((
                            first.take().unwrap_or_else(|| host.next_effect_id()),
                            ContinuousEffect {
                                source: ctx.source,
                                controller: ctx.controller,
                                timestamp,
                                layer: c.layer,
                                is_cda: false,
                                origin: EffectOrigin::Resolved,
                                affected: Affected::Objects(BTreeSet::from([object])),
                                modification: change,
                            },
                        ));
                    }
                    continue;
                }
                // CR 608.2h, 611.2c. Each object gets a number of its own, once.
                if crate::layers::statics::reads_affected(&c.modification) {
                    crate::layers::statics::affected_form(c).map_err(broken)?;
                    let DslAffected::Selector(selector) = &c.affected else {
                        return Err(broken("AFFECTED needs a selector in a resolving effect"));
                    };
                    let mut first = Some(id);
                    for object in objects_of(host, ctx, selector)? {
                        let Some(view) = host.object(object) else {
                            continue;
                        };
                        let one = crate::layers::statics::for_affected(
                            &c.modification,
                            Some((&*host, &view)),
                        )
                        .map_err(broken)?;
                        let mut own = ctx.clone();
                        own.bindings.insert(
                            crate::interp::AFFECTED_PLAYER.into(),
                            vec![crate::interp::Referent::Object(object)],
                        );
                        let modification = host
                            .compile_modification(c.layer, &one, &own)
                            .map_err(host_err)?;
                        group.push((
                            first.take().unwrap_or_else(|| host.next_effect_id()),
                            ContinuousEffect {
                                source: ctx.source,
                                controller: ctx.controller,
                                timestamp,
                                layer: c.layer,
                                is_cda: false,
                                origin: EffectOrigin::Resolved,
                                affected: Affected::Objects(BTreeSet::from([object])),
                                modification,
                            },
                        ));
                    }
                    continue;
                }
                // CR 611.2c, CR 613.6: the host's register_group locks a selector now.
                let affected = match &c.affected {
                    DslAffected::Selector(sel) => Affected::Selector(sel.clone()),
                    DslAffected::SameAsLayer(l) => Affected::SameAsLayer(*l),
                };
                let modification = if let Some(grant) =
                    crate::layers::statics::cast_linked_grant(c).map_err(broken)?
                {
                    cast_linked.insert(id);
                    host.compile_modification(c.layer, &grant, ctx)
                        .map_err(host_err)?
                } else if c.modification.op == Modification::REPLACE_TEXT_WORD {
                    compile_text_effect(c)
                        .map_err(|e| broken(format!("registering a continuous effect: {e}")))?
                } else {
                    host.compile_modification(c.layer, &c.modification, ctx)
                        .map_err(host_err)?
                };
                group.push((
                    id,
                    ContinuousEffect {
                        source: ctx.source,
                        controller: ctx.controller,
                        timestamp,
                        layer: c.layer,
                        is_cda: c.is_cda.unwrap_or(false),
                        origin: EffectOrigin::Resolved,
                        affected,
                        modification,
                    },
                ));
            }
            StaticEffect::Player(pe) => {
                // CR 611.2c: each part is decided independently; a locked PLAYER part names
                // the players affected now.
                let affected = if lock {
                    let set: BTreeSet<PlayerId> =
                        players_of(host, ctx, &pe.affected)?.into_iter().collect();
                    PlayerAffected::Fixed(set)
                } else {
                    PlayerAffected::Selector(pe.affected.clone())
                };
                post.push(PostPart::Player(
                    id,
                    PlayerPassEffect {
                        source: ctx.source,
                        controller: ctx.controller,
                        timestamp,
                        origin: EffectOrigin::Resolved,
                        affected,
                        modification: pe.modification.clone(),
                    },
                ));
            }
            StaticEffect::Rule(rm) => {
                // CR 611.2c: a rules-modifying part is never locked.
                let players = host.rule_effect_players(ctx, rm).map_err(host_err)?;
                let mut modification = rm.clone();
                if duration.starts_later()
                    && let ExpiryHook::CleanupOfNextTurnOf { player, after_turn } = &hook
                {
                    modification.params.insert(
                        FROM_TURN.into(),
                        serde_json::json!([player.get(), after_turn]),
                    );
                }
                post.push(PostPart::Rule(
                    id,
                    RuleEffect {
                        source: ctx.source,
                        controller: ctx.controller,
                        timestamp,
                        origin: EffectOrigin::Resolved,
                        players,
                        modification,
                    },
                ));
            }
        }
    }
    let mut registered: Vec<EffectId> = Vec::new();
    if group.is_empty() {
        // CR 611.2b: a "for as long as" duration that never starts makes the effect do nothing.
        if window.is_some_and(|w| !w.starts) {
            return Ok(());
        }
    } else {
        let group_ids: Vec<EffectId> = group.iter().map(|(id, _)| *id).collect();
        // CR 611.2b: Ok(false) means the effect does nothing; nothing else is registered.
        if !host.register_layer_group(group, window).map_err(host_err)? {
            return Ok(());
        }
        registered.extend(group_ids);
    }
    for part in post {
        match part {
            PostPart::Player(id, e) => {
                host.register_player_effect(id, e).map_err(host_err)?;
                registered.push(id);
            }
            PostPart::Rule(id, e) => {
                host.register_rule_effect(id, e).map_err(host_err)?;
                registered.push(id);
            }
        }
    }
    // CR 611.2a: each registered part ends when the duration ends (PERMANENT and PERPETUAL
    // never do; the host's hook is `Never`).
    registered.sort_unstable();
    for id in registered {
        host.expire_effect(id, duration).map_err(host_err)?;
        if cast_linked.contains(&id)
            && let Some(source) = ctx.source
        {
            host.expire_on_source_cast(id, source).map_err(host_err)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// CREATE_DELAYED_TRIGGER and REFLEXIVE_TRIGGER
// ---------------------------------------------------------------------------------------------

/// The ability a delayed or reflexive trigger carries: base id `delayed`, the given trigger
/// and effect, plus its own slots. Target choices are made on placement,
/// independent of the spell or ability that installed this trigger.
fn delayed_ability(
    trigger: &Trigger,
    effect: &[Instruction],
    targets: Option<&[TargetSlotAST]>,
) -> TriggeredAbilityAST {
    TriggeredAbilityAST {
        base: AbilityBase::new("delayed"),
        trigger: trigger.clone(),
        intervening_if: None,
        optional: None,
        limit: None,
        targets: targets.map(<[TargetSlotAST]>::to_vec),
        modes: None,
        effect: effect.to_vec(),
    }
}

/// The numbers that are read from what the current resolution did.
const LIVE_NUMBERS: [&str; 3] = [
    "resolution.lifeLostThisWay",
    "resolution.excessDamage",
    "resolution.excessDamage.creature",
];

/// CREATE_DELAYED_TRIGGER (CR 603.7, 603.7a, 603.7b, 603.7c, 603.7d, 603.7e): the captured
/// objects and players are fixed now, objects by their current ids, and never re-resolved
/// (CR 603.7c, CR 400.7). Capture naming: the first one under `name`, the k-th (k >= 1) under
/// `name#k`, players after objects and by ascending id (DECISIONS "#63 FP-061 - Delayed-trigger
/// capture naming" and "#407").
/// CR 603.7c, 608.2h. A word chosen for the source is, in a delayed trigger, what it is as the
/// trigger is created: the source can leave, or get another choice, before the event.
fn fix_chosen_words<H: ContinuousHost>(
    host: &H,
    source: ObjectId,
    ability: TriggeredAbilityAST,
) -> TriggeredAbilityAST {
    use serde_json::Value;
    fn fix(node: &mut Value, word: &dyn Fn(&str) -> Option<String>) -> bool {
        match node {
            Value::Object(fields) => {
                let key = fields.get("textToken").and_then(Value::as_str);
                if let Some(now) = key.filter(|_| fields.len() == 1).and_then(word) {
                    *node = serde_json::json!({"name": now});
                    return true;
                }
                let parts = fields.values_mut();
                parts.fold(false, |fixed, part| fix(part, word) | fixed)
            }
            Value::Array(parts) => {
                let parts = parts.iter_mut();
                parts.fold(false, |fixed, part| fix(part, word) | fixed)
            }
            _ => false,
        }
    }
    let word = |key: &str| {
        let chosen = key.starts_with("chosen");
        chosen.then(|| env(host).text_token_value(source, key))?
    };
    let Ok(mut node) = serde_json::to_value(&ability) else {
        return ability;
    };
    if !fix(&mut node, &word) {
        return ability;
    }
    serde_json::from_value(node).unwrap_or(ability)
}

fn create_delayed<H: ContinuousHost>(
    host: &mut H,
    ctx: &EvalContext,
    trigger: &Trigger,
    effect: &[Instruction],
    targets: Option<&[TargetSlotAST]>,
    captures: Option<&BTreeMap<String, ObjectSelectorAST>>,
    (one_shot, this_turn, duration, terms): (
        bool,
        bool,
        Option<&DurationAST>,
        Option<&fineprint_dsl::effect::DelayedTerms>,
    ),
) -> Result<(), Interrupt> {
    // CR 603.7d, CR 603.7e: the source of the creating spell or ability.
    let source = ctx
        .source
        .ok_or_else(|| broken("CREATE_DELAYED_TRIGGER needs a source"))?;
    let mut captured = BTreeMap::new();
    for (name, sel) in captures.into_iter().flatten() {
        // CR 400.7f. An Aura that went to the graveyard with what it enchanted is the card there.
        if *sel == ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
            && let Some([Referent::Object(aura)]) = ctx
                .bindings
                .get(crate::interp::AURA_CARD)
                .map(Vec::as_slice)
        {
            captured.insert(name.clone(), EventField::Object(*aura));
            continue;
        }
        let mut objects = objects_of(host, ctx, sel)?;
        objects.sort_unstable();
        let mut players = BTreeSet::new();
        // CR 603.7c, CR 608.2h: an object that has gone stays the one referred to, for its last
        // known information. Those that are still there come first.
        if let ObjectSelectorAST::Ref(r) = sel {
            let named = resolve_reference(env(host), ctx, r).map_err(interp_err)?;
            let gone: BTreeSet<ObjectId> = named
                .ignored
                .into_iter()
                .filter_map(|i| match i {
                    Ignored::Gone(Referent::Object(id)) if host.lki(id).is_some() => Some(id),
                    _ => None,
                })
                .collect();
            objects.extend(gone);
            players.extend(named.items.into_iter().filter_map(|r| match r {
                Referent::Player(p) => Some(p),
                Referent::Object(_) => None,
            }));
        }
        let objects = objects.into_iter().map(EventField::Object);
        let players = players.into_iter().map(EventField::Player);
        for (k, value) in objects.chain(players).enumerate() {
            let key = if k == 0 {
                name.clone()
            } else {
                format!("{name}#{k}")
            };
            captured.insert(key, value);
        }
    }
    if let Some(lifetime) = duration {
        captured.insert(
            crate::triggers::TURN_SCOPE.into(),
            EventField::Value(fineprint_dsl::ability::FilterValue::Name(
                lifetime.kind().into(),
            )),
        );
        if let DurationAST::UntilEndOfNextTurnOf { player, .. }
        | DurationAST::UntilNextTurnOf { player } = lifetime
        {
            let player = first_player(host, ctx, player)?
                .ok_or_else(|| broken("the turn of a duration names no player"))?;
            captured.insert(
                crate::triggers::TURN_PLAYER.into(),
                EventField::Player(player),
            );
        }
    } else if this_turn {
        captured.insert(
            crate::triggers::TURN_SCOPE.into(),
            EventField::Value(fineprint_dsl::ability::FilterValue::Bool(true)),
        );
    }
    let mut ability = fix_chosen_words(host, source, delayed_ability(trigger, effect, targets));
    // CR 603.7c, 608.2h. A number of this resolution is what it is now, also if the trigger
    // resolves much later. Without such a number the trigger keeps its recorded form.
    if let Ok(text) = serde_json::to_string(&ability)
        && text.contains(crate::triggers::RESOLUTION_NUMBER)
    {
        let names = |key: &str| text.contains(&format!("\"{key}\""));
        capture_numbers(ctx, &names, &mut captured);
        for key in text.split('"') {
            if key.starts_with(crate::interp::COUNTERS_PUT) {
                let n = value_of(host, ctx, &ValueExpressionAST::Memory(key.to_owned()))?;
                let n = fineprint_dsl::ability::FilterValue::Int(n);
                captured.insert(key.to_owned(), EventField::Value(n));
            }
        }
        for key in LIVE_NUMBERS {
            if names(key) {
                let n = value_of(host, ctx, &ValueExpressionAST::Memory(key.into()))?;
                let n = fineprint_dsl::ability::FilterValue::Int(n);
                captured.insert(key.into(), EventField::Value(n));
            }
        }
    }
    // CR 603.7c. A trigger at a step has no amount of its own: it keeps the amount of the event that
    // this instruction follows.
    if matches!(trigger, Trigger::PhaseStep { .. })
        && let Some(crate::interp::ChosenValue::Number(n)) =
            ctx.chosen.get(crate::triggers::EVENT_AMOUNT)
        && serde_json::to_string(&ability).is_ok_and(|text| text.contains("event.amount"))
    {
        captured.insert(
            crate::triggers::EVENT_AMOUNT.to_owned(),
            EventField::Value(fineprint_dsl::ability::FilterValue::Int(*n)),
        );
    }
    let mut controllers = vec![ctx.controller];
    let mut others: &[Trigger] = &[];
    if let Some(terms) = terms {
        others = terms.or_triggers.as_deref().unwrap_or_default();
        use fineprint_dsl::ability::{ActivationLimit, FilterValue};
        let flag = || EventField::Value(FilterValue::Bool(true));
        ability.intervening_if.clone_from(&terms.intervening_if);
        if let Some(uses) = terms.uses {
            ability.limit = Some(ActivationLimit {
                group: None,
                per_turn: None,
                per_game: Some(uses),
            });
            captured.insert(crate::triggers::LIMITED_USES.into(), flag());
        }
        if let Some(player) = &terms.player {
            controllers = crate::interp::resolve_players(env(host), ctx, player)
                .map_err(interp_err)?
                .items;
        }
        if terms.not_this_turn == Some(true) {
            let turn = i64::try_from(env(host).turn_number()).unwrap_or(i64::MAX);
            captured.insert(
                crate::triggers::AFTER_TURN.into(),
                EventField::Value(FilterValue::Int(turn)),
            );
        }
        if terms.boon == Some(true) {
            captured.insert(crate::triggers::BOON.into(), flag());
        }
    }
    // CR 603.7a: it exists (and can trigger) only from now on; the host's store owns that.
    for controller in controllers {
        for (i, event) in std::iter::once(trigger).chain(others).enumerate() {
            let (mut ability, mut captured) = (ability.clone(), captured.clone());
            ability.trigger = event.clone();
            // The words of this trigger and of the terms are settled as well.
            ability = fix_chosen_words(host, source, ability);
            if !others.is_empty() {
                let place = i64::try_from(i).unwrap_or(i64::MAX);
                captured.insert(
                    crate::triggers::ONE_OF.into(),
                    EventField::Value(fineprint_dsl::ability::FilterValue::Int(place)),
                );
            }
            host.register_delayed_trigger(source, controller, ability, captured, one_shot)
                .map_err(host_err)?;
        }
    }
    Ok(())
}

/// The placeholder trigger of a reflexive ability: a state trigger on `0 EQ 0` (always true).
/// It is never matched; the occurrences are counted by the host (DECISIONS "#63 FP-061 -
/// Reflexive trigger placeholder and repeated_payment").
fn reflexive_placeholder() -> Trigger {
    Trigger::State(PredicateAST::Compare {
        cmp: Cmp::Eq,
        lhs: Box::new(ValueExpressionAST::Literal(0)),
        rhs: Box::new(ValueExpressionAST::Literal(0)),
    })
}

/// One reflexive trigger of `source` for something that has already happened (CR 603.12), with
/// the object it refers to as `$copied` and the player as `$player`.
pub(crate) fn reflexive_on(
    source: ObjectId,
    controller: PlayerId,
    effect: &[Instruction],
    object: ObjectId,
    player: Option<PlayerId>,
) -> Vec<PendingTrigger> {
    let ability = delayed_ability(&reflexive_placeholder(), effect, None);
    let mut captured = BTreeMap::from([("$copied".to_owned(), EventField::Object(object))]);
    captured.extend(player.map(|p| ("$player".to_owned(), EventField::Player(p))));
    reflexive_triggers(source, controller, &ability, captured, 1, false)
}

/// CR 603.12, 608.2h. Captures every other variable and every number of this resolution that the
/// reflexive `ability` names: "target creature card exiled this way", "the number of cards discarded
/// this way". A group is kept whole, also when it is empty.
fn capture_named(
    ctx: &EvalContext,
    ability: &fineprint_dsl::ability::TriggeredAbilityAST,
    captured: &mut BTreeMap<String, EventField>,
) {
    let Ok(text) = serde_json::to_string(ability) else {
        return;
    };
    let names = |key: &str| text.contains(&format!("\"{key}\""));
    for (key, items) in &ctx.bindings {
        if captured.contains_key(key) || !names(key) {
            continue;
        }
        let objects: Option<Vec<ObjectId>> = items
            .iter()
            .map(|item| match item {
                Referent::Object(o) => Some(*o),
                Referent::Player(_) => None,
            })
            .collect();
        match (objects, items.as_slice()) {
            (Some(ids), [Referent::Object(o)]) if ids.len() == 1 => {
                captured.insert(key.clone(), EventField::Object(*o));
            }
            (Some(ids), _) => {
                captured.insert(key.clone(), EventField::Objects(ids));
            }
            // The later ones of a group with players have names of their own, as in a delayed
            // trigger.
            (None, _) => {
                for (k, item) in items.iter().enumerate() {
                    let name = if k == 0 {
                        key.clone()
                    } else {
                        format!("{key}#{k}")
                    };
                    let field = match item {
                        Referent::Object(o) => EventField::Object(*o),
                        Referent::Player(p) => EventField::Player(*p),
                    };
                    captured.insert(name, field);
                }
            }
        }
    }
    capture_numbers(ctx, &names, captured);
}

/// CR 608.2h. Captures every number of this resolution that `names` accepts.
fn capture_numbers(
    ctx: &EvalContext,
    names: &impl Fn(&str) -> bool,
    captured: &mut BTreeMap<String, EventField>,
) {
    for (key, value) in &ctx.chosen {
        if let crate::interp::ChosenValue::Number(n) = value
            && key.starts_with(crate::triggers::RESOLUTION_NUMBER)
            && names(key)
        {
            captured.insert(
                key.clone(),
                EventField::Value(fineprint_dsl::ability::FilterValue::Int(*n)),
            );
        }
    }
}

/// REFLEXIVE_TRIGGER (CR 603.12, CR 603.12a): runs `ifActionTaken` in order through
/// [`FlowHost::execute_nested`], counts how many times the
/// action happened, and queues one reflexive trigger per occurrence (`repeated_payment` is
/// always false: the DSL has no multiple-payment form).
fn reflexive<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    if_action_taken: &[Instruction],
    payment: Option<&[fineprint_dsl::ability::CostAST]>,
    ability: TriggeredAbilityAST,
) -> Result<(), Interrupt> {
    // CR 603.12 follows CR 603.7d-e for the source and controller.
    let source = ctx
        .source
        .ok_or_else(|| broken("REFLEXIVE_TRIGGER needs a source"))?;
    let n = if let Some(cost) = payment {
        // CR 118.12, 603.12. One accepted payment creates one trigger,
        // independent of how many mana abilities or cost events it needed.
        if cost.is_empty() || !if_action_taken.is_empty() {
            return Err(broken("invalid reflexive payment"));
        }
        u32::from(host.pay_unless_cost(choices, ctx.controller, cost, Some(source))?)
    } else {
        let mark = host.event_mark();
        // CR 608.2c: in the order written.
        for instruction in if_action_taken {
            host.execute_nested(choices, ctx, instruction)?;
        }
        host.action_occurrences_since(mark, if_action_taken)
    };
    // CR 603.12a: once per occurrence.
    // A payment does not introduce a new object antecedent. Preserve
    // the outer event's identities under their lexical names, without
    // reusing target slots or leaking unrelated choices into this trigger.
    // After a described action they are captured only if the new trigger names them, so that a
    // trigger that doesn't keeps its recorded form.
    let named = |key: &str| {
        payment.is_some()
            || serde_json::to_string(&ability)
                .is_ok_and(|text| text.contains(&format!("\"{key}\"")))
    };
    let mut captured = BTreeMap::new();
    if n > 0 {
        // CR 603.12. The amount that the event before it was about.
        if serde_json::to_string(&ability).is_ok_and(|text| text.contains("event.amount"))
            && let Some(crate::interp::ChosenValue::Number(n)) =
                ctx.chosen.get(crate::triggers::EVENT_AMOUNT)
        {
            captured.insert(
                crate::triggers::EVENT_AMOUNT.to_owned(),
                EventField::Value(fineprint_dsl::ability::FilterValue::Int(*n)),
            );
        }
        for key in [
            "$triggerSubject",
            "$eventPlayer",
            "$eventDefender",
            "$damageSource",
            "$damageRecipient",
        ] {
            if !named(key) {
                continue;
            }
            if let Some([item]) = ctx.bindings.get(key).map(Vec::as_slice) {
                let field = match item {
                    Referent::Object(o) => EventField::Object(*o),
                    Referent::Player(p) => EventField::Player(*p),
                };
                captured.insert(key.to_owned(), field);
            }
        }
        capture_named(ctx, &ability, &mut captured);
    }
    let pending = reflexive_triggers(source, ctx.controller, &ability, captured, n, false);
    if !pending.is_empty() {
        host.queue_triggers(pending).map_err(host_err)?;
    }
    Ok(())
}
