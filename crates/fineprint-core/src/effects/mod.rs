// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Effect instructions (REQ-DSL-010, REQ-DSL-011, SRS §14.4.5, §14.4.6): card-agnostic
//! implementations of the DSL [`Instruction`]s a resolving spell or ability runs.
//!
//! **Host seam.** The real game state has no environment yet (the integration unit builds it),
//! so every instruction runs over an [`EffectHost`]: an [`InterpEnv`] (the interpreter's read
//! view) plus the few game operations an effect needs. The host's [`EffectHost::emit`] is the
//! ONLY way an instruction changes the game: it runs the replacement and prevention bus
//! ([`crate::replacement::process_batch`]) over one batch of simultaneous events, so every
//! replacement and prevention effect sees every event an instruction emits (REQ-EVENT-001,
//! CR 614.1, CR 614.6). The integration unit implements the trait on the real state and calls
//! [`execute_zone_instruction`] / [`execute_damage_instruction`] from
//! `ResolveState::execute_instruction`. The counter and token families need a few more reads
//! and bookkeeping calls, the [`TokenHost`] seam (an [`EffectHost`] extension).
//!
//! **Families.** [`execute_zone_instruction`] runs the zone family (DRAW, MILL, DISCARD, MOVE,
//! SEARCH_LIBRARY, SHUFFLE, REVEAL, LOOK_AT, PUT_ON_TOP_OR_BOTTOM, EXILE_UNTIL,
//! PLAY_PERMISSION_GRANT); [`execute_damage_instruction`] runs the damage, life and removal
//! family (DEAL_DAMAGE, FIGHT, BITE, GAIN_LIFE, LOSE_LIFE, SET_LIFE, PREVENT, DESTROY,
//! SACRIFICE, REGENERATE, COUNTER_SPELL); [`execute_counter_instruction`] runs the counter
//! family (PUT_COUNTERS, REMOVE_COUNTERS, MOVE_COUNTERS, PROLIFERATE), with
//! [`ensure_counter_rules`] (shield, stun and finality counters) and [`resolve_rad_counters`]
//! (the rad-counter trigger); [`execute_token_instruction`] runs the token family
//! (CREATE_TOKEN, CREATE_PREDEFINED_TOKEN, CREATE_COPY_TOKEN, POPULATE, AMASS, INCUBATE).
//! [`execute_state_instruction`] runs the state and designations family (TAP_OR_UNTAP,
//! TRANSFORM, CONVERT, TURN_FACE_UP/DOWN, PHASE_OUT, ATTACH, GAIN_CONTROL, EXCHANGE_CONTROL,
//! GOAD, MELD, MUTATE_MERGE, MANIFEST, CLOAK, EXPLORE, CONNIVE, DISCOVER, BLIGHT, WATERBEND)
//! over the [`StateHost`] seam (a [`TokenHost`] extension) for the changes that have no
//! `GameEvent`.
//! [`execute_continuous_instruction`] runs the continuous-effect family
//! (CREATE_CONTINUOUS_EFFECT, CREATE_DELAYED_TRIGGER, REFLEXIVE_TRIGGER) over the
//! [`ContinuousHost`] seam (a [`StateHost`] extension: the layer and post-layer registries, the
//! delayed-trigger store and the trigger queue; the entry point takes a [`FlowHost`] so that
//! REFLEXIVE_TRIGGER can run its nested actions), with the duration table [`expiry_hook`] /
//! [`hook_expires`]; [`execute_flow_instruction`] runs the control-flow family (IF, FOR_EACH,
//! REPEAT, REPEAT_WHILE, MAY, UNLESS, CHOOSE_MODE, VOTE, REMEMBER) over the [`FlowHost`] seam (a
//! [`ContinuousHost`] extension that runs nested instructions and writes Memory or the Linked
//! Store).
//!
//! **Choices (CR 608.2d).** Every decision follows the instruction's [`ChoiceSpec`] (or the
//! default stated per instruction when the spec is absent) through
//! [`generate_request`](crate::choice::generate_request); a `random` spec draws from
//! [`EffectHost::random_below`] (the state's PRNG, R3) and never asks. Choices are asked while
//! the effect is applied, before the instruction emits its events wherever the instruction
//! allows it, so a suspended run re-runs identically from the base state with the recorded
//! answers (the [`ChoiceSession`](crate::choice::ChoiceSession) contract).
//!
//! **Impossible parts (CR 101.3, CR 609.3).** A part that is impossible (a player or object that
//! is gone, a count larger than a zone) is ignored and the rest is done. Information is read
//! once, when the instruction is applied (CR 608.2h).
//!
//! **Determinism (REQ-CORE-006).** Integer arithmetic only, ordered containers only, ascending
//! id order for objects and APNAP order (CR 101.4) for players. Nothing branches on a card
//! (R4). Hidden information is exposed only through [`Knowledge`] (REQ-CORE-004, R12).

#![deny(missing_docs)]

mod continuous;
mod counters;
mod damage;
mod describe;
mod flow;
mod state;
mod tokens;
mod zones;

#[cfg(test)]
mod continuous_tests;
#[cfg(test)]
mod counters_tests;
#[cfg(test)]
mod damage_tests;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod tokens_tests;
#[cfg(test)]
mod zones_tests;

pub use continuous::{
    ContinuousHost, ExpiryHook, TurnEvent, execute_continuous_instruction, expiry_hook,
    hook_expires,
};
pub(crate) use continuous::{FROM_TURN, for_as_long_as_window, reflexive_on};
pub(crate) use counters::{announced_counters, move_kinds};
pub use counters::{ensure_counter_rules, execute_counter_instruction, resolve_rad_counters};
pub(crate) use damage::announced_damage;
pub(crate) use damage::subject_parts;
pub use damage::{REGENERATION_SHIELD, execute_damage_instruction};
pub(crate) use flow::MAX_REPEAT;
pub use flow::{FlowHost, Remembered, VoteChoice, execute_flow_instruction};
pub(crate) use flow::{ask_yes_no, choose_word, coin_side, roll_one, shuffled_next};
pub use state::{DoubleFaced, KeywordAction, StateHost, execute_state_instruction};
#[cfg(test)]
pub(crate) use tokens::inline_spec;
pub use tokens::{
    TokenEntry, TokenFaceSpec, TokenHost, TokenSpec, execute_token_instruction,
    token_spec_from_vocabulary,
};
pub(crate) use tokens::{
    check_modifiers, chosen_qualities, copy_exceptions, copy_originals, freeze_size,
    inline_template, value_exceptions,
};
pub use zones::execute_zone_instruction;
pub(crate) use zones::{ask_top_order, choose_evidence};

use std::collections::BTreeSet;

use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::DurationAST;
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, ReferenceAST, ValueExpressionAST, Zone,
};

use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceReason, ChoiceResponse, ChoiceTarget, DefinitionError,
    Generated, Interrupt, ResolvedCandidates, ResolvedChoice, ResolvedDivision, WorkLimit,
    WorkLimitKind, generate_request,
};
use crate::events::EventBatch;
use crate::interp::{
    EvalContext, InterpEnv, InterpError, eval_value, resolve_players, select_objects,
};
use crate::knowledge::{Knowledge, KnowledgeError};
use crate::replacement::{BusReport, ReplacementRegistry};
use crate::zones::{ZoneKind, Zones};

/// A permission to play an object, recorded by `PLAY_PERMISSION_GRANT` (REQ-DSL-010; CR 601.3,
/// CR 609.4, CR 611.2a, CR 701.18b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayPermission {
    /// The object (current id) that may be played.
    pub object: ObjectId,
    /// Who may play it.
    pub who: PlayerId,
    /// The "as though ..." text of `PLAY_PERMISSION_GRANT.alsoAs`, unchanged.
    pub also_as: Option<String>,
    /// CR 614.1a. A spell cast via this grant goes to exile instead of a graveyard.
    pub exile_on_graveyard: bool,
    /// The granting source, if any.
    pub source: Option<ObjectId>,
    /// The controller of the granting ability.
    pub granted_by: PlayerId,
    /// CR 601.3. For a permission to play only some of several objects, the number of that
    /// permission and how many of its objects may still be played.
    pub limit: Option<(u64, u32)>,
    /// The next permission of this kind from the same source ends this one.
    pub until_next_grant: bool,
    /// CR 614.1c. A permanent played with this permission enters tapped.
    pub enters_tapped: bool,
    /// CR 601.3. A condition about the player of the permission, tested whenever it is used.
    pub only_if: Option<fineprint_dsl::expr::PredicateAST>,
}

crate::rename::rename_ids!(PlayPermission { object, source } keep { who, also_as, exile_on_graveyard, granted_by, limit, until_next_grant, enters_tapped, only_if });

/// A return an `EXILE_UNTIL` instruction scheduled (REQ-DSL-010; CR 610.3, CR 610.3c).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExileReturn {
    /// The object's NEW id in exile (CR 400.7).
    pub object: ObjectId,
    /// Its owner.
    pub owner: PlayerId,
    /// The kind of zone it left (where it returns).
    pub return_to: ZoneKind,
    /// The source whose effect exiled it.
    pub source: Option<ObjectId>,
    /// Whether it was exiled face down.
    pub face_down: bool,
}

crate::rename::rename_ids!(ExileReturn { object, source } keep { owner, return_to, face_down });

/// A static "can't" effect the host knows about (CR 101.2: the "can't" effect takes
/// precedence).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Prohibited {
    /// The player can't gain life (CR 119.7).
    GainLife(PlayerId),
    /// The player can't lose life (CR 119.8).
    LoseLife(PlayerId),
    /// The player can't draw cards.
    Draw(PlayerId),
    /// The permanent can't be sacrificed.
    Sacrifice(ObjectId),
    /// What is resolving can't make the player discard cards.
    Discard(PlayerId),
    /// The spell can't be countered (CR 113.6g).
    Counter(ObjectId),
    /// The permanent can't be regenerated (CR 701.19c).
    Regenerate(ObjectId),
    /// The permanent can't be destroyed: indestructible (CR 702.12b).
    Destroy(ObjectId),
}

/// The game as the effect instructions see and change it (REQ-DSL-010, REQ-EVENT-001).
///
/// The integration unit implements it on the real game state; tests implement it over the real
/// components with a synthetic card table. Every read is a pure function of the host's state;
/// [`EffectHost::emit`] is the only way an instruction changes the game, apart from the
/// bookkeeping calls below (knowledge, registry, permissions, scheduled returns).
pub trait EffectHost: InterpEnv {
    /// Observes a keyword action that has no event of its own: who did it, or whose creature did,
    /// and that creature. All of `deeds` happened at once.
    ///
    /// # Errors
    /// Trigger detection failures of a live match.
    fn note_deeds(
        &mut self,
        _kind: fineprint_dsl::ability::EventKind,
        _deeds: &[(PlayerId, Option<ObjectId>)],
    ) -> Result<(), Interrupt> {
        Ok(())
    }
    /// Notes how much life the running LOSE_LIFE instruction made players lose, for
    /// [`InterpEnv::life_lost_this_way`].
    fn record_life_lost(&mut self, _amount: i64) {}
    /// CR 407.2. Puts a card of a library into the ante, if this game has one.
    fn ante_card(&mut self, _card: ObjectId) -> Result<(), Interrupt> {
        Err(unsupported("MOVE to ANTE"))
    }
    /// Notes how much excess damage the running DEAL_DAMAGE instruction deals elsewhere.
    fn record_excess_moved(&mut self, _amount: i64) {}
    /// How much of `amount` damage from `source` to the permanent `target` would be excess damage.
    /// `None` for a host that can't tell.
    fn excess_of(&self, _source: ObjectId, _target: ObjectId, _amount: i64) -> Option<i64> {
        None
    }
    /// CR 101.2, 701.23. Whether the player can't search libraries.
    fn cant_search(&self, _player: PlayerId) -> bool {
        false
    }
    /// CR 101.2, 701.23. Who makes the choices of `searcher` while that player searches a library,
    /// if an effect names somebody else.
    fn search_master(&self, _searcher: PlayerId) -> Option<PlayerId> {
        None
    }
    /// CR 614.1a. How many of the top cards of a library `searcher` searches instead of all of it.
    fn search_depth(&self, _searcher: PlayerId) -> Option<usize> {
        None
    }
    /// CR 303.4, 608.2h. Whether the card `_aura` is an Aura that could enchant `_host`, as it is or
    /// as it last existed on the battlefield.
    fn aura_could_go_on(&self, _aura: ObjectId, _host: ObjectId) -> bool {
        false
    }
    /// Whether a search may find this card: an Aura that must enter attached to a given host has
    /// to be able to enchant it.
    fn may_be_found(&self, _card: ObjectId) -> bool {
        true
    }
    /// CR 122.5. Whether the destination can receive this counter
    /// before moving it. Hosts without placement restrictions allow it.
    fn can_put_counter(&self, _object: ObjectId, _kind: &str) -> bool {
        true
    }
    /// CR 609.7a. Sources referred to by waiting effects or stack objects,
    /// beyond the public permanents, spells and face-up command objects.
    fn referenced_damage_sources(&self) -> Vec<ObjectId> {
        Vec::new()
    }
    /// Whether `player` gains life rather than lose it from rad counters (CR 614.1a).
    fn radiation_gives_life(&self, _player: PlayerId) -> bool {
        false
    }
    /// Whether it is `player`'s turn, before its first combat phase.
    fn combat_ahead(&self, _player: PlayerId) -> bool {
        false
    }

    /// Whether the damage bus checks live prevention groups before each batch.
    fn supports_live_prevention(&self) -> bool {
        false
    }
    /// The zones (omniscient; never shown to a client, R12).
    fn zones(&self) -> &Zones;
    /// The knowledge state (omniscient).
    fn knowledge(&self) -> &Knowledge;
    /// The knowledge state, writable (reveal, look at, search).
    fn knowledge_mut(&mut self) -> &mut Knowledge;
    /// Publish the object explicitly revealed during a library search.
    /// A host without a public event stream needs only the knowledge change.
    fn announce_search_reveal(&mut self, _object: ObjectId) {}
    /// CR 701.23. The searcher need not own the library. Never
    /// export the found cards or their number on this event.
    fn searched_library(&mut self, _searcher: PlayerId, _owner: PlayerId) -> Result<(), Interrupt> {
        Ok(())
    }
    /// The ONLY way to change the game: the host runs `replacement::process_batch` (sba = false) on its own
    /// EventContext and registry, then refreshes whatever InterpEnv reads. Interrupt::Pending propagates.
    ///
    /// # Errors
    /// [`Interrupt::Pending`] when a replacement choice is needed, [`Interrupt::Error`] on a
    /// failure (nothing changed).
    fn emit(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt>;
    /// Submit one batch of damage that cannot be prevented (CR 615.12).
    /// Existing prevention effects still apply their other instructions.
    ///
    /// # Errors
    /// Returns an interrupt if unsupported or the batch cannot be applied.
    fn emit_unpreventable(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        Err(unsupported("unpreventable damage"))
    }
    /// Asked before `more` new objects are prepared for one instruction. A live match counts the
    /// objects a resolution creates; other hosts have no limit.
    ///
    /// # Errors
    /// [`ChoiceError::WorkLimit`] if they would be too many (nothing changed).
    fn reserve_objects(&self, _more: usize) -> Result<(), Interrupt> {
        Ok(())
    }
    /// How many cards `player` draws when an instruction says `count`, once the replacements of
    /// drawing "one or more cards" have applied to the whole instruction (CR 121.2, CR 614.11).
    fn cards_to_draw(&mut self, _player: PlayerId, count: usize) -> usize {
        count
    }
    /// Whether the cards that `searcher` just found in their own library were exiled instead of
    /// being found.
    ///
    /// # Errors
    /// A choice or a failure of the exile.
    fn exile_found(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _searcher: PlayerId,
        _found: &[ObjectId],
    ) -> Result<bool, Interrupt> {
        Ok(false)
    }
    /// Whether something else happens instead of the whole instruction by which `player` would draw
    /// `n` cards. It has happened then.
    ///
    /// # Errors
    /// A choice or a failure of what happens instead.
    fn whole_draw_replaced(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _player: PlayerId,
        _n: usize,
    ) -> Result<bool, Interrupt> {
        Ok(false)
    }
    /// The same for the cards of a mill instruction (CR 614.1a, 701.17a).
    fn cards_to_mill(&mut self, _player: PlayerId, count: usize) -> usize {
        count
    }
    /// Whether a replacement effect could apply to a draw of `player` (CR 121.6) while an
    /// instruction draws many cards, whatever its condition is now.
    fn draw_could_be_replaced(&mut self, player: PlayerId) -> bool {
        self.registry_mut().replaces_draws_of(player)
    }
    /// The replacement and prevention registry the host's bus reads.
    fn registry_mut(&mut self) -> &mut ReplacementRegistry;
    /// A fresh effect id: ascending and deterministic.
    fn next_effect_id(&mut self) -> EffectId;
    /// A draw from the state's PRNG (R3): `0 <= result < n`, for `n >= 1`.
    fn random_below(&mut self, n: u64) -> u64;
    /// Shuffles `player`'s library: a PRNG permutation plus `Knowledge::shuffle_library`; works
    /// on a library of 0 or 1 cards (CR 701.24a, CR 701.24e).
    ///
    /// # Errors
    /// A host failure.
    fn shuffle_library(&mut self, player: PlayerId) -> Result<(), ChoiceError>;
    /// Shuffle the library except the found cards, then put those cards
    /// on top in the chosen order, without changing object IDs (CR 701.24b).
    ///
    /// # Errors
    /// A host that cannot exclude cards must refuse a nonempty selection.
    fn shuffle_except_top(
        &mut self,
        player: PlayerId,
        found: &[ObjectId],
    ) -> Result<(), ChoiceError> {
        if found.is_empty() {
            return self.shuffle_library(player);
        }
        Err(ChoiceError::Procedure(
            "cannot exclude found cards from shuffle".into(),
        ))
    }
    /// CR 614.1a. Which of `_spells` an effect controlled by `_player` still counters, after the
    /// rules that make something else happen to them.
    ///
    /// # Errors
    /// A pending choice, or a rule that can't be carried out.
    fn replace_countering(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _player: PlayerId,
        spells: Vec<ObjectId>,
    ) -> Result<Vec<ObjectId>, Interrupt> {
        Ok(spells)
    }
    /// Whether a static "can't" effect forbids `what` (CR 101.2).
    fn prohibited(&self, what: &Prohibited) -> bool;

    /// The other new objects of the melded or merged permanent that became `_id` (CR 731.3a).
    /// A host without such permanents has none.
    fn other_cards(&self, _id: ObjectId) -> Vec<ObjectId> {
        Vec::new()
    }

    /// Controller of an ability currently on the stack (CR 113.9, 405.4).
    /// A host containing only spells has no such targets.
    fn stack_ability_controller(&self, _id: ObjectId) -> Option<PlayerId> {
        None
    }

    /// The abilities on the stack from the bottom up, without the one that resolves with `ctx`.
    fn stack_abilities(&self, _ctx: &EvalContext) -> Vec<ObjectId> {
        Vec::new()
    }

    /// CR 701.6a. Remove this instance without resolving it or moving its source.
    fn counter_stack_ability(&mut self, _id: ObjectId) {}
    /// Whether the "until" event of `duration` already happened since the resolving spell or
    /// ability was put on the stack or triggered (CR 610.3a, CR 610.3b).
    fn duration_already_ended(&self, duration: &DurationAST, source: Option<ObjectId>) -> bool;
    /// Ends the permissions of `source` that last until its next one.
    fn end_previous_grants(&mut self, _source: Option<ObjectId>) {}
    /// A number that no limited play permission in force has.
    fn next_play_group(&self) -> u64 {
        0
    }
    /// Records a play permission that lasts for `duration` (CR 611.2a).
    ///
    /// # Errors
    /// A host failure.
    fn grant_play_permission(
        &mut self,
        grant: PlayPermission,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError>;
    /// Schedules the return of an object exiled "until" `duration` ends (CR 610.3).
    ///
    /// # Errors
    /// A host failure.
    fn schedule_exile_return(
        &mut self,
        ret: ExileReturn,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError>;
    /// Removes the registry effect `effect` when `duration` ends.
    ///
    /// # Errors
    /// A host failure.
    fn expire_effect(
        &mut self,
        effect: EffectId,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError>;
    /// Regeneration clean-up (CR 701.19a): removes all damage marked on `object` and removes it
    /// from combat.
    ///
    /// # Errors
    /// A host failure.
    fn clear_damage_and_remove_from_combat(&mut self, object: ObjectId) -> Result<(), ChoiceError>;
    /// CR 118.12. Pay during resolution. The success branch has its
    /// own context for information about the objects used as payment.
    ///
    /// # Errors
    /// Returns an interrupt for choices or failures, including hosts without a cost engine.
    fn pay_resolution_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        mandatory: bool,
        context: &mut EvalContext,
    ) -> Result<bool, Interrupt> {
        if mandatory {
            return Err(unsupported("required resolution payment"));
        }
        self.pay_unless_cost(choices, payer, cost, context.source)
    }

    /// "unless" payment (CR 118.12a): ask `payer` whether to pay `cost` and pay it; Ok(true) iff paid.
    ///
    /// # Errors
    /// [`Interrupt::Pending`] when the payer must decide, [`Interrupt::Error`] on a failure.
    fn pay_unless_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt>;
}

// ---------------------------------------------------------------------------------------------
// Shared helpers (crate-private)
// ---------------------------------------------------------------------------------------------

/// The most events one instruction may emit by repetition (one `DRAW` card per bus call). A
/// larger count is a [`WorkLimit`] rather than truncated (R3: no unbounded work).
pub(crate) const MAX_REPEATED_EVENTS: i64 = 4096;

/// The pinned error for a part this unit does not support yet.
fn unsupported(what: &str) -> Interrupt {
    broken(format!("unsupported by effects: {what}"))
}

/// Part of a definition can't be carried out ([`definition_errors`]).
fn broken(msg: impl Into<String>) -> Interrupt {
    DefinitionError::new(msg).into()
}

/// The pinned error for an instruction of the other family or any other op.
fn wrong_family(family: &str, op: &str) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(format!(
        "wrong instruction family: {op} is not a {family} instruction"
    )))
}

/// A procedure failure.
fn failure(msg: impl Into<String>) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(msg.into()))
}

/// The error of `instruction`, whose count `n` is above [`MAX_REPEATED_EVENTS`].
fn above_limit(kind: WorkLimitKind, instruction: &'static str, n: i64) -> Interrupt {
    let wide = |n: i64| u64::try_from(n).unwrap_or(0);
    WorkLimit::new(kind, wide(n), wide(MAX_REPEATED_EVENTS))
        .of_instruction(instruction)
        .into()
}

/// A malformed expression (REQ-DSL-003).
fn interp_err(e: InterpError) -> Interrupt {
    broken(format!("interpreter: {e}"))
}

/// A knowledge update failure.
fn knowledge_err(e: KnowledgeError) -> Interrupt {
    failure(format!("knowledge: {e:?}"))
}

/// The host as the interpreter's environment.
fn env<H: EffectHost>(host: &H) -> &dyn InterpEnv {
    host
}

/// Every player in APNAP order (CR 101.4): seat order rotated so the active player is first.
fn apnap(env: &dyn InterpEnv) -> Vec<PlayerId> {
    let mut players = env.players();
    if let Some(first) = env.first_in_order()
        && let Some(pos) = players.iter().position(|p| *p == first)
    {
        players.rotate_left(pos);
    }
    players
}

/// `players`, de-duplicated and sorted into APNAP order (CR 101.4); players not in the game
/// are dropped (CR 101.3).
fn in_apnap_order(env: &dyn InterpEnv, players: &[PlayerId]) -> Vec<PlayerId> {
    apnap(env)
        .into_iter()
        .filter(|p| players.contains(p))
        .collect()
}

/// The players a selector names, in APNAP order (CR 101.4, CR 101.3).
pub(crate) fn players_of<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    sel: &PlayerSelectorAST,
) -> Result<Vec<PlayerId>, Interrupt> {
    let r = resolve_players(env(host), ctx, sel).map_err(interp_err)?;
    Ok(in_apnap_order(env(host), &r.items))
}

/// The first player a selector names in its own order, if any.
fn first_player<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    sel: &PlayerSelectorAST,
) -> Result<Option<PlayerId>, Interrupt> {
    let r = resolve_players(env(host), ctx, sel).map_err(interp_err)?;
    Ok(r.items.first().copied())
}

/// A value expression evaluated once, when the effect is applied (CR 608.2h).
fn value_of<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    v: &ValueExpressionAST,
) -> Result<i64, Interrupt> {
    eval_value(env(host), ctx, v).map_err(interp_err)
}

/// CR 608.2h. A total independent of the recipients is evaluated once.
/// When the expression reads the local recipient, take one snapshot per
/// recipient in the same world before any choices or events. Do not leak the
/// local name into later instructions, including continuations after a choice.
fn recipient_values<H: EffectHost, T: Copy>(
    host: &H,
    ctx: &EvalContext,
    amount: &ValueExpressionAST,
    recipients: Vec<T>,
    referent: impl Fn(T) -> crate::interp::Referent,
) -> Result<Vec<(T, i64)>, Interrupt> {
    const LOCAL: &str = "$effectRecipient";
    if !ctx.bindings.contains_key(LOCAL) {
        match eval_value(env(host), ctx, amount) {
            Ok(total) => return Ok(recipients.into_iter().map(|who| (who, total)).collect()),
            Err(InterpError::UnboundVariable(var)) if var == LOCAL => (),
            Err(err) => return Err(interp_err(err)),
        }
    }
    let mut scoped = ctx.clone();
    recipients
        .into_iter()
        .map(|who| {
            scoped
                .bindings
                .insert(LOCAL.to_owned(), vec![referent(who)]);
            Ok((who, value_of(host, &scoped, amount)?))
        })
        .collect()
}

fn player_values<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    players: &PlayerSelectorAST,
    amount: &ValueExpressionAST,
) -> Result<Vec<(PlayerId, i64)>, Interrupt> {
    recipient_values(
        host,
        ctx,
        amount,
        players_of(host, ctx, players)?,
        crate::interp::Referent::Player,
    )
}

/// A count as a `usize`: 0 for a value at or below 0.
fn count_of(n: i64) -> usize {
    if n <= 0 {
        0
    } else {
        usize::try_from(n).unwrap_or(usize::MAX)
    }
}

/// The objects a selector names that are in a zone now, in selector order, without duplicates
/// (CR 101.3: an object that is gone is ignored; CR 400.7).
fn objects_of<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    sel: &ObjectSelectorAST,
) -> Result<Vec<ObjectId>, Interrupt> {
    let r = select_objects(env(host), ctx, sel).map_err(interp_err)?;
    let mut seen = BTreeSet::new();
    Ok(r.items
        .into_iter()
        .filter(|id| host.zones().object(*id).is_some() && seen.insert(*id))
        .collect())
}

/// The zone kind of a DSL zone; `None` for ante and outside the game (not zones here). For what a
/// selector or a filter names; see [`destination`] for where an effect sends an object.
pub(crate) fn zone_kind(zone: Zone) -> Option<ZoneKind> {
    Some(match zone {
        Zone::Library => ZoneKind::Library,
        Zone::Hand => ZoneKind::Hand,
        Zone::Battlefield => ZoneKind::Battlefield,
        Zone::Graveyard => ZoneKind::Graveyard,
        Zone::Stack => ZoneKind::Stack,
        Zone::Exile => ZoneKind::Exile,
        Zone::Command => ZoneKind::Command,
        Zone::Ante | Zone::OutsideGame => return None,
    })
}

/// The zone that the instruction or modification `op` sends an object to (REQ-DSL-009,
/// REQ-DSL-010). Play and registration both ask here.
///
/// # Errors
/// "`op` to `zone`" for ante, outside the game and the stack. A card gets onto the stack by being
/// cast (CR 112.1, 405.1, 601.2a) and a copy by being put there (CR 707.10), but not by a move.
pub(crate) fn destination(op: &str, zone: Zone) -> Result<ZoneKind, String> {
    match zone_kind(zone) {
        Some(kind) if kind != ZoneKind::Stack => Ok(kind),
        _ => Err(format!("{op} to {}", zone.as_str())),
    }
}

/// Whether an EXILE_UNTIL with this duration never returns what it exiled (CR 610.3), so that it
/// may exile a spell. The same durations get [`ExpiryHook::Never`].
pub(crate) fn never_returns(duration: &DurationAST) -> bool {
    matches!(duration, DurationAST::Permanent | DurationAST::Perpetual)
}

/// The spec to generate a request from: the instruction's spec with `kind` (the kind the
/// instruction asks), or a default spec of that kind. `generate_request` reads only the kind and
/// the `hidden`/`random` flags of the spec (the chooser, candidates and bounds are passed
/// resolved), and validates it.
fn effective_spec(spec: Option<&ChoiceSpec>, kind: ChoiceKind) -> ChoiceSpec {
    match spec {
        Some(s) => ChoiceSpec { kind, ..s.clone() },
        None => ChoiceSpec::new(PlayerSelectorAST::Ref(ReferenceAST::Controller), kind),
    }
}

/// The chooser of a decision: the spec's chooser when it names a player, else `default`
/// (CR 608.2d).
fn chooser_of<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    spec: Option<&ChoiceSpec>,
    default: PlayerId,
) -> Result<PlayerId, Interrupt> {
    match spec {
        Some(s) => Ok(first_player(host, ctx, &s.chooser)?.unwrap_or(default)),
        None => Ok(default),
    }
}

/// The players a spec's `revealTo` names, in APNAP order.
fn reveal_to_of<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    spec: Option<&ChoiceSpec>,
) -> Result<Vec<PlayerId>, Interrupt> {
    match spec.and_then(|s| s.reveal_to.as_ref()) {
        Some(sel) => players_of(host, ctx, sel),
        None => Ok(Vec::new()),
    }
}

/// `n` as a `u64`.
fn u64_of(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// An index drawn from the host's PRNG, `0 <= i < n` (`n >= 1`).
fn random_index<H: EffectHost>(host: &mut H, n: usize) -> usize {
    let i = host.random_below(u64_of(n));
    usize::try_from(i).unwrap_or(0).min(n.saturating_sub(1))
}

/// One object decision (CR 608.2d): what the chooser picks from `candidates`.
pub(crate) struct ObjectChoice<'a> {
    /// The instruction's spec, if any.
    pub(crate) spec: Option<&'a ChoiceSpec>,
    /// The chooser when the spec names none.
    pub(crate) default_chooser: PlayerId,
    /// The distinct candidates.
    pub(crate) candidates: Vec<ObjectId>,
    /// Least number chosen (clamped to what is possible, CR 609.3).
    pub(crate) min: usize,
    /// Greatest number chosen (clamped to the candidates).
    pub(crate) max: usize,
    /// The CR rule the request cites.
    pub(crate) cr: &'static str,
}

/// Asks an `OBJECTS` choice and returns the chosen objects, ascending (CR 608.2d). Nothing is
/// asked when nothing can be chosen, or when every candidate must be chosen. A `random` spec
/// picks `max` candidates with the host's PRNG (R3).
pub(crate) fn choose_objects<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    c: ObjectChoice<'_>,
) -> Result<Vec<ObjectId>, Interrupt> {
    let mut cands = c.candidates;
    cands.sort_unstable();
    cands.dedup();
    if let Some(total) = c.spec.and_then(|s| s.total.as_ref()) {
        return choose_within(
            host,
            choices,
            ctx,
            c.spec.cloned(),
            total,
            (cands, c.max, c.cr),
        );
    }
    let n = cands.len();
    // CR 609.3: an effect does only as much as possible.
    let max = c.max.min(n);
    let min = c.min.min(max);
    if max == 0 {
        return Ok(Vec::new());
    }
    if min == n {
        return Ok(cands);
    }
    let chooser = chooser_of(host, ctx, c.spec, c.default_chooser)?;
    let reveal_to = reveal_to_of(host, ctx, c.spec)?;
    let spec = effective_spec(c.spec, ChoiceKind::Objects);
    let resolved = ResolvedChoice {
        chooser,
        candidates: ResolvedCandidates::Objects(cands.clone()),
        min: u64_of(min),
        max: u64_of(max),
        reveal_to: reveal_to.clone(),
        division: None,
        default: None,
        reason: ChoiceReason {
            cr: c.cr.to_owned(),
            source: ctx.source,
        },
    };
    match generate_request(choices.next_request_id(), &spec, resolved)? {
        Generated::Random => {
            let mut pool = cands;
            let mut out = Vec::with_capacity(max);
            for _ in 0..max {
                let i = random_index(host, pool.len());
                out.push(pool.remove(i));
            }
            out.sort_unstable();
            Ok(out)
        }
        Generated::Ask(request) => match choices.ask(request)? {
            ChoiceResponse::SubmitObjectSelection { objects } => {
                let mut out = objects;
                out.sort_unstable();
                out.dedup();
                if out.len() < min || out.len() > max || out.iter().any(|o| !cands.contains(o)) {
                    return Err(failure("the object selection is not a valid answer"));
                }
                pick_shown(host, &reveal_to, &out)?;
                Ok(out)
            }
            _ => Err(failure("expected an object selection")),
        },
    }
}

/// CR 608.2d. Objects that together have at most a total. Each question offers what still fits, so
/// that every answer is legal; an empty one ends the choice.
fn choose_within<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    mut spec: Option<ChoiceSpec>,
    total: &fineprint_dsl::choice::ChoiceTotal,
    (candidates, max, cr): (Vec<ObjectId>, usize, &'static str),
) -> Result<Vec<ObjectId>, Interrupt> {
    if let Some(s) = &mut spec {
        s.total = None;
    }
    let mut left = value_of(host, ctx, &total.max)?;
    let mut open: Vec<(ObjectId, i64)> = candidates
        .into_iter()
        .filter_map(|id| {
            let o = host.object(id)?;
            let n = match total.metric.as_str() {
                "POWER" => o.power.unwrap_or_default(),
                "TOUGHNESS" => o.toughness.unwrap_or_default(),
                _ => o.mana_value,
            };
            Some((id, n))
        })
        .collect();
    let mut out = Vec::new();
    while out.len() < max {
        let picked = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec: spec.as_ref(),
                default_chooser: ctx.controller,
                candidates: (open.iter().filter(|(_, n)| *n <= left))
                    .map(|(id, _)| *id)
                    .collect(),
                min: 0,
                max: 1,
                cr,
            },
        )?;
        let Some(&id) = picked.first() else {
            break;
        };
        if let Some(at) = open.iter().position(|(o, _)| *o == id) {
            left = left.saturating_sub(open.remove(at).1);
        }
        out.push(id);
    }
    out.sort_unstable();
    Ok(out)
}

/// REQ-CORE-004, REQ-API-004. A question shows its answer to the players that `revealTo` names, so
/// they know the picked cards from now on, also those in a hidden zone.
fn pick_shown<H: EffectHost>(
    host: &mut H,
    to: &[PlayerId],
    picked: &[ObjectId],
) -> Result<(), Interrupt> {
    if to.is_empty() {
        return Ok(());
    }
    let zones = host.zones().clone();
    for &id in picked {
        if zones.is_public_info(id) != Some(false) {
            continue;
        }
        for &player in to {
            host.knowledge_mut()
                .add_known(&zones, id, player)
                .map_err(knowledge_err)?;
        }
    }
    Ok(())
}

/// Asks the `DIVISION` choice (CR 601.2d, CR 608.2d): `total` divided among `recipients`, each
/// at least 1. One recipient gets everything without a question. A `random` spec divides with
/// the host's PRNG (R3). Requires `total >= recipients.len() >= 1`.
pub(crate) fn choose_division<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    spec: Option<&ChoiceSpec>,
    chooser: PlayerId,
    total: u64,
    recipients: &[ChoiceTarget],
) -> Result<Vec<(ChoiceTarget, u64)>, Interrupt> {
    if recipients.len() == 1 {
        return Ok(vec![(recipients[0], total)]);
    }
    let effective = effective_spec(spec, ChoiceKind::Division);
    let resolved = ResolvedChoice {
        chooser,
        candidates: ResolvedCandidates::None,
        min: u64_of(recipients.len()),
        max: u64_of(recipients.len()),
        reveal_to: reveal_to_of(host, ctx, spec)?,
        division: Some(ResolvedDivision {
            total,
            recipients: recipients.iter().map(|r| (*r, 1)).collect(),
        }),
        default: None,
        reason: ChoiceReason {
            cr: "CR 601.2d".to_owned(),
            source: ctx.source,
        },
    };
    match generate_request(choices.next_request_id(), &effective, resolved)? {
        Generated::Random => {
            // Each recipient gets 1; the rest is split with the PRNG, recipient by recipient.
            let mut rest = total - u64_of(recipients.len());
            let mut out = Vec::with_capacity(recipients.len());
            for (i, r) in recipients.iter().enumerate() {
                let share = if i + 1 == recipients.len() {
                    rest
                } else {
                    host.random_below(rest.saturating_add(1)).min(rest)
                };
                rest -= share;
                out.push((*r, 1 + share));
            }
            Ok(out)
        }
        Generated::Ask(request) => match choices.ask(request)? {
            ChoiceResponse::SubmitDivision { assignments } => {
                let mut out = Vec::with_capacity(recipients.len());
                let mut sum: u64 = 0;
                for r in recipients {
                    let amount = assignments
                        .iter()
                        .find(|(t, _)| t == r)
                        .map_or(0, |(_, a)| *a);
                    if amount == 0 {
                        return Err(failure("every recipient must receive at least 1"));
                    }
                    sum = sum.saturating_add(amount);
                    out.push((*r, amount));
                }
                if sum != total || assignments.len() != recipients.len() {
                    return Err(failure("the division does not match the total"));
                }
                Ok(out)
            }
            _ => Err(failure("expected a division")),
        },
    }
}
