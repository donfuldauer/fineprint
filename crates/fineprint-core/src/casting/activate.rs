// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Activating an ability (REQ-CAST-001, REQ-DSL-007; CR 602.1a-602.1b, 602.2, 602.2a-602.2b,
//! 602.5, 602.5a-602.5e, 606.3-606.6, 302.6, 118, 734).
//!
//! # The procedure
//!
//! [`activate`] runs the whole activation as one deterministic, suspendable procedure (a
//! [`ChoiceSession`](crate::choice::ChoiceSession) procedure) written against the narrow,
//! card-agnostic host seam [`ActivateState`] (R4):
//!
//! 1. **Restrictions** (CR 602.2, 602.5, 602.5a-602.5e, 606.3, 302.6): [`check_activation`] on the
//!    host's [`ActivationFacts`]. A refusal changes nothing ([`ActivateOutcome::Refused`]).
//! 2. **Checkpoint** (CR 734): one whole-activation checkpoint, taken on a local copy of the
//!    state; nothing touches the caller's state before the end.
//! 3. **Steps 0-5** (CR 602.2a, 602.2b, 601.2a-601.2e): [`announce`]. A begin-check refusal
//!    (CR 601.3) is [`ActivateOutcome::NotStarted`]; an illegal step reverses the activation.
//! 4. **Step 6** (CR 602.2b, 601.2f): [`determine_total_cost`] on the activation cost as the
//!    analog of a mana cost.
//! 5. **Loyalty** (CR 606.5, 606.6): the LOYALTY items of the locked cost are combined into one
//!    net change; a negative net larger than the permanent's loyalty counters reverses the
//!    activation.
//! 6. **Steps 7-9** (CR 601.2g-601.2i): [`pay_total_cost`]; on commit the host records the use
//!    ([`ActivateState::record_activation`]).
//!
//! Any reversal leaves the state hash equal to the hash before the call, except for the durable
//! library-touching sub-transactions, and keeps the priority player (CR 734.1, 734.2).
//!
//! # Cost nodes
//!
//! [`pay_cost_node`] pays one non-mana `CostAST` node through the host seam [`CostHost`]
//! (REQ-DSL-007; CR 601.2h, 118.3). The selection is deterministic: the payer has no
//! [`ChoiceContext`], so "pick k" takes the `k` lowest [`ObjectId`]s of the eligible objects
//! (see `docs/DECISIONS.md`, "#56 FP-054"). [`cost_node_is_late`] classifies a node into the
//! second group of CR 601.2h.
//!
//! While the source's own {T} or {Q} is unpaid ([`OwnSymbols`]), a pick that taps leaves the
//! source out, and a pick that moves permanents lists it last, also once they are paid. If it is
//! picked, its unpaid symbols are paid immediately before it moves (CR 601.2h; `docs/DECISIONS.md`, "#385"). A cost with more
//! than `MAX_EARLY_SYMBOLS` of them pays each when its item comes, never earlier.
//!
//! # Determinism
//!
//! Only `Vec`; object lists are sorted ascending; the only randomness is
//! [`CostHost::choose_random`], which draws from the state's PRNG; integer arithmetic only,
//! checked (R3).

use fineprint_base::hash::Digest;
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::{ActivationLimit, ActivationTiming, CostAST, Layer};
use fineprint_dsl::expr::{ObjectSelectorAST, ValueExpressionAST, Zone};
use fineprint_dsl::mana::ManaCostDSL;

use super::assign::{self, enter_composite, foraged, take_turn};
use super::{
    AnnounceOutcome, CastKind, CastRequest, CastState, CastStep, CostBasis, ItemsAhead, LockedCost,
    ManaActivation, ManaComponent, ManaPart, PayError, PayOutcome, PayState, PayStopReason,
    PickRule, Proposal, ReductionStep, StopReason, announce_with, determine_total_cost,
    pay_total_cost,
};
use crate::actions::TimingContext;
use crate::choice::{ChoiceContext, ChoiceError, Interrupt};
use crate::layers::CostStages;
use crate::mana::{
    ManaPool, ManaRider, ManaUnit, PaymentMethodOffer, SpendPurpose, plan_payment, spend,
};
use crate::memory::SpellHistory;
use crate::txn::{Transactional, Transactions, TxnError, TxnId};

/// Facts about the ability and the moment, supplied by the host (all card-agnostic;
/// REQ-CAST-001).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivationFacts {
    /// The source's controller, or its owner if it has no controller.
    pub controller: PlayerId,
    /// CR 602.2. If present, the printed clause replaces the controller rule.
    pub permitted_activators: Option<Vec<PlayerId>>,
    /// The ability's timing restriction; `None` means `INSTANT`.
    pub timing: Option<ActivationTiming>,
    /// The ability's per-turn / per-game limits (CR 602.5b).
    pub limits: Option<ActivationLimit>,
    /// Activations of THIS ability instance so far this turn (counted at commit, CR 601.2i,
    /// 602.5b-c).
    pub uses_this_turn: u32,
    /// Activations of THIS ability instance so far this game (counted at commit, CR 601.2i,
    /// 602.5b-c).
    pub uses_this_game: u32,
    /// The host-evaluated "activate only if" condition holds (CR 602.1b).
    pub only_if_met: bool,
    /// The ability is a loyalty ability (CR 606.2).
    pub is_loyalty: bool,
    /// Some player already activated a loyalty ability of this permanent this turn (CR 606.3).
    pub loyalty_activated_this_turn: bool,
    /// The activation cost contains {T} or {Q} (`TAP_SOURCE` / `UNTAP_SOURCE`).
    pub requires_tap_symbol: bool,
    /// The source is currently a creature (current characteristics).
    pub is_creature: bool,
    /// The source has haste (CR 702.10c).
    pub has_haste: bool,
    /// Continuous-control tracking (CR 302.6): the turn number since which the source has been
    /// under its controller's continuous control (`Permanent::controlled_since_turn`).
    pub controlled_since_turn: u64,
    /// The turn number of the controller's most recent turn (the current turn when it is their
    /// turn).
    pub controller_turn: u64,
    /// The timing facts for the player activating.
    pub timing_context: TimingContext,
}

/// Why an activation was refused before anything changed (CR 602.2, 602.5, 606.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActivationRefusal {
    /// The activating player is not the ability's controller (CR 602.2).
    NotController,
    /// The ability's own timing restriction fails (CR 602.5d, 602.5e, 307.5, 117.1a).
    Timing(ActivationTiming),
    /// A loyalty ability outside sorcery timing (CR 606.3).
    LoyaltyTiming,
    /// A loyalty ability of this permanent was already activated this turn (CR 606.3).
    LoyaltyAlreadyUsed,
    /// `uses_this_turn >= per_turn` (CR 602.5b).
    LimitPerTurn,
    /// `uses_this_game >= per_game` (CR 602.5b).
    LimitPerGame,
    /// "Activate only if" fails (CR 602.1b).
    OnlyIfNotMet,
    /// {T}/{Q} on a creature not continuously controlled since the start of its controller's
    /// most recent turn and without haste (CR 602.5a, 302.6, 702.10c).
    SummoningSick,
}

/// Why the activation was reversed after it began (CR 734.1, 734.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivateStopReason {
    /// Announce (steps 0-5) was illegal at `step`.
    Announce {
        /// The step that failed.
        step: CastStep,
        /// Why.
        reason: StopReason,
    },
    /// `determine_total_cost` returned an error.
    CostCalculation,
    /// The locked cost's mana part is unpayable (`PayStopReason::UnpayableCost`, CR 118.6).
    UnpayableCost,
    /// Mana, LifePaid life, a non-mana cost node or a payment method could not be paid in full
    /// (`PayStopReason::UnpayableMana`, CR 601.2h, 118.3).
    UnpayableMana,
    /// The combined loyalty cost is negative and exceeds the permanent's loyalty counters
    /// (CR 606.5, 606.6).
    LoyaltyUnpayable,
    /// The player cancelled (`CANCEL_AND_ROLLBACK`).
    Cancelled,
    /// A payment exceeded a work limit (`PayStopReason::WorkLimit`).
    WorkLimit,
    /// The definition of a cost can't be carried out (`PayStopReason::DefinitionError`).
    DefinitionError,
}

/// A reversed activation (CR 734.1, 734.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActivateRolledBack {
    /// Why.
    pub reason: ActivateStopReason,
    /// The hash before the call (durable library-touching sub-transactions carried over, as in
    /// `PayRolledBack`).
    pub state_hash: Digest,
    /// The player with priority before the call (CR 734.2).
    pub priority_player: Option<PlayerId>,
}

/// The result of [`activate`] (REQ-CAST-001).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivateOutcome {
    /// Refused before anything changed; the state is untouched.
    Refused {
        /// Why.
        reason: ActivationRefusal,
    },
    /// The announce begin check (CR 601.3, a `PROHIBITION` on `"ACTIVATE"`) refused; the state
    /// is untouched.
    NotStarted {
        /// Why.
        reason: StopReason,
    },
    /// The ability is on the stack, its cost paid (CR 601.2i).
    Activated {
        /// The ability on the stack.
        stack_object: ObjectId,
        /// The fully specified proposal.
        proposal: Proposal,
        /// The mana units spent, in pool order.
        spent: Vec<ManaUnit>,
        /// One rider list per spent unit, parallel to `spent`.
        riders_fired: Vec<Vec<ManaRider>>,
    },
    /// An illegal step; the whole activation was reversed.
    RolledBack(ActivateRolledBack),
}

/// What a non-mana cost node does to one or more objects (REQ-DSL-007).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CostAction {
    /// Tap (CR 701.26a).
    Tap,
    /// Untap (CR 701.26b).
    Untap,
    /// Unattach from the present host (CR 701.3d).
    Detach,
    /// Sacrifice (CR 701.21a).
    Sacrifice,
    /// Discard (CR 701.9a-b).
    Discard {
        /// Chosen at random (CR 701.9b).
        random: bool,
    },
    /// Exile from `zone` (CR 701.13a).
    Exile {
        /// The zone exiled from.
        zone: Zone,
    },
    /// Remove counters (CR 122.1).
    RemoveCounters {
        /// The counter kind.
        kind: String,
        /// How many.
        amount: u64,
    },
    /// Put counters (CR 122.1).
    PutCounters {
        /// The counter kind.
        kind: String,
        /// How many.
        amount: u64,
    },
    /// Put a card in its owner's library (CR 400.3, 401.2, 734.1).
    PutInLibrary {
        /// Zone from which the payer moves the object.
        zone: Zone,
        /// Put it on the bottom instead of on top.
        bottom: bool,
    },
    /// Put a card from exile into its owner's graveyard (CR 400.3).
    ExileToGraveyard,
    /// Return to its owner's hand (CR 400.3).
    ReturnToHand,
    /// Reveal a hand card or designate a controlled permanent (CR 701.4).
    Behold {
        /// Exile that object as part of payment.
        exile: bool,
    },
    /// Reveal (CR 701.20a-b).
    Reveal,
}

/// A resource of a player or of the ability's source (REQ-DSL-007).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CostResource {
    /// The paying player's life total.
    Life,
    /// The paying player's energy counters.
    Energy,
    /// Loyalty counters on the ability's source.
    Loyalty,
}

/// The most own {T} and {Q} items of one cost that can be paid before their turn. Card definitions
/// are untrusted, and finding out whether the source can move pays all of them on a scratch copy.
/// It is compared with all the items the cost lists, not with those still unpaid, so one cost is
/// treated alike in offers, previews and payment.
pub(crate) const MAX_EARLY_SYMBOLS: usize = 4;

/// The own {T} and {Q} items of a cost while it is paid (CR 107.5, 107.6), in listed order.
///
/// An item counts as paid once its action was performed, even if a replacement effect kept the
/// source from becoming tapped or untapped (CR 118.11), so this is never read from the status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnSymbols {
    /// The source that pays them.
    source: ObjectId,
    /// Not paid yet: [`CostAction::Tap`] or [`CostAction::Untap`] for each.
    due: Vec<CostAction>,
    /// Paid before their turn, because the source was about to move. Their listed item, still to
    /// come, is skipped.
    early: Vec<CostAction>,
    /// The symbol listed first, and the one paid last.
    first: Option<CostAction>,
    last_paid: Option<CostAction>,
    /// Whether the cost lists more than [`MAX_EARLY_SYMBOLS`].
    over_limit: bool,
}

crate::rename::rename_ids!(OwnSymbols { source } keep { due, early, first, last_paid, over_limit });

impl OwnSymbols {
    /// The {T} and {Q} items of `costs`, also inside COMPOSITE, none of them paid.
    #[must_use]
    pub fn of(source: ObjectId, costs: &[CostAST]) -> Self {
        fn collect(costs: &[CostAST], due: &mut Vec<CostAction>) {
            for cost in costs {
                match cost {
                    CostAST::TapSource => due.push(CostAction::Tap),
                    CostAST::UntapSource => due.push(CostAction::Untap),
                    CostAST::Composite { costs } => collect(costs, due),
                    _ => {}
                }
            }
        }
        let mut due = Vec::new();
        collect(costs, &mut due);
        OwnSymbols {
            source,
            early: Vec::new(),
            first: due.first().cloned(),
            last_paid: None,
            over_limit: due.len() > MAX_EARLY_SYMBOLS,
            due,
        }
    }

    /// Whether these are the symbols of `source`.
    pub(crate) fn is_of(&self, source: ObjectId) -> bool {
        self.source == source
    }

    /// Whether a {Q} is among them, unpaid.
    pub(crate) fn untaps(&self) -> bool {
        self.due.contains(&CostAction::Untap)
    }

    /// Whether a {T} is among them, unpaid.
    pub(crate) fn taps(&self) -> bool {
        self.due.contains(&CostAction::Tap)
    }

    /// The unpaid symbols, in listed order.
    pub(super) fn unpaid(&self) -> &[CostAction] {
        &self.due
    }

    /// Whether the next listed item `symbol` was paid early.
    pub(super) fn was_paid_early(&self, symbol: &CostAction) -> bool {
        self.early.contains(symbol)
    }

    /// Numbers that are equal for two payments of the same symbols if they are equally far.
    pub(super) fn progress(&self) -> Vec<u64> {
        let number = |symbol: &CostAction| u64::from(*symbol == CostAction::Untap);
        let mut out = vec![usize_to_u64(self.due.len()), usize_to_u64(self.early.len())];
        out.extend(self.early.iter().chain(&self.last_paid).map(number));
        out
    }

    /// Where the source comes among the candidates of a pick with `action` (CR 601.2h, 118.3).
    /// `payable`: whether it can pay a symbol now.
    ///
    /// While a symbol is unpaid, the source comes last in a pick that moves permanents, and is left
    /// out of one that taps, because it has to pay the symbol itself. Afterwards it comes last where
    /// the pick would use it up: another object may do. A cost without symbols lists it by id, and
    /// one with more than [`MAX_EARLY_SYMBOLS`] never pays them early.
    pub(super) fn place(
        &self,
        action: &CostAction,
        payable: impl FnOnce(&CostAction) -> bool,
    ) -> Place {
        if moves(action) && !self.over_limit && self.is_due() {
            return Place::OnceSymbolsArePaid;
        }
        if uses_up(action) || moves(action) && self.is_due() {
            if self.ready_again() {
                return Place::Last;
            }
            if self.due.first().is_some_and(payable) {
                return Place::LeftOut;
            }
        }
        if moves(action) && !self.over_limit && self.first.is_some() {
            return Place::Last;
        }
        Place::ById
    }

    /// `ids`, among them the source where [`OwnSymbols::place`] puts it. For a list that no
    /// selector decides, so that the source is in it whether its symbols are paid or not.
    pub(super) fn placed<S: CostHost>(
        &self,
        state: &S,
        player: PlayerId,
        action: &CostAction,
        mut ids: Vec<ObjectId>,
    ) -> Vec<ObjectId> {
        let payable = |symbol: &CostAction| symbol_payable(state, player, self.source, symbol);
        let place = self.place(action, payable);
        if place != Place::ById
            && let Some(index) = ids.iter().position(|id| *id == self.source)
        {
            ids.remove(index);
            if place != Place::LeftOut {
                ids.push(self.source);
            }
        }
        ids
    }

    /// Whether the source can pay all its unpaid symbols now, one after the other (CR 118.3).
    pub(super) fn payable_now<S: CostHost>(&self, state: &S, player: PlayerId) -> bool {
        let alternate = self.due.windows(2).all(|pair| match pair {
            [a, b] => a != b,
            _ => true,
        });
        alternate
            && self
                .due
                .first()
                .is_none_or(|symbol| symbol_payable(state, player, self.source, symbol))
    }

    /// Whether all symbols are paid and left the source ready for the first of them again, as
    /// "{T}, {Q}" does: the last one was of the other kind.
    fn ready_again(&self) -> bool {
        !self.is_due() && self.last_paid != self.first
    }

    /// The listed item `symbol` is paid now.
    pub(super) fn paid(&mut self, symbol: &CostAction) {
        remove_first(&mut self.due, symbol);
        self.last_paid = Some(symbol.clone());
    }

    /// Whether a symbol is still unpaid.
    #[must_use]
    pub fn is_due(&self) -> bool {
        !self.due.is_empty()
    }

    /// The payments due immediately before `action` is performed on `objects`: every unpaid
    /// symbol if that moves the source, which can't be tapped or untapped afterwards. They count
    /// as paid from now on. Nothing if the cost lists more than
    /// [`MAX_EARLY_SYMBOLS`].
    pub(crate) fn pay_early(
        &mut self,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Vec<(CostAction, Vec<ObjectId>)> {
        if self.over_limit || !moves(action) || !objects.contains(&self.source) {
            return Vec::new();
        }
        let symbols = std::mem::take(&mut self.due);
        self.early.extend_from_slice(&symbols);
        self.last_paid = symbols.last().or(self.last_paid.as_ref()).cloned();
        let source = self.source;
        symbols.into_iter().map(|s| (s, vec![source])).collect()
    }

    /// Whether the listed item `symbol` was paid early. Each early payment covers one item.
    pub(super) fn skip(&mut self, symbol: &CostAction) -> bool {
        remove_first(&mut self.early, symbol)
    }
}

/// Where the source comes among the candidates of a pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// By its id, like any other object.
    ById,
    /// After all others.
    Last,
    /// Not at all.
    LeftOut,
    /// After all others, if its symbols can be paid now and it fits once they are.
    OnceSymbolsArePaid,
}

/// Removes the first `item` of `list`; whether there was one.
fn remove_first(list: &mut Vec<CostAction>, item: &CostAction) -> bool {
    let index = list.iter().position(|x| x == item);
    index.map(|i| list.remove(i)).is_some()
}

/// Whether `action` moves its objects to another zone (CR 701.21a, 701.13a, 400.3). An EXILE
/// counts whatever zone it names, because its filter can list the battlefield too.
pub(super) fn moves(action: &CostAction) -> bool {
    matches!(
        action,
        CostAction::Sacrifice
            | CostAction::ReturnToHand
            | CostAction::Exile { .. }
            | CostAction::PutInLibrary { .. }
            | CostAction::ExileToGraveyard
            | CostAction::Behold { exile: true }
    )
}

/// Whether `action` taps or untaps its objects or moves them from the battlefield. An EXILE that
/// names another zone does not count: it uses up the source only if its filter also lists the
/// battlefield.
fn uses_up(action: &CostAction) -> bool {
    match action {
        CostAction::Tap | CostAction::Untap => true,
        CostAction::Exile { zone } | CostAction::PutInLibrary { zone, .. } => {
            *zone == Zone::Battlefield
        }
        CostAction::ExileToGraveyard => false,
        _ => moves(action),
    }
}

/// Host seam for paying cost nodes (REQ-DSL-007). Card-agnostic (R4). All lists ascending by
/// [`ObjectId`].
pub trait CostHost {
    /// Exert this permanent for the paying player (CR 701.43).
    ///
    /// # Errors
    /// Refuse unsupported hosts or a missing source.
    fn exert_source(
        &mut self,
        _player: PlayerId,
        _source: ObjectId,
    ) -> Result<ManaActivation, PayError> {
        Err(PayError::Unpayable)
    }

    /// Whether something is chosen for `source` under `store`.
    fn has_kept_choice(&self, _source: ObjectId, _store: &str) -> bool {
        false
    }

    /// Makes what is chosen for `source` under `store` public (CR 701.20a).
    ///
    /// # Errors
    /// Refuse if there is no such choice.
    fn reveal_kept_choice(
        &mut self,
        _source: ObjectId,
        _store: &str,
    ) -> Result<ManaActivation, PayError> {
        Err(PayError::Unpayable)
    }

    /// Remove a chosen combination of counters as one cost (CR 122.1).
    ///
    /// # Errors
    /// Refuse an unsupported operation or insufficient matching counters.
    fn remove_selected_counters(
        &mut self,
        _player: PlayerId,
        _source: ObjectId,
        _from: &ObjectSelectorAST,
        _kind: Option<&str>,
        _amount: u64,
        _among: bool,
    ) -> Result<ManaActivation, PayError> {
        Err(PayError::Unpayable)
    }

    /// Pay an ordered mill cost (CR 701.17b).
    ///
    /// # Errors
    /// Refuse an unsupported operation or an insufficient library.
    fn mill_cost(
        &mut self,
        _player: PlayerId,
        _source: ObjectId,
        _amount: u64,
    ) -> Result<ManaActivation, PayError> {
        Err(PayError::Unpayable)
    }
    /// Whether the players of a `PLAYERS_GAIN_LIFE` cost can gain that life (CR 119.7).
    fn players_can_gain_life(&self, _player: PlayerId, _source: ObjectId, _item: &CostAST) -> bool {
        false
    }

    /// Pay a `PLAYERS_GAIN_LIFE` cost.
    ///
    /// # Errors
    /// Refuse an unsupported operation or players who can't gain life.
    fn players_gain_life(
        &mut self,
        _player: PlayerId,
        _source: ObjectId,
        _item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        Err(PayError::Unpayable)
    }

    /// Place -1/-1 counters and record the keyword action (CR 701.68).
    ///
    /// # Errors
    /// Refuse an unsupported operation or the absence of a legal creature.
    fn blight_cost(
        &mut self,
        _player: PlayerId,
        _source: ObjectId,
        _amount: u64,
    ) -> Result<ManaActivation, PayError> {
        Err(PayError::Unpayable)
    }

    /// The own symbols of the cost being paid, if the host tracks them over a whole cost with
    /// several items. `None` (the default): each [`pay_cost_node`] call tracks its own node.
    fn own_symbols(&self) -> Option<&OwnSymbols> {
        None
    }

    /// Stores what [`CostHost::own_symbols`] returns. A host that doesn't track ignores it.
    fn set_own_symbols(&mut self, _symbols: Option<OwnSymbols>) {}

    /// Whether [`CostHost::apply`] only records the action, to be carried out by the host later.
    /// The host then checks [`still_payable`] itself between two recorded actions.
    fn defers_actions(&self) -> bool {
        false
    }

    /// Makes [`CostHost::apply`] act at once from now on. Called on scratch copies.
    fn act_at_once(&mut self) {}

    /// What decides, besides the selector of `item`, which objects pay it. `payer` is the spell or
    /// ability whose cost is paid. `earlier` counts the items before it that pick with an equal
    /// selector: each has its own announced sacrifice.
    fn pick_rule(
        &self,
        _player: PlayerId,
        _payer: ObjectId,
        _source: ObjectId,
        _item: &CostAST,
        _earlier: &dyn Fn() -> usize,
    ) -> PickRule {
        PickRule::Any
    }

    /// The permanents that change which objects match a selector if a cost moves them: one with a
    /// static ability that changes characteristics up to `top` of others, the last layer the
    /// selector reads (CR 613). `None` (the default, always safe) if paying can change more than
    /// that, apart from the status and the counters of an object itself: the search for an
    /// assignment then looks at scratch boards.
    fn movers(&self, _player: PlayerId, _top: Layer) -> Option<Vec<ObjectId>> {
        None
    }

    /// Whether an effect may replace what a cost does to an object, so that it can stay where it is
    /// or as it is (CR 118.11).
    fn payments_are_replaced(&self) -> bool {
        false
    }

    /// Whether `object` is tapped. Only the objects of the lists of this trait are asked about.
    fn is_tapped(&self, _object: ObjectId) -> bool {
        false
    }

    /// How many counters of `kind` are on `object` (CR 122.1).
    fn counters_on(&self, _object: ObjectId, _kind: &str) -> i64 {
        0
    }

    /// A copy of the state in which every tapped permanent of `player` is untapped and every
    /// untapped one tapped, to see which selectors read the status. `None` (the default) if the
    /// host can't make one: they are then taken not to.
    fn with_status_changed(&self, _player: PlayerId) -> Option<Self>
    where
        Self: Sized,
    {
        None
    }

    /// Evaluates a cost amount; `None` when it cannot be evaluated. The result may be negative
    /// (loyalty deltas); every other node treats a negative or `None` amount as unpayable.
    fn amount(&self, player: PlayerId, source: ObjectId, expr: &ValueExpressionAST) -> Option<i64>;

    /// The objects `action` can be performed on now, for `player`, that match `selector` (the
    /// host applies "can be tapped / sacrificed / discarded / exiled / returned / revealed" and
    /// "has at least `amount` counters of `kind`" for `RemoveCounters`). `selector: None` means:
    /// for `Tap`/`Untap`, the source itself (listed iff it can be tapped / untapped); for
    /// `Exile { zone: Graveyard }`, every card in the paying player's graveyard (collect
    /// evidence, forage); for other actions, nothing. The host doesn't look at the source's own
    /// unpaid {T} or {Q}: the payment does.
    fn eligible(
        &self,
        player: PlayerId,
        source: ObjectId,
        action: &CostAction,
        selector: Option<&ObjectSelectorAST>,
    ) -> Vec<ObjectId>;

    /// The mana value of an object (for `minTotalMV` and collect evidence).
    fn mana_value(&self, object: ObjectId) -> u64;

    /// The untapped artifacts and creatures `player` controls (waterbend, CR 701.67a), or only
    /// the `creatures` among them.
    fn waterbend_tappers(&self, player: PlayerId, creatures: bool) -> Vec<ObjectId>;

    /// The Food permanents `player` controls (forage, CR 701.61a).
    fn foods(&self, player: PlayerId) -> Vec<ObjectId>;

    /// Picks `count` DISTINCT objects of `eligible` at random from the state's PRNG (random
    /// discard, CR 701.9b). Returns `min(count, eligible.len())` objects.
    fn choose_random(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        eligible: &[ObjectId],
        count: u64,
    ) -> Vec<ObjectId>;

    /// The current amount of `res` (life total clamped at 0 from below; counters).
    fn resource(&self, player: PlayerId, source: ObjectId, res: CostResource) -> i64;

    /// Whether `player` can lose life (CR 119.8).
    fn can_lose_life(&self, player: PlayerId) -> bool;

    /// Performs `action` on `objects` (all taken from a prior `eligible` list).
    ///
    /// # Errors
    /// [`PayError`] if it cannot be done; the state must then be unchanged.
    fn apply(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Result<ManaActivation, PayError>;

    /// Adds `delta` to `res` (negative pays).
    ///
    /// # Errors
    /// [`PayError`] if it cannot be done; the state must then be unchanged.
    fn adjust_resource(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        res: CostResource,
        delta: i64,
    ) -> Result<(), PayError>;

    /// [`CostHost::adjust_resource`] where the payer can be asked for replacement choices
    /// (CR 118.11, 616.1).
    ///
    /// # Errors
    /// A pending decision or a host failure; the inner result is that of `adjust_resource`.
    fn adjust_resource_with_choices(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        source: ObjectId,
        res: CostResource,
        delta: i64,
    ) -> Result<Result<(), PayError>, Interrupt> {
        Ok(self.adjust_resource(player, source, res, delta))
    }
}

/// Host seam of the whole activation: every seam of the three procedures plus the activation's
/// own facts (REQ-CAST-001).
pub trait ActivateState: CastState + PayState + CostHost {
    /// The activation facts for `request` (`request.kind` is `CastKind::Ability`).
    fn activation_facts(&self, request: &CastRequest) -> ActivationFacts;

    /// CR 602.2b, 601.2f: the activation cost as the analog of a mana cost, once the proposal
    /// is announced.
    fn cost_basis(
        &self,
        request: &CastRequest,
        stack_object: ObjectId,
        proposal: &Proposal,
    ) -> CostBasis;

    /// The additional costs chosen (CR 601.2b, 601.2f).
    fn additional_cost_bases(
        &self,
        request: &CastRequest,
        stack_object: ObjectId,
        proposal: &Proposal,
    ) -> Vec<CostBasis>;

    /// CR 602.2b, 601.2c, 601.2f. Finalize conditional activation prices after
    /// targets and costs are selected, before asking for reduction order. Hosts
    /// whose stages are independent of the proposal need no update.
    fn refresh_activation_costs(&mut self, _req: &CastRequest, _proposal: &Proposal) {}

    /// CR 602.2b. The announcement of the ability `stack_object` is complete; its costs are paid
    /// next.
    fn note_proposal(&mut self, _req: &CastRequest, _stack_object: ObjectId, _proposal: &Proposal) {
    }

    /// The cost-effect stages of the rule set (`COST_INCREASE` / `COST_REDUCTION` /
    /// `COST_MINIMUM` / `COST_SET`).
    fn cost_stages(&self) -> &CostStages;

    /// The player's chosen order of cost reductions (CR 601.2f).
    fn reduction_order(
        &self,
        request: &CastRequest,
        stack_object: ObjectId,
        proposal: &Proposal,
    ) -> Vec<ReductionStep>;

    /// Offers reduction choices at activation. The default uses the host order.
    ///
    /// # Errors
    /// Propagates a pending decision or invalid response.
    fn choose_reductions(
        &self,
        _ctx: &mut ChoiceContext<'_>,
        req: &CastRequest,
        stack_object: ObjectId,
        proposal: &Proposal,
    ) -> Result<Vec<ReductionStep>, Interrupt> {
        Ok(self.reduction_order(req, stack_object, proposal))
    }

    /// The spell-history base (X, additional costs, ...) for the activation.
    fn base_history(
        &self,
        request: &CastRequest,
        stack_object: ObjectId,
        proposal: &Proposal,
    ) -> SpellHistory;

    /// Called once, after the activation committed (CR 601.2i): increment `uses_this_turn` /
    /// `uses_this_game` of this ability instance and, for a loyalty ability, mark the
    /// permanent's loyalty ability as used this turn.
    fn record_activation(&mut self, request: &CastRequest, stack_object: ObjectId);
}

// ---------------------------------------------------------------------------------------------
// Restrictions
// ---------------------------------------------------------------------------------------------

/// Checks the restrictions of CR 602.2, 602.5, 606.3 against `facts`; `None` means activation
/// may begin (REQ-CAST-001). Pure. Check order (first failing wins): `NotController`, `Timing`,
/// `LoyaltyTiming`, `LoyaltyAlreadyUsed`, `LimitPerTurn`, `LimitPerGame`, `OnlyIfNotMet`,
/// `SummoningSick`.
#[must_use]
pub fn check_activation(
    request: &CastRequest,
    facts: &ActivationFacts,
) -> Option<ActivationRefusal> {
    // CR 602.2. Explicit printed permissions replace the ordinary rule.
    if !facts
        .permitted_activators
        .as_ref()
        .map_or(request.caster == facts.controller, |players| {
            players.contains(&request.caster)
        })
    {
        return Some(ActivationRefusal::NotController);
    }
    // CR 602.1b, 602.5d, 602.5e, 307.5, 117.1a: the ability's own timing restriction.
    let ctx = &facts.timing_context;
    let timing = facts.timing.unwrap_or(ActivationTiming::Instant);
    if !timing_allows(timing, ctx) {
        return Some(ActivationRefusal::Timing(timing));
    }
    // CR 606.3: a loyalty ability only at sorcery timing ...
    if facts.is_loyalty && !ctx.sorcery_timing() {
        return Some(ActivationRefusal::LoyaltyTiming);
    }
    // ... and only if no player activated a loyalty ability of this permanent this turn.
    if facts.is_loyalty && facts.loyalty_activated_this_turn {
        return Some(ActivationRefusal::LoyaltyAlreadyUsed);
    }
    // CR 602.5b: the limits stay with the object even if its controller changes.
    if let Some(limits) = facts.limits {
        if limits.per_turn.is_some_and(|n| facts.uses_this_turn >= n) {
            return Some(ActivationRefusal::LimitPerTurn);
        }
        if limits.per_game.is_some_and(|n| facts.uses_this_game >= n) {
            return Some(ActivationRefusal::LimitPerGame);
        }
    }
    // CR 602.1b: "activate only if".
    if !facts.only_if_met {
        return Some(ActivationRefusal::OnlyIfNotMet);
    }
    // CR 602.5a, 302.6, 702.10c: {T}/{Q} on a creature needs continuous control or haste.
    if summoning_sick(facts) {
        return Some(ActivationRefusal::SummoningSick);
    }
    None
}

/// Whether `timing` allows activating now (CR 602.5d, 602.5e, 307.5, 117.1a).
fn timing_allows(timing: ActivationTiming, ctx: &TimingContext) -> bool {
    ctx.activation_requirement(timing).is_none()
}

/// CR 602.5a, 302.6, 702.10c: a creature's {T}/{Q} ability can't be activated unless the creature
/// has been under its controller's control continuously since their most recent turn began
/// (strictly before it: `Permanent::controlled_continuously_since_start_of`), unless it has
/// haste.
fn summoning_sick(facts: &ActivationFacts) -> bool {
    facts.requires_tap_symbol
        && facts.is_creature
        && !facts.has_haste
        && facts.controlled_since_turn >= facts.controller_turn
}

// ---------------------------------------------------------------------------------------------
// The activation procedure
// ---------------------------------------------------------------------------------------------

/// Runs the whole activation, steps 0-9 (REQ-CAST-001; CR 602.2, 602.2a, 602.2b, 601.2a-601.2i,
/// 606.5, 606.6, 734.1, 734.2); a [`ChoiceSession`](crate::choice::ChoiceSession) procedure.
///
/// Nothing changes `*state` before the end: a suspended run ([`Interrupt::Pending`]) leaves it
/// untouched, so a replay reaches the same final state. On [`ActivateOutcome::Activated`]
/// `*state` holds the ability on the stack with its cost paid, and
/// [`ActivateState::record_activation`] has been called once. On
/// [`ActivateOutcome::RolledBack`] `*state` is the state before the call with the durable
/// library-touching sub-transactions carried over (CR 734.1).
///
/// # Errors
/// [`Interrupt::Pending`] when a player must decide (propagate it), and [`Interrupt::Error`] for
/// a protocol error: `request.kind` is not [`CastKind::Ability`], an answer of the wrong shape,
/// or a malformed host spec. `*state` is unchanged on error.
pub fn activate<S: ActivateState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    request: &CastRequest,
) -> Result<ActivateOutcome, Interrupt> {
    activate_with(state, ctx, request, None, None)
}

/// CR 602.2b. The live host can choose an affordable default branch
/// when the printed activation has no ordinary price.
pub(crate) fn activate_with<S: ActivateState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    request: &CastRequest,
    default: Option<super::announce::DefaultCost<S>>,
    symbols: Option<super::announce::DefaultSymbols<S>>,
) -> Result<ActivateOutcome, Interrupt> {
    if !matches!(request.kind, CastKind::Ability { .. }) {
        return Err(procedure_error(
            "activate: the request is not an ability activation".to_owned(),
        ));
    }
    // CR 602.2, 602.5, 606.3: the restrictions, before anything changes.
    let facts = state.activation_facts(request);
    if let Some(reason) = check_activation(request, &facts) {
        return Ok(ActivateOutcome::Refused { reason });
    }
    let player = request.caster;
    let source = request.object;

    // CR 734: the whole-activation checkpoint, on a local copy.
    let mut txn = Transactions::new(LoyaltyMerge::new(state.clone(), source));
    let cp = txn.checkpoint();

    // CR 602.2a, 602.2b, 601.2a-601.2e: steps 0-5.
    let hints = super::CostHints {
        entwine: None,
        default,
        additional: None,
        symbols,
        payable: None,
    };
    let (stack_object, proposal) =
        match announce_with(&mut txn.state_mut().inner, ctx, request, &hints)? {
            AnnounceOutcome::NotStarted { reason } => {
                return Ok(ActivateOutcome::NotStarted { reason });
            }
            AnnounceOutcome::RolledBack(rb) => {
                txn.rollback(cp).map_err(txn_error)?;
                *state = txn.into_state().map_err(txn_error)?.inner;
                return Ok(ActivateOutcome::RolledBack(ActivateRolledBack {
                    reason: ActivateStopReason::Announce {
                        step: rb.step,
                        reason: rb.reason,
                    },
                    state_hash: rb.state_hash,
                    priority_player: rb.priority_player,
                }));
            }
            AnnounceOutcome::Announced {
                stack_object,
                proposal,
            } => (stack_object, proposal),
        };

    // CR 602.2b, 601.2f: step 6, the activation cost is the analog of the mana cost.
    txn.state_mut()
        .inner
        .refresh_activation_costs(request, &proposal);
    txn.state_mut()
        .inner
        .note_proposal(request, stack_object, &proposal);
    let live = &txn.state().inner;
    let basis = live.cost_basis(request, stack_object, &proposal);
    let additional = live.additional_cost_bases(request, stack_object, &proposal);
    let order = live.choose_reductions(ctx, request, stack_object, &proposal)?;
    let Ok(locked) = determine_total_cost(&basis, &additional, live.cost_stages(), &order) else {
        return reversed(state, txn, cp, ActivateStopReason::CostCalculation);
    };

    // CR 606.5: the loyalty costs combine into one; CR 606.6: a negative net needs that many
    // loyalty counters.
    let net = loyalty_net(&txn.state().inner, player, source, locked.other());
    if facts.is_loyalty && !net_loyalty_payable(&txn.state().inner, player, source, net) {
        return reversed(state, txn, cp, ActivateStopReason::LoyaltyUnpayable);
    }
    txn.state_mut().net = net;

    // CR 601.2g-601.2i: steps 7-9.
    let base = txn
        .state()
        .inner
        .base_history(request, stack_object, &proposal);
    let outcome = pay_total_cost(&mut txn, cp, ctx, player, stack_object, &locked, base)?;
    let after = txn.into_state().map_err(txn_error)?.inner;
    match outcome {
        PayOutcome::Committed {
            spent,
            riders_fired,
        } => {
            *state = after;
            // CR 601.2i, 602.5b: the use counts once the ability is activated.
            state.record_activation(request, stack_object);
            Ok(ActivateOutcome::Activated {
                stack_object,
                proposal,
                spent,
                riders_fired,
            })
        }
        PayOutcome::RolledBack(p) | PayOutcome::Cancelled(p) => {
            *state = after;
            let reason = match p.reason {
                PayStopReason::UnpayableCost => ActivateStopReason::UnpayableCost,
                PayStopReason::UnpayableMana => ActivateStopReason::UnpayableMana,
                PayStopReason::Cancelled => ActivateStopReason::Cancelled,
                PayStopReason::WorkLimit => ActivateStopReason::WorkLimit,
                PayStopReason::DefinitionError => ActivateStopReason::DefinitionError,
            };
            Ok(ActivateOutcome::RolledBack(ActivateRolledBack {
                reason,
                state_hash: p.state_hash,
                priority_player: p.priority_player,
            }))
        }
    }
}

/// CR 734.1, 734.2: reverses the activation at `cp`, stores the restored state in `*state` and
/// reports it.
fn reversed<S: ActivateState>(
    state: &mut S,
    mut txn: Transactions<LoyaltyMerge<S>>,
    cp: TxnId,
    reason: ActivateStopReason,
) -> Result<ActivateOutcome, Interrupt> {
    let report = txn.rollback(cp).map_err(txn_error)?;
    *state = txn.into_state().map_err(txn_error)?.inner;
    Ok(ActivateOutcome::RolledBack(ActivateRolledBack {
        reason,
        state_hash: report.state_hash,
        priority_player: report.priority_player,
    }))
}

/// CR 606.6: whether the combined loyalty change `net` can be paid (`None`: it can't be
/// evaluated, so it can't be paid).
fn net_loyalty_payable<H: CostHost>(
    host: &H,
    player: PlayerId,
    source: ObjectId,
    net: Option<i64>,
) -> bool {
    match net {
        None => false,
        Some(n) if n >= 0 => true,
        Some(n) => n
            .checked_neg()
            .is_some_and(|need| host.resource(player, source, CostResource::Loyalty) >= need),
    }
}

/// CR 606.5: the sum of every LOYALTY delta in `items`, recursing into COMPOSITE; `Some(0)` when
/// there is none; `None` if a delta can't be evaluated or the sum overflows.
pub(super) fn loyalty_net<H: CostHost>(
    host: &H,
    player: PlayerId,
    source: ObjectId,
    items: &[CostAST],
) -> Option<i64> {
    items.iter().try_fold(0i64, |acc, item| match item {
        CostAST::Loyalty { delta } => acc.checked_add(host.amount(player, source, delta)?),
        CostAST::Composite { costs } => acc.checked_add(loyalty_net(host, player, source, costs)?),
        _ => Some(acc),
    })
}

/// Whether `node` is or contains a LOYALTY node.
pub(super) fn has_loyalty(node: &CostAST) -> bool {
    match node {
        CostAST::Loyalty { .. } => true,
        CostAST::Composite { costs } => costs.iter().any(has_loyalty),
        _ => false,
    }
}

/// `node` without its LOYALTY parts (recursively); `None` when nothing is left.
fn strip_loyalty(node: &CostAST) -> Option<CostAST> {
    match node {
        CostAST::Loyalty { .. } => None,
        CostAST::Composite { costs } => {
            let rest: Vec<CostAST> = costs.iter().filter_map(strip_loyalty).collect();
            if rest.is_empty() {
                None
            } else {
                Some(CostAST::Composite { costs: rest })
            }
        }
        other => Some(other.clone()),
    }
}

/// CR 606.5: the payment wrapper that makes every LOYALTY item of the locked cost one combined
/// cost. The first item containing a LOYALTY node pays the net change of all of them; the
/// LOYALTY parts of every later item count as already paid. Everything else is delegated.
#[derive(Clone, Debug)]
struct LoyaltyMerge<S> {
    /// The host state.
    inner: S,
    /// The ability's source.
    source: ObjectId,
    /// The combined loyalty change; `None` when it can't be evaluated.
    net: Option<i64>,
    /// Whether the combined change has been paid.
    paid: bool,
}

impl<S> LoyaltyMerge<S> {
    fn new(inner: S, source: ObjectId) -> Self {
        LoyaltyMerge {
            inner,
            source,
            net: Some(0),
            paid: false,
        }
    }
}

impl<S: Transactional> Transactional for LoyaltyMerge<S> {
    fn state_hash(&self) -> Digest {
        self.inner.state_hash()
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.inner.priority_player()
    }

    fn carry_durable(restored: Self, before: &Self, after: &Self) -> Self {
        LoyaltyMerge {
            inner: S::carry_durable(restored.inner, &before.inner, &after.inner),
            source: restored.source,
            net: restored.net,
            paid: restored.paid || (after.paid && !before.paid),
        }
    }
}

impl<S: PayState + CostHost> PayState for LoyaltyMerge<S> {
    fn note_work_limit(&mut self, limit: &crate::choice::WorkLimit) {
        self.inner.note_work_limit(limit);
    }

    fn note_definition_error(&mut self, error: &crate::choice::DefinitionError) {
        self.inner.note_definition_error(error);
    }

    fn mana_pool(&self, player: PlayerId) -> &ManaPool {
        self.inner.mana_pool(player)
    }

    fn mana_pool_mut(&mut self, player: PlayerId) -> &mut ManaPool {
        self.inner.mana_pool_mut(player)
    }

    fn available_mana_abilities(&self, player: PlayerId) -> Vec<(ObjectId, String)> {
        self.inner.available_mana_abilities(player)
    }

    fn activate_mana_ability(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
    ) -> Result<ManaActivation, PayError> {
        self.inner.activate_mana_ability(player, source, ability_id)
    }

    fn mana_output_count(&self, player: PlayerId, source: ObjectId, ability_id: &str) -> usize {
        self.inner.mana_output_count(player, source, ability_id)
    }
    fn last_activation_removed(&self, player: PlayerId) -> Option<Vec<usize>> {
        self.inner.last_activation_removed(player)
    }
    fn activate_mana_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
        output: usize,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        self.inner
            .activate_mana_with_choices(ctx, player, source, ability_id, output)
    }
    fn apply_payment_method_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        stack_object: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<Result<ManaComponent, PayError>, Interrupt> {
        self.inner.apply_payment_method_with_choices(
            ctx,
            player,
            stack_object,
            offer,
            objects,
            remaining,
        )
    }

    fn cost_is_late(&self, player: PlayerId, item: &CostAST) -> bool {
        self.inner.cost_is_late(player, item)
    }

    // The items ahead leave LOYALTY out, so they are the same with and without the merge.
    fn begin_items(&mut self, player: PlayerId, stack_object: ObjectId, items: &[&CostAST]) {
        self.inner.begin_items(player, stack_object, items);
    }

    fn items_ahead(&self) -> Option<&ItemsAhead> {
        self.inner.items_ahead()
    }

    fn set_items_ahead(&mut self, ahead: Option<ItemsAhead>) {
        self.inner.set_items_ahead(ahead);
    }

    fn pool_pays_items(
        &self,
        player: PlayerId,
        stack_object: ObjectId,
        items: &[&CostAST],
    ) -> bool {
        let rest: Vec<CostAST> = items
            .iter()
            .filter_map(|item| strip_loyalty(item))
            .collect();
        let rest: Vec<&CostAST> = rest.iter().collect();
        self.inner.pool_pays_items(player, stack_object, &rest)
    }

    fn pay_cost_item(
        &mut self,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        if !has_loyalty(item) {
            return self.inner.pay_cost_item(player, stack_object, item);
        }
        let saved = self.clone();
        let result = self.pay_merged(player, stack_object, item);
        if result.is_err() {
            *self = saved;
        }
        result
    }

    fn pay_cost_item_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        if has_loyalty(item) {
            let saved = self.clone();
            let paid = match self.pay_net(ctx, player)? {
                Ok(()) => match self.merge_loyalty(player, item) {
                    Ok(Some(rest)) => {
                        self.inner
                            .pay_cost_item_with_choices(ctx, player, stack_object, &rest)?
                    }
                    Ok(None) => Ok(ManaActivation::default()),
                    Err(error) => Err(error),
                },
                Err(error) => Err(error),
            };
            if paid.is_err() {
                *self = saved;
            }
            return Ok(paid);
        }
        self.inner
            .pay_cost_item_with_choices(ctx, player, stack_object, item)
    }
    fn pay_life(&mut self, player: PlayerId, amount: u64) -> Result<(), PayError> {
        self.inner.pay_life(player, amount)
    }

    fn payment_methods(
        &self,
        player: PlayerId,
        stack_object: ObjectId,
        cost: &LockedCost,
    ) -> Vec<PaymentMethodOffer> {
        self.inner.payment_methods(player, stack_object, cost)
    }

    fn apply_payment_method(
        &mut self,
        player: PlayerId,
        stack_object: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<ManaComponent, PayError> {
        self.inner
            .apply_payment_method(player, stack_object, offer, objects, remaining)
    }

    fn record_cast(&mut self, player: PlayerId, stack_object: ObjectId, history: SpellHistory) {
        self.inner.record_cast(player, stack_object, history);
    }

    fn mana_spent_otherwise(&mut self, spent: &[crate::mana::ManaUnit]) {
        self.inner.mana_spent_otherwise(spent);
    }

    fn mana_spent_on_cast(
        &mut self,
        player: PlayerId,
        stack_object: ObjectId,
        spent: &[ManaUnit],
    ) -> Result<(), Interrupt> {
        self.inner.mana_spent_on_cast(player, stack_object, spent)
    }

    fn notes_mana_makers(&self) -> bool {
        self.inner.notes_mana_makers()
    }

    fn queue_cast_triggers(&mut self, player: PlayerId, stack_object: ObjectId) {
        self.inner.queue_cast_triggers(player, stack_object);
    }

    fn purpose(&self, player: PlayerId, stack_object: ObjectId) -> SpendPurpose {
        self.inner.purpose(player, stack_object)
    }
}

impl<S: PayState + CostHost> LoyaltyMerge<S> {
    /// CR 606.4, 606.5, 118.11: pays the combined change once, open to replacements.
    fn pay_net(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
    ) -> Result<Result<(), PayError>, Interrupt> {
        let net = match self.net {
            _ if self.paid => return Ok(Ok(())),
            Some(net) if net > 0 => net,
            // `pay_merged` pays a removal and refuses an unknown amount.
            _ => return Ok(Ok(())),
        };
        let result = self.inner.adjust_resource_with_choices(
            ctx,
            player,
            self.source,
            CostResource::Loyalty,
            net,
        )?;
        self.paid = result.is_ok();
        Ok(result.map_err(|_| PayError::Unpayable))
    }

    /// CR 606.5: pays an item containing LOYALTY: the combined change once, then the rest.
    fn pay_merged(
        &mut self,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        match self.merge_loyalty(player, item)? {
            Some(rest) => self.inner.pay_cost_item(player, stack_object, &rest),
            None => Ok(ManaActivation::default()),
        }
    }

    /// CR 606.5: pays the combined loyalty change unless it is paid, and returns what is left of
    /// `item`.
    fn merge_loyalty(
        &mut self,
        player: PlayerId,
        item: &CostAST,
    ) -> Result<Option<CostAST>, PayError> {
        if !self.paid {
            let net = self.net.ok_or(PayError::Unpayable)?;
            pay_loyalty(&mut self.inner, player, self.source, net)?;
            self.paid = true;
        }
        Ok(strip_loyalty(item))
    }
}

// ---------------------------------------------------------------------------------------------
// Cost nodes
// ---------------------------------------------------------------------------------------------

/// Whether `node` belongs to the SECOND group of CR 601.2h (REQ-DSL-007): random elements
/// (`DISCARD` with `random == Some(true)`, CR 701.9b) or moving objects from a library to a
/// public zone (`EXILE_FROM_ZONE` with zone `LIBRARY`); `COMPOSITE`: true iff any part is. Pure.
#[must_use]
pub fn cost_node_is_late(node: &CostAST) -> bool {
    match node {
        CostAST::Discard { random, .. } => *random == Some(true),
        CostAST::Mill { .. } | CostAST::RollDie { .. } => true,
        CostAST::ExileFromZone { zone, .. } => *zone == Zone::Library,
        CostAST::Composite { costs } => costs.iter().any(cost_node_is_late),
        _ => false,
    }
}

/// Pays ONE non-mana cost node (REQ-DSL-007; CR 601.2h, 118.3). The host's
/// [`PayState::pay_cost_item`] delegates here. Object selection is deterministic: "pick k"
/// takes the `k` lowest ids of [`CostHost::eligible`], the source last if the cost has its own {T}
/// or {Q}. If those leave a later item without its objects, the picks are those of the first
/// assignment that pays everything still ahead (see [`PayState::items_ahead`]; the parts of a
/// `COMPOSITE` always count). Zero amounts are payable and do nothing (CR 118.5, 118.3b).
///
/// # Errors
/// [`PayError::Unpayable`] when the node cannot be paid in full (CR 118.3);
/// [`PayError::Illegal`] for `PAY_MANA` (the calculator folds it into the mana part; it never
/// reaches a payer). On `Err` the state is exactly as before the call (atomic, also for
/// `COMPOSITE`).
pub fn pay_cost_node<S: CostHost + PayState>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    node: &CostAST,
) -> Result<ManaActivation, PayError> {
    let saved = state.clone();
    let (mut own, tracked) = symbols_for(state, source, std::slice::from_ref(node));
    let untouched = own.clone();
    let mut result = pay_node(state, player, source, node, &mut own);
    if result.is_err() && matches!(node, CostAST::Composite { .. }) && saved.items_ahead().is_none()
    {
        // The first picks don't pay all parts; others may.
        *state = saved.clone();
        own = untouched;
        result = assign::pay_composite_assigned(state, player, source, node, &mut own);
    }
    if result.is_err() {
        *state = saved;
    } else if tracked {
        state.set_own_symbols(Some(own));
    }
    result
}

/// The own symbols that count while `source` pays `costs`, and whether the host tracks them. What
/// the host tracks for another source counts too, unless `costs` has symbols of its own: a
/// waterbend cost is paid by the spell or ability, not by the source (CR 701.67a).
fn symbols_for<S: CostHost>(state: &S, source: ObjectId, costs: &[CostAST]) -> (OwnSymbols, bool) {
    let own = OwnSymbols::of(source, costs);
    match state.own_symbols() {
        Some(tracked) if tracked.source == source || !own.is_due() => (tracked.clone(), true),
        _ => (own, false),
    }
}

/// What a cost with a condition on the group does, to what, and to how many objects.
pub(crate) fn group_action(
    cost: &CostAST,
) -> Option<(CostAction, &fineprint_dsl::expr::ObjectSelectorAST, usize)> {
    let (action, selector, count) = match cost {
        CostAST::TapObjects { selector, count } => (CostAction::Tap, selector, count),
        CostAST::Sacrifice { selector, count } => (CostAction::Sacrifice, selector, count),
        CostAST::Discard {
            selector, count, ..
        } => (CostAction::Discard { random: false }, selector, count),
        CostAST::ExileFromZone {
            zone,
            selector,
            count: Some(count),
            ..
        } => (CostAction::Exile { zone: *zone }, selector, count),
        CostAST::RevealMany { selector, count } => (CostAction::Reveal, selector, count),
        CostAST::BeholdMany { selector, count } => {
            (CostAction::Behold { exile: false }, selector, count)
        }
        CostAST::PutManyInLibrary {
            zone,
            selector,
            bottom,
            count,
        } => {
            let (zone, bottom) = (*zone, *bottom);
            (CostAction::PutInLibrary { zone, bottom }, selector, count)
        }
        _ => return None,
    };
    let ValueExpressionAST::Literal(n) = count else {
        return None;
    };
    Some((action, selector, usize::try_from(*n).ok()?))
}

/// The payment of one node, without the restore-on-error wrapper.
pub(super) fn pay_node<S: CostHost + PayState>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    node: &CostAST,
    own: &mut OwnSymbols,
) -> Result<ManaActivation, PayError> {
    let done = ManaActivation::default();
    let planned = assign::planned(state, player, node)?;
    match node {
        CostAST::PayMana { .. } => Err(PayError::Illegal(
            "PAY_MANA is part of the mana cost and is never paid as a cost node".to_owned(),
        )),
        // CR 118.3b, 119.4, 119.8: life.
        CostAST::PayLife { amount } => {
            let a = signed_amount(state, player, source, amount)?;
            if a == 0 {
                return Ok(done);
            }
            if state.resource(player, source, CostResource::Life) < a
                || !state.can_lose_life(player)
            {
                return Err(PayError::Unpayable);
            }
            adjust(state, player, source, CostResource::Life, -a)?;
            Ok(done)
        }
        // CR 107.14, 118.3: energy.
        CostAST::PayEnergy { amount } => {
            let a = signed_amount(state, player, source, amount)?;
            if a == 0 {
                return Ok(done);
            }
            if state.resource(player, source, CostResource::Energy) < a {
                return Err(PayError::Unpayable);
            }
            adjust(state, player, source, CostResource::Energy, -a)?;
            Ok(done)
        }
        // CR 107.5, 701.26a: {T}.
        CostAST::TapSource => source_action(state, player, source, &CostAction::Tap, own),
        // CR 107.6, 701.26b: {Q}.
        CostAST::UntapSource => source_action(state, player, source, &CostAction::Untap, own),
        // CR 701.26a, 118.3 (302.6 does not restrict tapping other objects).
        CostAST::TapObjects { selector, count } => {
            let k = count_amount(state, player, source, count)?;
            let action = CostAction::Tap;
            pick_and_apply(state, player, source, &action, selector, k, planned, own)
        }
        // CR 701.26b, 118.3.
        CostAST::UntapObjects { selector, count } => {
            let k = count_amount(state, player, source, count)?;
            let action = CostAction::Untap;
            pick_and_apply(state, player, source, &action, selector, k, planned, own)
        }
        // CR 701.21a.
        CostAST::Sacrifice { selector, count } => {
            let k = count_amount(state, player, source, count)?;
            pick_and_apply(
                state,
                player,
                source,
                &CostAction::Sacrifice,
                selector,
                k,
                planned,
                own,
            )
        }
        // CR 701.9a-b.
        CostAST::Discard {
            selector,
            count,
            random,
        } => {
            let k = count_amount(state, player, source, count)?;
            let random = *random == Some(true);
            let action = CostAction::Discard { random };
            if !random {
                return pick_and_apply(state, player, source, &action, selector, k, planned, own);
            }
            if k == 0 {
                return Ok(done);
            }
            let eligible = sorted(state.eligible(player, source, &action, Some(selector)));
            if usize_to_u64(eligible.len()) < k {
                return Err(PayError::Unpayable);
            }
            // CR 701.9b: a random discard draws from the state's PRNG.
            let chosen = state.choose_random(player, source, &eligible, k);
            let distinct = sorted(chosen.clone());
            if usize_to_u64(distinct.len()) != k
                || chosen.len() != distinct.len()
                || !distinct.iter().all(|c| eligible.binary_search(c).is_ok())
            {
                return Err(PayError::Unpayable);
            }
            apply(state, player, source, &action, &chosen)
        }
        // CR 701.13a, 118.3: exile a count or a minimum total mana value.
        CostAST::ExileFromZone {
            zone,
            selector,
            count,
            min_total_mv,
        } => {
            let action = CostAction::Exile { zone: *zone };
            let mut paid = match (count, min_total_mv) {
                (Some(c), None) => {
                    let k = count_amount(state, player, source, c)?;
                    pick_and_apply(state, player, source, &action, selector, k, planned, own)?
                }
                (None, Some(mv)) => {
                    let n = count_amount(state, player, source, mv)?;
                    let from = Some(selector);
                    let chosen = if let Some(picked) = planned {
                        picked
                    } else {
                        let enough = |ids: &[ObjectId]| reach_total_mv(state, ids, n).is_ok();
                        let order = candidates(state, player, source, &action, from, own, enough);
                        reach_total_mv(state, &order, n)?
                    };
                    act_on_picked(state, player, source, &action, from, &chosen, own)?
                }
                _ => return Err(PayError::Unpayable),
            };
            // CR 734.1: moving cards from a library is not reversed.
            paid.library_touching |= *zone == Zone::Library;
            Ok(paid)
        }
        // CR 122.1, 118.3: one object with at least `amount` counters of `kind`.
        CostAST::RemoveCounters { from, kind, amount } => {
            let a = count_amount(state, player, source, amount)?;
            if a == 0 {
                return Ok(done);
            }
            let action = CostAction::RemoveCounters {
                kind: kind.clone(),
                amount: a,
            };
            pick_and_apply(state, player, source, &action, from, 1, planned, own)
        }
        // CR 122.1, 601.2h. Choose the full set before removing any counter.
        CostAST::RemoveSelectedCounters {
            from,
            kind,
            amount,
            among,
        } => {
            let n = count_amount(state, player, source, amount)?;
            if n == 0 {
                return Ok(done);
            }
            state.remove_selected_counters(player, source, from, kind.as_deref(), n, *among)
        }
        // CR 118.3, 119.7.
        CostAST::PlayersGainLife { .. } => state.players_gain_life(player, source, node),
        // CR 701.17, 701.68.
        CostAST::Blight { amount } | CostAST::Mill { amount } => {
            let n = count_amount(state, player, source, amount)?;
            if n == 0 {
                return Ok(done);
            }
            if matches!(node, CostAST::Blight { .. }) {
                state.blight_cost(player, source, n)
            } else {
                state.mill_cost(player, source, n)
            }
        }
        // CR 122.1.
        CostAST::PutCounters { on, kind, amount } => {
            let a = count_amount(state, player, source, amount)?;
            if a == 0 {
                return Ok(done);
            }
            let action = CostAction::PutCounters {
                kind: kind.clone(),
                amount: a,
            };
            if super::payer_counters(node).is_some() {
                return state.apply(player, source, &action, &[]);
            }
            pick_and_apply(state, player, source, &action, on, 1, planned, own)
        }
        // CR 400.3: to its owner's hand.
        CostAST::ReturnManyToHand { selector, count } => {
            let k = count_amount(state, player, source, count)?;
            pick_and_apply(
                state,
                player,
                source,
                &CostAction::ReturnToHand,
                selector,
                k,
                planned,
                own,
            )
        }
        CostAST::ExileToGraveyard { selector } => pick_and_apply(
            state,
            player,
            source,
            &CostAction::ExileToGraveyard,
            selector,
            1,
            planned,
            own,
        ),
        CostAST::PutInLibrary {
            zone,
            selector,
            bottom,
        } => {
            let mut paid = pick_and_apply(
                state,
                player,
                source,
                &CostAction::PutInLibrary {
                    zone: *zone,
                    bottom: *bottom,
                },
                selector,
                1,
                planned,
                own,
            )?;
            // CR 734.1. This move survives reversal of a later payment.
            paid.library_touching = true;
            Ok(paid)
        }
        CostAST::ReturnToHand { selector } => pick_and_apply(
            state,
            player,
            source,
            &CostAction::ReturnToHand,
            selector,
            1,
            planned,
            own,
        ),
        // CR 701.20a-b: the card stays where it is.
        CostAST::Behold { selector, exile } => pick_and_apply(
            state,
            player,
            source,
            &CostAction::Behold { exile: *exile },
            selector,
            1,
            planned,
            own,
        ),
        CostAST::BeholdMany { selector, count } => {
            let k = count_amount(state, player, source, count)?;
            let action = CostAction::Behold { exile: false };
            pick_and_apply(state, player, source, &action, selector, k, planned, own)
        }
        // CR 601.2h. The host knows which objects can pay together. The first ones do.
        CostAST::TapPower { selector, least } => {
            let least = signed_amount(state, player, source, least)?;
            let rule = state.pick_rule(player, source, source, node, &|| 0);
            let PickRule::Total { values, .. } = rule else {
                return Err(PayError::Unpayable);
            };
            let useful = values.iter().filter(|(_, power)| *power > 0);
            let total = useful
                .clone()
                .fold(0i64, |sum, (_, n)| sum.saturating_add(*n));
            if total < least {
                return Err(PayError::Unpayable);
            }
            let picked: Vec<_> = useful.map(|(id, _)| *id).collect();
            let from = Some(selector);
            act_on_picked(state, player, source, &CostAction::Tap, from, &picked, own)
        }
        CostAST::Grouped { group, cost } if group.is_total() => {
            let CostAST::ExileFromZone { zone, selector, .. } = cost.as_ref() else {
                return Err(PayError::Unpayable);
            };
            let rule = state.pick_rule(player, source, source, node, &|| 0);
            let PickRule::Total { values, .. } = rule else {
                return Err(PayError::Unpayable);
            };
            let picked: Vec<_> = values
                .iter()
                .filter(|(_, n)| *n > 0)
                .map(|(id, _)| *id)
                .collect();
            let action = CostAction::Exile { zone: *zone };
            act_on_picked(state, player, source, &action, Some(selector), &picked, own)
        }
        // Without a question, none of up to so many is used.
        CostAST::Grouped {
            group: fineprint_dsl::ability::CostGroup::UpTo,
            ..
        } => Ok(done),
        CostAST::Grouped { cost, .. } => {
            let (action, selector, n) = group_action(cost).ok_or(PayError::Unpayable)?;
            let rule = state.pick_rule(player, source, source, node, &|| 0);
            let PickRule::Only(ids) = rule else {
                return Err(PayError::Unpayable);
            };
            let picked = ids.get(..n).ok_or(PayError::Unpayable)?;
            act_on_picked(state, player, source, &action, Some(selector), picked, own)
        }
        CostAST::RevealMany { selector, count } => {
            let required = count_amount(state, player, source, count)?;
            pick_and_apply(
                state,
                player,
                source,
                &CostAction::Reveal,
                selector,
                required,
                planned,
                own,
            )
        }
        shown if super::assign::shown_choice(shown).is_some() => Ok(ManaActivation::default()),
        CostAST::Reveal { selector } => {
            let action = CostAction::Reveal;
            pick_and_apply(state, player, source, &action, selector, 1, planned, own)
        }
        // CR 701.59a-b: exile cards from the graveyard with total mana value n or greater.
        CostAST::CollectEvidence { n } => {
            let n = count_amount(state, player, source, n)?;
            let action = CostAction::Exile {
                zone: Zone::Graveyard,
            };
            let chosen = if let Some(picked) = planned {
                picked
            } else {
                let eligible = sorted(state.eligible(player, source, &action, None));
                reach_total_mv(state, &eligible, n)?
            };
            if chosen.is_empty() {
                return Ok(done);
            }
            apply(state, player, source, &action, &chosen)
        }
        // CR 701.61a: exile three cards from the graveyard or sacrifice a Food.
        CostAST::ExertSource => state.exert_source(player, source),
        CostAST::RevealChoice { store } => state.reveal_kept_choice(source, store),
        CostAST::Detach { object } => pick_and_apply(
            state,
            player,
            source,
            &CostAction::Detach,
            object,
            1,
            planned,
            own,
        ),
        // CR 601.2b. Only the announced branch may enter payment.
        CostAST::PayOneOf { .. } => Err(PayError::Unpayable),
        // Only as part of a group, which picks the graveyard.
        CostAST::PutManyInLibrary { .. } => Err(PayError::Unpayable),
        // CR 706. Always possible. The host rolls it as it pays the real cost.
        CostAST::RollDie { .. } => Ok(done),
        CostAST::Forage => {
            if let Some(picked) = planned {
                let action = foraged(picked.len());
                return act_on_picked(state, player, source, &action, None, &picked, own);
            }
            let action = foraged(3);
            let graveyard = sorted(state.eligible(player, source, &action, None));
            if let Some(three) = graveyard.get(..3) {
                return apply(state, player, source, &action, three);
            }
            let action = CostAction::Sacrifice;
            let enough = |ids: &[ObjectId]| !ids.is_empty();
            let foods = candidates(state, player, source, &action, None, own, enough);
            let food = foods.first().ok_or(PayError::Unpayable)?;
            act_on_picked(state, player, source, &action, None, &[*food], own)
        }
        // CR 701.67a-b.
        CostAST::Waterbend {
            mana,
            creatures_only,
        } => {
            let component = waterbend_component(mana)?;
            let of = (&component, *creatures_only);
            waterbend(state, player, source, of, planned, own)
        }
        // CR 606.4, 606.6.
        CostAST::Loyalty { delta } => {
            let d = state
                .amount(player, source, delta)
                .ok_or(PayError::Unpayable)?;
            pay_loyalty(state, player, source, d)?;
            Ok(done)
        }
        // CR 601.2h, 606.5, 118.3: all or nothing.
        CostAST::Composite { costs } => pay_composite(state, player, source, costs, own),
    }
}

/// The mana of a WATERBEND item.
pub(super) fn waterbend_component(mana: &ManaCostDSL) -> Result<ManaComponent, PayError> {
    CostBasis::from_mana_cost(Some(mana), None, &[], Vec::new())
        .ok()
        .and_then(|b| match b.mana {
            ManaPart::Payable(c) if b.life_payment == 0 => Some(c),
            _ => None,
        })
        .ok_or(PayError::Unpayable)
}

/// One part of a COMPOSITE in payment order.
enum Part {
    /// The combined loyalty change (CR 606.5).
    LoyaltyNet(i64),
    /// A node, its LOYALTY parts removed.
    Node(CostAST),
}

/// CR 601.2h, 606.5: the parts of a COMPOSITE in payment order. Every LOYALTY part (also inside
/// nested COMPOSITE parts) is combined into one net change, paid at the position of the first part
/// containing one; then group 1 in list order, then group 2 in list order.
fn composite_parts<S: CostHost>(
    state: &S,
    player: PlayerId,
    source: ObjectId,
    costs: &[CostAST],
) -> Option<Vec<Part>> {
    let net = loyalty_net(state, player, source, costs)?;
    let first_loyalty = costs.iter().position(has_loyalty);
    let mut first: Vec<Part> = Vec::new();
    let mut late: Vec<Part> = Vec::new();
    for (i, part) in costs.iter().enumerate() {
        if first_loyalty == Some(i) {
            first.push(Part::LoyaltyNet(net));
        }
        if let Some(rest) = strip_loyalty(part) {
            if cost_node_is_late(&rest) {
                late.push(Part::Node(rest));
            } else {
                first.push(Part::Node(rest));
            }
        }
    }
    first.append(&mut late);
    Some(first)
}

/// CR 601.2h, 606.5: pays the [`composite_parts`]. Each part sees the effect of the earlier ones.
fn pay_composite<S: CostHost + PayState>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    costs: &[CostAST],
    own: &mut OwnSymbols,
) -> Result<ManaActivation, PayError> {
    let parts = composite_parts(state, player, source, costs).ok_or(PayError::Unpayable)?;
    let mut done = ManaActivation::default();
    enter_composite(state, costs);
    for part in parts {
        match part {
            Part::LoyaltyNet(d) => pay_loyalty(state, player, source, d)?,
            Part::Node(node) => {
                take_turn(state, &node);
                let paid = pay_node(state, player, source, &node, own)?;
                done.library_touching |= paid.library_touching;
            }
        }
    }
    Ok(done)
}

/// [`pay_composite`] where the payer is asked and replacements apply to every part, as they do to
/// the same item at top level (CR 118.11, 601.2h). All or nothing: unchanged on a payment error.
pub(crate) fn pay_composite_with_choices<S: CostHost + PayState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    player: PlayerId,
    stack_object: ObjectId,
    source: ObjectId,
    costs: &[CostAST],
) -> Result<Result<ManaActivation, PayError>, Interrupt> {
    let Some(parts) = composite_parts(state, player, source, costs) else {
        return Ok(Err(PayError::Unpayable));
    };
    let saved = state.clone();
    // Outside an activation nothing tracks the {T} and {Q} of this COMPOSITE yet.
    let outer = state.own_symbols().cloned();
    let (own, tracked) = symbols_for(state, source, costs);
    if !tracked {
        state.set_own_symbols(Some(own));
    }
    // The parts are ahead by themselves if nothing larger is being paid.
    let alone = state.items_ahead().is_none();
    if alone {
        let whole = CostAST::Composite {
            costs: costs.to_vec(),
        };
        state.begin_items(player, stack_object, &[&whole]);
    } else {
        enter_composite(state, costs);
    }
    let mut done = ManaActivation::default();
    for part in parts {
        let paid = match part {
            // CR 606.4: counters put are open to replacement; a removal is not.
            Part::LoyaltyNet(d) if d > 0 => state
                .adjust_resource_with_choices(ctx, player, source, CostResource::Loyalty, d)?
                .map(|()| ManaActivation::default()),
            Part::LoyaltyNet(d) => {
                pay_loyalty(state, player, source, d).map(|()| ManaActivation::default())
            }
            Part::Node(node) => {
                take_turn(state, &node);
                state.pay_cost_item_with_choices(ctx, player, stack_object, &node)?
            }
        };
        match paid {
            Ok(paid) => done.library_touching |= paid.library_touching,
            Err(error) => {
                *state = saved;
                return Ok(Err(error));
            }
        }
    }
    if !tracked {
        state.set_own_symbols(outer);
    }
    if alone {
        state.set_items_ahead(None);
    }
    Ok(Ok(done))
}

/// CR 606.4, 606.6: adds `d` loyalty counters to the source (a negative `d` removes them, which
/// needs at least `-d` counters).
pub(super) fn pay_loyalty<S: CostHost>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    d: i64,
) -> Result<(), PayError> {
    if d == 0 {
        return Ok(());
    }
    if d < 0 {
        let need = d.checked_neg().ok_or(PayError::Unpayable)?;
        if state.resource(player, source, CostResource::Loyalty) < need {
            return Err(PayError::Unpayable);
        }
    }
    adjust(state, player, source, CostResource::Loyalty, d)
}

/// CR 701.67a-b: the pool pays as much as it can; each generic mana it can't pay is paid by
/// tapping an untapped artifact or creature (lowest ids first, or those `planned` for the rest of
/// the cost). Colored, colorless and snow mana can never be paid by tapping.
fn waterbend<S: CostHost + PayState>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    (component, creatures): (&ManaComponent, bool),
    planned: Option<Vec<ObjectId>>,
    own: &OwnSymbols,
) -> Result<ManaActivation, PayError> {
    let purpose = state.purpose(player, source);
    let mut taps: u64 = 0;
    let tappers = match planned {
        Some(picked) => {
            taps = usize_to_u64(picked.len());
            picked
        }
        None => {
            let tappers = sorted(state.waterbend_tappers(player, creatures));
            own.placed(state, player, &CostAction::Tap, tappers)
        }
    };
    let max_taps = component.generic.min(usize_to_u64(tappers.len()));
    let plan = loop {
        let mut rest = *component;
        rest.generic = component.generic.saturating_sub(taps);
        if let Some(plan) = plan_payment(state.mana_pool(player), &rest, &purpose) {
            break plan;
        }
        if taps >= max_taps {
            return Err(PayError::Unpayable);
        }
        taps = taps.saturating_add(1);
    };
    spend(state.mana_pool_mut(player), &plan);
    let tapped = tappers
        .get(..u64_to_usize(taps)?)
        .ok_or(PayError::Unpayable)?;
    if tapped.is_empty() {
        return Ok(ManaActivation::default());
    }
    apply(state, player, source, &CostAction::Tap, tapped)
}

/// CR 118.3, 701.13a, 701.59a-b: takes objects of `order` one by one until the summed mana value
/// reaches `n`; unpayable if the whole list sums below `n`.
fn reach_total_mv<S: CostHost>(
    state: &S,
    order: &[ObjectId],
    n: u64,
) -> Result<Vec<ObjectId>, PayError> {
    let mut chosen = Vec::new();
    let mut total: u64 = 0;
    for &object in order {
        if total >= n {
            break;
        }
        total = total.saturating_add(state.mana_value(object));
        chosen.push(object);
    }
    if total < n {
        return Err(PayError::Unpayable);
    }
    Ok(chosen)
}

/// CR 107.5, 107.6, 701.26a-b: {T} / {Q} on the source itself. Nothing is left to do if it was
/// paid early.
pub(super) fn source_action<S: CostHost>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    action: &CostAction,
    own: &mut OwnSymbols,
) -> Result<ManaActivation, PayError> {
    if own.skip(action) {
        return Ok(ManaActivation::default());
    }
    if !symbol_payable(state, player, source, action) {
        return Err(PayError::Unpayable);
    }
    let done = apply(state, player, source, action, &[source])?;
    own.paid(action);
    Ok(done)
}

/// CR 107.5, 107.6, 118.3: whether `source` can be tapped or untapped for its own symbol now.
fn symbol_payable<S: CostHost>(
    state: &S,
    player: PlayerId,
    source: ObjectId,
    symbol: &CostAction,
) -> bool {
    state
        .eligible(player, source, symbol, None)
        .contains(&source)
}

/// The objects a pick finds now, ascending. A sacrifice without a selector is that of a Food
/// (CR 701.61a).
fn listed<S: CostHost>(
    state: &S,
    player: PlayerId,
    source: ObjectId,
    action: &CostAction,
    selector: Option<&ObjectSelectorAST>,
) -> Vec<ObjectId> {
    sorted(match (action, selector) {
        (CostAction::Sacrifice, None) => state.foods(player),
        _ => state.eligible(player, source, action, selector),
    })
}

/// The candidates of a pick in the order in which defaults and automatic payment take them: the
/// one rule for offers, previews and payment, also inside COMPOSITE (CR 601.2h, 118.3).
///
/// Ascending ids, the source where [`OwnSymbols::place`] puts it. While an own {T} or {Q} is
/// unpaid, a pick that moves permanents lists it only if all its unpaid symbols can be paid now
/// and it fits the pick once they are, which one scratch copy finds out. If the others are
/// `enough`, it is left out unchecked: the pick would not get to it.
pub(super) fn candidates<S: CostHost + Clone>(
    state: &S,
    player: PlayerId,
    source: ObjectId,
    action: &CostAction,
    selector: Option<&ObjectSelectorAST>,
    own: &OwnSymbols,
    enough: impl FnOnce(&[ObjectId]) -> bool,
) -> Vec<ObjectId> {
    let mut ids = listed(state, player, source, action, selector);
    let payable = |symbol: &CostAction| symbol_payable(state, player, own.source, symbol);
    if own.place(action, payable) != Place::OnceSymbolsArePaid {
        return own.placed(state, player, action, ids);
    }
    ids.retain(|id| *id != own.source);
    if enough(&ids) {
        return ids;
    }
    let mut scratch = state.clone();
    scratch.act_at_once();
    let paid = own.due.iter().all(|symbol| {
        symbol_payable(&scratch, player, own.source, symbol)
            && apply(&mut scratch, player, own.source, symbol, &[own.source]).is_ok()
    });
    if paid && listed(&scratch, player, source, action, selector).contains(&own.source) {
        ids.push(own.source);
    }
    ids
}

/// [`candidates`] for a host that asks the payer itself, with the symbols it tracks.
pub(crate) fn cost_candidates<S: CostHost + Clone>(
    state: &S,
    player: PlayerId,
    source: ObjectId,
    action: &CostAction,
    selector: &ObjectSelectorAST,
) -> Vec<ObjectId> {
    let (own, _) = symbols_for(state, source, &[]);
    // The payer may choose the source although other objects are enough.
    let from = Some(selector);
    candidates(state, player, source, action, from, &own, |_| false)
}

/// Whether `action` can still be performed on all of `objects`, which a pick with `selector` found
/// (`None`: a Food) before the source's own symbols were paid. {T} and {Q} are always those of the
/// source.
pub(crate) fn still_payable<S: CostHost>(
    state: &S,
    player: PlayerId,
    source: ObjectId,
    action: &CostAction,
    selector: Option<&ObjectSelectorAST>,
    objects: &[ObjectId],
) -> bool {
    let selector = selector.filter(|_| moves(action));
    let now = listed(state, player, source, action, selector);
    objects.iter().all(|id| now.contains(id))
}

/// CR 118.3: performs `action` on the first `k` [`candidates`]; unpayable if there are fewer.
/// `planned`: on these instead, which leave the rest of the cost payable.
#[allow(
    clippy::too_many_arguments,
    reason = "the parts of one cost item and of its payment"
)]
fn pick_and_apply<S: CostHost + Clone>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    action: &CostAction,
    selector: &ObjectSelectorAST,
    k: u64,
    planned: Option<Vec<ObjectId>>,
    own: &mut OwnSymbols,
) -> Result<ManaActivation, PayError> {
    if k == 0 {
        return Ok(ManaActivation::default());
    }
    let from = Some(selector);
    if let Some(picked) = planned {
        return act_on_picked(state, player, source, action, from, &picked, own);
    }
    let k = u64_to_usize(k)?;
    let enough = |ids: &[ObjectId]| ids.len() >= k;
    let order = candidates(state, player, source, action, from, own, enough);
    let chosen = order.get(..k).ok_or(PayError::Unpayable)?;
    act_on_picked(state, player, source, action, from, chosen, own)
}

/// Performs `action` on the picked objects. If the source is among them and moves, its unpaid own
/// symbols are paid immediately before (CR 601.2h), and what was picked must still be there.
pub(super) fn act_on_picked<S: CostHost>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    action: &CostAction,
    selector: Option<&ObjectSelectorAST>,
    chosen: &[ObjectId],
    own: &mut OwnSymbols,
) -> Result<ManaActivation, PayError> {
    if chosen.is_empty() {
        return Ok(ManaActivation::default());
    }
    let symbols = own.pay_early(action, chosen);
    for (symbol, itself) in &symbols {
        // `candidates` found that they can be paid.
        apply(state, player, own.source, symbol, itself)?;
    }
    if !symbols.is_empty()
        && !state.defers_actions()
        && !still_payable(state, player, source, action, selector, chosen)
    {
        return Err(PayError::Unpayable);
    }
    apply(state, player, source, action, chosen)
}

/// [`CostHost::apply`], every host error made [`PayError::Unpayable`].
pub(super) fn apply<S: CostHost>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    action: &CostAction,
    objects: &[ObjectId],
) -> Result<ManaActivation, PayError> {
    state
        .apply(player, source, action, objects)
        .map_err(|_| PayError::Unpayable)
}

/// [`CostHost::adjust_resource`], every host error made [`PayError::Unpayable`].
fn adjust<S: CostHost>(
    state: &mut S,
    player: PlayerId,
    source: ObjectId,
    res: CostResource,
    delta: i64,
) -> Result<(), PayError> {
    state
        .adjust_resource(player, source, res, delta)
        .map_err(|_| PayError::Unpayable)
}

/// A non-negative amount as `i64`; `None` or negative is unpayable.
pub(super) fn signed_amount<S: CostHost>(
    state: &S,
    player: PlayerId,
    source: ObjectId,
    expr: &ValueExpressionAST,
) -> Result<i64, PayError> {
    if let ValueExpressionAST::Literal(a) = expr {
        return if *a >= 0 {
            Ok(*a)
        } else {
            Err(PayError::Unpayable)
        };
    }
    match state.amount(player, source, expr) {
        Some(a) if a >= 0 => Ok(a),
        _ => Err(PayError::Unpayable),
    }
}

/// A non-negative amount as `u64`; `None` or negative is unpayable.
pub(super) fn count_amount<S: CostHost>(
    state: &S,
    player: PlayerId,
    source: ObjectId,
    expr: &ValueExpressionAST,
) -> Result<u64, PayError> {
    signed_amount(state, player, source, expr)
        .and_then(|a| u64::try_from(a).map_err(|_| PayError::Unpayable))
}

/// Ascending, without duplicates (R3: a stable order, whatever the host returned).
pub(super) fn sorted(mut ids: Vec<ObjectId>) -> Vec<ObjectId> {
    ids.sort();
    ids.dedup();
    ids
}

fn usize_to_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn u64_to_usize(n: u64) -> Result<usize, PayError> {
    usize::try_from(n).map_err(|_| PayError::Unpayable)
}

fn procedure_error(text: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(text))
}

fn txn_error(e: TxnError) -> Interrupt {
    procedure_error(format!("transaction error: {e}"))
}
