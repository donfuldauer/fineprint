// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The counter family of effect instructions (REQ-DSL-010, REQ-SUB-002, SRS §14.4.5, §10.2):
//! PUT_COUNTERS, REMOVE_COUNTERS, MOVE_COUNTERS, COPY_COUNTERS and PROLIFERATE, the registration of the
//! counter-backed replacement effects (shield, stun and finality counters) and the resolution
//! of the rad-counter trigger.
//!
//! Counter kinds are open strings (REQ-SUB-002): any kind may be put on an object or a player.
//! Only the kinds the CR gives rules carry behaviour here; keyword counters need nothing in
//! this module because layer 6 reads them (CR 122.1b, CR 613.1f).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{ObjectSelectorAST, ValueExpressionAST};

use super::tokens::TokenHost;
use super::{
    EffectHost, ObjectChoice, Prohibited, apnap, choose_objects, chooser_of, effective_spec, env,
    failure, in_apnap_order, interp_err, reveal_to_of, value_of, wrong_family,
};
use crate::choice::definition_errors;
use crate::choice::{
    ChoiceContext, ChoiceReason, ChoiceResponse, ChoiceTarget, Generated, Interrupt,
    ResolvedCandidates, ResolvedChoice, generate_request,
};
use crate::events::{CounterTarget, EventBatch, GameEvent, Outcome, ZoneChangeCause};
use crate::interp::{EvalContext, Referent, resolve_reference, select_objects};
use crate::replacement::{BusReport, ReplacementEffect};
use crate::zones::{MoveRequest, ZoneId, ZoneKind};

/// The kind of a shield counter (CR 122.1c).
const SHIELD: &str = "shield";
/// The kind of a stun counter (CR 122.1d).
const STUN: &str = "stun";
/// The kind of a finality counter (CR 122.1h).
const FINALITY: &str = "finality";
/// The kind of a rad counter (CR 122.1i, CR 729.1).
const RAD: &str = "rad";

/// Runs one instruction of the counter family (REQ-DSL-010, REQ-DSL-011, REQ-SUB-002,
/// REQ-EVENT-001): PUT_COUNTERS, REMOVE_COUNTERS, MOVE_COUNTERS, COPY_COUNTERS and PROLIFERATE.
///
/// Every change goes through [`EffectHost::emit`] (the replacement and prevention bus); choices
/// follow the instruction's `ChoiceSpec` (CR 608.2d) and are asked before the events that
/// depend on them; impossible parts are ignored (CR 101.3, CR 609.3); information is read once
/// (CR 608.2h). See docs/DECISIONS.md, "#60 FP-058", for the judgement calls.
///
/// # Errors
/// [`Interrupt::Pending`] when a player must decide; [`Interrupt::Error`] with
/// `ChoiceError::Procedure("wrong instruction family: <OP> is not a counter instruction")` for
/// an instruction that is not in this family, or any host, interpreter or bus failure.
pub fn execute_counter_instruction<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    let result = dispatch(host, choices, ctx, instruction);
    let typed = host.reports_definition_errors();
    definition_errors(typed, Some(instruction.name()), result)
}

fn dispatch<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    match instruction {
        // How many of an "up to" total are put is settled as the ability goes on the stack.
        Instruction::PutCounters {
            maximum_total,
            up_to: _,
            divided,
            objects,
            kind,
            count,
        } => {
            // CR 608.2d. A kind that was not chosen puts no counter.
            let Some(kind) = ctx.counter_kind(kind) else {
                return Ok(());
            };
            if *divided == Some(true) {
                divide_counters(host, choices, ctx, objects, kind, count)
            } else {
                put_counters(host, choices, ctx, objects, kind, count, *maximum_total)
            }
        }
        Instruction::RemoveCounters {
            objects,
            kind,
            count,
        } => {
            // CR 608.2d. A kind that was not chosen removes no counter.
            let Some(kind) = ctx.counter_kind(kind) else {
                return Ok(());
            };
            remove_counters(host, choices, ctx, objects, kind, count)
        }
        Instruction::RemoveSelectedCounters {
            objects,
            kind,
            count,
            up_to,
        } => remove_selected(
            host,
            choices,
            ctx,
            objects,
            kind.as_deref(),
            count.as_ref(),
            *up_to == Some(true),
        ),
        Instruction::CopyCounters {
            from,
            objects,
            kind,
            each,
            or_remove,
        } => copy_counters(
            host,
            choices,
            ctx,
            from.as_ref(),
            objects,
            kind.as_deref(),
            each.map(i64::from),
            *or_remove,
        ),
        Instruction::MoveCounters {
            from,
            to,
            kind,
            count,
        } => {
            let Some(kind) = ctx.counter_kind(kind) else {
                return Ok(());
            };
            move_counters(host, choices, ctx, from, to, kind, count)
        }
        Instruction::Proliferate { choice } => proliferate(host, choices, ctx, choice.as_ref()),
        other => Err(wrong_family("counter", other.name())),
    }
}

/// Registers the replacement and prevention effects that counters of `kind` on `object` create
/// (REQ-SUB-002): shield counters (CR 122.1c) one destruction replacement and one damage
/// prevention effect, stun counters (CR 122.1d) one untap replacement, finality counters
/// (CR 122.1h) one graveyard-to-exile replacement. Every other kind is a no-op: keyword counters
/// are read by layer 6 (CR 122.1b, CR 613.1f), and poison, energy, experience, ticket, rad and
/// any other kind carry no counter-backed replacement effect.
///
/// Idempotent: "one or more" counters create a single effect, so an effect is added only when
/// the registry holds none with the same source (`Some(object)`) and the same description. The
/// registered effects apply only while the object holds a counter of the kind (their matchers
/// require it). New effect ids come from [`EffectHost::next_effect_id`].
///
/// # Errors
/// [`Interrupt::Error`] when the registry refuses an effect.
pub fn ensure_counter_rules<H: EffectHost>(
    host: &mut H,
    object: ObjectId,
    kind: &str,
) -> Result<(), Interrupt> {
    type Make = fn(EffectId, ObjectId) -> ReplacementEffect;
    let makers: &[Make] = match kind {
        // CR 122.1c: a single replacement effect and a single prevention effect.
        SHIELD => &[
            ReplacementEffect::shield_counter_destroy,
            ReplacementEffect::shield_counter_damage,
        ],
        // CR 122.1d: a single replacement effect that stops the permanent from untapping.
        STUN => &[ReplacementEffect::stun_counter],
        // CR 122.1h: a single replacement effect that exiles it instead.
        FINALITY => &[ReplacementEffect::finality_counter],
        // CR 122.1b, CR 613.1f: keyword counters work through layer 6; other kinds are open
        // counters without built-in replacement effects (REQ-SUB-002).
        _ => return Ok(()),
    };
    for make in makers {
        // The description identifies the effect; the placeholder id is never registered.
        let description = make(EffectId::new(0), object).description;
        let exists = {
            let registry = host.registry_mut();
            registry.ids().into_iter().any(|id| {
                registry
                    .get(id)
                    .is_some_and(|e| e.source == Some(object) && e.description == description)
            })
        };
        if exists {
            continue;
        }
        let id = host.next_effect_id();
        host.registry_mut()
            .add(make(id, object))
            .map_err(|e| failure(format!("registering a counter effect: {e}")))?;
    }
    Ok(())
}

/// Resolves the rad-counter trigger for `player`, whose precombat main phase begins
/// (REQ-SUB-002; CR 729.1, CR 729.1a, CR 122.1i): the player mills as many cards as they have
/// rad counters (as many as possible, CR 701.17b), then for each nonland card milled this way
/// loses 1 life and removes one rad counter. A milled card counts in whatever public zone it
/// moved to (CR 701.17c). A player without rad counters does nothing.
///
/// The mill is one batch of `ZoneChange` events with cause `Mill`; the life loss and the
/// counter removal are one later batch. A "can't lose life" player (CR 119.8, CR 101.2) loses
/// none but still removes the counters; a replaced life loss does not change the counter
/// removal either.
///
/// # Errors
/// [`Interrupt::Pending`] when a replacement choice is needed; [`Interrupt::Error`] on a bus or
/// host failure.
pub fn resolve_rad_counters<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    player: PlayerId,
) -> Result<(), Interrupt> {
    if !host.players().contains(&player) {
        return Ok(());
    }
    // CR 729.1: N is the number of rad counters the player has.
    let n = host.player_counters(player).get(RAD).copied().unwrap_or(0);
    if n <= 0 {
        return Ok(());
    }
    let take = super::count_of(n);
    let milled: Vec<ObjectId> = host
        .zones()
        .contents(ZoneId::Library(player))
        .into_iter()
        .take(take)
        .collect();
    if milled.is_empty() {
        return Ok(());
    }
    let events = milled
        .iter()
        .map(|id| GameEvent::ZoneChange {
            object: *id,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause: ZoneChangeCause::Mill,
        })
        .collect();
    let report = host.emit(choices, EventBatch::from_events(events))?;
    // CR 729.1, CR 701.17c: for each nonland card milled this way, in the public zone it moved
    // to (a replacement can change that zone).
    let milled: BTreeSet<ObjectId> = milled.into_iter().collect();
    let mut k: i64 = 0;
    for batch in &report.executed {
        for ev in &batch.events {
            let Outcome::ZoneChange(moved) = ev.outcome else {
                continue;
            };
            if !milled.contains(&moved.old) || !moved.to.kind().is_public() {
                continue;
            }
            let land = host
                .object(moved.new)
                .is_some_and(|v| v.characteristics.card_types.contains("Land"));
            if !land {
                k = k.saturating_add(1);
            }
        }
    }
    if k <= 0 {
        return Ok(());
    }
    let mut events = Vec::with_capacity(2);
    // CR 119.8, CR 101.2: a player who can't lose life loses none.
    if host.radiation_gives_life(player) {
        // CR 614.1a: it isn't lost, so only a rule about gaining life matters.
        if !host.prohibited(&Prohibited::GainLife(player)) {
            events.push(GameEvent::LifeChange { player, delta: k });
        }
    } else if !host.prohibited(&Prohibited::LoseLife(player)) {
        events.push(GameEvent::LifeChange { player, delta: -k });
    }
    // CR 729.1: one rad counter per nonland card milled (the event layer clamps at the held
    // amount).
    events.push(GameEvent::RemoveCounters {
        target: CounterTarget::Player(player),
        kind: RAD.to_owned(),
        amount: k,
    });
    host.emit(choices, EventBatch::from_events(events))?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// Emits `events` as one batch of simultaneous events (CR 608.2f); nothing for none.
pub(super) fn emit_events<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    events: Vec<GameEvent>,
) -> Result<Option<BusReport>, Interrupt> {
    if events.is_empty() {
        return Ok(None);
    }
    host.emit(choices, EventBatch::from_events(events))
        .map(Some)
}

/// The number of counters of `kind` on a counter target now.
fn held<H: TokenHost>(host: &H, target: CounterTarget, kind: &str) -> i64 {
    let counters = match target {
        CounterTarget::Player(p) => host.player_counters(p),
        CounterTarget::Object(o) => host.object_counters(o),
    };
    counters.get(kind).copied().unwrap_or(0)
}

/// The players and the objects (present in a zone) a selector names now: players in APNAP
/// order (CR 101.4), objects ascending and distinct (CR 101.3: a gone object is ignored). A
/// reference may name players and objects alike (CR 122.1: counters go on objects and
/// players).
fn counter_targets<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    sel: &ObjectSelectorAST,
) -> Result<Vec<CounterTarget>, Interrupt> {
    let mut players = Vec::new();
    let mut objects = BTreeSet::new();
    match sel {
        ObjectSelectorAST::Ref(r) => {
            for referent in resolve_reference(env(host), ctx, r)
                .map_err(interp_err)?
                .items
            {
                match referent {
                    Referent::Player(p) => players.push(p),
                    Referent::Object(o) => {
                        objects.insert(o);
                    }
                }
            }
        }
        ObjectSelectorAST::Filter(_) => {
            objects.extend(
                select_objects(env(host), ctx, sel)
                    .map_err(interp_err)?
                    .items,
            );
        }
    }
    Ok(in_apnap_order(env(host), &players)
        .into_iter()
        .map(CounterTarget::Player)
        .chain(
            objects
                .into_iter()
                .filter(|o| host.zones().object(*o).is_some())
                .map(CounterTarget::Object),
        )
        .collect())
}

/// The first object a selector names in its own order, if it is still in a zone (CR 122.5:
/// "either object is no longer in the correct zone").
fn first_present<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    sel: &ObjectSelectorAST,
) -> Result<Option<ObjectId>, Interrupt> {
    let r = select_objects(env(host), ctx, sel).map_err(interp_err)?;
    Ok(r.items
        .first()
        .copied()
        // CR 122.5, 702.26b. A phased-out target retains its zone
        // record, but cannot be the source or destination of a move.
        .filter(|id| host.zones().object(*id).is_some() && host.object(*id).is_some()))
}

// ---------------------------------------------------------------------------------------------
// PUT_COUNTERS, REMOVE_COUNTERS, MOVE_COUNTERS
// ---------------------------------------------------------------------------------------------

/// PUT_COUNTERS (CR 122.1, CR 122.1b, CR 122.6, CR 608.2h): `count` counters of `kind` on every
/// player and object the selector names now, in one batch (players in APNAP order, then objects
/// ascending). A count of 0 or less puts nothing. The counter-backed effects of the kind are
/// registered for every object that now holds such a counter. +1/+1 and -1/-1 counters are not
/// annihilated here (CR 704.5q is a state-based action).
fn put_counters<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    kind: &str,
    count: &ValueExpressionAST,
    maximum_total: Option<u32>,
) -> Result<(), Interrupt> {
    use fineprint_dsl::expr::{Direction, OrderKey, Ordering};
    let n = value_of(host, ctx, count)?;
    if n <= 0 {
        return Ok(());
    }
    // CR 701.39a. Ordering supplies the minimum, but the controller
    // chooses among creatures tied for that minimum.
    let targets = if let ObjectSelectorAST::Filter(filter) = objects
        && kind == "+1/+1"
        && filter.count.as_deref() == Some(&ValueExpressionAST::Literal(1))
        && filter.ordering
            == Some(Ordering {
                by: OrderKey::Toughness,
                direction: Direction::Asc,
            }) {
        let mut all = filter.clone();
        all.count = None;
        let candidates = select_objects(host, ctx, &ObjectSelectorAST::Filter(all))
            .map_err(interp_err)?
            .items;
        let least = candidates
            .iter()
            .filter_map(|&id| host.object(id)?.toughness)
            .min();
        let tied = candidates
            .into_iter()
            .filter(|&id| host.object(id).and_then(|o| o.toughness) == least)
            .collect();
        choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec: None,
                default_chooser: ctx.controller,
                candidates: tied,
                min: 1,
                max: 1,
                cr: "CR 701.39a",
            },
        )?
        .into_iter()
        .map(CounterTarget::Object)
        .collect()
    } else {
        counter_targets(host, ctx, objects)?
    };
    if targets.is_empty() {
        return Ok(());
    }
    // CR 101.2, 609.3. No amount in excess of the ceiling is
    // proposed. Recheck the same room after all replacements.
    let mut rooms = std::collections::BTreeMap::new();
    let mut events = Vec::with_capacity(targets.len());
    for &target in &targets {
        let mut amount = n;
        if let Some(limit) = maximum_total {
            let room = (i64::from(limit) - held(host, target, kind)).max(0);
            rooms.insert(target, room);
            amount = amount.min(room);
        }
        if amount > 0 {
            events.push(GameEvent::AddCounters {
                target,
                kind: kind.to_owned(),
                amount,
            });
        }
    }
    let ceiling = maximum_total.map(|_| (kind.to_owned(), rooms));
    let prior = std::mem::replace(&mut host.registry_mut().counter_ceiling, ceiling);
    let result = emit_events(host, choices, events);
    host.registry_mut().counter_ceiling = prior;
    result?;
    for t in targets {
        if let CounterTarget::Object(o) = t
            && host.zones().object(o).is_some()
            && held(host, t, kind) > 0
        {
            ensure_counter_rules(host, o, kind)?;
        }
    }
    Ok(())
}

/// CR 601.2d, 608.2b. Illegal targets are already absent from the
/// announced shares. Apply the rest in one batch without redistribution.
pub(crate) fn announced_counters<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    kind: &str,
    shares: Vec<(ChoiceTarget, u64)>,
) -> Result<(), Interrupt> {
    let mut events = Vec::with_capacity(shares.len());
    let mut recipients = Vec::new();
    for (recipient, share) in shares {
        let target = match recipient {
            ChoiceTarget::Object(id) => {
                recipients.push(id);
                CounterTarget::Object(id)
            }
            ChoiceTarget::Player(player) => CounterTarget::Player(player),
        };
        let amount = i64::try_from(share).map_err(|_| failure("counter share out of range"))?;
        events.push(GameEvent::AddCounters {
            target,
            kind: kind.to_owned(),
            amount,
        });
    }
    emit_events(host, choices, events)?;
    for id in recipients {
        if host.zones().object(id).is_some() && held(host, CounterTarget::Object(id), kind) > 0 {
            ensure_counter_rules(host, id, kind)?;
        }
    }
    Ok(())
}

/// CR 608.2d. Untargeted recipients have no division to announce.
fn divide_counters<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    kind: &str,
    count: &ValueExpressionAST,
) -> Result<(), Interrupt> {
    let total = u64::try_from(value_of(host, ctx, count)?).unwrap_or_default();
    let recipients = counter_targets(host, ctx, objects)?
        .into_iter()
        .map(|t| match t {
            CounterTarget::Object(id) => ChoiceTarget::Object(id),
            CounterTarget::Player(p) => ChoiceTarget::Player(p),
        })
        .collect::<Vec<_>>();
    if recipients.is_empty() || total < super::u64_of(recipients.len()) {
        return Ok(());
    }
    let shares =
        super::choose_division(host, choices, ctx, None, ctx.controller, total, &recipients)?;
    announced_counters(host, choices, kind, shares)
}

/// CR 122.8, 608.2h. Copying a departed object's counters does
/// not remove counters. Doubling reads each recipient's own amounts.
/// Freeze all amounts before replacements or any addition can change them.
/// With `or_remove` the controller chooses for each kind, CR 608.2d.
#[allow(clippy::too_many_arguments)]
fn copy_counters<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    from: Option<&ObjectSelectorAST>,
    objects: &ObjectSelectorAST,
    kind: Option<&str>,
    each: Option<i64>,
    or_remove: bool,
) -> Result<(), Interrupt> {
    let shared = if let Some(source) = from {
        let counters = match source {
            ObjectSelectorAST::Ref(reference) => {
                crate::interp::information_counters(env(host), ctx, reference)
                    .map_err(interp_err)?
            }
            ObjectSelectorAST::Filter(_) => {
                let selected = select_objects(env(host), ctx, source)
                    .map_err(interp_err)?
                    .items;
                if let [id] = selected.as_slice() {
                    Some(host.object_counters(*id))
                } else {
                    None
                }
            }
        };
        let Some(counters) = counters else {
            return Ok(());
        };
        Some(counters)
    } else {
        None
    };
    let mut events = Vec::new();
    let mut additions = Vec::new();
    for target in counter_targets(host, ctx, objects)? {
        let own;
        let counts = if let Some(counts) = &shared {
            counts
        } else {
            own = match target {
                CounterTarget::Object(id) => host.object_counters(id),
                CounterTarget::Player(player) => host.player_counters(player),
            };
            &own
        };
        for (name, &amount) in counts {
            if amount <= 0 || kind.is_some_and(|wanted| wanted != name) {
                continue;
            }
            if or_remove {
                let labels = vec![
                    format!("put another {name} counter"),
                    format!("remove {name}"),
                ];
                let response = removal_choice(
                    choices,
                    ctx,
                    ChoiceKind::Mode,
                    ResolvedCandidates::Strings(labels),
                    1,
                    1,
                )?;
                let ChoiceResponse::SelectModes { modes } = response else {
                    return Err(failure("expected a choice for a kind of counter"));
                };
                if modes == [1] {
                    events.push(GameEvent::RemoveCounters {
                        target,
                        kind: name.clone(),
                        amount: each.unwrap_or(amount).min(amount),
                    });
                    continue;
                }
            }
            events.push(GameEvent::AddCounters {
                target,
                kind: name.clone(),
                amount: each.unwrap_or(amount),
            });
            if let CounterTarget::Object(id) = target {
                additions.push((id, name.clone()));
            }
        }
    }
    emit_events(host, choices, events)?;
    for (id, name) in additions {
        if host.zones().object(id).is_some() && held(host, CounterTarget::Object(id), &name) > 0 {
            ensure_counter_rules(host, id, &name)?;
        }
    }
    Ok(())
}

/// A controller chooses the distribution of a removal, never a hidden
/// object. Labels are the distinct counter kinds in deterministic order.
fn removal_choice(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    kind: ChoiceKind,
    candidates: ResolvedCandidates,
    min: u64,
    max: u64,
) -> Result<ChoiceResponse, Interrupt> {
    let resolved = ResolvedChoice {
        chooser: ctx.controller,
        candidates,
        min,
        max,
        reveal_to: Vec::new(),
        division: None,
        default: None,
        reason: ChoiceReason {
            cr: "CR 608.2d".into(),
            source: ctx.source,
        },
    };
    match generate_request(
        choices.next_request_id(),
        &effective_spec(None, kind),
        resolved,
    )? {
        Generated::Ask(req) => choices.ask(req),
        Generated::Random => Err(failure("unexpected random counter removal")),
    }
}

fn removal_number(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    min: i64,
    max: i64,
) -> Result<i64, Interrupt> {
    if min == max {
        return Ok(min);
    }
    let range = || failure("invalid counter removal range");
    match removal_choice(
        choices,
        ctx,
        ChoiceKind::Number,
        ResolvedCandidates::None,
        u64::try_from(min).map_err(|_| range())?,
        u64::try_from(max).map_err(|_| range())?,
    )? {
        ChoiceResponse::SubmitChoiceValue {
            value: crate::choice::ChoiceValue::Number(n),
        } if (min..=max).contains(&n) => Ok(n),
        _ => Err(range()),
    }
}

/// REQ-DSL-010. CR 122.1, 608.2d, 608.2h, 609.3. Snapshot holdings
/// before changing anything. Each chosen kind is consumed at most once,
/// even for very large quantities. All removals form one event batch.
fn remove_selected<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    kind: Option<&str>,
    count: Option<&ValueExpressionAST>,
    up_to: bool,
) -> Result<(), Interrupt> {
    let n = count
        .map(|v| value_of(host, ctx, v))
        .transpose()?
        .map(|n| n.max(0));
    let mut events = Vec::new();
    for target in counter_targets(host, ctx, objects)? {
        let mut held = match target {
            CounterTarget::Object(o) => host.object_counters(o),
            CounterTarget::Player(p) => host.player_counters(p),
        };
        held.retain(|key, n| *n > 0 && kind.is_none_or(|want| want == key));
        let total = held.values().copied().fold(0i64, i64::saturating_add);
        let mut remaining = n.unwrap_or(total).min(total);
        if up_to {
            remaining = removal_number(choices, ctx, 0, remaining)?;
        }
        if !up_to && n.is_none() || remaining == total && total != i64::MAX {
            events.extend(
                held.into_iter()
                    .map(|(kind, amount)| GameEvent::RemoveCounters {
                        target,
                        kind,
                        amount,
                    }),
            );
            continue;
        }
        while remaining > 0 {
            let kind = if held.len() == 1 {
                held.first_key_value()
                    .ok_or_else(|| failure("no counter kind"))?
                    .0
                    .clone()
            } else {
                let labels: Vec<_> = held.keys().cloned().collect();
                let response = removal_choice(
                    choices,
                    ctx,
                    ChoiceKind::Mode,
                    ResolvedCandidates::Strings(labels.clone()),
                    1,
                    1,
                )?;
                let ChoiceResponse::SelectModes { modes } = response else {
                    return Err(failure("expected a counter kind"));
                };
                let [slot] = modes.as_slice() else {
                    return Err(failure("expected one counter kind"));
                };
                labels
                    .get(*slot as usize)
                    .ok_or_else(|| failure("unknown counter kind"))?
                    .clone()
            };
            let available = held
                .remove(&kind)
                .ok_or_else(|| failure("missing counters"))?;
            let others = held.values().copied().fold(0i64, i64::saturating_add);
            let amount = removal_number(
                choices,
                ctx,
                (remaining - others).max(1),
                remaining.min(available),
            )?;
            events.push(GameEvent::RemoveCounters {
                target,
                kind,
                amount,
            });
            remaining -= amount;
        }
    }
    emit_events(host, choices, events)?;
    Ok(())
}

/// REMOVE_COUNTERS (CR 122.1, CR 608.2h): up to `count` counters of `kind` from every player
/// and object the selector names now that holds at least one, in one batch (players in APNAP
/// order, then objects ascending); the event layer removes no more than is held.
fn remove_counters<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    kind: &str,
    count: &ValueExpressionAST,
) -> Result<(), Interrupt> {
    let targets = counter_targets(host, ctx, objects)?;
    let n = value_of(host, ctx, count)?;
    if n <= 0 {
        return Ok(());
    }
    let events = targets
        .into_iter()
        .filter(|t| held(host, *t, kind) > 0)
        .map(|t| GameEvent::RemoveCounters {
            target: t,
            kind: kind.to_owned(),
            amount: n,
        })
        .collect();
    emit_events(host, choices, events)?;
    Ok(())
}

/// MOVE_COUNTERS (CR 122.5): removes `min(count, held)` counters of `kind` from the first
/// object `from` names and puts as many as were actually removed on the first object `to`
/// names. Nothing happens when either object is missing or gone, when they are the same object
/// or when `from` has no counter of the kind. The removal is its own batch; if it removed
/// nothing (it was replaced), nothing is put.
#[allow(clippy::too_many_arguments)]
fn move_counters<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    from: &ObjectSelectorAST,
    to: &ObjectSelectorAST,
    kind: &str,
    count: &ValueExpressionAST,
) -> Result<(), Interrupt> {
    let (Some(src), Some(dst)) = (
        first_present(host, ctx, from)?,
        first_present(host, ctx, to)?,
    ) else {
        return Ok(());
    };
    // CR 122.5: the first and second objects are the same object.
    if src == dst || !host.can_put_counter(dst, kind) {
        return Ok(());
    }
    let have = held(host, CounterTarget::Object(src), kind);
    let n = value_of(host, ctx, count)?.min(have);
    // CR 122.5: the first object doesn't have the appropriate kind of counter on it.
    if n <= 0 {
        return Ok(());
    }
    let Some(report) = emit_events(
        host,
        choices,
        vec![GameEvent::RemoveCounters {
            target: CounterTarget::Object(src),
            kind: kind.to_owned(),
            amount: n,
        }],
    )?
    else {
        return Ok(());
    };
    let mut removed: i64 = 0;
    for batch in &report.executed {
        for ev in &batch.events {
            if let (
                GameEvent::RemoveCounters {
                    target: CounterTarget::Object(o),
                    kind: k,
                    ..
                },
                Outcome::CountersRemoved { removed: r },
            ) = (ev.instance.event(), ev.outcome)
                && *o == src
                && k == kind
            {
                removed = removed.saturating_add(r);
            }
        }
    }
    // CR 122.5: if the removal isn't possible, no counter is put onto anything.
    if removed <= 0 || host.zones().object(dst).is_none() {
        return Ok(());
    }
    emit_events(
        host,
        choices,
        vec![GameEvent::AddCounters {
            target: CounterTarget::Object(dst),
            kind: kind.to_owned(),
            amount: removed,
        }],
    )?;
    ensure_counter_rules(host, dst, kind)?;
    Ok(())
}

/// CR 122.5, 608.2d. Moves counters of several kinds from one permanent to another in one action:
/// one of each kind that the second lacks, or one or more that the controller chooses. Says how many
/// were moved.
pub(crate) fn move_kinds<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    (from, to): (ObjectId, ObjectId),
    lacking: bool,
) -> Result<i64, Interrupt> {
    let here = |host: &H, id| host.zones().object(id).is_some();
    if from == to || !here(host, from) || !here(host, to) {
        return Ok(0);
    }
    let mut held = host.object_counters(from);
    let there = host.object_counters(to);
    held.retain(|kind, n| *n > 0 && host.can_put_counter(to, kind));
    if lacking {
        held.retain(|kind, _| there.get(kind).copied().unwrap_or(0) <= 0);
        held.values_mut().for_each(|n| *n = 1);
    } else {
        let last = held.keys().next_back().cloned();
        let mut any = false;
        for (kind, n) in &mut held {
            // At least one counter moves.
            let least = i64::from(!any && last.as_ref() == Some(kind));
            *n = removal_number(choices, ctx, least, *n)?;
            any |= *n > 0;
        }
        held.retain(|_, n| *n > 0);
    }
    let removals = held
        .into_iter()
        .map(|(kind, amount)| GameEvent::RemoveCounters {
            target: CounterTarget::Object(from),
            kind,
            amount,
        })
        .collect();
    let Some(report) = emit_events(host, choices, removals)? else {
        return Ok(0);
    };
    let mut removed: BTreeMap<String, i64> = BTreeMap::new();
    for event in report.executed.iter().flat_map(|b| &b.events) {
        if let (
            GameEvent::RemoveCounters {
                target: CounterTarget::Object(id),
                kind,
                ..
            },
            Outcome::CountersRemoved { removed: n },
        ) = (event.instance.event(), event.outcome)
            && *id == from
        {
            let sum = removed.entry(kind.clone()).or_default();
            *sum = sum.saturating_add(n);
        }
    }
    if !here(host, to) {
        return Ok(0);
    }
    let additions = removed
        .iter()
        .map(|(kind, &amount)| GameEvent::AddCounters {
            target: CounterTarget::Object(to),
            kind: kind.clone(),
            amount,
        })
        .collect();
    emit_events(host, choices, additions)?;
    for kind in removed.keys() {
        if here(host, to) && held_now(host, to, kind) {
            ensure_counter_rules(host, to, kind)?;
        }
    }
    Ok(removed.values().copied().fold(0, i64::saturating_add))
}

fn held_now<H: TokenHost>(host: &H, id: ObjectId, kind: &str) -> bool {
    held(host, CounterTarget::Object(id), kind) > 0
}

// ---------------------------------------------------------------------------------------------
// PROLIFERATE
// ---------------------------------------------------------------------------------------------

/// Asks `chooser` a `YES_NO` question (CR 608.2d); a `random` spec answers with the host's
/// PRNG (R3).
fn ask_yes_no<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    spec: Option<&ChoiceSpec>,
    chooser: PlayerId,
    cr: &str,
) -> Result<bool, Interrupt> {
    let effective = effective_spec(spec, ChoiceKind::YesNo);
    let resolved = ResolvedChoice {
        chooser,
        candidates: ResolvedCandidates::None,
        min: 1,
        max: 1,
        reveal_to: reveal_to_of(host, ctx, spec)?,
        division: None,
        default: None,
        reason: ChoiceReason {
            cr: cr.to_owned(),
            source: ctx.source,
        },
    };
    match generate_request(choices.next_request_id(), &effective, resolved)? {
        Generated::Random => Ok(host.random_below(2) == 1),
        Generated::Ask(request) => match choices.ask(request)? {
            ChoiceResponse::Yes => Ok(true),
            ChoiceResponse::No => Ok(false),
            _ => Err(failure("expected a yes or no answer")),
        },
    }
}

/// PROLIFERATE (CR 701.34a, CR 608.2h, CR 608.2d): the chooser chooses any number of the
/// permanents and players that have a counter (one `OBJECTS` choice for the permanents, then
/// one `YES_NO` question per player in APNAP order); each chosen one gets one more counter of
/// each kind it already has, all in one batch (players in APNAP order, then objects ascending;
/// kinds ascending). The counters are read once, before any question; choosing none is legal.
fn proliferate<H: TokenHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    spec: Option<&ChoiceSpec>,
) -> Result<(), Interrupt> {
    // CR 608.2h: the counters are read once, when the effect is applied.
    let mut object_held: BTreeMap<ObjectId, BTreeMap<String, i64>> = BTreeMap::new();
    for id in host.zones().contents(ZoneId::Battlefield) {
        // CR 702.26b: a phased-out permanent keeps its zone record but has no view.
        if host.object(id).is_none() {
            continue;
        }
        let counters: BTreeMap<String, i64> = host
            .object_counters(id)
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .collect();
        if !counters.is_empty() {
            object_held.insert(id, counters);
        }
    }
    let mut player_held: Vec<(PlayerId, BTreeMap<String, i64>)> = Vec::new();
    for p in apnap(env(host)) {
        let counters: BTreeMap<String, i64> = host
            .player_counters(p)
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .collect();
        if !counters.is_empty() {
            player_held.push((p, counters));
        }
    }
    // CR 701.34a: choose any number of permanents and/or players that have a counter.
    let candidates: Vec<ObjectId> = object_held.keys().copied().collect();
    let max = candidates.len();
    let chosen_objects = choose_objects(
        host,
        choices,
        ctx,
        ObjectChoice {
            spec,
            default_chooser: ctx.controller,
            candidates,
            min: 0,
            max,
            cr: "CR 701.34a",
        },
    )?;
    let mut chosen_players = Vec::new();
    if !player_held.is_empty() {
        let chooser = chooser_of(host, ctx, spec, ctx.controller)?;
        for (p, counters) in &player_held {
            if ask_yes_no(host, choices, ctx, spec, chooser, "CR 701.34a")? {
                chosen_players.push((*p, counters.clone()));
            }
        }
    }
    let mut events = Vec::new();
    for (p, counters) in &chosen_players {
        for kind in counters.keys() {
            events.push(GameEvent::AddCounters {
                target: CounterTarget::Player(*p),
                kind: kind.clone(),
                amount: 1,
            });
        }
    }
    let mut chosen_kinds = Vec::new();
    for o in &chosen_objects {
        let Some(counters) = object_held.get(o) else {
            continue;
        };
        // CR 101.3: an object that left meanwhile is ignored.
        if host.zones().object(*o).is_none() {
            continue;
        }
        for kind in counters.keys() {
            events.push(GameEvent::AddCounters {
                target: CounterTarget::Object(*o),
                kind: kind.clone(),
                amount: 1,
            });
            chosen_kinds.push((*o, kind.clone()));
        }
    }
    emit_events(host, choices, events)?;
    for (o, kind) in chosen_kinds {
        ensure_counter_rules(host, o, &kind)?;
    }
    Ok(())
}
