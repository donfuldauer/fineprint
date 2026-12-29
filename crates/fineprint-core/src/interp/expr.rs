// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Predicates and integer value expressions (REQ-DSL-003, REQ-CORE-006).

use std::collections::BTreeSet;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::expr::{
    Cmp, DistinctAttr, HistoryQuery as HistoryAST, MathOp, ObjectAttr, ObjectSelectorAST,
    PlayerAttr, PlayerSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST, WordRef, Zone,
};

use super::resolve::{resolve_players, resolve_reference, select_objects, view_of};
use super::types::{
    EvalContext, Ignored, InterpEnv, InterpError, ObjectView, PlayerStat, Referent,
};
use crate::events::{HistoryQuery as LedgerQuery, HistoryScope, HistoryStat};
use crate::memory::ChoiceValue;

/// The subject a predicate is tested on.
#[derive(Clone, Copy)]
enum Subject<'a> {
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
fn color_bit(word: &str) -> Option<u8> {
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

// CR 120.1, 400.7, 614.6. Query executed events, including damage
// that caused no marks, using exact identities on both sides.
fn damage_this_turn(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    candidate: ObjectId,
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
        let dealt = source == Some(candidate);
        let received = target == DamageTarget::Object(candidate);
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

// CR 105.2, 201.2, 205.2, 205.3. An empty set shares nothing,
// even with another empty set. Only subtypes of the requested class
// participate, regardless of the combination of card types.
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
        PredicateAST::IsColorless => obj(&|s| s.characteristics.colors.bits() == 0),
        PredicateAST::IsMulticolored => obj(&|s| s.characteristics.colors.bits().count_ones() >= 2),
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
        PredicateAST::DamageThisTurn { role, combat } => match subject {
            Subject::Object(s) => damage_this_turn(env, ctx, s.id, role, *combat)?,
            Subject::Player(_) => false,
        },
        PredicateAST::WasCast => obj(&|s| s.was_cast),
        PredicateAST::HasManaSymbol { symbol } => obj(&|s| {
            s.characteristics
                .mana_cost
                .as_ref()
                .is_some_and(|cost| cost.symbols().contains(symbol))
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
            }
            Subject::Player(_) => false,
        },
        PredicateAST::HasColor { value } => match subject {
            Subject::Object(s) => {
                let word = resolve_word(env, ctx, value)?;
                color_bit(&word).is_some_and(|bit| s.characteristics.colors.bits() & bit != 0)
            }
            Subject::Player(_) => false,
        },
        PredicateAST::HasKeyword { keyword } => obj(&|s| s.keywords.contains(keyword)),
        PredicateAST::HasDesignation { kind } => obj(&|s| s.designations.contains(kind)),
        PredicateAST::HasCounter { kind, compare: c } => match subject {
            Subject::Object(s) => {
                let n = s.counters.get(kind).copied().unwrap_or(0);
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
            Subject::Object(s) => compare(*cmp, s.mana_value, eval_value(env, ctx, value)?),
            Subject::Player(_) => false,
        },
        PredicateAST::Power { cmp, value } | PredicateAST::Toughness { cmp, value } => {
            match subject {
                Subject::Object(s) => {
                    let rhs = eval_value(env, ctx, value)?;
                    let own = if matches!(p, PredicateAST::Power { .. }) {
                        s.power
                    } else {
                        s.toughness
                    };
                    own.is_some_and(|n| compare(*cmp, n, rhs))
                }
                Subject::Player(_) => false,
            }
        }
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
        ValueExpressionAST::Count(sel) => Ok(len_i64(select_objects(env, ctx, sel)?.items.len())),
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
            let players: Vec<PlayerId> = resolve_reference(env, ctx, reference)?
                .items
                .into_iter()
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
                PlayerAttr::Counters(kind) => PlayerStat::Counters(kind.clone()),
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
            // Absent power and toughness are not numeric observations. In particular,
            // a land does not raise the greatest negative power to zero.
            let values = select_objects(env, ctx, selector)?
                .items
                .into_iter()
                .filter_map(|id| reference_view(env, ctx, source_lki, id))
                .filter_map(|v| match attr {
                    AggregateAttr::Power => v.power,
                    AggregateAttr::Toughness => v.toughness,
                    AggregateAttr::ManaValue => Some(v.mana_value),
                    // CR 107.4, 700.5. A hybrid symbol is one matching symbol,
                    // even when two colored components appear on it.
                    AggregateAttr::ManaSymbols => color.as_ref().map(|color| {
                        v.characteristics.mana_cost.as_ref().map_or(0, |cost| {
                            cost.symbols()
                                .iter()
                                .filter(|symbol| symbol_has_color(&symbol.to_string(), color))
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
        ValueExpressionAST::Distinct { attr, selector } => {
            // The same lookup policy as ATTR: a SOURCE_LKI selector reads the captured view of
            // the source (CR 608.2h, CR 113.7a, CR 608.2b).
            let source_lki = matches!(&**selector, ObjectSelectorAST::Ref(ReferenceAST::SourceLki));
            let views: Vec<ObjectView> = select_objects(env, ctx, selector)?
                .items
                .into_iter()
                .filter_map(|id| reference_view(env, ctx, source_lki, id))
                .collect();
            Ok(distinct(*attr, &views))
        }
        ValueExpressionAST::History(q) => eval_history(env, ctx, q),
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
        ValueExpressionAST::Memory(key) if key == "resolution.lifeLostThisWay" => {
            Ok(env.life_lost_this_way())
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
fn information_sources(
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

/// One characteristic of an object as an integer (a missing power or toughness counts as 0,
/// CR 208.5).
fn object_attr(env: &dyn InterpEnv, view: &ObjectView, attr: &ObjectAttr) -> i64 {
    match attr {
        // CR 208.5: a missing value counts as 0.
        ObjectAttr::Power => view.power.unwrap_or(0),
        ObjectAttr::Toughness => view.toughness.unwrap_or(0),
        ObjectAttr::Loyalty => view.loyalty.unwrap_or(0),
        ObjectAttr::Defense => view.defense.unwrap_or(0),
        ObjectAttr::ManaValue => view.mana_value,
        ObjectAttr::BlockerCount => env.blocker_count(view.id),
        ObjectAttr::ColorCount => i64::from(view.characteristics.colors.bits().count_ones()),
        ObjectAttr::Counters(kind) => view.counters.get(kind).copied().unwrap_or(0),
    }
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
fn players_of(
    env: &dyn InterpEnv,
    ctx: &EvalContext,
    sel: &PlayerSelectorAST,
) -> Result<Vec<PlayerId>, InterpError> {
    let mut seen = BTreeSet::new();
    Ok(resolve_players(env, ctx, sel)?
        .items
        .into_iter()
        .filter(|p| seen.insert(*p))
        .collect())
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
        HistoryAST::PermanentsEnteredThisTurn { condition } => {
            let mut count = 0_i64;
            for view in env.permanents_entered_this_turn() {
                if let Some(pred) = condition
                    && !eval_predicate_object(env, ctx, pred, view)?
                {
                    continue;
                }
                count = count.saturating_add(1);
            }
            Ok(count)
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
        HistoryAST::ManaSpentToCast { reference, color } => {
            let color = match color {
                Some(w) => Some(resolve_word(env, ctx, w)?),
                None => None,
            };
            let items = resolve_reference(env, ctx, reference)?.items;
            Ok(sat_sum(items.into_iter().filter_map(|r| match r {
                Referent::Object(id) => Some(env.mana_spent_to_cast(id, color.as_deref())),
                Referent::Player(_) => None,
            })))
        }
    }
}
