// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Steps 7-9 of casting a spell: the mana-ability window, paying the locked total cost and the
//! commit (REQ-CAST-001, REQ-CORE-005; CR 601.2g-601.2i, 605, 118.3, 734).
//!
//! # The procedure
//!
//! [`pay_total_cost`] is a deterministic, suspendable procedure written against the narrow,
//! card-agnostic host seam [`PayState`] (R4). The caller owns the checkpoint of the whole cast
//! (taken before announce, CR 734) and passes its [`TxnId`]; it must be the innermost open
//! transaction. The procedure always closes it: committed when the spell becomes cast, rolled
//! back otherwise (`announce` commits its own checkpoint on success, so the whole-cast
//! checkpoint has to come from the caller; see `docs/DECISIONS.md`, "#54 FP-052").
//!
//! 1. **Step 7, mana-ability window** (CR 601.2g, 605.3a, 117.1d; contract CR-015): if the
//!    locked mana part is payable and not `{0}`, or it is `{0}` but a waterbend item asks for mana
//!    (CR 701.67a) and a mana ability is available, the player is asked `PAY_MANA_AND_COSTS` one or
//!    more times: each request lists the mana abilities that can be activated now, the
//!    payment-method offers and whether an auto-pay plan exists, all computed on a state in which
//!    the activations of the earlier answers of this window have been applied. An answer in which
//!    at least one listed ability is actually activated (available at that moment, not already
//!    in progress, accepted by the host; tried in the listed order, CR 605.3c) is followed by a
//!    new request; its payment methods and its auto-pay flag are discarded. The window ends with
//!    the first answer that is auto-pay, lists no ability, or lists abilities none of which was
//!    activated; that answer's payment methods are used. For a selectable output, a numeric
//!    choice precedes that activation (CR-026). At most 256 payment rounds are asked: the
//!    256th lists no ability, so it ends the window. `CANCEL_AND_ROLLBACK` reverses the cast
//!    (CR 734.1): in the first request it is an exact rollback; in a later request (contract
//!    CR-017) the abilities listed by the earlier answers are first activated for real, as when
//!    the window ends, and then the cast is reversed, so the durable (library-touching and
//!    dependent) activations stay, exactly as in a reversal at step 8 (SRS 2.5(b)). An
//!    unpayable mana part (CR 118.6) makes the attempt illegal without an ask. Nothing in the
//!    real state changes while the window is open: the rounds are simulated on a scratch copy of the state, and
//!    when the window has ended the concatenation of every listed ability is activated for real,
//!    in order, without the stack (CR 605.3b, 605.4a, 405.6c), exactly as if one answer had
//!    listed them all. Activating mana abilities is optional (CR 118.3c): an activation that is
//!    not available at its turn, or that the host refuses, is simply not activated.
//! 2. **Step 8, payment** (CR 601.2h): the chosen payment methods are applied to the mana still
//!    to pay (they never change the locked cost, CR 702.51b, 702.126b). Then the first pass pays
//!    every cost that is not late ([`PayState::cost_is_late`] false): the mana from the pool
//!    ([`plan_payment`], [`spend`], CR 118.3a), the LifePaid life (CR 118.3b) and the other
//!    items in the locked order; then the second pass pays the late items in the locked order.
//!    Partial payment is never allowed: the mana plan is computed and the life paid (an atomic
//!    host call) before any mana is spent, and any failure rolls the whole cast back.
//! 3. **Step 9, commit** (CR 601.2i): the spell history is recorded ([`PayState::record_cast`]),
//!    the cast triggers go to the waiting queue ([`PayState::queue_cast_triggers`]; they are put
//!    on the stack the next time a player would receive priority, CR 603.3), and the cast
//!    checkpoint is committed.
//!
//! # Reversal and durable sub-transactions (CR 734.1)
//!
//! Each mana-ability activation and each non-mana cost item is paid inside its own nested
//! checkpoint. If the host reports it as library-touching ([`ManaActivation::library_touching`]:
//! it, or a triggered mana ability it caused, moved cards to a library, moved cards from a
//! library to a zone other than the stack, shuffled a library or revealed library cards), the
//! nested checkpoint is committed durably and survives the rollback of the cast (CR 734.1, last
//! sentence). Otherwise it is committed normally and is reversed with the cast: CR 734.1 lets
//! each player reverse the legal mana abilities they activated, and the engine's default is to
//! reverse them (SRS 2.5).
//!
//! **Dependent activations.** CR 734.1 forbids reversing an activation whose mana (or the mana of
//! the triggered mana abilities it caused) was spent on another mana ability that is not
//! reversed. Before the real activations, the procedure runs them once on a scratch copy of the
//! state and follows each unit of the paying player's pool: when a durable activation consumed a
//! unit produced by an earlier activation, the earlier activation is committed durably too
//! (transitively). The probe covers the whole concatenated list of the window, so a dependency
//! across two answers of the window is followed too. Which pool units an activation removed comes
//! from the host ([`PayState::last_activation_removed`], contract CR-016); a host that does not
//! report it (or reports an invalid list) gets the documented inference fallback: the removed
//! units are the multiset difference of the pool before and after, each credited to the earliest
//! equal unit (the lowest-index tie-break of [`plan_payment`]). Units equal in every field cannot
//! be told apart otherwise, so the fallback is sound only for the hosts described on
//! [`PayState::activate_mana_ability`].
//!
//! **No re-activation before resolution** (CR 605.3c). A mana ability is offered in a request
//! only if it is in [`PayState::available_mana_abilities`] on the window's state at that request,
//! and it is activated only if it is available at the moment of its activation (in the
//! simulation and again on the real state). The procedure keeps the set of activations it has
//! begun and not yet finished: beginning one that is already in progress is refused with
//! [`PayError::Illegal`]. Activations resolve immediately (CR 605.3b), so the set holds at most
//! one activation at a time.
//!
//! # Spell-history conventions
//!
//! `costs_paid` gets, after the entries of the caller's base history and in payment order:
//! `"method.<label>"` for each payment method used, `"mana"` for the mana part, `"life"` for
//! LifePaid life, then each non-mana item's DSL node name in lowercase (for example
//! `"tap_source"`). `mana_spent` adds one per spent unit under the key `(type, source kind)`:
//! the type is `"white"`, `"blue"`, `"black"`, `"red"`, `"green"` or `"colorless"`
//! ([`ManaType::as_str`](crate::mana::ManaType::as_str)), the source kind `"snow"` or
//! `"nonsnow"` ([`ManaUnit::source_kind`]).
//!
//! # Determinism and replay
//!
//! Only `Vec`, `BTreeMap` and `BTreeSet`; each request id comes from
//! [`ChoiceContext::next_request_id`]; nothing in the real state changes before the window has
//! ended (its rounds run on a scratch copy), so a suspended run leaves the transaction stack and
//! the state untouched and a [`ChoiceSession`](crate::choice::ChoiceSession) replay of the same
//! answers reaches the same final state (R3).

use std::collections::BTreeSet;

use fineprint_base::hash::Digest;
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::CostAST;

use super::assign::{ItemsAhead, take_turn};
use super::cost::{LockedCost, ManaComponent, ManaPart};
use crate::choice::{
    AllowedValues, ChoiceContext, ChoiceError, ChoiceOptions, ChoicePayload, ChoiceReason,
    ChoiceResponse, ChoiceType, ChoiceValue, Interrupt, PendingChoiceRequest, ValidatorContract,
    ValidatorRule,
};
use crate::keywords::waterbend_portion;
use crate::mana::{
    ManaPool, ManaRider, ManaSource, ManaUnit, PaymentMethodOffer, SpendPurpose, output_max,
    plan_payment, spend,
};
use crate::memory::SpellHistory;
use crate::txn::{Transactions, TxnError, TxnId};

/// Why a host call of the payment procedure failed (REQ-CAST-001).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PayError {
    /// The cost cannot be paid (CR 118.3).
    Unpayable,
    /// The action is not allowed now (for example a mana ability activated again before it
    /// resolved, CR 605.3c).
    Illegal(String),
}

/// What one mana-ability activation or one paid cost item did (REQ-CAST-001, CR 734.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ManaActivation {
    /// Whether it, or a triggered mana ability it caused, moved cards to a library, moved cards
    /// from a library to a zone other than the stack, shuffled a library or revealed library
    /// cards: such an action is not reversed with the cast (CR 734.1).
    pub library_touching: bool,
}

/// The host seam of the payment procedure (REQ-CAST-001, REQ-DSL-013): the state facts and
/// operations only the game state knows. It is card-agnostic: the procedure never branches on a
/// card id or name (R4).
pub trait PayState: crate::txn::Transactional {
    /// A payment exceeded `limit`, so the action was reversed (CR 734.1). Called on the restored
    /// state, which a live match reports it from.
    fn note_work_limit(&mut self, _limit: &crate::choice::WorkLimit) {}

    /// The definition of a cost can't be carried out, so the action was reversed (CR 734.1).
    /// Called on the restored state, like [`PayState::note_work_limit`].
    fn note_definition_error(&mut self, _error: &crate::choice::DefinitionError) {}

    /// `player`'s mana pool (CR 106.4).
    fn mana_pool(&self, player: PlayerId) -> &ManaPool;

    /// `player`'s mana pool, mutably.
    fn mana_pool_mut(&mut self, player: PlayerId) -> &mut ManaPool;

    /// The mana abilities `player` can activate now, as `(source, ability id)`, ascending
    /// (CR 605.3a).
    fn available_mana_abilities(&self, player: PlayerId) -> Vec<(ObjectId, String)>;

    /// Activates a mana ability (CR 605.3): pays its cost, adds its mana to the pool and
    /// immediately resolves every triggered mana ability it caused (CR 605.3b, 605.4a, 405.6c).
    ///
    /// **Host requirement (CR 734.1, contract CR-016).** The procedure must know which pool
    /// units an activation removed, to keep an activation whose mana a durable activation spent.
    /// Without [`PayState::last_activation_removed`] it infers the removal from the pool before
    /// and after the call: the removed units are the multiset difference, each credited to the
    /// earliest equal unit, the survivors keep their order and the added units come after them.
    /// That inference is sound exactly when (1) the host removes, among equal units, the
    /// lowest-index one (the tie-break of [`plan_payment`]) and (2) the activation does not both
    /// remove a unit and add an equal one. A host that removes, among equal units, other than the
    /// lowest-index one, or whose activation both removes a unit and adds an equal one, MUST
    /// override [`PayState::last_activation_removed`].
    ///
    /// # Errors
    /// [`PayError`] if it cannot be activated; the state must then be unchanged (the procedure
    /// rolls its nested checkpoint back anyway).
    fn activate_mana_ability(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
    ) -> Result<ManaActivation, PayError>;

    /// Preview entries in stable rank order for [`crate::mana::preview_auto_tap_on`]
    /// (CR-026). The default previews only the current pool.
    fn mana_sources(&self, _player: PlayerId) -> Vec<ManaSource> {
        Vec::new()
    }

    /// Whether activating this mana ability uses up its source, as a sacrifice does (CR-084;
    /// CR 118.3). [`crate::mana::preview_auto_tap_on`] uses no later entry of that source with
    /// it, so [`PayState::mana_sources`] lists it after the entries it can follow.
    fn mana_ability_uses_up_source(
        &self,
        _player: PlayerId,
        _source: ObjectId,
        _ability_id: &str,
    ) -> bool {
        false
    }

    /// Number of selectable outputs now, in [`ManaSource::outputs`] order (CR-026).
    /// Zero or a last index outside the numeric choice domain means unavailable.
    fn mana_output_count(&self, _player: PlayerId, _source: ObjectId, _ability_id: &str) -> usize {
        1
    }

    /// What each selectable output makes, in the order of the indices (`W`, `WU`). With a label
    /// for every output the payment asks CHOOSE_MODES with them, otherwise for the index as a
    /// number.
    fn mana_output_labels(
        &self,
        _player: PlayerId,
        _source: ObjectId,
        _ability_id: &str,
    ) -> Vec<String> {
        Vec::new()
    }

    /// Activates the selected alternative (CR-026) under the same activation and removal
    /// contracts as [`PayState::activate_mana_ability`]. Hosts with selectable alternatives
    /// override this and [`PayState::mana_output_count`].
    ///
    /// # Errors
    /// Returns [`PayError`] without mutation for an unavailable output or failed activation.
    fn activate_mana_ability_with_output(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
        output: usize,
    ) -> Result<ManaActivation, PayError> {
        if output != 0 {
            return Err(PayError::Unpayable);
        }
        self.activate_mana_ability(player, source, ability_id)
    }

    /// Activates the selected output and permits replacement decisions (CR-057).
    ///
    /// # Errors
    /// Propagates a pending or invalid choice. A declined activation returns a payment error.
    fn activate_mana_with_choices(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
        output: usize,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        Ok(self.activate_mana_ability_with_output(player, source, ability_id, output))
    }

    /// Which units of `player`'s mana pool the last successful
    /// [`activate_mana_ability`](PayState::activate_mana_ability) call removed (CR 734.1,
    /// REQ-CORE-005, contract CR-016): its cost payment and the triggered mana abilities it
    /// caused, together, as indices into the pool as it was immediately BEFORE the call, strictly
    /// ascending, without duplicates. The units that were not removed keep their relative order
    /// and the units the call added come after them, in the order added. A unit the call removed
    /// and an equal unit the call added are reported as removed and added respectively (the pool
    /// may be identical before and after).
    ///
    /// The value is transient bookkeeping of the last call: it must not enter the state hash or
    /// any canonical encoding, it must survive `Clone`, and the procedure reads it only directly
    /// after a successful call on the same value (the scratch copy of the dependent-activation
    /// probe). `None` (the default) means the host does not report; the procedure then infers the
    /// removal as described on [`activate_mana_ability`](PayState::activate_mana_ability). A
    /// report is used only when it is valid (every index below the pool length before the call,
    /// strictly ascending, and no more units surviving than the pool holds after the call);
    /// otherwise the inference is used.
    fn last_activation_removed(&self, _player: PlayerId) -> Option<Vec<usize>> {
        None
    }

    /// Whether `item` involves random elements or moves objects from the library to a public
    /// zone, so it is paid in the second pass of CR 601.2h.
    fn cost_is_late(&self, player: PlayerId, item: &CostAST) -> bool;

    /// Whether `item` is a sacrifice for which the permanent was chosen when the costs were
    /// announced (CR 601.2b). The engine, not the player, puts it in the order of payment, so what
    /// can be done with that permanent first is done first. The default is `false`.
    fn sacrifices_announced(&self, _item: &CostAST) -> bool {
        false
    }

    /// Pays one non-mana cost item of the spell `stack_object` (CR 601.2h).
    ///
    /// # Errors
    /// [`PayError::Unpayable`] if it cannot be paid (CR 118.3); the state must then be
    /// unchanged (the procedure rolls its nested checkpoint back anyway).
    fn pay_cost_item(
        &mut self,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError>;

    /// Pays an item that may require the player to select objects after mana
    /// abilities have resolved. The default keeps deterministic selection.
    ///
    /// # Errors
    /// Propagates choice interrupts and reports an unpayable item to the caller.
    fn pay_cost_item_with_choices(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        Ok(self.pay_cost_item(player, stack_object, item))
    }

    /// The payment of `items` begins, in this order (CR 601.2h). A host that looks ahead keeps
    /// them as an [`ItemsAhead`], so that no pick for one item takes what a later one needs. The
    /// default keeps nothing.
    fn begin_items(&mut self, _player: PlayerId, _stack_object: ObjectId, _items: &[&CostAST]) {}

    /// What [`PayState::begin_items`] or [`PayState::set_items_ahead`] stored. Never encoded or
    /// hashed.
    fn items_ahead(&self) -> Option<&ItemsAhead> {
        None
    }

    /// Stores what is ahead now; `None` when the payment is over. A host that doesn't look ahead
    /// ignores it.
    fn set_items_ahead(&mut self, _ahead: Option<ItemsAhead>) {}

    /// Whether the pool as it is now, and the permanents that can be tapped, pay the WATERBEND
    /// items among `items` (CR 701.67a), which are in payment order. A host that looks ahead
    /// answers for all of `items` together: what waterbend taps can be needed for another item.
    fn pool_pays_items(
        &self,
        player: PlayerId,
        stack_object: ObjectId,
        items: &[&CostAST],
    ) -> bool {
        let mut scratch = self.clone();
        items
            .iter()
            .filter(|item| !waterbend_mana(std::slice::from_ref(**item)).is_zero())
            .all(|item| scratch.pay_cost_item(player, stack_object, item).is_ok())
    }

    /// Pays `amount` life (CR 118.3b, the LifePaid life of the locked cost).
    ///
    /// # Errors
    /// [`PayError`] if the player cannot pay it; the state must then be unchanged.
    fn pay_life(&mut self, player: PlayerId, amount: u64) -> Result<(), PayError>;

    /// The payment-method offers for the spell (the payment-method modifier hook, SRS 7.1 step
    /// 8). Empty when there is none.
    fn payment_methods(
        &self,
        player: PlayerId,
        stack_object: ObjectId,
        cost: &LockedCost,
    ) -> Vec<PaymentMethodOffer>;

    /// Applies a payment method with the chosen `objects` (tapping or exiling them) and returns
    /// the mana still to pay. The procedure clamps the result to `remaining`, component-wise.
    ///
    /// # Errors
    /// [`PayError`] if the method cannot be used so; the cast is then rolled back.
    fn apply_payment_method(
        &mut self,
        player: PlayerId,
        stack_object: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<ManaComponent, PayError>;

    /// Applies a payment method and permits replacement decisions (CR-057).
    ///
    /// # Errors
    /// Propagates a pending or invalid choice. A failed method returns a payment error.
    fn apply_payment_method_with_choices(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        stack_object: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<Result<ManaComponent, PayError>, Interrupt> {
        Ok(self.apply_payment_method(player, stack_object, offer, objects, remaining))
    }

    /// CR 601.2i: the spell becomes cast; records `history` in its Memory (SRS 2.6).
    fn record_cast(&mut self, player: PlayerId, stack_object: ObjectId, history: SpellHistory);

    /// Notes the mana spent on a cost that is not one of a spell or an activated ability.
    fn mana_spent_otherwise(&mut self, _spent: &[crate::mana::ManaUnit]) {}

    /// CR 106.6a, 601.2h. Apply effects carried by the actual spent
    /// units after all costs succeed and before detecting cast triggers.
    /// A state without such effects needs no extra work.
    ///
    /// # Errors
    /// Propagates the host's interruption before the transaction commits.
    fn mana_spent_on_cast(
        &mut self,
        _player: PlayerId,
        _stack_object: ObjectId,
        _spent: &[ManaUnit],
    ) -> Result<(), Interrupt> {
        Ok(())
    }

    /// CR 601.2b, 601.2h. What the players choose for the spell itself as it is cast. Every other cost
    /// has been paid.
    ///
    /// # Errors
    /// Propagates the host's interruption before the transaction commits.
    fn choose_at_cast(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        _player: PlayerId,
        _stack_object: ObjectId,
    ) -> Result<(), Interrupt> {
        Ok(())
    }

    /// Whether a card asks which permanent made the mana spent on a spell.
    fn notes_mana_makers(&self) -> bool {
        false
    }

    /// CR 601.2i, 603.3: puts the abilities that trigger on the cast or on the spell being put
    /// onto the stack into the waiting queue (not onto the stack).
    fn queue_cast_triggers(&mut self, player: PlayerId, stack_object: ObjectId);

    /// The tags describing what the mana is spent on (CR 106.6).
    fn purpose(&self, player: PlayerId, stack_object: ObjectId) -> SpendPurpose;
}

/// Why the payment stopped and the cast was reversed (REQ-CAST-001).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PayStopReason {
    /// The locked cost's mana part is unpayable (`ManaPart::Unpayable`, CR 118.6). Only that
    /// case: attempting to pay it is illegal and nothing is asked.
    UnpayableCost,
    /// The cost could not be paid in full at step 8 (CR 601.2h, 118.3, 734.1): the pool, after
    /// the mana abilities and payment methods, can't pay the mana part; the LifePaid life can't
    /// be paid (CR 118.3b); a non-mana item can't be paid; or a payment method the host refused
    /// could not be completed.
    UnpayableMana,
    /// The player cancelled the cast (`CANCEL_AND_ROLLBACK`, CR 734.1). A cancel after an
    /// activating round of the window keeps the durable activations (contract CR-017).
    Cancelled,
    /// A payment exceeded a work limit of the engine (contract CR-094). The host gets it through
    /// [`PayState::note_work_limit`].
    WorkLimit,
    /// The definition of a cost can't be carried out (contract CR-104). The host gets the error
    /// through [`PayState::note_definition_error`].
    DefinitionError,
}

/// A cast reversed by the payment procedure (CR 734.1, 734.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayRolledBack {
    /// Why.
    pub reason: PayStopReason,
    /// The state hash after the rollback: the checkpoint's, with the durable sub-transactions
    /// carried over.
    pub state_hash: Digest,
    /// The player with priority after the rollback: the one at the checkpoint (CR 734.2).
    pub priority_player: Option<PlayerId>,
}

/// The result of [`pay_total_cost`] (REQ-CAST-001).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PayOutcome {
    /// The cost was paid and the spell became cast (CR 601.2i).
    Committed {
        /// The mana units spent, in pool order.
        spent: Vec<ManaUnit>,
        /// One rider list per spent unit, parallel to `spent` (CR 106.6, 106.6a); the host
        /// applies them.
        riders_fired: Vec<Vec<ManaRider>>,
    },
    /// The cost could not be paid; the cast was reversed (CR 601.2h, 734.1).
    RolledBack(PayRolledBack),
    /// The player cancelled; the cast was reversed (CR 734.1). The state hash is the
    /// checkpoint's with the durable activations of the earlier rounds of the window carried
    /// over (contract CR-017); a cancel in the first request restores the checkpoint exactly.
    Cancelled(PayRolledBack),
}

/// The CR 605.3c guard: the activations begun and not yet finished in this procedure run.
#[derive(Debug, Default)]
pub(crate) struct ActivationGuard {
    in_progress: BTreeSet<(ObjectId, String)>,
}

impl ActivationGuard {
    /// CR 605.3c: begins an activation; refused if the same ability is already in progress.
    pub(crate) fn begin(&mut self, source: ObjectId, ability_id: &str) -> Result<(), PayError> {
        if self.in_progress.insert((source, ability_id.to_owned())) {
            Ok(())
        } else {
            Err(PayError::Illegal(format!(
                "the mana ability {ability_id:?} of object {} is already being activated (CR 605.3c)",
                source.get()
            )))
        }
    }

    /// The activation resolved (or failed): it may be activated again.
    pub(crate) fn finish(&mut self, source: ObjectId, ability_id: &str) {
        self.in_progress.remove(&(source, ability_id.to_owned()));
    }
}

/// What the answer that ended the step-7 window chose: the payment methods, as
/// `(offer index, objects)`.
struct Answer {
    methods: Vec<(u32, Vec<ObjectId>)>,
}

/// The most `PAY_MANA_AND_COSTS` requests of one step-7 window (contract CR-015): the last one
/// lists no mana ability, so it ends the window.
const MAX_WINDOW_REQUESTS: usize = 256;

/// Runs steps 7-9 of casting a spell (REQ-CAST-001, REQ-CORE-005; CR 601.2g-601.2i, 605, 734):
/// the mana-ability window, the payment of `locked` and the commit, as described on the module.
///
/// `cast_checkpoint` must be the innermost open transaction of `txn` (the checkpoint the caller
/// took before announcing the spell `stack_object`). On return with `Ok`, it is closed:
/// committed for [`PayOutcome::Committed`], rolled back for [`PayOutcome::RolledBack`] and
/// [`PayOutcome::Cancelled`] (the state hash is then the checkpoint's, with the durable
/// sub-transactions carried over, and the priority player is kept, CR 734.1, 734.2).
/// `base_history` is the spell history so far (additional costs, X, face); the payment adds the
/// costs paid and the mana spent.
///
/// Stop reasons: an unpayable mana part (CR 118.6) rolls back with
/// [`PayStopReason::UnpayableCost`]; every other failure to pay the cost in full at step 8
/// (mana, LifePaid life, a non-mana item, or a refused payment method; CR 601.2h, 118.3, 734.1)
/// rolls the whole cast back with [`PayStopReason::UnpayableMana`].
///
/// # Errors
/// [`Interrupt::Pending`] when the player must decide (propagate it; nothing has changed), and
/// [`Interrupt::Error`] for a precondition or protocol error: `cast_checkpoint` is not the
/// innermost open transaction (nothing has changed), or an answer of the wrong shape.
#[allow(
    clippy::too_many_arguments,
    reason = "the pinned public API (REQ-CAST-001, issue #54)"
)]
pub fn pay_total_cost<S: PayState>(
    txn: &mut Transactions<S>,
    cast_checkpoint: TxnId,
    ctx: &mut ChoiceContext<'_>,
    player: PlayerId,
    stack_object: ObjectId,
    locked: &LockedCost,
    base_history: SpellHistory,
) -> Result<PayOutcome, Interrupt> {
    pay_locked(
        txn,
        cast_checkpoint,
        ctx,
        player,
        stack_object,
        locked,
        PaymentUse::Announcement(base_history),
    )
}

pub(crate) enum PaymentUse {
    Announcement(SpellHistory),
    Special(SpendPurpose),
}

// Special actions share payment and durable reversal with casts. Without
// spell history there is no spell to modify or cast trigger to publish.
pub(crate) fn pay_locked<S: PayState>(
    txn: &mut Transactions<S>,
    cast_checkpoint: TxnId,
    ctx: &mut ChoiceContext<'_>,
    player: PlayerId,
    stack_object: ObjectId,
    locked: &LockedCost,
    payment: PaymentUse,
) -> Result<PayOutcome, Interrupt> {
    // A late replacement prompt can follow earlier payment methods or costs.
    // A suspended procedure leaves the caller's checkpoint exactly as supplied.
    let mut working = txn.clone();
    let result = pay_in_place(
        &mut working,
        cast_checkpoint,
        ctx,
        player,
        stack_object,
        locked,
        payment,
    );
    let outcome = match result {
        // CR 734.1: a cost that can't be paid within the limits of the engine reverses the action.
        Err(Interrupt::Error(ChoiceError::WorkLimit(limit))) => {
            working.unwind(cast_checkpoint).map_err(txn_error)?;
            let reversed = rolled_back(&mut working, cast_checkpoint, PayStopReason::WorkLimit)?;
            working.state_mut().note_work_limit(&limit);
            PayOutcome::RolledBack(reversed)
        }
        Err(Interrupt::Error(ChoiceError::Definition(e))) => {
            working.unwind(cast_checkpoint).map_err(txn_error)?;
            let reason = PayStopReason::DefinitionError;
            let reversed = rolled_back(&mut working, cast_checkpoint, reason)?;
            working.state_mut().note_definition_error(&e);
            PayOutcome::RolledBack(reversed)
        }
        other => other?,
    };
    *txn = working;
    Ok(outcome)
}

fn pay_in_place<S: PayState>(
    txn: &mut Transactions<S>,
    cast_checkpoint: TxnId,
    ctx: &mut ChoiceContext<'_>,
    player: PlayerId,
    stack_object: ObjectId,
    locked: &LockedCost,
    payment: PaymentUse,
) -> Result<PayOutcome, Interrupt> {
    let special = matches!(payment, PaymentUse::Special(_));
    if !is_innermost(txn, cast_checkpoint) {
        return Err(procedure_error(
            "pay_total_cost: the cast checkpoint is not the innermost open transaction".to_owned(),
        ));
    }
    // CR 118.6: attempting to pay an unpayable cost is illegal.
    let mana = match locked.mana() {
        ManaPart::Unpayable => {
            return rolled_back(txn, cast_checkpoint, PayStopReason::UnpayableCost)
                .map(PayOutcome::RolledBack);
        }
        ManaPart::Payable(m) => *m,
    };

    // CR 601.2g, 605.3a: step 7, the window in which the player may activate mana abilities
    // (contract CR-015). Its rounds run on a scratch copy: nothing in the real state changes
    // before the window has ended.
    let mut offers = Vec::new();
    let mut methods = Vec::new();
    let purpose = |s: &S| match &payment {
        PaymentUse::Special(tags) => tags.clone(),
        PaymentUse::Announcement(_) => s.purpose(player, stack_object),
    };
    // CR 701.67a: waterbend items are mana payments too, although they stay cost nodes.
    let waterbend = waterbend_mana(locked.other());
    let mut whole = mana;
    whole.add(&waterbend);
    let asks = if mana.is_zero() {
        !waterbend.is_zero() && !txn.state().available_mana_abilities(player).is_empty()
    } else {
        true
    };
    if asks
        && !(special
            && plan_payment(txn.state().mana_pool(player), &whole, &purpose(txn.state())).is_some())
    {
        let mut scratch = txn.state().clone();
        let mut listed = Vec::new();
        for round in 1..=MAX_WINDOW_REQUESTS {
            if !special {
                offers = scratch.payment_methods(player, stack_object, locked);
            }
            // The last request lists no ability, so it ends the window.
            let abilities = if round < MAX_WINDOW_REQUESTS {
                let mut a = scratch.available_mana_abilities(player);
                a.sort();
                a.dedup();
                a.retain(|(id, name)| {
                    output_max(scratch.mana_output_count(player, *id, name)).is_some()
                });
                a
            } else {
                Vec::new()
            };
            let purpose = purpose(&scratch);
            let auto_pay = mana_is_payable(
                &scratch,
                player,
                stack_object,
                &mana,
                locked.other(),
                &purpose,
            );
            let request = pay_request(
                ctx,
                player,
                stack_object,
                locked_total(locked),
                &offers,
                abilities,
                auto_pay,
            );
            match ask_checked(ctx, request)? {
                ChoiceResponse::PayCosts { auto_pay: true, .. } => break,
                ChoiceResponse::PayCosts {
                    methods: chosen,
                    mana_abilities,
                    ..
                } => {
                    if !simulate_round(&mut scratch, player, mana_abilities, ctx, &mut listed)? {
                        // The window ends with this answer's payment methods.
                        methods = chosen;
                        break;
                    }
                    // CR 605.3a: something was activated, so the player may activate more; this
                    // answer's methods are discarded.
                }
                // CR 734.1, SRS 2.5(b) (contract CR-017): the player cancels the cast, which
                // is reversed. The abilities listed by the earlier answers of this window have
                // already resolved (CR 605.3b), so they are first activated for real, exactly as
                // when the window ends; then the rollback reverses the spell and the
                // non-durable activations, while "Mana abilities in category (b) SHALL be
                // committed as their own sub-transactions, so that rolling back the outer
                // action leaves them in place" (with the activations whose mana they spent).
                // A cancel in the first request lists nothing: an exact rollback.
                ChoiceResponse::CancelAndRollback => {
                    activate_all(txn, player, &listed)?;
                    return rolled_back(txn, cast_checkpoint, PayStopReason::Cancelled)
                        .map(PayOutcome::Cancelled);
                }
                other => {
                    return Err(procedure_error(format!(
                        "{} does not answer this PAY_MANA_AND_COSTS request",
                        other.wire_name()
                    )));
                }
            }
        }
        // CR 605.3b, 605.4a, 734.1: every listed ability, in order, each in its own nested
        // checkpoint, as if one answer had listed them all.
        activate_all(txn, player, &listed)?;
        // The real state now equals the scratch copy's final state (R3), so the offers match the
        // request that ended the window.
        if !special {
            offers = txn.state().payment_methods(player, stack_object, locked);
        }
    }
    let answer = Answer { methods };

    // CR 601.2h, SRS 7.1 step 8: payment methods apply to the mana still to pay.
    let mut costs_paid: Vec<String> = Vec::new();
    let mut remaining = mana;
    for (index, objects) in &answer.methods {
        if objects.is_empty() {
            continue;
        }
        let Some(offer) = usize::try_from(*index).ok().and_then(|i| offers.get(i)) else {
            return Err(procedure_error(format!(
                "payment method {index} is not offered"
            )));
        };
        let result = txn.state_mut().apply_payment_method_with_choices(
            ctx,
            player,
            stack_object,
            offer,
            objects,
            &remaining,
        )?;
        match result {
            Ok(after) => remaining = clamp(&after, &remaining),
            // CR 601.2h, 734.1: the chosen way of paying can't be completed; no partial payment.
            Err(_) => {
                return rolled_back(txn, cast_checkpoint, PayStopReason::UnpayableMana)
                    .map(PayOutcome::RolledBack);
            }
        }
        costs_paid.push(format!("method.{}", offer.label));
    }

    // CR 601.2h: which items are paid in the second pass, decided before paying anything.
    let items = payment_order(txn.state(), player, locked.other());

    // CR 601.2h, 118.3: no partial payment; the mana plan exists before anything is spent.
    let purpose = purpose(txn.state());
    let Some(plan) = plan_payment(txn.state().mana_pool(player), &remaining, &purpose) else {
        return rolled_back(txn, cast_checkpoint, PayStopReason::UnpayableMana)
            .map(PayOutcome::RolledBack);
    };
    // CR 118.3b: the life is paid (atomically) before any mana is spent; 0 life needs nothing.
    let life = locked.life_payment();
    if life > 0 && txn.state_mut().pay_life(player, life).is_err() {
        return rolled_back(txn, cast_checkpoint, PayStopReason::UnpayableMana)
            .map(PayOutcome::RolledBack);
    }
    // CR 118.3a: the planned units leave the pool; the rest stays (CR 106.4a).
    let spent = spend(txn.state_mut().mana_pool_mut(player), &plan);
    costs_paid.push("mana".to_owned());
    if life > 0 {
        costs_paid.push("life".to_owned());
    }
    // CR 601.2h: first the items without random elements or library-to-public-zone moves, then
    // the rest.
    // A reversal restores the checkpoint, where nothing is ahead.
    txn.state_mut().begin_items(player, stack_object, &items);
    for item in items {
        take_turn(txn.state_mut(), item);
        if !pay_item(txn, ctx, player, stack_object, item)? {
            return rolled_back(txn, cast_checkpoint, PayStopReason::UnpayableMana)
                .map(PayOutcome::RolledBack);
        }
        costs_paid.push(item.name().to_ascii_lowercase());
    }
    txn.state_mut().set_items_ahead(None);

    // CR 118.12. What a payment during a resolution took.
    if !matches!(payment, PaymentUse::Announcement(_)) {
        txn.state_mut().mana_spent_otherwise(&spent);
    }
    // CR 601.2i: step 9, the spell becomes cast.
    if let PaymentUse::Announcement(mut history) = payment {
        history.costs_paid.extend(costs_paid);
        let makers = txn.state_mut().notes_mana_makers();
        for unit in &spent {
            if makers {
                let maker = unit.source.get();
                history.costs_paid.push(format!("manaFrom.by.{maker}"));
            }
            // CR 601.2h, 602.2b. One actual payment contributes once
            // to each applicable source quality. Preserve normal spell
            // benefits and the snow and colored mana breakdown.
            for key in crate::mana::MANA_FROM {
                if unit.riders.iter().any(|rider| rider.id == key) {
                    history.costs_paid.push(key.into());
                }
            }
            let key = (
                unit.mana_type.as_str().to_owned(),
                unit.source_kind().to_owned(),
            );
            let n = history.mana_spent.entry(key).or_insert(0);
            *n = n.saturating_add(1);
        }
        let state = txn.state_mut();
        state.choose_at_cast(ctx, player, stack_object)?;
        state.mana_spent_on_cast(player, stack_object, &spent)?;
        state.record_cast(player, stack_object, history);
        // CR 603.3: the cast triggers wait for the next time a player would receive priority.
        state.queue_cast_triggers(player, stack_object);
    }
    txn.commit(cast_checkpoint).map_err(txn_error)?;
    let riders_fired = spent.iter().map(|u| u.riders.clone()).collect();
    Ok(PayOutcome::Committed {
        spent,
        riders_fired,
    })
}

/// The mana of every waterbend item, also inside COMPOSITE items (CR 701.67a). It is paid with the
/// cost node, not with the locked mana part, because only it may be paid by tapping (CR 701.67b).
pub(crate) fn waterbend_mana(items: &[CostAST]) -> ManaComponent {
    let mut total = ManaComponent::default();
    for item in items {
        if let CostAST::Composite { costs } = item {
            total.add(&waterbend_mana(costs));
        } else if let Some(mana) = waterbend_portion(item) {
            total.add(&mana);
        }
    }
    total
}

/// Whether the pool as it is now pays `mana` and, with the permanents that can be tapped for
/// them, the waterbend items (CR 601.2g, 701.67a). If there are any, or a {Q}, all items must be
/// payable as the permanents are now ([`PayState::pool_pays_items`]).
fn mana_is_payable<S: PayState>(
    state: &S,
    player: PlayerId,
    stack_object: ObjectId,
    mana: &ManaComponent,
    items: &[CostAST],
    purpose: &SpendPurpose,
) -> bool {
    let Some(plan) = plan_payment(state.mana_pool(player), mana, purpose) else {
        return false;
    };
    // CR 107.6: a source that has to pay {Q} may have to be tapped for mana first.
    if waterbend_mana(items).is_zero() && !untaps_source(items) {
        return true;
    }
    let mut scratch = state.clone();
    spend(scratch.mana_pool_mut(player), &plan);
    scratch.pool_pays_items(
        player,
        stack_object,
        &payment_order(&scratch, player, items),
    )
}

/// Whether a {Q} is among `items`, also inside COMPOSITE items.
fn untaps_source(items: &[CostAST]) -> bool {
    items.iter().any(|item| match item {
        CostAST::UntapSource => true,
        CostAST::Composite { costs } => untaps_source(costs),
        _ => false,
    })
}

/// CR 601.2h: `items` in the order they are paid in: those with random elements or
/// library-to-public-zone moves last. The player may pay the others in any order. If the permanent
/// of an announced sacrifice could pay for an item that leaves it on the battlefield, such items
/// come first.
pub(crate) fn payment_order<'a, S: PayState>(
    state: &S,
    player: PlayerId,
    items: &'a [CostAST],
) -> Vec<&'a CostAST> {
    let (mut first, late): (Vec<&CostAST>, Vec<&CostAST>) = items
        .iter()
        .partition(|item| !state.cost_is_late(player, item));
    if first.iter().any(|item| state.sacrifices_announced(item)) {
        // Stable: otherwise the locked order stays.
        first.sort_by_key(|item| !leaves_permanents(item));
    }
    first.into_iter().chain(late).collect()
}

/// Whether `item` is paid with permanents that stay on the battlefield.
fn leaves_permanents(item: &CostAST) -> bool {
    match item {
        CostAST::TapObjects { .. }
        | CostAST::UntapObjects { .. }
        | CostAST::Waterbend { .. }
        | CostAST::RemoveCounters { .. }
        | CostAST::RemoveSelectedCounters { .. }
        | CostAST::PutCounters { .. }
        | CostAST::Blight { .. }
        | CostAST::TapPower { .. }
        | CostAST::BeholdMany { .. }
        | CostAST::Behold { exile: false, .. } => true,
        CostAST::Grouped { cost, .. } => leaves_permanents(cost),
        CostAST::Composite { costs } => !costs.is_empty() && costs.iter().all(leaves_permanents),
        _ => false,
    }
}

/// Whether `id` is the innermost open transaction of `txn` (probed on a copy, so `txn` is not
/// touched).
fn is_innermost<S: PayState>(txn: &Transactions<S>, id: TxnId) -> bool {
    let mut probe = txn.clone();
    probe.commit(id).is_ok()
}

/// CR 734.1, 734.2: reverses the cast and reports the restored hash and priority player.
fn rolled_back<S: PayState>(
    txn: &mut Transactions<S>,
    cast_checkpoint: TxnId,
    reason: PayStopReason,
) -> Result<PayRolledBack, Interrupt> {
    let report = txn.rollback(cast_checkpoint).map_err(txn_error)?;
    Ok(PayRolledBack {
        reason,
        state_hash: report.state_hash,
        priority_player: report.priority_player,
    })
}

/// `after`, component-wise no more than `remaining` (a payment method never adds mana to pay).
fn clamp(after: &ManaComponent, remaining: &ManaComponent) -> ManaComponent {
    ManaComponent {
        generic: after.generic.min(remaining.generic),
        white: after.white.min(remaining.white),
        blue: after.blue.min(remaining.blue),
        black: after.black.min(remaining.black),
        red: after.red.min(remaining.red),
        green: after.green.min(remaining.green),
        colorless: after.colorless.min(remaining.colorless),
        snow: after.snow.min(remaining.snow),
    }
}

/// CR 601.2h, 734.1: pays one non-mana item inside its own nested checkpoint, committed durably
/// when it touched a library. `Ok(false)` when it can't be paid (the nested checkpoint is rolled
/// back).
fn pay_item<S: PayState>(
    txn: &mut Transactions<S>,
    ctx: &mut ChoiceContext<'_>,
    player: PlayerId,
    stack_object: ObjectId,
    item: &CostAST,
) -> Result<bool, Interrupt> {
    let nested = txn.checkpoint();
    let paid = match txn
        .state_mut()
        .pay_cost_item_with_choices(ctx, player, stack_object, item)
    {
        Ok(result) => result,
        Err(interrupt) => {
            txn.rollback(nested).map_err(txn_error)?;
            return Err(interrupt);
        }
    };
    match paid {
        Ok(done) => {
            close(txn, nested, done.library_touching)?;
            Ok(true)
        }
        Err(_) => {
            txn.rollback(nested).map_err(txn_error)?;
            Ok(false)
        }
    }
}

/// Commits a nested checkpoint, durably if `durable` (CR 734.1).
fn close<S: PayState>(
    txn: &mut Transactions<S>,
    nested: TxnId,
    durable: bool,
) -> Result<(), Interrupt> {
    if durable {
        txn.commit_durable(nested).map_err(txn_error)
    } else {
        txn.commit(nested).map_err(txn_error)
    }
}

/// What the scratch run learned about one listed activation.
#[derive(Clone, Copy, Debug, Default)]
struct Probe {
    /// Whether it was activated (available and accepted by the host).
    activated: bool,
    /// Whether it must survive the cast's rollback (CR 734.1).
    durable: bool,
}

/// Whether `(source, ability)` is in `player`'s available mana abilities of `state` now
/// (CR 605.3a).
fn is_available<S: PayState>(state: &S, player: PlayerId, source: ObjectId, ability: &str) -> bool {
    state
        .available_mana_abilities(player)
        .iter()
        .any(|(s, a)| *s == source && a == ability)
}

/// An activation that ran on scratch, with the same alternative for both later passes.
type Selected = (ObjectId, String, usize, crate::choice::ChoiceTrace);

/// CR-026: choose at the point of activation, after preceding activations have resolved.
fn select_output(
    ctx: &mut ChoiceContext<'_>,
    player: PlayerId,
    source: ObjectId,
    max: u64,
    labels: Vec<String>,
) -> Result<usize, Interrupt> {
    if max == 0 {
        return Ok(0);
    }
    let mut request = PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser: player,
        choice_type: ChoiceType::ChooseOptionOrValue,
        reason: ChoiceReason {
            cr: "CR 608.2d".to_owned(),
            source: Some(source),
        },
        min: 0,
        max,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Number(0),
        },
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 0,
            max,
            rule: ValidatorRule::IntegerRange,
        }),
        payload: ChoicePayload::ChooseOptionOrValue {
            option_type: "NUMBER".to_owned(),
            allowed: AllowedValues::Range,
        },
    };
    if u64::try_from(labels.len()).ok() == max.checked_add(1) {
        // As the same ability asks outside a payment.
        request.choice_type = ChoiceType::ChooseModes;
        (request.min, request.max) = (1, 1);
        request.default_on_timeout = ChoiceResponse::SelectModes { modes: vec![0] };
        request.options = ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        });
        request.payload = ChoicePayload::ChooseModes {
            labels,
            repeats_allowed: false,
            mode_costs: Vec::new(),
        };
    }
    match ask_checked(ctx, request)? {
        ChoiceResponse::SelectModes { modes } if modes.len() == 1 => Ok(modes[0] as usize),
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Number(n),
        } => usize::try_from(n).map_err(|_| procedure_error("invalid output index".to_owned())),
        _ => Err(procedure_error("expected a numeric mana output".to_owned())),
    }
}

/// CR 601.2g, 605.3a-c: resolve each available activation on scratch. Record only successes:
/// a refused or unavailable activation has no effect to replay or carry across rollback.
fn simulate_round<S: PayState>(
    scratch: &mut S,
    player: PlayerId,
    list: Vec<(ObjectId, String)>,
    ctx: &mut ChoiceContext<'_>,
    selected: &mut Vec<Selected>,
) -> Result<bool, Interrupt> {
    let mut guard = ActivationGuard::default();
    let prior = selected.len();
    for (source, ability) in list {
        if !is_available(scratch, player, source, &ability) {
            continue;
        }
        let Some(max) = output_max(scratch.mana_output_count(player, source, &ability)) else {
            continue;
        };
        if guard.begin(source, &ability).is_err() {
            continue;
        }
        let labels = scratch.mana_output_labels(player, source, &ability);
        let output = select_output(ctx, player, source, max, labels)?;
        let before = scratch.clone();
        let (result, trace) = ctx.capture(|ctx| {
            scratch.activate_mana_with_choices(ctx, player, source, &ability, output)
        });
        guard.finish(source, &ability);
        match result? {
            Ok(_) => selected.push((source, ability, output, trace)),
            Err(_) => *scratch = before,
        }
    }
    Ok(selected.len() > prior)
}

/// CR 734.1: runs the listed activations on a scratch copy of the state and decides which must
/// be durable: the library-touching ones and, transitively, every earlier activation whose mana
/// a durable activation consumed. The removed units come from
/// [`PayState::last_activation_removed`] when the host reports them (contract CR-016).
fn probe_activations<S: PayState>(
    state: &S,
    player: PlayerId,
    list: &[Selected],
) -> Result<Vec<Probe>, Interrupt> {
    let mut scratch = state.clone();
    let mut probes = vec![Probe::default(); list.len()];
    // The producer (list index) of each unit of the paying player's pool, parallel to it.
    let mut origin: Vec<Option<usize>> = vec![None; scratch.mana_pool(player).len()];
    // For each activation, the producers of the units it consumed.
    let mut consumed: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); list.len()];
    for (k, (source, ability, output, trace)) in list.iter().enumerate() {
        if !is_available(&scratch, player, *source, ability) {
            continue;
        }
        let before = scratch.clone();
        match trace.replay(|ctx| {
            scratch.activate_mana_with_choices(ctx, player, *source, ability, *output)
        })? {
            Ok(done) => {
                let removed = scratch.last_activation_removed(player);
                let (gone, next) = follow_units(
                    before.mana_pool(player).units(),
                    scratch.mana_pool(player).units(),
                    &origin,
                    removed.as_deref(),
                    k,
                );
                if let (Some(c), Some(p)) = (consumed.get_mut(k), probes.get_mut(k)) {
                    c.extend(gone);
                    p.activated = true;
                    p.durable = done.library_touching;
                }
                origin = next;
            }
            Err(_) => scratch = before,
        }
    }
    // Backwards: a durable activation makes the producers of the mana it consumed durable.
    for k in (0..list.len()).rev() {
        if probes.get(k).is_some_and(|p| p.durable) {
            let producers: Vec<usize> = consumed
                .get(k)
                .map(|c| c.iter().copied().collect())
                .unwrap_or_default();
            for i in producers {
                if let Some(p) = probes.get_mut(i) {
                    p.durable = true;
                }
            }
        }
    }
    Ok(probes)
}

/// Whether `removed` is a usable report of the units an activation removed from a pool of
/// `before` units that holds `after` units afterwards (contract CR-016): strictly ascending,
/// every index below `before`, and no more survivors than `after`.
fn valid_removal(removed: &[usize], before: usize, after: usize) -> bool {
    removed.windows(2).all(|w| matches!(w, [a, b] if a < b))
        && removed.iter().all(|&i| i < before)
        && before.saturating_sub(removed.len()) <= after
}

/// The inference fallback of contract CR-016: for each distinct unit value, the
/// `count_before - count_after` (when positive) earliest equal units of `before` are removed
/// (the lowest-index tie-break of [`plan_payment`]). Returns one flag per `before` unit.
fn infer_removal(before: &[ManaUnit], after: &[ManaUnit]) -> Vec<bool> {
    let mut removed = vec![false; before.len()];
    let mut decided = vec![false; before.len()];
    for (i, unit) in before.iter().enumerate() {
        if decided.get(i).copied().unwrap_or(true) {
            continue;
        }
        let equal: Vec<usize> = (i..before.len())
            .filter(|&j| before.get(j) == Some(unit))
            .collect();
        let remaining = after.iter().filter(|u| *u == unit).count();
        let gone = equal.len().saturating_sub(remaining);
        for (n, &j) in equal.iter().enumerate() {
            if let Some(d) = decided.get_mut(j) {
                *d = true;
            }
            if n < gone
                && let Some(r) = removed.get_mut(j)
            {
                *r = true;
            }
        }
    }
    removed
}

/// CR 734.1: aligns the pool `before` an activation with the pool `after` it (contract CR-016).
/// The removed units are the host's report `removed` when it is valid, otherwise the inference
/// of [`infer_removal`]. The units not removed keep their order and pair one-to-one with the
/// first units of `after`; the rest of `after` is new and credited to activation `k`. Returns the
/// producers of the removed units and the producer list of `after`. Never panics.
fn follow_units(
    before: &[ManaUnit],
    after: &[ManaUnit],
    origin: &[Option<usize>],
    removed: Option<&[usize]>,
    k: usize,
) -> (Vec<usize>, Vec<Option<usize>>) {
    let taken = match removed.filter(|v| valid_removal(v, before.len(), after.len())) {
        Some(v) => {
            let mut flags = vec![false; before.len()];
            for &i in v {
                if let Some(f) = flags.get_mut(i) {
                    *f = true;
                }
            }
            flags
        }
        None => infer_removal(before, after),
    };
    let mut gone = Vec::new();
    let mut next = Vec::with_capacity(after.len());
    for (i, gone_now) in taken.iter().enumerate() {
        let from = origin.get(i).copied().flatten();
        if *gone_now {
            if let Some(p) = from {
                gone.push(p);
            }
        } else {
            next.push(from);
        }
    }
    // The survivors are the first units of `after`; the rest is new.
    next.truncate(after.len());
    next.resize(after.len(), Some(k));
    (gone, next)
}

/// CR 605.3a-c, 605.4a, 734.1: activates the listed mana abilities in order, each inside its own
/// nested checkpoint, committed durably when [`probe_activations`] says so. An ability that is
/// not available now, or that the host refuses, is not activated (CR 118.3c).
fn activate_all<S: PayState>(
    txn: &mut Transactions<S>,
    player: PlayerId,
    list: &[Selected],
) -> Result<(), Interrupt> {
    if list.is_empty() {
        return Ok(());
    }
    let probes = probe_activations(txn.state(), player, list)?;
    let mut guard = ActivationGuard::default();
    for ((source, ability, output, trace), probe) in list.iter().zip(probes) {
        // CR 605.3a: only an ability that can be activated now.
        if !is_available(txn.state(), player, *source, ability) {
            continue;
        }
        // CR 605.3c: not again before it has resolved.
        if guard.begin(*source, ability).is_err() {
            continue;
        }
        let nested = txn.checkpoint();
        let result = trace.replay(|ctx| {
            txn.state_mut()
                .activate_mana_with_choices(ctx, player, *source, ability, *output)
        })?;
        guard.finish(*source, ability);
        match result {
            Ok(done) => close(txn, nested, done.library_touching || probe.durable)?,
            Err(_) => {
                txn.rollback(nested).map_err(txn_error)?;
            }
        }
    }
    Ok(())
}

/// The display form of the locked total: the mana cost, then `"N life"`, then the non-mana
/// items' DSL node names, separated by `", "`.
fn locked_total(locked: &LockedCost) -> String {
    let mut parts: Vec<String> = Vec::new();
    match locked.mana() {
        ManaPart::Payable(m) => parts.push(
            m.to_mana_cost()
                .map_or_else(|_| format!("{m:?}"), |c| c.to_string()),
        ),
        ManaPart::Unpayable => parts.push("unpayable".to_owned()),
    }
    if locked.life_payment() > 0 {
        parts.push(format!("{} life", locked.life_payment()));
    }
    // CR 701.68a. BLIGHT says nothing without its number.
    parts.extend(locked.other().iter().map(|c| match c {
        CostAST::Blight {
            amount: fineprint_dsl::expr::ValueExpressionAST::Literal(n),
        } => format!("{} {n}", c.name()),
        _ => c.name().to_owned(),
    }));
    parts.join(", ")
}

/// The `PAY_MANA_AND_COSTS` request of step 7 (CR 601.2g). Not optional, cancellable; the
/// timeout default is the auto-pay suggestion when there is one, otherwise cancelling.
fn pay_request(
    ctx: &ChoiceContext<'_>,
    player: PlayerId,
    stack_object: ObjectId,
    locked_total: String,
    offers: &[PaymentMethodOffer],
    mana_abilities: Vec<(ObjectId, String)>,
    auto_pay: bool,
) -> PendingChoiceRequest {
    let default_on_timeout = if auto_pay {
        ChoiceResponse::PayCosts {
            auto_pay: true,
            methods: Vec::new(),
            mana_abilities: Vec::new(),
        }
    } else {
        ChoiceResponse::CancelAndRollback
    };
    PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser: player,
        choice_type: ChoiceType::PayManaAndCosts,
        reason: ChoiceReason {
            cr: "CR 601.2g".to_owned(),
            source: Some(stack_object),
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout,
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        }),
        payload: ChoicePayload::PayManaAndCosts {
            locked_total,
            methods: offers
                .iter()
                .map(|o| (o.label.clone(), o.eligible.clone()))
                .collect(),
            mana_abilities,
            auto_pay,
            optional: false,
            cancellable: true,
        },
    }
}

/// Asks `request` and checks the answer against it again (R12: never trust an answer).
fn ask_checked(
    ctx: &mut ChoiceContext<'_>,
    request: PendingChoiceRequest,
) -> Result<ChoiceResponse, Interrupt> {
    let check = request.clone();
    let answer = ctx.ask(request)?;
    check.validate(&answer).map_err(|explanation| {
        Interrupt::Error(ChoiceError::Invalid {
            request_id: check.request_id,
            explanation,
        })
    })?;
    Ok(answer)
}

fn procedure_error(text: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(text))
}

fn txn_error(e: TxnError) -> Interrupt {
    procedure_error(format!("transaction error: {e}"))
}

#[cfg(test)]
#[path = "../mana/pay_unit_tests.rs"]
mod tests;

/// CR 118.12a, 605.3a. An optional payment has an activation window, not a cast
/// checkpoint. Mana abilities resolve even if the player later declines.
pub(crate) fn optional_payment<S: PayState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    p: PlayerId,
    source: ObjectId,
    cost: &LockedCost,
) -> Result<bool, Interrupt> {
    resolution_payment(state, ctx, p, source, cost, false)
}

/// CR 118.3c. Mandatory mana costs never force an activation. Once the
/// pool can cover the printed price, completing payment is compulsory.
pub(crate) fn resolution_payment<S: PayState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    p: PlayerId,
    source: ObjectId,
    cost: &LockedCost,
    mandatory: bool,
) -> Result<bool, Interrupt> {
    let ManaPart::Payable(mana) = cost.mana() else {
        return Ok(false);
    };
    // CR 106.6. The same purpose decides what every part of the cost can be paid with.
    let purpose = state.purpose(p, source);
    let mut selected = vec![];
    for round in 1..=MAX_WINDOW_REQUESTS {
        let auto = mana_is_payable(state, p, source, mana, cost.other(), &purpose);
        let abilities = if round == MAX_WINDOW_REQUESTS {
            vec![]
        } else {
            state.available_mana_abilities(p)
        };
        let mut request = pay_request(ctx, p, source, locked_total(cost), &[], abilities, auto);
        let may_decline = !mandatory || !auto;
        request.reason.cr = if mandatory { "CR 118.3c" } else { "CR 118.12a" }.to_owned();
        if may_decline {
            request.default_on_timeout = ChoiceResponse::DeclineOptionalPayment;
        }
        if let ChoicePayload::PayManaAndCosts {
            optional,
            cancellable,
            ..
        } = &mut request.payload
        {
            *optional = may_decline;
            *cancellable = false;
        }
        let ChoiceResponse::PayCosts { mana_abilities, .. } = ask_checked(ctx, request)? else {
            return Ok(false);
        };
        if simulate_round(state, p, mana_abilities, ctx, &mut selected)? {
            continue;
        }
        let Some(plan) = plan_payment(state.mana_pool(p), mana, &purpose) else {
            return Ok(false);
        };
        let mut paid = state.clone();
        if cost.life_payment() > 0 && paid.pay_life(p, cost.life_payment()).is_err() {
            return Ok(false);
        }
        spend(paid.mana_pool_mut(p), &plan);
        let items = payment_order(&paid, p, cost.other());
        paid.begin_items(p, source, &items);
        for item in items {
            take_turn(&mut paid, item);
            if paid
                .pay_cost_item_with_choices(ctx, p, source, item)?
                .is_err()
            {
                return Ok(false);
            }
        }
        paid.set_items_ahead(None);
        *state = paid;
        return Ok(true);
    }
    Ok(false)
}
