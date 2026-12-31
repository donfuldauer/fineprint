// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The costs of mana abilities (REQ-CAST-001, REQ-ING-008; CR 605.1a, 605.3a, 118.3;
//! docs/DECISIONS.md, "#449").
//!
//! A mana ability can have every cost that the payment pipeline can pay without another payment
//! window: any combination of the items [`World::mana_cost_fault`] accepts. A mana part is paid
//! from the pool as it is. The same check says so at registration, in offers and in payment.
//!
//! Automatic payment is narrower: it uses only abilities that cost {T}, the sacrifice of their own
//! source, or both ([`World::pays_itself`]). Everything else spends something the player has to
//! decide about (CR 118.3c).

use super::*;
use std::borrow::Cow;

fn of_itself(selector: &ObjectSelectorAST) -> bool {
    *selector == ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

/// "Sacrifice this".
fn sacrifices_itself(cost: &CostAST) -> bool {
    matches!(
        cost,
        CostAST::Sacrifice { selector, count: ValueExpressionAST::Literal(1) }
            if of_itself(selector)
    )
}

/// Whether `cost` moves the source of its ability out of its zone (CR 400.7), whatever is picked.
fn moves_itself(cost: &CostAST) -> bool {
    match cost {
        CostAST::Sacrifice { selector, .. }
        | CostAST::Discard { selector, .. }
        | CostAST::ReturnToHand { selector }
        | CostAST::ReturnManyToHand { selector, .. }
        | CostAST::PutInLibrary { selector, .. }
        | CostAST::PutManyInLibrary { selector, .. }
        | CostAST::ExileToGraveyard { selector }
        | CostAST::ExileFromZone { selector, .. }
        | CostAST::Behold {
            selector,
            exile: true,
        } => of_itself(selector),
        CostAST::Composite { costs } => costs.iter().any(moves_itself),
        _ => false,
    }
}

/// Whether `cost` moves its own source out of `zone`, where it is.
fn leaves(cost: &CostAST, zone: Zone) -> bool {
    moves_itself(cost)
        && match cost {
            CostAST::ExileFromZone { zone: from, .. } => *from == zone,
            CostAST::Discard { .. } => zone == Zone::Hand,
            CostAST::Behold { .. } => matches!(zone, Zone::Hand | Zone::Battlefield),
            _ => zone == Zone::Battlefield,
        }
}

/// Whether an object `selector` finds can be in `zone`: a filter without zones looks at the
/// battlefield, and only these references name an object without a target or an earlier choice.
fn finds_in(selector: &ObjectSelectorAST, zone: Zone) -> bool {
    match selector {
        ObjectSelectorAST::Filter(filter) => match filter.zones.as_deref() {
            Some(zones) => zones.contains(&zone),
            None => zone == Zone::Battlefield,
        },
        ObjectSelectorAST::Ref(ReferenceAST::SelfRef) => true,
        ObjectSelectorAST::Ref(
            ReferenceAST::GrantSource { .. }
            | ReferenceAST::Enchanted
            | ReferenceAST::Equipped
            | ReferenceAST::AttachedTo,
        ) => zone == Zone::Battlefield,
        ObjectSelectorAST::Ref(_) => false,
    }
}

/// Whether `n` can be a number of objects that `selector` finds: a reference names one.
fn countable(selector: &ObjectSelectorAST, n: &ValueExpressionAST) -> bool {
    match (selector, n) {
        (ObjectSelectorAST::Ref(_), n) => *n == ValueExpressionAST::Literal(1),
        (_, n) => amount(n),
    }
}

/// A positive number, or one that is only known when it is paid.
fn amount(n: &ValueExpressionAST) -> bool {
    !matches!(n, ValueExpressionAST::Literal(..=0) | ValueExpressionAST::X)
}

/// Whether the payment pipeline can pay `cost`, which is no COMPOSITE, for a mana ability that
/// functions in `zone`. LOYALTY and moves to or from a library make an ability no mana ability
/// (CR 605.1a); WATERBEND and PAY_ONE_OF ask for a payment of their own.
fn payable_item(cost: &CostAST, zone: Zone) -> bool {
    use Zone::{Battlefield, Graveyard, Hand};
    let payable = match cost {
        CostAST::TapSource | CostAST::UntapSource | CostAST::ExertSource => {
            return zone == Battlefield;
        }
        CostAST::PayMana { mana } => return World::fixed_input(mana).is_some(),
        CostAST::PayLife { amount: n }
        | CostAST::PayEnergy { amount: n }
        | CostAST::Blight { amount: n }
        | CostAST::CollectEvidence { n } => amount(n),
        CostAST::Forage => return true,
        CostAST::Detach { object } => {
            return matches!(
                object,
                ObjectSelectorAST::Ref(ReferenceAST::SelfRef | ReferenceAST::GrantSource { .. })
            );
        }
        CostAST::TapObjects { selector, count }
        | CostAST::UntapObjects { selector, count }
        | CostAST::Sacrifice { selector, count }
        | CostAST::ReturnManyToHand { selector, count } => {
            finds_in(selector, Battlefield) && countable(selector, count)
        }
        CostAST::ReturnToHand { selector } => finds_in(selector, Battlefield),
        CostAST::Discard {
            selector, count, ..
        }
        | CostAST::RevealMany { selector, count } => {
            // CR 113.6b. A card can only discard or reveal itself where it is.
            finds_in(selector, Hand)
                && countable(selector, count)
                && (zone == Hand || !of_itself(selector))
        }
        CostAST::Reveal { selector } => {
            finds_in(selector, Hand) && (zone == Hand || !of_itself(selector))
        }
        CostAST::Behold { selector, .. } => {
            finds_in(selector, Hand) || finds_in(selector, Battlefield)
        }
        CostAST::ExileFromZone {
            zone: from @ (Battlefield | Hand | Graveyard),
            selector,
            count,
            min_total_mv,
        } => {
            finds_in(selector, *from)
                && (zone == *from || !of_itself(selector))
                && match (count, min_total_mv) {
                    (Some(n), None) => countable(selector, n),
                    (None, Some(total)) => amount(total),
                    _ => false,
                }
        }
        CostAST::RemoveCounters {
            from, amount: n, ..
        }
        | CostAST::RemoveSelectedCounters {
            from, amount: n, ..
        }
        | CostAST::PutCounters {
            on: from,
            amount: n,
            ..
        } => finds_in(from, Battlefield) && amount(n),
        CostAST::Grouped {
            group: fineprint_dsl::ability::CostGroup::UpTo,
            cost,
        } => return payable_item(cost, zone),
        CostAST::ExileFromZone { .. }
        | CostAST::RevealChoice { .. }
        | CostAST::Grouped { .. }
        | CostAST::TapPower { .. }
        | CostAST::BeholdMany { .. }
        | CostAST::PutInLibrary { .. }
        | CostAST::PutManyInLibrary { .. }
        | CostAST::ExileToGraveyard { .. }
        | CostAST::Mill { .. }
        | CostAST::RollDie { .. }
        | CostAST::Waterbend { .. }
        | CostAST::PlayersGainLife { .. }
        | CostAST::Loyalty { .. }
        | CostAST::PayOneOf { .. }
        | CostAST::Composite { .. } => false,
    };
    let fixed = matches!(
        cost,
        CostAST::PayLife {
            amount: ValueExpressionAST::Literal(_)
        }
    ) || sacrifices_itself(cost);
    // CR 107.3. Only the counters of the one shape that announces an X can use it.
    payable && (fixed || !super::super::undefined_x::uses_x(cost))
}

/// The items of `costs` in payment order: the parts of a COMPOSITE by themselves, those with
/// random elements last (CR 601.2h).
fn items(costs: &[CostAST]) -> Vec<&CostAST> {
    fn add<'a>(costs: &'a [CostAST], out: &mut Vec<&'a CostAST>) {
        for cost in costs {
            match cost {
                CostAST::Composite { costs } => add(costs, out),
                cost => out.push(cost),
            }
        }
    }
    let mut out = Vec::with_capacity(costs.len());
    add(costs, &mut out);
    out.sort_by_key(|cost| cost_node_is_late(cost));
    out
}

/// What [`World::mana_cost_fault`] finds wrong.
pub(in crate::api::host) enum CostFault<'a> {
    /// This item can't be paid, or `None` if only the combination can't.
    Item(Option<&'a CostAST>),
    /// Nothing offers a mana ability that functions there.
    Zone,
}

impl World {
    /// Why the live host can't pay the cost of the mana ability `a`, if it can't. `counters`: it
    /// removes X counters, the one X that is announced for a mana ability.
    pub(in crate::api::host) fn mana_cost_fault(
        a: &ActivatedAbilityAST,
        counters: bool,
    ) -> Option<CostFault<'_>> {
        // {T} alone is by far the most frequent.
        let zone = match a.base.functions_in.as_deref() {
            None | Some([Zone::Battlefield]) => Zone::Battlefield,
            Some([zone @ (Zone::Hand | Zone::Graveyard | Zone::Command)]) => *zone,
            Some(_) => return Some(CostFault::Zone),
        };
        if counters || zone == Zone::Battlefield && a.cost == [CostAST::TapSource] {
            return None;
        }
        // CR 107.3a. The one X that is announced for such an ability: any number stands for it.
        if Self::announces_paid_x(a) {
            let mut one = a.clone();
            one.cost = crate::api::host::play::with_paid_x(&a.cost, 1)?;
            return Self::mana_cost_fault(&one, false).map(|_| CostFault::Item(None));
        }
        let items = items(&a.cost);
        if let Some(item) = items.iter().find(|item| !payable_item(item, zone)) {
            return Some(CostFault::Item(Some(item)));
        }
        // CR 118.3. No object can pay these twice, and a second mana part is no cost that a card
        // has.
        let once: [fn(&CostAST) -> bool; 5] = [
            |c| *c == CostAST::TapSource,
            |c| *c == CostAST::UntapSource,
            |c| *c == CostAST::ExertSource,
            |c| matches!(c, CostAST::PayMana { .. }),
            moves_itself,
        ];
        let twice = |is: &fn(&CostAST) -> bool| items.iter().filter(|c| is(c)).count() > 1;
        if items.is_empty() || once.iter().any(twice) {
            return Some(CostFault::Item(None));
        }
        // CR 113.6b, 602.2. Outside the battlefield the card itself has to pay.
        // An emblem never moves, so its owner pays with something that is no part of it.
        if zone == Zone::Command {
            let own = |c: &&CostAST| {
                !matches!(
                    c,
                    CostAST::PayLife { .. } | CostAST::PayMana { .. } | CostAST::PayEnergy { .. }
                )
            };
            return items.iter().any(own).then_some(CostFault::Zone);
        }
        if zone != Zone::Battlefield && !items.iter().any(|c| leaves(c, zone)) {
            return Some(CostFault::Zone);
        }
        None
    }

    /// `a` with the items of its cost listed one by one, in payment order, if it is a mana ability:
    /// what reads the cost of one then finds no COMPOSITE.
    pub(in crate::api::host) fn list_mana_cost(a: &mut ActivatedAbilityAST) {
        let nested = |c: &CostAST| matches!(c, CostAST::Composite { .. }) || cost_node_is_late(c);
        if a.base.is_mana_ability == Some(true) && a.cost.iter().any(nested) {
            a.cost = items(&a.cost).into_iter().cloned().collect();
        }
    }

    /// The items of the mana ability `a`, as [`World::list_mana_cost`] lists them.
    pub(in crate::api::host) fn mana_cost_items(a: &ActivatedAbilityAST) -> Cow<'_, [CostAST]> {
        let nested = |c: &CostAST| matches!(c, CostAST::Composite { .. }) || cost_node_is_late(c);
        match a.cost.iter().any(nested) {
            true => Cow::Owned(items(&a.cost).into_iter().cloned().collect()),
            false => Cow::Borrowed(&a.cost),
        }
    }

    /// Whether `costs` spend nothing but {T} and the source itself, so that automatic payment may
    /// use the ability (CR 118.3c). A mana part counts as nothing if effects have reduced it to
    /// nothing, which the caller checks.
    pub(in crate::api::host) fn pays_itself(costs: &[CostAST]) -> bool {
        // A price of nothing but mana, such as {0}, leaves the source ready to be used again: only
        // the player says when.
        costs.iter().all(|c| {
            matches!(c, CostAST::TapSource | CostAST::PayMana { .. }) || sacrifices_itself(c)
        }) && !matches!(costs, [CostAST::PayMana { .. }])
    }

    /// Whether automatic payment and the estimate of the mana a player can make count the mana
    /// ability `name` of `id`, which is `ability` (docs/DECISIONS.md, "#449"). An intrinsic one always counts.
    pub(in crate::api::host) fn pays_automatically(
        &self,
        p: PlayerId,
        id: ObjectId,
        name: &str,
        ability: Option<&ActivatedAbilityAST>,
    ) -> bool {
        let costs = ability.map_or(&[CostAST::TapSource][..], |a| a.cost.as_slice());
        let with_life = |c: &CostAST| matches!(c, CostAST::TapSource | CostAST::PayLife { .. });
        let alone = Self::pays_itself(costs)
            || (self.play.life_for_mana
                && costs.contains(&CostAST::TapSource)
                && costs.iter().all(with_life));
        if !alone || !self.mana_ability_surcharge(p, id, name).is_empty() {
            return false;
        }
        // CR 601.2f. A production with a price can't count its own payment toward the next cost.
        let input = costs.iter().find_map(|item| match item {
            CostAST::PayMana { mana } => Some(mana),
            _ => None,
        });
        input.is_none() && !self.extra_mana_input(costs, ability)
            || self
                .mana_input_plans(p, id, name, input)
                .iter()
                .any(|plan| plan.spent.is_empty())
    }

    /// Whether the cost of the mana ability moves its own source (CR 118.3): that can't pay
    /// anything afterwards.
    pub(in crate::api::host) fn moves_own_source(costs: &[CostAST]) -> bool {
        costs.iter().any(moves_itself)
    }

    /// Whether `costs` move their own source out of `zone`, where it is.
    pub(in crate::api::host) fn leaves_by_cost(costs: &[CostAST], zone: Zone) -> bool {
        costs.iter().any(|c| leaves(c, zone))
    }

    /// Whether the items of `costs` can hinder each other, or one needs more than a look at the
    /// board, so that only the search for an assignment tells whether they can be paid. The items
    /// of the other costs are looked at one by one.
    pub(super) fn mana_cost_needs_search(costs: &[CostAST]) -> bool {
        let fixed = |n: &ValueExpressionAST| matches!(n, ValueExpressionAST::Literal(_));
        let (mut life, mut energy, mut picks) = (0, 0, 0);
        for cost in costs {
            match cost {
                CostAST::TapSource | CostAST::PayMana { .. } => {}
                CostAST::PayLife { amount } if fixed(amount) => life += 1,
                CostAST::PayEnergy { amount } if fixed(amount) => energy += 1,
                // The one X that is announced (CR 107.3d): zero can always be paid.
                CostAST::RemoveCounters { amount, .. }
                    if fixed(amount) || *amount == ValueExpressionAST::X =>
                {
                    picks += 1;
                }
                CostAST::UntapSource | CostAST::ExertSource | CostAST::Forage => picks += 1,
                CostAST::RemoveSelectedCounters { amount, .. }
                | CostAST::PutCounters { amount, .. }
                    if fixed(amount) =>
                {
                    picks += 1;
                }
                CostAST::ReturnToHand { selector } if of_itself(selector) => picks += 1,
                CostAST::Sacrifice { count, .. }
                | CostAST::TapObjects { count, .. }
                | CostAST::UntapObjects { count, .. }
                | CostAST::ExileFromZone {
                    count: Some(count),
                    min_total_mv: None,
                    ..
                }
                | CostAST::CollectEvidence { n: count }
                | CostAST::Discard { count, .. }
                    if fixed(count) =>
                {
                    picks += 1;
                }
                _ => return true,
            }
        }
        life > 1 || energy > 1 || picks > 1
    }

    /// Whether all items of the mana ability `name`, except its mana, can be paid together
    /// (CR 118.3, 601.2h, 602.2b).
    pub(super) fn mana_cost_is_payable(
        &self,
        p: PlayerId,
        source: ObjectId,
        name: &str,
        costs: &[CostAST],
    ) -> bool {
        let mut board = self.previewing(&CastRequest {
            caster: p,
            object: source,
            kind: CastKind::Ability {
                ability_id: name.to_owned(),
            },
        });
        // CR 118.12. As in the payment, which is not the one the ability is activated for.
        board.play.paying_on_resolution = false;
        let items = other_items(costs);
        casting::payable(&board, p, source, source, &items, &mut Budget::new())
    }
}

/// `costs` without the mana part, which only the pool pays.
pub(super) fn other_items(costs: &[CostAST]) -> Vec<&CostAST> {
    let mana = |c: &&CostAST| !matches!(c, CostAST::PayMana { .. });
    costs.iter().filter(mana).collect()
}
