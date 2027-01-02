// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The state and designations family of effect instructions (REQ-DSL-010, REQ-DSL-011,
//! SRS §14.4.5): TAP_OR_UNTAP, TRANSFORM, CONVERT, TURN_FACE_UP, TURN_FACE_DOWN, PHASE_OUT,
//! ATTACH, GAIN_CONTROL, EXCHANGE_CONTROL, GOAD, MELD, MUTATE_MERGE, MANIFEST, CLOAK, EXPLORE,
//! CONNIVE, DISCOVER, BLIGHT and WATERBEND, and the [`StateHost`] seam they need beyond
//! [`TokenHost`].
//!
//! A change that has a [`GameEvent`] (tap, untap, attach, turn face up or down, zone changes,
//! draws, counters) goes through [`EffectHost::emit`], so replacement and prevention effects
//! see it (REQ-EVENT-001). A change that has no `GameEvent` (transform, convert, phase out,
//! control change, goad, meld, merge, keyword-action completions) is a pinned [`StateHost`]
//! bookkeeping call; see docs/DECISIONS.md, "#61 FP-059". Impossible parts are skipped and the
//! rest is done (CR 609.3). Nothing here branches on a card (R4).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::choice::ChoiceKind;
use fineprint_dsl::effect::{DurationAST, Instruction, TapAction};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST, ValueExpressionAST};

use super::counters::emit_events;
use super::tokens::TokenHost;
use super::{
    MAX_REPEATED_EVENTS, ObjectChoice, Prohibited, choose_objects, effective_spec, env, failure,
    first_player, in_apnap_order, interp_err, knowledge_err, objects_of, random_index, value_of,
    wrong_family,
};
use crate::choice::definition_errors;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoicePayload, ChoiceReason, ChoiceResponse, Generated, Interrupt,
    ResolvedCandidates, ResolvedChoice, generate_request,
};
use crate::events::{CounterTarget, GameEvent, Outcome, ZoneChangeCause};
use crate::interp::{EvalContext, Ignored, ObjectView, Referent, select_objects};
use crate::permanent::AttachTarget;
use crate::replacement::BusReport;
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind};

/// What the host knows about a double-faced permanent (CR 701.27a, CR 712.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DoubleFaced {
    /// Whether the face the permanent would turn to is an instant or sorcery face
    /// (CR 701.27e, CR 701.28e).
    pub other_face_is_instant_or_sorcery: bool,
}

/// A completed keyword action, recorded so that "whenever a player explores / connives /
/// discovers / blights / waterbends / ..." triggers can see it (REQ-DSL-010; SRS §14.4.1
/// keyword-action event kinds).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeywordAction {
    /// A permanent explored (CR 701.44b), possibly using last known information (CR 701.44c).
    Explored {
        /// The exploring permanent.
        object: ObjectId,
        /// Its (last known) controller.
        controller: PlayerId,
    },
    /// A permanent connived (CR 701.50f).
    Connived {
        /// The conniving permanent.
        object: ObjectId,
        /// Its (last known) controller.
        controller: PlayerId,
    },
    /// A player discovered (CR 701.57b).
    Discovered {
        /// The discovering player.
        player: PlayerId,
        /// The discovered card (CR 701.57c), if any.
        discovered: Option<ObjectId>,
    },
    /// A card was manifested (CR 701.40a).
    Manifested {
        /// The manifested permanent (its new id, CR 400.7).
        object: ObjectId,
        /// The manifesting player.
        player: PlayerId,
    },
    /// A card was cloaked (CR 701.58a).
    Cloaked {
        /// The cloaked permanent (its new id, CR 400.7).
        object: ObjectId,
        /// The cloaking player.
        player: PlayerId,
    },
    /// A player blighted (CR 701.68d).
    Blighted {
        /// The blighting player.
        player: PlayerId,
        /// The blighted creature (CR 701.68c); `None` when the player could not blight.
        creature: Option<ObjectId>,
    },
    /// A player waterbended (CR 701.67c).
    Waterbended {
        /// The paying player.
        player: PlayerId,
    },
    /// Two cards melded (CR 701.42a).
    Melded {
        /// The melded permanent.
        object: ObjectId,
    },
    /// A creature mutated (CR 702.140d).
    Mutated {
        /// The merged permanent.
        object: ObjectId,
    },
}

/// The game as the state and designations instructions see and change it (REQ-DSL-010,
/// REQ-OBJ-002, REQ-OBJ-003, REQ-ZONE-001): a [`TokenHost`] plus the reads and bookkeeping
/// calls for the changes that have no [`GameEvent`]. The integration unit implements it on the
/// real state.
pub trait StateHost: TokenHost {
    /// Whether `object` is phased out (CR 702.26b).
    fn is_phased_out(&self, object: ObjectId) -> bool;
    /// Some(..) when `object` is a permanent represented by a double-faced token or card (a meld card and an object that is not a DFC are None; a merged permanent is Some when a component is a DFC).
    fn double_faced(&self, object: ObjectId) -> Option<DoubleFaced>;
    /// CR 701.27g / 701.28f: true when the instruction's ability is an activated or triggered ability of `object` itself (ctx.source == Some(object)) and `object` has transformed or converted since that ability was put on the stack (since the delayed trigger was created, for a delayed trigger of the permanent). The host owns the stack record; this unit only applies the rule.
    fn flip_blocked_by_once_rule(&self, object: ObjectId, ctx: &EvalContext) -> bool;
    /// The phased-out `object` phases in only when `source` leaves the battlefield, and tapped if
    /// `taps`; with `untaps` also when `source` becomes untapped. A host without this says so.
    ///
    /// # Errors
    /// A host that can't hold it.
    fn hold_phased_out(
        &mut self,
        _object: ObjectId,
        _source: ObjectId,
        _taps: bool,
        _untaps: bool,
    ) -> Result<(), ChoiceError> {
        Err(ChoiceError::Procedure(
            "this host can't hold a phased-out permanent".into(),
        ))
    }
    /// The phased-out `object` phases in only when `player` rolls `most` or less while rolling to
    /// visit venues. A host without this says so.
    ///
    /// # Errors
    /// A host that can't hold it.
    fn hold_until_visit_roll(
        &mut self,
        _object: ObjectId,
        _player: PlayerId,
        _most: i64,
    ) -> Result<(), ChoiceError> {
        Err(ChoiceError::Procedure(
            "this host can't hold a phased-out permanent".into(),
        ))
    }
    /// Whether an effect says that `object` can't be turned face up (CR 101.2). The default is no.
    fn face_up_prohibited(&self, _object: ObjectId) -> bool {
        false
    }
    /// Whether an effect says that `object` can't transform (CR 101.2, CR 701.28g). The default is no.
    fn flip_prohibited(&self, _object: ObjectId) -> bool {
        false
    }
    /// Turns `object` to its other face (each DFC component for a merged permanent, CR 731.2i), gives it a new timestamp (CR 613.7g), and records the Transformed (`convert == false`) or Converted (`true`) event for triggers. Not a new object (CR 701.27c).
    ///
    /// # Errors
    /// A host failure.
    fn flip_face(&mut self, object: ObjectId, convert: bool) -> Result<(), ChoiceError>;
    /// True when `object` can't be turned face down (CR 712.13, CR 713.7, CR 731.2j).
    fn cannot_turn_face_down(&self, object: ObjectId) -> bool;
    /// True when the card behind the face-down `object` is an instant or sorcery card (CR 701.40g, CR 701.58g).
    fn face_down_is_instant_or_sorcery(&self, object: ObjectId) -> bool;
    /// Sets the layer-1b face-down characteristics of `object` (CR 708.2, CR 613.2b). `profile`: "DEFAULT" (CR 708.2a), "MANIFEST" (CR 701.40a), "CLOAK" (CR 701.58a: 2/2 with ward {2}), or the profile string of the instruction, unchanged.
    ///
    /// # Errors
    /// A host failure.
    fn set_face_down_profile(&mut self, object: ObjectId, profile: &str)
    -> Result<(), ChoiceError>;
    /// The Auras, Equipment and Fortifications (and any other permanents) attached to `host`, ascending.
    fn attachments_of(&self, host: ObjectId) -> Vec<ObjectId>;
    /// CR 701.3a: whether `attachment` could be attached to `target` (enchant/equip/fortify legality, not itself, no cycle). False for an object that is not an Aura, Equipment or Fortification.
    fn can_attach(&self, attachment: ObjectId, target: ObjectId) -> bool;
    /// Phases `object` out (CR 702.26b): status phased out, removed from combat (CR 506.4); no zone, control or attach/unattach event (CR 702.26d, CR 702.26j). `indirect` is CR 702.26g.
    ///
    /// # Errors
    /// A host failure.
    fn phase_out(&mut self, object: ObjectId, indirect: bool) -> Result<(), ChoiceError>;
    /// CR 702.26d: phases the `(object, indirect)` pairs out as one event, so that each of them
    /// sees all of them go. The default phases them out one at a time.
    ///
    /// # Errors
    /// A host failure.
    fn phase_out_together(&mut self, objects: &[(ObjectId, bool)]) -> Result<(), ChoiceError> {
        for &(object, indirect) in objects {
            self.phase_out(object, indirect)?;
        }
        Ok(())
    }
    /// CR 614.1e. Puts on `object` what its own abilities put on it as it is turned face up. The
    /// default is nothing.
    ///
    /// # Errors
    /// A host failure, or an open choice.
    fn as_turned_face_up(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _object: ObjectId,
    ) -> Result<(), Interrupt> {
        Ok(())
    }
    /// CR 614.1e. Does what the abilities of `object` do as it transforms, or converts if `convert`.
    /// The default is nothing.
    ///
    /// # Errors
    /// A host failure, or an open choice.
    fn as_transformed(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _object: ObjectId,
        _convert: bool,
    ) -> Result<(), Interrupt> {
        Ok(())
    }
    /// CR 614.6. Does what an effect puts in the place of an explore or a connive (`kind`) of
    /// `actor`, and says whether there was one. The default is none.
    ///
    /// # Errors
    /// A host failure, or an open choice.
    fn replace_action(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _kind: fineprint_dsl::ability::EventKind,
        _actor: ObjectId,
        _controller: PlayerId,
    ) -> Result<bool, Interrupt> {
        Ok(false)
    }
    /// Whether an effect says that `object` can't phase out (CR 101.2). The default is no.
    fn phasing_out_prohibited(&self, _object: ObjectId) -> bool {
        false
    }
    /// Whether an effect says that `player` can't gain control of `object` (CR 101.2). The default
    /// is no.
    fn control_prohibited(&self, _object: ObjectId, _player: PlayerId) -> bool {
        false
    }
    /// One simultaneous layer-2 control change (CR 613.1b, CR 611.2c: the affected set is fixed now): each `(object, new controller)`; removes each from combat (CR 506.4); restarts each one's continuous-control turn number at the current turn (CR 302.6, REQ-ZONE-001); records the ControlChanged events for triggers.
    ///
    /// # Errors
    /// A host failure.
    fn change_control(
        &mut self,
        changes: &[(ObjectId, PlayerId)],
        duration: &DurationAST,
        source: Option<ObjectId>,
    ) -> Result<(), ChoiceError>;
    /// The players who currently goad `object` (CR 701.15b).
    fn goaded_by(&self, object: ObjectId) -> BTreeSet<PlayerId>;
    /// Records `Goaded{byPlayers}` for `object` by `by`, until `by`'s next turn (CR 701.15a).
    ///
    /// # Errors
    /// A host failure.
    fn goad(&mut self, object: ObjectId, by: PlayerId) -> Result<(), ChoiceError>;
    /// CR 701.42b: whether the two objects are two cards of the same meld pair (tokens and non-meld cards are not).
    fn can_meld(&self, first: ObjectId, second: ObjectId) -> bool;
    /// Melds the two cards onto the battlefield, back faces up and combined (CR 701.42a, CR 713.6); returns the melded permanent's id.
    ///
    /// # Errors
    /// A host failure.
    fn meld(&mut self, first: ObjectId, second: ObjectId) -> Result<ObjectId, ChoiceError>;
    /// CR 731.2: merges `spell` with the permanent `onto` (on top when `on_top`); the result is the same object as `onto`, not a new object entering (CR 731.2b); returns its id.
    ///
    /// # Errors
    /// A host failure.
    fn merge(
        &mut self,
        spell: ObjectId,
        onto: ObjectId,
        on_top: bool,
    ) -> Result<ObjectId, ChoiceError>;
    /// Records that a keyword action completed, so "whenever a player explores / connives / discovers / blights / waterbends / ..." triggers can see it.
    ///
    /// # Errors
    /// A host failure.
    fn note_keyword_action(&mut self, action: KeywordAction) -> Result<(), ChoiceError>;
    /// Puts the face-down cards `order` in exile at the places of `pile`, so that no id tells which
    /// card it is (CR 701.24a). False if the host doesn't, and the order itself has to do.
    fn rearrange_pile(&mut self, _pile: &[ObjectId], _order: &[ObjectId]) -> bool {
        false
    }
    /// The face-down permanent `object`, which has just entered, entered tapped (CR 110.5b).
    ///
    /// # Errors
    /// A host failure, or a host without it.
    fn entered_tapped(&mut self, _object: ObjectId) -> Result<(), ChoiceError> {
        Err(ChoiceError::Procedure(
            "unsupported by effects: tapped".into(),
        ))
    }
    /// Turns these face-down cards in exile face up. They stay the same objects.
    ///
    /// # Errors
    /// If the host can't do it.
    fn turn_exiled_face_up(&mut self, cards: &[ObjectId]) -> Result<(), ChoiceError> {
        let _ = cards;
        let why = "unsupported by effects: turning exiled cards";
        Err(ChoiceError::Procedure(why.into()))
    }
    /// Records that `object` explored (CR 701.44b), and whether the card it revealed was a land
    /// card; `None` if no card was revealed.
    ///
    /// # Errors
    /// A host failure.
    fn note_explored(
        &mut self,
        object: ObjectId,
        controller: PlayerId,
        _land: Option<bool>,
    ) -> Result<(), ChoiceError> {
        self.note_keyword_action(KeywordAction::Explored { object, controller })
    }
    /// The amount of generic mana in `cost` that waterbend may pay by tapping (CR 701.67a).
    fn generic_mana_in(&self, cost: &[CostAST]) -> u32;
    /// Pays `cost` for `payer` with `generic_tapped` generic mana already covered by tapping (CR 701.67a); Ok(true) iff paid. Pays nothing when it returns Ok(false). Does not tap anything itself.
    ///
    /// # Errors
    /// [`Interrupt::Pending`] when the payer must decide, [`Interrupt::Error`] on a failure.
    fn pay_cost_reduced(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        generic_tapped: u32,
    ) -> Result<bool, Interrupt>;
    /// Like [`StateHost::pay_cost_reduced`], with the permanents `tappers` each covering one
    /// generic mana (CR 701.67a). A host whose payment can activate mana abilities must not let
    /// one tap or use up a permanent of `tappers`, which is still to be tapped for this cost.
    ///
    /// # Errors
    /// Those of [`StateHost::pay_cost_reduced`].
    fn pay_cost_tapping(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        tappers: &[ObjectId],
    ) -> Result<bool, Interrupt> {
        let tapped = u32::try_from(tappers.len()).unwrap_or(u32::MAX);
        self.pay_cost_reduced(choices, payer, cost, tapped)
    }
    /// Offers casting `card` (in exile) without paying its mana cost for `player`, only if the resulting spell's mana value is at most `max_mana_value` (CR 701.57a); Ok(true) iff cast.
    ///
    /// # Errors
    /// [`Interrupt::Pending`] when the player must decide, [`Interrupt::Error`] on a failure.
    fn cast_free(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        card: ObjectId,
        max_mana_value: i64,
    ) -> Result<bool, Interrupt>;
}

/// Runs one instruction of the state and designations family (REQ-DSL-010, REQ-DSL-011,
/// REQ-EVENT-001): TAP_OR_UNTAP, TRANSFORM, CONVERT, TURN_FACE_UP, TURN_FACE_DOWN, PHASE_OUT,
/// ATTACH, GAIN_CONTROL, EXCHANGE_CONTROL, GOAD, MELD, MUTATE_MERGE, MANIFEST, CLOAK, EXPLORE,
/// CONNIVE, DISCOVER, BLIGHT and WATERBEND.
///
/// Every change that has a [`GameEvent`] goes through [`EffectHost::emit`]; every other change
/// is a [`StateHost`] bookkeeping call. Choices use the default specs of docs/DECISIONS.md,
/// "#61 FP-059", and are asked through `generate_request` (CR 608.2d). Objects that are gone,
/// not on the battlefield where a permanent is needed, or phased out are ignored, and the rest
/// is done (CR 609.3, CR 702.26b). Objects are processed in ascending id order and players in
/// APNAP order unless the rules give a player the choice.
///
/// # Errors
/// [`Interrupt::Pending`] when a player must decide; [`Interrupt::Error`] with
/// `ChoiceError::Procedure("wrong instruction family: <OP> is not a state instruction")` for an
/// instruction that is not in this family (SET_DESIGNATION, VENTURE, RING_TEMPTS,
/// INCREASE_SPEED and EMPOWER_ALLY included), or any host, interpreter or bus failure.
pub fn execute_state_instruction<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    let result = dispatch(host, choices, ctx, instruction);
    let typed = host.reports_definition_errors();
    definition_errors(typed, Some(instruction.name()), result)
}

fn dispatch<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    match instruction {
        Instruction::TapOrUntap { objects, action } => {
            tap_or_untap(host, choices, ctx, objects, *action)
        }
        Instruction::Transform { objects } => flip(host, choices, ctx, objects, false),
        Instruction::Convert { objects } => flip(host, choices, ctx, objects, true),
        Instruction::TurnFaceUp { objects, .. } => turn_face_up(host, choices, ctx, objects),
        Instruction::TurnFaceDown { objects, profile } => {
            turn_face_down(host, choices, ctx, objects, profile.as_deref())
        }
        Instruction::PhaseOut {
            objects,
            until_visit_roll: Some(most),
            ..
        } => {
            for id in phase_out(host, ctx, objects, None, false)? {
                host.hold_until_visit_roll(id, ctx.controller, *most)
                    .map_err(host_err)?;
            }
            Ok(())
        }
        Instruction::PhaseOut {
            objects,
            until_visit_roll: None,
            until_source_leaves,
            until_source_untaps,
            tap_on_phase_in,
        } => phase_out(
            host,
            ctx,
            objects,
            until_source_leaves.then_some(*until_source_untaps),
            *tap_on_phase_in,
        )
        .map(|_| ()),
        Instruction::Attach { objects, to } => attach(host, choices, ctx, objects, to),
        Instruction::GainControl {
            objects,
            duration,
            player,
        } => gain_control(host, ctx, objects, duration, player.as_ref()),
        Instruction::ExchangeControl { first, second } => {
            exchange_control(host, ctx, first, second)
        }
        Instruction::Goad { objects, .. } => goad(host, ctx, objects),
        Instruction::Meld { objects } => meld(host, ctx, objects),
        Instruction::MutateMerge { objects, onto } => {
            mutate_merge(host, choices, ctx, objects, onto)
        }
        Instruction::Manifest {
            objects,
            player,
            shuffled,
            tapped,
        } => {
            let player = match player {
                Some(selector) => first_player(host, ctx, selector)?,
                None => Some(ctx.controller),
            };
            player.map_or(Ok(()), |p| {
                let pile = Pile {
                    player: p,
                    cloak: false,
                    shuffled: *shuffled,
                    tapped: *tapped,
                };
                manifest(host, choices, ctx, objects, pile)
            })
        }
        Instruction::Cloak {
            objects,
            player,
            shuffled,
            tapped,
        } => {
            let player = match player {
                Some(selector) => first_player(host, ctx, selector)?,
                None => Some(ctx.controller),
            };
            player.map_or(Ok(()), |player| {
                let pile = Pile {
                    player,
                    cloak: true,
                    shuffled: *shuffled,
                    tapped: *tapped,
                };
                manifest(host, choices, ctx, objects, pile)
            })
        }
        Instruction::Explore { objects } => keyword_actors(host, choices, ctx, objects, None),
        Instruction::Connive { objects, n } => {
            // CR 608.2h: the number is determined once.
            let n = n.as_ref().map_or(Ok(1), |n| value_of(host, ctx, n))?;
            keyword_actors(host, choices, ctx, objects, Some(n))
        }
        Instruction::Discover { n } => discover(host, choices, ctx, n),
        Instruction::Blight { n, player: None } => blight(host, choices, ctx, ctx.controller, n),
        Instruction::Blight {
            n,
            player: Some(who),
        } => super::players_of(host, ctx, who)?
            .into_iter()
            .try_for_each(|p| blight(host, choices, ctx, p, n)),
        Instruction::Waterbend { cost } => waterbend(host, choices, ctx, cost),
        other => Err(wrong_family("state", other.name())),
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The kind of a +1/+1 counter (CR 701.44a, CR 701.50a).
const PLUS_ONE: &str = "+1/+1";
/// The kind of a -1/-1 counter (CR 701.68a).
const MINUS_ONE: &str = "-1/-1";

/// A host failure as an interrupt (C4).
fn host_err(e: ChoiceError) -> Interrupt {
    Interrupt::Error(e)
}

/// Whether the view has the card type `t`.
fn has_type(v: &ObjectView, t: &str) -> bool {
    v.characteristics.card_types.contains(t)
}

/// Whether `id` is a phased-in permanent on the battlefield now (CR 702.26b: a phased-out
/// permanent is treated as though it does not exist).
fn on_battlefield<H: StateHost>(host: &H, id: ObjectId) -> bool {
    host.zones().object(id).map(|r| r.zone) == Some(ZoneId::Battlefield) && !host.is_phased_out(id)
}

/// The phased-in battlefield permanents a selector names, ascending, without duplicates
/// (CR 101.3, CR 609.3: the others are ignored).
fn permanents_of<H: StateHost>(
    host: &H,
    ctx: &EvalContext,
    sel: &ObjectSelectorAST,
) -> Result<Vec<ObjectId>, Interrupt> {
    let set: BTreeSet<ObjectId> = objects_of(host, ctx, sel)?
        .into_iter()
        .filter(|id| on_battlefield(host, *id))
        .collect();
    Ok(set.into_iter().collect())
}

/// The phased-in battlefield permanents controlled by `player` that pass `keep`, ascending.
fn controlled_by<H: StateHost>(
    host: &H,
    player: PlayerId,
    keep: impl Fn(&ObjectView) -> bool,
) -> Vec<ObjectId> {
    let set: BTreeSet<ObjectId> = host
        .zones()
        .contents(ZoneId::Battlefield)
        .into_iter()
        .filter(|id| !host.is_phased_out(*id))
        .filter(|id| {
            host.object(*id)
                .is_some_and(|v| v.controller == Some(player) && keep(&v))
        })
        .collect();
    set.into_iter().collect()
}

/// The new id of `old` after the batches of `report`, if a zone change moved it to a zone of
/// kind `to` (CR 400.7; CR 614.1a: a replaced move did not happen).
fn moved_to(report: Option<&BusReport>, old: ObjectId, to: ZoneKind) -> Option<ObjectId> {
    report?
        .executed
        .iter()
        .flat_map(|b| b.events.iter())
        .find_map(|ev| match ev.outcome {
            Outcome::ZoneChange(m) if m.old == old && m.to.kind() == to => Some(m.new),
            _ => None,
        })
}

/// Whether any event of `report` moved `old` out of where it was (CR 400.7).
fn moved_at_all(report: Option<&BusReport>, old: ObjectId) -> bool {
    report.is_some_and(|r| {
        r.executed
            .iter()
            .flat_map(|b| b.events.iter())
            .any(|ev| matches!(ev.outcome, Outcome::ZoneChange(m) if m.old == old && m.new != old))
    })
}

/// A zone change of `object` (cause `cause`).
fn zone_change(object: ObjectId, request: MoveRequest, cause: ZoneChangeCause) -> GameEvent {
    GameEvent::ZoneChange {
        object,
        request,
        cause,
    }
}

/// Emits one batch with `n` counters of `kind` on `object`.
fn add_counters<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    object: ObjectId,
    kind: &str,
    n: i64,
) -> Result<(), Interrupt> {
    emit_events(
        host,
        choices,
        vec![GameEvent::AddCounters {
            target: CounterTarget::Object(object),
            kind: kind.to_owned(),
            amount: n,
        }],
    )?;
    Ok(())
}

/// Asks `chooser` a `YES_NO` question with the default spec (CR 608.2d).
fn ask_yes_no(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    chooser: PlayerId,
    cr: &str,
    words: &str,
) -> Result<bool, Interrupt> {
    let spec = effective_spec(None, ChoiceKind::YesNo);
    let resolved = ResolvedChoice {
        chooser,
        candidates: ResolvedCandidates::None,
        min: 1,
        max: 1,
        reveal_to: Vec::new(),
        division: None,
        default: None,
        reason: ChoiceReason {
            cr: cr.to_owned(),
            source: ctx.source,
        },
    };
    match generate_request(choices.next_request_id(), &spec, resolved)? {
        Generated::Random => Err(failure("a default yes or no choice is never random")),
        Generated::Ask(mut request) => {
            if let ChoicePayload::ChooseOptionalTrigger { description } = &mut request.payload {
                words.clone_into(description);
            }
            match choices.ask(request)? {
                ChoiceResponse::Yes => Ok(true),
                ChoiceResponse::No => Ok(false),
                _ => Err(failure("expected a yes or no answer")),
            }
        }
    }
}

/// Asks `chooser` to pick exactly one of `candidates` (OBJECTS, min 1, max 1, default spec);
/// one candidate is picked without a question; none gives `None`.
fn choose_one<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    chooser: PlayerId,
    candidates: Vec<ObjectId>,
    cr: &'static str,
) -> Result<Option<ObjectId>, Interrupt> {
    let picked = choose_objects(
        host,
        choices,
        ctx,
        ObjectChoice {
            spec: None,
            default_chooser: chooser,
            candidates,
            min: 1,
            max: 1,
            cr,
        },
    )?;
    Ok(picked.first().copied())
}

// ---------------------------------------------------------------------------------------------
// TAP_OR_UNTAP, TRANSFORM, CONVERT
// ---------------------------------------------------------------------------------------------

/// TAP_OR_UNTAP (CR 701.26a, CR 701.26b, CR 609.3): one batch of `Tap` (or `Untap`) events for
/// the selected permanents not already in that state, ascending; an already tapped (untapped)
/// permanent gets no event.
fn tap_or_untap<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    action: TapAction,
) -> Result<(), Interrupt> {
    let tap = action == TapAction::Tap;
    let events: Vec<GameEvent> = permanents_of(host, ctx, objects)?
        .into_iter()
        // CR 701.26a: only untapped permanents can be tapped; CR 701.26b: only tapped ones
        // can be untapped.
        .filter(|id| host.object(*id).is_some_and(|v| v.tapped != tap))
        .map(|object| {
            if tap {
                GameEvent::Tap { object }
            } else {
                GameEvent::Untap { object }
            }
        })
        .collect();
    emit_events(host, choices, events)?;
    Ok(())
}

/// TRANSFORM and CONVERT (CR 701.27a, CR 701.27c, CR 701.27d, CR 701.27e, CR 701.27g,
/// CR 701.28a, CR 701.28f, CR 712.12a, CR 713.1c, CR 731.2i): each face-up double-faced
/// permanent turns to its other face, unless that face is an instant or sorcery face or the
/// once rule blocks it. No bus event (DECISIONS "#61 FP-059").
fn flip<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    convert: bool,
) -> Result<(), Interrupt> {
    for id in permanents_of(host, ctx, objects)? {
        // CR 712.12a: while face down, a double-faced permanent can't transform or convert.
        if host.object(id).is_none_or(|v| v.face_down) {
            continue;
        }
        // CR 701.27a, CR 701.27d, CR 713.1c: only double-faced permanents (not meld cards).
        let Some(dfc) = host.double_faced(id) else {
            continue;
        };
        // CR 701.27e, CR 701.28a: an instant or sorcery face: nothing happens.
        if dfc.other_face_is_instant_or_sorcery {
            continue;
        }
        // CR 701.27g, CR 701.28f: already transformed or converted since the ability went on
        // the stack (or since the delayed trigger was created): ignored.
        if host.flip_blocked_by_once_rule(id, ctx) {
            continue;
        }
        // CR 701.28g: a permanent that can't transform can't convert either.
        if host.flip_prohibited(id) {
            continue;
        }
        // CR 701.27c, CR 613.7g: the same object, with a new timestamp (the host's part).
        host.flip_face(id, convert).map_err(host_err)?;
        host.as_transformed(choices, id, convert)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// TURN_FACE_UP, TURN_FACE_DOWN, PHASE_OUT
// ---------------------------------------------------------------------------------------------

/// TURN_FACE_DOWN (CR 708.2, CR 708.2a, CR 708.2b, CR 712.13, CR 713.7, CR 731.2j, CR 613.7f,
/// CR 613.2b): one batch of `TurnFaceDown` events for the face-up permanents that can be turned
/// face down; then each one the bus left face down gets its face-down profile.
fn turn_face_down<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    profile: Option<&str>,
) -> Result<(), Interrupt> {
    let targets: Vec<ObjectId> = permanents_of(host, ctx, objects)?
        .into_iter()
        // CR 708.2b: a face-down permanent can't be turned face down.
        .filter(|id| host.object(*id).is_some_and(|v| !v.face_down))
        // CR 712.13, CR 713.7, CR 731.2j.
        .filter(|id| !host.cannot_turn_face_down(*id))
        .collect();
    let events = targets
        .iter()
        .map(|object| GameEvent::TurnFaceDown { object: *object })
        .collect();
    emit_events(host, choices, events)?;
    // CR 708.2a: without listed characteristics, the default profile.
    let profile = profile.unwrap_or("DEFAULT");
    for id in targets {
        // CR 614.1a: a replacement may have stopped it; then it keeps its characteristics.
        let down = on_battlefield(host, id) && host.object(id).is_some_and(|v| v.face_down);
        if down {
            host.set_face_down_profile(id, profile).map_err(host_err)?;
        }
    }
    Ok(())
}

/// TURN_FACE_UP (CR 708.8, CR 613.7f, CR 701.40g, CR 701.58g): one batch of `TurnFaceUp`
/// events for the face-down permanents; one whose card is an instant or sorcery stays face down
/// with no event (the reveal is the host's).
fn turn_face_up<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
) -> Result<(), Interrupt> {
    let exiled: Vec<ObjectId> = select_objects(env(host), ctx, objects)
        .map_err(interp_err)?
        .items
        .into_iter()
        .filter(|id| {
            host.object(*id)
                .is_some_and(|v| v.zone == fineprint_dsl::expr::Zone::Exile && v.face_down)
        })
        .collect();
    if !exiled.is_empty() {
        host.turn_exiled_face_up(&exiled).map_err(host_err)?;
    }
    let events: Vec<GameEvent> = permanents_of(host, ctx, objects)?
        .into_iter()
        .filter(|id| host.object(*id).is_some_and(|v| v.face_down))
        // CR 701.40g, CR 701.58g: an instant or sorcery card is left face down.
        .filter(|id| !host.face_down_is_instant_or_sorcery(*id))
        .filter(|id| !host.face_up_prohibited(*id))
        .map(|object| GameEvent::TurnFaceUp { object })
        .collect();
    let turned: Vec<ObjectId> = events
        .iter()
        .filter_map(|event| match event {
            GameEvent::TurnFaceUp { object } => Some(*object),
            _ => None,
        })
        .collect();
    emit_events(host, choices, events)?;
    for object in turned {
        host.as_turned_face_up(choices, object)?;
    }
    Ok(())
}

/// PHASE_OUT (CR 702.26b, CR 702.26d, CR 702.26g, CR 702.26h, CR 702.26j): the selected
/// permanents phase out directly, everything attached to them (transitively) indirectly; an
/// object in both sets phases out only indirectly. Indirect ones first, then direct ones, each
/// ascending. No bus event. The permanents that phased out directly.
fn phase_out<H: StateHost>(
    host: &mut H,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    until: Option<bool>,
    tap_on_phase_in: bool,
) -> Result<Vec<ObjectId>, Interrupt> {
    // CR 611.2b. The duration is over before it starts if the source has left, or is untapped.
    // Without "can't phase in for as long as it remains tapped" they still phase out.
    let untaps = until == Some(true);
    let source = ctx.source.filter(|id| {
        on_battlefield(host, *id) && (!untaps || host.object(*id).is_some_and(|v| v.tapped))
    });
    if until == Some(false) && source.is_none() {
        return Ok(vec![]);
    }
    let mut selected = permanents_of(host, ctx, objects)?;
    selected.retain(|id| !host.phasing_out_prohibited(*id));
    // CR 702.26g: attachments phase out at the same time, indirectly (transitively).
    let mut indirect: BTreeSet<ObjectId> = BTreeSet::new();
    let mut frontier: Vec<ObjectId> = selected.clone();
    while let Some(x) = frontier.pop() {
        for a in host.attachments_of(x) {
            if on_battlefield(host, a) && !host.phasing_out_prohibited(a) && indirect.insert(a) {
                frontier.push(a);
            }
        }
    }
    // CR 702.26h: an object that would phase out directly and indirectly does so indirectly.
    selected.retain(|id| !indirect.contains(id));
    let direct = selected.iter().copied();
    let objects: Vec<_> = indirect
        .iter()
        .map(|&id| (id, true))
        .chain(direct.map(|id| (id, false)))
        .collect();
    host.phase_out_together(&objects).map_err(host_err)?;
    if let Some(source) = source.filter(|_| until.is_some()) {
        for &id in &selected {
            host.hold_phased_out(id, source, tap_on_phase_in, untaps)
                .map_err(host_err)?;
        }
    }
    Ok(selected)
}

// ---------------------------------------------------------------------------------------------
// ATTACH, GAIN_CONTROL, EXCHANGE_CONTROL, GOAD
// ---------------------------------------------------------------------------------------------

/// ATTACH (CR 701.3a, CR 701.3b, CR 701.3c, CR 701.3d, CR 301.5c, CR 303.4d): `to` must name
/// exactly one permanent; each attachment that can legally be attached to it and is not already
/// attached to it gets one `Attach` event, all in one batch (the event moves it from any old
/// host and gives it a new timestamp).
fn attach<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    to: &ObjectSelectorAST,
) -> Result<(), Interrupt> {
    let hosts = permanents_of(host, ctx, to)?;
    let [target] = hosts.as_slice() else {
        // Nothing (or more than one thing) to attach to: nothing happens (CR 609.3).
        return Ok(());
    };
    let target = *target;
    let events: Vec<GameEvent> = permanents_of(host, ctx, objects)?
        .into_iter()
        // CR 701.3a, CR 701.3b: an illegal attachment doesn't move; a non-attachment does
        // nothing (CR 301.5c, CR 303.4d: not itself).
        .filter(|a| host.can_attach(*a, target))
        // CR 701.3b: already attached to it: the effect does nothing.
        .filter(|a| host.attached_to(*a) != Some(Referent::Object(target)))
        .map(|attachment| GameEvent::Attach {
            attachment,
            target: AttachTarget::Permanent(target),
        })
        .collect();
    emit_events(host, choices, events)?;
    Ok(())
}

/// GAIN_CONTROL (CR 613.1b, CR 611.2a, CR 611.2c, CR 613.7b): the new controller is the first
/// player of `player`, else the ability's controller; the selected permanents form the affected
/// set, fixed now, and change control in one call. A permanent that player already controls is
/// affected too, since this effect can outlast the one that gives control now.
fn gain_control<H: StateHost>(
    host: &mut H,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    duration: &DurationAST,
    player: Option<&PlayerSelectorAST>,
) -> Result<(), Interrupt> {
    let new = match player {
        Some(sel) => match first_player(host, ctx, sel)? {
            Some(p) => p,
            // No such player: nothing happens (CR 609.3).
            None => return Ok(()),
        },
        None => ctx.controller,
    };
    if host.duration_already_ended(duration, ctx.source) {
        return Ok(());
    }
    // CR 611.2c: the affected set is determined now.
    let changes: Vec<(ObjectId, PlayerId)> = permanents_of(host, ctx, objects)?
        .into_iter()
        .map(|id| (id, new))
        .collect();
    if changes.is_empty() {
        return Ok(());
    }
    host.change_control(&changes, duration, ctx.source)
        .map_err(host_err)
}

/// EXCHANGE_CONTROL (CR 701.12a, CR 701.12b, CR 613.1b): each side names exactly one
/// permanent and their controllers differ; else nothing happens. One simultaneous change for
/// the rest of the game.
fn exchange_control<H: StateHost>(
    host: &mut H,
    ctx: &EvalContext,
    first: &ObjectSelectorAST,
    second: &ObjectSelectorAST,
) -> Result<(), Interrupt> {
    let a = permanents_of(host, ctx, first)?;
    let b = permanents_of(host, ctx, second)?;
    // CR 701.12a: if the entire exchange can't be completed, no part of it occurs.
    // CR 115.3. A single instance of "target" for the pair
    // shares one slot. Both objects must still be legal.
    let (a, b) = match (a.as_slice(), b.as_slice()) {
        ([a], [b]) => (a, b),
        ([a, b], _)
            if first == second
                && matches!(
                    first,
                    ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::Target { .. })
                ) =>
        {
            (a, b)
        }
        _ => return Ok(()),
    };
    let ca = host.object(*a).and_then(|v| v.controller);
    let cb = host.object(*b).and_then(|v| v.controller);
    let (Some(ca), Some(cb)) = (ca, cb) else {
        return Ok(());
    };
    // CR 701.12b: the same controller: the exchange does nothing.
    if ca == cb || host.control_prohibited(*a, cb) || host.control_prohibited(*b, ca) {
        return Ok(());
    }
    host.change_control(&[(*a, cb), (*b, ca)], &DurationAST::Permanent, ctx.source)
        .map_err(host_err)
}

/// GOAD (CR 701.15a, CR 701.15b, CR 701.15c, CR 701.15d): each selected creature is goaded by
/// the ability's controller, unless that player already goads it; other goaders don't matter.
fn goad<H: StateHost>(
    host: &mut H,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
) -> Result<(), Interrupt> {
    let by = ctx.controller;
    for id in permanents_of(host, ctx, objects)? {
        if !host.object(id).is_some_and(|v| has_type(&v, "Creature")) {
            continue;
        }
        // CR 701.15d: the same player goading it again has no effect.
        if host.goaded_by(id).contains(&by) {
            continue;
        }
        host.goad(id, by).map_err(host_err)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// MELD, MUTATE_MERGE, MANIFEST, CLOAK
// ---------------------------------------------------------------------------------------------

/// MELD (CR 701.42a, CR 701.42b, CR 701.42c, CR 713.6): exactly two objects of the same meld
/// pair meld; otherwise they stay where they are.
fn meld<H: StateHost>(
    host: &mut H,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
) -> Result<(), Interrupt> {
    let mut ids = objects_of(host, ctx, objects)?;
    ids.sort_unstable();
    let [a, b] = ids.as_slice() else {
        // CR 701.42c: objects that can't be melded stay in their current zone.
        return Ok(());
    };
    // CR 701.42b: only the two cards of one meld pair.
    if !host.can_meld(*a, *b) {
        return Ok(());
    }
    let melded = host.meld(*a, *b).map_err(host_err)?;
    host.note_keyword_action(KeywordAction::Melded { object: melded })
        .map_err(host_err)
}

/// MUTATE_MERGE (CR 702.140a, CR 702.140b, CR 702.140c, CR 702.140d, CR 731.2b, CR 608.2b): a
/// legal target (a phased-in non-Human creature on the battlefield with the spell's owner)
/// merges with the spell, on top or under as the controller chooses; an illegal one makes the
/// spell resolve as a creature spell onto the battlefield under the controller's control.
fn mutate_merge<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    onto: &ObjectSelectorAST,
) -> Result<(), Interrupt> {
    let spells = objects_of(host, ctx, objects)?;
    let [spell] = spells.as_slice() else {
        return Ok(());
    };
    let spell = *spell;
    let Some(owner) = host.zones().object(spell).map(|r| r.owner) else {
        return Ok(());
    };
    let target = objects_of(host, ctx, onto)?.first().copied();
    // CR 702.140a, CR 608.2b: the target is a non-Human creature with the same owner.
    let legal = target.filter(|t| {
        on_battlefield(host, *t)
            && host.object(*t).is_some_and(|v| {
                has_type(&v, "Creature")
                    && !v.characteristics.subtypes.contains("Human")
                    && v.owner == owner
            })
    });
    let Some(target) = legal else {
        // CR 702.140b: it continues resolving as a creature spell and is put onto the
        // battlefield under the control of the spell's controller.
        let request = MoveRequest {
            controller: Some(ctx.controller),
            ..MoveRequest::new(ZoneKind::Battlefield)
        };
        emit_events(
            host,
            choices,
            vec![zone_change(spell, request, ZoneChangeCause::Other)],
        )?;
        return Ok(());
    };
    // CR 702.140c: the spell's controller chooses on top or on the bottom ("on top?").
    let on_top = ask_yes_no(choices, ctx, ctx.controller, "CR 702.140c", "Put it on top")?;
    // CR 731.2b: it merges; the result has not just entered the battlefield (no zone event).
    let merged = host.merge(spell, target, on_top).map_err(host_err)?;
    // CR 702.140d: "whenever this creature mutates" sees the merge.
    host.note_keyword_action(KeywordAction::Mutated { object: merged })
        .map_err(host_err)
}

/// CR 701.24a. Exiles those of `cards` that aren't there face down yet, and shuffles them as one
/// face-down pile, after which nobody knows which card is which. Gives them in their new order.
fn shuffled_pile<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    cards: Vec<ObjectId>,
) -> Result<Vec<ObjectId>, Interrupt> {
    let request = MoveRequest {
        face_down: true,
        ..MoveRequest::new(ZoneKind::Exile)
    };
    let mut pile = Vec::with_capacity(cards.len());
    let mut moves = Vec::new();
    for id in cards {
        match host.zones().object(id) {
            Some(r) if r.zone == ZoneId::Exile && r.face_down => pile.push(id),
            Some(_) => moves.push(id),
            None => {}
        }
    }
    let events = moves
        .iter()
        .map(|&id| zone_change(id, request, ZoneChangeCause::Exile))
        .collect();
    let report = emit_events(host, choices, events)?;
    pile.extend(
        moves
            .into_iter()
            .filter_map(|id| moved_to(report.as_ref(), id, ZoneKind::Exile)),
    );
    pile.retain(|id| host.zones().object(*id).is_some_and(|r| r.face_down));
    pile.sort_unstable();
    pile.dedup();
    let mut order = pile.clone();
    for i in (1..order.len()).rev() {
        let j = random_index(host, i + 1);
        order.swap(i, j);
    }
    if !host.rearrange_pile(&pile, &order) {
        pile = order;
    }
    let zones = host.zones().clone();
    host.knowledge_mut()
        .shuffle_face_down_pile(&zones, &pile)
        .map_err(knowledge_err)?;
    Ok(pile)
}

/// How MANIFEST and CLOAK put their cards onto the battlefield.
struct Pile {
    player: PlayerId,
    cloak: bool,
    /// The cards are shuffled as a face-down pile first (CR 701.24a).
    shuffled: bool,
    tapped: bool,
}

/// MANIFEST and CLOAK (CR 701.40a, CR 701.40e, CR 701.40f, CR 701.58a, CR 701.58e,
/// CR 701.58f): one card at a time, each its own face-down zone change to the battlefield under
/// the controller's control; a card the bus left where it was is not manifested; otherwise the
/// new permanent gets the MANIFEST (CLOAK) profile and the action is recorded.
fn manifest<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    pile: Pile,
) -> Result<(), Interrupt> {
    let Pile { player, cloak, .. } = pile;
    let request = MoveRequest {
        face_down: true,
        controller: Some(player),
        ..MoveRequest::new(ZoneKind::Battlefield)
    };
    // CR 701.40e, CR 701.58e: one at a time, in selector order.
    let mut cards = objects_of(host, ctx, objects)?;
    if pile.shuffled {
        cards = shuffled_pile(host, choices, cards)?;
    }
    for id in cards {
        let from = host.zones().object(id).map(|r| r.zone.kind());
        if !matches!(
            from,
            Some(ZoneKind::Library | ZoneKind::Hand | ZoneKind::Exile | ZoneKind::Graveyard)
        ) {
            continue;
        }
        let report = emit_events(
            host,
            choices,
            vec![zone_change(id, request, ZoneChangeCause::Other)],
        )?;
        // CR 701.40f, CR 701.58f: prohibited or replaced: it isn't manifested (cloaked).
        let Some(new) = moved_to(report.as_ref(), id, ZoneKind::Battlefield) else {
            continue;
        };
        if pile.tapped {
            host.entered_tapped(new).map_err(host_err)?;
        }
        if cloak {
            // CR 701.58a: a 2/2 face-down creature with ward {2}.
            host.set_face_down_profile(new, "CLOAK").map_err(host_err)?;
            host.note_keyword_action(KeywordAction::Cloaked {
                object: new,
                player,
            })
            .map_err(host_err)?;
        } else {
            // CR 701.40a: a 2/2 face-down creature with no text, name, subtypes or mana cost.
            host.set_face_down_profile(new, "MANIFEST")
                .map_err(host_err)?;
            host.note_keyword_action(KeywordAction::Manifested {
                object: new,
                player,
            })
            .map_err(host_err)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// EXPLORE, CONNIVE
// ---------------------------------------------------------------------------------------------

/// The permanents a selector names for EXPLORE or CONNIVE, each with its controller: a
/// phased-in permanent on the battlefield with its current controller, or a permanent that is
/// gone with its last known controller (CR 701.44c, CR 701.50b). Ascending, no duplicates.
fn actors_of<H: StateHost>(
    host: &H,
    ctx: &EvalContext,
    sel: &ObjectSelectorAST,
) -> Result<BTreeMap<ObjectId, PlayerId>, Interrupt> {
    let r = select_objects(env(host), ctx, sel).map_err(interp_err)?;
    let gone = r.ignored.iter().filter_map(|i| match i {
        Ignored::Gone(Referent::Object(id)) => Some(*id),
        _ => None,
    });
    let ids: BTreeSet<ObjectId> = r.items.iter().copied().chain(gone).collect();
    let mut out = BTreeMap::new();
    for id in ids {
        if host.zones().object(id).is_some() {
            // CR 702.26b: a phased-out permanent is treated as though it does not exist; an
            // object in another zone is not a permanent.
            if !on_battlefield(host, id) {
                continue;
            }
            if let Some(c) = host.object(id).and_then(|v| v.controller) {
                out.insert(id, c);
            }
        } else if let Some(v) = host.lki(id) {
            // CR 701.44c, CR 701.50b: last known information.
            out.insert(id, v.controller.unwrap_or(v.owner));
        }
    }
    Ok(out)
}

/// EXPLORE and CONNIVE ordering (CR 701.44d, CR 701.50c): the first player in APNAP order who
/// (last) controlled one or more of the remaining permanents chooses one of them and it
/// explores (connives); repeated until none remain. One permanent needs no choice.
fn keyword_actors<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    connive: Option<i64>,
) -> Result<(), Interrupt> {
    let actors = actors_of(host, ctx, objects)?;
    let mut groups: BTreeMap<PlayerId, Vec<ObjectId>> = BTreeMap::new();
    for (id, c) in &actors {
        groups.entry(*c).or_default().push(*id);
    }
    let players: Vec<PlayerId> = groups.keys().copied().collect();
    let cr = if connive.is_some() {
        "CR 701.50c"
    } else {
        "CR 701.44d"
    };
    for player in in_apnap_order(env(host), &players) {
        let mut left = groups.remove(&player).unwrap_or_default();
        while !left.is_empty() {
            let Some(next) = choose_one(host, choices, ctx, player, left.clone(), cr)? else {
                break;
            };
            left.retain(|id| *id != next);
            if let Some(n) = connive {
                connive_one(host, choices, ctx, (next, n), player)?;
            } else {
                explore_one(host, choices, ctx, next, player)?;
            }
        }
    }
    Ok(())
}

/// One explore (CR 701.44a, CR 701.44b, CR 701.44c, CR 609.3): reveal the top card of the
/// controller's library; a land goes to the hand; otherwise (a nonland card, or no card) the
/// explorer, if still on the battlefield, gets a +1/+1 counter, and the controller may put the
/// revealed nonland card into the graveyard. The explore is always recorded.
fn explore_one<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    explorer: ObjectId,
    controller: PlayerId,
) -> Result<(), Interrupt> {
    let kind = fineprint_dsl::ability::EventKind::Explore;
    if host.replace_action(choices, kind, explorer, controller)? {
        return Ok(());
    }
    let top = host
        .zones()
        .contents(ZoneId::Library(controller))
        .first()
        .copied();
    let mut nonland = None;
    if let Some(card) = top {
        let zones = host.zones().clone();
        host.knowledge_mut()
            .reveal_to_all(&zones, card)
            .map_err(knowledge_err)?;
        if host.object(card).is_some_and(|v| has_type(&v, "Land")) {
            // CR 701.44a: a land card is put into the player's hand.
            emit_events(
                host,
                choices,
                vec![zone_change(
                    card,
                    MoveRequest::new(ZoneKind::Hand),
                    ZoneChangeCause::Other,
                )],
            )?;
        } else {
            nonland = Some(card);
        }
    }
    let land_revealed = top.is_some() && nonland.is_none();
    if !land_revealed {
        // CR 701.44a: otherwise a +1/+1 counter on the exploring permanent (CR 701.44c: not
        // if it is gone).
        if on_battlefield(host, explorer) {
            add_counters(host, choices, explorer, PLUS_ONE, 1)?;
        }
        // CR 701.44a: the player may put the revealed card into the graveyard.
        if let Some(card) = nonland
            && host.zones().object(card).map(|r| r.zone) == Some(ZoneId::Library(controller))
            && ask_yes_no(
                choices,
                ctx,
                controller,
                "CR 701.44a",
                "Put the revealed card into your graveyard",
            )?
        {
            emit_events(
                host,
                choices,
                vec![zone_change(
                    card,
                    MoveRequest::new(ZoneKind::Graveyard),
                    ZoneChangeCause::Other,
                )],
            )?;
        }
    }
    // CR 701.44b: it explored, even if some or all of the actions were impossible.
    let land = top.map(|_| land_revealed);
    host.note_explored(explorer, controller, land)
        .map_err(host_err)
}

/// One connive (CR 701.50a, CR 701.50b, CR 701.50f, CR 608.2d, CR 609.3): the controller
/// draws a card (an empty library doesn't stop the draw event), then discards a card of their
/// choice (none with an empty hand); a nonland discard puts a +1/+1 counter on the conniver if
/// it is still on the battlefield. With another number, that many cards are drawn, then that many
/// discarded at once, with one counter for each nonland card among them. The connive is always
/// recorded.
fn connive_one<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    (conniver, n): (ObjectId, i64),
    controller: PlayerId,
) -> Result<(), Interrupt> {
    let kind = fineprint_dsl::ability::EventKind::Connived;
    if host.replace_action(choices, kind, conniver, controller)? {
        return Ok(());
    }
    if n > MAX_REPEATED_EVENTS {
        let kind = crate::choice::WorkLimitKind::DrawCount;
        return Err(super::above_limit(kind, "CONNIVE", n));
    }
    let n = super::count_of(n);
    // CR 608.2d: an empty library doesn't make drawing impossible. A "can't draw" effect
    // stops the draw, as for DRAW.
    // CR 121.2: one draw at a time.
    if !host.prohibited(&Prohibited::Draw(controller)) {
        let draws = super::zones::draws_left(host, choices, controller, n)?;
        for _ in 0..draws.unwrap_or(0) {
            emit_events(host, choices, vec![GameEvent::Draw { player: controller }])?;
        }
    }
    let mut hand = host.zones().contents(ZoneId::Hand(controller));
    // CR 101.2.
    if host.prohibited(&Prohibited::Discard(controller)) {
        hand.clear();
    }
    // CR 609.3: as many as there are; an empty hand: no discard.
    let cards = match n.min(hand.len()) {
        0 => Vec::new(),
        1 => choose_one(host, choices, ctx, controller, hand, "CR 701.50a")?
            .into_iter()
            .collect(),
        n => choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec: None,
                default_chooser: controller,
                candidates: hand,
                min: n,
                max: n,
                cr: "CR 701.50a",
            },
        )?,
    };
    if !cards.is_empty() {
        let nonland: Vec<ObjectId> = cards
            .iter()
            .copied()
            .filter(|&card| host.object(card).is_some_and(|v| !has_type(&v, "Land")))
            .collect();
        let discards = cards
            .into_iter()
            .map(|card| {
                zone_change(
                    card,
                    MoveRequest::new(ZoneKind::Graveyard),
                    ZoneChangeCause::Discard,
                )
            })
            .collect();
        let report = emit_events(host, choices, discards)?;
        // CR 701.50a: a nonland card discarded this way: a +1/+1 counter (CR 701.50b: not if
        // the conniver is gone).
        let counters = nonland
            .into_iter()
            .filter(|&card| moved_at_all(report.as_ref(), card))
            .count();
        if counters > 0 && on_battlefield(host, conniver) {
            let counters = i64::try_from(counters).unwrap_or(i64::MAX);
            add_counters(host, choices, conniver, PLUS_ONE, counters)?;
        }
    }
    // CR 701.50f: it connived, even if some or all of the actions were impossible.
    host.note_keyword_action(KeywordAction::Connived {
        object: conniver,
        controller,
    })
    .map_err(host_err)
}

// ---------------------------------------------------------------------------------------------
// DISCOVER, BLIGHT, WATERBEND
// ---------------------------------------------------------------------------------------------

/// DISCOVER (CR 701.57a, CR 701.57b, CR 701.57c): exile cards from the top of the library one
/// at a time until a nonland card with mana value N or less is exiled; the player may cast it
/// without paying its mana cost, else it goes to the hand; the other exiled cards go to the
/// bottom in a random order (a Fisher-Yates permutation from the state's PRNG, R3). The
/// discover is always recorded.
fn discover<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    n: &ValueExpressionAST,
) -> Result<(), Interrupt> {
    let player = ctx.controller;
    // CR 608.2h: N is determined once.
    let n = value_of(host, ctx, n)?;
    let mut exiled: Vec<ObjectId> = Vec::new();
    let mut found: Option<ObjectId> = None;
    // Each iteration removes the top card or stops, so the loop ends (bounded by the library).
    while let Some(top) = host
        .zones()
        .contents(ZoneId::Library(player))
        .first()
        .copied()
    {
        let report = emit_events(
            host,
            choices,
            vec![zone_change(
                top,
                MoveRequest::new(ZoneKind::Exile),
                ZoneChangeCause::Exile,
            )],
        )?;
        if let Some(new) = moved_to(report.as_ref(), top, ZoneKind::Exile) {
            let hit = host
                .object(new)
                .is_some_and(|v| !has_type(&v, "Land") && v.mana_value <= n);
            if hit {
                found = Some(new);
                break;
            }
            exiled.push(new);
        } else if host.zones().object(top).map(|r| r.zone) == Some(ZoneId::Library(player)) {
            // A replacement kept the card on the library: no progress is possible (CR 609.3).
            break;
        }
    }
    if let Some(card) = found {
        // CR 701.57a: the player may cast it without paying its mana cost; else to the hand.
        let cast = if ask_yes_no(
            choices,
            ctx,
            player,
            "CR 701.57a",
            "Cast the discovered card without paying its mana cost",
        )? {
            host.cast_free(choices, player, card, n)?
        } else {
            false
        };
        if !cast && host.zones().object(card).map(|r| r.zone) == Some(ZoneId::Exile) {
            emit_events(
                host,
                choices,
                vec![zone_change(
                    card,
                    MoveRequest::new(ZoneKind::Hand),
                    ZoneChangeCause::Other,
                )],
            )?;
        }
    }
    // CR 701.57a: the remaining exiled cards go on the bottom in a random order.
    let mut rest: Vec<ObjectId> = exiled
        .into_iter()
        .filter(|id| host.zones().object(*id).map(|r| r.zone) == Some(ZoneId::Exile))
        .collect();
    rest.sort_unstable();
    for i in (1..rest.len()).rev() {
        let j = random_index(host, i + 1);
        rest.swap(i, j);
    }
    let bottom = MoveRequest {
        position: Position::Bottom,
        ..MoveRequest::new(ZoneKind::Library)
    };
    for id in rest {
        emit_events(
            host,
            choices,
            vec![zone_change(id, bottom, ZoneChangeCause::Other)],
        )?;
    }
    // CR 701.57b, CR 701.57c: the player discovered; the discovered card is the hit, if any.
    host.note_keyword_action(KeywordAction::Discovered {
        player,
        discovered: found,
    })
    .map_err(host_err)
}

/// BLIGHT (CR 701.68a, CR 701.68b, CR 701.68c, CR 701.68d): the player chooses a creature they
/// control and puts N -1/-1 counters on it; with N <= 0 or no creature, they can't blight. The
/// blight is always recorded, with the chosen creature if any.
fn blight<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: PlayerId,
    n: &ValueExpressionAST,
) -> Result<(), Interrupt> {
    let n = value_of(host, ctx, n)?;
    let mut candidates = controlled_by(host, player, |v| has_type(v, "Creature"));
    candidates.retain(|id| host.can_put_counter(*id, MINUS_ONE));
    // CR 701.68b: unable to put N -1/-1 counters on a creature they control: can't blight.
    let chosen = if n <= 0 || candidates.is_empty() {
        None
    } else {
        choose_one(host, choices, ctx, player, candidates, "CR 701.68a")?
    };
    if let Some(creature) = chosen {
        add_counters(host, choices, creature, MINUS_ONE, n)?;
    }
    // CR 701.68c, CR 701.68d: recorded regardless of what events actually occurred.
    host.note_keyword_action(KeywordAction::Blighted {
        player,
        creature: chosen,
    })
    .map_err(host_err)
}

/// WATERBEND (CR 701.67a, CR 701.67c, CR 701.26a): the payer chooses up to G untapped
/// artifacts and creatures they control to tap instead of paying G generic mana; the host pays
/// the rest. Only when the cost is paid are the chosen permanents tapped (one batch) and the
/// waterbend recorded.
fn waterbend<H: StateHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    cost: &[CostAST],
) -> Result<(), Interrupt> {
    let payer = ctx.controller;
    let generic = host.generic_mana_in(cost);
    let max = usize::try_from(generic).unwrap_or(usize::MAX);
    let candidates = controlled_by(host, payer, |v| {
        !v.tapped && (has_type(v, "Artifact") || has_type(v, "Creature"))
    });
    let chosen = if max == 0 || candidates.is_empty() {
        Vec::new()
    } else {
        choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec: None,
                default_chooser: payer,
                candidates,
                min: 0,
                max,
                cr: "CR 701.67a",
            },
        )?
    };
    if !host.pay_cost_tapping(choices, payer, cost, &chosen)? {
        return Ok(());
    }
    // CR 701.26a: only untapped permanents can be tapped.
    let events: Vec<GameEvent> = chosen
        .into_iter()
        .filter(|id| on_battlefield(host, *id) && host.object(*id).is_some_and(|v| !v.tapped))
        .map(|object| GameEvent::Tap { object })
        .collect();
    emit_events(host, choices, events)?;
    // CR 701.67c: whenever that player pays a waterbend cost.
    host.note_keyword_action(KeywordAction::Waterbended { player: payer })
        .map_err(host_err)
}
