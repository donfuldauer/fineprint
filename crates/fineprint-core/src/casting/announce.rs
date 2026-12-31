// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The announce procedure: steps 0-5 of casting a spell or activating an ability (REQ-CAST-001;
//! CR 601.2, 601.2a-601.2e, 601.3, 602.2, 734).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::Digest;
use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_dsl::ability::RuleKind;
use serde_json::Value;

use crate::actions::{ACTION_ACTIVATE, ACTION_CAST};
use crate::choice::{
    AllowedValues, ChoiceContext, ChoiceError, ChoiceOption, ChoiceOptions, ChoicePayload,
    ChoiceReason, ChoiceResponse, ChoiceTarget, ChoiceType, ChoiceValue, DefinitionError,
    ENUMERATION_LIMIT, Interrupt, PendingChoiceRequest, TargetSlot, ValidatorContract,
    ValidatorRule,
};
use crate::layers::{RuleEntry, RuleSet};
use crate::txn::{Transactional, Transactions, TxnId};

/// What is being cast or activated, as named by the `INITIATE_CAST` or `ACTIVATE` response
/// (REQ-CAST-001).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CastKind {
    /// Casting a spell (CR 601.2). The face and the cast mode are the layout choices made before
    /// the card is put on the stack (CR 709.3, 712.8b, 716.3a, 719.3a, 721.3a, 708.4).
    Spell {
        /// Which face (0-based).
        face_index: u32,
        /// The cast mode (normal or an alternative cast) as listed in the priority request.
        cast_mode: String,
    },
    /// Activating an ability (CR 602.2).
    Ability {
        /// The ability's id as listed in the priority request.
        ability_id: String,
    },
}

/// The action a player proposes (REQ-CAST-001): the `INITIATE_CAST` / `ACTIVATE` response plus
/// the player who answered it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CastRequest {
    /// The player casting the spell or activating the ability.
    pub caster: PlayerId,
    /// The card to cast, or the source of the ability.
    pub object: ObjectId,
    /// Spell or ability, with its layout choices.
    pub kind: CastKind,
}

/// The modes of a modal spell or ability (CR 601.2b, 700.2), in printed order.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ModeSpec {
    /// One display label per mode.
    pub labels: Vec<String>,
    /// The least number of modes to choose.
    pub min: u32,
    /// The greatest number of modes to choose.
    pub max: u32,
    /// Whether the same mode may be chosen more than once (CR 700.2d).
    pub repeats_allowed: bool,
    /// Per-mode cost labels (spree, escalate, tiered); empty when the modes have no cost.
    pub mode_costs: Vec<String>,
}

/// The cost options announced in CR 601.2b, as display labels and ranges.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CostSpec {
    /// The alternative costs; at most one may be chosen.
    pub alternative_costs: Vec<String>,
    /// The additional costs; any distinct subset may be chosen.
    pub additional_costs: Vec<String>,
    /// The allowed values of X (inclusive), if the cost has an X (CR 107.3).
    pub x_range: Option<(u64, u64)>,
    /// One option list per hybrid or LifePaid symbol of the NORMAL cost (the spell's mana cost
    /// with no alternative cost chosen, CR 601.2b). The slots of the costs actually paid come
    /// from [`CastState::symbol_slots`] (CR-011).
    pub symbol_slots: Vec<Vec<String>>,
    /// The creatures that may be tapped for harmonize.
    pub harmonize_candidates: Vec<ObjectId>,
}

impl CostSpec {
    /// Whether the spec offers anything to choose.
    fn offers_choice(&self) -> bool {
        !self.alternative_costs.is_empty()
            || !self.additional_costs.is_empty()
            || self.x_range.is_some()
            || !self.symbol_slots.is_empty()
            || !self.harmonize_candidates.is_empty()
    }
}

/// The cost choices made in CR 601.2b (the `CONFIGURE_COSTS` answer); indices refer to the
/// [`CostSpec`] lists.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct CostChoice {
    /// The chosen alternative cost, or `None` for the normal cost.
    pub alternative: Option<u32>,
    /// The chosen additional costs (distinct indices).
    pub additional: Vec<u32>,
    /// The value of X, if the cost has an X.
    pub x: Option<u64>,
    /// One chosen option per symbol slot, in slot order.
    pub symbol_options: Vec<u32>,
    /// The creature chosen for harmonize, if any.
    pub harmonize: Option<ObjectId>,
}

crate::rename::rename_ids!(CostChoice { harmonize } keep { alternative, additional, x, symbol_options });

/// One instance of the word "target" (CR 601.2c, 115.3): its bounds and the candidates that
/// match its target predicate (ascending, before prohibitions).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TargetSlotSpec {
    /// The least number of targets (0: the slot may stay empty, CR 115.6).
    pub min: u64,
    /// The greatest number of targets.
    pub max: u64,
    /// The candidates matching the target predicate, before targeting prohibitions.
    pub candidates: Vec<ChoiceTarget>,
    /// Optional partition of legal choices, before targeting prohibitions.
    pub groups: Vec<Vec<ChoiceTarget>>,
    /// Require at most one selection from each group instead of one
    /// common group for all selections.
    pub distinct_groups: bool,
    /// Joint property or limit before filtering candidates.
    pub constraint: Option<crate::choice::TargetConstraint>,
    /// The required relation to the preceding selection. Ownership
    /// and control groups start with their player, then the objects.
    pub previous: Option<fineprint_dsl::ability::PreviousTarget>,
}

/// The fully specified proposal of steps 2-4 (CR 601.2b-601.2d).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Proposal {
    /// The chosen modes, as ORIGINAL indices into [`ModeSpec::labels`], ascending; empty when
    /// the spell or ability is not modal.
    pub modes: Vec<u32>,
    /// The cost choices.
    pub costs: CostChoice,
    /// One list of chosen targets per target slot, in slot order.
    pub targets: Vec<Vec<ChoiceTarget>>,
    /// The division among the targets, in recipient order, if something is divided.
    pub division: Option<Vec<(ChoiceTarget, u64)>>,
}

crate::rename::rename_ids!(Proposal { costs, targets, division } keep { modes });

/// The host seam of the announce procedure (REQ-CAST-001, REQ-DSL-013): the state facts and
/// query points only the game state knows. It is card-agnostic: the procedure never branches on
/// a card id or name (R4).
pub trait CastState: Transactional {
    /// The rule set of pass B (CR 613.11).
    fn rule_set(&self) -> &RuleSet;

    /// Whether `a` and `b` are opponents.
    fn are_opponents(&self, a: PlayerId, b: PlayerId) -> bool;

    /// Whether an ability of `req` is an activated one, not a triggered one.
    fn is_activation(&self, _req: &CastRequest) -> bool {
        true
    }

    /// Whether every target of the spell or ability has to have the subtype `word`, and there is one.
    fn targets_only(&self, _req: &CastRequest, _word: &str) -> bool {
        false
    }

    /// The controller of a target candidate; for a player target, that player.
    fn target_controller(&self, t: ChoiceTarget) -> PlayerId;

    /// The modes of the spell or ability; `None` when it is not modal (CR 601.2b, 700.2).
    fn mode_spec(&self, req: &CastRequest) -> Option<ModeSpec>;

    /// Whether the mode was chosen before and can't be chosen again (CR 700.2).
    fn mode_spent(&self, _req: &CastRequest, _mode: u32) -> bool {
        false
    }

    /// The only values that X can have, ascending, where the text fixes X; empty for any value of
    /// the range of the cost options (CR 107.3).
    fn x_values(&self, _req: &CastRequest) -> Vec<u64> {
        vec![]
    }

    /// The cost options once `modes` (original indices) are chosen (CR 601.2b).
    fn cost_spec(&self, req: &CastRequest, modes: &[u32]) -> CostSpec;

    /// The X of `costs`, which is 0 if an {X} was offered only in costs that `costs` doesn't pay
    /// (CR 107.2, 107.3f). `None` leaves it unchanged.
    fn paid_x(&self, _req: &CastRequest, _modes: &[u32], _costs: &CostChoice) -> Option<u64> {
        None
    }

    /// Choose objects that affect the total before announcing targets.
    /// Hosts without such costs do not issue any extra prompts.
    fn choose_cost_objects(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        _req: &CastRequest,
        _stack_object: ObjectId,
        _costs: &CostChoice,
    ) -> Result<(), Interrupt> {
        Ok(())
    }

    /// Whether [`CastState::choose_cost_objects`] found nothing left for a cost that was
    /// announced. The whole action is then reversed (CR 601.2h, 734.1).
    fn cost_objects_missing(&self, _stack_object: ObjectId) -> bool {
        false
    }

    /// The target slots once `modes` and `costs` are chosen (CR 601.2c, 700.2c): one entry per
    /// instance of the word "target".
    ///
    /// Besides the call with the player's real choices, the procedure probes this method before
    /// the costs are chosen, with a one-mode list and a probe [`CostChoice`] (an alternative cost,
    /// an ascending additional-cost subset, an X value of its range, no symbol options, no
    /// harmonize creature), to decide which modes can be chosen (CR 700.2a, 601.2b, 601.2c;
    /// CR-013, CR-014): every alternative-cost choice times every additional-cost subset times
    /// every X value, at most 4096 calls per mode, and no probe call at all for a mode whose
    /// product exceeds that budget. It must stay pure (R3).
    fn target_slots(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
    ) -> Vec<TargetSlotSpec>;

    /// The option lists of the hybrid and LifePaid symbols of the costs that will be paid once
    /// `modes` and the alternative, additional, X and harmonize parts of `costs` are chosen
    /// (CR 601.2b: the player announces how such symbols of "a cost that will be paid" are paid;
    /// CR-011). `costs.symbol_options` is empty in the call.
    ///
    /// The default follows CR 118.9 (an alternative cost is paid rather than the mana cost): no
    /// slot when `costs.alternative` is `Some`, otherwise the normal cost's
    /// [`CostSpec::symbol_slots`] of `cost_spec(req, modes)`. Hosts whose alternative or
    /// additional costs carry symbols of their own override it.
    fn symbol_slots(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
    ) -> Vec<Vec<String>> {
        if costs.alternative.is_some() {
            Vec::new()
        } else {
            self.cost_spec(req, modes).symbol_slots
        }
    }

    /// The amount to divide among the targets, if any (CR 601.2d); `None`: nothing to divide.
    fn division_total(&self, req: &CastRequest, proposal: &Proposal) -> Option<u64>;

    /// The target group sharing the amount, as an index into proposal.targets
    /// (CR 601.2d, CR-049). The default covers all distinct targets.
    fn division_slot(&self, _req: &CastRequest, _proposal: &Proposal) -> Option<usize> {
        None
    }

    /// Divisions in instruction order. Each occurrence allocates independently.
    fn division_groups(&self, req: &CastRequest, proposal: &Proposal) -> Vec<(Option<usize>, u64)> {
        self.division_total(req, proposal)
            .map(|n| (self.division_slot(req, proposal), n))
            .into_iter()
            .collect()
    }

    /// CR 601.2a / 602.2a: puts the spell or ability on the stack as the topmost object with a
    /// new `ObjectId` and the caster as its controller, and returns that id. The real host moves
    /// the card out of its zone. No legality check happens here. The move is reversible: a
    /// rollback restores the cloned state of the checkpoint, so the card is back in the zone it
    /// came from, including a library it was cast from (CR 734.1).
    fn put_on_stack(&mut self, req: &CastRequest) -> ObjectId;

    /// Whether the source has `quality` for targeting purposes: for a spell, the stack object
    /// as cast (the chosen face); for an ability, its source, with last known information if it
    /// left its zone (CR 113.7a, 702.11d, 702.16a).
    fn source_has_quality(&self, req: &CastRequest, stack_object: ObjectId, quality: &str) -> bool;

    /// Whether the prohibition `entry` applies to the fully specified proposal (CR 601.2e).
    fn prohibition_applies(
        &self,
        entry: &RuleEntry,
        req: &CastRequest,
        stack_object: ObjectId,
        proposal: &Proposal,
    ) -> bool;

    /// CR 601.3a: whether some choice of the proposal (a mode, a cost, X) could make `entry`
    /// stop applying.
    fn prohibition_could_lapse(&self, entry: &RuleEntry, req: &CastRequest) -> bool;

    /// The players of whom one chooses the targets of slot `slot`, once those of the earlier slots
    /// are `chosen` (CR 601.2c); `None`: the caster does.
    fn slot_choosers(
        &self,
        _req: &CastRequest,
        _modes: &[u32],
        _costs: &CostChoice,
        _slot: usize,
        _chosen: &[Vec<ChoiceTarget>],
    ) -> Option<Vec<PlayerId>> {
        None
    }

    /// Whether chance picks the targets of this ability (CR 115.1, 602.2b).
    fn draws_targets(&self, _req: &CastRequest) -> bool {
        false
    }

    /// A number below `n` from the generator of the match. `n` isn't 0.
    fn draw_below(&mut self, _n: u64) -> u64 {
        0
    }

    /// Slot `slot` of [`CastState::target_slots`] as `chooser` sees it.
    fn slot_chosen_by(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
        slot: usize,
        (_chooser, _chosen): (PlayerId, &[Vec<ChoiceTarget>]),
    ) -> TargetSlotSpec {
        let mut slots = self.target_slots(req, modes, costs);
        slots.swap_remove(slot)
    }

    /// Records that `chooser` chose the targets of slot `slot`.
    fn settle_chooser(&mut self, _stack_object: ObjectId, _slot: usize, _chooser: PlayerId) {}

    /// Whether X is the number of modes (`Some(true)`) or its limit (`Some(false)`). X is announced
    /// first then (CR 601.2b).
    fn modes_by_x(&self, _req: &CastRequest) -> Option<bool> {
        None
    }

    /// Who chooses the modes: the caster, unless the spell lets an opponent do it (CR 700.2e). That
    /// opponent is picked now.
    fn mode_chooser(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        req: &CastRequest,
        _stack_object: ObjectId,
    ) -> Result<PlayerId, Interrupt> {
        Ok(req.caster)
    }

    /// Whether the chosen targets are legal together across slots; `true` by default.
    fn proposal_combination_legal(
        &self,
        req: &CastRequest,
        stack_object: ObjectId,
        proposal: &Proposal,
    ) -> bool {
        let _ = (req, stack_object, proposal);
        true
    }
}

/// The step of the SRS 7.1 table at which the procedure stopped (REQ-CAST-001).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CastStep {
    /// The begin check (CR 601.3), before step 0.
    Begin,
    /// Step 1: announce (CR 601.2a, 602.2a).
    Announce,
    /// Step 2: modes and costs (CR 601.2b).
    Choices,
    /// Step 3: targets (CR 601.2c).
    Targets,
    /// Step 4: division (CR 601.2d).
    Division,
    /// Step 5: the legality check of the fully specified proposal (CR 601.2e).
    Legality,
}

/// Why the action is illegal (REQ-CAST-001).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StopReason {
    /// A prohibition forbids beginning the action (CR 601.3).
    Prohibited {
        /// The prohibition.
        by: EffectId,
    },
    /// No mode can be chosen, or fewer than the minimum number (CR 700.2a).
    NoLegalMode,
    /// A required target slot has fewer legal candidates than its minimum (CR 601.2c).
    MissingTarget {
        /// The slot index.
        slot: usize,
    },
    /// The amount is smaller than the number of targets, so each can't receive at least one
    /// (CR 601.2d).
    DivisionImpossible {
        /// The amount to divide.
        total: u64,
        /// The number of distinct recipients.
        recipients: usize,
    },
    /// A prohibition applies to the fully specified proposal (CR 601.2e).
    ProposalProhibited {
        /// The prohibition.
        by: EffectId,
    },
    /// The chosen targets are illegal together ([`CastState::proposal_combination_legal`]).
    CombinationIllegal,
    /// Nothing is left to pay an announced cost with
    /// ([`CastState::cost_objects_missing`], CR 601.2b, 601.2h).
    UnpayableCost,
}

/// An illegal action, reversed (CR 734.1, 734.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RolledBack {
    /// The step that failed.
    pub step: CastStep,
    /// Why.
    pub reason: StopReason,
    /// The state hash after the rollback: the hash before the call.
    pub state_hash: Digest,
    /// The player with priority after the rollback: the one before the call (CR 734.2).
    pub priority_player: Option<PlayerId>,
}

/// The result of [`announce`] (REQ-CAST-001).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnnounceOutcome {
    /// CR 601.3: refused before step 0 changed anything; the state is untouched.
    NotStarted {
        /// Why.
        reason: StopReason,
    },
    /// Steps 0-5 succeeded: the object is on the stack with this proposal.
    Announced {
        /// The spell or ability on the stack.
        stack_object: ObjectId,
        /// The fully specified proposal.
        proposal: Proposal,
    },
    /// A step was illegal and the whole action was reversed.
    RolledBack(RolledBack),
}

/// Runs steps 0-5 of casting a spell or activating an ability (REQ-CAST-001, CR 601.2,
/// 602.2): the begin check, the checkpoint, the announcement, modes and costs, targets,
/// division and the legality check of the fully specified proposal.
///
/// Usable directly as a [`ChoiceSession`](crate::choice::ChoiceSession) procedure. An illegal
/// step returns `Ok(AnnounceOutcome::RolledBack(..))` with the state restored exactly (same
/// hash, same priority player, CR 734.1, 734.2). On success the object stays on the stack and
/// `*state` keeps the changes. Moves of cards to a library, moves from a library to a zone other
/// than the stack, library shuffles and library reveals are not reversible (CR 734.1) and are
/// the host's concern; the move of a spell cast from a library to the stack (CR 601.2a) is
/// reversible, and a failed cast returns the spell to the library it came from (CR 734.1).
///
/// # Errors
/// [`Interrupt::Pending`] when a player must decide (propagate it), and [`Interrupt::Error`]
/// for a protocol error (an answer of the wrong shape, a malformed host spec). `*state` is
/// unchanged on error.
pub fn announce<S: CastState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    request: &CastRequest,
) -> Result<AnnounceOutcome, Interrupt> {
    let hints = CostHints {
        entwine: None,
        default: None,
        additional: None,
        symbols: None,
        payable: None,
    };
    announce_with(state, ctx, request, &hints)
}

/// What the live host adds to [`announce`].
pub(crate) struct CostHints<S> {
    /// The label of a cost that lets the player choose every mode.
    pub(crate) entwine: Option<String>,
    /// The default answer to the question for the costs. Without it, and where it returns `None`,
    /// the default is the normal cost.
    pub(crate) default: Option<DefaultCost<S>>,
    /// First branches selected by default for mandatory paired payments.
    pub(crate) additional: Option<DefaultAdditional<S>>,
    /// The options of the cost symbols that the default answer names. Without it, and where it
    /// returns `None`, the default is the first option of each.
    pub(crate) symbols: Option<DefaultSymbols<S>>,
    /// Which additional costs the question lists. Without it, it lists all of them.
    pub(crate) payable: Option<PayableAdditional<S>>,
}

/// The indices, ascending, of the additional costs that the player could pay. Gets the state with
/// the spell on the stack, the request, the chosen modes and the costs.
pub(crate) type PayableAdditional<S> = fn(&S, &CastRequest, &[u32], &CostSpec) -> Vec<u32>;

/// One option for each symbol slot that the chosen costs have. Gets the state with the spell on the
/// stack, the request, the chosen modes, all the costs and the chosen ones.
pub(crate) type DefaultSymbols<S> =
    fn(&S, &CastRequest, &[u32], &CostSpec, &CostChoice) -> Option<Vec<u32>>;

type DefaultAdditional<S> =
    fn(&S, &CastRequest, &[u32], &CostSpec, Option<(u32, Option<ObjectId>)>) -> Vec<u32>;

/// The alternative cost, and the creature tapped for harmonize, that the default answer names. Gets
/// the state with the spell on the stack, the request, the chosen modes and the costs.
pub(crate) type DefaultCost<S> =
    fn(&S, &CastRequest, &[u32], &CostSpec) -> Option<(u32, Option<ObjectId>)>;

/// [`announce`] with the hints of the live host.
pub(crate) fn announce_with<S: CastState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    request: &CastRequest,
    hints: &CostHints<S>,
) -> Result<AnnounceOutcome, Interrupt> {
    // CR 601.3, 601.3a: the begin check, before step 0 changes anything.
    for entry in action_prohibitions(state.rule_set(), request) {
        if !state.prohibition_could_lapse(entry, request) {
            return Ok(AnnounceOutcome::NotStarted {
                reason: StopReason::Prohibited { by: entry.id },
            });
        }
    }
    // CR 734: step 0, the checkpoint.
    let mut txn = Transactions::new(state.clone());
    let id = txn.checkpoint();
    let result = run(&mut txn, ctx, request, hints);
    match result {
        Ok(Ok((stack_object, proposal))) => {
            txn.commit(id).map_err(txn_error)?;
            *state = txn.into_state().map_err(txn_error)?;
            Ok(AnnounceOutcome::Announced {
                stack_object,
                proposal,
            })
        }
        Ok(Err((step, reason))) => rolled_back(state, txn, id, step, reason),
        Err(interrupt) => Err(interrupt),
    }
}

/// CR 734.1, 734.2: reverses the action and reports the restored hash and priority player.
fn rolled_back<S: CastState>(
    state: &mut S,
    mut txn: Transactions<S>,
    id: TxnId,
    step: CastStep,
    reason: StopReason,
) -> Result<AnnounceOutcome, Interrupt> {
    let report = txn.rollback(id).map_err(txn_error)?;
    *state = txn.into_state().map_err(txn_error)?;
    Ok(AnnounceOutcome::RolledBack(RolledBack {
        step,
        reason,
        state_hash: report.state_hash,
        priority_player: report.priority_player,
    }))
}

/// An illegal step: where and why.
type Stop = (CastStep, StopReason);

/// Steps 1-5 on the live state of `txn`: the stack object and proposal, or the failed step.
///
/// Step 2 asks `CHOOSE_MODES` (modal only), then `CHOOSE_COSTS_AND_X`; when the cost spec
/// lists an alternative or additional cost, a second `CHOOSE_COSTS_AND_X` follows only when
/// [`CastState::symbol_slots`] returns slots for the costs chosen in the first, and asks those
/// symbols (CR 601.2b, 118.9; CR-011, see [`choose_costs`]). A choice whose costs carry no such
/// symbol (for example a symbol-free alternative cost) gets one request, so callers must not
/// expect a fixed two-request sequence.
fn run<S: CastState>(
    txn: &mut Transactions<S>,
    ctx: &mut ChoiceContext<'_>,
    req: &CastRequest,
    hints: &CostHints<S>,
) -> Result<Result<(ObjectId, Proposal), Stop>, Interrupt> {
    // CR 601.2a, 602.2a: step 1, the object goes on the stack; no check happens here.
    let stack_object = txn.state_mut().put_on_stack(req);
    let state = txn.state();

    // CR 601.2b. X comes before the modes if it says how many there are.
    let by_x = state.modes_by_x(req);
    let early = if by_x.is_some() {
        let spec = state.cost_spec(req, &[]);
        let mut costs = choose_costs(state, ctx, req, stack_object, &[], &spec, hints)?;
        costs.x = state.paid_x(req, &[], &costs).or(costs.x);
        Some(costs)
    } else {
        None
    };
    let chooser = txn.state_mut().mode_chooser(ctx, req, stack_object)?;
    let state = txn.state();
    let mut mode_spec = state.mode_spec(req);
    if let (Some(exact), Some(costs), Some(spec)) = (by_x, &early, &mut mode_spec) {
        let x = u32::try_from(costs.x.unwrap_or(0)).unwrap_or(u32::MAX);
        if exact && x > spec.max {
            return Ok(Err((CastStep::Choices, StopReason::NoLegalMode)));
        }
        spec.max = spec.max.min(x);
        spec.min = if exact { x } else { 0 };
    }

    // CR 601.2b, 700.2: step 2, the modes.
    let modes = match mode_spec {
        Some(spec) if by_x.is_some() && spec.max == 0 => Vec::new(),
        Some(spec) => match ask_modes(
            state,
            ctx,
            req,
            stack_object,
            &spec,
            (hints.entwine.as_deref(), chooser),
        )? {
            Some(modes) => modes,
            None => return Ok(Err((CastStep::Choices, StopReason::NoLegalMode))),
        },
        None => Vec::new(),
    };

    // CR 601.2b, 118.9: step 2, the costs, X and the symbols of the costs that will be paid.
    let costs = if let Some(costs) = early {
        costs
    } else {
        let spec = state.cost_spec(req, &modes);
        let mut costs = choose_costs(state, ctx, req, stack_object, &modes, &spec, hints)?;
        costs.x = state.paid_x(req, &modes, &costs).or(costs.x);
        costs
    };

    txn.state_mut()
        .choose_cost_objects(ctx, req, stack_object, &costs)?;
    let state = txn.state();
    if state.cost_objects_missing(stack_object) {
        return Ok(Err((CastStep::Choices, StopReason::UnpayableCost)));
    }

    // CR 601.2c: step 3, the targets.
    let mut slots = Vec::new();
    for (i, slot) in state.target_slots(req, &modes, &costs).iter().enumerate() {
        let legal = legal_candidates(state, req, stack_object, slot);
        if usize_to_u64(legal.len()) < slot.min {
            return Ok(Err((
                CastStep::Targets,
                StopReason::MissingTarget { slot: i },
            )));
        }
        if slot.max < slot.min {
            return Err(DefinitionError::new(format!(
                "target slot {i} has max {} below min {}",
                slot.max, slot.min
            ))
            .into());
        }
        slots.push(slot_request(slot, legal));
    }
    if state.draws_targets(req) {
        for slot in &mut slots {
            let mut drawn = Vec::new();
            for _ in 0..slot.min {
                let at = txn.state_mut().draw_below(usize_to_u64(slot.legal.len()));
                let at = usize::try_from(at).unwrap_or(0);
                if at < slot.legal.len() {
                    drawn.push(slot.legal.remove(at));
                }
            }
            drawn.sort_unstable();
            slot.legal = drawn;
        }
    }
    let state = txn.state();
    demand_targets(state, ctx, req, stack_object, &mut slots)?;
    let mut settled = Vec::new();
    let targets = if slots.is_empty() {
        Vec::new()
    } else {
        if slots.iter().any(|slot| slot.previous.is_some())
            && TargetSlot::minimum_answer(&slots).is_none()
        {
            return Ok(Err((
                CastStep::Targets,
                StopReason::MissingTarget {
                    slot: slots.iter().position(|s| s.previous.is_some()).unwrap_or(0),
                },
            )));
        }
        match ask_each_chooser(
            state,
            ctx,
            req,
            stack_object,
            (&modes, &costs),
            slots,
            &mut settled,
        )? {
            Ok(targets) => targets,
            Err(slot) => {
                return Ok(Err((CastStep::Targets, StopReason::MissingTarget { slot })));
            }
        }
    };
    for (slot, player) in settled {
        txn.state_mut().settle_chooser(stack_object, slot, player);
    }
    let state = txn.state();

    // CR 601.2d: step 4, the division.
    let mut proposal = Proposal {
        modes,
        costs,
        targets,
        division: None,
    };
    for (slot, total) in state.division_groups(req, &proposal) {
        let mut seen = BTreeSet::new();
        let groups = if let Some(i) = slot {
            let group = proposal
                .targets
                .get(i)
                .ok_or_else(|| procedure_error(format!("unknown division slot {i}")))?;
            std::slice::from_ref(group)
        } else {
            proposal.targets.as_slice()
        };
        let recipients: Vec<ChoiceTarget> = groups
            .iter()
            .flatten()
            .copied()
            .filter(|t| seen.insert(*t))
            .collect();
        if !recipients.is_empty() {
            if total < usize_to_u64(recipients.len()) {
                return Ok(Err((
                    CastStep::Division,
                    StopReason::DivisionImpossible {
                        total,
                        recipients: recipients.len(),
                    },
                )));
            }
            proposal
                .division
                .get_or_insert_with(Vec::new)
                .extend(ask_division(ctx, req, stack_object, total, &recipients)?);
        }
    }

    // CR 601.2e, 101.2: step 5, the fully specified proposal; no 601.3a leniency here.
    for entry in action_prohibitions(state.rule_set(), req) {
        if state.prohibition_applies(entry, req, stack_object, &proposal) {
            return Ok(Err((
                CastStep::Legality,
                StopReason::ProposalProhibited { by: entry.id },
            )));
        }
    }
    if !state.proposal_combination_legal(req, stack_object, &proposal) {
        return Ok(Err((CastStep::Legality, StopReason::CombinationIllegal)));
    }
    Ok(Ok((stack_object, proposal)))
}

// ---------------------------------------------------------------------------------------------
// Prohibitions on the action (CR 601.3, 601.2e)
// ---------------------------------------------------------------------------------------------

/// The `"zone"` filter parameter (#49 convention).
const PARAM_ZONE: &str = "zone";
/// The `"object"` filter parameter (#49 convention).
const PARAM_OBJECT: &str = "object";

/// The `PROHIBITION` entries applying to `req.caster` whose `"action"` is the request's action
/// and whose `"zone"` / `"object"` filters admit `req.object`, in application order
/// (CR 601.3, 101.2). The host reports no zone, so an entry with a `"zone"` parameter matches
/// nothing (R12: any malformed `"object"` matches nothing).
fn action_prohibitions<'a>(
    rules: &'a RuleSet,
    req: &'a CastRequest,
) -> impl Iterator<Item = &'a RuleEntry> + 'a {
    let action = match req.kind {
        CastKind::Spell { .. } => ACTION_CAST,
        CastKind::Ability { .. } => ACTION_ACTIVATE,
    };
    rules
        .applying(RuleKind::Prohibition, req.caster)
        .filter(move |e| {
            let params = &e.modification.params;
            e.action() == Some(action)
                && !params.contains_key(PARAM_ZONE)
                && params
                    .get(PARAM_OBJECT)
                    .is_none_or(|v| v.as_u64() == Some(req.object.get()))
        })
}

// ---------------------------------------------------------------------------------------------
// Targeting rules (CR 115, 702.11, 702.16, 702.18, 101.2)
// ---------------------------------------------------------------------------------------------

/// The parameter of a `TARGETING_RULE` about spells and abilities that can target only one subtype.
pub(crate) const ONLY_TARGETS: &str = "onlyTargets";

/// A `TARGETING_RULE` keyword.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keyword {
    Hexproof,
    Shroud,
    Protection,
    Other,
}

/// What an applicable `TARGETING_RULE` entry does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetingEffect {
    Prohibit,
    IgnoreHexproof,
    IgnoreShroud,
}

/// A parsed `TARGETING_RULE` entry: its keyword and effect; `None` from [`parse_targeting`]
/// when the entry is malformed (it matches nothing, R12).
#[derive(Clone, Copy)]
struct Targeting {
    keyword: Keyword,
    effect: TargetingEffect,
}

/// Reads an optional string parameter: `Ok(None)` absent, `Err(())` of the wrong type.
fn opt_str<'a>(entry: &'a RuleEntry, key: &str) -> Result<Option<&'a str>, ()> {
    match entry.modification.params.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(()),
    }
}

/// Reads an optional unsigned integer parameter: `Ok(None)` absent, `Err(())` otherwise.
fn opt_u64(entry: &RuleEntry, key: &str) -> Result<Option<u64>, ()> {
    match entry.modification.params.get(key) {
        None => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or(()),
    }
}

/// Parses the keyword and effect of a `TARGETING_RULE` entry (R12: unknown values give `None`).
fn parse_targeting(entry: &RuleEntry) -> Option<Targeting> {
    let keyword = match opt_str(entry, "keyword").ok()?? {
        "HEXPROOF" => Keyword::Hexproof,
        "SHROUD" => Keyword::Shroud,
        "PROTECTION" => Keyword::Protection,
        "OTHER" => Keyword::Other,
        _ => return None,
    };
    let effect = match opt_str(entry, "effect").ok()?.unwrap_or("PROHIBIT") {
        "PROHIBIT" => TargetingEffect::Prohibit,
        "IGNORE_HEXPROOF" => TargetingEffect::IgnoreHexproof,
        "IGNORE_SHROUD" => TargetingEffect::IgnoreShroud,
        _ => return None,
    };
    Some(Targeting { keyword, effect })
}

/// Whether the target filter of `entry` (`"target_object"` / `"target_player"`, `"sources"`,
/// `"quality"`, `"source_player"`) admits `target` for this cast (CR 702.11b-d, 702.16a-b,
/// 702.16k, 702.18a). Any malformed parameter admits nothing (R12).
fn filter_admits<S: CastState>(
    state: &S,
    entry: &RuleEntry,
    req: &CastRequest,
    stack_object: ObjectId,
    target: ChoiceTarget,
) -> bool {
    let protected = match (
        opt_u64(entry, "target_object"),
        opt_u64(entry, "target_player"),
    ) {
        (Ok(Some(o)), Ok(None)) => ChoiceTarget::Object(ObjectId::new(o)),
        (Ok(None), Ok(Some(p))) => ChoiceTarget::Player(PlayerId::new(p)),
        _ => return false,
    };
    if protected != target {
        return false;
    }
    // CR 115.1, 115.10. A rule can apply to spells but not
    // abilities (or vice versa), independently of the source quality.
    match opt_str(entry, "sourceKind") {
        Ok(None) => (),
        Ok(Some("SPELL")) if matches!(req.kind, CastKind::Spell { .. }) => (),
        Ok(Some("ABILITY")) if matches!(req.kind, CastKind::Ability { .. }) => (),
        Ok(Some("SPELL_OR_ACTIVATED_ABILITY"))
            if matches!(req.kind, CastKind::Spell { .. }) || state.is_activation(req) => {}
        _ => return false,
    }
    // CR 702.11b-c: hexproof applies only to spells and abilities an opponent controls.
    match opt_str(entry, "sources") {
        Ok(None | Some("ANY")) => {}
        // CR 109.5. "Your opponents" on an Aura uses the Aura's
        // controller even when it enchants an opponent's permanent.
        Ok(Some("RULE_OPPONENTS")) if state.are_opponents(req.caster, entry.controller) => (),
        Ok(Some("OPPONENTS")) => {
            if !state.are_opponents(req.caster, state.target_controller(target)) {
                return false;
            }
        }
        _ => return false,
    }
    // CR 702.11d, 702.16a-b: "from [quality]" applies only to sources with the quality.
    match opt_str(entry, "quality") {
        Ok(None) => {}
        Ok(Some(q)) => {
            if !state.source_has_quality(req, stack_object, q) {
                return false;
            }
        }
        Err(()) => return false,
    }
    // CR 115.1. Only what can target nothing but objects of the subtype.
    match opt_str(entry, ONLY_TARGETS) {
        Ok(None) => {}
        Ok(Some(word)) if state.targets_only(req, word) => {}
        _ => return false,
    }
    // CR 702.16k: protection from a player.
    match opt_u64(entry, "source_player") {
        Ok(None) => true,
        Ok(Some(p)) => p == req.caster.get(),
        Err(()) => false,
    }
}

/// Whether a prohibition that states `players` names the player who targets (REQ-DSL-013). One
/// that states none is about everyone; `"sources"` and `"source_player"` narrow it.
fn names_caster(entry: &RuleEntry, caster: PlayerId) -> bool {
    !entry.modification.params.contains_key("players") || entry.applies_to(caster)
}

/// Whether `target` is a legal target for this cast as far as the `TARGETING_RULE` entries say
/// (CR 101.2, 702.11e): no applicable `PROHIBIT` entry remains after `IGNORE_HEXPROOF`
/// permissions suppress the hexproof ones. The result is independent of entry order.
pub(crate) fn targeting_allows<S: CastState>(
    state: &S,
    req: &CastRequest,
    stack_object: ObjectId,
    target: ChoiceTarget,
) -> bool {
    let entries = state.rule_set().entries(RuleKind::TargetingRule);
    let applicable: Vec<(&RuleEntry, Targeting)> = entries
        .iter()
        .filter_map(|e| parse_targeting(e).map(|t| (e, t)))
        .filter(|(e, t)| t.effect != TargetingEffect::Prohibit || names_caster(e, req.caster))
        .filter(|(e, _)| filter_admits(state, e, req, stack_object, target))
        .collect();
    // CR 702.11e: "as though it didn't have hexproof" (only for the caster it modifies).
    let ignored = |effect| {
        let mut granted = applicable.iter();
        granted.any(|(e, t)| t.effect == effect && e.applies_to(req.caster))
    };
    let ignore_hexproof = ignored(TargetingEffect::IgnoreHexproof);
    // CR 702.18a. The same for shroud.
    let ignore_shroud = ignored(TargetingEffect::IgnoreShroud);
    // CR 101.2: any remaining "can't" wins.
    !applicable.iter().any(|(_, t)| {
        t.effect == TargetingEffect::Prohibit
            && !(ignore_hexproof && t.keyword == Keyword::Hexproof)
            && !(ignore_shroud && t.keyword == Keyword::Shroud)
    })
}

/// CR 101.2, 601.2c. The targets of which the player has to choose at least one, for each source
/// of a `TARGETING_RULE` with the effect `REQUIRE`. Equal sets count once.
fn required_targets<S: CastState>(state: &S, req: &CastRequest) -> Vec<BTreeSet<ChoiceTarget>> {
    let mut found: BTreeMap<Option<ObjectId>, BTreeSet<ChoiceTarget>> = BTreeMap::new();
    for e in state.rule_set().entries(RuleKind::TargetingRule) {
        if opt_str(e, "effect") == Ok(Some("REQUIRE"))
            && e.applies_to(req.caster)
            && let Ok(Some(id)) = opt_u64(e, "target_object")
        {
            let one = ChoiceTarget::Object(ObjectId::new(id));
            found.entry(e.source).or_default().insert(one);
        }
    }
    let sets: BTreeSet<_> = found.into_values().collect();
    sets.into_iter().collect()
}

/// CR 101.2, 601.2c. Makes one slot take a target that a rule requires, if one can. The player
/// says which slot if there are several.
fn demand_targets<S: CastState>(
    state: &S,
    ctx: &mut ChoiceContext<'_>,
    req: &CastRequest,
    stack_object: ObjectId,
    slots: &mut [TargetSlot],
) -> Result<(), Interrupt> {
    for some in required_targets(state, req) {
        let met = |s: &TargetSlot| {
            s.min > 0 && !s.legal.is_empty() && s.legal.iter().all(|t| some.contains(t))
        };
        if slots.iter().any(met) {
            continue;
        }
        let free = |s: &TargetSlot| s.constraint.is_none() && s.groups.is_empty();
        let able: Vec<usize> = (0..slots.len())
            .filter(|&i| {
                let s = &slots[i];
                s.max > 0
                    && s.previous.is_none()
                    && (free(s) || s.max == 1)
                    && s.legal.iter().any(|t| some.contains(t))
            })
            .collect();
        let at = match able.as_slice() {
            [] => continue,
            [one] => *one,
            several => {
                let words: Vec<String> = several
                    .iter()
                    .map(|i| format!("Target {}", i + 1))
                    .collect();
                let first = ChoiceValue::Text(words[0].clone());
                let r = request(
                    ctx,
                    req,
                    ChoiceType::ChooseOptionOrValue,
                    "CR 601.2c",
                    stack_object,
                    (1, 1),
                    ChoiceResponse::SubmitChoiceValue { value: first },
                    ChoiceOptions::Enumerated(
                        (words.iter().cloned()).map(ChoiceOption::Text).collect(),
                    ),
                    ChoicePayload::ChooseOptionOrValue {
                        option_type: "TARGET_SLOT".into(),
                        allowed: AllowedValues::Texts(words.clone()),
                    },
                );
                let named = match ask_checked(ctx, r)? {
                    ChoiceResponse::SubmitChoiceValue {
                        value: ChoiceValue::Text(word),
                    } => words.iter().position(|w| *w == word),
                    other => return Err(unexpected(&other, ChoiceType::ChooseOptionOrValue)),
                };
                match named.and_then(|n| several.get(n)) {
                    Some(at) => *at,
                    None => return Err(procedure_error("unknown target slot".into())),
                }
            }
        };
        let slot = &mut slots[at];
        slot.min = slot.min.max(1);
        if slot.max == 1 {
            slot.legal.retain(|t| some.contains(t));
        } else {
            slot.constraint = Some(crate::choice::TargetConstraint::Includes(some));
        }
    }
    Ok(())
}

/// The legal candidates of a slot, ascending without duplicates (R3): the predicate
/// candidates, minus the stack object itself (CR 115.5), minus those a targeting rule forbids
/// (CR 115.2-115.4 are the host's predicate; CR 702.11, 702.16, 702.18). Ward is not checked
/// here (it is a triggered ability).
pub(crate) fn legal_candidates<S: CastState>(
    state: &S,
    req: &CastRequest,
    stack_object: ObjectId,
    slot: &TargetSlotSpec,
) -> Vec<ChoiceTarget> {
    let set: BTreeSet<ChoiceTarget> = slot.candidates.iter().copied().collect();
    let mut legal: Vec<_> = set
        .into_iter()
        .filter(|&t| t != ChoiceTarget::Object(stack_object))
        .filter(|&t| targeting_allows(state, req, stack_object, t))
        .collect();
    if !slot.groups.is_empty() {
        legal = TargetSlot {
            min: slot.min,
            max: slot.max,
            legal,
            distinct_groups: slot.distinct_groups,
            constraint: slot.constraint.clone(),
            previous: slot.previous,
            groups: slot.groups.clone(),
            current: vec![],
        }
        .constrain()
        .legal;
    }
    legal
}

// ---------------------------------------------------------------------------------------------
// The asks (CR 601.2b-601.2d)
// ---------------------------------------------------------------------------------------------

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

/// A request with the fields every ask of this procedure shares (`hidden: false`, no reveal).
#[allow(
    clippy::too_many_arguments,
    reason = "a plain constructor of the request struct's fields"
)]
fn request(
    ctx: &ChoiceContext<'_>,
    req: &CastRequest,
    choice_type: ChoiceType,
    cr: &str,
    stack_object: ObjectId,
    (min, max): (u64, u64),
    default_on_timeout: ChoiceResponse,
    options: ChoiceOptions,
    payload: ChoicePayload,
) -> PendingChoiceRequest {
    PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser: req.caster,
        choice_type,
        reason: ChoiceReason {
            cr: cr.to_owned(),
            source: Some(stack_object),
        },
        min,
        max,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout,
        options,
        payload,
    }
}

/// The most [`CastState::target_slots`] calls the legality check of one mode may make before the
/// costs are chosen, over the full product of alternative cost, additional-cost subset and X
/// (CR-013, CR-014; R12: untrusted card data cannot force more).
pub(crate) const PROBE_BUDGET: usize = 4096;

/// The number of X values the mode probe tries for `x_range` (CR 601.2b, 107.3a; CR-014):
/// `hi - lo + 1` for `Some((lo, hi))` with `lo <= hi`, and 1 for `None` (the probe has no X) or
/// for `lo > hi` (the single value `lo`). `None` when the count does not fit a `usize` (for
/// example `0..=u64::MAX`, 2^64 values): over any budget. Computed without overflow.
fn x_count(x_range: Option<(u64, u64)>) -> Option<usize> {
    match x_range {
        Some((lo, hi)) if lo <= hi => (hi - lo)
            .checked_add(1)
            .and_then(|n| usize::try_from(n).ok()),
        _ => Some(1),
    }
}

/// The number of probes of the exhaustive product for `alternatives` alternative costs,
/// `additional` additional costs and `x_values` X values ([`x_count`]),
/// `(alternatives + 1) * 2^additional * x_values`, when it fits the [`PROBE_BUDGET`] (CR-013,
/// CR-014); `None` when it exceeds it. Computed without overflow: a shift by `usize::BITS - 1`
/// or more, or an overflowing product, is over budget.
fn probe_count(alternatives: usize, additional: usize, x_values: usize) -> Option<usize> {
    let bits = usize::try_from(usize::BITS).unwrap_or(usize::MAX);
    if additional >= bits.saturating_sub(1) {
        return None;
    }
    alternatives
        .checked_add(1)
        .and_then(|a| a.checked_mul(1usize << additional))
        .and_then(|p| p.checked_mul(x_values))
        .filter(|&p| p <= PROBE_BUDGET)
}

/// The additional-cost subset of bit mask `mask` over `n` additional costs: the indices `i < n`
/// whose bit is set, ascending (CR-013).
fn subset_from_mask(n: usize, mask: usize) -> Vec<u32> {
    (0..n)
        .filter(|&i| mask & (1usize << i) != 0)
        .filter_map(|i| u32::try_from(i).ok())
        .collect()
}

/// Whether mode `mode` (original index) can be chosen (CR 700.2a: a mode that would be illegal
/// can't be chosen): some cost configuration gives every target slot of the mode alone at least
/// its minimum of legal candidates (CR 601.2c: a spell may require targets, or alternative
/// targets, only when an alternative or additional cost was chosen; CR 601.2b, 107.3a: X is
/// announced before targets, so a target restriction can depend on it; CR-014, amending CR-012
/// and CR-013).
///
/// When the exhaustive product fits the [`PROBE_BUDGET`] ([`probe_count`]), it probes, in order
/// and stopping at the first success: the normal cost then each alternative cost of
/// `cost_spec(req, &[mode])` (outermost), each combined with EVERY additional-cost subset in
/// ascending bit-mask order (middle, the empty subset first, [`subset_from_mask`]), each combined
/// with EVERY X value of the range in ascending order (innermost; `x: None` without an X range,
/// the single value `lo` for a range with `lo > hi`), no symbol options and no harmonize
/// creature. That is at most [`PROBE_BUDGET`] calls of [`CastState::target_slots`]; a spell with
/// no alternative cost, no additional cost and at most one X value makes exactly one.
///
/// Over the budget (including an X range too wide to enumerate) no legality claim can be proved
/// either way within it, so the mode is offered without any call: the CR 601.2c check of step 3
/// with the costs and X the player actually chose rolls the cast back (CR 601.2, 734.1) with
/// [`StopReason::MissingTarget`] if that choice leaves a slot without enough legal candidates.
/// No legal mode is ever omitted.
fn mode_legal<S: CastState>(
    state: &S,
    req: &CastRequest,
    stack_object: ObjectId,
    mode: u32,
) -> bool {
    if state.mode_spent(req, mode) {
        return false;
    }
    let spec = state.cost_spec(req, &[mode]);
    let n = spec.additional_costs.len();
    let within_budget =
        x_count(spec.x_range).and_then(|xs| probe_count(spec.alternative_costs.len(), n, xs));
    if within_budget.is_none() {
        // CR-013, CR-014: over the budget, offered; step 3 decides (CR 601.2c, 734.1).
        return true;
    }
    // CR 601.2b, 107.3a: the X values the player could announce, ascending (CR-014): X = lo +
    // step for step in 0..=x_steps (`lo` alone for lo > hi; `None` without an X range). The range
    // was bounded by `x_count` above, so this enumerates at most PROBE_BUDGET values, and
    // `lo + step <= hi` cannot overflow.
    let x_steps = match spec.x_range {
        Some((lo, hi)) if lo <= hi => hi - lo,
        _ => 0,
    };
    let x_at = |step: u64| spec.x_range.map(|(lo, _)| lo.saturating_add(step));
    let alternatives = core::iter::once(None)
        .chain((0..spec.alternative_costs.len()).filter_map(|i| u32::try_from(i).ok().map(Some)));
    for alternative in alternatives {
        // `n < usize::BITS - 1` was checked by `probe_count`.
        for mask in 0..1usize << n {
            let additional = subset_from_mask(n, mask);
            for step in 0..=x_steps {
                let probe = CostChoice {
                    alternative,
                    additional: additional.clone(),
                    x: x_at(step),
                    symbol_options: Vec::new(),
                    harmonize: None,
                };
                let legal = state.target_slots(req, &[mode], &probe).iter().all(|s| {
                    usize_to_u64(legal_candidates(state, req, stack_object, s).len()) >= s.min
                });
                if legal {
                    return true;
                }
            }
        }
    }
    false
}

/// CR 601.2b, 700.2a, 700.2d: asks the modes among the legal ones ([`mode_legal`]: legal under
/// at least one cost configuration and X value of the exhaustive probe, or offered because the
/// probe would exceed the [`PROBE_BUDGET`]; CR-013, CR-014) and returns the chosen ORIGINAL indices, ascending; `None`
/// when too few modes can be chosen.
fn ask_modes<S: CastState>(
    state: &S,
    ctx: &mut ChoiceContext<'_>,
    req: &CastRequest,
    stack_object: ObjectId,
    spec: &ModeSpec,
    (entwine, chooser): (Option<&str>, PlayerId),
) -> Result<Option<Vec<u32>>, Interrupt> {
    // CR 700.2a: an illegal mode can't be chosen; the request lists only the legal ones.
    let available: Vec<u32> = (0..spec.labels.len())
        .filter_map(|i| u32::try_from(i).ok())
        .filter(|&m| mode_legal(state, req, stack_object, m))
        .collect();
    let k = usize_to_u64(available.len());
    let min = u64::from(spec.min);
    let max = if spec.repeats_allowed {
        u64::from(spec.max)
    } else {
        u64::from(spec.max).min(k)
    };
    if available.is_empty() && min == 0 {
        return Ok(Some(vec![]));
    }
    if available.is_empty() || (!spec.repeats_allowed && k < min) || max < min {
        return Ok(None);
    }
    // Entwine can select every printed mode or leave the ordinary
    // choice intact. Never widen a one-mode prompt to permit partial sets.
    if let Some(label) = entwine
        && available.len() == spec.labels.len()
        && k > max
    {
        let offer = CostSpec {
            additional_costs: vec![label.to_owned()],
            ..CostSpec::default()
        };
        if !ask_costs(ctx, req, stack_object, &offer, None, vec![], vec![])?
            .additional
            .is_empty()
        {
            return Ok(Some(available));
        }
    }
    let pick = |list: &[String]| -> Vec<String> {
        available
            .iter()
            .filter_map(|&m| list.get(u32_to_usize(m)).cloned())
            .collect()
    };
    let labels = pick(&spec.labels);
    let mode_costs = pick(&spec.mode_costs);
    let default: Vec<u32> = (0..min)
        .map(|i| u32::try_from(i % k).unwrap_or(0))
        .collect();
    let options = if mode_answers_capped(k, min, max, spec.repeats_allowed) < ENUMERATION_LIMIT {
        ChoiceOptions::Enumerated(
            (0..available.len())
                .filter_map(|i| u32::try_from(i).ok())
                .map(ChoiceOption::Mode)
                .collect(),
        )
    } else {
        ChoiceOptions::Validator(ValidatorContract {
            min,
            max,
            rule: ValidatorRule::Modes {
                count: k,
                repeats_allowed: spec.repeats_allowed,
            },
        })
    };
    let mut r = request(
        ctx,
        req,
        ChoiceType::ChooseModes,
        "CR 601.2b",
        stack_object,
        (min, max),
        ChoiceResponse::SelectModes { modes: default },
        options,
        ChoicePayload::ChooseModes {
            labels,
            repeats_allowed: spec.repeats_allowed,
            mode_costs,
        },
    );
    r.chooser = chooser;
    match ask_checked(ctx, r)? {
        ChoiceResponse::SelectModes { modes } => {
            // CR 700.2d: a repeated mode counts once per choice, in printed order.
            let mut chosen = Vec::with_capacity(modes.len());
            for m in modes {
                let original = available
                    .get(u32_to_usize(m))
                    .copied()
                    .ok_or_else(|| procedure_error(format!("mode index {m} is out of range")))?;
                chosen.push(original);
            }
            chosen.sort_unstable();
            Ok(Some(chosen))
        }
        other => Err(unexpected(&other, ChoiceType::ChooseModes)),
    }
}

/// CR 107.3, 601.2b. Asks which of the values that the text allows X has.
fn ask_fixed_x(
    ctx: &mut ChoiceContext<'_>,
    req: &CastRequest,
    stack_object: ObjectId,
    values: &[u64],
) -> Result<u64, Interrupt> {
    let words: Vec<String> = values.iter().map(ToString::to_string).collect();
    let most = words.last().cloned().unwrap_or_default();
    let r = request(
        ctx,
        req,
        ChoiceType::ChooseOptionOrValue,
        "CR 601.2b",
        stack_object,
        (1, 1),
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(most),
        },
        ChoiceOptions::Enumerated(words.iter().cloned().map(ChoiceOption::Text).collect()),
        ChoicePayload::ChooseOptionOrValue {
            option_type: "X".into(),
            allowed: AllowedValues::Texts(words),
        },
    );
    match ask_checked(ctx, r)? {
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(word),
        } => word
            .parse()
            .map_err(|_| procedure_error("X is not a number".into())),
        other => Err(unexpected(&other, ChoiceType::ChooseOptionOrValue)),
    }
}

/// CR 601.2b, 118.9: the cost choices of step 2 (CR-011).
///
/// When `spec` lists neither an alternative nor an additional cost, one `CHOOSE_COSTS_AND_X`
/// (if it offers anything) carries everything, including the normal cost's symbol slots.
/// Otherwise the first `CHOOSE_COSTS_AND_X` carries no symbol slot; [`CastState::symbol_slots`]
/// then gives the slots of the costs that will be paid and, only when it returns any, a second
/// `CHOOSE_COSTS_AND_X` asks only them; its options replace the first answer's (empty) ones.
/// When it returns none (for example a symbol-free alternative cost), the first request is the
/// only one.
///
/// The questions leave out the additional costs that [`CostHints::payable`] doesn't name. The hints
/// and the returned choice always use the indices of `spec`.
fn choose_costs<S: CastState>(
    state: &S,
    ctx: &mut ChoiceContext<'_>,
    req: &CastRequest,
    stack_object: ObjectId,
    modes: &[u32],
    spec: &CostSpec,
    hints: &CostHints<S>,
) -> Result<CostChoice, Interrupt> {
    let fixed = match spec.x_range {
        Some((lo, hi)) if lo < hi => state.x_values(req),
        _ => vec![],
    };
    let settled;
    let spec = if fixed.is_empty() {
        spec
    } else {
        let x = ask_fixed_x(ctx, req, stack_object, &fixed)?;
        settled = CostSpec {
            x_range: Some((x, x)),
            ..spec.clone()
        };
        &settled
    };
    // CR 601.2b, 107.4e. An assignment that can be paid, if there is one.
    let symbols = |slots: &[Vec<String>], costs: &CostChoice| {
        let choice = slots.iter().any(|slot| slot.len() > 1);
        hints
            .symbols
            .filter(|_| choice)
            .and_then(|choose| choose(state, req, modes, spec, costs))
            .unwrap_or_default()
    };
    let listed: Vec<u32> = match hints.payable {
        Some(payable) if !spec.additional_costs.is_empty() => payable(state, req, modes, spec),
        _ => (0u32..).take(spec.additional_costs.len()).collect(),
    };
    if spec.alternative_costs.is_empty() && listed.is_empty() {
        let asked = CostSpec {
            additional_costs: Vec::new(),
            ..spec.clone()
        };
        return if asked.offers_choice() {
            let costs = CostChoice {
                x: spec.x_range.map(|(lo, _)| lo),
                ..CostChoice::default()
            };
            let named = symbols(&spec.symbol_slots, &costs);
            ask_costs(ctx, req, stack_object, &asked, None, vec![], named)
        } else {
            Ok(CostChoice::default())
        };
    }
    let first = CostSpec {
        symbol_slots: Vec::new(),
        additional_costs: listed
            .iter()
            .filter_map(|&i| spec.additional_costs.get(u32_to_usize(i)).cloned())
            .collect(),
        ..spec.clone()
    };
    let default = hints
        .default
        .and_then(|choose| choose(state, req, modes, spec));
    let additional = hints
        .additional
        .map(|choose| choose(state, req, modes, spec, default))
        .unwrap_or_default();
    let additional = (0u32..)
        .zip(&listed)
        .filter(|(_, i)| additional.contains(i))
        .map(|(at, _)| at)
        .collect();
    let mut costs = ask_costs(ctx, req, stack_object, &first, default, additional, vec![])?;
    for at in &mut costs.additional {
        *at = *listed
            .get(u32_to_usize(*at))
            .ok_or_else(|| procedure_error(format!("additional cost {at} is out of range")))?;
    }
    let slots = state.symbol_slots(req, modes, &costs);
    if !slots.is_empty() {
        let named = symbols(&slots, &costs);
        let only = CostSpec {
            symbol_slots: slots,
            ..CostSpec::default()
        };
        costs.symbol_options =
            ask_costs(ctx, req, stack_object, &only, None, vec![], named)?.symbol_options;
    }
    Ok(costs)
}

/// The options of a `CHOOSE_COSTS_AND_X` request for `spec`: the building blocks of an answer
/// when fewer than [`ENUMERATION_LIMIT`] answers exist and every X value fits a
/// [`ChoiceOption::Number`]; otherwise a payload validator (lossless: the payload carries the
/// `u64` X range).
fn cost_options(spec: &CostSpec) -> ChoiceOptions {
    let x_fits = spec.x_range.is_none_or(|(_, hi)| i64::try_from(hi).is_ok());
    if !x_fits || cost_answers_capped(spec) >= ENUMERATION_LIMIT {
        return ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        });
    }
    // The building blocks of an answer (decision "#52 FP-050 — Choice request shapes").
    let mut items: Vec<ChoiceOption> = Vec::new();
    items.extend(
        spec.alternative_costs
            .iter()
            .cloned()
            .map(ChoiceOption::Text),
    );
    items.extend(
        spec.additional_costs
            .iter()
            .cloned()
            .map(ChoiceOption::Text),
    );
    if let Some((lo, hi)) = spec.x_range {
        // Every value fits: `hi` was checked above.
        items.extend(
            (lo..=hi)
                .filter_map(|x| i64::try_from(x).ok())
                .map(ChoiceOption::Number),
        );
    }
    for slot in &spec.symbol_slots {
        items.extend(slot.iter().cloned().map(ChoiceOption::Text));
    }
    items.extend(
        spec.harmonize_candidates
            .iter()
            .copied()
            .map(ChoiceOption::Object),
    );
    ChoiceOptions::Enumerated(items)
}

/// CR 601.2b: asks one `CHOOSE_COSTS_AND_X` for `spec` (the alternative cost, at most one, the
/// additional costs, X, the symbol options and the harmonize creature, as far as `spec` lists
/// them) and returns the checked answer. The default answer has the alternative cost and the
/// harmonize creature of `default` ([`CostHints::default`]), otherwise the normal cost.
/// A paired cost defaults to a payable branch. Truly optional costs are omitted. The default takes
/// the options `symbols` if they fit the slots, otherwise the first option of each.
fn ask_costs(
    ctx: &mut ChoiceContext<'_>,
    req: &CastRequest,
    stack_object: ObjectId,
    spec: &CostSpec,
    default: Option<(u32, Option<ObjectId>)>,
    additional: Vec<u32>,
    symbols: Vec<u32>,
) -> Result<CostChoice, Interrupt> {
    if let Some((lo, hi)) = spec.x_range
        && lo > hi
    {
        return Err(DefinitionError::new(format!("the X range {lo}..={hi} is empty")).into());
    }
    if spec.symbol_slots.iter().any(Vec::is_empty) {
        return Err(DefinitionError::new("a cost-symbol slot has no option").into());
    }
    let (alternative, harmonize) = default.unzip();
    let fits = symbols.len() == spec.symbol_slots.len()
        && symbols
            .iter()
            .zip(&spec.symbol_slots)
            .all(|(&option, slot)| u32_to_usize(option) < slot.len());
    let symbol_options = if fits {
        symbols
    } else {
        vec![0; spec.symbol_slots.len()]
    };
    let default = ChoiceResponse::ConfigureCosts {
        alternative,
        additional,
        x: spec.x_range.map(|(lo, _)| lo),
        symbol_options,
        harmonize: harmonize.flatten(),
    };
    let r = request(
        ctx,
        req,
        ChoiceType::ChooseCostsAndX,
        "CR 601.2b",
        stack_object,
        (1, 1),
        default,
        cost_options(spec),
        ChoicePayload::ChooseCostsAndX {
            alternative_costs: spec.alternative_costs.clone(),
            additional_costs: spec.additional_costs.clone(),
            x_range: spec.x_range,
            symbol_slots: spec.symbol_slots.clone(),
            harmonize_candidates: spec.harmonize_candidates.clone(),
        },
    );
    match ask_checked(ctx, r)? {
        ChoiceResponse::ConfigureCosts {
            alternative,
            mut additional,
            x,
            symbol_options,
            harmonize,
        } => {
            additional.sort_unstable();
            Ok(CostChoice {
                alternative,
                additional,
                x,
                symbol_options,
                harmonize,
            })
        }
        other => Err(unexpected(&other, ChoiceType::ChooseCostsAndX)),
    }
}

/// The request for one slot with these legal targets.
fn slot_request(slot: &TargetSlotSpec, legal: Vec<ChoiceTarget>) -> TargetSlot {
    TargetSlot {
        distinct_groups: slot.distinct_groups,
        constraint: slot.constraint.clone(),
        previous: slot.previous,
        groups: slot.groups.clone(),
        min: slot.min,
        max: slot.max.min(usize_to_u64(legal.len())),
        legal,
        current: Vec::new(),
    }
    .constrain()
}

/// CR 601.2c. Asks for the targets in slot order: the caster for their slots together, and
/// another chooser for a slot of theirs alone. Of several players the caster picks one who can
/// choose. Those players are added to `settled`. Gives the slot nobody can fill as the error.
#[allow(clippy::type_complexity, reason = "one list per slot, or a slot")]
fn ask_each_chooser<S: CastState>(
    state: &S,
    ctx: &mut ChoiceContext<'_>,
    req: &CastRequest,
    stack_object: ObjectId,
    (modes, costs): (&[u32], &CostChoice),
    slots: Vec<TargetSlot>,
    settled: &mut Vec<(usize, PlayerId)>,
) -> Result<Result<Vec<Vec<ChoiceTarget>>, usize>, Interrupt> {
    let mut targets = Vec::new();
    let mut own = Vec::new();
    for (i, slot) in slots.into_iter().enumerate() {
        if state.slot_choosers(req, modes, costs, i, &[]).is_none() {
            own.push(slot);
            continue;
        }
        if !own.is_empty() {
            let asked = std::mem::take(&mut own);
            targets.extend(ask_targets(ctx, req, req.caster, stack_object, asked)?);
        }
        let mut able = Vec::new();
        let choosers = state.slot_choosers(req, modes, costs, i, &targets);
        for player in choosers.unwrap_or_default() {
            let spec = state.slot_chosen_by(req, modes, costs, i, (player, &targets));
            let legal = legal_candidates(state, req, stack_object, &spec);
            let slot = slot_request(&spec, legal);
            if TargetSlot::minimum_answer(std::slice::from_ref(&slot)).is_some() {
                able.push((player, slot));
            }
        }
        let players: Vec<PlayerId> = able.iter().map(|(p, _)| *p).collect();
        let player = match players.as_slice() {
            [] => return Ok(Err(i)),
            [only] => *only,
            [first, ..] => {
                let r = request(
                    ctx,
                    req,
                    ChoiceType::ChoosePlayer,
                    "CR 601.2c",
                    stack_object,
                    (1, 1),
                    ChoiceResponse::SubmitPlayer { player: *first },
                    ChoiceOptions::Enumerated(
                        players.iter().copied().map(ChoiceOption::Player).collect(),
                    ),
                    ChoicePayload::ChoosePlayer {
                        players: players.clone(),
                    },
                );
                match ask_checked(ctx, r)? {
                    ChoiceResponse::SubmitPlayer { player } => player,
                    other => return Err(unexpected(&other, ChoiceType::ChoosePlayer)),
                }
            }
        };
        let Some((_, slot)) = able.into_iter().find(|(p, _)| *p == player) else {
            return Err(procedure_error(
                "the player can't choose the targets".into(),
            ));
        };
        settled.push((i, player));
        targets.extend(ask_targets(ctx, req, player, stack_object, vec![slot])?);
    }
    if !own.is_empty() {
        targets.extend(ask_targets(ctx, req, req.caster, stack_object, own)?);
    }
    Ok(Ok(targets))
}

/// CR 601.2c, 115.3, 115.6: asks one target list per slot; within a slot no repeats, across
/// slots the same target may be chosen again.
fn ask_targets(
    ctx: &mut ChoiceContext<'_>,
    req: &CastRequest,
    chooser: PlayerId,
    stack_object: ObjectId,
    slots: Vec<TargetSlot>,
) -> Result<Vec<Vec<ChoiceTarget>>, Interrupt> {
    let min = slots.iter().fold(0u64, |acc, s| acc.saturating_add(s.min));
    let max = slots.iter().fold(0u64, |acc, s| acc.saturating_add(s.max));
    let default = TargetSlot::minimum_answer(&slots)
        .ok_or_else(|| DefinitionError::new("no compatible target selection".to_owned()))?;
    let options = if target_answers_capped(&slots) < ENUMERATION_LIMIT {
        let all: BTreeSet<ChoiceTarget> =
            slots.iter().flat_map(|s| s.legal.iter().copied()).collect();
        ChoiceOptions::Enumerated(all.into_iter().map(target_option).collect())
    } else {
        ChoiceOptions::Validator(ValidatorContract {
            min,
            max,
            rule: ValidatorRule::Payload,
        })
    };
    let r = request(
        ctx,
        req,
        ChoiceType::ChooseTargets,
        "CR 601.2c",
        stack_object,
        (min, max),
        ChoiceResponse::SelectTargets { targets: default },
        options,
        ChoicePayload::ChooseTargets {
            slots,
            may_keep_illegal: false,
        },
    );
    let r = PendingChoiceRequest { chooser, ..r };
    match ask_checked(ctx, r)? {
        ChoiceResponse::SelectTargets { targets } => Ok(targets
            .into_iter()
            .map(|mut slot| {
                slot.sort_unstable();
                slot
            })
            .collect()),
        other => Err(unexpected(&other, ChoiceType::ChooseTargets)),
    }
}

/// CR 601.2d: asks the division of `total` among `recipients` (distinct, in slot order), at
/// least one each; returns the shares in recipient order. The `C(total - 1, n - 1)` valid
/// answers are enumerated (the recipients) when fewer than [`ENUMERATION_LIMIT`], otherwise a
/// `Division` validator describes them.
fn ask_division(
    ctx: &mut ChoiceContext<'_>,
    req: &CastRequest,
    stack_object: ObjectId,
    total: u64,
    recipients: &[ChoiceTarget],
) -> Result<Vec<(ChoiceTarget, u64)>, Interrupt> {
    let n = usize_to_u64(recipients.len());
    let extra = total.saturating_sub(n);
    let default: Vec<(ChoiceTarget, u64)> = recipients
        .iter()
        .enumerate()
        .map(|(i, &t)| {
            (
                t,
                if i == 0 {
                    1u64.saturating_add(extra)
                } else {
                    1
                },
            )
        })
        .collect();
    let r = request(
        ctx,
        req,
        ChoiceType::DivideValue,
        "CR 601.2d",
        stack_object,
        (n, n),
        ChoiceResponse::SubmitDivision {
            assignments: default,
        },
        division_options(total, recipients),
        ChoicePayload::DivideValue {
            total,
            recipients: recipients.iter().map(|&t| (t, 1)).collect(),
        },
    );
    match ask_checked(ctx, r)? {
        ChoiceResponse::SubmitDivision { assignments } => Ok(recipients
            .iter()
            .map(|&t| {
                let share = assignments
                    .iter()
                    .find(|(a, _)| *a == t)
                    .map_or(0, |(_, s)| *s);
                (t, share)
            })
            .collect()),
        other => Err(unexpected(&other, ChoiceType::DivideValue)),
    }
}

/// The options of a `DIVIDE_VALUE` request (CR 601.2d): the recipients when the number of
/// ways to give each of the `n` recipients at least 1, `C(total - 1, n - 1)`, is below
/// [`ENUMERATION_LIMIT`]; otherwise a `Division` validator. The caller guarantees
/// `total >= n >= 1`.
fn division_options(total: u64, recipients: &[ChoiceTarget]) -> ChoiceOptions {
    let n = usize_to_u64(recipients.len());
    if binomial_capped(total.saturating_sub(1), n.saturating_sub(1)) < ENUMERATION_LIMIT {
        ChoiceOptions::Enumerated(recipients.iter().copied().map(target_option).collect())
    } else {
        ChoiceOptions::Validator(ValidatorContract {
            min: n,
            max: n,
            rule: ValidatorRule::Division {
                total,
                recipients: recipients.iter().map(|&t| (t, 1)).collect(),
            },
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

fn target_option(t: ChoiceTarget) -> ChoiceOption {
    match t {
        ChoiceTarget::Player(p) => ChoiceOption::Player(p),
        ChoiceTarget::Object(o) => ChoiceOption::Object(o),
    }
}

fn procedure_error(text: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(text))
}

fn unexpected(answer: &ChoiceResponse, asked: ChoiceType) -> Interrupt {
    procedure_error(format!(
        "{} does not answer {}",
        answer.wire_name(),
        asked.as_str()
    ))
}

fn txn_error(e: crate::txn::TxnError) -> Interrupt {
    procedure_error(format!("transaction error: {e}"))
}

fn usize_to_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn u32_to_usize(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// `min(C(n, k), ENUMERATION_LIMIT)`.
fn binomial_capped(n: u64, k: u64) -> u64 {
    if k > n {
        return 0;
    }
    let k = k.min(n - k);
    let mut c: u128 = 1;
    for i in 0..k {
        c = c * u128::from(n - i) / u128::from(i + 1);
        if c >= u128::from(ENUMERATION_LIMIT) {
            return ENUMERATION_LIMIT;
        }
    }
    u64::try_from(c).unwrap_or(ENUMERATION_LIMIT)
}

/// `min(number of valid CHOOSE_MODES answers, ENUMERATION_LIMIT)` among `k` modes: sets of
/// `min..=max` distinct modes, or multisets when repeats are allowed (CR 700.2d).
fn mode_answers_capped(k: u64, min: u64, max: u64, repeats: bool) -> u64 {
    let mut sum: u64 = 0;
    let mut j = min;
    while j <= max && sum < ENUMERATION_LIMIT {
        let count = if repeats {
            // Multisets of size j from k kinds: C(k + j - 1, j).
            if k == 0 {
                u64::from(j == 0)
            } else {
                binomial_capped(k.saturating_add(j).saturating_sub(1), j)
            }
        } else {
            binomial_capped(k, j)
        };
        sum = sum.saturating_add(count);
        j += 1;
    }
    sum.min(ENUMERATION_LIMIT)
}

/// `min(number of valid CONFIGURE_COSTS answers, ENUMERATION_LIMIT)`.
fn cost_answers_capped(spec: &CostSpec) -> u64 {
    let mut product: u64 = usize_to_u64(spec.alternative_costs.len()).saturating_add(1);
    let mut mul = |f: u64| {
        product = product.saturating_mul(f).min(ENUMERATION_LIMIT);
    };
    for _ in &spec.additional_costs {
        mul(2);
    }
    if let Some((lo, hi)) = spec.x_range {
        mul(hi.saturating_sub(lo).saturating_add(1));
    }
    for slot in &spec.symbol_slots {
        mul(usize_to_u64(slot.len()));
    }
    mul(usize_to_u64(spec.harmonize_candidates.len()).saturating_add(1));
    product
}

/// `min(number of valid CHOOSE_TARGETS answers, ENUMERATION_LIMIT)`: per slot, the subsets of
/// its legal targets of a size in `min..=max`, multiplied over the slots.
fn target_answers_capped(slots: &[TargetSlot]) -> u64 {
    let mut product: u64 = 1;
    for slot in slots {
        let n = usize_to_u64(slot.legal.len());
        let mut sum: u64 = 0;
        let mut k = slot.min;
        while k <= slot.max && sum < ENUMERATION_LIMIT {
            sum = sum.saturating_add(binomial_capped(n, k));
            k += 1;
        }
        product = product.saturating_mul(sum.min(ENUMERATION_LIMIT));
        if product >= ENUMERATION_LIMIT {
            return ENUMERATION_LIMIT;
        }
    }
    product
}

/// The capped counters, exposed to the unit tests.
#[cfg(test)]
pub(super) mod tests_support {
    /// `min(C(n, k), ENUMERATION_LIMIT)`.
    pub(crate) fn binomial(n: u64, k: u64) -> u64 {
        super::binomial_capped(n, k)
    }

    /// The capped CHOOSE_MODES answer count.
    pub(crate) fn modes(k: u64, min: u64, max: u64, repeats: bool) -> u64 {
        super::mode_answers_capped(k, min, max, repeats)
    }

    /// The per-mode probe budget (CR-013).
    pub(crate) const PROBE_BUDGET: usize = super::PROBE_BUDGET;

    /// The exhaustive probe count when within the budget, else `None` (CR-013, CR-014).
    pub(crate) fn probe_count(
        alternatives: usize,
        additional: usize,
        x_values: usize,
    ) -> Option<usize> {
        super::probe_count(alternatives, additional, x_values)
    }

    /// The number of X values the mode probe tries, `None` when it does not fit (CR-014).
    pub(crate) fn x_count(x_range: Option<(u64, u64)>) -> Option<usize> {
        super::x_count(x_range)
    }

    /// The additional-cost subset of a bit mask, ascending (CR-013).
    pub(crate) fn subset_from_mask(n: usize, mask: usize) -> Vec<u32> {
        super::subset_from_mask(n, mask)
    }
}
