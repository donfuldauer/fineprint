// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The zone family of effect instructions (REQ-DSL-010, SRS §14.4.5): DRAW, MILL, DISCARD,
//! MOVE, SEARCH_LIBRARY, SHUFFLE, REVEAL, LOOK_AT, PUT_ON_TOP_OR_BOTTOM, EXILE_UNTIL and
//! PLAY_PERMISSION_GRANT.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{CardId, ObjectId, PlayerId};
use fineprint_dsl::choice::{ChoiceCandidates, ChoiceSpec};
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
            attached_to,
            entry_counters,
            attacking,
            objects,
            to_zone,
            position,
            face_down,
            face_down_as,
            enter_as,
            tapped,
            under_control_of,
            transformed,
            choice,
        } => {
            if attached_to.is_some()
                || entry_counters.is_some()
                || face_down_as.is_some()
                || enter_as.is_some()
                || attacking
                    .as_ref()
                    .is_some_and(fineprint_dsl::effect::EnterAttacking::attacks)
            {
                return Err(unsupported("battlefield entry modifiers"));
            }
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
        // A live host stages entry status before observers see the batch.
        // A generic host without that staging cannot imitate it with a tap event.
        Instruction::SearchLibrary {
            tapped: Some(true), ..
        }
        | Instruction::SearchLibrary {
            remainder_tapped: Some(true),
            ..
        } => Err(unsupported("tapped")),
        Instruction::SearchLibrary {
            attached_to: Some(_),
            ..
        }
        | Instruction::SearchLibrary {
            entry_counters: Some(_),
            ..
        } => Err(unsupported("battlefield entry modifiers")),
        Instruction::SearchLibrary {
            different_names,
            shares,
            max_total_mana_value,
            one_of_each,
            named_as_each,
            aura_for,
            remainder_zone,
            split_chooser,
            split_count,
            shuffle_first,
            include_graveyard,
            include_hand,
            under_control_of,
            player,
            selector,
            count,
            to_zone,
            position,
            choice,
            reveal,
            face_down,
            ..
        } => search_library(
            host,
            choices,
            ctx,
            &SearchSpec {
                face_down: *face_down == Some(true),
                different_names: *different_names == Some(true),
                shares: shares.as_deref(),
                most: max_total_mana_value.as_ref(),
                one_of_each: one_of_each.as_deref(),
                named_as_each: named_as_each.as_ref(),
                aura_for: aura_for.as_ref(),
                remainder: *remainder_zone,
                split_chooser: split_chooser.as_ref(),
                split_count: split_count.map_or(1, |n| n as usize),
                shuffle_first: *shuffle_first == Some(true),
                include_graveyard: *include_graveyard == Some(true),
                include_hand: *include_hand == Some(true),
                under_control_of: under_control_of.as_ref(),
                reveal: *reveal == Some(true),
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
            host: stays,
        } => exile_until(
            host,
            choices,
            ctx,
            objects,
            (duration, stays.as_ref()),
            *face_down == Some(true),
        ),
        Instruction::PlayPermissionGrant {
            objects,
            duration,
            who,
            also_as,
            exile_on_graveyard,
            limit,
            until_next_grant,
            enters_tapped,
            only_if,
        } => play_permission_grant(
            host,
            ctx,
            objects,
            duration,
            who,
            also_as.as_ref(),
            *exile_on_graveyard == Some(true),
            limit.map(std::num::NonZeroU32::get),
            *until_next_grant == Some(true),
            *enters_tapped == Some(true),
            only_if.as_deref(),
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
    // CR 121.2c: the active player draws first, then the others in turn order.
    let players = super::player_values(host, ctx, player, count)?;
    let mut draws = Vec::with_capacity(players.len());
    for (p, n) in players {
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
        let Some(n) = draws_left(host, choices, p, n)? else {
            continue;
        };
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

/// CR 121.2, 614.11. How many cards an instruction makes `p` draw that says `n`, once additions to
/// it have applied, or `None` if something else happened instead of all the draws.
///
/// # Errors
/// A choice or a failure of what happens instead.
pub(super) fn draws_left<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    p: PlayerId,
    n: usize,
) -> Result<Option<usize>, Interrupt> {
    if n > 0 && host.whole_draw_replaced(choices, p, n)? {
        return Ok(None);
    }
    let more = host.cards_to_draw(p, n);
    if more > n && host.whole_draw_replaced(choices, p, more)? {
        return Ok(None);
    }
    Ok(Some(more))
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
    let counts = super::player_values(host, ctx, player, count)?;
    let mut events = Vec::new();
    for (p, amount) in counts {
        let n = host.cards_to_mill(p, super::count_of(amount));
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
    let counts = super::player_values(host, ctx, player, count)?;
    // CR 701.9b. A chooser can be someone other than the owner. Snapshot
    // the allowed subset once, then restrict each decision to that hand.
    let eligible = match spec.and_then(|s| s.candidates.as_ref()) {
        Some(ChoiceCandidates::Selector(selector)) => Some(
            objects_of(host, ctx, selector)?
                .into_iter()
                .collect::<BTreeSet<_>>(),
        ),
        Some(_) => return Err(unsupported("DISCARD needs object candidates")),
        None => None,
    };
    let mut chosen: Vec<(PlayerId, Vec<ObjectId>)> = Vec::new();
    for (p, amount) in counts {
        let n = super::count_of(amount);
        let mut hand = host.zones().contents(ZoneId::Hand(p));
        if let Some(allowed) = &eligible {
            hand.retain(|id| allowed.contains(id));
        }
        // CR 101.2.
        if host.prohibited(&crate::effects::Prohibited::Discard(p)) {
            hand.clear();
        }
        let picked = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec,
                default_chooser: p,
                candidates: hand,
                min: if spec.is_some_and(|s| s.up_to == Some(true)) {
                    0
                } else {
                    n
                },
                max: n,
                cr: "CR 701.9b",
            },
        )?;
        chosen.push((p, picked));
    }
    // CR 701.9b. The players who discard at random.
    let by_chance: Vec<(PlayerId, Option<ObjectId>)> = chosen
        .iter()
        .filter(|(_, cards)| spec.is_some_and(|s| s.random == Some(true)) && !cards.is_empty())
        .map(|(p, _)| (*p, None))
        .collect();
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
    if !by_chance.is_empty() {
        host.note_deeds(fineprint_dsl::ability::EventKind::ChanceDecided, &by_chance)?;
    }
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
pub(super) fn spec_bounds<H: EffectHost>(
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
pub(crate) fn choose_evidence<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    spec: Option<&ChoiceSpec>,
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
                spec,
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

/// The ordering includes every selected object exactly once. The
/// list of card identities stays separate from the preferred top order.
pub(crate) fn ask_top_order(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    viewer: PlayerId,
    ids: Vec<ObjectId>,
    top: &[ObjectId],
    spec: &ChoiceSpec,
) -> Result<Vec<ObjectId>, Interrupt> {
    use crate::choice::{
        ChoiceReason, ChoiceResponse, Generated, ResolvedCandidates, ResolvedChoice,
        generate_request,
    };
    let n = ids.len();
    let resolved = ResolvedChoice {
        chooser: viewer,
        candidates: ResolvedCandidates::Objects(ids),
        min: super::u64_of(n),
        max: super::u64_of(n),
        reveal_to: vec![],
        division: None,
        default: Some(ChoiceResponse::SubmitOrdering {
            top: top.to_vec(),
            bottom: vec![],
            graveyard: vec![],
        }),
        reason: ChoiceReason {
            cr: "CR 401.4".into(),
            source: ctx.source,
        },
    };
    let Generated::Ask(req) = generate_request(choices.next_request_id(), spec, resolved)? else {
        return Err(unsupported("ORDER cannot be random"));
    };
    let answer = choices.ask(req.clone())?;
    req.validate(&answer)
        .map_err(|_| failure("invalid library permutation"))?;
    let ChoiceResponse::SubmitOrdering { top, .. } = answer else {
        return Err(failure("expected top order"));
    };
    Ok(top)
}

/// REQ-DSL-010, REQ-CORE-004. A library's owner may differ from
/// the player who was told to look and reorder. The cards stay in the
/// same zone. Recording the chosen positions is private to that player.
fn order_seen_block<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    mut ids: Vec<ObjectId>,
    spec: &ChoiceSpec,
) -> Result<(), Interrupt> {
    let Some(&first) = ids.first() else {
        return Ok(());
    };
    let Some(ZoneId::Library(owner)) = host.zones().object(first).map(|o| o.zone) else {
        return Err(unsupported("ORDER needs cards in a library"));
    };
    let library = host.zones().contents(ZoneId::Library(owner));
    let n = ids.len();
    let top = library
        .get(..n)
        .ok_or_else(|| failure("invalid order size"))?;
    ids.sort_unstable();
    let mut expected = top.to_vec();
    expected.sort_unstable();
    if expected != ids {
        return Err(unsupported("ORDER needs one top block"));
    }
    let viewer = super::chooser_of(host, ctx, Some(spec), ctx.controller)?;
    if n > 1 {
        ids = ask_top_order(choices, ctx, viewer, ids, top, spec)?;
        // Reposition in reverse. A simultaneous batch would ask the owner
        // a second time and disclose another player's private decision.
        for &id in ids.iter().rev() {
            let request = MoveRequest::new(ZoneKind::Library);
            emit_all(
                host,
                choices,
                vec![zone_change(id, request, ZoneChangeCause::Other)],
            )?;
        }
    }
    let zones = host.zones().clone();
    for (index, id) in ids.into_iter().enumerate() {
        host.knowledge_mut()
            .set_position_known(&zones, viewer, owner, index, id)
            .map_err(knowledge_err)?;
    }
    Ok(())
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
    if m.to_zone == fineprint_dsl::expr::Zone::Ante {
        for id in objects_of(host, ctx, objects)? {
            // CR 407.2. As at registration, only a card of a library can be anted.
            let zone = host.zones().object(id).map(|o| o.zone);
            if zone.is_some_and(|zone| !matches!(zone, ZoneId::Library(_))) {
                return Err(unsupported("MOVE to ANTE from outside a library"));
            }
            host.ante_card(id)?;
        }
        return Ok(());
    }
    let to = destination("MOVE", m.to_zone).map_err(|why| unsupported(&why))?;
    let mut ids = objects_of(host, ctx, objects)?;
    let mut evidence = false;
    if let Some(s) = spec {
        if to == ZoneKind::Library
            && m.position == Some(DslPosition::Top)
            && s.kind == fineprint_dsl::choice::ChoiceKind::Order
        {
            return order_seen_block(host, choices, ctx, ids, s);
        }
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
            ids = choose_evidence(host, choices, ctx, Some(s), ids, required)?;
            evidence = !ids.is_empty();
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
    // A random library block is ordered by the state PRNG. Sending it
    // through the ordinary simultaneous-order question would instead give
    // the owner a chance to choose its order.
    if to == ZoneKind::Library
        && m.position.is_some()
        && spec.is_some_and(|s| s.random == Some(true))
    {
        for n in (2..=ids.len()).rev() {
            let other = super::random_index(host, n);
            ids.swap(n - 1, other);
        }
        for id in ids {
            emit_all(
                host,
                choices,
                vec![zone_change(id, request, move_cause(to))],
            )?;
        }
        return Ok(());
    }
    let reveal = matches!(
        spec.and_then(|s| s.reveal_to.as_ref()),
        Some(PlayerSelectorAST::Players(
            fineprint_dsl::expr::PlayerGroup::AllPlayers
        ))
    );
    let seen = seen_picks(host, ctx, spec, &ids)?;
    transfer(host, choices, ids, request, reveal)?;
    keep_seen_picks(host, &seen)?;
    if evidence {
        host.note_deeds(
            fineprint_dsl::ability::EventKind::EvidenceCollected,
            &[(ctx.controller, None)],
        )?;
    }
    // Everybody sees whether a single card goes on top or on the bottom.
    if let [(card, players)] = &seen[..]
        && to == ZoneKind::Library
    {
        keep_seen_place(host, *card, request.position, players)?;
    }
    Ok(())
}

/// The players who know `card`, which was put into a library at this position, know its place.
fn keep_seen_place<H: EffectHost>(
    host: &mut H,
    card: CardId,
    at: Position,
    players: &[PlayerId],
) -> Result<(), Interrupt> {
    let zones = host.zones().clone();
    let object = zones.object_of_card(card).and_then(|id| zones.object(id));
    let Some((object, ZoneId::Library(owner))) = object.map(|o| (o, o.zone)) else {
        return Ok(());
    };
    let library = zones.contents(object.zone);
    let last = library.len().saturating_sub(1);
    let index = match at {
        Position::Top => 0,
        Position::Bottom => last,
        Position::Index(n) => n.min(last),
    };
    // Something else can have happened to it instead.
    if library.get(index) != Some(&object.id) {
        return Ok(());
    }
    for &player in players {
        host.knowledge_mut()
            .set_position_known(&zones, player, owner, index, object.id)
            .map_err(knowledge_err)?;
    }
    Ok(())
}

/// The cards among `ids` whose pick `spec` shows to some players, with those of these players who
/// know the card (REQ-CORE-004).
fn seen_picks<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    spec: Option<&ChoiceSpec>,
    ids: &[ObjectId],
) -> Result<Vec<(CardId, Vec<PlayerId>)>, Interrupt> {
    let to = super::reveal_to_of(host, ctx, spec)?;
    if to.is_empty() {
        return Ok(Vec::new());
    }
    let zones = host.zones();
    let knows = |id, p| host.knowledge().can_identify(zones, p, id).unwrap_or(false);
    let seen = ids.iter().filter_map(|&id| {
        let players = to.iter().copied().filter(|&p| knows(id, p)).collect();
        Some((zones.object(id)?.card, players))
    });
    Ok(seen.collect())
}

/// A move from a hidden zone makes everybody forget the card who didn't watch it. Whoever was
/// shown the pick knows which card moved, so they still know it where it is now.
fn keep_seen_picks<H: EffectHost>(
    host: &mut H,
    seen: &[(CardId, Vec<PlayerId>)],
) -> Result<(), Interrupt> {
    if seen.is_empty() {
        return Ok(());
    }
    let zones = host.zones().clone();
    for (card, players) in seen {
        let Some(id) = zones.object_of_card(*card) else {
            continue;
        };
        if zones.is_public_info(id) != Some(false) {
            continue;
        }
        for &player in players {
            host.knowledge_mut()
                .add_known(&zones, id, player)
                .map_err(knowledge_err)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// SEARCH_LIBRARY, SHUFFLE
// ---------------------------------------------------------------------------------------------

/// The members of a `SEARCH_LIBRARY` instruction.
struct SearchSpec<'a> {
    face_down: bool,
    different_names: bool,
    shares: Option<&'a str>,
    most: Option<&'a ValueExpressionAST>,
    one_of_each: Option<&'a [fineprint_dsl::expr::PredicateAST]>,
    named_as_each: Option<&'a ObjectSelectorAST>,
    aura_for: Option<&'a ObjectSelectorAST>,
    remainder: Option<Zone>,
    split_chooser: Option<&'a PlayerSelectorAST>,
    split_count: usize,
    shuffle_first: bool,
    include_graveyard: bool,
    include_hand: bool,
    under_control_of: Option<&'a PlayerSelectorAST>,
    reveal: bool,
    player: &'a PlayerSelectorAST,
    selector: &'a ObjectSelectorAST,
    count: &'a ValueExpressionAST,
    to_zone: Zone,
    position: Option<DslPosition>,
    choice: Option<&'a ChoiceSpec>,
}

/// CR 201.2b, 701.23b. A split card can have more than one name.
/// Request a single pick at a time so no later answer can share even
/// one of those names. Declining ends this search without a new prompt.
fn find_different<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    pick: ObjectChoice<'_>,
) -> Result<Vec<ObjectId>, Interrupt> {
    let mut names = BTreeMap::new();
    for id in pick.candidates {
        if let Some(view) = super::env(host).object(id)
            && !view.characteristics.names.is_empty()
        {
            names.insert(id, view.characteristics.names);
        }
    }
    let max = pick.max;
    let mut found = Vec::new();
    while found.len() < max && !names.is_empty() {
        let choice = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                candidates: names.keys().copied().collect(),
                spec: pick.spec,
                default_chooser: pick.default_chooser,
                cr: pick.cr,
                min: 0,
                max: 1,
            },
        )?;
        let Some(&id) = choice.first() else { break };
        let selected = names
            .remove(&id)
            .ok_or_else(|| failure("unknown search pick"))?;
        names.retain(|_, other| selected.is_disjoint(other));
        found.push(id);
    }
    Ok(found)
}

/// CR 701.23a, 701.23b. The cards that may be found for each question of a search with one card for
/// each filter or for each object. `None` for any other search.
fn search_slots<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    s: &SearchSpec<'_>,
    candidates: &[ObjectId],
) -> Result<Option<Vec<Vec<ObjectId>>>, Interrupt> {
    let env = super::env(host);
    let mut slots = Vec::new();
    if let Some(filters) = s.one_of_each {
        for filter in filters {
            let mut fits = Vec::new();
            for &id in candidates {
                if let Some(view) = env.object(id)
                    && crate::interp::eval_predicate_object(env, ctx, filter, &view)
                        .map_err(super::interp_err)?
                {
                    fits.push(id);
                }
            }
            slots.push(fits);
        }
    } else if let Some(models) = s.named_as_each {
        // CR 201.2a.
        for model in objects_of(host, ctx, models)? {
            let names = env.object(model).map(|v| v.characteristics.names);
            let names = names.unwrap_or_default();
            let same = |id: &ObjectId| {
                env.object(*id)
                    .is_some_and(|v| !v.characteristics.names.is_disjoint(&names))
            };
            slots.push(candidates.iter().copied().filter(same).collect());
        }
    } else {
        return Ok(None);
    }
    Ok(Some(slots))
}

/// CR 701.23b. At most one card for each slot, and no card for two of them.
fn find_slots<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    pick: &ObjectChoice<'_>,
    slots: Vec<Vec<ObjectId>>,
) -> Result<Vec<ObjectId>, Interrupt> {
    let mut found: Vec<ObjectId> = Vec::new();
    for mut candidates in slots {
        candidates.retain(|id| !found.contains(id));
        if candidates.is_empty() || found.len() >= pick.max {
            continue;
        }
        let chosen = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec: pick.spec,
                default_chooser: pick.default_chooser,
                candidates,
                min: 0,
                max: 1,
                cr: pick.cr,
            },
        )?;
        found.extend(chosen.first());
    }
    Ok(found)
}

/// CR 202.3, 701.23b. One card at a time, so that the mana values of the found cards never add up
/// to more than `most`.
fn find_within<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    pick: ObjectChoice<'_>,
    most: i64,
) -> Result<Vec<ObjectId>, Interrupt> {
    let mut left = most;
    let mut open: BTreeMap<ObjectId, i64> = BTreeMap::new();
    for id in pick.candidates {
        if let Some(view) = super::env(host).object(id) {
            open.insert(id, view.mana_value);
        }
    }
    let mut found = Vec::new();
    loop {
        open.retain(|_, value| *value <= left);
        if found.len() >= pick.max || open.is_empty() {
            return Ok(found);
        }
        let choice = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                candidates: open.keys().copied().collect(),
                spec: pick.spec,
                default_chooser: pick.default_chooser,
                cr: pick.cr,
                min: 0,
                max: 1,
            },
        )?;
        let Some(&id) = choice.first() else {
            return Ok(found);
        };
        let value = open
            .remove(&id)
            .ok_or_else(|| failure("unknown search pick"))?;
        left -= value;
        found.push(id);
    }
}

/// `SEARCH_LIBRARY.shares`: no two found cards have the same power.
const NO_POWER: &str = "NO_POWER";

/// `SEARCH_LIBRARY.shares`: the search finds the whole number of cards or none.
const ALL_OR_NONE: &str = "ALL_OR_NONE";
/// The `shares` of a search that finds at most one card for each object with the same name.
const ONE_PER_NAMESAKE: &str = "ONE_PER_NAMESAKE";

/// CR 201.2, 701.23b. One card at a time, at most one for each of the objects that the selector
/// compares names with. An object has one card at most, and a card serves one object only.
fn find_namesakes<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    pick: ObjectChoice<'_>,
    selector: &ObjectSelectorAST,
) -> Result<Vec<ObjectId>, Interrupt> {
    use fineprint_dsl::expr::PredicateAST;
    let ObjectSelectorAST::Filter(f) = selector else {
        return Err(unsupported("ONE_PER_NAMESAKE needs a filter"));
    };
    let Some(PredicateAST::SharesAny { with_any, .. }) = f.predicate.as_deref() else {
        return Err(unsupported(
            "ONE_PER_NAMESAKE needs SHARES of a name with withAny",
        ));
    };
    let names_of = |host: &H, id: ObjectId| {
        (super::env(host).object(id)).map(|view| view.characteristics.names)
    };
    let mut wanted = Vec::new();
    for id in objects_of(host, ctx, with_any)? {
        wanted.extend(names_of(host, id).filter(|names| !names.is_empty()));
    }
    let mut left = pick.candidates;
    let mut found = Vec::new();
    loop {
        left.retain(|&id| {
            names_of(host, id).is_some_and(|own| wanted.iter().any(|w| !w.is_disjoint(&own)))
        });
        if left.is_empty() || found.len() >= pick.max {
            return Ok(found);
        }
        let one = ObjectChoice {
            candidates: left.clone(),
            spec: pick.spec,
            default_chooser: pick.default_chooser,
            cr: pick.cr,
            min: 0,
            max: 1,
        };
        let Some(&id) = choose_objects(host, choices, ctx, one)?.first() else {
            return Ok(found);
        };
        let own = names_of(host, id).unwrap_or_default();
        if let Some(at) = wanted.iter().position(|w| !w.is_disjoint(&own)) {
            wanted.remove(at);
        }
        left.retain(|other| *other != id);
        found.push(id);
    }
}

/// CR 208.1, 701.23b. One card at a time, each with a power that no card before it has.
fn find_powers<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    pick: ObjectChoice<'_>,
) -> Result<Vec<ObjectId>, Interrupt> {
    let mut open: BTreeMap<ObjectId, i64> = BTreeMap::new();
    for id in pick.candidates {
        if let Some(power) = super::env(host).object(id).and_then(|view| view.power) {
            open.insert(id, power);
        }
    }
    let mut found = Vec::new();
    while found.len() < pick.max && !open.is_empty() {
        let choice = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                candidates: open.keys().copied().collect(),
                spec: pick.spec,
                default_chooser: pick.default_chooser,
                cr: pick.cr,
                min: 0,
                max: 1,
            },
        )?;
        let Some(&id) = choice.first() else { break };
        let power = open
            .remove(&id)
            .ok_or_else(|| failure("unknown search pick"))?;
        open.retain(|_, other| *other != power);
        found.push(id);
    }
    Ok(found)
}

/// CR 205.3, 701.23b. One card at a time, so that every found card still has a land type or a
/// creature type that all those before it have. A first card needs no such type.
fn find_sharing<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    pick: ObjectChoice<'_>,
    kind: &str,
) -> Result<Vec<ObjectId>, Interrupt> {
    let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled()
        .map_err(|_| failure("missing vocabulary"))?;
    let card_type = if kind == "LAND_TYPE" {
        "Land"
    } else {
        "Creature"
    };
    let words: BTreeSet<&str> = vocab.subtypes_of(card_type).collect();
    let mut open: BTreeMap<ObjectId, BTreeSet<String>> = BTreeMap::new();
    for id in pick.candidates {
        if let Some(view) = super::env(host).object(id) {
            let mut types = view.characteristics.subtypes;
            types.retain(|t| words.contains(t.as_str()));
            open.insert(id, types);
        }
    }
    let mut found = Vec::new();
    while found.len() < pick.max && !open.is_empty() {
        let choice = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                candidates: open.keys().copied().collect(),
                spec: pick.spec,
                default_chooser: pick.default_chooser,
                cr: pick.cr,
                min: 0,
                max: 1,
            },
        )?;
        let Some(&id) = choice.first() else { break };
        let common = open
            .remove(&id)
            .ok_or_else(|| failure("unknown search pick"))?;
        for types in open.values_mut() {
            types.retain(|t| common.contains(t));
        }
        open.retain(|_, types| !types.is_empty());
        found.push(id);
    }
    Ok(found)
}

/// SEARCH_LIBRARY (CR 701.23a, CR 701.23b, CR 701.23d, CR 701.23e, CR 608.2d): the searcher
/// looks at the indicated library. An explicit chooser can search a different player's
/// library. The searcher finds up to `count` cards matching the selector
/// (none required for a stated quality, CR 701.23b; exactly as many as possible for a plain
/// quantity, CR 701.23d). There is no shuffle unless explicitly requested. Several
/// players choose in APNAP order (CR 701.23i), then every found card moves in one batch, the
/// players in that order (CR 101.4, CR 608.2e).
fn search_library<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    s: &SearchSpec<'_>,
) -> Result<(), Interrupt> {
    let to = destination("SEARCH_LIBRARY", s.to_zone).map_err(|why| unsupported(&why))?;
    let controller = if let Some(who) = s.under_control_of {
        if to != ZoneKind::Battlefield {
            return Err(unsupported("search controller requires battlefield"));
        }
        let eligible = players_of(host, ctx, who)?;
        match eligible.as_slice() {
            [] => return Ok(()),
            [p] => Some(*p),
            _ => return Err(unsupported("a permanent needs one controller")),
        }
    } else {
        None
    };
    if (s.different_names || s.remainder.is_some())
        && (s.include_hand || s.shuffle_first || s.choice.is_some_and(|c| c.random == Some(true)))
        || s.split_chooser.is_some() && (s.remainder.is_none() || !s.reveal)
    {
        return Err(unsupported("incompatible search options"));
    }
    let remainder = s
        .remainder
        .map(|zone| destination("SEARCH_LIBRARY", zone).map_err(|why| unsupported(&why)))
        .transpose()?;
    if let Some(other) = remainder
        && (other == to && !(to == ZoneKind::Battlefield && controller.is_some())
            || s.position.is_some()
            || !matches!(
                other,
                ZoneKind::Hand | ZoneKind::Graveyard | ZoneKind::Exile | ZoneKind::Battlefield
            )
            || !matches!(
                to,
                ZoneKind::Hand
                    | ZoneKind::Graveyard
                    | ZoneKind::Exile
                    | ZoneKind::Battlefield
                    | ZoneKind::Library
            ))
    {
        return Err(unsupported("invalid split search destination"));
    }
    if s.shuffle_first
        && (s.include_graveyard
            || s.include_hand
            || to != ZoneKind::Library
            || s.position != Some(DslPosition::Top))
    {
        return Err(unsupported("shuffleFirst requires LIBRARY TOP"));
    }
    let n = super::count_of(value_of(host, ctx, s.count)?);
    // The selector is evaluated over libraries: a search always looks in a library.
    let (selector, quantity_only) = match s.selector {
        ObjectSelectorAST::Filter(f) => {
            let mut f = f.clone();
            let mut zones = vec![Zone::Library];
            if s.include_graveyard {
                zones.push(Zone::Graveyard);
            }
            if s.include_hand {
                zones.push(Zone::Hand);
            }
            f.zones = Some(zones);
            let quantity_only = f.predicate.is_none();
            (ObjectSelectorAST::Filter(f), quantity_only)
        }
        r @ ObjectSelectorAST::Ref(_) => (r.clone(), false),
    };
    let mut matching = objects_of(host, ctx, &selector)?;
    if let Some(ObjectSelectorAST::Ref(reference)) = s.aura_for {
        // CR 608.2h. The object may have gone.
        let named = crate::interp::information_sources(super::env(host), ctx, reference)
            .map_err(super::interp_err)?;
        let Some(crate::interp::Referent::Object(to)) = named.first() else {
            return Err(unsupported("auraFor without an object"));
        };
        matching.retain(|&aura| host.aura_could_go_on(aura, *to));
    }
    let mut plans: Vec<(PlayerId, Vec<ObjectId>, Vec<ObjectId>)> = Vec::new();
    for p in players_of(host, ctx, s.player)? {
        // CR 101.2, 101.3. A player who can't search does only the rest of the effect.
        let searcher = super::chooser_of(host, ctx, s.choice, p)?;
        if host.cant_search(searcher) {
            continue;
        }
        // CR 701.23a–b. Every card in each searched hidden zone
        // is seen, even when no matching card is found.
        let mut looked_at = host.zones().contents(ZoneId::Library(p));
        if let Some(depth) = host.search_depth(searcher) {
            looked_at.truncate(depth);
        }
        let searched: BTreeSet<_> = looked_at.iter().copied().collect();
        if s.include_hand {
            looked_at.extend(host.zones().contents(ZoneId::Hand(p)));
        }
        // A combined search has one bound across both zones. Only a
        // matching card in the hidden zone may go unfound for quality.
        let mut public = BTreeSet::new();
        let candidates = matching
            .iter()
            .copied()
            .filter(|id| host.may_be_found(*id))
            .filter(|id| match host.zones().object(*id).map(|card| card.zone) {
                Some(ZoneId::Library(owner)) => owner == p && searched.contains(id),
                Some(ZoneId::Hand(owner)) if s.include_hand => owner == p,
                Some(ZoneId::Graveyard(owner)) if s.include_graveyard && owner == p => {
                    public.insert(*id);
                    true
                }
                _ => false,
            })
            .collect();
        let optional = s.choice.is_some_and(|choice| choice.up_to == Some(true));
        let min = if optional {
            0
        } else if quantity_only {
            n
        } else {
            public.len().min(n)
        };
        // CR 701.23. Somebody else may make the choices of the player who searches. Both see the
        // cards.
        let master = host.search_master(searcher);
        if let Some(master) = master {
            let zones = host.zones().clone();
            for id in &looked_at {
                host.knowledge_mut()
                    .add_known(&zones, *id, master)
                    .map_err(knowledge_err)?;
            }
        }
        let asked = s.choice.filter(|_| master.is_none());
        let decider = master.unwrap_or(p);
        let pick = ObjectChoice {
            spec: asked,
            default_chooser: decider,
            candidates,
            min,
            max: n,
            cr: "CR 701.23a",
        };
        let slots = search_slots(host, ctx, s, &pick.candidates)?;
        let mut found = if let Some(slots) = slots {
            find_slots(host, choices, ctx, &pick, slots)?
        } else if s.shares == Some(NO_POWER) {
            find_powers(host, choices, ctx, pick)?
        } else if s.shares == Some(ONE_PER_NAMESAKE) {
            find_namesakes(host, choices, ctx, pick, s.selector)?
        } else if let Some(kind) = s.shares.filter(|kind| *kind != ALL_OR_NONE) {
            find_sharing(host, choices, ctx, pick, kind)?
        } else if let Some(most) = s.most {
            let most = value_of(host, ctx, most)?;
            find_within(host, choices, ctx, pick, most)?
        } else if s.different_names {
            find_different(host, choices, ctx, pick)?
        } else {
            choose_objects(host, choices, ctx, pick)?
        };
        // CR 701.23b. A hidden selection may fill the last slot.
        // If the player stopped short of the limit, any remaining
        // public matches still have to be found to the extent possible.
        if !optional
            && s.one_of_each.is_none()
            && s.named_as_each.is_none()
            && !s.different_names
            && s.shares.is_none()
            && found.len() < n
            && !public.is_empty()
        {
            for id in &found {
                public.remove(id);
            }
            let required = (n - found.len()).min(public.len());
            found.extend(choose_objects(
                host,
                choices,
                ctx,
                ObjectChoice {
                    spec: asked,
                    default_chooser: decider,
                    candidates: public.into_iter().collect(),
                    min: required,
                    max: required,
                    cr: "CR 701.23b",
                },
            )?);
            found.sort_unstable();
        }
        // "Exactly two cards": with fewer, none is found.
        if s.shares == Some(ALL_OR_NONE) && found.len() < n {
            found.clear();
        }
        plans.push((p, looked_at, found));
    }
    let zones = host.zones().clone();
    for (p, looked_at, _) in &plans {
        // CR 701.23a. The player looking at the cards need not own
        // the library. That permission does not extend to its owner.
        let searcher = super::chooser_of(host, ctx, s.choice, *p)?;
        for id in looked_at {
            host.knowledge_mut()
                .add_known(&zones, *id, searcher)
                .map_err(knowledge_err)?;
        }
        host.searched_library(searcher, *p)?;
    }
    for (p, _, found) in &mut plans {
        // CR 614.1a. The rule is about a player who searches their own library.
        if super::chooser_of(host, ctx, s.choice, *p)? != *p {
            continue;
        }
        let here: Vec<ObjectId> = found
            .iter()
            .copied()
            .filter(|&id| {
                host.zones().object(id).map(|card| card.zone) == Some(ZoneId::Library(*p))
            })
            .collect();
        if host.exile_found(choices, *p, &here)? {
            found.retain(|id| !here.contains(id));
        }
    }
    if s.shuffle_first {
        // CR 701.24b. The found cards never leave the library. A reveal
        // precedes the shuffle, and the shuffle excludes all found cards.
        for (p, _, found) in plans {
            let searcher = super::chooser_of(host, ctx, s.choice, p)?;
            if s.reveal {
                reveal_search_cards(host, &found)?;
            }
            let found = if found.len() > 1 {
                let mut order =
                    ChoiceSpec::new(s.player.clone(), fineprint_dsl::choice::ChoiceKind::Order);
                order.hidden = Some(true);
                ask_top_order(choices, ctx, searcher, found.clone(), &found, &order)?
            } else {
                found
            };
            host.shuffle_except_top(p, &found)
                .map_err(Interrupt::Error)?;
            // CR 401.4. The order of several cards placed at once stays
            // private, even if everyone was shown which cards were found.
            let viewers = if s.reveal && found.len() == 1 {
                host.players()
            } else {
                vec![searcher]
            };
            let zones = host.zones().clone();
            for (index, &object) in found.iter().enumerate() {
                for &viewer in &viewers {
                    host.knowledge_mut()
                        .set_position_known(&zones, viewer, p, index, object)
                        .map_err(knowledge_err)?;
                }
            }
        }
        return Ok(());
    }
    if let Some(other) = remainder {
        // CR 608.2d–e. All searches precede the reveal and subdivision.
        // The cards remain in the library until the simultaneous transfer.
        if s.reveal {
            for (_, _, found) in &plans {
                reveal_search_cards(host, found)?;
            }
        }
        let mut transfers = Vec::new();
        for (player, _, found) in plans {
            if found.is_empty() {
                continue;
            }
            let chooser = if let Some(who) = s.split_chooser {
                let players = players_of(host, ctx, who)?;
                let [p] = players.as_slice() else {
                    return Err(unsupported("split search requires one chooser"));
                };
                *p
            } else {
                super::chooser_of(host, ctx, s.choice, player)?
            };
            let first = choose_objects(
                host,
                choices,
                ctx,
                ObjectChoice {
                    spec: None,
                    default_chooser: chooser,
                    candidates: found.clone(),
                    // CR 609.3. As many as were found.
                    min: s.split_count.min(found.len()),
                    max: s.split_count.min(found.len()),
                    cr: "CR 608.2d",
                },
            )?;
            transfers.extend(found.into_iter().map(|id| {
                (
                    id,
                    if first.contains(&id) {
                        MoveRequest {
                            // Only a permanent enters under somebody's control.
                            controller: controller.filter(|_| to == ZoneKind::Battlefield),
                            ..MoveRequest::new(to)
                        }
                    } else {
                        MoveRequest::new(other)
                    },
                )
            }));
        }
        return move_search_cards(host, choices, transfers, s.reveal);
    }
    let request = MoveRequest {
        position: position_of(s.position),
        controller,
        face_down: s.face_down,
        ..MoveRequest::new(to)
    };
    // CR 406.3. The searcher saw the cards, so they still know the ones exiled face down.
    let mut known = Vec::new();
    if s.face_down {
        for (p, _, found) in &plans {
            let searcher = super::chooser_of(host, ctx, s.choice, *p)?;
            for id in found {
                known.extend(host.zones().object(*id).map(|o| (o.card, vec![searcher])));
            }
        }
    }
    // Keep the selected order. Only the cards that were found are shown.
    let found = plans
        .into_iter()
        .flat_map(|(_, _, found)| found)
        .filter(|id| host.zones().object(*id).is_some())
        .collect::<Vec<_>>();
    let seen = seen_picks(host, ctx, s.choice, &found)?;
    transfer(host, choices, found, request, s.reveal)?;
    keep_seen_picks(host, &known)?;
    keep_seen_picks(host, &seen)
}

fn reveal_search_cards<H: EffectHost>(host: &mut H, found: &[ObjectId]) -> Result<(), Interrupt> {
    let zones = host.zones().clone();
    for &object in found {
        host.knowledge_mut()
            .reveal_to_all(&zones, object)
            .map_err(knowledge_err)?;
        host.announce_search_reveal(object);
    }
    Ok(())
}

// Only the selected objects are public. Track a selected card through
// the actual transfer, never through a prevented or substituted event.
fn transfer<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    found: Vec<ObjectId>,
    request: MoveRequest,
    reveal: bool,
) -> Result<(), Interrupt> {
    if reveal {
        reveal_search_cards(host, &found)?;
    }
    move_search_cards(
        host,
        choices,
        found.into_iter().map(|id| (id, request)).collect(),
        reveal,
    )
}

fn move_search_cards<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    found: Vec<(ObjectId, MoveRequest)>,
    reveal: bool,
) -> Result<(), Interrupt> {
    let events = found
        .iter()
        .map(|&(id, request)| zone_change(id, request, move_cause(request.to)))
        .collect();
    if let Some(report) = emit_all(host, choices, events)?
        && reveal
    {
        // A hidden-zone transfer normally removes information. A revealed
        // card put into a hand is still known, never an unrelated replacement.
        let zones = host.zones().clone();
        let selected: BTreeSet<_> = found.into_iter().map(|(id, _)| id).collect();
        for event in report.executed.iter().flat_map(|batch| &batch.events) {
            if let Outcome::ZoneChange(m) = event.outcome
                && selected.contains(&m.old)
                && matches!(m.to, ZoneId::Hand(_))
                && zones.object(m.new).is_some()
            {
                host.knowledge_mut()
                    .reveal_to_all(&zones, m.new)
                    .map_err(knowledge_err)?;
            }
        }
    }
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
    (duration, stays): (&DurationAST, Option<&fineprint_dsl::expr::ReferenceAST>),
    face_down: bool,
) -> Result<(), Interrupt> {
    let source = match stays {
        None => ctx.source,
        Some(reference) => objects_of(host, ctx, &ObjectSelectorAST::Ref(reference.clone()))?
            .first()
            .copied(),
    };
    // CR 610.3a, CR 610.3b: the event already occurred: the object doesn't move.
    if host.duration_already_ended(duration, source) {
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
            if !scheduled.insert(moved.old) {
                continue;
            }
            // Only an object that actually arrived in exile returns (CR 614.6: a replaced move
            // never happened). CR 731.3a. Every card of a melded or merged permanent does.
            let mut arrived = host.other_cards(moved.new);
            arrived.retain(|id| {
                let object = host.zones().object(*id);
                object.is_some_and(|o| o.zone == ZoneId::Exile)
            });
            if moved.to == ZoneId::Exile {
                arrived.insert(0, moved.new);
            }
            for object in arrived {
                host.schedule_exile_return(
                    ExileReturn {
                        object,
                        owner: *owner,
                        return_to: moved.from.kind(),
                        source,
                        face_down,
                    },
                    duration,
                )
                .map_err(Interrupt::Error)?;
            }
        }
    }
    Ok(())
}

/// PLAY_PERMISSION_GRANT (CR 601.3, CR 609.4, CR 611.2a, CR 701.18b): records one permission per
/// (object, player); no game event.
#[allow(clippy::too_many_arguments)]
fn play_permission_grant<H: EffectHost>(
    host: &mut H,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    duration: &DurationAST,
    who: &PlayerSelectorAST,
    also_as: Option<&String>,
    exile_on_graveyard: bool,
    limit: Option<u32>,
    until_next_grant: bool,
    enters_tapped: bool,
    only_if: Option<&fineprint_dsl::expr::PredicateAST>,
) -> Result<(), Interrupt> {
    let ids = objects_of(host, ctx, objects)?;
    let players = players_of(host, ctx, who)?;
    if until_next_grant && !ids.is_empty() {
        host.end_previous_grants(ctx.source);
    }
    let group = host.next_play_group();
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
                    limit: limit.map(|n| (group, n)),
                    until_next_grant,
                    enters_tapped,
                    only_if: only_if.cloned(),
                },
                duration,
            )
            .map_err(Interrupt::Error)?;
        }
    }
    Ok(())
}
