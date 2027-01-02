// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Payment and activation interfaces over the same world as priority and resolution.
mod cost_choices;
mod cost_groups;
mod cost_ways;
mod counter_costs;
mod durable;
mod granted;
pub(super) mod land_output;
mod limits;
mod mana_costs;
mod mana_triggers;
mod own_mana;
mod spell_benefits;

pub(super) use durable::KeptMana;
pub(crate) use limits::check_cost_sizes;
pub(super) use mana_costs::CostFault;
pub(super) use own_mana::own_mana_fault;

use super::environment::context;
use super::play::{has_type, keyword};
use super::*;
use crate::actions::ActionHost;
use crate::casting::{self, *};
use crate::choice::ChoiceTarget;
use crate::events::CounterTarget;
use crate::interp::{
    EvalContext, InterpEnv, ObjectView, Referent, eval_predicate_object, eval_value,
    resolve_reference, select_objects,
};
use crate::keywords::{self, MethodUse, PaymentMethod as Method, Pays};
use crate::layers::{CostStages, RuleEntry};
use crate::mana::{ManaOutput, ManaPool, ManaSource, ManaUnit, SpendPurpose};
use crate::memory::SpellHistory;
use crate::triggers::TriggerEvent;
use fineprint_dsl::ability::{AbilityAST, RuleKind, RuleModification, StaticEffect};
use fineprint_dsl::ability::{ActivatedAbilityAST, ActivationLimit, CostAST, EventKind, Layer};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST, Zone,
};
use fineprint_dsl::mana::{Color, ManaSymbol};

/// The last step of a mana ability that makes no mana if a player pays.
const UNLESS_PAID: &str = "native.mana.unless_paid";
/// The variable for the card that was sacrificed for the cost of the spell or ability, as it is
/// after that (CR 400.7, 608.2h).
const COST_SACRIFICED: &str = "$costSacrificed";
/// Where the payment stores the id of that card: 0 if no player can see it, or none was moved.
pub(super) const SACRIFICED_CARD: &str = "cost.object.sacrificed.card";
/// The cast mode of a permission to cast a spell for life equal to its mana value rather than for
/// its mana cost (CR 118.9).
pub(super) const PAYING_LIFE: &str = "PAYING_LIFE";
/// The cast mode of a grant that asks for waterbending as much as the mana value of the spell.
pub(super) const WATERBENDING: &str = "WATERBENDING";
/// The variable that names the spell being cast in the amount of a cost change or price.
const CAST_SPELL: &str = "$castSpell";
/// CR 508.1h, 509.1d. The variable that names, in a cost to attack or block, all creatures of the
/// declaration that it is paid for.
const DECLARED: &str = "$declared";
/// What the permanents that were sacrificed for the cost of a spell or ability add up to.
const TOTAL_POWER: &str = "cost.object.sacrificed.totalPower";
const TOTAL_TOUGHNESS: &str = "cost.object.sacrificed.totalToughness";
const TOTAL_VALUE: &str = "cost.object.sacrificed.totalManaValue";
/// How many card types there are among the sacrificed permanents (CR 205.2a).
const TOTAL_TYPES: &str = "cost.object.sacrificed.cardTypes";
pub(super) const SACRIFICE_TOTALS: [&str; 5] = [
    TOTAL_TYPES,
    TOTAL_POWER,
    TOTAL_TOUGHNESS,
    TOTAL_VALUE,
    "cost.object.sacrificed.count",
];
/// The number of counters that the REMOVE_COUNTERS cost of a spell or ability took.
pub(super) const COUNTERS_REMOVED: &str = "cost.object.countersRemoved";
/// The greatest number in a spending tag `spell:mv-ge:N`. Spells have a tag for each lower one.
const MAX_VALUE_TAG: u32 = 20;

/// The variable for the one card that was exiled for the cost, as it is in exile (CR 400.7, 608.2h).
pub(super) const COST_EXILED: &str = "$costExiled";
/// Where the payment stores the id of that card.
pub(super) const EXILED_CARD: &str = "cost.object.exiled.card";

/// The variable for the one permanent that was tapped by a TAP_OBJECTS cost.
const COST_TAPPED: &str = "$costTapped";
/// The variables for the permanent that was sacrificed or exiled for the cost, as it last was on
/// the battlefield (CR 608.2h).
const SACRIFICED_BEFORE: &str = "$costSacrificedBefore";
const EXILED_BEFORE: &str = "$costExiledBefore";
/// Where the payment stores the ids of those permanents.
pub(super) const SACRIFICED_PERMANENT: &str = "cost.object.sacrificed.permanent";
pub(super) const EXILED_PERMANENT: &str = "cost.object.exiled.permanent";
/// The total mana value of the cards discarded for the cost.
pub(super) const DISCARDED_VALUE: &str = "cost.object.discarded.totalManaValue";
/// How many cards a cost of revealing up to a number of cards revealed.
pub(super) const REVEALED_COUNT: &str = "cost.object.revealed.count";
/// How many permanents a cost of up to so many has tapped.
const TAPPED_COUNT: &str = "cost.object.tapped.count";
/// Where the payment stores the id of that permanent.
pub(super) const TAPPED_PERMANENT: &str = "cost.object.tapped.card";
/// Where the payment stores the result of a ROLL_DIE cost.
pub(super) const ROLLED: &str = "cost.object.rolled.result";
/// The variable for the one object that a BEHOLD cost without exile showed, where it is.
const COST_BEHELD: &str = "$costBeheld";
/// Where the payment stores the id of that object.
pub(super) const BEHELD_OBJECT: &str = "cost.object.beheld.card";

/// The variables for all permanents that a TAP_OBJECTS cost tapped and for all cards that an
/// EXILE_FROM_ZONE cost exiled, as they are in exile, and for what was attached to the permanents
/// that a SACRIFICE cost sacrificed, each with the start of the keys that store their ids. Also for
/// all cards that the SACRIFICE costs of one payment put into graveyards.
pub(crate) const COST_GROUPS: [(&str, &str); 4] = [
    ("$costTappedAll", "cost.object.tapped.all."),
    ("$costExiledAll", "cost.object.exiled.all."),
    (
        "$costSacrificedAttachments",
        "cost.object.sacrificed.attachment.",
    ),
    ("$costSacrificedAll", "cost.object.sacrificed.all."),
];

/// The variables for the first and the second permanent that a TAP_OBJECTS cost tapped.
pub(crate) const COST_TAPPED_EACH: [&str; 2] = ["$costTapped1", "$costTapped2"];

/// Binds [`COST_SACRIFICED`], [`COST_EXILED`] and [`COST_TAPPED`] if the payment behind `ctx` recorded one such
/// object.
pub(super) fn bind_sacrificed(ctx: &mut EvalContext) {
    for (var, key) in [
        (COST_SACRIFICED, SACRIFICED_CARD),
        (COST_EXILED, EXILED_CARD),
        (COST_TAPPED, TAPPED_PERMANENT),
        (COST_BEHELD, BEHELD_OBJECT),
        (SACRIFICED_BEFORE, SACRIFICED_PERMANENT),
        (EXILED_BEFORE, EXILED_PERMANENT),
    ] {
        let Some(crate::interp::ChosenValue::Number(n)) = ctx.chosen.get(key) else {
            continue;
        };
        let card = u64::try_from(*n).ok().filter(|&n| n > 0);
        let items = card.map(|n| Referent::Object(ObjectId::new(n)));
        ctx.bindings.insert(var.into(), items.into_iter().collect());
    }
    for (var, prefix) in COST_GROUPS {
        let ids: BTreeMap<u64, u64> = ctx
            .chosen
            .iter()
            .filter_map(|(key, value)| {
                let place = key.strip_prefix(prefix)?.parse().ok()?;
                match value {
                    crate::interp::ChosenValue::Number(n) => Some((place, u64::try_from(*n).ok()?)),
                    _ => None,
                }
            })
            .collect();
        if prefix == COST_GROUPS[0].1 {
            // "That shares a creature type with each creature tapped this way" asks for each.
            for (var, id) in COST_TAPPED_EACH.iter().zip(ids.values()) {
                let one = vec![Referent::Object(ObjectId::new(*id))];
                ctx.bindings.insert((*var).into(), one);
            }
        }
        if !ids.is_empty() {
            let items = ids.into_values().filter(|n| *n > 0);
            let items = items.map(|n| Referent::Object(ObjectId::new(n))).collect();
            ctx.bindings.insert(var.into(), items);
        }
    }
}

type PriceSet = std::collections::BTreeSet<usize>;
type TargetPrices = BTreeMap<PriceSet, usize>;

fn keep_price(prices: &mut TargetPrices, set: PriceSet, count: usize) {
    prices
        .entry(set)
        .and_modify(|n| *n = (*n).min(count))
        .or_insert(count);
}

// CR 601.2c. One slot may require multiple distinct targets, all in
// the same compatible group. Equivalent candidates add capacity but
// each cost change is applied only once.
fn group_prices(
    group: &[ChoiceTarget],
    effects: &BTreeMap<ChoiceTarget, PriceSet>,
    min: usize,
    max: usize,
    budget: &mut usize,
) -> TargetPrices {
    let mut capacity = BTreeMap::<&PriceSet, usize>::new();
    for target in group {
        if let Some(key) = effects.get(target) {
            *capacity.entry(key).or_default() += 1;
        }
    }
    let mut prices = TargetPrices::from([(PriceSet::new(), 0)]);
    for &key in capacity.keys().filter(|k| !k.is_empty()) {
        for (combo, count) in prices.clone() {
            if count < max {
                if *budget == 0 {
                    break;
                }
                *budget -= 1;
                keep_price(&mut prices, combo.union(key).copied().collect(), count + 1);
            }
        }
        if *budget == 0 {
            break;
        }
    }
    // Extra required picks are free of new price changes only when
    // enough distinct targets exist whose effects are already included.
    prices.retain(|key, n| {
        *n = (*n).max(min);
        *n <= max
            && capacity
                .iter()
                .filter(|(k, _)| k.is_subset(key))
                .map(|(_, v)| *v)
                .sum::<usize>()
                >= *n
    });
    prices
}

fn per_extra_target(modification: &RuleModification) -> bool {
    let states = |key: &str| {
        (modification.params.get(key))
            .is_some_and(|v| v == true || key == "perTarget" && v.is_object())
    };
    (modification.kind == RuleKind::CostIncrease && states("perTargetBeyondFirst")
        || states("perTarget"))
        && match modification.cost.as_deref() {
            Some([CostAST::PayMana { .. }]) => true,
            Some([CostAST::PayLife { .. }]) => states("perTarget"),
            _ => false,
        }
}

// CR 115.9a, 601.2f. Count target occurrences in the announced
// proposal. Never change the printed ability or the cost of a later cast.
// "For each target" (`perTarget`) counts the `distinct` ones, as the entry sees them.
fn price_targets(stages: &mut CostStages, count: usize, distinct: impl Fn(&RuleEntry) -> usize) {
    let priced = |entry: &mut RuleEntry| {
        if !per_extra_target(&entry.modification) {
            return true;
        }
        let times = if entry.modification.params.contains_key("perTarget") {
            distinct(entry)
        } else {
            count.saturating_sub(1)
        };
        if times == 0 {
            return false;
        }
        if let Some(cost) = &mut entry.modification.cost {
            cost.resize(times, cost[0].clone());
        }
        true
    };
    stages.increases.retain_mut(priced);
    stages.reductions.retain_mut(priced);
}

/// CR 601.2c. How few and how many of the targets of the slots `(min, max, legal)` can be among
/// those that `counts` accepts.
fn matching_range(
    slots: &[(usize, usize, Vec<ChoiceTarget>)],
    counts: impl Fn(&ChoiceTarget) -> bool,
) -> (usize, usize) {
    let mut range = (0usize, 0usize);
    for (min, max, legal) in slots {
        let fit = legal.iter().filter(|t| counts(t)).count();
        range.0 = (range.0).saturating_add(min.saturating_sub(legal.len() - fit));
        range.1 = range.1.saturating_add(fit.min(*max));
    }
    range
}

/// Whether the selector of an EXILE_FROM_ZONE cost says that the cards can be any player's: it has
/// OWNED_BY with ALL_PLAYERS as one of its conditions.
fn of_every_graveyard(selector: &ObjectSelectorAST) -> bool {
    fn states(p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(all) => all.iter().any(states),
            PredicateAST::OwnedBy {
                player:
                    fineprint_dsl::expr::PlayerSelectorAST::Players(
                        fineprint_dsl::expr::PlayerGroup::AllPlayers,
                    ),
            } => true,
            _ => false,
        }
    }
    matches!(selector, ObjectSelectorAST::Filter(f) if f.predicate.as_deref().is_some_and(states))
}

fn payment_dependent(entry: &RuleEntry) -> bool {
    entry.modification.params.contains_key("ifAdditional")
        || entry.modification.params.contains_key("costKeyword")
        || entry.modification.params.contains_key("ifAlternative")
}

// CR 106.6, 702.33. Kicking can unlock a restricted unit, even if
// no cost reduction changes the amount of mana needed.
fn kicker_payment(rule: &RuleModification) -> bool {
    rule.params.get("keyword").is_some_and(|k| k == "KICKER")
}

fn can_discount(stages: &CostStages, rule: &RuleModification) -> bool {
    rule.params.get("keyword").is_some_and(|key| {
        key.is_string()
            && stages
                .reductions
                .iter()
                .any(|entry| entry.modification.params.get("ifAdditional") == Some(key))
    })
}

// CR 118.8, 601.2b. Only the typed, optional life payment of an
// external grant can participate in this link. A bare reduction
// cannot manufacture a free payment or consume an own-cost slot.
fn linked_life(rule: &RuleModification) -> Option<&str> {
    if rule.kind != RuleKind::AdditionalCostRequire
        || rule.params.get("optional").is_none_or(|v| v != true)
        || own_cost(rule)
        || !matches!(rule.cost.as_deref(),Some([CostAST::PayLife{amount:ValueExpressionAST::Literal(n)}]) if *n>0)
    {
        return None;
    }
    let key = rule.params.get("keyword")?.as_str()?;
    key.strip_prefix("ADDITIONAL.LIFE.")
        .filter(|suffix| !suffix.is_empty())
        .map(|_| key)
}

// Index by the grant's order in the live rules, not by a hidden
// source ID. Copies with the same ability id have separate slots.
fn link_prices(stages: &mut CostStages) {
    if !stages
        .grants
        .iter()
        .any(|entry| linked_life(&entry.modification).is_some())
    {
        return;
    }
    let mut index = 0u64;
    stages.grants.retain_mut(|entry| {
        index += 1;
        let Some(key) = linked_life(&entry.modification) else {
            return true;
        };
        let Some(source) = entry.source else {
            return false;
        };
        let mut found = stages.reductions.iter_mut().filter(|discount| {
            discount.source == Some(source)
                && discount
                    .modification
                    .params
                    .get("ifAdditional")
                    .and_then(serde_json::Value::as_str)
                    == Some(key)
                && discount.modification.params.get("objects")
                    == entry.modification.params.get("objects")
                && matches!(
                    discount.modification.cost.as_deref(),
                    Some([CostAST::PayMana { .. }])
                )
        });
        let Some(discount) = found.next() else {
            return false;
        };
        if found.next().is_some() {
            return false;
        }
        let instance = serde_json::Value::String(format!("ADDITIONAL.LIFE.INSTANCE.{index}"));
        discount
            .modification
            .params
            .insert("ifAdditional".into(), instance.clone());
        entry.modification.params.insert("keyword".into(), instance);
        true
    });
}

/// Which activation of its kind this turn a cost rule is about, counted for each player.
const ORDINAL: &str = "activationOrdinal";
/// The `activationKeyword` for loyalty abilities.
const LOYALTY: &str = "LOYALTY";

/// Whether an optional `COST_SET` offers its cost instead of the cost of an ability (CR 118.9).
fn alternative_price(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::CostSet
        && rule.params.get("activationOnly").is_some_and(|v| v == true)
        && rule.params.get("optional").is_some_and(|v| v == true)
}

fn target_dependent(entry: &RuleEntry) -> bool {
    entry.modification.params.contains_key("ifTargetMatches")
}

fn retain_target_prices(stages: &mut CostStages, prices: &PriceSet) {
    let mut index = 0;
    for entries in [&mut stages.reductions, &mut stages.increases] {
        entries.retain(|entry| {
            let i = index;
            index += 1;
            !target_dependent(entry) || prices.contains(&i)
        });
    }
}

/// The most counters that can be offered one by one for one cost. Definitions are untrusted.
const MAX_REMOVED: usize = 256;

/// The most costs that are tried to find the default answer for the costs of a spell
/// ([`World::default_cost`]). Definitions are untrusted, and every answer of a cast runs the search
/// again.
pub(super) const MAX_DEFAULT_PROBES: usize = 64;

/// For the outputs of a mana ability that an offer lists for choices of triggered mana: the output
/// to pick, and the modes to choose for its triggers in order.
pub(super) type TriggerAnswers = BTreeMap<(ObjectId, String), Vec<(usize, Vec<u32>)>>;

/// What [`World::can_pay_as_it_is`] makes mana with.
pub(super) struct OfferSources {
    pub(super) sources: Vec<ManaSource>,
    pub(super) answers: TriggerAnswers,
    /// Whether the sources of [`OfferSources::is_unsettled`] are used too.
    unsettled: bool,
}

impl OfferSources {
    pub(super) fn is_unsettled(&self, w: &World, s: &ManaSource) -> bool {
        self.answers.contains_key(&(s.source, s.ability_id.clone())) || w.is_unsettled(s)
    }
    pub(super) fn usable(&self, w: &World) -> Vec<ManaSource> {
        let used = |s: &&ManaSource| self.unsettled || !self.is_unsettled(w, s);
        self.sources.iter().filter(used).cloned().collect()
    }
    pub(super) fn all(self) -> OfferSources {
        OfferSources {
            unsettled: true,
            ..self
        }
    }
}

// CR 118.8a, 601.2b. Each selected slot announces one more object
// for a single payment. Only a matching typed unit carries this discount.
fn unit_price(r: &RuleModification) -> Option<(u32, CostAction, &ObjectSelectorAST)> {
    use ValueExpressionAST::Literal;
    let amount = u32::try_from(r.params.get("perObjectReduction")?.as_u64()?).ok()?;
    if amount == 0
        || r.params.len() != 3
        || r.params.get("optional")? != true
        || !r
            .params
            .get("keyword")?
            .as_str()?
            .starts_with("ADDITIONAL.")
        || r.kind != RuleKind::AdditionalCostRequire
        || r.fallback_cost.is_some()
    {
        return None;
    }
    let (action, selector) = match r.cost.as_deref()? {
        [
            CostAST::Sacrifice {
                selector,
                count: Literal(1),
            },
        ] => (CostAction::Sacrifice, selector),
        [
            CostAST::TapObjects {
                selector,
                count: Literal(1),
            },
        ] => (CostAction::Tap, selector),
        [
            CostAST::ExileFromZone {
                zone: zone @ (Zone::Hand | Zone::Graveyard),
                selector,
                count: Some(Literal(1)),
                min_total_mv: None,
            },
        ] => (CostAction::Exile { zone: *zone }, selector),
        [
            CostAST::RemoveSelectedCounters {
                from: selector,
                kind: Some(kind),
                amount: Literal(1),
                among: true,
            },
        ] => (
            CostAction::RemoveCounters {
                kind: kind.clone(),
                amount: 1,
            },
            selector,
        ),
        _ => return None,
    };
    Some((amount, action, selector))
}

// CR 701.4b. A linked price can only certify its own quality. Do
// not admit an arbitrary history tag, even on an otherwise valid cost.
fn printed_addition_params(r: &RuleModification) -> bool {
    use fineprint_dsl::expr::WordRef;
    if r.params.contains_key(cost_choices::EXACTLY_ONE) {
        return cost_choices::one_of(r).is_some();
    }
    if r.params.contains_key("perObjectReduction") {
        return unit_price(r).is_some();
    }
    let Some(key) = r.params.get("costInstance") else {
        return r.params.len() == 2;
    };
    if key.as_str().is_some_and(|k| k.starts_with(REPEATABLE)) {
        return repeatable_addition(r);
    }
    // The one optional printed addition of its card, read back as "additional cost was paid".
    if key == "printed" {
        return r.params.len() == 3
            && r.params.get("optional").is_some_and(|v| v == true)
            && r.fallback_cost.is_none()
            && r.cost.as_ref().is_some_and(|costs| !costs.is_empty());
    }
    if key == "collectEvidence" {
        return r.params.len() == 3
            && r.params.get("optional").is_some_and(|v| v == true)
            && r.fallback_cost.is_none()
            && matches!(r.cost.as_deref(), Some([CostAST::CollectEvidence { .. }]));
    }
    let Some(
        [
            CostAST::Behold {
                selector: ObjectSelectorAST::Filter(filter),
                ..
            },
        ],
    ) = r.cost.as_deref()
    else {
        return false;
    };
    let quality = match filter.predicate.as_deref() {
        Some(
            PredicateAST::HasSubtype {
                value: WordRef::Name(name),
            }
            | PredicateAST::HasCardType {
                value: WordRef::Name(name),
            },
        ) => name.as_str(),
        Some(PredicateAST::IsCreature) => "Creature",
        _ => return false,
    };
    r.params.len() == 3
        && r.params.get("optional").is_some_and(|v| v == true)
        && r.fallback_cost.is_none()
        && key == &format!("beheld.{}", quality.to_ascii_lowercase())
}

/// Whether `rule` keeps `objects` from untapping in the next untap step (CR 502.3).
fn stays_tapped(rule: &RuleModification, objects: &serde_json::Value) -> bool {
    rule.kind == RuleKind::UntapRule
        && rule.params.len() == 3
        && rule.cost.is_none()
        && rule.fallback_cost.is_none()
        && rule.params.get("objects") == Some(objects)
        && rule.params.get("untaps").is_some_and(|v| v == false)
        && matches!(
            rule.params.get("nextUntap").and_then(|v| v.as_str()),
            Some("CONTROLLER" | "OBJECT_CONTROLLER")
        )
}

/// The start of the `costInstance` of a printed cost that can be paid any number of times.
const REPEATABLE: &str = "repeatable.";

/// CR 601.2b. "You may pay an additional {1}{R} and/or {1}{G} any number of times": mana for each
/// time, and a name under which `costPaid` counts them.
fn repeatable_addition(r: &RuleModification) -> bool {
    let set = |key: &str| r.params.get(key).is_some_and(|v| *v == true);
    let named = r.params.get("costInstance").and_then(|v| v.as_str());
    named
        .and_then(|key| key.strip_prefix(REPEATABLE))
        .is_some_and(|name| {
            let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
            !name.is_empty() && name.len() <= 32 && name.bytes().all(plain)
        })
        && r.params.len() == 4
        && set("optional")
        && set("repeatable")
        && r.fallback_cost.is_none()
        && matches!(r.cost.as_deref(), Some([CostAST::PayMana { mana }]) if takes_mana(mana))
}

/// Whether each payment of `mana` takes at least one mana. Only then does the mana that there is
/// bound the number of payments.
fn takes_mana(mana: &fineprint_dsl::mana::ManaCostDSL) -> bool {
    mana.symbols().iter().any(|s| {
        matches!(
            s,
            ManaSymbol::Generic(1..)
                | ManaSymbol::Colored(_)
                | ManaSymbol::Colorless
                | ManaSymbol::Snow
                | ManaSymbol::Hybrid(..)
                | ManaSymbol::GenericHybrid(..)
                | ManaSymbol::ColorlessHybrid(_)
        )
    })
}

/// The start of the `costInstance` of what is paid for the counters of another source.
const TRIBUTE: &str = "entryCounters.";

/// CR 118.8, 601.2b. The kind of counters that a permanent spell enters with for each time its
/// caster pays `r`, an additional cost of mana that another object lets them pay any number of
/// times.
fn tribute(r: &RuleModification) -> Option<&str> {
    let set = |key: &str| r.params.get(key).is_some_and(|v| *v == true);
    let known = |key: &String| {
        matches!(
            key.as_str(),
            "keyword" | "optional" | "repeatable" | "costInstance" | "objects" | "players"
        ) || key == PAID_COUNTERS
    };
    let sound = r.kind == RuleKind::AdditionalCostRequire
        && r.fallback_cost.is_none()
        && set("optional")
        && set("repeatable")
        && !own_cost(r)
        && r.params.get("keyword").is_some_and(|k| k == "ADDITIONAL")
        && r.params.keys().all(known)
        && matches!(r.cost.as_deref(), Some([CostAST::PayMana { mana }]) if takes_mana(mana));
    let kind = r.params.get(PAID_COUNTERS)?.as_str()?;
    (sound && !kind.is_empty()).then_some(kind)
}

/// REQ-ING-008. Why play would never read the `countersPerPayment` of `r`.
pub(super) fn tribute_fault(r: &RuleModification) -> Option<String> {
    let whole = || tribute(r).is_some() && !r.params.contains_key("costInstance");
    (r.params.contains_key(PAID_COUNTERS) && !whole()).then(|| {
        format!(
            "{PAID_COUNTERS}: a kind of counters, in an ADDITIONAL_COST_REQUIRE with the keyword \
             ADDITIONAL, optional, repeatable, one PAY_MANA and a filter of objects"
        )
    })
}

/// The parameter of [`tribute`] with the kind of counters.
const PAID_COUNTERS: &str = "countersPerPayment";

// CR 702.33b–c. The exact mana fee identifies linked kicker
// conditions. Nonmana costs have no mana-symbol link.
fn kicker_fee(rule: &RuleModification) -> Option<&fineprint_dsl::mana::ManaCostDSL> {
    if rule.params.get("keyword")?.as_str()? != "KICKER" {
        return None;
    }
    let [CostAST::PayMana { mana }] = rule.cost.as_deref()? else {
        return None;
    };
    Some(mana)
}

// CR 702.33c, 702.56a-b. The request uses distinct indices. Every repeatable
// payment therefore has its own slot. Subsequent rounds are interleaved
// in printed order so the same indices remain valid after mana is spent.
fn repeatable_payment(r: &RuleModification) -> bool {
    unit_price(r).is_some()
        || r.params.get("repeatable").is_some_and(|v| v == true)
            && (r.params.contains_key("costInstance") || kicker_fee(r).is_some_and(takes_mana))
}
// CR 601.2b. A selectable slot can represent an optional payment or
// the first branch of a required pair. Modal costs have their own choice.
pub(super) fn optional_payment(r: &RuleModification) -> bool {
    r.fallback_cost.is_some()
        || (r.params.get("optional").is_none_or(|v| v != false)
            && r.params.get("allModes").is_none_or(|v| v != true))
}

/// CR 113.6b. Whether a cost rule of a card changes the cost of that card itself: a selector
/// other than SELF describes the spells it applies to once its source is on the battlefield.
/// Whether paying with `action` takes the objects out of their zone.
fn moves_objects(action: &CostAction) -> bool {
    matches!(
        action,
        CostAction::Sacrifice
            | CostAction::Discard { .. }
            | CostAction::ReturnToHand
            | CostAction::PutInLibrary { .. }
            | CostAction::ExileToGraveyard
            | CostAction::Exile { .. }
            | CostAction::Behold { exile: true }
    )
}

pub(super) fn own_cost(r: &RuleModification) -> bool {
    r.params
        .get("objects")
        .is_none_or(|v| *v == serde_json::json!({"ref":"SELF"}))
}

fn printed_payment_label(nodes: &[CostAST]) -> String {
    use ValueExpressionAST::Literal;
    use fineprint_dsl::expr::{PredicateAST, WordRef};
    if let [
        CostAST::Discard {
            count: Literal(1),
            selector: ObjectSelectorAST::Filter(filter),
            ..
        },
    ] = nodes
        && let Some(PredicateAST::Or(options)) = filter.predicate.as_deref()
        && let [
            PredicateAST::HasColor {
                value: WordRef::Name(color),
            },
            PredicateAST::HasSubtype {
                value: WordRef::Name(land),
            },
        ] = options.as_slice()
    {
        return format!("Discard a {color} card or a land with type {land}");
    }
    if let [CostAST::Composite { costs }] = nodes
        && let [
            CostAST::ExileFromZone {
                selector: ObjectSelectorAST::Filter(filter),
                ..
            },
            CostAST::PayMana { mana },
        ] = costs.as_slice()
        && let Some(PredicateAST::And(tests)) = filter.predicate.as_deref()
        && let Some(PredicateAST::HasName {
            value: WordRef::Name(name),
        }) = tests.last()
    {
        return format!("Exile {name} and pay {mana}");
    }
    match nodes {
        [CostAST::PayLife { amount: Literal(n) }] => format!("Pay {n} life"),
        [CostAST::PayEnergy { amount: Literal(n) }] => format!("Pay {n} energy"),
        [
            CostAST::Discard {
                count: Literal(n), ..
            },
        ] => format!("Discard {n}"),
        [
            CostAST::Sacrifice {
                count: Literal(n), ..
            },
        ] => format!("Sacrifice {n}"),
        _ => super::symbols::mode_label(nodes),
    }
}

pub(super) fn automatic_payments(r: &RuleModification, modes: usize) -> usize {
    if r.params.get("perExtraMode").is_some_and(|v| v == true) {
        modes.saturating_sub(1)
    } else if r.params.get("allModes").is_some_and(|v| v == true) {
        usize::from(modes > 1)
    } else if r.params.get("modeCosts").is_some_and(|v| v == true) {
        modes
    } else {
        usize::from(!optional_payment(r))
    }
}

pub(super) fn additional_at(rules: &[RuleModification], index: usize) -> Option<&RuleModification> {
    let optional = rules.iter().filter(|r| optional_payment(r));
    if let Some(rule) = optional.clone().nth(index) {
        return Some(rule);
    }
    let offset = index - optional.clone().count();
    let mut repeat = optional.filter(|r| repeatable_payment(r));
    let n = repeat.clone().count();
    if n == 0 {
        return None;
    }
    repeat.nth(offset % n)
}

#[derive(Clone, Debug)]
pub(super) struct Sacrifice {
    object: ObjectId,
    selector: ObjectSelectorAST,
    reduction: Option<fineprint_dsl::mana::ManaCostDSL>,
    /// Whether it pays for emerge (CR 702.119a), not for offering.
    emerge: bool,
}

crate::rename::rename_ids!(Sacrifice { object } keep { selector, reduction, emerge });

/// The start of `cost.object.<verb>.manaSymbols.<color>`, after the verb.
const SYMBOLS_OF: &str = "manaSymbols.";

/// The types, colors and designations of a paid object, as `cost.object.<verb>.` names them.
pub(super) fn qualities_of(view: &ObjectView) -> Vec<String> {
    use fineprint_dsl::card::ColorBitmask;
    let c = &view.characteristics;
    let mut names: Vec<String> = c
        .card_types
        .iter()
        .chain(&c.subtypes)
        .chain(&c.supertypes)
        .map(|name| format!("type.{}", name.to_ascii_lowercase()))
        .collect();
    for (color, name) in [
        (ColorBitmask::WHITE, "white"),
        (ColorBitmask::BLUE, "blue"),
        (ColorBitmask::BLACK, "black"),
        (ColorBitmask::RED, "red"),
        (ColorBitmask::GREEN, "green"),
    ] {
        if c.colors.bits() & color.bits() != 0 {
            names.push(format!("color.{name}"));
        }
    }
    for (mark, name) in [("Suspected", "suspected"), ("Modified", "modified")] {
        if view.designations.contains(mark) {
            names.push(format!("designation.{name}"));
        }
    }
    names
}

/// CR 107.4, 700.5. How many mana symbols of each color the mana cost of `view` has. A hybrid
/// symbol counts for each of its colors.
pub(super) fn symbols_of(view: &ObjectView) -> [(&'static str, i64); 5] {
    [
        ("manaSymbols.white", 'W'),
        ("manaSymbols.blue", 'U'),
        ("manaSymbols.black", 'B'),
        ("manaSymbols.red", 'R'),
        ("manaSymbols.green", 'G'),
    ]
    .map(|(key, letter)| {
        let cost = view.characteristics.mana_cost.as_ref();
        let n = cost.map_or(0, |cost| {
            let symbols = cost.symbols().iter();
            symbols.filter(|s| s.to_string().contains(letter)).count()
        });
        (key, i64::try_from(n).unwrap_or(i64::MAX))
    })
}

/// The most ways to announce the sacrifices of a spell that an offer looks at.
const MAX_ANNOUNCEMENTS: u32 = 512;

/// How many costs a look at a spell may still try, and what it is for.
struct Probes {
    left: usize,
    /// Whether an offer is asked for: it is made unless the cost is shown to be unpayable. The
    /// default answer names a cost only if it is shown to be payable.
    offer: bool,
}

/// The number of creatures that convoked a spell, which it can remember (`REMEMBER_AT_CAST`).
pub(super) const CONVOKED: &str = "cast.convoked";
/// The link from a spell to the creatures that convoked it.
const CONVOKERS: &str = "cast.convokers";

impl Probes {
    fn offer() -> Self {
        Probes {
            left: usize::MAX,
            offer: true,
        }
    }
    fn default_answer() -> Self {
        Probes {
            left: MAX_DEFAULT_PROBES,
            offer: false,
        }
    }
}

impl Sacrifice {
    pub(super) fn object(&self) -> ObjectId {
        self.object
    }
    /// Whether it was announced for a cost item with this selector.
    pub(super) fn selects_with(&self, selector: &ObjectSelectorAST) -> bool {
        self.selector == *selector
    }
}

/// The public zone from which `rule` lets a player cast cards.
fn priced_zone(rule: &RuleModification) -> Option<Zone> {
    match rule.params.get("zone")?.as_str()? {
        "EXILE" => Some(Zone::Exile),
        "GRAVEYARD" => Some(Zone::Graveyard),
        _ => None,
    }
}

/// CR 118.9, 601.3. The cost for which the static permission `entry` lets a player cast spells from
/// their library rather than for their mana cost: `CAST_PERMISSION` with the zone LIBRARY and a
/// `cost`. From exile or a graveyard the cost is life equal to the mana value of the spell. `None`
/// for every other permission.
pub(super) fn library_price(entry: &RuleEntry) -> Option<&[CostAST]> {
    let cost = entry.modification.cost.as_deref()?;
    (entry.modification.kind == RuleKind::CastPermission
        && entry.action() == Some(crate::actions::ACTION_CAST)
        && (crate::actions::names_library(entry)
            || is_value_in_life(cost) && priced_zone(&entry.modification).is_some())
        && !entry.modification.params.contains_key("onlyMode"))
    .then_some(cost)
}

/// REQ-ING-008. Why play would never read the `costKeyword` of a cost change.
pub(super) fn keyword_price_fault(rule: &RuleModification) -> Option<String> {
    let name = rule.params.get("costKeyword")?;
    if super::specials::is_special_cost(name) {
        return super::specials::special_cost_fault(rule);
    }
    // The cost of a way to cast is the one that the spell is cast for, so it can also grow.
    let whole = matches!(
        name.as_str(),
        Some("BLITZ" | "FLASHBACK" | "ESCAPE" | "WARP")
    );
    let reduced = matches!(name.as_str(), Some("DASH" | "BUYBACK"));
    let read = (whole && rule.kind == RuleKind::CostIncrease
        || rule.kind == RuleKind::CostReduction && (whole || reduced))
        && rule.params.contains_key("genericAmount")
        && rule.cost.is_none()
        && rule
            .params
            .keys()
            .all(|k| matches!(k.as_str(), "costKeyword" | "genericAmount" | "players"));
    (!read).then(|| {
        "costKeyword: a change with genericAmount for BLITZ, FLASHBACK, ESCAPE or WARP, or a \
         COST_REDUCTION for DASH or BUYBACK"
            .into()
    })
}

/// Whether `cost` is to pay life equal to the mana value of the spell being cast.
fn is_value_in_life(cost: &[CostAST]) -> bool {
    matches!(cost, [CostAST::PayLife {
        amount: ValueExpressionAST::Attr {
            reference: ReferenceAST::Bound { var },
            attr: fineprint_dsl::expr::ObjectAttr::ManaValue,
        },
    }] if var == CAST_SPELL)
}

/// Why play can't charge the price of a [`library_price`] permission, if `rule` is one: it is not
/// one fixed payment of mana, life or energy, nor life equal to the mana value of the spell.
pub(super) fn library_price_fault(rule: &RuleModification) -> Option<String> {
    let cost = rule.cost.as_deref()?;
    let from_library = rule.kind == RuleKind::CastPermission
        && rule.params.get("zone").is_some_and(|z| z == "LIBRARY");
    if !from_library {
        return None;
    }
    let fixed = match cost {
        [CostAST::PayMana { mana }] => !mana
            .symbols()
            .iter()
            .any(|s| matches!(s, ManaSymbol::Variable(_))),
        [
            CostAST::PayLife {
                amount: ValueExpressionAST::Literal(0..),
            }
            | CostAST::PayEnergy {
                amount: ValueExpressionAST::Literal(0..),
            },
        ] => true,
        _ => is_value_in_life(cost),
    };
    (!fixed || rule.params.contains_key("onlyMode"))
        .then(|| "CAST_PERMISSION from LIBRARY: its cost must be one fixed payment".into())
}

/// Whether nothing but the source of an ability pays `item`: it is tapped, sacrificed or gets or
/// loses loyalty.
fn takes_only_the_source(item: &CostAST) -> bool {
    match item {
        CostAST::TapSource => true,
        CostAST::Loyalty { delta } => matches!(delta, ValueExpressionAST::Literal(_)),
        CostAST::Sacrifice { selector, count } => {
            *selector == ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
                && *count == ValueExpressionAST::Literal(1)
        }
        _ => false,
    }
}

impl World {
    fn sacrifices_for(
        &self,
        req: &CastRequest,
        costs: &CostChoice,
    ) -> Vec<(ObjectSelectorAST, bool)> {
        let CastKind::Spell { cast_mode, .. } = &req.kind else {
            return vec![];
        };
        let mut selected = Vec::new();
        if cast_mode == "EMERGE" {
            for node in self.cost_nodes(req, costs.alternative) {
                if let CostAST::Sacrifice { selector, .. } = node {
                    selected.push((selector, true));
                }
            }
        }
        if !costs.additional.is_empty() {
            let rules = self.additional_rules(req);
            for &index in &costs.additional {
                if let Some(rule) = additional_at(&rules, index as usize)
                    && rule.params.get("keyword").is_some_and(|v| v == "OFFERING")
                    && let Some([CostAST::Sacrifice { selector, .. }]) = rule.cost.as_deref()
                {
                    selected.push((selector.clone(), false));
                }
            }
        }

        selected
    }
    pub(super) fn has_offering(&self, req: &CastRequest) -> bool {
        self.additional_rules(req).iter().any(|r|
            r.params.get("keyword").is_some_and(|v|v=="OFFERING") &&
            matches!(r.cost.as_deref(),Some([CostAST::Sacrifice{selector,..}]) if !self.eligible(req.caster,req.object,&CostAction::Sacrifice,Some(selector)).is_empty()))
    }
    fn sacrifice_pick(
        &self,
        object: ObjectId,
        selector: ObjectSelectorAST,
        emerge: bool,
    ) -> Sacrifice {
        let reduction = self.object(object).and_then(|o| {
            if emerge {
                fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{}}}", o.mana_value.max(0)))
                    .ok()
            } else {
                // CR 107.3g. X is 0 in the mana cost of a permanent.
                let cost = o.characteristics.mana_cost?;
                let fixed = cost
                    .symbols()
                    .iter()
                    .copied()
                    .filter(|s| !matches!(s, ManaSymbol::Variable(_)))
                    .collect();
                fineprint_dsl::mana::ManaCostDSL::new(fixed).ok()
            }
        });
        Sacrifice {
            object,
            selector,
            reduction,
            emerge,
        }
    }
    pub(super) fn announce_sacrifices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        req: &CastRequest,
        source: ObjectId,
        costs: &CostChoice,
    ) -> Result<(), Interrupt> {
        use crate::choice::*;
        let mut picks: Vec<Sacrifice> = vec![];
        for (selector, emerge) in self.sacrifices_for(req, costs) {
            let mut candidates =
                self.eligible(req.caster, source, &CostAction::Sacrifice, Some(&selector));
            candidates.retain(|id| !picks.iter().any(|pick| pick.object == *id));
            let Some(&first) = candidates.first() else {
                // An empty announcement: what was announced can't be paid.
                self.play.announced_sacrifices.insert(source, vec![]);
                return Ok(());
            };
            let object = if candidates.len() == 1 {
                first
            } else {
                let request = PendingChoiceRequest {
                    request_id: ctx.next_request_id(),
                    chooser: req.caster,
                    choice_type: ChoiceType::SelectObjectsFromZone,
                    reason: ChoiceReason {
                        cr: "CR 601.2b".into(),
                        source: Some(source),
                    },
                    min: 1,
                    max: 1,
                    hidden: false,
                    reveal_to: vec![],
                    default_on_timeout: ChoiceResponse::SubmitObjectSelection {
                        objects: vec![first],
                    },
                    options: ChoiceOptions::Validator(ValidatorContract {
                        min: 1,
                        max: 1,
                        rule: ValidatorRule::Payload,
                    }),
                    payload: ChoicePayload::SelectObjectsFromZone { candidates },
                };
                let answer = ctx.ask(request.clone())?;
                request.validate(&answer).map_err(failure)?;
                let ChoiceResponse::SubmitObjectSelection { objects } = answer else {
                    return Err(failure("expected sacrifice selection".into()));
                };
                objects[0]
            };
            picks.push(self.sacrifice_pick(object, selector, emerge));
        }
        if !picks.is_empty() {
            self.play.announced_sacrifices.insert(source, picks);
        }
        Ok(())
    }
    /// CR 601.2b, 601.2f. The most mana that the creature tapped for harmonize and the permanents
    /// sacrificed for emerge or offering, which are chosen with or after X, can take off.
    pub(super) fn announced_discount(
        &self,
        req: &CastRequest,
        spec: &CostSpec,
        all: &CostChoice,
    ) -> u64 {
        let tapped = spec
            .harmonize_candidates
            .iter()
            .filter_map(|&id| u64::try_from(self.object(id)?.power?).ok())
            .max()
            .unwrap_or(0);
        let sacrificed = |alternative| {
            let costs = CostChoice {
                alternative,
                ..all.clone()
            };
            self.sacrifices_for(req, &costs)
                .into_iter()
                .map(|(selector, emerge)| {
                    self.eligible(
                        req.caster,
                        req.object,
                        &CostAction::Sacrifice,
                        Some(&selector),
                    )
                    .into_iter()
                    .filter_map(|id| self.sacrifice_pick(id, selector.clone(), emerge).reduction)
                    .map(|mana| {
                        mana.symbols()
                            .iter()
                            .map(|&s| super::symbols::amount(s))
                            .fold(0, u64::saturating_add)
                    })
                    .max()
                    .unwrap_or(0)
                })
                .fold(0, u64::saturating_add)
        };
        (0..spec.alternative_costs.len().max(1))
            .map(|i| sacrificed(Some(i as u32)))
            .max()
            .unwrap_or(0)
            .saturating_add(tapped)
    }
    fn apply_sacrifice_reduction(stages: &mut CostStages, player: PlayerId, pick: &Sacrifice) {
        if let Some(mana) = pick.reduction.clone() {
            let modification = RuleModification::new(RuleKind::CostReduction);
            Self::push_reduction(stages, player, pick.object, modification, mana);
        }
    }
    /// CR 702.180a. The power of the creature tapped for harmonize reduces the total cost, so it
    /// is a reduction like any other, after additional costs and increases (CR 601.2f).
    pub(super) fn apply_harmonize_reduction(
        &self,
        stages: &mut CostStages,
        player: PlayerId,
        costs: &CostChoice,
    ) {
        if let Some(id) = costs.harmonize
            && let Some(power) = self.object(id).and_then(|o| o.power).filter(|&n| n > 0)
            && let Ok(mana) = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{power}}}"))
        {
            let modification = RuleModification::new(RuleKind::CostReduction);
            Self::push_reduction(stages, player, id, modification, mana);
        }
    }
    fn push_reduction(
        stages: &mut CostStages,
        player: PlayerId,
        source: ObjectId,
        mut modification: RuleModification,
        mana: fineprint_dsl::mana::ManaCostDSL,
    ) {
        modification.cost = Some(vec![CostAST::PayMana { mana }]);
        stages.reductions.push(crate::layers::RuleEntry {
            id: fineprint_base::ids::EffectId::new(u64::MAX - stages.reductions.len() as u64),
            controller: player,
            players: [player].into(),
            source: Some(source),
            timestamp: fineprint_base::ids::Timestamp::new(source.get()),
            modification,
        });
    }
    // CR 601.2b, 118.8a, 118.9a. Read the same generic rules emitted by keyword expansion.
    pub(super) fn cost_rules(&self, id: ObjectId, index: u32) -> Vec<RuleModification> {
        if let Some(ZoneId::Graveyard(p)) = self.zones.object(id).map(|r| r.zone)
            && self.graveyard_abilities_lost(p)
        {
            return vec![];
        }
        let Some(face) = self.face_at(id, index) else {
            return vec![];
        };
        // CR 118.9, 400.7g. Costs that other objects give the card are read from the prior object, or
        // from its last known characteristics once the proposal has moved it.
        let mut rules: Vec<RuleModification> = vec![];
        let granted = self.granted_cost_rules(id, index, face);
        for rule in self.face_rules(id, face).into_iter().chain(granted) {
            // Equal permissions to cast the card for a price allow the same cast.
            if !Self::own_cast_permission(&rule, "GRAVEYARD") || !rules.contains(&rule) {
                rules.push(rule);
            }
        }
        rules
    }

    fn face_rules(&self, id: ObjectId, face: &CardFaceDSL) -> Vec<RuleModification> {
        let rules = self.stated_rules(id, face).into_iter();
        // CR 113.6. An alternative cost bound to other zones is no cost of a card in exile.
        let zone = self.zones.object(id).map(|r| r.zone);
        let exiled = zone.or_else(|| self.lki.get(id).map(|old| old.zone())) == Some(ZoneId::Exile);
        let bound_elsewhere = move |rule: &RuleModification| {
            exiled
                && rule.kind == RuleKind::AltCostGrant
                && rule
                    .params
                    .get("from")
                    .and_then(|v| v.as_array())
                    .is_some_and(|zones| !zones.iter().any(|z| z == "EXILE"))
        };
        rules
            .filter(|(_, rule)| !bound_elsewhere(rule))
            .filter_map(|(_, rule)| Self::priced(rule, face))
            .collect()
    }

    /// `rule` for the card with `face`; a flashback cost can be the mana cost of the card.
    fn priced(mut rule: RuleModification, face: &CardFaceDSL) -> Option<RuleModification> {
        if rule.kind == RuleKind::AltCostGrant
            && rule.params.get("keyword").is_some_and(|k| k == "FLASHBACK")
            && rule
                .params
                .get("costFromMana")
                .is_some_and(|flag| flag == true)
        {
            if !face
                .card_types
                .iter()
                .any(|t| matches!(t.as_str(), "Instant" | "Sorcery"))
            {
                return None;
            }
            rule.cost = Some(vec![CostAST::PayMana {
                mana: face.mana_cost.clone()?,
            }]);
        }
        // CR 202.3. The generic price is the mana value of the card, 0 without a mana cost.
        if rule.kind == RuleKind::AltCostGrant && rule.params.contains_key("costFromManaValue") {
            if rule.params.remove("costFromManaValue") != Some(true.into()) {
                return None;
            }
            let cost = face.mana_cost.as_ref();
            let value = crate::objects::mana_value(
                &crate::objects::ManaValueSubject::Plain { mana_cost: cost },
                crate::objects::ManaValueContext::OffStack,
            );
            let price = format!("{{{value}}}").parse().ok()?;
            let rest = rule.cost.take().unwrap_or_default();
            let mana = CostAST::PayMana { mana: price };
            rule.cost = Some(std::iter::once(mana).chain(rest).collect());
        }
        // CR 118.6, 702.138a. A card without a mana cost can't escape for a cost with it.
        if rule.kind == RuleKind::AltCostGrant
            && rule.params.get("keyword").is_some_and(|k| k == "ESCAPE")
            && rule.params.contains_key("costFromMana")
        {
            let mana = CostAST::PayMana {
                mana: face.mana_cost.clone()?,
            };
            let rest = rule.cost.take().unwrap_or_default();
            rule.cost = Some(std::iter::once(mana).chain(rest).collect());
            rule.params.remove("costFromMana");
        }
        Some(rule)
    }

    /// The cost rules of the spell that casting `id` with this face and mode makes: those of its
    /// face and, for a transformed cast, the alternative cost of the front face that allows it
    /// (CR 712.8c, 712.8d).
    pub(super) fn spell_rules(
        &self,
        id: ObjectId,
        index: u32,
        mode: &str,
    ) -> Vec<RuleModification> {
        if !self.casts_transformed(id, mode) {
            return self.cost_rules(id, index);
        }
        let mut out = self.cost_rules(id, 0);
        out.retain(|r| {
            r.kind == RuleKind::AltCostGrant && r.params.get("keyword").is_some_and(|k| k == mode)
        });
        let lost = matches!(self.zones.object(id).map(|r| r.zone),
            Some(ZoneId::Graveyard(p)) if self.graveyard_abilities_lost(p));
        if let Some(face) = self.spell_face(id, index, mode).filter(|_| !lost) {
            let own = self.face_rules(id, face);
            // CR 118.9a. The back face offers no other alternative cost for this cast.
            out.extend(own.into_iter().filter(|r| r.kind != RuleKind::AltCostGrant));
        }
        out
    }

    /// The cost rules that `face` of `id` states now, each with the id of its ability.
    pub(super) fn stated_rules(
        &self,
        id: ObjectId,
        face: &CardFaceDSL,
    ) -> Vec<(String, RuleModification)> {
        let mut out = vec![];
        // CR 601.2b. A condition on the ability gates the cost change itself.
        let holds = |pred: &PredicateAST| {
            self.object(id)
                .or_else(|| self.lki(id))
                .is_some_and(|subject| {
                    let ctx = context(subject.controller.unwrap_or(subject.owner), id);
                    eval_predicate_object(self, &ctx, pred, &subject).unwrap_or(false)
                })
        };
        for a in &face.abilities {
            match a {
                AbilityAST::Keyword(k)
                    if keywords::cost_kind(&k.keyword).is_some()
                        || matches!(k.keyword.as_str(), "AFFINITY" | "MORPH" | "UNDAUNTED") =>
                {
                    // Costs are checked before proposal and again from the proposed face.
                    let player = self
                        .zones
                        .object(id)
                        .map(|o| o.controller)
                        .or_else(|| self.lki(id).map(|o| o.controller.unwrap_or(o.owner)));
                    if (k.keyword == "MAYHEM" && !self.play.discarded.contains(&id))
                        || (k.keyword == "FREERUNNING"
                            && !player.is_some_and(|p| self.play.freerunning.contains(&p)))
                    {
                        continue;
                    }
                    if let Ok(mut e) = keywords::ALL_KEYWORDS.expand(k) {
                        // CR 601.2b. Conditions on the generated ability (such
                        // as surge or spectacle) gate the cost itself.
                        e.abilities.retain(|a| {
                            a.base().condition.as_ref().is_none_or(|pred| {
                                if k.keyword == "PROWL" {
                                    return player
                                        .and_then(|p| self.play.prowl.get(&p))
                                        .is_some_and(|types| {
                                            face.subtypes.iter().any(|s| types.contains(s))
                                        });
                                }
                                holds(pred)
                            })
                        });
                        let name = &k.base.ability_id;
                        out.extend(e.rules().into_iter().map(|r| (name.clone(), r.clone())));
                    }
                }
                // CR 702.81a. The permission to cast the card and the cost that belongs only to it.
                AbilityAST::Keyword(k) if k.keyword == "RETRACE" => {
                    let Ok(e) = keywords::ALL_KEYWORDS.expand(k) else {
                        continue;
                    };
                    for price in e.rules() {
                        if price.kind != RuleKind::AdditionalCostRequire {
                            continue;
                        }
                        let mut rule = RuleModification::new(RuleKind::CastPermission);
                        rule.cost = price.cost.clone();
                        rule.params = [
                            ("action", serde_json::json!("CAST")),
                            ("zone", serde_json::json!("GRAVEYARD")),
                            ("objects", serde_json::json!({"ref":"SELF"})),
                            ("onlyMode", serde_json::json!("GRAVEYARD_ADDITIONAL")),
                        ]
                        .map(|(key, value)| (key.to_owned(), value))
                        .into();
                        out.push((k.base.ability_id.clone(), rule));
                    }
                }
                // CR 113.6b. An ability stated to function only on the battlefield changes
                // nothing about its own card elsewhere.
                AbilityAST::Static(a)
                    if a.base
                        .functions_in
                        .as_ref()
                        .is_none_or(|zs| zs.iter().any(|z| *z != Zone::Battlefield))
                        && a.base.condition.as_ref().is_none_or(holds) =>
                {
                    for e in &a.effects {
                        if let StaticEffect::Rule(r) = e {
                            // CR 601.2b. The parser's non-keyword payments are
                            // identified by typed, nonempty costs on this ability.
                            if let Some(cost_tag) = r.params.get("keyword").and_then(|v| v.as_str())
                            {
                                if cost_tag == "ALTERNATIVE" && !Self::printed_alternative(r) {
                                    continue;
                                }
                                if cost_tag.starts_with("ADDITIONAL.")
                                    && (r.kind != RuleKind::AdditionalCostRequire
                                        || cost_tag.strip_prefix("ADDITIONAL.")
                                            != Some(a.base.ability_id.as_str())
                                        || !printed_addition_params(r)
                                        || !r
                                            .params
                                            .get("optional")
                                            .is_some_and(|v| v.is_boolean())
                                        || !r.cost.as_ref().is_some_and(|c| !c.is_empty()))
                                {
                                    continue;
                                }
                            }
                            out.push((a.base.ability_id.clone(), r.clone()));
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
    /// CR 118.9a. One list in source order, after any price on
    /// the card itself. A grant always uses the actual caster.
    pub(super) fn granted_alternatives(
        &self,
        player: PlayerId,
        object: ObjectId,
        index: u32,
    ) -> Vec<RuleModification> {
        self.alternative_grants(player, object, index)
            .into_iter()
            .map(|(_, mut grant)| {
                grant.params.remove("usageKey");
                grant
            })
            .collect()
    }

    fn alternative_grants(
        &self,
        player: PlayerId,
        object: ObjectId,
        index: u32,
    ) -> Vec<(Option<ObjectId>, RuleModification)> {
        let mut view = None;
        let prices = self.library_prices(player, object, index);
        // CR 118.9a, 601.3. Without another permission no other alternative cost is allowed.
        let bound = !prices.is_empty() && !self.casts_from_library(player, object, index);
        self.play
            .rules
            .applying(RuleKind::AltCostGrant, player)
            .filter(|_| !bound)
            .filter_map(|entry| {
                let r = &entry.modification;
                // CR 118.9, 202.3. A price equal to the mana value is for the cards that `objects`
                // describes where they are cast from, also once the proposal has moved them.
                if entry.source != Some(object)
                    && r.params.get("keyword").is_some_and(|v| v == "ALTERNATIVE")
                    && r.params.contains_key("costFromManaValue")
                {
                    let known = |key: &String| {
                        let known = [
                            "keyword",
                            "players",
                            "objects",
                            "costFromManaValue",
                            "timing",
                        ];
                        known.contains(&key.as_str())
                    };
                    if !r.params.contains_key("objects") || !r.params.keys().all(known) {
                        return None;
                    }
                    let card =
                        InterpEnv::object(self, object).or_else(|| InterpEnv::lki(self, object))?;
                    if !self.covers(entry, &card) {
                        return None;
                    }
                    let mut grant = Self::priced(r.clone(), self.face_at(object, index)?)?;
                    grant.params.remove("objects");
                    return Some((entry.source, grant));
                }
                if entry.source == Some(object)
                    || !r.params.get("keyword").is_some_and(|v| v == "ALTERNATIVE")
                    || !r.params.keys().all(|key| {
                        matches!(
                            key.as_str(),
                            "keyword"
                                | "players"
                                | "castOrigin"
                                | "spells"
                                | "usageKey"
                                | "useManaValue"
                                | "nextCast"
                                | "resolvedPriceId"
                                | "timing"
                                | super::cost_laws::AS_KEYWORD
                        )
                    })
                    || !r.params.contains_key("spells")
                {
                    return None;
                }
                if let Some(key) = r.params.get("usageKey") {
                    let label = key.as_str()?;
                    if !label.starts_with("turn.accepted.price.")
                        || self
                            .play
                            .used_turn
                            .contains_key(&(entry.source?, label.to_owned()))
                    {
                        return None;
                    }
                }
                let subject = view
                    .get_or_insert_with(|| self.proposed_view(player, object, index, "ALTERNATIVE"))
                    .as_ref()?;
                if !self.matches_spell_view(entry, player, subject.clone())
                    || !self.keyword_price_open(r, player, subject)
                {
                    return None;
                }
                let mut grant = r.clone();
                // CR 107.3b, 202.3, 601.2b. This X is defined by the
                // granting effect. It does not announce an X for the spell.
                if let Some(scaled) = grant.params.remove("useManaValue") {
                    if scaled != true {
                        return None;
                    }
                    let value = subject.mana_value.max(0);
                    grant.cost = Some(vec![match r.cost.as_deref()? {
                        [
                            CostAST::PayLife {
                                amount: ValueExpressionAST::X,
                            },
                        ] => CostAST::PayLife {
                            amount: ValueExpressionAST::Literal(value),
                        },
                        [CostAST::PayMana { mana }]
                            if matches!(
                                mana.symbols(),
                                [ManaSymbol::Variable(fineprint_dsl::mana::Variable::X)]
                            ) =>
                        {
                            CostAST::PayMana {
                                mana: fineprint_dsl::mana::ManaCostDSL::parse(&format!(
                                    "{{{value}}}"
                                ))
                                .ok()?,
                            }
                        }
                        _ => return None,
                    }]);
                }
                match grant.cost.as_deref()? {
                    [
                        CostAST::CollectEvidence {
                            n: ValueExpressionAST::Literal(0..),
                        },
                    ] => {}
                    [CostAST::PayMana { mana }]
                        if !mana
                            .symbols()
                            .iter()
                            .any(|s| matches!(s, ManaSymbol::Variable(_))) => {}
                    [
                        CostAST::PayLife {
                            amount: ValueExpressionAST::Literal(0..),
                        }
                        | CostAST::PayEnergy {
                            amount: ValueExpressionAST::Literal(0..),
                        }
                        | CostAST::PlayersGainLife {
                            amount: ValueExpressionAST::Literal(0..),
                            ..
                        },
                    ] => {}
                    _ => return None,
                }
                Some((entry.source, grant))
            })
            .chain(prices)
            .collect()
    }

    /// CR 118.9, 401.5, 601.3. The costs for which `player` may cast this face of `object` from the
    /// top of their library, each as a grant of an alternative cost, if the card is there or was
    /// cast from there.
    fn library_prices(
        &self,
        player: PlayerId,
        object: ObjectId,
        index: u32,
    ) -> Vec<(Option<ObjectId>, RuleModification)> {
        let priced = |e: &&RuleEntry| library_price(e).is_some();
        if !self
            .play
            .rules
            .applying(RuleKind::CastPermission, player)
            .any(|e| priced(&e))
        {
            return vec![];
        }
        let from = self.cast_from(object);
        self.play
            .rules
            .applying(RuleKind::CastPermission, player)
            .filter(priced)
            .filter(|e| Self::names_origin(e, player, from))
            .filter(|e| self.permission_covers(e, player, object, index, Some("ALTERNATIVE")))
            .filter_map(|e| {
                let mut grant = RuleModification::new(RuleKind::AltCostGrant);
                grant.params.insert("keyword".into(), "ALTERNATIVE".into());
                let price = library_price(e)?;
                grant.cost = Some(if is_value_in_life(price) {
                    let view = self.proposed_view(player, object, index, "ALTERNATIVE")?;
                    vec![CostAST::PayLife {
                        amount: ValueExpressionAST::Literal(view.mana_value.max(0)),
                    }]
                } else {
                    price.to_vec()
                });
                Some((e.source, grant))
            })
            .collect()
    }

    /// Whether the permission `entry` of `player` is about cards in the zone `from`.
    fn names_origin(entry: &RuleEntry, player: PlayerId, from: Option<ZoneId>) -> bool {
        match priced_zone(&entry.modification) {
            Some(zone) => {
                from.is_some_and(|z| super::environment::zone(z.kind()) == zone)
                    && (zone == Zone::Exile || from == Some(ZoneId::Graveyard(player)))
            }
            None => crate::actions::names_library(entry) && from == Some(ZoneId::Library(player)),
        }
    }

    /// The zone of `object`, or the one that it was cast from if it is a spell.
    pub(super) fn cast_from(&self, object: ObjectId) -> Option<ZoneId> {
        // A proposal keeps the id the card had in the library (CR 400.7), as `proposed_view` reads.
        let current = match self.zones.object(object) {
            Some(record) => Some((object, record.zone)),
            None => self
                .lki
                .get(object)
                .and_then(|old| self.zones.object_of_card(old.card()))
                .and_then(|id| Some((id, self.zones.object(id)?.zone))),
        };
        match current {
            Some((id, ZoneId::Stack)) => self.recorded_cast_origin(id),
            other => other.map(|(_, zone)| zone),
        }
    }

    /// Whether a permission without a price of its own lets `player` cast this face of `object`
    /// from where it is for an alternative cost.
    fn casts_from_library(&self, player: PlayerId, object: ObjectId, index: u32) -> bool {
        let from = self.cast_from(object);
        self.play
            .rules
            .applying(RuleKind::CastPermission, player)
            .any(|e| {
                e.action() == Some(crate::actions::ACTION_CAST)
                    && Self::names_origin(e, player, from)
                    && e.modification.cost.is_none()
                    && self.permission_covers(e, player, object, index, Some("ALTERNATIVE"))
            })
    }

    /// Whether only the prices of [`World::library_prices`] can be paid for this cast.
    fn is_bound_to_price(&self, player: PlayerId, object: ObjectId, index: u32) -> bool {
        !self.library_prices(player, object, index).is_empty()
            && !self.casts_from_library(player, object, index)
    }

    // CR 601.2b. The proposal indexes printed and granted prices
    // together. Project that index back onto the original source before
    // committing a transaction that might have moved either object.
    pub(super) fn alternative_usage(
        &self,
        req: &CastRequest,
        choice: Option<u32>,
    ) -> Option<(ObjectId, String)> {
        let (source, grant) = self.chosen_grant(req, choice)?;
        Some((source?, grant.params.get("usageKey")?.as_str()?.to_owned()))
    }

    /// CR 702.76a, 702.173a. Whether `player` did what the keyword asks whose cost the grant `rule`
    /// is, for the spell `subject`; true for a cost of no keyword.
    fn keyword_price_open(
        &self,
        rule: &RuleModification,
        player: PlayerId,
        subject: &ObjectView,
    ) -> bool {
        let Some(keyword) = rule.params.get(super::cost_laws::AS_KEYWORD) else {
            return true;
        };
        if keyword == "PROWL" {
            let dealt = self.play.prowl.get(&player);
            let mut types = subject.characteristics.subtypes.iter();
            return dealt.is_some_and(|dealt| types.any(|t| dealt.contains(t)));
        }
        self.play.freerunning.contains(&player)
    }

    /// The keyword whose cost the granted alternative cost `choice` of `req` is.
    pub(super) fn granted_price_keyword(
        &self,
        req: &CastRequest,
        choice: Option<u32>,
    ) -> Option<String> {
        let (_, grant) = self.chosen_grant(req, choice)?;
        let name = grant.params.get(super::cost_laws::AS_KEYWORD)?;
        name.as_str().map(str::to_owned)
    }

    /// The grant of the alternative cost `choice` of `req`, if it isn't printed on the spell, with
    /// its source.
    fn chosen_grant(
        &self,
        req: &CastRequest,
        choice: Option<u32>,
    ) -> Option<(Option<ObjectId>, RuleModification)> {
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return None;
        };
        if cast_mode != "ALTERNATIVE" {
            return None;
        }
        let choice = choice? as usize;
        let bound = self.is_bound_to_price(req.caster, req.object, *face_index);
        let printed = self
            .spell_rules(req.object, *face_index, cast_mode)
            .into_iter()
            .filter(|r| {
                !bound
                    && r.kind == RuleKind::AltCostGrant
                    && r.params.get("keyword").is_some_and(|v| v == "ALTERNATIVE")
            })
            .count();
        let index = choice.checked_sub(printed)?;
        let mut grants = self.alternative_grants(req.caster, req.object, *face_index);
        (index < grants.len()).then(|| grants.swap_remove(index))
    }

    // A choice of both modes already announces the payment. Keep the
    // advertised cost slots in sync with the rules used to collect them.
    fn mark_modal_teamwork(&self, req: &CastRequest, rules: &mut [RuleModification]) {
        let Some(instance) = self.both_modes_cost(req) else {
            return;
        };
        if let Some(rule) = rules.iter_mut().find(|r| {
            r.kind == RuleKind::AdditionalCostRequire
                && !r.params.contains_key("onlyWithPermission")
                && own_cost(r)
                && if instance == "teamwork" {
                    r.params.get("keyword").is_some_and(|v| v == "TEAMWORK")
                } else {
                    r.params.get("costInstance").is_some_and(|v| v == instance)
                }
        }) {
            rule.params.insert("allModes".into(), true.into());
        }
    }

    pub(super) fn announcement_rules(
        &self,
        req: &CastRequest,
        index: u32,
        mode: &str,
    ) -> Vec<RuleModification> {
        let mut rules = self.spell_rules(req.object, index, mode);
        self.mark_modal_teamwork(req, &mut rules);
        if mode == "ALTERNATIVE" {
            if self.is_bound_to_price(req.caster, req.object, index) {
                rules.retain(|r| !Self::printed_alternative(r));
            }
            rules.extend(self.granted_alternatives(req.caster, req.object, index));
        }
        rules
    }

    pub(super) fn keyword_cost_spec(&self, req: &CastRequest) -> CostSpec {
        let mut spec = CostSpec::default();
        // CR 602.2b, 601.2b. A printed choice of activation payments
        // uses the same exclusive announcement slot as an alternate cast.
        if let CastKind::Ability { ability_id } = &req.kind {
            if self
                .play
                .nested_cost
                .as_ref()
                .is_none_or(|(id, _)| *id != req.object)
                && let Some(a) = self.activation(req.object, ability_id)
                && let Some(options) = a.cost.iter().find_map(|node| match node {
                    CostAST::PayOneOf { options } => Some(options),
                    _ => None,
                })
            {
                spec.alternative_costs = options
                    .iter()
                    .map(|option| printed_payment_label(std::slice::from_ref(option)))
                    .collect();
            }
            let prices = self.activation_prices(req);
            if !prices.is_empty() {
                spec.alternative_costs = std::iter::once("Printed cost".to_owned())
                    .chain(prices.iter().map(|cost| printed_payment_label(cost)))
                    .collect();
            }
            return spec;
        }
        if super::resolve::face_down_cast(req).is_some() {
            return spec;
        }
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return spec;
        };
        let mut repeatable = Vec::new();
        let mut capacity = 0;
        let mut mana_repeat = false;
        let mut rules = self.announcement_rules(req, *face_index, cast_mode);
        rules.extend(self.granted_cast_costs(req));
        let paired = rules.iter().filter_map(kicker_fee).nth(1).is_some();
        for r in rules {
            let Some(name) = r.params.get("keyword").and_then(|v| v.as_str()) else {
                continue;
            };
            match r.kind {
                RuleKind::AltCostGrant if name == cast_mode => {
                    spec.alternative_costs.push(name.into());
                    if r.params
                        .get("tapUpToOneCreature")
                        .is_some_and(|v| v == true)
                    {
                        spec.harmonize_candidates =
                            self.method_candidates(req.caster, Method::Convoke);
                    }
                }
                RuleKind::AdditionalCostRequire
                    if !r.params.contains_key("onlyWithPermission")
                        && optional_payment(&r)
                        && own_cost(&r) =>
                {
                    if let Some(other) = &r.fallback_cost {
                        let label = printed_payment_label;
                        spec.additional_costs.push(format!(
                            "{} (otherwise {})",
                            label(r.cost.as_deref().unwrap_or_default()),
                            label(other)
                        ));
                    } else if let Some((discount, action, selector)) = unit_price(&r) {
                        let objects = self
                            .eligible(req.caster, req.object, &action, Some(selector))
                            .into_iter()
                            .filter(|&id| id != req.object);
                        let available = match &action {
                            // CR 601.2b. One object can have several of the counters.
                            CostAction::RemoveCounters { kind, .. } => objects
                                .map(|id| self.events.markers().counter(id, kind).max(0))
                                .fold(0_usize, |sum, n| {
                                    sum.saturating_add(usize::try_from(n).unwrap_or(0))
                                })
                                .min(MAX_REMOVED),
                            _ => objects.count(),
                        };
                        capacity = capacity.max(available);
                        let verb = match action {
                            CostAction::Sacrifice => "Sacrifice",
                            CostAction::Tap => "Tap",
                            CostAction::RemoveCounters { .. } => "Remove a counter from",
                            _ => "Exile",
                        };
                        spec.additional_costs
                            .push(format!("{verb} one (reduce by {{{discount}}})"));
                    } else if paired && let Some(mana) = kicker_fee(&r) {
                        spec.additional_costs.push(format!("{name} {mana}"));
                    } else if let Some(card) = r.params.get(super::splice::CARD_NAME) {
                        let fee = printed_payment_label(r.cost.as_deref().unwrap_or_default());
                        let card = card.as_str().unwrap_or_default();
                        spec.additional_costs.push(format!("Splice {card} ({fee})"));
                    } else if cost_choices::one_of(&r).is_some() {
                        spec.additional_costs
                            .push(printed_payment_label(r.cost.as_deref().unwrap_or_default()));
                    } else {
                        spec.additional_costs.push(name.into());
                    }
                    if repeatable_payment(&r)
                        && let Some(label) = spec.additional_costs.last()
                    {
                        mana_repeat |= unit_price(&r).is_none();
                        repeatable.push(label.clone());
                    }
                }
                _ => {}
            }
        }
        for rule in self
            .imposed_costs(req)
            .iter()
            .filter(|rule| optional_payment(rule))
        {
            let label = printed_payment_label(rule.cost.as_deref().unwrap_or_default());
            if repeatable_payment(rule) {
                mana_repeat = true;
                repeatable.push(label.clone());
            }
            spec.additional_costs.push(label);
        }
        if !repeatable.is_empty() {
            if mana_repeat {
                capacity = capacity.max(self.repeat_capacity(req));
            }
            for _ in 1..capacity {
                spec.additional_costs.extend(repeatable.iter().cloned());
            }
        }
        spec
    }
    /// The additional costs of a spell: first its own, then the ones other permanents
    /// impose on it.
    pub(super) fn additional_rules(&self, req: &CastRequest) -> Vec<RuleModification> {
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return vec![];
        };
        let mut out = vec![];
        if super::resolve::face_down_cast(req).is_none() {
            out = self.spell_rules(req.object, *face_index, cast_mode);
            out.retain(|r| {
                r.kind == RuleKind::AdditionalCostRequire
                    && !r.params.contains_key("onlyWithPermission")
                    && r.params.get("keyword").and_then(|v| v.as_str()).is_some()
                    && own_cost(r)
            });
            self.mark_modal_teamwork(req, &mut out);
            out.extend(self.granted_cast_costs(req));
        }
        out.extend(self.imposed_costs(req));
        out
    }

    /// CR 118.9d, 601.2f. The additional costs that other objects impose on this
    /// spell; their selectors read the characteristics it has on the stack (CR 712.8c).
    fn imposed_costs(&self, req: &CastRequest) -> Vec<RuleModification> {
        let imposed = |e: &RuleEntry| {
            let r = &e.modification;
            r.kind == RuleKind::AdditionalCostRequire
                && !r.params.contains_key("onlyWithPermission")
                && (automatic_payments(r, 0) > 0
                    || matches!(req.kind, CastKind::Spell { .. }) && tribute(r).is_some()
                    || (matches!(req.kind, CastKind::Spell { .. })
                        && super::resolve::face_down_cast(req).is_none()
                        && linked_life(r).is_some()))
                && e.source != Some(req.object)
        };
        // Most games have none; look before describing the proposed spell.
        if !self
            .play
            .rules
            .applying(RuleKind::AdditionalCostRequire, req.caster)
            .any(imposed)
        {
            return vec![];
        }
        let moved = self.lki.get(req.object).map(|r| r.card());
        let own = moved.and_then(|card| self.zones.object_of_card(card));
        let mut stages = self.applicable_stages(req, req.object);
        link_prices(&mut stages);
        stages
            .grants
            .into_iter()
            .filter(|e| imposed(e) && (own.is_none() || e.source != own))
            .map(|mut e| {
                // Each source counts what is paid for it by itself.
                if let (Some(kind), Some(source)) = (tribute(&e.modification), e.source) {
                    let key = format!("{TRIBUTE}{}.{kind}", source.get());
                    let params = &mut e.modification.params;
                    params.insert("costInstance".into(), key.into());
                }
                e.modification
            })
            .collect()
    }

    pub(super) fn chosen_costs(
        &self,
        req: &CastRequest,
        prop: &Proposal,
    ) -> (Option<String>, Vec<keywords::AdditionalPayment>) {
        let spec = self.keyword_cost_spec(req);
        let alt = prop
            .costs
            .alternative
            .and_then(|i| spec.alternative_costs.get(i as usize))
            .map(|label| match req.kind {
                // Like printed spell costs, these are not keyword instances.
                CastKind::Ability { .. } => "ALTERNATIVE".into(),
                CastKind::Spell { .. } => label.clone(),
            });
        let rules = self.additional_rules(req);
        let mut additional: Vec<_> = prop
            .costs
            .additional
            .iter()
            .filter_map(|&i| {
                additional_at(&rules, i as usize)?
                    .params
                    .get("keyword")?
                    .as_str()
            })
            .map(|s| keywords::AdditionalPayment {
                keyword: s.into(),
                times: 1,
            })
            .collect();
        for (index, rule) in rules.iter().filter(|r| optional_payment(r)).enumerate() {
            if rule.fallback_cost.is_some()
                && !prop.costs.additional.contains(&(index as u32))
                && let Some(keyword) = rule.params.get("keyword").and_then(|v| v.as_str())
            {
                additional.push(keywords::AdditionalPayment {
                    keyword: format!("{keyword}.fallback"),
                    times: 1,
                });
            }
        }
        for rule in &rules {
            let times = automatic_payments(rule, prop.modes.len());
            if times > 0
                && let Some(keyword) = rule.params.get("keyword").and_then(|v| v.as_str())
                && (keywords::cost_kind(keyword).is_some() || keyword.starts_with("ADDITIONAL."))
            {
                additional.push(keywords::AdditionalPayment {
                    keyword: keyword.to_owned(),
                    times: times as u64,
                });
            }
        }
        if matches!(&req.kind,CastKind::Spell{cast_mode,..} if cast_mode=="JUMP_START") {
            additional.push(keywords::AdditionalPayment {
                keyword: "JUMP_START".into(),
                times: 1,
            });
        }
        (alt, additional)
    }
    // CR 702.51a, 702.66a, 702.126a. Recompute at payment after mana activations.
    fn method_candidates(&self, p: PlayerId, method: Method) -> Vec<ObjectId> {
        if method == Method::Delve {
            return self.zones.contents(ZoneId::Graveyard(p));
        }
        let typ = if method == Method::Convoke {
            "Creature"
        } else {
            "Artifact"
        };
        self.permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.permanents.get(id).is_some_and(|o| {
                    self.live_controller(id) == Some(p)
                        && !o.status().tapped
                        && !o.status().phased_out
                }) && self
                    .object(id)
                    .is_some_and(|o| o.characteristics.card_types.contains(typ))
            })
            .collect()
    }
    pub(super) fn method_capacity(&self, req: &CastRequest) -> u64 {
        if !matches!(req.kind, CastKind::Spell { .. }) {
            return 0;
        }
        self.methods_for(req.caster, req.object)
            .into_iter()
            .flat_map(|(_, m)| m.eligible)
            .collect::<std::collections::BTreeSet<_>>()
            .len() as u64
    }
    /// CR 601.2b, 601.2f. The most mana that can go into repeated payments: what the player can
    /// make, what convoke, delve and improvise pay, and what reductions of the total take off.
    fn repeat_capacity(&self, req: &CastRequest) -> usize {
        let stages = self.proposed_stages(req);
        let discounts = stages.reductions.iter().fold(0_u64, |sum, r| {
            let cost = r.modification.cost.as_deref().unwrap_or_default();
            sum.saturating_add(super::symbols::total_amount(cost))
        });
        // A definition can state any amount (R12).
        let others = discounts.min(64).saturating_add(self.method_capacity(req));
        self.available_pool(req.caster, None)
            .len()
            .saturating_add(usize::try_from(others).unwrap_or(0))
    }
    fn methods_for(&self, p: PlayerId, id: ObjectId) -> Vec<(Method, PaymentMethodOffer)> {
        let Some(f) = self.face(id) else {
            return vec![];
        };
        let grants = self.granted_methods(p, id);
        // CR 406.3a. A card in exile is turned face up before it is announced.
        let face_down = self
            .zones
            .object(id)
            .is_some_and(|o| o.face_down && o.zone != ZoneId::Exile);
        [Method::Convoke, Method::Delve, Method::Improvise]
            .into_iter()
            .filter(|m| (!face_down && keyword(f, m.keyword_id())) || grants.contains(m))
            .filter_map(|m| {
                let eligible = self.method_candidates(p, m);
                (!eligible.is_empty()).then(|| (m, keywords::method_offer(m, &eligible)))
            })
            .collect()
    }
    fn method_use(&self, method: Method, object: ObjectId) -> Result<MethodUse, PayError> {
        let mut colors = vec![];
        if method == Method::Convoke {
            let bits = self
                .object(object)
                .ok_or(PayError::Unpayable)?
                .characteristics
                .colors
                .bits();
            for (i, c) in [
                Color::White,
                Color::Blue,
                Color::Black,
                Color::Red,
                Color::Green,
            ]
            .into_iter()
            .enumerate()
            {
                if bits & (1 << i) != 0 {
                    colors.push(c);
                }
            }
        }
        Ok(MethodUse {
            object,
            colors,
            pays: Pays::Generic,
        })
    }

    // CR 702.51a. Match colored slots before generic. A dual-color creature
    // already used for one color can move if another creature covers its slot.
    // Each augmenting path visits at most five colors, irrespective of cost.
    fn assign_convoke(uses: &mut [MethodUse], color: Color, seen: &mut Vec<Color>) -> bool {
        if seen.contains(&color) {
            return false;
        }
        seen.push(color);
        for i in 0..uses.len() {
            if !uses[i].colors.contains(&color) {
                continue;
            }
            if let Pays::Color(old) = uses[i].pays
                && !Self::assign_convoke(uses, old, seen)
            {
                continue;
            }
            uses[i].pays = Pays::Color(color);
            return true;
        }
        false
    }

    pub(super) fn reveal_mana(&self, id: ObjectId, name: &str) -> Option<i64> {
        let ability = self.activation(id, name)?;
        let [fineprint_dsl::effect::Instruction::NativeEffect(n)] = ability.effect.as_slice()
        else {
            return None;
        };
        if n.id != "native.mana.reveal_top" || n.version != 1 {
            return None;
        }
        n.params.get("life")?.as_i64().filter(|&n| n >= 0)
    }
    fn reduction_steps(stages: &CostStages) -> Vec<ReductionStep> {
        stages
            .reductions
            .iter()
            .map(|r| ReductionStep {
                id: r.id,
                hybrid_halves: vec![
                    SymbolChoice::First;
                    super::symbols::labels(
                        r.modification.cost.as_deref().unwrap_or_default(),
                        true
                    )
                    .len()
                ],
            })
            .collect()
    }
    #[cfg(test)]
    pub(super) fn affordable(&self, req: &CastRequest) -> bool {
        self.affordable_with(req, 0, None)
    }
    /// Preview the same adjusted cost used at payment, with this X and only these modes, or any.
    /// In particular, a second mana cost cannot reuse the first payment's mana, and reductions
    /// apply before deciding whether a spell should appear in the priority menu.
    pub(super) fn affordable_with(&self, req: &CastRequest, x: u64, only: Option<&[u32]>) -> bool {
        self.affordable_with_payment(req, x, only, None)
    }
    pub(super) fn affordable_with_payment(
        &self,
        req: &CastRequest,
        x: u64,
        only: Option<&[u32]>,
        payment: Option<&str>,
    ) -> bool {
        let spec = self.keyword_cost_spec(req);
        let stages = self.proposed_stages(req);
        let mut proposal = Proposal::default();
        proposal.costs.x = Some(x);
        if let Some(key) = payment {
            let Some(index) = spec.additional_costs.iter().position(|label| label == key) else {
                return false;
            };
            proposal.costs.additional.push(index as u32);
        }
        let modes = self.mode_spec(req);
        let min = modes.as_ref().map_or(0, |set| set.min as usize);
        let all: Vec<u32> = match only {
            Some(only) => only.to_vec(),
            None => (0u32..)
                .take(modes.as_ref().map_or(0, |set| set.labels.len()))
                .collect(),
        };
        let n = all.len();
        let repeats = modes.as_ref().is_some_and(|s| s.repeats_allowed);
        if min > n && (n == 0 || !repeats) {
            return false;
        }
        let mut picks: Vec<usize> = if repeats {
            vec![0; min]
        } else {
            (0..min).collect()
        };
        // A mode carrying a cost cannot be represented by an empty selection.
        // Probe each minimum-sized set or multiset, bounded as in the announcement solver.
        for _ in 0..4096 {
            proposal.modes = picks.iter().map(|&i| all[i]).collect();
            for i in 0..spec.alternative_costs.len().max(1) {
                proposal.costs.alternative =
                    (!spec.alternative_costs.is_empty()).then_some(i as u32);
                for harmonize in
                    std::iter::once(None).chain(spec.harmonize_candidates.iter().copied().map(Some))
                {
                    proposal.costs.harmonize = harmonize;
                    let mut probes = Probes::offer();
                    if self.payable(req, &stages, &mut proposal, &spec, &mut probes) {
                        return true;
                    }
                }
            }
            let Some(i) = (0..min).rev().find(|&i| {
                if repeats {
                    picks[i] + 1 < n
                } else {
                    picks[i] < n - min + i
                }
            }) else {
                break;
            };
            picks[i] += 1;
            for j in i + 1..min {
                picks[j] = picks[j - 1] + usize::from(!repeats);
            }
        }
        false
    }
    /// The default answer for the costs of `req`, whose question lists `spec` (REQ-CAST-001). A
    /// cast mode that lists alternative costs can only be cast for one of them (CR 601.2b,
    /// 118.9b), so the default names the first that can be paid, with the first harmonize creature
    /// it needs, if any (CR 702.180a). If none is found, it names the first one.
    ///
    /// `self` is the state with the spell on the stack, in which its total cost is determined
    /// (CR 601.2a, 601.2f): the spell no longer counts in the zone that it left. The state doesn't
    /// change, and nothing is random.
    pub(super) fn default_cost(
        &self,
        req: &CastRequest,
        modes: &[u32],
        spec: &CostSpec,
    ) -> Option<(u32, Option<ObjectId>)> {
        let first = (!spec.alternative_costs.is_empty()).then_some((0, None));
        if spec.alternative_costs.len() < 2 && spec.harmonize_candidates.is_empty() {
            return first;
        }
        first?;
        let stages = self.proposed_stages(req);
        let mut proposal = Proposal {
            modes: modes.to_vec(),
            ..Proposal::default()
        };
        proposal.costs.x = spec.x_range.map(|(low, _)| low);
        let creatures = spec.harmonize_candidates.iter().copied().map(Some);
        let mut probes = Probes::default_answer();
        let choices = (0u32..).take(spec.alternative_costs.len()).flat_map(|i| {
            std::iter::once(None)
                .chain(creatures.clone())
                .map(move |h| (i, h))
        });
        // Each choice takes at least one probe.
        for (i, harmonize) in choices.take(MAX_DEFAULT_PROBES) {
            proposal.costs.alternative = Some(i);
            proposal.costs.harmonize = harmonize;
            if self.payable(req, &stages, &mut proposal, spec, &mut probes) {
                return Some((i, harmonize));
            }
        }
        first
    }

    /// CR-120. A missing selection uses the required fallback. Probe the
    /// same price calculation used for actual play, with the chosen cast route.
    pub(super) fn default_additional(
        &self,
        req: &CastRequest,
        modes: &[u32],
        spec: &CostSpec,
        route: Option<(u32, Option<ObjectId>)>,
    ) -> Vec<u32> {
        if spec.additional_costs.is_empty() {
            return vec![];
        }
        let stages = self.proposed_stages(req);
        if self.target_cost(req).is_none()
            && !self.additional_rules(req).iter().any(|r| {
                r.fallback_cost.is_some()
                    || can_discount(&stages, r)
                    || kicker_payment(r)
                    || cost_choices::one_of(r).is_some()
            })
        {
            return vec![];
        }
        let (alternative, harmonize) = route.unzip();
        let mut proposal = Proposal {
            modes: modes.to_vec(),
            costs: CostChoice {
                alternative,
                harmonize: harmonize.flatten(),
                x: spec.x_range.map(|(min, _)| min),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut probes = Probes::default_answer();
        if self.payable(req, &stages, &mut proposal, spec, &mut probes) {
            proposal.costs.additional
        } else {
            vec![]
        }
    }

    /// CR 601.2b, 601.2h. The additional costs in `spec` that the player could pay together with the
    /// rest of the price, whichever way the spell is cast: the question for the costs leaves out the
    /// others. A cost is left out only if it is shown to be unpayable. A repeatable one is listed as
    /// often as it can be paid.
    ///
    /// `self` is the state with the spell on the stack, as for [`World::default_cost`].
    pub(super) fn payable_additional(
        &self,
        req: &CastRequest,
        modes: &[u32],
        spec: &CostSpec,
    ) -> Vec<u32> {
        let all: Vec<u32> = (0u32..).take(spec.additional_costs.len()).collect();
        let mut board = self.clone();
        board.play.life_for_mana = true;
        // Only the player can say what some mana abilities make or cost.
        let counted = PayState::mana_sources(&board, req.caster);
        let by_hand = |(id, name): &(ObjectId, String)| {
            !counted
                .iter()
                .any(|s| s.source == *id && s.ability_id == *name)
        };
        if PayState::available_mana_abilities(self, req.caster)
            .iter()
            .any(by_hand)
        {
            return all;
        }
        let stages = board.proposed_stages(req);
        let rules = board.additional_rules(req);
        // Past the limit, every cost counts as payable.
        let mut probes = Probes {
            left: MAX_DEFAULT_PROBES,
            offer: true,
        };
        let ways: Vec<_> = match spec.alternative_costs.len() {
            0 => vec![None],
            n => (0u32..).take(n).map(Some).collect(),
        };
        let mut can_pay = |additional: &[u32]| {
            ways.iter().any(|&alternative| {
                let creatures = spec.harmonize_candidates.iter().copied().map(Some);
                std::iter::once(None).chain(creatures).any(|harmonize| {
                    let mut proposal = Proposal {
                        modes: modes.to_vec(),
                        costs: CostChoice {
                            alternative,
                            additional: additional.to_vec(),
                            x: spec
                                .x_range
                                .map(|(low, _)| board.least_x(req, additional, low)),
                            harmonize,
                            ..CostChoice::default()
                        },
                        ..Proposal::default()
                    };
                    board.payable(req, &stages, &mut proposal, spec, &mut probes)
                })
            })
        };
        let mut listed = vec![];
        for rule in rules.iter().filter(|r| optional_payment(r)) {
            // CR 702.194a. Teamwork is no part of the total cost.
            let power = rule.params.get("minTotalPower").and_then(|n| n.as_i64());
            if power.is_some_and(|n| !board.can_pay_teamwork(req.caster, n)) {
                continue;
            }
            let same = |i: &u32| {
                additional_at(&rules, *i as usize).is_some_and(|other| std::ptr::eq(rule, other))
            };
            let slots: Vec<u32> = all.iter().copied().filter(same).collect();
            // Each object sacrificed for a discount can be the one that makes the price payable.
            // Every other payment only adds to the price.
            let cheaper = unit_price(rule).is_some();
            let mut most = 0;
            for n in 1..=slots.len() {
                if can_pay(&slots[..n]) {
                    most = n;
                } else if !cheaper {
                    break;
                }
            }
            listed.extend_from_slice(&slots[..most]);
        }
        listed.sort_unstable();
        // Nothing at all looks payable: this look at the price misses something.
        if listed.is_empty() && !can_pay(&[]) {
            return all;
        }
        listed
    }

    /// CR 601.2b, 107.4e. The options of the hybrid and similar symbols with which the chosen
    /// `costs` can be paid, for the default answer: the same search as for the offer, with the same
    /// limits. `None` if it finds none.
    pub(super) fn default_symbols(
        &self,
        req: &CastRequest,
        modes: &[u32],
        spec: &CostSpec,
        costs: &CostChoice,
    ) -> Option<Vec<u32>> {
        let stages = self.proposed_stages(req);
        let mut proposal = Proposal {
            modes: modes.to_vec(),
            costs: costs.clone(),
            ..Proposal::default()
        };
        let mut probes = Probes::default_answer();
        self.selected_payable(req, &stages, &mut proposal, spec, &mut probes)
            .then_some(proposal.costs.symbol_options)
    }

    /// A required payment with two branches is selectable independently of the
    /// spell's base or alternative cost. Include optional costs only when
    /// announcing them can also reduce the price or change available
    /// targets (CR 601.2b–c, 702.33, 702.166).
    fn payable(
        &self,
        req: &CastRequest,
        stages: &CostStages,
        proposal: &mut Proposal,
        spec: &CostSpec,
        probes: &mut Probes,
    ) -> bool {
        if spec.additional_costs.is_empty() {
            return self.selected_payable(req, stages, proposal, spec, probes);
        }
        let rules = self.additional_rules(req);
        let mut groups = vec![];
        let conditional = self.target_cost(req);
        for (index, r) in rules.iter().filter(|r| optional_payment(r)).enumerate() {
            let changes_targets =
                conditional.is_some_and(|name| r.params.get("keyword").is_some_and(|k| k == name));
            if (r.fallback_cost.is_none()
                && !can_discount(stages, r)
                && !changes_targets
                && !kicker_payment(r)
                && cost_choices::one_of(r).is_none())
                || proposal.costs.additional.contains(&(index as u32))
            {
                continue;
            }
            let mut slots = vec![index as u32];
            // Increasing a quantity has only n+1 distinct prices. Do
            // not probe the powerset of its equivalent slot labels.
            if unit_price(r).is_some() {
                for i in index + 1..spec.additional_costs.len() {
                    if additional_at(&rules, i).is_some_and(|other| std::ptr::eq(r, other)) {
                        slots.push(i as u32);
                    }
                }
            }
            groups.push(slots);
        }
        if groups.is_empty() {
            return self.selected_payable(req, stages, proposal, spec, probes);
        }
        let original = std::mem::take(&mut proposal.costs.additional);
        let mut counts = vec![0; groups.len()];
        for _ in 0..MAX_DEFAULT_PROBES {
            proposal.costs.additional = original
                .iter()
                .copied()
                .chain(
                    groups
                        .iter()
                        .zip(&counts)
                        .flat_map(|(group, &n)| group[..n].iter().copied()),
                )
                .collect();
            proposal.costs.additional.sort_unstable();
            if self.selected_payable(req, stages, proposal, spec, probes) {
                return true;
            }
            let Some(next) = counts
                .iter()
                .zip(&groups)
                .position(|(&n, group)| n < group.len())
            else {
                break;
            };
            counts[..next].fill(0);
            counts[next] += 1;
        }
        proposal.costs.additional = original;
        false
    }

    /// Whether the costs of `proposal` can be paid, with a sacrifice that reduces them if they
    /// need one. Takes one of `probes` for each cost that it looks at and none if none is left. What
    /// it answers if it can't tell depends on what `probes` are for.
    fn selected_payable(
        &self,
        req: &CastRequest,
        stages: &CostStages,
        proposal: &mut Proposal,
        spec: &CostSpec,
        probes: &mut Probes,
    ) -> bool {
        // CR 702.174a. Choosing an opponent is part of the price,
        // even though the promise itself has no mana symbols.
        if !proposal.costs.additional.is_empty()
            && spec.additional_costs.iter().any(|label| label == "GIFT")
            && proposal.costs.additional.iter().any(|&i| {
                spec.additional_costs
                    .get(i as usize)
                    .is_some_and(|label| label == "GIFT")
            })
            && !InterpEnv::players(self)
                .into_iter()
                .any(|other| CastState::are_opponents(self, req.caster, other))
        {
            return false;
        }
        // A cheap route with no legal targets cannot stand in for a
        // differently targeted payment in the UI or the default answer.
        if !spec.additional_costs.is_empty() && self.target_cost(req).is_some() {
            // Test an assignment of targets together. With one legal
            // object two individually fillable slots may still conflict.
            let mut slots = Vec::new();
            for slot in CastState::target_slots(self, req, &proposal.modes, &proposal.costs) {
                let legal = legal_candidates(self, req, req.object, &slot);
                if slot.min > slot.max || slot.min > legal.len() as u64 {
                    return false;
                }
                slots.push(
                    crate::choice::TargetSlot {
                        distinct_groups: slot.distinct_groups,
                        constraint: slot.constraint.clone(),
                        previous: slot.previous,
                        groups: slot.groups,
                        min: slot.min,
                        max: slot.max.min(legal.len() as u64),
                        legal,
                        current: Vec::new(),
                    }
                    .constrain(),
                );
            }
            if crate::choice::TargetSlot::minimum_answer(&slots).is_none() {
                return false;
            }
        }
        let mut discounted;
        let mut changes = stages.reductions.iter().chain(&stages.increases);
        let stages = if changes.any(payment_dependent) {
            discounted = stages.clone();
            self.price_additional(req, &mut discounted, &proposal.costs);
            &discounted
        } else {
            stages
        };
        // CR 602.2b. Price and affordability must refer to the same
        // object, including every other target-dependent tax and discount.
        let targeted = self.activation_target_price(req);
        let varies = targeted.is_some()
            || stages
                .reductions
                .iter()
                .chain(&stages.increases)
                .any(target_dependent);
        let mut priced;
        let mut most_targets = None;
        let per_target = |list: &[RuleEntry]| {
            list.iter()
                .any(|entry| per_extra_target(&entry.modification))
        };
        let stages = if !varies && (per_target(&stages.increases) || per_target(&stages.reductions))
        {
            let slots = CastState::target_slots(self, req, &proposal.modes, &proposal.costs);
            let (mut minimum, mut maximum) = (0, 0usize);
            let mut ranges = Vec::new();
            for slot in slots {
                let legal = legal_candidates(self, req, req.object, &slot);
                if slot.min > slot.max || slot.min > legal.len() as u64 {
                    return false;
                }
                minimum += slot.min as usize;
                let most = slot.max.min(legal.len() as u64) as usize;
                maximum = maximum.saturating_add(most);
                ranges.push((slot.min as usize, most, legal));
            }
            let range = |entry: &RuleEntry| {
                matching_range(&ranges, |target| self.counts_target(entry, target))
            };
            // More targets can also make the spell cheaper.
            if maximum > minimum && per_target(&stages.reductions) {
                let mut most = stages.clone();
                price_targets(&mut most, maximum, |entry| range(entry).1);
                most_targets = Some(most);
            }
            priced = stages.clone();
            price_targets(&mut priced, minimum, |entry| range(entry).0);
            &priced
        } else {
            stages
        };
        let candidates = if let Some(price) = targeted {
            let slots = CastState::target_slots(self, req, &proposal.modes, &proposal.costs);
            let [slot] = slots.as_slice() else {
                return false;
            };
            Some((price, legal_candidates(self, req, req.object, slot)))
        } else {
            None
        };
        let prices = (varies && candidates.is_none())
            .then(|| self.target_prices(req, stages, &proposal.modes, &proposal.costs));
        let mut can_pay = |stages: &CostStages| {
            let Some(left) = probes.left.checked_sub(1) else {
                return probes.offer;
            };
            probes.left = left;
            // CR 702.119a. Emerge is never paid without a sacrifice that takes mana off.
            let announced = self.sacrifices_for(req, &proposal.costs);
            announced.is_empty() && self.affordable_proposal(req, stages, proposal, probes.offer)
                || self.affordable_sacrifice(req, stages, proposal, spec, probes)
        };
        if let Some((price, legal)) = candidates {
            return legal.into_iter().any(|target| {
                let mut adjusted = stages.clone();
                let targets = [vec![target]];
                self.filter_target_prices(&mut adjusted, &targets);
                let Ok(modification) = self.price_single_target(req, &price, &targets) else {
                    return false;
                };
                if let Some(change) = modification {
                    Self::add_intrinsic_price(req, req.object, &mut adjusted, change);
                }
                can_pay(&adjusted)
            });
        }
        let Some(prices) = prices else {
            return can_pay(stages) || most_targets.is_some_and(|most| can_pay(&most));
        };
        prices.iter().any(|(set, &count)| {
            let mut adjusted = stages.clone();
            retain_target_prices(&mut adjusted, set);
            price_targets(&mut adjusted, count, |_| count);
            can_pay(&adjusted)
        })
    }

    // CR 601.2b, 601.2f, 702.166a. Additional costs are announced
    // before calculating the total. Cost history is populated only after
    // payment and cannot establish this fact at the time the cost locks.
    fn price_additional(&self, req: &CastRequest, stages: &mut CostStages, costs: &CostChoice) {
        // CR 601.2f. An increase of the cost of one way to cast applies only to that way.
        stages.increases.retain(|entry| {
            let name = entry.modification.params.get("costKeyword");
            name.is_none_or(
                |name| matches!(&req.kind, CastKind::Spell { cast_mode, .. } if name == cast_mode),
            )
        });
        if !stages.reductions.iter().any(payment_dependent) {
            return;
        }
        let rules = self.additional_rules(req);
        stages.reductions.retain_mut(|entry| {
            if let Some(index) = entry.modification.params.get("ifAlternative") {
                return costs
                    .alternative
                    .is_some_and(|slot| Some(u64::from(slot)) == index.as_u64());
            }
            if let Some(name) = entry.modification.params.get("costKeyword") {
                if matches!(&req.kind, CastKind::Spell { cast_mode, .. } if name == cast_mode) {
                    return true;
                }
                // CR 601.2f. The reduction reaches no further than the mana of that cost.
                let generic = |rule: &RuleModification| -> u64 {
                    let mana = rule.cost.iter().flatten().filter_map(|c| match c {
                        CostAST::PayMana { mana } => Some(mana),
                        _ => None,
                    });
                    mana.flat_map(|mana| mana.symbols())
                        .map(|s| match s {
                            ManaSymbol::Generic(n) => u64::from(*n),
                            _ => 0,
                        })
                        .fold(0, u64::saturating_add)
                };
                let paid = costs
                    .additional
                    .iter()
                    .filter_map(|&slot| additional_at(&rules, slot as usize))
                    .filter(|r| r.params.get("keyword") == Some(name))
                    .map(generic)
                    .fold(0, u64::saturating_add);
                let n = paid.min(generic(&entry.modification));
                if n == 0 {
                    return false;
                }
                let Ok(mana) = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{n}}}")) else {
                    return false;
                };
                entry.modification.cost = Some(vec![CostAST::PayMana { mana }]);
                return true;
            }
            let Some(key) = entry.modification.params.get("ifAdditional") else {
                return true;
            };
            let count = costs
                .additional
                .iter()
                .filter(|&&slot| {
                    additional_at(&rules, slot as usize).and_then(|r| r.params.get("keyword"))
                        == Some(key)
                })
                .count();
            if count > 1
                && entry.modification.params.contains_key("perObjectReduction")
                && let Some(cost) = &mut entry.modification.cost
                && let [unit] = cost.as_slice()
            {
                cost.resize(count, unit.clone());
            }
            key.is_string() && count != 0
        });
    }

    // CR 601.2c, 601.2f. Only targets of this proposal affect its cost.
    // A given reduction applies once, even when several targets match it.
    pub(super) fn targeted_spell_stages(
        &self,
        req: &CastRequest,
        source: ObjectId,
        proposal: &Proposal,
    ) -> CostStages {
        let mut stages = self.spell_stages(req, source);
        self.price_additional(req, &mut stages, &proposal.costs);
        self.filter_target_prices(&mut stages, &proposal.targets);
        stages
    }

    fn filter_target_prices(&self, stages: &mut CostStages, targets: &[Vec<ChoiceTarget>]) {
        let distinct: std::collections::BTreeSet<_> = targets.iter().flatten().collect();
        price_targets(stages, targets.iter().map(Vec::len).sum(), |entry| {
            (distinct.iter())
                .filter(|target| self.counts_target(entry, target))
                .count()
        });
        for entries in [&mut stages.reductions, &mut stages.increases] {
            entries.retain(|entry| {
                !target_dependent(entry)
                    || targets
                        .iter()
                        .flatten()
                        .any(|&target| self.target_matches_price(entry, target))
            });
        }
    }

    fn target_matches_price(&self, entry: &RuleEntry, target: ChoiceTarget) -> bool {
        let Some(raw) = entry.modification.params.get("ifTargetMatches") else {
            return false;
        };
        let id = match target {
            ChoiceTarget::Object(id) => id,
            // CR 115.1. A predicate that asks for players describes those who are targets.
            ChoiceTarget::Player(p) => {
                let Ok(ObjectSelectorAST::Filter(f)) = serde_json::from_value(raw.clone()) else {
                    return false;
                };
                return raw.to_string().contains("\"IS_PLAYER\"")
                    && f.predicate.is_some_and(|test| {
                        crate::interp::eval_predicate_player(
                            self,
                            &Self::rule_context(entry),
                            &test,
                            p,
                        )
                        .unwrap_or(false)
                    });
            }
        };
        let Some(view) = self.object(id).or_else(|| self.targeting_view(raw, id)) else {
            return false;
        };
        self.view_matches(&Self::rule_context(entry), raw, &view)
    }

    /// CR 113.9. The ability `id` on the stack as an object of its own, for a selector `raw` that
    /// asks for nothing but its targets.
    fn targeting_view(&self, raw: &serde_json::Value, id: ObjectId) -> Option<ObjectView> {
        let Ok(ObjectSelectorAST::Filter(f)) = serde_json::from_value(raw.clone()) else {
            return None;
        };
        if !matches!(f.predicate.as_deref(), Some(PredicateAST::Targets { .. })) {
            return None;
        }
        let entry = self.play.stack.iter().find(|e| e.id == id)?;
        let source = entry.source?;
        let mut view = self.object(source).or_else(|| self.lki(source))?;
        view.id = id;
        view.zone = Zone::Stack;
        view.controller = Some(entry.controller);
        Some(view)
    }

    /// Whether the target is an object that the selector `raw` picks.
    pub(super) fn target_matches(
        &self,
        ctx: &EvalContext,
        raw: &serde_json::Value,
        target: ChoiceTarget,
    ) -> bool {
        let ChoiceTarget::Object(id) = target else {
            return false;
        };
        self.object(id)
            .is_some_and(|view| self.view_matches(ctx, raw, &view))
    }

    /// Whether the proposed spell has a legal target that the selector `raw` picks.
    pub(super) fn has_matching_target(&self, req: &CastRequest, raw: &serde_json::Value) -> bool {
        let ctx = super::environment::context(req.caster, req.object);
        crate::casting::CastState::target_slots(self, req, &[], &CostChoice::default())
            .iter()
            .flat_map(|slot| legal_candidates(self, req, req.object, slot))
            .any(|target| self.target_matches(&ctx, raw, target))
    }

    fn view_matches(&self, ctx: &EvalContext, raw: &serde_json::Value, view: &ObjectView) -> bool {
        let Ok(ObjectSelectorAST::Filter(filter)) = serde_json::from_value(raw.clone()) else {
            return false;
        };
        filter.count.is_none()
            && filter.zones.is_some_and(|zones| zones.contains(&view.zone))
            && filter.predicate.is_some_and(|predicate| {
                eval_predicate_object(self, ctx, &predicate, view).unwrap_or(false)
            })
    }

    // CR 601.2c/f. Preview only achievable combinations of discounts
    // and taxes, carrying the fewest picks for per-target surcharges.
    fn target_prices(
        &self,
        req: &CastRequest,
        stages: &CostStages,
        modes: &[u32],
        costs: &CostChoice,
    ) -> TargetPrices {
        let mut possible = TargetPrices::from([(PriceSet::new(), 0)]);
        let mut budget = PROBE_BUDGET;
        let prices_for = |legal: &[ChoiceTarget]| -> BTreeMap<ChoiceTarget, PriceSet> {
            legal
                .iter()
                .map(|&candidate| {
                    let set = stages
                        .reductions
                        .iter()
                        .chain(&stages.increases)
                        .enumerate()
                        .filter(|(_, entry)| {
                            target_dependent(entry) && self.target_matches_price(entry, candidate)
                        })
                        .map(|(i, _)| i)
                        .collect();
                    (candidate, set)
                })
                .collect()
        };
        let mut slots = crate::casting::CastState::target_slots(self, req, modes, costs)
            .into_iter()
            .peekable();
        while let Some(slot) = slots.next() {
            let legal = legal_candidates(self, req, req.object, &slot);
            if (legal.len() as u64) < slot.min || slot.min > slot.max {
                return TargetPrices::new();
            }
            let min = slot.min as usize;
            let max = slot.max.min(legal.len() as u64) as usize;
            let effects = prices_for(&legal);
            if let Some(second) = slots.next_if(|s| s.previous.is_some()) {
                // CR 601.2c, 601.2f. Each price set needs a single
                // achievable pair of an anchor and its allowed followers.
                let followers = legal_candidates(self, req, req.object, &second);
                let prices = prices_for(&followers);
                let follower = crate::choice::TargetSlot {
                    min: second.min,
                    max: second.max,
                    legal: followers,
                    current: vec![],
                    distinct_groups: false,
                    constraint: None,
                    previous: second.previous,
                    groups: second.groups,
                };
                let mut next = TargetPrices::new();
                for anchor in legal {
                    if !follower.follows(Some(&[anchor]), &[]) {
                        continue;
                    }
                    let group: Vec<_> = follower
                        .legal
                        .iter()
                        .copied()
                        .filter(|t| follower.follows(Some(&[anchor]), &[*t]))
                        .collect();
                    for (items, n) in group_prices(
                        &group,
                        &prices,
                        follower.min as usize,
                        follower.max as usize,
                        &mut budget,
                    ) {
                        let both: PriceSet = items.union(&effects[&anchor]).copied().collect();
                        for (earlier, m) in &possible {
                            if budget == 0 {
                                return next;
                            }
                            budget -= 1;
                            keep_price(
                                &mut next,
                                earlier.union(&both).copied().collect(),
                                n + m + 1,
                            );
                        }
                    }
                }
                possible = next;
                continue;
            }
            if slot.distinct_groups {
                // Every group contributes zero or one price. Combine
                // them without choosing multiple targets of one opponent.
                for group in &slot.groups {
                    let mut next = TargetPrices::new();
                    for (prices, n) in
                        group_prices(group, &effects, usize::from(min > 0), 1, &mut budget)
                    {
                        for (earlier, m) in &possible {
                            if budget == 0 {
                                return TargetPrices::new();
                            }
                            budget -= 1;
                            keep_price(&mut next, earlier.union(&prices).copied().collect(), n + m);
                        }
                    }
                    possible = next;
                }
                continue;
            }
            let groups = if slot.groups.is_empty() {
                vec![legal]
            } else {
                slot.groups
            };
            let mut next = TargetPrices::new();
            if min == 0 {
                next.clone_from(&possible);
            }
            for mut group in groups {
                group.sort_unstable();
                group.dedup();
                for (prices, n) in group_prices(&group, &effects, min, max, &mut budget) {
                    for (earlier, m) in &possible {
                        if budget == 0 {
                            return next;
                        }
                        budget -= 1;
                        keep_price(&mut next, earlier.union(&prices).copied().collect(), n + m);
                    }
                }
            }
            possible = next;
        }
        possible
    }

    /// The `{n}` of a cost change stated as `genericAmount`, or as `genericPerOpponent` for each
    /// opponent still in the game, if positive (CR 601.2f, 702.125a, 702.125b).
    fn generic_cost(
        &self,
        req: &CastRequest,
        ctx: &EvalContext,
        rule: &RuleModification,
    ) -> Option<Vec<CostAST>> {
        let n = if let Some(raw) = rule.params.get("genericAmount") {
            self.price_amount(req, ctx, raw)?
        } else if let Some(per) = rule.params.get("genericPerCommandCast") {
            // CR 903.8. How often this very leader was cast from the command zone.
            let (_, casts) = self.taxed_card(req.object)?;
            per.as_i64()?.checked_mul(i64::try_from(casts).ok()?)?
        } else {
            let per = rule.params.get("genericPerOpponent")?.as_i64()?;
            let opponents = resolve_reference(self, ctx, &ReferenceAST::EachOpponent).ok()?;
            per.checked_mul(i64::try_from(opponents.items.len()).ok()?)?
        };
        if n <= 0 {
            return None;
        }
        let mana = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{n}}}")).ok()?;
        Some(vec![CostAST::PayMana { mana }])
    }

    /// The cost of a change with `times`: its mana that many times, or `None` for no change.
    fn counted_cost(
        &self,
        req: &CastRequest,
        ctx: &EvalContext,
        rule: &RuleModification,
        times: &serde_json::Value,
    ) -> Option<Vec<CostAST>> {
        let n = u64::try_from(self.price_amount(req, ctx, times)?).ok()?;
        crate::casting::repeated_cost(rule.cost.as_deref()?, n).filter(|_| n > 0)
    }

    /// The value `raw` of a cost change, read as the total cost is determined.
    fn price_amount(
        &self,
        req: &CastRequest,
        ctx: &EvalContext,
        raw: &serde_json::Value,
    ) -> Option<i64> {
        // CR 601.2a,f. A proposed spell has already left the zone being
        // counted. Use a private proposal only if the amount actually
        // refers to that zone. Never move a live object during preview.
        fn reads(value: &serde_json::Value, zone: &str) -> bool {
            match value {
                serde_json::Value::Object(map) => {
                    map.get("zones")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|entries| entries.iter().any(|v| v == zone))
                        || map.values().any(|v| reads(v, zone))
                }
                serde_json::Value::Array(items) => items.iter().any(|v| reads(v, zone)),
                _ => false,
            }
        }
        {
            let amount = serde_json::from_value(raw.clone()).ok()?;
            let mut ctx = ctx.clone();
            let text = raw.to_string();
            if text.contains("\"LINKED\"") {
                self.install_links(&mut ctx);
            }
            if text.contains(CAST_SPELL) {
                ctx.bindings
                    .insert(CAST_SPELL.into(), vec![Referent::Object(req.object)]);
            }
            let ctx = &ctx;
            let zone = match self.zones.object(req.object).map(|o| o.zone) {
                Some(ZoneId::Hand(_)) => Some("HAND"),
                Some(ZoneId::Graveyard(_)) => Some("GRAVEYARD"),
                Some(ZoneId::Exile) => Some("EXILE"),
                _ => None,
            };
            if matches!(req.kind, CastKind::Spell { .. })
                && zone.is_some_and(|name| reads(raw, name))
            {
                let mut trial = self.clone();
                let stack = trial.put_on_stack(req);
                if stack == req.object {
                    return None;
                }
                let mut proposal = ctx.clone();
                if proposal.source == Some(req.object) {
                    proposal.source = Some(stack);
                }
                if let Some(spell) = proposal.bindings.get_mut(CAST_SPELL) {
                    *spell = vec![Referent::Object(stack)];
                }
                eval_value(&trial, &proposal, &amount).ok()
            } else {
                eval_value(self, ctx, &amount).ok()
            }
        }
    }

    /// `object` as the spell `player` would cast from it with this face and mode: the live
    /// object once it is on the stack, otherwise what it will become there (CR 601.3b, 708.2a).
    pub(super) fn proposed_view(
        &self,
        player: PlayerId,
        object: ObjectId,
        face_index: u32,
        mode: &str,
    ) -> Option<ObjectView> {
        let id = match self.zones.object(object) {
            Some(_) => object,
            None => self
                .zones
                .object_of_card(self.lki.get(object).map(|r| r.card())?)?,
        };
        if self.zones.object(id)?.zone == ZoneId::Stack {
            return self.object(id);
        }
        let mut view = self.interp_env().object_with(id, |board| {
            let mut value = board.live_value(id)?;
            let c = &mut value.characteristics;
            if matches!(mode, "MORPH" | "DISGUISE") {
                *c = crate::layouts::FaceDownProfile::default_2_2()
                    .characteristics()
                    .clone();
            } else if face_index != 0 {
                let face = self.spell_face(id, face_index, mode)?;
                *c = crate::objects::Characteristics::from_face(face, self.vocabulary).ok()?;
                // CR 202.3b. The mana value comes from the front face, or is 0 for a copy.
                let card = self.zones.object(id)?.card;
                value.mana_value_provenance = super::mana_value_source(
                    self.defs.get(&card)?,
                    ZoneKind::Stack,
                    true,
                    None,
                    self.events.markers().is_copy(card),
                );
            }
            // The same changes as `cost_layer` makes to the spell.
            if matches!(mode, "BESTOW" | "IMPENDING") {
                c.card_types.remove("Creature");
            }
            if mode == "BESTOW" {
                c.card_types.insert("Enchantment".into());
                c.subtypes = ["Aura".into()].into();
            }
            Some(value)
        })?;
        view.zone = Zone::Stack;
        view.face_down = matches!(mode, "MORPH" | "DISGUISE");
        view.controller = Some(player);
        Some(view)
    }

    /// Whether the entry's optional `"objects"` selector admits `subject` as it is described
    /// (R12: a malformed selector admits nothing).
    pub(super) fn covers(&self, entry: &RuleEntry, subject: &ObjectView) -> bool {
        let Some(raw) = entry.modification.params.get("objects") else {
            return true;
        };
        // The targets and variables of a resolved effect exist only while it resolves.
        if let Some(named) = Self::names_bound(entry, "objects", subject.id) {
            return named;
        }
        let mut ctx = Self::rule_context(entry);
        // CR 607.2a. A static permission reads what its source has exiled until now.
        if matches!(
            entry.modification.kind,
            RuleKind::CastPermission
                | RuleKind::PlayPermission
                | RuleKind::CostReduction
                | RuleKind::CostIncrease
        ) && raw.to_string().contains("\"LINKED\"")
        {
            self.install_links(&mut ctx);
        }
        match serde_json::from_value(raw.clone()) {
            Ok(ObjectSelectorAST::Ref(r)) => resolve_reference(self, &ctx, &r)
                .is_ok_and(|found| found.items.contains(&Referent::Object(subject.id))),
            Ok(ObjectSelectorAST::Filter(f)) => {
                f.count.is_none()
                    && f.zones
                        .as_deref()
                        .unwrap_or(&[Zone::Battlefield])
                        .contains(&subject.zone)
                    && f.predicate.as_deref().is_none_or(|p| {
                        eval_predicate_object(self, &ctx, p, subject).unwrap_or(false)
                    })
            }
            _ => false,
        }
    }

    // CR 602.2b, 601.2f. The ability itself supplies this adjustment.
    // Evaluate while its source is still in its activation zone. An
    // unbound operand is an illegal proposal, never a free adjustment.
    fn intrinsic_price(
        &self,
        player: PlayerId,
        source: ObjectId,
        adjustment: &fineprint_dsl::ability::ActivationPrice,
        target: Option<ObjectId>,
    ) -> Result<Option<RuleModification>, ()> {
        use fineprint_dsl::ability::PriceOperation;
        let mut ctx = self.linked_context(player, source);
        if let Some(target) = target {
            ctx.targets = vec![Some(crate::interp::Referent::Object(target))];
        }
        if let Some(condition) = &adjustment.condition
            && !eval_predicate_object(
                self,
                &ctx,
                condition,
                &self.object(target.unwrap_or(source)).ok_or(())?,
            )
            .map_err(|_| ())?
        {
            return Ok(None);
        }
        // CR 118.6. The mana cost of another object is part of the cost already, if there is one.
        if adjustment.mana_cost_of.is_some() {
            return Err(());
        }
        let amount = eval_value(self, &ctx, &adjustment.amount).map_err(|_| ())?;
        if amount <= 0 {
            return Ok(None);
        }
        let mana = match &adjustment.mana {
            Some(mana) => mana.clone(),
            None => {
                fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{amount}}}")).map_err(|_| ())?
            }
        };
        let mut change = RuleModification::new(match adjustment.op {
            PriceOperation::Increase => RuleKind::CostIncrease,
            PriceOperation::Reduce => RuleKind::CostReduction,
        });
        change.cost = Some(vec![CostAST::PayMana { mana }]);
        change.params.insert("activationOnly".into(), true.into());
        Ok(Some(change))
    }

    /// CR 702.6. Whether this activation has that keyword, or is a loyalty ability.
    pub(super) fn is_kind_of_activation(&self, id: ObjectId, name: &str, kind: &str) -> bool {
        if kind == LOYALTY {
            return self
                .activation(id, name)
                .is_some_and(|a| a.is_loyalty == Some(true));
        }
        self.is_keyword_activation(id, name, kind)
    }

    /// How often `player` has activated an ability of that kind this turn.
    fn kind_activations(&self, player: PlayerId, kind: Option<&str>) -> u64 {
        kind.and_then(|k| self.play.kind_uses.get(&(player, k.to_owned())))
            .copied()
            .map_or(0, u64::from)
    }

    /// Whether the spell or ability `by` was announced this turn with a target that the
    /// `ifTargetMatches` of `entry` describes, seen as it is or as it last was (CR 608.2h).
    fn aimed_at(&self, entry: &RuleEntry, by: ObjectId) -> bool {
        let Some(raw) = entry.modification.params.get("ifTargetMatches") else {
            return false;
        };
        let ctx = Self::rule_context(entry);
        let aims = self.play.chronicle.aims.iter();
        aims.filter(|(id, _, _)| *id == by).any(|(_, _, target)| {
            let view = self.object(*target).or_else(|| self.lki(*target));
            view.is_some_and(|view| self.view_matches(&ctx, raw, &view))
        })
    }

    /// How many abilities `player` has activated this turn with such a target.
    fn aimed_activations(&self, entry: &RuleEntry, player: PlayerId) -> u64 {
        let aims = self.play.chronicle.aims.iter();
        let made: std::collections::BTreeSet<ObjectId> = aims
            .filter(|(_, by, _)| *by == (player, false))
            .map(|(id, _, _)| *id)
            .collect();
        made.into_iter()
            .filter(|&id| self.aimed_at(entry, id))
            .count() as u64
    }

    /// CR 118.9, 602.2b. The costs that `req` can be activated for instead of its printed cost, by
    /// optional `COST_SET` rules. An ability with a choice of costs of its own gets none.
    fn activation_prices(&self, req: &CastRequest) -> Vec<Vec<CostAST>> {
        let CastKind::Ability { ability_id } = &req.kind else {
            return vec![];
        };
        let nested = self.play.nested_cost.as_ref();
        if nested.is_some_and(|(id, _)| *id == req.object) {
            return vec![];
        }
        let mut rules = self
            .play
            .rules
            .cost_stages(req.caster)
            .total_effects
            .into_iter()
            .filter(|e| alternative_price(&e.modification))
            .peekable();
        if rules.peek().is_none()
            || self
                .activation(req.object, ability_id)
                .is_none_or(|a| a.cost.iter().any(|c| matches!(c, CostAST::PayOneOf { .. })))
        {
            return vec![];
        }
        rules
            .filter(|e| {
                let params = &e.modification.params;
                let Some(kind) = params.get("activationKeyword").and_then(|k| k.as_str()) else {
                    return false;
                };
                let covers = |id| self.object(id).is_some_and(|o| self.covers(e, &o));
                self.is_kind_of_activation(req.object, ability_id, kind)
                    && params.get(ORDINAL).is_none_or(|n| {
                        n.as_u64() == Some(self.kind_activations(req.caster, Some(kind)) + 1)
                    })
                    && (!params.contains_key("objects") || covers(req.object))
            })
            .filter_map(|e| e.modification.cost)
            .collect()
    }

    /// CR 601.2f, 602.2b. The cost effects in force that apply to this spell or ability, with
    /// every `genericAmount` turned into the mana it stands for.
    fn applicable_stages(&self, req: &CastRequest, source: ObjectId) -> CostStages {
        let mut stages = self.play.rules.cost_stages(req.caster);
        // A price can call the spells that it is about `spells` or `objects`.
        for entry in stages.increases.iter_mut().chain(&mut stages.reductions) {
            let params = &mut entry.modification.params;
            if !params.contains_key("objects")
                && let Some(spells) = params.remove("spells")
            {
                params.insert("objects".into(), spells);
            }
        }
        let CostStages {
            grants,
            increases,
            reductions,
            total_effects,
        } = &mut stages;
        let mut lists = [grants, increases, reductions, total_effects];
        let mut subject = None;
        if lists.iter().any(|l| {
            l.iter()
                .any(|e| e.modification.params.contains_key("objects"))
        }) {
            subject = match &req.kind {
                CastKind::Spell {
                    face_index,
                    cast_mode,
                } => self.proposed_view(req.caster, source, *face_index, cast_mode),
                CastKind::Ability { .. } => self.object(source).or_else(|| self.lki(source)),
            };
        }
        for list in &mut lists {
            list.retain_mut(|entry| {
                if entry.modification.params.contains_key("activationOnly")
                    && (!matches!(req.kind, CastKind::Ability { .. })
                        || entry.modification.params.get("activationOnly")
                            != Some(&serde_json::Value::Bool(true)))
                {
                    return false;
                }
                if !self.settle_activation_increase(req, &mut entry.modification) {
                    return false;
                }
                // CR 709.5f. The cost of a special action is no cost of a spell or an ability.
                if let Some(name) = entry.modification.params.get("costKeyword")
                    && (super::specials::is_special_cost(name)
                        || !matches!(req.kind, CastKind::Spell { .. }))
                {
                    return false;
                }
                // CR 702.6. Test the actual activation, including granted
                // instances and distinct abilities on the same source.
                if let Some(keyword) = entry.modification.params.get("activationKeyword") {
                    let CastKind::Ability { ability_id } = &req.kind else {
                        return false;
                    };
                    if !keyword
                        .as_str()
                        .is_some_and(|k| self.is_kind_of_activation(req.object, ability_id, k))
                    {
                        return false;
                    }
                    // CR 602.2. Earlier activations of the same kind by the same player.
                    if let Some(ordinal) = entry.modification.params.get(ORDINAL)
                        && ordinal.as_u64()
                            != Some(self.kind_activations(req.caster, keyword.as_str()) + 1)
                    {
                        return false;
                    }
                } else if let Some(ordinal) = entry.modification.params.get(ORDINAL) {
                    // CR 602.2. Earlier activations by the same player of abilities of what the
                    // rule describes, as those objects are or were last.
                    if !matches!(req.kind, CastKind::Ability { .. }) {
                        return false;
                    }
                    let described = |id: ObjectId| {
                        let view = self.object(id).or_else(|| self.lki(id));
                        view.is_some_and(|o| self.covers(entry, &o))
                    };
                    let earlier = (self.play.chronicle.activations.iter())
                        .filter(|((p, id, _), _)| *p == req.caster && described(*id))
                        .fold(0_i64, |sum, (_, n)| sum.saturating_add(*n));
                    // CR 602.2. With `ifTargetMatches` the activations with such a target count.
                    let nth = if target_dependent(entry) {
                        self.aimed_activations(entry, req.caster).saturating_add(1)
                    } else {
                        u64::try_from(earlier).unwrap_or(0).saturating_add(1)
                    };
                    if ordinal.as_u64() != Some(nth) {
                        return false;
                    }
                }
                // CR 118.9. An alternative cost is offered with the announcement instead.
                if alternative_price(&entry.modification) {
                    return false;
                }
                // CR 702.193a–b. Only the keyword's own activation can
                // consume this reduction. Use the source permanent's live
                // mana cost, preserving the symbols for the normal solver.
                if entry.modification.params.contains_key("reduceByManaCostOf") {
                    let CastKind::Ability { ability_id } = &req.kind else {
                        return false;
                    };
                    let params = &entry.modification.params;
                    if entry.modification.kind != RuleKind::CostReduction
                        || entry.source != Some(req.object)
                        || !params.get("keyword").is_some_and(|k| k == "POWER_UP")
                        || params.get("ability").and_then(serde_json::Value::as_str)
                            != Some(ability_id.as_str())
                        || !params
                            .get("reduceByManaCostOf")
                            .is_some_and(|s| *s == serde_json::json!({"ref":"SELF"}))
                        || !self.is_keyword_activation(req.object, ability_id, "POWER_UP")
                    {
                        return false;
                    }
                    let Some(source) = self.object(req.object).filter(|o| o.entered_this_turn)
                    else {
                        return false;
                    };
                    let Some(cost) = source.characteristics.mana_cost else {
                        return false;
                    };
                    let symbols = cost
                        .symbols()
                        .iter()
                        .copied()
                        .filter(|s| !matches!(s, ManaSymbol::Variable(_)))
                        .collect();
                    let Ok(mana) = fineprint_dsl::mana::ManaCostDSL::new(symbols) else {
                        return false;
                    };
                    entry.modification.cost = Some(vec![CostAST::PayMana { mana }]);
                    return true;
                }
                // CR 601.2a/f. Preview sees the card in its initial
                // zone. At cost lock use the actual transfer to the stack.
                if let Some(origin) = entry.modification.params.get("castFrom") {
                    let initial = self
                        .zones
                        .object(req.object)
                        .map(|o| o.zone)
                        .filter(|z| *z != ZoneId::Stack)
                        .or_else(|| self.recorded_cast_origin(source));
                    if !matches!(req.kind, CastKind::Spell { .. })
                        || !super::cost_laws::cast_from(origin, initial, req.caster)
                    {
                        return false;
                    }
                }
                // CR 601.2c. Only a spell announces its targets before this price is fixed.
                if entry.modification.params.contains_key("perTarget")
                    && !matches!(req.kind, CastKind::Spell { .. })
                {
                    return false;
                }
                // A bound card keeps the change once it is on the stack as a new object.
                if entry.modification.params.contains_key("objects")
                    && Self::names_bound(entry, "objects", req.object) != Some(true)
                    && !subject.as_ref().is_some_and(|s| self.covers(entry, s))
                {
                    return false;
                }
                // CR 601.2f, 601.2i. Only committed casts precede
                // this proposal. A spell need no longer be on the stack.
                if let Some(raw) = entry.modification.params.get("castOrdinal") {
                    let Some(ordinal @ (1 | 2)) = raw.as_u64() else {
                        return false;
                    };
                    if !matches!(req.kind, CastKind::Spell { .. })
                        || !matches!(
                            entry.modification.kind,
                            RuleKind::CostIncrease | RuleKind::CostReduction
                        )
                        || !entry.modification.params.contains_key("objects")
                    {
                        return false;
                    }
                    let prior = self
                        .play
                        .cast
                        .iter()
                        .filter(|(caster, spell)| {
                            // CR 702.33d. A price for kicked spells counts only those.
                            let paid = entry.modification.params.get("ifAdditional");
                            *caster == req.caster
                                && self.covers(entry, spell)
                                // CR 115.1. A price for a target counts the spells with one.
                                && (!target_dependent(entry) || self.aimed_at(entry, spell.id))
                                && paid.and_then(|k| k.as_str()).is_none_or(|k| {
                                    self.memories
                                        .get(spell.id)
                                        .and_then(|m| m.spell_history())
                                        .is_some_and(|h| {
                                            crate::keywords::was_cast_with(
                                                h,
                                                &k.to_ascii_lowercase(),
                                            )
                                        })
                                })
                        })
                        .take(ordinal as usize)
                        .count();
                    if prior + 1 != ordinal as usize {
                        return false;
                    }
                }
                let price = matches!(
                    entry.modification.kind,
                    RuleKind::CostReduction | RuleKind::CostIncrease
                );
                let times = entry.modification.params.get("times").cloned();
                let times = times.filter(|_| price);
                if times.is_some()
                    || entry.modification.cost.is_none()
                        && entry.modification.params.contains_key("genericAmount")
                {
                    // CR 601.2f. A price "that player" pays counts what the caster did, not the
                    // controller of the effect.
                    let whose = match entry.modification.params.get("amountFor") {
                        None => entry.controller,
                        Some(who) if who == "CASTER" => req.caster,
                        Some(_) => return false,
                    };
                    let mut ctx = EvalContext::new(whose);
                    ctx.source = entry.source;
                    entry.modification.cost = match &times {
                        Some(times) => self.counted_cost(req, &ctx, &entry.modification, times),
                        None => self.generic_cost(req, &ctx, &entry.modification),
                    };
                    return entry.modification.cost.is_some();
                }
                true
            });
        }
        if let CastKind::Ability { ability_id } = &req.kind
            && !ability_id.starts_with("intrinsic:")
            && let Some(price) = self
                .activation(source, ability_id)
                .and_then(|a| a.activation_price)
            && price.on_target != Some(true)
            && let Ok(Some(modification)) = self.intrinsic_price(req.caster, source, &price, None)
        {
            Self::add_intrinsic_price(req, source, &mut stages, modification);
        }
        stages
    }

    fn activation_target_price(
        &self,
        req: &CastRequest,
    ) -> Option<Box<fineprint_dsl::ability::ActivationPrice>> {
        let CastKind::Ability { ability_id } = &req.kind else {
            return None;
        };
        if ability_id.starts_with("intrinsic:") {
            return None;
        }
        self.activation(req.object, ability_id)?
            .activation_price
            .filter(|p| p.on_target == Some(true))
    }

    fn price_single_target(
        &self,
        req: &CastRequest,
        price: &fineprint_dsl::ability::ActivationPrice,
        targets: &[Vec<ChoiceTarget>],
    ) -> Result<Option<RuleModification>, ()> {
        let [slot] = targets else { return Err(()) };
        let [ChoiceTarget::Object(target)] = slot.as_slice() else {
            return Err(());
        };
        self.intrinsic_price(req.caster, req.object, price, Some(*target))
    }

    fn add_intrinsic_price(
        req: &CastRequest,
        source: ObjectId,
        stages: &mut CostStages,
        modification: RuleModification,
    ) {
        use fineprint_base::ids::{EffectId, Timestamp};
        let list = if modification.kind == RuleKind::CostIncrease {
            &mut stages.increases
        } else {
            &mut stages.reductions
        };
        list.push(RuleEntry {
            id: EffectId::new(u64::MAX - list.len() as u64),
            controller: req.caster,
            players: [req.caster].into(),
            source: Some(source),
            timestamp: Timestamp::new(source.get()),
            modification,
        });
    }

    /// [`World::spell_stages`] in the state in which the total cost of `req` is determined: a spell
    /// is on the stack then, so it counts no more in the zone it leaves, neither for an amount nor
    /// for a condition, of the spell's own abilities or of another object's (CR 601.2a, 601.2f).
    /// The state itself doesn't change.
    pub(super) fn proposed_stages(&self, req: &CastRequest) -> CostStages {
        let as_it_is = || self.spell_stages(req, req.object);
        if !matches!(req.kind, CastKind::Spell { .. }) || !self.cost_changes_depend_on_zones(req) {
            return as_it_is();
        }
        let mut board = self.clone();
        if board.play.permission_price.is_none() {
            board.play.permission_price = Some(self.permission_terms(req, false));
        }
        let mut source = req.object;
        if board
            .zones
            .object(source)
            .is_some_and(|o| o.zone != ZoneId::Stack)
        {
            source = board.put_on_stack(req);
            if source == req.object {
                return as_it_is();
            }
        }
        match board.live_rules() {
            Ok(rules) => board.play.rules = rules,
            Err(_) => return as_it_is(),
        }
        board.spell_stages(req, source)
    }

    /// Whether a change of what `req` costs has a condition or an amount to be counted, so that
    /// it can matter where the spell is.
    fn cost_changes_depend_on_zones(&self, req: &CastRequest) -> bool {
        fn changes(r: &RuleModification) -> bool {
            matches!(
                r.kind,
                RuleKind::CostReduction
                    | RuleKind::CostIncrease
                    | RuleKind::CostMinimum
                    | RuleKind::CostSet
            )
        }
        let counted = |r: &RuleModification| {
            ["genericAmount", "times"]
                .iter()
                .any(|k| r.params.contains_key(*k))
        };
        // The cost changes that `a` states, if any, and whether one of them can vary.
        let stated = |a: &AbilityAST| {
            let AbilityAST::Static(a) = a else {
                return None;
            };
            let mut rules = a.effects.iter().filter_map(|e| match e {
                StaticEffect::Rule(r) if changes(r) => Some(r),
                _ => None,
            });
            let first = rules.next()?;
            Some(a.base.condition.is_some() || counted(first) || rules.any(counted))
        };
        let varies = |face: &CardFaceDSL| face.abilities.iter().any(|a| stated(a) == Some(true));
        if (0..=1).any(|index| self.face_at(req.object, index).is_some_and(varies)) {
            return true;
        }
        let printed = |id: ObjectId| self.face(id).is_some_and(varies);
        if self.permanents.ids().into_iter().any(printed) {
            return true;
        }
        // A granted ability is known by its rule alone; its condition holds now, but may not then.
        let states = |id: ObjectId| {
            self.face(id)
                .is_some_and(|f| f.abilities.iter().any(|a| stated(a).is_some()))
        };
        let stages = self.play.rules.cost_stages(req.caster);
        [&stages.increases, &stages.reductions, &stages.total_effects]
            .into_iter()
            .flatten()
            .any(|entry| counted(&entry.modification) || entry.source.is_some_and(|id| !states(id)))
    }

    // CR 702.41a-b, 601.2f. Compute after placement for the locked cost and
    // separately for the menu preview. Each instance is a distinct reduction.
    pub(super) fn spell_stages(&self, req: &CastRequest, source: ObjectId) -> CostStages {
        let stages = self.priced_stages(req, source);
        self.without_life_increases(req.caster, stages)
    }

    /// [`World::spell_stages`] with the mana that can be paid with life among the increases.
    fn priced_stages(&self, req: &CastRequest, source: ObjectId) -> CostStages {
        use fineprint_base::ids::{EffectId, Timestamp};
        let mut stages = self.applicable_stages(req, source);
        // CR 601.2f. Before the announcement the permission is looked up, then it is known.
        let (price, discount) = match &self.play.permission_price {
            Some(terms) => terms.clone(),
            None if matches!(req.kind, CastKind::Spell { .. }) => self.permission_terms(req, false),
            None => (vec![], 0),
        };
        if discount > 0
            && matches!(req.kind, CastKind::Spell { .. })
            && let Ok(mana) = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{discount}}}"))
        {
            let mut less = RuleModification::new(RuleKind::CostReduction);
            less.cost = Some(vec![CostAST::PayMana { mana }]);
            Self::add_intrinsic_price(req, source, &mut stages, less);
        }
        if !price.is_empty() && matches!(req.kind, CastKind::Spell { .. }) {
            let mut added = RuleModification::new(RuleKind::CostIncrease);
            added.cost = Some(price);
            Self::add_intrinsic_price(req, source, &mut stages, added);
        }
        if super::resolve::face_down_cast(req).is_some() {
            return stages;
        }
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return stages;
        };
        link_prices(&mut stages);
        let mut alternative = 0u64;
        for mut modification in self.spell_rules(req.object, *face_index, cast_mode) {
            // CR 118.9a, 601.2f. Two grants with the same keyword can
            // offer unrelated prices. Only discount the chosen instance.
            if modification.kind == RuleKind::AltCostGrant
                && modification.params.get("keyword").and_then(|v| v.as_str()) == Some(cast_mode)
            {
                let index = alternative;
                alternative += 1;
                if cast_mode == "FLASHBACK"
                    && let Some(selector) =
                        modification.params.remove("discountByGreatestManaValue")
                {
                    modification = RuleModification::new(RuleKind::CostReduction);
                    modification
                        .params
                        .insert("ifAlternative".into(), index.into());
                    modification.params.insert(
                        "genericAmount".into(),
                        serde_json::json!({
                            "AGGREGATE":{"op":"MAX","attr":"MANA_VALUE","selector":selector}
                        }),
                    );
                }
            }
            if let Some((discount, _, _)) = unit_price(&modification) {
                let Ok(mana) = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{discount}}}"))
                else {
                    continue;
                };
                let Some(key) = modification.params.remove("keyword") else {
                    continue;
                };
                modification.kind = RuleKind::CostReduction;
                modification.params.remove("optional");
                modification.params.insert("ifAdditional".into(), key);
                modification.cost = Some(vec![CostAST::PayMana { mana }]);
            }
            let list = match modification.kind {
                RuleKind::CostReduction => &mut stages.reductions,
                RuleKind::CostIncrease => &mut stages.increases,
                RuleKind::CostMinimum | RuleKind::CostSet => &mut stages.total_effects,
                _ => continue,
            };
            // CR 113.6b: a selector other than the spell itself describes what the ability does
            // once its source is on the battlefield, not a change to the source's own cost.
            if !own_cost(&modification) || modification.params.contains_key("activationOnly") {
                continue;
            }
            if !per_extra_target(&modification)
                && modification.cost.is_none()
                && modification.kind != RuleKind::CostMinimum
            {
                let Some(cost) =
                    self.generic_cost(req, &context(req.caster, source), &modification)
                else {
                    continue;
                };
                modification.cost = Some(cost);
            }
            if let Some(times) = modification.params.remove("times") {
                let ctx = context(req.caster, source);
                let Some(cost) = self.counted_cost(req, &ctx, &modification, &times) else {
                    continue;
                };
                modification.cost = Some(cost);
            }
            // As in `cost_stages`, every minimum comes before what sets the total.
            let at = match modification.kind {
                RuleKind::CostMinimum => list
                    .iter()
                    .position(|e| e.modification.kind == RuleKind::CostSet),
                _ => None,
            };
            let entry = RuleEntry {
                id: EffectId::new(u64::MAX - list.len() as u64),
                controller: req.caster,
                players: [req.caster].into(),
                source: Some(source),
                timestamp: Timestamp::new(source.get()),
                modification,
            };
            list.insert(at.unwrap_or(list.len()), entry);
        }
        if let Some(picks) = self.play.announced_sacrifices.get(&source) {
            for pick in picks {
                Self::apply_sacrifice_reduction(&mut stages, req.caster, pick);
            }
        }
        stages
    }
    fn affordable_sacrifice(
        &self,
        req: &CastRequest,
        stages: &CostStages,
        proposal: &mut Proposal,
        spec: &CostSpec,
        probes: &mut Probes,
    ) -> bool {
        // The sacrifices that the choice names already, or one more offering.
        let named = !self.sacrifices_for(req, &proposal.costs).is_empty();
        let chosen = proposal.costs.additional.clone();
        let offering = spec
            .additional_costs
            .iter()
            .enumerate()
            // The default answer names no additional cost.
            .filter(|(i, _)| probes.offer && !chosen.contains(&(*i as u32)))
            .filter_map(|(i, key)| (key == "OFFERING").then_some(Some(i as u32)));
        // CR 118.11. An announced permanent that an effect keeps can pay another item too. That is
        // enough for an offer, but doesn't show that the cost can be paid.
        let may_stay = probes.offer && self.cost_effects_may_be_replaced();
        let mut looked_at = 0;
        for index in named.then_some(None).into_iter().chain(offering) {
            let mut probe = proposal.clone();
            probe.costs.additional.extend(index);
            let wanted = self.sacrifices_for(req, &probe.costs);
            if wanted.is_empty() {
                continue;
            }
            let candidates: Vec<Vec<ObjectId>> = wanted
                .iter()
                .map(|(selector, _)| {
                    let action = CostAction::Sacrifice;
                    self.eligible(req.caster, req.object, &action, Some(selector))
                })
                .collect();
            // CR 601.2b, 601.2f. Each announced permanent takes off its own mana, and it is the
            // one that its item sacrifices: another item, also another announced one, needs
            // another permanent.
            let mut open: Vec<Vec<ObjectId>> = vec![Vec::new()];
            while let Some(ids) = open.pop() {
                if !ids.is_empty() {
                    let rest = probes.left.checked_sub(1);
                    let Some(rest) = rest.filter(|_| looked_at < MAX_ANNOUNCEMENTS) else {
                        // Too many ways to look at: the announcement or the payment decides.
                        return probes.offer;
                    };
                    probes.left = rest;
                    looked_at += 1;
                }
                if let Some(next) = candidates.get(ids.len()) {
                    let free = next.iter().rev().filter(|id| !ids.contains(id));
                    open.extend(free.map(|&id| [&ids[..], &[id]].concat()));
                    continue;
                }
                let picks: Vec<Sacrifice> = wanted
                    .iter()
                    .zip(ids)
                    .map(|((selector, by_value), id)| {
                        self.sacrifice_pick(id, selector.clone(), *by_value)
                    })
                    .collect();
                let mut adjusted = stages.clone();
                for pick in &picks {
                    Self::apply_sacrifice_reduction(&mut adjusted, req.caster, pick);
                }
                let mut announced = self.clone();
                announced
                    .play
                    .announced_sacrifices
                    .insert(req.object, picks);
                if announced.affordable_proposal(req, &adjusted, &mut probe, probes.offer)
                    || may_stay
                        && self.affordable_proposal(req, &adjusted, &mut probe, probes.offer)
                {
                    proposal
                        .costs
                        .symbol_options
                        .clone_from(&probe.costs.symbol_options);
                    return true;
                }
            }
        }
        false
    }
    fn affordable_proposal(
        &self,
        req: &CastRequest,
        stages: &CostStages,
        proposal: &mut Proposal,
        offer: bool,
    ) -> bool {
        let mut stages = stages.clone();
        self.apply_harmonize_reduction(&mut stages, req.caster, &proposal.costs);
        let stages = &stages;
        let mut slots = self.symbol_slots(req, &proposal.modes, &proposal.costs);
        let n = slots.len();
        slots.extend(super::symbols::reduction_labels(stages));
        let mut order = Self::reduction_steps(stages);
        super::symbols::any_assignment(&slots, n, |answers| {
            proposal.costs.symbol_options = answers[..n].to_vec();
            super::symbols::set_halves(&mut order, &answers[n..]);
            let (base, extra) = self.announced_bases(req, proposal);
            determine_total_cost(&base, &extra, stages, &order)
                .is_ok_and(|total| self.can_pay_total(req, proposal, &total, offer))
        })
    }

    /// The own `{T}` and `{Q}` of the ability `req` activates (CR 107.5, 107.6).
    pub(super) fn request_symbols(&self, req: &CastRequest) -> Option<OwnSymbols> {
        let CastKind::Ability { ability_id } = &req.kind else {
            return None;
        };
        let cost = self.activation(req.object, ability_id)?.cost;
        Some(OwnSymbols::of(req.object, &cost))
    }

    /// The object whose costs are paid. While its costs are announced, a spell is on the stack
    /// already, and the object that `req` names is gone (CR 400.7, 601.2a).
    fn paid_object(&self, req: &CastRequest) -> ObjectId {
        let moved =
            matches!(req.kind, CastKind::Spell { .. }) && self.zones.object(req.object).is_none();
        let top = self.play.stack.last().filter(|_| moved);
        top.map_or(req.object, |entry| entry.id)
    }

    /// The sacrifices announced for the spell `from` belong to it as `to` too.
    fn move_announced(&mut self, from: ObjectId, to: ObjectId) {
        let announced = &mut self.play.announced_sacrifices;
        if let Some(picks) = announced.remove(&from) {
            announced.insert(to, picks);
        }
    }

    /// A scratch board on which the costs of `req` are looked at.
    fn previewing(&self, req: &CastRequest) -> World {
        let mut scratch = self.clone();
        scratch.play.own_symbols = self.request_symbols(req);
        scratch.play.items_ahead = Some(ItemsAhead::nothing());
        scratch.play.previewed = Some(std::sync::Arc::new(req.clone()));
        if let CastKind::Ability { ability_id } = &req.kind {
            // CR 602.2b. The ability can leave its source while the cost is paid.
            scratch.play.activating = self.activation_with_key(req.object, ability_id);
        }
        scratch
    }

    /// The board on which the other items of `total` are paid: the mana of `plan` is made and
    /// `remaining` paid with it, after what `selected` paid (CR 601.2g, 601.2h). `None` if that
    /// can't be done. A tapped artifact can be sacrificed afterwards, but never tapped again.
    fn board_with_mana(
        &self,
        (req, proposal, total): (&CastRequest, &Proposal, &LockedCost),
        purpose: &SpendPurpose,
        (plan, answers): (&crate::mana::AutoTapSolution, &TriggerAnswers),
        selected: &[(Method, ObjectId)],
        remaining: &ManaComponent,
    ) -> Option<(World, CastRequest)> {
        let player = req.caster;
        let mut scratch = self.previewing(req);
        let mut request = req.clone();
        // CR 601.2a. The spell itself can't pay. For the default answer it is on the stack already, and
        // the object that it was is gone.
        if matches!(req.kind, CastKind::Spell { .. })
            && self.zones.object(req.object).is_some()
            && total.other().iter().any(|item| {
                matches!(
                    item,
                    CostAST::Discard { .. }
                        | CostAST::Behold { .. }
                        | CostAST::BeholdMany { .. }
                        | CostAST::Grouped { .. }
                        | CostAST::Reveal { .. }
                        | CostAST::RevealMany { .. }
                        | CostAST::ExileFromZone { .. }
                        | CostAST::PutInLibrary { .. }
                        | CostAST::PutManyInLibrary { .. }
                        | CostAST::ExileToGraveyard { .. }
                        | CostAST::CollectEvidence { .. }
                        | CostAST::Forage
                        | CostAST::Mill { .. }
                )
            })
        {
            request.object = scratch.put_on_stack(req);
        } else {
            request.object = self.paid_object(req);
        }
        if let CastKind::Spell { cast_mode, .. } = &req.kind
            && cast_mode == "SNEAK"
        {
            scratch.play.sneak.insert(request.object, None);
        }
        scratch.move_announced(req.object, request.object);
        if let Some(id) = proposal.costs.harmonize {
            scratch.permanents.set_tapped(id, true).ok()?;
        }
        // CR 601.2g. What leaves the battlefield comes last, so that an amount still counts it.
        let mut activations: Vec<_> = plan.activations.iter().collect();
        activations
            .sort_by_key(|a| self.mana_ability_uses_up_source(player, a.source, &a.ability_id));
        for a in activations {
            scratch.activate_planned(player, a, answers)?;
        }
        for &(method, id) in selected {
            let action = if method == Method::Delve {
                CostAction::Exile {
                    zone: Zone::Graveyard,
                }
            } else {
                CostAction::Tap
            };
            scratch.apply(player, request.object, &action, &[id]).ok()?;
        }
        let payment = crate::mana::plan_payment(scratch.mana_pool(player), remaining, purpose)?;
        scratch.pay_life(player, total.life_payment()).ok()?;
        crate::mana::spend(scratch.mana_pool_mut(player), &payment);
        Some((scratch, request))
    }

    /// Carries out `a` of a plan on a scratch board, with the choices that `answers` has for it.
    pub(super) fn activate_planned(
        &mut self,
        player: PlayerId,
        a: &crate::mana::AutoTapActivation,
        answers: &TriggerAnswers,
    ) -> Option<()> {
        let mut ctx = ChoiceContext::auto_default();
        let mut output = a.output;
        if let Some(picks) = answers.get(&(a.source, a.ability_id.clone())) {
            let (pick, modes) = picks.get(a.output)?;
            output = *pick;
            let answer = |&mode: &u32| ChoiceResponse::SelectModes { modes: vec![mode] };
            ctx.resume_interrupted(modes.iter().map(answer).collect(), &[]);
        }
        self.activate_mana_with_choices(&mut ctx, player, a.source, &a.ability_id, output)
            .ok()?
            .ok()?;
        Some(())
    }

    /// Whether `total` can be paid, with whatever mana abilities the player activates first. If the
    /// search reaches a limit, the answer is `offer`: what may be payable is offered, but only what
    /// is shown to be payable becomes a default answer.
    fn can_pay_total(
        &self,
        req: &CastRequest,
        proposal: &Proposal,
        total: &LockedCost,
        offer: bool,
    ) -> bool {
        self.can_pay_as_it_is(req, proposal, total, offer)
            || self
                .with_source_tapped_for_mana(req, total)
                .is_some_and(|board| board.can_pay_as_it_is(req, proposal, total, offer))
            // CR 702.132a. Another player may help, but nothing is known to be payable that way.
            || offer
                && self
                    .helped_total(req, total)
                    .is_some_and(|rest| self.can_pay_as_it_is(req, proposal, &rest, offer))
    }

    /// The mana sources that an offer looks at.
    pub(super) fn offer_sources(&self, p: PlayerId) -> OfferSources {
        let mut answers = TriggerAnswers::new();
        OfferSources {
            sources: self.listed_sources(p, Some(&mut answers)),
            answers,
            unsettled: false,
        }
    }

    /// Whether what `s` makes, or the board after it, can differ from its listed outputs or the
    /// player has to choose more than the output: a counted amount, or a choice paid for with more
    /// than {T}. Such a source shows that a cost can be paid only if the payment is carried out.
    pub(super) fn is_unsettled(&self, s: &ManaSource) -> bool {
        use fineprint_dsl::effect::Instruction;
        self.activation(s.source, &s.ability_id)
            .is_some_and(|a| match a.effect.first() {
                Some(Instruction::Repeat { .. }) => true,
                Some(Instruction::ChooseMode { .. }) => a.cost != [CostAST::TapSource],
                _ => false,
            })
    }

    /// Whether `item` takes an attacking creature of the payer and there is none that it can take.
    /// Making mana can't change that: nothing it does declares an attacker or unblocks one (CR
    /// 508.1, 509.1h).
    fn lacks_attacker(&self, req: &CastRequest, item: &CostAST) -> bool {
        use crate::permanent::AttackState;
        let player = req.caster;
        if matches!(item, CostAST::ReturnToHand { .. }) && self.is_ninjutsu(req) {
            return self.unblocked_returns(player).is_empty();
        }
        let Some(ObjectSelectorAST::Filter(filter)) = casting::selector_of(item) else {
            return false;
        };
        let Some(predicate) = &filter.predicate else {
            return false;
        };
        let own = PredicateAST::ControlledBy {
            player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
        };
        let attacks = |id: ObjectId| {
            let permanent = self.permanents.get(id);
            permanent.is_some_and(|p| p.combat().attack != AttackState::NotAttacking)
                && self.live_controller(id) == Some(player)
        };
        let PredicateAST::And(parts) = &**predicate else {
            return false;
        };
        let asks = |part: &PredicateAST| parts.iter().any(|p| p == part);
        asks(&PredicateAST::Attacking)
            && asks(&own)
            && !self.permanents.ids().into_iter().any(attacks)
    }

    /// Whether the mana ability `s` may untap something.
    fn can_untap(&self, s: &ManaSource) -> bool {
        self.activation(s.source, &s.ability_id).is_some_and(|a| {
            serde_json::to_string(&(&a.cost, &a.effect)).map_or(true, |text| text.contains("UNTAP"))
        })
    }

    /// CR 107.6, 601.2g: an untapped source that has to pay {Q} can be tapped for mana first, also
    /// for mana that nothing needs. `None` if that is no way: the cost has no mana to pay, so that
    /// no mana ability can be activated, or the source has no ability that taps and leaves it.
    fn with_source_tapped_for_mana(&self, req: &CastRequest, total: &LockedCost) -> Option<World> {
        let (player, id) = (req.caster, req.object);
        if !self.request_symbols(req)?.untaps() {
            return None;
        }
        let ManaPart::Payable(mana) = total.mana() else {
            return None;
        };
        if mana.is_zero() && waterbend_mana(total.other()).is_zero() {
            return None;
        }
        let sources = self.mana_sources(player);
        let ability = sources.iter().find(|s| {
            s.source == id
                && s.uses_tap
                && !self.mana_ability_uses_up_source(player, id, &s.ability_id)
        })?;
        let mut board = self.clone();
        board
            .activate_mana_ability(player, id, &ability.ability_id)
            .ok()?;
        Some(board)
    }

    /// [`World::can_pay_total`] with only the mana abilities that make mana the cost needs.
    fn can_pay_as_it_is(
        &self,
        req: &CastRequest,
        proposal: &Proposal,
        total: &LockedCost,
        offer: bool,
    ) -> bool {
        let mut listed = None;
        if self.can_pay_from(req, proposal, total, offer, &mut listed) {
            return true;
        }
        // Then with the sources that count only where a way to pay is carried out in full.
        listed.is_some_and(|list| {
            list.sources.iter().any(|s| list.is_unsettled(self, s))
                && self.can_pay_from(req, proposal, total, false, &mut Some(list.all()))
        })
    }

    /// Whether `total` can be paid with the sources in `listed`, which is filled in if they are
    /// needed; without the unsettled ones unless it says so.
    fn can_pay_from(
        &self,
        req: &CastRequest,
        proposal: &Proposal,
        total: &LockedCost,
        offer: bool,
        listed: &mut Option<OfferSources>,
    ) -> bool {
        let ManaPart::Payable(cost) = total.mana() else {
            return false;
        };
        let other = !total.other().is_empty() || total.life_payment() > 0;
        // CR 118.5. A payable zero costs no mana. In particular no
        // spending restrictions can apply, so skip building purpose tags.
        if !other && cost.is_zero() {
            return true;
        }
        let mut purpose = match &req.kind {
            CastKind::Spell {
                face_index,
                cast_mode,
            } => self.spell_purpose(
                req.caster,
                req.object,
                self.spell_face(req.object, *face_index, cast_mode),
                super::resolve::face_down_cast(req).is_some(),
            ),
            CastKind::Ability { ability_id } => {
                self.activation_purpose(req.caster, req.object, ability_id)
            }
        };
        if matches!(req.kind, CastKind::Spell { .. }) && !proposal.costs.additional.is_empty() {
            let rules = self.additional_rules(req);
            if proposal
                .costs
                .additional
                .iter()
                .any(|&slot| additional_at(&rules, slot as usize).is_some_and(kicker_payment))
            {
                purpose.tags.insert("spell:kicked".into());
                self.spending_permissions(req.caster, &mut purpose, None, None);
            }
        }
        if let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
            && cast_mode == "ALTERNATIVE"
            && let Some(face) = self.spell_face(req.object, *face_index, cast_mode)
        {
            purpose.tags.extend(self.alternative_laws(&face.abilities));
        }
        Self::tag_spending(&mut purpose, self.cast_spending(req));
        // CR 118.9. An alternative cost isn't the mana cost.
        if proposal.costs.alternative.is_some()
            || matches!(&req.kind, CastKind::Spell { cast_mode, .. } if cast_mode == "ALTERNATIVE")
        {
            (purpose.tags).retain(|tag| !tag.starts_with(crate::mana::FREE_SYMBOLS));
        }
        purpose
            .tags
            .extend(self.distinct_colors(req, &proposal.costs));
        let player = req.caster;
        let pool = self.mana_pool(player);
        if !other && crate::mana::plan_payment(pool, cost, &purpose).is_some() {
            return true;
        }
        let prove = listed.as_ref().is_some_and(|list| list.unsettled);
        let items = payment_order(self, player, total.other());
        let mut budget = Budget::answering(offer);
        let waterbend = waterbend_mana(total.other());
        if items.iter().any(|item| self.lacks_attacker(req, item)) {
            return false;
        }
        // A cost that no objects can pay, whatever makes the mana, needs no scratch board.
        let mut doubtful = false;
        if !items.is_empty() {
            let making = || {
                if cost.is_zero() && waterbend.is_zero() {
                    return casting::Mana::None;
                }
                let list = listed.get_or_insert_with(|| self.offer_sources(player));
                let all = list.usable(self);
                let moves = |s: &ManaSource| {
                    self.mana_ability_uses_up_source(player, s.source, &s.ability_id)
                };
                match all.iter().any(moves) {
                    true => casting::Mana::Moves,
                    false => casting::Mana::Taps,
                }
            };
            let id = self.paid_object(req);
            let mut base = self.previewing(req);
            base.move_announced(req.object, id);
            match casting::outlook(&base, player, id, id, &items, making, &mut budget) {
                Outlook::Open => {}
                Outlook::Doubtful => doubtful = true,
                Outlook::Hopeless => return false,
            }
        }
        let list = listed.get_or_insert_with(|| self.offer_sources(player));
        let mut sources = list.usable(self);
        sources.retain(|s| {
            Some(s.source) != proposal.costs.harmonize
                && self.activation(s.source, &s.ability_id).is_none_or(|a| {
                    a.timing != Some(fineprint_dsl::ability::ActivationTiming::Sorcery)
                })
        });
        // CR 107.5. A source that is tapped for mana can't be tapped again for the cost. Carrying out
        // each such way only to see that would take most of the time of an offer.
        let taps = |own: OwnSymbols| own.taps() && !own.untaps();
        if self.request_symbols(req).is_some_and(taps) && !sources.iter().any(|s| self.can_untap(s))
        {
            sources.retain(|s| s.source != req.object || !s.uses_tap);
        }
        let sacrificed: std::collections::BTreeSet<_> = sources
            .iter()
            .filter(|s| self.mana_ability_uses_up_source(player, s.source, &s.ability_id))
            .map(|s| (s.source, s.ability_id.clone()))
            .collect();
        let spell = matches!(req.kind, CastKind::Spell { .. });
        let mut substitutions = Vec::new();
        if spell && !cost.is_zero() {
            for (method, offer) in self.methods_for(player, req.object) {
                for id in offer.eligible {
                    if id != req.object && Some(id) != proposal.costs.harmonize {
                        substitutions.push((method, id));
                    }
                }
            }
        }
        // Try non-producers first, then backtrack when a particular convoke
        // or improvise assignment would consume the only colored source.
        substitutions.sort_by_key(|(_, id)| sources.iter().any(|s| s.source == *id));
        substitutions.truncate(crate::mana::MAX_SOURCES);
        // CR 701.67a, 701.67b. The sources must also make the waterbend mana, except the
        // generic part paid by tapping artifacts and creatures.
        let max_taps = if waterbend.is_zero() {
            0
        } else {
            // CR 107.6. A source that untaps for the cost can be tapped again.
            let untaps = self.request_symbols(req).is_some_and(|own| own.untaps());
            let only = crate::keywords::creatures_pay(total.other());
            let tappers = self.waterbend_tappers(player, only).len() as u64;
            waterbend
                .generic
                .min(tappers.saturating_add(u64::from(untaps)))
        };
        // Whether there may be more ways to make the mana than are looked at.
        let cut = std::cell::Cell::new(false);
        // If only the source pays besides mana, and can as it stands, then making mana with others
        // doesn't get in its way.
        let own_only = other
            && !doubtful
            && total.life_payment() == 0
            && items.iter().all(|item| takes_only_the_source(item))
            && {
                let mut scratch = self.previewing(req);
                let mut each = items.iter();
                each.all(|item| scratch.preview_activation_cost(req, item))
            };
        let mut pending = vec![(0, *cost, Vec::<(Method, ObjectId)>::new())];
        for _ in 0..4096 {
            let Some((start, remaining, selected)) = pending.pop() else {
                break;
            };
            let available: Vec<_> = sources
                .iter()
                .filter(|s| !selected.iter().any(|&(_, id)| id == s.source))
                .cloned()
                .collect();
            let most = crate::mana::MAX_SOLUTIONS;
            let limits: &[usize] = match (other, prove) {
                (true, _) => &[most],
                (false, true) => &[1, most],
                (false, false) => &[1],
            };
            let mut plans = limits
                .iter()
                .flat_map(|&limit| (0..=max_taps).map(move |taps| (limit, taps)))
                .flat_map(|(limit, taps)| {
                    let mut portion = waterbend;
                    portion.generic -= taps;
                    portion.add(&remaining);
                    let found = crate::mana::preview_auto_tap_with(
                        pool,
                        &available,
                        |s| sacrificed.contains(&(s.source, s.ability_id.clone())),
                        &portion,
                        &purpose,
                        limit,
                    );
                    // Without other items every way that is found is simulated or enough.
                    cut.set(cut.get() || other && found.len() >= limit);
                    found
                })
                .peekable();
            // Simulate filters and life costs. Their output alone overstates available resources.
            if (!other || own_only)
                && !prove
                && plans.peek().is_some_and(|plan| {
                    plan.activations.iter().all(|item| {
                        let ability = self.activation(item.source, &item.ability_id);
                        // Another source that is only tapped leaves the ability's source alone.
                        if own_only
                            && (item.source == req.object
                                || !ability.as_ref().is_some_and(|ability| {
                                    ability.cost.iter().all(|c| *c == CostAST::TapSource)
                                }))
                        {
                            return false;
                        }
                        ability.is_none_or(|ability| {
                            !ability.cost.iter().any(|c| {
                                matches!(
                                    c,
                                    CostAST::PayMana { .. }
                                        | CostAST::PayLife { .. }
                                        | CostAST::Discard { .. }
                                        | CostAST::Sacrifice {
                                            selector: ObjectSelectorAST::Filter(_),
                                            ..
                                        }
                                )
                            })
                        })
                    })
                })
            {
                return true;
            }
            // Other colors from the same sources leave the same board for the other items.
            let mut failed: Vec<Vec<usize>> = Vec::new();
            for plan in plans {
                let used: Vec<usize> = plan.activations.iter().map(|a| a.index).collect();
                if failed.contains(&used) {
                    continue;
                }
                let board = self.board_with_mana(
                    (req, proposal, total),
                    &purpose,
                    (&plan, &list.answers),
                    &selected,
                    &remaining,
                );
                let Some((scratch, request)) = board else {
                    continue;
                };
                // The first picks. A cost without a conflict needs no more.
                if !doubtful {
                    let mut scratch = scratch.clone();
                    if items
                        .iter()
                        .all(|item| scratch.preview_activation_cost(&request, item))
                    {
                        return true;
                    }
                }
                // Other picks, on the board as it is after making the mana.
                let id = request.object;
                if casting::payable(&scratch, player, id, id, &items, &mut budget) {
                    return true;
                }
                if waterbend.is_zero() {
                    failed.push(used);
                }
            }
            for (i, &(m, id)) in substitutions.iter().enumerate().skip(start).rev() {
                if !selected.iter().any(|&(_, used)| used == id)
                    && let Ok(mut use_) = self.method_use(m, id)
                {
                    // Search every legal contribution, including using a dual
                    // creature for a color the remaining sources cannot make.
                    for pays in std::iter::once(Pays::Generic)
                        .chain(use_.colors.iter().rev().copied().map(Pays::Color))
                    {
                        use_.pays = pays;
                        if let Ok(next) =
                            keywords::apply_method(m, std::slice::from_ref(&use_), &remaining)
                        {
                            let mut next_selected = selected.clone();
                            next_selected.push((m, id));
                            pending.push((i + 1, next, next_selected));
                        }
                    }
                }
            }
        }
        // CR 601.2g. The others may leave what the items need: the payment decides.
        offer && cut.get()
    }
    // CR 302.6, 602.5a, 609.4. The as-though exception is local
    // to activating abilities. It neither grants haste nor changes attacks.
    pub(super) fn activation_haste(&self, p: PlayerId, id: ObjectId) -> bool {
        self.has_live_haste(id)
            || self
                .play
                .rules
                .applying(fineprint_dsl::ability::RuleKind::TimingPermission, p)
                .any(|entry| {
                    entry.action() == Some("ACTIVATION_HASTE")
                        && self.combat_selects(entry, "objects", id)
                })
    }

    pub(super) fn facts(
        &self,
        p: PlayerId,
        id: ObjectId,
        a: &ActivatedAbilityAST,
    ) -> ActivationFacts {
        let key = (id, self.uses_key(id, a));
        let perm = self.permanents.get(id);
        let twice = a.limits.is_some() && self.boasts_twice(p, id, &a.base.ability_id);
        let again = a.limits.is_some() && self.exhausts_again(p, id, &a.base.ability_id);
        let limits = a.limits.as_ref().map(|v| ActivationLimit {
            group: None,
            per_turn: v
                .iter()
                .filter_map(|l| l.per_turn)
                .min()
                .map(|n| if twice { n.max(2) } else { n }),
            per_game: (v.iter().filter_map(|l| l.per_game).min())
                .filter(|_| !again)
                .map(|n| n.saturating_add(self.power_up_extras(p, id, &a.base.ability_id))),
        });
        let mut ctx = self.linked_context(p, id);
        if a.activate_only_if.is_some() {
            for player in InterpEnv::players(self) {
                let var = super::flow::granter_variable(player);
                (ctx.bindings).insert(var, vec![crate::interp::Referent::Player(player)]);
            }
        }
        let only_if_met = a
            .activate_only_if
            .iter()
            .filter(|_| super::keywords_payments::threshold(a).is_none())
            .chain(a.base.condition.iter())
            .all(|pred| {
                self.object(id)
                    .is_some_and(|obj| eval_predicate_object(self, &ctx, pred, &obj) == Ok(true))
            })
            && a.base.functions_in.as_ref().is_none_or(|zs| {
                self.zones
                    .object(id)
                    .is_some_and(|o| zs.contains(&super::environment::zone(o.zone.kind())))
            })
            && self.keyword_step_allows(id, &a.base.ability_id)
            && a.activation_price.as_deref().is_none_or(|price| {
                price.on_target == Some(true) || self.intrinsic_price(p, id, price, None).is_ok()
            });
        let spell = self.spell_controller(id);
        let controller = self.live_controller(id).or(spell).unwrap_or(p);
        let permitted_activators = a.activators.map(|who| {
            use fineprint_dsl::ability::ActivationPermission;
            InterpEnv::players(self)
                .into_iter()
                .filter(|&player| {
                    (perm.is_some_and(|o| !o.status().phased_out) || spell.is_some())
                        && match who {
                            ActivationPermission::AnyPlayer => true,
                            ActivationPermission::Opponents => self.opponents(controller, player),
                            ActivationPermission::Owner => {
                                self.zones.object(id).is_some_and(|o| o.owner == player)
                            }
                            ActivationPermission::AttackedPlayer => {
                                self.permanents.attack_target(id)
                                    == Some(crate::permanent::AttackTarget::Player(player))
                            }
                            // Whoever it is was put into the ability as it was given.
                            ActivationPermission::Granter => false,
                            ActivationPermission::EnchantedController => {
                                let Some(crate::permanent::AttachTarget::Permanent(target)) =
                                    self.permanents.attached_to(id)
                                else {
                                    return false;
                                };
                                self.live_controller(target) == Some(player)
                                    && self.combat_object(target).is_some_and(|object| {
                                        object.characteristics.card_types.contains("Creature")
                                    })
                            }
                        }
                })
                .collect()
        });
        let permitted_activators = permitted_activators.or_else(|| {
            let taps = a.base.is_mana_ability == Some(true)
                && Self::only_taps(a)
                && self.may_tap_anothers(p, id);
            taps.then(|| vec![controller, p])
        });
        // CR 702.6a. Only the marked equip ability gets the timing
        // permission, leaving other sorcery-speed activations unchanged.
        let timing = if a.timing == Some(fineprint_dsl::ability::ActivationTiming::Sorcery)
            && self
                .play
                .rules
                .applying(fineprint_dsl::ability::RuleKind::TimingPermission, p)
                .any(|r| {
                    r.action() == Some("EQUIP")
                        && r.modification
                            .params
                            .get("timing")
                            .is_some_and(|v| v == "INSTANT")
                })
            && self.is_keyword_activation(id, &a.base.ability_id, "EQUIP")
        {
            Some(fineprint_dsl::ability::ActivationTiming::Instant)
        } else {
            a.timing
        };
        ActivationFacts {
            controller,
            permitted_activators,
            timing,
            limits,
            uses_this_turn: self.play.used_turn.get(&key).copied().unwrap_or_default(),
            uses_this_game: self.play.used_game.get(&key).copied().unwrap_or_default(),
            // CR 506.8c–e. "Before attackers are declared" is about the first combat phase.
            only_if_met: only_if_met
                && !(self.play.first_combat_finished
                    && timing.is_some_and(|t| t.first_combat_only())),
            is_loyalty: a.is_loyalty == Some(true),
            loyalty_activated_this_turn: self.loyalty_spent(p, id),
            requires_tap_symbol: OwnSymbols::of(id, &a.cost).is_due(),
            is_creature: self
                .combat_object(id)
                .is_some_and(|v| v.characteristics.card_types.contains("Creature")),
            has_haste: self.activation_haste(p, id),
            controlled_since_turn: perm.map_or(0, |v| v.controlled_since_turn()),
            controller_turn: self.play.turns.get(&p).copied().unwrap_or_default(),
            timing_context: self.activation_timing(p, id, a),
        }
    }
    /// Counts an activation for the rules about the first activation of a kind each turn.
    fn count_kind(&mut self, player: PlayerId, id: ObjectId, name: &str) {
        if !self.uses_turn_fact(ORDINAL) {
            return;
        }
        let kind = self.activation_keyword(id, name).or_else(|| {
            self.is_kind_of_activation(id, name, LOYALTY)
                .then_some(LOYALTY)
        });
        if let Some(kind) = kind {
            let n = self
                .play
                .kind_uses
                .entry((player, kind.to_owned()))
                .or_default();
            *n = n.saturating_add(1);
        }
    }
    fn mark_used(&mut self, id: ObjectId, name: &str) {
        let key = match self.activation_with_key(id, name) {
            Some((_, _, key)) => (id, key),
            None => (id, name.to_owned()),
        };
        for uses in [&mut self.play.used_game, &mut self.play.used_turn] {
            let n = uses.entry(key.clone()).or_default();
            *n = n.saturating_add(1);
        }
        if self
            .activation(id, name)
            .is_some_and(|a| a.is_loyalty == Some(true))
        {
            if self.uses_turn_fact(super::loyalty_window::MORE) {
                let n = self.play.chronicle.loyalty_uses.entry(id).or_default();
                *n = n.saturating_add(1);
            }
            if !self.play.loyalty.insert(id) {
                self.play.loyalty_again.insert(id);
            }
        }
    }
    /// CR 118.9. The costs that are announced, with what can be paid with life instead.
    pub(super) fn cost_nodes(
        &self,
        request: &CastRequest,
        alternative: Option<u32>,
    ) -> Vec<CostAST> {
        self.payable_with_life(request.caster, self.stated_nodes(request, alternative))
    }

    fn stated_nodes(&self, request: &CastRequest, alternative: Option<u32>) -> Vec<CostAST> {
        if let Some((id, nodes)) = &self.play.nested_cost
            && *id == request.object
        {
            return nodes.clone();
        }
        match &request.kind {
            CastKind::Ability { ability_id } => {
                let Some(mut a) = self.activation(request.object, ability_id) else {
                    return vec![];
                };
                // CR 118.9. The first answer is the printed cost.
                if let Some(i) = alternative.and_then(|i| (i as usize).checked_sub(1))
                    && let Some(cost) = self.activation_prices(request).into_iter().nth(i)
                {
                    return cost;
                }
                // CR 601.2b, 601.2f. Replace the choice in place, retaining
                // every common item. An unresolved node is unpayable.
                let mut nodes = Vec::new();
                for cost in a.cost.drain(..) {
                    let chosen = match &cost {
                        CostAST::PayOneOf { options } => {
                            alternative.and_then(|i| options.get(i as usize).cloned())
                        }
                        _ => None,
                    };
                    match chosen {
                        // Each part is an item of its own, so that its mana joins the total.
                        Some(CostAST::Composite { costs }) => nodes.extend(costs),
                        chosen => nodes.push(chosen.unwrap_or(cost)),
                    }
                }
                nodes
            }
            CastKind::Spell {
                cast_mode,
                face_index,
            } => {
                if matches!(cast_mode.as_str(), "CASCADE" | "WITHOUT_PAYING") {
                    return vec![];
                }
                // CR 118.9, 107.3b. X is 0 in the mana value that is paid as life.
                if cast_mode == PAYING_LIFE {
                    let value = self
                        .proposed_view(request.caster, request.object, *face_index, cast_mode)
                        .map_or(0, |view| view.mana_value.max(0));
                    return vec![CostAST::PayLife {
                        amount: ValueExpressionAST::Literal(value),
                    }];
                }
                // CR 118.9, 107.3b, 701.67a. X is 0 in this mana value too.
                if cast_mode == WATERBENDING {
                    let value = self
                        .proposed_view(request.caster, request.object, *face_index, cast_mode)
                        .map_or(0, |view| view.mana_value.max(0));
                    let mana = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{value}}}"));
                    return mana
                        .map(|mana| CostAST::Waterbend {
                            mana,
                            creatures_only: false,
                        })
                        .into_iter()
                        .collect();
                }
                // CR 118.8, 118.9, 601.2f. A printed price on a
                // graveyard permission either replaces or adds to the
                // mana cost. Include it in the same locked total.
                if matches!(
                    cast_mode.as_str(),
                    "GRAVEYARD_ALTERNATIVE" | "GRAVEYARD_ADDITIONAL"
                ) {
                    let mut costs = Vec::new();
                    if cast_mode == "GRAVEYARD_ADDITIONAL"
                        && let Some(mana) = self
                            .face_at(request.object, *face_index)
                            .and_then(|f| f.mana_cost.clone())
                    {
                        costs.push(CostAST::PayMana { mana });
                    }
                    for rule in self.cost_rules(request.object, *face_index) {
                        if Self::own_cast_permission(&rule, "GRAVEYARD")
                            && rule.params.get("onlyMode").and_then(|v| v.as_str())
                                == Some(cast_mode)
                        {
                            costs.extend(rule.cost.unwrap_or_default());
                        }
                    }
                    return costs;
                }
                // CR 702.133a. This is a permission with a mandatory
                // additional cost, not an alternative to the mana cost.
                if cast_mode == "JUMP_START" {
                    let mut costs = self
                        .face_at(request.object, *face_index)
                        .and_then(|f| f.mana_cost.clone())
                        .map_or_else(Vec::new, |mana| vec![CostAST::PayMana { mana }]);
                    for rule in self.cost_rules(request.object, *face_index) {
                        if rule
                            .params
                            .get("onlyWithPermission")
                            .is_some_and(|p| p.as_str() == Some(cast_mode.as_str()))
                        {
                            costs.extend(rule.cost.unwrap_or_default());
                        }
                    }
                    return costs;
                }
                if cast_mode != "NORMAL"
                    && let Some(nodes) = self
                        .announcement_rules(request, *face_index, cast_mode)
                        .into_iter()
                        .filter(|r| {
                            r.kind == RuleKind::AltCostGrant
                                && r.params.get("keyword").and_then(|v| v.as_str())
                                    == Some(cast_mode)
                        })
                        .nth(alternative.unwrap_or(0) as usize)
                        .and_then(|r| r.cost)
                {
                    return super::specials::with_listed_mana(nodes);
                }
                self.alternative_cost(request.object, cast_mode, *face_index)
                    .map(|mana| vec![CostAST::PayMana { mana }])
                    .unwrap_or_default()
            }
        }
    }
}

impl ActivateState for World {
    fn activation_facts(&self, req: &CastRequest) -> ActivationFacts {
        let id = req.object;
        if let CastKind::Ability { ability_id } = &req.kind
            && let Some(a) = self.activation(id, ability_id)
        {
            return self.facts(req.caster, id, &a);
        }
        ActivationFacts {
            controller: req.caster,
            permitted_activators: None,
            timing: None,
            limits: None,
            uses_this_turn: 0,
            uses_this_game: 0,
            only_if_met: false,
            is_loyalty: false,
            loyalty_activated_this_turn: false,
            requires_tap_symbol: false,
            is_creature: false,
            has_haste: false,
            controlled_since_turn: 0,
            controller_turn: 0,
            timing_context: self.timing(req.caster),
        }
    }
    fn cost_basis(&self, req: &CastRequest, _: ObjectId, prop: &Proposal) -> CostBasis {
        let mut basis = self.announced_bases(req, prop).0;
        // Reject an invalid target expression, even if another legal
        // target made the activation visible during the earlier preview.
        if let Some((source, ability, _)) = &self.play.activating
            && *source == req.object
            && let Some(price) = ability
                .activation_price
                .as_deref()
                .filter(|p| p.on_target == Some(true))
            && self.price_single_target(req, price, &prop.targets).is_err()
        {
            basis.mana = ManaPart::Unpayable;
        }
        basis
    }
    fn additional_cost_bases(
        &self,
        req: &CastRequest,
        _: ObjectId,
        prop: &Proposal,
    ) -> Vec<CostBasis> {
        self.announced_bases(req, prop).1
    }
    fn note_proposal(&mut self, req: &CastRequest, stack_object: ObjectId, proposal: &Proposal) {
        self.note_announcement(req, stack_object, proposal);
    }
    fn refresh_activation_costs(&mut self, req: &CastRequest, proposal: &Proposal) {
        let price = self.activation_target_price(req);
        if price.is_some()
            || self
                .play
                .costs
                .reductions
                .iter()
                .chain(&self.play.costs.increases)
                .any(target_dependent)
        {
            let mut stages = self.targeted_spell_stages(req, req.object, proposal);
            // cost_basis marks an unevaluable price unpayable.
            if let Some(price) = price
                && let Ok(Some(change)) = self.price_single_target(req, &price, &proposal.targets)
            {
                Self::add_intrinsic_price(req, req.object, &mut stages, change);
            }
            self.play.costs = stages;
        }
    }
    fn cost_stages(&self) -> &CostStages {
        &self.play.costs
    }
    fn reduction_order(&self, _: &CastRequest, _: ObjectId, _: &Proposal) -> Vec<ReductionStep> {
        Self::reduction_steps(&self.play.costs)
    }
    fn choose_reductions(
        &self,
        ctx: &mut ChoiceContext<'_>,
        req: &CastRequest,
        stack_object: ObjectId,
        proposal: &Proposal,
    ) -> Result<Vec<ReductionStep>, Interrupt> {
        let mut order = self.reduction_order(req, stack_object, proposal);
        let halves = super::symbols::ask_symbols(
            ctx,
            req.caster,
            stack_object,
            super::symbols::reduction_labels(self.cost_stages()),
            "CR 601.2f",
        )?;
        super::symbols::set_halves(&mut order, &halves);
        Self::choose_reduction_order(ctx, req.caster, stack_object, order)
    }
    fn base_history(&self, req: &CastRequest, _: ObjectId, prop: &Proposal) -> SpellHistory {
        let mut h = SpellHistory {
            x_value: prop.costs.x.and_then(|x| i64::try_from(x).ok()),
            cast_face: match &req.kind {
                CastKind::Spell { face_index, .. } => Some(face_index.to_string()),
                _ => None,
            },
            ..SpellHistory::default()
        };
        let (alt, additional) = self.chosen_costs(req, prop);
        keywords::record_spell_history(&mut h, alt.as_deref(), &additional);
        // CR 607.2j. A price that an effect gives as the cost of a keyword was paid as that cost.
        if let Some(name) = self.granted_price_keyword(req, prop.costs.alternative) {
            h.costs_paid.push(name.to_ascii_lowercase());
        }
        if let Some(i) = prop.costs.alternative
            && self.keyword_cost_spec(req).alternative_costs.len() > 1
        {
            h.costs_paid.push(format!("alternative.{i}"));
        }
        let extra = self.additional_rules(req);
        // CR 601.2b. A printed cost that was announced with both modes was paid too.
        for rule in &extra {
            if rule.params.get("allModes").is_some_and(|v| v == true)
                && automatic_payments(rule, prop.modes.len()) > 0
                && let Some(key) = rule.params.get("costInstance").and_then(|v| v.as_str())
            {
                h.costs_paid.push(key.to_owned());
            }
        }
        for &i in &prop.costs.additional {
            h.additional_costs.insert(format!("instance.{i}"), true);
            // Record the named link separately from the ordinary
            // kicker tally. A single payment still increments it once.
            if let Some(fee) = additional_at(&extra, i as usize).and_then(kicker_fee)
                && let CastKind::Spell {
                    face_index,
                    cast_mode,
                } = &req.kind
                && let Some(face) = self.spell_face(req.object, *face_index, cast_mode)
            {
                // Leave the history of spells without a linked trigger
                // unchanged (including previously recorded replays).
                let link = format!("kicker.{fee}");
                let key = format!("costPaid.{link}");
                let quoted = format!("\"{key}\"");
                if face
                    .abilities
                    .iter()
                    .any(|a| serde_json::to_string(a).is_ok_and(|text| text.contains(&quoted)))
                {
                    h.costs_paid.push(link);
                }
            }
            if let Some(key) = additional_at(&extra, i as usize)
                .and_then(|rule| rule.params.get("costInstance"))
                .and_then(|v| v.as_str())
            {
                h.costs_paid.push(key.to_owned());
            }
        }
        h
    }
    fn record_activation(&mut self, req: &CastRequest, _id: ObjectId) {
        if let CastKind::Ability { ability_id } = &req.kind {
            self.count_kind(req.caster, req.object, ability_id);
            self.record_ability_use(req.caster, req.object);
            self.mark_used(req.object, ability_id);
        }
    }
}

impl World {
    /// CR 107.4h, 205.4g. Whether `id` has the snow supertype now, whatever is printed on it.
    pub(super) fn is_snow(&self, id: ObjectId) -> bool {
        self.object(id)
            .is_some_and(|o| o.characteristics.supertypes.contains("Snow"))
    }
    /// CR 106.3, 605.3b. Snapshot before a sacrifice removes the
    /// source. Pool previews, triggered production and the actual
    /// payment must agree on every rider of every individual unit.
    pub(super) fn mana_origins(&self, id: ObjectId) -> Vec<crate::mana::ManaRider> {
        let Some(object) = self.object(id).or_else(|| self.lki(id)) else {
            return vec![];
        };
        let face = &object.characteristics;
        let mut tags = Vec::new();
        for (quality, present) in [
            ("treasure", face.subtypes.contains("Treasure")),
            ("creature", face.card_types.contains("Creature")),
            ("artifact", face.card_types.contains("Artifact")),
            ("desert", face.subtypes.contains("Desert")),
            ("cave", face.subtypes.contains("Cave")),
            (
                "basicLand",
                face.card_types.contains("Land") && face.supertypes.contains("Basic"),
            ),
        ] {
            if !present {
                continue;
            }
            let rider = format!("manaFrom.{quality}");
            let source = super::replacement::MANA_SOURCE;
            if self.uses_text(&[
                &format!("\"costPaid.{rider}\""),
                &format!("\"activation.{rider}\""),
                &format!("\"source\":\"{quality}\""),
                &format!("\"{source}\":\"{quality}\""),
                &format!("\"manaOnlyFrom\":\"{quality}\""),
                &format!("\"manaFrom\":\"{quality}\""),
            ]) {
                tags.push(crate::mana::ManaRider::new(&rider));
            }
        }
        tags
    }

    /// CR 605.3b. A mandatory effect printed after production resolves
    /// immediately within the same activation.
    pub(super) fn mana_instructions(
        a: &ActivatedAbilityAST,
    ) -> (
        &[fineprint_dsl::effect::Instruction],
        Option<&[fineprint_dsl::effect::Instruction]>,
    ) {
        use fineprint_dsl::{ability::EventSubject, effect::Instruction, expr::PlayerSelectorAST};
        let costs = Self::mana_cost_items(a);
        let costs: &[CostAST] = &costs;
        let tap_only = *costs == [CostAST::TapSource];
        let supported = |last: &Instruction| match last {
            Instruction::DealDamage {
                unpreventable: None | Some(false),
                source: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                recipients: EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Controller)),
                amount: ValueExpressionAST::Literal(n),
                divided: None,
                excess_to: None,
                choice: None,
            } => tap_only && *n > 0,
            // The source must still be on the battlefield when it receives
            // the counters. These input costs never move it to another zone.
            Instruction::PutCounters {
                objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                count: ValueExpressionAST::Literal(1..),
                ..
            } => matches!(
                costs,
                [CostAST::TapSource]
                    | [CostAST::PayMana { .. }, CostAST::TapSource]
                    | [
                        CostAST::TapSource,
                        CostAST::PayLife { .. } | CostAST::CollectEvidence { .. }
                    ]
            ),
            Instruction::PutCounters {
                objects: ObjectSelectorAST::Ref(ReferenceAST::Controller),
                kind,
                count: ValueExpressionAST::Literal(1..),
                ..
            } => matches!(kind.as_str(), "poison" | "rad" | "experience"),
            Instruction::LoseLife {
                player:
                    PlayerSelectorAST::Ref(ReferenceAST::Controller | ReferenceAST::EachOpponent)
                    | PlayerSelectorAST::Players(fineprint_dsl::expr::PlayerGroup::AllPlayers),
                amount: ValueExpressionAST::Literal(1..),
            } => true,
            // CR 603.12a. It uses the stack, so nothing is announced before the mana is there.
            Instruction::ReflexiveTrigger {
                targets: None,
                payment: None,
                if_action_taken,
                ..
            } => if_action_taken.iter().all(|step| {
                matches!(
                    step,
                    Instruction::Remember { .. }
                        | Instruction::LoseLife { .. }
                        | Instruction::GainLife { .. }
                        | Instruction::PutCounters { .. }
                )
            }),
            Instruction::If {
                cond,
                then,
                otherwise: None,
            } if tap_only
                && Self::mana_guard(cond)
                && matches!(
                    then.as_slice(),
                    [Instruction::GainLife {
                        player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                        amount: ValueExpressionAST::Literal(1..)
                    }]
                ) =>
            {
                true
            }
            Instruction::If {
                cond:
                    PredicateAST::Compare {
                        cmp: fineprint_dsl::expr::Cmp::Eq,
                        lhs,
                        rhs,
                    },
                then,
                otherwise: None,
            } => matches!(costs,
                [CostAST::TapSource,CostAST::RemoveCounters{kind,from:ObjectSelectorAST::Ref(ReferenceAST::SelfRef),amount:ValueExpressionAST::Literal(1..)}]
                if matches!(lhs.as_ref(),ValueExpressionAST::Attr{reference:ReferenceAST::SelfRef,attr:fineprint_dsl::expr::ObjectAttr::Counters(name)} if name==kind)
                && **rhs==ValueExpressionAST::Literal(0)
                && matches!(then.as_slice(),[Instruction::Sacrifice{
                    player:PlayerSelectorAST::Ref(ReferenceAST::Controller),
                    selector:ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                    count:ValueExpressionAST::Literal(1),choice:None}])
            ),
            Instruction::CreateContinuousEffect {
                effects,
                duration: fineprint_dsl::effect::DurationAST::Permanent,
                lock_affected_set: None,
            } => {
                tap_only
                    && matches!(effects.as_slice(), [StaticEffect::Rule(r)]
                        if stays_tapped(r, &serde_json::json!({"ref":"SELF"})))
            }
            Instruction::GainLife {
                player:
                    PlayerSelectorAST::Ref(ReferenceAST::Controller | ReferenceAST::EachOpponent),
                amount: ValueExpressionAST::Literal(1..),
            } => true,
            // CR 602.5d, 118.12a. Only with priority, never while another cost is paid.
            Instruction::NativeEffect(call) if call.id == UNLESS_PAID => {
                a.timing == Some(fineprint_dsl::ability::ActivationTiming::Instant)
                    && Self::mana_ransom(call).is_some()
            }
            // CR 502.3. It only arranges the return in the next untap step.
            Instruction::NativeEffect(call) => {
                call.id == "native.zone.return_in_untap_step"
                    && call.version == 1
                    && call.params.len() == 1
                    && call.params.get("objects") == Some(&serde_json::json!({"ref":"SELF"}))
            }
            // A roll or flip with nothing of its own after it.
            Instruction::RandomTrial { body, .. } => body.is_empty(),
            // CR 603.7a. Nothing is chosen as the ability is created, so it needs no announcement.
            Instruction::CreateDelayedTrigger {
                targets: None,
                captures: None,
                ..
            } => true,
            // "If this ability has been activated four or more times this turn".
            Instruction::If {
                cond: PredicateAST::Compare { lhs, rhs, .. },
                then,
                otherwise: None,
            } => {
                matches!(lhs.as_ref(), ValueExpressionAST::Memory(key)
                    if key.strip_prefix("ability.activationThisTurn.")
                        == Some(a.base.ability_id.as_str()))
                    && matches!(rhs.as_ref(), ValueExpressionAST::Literal(_))
                    && matches!(
                        then.as_slice(),
                        [Instruction::CreateDelayedTrigger {
                            targets: None,
                            captures: None,
                            ..
                        }]
                    )
            }
            _ => false,
        };
        let Some(index) = a.effect.iter().position(supported) else {
            return (&a.effect, None);
        };
        let (outputs, tail) = a.effect.split_at(index);
        if outputs.is_empty()
            || matches!(outputs.first(),Some(Instruction::NativeEffect(call)) if call.id=="native.mana.reveal_top")
            || !tail.iter().all(supported)
        {
            (&a.effect, None)
        } else {
            (outputs, Some(tail))
        }
    }

    /// The players and the cost of the step [`UNLESS_PAID`] of a mana ability.
    fn mana_ransom(
        call: &fineprint_dsl::effect::NativeEffectAST,
    ) -> Option<(fineprint_dsl::expr::PlayerSelectorAST, Vec<CostAST>)> {
        let read = |key: &str| call.params.get(key).cloned();
        let players: fineprint_dsl::expr::PlayerSelectorAST =
            serde_json::from_value(read("players")?).ok()?;
        let costs: Vec<CostAST> = serde_json::from_value(read("costs")?).ok()?;
        (call.version == 1 && call.params.len() == 2 && !costs.is_empty())
            .then_some((players, costs))
    }

    /// CR 118.12a, 101.4. Whether one of the players whom the step [`UNLESS_PAID`] of `tail` names
    /// pays, so that no mana is made. The offer ends with the first payment.
    fn mana_is_bought_off(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        tail: &[fineprint_dsl::effect::Instruction],
    ) -> Result<bool, Interrupt> {
        for step in tail {
            let fineprint_dsl::effect::Instruction::NativeEffect(call) = step else {
                continue;
            };
            let Some((players, costs)) = (call.id == UNLESS_PAID)
                .then(|| Self::mana_ransom(call))
                .flatten()
            else {
                continue;
            };
            for player in crate::effects::players_of(self, ctx, &players)? {
                let mut paid = ctx.clone();
                if crate::effects::EffectHost::pay_resolution_cost(
                    self, choices, player, &costs, false, &mut paid,
                )? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// CR 605.3b. What a mode does after its mana: a change of the source itself that asks nothing.
    pub(super) fn is_mode_follow_up(step: &fineprint_dsl::effect::Instruction) -> bool {
        use fineprint_dsl::effect::{DurationAST, Instruction};
        matches!(step, Instruction::CreateContinuousEffect {
            effects,
            duration: DurationAST::UntilEndOfTurn,
            lock_affected_set: None,
        } if !effects.is_empty() && effects.iter().all(|effect| matches!(effect,
            StaticEffect::Char(c)
                if serde_json::to_value(&c.affected).ok() == Some(serde_json::json!({"ref":"SELF"}))
                    && c.modification.op == "SET_COLORS")))
    }

    /// The mana of a mode, before its follow-ups (see [`World::is_mode_follow_up`]).
    pub(super) fn mode_mana(
        effect: &[fineprint_dsl::effect::Instruction],
    ) -> &[fineprint_dsl::effect::Instruction] {
        let end = effect
            .iter()
            .position(Self::is_mode_follow_up)
            .filter(|&i| i > 0 && effect[i..].iter().all(Self::is_mode_follow_up));
        &effect[..end.unwrap_or(effect.len())]
    }

    /// A color chosen as this object entered is fixed until it changes zones.
    /// No new choice is made when the mana ability resolves.
    pub(super) fn matches_stored_color(&self, id: ObjectId, a: &ActivatedAbilityAST) -> bool {
        let Some(fineprint_dsl::effect::Instruction::NativeEffect(call)) = a.effect.first() else {
            return true;
        };
        if !call.params.contains_key("onlyChosenColor") {
            return true;
        }
        // Any of the colors, if two were chosen.
        ["chosenColor", "chosenColor2"].iter().any(|key| {
            matches!(self.memories.get(id).and_then(|m| m.choice(key)),
                Some(crate::memory::ChoiceValue::Color(color))
                    if call.params.get("chosenColor").and_then(|v| v.as_str())
                        == Some(color.as_str()))
        })
    }

    /// CR 106.6. Decode the restriction both for resolution and for payment planning.
    /// Never silently discard an unknown qualifier on mana.
    pub(super) fn mana_restriction(
        n: &fineprint_dsl::effect::NativeEffectAST,
        resolving: bool,
    ) -> Result<Option<crate::mana::ManaRestriction>, ()> {
        use crate::mana::ManaRestriction;
        let reveal = n.id == "native.mana.reveal_top";
        for (key, value) in &n.params {
            match key.as_str() {
                "player" | "mana" | "amount" | "chosenColor" => {}
                "life" if reveal => {}
                "keepUntil"
                    if resolving && (value == "END_OF_COMBAT" || value == "END_OF_TURN") => {}
                "firebends"
                    if resolving
                        && value == true
                        && n.params
                            .get("keepUntil")
                            .is_some_and(|k| k == "END_OF_COMBAT") => {}
                "exceptNonartifactSpells" | "exceptSpells" if !reveal && value == true => {}
                "spendOnly" if n.id == "native.mana.add" => {}
                "spellBenefit" | crate::mana::NOT_GENERIC if Self::mana_benefit(n).is_some() => {}
                "onlyChosenColor"
                    if !resolving
                        && n.id == "native.mana.add"
                        && value == true
                        && n.params.contains_key("chosenColor") => {}
                _ => return Err(()),
            }
        }
        fn kind(text: &str) -> bool {
            matches!(
                text,
                "artifact"
                    | "battle"
                    | "creature"
                    | "enchantment"
                    | "instant"
                    | "land"
                    | "luminary"
                    | "sorcery"
                    | "kindred"
            ) || text.strip_prefix("creature:").is_some_and(|name| {
                fineprint_dsl::vocab::RulesVocabulary::bundled().is_ok_and(|v| {
                    v.subtypes_of("Creature")
                        .any(|t| t.to_ascii_lowercase() == name)
                })
            }) || text.strip_prefix("subtype:").is_some_and(|name| {
                fineprint_dsl::vocab::RulesVocabulary::bundled().is_ok_and(|v| {
                    v.subtype_groups.iter().any(|group| {
                        group.subtypes.iter().any(|t| {
                            t.eq_ignore_ascii_case(name)
                                && !name.bytes().any(|c| c.is_ascii_uppercase())
                        })
                    })
                })
            })
        }
        let atomic = |tag: &str| {
            matches!(
                tag,
                "spell"
                    | "ability"
                    | "spell:graveyard"
                    | "spell:exile"
                    | "spell:face-down"
                    | "spell:own-leader"
                    | "spell:creature-like-leader"
                    | "spell:colorless"
                    | "ability:colorless"
                    | "ability:keyword:equip"
                    | "ability:keyword:power_up"
                    | "ability:keyword:crew"
                    | "special:face-up"
                    | "special:creature-up"
                    | "spell:noncreature"
                    | "spell:legendary"
                    | "spell:legendary-creature"
                    | "spell:multicolored"
                    | "spell:has-x"
                    | "spell:kicked"
                    | "spell:colored-without-x"
                    | "spell:graveyard-flashback"
                    | "spell:colors:1"
                    | "spell:colors:2"
                    | "spell:colors:3"
                    | "spell:colors:4"
                    | "spell:colors:5"
                    | "spell:permanent"
                    | "spell:historic"
                    | "spell:outlaw"
                    | "ability:outlaw"
                    | "cost:has-x"
                    | "cost:has-c"
                    | "cost:disturb"
                    | "cost:cumulative-upkeep"
                    | "cost:morph"
                    | "special:manifest-up"
                    | "spell:not-in-starting-deck"
                    | "spell:nonhand"
                    | "spell:no-abilities"
                    | "ability:class-level"
                    | "spell:color:white"
                    | "spell:color:blue"
                    | "spell:color:black"
                    | "spell:color:red"
                    | "spell:color:green"
                    | "spell:not-owned"
                    | "special:unlock"
                    | "special:foretell"
            ) || tag.strip_prefix("spell:mv-ge:").is_some_and(|n| {
                n.parse::<u32>()
                    .is_ok_and(|m| (1..=MAX_VALUE_TAG).contains(&m) && m.to_string() == n)
            }) || tag.strip_prefix("spell:keyword:").is_some_and(|name| {
                name.bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
                    && keywords::ALL_KEYWORDS
                        .get(&name.to_ascii_uppercase())
                        .is_some()
            }) || (!resolving
                && matches!(
                    tag,
                    "spell:creature-of-chosen-type"
                        | "ability:creature-of-chosen-type"
                        | "spell:of-chosen-type"
                        | "ability:of-chosen-type"
                        | "spell:of-chosen-color"
                ))
                || tag
                    .strip_prefix("spell:")
                    .or_else(|| tag.strip_prefix("ability:"))
                    .is_some_and(|name| {
                        kind(name)
                            || name
                                .strip_prefix("colorless:")
                                .is_some_and(|rest| rest.starts_with("subtype:") && kind(rest))
                    })
        };
        // Tags joined with `+` are one quality: the payment has all of them.
        let atomic = |tag: &str| {
            let parts: std::collections::BTreeSet<&str> = tag.split('+').collect();
            parts.len() == tag.split('+').count()
                && parts.len() <= 4
                && parts.into_iter().all(&atomic)
        };
        if n.params.contains_key("exceptSpells") {
            // CR 106.6. Everything but the cost of a spell.
            return if ["spendOnly", "exceptNonartifactSpells"]
                .iter()
                .any(|key| n.params.contains_key(*key))
            {
                Err(())
            } else {
                Ok(Some(ManaRestriction::only_for([
                    "ability", "other", "special",
                ])))
            };
        }
        match (
            n.params.get("spendOnly"),
            n.params.get("exceptNonartifactSpells"),
        ) {
            (None, None) => Ok(None),
            (None, Some(_)) => Ok(Some(ManaRestriction::only_for([
                "artifact",
                "spell:artifact",
                "ability",
                "other",
                "special",
            ]))),
            // CR 106.6. The native accepts either one legacy string
            // or a nonempty union of distinct, atomic spending tags.
            (Some(serde_json::Value::Array(entries)), None) => {
                if !(2..=12).contains(&entries.len()) {
                    return Err(());
                }
                let mut tags = std::collections::BTreeSet::new();
                for entry in entries {
                    let tag = entry.as_str().ok_or(())?;
                    if !atomic(tag) || !tags.insert(tag) {
                        return Err(());
                    }
                }
                Ok(Some(ManaRestriction::only_for(tags)))
            }
            (Some(v), None) => match v.as_str() {
                // A placeholder for validating a printed activation.
                // output_restriction binds it when producing real units.
                Some(
                    "spell:creature-of-chosen-type"
                    | "spell:of-chosen-type"
                    | "ability:of-chosen-type"
                    | "spell:of-chosen-color",
                ) if !resolving => Ok(Some(ManaRestriction::only_for([]))),
                Some("spell:instant-or-sorcery") => Ok(Some(ManaRestriction::only_for([
                    "spell:instant",
                    "spell:sorcery",
                ]))),
                Some("artifact:spell-or-any-ability") => Ok(Some(ManaRestriction::only_for([
                    "spell:artifact",
                    "ability",
                ]))),
                Some("except-hand-spells") => Ok(Some(ManaRestriction::only_for([
                    "spell:nonhand",
                    "ability",
                    "other",
                    "special",
                ]))),
                Some(tag) if atomic(tag) => Ok(Some(ManaRestriction::only_for([tag]))),
                Some(tag) => {
                    if let Some(name) = tag
                        .strip_suffix(":spell-or-ability")
                        .filter(|name| kind(name))
                    {
                        Ok(Some(ManaRestriction::only_for([
                            format!("spell:{name}").as_str(),
                            format!("ability:{name}").as_str(),
                        ])))
                    } else {
                        Err(())
                    }
                }
                None => Err(()),
            },
            _ => Err(()),
        }
    }
    pub(super) fn output_restriction(
        &self,
        id: ObjectId,
        name: &str,
    ) -> Option<crate::mana::ManaRestriction> {
        let a = self.activation(id, name)?;
        // fixed_production checked that every output shares this restriction.
        use fineprint_dsl::effect::Instruction;
        let mut first = a.effect.first()?;
        for _ in 0..2 {
            first = match first {
                Instruction::ChooseMode { modes, .. } => modes.first()?.effect.first()?,
                Instruction::Repeat { body, .. } => body.first()?,
                _ => break,
            };
        }
        let Instruction::NativeEffect(n) = first else {
            return None;
        };
        // CR 106.6, 607.2d. Snapshot the creature type as mana is
        // produced. It remains restricted after its source leaves.
        let restriction = Self::mana_restriction(n, false).ok()??;
        let Some(spend) = n.params.get("spendOnly") else {
            return Some(restriction);
        };
        let values = spend
            .as_array()
            .map_or_else(|| std::slice::from_ref(spend), Vec::as_slice);
        if !values
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s.contains("of-chosen-")))
        {
            return Some(restriction);
        }
        let choice = self.memories.get(id).and_then(|m| m.choice("chosenType"));
        let color = self.memories.get(id).and_then(|m| m.choice("chosenColor"));
        let bound = |tag: &str| {
            if tag == "spell:of-chosen-color" {
                let Some(crate::memory::ChoiceValue::Color(letter)) = color else {
                    return None;
                };
                let word = match letter.to_ascii_lowercase().as_str() {
                    "w" | "white" => "white",
                    "u" | "blue" => "blue",
                    "b" | "black" => "black",
                    "r" | "red" => "red",
                    "g" | "green" => "green",
                    _ => return None,
                };
                return Some(format!("spell:color:{word}"));
            }
            if let Some(prefix) = tag.strip_suffix(":of-chosen-type") {
                return match choice? {
                    crate::memory::ChoiceValue::CreatureType(ty) => {
                        Some(format!("{prefix}:subtype:{}", ty.to_ascii_lowercase()))
                    }
                    crate::memory::ChoiceValue::CardType(ty) => {
                        Some(format!("{prefix}:{}", ty.to_ascii_lowercase()))
                    }
                    _ => None,
                };
            }
            if let Some(prefix) = tag.strip_suffix(":creature-of-chosen-type") {
                if let Some(crate::memory::ChoiceValue::CreatureType(ty)) = choice {
                    return Some(format!("{prefix}:creature:{}", ty.to_ascii_lowercase()));
                }
                return None;
            }
            Some(tag.to_owned())
        };
        // A tag without its choice allows nothing.
        let tags: Vec<String> = values
            .iter()
            .filter_map(|v| {
                let parts: Option<Vec<String>> = v.as_str()?.split('+').map(bound).collect();
                parts.map(|parts| parts.join("+"))
            })
            .collect();
        Some(crate::mana::ManaRestriction::only_for(
            tags.iter().map(String::as_str),
        ))
    }

    /// [`PayState::mana_sources`]. With `answers`, also the abilities that cause a triggered mana
    /// ability whose player has something to choose: one output for each choice, and what to pick
    /// and answer for it. Only a preview may use these, because the player decides (CR 608.2d).
    fn listed_sources(&self, p: PlayerId, answers: Option<&mut TriggerAnswers>) -> Vec<ManaSource> {
        self.remembering(|| self.read_sources(p, answers))
    }

    fn read_sources(
        &self,
        p: PlayerId,
        mut answers: Option<&mut TriggerAnswers>,
    ) -> Vec<ManaSource> {
        let listeners = self.mana_listeners();
        let mut triggered = |id: ObjectId, name: &str, taps: bool, outputs: Vec<ManaOutput>| {
            let Some(answers) = answers.as_deref_mut() else {
                let mut outputs = outputs;
                for output in &mut outputs {
                    output.triggered =
                        Self::triggered_preview(&listeners, id, taps, &output.types)?;
                }
                return Some(outputs);
            };
            let (mut all, mut picks) = (vec![], vec![]);
            for (pick, output) in outputs.into_iter().enumerate() {
                for (modes, extra) in Self::triggered_choices(&listeners, id, taps, &output.types) {
                    picks.push((pick, modes));
                    all.push(ManaOutput {
                        triggered: extra,
                        ..output.clone()
                    });
                }
            }
            if picks.iter().any(|(_, modes)| !modes.is_empty()) {
                answers.insert((id, name.to_owned()), picks);
            }
            Some(all)
        };
        let mut sources: Vec<_> = self
            .available_mana_abilities(p)
            .into_iter()
            .filter_map(|(id, name)| {
                // CR 118.3c. Never let automatic payment decide what else to spend.
                let ability = self.activation(id, &name);
                if !self.pays_automatically(p, id, &name, ability.as_ref()) {
                    return None;
                }
                // CR-026. A single tap with fixed alternatives is one
                // source, not a collection of separately tappable sources.
                if let Some(options) = ability
                    .as_ref()
                    .and_then(|a| self.tap_alternatives(p, id, a))
                {
                    let restriction = self.output_restriction(id, &name);
                    let benefit = ability.as_ref().and_then(Self::output_benefit);
                    let taps = ability
                        .as_ref()
                        .is_none_or(|a| a.cost.contains(&CostAST::TapSource));
                    let law = self.output_law(id, taps);
                    let outputs = options
                        .into_iter()
                        .flat_map(|units| law.options(units))
                        .map(|units| {
                            let mut output = ManaOutput::new(&units);
                            if let Some(r) = restriction.clone() {
                                output = output.restricted(r);
                            }
                            if let Some(b) = benefit.clone() {
                                output = output.with_rider(Self::bind_benefit(b, p));
                            }
                            output.riders.extend(self.mana_origins(id));
                            if let Some(r) = self.anothers_mana(p, id) {
                                output = output.restricted(r);
                            }
                            output
                        })
                        .collect();
                    let outputs = triggered(id, &name, taps, outputs)?;
                    let mut source = ManaSource::new(id, &name, outputs);
                    source.uses_tap = taps;
                    source.source_is_snow = self.is_snow(id);
                    return Some(source);
                }
                // Nor what to make.
                if ability.is_some_and(|a| Self::asks_what_to_make(&a)) {
                    return None;
                }
                let taps = self
                    .activation(id, &name)
                    .is_none_or(|a| a.cost.contains(&CostAST::TapSource));
                let made = self
                    .output_law(id, taps)
                    .options(self.production(id, &name)?);
                let mut outputs = vec![];
                for units in made {
                    let mut output = ManaOutput::new(&units);
                    if let Some(r) = self.output_restriction(id, &name) {
                        output = output.restricted(r);
                    }
                    if let Some(b) = self
                        .activation(id, &name)
                        .as_ref()
                        .and_then(Self::output_benefit)
                    {
                        output = output.with_rider(Self::bind_benefit(b, p));
                    }
                    // CR 118.3, 602.5. Intrinsic abilities tap. A cost without {T} can still be
                    // paid once the source is tapped.
                    output.riders.extend(self.mana_origins(id));
                    if let Some(r) = self.anothers_mana(p, id) {
                        output = output.restricted(r);
                    }
                    outputs.push(output);
                }
                let outputs = triggered(id, &name, taps, outputs)?;
                let mut entry = ManaSource::new(id, &name, outputs);
                entry.uses_tap = taps;
                entry.source_is_snow = self.is_snow(id);
                Some(entry)
            })
            .collect();
        // Entries are activated in this order: a source is tapped before it is sacrificed.
        sources.sort_by_key(|s| (s.source, !s.uses_tap));
        sources
    }
}

impl PayState for World {
    fn note_work_limit(&mut self, limit: &crate::choice::WorkLimit) {
        self.report_limit(limit);
    }
    fn note_definition_error(&mut self, e: &crate::choice::DefinitionError) {
        self.report_definition(e);
    }
    fn mana_pool(&self, p: PlayerId) -> &ManaPool {
        self.play.pools.get(&p).unwrap_or(&self.play.empty)
    }
    fn mana_pool_mut(&mut self, p: PlayerId) -> &mut ManaPool {
        self.play.pools.entry(p).or_default()
    }
    fn available_mana_abilities(&self, p: PlayerId) -> Vec<(ObjectId, String)> {
        self.mana_actions(p, false)
    }
    fn mana_output_count(&self, p: PlayerId, id: ObjectId, name: &str) -> usize {
        self.output_picks(p, id, name).len()
    }
    // What the indices of `output_picks` make.
    fn mana_output_labels(&self, p: PlayerId, id: ObjectId, name: &str) -> Vec<String> {
        let ability = self.activation(id, name);
        let taps = ability
            .as_ref()
            .is_none_or(|a| a.cost.contains(&CostAST::TapSource));
        let made = ability
            .as_ref()
            .and_then(|a| self.tap_alternatives(p, id, a))
            .unwrap_or_else(|| self.production(id, name).into_iter().collect());
        let law = self.output_law(id, taps);
        (made.into_iter().flat_map(|units| law.options(units)))
            .map(|units| units.into_iter().map(land_output::letter).collect())
            .collect()
    }
    fn activate_mana_ability_with_output(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        name: &str,
        output: usize,
    ) -> Result<ManaActivation, PayError> {
        self.activate_mana_with_choices(&mut ChoiceContext::auto_default(), p, id, name, output)
            .map_err(|_| PayError::Unpayable)?
    }
    fn mana_sources(&self, p: PlayerId) -> Vec<ManaSource> {
        self.listed_sources(p, None)
    }
    fn mana_ability_uses_up_source(&self, _: PlayerId, id: ObjectId, name: &str) -> bool {
        // CR 118.3. A moved source cannot pay a subsequent cost.
        self.activation(id, name)
            .is_some_and(|a| Self::moves_own_source(&a.cost))
    }
    fn activate_mana_ability(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        name: &str,
    ) -> Result<ManaActivation, PayError> {
        self.activate_mana_with_choices(&mut ChoiceContext::auto_default(), p, id, name, 0)
            .map_err(|_| PayError::Unpayable)?
    }

    fn activate_mana_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        name: &str,
        output: usize,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        if output >= self.mana_output_count(p, id, name) {
            return Ok(Err(PayError::Unpayable));
        }
        self.activate_mana_atomically(ctx, p, id, name, Some(output))
    }
    // CR 601.2b, 702.48b, 702.119c. The permanent announced for emerge or offering.
    fn sacrifices_announced(&self, item: &CostAST) -> bool {
        let CostAST::Sacrifice { selector, .. } = item else {
            return false;
        };
        let picks = self.play.announced_sacrifices.values().flatten();
        picks.into_iter().any(|pick| pick.selects_with(selector))
    }
    fn cost_is_late(&self, _: PlayerId, item: &CostAST) -> bool {
        cost_node_is_late(item)
    }
    fn begin_items(&mut self, p: PlayerId, id: ObjectId, items: &[&CostAST]) {
        let source = self.cost_source(id);
        self.play.items_ahead = Some(ItemsAhead::new(self, p, id, source, items));
    }
    fn items_ahead(&self) -> Option<&ItemsAhead> {
        self.play.items_ahead.as_ref()
    }
    fn set_items_ahead(&mut self, ahead: Option<ItemsAhead>) {
        self.play.items_ahead = ahead;
    }
    fn pool_pays_items(&self, p: PlayerId, id: ObjectId, items: &[&CostAST]) -> bool {
        let source = self.cost_source(id);
        casting::payable(self, p, id, source, items, &mut Budget::new())
    }
    fn pay_cost_item(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        let source = self.cost_source(id);
        // CR 701.67a. Waterbend pays mana, so it needs the spell or ability itself: what the mana
        // is spent on decides whether restricted mana may be used (CR 106.6).
        let payer = if matches!(item, CostAST::Waterbend { .. }) {
            id
        } else {
            source
        };
        pay_cost_node(self, p, payer, item)
    }
    fn pay_cost_item_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        self.watching_library(|w| w.pay_item_steps(ctx, p, id, item))
    }
    fn pay_life(&mut self, p: PlayerId, amount: u64) -> Result<(), PayError> {
        let n = i64::try_from(amount).map_err(|_| PayError::Unpayable)?;
        if n == 0 {
            return Ok(());
        }
        if self.life_prohibited(p, -n)
            || self.cost_banned(p, "PAY_LIFE", None)
            || !self.game.player(p).is_some_and(|s| s.life() >= n)
        {
            return Err(PayError::Unpayable);
        }
        if (self.paid_from_library(p, n)).map_err(|_| PayError::Unpayable)? {
            return Ok(());
        }
        // CR 119.4. Paid life is lost life, whatever it pays for.
        let paying = std::mem::replace(&mut self.play.hooks.paying_life, true);
        let lost = self.execute_one(GameEvent::LifeChange {
            player: p,
            delta: -n,
        });
        self.play.hooks.paying_life = paying;
        lost.map_err(|_| PayError::Unpayable)?;
        if let Some((life, _, _)) = &mut self.play.hooks.activation_paid {
            *life = life.saturating_add(n);
        }
        Ok(())
    }

    fn payment_methods(
        &self,
        p: PlayerId,
        id: ObjectId,
        _: &LockedCost,
    ) -> Vec<PaymentMethodOffer> {
        self.methods_for(p, id)
            .into_iter()
            .map(|(_, o)| o)
            .collect()
    }
    fn apply_payment_method(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<ManaComponent, PayError> {
        let (action, after) = self.method_payment(p, id, offer, objects, remaining)?;
        self.begin_linked_delve(id, offer.label == Method::Delve.label());
        let materials = self.craft_materials(id, &action, objects);
        self.apply(p, id, &action, objects)?;
        self.note_craft_payment(id, materials);
        self.record_convokers(id, offer, objects);
        Ok(after)
    }
    fn apply_payment_method_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<Result<ManaComponent, PayError>, Interrupt> {
        let (action, after) = match self.method_payment(p, id, offer, objects, remaining) {
            Ok(value) => value,
            Err(error) => return Ok(Err(error)),
        };
        self.begin_linked_delve(id, offer.label == Method::Delve.label());
        let materials = self.craft_materials(id, &action, objects);
        Ok(self
            .apply_with_replacements(p, id, &action, objects, Some(ctx))?
            .map(|_| {
                self.note_craft_payment(id, materials);
                self.record_convokers(id, offer, objects);
                after
            }))
    }
    fn mana_spent_otherwise(&mut self, spent: &[ManaUnit]) {
        if !self.play.paying_on_resolution || !self.resolves_cumulative_upkeep() {
            return;
        }
        if let Some((_, attrs)) = &mut self.play.hooks.paid_attributes {
            for unit in spent {
                let n = attrs.entry(super::event_details::upkeep_mana(unit.mana_type));
                let n = n.or_default();
                *n = n.saturating_add(1);
            }
        }
    }
    fn mana_spent_on_cast(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        units: &[ManaUnit],
    ) -> Result<(), Interrupt> {
        self.consume_spell_prices(p, id)?;
        self.apply_spell_benefits(p, id, units)
    }

    fn choose_at_cast(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        self.make_cast_choices(ctx, p, id)
    }

    fn notes_mana_makers(&self) -> bool {
        self.uses_text(&["\"source\":\"this\""])
    }

    fn record_cast(&mut self, p: PlayerId, id: ObjectId, h: SpellHistory) {
        self.note_foreign_cast(p, id);
        if let Some((old, card)) = self.play.command.on_stack.remove(&id) {
            self.play.command.announcing.remove(&old);
            let n = self.play.command.casts.entry(card).or_default();
            *n = n.saturating_add(1);
        }
        // Only fixed vocabulary crosses the boundary. History also contains
        // host-defined labels and payment method names.
        let cost_kinds = h
            .costs_paid
            .iter()
            .filter_map(|s| {
                Some(match s.as_str() {
                    // The history names the mana part also where there was none to spend.
                    "mana" if h.mana_spent.is_empty() => return None,
                    // As a mana ability names its {T}.
                    "tap_source" => "TAP".to_owned(),
                    "mana" | "life" | "pay_life" | "pay_energy" | "untap_source"
                    | "exert_source" | "tap_objects" | "untap_objects" | "discard"
                    | "sacrifice" | "exile_from_zone" | "reveal" | "remove_counters"
                    | "put_counters" | "return_to_hand" | "put_in_library" | "behold"
                    | "blight" | "mill" | "forage" | "collect_evidence" | "waterbend" => {
                        s.to_ascii_uppercase()
                    }
                    _ => return None,
                })
            })
            .collect();
        let source = self
            .play
            .stack
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.source)
            .unwrap_or(id);
        self.publish(Domain::CostPaid {
            player: p,
            source,
            cost_kinds,
            objects: vec![],
        });
        self.memories.get_mut_or_default(id).set_spell_history(h);
        if self.zones.object(id).is_some() {
            self.events
                .history_mut()
                .record_spell_cast(self.game.turn().turn_number(), p);
            if let Some(o) = self.object(id) {
                self.play.cast.push((p, o));
            }
            self.give_paid_keywords(p, id);
            self.give_paid_counters(p, id);
            self.record_cast_facts(p, id);
            self.record_late_cast(p, id);
        }
    }
    fn queue_cast_triggers(&mut self, p: PlayerId, id: ObjectId) {
        let (kind, object) = if self.zones.object(id).is_some() {
            (EventKind::Cast, id)
        } else {
            (
                EventKind::Activated,
                self.play.stack.last().and_then(|e| e.source).unwrap_or(id),
            )
        };
        let announcement = self.disclose(id);
        self.publish(if kind == EventKind::Cast {
            Domain::SpellCast {
                player: p,
                object,
                announcement,
            }
        } else {
            Domain::AbilityActivated {
                player: p,
                source: object,
                stack_object: Some(id),
                announcement,
            }
        });
        let event = TriggerEvent::new(vec![kind])
            .with_object(Some(object), Some(object))
            .with_player(p);
        let event = if kind == EventKind::Activated {
            let mut event = self
                .activation_fields(event, p, object, false)
                .with_field("stackAbility", crate::triggers::EventField::Object(id))
                .with_field(
                    "manaSpent",
                    crate::triggers::EventField::Value(fineprint_dsl::ability::FilterValue::Int(
                        InterpEnv::mana_spent_to_cast(self, id, None),
                    )),
                );
            for quality in fineprint_dsl::expr::MANA_SOURCES {
                if super::past_events::activation_quality(quality)
                    && InterpEnv::mana_spent_from(self, id, quality) > 0
                {
                    let paid = fineprint_dsl::ability::FilterValue::Bool(true);
                    event = event.with_field(
                        &format!("manaFrom.{quality}"),
                        crate::triggers::EventField::Value(paid),
                    );
                }
            }
            self.note_loyalty_ability(object, id);
            self.announcement_fields(&mut event, id);
            self.contributor_event(id, event)
        } else {
            event
        };
        if let Err(e) = self.detect_events(&[event]) {
            self.play.error = Some(e);
        } else if kind == EventKind::Cast
            && let Err(e) = self
                .end_next_cast_triggers(p, id)
                .and_then(|()| self.expenditure(p, id))
        {
            self.play.error = Some(e);
        }
    }
    fn purpose(&self, player: PlayerId, id: ObjectId) -> SpendPurpose {
        // CR 106.6, 118.12. What is paid during a resolution neither casts nor activates.
        if self.play.paying_on_resolution {
            let mut purpose = SpendPurpose::new(["other"]);
            if self.play.paying_x {
                purpose.tags.insert("cost:has-x".into());
            }
            if self.resolves_cumulative_upkeep() {
                purpose.tags.insert("cost:cumulative-upkeep".into());
            }
            self.spending_permissions(player, &mut purpose, None, None);
            return purpose;
        }
        // CR 106.6, 602.2b. The source of the ability being activated stands for that ability
        // in every zone.
        if let Some((source, ability, _)) = &self.play.activating
            && (*source == id
                || self.play.stack.iter().any(|entry| {
                    entry.id == id
                        && entry.source == Some(*source)
                        && matches!(entry.kind, crate::resolve::EntryKind::Activated)
                }))
        {
            // During actual payment the caller passes the stack object.
            // Its activated keyword still comes from the pinned source.
            return self.activation_purpose(player, *source, &ability.base.ability_id);
        }
        // A spell being paid for is never on the battlefield: a permanent stands for its ability.
        if let Some(record) = self
            .zones
            .object(id)
            .filter(|r| r.zone != ZoneId::Battlefield)
        {
            self.spell_purpose(
                player,
                id,
                self.face(id),
                record.face_down && record.zone != ZoneId::Exile,
            )
        } else {
            let source = self
                .play
                .stack
                .iter()
                .find(|e| e.id == id && matches!(e.kind, crate::resolve::EntryKind::Activated))
                .and_then(|e| e.source)
                .unwrap_or(id);
            let mut purpose = self.ability_purpose(source);
            self.spending_permissions(player, &mut purpose, Some(source), None);
            purpose
        }
    }
}

impl World {
    /// The object that pays the cost of `id`: the source of an ability on the stack, else the
    /// spell or permanent itself.
    pub(super) fn cost_source(&self, id: ObjectId) -> ObjectId {
        self.play
            .stack
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.source)
            .unwrap_or(id)
    }
    /// The permanents with a static ability that gives others a fixed amount of power and
    /// toughness, if only their leaving changes characteristics that are decided up to layer `top`
    /// (CR 613). `None` if paying a cost could change some in another way: a static ability can
    /// have a condition, count objects, look at the status, or function in another zone.
    fn permanents_that_change_others(&self, p: PlayerId, top: Layer) -> Option<Vec<ObjectId>> {
        use crate::layers::EffectOrigin;
        use crate::state::ObjectWorld;
        use fineprint_dsl::ability::{AbilityAST, Affected, PtValue, StaticEffect};
        // A resolved effect can end when a permanent leaves.
        if self.play.hooks.flow.conditions().next().is_some() {
            return None;
        }
        let fixed = |value: &Option<PtValue>| {
            matches!(
                value,
                Some(PtValue::Int(_) | PtValue::Expr(ValueExpressionAST::Literal(_)))
            )
        };
        let simple = |effect: &fineprint_dsl::ability::CharacteristicEffect| {
            let m = &effect.modification;
            let affected = match &effect.affected {
                Affected::Selector(ObjectSelectorAST::Ref(r)) => matches!(
                    r,
                    ReferenceAST::SelfRef
                        | ReferenceAST::Enchanted
                        | ReferenceAST::Equipped
                        | ReferenceAST::AttachedTo
                ),
                Affected::Selector(selector) => {
                    casting::reads(selector).is_some() && !casting::reads_status(selector)
                }
                Affected::SameAsLayer(_) => false,
            };
            // Other changes than of power and toughness don't have both.
            affected && m.params.is_empty() && fixed(&m.power) && fixed(&m.toughness)
        };
        let board = Board::of(self);
        // A cost looks at the characteristics of objects in these zones.
        let graveyards = self.zones.players().into_iter().map(ZoneId::Graveyard);
        let ids = graveyards
            .chain([ZoneId::Battlefield, ZoneId::Hand(p)])
            .flat_map(|zone| self.zones.contents(zone));
        let mut movers = Vec::new();
        for id in ids {
            let on_battlefield = self
                .zones
                .object(id)
                .is_some_and(|o| o.zone == ZoneId::Battlefield);
            for ability in &self.face(id)?.abilities {
                match ability {
                    AbilityAST::Static(a) => {
                        let mut changes = a.effects.iter().filter_map(|effect| match effect {
                            StaticEffect::Char(c) if c.layer <= top => Some(c),
                            _ => None,
                        });
                        if changes.clone().next().is_none() {
                            continue;
                        }
                        let here = a.base.functions_in.as_ref().is_none_or(|zones| {
                            zones.iter().all(|zone| *zone == Zone::Battlefield)
                        });
                        if !here || a.base.condition.is_some() || !changes.all(simple) {
                            return None;
                        }
                        if on_battlefield {
                            movers.push(id);
                        }
                    }
                    AbilityAST::Keyword(k) if k.base.condition.is_some() => return None,
                    _ => {}
                }
            }
            if top >= Layer::L7a
                && let Some(base) = board.base(id)
            {
                let c = &base.characteristics;
                let literal = |v: &ValueExpressionAST| matches!(v, ValueExpressionAST::Literal(_));
                if !c.power.iter().chain(&c.toughness).all(literal) {
                    return None;
                }
            }
        }
        // Granted abilities, and any that are not printed on their source.
        let known = |effect: &crate::layers::ContinuousEffect| match effect.origin {
            EffectOrigin::Static { granted_at } => {
                granted_at.is_none() && effect.source.is_some_and(|id| movers.contains(&id))
            }
            EffectOrigin::Resolved => true,
        };
        self.game
            .effects()
            .iter()
            .all(|(_, effect)| effect.layer > top || known(effect))
            .then_some(movers)
    }
    /// Whether an effect may keep an object that a cost moves, taps or untaps where or as it is
    /// (CR 118.11, 614.6).
    fn cost_effects_may_be_replaced(&self) -> bool {
        use crate::replacement::BusEventKind;
        use fineprint_dsl::ability::{EventKind, ReplacementOp};
        let kinds = [
            EventKind::ZoneChange,
            EventKind::Tapped,
            EventKind::Untapped,
        ];
        let instead =
            |op: &ReplacementOp| matches!(op, ReplacementOp::Skip | ReplacementOp::Instead { .. });
        kinds.into_iter().any(|kind| self.replaces(kind, instead))
            || self.replacements.ids().into_iter().any(|id| {
                self.replacements.get(id).is_some_and(|e| {
                    matches!(
                        e.matcher.kind,
                        Some(BusEventKind::ZoneChange | BusEventKind::Tap | BusEventKind::Untap)
                    )
                })
            })
    }
    /// The X of the instruction whose cost is offered or paid now (CR 118.12).
    pub(super) fn payment_x(&self) -> Option<i64> {
        self.play.hooks.current.as_ref().and_then(|ctx| ctx.x)
    }
    /// The context for a part of a cost, or `None` for an X that has no value: only an {X} is
    /// announced for a spell or an ability (CR 107.3a), so its other costs can't use one.
    fn cost_context(
        &self,
        p: PlayerId,
        source: ObjectId,
        part: &impl serde::Serialize,
    ) -> Option<EvalContext> {
        let mut ctx = self.linked_context(p, source);
        if self.play.paying_on_resolution {
            ctx.x = self.payment_x();
        }
        let declaring = &self.play.combat.declaring;
        if !declaring.is_empty() {
            let named = declaring.iter().map(|id| Referent::Object(*id)).collect();
            ctx.bindings.insert(DECLARED.into(), named);
        }
        // CR 601.2b. A cost of casting may name the spell that it is a cost of.
        if !ctx.bindings.contains_key(CAST_SPELL)
            && self
                .zones
                .object(source)
                .is_some_and(|o| o.zone != ZoneId::Battlefield)
            && serde_json::to_string(part).is_ok_and(|text| text.contains(CAST_SPELL))
        {
            ctx.bindings
                .insert(CAST_SPELL.into(), vec![Referent::Object(source)]);
        }
        (ctx.x.is_some() || !super::undefined_x::uses_x(part)).then_some(ctx)
    }
}

impl CostHost for World {
    fn has_kept_choice(&self, source: ObjectId, store: &str) -> bool {
        (self.memories.get(source)).is_some_and(|m| m.choice(store).is_some())
    }
    fn reveal_kept_choice(
        &mut self,
        source: ObjectId,
        store: &str,
    ) -> Result<ManaActivation, PayError> {
        if !self.has_kept_choice(source, store) {
            return Err(PayError::Unpayable);
        }
        self.memories
            .get_mut_or_default(source)
            .reveal_choice(store);
        Ok(ManaActivation::default())
    }
    fn exert_source(&mut self, p: PlayerId, source: ObjectId) -> Result<ManaActivation, PayError> {
        if self
            .permanents
            .get(source)
            .is_none_or(|permanent| permanent.status().phased_out)
        {
            return Err(PayError::Unpayable);
        }
        self.exert_permanent(source, p, None)
            .map_err(|_| PayError::Unpayable)?;
        Ok(ManaActivation::default())
    }
    fn own_symbols(&self) -> Option<&OwnSymbols> {
        self.play.own_symbols.as_ref()
    }
    fn set_own_symbols(&mut self, symbols: Option<OwnSymbols>) {
        self.play.own_symbols = symbols;
    }
    fn pick_rule(
        &self,
        p: PlayerId,
        payer: ObjectId,
        source: ObjectId,
        item: &CostAST,
        earlier: &dyn Fn() -> usize,
    ) -> PickRule {
        self.cost_rule(p, payer, source, item, earlier)
    }
    fn movers(&self, p: PlayerId, top: Layer) -> Option<Vec<ObjectId>> {
        self.permanents_that_change_others(p, top)
    }
    fn payments_are_replaced(&self) -> bool {
        self.cost_effects_may_be_replaced()
    }
    fn is_tapped(&self, id: ObjectId) -> bool {
        self.permanents.get(id).is_some_and(|p| p.status().tapped)
    }
    fn counters_on(&self, id: ObjectId, kind: &str) -> i64 {
        self.object(id)
            .and_then(|o| o.counters.get(kind).copied())
            .unwrap_or_default()
    }
    fn with_status_changed(&self, p: PlayerId) -> Option<Self> {
        let mut changed = self.clone();
        for id in self.permanents.ids() {
            if self.live_controller(id) == Some(p) {
                changed
                    .permanents
                    .set_tapped(id, !self.is_tapped(id))
                    .ok()?;
            }
        }
        Some(changed)
    }
    fn defers_actions(&self) -> bool {
        self.play.cost_actions.is_some()
    }
    fn act_at_once(&mut self) {
        self.play.cost_actions = None;
    }
    fn remove_selected_counters(
        &mut self,
        p: PlayerId,
        source: ObjectId,
        from: &ObjectSelectorAST,
        kind: Option<&str>,
        amount: u64,
        among: bool,
    ) -> Result<ManaActivation, PayError> {
        let cost = CostAST::RemoveSelectedCounters {
            from: from.clone(),
            kind: kind.map(str::to_owned),
            amount: ValueExpressionAST::Literal(
                i64::try_from(amount).map_err(|_| PayError::Unpayable)?,
            ),
            among,
        };
        self.pay_selected_counters(&mut ChoiceContext::auto_default(), p, source, &cost)
            .map_err(|_| PayError::Unpayable)?
    }
    fn players_can_gain_life(&self, p: PlayerId, source: ObjectId, item: &CostAST) -> bool {
        self.life_gainers(p, source, item).is_some()
    }
    fn players_gain_life(
        &mut self,
        p: PlayerId,
        source: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        self.pay_cost_item_with_choices(&mut ChoiceContext::auto_default(), p, source, item)
            .map_err(|_| PayError::Unpayable)?
    }
    fn mill_cost(
        &mut self,
        p: PlayerId,
        source: ObjectId,
        n: u64,
    ) -> Result<ManaActivation, PayError> {
        let amount =
            ValueExpressionAST::Literal(i64::try_from(n).map_err(|_| PayError::Unpayable)?);
        self.pay_cost_item_with_choices(
            &mut ChoiceContext::auto_default(),
            p,
            source,
            &CostAST::Mill { amount },
        )
        .map_err(|_| PayError::Unpayable)?
    }
    fn blight_cost(
        &mut self,
        p: PlayerId,
        source: ObjectId,
        n: u64,
    ) -> Result<ManaActivation, PayError> {
        let amount =
            ValueExpressionAST::Literal(i64::try_from(n).map_err(|_| PayError::Unpayable)?);
        self.pay_cost_item_with_choices(
            &mut ChoiceContext::auto_default(),
            p,
            source,
            &CostAST::Blight { amount },
        )
        .map_err(|_| PayError::Unpayable)?
    }
    fn amount(&self, p: PlayerId, source: ObjectId, e: &ValueExpressionAST) -> Option<i64> {
        eval_value(self, &self.cost_context(p, source, e)?, e).ok()
    }
    fn eligible(
        &self,
        p: PlayerId,
        source: ObjectId,
        action: &CostAction,
        selector: Option<&ObjectSelectorAST>,
    ) -> Vec<ObjectId> {
        let ids = match selector {
            // CR 701.59a, 701.61a. Evidence and forage are not
            // self-exile costs. They use the payer's own graveyard.
            None if matches!(
                action,
                CostAction::Exile {
                    zone: Zone::Graveyard
                }
            ) =>
            {
                self.zones.contents(ZoneId::Graveyard(p))
            }
            None => vec![source],
            Some(s) => self
                .cost_context(p, source, s)
                .and_then(|ctx| select_objects(self, &ctx, s).ok())
                .map(|r| r.items)
                .unwrap_or_default(),
        };
        ids.into_iter()
            .filter(|id| {
                let uses_up = matches!(
                    action,
                    CostAction::Tap
                        | CostAction::Untap
                        | CostAction::Sacrifice
                        | CostAction::ReturnToHand
                        | CostAction::PutInLibrary {
                            zone: Zone::Battlefield,
                            ..
                        }
                        | CostAction::Behold { exile: true }
                        | CostAction::Exile {
                            zone: Zone::Battlefield
                        }
                );
                if uses_up && self.play.hooks.reserved.contains(id) {
                    return false;
                }
                // CR 116.2. A special action needs its card or permanent where it is.
                if self.play.hooks.special_object == Some(*id) && moves_objects(action) {
                    return false;
                }
                let Some(obj) = self.object(*id) else {
                    return false;
                };
                // CR 101.2, 118.3. A cost that can't be paid.
                let ban = match action {
                    CostAction::Sacrifice => Some("SACRIFICE"),
                    CostAction::Untap => Some("UNTAP"),
                    _ => None,
                };
                if ban.is_some_and(|a| self.banned_for(&self.play.rules, a, *id))
                    || *action == CostAction::Sacrifice
                        && self.cost_banned(p, "SACRIFICE", Some(*id))
                {
                    return false;
                }
                match action {
                    CostAction::Tap | CostAction::Untap => {
                        // CR 118.3, 303.4e,m. A cost naming the enchanted
                        // object does not require control of that object.
                        let attached = matches!(action, CostAction::Tap)
                            && matches!(
                                selector,
                                Some(ObjectSelectorAST::Ref(ReferenceAST::Enchanted))
                            )
                            && InterpEnv::attached_to(self, source) == Some(Referent::Object(*id));
                        let grantor = matches!(action, CostAction::Tap)
                            && matches!(
                                selector,
                                Some(ObjectSelectorAST::Ref(ReferenceAST::GrantSource { .. }))
                            )
                            && InterpEnv::attached_to(self, *id) == Some(Referent::Object(source));
                        // CR 605.3a. The {T} of a permanent that the rules let `p` tap for mana.
                        let borrowed = matches!(action, CostAction::Tap)
                            && selector.is_none()
                            && self.may_tap_anothers(p, *id);
                        (attached || grantor || borrowed || self.live_controller(*id) == Some(p))
                            && obj.zone == Zone::Battlefield
                            && obj.tapped == matches!(action, CostAction::Untap)
                    }
                    // CR 118.3, 701.3d. A named attachment may be controlled
                    // by another player. A grant only applies to its actual host.
                    CostAction::Detach => {
                        let host = self.permanents.attached_to(*id);
                        obj.zone == Zone::Battlefield
                            && host.is_some()
                            && (*id == source
                                || host == Some(crate::permanent::AttachTarget::Permanent(source)))
                    }
                    CostAction::Behold { .. } => {
                        let listed = match selector {
                            Some(ObjectSelectorAST::Filter(f)) => f.zones.as_deref(),
                            _ => None,
                        };
                        // Of the cards in exile only those that everyone can see.
                        (obj.owner == p && obj.zone == Zone::Hand)
                            || (obj.zone == Zone::Exile
                                && obj.owner == p
                                && listed.is_some_and(|zones| zones.contains(&Zone::Exile))
                                && self.zones.object(*id).is_some_and(|o| !o.face_down))
                            || (obj.zone == Zone::Battlefield
                                && self.live_controller(*id) == Some(p))
                    }
                    CostAction::Discard { .. } | CostAction::Reveal => {
                        obj.owner == p && obj.zone == Zone::Hand
                    }
                    CostAction::ExileToGraveyard => obj.zone == Zone::Exile,
                    CostAction::PutInLibrary { zone, .. } => {
                        obj.zone == *zone
                            && match zone {
                                Zone::Battlefield => self.live_controller(*id) == Some(p),
                                // CR 118.3. A cost can name cards in the graveyards of all players.
                                Zone::Graveyard => {
                                    obj.owner == p || selector.is_some_and(of_every_graveyard)
                                }
                                Zone::Hand => obj.owner == p,
                                _ => false,
                            }
                    }
                    CostAction::Exile { zone } => {
                        // CR 702.167a. A cost can choose among several zones.
                        let listed = match selector {
                            Some(ObjectSelectorAST::Filter(f)) => f.zones.as_deref(),
                            _ => None,
                        };
                        (obj.zone == *zone || listed.is_some_and(|zs| zs.contains(&obj.zone)))
                            && if matches!(obj.zone, Zone::Battlefield | Zone::Stack) {
                                // CR 112.2. A spell belongs to the player who controls it.
                                self.live_controller(*id)
                                    .or_else(|| self.zones.object(*id)?.rules_controller())
                                    == Some(p)
                            } else {
                                // CR 118.3. A cost can name cards in the graveyards of all players.
                                obj.owner == p
                                    || obj.zone == Zone::Graveyard
                                        && selector.is_some_and(of_every_graveyard)
                            }
                    }
                    CostAction::PutCounters { kind, amount } => {
                        obj.zone == Zone::Battlefield
                            && self.live_controller(*id) == Some(p)
                            && (*amount == 0
                                || self.counter_placement_allowed(CounterTarget::Object(*id), kind))
                    }
                    CostAction::RemoveCounters { kind, amount } => {
                        obj.counters
                            .get(kind)
                            .is_some_and(|n| u64::try_from(*n).is_ok_and(|n| n >= *amount))
                            && !self.counters_locked(*id, kind)
                    }
                    _ => obj.zone == Zone::Battlefield && self.live_controller(*id) == Some(p),
                }
            })
            .collect()
    }
    fn mana_value(&self, id: ObjectId) -> u64 {
        self.object(id)
            .and_then(|o| u64::try_from(o.mana_value).ok())
            .unwrap_or_default()
    }
    fn waterbend_tappers(&self, p: PlayerId, creatures: bool) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|id| {
                self.object(*id).is_some_and(|o| {
                    o.controller == Some(p)
                        && !o.tapped
                        && o.characteristics
                            .card_types
                            .iter()
                            .any(|s| s == "Creature" || !creatures && s == "Artifact")
                })
            })
            .collect()
    }
    fn foods(&self, p: PlayerId) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|id| {
                self.object(*id).is_some_and(|o| {
                    o.controller == Some(p)
                        && !self.play.hooks.reserved.contains(id)
                        && o.characteristics.subtypes.contains("Food")
                })
            })
            .collect()
    }
    fn choose_random(
        &mut self,
        _: PlayerId,
        _: ObjectId,
        eligible: &[ObjectId],
        count: u64,
    ) -> Vec<ObjectId> {
        let mut v = eligible.to_vec();
        self.game.prng_mut().shuffle(&mut v);
        v.truncate(usize::try_from(count).unwrap_or(usize::MAX));
        v
    }
    fn resource(&self, p: PlayerId, source: ObjectId, res: CostResource) -> i64 {
        match res {
            CostResource::Life => self.game.player(p).map_or(0, |p| p.life()),
            CostResource::Energy => self.game.player(p).map_or(0, |p| p.counter("energy")),
            CostResource::Loyalty => self.events.markers().counter(source, "loyalty"),
        }
    }
    fn can_lose_life(&self, p: PlayerId) -> bool {
        !self.life_prohibited(p, -1) && !self.cost_banned(p, "PAY_LIFE", None)
    }
    fn apply(
        &mut self,
        p: PlayerId,
        source: ObjectId,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Result<ManaActivation, PayError> {
        if let Some(actions) = &mut self.play.cost_actions {
            actions.push((action.clone(), objects.to_vec()));
            return Ok(ManaActivation::default());
        }
        self.apply_with_replacements(p, source, action, objects, None)
            .map_err(|_| PayError::Unpayable)?
    }
    fn adjust_resource(
        &mut self,
        p: PlayerId,
        source: ObjectId,
        res: CostResource,
        delta: i64,
    ) -> Result<(), PayError> {
        let (target, kind): (_, String) = match res {
            CostResource::Life => {
                if (self.paid_from_library(p, -delta)).map_err(|_| PayError::Unpayable)? {
                    return Ok(());
                }
                // CR 119.4. As in `pay_life`.
                let paying = std::mem::replace(&mut self.play.hooks.paying_life, delta < 0);
                let done = self.execute_one(GameEvent::LifeChange { player: p, delta });
                self.play.hooks.paying_life = paying;
                return done.map_err(|_| PayError::Unpayable);
            }
            CostResource::Energy => (CounterTarget::Player(p), "energy".into()),
            CostResource::Loyalty => (CounterTarget::Object(source), "loyalty".into()),
        };
        if delta > 0 && !self.counter_placement_allowed(target, &kind) {
            return Err(PayError::Unpayable);
        }
        if res == CostResource::Loyalty
            && delta < 0
            && let Some((_, _, removed)) = &mut self.play.hooks.activation_paid
        {
            *removed = removed.saturating_sub(delta);
        }
        self.execute_one(if delta < 0 {
            GameEvent::RemoveCounters {
                target,
                kind,
                amount: delta.saturating_neg(),
            }
        } else {
            GameEvent::AddCounters {
                target,
                kind,
                amount: delta,
            }
        })
        .map_err(|_| PayError::Unpayable)
    }
    fn adjust_resource_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        source: ObjectId,
        res: CostResource,
        delta: i64,
    ) -> Result<Result<(), PayError>, Interrupt> {
        if res != CostResource::Loyalty || delta <= 0 {
            return Ok(self.adjust_resource(p, source, res, delta));
        }
        if !self.counter_placement_allowed(CounterTarget::Object(source), "loyalty") {
            return Ok(Err(PayError::Unpayable));
        }
        // CR 606.4, 118.11. Counters put as a cost go through replacements like any others.
        let cost = std::mem::replace(&mut self.play.hooks.counter_cost, true);
        let result = self.place_counters_as(ctx, p, source, "loyalty".into(), delta);
        self.play.hooks.counter_cost = cost;
        result?;
        Ok(Ok(()))
    }
}

impl World {
    // CR 601.2b, 602.2. A fixed payment may have one hybrid choice.
    // Keep each choice intact until the payer commits to an available half.
    pub(super) fn fixed_input(
        mana: &fineprint_dsl::mana::ManaCostDSL,
    ) -> Option<Vec<ManaComponent>> {
        let mut hybrid = false;
        for symbol in mana.symbols() {
            match symbol {
                ManaSymbol::Hybrid(..)
                | ManaSymbol::GenericHybrid(..)
                | ManaSymbol::ColorlessHybrid(..)
                    if !hybrid =>
                {
                    hybrid = true
                }
                ManaSymbol::Generic(_)
                | ManaSymbol::Colored(_)
                | ManaSymbol::Colorless
                | ManaSymbol::Snow => {}
                _ => return None,
            }
        }
        let make = |choices: &[SymbolChoice]| {
            let cost = CostBasis::from_mana_cost(Some(mana), None, choices, vec![]).ok()?;
            match cost.mana {
                ManaPart::Payable(input) => Some(input),
                ManaPart::Unpayable => None,
            }
        };
        Some(if hybrid {
            vec![
                make(&[SymbolChoice::First])?,
                make(&[SymbolChoice::Second])?,
            ]
        } else {
            vec![make(&[])?]
        })
    }

    fn mana_input_plans(
        &self,
        p: PlayerId,
        source: ObjectId,
        name: &str,
        mana: Option<&fineprint_dsl::mana::ManaCostDSL>,
    ) -> Vec<crate::mana::PaymentPlan> {
        // CR 602.2b, 605.3. Immediate mana abilities bypass the stack.
        // Reuse the same generic price changes and reduction order for
        // both the available-action check and actual pool spending.
        let req = CastRequest {
            caster: p,
            object: source,
            kind: CastKind::Ability {
                ability_id: name.to_owned(),
            },
        };
        let mut stages = self.applicable_stages(&req, source);
        for entries in [&mut stages.increases, &mut stages.reductions] {
            entries.retain(|r| {
                let params = &r.modification.params;
                params.get("activationOnly").is_some_and(|v| v == true)
                    && !target_dependent(r)
                    && !params.get("nonmanaOnly").is_some_and(|v| v == true)
            });
        }
        stages.total_effects.clear();
        let order = Self::reduction_steps(&stages);
        let inputs = match mana {
            None => vec![ManaComponent::default()],
            Some(mana) => Self::fixed_input(mana).unwrap_or_default(),
        };
        inputs
            .into_iter()
            .filter_map(|input| {
                let basis = CostBasis {
                    mana: ManaPart::Payable(input),
                    life_payment: 0,
                    other: vec![],
                };
                let total = determine_total_cost(&basis, &[], &stages, &order).ok()?;
                let ManaPart::Payable(mana) = total.mana() else {
                    return None;
                };
                crate::mana::plan_payment(
                    self.mana_pool(p),
                    mana,
                    &self.activation_purpose(p, source, name),
                )
            })
            .collect()
    }

    fn extra_mana_input(&self, costs: &[CostAST], ability: Option<&ActivatedAbilityAST>) -> bool {
        !costs.iter().any(|c| matches!(c, CostAST::PayMana { .. }))
            && (ability.is_some_and(|a| {
                a.activation_price.as_ref().is_some_and(|price| {
                    price.op == fineprint_dsl::ability::PriceOperation::Increase
                })
            }) || self
                .play
                .rules
                .entries(RuleKind::CostIncrease)
                .iter()
                .any(|entry| {
                    let params = &entry.modification.params;
                    params.get("activationOnly").is_some_and(|v| v == true)
                        && !params.get("nonmanaOnly").is_some_and(|v| v == true)
                }))
    }

    // A filter may consume already floating mana, never its own future output.
    pub(super) fn mana_input_available(
        &self,
        p: PlayerId,
        source: ObjectId,
        name: &str,
        ability: Option<&ActivatedAbilityAST>,
    ) -> bool {
        let costs = ability.map_or(&[CostAST::TapSource][..], |a| a.cost.as_slice());
        // CR 107.3a. Zero can be chosen for the X of a mana ability.
        let mut all = ability
            .filter(|a| Self::announces_paid_x(a))
            .and_then(|_| super::play::with_paid_x(costs, 0));
        let more = self.mana_ability_surcharge(p, source, name);
        if !more.is_empty() {
            all.get_or_insert_with(|| costs.to_vec()).extend(more);
        }
        let costs = all.as_deref().unwrap_or(costs);
        if self.extra_mana_input(costs, ability)
            && self.mana_input_plans(p, source, name, None).is_empty()
        {
            return false;
        }
        if Self::mana_cost_needs_search(costs) {
            let mana_paid = |item: &CostAST| match item {
                CostAST::PayMana { mana } => !self
                    .mana_input_plans(p, source, name, Some(mana))
                    .is_empty(),
                _ => true,
            };
            return costs.iter().all(mana_paid)
                && self.mana_cost_is_payable(p, source, name, costs);
        }
        costs.iter().all(|item| match item {
            CostAST::Sacrifice {
                selector: selector @ ObjectSelectorAST::Filter(_),
                count: ValueExpressionAST::Literal(count),
            } => usize::try_from(*count).is_ok_and(|needed| {
                cost_candidates(self, p, source, &CostAction::Sacrifice, selector).len() >= needed
            }),
            CostAST::Discard {
                selector,
                count: ValueExpressionAST::Literal(count),
                ..
            } => usize::try_from(*count).is_ok_and(|needed| {
                cost_candidates(
                    self,
                    p,
                    source,
                    &CostAction::Discard { random: false },
                    selector,
                )
                .len()
                    >= needed
            }),
            CostAST::PayMana { mana } => !self
                .mana_input_plans(p, source, name, Some(mana))
                .is_empty(),
            CostAST::TapObjects {
                selector,
                count: ValueExpressionAST::Literal(count),
            } => {
                let taps = costs.contains(&CostAST::TapSource);
                let n = cost_candidates(self, p, source, &CostAction::Tap, selector)
                    .into_iter()
                    .filter(|o| !taps || *o != source)
                    .count();
                usize::try_from(*count).is_ok_and(|k| n >= k)
            }
            CostAST::RemoveSelectedCounters {
                amount: ValueExpressionAST::Literal(count),
                ..
            } => u64::try_from(*count).is_ok_and(|n| self.counter_capacity(p, source, item) >= n),
            CostAST::RemoveCounters {
                from,
                kind,
                amount: ValueExpressionAST::Literal(count),
            } => u64::try_from(*count).is_ok_and(|amount| {
                !cost_candidates(
                    self,
                    p,
                    source,
                    &CostAction::RemoveCounters {
                        kind: kind.clone(),
                        amount,
                    },
                    from,
                )
                .is_empty()
            }),
            CostAST::PayEnergy {
                amount: ValueExpressionAST::Literal(count),
            } => self.resource(p, source, CostResource::Energy) >= *count,
            CostAST::ExileToGraveyard { selector } => {
                !cost_candidates(self, p, source, &CostAction::ExileToGraveyard, selector)
                    .is_empty()
            }
            CostAST::PutInLibrary {
                zone,
                selector,
                bottom,
            } => !cost_candidates(
                self,
                p,
                source,
                &CostAction::PutInLibrary {
                    zone: *zone,
                    bottom: *bottom,
                },
                selector,
            )
            .is_empty(),
            CostAST::ExileFromZone {
                selector,
                zone,
                count: Some(ValueExpressionAST::Literal(n)),
                ..
            } => usize::try_from(*n).is_ok_and(|required| {
                cost_candidates(
                    self,
                    p,
                    source,
                    &CostAction::Exile { zone: *zone },
                    selector,
                )
                .len()
                    >= required
            }),
            item if casting::payer_counters(item).is_some() => true,
            CostAST::PutCounters {
                on,
                kind,
                amount: ValueExpressionAST::Literal(count),
            } => u64::try_from(*count).is_ok_and(|amount| {
                !cost_candidates(
                    self,
                    p,
                    source,
                    &CostAction::PutCounters {
                        kind: kind.clone(),
                        amount,
                    },
                    on,
                )
                .is_empty()
            }),
            CostAST::RollDie { .. } => true,
            CostAST::Forage => {
                self.zones.contents(ZoneId::Graveyard(p)).len() >= 3 || !self.foods(p).is_empty()
            }
            CostAST::CollectEvidence {
                n: ValueExpressionAST::Literal(n),
            } => u64::try_from(*n).is_ok_and(|required| {
                let candidates = self.eligible(
                    p,
                    source,
                    &CostAction::Exile {
                        zone: Zone::Graveyard,
                    },
                    None,
                );
                candidates
                    .into_iter()
                    .map(|id| CostHost::mana_value(self, id))
                    .fold(0u64, u64::saturating_add)
                    >= required
            }),
            CostAST::UntapSource => self
                .permanents
                .get(source)
                .is_some_and(|perm| perm.status().tapped),
            CostAST::PayLife {
                amount: ValueExpressionAST::Literal(n),
            } => {
                *n > 0
                    && !self.life_prohibited(p, -*n)
                    && !self.cost_banned_for(p, "PAY_LIFE", None, true)
                    && self.game.player(p).is_some_and(|s| s.life() >= *n)
            }
            _ => true,
        })
    }

    /// Whether this mana ability taps or uses up its source while that is chosen to be tapped
    /// for the waterbend, harmonize or teamwork cost being paid (CR 601.2g, 701.67a, 701.26a).
    /// Intrinsic abilities tap.
    fn uses_up_reserved(&self, id: ObjectId, name: &str) -> bool {
        use fineprint_dsl::expr::ReferenceAST;
        let own = |s: &ObjectSelectorAST| *s == ObjectSelectorAST::Ref(ReferenceAST::SelfRef);
        (self.play.hooks.reserved.contains(&id) || self.play.hooks.tapped_for_cost.contains(&id))
            && self.activation(id, name).is_none_or(|a| {
                a.cost.iter().any(|c| match c {
                    CostAST::TapSource | CostAST::UntapSource => true,
                    CostAST::TapObjects { selector, .. }
                    | CostAST::UntapObjects { selector, .. }
                    | CostAST::Sacrifice { selector, .. }
                    | CostAST::ReturnToHand { selector }
                    | CostAST::PutInLibrary {
                        zone: Zone::Battlefield,
                        selector,
                        ..
                    }
                    | CostAST::ReturnManyToHand { selector, .. }
                    | CostAST::ExileFromZone {
                        zone: Zone::Battlefield,
                        selector,
                        ..
                    } => own(selector),
                    _ => false,
                })
            })
    }
    /// CR 118.3, 119.7. The players of a `PLAYERS_GAIN_LIFE` cost and what each gains, or `None`
    /// if the cost can't be paid: all of them have to be able to gain life, or, if the payer
    /// chooses one, only those who can are listed.
    fn life_gainers(
        &self,
        p: PlayerId,
        source: ObjectId,
        item: &CostAST,
    ) -> Option<(Vec<PlayerId>, i64)> {
        let CostAST::PlayersGainLife {
            players,
            amount,
            choose,
        } = item
        else {
            return None;
        };
        let n = self.amount(p, source, amount).filter(|n| *n >= 0)?;
        let context = self.cost_context(p, source, item)?;
        let mut players = crate::interp::resolve_players(self, &context, players)
            .ok()?
            .items;
        let able = |player: &PlayerId| n == 0 || !self.life_prohibited(*player, n);
        if *choose == Some(true) {
            players.retain(able);
        } else if !players.iter().all(able) {
            return None;
        }
        (!players.is_empty()).then_some((players, n))
    }
    fn pay_life_gain(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        source: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        use crate::choice::*;
        let Some((mut players, delta)) = self.life_gainers(p, source, item) else {
            return Ok(Err(PayError::Unpayable));
        };
        if matches!(
            item,
            CostAST::PlayersGainLife {
                choose: Some(true),
                ..
            }
        ) && let [first, _, ..] = players[..]
        {
            let request = PendingChoiceRequest {
                request_id: ctx.next_request_id(),
                chooser: p,
                choice_type: ChoiceType::ChoosePlayer,
                reason: ChoiceReason {
                    cr: "CR 601.2h".into(),
                    source: Some(source),
                },
                min: 1,
                max: 1,
                hidden: false,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::SubmitPlayer { player: first },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 1,
                    max: 1,
                    rule: ValidatorRule::Payload,
                }),
                payload: ChoicePayload::ChoosePlayer { players },
            };
            let answer = ctx.ask(request.clone())?;
            request.validate(&answer).map_err(failure)?;
            let ChoiceResponse::SubmitPlayer { player } = answer else {
                return Err(failure("expected a player who gains life".into()));
            };
            players = vec![player];
        }
        if delta > 0 {
            let events = players
                .into_iter()
                .map(|player| GameEvent::LifeChange { player, delta })
                .collect();
            crate::effects::EffectHost::emit(self, ctx, EventBatch::from_events(events))?;
        }
        Ok(Ok(ManaActivation::default()))
    }
    /// Pays one cost item and reports nothing about libraries: [`World::watching_library`] does.
    fn pay_item_steps(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        use crate::choice::*;
        let source = self.cost_source(id);
        if let CostAST::TapObjects {
            selector,
            count: ValueExpressionAST::X,
        } = item
            && self.paid_power(id).is_some()
        {
            return self.pay_contributors(ctx, p, id, source, item, selector);
        }
        // CR 601.2h, 607.2d. What was chosen in secret becomes public. The choice stays.
        if let Some(key) = crate::casting::shown_choice(item) {
            let kept = self.memories.get(source).is_some()
                && self.memories.get_mut_or_default(source).reveal_choice(key);
            return Ok(if kept {
                Ok(ManaActivation::default())
            } else {
                Err(PayError::Unpayable)
            });
        }
        // CR 702.49b. The source was already revealed on announcement.
        let ninja = self.play.sneak.contains_key(&id) && source != id;
        if ninja
            && matches!(
                item,
                CostAST::Reveal {
                    selector: ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::SelfRef)
                }
            )
        {
            return Ok(Ok(ManaActivation::default()));
        }
        if let Some((kind, amount)) = casting::payer_counters(item) {
            let Some(amount) = self
                .amount(p, source, amount)
                .and_then(|n| u64::try_from(n).ok())
            else {
                return Ok(Err(PayError::Unpayable));
            };
            if amount == 0 {
                return Ok(Ok(ManaActivation::default()));
            }
            let action = CostAction::PutCounters {
                kind: kind.to_owned(),
                amount,
            };
            return self.apply_with_replacements(p, source, &action, &[], Some(ctx));
        }
        if matches!(item, CostAST::RemoveSelectedCounters { .. }) {
            return self.pay_selected_counters(ctx, p, source, item);
        }
        if matches!(item, CostAST::PlayersGainLife { .. }) {
            return self.pay_life_gain(ctx, p, source, item);
        }
        // CR 701.61a. Choose a method only if both can be paid. The
        // selected method still uses the normal set choice, own-symbol
        // ordering, replacement and rollback paths.
        if matches!(item, CostAST::Forage) {
            use fineprint_dsl::expr::{PlayerSelectorAST, SelectorFilter, WordRef};
            let in_zone = |zone, predicate| {
                ObjectSelectorAST::Filter(SelectorFilter {
                    zones: Some(vec![zone]),
                    count: None,
                    ordering: None,
                    predicate: Some(Box::new(predicate)),
                })
            };
            let exile = CostAST::ExileFromZone {
                zone: Zone::Graveyard,
                selector: in_zone(
                    Zone::Graveyard,
                    PredicateAST::OwnedBy {
                        player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                    },
                ),
                count: Some(ValueExpressionAST::Literal(3)),
                min_total_mv: None,
            };
            let sacrifice = CostAST::Sacrifice {
                selector: in_zone(
                    Zone::Battlefield,
                    PredicateAST::HasSubtype {
                        value: WordRef::Name("Food".into()),
                    },
                ),
                count: ValueExpressionAST::Literal(1),
            };
            // CR 601.2h. Only the ways that leave the rest of the cost payable.
            let grave = self.zones.contents(ZoneId::Graveyard(p)).len() >= 3
                && self.forage_way_is_payable(p, source, item, &exile);
            let food = !self.foods(p).is_empty()
                && self.forage_way_is_payable(p, source, item, &sacrifice);
            let with_food = match (grave, food) {
                (false, false) => return Ok(Err(PayError::Unpayable)),
                (true, true) => {
                    Self::payment_modes(
                        ctx,
                        p,
                        id,
                        "CR 701.61a",
                        vec![
                            "Exile three cards from your graveyard".into(),
                            "Sacrifice a Food".into(),
                        ],
                        1,
                    )? == [1]
                }
                (_, available) => available,
            };
            let payment = if with_food { sacrifice } else { exile };
            self.take_way(item, &payment);
            let paid = self.pay_cost_item_with_choices(ctx, p, id, &payment)?;
            if paid.is_ok() {
                crate::effects::EffectHost::note_deeds(
                    self,
                    fineprint_dsl::ability::EventKind::Foraged,
                    &[(p, None)],
                )?;
            }
            return Ok(paid);
        }
        // CR 701.59a–b. The payer can choose any set meeting the
        // threshold, including cards beyond the minimum. Gather it all
        // before moving any card, as for the keyword action.
        if let CostAST::CollectEvidence { n } = item {
            let Some(required) = self.amount(p, source, n).filter(|v| *v >= 0) else {
                return Ok(Err(PayError::Unpayable));
            };
            if required == 0 {
                return Ok(Ok(ManaActivation::default()));
            }
            let action = CostAction::Exile {
                zone: Zone::Graveyard,
            };
            let objects = self.choose_cost_evidence(ctx, p, source, item, required)?;
            if objects.is_empty() {
                return Ok(Err(PayError::Unpayable));
            }
            let paid = self.perform_steps(ctx, p, id, source, item, vec![(action, objects)])?;
            if paid.is_ok() {
                crate::effects::EffectHost::note_deeds(
                    self,
                    fineprint_dsl::ability::EventKind::EvidenceCollected,
                    &[(p, None)],
                )?;
            }
            return Ok(paid);
        }
        // CR 706.3, 601.2h. The result is known before anyone can respond to the ability.
        if let CostAST::RollDie { sides } = item {
            let rolling = self.linked_context(p, source);
            let result = crate::effects::roll_one(self, ctx, &rolling, p, *sides)?;
            self.note_paid_number(id, ROLLED, result);
            return Ok(Ok(ManaActivation::default()));
        }
        // CR 701.17b. The complete mill must be payable before
        // revealing even the first card. No player chooses the cards.
        if let CostAST::Mill { amount } = item {
            let Some(n) = self
                .amount(p, source, amount)
                .and_then(|v| usize::try_from(v).ok())
            else {
                return Ok(Err(PayError::Unpayable));
            };
            if n == 0 {
                return Ok(Ok(ManaActivation::default()));
            }
            let library = self.zones.contents(ZoneId::Library(p));
            let Some(top) = library.get(..n) else {
                return Ok(Err(PayError::Unpayable));
            };
            let events = top
                .iter()
                .map(|&object| GameEvent::ZoneChange {
                    object,
                    request: MoveRequest::new(ZoneKind::Graveyard),
                    cause: ZoneChangeCause::Mill,
                })
                .collect();
            // CR 608.2h. The mana value and the mana symbols of a single milled card.
            let view = match top {
                [only] => self.object(*only),
                _ => None,
            };
            crate::effects::EffectHost::emit(self, ctx, EventBatch::from_events(events))?;
            if let Some(view) = view {
                let value = [("manaValue", view.mana_value)];
                for (stat, n) in value.into_iter().chain(symbols_of(&view)) {
                    self.note_paid_number(id, &format!("cost.object.milled.{stat}"), n);
                }
            }
            return Ok(Ok(ManaActivation {
                library_touching: true,
            }));
        }
        if matches!(item, CostAST::Grouped { .. } | CostAST::TapPower { .. }) {
            return self.pay_group(ctx, p, id, item);
        }
        let blight_selector;
        let one = ValueExpressionAST::Literal(1);
        let (action, selector, count) = match item {
            CostAST::TapObjects { selector, count } => (CostAction::Tap, selector, count),
            CostAST::UntapObjects { selector, count } => (CostAction::Untap, selector, count),
            CostAST::Sacrifice { selector, count } => (CostAction::Sacrifice, selector, count),
            CostAST::Discard {
                selector,
                count,
                random,
            } if *random != Some(true) => (CostAction::Discard { random: false }, selector, count),
            CostAST::ExileFromZone {
                zone,
                selector,
                count: Some(count),
                min_total_mv: None,
            } => (CostAction::Exile { zone: *zone }, selector, count),
            CostAST::Blight { amount } => {
                let Some(amount) = self
                    .amount(p, source, amount)
                    .and_then(|v| u64::try_from(v).ok())
                else {
                    return Ok(Err(PayError::Unpayable));
                };
                if amount == 0 {
                    return Ok(Ok(ManaActivation::default()));
                }
                // CR 701.68b. Use the counter placement eligibility
                // check, including control and prohibitions.
                blight_selector = serde_json::from_value(
                    serde_json::json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}),
                )
                .map_err(|e| failure(e.to_string()))?;
                (
                    CostAction::PutCounters {
                        kind: "-1/-1".into(),
                        amount,
                    },
                    &blight_selector,
                    &one,
                )
            }
            CostAST::PutCounters { on, kind, amount }
            | CostAST::RemoveCounters {
                from: on,
                kind,
                amount,
            } => {
                let Some(amount) = self
                    .amount(p, source, amount)
                    .and_then(|n| u64::try_from(n).ok())
                else {
                    return Ok(Err(PayError::Unpayable));
                };
                if amount == 0 {
                    if matches!(item, CostAST::RemoveCounters { .. }) {
                        self.note_paid_number(id, COUNTERS_REMOVED, 0);
                    }
                    return Ok(Ok(ManaActivation::default()));
                }
                let action = if matches!(item, CostAST::PutCounters { .. }) {
                    CostAction::PutCounters {
                        kind: kind.clone(),
                        amount,
                    }
                } else {
                    CostAction::RemoveCounters {
                        kind: kind.clone(),
                        amount,
                    }
                };
                if matches!(item, CostAST::RemoveCounters { .. }) {
                    self.note_paid_number(
                        id,
                        COUNTERS_REMOVED,
                        i64::try_from(amount).unwrap_or(i64::MAX),
                    );
                }
                (action, on, &one)
            }
            CostAST::PutInLibrary {
                zone,
                selector,
                bottom,
            } => (
                CostAction::PutInLibrary {
                    zone: *zone,
                    bottom: *bottom,
                },
                selector,
                &one,
            ),
            CostAST::ExileToGraveyard { selector } => {
                (CostAction::ExileToGraveyard, selector, &one)
            }
            CostAST::ReturnToHand { selector } => (CostAction::ReturnToHand, selector, &one),
            CostAST::ReturnManyToHand { selector, count } => {
                (CostAction::ReturnToHand, selector, count)
            }
            CostAST::Behold { selector, exile } => {
                (CostAction::Behold { exile: *exile }, selector, &one)
            }
            CostAST::BeholdMany { selector, count } => {
                (CostAction::Behold { exile: false }, selector, count)
            }
            CostAST::Detach {
                object: object @ ObjectSelectorAST::Filter(_),
            } => (CostAction::Detach, object, &one),
            CostAST::Reveal { selector } => (CostAction::Reveal, selector, &one),
            CostAST::RevealMany { selector, count } => (CostAction::Reveal, selector, count),
            CostAST::Composite { costs } => {
                return pay_composite_with_choices(self, ctx, p, id, source, costs);
            }
            _ => return self.pay_item_with_replacements(ctx, p, id, source, item),
        };
        let Some(n) = self
            .amount(p, source, count)
            .and_then(|n| usize::try_from(n).ok())
        else {
            return Ok(Err(PayError::Unpayable));
        };
        if n == 0 {
            if matches!(item, CostAST::Sacrifice { .. }) {
                for key in SACRIFICE_TOTALS {
                    self.note_paid_number(id, key, 0);
                }
            }
            return Ok(Ok(ManaActivation::default()));
        }
        // In the order of the default answer.
        let mut candidates = cost_candidates(self, p, source, &action, selector);
        let mut announced = None;
        let sneak = matches!(action, CostAction::ReturnToHand) && self.play.sneak.contains_key(&id);
        if sneak && ninja {
            candidates = self.unblocked_returns(p)
        } else if sneak {
            candidates.retain(|&attacker| self.sneak_target(attacker).is_some());
        }
        if matches!(action, CostAction::Sacrifice)
            && let Some(picks) = self.play.announced_sacrifices.get(&id)
            && let Some(index) = picks.iter().position(|pick| &pick.selector == selector)
        {
            let object = picks[index].object;
            candidates.retain(|&id| id == object);
            announced = Some(index);
        }
        let Some(default) = candidates.get(..n).map(<[_]>::to_vec) else {
            return Ok(Err(PayError::Unpayable));
        };
        // CR 601.2h. Only what leaves the rest of the cost payable.
        let Some(casting::Usable {
            listed: candidates,
            first: default,
        }) = usable(self, p, item, candidates, default)
        else {
            return Ok(Err(PayError::Unpayable));
        };
        if let Some(index) = announced
            && let Some(picks) = self.play.announced_sacrifices.get_mut(&id)
        {
            let pick = picks.remove(index);
            self.play.hooks.emerging = pick.emerge.then_some(pick.object);
        }
        let objects = if n == candidates.len() {
            candidates
        } else {
            let request = PendingChoiceRequest {
                request_id: ctx.next_request_id(),
                chooser: p,
                choice_type: ChoiceType::SelectObjectsFromZone,
                reason: ChoiceReason {
                    cr: "CR 601.2h".into(),
                    source: Some(id),
                },
                min: n as u64,
                max: n as u64,
                hidden: true,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::SubmitObjectSelection { objects: default },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: n as u64,
                    max: n as u64,
                    rule: ValidatorRule::Payload,
                }),
                payload: ChoicePayload::SelectObjectsFromZone { candidates },
            };
            let answer = ctx.ask(request.clone())?;
            request.validate(&answer).map_err(failure)?;
            let ChoiceResponse::SubmitObjectSelection { objects } = answer else {
                return Err(failure("expected cost objects".into()));
            };
            objects
        };
        if sneak {
            self.play.sneak.insert(id, self.sneak_target(objects[0]));
        }
        let tapped = match (&action, objects.as_slice()) {
            (CostAction::Tap, [object]) => Some(object.get()),
            _ => None,
        };
        // CR 601.2h. If the source is picked and moves, its own {T} and {Q} are paid first.
        let mut steps = match &mut self.play.own_symbols {
            Some(own) => own.pay_early(&action, &objects),
            None => vec![],
        };
        let blighted = matches!(item, CostAST::Blight { .. }).then(|| objects[0]);
        steps.push((action, objects));
        let paid = self.perform_steps(ctx, p, id, source, item, steps)?;
        // CR 701.68c–d. The keyword action finishes even if
        // replacements changed what happened to the counters.
        if paid.is_ok()
            && let Some(creature) = blighted
        {
            crate::effects::StateHost::note_keyword_action(
                self,
                crate::effects::KeywordAction::Blighted {
                    player: p,
                    creature: Some(creature),
                },
            )?;
        }
        if paid.is_ok()
            && let Some(object) = tapped
        {
            self.memories.get_mut_or_default(id).set_choice(
                "cost.tapped",
                crate::memory::ChoiceValue::Number(object as i64),
            );
        }
        Ok(paid)
    }

    /// Pays a cost item that asks its payer nothing, with replacements applied to what it does to
    /// objects (CR 118.11). Such an item performs at most one action of its own, as its last step,
    /// so the action can wait until the item has checked and paid the rest. If the action moves
    /// the source, the source's unpaid {T} and {Q} come immediately before it.
    fn pay_item_with_replacements(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        source: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        // Evaluate the amount against the same pre-payment view.
        // The id check excludes mana abilities activated while paying.
        let explicit_life = if let CostAST::PayLife { amount } = item
            && self.play.hooks.activation_paid.is_some()
            && self.play.stack.last().is_some_and(|entry| entry.id == id)
        {
            self.amount(p, source, amount)
        } else {
            None
        };
        let outer = self.play.cost_actions.replace(vec![]);
        let paid = self.pay_cost_item(p, id, item);
        let actions = std::mem::replace(&mut self.play.cost_actions, outer);
        let mut done = match paid {
            Ok(done) => done,
            Err(error) => return Ok(Err(error)),
        };
        match self.perform_steps(ctx, p, id, source, item, actions.unwrap_or_default())? {
            Ok(paid) => done.library_touching |= paid.library_touching,
            Err(error) => return Ok(Err(error)),
        }
        if let Some(n) = explicit_life
            && let Some((life, _, _)) = &mut self.play.hooks.activation_paid
        {
            *life = life.saturating_add(n);
        }
        // CR 701.67c. Paying a waterbend cost waterbends, however it is paid.
        if let CostAST::Waterbend {
            creatures_only: false,
            ..
        } = item
        {
            use crate::effects::{KeywordAction, StateHost};
            self.note_keyword_action(KeywordAction::Waterbended { player: p })?;
        }
        Ok(Ok(done))
    }
    /// Performs the actions of one cost item with replacements (CR 118.11). Several are the
    /// source's own {T} and {Q}, paid early, and then what moves it. A replacement of one can move
    /// or change what the next acts on; the cost can't be paid then (CR 118.3).
    fn perform_steps(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        source: ObjectId,
        item: &CostAST,
        steps: Vec<(CostAction, Vec<ObjectId>)>,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let selector = match item {
            CostAST::Sacrifice { selector, .. }
            | CostAST::ReturnToHand { selector }
            | CostAST::PutInLibrary { selector, .. }
            | CostAST::PutManyInLibrary { selector, .. }
            | CostAST::ExileToGraveyard { selector }
            | CostAST::Behold { selector, .. }
            | CostAST::ReturnManyToHand { selector, .. }
            | CostAST::ExileFromZone { selector, .. } => Some(selector),
            _ => None,
        };
        let mut done = ManaActivation::default();
        for (i, (action, objects)) in steps.into_iter().enumerate() {
            if i > 0 && !still_payable(self, p, source, &action, selector, &objects) {
                return Ok(Err(PayError::Unpayable));
            }
            // CR 608.2h, 118.11, 707.10. Snapshot the characteristics
            // before payment. The resolving stack object (including a copy)
            // carries the values, independently of any other activation.
            let local_payment = (self.play.paying_on_resolution || self.play.activating.is_some())
                && self
                    .play
                    .hooks
                    .paid_attributes
                    .as_ref()
                    .is_some_and(|(owner, _)| *owner == id);
            let paid_object = match (&action, objects.as_slice()) {
                (CostAction::Sacrifice, [obj]) => Some(("sacrificed", *obj)),
                (CostAction::Discard { .. }, [obj]) => Some(("discarded", *obj)),
                (CostAction::Tap, [obj])
                    if matches!(item, CostAST::TapObjects { .. })
                        && self.uses_fact_prefix("cost.object.tapped.") =>
                {
                    Some(("tapped", *obj))
                }
                (CostAction::Behold { exile: false }, [obj])
                    if self.uses_fact_prefix("cost.object.beheld.") =>
                {
                    Some(("beheld", *obj))
                }
                (CostAction::Exile { .. } | CostAction::Behold { exile: true }, [obj]) => {
                    Some(("exiled", *obj))
                }
                (CostAction::ReturnToHand, [obj])
                    if self.uses_fact_prefix("cost.object.returned.") =>
                {
                    Some(("returned", *obj))
                }
                (CostAction::Reveal, [obj])
                    if ["power", "toughness", "manaValue"].iter().any(|stat| {
                        self.uses_turn_fact(&format!("cost.object.revealed.{stat}"))
                    }) =>
                {
                    Some(("revealed", *obj))
                }
                _ => None,
            }
            .and_then(|(verb, obj)| {
                if !local_payment {
                    self.play.stack.iter().find(|e| e.id == id)?;
                }
                let mut view = self.object(obj)?;
                // CR 700.9, 608.2h. Whether it is modified depends on what is attached now.
                if self.uses_turn_fact(&format!("cost.object.{verb}.designation.modified")) {
                    let modified = PredicateAST::HasDesignation {
                        kind: "MODIFIED".into(),
                    };
                    if eval_predicate_object(self, &EvalContext::new(p), &modified, &view)
                        == Ok(true)
                    {
                        view.designations.insert("Modified".into());
                    }
                }
                Some((verb, view, self.zones.object(obj)?.card))
            });
            // CR 608.2h. What is attached now, before the sacrifice ends that.
            let (var, attachment_key) = COST_GROUPS[2];
            let attached: Vec<ObjectId> = if matches!(action, CostAction::Sacrifice)
                && self.uses_text(&[&format!("\"{var}\"")])
            {
                let all = objects.iter().flat_map(|&id| {
                    self.permanents
                        .attachments_of(crate::permanent::AttachTarget::Permanent(id))
                });
                all.collect()
            } else {
                vec![]
            };
            let totals = match action {
                CostAction::Sacrifice => self.sacrifice_totals(source, &objects),
                // CR 608.2h. Every card is seen as it is discarded into a public zone.
                CostAction::Discard { .. } if self.uses_turn_fact(DISCARDED_VALUE) => {
                    let values = objects.iter().filter_map(|&id| self.object(id));
                    let sum = values
                        .map(|view| view.mana_value)
                        .fold(0i64, i64::saturating_add);
                    vec![(DISCARDED_VALUE, sum)]
                }
                _ => vec![],
            };
            let before_payment = self.events.log().len();
            self.begin_linked_cost(id, item);
            let materials = self.craft_materials(id, &action, &objects);
            let paid =
                self.apply_with_replacements(p, source, &action, &objects, Some(&mut *ctx))?;
            self.play.hooks.emerging = None;
            self.note_craft_payment(id, materials);
            // CR 118.11. A replaced cost can be paid without sacrificing
            // anything. Check the committed events for the chosen objects.
            let actually_sacrificed = paid.is_ok()
                && matches!(action, CostAction::Sacrifice)
                && self
                    .events
                    .log()
                    .batches_since(before_payment as u64)
                    .iter()
                    .flat_map(|batch| &batch.events)
                    .any(|entry| {
                        matches!(
                            entry.instance.event(),
                            GameEvent::ZoneChange {
                                object,
                                cause: ZoneChangeCause::Sacrifice,
                                ..
                            } if objects.contains(object)
                        ) && matches!(entry.outcome, crate::events::Outcome::ZoneChange(_))
                    });
            if actually_sacrificed
                && self.play.stack.last().is_some_and(|entry| entry.id == id)
                && let Some((_, sacrificed, _)) = &mut self.play.hooks.activation_paid
            {
                *sacrificed = true;
            }
            if paid.is_ok()
                && let Some((verb, view, card)) = paid_object
            {
                // The type of a discarded card is known only where every player can see the card.
                let seen = match verb {
                    "sacrificed" => actually_sacrificed,
                    "tapped" | "beheld" | "returned" => true,
                    "discarded" | "exiled" => self
                        .zones
                        .object_of_card(card)
                        .and_then(|now| self.zones.object(now))
                        .is_some_and(|now| {
                            matches!(now.zone.kind(), ZoneKind::Graveyard | ZoneKind::Exile)
                                && !now.face_down
                        }),
                    _ => false,
                };
                if seen {
                    // CR 608.2h. Capture the quality just before the
                    // payment. Later changes to that card cannot affect it.
                    for name in qualities_of(&view) {
                        let key = format!("cost.object.{verb}.{name}");
                        if !self.uses_turn_fact(&key) {
                            continue;
                        }
                        if local_payment {
                            if let Some((_, attrs)) = &mut self.play.hooks.paid_attributes {
                                attrs.insert(key, 1);
                            }
                        } else {
                            self.memories
                                .get_mut_or_default(id)
                                .set_choice(&key, crate::memory::ChoiceValue::Number(1));
                        }
                    }
                }
                for (stat, n) in [
                    ("power", view.power.unwrap_or_default()),
                    ("toughness", view.toughness.unwrap_or_default()),
                    ("manaValue", view.mana_value),
                    (
                        "colorCount",
                        i64::from(view.characteristics.colors.bits().count_ones()),
                    ),
                ]
                .into_iter()
                .chain(symbols_of(&view))
                {
                    let key = format!("cost.object.{verb}.{stat}");
                    if (stat == "colorCount" || stat.starts_with(SYMBOLS_OF))
                        && !self.uses_turn_fact(&key)
                    {
                        continue;
                    }
                    if local_payment {
                        if let Some((_, attrs)) = &mut self.play.hooks.paid_attributes {
                            attrs.insert(key, n);
                        }
                    } else {
                        self.memories
                            .get_mut_or_default(id)
                            .set_choice(&key, crate::memory::ChoiceValue::Number(n));
                    }
                }
            }
            if paid.is_ok()
                && matches!(action, CostAction::Tap)
                && matches!(
                    item.ungrouped(),
                    CostAST::TapObjects { .. } | CostAST::TapPower { .. }
                )
            {
                self.note_tapped_for(source, &objects)
                    .map_err(Interrupt::Error)?;
            }
            // CR 608.2h. The permanent as it last was.
            if paid.is_ok()
                && let Some((var, key)) = match (&action, item) {
                    (CostAction::Sacrifice, _) => Some((SACRIFICED_BEFORE, SACRIFICED_PERMANENT)),
                    (
                        CostAction::Exile { .. },
                        CostAST::ExileFromZone {
                            zone: Zone::Battlefield,
                            ..
                        },
                    ) => Some((EXILED_BEFORE, EXILED_PERMANENT)),
                    _ => None,
                }
                && let [object] = objects.as_slice()
                && self.uses_text(&[&format!("\"{var}\"")])
            {
                let n = i64::try_from(object.get()).unwrap_or_default();
                if local_payment {
                    if let Some((_, attrs)) = &mut self.play.hooks.paid_attributes {
                        attrs.insert(key.into(), n);
                    }
                } else {
                    self.memories
                        .get_mut_or_default(id)
                        .set_choice(key, crate::memory::ChoiceValue::Number(n));
                }
            }
            if paid.is_ok() {
                for (key, n) in totals {
                    self.add_paid_number(id, key, n);
                }
                for (i, object) in attached.into_iter().enumerate() {
                    let n = i64::try_from(object.get()).unwrap_or_default();
                    let key = format!("{attachment_key}{i}");
                    if local_payment {
                        if let Some((_, attrs)) = &mut self.play.hooks.paid_attributes {
                            attrs.insert(key, n);
                        }
                    } else {
                        self.memories
                            .get_mut_or_default(id)
                            .set_choice(&key, crate::memory::ChoiceValue::Number(n));
                    }
                }
            }
            if paid.is_ok()
                && let Some((var, prefix)) = match (&action, item.ungrouped()) {
                    (CostAction::Tap, CostAST::TapObjects { .. } | CostAST::TapPower { .. }) => {
                        Some(COST_GROUPS[0])
                    }
                    (CostAction::Exile { .. }, CostAST::ExileFromZone { .. }) => {
                        Some(COST_GROUPS[1])
                    }
                    (CostAction::Sacrifice, _) => Some(COST_GROUPS[2]),
                    _ => None,
                }
                && (self.uses_text(&[&format!("\"{var}\"")])
                    || prefix == COST_GROUPS[0].1
                        && COST_TAPPED_EACH
                            .iter()
                            .any(|one| self.uses_text(&[&format!("\"{one}\"")])))
            {
                // CR 601.2h. A cost can have several items that sacrifice something.
                let sacrifice = prefix == COST_GROUPS[2].1;
                let first = if sacrifice {
                    self.paid_group_size(id, prefix, local_payment)
                } else {
                    0
                };
                for (i, &object) in (first..).zip(&objects) {
                    let n = if matches!(action, CostAction::Tap) {
                        i64::try_from(object.get()).unwrap_or_default()
                    } else {
                        let why = sacrifice.then_some(ZoneChangeCause::Sacrifice);
                        self.card_after_payment(object, before_payment as u64, why)
                    };
                    let key = format!("{prefix}{i}");
                    if local_payment {
                        if let Some((_, attrs)) = &mut self.play.hooks.paid_attributes {
                            attrs.insert(key, n);
                        }
                    } else {
                        self.memories
                            .get_mut_or_default(id)
                            .set_choice(&key, crate::memory::ChoiceValue::Number(n));
                    }
                }
            }
            if paid.is_ok()
                && let Some((var, card_key)) = match (&action, item) {
                    (CostAction::Sacrifice, _) => Some((COST_SACRIFICED, SACRIFICED_CARD)),
                    (CostAction::Exile { .. }, CostAST::ExileFromZone { .. })
                    | (CostAction::ExileToGraveyard, _) => Some((COST_EXILED, EXILED_CARD)),
                    (CostAction::Tap, CostAST::TapObjects { .. }) => {
                        Some((COST_TAPPED, TAPPED_PERMANENT))
                    }
                    (CostAction::Behold { exile: false }, CostAST::Behold { .. }) => {
                        Some((COST_BEHELD, BEHELD_OBJECT))
                    }
                    _ => None,
                }
                && let [object] = objects.as_slice()
                && self.uses_text(&[&format!("\"{var}\"")])
            {
                let n = if matches!(card_key, TAPPED_PERMANENT | BEHELD_OBJECT) {
                    i64::try_from(object.get()).unwrap_or_default()
                } else {
                    self.card_after_payment(
                        *object,
                        before_payment as u64,
                        (card_key == SACRIFICED_CARD).then_some(ZoneChangeCause::Sacrifice),
                    )
                };
                if local_payment {
                    if let Some((_, attrs)) = &mut self.play.hooks.paid_attributes {
                        attrs.insert(card_key.into(), n);
                    }
                } else {
                    self.memories
                        .get_mut_or_default(id)
                        .set_choice(card_key, crate::memory::ChoiceValue::Number(n));
                }
            }
            match paid {
                Ok(paid) => done.library_touching |= paid.library_touching,
                Err(error) => return Ok(Err(error)),
            }
        }
        Ok(Ok(done))
    }
    /// CR 608.2h. What `objects`, which are about to be sacrificed, add to the totals that a card
    /// reads. The source of the cost is not among "the creatures sacrificed this way".
    fn sacrifice_totals(&self, source: ObjectId, objects: &[ObjectId]) -> Vec<(&'static str, i64)> {
        SACRIFICE_TOTALS
            .into_iter()
            .filter(|key| self.uses_turn_fact(key))
            .map(|key| {
                if key == TOTAL_TYPES {
                    let views = objects.iter().filter_map(|&id| self.object(id));
                    let types: std::collections::BTreeSet<String> = views
                        .flat_map(|view| {
                            let types = &view.characteristics.card_types;
                            types.iter().cloned().collect::<Vec<_>>()
                        })
                        .collect();
                    return (key, i64::try_from(types.len()).unwrap_or(i64::MAX));
                }
                let others = objects.iter().filter(|&&id| id != source);
                let sum = others
                    .filter_map(|&id| self.object(id))
                    .map(|view| match key {
                        TOTAL_POWER => view.power.unwrap_or_default(),
                        TOTAL_TOUGHNESS => view.toughness.unwrap_or_default(),
                        TOTAL_VALUE => view.mana_value,
                        _ => 1,
                    })
                    .fold(0i64, i64::saturating_add);
                (key, sum)
            })
            .collect()
    }
    /// How many objects the payment for `id` has stored under `prefix` so far.
    fn paid_group_size(&self, id: ObjectId, prefix: &str, local: bool) -> usize {
        let stored = |key: &str| {
            if local {
                let paid = self.play.hooks.paid_attributes.as_ref();
                paid.is_some_and(|(_, attrs)| attrs.contains_key(key))
            } else {
                let memory = self.memories.get(id);
                memory.is_some_and(|m| m.choice(key).is_some())
            }
        };
        (0..)
            .take_while(|i| stored(&format!("{prefix}{i}")))
            .count()
    }
    /// Adds `n` to the number `key` that the payment for `id` fixes.
    fn add_paid_number(&mut self, id: ObjectId, key: &str, n: i64) {
        let hooks = &self.play.hooks;
        let old = match hooks.paid_attributes.as_ref().filter(|(o, _)| *o == id) {
            Some((_, attrs)) => attrs.get(key).copied(),
            None => match self.memories.get(id).and_then(|m| m.choice(key)) {
                Some(crate::memory::ChoiceValue::Number(n)) => Some(*n),
                _ => None,
            },
        };
        self.note_paid_number(id, key, old.unwrap_or_default().saturating_add(n));
    }
    /// CR 608.2h. Keeps the number `n` that the payment for `id` fixed, if a card reads `key`.
    fn note_paid_number(&mut self, id: ObjectId, key: &str, n: i64) {
        if !self.uses_turn_fact(key) {
            return;
        }
        let local = self.play.paying_on_resolution || self.play.activating.is_some();
        if local
            && let Some((owner, attrs)) = &mut self.play.hooks.paid_attributes
            && *owner == id
        {
            attrs.insert(key.to_owned(), n);
        } else if self.play.stack.iter().any(|e| e.id == id) {
            self.memories
                .get_mut_or_default(id)
                .set_choice(key, crate::memory::ChoiceValue::Number(n));
        }
    }
    /// CR 400.7. The object that `object` became as it was moved (for `cause`, if given) in a batch
    /// of the log since `since`, in a zone that every player sees. 0 if there is none.
    fn card_after_payment(
        &self,
        object: ObjectId,
        since: u64,
        cause: Option<ZoneChangeCause>,
    ) -> i64 {
        self.events
            .log()
            .batches_since(since)
            .iter()
            .flat_map(|batch| &batch.events)
            .find_map(|entry| match (entry.instance.event(), &entry.outcome) {
                (
                    GameEvent::ZoneChange {
                        object: moved,
                        cause: why,
                        ..
                    },
                    crate::events::Outcome::ZoneChange(m),
                ) if *moved == object && cause.is_none_or(|c| *why == c) => Some(m),
                _ => None,
            })
            .filter(|m| {
                matches!(
                    m.to.kind(),
                    ZoneKind::Graveyard | ZoneKind::Exile | ZoneKind::Command
                )
            })
            .and_then(|m| i64::try_from(m.new.get()).ok())
            .unwrap_or_default()
    }
    // CR 106.6, 609.4. Only the set of permitted assignments
    // changes. Mana units retain their actual color and restrictions.
    // The `source` is the one of an activated ability whose cost is paid.
    pub(super) fn spending_permissions(
        &self,
        player: PlayerId,
        purpose: &mut SpendPurpose,
        source: Option<ObjectId>,
        ability: Option<&str>,
    ) {
        use fineprint_dsl::effect::SpendAs;
        for rule in self.play.rules.applying(RuleKind::ManaRule, player) {
            if rule.action() == Some(super::cost_laws::ONLY_COLORLESS) {
                let tag = super::cost_laws::only_colorless_tag(&rule.modification.params);
                purpose.tags.extend(tag);
                continue;
            }
            if rule.action() != Some("SPEND_AS")
                || rule
                    .modification
                    .params
                    .contains_key(super::cost_laws::ONE_SPELL)
                // Only about one spell, for which `spell_purpose` reads its keyword.
                || rule.modification.params.contains_key("objects")
                || !self.spends_for(rule, source)
                || !super::cost_laws::spends_on(rule, ability)
            {
                continue;
            }
            let args = &rule.modification.params;
            let matches =
                |tag: &serde_json::Value| tag.as_str().is_some_and(|s| purpose.tags.contains(s));
            if let Some(scope) = args.get("purposes") {
                let applies = if let Some(tags) = scope.as_array() {
                    !tags.is_empty()
                        && tags.iter().all(serde_json::Value::is_string)
                        && tags.iter().any(matches)
                } else {
                    matches(scope)
                };
                if !applies {
                    continue;
                }
            }
            if let Some(tag) = super::cost_laws::recolor_tag(args) {
                purpose.tags.insert(tag);
                continue;
            }
            let kind = match args.get("as").and_then(serde_json::Value::as_str) {
                Some("ANY_COLOR") => SpendAs::AnyColor,
                Some("ANY_TYPE") => SpendAs::AnyType,
                _ => continue,
            };
            Self::tag_spending(purpose, Some(kind));
        }
    }

    /// CR 601.2f. Whether "for each target" of the cost change `entry` counts `target`.
    fn counts_target(&self, entry: &RuleEntry, target: &ChoiceTarget) -> bool {
        let filtered =
            (entry.modification.params.get("perTarget")).is_some_and(serde_json::Value::is_object);
        !filtered
            || matches!(target, ChoiceTarget::Object(id)
                if self.combat_selects(entry, "perTarget", *id))
    }

    /// CR 702.24a. Whether the ability that is resolving is that of cumulative upkeep.
    pub(super) fn resolves_cumulative_upkeep(&self) -> bool {
        let Some(entry) = self
            .play
            .hooks
            .resolving
            .and_then(|id| self.play.stack.iter().find(|e| e.id == id))
        else {
            return false;
        };
        let (crate::resolve::EntryKind::Triggered(trigger), Some(source)) =
            (&entry.kind, entry.source)
        else {
            return false;
        };
        let Some(view) = self.object(source).or_else(|| self.lki(source)) else {
            return false;
        };
        view.characteristics.abilities.iter().any(|a| {
            matches!(a, AbilityAST::Keyword(k) if k.keyword == "CUMULATIVE_UPKEEP"
                && trigger.ability_id == format!("{}.k0", k.base.ability_id))
        })
    }

    fn activation_purpose(&self, player: PlayerId, source: ObjectId, name: &str) -> SpendPurpose {
        let mut purpose = self.ability_purpose(source);
        if let Some(keyword) = self.activation_keyword(source, name) {
            purpose
                .tags
                .insert(format!("ability:keyword:{}", keyword.to_ascii_lowercase()));
        }
        if self
            .activation(source, name)
            .is_some_and(|a| super::symbols::has_x(&a.cost))
        {
            purpose.tags.insert("cost:has-x".into());
        }
        // CR 717.2a. The abilities that give a Class its next level.
        let levels = |a: ActivatedAbilityAST| {
            a.effect.iter().any(|i| {
                matches!(i, fineprint_dsl::effect::Instruction::SetDesignation { kind, .. }
                    if kind.starts_with("class.level."))
            })
        };
        if self.activation(source, name).is_some_and(levels) {
            purpose.tags.insert("ability:class-level".into());
        }
        let colorless = |c: &CostAST| {
            matches!(c, CostAST::PayMana { mana }
                if mana.symbols().contains(&ManaSymbol::Colorless))
        };
        if self
            .activation(source, name)
            .is_some_and(|a| a.cost.iter().any(colorless))
        {
            purpose.tags.insert("cost:has-c".into());
        }
        self.spending_permissions(player, &mut purpose, Some(source), Some(name));
        if let Some(view) = self.object(source).or_else(|| self.lki(source)) {
            let abilities = &view.characteristics.abilities;
            purpose
                .tags
                .extend(self.source_laws(abilities, Some(name), source));
        }
        purpose
    }

    fn ability_purpose(&self, source: ObjectId) -> SpendPurpose {
        let mut purpose = SpendPurpose::new(["ability"]);
        if let Some(view) = self.object(source).or_else(|| self.lki(source)) {
            if view.characteristics.colors.bits() == 0 {
                purpose.tags.insert("ability:colorless".into());
                purpose
                    .tags
                    .extend(view.characteristics.subtypes.iter().map(|subtype| {
                        format!("ability:colorless:subtype:{}", subtype.to_ascii_lowercase())
                    }));
            }
            let creature = view.characteristics.card_types.contains("Creature");
            for subtype in &view.characteristics.subtypes {
                if creature {
                    purpose
                        .tags
                        .insert(format!("ability:creature:{}", subtype.to_ascii_lowercase()));
                }
                if matches!(
                    subtype.as_str(),
                    "Assassin" | "Mercenary" | "Pirate" | "Rogue" | "Warlock"
                ) {
                    purpose.tags.insert("ability:outlaw".into());
                }
            }
            purpose.tags.extend(
                view.characteristics
                    .card_types
                    .iter()
                    .map(|kind| format!("ability:{}", kind.to_ascii_lowercase())),
            );
            purpose.tags.extend(
                view.characteristics
                    .subtypes
                    .iter()
                    .map(|subtype| format!("ability:subtype:{}", subtype.to_ascii_lowercase())),
            );
        }
        purpose
    }

    fn tag_spending(purpose: &mut SpendPurpose, spending: Option<fineprint_dsl::effect::SpendAs>) {
        use fineprint_dsl::effect::SpendAs;
        let tag = match spending {
            Some(SpendAs::AnyColor) => "spend-as:any-color",
            Some(SpendAs::AnyType) => "spend-as:any-type",
            Some(SpendAs::ColorlessAsAnyColor) => "spend-as:mana:C>*",
            Some(SpendAs::SnowAsAnyColor) => "spend-as:mana:S>*",
            None => return,
        };
        purpose.tags.insert(tag.into());
    }

    /// CR 106.6, 601.2a. A payment preview sees the proposed source
    /// zone. On the stack only an actual recorded move identifies it.
    fn spell_purpose(
        &self,
        player: PlayerId,
        id: ObjectId,
        face: Option<&CardFaceDSL>,
        face_down: bool,
    ) -> SpendPurpose {
        let mut purpose = SpendPurpose::new(["spell"]);
        if self.play.paying_kicker == Some(id) {
            purpose.tags.insert("spell:kicked".into());
        }
        if let Some((object, spending)) = self.play.spending
            && object == id
        {
            Self::tag_spending(&mut purpose, spending);
        }
        if !face_down {
            purpose.tags.extend(self.free_symbols(player, id, face));
        }
        if !face_down && face.is_some_and(super::cost_laws::refuses_mana) {
            purpose.tags.insert(crate::mana::NO_MANA.into());
        }
        let origin = self.zones.object(id).and_then(|record| match record.zone {
            ZoneId::Stack => self.recorded_cast_origin(id),
            ZoneId::Battlefield => None,
            zone => Some(zone),
        });
        if self
            .zones
            .object(id)
            .is_some_and(|o| self.play.command.leaders.get(&o.card) == Some(&player))
        {
            purpose.tags.insert("spell:own-leader".into());
        }
        if origin == Some(ZoneId::Exile) {
            purpose.tags.insert("spell:exile".into());
        }
        purpose.tags.extend(self.own_card_tag(id));
        if self
            .zones
            .object(id)
            .is_some_and(|o| o.owner != player || !self.in_starting_deck(o.card))
        {
            purpose.tags.insert("spell:not-in-starting-deck".into());
        }
        // CR 702.146a. The front face has the ability, and it is a cast from the graveyard.
        if matches!(origin, Some(ZoneId::Graveyard(_)))
            && self
                .face_at(id, 0)
                .is_some_and(|front| keyword(front, "DISTURB"))
        {
            purpose.tags.insert("cost:disturb".into());
        }
        if let Some(zone) = origin {
            if zone != ZoneId::Hand(player) {
                purpose.tags.insert("spell:nonhand".into());
            }
            if self.zones.object(id).is_some_and(|o| o.owner != player) {
                purpose.tags.insert("spell:not-owned".into());
            }
            if zone == ZoneId::Graveyard(player) {
                purpose.tags.insert("spell:graveyard".into());
            }
        }
        let printed = face
            .filter(|_| !face_down)
            .and_then(|f| f.mana_cost.as_ref());
        // CR 202.3e. An X that has been announced counts on the stack.
        let x = self.play.proposals.get(&id).and_then(|p| p.costs.x);
        let value = printed.map_or(0, |mana| {
            mana.symbols()
                .iter()
                .map(|s| match s {
                    ManaSymbol::Variable(fineprint_dsl::mana::Variable::X) => x.unwrap_or(0),
                    ManaSymbol::Variable(_) => 0,
                    other => super::symbols::amount(*other),
                })
                .fold(0u64, u64::saturating_add)
        });
        purpose
            .tags
            .extend((1..=u64::from(MAX_VALUE_TAG).min(value)).map(|n| format!("spell:mv-ge:{n}")));
        let kicked = self.play.paying_kicker == Some(id);
        purpose.tags.extend(
            face.filter(|_| !face_down)
                .and_then(|face| cost_choices::distinct_tag(face, x, kicked)),
        );
        if printed.is_some_and(|mana| mana.symbols().contains(&ManaSymbol::Colorless)) {
            purpose.tags.insert("cost:has-c".into());
        }
        if face_down {
            purpose.tags.insert("spell:face-down".into());
            purpose.tags.insert("spell:no-abilities".into());
            purpose.tags.insert("spell:colorless".into());
            purpose.tags.insert("spell:permanent".into());
            purpose.tags.insert("spell:creature".into());
        } else if let Some(face) = face {
            purpose
                .tags
                .extend(self.source_laws(&face.abilities, None, id));
            if !has_type(face, "Creature") {
                purpose.tags.insert("spell:noncreature".into());
            }
            if face.supertypes.iter().any(|t| t == "Legendary") {
                purpose.tags.insert("spell:legendary".into());
            }
            purpose.tags.extend(
                face.card_types
                    .iter()
                    .map(|t| format!("spell:{}", t.to_ascii_lowercase())),
            );
            let mut any_color = keyword(face, crate::keywords::PRISMATIC);
            let colors = if let Some(view) = self
                .face(id)
                .filter(|f| *f == face)
                .and_then(|_| self.object(id))
            {
                any_color = view.keywords.contains(crate::keywords::PRISMATIC);
                purpose.tags.extend(
                    view.characteristics
                        .subtypes
                        .iter()
                        .map(|s| format!("spell:subtype:{}", s.to_ascii_lowercase())),
                );
                view.characteristics.colors
            } else {
                purpose.tags.extend(
                    face.subtypes
                        .iter()
                        .map(|s| format!("spell:subtype:{}", s.to_ascii_lowercase())),
                );
                if keyword(face, "CHANGELING") {
                    purpose.tags.extend(
                        self.vocabulary
                            .subtypes_of("Creature")
                            .map(|s| format!("spell:subtype:{}", s.to_ascii_lowercase())),
                    );
                }
                let cda = if keyword(face, "DEVOID") {
                    crate::objects::CdaColors::Set(fineprint_dsl::card::ColorBitmask::NONE)
                } else {
                    crate::objects::CdaColors::None
                };
                crate::objects::base_colors(face.mana_cost.as_ref(), face.color_indicator, cda)
            };
            if any_color {
                Self::tag_spending(&mut purpose, Some(fineprint_dsl::effect::SpendAs::AnyColor));
            }
            use fineprint_dsl::card::ColorBitmask as Colors;
            for (color, word) in [
                (Colors::WHITE, "white"),
                (Colors::BLUE, "blue"),
                (Colors::BLACK, "black"),
                (Colors::RED, "red"),
                (Colors::GREEN, "green"),
            ] {
                if colors.bits() & color.bits() != 0 {
                    purpose.tags.insert(format!("spell:color:{word}"));
                }
            }
            if face.abilities.is_empty() {
                purpose.tags.insert("spell:no-abilities".into());
            }
            // A Kindred spell can share a creature subtype without
            // satisfying a restriction that also requires Creature.
            if has_type(face, "Creature") {
                let types: Vec<_> = purpose
                    .tags
                    .iter()
                    .filter_map(|s| s.strip_prefix("spell:subtype:"))
                    .map(|s| format!("spell:creature:{s}"))
                    .collect();
                if self
                    .leader_creature_types(player)
                    .iter()
                    .any(|s| types.contains(&format!("spell:creature:{s}")))
                {
                    purpose.tags.insert("spell:creature-like-leader".into());
                }
                purpose.tags.extend(types);
            }
            // CR 106.6. Test the proposed face, not the total remaining
            // to pay. An X announced as zero is still a printed symbol.
            use fineprint_dsl::mana::{ManaSymbol, Variable};
            if face
                .mana_cost
                .as_ref()
                .is_some_and(|mana| mana.symbols().contains(&ManaSymbol::Variable(Variable::X)))
            {
                purpose.tags.insert("spell:has-x".into());
                purpose.tags.insert("cost:has-x".into());
            } else if colors.bits() != 0 {
                purpose.tags.insert("spell:colored-without-x".into());
            }
            for ability in &face.abilities {
                if let AbilityAST::Keyword(k) = ability {
                    purpose
                        .tags
                        .insert(format!("spell:keyword:{}", k.keyword.to_ascii_lowercase()));
                }
            }
            if matches!(origin, Some(ZoneId::Graveyard(_))) && keyword(face, "FLASHBACK") {
                purpose.tags.insert("spell:graveyard-flashback".into());
            }
            if colors.bits() == 0 {
                purpose.tags.insert("spell:colorless".into());
                let both = purpose
                    .tags
                    .iter()
                    .filter_map(|tag| tag.strip_prefix("spell:subtype:"))
                    .map(|subtype| format!("spell:colorless:subtype:{subtype}"))
                    .collect::<Vec<_>>();
                purpose.tags.extend(both);
            } else {
                purpose
                    .tags
                    .insert(format!("spell:colors:{}", colors.bits().count_ones()));
            }
            if purpose.tags.contains("spell:legendary") && has_type(face, "Creature") {
                purpose.tags.insert("spell:legendary-creature".into());
            }
            if ["spell:artifact", "spell:legendary", "spell:subtype:saga"]
                .iter()
                .any(|tag| purpose.tags.contains(*tag))
            {
                purpose.tags.insert("spell:historic".into());
            }
            if ["assassin", "mercenary", "pirate", "rogue", "warlock"]
                .iter()
                .any(|name| purpose.tags.contains(&format!("spell:subtype:{name}")))
            {
                purpose.tags.insert("spell:outlaw".into());
            }
            if [
                "Artifact",
                "Battle",
                "Creature",
                "Enchantment",
                "Land",
                "Luminary",
            ]
            .iter()
            .any(|ty| has_type(face, ty))
            {
                purpose.tags.insert("spell:permanent".into());
            }
            if colors.bits().count_ones() >= 2 {
                purpose.tags.insert("spell:multicolored".into());
            }
        }
        self.spending_permissions(player, &mut purpose, None, None);
        purpose
    }
    // CR 702.51, 614.12. Count only the actual paid choice on this
    // spell. A cast rollback discards this transient stack memory.
    fn record_convokers(&mut self, id: ObjectId, offer: &PaymentMethodOffer, objects: &[ObjectId]) {
        if offer.label != Method::Convoke.label() {
            return;
        }
        self.link_convokers(id, objects);
        if !self.uses_turn_fact("CREATURES_CONVOKED") && !self.uses_turn_fact(CONVOKED) {
            return;
        }
        let n = self.convoker_count(id).saturating_add(objects.len() as i64);
        self.memories
            .get_mut_or_default(id)
            .set_choice(CONVOKED, crate::memory::ChoiceValue::Number(n));
    }

    /// CR 400.7d, 702.51. The creatures tapped for the convoke of the spell `id`, or of the spell
    /// that the permanent `id` was, when a card in the match asks for them.
    pub(super) fn link_convokers(&mut self, id: ObjectId, objects: &[ObjectId]) {
        use crate::effects::FlowHost as _;
        if objects.is_empty() || !self.uses_turn_fact(CONVOKERS) {
            return;
        }
        // Every one of them is on the battlefield, so it can be remembered.
        let _ = self.remember(
            Some(id),
            CONVOKERS,
            fineprint_dsl::effect::MemoryStore::Linked,
            crate::effects::Remembered::Objects(objects.to_vec()),
        );
    }

    /// CR 400.7d. The permanent `new` knows the creatures that convoked the spell `old`.
    pub(super) fn carry_convokers(&mut self, old: ObjectId, new: ObjectId) {
        let links = &self.play.hooks.flow.links;
        let has = |id| links.get(&id).is_some_and(|l| l.contains_key(CONVOKERS));
        if !has(old) || has(new) {
            return;
        }
        let mut ctx = super::environment::context(PlayerId::new(1), old);
        self.install_links_of(&mut ctx, old);
        let there: Vec<ObjectId> = ctx
            .linked
            .remove(CONVOKERS)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|r| match r {
                crate::interp::Referent::Object(o) if self.zones.object(o).is_some() => Some(o),
                _ => None,
            })
            .collect();
        self.link_convokers(new, &there);
    }

    /// CR 607.2a, 614.12a. The cards that an object's own replacement exiled as it entered are
    /// linked to the permanent that it became.
    pub(super) fn carry_entry_exiles(&mut self) -> Result<(), Interrupt> {
        use crate::effects::FlowHost as _;
        let links = &self.play.hooks.flow.links;
        let entered: Vec<(ObjectId, ObjectId)> = self
            .events
            .log()
            .batches()
            .iter()
            .skip(self.play.cursor)
            .flat_map(|batch| &batch.events)
            .filter_map(|e| match e.outcome {
                crate::events::Outcome::ZoneChange(m)
                    if m.to == ZoneId::Battlefield
                        && links.contains_key(&m.old)
                        && self.permanents.get(m.new).is_some() =>
                {
                    Some((m.old, m.new))
                }
                _ => None,
            })
            .collect();
        for (old, new) in entered {
            let own: std::collections::BTreeSet<String> = self
                .face(new)
                .into_iter()
                .flat_map(|f| &f.abilities)
                .filter_map(|a| match a {
                    AbilityAST::Replacement(r) => r.base.link_ids.clone(),
                    _ => None,
                })
                .flatten()
                .filter(|l| l.starts_with("action.linked.exiled."))
                .collect();
            let mut ctx = super::environment::context(PlayerId::new(1), old);
            self.install_links_of(&mut ctx, old);
            let mut carried = false;
            for link in own {
                let kept = self.play.hooks.flow.links.get(&new);
                if kept.is_some_and(|l| l.contains_key(&link)) {
                    continue;
                }
                let there: Vec<ObjectId> = ctx
                    .linked
                    .remove(&link)
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|r| match r {
                        crate::interp::Referent::Object(o) => {
                            self.zones.object(o).is_some().then_some(o)
                        }
                        crate::interp::Referent::Player(_) => None,
                    })
                    .collect();
                if there.is_empty() {
                    continue;
                }
                self.remember(
                    Some(new),
                    &link,
                    fineprint_dsl::effect::MemoryStore::Linked,
                    crate::effects::Remembered::Objects(there),
                )
                .map_err(Interrupt::Error)?;
                carried = true;
            }
            if carried {
                self.refresh_statics(&[new])?;
            }
        }
        Ok(())
    }

    pub(super) fn convoker_count(&self, id: ObjectId) -> i64 {
        match self.memories.get(id).and_then(|m| m.choice(CONVOKED)) {
            Some(crate::memory::ChoiceValue::Number(n)) => *n,
            _ => 0,
        }
    }

    fn method_payment(
        &self,
        p: PlayerId,
        id: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<(CostAction, ManaComponent), PayError> {
        let (method, live) = self
            .methods_for(p, id)
            .into_iter()
            .find(|(_, o)| o.label == offer.label)
            .ok_or(PayError::Unpayable)?;
        let mut seen = std::collections::BTreeSet::new();
        let mut uses = Vec::new();
        for &object in objects {
            if !seen.insert(object) || !live.eligible.contains(&object) {
                return Err(PayError::Unpayable);
            }
            uses.push(self.method_use(method, object)?);
        }
        if method == Method::Convoke {
            let purpose = self.purpose(p, id);
            // Cover deficits first so a floating white mana and a white-blue
            // creature can pay white-blue. Fill other colored slots next.
            let mut covered = Vec::new();
            for color in [
                Color::White,
                Color::Blue,
                Color::Black,
                Color::Red,
                Color::Green,
            ] {
                let available = self
                    .mana_pool(p)
                    .units()
                    .iter()
                    .filter(|u| u.mana_type.color() == Some(color) && u.allowed_for(&purpose))
                    .count() as u64;
                let need = remaining.colored(color);
                for _ in 0..need.saturating_sub(available) {
                    if !Self::assign_convoke(&mut uses, color, &mut Vec::new()) {
                        break;
                    }
                }
                covered.push((color, need.min(available)));
            }
            for (color, n) in covered {
                for _ in 0..n {
                    if !Self::assign_convoke(&mut uses, color, &mut Vec::new()) {
                        break;
                    }
                }
            }
        }
        let after =
            keywords::apply_method(method, &uses, remaining).map_err(|_| PayError::Unpayable)?;
        let action = if method == Method::Delve {
            CostAction::Exile {
                zone: Zone::Graveyard,
            }
        } else {
            CostAction::Tap
        };
        Ok((action, after))
    }
    /// CR 605.3b, 608.2d. One prompt for the entire distribution,
    /// after payment. Identical outcomes can be selected repeatedly.
    fn choose_outputs(
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        modes: &[fineprint_dsl::effect::InstructionMode],
        count: u64,
    ) -> Result<Vec<u32>, Interrupt> {
        Self::payment_modes(
            ctx,
            p,
            id,
            "CR 608.2d",
            modes.iter().map(|m| m.id.clone()).collect(),
            count,
        )
    }

    pub(super) fn payment_modes(
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        cr: &str,
        labels: Vec<String>,
        count: u64,
    ) -> Result<Vec<u32>, Interrupt> {
        if count == 0 {
            return Ok(vec![]);
        }
        use crate::choice::*;
        let request = PendingChoiceRequest {
            request_id: ctx.next_request_id(),
            chooser: p,
            choice_type: ChoiceType::ChooseModes,
            reason: ChoiceReason {
                cr: cr.into(),
                source: Some(id),
            },
            min: count,
            max: count,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SelectModes {
                modes: vec![0; count as usize],
            },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: count,
                max: count,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::ChooseModes {
                labels,
                repeats_allowed: count > 1,
                mode_costs: vec![],
            },
        };
        let response = ctx.ask(request.clone())?;
        request.validate(&response).map_err(failure)?;
        let ChoiceResponse::SelectModes { modes: selected } = response else {
            return Err(failure("invalid payment choice".into()));
        };
        Ok(selected)
    }
    // CR 304.5, 307.5, 602.5d–e, 605.3a. An explicit instant or
    // sorcery restriction requires priority even for a mana ability.
    // An absent timing allows the ordinary mana-payment window.
    fn mana_actions(&self, p: PlayerId, priority: bool) -> Vec<(ObjectId, String)> {
        self.remembering(|| self.read_mana_actions(p, priority))
    }

    fn read_mana_actions(&self, p: PlayerId, priority: bool) -> Vec<(ObjectId, String)> {
        use fineprint_dsl::ability::ActivationTiming;
        self.mana_abilities(p)
            .into_iter()
            .filter(|(source, name)| {
                priority
                    || !self.activation(*source, name).is_some_and(|a| {
                        matches!(
                            a.timing,
                            Some(ActivationTiming::Sorcery | ActivationTiming::Instant)
                        )
                    })
            })
            .filter(|(source, name)| !self.uses_up_reserved(*source, name))
            .filter(|(source, name)| self.has_least_mana_x(p, *source, name))
            .filter(|(source, name)| {
                crate::actions::activation_prohibition(
                    &self.play.rules,
                    p,
                    Zone::Battlefield,
                    *source,
                    true,
                    |kind| self.is_kind_of_activation(*source, name, kind),
                    || {
                        self.activation(*source, name)
                            .is_none_or(|a| a.cost.contains(&CostAST::TapSource))
                    },
                    |e| self.prohibition_covers(e, p, *source, None),
                )
                .is_none()
            })
            .collect()
    }

    // CR 605.3b, 608.2d. A simple tap permits a post-payment preview.
    // Keep choices involving other resources on the resolution path.
    fn tap_alternatives(
        &self,
        player: PlayerId,
        id: ObjectId,
        a: &ActivatedAbilityAST,
    ) -> Option<Vec<Vec<crate::mana::ManaType>>> {
        use fineprint_dsl::effect::Instruction;
        let [Instruction::ChooseMode { modes, .. }] = a.effect.as_slice() else {
            return None;
        };
        // The solver also pays with the sacrifice of the source itself (docs/DECISIONS.md, "#449").
        if a.cost != [CostAST::TapSource]
            && !self.pays_automatically(player, id, &a.base.ability_id, Some(a))
            || Self::fixed_production(a).is_err()
        {
            return None;
        }
        if let Some(available) = self.preview_mana_modes(player, id, a) {
            if available.is_empty() {
                // Still activatable, with the default action and no output.
                return None;
            }
            return available
                .iter()
                .map(|mode| self.mode_units(player, id, mode))
                .collect();
        }
        modes
            .iter()
            .map(|m| Self::fixed_units(Self::mode_mana(&m.effect)).ok())
            .collect()
    }

    /// Whether the ability `a` leaves what it makes to its resolution.
    fn asks_what_to_make(a: &fineprint_dsl::ability::ActivatedAbilityAST) -> bool {
        use fineprint_dsl::effect::Instruction;
        let choice = |item: &Instruction| matches!(item, Instruction::ChooseMode { .. });
        // The board alone settles a plain count (CR 608.2h): no choice, no X and no paid object.
        let settled = |body: &[Instruction]| {
            !body.iter().any(choice)
                && Self::paid_mana_factor(a).is_none()
                && Self::counter_mana_bonus(a).is_none()
        };
        match a.effect.first() {
            Some(Instruction::ChooseMode { .. }) => return true,
            Some(Instruction::Repeat { body, .. }) if !settled(body) => return true,
            _ => {}
        }
        matches!(
            a.effect.as_slice(),
            [Instruction::If { then, otherwise: Some(other), .. }]
                if then.iter().chain(other).any(choice)
        ) || Self::mana_instructions(a).1.is_some()
    }

    /// The outputs of a mana ability that a payment can name by index, in the order of
    /// [`PayState::mana_sources`]: the mode of the ability, and which result of the rules about its
    /// output (CR 616.1). `None` is not settled by the index.
    fn output_picks(
        &self,
        p: PlayerId,
        id: ObjectId,
        name: &str,
    ) -> Vec<(Option<usize>, Option<usize>)> {
        let ability = self.activation(id, name);
        let options = ability
            .as_ref()
            .and_then(|a| self.tap_alternatives(p, id, a));
        let taps = ability
            .as_ref()
            .is_none_or(|a| a.cost.contains(&CostAST::TapSource));
        let law = self.output_law(id, taps);
        if let Some(options) = options {
            return options
                .into_iter()
                .enumerate()
                .flat_map(|(mode, units)| {
                    let results = if law.chooses() {
                        law.options(units).len()
                    } else {
                        1
                    };
                    (0..results).map(move |result| (Some(mode), Some(result)))
                })
                .collect();
        }
        if !law.chooses() || ability.as_ref().is_some_and(Self::asks_what_to_make) {
            return vec![(None, None)];
        }
        let results = self
            .production(id, name)
            .map_or(1, |units| law.options(units).len());
        (0..results).map(|result| (None, Some(result))).collect()
    }

    pub(super) fn activate_mana_atomically(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        name: &str,
        payment_output: Option<usize>,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let mut scratch = self.clone();
        let outcome = scratch.resolve_mana(ctx, p, id, name, payment_output)?;
        if outcome.is_ok() {
            *self = scratch;
        }
        Ok(outcome)
    }

    fn resolve_mana_steps(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        name: &str,
        payment_output: Option<usize>,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        if !self
            .mana_actions(p, payment_output.is_none())
            .iter()
            .any(|(o, a)| *o == id && a == name)
        {
            return Ok(Err(PayError::Unpayable));
        }
        let Some(mut units) = self.production(id, name) else {
            return Ok(Err(PayError::Unpayable));
        };
        let mut restriction = self.output_restriction(id, name);
        let reveal = self.reveal_mana(id, name);
        let ability = self.activation(id, name);
        let own_output = ability.as_ref().and_then(Self::own_output);
        let made = match &own_output {
            Some(super::play::OwnOutput::Made(made)) => Some(made.clone()),
            _ => None,
        };
        let recipient = match &own_output {
            Some(super::play::OwnOutput::For(who, plain)) => {
                restriction = Self::mana_restriction(plain, false).ok().flatten();
                Some(*who)
            }
            _ => None,
        };
        // CR 608.2h. What each land could produce while it is still there.
        let lands = match made {
            Some(super::play::Made::SacrificedLand) => self.lands_and_types(Some(p)),
            Some(super::play::Made::UntappedLand) => self.lands_and_types(None),
            _ => BTreeMap::new(),
        };
        let tapped_before: Vec<ObjectId> = lands
            .keys()
            .copied()
            .filter(|land| self.is_tapped(*land))
            .collect();
        let benefit = ability.as_ref().and_then(Self::output_benefit);
        let mut costs = ability
            .as_ref()
            .map_or_else(|| vec![CostAST::TapSource], |a| a.cost.clone());
        costs.extend(self.mana_ability_surcharge(p, id, name));
        // CR 106.6. As it is before a cost changes who controls what.
        let anothers = self.anothers_mana(p, id);
        let mut paid_x = 0;
        if matches!(made, Some(super::play::Made::PaidX { .. })) {
            let bound = self.paid_x_bound(p, id, name, &costs);
            let (_, x) =
                super::symbols::ask_mana(ctx, p, id, vec![], Some((0, bound)), "CR 107.3a")?;
            paid_x = x.unwrap_or_default();
            let Some(fixed) = super::play::with_paid_x(&costs, paid_x) else {
                return Ok(Err(PayError::Unpayable));
            };
            costs = fixed;
        }
        // CR 107.3d, 602.2b. Commit to the amount before tapping, using
        // the same choice transcript as other payments of X.
        let mut removed = None;
        if let [
            _,
            CostAST::RemoveCounters {
                kind,
                amount: ValueExpressionAST::X,
                ..
            },
        ] = costs.as_slice()
        {
            let available = if self.counters_locked(id, kind) {
                0
            } else {
                self.events.markers().counter(id, kind)
            };
            let Some(bonus) = ability.as_ref().and_then(Self::counter_mana_bonus) else {
                return Ok(Err(PayError::Unpayable));
            };
            let bound = available.clamp(0, (units.len() as i64 - bonus).max(0)) as u64;
            // CR 107.3a. "X can't be 0."
            let least = self.least_mana_x(p, id, name);
            if least > bound {
                return Ok(Err(PayError::Unpayable));
            }
            let (_, answer) =
                super::symbols::ask_mana(ctx, p, id, vec![], Some((least, bound)), "CR 107.3d")?;
            let Some(n) = answer else {
                return Ok(Err(PayError::Unpayable));
            };
            removed = Some((kind.clone(), available, n as i64, bonus));
            if n == 0 {
                costs.pop();
            } else if let CostAST::RemoveCounters { amount, .. } = &mut costs[1] {
                *amount = ValueExpressionAST::Literal(n as i64);
            }
        }
        let cost_kinds = costs
            .iter()
            .map(|c| {
                if matches!(c, CostAST::TapSource) {
                    "TAP".into()
                } else {
                    c.name().into()
                }
            })
            .collect();
        let snow = self.is_snow(id);
        let origins = self.mana_origins(id);
        // CR 106.12. Only the tap symbol of this particular mana ability
        // counts. Tapping a different permanent to pay a cost does not.
        let tapped_for_mana = costs.contains(&CostAST::TapSource);
        let triggers = self.mana_triggers(id, tapped_for_mana);
        let law = self.output_law(id, tapped_for_mana);
        let picked = payment_output
            .and_then(|index| self.output_picks(p, id, name).get(index).copied())
            .unwrap_or_default();
        // The caller drops this state on an error.
        let symbols = OwnSymbols::of(id, &costs);
        let paying = self.play.own_symbols.replace(symbols);
        let ahead = self.play.items_ahead.take();
        let activating = self.activation_with_key(id, name);
        let activating = std::mem::replace(&mut self.play.activating, activating);
        // CR 601.2h, 602.2b. The picks for one item have to leave the others payable.
        let others = mana_costs::other_items(&costs);
        if others.len() > 1 {
            self.begin_items(p, id, &others);
        }
        let mut library_touching = false;
        // CR 118.12. The mana ability's own cost is not the payment it is activated for.
        let on_resolution = std::mem::replace(&mut self.play.paying_on_resolution, false);
        if self.extra_mana_input(&costs, ability.as_ref()) {
            let Some(plan) = self.mana_input_plans(p, id, name, None).into_iter().next() else {
                return Ok(Err(PayError::Unpayable));
            };
            crate::mana::spend(self.mana_pool_mut(p), &plan);
        }
        // CR 605.3b, 608.2h. Isolate the mana ability's own costs
        // from a spell or other resolving payment in the same action.
        let paid_factor = ability.as_ref().and_then(Self::paid_mana_factor);
        let outer_attributes = std::mem::replace(
            &mut self.play.hooks.paid_attributes,
            paid_factor.map(|_| (id, Default::default())),
        );
        for item in &costs {
            if let CostAST::PayMana { mana } = item {
                let plans = self.mana_input_plans(p, id, name, Some(mana));
                let index = if plans.len() > 1 {
                    let labels = super::symbols::labels(std::slice::from_ref(item), false);
                    super::symbols::ask_symbols(ctx, p, id, labels, "CR 601.2b")?
                        .first()
                        .copied()
                        .unwrap_or_default() as usize
                } else {
                    0
                };
                let Some(plan) = plans.get(index) else {
                    return Ok(Err(PayError::Unpayable));
                };
                crate::mana::spend(self.mana_pool_mut(p), plan);
                continue;
            }
            casting::take_turn(self, item);
            match self.pay_cost_item_with_choices(ctx, p, id, item)? {
                Ok(paid) => library_touching |= paid.library_touching,
                Err(error) => return Ok(Err(error)),
            }
        }
        let captured = std::mem::replace(&mut self.play.hooks.paid_attributes, outer_attributes);
        let from_cost = if let Some((key, bonus)) = paid_factor {
            let Some(n) = captured.as_ref().and_then(|(_, attrs)| attrs.get(key)) else {
                return Ok(Err(PayError::Unpayable));
            };
            Some(ValueExpressionAST::Literal(n.saturating_add(bonus)))
        } else {
            None
        };
        self.play.own_symbols = paying;
        self.play.items_ahead = ahead;
        // CR 605.3b, 608.2d. Confirm production only after the payment
        // succeeds. Record precisely the branch that actually resolved.
        let preselected = picked.0;
        let mut ability = ability;
        if let Some(a) = ability.as_mut()
            && matches!(
                a.effect.as_slice(),
                [fineprint_dsl::effect::Instruction::If { .. }]
            )
        {
            let Some(selected) = self.mana_branch(p, id, a) else {
                return Ok(Err(PayError::Unpayable));
            };
            units = selected;
        }
        if let Some(a) = ability.as_mut()
            && let Some(available) = self.bound_mana_modes(p, id, a)
        {
            if available.is_empty() {
                units.clear();
                a.effect.clear();
            } else if let [fineprint_dsl::effect::Instruction::ChooseMode { modes, .. }] =
                a.effect.as_mut_slice()
            {
                *modes = available;
            }
        }
        let (mut executed, tail) = ability
            .as_ref()
            .map(Self::mana_instructions)
            .unwrap_or_default();
        if let [fineprint_dsl::effect::Instruction::ChooseMode { modes, .. }] = executed {
            let selected = if let Some(index) = preselected {
                vec![
                    u32::try_from(index)
                        .map_err(|_| failure("mana output index overflow".into()))?,
                ]
            } else if modes.len() == 1 {
                vec![0]
            } else {
                Self::choose_outputs(ctx, p, id, modes, 1)?
            };
            let [index] = selected.as_slice() else {
                return Ok(Err(PayError::Unpayable));
            };
            let Some(mode) = modes.get(*index as usize) else {
                return Ok(Err(PayError::Unpayable));
            };
            executed = &mode.effect;
            if !matches!(
                executed,
                [fineprint_dsl::effect::Instruction::Repeat { .. }]
            ) {
                let Ok(chosen) = Self::fixed_units(Self::mode_mana(executed)) else {
                    return Ok(Err(PayError::Unpayable));
                };
                units = chosen;
            }
        }
        let mut repetitions = 1;
        let selected_effects;
        if let [
            fineprint_dsl::effect::Instruction::Repeat {
                times,
                body,
                with_x: None,
            },
        ] = executed
        {
            let paid = removed.map(|(kind, before, chosen, bonus)| {
                ValueExpressionAST::Literal(
                    before
                        .saturating_sub(self.events.markers().counter(id, &kind))
                        .clamp(0, chosen)
                        .saturating_add(bonus),
                )
            });
            let times = paid.as_ref().or(from_cost.as_ref()).unwrap_or(times);
            if let [fineprint_dsl::effect::Instruction::ChooseMode { modes, .. }] = body.as_slice()
            {
                // fixed_production validates exactly one mana unit per branch.
                let Some((_, count)) =
                    self.counted_units(p, id, times, &[crate::mana::ManaType::Colorless])
                else {
                    return Ok(Err(PayError::Unpayable));
                };
                let selected = Self::choose_outputs(ctx, p, id, modes, count as u64)?;
                let mut chosen = Vec::with_capacity(count);
                for index in selected {
                    let Some(mode) = modes.get(index as usize) else {
                        return Ok(Err(PayError::Unpayable));
                    };
                    chosen.extend_from_slice(&mode.effect);
                }
                selected_effects = chosen;
                executed = &selected_effects;
                if count == 0 {
                    units.clear();
                } else {
                    let Ok(output) = Self::fixed_units(executed) else {
                        return Ok(Err(PayError::Unpayable));
                    };
                    units = output;
                }
            } else {
                let Ok(unit) = Self::fixed_units(body) else {
                    return Ok(Err(PayError::Unpayable));
                };
                let Some((output, count)) = self.counted_units(p, id, times, &unit) else {
                    return Ok(Err(PayError::Unpayable));
                };
                executed = body;
                units = output;
                repetitions = count;
            }
        }
        if let Some(life) = reveal {
            let players = self.players();
            let mut n = 0;
            for &player in &players {
                if let Some(&object) = self.library(player).first() {
                    self.play
                        .knowledge
                        .reveal_to_all(&self.zones, object)
                        .map_err(|e| failure(format!("mana reveal: {e:?}")))?;
                    self.publish(Domain::CardRevealed { object });
                    if self.face(object).is_some_and(|f| !has_type(f, "Land")) {
                        n += 1;
                    }
                }
            }
            units.resize(n, units[0]);
            if n > 0 && life > 0 {
                crate::effects::EffectHost::emit(
                    self,
                    ctx,
                    EventBatch::from_events(vec![GameEvent::LifeChange {
                        player: p,
                        delta: life.saturating_mul(n as i64),
                    }]),
                )?;
            }
            for player in players {
                if !self.library(player).is_empty() {
                    crate::effects::EffectHost::emit(
                        self,
                        ctx,
                        EventBatch::from_events(vec![GameEvent::Draw { player }]),
                    )?;
                }
            }
        }
        let mut chosen_receiver = None;
        let gains = matches!(
            made,
            Some(super::play::Made::PaidX {
                gain_life: true,
                ..
            })
        );
        match &made {
            Some(super::play::Made::Unspent) => {
                let pool = self.mana_pool_mut(p).units();
                units = pool.iter().map(|unit| unit.mana_type).collect();
            }
            Some(super::play::Made::ChosenPlayersColor) => {
                let q = self.pick_mana_player(ctx, p, id)?;
                units = Self::pick_colors(ctx, q, id, 1)?;
                chosen_receiver = Some(q);
            }
            Some(super::play::Made::CounterThenColor(kind)) => {
                let put = serde_json::json!({
                    "op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,
                    "count":{"LITERAL":1}
                });
                let put: fineprint_dsl::effect::Instruction =
                    serde_json::from_value(put).map_err(|e| failure(e.to_string()))?;
                let context = self.linked_context(p, id);
                self.instruction(ctx, &context, &put)?;
                let n = usize::try_from(self.events.markers().counter(id, kind)).unwrap_or(0);
                units =
                    Self::pick_colors(ctx, p, id, 1)?.repeat(n.min(super::play::MAX_MANA_UNITS));
            }
            Some(super::play::Made::PaidX { each, .. }) => {
                let n = usize::try_from(paid_x).unwrap_or(0);
                units = if *each {
                    Self::pick_colors(ctx, p, id, paid_x)?
                } else if n > 0 {
                    Self::pick_colors(ctx, p, id, 1)?.repeat(n)
                } else {
                    vec![]
                };
            }
            Some(super::play::Made::Noted { only_last }) => {
                units = self.noted_mana(id);
                if let Some(link) = only_last {
                    restriction = Some(self.only_last_linked(p, id, link));
                }
            }
            Some(super::play::Made::SacrificedLand | super::play::Made::UntappedLand) => {
                let gone = lands.iter().find(|(land, _)| {
                    self.permanents.get(**land).is_none()
                        && made == Some(super::play::Made::SacrificedLand)
                        || tapped_before.contains(land) && !self.is_tapped(**land)
                });
                let types: Vec<_> = gone
                    .into_iter()
                    .flat_map(|(_, types)| types.iter().copied())
                    .collect();
                let index = if types.len() > 1 {
                    let labels = types.iter().map(|t| t.as_str().to_owned()).collect();
                    let picks = Self::payment_modes(ctx, p, id, "CR 106.7", labels, 1)?;
                    picks.first().map_or(0, |pick| *pick as usize)
                } else {
                    0
                };
                units = types.get(index).copied().into_iter().collect();
            }
            None => {}
        }
        let context = self.linked_context(p, id);
        if self.mana_is_bought_off(ctx, &context, tail.unwrap_or_default())? {
            units.clear();
        }
        // CR 106.4. Who gets the mana: the controller, or whom the ability names.
        let receivers = match recipient {
            None => vec![chosen_receiver.unwrap_or(p)],
            Some(super::play::Recipient::AllPlayers) => self.players(),
            Some(super::play::Recipient::ChosenPlayer) => {
                vec![self.pick_mana_player(ctx, p, id)?]
            }
        };
        // CR 616.1. The payment or the player picks what the rules about this output make of it.
        let mut made = law.options(units);
        let index = match picked.1 {
            Some(index) => index,
            None if made.len() > 1 => {
                let labels = made.iter().map(|units| land_output::label(units)).collect();
                let modes = Self::payment_modes(ctx, p, id, "CR 616.1", labels, 1)?;
                modes.first().map_or(0, |mode| *mode as usize)
            }
            None => 0,
        };
        if index >= made.len() {
            return Ok(Err(PayError::Unpayable));
        }
        let units = made.swap_remove(index);
        for &t in &units {
            let mut unit = ManaUnit::new(t, id);
            if let Some(r) = &restriction {
                unit = unit.restricted(r.clone());
            }
            if let Some(b) = benefit.clone() {
                unit = unit.with_rider(Self::bind_benefit(b, p));
            }
            unit.riders.extend(origins.iter().cloned());
            if let Some(r) = &anothers {
                unit = unit.restricted(r.clone());
            }
            let unit = if snow { unit.snow() } else { unit };
            for &receiver in &receivers {
                self.mana_pool_mut(receiver).add(unit.clone());
            }
        }
        if paid_x > 0 && gains {
            let gain = fineprint_dsl::effect::Instruction::GainLife {
                player: fineprint_dsl::expr::PlayerSelectorAST::Ref(ReferenceAST::Controller),
                amount: ValueExpressionAST::Literal(i64::try_from(paid_x).unwrap_or(0)),
            };
            let context = self.linked_context(p, id);
            self.instruction(ctx, &context, &gain)?;
        }
        library_touching |= reveal.is_some();
        self.mark_used(id, name);
        self.record_ability_use(p, id);
        let follow_ups = executed
            .iter()
            .filter(|step| Self::is_mode_follow_up(step))
            .chain(tail.unwrap_or_default())
            .filter(|step| {
                !matches!(step, fineprint_dsl::effect::Instruction::NativeEffect(call)
                    if call.id == UNLESS_PAID)
            });
        for instruction in follow_ups {
            let context = self.linked_context(p, id);
            self.instruction(ctx, &context, instruction)?;
        }
        // CR-041. Record actual activations, never previews or intrinsic lands.
        for effect in (0..repetitions).flat_map(|_| executed) {
            if let fineprint_dsl::effect::Instruction::NativeEffect(call) = effect {
                let mut record = crate::native::NativeRecord::from_ast(call);
                // Historical fixed-mana opcodes predate the native.* grammar.
                if matches!(
                    call.id.as_str(),
                    "add_mana" | "test.add_mana" | "core.add_mana"
                ) {
                    record.key = crate::native::NativeKey::new("native.mana.add", call.version);
                }
                self.game.record_native(record);
            }
        }
        self.add_triggered_mana(ctx, p, id, triggers, &units)?;
        self.refresh_unspent()?;
        let event = self.activation_fields(
            TriggerEvent::new(vec![EventKind::Activated])
                .with_object(Some(id), Some(id))
                .with_player(p),
            p,
            id,
            true,
        );
        if tapped_for_mana
            && self
                .object(id)
                .is_some_and(|o| o.characteristics.card_types.contains("Land"))
        {
            self.record_land_tapped(p)?;
        }
        // CR 106.3. How much the ability itself made.
        let produced = i64::try_from(units.len()).unwrap_or(i64::MAX);
        let event = event.with_field(
            "amount",
            crate::triggers::EventField::Value(fineprint_dsl::ability::FilterValue::Int(produced)),
        );
        let mut event = event;
        if self.asks_for(&[crate::triggers::COLOR_NUMBERS]) {
            for t in crate::mana::ManaType::ALL {
                let made = units.iter().filter(|unit| **unit == t).count();
                let made = i64::try_from(made).unwrap_or(i64::MAX);
                event = event.with_field(
                    &crate::triggers::produced_key(t),
                    crate::triggers::EventField::Value(fineprint_dsl::ability::FilterValue::Int(
                        made,
                    )),
                );
            }
        }
        let event = if tapped_for_mana {
            event.with_field(
                "tappedForMana",
                crate::triggers::EventField::Value(fineprint_dsl::ability::FilterValue::Bool(true)),
            )
        } else {
            event
        };
        self.play.activating = activating;
        self.play.paying_on_resolution = on_resolution;
        self.publish(Domain::CostPaid {
            player: p,
            source: id,
            cost_kinds,
            objects: vec![id],
        });
        let announcement = Some(self.mana_announcement(p, id, name));
        self.publish(Domain::AbilityActivated {
            player: p,
            source: id,
            stack_object: None,
            announcement,
        });
        self.detect_events(&[event])?;
        Ok(Ok(ManaActivation { library_touching }))
    }
    // CR 118.11. Build the same proposal for cost previews and real payment.
    // The latter can suspend to ask the affected player for a replacement.
    pub(super) fn apply_with_replacements(
        &mut self,
        payer: PlayerId,
        _: ObjectId,
        action: &CostAction,
        objects: &[ObjectId],
        choices: Option<&mut ChoiceContext<'_>>,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        self.watching_library(|w| w.apply_cost_batch(payer, action, objects, choices))
    }

    fn apply_cost_batch(
        &mut self,
        payer: PlayerId,
        action: &CostAction,
        objects: &[ObjectId],
        choices: Option<&mut ChoiceContext<'_>>,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let batch = match self.cost_batch(action, objects) {
            // CR 122.1. Counters without an object go to the player who pays.
            Ok(batch) => match action {
                CostAction::PutCounters { kind, amount } if objects.is_empty() => {
                    let Ok(amount) = i64::try_from(*amount) else {
                        return Ok(Err(PayError::Unpayable));
                    };
                    vec![GameEvent::AddCounters {
                        target: CounterTarget::Player(payer),
                        kind: kind.clone(),
                        amount,
                    }]
                }
                _ => batch,
            },
            Err(e) => return Ok(Err(e)),
        };
        let by_chance = matches!(action, CostAction::Discard { random: true });
        if !batch.is_empty() {
            let tapping = (*action == CostAction::Tap).then_some((payer, false));
            let tap_actor = std::mem::replace(&mut self.play.hooks.tap_actor, tapping);
            if let Some(ctx) = choices {
                let cycled = self.begin_cycled_discard(action, objects);
                let actor = matches!(
                    action,
                    CostAction::PutCounters { .. } | CostAction::RemoveCounters { .. }
                )
                .then_some(payer);
                let previous = std::mem::replace(&mut self.play.hooks.counter_actor, actor);
                let cost = std::mem::replace(&mut self.play.hooks.counter_cost, true);
                let result =
                    crate::effects::EffectHost::emit(self, ctx, EventBatch::from_events(batch));
                self.play.hooks.counter_cost = cost;
                self.play.hooks.counter_actor = previous;
                self.play.hooks.tap_actor = tap_actor;
                result?;
                if let Some(card) = cycled {
                    self.end_cycled_discard(card)?;
                }
            } else {
                let result = self.execute(batch);
                self.play.hooks.tap_actor = tap_actor;
                if result.is_err() {
                    return Ok(Err(PayError::Unpayable));
                }
            }
            if by_chance {
                crate::effects::EffectHost::note_deeds(
                    self,
                    fineprint_dsl::ability::EventKind::ChanceDecided,
                    &[(payer, None)],
                )?;
            }
        }
        Ok(Ok(ManaActivation::default()))
    }

    fn cost_batch(
        &mut self,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Result<Vec<GameEvent>, PayError> {
        let mut batch = Vec::new();
        for &object in objects {
            let movement = |to, cause| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(to),
                cause,
            };
            batch.push(match action {
                CostAction::Tap => GameEvent::Tap { object },
                CostAction::Untap => GameEvent::Untap { object },
                CostAction::Sacrifice => movement(ZoneKind::Graveyard, ZoneChangeCause::Sacrifice),
                CostAction::Discard { .. } => {
                    movement(ZoneKind::Graveyard, ZoneChangeCause::Discard)
                }
                CostAction::Exile { .. } => movement(ZoneKind::Exile, ZoneChangeCause::Exile),
                CostAction::Detach => GameEvent::UnattachFrom {
                    attachment: object,
                    host: self
                        .permanents
                        .attached_to(object)
                        .ok_or(PayError::Unpayable)?,
                },
                CostAction::ReturnToHand => movement(ZoneKind::Hand, ZoneChangeCause::Other),
                CostAction::ExileToGraveyard => {
                    movement(ZoneKind::Graveyard, ZoneChangeCause::Other)
                }
                CostAction::PutInLibrary { bottom, .. } => {
                    let mut request = MoveRequest::new(ZoneKind::Library);
                    if *bottom {
                        request.position = crate::zones::Position::Bottom;
                    }
                    GameEvent::ZoneChange {
                        object,
                        request,
                        cause: ZoneChangeCause::Other,
                    }
                }
                CostAction::PutCounters { kind, amount } => GameEvent::AddCounters {
                    target: CounterTarget::Object(object),
                    kind: kind.clone(),
                    amount: i64::try_from(*amount).map_err(|_| PayError::Unpayable)?,
                },
                CostAction::RemoveCounters { kind, amount } => GameEvent::RemoveCounters {
                    target: CounterTarget::Object(object),
                    kind: kind.clone(),
                    amount: i64::try_from(*amount).map_err(|_| PayError::Unpayable)?,
                },
                CostAction::Behold { exile } => {
                    if self
                        .zones
                        .object(object)
                        .is_some_and(|o| matches!(o.zone, ZoneId::Hand(_)))
                    {
                        self.play
                            .knowledge
                            .reveal_to_all(&self.zones, object)
                            .map_err(|_| PayError::Unpayable)?;
                        self.publish(Domain::CardRevealed { object });
                    }
                    if !*exile {
                        continue;
                    }
                    movement(ZoneKind::Exile, ZoneChangeCause::Exile)
                }
                CostAction::Reveal => {
                    self.play
                        .knowledge
                        .reveal_to_all(&self.zones, object)
                        .map_err(|_| PayError::Unpayable)?;
                    self.publish(Domain::CardRevealed { object });
                    continue;
                }
            });
        }
        Ok(batch)
    }
}

/// REQ-API-002. The live World adapter reports the same output and snow status that
/// activation supplies, without tapping the real permanent during preview.
#[cfg(test)]
#[test]
fn req_api_002_host_mana_preview_matches_activation() {
    use crate::mana::{ManaType, preview_auto_tap_on};
    let (mut world, id) = super::host_tests::world(1, 0);
    let p = PlayerId::new(1);
    let card = world.zones.object(id).unwrap().card;
    let face = &mut std::sync::Arc::make_mut(&mut world.defs)
        .get_mut(&card)
        .unwrap()
        .faces[0];
    face.card_types = vec!["Land".into()];
    face.subtypes = vec!["Forest".into()];
    face.supertypes = vec!["Snow".into()];
    let cost = ManaComponent {
        snow: 1,
        ..ManaComponent::default()
    };
    assert!(preview_auto_tap_on(&world, p, (id, &cost), 1).is_empty());
    world.permanents.set_tapped(id, false).unwrap();
    let choices = preview_auto_tap_on(&world, p, (id, &cost), 1);
    assert_eq!(choices.len(), 1);
    assert_eq!(
        choices[0].produced,
        vec![ManaUnit::new(ManaType::Green, id).snow()]
    );
    assert!(!world.permanents.get(id).unwrap().status().tapped);
    let name = &choices[0].activations[0].ability_id;
    assert!(
        world
            .activate_mana_ability_with_output(p, id, name, 1)
            .is_err()
    );
    world
        .activate_mana_ability_with_output(p, id, name, 0)
        .unwrap();
    assert_eq!(world.mana_pool(p).units(), choices[0].produced);
}

#[cfg(test)]
mod keyword_tests {
    use super::*;
    use crate::resolve::ResolveState;
    use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
    use fineprint_dsl::effect::Instruction;
    fn setup(keyword_id: &str) -> (World, ObjectId) {
        let (mut w, id) = super::super::host_tests::world(2, 0);
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        let mut keyword = KeywordInstanceAST::new(AbilityBase::new("a0"), keyword_id);
        let mut params = BTreeMap::from([(
            "cost".into(),
            serde_json::json!([{"cost":"PAY_MANA","mana":"{1}"}]),
        )]);
        if keyword_id == "IMPENDING" {
            params.insert("n".into(), serde_json::json!(2));
        }
        if keyword_id == "GIFT" {
            params = BTreeMap::from([("kind".into(), serde_json::json!("CARD"))]);
            f.card_types = vec!["Instant".into()];
        }
        keyword.params = Some(params);
        f.abilities = vec![AbilityAST::Keyword(keyword)];
        (w, id)
    }
    fn req(id: ObjectId, mode: &str) -> CastRequest {
        CastRequest {
            caster: PlayerId::new(1),
            object: id,
            kind: CastKind::Spell {
                cast_mode: mode.into(),
                face_index: 0,
            },
        }
    }
    /// REQ-DSL-014. CR 702.33f.
    #[test]
    fn req_cast_001_req_core_007_per_instance_history() {
        let (mut w, id) = setup("KICKER");
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        let AbilityAST::Keyword(mut other) = f.abilities[0].clone() else {
            unreachable!()
        };
        other.base.ability_id = "a1".into();
        f.abilities.push(AbilityAST::Keyword(other));
        let request = req(id, "NORMAL");
        let mut prop = Proposal::default();
        prop.costs.additional = vec![0, 1];
        let h = w.base_history(&request, id, &prop);
        assert_eq!(keywords::paid_times(&h, "kicker"), 2);
        assert_eq!(w.additional_cost_bases(&request, id, &prop).len(), 2);
        w.memories.get_mut_or_default(id).set_spell_history(h);
        assert_eq!(
            eval_value(
                &w,
                &context(request.caster, id),
                &ValueExpressionAST::Memory("costPaid.kicker".into())
            ),
            Ok(2)
        );
    }
    /// CR 702.56b, 702.78b. Only a paid keyword instance may see
    /// its own count even if the card has the same keyword twice.
    /// REQ-DSL-014. CR 702.56b, 702.78b.
    #[test]
    fn req_dsl_014_instance_replicate_conspire() {
        let mana = Some(BTreeMap::from([(
            "cost".into(),
            serde_json::json!({"cost":"PAY_MANA","mana":"{1}"}),
        )]));
        for (name, params, slots) in [
            ("REPLICATE", mana, vec![1, 3, 5]),
            ("CONSPIRE", None, vec![1]),
        ] {
            let (mut w, id) = setup(name);
            let card = w.zones.object(id).unwrap().card;
            let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            f.abilities = ["a0", "a1"]
                .into_iter()
                .map(|label| {
                    let mut k = KeywordInstanceAST::new(AbilityBase::new(label), name);
                    k.params = params.clone();
                    AbilityAST::Keyword(k)
                })
                .collect();
            let req = req(id, "NORMAL");
            for _ in 0..3 {
                w.mana_pool_mut(req.caster)
                    .add(ManaUnit::new(crate::mana::ManaType::Colorless, id));
            }
            let mut proposal = Proposal::default();
            proposal.costs.additional = slots;
            let count = proposal.costs.additional.len();
            assert_eq!(w.keyword_cost_spec(&req).additional_costs.len(), 2 * count);
            assert_eq!(w.additional_cost_bases(&req, id, &proposal).len(), count);
            w.mana_pool_mut(req.caster).empty();
            let h = w.base_history(&req, id, &proposal);
            let key = name.to_ascii_lowercase();
            assert_eq!(keywords::paid_times(&h, &key), count as u64);
            assert_eq!(keywords::paid_times(&h, &format!("{key}@a0.k0")), 0);
            assert_eq!(
                keywords::paid_times(&h, &format!("{key}@a1.k0")),
                count as u64
            );
        }
    }
    /// REQ-DSL-014. The discard cannot be declined, paid twice or
    /// applied to the ordinary cast from hand.
    /// REQ-DSL-014. CR 702.133a.
    #[test]
    fn req_dsl_014_action_jump_start_cost() {
        let (mut w, id) = setup("JUMP_START");
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        let AbilityAST::Keyword(k) = &mut f.abilities[0] else {
            unreachable!()
        };
        k.params = None;
        for mode in ["NORMAL", "JUMP_START"] {
            let request = req(id, mode);
            assert!(w.keyword_cost_spec(&request).additional_costs.is_empty());
            let nodes = w.cost_nodes(&request, None);
            assert!(matches!(nodes.first(), Some(CostAST::PayMana { .. })));
            assert_eq!(
                nodes
                    .iter()
                    .filter(|c| matches!(c, CostAST::Discard { .. }))
                    .count(),
                usize::from(mode == "JUMP_START")
            );
            let h = w.base_history(&request, id, &Proposal::default());
            assert_eq!(
                keywords::was_cast_with(&h, "jump_start"),
                mode == "JUMP_START"
            );
        }
    }
    /// REQ-DSL-014. CR 702.109a.
    #[test]
    fn req_cast_001_alternative_cost_per_instance() {
        let (mut w, id) = setup("DASH");
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        let AbilityAST::Keyword(mut other) = f.abilities[0].clone() else {
            unreachable!()
        };
        other.base.ability_id = "a1".into();
        other.params.as_mut().unwrap().insert(
            "cost".into(),
            serde_json::json!([{"cost":"PAY_MANA","mana":"{0}"}]),
        );
        f.abilities.push(AbilityAST::Keyword(other));
        let request = req(id, "DASH");
        assert!(w.affordable(&request));
        let mut proposal = Proposal::default();
        for (index, generic) in [(0, 1), (1, 0)] {
            proposal.costs.alternative = Some(index);
            let ManaPart::Payable(cost) = w.cost_basis(&request, id, &proposal).mana else {
                unreachable!()
            };
            assert_eq!(cost.generic, generic);
            let history = w.base_history(&request, id, &proposal);
            assert!(history.costs_paid.contains(&format!("alternative.{index}")));
        }
    }
    /// REQ-DSL-014. CR 702.109a, 702.152a, 702.185a.
    #[test]
    fn req_cast_002_req_dsl_014_delayed_at_entry() {
        for name in ["DASH", "BLITZ", "WARP"] {
            let (mut w, id) = setup(name);
            let mut h = SpellHistory::default();
            keywords::record_spell_history(&mut h, Some(name), &[]);
            let p = PlayerId::new(1);
            w.cost_entry(
                &mut ChoiceContext::auto_default(),
                id,
                p,
                &h,
                BTreeMap::new(),
            )
            .unwrap();
            assert!(w.play.delayed_costs.contains_key(&id));
            assert!(w.play.waiting.is_empty());
            w.phase_triggers(fineprint_dsl::ability::StepId::End);
            assert_eq!(w.play.waiting.len(), 1);
            assert!(w.play.delayed_costs.is_empty());
        }
    }
    /// REQ-DSL-014. CR 702.174a.
    #[test]
    fn req_cast_002_gift_bound_before_resolution() {
        let (mut w, id) = setup("GIFT");
        let request = req(id, "NORMAL");
        let stack = w.put_on_stack(&request);
        w.memories
            .get_mut_or_default(stack)
            .set_choice("gift", crate::memory::ChoiceValue::Player(PlayerId::new(2)));
        w.finish_entry(&request, stack, &Proposal::default())
            .unwrap();
        assert!(matches!(
            w.stack_entry(stack).unwrap().instructions.first(),
            Some(Instruction::Draw { .. })
        ));
    }
    /// REQ-DSL-014. CR 702.176a.
    #[test]
    fn req_cast_002_req_layer_001_impending() {
        let (mut w, id) = setup("IMPENDING");
        let mut h = SpellHistory::default();
        keywords::record_spell_history(&mut h, Some("IMPENDING"), &[]);
        let counters = w.cost_entry_counters(id, PlayerId::new(1), &h).unwrap();
        w.cost_entry(
            &mut ChoiceContext::auto_default(),
            id,
            PlayerId::new(1),
            &h,
            counters,
        )
        .unwrap();
        assert_eq!(w.events.markers().counter(id, "time"), 2);
        assert!(
            !w.object(id)
                .unwrap()
                .characteristics
                .card_types
                .contains("Creature")
        );
        w.execute_one(GameEvent::RemoveCounters {
            target: CounterTarget::Object(id),
            kind: "time".into(),
            amount: 2,
        })
        .unwrap();
        assert!(!w.play.cost_layers.contains_key(&id));
    }
}

#[cfg(test)]
mod own_symbol_tests {
    use super::*;
    use crate::choice::ChoiceResponse;
    use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
    use crate::txn::Transactional;
    use fineprint_base::ids::EffectId;
    use serde_json::{Value, json};

    /// REQ-CAST-001, REQ-DSL-007, CR 118.3, 118.11, 734.1: a replacement that removes the source
    /// when its {T} is paid early makes the cost unpayable. Nothing happens to an object that is
    /// gone, the activation is reversed without an error, and no symbol tracking is left. (No
    /// printed or injected replacement can do this, so the effect is registered directly.)
    #[test]
    fn req_cast_001_source_removed_by_its_early_tap() {
        let p = PlayerId::new(1);
        let me = json!({"ref":"SELF"});
        let one = json!({"LITERAL":1});
        let here =
            json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
        let sacrifice = json!({"cost":"SACRIFICE","selector":me,"count":one});
        let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":here,
            "minTotalMV":one});
        let (tap, untap) = (json!({"cost":"TAP_SOURCE"}), json!({"cost":"UNTAP_SOURCE"}));
        let shapes: Vec<Value> = [sacrifice, exile]
            .iter()
            .flat_map(|moving| {
                [
                    json!([moving, tap]),
                    json!([moving, tap, untap]),
                    json!([{"cost":"COMPOSITE","costs":[moving, tap]}]),
                ]
            })
            .collect();
        for cost in shapes {
            for removed in [false, true] {
                let (mut w, id) = super::super::host_tests::world(2, 0);
                let card = w.zones.object(id).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
                face.card_types = vec!["Artifact".into()];
                face.abilities = serde_json::from_value(json!([{"kind":"ACTIVATED",
                    "abilityId":"go","cost":cost,"effect":[]}]))
                .unwrap();
                w.permanents.set_tapped(id, false).unwrap();
                if removed {
                    let matcher = EventMatcher::new(BusEventKind::Tap);
                    let instead = Action::Instead(vec![GameEvent::ZoneChange {
                        object: id,
                        request: MoveRequest::new(ZoneKind::Hand),
                        cause: ZoneChangeCause::Other,
                    }]);
                    let effect = ReplacementEffect::new(EffectId::new(900), matcher, instead);
                    w.replacements.add(effect).unwrap();
                }
                let before = w.state_hash();
                let go = ChoiceResponse::Activate {
                    object: id,
                    ability_id: "go".into(),
                };
                w.perform(p, &go, &mut ChoiceContext::auto_default())
                    .unwrap_or_else(|e| panic!("{cost}: {e:?}"));
                assert_eq!(w.play.reversed, removed, "{cost}");
                assert!(w.play.error.is_none() && w.play.own_symbols.is_none());
                assert_eq!(w.permanents.get(id).is_some(), removed, "{cost}");
                assert_eq!(w.state_hash() == before, removed, "{cost}");
            }
        }
    }

    /// A world with P1's untapped artifact, and that artifact.
    fn artifact() -> (World, ObjectId) {
        let (mut w, id) = super::super::host_tests::world(3, 0);
        let card = w.zones.object(id).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].card_types =
            vec!["Artifact".into()];
        w.permanents.set_tapped(id, false).unwrap();
        (w, id)
    }
    /// P1 pays one item with the default answers.
    fn pay_item(w: &mut World, id: ObjectId, item: Value) -> ManaActivation {
        let item: CostAST = serde_json::from_value(item).unwrap();
        w.pay_cost_item_with_choices(
            &mut ChoiceContext::auto_default(),
            PlayerId::new(1),
            id,
            &item,
        )
        .expect("no question")
        .expect("paid")
    }

    /// REQ-CAST-001, REQ-CORE-001, CR 613.1, 601.2h: which static abilities let the search for
    /// payable picks work on one look at the board: those that change others by a fixed amount for
    /// as long as their source stays. With any other the answer is that anything may change.
    #[test]
    fn req_cast_001_static_abilities_that_only_end_when_their_source_leaves() {
        let p = PlayerId::new(1);
        let creatures = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
        let count = json!({"COUNT":creatures});
        let boost = |affected: &Value, power: &Value, toughness: &Value| {
            json!({"kind":"STATIC","abilityId":"b","effects":[{"type":"CHAR","layer":"7c",
                "affected":affected,
                "modification":{"op":"MODIFY_PT","power":power,"toughness":toughness}}]})
        };
        let (one, me) = (json!(1), json!({"ref":"SELF"}));
        let plain = boost(&creatures, &one, &one);
        let with = |key: &str, value: Value| {
            let mut ability = plain.clone();
            ability[key] = value;
            ability
        };
        let truth = json!({"pred":"COMPARE","cmp":"GE","lhs":{"LITERAL":1},"rhs":{"LITERAL":1}});
        let flying = json!({"kind":"KEYWORD","abilityId":"k","keyword":"FLYING"});
        let mut sometimes = flying.clone();
        sometimes["condition"] = truth.clone();
        let mut gives = plain.clone();
        gives["effects"][0]["layer"] = json!("6");
        gives["effects"][0]["modification"] = json!({"op":"ADD_KEYWORD","keyword":"FLYING"});
        let untapped = json!({"zones":["BATTLEFIELD"],"pred":"UNTAPPED"});
        let large = json!({"zones":["BATTLEFIELD"],"pred":"POWER","cmp":"GE","value":count});
        let mut extra = plain.clone();
        extra["effects"][0]["modification"]["amount"] = json!(1);
        let same = {
            let mut ability = plain.clone();
            let mut second = ability["effects"][0].clone();
            second["affected"] = json!({"sameAsLayer":"7b"});
            ability["effects"][0]["layer"] = json!("7b");
            ability["effects"][0]["modification"]["op"] = json!("SET_BASE_PT");
            ability["effects"] = json!([ability["effects"][0], second]);
            ability
        };
        let host = json!({"ref":"EQUIPPED"});
        let other = json!({"ref":"CONTROLLER"});
        // The ability, and whether its source is a mover up to the last layer; `None`: anything
        // may change.
        for (ability, want) in [
            (plain.clone(), Some(true)),
            (boost(&me, &one, &one), Some(true)),
            (boost(&host, &json!({"LITERAL":2}), &one), Some(true)),
            (with("functionsIn", json!(["BATTLEFIELD"])), Some(true)),
            (flying, Some(false)),
            (with("functionsIn", json!(["GRAVEYARD"])), None),
            (
                with("functionsIn", json!(["BATTLEFIELD", "GRAVEYARD"])),
                None,
            ),
            (with("condition", truth), None),
            (sometimes, None),
            (gives, None),
            (same, None),
            (extra, None),
            (boost(&other, &one, &one), None),
            (boost(&untapped, &one, &one), None),
            (boost(&large, &one, &one), None),
            (boost(&creatures, &count, &one), None),
            (boost(&creatures, &one, &count), None),
        ] {
            let (mut w, id) = artifact();
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.abilities = vec![serde_json::from_value(ability.clone()).unwrap()];
            let got = w.permanents_that_change_others(p, Layer::L7d);
            let mover = got.as_ref().map(|ids| ids.contains(&id));
            assert_eq!(mover, want, "{ability}");
            // Which types an object has is decided before.
            if want == Some(true) {
                let early = w.permanents_that_change_others(p, Layer::L4);
                assert_eq!(early.map(|ids| ids.contains(&id)), Some(false), "{ability}");
            }
        }
    }

    /// REQ-CAST-001, REQ-LAYER-001, CR 613.7a, 601.2h: of the effects in force, one of a resolved
    /// spell stays whoever leaves. One of a static ability is known only if it is printed on a
    /// permanent that the search takes for a mover.
    #[test]
    fn req_cast_001_effects_in_force_during_a_payment() {
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        let p = PlayerId::new(1);
        let boost = json!({"kind":"STATIC","abilityId":"b","effects":[{"type":"CHAR",
            "layer":"7c","affected":{"ref":"SELF"},
            "modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]});
        for (printed, granted, top, known) in [
            (true, None, Layer::L7c, true),
            (false, None, Layer::L7c, false),
            (true, Some(false), Layer::L7c, true),
            (true, Some(true), Layer::L7c, false),
            (true, Some(true), Layer::L7b, true),
        ] {
            let (mut w, id) = artifact();
            let card = w.zones.object(id).unwrap().card;
            let ability: AbilityAST = serde_json::from_value(boost.clone()).unwrap();
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.abilities = printed.then(|| ability.clone()).into_iter().collect();
            let timestamp = w.game.issue_timestamp().unwrap();
            let origin = match granted {
                None => EffectOrigin::Static { granted_at: None },
                Some(false) => EffectOrigin::Resolved,
                Some(true) => EffectOrigin::Static {
                    granted_at: Some(timestamp),
                },
            };
            let link = (origin != EffectOrigin::Resolved)
                .then(|| crate::state::GeneratingAbility::new(id, ability));
            let effect = ContinuousEffect {
                source: Some(id),
                controller: p,
                timestamp,
                layer: Layer::L7c,
                is_cda: false,
                origin,
                affected: Affected::Objects([id].into()),
                modification: LayerModification::ModifyPt {
                    power: 1,
                    toughness: 1,
                },
            };
            w.game.register_effect(effect, link).unwrap();
            let movers = w.permanents_that_change_others(p, top);
            assert_eq!(movers.is_some(), known, "{printed} {granted:?} {top:?}");
        }
    }

    /// REQ-CAST-001, CR 118.11, 614.6: an effect registered for a move, a tap or an untap may keep
    /// what a cost moves or changes; one for another event doesn't.
    #[test]
    fn req_cast_001_registered_replacements_of_a_payment() {
        for (kind, want) in [
            (BusEventKind::ZoneChange, true),
            (BusEventKind::Tap, true),
            (BusEventKind::Untap, true),
            (BusEventKind::Draw, false),
        ] {
            let (mut w, _) = artifact();
            assert!(!w.cost_effects_may_be_replaced());
            let instead = Action::Instead(vec![]);
            let matcher = EventMatcher::new(kind);
            let effect = ReplacementEffect::new(EffectId::new(900), matcher, instead);
            w.replacements.add(effect).unwrap();
            assert_eq!(w.cost_effects_may_be_replaced(), want, "{kind:?}");
        }
    }

    /// REQ-DSL-007, REQ-DSL-014, CR 702.184a: only a permanent tapped for the cost is remembered
    /// as "that creature", not one that is sacrificed for it.
    #[test]
    fn req_dsl_007_only_a_tap_is_remembered_as_tapped() {
        let here =
            json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
        for (kind, remembered) in [("SACRIFICE", false), ("TAP_OBJECTS", true)] {
            let (mut w, id) = artifact();
            pay_item(
                &mut w,
                id,
                json!({"cost":kind,"selector":here,"count":{"LITERAL":1}}),
            );
            let memory = w.memories.get(id).and_then(|m| m.choice("cost.tapped"));
            assert_eq!(memory.is_some(), remembered, "{kind}");
        }
    }

    /// REQ-CAST-001, REQ-DSL-007, CR 734.1: cards exiled from a library for a cost are reported,
    /// so that this is not reversed: for a number of cards and for a total mana value.
    #[test]
    fn req_cast_001_a_payment_from_the_library_is_reported() {
        let library = |amount: &str| {
            json!({"cost":"EXILE_FROM_ZONE","zone":"LIBRARY","selector":{"zones":["LIBRARY"]},
                amount:{"LITERAL":1}})
        };
        for (item, touches) in [
            (library("count"), true),
            (library("minTotalMV"), true),
            (
                json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}),
                false,
            ),
        ] {
            let (mut w, id) = artifact();
            let cards = w.library(PlayerId::new(1)).len();
            let paid = pay_item(&mut w, id, item.clone());
            assert_eq!(paid.library_touching, touches, "{item}");
            assert_eq!(w.library(PlayerId::new(1)).len() < cards, touches, "{item}");
        }
    }
}

#[cfg(test)]
mod printed_cost_tests {
    use super::*;
    use serde_json::{Value, json};
    const PLAYER: PlayerId = PlayerId::new(1);

    fn setup(outputs: &[Value]) -> (World, ObjectId) {
        let (mut w, id) = super::super::host_tests::world(1, 0);
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        f.card_types = vec!["Artifact".into()];
        f.subtypes.clear();
        let effects=outputs.iter().map(|params|json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params})).collect::<Vec<_>>();
        f.abilities = vec![
            serde_json::from_value(json!({
                "kind":"ACTIVATED","abilityId":"pay","isManaAbility":true,
                "cost":[{"cost":"TAP_SOURCE"}],"effect":effects
            }))
            .unwrap(),
        ];
        w.permanents.set_tapped(id, false).unwrap();
        (w, id)
    }

    /// REQ-CORE-001, REQ-LAYER-003. CR 302.6, 602.5a, 609.4.
    #[test]
    fn req_layer_003_activation_as_though_haste_only() {
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Creature".into()];
        face.power = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(1));
        face.toughness = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(1));
        w.play.turns.insert(
            PLAYER,
            w.permanents.get(id).unwrap().controlled_since_turn(),
        );
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities.push(
            serde_json::from_value(json!({"kind":"STATIC","abilityId":"test.activation",
                "effects":[{"type":"RULE","kind":"TIMING_PERMISSION","action":"ACTIVATION_HASTE",
                    "players":{"ref":"CONTROLLER"},"objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}]})).unwrap());
        w.play.rules = w.live_rules().unwrap();
        assert!(!w.has_live_haste(id));
        assert!(w.activation_haste(PLAYER, id));
        assert!(!w.available_mana_abilities(PLAYER).is_empty());
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
            .abilities
            .pop();
        w.play.rules = w.live_rules().unwrap();
        assert!(w.available_mana_abilities(PLAYER).is_empty());
    }

    /// REQ-CORE-001. CR 107.5–6, 602.5, 605.3. The presence of an
    /// explicit tap symbol is independent of the mana-ability exemption.
    #[test]
    fn req_core_001_tap_symbol_activation_filter() {
        use crate::actions::{ActionHost, activation_prohibition};
        for (except, expected) in [(true, true), (false, false)] {
            let (mut w, id) = setup(&[json!({"mana":"{U}"})]);
            let card = w.zones.object(id).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities.push(
                serde_json::from_value(json!({"kind":"STATIC","abilityId":"test.tapfilter",
                "effects":[{"type":"RULE","kind":"PROHIBITION","action":"ACTIVATE","objects":{"ref":"SELF"},
                    "tapSymbolOnly":true,"exceptManaAbilities":except}]})).unwrap());
            w.play.rules = w.live_rules().unwrap();
            assert_eq!(!w.available_mana_abilities(PLAYER).is_empty(), expected);
            let blocked = |tap| {
                activation_prohibition(
                    &w.play.rules,
                    PLAYER,
                    Zone::Battlefield,
                    id,
                    false,
                    |_| false,
                    || tap,
                    |_| true,
                )
                .is_some()
            };
            assert!(blocked(true));
            assert!(!blocked(false));
            let candidate = w
                .ability_candidates(PLAYER)
                .into_iter()
                .find(|c| c.ability_id == "pay")
                .unwrap();
            assert!(w.activation_has_tap(&candidate));
            let abilities =
                &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities;
            let AbilityAST::Activated(a) = &mut abilities[0] else {
                unreachable!()
            };
            a.cost = vec![CostAST::UntapSource];
            assert!(!w.activation_has_tap(&candidate));
        }
    }

    /// REQ-CAST-001, REQ-ING-009. CR 601.2h, 605.3b, 701.61a.
    /// Choose the payment first, then the distinct objects it consumes.
    #[test]
    fn forage_mana_cost_preserves_the_method_and_set_choices() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, id) = super::super::host_tests::world(4, 0);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Artifact".into()];
        face.subtypes.clear();
        face.abilities=serde_json::from_value(json!([{"kind":"ACTIVATED","abilityId":"feed","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"},{"cost":"FORAGE"}],
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}"}}]}])).unwrap();
        w.permanents.set_tapped(id, false).unwrap();
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        assert!(w.activate_mana_ability(PLAYER, id, "feed").is_err());
        assert!(!w.permanents.get(id).unwrap().status().tapped);
        for object in w.zones.contents(ZoneId::Library(PLAYER)) {
            w.move_card(object, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
        }
        let ids = w.zones.contents(ZoneId::Graveyard(PLAYER));
        assert_eq!(w.available_mana_abilities(PLAYER), [(id, "feed".into())]);
        assert!(w.mana_sources(PLAYER).is_empty());
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.activate_mana_atomically(c, PLAYER, id, "feed", None)?
                .unwrap();
            Ok::<(), Interrupt>(())
        };
        let only = ChoiceSession::start(w.clone(), run).unwrap();
        assert!(
            matches!(&only.pending().unwrap().default_on_timeout, ChoiceResponse::SubmitObjectSelection{objects} if objects.len()==3)
        );
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].subtypes = vec!["Food".into()];
        for method in [0, 1] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let q = session.pending().unwrap().request_id;
            assert!(
                session
                    .submit(q, ChoiceResponse::SelectModes { modes: vec![2] })
                    .is_err()
            );
            session
                .submit(
                    q,
                    ChoiceResponse::SelectModes {
                        modes: vec![method],
                    },
                )
                .unwrap();
            if method == 0 {
                let q = session.pending().unwrap().request_id;
                assert!(
                    session
                        .submit(
                            q,
                            ChoiceResponse::SubmitObjectSelection {
                                objects: vec![ids[1]; 3]
                            }
                        )
                        .is_err()
                );
                session
                    .submit(
                        q,
                        ChoiceResponse::SubmitObjectSelection {
                            objects: ids[1..].to_vec(),
                        },
                    )
                    .unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("unfinished")
            };
            assert_eq!(state.mana_pool(PLAYER).len(), 1);
            if method == 0 {
                assert_eq!(state.zones.contents(ZoneId::Graveyard(PLAYER)), [ids[0]]);
                assert_eq!(state.zones.contents(ZoneId::Exile).len(), 3);
                assert!(state.permanents.get(id).unwrap().status().tapped);
            } else {
                assert_eq!(state.zones.contents(ZoneId::Graveyard(PLAYER)).len(), 5);
                assert!(state.zones.contents(ZoneId::Exile).is_empty());
                assert!(state.permanents.get(id).is_none());
            }
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(replay.state_hash(), session.state_hash());
        }
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 701.59a–b. The same
    /// feasibility check and payment are used for keyword costs.
    #[test]
    fn evidence_payment_is_a_single_batch_from_the_payers_graveyard() {
        use crate::choice::{ChoiceResponse, ChoiceSession, Status};
        let (mut w, source) = super::super::host_tests::world(2, 2);
        let cost = CostAST::CollectEvidence {
            n: ValueExpressionAST::Literal(3),
        };
        for object in w.zones.contents(ZoneId::Hand(PLAYER)) {
            assert!(w.pay_cost_item(PLAYER, source, &cost).is_err());
            assert!(w.zones.contents(ZoneId::Exile).is_empty());
            w.execute_one(GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Other,
            })
            .unwrap();
        }
        let ids = w.zones.contents(ZoneId::Graveyard(PLAYER));
        let mut preview = w.clone();
        preview.pay_cost_item(PLAYER, source, &cost).unwrap();
        let mut session =
            ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.pay_cost_item_with_choices(c, PLAYER, source, &cost)?
                    .unwrap();
                Ok::<(), Interrupt>(())
            })
            .unwrap();
        let request = session.pending().unwrap();
        session
            .submit(
                request.request_id,
                ChoiceResponse::SubmitObjectSelection {
                    objects: vec![ids[1]],
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("the last card is mandatory")
        };
        assert_eq!(state.zones.contents(ZoneId::Exile).len(), 2);
        assert_eq!(
            state.zones.contents(ZoneId::Exile),
            preview.zones.contents(ZoneId::Exile)
        );
        assert!(state.zones.contents(ZoneId::Graveyard(PLAYER)).is_empty());
    }

    /// REQ-CAST-001, REQ-CAST-002, REQ-CORE-004. CR 701.20. A
    /// reveal never moves its cards or discloses the unchosen cards.
    #[test]
    fn multiple_reveal_payments_select_distinct_hand_cards_once() {
        use crate::choice::{ChoiceSession, Status};
        let hand = json!({"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
        let cost = |count: Value| {
            serde_json::from_value::<CostAST>(
                json!({"cost":"REVEAL","selector":hand,"count":count}),
            )
            .unwrap()
        };
        let all = cost(json!({"COUNT":hand}));
        let opponent = PlayerId::new(2);
        for size in [0, 3] {
            let (mut world, source) = super::super::host_tests::world(1, size);
            let before = world.zones.contents(ZoneId::Hand(PLAYER));
            world
                .pay_cost_item_with_choices(
                    &mut ChoiceContext::auto_default(),
                    PLAYER,
                    source,
                    &all,
                )
                .unwrap()
                .unwrap();
            assert_eq!(before, world.zones.contents(ZoneId::Hand(PLAYER)));
            for id in before {
                assert!(
                    world
                        .play
                        .knowledge
                        .known_to(&world.zones, id)
                        .unwrap()
                        .contains(&opponent)
                );
            }
        }
        let (mut w, source) = super::super::host_tests::world(1, 3);
        let cards = w.zones.contents(ZoneId::Hand(PLAYER));
        let too_many = cost(json!({"LITERAL":4}));
        assert!(
            w.pay_cost_item_with_choices(
                &mut ChoiceContext::auto_default(),
                PLAYER,
                source,
                &too_many
            )
            .unwrap()
            .is_err()
        );
        let item = cost(json!({"LITERAL":2}));
        let run = |w: &mut World, ctx: &mut ChoiceContext<'_>| {
            w.pay_cost_item_with_choices(ctx, PLAYER, source, &item)?
                .unwrap();
            Ok(())
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let req = session.pending().unwrap();
        assert!(req.hidden);
        assert_eq!((req.min, req.max), (2, 2));
        let id = req.request_id;
        assert!(
            session
                .submit(
                    id,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: vec![cards[0], cards[0]]
                    }
                )
                .is_err()
        );
        session
            .submit(
                id,
                ChoiceResponse::SubmitObjectSelection {
                    objects: vec![cards[0], cards[2]],
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("not a single reveal")
        };
        assert_eq!(state.zones.contents(ZoneId::Hand(PLAYER)), cards);
        for card in &cards {
            assert_eq!(
                state
                    .play
                    .knowledge
                    .known_to(&state.zones, *card)
                    .unwrap()
                    .contains(&opponent),
                *card != cards[1]
            );
        }
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }

    /// REQ-CAST-001, REQ-ING-006. CR 701.9. All current hand cards
    /// are discarded together, and the same cost works on an empty hand.
    #[test]
    fn discard_hand_cost_includes_empty_hands() {
        for hand_size in [0, 3] {
            let (mut w, id) = super::super::host_tests::world(1, hand_size);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec!["Artifact".into()];
            face.subtypes.clear();
            let hand = json!({"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
            face.abilities=serde_json::from_value(json!([{
                "kind":"ACTIVATED","abilityId":"clear","isManaAbility":true,
                "cost":[{"cost":"TAP_SOURCE"},{"cost":"DISCARD","selector":hand,"count":{"COUNT":hand}}],
                "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{R}"}}]
            }])).unwrap();
            w.permanents.set_tapped(id, false).unwrap();
            w.activate_mana_ability(PLAYER, id, "clear").unwrap();
            assert_eq!(
                w.zones.contents(ZoneId::Graveyard(PLAYER)).len(),
                hand_size as usize
            );
            assert!(w.zones.contents(ZoneId::Hand(PLAYER)).is_empty());
            assert_eq!(w.mana_pool(PLAYER).len(), 1);
        }
    }

    /// REQ-ING-008, REQ-CAST-001. CR 601.2h, 605.3b, 701.9.
    /// A priority-only mana ability can require both discarding the hand and
    /// sacrificing its tapped source. Its color choice survives both costs.
    #[test]
    fn discard_hand_then_sacrifice_for_chosen_mana() {
        use crate::choice::{ChoiceSession, Status};
        use crate::mana::ManaType;
        for hand_size in [0, 3] {
            let (mut w, id) = super::super::host_tests::world(1, hand_size);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec!["Artifact".into()];
            face.subtypes.clear();
            let hand = json!({"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
            let mode = |color: &str| {
                let unit = json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"chosenColor":color}});
                json!({"id":color,"effect":[unit,unit]})
            };
            face.abilities=serde_json::from_value(json!([{
                "kind":"ACTIVATED","abilityId":"clear","isManaAbility":true,"timing":"INSTANT",
                "cost":[{"cost":"TAP_SOURCE"},{"cost":"DISCARD","selector":hand,"count":{"COUNT":hand}},
                    {"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}],
                "effect":[{"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,
                    "modes":[mode("U"),mode("G")]}]
            }])).unwrap();
            let action = ChoiceResponse::Activate {
                object: id,
                ability_id: "clear".into(),
            };
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            w.begin_phase(Phase::PrecombatMain).unwrap();
            w.permanents.set_tapped(id, true).unwrap();
            assert!(!w.priority_actions(PLAYER).contains(&action));
            w.permanents.set_tapped(id, false).unwrap();
            assert!(w.priority_actions(PLAYER).contains(&action));
            assert!(w.mana_sources(PLAYER).is_empty());
            assert!(w.activate_mana_ability(PLAYER, id, "clear").is_err());
            assert_eq!(
                w.zones.contents(ZoneId::Hand(PLAYER)).len(),
                hand_size as usize
            );
            let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.perform(PLAYER, &action, c);
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            while let Some(request) = session.pending() {
                let mut answer = request.default_on_timeout.clone();
                if let ChoiceResponse::SelectModes { modes } = &mut answer {
                    *modes = vec![1];
                }
                session.submit(request.request_id, answer).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("expected completion")
            };
            assert_eq!(
                state.zones.contents(ZoneId::Graveyard(PLAYER)).len(),
                hand_size as usize + 1
            );
            assert!(state.zones.contents(ZoneId::Hand(PLAYER)).is_empty());
            assert!(state.permanents.get(id).is_none());
            assert_eq!(
                state.mana_pool(PLAYER).units(),
                vec![ManaUnit::new(ManaType::Green, id); 2]
            );
            assert!(state.play.stack.is_empty());
            let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
            assert_eq!(replay.state_hash(), session.state_hash());
        }
    }

    /// REQ-CAST-001, REQ-ING-008. CR 400.5, 601.2h. Order and
    /// owner both matter when exiling the top cards as a cost.
    #[test]
    fn ordered_library_exile_is_late_and_requires_all_the_cards() {
        let (mut w, source) = super::super::host_tests::world(3, 0);
        let player = PLAYER;
        let library = ZoneId::Library(player);
        let before = w.zones.contents(library);
        let peer = ZoneId::Library(PlayerId::new(2));
        let other = w.zones.contents(peer);
        let payment = |n| {
            serde_json::from_value::<CostAST>(json!({
            "cost":"EXILE_FROM_ZONE","zone":"LIBRARY","count":{"LITERAL":n},
            "selector":{"zones":["LIBRARY"],"count":{"LITERAL":n},"pred":"OWNED_BY","player":{"ref":"CONTROLLER"},
                        "ordering":{"by":"ZONE_POSITION","direction":"ASC"}}
        })).unwrap()
        };
        assert!(cost_node_is_late(&payment(2)));
        let mut ctx = ChoiceContext::auto_default();
        assert!(
            w.pay_cost_item_with_choices(&mut ctx, player, source, &payment(4))
                .unwrap()
                .is_err()
        );
        assert_eq!(w.zones.contents(library), before);
        let paid = w
            .pay_cost_item_with_choices(&mut ctx, player, source, &payment(2))
            .unwrap()
            .unwrap();
        assert!(paid.library_touching);
        assert_eq!(w.zones.contents(library), before[2..]);
        assert_eq!(w.zones.contents(peer), other);
        assert_eq!(w.zones.contents(ZoneId::Exile).len(), 2);
    }

    /// REQ-CAST-001, REQ-ING-009. CR 118.3, 122.1. A chosen cost can
    /// use different kinds but may not overdraw a single kind.
    #[test]
    fn selected_counter_payment_chooses_kinds_before_production() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, id) = setup(&[json!({"mana":"{C}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost.push(
            serde_json::from_value(json!({"cost":"REMOVE_SELECTED_COUNTERS",
            "from":{"ref":"SELF"},"amount":{"LITERAL":3},"among":false}))
            .unwrap(),
        );
        for kind in ["charge", "coil"] {
            assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
            assert!(!w.permanents.get(id).unwrap().status().tapped);
            w.execute_one(GameEvent::AddCounters {
                target: CounterTarget::Object(id),
                kind: kind.into(),
                amount: 2,
            })
            .unwrap();
        }
        let mut preview = w.clone();
        preview.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(preview.mana_pool(PLAYER).len(), 1);
        let mut session =
            ChoiceSession::start(w, move |w: &mut World, ctx: &mut ChoiceContext<'_>| {
                w.activate_mana_atomically(ctx, PLAYER, id, "pay", None)?
                    .unwrap();
                Ok::<(), Interrupt>(())
            })
            .unwrap();
        let request = session.pending().unwrap();
        let request_id = request.request_id;
        let mut answer = request.default_on_timeout.clone();
        let ChoiceResponse::ConfigureCosts { symbol_options, .. } = &mut answer else {
            panic!("counter kind")
        };
        *symbol_options = vec![2];
        assert!(session.submit(request_id, answer.clone()).is_err());
        let ChoiceResponse::ConfigureCosts { symbol_options, .. } = &mut answer else {
            unreachable!()
        };
        *symbol_options = vec![1];
        session.submit(request_id, answer).unwrap();
        let request = session.pending().unwrap();
        let mut answer = request.default_on_timeout.clone();
        let ChoiceResponse::ConfigureCosts { x, .. } = &mut answer else {
            panic!("amount")
        };
        *x = Some(2);
        session.submit(request.request_id, answer).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("remaining charge is mandatory")
        };
        assert_eq!(state.events.markers().counter(id, "coil"), 0);
        assert_eq!(state.events.markers().counter(id, "charge"), 1);
        assert_eq!(state.mana_pool(PLAYER).len(), 1);
        assert!(state.permanents.get(id).unwrap().status().tapped);
    }

    /// REQ-CAST-001. CR 118.3, 122.1, 601.2h. Only an explicit
    /// distribution can combine insufficient individual permanents.
    #[test]
    fn distributed_counter_cost_needs_the_full_matching_total() {
        let (mut w, id) = super::super::host_tests::world(1, 1);
        let card = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let peer = w
            .move_card(
                card,
                ZoneKind::Battlefield,
                Some(PLAYER),
                ZoneChangeCause::Other,
            )
            .unwrap();
        for (object, kind) in [(id, "coil"), (peer, "coil"), (id, "charge")] {
            w.execute_one(GameEvent::AddCounters {
                target: CounterTarget::Object(object),
                kind: kind.into(),
                amount: 2,
            })
            .unwrap();
        }
        let cost = |among: bool, n: u64| {
            serde_json::from_value::<CostAST>(json!({
            "cost":"REMOVE_SELECTED_COUNTERS","from":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}},
            "among":among,"kind":"coil","amount":{"LITERAL":n},
        })).unwrap()
        };
        assert!(w.pay_cost_item(PLAYER, id, &cost(false, 3)).is_err());
        assert!(w.pay_cost_item(PLAYER, id, &cost(true, 5)).is_err());
        assert_eq!(w.events.markers().counter(id, "coil"), 2);
        assert_eq!(w.events.markers().counter(peer, "coil"), 2);
        w.pay_cost_item(PLAYER, id, &cost(true, 4)).unwrap();
        assert_eq!(w.events.markers().counter(id, "charge"), 2);
        for object in [id, peer] {
            assert_eq!(w.events.markers().counter(object, "coil"), 0);
        }
    }

    /// REQ-ING-009, REQ-CAST-002. CR 400.3, 401.4, 608.2b. Costs
    /// are paid even when the targeted card moves again before resolution.
    #[test]
    fn graveyard_activation_uses_the_target_owners_library() {
        let other = PlayerId::new(2);
        for (owner, position, leave) in [
            (PLAYER, "TOP", false),
            (other, "BOTTOM", false),
            (other, "TOP", true),
        ] {
            let (mut w, source) = super::super::host_tests::world(3, 0);
            let card = w.zones.object(source).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec!["Artifact".into()];
            face.subtypes.clear();
            let who = if owner == PLAYER {
                "CONTROLLER"
            } else {
                "EACH_OPPONENT"
            };
            face.abilities=serde_json::from_value(json!([{
                "kind":"ACTIVATED","abilityId":"move","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}],
                "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":{"ref":who}}}],
                "effect":[{"op":"MOVE","objects":{"ref":"TARGET","slot":0},"toZone":"LIBRARY","position":position}]
            }])).unwrap();
            let action = ChoiceResponse::Activate {
                object: source,
                ability_id: "move".into(),
            };
            assert!(!w.priority_actions(PLAYER).contains(&action));
            let library = ZoneId::Library(owner);
            let top = w.zones.contents(library)[0];
            let target_card = w.zones.object(top).unwrap().card;
            let target = w
                .move_card(top, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            assert!(w.priority_actions(PLAYER).contains(&action));
            let mut c = ChoiceContext::auto_default();
            w.perform(PLAYER, &action, &mut c).unwrap();
            assert_eq!(w.play.stack.len(), 1);
            assert_eq!(w.game.player(PLAYER).unwrap().life(), 18);
            if leave {
                w.move_card(target, ZoneKind::Exile, None, ZoneChangeCause::Other)
                    .unwrap();
            }
            w.resolve_top(&mut c).unwrap();
            assert_eq!(w.game.player(PLAYER).unwrap().life(), 18);
            let object = w.zones.object_of_card(target_card).unwrap();
            if leave {
                assert_eq!(w.zones.contents(ZoneId::Exile), [object]);
                assert_eq!(w.zones.contents(library).len(), 2);
            } else {
                assert_eq!(
                    w.zones.contents(library)[if position == "TOP" { 0 } else { 2 }],
                    object
                );
                assert_ne!(object, target);
            }
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 106.7, 605.3b.
    #[test]
    fn land_type_cycles_need_a_real_producer_but_ignore_cost_and_tap_status() {
        use crate::mana::ManaType;
        let (mut w, id) = super::super::host_tests::world(1, 1);
        let other = PlayerId::new(2);
        let peer = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let choose = |scope: &str, all: bool| {
            let modes=["W","U","B","R","G","C"].into_iter().take(if all{6}else{5}).map(|c| {
                let mut params=if c=="C" {json!({"mana":"{C}"})}else{json!({"chosenColor":c})};
                params["onlyProducedBy"]=json!(scope);
                json!({"id":c,"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params}]})
            }).collect::<Vec<_>>();
            json!({"kind":"ACTIVATED","abilityId":"reflect","cost":[{"cost":"TAP_SOURCE"}],"isManaAbility":true,
                "effect":[{"op":"CHOOSE_MODE","min":1,"max":1,"chooser":{"ref":"CONTROLLER"},"modes":modes}]})
        };
        let scope = "LAND_OPPONENT_CONTROLS";
        for (object, all) in [(id, false), (peer, true)] {
            let card = w.zones.object(object).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec!["Land".into()];
            face.subtypes.clear();
            face.abilities = serde_json::from_value(json!([choose(scope, all)])).unwrap();
        }
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
        w.permanents.set_tapped(id, false).unwrap();
        let peer = w
            .move_card(
                peer,
                ZoneKind::Battlefield,
                Some(other),
                ZoneChangeCause::Other,
            )
            .unwrap();
        assert_eq!(w.production(id, "reflect"), Some(vec![]));
        assert_eq!(w.production(peer, "reflect"), Some(vec![]));
        let action = ChoiceResponse::Activate {
            object: id,
            ability_id: "reflect".into(),
        };
        let mut ctx = ChoiceContext::auto_default();
        w.perform(PLAYER, &action, &mut ctx).unwrap();
        assert!(w.mana_pool(PLAYER).is_empty());
        assert!(w.permanents.get(id).unwrap().status().tapped);
        w.permanents.set_tapped(id, false).unwrap();
        let card = w.zones.object(peer).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities.push(serde_json::from_value(json!({
            "kind":"ACTIVATED","abilityId":"costly","isManaAbility":true,"cost":[
                {"cost":"TAP_SOURCE"},{"cost":"PAY_LIFE","amount":{"LITERAL":90}}],
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{C}{R}"}}]
        })).unwrap());
        w.permanents.set_tapped(peer, true).unwrap();
        assert!(!w.mana_abilities(other).iter().any(|(obj, _)| *obj == peer));
        assert_eq!(w.production(id, "reflect"), Some(vec![ManaType::Red]));
        let all: ActivatedAbilityAST = serde_json::from_value(choose(scope, true)).unwrap();
        let available = w.restricted_outputs(PLAYER, None, &all).unwrap();
        assert_eq!(
            available.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["R", "C"]
        );
        w.perform(PLAYER, &action, &mut ctx).unwrap();
        assert_eq!(
            w.mana_pool(PLAYER).units(),
            [ManaUnit::new(ManaType::Red, id)]
        );
        w.permanents.set_controller(peer, PLAYER, 1).unwrap();
        assert!(w.restricted_outputs(PLAYER, None, &all).unwrap().is_empty());
        for invalid in ["version", "id"] {
            let mut bad = choose(scope, true);
            bad["effect"][0]["modes"][1]["effect"][0][invalid] = if invalid == "version" {
                json!(9)
            } else {
                json!("unknown")
            };
            let malformed = serde_json::from_value(bad).unwrap();
            assert!(World::fixed_production(&malformed).is_err());
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 602.5d–e, 605.3a.
    #[test]
    fn explicit_priority_restrictions_apply_to_mana_during_payment() {
        use fineprint_dsl::ability::ActivationTiming;
        for timing in [ActivationTiming::Instant, ActivationTiming::Sorcery] {
            let (mut w, id) = setup(&[json!({"mana":"{R}"})]);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            let AbilityAST::Activated(a) = &mut face.abilities[0] else {
                unreachable!()
            };
            a.timing = Some(timing);
            let action = ChoiceResponse::Activate {
                object: id,
                ability_id: "pay".into(),
            };
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            w.begin_phase(Phase::Beginning).unwrap();
            assert_eq!(
                w.priority_actions(PLAYER).contains(&action),
                timing == ActivationTiming::Instant
            );
            w.begin_phase(Phase::PrecombatMain).unwrap();
            assert!(w.priority_actions(PLAYER).contains(&action));
            assert!(w.available_mana_abilities(PLAYER).is_empty());
            assert!(w.mana_sources(PLAYER).is_empty());
            assert!(w.available_pool(PLAYER, None).is_empty());
            assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
            assert!(!w.permanents.get(id).unwrap().status().tapped);
            w.perform(PLAYER, &action, &mut ChoiceContext::auto_default())
                .unwrap();
            assert!(w.permanents.get(id).unwrap().status().tapped);
            assert_eq!(w.mana_pool(PLAYER).len(), 1);
            assert!(w.play.stack.is_empty());
        }
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 601.2b,f-h, 602.2b. Both
    /// prices announce the same ability, sharing the tap and use limit.
    #[test]
    fn alternate_activation_prices_are_exclusive_and_replayable() {
        use crate::choice::{ChoiceSession, Status};
        use crate::mana::ManaType;
        let (mut w, id) = setup(&[json!({"mana":"{R}"})]);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities = serde_json::from_value(json!([{
            "kind":"ACTIVATED","abilityId":"visit","limits":[{"perTurn":1}],
            "cost":[{"cost":"PAY_ONE_OF","options":[{"cost":"PAY_MANA","mana":"{3}"},
                {"cost":"PAY_MANA","mana":"{G}"}]},{"cost":"TAP_SOURCE"}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]
        }]))
        .unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        let action = ChoiceResponse::Activate {
            object: id,
            ability_id: "visit".into(),
        };
        assert!(!w.priority_actions(PLAYER).contains(&action));
        w.mana_pool_mut(PLAYER)
            .add(ManaUnit::new(ManaType::Green, id));
        assert_eq!(
            w.priority_actions(PLAYER)
                .iter()
                .filter(|&a| a == &action)
                .count(),
            1
        );
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.perform(PLAYER, &action, c);
        for (extra, choice, success) in [
            (0, Some(0), false),
            (0, None, false),
            (0, Some(1), true),
            (2, Some(0), true),
            (2, Some(1), true),
        ] {
            let mut start = w.clone();
            for _ in 0..extra {
                start
                    .mana_pool_mut(PLAYER)
                    .add(ManaUnit::new(ManaType::Red, id));
            }
            let mut session = ChoiceSession::start(start.clone(), run).unwrap();
            let q = session.pending().unwrap();
            let mut answer = q.default_on_timeout.clone();
            let ChoiceResponse::ConfigureCosts { alternative, .. } = &mut answer else {
                panic!("choice required")
            };
            if extra == 0 {
                assert_eq!(*alternative, Some(1));
            }
            *alternative = choice;
            session.submit(q.request_id, answer).unwrap();
            for _ in 0..8 {
                let Some(q) = session.pending() else { break };
                session.submit_default(q.request_id).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("missing result")
            };
            assert_eq!(state.play.stack.len(), usize::from(success));
            assert_eq!(state.permanents.get(id).unwrap().status().tapped, success);
            let spent = if !success {
                0
            } else if choice == Some(0) {
                3
            } else {
                1
            };
            assert_eq!(state.mana_pool(PLAYER).len(), 1 + extra - spent);
            let replay = ChoiceSession::replay(start, run, session.answers()).unwrap();
            assert_eq!(replay.state_hash(), session.state_hash());
            if success {
                let mut next = state.clone();
                next.resolve_top(&mut ChoiceContext::auto_default())
                    .unwrap();
                assert_eq!(next.game.player(PLAYER).unwrap().life(), 24);
                next.permanents.set_tapped(id, false).unwrap();
                next.mana_pool_mut(PLAYER)
                    .add(ManaUnit::new(ManaType::Green, id));
                assert!(!next.priority_actions(PLAYER).contains(&action));
            }
        }
    }

    /// REQ-FMT-004, REQ-CAST-001. EXT-DIGITAL. A discard selects
    /// the variant once. Its own listener observes the specialization.
    #[test]
    fn req_fmt_004_specialize_commits_the_discard_and_installs_triggers() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, id) = setup(&[json!({"mana":"{R}"})]);
        w.format = Arc::new(crate::format::digital_1::preset());
        let source = w.zones.object(id).unwrap().card;
        let first = w.library(PLAYER)[0];
        let first_card = w.zones.object(first).unwrap().card;
        let land = &mut Arc::make_mut(&mut w.defs)
            .get_mut(&first_card)
            .unwrap()
            .faces[0];
        land.card_types = vec!["Land".into()];
        land.subtypes = vec!["Mountain".into()];
        land.mana_cost = None;
        land.color_indicator = None;
        let labels = ["W", "U", "B", "R", "G"];
        let mut variants = serde_json::Map::new();
        for label in labels {
            let mut def = w.defs[&source].clone();
            def.card_def_id = format!("variant.{label}");
            variants.insert(label.into(), json!(def.card_def_id));
            def.faces[0].abilities = serde_json::from_value(json!([{
                "kind":"TRIGGERED","abilityId":"listen",
                "trigger":{"mode":"EVENT","event":{"kind":"SPECIALIZED","subject":{"ref":"SELF"}}},
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
            }]))
            .unwrap();
            Arc::make_mut(&mut w.catalog).insert(def.card_def_id.clone(), def.seal().unwrap());
        }
        let options = [
            ("white", "Plains"),
            ("blue", "Island"),
            ("black", "Swamp"),
            ("red", "Mountain"),
            ("green", "Forest"),
        ]
        .map(|(color, ty)| {
            json!({
                "cost":"DISCARD","count":{"LITERAL":1},
                "selector":{"zones":["HAND"],"op":"OR","conditions":[
                    {"pred":"HAS_COLOR","value":{"name":color}},
                    {"pred":"HAS_SUBTYPE","value":{"name":ty}}]}
            })
        });
        Arc::make_mut(&mut w.defs).get_mut(&source).unwrap().faces[0].abilities=
            serde_json::from_value(json!([{"kind":"ACTIVATED","abilityId":"change","timing":"SORCERY",
                "cost":[{"cost":"PAY_MANA","mana":"{1}"},{"cost":"PAY_ONE_OF","options":options}],
                "effect":[{"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":{
                    "kind":"SPECIALIZE","objects":{"ref":"SELF"},"variants":variants,"paymentOrder":labels}}]
            }])).unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        let action = ChoiceResponse::Activate {
            object: id,
            ability_id: "change".into(),
        };
        w.mana_pool_mut(PLAYER)
            .add(ManaUnit::new(crate::mana::ManaType::Green, id));
        assert!(!w.priority_actions(PLAYER).contains(&action));
        w.move_card(first, ZoneKind::Hand, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(w.priority_actions(PLAYER).contains(&action));
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.perform(PLAYER, &action, c);
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let q = session.pending().unwrap();
        assert!(matches!(
            &q.default_on_timeout,
            ChoiceResponse::ConfigureCosts {
                alternative: Some(3),
                ..
            }
        ));
        for _ in 0..10 {
            let Some(q) = session.pending() else { break };
            session.submit_default(q.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("incomplete specialization")
        };
        assert_eq!(state.play.stack.len(), 1);
        assert_eq!(state.zones.contents(ZoneId::Graveyard(PLAYER)).len(), 1);
        assert!(state.mana_pool(PLAYER).is_empty());
        assert_eq!(
            session.state_hash(),
            ChoiceSession::replay(w, run, session.answers())
                .unwrap()
                .state_hash()
        );
        let resolved = ChoiceSession::start(state.clone(), |w, c| w.resolve_top(c)).unwrap();
        let Status::Done { state, .. } = resolved.status() else {
            panic!("variant selected twice")
        };
        assert_eq!(state.defs[&source].card_def_id, "variant.R");
        assert_eq!(state.play.waiting.len(), 1);
    }

    /// REQ-CAST-001. CR 118.3, 602.2b. An object branch is not free
    /// when no matching card is available.
    #[test]
    fn alternate_activation_checks_nonmana_branches() {
        let (mut w, id) = setup(&[json!({"mana":"{R}"})]);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities=serde_json::from_value(json!([{
            "kind":"ACTIVATED","abilityId":"visit",
            "cost":[{"cost":"TAP_SOURCE"},{"cost":"PAY_ONE_OF","options":[{"cost":"PAY_MANA","mana":"{3}"},
                {"cost":"DISCARD","count":{"LITERAL":1},"selector":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}}]}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]
        }])).unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        let action = ChoiceResponse::Activate {
            object: id,
            ability_id: "visit".into(),
        };
        assert!(!w.priority_actions(PLAYER).contains(&action));
        let first = w.library(PLAYER)[0];
        w.move_card(first, ZoneKind::Hand, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(w.priority_actions(PLAYER).contains(&action));
        w.perform(PLAYER, &action, &mut ChoiceContext::auto_default())
            .unwrap();
        assert_eq!(w.play.stack.len(), 1);
        assert!(w.permanents.get(id).unwrap().status().tapped);
        assert!(w.zones.contents(ZoneId::Hand(PLAYER)).is_empty());
        assert_eq!(w.zones.contents(ZoneId::Graveyard(PLAYER)).len(), 1);
    }

    /// REQ-ING-009, REQ-CAST-001. CR 602.2, 602.2a, 602.5.
    #[test]
    fn permission_changes_the_activator_but_not_the_permanent_controller() {
        use crate::mana::ManaType;
        let other = PlayerId::new(2);
        for who in ["ANY_PLAYER", "OPPONENTS"] {
            let (mut w, id) = setup(&[json!({"mana":"{R}"})]);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.abilities=serde_json::from_value(json!([{
                "kind":"ACTIVATED","abilityId":"visit","activators":who,
                "cost":[{"cost":"PAY_MANA","mana":"{1}"},{"cost":"PAY_LIFE","amount":{"LITERAL":3}}],
                "limits":[{"perTurn":1}],"effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":8}}]
            }])).unwrap();
            let action = ChoiceResponse::Activate {
                object: id,
                ability_id: "visit".into(),
            };
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            w.mana_pool_mut(PLAYER)
                .add(ManaUnit::new(ManaType::Blue, id));
            assert_eq!(
                w.priority_actions(PLAYER).contains(&action),
                who == "ANY_PLAYER"
            );
            assert!(!w.priority_actions(other).contains(&action));
            w.mana_pool_mut(other)
                .add(ManaUnit::new(ManaType::Green, id));
            assert!(w.priority_actions(other).contains(&action));
            let mut ctx = ChoiceContext::auto_default();
            w.perform(other, &action, &mut ctx).unwrap();
            assert_eq!(w.live_controller(id), Some(PLAYER));
            assert!(w.mana_pool(other).is_empty());
            assert!(!w.mana_pool(PLAYER).is_empty());
            assert_eq!(w.game.player(other).unwrap().life(), 17);
            w.resolve_top(&mut ctx).unwrap();
            assert_eq!(w.game.player(other).unwrap().life(), 25);
            assert_eq!(w.game.player(PLAYER).unwrap().life(), 20);
            assert!(!w.priority_actions(PLAYER).contains(&action));
            w.mana_pool_mut(other).add(ManaUnit::new(ManaType::Red, id));
            assert!(!w.priority_actions(other).contains(&action));
        }
    }

    /// REQ-ING-006, REQ-CAST-001. CR 602.1b, 602.5, 613.4.
    #[test]
    fn power_activation_gate_recomputes_the_live_battlefield() {
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Creature".into()];
        face.power = Some(ValueExpressionAST::Literal(6));
        face.toughness = Some(ValueExpressionAST::Literal(2));
        face.abilities=serde_json::from_value(json!([{
            "kind":"ACTIVATED","abilityId":"bonus",
            "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
            "activateOnlyIf":{"pred":"COMPARE","lhs":{"MEMORY":"controller.totalPower"},"cmp":"GE","rhs":{"LITERAL":7}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":7}}]
        }])).unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
        let action = ChoiceResponse::Activate {
            object: id,
            ability_id: "bonus".into(),
        };
        assert!(!w.priority_actions(PLAYER).contains(&action));
        let mut ctx = ChoiceContext::auto_default();
        let bonus = serde_json::from_value(
            json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":1,"toughness":0}}]}),
        )
        .unwrap();
        w.instruction(&mut ctx, &context(PLAYER, id), &bonus)
            .unwrap();
        assert!(w.priority_actions(PLAYER).contains(&action));
        w.perform(PLAYER, &action, &mut ctx).unwrap();
        w.resolve_top(&mut ctx).unwrap();
        assert_eq!(w.game.player(PLAYER).unwrap().life(), 26);
    }

    /// REQ-CAST-001. CR 601.2a,f. A spell cannot discount itself by
    /// counting its own card in the hand from which it was cast.
    #[test]
    fn zone_discount_preview_matches_the_proposed_stack() {
        for count in [1, 2] {
            let (mut w, _) = super::super::host_tests::world(1, count);
            let hand = w.zones.contents(ZoneId::Hand(PLAYER));
            let id = hand[0];
            let source = w.zones.object(id).unwrap().card;
            for card in hand {
                let cid = w.zones.object(card).unwrap().card;
                let f = &mut Arc::make_mut(&mut w.defs).get_mut(&cid).unwrap().faces[0];
                f.card_types = vec!["Artifact".into()];
                f.subtypes.clear();
                f.abilities.clear();
            }
            let spell = &mut Arc::make_mut(&mut w.defs).get_mut(&source).unwrap().faces[0];
            spell.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{1}").unwrap());
            spell.abilities=serde_json::from_value(json!([{"kind":"STATIC","abilityId":"self","functionsIn":["STACK"],"effects":[{"type":"RULE","kind":"COST_REDUCTION","objects":{"ref":"SELF"},"genericAmount":{"COUNT":{"zones":["HAND"],"op":"AND","conditions":[{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]}}}]}])).unwrap();
            let req = CastRequest {
                caster: PLAYER,
                object: id,
                kind: CastKind::Spell {
                    cast_mode: "NORMAL".into(),
                    face_index: 0,
                },
            };
            assert_eq!(w.affordable(&req), count == 2);
            let preview = w.spell_stages(&req, id).reductions;
            assert_eq!(w.zones.contents(ZoneId::Hand(PLAYER)).len(), count as usize);
            assert_eq!(preview.len(), (count - 1) as usize);
            let stack = w.put_on_stack(&req);
            let actual = w.spell_stages(&req, stack).reductions;
            assert_eq!(preview.len(), actual.len());
        }
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 601.2a,f,i. Match snapshots,
    /// not current objects. A reversed attempt does not enter history.
    #[test]
    fn ordinal_prices_consume_only_committed_matching_casts() {
        use crate::mana::ManaType;
        for ordinal in [0, 1, 2, 3] {
            let (mut w, source) = super::super::host_tests::world(1, 2);
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game
                .stamp_object(source, crate::layers::StampReason::EntersZone)
                .unwrap();
            let card = w.zones.object(source).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.abilities=serde_json::from_value(json!([{"kind":"STATIC","abilityId":"discount","effects":[{
                "type":"RULE","kind":"COST_REDUCTION","objects":{"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}},
                "castOrdinal":ordinal,"genericAmount":{"LITERAL":2}
            }]}])).unwrap();
            let hand = w.zones.contents(ZoneId::Hand(PLAYER));
            for &id in &hand {
                let card = w.zones.object(id).unwrap().card;
                let spell = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
                spell.card_types = vec!["Instant".into()];
                spell.subtypes.clear();
                spell.abilities.clear();
                spell.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{2}").unwrap());
            }
            w.refresh_statics(&[source]).unwrap();
            w.play.rules = w.live_rules().unwrap();
            let request = |id| CastRequest {
                caster: PLAYER,
                object: id,
                kind: CastKind::Spell {
                    face_index: 0,
                    cast_mode: "NORMAL".into(),
                },
            };
            let same = w.proposed_view(PLAYER, hand[0], 0, "NORMAL").unwrap();
            let hidden = w.proposed_view(PLAYER, hand[0], 0, "DISGUISE").unwrap();
            assert!(hidden.face_down);
            assert!(hidden.characteristics.card_types.contains("Creature"));
            assert!(!same.face_down);
            w.play.cast.push((PLAYER, hidden));
            w.play.cast.push((PlayerId::new(2), same));
            assert_eq!(w.affordable(&request(hand[0])), ordinal == 1);
            for _ in 0..2 {
                w.mana_pool_mut(PLAYER)
                    .add(ManaUnit::new(ManaType::Green, source));
            }
            w.cast(&request(hand[0]), &mut ChoiceContext::auto_default())
                .unwrap();
            assert_eq!(w.play.cast.len(), 3);
            assert_eq!(w.mana_pool(PLAYER).len(), if ordinal == 1 { 2 } else { 0 });
            w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
            assert!(w.play.stack.is_empty());
            assert_eq!(
                w.spell_stages(&request(hand[1]), hand[1]).reductions.len(),
                usize::from(ordinal == 2)
            );
        }
    }

    /// REQ-CAST-001, REQ-ING-006. CR 702.41a, 601.2f.
    /// The reduction counts objects satisfying both tests, never just one.
    #[test]
    fn affinity_counts_the_entire_filter_during_preview_and_payment() {
        use crate::mana::ManaType;
        for types in [
            vec!["Creature"],
            vec!["Artifact"],
            vec!["Artifact", "Creature"],
        ] {
            let (mut w, id) = super::super::host_tests::world(1, 1);
            let hand = w.zones.contents(ZoneId::Hand(PLAYER))[0];
            let card = w.zones.object(hand).unwrap().card;
            let source = w.zones.object(id).unwrap().card;
            let defs = Arc::make_mut(&mut w.defs);
            let face = &mut defs.get_mut(&source).unwrap().faces[0];
            face.card_types = types.iter().map(|s| s.to_string()).collect();
            face.subtypes.clear();
            face.abilities.clear();
            let spell = &mut defs.get_mut(&card).unwrap().faces[0];
            spell.card_types = vec!["Artifact".into()];
            spell.subtypes.clear();
            spell.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{2}").unwrap());
            spell.abilities=serde_json::from_value(json!([{"kind":"KEYWORD","abilityId":"aff","keyword":"AFFINITY",
                "params":{"quality":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}]}}}])).unwrap();
            w.game
                .stamp_object(id, crate::layers::StampReason::EntersZone)
                .unwrap();
            let req = CastRequest {
                caster: PLAYER,
                object: hand,
                kind: CastKind::Spell {
                    face_index: 0,
                    cast_mode: "NORMAL".into(),
                },
            };
            let add = |w: &mut World| {
                w.mana_pool_mut(PLAYER)
                    .add(ManaUnit::new(ManaType::Red, id))
            };
            assert!(!w.affordable(&req));
            add(&mut w);
            assert_eq!(w.affordable(&req), types.len() == 2, "{types:?}");
            add(&mut w);
            assert!(w.affordable(&req));
            let stack = w.put_on_stack(&req);
            assert_eq!(
                w.spell_stages(&req, stack).reductions.len(),
                usize::from(types.len() == 2),
                "{types:?}"
            );
        }
    }

    /// REQ-ING-009, REQ-LAYER-001. CR 711.2, 722.2. A station retains
    /// its lower bands. A leveler loses its previous band. Removing counters
    /// must also undo the type and base stats, including the 0-counter case.
    #[test]
    fn counter_bands_track_both_thresholds_in_both_directions() {
        use fineprint_dsl::card::LayoutBehavior;
        for station in [true, false] {
            let (mut w, id) = super::super::host_tests::world(1, 0);
            let card = w.zones.object(id).unwrap().card;
            let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
            let (layout, kind, ty) = if station {
                (LayoutBehavior::Station, "charge", "Artifact")
            } else {
                (LayoutBehavior::Leveler, "level", "Creature")
            };
            def.layout = layout;
            let face = &mut def.faces[0];
            face.card_types = vec![ty.into()];
            face.subtypes.clear();
            face.power = Some(ValueExpressionAST::Literal(2));
            face.toughness = Some(ValueExpressionAST::Literal(3));
            let ge =
                |n: i64| json!({"pred":"HAS_COUNTER","kind":kind,"cmp":"GE","value":{"LITERAL":n}});
            let low = if station {
                ge(2)
            } else {
                json!({"op":"AND","conditions":[ge(2),{"pred":"HAS_COUNTER","kind":kind,"cmp":"LE","value":{"LITERAL":4}}]})
            };
            let stats = |n: i64| json!({"type":"CHAR","layer":"7b","affected":{"ref":"SELF"},"modification":{"op":"SET_BASE_PT","power":{"LITERAL":n},"toughness":{"LITERAL":n}}});
            let mut upper = vec![stats(11)];
            if station {
                upper.insert(0,json!({"type":"CHAR","layer":"4","affected":{"ref":"SELF"},"modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}}));
            }
            let mut lower = vec![
                json!({"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":{"op":"ADD_ABILITY","ability":{"kind":"ACTIVATED","abilityId":"mark","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],"effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":5}}]}}}),
            ];
            if !station {
                lower.push(stats(7));
            }
            face.abilities = serde_json::from_value(json!([
                {"kind":"STATIC","abilityId":"lower","condition":low,"effects":lower},
                {"kind":"STATIC","abilityId":"upper","condition":ge(5),"effects":upper}
            ]))
            .unwrap();
            w.game
                .stamp_object(id, crate::layers::StampReason::EntersZone)
                .unwrap();
            let mut ctx = ChoiceContext::auto_default();
            for (delta, n) in [(1_i64, 1), (1, 2), (2, 4), (1, 5), (-3, 2), (-2, 0)] {
                let op = if delta > 0 {
                    "PUT_COUNTERS"
                } else {
                    "REMOVE_COUNTERS"
                };
                let step=serde_json::from_value(json!({"op":op,"objects":{"ref":"SELF"},"kind":kind,"count":{"LITERAL":delta.abs()}})).unwrap();
                w.instruction(&mut ctx, &context(PLAYER, id), &step)
                    .unwrap();
                assert_eq!(w.events.markers().counter(id, kind), n);
                let live = w.object(id).unwrap();
                assert_eq!(
                    live.characteristics.card_types.contains("Creature"),
                    !station || n >= 5,
                    "{kind} {n}"
                );
                assert_eq!(
                    w.activation(id, "mark").is_some(),
                    n >= 2 && (station || n <= 4),
                    "{kind} {n}"
                );
                if n >= 5 || !station {
                    let expected = if n >= 5 {
                        11
                    } else if n >= 2 {
                        7
                    } else {
                        2
                    };
                    assert_eq!(live.power, Some(expected), "{kind} {n}");
                }
            }
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 717.2–4, 400.7, 707.2.
    #[test]
    fn class_level_bars_are_paid_sorcery_activations_per_incarnation() {
        use crate::mana::ManaType;
        use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST};
        let (mut w, land) = super::super::host_tests::world(2, 1);
        let hand = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let card = w.zones.object(hand).unwrap().card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
        def.layout = fineprint_dsl::card::LayoutBehavior::Class;
        let face = &mut def.faces[0];
        face.card_types = vec!["Enchantment".into()];
        face.subtypes = vec!["Class".into()];
        let second = json!({"pred":"HAS_DESIGNATION","kind":"class.level.2"});
        let third = json!({"pred":"HAS_DESIGNATION","kind":"class.level.3"});
        let bar = |name: &str, gate: Value| {
            json!({"kind":"ACTIVATED","abilityId":name,"timing":"SORCERY",
            "cost":[{"cost":"PAY_MANA","mana":"{1}"}],"activateOnlyIf":gate,
            "effect":[{"op":"SET_DESIGNATION","kind":name,"to":{"ref":"SELF"},"value":true}]})
        };
        let grant = |name: &str, ability: Value| {
            json!({"kind":"STATIC","abilityId":name,"condition":second,
            "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                "modification":{"op":"ADD_ABILITY","ability":ability}}]})
        };
        let gain = json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":5}});
        face.abilities=serde_json::from_value(json!([
            bar("class.level.2",json!({"op":"NOT","condition":second})),
            grant("prize",json!({"kind":"TRIGGERED","abilityId":"onSecond","functionsIn":["BATTLEFIELD"],
                "trigger":{"mode":"EVENT","event":{"kind":"DESIGNATION_GAINED","subject":{"ref":"SELF"},
                    "filters":{"kind":"class.level.2"}}},"effect":[gain]})),
            grant("reward",json!({"kind":"ACTIVATED","abilityId":"learn",
                "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],"effect":[gain]})),
            bar("class.level.3",json!({"op":"AND","conditions":[second,{"op":"NOT","condition":third}]}))
        ])).unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.game
            .stamp_object(land, crate::layers::StampReason::EntersZone)
            .unwrap();
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::Beginning).unwrap();
        let id = w
            .move_card(
                hand,
                ZoneKind::Battlefield,
                Some(PLAYER),
                ZoneChangeCause::Other,
            )
            .unwrap();
        w.play.rules = w.live_rules().unwrap();
        let activate = |level| ChoiceResponse::Activate {
            object: id,
            ability_id: format!("class.level.{level}"),
        };
        let add = |w: &mut World| {
            w.mana_pool_mut(PLAYER)
                .add(ManaUnit::new(ManaType::Red, id))
        };
        add(&mut w);
        assert!(!w.priority_actions(PLAYER).contains(&activate(2)));
        w.begin_phase(Phase::PrecombatMain).unwrap();
        add(&mut w);
        assert!(w.activation(id, "learn").is_none());
        assert!(w.priority_actions(PLAYER).contains(&activate(2)));
        assert!(!w.priority_actions(PLAYER).contains(&activate(3)));
        let mut choices = ChoiceContext::auto_default();
        w.perform(PLAYER, &activate(2), &mut choices).unwrap();
        assert!(w.activation(id, "learn").is_none());
        assert!(!w.priority_actions(PLAYER).contains(&activate(2)));
        w.resolve_top(&mut choices).unwrap();
        assert!(w.activation(id, "learn").is_some());
        assert_eq!(w.play.waiting.len(), 1);
        let (_, trigger) = w.play.waiting.pop().unwrap();
        assert_eq!(trigger.base.ability_id, "onSecond");
        add(&mut w);
        assert!(!w.priority_actions(PLAYER).contains(&activate(2)));
        assert!(w.priority_actions(PLAYER).contains(&activate(3)));
        w.perform(PLAYER, &activate(3), &mut choices).unwrap();
        w.resolve_top(&mut choices).unwrap();
        assert!(w.play.waiting.is_empty());
        assert!(w.activation(id, "learn").is_some());
        let copy = fineprint_dsl::effect::Instruction::CreateCopyToken {
            count: None,
            of: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
            except: None,
        };
        w.instruction(&mut choices, &context(PLAYER, id), &copy)
            .unwrap();
        let token = w
            .permanents
            .ids()
            .into_iter()
            .find(|&t| t != land && t != id)
            .unwrap();
        assert!(w.activation(token, "learn").is_none());
        assert!(w.activation(token, "class.level.2").is_some());
        w.permanents
            .set_controller(id, PlayerId::new(2), 1)
            .unwrap();
        w.refresh_statics(&[id]).unwrap();
        assert!(w.activation(id, "learn").is_some());
        let exiled = w
            .move_card(id, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
        let fresh = w
            .move_card(
                exiled,
                ZoneKind::Battlefield,
                Some(PLAYER),
                ZoneChangeCause::Other,
            )
            .unwrap();
        assert!(w.activation(fresh, "learn").is_none());
        assert!(
            w.permanents
                .get(fresh)
                .unwrap()
                .designation("class.level.3")
                .is_none()
        );
    }

    /// REQ-DSL-014, REQ-CAST-001, CR 702.193a–b. The live reduction
    /// follows the permanent and its own activation until the turn changes.
    #[test]
    fn req_dsl_014_power_up_binds_reduction_to_its_activation() {
        use crate::mana::ManaType;
        let (mut w, _) = super::super::host_tests::world(1, 1);
        let hand = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let card = w.zones.object(hand).unwrap().card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
        let face = &mut def.faces[0];
        face.card_types = vec!["Artifact".into()];
        face.subtypes.clear();
        face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{2}{G}").unwrap());
        let cost = json!({"cost":"PAY_MANA","mana":"{3}{G}"});
        let body = json!({"kind":"ACTIVATED","abilityId":"other","cost":[cost],"effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":7}}]});
        face.abilities=serde_json::from_value(json!([{"kind":"KEYWORD","keyword":"POWER_UP","abilityId":"boost","params":{"cost":cost,"ability":body}},body])).unwrap();
        assert!(super::super::keyword_grants::unplayable_keyword(def).is_none());
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        let id = w
            .move_card(
                hand,
                ZoneKind::Battlefield,
                Some(PLAYER),
                ZoneChangeCause::Other,
            )
            .unwrap();
        w.play.rules = w.live_rules().unwrap();
        let request = |name: &str| CastRequest {
            caster: PLAYER,
            object: id,
            kind: CastKind::Ability {
                ability_id: name.into(),
            },
        };
        let req = request("boost.k0");
        assert!(!w.affordable(&req));
        // CR 106.6. A restriction follows the keyword's own
        // activation, never another ability on that permanent.
        let mut restricted = w.clone();
        let tag = "ability:keyword:power_up";
        let unit = ManaUnit::new(ManaType::Red, id)
            .restricted(crate::mana::ManaRestriction::only_for([tag]));
        assert!(unit.allowed_for(&restricted.activation_purpose(PLAYER, id, "boost.k0")));
        assert!(!unit.allowed_for(&restricted.activation_purpose(PLAYER, id, "other")));
        restricted.mana_pool_mut(PLAYER).add(unit);
        assert!(restricted.affordable(&req));
        restricted
            .perform(
                PLAYER,
                &ChoiceResponse::Activate {
                    object: id,
                    ability_id: "boost.k0".into(),
                },
                &mut ChoiceContext::auto_default(),
            )
            .unwrap();
        assert!(!restricted.play.reversed);
        assert!(restricted.mana_pool(PLAYER).is_empty());
        w.mana_pool_mut(PLAYER)
            .add(ManaUnit::new(ManaType::Red, id));
        assert!(w.affordable(&req));
        assert!(!w.affordable(&request("other")));
        let mut later = w.clone();
        later.game.set_turn_number(2);
        later.begin_turn(PLAYER).unwrap();
        later.play.rules = later.live_rules().unwrap();
        assert!(later.spell_stages(&req, id).reductions.is_empty());
        w.perform(
            PLAYER,
            &ChoiceResponse::Activate {
                object: id,
                ability_id: "boost.k0".into(),
            },
            &mut ChoiceContext::auto_default(),
        )
        .unwrap();
        assert!(w.mana_pool(PLAYER).is_empty());
        assert_eq!(w.play.stack.len(), 1);
        let activated = w.activation(id, "boost.k0").unwrap();
        assert_eq!(w.facts(PLAYER, id, &activated).uses_this_game, 1);
    }

    /// REQ-ING-009, REQ-CAST-001, REQ-EVENT-001. CR 614.1c, 605.3b.
    #[test]
    fn restricted_entry_selects_only_matching_payment_outputs() {
        use crate::choice::{ChoiceSession, ChoiceValue, Status};
        use crate::mana::ManaType;
        let (mut w, _) = super::super::host_tests::world(1, 0);
        let object = w.zones.contents(ZoneId::Library(PLAYER))[0];
        let card = w.zones.object(object).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        f.card_types = vec!["Artifact".into()];
        f.subtypes.clear();
        let output = |id, params: Value| json!({"kind":"ACTIVATED","abilityId":id,"isManaAbility":true,"cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params}]});
        f.abilities=serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"entryColor","match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"CHOOSE","store":"chosenColor","choice":{"kind":"COLOR","chooser":{"ref":"CONTROLLER"},"candidates":{"ENUM":["W","B","R","G"]}}}]
        },output("fixed",json!({"mana":"{U}"})),output("green",json!({"chosenColor":"G","onlyChosenColor":true})),output("white",json!({"chosenColor":"W","onlyChosenColor":true}))])).unwrap();
        let run = move |state: &mut World, c: &mut ChoiceContext<'_>| {
            state.put_onto_battlefield(c, PLAYER, object)?;
            Ok(())
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let id = session.pending().unwrap().request_id;
        let choose = |s: &str| ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(s.to_owned()),
        };
        assert!(session.submit(id, choose("U")).is_err());
        session.submit(id, choose("G")).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("entry did not finish")
        };
        let now = state.zones.object_of_card(card).unwrap();
        let mut current = state.clone();
        let actions: Vec<_> = current
            .available_mana_abilities(PLAYER)
            .into_iter()
            .filter(|(id, _)| *id == now)
            .collect();
        assert_eq!(actions, vec![(now, "fixed".into()), (now, "green".into())]);
        assert!(current.activate_mana_ability(PLAYER, now, "white").is_err());
        current.activate_mana_ability(PLAYER, now, "green").unwrap();
        assert!(current.activate_mana_ability(PLAYER, now, "fixed").is_err());
        assert_eq!(
            current.mana_pool(PLAYER).units(),
            [ManaUnit::new(ManaType::Green, now)]
        );
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }

    /// REQ-ING-009, REQ-LAYER-001, REQ-CAST-001. CR 613.4c-d.
    /// Switches come after every numeric change, even a later one.
    #[test]
    fn switch_pt_applies_after_bonuses_and_counts_twice() {
        let (mut w, id) = super::super::host_tests::world(1, 0);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Creature".into()];
        face.subtypes.clear();
        face.power = Some(ValueExpressionAST::Literal(2));
        face.toughness = Some(ValueExpressionAST::Literal(5));
        let change = |layer: &str, modification: Value| {
            json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"CHAR","layer":layer,"affected":{"ref":"SELF"},"modification":modification}]})
        };
        let swap = change("7d", json!({"op":"SWITCH_PT"}));
        face.abilities=serde_json::from_value(json!([{"kind":"ACTIVATED","abilityId":"switch",
            "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],"limits":[{"perTurn":2}],"effect":[swap]}])).unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
        let values = |w: &World| {
            let object = w.object(id).unwrap();
            (object.power.unwrap(), object.toughness.unwrap())
        };
        let mut ctx = ChoiceContext::auto_default();
        let activate = ChoiceResponse::Activate {
            object: id,
            ability_id: "switch".into(),
        };
        w.perform(PLAYER, &activate, &mut ctx).unwrap();
        assert_eq!(values(&w), (2, 5));
        w.resolve_top(&mut ctx).unwrap();
        assert_eq!(values(&w), (5, 2));
        let bonus = serde_json::from_value(change(
            "7c",
            json!({"op":"MODIFY_PT","power":3,"toughness":1}),
        ))
        .unwrap();
        w.instruction(&mut ctx, &context(PLAYER, id), &bonus)
            .unwrap();
        assert_eq!(values(&w), (6, 5));
        w.perform(PLAYER, &activate, &mut ctx).unwrap();
        w.resolve_top(&mut ctx).unwrap();
        assert_eq!(values(&w), (5, 6));
        assert!(!w.priority_actions(PLAYER).contains(&activate));
        assert_eq!(w.game.player(PLAYER).unwrap().life(), 18);
    }

    /// REQ-ING-009, REQ-CAST-001. CR 605.3b. The condition observes
    /// the actual post-payment counters, and sacrificing is an effect.
    #[test]
    fn final_counter_triggers_sacrifice_after_producing() {
        let (mut w, id) = setup(&[json!({"mana":"{G}{U}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost.push(serde_json::from_value(json!({"cost":"REMOVE_COUNTERS","kind":"charge","from":{"ref":"SELF"},"amount":{"LITERAL":1}})).unwrap());
        a.effect.push(serde_json::from_value(json!({"op":"IF",
            "cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}},"rhs":{"LITERAL":0}},
            "then":[{"op":"SACRIFICE","selector":{"ref":"SELF"},"player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]
        })).unwrap());
        assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
        assert!(!w.permanents.get(id).unwrap().status().tapped);
        w.execute_one(GameEvent::AddCounters {
            target: CounterTarget::Object(id),
            kind: "charge".into(),
            amount: 2,
        })
        .unwrap();
        assert!(w.mana_sources(PLAYER).is_empty());
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.events.markers().counter(id, "charge"), 1);
        assert_eq!(w.mana_pool(PLAYER).len(), 2);
        w.permanents.set_tapped(id, false).unwrap();
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.mana_pool(PLAYER).len(), 4);
        assert!(w.permanents.get(id).is_none());
        assert_eq!(
            w.zones
                .object(w.zones.object_of_card(card).unwrap())
                .unwrap()
                .zone,
            ZoneId::Graveyard(PLAYER)
        );
    }

    fn palette_device(field: &str, mana: &str, filter: Value) -> (World, ObjectId) {
        let (mut w, id) = setup(&[json!({"mana":"{U}"})]);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse(mana).unwrap());
        let AbilityAST::Activated(a) = &mut face.abilities[0] else {
            unreachable!()
        };
        let modes=["W","U","B","R","G"].into_iter().zip(["white","blue","black","red","green"]).map(|(symbol,name)|{
            let mut op=json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"chosenColor":symbol}});
            if field=="devotion" {
                op=json!({"op":"REPEAT","times":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"DEVOTION":[{"name":name}]}}},"body":[op]});
            } else { op["params"][field]=filter.clone(); }
            json!({"id":symbol,"effect":[op]})
        }).collect::<Vec<_>>();
        a.effect = serde_json::from_value(
            json!([{"op":"CHOOSE_MODE","min":1,"max":1,"chooser":{"ref":"CONTROLLER"},"modes":modes}]),
        )
        .unwrap();
        (w, id)
    }

    /// REQ-CAST-001, REQ-ING-009. CR 105.4, 106.1b. Resolve one
    /// choice per activation. "Each color" pays the complete set once.
    #[test]
    fn req_cast_001_public_palette_preview_and_payment_agree() {
        use crate::mana::ManaType;
        let mine =
            json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}});
        for (field, options, blue, green, index) in [
            ("colorAmong", 2, 0, 1, 1),
            ("eachColorAmong", 1, 1, 1, 0),
            ("devotion", 5, 0, 2, 4),
        ] {
            let (mut w, id) = palette_device(field, "{U}{G}{G}", mine.clone());
            let a = w.activation(id, "pay").unwrap();
            assert!(World::fixed_production(&a).is_ok(), "{field}");
            assert_eq!(w.mana_output_count(PLAYER, id, "pay"), options, "{field}");
            let cost = ManaComponent {
                blue,
                green,
                ..ManaComponent::default()
            };
            let plans = crate::mana::preview_auto_tap(
                w.mana_pool(PLAYER),
                &w.mana_sources(PLAYER),
                &cost,
                &SpendPurpose::new(["spell"]),
                3,
            );
            assert_eq!(plans.len(), 1, "{field}");
            assert_eq!(plans[0].activations[0].output, index, "{field}");
            assert!(
                w.activate_mana_ability_with_output(PLAYER, id, "pay", options)
                    .is_err()
            );
            assert!(!w.permanents.get(id).unwrap().status().tapped);
            w.activate_mana_ability_with_output(PLAYER, id, "pay", index)
                .unwrap();
            let produced = w.mana_pool(PLAYER).units();
            assert_eq!(produced, plans[0].produced, "{field}");
            assert_eq!(
                produced
                    .iter()
                    .filter(|u| u.mana_type == ManaType::Green)
                    .count(),
                green as usize
            );
            assert_eq!(
                produced
                    .iter()
                    .filter(|u| u.mana_type == ManaType::Blue)
                    .count(),
                blue as usize
            );
        }
    }

    /// REQ-CAST-001, REQ-ING-008. CR 106.7, 608.2d. Neither missing
    /// candidates nor a zero devotion score changes the activation cost.
    #[test]
    fn req_cast_001_public_palette_empty_or_hidden_is_distinct() {
        for (field, mana) in [
            ("colorAmong", "{2}"),
            ("eachColorAmong", "{2}"),
            ("devotion", "{G}"),
        ] {
            let (mut w, id) = palette_device(
                field,
                mana,
                json!({"zones":["BATTLEFIELD"],"pred":"IS_PERMANENT"}),
            );
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert!(w.mana_pool(PLAYER).is_empty());
            assert!(w.permanents.get(id).unwrap().status().tapped);
        }
        let (w, id) = palette_device(
            "colorAmong",
            "{G}",
            json!({"zones":["HAND"],"pred":"IS_CARD_OR_TOKEN"}),
        );
        let a = w.activation(id, "pay").unwrap();
        assert!(World::fixed_production(&a).is_err());
        let (w, id) = palette_device(
            "colorAmong",
            "{G}",
            json!({"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}),
        );
        let mut a = w.activation(id, "pay").unwrap();
        assert!(World::fixed_production(&a).is_ok());
        assert_eq!(w.production(id, "pay"), Some(vec![]));
        let [fineprint_dsl::effect::Instruction::ChooseMode { modes, .. }] =
            a.effect.as_mut_slice()
        else {
            unreachable!()
        };
        let [fineprint_dsl::effect::Instruction::NativeEffect(call)] =
            modes[1].effect.as_mut_slice()
        else {
            unreachable!()
        };
        call.params.insert(
            "colorAmong".into(),
            json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}),
        );
        assert!(World::fixed_production(&a).is_err());
    }

    /// REQ-FMT-002, REQ-ING-009. CR 903.4. A source with no eligible
    /// color still pays its cost; a single legal color is deterministic.
    #[test]
    fn leader_palette_is_limited_to_own_command_cards() {
        use crate::mana::ManaType;
        use fineprint_dsl::card::ColorBitmask;
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let other = PlayerId::new(2);
        for (player, mask) in [(PLAYER, ColorBitmask::NONE), (other, ColorBitmask::RED)] {
            let active = w.zones.contents(ZoneId::Library(player))[0];
            let leader = w.zones.object(active).unwrap().card;
            Arc::make_mut(&mut w.defs)
                .get_mut(&leader)
                .unwrap()
                .color_identity = mask;
            w.play.command.leaders.insert(leader, player);
        }
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        let modes = ["W", "U", "B", "R", "G"].map(|color| {
            json!({"id":color,"effect":[{
            "op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"chosenColor":color,"onlyLeaderColor":true}}]})
        });
        a.effect = serde_json::from_value(json!([{"op":"CHOOSE_MODE","min":1,"max":1,
            "chooser":{"ref":"CONTROLLER"},"modes":modes}]))
        .unwrap();
        assert!(World::fixed_production(a).is_ok());
        assert!(w.available_pool(PLAYER, None).is_empty());
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert!(w.mana_pool(PLAYER).is_empty());
        assert!(w.permanents.get(id).unwrap().status().tapped);
        w.permanents.set_tapped(id, false).unwrap();
        let own = w
            .zones
            .object(w.zones.contents(ZoneId::Library(PLAYER))[0])
            .unwrap()
            .card;
        Arc::make_mut(&mut w.defs)
            .get_mut(&own)
            .unwrap()
            .color_identity = ColorBitmask::GREEN;
        assert_eq!(w.production(id, "pay"), Some(vec![ManaType::Green]));
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(
            w.mana_pool(PLAYER).units(),
            [ManaUnit::new(ManaType::Green, id)]
        );
    }

    /// REQ-ING-008, REQ-ING-009. CR 605.1b, 605.4a. An existing
    /// self-activation listener does not require a tap symbol.
    #[test]
    fn self_mana_listener_resolves_once_without_tapping() {
        use crate::mana::ManaType;
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        let AbilityAST::Activated(a) = &mut face.abilities[0] else {
            unreachable!()
        };
        a.cost =
            serde_json::from_value(json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}])).unwrap();
        face.abilities.push(serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":"listener","isManaAbility":true,
            "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","subject":{"ref":"SELF"}}},
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{R}"}}]})).unwrap());
        // CR 118.3c (#449). Life is never spent, or counted as mana, without the player.
        assert_eq!(w.available_mana_abilities(PLAYER), [(id, "pay".into())]);
        assert!(w.available_pool(PLAYER, None).is_empty());
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.game.player(PLAYER).unwrap().life(), 19);
        assert_eq!(
            w.mana_pool(PLAYER).units(),
            [
                ManaUnit::new(ManaType::Green, id),
                ManaUnit::new(ManaType::Red, id)
            ]
        );
        assert!(w.play.waiting.is_empty() && w.play.stack.is_empty());
    }

    #[test]
    fn req_event_002_tapping_for_mana_requires_the_source_symbol() {
        for (land, tap) in [(true, true), (false, true), (true, false)] {
            let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            if land {
                face.card_types = vec!["Land".into()];
            }
            if !tap {
                let AbilityAST::Activated(a) = &mut face.abilities[0] else {
                    unreachable!()
                };
                a.cost =
                    serde_json::from_value(json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]))
                        .unwrap();
            }
            face.abilities.push(serde_json::from_value(json!({
                "kind":"TRIGGERED","abilityId":"monitor",
                "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED",
                    "subject":{"pred":"HAS_CARD_TYPE","value":{"name":"Land"}},
                    "filters":{"tappedForMana":true,"player":{"pred":"SAME_AS","ref":"CONTROLLER"}}}},
                "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]
            })).unwrap());
            assert_eq!(w.available_pool(PLAYER, None).len(), usize::from(tap));
            assert!(w.play.waiting.is_empty());
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert_eq!(w.play.waiting.len(), usize::from(land && tap));
            assert_eq!(w.mana_pool(PLAYER).units().len(), 1);
        }
    }

    fn triggered_device(mana: &str, event: Value, options: Value) -> (World, ObjectId, ObjectId) {
        let (mut w, id) = setup(&[json!({"mana":mana,"spendOnly":"spell:artifact"})]);
        let watcher = w.zones.contents(ZoneId::Library(PLAYER))[0];
        let card = w.zones.object(watcher).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Enchantment".into()];
        face.supertypes.clear();
        face.subtypes.clear();
        face.abilities = serde_json::from_value(json!([{
            "kind":"TRIGGERED","abilityId":"extra","isManaAbility":true,
            "trigger":{"mode":"EVENT","event":event},"effect":[options]
        }]))
        .unwrap();
        let AbilityAST::Triggered(a) = &face.abilities[0] else {
            unreachable!()
        };
        assert!(World::supports_mana_trigger(a));
        let source = w
            .move_card(
                watcher,
                ZoneKind::Battlefield,
                Some(PLAYER),
                ZoneChangeCause::Other,
            )
            .unwrap();
        (w, id, source)
    }

    fn typed_mana_options() -> Value {
        let modes=["W","U","B","R","G","C"].map(|symbol|{
            json!({"id":symbol,"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"player":{"ref":"THAT_PLAYER"},"mana":format!("{{{symbol}}}")}}]})
        });
        json!({"op":"CHOOSE_MODE","min":1,"max":1,"chooser":{"ref":"THAT_PLAYER"},"modes":modes})
    }

    /// REQ-API-002, REQ-ING-009. CR 106.6, 605.1b, 605.4a.
    #[test]
    fn triggered_mana_previews_the_actual_units() {
        use crate::mana::ManaType;
        let event = json!({"kind":"ACTIVATED","filters":{"tappedForMana":true,"matchProducedType":true},
            "subject":{"op":"AND","conditions":[{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}],"zones":["BATTLEFIELD"]}});
        let (mut w, id, source) = triggered_device("{U}", event, typed_mana_options());
        let preview = w.available_pool(PLAYER, None);
        let extra = ManaUnit::new(ManaType::Blue, source);
        assert_eq!(preview.len(), 2);
        assert_eq!(preview.units()[1], extra);
        let cost = ManaComponent {
            blue: 1,
            ..ManaComponent::default()
        };
        let solutions = crate::mana::preview_auto_tap(
            w.mana_pool(PLAYER),
            &w.mana_sources(PLAYER),
            &cost,
            &SpendPurpose::new(["spell:sorcery"]),
            1,
        );
        assert_eq!(solutions.len(), 1);
        assert_eq!(solutions[0].produced, preview.units());
        assert_eq!(solutions[0].plan.spent, [1]);
        assert!(
            w.activate_mana_ability_with_output(PLAYER, id, "pay", 1)
                .is_err()
        );
        assert!(w.mana_pool(PLAYER).is_empty());
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.mana_pool(PLAYER).units(), preview.units());
        assert!(w.play.waiting.is_empty() && w.play.stack.is_empty());
    }

    /// REQ-CORE-006, REQ-CAST-001. CR 106.12, 605.4a. Only the attached
    /// tapper's actual colors can be copied. A bad choice never commits.
    #[test]
    fn triggered_mana_choices_replay_with_their_own_source() {
        use crate::choice::{ChoiceSession, Status};
        use crate::mana::ManaType;
        let event = json!({"kind":"ACTIVATED","filters":{"tappedForMana":true,"matchProducedType":true},
            "subject":{"pred":"SAME_AS","ref":"ENCHANTED","zones":["BATTLEFIELD"]}});
        let (mut w, id, source) = triggered_device("{U}{C}{U}", event, typed_mana_options());
        assert!(w.mana_triggers(id, true).is_empty());
        w.permanents
            .attach(source, crate::permanent::AttachTarget::Permanent(id))
            .unwrap();
        assert!(w.mana_sources(PLAYER).is_empty());
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.perform(
                PLAYER,
                &ChoiceResponse::Activate {
                    object: id,
                    ability_id: "pay".into(),
                },
                c,
            )
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let request = session.pending().unwrap();
        assert_eq!(request.chooser, PLAYER);
        let request_id = request.request_id;
        assert!(
            session
                .submit(request_id, ChoiceResponse::SelectModes { modes: vec![2] })
                .is_err()
        );
        session
            .submit(request_id, ChoiceResponse::SelectModes { modes: vec![1] })
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("expected completion")
        };
        assert_eq!(state.mana_pool(PLAYER).len(), 4);
        assert_eq!(
            state.mana_pool(PLAYER).units()[3],
            ManaUnit::new(ManaType::Colorless, source)
        );
        assert!(state.play.waiting.is_empty() && state.play.stack.is_empty());
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }

    /// REQ-DSL-015, REQ-ING-009. Invalid or foreign metadata must not
    /// change the meaning of an immediate trigger.
    #[test]
    fn triggered_mana_rejects_unsupported_shapes() {
        let body = json!({"kind":"TRIGGERED","abilityId":"listener","isManaAbility":true,
            "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","filters":{"tappedForMana":true},"subject":{"ref":"SELF"}}},
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{B}","player":{"ref":"THAT_PLAYER"}}}]});
        let valid = |input: Value| {
            let AbilityAST::Triggered(a) = serde_json::from_value(input).unwrap() else {
                unreachable!()
            };
            World::supports_mana_trigger(&a)
        };
        assert!(valid(body.clone()));
        for (path, value) in [
            ("/effect/0/version", json!(2)),
            ("/effect/0/id", json!("native.unknown")),
            (
                "/effect/0/params",
                json!({"mana":"{U}","player":{"ref":"THAT_PLAYER"},"free":true}),
            ),
            ("/trigger/event/filters", json!({"unknown":true})),
            ("/effect/0/params/player/ref", json!("CONTROLLER")),
        ] {
            let mut input = body.clone();
            *input.pointer_mut(path).unwrap() = value;
            assert!(!valid(input), "{path}");
        }
    }

    /// REQ-CAST-001, REQ-ING-009. CR 106.6, 601.2a. A zone or
    /// characteristic restriction sees the same payment before and after
    /// the move to the stack, and never sees through a face-down spell.
    #[test]
    fn spending_uses_the_actual_origin_and_spell_characteristics() {
        for yard in [false, true] {
            let (mut w, _) = super::super::host_tests::world(1, 1);
            let hand = w.zones.contents(ZoneId::Hand(PLAYER))[0];
            let card = w.zones.object(hand).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec!["Creature".into()];
            face.subtypes = vec!["Goblin".into()];
            face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{G}{U}").unwrap());
            let object = if yard {
                w.move_card(hand, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                    .unwrap()
            } else {
                hand
            };
            let preview = w.spell_purpose(PLAYER, object, w.face(object), false);
            let down = w.spell_purpose(PLAYER, object, w.face(object), true);
            let req = CastRequest {
                caster: PLAYER,
                object,
                kind: CastKind::Spell {
                    face_index: 0,
                    cast_mode: "NORMAL".into(),
                },
            };
            let stack = w.put_on_stack(&req);
            let actual = w.purpose(PLAYER, stack);
            for (restriction, ok, hidden) in [
                ("spell:subtype:goblin", true, false),
                ("subtype:goblin:spell-or-ability", true, false),
                ("spell:subtype:elf", false, false),
                ("spell:colors:2", true, false),
                ("spell:colors:3", false, false),
                ("spell:has-x", false, false),
                ("spell:colored-without-x", true, false),
                ("spell:kicked", false, false),
                ("spell:keyword:flying", false, false),
                ("spell:multicolored", true, false),
                ("spell:graveyard", yard, yard),
                ("except-hand-spells", yard, yard),
                ("ability:creature", false, false),
            ] {
                let mut call = fineprint_dsl::effect::NativeEffectAST::new("native.mana.add", 1);
                call.params.insert("spendOnly".into(), restriction.into());
                let filter = World::mana_restriction(&call, false).unwrap().unwrap();
                assert_eq!(filter.allows(&preview), ok, "{restriction} {preview:?}");
                assert_eq!(filter.allows(&actual), ok, "{restriction} {actual:?}");
                assert_eq!(filter.allows(&down), hidden, "{restriction}");
            }
        }
    }

    /// REQ-ING-009, REQ-CAST-001, REQ-CORE-006. CR 106.6, 700.6, 700.12.
    #[test]
    fn mana_union_validates_all_arms_and_locks_in_the_chosen_type() {
        use crate::memory::ChoiceValue;
        let (mut w, id) = setup(&[
            json!({"mana":"{G}","spendOnly":["spell:creature-of-chosen-type","ability:outlaw","spell:historic"]}),
        ]);
        w.memories
            .get_mut_or_default(id)
            .set_persistent_choice("chosenType", ChoiceValue::CreatureType("Wizard".into()));
        let preview = w.available_pool(PLAYER, None);
        let unit = &preview.units()[0];
        let mut face = w.face(id).unwrap().clone();
        face.card_types = vec!["Creature".into()];
        face.subtypes = vec!["Wizard".into()];
        assert!(unit.allowed_for(&w.spell_purpose(PLAYER, id, Some(&face), false)));
        face.subtypes = vec!["Warlock".into()];
        assert!(!unit.allowed_for(&w.spell_purpose(PLAYER, id, Some(&face), false)));
        let card = w.zones.object(id).unwrap().card;
        let local = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        local.card_types.clone_from(&face.card_types);
        local.subtypes.clone_from(&face.subtypes);
        w.permanents.set_tapped(id, false).unwrap();
        assert!(unit.allowed_for(&w.ability_purpose(id)));
        let local = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        local.card_types = vec!["Artifact".into()];
        local.subtypes.clear();
        assert!(!unit.allowed_for(&w.ability_purpose(id)));
        assert!(unit.allowed_for(&w.spell_purpose(PLAYER, id, w.face(id), false)));
        assert!(!unit.allowed_for(&w.spell_purpose(PLAYER, id, w.face(id), true)));
        w.activate_mana_ability_with_output(PLAYER, id, "pay", 0)
            .unwrap();
        assert_eq!(preview.units(), w.mana_pool(PLAYER).units());
        for invalid in [
            json!([]),
            json!(["spell"]),
            json!(["spell", "spell"]),
            json!(["spell", "other"]),
            json!(["spell", false]),
            json!(["ability", "spell:subtype:not-a-type"]),
        ] {
            let (w, _) = setup(&[json!({"mana":"{G}","spendOnly":invalid})]);
            assert!(w.mana_sources(PLAYER).is_empty(), "{invalid}");
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 106.6, 607.2d.
    #[test]
    fn type_spending_is_bound_before_the_source_leaves() {
        use crate::memory::ChoiceValue;
        let (mut w, id) =
            setup(&[json!({"mana":"{U}","spendOnly":"spell:creature-of-chosen-type"})]);
        let mut face = w.face(id).unwrap().clone();
        face.card_types = vec!["Creature".into()];
        face.subtypes = vec!["Wizard".into()];
        let purpose = w.spell_purpose(PLAYER, id, Some(&face), false);
        assert!(!w.available_pool(PLAYER, None).units()[0].allowed_for(&purpose));
        w.memories
            .get_mut_or_default(id)
            .set_persistent_choice("chosenType", ChoiceValue::CreatureType("Wizard".into()));
        let preview = w.available_pool(PLAYER, None);
        assert!(preview.units()[0].allowed_for(&purpose));
        assert_eq!(
            w.mana_sources(PLAYER)[0].outputs[0].restrictions,
            preview.units()[0].restrictions
        );
        face.card_types = vec!["Kindred".into(), "Instant".into()];
        assert!(!preview.units()[0].allowed_for(&w.spell_purpose(PLAYER, id, Some(&face), false)));
        for (tag, allows_kindred) in [
            ("spell:of-chosen-type", true),
            ("spell:creature:wizard", false),
        ] {
            let (mut state, source) = setup(&[json!({"mana":"{G}","spendOnly":tag})]);
            state
                .memories
                .get_mut_or_default(source)
                .set_persistent_choice("chosenType", ChoiceValue::CreatureType("Wizard".into()));
            let purpose_kindred = state.spell_purpose(PLAYER, source, Some(&face), false);
            let pool = state.available_pool(PLAYER, None);
            assert!(pool.units()[0].allowed_for(&purpose));
            assert_eq!(
                pool.units()[0].allowed_for(&purpose_kindred),
                allows_kindred
            );
        }
        face.card_types = vec!["Creature".into()];
        face.subtypes = vec!["Frog".into()];
        assert!(!preview.units()[0].allowed_for(&w.spell_purpose(PLAYER, id, Some(&face), false)));
        w.activate_mana_ability_with_output(PLAYER, id, "pay", 0)
            .unwrap();
        w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(w.mana_pool(PLAYER).units(), preview.units());
        assert!(w.mana_pool(PLAYER).units()[0].allowed_for(&purpose));
    }

    /// REQ-ING-009, REQ-CAST-001, REQ-CORE-006. CR 106.6, 605.3a.
    #[test]
    fn planner_and_activation_share_spending_restrictions() {
        let output = json!({"chosenColor":"U","spendOnly":"spell:creature"});
        let (mut w, id) = setup(&[output.clone(), output]);
        let preview = w.available_pool(PLAYER, None);
        assert_eq!(preview.len(), 2);
        let sources = w.mana_sources(PLAYER);
        assert_eq!(sources.len(), 1);
        for unit in preview.units() {
            assert!(unit.allowed_for(&SpendPurpose::new(["spell", "spell:creature"])));
            assert!(!unit.allowed_for(&SpendPurpose::new(["spell", "spell:instant"])));
            assert!(!unit.allowed_for(&SpendPurpose::new(["ability"])));
            assert_eq!(sources[0].outputs[0].restrictions, unit.restrictions);
        }
        assert!(
            w.activate_mana_ability_with_output(PLAYER, id, "pay", 1)
                .is_err()
        );
        assert!(w.mana_pool(PLAYER).is_empty());
        assert!(!w.permanents.get(id).unwrap().status().tapped);
        w.activate_mana_ability_with_output(PLAYER, id, "pay", 0)
            .unwrap();
        assert_eq!(w.mana_pool(PLAYER).units(), preview.units());
        assert!(w.permanents.get(id).unwrap().status().tapped);
    }

    /// REQ-ING-009, REQ-CAST-001. CR 106.6.
    #[test]
    fn spending_depends_on_source_and_face() {
        let (w, id) = setup(&[json!({"mana":"{U}","spendOnly":"artifact:spell-or-ability"})]);
        let pool = w.available_pool(PLAYER, None);
        let unit = &pool.units()[0];
        assert!(unit.allowed_for(&w.ability_purpose(id)));
        assert!(unit.allowed_for(&w.spell_purpose(PLAYER, id, w.face(id), false)));
        assert!(!unit.allowed_for(&w.spell_purpose(PLAYER, id, w.face(id), true)));
        assert!(!unit.allowed_for(&SpendPurpose::new(["ability", "ability:land"])));
        let (w, id) = setup(&[json!({"mana":"{R}","spendOnly":"spell:instant-or-sorcery"})]);
        let pool = w.available_pool(PLAYER, None);
        let unit = &pool.units()[0];
        assert!(!unit.allowed_for(&w.ability_purpose(id)));
        for kind in ["spell:instant", "spell:sorcery"] {
            assert!(unit.allowed_for(&SpendPurpose::new(["spell", kind])));
        }
    }

    /// REQ-CAST-001, REQ-DSL-010. CR 608.2h. Two distinct
    /// activations retain different values when neither card remains.
    #[test]
    fn paid_object_values_belong_to_each_activation() {
        use crate::turn::HeartbeatHost;
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let key = "cost.object.sacrificed.power";
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities=serde_json::from_value(json!([{
            "kind":"ACTIVATED","abilityId":"pay","cost":[{"cost":"SACRIFICE","selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},"count":{"LITERAL":1}}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"MEMORY":key}},
                {"op":"IF","cond":{"pred":"COMPARE","cmp":"GE",
                    "lhs":{"MEMORY":"cost.object.sacrificed.type.elf"},"rhs":{"LITERAL":1}},
                  "then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]}]
        }])).unwrap();
        let mut c = ChoiceContext::auto_default();
        for power in [3, 7] {
            let victim = w.zones.contents(ZoneId::Library(PLAYER))[0];
            let card = w.zones.object(victim).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.power = Some(ValueExpressionAST::Literal(power));
            face.subtypes = vec![if power == 3 { "Elf" } else { "Goblin" }.into()];
            let permanent = w
                .move_card(
                    victim,
                    ZoneKind::Battlefield,
                    Some(PLAYER),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            let action = ChoiceResponse::Activate {
                object: id,
                ability_id: "pay".into(),
            };
            assert!(w.priority_actions(PLAYER).contains(&action));
            w.perform(PLAYER, &action, &mut c).unwrap();
            assert!(w.zones.object(permanent).is_none());
            let paid = w.play.stack.last().unwrap().id;
            assert_eq!(
                w.memories.get(paid).and_then(|m| m.choice(key)),
                Some(&crate::memory::ChoiceValue::Number(power))
            );
            let yard = w.zones.contents(ZoneId::Graveyard(PLAYER))[0];
            w.move_card(yard, ZoneKind::Library, None, ZoneChangeCause::Other)
                .unwrap();
        }
        assert!(w.memories.get(id).is_none_or(|m| m.choice(key).is_none()));
        // Last-in, first-out. The later Goblin does not match. The Elf
        // bonus still belongs to the first payment after both cards moved.
        for expected in [27, 34] {
            w.resolve_top(&mut c).unwrap();
            assert_eq!(w.game.player(PLAYER).unwrap().life(), expected);
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 605.1a, 602.2. A draw on
    /// REQ-CAST-001, REQ-ING-009. CR 601.2h, 605.1a, 701.17a–b.
    #[test]
    fn mill_payment_requires_the_full_library_count_and_uses_the_stack() {
        let (mut w, id) = setup(&[json!({"mana":"{U}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        let mill = |n| CostAST::Mill {
            amount: ValueExpressionAST::Literal(n),
        };
        a.base.is_mana_ability = Some(false);
        a.cost.push(mill(1));
        let top = w.zones.contents(ZoneId::Library(PLAYER))[0];
        let top_card = w.zones.object(top).unwrap().card;
        assert!(cost_node_is_late(&mill(1)));
        assert!(w.pay_cost_item(PLAYER, id, &mill(2)).is_err());
        assert_eq!(w.zones.contents(ZoneId::Library(PLAYER)), [top]);
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        let action = ChoiceResponse::Activate {
            object: id,
            ability_id: "pay".into(),
        };
        assert!(w.priority_actions(PLAYER).contains(&action));
        let mut choices = ChoiceContext::auto_default();
        w.perform(PLAYER, &action, &mut choices).unwrap();
        assert_eq!(w.play.stack.len(), 1);
        assert!(w.mana_pool(PLAYER).is_empty());
        let milled = w.zones.contents(ZoneId::Graveyard(PLAYER))[0];
        assert_eq!(w.zones.object(milled).unwrap().card, top_card);
        assert!(w.zones.contents(ZoneId::Library(PLAYER)).is_empty());
        w.resolve_top(&mut choices).unwrap();
        assert_eq!(w.mana_pool(PLAYER).len(), 1);
        w.permanents.set_tapped(id, false).unwrap();
        assert!(!w.priority_actions(PLAYER).contains(&action));
    }

    /// REQ-CAST-001, REQ-ING-009. CR 701.68.
    #[test]
    fn blight_payment_uses_a_controlled_creature_and_records_the_event() {
        let (mut w, id) = setup(&[json!({"mana":"{U}"})]);
        let cost = CostAST::Blight {
            amount: ValueExpressionAST::Literal(2),
        };
        assert!(!cost_node_is_late(&cost));
        assert!(w.pay_cost_item(PLAYER, id, &cost).is_err());
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Creature".into()];
        face.power = Some(ValueExpressionAST::Literal(9));
        face.toughness = Some(ValueExpressionAST::Literal(9));
        face.abilities=serde_json::from_value(json!([
            {"kind":"TRIGGERED","abilityId":"observe","trigger":{"mode":"EVENT","event":{"kind":"BLIGHT","subject":{"ref":"CONTROLLER"}}},
               "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":7}}]},
            {"kind":"ACTIVATED","abilityId":"buy","cost":[cost],"effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}}]}
        ])).unwrap();
        assert!(w.pay_cost_item(PlayerId::new(2), id, &cost).is_err());
        assert_eq!(w.events.markers().counter(id, "-1/-1"), 0);
        let action = ChoiceResponse::Activate {
            object: id,
            ability_id: "buy".into(),
        };
        assert!(w.priority_actions(PLAYER).contains(&action));
        let mut choices = ChoiceContext::auto_default();
        w.perform(PLAYER, &action, &mut choices).unwrap();
        assert_eq!(w.events.markers().counter(id, "-1/-1"), 2);
        assert_eq!(w.play.waiting.len(), 1);
        assert_eq!(w.play.waiting[0].1.base.ability_id, "observe");
        assert_eq!(w.game.player(PLAYER).unwrap().life(), 20);
        w.resolve_top(&mut choices).unwrap();
        assert_eq!(w.game.player(PLAYER).unwrap().life(), 23);
    }

    /// the same ability excludes it from mana actions even after a sacrifice.
    #[test]
    fn production_with_draw_waits_for_stack_resolution() {
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost.push(
            serde_json::from_value(
                json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}),
            )
            .unwrap(),
        );
        a.effect.push(
            serde_json::from_value(
                json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}),
            )
            .unwrap(),
        );
        assert!(World::fixed_production(a).is_err());
        a.base.is_mana_ability = Some(false);
        assert!(w.mana_sources(PLAYER).is_empty());
        assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
        let mut ctx = ChoiceContext::auto_default();
        w.perform(
            PLAYER,
            &ChoiceResponse::Activate {
                object: id,
                ability_id: "pay".into(),
            },
            &mut ctx,
        )
        .unwrap();
        assert!(w.permanents.get(id).is_none());
        assert_eq!(w.play.stack.len(), 1);
        assert!(w.mana_pool(PLAYER).is_empty());
        assert!(w.zones.contents(ZoneId::Hand(PLAYER)).is_empty());
        w.resolve_top(&mut ctx).unwrap();
        assert_eq!(w.mana_pool(PLAYER).len(), 1);
        assert_eq!(w.zones.contents(ZoneId::Hand(PLAYER)).len(), 1);
        assert!(w.play.stack.is_empty());
    }

    /// REQ-ING-009, REQ-CAST-001. CR 605.3b, 734.1.
    #[test]
    fn mandatory_mana_tail_resolves_once_after_payment() {
        let owner = json!({"ref":"CONTROLLER"});
        for (life, marker, tail) in [
            (
                28,
                0,
                json!({"op":"GAIN_LIFE","player":owner,"amount":{"LITERAL":4}}),
            ),
            (
                20,
                2,
                json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge","count":{"LITERAL":2}}),
            ),
        ] {
            let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
            let card = w.zones.object(id).unwrap().card;
            let AbilityAST::Activated(a) =
                &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
            else {
                unreachable!()
            };
            a.effect.push(serde_json::from_value(tail).unwrap());
            if life == 28 {
                a.effect.push(a.effect.last().unwrap().clone());
            }
            assert!(w.mana_sources(PLAYER).is_empty());
            assert!(
                w.activate_mana_ability_with_output(PLAYER, id, "pay", 1)
                    .is_err()
            );
            assert!(w.mana_pool(PLAYER).is_empty());
            assert!(w.zones.contents(ZoneId::Hand(PLAYER)).is_empty());
            let result = w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert!(!result.library_touching);
            assert!(w.zones.contents(ZoneId::Hand(PLAYER)).is_empty());
            assert!(w.permanents.get(id).is_some());
            assert_eq!(w.game.player(PLAYER).unwrap().life(), life);
            assert_eq!(w.events.markers().counter(id, "charge"), marker);
            assert_eq!(w.mana_pool(PLAYER).len(), 1);
            assert!(w.play.stack.is_empty());
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 605.3b. An output choice and its
    /// mandatory consequences form one activation, even after an input cost.
    #[test]
    fn paid_mana_tails_affect_the_source_payer_or_each_opponent_once() {
        use crate::mana::{ManaType, ManaUnit};
        let other = PlayerId::new(2);
        for (fee, life, markers, poison, gain, tail) in [
            (
                0,
                2,
                3,
                0,
                0,
                json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"coil","count":{"LITERAL":3}}),
            ),
            (
                2,
                0,
                3,
                0,
                0,
                json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"coil","count":{"LITERAL":3}}),
            ),
            (
                0,
                0,
                0,
                3,
                0,
                json!({"op":"PUT_COUNTERS","objects":{"ref":"CONTROLLER"},"kind":"poison","count":{"LITERAL":3}}),
            ),
            (
                0,
                0,
                0,
                0,
                3,
                json!({"op":"GAIN_LIFE","player":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":3}}),
            ),
        ] {
            let (mut w, id) = setup(&[json!({"mana":"{R}"})]);
            let card = w.zones.object(id).unwrap().card;
            let AbilityAST::Activated(a) =
                &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
            else {
                unreachable!()
            };
            if fee > 0 {
                a.cost.insert(
                    0,
                    serde_json::from_value(json!({"cost":"PAY_MANA","mana":"{2}"})).unwrap(),
                );
            } else if life > 0 {
                a.cost.push(
                    serde_json::from_value(json!({"cost":"PAY_LIFE","amount":{"LITERAL":life}}))
                        .unwrap(),
                );
            }
            let modes=["U","B"].map(|id|json!({"id":id,"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"chosenColor":id}}]}));
            a.effect=serde_json::from_value(json!([{"op":"CHOOSE_MODE","min":1,"max":1,"chooser":{"ref":"CONTROLLER"},"modes":modes},tail])).unwrap();
            for _ in 0..fee {
                assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
                assert_eq!(w.events.markers().counter(id, "coil"), 0);
                w.mana_pool_mut(PLAYER)
                    .add(ManaUnit::new(ManaType::Green, id));
            }
            assert!(w.production(id, "pay").is_some());
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert_eq!(w.mana_pool(PLAYER).len(), 1);
            assert_eq!(w.events.markers().counter(id, "coil"), markers);
            assert_eq!(w.game.player(PLAYER).unwrap().life(), 20 - life);
            assert_eq!(w.game.player(PLAYER).unwrap().counter("poison"), poison);
            assert_eq!(w.game.player(other).unwrap().life(), 20 + gain);
            assert!(w.play.stack.is_empty());
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 502.3, 605.3b.
    #[test]
    fn mana_production_consumes_one_untap() {
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        let rule = |which| {
            serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
            "effects":[{"type":"RULE","kind":"UNTAP_RULE","untaps":false,"objects":{"ref":"SELF"},"nextUntap":which}]})).unwrap()
        };
        a.effect.push(rule("UNKNOWN"));
        assert!(World::fixed_production(a).is_err());
        a.effect[1] = rule("CONTROLLER");
        assert!(w.mana_sources(PLAYER).is_empty());
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert!(w.untap_options(PLAYER).forced.is_empty());
        w.untap(PLAYER, &[], &mut ChoiceContext::auto_default())
            .unwrap();
        assert!(w.permanents.get(id).unwrap().status().tapped);
        assert_eq!(w.untap_options(PLAYER).forced, [id]);
    }

    /// REQ-ING-009, REQ-CORE-006. CR 605.3b.
    #[test]
    fn mana_damage_is_mandatory_but_not_a_cost() {
        let (mut w, id) = setup(&[json!({"mana":"{U}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.effect.push(serde_json::from_value(json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}})).unwrap());
        assert!(w.mana_sources(PLAYER).is_empty());
        assert_eq!(w.game.player(PLAYER).unwrap().life(), 20);
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.game.player(PLAYER).unwrap().life(), 18);
        assert_eq!(w.mana_pool(PLAYER).len(), 1);
        assert!(w.play.stack.is_empty());
    }

    /// REQ-ING-009, REQ-CAST-001. CR 602.5, 605.3b. Untapping the
    /// source never opens the unchosen branch of a shared turn limit.
    #[test]
    fn limited_mana_outputs_cannot_be_activated_independently() {
        use crate::mana::ManaType;
        for filter in [false, true] {
            let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
            let card = w.zones.object(id).unwrap().card;
            let AbilityAST::Activated(a) =
                &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
            else {
                unreachable!()
            };
            a.limits = Some(vec![ActivationLimit {
                group: None,
                per_turn: Some(1),
                per_game: None,
            }]);
            a.effect=serde_json::from_value(json!([{"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,
                "modes":[{"id":"G","effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"chosenColor":"G"}}]},
                {"id":"U","effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"chosenColor":"U"}}]}]}])).unwrap();
            if filter {
                a.cost.insert(
                    0,
                    serde_json::from_value(json!({"cost":"PAY_MANA","mana":"{1}"})).unwrap(),
                );
                assert!(w.available_mana_abilities(PLAYER).is_empty());
                w.mana_pool_mut(PLAYER)
                    .add(ManaUnit::new(ManaType::Red, id));
            }
            assert_eq!(w.available_mana_abilities(PLAYER), [(id, "pay".into())]);
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert_eq!(
                w.mana_pool(PLAYER).units(),
                [ManaUnit::new(ManaType::Green, id)]
            );
            assert!(w.permanents.get(id).unwrap().status().tapped);
            w.permanents.set_tapped(id, false).unwrap();
            assert!(w.available_mana_abilities(PLAYER).is_empty());
            assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
            assert!(!w.permanents.get(id).unwrap().status().tapped);
            assert_eq!(w.mana_pool(PLAYER).len(), 1);
        }
    }

    /// REQ-CAST-001, REQ-ING-009. CR 118.3, 605.3b.
    #[test]
    fn requires_distinct_sacrifices_before_production() {
        let (mut w, id) = setup(&[json!({"mana":"{U}{G}{U}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost=serde_json::from_value(json!([{"cost":"SACRIFICE","count":{"LITERAL":2},"selector":{"zones":["BATTLEFIELD"],"pred":"IS_PERMANENT"}}])).unwrap();
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
        assert!(w.mana_pool(PLAYER).is_empty());
        assert!(w.permanents.get(id).is_some());
        let other = w.library(PLAYER)[0];
        let moved = w
            .move_card(
                other,
                ZoneKind::Battlefield,
                Some(PLAYER),
                ZoneChangeCause::Other,
            )
            .unwrap();
        assert!(
            w.available_mana_abilities(PLAYER)
                .contains(&(id, "pay".into()))
        );
        assert!(w.mana_sources(PLAYER).iter().all(|s| s.source != id));
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert!(w.permanents.get(id).is_none());
        assert!(w.permanents.get(moved).is_none());
        assert_eq!(w.mana_pool(PLAYER).len(), 3);
    }

    /// REQ-ING-009, REQ-CAST-001. CR 605.3b, 106.6.
    #[test]
    fn counted_output_rechecks_the_live_battlefield() {
        let (mut w, id) = setup(&[json!({"mana":"{U}{G}","spendOnly":"spell"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.effect=serde_json::from_value(json!([{"op":"REPEAT","times":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"IS_PERMANENT"}},"body":a.effect}])).unwrap();
        assert_eq!(w.available_pool(PLAYER, None).len(), 2);
        let other = w.library(PLAYER)[0];
        w.move_card(
            other,
            ZoneKind::Battlefield,
            Some(PLAYER),
            ZoneChangeCause::Other,
        )
        .unwrap();
        assert_eq!(w.production(id, "pay").unwrap().len(), 4);
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.mana_pool(PLAYER).len(), 4);
        assert!(
            w.mana_pool(PLAYER)
                .units()
                .iter()
                .all(|u| !u.allowed_for(&SpendPurpose::new(["ability"])))
        );
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        let [fineprint_dsl::effect::Instruction::Repeat { times, .. }] = a.effect.as_mut_slice()
        else {
            unreachable!()
        };
        *times = serde_json::from_value(json!({"COUNT":{"zones":["HAND"]}})).unwrap();
        assert!(w.production(id, "pay").is_none());
    }

    /// REQ-ING-008, REQ-CORE-001. CR 605.3b, 608.2h.
    #[test]
    fn conditional_output_checks_post_tap_state_and_both_branches() {
        use crate::mana::ManaType;
        for (tapped, n) in [(true, 2), (false, 1)] {
            let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
            let card = w.zones.object(id).unwrap().card;
            let AbilityAST::Activated(a) =
                &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
            else {
                unreachable!()
            };
            let mut conditional = json!({"op":"IF","cond":{"pred":"CONTROLS","selector":{"zones":["BATTLEFIELD"],"pred":if tapped{"TAPPED"}else{"UNTAPPED"}}},
                "then":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}{U}"}}],
                "else":a.effect});
            a.effect = serde_json::from_value(json!([conditional])).unwrap();
            assert!(World::fixed_production(a).is_ok());
            for field in ["then", "else"] {
                let mut invalid = a.clone();
                conditional[field][0]["params"]["spendOnly"] = json!("spell");
                invalid.effect = serde_json::from_value(json!([conditional])).unwrap();
                assert!(World::fixed_production(&invalid).is_err());
                conditional[field][0]["params"]
                    .as_object_mut()
                    .unwrap()
                    .remove("spendOnly");
            }
            let expected = vec![
                if tapped {
                    ManaType::Blue
                } else {
                    ManaType::Green
                };
                n
            ];
            assert_eq!(w.production(id, "pay"), Some(expected.clone()));
            assert!(!w.permanents.get(id).unwrap().status().tapped);
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert_eq!(
                w.mana_pool(PLAYER).units(),
                expected
                    .into_iter()
                    .map(|color| ManaUnit::new(color, id))
                    .collect::<Vec<_>>()
            );
            assert!(w.permanents.get(id).unwrap().status().tapped);
        }
    }

    /// REQ-ING-008, REQ-CAST-001. CR 106.4, 605.3b, 608.2d.
    #[test]
    fn distributed_public_counts_sample_graveyards_at_payment() {
        use crate::choice::{ChoiceSession, Status};
        use crate::mana::ManaType;
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.effect=serde_json::from_value(json!([{"op":"REPEAT","times":{"COUNT":{"zones":["GRAVEYARD"]}},
            "body":[{"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,
            "modes":[{"id":"G","effect":a.effect},{"id":"U","effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}"}}]}]}]}])).unwrap();
        assert_eq!(w.production(id, "pay").unwrap().len(), 0);
        for (i, owner) in [PLAYER, PlayerId::new(2)].into_iter().enumerate() {
            let card = w.library(owner)[0];
            w.move_card(card, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            assert_eq!(w.production(id, "pay").unwrap().len(), i + 1);
        }
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.perform(
                PLAYER,
                &ChoiceResponse::Activate {
                    object: id,
                    ability_id: "pay".into(),
                },
                c,
            )
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let request = session.pending().unwrap().request_id;
        assert!(
            session
                .submit(request, ChoiceResponse::SelectModes { modes: vec![0] })
                .is_err()
        );
        session
            .submit(request, ChoiceResponse::SelectModes { modes: vec![1, 0] })
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("missing payment")
        };
        assert!(state.permanents.get(id).unwrap().status().tapped);
        assert_eq!(
            state.mana_pool(PLAYER).units(),
            [ManaType::Blue, ManaType::Green].map(|color| ManaUnit::new(color, id))
        );
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }

    /// REQ-ING-006, REQ-CAST-001. CR 702.142a, 702.177a, 702.178a.
    #[test]
    fn activated_conditions_gate_offers_and_execution() {
        use crate::designations::DesignationHost;
        for gate in ["speed", "boast", "exhaust"] {
            let (mut w, id) = setup(&[json!({"mana":"{W}"})]);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            let AbilityAST::Activated(a) = &mut face.abilities[0] else {
                unreachable!()
            };
            match gate {
                "speed" => {
                    a.base.condition = Some(
                        serde_json::from_value(
                            json!({"pred":"PLAYER_HAS_MAX_SPEED","player":{"ref":"CONTROLLER"}}),
                        )
                        .unwrap(),
                    )
                }
                "boast" => {
                    a.activate_only_if = Some(
                        serde_json::from_value(
                            json!({"pred":"HAS_DESIGNATION","kind":"attackedThisTurn"}),
                        )
                        .unwrap(),
                    );
                    a.limits = Some(serde_json::from_value(json!([{"perTurn":1}])).unwrap());
                }
                _ => a.limits = Some(serde_json::from_value(json!([{"perGame":1}])).unwrap()),
            }
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            w.set_speed(PLAYER, Some(3));
            let available = |w: &World| {
                w.available_mana_abilities(PLAYER)
                    .contains(&(id, "pay".into()))
            };
            if gate != "exhaust" {
                assert!(!available(&w));
                assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
                assert!(w.mana_pool(PLAYER).is_empty());
            }
            if gate == "boast" {
                w.play.attacked.insert(id);
            } else {
                w.set_speed(PLAYER, Some(4));
            }
            assert!(available(&w), "{gate}");
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            w.permanents.set_tapped(id, false).unwrap();
            assert_eq!(available(&w), gate == "speed");
            assert_eq!(w.mana_pool(PLAYER).len(), 1);
        }
    }

    /// REQ-ING-009, REQ-CORE-006. CR 107.1b, 605.3b.
    #[test]
    fn dynamic_production_uses_current_power_and_never_removes_mana() {
        for power in [-3, 0, 4] {
            let (mut w, id) = setup(&[json!({"mana":"{R}"})]);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec!["Creature".into()];
            face.power = Some(ValueExpressionAST::Literal(power));
            face.toughness = Some(ValueExpressionAST::Literal(4));
            let AbilityAST::Activated(a) = &mut face.abilities[0] else {
                unreachable!()
            };
            a.effect = serde_json::from_value(json!([{"op":"REPEAT","times":{"ATTR":{"ref":"SELF","attr":"POWER"}},"body":a.effect}])).unwrap();
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            let units = power.max(0) as usize;
            assert_eq!(w.production(id, "pay").unwrap().len(), units);
            assert_eq!(w.available_pool(PLAYER, None).len(), units);
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert_eq!(w.mana_pool(PLAYER).len(), units);
            assert!(w.permanents.get(id).unwrap().status().tapped);
        }
    }

    /// REQ-ING-009, REQ-CORE-006. CR 107.3d, 605.3b.
    #[test]
    fn x_counters_pay_a_single_chosen_amount() {
        use crate::choice::{ChoiceSession, Status};
        for (bonus, choose) in [(0, false), (1, false), (0, true)] {
            let times = if bonus == 0 {
                json!("X")
            } else {
                json!({"MATH":{"op":"ADD","lhs":"X","rhs":{"LITERAL":1}}})
            };
            let (mut w, id) = setup(&[json!({"mana":"{U}"})]);
            let card = w.zones.object(id).unwrap().card;
            let AbilityAST::Activated(a) =
                &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
            else {
                unreachable!()
            };
            a.cost.push(serde_json::from_value(json!({"cost":"REMOVE_COUNTERS","kind":"charge","from":{"ref":"SELF"},"amount":"X"})).unwrap());
            a.effect =
                serde_json::from_value(json!([{"op":"REPEAT","times":times,"body":a.effect}]))
                    .unwrap();
            if choose {
                let mut modes = json!([{"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,"modes":[
                    {"id":"U","effect":a.effect},
                    {"id":"G","effect":[{"op":"REPEAT","times":{"LITERAL":4},"body":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{G}"}}]}]}
                ]}]);
                a.effect = serde_json::from_value(modes.clone()).unwrap();
                assert!(World::fixed_production(a).is_err());
                modes[0]["modes"][1]["effect"][0]["times"] = times;
                a.effect = serde_json::from_value(modes).unwrap();
            }
            w.execute_one(GameEvent::AddCounters {
                target: CounterTarget::Object(id),
                kind: "charge".into(),
                amount: 3,
            })
            .unwrap();
            assert_eq!(w.production(id, "pay").unwrap().len(), 3 + bonus);
            assert!(w.mana_sources(PLAYER).is_empty());
            let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.perform(
                    PLAYER,
                    &ChoiceResponse::Activate {
                        object: id,
                        ability_id: "pay".into(),
                    },
                    c,
                )
            };
            for amount in [0, 2, 3] {
                let mut session = ChoiceSession::start(w.clone(), run).unwrap();
                let q = session.pending().unwrap();
                let mut answer = q.default_on_timeout.clone();
                let ChoiceResponse::ConfigureCosts { x, .. } = &mut answer else {
                    panic!("expected X")
                };
                *x = Some(amount);
                session.submit(q.request_id, answer).unwrap();
                if choose {
                    let request = session.pending().unwrap().request_id;
                    session
                        .submit(request, ChoiceResponse::SelectModes { modes: vec![1] })
                        .unwrap();
                }
                let Status::Done { state, .. } = session.status() else {
                    panic!("expected completion")
                };
                assert_eq!(
                    state.events.markers().counter(id, "charge"),
                    3 - amount as i64
                );
                let kind = if choose {
                    crate::mana::ManaType::Green
                } else {
                    crate::mana::ManaType::Blue
                };
                assert_eq!(
                    state.mana_pool(PLAYER).units(),
                    vec![ManaUnit::new(kind, id); amount as usize + bonus]
                );
                assert!(state.permanents.get(id).unwrap().status().tapped);
                let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
                assert_eq!(replay.state_hash(), session.state_hash());
            }
        }
    }

    /// REQ-ING-009, REQ-CORE-006. CR 605.3b. All units belong to the
    /// same activation, with their colors chosen together after payment.
    #[test]
    fn distributed_counter_mana_pays_one_input_and_chooses_exactly_x_colors() {
        use crate::choice::{ChoiceSession, Status};
        use crate::mana::ManaType;
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost=serde_json::from_value(json!([{"cost":"PAY_MANA","mana":"{1}"},{"cost":"REMOVE_COUNTERS","kind":"charge","amount":"X","from":{"ref":"SELF"}}])).unwrap();
        a.effect=serde_json::from_value(json!([{"op":"REPEAT","times":"X","body":[{"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,"modes":[{"id":"G","effect":a.effect},{"id":"U","effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}"}}]}]}]}])).unwrap();
        w.execute_one(GameEvent::AddCounters {
            target: CounterTarget::Object(id),
            kind: "charge".into(),
            amount: 4,
        })
        .unwrap();
        assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
        assert_eq!(w.events.markers().counter(id, "charge"), 4);
        w.mana_pool_mut(PLAYER)
            .add(ManaUnit::new(ManaType::Red, id));
        assert_eq!(w.production(id, "pay").unwrap().len(), 4);
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.perform(
                PLAYER,
                &ChoiceResponse::Activate {
                    object: id,
                    ability_id: "pay".into(),
                },
                c,
            )
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let q = session.pending().unwrap();
        let mut answer = q.default_on_timeout.clone();
        let ChoiceResponse::ConfigureCosts { x, .. } = &mut answer else {
            panic!("expected X")
        };
        *x = Some(3);
        session.submit(q.request_id, answer).unwrap();
        let q = session.pending().unwrap();
        assert_eq!((q.min, q.max), (3, 3));
        let request = q.request_id;
        assert!(
            session
                .submit(request, ChoiceResponse::SelectModes { modes: vec![0, 1] })
                .is_err()
        );
        session
            .submit(
                request,
                ChoiceResponse::SelectModes {
                    modes: vec![0, 1, 1],
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("expected completion")
        };
        assert_eq!(state.events.markers().counter(id, "charge"), 1);
        assert!(!state.permanents.get(id).unwrap().status().tapped);
        assert_eq!(
            state.mana_pool(PLAYER).units(),
            [ManaType::Green, ManaType::Blue, ManaType::Blue].map(|kind| ManaUnit::new(kind, id))
        );
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }

    /// REQ-ING-009, REQ-CORE-006. CR 106.3, 614.1c.
    #[test]
    fn chosen_color_is_read_from_the_entering_object() {
        use crate::mana::ManaType;
        let (mut w, id) = setup(&[json!({"chosenColor":"G","onlyChosenColor":true})]);
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
        w.memories
            .get_mut_or_default(id)
            .set_persistent_choice("chosenColor", crate::memory::ChoiceValue::Color("R".into()));
        assert!(w.available_pool(PLAYER, None).is_empty());
        assert!(w.mana_sources(PLAYER).is_empty());
        w.memories
            .get_mut_or_default(id)
            .set_persistent_choice("chosenColor", crate::memory::ChoiceValue::Color("G".into()));
        assert_eq!(w.available_mana_abilities(PLAYER), [(id, "pay".into())]);
        assert_eq!(w.mana_sources(PLAYER).len(), 1);
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(
            w.mana_pool(PLAYER).units(),
            [ManaUnit::new(ManaType::Green, id)]
        );
        let green = json!({"chosenColor":"G","onlyChosenColor":true});
        let (mut w, id) = setup(&[green.clone(), green.clone()]);
        w.memories
            .get_mut_or_default(id)
            .set_persistent_choice("chosenColor", crate::memory::ChoiceValue::Color("G".into()));
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.mana_pool(PLAYER).len(), 2);
        for extra in [
            json!({"chosenColor":"U","onlyChosenColor":true}),
            json!({"mana":"{G}"}),
        ] {
            for outputs in [[green.clone(), extra.clone()], [extra, green.clone()]] {
                let (bad, id) = setup(&outputs);
                assert!(bad.production(id, "pay").is_none());
            }
        }
        for invalid in [
            json!({"mana":"{G}","onlyChosenColor":true}),
            json!({"chosenColor":"U","onlyChosenColor":false}),
            json!({"chosenColor":"W","onlyChosenColor":1}),
        ] {
            let (bad, id) = setup(&[invalid]);
            assert!(bad.production(id, "pay").is_none());
        }
    }

    /// REQ-API-002, REQ-ING-009. CR 106.6, 605.3.
    #[test]
    fn fixed_tap_plans_select_a_single_paid_branch() {
        let (mut w, id) = setup(&[json!({"mana":"{U}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.effect=serde_json::from_value(json!([{"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,"modes":[
            {"id":"GG","effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{G}{G}","spendOnly":"spell"}}]},
            {"id":"UU","effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}{U}","spendOnly":"spell"}}]}
        ]}])).unwrap();
        let sources = w.mana_sources(PLAYER);
        assert_eq!(sources.len(), 1);
        assert_eq!(w.mana_output_count(PLAYER, id, "pay"), 2);
        let mut cost = ManaComponent {
            blue: 2,
            ..ManaComponent::default()
        };
        let previews = |cost: &ManaComponent, kind| {
            crate::mana::preview_auto_tap(
                w.mana_pool(PLAYER),
                &sources,
                cost,
                &SpendPurpose::new([kind]),
                3,
            )
        };
        let plans = previews(&cost, "spell");
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].activations[0].output, 1);
        assert!(previews(&cost, "ability").is_empty());
        cost.green = 1;
        assert!(previews(&cost, "spell").is_empty());
        assert!(
            w.activate_mana_ability_with_output(PLAYER, id, "pay", 2)
                .is_err()
        );
        assert!(!w.permanents.get(id).unwrap().status().tapped);
        w.activate_mana_ability_with_output(PLAYER, id, "pay", 1)
            .unwrap();
        assert_eq!(w.mana_pool(PLAYER).units(), plans[0].produced);
        assert!(w.permanents.get(id).unwrap().status().tapped);
    }

    /// REQ-ING-009, REQ-CORE-006. CR 605.3b, 608.2d.
    #[test]
    fn choice_after_payment_is_atomic_and_replayable() {
        use crate::{
            choice::{ChoiceSession, Status},
            mana::ManaType,
        };
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost.push(
            serde_json::from_value(json!({"cost":"PAY_LIFE","amount":{"LITERAL":2}})).unwrap(),
        );
        a.effect=serde_json::from_value(json!([{"op":"CHOOSE_MODE","chooser":{"ref":"CONTROLLER"},"min":1,"max":1,
            "modes":[{"id":"G","effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{G}","spendOnly":"spell"}}]},
            {"id":"UU","effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}{U}","spendOnly":"spell"}}]}]}])).unwrap();
        assert_eq!(w.available_mana_abilities(PLAYER), [(id, "pay".into())]);
        assert!(w.mana_sources(PLAYER).is_empty());
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.perform(
                PLAYER,
                &ChoiceResponse::Activate {
                    object: id,
                    ability_id: "pay".into(),
                },
                c,
            )
        };
        for (index, color, count) in [(0, ManaType::Green, 1), (1, ManaType::Blue, 2)] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let q = session.pending().unwrap().request_id;
            assert!(
                session
                    .submit(q, ChoiceResponse::SelectModes { modes: vec![2] })
                    .is_err()
            );
            session
                .submit(q, ChoiceResponse::SelectModes { modes: vec![index] })
                .unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("mana activation did not complete")
            };
            assert_eq!(state.game.player(PLAYER).unwrap().life(), 18);
            assert!(state.permanents.get(id).unwrap().status().tapped);
            assert_eq!(state.mana_pool(PLAYER).len(), count);
            for unit in state.mana_pool(PLAYER).units() {
                assert_eq!(unit.mana_type, color);
                assert!(!unit.allowed_for(&SpendPurpose::new(["ability"])));
            }
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(replay.state_hash(), session.state_hash());
        }
    }

    /// REQ-ING-008, REQ-DSL-015. CR 106.6. Never ignore unknown restrictions.
    #[test]
    fn malformed_outputs_never_fund_a_payment() {
        for outputs in [
            vec![json!({"mana":"{U}","spendOnly":"other"})],
            vec![json!({"mana":"{G}","spendOnly":true})],
            vec![json!({"mana":"{R}","spendOnly":"ability","exceptNonartifactSpells":true})],
            vec![json!({"mana":"{C}","unknown":1})],
            vec![
                json!({"mana":"{C}"}),
                json!({"mana":"{U}","spendOnly":"spell"}),
            ],
        ] {
            let (w, id) = setup(&outputs);
            assert!(w.production(id, "pay").is_none());
            assert!(w.mana_sources(PLAYER).is_empty());
            assert!(w.available_pool(PLAYER, None).is_empty());
        }
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 118.9a, 601.2b,f. An
    /// external alternative competes with the spell's own price. An
    /// additional cost applies to both routes, exactly once.
    #[test]
    fn granted_alternative_shares_the_payment_choice() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, source) = super::super::host_tests::world(1, 1);
        let id = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        f.card_types = vec!["Instant".into()];
        f.subtypes.clear();
        f.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{8}").unwrap());
        f.abilities = serde_json::from_value(json!([{
            "kind":"STATIC","abilityId":"printed","functionsIn":["STACK"],"effects":[
              {"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE",
                "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":7}}]}]
        },{
            "kind":"STATIC","abilityId":"extra","functionsIn":["STACK"],"effects":[
              {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.extra",
                "optional":false,"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]}]
        }]))
        .unwrap();
        let grant_card = w.zones.object(source).unwrap().card;
        let set = |w: &mut World, origin: &str, kind: &str| {
            let f = &mut Arc::make_mut(&mut w.defs)
                .get_mut(&grant_card)
                .unwrap()
                .faces[0];
            f.abilities=serde_json::from_value(json!([{
               "kind":"STATIC","abilityId":"offer","effects":[
                {"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE",
                 "players":{"ref":"CONTROLLER"},"spells":{"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":kind}},
                 "castOrigin":origin,"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]}]
            }])).unwrap();
            w.play.rules = w.live_rules().unwrap();
        };
        let alt = CastRequest {
            caster: PLAYER,
            object: id,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "ALTERNATIVE".into(),
            },
        };
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        for (origin, ty) in [
            ("EXILE", "Instant"),
            ("HAND", "Sorcery"),
            ("UNKNOWN", "Instant"),
        ] {
            set(&mut w, origin, ty);
            assert_eq!(w.keyword_cost_spec(&alt).alternative_costs.len(), 1);
        }
        set(&mut w, "HAND", "Instant");
        assert_eq!(w.keyword_cost_spec(&alt).alternative_costs.len(), 2);
        assert_eq!(
            w.cast_candidates(PLAYER)
                .iter()
                .filter(|c| c.object == id && c.cast_mode == "ALTERNATIVE")
                .count(),
            1
        );
        let run = |world: &mut World, c: &mut ChoiceContext<'_>| world.cast(&alt, c);
        for (index, total) in [(0, 12), (1, 17)] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let first = session.pending().unwrap();
            let mut answer = first.default_on_timeout.clone();
            let ChoiceResponse::ConfigureCosts { alternative, .. } = &mut answer else {
                panic!("single fee choice")
            };
            *alternative = Some(index);
            session.submit(first.request_id, answer).unwrap();
            for _ in 0..8 {
                let Some(next) = session.pending() else { break };
                session.submit_default(next.request_id).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("unfinished")
            };
            assert_eq!(state.game.player(PLAYER).unwrap().life(), total);
            assert_eq!(state.play.stack.len(), 1);
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(replay.state_hash(), session.state_hash());
        }
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        f.abilities.remove(0);
        assert!(
            w.cast_candidates(PLAYER)
                .iter()
                .any(|c| c.object == id && c.cast_mode == "ALTERNATIVE")
        );
        set(&mut w, "EXILE", "Instant");
        assert!(
            !w.cast_candidates(PLAYER)
                .iter()
                .any(|c| c.object == id && c.cast_mode == "ALTERNATIVE")
        );
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 118.8a, 118.9a, 601.2b, 601.2f.
    #[test]
    fn choose_one_alternative_and_pay_all_mandatory_items() {
        let (mut w, _) = super::super::host_tests::world(1, 1);
        let id = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        f.card_types = vec!["Instant".into()];
        f.subtypes.clear();
        f.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{8}").unwrap());
        f.abilities=[
            json!({"kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE","cost":[{"cost":"PAY_MANA","mana":"{6}"}]}),
            json!({"kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":5}}]}),
            json!({"kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.a2","optional":false,"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]}),
            json!({"kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.a3","optional":true,"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":3}}]}),
        ].into_iter().enumerate().map(|(i,mut effect)|{
            effect["type"]=json!("RULE");
            serde_json::from_value(json!({"kind":"STATIC","abilityId":format!("a{i}"),"functionsIn":["STACK"],"effects":[effect]})).unwrap()
        }).collect();
        let request = |mode: &str| CastRequest {
            caster: PLAYER,
            object: id,
            kind: CastKind::Spell {
                cast_mode: mode.into(),
                face_index: 0,
            },
        };
        let normal = request("NORMAL");
        let alt = request("ALTERNATIVE");
        assert!(!w.affordable(&normal));
        assert!(w.affordable(&alt));
        assert!(
            w.cast_candidates(PLAYER)
                .iter()
                .any(|c| c.object == id && c.cast_mode == "ALTERNATIVE")
        );
        let spec = w.keyword_cost_spec(&alt);
        assert_eq!(spec.alternative_costs.len(), 2);
        assert_eq!(spec.additional_costs, ["ADDITIONAL.a3"]);
        assert_eq!(w.default_cost(&alt, &[], &spec), Some((1, None)));
        let mut selected = CostChoice::default();
        assert_eq!(w.extra_nodes(&alt, &[], &selected).len(), 1);
        selected.additional.push(0);
        assert_eq!(w.extra_nodes(&alt, &[], &selected).len(), 2);
        assert!(matches!(
            w.cost_nodes(&alt, Some(1)).as_slice(),
            [CostAST::PayLife { .. }]
        ));

        use crate::choice::{ChoiceSession, Status};
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&alt, c);
        for (choice, extra, life) in [(1, false, 14), (1, true, 11), (0, true, 20)] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let first = session.pending().unwrap();
            let mut answer = first.default_on_timeout.clone();
            let ChoiceResponse::ConfigureCosts {
                alternative,
                additional,
                ..
            } = &mut answer
            else {
                panic!("cost choices")
            };
            *alternative = Some(choice);
            if extra {
                additional.push(0);
            }
            session.submit(first.request_id, answer).unwrap();
            for _ in 0..8 {
                let Some(next) = session.pending() else { break };
                session.submit_default(next.request_id).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("cast did not complete")
            };
            assert_eq!(state.game.player(PLAYER).unwrap().life(), life);
            assert_eq!(state.play.stack.is_empty(), choice == 0);
            assert_eq!(
                state.zones.contents(ZoneId::Hand(PLAYER)).len(),
                usize::from(choice == 0)
            );
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(replay.state_hash(), session.state_hash());
        }
    }

    /// REQ-ING-005, REQ-CAST-001. CR 118.9, 601.2, 702.138. Both
    /// mana and the other graveyard cards are required for this alternative.
    #[test]
    fn escape_needs_other_cards_and_mana_in_one_cast() {
        use crate::mana::ManaType;
        let (mut w, permanent) = super::super::host_tests::world(1, 3);
        let hand = w.zones.contents(ZoneId::Hand(PLAYER));
        let card = w.zones.object(hand[0]).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{8}").unwrap());
        face.abilities=serde_json::from_value(json!([{
            "kind":"KEYWORD","abilityId":"grave","keyword":"ESCAPE","params":{
                "cost":[{"cost":"PAY_MANA","mana":"{1}"},{"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD",
                    "selector":{"zones":["GRAVEYARD"],"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}},
                    "count":{"LITERAL":2}}]
            }
        },{
            "kind":"REPLACEMENT","abilityId":"arrive",
            "condition":{"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"costPaid.escape"},"rhs":{"LITERAL":1}},
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":3}}]
        }])).unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        let id = w
            .move_card(hand[0], ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        w.move_card(hand[1], ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let req = CastRequest {
            caster: PLAYER,
            object: id,
            kind: CastKind::Spell {
                cast_mode: "ESCAPE".into(),
                face_index: 0,
            },
        };
        w.play.rules = w.live_rules().unwrap();
        w.mana_pool_mut(PLAYER)
            .add(ManaUnit::new(ManaType::Green, permanent));
        assert!(!w.affordable(&req));
        assert!(w.zones.contents(ZoneId::Exile).is_empty());
        w.move_card(hand[2], ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(w.affordable(&req));
        let mut choices = ChoiceContext::auto_default();
        w.cast(&req, &mut choices).unwrap();
        assert_eq!(w.play.stack.len(), 1);
        assert_eq!(w.zones.object(w.play.stack[0].id).unwrap().card, card);
        assert_eq!(w.zones.contents(ZoneId::Exile).len(), 2);
        assert!(w.zones.contents(ZoneId::Graveyard(PLAYER)).is_empty());
        assert!(w.mana_pool(PLAYER).is_empty());
        // CR 702.138b–c. Only the permanent created by this spell escaped.
        w.resolve_top(&mut choices).unwrap();
        let entrant = w.zones.object_of_card(card).unwrap();
        let view = crate::interp::InterpEnv::object(&w, entrant).unwrap();
        assert_eq!(view.counters.get("charge"), Some(&3));
        let exiled = w
            .move_card(entrant, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(World::put_onto_battlefield(&mut w, &mut choices, PLAYER, exiled).unwrap());
        let other = w.zones.object_of_card(card).unwrap();
        let returned = crate::interp::InterpEnv::object(&w, other).unwrap();
        assert!(!returned.counters.contains_key("charge"));
    }

    /// REQ-CAST-002, CR 601.2b–c, 702.33, 707.10.
    #[test]
    fn req_cast_002_kicker_target_branches_survive_copy_and_replay() {
        use crate::choice::{ChoicePayload, ChoiceSession, Status};
        use crate::mana::ManaType;

        let (mut w, source) = super::super::host_tests::world(2, 1);
        let id = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Instant".into()];
        face.subtypes.clear();
        face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
        face.abilities = serde_json::from_value(json!([
            {"kind":"KEYWORD","keyword":"KICKER","abilityId":"extra",
             "params":{"cost":[{"cost":"PAY_MANA","mana":"{G}"}],"multi":false}},
            {"kind":"SPELL","abilityId":"spell","targets":[
                {"slot":0,"ifCost":"NOT_KICKED","min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_CARD_OR_TOKEN"}},
                {"slot":1,"ifCost":"KICKED","min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}
            ],"effect":[{
                "op":"IF","cond":{"pred":"COMPARE","lhs":{"MEMORY":"costPaid.kicker"},"cmp":"GE","rhs":{"LITERAL":1}},
                "then":[{"op":"GAIN_LIFE","player":{"ref":"TARGET","slot":1},"amount":{"LITERAL":1}}],
                "else":[{"op":"TAP_OR_UNTAP","objects":{"ref":"TARGET","slot":0},"action":"UNTAP"}]
            }]}
        ])).unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        w.play.rules = w.live_rules().unwrap();
        let req = CastRequest {
            caster: PLAYER,
            object: id,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        let mut only_kicked = w.clone();
        only_kicked
            .move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(!only_kicked.affordable_with(&req, 0, None));
        only_kicked
            .mana_pool_mut(PLAYER)
            .add(ManaUnit::new(ManaType::Green, source));
        assert!(only_kicked.affordable_with(&req, 0, None));
        let spec = only_kicked.keyword_cost_spec(&req);
        assert_eq!(
            only_kicked.default_additional(&req, &[], &spec, None),
            vec![0]
        );

        w.mana_pool_mut(PLAYER)
            .add(ManaUnit::new(ManaType::Green, source));
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&req, c);
        for active in [0usize, 1] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let first = session.pending().unwrap();
            let mut answer = first.default_on_timeout.clone();
            let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer else {
                panic!("expected optional cost");
            };
            assert!(additional.is_empty());
            if active == 1 {
                additional.push(0);
            }
            session.submit(first.request_id, answer).unwrap();
            let ChoicePayload::ChooseTargets { slots, .. } = &session.pending().unwrap().payload
            else {
                panic!("expected targets");
            };
            assert_eq!(slots.len(), 2);
            assert_eq!(slots[active].min, 1);
            assert_eq!(slots[1 - active].max, 0);
            assert!(slots[1 - active].legal.is_empty());
            for _ in 0..10 {
                let Some(next) = session.pending() else { break };
                session.submit_default(next.request_id).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("incomplete payment")
            };
            let entry = &state.play.stack[0];
            assert_eq!(entry.targets.len(), 1);
            assert_eq!(entry.targets[0].slot, active as u32);
            let slots = crate::casting::CopyState::target_slots(state, entry.id, PLAYER);
            assert_eq!(slots[active].min, 1);
            assert_eq!(slots[1 - active].max, 0);
            assert!(slots[1 - active].candidates.is_empty());
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
        }
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 702.33a–d. Independent and
    /// repeated payments retain their individual links and a shared count.
    #[test]
    fn paired_kicker_and_multikicker_pay_actual_fees() {
        use crate::choice::{ChoiceSession, Status};
        use crate::mana::ManaType;
        for fees in [
            vec!["{G}", "{2}"],
            vec!["{G}", "{G}"],
            vec!["{G}"],
            vec!["{2}"],
        ] {
            let multi = fees.len() == 1;
            let (mut w, source) = super::super::host_tests::world(1, 1);
            let id = w.zones.contents(ZoneId::Hand(PLAYER))[0];
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
            face.abilities = fees
                .iter()
                .enumerate()
                .map(|(i, mana)| {
                    serde_json::from_value(json!({
                       "kind":"KEYWORD","keyword":"KICKER","abilityId":format!("k{i}"),
                       "params":{"cost":[{"cost":"PAY_MANA","mana":mana}],"multi":multi}
                    }))
                    .unwrap()
                })
                .collect();
            for (i, fee) in fees.iter().enumerate() {
                face.abilities.push(serde_json::from_value(json!({
                    "kind":"TRIGGERED","abilityId":format!("history{i}"),"effect":[],
                    "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
                    "interveningIf":{"pred":"COMPARE","lhs":{"MEMORY":format!("costPaid.kicker.{fee}")},"cmp":"GE","rhs":{"LITERAL":1}}
                })).unwrap());
            }
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            w.begin_phase(Phase::PrecombatMain).unwrap();
            for _ in 0..3 {
                w.mana_pool_mut(PLAYER)
                    .add(ManaUnit::new(ManaType::Green, source));
            }
            w.play.rules = w.live_rules().unwrap();
            let req = CastRequest {
                caster: PLAYER,
                object: id,
                kind: CastKind::Spell {
                    cast_mode: "NORMAL".into(),
                    face_index: 0,
                },
            };
            let labels = w.keyword_cost_spec(&req).additional_costs;
            if multi {
                assert_eq!(labels, ["KICKER"; 3]);
            } else {
                assert_eq!(
                    labels,
                    fees.iter()
                        .map(|fee| format!("KICKER {fee}"))
                        .collect::<Vec<_>>()
                );
            }
            let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&req, c);
            for slots in [vec![], vec![0], vec![1], vec![0, 1], vec![0, 1, 2]] {
                if slots.len() > labels.len() {
                    continue;
                }
                let chosen: Vec<_> = slots
                    .iter()
                    .map(|&i| fees[if multi { 0 } else { i as usize }])
                    .collect();
                let cost: usize = chosen
                    .iter()
                    .map(|fee| if *fee == "{2}" { 2 } else { 1 })
                    .sum();
                let mut session = ChoiceSession::start(w.clone(), run).unwrap();
                let first = session.pending().unwrap();
                let crate::choice::ChoicePayload::ChooseCostsAndX {
                    additional_costs, ..
                } = &first.payload
                else {
                    panic!("cost announcement")
                };
                // Three mana: a repeated cost is listed as often as it can be paid.
                let listed = if multi && fees[0] == "{2}" {
                    1
                } else {
                    labels.len()
                };
                assert_eq!(additional_costs.len(), listed);
                if slots.iter().any(|&i| i as usize >= listed) {
                    continue;
                }
                let mut answer = first.default_on_timeout.clone();
                let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer else {
                    panic!("cost announcement")
                };
                assert!(additional.is_empty());
                *additional = slots;
                session.submit(first.request_id, answer).unwrap();
                for _ in 0..10 {
                    let Some(next) = session.pending() else { break };
                    session.submit_default(next.request_id).unwrap();
                }
                let Status::Done { state, .. } = session.status() else {
                    panic!("incomplete payment")
                };
                let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
                assert_eq!(replay.state_hash(), session.state_hash());
                assert_eq!(state.mana_pool(PLAYER).len(), 3 - cost);
                let history = state
                    .memories
                    .get(state.play.stack[0].id)
                    .and_then(|m| m.spell_history())
                    .unwrap();
                assert_eq!(keywords::paid_times(history, "kicker"), chosen.len() as u64);
                for fee in &fees {
                    assert_eq!(
                        keywords::paid_times(history, &format!("kicker.{fee}")),
                        chosen.iter().filter(|x| *x == fee).count() as u64
                    );
                }
            }
        }
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 702.174a–m. The recipient is
    /// chosen once, including an entry trigger that outlives its source.
    /// REQ-EVENT-002, REQ-CAST-002. CR 700.17 counts the announcement, not the modes.
    #[test]
    fn req_event_002_dilemma_counts_a_modal_cast_once() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, source) = super::super::host_tests::world(2, 1);
        let id = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let watcher = w.zones.object(source).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&watcher).unwrap().faces[0].abilities=serde_json::from_value(json!([{
            "kind":"TRIGGERED","abilityId":"watch","trigger":{"mode":"EVENT","event":{"kind":"FACED_DILEMMA","subject":{"ref":"CONTROLLER"}}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"MEMORY":"controller.dilemmas"}}]
        }])).unwrap();
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Instant".into()];
        face.subtypes.clear();
        face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
        let gain = |id: &str, n: i64| json!({"id":id,"effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":n}}]});
        face.abilities =
            serde_json::from_value(json!([{"kind":"SPELL","abilityId":"modal","effect":[],
          "modes":{"min":2,"max":2,"modes":[gain("a",3),gain("b",5)]}}]))
            .unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        let req = CastRequest {
            caster: PLAYER,
            object: id,
            kind: CastKind::Spell {
                cast_mode: "NORMAL".into(),
                face_index: 0,
            },
        };
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&req, c);
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        while let Some(next) = session.pending() {
            session.submit_default(next.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("modal cast failed")
        };
        assert_eq!(state.play.stack.len(), 1);
        assert_eq!(state.play.dilemmas.get(&PLAYER), Some(&1));
        assert_eq!(state.play.waiting.len(), 1);
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
        let mut live = state.clone();
        live.begin_turn(PlayerId::new(2)).unwrap();
        assert!(live.play.dilemmas.is_empty());
    }

    #[test]
    fn gift_targets_and_recipient_follow_the_announced_payment() {
        use crate::choice::{ChoiceSession, Status};
        let opponent = PlayerId::new(2);
        for permanent in [false, true] {
            let (mut w, _) = super::super::host_tests::world(2, 1);
            let id = w.zones.contents(ZoneId::Hand(PLAYER))[0];
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec![if permanent { "Artifact" } else { "Instant" }.into()];
            face.subtypes.clear();
            face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
            let mut abilities = vec![
                json!({"kind":"KEYWORD","keyword":"GIFT","abilityId":"promise","params":{"kind":"CARD","permanent":permanent}}),
            ];
            if !permanent {
                abilities.push(json!({"kind":"SPELL","abilityId":"effect","targets":[
                    {"slot":0,"ifCost":"GIFT","min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}],
                    "effect":[{"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"costPaid.gift"},"rhs":{"LITERAL":1}},
                        "then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}}]}]}));
            }
            face.abilities = serde_json::from_value(json!(abilities)).unwrap();
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            w.begin_phase(Phase::PrecombatMain).unwrap();
            let req = CastRequest {
                caster: PLAYER,
                object: id,
                kind: CastKind::Spell {
                    cast_mode: "NORMAL".into(),
                    face_index: 0,
                },
            };
            let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&req, c);
            for pay in [false, true] {
                let mut session = ChoiceSession::start(w.clone(), run).unwrap();
                let first = session.pending().expect("gift option");
                let mut answer = first.default_on_timeout.clone();
                let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer else {
                    panic!("missing cost prompt")
                };
                assert!(additional.is_empty());
                if pay {
                    additional.push(0);
                }
                session.submit(first.request_id, answer).unwrap();
                for _ in 0..6 {
                    let Some(next) = session.pending() else { break };
                    session.submit_default(next.request_id).unwrap();
                }
                let Status::Done { state, .. } = session.status() else {
                    panic!("pending gift")
                };
                let mut live = state.clone();
                assert_eq!(
                    live.play.stack[0].targets.len(),
                    usize::from(pay && !permanent)
                );
                let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
                assert_eq!(replay.state_hash(), session.state_hash());
                let mut ctx = ChoiceContext::auto_default();
                live.resolve_top(&mut ctx).unwrap();
                if permanent {
                    let object = live.zones.object_of_card(card).unwrap();
                    live.stack_waiting(&[PLAYER, opponent], &mut ctx).unwrap();
                    assert_eq!(live.play.stack.len(), usize::from(pay));
                    if pay {
                        live.move_card(object, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                            .unwrap();
                        live.resolve_top(&mut ctx).unwrap();
                    }
                }
                assert_eq!(
                    live.zones.contents(ZoneId::Hand(opponent)).len(),
                    usize::from(pay)
                );
                assert_eq!(
                    live.game.player(PLAYER).unwrap().life(),
                    if pay && !permanent { 23 } else { 20 }
                );
            }
        }
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 118.8, 601.2b, 601.2f, 601.2h, 734.1.
    #[test]
    fn object_discounts_scale_one_payment_and_do_not_consume_x() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, _) = super::super::host_tests::world(1, 4);
        let id = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Instant".into()];
        face.subtypes.clear();
        face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{6}").unwrap());
        face.abilities = serde_json::from_value(json!([
            {"kind":"STATIC","abilityId":"unit","functionsIn":["STACK"],"effects":[
                {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.unit",
                "optional":true,"perObjectReduction":2,
                "cost":[{"cost":"EXILE_FROM_ZONE","zone":"HAND","count":{"LITERAL":1},
                    "selector":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}}]}
            ]}
        ]))
        .unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        let req = CastRequest {
            caster: PLAYER,
            object: id,
            kind: CastKind::Spell {
                cast_mode: "NORMAL".into(),
                face_index: 0,
            },
        };
        let spec = w.announced_spec(&req, &[]);
        assert_eq!(spec.additional_costs.len(), 3);
        assert_eq!(spec.x_range, None);
        assert!(w.affordable_with(&req, 0, None));
        let mut invalid = w.additional_rules(&req).pop().unwrap();
        invalid.params.insert("perObjectReduction".into(), json!(0));
        assert!(!printed_addition_params(&invalid));
        invalid.params.insert("perObjectReduction".into(), json!(2));
        invalid.cost = Some(vec![CostAST::TapSource]);
        assert!(!printed_addition_params(&invalid));
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&req, c);
        for count in [0, 1, 2, 3] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let first = session.pending().unwrap();
            let mut answer = first.default_on_timeout.clone();
            let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer else {
                panic!("missing scaled payment")
            };
            assert_eq!(*additional, [0, 1, 2]);
            *additional = (0..count).collect();
            let nodes = w.extra_nodes(
                &req,
                &[],
                &CostChoice {
                    additional: additional.clone(),
                    ..Default::default()
                },
            );
            if count == 0 {
                assert!(nodes.is_empty());
            } else {
                assert!(
                    matches!(nodes.as_slice(), [CostAST::ExileFromZone {count:Some(ValueExpressionAST::Literal(n)), ..}] if *n==i64::from(count))
                );
            }
            session.submit(first.request_id, answer).unwrap();
            for _ in 0..8 {
                let Some(next) = session.pending() else {
                    break;
                };
                session.submit_default(next.request_id).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("unfinished")
            };
            let success = count == 3;
            assert_eq!(state.play.stack.len(), usize::from(success));
            assert_eq!(
                state.zones.contents(ZoneId::Exile).len(),
                if success { 3 } else { 0 }
            );
            assert_eq!(
                state.zones.contents(ZoneId::Hand(PLAYER)).len(),
                if success { 0 } else { 4 }
            );
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(replay.state_hash(), session.state_hash());
        }
    }

    /// REQ-CAST-002. CR 602.2b. The stack entry retains its own payment.
    #[test]
    fn req_cast_002_mana_source_origin_on_activation() {
        use crate::mana::{ManaType, ManaUnit};
        for tagged in [false, true] {
            let (mut w, field) = super::super::host_tests::world(0, 0);
            let producer = w.zones.object(field).unwrap().card;
            let f = &mut Arc::make_mut(&mut w.defs).get_mut(&producer).unwrap().faces[0];
            f.card_types = vec!["Artifact".into()];
            f.subtypes.clear();
            if tagged {
                f.subtypes.push("Treasure".into());
            }
            f.abilities=serde_json::from_value(json!([
                {"kind":"ACTIVATED","abilityId":"use","cost":[{"cost":"PAY_MANA","mana":"{R}"}],
                 "effect":[{"op":"IF","cond":{"pred":"COMPARE","cmp":"GE",
                    "lhs":{"MEMORY":"activation.manaFrom.treasure"},"rhs":{"LITERAL":1}},
                    "then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}}]}]}
            ])).unwrap();
            w.game
                .stamp_object(field, crate::layers::StampReason::EntersZone)
                .unwrap();
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            w.begin_phase(Phase::PrecombatMain).unwrap();
            let mut unit = ManaUnit::new(ManaType::Red, field);
            unit.riders.extend(w.mana_origins(field));
            w.mana_pool_mut(PLAYER).add(unit);
            let req = CastRequest {
                caster: PLAYER,
                object: field,
                kind: CastKind::Ability {
                    ability_id: "use".into(),
                },
            };
            w.cast(&req, &mut ChoiceContext::auto_default()).unwrap();
            w.move_card(field, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
            assert_eq!(
                w.game.player(PLAYER).unwrap().life(),
                if tagged { 23 } else { 20 }
            );
        }
    }

    #[test]
    fn req_cast_002_mana_source_origin_survives_departure() {
        for tagged in [false, true] {
            let (mut w, field) = super::super::host_tests::world(0, 1);
            let spell = w.zones.contents(ZoneId::Hand(PLAYER))[0];
            let source = w.zones.object(spell).unwrap().card;
            let producer = w.zones.object(field).unwrap().card;
            let defs = Arc::make_mut(&mut w.defs);
            let f = &mut defs.get_mut(&producer).unwrap().faces[0];
            f.card_types = vec!["Artifact".into()];
            f.subtypes.clear();
            if tagged {
                f.subtypes.push("Treasure".into());
            }
            f.abilities=serde_json::from_value(json!([
                {"kind":"ACTIVATED","abilityId":"gem","isManaAbility":true,
                 "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{R}"}}]}
            ])).unwrap();
            let face = &mut defs.get_mut(&source).unwrap().faces[0];
            face.card_types = vec!["Instant".into()];
            face.subtypes.clear();
            face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{R}").unwrap());
            face.abilities=serde_json::from_value(json!([
                {"kind":"SPELL","abilityId":"reward","effect":[{"op":"IF",
                    "cond":{"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"costPaid.manaFrom.treasure"},"rhs":{"LITERAL":1}},
                    "then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]}]}
            ])).unwrap();
            w.game
                .stamp_object(field, crate::layers::StampReason::EntersZone)
                .unwrap();
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            w.begin_phase(Phase::PrecombatMain).unwrap();
            w.permanents.set_tapped(field, false).unwrap();
            w.activate_mana_ability(PLAYER, field, "gem").unwrap();
            w.move_card(field, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            let req = CastRequest {
                caster: PLAYER,
                object: spell,
                kind: CastKind::Spell {
                    cast_mode: "NORMAL".into(),
                    face_index: 0,
                },
            };
            w.cast(&req, &mut ChoiceContext::auto_default()).unwrap();
            w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
            assert_eq!(
                w.game.player(PLAYER).unwrap().life(),
                if tagged { 24 } else { 20 }
            );
        }
    }

    /// REQ-CAST-002. The payment marker belongs to exactly one optional cost.
    #[test]
    fn optional_evidence_payment_is_linked_to_the_cast() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, field) = super::super::host_tests::world(0, 2);
        let hand = w.zones.contents(ZoneId::Hand(PLAYER));
        let spell = hand[0];
        let source = w.zones.object(spell).unwrap().card;
        let fee = w.zones.object(hand[1]).unwrap().card;
        let defs = Arc::make_mut(&mut w.defs);
        let face = &mut defs.get_mut(&source).unwrap().faces[0];
        face.card_types = vec!["Instant".into()];
        face.subtypes.clear();
        face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
        face.abilities=serde_json::from_value(json!([
            {"kind":"STATIC","abilityId":"pay","functionsIn":["STACK"],"effects":[
                {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.pay","optional":true,"costInstance":"collectEvidence",
                "cost":[{"cost":"COLLECT_EVIDENCE","n":{"LITERAL":3}}]}
            ]},
            {"kind":"SPELL","abilityId":"reward","effect":[{"op":"IF",
                "cond":{"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"costPaid.collectEvidence"},"rhs":{"LITERAL":1}},
                "then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]}]}
        ])).unwrap();
        defs.get_mut(&fee).unwrap().faces[0].mana_cost =
            Some(fineprint_dsl::mana::ManaCostDSL::parse("{4}").unwrap());
        w.game
            .stamp_object(field, crate::layers::StampReason::EntersZone)
            .unwrap();
        w.move_card(hand[1], ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        let req = CastRequest {
            caster: PLAYER,
            object: spell,
            kind: CastKind::Spell {
                cast_mode: "NORMAL".into(),
                face_index: 0,
            },
        };
        let mut forged = w.additional_rules(&req).pop().unwrap();
        assert!(printed_addition_params(&forged));
        forged
            .params
            .insert("costInstance".into(), json!("beheld.elf"));
        assert!(!printed_addition_params(&forged));
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&req, c);
        for selected in [false, true] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let first = session.pending().expect("optional evidence");
            let mut answer = first.default_on_timeout.clone();
            let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer else {
                panic!("missing cost announcement")
            };
            *additional = if selected { vec![0] } else { vec![] };
            session.submit(first.request_id, answer).unwrap();
            for _ in 0..6 {
                let Some(next) = session.pending() else { break };
                session.submit_default(next.request_id).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("unfinished")
            };
            assert_eq!(
                state.zones.contents(ZoneId::Exile).len(),
                usize::from(selected)
            );
            let mut live = state.clone();
            live.resolve_top(&mut ChoiceContext::auto_default())
                .unwrap();
            assert_eq!(
                live.game.player(PLAYER).unwrap().life(),
                if selected { 24 } else { 20 }
            );
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
        }
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 701.4a-b. A revealed card and a
    /// controlled permanent are alternatives for one payment. Losing that
    /// object before resolution does not undo the payment.
    #[test]
    fn behold_choices_keep_quality_and_skip_unavailable_payments() {
        use crate::choice::{ChoiceSession, Status};
        for from_hand in [true, false] {
            for exile in [true, false] {
                let (mut w, field) = super::super::host_tests::world(1, 2);
                let hand = w.zones.contents(ZoneId::Hand(PLAYER));
                let spell = hand[0];
                let revealed = hand[1];
                let chosen = if from_hand { revealed } else { field };
                let pay = json!({"cost":"BEHOLD","selector":{"zones":["HAND","BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Elf"}},"exile":exile});
                let source = w.zones.object(spell).unwrap().card;
                let other = w.zones.object(chosen).unwrap().card;
                let defs = Arc::make_mut(&mut w.defs);
                let face = &mut defs.get_mut(&source).unwrap().faces[0];
                face.card_types = vec!["Instant".into()];
                face.subtypes.clear();
                face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
                face.abilities=serde_json::from_value(json!([
                    {"kind":"STATIC","abilityId":"pay","functionsIn":["STACK"],"effects":[
                        {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.pay","optional":true,"costInstance":"beheld.elf","cost":[pay]}
                    ]},
                    {"kind":"SPELL","abilityId":"reward","effect":[{"op":"IF",
                        "cond":{"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"costPaid.beheld.elf"},"rhs":{"LITERAL":1}},
                        "then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":7}}]}]}
                ])).unwrap();
                let other = &mut defs.get_mut(&other).unwrap().faces[0];
                other.card_types = vec!["Creature".into()];
                other.subtypes = vec!["Elf".into()];
                other.abilities.clear();
                w.game
                    .stamp_object(field, crate::layers::StampReason::EntersZone)
                    .unwrap();
                w.game.set_active_player(Some(PLAYER)).unwrap();
                w.game.set_turn_number(1);
                w.begin_turn(PLAYER).unwrap();
                w.begin_phase(Phase::PrecombatMain).unwrap();
                let req = CastRequest {
                    caster: PLAYER,
                    object: spell,
                    kind: CastKind::Spell {
                        cast_mode: "NORMAL".into(),
                        face_index: 0,
                    },
                };
                let mut forged = w.additional_rules(&req).pop().expect("linked Behold price");
                forged
                    .params
                    .insert("costInstance".into(), json!("beheld.wizard"));
                assert!(!printed_addition_params(&forged));
                forged
                    .params
                    .insert("costInstance".into(), json!("beheld.elf"));
                forged.params.insert("unknown".into(), json!(true));
                assert!(!printed_addition_params(&forged));
                let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&req, c);
                for select in [false, true] {
                    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
                    let first = session.pending().expect("optional Behold announcement");
                    let mut answer = first.default_on_timeout.clone();
                    let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer else {
                        panic!("missing cost announcement")
                    };
                    *additional = if select { vec![0] } else { vec![] };
                    session.submit(first.request_id, answer).unwrap();
                    for _ in 0..10 {
                        let Some(next) = session.pending() else {
                            break;
                        };
                        session.submit_default(next.request_id).unwrap();
                    }
                    let Status::Done { state, .. } = session.status() else {
                        panic!("unfinished")
                    };
                    assert_eq!(state.play.stack.len(), 1);
                    assert_eq!(
                        state.zones.contents(ZoneId::Exile).len(),
                        usize::from(select && exile)
                    );
                    let mut live = state.clone();
                    if !exile && select {
                        live.move_card(chosen, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                            .unwrap();
                    }
                    live.resolve_top(&mut ChoiceContext::auto_default())
                        .unwrap();
                    assert_eq!(
                        live.game.player(PLAYER).unwrap().life(),
                        if select { 27 } else { 20 }
                    );
                    let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
                    assert_eq!(replay.state_hash(), session.state_hash());
                }
            }
        }
    }

    /// REQ-CAST-001/002. CR 118.8a, 601.2b, 601.2f, 734.1.
    #[test]
    fn linked_prices_are_scoped_to_the_granting_permanent() {
        use crate::choice::{ChoiceSession, Status};
        use crate::mana::ManaType;
        let (mut w, source) = super::super::host_tests::world(1, 2);
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game
            .stamp_object(source, crate::layers::StampReason::EntersZone)
            .unwrap();
        let cards = w.zones.contents(ZoneId::Hand(PLAYER));
        let (spell, copy) = (cards[0], cards[1]);
        let objects = json!({"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}});
        for id in [source, copy] {
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.abilities=serde_json::from_value(json!([{"kind":"STATIC","abilityId":"grant","effects":[
                {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","objects":objects,"keyword":"ADDITIONAL.LIFE.grant",
                    "optional":true,"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":3}}]},
                {"type":"RULE","kind":"COST_REDUCTION","objects":objects,"coloredOnly":true,
                    "ifAdditional":"ADDITIONAL.LIFE.grant","cost":[{"cost":"PAY_MANA","mana":"{G}"}]}
            ]}])).unwrap();
        }
        let card = w.zones.object(spell).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Instant".into()];
        face.subtypes.clear();
        face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{G}{G}").unwrap());
        face.abilities.clear();
        let copy = w
            .move_card(
                copy,
                ZoneKind::Battlefield,
                Some(PLAYER),
                ZoneChangeCause::Other,
            )
            .unwrap();
        w.refresh_statics(&[source, copy]).unwrap();
        w.play.rules = w.live_rules().unwrap();
        let req = CastRequest {
            caster: PLAYER,
            object: spell,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        assert!(w.affordable(&req));
        let spec = w.keyword_cost_spec(&req);
        assert_eq!(spec.additional_costs, ["Pay 3 life", "Pay 3 life"]);
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&req, c);
        for (mana, selected, ok) in [
            (0, vec![0], false),
            (0, vec![0, 1], true),
            (1, vec![1], true),
            (2, vec![], true),
        ] {
            let mut start = w.clone();
            for _ in 0..mana {
                start
                    .mana_pool_mut(PLAYER)
                    .add(ManaUnit::new(ManaType::Green, source));
            }
            let mut session = ChoiceSession::start(start.clone(), run).unwrap();
            let first = session.pending().unwrap();
            let mut answer = first.default_on_timeout.clone();
            let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer else {
                panic!("expected prices")
            };
            if mana == 0 {
                assert_eq!(additional.len(), 2);
            }
            *additional = selected.clone();
            session.submit(first.request_id, answer).unwrap();
            for _ in 0..12 {
                let Some(next) = session.pending() else { break };
                session.submit_default(next.request_id).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("incomplete cast")
            };
            assert_eq!(state.play.stack.len(), usize::from(ok));
            let n = if ok { selected.len() as i64 } else { 0 };
            assert_eq!(state.game.player(PLAYER).unwrap().life(), 20 - 3 * n);
            assert_eq!(state.mana_pool(PLAYER).len(), 0);
            let replay = ChoiceSession::replay(start, run, session.answers()).unwrap();
            assert_eq!(replay.state_hash(), session.state_hash());
        }
        let card = w.zones.object(spell).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].card_types =
            vec!["Artifact".into()];
        assert!(w.keyword_cost_spec(&req).additional_costs.is_empty());
        assert!(!w.affordable(&req));
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 118.3, 118.12, 701.21.
    #[test]
    fn grouped_sacrifices_count_only_the_payers_objects_once() {
        for (op, expected) in [("DIV_CEIL", 2), ("DIV_FLOOR", 1), ("ALL", 3)] {
            let (mut w, id) = super::super::host_tests::world(1, 3);
            for (n, object) in w
                .zones
                .contents(ZoneId::Hand(PLAYER))
                .into_iter()
                .enumerate()
            {
                let controller = if n == 2 { PlayerId::new(2) } else { PLAYER };
                w.move_card(
                    object,
                    ZoneKind::Battlefield,
                    Some(controller),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            }
            let selector = json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}});
            let base = json!({"COUNT":selector});
            let count = if op == "ALL" {
                base
            } else {
                json!({"MATH":{"op":op,"lhs":base,"rhs":{"LITERAL":2}}})
            };
            let cost: CostAST = serde_json::from_value(
                json!({"cost":"SACRIFICE","count":count,"selector":selector}),
            )
            .unwrap();
            w.pay_cost_item(PLAYER, id, &cost).unwrap();
            assert_eq!(w.zones.contents(ZoneId::Graveyard(PLAYER)).len(), expected);
            assert_eq!(w.zones.contents(ZoneId::Battlefield).len(), 4 - expected);
        }
    }

    fn paired_cost(first: Value, other: Value, alternate: bool) -> (World, CastRequest) {
        let (mut w, _) = super::super::host_tests::world(1, 1);
        let id = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Instant".into()];
        face.subtypes.clear();
        face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
        face.abilities=serde_json::from_value(json!([
            {"kind":"STATIC","abilityId":"base","functionsIn":["STACK"],"effects":[
                {"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]}
            ]},
            {"kind":"STATIC","abilityId":"pair","functionsIn":["STACK"],"effects":[
                {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.pair","optional":false,"cost":[first],"fallbackCost":[other]}
            ]}
        ])).unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        let req = CastRequest {
            caster: PLAYER,
            object: id,
            kind: CastKind::Spell {
                cast_mode: if alternate { "ALTERNATIVE" } else { "NORMAL" }.into(),
                face_index: 0,
            },
        };
        (w, req)
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 118.8a, 118.9d, 601.2b, 601.2f.
    #[test]
    fn mandatory_pair_locks_one_branch_even_on_alternative_casts() {
        use crate::choice::{ChoiceSession, Status};
        let life = |n| json!({"cost":"PAY_LIFE","amount":{"LITERAL":n}});
        let mana = |s: &str| json!({"cost":"PAY_MANA","mana":s});
        for alt in [false, true] {
            for expensive in [false, true] {
                let (w, req) =
                    paired_cost(life(3), if expensive { mana("{9}") } else { life(5) }, alt);
                assert!(w.affordable(&req));
                let spec = w.keyword_cost_spec(&req);
                assert_eq!(spec.additional_costs.len(), 1);
                assert!(spec.additional_costs[0].contains("Pay 3 life"));
                let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.cast(&req, c);
                for select in [false, true] {
                    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
                    let first = session.pending().unwrap();
                    let mut answer = first.default_on_timeout.clone();
                    let ChoiceResponse::ConfigureCosts {
                        alternative,
                        additional,
                        ..
                    } = &mut answer
                    else {
                        panic!("expect cost announcement")
                    };
                    assert_eq!(*alternative, alt.then_some(0));
                    assert_eq!(additional.contains(&0), expensive);
                    *additional = if select { vec![0] } else { vec![] };
                    session.submit(first.request_id, answer).unwrap();
                    for _ in 0..10 {
                        let Some(next) = session.pending() else {
                            break;
                        };
                        session.submit_default(next.request_id).unwrap();
                    }
                    let Status::Done { state, .. } = session.status() else {
                        panic!("payment did not terminate")
                    };
                    let reversed = expensive && !select;
                    let spent = if reversed {
                        0
                    } else {
                        (if alt { 2 } else { 0 }) + (if select { 3 } else { 5 })
                    };
                    assert_eq!(state.game.player(PLAYER).unwrap().life(), 20 - spent);
                    assert_eq!(state.play.stack.is_empty(), reversed);
                    assert_eq!(
                        state
                            .zones
                            .contents(ZoneId::Hand(PLAYER))
                            .contains(&req.object),
                        reversed
                    );
                    let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
                    assert_eq!(replay.state_hash(), session.state_hash());
                }
            }
            let (w, req) = paired_cost(mana("{9}"), mana("{8}"), alt);
            assert!(!w.affordable(&req));
        }
        let (w, req) = paired_cost(mana("{W/U}"), life(4), false);
        assert!(w.symbol_slots(&req, &[], &CostChoice::default()).is_empty());
        let first = CostChoice {
            additional: vec![0],
            ..Default::default()
        };
        assert_eq!(w.symbol_slots(&req, &[], &first).len(), 1);
    }

    // REQ-CAST-001, REQ-CORE-006. CR 118.7, 602.2b, 605.3.
    #[test]
    fn req_cast_001_mana_activation_price_uses_live_rules_and_pool() {
        use crate::mana::ManaType;
        for (base, kind, floor, exclude, required) in [
            (3, "COST_REDUCTION", true, false, 1),
            (3, "COST_REDUCTION", false, false, 0),
            (0, "COST_INCREASE", false, false, 3),
            (0, "COST_INCREASE", false, true, 0),
        ] {
            let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
            let card = w.zones.object(id).unwrap().card;
            let abilities =
                &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities;
            if base > 0 {
                let AbilityAST::Activated(a) = &mut abilities[0] else {
                    unreachable!()
                };
                a.cost.insert(
                    0,
                    serde_json::from_value(json!({"cost":"PAY_MANA","mana":format!("{{{base}}}")}))
                        .unwrap(),
                );
            }
            let mut price = json!({"type":"RULE","kind":kind,"players":{"players":"ALL_PLAYERS"},"activationOnly":true,
                "objects":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},"genericAmount":{"LITERAL":3}});
            if floor {
                price["minimumRemaining"] = json!(1);
            }
            if exclude {
                price["nonmanaOnly"] = json!(true);
            }
            abilities.push(
                serde_json::from_value(
                    json!({"kind":"STATIC","abilityId":"test.payment","effects":[price]}),
                )
                .unwrap(),
            );
            w.play.rules = w.live_rules().unwrap();
            for _ in 0..required {
                assert!(w.available_mana_abilities(PLAYER).is_empty());
                assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
                assert!(!w.permanents.get(id).unwrap().status().tapped);
                w.mana_pool_mut(PLAYER)
                    .add(ManaUnit::new(ManaType::Blue, id));
            }
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert_eq!(
                w.mana_pool(PLAYER).units(),
                [ManaUnit::new(ManaType::Green, id)]
            );
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 601.2b, 602.2. A hybrid input cannot pay itself.
    #[test]
    fn filter_requires_a_payable_half_before_output() {
        use crate::mana::ManaType;
        let (mut w, id) = setup(&[json!({"mana":"{G}{U}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost.insert(
            0,
            serde_json::from_value(json!({"cost":"PAY_MANA","mana":"{G/U}"})).unwrap(),
        );
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        let initial = ManaUnit::new(ManaType::Red, id);
        w.mana_pool_mut(PLAYER).add(initial.clone());
        assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
        assert!(!w.permanents.get(id).unwrap().status().tapped);
        w.mana_pool_mut(PLAYER)
            .add(ManaUnit::new(ManaType::Blue, id));
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(
            w.mana_pool(PLAYER).units(),
            [
                initial,
                ManaUnit::new(ManaType::Green, id),
                ManaUnit::new(ManaType::Blue, id)
            ]
        );
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 606.4–6, 107.3a.
    #[test]
    fn negative_loyalty_x_uses_a_nonnegative_magnitude_and_actual_counters() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        f.abilities = serde_json::from_value(
            json!([{"kind":"ACTIVATED","abilityId":"loyal","isLoyalty":true,
            "cost":[{"cost":"LOYALTY","delta":{"MATH":{"op":"MUL","lhs":{"LITERAL":-1},"rhs":"X"}}}],
            "effect":[{"op":"GAIN_LIFE","amount":"X","player":{"ref":"CONTROLLER"}}]}]),
        )
        .unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        w.execute_one(GameEvent::AddCounters {
            target: CounterTarget::Object(id),
            kind: "loyalty".into(),
            amount: 4,
        })
        .unwrap();
        let req = CastRequest {
            caster: PLAYER,
            object: id,
            kind: CastKind::Ability {
                ability_id: "loyal".into(),
            },
        };
        assert_eq!(w.announced_spec(&req, &[]).x_range, Some((0, 4)));
        let mut proposal = Proposal::default();
        proposal.costs.x = Some(3);
        assert!(matches!(
            w.cost_basis(&req, id, &proposal).other.as_slice(),
            [CostAST::Loyalty {
                delta: ValueExpressionAST::Literal(-3)
            }]
        ));
        assert!(!w.affordable_with(&req, 5, None));
        let action = ChoiceResponse::Activate {
            object: id,
            ability_id: "loyal".into(),
        };
        assert!(w.priority_actions(PLAYER).contains(&action));
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.perform(PLAYER, &action, c);
        for announced in [0, 3, 4] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let first = session.pending().unwrap();
            let mut answer = first.default_on_timeout.clone();
            let ChoiceResponse::ConfigureCosts { x, .. } = &mut answer else {
                panic!("missing X announcement")
            };
            *x = Some(announced);
            session.submit(first.request_id, answer).unwrap();
            for _ in 0..10 {
                let Some(next) = session.pending() else { break };
                session.submit_default(next.request_id).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("unfinished")
            };
            let mut live = state.clone();
            let amount = i64::try_from(announced).unwrap();
            assert_eq!(live.events.markers().counter(id, "loyalty"), 4 - amount);
            live.resolve_top(&mut ChoiceContext::auto_default())
                .unwrap();
            assert_eq!(live.game.player(PLAYER).unwrap().life(), 20 + amount);
            assert!(!live.priority_actions(PLAYER).contains(&action));
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
        }
    }

    /// REQ-CAST-001. CR 118.3, 122.1. The zero case also pays.
    #[test]
    fn removing_all_source_counters_does_not_ask_for_x() {
        for amount in [0, 4] {
            let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
            let cost=serde_json::from_value(json!({"cost":"REMOVE_COUNTERS","kind":"charge","from":{"ref":"SELF"},"amount":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}}})).unwrap();
            if amount > 0 {
                w.execute_one(GameEvent::AddCounters {
                    target: CounterTarget::Object(id),
                    kind: "charge".into(),
                    amount,
                })
                .unwrap();
            }
            assert!(!super::super::symbols::has_x(std::slice::from_ref(&cost)));
            w.pay_cost_item(PLAYER, id, &cost).unwrap();
            assert_eq!(w.events.markers().counter(id, "charge"), 0);
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 122.1, 605.3a.
    #[test]
    fn consume_counters_before_adding_mana() {
        let (mut w, id) = setup(&[json!({"mana":"{W}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost=vec![serde_json::from_value(json!({"cost":"REMOVE_COUNTERS","kind":"time","from":{"ref":"SELF"},"amount":{"LITERAL":2}})).unwrap()];
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        w.execute_one(GameEvent::AddCounters {
            target: CounterTarget::Object(id),
            kind: "time".into(),
            amount: 3,
        })
        .unwrap();
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.events.markers().counter(id, "time"), 1);
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        assert_eq!(w.mana_pool(PLAYER).len(), 1);
    }

    /// REQ-ING-008, REQ-CAST-002. CR 605.3, 122.1. A counter placement
    /// is the cost even when the source is already tapped.
    #[test]
    fn placing_source_counters_pays_mana_and_obeys_turn_limits() {
        let (mut w, id) = setup(&[json!({"mana":"{U}{U}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost = serde_json::from_value(
            json!([{"cost":"PUT_COUNTERS","kind":"-0/-1","on":{"ref":"SELF"},"amount":{"LITERAL":2}}]),
        )
        .unwrap();
        a.limits = Some(serde_json::from_value(json!([{"perTurn":1}])).unwrap());
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.permanents.set_tapped(id, true).unwrap();
        // CR 118.3c (#449). The solver leaves it to the player.
        assert_eq!(w.available_mana_abilities(PLAYER), [(id, "pay".into())]);
        assert!(w.mana_sources(PLAYER).is_empty());
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.events.markers().counter(id, "-0/-1"), 2);
        assert_eq!(w.mana_pool(PLAYER).len(), 2);
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
        assert_eq!(w.events.markers().counter(id, "-0/-1"), 2);
        w.begin_turn(PlayerId::new(2)).unwrap();
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.events.markers().counter(id, "-0/-1"), 4);
    }

    /// REQ-ING-008, REQ-CAST-002. CR 605.3. Exile the old source identity
    /// before recording the chosen production.
    #[test]
    fn tapping_and_exiling_source_funds_only_one_mana_activation() {
        let (mut w, id) = setup(&[json!({"mana":"{B}{B}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost=serde_json::from_value(json!([{"cost":"TAP_SOURCE"},{"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":{"ref":"SELF"},"count":{"LITERAL":1}}])).unwrap();
        assert!(w.mana_sources(PLAYER).is_empty());
        assert!(w.mana_pool(PLAYER).is_empty());
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert_eq!(w.zones.contents(ZoneId::Exile).len(), 1);
        assert!(w.zones.object(id).is_none());
        assert_eq!(w.mana_pool(PLAYER).len(), 2);
        assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
    }

    /// REQ-ING-008, REQ-CORE-006. CR 605.3b, 608.2h, 122.2.
    /// The new identity has no counters. Both preview and resolution
    /// read the pre-departure source, even for a zero payout.
    #[test]
    fn spent_source_mana_reads_departing_counters() {
        for amount in [0, 3] {
            let (mut w, id) = setup(&[json!({"mana":"{U}"})]);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            let AbilityAST::Activated(a) = &mut face.abilities[0] else {
                unreachable!()
            };
            a.cost=serde_json::from_value(json!([{"cost":"TAP_SOURCE"},{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}])).unwrap();
            a.effect=serde_json::from_value(json!([{"op":"REPEAT","times":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"spark"}}},"body":a.effect}])).unwrap();
            assert!(World::fixed_production(a).is_ok());
            if amount > 0 {
                w.execute_one(GameEvent::AddCounters {
                    target: CounterTarget::Object(id),
                    kind: "spark".into(),
                    amount,
                })
                .unwrap();
            }
            assert_eq!(w.production(id, "pay").unwrap().len(), amount as usize);
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert!(w.zones.object(id).is_none());
            let yard = w.zones.object_of_card(card).unwrap();
            assert_eq!(w.events.markers().counter(yard, "spark"), 0);
            assert_eq!(w.mana_pool(PLAYER).len(), amount as usize);
        }
    }

    /// REQ-ING-008, REQ-CORE-006. CR 605.3b, 608.2h, 107.1b.
    #[test]
    fn spent_object_mana_uses_last_known_attributes() {
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        let AbilityAST::Activated(a) = &mut face.abilities[0] else {
            unreachable!()
        };
        let key = "cost.object.sacrificed.power";
        a.cost=serde_json::from_value(json!([{"cost":"SACRIFICE","selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},"count":{"LITERAL":1}}])).unwrap();
        a.effect=serde_json::from_value(json!([{"op":"REPEAT","times":{"MATH":{"op":"ADD","lhs":{"LITERAL":1},"rhs":{"MEMORY":key}}},"body":a.effect}])).unwrap();
        assert!(World::fixed_production(a).is_ok());
        let mut wrong = a.clone();
        wrong.cost.push(wrong.cost[0].clone());
        assert!(World::fixed_production(&wrong).is_err());
        wrong.cost = vec![CostAST::TapSource];
        assert!(World::fixed_production(&wrong).is_err());
        assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
        for (power, expected) in [(-3, 0), (2, 3), (4, 8)] {
            let victim = w.zones.contents(ZoneId::Library(PLAYER))[0];
            let card = w.zones.object(victim).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.power = Some(ValueExpressionAST::Literal(power));
            let permanent = w
                .move_card(
                    victim,
                    ZoneKind::Battlefield,
                    Some(PLAYER),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            assert!(w.mana_sources(PLAYER).is_empty());
            assert_eq!(w.production(id, "pay"), Some(vec![]));
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert!(w.zones.object(permanent).is_none());
            assert!(w.play.hooks.paid_attributes.is_none());
            assert_eq!(w.mana_pool(PLAYER).len(), expected);
            let yard = w.zones.contents(ZoneId::Graveyard(PLAYER))[0];
            w.move_card(yard, ZoneKind::Library, None, ZoneChangeCause::Other)
                .unwrap();
        }
    }

    /// REQ-ING-008, REQ-CORE-006. CR 106.4, 605.3b.
    /// Preview and committed payment use the same public quantities.
    #[test]
    fn public_count_production_reads_the_current_source() {
        for (factor, n) in [
            (
                json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"DEVOTION":[{"name":"blue"}]}}}),
                2,
            ),
            (
                json!({"DISTINCT":{"attr":"POWER","selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}}),
                1,
            ),
            (json!({"MEMORY":"source.counters"}), 3),
            (
                json!({"HISTORY":{"CARDS_DRAWN_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}}),
                0,
            ),
        ] {
            let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec!["Creature".into()];
            face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{U}{U}").unwrap());
            let AbilityAST::Activated(a) = &mut face.abilities[0] else {
                unreachable!()
            };
            a.effect =
                serde_json::from_value(json!([{"op":"REPEAT","times":factor,"body":a.effect}]))
                    .unwrap();
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            w.execute_one(GameEvent::AddCounters {
                target: CounterTarget::Object(id),
                kind: "charge".into(),
                amount: 3,
            })
            .unwrap();
            assert_eq!(w.production(id, "pay").unwrap().len(), n, "{factor}");
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert_eq!(w.mana_pool(PLAYER).len(), n, "{factor}");
        }
    }

    /// REQ-CAST-001, REQ-LAYER-001, REQ-CORE-001. CR 116.2c, 303.4, 611.2c, 704.5.
    #[test]
    fn paid_characteristic_group_ends_without_using_the_stack() {
        use crate::choice::{ChoiceSession, Status};
        use crate::mana::ManaType;
        let opponent = PlayerId::new(2);
        for lose_target in [false, true] {
            let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            let creature =
                json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}});
            let effect = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"WHILE_SOURCE_ON_BATTLEFIELD"},"effects":[
            {"type":"CHAR","layer":"4","affected":{"ref":"SELF"},"modification":{"op":"SET_TYPES","cardTypes":["Enchantment"],"subtypes":["Aura"]}},
            {"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":{"op":"ADD_KEYWORD","keyword":"ENCHANT","params":{"object":creature}}},
            {"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":{"op":"REMOVE_ABILITY","abilityId":"change","endCost":"{U}"}}
            ]});
            face.abilities = serde_json::from_value(json!([{
      "kind":"ACTIVATED","abilityId":"change",
      "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}],
      "targets":[{"slot":0,"min":1,"max":1,"selector":creature}],
      "effect":[effect,{"op":"ATTACH","objects":{"ref":"SELF"},"to":{"ref":"TARGET","slot":0}}]
     },{"kind":"ACTIVATED","abilityId":"keep","cost":[{"cost":"PAY_MANA","mana":"{0}"}],
     "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]}]))
            .unwrap();
            w.game.set_active_player(Some(PLAYER)).unwrap();
            w.game.set_turn_number(1);
            w.begin_turn(PLAYER).unwrap();
            let target = w.library(PLAYER)[0];
            let target = w
                .move_card(
                    target,
                    ZoneKind::Battlefield,
                    Some(PLAYER),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            w.permanents.set_tapped(target, true).unwrap();
            let mut choices = ChoiceContext::auto_default();
            let action = ChoiceResponse::Activate {
                object: id,
                ability_id: "change".into(),
            };
            let end = ChoiceResponse::SpecialAction {
                object: id,
                kind: "END_EFFECT".into(),
            };
            assert!(!w.priority_actions(PLAYER).contains(&end));
            assert!(w.priority_actions(PLAYER).contains(&action));
            w.perform(PLAYER, &action, &mut choices).unwrap();
            assert_eq!(w.play.stack.len(), 1);
            if lose_target {
                w.move_card(target, ZoneKind::Exile, None, ZoneChangeCause::Other)
                    .unwrap();
            }
            w.resolve_top(&mut choices).unwrap();
            assert_eq!(w.game.player(PLAYER).unwrap().life(), 18);
            assert!(w.activation(id, "keep").is_some());
            assert_eq!(w.activation(id, "change").is_some(), lose_target);
            assert_eq!(w.permanents.attached_to(id).is_some(), !lose_target);
            assert_eq!(
                w.object(id)
                    .unwrap()
                    .characteristics
                    .subtypes
                    .contains("Aura"),
                !lose_target
            );
            assert!(!w.priority_actions(PLAYER).contains(&end));
            for p in [PLAYER, opponent] {
                w.mana_pool_mut(p).add(ManaUnit::new(ManaType::Blue, id));
            }
            assert!(w.payable_routes(opponent, id, "END_EFFECT").is_empty());
            assert_eq!(w.priority_actions(PLAYER).contains(&end), !lose_target);
            if lose_target {
                continue;
            }
            let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.perform(PLAYER, &end, c);
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            for _ in 0..8 {
                let Some(q) = session.pending() else { break };
                session.submit_default(q.request_id).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("expected payment")
            };
            assert_eq!(state.mana_pool(PLAYER).len(), 0);
            assert!(state.play.stack.is_empty());
            assert!(
                state
                    .object(id)
                    .unwrap()
                    .characteristics
                    .card_types
                    .contains("Artifact")
            );
            assert!(!state.priority_actions(PLAYER).contains(&end));
            assert!(state.activation(id, "change").is_some());
            assert!(state.activation(id, "keep").is_some());
            let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
            assert_eq!(replay.state_hash(), session.state_hash());
            let mut next = state.clone();
            next.sba_pass(&mut choices).unwrap();
            assert!(next.permanents.attached_to(id).is_none());
        }
    }

    /// REQ-CAST-001, REQ-CORE-001. CR 601.2f, 601.2h, 602.2b.
    /// Removing the counters that earned a discount cannot undo the locked price.
    #[test]
    fn intrinsic_activation_locks_before_payment() {
        use crate::choice::{ChoiceSession, Status};
        use crate::mana::ManaType;
        let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities=serde_json::from_value(json!([{
      "kind":"ACTIVATED","abilityId":"visit",
      "cost":[{"cost":"PAY_MANA","mana":"{3}"},{"cost":"REMOVE_COUNTERS","kind":"charge","from":{"ref":"SELF"},"amount":{"LITERAL":2}}],
      "activationPrice":{"op":"REDUCE","amount":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}}},
      "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":4}}]
     }])).unwrap();
        w.game.set_active_player(Some(PLAYER)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(PLAYER).unwrap();
        w.execute_one(GameEvent::AddCounters {
            target: CounterTarget::Object(id),
            kind: "charge".into(),
            amount: 2,
        })
        .unwrap();
        let action = ChoiceResponse::Activate {
            object: id,
            ability_id: "visit".into(),
        };
        assert!(!w.priority_actions(PLAYER).contains(&action));
        w.mana_pool_mut(PLAYER)
            .add(ManaUnit::new(ManaType::Blue, id));
        assert!(w.priority_actions(PLAYER).contains(&action));
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.perform(PLAYER, &action, c);
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        for _ in 0..8 {
            let Some(q) = session.pending() else { break };
            session.submit_default(q.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("missing result")
        };
        assert_eq!(state.play.stack.len(), 1);
        assert_eq!(state.events.markers().counter(id, "charge"), 0);
        assert_eq!(state.mana_pool(PLAYER).len(), 0);
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }

    /// REQ-CAST-001. CR 602.2b, 605.3. The same price applies to previews,
    /// to explicit payment, and to a tap that has no printed mana input.
    #[test]
    fn intrinsic_activation_price_tracks_source_characteristics() {
        use crate::mana::ManaType;
        for (op, base, required) in [("INCREASE", 0, 2), ("REDUCE", 3, 1), ("REDUCE", 1, 0)] {
            let (mut w, id) = setup(&[json!({"mana":"{G}"})]);
            let card = w.zones.object(id).unwrap().card;
            let AbilityAST::Activated(a) =
                &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
            else {
                unreachable!()
            };
            if base > 0 {
                a.cost.insert(
                    0,
                    serde_json::from_value(json!({"cost":"PAY_MANA","mana":format!("{{{base}}}")}))
                        .unwrap(),
                );
            }
            a.activation_price=Some(serde_json::from_value(json!({"op":op,"condition":{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},"amount":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}}})).unwrap());
            w.execute_one(GameEvent::AddCounters {
                target: CounterTarget::Object(id),
                kind: "charge".into(),
                amount: 2,
            })
            .unwrap();
            for _ in 0..required {
                assert!(w.available_mana_abilities(PLAYER).is_empty());
                assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
                assert!(!w.permanents.get(id).unwrap().status().tapped);
                w.mana_pool_mut(PLAYER)
                    .add(ManaUnit::new(ManaType::Blue, id));
            }
            assert_eq!(w.mana_sources(PLAYER).is_empty(), required > 0);
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert_eq!(
                w.mana_pool(PLAYER).units(),
                [ManaUnit::new(ManaType::Green, id)]
            );
        }
    }

    /// REQ-ING-008, REQ-CAST-002. CR 118.3, 605.3b, 734.
    #[test]
    fn resource_filters_check_the_pool_and_apply_the_entire_price() {
        use crate::mana::ManaType;
        for (extra, tapped, life) in [
            (
                json!([{"cost":"TAP_SOURCE"},{"cost":"PAY_LIFE","amount":{"LITERAL":3}}]),
                false,
                17,
            ),
            (json!([{"cost":"UNTAP_SOURCE"}]), true, 20),
            (
                json!([{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]),
                false,
                18,
            ),
        ] {
            let (mut w, id) = setup(&[json!({"mana":"{U}{U}"})]);
            let card = w.zones.object(id).unwrap().card;
            let AbilityAST::Activated(a) =
                &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
            else {
                unreachable!()
            };
            a.cost = serde_json::from_value(json!([{"cost":"PAY_MANA","mana":"{G}"}])).unwrap();
            let items: Vec<CostAST> = serde_json::from_value(extra).unwrap();
            let touches = items.contains(&CostAST::TapSource);
            a.cost.extend(items);
            w.permanents.set_tapped(id, tapped).unwrap();
            assert!(w.available_mana_abilities(PLAYER).is_empty());
            assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
            assert_eq!(w.permanents.get(id).unwrap().status().tapped, tapped);
            assert_eq!(w.game.player(PLAYER).unwrap().life(), 20);
            w.mana_pool_mut(PLAYER)
                .add(ManaUnit::new(ManaType::Green, id));
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert_eq!(w.permanents.get(id).unwrap().status().tapped, touches);
            assert_eq!(
                w.mana_pool(PLAYER).units(),
                [
                    ManaUnit::new(ManaType::Blue, id),
                    ManaUnit::new(ManaType::Blue, id)
                ]
            );
            assert_eq!(w.game.player(PLAYER).unwrap().life(), life);
        }
    }

    /// REQ-ING-008, REQ-CAST-002. CR 113.6b, 605.3b, 701.13a.
    #[test]
    fn source_exile_filters_require_the_matching_origin_and_owner() {
        use crate::mana::ManaType;
        let (mut w, _) = super::super::host_tests::world(1, 1);
        let hand = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let card = w.zones.object(hand).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        f.abilities=serde_json::from_value(json!([{"kind":"ACTIVATED","abilityId":"channel","functionsIn":["GRAVEYARD"],"isManaAbility":true,"cost":[{"cost":"PAY_MANA","mana":"{1}"},{"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":{"ref":"SELF"},"count":{"LITERAL":1}}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{B}"}}]}])).unwrap();
        w.mana_pool_mut(PLAYER)
            .add(ManaUnit::new(ManaType::Red, hand));
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        let id = w
            .move_card(hand, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(w.available_mana_abilities(PlayerId::new(2)).is_empty());
        assert!(w.mana_sources(PLAYER).is_empty());
        assert_eq!(
            w.available_mana_abilities(PLAYER),
            [(id, "channel".to_owned())]
        );
        w.activate_mana_ability(PLAYER, id, "channel").unwrap();
        assert_eq!(
            w.mana_pool(PLAYER).units(),
            [ManaUnit::new(ManaType::Black, id)]
        );
        assert_eq!(w.zones.contents(ZoneId::Exile).len(), 1);
        assert!(w.available_mana_abilities(PLAYER).is_empty());
    }

    /// REQ-ING-008, REQ-CAST-002. CR 605.3b, 701.13a, 701.59a.
    #[test]
    fn mana_filters_must_exile_enough_cards_or_mana_value() {
        for item in [
            json!({"cost":"COLLECT_EVIDENCE","n":{"LITERAL":3}}),
            json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":{"zones":["GRAVEYARD"]},"count":{"LITERAL":2}}),
        ] {
            let (mut w, id) = super::super::host_tests::world(2, 0);
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec!["Artifact".into()];
            face.subtypes.clear();
            face.abilities = serde_json::from_value(json!([{"kind":"ACTIVATED",
                "abilityId":"pay","isManaAbility":true,"cost":[{"cost":"TAP_SOURCE"},item],
                "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{G}"}}]}])).unwrap();
            w.permanents.set_tapped(id, false).unwrap();
            // The opponent’s card cannot be used to cover the shortfall.
            let first = w.library(PLAYER)[0];
            let other = w.library(PlayerId::new(2))[0];
            w.move_card(first, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            w.move_card(other, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            assert!(w.available_mana_abilities(PLAYER).is_empty());
            assert!(!w.permanents.get(id).unwrap().status().tapped);
            assert!(w.zones.contents(ZoneId::Exile).is_empty());
            let second = w.library(PLAYER)[0];
            w.move_card(second, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            assert!(w.mana_sources(PLAYER).is_empty());
            w.activate_mana_ability(PLAYER, id, "pay").unwrap();
            assert!(w.permanents.get(id).unwrap().status().tapped);
            assert!(w.zones.contents(ZoneId::Graveyard(PLAYER)).is_empty());
            assert_eq!(w.zones.contents(ZoneId::Exile).len(), 2);
            assert_eq!(w.mana_pool(PLAYER).len(), 1);
        }
    }

    /// REQ-ING-009, REQ-CORE-001. CR 113.6b, 701.13a. Hidden cards pay only for their owner.
    #[test]
    fn explicit_hand_payment_exiles_its_source() {
        let (mut w, _) = super::super::host_tests::world(1, 1);
        let id = w.zones.contents(ZoneId::Hand(PLAYER))[0];
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        f.card_types = vec!["Creature".into()];
        f.subtypes.clear();
        f.abilities=vec![serde_json::from_value(json!({"kind":"ACTIVATED","abilityId":"hand","functionsIn":["HAND"],"isManaAbility":true,"cost":[{"cost":"EXILE_FROM_ZONE","zone":"HAND","selector":{"ref":"SELF"},"count":{"LITERAL":1}}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{B}"}}]})).unwrap()];
        assert!(w.available_mana_abilities(PlayerId::new(2)).is_empty());
        assert!(w.mana_sources(PLAYER).is_empty());
        assert_eq!(
            w.ability_candidates(PLAYER)
                .iter()
                .find(|c| c.object == id)
                .unwrap()
                .zone,
            Zone::Hand
        );
        w.activate_mana_ability(PLAYER, id, "hand").unwrap();
        assert_eq!(w.zones.contents(ZoneId::Exile).len(), 1);
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        assert_eq!(w.mana_pool(PLAYER).len(), 1);
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 107.3a-b. The only matching
    /// card has mana value five. Probing zero must not hide either route.
    #[test]
    fn exact_price_locks_x_and_offers_nonzero_witnesses() {
        for spell in [false, true] {
            let (mut w, permanent) = super::super::host_tests::world(1, if spell { 2 } else { 1 });
            let hand = w.zones.contents(ZoneId::Hand(PLAYER));
            let id = if spell { hand[1] } else { permanent };
            let paid = w.zones.object(hand[0]).unwrap().card;
            let resource = &mut Arc::make_mut(&mut w.defs).get_mut(&paid).unwrap().faces[0];
            resource.card_types = vec!["Creature".into()];
            resource.subtypes.clear();
            resource.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{5}").unwrap());
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec![if spell {
                "Instant".into()
            } else {
                "Artifact".into()
            }];
            face.subtypes.clear();
            face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{X}{R}").unwrap());
            let fee = json!({"cost":"EXILE_FROM_ZONE","zone":"HAND","count":{"LITERAL":1},"selector":{"zones":["HAND"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},{"pred":"MANA_VALUE","cmp":"EQ","value":"X"}]}});
            let a = if spell {
                json!({"kind":"STATIC","abilityId":"alt","functionsIn":["STACK"],"effects":[{"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE","cost":[fee]}]})
            } else {
                json!({"kind":"ACTIVATED","abilityId":"choose","cost":[fee],"effect":[{"op":"GAIN_LIFE","amount":"X","player":{"ref":"CONTROLLER"}}]})
            };
            face.abilities = vec![serde_json::from_value(a).unwrap()];
            let face = face.clone();
            let req = CastRequest {
                caster: PLAYER,
                object: id,
                kind: if spell {
                    CastKind::Spell {
                        cast_mode: "ALTERNATIVE".into(),
                        face_index: 0,
                    }
                } else {
                    CastKind::Ability {
                        ability_id: "choose".into(),
                    }
                },
            };
            assert_eq!(w.announced_spec(&req, &[]).x_range, Some((5, 5)));
            assert!(!w.affordable_with(&req, 0, None));
            assert!(!w.affordable_with(&req, 4, None));
            assert!(w.affordable_with(&req, 5, None));
            if let AbilityAST::Activated(_) = &face.abilities[0] {
                assert!(w.activatable(&req));
            } else {
                assert!(w.castable(&req, &face));
            }
            let mut proposal = Proposal::default();
            proposal.costs.alternative = spell.then_some(0);
            proposal.costs.x = Some(4);
            let wrong = w.cost_basis(&req, id, &proposal);
            assert!(w.pay_cost_item(PLAYER, id, &wrong.other[0]).is_err());
            assert_eq!(w.zones.contents(ZoneId::Hand(PLAYER)), hand);
            proposal.costs.x = Some(5);
            let right = w.cost_basis(&req, id, &proposal);
            w.pay_cost_item(PLAYER, id, &right.other[0]).unwrap();
            assert_eq!(w.zones.contents(ZoneId::Exile).len(), 1);
            assert!(!w.affordable_with(&req, 5, None));
        }
    }

    /// REQ-CAST-001, REQ-CAST-002. CR 107.3a, 601.2b, 601.2f.
    #[test]
    fn nonmana_x_is_chosen_before_targets_and_locked_for_payment() {
        let (mut w, id) = setup(&[json!({"mana":"{C}"})]);
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        f.abilities=vec![serde_json::from_value(json!({"kind":"ACTIVATED","abilityId":"x",
            "cost":[{"cost":"PAY_LIFE","amount":"X"}],"effect":[{"op":"GAIN_LIFE","amount":"X","player":{"ref":"CONTROLLER"}}]})).unwrap()];
        let req = CastRequest {
            caster: PLAYER,
            object: id,
            kind: CastKind::Ability {
                ability_id: "x".into(),
            },
        };
        assert_eq!(w.announced_spec(&req, &[]).x_range, Some((0, 20)));
        let mut proposal = Proposal::default();
        assert_eq!(w.cost_basis(&req, id, &proposal).mana, ManaPart::Unpayable);
        proposal.costs.x = Some(6);
        let locked = w.cost_basis(&req, id, &proposal);
        assert!(matches!(
            &locked.other[..],
            [CostAST::PayLife {
                amount: ValueExpressionAST::Literal(6)
            }]
        ));
        assert!(w.affordable_with(&req, 6, None));
        assert!(!w.affordable_with(&req, 21, None));
        assert_eq!(w.game.player(PLAYER).unwrap().life(), 20);
        w.pay_cost_item(PLAYER, id, &locked.other[0]).unwrap();
        assert_eq!(w.game.player(PLAYER).unwrap().life(), 14);
    }

    /// REQ-ING-009, REQ-CAST-001. CR 118.3, 701.26a.
    #[test]
    fn a_source_cannot_pay_two_simultaneous_taps() {
        let (mut w, id) = setup(&[json!({"mana":"{C}"})]);
        let card = w.zones.object(id).unwrap().card;
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost.push(serde_json::from_value(json!({"cost":"TAP_OBJECTS","count":{"LITERAL":1},"selector":{"zones":["BATTLEFIELD"],"pred":"IS_PERMANENT"}})).unwrap());
        assert!(w.available_mana_abilities(PLAYER).is_empty());
        assert!(w.activate_mana_ability(PLAYER, id, "pay").is_err());
        assert!(!w.permanents.get(id).unwrap().status().tapped);
        let AbilityAST::Activated(a) =
            &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities[0]
        else {
            unreachable!()
        };
        a.cost.remove(0);
        assert!(w.mana_sources(PLAYER).is_empty());
        w.activate_mana_ability(PLAYER, id, "pay").unwrap();
        assert!(w.permanents.get(id).unwrap().status().tapped);
        assert_eq!(w.mana_pool(PLAYER).len(), 1);
    }
}
