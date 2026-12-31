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
        DealDamageGroup { body }
        | LibraryUntil { body, .. }
        | RandomTrial { body, .. }
        | FollowDamage { body, .. }
        | FollowMove { body, .. }
        | ChooseFrom { body, .. }
        | ForEach { body, .. }
        | Repeat {
            body, with_x: None, ..
        }
        | RepeatWhile { body, .. }
        | May { body, .. } => vec![body],
        Repeat {
            with_x: Some(_), ..
        }
        | Unless {
            cost_x: Some(_), ..
        } => Vec::new(),
        Unless { body, if_paid, .. } => std::iter::once(body.as_slice())
            .chain(if_paid.as_deref())
            .collect(),
        ChooseMode { modes, .. } => modes.iter().map(|m| m.effect.as_slice()).collect(),
        CreateDelayedTrigger { effect, .. } => vec![effect],
        Regenerate {
            then: Some(then), ..
        } => vec![then],
        ReflexiveTrigger {
            if_action_taken,
            effect,
            modes,
            ..
        } => {
            let chosen = modes.iter().flat_map(|set| &set.modes);
            [if_action_taken.as_slice(), effect]
                .into_iter()
                .chain(chosen.map(|m| m.effect.as_slice()))
                .collect()
        }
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
                // The batch that puts the counters of the tokens always fits its own budget,
                // whatever the number of counter kinds.
                Instruction::CreateToken { count, .. } => (count, MAX_REPEATED_EVENTS),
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

/// Whether some cost to cast a spell with this face has an {X}: its mana cost, or an alternative or
/// additional cost, paid or not. Then a bare X in the text of the object is not one that CR 107.3f
/// lets a player choose, in any of its abilities (CR 107.3i); without a value it is 0 (CR 107.2).
pub(super) fn casting_cost_has_x(face: &CardFaceDSL) -> bool {
    let supplies = |r: &RuleModification| {
        matches!(
            r.kind,
            RuleKind::AdditionalCostRequire | RuleKind::AltCostGrant
        ) && own_cost(r)
            && r.cost.as_deref().is_some_and(has_x)
    };
    let of = |a: &AbilityAST| match a {
        AbilityAST::Static(a) => a
            .effects
            .iter()
            .any(|e| matches!(e, StaticEffect::Rule(r) if supplies(r))),
        // The cost of a mode is an additional cost of the spell.
        AbilityAST::Spell(a) => a
            .modes
            .iter()
            .flat_map(|set| &set.modes)
            .any(|m| m.cost.as_deref().is_some_and(has_x)),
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
        if casting_cost_has_x(face) {
            return Ok(());
        }
        let cost_uses_x = |cost: &[CostAST]| has_x(cost) || cost.iter().any(uses_x);
        face.abilities
            .iter()
            .chain(&expanded)
            .try_for_each(|a| match a {
                AbilityAST::Spell(a) => check(&a.targets, &a.modes, &a.effect),
                AbilityAST::Activated(a) if !cost_uses_x(&a.cost) => {
                    check(&a.targets, &a.modes, &a.effect)
                }
                AbilityAST::Triggered(a)
                    if !(monstrous
                        && serde_json::to_string(&a.trigger)
                            .is_ok_and(|t| t.contains("\"Monstrous\""))) =>
                {
                    check(&a.targets, &a.modes, &a.effect)
                }
                _ => Ok(()),
            })
    })
}
