// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The control-flow family of effect instructions (REQ-DSL-010, REQ-DSL-011, SRS §14.4.5): IF,
//! FOR_EACH, REPEAT, REPEAT_WHILE, MAY, UNLESS, CHOOSE_MODE, VOTE and REMEMBER, and the
//! [`FlowHost`] seam they need beyond [`ContinuousHost`]: running a nested instruction of any
//! family and writing to Memory or the Linked Store.
//!
//! Instructions are followed in the order written (CR 608.2c); every choice is announced while
//! the effect is applied (CR 608.2d); information is read once (CR 608.2h). Loops are bounded
//! (R3): REPEAT refuses a count above [`MAX_REPEAT`], and REPEAT_WHILE raises an engine fault
//! rather than truncating when its `maxIter` is exceeded. Nothing here branches on a card (R4).

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::EventSubject;
use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::{Instruction, InstructionMode, MemoryStore, RememberSource};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST,
};

use super::continuous::ContinuousHost;
use super::{
    Prohibited, above_limit, apnap, broken, effective_spec, env, failure, first_player,
    in_apnap_order, interp_err, objects_of, players_of, random_index, reveal_to_of, u64_of,
    unsupported, value_of, wrong_family,
};
use crate::choice::definition_errors;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoicePayload, ChoiceReason, ChoiceResponse, Generated, Interrupt,
    ResolvedCandidates, ResolvedChoice, WorkLimit, WorkLimitKind, generate_request,
};
use crate::interp::{EvalContext, Ignored, Referent, eval_predicate_player, resolve_reference};

/// The largest REPEAT count (R3: bounded work); a larger count is a [`WorkLimit`], not
/// truncated.
pub(crate) const MAX_REPEAT: i64 = 4096;

/// The variable FOR_EACH binds when the instruction names none.
const DEFAULT_BIND: &str = "$it";

/// One vote (CR 701.38a, CR 701.38b): what a voter chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoteChoice {
    /// An object (OBJECTS votes).
    Object(ObjectId),
    /// A player (PLAYER votes).
    Player(PlayerId),
    /// A label (MODE votes over ENUM labels).
    Mode(String),
    /// Yes or no (YES_NO votes).
    YesNo(bool),
}

/// A value REMEMBER or VOTE writes (CR 607.1, CR 607.2d, CR 701.38a).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Remembered {
    /// An integer (`REMEMBER.value`).
    Value(i64),
    /// Objects, ascending and distinct (`REMEMBER.objects`).
    Objects(Vec<ObjectId>),
    /// Every vote, in voting order.
    Votes(Vec<(PlayerId, VoteChoice)>),
}

/// The game as the control-flow instructions see and change it (REQ-DSL-010): a
/// [`ContinuousHost`] that can also run a nested instruction of any family and write to
/// Memory or the Linked Store. The integration unit implements it on the real state.
pub trait FlowHost: ContinuousHost {
    /// Public domain for a resolution decision (CR 201.4, 205.3).
    /// The registered vocabulary must be independent of hidden zones.
    fn resolution_words(&self, _kind: ChoiceKind) -> Vec<String> {
        Vec::new()
    }

    /// The resolving spell or ability had a player make piles (CR 700.3).
    fn note_piles(&mut self) {}

    /// Registered face names meeting a requirement on types and supertypes (CR 201.4).
    fn card_names_of_type(&self, _filter: &fineprint_dsl::expr::PredicateAST) -> Vec<String> {
        Vec::new()
    }

    /// The mana cost of an object as it is or last was, and the value of its {X} (CR 202.1,
    /// 107.3). `None` if it has no mana cost.
    fn printed_mana_cost(&self, _id: ObjectId) -> Option<(fineprint_dsl::mana::ManaCostDSL, i64)> {
        None
    }

    /// Can this bound card be announced under the specified cast instruction?
    /// A host without an integrated casting pipeline cannot offer the option.
    ///
    /// # Errors
    /// Propagates errors from the live cast preflight.
    fn offer_bound_cast(&self, _ctx: &EvalContext, _cast: &Instruction) -> Result<bool, Interrupt> {
        Ok(false)
    }

    /// Runs one nested instruction of ANY family (the integration unit routes it to the six entry points; the spec host routes to the real functions).
    ///
    /// # Errors
    /// Whatever the nested instruction returns, unchanged ([`Interrupt::Pending`] included).
    fn execute_nested(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        instruction: &Instruction,
    ) -> Result<(), Interrupt>;
    /// Report one completed die roll or coin flip (CR 705, 706).
    ///
    /// # Errors
    /// Propagates trigger detection failures from the live match.
    fn record_trial(
        &mut self,
        _occurrence: crate::triggers::TriggerEvent,
    ) -> Result<(), Interrupt> {
        Ok(())
    }
    /// CR 701.38. A vote whose votes everybody knows has ended.
    ///
    /// # Errors
    /// Propagates trigger detection failures from the live match.
    fn vote_finished(&mut self, _votes: &[(PlayerId, VoteChoice)]) -> Result<(), Interrupt> {
        Ok(())
    }
    /// CR 701.38d. The additional votes of `voter`: the object of each effect, and whether the
    /// player may leave the vote out.
    ///
    /// # Errors
    /// Failures to read the rules of the live match.
    fn extra_votes(&self, _voter: PlayerId) -> Result<Vec<(Option<ObjectId>, bool)>, Interrupt> {
        Ok(Vec::new())
    }
    /// CR 701.38a. Who chooses what `voter` votes for: the voter, unless an effect names another
    /// player.
    fn vote_chooser(&self, voter: PlayerId) -> PlayerId {
        voter
    }
    /// CR 701.38. Tell the players how `voter` voted. `known_to` names the players who may know
    /// a secret vote, and is `None` for an open one.
    fn record_vote(
        &mut self,
        _voter: PlayerId,
        _vote: &VoteChoice,
        _known_to: Option<std::collections::BTreeSet<PlayerId>>,
    ) {
    }

    /// CR 614.1a. How many more dice `_player` rolls with each roll, of which as many of the lowest
    /// rolls are ignored.
    fn extra_dice(&self, _player: PlayerId) -> usize {
        0
    }
    /// CR 706.3. `_player` rolled `_results` with dice of `_faces` faces. Rules can let the player
    /// roll some of them again.
    ///
    /// # Errors
    /// The host's error, or a decision that is still open.
    fn reroll(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _player: PlayerId,
        _faces: u32,
        _results: &mut [i64],
    ) -> Result<(), Interrupt> {
        Ok(())
    }
    /// CR 706.3. The same for rules that let the player change a result.
    ///
    /// # Errors
    /// The host's error, or a decision that is still open.
    fn change_results(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _player: PlayerId,
        _results: &mut [i64],
    ) -> Result<(), Interrupt> {
        Ok(())
    }
    /// CR 614.1a. `_player` may change the `_results` of dice with `_faces` sides that were rolled
    /// at once.
    ///
    /// # Errors
    /// An unanswered choice, or a failure of the live match.
    fn exchange_results(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _player: PlayerId,
        _faces: u32,
        _results: &mut [i64],
    ) -> Result<(), Interrupt> {
        Ok(())
    }
    /// CR 614.1a. Uses up what makes the next roll of `_player` one of one die more, and gives the
    /// players who choose which of the dice to ignore, each with the source of the effect.
    ///
    /// # Errors
    /// Failures of a live match.
    fn take_ignoring(&mut self, _player: PlayerId) -> Result<Vec<(PlayerId, ObjectId)>, Interrupt> {
        Ok(vec![])
    }
    /// The place of the die among `_results` that `_chooser` ignores.
    ///
    /// # Errors
    /// Suspension for the choice.
    fn ignored_die(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _chooser: (PlayerId, ObjectId),
        _results: &[i64],
    ) -> Result<usize, Interrupt> {
        Ok(0)
    }
    /// CR 614.1a. While `_held`, a copy is one of several of the same instruction, so an effect that
    /// adds one more copy waits for the last of them.
    fn hold_more_copies(&mut self, _held: bool) {}
    /// CR 614.1a. How many more coins `_player` flips for each flip, all but one of which the
    /// player ignores.
    fn extra_coins(&self, _player: PlayerId) -> usize {
        0
    }
    /// CR 120.8. The players to whom positive damage was dealt since `mark`.
    fn damaged_players(&self, _mark: u64) -> Vec<PlayerId> {
        Vec::new()
    }

    /// CR 614.1a. `_player` begins to flip coins. Whether an effect makes all coins of this
    /// instruction come up heads and be won.
    fn coins_are_heads(&mut self, _player: PlayerId) -> bool {
        false
    }
    /// CR 120.8. Distinct permanent recipients of positive damage
    /// actually dealt since this action began, after replacements.
    fn damage_recipients(&self, _mark: u64) -> Option<Vec<ObjectId>> {
        None
    }
    /// CR 400.7j. A departed permanent and its new public card identity,
    /// if any. Tokens have no destination binding, and hidden destinations only with `hidden`. A
    /// melded or merged permanent has an entry for each of its cards, one after the other.
    fn departures(
        &self,
        _mark: u64,
        _action: &Instruction,
        _hidden: bool,
    ) -> Option<Vec<(ObjectId, Option<ObjectId>)>> {
        None
    }
    /// CR 614.6. The objects, as they were before, that a zone change since `mark` put into `zone`.
    fn arrivals(
        &self,
        _mark: u64,
        _zone: crate::zones::ZoneKind,
    ) -> std::collections::BTreeSet<ObjectId> {
        std::collections::BTreeSet::new()
    }
    /// CR 608.2c. Read a completed adjacent action in this body only.
    /// A host without an executed-event log cannot supply these measurements.
    fn measured_result(&self, _mark: u64, _action: &Instruction, _key: &str) -> Option<i64> {
        None
    }

    /// Writes to the source's Memory (`MemoryStore::Memory`) or Linked Store (`MemoryStore::Linked`) under `key`.
    ///
    /// # Errors
    /// A host failure.
    fn remember(
        &mut self,
        source: Option<ObjectId>,
        key: &str,
        into: MemoryStore,
        value: Remembered,
    ) -> Result<(), ChoiceError>;
    /// Whether the host carries out no further instruction of this resolution, because its
    /// budget is used up (SRS 12.1). Every loop then stops.
    fn work_exhausted(&self) -> bool {
        false
    }
}

/// Runs one instruction of the control-flow family (REQ-DSL-010, REQ-DSL-011): IF, FOR_EACH,
/// REPEAT, REPEAT_WHILE, MAY, UNLESS, CHOOSE_MODE, VOTE or REMEMBER (CR 608.2c, CR 608.2d,
/// CR 608.2h, CR 118.12a, CR 701.38a, CR 607.1).
///
/// # Errors
/// `Procedure("wrong instruction family: <OP> is not a flow instruction")` for any other op;
/// the pinned procedure errors of each instruction; nested failures and
/// [`Interrupt::Pending`] propagate unchanged.
pub fn execute_flow_instruction<H: FlowHost>(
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
        Instruction::If {
            cond,
            then,
            otherwise,
        } => if_(host, choices, ctx, cond, then, otherwise.as_deref()),
        Instruction::RandomTrial { .. } => random_trial(host, choices, ctx, instruction),
        Instruction::LibraryUntil { .. } => library_until(host, choices, ctx, instruction),
        Instruction::FollowMove {
            bind,
            body,
            before,
            controller_bind,
            previous_bind,
            bind_hidden: _,
            arrived_in,
            every_player,
        } if before.is_some()
            || controller_bind.is_some()
            || previous_bind.is_some()
            || arrived_in.is_some() =>
        {
            follow_departures(
                host,
                choices,
                ctx,
                bind,
                body,
                (before.as_ref(), *arrived_in, *every_player),
                (controller_bind.as_deref(), previous_bind.as_deref()),
            )
        }
        Instruction::FollowMove { bind, body, .. }
        | Instruction::FollowDamage { bind, body, .. } => {
            let (action, rest) = body
                .split_first()
                .ok_or_else(|| unsupported("missing action"))?;
            // CR 400.7j. Exclude unrelated entries from the same event batch.
            let entering = match action {
                Instruction::Move {
                    objects,
                    to_zone: fineprint_dsl::expr::Zone::Battlefield,
                    ..
                }
                | Instruction::Manifest { objects, .. }
                | Instruction::Cloak { objects, .. } => Some(objects_of(host, ctx, objects)?),
                _ => None,
            };
            let mark = host.event_mark();
            host.execute_nested(choices, ctx, action)?;
            if host.work_exhausted() {
                return Ok(());
            }
            if matches!(instruction, Instruction::FollowDamage { players: true, .. }) {
                let hit = host.damaged_players(mark);
                let hit = in_apnap_order(env(host), &hit);
                let mut scope = ctx.clone();
                let hit = hit.into_iter().map(Referent::Player).collect();
                scope.bindings.insert(bind.clone(), hit);
                return run_body(host, choices, &scope, rest);
            }
            let mut moved = None;
            let objects = if matches!(instruction, Instruction::FollowDamage { .. }) {
                host.damage_recipients(mark)
            } else {
                let hidden = matches!(
                    instruction,
                    Instruction::FollowMove {
                        bind_hidden: Some(true),
                        ..
                    }
                );
                host.departures(mark, action, hidden).map(|changes| {
                    let changes = changes
                        .into_iter()
                        .filter(|(old, _)| entering.as_ref().is_none_or(|e| e.contains(old)))
                        .collect::<Vec<_>>();
                    let mut old: Vec<_> = changes.iter().map(|(old, _)| *old).collect();
                    old.dedup();
                    moved = Some(old.len());
                    let mut ids = changes
                        .into_iter()
                        .filter_map(|(_, new)| new)
                        .collect::<Vec<_>>();
                    ids.sort_unstable();
                    ids.dedup();
                    ids
                })
            }
            .ok_or_else(|| unsupported("missing action journal"))?;
            let mut scope = ctx.clone();
            if let Some(moved) = moved {
                // A token or a card that is no longer visible counts too.
                scope.chosen.insert(
                    "resolution.movedCount".into(),
                    crate::interp::ChosenValue::Number(moved as i64),
                );
            }
            scope.bindings.insert(
                bind.clone(),
                objects.into_iter().map(Referent::Object).collect(),
            );
            run_body(host, choices, &scope, rest)
        }
        Instruction::ChooseFrom {
            each_chooser: Some(_),
            ..
        } => gather_objects(host, choices, ctx, instruction),
        // CR 122.1. Every kind of counter in turn, without a question.
        Instruction::ChooseFrom {
            each: true,
            choice,
            bind,
            body,
            ..
        } => {
            let Some(ChoiceCandidates::Selector(selector)) = &choice.candidates else {
                return Err(broken("each kind of counter needs a SELECTOR"));
            };
            for kind in counter_kinds(host, ctx, selector)? {
                let mut inner = ctx.clone();
                // CR 122.6. How many of that kind the event of the trigger put.
                if let ObjectSelectorAST::Ref(ReferenceAST::Bound { var }) = selector
                    && let Some(put @ crate::interp::ChosenValue::Number(_)) =
                        ctx.chosen.get(&crate::triggers::event_kind_key(var, &kind))
                {
                    let key = format!("resolution.number.{bind}");
                    inner.chosen.insert(key, put.clone());
                }
                inner
                    .chosen
                    .insert(bind.clone(), crate::interp::ChosenValue::Word(kind));
                run_body(host, choices, &inner, body)?;
            }
            Ok(())
        }
        Instruction::ChooseFrom {
            choice,
            bind,
            body,
            pile_chooser,
            ..
        } => choose_from(
            host,
            choices,
            ctx,
            choice,
            bind,
            body,
            pile_chooser.as_ref(),
        ),
        Instruction::ForEach {
            iterator,
            bind,
            include_gone,
            body,
        } => {
            let bind = (bind.as_deref(), *include_gone);
            for_each(host, choices, ctx, iterator, bind, body)
        }
        Instruction::Repeat {
            times,
            body,
            with_x,
        } => repeat(host, choices, ctx, times, body, with_x.as_ref()),
        Instruction::RepeatWhile {
            cond,
            max_iter,
            body,
        } => repeat_while(host, choices, ctx, cond, max_iter.get(), body),
        Instruction::May {
            player,
            bind: None,
            body,
        } => may(host, choices, ctx, player, body),
        Instruction::May {
            player,
            bind: Some(var),
            body,
        } => {
            // CR 101.4, 701.23i. Take all decisions before running the
            // shared action. Replay reconstructs exactly this local group.
            let mut agreed = Vec::new();
            for p in players_of(host, ctx, player)? {
                // The body names the one who decides by the variable.
                let decider = PlayerSelectorAST::Ref(ReferenceAST::Bound { var: var.clone() });
                let words = super::describe::optional_part(&decider, body);
                if ask_about(choices, ctx, p, "CR 608.2d", words)? {
                    agreed.push(Referent::Player(p));
                }
            }
            if agreed.is_empty() {
                return Ok(());
            }
            let mut inner = ctx.clone();
            inner.bindings.insert(var.clone(), agreed);
            run_body(host, choices, &inner, body)
        }
        Instruction::Unless {
            first_payer: Some(var),
            payer,
            cost,
            body,
            if_paid,
            ..
        } => {
            // CR 101.4, 118.12. One offer ends as soon as a player
            // pays. No subsequent player can pay for a duplicate effect.
            for p in players_of(host, ctx, payer)? {
                let mut paid = ctx.clone();
                if host.pay_resolution_cost(choices, p, cost, false, &mut paid)? {
                    paid.bindings.insert(var.clone(), vec![Referent::Player(p)]);
                    return run_body(host, choices, &paid, if_paid.as_deref().unwrap_or_default());
                }
            }
            run_body(host, choices, ctx, body)
        }
        Instruction::Unless {
            unpaid_bind: Some(var),
            payer,
            cost,
            body,
            ..
        } => {
            // CR 101.4, 118.12a. Resolve payments in APNAP order. A
            // shared action, such as a sacrifice, occurs once for the
            // entire group after the last player has decided.
            let mut unpaid = Vec::new();
            for p in players_of(host, ctx, payer)? {
                if !host.pay_resolution_cost(choices, p, cost, false, &mut ctx.clone())? {
                    unpaid.push(Referent::Player(p));
                }
            }
            if unpaid.is_empty() {
                return Ok(());
            }
            let mut inner = ctx.clone();
            inner.bindings.insert(var.clone(), unpaid);
            run_body(host, choices, &inner, body)
        }
        Instruction::Unless {
            unpaid_bind: None,
            first_payer: None,
            mana_cost_of,
            mana_cost_less,
            cost_x,
            cost_times,
            mandatory,
            payer,
            cost,
            body,
            if_paid,
        } => {
            // CR 107.3, 608.2h. The payment's definition is evaluated
            // before activating any mana abilities or moving any resources.
            let mut local = ctx.clone();
            if let Some(expression) = cost_x {
                local.x = Some(value_of(host, ctx, expression)?.max(0));
            }
            let mut success = local.clone();
            // CR 118.6, 202.1. The printed cost of an object, which is unpayable if it has none.
            // Its X is its own, not that of this instruction.
            let printed = match mana_cost_of {
                None => None,
                Some(reference) => {
                    let object = crate::interp::information_sources(env(host), ctx, reference)
                        .map_err(interp_err)?
                        .into_iter()
                        .find_map(|r| match r {
                            Referent::Object(id) => Some(id),
                            Referent::Player(_) => None,
                        });
                    let Some((mana, x)) = object.and_then(|id| host.printed_mana_cost(id)) else {
                        return run_body(host, choices, &local, body);
                    };
                    success.x = Some(x);
                    let mana = less_generic(mana, mana_cost_less.unwrap_or(0));
                    Some([fineprint_dsl::ability::CostAST::PayMana { mana }])
                }
            };
            let repeated = match cost_times {
                None => None,
                Some(times) => {
                    let times = u64::try_from(value_of(host, ctx, times)?).unwrap_or(0);
                    let Some(whole) = crate::casting::repeated_cost(cost, times) else {
                        return run_body(host, choices, &local, body);
                    };
                    Some(whole)
                }
            };
            let written = repeated.as_deref().unwrap_or(cost.as_slice());
            let required = *mandatory == Some(true)
                || body.is_empty() && life_already_chosen(cost_x.as_ref(), written);
            let paid = match first_player(host, ctx, payer)? {
                Some(p) => host.pay_resolution_cost(
                    choices,
                    p,
                    printed.as_ref().map_or(written, |c| c.as_slice()),
                    required,
                    &mut success,
                )?,
                None => false,
            };
            success.x = local.x;
            if paid {
                run_body(
                    host,
                    choices,
                    &success,
                    if_paid.as_deref().unwrap_or_default(),
                )
            } else {
                run_body(host, choices, &local, body)
            }
        }
        Instruction::ChooseMode {
            chooser,
            min,
            max,
            modes,
            hidden,
            random,
        } => {
            let how = (*hidden == Some(true), *random == Some(true));
            choose_mode(host, choices, ctx, (chooser, how), (*min, *max), modes)
        }
        Instruction::Vote {
            voters,
            choice,
            store,
            controller_first,
            voter_bind,
        } => vote(
            host,
            choices,
            ctx,
            (voters, voter_bind.as_deref()),
            choice,
            store,
            *controller_first == Some(true),
        ),
        Instruction::Remember { key, into, source } => remember(host, ctx, key, *into, source),
        other => Err(wrong_family("flow", other.name())),
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

// CR 119.4, 608.2d. "Pay any amount of life": choosing the number was the decision, so the
// payment of that much life isn't offered a second time.
fn life_already_chosen(
    cost_x: Option<&ValueExpressionAST>,
    cost: &[fineprint_dsl::ability::CostAST],
) -> bool {
    use fineprint_dsl::ability::CostAST;
    matches!(cost_x, Some(ValueExpressionAST::Memory(key)) if key.starts_with("resolution.number."))
        && matches!(
            cost,
            [CostAST::PayLife {
                amount: ValueExpressionAST::X
            }]
        )
}

// CR 105.4, 201.4, 205.3. A name is one registered string, including
// punctuation. The generic name validator checks syntax only, so also
// validate membership in the same public catalog used for the default.
pub(crate) fn choose_word<H: FlowHost>(
    host: &H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    spec: &ChoiceSpec,
    chooser: PlayerId,
) -> Result<String, Interrupt> {
    use crate::choice::ChoiceValue;
    let mut words = if spec.kind == ChoiceKind::Color {
        fineprint_dsl::mana::Color::ALL
            .into_iter()
            .map(|color| color.letter().to_string())
            .filter(|color| match &spec.candidates {
                None => true,
                Some(ChoiceCandidates::Enum(words)) => words.contains(color),
                _ => false,
            })
            .collect()
    } else {
        let mut words = if let Some(filter) = spec.card_name_type() {
            host.card_names_of_type(filter)
        } else if let Some(ChoiceCandidates::Enum(words)) = &spec.candidates
            && matches!(spec.kind, ChoiceKind::CreatureType | ChoiceKind::CardType)
        {
            // CR 608.2d. A closed list: "a basic land type", "artifact or creature".
            words.clone()
        } else if let (ChoiceKind::CreatureType, Some(ChoiceCandidates::Selector(among))) =
            (spec.kind, &spec.candidates)
        {
            // The most prevalent creature types among those cards.
            let ids = objects_of(host, ctx, among)?;
            crate::interp::most_common_types(host, &ids)
                .into_iter()
                .collect()
        } else if spec.candidates.is_some() {
            return Err(unsupported("unsupported word restriction"));
        } else {
            host.resolution_words(spec.kind)
        };
        words.sort_unstable();
        words.dedup();
        words
    };
    let first = words
        .first()
        .ok_or_else(|| unsupported("empty choice domain"))?;
    let name = spec.kind == ChoiceKind::CardName;
    let (domain, default) = if name {
        (
            ResolvedCandidates::None,
            Some(ChoiceResponse::SubmitCardName {
                name: first.clone(),
            }),
        )
    } else {
        (
            ResolvedCandidates::Strings(std::mem::take(&mut words)),
            None,
        )
    };
    let mut request = resolved(ctx, chooser, domain, 1, 1, vec![], "CR 608.2d");
    request.default = default;
    let Generated::Ask(prompt) = generate_request(choices.next_request_id(), spec, request)? else {
        return Err(broken("expected a public choice"));
    };
    match choices.ask(prompt)? {
        ChoiceResponse::SubmitCardName { name: word }
            if name && words.binary_search(&word).is_ok() =>
        {
            Ok(word)
        }
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(word),
        } if !name => Ok(word),
        _ => Err(Interrupt::Error(ChoiceError::Invalid {
            request_id: choices.last_request_id(),
            explanation: "expected a registered word".into(),
        })),
    }
}

/// CR 101.4, 608.2d, 609.3. Collect the choices in turn order before
/// applying a single result. Other players still control the same objects
/// during their decisions. A multitype permanent can be selected for more
/// than one type, but belongs to the combined group only once.
fn gather_objects<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    let Instruction::ChooseFrom {
        choice,
        bind,
        body,
        each_chooser: Some(player),
        also_choose,
        start_with_controller,
        pile_chooser: None,
        each: _,
    } = instruction
    else {
        return Err(broken("expected per-player selections"));
    };
    let Some(ChoiceCandidates::Selector(first)) = &choice.candidates else {
        return Err(broken("eachChooser needs object candidates"));
    };
    let participants = players_of(host, ctx, &choice.chooser)?;
    let mut order = apnap(env(host));
    if *start_with_controller == Some(true)
        && let Some(start) = order.iter().position(|who| *who == ctx.controller)
    {
        order.rotate_left(start);
    }
    let mut inner = ctx.clone();
    let mut spec = choice.clone();
    spec.chooser = PlayerSelectorAST::Ref(ReferenceAST::Bound {
        var: player.clone(),
    });
    let mut selected = std::collections::BTreeSet::new();
    for who in order.into_iter().filter(|p| participants.contains(p)) {
        inner
            .bindings
            .insert(player.clone(), vec![Referent::Player(who)]);
        for selector in std::iter::once(first).chain(also_choose.iter().flatten()) {
            let candidates = objects_of(host, &inner, selector)?;
            let (min, max) = super::zones::spec_bounds(host, &inner, &spec, candidates.len())?;
            selected.extend(super::choose_objects(
                host,
                choices,
                &inner,
                super::ObjectChoice {
                    spec: Some(&spec),
                    default_chooser: who,
                    candidates,
                    min,
                    max,
                    cr: "CR 101.4",
                },
            )?);
        }
    }
    let mut result = ctx.clone();
    result.bindings.insert(
        bind.clone(),
        selected.into_iter().map(Referent::Object).collect(),
    );
    run_body(host, choices, &result, body)
}

/// CR 122.1. The kinds of counters on the objects and players of `selector` now. The variable that a
/// trigger bound to the `kinds` of its event names those kinds instead (CR 603.2c).
fn counter_kinds<H: FlowHost>(
    host: &mut H,
    ctx: &EvalContext,
    selector: &ObjectSelectorAST,
) -> Result<std::collections::BTreeSet<String>, Interrupt> {
    if let ObjectSelectorAST::Ref(ReferenceAST::Bound { var }) = selector {
        let prefix = crate::triggers::event_kind_key(var, "");
        let put: std::collections::BTreeSet<String> = (ctx.chosen.keys())
            .filter_map(|key| key.strip_prefix(&prefix))
            .map(str::to_owned)
            .collect();
        if !put.is_empty() {
            return Ok(put);
        }
    }
    let mut kinds = std::collections::BTreeSet::new();
    for id in objects_of(host, ctx, selector)? {
        if let Some(view) = host.object(id) {
            let held = view.counters.into_iter().filter(|(_, n)| *n > 0);
            kinds.extend(held.map(|(kind, _)| kind));
        }
    }
    // A reference can name a player, who has counters too.
    if let ObjectSelectorAST::Ref(reference) = selector {
        let named = crate::interp::resolve_reference(super::env(host), ctx, reference)
            .map_err(super::interp_err)?;
        for item in named.items {
            if let Referent::Player(p) = item {
                kinds.extend(host.player_counter_kinds(p));
            }
        }
    }
    Ok(kinds)
}

/// CR 115.10, 608.2d, 608.2h. A single resolution decision, independent
/// of target legality. Fix the group before entering the nested instructions.
/// The outer context never acquires the inner binding.
/// The variable of the source of damage that a player chooses.
const PICKED_SOURCE: &str = "$pickedSource";

fn choose_from<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    spec: &ChoiceSpec,
    bind: &str,
    body: &[Instruction],
    pile_chooser: Option<&PlayerSelectorAST>,
) -> Result<(), Interrupt> {
    if spec.kind == ChoiceKind::Number {
        // CR 107.1b–c and 608.2d. Evaluate once for this chooser,
        // including when an enclosing FOR_EACH supplies a fresh player.
        let Some(chooser) = first_player(host, ctx, &spec.chooser)? else {
            return Ok(());
        };
        let bound = |value: &ValueExpressionAST| value_of(host, ctx, value).map(|n| n.max(0));
        let min = spec.min.as_ref().map(bound).transpose()?.unwrap_or(0);
        let max = bound(
            spec.max
                .as_ref()
                .ok_or_else(|| broken("missing numeric choice maximum"))?,
        )?;
        if min > max {
            return Err(broken("no legal value in numeric choice"));
        }
        let selected = if min == max {
            min
        } else {
            let request = resolved(
                ctx,
                chooser,
                ResolvedCandidates::None,
                min as u64,
                max as u64,
                vec![],
                "CR 608.2d",
            );
            let Generated::Ask(prompt) =
                generate_request(choices.next_request_id(), spec, request)?
            else {
                return Err(broken("expected a public numeric choice"));
            };
            match choices.ask(prompt)? {
                ChoiceResponse::SubmitChoiceValue {
                    value: crate::choice::ChoiceValue::Number(n),
                } if (min..=max).contains(&n) => n,
                _ => return Err(broken("numeric choice outside bounds")),
            }
        };
        let mut inner = ctx.clone();
        inner.chosen.insert(
            format!("resolution.number.{bind}"),
            crate::interp::ChosenValue::Number(selected),
        );
        return run_body(host, choices, &inner, body);
    }
    if matches!(
        spec.kind,
        ChoiceKind::Color | ChoiceKind::CreatureType | ChoiceKind::CardType | ChoiceKind::CardName
    ) {
        let Some(chooser) = first_player(host, ctx, &spec.chooser)? else {
            return Ok(());
        };
        let word = choose_word(host, choices, ctx, spec, chooser)?;
        let mut inner = ctx.clone();
        inner
            .chosen
            .insert(bind.to_owned(), crate::interp::ChosenValue::Word(word));
        return run_body(host, choices, &inner, body);
    }
    if let (ChoiceKind::CounterKind, Some(ChoiceCandidates::Selector(selector))) =
        (spec.kind, &spec.candidates)
    {
        let kinds = counter_kinds(host, ctx, selector)?;
        let Some(chooser) = first_player(host, ctx, &spec.chooser)? else {
            return Ok(());
        };
        let kinds: Vec<String> = kinds.into_iter().collect();
        let word = match kinds.as_slice() {
            [] => return Ok(()),
            [only] => only.clone(),
            _ => {
                let domain = ResolvedCandidates::Strings(kinds.clone());
                let request = resolved(ctx, chooser, domain, 1, 1, vec![], "CR 608.2d");
                let Generated::Ask(prompt) =
                    generate_request(choices.next_request_id(), spec, request)?
                else {
                    return Err(broken("expected a public choice"));
                };
                match choices.ask(prompt)? {
                    ChoiceResponse::SubmitChoiceValue {
                        value: crate::choice::ChoiceValue::Text(word),
                    } if kinds.contains(&word) => word,
                    _ => return Err(failure("expected a kind of counter")),
                }
            }
        };
        let mut inner = ctx.clone();
        inner
            .chosen
            .insert(bind.to_owned(), crate::interp::ChosenValue::Word(word));
        return run_body(host, choices, &inner, body);
    }
    if spec.kind == ChoiceKind::Player
        && let Some(candidates) = &spec.candidates
    {
        let Some(chooser) = first_player(host, ctx, &spec.chooser)? else {
            return Ok(());
        };
        let mut candidates = match candidates {
            ChoiceCandidates::Players(players) => players_of(host, ctx, players)?,
            // The players that a predicate describes, as in VOTE.
            ChoiceCandidates::Selector(ObjectSelectorAST::Filter(filter)) => {
                described_players(host, ctx, filter)?
            }
            _ => {
                return Err(unsupported(
                    "CHOOSE_FROM PLAYER needs PLAYERS or a predicate",
                ));
            }
        };
        candidates.sort_unstable();
        candidates.dedup();
        let selected = match candidates.as_slice() {
            [] => return Ok(()),
            [only] => *only,
            _ => {
                let request = resolved(
                    ctx,
                    chooser,
                    ResolvedCandidates::Players(candidates.clone()),
                    1,
                    1,
                    reveal_to_of(host, ctx, Some(spec))?,
                    "CR 608.2d",
                );
                match generate_request(choices.next_request_id(), spec, request)? {
                    Generated::Random => candidates[random_index(host, candidates.len())],
                    Generated::Ask(request) => match choices.ask(request)? {
                        ChoiceResponse::SubmitPlayer { player } if candidates.contains(&player) => {
                            player
                        }
                        _ => return Err(failure("expected an eligible player")),
                    },
                }
            }
        };
        let mut inner = ctx.clone();
        inner
            .bindings
            .insert(bind.to_owned(), vec![Referent::Player(selected)]);
        return run_body(host, choices, &inner, body);
    }
    let Some(ChoiceCandidates::Selector(selector)) = &spec.candidates else {
        return Err(unsupported("CHOOSE_FROM needs object candidates"));
    };
    // CR 609.7. "A source of your choice" is chosen for what it is as a source of damage.
    let as_source = (bind == PICKED_SOURCE).then(|| {
        let mut ctx = ctx.clone();
        ctx.bindings.insert(crate::interp::AS_SOURCE.into(), vec![]);
        ctx
    });
    let mut candidates = objects_of(host, as_source.as_ref().unwrap_or(ctx), selector)?;
    if chooses_damage_source(spec, body) {
        // CR 609.7a. A source can also be what an object on the stack or a waiting trigger
        // refers to, wherever it is now.
        let ObjectSelectorAST::Filter(filter) = selector else {
            return Err(unsupported("a damage source is chosen with a filter"));
        };
        for id in host.referenced_damage_sources() {
            let fits = host.object(id).or_else(|| host.lki(id)).is_some_and(|o| {
                filter.predicate.as_deref().is_none_or(|p| {
                    crate::interp::eval_predicate_object(env(host), ctx, p, &o).unwrap_or(false)
                })
            });
            if fits && !candidates.contains(&id) {
                candidates.push(id);
            }
        }
    }
    if let Some(picker) = pile_chooser {
        let Some(who) = first_player(host, ctx, picker)? else {
            return Ok(());
        };
        let Some(divider) = first_player(host, ctx, &spec.chooser)? else {
            return Ok(());
        };
        host.note_piles();
        let mut inner = ctx.clone();
        inner.bindings.insert(
            bind.to_owned(),
            choose_pile(host, choices, ctx, spec, candidates, divider, who)?,
        );
        return run_body(host, choices, &inner, body);
    }
    // CR 608.2d, 608.2g. This decision is which spell to cast. Do
    // not expose impossible choices (lands, no legal targets, etc.).
    if let [
        cast @ Instruction::CastFrom {
            objects: ObjectSelectorAST::Ref(ReferenceAST::Bound { var }),
            ..
        },
    ] = body
        && var == bind
    {
        let mut legal = Vec::with_capacity(candidates.len());
        let mut local = ctx.clone();
        for id in candidates {
            local
                .bindings
                .insert(bind.to_owned(), vec![Referent::Object(id)]);
            if host.offer_bound_cast(&local, cast)? {
                legal.push(id);
            }
        }
        candidates = legal;
    }
    let (min, max) = super::zones::spec_bounds(host, ctx, spec, candidates.len())?;
    let selected = super::choose_objects(
        host,
        choices,
        ctx,
        super::ObjectChoice {
            spec: Some(spec),
            default_chooser: ctx.controller,
            candidates,
            min,
            max,
            cr: "CR 608.2d",
        },
    )?;
    let mut inner = ctx.clone();
    inner.bindings.insert(
        bind.to_owned(),
        selected.into_iter().map(Referent::Object).collect(),
    );
    run_body(host, choices, &inner, body)
}

/// Whether `spec` picks "a source of your choice" for a change to damage that `body` starts.
fn chooses_damage_source(spec: &ChoiceSpec, body: &[Instruction]) -> bool {
    use fineprint_dsl::ability::{RuleKind, StaticEffect};
    use fineprint_dsl::expr::Zone;
    let Some(ChoiceCandidates::Selector(ObjectSelectorAST::Filter(filter))) = &spec.candidates
    else {
        return false;
    };
    filter
        .zones
        .as_ref()
        .is_some_and(|z| z.contains(&Zone::Stack) && z.contains(&Zone::Command))
        && body.iter().any(|i| {
            matches!(i, Instruction::CreateContinuousEffect { effects, .. }
            if effects.iter().any(|e| {
                matches!(e, StaticEffect::Rule(r) if r.kind == RuleKind::DamageRule)
            }))
        })
}

// CR 700.3. Either pile can be empty. A private division makes
// exactly the selected subset public after the divider commits.
// Labels list public names in sorted order, never positions or IDs.
fn choose_pile<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    spec: &ChoiceSpec,
    mut candidates: Vec<ObjectId>,
    divider: PlayerId,
    picker: PlayerId,
) -> Result<Vec<Referent>, Interrupt> {
    use crate::choice::ChoiceValue;
    candidates.sort_unstable();
    candidates.dedup();
    let players = env(host).players();
    let private = spec.hidden == Some(true);
    if !players.contains(&divider)
        || !players.contains(&picker)
        || candidates.iter().any(|&id| {
            players.iter().any(|&p| {
                (!private || p == divider)
                    && !host
                        .knowledge()
                        .can_identify(host.zones(), p, id)
                        .unwrap_or(false)
            })
        })
    {
        return Err(unsupported("unidentified pile members"));
    }
    let (_, max) = super::zones::spec_bounds(host, ctx, spec, candidates.len())?;
    let first = super::choose_objects(
        host,
        choices,
        ctx,
        super::ObjectChoice {
            spec: Some(spec),
            default_chooser: divider,
            candidates: candidates.clone(),
            min: 0,
            max,
            cr: "CR 700.3",
        },
    )?;
    let second: Vec<_> = candidates
        .into_iter()
        .filter(|id| first.binary_search(id).is_err())
        .collect();
    if private {
        let zones = host.zones().clone();
        for &id in &first {
            host.knowledge_mut()
                .reveal_to_all(&zones, id)
                .map_err(super::knowledge_err)?;
        }
    }
    let label = |n: &str, ids: &[ObjectId]| -> Result<String, Interrupt> {
        let mut cards = Vec::with_capacity(ids.len());
        for &id in ids {
            let view = host
                .object(id)
                .ok_or_else(|| broken("missing public pile member"))?;
            let names: Vec<_> = view.characteristics.names.into_iter().collect();
            let label = if names.is_empty() {
                "Unnamed card".to_owned()
            } else {
                names.join(" / ")
            };
            cards.push(label.replace(char::is_control, " "));
        }
        cards.sort_unstable();
        Ok(if cards.is_empty() {
            format!("{n} (empty)")
        } else {
            format!("{n} ({}) — {}", cards.len(), cards.join(", "))
        })
    };
    let options = if private {
        vec![
            label("Face-up pile", &first)?,
            format!("Face-down pile ({})", second.len()),
        ]
    } else {
        vec![label("Pile 1", &first)?, label("Pile 2", &second)?]
    };
    let r = resolved(
        ctx,
        picker,
        ResolvedCandidates::Strings(options.clone()),
        1,
        1,
        vec![],
        "CR 700.3",
    );
    let Generated::Ask(prompt) = generate_request(
        choices.next_request_id(),
        &default_spec(ChoiceKind::Pile),
        r,
    )?
    else {
        return Err(broken("expected a pile choice"));
    };
    let ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Text(name),
    } = choices.ask(prompt)?
    else {
        return Err(failure("expected a pile"));
    };
    let pile = if name == options[0] {
        first
    } else if name == options[1] {
        second
    } else {
        return Err(failure("unknown pile"));
    };
    Ok(pile.into_iter().map(Referent::Object).collect())
}

// CR 705.1. The caller chooses a face before the game consumes a
// random value. A suspended choice therefore cannot disclose a result.
fn coin_call(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    who: PlayerId,
) -> Result<bool, Interrupt> {
    let spec = default_spec(ChoiceKind::Mode);
    let request = resolved(
        ctx,
        who,
        ResolvedCandidates::Strings(vec!["Heads".into(), "Tails".into()]),
        1,
        1,
        Vec::new(),
        "CR 705.1",
    );
    let Generated::Ask(prompt) = generate_request(choices.next_request_id(), &spec, request)?
    else {
        return Err(failure("the player must call the coin"));
    };
    if let ChoiceResponse::SelectModes { modes } = choices.ask(prompt)? {
        match modes.as_slice() {
            [0] => return Ok(true),
            [1] => return Ok(false),
            _ => {}
        }
    }
    Err(failure("choose heads or tails"))
}
/// The most dice or coins of one instruction.
const MOST_THROWS: usize = 4096;

/// One die or coin of a trial: the natural number of a die, or 1 for a won flip and for uncalled
/// heads.
struct Throw {
    result: i64,
    heads: bool,
}

/// CR 608.2d. Whether `who` takes the first of two results.
fn pick_first(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    who: PlayerId,
    offered: Vec<String>,
) -> Result<bool, Interrupt> {
    let spec = default_spec(ChoiceKind::Mode);
    let request = resolved(
        ctx,
        who,
        ResolvedCandidates::Strings(offered),
        1,
        1,
        Vec::new(),
        "CR 608.2d",
    );
    let Generated::Ask(prompt) = generate_request(choices.next_request_id(), &spec, request)?
    else {
        return Err(failure("the player must choose a result"));
    };
    match choices.ask(prompt)? {
        ChoiceResponse::SelectModes { modes } => Ok(modes.as_slice() == [0]),
        _ => Err(failure("expected a result")),
    }
}

/// CR 705.1. One flip. The player calls it unless only heads and tails matter.
fn flip<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    who: PlayerId,
    (called, sure): (bool, bool),
) -> Result<Throw, Interrupt> {
    use crate::triggers::{EventField, TriggerEvent};
    use fineprint_dsl::ability::{EventKind, FilterValue};
    // Coins that are sure to come up heads are won whatever the call.
    let call = (called && !sure)
        .then(|| coin_call(choices, ctx, who))
        .transpose()?;
    let mut heads = sure || host.random_below(2) == 0;
    // "Instead flip two coins and ignore one": the player keeps either side that came up.
    let extra = if sure { 0 } else { host.extra_coins(who) };
    let sides: Vec<bool> = (0..extra).map(|_| host.random_below(2) == 0).collect();
    if sides.iter().any(|side| *side != heads) {
        let offered = vec!["HEADS".to_owned(), "TAILS".to_owned()];
        heads = pick_first(choices, ctx, who, offered)?;
    }
    let good = call.is_none_or(|call| call == heads) && (called || heads);
    let mut event = TriggerEvent::new(vec![EventKind::FlippedCoin])
        .with_field("heads", EventField::Value(FilterValue::Bool(heads)));
    if called {
        event = event.with_field("won", EventField::Value(FilterValue::Bool(good)));
    }
    let result = i64::from(good);
    record(host, ctx, who, event, result)?;
    Ok(Throw { result, heads })
}

/// CR 705.1. Whether a coin that `who` flips without a call comes up heads.
pub(crate) fn coin_side<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    who: PlayerId,
) -> Result<bool, Interrupt> {
    let sure = host.coins_are_heads(who);
    Ok(flip(host, choices, ctx, who, (false, sure))?.heads)
}

fn record<H: FlowHost>(
    host: &mut H,
    ctx: &EvalContext,
    who: PlayerId,
    event: crate::triggers::TriggerEvent,
    result: i64,
) -> Result<(), Interrupt> {
    use crate::triggers::EventField;
    use fineprint_dsl::ability::FilterValue;
    host.record_trial(
        event
            .with_player(who)
            .with_field("player", EventField::Player(who))
            .with_field("result", EventField::Value(FilterValue::Int(result)))
            .with_object(ctx.source, ctx.source),
    )
}

/// CR 706.3. Rolls `count` dice at once. A die that is ignored was never rolled: only the others
/// make events and results. `keep` picks one result, and `add` changes it.
fn roll<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    who: PlayerId,
    faces: u32,
    (count, keep, add): (usize, Option<fineprint_dsl::effect::TrialKeep>, i64),
) -> Result<(Vec<Throw>, Option<i64>), Interrupt> {
    use crate::triggers::{EventField, TriggerEvent};
    use fineprint_dsl::ability::{EventKind, FilterValue};
    use fineprint_dsl::effect::TrialKeep;
    if count == 0 {
        return Ok((vec![], None));
    }
    // "Instead roll that many dice plus one and ignore the lowest roll", once for each source.
    let extra = host.extra_dice(who);
    // "The next time that player would roll": one more die for each, and someone ignores one.
    let ignoring = host.take_ignoring(who)?;
    let mut naturals = Vec::new();
    for _ in 0..count.saturating_add(extra).saturating_add(ignoring.len()) {
        let raw = i64::try_from(host.random_below(u64::from(faces)))
            .map_err(|_| broken("invalid die face"))?;
        naturals.push(raw + 1);
    }
    for _ in 0..extra {
        let lowest = (0..naturals.len()).min_by_key(|&i| naturals[i]);
        naturals.remove(lowest.unwrap_or_default());
    }
    for chooser in ignoring {
        let ignored = host.ignored_die(choices, chooser, &naturals)?;
        if ignored < naturals.len() {
            naturals.remove(ignored);
        }
    }
    let mut other = None;
    match keep {
        Some(TrialKeep::Highest) => naturals = naturals.iter().copied().max().into_iter().collect(),
        Some(TrialKeep::Lowest) => naturals = naturals.iter().copied().min().into_iter().collect(),
        Some(TrialKeep::Chosen) => {
            let [first, second] = naturals[..] else {
                return Err(unsupported("a chosen result needs two dice"));
            };
            let picked = first == second || {
                pick_first(
                    choices,
                    ctx,
                    who,
                    vec![first.to_string(), second.to_string()],
                )?
            };
            if !picked {
                naturals.swap(0, 1);
            }
            other = naturals.get(1).copied();
        }
        None => {}
    }
    let mut throws = Vec::new();
    host.reroll(choices, who, faces, &mut naturals)?;
    let mut results: Vec<i64> = naturals.iter().map(|n| n.saturating_add(add)).collect();
    host.change_results(choices, who, &mut results)?;
    host.exchange_results(choices, who, faces, &mut results)?;
    let highest = results.iter().copied().max().unwrap_or(0);
    let sum = results.iter().fold(0_i64, |sum, n| sum.saturating_add(*n));
    let last = naturals.len().saturating_sub(1);
    for (at, (raw, result)) in naturals.into_iter().zip(results).enumerate() {
        let event = TriggerEvent::new(vec![EventKind::RolledDie])
            .with_field("natural", EventField::Value(FilterValue::Int(raw)))
            .with_field(
                "highestNatural",
                EventField::Value(FilterValue::Bool(raw == i64::from(faces))),
            )
            // CR 706.3. For "whenever you roll one or more dice": once for each roll.
            .with_field(
                "lastOfRoll",
                EventField::Value(FilterValue::Bool(at == last)),
            )
            .with_field(
                "highestResult",
                EventField::Value(FilterValue::Int(highest)),
            )
            // CR 706.3. The results of all dice of the roll together.
            .with_field("rollTotal", EventField::Value(FilterValue::Int(sum)))
            .with_field(
                "sides",
                EventField::Value(FilterValue::Int(i64::from(faces))),
            );
        record(host, ctx, who, event, result)?;
        throws.push(Throw {
            result,
            heads: false,
        });
    }
    host.note_deeds(EventKind::ChanceDecided, &[(who, None)])?;
    Ok((throws, other))
}

/// CR 706.3. The result of one die with `faces` faces that `who` rolls.
pub(crate) fn roll_one<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    who: PlayerId,
    faces: u32,
) -> Result<i64, Interrupt> {
    let (throws, _) = roll(host, choices, ctx, who, faces, (1, None, 0))?;
    throws
        .first()
        .map(|t| t.result)
        .ok_or_else(|| broken("a die without a result"))
}

/// CR 706. The results N whose number `body` reads as `trial.count.N`.
fn counted_results(body: &[Instruction]) -> std::collections::BTreeSet<i64> {
    const KEY: &str = "\"trial.count.";
    let text = serde_json::to_string(body).unwrap_or_default();
    text.split(KEY)
        .skip(1)
        .filter_map(|rest| rest.split('"').next()?.parse().ok())
        .collect()
}

// CR 705–706. Evaluate a modifier once and distinguish the natural
// die face from the final result. Each result belongs to this body.
fn random_trial<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    step: &Instruction,
) -> Result<(), Interrupt> {
    use crate::interp::ChosenValue;
    use fineprint_dsl::ability::EventKind;
    use fineprint_dsl::effect::TrialAction;
    let Instruction::RandomTrial {
        player,
        action,
        sides,
        count,
        until_loss,
        uncalled,
        keep,
        modifier,
        body,
    } = step
    else {
        return Err(wrong_family("flow", step.name()));
    };
    let add = modifier
        .as_ref()
        .map(|m| value_of(host, ctx, m))
        .transpose()?
        .unwrap_or(0);
    let many = count
        .as_ref()
        .map(|n| value_of(host, ctx, n))
        .transpose()?
        .map(super::count_of);
    if many.is_some_and(|n| n > MOST_THROWS) {
        return Err(unsupported("too many dice or coins"));
    }
    let counted = counted_results(body);
    for who in players_of(host, ctx, player)? {
        if host.work_exhausted() {
            break;
        }
        let mut other = None;
        let mut throws = Vec::new();
        let sure = matches!(action, TrialAction::FlipCoin) && host.coins_are_heads(who);
        match action {
            TrialAction::RollDie => {
                let faces = sides.map_or(6, std::num::NonZeroU32::get);
                let how = (many.unwrap_or(1), *keep, add);
                (throws, other) = roll(host, choices, ctx, who, faces, how)?;
            }
            TrialAction::FlipCoin if *until_loss == Some(true) => loop {
                let one = flip(host, choices, ctx, who, (true, sure && throws.is_empty()))?;
                let lost = one.result == 0;
                throws.push(one);
                host.note_deeds(EventKind::ChanceDecided, &[(who, None)])?;
                if lost || throws.len() >= MOST_THROWS || host.work_exhausted() {
                    break;
                }
            },
            TrialAction::FlipCoin => {
                for _ in 0..many.unwrap_or(1) {
                    throws.push(flip(
                        host,
                        choices,
                        ctx,
                        who,
                        (*uncalled != Some(true), sure),
                    )?);
                }
                if !throws.is_empty() {
                    host.note_deeds(EventKind::ChanceDecided, &[(who, None)])?;
                }
            }
        }
        let mut nested = ctx.clone();
        let mut tell = |key: &str, n: i64| {
            let key = format!("trial.{key}");
            nested.chosen.insert(key, ChosenValue::Number(n));
        };
        let results: Vec<i64> = throws.iter().map(|t| t.result).collect();
        let number = |of: &dyn Fn(&Throw) -> bool| {
            i64::try_from(throws.iter().filter(|t| of(t)).count()).unwrap_or(i64::MAX)
        };
        if (many.is_none() || keep.is_some())
            && *until_loss != Some(true)
            && let Some(&result) = results.first()
        {
            tell("result", result);
        }
        if let Some(n) = other {
            tell("other", n.saturating_add(add));
        }
        match action {
            TrialAction::RollDie => {
                let distinct: std::collections::BTreeSet<_> = results.iter().collect();
                tell("total", results.iter().fold(0, |a, n| a.saturating_add(*n)));
                tell(
                    "distinct",
                    i64::try_from(distinct.len()).unwrap_or(i64::MAX),
                );
                tell("highest", results.iter().copied().max().unwrap_or(0));
                tell("even", number(&|t| t.result % 2 == 0));
                tell("odd", number(&|t| t.result % 2 != 0));
                for face in &counted {
                    tell(&format!("count.{face}"), number(&|t| t.result == *face));
                }
            }
            TrialAction::FlipCoin => {
                if *uncalled != Some(true) {
                    tell("wins", number(&|t| t.result == 1));
                    tell("losses", number(&|t| t.result == 0));
                }
                tell("heads", number(&|t| t.heads));
                tell("tails", number(&|t| !t.heads));
            }
        }
        run_body(host, choices, &nested, body)?;
    }
    Ok(())
}

/// CR 400.7j, 608.2c, 608.2h, 609.3, 701.13a, 701.20a-b.
/// A top-to-bottom walk is finite even if a move is replaced. Observe only
/// the current card and stop as soon as the requested matches are present.
/// Exile produces a new object. The old library ID cannot stand for it.
fn library_until<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    use crate::events::{EventBatch, GameEvent, ZoneChangeCause};
    use crate::zones::{MoveRequest, ZoneId, ZoneKind};
    let Instruction::LibraryUntil {
        combined,
        player,
        filter,
        count,
        exile,
        body,
    } = instruction
    else {
        return Err(wrong_family("flow", instruction.name()));
    };
    let required = match count {
        None => 1,
        Some(n) => super::count_of(value_of(host, ctx, n)?),
    };
    let exiling = *exile == Some(true);
    // CR 608.2g. Lock all the prefixes before a common casting
    // choice. Each player has an independent stop condition.
    let mut all = Vec::new();
    let mut hits = Vec::new();
    let mut rest = Vec::new();
    let mut owners = players_of(host, ctx, player)?.into_iter().peekable();
    while let Some(owner) = owners.next() {
        let library = ZoneId::Library(owner);
        let previous = hits.len();
        let revealed = (!exiling).then(|| host.zones().clone());
        for id in host.zones().contents(library) {
            if hits.len() - previous >= required {
                break;
            }
            let Some(card) = host
                .zones()
                .object(id)
                .filter(|o| o.zone == library)
                .map(|o| o.card)
            else {
                continue;
            };
            let seen = if let Some(zones) = &revealed {
                host.knowledge_mut()
                    .reveal_to_all(zones, id)
                    .map_err(super::knowledge_err)?;
                id
            } else {
                host.emit(
                    choices,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object: id,
                        request: MoveRequest::new(ZoneKind::Exile),
                        cause: ZoneChangeCause::Exile,
                    }]),
                )?;
                let Some(now) = host.zones().object_of_card(card).filter(|oid| {
                    host.zones()
                        .object(*oid)
                        .is_some_and(|o| o.zone == ZoneId::Exile)
                }) else {
                    continue;
                };
                now
            };
            let Some(view) = host.object(seen) else {
                return Err(broken("missing processed library card"));
            };
            let matches = crate::interp::eval_predicate_object(env(host), ctx, filter, &view)
                .map_err(interp_err)?;
            let card = Referent::Object(seen);
            all.push(card);
            if matches {
                hits.push(card);
            } else {
                rest.push(card);
            }
        }
        if *combined == Some(true) && owners.peek().is_some() {
            continue;
        }
        let mut inner = ctx.clone();
        inner
            .bindings
            .insert("$libraryBatch".into(), std::mem::take(&mut all));
        inner
            .bindings
            .insert("$libraryMatched".into(), std::mem::take(&mut hits));
        inner
            .bindings
            .insert("$libraryOther".into(), std::mem::take(&mut rest));
        run_body(host, choices, &inner, body)?;
    }
    Ok(())
}

/// Only these numeric operands consume the immediately preceding
/// action. Delayed bodies and sibling branches get fresh scopes.
fn measured_key(step: &Instruction) -> Option<&str> {
    let amount = match step {
        Instruction::Draw { count, .. }
        | Instruction::PutCounters { count, .. }
        | Instruction::CreateToken { count, .. }
        | Instruction::CreatePredefinedToken {
            count: Some(count), ..
        } => count,
        Instruction::DealDamage { amount, .. } => amount,
        Instruction::GainLife { amount, .. } | Instruction::LoseLife { amount, .. } => amount,
        // The count is kept for the rest of the resolution.
        Instruction::Remember {
            source: RememberSource::Value(amount),
            into: MemoryStore::Memory,
            ..
        } => amount,
        _ => return None,
    };
    let base = match amount {
        ValueExpressionAST::Math {
            op: fineprint_dsl::expr::MathOp::Mul | fineprint_dsl::expr::MathOp::Add,
            rhs,
            ..
        } => rhs.as_ref(),
        _ => amount,
    };
    if let ValueExpressionAST::Memory(key) = base
        && key.starts_with("resolution.action.")
    {
        return Some(key);
    }
    None
}

/// CR 608.2h, 400.7j. Evaluate the selector once before the simultaneous
/// event, but count only the departures that actually happened. A token or
/// hidden destination contributes to the count without exposing a new id.
fn follow_departures<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    bind: &str,
    body: &[Instruction],
    (before, arrived_in, every_player): (
        Option<&PredicateAST>,
        Option<fineprint_dsl::expr::Zone>,
        bool,
    ),
    (controller, previous): (Option<&str>, Option<&str>),
) -> Result<(), Interrupt> {
    use fineprint_dsl::expr::{SelectorFilter, Zone};
    use std::collections::BTreeMap;
    let (action, rest) = body
        .split_first()
        .ok_or_else(|| unsupported("missing movement"))?;
    let filter = ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Battlefield]),
        count: None,
        ordering: None,
        predicate: before.cloned().map(Box::new),
    });
    let candidates = objects_of(host, ctx, &filter)?
        .into_iter()
        .filter_map(|id| env(host).object(id)?.controller.map(|p| (id, p)))
        .collect::<BTreeMap<_, _>>();
    let mark = host.event_mark();
    host.execute_nested(choices, ctx, action)?;
    if host.work_exhausted() {
        return Ok(());
    }
    let records = host
        .departures(mark, action, false)
        .ok_or_else(|| unsupported("missing departure journal"))?;
    // CR 614.6. Only those that really came to that zone, tokens too.
    let arrived = match arrived_in.map(|zone| super::zone_kind(zone).ok_or(zone)) {
        None => None,
        Some(Ok(zone)) => Some(host.arrivals(mark, zone)),
        Some(Err(_)) => return Err(unsupported("arrivedIn")),
    };
    let mut groups = BTreeMap::<Option<PlayerId>, Vec<(ObjectId, Option<ObjectId>)>>::new();
    for (old, new) in records {
        if arrived.as_ref().is_some_and(|a| !a.contains(&old)) {
            continue;
        }
        let owner = candidates.get(&old);
        // Only a filter or a group for each controller needs a permanent.
        if owner.is_none() && (before.is_some() || controller.is_some()) {
            continue;
        }
        groups
            .entry(controller.and(owner.copied()))
            .or_default()
            .push((old, new));
    }
    let order = if controller.is_some() {
        apnap(env(host))
            .into_iter()
            .map(Some)
            .filter(|p| every_player || groups.contains_key(p))
            .collect()
    } else {
        vec![None]
    };
    for player in order {
        if host.work_exhausted() {
            break;
        }
        let mut scope = ctx.clone();
        if let (Some(key), Some(id)) = (controller, player) {
            scope
                .bindings
                .insert(key.to_owned(), vec![Referent::Player(id)]);
        }
        let group = groups.remove(&player).unwrap_or_default();
        let mut departed: Vec<_> = group.iter().map(|(old, _)| *old).collect();
        departed.dedup();
        scope.chosen.insert(
            "resolution.movedCount".into(),
            crate::interp::ChosenValue::Number(departed.len() as i64),
        );
        // CR 608.2h. Preserve departed identities even for tokens or a
        // new card that is no longer visible. Only LKI reads can see them.
        if let Some(key) = previous {
            scope.bindings.insert(
                key.to_owned(),
                departed.into_iter().map(Referent::Object).collect(),
            );
        }
        scope.bindings.insert(
            bind.to_owned(),
            group
                .into_iter()
                .filter_map(|(_, new)| new.map(Referent::Object))
                .collect(),
        );
        run_body(host, choices, &scope, rest)?;
    }
    Ok(())
}

/// CR 401.4, 701.24a. The libraries that `body` begins to fill and shuffles before anything else
/// happens to them.
pub(crate) fn shuffled_next<H: FlowHost>(
    host: &H,
    ctx: &EvalContext,
    body: &[Instruction],
) -> Vec<PlayerId> {
    let fills = |i: &Instruction| {
        matches!(
            i,
            Instruction::Move {
                to_zone: fineprint_dsl::expr::Zone::Library,
                choice: None,
                ..
            }
        )
    };
    if !body.first().is_some_and(fills) {
        return Vec::new();
    }
    (body.iter().skip_while(|i| fills(i)))
        .map_while(|i| match i {
            Instruction::Shuffle { player } => players_of(host, ctx, player).ok(),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Runs `body` in order through the host (CR 608.2c); a failure stops it and propagates.
fn run_body<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    body: &[Instruction],
) -> Result<(), Interrupt> {
    let mut previous = None;
    for (at, instruction) in body.iter().enumerate() {
        if host.work_exhausted() {
            break;
        }
        let mark = host.event_mark();
        let shuffled = shuffled_next(host, ctx, &body[at..]);
        let outer = std::mem::replace(&mut choices.shuffled_next, shuffled);
        let done = if let Some(key) = measured_key(instruction) {
            let value = previous
                .and_then(|(start, step)| host.measured_result(start, step, key))
                .ok_or_else(|| unsupported("missing or incompatible preceding action"))?;
            let mut scope = ctx.clone();
            scope
                .chosen
                .insert(key.to_owned(), crate::interp::ChosenValue::Number(value));
            host.execute_nested(choices, &scope, instruction)
        } else {
            host.execute_nested(choices, ctx, instruction)
        };
        choices.shuffled_next = outer;
        done?;
        previous = Some((mark, instruction));
    }
    Ok(())
}

/// A condition evaluated now with the controller as its subject (DECISIONS "#63 FP-061 - IF
/// predicate subject").
fn holds<H: FlowHost>(host: &H, ctx: &EvalContext, cond: &PredicateAST) -> Result<bool, Interrupt> {
    eval_predicate_player(env(host), ctx, cond, ctx.controller).map_err(interp_err)
}

/// The default spec (chooser `CONTROLLER`, no flags) of `kind`.
fn default_spec(kind: ChoiceKind) -> ChoiceSpec {
    ChoiceSpec::new(PlayerSelectorAST::Ref(ReferenceAST::Controller), kind)
}

/// A request of `chooser` over `candidates` with bounds `min..=max` (CR 608.2d).
fn resolved(
    ctx: &EvalContext,
    chooser: PlayerId,
    candidates: ResolvedCandidates,
    min: u64,
    max: u64,
    reveal_to: Vec<PlayerId>,
    cr: &str,
) -> ResolvedChoice {
    ResolvedChoice {
        chooser,
        candidates,
        min,
        max,
        reveal_to,
        division: None,
        default: None,
        reason: ChoiceReason {
            cr: cr.to_owned(),
            source: ctx.source,
        },
    }
}

// ---------------------------------------------------------------------------------------------
// IF, FOR_EACH, REPEAT, REPEAT_WHILE
// ---------------------------------------------------------------------------------------------

/// IF (CR 608.2c): `cond` is evaluated once; `then` or `else` (if present) runs in order.
fn if_<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    cond: &PredicateAST,
    then: &[Instruction],
    otherwise: Option<&[Instruction]>,
) -> Result<(), Interrupt> {
    if holds(host, ctx, cond)? {
        run_body(host, choices, ctx, then)
    } else if let Some(body) = otherwise {
        run_body(host, choices, ctx, body)
    } else {
        Ok(())
    }
}

/// FOR_EACH (CR 608.2h, CR 101.4, CR 101.3): the elements are fixed once (objects ascending,
/// players in APNAP order, after the objects if a reference names both); the body runs per
/// element with the element bound; an object gone from its zone when its turn comes is skipped.
fn for_each<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    iterator: &EventSubject,
    (bind, include_gone): (Option<&str>, bool),
    body: &[Instruction],
) -> Result<(), Interrupt> {
    // CR 608.2h: determined only once.
    let elements: Vec<Referent> = match iterator {
        EventSubject::Object(ObjectSelectorAST::Ref(r))
            if matches!(r, ReferenceAST::EachOpponent)
                || matches!(
                    bind,
                    Some("$lifePlayer" | "$villainPlayer" | "$endurePlayer")
                ) =>
        {
            // CR 702.116a: "for each opponent other than defending player".
            let defender = if bind == Some("$myriadOpponent") {
                ctx.source.and_then(|id| host.defending_player(id))
            } else {
                None
            };
            players_of(host, ctx, &PlayerSelectorAST::Ref(r.clone()))?
                .into_iter()
                .filter(|p| Some(*p) != defender)
                .map(Referent::Player)
                .collect()
        }
        EventSubject::Object(sel) => {
            let mut objects = objects_of(host, ctx, sel)?;
            if let ObjectSelectorAST::Ref(r) = sel
                && include_gone
            {
                // CR 608.2h. Those that left since are used as they last existed.
                let named = resolve_reference(env(host), ctx, r).map_err(interp_err)?;
                objects.extend(named.ignored.into_iter().filter_map(|i| match i {
                    Ignored::Gone(Referent::Object(id)) if host.lki(id).is_some() => Some(id),
                    _ => None,
                }));
            }
            objects.sort_unstable();
            objects.dedup();
            // A reference, for example to a target, can name players too.
            let players = match sel {
                ObjectSelectorAST::Ref(r) => {
                    players_of(host, ctx, &PlayerSelectorAST::Ref(r.clone()))?
                }
                ObjectSelectorAST::Filter(_) => vec![],
            };
            let objects = objects.into_iter().map(Referent::Object);
            objects
                .chain(players.into_iter().map(Referent::Player))
                .collect()
        }
        // CR 101.4: players in APNAP order.
        EventSubject::Players(group) => players_of(host, ctx, &PlayerSelectorAST::Players(*group))?
            .into_iter()
            .map(Referent::Player)
            .collect(),
    };
    let key = bind.unwrap_or(DEFAULT_BIND);
    for element in elements {
        if host.work_exhausted() {
            break;
        }
        // CR 101.3, CR 400.7: an object that left its zone is gone.
        if let Referent::Object(o) = element
            && host.zones().object(o).is_none()
            && !(include_gone && host.lki(o).is_some())
        {
            continue;
        }
        let mut inner = ctx.clone();
        // CR 701.63a. The player instructed to endure creates the
        // Spirit, so is both its owner and its initial controller.
        if key == "$endurePlayer"
            && let Referent::Player(player) = element
        {
            inner.controller = player;
        }
        // CR 701.55d: resolve each branch with the current chooser.
        if key == "$villainPlayer"
            && let Referent::Player(player) = element
        {
            inner.that_player = Some(player);
        }
        inner.bindings.insert(key.to_owned(), vec![element]);
        run_body(host, choices, &inner, body)?;
    }
    Ok(())
}

/// REPEAT (CR 608.2h, R3): `times` is evaluated once; at or below 0 nothing runs; above
/// [`MAX_REPEAT`] the instruction is refused before anything runs.
fn repeat<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    times: &ValueExpressionAST,
    body: &[Instruction],
    with_x: Option<&ValueExpressionAST>,
) -> Result<(), Interrupt> {
    let n = value_of(host, ctx, times)?;
    if n > MAX_REPEAT {
        return Err(above_limit(WorkLimitKind::RepeatCount, "REPEAT", n));
    }
    // CR 107.3c, 608.2h. Determine the shared X before the first
    // action. Nested scopes can shadow it without changing their caller.
    let mut scoped;
    let ctx = if let Some(value) = with_x.filter(|_| n > 0) {
        scoped = ctx.clone();
        scoped.x = Some(value_of(host, ctx, value)?.max(0));
        &scoped
    } else {
        ctx
    };
    // CR 614.1a, 707.10. "Copy it twice" is one action.
    let copying = matches!(body, [Instruction::CopySpellOrAbility { .. }]);
    for left in (0..n.max(0)).rev() {
        if host.work_exhausted() {
            break;
        }
        if copying {
            host.hold_more_copies(left > 0);
        }
        let done = run_body(host, choices, ctx, body);
        if copying {
            host.hold_more_copies(false);
        }
        done?;
    }
    Ok(())
}

/// REPEAT_WHILE (SRS §14.4.5 loop safety; no CR rule, DECISIONS "#63 FP-061 - REPEAT_WHILE
/// engine fault"): the condition is re-evaluated before every iteration; the body runs at most
/// `max_iter` times; a condition still true after `max_iter` runs is an engine fault, never a
/// silent truncation.
fn repeat_while<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    cond: &PredicateAST,
    max_iter: u32,
    body: &[Instruction],
) -> Result<(), Interrupt> {
    let mut iterations: u32 = 0;
    loop {
        if host.work_exhausted() || !holds(host, ctx, cond)? {
            return Ok(());
        }
        if iterations == max_iter {
            let limit = u64::from(max_iter);
            return Err(
                WorkLimit::new(WorkLimitKind::RepeatWhile, limit.saturating_add(1), limit)
                    .of_instruction("REPEAT_WHILE")
                    .into(),
            );
        }
        run_body(host, choices, ctx, body)?;
        iterations += 1;
    }
}

// ---------------------------------------------------------------------------------------------
// MAY, UNLESS
// ---------------------------------------------------------------------------------------------

/// Asks `chooser` a YES_NO question with the default spec (CR 608.2d).
pub(crate) fn ask_yes_no(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    chooser: PlayerId,
    cr: &str,
) -> Result<bool, Interrupt> {
    ask_about(choices, ctx, chooser, cr, String::new())
}

/// [`ask_yes_no`] that says what is offered.
pub(super) fn ask_about(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    chooser: PlayerId,
    cr: &str,
    words: String,
) -> Result<bool, Interrupt> {
    let spec = effective_spec(None, ChoiceKind::YesNo);
    let r = resolved(ctx, chooser, ResolvedCandidates::None, 1, 1, Vec::new(), cr);
    match generate_request(choices.next_request_id(), &spec, r)? {
        Generated::Random => Err(failure("a default yes or no choice is never random")),
        Generated::Ask(mut request) => {
            if let ChoicePayload::ChooseOptionalTrigger { description } = &mut request.payload {
                *description = words;
            }
            match choices.ask(request)? {
                ChoiceResponse::Yes => Ok(true),
                ChoiceResponse::No => Ok(false),
                _ => Err(failure("expected a yes or no answer")),
            }
        }
    }
}

/// MAY (CR 608.2d, CR 603.5): the first player `player` names decides while the effect is
/// applied; yes runs the body. Nobody named: ignored (CR 101.3).
fn may<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: &PlayerSelectorAST,
    body: &[Instruction],
) -> Result<(), Interrupt> {
    let Some(decider) = first_player(host, ctx, player)? else {
        return Ok(());
    };
    // CR 121.3, 121.3a, 608.2d: a draw by a player who can't draw can't be chosen, whoever
    // decides. An empty library does not prevent the choice.
    let first = match body {
        [Instruction::Remember { key, .. }, first, ..] if key.starts_with("turn.accepted.") => {
            Some(first)
        }
        _ => body.first(),
    };
    if let Some(Instruction::Draw { player, .. }) = first {
        let drawing = players_of(host, ctx, player)?;
        if !drawing.is_empty()
            && drawing
                .iter()
                .all(|&p| host.prohibited(&Prohibited::Draw(p)))
        {
            return Ok(());
        }
    }
    let words = super::describe::optional_part(player, body);
    if ask_about(choices, ctx, decider, "CR 608.2d", words)? {
        run_body(host, choices, ctx, body)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// CHOOSE_MODE
// ---------------------------------------------------------------------------------------------

/// CHOOSE_MODE (CR 608.2d; DECISIONS "#63 FP-061 - CHOOSE_MODE as a resolution-time choice"):
/// the chooser picks `min..=max` distinct modes (indices into the listed order); the chosen
/// modes' effects run in ascending listed order, each once. Nothing is asked when every mode
/// must be chosen or none can be. A mode whose `condition` fails can't be chosen, and at random
/// the host's PRNG picks as many modes as could be chosen at least (R3).
fn choose_mode<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    (chooser, (secret, random)): (&PlayerSelectorAST, (bool, bool)),
    (min, max): (u32, u32),
    modes: &[InstructionMode],
) -> Result<(), Interrupt> {
    let mut open: Vec<&InstructionMode> = Vec::with_capacity(modes.len());
    for mode in modes {
        let fits = mode.condition.as_ref().map(|c| holds(host, ctx, c));
        if fits.transpose()? != Some(false) {
            open.push(mode);
        }
    }
    let modes = open;
    let most = u32::try_from(modes.len()).unwrap_or(u32::MAX);
    let (min, max) = (min.min(most), max.min(most));
    // CR 101.4. All affected players choose in APNAP order
    // before the first selected branch can change the available game state.
    let mut players = players_of(host, ctx, chooser)?;
    if players.is_empty() {
        players.push(ctx.controller);
    }
    let many = players.len() > 1;
    let mut decisions = Vec::new();
    for who in players {
        let n = modes.len();
        let chosen: Vec<usize> = if max == 0 {
            Vec::new()
        } else if usize::try_from(min).is_ok_and(|m| m == n) && min == max {
            (0..n).collect()
        } else if random {
            let mut left: Vec<usize> = (0..n).collect();
            let mut out = Vec::new();
            for _ in 0..min.max(1) {
                out.push(left.remove(random_index(host, left.len())));
            }
            out.sort_unstable();
            out
        } else {
            let labels: Vec<String> = modes.iter().map(|m| m.id.clone()).collect();
            let mut spec = default_spec(ChoiceKind::Mode);
            spec.hidden = secret.then_some(true);
            let r = resolved(
                ctx,
                who,
                ResolvedCandidates::Strings(labels),
                u64::from(min),
                u64::from(max),
                if secret { vec![who] } else { Vec::new() },
                "CR 608.2d",
            );
            let Generated::Ask(request) = generate_request(choices.next_request_id(), &spec, r)?
            else {
                return Err(failure("a mode choice is never random"));
            };
            match choices.ask(request)? {
                ChoiceResponse::SelectModes { modes: picked } => {
                    let mut out: Vec<usize> = picked
                        .iter()
                        .map(|i| usize::try_from(*i).unwrap_or(usize::MAX))
                        .collect();
                    out.sort_unstable();
                    let distinct = out.windows(2).all(|w| w[0] != w[1]);
                    let count = u64_of(out.len());
                    if !distinct
                        || out.iter().any(|i| *i >= n)
                        || count < u64::from(min)
                        || count > u64::from(max)
                    {
                        return Err(failure("the mode selection is not a valid answer"));
                    }
                    out
                }
                _ => return Err(failure("expected a mode selection")),
            }
        };
        decisions.push((who, chosen));
    }
    for (who, chosen) in decisions {
        let mut inner = ctx.clone();
        if many || matches!(chooser, PlayerSelectorAST::Ref(ReferenceAST::EachOpponent)) {
            inner.that_player = Some(who);
        }
        for i in chosen {
            if host.work_exhausted() {
                return Ok(());
            }
            run_body(host, choices, &inner, &modes[i].effect)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// VOTE
// ---------------------------------------------------------------------------------------------

/// What a voter may vote for, read once before the first vote (CR 608.2h).
enum Ballot {
    /// OBJECTS: one of these (ascending).
    Objects(Vec<ObjectId>),
    /// PLAYER: one of these (APNAP order).
    Players(Vec<PlayerId>),
    /// MODE: one of these labels (listed order).
    Labels(Vec<String>),
    /// YES_NO.
    YesNo,
}

/// The players that the predicate of `filter` describes, in APNAP order.
fn described_players<H: FlowHost>(
    host: &H,
    ctx: &EvalContext,
    filter: &fineprint_dsl::expr::SelectorFilter,
) -> Result<Vec<PlayerId>, Interrupt> {
    let Some(pred) = filter
        .predicate
        .as_deref()
        .filter(|_| filter.zones.is_none() && filter.count.is_none() && filter.ordering.is_none())
    else {
        return Err(unsupported("players are described by a predicate alone"));
    };
    let mut players = Vec::new();
    for player in apnap(env(host)) {
        if crate::interp::eval_predicate_player(env(host), ctx, pred, player)
            .map_err(|e| broken(e.to_string()))?
        {
            players.push(player);
        }
    }
    Ok(players)
}

/// The ballot of `spec` (DECISIONS "#63 FP-061 - VOTE order, kinds and stored shape").
fn ballot_of<H: FlowHost>(
    host: &H,
    ctx: &EvalContext,
    spec: &ChoiceSpec,
) -> Result<Ballot, Interrupt> {
    Ok(match (spec.kind, spec.candidates.as_ref()) {
        (ChoiceKind::Objects, Some(ChoiceCandidates::Selector(sel))) => {
            let mut objects = objects_of(host, ctx, sel)?;
            objects.sort_unstable();
            Ballot::Objects(objects)
        }
        (ChoiceKind::Objects, _) => {
            return Err(broken("VOTE OBJECTS needs SELECTOR candidates"));
        }
        (ChoiceKind::Player, Some(ChoiceCandidates::Players(sel))) => {
            Ballot::Players(players_of(host, ctx, sel)?)
        }
        (ChoiceKind::Player, None) => Ballot::Players(apnap(env(host))),
        // The players that a predicate describes, as "another player" than the voter.
        (
            ChoiceKind::Player,
            Some(ChoiceCandidates::Selector(ObjectSelectorAST::Filter(filter))),
        ) if filter.zones.is_none() && filter.count.is_none() && filter.predicate.is_some() => {
            Ballot::Players(described_players(host, ctx, filter)?)
        }
        (ChoiceKind::Player, Some(_)) => {
            return Err(broken("VOTE PLAYER needs PLAYERS candidates"));
        }
        (ChoiceKind::Mode, Some(ChoiceCandidates::Enum(labels))) => Ballot::Labels(labels.clone()),
        (ChoiceKind::Mode, _) => return Err(broken("VOTE MODE needs ENUM candidates")),
        (ChoiceKind::YesNo, _) => Ballot::YesNo,
        (kind, _) => {
            return Err(unsupported(&format!("VOTE kind {}", kind.as_str())));
        }
    })
}

fn choice_is_optional(spec: &ChoiceSpec) -> bool {
    spec.up_to == Some(true) || spec.min == Some(ValueExpressionAST::Literal(0))
}

/// One voter's vote (CR 701.38a, CR 608.2d): `None` when there is nothing to vote for
/// (CR 101.3). A `random` spec draws from the host's PRNG (R3).
fn cast_vote<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    spec: &ChoiceSpec,
    ballot: &Ballot,
    voter: PlayerId,
    reveal_to: &[PlayerId],
) -> Result<Option<VoteChoice>, Interrupt> {
    const CR: &str = "CR 701.38a";
    // "Up to one" of the objects can be none, which is no vote.
    let optional = choice_is_optional(spec);
    let (candidates, min) = match ballot {
        Ballot::Objects(v) if v.is_empty() => return Ok(None),
        Ballot::Players(v) if v.is_empty() => return Ok(None),
        Ballot::Labels(v) if v.is_empty() => return Ok(None),
        Ballot::Objects(v) => (ResolvedCandidates::Objects(v.clone()), u64::from(!optional)),
        Ballot::Players(v) => {
            let mut sorted = v.clone();
            sorted.sort_unstable();
            (ResolvedCandidates::Players(sorted), 1)
        }
        Ballot::Labels(v) => (ResolvedCandidates::Strings(v.clone()), 1),
        Ballot::YesNo => (ResolvedCandidates::None, 1),
    };
    let chooser = host.vote_chooser(voter);
    let r = resolved(ctx, chooser, candidates, min, 1, reveal_to.to_vec(), CR);
    match generate_request(choices.next_request_id(), spec, r)? {
        Generated::Random => Ok(Some(match ballot {
            Ballot::Objects(v) => VoteChoice::Object(v[random_index(host, v.len())]),
            Ballot::Players(v) => {
                let mut sorted = v.clone();
                sorted.sort_unstable();
                VoteChoice::Player(sorted[random_index(host, sorted.len())])
            }
            Ballot::Labels(v) => VoteChoice::Mode(v[random_index(host, v.len())].clone()),
            // Index 0 is yes, 1 is no (the enumerated option order).
            Ballot::YesNo => VoteChoice::YesNo(random_index(host, 2) == 0),
        })),
        Generated::Ask(request) => {
            let answer = choices.ask(request)?;
            let vote = match (ballot, answer) {
                (Ballot::Objects(_), ChoiceResponse::SubmitObjectSelection { objects })
                    if optional && objects.is_empty() =>
                {
                    return Ok(None);
                }
                (Ballot::Objects(v), ChoiceResponse::SubmitObjectSelection { objects })
                    if objects.len() == 1 && v.contains(&objects[0]) =>
                {
                    VoteChoice::Object(objects[0])
                }
                (Ballot::Players(v), ChoiceResponse::SubmitPlayer { player })
                    if v.contains(&player) =>
                {
                    VoteChoice::Player(player)
                }
                (Ballot::Labels(v), ChoiceResponse::SelectModes { modes })
                    if modes.len() == 1 && usize::try_from(modes[0]).is_ok_and(|i| i < v.len()) =>
                {
                    let i = usize::try_from(modes[0]).unwrap_or(0);
                    VoteChoice::Mode(v[i].clone())
                }
                (Ballot::YesNo, ChoiceResponse::Yes) => VoteChoice::YesNo(true),
                (Ballot::YesNo, ChoiceResponse::No) => VoteChoice::YesNo(false),
                _ => return Err(failure("the vote is not a valid answer")),
            };
            Ok(Some(vote))
        }
    }
}

/// VOTE (CR 701.38a, 701.38b, 701.38c, 701.38d): each voter, in turn order from
/// the specified player, makes one decision of the spec's kind; the votes, in voting order, are
/// stored in the source's Memory under `store`. The chooser of each request is the voter.
fn vote<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    (voters, bind): (&PlayerSelectorAST, Option<&str>),
    choice: &ChoiceSpec,
    store: &str,
    controller_first: bool,
) -> Result<(), Interrupt> {
    // CR 701.38a: rotate before filtering so a nonvoting controller
    // still determines the starting seat.
    let mut voters = players_of(host, ctx, voters)?;
    if controller_first {
        let mut seats = apnap(env(host));
        if let Some(at) = seats.iter().position(|p| *p == ctx.controller) {
            seats.rotate_left(at);
            seats.retain(|p| voters.contains(p));
            voters = seats;
        }
    }
    // With a variable, each voter has candidates of their own.
    let ballot = if bind.is_none() || choice.kind == ChoiceKind::Mode {
        ballot_of(host, ctx, choice)?
    } else {
        Ballot::YesNo
    };
    let reveal_to = reveal_to_of(host, ctx, Some(choice))?;
    let mut votes = Vec::with_capacity(voters.len());
    for voter in voters {
        let own;
        let ballot = if let Some(bind) = bind {
            let mut inner = ctx.clone();
            inner
                .bindings
                .insert(bind.to_owned(), vec![Referent::Player(voter)]);
            own = ballot_of(host, &inner, choice)?;
            &own
        } else {
            &ballot
        };
        // CR 701.38d. All votes of a player happen at the same time.
        let mut times = 1;
        for (source, optional) in host.extra_votes(voter)? {
            let mut asked = ctx.clone();
            asked.source = source.or(ctx.source);
            if !optional || ask_yes_no(choices, &asked, voter, "CR 701.38d")? {
                times += 1;
            }
        }
        for _ in 0..times {
            if let Some(v) = cast_vote(host, choices, ctx, choice, ballot, voter, &reveal_to)? {
                if choice.hidden != Some(true) {
                    host.record_vote(voter, &v, None);
                }
                votes.push((voter, v));
            }
        }
    }
    // Secret votes are told together, after the last one, and only to the voter and to the
    // players that `revealTo` names (REQ-CORE-004).
    if choice.hidden == Some(true) {
        for (voter, v) in &votes {
            let mut known: std::collections::BTreeSet<_> = reveal_to.iter().copied().collect();
            known.insert(*voter);
            host.record_vote(*voter, v, Some(known));
        }
    }
    // Index by printed order and overwrite zeroes on every vote, even
    // when an earlier vote on the same object used different labels.
    if controller_first && let Ballot::Labels(labels) = &ballot {
        for (index, label) in labels.iter().enumerate() {
            let count = votes
                .iter()
                .filter(|(_, v)| matches!(v,VoteChoice::Mode(name) if name==label))
                .count();
            host.remember(
                ctx.source,
                &format!("{store}.count.{index}"),
                MemoryStore::Memory,
                Remembered::Value(i64::try_from(count).unwrap_or(i64::MAX)),
            )
            .map_err(Interrupt::Error)?;
        }
    }
    // An event with secret votes would tell of them (REQ-CORE-004).
    let open =
        choice.hidden != Some(true) || env(host).players().iter().all(|p| reveal_to.contains(p));
    let told = if open { votes.clone() } else { Vec::new() };
    host.remember(
        ctx.source,
        store,
        MemoryStore::Memory,
        Remembered::Votes(votes),
    )
    .map_err(Interrupt::Error)?;
    if told.is_empty() {
        return Ok(());
    }
    host.vote_finished(&told)
}

// ---------------------------------------------------------------------------------------------
// REMEMBER
// ---------------------------------------------------------------------------------------------

/// REMEMBER (CR 607.1, CR 607.2d, CR 608.2h): the value or objects, read once, are written to
/// the source's Memory or Linked Store under `key`.
fn remember<H: FlowHost>(
    host: &mut H,
    ctx: &EvalContext,
    key: &str,
    into: MemoryStore,
    source: &RememberSource,
) -> Result<(), Interrupt> {
    let value = match source {
        RememberSource::Value(v) => Remembered::Value(value_of(host, ctx, v)?),
        RememberSource::Objects(sel) => Remembered::Objects(sorted_objects(host, ctx, sel)?),
    };
    // A number for each player has a key of its own, and so have the cards of a permission.
    let own = crate::interp::key_of_player(ctx, key)
        .filter(|_| into == MemoryStore::Memory || key.ends_with(crate::interp::OF_PERMITTED));
    let key = own.as_deref().unwrap_or(key);
    host.remember(ctx.source, key, into, value)
        .map_err(Interrupt::Error)
}

/// The objects a selector names now, ascending and distinct.
fn sorted_objects<H: FlowHost>(
    host: &H,
    ctx: &EvalContext,
    sel: &ObjectSelectorAST,
) -> Result<Vec<ObjectId>, Interrupt> {
    let mut objects = objects_of(host, ctx, sel)?;
    objects.sort_unstable();
    objects.dedup();
    Ok(objects)
}
/// CR 118.7a. `mana` with up to `less` generic mana taken off.
fn less_generic(
    mana: fineprint_dsl::mana::ManaCostDSL,
    mut less: u32,
) -> fineprint_dsl::mana::ManaCostDSL {
    use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};
    let symbols = mana.symbols().iter().map(|s| match s {
        ManaSymbol::Generic(n) => {
            let off = less.min(*n);
            less -= off;
            ManaSymbol::Generic(*n - off)
        }
        other => *other,
    });
    let left: Vec<_> = symbols.collect();
    ManaCostDSL::new(left).unwrap_or(mana)
}
