// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Designations that state what happened to an object or a player earlier, as the event log and
//! the records of the match tell it (REQ-DSL-003, CR 608.2i). Those that name the source of the
//! ability read the object that it is, or was last.
use super::expr::{Subject, turn_records};
use super::types::{EvalContext, InterpEnv, InterpError, ObjectView};
use crate::events::{DamageTarget, GameEvent, Outcome};
use crate::zones::ZoneKind;
use fineprint_base::ids::ObjectId;
use fineprint_dsl::expr::Zone;

/// A card drawn this turn: in its owner's hand, or cast or played from there.
pub(crate) const DRAWN: &str = "DRAWN_THIS_TURN";
/// The permanent that a spell which the controller cast this turn became, or that spell.
pub(crate) const CAST_BY_YOU: &str = "CAST_BY_YOU_THIS_TURN";
/// A card in a graveyard that died this turn after the source dealt damage to it this turn.
pub(crate) const DIED_DAMAGED: &str = "DIED_DAMAGED_BY_SOURCE_THIS_TURN";
/// A player or permanent that the source has dealt damage to, in any turn.
pub(crate) const DAMAGED_EVER: &str = "DAMAGED_BY_SOURCE_THIS_GAME";
/// An attacking creature that attacks the same player or permanent as the source.
pub(crate) const SAME_ATTACK: &str = "ATTACKS_SAME_AS_SOURCE";
/// An attacking creature in the same band as the source.
pub(crate) const BANDED: &str = "BANDED_WITH_SOURCE";
/// A creature that was declared as an attacker or a blocker between the last upkeep step of the
/// controller and the one before.
pub(crate) const STRUGGLED: &str = "ATTACKED_OR_BLOCKED_SINCE_YOUR_LAST_UPKEEP";
/// A creature that blocked, or that a creature blocked, in the same time.
pub(crate) const BLOCKED: &str = "BLOCKED_OR_BEEN_BLOCKED_SINCE_YOUR_LAST_UPKEEP";
/// The memory key for how often the source regenerated this turn (CR 701.19a).
pub(crate) const REGENERATED: &str = "source.regeneratedThisTurn";

/// The start of the memory keys for whether a player pays to ignore an ability of the source (CR
/// 116.2d). The name of what is ignored follows.
pub(crate) const IGNORED: &str = "source.ignoredThisTurn.";

/// All of them.
pub(crate) const PAST_FACTS: [&str; 8] = [
    DRAWN,
    CAST_BY_YOU,
    DIED_DAMAGED,
    DAMAGED_EVER,
    SAME_ATTACK,
    BANDED,
    STRUGGLED,
    BLOCKED,
];

/// Whether `subject` has the designation `kind`, or `None` if it isn't one of [`PAST_FACTS`].
pub(super) fn past_fact(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    kind: &str,
    subject: Subject<'_>,
) -> Result<Option<bool>, InterpError> {
    let Some(kind) = PAST_FACTS.iter().find(|known| **known == kind) else {
        return Ok(None);
    };
    // The helpers of a trial are given what the card on trial asks for.
    if env.chronicle().is_some_and(|c| c.deemed.contains(*kind)) {
        return Ok(Some(true));
    }
    let object = match subject {
        Subject::Object(s) => s,
        Subject::Player(p) => {
            return Ok(Some(
                *kind == DAMAGED_EVER && damaged_ever(env, ctx, DamageTarget::Player(p))?,
            ));
        }
    };
    let fact = match *kind {
        DRAWN => drawn(env, ctx, object)?,
        CAST_BY_YOU => cast_by_you(env, ctx, object)?,
        DIED_DAMAGED => died_damaged(env, ctx, object)?,
        DAMAGED_EVER => damaged_ever(env, ctx, DamageTarget::Object(object.id))?,
        SAME_ATTACK => {
            let target = ctx.source.and_then(|id| env.attack_target(id));
            object.attacking && target.is_some() && env.attack_target(object.id) == target
        }
        BANDED => ctx
            .source
            .is_some_and(|id| env.banded_together(id, object.id)),
        BLOCKED => env
            .chronicle()
            .is_some_and(|c| c.in_blocks(ctx.controller, object.id)),
        _ => env
            .chronicle()
            .is_some_and(|c| c.struggled(ctx.controller, object.id)),
    };
    Ok(Some(fact))
}

/// CR 121.1, 400.7. Whether the object, or the card in a hand that it was played from, was drawn
/// this turn. Which cards in the hand of another player were drawn isn't public.
fn drawn(env: &dyn InterpEnv, ctx: &EvalContext, object: &ObjectView) -> Result<bool, InterpError> {
    if object.zone == Zone::Hand && object.owner != ctx.controller {
        return Ok(false);
    }
    let mut id = object.id;
    for record in turn_records(env, DRAWN)? {
        let Outcome::ZoneChange(m) = record.outcome else {
            continue;
        };
        if m.new != id || m.old == m.new {
            continue;
        }
        if matches!(record.instance.event(), GameEvent::Draw { .. }) {
            return Ok(true);
        }
        if m.from.kind() != ZoneKind::Hand {
            return Ok(false);
        }
        id = m.old;
    }
    Ok(false)
}

/// CR 601.2i, 608.3a. Who cast the spell that became the permanent.
fn cast_by_you(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    object: &ObjectView,
) -> Result<bool, InterpError> {
    let mut spell = object.id;
    if object.zone != Zone::Stack {
        let resolved = turn_records(env, CAST_BY_YOU)?.find_map(|record| match record.outcome {
            Outcome::ZoneChange(m) if m.new == object.id && m.from.kind() == ZoneKind::Stack => {
                Some(m.old)
            }
            _ => None,
        });
        let Some(id) = resolved else {
            return Ok(false);
        };
        spell = id;
    }
    Ok(env
        .spells_cast_this_turn()
        .iter()
        .any(|(p, cast)| *p == ctx.controller && cast.id == spell))
}

/// Whether `record` is damage that the source of `ctx` dealt to `target`.
fn dealt_by_source(
    ctx: &EvalContext,
    record: &crate::events::ExecutedEvent,
    target: DamageTarget,
) -> bool {
    matches!(*record.instance.event(), GameEvent::Damage { source: Some(source), target: hit, amount, .. }
        if amount > 0 && hit == target && ctx.source == Some(source))
}

/// CR 700.4, 608.2h. The card died this turn, and the source had dealt damage this turn to the
/// creature that it was.
fn died_damaged(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    object: &ObjectView,
) -> Result<bool, InterpError> {
    let was: Option<ObjectId> =
        turn_records(env, DIED_DAMAGED)?.find_map(|record| match record.outcome {
            Outcome::ZoneChange(m)
                if m.new == object.id
                    && m.from.kind() == ZoneKind::Battlefield
                    && m.to.kind() == ZoneKind::Graveyard =>
            {
                Some(m.old)
            }
            _ => None,
        });
    let creature = |id| {
        env.lki(id)
            .is_some_and(|v| v.characteristics.card_types.contains("Creature"))
    };
    let Some(id) = was.filter(|&id| creature(id)) else {
        return Ok(false);
    };
    Ok(turn_records(env, DIED_DAMAGED)?
        .any(|record| dealt_by_source(ctx, record, DamageTarget::Object(id))))
}

/// CR 120.1, 608.2i. Damage of any turn, also of one in which the source had another controller.
fn damaged_ever(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    target: DamageTarget,
) -> Result<bool, InterpError> {
    let log = env
        .event_log()
        .ok_or_else(|| InterpError::UnboundVariable(DAMAGED_EVER.into()))?;
    let mut records = log.batches().iter().flat_map(|batch| &batch.events);
    Ok(records.any(|record| dealt_by_source(ctx, record, target)))
}
