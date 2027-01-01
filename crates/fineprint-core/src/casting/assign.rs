// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Which objects pay which item of a cost (REQ-CAST-001, REQ-API-002; CR 601.2h, 118.3;
//! docs/DECISIONS.md, "#448").
//!
//! A cost is payable if some assignment of objects to all its items pays the whole of it. One
//! search answers that for offers, for the `auto_pay` flag, for the candidates and the default of a
//! question, and for the picks nobody is asked for. It takes the items in payment order, tries the
//! objects of each by ascending id, the source where [`OwnSymbols::place`] puts it, and stops at
//! the first solution. That is the greedy payment whenever the greedy payment works.
//!
//! The search reads the candidates of every item once and then works on them alone: an object that
//! moved is gone, a tapped one can't be tapped again but can still be moved, and removed counters
//! are missing. Objects that the remaining items can't tell apart are one group, and a state that
//! failed once is not searched again.
//!
//! Paying can change more than that: a creature that gives others power leaves, or an amount counts
//! permanents. Where the cost or the board allows it ([`CostHost::movers`]), only paying on scratch
//! boards tells which assignment is the first, or that there is none. An offer is confirmed on a
//! scratch board in any case.
//!
//! Card definitions are untrusted. The search counts its states and gives up at a fixed number; it
//! never measures time (R3).

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::{CostAST, Layer};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter,
    ValueExpressionAST, Zone,
};

use super::activate::{
    Place, act_on_picked, apply, candidates, count_amount, has_loyalty, loyalty_net, moves,
    pay_loyalty, pay_node, signed_amount, sorted, source_action, waterbend_component,
};
use super::{
    CostAction, CostHost, CostResource, ManaComponent, OwnSymbols, PayError, PayState,
    cost_node_is_late,
};
use crate::mana::{ManaPool, SpendPurpose, plan_payment, spend};

/// The most states one search visits: the ways it tries to pick objects for an item.
const MAX_STATES: u32 = 4096;

/// The most scratch boards one search pays on. Each is a copy of the whole match, some hundred
/// times a state.
const MAX_BOARDS: u32 = 512;

/// What a search may still do. Shared by all searches for one cost.
#[derive(Clone, Debug)]
pub(crate) struct Budget {
    states: u32,
    boards: u32,
    /// The states set aside for [`Budget::aside`].
    aside: u32,
    /// Whether a cost counts as payable if the search gives up.
    if_unknown: bool,
}

impl Budget {
    /// For a payment or an offer: a cost counts as payable unless the search shows that it isn't.
    pub(crate) fn new() -> Budget {
        Budget::answering(true)
    }

    /// With `if_unknown` as the answer of [`payable`] if the search gives up.
    pub(crate) fn answering(if_unknown: bool) -> Budget {
        Budget {
            states: MAX_STATES,
            boards: MAX_BOARDS,
            aside: MAX_STATES,
            if_unknown,
        }
    }

    /// Runs a search on a model that only saves a search on scratch boards. It spends the states set
    /// aside, so that giving up leaves the boards what they would have had without it.
    fn aside<T>(&mut self, search: impl FnOnce(&mut Budget) -> T) -> T {
        std::mem::swap(&mut self.states, &mut self.aside);
        let found = search(self);
        std::mem::swap(&mut self.states, &mut self.aside);
        found
    }

    fn state(&mut self) -> Result<(), LimitReached> {
        self.states = self.states.checked_sub(1).ok_or(LimitReached)?;
        Ok(())
    }

    fn board(&mut self) -> Result<(), LimitReached> {
        self.state()?;
        self.boards = self.boards.checked_sub(1).ok_or(LimitReached)?;
        #[cfg(test)]
        BOARDS.with(|boards| boards.set(boards.get().saturating_add(1)));
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    /// The scratch boards that searches on this thread paid on, for tests of the work.
    pub(crate) static BOARDS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The search gave up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LimitReached;

/// What a search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Assignment {
    /// The first assignment that pays everything: the objects of each item, in payment order.
    Found(Vec<Vec<ObjectId>>),
    /// No assignment pays everything.
    Impossible,
    /// Unknown: the search gave up.
    LimitReached,
}

/// A rule of the host for one cost item, besides the item's own selector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickRule {
    /// None.
    Any,
    /// Only these objects can be picked (an announced sacrifice, CR 601.2b; an unblocked attacker,
    /// CR 702.49a).
    Only(Vec<ObjectId>),
    /// Nothing is picked: the item is paid, or can't be.
    Met(bool),
    /// Any number of these objects with a total of at least `least` (crew, CR 702.122a; saddle, CR
    /// 702.171a).
    Total {
        /// Each object with what it contributes.
        values: Vec<(ObjectId, i64)>,
        /// The total needed.
        least: i64,
    },
}

/// The items of a cost while it is paid, and how many of them had their turn. Kept by the host
/// ([`PayState::items_ahead`]) only during the payment: never encoded or hashed.
#[derive(Clone, Debug)]
pub struct ItemsAhead {
    plan: Arc<Plan>,
    next: usize,
}

#[derive(Clone, Debug, Default)]
struct Plan {
    /// The object whose cost is paid, and the source the host pays it with.
    payer: Option<(ObjectId, ObjectId)>,
    leaves: Vec<Leaf>,
    /// For each leaf the first one that picks in the same way.
    kinds: Vec<usize>,
    /// How many objects all leaves use up together. `None` if one of them is not a plain number of
    /// picks, so that the search is needed to tell.
    needs: Option<u64>,
    /// Whether the host tracks the own symbols over the whole cost.
    tracked: bool,
    /// See [`movers`].
    movers: Option<Vec<ObjectId>>,
    /// See [`plentiful`]. Empty: none is.
    plentiful: Vec<bool>,
}

/// One item that is no COMPOSITE and no LOYALTY.
#[derive(Clone, Debug)]
struct Leaf {
    node: CostAST,
    /// The item with symbols of its own it is in, unless the host tracks them all.
    scope: Option<usize>,
    /// What it picks from, if the item names that without a selector of its own.
    made: Option<ObjectSelectorAST>,
}

impl Leaf {
    fn new(node: &CostAST, scope: Option<usize>) -> Leaf {
        let made = match node {
            // CR 701.3d.
            CostAST::Detach { object } => Some(object.clone()),
            // CR 701.68b: one creature that the payer controls.
            CostAST::Blight { .. } => Some(ObjectSelectorAST::Filter(SelectorFilter {
                zones: Some(vec![Zone::Battlefield]),
                predicate: Some(Box::new(PredicateAST::IsCreature)),
                count: None,
                ordering: None,
            })),
            _ => None,
        };
        Leaf {
            node: node.clone(),
            scope,
            made,
        }
    }

    fn selector(&self) -> Option<&ObjectSelectorAST> {
        self.made.as_ref().or_else(|| selector_of(&self.node))
    }
}

/// How many leaves [`flatten`] makes of `item`.
fn leaf_count(item: &CostAST) -> usize {
    match item {
        CostAST::Loyalty { .. } => 0,
        CostAST::Composite { costs } => costs.iter().map(leaf_count).sum(),
        _ => 1,
    }
}

/// The leaves of `items`, which are in payment order. Inside a COMPOSITE the late parts come last
/// (CR 601.2h), as in `composite_parts`. LOYALTY is left out: it picks nothing, and its changes are
/// combined before the payment (CR 606.5).
fn flatten<'a>(
    items: impl Iterator<Item = &'a CostAST>,
    source: ObjectId,
    tracked: bool,
) -> Vec<Leaf> {
    fn add(item: &CostAST, scope: Option<usize>, out: &mut Vec<Leaf>) {
        match item {
            CostAST::Loyalty { .. } => {}
            CostAST::Composite { costs } => {
                let (late, first): (Vec<_>, Vec<_>) =
                    costs.iter().partition(|cost| cost_node_is_late(cost));
                for part in first.into_iter().chain(late) {
                    add(part, scope, out);
                }
            }
            node => out.push(Leaf::new(node, scope)),
        }
    }
    let mut out = Vec::new();
    for (i, item) in items.enumerate() {
        let own = !tracked && OwnSymbols::of(source, std::slice::from_ref(item)).is_due();
        add(item, own.then_some(i), &mut out);
    }
    out
}

/// The number of objects an item picks, if that is all there is to it.
fn plain_picks(node: &CostAST) -> Option<u64> {
    let literal = |v: &ValueExpressionAST| match v {
        ValueExpressionAST::Literal(n) => u64::try_from(*n).ok(),
        _ => None,
    };
    match node {
        CostAST::TapObjects { count, .. }
        | CostAST::UntapObjects { count, .. }
        | CostAST::Sacrifice { count, .. }
        | CostAST::ReturnManyToHand { count, .. }
        | CostAST::RevealMany { count, .. }
        | CostAST::BeholdMany { count, .. }
        | CostAST::PutManyInLibrary { count, .. }
        | CostAST::ExileFromZone {
            count: Some(count),
            min_total_mv: None,
            ..
        } => literal(count),
        CostAST::Discard { count, random, .. } if *random != Some(true) => literal(count),
        CostAST::RemoveCounters { amount, .. }
        | CostAST::PutCounters { amount, .. }
        | CostAST::Blight { amount } => literal(amount).map(|n| n.min(1)),
        shown if shown_choice(shown).is_some() => Some(0),
        CostAST::ReturnToHand { .. }
        | CostAST::Reveal { .. }
        | CostAST::Behold { .. }
        | CostAST::PutInLibrary { .. }
        | CostAST::ExileToGraveyard { .. } => Some(1),
        CostAST::TapSource
        | CostAST::UntapSource
        | CostAST::ExertSource
        | CostAST::RevealChoice { .. }
        | CostAST::RollDie { .. }
        | CostAST::PayLife { .. }
        | CostAST::PayEnergy { .. }
        | CostAST::PlayersGainLife { .. } => Some(0),
        _ => None,
    }
}

/// Whether what `node` picks is only shown, so that it can pay another item too (CR 701.4,
/// 701.20).
fn only_shows(node: &CostAST) -> bool {
    matches!(
        node,
        CostAST::Reveal { .. }
            | CostAST::RevealMany { .. }
            | CostAST::BeholdMany { .. }
            | CostAST::Behold { exile: false, .. }
    )
}

impl ItemsAhead {
    /// The payment of `items`, in this order, for `payer` with the source `source`, none of them
    /// paid.
    pub(crate) fn new<S: CostHost + PayState>(
        state: &S,
        player: PlayerId,
        payer: ObjectId,
        source: ObjectId,
        items: &[&CostAST],
    ) -> ItemsAhead {
        let tracked = state.own_symbols().is_some_and(|own| own.is_of(source));
        let leaves = flatten(items.iter().copied(), source, tracked);
        let mut plan = Plan {
            payer: Some((payer, source)),
            tracked,
            ..Plan::default()
        };
        if leaves.len() > 1 {
            let mut firsts: Vec<usize> = Vec::new();
            for (i, leaf) in leaves.iter().enumerate() {
                let same = firsts.iter().copied().find(|&first| {
                    leaves
                        .get(first)
                        .is_some_and(|other| same_pick(&other.node, &leaf.node))
                });
                plan.kinds.push(same.unwrap_or(i));
                if same.is_none() {
                    firsts.push(i);
                }
            }
            plan.needs = leaves.iter().try_fold(0u64, |total, leaf| {
                let picks = plain_picks(&leaf.node)?;
                Some(match only_shows(&leaf.node) {
                    // What is only revealed is still there afterwards.
                    true => total,
                    false => total.saturating_add(picks),
                })
            });
            plan.movers = movers(state, player, &leaves);
        }
        plan.leaves = leaves;
        let by = Payer {
            player,
            id: payer,
            source,
        };
        plan.plentiful = plentiful(state, by, &plan);
        ItemsAhead {
            plan: Arc::new(plan),
            next: 0,
        }
    }

    /// Nothing to be paid afterwards: for a scratch board on which the whole cost is looked at.
    pub(crate) fn nothing() -> ItemsAhead {
        ItemsAhead {
            plan: Arc::default(),
            next: 0,
        }
    }

    /// The same payment, in which `by` is paid for `item`, whose turn it is: one of the ways that
    /// `item` can be paid. `None` if it isn't the turn of `item`.
    pub(crate) fn with_way(&self, item: &CostAST, by: &CostAST) -> Option<ItemsAhead> {
        let mut plan = Plan::clone(&self.plan);
        let leaf = plan.leaves.get_mut(self.next.checked_sub(1)?)?;
        if leaf.node != *item {
            return None;
        }
        *leaf = Leaf::new(by, leaf.scope);
        Some(ItemsAhead {
            plan: Arc::new(plan),
            next: self.next,
        })
    }

    /// The turn of the first item, for a test.
    #[cfg(test)]
    pub(super) fn after_first(mut self) -> ItemsAhead {
        self.next = 1;
        self
    }

    fn rest(&self) -> &[Leaf] {
        self.plan.leaves.get(self.next..).unwrap_or_default()
    }
}

/// Whether two items pick with the same action from the same objects.
fn same_pick(a: &CostAST, b: &CostAST) -> bool {
    match (a, b) {
        (CostAST::Sacrifice { selector: a, .. }, CostAST::Sacrifice { selector: b, .. })
        | (CostAST::TapObjects { selector: a, .. }, CostAST::TapObjects { selector: b, .. })
        | (CostAST::UntapObjects { selector: a, .. }, CostAST::UntapObjects { selector: b, .. })
        | (CostAST::ReturnToHand { selector: a }, CostAST::ReturnToHand { selector: b })
        | (CostAST::Reveal { selector: a }, CostAST::Reveal { selector: b })
        | (
            CostAST::ReturnManyToHand { selector: a, .. },
            CostAST::ReturnManyToHand { selector: b, .. },
        )
        | (CostAST::Discard { selector: a, .. }, CostAST::Discard { selector: b, .. }) => a == b,
        (
            CostAST::ExileFromZone {
                zone: x,
                selector: a,
                ..
            },
            CostAST::ExileFromZone {
                zone: y,
                selector: b,
                ..
            },
        ) => x == y && a == b,
        _ => a == b,
    }
}

/// The turn of `item` has come, one of those of [`PayState::begin_items`]: from now on only what
/// follows it is ahead.
pub(crate) fn take_turn<S: PayState>(state: &mut S, item: &CostAST) {
    if let Some(mut ahead) = state.items_ahead().cloned() {
        ahead.next = ahead.next.saturating_add(leaf_count(item));
        state.set_items_ahead(Some(ahead));
    }
}

/// The turn of a COMPOSITE of `costs` has come, and with it that of its first part.
/// [`take_turn`] follows for each part.
pub(crate) fn enter_composite<S: PayState>(state: &mut S, costs: &[CostAST]) {
    if let Some(mut ahead) = state.items_ahead().cloned() {
        let inside: usize = costs.iter().map(leaf_count).sum();
        ahead.next = ahead.next.saturating_sub(inside);
        state.set_items_ahead(Some(ahead));
    }
}

// ---------------------------------------------------------------------------------------------
// What a payment can change
// ---------------------------------------------------------------------------------------------

/// The last layer whose effects decide whether an object matches `selector`. `None` if something
/// other than the object itself decides, such as a number of permanents.
pub(crate) fn reads(selector: &ObjectSelectorAST) -> Option<Layer> {
    match selector {
        ObjectSelectorAST::Ref(ReferenceAST::SelfRef) => Some(Layer::L2),
        ObjectSelectorAST::Ref(_) => None,
        ObjectSelectorAST::Filter(f) => {
            if f.count.is_some() || f.ordering.is_some() {
                return None;
            }
            f.predicate.as_deref().map_or(Some(Layer::L2), predicate)
        }
    }
}

fn predicate(p: &PredicateAST) -> Option<Layer> {
    // CR 607.2d. No layer changes what was chosen for the source.
    let fixed = |v: &ValueExpressionAST| match v {
        ValueExpressionAST::Literal(_) => true,
        ValueExpressionAST::Memory(key) => key == "chosenNumber",
        _ => false,
    };
    let player = |s: &PlayerSelectorAST| match s {
        PlayerSelectorAST::Ref(r) => {
            matches!(
                r,
                ReferenceAST::Controller
                    | ReferenceAST::Owner
                    | ReferenceAST::ActivePlayer
                    | ReferenceAST::EachOpponent
            ) || matches!(r, ReferenceAST::Remembered { key } if crate::memory::chosen_player_key(key))
        }
        PlayerSelectorAST::Players(_) => true,
    };
    match p {
        PredicateAST::And(all) | PredicateAST::Or(all) => all
            .iter()
            .map(predicate)
            .try_fold(Layer::L2, |top, layer| Some(top.max(layer?))),
        PredicateAST::Not(p) => predicate(p),
        PredicateAST::IsPlayer
        | PredicateAST::IsCardOrToken
        | PredicateAST::IsToken
        | PredicateAST::FaceUp
        | PredicateAST::FaceDown
        | PredicateAST::Tapped
        | PredicateAST::Untapped
        | PredicateAST::Attacking
        | PredicateAST::Blocking
        | PredicateAST::Blocked
        | PredicateAST::Unblocked
        | PredicateAST::EnteredThisTurn
        | PredicateAST::PutIntoZoneThisTurn { .. }
        | PredicateAST::WasCast
        | PredicateAST::HasDesignation { .. }
        | PredicateAST::SameAs {
            reference: ReferenceAST::SelfRef,
        } => Some(Layer::L2),
        PredicateAST::SameAs {
            reference: ReferenceAST::Remembered { key },
        } if key == "chosenObject" => Some(Layer::L2),
        PredicateAST::HasCounter { compare, .. } => compare
            .as_ref()
            .is_none_or(|(_, v)| fixed(v))
            .then_some(Layer::L2),
        PredicateAST::ControlledBy { player: s } | PredicateAST::OwnedBy { player: s } => {
            player(s).then_some(Layer::L2)
        }
        PredicateAST::TextTokenMatch { .. }
        | PredicateAST::HasManaSymbol { .. }
        | PredicateAST::HasName { .. }
        | PredicateAST::HasNameIn { .. } => Some(Layer::L3),
        PredicateAST::ManaValue { value, .. } => fixed(value).then_some(Layer::L3),
        PredicateAST::HasAdventure
        | PredicateAST::IsDoubleFaced
        | PredicateAST::IsCreature
        | PredicateAST::IsLand
        | PredicateAST::IsPermanent
        | PredicateAST::HasCardType { .. }
        | PredicateAST::HasSubtype { .. }
        | PredicateAST::HasSupertype { .. } => Some(Layer::L4),
        PredicateAST::IsColorless
        | PredicateAST::IsMulticolored
        | PredicateAST::HasColor { .. } => Some(Layer::L5),
        PredicateAST::HasKeyword { .. }
        | PredicateAST::HasAbility { .. }
        | PredicateAST::NoAbilities => Some(Layer::L6),
        PredicateAST::Power { value, .. }
        | PredicateAST::Toughness { value, .. }
        | PredicateAST::BasePower { value, .. }
        | PredicateAST::BaseToughness { value, .. } => fixed(value).then_some(Layer::L7d),
        PredicateAST::SameAs { .. }
        | PredicateAST::CouldBeTargetOf { .. }
        | PredicateAST::CouldProduce { .. }
        | PredicateAST::Targets { .. }
        | PredicateAST::ControllerMatches { .. }
        | PredicateAST::TargetedBy { .. }
        | PredicateAST::AttachedTo { .. }
        | PredicateAST::HasAttached { .. }
        | PredicateAST::Blocks { .. }
        | PredicateAST::BlockedBy { .. }
        | PredicateAST::AttackingPlayer { .. }
        | PredicateAST::AttackingLuminary { .. }
        | PredicateAST::DamageThisTurn { .. }
        | PredicateAST::BlockPairThisTurn { .. }
        | PredicateAST::AttackedBy { .. }
        | PredicateAST::WasAttachedTo { .. }
        | PredicateAST::HadAttached { .. }
        | PredicateAST::DamagedThisGame { .. }
        | PredicateAST::HasAbilityId { .. }
        | PredicateAST::CrewedThisTurn { .. }
        | PredicateAST::CountersPutThisTurn { .. }
        | PredicateAST::AttackedLastTurn { .. }
        | PredicateAST::AttackedThisTurn { .. }
        | PredicateAST::CouldBeEnchantedBy { .. }
        | PredicateAST::ControlledSinceTurnBegan
        | PredicateAST::ControlledSinceYourTurnBegan
        | PredicateAST::ProtectedBy { .. }
        | PredicateAST::HasMost { .. }
        | PredicateAST::Enchants { .. }
        | PredicateAST::BandedWith { .. }
        | PredicateAST::PairedWith { .. }
        | PredicateAST::ExploitedBy { .. }
        | PredicateAST::ExiledBy { .. }
        | PredicateAST::DrawnThisTurn { .. }
        | PredicateAST::EnteredSinceYourLastTurn
        | PredicateAST::CastFromZone { .. }
        | PredicateAST::ZonePosition { .. }
        | PredicateAST::Shares { .. }
        | PredicateAST::SharesAny { .. }
        | PredicateAST::Controls { .. }
        | PredicateAST::PlayerHasMaxSpeed { .. }
        | PredicateAST::Compare { .. } => None,
    }
}

/// Whether `test` holds for some part of the predicate of `selector`.
fn mentions(selector: &ObjectSelectorAST, test: &dyn Fn(&PredicateAST) -> bool) -> bool {
    fn part(p: &PredicateAST, test: &dyn Fn(&PredicateAST) -> bool) -> bool {
        match p {
            PredicateAST::And(all) | PredicateAST::Or(all) => all.iter().any(|p| part(p, test)),
            PredicateAST::Not(p) => part(p, test),
            p => test(p),
        }
    }
    match selector {
        ObjectSelectorAST::Ref(_) => false,
        ObjectSelectorAST::Filter(f) => f.predicate.as_deref().is_some_and(|p| part(p, test)),
    }
}

/// Whether `selector` tells tapped objects from untapped ones.
pub(crate) fn reads_status(selector: &ObjectSelectorAST) -> bool {
    mentions(selector, &|p| {
        matches!(p, PredicateAST::Tapped | PredicateAST::Untapped)
    })
}

/// REVEAL of `{"ref":"REMEMBERED","key":…}` shows what the source keeps in secret, a choice made
/// earlier, and no card (CR 607.2d).
pub(crate) fn shown_choice(node: &CostAST) -> Option<&str> {
    match node {
        CostAST::Reveal {
            selector: ObjectSelectorAST::Ref(ReferenceAST::Remembered { key }),
        } => Some(key),
        _ => None,
    }
}

/// What a cost item picks its objects from.
pub(crate) fn selector_of(node: &CostAST) -> Option<&ObjectSelectorAST> {
    if shown_choice(node).is_some() {
        return None;
    }
    match node.ungrouped() {
        CostAST::TapPower { selector, .. } | CostAST::BeholdMany { selector, .. } => Some(selector),
        CostAST::TapObjects { selector, .. }
        | CostAST::UntapObjects { selector, .. }
        | CostAST::Sacrifice { selector, .. }
        | CostAST::Discard { selector, .. }
        | CostAST::ExileFromZone { selector, .. }
        | CostAST::ReturnToHand { selector }
        | CostAST::ReturnManyToHand { selector, .. }
        | CostAST::PutInLibrary { selector, .. }
        | CostAST::PutManyInLibrary { selector, .. }
        | CostAST::ExileToGraveyard { selector }
        | CostAST::Behold { selector, .. }
        | CostAST::Reveal { selector }
        | CostAST::RevealMany { selector, .. }
        | CostAST::RemoveCounters { from: selector, .. }
        | CostAST::RemoveSelectedCounters { from: selector, .. }
        | CostAST::PutCounters { on: selector, .. } => Some(selector),
        _ => None,
    }
}

fn amount_of(node: &CostAST) -> Option<&ValueExpressionAST> {
    match node.ungrouped() {
        CostAST::TapPower { least: v, .. }
        | CostAST::BeholdMany { count: v, .. }
        | CostAST::PutManyInLibrary { count: v, .. } => Some(v),
        CostAST::PayLife { amount: v }
        | CostAST::PayEnergy { amount: v }
        | CostAST::PlayersGainLife { amount: v, .. }
        | CostAST::TapObjects { count: v, .. }
        | CostAST::UntapObjects { count: v, .. }
        | CostAST::Sacrifice { count: v, .. }
        | CostAST::Discard { count: v, .. }
        | CostAST::ReturnManyToHand { count: v, .. }
        | CostAST::RevealMany { count: v, .. }
        | CostAST::RemoveCounters { amount: v, .. }
        | CostAST::RemoveSelectedCounters { amount: v, .. }
        | CostAST::PutCounters { amount: v, .. }
        | CostAST::Blight { amount: v }
        | CostAST::Mill { amount: v }
        | CostAST::CollectEvidence { n: v } => Some(v),
        CostAST::ExileFromZone {
            count,
            min_total_mv,
            ..
        } => count.as_ref().or(min_total_mv.as_ref()),
        _ => None,
    }
}

/// The zones other than the battlefield that `node` picks from, and those it moves objects to.
fn zones_of(node: &CostAST) -> (Vec<Zone>, &'static [Zone]) {
    let mut from = match selector_of(node) {
        Some(ObjectSelectorAST::Filter(f)) => f.zones.clone().unwrap_or_default(),
        _ => vec![],
    };
    let to: &[Zone] = match node.ungrouped() {
        CostAST::Sacrifice { .. } => &[Zone::Graveyard],
        CostAST::ReturnToHand { .. } | CostAST::ReturnManyToHand { .. } => &[Zone::Hand],
        CostAST::Discard { .. } => {
            from.push(Zone::Hand);
            &[Zone::Graveyard]
        }
        CostAST::Reveal { .. } | CostAST::RevealMany { .. } | CostAST::BeholdMany { .. } => {
            from.push(Zone::Hand);
            &[]
        }
        CostAST::Behold { exile, .. } => {
            from.push(Zone::Hand);
            if *exile { &[Zone::Exile] } else { &[] }
        }
        CostAST::ExileToGraveyard { .. } => {
            from.push(Zone::Exile);
            &[Zone::Graveyard]
        }
        CostAST::PutInLibrary { zone, .. } | CostAST::PutManyInLibrary { zone, .. } => {
            from.push(*zone);
            &[Zone::Library]
        }
        CostAST::Mill { .. } => {
            from.push(Zone::Library);
            &[Zone::Graveyard]
        }
        CostAST::ExileFromZone { zone, .. } => {
            from.push(*zone);
            &[Zone::Exile]
        }
        CostAST::CollectEvidence { .. } => {
            from.push(Zone::Graveyard);
            &[Zone::Exile]
        }
        CostAST::Forage => {
            from.push(Zone::Graveyard);
            &[Zone::Exile, Zone::Graveyard]
        }
        _ => &[],
    };
    (from, to)
}

/// The permanents that change more by leaving than what the search models: that objects are gone or
/// tapped, and which counters they have. `None`: paying `leaves` can do so in another way too.
fn movers<S: CostHost>(state: &S, player: PlayerId, leaves: &[Leaf]) -> Option<Vec<ObjectId>> {
    let mut top = Layer::L2;
    let mut fed: BTreeSet<Zone> = BTreeSet::new();
    // The kinds of counters put so far, and whether counters changed at all.
    let mut put: BTreeSet<&str> = BTreeSet::new();
    let mut counters = false;
    // Whether an item took cards from the library, and whether one milled them.
    let (mut from_library, mut milled) = (false, false);
    for leaf in leaves {
        let node = &leaf.node;
        let fixed = |v| matches!(v, &ValueExpressionAST::Literal(_) | &ValueExpressionAST::X);
        if !amount_of(node).is_none_or(fixed) {
            return None;
        }
        if let Some(selector) = leaf.selector() {
            top = top.max(reads(selector)?);
            let by_counters = |p: &PredicateAST| {
                matches!(
                    p,
                    PredicateAST::HasCounter { .. }
                        | PredicateAST::Power { .. }
                        | PredicateAST::Toughness { .. }
                )
            };
            if counters && mentions(selector, &by_counters) {
                return None;
            }
        }
        match node {
            // Their objects are found by card type and subtype.
            CostAST::Waterbend { .. } | CostAST::Forage => top = top.max(Layer::L4),
            CostAST::PutCounters { kind, .. } => {
                counters = true;
                put.insert(kind);
            }
            // CR 701.68a.
            CostAST::Blight { .. } => {
                counters = true;
                put.insert("-1/-1");
            }
            // What was attached can change others by coming off. How counters of several kinds or
            // permanents are divided is no pick of objects.
            CostAST::Detach { .. } | CostAST::RemoveSelectedCounters { .. } => return None,
            CostAST::RemoveCounters { kind, .. } => {
                counters = true;
                if put.contains(kind.as_str()) {
                    return None;
                }
            }
            _ => {}
        }
        let (from, to) = zones_of(node);
        if from.iter().any(|zone| fed.contains(zone)) {
            return None;
        }
        // CR 701.17b. Two items that take cards from the library share what is there.
        let mills = matches!(node, CostAST::Mill { .. });
        let takes = from.contains(&Zone::Library);
        if mills && from_library || milled && takes {
            return None;
        }
        from_library |= takes;
        milled |= mills;
        fed.extend(to);
    }
    state.movers(player, top)
}

// ---------------------------------------------------------------------------------------------
// The items as the search and the scratch boards see them
// ---------------------------------------------------------------------------------------------

/// Who pays, for what, and with which source.
#[derive(Clone, Copy, Debug)]
struct Payer {
    player: PlayerId,
    /// The spell or ability on the stack, or the object of a special action.
    id: ObjectId,
    source: ObjectId,
}

/// How many of the objects an item takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goal {
    /// This many.
    Count(u64),
    /// Until their total mana value reaches this.
    Total(i128),
    /// Until their total power reaches this; first all that have any.
    Power(i128),
}

/// One item with its amounts evaluated.
#[derive(Clone, Debug)]
enum Item<'a> {
    /// The source's own {T} or {Q} (CR 107.5, 107.6).
    Symbol(CostAction),
    /// Picks objects. `selector` is `None` for the whole graveyard (CR 701.59a).
    Pick {
        action: CostAction,
        selector: Option<&'a ObjectSelectorAST>,
        goal: Goal,
        rule: PickRule,
    },
    /// Three cards of the graveyard or a Food (CR 701.61a).
    Forage,
    /// Mana, or a tap for each generic one (CR 701.67a).
    Waterbend(ManaComponent, bool),
    /// A random discard (CR 701.9b): which cards leave is not looked at.
    Random {
        action: CostAction,
        selector: &'a ObjectSelectorAST,
        count: u64,
    },
    /// Life or energy.
    Resource(CostResource, i64),
    /// The source is exerted (CR 701.43).
    Exert,
    /// Cards from the top of the library are milled (CR 701.17b).
    Mill,
    /// Counters are removed in a division that isn't looked at (CR 122.1).
    Counters,
    /// Other players gain life (CR 119.7).
    LifeGain,
    /// Nothing to pay.
    Nothing,
    /// Can't be paid.
    Unpayable,
}

/// Evaluates the item at `at`.
fn evaluate<'a, S: CostHost>(state: &S, by: Payer, leaves: &'a [Leaf], at: usize) -> Item<'a> {
    let Some(leaf) = leaves.get(at) else {
        return Item::Unpayable;
    };
    let node = &leaf.node;
    let earlier = || earlier(leaves.get(..at).unwrap_or_default(), node);
    let rule = state.pick_rule(by.player, by.id, by.source, node, &earlier);
    match rule {
        PickRule::Met(true) => return Item::Nothing,
        PickRule::Met(false) => return Item::Unpayable,
        // Any number of objects with a total of its own kind: the host's rule has shown that some pay.
        PickRule::Total { values, .. } if let CostAST::Grouped { cost, .. } = node => {
            return match (cost.as_ref(), leaf.selector()) {
                (CostAST::ExileFromZone { zone, .. }, selector @ Some(_)) => Item::Pick {
                    action: CostAction::Exile { zone: *zone },
                    selector,
                    goal: Goal::Count(1),
                    rule: PickRule::Only(values.iter().map(|(id, _)| *id).collect()),
                },
                _ => Item::Unpayable,
            };
        }
        PickRule::Total { least, .. } => {
            return match leaf.selector() {
                selector @ Some(_) => Item::Pick {
                    action: CostAction::Tap,
                    selector,
                    goal: Goal::Power(i128::from(least)),
                    rule,
                },
                None => Item::Unpayable,
            };
        }
        PickRule::Any | PickRule::Only(_) => {}
    }
    try_evaluate(state, by, leaf, rule).unwrap_or(Item::Unpayable)
}

fn try_evaluate<'a, S: CostHost>(
    state: &S,
    by: Payer,
    leaf: &'a Leaf,
    rule: PickRule,
) -> Result<Item<'a>, PayError> {
    let count = |v: &ValueExpressionAST| count_amount(state, by.player, by.source, v);
    let number = |v: &ValueExpressionAST| signed_amount(state, by.player, by.source, v);
    let pick = |action, selector, goal| match goal {
        Goal::Count(0) | Goal::Total(0) => Item::Nothing,
        goal => Item::Pick {
            action,
            selector,
            goal,
            rule,
        },
    };
    Ok(match leaf.node.ungrouped() {
        // The host's rule gives the total.
        CostAST::TapPower { .. } | CostAST::Grouped { .. } => Item::Unpayable,
        CostAST::BeholdMany { selector, count: k } => pick(
            CostAction::Behold { exile: false },
            Some(selector),
            Goal::Count(count(k)?),
        ),
        CostAST::TapSource => Item::Symbol(CostAction::Tap),
        CostAST::UntapSource => Item::Symbol(CostAction::Untap),
        CostAST::TapObjects { selector, count: k } => {
            pick(CostAction::Tap, Some(selector), Goal::Count(count(k)?))
        }
        CostAST::UntapObjects { selector, count: k } => {
            pick(CostAction::Untap, Some(selector), Goal::Count(count(k)?))
        }
        CostAST::Sacrifice { selector, count: k } => pick(
            CostAction::Sacrifice,
            Some(selector),
            Goal::Count(count(k)?),
        ),
        CostAST::Discard {
            selector,
            count: k,
            random,
        } => {
            let random = *random == Some(true);
            let action = CostAction::Discard { random };
            match count(k)? {
                0 => Item::Nothing,
                count if random => Item::Random {
                    action,
                    selector,
                    count,
                },
                n => pick(action, Some(selector), Goal::Count(n)),
            }
        }
        CostAST::ExileFromZone {
            zone,
            selector,
            count: k,
            min_total_mv,
        } => {
            let goal = match (k, min_total_mv) {
                (Some(k), None) => Goal::Count(count(k)?),
                (None, Some(n)) => Goal::Total(i128::from(count(n)?)),
                _ => return Err(PayError::Unpayable),
            };
            pick(CostAction::Exile { zone: *zone }, Some(selector), goal)
        }
        CostAST::RemoveCounters { from, kind, amount } => match count(amount)? {
            0 => Item::Nothing,
            amount => {
                let kind = kind.clone();
                let action = CostAction::RemoveCounters { kind, amount };
                pick(action, Some(from), Goal::Count(1))
            }
        },
        node if super::payer_counters(node).is_some() => Item::Nothing,
        CostAST::PutCounters { on, kind, amount } => match count(amount)? {
            0 => Item::Nothing,
            amount => {
                let kind = kind.clone();
                let action = CostAction::PutCounters { kind, amount };
                pick(action, Some(on), Goal::Count(1))
            }
        },
        CostAST::ReturnToHand { selector } => {
            pick(CostAction::ReturnToHand, Some(selector), Goal::Count(1))
        }
        CostAST::ReturnManyToHand { selector, count: k } => pick(
            CostAction::ReturnToHand,
            Some(selector),
            Goal::Count(count(k)?),
        ),
        CostAST::ExileToGraveyard { selector } => {
            pick(CostAction::ExileToGraveyard, Some(selector), Goal::Count(1))
        }
        CostAST::PutInLibrary {
            zone,
            selector,
            bottom,
        } => {
            let (zone, bottom) = (*zone, *bottom);
            let action = CostAction::PutInLibrary { zone, bottom };
            pick(action, Some(selector), Goal::Count(1))
        }
        shown if shown_choice(shown).is_some() => Item::Nothing,
        CostAST::PutManyInLibrary {
            zone,
            selector,
            bottom,
            count: k,
        } => {
            let (zone, bottom) = (*zone, *bottom);
            let action = CostAction::PutInLibrary { zone, bottom };
            pick(action, Some(selector), Goal::Count(count(k)?))
        }
        CostAST::Reveal { selector } => pick(CostAction::Reveal, Some(selector), Goal::Count(1)),
        CostAST::RevealMany { selector, count: k } => {
            pick(CostAction::Reveal, Some(selector), Goal::Count(count(k)?))
        }
        CostAST::Behold { selector, exile } => {
            let action = CostAction::Behold { exile: *exile };
            pick(action, Some(selector), Goal::Count(1))
        }
        CostAST::Detach { .. } => pick(CostAction::Detach, leaf.selector(), Goal::Count(1)),
        CostAST::Blight { amount } => match count(amount)? {
            0 => Item::Nothing,
            amount => {
                let kind = "-1/-1".to_owned();
                let action = CostAction::PutCounters { kind, amount };
                pick(action, leaf.selector(), Goal::Count(1))
            }
        },
        CostAST::ExertSource => Item::Exert,
        CostAST::RevealChoice { store } => {
            if state.has_kept_choice(by.source, store) {
                Item::LifeGain
            } else {
                Item::Unpayable
            }
        }
        // Nothing of it can be planned, and nothing prevents it.
        CostAST::RollDie { .. } => Item::Nothing,
        CostAST::Mill { amount } => match count(amount)? {
            0 => Item::Nothing,
            _ => Item::Mill,
        },
        CostAST::RemoveSelectedCounters { amount, .. } => match count(amount)? {
            0 => Item::Nothing,
            _ => Item::Counters,
        },
        CostAST::PlayersGainLife { .. } => {
            if state.players_can_gain_life(by.player, by.source, &leaf.node) {
                Item::LifeGain
            } else {
                Item::Unpayable
            }
        }
        CostAST::CollectEvidence { n } => {
            let zone = Zone::Graveyard;
            let goal = Goal::Total(i128::from(count(n)?));
            pick(CostAction::Exile { zone }, None, goal)
        }
        CostAST::Forage => Item::Forage,
        CostAST::Waterbend {
            mana,
            creatures_only,
        } => Item::Waterbend(waterbend_component(mana)?, *creatures_only),
        CostAST::PayLife { amount } => Item::Resource(CostResource::Life, number(amount)?),
        CostAST::PayEnergy { amount } => Item::Resource(CostResource::Energy, number(amount)?),
        // CR 601.2b. Only the announced branch of a PAY_ONE_OF is paid.
        CostAST::PayMana { .. }
        | CostAST::Loyalty { .. }
        | CostAST::PayOneOf { .. }
        | CostAST::Composite { .. } => Item::Unpayable,
    })
}

/// How many of `before` have the same selector as `node` (see [`CostHost::pick_rule`]).
fn earlier(before: &[Leaf], node: &CostAST) -> usize {
    let CostAST::Sacrifice { selector, .. } = node else {
        return 0;
    };
    before
        .iter()
        .filter(
            |leaf| matches!(&leaf.node, CostAST::Sacrifice { selector: s, .. } if s == selector),
        )
        .count()
}

/// CR 701.61a: what is done to the objects picked for FORAGE: three cards are exiled, one Food is
/// sacrificed.
pub(crate) fn foraged(objects: usize) -> CostAction {
    match objects {
        3 => CostAction::Exile {
            zone: Zone::Graveyard,
        },
        _ => CostAction::Sacrifice,
    }
}

// ---------------------------------------------------------------------------------------------
// The ways to pick objects for one item
// ---------------------------------------------------------------------------------------------

/// All ways to reach `goal` with objects of one ordered list, in lexicographic order, without
/// those that differ only by objects of the same class.
struct Ways {
    /// The class of each position. Equal ones have the same weight.
    classes: Rc<Vec<u32>>,
    /// What each position adds to a total.
    weights: Rc<Vec<i128>>,
    goal: Goal,
    started: bool,
    /// The positions taken, ascending, and what they add up to.
    taken: Vec<usize>,
    sum: i128,
    /// The classes that can't be taken any more, each with the position that was left out.
    barred: BTreeMap<u32, usize>,
}

impl Ways {
    fn new(classes: Rc<Vec<u32>>, weights: Rc<Vec<i128>>, goal: Goal) -> Ways {
        Ways {
            classes,
            weights,
            goal,
            started: false,
            taken: Vec::new(),
            sum: 0,
            barred: BTreeMap::new(),
        }
    }

    fn weight(&self, at: usize) -> i128 {
        match self.goal {
            Goal::Count(_) => 1,
            _ => self.weights.get(at).copied().unwrap_or_default(),
        }
    }

    fn target(&self) -> i128 {
        match self.goal {
            Goal::Count(n) => i128::from(n),
            Goal::Total(n) | Goal::Power(n) => n,
        }
    }

    fn open(&self, at: usize) -> bool {
        // Power that adds nothing is never needed.
        let useful = !matches!(self.goal, Goal::Power(_)) || self.weight(at) > 0;
        useful
            && self
                .classes
                .get(at)
                .is_some_and(|c| !self.barred.contains_key(c))
    }

    /// Whether everything left from `at` on reaches the goal.
    fn reachable(&self, at: usize) -> bool {
        let left: i128 = (at..self.classes.len())
            .filter(|&i| self.open(i))
            .map(|i| self.weight(i))
            .sum();
        self.sum.saturating_add(left) >= self.target()
    }

    fn next(&mut self, budget: &mut Budget) -> Result<Option<Vec<usize>>, LimitReached> {
        let mut at = 0;
        if self.started {
            match self.leave_out_last() {
                Some(next) => at = next,
                None => return Ok(None),
            }
        }
        self.started = true;
        loop {
            budget.state()?;
            if self.reachable(at) {
                while self.sum < self.target() && at < self.classes.len() {
                    if self.open(at) {
                        self.taken.push(at);
                        self.sum = self.sum.saturating_add(self.weight(at));
                    }
                    at += 1;
                }
                return Ok(Some(self.taken.clone()));
            }
            match self.leave_out_last() {
                Some(next) => at = next,
                None => return Ok(None),
            }
        }
    }

    /// Leaves out the last object taken and its class from there on. Returns the next position.
    fn leave_out_last(&mut self) -> Option<usize> {
        let last = self.taken.pop()?;
        self.sum = self.sum.saturating_sub(self.weight(last));
        self.barred.retain(|_, at| *at < last);
        if let Some(&class) = self.classes.get(last) {
            self.barred.insert(class, last);
        }
        Some(last.saturating_add(1))
    }
}

/// Objects to pick from, in the order they are tried.
#[derive(Clone, Debug)]
struct Order<T> {
    objects: Vec<T>,
    classes: Rc<Vec<u32>>,
    weights: Rc<Vec<i128>>,
}

impl<T> Order<T> {
    /// Objects of which nobody knows whether some are alike.
    fn all_different(objects: Vec<T>, weights: Vec<i128>) -> Order<T> {
        Order {
            classes: Rc::new((0..).take(objects.len()).collect()),
            weights: Rc::new(weights),
            objects,
        }
    }
}

/// The picks for one item that are still to be tried.
struct Options<T> {
    /// The lists to pick from, the next one last.
    stages: Vec<(Rc<Order<T>>, Ways)>,
    /// Tried before all others.
    first: Option<Vec<T>>,
    /// In every pick, without which the others reach what is left of the goal.
    forced: Option<T>,
}

impl<T: Copy + PartialEq> Options<T> {
    fn none() -> Options<T> {
        Options {
            stages: Vec::new(),
            first: None,
            forced: None,
        }
    }

    /// The one way of an item that picks nothing.
    fn one() -> Options<T> {
        Options {
            first: Some(Vec::new()),
            ..Options::none()
        }
    }

    /// Every way to reach one of `goals` with `order`, the first goal first. With `forced`, only
    /// those it is in.
    fn of(
        order: Order<T>,
        goals: impl DoubleEndedIterator<Item = Goal>,
        forced: Option<T>,
    ) -> Self {
        let mut options = Options::none();
        options.then(order, goals, forced);
        options
    }

    /// Adds [`Options::of`] in front of what there is.
    fn then(
        &mut self,
        mut order: Order<T>,
        goals: impl DoubleEndedIterator<Item = Goal>,
        forced: Option<T>,
    ) {
        let mut weight = 0;
        if let Some(object) = forced {
            let Some(at) = order.objects.iter().position(|o| *o == object) else {
                return;
            };
            order.objects.remove(at);
            Rc::make_mut(&mut order.classes).remove(at);
            weight = Rc::make_mut(&mut order.weights).remove(at);
            self.forced = forced;
        }
        let order = Rc::new(order);
        for goal in goals.rev() {
            let goal = match goal {
                goal if forced.is_none() => goal,
                Goal::Count(0) => continue,
                Goal::Count(n) => Goal::Count(n - 1),
                Goal::Total(n) => Goal::Total(n.saturating_sub(weight)),
                Goal::Power(n) => Goal::Power(n.saturating_sub(weight)),
            };
            if let Goal::Power(least) = goal {
                let all: Vec<usize> = (0..order.objects.len())
                    .filter(|&i| order.weights.get(i).is_some_and(|w| *w > 0))
                    .collect();
                let total: i128 = all.iter().filter_map(|&i| order.weights.get(i)).sum();
                if total >= least {
                    let picked = all.iter().filter_map(|&i| order.objects.get(i));
                    self.first = Some(picked.copied().chain(forced).collect());
                }
            }
            let ways = Ways::new(order.classes.clone(), order.weights.clone(), goal);
            self.stages.push((order.clone(), ways));
        }
    }

    fn next(&mut self, budget: &mut Budget) -> Result<Option<Vec<T>>, LimitReached> {
        if let Some(first) = self.first.take() {
            return Ok(Some(first));
        }
        while let Some((order, ways)) = self.stages.last_mut() {
            if let Some(at) = ways.next(budget)? {
                let picked = at.iter().filter_map(|&i| order.objects.get(i));
                return Ok(Some(picked.copied().chain(self.forced).collect()));
            }
            self.stages.pop();
        }
        Ok(None)
    }
}

// ---------------------------------------------------------------------------------------------
// The search over candidate sets
// ---------------------------------------------------------------------------------------------

const UNTAPPED: u8 = 1;
const TAPPED: u8 = 2;

/// One or several like items of the cost.
struct Step {
    kind: StepKind,
    /// The leaves it stands for, each with the objects it picks.
    leaves: Vec<(usize, u64)>,
    /// The own symbols that count from here on, if they are others than before.
    enter: Option<OwnSymbols>,
}

enum StepKind {
    Symbol(CostAction),
    /// The source has to be there.
    Exert,
    Pick {
        set: usize,
        action: CostAction,
        goal: Goal,
        /// For REMOVE_COUNTERS and PUT_COUNTERS: the number of the kind, and what is added.
        counters: Option<(usize, i64)>,
    },
    Forage {
        graveyard: usize,
        foods: usize,
    },
    Waterbend {
        set: usize,
        mana: ManaComponent,
    },
    Random {
        set: usize,
        count: u64,
    },
}

/// The objects that fit one item, in either status, and what each adds to a total.
struct Set {
    fits: Vec<u8>,
    weights: Vec<i128>,
}

/// What a part of the payment has done so far.
#[derive(Clone)]
struct Paid {
    gone: Vec<bool>,
    tapped: Vec<bool>,
    /// Of every object the counters of every kind that is removed.
    counters: Vec<i64>,
    own: OwnSymbols,
    pool: ManaPool,
    /// How many objects each WATERBEND tapped: with the pool at the start they decide the pool.
    taps: Vec<u64>,
    /// The cards that random discards took from a set. Which ones is not known.
    random: Vec<(usize, u64)>,
}

/// A cost as the search sees it: the candidates of all items, read from one board.
struct Model {
    by: Payer,
    steps: Vec<Step>,
    objects: Vec<ObjectId>,
    source: Option<usize>,
    /// Whether the source can pay its own symbols if its status allows it.
    symbols_payable: bool,
    sets: Vec<Set>,
    /// How many kinds of counters are removed.
    kinds: usize,
    /// Whether an item can tell a tapped object from an untapped one.
    status_matters: Vec<bool>,
    /// For each step, and after the last, the class of each object: what this step and the later
    /// ones can tell apart. Class 0 fits none of them.
    classes: Vec<Rc<Vec<u32>>>,
    start: Paid,
    purpose: SpendPurpose,
    /// Whether objects can be tapped and mana spent in other ways before the payment.
    loose: bool,
    /// Whether something that the search doesn't see can tap the source before its {Q}.
    tapped_first: bool,
    /// The objects that only the last leaf may move.
    barred: Vec<usize>,
    /// The last leaf.
    last: usize,
}

type Key = (usize, Vec<(u32, bool, Vec<i64>, u32)>, Vec<u64>);

impl Model {
    /// Reads the candidates of `leaves` from `board`. `picks` are those of the first leaf, if the
    /// caller knows them. `None` if an item can't be paid whatever is picked.
    #[allow(
        clippy::too_many_lines,
        reason = "one pass over the items; the parts share the sets"
    )]
    fn new<S: CostHost + PayState>(
        board: &S,
        by: Payer,
        leaves: &[Leaf],
        own: &Symbols,
        picks: Option<&[ObjectId]>,
        loose: bool,
    ) -> Option<Model> {
        let Payer { player, id, source } = by;
        let items: Vec<Item<'_>> = (0..leaves.len())
            .map(|at| evaluate(board, by, leaves, at))
            .collect();
        // CR 118.3: the resources, none of which a pick changes.
        for res in [CostResource::Life, CostResource::Energy] {
            let mut total: i64 = 0;
            for item in &items {
                if let Item::Resource(r, n) = item
                    && *r == res
                {
                    total = total.checked_add(*n)?;
                }
            }
            if total > 0
                && (board.resource(player, source, res) < total
                    || res == CostResource::Life && !board.can_lose_life(player))
            {
                return None;
            }
        }
        let untaps = items
            .iter()
            .any(|item| matches!(item, Item::Symbol(CostAction::Untap)));
        let by_status = |item: &Item<'_>| match item {
            Item::Pick { selector, .. } => selector.is_some_and(reads_status),
            Item::Random { selector, .. } => reads_status(selector),
            _ => false,
        };
        // A source that is untapped now is in the lists that need that.
        let untaps = untaps
            && (board.is_tapped(source)
                || !board
                    .eligible(player, source, &CostAction::Untap, None)
                    .is_empty());
        let other = (untaps || items.iter().any(by_status))
            .then(|| board.with_status_changed(player))
            .flatten();

        // The sets, each read once: what is listed now, and with every status changed.
        let mut lists: Vec<Listed<'_>> = Vec::new();
        let mut counter_kinds: Vec<&str> = Vec::new();
        for item in &items {
            if let Item::Pick {
                action: CostAction::RemoveCounters { kind, .. },
                ..
            } = item
                && !counter_kinds.contains(&kind.as_str())
            {
                counter_kinds.push(kind);
            }
        }
        let (cards, food, taps) = (foraged(3), foraged(1), CostAction::Tap);
        let mut steps: Vec<Step> = Vec::new();
        let mut scope = own.scope;
        // Whether an item without a step was the first of its scope.
        let mut not_entered = false;
        for (i, (item, leaf)) in items.iter().zip(leaves).enumerate() {
            let mut enter = None;
            if !own.tracked && (leaf.scope != scope || not_entered) {
                not_entered = false;
                scope = leaf.scope;
                enter = Some(own.of_scope(source, leaves, scope));
            }
            let kind = match item {
                Item::Unpayable => return None,
                // None of the picks changes whether the library has the cards ([`movers`]).
                Item::Mill if !can_pay_alone(board, by, leaf) => return None,
                Item::Nothing
                | Item::Resource(..)
                | Item::Mill
                | Item::Counters
                | Item::LifeGain => {
                    not_entered |= enter.is_some();
                    continue;
                }
                Item::Exert if !can_pay_alone(board, by, leaf) => return None,
                Item::Exert => StepKind::Exert,
                Item::Waterbend(..) if loose => {
                    not_entered |= enter.is_some();
                    continue;
                }
                Item::Symbol(symbol) => StepKind::Symbol(symbol.clone()),
                Item::Pick {
                    action,
                    selector,
                    goal,
                    rule,
                } => {
                    let given = picks.filter(|_| i == 0);
                    let set = Listed::add(
                        &mut lists,
                        (board, other.as_ref()),
                        Ask {
                            given: given.is_some(),
                            action: Some(action),
                            selector: *selector,
                            rule: Some(rule),
                        },
                        &|b: &S| match (given, rule) {
                            (Some(picks), _) => picks.to_vec(),
                            (None, PickRule::Only(only)) => only.clone(),
                            (None, PickRule::Total { values, .. }) => {
                                values.iter().map(|(id, _)| *id).collect()
                            }
                            _ => b.eligible(player, source, action, *selector),
                        },
                    );
                    let number = |kind: &str| counter_kinds.iter().position(|k| *k == kind);
                    let counters = match action {
                        CostAction::RemoveCounters { kind, amount } => {
                            let n = i64::try_from(*amount).ok()?;
                            number(kind).map(|k| (k, -n))
                        }
                        CostAction::PutCounters { kind, amount } => {
                            let n = i64::try_from(*amount).unwrap_or(i64::MAX);
                            number(kind).map(|k| (k, n))
                        }
                        _ => None,
                    };
                    StepKind::Pick {
                        set,
                        action: action.clone(),
                        goal: *goal,
                        counters,
                    }
                }
                Item::Forage => StepKind::Forage {
                    graveyard: Listed::add(
                        &mut lists,
                        (board, other.as_ref()),
                        Ask::whole(&cards),
                        &|b: &S| b.eligible(player, source, &cards, None),
                    ),
                    foods: Listed::add(
                        &mut lists,
                        (board, other.as_ref()),
                        Ask::whole(&food),
                        &|b: &S| b.foods(player),
                    ),
                },
                Item::Waterbend(mana, creatures) => StepKind::Waterbend {
                    set: Listed::add(
                        &mut lists,
                        (board, other.as_ref()),
                        Ask::whole(&taps),
                        &|b: &S| b.waterbend_tappers(player, *creatures),
                    ),
                    mana: *mana,
                },
                Item::Random {
                    action,
                    selector,
                    count,
                } => StepKind::Random {
                    set: Listed::add(
                        &mut lists,
                        (board, other.as_ref()),
                        Ask {
                            selector: Some(selector),
                            ..Ask::whole(action)
                        },
                        &|b: &S| b.eligible(player, source, action, Some(selector)),
                    ),
                    count: *count,
                },
            };
            let own_number = match &kind {
                StepKind::Pick {
                    goal: Goal::Count(n),
                    ..
                } => *n,
                _ => 0,
            };
            // Like items one after another are one pick of more objects.
            if let Some(last) = steps.last_mut()
                && enter.is_none()
                && !(steps_first(picks, &last.leaves))
                && last.join(&kind)
            {
                last.leaves.push((i, own_number));
                continue;
            }
            steps.push(Step {
                kind,
                leaves: vec![(i, own_number)],
                enter,
            });
        }

        let mut objects: Vec<ObjectId> = lists
            .iter()
            .flat_map(|list| list.now.iter().chain(list.changed.iter().flatten()))
            .copied()
            .collect();
        objects.push(source);
        let objects = sorted(objects);
        let at = |id: &ObjectId| objects.binary_search(id).ok();
        let source_at = at(&source);
        let can = |symbol: CostAction| {
            board
                .eligible(player, source, &symbol, None)
                .contains(&source)
        };
        let (can_tap, can_untap) = match own.any(leaves) {
            true => (can(CostAction::Tap), can(CostAction::Untap)),
            false => (false, false),
        };
        let mut tapped: Vec<bool> = objects.iter().map(|id| board.is_tapped(*id)).collect();
        if let Some(t) = source_at.and_then(|i| tapped.get_mut(i)) {
            *t = *t && !can_tap || can_untap;
        }

        let mut sets: Vec<Set> = Vec::new();
        for Listed { ask, now, changed } in &lists {
            let tap = ask.action == Some(&CostAction::Tap);
            let mut fits = vec![0u8; objects.len()];
            let mut mark = |ids: &[ObjectId], flip: bool, both: bool| {
                for i in ids.iter().filter_map(at) {
                    let is_tapped = tapped.get(i).copied().unwrap_or_default() != flip;
                    if let Some(bits) = fits.get_mut(i) {
                        *bits |= match (both, is_tapped) {
                            (true, _) => UNTAPPED | TAPPED,
                            (false, false) => UNTAPPED,
                            (false, true) => TAPPED,
                        };
                    }
                }
            };
            mark(now, false, changed.is_none() && !tap);
            if let Some(changed) = changed {
                mark(changed, true, false);
            }
            if tap {
                fits.iter_mut().for_each(|bits| *bits &= UNTAPPED);
            }
            sets.push(Set {
                fits,
                weights: vec![0; objects.len()],
            });
        }
        for item in &items {
            let Item::Pick {
                action,
                selector,
                goal,
                rule,
            } = item
            else {
                continue;
            };
            // The candidates that a question gave are a list of their own.
            for (list, set) in lists.iter().zip(&mut sets) {
                let ask = &list.ask;
                if ask.action != Some(action) || ask.selector != *selector || ask.rule != Some(rule)
                {
                    continue;
                }
                match (goal, rule) {
                    (Goal::Total(_), _) => {
                        let weights = set.weights.iter_mut().zip(&set.fits).zip(&objects);
                        for ((weight, bits), id) in weights {
                            if *bits != 0 {
                                *weight = i128::from(board.mana_value(*id));
                            }
                        }
                    }
                    (Goal::Power(_), PickRule::Total { values, .. }) => {
                        for (id, power) in values {
                            if let Some(weight) = at(id).and_then(|i| set.weights.get_mut(i)) {
                                *weight = i128::from(*power);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // Counters matter only to objects that an item can remove them from.
        let kinds = counter_kinds.len();
        let mut counters = vec![0i64; objects.len().saturating_mul(kinds)];
        for step in &steps {
            if let StepKind::Pick {
                set,
                action: CostAction::RemoveCounters { kind, .. },
                counters: Some((k, _)),
                ..
            } = &step.kind
            {
                let fits = sets
                    .get(*set)
                    .map(|s| s.fits.as_slice())
                    .unwrap_or_default();
                for (i, (bits, id)) in fits.iter().zip(&objects).enumerate() {
                    if *bits != 0
                        && let Some(n) = counters.get_mut(i * kinds + k)
                    {
                        *n = board.counters_on(*id, kind);
                    }
                }
            }
        }
        let status_matters = (0..objects.len())
            .map(|i| {
                sets.iter().any(|set| {
                    set.fits
                        .get(i)
                        .is_some_and(|b| *b == UNTAPPED || *b == TAPPED)
                })
            })
            .collect();
        let mut own_symbols = own.start.clone();
        if !own.tracked && own.scope.is_some() && own.start.is_none() {
            own_symbols = Some(own.of_scope(source, leaves, own.scope));
        }
        let start = Paid {
            gone: vec![false; objects.len()],
            tapped,
            counters,
            own: own_symbols.unwrap_or_else(|| OwnSymbols::of(source, &[])),
            pool: board.mana_pool(player).clone(),
            taps: Vec::new(),
            random: Vec::new(),
        };
        let classes = classes(&steps, &sets, objects.len());
        Some(Model {
            by,
            steps,
            objects,
            source: source_at,
            symbols_payable: can_tap || can_untap,
            sets,
            kinds,
            status_matters,
            classes,
            start,
            purpose: board.purpose(player, id),
            loose,
            tapped_first: false,
            barred: Vec::new(),
            last: leaves.len().saturating_sub(1),
        })
    }

    /// Whether something is paid after a leaf of `step`, so that what this one moves can matter.
    fn has_more_after(&self, step: &Step) -> bool {
        step.leaves.iter().any(|(leaf, _)| *leaf < self.last)
    }

    /// Whether a leaf before the last can move one of `objects`. `later`: one after the first.
    fn can_move(&self, objects: &[ObjectId], later: bool) -> bool {
        let at: Vec<usize> = objects
            .iter()
            .filter_map(|id| self.objects.binary_search(id).ok())
            .collect();
        self.steps.iter().any(|step| {
            let set = match &step.kind {
                StepKind::Pick { set, action, .. } if moves(action) => *set,
                StepKind::Forage { foods, .. } => *foods,
                _ => return false,
            };
            self.has_more_after(step)
                && (!later || step.leaves.iter().any(|(leaf, _)| *leaf > 0))
                && self.sets.get(set).is_some_and(|set| {
                    at.iter()
                        .any(|&at| set.fits.get(at).is_some_and(|bits| *bits != 0))
                })
        })
    }

    /// Keeps the leaves before the last from moving `objects`.
    fn bar(&mut self, objects: &[ObjectId]) {
        self.barred = objects
            .iter()
            .filter_map(|id| self.objects.binary_search(id).ok())
            .collect();
    }

    fn is_tapped(&self, paid: &Paid, at: usize) -> bool {
        paid.tapped.get(at).copied().unwrap_or_default()
    }

    /// Whether the source can pay `symbol` now, being `tapped` or not (CR 118.3).
    fn symbol_payable(&self, paid: &Paid, symbol: &CostAction, tapped: bool) -> bool {
        self.symbols_payable
            && self
                .source
                .is_some_and(|s| !paid.gone.get(s).copied().unwrap_or(true))
            && (*symbol == CostAction::Untap) == tapped
    }

    /// Whether the source can pay `symbol` in its turn. While the search is loose, making mana may
    /// have tapped it for {Q}, if it can.
    fn symbol_ready(&self, paid: &Paid, symbol: &CostAction, tapped: bool) -> bool {
        self.symbol_payable(
            paid,
            symbol,
            tapped || self.tapped_first && *symbol == CostAction::Untap,
        )
    }

    fn fits(&self, set: &Set, at: usize, tapped: bool) -> bool {
        let bits = set.fits.get(at).copied().unwrap_or_default();
        if self.loose {
            // Paying mana can tap it first. A set that only taps has no bit for tapped objects.
            return bits != 0 && !(bits == UNTAPPED && tapped);
        }
        bits & if tapped { TAPPED } else { UNTAPPED } != 0
    }

    /// The objects of `set` that `action` can be performed on now, as `candidates` orders them.
    fn order(
        &self,
        step: usize,
        set: usize,
        action: &CostAction,
        counters: Option<(usize, i64)>,
        paid: &Paid,
    ) -> Order<usize> {
        let empty = Set {
            fits: vec![],
            weights: vec![],
        };
        let set = self.sets.get(set).unwrap_or(&empty);
        let has_counters = |at: usize| {
            counters.is_none_or(|(k, n)| {
                n >= 0
                    || paid
                        .counters
                        .get(at * self.kinds + k)
                        .is_some_and(|have| have.saturating_add(n) >= 0)
            })
        };
        let mut objects: Vec<usize> = (0..self.objects.len())
            .filter(|&at| {
                paid.gone.get(at) == Some(&false)
                    && self.fits(set, at, self.is_tapped(paid, at))
                    && has_counters(at)
            })
            .collect();
        if let Some(source) = self.source {
            let tapped = self.is_tapped(paid, source);
            let place = paid
                .own
                .place(action, |symbol| self.symbol_payable(paid, symbol, tapped));
            let listed = objects.contains(&source);
            if place != Place::ById {
                objects.retain(|&at| at != source);
            }
            let last = match place {
                Place::ById | Place::LeftOut => false,
                Place::Last => listed,
                Place::OnceSymbolsArePaid => {
                    let mut now = tapped;
                    let mut payable = true;
                    for symbol in paid.own.unpaid() {
                        payable &= self.symbol_ready(paid, symbol, now);
                        now = *symbol == CostAction::Tap;
                    }
                    payable && self.fits(set, source, now)
                }
            };
            if last {
                objects.push(source);
            }
        }
        if !self.barred.is_empty()
            && moves(action)
            && self.steps.get(step).is_some_and(|s| self.has_more_after(s))
        {
            objects.retain(|at| !self.barred.contains(at));
        }
        // Objects are alike if the later items can't tell them apart and they add the same.
        let later = self.classes.get(step.saturating_add(1));
        let mut seen: BTreeMap<_, u32> = BTreeMap::new();
        let mut classes = Vec::new();
        let mut weights = Vec::new();
        for &at in &objects {
            let weight = set.weights.get(at).copied().unwrap_or_default();
            let class = later.and_then(|c| c.get(at)).copied().unwrap_or_default();
            let own = (Some(at) == self.source).then_some(());
            let n = u32::try_from(seen.len()).unwrap_or(u32::MAX);
            let key = (own, class, self.state_of(paid, at), weight);
            classes.push(*seen.entry(key).or_insert(n));
            weights.push(weight);
        }
        Order {
            objects,
            classes: Rc::new(classes),
            weights: Rc::new(weights),
        }
    }

    /// What of the state of an object an item can tell: its status and its counters.
    fn state_of(&self, paid: &Paid, at: usize) -> (bool, Vec<i64>) {
        let from = at * self.kinds;
        (
            self.status_matters.get(at) == Some(&true) && self.is_tapped(paid, at),
            paid.counters
                .get(from..from + self.kinds)
                .unwrap_or_default()
                .to_vec(),
        )
    }

    /// The picks for `step`, `forced` in each of them.
    fn options(&self, step: usize, paid: &Paid, forced: Option<usize>) -> Options<usize> {
        let Some(this) = self.steps.get(step) else {
            return Options::none();
        };
        match &this.kind {
            StepKind::Symbol(symbol) => {
                let tapped = self.source.is_some_and(|s| self.is_tapped(paid, s));
                if paid.own.was_paid_early(symbol) || self.symbol_ready(paid, symbol, tapped) {
                    Options::one()
                } else {
                    Options::none()
                }
            }
            StepKind::Exert => {
                let there = |s: usize| paid.gone.get(s) == Some(&false);
                match self.source.is_some_and(there) {
                    true => Options::one(),
                    false => Options::none(),
                }
            }
            StepKind::Pick {
                set,
                action,
                goal,
                counters,
            } => {
                let order = self.order(step, *set, action, *counters, paid);
                Options::of(order, std::iter::once(*goal), forced)
            }
            StepKind::Forage { graveyard, foods } => {
                let zone = Zone::Graveyard;
                let cards = self.order(step, *graveyard, &CostAction::Exile { zone }, None, paid);
                let foods = self.order(step, *foods, &CostAction::Sacrifice, None, paid);
                let mut options = Options::of(foods, std::iter::once(Goal::Count(1)), forced);
                options.then(cards, std::iter::once(Goal::Count(3)), forced);
                options
            }
            StepKind::Waterbend { set, mana } => {
                let order = self.order(step, *set, &CostAction::Tap, None, paid);
                let taps = waterbend_taps(&paid.pool, mana, &self.purpose, order.objects.len());
                Options::of(order, taps.map(Goal::Count), forced)
            }
            StepKind::Random { set, count } => {
                let any = CostAction::Discard { random: true };
                let left = self.order(step, *set, &any, None, paid).objects.len();
                let taken: u64 = paid
                    .random
                    .iter()
                    .filter(|(s, _)| s == set)
                    .map(|(_, n)| *n)
                    .fold(0, u64::saturating_add);
                if u64::try_from(left).unwrap_or(u64::MAX) >= taken.saturating_add(*count) {
                    Options::one()
                } else {
                    Options::none()
                }
            }
        }
    }

    /// `paid` after `picked` is used for `step`.
    fn after(&self, step: usize, paid: &Paid, picked: &[usize]) -> Paid {
        let mut paid = paid.clone();
        let Some(this) = self.steps.get(step) else {
            return paid;
        };
        let take = |paid: &mut Paid, action: &CostAction| {
            for &at in picked {
                if moves(action) && Some(at) == self.source {
                    let ids = [self.by.source];
                    for (symbol, _) in paid.own.pay_early(action, &ids) {
                        if let Some(t) = paid.tapped.get_mut(at) {
                            *t = symbol == CostAction::Tap;
                        }
                    }
                }
                match action {
                    CostAction::Tap => {
                        if let Some(t) = paid.tapped.get_mut(at) {
                            *t = true;
                        }
                    }
                    CostAction::Discard { .. } => {
                        if let Some(gone) = paid.gone.get_mut(at) {
                            *gone = true;
                        }
                    }
                    action if moves(action) => {
                        if let Some(gone) = paid.gone.get_mut(at) {
                            *gone = true;
                        }
                    }
                    _ => {}
                }
            }
        };
        match &this.kind {
            StepKind::Symbol(symbol) => {
                if !paid.own.skip(symbol) {
                    paid.own.paid(symbol);
                    if let Some(t) = self.source.and_then(|s| paid.tapped.get_mut(s)) {
                        *t = *symbol == CostAction::Tap;
                    }
                }
            }
            StepKind::Pick {
                action, counters, ..
            } => {
                take(&mut paid, action);
                if let Some((k, n)) = counters {
                    for &at in picked {
                        if let Some(have) = paid.counters.get_mut(at * self.kinds + k) {
                            *have = have.saturating_add(*n);
                        }
                    }
                }
            }
            StepKind::Forage { .. } => take(&mut paid, &foraged(picked.len())),
            StepKind::Waterbend { mana, .. } => {
                let taps = u64::try_from(picked.len()).unwrap_or(u64::MAX);
                let mut rest = *mana;
                rest.generic = rest.generic.saturating_sub(taps);
                if let Some(plan) = plan_payment(&paid.pool, &rest, &self.purpose) {
                    spend(&mut paid.pool, &plan);
                }
                paid.taps.push(taps);
                take(&mut paid, &CostAction::Tap);
            }
            StepKind::Random { set, count } => paid.random.push((*set, *count)),
            StepKind::Exert => {}
        }
        paid
    }

    /// The own symbols that count at `step`.
    fn arrive(&self, step: usize, paid: &mut Paid) {
        if let Some(own) = self.steps.get(step).and_then(|s| s.enter.as_ref()) {
            paid.own = own.clone();
        }
    }

    /// Everything the steps from `step` on can tell about `paid`: how many objects there are of
    /// each class, and what isn't about objects.
    fn key(&self, step: usize, paid: &Paid) -> Key {
        let mut groups: BTreeMap<(u32, bool, Vec<i64>), u32> = BTreeMap::new();
        if let Some(classes) = self.classes.get(step) {
            for (at, &class) in classes.iter().enumerate() {
                if class != 0 && paid.gone.get(at) == Some(&false) {
                    let (tapped, counters) = self.state_of(paid, at);
                    let n = groups.entry((class, tapped, counters)).or_default();
                    *n = n.saturating_add(1);
                }
            }
        }
        let mut other = paid.own.progress();
        if let Some(source) = self.source {
            other.push(u64::from(paid.gone.get(source) == Some(&true)));
            other.push(u64::from(self.is_tapped(paid, source)));
            // Its {T} or {Q} changes only its own status, so it is never like the others.
            let (_, counters) = self.state_of(paid, source);
            other.extend(counters.iter().map(|n| n.cast_unsigned()));
        }
        other.extend(&paid.taps);
        for (set, n) in &paid.random {
            other.push(u64::try_from(*set).unwrap_or(u64::MAX));
            other.push(*n);
        }
        let groups = groups
            .into_iter()
            .map(|((class, tapped, counters), n)| (class, tapped, counters, n))
            .collect();
        (step, groups, other)
    }

    /// The picks of the steps as picks of `n` leaves.
    fn by_leaf(&self, picked: &[Vec<usize>], n: usize) -> Vec<Vec<ObjectId>> {
        let mut out = vec![Vec::new(); n];
        for (step, picks) in self.steps.iter().zip(picked) {
            let mut ids = picks.iter().filter_map(|&at| self.objects.get(at)).copied();
            let last = step.leaves.len().saturating_sub(1);
            for (i, &(leaf, own)) in step.leaves.iter().enumerate() {
                if let Some(slot) = out.get_mut(leaf) {
                    if i == last {
                        slot.extend(ids.by_ref());
                    } else {
                        let own = usize::try_from(own).unwrap_or(usize::MAX);
                        slot.extend(ids.by_ref().take(own));
                    }
                }
            }
        }
        out
    }
}

/// Whether the step with `leaves` is that of the item whose picks the caller asks about. It stays
/// a step of its own.
fn steps_first(picks: Option<&[ObjectId]>, leaves: &[(usize, u64)]) -> bool {
    picks.is_some() && leaves.first().is_some_and(|(leaf, _)| *leaf == 0)
}

impl Step {
    /// Makes this step also pick what `other` picks, if one pick of the sum is the same: the
    /// objects leave or become tapped, so no object serves both.
    fn join(&mut self, other: &StepKind) -> bool {
        if let (
            StepKind::Pick {
                set: a,
                action: x,
                goal: Goal::Count(n),
                ..
            },
            StepKind::Pick {
                set: b,
                action: y,
                goal: Goal::Count(m),
                ..
            },
        ) = (&mut self.kind, other)
            && a == b
            && x == y
            && (moves(x)
                || matches!(
                    x,
                    CostAction::Tap | CostAction::Untap | CostAction::Discard { .. }
                ))
        {
            *n = n.saturating_add(*m);
            return true;
        }
        false
    }
}

/// Whether `leaf`, which picks nothing, can be paid on `board` as it is.
fn can_pay_alone<S: CostHost + PayState>(board: &S, by: Payer, leaf: &Leaf) -> bool {
    let mut board = board.clone();
    board.act_at_once();
    board.set_items_ahead(Some(ItemsAhead::nothing()));
    let mut own = OwnSymbols::of(by.source, &[]);
    pay_node(&mut board, by.player, by.source, &leaf.node, &mut own).is_ok()
}

/// What a list of objects is read for.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Ask<'a> {
    given: bool,
    action: Option<&'a CostAction>,
    selector: Option<&'a ObjectSelectorAST>,
    rule: Option<&'a PickRule>,
}

/// The objects of one [`Ask`].
struct Listed<'a> {
    ask: Ask<'a>,
    now: Vec<ObjectId>,
    /// Those on a board where the status of everything has changed, if that was looked at.
    changed: Option<Vec<ObjectId>>,
}

impl<'a> Listed<'a> {
    /// The index of the list for `ask` among `lists`. Read from the boards the first time.
    fn add<S>(
        lists: &mut Vec<Listed<'a>>,
        (board, changed): (&S, Option<&S>),
        ask: Ask<'a>,
        read: &dyn Fn(&S) -> Vec<ObjectId>,
    ) -> usize {
        if let Some(at) = lists.iter().position(|list| list.ask == ask) {
            return at;
        }
        lists.push(Listed {
            ask,
            now: sorted(read(board)),
            changed: changed.map(|board| sorted(read(board))),
        });
        lists.len().saturating_sub(1)
    }
}

impl<'a> Ask<'a> {
    fn whole(action: &'a CostAction) -> Ask<'a> {
        Ask {
            given: false,
            action: Some(action),
            selector: None,
            rule: None,
        }
    }
}

/// [`Model::classes`]. Computed from the last step back, each class split by what the step sees.
fn classes(steps: &[Step], sets: &[Set], objects: usize) -> Vec<Rc<Vec<u32>>> {
    let mut now: Rc<Vec<u32>> = Rc::new(vec![0; objects]);
    let mut out = vec![now.clone()];
    let mut seen: BTreeSet<usize> = BTreeSet::new();
    for step in steps.iter().rev() {
        let used: Vec<usize> = match &step.kind {
            StepKind::Symbol(_) | StepKind::Exert => vec![],
            StepKind::Pick { set, .. }
            | StepKind::Waterbend { set, .. }
            | StepKind::Random { set, .. } => vec![*set],
            StepKind::Forage { graveyard, foods } => vec![*graveyard, *foods],
        };
        for set in used {
            let Some(set) = seen.insert(set).then(|| sets.get(set)).flatten() else {
                continue;
            };
            // 0 stays 0 for what this set leaves out too.
            let mut numbers: BTreeMap<(u32, u8, i128), u32> = BTreeMap::new();
            numbers.insert((0, 0, 0), 0);
            let next = now
                .iter()
                .enumerate()
                .map(|(at, &class)| {
                    let bits = set.fits.get(at).copied().unwrap_or_default();
                    let weight = set.weights.get(at).copied().unwrap_or_default();
                    let weight = if bits == 0 { 0 } else { weight };
                    let n = u32::try_from(numbers.len()).unwrap_or(u32::MAX);
                    *numbers.entry((class, bits, weight)).or_insert(n)
                })
                .collect();
            now = Rc::new(next);
        }
        out.push(now.clone());
    }
    out.reverse();
    out
}

/// CR 701.67a-b: how many objects can be tapped for `mana`, the fewest first: only for generic
/// mana, and the pool has to pay the rest.
fn waterbend_taps(
    pool: &ManaPool,
    mana: &ManaComponent,
    purpose: &SpendPurpose,
    tappers: usize,
) -> std::ops::Range<u64> {
    let most = mana.generic.min(u64::try_from(tappers).unwrap_or(u64::MAX));
    for taps in 0..=most {
        let mut rest = *mana;
        rest.generic = rest.generic.saturating_sub(taps);
        if plan_payment(pool, &rest, purpose).is_some() {
            return taps..most.saturating_add(1);
        }
    }
    0..0
}

/// The own symbols at the start of a search.
struct Symbols {
    /// What counts for the first leaf. `None`: nothing was paid yet, and its scope decides.
    start: Option<OwnSymbols>,
    tracked: bool,
    /// The scope the payment is in.
    scope: Option<usize>,
}

impl Symbols {
    /// The host tells which symbols count for a payment that is not under way.
    fn before<S: CostHost>(state: &S, source: ObjectId, tracked: bool, leaves: &[Leaf]) -> Symbols {
        Symbols {
            start: state
                .own_symbols()
                .filter(|own| tracked && own.is_of(source))
                .cloned(),
            tracked,
            scope: leaves.first().and_then(|leaf| leaf.scope),
        }
    }

    /// Those of the item `scope`, or none.
    fn of_scope(&self, source: ObjectId, leaves: &[Leaf], scope: Option<usize>) -> OwnSymbols {
        let costs: Vec<CostAST> = leaves
            .iter()
            .filter(|leaf| scope.is_some() && leaf.scope == scope)
            .map(|leaf| leaf.node.clone())
            .collect();
        OwnSymbols::of(source, &costs)
    }

    /// Whether any symbol can matter.
    fn any(&self, leaves: &[Leaf]) -> bool {
        self.start.as_ref().is_some_and(OwnSymbols::is_due)
            || leaves
                .iter()
                .any(|leaf| matches!(leaf.node, CostAST::TapSource | CostAST::UntapSource))
    }
}

/// The positions picked in each step.
type Picks = Vec<Vec<usize>>;

/// Whether an assignment that pays everything on the model counts.
type Accept<'a> = dyn FnMut(&[Vec<usize>], &mut Budget) -> Result<bool, LimitReached> + 'a;

/// What [`search`] found on a model.
struct Searched {
    /// The first assignment that `accept` takes.
    picked: Option<Picks>,
    /// `accept` refused one before.
    refused: bool,
    /// The first picks of every step were right.
    straight: bool,
}

/// Searches `model` depth first for the first assignment that `accept` takes.
fn search(
    model: &Model,
    forced: Option<usize>,
    budget: &mut Budget,
    accept: &mut Accept<'_>,
) -> Result<Searched, LimitReached> {
    let mut result = Searched {
        picked: None,
        refused: false,
        straight: true,
    };
    let mut failed: BTreeSet<Key> = BTreeSet::new();
    let mut picked = Picks::new();
    let mut paid = model.start.clone();
    model.arrive(0, &mut paid);
    if model.steps.is_empty() {
        result.refused = !accept(&picked, budget)?;
        result.picked = (!result.refused).then_some(picked);
        return Ok(result);
    }
    let options = model.options(0, &paid, forced);
    let key = model.key(0, &paid);
    let mut frames = vec![(paid, options, key)];
    while let Some((paid, options, _)) = frames.last_mut() {
        let Some(picks) = options.next(budget)? else {
            if let Some((_, _, key)) = frames.pop() {
                failed.insert(key);
            }
            picked.pop();
            result.straight = false;
            continue;
        };
        let step = picked.len();
        let mut next = model.after(step, paid, &picks);
        picked.push(picks);
        let step = step.saturating_add(1);
        if step == model.steps.len() {
            if accept(&picked, budget)? {
                result.picked = Some(picked);
                return Ok(result);
            }
            result.refused = true;
            picked.pop();
            continue;
        }
        model.arrive(step, &mut next);
        let key = model.key(step, &next);
        if failed.contains(&key) {
            picked.pop();
            continue;
        }
        let options = model.options(step, &next, None);
        frames.push((next, options, key));
    }
    Ok(result)
}

// ---------------------------------------------------------------------------------------------
// Scratch boards
// ---------------------------------------------------------------------------------------------

/// Whether the payment of an item can be looked at on a scratch board.
enum Turn {
    Paid,
    CantBePaid,
    /// A random discard: nothing is known from here on, and the board must not tell.
    Random,
}

/// The objects that can be picked for `item` on a real board, in the order they are tried, each
/// with what it adds to a total. For FORAGE the Foods. The source is looked at only if the others
/// aren't `enough`.
fn board_order<S: CostHost + PayState>(
    board: &S,
    by: Payer,
    item: &Item<'_>,
    own: &OwnSymbols,
    enough: impl FnOnce(&[ObjectId]) -> bool,
) -> Order<ObjectId> {
    let Payer { player, source, .. } = by;
    let mut objects = match item {
        Item::Pick {
            action,
            rule: PickRule::Only(only),
            ..
        } => own.placed(board, player, action, sorted(only.clone())),
        Item::Pick {
            selector: None,
            action,
            ..
        } => sorted(board.eligible(player, source, action, None)),
        Item::Pick {
            action, selector, ..
        } => candidates(board, player, source, action, *selector, own, enough),
        Item::Forage => candidates(
            board,
            player,
            source,
            &CostAction::Sacrifice,
            None,
            own,
            enough,
        ),
        Item::Waterbend(_, creatures) => {
            let tappers = sorted(board.waterbend_tappers(player, *creatures));
            own.placed(board, player, &CostAction::Tap, tappers)
        }
        _ => vec![],
    };
    let mut weights = vec![0; objects.len()];
    if let Item::Pick { goal, rule, .. } = item {
        if let PickRule::Total { values, .. } = rule {
            let power = |id: &ObjectId| values.iter().find(|(v, _)| v == id).map(|(_, n)| *n);
            objects.retain(|id| power(id).is_some());
            weights = objects.iter().filter_map(power).map(i128::from).collect();
        } else if matches!(goal, Goal::Total(_)) {
            let value = |id: &ObjectId| i128::from(board.mana_value(*id));
            weights = objects.iter().map(value).collect();
        }
    }
    Order::all_different(objects, weights)
}

/// CR 701.61a: the cards that FORAGE can exile.
fn forage_cards<S: CostHost>(board: &S, by: Payer) -> Vec<ObjectId> {
    sorted(board.eligible(by.player, by.source, &foraged(3), None))
}

/// The picks for one item on a real board.
fn board_options<S: CostHost + PayState>(
    board: &S,
    by: Payer,
    item: &Item<'_>,
    own: &OwnSymbols,
    forced: Option<ObjectId>,
) -> Options<ObjectId> {
    let order = || board_order(board, by, item, own, |_| false);
    match item {
        Item::Pick { goal, .. } => Options::of(order(), std::iter::once(*goal), forced),
        Item::Forage => {
            let mut options = Options::of(order(), std::iter::once(Goal::Count(1)), forced);
            let cards = forage_cards(board, by);
            let weights = vec![0; cards.len()];
            let cards = Order::all_different(cards, weights);
            options.then(cards, std::iter::once(Goal::Count(3)), forced);
            options
        }
        Item::Waterbend(mana, _) => {
            let order = order();
            let purpose = board.purpose(by.player, by.id);
            let pool = board.mana_pool(by.player);
            let taps = waterbend_taps(pool, mana, &purpose, order.objects.len());
            Options::of(order, taps.map(Goal::Count), forced)
        }
        Item::Unpayable => Options::none(),
        _ => Options::one(),
    }
}

/// Pays `leaf` on `board` with `picked`, which [`board_options`] offers.
fn pay_leaf<S: CostHost + PayState>(
    board: &mut S,
    by: Payer,
    node: &CostAST,
    item: &Item<'_>,
    own: &mut OwnSymbols,
    picked: &[ObjectId],
) -> Result<super::ManaActivation, PayError> {
    let Payer { player, id, source } = by;
    match item {
        Item::Symbol(symbol) => source_action(board, player, source, symbol, own),
        Item::Pick {
            action, selector, ..
        } => {
            let mut paid = act_on_picked(board, player, source, action, *selector, picked, own)?;
            paid.library_touching |= matches!(
                action,
                CostAction::Exile {
                    zone: Zone::Library
                } | CostAction::PutInLibrary { .. }
            );
            Ok(paid)
        }
        Item::Forage => {
            let action = foraged(picked.len());
            act_on_picked(board, player, source, &action, None, picked, own)
        }
        Item::Waterbend(mana, _) => {
            let mut rest = *mana;
            let taps = u64::try_from(picked.len()).unwrap_or(u64::MAX);
            rest.generic = rest.generic.saturating_sub(taps);
            let purpose = board.purpose(player, id);
            let plan = plan_payment(board.mana_pool(player), &rest, &purpose)
                .ok_or(PayError::Unpayable)?;
            spend(board.mana_pool_mut(player), &plan);
            if picked.is_empty() {
                return Ok(super::ManaActivation::default());
            }
            apply(board, player, source, &CostAction::Tap, picked)
        }
        Item::Nothing => Ok(super::ManaActivation::default()),
        Item::Unpayable => Err(PayError::Unpayable),
        Item::Random { .. }
        | Item::Resource(..)
        | Item::Exert
        | Item::Mill
        | Item::Counters
        | Item::LifeGain => pay_node(board, player, source, node, own),
    }
}

/// What is needed to pay the leaves from `at` on, on a scratch board.
struct OnBoards<'a> {
    by: Payer,
    leaves: &'a [Leaf],
    own: &'a Symbols,
}

impl OnBoards<'_> {
    fn start<S: CostHost + PayState>(&self, state: &S) -> (S, OwnSymbols) {
        let mut board = state.clone();
        board.act_at_once();
        board.set_items_ahead(Some(ItemsAhead::nothing()));
        let own = self.own.start.clone().unwrap_or_else(|| {
            self.own
                .of_scope(self.by.source, self.leaves, self.own.scope)
        });
        (board, own)
    }

    fn item<S: CostHost>(&self, board: &S, at: usize) -> Item<'_> {
        evaluate(board, self.by, self.leaves, at)
    }

    /// Takes over the symbols of another COMPOSITE where one begins or ends.
    fn arrive(&self, at: usize, own: &mut OwnSymbols) {
        let scope = |at: usize| self.leaves.get(at).map(|leaf| leaf.scope);
        let before = match at.checked_sub(1) {
            Some(before) => scope(before),
            None => Some(self.own.scope),
        };
        if !self.own.tracked
            && let Some(now) = scope(at)
            && Some(now) != before
        {
            *own = self.own.of_scope(self.by.source, self.leaves, now);
        }
    }

    fn pay<S: CostHost + PayState>(
        &self,
        board: &mut S,
        own: &mut OwnSymbols,
        at: usize,
        item: &Item<'_>,
        picked: &[ObjectId],
    ) -> Turn {
        let Some(leaf) = self.leaves.get(at) else {
            return Turn::CantBePaid;
        };
        if matches!(item, Item::Random { .. }) {
            return Turn::Random;
        }
        match pay_leaf(board, self.by, &leaf.node, item, own, picked) {
            // CR 701.17a. The board must not tell which cards these were (REQ-CORE-004).
            Ok(_) if matches!(item, Item::Mill) && self.reads_graveyard_after(at) => Turn::Random,
            Ok(_) => Turn::Paid,
            Err(_) => Turn::CantBePaid,
        }
    }

    /// Whether a leaf after that at `at` picks from a graveyard.
    fn reads_graveyard_after(&self, at: usize) -> bool {
        let later = self.leaves.iter().skip(at.saturating_add(1));
        later
            .map(|leaf| zones_of(&leaf.node).0)
            .any(|from| from.contains(&Zone::Graveyard))
    }

    /// Whether the division of removed counters, of which only the first is looked at, can decide
    /// whether a later leaf can be paid. Then no search shows that there is no assignment.
    fn undecided(&self) -> bool {
        let divides = |leaf: &Leaf| matches!(leaf.node, CostAST::RemoveSelectedCounters { .. });
        let by_counters = |p: &PredicateAST| {
            matches!(
                p,
                PredicateAST::HasCounter { .. }
                    | PredicateAST::Power { .. }
                    | PredicateAST::Toughness { .. }
            )
        };
        let mut later = self.leaves.iter().skip_while(|leaf| !divides(leaf)).skip(1);
        later.any(|leaf| {
            divides(leaf)
                || matches!(leaf.node, CostAST::RemoveCounters { .. })
                || leaf.selector().is_some_and(|s| mentions(s, &by_counters))
        })
    }

    /// Whether `picks` really pay everything: the state can refuse to perform an action on an object
    /// that it lists, for instance because a replacement effect fails (CR 118.11). Which objects are
    /// listed isn't looked at again, because the model knows that wherever this is asked.
    fn confirm<S: CostHost + PayState>(
        &self,
        state: &S,
        picks: &[Vec<ObjectId>],
        budget: &mut Budget,
    ) -> Result<bool, LimitReached> {
        budget.board()?;
        let (mut board, mut own) = self.start(state);
        for at in 0..self.leaves.len() {
            self.arrive(at, &mut own);
            let item = self.item(&board, at);
            let picked = picks.get(at).map(Vec::as_slice).unwrap_or_default();
            budget.state()?;
            match self.pay(&mut board, &mut own, at, &item, picked) {
                Turn::Paid => {}
                Turn::CantBePaid => return Ok(false),
                Turn::Random => return Ok(true),
            }
        }
        Ok(true)
    }

    /// Whether the host has a rule for the picks of one of `leaves` (CR 601.2b). An announced
    /// sacrifice belongs to one item of the whole cost, counted from its first, so that only the
    /// list of all items not paid by the host tells which.
    fn ruled<S: CostHost>(&self, state: &S, leaves: &[Leaf]) -> bool {
        let Payer { player, id, source } = self.by;
        leaves
            .iter()
            .any(|leaf| state.pick_rule(player, id, source, &leaf.node, &|| 0) != PickRule::Any)
    }

    /// The first assignment that pays everything, found by paying each item in every way. With
    /// `trusting`, a model decides the rest as soon as it knows everything about it: when no item
    /// before the last can move a mover any more.
    fn search<S: CostHost + PayState>(
        &self,
        state: &S,
        forced: Option<ObjectId>,
        trusting: bool,
        budget: &mut Budget,
    ) -> Result<Option<Vec<Vec<ObjectId>>>, LimitReached> {
        let (board, mut own) = self.start(state);
        let mut picked: Vec<Vec<ObjectId>> = Vec::new();
        self.arrive(0, &mut own);
        let options = board_options(&board, self.by, &self.item(&board, 0), &own, forced);
        let mut frames = vec![(board, own, options)];
        while let Some((board, own, options)) = frames.last_mut() {
            let at = picked.len();
            let Some(picks) = options.next(budget)? else {
                frames.pop();
                picked.pop();
                continue;
            };
            budget.board()?;
            let (mut next, mut next_own) = (board.clone(), own.clone());
            let item = self.item(board, at);
            let turn = self.pay(&mut next, &mut next_own, at, &item, &picks);
            if matches!(turn, Turn::CantBePaid) {
                continue;
            }
            picked.push(picks);
            if matches!(turn, Turn::Random) || picked.len() >= self.leaves.len() {
                picked.resize(self.leaves.len(), Vec::new());
                return Ok(Some(picked));
            }
            let at = at.saturating_add(1);
            self.arrive(at, &mut next_own);
            let leaves = self.leaves.get(at..).unwrap_or_default();
            let symbols = self.rest(&next_own, at);
            // Whether a source that has moved pays its own symbols is left to the boards, and so
            // are announced picks.
            if trusting && !symbols.any(leaves) && !self.ruled(&next, leaves) {
                let movers = movers(&next, self.by.player, leaves);
                let rest = Solver::new(&next, self.by, leaves, &symbols, None, movers);
                if rest.steady {
                    match budget.aside(|budget| rest.solve(None, false, budget)) {
                        Assignment::Found(rest) => {
                            picked.extend(rest);
                            return Ok(Some(picked));
                        }
                        Assignment::Impossible => {
                            picked.pop();
                            continue;
                        }
                        Assignment::LimitReached => {}
                    }
                }
            }
            let item = self.item(&next, at);
            let options = board_options(&next, self.by, &item, &next_own, None);
            frames.push((next, next_own, options));
        }
        Ok(None)
    }
}

/// What is known where the leaves from one on have to be paid on a scratch board.
enum Ahead {
    Payable,
    Unpayable,
    /// Only with a mover: these are the picks to try for the first of the leaves. `later`: a mover
    /// can also be moved for a later one.
    Try {
        options: Options<ObjectId>,
        later: bool,
    },
}

/// A scratch board, the symbols that count on it, how many leaves are paid, and the picks to try.
struct Branch<S> {
    board: S,
    own: OwnSymbols,
    at: usize,
    options: Options<ObjectId>,
    later: bool,
}

impl OnBoards<'_> {
    /// Whether some assignment pays everything if only the leaving of `movers` changes more than
    /// the model knows. The model answers for all assignments that keep them up to the last leaf,
    /// so that only the others need scratch boards. `model` is that of `state`.
    fn exists<S: CostHost + PayState>(
        &self,
        state: &S,
        model: Option<Model>,
        movers: &[ObjectId],
        budget: &mut Budget,
    ) -> Result<bool, LimitReached> {
        let (board, mut own) = self.start(state);
        self.arrive(0, &mut own);
        let mut open = vec![];
        match self.ahead(&board, model, &own, 0, movers, budget)? {
            Ahead::Payable => return Ok(true),
            Ahead::Unpayable => return Ok(false),
            Ahead::Try { options, later } => open.push(Branch {
                board,
                own,
                at: 0,
                options,
                later,
            }),
        }
        while let Some(branch) = open.last_mut() {
            let Some(picks) = branch.options.next(budget)? else {
                open.pop();
                continue;
            };
            if !branch.later && !picks.iter().any(|id| movers.contains(id)) {
                continue;
            }
            budget.board()?;
            let (mut board, mut own) = (branch.board.clone(), branch.own.clone());
            let item = self.item(&branch.board, branch.at);
            match self.pay(&mut board, &mut own, branch.at, &item, &picks) {
                Turn::CantBePaid => continue,
                Turn::Random => return Ok(true),
                Turn::Paid => {}
            }
            let at = branch.at.saturating_add(1);
            if at >= self.leaves.len() {
                return Ok(true);
            }
            self.arrive(at, &mut own);
            let leaves = self.leaves.get(at..).unwrap_or_default();
            let model = Model::new(&board, self.by, leaves, &self.rest(&own, at), None, false);
            match self.ahead(&board, model, &own, at, movers, budget)? {
                Ahead::Payable => return Ok(true),
                Ahead::Unpayable => {}
                Ahead::Try { options, later } => open.push(Branch {
                    board,
                    own,
                    at,
                    options,
                    later,
                }),
            }
        }
        Ok(false)
    }

    /// The symbols for the leaves from `at` on, of which `own` count for the first.
    fn rest(&self, own: &OwnSymbols, at: usize) -> Symbols {
        Symbols {
            start: Some(own.clone()),
            tracked: self.own.tracked,
            scope: self.leaves.get(at).and_then(|leaf| leaf.scope),
        }
    }

    /// Looks at the leaves from `at` on, whose turn it is on `board`, with their `model`.
    fn ahead<S: CostHost + PayState>(
        &self,
        board: &S,
        model: Option<Model>,
        own: &OwnSymbols,
        at: usize,
        movers: &[ObjectId],
        budget: &mut Budget,
    ) -> Result<Ahead, LimitReached> {
        let leaves = self.leaves.get(at..).unwrap_or_default();
        let symbols = self.rest(own, at);
        let Some(mut model) = model else {
            return Ok(Ahead::Unpayable);
        };
        let rest = OnBoards {
            by: self.by,
            leaves,
            own: &symbols,
        };
        model.bar(movers);
        let found = search(&model, None, budget, &mut |picked, budget| {
            rest.confirm(board, &model.by_leaf(picked, leaves.len()), budget)
        })?;
        if found.picked.is_some() {
            return Ok(Ahead::Payable);
        }
        if !found.refused && !model.can_move(movers, false) {
            return Ok(Ahead::Unpayable);
        }
        Ok(Ahead::Try {
            options: board_options(board, self.by, &rest.item(board, 0), own, None),
            later: found.refused || model.can_move(movers, true),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// The questions the rest of the engine asks
// ---------------------------------------------------------------------------------------------

/// One cost on one board, for one or several searches.
struct Solver<'a, S> {
    state: &'a S,
    on_boards: OnBoards<'a>,
    movers: Option<Vec<ObjectId>>,
    /// Whether the model knows everything that matters: only the last item can move a mover. If not,
    /// only scratch boards tell which assignment is the first, or that there is none.
    steady: bool,
    model: Option<Model>,
}

impl<'a, S: CostHost + PayState> Solver<'a, S> {
    fn new(
        state: &'a S,
        by: Payer,
        leaves: &'a [Leaf],
        own: &'a Symbols,
        picks: Option<&[ObjectId]>,
        movers: Option<Vec<ObjectId>>,
    ) -> Self {
        let model = movers
            .is_some()
            .then(|| Model::new(state, by, leaves, own, picks, false))
            .flatten();
        let moved = |movers: &Vec<ObjectId>| {
            model
                .as_ref()
                .is_some_and(|model| model.can_move(movers, false))
        };
        Solver {
            state,
            on_boards: OnBoards { by, leaves, own },
            steady: movers.as_ref().is_some_and(|movers| !moved(movers)),
            movers,
            model,
        }
    }

    /// The first assignment, with `forced` among the picks of the first item.
    /// With `confirm`, it was paid on a scratch board.
    fn solve(&self, forced: Option<ObjectId>, confirm: bool, budget: &mut Budget) -> Assignment {
        let (state, on_boards) = (self.state, &self.on_boards);
        if self.steady {
            let Some(model) = &self.model else {
                return Assignment::Impossible;
            };
            let forced_at = forced.and_then(|id| model.objects.binary_search(&id).ok());
            if forced.is_some() && forced_at.is_none() {
                return Assignment::Impossible;
            }
            let n = on_boards.leaves.len();
            let found = search(model, forced_at, budget, &mut |picked, budget| {
                Ok(!confirm || on_boards.confirm(state, &model.by_leaf(picked, n), budget)?)
            });
            match found {
                Err(LimitReached) => return Assignment::LimitReached,
                Ok(found) => match found.picked {
                    Some(picked) => return Assignment::Found(model.by_leaf(&picked, n)),
                    None if !found.refused => return Assignment::Impossible,
                    // A scratch board refused what the model found: it decides.
                    None => {}
                },
            }
        }
        // CR 118.11: a model doesn't know what an effect keeps.
        let trusting = !confirm && !state.payments_are_replaced();
        match on_boards.search(state, forced, trusting, budget) {
            Err(LimitReached) => Assignment::LimitReached,
            Ok(Some(picked)) => Assignment::Found(picked),
            Ok(None) if on_boards.undecided() => Assignment::LimitReached,
            Ok(None) => Assignment::Impossible,
        }
    }

    /// Whether there is any assignment, the first or not. If the search gives up, the budget says.
    fn can_pay(self, budget: &mut Budget) -> bool {
        let ruled = || self.on_boards.ruled(self.state, self.on_boards.leaves);
        match &self.movers {
            Some(movers) if !self.steady && !ruled() => self
                .on_boards
                .exists(self.state, self.model, movers, budget)
                .unwrap_or(budget.if_unknown),
            _ => match self.solve(None, true, budget) {
                Assignment::Found(_) => true,
                Assignment::Impossible => false,
                Assignment::LimitReached => budget.if_unknown,
            },
        }
    }
}

/// Whether some assignment of objects pays all of `items`, which are in payment order
/// (CR 601.2h, 118.3). If the search gives up, `budget` has the answer: for an offer it is true, and
/// the payment then succeeds or is reversed.
pub(crate) fn payable<S: CostHost + PayState>(
    state: &S,
    player: PlayerId,
    payer: ObjectId,
    source: ObjectId,
    items: &[&CostAST],
    budget: &mut Budget,
) -> bool {
    let by = Payer {
        player,
        id: payer,
        source,
    };
    let tracked = state.own_symbols().is_some_and(|own| own.is_of(source));
    let leaves = flatten(items.iter().copied(), source, tracked);
    let own = Symbols::before(state, source, tracked, &leaves);
    let loyalty = items.iter().any(|item| has_loyalty(item));
    let mut board = None;
    if loyalty {
        // Only a pick of loyalty counters can tell that these are paid first.
        let mut paid = state.clone();
        paid.act_at_once();
        for item in items {
            let net = loyalty_net(&paid, player, source, std::slice::from_ref(*item));
            if net.is_none_or(|net| pay_loyalty(&mut paid, player, source, net).is_err()) {
                return false;
            }
        }
        board = Some(paid);
    }
    let state = board.as_ref().unwrap_or(state);
    let movers = movers(state, player, &leaves);
    Solver::new(state, by, &leaves, &own, None, movers).can_pay(budget)
}

/// What making mana can do to the permanents before the items are paid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mana {
    /// Nothing: no mana is needed.
    None,
    /// Tap some.
    Taps,
    /// Tap some and move others.
    Moves,
}

/// What a look at one board tells about paying some items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outlook {
    /// They may be payable, and with the lowest ids.
    Open,
    /// If they are payable, then hardly with the lowest ids.
    Doubtful,
    /// They aren't, whatever mana is made first.
    Hopeless,
}

/// Looks at `items` before any mana is made, without a scratch board. `mana` is asked only if
/// they don't look payable.
pub(crate) fn outlook<S: CostHost + PayState>(
    state: &S,
    player: PlayerId,
    payer: ObjectId,
    source: ObjectId,
    items: &[&CostAST],
    mana: impl FnOnce() -> Mana,
    budget: &mut Budget,
) -> Outlook {
    let by = Payer {
        player,
        id: payer,
        source,
    };
    let tracked = state.own_symbols().is_some_and(|own| own.is_of(source));
    let leaves = flatten(items.iter().copied(), source, tracked);
    let own = Symbols::before(state, source, tracked, &leaves);
    // An item that can't be paid whatever is picked leaves no model.
    let mut model = Model::new(state, by, &leaves, &own, None, true);
    if let Some(model) = &mut model
        && leaves.iter().any(|leaf| leaf.node == CostAST::UntapSource)
    {
        // CR 107.6: waterbend or an ability of its own can tap the source before its {Q}.
        let bends = |leaf: &Leaf| matches!(leaf.node, CostAST::Waterbend { .. });
        let abilities = || state.available_mana_abilities(player);
        model.tapped_first =
            leaves.iter().any(bends) || abilities().iter().any(|(id, _)| *id == source);
    }
    if let Some(model) = &model {
        match search(model, None, budget, &mut |_, _| Ok(true)) {
            Err(LimitReached) => return Outlook::Open,
            Ok(found) if found.picked.is_some() => {
                return match found.straight {
                    true => Outlook::Open,
                    false => Outlook::Doubtful,
                };
            }
            Ok(_) => {}
        }
    }
    let mana = mana();
    if mana == Mana::None && leaves.len() <= 1 {
        return Outlook::Hopeless;
    }
    // The model was right only if nothing changes in another way.
    let reads_moved = |leaf: &Leaf| {
        // What made the mana may be there now.
        zones_of(&leaf.node)
            .0
            .iter()
            .any(|zone| *zone != Zone::Battlefield)
    };
    let certain = movers(state, player, &leaves).is_some_and(|movers| {
        !model.is_some_and(|model| model.can_move(&movers, false))
            && (mana != Mana::Moves || movers.is_empty() && !leaves.iter().any(reads_moved))
    });
    match certain {
        true => Outlook::Hopeless,
        false => Outlook::Doubtful,
    }
}

/// The objects a question for an item lists, and its default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Usable {
    /// The objects that occur in at least one assignment that pays this item and the rest. All
    /// candidates if that is unknown.
    pub(crate) listed: Vec<ObjectId>,
    /// The picks of the first such assignment.
    pub(crate) first: Vec<ObjectId>,
}

/// What a search has to do for an item that is paid now.
enum Need<'a> {
    /// Nothing: any pick leaves the rest payable, as far as picks decide that.
    None,
    Search(Payer, &'a ItemsAhead),
}

/// Whether the search is needed to pick for `item`, whose turn it is.
fn need<'a, S: CostHost + PayState>(state: &'a S, player: PlayerId, item: &CostAST) -> Need<'a> {
    let Some(ahead) = state.items_ahead() else {
        return Need::None;
    };
    let plan = &*ahead.plan;
    let this = ahead.next.checked_sub(1);
    let (Some(at), Some((id, source))) = (this, plan.payer) else {
        return Need::None;
    };
    if ahead.rest().is_empty() || plan.leaves.get(at).is_none_or(|leaf| leaf.node != *item) {
        return Need::None;
    }
    let by = Payer { player, id, source };
    let mut later = plan.plentiful.iter().skip(ahead.next);
    match !plan.plentiful.is_empty() && later.all(|plentiful| *plentiful) {
        true => Need::None,
        false => Need::Search(by, ahead),
    }
}

/// For each item of a cost, whether it has, besides the source, as many candidates as all items use
/// up together, besides what is only revealed. Whatever is picked for the others, it can be
/// paid, so no search has to look at it. None of them if something else than picks can change what
/// an item finds. Looks at each selector once, for the whole payment.
fn plentiful<S: CostHost + PayState>(state: &S, by: Payer, plan: &Plan) -> Vec<bool> {
    let (Some(total), Some(movers)) = (plan.needs, &plan.movers) else {
        return Vec::new();
    };
    let shown = |leaf: &Leaf| match only_shows(&leaf.node) {
        true => plain_picks(&leaf.node).unwrap_or(u64::MAX),
        false => 0,
    };
    let revealed = plan.leaves.iter().map(shown).fold(0, u64::saturating_add);
    let mut out: Vec<bool> = Vec::new();
    for (i, (leaf, &kind)) in plan.leaves.iter().zip(&plan.kinds).enumerate() {
        if plain_picks(&leaf.node) == Some(0) {
            out.push(false);
            continue;
        }
        if kind != i {
            out.push(out.get(kind).copied().unwrap_or_default());
            continue;
        }
        // It can need an object that another item taps, so none can be left out.
        if leaf.selector().is_some_and(reads_status) {
            return Vec::new();
        }
        let Item::Pick {
            action,
            selector,
            rule,
            ..
        } = evaluate(state, by, std::slice::from_ref(leaf), 0)
        else {
            out.push(false);
            continue;
        };
        let mut ids = state.eligible(by.player, by.source, &action, selector);
        if ids.iter().any(|id| movers.contains(id)) {
            return Vec::new();
        }
        ids.retain(|id| *id != by.source);
        ids.sort_unstable();
        ids.dedup();
        // An item that uses objects up leaves those that others reveal.
        let least = total.saturating_add(match shown(leaf) {
            0 => revealed,
            own => own,
        });
        out.push(rule == PickRule::Any && u64::try_from(ids.len()).is_ok_and(|n| n >= least));
    }
    out
}

/// Whether the source can pay its unpaid symbols whatever is picked: before it moves, or it is not
/// listed.
fn symbols_ready<S: CostHost>(state: &S, by: Payer, ahead: &ItemsAhead) -> bool {
    let symbol = |leaf: &Leaf| matches!(leaf.node, CostAST::TapSource | CostAST::UntapSource);
    !ahead.rest().iter().any(symbol)
        || ahead.plan.tracked
            && state
                .own_symbols()
                .filter(|own| own.is_of(by.source))
                .is_some_and(|own| own.payable_now(state, by.player))
}

/// The picks for `item`, whose turn it is, out of `all`: what the payer can choose, and the default
/// (CR 601.2h). `first` is the default if the rest of the cost doesn't matter. `None` if no pick
/// pays the rest too.
pub(crate) fn usable<S: CostHost + PayState>(
    state: &S,
    player: PlayerId,
    item: &CostAST,
    all: Vec<ObjectId>,
    first: Vec<ObjectId>,
) -> Option<Usable> {
    if let Need::Search(by, ahead) = need(state, player, item) {
        match usable_in(state, by, ahead, &all, &mut Budget::new()) {
            Assigned::Usable(usable) => return Some(usable),
            Assigned::Unpayable => return None,
            Assigned::Unknown => {}
        }
    }
    Some(Usable { listed: all, first })
}

enum Assigned {
    Usable(Usable),
    Unknown,
    Unpayable,
}

fn usable_in<S: CostHost + PayState>(
    state: &S,
    by: Payer,
    ahead: &ItemsAhead,
    all: &[ObjectId],
    budget: &mut Budget,
) -> Assigned {
    let (leaves, own) = under_way(state, by, ahead);
    let mut solver = Solver::new(
        state,
        by,
        &leaves,
        &own,
        Some(all),
        ahead.plan.movers.clone(),
    );
    let first = match solver.solve(None, false, budget) {
        Assignment::LimitReached => return Assigned::Unknown,
        // CR 118.11: something may stay that the search takes for gone.
        Assignment::Impossible if state.payments_are_replaced() => return Assigned::Unknown,
        Assignment::Impossible => return Assigned::Unpayable,
        Assignment::Found(picks) => picks.into_iter().next().unwrap_or_default(),
    };
    let replaced = state.payments_are_replaced();
    let hidden = matches!(
        leaves.first().map(|leaf| &leaf.node),
        Some(CostAST::ExileFromZone {
            zone: Zone::Library,
            ..
        })
    );
    if replaced || hidden {
        // Nothing is left out: what the payer may do is not known, or nothing to tell about.
        let listed = all.to_vec();
        return Assigned::Usable(Usable { listed, first });
    }
    // Where only scratch boards tell, the model still knows every assignment that keeps the movers
    // up to the last leaf. For an object that it finds one for, no search on boards is needed.
    let mut keeping = solver.model.take_if(|_| !solver.steady);
    let movers = ahead.plan.movers.as_deref().unwrap_or_default();
    if let Some(model) = &mut keeping {
        model.bar(movers);
    }
    let mut kept: BTreeMap<_, bool> = BTreeMap::new();
    // One search for each group, if the groups are certain.
    let mut groups: BTreeMap<_, bool> = BTreeMap::new();
    let mut listed = Vec::new();
    for &id in all {
        let group = match solver.model.as_ref().filter(|_| solver.steady) {
            Some(model) => model.group(id),
            None => Err(id),
        };
        if first.contains(&id) {
            groups.insert(group, true);
        }
    }
    for &id in all {
        let group = match solver.model.as_ref().filter(|_| solver.steady) {
            Some(model) => model.group(id),
            None => Err(id),
        };
        let mut known = groups.get(&group).copied();
        if known.is_none()
            && !movers.contains(&id)
            && let Some(model) = &keeping
            && let Ok(at) = model.objects.binary_search(&id)
        {
            let found = *kept.entry(model.group(id)).or_insert_with(|| {
                let found = |b: &mut Budget| search(model, Some(at), b, &mut |_, _| Ok(true));
                budget
                    .aside(found)
                    .is_ok_and(|found| found.picked.is_some())
            });
            known = found.then_some(true);
        }
        let usable = match known {
            Some(usable) => usable,
            None => match solver.solve(Some(id), false, budget) {
                Assignment::LimitReached => return Assigned::Unknown,
                Assignment::Impossible => false,
                Assignment::Found(_) => true,
            },
        };
        groups.insert(group, usable);
        if usable {
            listed.push(id);
        }
    }
    Assigned::Usable(Usable { listed, first })
}

impl Model {
    /// The group of an object among the candidates of the first item.
    fn group(&self, id: ObjectId) -> Result<(u32, bool, Vec<i64>, i128, bool), ObjectId> {
        let at = self.objects.binary_search(&id).map_err(|_| id)?;
        let class = self.classes.get(1).and_then(|c| c.get(at)).copied();
        let (tapped, counters) = self.state_of(&self.start, at);
        let weight = match self.steps.first().map(|s| &s.kind) {
            Some(StepKind::Pick { set, .. }) => self
                .sets
                .get(*set)
                .and_then(|s| s.weights.get(at))
                .copied()
                .unwrap_or_default(),
            _ => 0,
        };
        let source = Some(at) == self.source;
        Ok((class.unwrap_or_default(), tapped, counters, weight, source))
    }
}

/// The leaves from the one whose turn it is on, without the later ones that are [`plentiful`], and
/// the symbols that count for it.
fn under_way<S: CostHost>(state: &S, by: Payer, ahead: &ItemsAhead) -> (Vec<Leaf>, Symbols) {
    let plan = &*ahead.plan;
    let at = ahead.next.saturating_sub(1);
    // A source that isn't ready for its {Q} needs an item that taps it.
    let ready = symbols_ready(state, by, ahead);
    let plentiful = |i: usize| ready && plan.plentiful.get(i).copied().unwrap_or_default();
    let leaves: Vec<Leaf> = plan
        .leaves
        .iter()
        .enumerate()
        .skip(at)
        .filter(|&(i, _)| i == at || !plentiful(i))
        .map(|(_, leaf)| leaf.clone())
        .collect();
    let own = Symbols {
        start: state
            .own_symbols()
            .filter(|own| own.is_of(by.source))
            .cloned(),
        tracked: ahead.plan.tracked,
        scope: leaves.first().and_then(|leaf| leaf.scope),
    };
    (leaves, own)
}

/// The picks for an item nobody is asked about, if the rest of the cost decides them: `None` means
/// that the item takes the first it finds.
///
/// # Errors
/// [`PayError::Unpayable`] if no pick pays the rest too.
pub(crate) fn planned<S: CostHost + PayState>(
    state: &S,
    player: PlayerId,
    item: &CostAST,
) -> Result<Option<Vec<ObjectId>>, PayError> {
    let picks = matches!(
        item,
        CostAST::Forage
            | CostAST::CollectEvidence { .. }
            | CostAST::Waterbend { .. }
            | CostAST::Detach { .. }
    ) || selector_of(item).is_some()
        && !matches!(
            item,
            CostAST::Discard {
                random: Some(true),
                ..
            } | CostAST::RemoveSelectedCounters { .. }
        );
    if !picks {
        return Ok(None);
    }
    let Need::Search(by, ahead) = need(state, player, item) else {
        return Ok(None);
    };
    let (leaves, own) = under_way(state, by, ahead);
    let movers = ahead.plan.movers.clone();
    let solver = Solver::new(state, by, &leaves, &own, None, movers);
    match solver.solve(None, false, &mut Budget::new()) {
        Assignment::Found(picks) => Ok(picks.into_iter().next()),
        Assignment::LimitReached => Ok(None),
        Assignment::Impossible if state.payments_are_replaced() => Ok(None),
        Assignment::Impossible => Err(PayError::Unpayable),
    }
}

/// Pays the COMPOSITE `node` for a host that doesn't look ahead itself, with the first assignment
/// that pays all of it. On an error `state` is partly paid; the caller drops it.
pub(crate) fn pay_composite_assigned<S: CostHost + PayState>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    node: &CostAST,
    own: &mut OwnSymbols,
) -> Result<super::ManaActivation, PayError> {
    let by = Payer {
        player,
        id: source,
        source,
    };
    // `own` counts for all of it.
    let leaves = flatten(std::iter::once(node), source, true);
    let symbols = Symbols {
        start: Some(own.clone()),
        tracked: true,
        scope: None,
    };
    let movers = movers(state, player, &leaves);
    let solver = Solver::new(state, by, &leaves, &symbols, None, movers);
    let Assignment::Found(picks) = solver.solve(None, true, &mut Budget::new()) else {
        return Err(PayError::Unpayable);
    };
    let net = loyalty_net(state, player, source, std::slice::from_ref(node));
    pay_loyalty(state, player, source, net.ok_or(PayError::Unpayable)?)?;
    let mut done = super::ManaActivation::default();
    for (at, (leaf, picked)) in leaves.iter().zip(&picks).enumerate() {
        let item = evaluate(state, by, &leaves, at);
        let paid = pay_leaf(state, by, &leaf.node, &item, own, picked)?;
        done.library_touching |= paid.library_touching;
    }
    Ok(done)
}

#[cfg(test)]
#[path = "assign_tests.rs"]
mod tests;
