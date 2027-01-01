// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A cost that is paid several times at once (CR 702.24a).
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::expr::{MathOp, ValueExpressionAST};
use fineprint_dsl::mana::{MAX_GENERIC, ManaCostDSL, ManaSymbol};

/// The most symbols or single actions of a repeated cost. A longer one counts as unpayable.
const MAX_ITEMS: usize = 1000;

/// `n` times `value`.
fn product(value: &ValueExpressionAST, n: u64) -> Option<ValueExpressionAST> {
    let n = i64::try_from(n).ok()?;
    Some(match value {
        ValueExpressionAST::Literal(v) => ValueExpressionAST::Literal(v.checked_mul(n)?),
        _ if n == 1 => value.clone(),
        _ => ValueExpressionAST::Math {
            op: MathOp::Mul,
            lhs: Box::new(value.clone()),
            rhs: Box::new(ValueExpressionAST::Literal(n)),
        },
    })
}

/// `mana` paid `n` times: the generic mana is multiplied, every other symbol is repeated.
fn mana_times(mana: &ManaCostDSL, n: u64) -> Option<ManaCostDSL> {
    let mut out = Vec::new();
    for &symbol in mana.symbols() {
        if let ManaSymbol::Generic(one) = symbol {
            let all = u64::from(one).checked_mul(n)?;
            let all = u32::try_from(all).ok().filter(|&all| all <= MAX_GENERIC)?;
            out.push(ManaSymbol::Generic(all));
            continue;
        }
        let n = usize::try_from(n).ok()?;
        if out.len().checked_add(n)? > MAX_ITEMS {
            return None;
        }
        out.extend(std::iter::repeat_n(symbol, n));
    }
    ManaCostDSL::new(out).ok()
}

/// `cost` paid `times` times as one cost; nothing if it is paid no time at all. `None` if it can't
/// be paid so often: a source taps or untaps only once, and there is a limit to the number of
/// single payments.
pub(crate) fn repeated_cost(cost: &[CostAST], times: u64) -> Option<Vec<CostAST>> {
    if times == 0 {
        return Some(vec![]);
    }
    let mut out = Vec::new();
    for item in cost {
        let mut whole = item.clone();
        match &mut whole {
            CostAST::PayMana { mana } | CostAST::Waterbend { mana, .. } => {
                *mana = mana_times(mana, times)?;
            }
            CostAST::PayLife { amount }
            | CostAST::PayEnergy { amount }
            | CostAST::Mill { amount }
            | CostAST::RemoveCounters { amount, .. }
            | CostAST::RemoveSelectedCounters { amount, .. }
            | CostAST::PutCounters { amount, .. } => *amount = product(amount, times)?,
            CostAST::PlayersGainLife { amount, choose, .. } if *choose != Some(true) => {
                *amount = product(amount, times)?;
            }
            CostAST::TapObjects { count, .. }
            | CostAST::UntapObjects { count, .. }
            | CostAST::Sacrifice { count, .. }
            | CostAST::Discard { count, .. }
            | CostAST::RevealMany { count, .. }
            | CostAST::BeholdMany { count, .. }
            | CostAST::ReturnManyToHand { count, .. }
            | CostAST::ExileFromZone {
                count: Some(count), ..
            } => *count = product(count, times)?,
            CostAST::ReturnToHand { selector } => {
                whole = CostAST::ReturnManyToHand {
                    selector: selector.clone(),
                    count: ValueExpressionAST::Literal(i64::try_from(times).ok()?),
                };
            }
            CostAST::Composite { costs } => *costs = repeated_cost(costs, times)?,
            CostAST::TapSource
            | CostAST::UntapSource
            | CostAST::ExertSource
            | CostAST::RevealChoice { .. }
            | CostAST::Detach { .. }
            | CostAST::Loyalty { .. } => {
                if times > 1 {
                    return None;
                }
            }
            CostAST::PlayersGainLife { .. }
            | CostAST::Blight { .. }
            | CostAST::CollectEvidence { .. }
            | CostAST::Forage
            | CostAST::RollDie { .. }
            | CostAST::TapPower { .. }
            | CostAST::Grouped { .. }
            | CostAST::PutInLibrary { .. }
            | CostAST::PutManyInLibrary { .. }
            | CostAST::ExileToGraveyard { .. }
            | CostAST::Reveal { .. }
            | CostAST::Behold { .. }
            | CostAST::PayOneOf { .. }
            | CostAST::ExileFromZone { count: None, .. } => {
                let times = usize::try_from(times).ok()?;
                if out.len().checked_add(times)? > MAX_ITEMS {
                    return None;
                }
                out.extend(std::iter::repeat_n(item.clone(), times));
                continue;
            }
        }
        out.push(whole);
    }
    Some(out)
}
