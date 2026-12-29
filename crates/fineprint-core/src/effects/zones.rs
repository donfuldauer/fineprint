// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The zone family of effect instructions (REQ-DSL-010, SRS §14.4.5): DRAW, MILL, DISCARD,
//! MOVE, SEARCH_LIBRARY, SHUFFLE, REVEAL, LOOK_AT, PUT_ON_TOP_OR_BOTTOM, EXILE_UNTIL and
//! PLAY_PERMISSION_GRANT.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::choice::ChoiceSpec;
use fineprint_dsl::effect::{DurationAST, Instruction, Position as DslPosition};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST, ValueExpressionAST, Zone};

use super::{
    EffectHost, ExileReturn, MAX_REPEATED_EVENTS, ObjectChoice, PlayPermission, Prohibited,
    choose_objects, destination, failure, first_player, knowledge_err, never_returns, objects_of,
    players_of, unsupported, value_of, wrong_family,
};
use crate::choice::definition_errors;
use crate::choice::{ChoiceContext, Interrupt};
use crate::events::{EventBatch, GameEvent, Outcome, ZoneChangeCause};
use crate::interp::EvalContext;
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind};

/// Runs one instruction of the zone family (REQ-DSL-010, REQ-DSL-011, REQ-EVENT-001).
///
/// Every change goes through [`EffectHost::emit`] (the replacement bus); choices follow the
/// instruction's `ChoiceSpec` (CR 608.2d); impossible parts are ignored (CR 101.3, CR 609.3);
/// information is read once (CR 608.2h). See the module documentation of
/// [`crate::effects`] and docs/DECISIONS.md, "#59 FP-057", for the per-instruction semantics.
///
/// # Errors
/// [`Interrupt::Pending`] when a player must decide; [`Interrupt::Error`] with
/// `ChoiceError::Procedure("wrong instruction family: ...")` for an instruction that is not in
/// the zone family, `ChoiceError::Procedure("unsupported by effects: <what>")` for a part not
/// supported yet, or any host, interpreter or bus failure.
pub fn execute_zone_instruction<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    let result = dispatch(host, choices, ctx, instruction);
    let typed = host.reports_definition_errors();
    definition_errors(typed, Some(instruction.name()), result)
}

fn dispatch<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    match instruction {
        Instruction::Draw { player, count } => draw(host, choices, ctx, player, count),
        Instruction::Mill { player, count } => mill(host, choices, ctx, player, count),
        Instruction::Discard {
            player,
            count,
            choice,
        } => discard(host, choices, ctx, player, count, choice.as_ref()),
        Instruction::Move {
            attached_to: _,
            entry_counters: _,
            attacking: _,
            objects,
            to_zone,
            position,
            face_down,
            tapped,
            under_control_of,
            transformed,
            choice,
        } => {
            let spec = MoveSpec {
                to_zone: *to_zone,
                position: *position,
                face_down: *face_down == Some(true),
                tapped: *tapped == Some(true),
                under_control_of: under_control_of.as_ref(),
                transformed: *transformed == Some(true),
            };
            move_objects(host, choices, ctx, objects, &spec, choice.as_ref())
        }
        Instruction::SearchLibrary {
            tapped: Some(_), ..
        }
        | Instruction::SearchLibrary {
            reveal: Some(_), ..
        }
        | Instruction::SearchLibrary {
            include_graveyard: Some(true),
            ..
        }
        | Instruction::SearchLibrary {
            include_hand: Some(true),
            ..
        }
        | Instruction::SearchLibrary {
            under_control_of: Some(_),
            ..
        } => Err(unsupported("search options")),
        Instruction::SearchLibrary {
            player,
            selector,
            count,
            to_zone,
            position,
            choice,
            ..
        } => search_library(
            host,
            choices,
            ctx,
            &SearchSpec {
                player,
                selector,
                count,
                to_zone: *to_zone,
                position: *position,
                choice: choice.as_ref(),
            },
        ),
        Instruction::Shuffle { player } => shuffle(host, ctx, player),
        Instruction::Reveal {
            objects,
            to,
            choice,
        } => reveal(host, choices, ctx, objects, to.as_ref(), choice.as_ref()),
        Instruction::LookAt { objects, player } => look_at(host, ctx, objects, player),
        Instruction::PutOnTopOrBottom {
            objects,
            player,
            choice,
        } => put_on_top_or_bottom(host, choices, ctx, objects, player, choice.as_ref()),
        Instruction::ExileUntil {
            objects,
            duration,
            face_down,
        } => exile_until(
            host,
            choices,
            ctx,
            objects,
            duration,
            *face_down == Some(true),
        ),
        Instruction::PlayPermissionGrant {
            objects,
            duration,
            who,
            also_as,
            exile_on_graveyard,
        } => play_permission_grant(
            host,
            ctx,
            objects,
            duration,
            who,
            also_as.as_ref(),
            *exile_on_graveyard == Some(true),
        ),
        other => Err(wrong_family("zone", other.name())),
    }
}

/// The library position of a DSL position (default: top).
fn position_of(p: Option<DslPosition>) -> Position {
    match p {
        Some(DslPosition::Bottom) => Position::Bottom,
        Some(DslPosition::Top) | None => Position::Top,
    }
}

/// The zone-change cause of a move to `to`: `Exile` into exile, `Other` otherwise.
fn move_cause(to: ZoneKind) -> ZoneChangeCause {
    if to == ZoneKind::Exile {
        ZoneChangeCause::Exile
    } else {
        ZoneChangeCause::Other
    }
}

/// A zone change of `object` (CR 400.3: a per-player destination is the owner's zone).
fn zone_change(object: ObjectId, request: MoveRequest, cause: ZoneChangeCause) -> GameEvent {
    GameEvent::ZoneChange {
        object,
        request,
        cause,
    }
}

/// Emits `events` as one batch of simultaneous events (CR 608.2f); nothing for none.
fn emit_all<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    events: Vec<GameEvent>,
) -> Result<Option<crate::replacement::BusReport>, Interrupt> {
    if events.is_empty() {
        return Ok(None);
    }
    host.emit(choices, EventBatch::from_events(events))
        .map(Some)
}

// ---------------------------------------------------------------------------------------------
// DRAW, MILL, DISCARD
// ---------------------------------------------------------------------------------------------

/// DRAW (CR 121.1, CR 121.2, CR 121.2c, CR 121.6a, CR 121.6b, CR 614.11): each player, in APNAP
/// order, draws one card per emitted batch, so a replaced draw completes before the next. A draw
/// from an empty library is still emitted (the events module flags the loss, CR 121.4).
fn draw<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: &PlayerSelectorAST,
    count: &ValueExpressionAST,
) -> Result<(), Interrupt> {
    // CR 608.2h: the count is determined once.
    let n = value_of(host, ctx, count)?;
    // CR 121.2c: the active player draws first, then the others in turn order.
    let players = players_of(host, ctx, player)?;
    let mut draws = Vec::with_capacity(players.len());
    for p in players {
        // Above the limit, a player who can't draw needs no number.
        let cards = if n <= MAX_REPEATED_EVENTS || host.prohibited(&Prohibited::Draw(p)) {
            super::count_of(n)
        } else {
            enough_draws(host, p, n)?
        };
        draws.push((p, cards));
    }
    for (p, n) in draws {
        // CR 101.2: "can't draw" takes precedence.
        if host.prohibited(&Prohibited::Draw(p)) {
            continue;
        }
        // CR 121.2, CR 121.6b: one draw at a time, each completed before the next.
        for _ in 0..n {
            host.emit(
                choices,
                EventBatch::from_events(vec![GameEvent::Draw { player: p }]),
            )?;
        }
    }
    Ok(())
}

/// How many draws have the same result for `p` as `n` of them, `n` being above the limit: the
/// whole library and one draw from the empty library (CR 121.2, CR 121.4). Only the draws are cut
/// short; whatever reads the count still finds `n`.
///
/// # Errors
/// A [`WorkLimit`](crate::choice::WorkLimit) if a replacement effect could apply to one of them, or
/// if they are too many as well. Nothing has changed then.
fn enough_draws<H: EffectHost>(host: &mut H, p: PlayerId, n: i64) -> Result<usize, Interrupt> {
    let enough = host
        .zones()
        .contents(ZoneId::Library(p))
        .len()
        .saturating_add(1);
    if enough > super::count_of(MAX_REPEATED_EVENTS) || host.draw_could_be_replaced(p) {
        return Err(super::above_limit(
            crate::choice::WorkLimitKind::DrawCount,
            "DRAW",
            n,
        ));
    }
    Ok(enough)
}

/// MILL (CR 701.17a, CR 701.17b, CR 101.4, CR 608.2f): one batch moving the top
/// `min(count, library size)` cards of every player's library to the graveyard: the players in
/// APNAP order, each player's top card first.
fn mill<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: &PlayerSelectorAST,
    count: &ValueExpressionAST,
) -> Result<(), Interrupt> {
    let n = super::count_of(value_of(host, ctx, count)?);
    let mut events = Vec::new();
    for p in players_of(host, ctx, player)? {
        // CR 701.17b: as many as possible.
        let library = host.zones().contents(ZoneId::Library(p));
        events.extend(library.into_iter().take(n).map(|id| {
            zone_change(
                id,
                MoveRequest::new(ZoneKind::Graveyard),
                ZoneChangeCause::Mill,
            )
        }));
    }
    emit_all(host, choices, events)?;
    Ok(())
}

/// DISCARD (CR 701.9a, CR 701.9b, CR 608.2d, CR 608.2e): each player in APNAP order discards
/// `min(count, hand size)` cards chosen by the spec's chooser (default: the discarding player);
/// the whole hand is discarded without a question when it is not larger; a `random` spec uses
/// the PRNG. Every choice is made first, then one batch, the players in APNAP order (CR 101.4).
fn discard<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: &PlayerSelectorAST,
    count: &ValueExpressionAST,
    spec: Option<&ChoiceSpec>,
) -> Result<(), Interrupt> {
    let n = super::count_of(value_of(host, ctx, count)?);
    let mut chosen: Vec<(PlayerId, Vec<ObjectId>)> = Vec::new();
    for p in players_of(host, ctx, player)? {
        let hand = host.zones().contents(ZoneId::Hand(p));
        let picked = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec,
                default_chooser: p,
                candidates: hand,
                min: n,
                max: n,
                cr: "CR 701.9b",
            },
        )?;
        chosen.push((p, picked));
    }
    let mut events = Vec::new();
    for (p, cards) in chosen {
        // CR 101.3: a card that left the hand meanwhile is ignored.
        events.extend(
            cards
                .into_iter()
                .filter(|id| host.zones().object(*id).map(|r| r.zone) == Some(ZoneId::Hand(p)))
                .map(|id| {
                    zone_change(
                        id,
                        MoveRequest::new(ZoneKind::Graveyard),
                        ZoneChangeCause::Discard,
                    )
                }),
        );
    }
    emit_all(host, choices, events)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// MOVE
// ---------------------------------------------------------------------------------------------

/// The members of a `MOVE` instruction other than the objects and the choice.
struct MoveSpec<'a> {
    to_zone: Zone,
    position: Option<DslPosition>,
    face_down: bool,
    tapped: bool,
    under_control_of: Option<&'a PlayerSelectorAST>,
    transformed: bool,
}

/// The bounds of a generic choice spec: `min` (default 0) and `max` (default every candidate),
/// each at least 0.
fn spec_bounds<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    spec: &ChoiceSpec,
    n: usize,
) -> Result<(usize, usize), Interrupt> {
    let min = match &spec.min {
        Some(v) => super::count_of(value_of(host, ctx, v)?),
        None => 0,
    };
    let max = match &spec.max {
        Some(v) => super::count_of(value_of(host, ctx, v)?),
        None => n,
    };
    Ok((min, max))
}

/// CR 701.59a. Keep a single pending set until it reaches the required
/// mana value. No selected card changes zones before the whole set is legal.
fn choose_evidence<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    spec: &ChoiceSpec,
    candidates: Vec<ObjectId>,
    required: i64,
) -> Result<Vec<ObjectId>, Interrupt> {
    let mut remaining: BTreeMap<_, _> = candidates
        .into_iter()
        .filter_map(|id| host.object(id).map(|o| (id, o.mana_value)))
        .collect();
    if remaining.values().copied().fold(0_i64, i64::saturating_add) < required {
        return Ok(Vec::new());
    }
    let mut ids = Vec::new();
    let mut total = 0_i64;
    while total < required {
        let selected = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec: Some(spec),
                default_chooser: ctx.controller,
                candidates: remaining.keys().copied().collect(),
                min: 1,
                max: remaining.len(),
                cr: "CR 701.59a",
            },
        )?;
        if selected.is_empty() {
            return Err(failure("empty evidence selection"));
        }
        for id in selected {
            let value = remaining
                .remove(&id)
                .ok_or_else(|| failure("invalid evidence selection"))?;
            total = total.saturating_add(value);
            ids.push(id);
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

/// MOVE (CR 400.3, CR 400.7, CR 614.6): the selected objects (or the ones the chooser picks
/// within the spec's bounds) move as one batch; `tapped` and `transformed` are not supported
/// yet.
fn move_objects<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    m: &MoveSpec<'_>,
    spec: Option<&ChoiceSpec>,
) -> Result<(), Interrupt> {
    if m.transformed {
        return Err(unsupported("transformed"));
    }
    if m.tapped {
        // A Tap event cannot name the object a zone change of the same batch creates (its new
        // id is unknown before the batch executes, CR 400.7).
        return Err(unsupported("tapped"));
    }
    let to = destination("MOVE", m.to_zone).map_err(|why| unsupported(&why))?;
    let mut ids = objects_of(host, ctx, objects)?;
    if let Some(s) = spec {
        if to == ZoneKind::Exile
            && s.min.is_none()
            && s.max.is_none()
            && let Some(crate::memory::ChoiceValue::Number(required)) = ctx
                .source
                .and_then(|id| host.memory(id))
                .and_then(|m| m.choice("action.collectEvidence.total"))
            && *required > 0
        {
            let required = *required;
            ids = choose_evidence(host, choices, ctx, s, ids, required)?;
        } else {
            let (min, max) = spec_bounds(host, ctx, s, ids.len())?;
            ids = choose_objects(
                host,
                choices,
                ctx,
                ObjectChoice {
                    spec: Some(s),
                    default_chooser: ctx.controller,
                    candidates: ids,
                    min,
                    max,
                    cr: "CR 608.2d",
                },
            )?;
        }
    }
    let controller = match m.under_control_of {
        Some(sel) if to == ZoneKind::Battlefield => first_player(host, ctx, sel)?,
        _ => None,
    };
    let request = MoveRequest {
        to,
        position: position_of(m.position),
        face_down: m.face_down,
        controller,
    };
    let events = ids
        .into_iter()
        .map(|id| zone_change(id, request, move_cause(to)))
        .collect();
    emit_all(host, choices, events)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// SEARCH_LIBRARY, SHUFFLE
// ---------------------------------------------------------------------------------------------

/// The members of a `SEARCH_LIBRARY` instruction.
struct SearchSpec<'a> {
    player: &'a PlayerSelectorAST,
    selector: &'a ObjectSelectorAST,
    count: &'a ValueExpressionAST,
    to_zone: Zone,
    position: Option<DslPosition>,
    choice: Option<&'a ChoiceSpec>,
}

/// SEARCH_LIBRARY (CR 701.23a, CR 701.23b, CR 701.23d, CR 701.23e, CR 608.2d): the searcher
/// looks at their whole library; the chooser finds up to `count` cards matching the selector
/// (none required for a stated quality, CR 701.23b; exactly as many as possible for a plain
/// quantity, CR 701.23d); the found cards move without being revealed; no shuffle. Several
/// players choose in APNAP order (CR 701.23i), then every found card moves in one batch, the
/// players in that order (CR 101.4, CR 608.2e).
fn search_library<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    s: &SearchSpec<'_>,
) -> Result<(), Interrupt> {
    let to = destination("SEARCH_LIBRARY", s.to_zone).map_err(|why| unsupported(&why))?;
    let n = super::count_of(value_of(host, ctx, s.count)?);
    // The selector is evaluated over libraries: a search always looks in a library.
    let (selector, quantity_only) = match s.selector {
        ObjectSelectorAST::Filter(f) => {
            let mut f = f.clone();
            f.zones = Some(vec![Zone::Library]);
            let quantity_only = f.predicate.is_none();
            (ObjectSelectorAST::Filter(f), quantity_only)
        }
        r @ ObjectSelectorAST::Ref(_) => (r.clone(), false),
    };
    let matching = objects_of(host, ctx, &selector)?;
    let mut plans: Vec<(PlayerId, Vec<ObjectId>, Vec<ObjectId>)> = Vec::new();
    for p in players_of(host, ctx, s.player)? {
        let library = host.zones().contents(ZoneId::Library(p));
        let candidates: Vec<ObjectId> = matching
            .iter()
            .copied()
            .filter(|id| library.contains(id))
            .collect();
        // CR 701.23b: a stated quality need not be found; CR 701.23d: a plain quantity must.
        let min = if quantity_only { n } else { 0 };
        let found = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec: s.choice,
                default_chooser: p,
                candidates,
                min,
                max: n,
                cr: "CR 701.23a",
            },
        )?;
        plans.push((p, library, found));
    }
    let zones = host.zones().clone();
    for (p, library, _) in &plans {
        // CR 701.23a: the searcher looks at every card of the library (only that player).
        for id in library {
            host.knowledge_mut()
                .add_known(&zones, *id, *p)
                .map_err(knowledge_err)?;
        }
    }
    let request = MoveRequest {
        position: position_of(s.position),
        ..MoveRequest::new(to)
    };
    // CR 701.23e: the found cards are not revealed.
    let events = plans
        .into_iter()
        .flat_map(|(_, _, found)| found)
        .filter(|id| host.zones().object(*id).is_some())
        .map(|id| zone_change(id, request, move_cause(to)))
        .collect();
    emit_all(host, choices, events)?;
    Ok(())
}

/// SHUFFLE (CR 701.24a, CR 701.24e): each player's library is shuffled, in APNAP order, even a
/// library of 0 or 1 cards. There is no game event for a shuffle.
fn shuffle<H: EffectHost>(
    host: &mut H,
    ctx: &EvalContext,
    player: &PlayerSelectorAST,
) -> Result<(), Interrupt> {
    for p in players_of(host, ctx, player)? {
        host.shuffle_library(p).map_err(Interrupt::Error)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// REVEAL, LOOK_AT
// ---------------------------------------------------------------------------------------------

/// REVEAL (CR 701.20a, CR 701.20b): the objects stay where they are; all players (or the `to`
/// players) learn them. A spec lets its chooser pick which of them are revealed.
fn reveal<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    to: Option<&PlayerSelectorAST>,
    spec: Option<&ChoiceSpec>,
) -> Result<(), Interrupt> {
    let mut ids = objects_of(host, ctx, objects)?;
    if let Some(s) = spec {
        let (min, max) = spec_bounds(host, ctx, s, ids.len())?;
        ids = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec: Some(s),
                default_chooser: ctx.controller,
                candidates: ids,
                min,
                max,
                cr: "CR 701.20a",
            },
        )?;
    }
    let viewers = match to {
        Some(sel) => Some(players_of(host, ctx, sel)?),
        None => None,
    };
    let zones = host.zones().clone();
    for id in ids {
        match &viewers {
            // CR 701.20a: shown to all players.
            None => host
                .knowledge_mut()
                .reveal_to_all(&zones, id)
                .map_err(knowledge_err)?,
            Some(players) => {
                for p in players {
                    host.knowledge_mut()
                        .add_known(&zones, id, *p)
                        .map_err(knowledge_err)?;
                }
            }
        }
    }
    Ok(())
}

/// LOOK_AT (CR 701.20e): only the looking player(s) learn the objects.
fn look_at<H: EffectHost>(
    host: &mut H,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    player: &PlayerSelectorAST,
) -> Result<(), Interrupt> {
    let ids = objects_of(host, ctx, objects)?;
    let viewers = players_of(host, ctx, player)?;
    let zones = host.zones().clone();
    for id in ids {
        for p in &viewers {
            host.knowledge_mut()
                .add_known(&zones, id, *p)
                .map_err(knowledge_err)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// PUT_ON_TOP_OR_BOTTOM
// ---------------------------------------------------------------------------------------------

/// PUT_ON_TOP_OR_BOTTOM (CR 401.4, CR 608.2d): `player` (or the spec's chooser) picks which
/// of the objects go to the bottom, the rest go on top; each owner arranges each of their
/// groups of two or more cards (hidden); one batch.
fn put_on_top_or_bottom<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    player: &PlayerSelectorAST,
    spec: Option<&ChoiceSpec>,
) -> Result<(), Interrupt> {
    let ids = objects_of(host, ctx, objects)?;
    if ids.is_empty() {
        return Ok(());
    }
    let decider = first_player(host, ctx, player)?.unwrap_or(ctx.controller);
    let (min, max) = match spec {
        Some(s) => spec_bounds(host, ctx, s, ids.len())?,
        None => (0, ids.len()),
    };
    let bottom = choose_objects(
        host,
        choices,
        ctx,
        ObjectChoice {
            spec,
            default_chooser: decider,
            candidates: ids.clone(),
            min,
            max,
            cr: "CR 401.4",
        },
    )?;
    // Groups per (owner, bottom?), each in ascending id order before arranging.
    let mut groups: BTreeMap<(PlayerId, bool), Vec<ObjectId>> = BTreeMap::new();
    let mut sorted = ids;
    sorted.sort_unstable();
    for id in sorted {
        let Some(owner) = host.zones().object(id).map(|r| r.owner) else {
            continue;
        };
        groups
            .entry((owner, bottom.contains(&id)))
            .or_default()
            .push(id);
    }
    // Owners in APNAP order; top group first, then bottom group.
    let owners = super::in_apnap_order(
        super::env(host),
        &groups.keys().map(|(o, _)| *o).collect::<Vec<_>>(),
    );
    let mut events = Vec::new();
    for owner in owners {
        for to_bottom in [false, true] {
            let Some(cards) = groups.remove(&(owner, to_bottom)) else {
                continue;
            };
            // CR 401.4: submit the default order. The replacement bus asks each
            // owner once, for the group that actually reaches this position.
            if to_bottom {
                // Submitted top first: each goes under the previous one.
                for id in cards {
                    let request = MoveRequest {
                        position: Position::Bottom,
                        ..MoveRequest::new(ZoneKind::Library)
                    };
                    events.push(zone_change(id, request, ZoneChangeCause::Other));
                }
            } else {
                // Submitted bottom first: the first listed ends on top.
                for id in cards.into_iter().rev() {
                    events.push(zone_change(
                        id,
                        MoveRequest::new(ZoneKind::Library),
                        ZoneChangeCause::Other,
                    ));
                }
            }
        }
    }
    emit_all(host, choices, events)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// EXILE_UNTIL, PLAY_PERMISSION_GRANT
// ---------------------------------------------------------------------------------------------

/// EXILE_UNTIL (CR 610.3, CR 610.3a, CR 610.3b, CR 610.3c): nothing moves if the "until"
/// event already happened; otherwise the objects are exiled in one batch and each one that
/// arrived in exile gets a scheduled return to the zone it left (the host performs it). A spell
/// can't return to the stack as a spell (CR 112.1, CR 601.2a), so the instruction is refused if it
/// would exile one and return it.
fn exile_until<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    duration: &DurationAST,
    face_down: bool,
) -> Result<(), Interrupt> {
    // CR 610.3a, CR 610.3b: the event already occurred: the object doesn't move.
    if host.duration_already_ended(duration, ctx.source) {
        return Ok(());
    }
    let ids = objects_of(host, ctx, objects)?;
    let on_stack = |id: &ObjectId| {
        let object = host.zones().object(*id);
        object.is_some_and(|o| o.zone == ZoneId::Stack)
    };
    if !never_returns(duration) && ids.iter().any(on_stack) {
        return Err(unsupported("EXILE_UNTIL from STACK"));
    }
    let owners: BTreeMap<ObjectId, PlayerId> = ids
        .iter()
        .filter_map(|id| host.zones().object(*id).map(|r| (*id, r.owner)))
        .collect();
    let request = MoveRequest {
        face_down,
        ..MoveRequest::new(ZoneKind::Exile)
    };
    let events = ids
        .iter()
        .map(|id| zone_change(*id, request, ZoneChangeCause::Exile))
        .collect();
    let Some(report) = emit_all(host, choices, events)? else {
        return Ok(());
    };
    let mut scheduled = BTreeSet::new();
    for batch in &report.executed {
        for ev in &batch.events {
            let Outcome::ZoneChange(moved) = ev.outcome else {
                continue;
            };
            let Some(owner) = owners.get(&moved.old) else {
                continue;
            };
            // Only an object that actually arrived in exile returns (CR 614.6: a replaced move
            // never happened).
            if moved.to != ZoneId::Exile || !scheduled.insert(moved.old) {
                continue;
            }
            host.schedule_exile_return(
                ExileReturn {
                    object: moved.new,
                    owner: *owner,
                    return_to: moved.from.kind(),
                    source: ctx.source,
                    face_down,
                },
                duration,
            )
            .map_err(Interrupt::Error)?;
        }
    }
    Ok(())
}

/// PLAY_PERMISSION_GRANT (CR 601.3, CR 609.4, CR 611.2a, CR 701.18b): records one permission per
/// (object, player); no game event.
fn play_permission_grant<H: EffectHost>(
    host: &mut H,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    duration: &DurationAST,
    who: &PlayerSelectorAST,
    also_as: Option<&String>,
    exile_on_graveyard: bool,
) -> Result<(), Interrupt> {
    let ids = objects_of(host, ctx, objects)?;
    let players = players_of(host, ctx, who)?;
    for id in ids {
        for p in &players {
            host.grant_play_permission(
                PlayPermission {
                    object: id,
                    who: *p,
                    also_as: also_as.cloned(),
                    exile_on_graveyard,
                    source: ctx.source,
                    granted_by: ctx.controller,
                },
                duration,
            )
            .map_err(Interrupt::Error)?;
        }
    }
    Ok(())
}
