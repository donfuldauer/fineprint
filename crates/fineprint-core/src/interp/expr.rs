// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Predicates and integer value expressions (REQ-DSL-003, REQ-CORE-006).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::card::AbilityAST;
use fineprint_dsl::expr::{
    AbilityKindWanted, Cmp, DistinctAttr, HistoryQuery as HistoryAST, MathOp, ObjectAttr,
    ObjectSelectorAST, PlayerAttr, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST,
    ValueExpressionAST, WordRef, Zone,
};

use super::resolve::{resolve_players, resolve_reference, select_objects, view_of};
use super::types::{
    EvalContext, Ignored, InterpEnv, InterpError, ObjectView, PlayerStat, Referent,
};
use crate::events::{HistoryQuery as LedgerQuery, HistoryScope, HistoryStat};
use crate::memory::ChoiceValue;

/// The subject a predicate is tested on.
#[derive(Clone, Copy)]
pub(super) enum Subject<'a> {
    Object(&'a ObjectView),
    Player(PlayerId),
}

/// Compares two integers with a DSL comparison operator (REQ-DSL-003).
#[must_use]
pub fn compare(cmp: Cmp, lhs: i64, rhs: i64) -> bool {
    match cmp {
        Cmp::Eq => lhs == rhs,
        Cmp::Ne => lhs != rhs,
        Cmp::Lt => lhs < rhs,
        Cmp::Le => lhs <= rhs,
        Cmp::Gt => lhs > rhs,
        Cmp::Ge => lhs >= rhs,
    }
}

/// Tests a predicate on an object (REQ-DSL-003, SRS §14.4.0), over the view's evaluated
/// characteristics and status, never the raw card.
///
/// # Errors
///
/// An error of an evaluated child, value expression, reference or text-token word
/// ([`InterpError::UnknownTextToken`] when a word token cannot be read, SRS §14.5).
pub fn eval_predicate_object(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    p: &PredicateAST,
    subject: &ObjectView,
) -> Result<bool, InterpError> {
    eval_pred(env, ctx, p, Subject::Object(subject))
}

/// Tests a predicate on a player (REQ-DSL-003, SRS §14.4.0). Object-only tests are false.
///
/// # Errors
///
/// As [`eval_predicate_object`].
pub fn eval_predicate_player(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    p: &PredicateAST,
    subject: PlayerId,
) -> Result<bool, InterpError> {
    eval_pred(env, ctx, p, Subject::Player(subject))
}

/// Resolves a word: a fixed name, or the current value of a rewritable word token of the
/// ability's source (SRS §14.5).
fn resolve_word(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    w: &WordRef,
) -> Result<String, InterpError> {
    match w {
        WordRef::Name(s) => Ok(s.clone()),
        WordRef::Chosen(key) => match ctx.chosen.get(key) {
            Some(super::ChosenValue::Word(word)) => Ok(word.clone()),
            _ => Err(InterpError::UnboundVariable(key.clone())),
        },
        WordRef::TextToken(id) => ctx
            .source
            .and_then(|src| env.text_token_value(src, id))
            .ok_or_else(|| InterpError::UnknownTextToken(id.clone())),
    }
}

/// The colour bit of a colour word (ASCII case-insensitive letter or name), if any.
pub(crate) fn color_bit(word: &str) -> Option<u8> {
    let w = word.to_ascii_lowercase();
    match w.as_str() {
        "w" | "white" => Some(1),
        "u" | "blue" => Some(2),
        "b" | "black" => Some(4),
        "r" | "red" => Some(8),
        "g" | "green" => Some(16),
        _ => None,
    }
}

/// `<store>.received.$name` and `<store>.mostVotes`, read from the votes that VOTE stored.
fn votes_received(env: &dyn InterpEnv, ctx: &EvalContext, key: &str) -> Result<i64, InterpError> {
    let unbound = || InterpError::UnboundVariable(key.to_owned());
    let memory = ctx.source.and_then(|id| env.memory(id));
    let votes = |store: &str| {
        let memory = memory?;
        let Some(ChoiceValue::Number(n)) = memory.choice(store) else {
            return None;
        };
        let vote = |i: i64| memory.choice(&format!("{store}.{i}"));
        Some((0..*n).filter_map(vote).collect::<Vec<_>>())
    };
    let count = |votes: &[&ChoiceValue], who: &ChoiceValue| {
        i64::try_from(votes.iter().filter(|v| **v == who).count()).unwrap_or(i64::MAX)
    };
    if let Some(store) = key.strip_suffix(".mostVotes") {
        let votes = votes(store).ok_or_else(unbound)?;
        return Ok(votes.iter().map(|v| count(&votes, v)).max().unwrap_or(0));
    }
    let (store, var) = key.split_once(".received.").ok_or_else(unbound)?;
    let votes = votes(store).ok_or_else(unbound)?;
    match ctx.bindings.get(var).map(Vec::as_slice) {
        Some([super::Referent::Player(p)]) => Ok(count(&votes, &ChoiceValue::Player(*p))),
        Some([super::Referent::Object(o)]) => {
            let id = i64::try_from(o.get()).map_err(|_| unbound())?;
            Ok(count(&votes, &ChoiceValue::Number(id)))
        }
        _ => Err(unbound()),
    }
}

/// The key under which spell history records mana of the colour that `word` names (a letter or a
/// name, ASCII case-insensitive, like `HAS_COLOR`). Any other word is only lowercased.
pub(crate) fn mana_color_key(word: &str) -> String {
    match color_bit(word) {
        Some(1) => "white".to_owned(),
        Some(2) => "blue".to_owned(),
        Some(4) => "black".to_owned(),
        Some(8) => "red".to_owned(),
        Some(16) => "green".to_owned(),
        _ => word.to_ascii_lowercase(),
    }
}

/// CR 700.5: whether a mana symbol's text form is of the colour that `word` names (a letter or
/// a name, ASCII case-insensitive, like `HAS_COLOR`).
pub(crate) fn symbol_has_color(symbol: &str, word: &str) -> bool {
    let letter = match color_bit(word) {
        Some(1) => 'W',
        Some(2) => 'U',
        Some(4) => 'B',
        Some(8) => 'R',
        Some(16) => 'G',
        _ => return false,
    };
    symbol.contains(letter)
}

/// The action of a `ZONE_RULE` that raises each devotion of its controller (CR 700.5).
pub(crate) const DEVOTION_PLUS: &str = "DEVOTION_PLUS";

/// CR 700.5. How much the static abilities of the permanent `view` add to each devotion of its
/// controller to a color or a combination of colors.
pub(crate) fn devotion_plus(view: &ObjectView) -> i64 {
    use fineprint_dsl::{ability::StaticEffect, card::AbilityAST};
    let abilities = view.characteristics.abilities.iter();
    let effects = abilities.flat_map(|a| match a {
        AbilityAST::Static(a) => a.effects.as_slice(),
        _ => &[],
    });
    let added = effects.filter_map(|effect| match effect {
        StaticEffect::Rule(rule)
            if rule
                .params
                .get("action")
                .is_some_and(|a| a == DEVOTION_PLUS) =>
        {
            rule.params.get("amount")?.as_i64()
        }
        _ => None,
    });
    added.fold(0, i64::saturating_add)
}

// CR 700.9. Auras count regardless of controller for enchanted,
// and only when controlled by the permanent's controller for modified.
fn attached_state(
    env: &dyn InterpEnv,
    subject: &ObjectView,
    kind: &str,
    source: Option<ObjectId>,
) -> bool {
    if subject.zone != Zone::Battlefield {
        return false;
    }
    (kind == "MODIFIED" && subject.counters.values().any(|&n| n > 0))
        || env.objects_in(Zone::Battlefield).into_iter().any(|item| {
            env.attached_to(item) == Some(Referent::Object(subject.id))
                && env.object(item).is_some_and(|view| {
                    let types = &view.characteristics.subtypes;
                    match kind {
                        "EQUIPPED" => types.contains("Equipment"),
                        "ENCHANTED" => types.contains("Aura"),
                        "OTHER_AURA" => Some(item) != source && types.contains("Aura"),
                        "MODIFIED" => {
                            types.contains("Equipment")
                                || (types.contains("Aura") && view.controller == subject.controller)
                        }
                        _ => false,
                    }
                })
        })
}

// CR 105.2, 201.2, 205.2, 205.3. An empty set shares nothing,
// even with another empty set. Only subtypes of the requested class
// participate, regardless of the combination of card types.
/// The creature types that the most of the objects have (CR 205.3m), several with a tie.
pub(crate) fn most_common_types(
    env: &dyn InterpEnv,
    ids: &[ObjectId],
) -> std::collections::BTreeSet<String> {
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    if let Ok(vocab) = fineprint_dsl::vocab::RulesVocabulary::bundled() {
        for view in ids.iter().filter_map(|&id| env.object(id)) {
            for name in &view.characteristics.subtypes {
                if vocab.is_subtype_of("Creature", name) {
                    *counts.entry(name.clone()).or_default() += 1;
                }
            }
        }
    }
    let most = counts.values().max().copied();
    counts.retain(|_, n| Some(*n) == most);
    counts.into_keys().collect()
}

/// The colors that the most of the objects have (CR 105.2), several with a tie, as the bits of a
/// color set.
fn most_common_colors(env: &dyn InterpEnv, ids: &[ObjectId]) -> u8 {
    let sets: Vec<u8> = (ids.iter().filter_map(|&id| env.object(id)))
        .map(|view| view.characteristics.colors.bits())
        .collect();
    let counted = (0..5).map(|n| {
        let bit = 1u8 << n;
        (bit, sets.iter().filter(|set| **set & bit != 0).count())
    });
    let most = counted.clone().map(|(_, n)| n).max().unwrap_or(0);
    counted
        .filter(|(_, n)| *n > 0 && *n == most)
        .fold(0, |all, (bit, _)| all | bit)
}

fn shares(a: &ObjectView, b: &ObjectView, attr: fineprint_dsl::expr::SharedAttr) -> bool {
    use fineprint_dsl::expr::SharedAttr as A;
    let x = &a.characteristics;
    let y = &b.characteristics;
    match attr {
        A::Name => !x.names.is_disjoint(&y.names),
        A::Color => x.colors.bits() & y.colors.bits() != 0,
        A::CardType => !x.card_types.is_disjoint(&y.card_types),
        A::PermanentType => x.card_types.intersection(&y.card_types).any(|t| {
            matches!(
                t.as_str(),
                "Artifact" | "Battle" | "Creature" | "Enchantment" | "Land" | "Luminary"
            )
        }),
        A::CreatureType | A::LandType => {
            let Ok(vocab) = fineprint_dsl::vocab::RulesVocabulary::bundled() else {
                return false;
            };
            let kind = if attr == A::CreatureType {
                "Creature"
            } else {
                "Land"
            };
            x.subtypes
                .intersection(&y.subtypes)
                .any(|name| vocab.is_subtype_of(kind, name))
        }
    }
}

// CR 120.1, 400.7, 614.6. Query executed events, including damage
// that caused no marks, using exact identities on both sides.
fn damage_this_turn(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    candidate: crate::events::DamageTarget,
    role: &fineprint_dsl::expr::DamageRole,
    combat: Option<bool>,
) -> Result<bool, InterpError> {
    use crate::events::{DamageTarget, GameEvent};
    use fineprint_dsl::expr::DamageRole;

    let log = env
        .event_log()
        .ok_or_else(|| InterpError::UnboundVariable("turn.damage".into()))?;
    let batches = log.batches();
    let records = batches
        .iter()
        .rev()
        .take_while(|batch| batch.turn == env.turn_number())
        .flat_map(|batch| &batch.events);
    for record in records {
        let GameEvent::Damage {
            source,
            target,
            amount,
            combat: actual,
            ..
        } = *record.instance.event()
        else {
            continue;
        };
        if amount <= 0 || combat.is_some_and(|expected| expected != actual) {
            continue;
        }
        let dealt = source.map(DamageTarget::Object) == Some(candidate);
        let received = target == candidate;
        let matched = match role {
            DamageRole::Dealt => dealt,
            DamageRole::Received => received,
            DamageRole::DealtToController => {
                dealt && target == DamageTarget::Player(ctx.controller)
            }
            DamageRole::DealtToOpponent => {
                dealt
                    && matches!(target, DamageTarget::Player(p) if env.opponents(ctx.controller,p))
            }
            DamageRole::DealtToPlayer => dealt && matches!(target, DamageTarget::Player(_)),
            DamageRole::DealtToCreature => {
                dealt
                    && matches!(target, DamageTarget::Object(id) if known_view(env, id)
                        .is_some_and(|v| v.characteristics.card_types.contains("Creature")))
            }
            DamageRole::DealtToSource => {
                dealt
                    && ctx
                        .source
                        .is_some_and(|id| target == DamageTarget::Object(id))
            }
            DamageRole::ReceivedFromSource => received && source.is_some() && source == ctx.source,
        };
        if matched {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What is known about an object that this turn's history names: what it is now, or what it last
/// was (CR 400.7, 608.2h).
fn known_view(env: &dyn InterpEnv, id: ObjectId) -> Option<ObjectView> {
    env.object(id).or_else(|| env.departed(id))
}

/// The events of this turn, the latest first.
pub(super) fn turn_records<'a>(
    env: &'a dyn InterpEnv,
    what: &str,
) -> Result<impl Iterator<Item = &'a crate::events::ExecutedEvent>, InterpError> {
    let log = env
        .event_log()
        .ok_or_else(|| InterpError::UnboundVariable(what.into()))?;
    let turn = env.turn_number();
    Ok(log
        .batches()
        .iter()
        .rev()
        .take_while(move |batch| batch.turn == turn)
        .flat_map(|batch| batch.events.iter().rev()))
}

// CR 506.1. Whether a combat phase is going on and the object came to its zone since it began.
fn moved_this_combat(env: &dyn InterpEnv, id: ObjectId) -> Result<bool, InterpError> {
    use crate::events::{GameEvent, Outcome, Phase};
    let mut arrived = false;
    for record in turn_records(env, "turn.moves")? {
        if let Outcome::ZoneChange(m) = record.outcome
            && m.new == id
            && m.old != m.new
        {
            arrived = true;
        }
        if let GameEvent::PhaseBegins { phase } = record.instance.event() {
            return Ok(arrived && *phase == Phase::Combat);
        }
    }
    Ok(false)
}

// CR 400.7. The object is new in its zone, so exactly one move names it, or names the first card
// of the permanent that it was a part of.
fn put_this_turn(
    env: &dyn InterpEnv,
    id: ObjectId,
    from: Option<Zone>,
    not_from: Option<Zone>,
    cause: Option<fineprint_dsl::expr::PutCause>,
) -> Result<bool, InterpError> {
    use crate::events::{GameEvent, Outcome, ZoneChangeCause as Why};
    use fineprint_dsl::expr::PutCause;
    // CR 701.25a. The host notes which cards an instruction to surveil put there.
    let surveilled = || env.chronicle().is_some_and(|c| c.surveilled.contains(&id));
    for record in turn_records(env, "turn.moves")? {
        let Outcome::ZoneChange(m) = record.outcome else {
            continue;
        };
        if m.old == m.new || m.new != id && !env.cards_moved_with(m.new).contains(&id) {
            continue;
        }
        let origin = crate::triggers::dsl_zone(m.from.kind());
        let why = match record.instance.event() {
            GameEvent::ZoneChange { cause, .. } => Some(*cause),
            _ => None,
        };
        return Ok(from.is_none_or(|z| z == origin)
            && not_from.is_none_or(|z| z != origin)
            && cause.is_none_or(|c| {
                let named = match c {
                    PutCause::Discard => Why::Discard,
                    PutCause::Mill => Why::Mill,
                    PutCause::Sacrifice => Why::Sacrifice,
                    PutCause::Surveil => return surveilled(),
                };
                why == Some(named)
            }));
    }
    Ok(false)
}

// CR 400.7, 608.2h, 608.2i. Every actual move of this turn, also of objects that moved again.
fn zone_changes_this_turn(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    (from, to): (Option<Zone>, Option<Zone>),
    arrived: bool,
    condition: Option<&PredicateAST>,
    per: Option<fineprint_dsl::expr::HistoryPer>,
) -> Result<i64, InterpError> {
    use crate::zones::ZoneKind;
    let mut count = 0_i64;
    let mut players = BTreeMap::new();
    // CR 731.3a. One permanent leaves the battlefield, but each of its cards is put somewhere.
    let cards = arrived || from != Some(Zone::Battlefield);
    let moves = turn_records(env, "turn.moves")?.filter_map(|record| match record.outcome {
        crate::events::Outcome::ZoneChange(m) => Some(m),
        _ => None,
    });
    let moves = moves.flat_map(|m| {
        let others = if cards {
            env.cards_moved_with(m.new)
        } else {
            &[]
        };
        let to = crate::triggers::dsl_zone(m.to.kind());
        std::iter::once((m, to)).chain(others.iter().map(move |&new| {
            // A commander among the cards can have gone to another zone than the others.
            let to = known_view(env, new).map_or(to, |v| v.zone);
            (crate::zones::Moved { new, ..m }, to)
        }))
    });
    for (m, there) in moves {
        if m.old == m.new
            || from.is_some_and(|z| z != crate::triggers::dsl_zone(m.from.kind()))
            || to.is_some_and(|z| z != there)
        {
            continue;
        }
        if let Some(pred) = condition {
            let hidden = |zone| matches!(zone, Zone::Library | Zone::Hand);
            let view = if m.from.kind() == ZoneKind::Battlefield && !arrived {
                env.departed(m.old)
            } else if !hidden(there) {
                known_view(env, m.new)
            } else if !hidden(crate::triggers::dsl_zone(m.from.kind())) && !arrived {
                env.departed(m.old)
            } else {
                None
            };
            // Nobody may learn from a count what a card in a hidden place is.
            let Some(view) = view.filter(|v| !(v.zone == Zone::Exile && v.face_down)) else {
                continue;
            };
            if !eval_predicate_object(env, ctx, pred, &view)? {
                continue;
            }
        }
        if per == Some(fineprint_dsl::expr::HistoryPer::Power) {
            // CR 608.2h. As it last existed on the battlefield.
            let gone = (env.departed(m.old))
                .filter(|_| m.from.kind() == ZoneKind::Battlefield && !arrived);
            let power = gone.and_then(|view| view.power).unwrap_or(0);
            count = count.saturating_add(power);
            continue;
        }
        if per.is_some() {
            // CR 608.2i. Whose permanent it was, else whose card or token it is. No view of the
            // object in its new zone is needed for that, so nothing hidden is looked at.
            let left = m.from.kind() == ZoneKind::Battlefield && !arrived;
            let Some(view) = env.departed(m.old).or_else(|| known_view(env, m.new)) else {
                continue;
            };
            let player = if left { view.controller } else { None };
            let n: &mut i64 = players.entry(player.unwrap_or(view.owner)).or_default();
            *n = n.saturating_add(1);
        }
        count = count.saturating_add(1);
    }
    Ok(match per {
        None | Some(fineprint_dsl::expr::HistoryPer::Power) => count,
        Some(per) => greatest(env, ctx, per, &players),
    })
}

/// The greatest number of one of the players that `per` names.
fn greatest(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    per: fineprint_dsl::expr::HistoryPer,
    numbers: &BTreeMap<PlayerId, i64>,
) -> i64 {
    // The sum of the power isn't kept apart by player.
    if per == fineprint_dsl::expr::HistoryPer::Power {
        return numbers.values().fold(0, |sum, n| sum.saturating_add(*n));
    }
    numbers
        .iter()
        .filter(|(p, _)| env.opponents(**p, ctx.controller))
        .map(|(_, n)| *n)
        .max()
        .unwrap_or(0)
}

/// CR 608.2i. The first and the last turn whose damage `turns` asks for.
fn damage_turns(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    log: &crate::events::EventLog,
    turns: Option<fineprint_dsl::expr::DamageTurns>,
) -> (u64, u64) {
    use crate::events::GameEvent;
    use fineprint_dsl::expr::DamageTurns;
    let now = env.turn_number();
    match turns {
        None => (now, now),
        Some(DamageTurns::LastTurn) => match now.checked_sub(1) {
            Some(last) => (last, last),
            None => (now.saturating_add(1), now),
        },
        Some(DamageTurns::SinceYourLastTurn) => {
            // A batch that begins a turn holds the number of the turn in its outcome.
            let own = log
                .batches()
                .iter()
                .rev()
                .flat_map(|batch| batch.events.iter().rev())
                .find_map(|record| match (record.instance.event(), &record.outcome) {
                    (
                        GameEvent::TurnBegins { player },
                        crate::events::Outcome::TurnBegan { turn },
                    ) if *turn < now && !env.opponents(*player, ctx.controller) => Some(*turn),
                    _ => None,
                });
            (own.map_or(0, |turn| turn.saturating_add(1)), now)
        }
    }
}

// CR 120.1, 608.2i. The damage of these turns that the query describes.
fn damage_history(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    q: &fineprint_dsl::expr::DamageHistory,
) -> Result<i64, InterpError> {
    use crate::events::{DamageTarget, GameEvent, Outcome};
    use fineprint_dsl::expr::{DamageCount, DamagePer};
    let mut total = 0_i64;
    let mut sources: std::collections::BTreeMap<ObjectId, i64> = std::collections::BTreeMap::new();
    let mut recipients: std::collections::BTreeMap<DamageTarget, i64> =
        std::collections::BTreeMap::new();
    let mut pairs: std::collections::BTreeMap<(Option<ObjectId>, DamageTarget), i64> =
        std::collections::BTreeMap::new();
    let log = env
        .event_log()
        .ok_or_else(|| InterpError::UnboundVariable("turn.damage".into()))?;
    let (first, last) = damage_turns(env, ctx, log, q.turns);
    let records = log
        .batches()
        .iter()
        .rev()
        .skip_while(|batch| batch.turn > last)
        .take_while(|batch| batch.turn >= first)
        .flat_map(|batch| batch.events.iter().rev());
    for record in records {
        let GameEvent::Damage {
            source,
            source_controller,
            target,
            amount,
            combat,
        } = *record.instance.event()
        else {
            continue;
        };
        let n = match record.outcome {
            _ if !q.excess => amount,
            Outcome::ExcessDamage { excess } => excess,
            _ => 0,
        };
        if n <= 0 || q.combat.is_some_and(|expected| expected != combat) {
            continue;
        }
        if let Some(pred) = &q.source {
            let Some(mut view) = source.and_then(|id| known_view(env, id)) else {
                continue;
            };
            // Who controlled it as it dealt the damage.
            view.controller = source_controller.or(view.controller);
            if env.colorless_source(&view) {
                view.characteristics.colors = fineprint_dsl::card::ColorBitmask::NONE;
            }
            if !eval_predicate_object(env, ctx, pred, &view)? {
                continue;
            }
        }
        if let Some(pred) = &q.recipient {
            let holds = match target {
                DamageTarget::Player(p) => eval_predicate_player(env, ctx, pred, p)?,
                DamageTarget::Object(id) => match known_view(env, id) {
                    Some(view) => eval_predicate_object(env, ctx, pred, &view)?,
                    None => false,
                },
            };
            if !holds {
                continue;
            }
        }
        total = total.saturating_add(n);
        if let Some(id) = source {
            let sum = sources.entry(id).or_default();
            *sum = sum.saturating_add(n);
        }
        let sum = pairs.entry((source, target)).or_default();
        *sum = sum.saturating_add(n);
        let sum = recipients.entry(target).or_default();
        *sum = sum.saturating_add(n);
    }
    Ok(match (q.per, q.count) {
        (Some(DamagePer::Source), _) => sources.into_values().max().unwrap_or(0),
        (Some(DamagePer::Recipient), _) => recipients.into_values().max().unwrap_or(0),
        (Some(DamagePer::Pair), _) => pairs.into_values().max().unwrap_or(0),
        (None, Some(DamageCount::Sources)) => len_i64(sources.len()),
        (None, Some(DamageCount::Recipients)) => len_i64(recipients.len()),
        (None, None) => total,
    })
}

// CR 509.1g, 608.2i. The blocks of this turn, with both creatures as they were then.
fn block_pair(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    id: ObjectId,
    pairs: &[(ObjectView, ObjectView)],
    (role, with): (fineprint_dsl::expr::BlockRole, Option<&PredicateAST>),
) -> Result<bool, InterpError> {
    use fineprint_dsl::expr::BlockRole;
    for (attacker, blocker) in pairs {
        for (own, other, part) in [
            (blocker, attacker, BlockRole::Blocked),
            (attacker, blocker, BlockRole::BlockedBy),
        ] {
            if own.id == id
                && (role == BlockRole::Either || role == part)
                && match with {
                    Some(pred) => eval_predicate_object(env, ctx, pred, other)?,
                    None => true,
                }
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The number of the turn that `player` or their team began last, the current one included.
fn latest_turn_of(env: &dyn InterpEnv, player: PlayerId) -> Option<u64> {
    use crate::events::{GameEvent, Outcome};
    let batches = env.event_log()?.batches().iter().rev();
    batches
        .flat_map(|batch| batch.events.iter().rev())
        .find_map(|record| match (record.instance.event(), &record.outcome) {
            (GameEvent::TurnBegins { player: whose }, Outcome::TurnBegan { turn })
                if !env.opponents(*whose, player) =>
            {
                Some(*turn)
            }
            _ => None,
        })
}

/// CR 121.1. The player who drew this turn the card that is the object `id`, or that was cast as it.
fn drawn_by(env: &dyn InterpEnv, id: ObjectId) -> Option<PlayerId> {
    use crate::events::{GameEvent, Outcome};
    let turn = env.turn_number();
    let mut id = id;
    let batches = env.event_log()?.batches().iter().rev();
    for record in batches
        .take_while(|batch| batch.turn == turn)
        .flat_map(|batch| batch.events.iter().rev())
    {
        let Outcome::ZoneChange(moved) = record.outcome else {
            continue;
        };
        if moved.new != id {
            continue;
        }
        if let GameEvent::Draw { player } = record.instance.event() {
            return Some(*player);
        }
        if moved.to != crate::zones::ZoneId::Stack {
            return None;
        }
        id = moved.old;
    }
    None
}

/// The key under which a number is kept for the player bound to the variable at the end of `key`,
/// as in `paid.$payer`. `None` for a key that doesn't end in a variable for one player.
pub(crate) fn key_of_player(ctx: &EvalContext, key: &str) -> Option<String> {
    let (start, _) = key.rsplit_once(".$")?;
    if start.ends_with(".received") || start == "resolution.number" {
        return None;
    }
    match ctx.bindings.get(&key[start.len() + 1..])?.as_slice() {
        [Referent::Player(p)] => Some(format!("{start}.player.{}", p.get())),
        _ => None,
    }
}

/// The variable that is bound while the tested objects are looked at as sources of damage.
pub(crate) const AS_SOURCE: &str = "$damage.source";

/// The bits of the colors that `view` has for a test in `ctx`.
fn color_bits(env: &dyn InterpEnv, ctx: &EvalContext, view: &ObjectView) -> u8 {
    let bits = view.characteristics.colors.bits();
    if bits != 0 && ctx.bindings.contains_key(AS_SOURCE) && env.colorless_source(view) {
        return 0;
    }
    bits
}

/// The end of a link that holds other cards for each player: a permission reads the cards of the
/// player who would use it.
pub(crate) const OF_PERMITTED: &str = ".$permitted";

/// CR 702.5a. Whether the keyword lets the Aura enchant only objects of the card type `kind`.
fn enchants(k: &fineprint_dsl::ability::KeywordInstanceAST, kind: &str) -> bool {
    fn asks(p: &PredicateAST, kind: &str) -> bool {
        match p {
            PredicateAST::And(all) => all.iter().any(|p| asks(p, kind)),
            PredicateAST::Or(any) => any.iter().all(|p| asks(p, kind)),
            PredicateAST::IsCreature => kind == "Creature",
            PredicateAST::IsLand => kind == "Land",
            PredicateAST::HasCardType {
                value: fineprint_dsl::expr::WordRef::Name(name),
            } => name == kind,
            _ => false,
        }
    }
    if !k.keyword.eq_ignore_ascii_case("ENCHANT") {
        return false;
    }
    let k = crate::keywords::normalized(k);
    k.params
        .as_ref()
        .and_then(|p| p.get("object"))
        .is_some_and(|object| {
            matches!(serde_json::from_value(object.clone()), Ok(ObjectSelectorAST::Filter(f))
            if f.predicate.as_deref().is_some_and(|p| asks(p, kind)))
        })
}

/// The designation of an object that shares a color with the spell cast last this turn.
pub(crate) const COLOR_OF_LAST_SPELL: &str = "SHARES_COLOR_WITH_LAST_SPELL_THIS_TURN";

/// The designation of an object without a name.
pub(crate) const NAMELESS: &str = "NAMELESS";
/// The memory key with the mana value of the card that the source discovered last (CR 701.57c).
pub(crate) const DISCOVERED: &str = "discovered.manaValue";

/// `resolution.countersPut.<kind>.$<variable>`: the counters of that kind that this effect has put on
/// the objects of the variable.
pub(crate) const COUNTERS_PUT: &str = "resolution.countersPut.";

/// The start of the keys under which an object keeps the greatest number that it noted this turn.
pub(crate) const GREATEST_THIS_TURN: &str = "turn.greatest.";

/// The designation of an object that was turned face up this turn.
pub(crate) const TURNED_FACE_UP: &str = "TURNED_FACE_UP_THIS_TURN";

/// The start of the memory key for how often a player rolled a certain number this turn.
pub(crate) const ROLLED: &str = "controller.rolledThisTurn.";

/// The memory key for how many spells and abilities made a player guess or make piles this turn.
pub(crate) const PILES_AND_GUESSES: &str = "game.causesOfPilesAndGuessesThisTurn";

/// The start of the memory key for how many counters of a kind were removed this turn from the
/// permanents that a player controlled then.
pub(crate) const COUNTERS_REMOVED: &str = "controller.countersRemovedThisTurn.";

/// CR 706.3. The number that `key` asks for, if it starts with [`ROLLED`].
pub(crate) fn rolled_result(key: &str) -> Option<i64> {
    let digits = key.strip_prefix(ROLLED)?;
    let n: i64 = digits.parse().ok()?;
    (n > 0 && digits == n.to_string()).then_some(n)
}

/// The mark of a view that lists only some abilities of an object that has any.
pub(crate) const HAS_ABILITIES: &str = "HAS_ABILITIES";

/// The mark on an object, shown without the bodies of its abilities, that has one of `kind`.
pub(crate) fn ability_mark(kind: AbilityKindWanted) -> &'static str {
    match kind {
        AbilityKindWanted::Mana => "HAS_MANA_ABILITY",
        AbilityKindWanted::NonmanaActivated => "HAS_NONMANA_ACTIVATED_ABILITY",
        AbilityKindWanted::Exhaust => "HAS_EXHAUST_ABILITY",
        AbilityKindWanted::TapCost => "HAS_TAP_COST_ABILITY",
    }
}

/// CR 602.1, 605.1. Whether `a` is an ability of `kind`, or a keyword that stands for one.
pub(crate) fn is_of_kind(a: &AbilityAST, kind: AbilityKindWanted) -> bool {
    match a {
        AbilityAST::Keyword(k) if kind == AbilityKindWanted::Exhaust => k.keyword == "EXHAUST",
        AbilityAST::Keyword(k) => crate::keywords::ALL_KEYWORDS.expand(k).is_ok_and(|e| {
            e.abilities
                .iter()
                .any(|a| !matches!(a, AbilityAST::Keyword(_)) && is_of_kind(a, kind))
        }),
        _ => {
            let activated = matches!(a, AbilityAST::Activated(_));
            let mana = a.base().is_mana_ability == Some(true);
            match kind {
                AbilityKindWanted::Mana => mana,
                AbilityKindWanted::NonmanaActivated => activated && !mana,
                AbilityKindWanted::Exhaust => {
                    activated && a.base().ability_word.as_deref() == Some("Exhaust")
                }
                AbilityKindWanted::TapCost => {
                    use fineprint_dsl::ability::CostAST;
                    fn taps(cost: &[CostAST]) -> bool {
                        cost.iter().any(|c| match c {
                            CostAST::TapSource => true,
                            CostAST::Composite { costs } => taps(costs),
                            _ => false,
                        })
                    }
                    matches!(a, AbilityAST::Activated(a) if taps(&a.cost))
                }
            }
        }
    }
}

/// CR 208.1, 208.3. `value`, the other side of a test of power or toughness, for the tested object
/// itself: a number of `AFFECTED` is that object's own. `None` if it has no such number.
fn of_candidate<'a>(
    env: &dyn InterpEnv,
    value: &'a ValueExpressionAST,
    s: &ObjectView,
) -> Option<std::borrow::Cow<'a, ValueExpressionAST>> {
    use std::borrow::Cow;
    Some(match value {
        ValueExpressionAST::Attr {
            reference: ReferenceAST::Affected,
            attr,
        } => Cow::Owned(ValueExpressionAST::Literal(match attr {
            ObjectAttr::Power => s.power?,
            ObjectAttr::Toughness => s.toughness?,
            ObjectAttr::BasePower => base_size(env, s).0?,
            ObjectAttr::BaseToughness => base_size(env, s).1?,
            ObjectAttr::ManaValue => s.mana_value,
            ObjectAttr::Counters(kind) => counters_of_kind(&s.counters, kind),
            _ => return None,
        })),
        ValueExpressionAST::Math { op, lhs, rhs } => {
            match (of_candidate(env, lhs, s)?, of_candidate(env, rhs, s)?) {
                (Cow::Borrowed(_), Cow::Borrowed(_)) => Cow::Borrowed(value),
                (lhs, rhs) => Cow::Owned(ValueExpressionAST::Math {
                    op: *op,
                    lhs: Box::new(lhs.into_owned()),
                    rhs: Box::new(rhs.into_owned()),
                }),
            }
        }
        _ => Cow::Borrowed(value),
    })
}

/// Whether a filter counts what the controller of the tested object owns or controls.
fn names_affected(selector: &ObjectSelectorAST) -> bool {
    fn holds(p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(parts) | PredicateAST::Or(parts) => parts.iter().any(holds),
            PredicateAST::ControlledBy { player } | PredicateAST::OwnedBy { player } => matches!(
                player,
                PlayerSelectorAST::Ref(ReferenceAST::ControllerOf { of })
                    if **of == ReferenceAST::Affected
            ),
            _ => false,
        }
    }
    matches!(selector, ObjectSelectorAST::Filter(f) if f.predicate.as_deref().is_some_and(holds))
}

fn eval_pred(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    p: &PredicateAST,
    subject: Subject<'_>,
) -> Result<bool, InterpError> {
    // Object-only tests: false for a player subject.
    let obj = |f: &dyn Fn(&ObjectView) -> bool| match subject {
        Subject::Object(s) => f(s),
        Subject::Player(_) => false,
    };
    Ok(match p {
        PredicateAST::And(children) => {
            for c in children {
                if !eval_pred(env, ctx, c, subject)? {
                    return Ok(false);
                }
            }
            true
        }
        PredicateAST::Or(children) => {
            for c in children {
                if eval_pred(env, ctx, c, subject)? {
                    return Ok(true);
                }
            }
            false
        }
        PredicateAST::Not(c) => !eval_pred(env, ctx, c, subject)?,
        PredicateAST::IsCreature => obj(&|s| s.characteristics.card_types.contains("Creature")),
        PredicateAST::IsLand => obj(&|s| s.characteristics.card_types.contains("Land")),
        // CR 110.1
        PredicateAST::IsPermanent => obj(&|s| s.zone == Zone::Battlefield),
        PredicateAST::IsPlayer => matches!(subject, Subject::Player(_)),
        PredicateAST::IsCardOrToken => {
            obj(&|s| s.zone != Zone::Command || !s.characteristics.emblem_profile())
        }
        PredicateAST::IsToken => obj(&|s| s.is_token),
        // The layers show an object without the bodies of its abilities and mark that it has some.
        PredicateAST::NoAbilities => obj(&|s| {
            s.characteristics.abilities.is_empty() && !s.designations.contains(HAS_ABILITIES)
        }),
        PredicateAST::IsColorless => obj(&|s| color_bits(env, ctx, s) == 0),
        PredicateAST::IsDoubleFaced => obj(&|s| !s.face_down && env.is_double_faced(s.id)),
        PredicateAST::HasAbility { kind } => obj(&|s| {
            s.designations.contains(ability_mark(*kind))
                || s.characteristics
                    .abilities
                    .iter()
                    .any(|a| is_of_kind(a, *kind))
        }),
        // CR 106.7.
        PredicateAST::CouldProduce { mana } => {
            obj(&|s| s.zone == Zone::Battlefield && env.could_produce(s.id, &mana.to_string()))
        }
        // CR 115.10. The spell or ability is one of the stack, so nothing else names a target.
        PredicateAST::CouldBeTargetOf { reference } => {
            let Subject::Object(candidate) = subject else {
                return Ok(false);
            };
            information_sources(env, ctx, reference)?.into_iter().any(
                |r| matches!(r, Referent::Object(spell) if env.could_target(spell, candidate.id)),
            )
        }
        PredicateAST::Targets { matches, only, of } => {
            let named;
            let spell = match (of, subject) {
                (None, Subject::Object(spell)) => spell.id,
                (None, Subject::Player(_)) => return Ok(false),
                // CR 113.9. An ability on the stack has no characteristics of an object.
                (Some(reference), _) => {
                    let found = resolve_reference(env, ctx, reference)?;
                    let gone = found.ignored.into_iter().filter_map(|i| match i {
                        Ignored::Gone(item) => Some(item),
                        _ => None,
                    });
                    named = found.items.into_iter().chain(gone).collect::<Vec<_>>();
                    match named.as_slice() {
                        [Referent::Object(id)] => *id,
                        _ => return Ok(false),
                    }
                }
            };
            let mut all = env.targets_on_stack(spell).into_iter();
            if let (true, Some(first)) = (*only, all.next())
                && all.any(|other| other != first)
            {
                return Ok(false);
            }
            for target in env.targets_on_stack(spell) {
                let holds = match target {
                    Referent::Player(p) => eval_predicate_player(env, ctx, matches, p)?,
                    Referent::Object(id) => match view_of(env, id) {
                        Some(view) => eval_predicate_object(env, ctx, matches, &view)?,
                        None => false,
                    },
                };
                if holds {
                    return Ok(true);
                }
            }
            false
        }
        // CR 115.1, 113.7a. The source of an ability that has left keeps its last information.
        PredicateAST::TargetedBy { matches } => {
            let Subject::Object(target) = subject else {
                return Ok(false);
            };
            for source in env.abilities_targeting(target.id) {
                if let Some(view) = view_of(env, source)
                    && eval_predicate_object(env, ctx, matches, &view)?
                {
                    return Ok(true);
                }
            }
            false
        }
        // CR 109.5. A card without a controller has none to test.
        PredicateAST::ControllerMatches { matches } => match subject {
            // CR 108.4a. A card that has no controller is asked for its owner instead.
            Subject::Object(s) => {
                eval_predicate_player(env, ctx, matches, s.controller.unwrap_or(s.owner))?
            }
            Subject::Player(_) => false,
        },
        PredicateAST::HasAdventure => obj(&|s| !s.face_down && env.has_adventure(s.id)),
        PredicateAST::IsMulticolored => obj(&|s| color_bits(env, ctx, s).count_ones() >= 2),
        // The environment supplies the status flags. FaceUp is simply "not face down": it is true
        // for any object without that flag. Tapped and Untapped hold only on the battlefield:
        // cards in any other zone are neither tapped nor untapped (CR 110.5d).
        // CR 110.5, 110.5b
        PredicateAST::FaceUp => obj(&|s| !s.face_down),
        // CR 110.5, 110.5b
        PredicateAST::FaceDown => obj(&|s| s.face_down),
        // CR 110.5, 110.5d, 701.26a, 701.26b
        PredicateAST::Tapped => obj(&|s| s.zone == Zone::Battlefield && s.tapped),
        // CR 110.5, 110.5d, 701.26a, 701.26b
        PredicateAST::Untapped => obj(&|s| s.zone == Zone::Battlefield && !s.tapped),
        // CR 508.1k, 506.4
        PredicateAST::Attacking => obj(&|s| s.attacking),
        // CR 509.1g, 506.4
        PredicateAST::Blocking => obj(&|s| s.blocking),
        PredicateAST::Blocked => obj(&|s| env.blocked(s.id)),
        PredicateAST::Unblocked => obj(&|s| env.unblocked(s.id)),
        PredicateAST::Blocks { reference } | PredicateAST::BlockedBy { reference } => match subject
        {
            Subject::Object(candidate) => resolve_reference(env, ctx, reference)?
                .items
                .into_iter()
                .any(|other| {
                    let Referent::Object(other) = other else {
                        return false;
                    };
                    if matches!(p, PredicateAST::Blocks { .. }) {
                        env.blocks(candidate.id, other)
                    } else {
                        env.blocks(other, candidate.id)
                    }
                }),
            Subject::Player(_) => false,
        },
        PredicateAST::EnteredThisTurn => obj(&|s| s.entered_this_turn),
        PredicateAST::EnteredSinceYourLastTurn => {
            let log = env
                .event_log()
                .ok_or_else(|| InterpError::UnboundVariable("turn.entered".into()))?;
            let since = fineprint_dsl::expr::DamageTurns::SinceYourLastTurn;
            let (first, _) = damage_turns(env, ctx, log, Some(since));
            obj(&|s| env.entered_turn(s.id).is_some_and(|turn| turn >= first))
        }
        PredicateAST::DamageThisTurn { role, combat } => {
            use crate::events::DamageTarget;
            let candidate = match subject {
                Subject::Object(s) => DamageTarget::Object(s.id),
                Subject::Player(p) => DamageTarget::Player(p),
            };
            damage_this_turn(env, ctx, candidate, role, *combat)?
        }
        PredicateAST::PutIntoZoneThisTurn {
            from,
            not_from,
            cause,
            this_combat,
        } => match subject {
            Subject::Object(s) => {
                put_this_turn(env, s.id, *from, *not_from, *cause)?
                    && (!this_combat || moved_this_combat(env, s.id)?)
            }
            Subject::Player(_) => false,
        },
        PredicateAST::BlockPairThisTurn {
            role,
            with,
            this_combat,
        } => match subject {
            Subject::Object(s) => {
                let pairs = env.block_pairs_this_turn();
                let first = if *this_combat {
                    env.block_pairs_before_combat()
                } else {
                    0
                };
                let pairs = pairs.get(first..).unwrap_or_default();
                block_pair(env, ctx, s.id, pairs, (*role, with.as_deref()))?
            }
            Subject::Player(_) => false,
        },
        // CR 508.1b.
        PredicateAST::AttackedBy {
            reference,
            last_combat,
        } => {
            let (Subject::Player(player), Some(record)) = (subject, env.chronicle()) else {
                return Ok(false);
            };
            information_sources(env, ctx, reference)?
                .into_iter()
                .filter_map(|r| match r {
                    Referent::Object(id) => Some(id),
                    Referent::Player(_) => None,
                })
                .any(|id| {
                    if *last_combat {
                        let last = record.last_combat.get(&ctx.controller);
                        last.is_some_and(|all| all.contains(&(id, Some(player))))
                    } else {
                        let mut all = record.attacks_now.iter();
                        all.any(|(who, _, to)| *who == id && *to == (player, false))
                    }
                })
        }
        // CR 608.2h, 400.7.
        PredicateAST::WasAttachedTo { reference } => {
            let Subject::Object(s) = subject else {
                return Ok(false);
            };
            let mut was = s.id;
            if s.zone != Zone::Battlefield {
                let moved = turn_records(env, "WAS_ATTACHED_TO")?.find_map(|record| {
                    match record.outcome {
                        crate::events::Outcome::ZoneChange(m) if m.new == s.id => Some(m.old),
                        _ => None,
                    }
                });
                was = moved.unwrap_or(was);
            }
            information_sources(env, ctx, reference)?
                .into_iter()
                .any(|r| match r {
                    Referent::Object(host) if env.object(host).is_none() => {
                        env.last_attachments(host).contains(&was)
                    }
                    host => env.attached_to(was) == Some(host),
                })
        }
        PredicateAST::HadAttached { matches } => {
            let Subject::Object(host) = subject else {
                return Ok(false);
            };
            let held = if env.object(host.id).is_some() {
                let mut all = env.objects_in(Zone::Battlefield);
                all.retain(|&id| env.attached_to(id) == Some(Referent::Object(host.id)));
                all
            } else {
                env.last_attachments(host.id)
            };
            for view in held.into_iter().filter_map(|id| known_view(env, id)) {
                if eval_predicate_object(env, ctx, matches, &view)? {
                    return Ok(true);
                }
            }
            false
        }
        // CR 120.1, 608.2i.
        PredicateAST::DamagedThisGame {
            by,
            combat,
            this_turn,
        } => {
            use crate::events::{DamageTarget, GameEvent};
            let candidate = match subject {
                Subject::Object(s) => DamageTarget::Object(s.id),
                Subject::Player(p) => DamageTarget::Player(p),
            };
            let log = env
                .event_log()
                .ok_or_else(|| InterpError::UnboundVariable("DAMAGED_THIS_GAME".into()))?;
            let turn = env.turn_number();
            let sources: BTreeSet<ObjectId> = log
                .batches()
                .iter()
                .filter(|batch| !this_turn || batch.turn == turn)
                .flat_map(|batch| &batch.events)
                .filter_map(|record| match *record.instance.event() {
                    GameEvent::Damage {
                        source: Some(source),
                        target,
                        amount,
                        combat: kind,
                        ..
                    } if amount > 0
                        && target == candidate
                        && combat.is_none_or(|wanted| wanted == kind) =>
                    {
                        Some(source)
                    }
                    _ => None,
                })
                .collect();
            // CR 608.2h. A certain object stays that object, also once it has gone.
            if let PredicateAST::SameAs { reference } = &**by {
                let named = information_sources(env, ctx, reference)?;
                return Ok(named
                    .iter()
                    .any(|r| matches!(r, Referent::Object(id) if sources.contains(id))));
            }
            for view in sources.into_iter().filter_map(|id| known_view(env, id)) {
                if eval_predicate_object(env, ctx, by, &view)? {
                    return Ok(true);
                }
            }
            false
        }
        PredicateAST::HasAbilityId { id } => obj(&|s| {
            let mut abilities = s.characteristics.abilities.iter();
            abilities.any(|a| a.base().ability_id == *id)
        }),
        PredicateAST::CrewedThisTurn { reference } => match (subject, env.chronicle()) {
            (Subject::Object(s), Some(record)) => information_sources(env, ctx, reference)?
                .iter()
                .any(|r| matches!(r, Referent::Object(id) if record.crewed.contains(&(*id, s.id)))),
            _ => false,
        },
        PredicateAST::CountersPutThisTurn { kind, by } => {
            let by = match by {
                Some(by) => Some(players_of(env, ctx, by)?),
                None => None,
            };
            match (subject, env.chronicle()) {
                (Subject::Object(s), Some(record)) => {
                    record.counters_on(s.id, kind.as_deref(), by.as_deref()) > 0
                }
                _ => false,
            }
        }
        // CR 508.1b. Attacking a permanent that the player controls or protects doesn't count.
        PredicateAST::AttackedLastTurn { defender } => {
            let who = players_of(env, ctx, defender)?;
            match (subject, env.chronicle()) {
                (Subject::Player(p), Some(record)) => record.attacks.get(&p).is_some_and(|all| {
                    all.iter()
                        .any(|(_, to)| to.is_some_and(|to| who.contains(&to)))
                }),
                _ => false,
            }
        }
        // CR 508.1b, 608.2i. As it was declared, whatever happened to the creature since.
        PredicateAST::AttackedThisTurn {
            defender,
            luminaries,
        } => {
            let who = players_of(env, ctx, defender)?;
            env.chronicle().is_some_and(|record| {
                record.attacks_now.iter().any(|(id, by, (to, indirect))| {
                    who.contains(to)
                        && (*luminaries || !*indirect)
                        && match subject {
                            Subject::Object(s) => s.id == *id,
                            Subject::Player(p) => p == *by,
                        }
                })
            })
        }
        // CR 303.4, 702.5.
        PredicateAST::CouldBeEnchantedBy { reference } => {
            let candidate = match subject {
                Subject::Object(s) => Referent::Object(s.id),
                Subject::Player(p) => Referent::Player(p),
            };
            // CR 400.7f. An Aura that left with what it enchanted is the card in the graveyard.
            let card = (ctx.bindings.get(AURA_CARD))
                .filter(|_| *reference == ReferenceAST::SelfRef)
                .cloned();
            let auras = match card {
                Some(card) => card,
                None => information_sources(env, ctx, reference)?,
            };
            auras
                .into_iter()
                .any(|r| matches!(r, Referent::Object(aura) if env.could_enchant(aura, candidate)))
        }
        PredicateAST::ControlledSinceTurnBegan => obj(&|s| env.controlled_since_turn_began(s.id)),
        // CR 302.6. The turn that is now, or the last one that the player began before it.
        PredicateAST::ControlledSinceYourTurnBegan => {
            let turn = latest_turn_of(env, ctx.controller);
            obj(&|s| turn.is_some_and(|turn| env.controlled_since_turn(s.id, turn)))
        }
        // CR 310.9.
        PredicateAST::ProtectedBy { player } => {
            let who = players_of(env, ctx, player)?;
            obj(&|s| {
                s.zone == Zone::Battlefield
                    && s.characteristics.card_types.contains("Battle")
                    && env.battle_protector(s.id).is_some_and(|p| who.contains(&p))
            })
        }
        PredicateAST::HasMost { value } => {
            let Subject::Player(player) = subject else {
                return Ok(false);
            };
            let number = |p: PlayerId| {
                let mut own = ctx.clone();
                let tested = vec![Referent::Player(p)];
                own.bindings
                    .insert(super::resolve::AFFECTED_PLAYER.into(), tested);
                eval_value(env, &own, value)
            };
            let most = number(player)?;
            for other in env.players() {
                if other != player && number(other)? >= most {
                    return Ok(false);
                }
            }
            true
        }
        // CR 702.5a.
        PredicateAST::Enchants { value } => {
            let kind = resolve_word(env, ctx, value)?;
            obj(&|s| {
                let mut abilities = s.characteristics.abilities.iter();
                abilities.any(|a| matches!(a, AbilityAST::Keyword(k) if enchants(k, &kind)))
            })
        }
        // CR 702.22c.
        PredicateAST::BandedWith { reference } => {
            let Subject::Object(s) = subject else {
                return Ok(false);
            };
            let band = env.banded_with(s.id);
            information_sources(env, ctx, reference)?
                .iter()
                .any(|r| matches!(r, Referent::Object(id) if band.contains(id)))
        }
        // CR 702.95b.
        PredicateAST::PairedWith { reference } => {
            let Subject::Object(s) = subject else {
                return Ok(false);
            };
            let Some(other) = env.partner_of(s.id) else {
                return Ok(false);
            };
            information_sources(env, ctx, reference)?.contains(&Referent::Object(other))
        }
        // CR 702.110b.
        PredicateAST::ExploitedBy { reference } => match (subject, env.chronicle()) {
            (Subject::Object(s), Some(record)) => information_sources(env, ctx, reference)?
                .iter()
                .any(|r| matches!(r, Referent::Object(id) if record.exploited.contains(&(*id, s.id)))),
            _ => false,
        },
        // CR 608.2h.
        PredicateAST::ExiledBy { player, by_ability } => {
            let who = players_of(env, ctx, player)?;
            obj(&|s| {
                let by = env.chronicle().and_then(|record| record.exilers.get(&s.id));
                by.is_some_and(|(p, ability)| who.contains(p) && (*ability || !by_ability))
            })
        }
        PredicateAST::DrawnThisTurn { player } => {
            let who = players_of(env, ctx, player)?;
            obj(&|s| drawn_by(env, s.id).is_some_and(|p| who.contains(&p)))
        }
        // CR 601.2a, 400.7d.
        PredicateAST::CastFromZone { zone, player } => match subject {
            Subject::Object(s) => match env.spell_origin(s.id) {
                Some(origin) if crate::triggers::dsl_zone(origin.kind()) == *zone => match player {
                    Some(sel) => {
                        let who = resolve_players(env, ctx, sel)?.items;
                        origin.owner().is_some_and(|p| who.contains(&p))
                    }
                    None => true,
                },
                _ => false,
            },
            Subject::Player(_) => false,
        },
        PredicateAST::WasCast => obj(&|s| s.was_cast),
        PredicateAST::HasManaSymbol { symbol } => obj(&|s| {
            s.characteristics
                .mana_cost
                .as_ref()
                .is_some_and(|cost| cost.symbols().contains(symbol))
        }),
        PredicateAST::HasNameIn { names } => obj(&|s| {
            s.characteristics.names.iter().any(|n| names.contains(n))
                // Only a card in a graveyard can count as named something else.
                || s.zone == Zone::Graveyard
                    && ctx.source.is_some_and(|source| {
                        names.iter().any(|n| env.counts_as_named(source, s.id, n))
                    })
        }),
        PredicateAST::HasName { value }
        | PredicateAST::HasCardType { value }
        | PredicateAST::HasSubtype { value }
        | PredicateAST::HasSupertype { value } => match subject {
            Subject::Object(s) => {
                let word = resolve_word(env, ctx, value)?;
                let set = match p {
                    PredicateAST::HasName { .. } => &s.characteristics.names,
                    PredicateAST::HasCardType { .. } => &s.characteristics.card_types,
                    PredicateAST::HasSubtype { .. } => &s.characteristics.subtypes,
                    _ => &s.characteristics.supertypes,
                };
                set.contains(&word)
                    || matches!(p, PredicateAST::HasName { .. })
                        && ctx
                            .source
                            .is_some_and(|source| env.counts_as_named(source, s.id, &word))
            }
            Subject::Player(_) => false,
        },
        PredicateAST::HasColor { value } => match subject {
            Subject::Object(s) => {
                let word = resolve_word(env, ctx, value)?;
                color_bit(&word).is_some_and(|bit| color_bits(env, ctx, s) & bit != 0)
            }
            Subject::Player(_) => false,
        },
        PredicateAST::HasKeyword { keyword } => obj(&|s| {
            s.keywords.contains(keyword)
                || crate::keywords::basic_walk(keyword).is_some_and(|land| {
                    s.characteristics.abilities.iter().any(|a| matches!(a,
                        fineprint_dsl::ability::AbilityAST::Keyword(k) if crate::keywords::single_walk(k)==Some(land)))
                })
        }),
        PredicateAST::HasDesignation { kind }
            if matches!(
                kind.as_str(),
                "EQUIPPED" | "ENCHANTED" | "MODIFIED" | "OTHER_AURA"
            ) =>
        {
            if let Subject::Object(s) = subject {
                if s.zone == Zone::Battlefield && env.object(s.id).is_none() {
                    // CR 608.2h, 700.9. As it last existed.
                    if let Some(attached) = &s.last_attached {
                        return Ok((kind == "MODIFIED" && s.counters.values().any(|&n| n > 0))
                            || attached.iter().any(
                                |&(item, (equipment, aura, player))| match kind.as_str() {
                                    "EQUIPPED" => equipment,
                                    "ENCHANTED" => aura,
                                    "OTHER_AURA" => aura && Some(item) != ctx.source,
                                    _ => equipment || (aura && player == s.controller),
                                },
                            ));
                    }
                    // A departed object's attachment graph is unavailable.
                    // Undefined is distinct from a negative (even under NOT).
                    return Err(InterpError::UnboundVariable(kind.clone()));
                }
                attached_state(env, s, kind, ctx.source)
            } else {
                false
            }
        }
        // CR 122.1. Read the actual subject (including LKI), not a current
        // object with the same physical card identity.
        PredicateAST::HasDesignation { kind } if kind == "HAS_COUNTERS" => {
            obj(&|s| s.counters.values().any(|&n| n > 0))
        }
        // CR 105.2, 601.2i. As the last spell of the turn was cast, whoever cast it.
        PredicateAST::HasDesignation { kind } if kind == COLOR_OF_LAST_SPELL => {
            let last = env.spells_cast_this_turn().pop();
            obj(&|s| {
                last.as_ref().is_some_and(|(_, spell)| {
                    spell.id != s.id
                        && spell.characteristics.colors.bits() & s.characteristics.colors.bits() != 0
                })
            })
        }
        // CR 201.2. An object without a name.
        PredicateAST::HasDesignation { kind } if kind == NAMELESS => {
            obj(&|s| s.characteristics.names.is_empty())
        }
        PredicateAST::HasDesignation { kind } if kind == TURNED_FACE_UP => {
            use crate::events::GameEvent;
            let Subject::Object(s) = subject else {
                return Ok(false);
            };
            turn_records(env, TURNED_FACE_UP)?.any(|record| {
                matches!(record.instance.event(), GameEvent::TurnFaceUp { object } if *object == s.id)
            })
        }
        // CR 701.15b. Goaded by anybody, or as it last was.
        PredicateAST::HasDesignation { kind } if kind == "GOADED" => {
            obj(&|s| s.designations.iter().any(|d| d.starts_with("goadedBy")) || env.goaded(s.id))
        }
        PredicateAST::HasDesignation { kind } => {
            match super::past_facts::past_fact(env, ctx, kind, subject)? {
                Some(fact) => fact,
                None => match subject {
                    Subject::Object(s) => s.designations.contains(kind),
                    Subject::Player(p) => holds_designation(env, p, kind),
                },
            }
        }
        PredicateAST::HasCounter { kind, compare: c } => match subject {
            Subject::Object(s) => {
                let n = ctx
                    .counter_kind(kind)
                    .and_then(|kind| s.counters.get(kind))
                    .copied()
                    .unwrap_or(0);
                match c {
                    None => n >= 1,
                    Some((cmp, v)) => compare(*cmp, n, eval_value(env, ctx, v)?),
                }
            }
            Subject::Player(_) => false,
        },
        // CR 508.1b, 508.4. A defending player may control a Luminary
        // under attack or protect a Battle without being attacked directly.
        PredicateAST::AttackingPlayer { player } | PredicateAST::AttackingLuminary { player } => {
            let who = resolve_players(env, ctx, player)?.items;
            obj(&|s| {
                s.attacking
                    && match (p, env.attack_target(s.id)) {
                        (PredicateAST::AttackingPlayer { .. }, Some(Referent::Player(id))) => {
                            who.contains(&id)
                        }
                        (PredicateAST::AttackingLuminary { .. }, Some(Referent::Object(id))) => {
                            env.object(id).is_some_and(|target| {
                                target.characteristics.card_types.contains("Luminary")
                                    && target.controller.is_some_and(|c| who.contains(&c))
                            })
                        }
                        _ => false,
                    }
            })
        }
        PredicateAST::ControlledBy { player } => match subject {
            Subject::Object(s) => {
                let who = resolve_players(env, ctx, player)?.items;
                s.controller.is_some_and(|c| who.contains(&c))
            }
            Subject::Player(_) => false,
        },
        PredicateAST::OwnedBy { player } => match subject {
            Subject::Object(s) => resolve_players(env, ctx, player)?.items.contains(&s.owner),
            Subject::Player(_) => false,
        },
        PredicateAST::ZonePosition { cmp, value } => match subject {
            Subject::Object(s) if matches!(s.zone, Zone::Library | Zone::Graveyard) => compare(
                *cmp,
                i64::from(s.zone_position),
                eval_value(env, ctx, value)?,
            ),
            _ => false,
        },
        PredicateAST::ManaValue { cmp, value } => match subject {
            Subject::Object(s) => {
                // "Less than or equal to the number of cards in its controller's graveyard".
                let tested = super::resolve::AFFECTED_PLAYER;
                if let ValueExpressionAST::Count(selector) = value.as_ref()
                    && !ctx.bindings.contains_key(tested)
                    && names_affected(selector)
                {
                    let mut own = ctx.clone();
                    own.bindings
                        .insert(tested.into(), vec![Referent::Object(s.id)]);
                    compare(*cmp, s.mana_value, eval_value(env, &own, value)?)
                } else {
                    compare(*cmp, s.mana_value, eval_value(env, ctx, value)?)
                }
            }
            Subject::Player(_) => false,
        },
        PredicateAST::Power { cmp, value }
        | PredicateAST::Toughness { cmp, value }
        | PredicateAST::BasePower { cmp, value }
        | PredicateAST::BaseToughness { cmp, value } => match subject {
            Subject::Object(s) => {
                let Some(value) = of_candidate(env, value, s) else {
                    return Ok(false);
                };
                let rhs = eval_value(env, ctx, &value)?;
                let own = match p {
                    PredicateAST::Power { .. } => s.power,
                    PredicateAST::Toughness { .. } => s.toughness,
                    PredicateAST::BasePower { .. } => base_size(env, s).0,
                    _ => base_size(env, s).1,
                };
                own.is_some_and(|n| compare(*cmp, n, rhs))
            }
            Subject::Player(_) => false,
        },
        PredicateAST::Shares { attr, with } => {
            let sources = information_sources(env, ctx, with)?;
            match (subject, sources.as_slice()) {
                (Subject::Object(candidate), [Referent::Object(id)]) => {
                    reference_view(env, ctx, matches!(with, ReferenceAST::SourceLki), *id)
                        .is_some_and(|other| shares(candidate, &other, *attr))
                }
                _ => false,
            }
        }
        // CR 201.2. The subject itself is no object to share with.
        PredicateAST::SharesAny {
            attr,
            with_any,
            most_common,
        } => {
            let Subject::Object(candidate) = subject else {
                return Ok(false);
            };
            if *most_common {
                let ids = select_objects(env, ctx, with_any)?.items;
                if *attr == fineprint_dsl::expr::SharedAttr::Color {
                    let colors = most_common_colors(env, &ids);
                    return Ok(colors & candidate.characteristics.colors.bits() != 0);
                }
                let types = most_common_types(env, &ids);
                return Ok(!types.is_disjoint(&candidate.characteristics.subtypes));
            }
            select_objects(env, ctx, with_any)?
                .items
                .into_iter()
                .filter(|&id| id != candidate.id)
                .filter_map(|id| env.object(id))
                .any(|other| shares(candidate, &other, *attr))
        }
        // CR 301.5, 303.4. What an Aura or an Equipment is on right now.
        PredicateAST::AttachedTo { to } => {
            let hosts = match to.as_ref() {
                ObjectSelectorAST::Ref(to) => resolve_reference(env, ctx, to)?.items,
                ObjectSelectorAST::Filter(_) => select_objects(env, ctx, to)?
                    .items
                    .into_iter()
                    .map(Referent::Object)
                    .collect(),
            };
            obj(&|s| {
                s.zone == Zone::Battlefield
                    && env
                        .attached_to(s.id)
                        .is_some_and(|host| hosts.contains(&host))
            })
        }
        // CR 301.5, 303.4. The same relation, asked of the host.
        PredicateAST::HasAttached { selector } => {
            let host = match subject {
                Subject::Object(s) => Referent::Object(s.id),
                Subject::Player(player) => Referent::Player(player),
            };
            select_objects(env, ctx, selector)?
                .items
                .into_iter()
                .any(|id| env.attached_to(id) == Some(host))
        }
        PredicateAST::SameAs { reference } => {
            let me = match subject {
                Subject::Object(s) => Referent::Object(s.id),
                Subject::Player(pl) => Referent::Player(pl),
            };
            resolve_reference(env, ctx, reference)?.items.contains(&me)
        }
        PredicateAST::Controls { selector, player } => {
            let who: Vec<PlayerId> = match (player, subject) {
                (Some(sel), _) => resolve_players(env, ctx, sel)?.items,
                (None, Subject::Player(pl)) => vec![pl],
                (None, Subject::Object(_)) => vec![ctx.controller],
            };
            let selected = select_objects(env, ctx, selector)?.items;
            selected.into_iter().any(|id| {
                env.object(id)
                    .and_then(|v| v.controller)
                    .is_some_and(|c| who.contains(&c))
            })
        }
        PredicateAST::PlayerHasMaxSpeed { player } => {
            let who = resolve_players(env, ctx, player)?.items;
            !who.is_empty() && who.iter().all(|pl| env.has_max_speed(*pl))
        }
        PredicateAST::Compare { cmp, lhs, rhs } => {
            let tested;
            let ctx = if let Subject::Player(player) = subject {
                let mut own = ctx.clone();
                own.bindings.insert(
                    super::resolve::AFFECTED_PLAYER.into(),
                    vec![Referent::Player(player)],
                );
                tested = own;
                &tested
            } else {
                ctx
            };
            let l = eval_value(env, ctx, lhs)?;
            let r = eval_value(env, ctx, rhs)?;
            compare(*cmp, l, r)
        }
        // SRS §14.5: the token's CURRENT value (it may have been rewritten).
        PredicateAST::TextTokenMatch { text_token, value } => match ctx.source {
            None => false,
            Some(src) => match env.text_token_value(src, text_token) {
                Some(v) => v == *value,
                None => return Err(InterpError::UnknownTextToken(text_token.clone())),
            },
        },
    })
}

/// The test of a `COUNT` of players: a filter without zones, order and number whose predicate is
/// `IS_PLAYER` or a conjunction with it.
pub(crate) fn counted_players(sel: &ObjectSelectorAST) -> Option<&PredicateAST> {
    let ObjectSelectorAST::Filter(f) = sel else {
        return None;
    };
    let test = f.predicate.as_deref()?;
    let of_players = match test {
        PredicateAST::And(all) => all.contains(&PredicateAST::IsPlayer),
        one => *one == PredicateAST::IsPlayer,
    };
    (of_players && f.zones.is_none() && f.ordering.is_none() && f.count.is_none()).then_some(test)
}

/// A length as an `i64` (saturating).
fn len_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Saturating sum.
fn sat_sum(values: impl IntoIterator<Item = i64>) -> i64 {
    values.into_iter().fold(0_i64, i64::saturating_add)
}

/// Evaluates an integer value expression (REQ-DSL-003, REQ-CORE-006, SRS §14.4.0). Integer
/// only; additions, subtractions and multiplications saturate. A reference that resolves to
/// nothing, or to something gone, contributes 0 (REQ-ARCH-002, CR 101.3).
///
/// # Errors
///
/// [`InterpError::MissingX`] for `X` without a value; [`InterpError::DivisionByZero`] for a
/// division by zero; [`InterpError::UnboundVariable`] and [`InterpError::UnknownTextToken`]
/// from references and words. The first two only where [`InterpEnv::undetermined`] is `None`.
pub fn eval_value(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    v: &ValueExpressionAST,
) -> Result<i64, InterpError> {
    match v {
        ValueExpressionAST::Literal(n) => Ok(*n),
        ValueExpressionAST::X => ctx
            .x
            .or_else(|| env.undetermined())
            .ok_or(InterpError::MissingX),
        ValueExpressionAST::Count(sel) if counted_players(sel).is_some() => {
            let mut n = 0_i64;
            if let Some(test) = counted_players(sel) {
                for player in env.players() {
                    if eval_predicate_player(env, ctx, test, player)? {
                        n = n.saturating_add(1);
                    }
                }
            }
            Ok(n)
        }
        ValueExpressionAST::Count(sel) => match last_known_count(env, ctx, sel)? {
            Some(n) => Ok(n),
            None => {
                let mut found = select_objects(env, ctx, sel)?.items;
                found.extend(departed_crew(env, ctx, sel, &found)?);
                Ok(len_i64(found.len()))
            }
        },
        ValueExpressionAST::Attr { reference, attr } => {
            let items = information_sources(env, ctx, reference)?;
            // CR 608.2h, CR 113.7a, CR 608.2b: SOURCE_LKI reads the source's captured last
            // known information first; every other reference reads current information first.
            let source_lki = *reference == ReferenceAST::SourceLki;
            Ok(sat_sum(items.into_iter().map(|item| {
                match item {
                    Referent::Object(id) => reference_view(env, ctx, source_lki, id)
                        .map_or(0, |view| object_attr(env, &view, attr)),
                    Referent::Player(_) => 0,
                }
            })))
        }
        ValueExpressionAST::PlayerAttr { reference, attr } => {
            let named = resolve_reference(env, ctx, reference)?;
            // CR 800.4h. A number of the past is known of a player who has left, too, and so are the
            // counters that the player had.
            let known = matches!(attr, PlayerAttr::LifeAtTurnStart | PlayerAttr::Counters(_));
            let gone = named.ignored.into_iter().filter_map(|i| match i {
                super::Ignored::Gone(r) if known => Some(r),
                _ => None,
            });
            let players: Vec<PlayerId> = (named.items.into_iter().chain(gone))
                .filter_map(|r| match r {
                    Referent::Player(p) => Some(p),
                    Referent::Object(_) => None,
                })
                .collect();
            let stat = match attr {
                PlayerAttr::Life => PlayerStat::Life,
                PlayerAttr::Speed => PlayerStat::Speed,
                PlayerAttr::HandSize => PlayerStat::HandSize,
                PlayerAttr::LibrarySize => PlayerStat::LibrarySize,
                PlayerAttr::GraveyardSize => PlayerStat::GraveyardSize,
                PlayerAttr::CommandCasts => PlayerStat::CommandCasts,
                PlayerAttr::LifeAtTurnStart => PlayerStat::LifeAtTurnStart,
                PlayerAttr::Counters(kind) => PlayerStat::Counters(kind.clone()),
                PlayerAttr::UnspentMana(kind) => PlayerStat::UnspentMana(kind.clone()),
                PlayerAttr::Devotion(words) => {
                    let colors = words
                        .iter()
                        .map(|w| resolve_word(env, ctx, w))
                        .collect::<Result<Vec<String>, InterpError>>()?;
                    return Ok(sat_sum(players.iter().map(|p| env.devotion(*p, &colors))));
                }
            };
            Ok(sat_sum(
                players
                    .iter()
                    .map(|p| env.player_stat(*p, &stat).unwrap_or(0)),
            ))
        }
        ValueExpressionAST::Math { op, lhs, rhs } => {
            let l = eval_value(env, ctx, lhs)?;
            let r = eval_value(env, ctx, rhs)?;
            math(*op, l, r).or_else(|e| env.undetermined().ok_or(e))
        }
        ValueExpressionAST::Aggregate {
            op,
            attr,
            color,
            counter_kind,
            selector,
        } => {
            use fineprint_dsl::expr::{AggregateAttr, AggregateOp};
            let color = color
                .as_ref()
                .map(|word| resolve_word(env, ctx, word))
                .transpose()?;
            let source_lki = matches!(&**selector, ObjectSelectorAST::Ref(ReferenceAST::SourceLki));
            // CR 608.2h: a reference gives the same objects as ATTR, also those that have gone.
            let ids: Vec<ObjectId> = match &**selector {
                ObjectSelectorAST::Ref(reference) => information_sources(env, ctx, reference)?
                    .into_iter()
                    .filter_map(|item| match item {
                        Referent::Object(id) => Some(id),
                        Referent::Player(_) => None,
                    })
                    .collect(),
                ObjectSelectorAST::Filter(_) => select_objects(env, ctx, selector)?.items,
            };
            // Absent power and toughness are not numeric observations. In particular,
            // a land does not raise the greatest negative power to zero.
            let values = ids
                .into_iter()
                .filter_map(|id| reference_view(env, ctx, source_lki, id))
                .filter_map(|v| match attr {
                    AggregateAttr::Power => v.power,
                    AggregateAttr::Toughness => v.toughness,
                    AggregateAttr::ManaValue => Some(v.mana_value),
                    // CR 107.4, 700.5. A hybrid symbol is one matching symbol,
                    // even when two colored components appear on it.
                    // Without a color, every colored symbol counts once.
                    AggregateAttr::ManaSymbols => Some({
                        let counts = |symbol: &str| match &color {
                            Some(color) => symbol_has_color(symbol, color),
                            None => ["white", "blue", "black", "red", "green"]
                                .iter()
                                .any(|color| symbol_has_color(symbol, color)),
                        };
                        v.characteristics.mana_cost.as_ref().map_or(0, |cost| {
                            cost.symbols()
                                .iter()
                                .filter(|symbol| {
                                    let symbol = symbol.to_string();
                                    // A color written as a symbol counts that very symbol.
                                    color.as_ref() == Some(&symbol) || counts(&symbol)
                                })
                                .fold(0_i64, |n, _| n.saturating_add(1))
                        })
                    }),
                    AggregateAttr::Counters => Some(match counter_kind {
                        Some(kind) => v.counters.get(kind).copied().unwrap_or(0),
                        None => sat_sum(v.counters.values().copied()),
                    }),
                });
            Ok(match op {
                AggregateOp::Sum => sat_sum(values),
                AggregateOp::Max => values.max().unwrap_or(0),
                AggregateOp::Min => values.min().unwrap_or(0),
            })
        }
        ValueExpressionAST::Distinct {
            attr,
            selector,
            largest,
        } => {
            // The same lookup policy as ATTR: a SOURCE_LKI selector reads the captured view of
            // the source (CR 608.2h, CR 113.7a, CR 608.2b).
            let source_lki = matches!(&**selector, ObjectSelectorAST::Ref(ReferenceAST::SourceLki));
            // CR 608.2h: as in AGGREGATE, a reference also gives the objects that have gone.
            let ids: Vec<ObjectId> = match &**selector {
                ObjectSelectorAST::Ref(reference) => information_sources(env, ctx, reference)?
                    .into_iter()
                    .filter_map(|item| match item {
                        Referent::Object(id) => Some(id),
                        Referent::Player(_) => None,
                    })
                    .collect(),
                ObjectSelectorAST::Filter(_) => select_objects(env, ctx, selector)?.items,
            };
            let views: Vec<ObjectView> = ids
                .into_iter()
                .filter_map(|id| reference_view(env, ctx, source_lki, id))
                .collect();
            if largest.is_some() {
                // Each object has the value once, however often it is counted for others.
                let mut seen: std::collections::BTreeMap<String, i64> = Default::default();
                for view in &views {
                    for value in distinct_values(*attr, view) {
                        let n = seen.entry(value).or_default();
                        *n = n.saturating_add(1);
                    }
                }
                return Ok(seen.into_values().max().unwrap_or(0));
            }
            Ok(distinct(*attr, &views))
        }
        ValueExpressionAST::History(q) => eval_history(env, ctx, q),
        ValueExpressionAST::Memory(key) if key_of_player(ctx, key).is_some() => {
            let own = key_of_player(ctx, key).unwrap_or_default();
            let memory = ctx.source.and_then(|id| env.memory(id));
            Ok(match memory.and_then(|m| m.choice(&own)) {
                Some(ChoiceValue::Number(n)) => *n,
                _ => 0,
            })
        }
        // CR 607.2d. Whether one player chose one word for the source. Without a choice, no.
        ValueExpressionAST::Memory(key) if key.contains(crate::memory::CHOSE) => {
            let memory = ctx.source.and_then(|id| env.memory(id));
            Ok(match memory.and_then(|m| m.choice(key)) {
                Some(ChoiceValue::Number(n)) => *n,
                _ => 0,
            })
        }
        // The ability has its own controller, even after the permanent
        // changes hands or leaves play. Read the current turn at each check.
        ValueExpressionAST::Memory(key) if key == "intensity" => {
            let Some(id) = ctx.source else { return Ok(0) };
            if let Some(ChoiceValue::Number(n)) = env.memory(id).and_then(|m| m.choice(key)) {
                return Ok(*n);
            }
            let initial = env.object(id).or_else(|| env.lki(id)).and_then(|o| {
                crate::format::digital_1::starting_intensity(&o.characteristics.abilities)
            });
            Ok(i64::from(initial.unwrap_or_default()))
        }
        // What the spell fixed as it was cast. A spell that was not cast fixed nothing.
        ValueExpressionAST::Memory(key) if key.starts_with(crate::memory::CAST_FACT) => {
            let memory = ctx.source.and_then(|id| env.memory(id));
            Ok(match memory.and_then(|m| m.choice(key)) {
                Some(ChoiceValue::Number(n)) => *n,
                _ => 0,
            })
        }
        ValueExpressionAST::Memory(key) if key.starts_with("ability.activationThisTurn.") => {
            let name = key.trim_start_matches("ability.activationThisTurn.");
            Ok(ctx
                .source
                .map_or(0, |id| env.activations_this_turn(id, name)))
        }
        ValueExpressionAST::Memory(key) if paid_type_verb(key).is_some() => {
            // A non-match is distinct from an unbound payment.
            let paid = format!(
                "cost.object.{}.manaValue",
                paid_type_verb(key).unwrap_or_default()
            );
            match ctx.chosen.get(key) {
                Some(super::ChosenValue::Number(n)) => Ok(*n),
                None if ctx.chosen.contains_key(&paid) => Ok(0),
                _ => Err(InterpError::UnboundVariable(key.clone())),
            }
        }
        // CR 701.57c. What the last instruction to discover in this resolution found.
        ValueExpressionAST::Memory(key) if key == super::DISCOVERED => {
            let memory = ctx.source.and_then(|id| env.memory(id));
            match memory.and_then(|m| m.choice(key)) {
                Some(ChoiceValue::Number(n)) => Ok(*n),
                _ => Err(InterpError::UnboundVariable(key.clone())),
            }
        }
        ValueExpressionAST::Memory(key)
            if key.starts_with("trial.")
                || key.starts_with("ability.resolutionThisTurn.")
                || key.starts_with("cost.object.")
                || key == "cast.convoked"
                || key == "resolution.movedCount"
                || key.starts_with("resolution.number.$")
                || key.starts_with("resolution.action.") =>
        {
            match ctx.chosen.get(key) {
                Some(super::ChosenValue::Number(n)) => Ok(*n),
                _ => Err(InterpError::UnboundVariable(key.clone())),
            }
        }
        ValueExpressionAST::Memory(key)
            if key == crate::mana::COLORS_SPENT
                || crate::mana::is_type_spent(key)
                || key
                    .strip_prefix("activation.")
                    .is_some_and(|k| crate::mana::MANA_FROM.contains(&k)) =>
        {
            Ok(match ctx.chosen.get(key) {
                Some(super::ChosenValue::Number(n)) => *n,
                _ => 0,
            })
        }
        // CR 608.2h. In a delayed trigger, the number that it kept as it was created.
        ValueExpressionAST::Memory(key) if key.starts_with(super::COUNTERS_PUT) => {
            if let Some(super::ChosenValue::Number(n)) = ctx.chosen.get(key) {
                return Ok(*n);
            }
            let unbound = || InterpError::UnboundVariable(key.clone());
            let name = &key[super::COUNTERS_PUT.len()..];
            let (kind, var) = name.split_once(".$").ok_or_else(unbound)?;
            let named = ctx.bindings.get(&format!("${var}")).ok_or_else(unbound)?;
            Ok(named
                .iter()
                .map(|item| match item {
                    Referent::Object(id) => env.counters_put_by_effect(*id, kind),
                    Referent::Player(_) => 0,
                })
                .fold(0, i64::saturating_add))
        }
        // The host keeps the note beside the other counts of this turn.
        ValueExpressionAST::Memory(key) if key.starts_with(super::GREATEST_THIS_TURN) => Ok(ctx
            .source
            .map_or(0, |id| env.activations_this_turn(id, key))),
        // CR 107.3. The X that was announced, 0 if the costs that were paid have none.
        ValueExpressionAST::Memory(key) if key == "announced.x" => Ok(ctx.x.unwrap_or(0)),
        // CR 508.1, 608.2h. 1 if the controller of the effect attacked with its source this turn,
        // also after the source has left.
        ValueExpressionAST::Memory(key) if key == "source.attackedForYouThisTurn" => {
            Ok(env.chronicle().map_or(0, |record| {
                let own = |(id, by): &(ObjectId, PlayerId)| {
                    Some(*id) == ctx.source && *by == ctx.controller
                };
                i64::from(record.attacked_for.iter().any(own))
            }))
        }
        ValueExpressionAST::Memory(key) if key == "event.amount" => {
            let key = crate::triggers::EVENT_AMOUNT;
            match ctx.chosen.get(key) {
                Some(super::ChosenValue::Number(n)) => Ok(*n),
                _ => Err(InterpError::UnboundVariable(key.into())),
            }
        }
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "source.castFromGraveyard"
                    | "source.castFromOwnGraveyard"
                    | "source.castFromHand"
                    | "source.castOutsideHand"
                    | "source.castFromExile"
                    | "source.castFromLibrary"
                    | "source.castFromCommand"
            ) =>
        {
            use crate::zones::ZoneId;
            let origin = ctx.source.and_then(|id| env.spell_origin(id));
            Ok(i64::from(origin.is_some_and(|zone| match key.as_str() {
                "source.castFromGraveyard" => matches!(zone, ZoneId::Graveyard(_)),
                "source.castFromOwnGraveyard" => zone == ZoneId::Graveyard(ctx.controller),
                "source.castFromHand" => zone == ZoneId::Hand(ctx.controller),
                "source.castOutsideHand" => zone != ZoneId::Hand(ctx.controller),
                "source.castFromExile" => zone == ZoneId::Exile,
                "source.castFromLibrary" => matches!(zone, ZoneId::Library(_)),
                "source.castFromCommand" => zone == ZoneId::Command,
                _ => false,
            })))
        }
        // CR 701.38a. The votes that a bound player or object received in the last vote, and the
        // most that one candidate did.
        ValueExpressionAST::Memory(key)
            if key.ends_with(".mostVotes") || key.contains(".received.$") =>
        {
            votes_received(env, ctx, key)
        }
        ValueExpressionAST::Memory(key) if key == "controller.dilemmas" => {
            Ok(env.dilemmas_this_turn(ctx.controller))
        }
        ValueExpressionAST::Memory(key) if key == "turn.controllerAttacked" => {
            Ok(i64::from(env.attacked_this_turn(ctx.controller)))
        }
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "controller.tokensCreatedThisTurn"
                    | "controller.lifeLostLastTurn"
                    | "controller.lifeGainedLastTurn"
                    | "controller.cardsDrawnLastTurn"
                    | "controller.spellsCastLastTurn"
            ) =>
        {
            let stat = match key.as_str() {
                "controller.tokensCreatedThisTurn" => HistoryStat::TokensCreated,
                "controller.lifeLostLastTurn" => HistoryStat::LifeLost,
                "controller.lifeGainedLastTurn" => HistoryStat::LifeGained,
                "controller.cardsDrawnLastTurn" => HistoryStat::CardsDrawn,
                _ => HistoryStat::SpellsCast,
            };
            let turn = if key.ends_with("LastTurn") {
                if env.turn_number() <= 1 {
                    return Ok(0);
                }
                env.turn_number() - 1
            } else {
                env.turn_number()
            };
            Ok(env.history().query(&LedgerQuery {
                stat,
                scope: HistoryScope::Turn(turn),
                player: Some(ctx.controller),
            }))
        }
        // CR 102.2-3. "An opponent has N or more" checks individual
        // opponents, never their sum. Empty opponent sets cannot satisfy
        // either inclusive threshold. Missing facts remain unresolved.
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "opponent.maxSpellsCastThisTurn"
                    | "opponent.maxLifeLostThisTurn"
                    | "game.maxLifeLostThisTurn"
                    | "opponent.maxLifeGainedThisTurn"
                    | "game.maxLifeGainedThisTurn"
                    | "opponent.maxDrawnThisTurn"
                    | "game.maxDrawnThisTurn"
                    | "opponent.maxLifeLostLastTurn"
                    | "game.maxLifeLostLastTurn"
                    | "opponent.maxLifeGainedLastTurn"
                    | "game.maxLifeGainedLastTurn"
                    | "opponent.maxDrawnLastTurn"
                    | "game.maxDrawnLastTurn"
            ) =>
        {
            let turn = if key.ends_with("LastTurn") {
                if env.turn_number() <= 1 {
                    return Ok(0);
                }
                env.turn_number() - 1
            } else {
                env.turn_number()
            };
            let stat = if key == "opponent.maxSpellsCastThisTurn" {
                HistoryStat::SpellsCast
            } else if key.contains("LifeLost") {
                HistoryStat::LifeLost
            } else if key.contains("LifeGained") {
                HistoryStat::LifeGained
            } else {
                HistoryStat::CardsDrawn
            };
            // What a player did before leaving the game still counts.
            Ok(env
                .players()
                .into_iter()
                .chain(env.departed_players())
                .filter(|p| key.starts_with("game.") || env.opponents(ctx.controller, *p))
                .map(|player| {
                    env.history().query(&LedgerQuery {
                        stat,
                        scope: HistoryScope::Turn(turn),
                        player: Some(player),
                    })
                })
                .max()
                .unwrap_or(i64::MIN))
        }
        // CR 402.3, 107.2. Hand size is public, including in hidden zones.
        // Use only the size, and zero for the maximum of no opponents.
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "game.handTotal" | "opponent.handTotal" | "opponent.largestHand"
            ) =>
        {
            let total = key != "opponent.largestHand";
            env.players()
                .into_iter()
                .filter(|p| key == "game.handTotal" || env.opponents(ctx.controller, *p))
                .try_fold(0_i64, |acc, p| {
                    let size = env
                        .player_stat(p, &PlayerStat::HandSize)
                        .ok_or_else(|| InterpError::UnboundVariable(key.clone()))?;
                    Ok(if total {
                        acc.saturating_add(size)
                    } else {
                        acc.max(size)
                    })
                })
        }
        // CR 107.2. A numeric maximum over no opponents is zero.
        // A nonempty group may have a negative highest life total.
        ValueExpressionAST::Memory(key) if key == "opponent.highestLife" => {
            let mut best: Option<i64> = None;
            for player in env
                .players()
                .into_iter()
                .filter(|p| env.opponents(ctx.controller, *p))
            {
                let life = env
                    .player_stat(player, &PlayerStat::Life)
                    .ok_or_else(|| InterpError::UnboundVariable(key.clone()))?;
                best = Some(best.map_or(life, |n| n.max(life)));
            }
            Ok(best.unwrap_or(0))
        }
        ValueExpressionAST::Memory(key) if key == "controller.opponents" => Ok(len_i64(
            env.players()
                .into_iter()
                .filter(|p| env.opponents(ctx.controller, *p))
                .count(),
        )),
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "game.minLife"
                    | "game.maxLife"
                    | "opponent.maxLife"
                    | "opponent.minLife"
                    | "game.minHand"
                    | "game.maxHand"
                    | "game.minGraveyard"
                    | "game.maxGraveyard"
                    | "game.minLibrary"
                    | "opponent.minHand"
                    | "opponent.minGraveyard"
                    | "opponent.maxHand"
                    | "opponent.maxGraveyard"
            ) =>
        {
            let stat = match key.as_str() {
                "opponent.maxHand" | "opponent.minHand" | "game.maxHand" | "game.minHand" => {
                    PlayerStat::HandSize
                }
                "opponent.maxGraveyard"
                | "opponent.minGraveyard"
                | "game.maxGraveyard"
                | "game.minGraveyard" => PlayerStat::GraveyardSize,
                "game.minLibrary" => PlayerStat::LibrarySize,
                _ => PlayerStat::Life,
            };
            let minimum = key.contains(".min");
            let bound = if minimum { i64::MAX } else { i64::MIN };
            env.players()
                .into_iter()
                .filter(|p| key.starts_with("game.") || env.opponents(ctx.controller, *p))
                .try_fold(bound, |total, p| {
                    let value = env
                        .player_stat(p, &stat)
                        .ok_or_else(|| InterpError::UnboundVariable(key.clone()))?;
                    Ok(if minimum {
                        total.min(value)
                    } else {
                        total.max(value)
                    })
                })
        }
        ValueExpressionAST::Memory(key) if key == "turn.lastMaxSpells" => {
            Ok(env.last_turn_max_spells())
        }
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "game.dayNight"
                    | "controller.startedGame"
                    | "controller.boons"
                    | "controller.spellsCastNotFromStartingDeck"
                    | "controller.unlockedDoors"
                    | "controller.greatestLeaderManaValue"
                    | "controller.diceRolledThisTurn"
                    | "controller.energyLostThisTurn"
                    | "controller.graveyardAbilitiesThisTurn"
                    | "controller.handAtTurnStart"
                    | "activePlayer.untappedLandsAtTurnStart"
                    | "game.playersLost"
                    | "game.minCreatures"
                    | "opponent.minCreatures"
                    | "controller.startingDeckSize"
                    | "controller.turnsTaken"
                    | "controller.startingLife"
                    | "controller.permanentLeft"
                    | "controller.descended"
                    | "controller.landsPlayed"
                    | "turn.firstCombat"
                    | "turn.controllerMain"
                    | "turn.number"
                    | "turn.controllerUpkeep"
                    | "turn.controllerDraw"
                    | "turn.controllerEnd"
                    | "turn.firstUpkeep"
                    | "turn.firstEnd"
                    | "controller.ringTempts"
                    | "controller.venuesVisitedThisTurn"
                    | "turn.controllerCombat"
                    | "turn.attackers"
                    | "combat.attackers"
                    | "controller.dungeonsCompleted"
                    | "controller.lifeGainedThisGame"
                    | "controller.declaredAttackers"
                    | "controller.attackedOpponents"
                    | "controller.attackingOpponents"
                    | "controller.unattackedOpponents"
                    | "controller.attackedThisStep"
                    | "combat.attackedPower"
                    | "controller.attackedBy"
                    | "controller.citysBlessing"
                    | "controller.commandCasts"
                    | "controller.crimeThisTurn"
                    | "controller.completedDungeon"
                    | "controller.enduringStory"
                    | "game.hasMonarch"
                    | "opponent.maxPoison"
                    | "opponent.totalPoison"
                    | "game.playerCounters"
                    | "controller.castFromHand"
                    | "controller.discardsThisTurn"
                    | "controller.cardLeftGraveyard"
                    | "controller.creatureDied"
                    | "turn.nonlandLeft"
                    | "turn.spellWarped"
                    | "controller.monarch"
                    | "controller.initiative"
                    | "controller.controlsOwnLeader"
                    | "controller.controlsLeader"
                    | "opponent.maxLands"
                    | "turn.extra"
                    | "controller.begunExtraTurn"
                    | "controller.leaderColors"
                    | "controller.leaderColor.W"
                    | "controller.leaderColor.U"
                    | "controller.leaderColor.B"
                    | "controller.leaderColor.R"
                    | "controller.leaderColor.G"
                    | "opponent.colorlessLands"
                    | "game.maxCreatures"
                    | "opponent.maxCreatures"
                    | "opponent.maxArtifacts"
                    | "controller.attackedWithLeader"
                    | "turn.blockersDeclared"
                    | "controller.spellsCastThisGame"
                    | "controller.turnedFaceUpThisTurn"
                    | "controller.wasMonarchAtTurnStart"
                    | "controller.spellsCastLastOwnTurn"
                    | "controller.nontokensEnteredLastOwnTurn"
                    | "controller.venturesThisTurn"
                    | "controller.cyclesThisTurn"
                    | "controller.exploresThisTurn"
                    | "controller.loyaltyActivationsThisTurn"
                    | "opponent.maxNonbasicLands"
            ) || crate::api::TURN_DEEDS.contains(&key.as_str())
                || key.starts_with("controller.spellsCastThisGame.")
                || key.starts_with("controller.cyclesThisGame.")
                || rolled_result(key).is_some()
                || key
                    .strip_prefix(COUNTERS_REMOVED)
                    .is_some_and(|kind| !kind.is_empty())
                || key == PILES_AND_GUESSES
                || key.starts_with("controller.attackedWith.")
                || key.starts_with("controller.completedDungeon.") =>
        {
            env.condition_fact(ctx.controller, key)
                .ok_or_else(|| InterpError::UnboundVariable(key.clone()))
        }
        // CR 103.4. The starting life total of the player that a comparison tests.
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "affected.startingLife"
                    | "affected.declaredAttackers"
                    | "affected.turnsTaken"
                    | "affected.spellsCastLastOwnTurn"
                    | "affected.nontokensEnteredLastOwnTurn"
            ) =>
        {
            match ctx
                .bindings
                .get(super::resolve::AFFECTED_PLAYER)
                .map(Vec::as_slice)
            {
                Some([Referent::Player(p)]) => {
                    let fact = key.replace("affected.", "controller.");
                    env.condition_fact(*p, &fact)
                }
                _ => None,
            }
            .ok_or_else(|| InterpError::UnboundVariable(key.clone()))
        }
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "thatPlayer.monarch" | "thatPlayer.unattackedOpponents"
            ) =>
        {
            ctx.that_player
                .and_then(|p| env.condition_fact(p, &key.replace("thatPlayer.", "controller.")))
                .ok_or_else(|| InterpError::UnboundVariable(key.clone()))
        }
        ValueExpressionAST::Memory(key) if key == "turn.eventPlayerActive" => {
            match ctx.bindings.get("$eventPlayer").map(Vec::as_slice) {
                Some([Referent::Player(player)]) => Ok(i64::from(env.is_active(*player))),
                _ => Err(InterpError::UnboundVariable(key.clone())),
            }
        }
        // CR 201.2a. A nameless permanent cannot contribute. A permanent
        // with multiple names contributes once per distinct name.
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "controller.mostNamedLands"
                    | "controller.mostNamedCreatures"
                    | "controller.mostNamedArtifacts"
                    | "controller.mostNamedEnchantments"
                    | "controller.mostNamedPermanents"
            ) =>
        {
            let kind = match key.as_str() {
                "controller.mostNamedLands" => Some("Land"),
                "controller.mostNamedArtifacts" => Some("Artifact"),
                "controller.mostNamedCreatures" => Some("Creature"),
                "controller.mostNamedEnchantments" => Some("Enchantment"),
                _ => None,
            };
            let mut groups = std::collections::BTreeMap::new();
            for view in env
                .objects_in(Zone::Battlefield)
                .into_iter()
                .filter_map(|id| env.object(id))
                .filter(|v| v.controller == Some(ctx.controller))
                .filter(|v| kind.is_none_or(|k| v.characteristics.card_types.contains(k)))
            {
                for name in view.characteristics.names {
                    *groups.entry(name).or_insert(0_i64) += 1;
                }
            }
            Ok(groups.into_values().max().unwrap_or(0))
        }
        ValueExpressionAST::Memory(key) if key == "turn.controllerActive" => {
            Ok(i64::from(env.is_active(ctx.controller)))
        }
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "controller.partySize"
                    | "controller.basicLandTypes"
                    | "controller.greatestPower"
                    | "controller.totalPower"
            ) =>
        {
            let objects = env
                .objects_in(Zone::Battlefield)
                .into_iter()
                .filter_map(|id| env.object(id))
                .filter(|v| v.controller == Some(ctx.controller));
            if key == "controller.basicLandTypes" {
                // CR 305.6. A nonbasic land can have several basic land types.
                let mut types = BTreeSet::new();
                for land in objects.filter(|v| v.characteristics.card_types.contains("Land")) {
                    types.extend(
                        ["Plains", "Island", "Swamp", "Mountain", "Forest"]
                            .into_iter()
                            .filter(|&s| land.characteristics.subtypes.contains(s)),
                    );
                }
                return Ok(len_i64(types.len()));
            }
            let creatures = objects.filter(|v| v.characteristics.card_types.contains("Creature"));
            match key.as_str() {
                "controller.partySize" => Ok(party_size(creatures)),
                "controller.totalPower" => Ok(sat_sum(creatures.filter_map(|v| v.power))),
                _ => Ok(creatures.filter_map(|v| v.power).max().unwrap_or(0)),
            }
        }
        // CR 508.1. How often this very object was declared as an attacker.
        ValueExpressionAST::Memory(key) if key == "source.attacksThisGame" => {
            let counts = env.chronicle().map(|record| &record.attacks_ever);
            Ok(ctx
                .source
                .and_then(|id| counts?.get(&id).copied())
                .unwrap_or(0))
        }
        // CR 701.19a. How often this very object regenerated this turn.
        ValueExpressionAST::Memory(key) if key == super::REGENERATED => {
            let counts = env.chronicle().map(|record| &record.regenerated);
            Ok(ctx
                .source
                .and_then(|id| counts?.get(&id).copied())
                .unwrap_or(0))
        }
        // CR 116.2d. Whether the controller of what the source is attached to, or else of the source,
        // paid this turn to ignore its ability of this name.
        ValueExpressionAST::Memory(key) if key.starts_with(super::IGNORED) => {
            let paid = ctx.source.and_then(|id| {
                let name = key.strip_prefix(super::IGNORED)?;
                let who = match env.attached_to(id) {
                    Some(Referent::Object(host)) => env.object(host)?.controller?,
                    Some(Referent::Player(player)) => player,
                    None => env.object(id)?.controller?,
                };
                let all = env.chronicle()?.ignored.get(&id)?;
                Some(all.iter().any(|(p, n)| *p == who && n == name))
            });
            Ok(i64::from(paid.unwrap_or(false)))
        }
        // CR 116.2d. The payments that a rule of the source offers.
        ValueExpressionAST::Memory(key) if key.starts_with("source.paidThisTurn.") => {
            Ok(env.offers_paid(ctx, &key["source.paidThisTurn.".len()..], false))
        }
        ValueExpressionAST::Memory(key) if key.starts_with("source.hostPaidThisTurn.") => {
            Ok(env.offers_paid(ctx, &key["source.hostPaidThisTurn.".len()..], true))
        }
        // CR 702.143. The source, or the card in exile that it was cast from. Its controller's
        // turns count.
        ValueExpressionAST::Memory(key) if key == "source.turnsSinceForetold" => {
            use crate::events::{GameEvent, Outcome};
            let (Some(mut id), Some(record), Some(log)) =
                (ctx.source, env.chronicle(), env.event_log())
            else {
                return Ok(0);
            };
            let mut since = record.foretold.get(&id);
            for batch in log.batches().iter().rev() {
                for event in batch.events.iter().rev() {
                    if since.is_none()
                        && let Outcome::ZoneChange(m) = event.outcome
                        && m.new == id
                        && m.old != id
                    {
                        id = m.old;
                        since = record.foretold.get(&id);
                    }
                }
            }
            let Some(&since) = since else {
                return Ok(0);
            };
            let mut events = log.batches().iter().flat_map(|batch| &batch.events);
            let begun = events.by_ref().filter(|record| {
                matches!((record.instance.event(), &record.outcome),
                    (GameEvent::TurnBegins { player }, Outcome::TurnBegan { turn })
                        if *turn > since && !env.opponents(*player, ctx.controller))
            });
            Ok(len_i64(begun.count()))
        }
        // CR 702.140. The permanent keeps its count, also as it last was.
        ValueExpressionAST::Memory(key) if key == "source.mutations" => {
            let counts = env.chronicle().map(|record| &record.mutations);
            Ok(ctx
                .source
                .and_then(|id| counts?.get(&id).copied())
                .unwrap_or(0))
        }
        // CR 613.1d, 613.5. Read current attachments and their evaluated
        // subtypes. A dual-typed object counts once in the union.
        ValueExpressionAST::Memory(key)
            if matches!(
                key.as_str(),
                "source.auras"
                    | "source.modified"
                    | "attachment.modified"
                    | "source.equipment"
                    | "source.auraOrEquipment"
                    | "source.counters"
                    | "attachment.auras"
                    | "attachment.equipment"
                    | "attachment.auraOrEquipment"
                    | "attachment.counters"
            ) =>
        {
            let Some(mut id) = ctx.source else {
                return Ok(0);
            };
            if key.starts_with("attachment.") {
                let Some(Referent::Object(host)) = env.attached_to(id) else {
                    return Ok(0);
                };
                id = host;
            }
            // CR 700.9. Any Equipment counts, but an Aura must share the
            // permanent's current controller. No such control test for counters.
            if key.ends_with(".modified") {
                let Some(subject) = env.object(id) else {
                    return Ok(0);
                };
                return Ok(i64::from(attached_state(env, &subject, "MODIFIED", None)));
            }
            if key.ends_with(".counters") {
                return Ok(env
                    .object(id)
                    .or_else(|| env.lki(id))
                    .map_or(0, |v| sat_sum(v.counters.values().copied())));
            }
            Ok(len_i64(
                env.objects_in(Zone::Battlefield)
                    .into_iter()
                    .filter(|&item| {
                        env.attached_to(item) == Some(Referent::Object(id))
                            && env.object(item).is_some_and(|view| {
                                let subtypes = &view.characteristics.subtypes;
                                (!key.ends_with(".equipment") && subtypes.contains("Aura"))
                                    || (!key.ends_with(".auras") && subtypes.contains("Equipment"))
                            })
                    })
                    .count(),
            ))
        }
        // CR 601.2i. Additional instances of a keyword have separate history entries.
        // CR 702.54a. Bloodthirst sees any damage to an opponent this turn.
        ValueExpressionAST::Memory(key) if key == "history.opponentDealtDamageThisTurn" => {
            Ok(i64::from(env.players().into_iter().any(|player| {
                env.opponents(player, ctx.controller)
                    && env.history().query(&LedgerQuery {
                        stat: HistoryStat::DamageDealtToPlayer,
                        scope: HistoryScope::Turn(env.turn_number()),
                        player: Some(player),
                    }) > 0
            })))
        }
        // CR 702.101a: "the total life lost this way".
        // The number that a delayed trigger captured as it was created.
        ValueExpressionAST::Memory(key)
            if key.starts_with(crate::triggers::RESOLUTION_NUMBER)
                && matches!(ctx.chosen.get(key), Some(super::ChosenValue::Number(_))) =>
        {
            match ctx.chosen.get(key) {
                Some(super::ChosenValue::Number(n)) => Ok(*n),
                _ => Err(InterpError::UnboundVariable(key.clone())),
            }
        }
        ValueExpressionAST::Memory(key) if key == "resolution.lifeLostThisWay" => {
            Ok(env.life_lost_this_way())
        }
        ValueExpressionAST::Memory(key) if key == "resolution.excessDamage" => {
            Ok(env.excess_damage_this_way(false))
        }
        ValueExpressionAST::Memory(key) if key == "resolution.excessDamage.creature" => {
            Ok(env.excess_damage_this_way(true))
        }
        ValueExpressionAST::Memory(key) if key.starts_with("costPaid.") => Ok(ctx
            .source
            .and_then(|id| env.memory(id))
            .and_then(|m| m.spell_history())
            .map_or(0, |h| {
                crate::keywords::paid_times(h, &key["costPaid.".len()..]) as i64
            })),
        ValueExpressionAST::Memory(key) => Ok(ctx
            .source
            .and_then(|src| env.memory(src))
            .and_then(|m| m.choice(key))
            .map_or(0, |c| match c {
                ChoiceValue::Number(n) => *n,
                ChoiceValue::Mode(m) => i64::from(*m),
                _ => 0,
            })),
    }
}

/// The value of an expression of literals, X = `x` and operators alone, as [`eval_value`] gives it
/// in a match, where a division by zero is 0 (CR 107.2). `None` if it reads anything else or is
/// nested deeper than any document can be (R12).
pub(crate) fn eval_of_x(v: &ValueExpressionAST, x: i64) -> Option<i64> {
    fn eval(v: &ValueExpressionAST, x: i64, depth: usize) -> Option<i64> {
        match v {
            ValueExpressionAST::Literal(n) => Some(*n),
            ValueExpressionAST::X => Some(x),
            ValueExpressionAST::Math { op, lhs, rhs } => {
                let depth = depth.checked_sub(1)?;
                let (l, r) = (eval(lhs, x, depth)?, eval(rhs, x, depth)?);
                Some(math(*op, l, r).unwrap_or(0))
            }
            _ => None,
        }
    }
    eval(v, x, fineprint_dsl::canonical::MAX_DEPTH)
}

/// The source's captured last known information, falling back to its current information when
/// none was captured (REQ-DSL-003, CR 608.2h, CR 113.7a, CR 608.2b): the view `SOURCE_LKI` reads.
fn lki_first_view(env: &dyn InterpEnv, id: ObjectId) -> Option<ObjectView> {
    env.lki(id).or_else(|| env.object(id))
}

/// The view of `id` for a reference: the source's captured last known information when the
/// reference is `SOURCE_LKI` and `id` is the source, otherwise the current view first
/// (REQ-DSL-003, CR 608.2h, CR 113.7a, CR 608.2b). One function for `ATTR` and `DISTINCT`.
fn reference_view(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    source_lki: bool,
    id: ObjectId,
) -> Option<ObjectView> {
    if source_lki && ctx.source == Some(id) {
        lki_first_view(env, id)
    } else {
        view_of(env, id)
    }
}

/// Marks the context of an instruction that is being carried out. The DSL allows no `.` in a
/// variable name, so card data cannot bind the names that hold one (R12).
pub(crate) const CARRYING_OUT: &str = "$effect.running";

/// The binding of the card in the graveyard that the source of an ability became, an Aura whose
/// enchanted permanent left the battlefield (CR 400.7f).
pub(crate) const AURA_CARD: &str = "$source.auraCard";

/// The binding `[old, followed]` of an ability whose source moved: the source as the ability had
/// it, and the object that it was when the resolution began or that the effect follows now.
pub(crate) const SOURCE_OBJECTS: &str = "$source.objects";

/// The internal binding of what `var` names for a MOVE once its object has changed zones.
pub(crate) fn moved_key(var: &str) -> String {
    format!("{var}@moved")
}

/// The internal binding that marks the link `link_id` as naming its object also once it has gone
/// (CR 608.2h, 702.55b). As with [`CARRYING_OUT`], card data cannot bind it.
pub(crate) fn last_known_key(link_id: &str) -> String {
    format!("$link.{link_id}")
}

/// The `[old, followed]` pair of [`SOURCE_OBJECTS`], if the source was followed.
fn followed_source(ctx: &EvalContext) -> Option<(ObjectId, ObjectId)> {
    match ctx.bindings.get(SOURCE_OBJECTS)?.as_slice() {
        [Referent::Object(old), Referent::Object(followed)] => Some((*old, *followed)),
        _ => None,
    }
}

/// CR 607.2a, 607.3, 400.7, 604.7: whether `ATTR` through `reference` uses the last known
/// information of the object `id` that has gone. A link refers only to an object that was still
/// there when the effect began, or that was linked during it, unless [`last_known_key`] marks it;
/// other references always do.
fn uses_last_known(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    reference: &ReferenceAST,
    id: ObjectId,
) -> bool {
    let ReferenceAST::Linked { link_id } = reference else {
        return true;
    };
    ctx.bindings.contains_key(&last_known_key(link_id))
        || (ctx.bindings.contains_key(CARRYING_OUT) && env.left_during_effect(id))
}

/// CR 400.7j: the permanent that the object `id`, which has gone, became because the effect being
/// carried out put it onto the battlefield. `ATTR` reads it instead of `id`. `SOURCE_LKI` asks for
/// the object as it last existed, so it never does.
fn permanent_by_effect(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    reference: &ReferenceAST,
    id: ObjectId,
) -> Option<ObjectId> {
    if *reference == ReferenceAST::SourceLki || !ctx.bindings.contains_key(CARRYING_OUT) {
        return None;
    }
    // The object that the effect followed `id` to before or during this resolution.
    let followed = match reference {
        ReferenceAST::SelfRef => followed_source(ctx).map(|(_, followed)| followed),
        ReferenceAST::Bound { var } => ctx
            .bindings
            .get(var)
            .and_then(|all| all.iter().position(|r| *r == Referent::Object(id)))
            .and_then(|at| match ctx.bindings.get(&moved_key(var))?.get(at)? {
                Referent::Object(followed) => Some(*followed),
                Referent::Player(_) => None,
            }),
        _ => None,
    };
    env.put_onto_battlefield(followed.unwrap_or(id))
}

/// The objects whose information `ATTR` reads through `reference`. CR 608.2h, 113.7a, 400.7: an
/// object that has gone gives its last known information, not that of the object it became, unless
/// [`permanent_by_effect`]. Only information: the reference itself names nothing for an action.
pub(crate) fn information_sources(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    reference: &ReferenceAST,
) -> Result<Vec<Referent>, InterpError> {
    let own = matches!(reference, ReferenceAST::SelfRef | ReferenceAST::SourceLki);
    let mut items = if let Some((old, _)) = followed_source(ctx).filter(|_| own) {
        vec![Referent::Object(old)]
    } else {
        let resolved = resolve_reference(env, ctx, reference)?;
        let gone = resolved.ignored.into_iter().filter_map(|i| match i {
            Ignored::Gone(item @ Referent::Object(id))
                if uses_last_known(env, ctx, reference, id) =>
            {
                Some(item)
            }
            _ => None,
        });
        let mut items = resolved.items;
        items.extend(gone);
        items.extend(former_host(env, ctx, reference));
        items
    };
    for item in &mut items {
        if let Referent::Object(id) = item
            && env.object(*id).is_none()
            && let Some(new) = permanent_by_effect(env, ctx, reference, *id)
        {
            *id = new;
        }
    }
    Ok(items)
}

/// The designation in a counted conjunction that asks for the object which a `SAME_AS` beside it
/// names, as it is or as it last existed.
const LAST_KNOWN: &str = "LAST_KNOWN";

/// CR 608.2h: "if that creature was a [type]" about an object that may have changed zones. The
/// count of `{"op":"AND","conditions":[SAME_AS reference, HAS_DESIGNATION LAST_KNOWN, ...]}` tests
/// the other conditions on the view that `ATTR` reads through the same reference. `None` for every
/// other selector.
/// CR 608.2h, 702.122. "Creatures that crewed it this turn" counts also those that have left the
/// battlefield, as they last were. Only for a filter that asks for them and names no zone.
fn departed_crew(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    selector: &ObjectSelectorAST,
    found: &[ObjectId],
) -> Result<Vec<ObjectId>, InterpError> {
    let ObjectSelectorAST::Filter(filter) = selector else {
        return Ok(Vec::new());
    };
    let crewed = |p: &PredicateAST| matches!(p, PredicateAST::CrewedThisTurn { .. });
    let (Some(predicate), None, None) = (&filter.predicate, &filter.zones, &filter.count) else {
        return Ok(Vec::new());
    };
    let asks = match predicate.as_ref() {
        PredicateAST::And(all) => all.iter().any(crewed),
        one => crewed(one),
    };
    let Some(record) = env.chronicle().filter(|_| asks) else {
        return Ok(Vec::new());
    };
    let crew: std::collections::BTreeSet<_> = record.crewed.iter().map(|(_, id)| *id).collect();
    let mut departed = Vec::new();
    for id in crew {
        if found.contains(&id) || env.object(id).is_some() {
            continue;
        }
        if let Some(view) = env.lki(id)
            && eval_predicate_object(env, ctx, predicate, &view)?
        {
            departed.push(id);
        }
    }
    Ok(departed)
}

fn last_known_count(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    selector: &ObjectSelectorAST,
) -> Result<Option<i64>, InterpError> {
    let ObjectSelectorAST::Filter(filter) = selector else {
        return Ok(None);
    };
    let Some(PredicateAST::And(tests)) = filter.predicate.as_deref() else {
        return Ok(None);
    };
    let marker =
        |p: &PredicateAST| matches!(p, PredicateAST::HasDesignation { kind } if kind == LAST_KNOWN);
    let named = tests.iter().find_map(|p| match p {
        PredicateAST::SameAs { reference } => Some(reference),
        _ => None,
    });
    let Some(reference) = named.filter(|_| tests.iter().any(marker)) else {
        return Ok(None);
    };
    let own = matches!(reference, ReferenceAST::SourceLki);
    let mut count = 0;
    for item in information_sources(env, ctx, reference)? {
        let Referent::Object(id) = item else {
            continue;
        };
        let Some(view) = reference_view(env, ctx, own, id) else {
            continue;
        };
        let mut holds = true;
        for test in tests {
            if !marker(test) && !matches!(test, PredicateAST::SameAs { .. }) {
                holds &= eval_predicate_object(env, ctx, test, &view)?;
            }
        }
        count += i64::from(holds);
    }
    Ok(Some(count))
}

/// Read exactly one set of counters from the same current or last-known
/// view used by ATTR (CR 122.8, 608.2h). No new incarnation can substitute.
pub(crate) fn information_counters(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    reference: &ReferenceAST,
) -> Result<Option<std::collections::BTreeMap<String, i64>>, InterpError> {
    let sources = information_sources(env, ctx, reference)?;
    let [Referent::Object(id)] = sources.as_slice() else {
        return Ok(None);
    };
    Ok(
        reference_view(env, ctx, matches!(reference, ReferenceAST::SourceLki), *id)
            .map(|view| view.counters),
    )
}

/// The binding that holds the last object which the source of a resolving ability was attached
/// to. The DSL allows no `.` in a variable name, so card data cannot bind it (R12).
pub(crate) const FORMER_HOST: &str = "$attached.host";

/// Whether `reference` names what the source is attached to.
fn names_host(reference: &ReferenceAST) -> bool {
    matches!(
        reference,
        ReferenceAST::Enchanted | ReferenceAST::Equipped | ReferenceAST::AttachedTo
    )
}

/// The host of a source that is attached to nothing now (CR 608.2h, CR 113.7a): what a source
/// that has gone was last attached to, else the object that has gone and that [`FORMER_HOST`]
/// holds.
fn former_host(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    reference: &ReferenceAST,
) -> Option<Referent> {
    let source = ctx.source.filter(|_| names_host(reference))?;
    if env.attached_to(source).is_some() {
        return None;
    }
    let old = followed_source(ctx).map_or(source, |(old, _)| old);
    env.last_attached_to(old).or_else(|| {
        let held = ctx.bindings.get(FORMER_HOST)?.first().copied()?;
        matches!(held, Referent::Object(id) if env.object(id).is_none()).then_some(held)
    })
}

// CR 700.8a-b. Each bit denotes a filled role. Extend only the states
// reachable before this creature, so it cannot fill two roles by itself.
fn party_size(creatures: impl Iterator<Item = ObjectView>) -> i64 {
    let mut filled = [false; 16];
    filled[0] = true;
    for creature in creatures {
        let before = filled;
        for (i, name) in ["Cleric", "Rogue", "Warrior", "Wizard"]
            .into_iter()
            .enumerate()
        {
            if creature.characteristics.subtypes.contains(name) {
                for (mask, &reachable) in before.iter().enumerate() {
                    if reachable {
                        filled[mask | 1 << i] = true;
                    }
                }
            }
        }
        if filled[15] {
            return 4;
        }
    }
    filled
        .iter()
        .enumerate()
        .filter_map(|(mask, &yes)| yes.then_some(i64::from(mask.count_ones())))
        .max()
        .unwrap_or(0)
}

/// CR 613.4b. The base power and toughness of the object of `view`.
fn base_size(env: &dyn InterpEnv, view: &ObjectView) -> (Option<i64>, Option<i64>) {
    env.base_size(view.id)
        .unwrap_or((view.power, view.toughness))
}

/// One characteristic of an object as an integer (a missing power or toughness counts as 0,
/// CR 208.5).
pub(crate) fn object_attr(env: &dyn InterpEnv, view: &ObjectView, attr: &ObjectAttr) -> i64 {
    match attr {
        // CR 208.5: a missing value counts as 0.
        ObjectAttr::Power => view.power.unwrap_or(0),
        ObjectAttr::Toughness => view.toughness.unwrap_or(0),
        ObjectAttr::BasePower => base_size(env, view).0.unwrap_or(0),
        ObjectAttr::BaseToughness => base_size(env, view).1.unwrap_or(0),
        ObjectAttr::Loyalty => view.loyalty.unwrap_or(0),
        ObjectAttr::Defense => view.defense.unwrap_or(0),
        ObjectAttr::ManaValue => view.mana_value,
        ObjectAttr::BlockerCount => env.blocker_count(view.id),
        ObjectAttr::AttacksThisTurn => env
            .chronicle()
            .and_then(|c| c.attack_counts.get(&view.id))
            .copied()
            .unwrap_or(0),
        ObjectAttr::ZonePosition => i64::from(view.zone_position),
        ObjectAttr::ColorCount => i64::from(view.characteristics.colors.bits().count_ones()),
        ObjectAttr::NotedTypes => env.memory(view.id).map_or(0, |memory| {
            let noted = |key: &str| key.starts_with(crate::memory::NOTED_TYPE);
            len_i64(memory.choices().filter(|(key, _)| noted(key)).count())
        }),
        ObjectAttr::Counters(kind) => counters_of_kind(&view.counters, kind),
        // CR 301.5, 303.4. Only what is on the battlefield is attached.
        ObjectAttr::Attached(kind) => len_i64(
            env.objects_in(Zone::Battlefield)
                .into_iter()
                .filter(|&id| env.attached_to(id) == Some(Referent::Object(view.id)))
                .filter_map(|id| env.object(id))
                .filter(|o| o.characteristics.subtypes.contains(kind))
                .count(),
        ),
        ObjectAttr::IsType(kind) => i64::from(view.characteristics.card_types.contains(kind)),
        ObjectAttr::KeywordSum(id) => {
            let numbers = view
                .characteristics
                .abilities
                .iter()
                .filter_map(|a| match a {
                    fineprint_dsl::ability::AbilityAST::Keyword(k) if k.keyword == *id => {
                        k.params.as_ref()?.get("n")?.as_i64()
                    }
                    _ => None,
                });
            sat_sum(numbers)
        }
    }
}

/// The counters of `kind`, or of all kinds together for `*`.
pub(crate) fn counters_of_kind(held: &BTreeMap<String, i64>, kind: &str) -> i64 {
    if kind == "*" {
        return held.values().copied().fold(0, i64::saturating_add);
    }
    held.get(kind).copied().unwrap_or(0)
}

/// `MATH(op, lhs, rhs)` over integers (REQ-CORE-006): saturating add/sub/mul; floor and
/// ceiling division (saturating for `i64::MIN / -1`).
fn math(op: MathOp, l: i64, r: i64) -> Result<i64, InterpError> {
    Ok(match op {
        MathOp::Add => l.saturating_add(r),
        MathOp::Sub => l.saturating_sub(r),
        MathOp::Mul => l.saturating_mul(r),
        MathOp::DivFloor | MathOp::DivCeil => {
            if r == 0 {
                return Err(InterpError::DivisionByZero);
            }
            let (Some(q), Some(rem)) = (l.checked_div(r), l.checked_rem(r)) else {
                // Only i64::MIN / -1 overflows: the exact quotient is above i64::MAX.
                return Ok(i64::MAX);
            };
            let exact = rem == 0;
            let negative = (rem < 0) != (r < 0);
            match op {
                MathOp::DivFloor if !exact && negative => q.saturating_sub(1),
                MathOp::DivCeil if !exact && !negative => q.saturating_add(1),
                _ => q,
            }
        }
        MathOp::Min => l.min(r),
        MathOp::Max => l.max(r),
    })
}

/// The values of `attr` that one object has, each once (CR 205.3m for creature types).
fn distinct_values(attr: DistinctAttr, view: &ObjectView) -> BTreeSet<String> {
    let c = &view.characteristics;
    match attr {
        DistinctAttr::CardType => c.card_types.iter().cloned().collect(),
        DistinctAttr::Subtype => c.subtypes.iter().cloned().collect(),
        DistinctAttr::Supertype => c.supertypes.iter().cloned().collect(),
        DistinctAttr::Name => c.names.iter().cloned().collect(),
        DistinctAttr::CreatureType => fineprint_dsl::vocab::RulesVocabulary::bundled()
            .map(|vocab| {
                let types = c.subtypes.iter();
                types
                    .filter(|name| vocab.is_subtype_of("Creature", name))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default(),
        DistinctAttr::Color => (0..5u8)
            .filter(|bit| c.colors.bits() & (1 << bit) != 0)
            .map(|bit| bit.to_string())
            .collect(),
        DistinctAttr::ManaValue => BTreeSet::from([view.mana_value.to_string()]),
        // CR 202.1. The order of the symbols makes no difference.
        DistinctAttr::ManaCost => (c.mana_cost.iter())
            .map(|cost| {
                let mut symbols: Vec<String> =
                    cost.symbols().iter().map(ToString::to_string).collect();
                symbols.sort();
                symbols.concat()
            })
            .collect(),
        DistinctAttr::CounterKind => (view.counters.iter())
            .filter(|(_, n)| **n > 0)
            .map(|(kind, _)| kind.clone())
            .collect(),
        DistinctAttr::Power => view.power.iter().map(i64::to_string).collect(),
        DistinctAttr::Toughness => view.toughness.iter().map(i64::to_string).collect(),
    }
}

/// The number of distinct values of `attr` among the views.
fn distinct(attr: DistinctAttr, views: &[ObjectView]) -> i64 {
    match attr {
        DistinctAttr::CardType
        | DistinctAttr::Subtype
        | DistinctAttr::Supertype
        | DistinctAttr::Name => {
            let set: BTreeSet<&String> = views
                .iter()
                .flat_map(|v| {
                    let c = &v.characteristics;
                    match attr {
                        DistinctAttr::CardType => &c.card_types,
                        DistinctAttr::Subtype => &c.subtypes,
                        DistinctAttr::Supertype => &c.supertypes,
                        _ => &c.names,
                    }
                })
                .collect();
            len_i64(set.len())
        }
        DistinctAttr::CounterKind => {
            let set: BTreeSet<&String> = views
                .iter()
                .flat_map(|v| &v.counters)
                .filter_map(|(kind, n)| (*n > 0).then_some(kind))
                .collect();
            len_i64(set.len())
        }
        // CR 205.3m. Artifact, enchantment and land types are no creature types.
        DistinctAttr::CreatureType => {
            let Ok(vocab) = fineprint_dsl::vocab::RulesVocabulary::bundled() else {
                return 0;
            };
            let set: BTreeSet<&String> = views
                .iter()
                .flat_map(|v| &v.characteristics.subtypes)
                .filter(|name| vocab.is_subtype_of("Creature", name))
                .collect();
            len_i64(set.len())
        }
        DistinctAttr::Color => {
            let bits = views
                .iter()
                .fold(0_u8, |acc, v| acc | v.characteristics.colors.bits());
            i64::from((bits & 0b1_1111).count_ones())
        }
        DistinctAttr::ManaValue => len_i64(
            views
                .iter()
                .map(|v| v.mana_value)
                .collect::<BTreeSet<i64>>()
                .len(),
        ),
        DistinctAttr::ManaCost => {
            let all = views.iter().flat_map(|v| distinct_values(attr, v));
            len_i64(all.collect::<BTreeSet<String>>().len())
        }
        DistinctAttr::Power => len_i64(
            views
                .iter()
                .filter_map(|v| v.power)
                .collect::<BTreeSet<i64>>()
                .len(),
        ),
        DistinctAttr::Toughness => len_i64(
            views
                .iter()
                .filter_map(|v| v.toughness)
                .collect::<BTreeSet<i64>>()
                .len(),
        ),
    }
}

/// The distinct players a player selector resolves to, in first-occurrence order (none
/// resolved: empty). A selector used by a HISTORY query is a set of players: each is counted
/// once however often the selector names it (REQ-DSL-003; a modelling choice, no CR rule).
/// What a player did before leaving the game still happened, so those who left are named too.
fn players_of(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    sel: &PlayerSelectorAST,
) -> Result<Vec<PlayerId>, InterpError> {
    let found = resolve_players(env, ctx, sel)?;
    let ignored = found.ignored;
    let departed = env.departed_players().into_iter().filter(|&p| match sel {
        PlayerSelectorAST::Ref(ReferenceAST::EachOpponent) => env.opponents(p, ctx.controller),
        PlayerSelectorAST::Players(PlayerGroup::AllPlayers) => true,
        PlayerSelectorAST::Players(PlayerGroup::OtherPlayers) => p != ctx.controller,
        PlayerSelectorAST::Players(PlayerGroup::YourTeam) => {
            p == ctx.controller || !env.opponents(p, ctx.controller)
        }
        PlayerSelectorAST::Players(PlayerGroup::Teammates) => {
            p != ctx.controller && !env.opponents(p, ctx.controller)
        }
        _ => ignored.contains(&Ignored::Gone(Referent::Player(p))),
    });
    let mut seen = BTreeSet::new();
    let all = found.items.into_iter().chain(departed);
    Ok(all.filter(|p| seen.insert(*p)).collect())
}

/// Whether the player is the monarch, has the initiative or is a defending player.
pub(super) fn holds_designation(env: &dyn InterpEnv, player: PlayerId, kind: &str) -> bool {
    let key = match kind {
        "monarch" => "controller.monarch",
        "initiative" => "controller.initiative",
        "defending" => "controller.defending",
        _ => return false,
    };
    env.condition_fact(player, key).is_some_and(|n| n > 0)
}

/// The verb of `cost.object.<verb>.type.<name>`, for the payments that record a type.
fn paid_type_verb(key: &str) -> Option<&str> {
    let (verb, rest) = key.strip_prefix("cost.object.")?.split_once('.')?;
    let quality = rest.starts_with("type.")
        || matches!(rest, "designation.modified" | "designation.suspected")
        || matches!(
            rest,
            "color.white" | "color.blue" | "color.black" | "color.red" | "color.green"
        );
    (quality
        && matches!(
            verb,
            "sacrificed" | "discarded" | "tapped" | "exiled" | "returned"
        ))
    .then_some(verb)
}

/// `HISTORY(query)`, answered from the history ledger for the current turn and from the
/// environment's per-turn lists (REQ-DSL-003).
fn eval_history(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    q: &HistoryAST,
) -> Result<i64, InterpError> {
    let turn = env.turn_number();
    let ledger = |stat: HistoryStat, player: Option<PlayerId>| {
        env.history().query(&LedgerQuery {
            stat,
            scope: HistoryScope::Turn(turn),
            player,
        })
    };
    let per_player = |stat: HistoryStat, sel: &PlayerSelectorAST| -> Result<i64, InterpError> {
        Ok(sat_sum(
            players_of(env, ctx, sel)?
                .into_iter()
                .map(|p| ledger(stat, Some(p))),
        ))
    };
    match q {
        HistoryAST::SpellsCastThisTurn {
            player,
            condition: None,
        } => match player {
            None => Ok(ledger(HistoryStat::SpellsCast, None)),
            Some(sel) => per_player(HistoryStat::SpellsCast, sel),
        },
        HistoryAST::SpellsCastThisTurn {
            player,
            condition: Some(pred),
        } => {
            // No player selector: every caster counts, as in the unconditioned ledger query.
            let casters: Option<Vec<PlayerId>> = match player {
                None => None,
                Some(sel) => Some(players_of(env, ctx, sel)?),
            };
            let mut n = 0_i64;
            for (caster, view) in env.spells_cast_this_turn() {
                if casters.as_ref().is_none_or(|c| c.contains(&caster))
                    && eval_predicate_object(env, ctx, pred, &view)?
                {
                    n = n.saturating_add(1);
                }
            }
            Ok(n)
        }
        // CR 601.2i, 608.2i.
        HistoryAST::SpellsCastSinceYourLastTurn { player, condition } => {
            use fineprint_dsl::expr::DamageTurns;
            let who = players_of(env, ctx, player)?;
            let log = env
                .event_log()
                .ok_or_else(|| InterpError::UnboundVariable("SPELLS_CAST".into()))?;
            // The turn after the last one that the player had before this one.
            let since = Some(DamageTurns::SinceYourLastTurn);
            let first = damage_turns(env, ctx, log, since).0.saturating_sub(1);
            let Some(record) = env.chronicle() else {
                return Ok(0);
            };
            let mut n = 0_i64;
            for (_, caster, id) in record.casts.iter().filter(|cast| cast.0 >= first) {
                let fits = match condition {
                    None => true,
                    Some(pred) => {
                        // As it was on the stack.
                        let was = env.lki(*id).or_else(|| env.object(*id));
                        match was {
                            Some(view) => eval_predicate_object(env, ctx, pred, &view)?,
                            None => false,
                        }
                    }
                };
                if who.contains(caster) && fits {
                    n = n.saturating_add(1);
                }
            }
            Ok(n)
        }
        HistoryAST::LifeLostThisTurn { player } => per_player(HistoryStat::LifeLost, player),
        HistoryAST::LifeGainedThisTurn { player } => per_player(HistoryStat::LifeGained, player),
        HistoryAST::CardsDrawnThisTurn { player } => per_player(HistoryStat::CardsDrawn, player),
        HistoryAST::PermanentsSacrificedThisTurn { condition } => {
            let mut count = 0_i64;
            for view in env.permanents_sacrificed_this_turn() {
                if let Some(pred) = condition
                    && !eval_predicate_object(env, ctx, pred, view)?
                {
                    continue;
                }
                count = count.saturating_add(1);
            }
            Ok(count)
        }
        HistoryAST::CountersPutThisTurn {
            kind,
            by,
            condition,
        } => {
            let by = match by {
                Some(by) => Some(players_of(env, ctx, by)?),
                None => None,
            };
            let Some(record) = env.chronicle() else {
                return Ok(0);
            };
            let objects: BTreeSet<ObjectId> =
                record.counters.keys().map(|(id, _, _)| *id).collect();
            let mut count = 0_i64;
            for id in objects {
                if let Some(pred) = condition {
                    let Some(view) = known_view(env, id) else {
                        continue;
                    };
                    if !eval_predicate_object(env, ctx, pred, &view)? {
                        continue;
                    }
                }
                count =
                    count.saturating_add(record.counters_on(id, kind.as_deref(), by.as_deref()));
            }
            Ok(count)
        }
        // CR 106.12. Counted by the host as each land is tapped for mana.
        HistoryAST::LandsTappedForManaThisTurn { player } => {
            let who = players_of(env, ctx, player)?;
            Ok(env.chronicle().map_or(0, |record| {
                sat_sum(
                    record
                        .deeds
                        .iter()
                        .filter(|((p, deed), _)| {
                            who.contains(p) && deed == super::chronicle::LANDS_TAPPED
                        })
                        .map(|(_, n)| *n),
                )
            }))
        }
        HistoryAST::SearchedLibraryThisTurn {
            player,
            own_library,
        } => {
            let who = players_of(env, ctx, player)?;
            Ok(env.chronicle().map_or(0, |record| {
                sat_sum(
                    record
                        .searches
                        .iter()
                        .filter(|((p, own), _)| {
                            who.contains(p) && own_library.is_none_or(|wanted| wanted == *own)
                        })
                        .map(|(_, n)| *n),
                )
            }))
        }
        // CR 701.9. Whatever zone the card went to.
        HistoryAST::CardsDiscardedThisTurn { player } => {
            let who = players_of(env, ctx, player)?;
            let turn = env.turn_number();
            Ok(env.event_log().map_or(0, |log| {
                sat_sum(
                    who.iter()
                        .map(|&p| crate::layers::statics::discards(log, turn, p)),
                )
            }))
        }
        HistoryAST::ScriedOrSurveilledThisTurn { player, action } => {
            use fineprint_dsl::expr::LibraryLook;
            let who = players_of(env, ctx, player)?;
            Ok(env.chronicle().map_or(0, |record| {
                sat_sum(
                    record
                        .looks
                        .iter()
                        .filter(|((p, surveil), _)| {
                            who.contains(p)
                                && match action {
                                    None => true,
                                    Some(LibraryLook::Scry) => !surveil,
                                    Some(LibraryLook::Surveil) => *surveil,
                                }
                        })
                        .map(|(_, n)| *n),
                )
            }))
        }
        HistoryAST::PermanentsEnteredThisTurn {
            condition,
            per,
            turns,
        } => {
            let mut players = BTreeMap::new();
            let mut count = 0_i64;
            let entered = if turns.is_some() {
                env.permanents_entered_last_turn()
            } else {
                env.permanents_entered_this_turn()
            };
            for view in entered {
                if let Some(pred) = condition
                    && !eval_predicate_object(env, ctx, pred, view)?
                {
                    continue;
                }
                if let Some(p) = view.controller {
                    let n: &mut i64 = players.entry(p).or_default();
                    *n = n.saturating_add(1);
                }
                count = count.saturating_add(1);
            }
            Ok(match per {
                Some(per) => greatest(env, ctx, *per, &players),
                None => count,
            })
        }
        HistoryAST::CreaturesDiedThisTurn { condition } => {
            let mut n = 0_i64;
            for view in env.creatures_died_this_turn() {
                let holds = match condition {
                    Some(pred) => eval_predicate_object(env, ctx, pred, &view)?,
                    None => true,
                };
                if holds {
                    n = n.saturating_add(1);
                }
            }
            Ok(n)
        }
        HistoryAST::ZoneChangesThisTurn {
            from,
            to,
            arrived,
            condition,
            per,
        } => zone_changes_this_turn(env, ctx, (*from, *to), *arrived, condition.as_ref(), *per),
        HistoryAST::DamageThisTurn(query) => damage_history(env, ctx, query),
        HistoryAST::ManaSpentToCast {
            reference,
            color,
            source,
        } => {
            let color = match color {
                Some(w) => Some(resolve_word(env, ctx, w)?),
                None => None,
            };
            // CR 608.2h. The spell named by a cast trigger can leave
            // the stack before that trigger asks about its payment.
            let items = if matches!(reference, ReferenceAST::Bound { var } if matches!(var.as_str(),"$triggerSubject"|"$boonSubject"|"$scheduledObject"))
            {
                information_sources(env, ctx, reference)?
            } else {
                resolve_reference(env, ctx, reference)?.items
            };
            Ok(sat_sum(items.into_iter().filter_map(|r| match r {
                Referent::Object(id) => Some(match source {
                    // CR 106.3. "Mana produced by this".
                    Some(source) if source == "this" => ctx.source.map_or(0, |this| {
                        env.mana_spent_from(id, &format!("by.{}", this.get()))
                    }),
                    Some(source) => env.mana_spent_from(id, source),
                    None => env.mana_spent_to_cast(id, color.as_deref()),
                }),
                Referent::Player(_) => None,
            })))
        }
    }
}
