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
use fineprint_dsl::ability::{CostAST, EventSubject};
use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::{Instruction, InstructionMode, MemoryStore, RememberSource};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST,
};

use super::continuous::ContinuousHost;
use super::{
    Prohibited, above_limit, apnap, broken, effective_spec, env, failure, first_player, interp_err,
    objects_of, players_of, random_index, reveal_to_of, u64_of, unsupported, value_of,
    wrong_family,
};
use crate::choice::definition_errors;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceReason, ChoiceResponse, Generated, Interrupt,
    ResolvedCandidates, ResolvedChoice, WorkLimit, WorkLimitKind, generate_request,
};
use crate::interp::{EvalContext, Referent, eval_predicate_player};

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

    /// Registered face names meeting a card-type requirement (CR 201.4).
    fn card_names_of_type(&self, _kind: &str, _required: bool) -> Vec<String> {
        Vec::new()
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
    /// CR 120.8. Distinct permanent recipients of positive damage
    /// actually dealt since this action began, after replacements.
    fn damage_recipients(&self, _mark: u64) -> Option<Vec<ObjectId>> {
        None
    }
    /// CR 400.7j, 701.17c. Resolve the cards a movement brought to
    /// public destinations. None means no event journal is available.
    fn movement_cards(&self, _mark: u64, _action: &Instruction) -> Option<Vec<ObjectId>> {
        None
    }
    /// CR 400.7j. A departed permanent and its new public card identity,
    /// if any. Hidden destinations and tokens have no destination binding.
    fn departures(
        &self,
        _mark: u64,
        _action: &Instruction,
    ) -> Option<Vec<(ObjectId, Option<ObjectId>)>> {
        None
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
        Instruction::ForEach {
            iterator,
            bind,
            body,
        } => for_each(host, choices, ctx, iterator, bind.as_deref(), body),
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
                if ask_yes_no(choices, ctx, p, "CR 608.2d")? {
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
            cost_x: Some(_), ..
        } => Err(unsupported("costX")),
        Instruction::Unless {
            first_payer: Some(_),
            ..
        } => Err(unsupported("firstPayer")),
        Instruction::Unless {
            unpaid_bind: Some(_),
            ..
        } => Err(unsupported("unpaidBind")),
        Instruction::Unless {
            if_paid: Some(_), ..
        } => Err(unsupported("ifPaid")),
        Instruction::Unless {
            mandatory: Some(true),
            ..
        } => Err(unsupported("mandatory")),
        Instruction::Unless {
            payer, cost, body, ..
        } => unless(host, choices, ctx, payer, cost, body),
        Instruction::ChooseMode {
            chooser,
            min,
            max,
            modes,
        } => choose_mode(host, choices, ctx, chooser, *min, *max, modes),
        Instruction::Vote {
            voters,
            choice,
            store,
            controller_first,
        } => vote(
            host,
            choices,
            ctx,
            voters,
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

/// Runs `body` in order through the host (CR 608.2c); a failure stops it and propagates.
fn run_body<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    body: &[Instruction],
) -> Result<(), Interrupt> {
    for instruction in body {
        if host.work_exhausted() {
            break;
        }
        host.execute_nested(choices, ctx, instruction)?;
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
/// players in APNAP order); the body runs per element with the element bound; an object gone
/// from its zone when its turn comes is skipped.
fn for_each<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    iterator: &EventSubject,
    bind: Option<&str>,
    body: &[Instruction],
) -> Result<(), Interrupt> {
    // CR 608.2h: determined only once.
    let elements: Vec<Referent> = match iterator {
        EventSubject::Object(ObjectSelectorAST::Ref(r))
            if matches!(r, ReferenceAST::EachOpponent)
                || matches!(bind, Some("$lifePlayer" | "$villainPlayer")) =>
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
            objects.sort_unstable();
            objects.into_iter().map(Referent::Object).collect()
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
    for _ in 0..n.max(0) {
        if host.work_exhausted() {
            break;
        }
        run_body(host, choices, ctx, body)?;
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
    let spec = effective_spec(None, ChoiceKind::YesNo);
    let r = resolved(ctx, chooser, ResolvedCandidates::None, 1, 1, Vec::new(), cr);
    match generate_request(choices.next_request_id(), &spec, r)? {
        Generated::Random => Err(failure("a default yes or no choice is never random")),
        Generated::Ask(request) => match choices.ask(request)? {
            ChoiceResponse::Yes => Ok(true),
            ChoiceResponse::No => Ok(false),
            _ => Err(failure("expected a yes or no answer")),
        },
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
    if let Some(Instruction::Draw { player, .. }) = body.first() {
        let drawing = players_of(host, ctx, player)?;
        if !drawing.is_empty()
            && drawing
                .iter()
                .all(|&p| host.prohibited(&Prohibited::Draw(p)))
        {
            return Ok(());
        }
    }
    if ask_yes_no(choices, ctx, decider, "CR 608.2d")? {
        run_body(host, choices, ctx, body)?;
    }
    Ok(())
}

/// UNLESS (CR 118.12a, CR 603.5): the first player `payer` names may pay `cost`; if they don't
/// (or nobody is named), the body runs.
fn unless<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    payer: &PlayerSelectorAST,
    cost: &[CostAST],
    body: &[Instruction],
) -> Result<(), Interrupt> {
    let paid = match first_player(host, ctx, payer)? {
        Some(p) => host.pay_unless_cost(choices, p, cost, ctx.source)?,
        None => false,
    };
    if paid {
        return Ok(());
    }
    run_body(host, choices, ctx, body)
}

// ---------------------------------------------------------------------------------------------
// CHOOSE_MODE
// ---------------------------------------------------------------------------------------------

/// CHOOSE_MODE (CR 608.2d; DECISIONS "#63 FP-061 - CHOOSE_MODE as a resolution-time choice"):
/// the chooser picks `min..=max` distinct modes (indices into the listed order); the chosen
/// modes' effects run in ascending listed order, each once. Nothing is asked when every mode
/// must be chosen or none can be.
fn choose_mode<H: FlowHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    chooser: &PlayerSelectorAST,
    min: u32,
    max: u32,
    modes: &[InstructionMode],
) -> Result<(), Interrupt> {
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
        } else {
            let labels: Vec<String> = modes.iter().map(|m| m.id.clone()).collect();
            let spec = default_spec(ChoiceKind::Mode);
            let r = resolved(
                ctx,
                who,
                ResolvedCandidates::Strings(labels),
                u64::from(min),
                u64::from(max),
                Vec::new(),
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
    let (candidates, min) = match ballot {
        Ballot::Objects(v) if v.is_empty() => return Ok(None),
        Ballot::Players(v) if v.is_empty() => return Ok(None),
        Ballot::Labels(v) if v.is_empty() => return Ok(None),
        Ballot::Objects(v) => (ResolvedCandidates::Objects(v.clone()), 1),
        Ballot::Players(v) => {
            let mut sorted = v.clone();
            sorted.sort_unstable();
            (ResolvedCandidates::Players(sorted), 1)
        }
        Ballot::Labels(v) => (ResolvedCandidates::Strings(v.clone()), 1),
        Ballot::YesNo => (ResolvedCandidates::None, 1),
    };
    let r = resolved(ctx, voter, candidates, min, 1, reveal_to.to_vec(), CR);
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
    voters: &PlayerSelectorAST,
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
    let ballot = ballot_of(host, ctx, choice)?;
    let reveal_to = reveal_to_of(host, ctx, Some(choice))?;
    let mut votes = Vec::with_capacity(voters.len());
    for voter in voters {
        if let Some(v) = cast_vote(host, choices, ctx, choice, &ballot, voter, &reveal_to)? {
            votes.push((voter, v));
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
    host.remember(
        ctx.source,
        store,
        MemoryStore::Memory,
        Remembered::Votes(votes),
    )
    .map_err(Interrupt::Error)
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
