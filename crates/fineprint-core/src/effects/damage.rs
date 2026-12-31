// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The damage, life and removal family of effect instructions (REQ-DSL-010, SRS §14.4.5):
//! DEAL_DAMAGE, FIGHT, BITE, GAIN_LIFE, LOSE_LIFE, SET_LIFE, PREVENT, DESTROY, SACRIFICE,
//! REGENERATE and COUNTER_SPELL.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_dsl::ability::{CostAST, EventSubject};
use fineprint_dsl::choice::ChoiceSpec;
use fineprint_dsl::effect::{CounterAbilities, DurationAST, Instruction};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST,
};

use super::{
    EffectHost, ObjectChoice, Prohibited, broken, choose_division, choose_objects, chooser_of, env,
    in_apnap_order, interp_err, objects_of, players_of, value_of, wrong_family,
};
use crate::choice::definition_errors;
use crate::choice::{ChoiceContext, ChoiceTarget, Interrupt};
use crate::events::{
    AppliedEffects, DamageTarget, EventBatch, EventInstance, GameEvent, ZoneChangeCause,
};
use crate::interp::{
    EvalContext, ObjectView, PlayerStat, Referent, resolve_players, resolve_reference,
    select_objects,
};
use crate::replacement::{
    Action, BusEventKind, BusReport, EventMatcher, ReplacementEffect, Shield,
};
use crate::zones::{MoveRequest, ZoneId, ZoneKind};

/// The description that marks a regeneration shield in the registry (CR 701.19a). DESTROY
/// recognises a shield by this description, its `ZoneChange` / `Destroy` matcher and its
/// affected object (docs/DECISIONS.md, "#59 FP-057 - Regeneration shields and noRegeneration").
pub const REGENERATION_SHIELD: &str = "regeneration shield";

/// Runs one instruction of the damage, life and removal family (REQ-DSL-010, REQ-DSL-011,
/// REQ-EVENT-001).
///
/// Every change goes through [`EffectHost::emit`] (the replacement and prevention bus); choices
/// follow the instruction's `ChoiceSpec` (CR 608.2d); impossible parts are ignored (CR 101.3,
/// CR 609.3); information is read once (CR 608.2h). See the module documentation of
/// [`crate::effects`] and docs/DECISIONS.md, "#59 FP-057", for the per-instruction semantics.
///
/// # Errors
/// [`Interrupt::Pending`] when a player must decide; [`Interrupt::Error`] with
/// `ChoiceError::Procedure("wrong instruction family: ...")` for an instruction that is not in
/// this family, `ChoiceError::Procedure("unsupported by effects: <what>")` for a part not
/// supported yet, or any host, interpreter or bus failure.
pub fn execute_damage_instruction<H: EffectHost>(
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
        Instruction::DealDamageGroup { body } => damage_group(host, choices, ctx, body),
        Instruction::DealDamage {
            source,
            recipients,
            amount,
            unpreventable,
            divided,
            excess_to,
            choice,
        } => deal_damage(
            host,
            choices,
            ctx,
            source,
            recipients,
            amount,
            *unpreventable == Some(true),
            *divided == Some(true),
            excess_to.as_ref(),
            choice.as_ref(),
        ),
        Instruction::Fight { first, second } => fight(host, choices, ctx, first, second),
        Instruction::Bite { source, target } => bite(host, choices, ctx, source, target),
        Instruction::GainLife { player, amount } => {
            change_life(host, choices, ctx, player, amount, 1)
        }
        Instruction::LoseLife { player, amount } => {
            change_life(host, choices, ctx, player, amount, -1)
        }
        Instruction::SetLife { player, amount } => set_life(host, choices, ctx, player, amount),
        Instruction::RedirectDamage {
            from,
            to,
            duration,
            amount,
            live_group,
            optional,
        } => {
            if *live_group {
                let how = (amount.is_some(), *optional);
                return redirect_group(host, ctx, from, to, duration, how);
            }
            if *optional {
                return Err(broken("an optional redirection needs liveGroup"));
            }
            redirect_damage(host, ctx, from, to, duration, amount.as_ref())
        }
        Instruction::ExchangeLife { first, second } => {
            exchange_life(host, choices, ctx, first, second)
        }
        Instruction::Prevent { .. } => prevent(host, choices, ctx, instruction),
        Instruction::Destroy {
            objects,
            no_regeneration,
        } => destroy(host, choices, ctx, objects, *no_regeneration == Some(true)),
        Instruction::Sacrifice {
            player,
            selector,
            count,
            choice,
        } => sacrifice(host, choices, ctx, player, selector, count, choice.as_ref()),
        Instruction::Regenerate { objects, then } => {
            regenerate(host, ctx, objects, then.as_deref())
        }
        Instruction::CounterSpell { .. } => counter_spell(host, choices, ctx, instruction),
        other => Err(wrong_family("damage, life and removal", other.name())),
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// Current information about `id`, or its last known information once it left its zone
/// (CR 608.2h, CR 113.7a).
fn view_of<H: EffectHost>(host: &H, id: ObjectId) -> Option<ObjectView> {
    host.object(id).or_else(|| host.lki(id))
}

/// Whether `id` is on the battlefield now.
fn on_battlefield<H: EffectHost>(host: &H, id: ObjectId) -> bool {
    host.zones().object(id).map(|r| r.zone) == Some(ZoneId::Battlefield)
}

/// Whether the object's current information has the card type `t`.
fn has_type(view: &ObjectView, t: &str) -> bool {
    view.characteristics.card_types.contains(t)
}

/// Whether damage can be dealt to `id` now (CR 120.1a): a creature, luminary or battle on
/// the battlefield.
fn damageable<H: EffectHost>(host: &H, id: ObjectId) -> bool {
    on_battlefield(host, id)
        && host.object(id).is_some_and(|v| {
            has_type(&v, "Creature") || has_type(&v, "Luminary") || has_type(&v, "Battle")
        })
}

/// Whether `id` is a creature on the battlefield now (CR 701.14b).
fn creature_on_battlefield<H: EffectHost>(host: &H, id: ObjectId) -> bool {
    on_battlefield(host, id) && host.object(id).is_some_and(|v| has_type(&v, "Creature"))
}

/// The players and the objects (present in a zone) a subject names: players in APNAP order
/// (CR 101.4), objects ascending and distinct. A reference may name players and objects alike.
pub(crate) fn subject_parts<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    subject: &EventSubject,
) -> Result<(Vec<PlayerId>, Vec<ObjectId>), Interrupt> {
    let mut players = Vec::new();
    let mut objects = BTreeSet::new();
    match subject {
        EventSubject::Players(group) => {
            let r = resolve_players(env(host), ctx, &PlayerSelectorAST::Players(*group))
                .map_err(interp_err)?;
            players = r.items;
        }
        EventSubject::Object(ObjectSelectorAST::Ref(r)) => {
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
        EventSubject::Object(sel @ ObjectSelectorAST::Filter(f)) => {
            // A zone-free union naming players and permanents has two subject
            // domains. A negative object predicate alone must not add players.
            if f.zones.is_none()
                && f.count.is_none()
                && let Some(predicate) = &f.predicate
                && includes_players(predicate)
            {
                for player in env(host).players() {
                    if crate::interp::eval_predicate_player(env(host), ctx, predicate, player)
                        .map_err(interp_err)?
                    {
                        players.push(player);
                    }
                }
            }
            objects.extend(
                select_objects(env(host), ctx, sel)
                    .map_err(interp_err)?
                    .items,
            );
        }
    }
    let players = in_apnap_order(env(host), &players);
    let objects = objects
        .into_iter()
        .filter(|o| host.zones().object(*o).is_some())
        .collect();
    Ok((players, objects))
}

fn includes_players(predicate: &PredicateAST) -> bool {
    match predicate {
        PredicateAST::IsPlayer => true,
        PredicateAST::And(parts) | PredicateAST::Or(parts) => parts.iter().any(includes_players),
        _ => false,
    }
}

/// The legal damage recipients a subject names (CR 120.1a; others are ignored, CR 101.3):
/// players in APNAP order, then creatures, luminaries and battles ascending.
fn damage_recipients<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    subject: &EventSubject,
) -> Result<Vec<DamageTarget>, Interrupt> {
    let (players, objects) = subject_parts(host, ctx, subject)?;
    Ok(players
        .into_iter()
        .map(DamageTarget::Player)
        .chain(
            objects
                .into_iter()
                .filter(|o| damageable(host, *o))
                .map(DamageTarget::Object),
        )
        .collect())
}

/// The first object a selector names, with its current or last known information
/// (CR 608.2h, CR 113.7a).
fn first_view<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    sel: &ObjectSelectorAST,
) -> Result<Option<ObjectView>, Interrupt> {
    let r = select_objects(env(host), ctx, sel).map_err(interp_err)?;
    Ok(r.items.first().and_then(|id| view_of(host, *id)))
}

/// A non-combat damage event from `source` (CR 120.2b).
fn damage_event(
    source: &ObjectView,
    controller: PlayerId,
    target: DamageTarget,
    amount: i64,
) -> GameEvent {
    GameEvent::Damage {
        source: Some(source.id),
        source_controller: Some(controller),
        target,
        amount,
        combat: false,
    }
}

/// Emits `events` as one batch of simultaneous events (CR 608.2f); nothing for none.
fn emit_events<H: EffectHost>(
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

/// A host or registry failure as an interrupt.
fn host_err(e: crate::choice::ChoiceError) -> Interrupt {
    Interrupt::Error(e)
}

// ---------------------------------------------------------------------------------------------
// DEAL_DAMAGE, FIGHT, BITE
// ---------------------------------------------------------------------------------------------

/// CR 601.2d, 608.2b: retain each announced share even if another
/// recipient has become illegal. No new division is made on resolution.
pub(crate) fn announced_damage<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    source: &ObjectSelectorAST,
    shares: impl Iterator<Item = (ChoiceTarget, u64)>,
) -> Result<(), Interrupt> {
    let Some(src) = first_view(host, ctx, source)? else {
        return Ok(());
    };
    let events = shares
        .filter_map(|(t, n)| {
            let target = match t {
                ChoiceTarget::Object(id) if damageable(host, id) => DamageTarget::Object(id),
                ChoiceTarget::Object(_) => return None,
                ChoiceTarget::Player(p) => DamageTarget::Player(p),
            };
            Some(damage_event(
                &src,
                src.controller.unwrap_or(ctx.controller),
                target,
                i64::try_from(n).unwrap_or(i64::MAX),
            ))
        })
        .collect();
    emit_events(host, choices, events)?;
    Ok(())
}

fn damage_referent(target: DamageTarget) -> Referent {
    match target {
        DamageTarget::Player(p) => Referent::Player(p),
        DamageTarget::Object(o) => Referent::Object(o),
    }
}

/// DEAL_DAMAGE (CR 120.1a, CR 120.2b, CR 120.4b, CR 120.8, CR 608.2f, CR 608.2h, CR 601.2d):
/// the first selected source (its last known information once it left, CR 113.7a) deals
/// `amount` to each legal recipient in one batch, or `amount` divided among them (each at least
/// 1) when `divided`.
#[allow(clippy::too_many_arguments)]
fn deal_damage<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    source: &ObjectSelectorAST,
    recipients: &EventSubject,
    amount: &ValueExpressionAST,
    unpreventable: bool,
    divided: bool,
    excess_to: Option<&EventSubject>,
    spec: Option<&ChoiceSpec>,
) -> Result<(), Interrupt> {
    // CR 120.2b, 608.2f. "Each creature you control deals 1 damage": all of them at once.
    if let ObjectSelectorAST::Filter(filter) = source
        && filter.count.is_none()
        && !divided
        && excess_to.is_none()
    {
        let mut events = Vec::new();
        for id in objects_of(host, ctx, source)? {
            let Some(src) = view_of(host, id) else {
                continue;
            };
            let controller = src.controller.unwrap_or(ctx.controller);
            let targets = damage_recipients(host, ctx, recipients)?;
            let shares = super::recipient_values(host, ctx, amount, targets, damage_referent)?;
            events.extend(
                (shares.into_iter().filter(|(_, n)| *n > 0))
                    .map(|(target, n)| damage_event(&src, controller, target, n)),
            );
        }
        if unpreventable && !events.is_empty() {
            host.emit_unpreventable(choices, EventBatch::from_events(events))?;
        } else {
            emit_events(host, choices, events)?;
        }
        return Ok(());
    }
    // CR 120.2b: the effect names the object that deals the damage; without one there is none.
    let Some(src) = first_view(host, ctx, source)? else {
        return Ok(());
    };
    let controller = src.controller.unwrap_or(ctx.controller);
    let mut targets = damage_recipients(host, ctx, recipients)?;
    let events: Vec<GameEvent> = if divided {
        let amount = value_of(host, ctx, amount)?;
        if amount <= 0 || targets.is_empty() {
            return Ok(());
        }
        let total = u64::try_from(amount).unwrap_or(0);
        // CR 601.2d: each recipient receives at least 1, so at most `amount` recipients.
        targets.truncate(usize::try_from(total).unwrap_or(usize::MAX));
        let chooser = chooser_of(host, ctx, spec, ctx.controller)?;
        let as_choice: Vec<ChoiceTarget> = targets
            .iter()
            .map(|t| match t {
                DamageTarget::Player(p) => ChoiceTarget::Player(*p),
                DamageTarget::Object(o) => ChoiceTarget::Object(*o),
            })
            .collect();
        let division = choose_division(host, choices, ctx, spec, chooser, total, &as_choice)?;
        division
            .into_iter()
            .map(|(t, a)| {
                let target = match t {
                    ChoiceTarget::Player(p) => DamageTarget::Player(p),
                    ChoiceTarget::Object(o) => DamageTarget::Object(o),
                };
                damage_event(
                    &src,
                    controller,
                    target,
                    i64::try_from(a).unwrap_or(i64::MAX),
                )
            })
            .collect()
    } else {
        let mut shares: Vec<_> =
            super::recipient_values(host, ctx, amount, targets, damage_referent)?
                .into_iter()
                .filter(|(_, n)| *n > 0)
                .collect();
        if let Some(to) = excess_to
            && let Some(other) = damage_recipients(host, ctx, to)?.first().copied()
        {
            move_excess(host, src.id, &mut shares, other)?;
        }
        shares
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(t, n)| damage_event(&src, controller, t, n))
            .collect()
    };
    if unpreventable && !events.is_empty() {
        host.emit_unpreventable(choices, EventBatch::from_events(events))?;
    } else {
        emit_events(host, choices, events)?;
    }
    Ok(())
}

/// The excess of each share of a permanent is dealt to `other` instead, in the same batch
/// (CR 120.6, 702.2c), before any replacement effect applies.
fn move_excess<H: EffectHost>(
    host: &mut H,
    source: ObjectId,
    shares: &mut Vec<(DamageTarget, i64)>,
    other: DamageTarget,
) -> Result<(), Interrupt> {
    let mut moved = 0_i64;
    for (target, n) in shares.iter_mut() {
        if let DamageTarget::Object(id) = *target
            && *target != other
        {
            let excess = host
                .excess_of(source, id, *n)
                .ok_or_else(|| super::unsupported("excessTo"))?;
            *n = n.saturating_sub(excess);
            moved = moved.saturating_add(excess);
        }
    }
    host.record_excess_moved(moved);
    if moved > 0 {
        match shares.iter_mut().find(|(target, _)| *target == other) {
            Some((_, n)) => *n = n.saturating_add(moved),
            None => shares.push((other, moved)),
        }
    }
    Ok(())
}

/// CR 120.2b, 608.2h, 700.1. Determine every part before applying
/// replacements or changing the state. Keep the order of first appearance
/// while combining simultaneous damage from the same source to one target.
fn damage_group<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    body: &[Instruction],
) -> Result<(), Interrupt> {
    let unpreventable = matches!(
        body.first(),
        Some(Instruction::DealDamage {
            unpreventable: Some(true),
            ..
        })
    );
    if body.len() < 2 {
        return Err(super::unsupported("incomplete grouped damage"));
    }
    let mut events: Vec<GameEvent> = Vec::new();
    let mut indices = std::collections::BTreeMap::new();
    for part in body {
        let Instruction::DealDamage {
            source,
            recipients,
            amount,
            divided: None | Some(false),
            excess_to: None,
            choice: None,
            unpreventable: forced,
        } = part
        else {
            return Err(super::unsupported("invalid grouped assignment"));
        };
        if (*forced == Some(true)) != unpreventable {
            return Err(super::unsupported("mixed grouped prevention"));
        }
        let Some(src) = first_view(host, ctx, source)? else {
            continue;
        };
        let controller = src.controller.unwrap_or(ctx.controller);
        let targets = damage_recipients(host, ctx, recipients)?;
        for (target, damage) in
            super::recipient_values(host, ctx, amount, targets, damage_referent)?
        {
            if damage <= 0 {
                continue;
            }
            let index = indices.entry((src.id, target)).or_insert_with(|| {
                events.push(damage_event(&src, controller, target, 0));
                events.len() - 1
            });
            if let GameEvent::Damage { amount, .. } = &mut events[*index] {
                *amount = amount.saturating_add(damage);
            }
        }
    }
    if unpreventable && !events.is_empty() {
        host.emit_unpreventable(choices, EventBatch::from_events(events))?;
    } else {
        emit_events(host, choices, events)?;
    }
    Ok(())
}

/// FIGHT (CR 701.14a, CR 701.14b, CR 701.14c, CR 701.14d): two creatures on the battlefield
/// each deal damage equal to their power to the other, in one batch (non-combat); a creature
/// fighting itself deals twice its power to itself; if either is gone or not a creature,
/// neither deals damage.
fn fight<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    first: &ObjectSelectorAST,
    second: &ObjectSelectorAST,
) -> Result<(), Interrupt> {
    let a = select_objects(env(host), ctx, first)
        .map_err(interp_err)?
        .items
        .first()
        .copied();
    let b = select_objects(env(host), ctx, second)
        .map_err(interp_err)?
        .items
        .first()
        .copied();
    let (Some(a), Some(b)) = (a, b) else {
        return Ok(());
    };
    // CR 701.14b: neither fights unless both are creatures on the battlefield.
    if !creature_on_battlefield(host, a) || !creature_on_battlefield(host, b) {
        return Ok(());
    }
    let (Some(va), Some(vb)) = (host.object(a), host.object(b)) else {
        return Ok(());
    };
    let power = |v: &ObjectView| v.power.unwrap_or(0);
    let controller = |v: &ObjectView| v.controller.unwrap_or(ctx.controller);
    let mut events = Vec::new();
    if a == b {
        // CR 701.14c: twice its power to itself.
        let amount = power(&va).saturating_mul(2);
        if amount > 0 {
            events.push(damage_event(
                &va,
                controller(&va),
                DamageTarget::Object(a),
                amount,
            ));
        }
    } else {
        // CR 701.14d: not combat damage; CR 120.8: 0 power deals no damage.
        if power(&va) > 0 {
            events.push(damage_event(
                &va,
                controller(&va),
                DamageTarget::Object(b),
                power(&va),
            ));
        }
        if power(&vb) > 0 {
            events.push(damage_event(
                &vb,
                controller(&vb),
                DamageTarget::Object(a),
                power(&vb),
            ));
        }
    }
    emit_events(host, choices, events)?;
    let mut fighters = vec![(controller(&va), Some(a))];
    if a != b {
        fighters.push((controller(&vb), Some(b)));
    }
    host.note_deeds(fineprint_dsl::ability::EventKind::Fought, &fighters)
}

/// BITE (the CR has no rule for it; modelled as one-sided damage, CR 120.2b, CR 608.2h,
/// CR 120.8): the source deals damage equal to its power (current, else last known) to the
/// target, if the target is a legal damage recipient. Several sources deal their damage at once.
fn bite<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    source: &ObjectSelectorAST,
    target: &ObjectSelectorAST,
) -> Result<(), Interrupt> {
    let sources: Vec<ObjectView> = select_objects(env(host), ctx, source)
        .map_err(interp_err)?
        .items
        .into_iter()
        .filter_map(|id| view_of(host, id))
        .collect();
    let recipients = damage_recipients(host, ctx, &EventSubject::Object(target.clone()))?;
    let Some(t) = recipients.first().copied() else {
        return Ok(());
    };
    let events: Vec<_> = sources
        .iter()
        .filter_map(|src| {
            let power = src.power.filter(|n| *n > 0)?;
            let controller = src.controller.unwrap_or(ctx.controller);
            Some(damage_event(src, controller, t, power))
        })
        .collect();
    if !events.is_empty() {
        emit_events(host, choices, events)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// GAIN_LIFE, LOSE_LIFE, SET_LIFE
// ---------------------------------------------------------------------------------------------

/// Whether a life change of `delta` is forbidden for `p` (CR 119.7, CR 119.8, CR 101.2).
fn life_change_forbidden<H: EffectHost>(host: &H, p: PlayerId, delta: i64) -> bool {
    (delta > 0 && host.prohibited(&Prohibited::GainLife(p)))
        || (delta < 0 && host.prohibited(&Prohibited::LoseLife(p)))
}

/// GAIN_LIFE / LOSE_LIFE (CR 119.3, CR 119.9, CR 119.10, CR 119.7, CR 119.8): one batch of life
/// changes in APNAP order; 0 or less changes nothing; a "can't" player is skipped.
fn change_life<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: &PlayerSelectorAST,
    amount: &ValueExpressionAST,
    sign: i64,
) -> Result<(), Interrupt> {
    let amounts = super::player_values(host, ctx, player, amount)?;
    if sign < 0 {
        host.record_life_lost(0);
    }
    // CR 119.9, 119.10: zero changes no life and creates no event.
    let events = amounts
        .into_iter()
        .filter_map(|(player, n)| {
            let delta = n.saturating_mul(sign);
            (n > 0 && !life_change_forbidden(host, player, delta))
                .then_some(GameEvent::LifeChange { player, delta })
        })
        .collect();
    let report = emit_events(host, choices, events)?;
    if sign < 0 {
        // CR 702.101a: "life lost this way" is what was lost after replacements.
        let lost = report
            .iter()
            .flat_map(|r| &r.executed)
            .flat_map(|b| &b.events)
            .filter_map(|e| match e.instance.event() {
                GameEvent::LifeChange { delta, .. } if *delta < 0 => Some(delta.saturating_neg()),
                _ => None,
            })
            .fold(0, i64::saturating_add);
        host.record_life_lost(lost);
    }
    Ok(())
}

/// CR 701.12a,c. Test both directions before creating either event.
/// Replacements then apply normally to the simultaneous gain and loss.
fn exchange_life<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    first: &PlayerSelectorAST,
    second: &PlayerSelectorAST,
) -> Result<(), Interrupt> {
    use fineprint_dsl::expr::ReferenceAST;
    let a = players_of(host, ctx, first)?;
    let b = players_of(host, ctx, second)?;
    let participants = match (a.as_slice(), b.as_slice()) {
        ([x], [y]) => in_apnap_order(env(host), &[*x, *y]),
        ([_, _], _)
            if first == second
                && matches!(first, PlayerSelectorAST::Ref(ReferenceAST::Target { .. })) =>
        {
            a
        }
        _ => return Ok(()),
    };
    let [x, y] = participants.as_slice() else {
        return Ok(());
    };
    let (Some(a), Some(b)) = (
        host.player_stat(*x, &PlayerStat::Life),
        host.player_stat(*y, &PlayerStat::Life),
    ) else {
        return Ok(());
    };
    let (Some(dx), Some(dy)) = (b.checked_sub(a), a.checked_sub(b)) else {
        return Ok(());
    };
    if dx == 0 || life_change_forbidden(host, *x, dx) || life_change_forbidden(host, *y, dy) {
        return Ok(());
    }
    emit_events(
        host,
        choices,
        vec![
            GameEvent::LifeChange {
                player: *x,
                delta: dx,
            },
            GameEvent::LifeChange {
                player: *y,
                delta: dy,
            },
        ],
    )?;
    Ok(())
}

/// SET_LIFE (CR 119.5, CR 119.7, CR 119.8): each player gains or loses the difference to the
/// new total; no difference is no event; a forbidden direction emits nothing for that player.
fn set_life<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: &PlayerSelectorAST,
    amount: &ValueExpressionAST,
) -> Result<(), Interrupt> {
    let mut events = Vec::new();
    for (p, total) in super::player_values(host, ctx, player, amount)? {
        let Some(life) = host.player_stat(p, &PlayerStat::Life) else {
            continue;
        };
        let delta = total.saturating_sub(life);
        if delta == 0 || life_change_forbidden(host, p, delta) {
            continue;
        }
        events.push(GameEvent::LifeChange { player: p, delta });
    }
    emit_events(host, choices, events)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// PREVENT
// ---------------------------------------------------------------------------------------------

/// CR 614.9. Lock in identities now. The replacement bus rechecks
/// whether each object or player can still be dealt damage on application.
fn redirect_damage<H: EffectHost>(
    host: &mut H,
    ctx: &EvalContext,
    from: &EventSubject,
    to: &EventSubject,
    duration: &DurationAST,
    amount: Option<&ValueExpressionAST>,
) -> Result<(), Interrupt> {
    use crate::replacement::Modification;
    let (original, destination) = (
        damage_recipients(host, ctx, from)?,
        damage_recipients(host, ctx, to)?,
    );
    let ([original], [destination]) = (original.as_slice(), destination.as_slice()) else {
        return Ok(());
    };
    if original == destination {
        return Ok(());
    }
    let mut matcher = EventMatcher::new(BusEventKind::Damage);
    match original {
        DamageTarget::Player(player) => matcher.affected_player = Some(*player),
        DamageTarget::Object(id) => matcher.affected_object = Some(*id),
    }
    let pool = amount.map(|v| value_of(host, ctx, v)).transpose()?;
    if pool.is_some_and(|n| n <= 0) {
        return Ok(());
    }
    let id = host.next_effect_id();
    let mut effect = ReplacementEffect::new(
        id,
        matcher,
        Action::Modify(Modification::SetDamageTarget(*destination)),
    )
    .with_description("damage redirection");
    if let Some(source) = ctx.source {
        effect = effect.with_source(source);
    }
    if let Some(n) = pool {
        effect = effect.with_shield(Shield::Pool(n));
    }
    host.registry_mut()
        .add(effect)
        .map_err(|e| broken(format!("registering damage redirection: {e}")))?;
    host.expire_effect(id, duration).map_err(host_err)
}

/// CR 611.2c, 614.9. All damage to the permanents that a filter selects at the time of the damage
/// is dealt to `to` instead.
fn redirect_group<H: EffectHost>(
    host: &mut H,
    ctx: &EvalContext,
    from: &EventSubject,
    to: &EventSubject,
    duration: &DurationAST,
    (pool, optional): (bool, bool),
) -> Result<(), Interrupt> {
    use crate::replacement::{LivePrevention, Modification};
    use fineprint_dsl::expr::Zone;
    let recipient = match from {
        EventSubject::Object(ObjectSelectorAST::Filter(filter))
            if filter.count.is_none()
                && filter.ordering.is_none()
                && filter
                    .zones
                    .as_deref()
                    .is_none_or(|zones| zones == [Zone::Battlefield]) =>
        {
            filter.predicate.clone()
        }
        _ => None,
    };
    if recipient.is_none() || pool || !host.supports_live_prevention() {
        return Err(broken(
            "liveGroup needs a filter of permanents and no amount",
        ));
    }
    let to = damage_recipients(host, ctx, to)?;
    let [destination] = to.as_slice() else {
        return Ok(());
    };
    let id = host.next_effect_id();
    let mut effect = ReplacementEffect::new(
        id,
        EventMatcher::new(BusEventKind::Damage),
        Action::Modify(Modification::SetDamageTarget(*destination)),
    )
    .with_description("damage redirection");
    if let Some(source) = ctx.source {
        effect = effect.with_source(source);
    }
    host.registry_mut()
        .add(effect)
        .map_err(|e| broken(format!("registering damage redirection: {e}")))?;
    host.registry_mut().live_prevention.insert(
        id,
        LivePrevention {
            controller: ctx.controller,
            source: None,
            source_zone: None,
            recipient,
            include_controller: false,
            optional,
        },
    );
    host.expire_effect(id, duration).map_err(host_err)
}

/// A divided PREVENT whose shares were not announced (the host hands on announced ones itself):
/// the amount is divided here, each target getting at least 1, and each share is a shield of its
/// own (CR 601.2d, CR 615.7).
fn divided_prevention<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    let Instruction::Prevent {
        recipients:
            Some(
                subject @ EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Target {
                    slot,
                })),
            ),
        amount: Some(amount),
        ..
    } = instruction
    else {
        return Err(broken("a divided prevention without an amount or targets"));
    };
    let total = u64::try_from(value_of(host, ctx, amount)?).unwrap_or(0);
    let (players, objects) = subject_parts(host, ctx, subject)?;
    let mut targets: Vec<ChoiceTarget> = players
        .into_iter()
        .map(ChoiceTarget::Player)
        .chain(objects.into_iter().map(ChoiceTarget::Object))
        .collect();
    // CR 601.2d: each target receives at least 1, so at most `total` targets.
    targets.truncate(usize::try_from(total).unwrap_or(usize::MAX));
    if targets.is_empty() {
        return Ok(());
    }
    let shares = choose_division(host, choices, ctx, None, ctx.controller, total, &targets)?;
    for (target, n) in shares {
        let mut share = instruction.clone();
        if let Instruction::Prevent {
            amount, divided, ..
        } = &mut share
        {
            *amount = Some(ValueExpressionAST::Literal(
                i64::try_from(n).unwrap_or(i64::MAX),
            ));
            *divided = None;
        }
        let mut one = ctx.clone();
        one.targets.clear();
        one.bindings.remove(&format!("$target.rest.{slot}"));
        one.add_target(
            *slot as usize,
            match target {
                ChoiceTarget::Player(p) => Referent::Player(p),
                ChoiceTarget::Object(o) => Referent::Object(o),
            },
        );
        prevent(host, choices, &one, &share)?;
    }
    Ok(())
}

/// PREVENT (CR 615, CR 614.1): registers prevention effects that last for `duration`; one per
/// named recipient (or one for all damage), each with its own pool when `amount` is given. No
/// event is emitted.
fn prevent<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    use fineprint_dsl::expr::Zone;
    let Instruction::Prevent {
        duration,
        source,
        recipients,
        amount,
        combat_only,
        choose_source,
        next_time,
        live_groups,
        include_controller,
        gain_prevented_life,
        divided,
    } = instruction
    else {
        return Err(broken("not prevention"));
    };
    if *divided == Some(true) {
        return divided_prevention(host, choices, ctx, instruction);
    }
    let combat_only = *combat_only == Some(true);
    let next = *next_time == Some(true);
    let chosen = *choose_source == Some(true);
    let amount = amount.as_ref();
    let recipients = recipients.as_ref();
    let controller = *include_controller == Some(true);
    let live = if *live_groups == Some(true) {
        if !host.supports_live_prevention() || chosen || next || amount.is_some() {
            return Err(broken("unsupported live prevention combination"));
        }
        let quality = |sel: Option<&ObjectSelectorAST>| {
            let Some(ObjectSelectorAST::Filter(filter)) = sel else {
                return Ok((None, None));
            };
            if filter.count.is_some()
                || filter.ordering.is_some()
                || filter.predicate.is_none()
                || filter
                    .zones
                    .as_deref()
                    .is_some_and(|zones| !matches!(zones, [Zone::Battlefield] | [Zone::Stack]))
            {
                return Err(broken("invalid live prevention filter"));
            }
            Ok((
                filter.predicate.clone(),
                filter.zones.as_ref().map(|z| z[0]),
            ))
        };
        let (source, source_zone) = quality(source.as_ref())?;
        let (recipient, recipient_zone) = quality(match recipients {
            Some(EventSubject::Object(sel)) => Some(sel),
            _ => None,
        })?;
        if recipient_zone == Some(Zone::Stack)
            || (recipient.is_none() && (controller || source.is_none()))
        {
            return Err(broken("missing live prevention filter"));
        }
        Some(crate::replacement::LivePrevention {
            controller: ctx.controller,
            source,
            source_zone,
            recipient,
            include_controller: controller,
            optional: false,
        })
    } else {
        if controller {
            return Err(broken("includeController requires a live recipient filter"));
        }
        None
    };
    if next && amount.is_some() {
        return Err(broken("single use with a damage pool"));
    }
    let sources = if live.as_ref().is_some_and(|group| group.source.is_some()) {
        None
    } else if chosen {
        // CR 609.7a. This choice happens on resolution. It is not
        // targeting and does not depend on being able to deal damage.
        let filter = match source {
            Some(ObjectSelectorAST::Filter(filter))
                if filter.zones.is_none()
                    && filter.ordering.is_none()
                    && filter.count.is_none() =>
            {
                // Rechecking a quality at a later damage event must not
                // reinterpret controller or SELF relative to that source.
                let pure = |p: &PredicateAST| {
                    matches!(
                        p,
                        PredicateAST::HasColor { .. }
                            | PredicateAST::IsColorless
                            | PredicateAST::HasAdventure
                            | PredicateAST::HasCardType { .. }
                    )
                };
                let quality = filter
                    .predicate
                    .as_deref()
                    .ok_or_else(|| broken("empty chosen damage source quality"))?;
                if !pure(quality)
                    && !matches!(quality, PredicateAST::Or(parts) if !parts.is_empty() && parts.iter().all(pure))
                {
                    return Err(broken("unsupported chosen damage source quality"));
                }
                Some(quality)
            }
            None => None,
            _ => return Err(broken("invalid chosen damage source filter")),
        };
        let mut candidates = host.referenced_damage_sources();
        candidates.extend(host.objects_in(Zone::Battlefield));
        candidates.extend(host.objects_in(Zone::Stack));
        candidates.extend(
            host.objects_in(Zone::Command)
                .into_iter()
                .filter(|id| host.zones().object(*id).is_some_and(|o| !o.face_down)),
        );
        if let Some(pred) = filter {
            candidates.retain(|&id| {
                host.object(id).or_else(|| host.lki(id)).is_some_and(|o| {
                    crate::interp::eval_predicate_object(env(host), ctx, pred, &o).unwrap_or(false)
                })
            });
        }
        let picked = choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec: None,
                default_chooser: ctx.controller,
                candidates,
                min: 1,
                max: 1,
                cr: "CR 609.7a",
            },
        )?;
        if picked.is_empty() {
            return Ok(());
        }
        Some(picked.into_iter().collect())
    } else if let Some(sel) = source {
        let set: BTreeSet<_> = select_objects(env(host), ctx, sel)
            .map_err(interp_err)?
            .items
            .into_iter()
            .collect();
        if set.is_empty() {
            return Ok(());
        }
        Some(set)
    } else {
        None
    };
    let pool = match amount {
        Some(v) => {
            let n = value_of(host, ctx, v)?;
            if n <= 0 {
                // Preventing 0 damage prevents nothing (CR 101.3).
                return Ok(());
            }
            Some(n)
        }
        None => None,
    };
    let base = EventMatcher {
        combat: combat_only.then_some(true),
        ..EventMatcher::new(BusEventKind::Damage)
    };
    // CR 615.8. The one use is shared by all of the recipients.
    let mut shared = BTreeSet::new();
    let matchers: Vec<EventMatcher> = match recipients {
        _ if live.as_ref().is_some_and(|group| group.recipient.is_some()) => vec![base],
        None => vec![base],
        Some(subject) => {
            let (players, objects) = subject_parts(host, ctx, subject)?;
            if next && players.len() + objects.len() > 1 {
                shared.extend(players.iter().copied().map(DamageTarget::Player));
                shared.extend(objects.iter().copied().map(DamageTarget::Object));
                vec![base]
            } else {
                players
                    .into_iter()
                    .map(|p| EventMatcher {
                        affected_player: Some(p),
                        ..base.clone()
                    })
                    .chain(objects.into_iter().map(|o| EventMatcher {
                        affected_object: Some(o),
                        ..base.clone()
                    }))
                    .collect()
            }
        }
    };
    for matcher in matchers {
        let id = host.next_effect_id();
        let mut effect = ReplacementEffect::new(id, matcher, Action::Prevent { then: vec![] })
            .with_description("prevention");
        if let Some(src) = ctx.source {
            effect = effect.with_source(src);
        }
        if let Some(n) = pool {
            effect = effect.with_shield(Shield::Pool(n));
        } else if next {
            effect = effect.with_shield(Shield::Uses(1));
        }
        host.registry_mut()
            .add(effect)
            .map_err(|e| broken(format!("registering a prevention effect: {e}")))?;
        if *gain_prevented_life == Some(true) {
            host.registry_mut()
                .gain_prevented_life
                .insert(id, ctx.controller);
        }
        if !shared.is_empty() {
            host.registry_mut()
                .damage_targets
                .insert(id, shared.clone());
        }
        if let Some(group) = &live {
            host.registry_mut()
                .live_prevention
                .insert(id, group.clone());
        }
        if let Some(sources) = &sources {
            if chosen && let Some(&id_chosen) = sources.first() {
                host.registry_mut()
                    .chosen_sources
                    .insert(id, (id_chosen, source.clone()));
            }
            host.registry_mut()
                .damage_sources
                .insert(id, sources.clone());
        }
        host.expire_effect(id, duration).map_err(host_err)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// DESTROY, SACRIFICE, REGENERATE
// ---------------------------------------------------------------------------------------------

/// Whether `effect` is a regeneration shield on `object` (CR 701.19a).
fn is_regeneration_shield(effect: &ReplacementEffect) -> bool {
    effect.description == REGENERATION_SHIELD
        && effect.matcher.kind == Some(BusEventKind::ZoneChange)
        && effect.matcher.cause == Some(ZoneChangeCause::Destroy)
        && effect.matcher.affected_object.is_some()
}

/// Every regeneration shield in the registry, by the object it protects.
fn regeneration_shields<H: EffectHost>(host: &mut H) -> BTreeMap<EffectId, ObjectId> {
    let registry = host.registry_mut();
    registry
        .ids()
        .into_iter()
        .filter_map(|id| {
            let e = registry.get(id)?;
            if is_regeneration_shield(e) {
                e.matcher.affected_object.map(|o| (id, o))
            } else {
                None
            }
        })
        .collect()
}

/// DESTROY (CR 701.8a, CR 702.12b, CR 120.5, CR 701.19a, CR 701.19c): permanents on the
/// battlefield that can be destroyed move to their owners' graveyards in one batch (cause
/// `Destroy`). "Can't be regenerated" marks the regeneration shields on each object as already
/// applied, so they are not applied. A shield that applied gets its clean-up.
fn destroy<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    no_regeneration: bool,
) -> Result<(), Interrupt> {
    let ids: Vec<ObjectId> = objects_of(host, ctx, objects)?
        .into_iter()
        // CR 702.12b: an indestructible permanent can't be destroyed; CR 101.2.
        .filter(|id| on_battlefield(host, *id) && !host.prohibited(&Prohibited::Destroy(*id)))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let shields = regeneration_shields(host);
    let instances = ids
        .iter()
        .map(|id| {
            let event = GameEvent::ZoneChange {
                object: *id,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Destroy,
            };
            let mut applied = AppliedEffects::new();
            if no_regeneration {
                // CR 701.19c: the shields on this object are not applied.
                for (shield, object) in &shields {
                    if object == id {
                        applied.insert(*shield);
                    }
                }
            }
            EventInstance::new(event).with_applied(applied)
        })
        .collect();
    // The printed abilities that regenerate are offered with the batch, and see this there.
    if no_regeneration {
        host.registry_mut().no_regeneration = ids.iter().copied().collect();
    }
    let report = host.emit(choices, EventBatch::new(instances));
    host.registry_mut().no_regeneration.clear();
    let report = report?;
    // CR 701.19a: the regenerated permanent loses its damage and leaves combat.
    let mut cleaned = BTreeSet::new();
    for applied in &report.applications {
        if let Some(object) = shields.get(applied)
            && cleaned.insert(*object)
        {
            host.clear_damage_and_remove_from_combat(*object)
                .map_err(host_err)?;
        }
    }
    Ok(())
}

/// SACRIFICE (CR 701.21a, CR 101.2, CR 608.2d): each player in APNAP order sacrifices
/// `min(count, candidates)` permanents they control that match the selector and may be
/// sacrificed, chosen by the spec's chooser (default: that player); every choice is made first,
/// then one batch (cause `Sacrifice`, which regeneration does not replace).
#[allow(clippy::too_many_arguments)]
fn sacrifice<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: &PlayerSelectorAST,
    selector: &ObjectSelectorAST,
    count: &ValueExpressionAST,
    spec: Option<&ChoiceSpec>,
) -> Result<(), Interrupt> {
    // CR 608.2h. The count can be about the player who sacrifices, so each has their own.
    let counts = super::player_values(host, ctx, player, count)?;
    let matching = objects_of(host, ctx, selector)?;
    let mut chosen = Vec::new();
    for (p, amount) in counts {
        let n = super::count_of(amount);
        // CR 701.21a: only a permanent the player controls. The controller is the one after
        // layer 2 (CR 613.1b): a control-changing effect does not touch the zone record.
        let candidates: Vec<ObjectId> = matching
            .iter()
            .copied()
            .filter(|id| {
                host.zones()
                    .object(*id)
                    .is_some_and(|r| r.zone == ZoneId::Battlefield)
                    && host.object(*id).is_some_and(|v| v.controller == Some(p))
                    && !host.prohibited(&Prohibited::Sacrifice(*id))
            })
            .collect();
        chosen.extend(choose_objects(
            host,
            choices,
            ctx,
            ObjectChoice {
                spec,
                default_chooser: p,
                candidates,
                min: if spec.is_some_and(|s| s.up_to == Some(true)) {
                    0
                } else {
                    n
                },
                max: n,
                cr: "CR 701.21a",
            },
        )?);
    }
    let events = chosen
        .into_iter()
        .map(|id| GameEvent::ZoneChange {
            object: id,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause: ZoneChangeCause::Sacrifice,
        })
        .collect();
    emit_events(host, choices, events)?;
    Ok(())
}

/// REGENERATE (CR 701.19a, CR 614.8): one regeneration shield per permanent on the battlefield
/// that can be regenerated: the next time it would be destroyed this turn, it is tapped instead
/// (and the clean-up of CR 701.19a runs when DESTROY sees the shield applied). No event.
fn regenerate<H: EffectHost>(
    host: &mut H,
    ctx: &EvalContext,
    objects: &ObjectSelectorAST,
    then: Option<&[Instruction]>,
) -> Result<(), Interrupt> {
    let ids: Vec<ObjectId> = objects_of(host, ctx, objects)?
        .into_iter()
        .filter(|id| on_battlefield(host, *id) && !host.prohibited(&Prohibited::Regenerate(*id)))
        .collect();
    for object in ids {
        let id = host.next_effect_id();
        let matcher = EventMatcher {
            affected_object: Some(object),
            from: Some(ZoneKind::Battlefield),
            to: Some(ZoneKind::Graveyard),
            cause: Some(ZoneChangeCause::Destroy),
            ..EventMatcher::new(BusEventKind::ZoneChange)
        };
        let mut effect = ReplacementEffect::new(
            id,
            matcher,
            Action::Instead(vec![GameEvent::Tap { object }]),
        )
        .with_description(REGENERATION_SHIELD)
        .with_shield(Shield::Uses(1));
        if let Some(src) = ctx.source {
            effect = effect.with_source(src);
        }
        host.registry_mut()
            .add(effect)
            .map_err(|e| broken(format!("registering a regeneration shield: {e}")))?;
        if let (Some(source), Some(then)) = (ctx.source, then) {
            host.registry_mut().regeneration_then.insert(
                id,
                crate::replacement::RegenerationThen {
                    source,
                    object,
                    controller: ctx.controller,
                    player: ctx.targets.iter().flatten().find_map(|t| match t {
                        crate::interp::Referent::Player(p) => Some(*p),
                        crate::interp::Referent::Object(_) => None,
                    }),
                    effect: then.to_vec(),
                },
            );
        }
        host.expire_effect(id, &DurationAST::UntilEndOfTurn)
            .map_err(host_err)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// COUNTER_SPELL
// ---------------------------------------------------------------------------------------------

/// CR 113.9. Whether an ability on the stack that `controller` controls fits `p`. It has no
/// characteristics, so only who controls it can be asked; the ability that asks is left out before.
fn ability_fits<H: EffectHost>(
    host: &H,
    ctx: &EvalContext,
    p: &PredicateAST,
    controller: PlayerId,
) -> Result<bool, Interrupt> {
    use fineprint_dsl::expr::ReferenceAST;
    Ok(match p {
        PredicateAST::And(ps) => {
            for p in ps {
                if !ability_fits(host, ctx, p, controller)? {
                    return Ok(false);
                }
            }
            true
        }
        PredicateAST::Or(ps) => {
            for p in ps {
                if ability_fits(host, ctx, p, controller)? {
                    return Ok(true);
                }
            }
            false
        }
        PredicateAST::Not(p) => !ability_fits(host, ctx, p, controller)?,
        PredicateAST::ControlledBy { player } => {
            players_of(host, ctx, player)?.contains(&controller)
        }
        PredicateAST::SameAs {
            reference: ReferenceAST::SelfRef,
        } => false,
        _ => return Err(broken("an ability is filtered by its controller alone")),
    })
}

/// CR 113.9, 118.12a, 400.3, 701.6a. A countered ability leaves the
/// stack without moving its source. A spell goes to its owner's graveyard
/// unless the instruction specifies a different destination. No costs are
/// refunded. Offer each controller any applicable payment before moving.
fn counter_spell<H: EffectHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    use fineprint_dsl::effect::CounterDestination;
    use fineprint_dsl::expr::ReferenceAST;
    let Instruction::CounterSpell {
        objects,
        unless,
        abilities,
        destination,
        generic_unless,
        remember_sources: _,
    } = instruction
    else {
        return Err(wrong_family("counter", instruction.name()));
    };
    let spells = if *abilities == Some(CounterAbilities::Only) {
        Vec::new()
    } else {
        objects_of(host, ctx, objects)?
    };
    let mut subjects: Vec<_> = spells
        .into_iter()
        .filter_map(|id| {
            let r = host.zones().object(id)?;
            (r.zone == ZoneId::Stack).then_some((id, r.controller, false))
        })
        .collect();
    // An ability has no zone card. Only an explicit stack reference or a filter of the whole
    // stack can name one, and a spell-only instruction cannot affect it.
    if matches!(
        abilities,
        Some(CounterAbilities::Also(true) | CounterAbilities::Only)
    ) {
        let targets: Vec<_> = match objects {
            ObjectSelectorAST::Ref(ReferenceAST::Target { slot }) => {
                ctx.slot_targets(*slot as usize).collect()
            }
            ObjectSelectorAST::Ref(ReferenceAST::Bound { var }) => {
                ctx.bindings.get(var).cloned().unwrap_or_default()
            }
            // CR 405.1, 701.6a. Every ability on the stack but the one that resolves.
            ObjectSelectorAST::Filter(f) => {
                let mut found = Vec::new();
                for id in host.stack_abilities(ctx) {
                    if let Some(controller) = host.stack_ability_controller(id)
                        && match f.predicate.as_deref() {
                            Some(p) => ability_fits(host, ctx, p, controller)?,
                            None => true,
                        }
                    {
                        found.push(Referent::Object(id));
                    }
                }
                found
            }
            _ => return Err(broken("countering abilities requires a stack reference")),
        };
        for target in targets {
            if let Referent::Object(id) = target
                && let Some(controller) = host.stack_ability_controller(id)
            {
                subjects.push((id, controller, true));
            }
        }
    }
    let computed;
    let cost = if let Some(expr) = generic_unless {
        let n = value_of(host, ctx, expr)?.max(0);
        let mana = format!("{{{n}}}")
            .parse()
            .map_err(|_| broken("counter payment is outside the supported mana range"))?;
        computed = [CostAST::PayMana { mana }];
        Some(computed.as_slice())
    } else {
        unless.as_deref()
    };
    let mut countered = Vec::new();
    for (id, controller, ability) in subjects {
        // CR 118.12a. Offer the payment before attempting to counter.
        // CR 101.2 prevents the counter, not the voluntary payment.
        if let Some(items) = cost
            && host.pay_unless_cost(choices, controller, items, ctx.source)?
        {
            continue;
        }
        if host.prohibited(&Prohibited::Counter(id)) {
            continue;
        }
        countered.push((id, ability));
    }
    let spells = countered.iter().filter(|(_, ability)| !ability);
    let spells: Vec<_> = spells.map(|(id, _)| *id).collect();
    let left = host.replace_countering(choices, ctx.controller, spells)?;
    countered.retain(|(id, ability)| *ability || left.contains(id));
    let mut events = Vec::new();
    for (id, ability) in countered {
        if ability {
            if host.stack_ability_controller(id).is_some() {
                host.counter_stack_ability(id);
            }
            continue;
        }
        if host.zones().object(id).map(|r| r.zone) != Some(ZoneId::Stack) {
            continue;
        }
        let mut request = MoveRequest::new(match destination {
            None => ZoneKind::Graveyard,
            Some(CounterDestination::Hand) => ZoneKind::Hand,
            Some(CounterDestination::Exile) => ZoneKind::Exile,
            Some(CounterDestination::Battlefield) => ZoneKind::Battlefield,
            Some(CounterDestination::LibraryTop | CounterDestination::LibraryBottom) => {
                ZoneKind::Library
            }
        });
        if *destination == Some(CounterDestination::LibraryBottom) {
            request.position = crate::zones::Position::Bottom;
        }
        // CR 110.2a. It enters under the control of the player whom the effect names.
        if *destination == Some(CounterDestination::Battlefield) {
            request.controller = Some(ctx.controller);
        }
        events.push(GameEvent::ZoneChange {
            object: id,
            request,
            cause: ZoneChangeCause::CounterSpell,
        });
    }
    emit_events(host, choices, events)?;
    Ok(())
}
