// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Which values of an X that a player chooses (CR 107.3f) make an instruction exceed a work limit
//! of the engine, as far as the definition alone tells (REQ-ING-010).
//!
//! Registration refuses a definition for which there is such a value. Counts that read the state of
//! the match are not judged.
use super::payments::own_cost;
use super::symbols::{has_x, mana_has_x};
use super::undefined_x::{MAX_CHOSEN_X, uses_x};
use crate::effects::{MAX_REPEAT, MAX_REPEATED_EVENTS};
use crate::interp::eval_of_x;
use fineprint_dsl::ability::{
    AbilityAST, CostAST, ModeSetAST, RuleKind, RuleModification, StaticEffect, TargetSlotAST,
};
use fineprint_dsl::card::{CardDefinitionDSL, CardFaceDSL};
use fineprint_dsl::effect::{DesignationValue, Instruction};
use fineprint_dsl::expr::ValueExpressionAST;

/// A count of the instruction `op` that is refused above `limit`.
pub(super) struct Limited<'a> {
    op: &'static str,
    count: &'a ValueExpressionAST,
    limit: i64,
}

/// The instruction bodies inside `i` that are carried out with the same X, those of delayed and
/// reflexive triggers included (CR 107.3n). An ability that an object gains has its own X
/// (CR 107.3j).
fn bodies(i: &Instruction) -> Vec<&[Instruction]> {
    use Instruction::*;
    match i {
        If {
            then, otherwise, ..
        } => std::iter::once(then.as_slice())
            .chain(otherwise.as_deref())
            .collect(),
        ForEach { body, .. }
        | Repeat { body, .. }
        | RepeatWhile { body, .. }
        | May { body, .. }
        | Unless { body, .. } => vec![body],
        ChooseMode { modes, .. } => modes.iter().map(|m| m.effect.as_slice()).collect(),
        CreateDelayedTrigger { effect, .. } => vec![effect],
        ReflexiveTrigger {
            if_action_taken,
            effect,
        } => vec![if_action_taken, effect],
        _ => vec![],
    }
}

/// Every instruction of `effect`, nested ones included, in written order. Without recursion, so
/// the depth of the input doesn't matter (R12).
fn every(effect: &[Instruction]) -> impl Iterator<Item = &Instruction> {
    let mut todo: Vec<&Instruction> = effect.iter().rev().collect();
    std::iter::from_fn(move || {
        let i = todo.pop()?;
        for body in bodies(i).into_iter().rev() {
            todo.extend(body.iter().rev());
        }
        Some(i)
    })
}

/// The counts in `effect` that have a limit.
pub(super) fn limited(effect: &[Instruction]) -> Vec<Limited<'_>> {
    every(effect)
        .filter_map(|i| {
            let (count, limit) = match i {
                Instruction::Draw { count, .. } => (count, MAX_REPEATED_EVENTS),
                Instruction::Repeat { times, .. } => (times, MAX_REPEAT),
                Instruction::CreatePredefinedToken { count, .. } => {
                    (count.as_ref()?, MAX_REPEATED_EVENTS)
                }
                // All the counters that the tokens get are put in one batch, an event for each
                // token and kind, and a batch has the same limit.
                Instruction::CreateToken {
                    count, modifiers, ..
                } => {
                    let kinds = modifiers
                        .as_ref()
                        .and_then(|m| m.get("counters")?.as_object())
                        .map_or(1, |kinds| kinds.len().max(1));
                    let kinds = i64::try_from(kinds).unwrap_or(i64::MAX);
                    (count, MAX_REPEATED_EVENTS / kinds)
                }
                _ => return None,
            };
            let op = i.name();
            Some(Limited { op, count, limit })
        })
        .collect()
}

/// The first of `counts` that is above its limit with X = `x`, and its value.
pub(super) fn exceeded<'a, 'b>(
    counts: &'b [Limited<'a>],
    x: u64,
) -> Option<(&'b Limited<'a>, i64)> {
    let x = i64::try_from(x).ok()?;
    counts
        .iter()
        .find_map(|c| Some((c, eval_of_x(c.count, x).filter(|n| *n > c.limit)?)))
}

/// Whether a cost to cast a spell with this face has an {X}, so that the X in its text is not one
/// that CR 107.3f lets a player choose: the mana cost, an additional cost that is always
/// announced, and with `any` every alternative or additional cost.
pub(super) fn casting_cost_has_x(face: &CardFaceDSL, any: bool) -> bool {
    let supplies = |r: &RuleModification| {
        let kind = match r.kind {
            RuleKind::AdditionalCostRequire => {
                any || r.params.get("keyword").is_some_and(|k| k.is_string())
                    && !r.params.contains_key("onlyWithPermission")
            }
            RuleKind::AltCostGrant => any,
            _ => false,
        };
        kind && own_cost(r) && r.cost.as_deref().is_some_and(has_x)
    };
    let of = |a: &AbilityAST| match a {
        AbilityAST::Static(a) => {
            (any || a.base.condition.is_none())
                && a.effects
                    .iter()
                    .any(|e| matches!(e, StaticEffect::Rule(r) if supplies(r)))
        }
        _ => false,
    };
    face.mana_cost.as_ref().is_some_and(mana_has_x)
        || face.abilities.iter().any(|a| match a {
            AbilityAST::Keyword(k) => super::combat::ALL_KEYWORDS
                .expand(k)
                .is_ok_and(|e| e.abilities.iter().any(of)),
            a => of(a),
        })
}

/// Refuses the ability if its controller chooses its X and some value, in some mode, makes a count
/// exceed its limit. The fault names the greatest such value.
fn check(
    targets: &Option<Vec<TargetSlotAST>>,
    modes: &Option<ModeSetAST>,
    effect: &[Instruction],
) -> Result<(), String> {
    let judge = |effects: [&[Instruction]; 2], targets: [&Option<Vec<TargetSlotAST>>; 2]| {
        if !targets.iter().any(uses_x) && !effects.iter().any(uses_x) {
            return Ok(());
        }
        let counts: Vec<_> = effects.into_iter().flat_map(limited).collect();
        let worst = (0..=MAX_CHOSEN_X)
            .rev()
            .find_map(|x| exceeded(&counts, x).map(|(c, n)| (x, c, n)));
        worst.map_or(Ok(()), |(x, c, n)| {
            Err(format!(
                "with X = {x}: {} count {n} is above the limit of {}",
                c.op, c.limit
            ))
        })
    };
    judge([effect, &[]], [targets, &None])?;
    modes
        .iter()
        .flat_map(|set| &set.modes)
        // CR 107.3a. A cost of the mode announces X.
        .filter(|m| !m.cost.as_deref().is_some_and(has_x))
        .try_for_each(|m| judge([effect, &m.effect], [targets, &m.targets]))
}

/// REQ-ING-010, CR 107.3f. Refuses a definition with a spell, activated or triggered ability whose
/// controller can choose an X that the engine can't carry out. An X that a cost supplies, or that
/// belongs to an ability the object only gains (CR 107.3j), is not chosen.
pub(crate) fn check_chosen_x(d: &CardDefinitionDSL) -> Result<(), String> {
    d.faces.iter().try_for_each(|face| {
        // CR 702.169a. A keyword can stand for an ability that the definition states.
        let expanded: Vec<AbilityAST> = face
            .abilities
            .iter()
            .filter_map(|a| match a {
                AbilityAST::Keyword(k) => super::combat::ALL_KEYWORDS.expand(k).ok(),
                _ => None,
            })
            .flat_map(|e| e.abilities)
            .collect();
        // CR 701.37c. "Becomes monstrous" abilities use the X of the ability that did it.
        let monstrous = face.abilities.iter().any(|a| {
            matches!(a, AbilityAST::Activated(a) if every(&a.effect).any(|i| matches!(i,
                Instruction::SetDesignation { kind, value: DesignationValue::Name(x), .. }
                    if kind == "Monstrous" && x == "X")))
        });
        let mana = face.mana_cost.as_ref().is_some_and(mana_has_x);
        let supplied = |any| casting_cost_has_x(face, any);
        let cost_uses_x = |cost: &[CostAST]| has_x(cost) || cost.iter().any(uses_x);
        face.abilities
            .iter()
            .chain(&expanded)
            .try_for_each(|a| match a {
                AbilityAST::Spell(a) if !supplied(false) => check(&a.targets, &a.modes, &a.effect),
                AbilityAST::Activated(a) if !mana && !cost_uses_x(&a.cost) => {
                    check(&a.targets, &a.modes, &a.effect)
                }
                AbilityAST::Triggered(a)
                    if !supplied(true)
                        && !(monstrous
                            && serde_json::to_string(&a.trigger)
                                .is_ok_and(|t| t.contains("\"Monstrous\""))) =>
                {
                    check(&a.targets, &a.modes, &a.effect)
                }
                _ => Ok(()),
            })
    })
}
