// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Copying spells and abilities on the stack, and changing their targets (REQ-CAST-003;
//! CR 707.10, 707.10c-707.10e, 707.2, 115.7a-115.7f, 115.8).
//!
//! The procedures are deterministic, suspendable
//! ([`ChoiceSession`](crate::choice::ChoiceSession)-style) and card-agnostic: they are written
//! against the narrow host seam [`CopyState`] and never branch on a card id, a card name or any
//! card property (R4).
//!
//! - [`copy_spell_or_ability`] (`COPY_SPELL_OR_ABILITY`, CR 707.10): the copy carries every
//!   decision made for the original (modes, costs, the value of X, targets, division; CR 707.2)
//!   and is put on the stack under the copier's control (and ownership, for a spell). Its
//!   targets are the original's ([`NewTargets::Keep`]), chosen anew by the copier with the
//!   option to keep any original target even if illegal ([`NewTargets::MayChoose`],
//!   CR 707.10c, 115.7d, 115.7e), or one specified new target ([`NewTargets::Specified`],
//!   CR 707.10e).
//! - [`copy_for_each`] (CR 707.10d): one copy for each player or object the original could
//!   target, put on the stack in the copier's order.
//! - [`change_targets`] (`CHANGE_TARGETS`, CR 115.7a-115.7c): "change the target(s)", "change a
//!   target", "change any targets". The modes (CR 115.8) and the division (CR 115.7f) never
//!   change.
//!
//! # A copy is not cast or activated (CR 707.10, 601.2i, 603.2)
//!
//! A copy of a spell isn't cast and a copy of an activated ability isn't activated. The only
//! host mutations are [`CopyState::put_copy_on_stack`] and [`CopyState::retarget`]; the seam has
//! no spell-history, cast, activate or other event hook, and the contract of
//! `put_copy_on_stack` forbids recording spell history and queuing cast or activate triggers.
//! Resolution-time choices are not copied (CR 707.10): [`Proposal`] has no field for them and
//! the procedures invent none.
//!
//! # Copies outside the stack (CR 707.10a, 704.5e)
//!
//! A copy of a spell in a zone other than the stack ceases to exist. That is a state-based
//! action and is implemented in the `sba` module (`sba/perform.rs`), not here.
//!
//! # Determinism
//!
//! Only `Vec`, `BTreeMap` and `BTreeSet`; every candidate list is ascending; request ids come
//! from [`ChoiceContext::next_request_id`] in ask order. Every question of a run is asked before
//! the state is changed, and every change happens inside one [`Transactions`] checkpoint
//! (CR 734), so a suspended or failed run leaves `*state` unchanged and the procedures re-run
//! from the start with replayed answers (R3).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};

use super::announce::{Proposal, TargetSlotSpec};
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceOption, ChoiceOptions, ChoicePayload, ChoiceReason,
    ChoiceResponse, ChoiceTarget, ChoiceType, ENUMERATION_LIMIT, Interrupt, PendingChoiceRequest,
    RequestId, TargetSlot, ValidatorContract, ValidatorRule,
};
use crate::txn::{Transactional, Transactions};

/// Spell or ability on the stack (CR 707.10: a copy of a spell is a spell, a copy of an
/// ability is an ability).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StackObjectKind {
    /// A spell.
    Spell,
    /// An activated or triggered ability.
    Ability,
}

/// The host's view of one object on the stack (the original being copied or retargeted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackObjectView {
    /// Its id.
    pub id: ObjectId,
    /// Spell or ability.
    pub kind: StackObjectKind,
    /// Its controller.
    pub controller: PlayerId,
    /// Every decision made for it: modes, costs/X, current targets, division.
    pub proposal: Proposal,
}

/// The host seam of the copy and change-target procedures (REQ-CAST-003, REQ-DSL-013): the
/// state facts only the game state knows, and the two mutations. Card-agnostic (R4).
pub trait CopyState: Transactional {
    /// Target slot per divided effect, in instruction order. Empty for legacy shared divisions.
    fn division_slots(&self, _id: ObjectId) -> Vec<usize> {
        Vec::new()
    }

    /// The object on the stack with this id; `None` if it is not on the stack.
    fn stack_object(&self, id: ObjectId) -> Option<StackObjectView>;

    /// CR 101.2. Whether no effect says that the object on the stack can't be copied.
    fn can_be_copied(&self, id: ObjectId) -> bool {
        let _ = id;
        true
    }

    /// One entry per instance of the word "target" of `original`'s CHOSEN modes (CR 115.8: the
    /// modes never change): bounds, and `candidates` = the targets that are LEGAL for a spell or
    /// ability controlled by `controller` (predicate + prohibitions), ascending. Pure (R3).
    fn target_slots(&self, original: ObjectId, controller: PlayerId) -> Vec<TargetSlotSpec>;

    /// CR 115.7d/115.7e: evaluates only the FINAL set `final_targets`. `changed` lists the
    /// (slot index, new target) pairs that differ from the original. Returns false if a changed
    /// target is illegal in combination with the final set, or if the change makes a target
    /// that stayed unchanged (and was legal before) illegal. Default: `true`.
    fn targets_change_legal(
        &self,
        original: ObjectId,
        controller: PlayerId,
        final_targets: &[Vec<ChoiceTarget>],
        changed: &[(usize, ChoiceTarget)],
    ) -> bool {
        let _ = (original, controller, final_targets, changed);
        true
    }

    /// CR 707.10: puts a copy on the stack as the topmost object, with a NEW `ObjectId`, owned
    /// (spell) and controlled by `controller`, carrying `proposal`. It is a copy (`is_copy`) and is
    /// NOT cast or activated: it must not record spell history or queue cast/activate triggers.
    /// Returns the copy's id. Reversible by rolling back the checkpoint.
    ///
    /// The target slots of a new copy of `original` (CR 707.10c). The copy is another object, so
    /// `original` itself can be one of its targets (CR 115.5).
    fn copy_target_slots(&self, original: ObjectId, copier: PlayerId) -> Vec<TargetSlotSpec> {
        self.target_slots(original, copier)
    }

    /// CR 707.10b: a copy of an ability has the same source as the original ability; linking
    /// that source is the host's job.
    fn put_copy_on_stack(
        &mut self,
        original: ObjectId,
        controller: PlayerId,
        proposal: &Proposal,
    ) -> ObjectId;

    /// Replaces the targets of the stack object `id` (CHANGE_TARGETS). Division is untouched:
    /// its shares stay with their positions (CR 115.7f).
    fn retarget(&mut self, id: ObjectId, targets: &[Vec<ChoiceTarget>]);
}

/// How the copy's targets are decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NewTargets {
    /// The copy has the original's targets, unchanged (CR 707.10, 707.2). No question asked.
    Keep,
    /// "You may choose new targets for the copy" (CR 707.10c, 115.7d).
    MayChoose,
    /// "...with a specified new target" (CR 707.10e).
    Specified(ChoiceTarget),
}

/// A request to copy one spell or ability on the stack (`COPY_SPELL_OR_ABILITY`, CR 707.10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CopyRequest {
    /// The spell or ability to copy.
    pub original: ObjectId,
    /// The player under whose control the copy is put on the stack.
    pub copier: PlayerId,
    /// How the copy's targets are decided.
    pub new_targets: NewTargets,
}

/// Why no copy was created.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CopyRefusal {
    /// The original is not on the stack.
    OriginalNotOnStack,
    /// The original can't be copied (CR 101.2).
    Prohibited,
    /// The specified new target is not legal for every instance of the word "target"
    /// (CR 707.10e).
    SpecifiedTargetNotLegal,
}

/// The result of [`copy_spell_or_ability`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CopyOutcome {
    /// The copy is on the stack.
    Copied {
        /// The copy's id.
        copy: ObjectId,
        /// The decisions the copy carries.
        proposal: Proposal,
    },
    /// No copy was created; nothing changed.
    NotCreated {
        /// Why.
        reason: CopyRefusal,
    },
}

/// A request to copy a spell or ability once for each player or object it could target
/// (CR 707.10d).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CopyForEachRequest {
    /// The spell or ability to copy.
    pub original: ObjectId,
    /// The player under whose control the copies are put on the stack.
    pub copier: PlayerId,
    /// The players and objects to consider (any order, duplicates allowed).
    pub candidates: Vec<ChoiceTarget>,
}

/// The result of [`copy_for_each`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct CopyForEachOutcome {
    /// `(the copy's target, the copy's id)`, in creation (stack) order.
    pub copies: Vec<(ChoiceTarget, ObjectId)>,
}

/// Which change of targets an effect allows (CR 115.7a-115.7c).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangeMode {
    /// "Change the target(s)": all of them or none of them (CR 115.7a).
    All,
    /// "Change a target": at most one (CR 115.7b).
    One,
    /// "Change any targets": any number (CR 115.7c).
    Any,
}

/// A request to change the targets of a spell or ability on the stack (`CHANGE_TARGETS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChangeRequest {
    /// The spell or ability whose targets change.
    pub object: ObjectId,
    /// The player who chooses the new targets.
    pub chooser: PlayerId,
    /// Which change is allowed.
    pub mode: ChangeMode,
}

/// The result of [`change_targets`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangeOutcome {
    /// The targets changed to these (one list per slot).
    Changed {
        /// The new targets.
        targets: Vec<Vec<ChoiceTarget>>,
    },
    /// No target changed; the state is unchanged.
    Unchanged,
    /// The object is not on the stack; the state is unchanged.
    NotOnStack,
}

/// Copies a spell or ability on the stack (`COPY_SPELL_OR_ABILITY`; REQ-CAST-003, CR 707.10,
/// 707.10c, 707.10e, 707.2).
///
/// The copy carries the original's modes, costs (alternative, additional, X, symbol options,
/// harmonize creature) and division, with the targets decided per [`CopyRequest::new_targets`],
/// and is put on the stack under `req.copier`'s control. It is not cast or activated.
///
/// # Errors
/// [`Interrupt::Pending`] when the copier must choose new targets (propagate it), and
/// [`Interrupt::Error`] for an invalid answer or a malformed host spec. `*state` is unchanged
/// on error.
pub fn copy_spell_or_ability<S: CopyState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    req: &CopyRequest,
) -> Result<CopyOutcome, Interrupt> {
    // CR 707.10: only a spell or ability on the stack can be copied.
    let Some(original) = state.stack_object(req.original) else {
        return Ok(CopyOutcome::NotCreated {
            reason: CopyRefusal::OriginalNotOnStack,
        });
    };
    if !state.can_be_copied(req.original) {
        return Ok(CopyOutcome::NotCreated {
            reason: CopyRefusal::Prohibited,
        });
    }
    let proposal = match req.new_targets {
        // CR 707.10, 707.2: every decision is copied, the targets included.
        NewTargets::Keep => original.proposal.clone(),
        // CR 707.10c, 115.7d, 115.7e: the copier may choose new targets.
        NewTargets::MayChoose => choose_new_targets(state, ctx, &original, req.copier)?,
        // CR 707.10e: a specified new target.
        NewTargets::Specified(t) => match specified_proposal(state, &original, req.copier, t) {
            Some(p) => p,
            None => {
                return Ok(CopyOutcome::NotCreated {
                    reason: CopyRefusal::SpecifiedTargetNotLegal,
                });
            }
        },
    };
    // CR 707.10: put the copy on the stack; it is not cast or activated.
    let ids = put_copies(
        state,
        req.original,
        req.copier,
        core::slice::from_ref(&proposal),
    )?;
    let copy = ids
        .first()
        .copied()
        .ok_or_else(|| procedure_error("no copy was put on the stack".to_owned()))?;
    Ok(CopyOutcome::Copied { copy, proposal })
}

/// Copies a spell or ability once for each player or object it could target (REQ-CAST-003,
/// CR 707.10d).
///
/// The candidates are deduplicated and sorted ascending; a candidate that is not a legal target
/// for every instance of the word "target" is skipped (no copy, no error). While more than one
/// candidate remains, the copier chooses (one `CHOOSE_TARGETS` request each) which candidate's
/// copy goes on the stack next. Every slot of each copy holds exactly that candidate. All
/// copies are put on the stack inside one checkpoint (CR 734).
///
/// # Errors
/// As [`copy_spell_or_ability`]. `*state` is unchanged on error or suspension.
pub fn copy_for_each<S: CopyState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    req: &CopyForEachRequest,
) -> Result<CopyForEachOutcome, Interrupt> {
    let Some(original) = state.stack_object(req.original) else {
        return Ok(CopyForEachOutcome::default());
    };
    if !state.can_be_copied(req.original) {
        return Ok(CopyForEachOutcome::default());
    }
    // CR 707.10d: only the players and objects it could target, each once, ascending (R3).
    let specs = state.copy_target_slots(req.original, req.copier);
    let mut remaining: Vec<ChoiceTarget> = req
        .candidates
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|&t| legal_for_every_slot(&specs, t))
        .collect();
    // CR 707.10d: the copies go on the stack in the order of their controller's choice; every
    // question is asked before anything changes.
    let mut order = Vec::with_capacity(remaining.len());
    while remaining.len() > 1 {
        let next = ask_next_copy(ctx, &original, req.copier, &remaining)?;
        remaining.retain(|&t| t != next);
        order.push(next);
    }
    order.extend(remaining);
    if order.is_empty() {
        return Ok(CopyForEachOutcome::default());
    }
    // CR 707.10d: every target of each copy is that player or object.
    let proposals: Vec<Proposal> = order
        .iter()
        .map(|&t| {
            single_target_proposal(
                &original.proposal,
                specs.len(),
                t,
                &state.division_slots(original.id),
            )
        })
        .collect();
    let ids = put_copies(state, req.original, req.copier, &proposals)?;
    Ok(CopyForEachOutcome {
        copies: order.into_iter().zip(ids).collect(),
    })
}

/// Changes the targets of a spell or ability on the stack (`CHANGE_TARGETS`; REQ-CAST-003,
/// CR 115.7a-115.7c, 115.7e, 115.7f, 115.8).
///
/// One `CHOOSE_TARGETS` request: each slot keeps its number of targets; a target may stay
/// (even if illegal, CR 115.7a) or change to another legal target. [`ChangeMode::All`]: all
/// targets change or none; [`ChangeMode::One`]: at most one; [`ChangeMode::Any`]: any number.
/// Only the final set is evaluated (CR 115.7e). The modes and the division never change.
///
/// # Errors
/// As [`copy_spell_or_ability`]. `*state` is unchanged on error or suspension.
pub fn change_targets<S: CopyState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    req: &ChangeRequest,
) -> Result<ChangeOutcome, Interrupt> {
    change_targets_with_requirement(state, ctx, req, false)
}

// CR 115.7a. A mandatory change of a single target cannot leave it
// unchanged if a legal alternative exists. Retain the public optional
// change operation for existing callers.
pub(crate) fn change_targets_with_requirement<S: CopyState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    req: &ChangeRequest,
    required_single: bool,
) -> Result<ChangeOutcome, Interrupt> {
    change_targets_among(state, ctx, req, required_single, &|_, _| true)
}

/// [`change_targets_with_requirement`] with only those new targets that `allowed` takes.
pub(crate) fn change_targets_among<S: CopyState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    req: &ChangeRequest,
    required_single: bool,
    allowed_target: &dyn Fn(&S, ChoiceTarget) -> bool,
) -> Result<ChangeOutcome, Interrupt> {
    let Some(object) = state.stack_object(req.object) else {
        return Ok(ChangeOutcome::NotOnStack);
    };
    let current = &object.proposal.targets;
    // CR 115.8: the slots of the chosen modes; the modes are not asked.
    let specs = state.target_slots(req.object, object.controller);
    check_slot_count(&specs, current)?;
    if current.iter().all(Vec::is_empty) {
        return Ok(ChangeOutcome::Unchanged);
    }
    // CR 115.7a: each target can change only to ANOTHER legal target; the number of targets
    // never changes.
    let slots: Vec<TargetSlot> = specs
        .iter()
        .zip(current)
        .map(|(spec, cur)| {
            let n = usize_to_u64(cur.len());
            TargetSlot {
                distinct_groups: spec.distinct_groups,
                constraint: spec.constraint.clone(),
                previous: spec.previous,
                groups: spec.groups.clone(),
                min: n,
                max: n,
                legal: ascending(&spec.candidates)
                    .into_iter()
                    .filter(|t| !cur.contains(t) && allowed_target(state, *t))
                    .collect(),
                current: cur.clone(),
            }
            .constrain()
        })
        .collect();
    let legal: Vec<Vec<ChoiceTarget>> = slots.iter().map(|s| s.legal.clone()).collect();
    let cr = match req.mode {
        ChangeMode::All => "CR 115.7a",
        ChangeMode::One => "CR 115.7b",
        ChangeMode::Any => "CR 115.7c",
    };
    let required = required_single && current.iter().map(Vec::len).sum::<usize>() == 1;
    let default = if required {
        let Some(answer) = TargetSlot::minimum_answer(&slots) else {
            return Ok(ChangeOutcome::Unchanged);
        };
        answer
    } else {
        current.clone()
    };
    let (request_id, answer) =
        ask_targets(ctx, req.chooser, cr, req.object, slots, default, !required)?;
    // CR 115.7f: with a division the shares stay with their positions.
    let positional = object.proposal.division.is_some();
    let (final_targets, changed) = diff_targets(request_id, current, &legal, answer, positional)?;
    let total: usize = current.iter().map(Vec::len).sum();
    let allowed = match req.mode {
        // CR 115.7a: all of them or none of them.
        ChangeMode::All => changed.is_empty() || changed.len() == total,
        // CR 115.7b: only one of them.
        ChangeMode::One => changed.len() <= 1,
        // CR 115.7c: any number of them.
        ChangeMode::Any => true,
    };
    if !allowed {
        return Err(invalid(
            request_id,
            format!(
                "{} of {total} targets changed, which {cr} does not allow",
                changed.len()
            ),
        ));
    }
    if changed.is_empty() {
        return Ok(ChangeOutcome::Unchanged);
    }
    // CR 115.7e: only the final set of targets is evaluated.
    if !state.targets_change_legal(req.object, object.controller, &final_targets, &changed) {
        return Err(invalid(
            request_id,
            "the final set of targets is not legal (CR 115.7e)".to_owned(),
        ));
    }
    let mut txn = Transactions::new(state.clone());
    let id = txn.checkpoint();
    txn.state_mut().retarget(req.object, &final_targets);
    txn.commit(id).map_err(txn_error)?;
    *state = txn.into_state().map_err(txn_error)?;
    Ok(ChangeOutcome::Changed {
        targets: final_targets,
    })
}

/// Changes one target of the stack object `id` to `to`, if there is a target for which that is
/// legal (CR 115.7b). With several of them `chooser` says which one.
///
/// # Errors
/// As [`change_targets`].
pub(crate) fn change_target_to<S: CopyState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    id: ObjectId,
    chooser: PlayerId,
    to: ChoiceTarget,
) -> Result<ChangeOutcome, Interrupt> {
    const CR: &str = "CR 115.7b";
    let Some(object) = state.stack_object(id) else {
        return Ok(ChangeOutcome::NotOnStack);
    };
    let current = &object.proposal.targets;
    let specs = state.target_slots(id, object.controller);
    check_slot_count(&specs, current)?;
    let slots: Vec<TargetSlot> = specs
        .iter()
        .zip(current)
        .map(|(spec, cur)| {
            let n = usize_to_u64(cur.len());
            let fits = spec.candidates.contains(&to) && !cur.contains(&to);
            TargetSlot {
                distinct_groups: spec.distinct_groups,
                constraint: spec.constraint.clone(),
                previous: spec.previous,
                groups: spec.groups.clone(),
                min: n,
                max: n,
                legal: fits.then_some(to).into_iter().collect(),
                current: cur.clone(),
            }
            .constrain()
        })
        .collect();
    let request = |ctx: &ChoiceContext<'_>, default| {
        targets_request(ctx, chooser, CR, id, slots.clone(), default, true)
    };
    let check = request(ctx, current.clone());
    let mut found: Vec<Vec<Vec<ChoiceTarget>>> = Vec::new();
    for (i, slot) in slots.iter().enumerate() {
        if !slot.legal.contains(&to) {
            continue;
        }
        for place in 0..slot.current.len() {
            let mut targets = current.clone();
            targets[i][place] = to;
            let answer = ChoiceResponse::SelectTargets {
                targets: targets.clone(),
            };
            if check.validate(&answer).is_ok()
                && state.targets_change_legal(id, object.controller, &targets, &[(i, to)])
            {
                found.push(targets);
            }
        }
    }
    let targets = match found.as_slice() {
        [] => return Ok(ChangeOutcome::Unchanged),
        [one] => one.clone(),
        [first, ..] => {
            let request = request(ctx, first.clone());
            let request_id = request.request_id;
            let ChoiceResponse::SelectTargets { targets } = ctx.ask(request)? else {
                return Err(procedure_error("expected targets".to_owned()));
            };
            if !found.contains(&targets) {
                return Err(invalid(
                    request_id,
                    format!("exactly one target changes to {to} ({CR})"),
                ));
            }
            targets
        }
    };
    let mut txn = Transactions::new(state.clone());
    let checkpoint = txn.checkpoint();
    txn.state_mut().retarget(id, &targets);
    txn.commit(checkpoint).map_err(txn_error)?;
    *state = txn.into_state().map_err(txn_error)?;
    Ok(ChangeOutcome::Changed { targets })
}

// ---------------------------------------------------------------------------------------------
// Target decisions
// ---------------------------------------------------------------------------------------------

/// CR 707.10c, 115.7d, 115.7e, 115.7f: asks the copier for the copy's targets and returns the
/// copy's proposal.
fn choose_new_targets<S: CopyState>(
    state: &S,
    ctx: &mut ChoiceContext<'_>,
    original: &StackObjectView,
    copier: PlayerId,
) -> Result<Proposal, Interrupt> {
    let current = &original.proposal.targets;
    let specs = state.copy_target_slots(original.id, copier);
    check_slot_count(&specs, current)?;
    if specs.is_empty() {
        return Ok(original.proposal.clone());
    }
    // CR 707.10c: any original target may be kept, even if illegal; a new one must be legal.
    // The count chosen for each slot is a copied decision, even when it was zero.
    let slots: Vec<TargetSlot> = specs
        .iter()
        .zip(current)
        .map(|(spec, cur)| {
            let n = usize_to_u64(cur.len());
            TargetSlot {
                distinct_groups: spec.distinct_groups,
                constraint: spec.constraint.clone(),
                previous: spec.previous,
                groups: spec.groups.clone(),
                min: n,
                max: n,
                legal: ascending(&spec.candidates),
                current: cur.clone(),
            }
            .constrain()
        })
        .collect();
    let legal: Vec<Vec<ChoiceTarget>> = slots.iter().map(|s| s.legal.clone()).collect();
    let (request_id, answer) = ask_targets(
        ctx,
        copier,
        "CR 707.10c",
        original.id,
        slots,
        current.clone(),
        true,
    )?;
    // CR 115.7f, 601.2d: with a division, the number of targets and the shares' positions stay.
    let division = original.proposal.division.as_ref();
    let (final_targets, changed) =
        diff_targets(request_id, current, &legal, answer, division.is_some())?;
    // CR 115.7d, 115.7e: only the final set is evaluated; unchanged targets may be illegal.
    if !changed.is_empty()
        && !state.targets_change_legal(original.id, copier, &final_targets, &changed)
    {
        return Err(invalid(
            request_id,
            "the final set of targets is not legal (CR 115.7d, 115.7e)".to_owned(),
        ));
    }
    let divided = state.division_slots(original.id);
    let division = match division {
        Some(d) if !divided.is_empty() => {
            let recipients = divided
                .iter()
                .filter_map(|&idx| final_targets.get(idx))
                .flatten();
            let shares: Vec<_> = recipients.zip(d).map(|(&t, &(_, n))| (t, n)).collect();
            if shares.len() != d.len() {
                return Err(invalid(request_id, "inconsistent division length".into()));
            }
            Some(shares)
        }
        Some(d) => Some(remap_division(request_id, d, current, &final_targets)?),
        None => None,
    };
    Ok(Proposal {
        modes: original.proposal.modes.clone(),
        costs: original.proposal.costs.clone(),
        targets: final_targets,
        division,
    })
}

/// The final targets and the `(slot, new target)` changes of an answer (CR 115.7d, 115.7f).
///
/// Without a division, a slot's targets are a set: a target that was there before is kept,
/// whatever its position; the final targets are the answer as given (it is recorded, so the
/// order is deterministic, R3). With a division (`positional`), position `i` of the answer
/// replaces position `i` of the original and its share (CR 115.7f: the original division can't
/// be changed), every slot keeps its number of targets, and a position whose target differs is
/// a change: its new target must be in the slot's `legal` list (CR 115.7a, 115.7d), even if it
/// was a target at another position.
#[allow(
    clippy::type_complexity,
    reason = "a plain pair of the final targets and the changes"
)]
fn diff_targets(
    request_id: RequestId,
    current: &[Vec<ChoiceTarget>],
    legal: &[Vec<ChoiceTarget>],
    answer: Vec<Vec<ChoiceTarget>>,
    positional: bool,
) -> Result<(Vec<Vec<ChoiceTarget>>, Vec<(usize, ChoiceTarget)>), Interrupt> {
    let mut changed = Vec::new();
    let mut final_targets = Vec::with_capacity(answer.len());
    for (slot, (cur, chosen)) in current.iter().zip(answer).enumerate() {
        if positional {
            if chosen.len() != cur.len() {
                return Err(invalid(
                    request_id,
                    format!(
                        "slot {slot}: {} targets given, the division needs {} (CR 115.7f)",
                        chosen.len(),
                        cur.len()
                    ),
                ));
            }
            let slot_legal = legal.get(slot).map_or(&[][..], Vec::as_slice);
            for (i, (&new, old)) in chosen.iter().zip(cur).enumerate() {
                if new == *old {
                    continue;
                }
                // CR 115.7a, 115.7d: a changed position needs a legal new target.
                if !slot_legal.contains(&new) {
                    return Err(invalid(
                        request_id,
                        format!(
                            "slot {slot}: {new} at position {i} is a change and is not a legal target"
                        ),
                    ));
                }
                changed.push((slot, new));
            }
        } else {
            changed.extend(
                chosen
                    .iter()
                    .filter(|t| !cur.contains(t))
                    .map(|&t| (slot, t)),
            );
        }
        final_targets.push(chosen);
    }
    Ok((final_targets, changed))
}

/// CR 115.7f: the copy's division keeps the original's shares in order; each recipient is
/// replaced by the target that took its position.
fn remap_division(
    request_id: RequestId,
    division: &[(ChoiceTarget, u64)],
    current: &[Vec<ChoiceTarget>],
    final_targets: &[Vec<ChoiceTarget>],
) -> Result<Vec<(ChoiceTarget, u64)>, Interrupt> {
    let mut map: BTreeMap<ChoiceTarget, ChoiceTarget> = BTreeMap::new();
    for (cur, fin) in current.iter().zip(final_targets) {
        for (&old, &new) in cur.iter().zip(fin) {
            if *map.entry(old).or_insert(new) != new {
                return Err(invalid(
                    request_id,
                    format!("{old} would get two different replacements (CR 115.7f)"),
                ));
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(division.len());
    for &(recipient, share) in division {
        let new = map.get(&recipient).copied().unwrap_or(recipient);
        if !seen.insert(new) {
            return Err(invalid(
                request_id,
                format!("{new} would receive two shares of the division (CR 115.7f)"),
            ));
        }
        out.push((new, share));
    }
    Ok(out)
}

/// CR 707.10e: the copy's proposal with `t` as every target, or `None` when `t` is not a legal
/// target for every instance of the word "target".
fn specified_proposal<S: CopyState>(
    state: &S,
    original: &StackObjectView,
    copier: PlayerId,
    t: ChoiceTarget,
) -> Option<Proposal> {
    let specs = state.target_slots(original.id, copier);
    legal_for_every_slot(&specs, t).then(|| {
        single_target_proposal(
            &original.proposal,
            specs.len(),
            t,
            &state.division_slots(original.id),
        )
    })
}

/// CR 707.10e. Whether the spell or ability `object` could have `t` as its only target.
pub(crate) fn could_be_every_target<S: CopyState>(
    state: &S,
    object: ObjectId,
    controller: PlayerId,
    t: ChoiceTarget,
) -> bool {
    legal_for_every_slot(&state.target_slots(object, controller), t)
}

/// CR 707.10d, 707.10e: whether `t` can be the one target of every slot: there is at least one
/// slot, and every slot lists `t` among its candidates and allows exactly one target.
fn legal_for_every_slot(specs: &[TargetSlotSpec], t: ChoiceTarget) -> bool {
    !specs.is_empty()
        && specs
            .iter()
            .all(|s| s.previous.is_none() && s.max >= 1 && s.min <= 1 && s.candidates.contains(&t))
}

/// CR 707.10d, 707.10e, 707.2: the original's decisions with `t` as the only target of each of
/// `slots` slots. A division keeps its total, now all assigned to `t` (CR 601.2d).
fn single_target_proposal(
    original: &Proposal,
    slots: usize,
    t: ChoiceTarget,
    divided: &[usize],
) -> Proposal {
    let division = original.division.as_ref().map(|d| {
        if d.is_empty() {
            Vec::new()
        } else if !divided.is_empty() {
            let mut shares = d.iter();
            divided
                .iter()
                .map(|&idx| {
                    let size = original.targets.get(idx).map_or(0, Vec::len);
                    (
                        t,
                        shares
                            .by_ref()
                            .take(size)
                            .fold(0u64, |n, (_, v)| n.saturating_add(*v)),
                    )
                })
                .collect()
        } else {
            let total = d.iter().fold(0u64, |acc, &(_, s)| acc.saturating_add(s));
            vec![(t, total)]
        }
    });
    Proposal {
        modes: original.modes.clone(),
        costs: original.costs.clone(),
        targets: vec![vec![t]; slots],
        division,
    }
}

// ---------------------------------------------------------------------------------------------
// The state change (CR 707.10, 734)
// ---------------------------------------------------------------------------------------------

/// CR 707.10, 734: puts one copy per proposal on the stack, in order, inside one checkpoint.
fn put_copies<S: CopyState>(
    state: &mut S,
    original: ObjectId,
    copier: PlayerId,
    proposals: &[Proposal],
) -> Result<Vec<ObjectId>, Interrupt> {
    let mut txn = Transactions::new(state.clone());
    let id = txn.checkpoint();
    let ids = proposals
        .iter()
        .map(|p| txn.state_mut().put_copy_on_stack(original, copier, p))
        .collect();
    txn.commit(id).map_err(txn_error)?;
    *state = txn.into_state().map_err(txn_error)?;
    Ok(ids)
}

// ---------------------------------------------------------------------------------------------
// The asks
// ---------------------------------------------------------------------------------------------

/// CR 707.10d: asks which remaining candidate's copy goes on the stack next.
fn ask_next_copy(
    ctx: &mut ChoiceContext<'_>,
    original: &StackObjectView,
    copier: PlayerId,
    remaining: &[ChoiceTarget],
) -> Result<ChoiceTarget, Interrupt> {
    let first = remaining.first().copied();
    let slot = TargetSlot {
        distinct_groups: false,
        constraint: None,
        previous: None,
        groups: Vec::new(),
        min: 1,
        max: 1,
        legal: remaining.to_vec(),
        current: Vec::new(),
    };
    let (request_id, answer) = ask_targets(
        ctx,
        copier,
        "CR 707.10d",
        original.id,
        vec![slot],
        vec![first.into_iter().collect()],
        false,
    )?;
    answer
        .first()
        .and_then(|s| s.first())
        .copied()
        .ok_or_else(|| invalid(request_id, "no candidate chosen".to_owned()))
}

/// Asks one `CHOOSE_TARGETS` request and validates the answer against it (R12). Returns the
/// request id and one list per slot.
fn targets_request(
    ctx: &ChoiceContext<'_>,
    chooser: PlayerId,
    cr: &str,
    source: ObjectId,
    slots: Vec<TargetSlot>,
    default: Vec<Vec<ChoiceTarget>>,
    may_keep_illegal: bool,
) -> PendingChoiceRequest {
    let min = slots.iter().fold(0u64, |acc, s| acc.saturating_add(s.min));
    let max = slots.iter().fold(0u64, |acc, s| acc.saturating_add(s.max));
    let options = if answers_capped(&slots, may_keep_illegal) < ENUMERATION_LIMIT {
        let all: BTreeSet<ChoiceTarget> = slots
            .iter()
            .flat_map(|s| allowed(s, may_keep_illegal))
            .collect();
        ChoiceOptions::Enumerated(all.into_iter().map(target_option).collect())
    } else {
        ChoiceOptions::Validator(ValidatorContract {
            min,
            max,
            rule: ValidatorRule::Payload,
        })
    };
    PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser,
        choice_type: ChoiceType::ChooseTargets,
        reason: ChoiceReason {
            cr: cr.to_owned(),
            source: Some(source),
        },
        min,
        max,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SelectTargets { targets: default },
        options,
        payload: ChoicePayload::ChooseTargets {
            slots,
            may_keep_illegal,
        },
    }
}

/// Asks [`targets_request`] and gives the answer with the id of the request.
fn ask_targets(
    ctx: &mut ChoiceContext<'_>,
    chooser: PlayerId,
    cr: &str,
    source: ObjectId,
    slots: Vec<TargetSlot>,
    default: Vec<Vec<ChoiceTarget>>,
    may_keep_illegal: bool,
) -> Result<(RequestId, Vec<Vec<ChoiceTarget>>), Interrupt> {
    let request = targets_request(ctx, chooser, cr, source, slots, default, may_keep_illegal);
    let request_id = request.request_id;
    let check = request.clone();
    let answer = ctx.ask(request)?;
    check
        .validate(&answer)
        .map_err(|explanation| invalid(request_id, explanation))?;
    match answer {
        ChoiceResponse::SelectTargets { targets } => Ok((request_id, targets)),
        other => Err(procedure_error(format!(
            "{} does not answer {}",
            other.wire_name(),
            ChoiceType::ChooseTargets.as_str()
        ))),
    }
}

/// The targets a slot accepts: `legal`, plus `current` when kept targets may be illegal.
fn allowed(slot: &TargetSlot, may_keep_illegal: bool) -> BTreeSet<ChoiceTarget> {
    let mut set: BTreeSet<ChoiceTarget> = slot.legal.iter().copied().collect();
    if may_keep_illegal {
        set.extend(slot.current.iter().copied());
    }
    set
}

/// `min(number of distinct valid answers, ENUMERATION_LIMIT)` (R3: integer arithmetic only).
fn answers_capped(slots: &[TargetSlot], may_keep_illegal: bool) -> u64 {
    let mut product: u64 = 1;
    for slot in slots {
        let n = usize_to_u64(allowed(slot, may_keep_illegal).len());
        let mut sum: u64 = 0;
        let mut k = slot.min;
        while k <= slot.max.min(n) && sum < ENUMERATION_LIMIT {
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

/// `min(C(n, k), ENUMERATION_LIMIT)`, computed without overflow.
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

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The host must report one slot per target list of the stack object.
fn check_slot_count(
    specs: &[TargetSlotSpec],
    current: &[Vec<ChoiceTarget>],
) -> Result<(), Interrupt> {
    if specs.len() == current.len() {
        Ok(())
    } else {
        Err(procedure_error(format!(
            "the host reports {} target slots for a stack object with {} target lists",
            specs.len(),
            current.len()
        )))
    }
}

/// `items` ascending without duplicates (R3).
fn ascending(items: &[ChoiceTarget]) -> Vec<ChoiceTarget> {
    items
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn target_option(t: ChoiceTarget) -> ChoiceOption {
    match t {
        ChoiceTarget::Player(p) => ChoiceOption::Player(p),
        ChoiceTarget::Object(o) => ChoiceOption::Object(o),
    }
}

fn invalid(request_id: RequestId, explanation: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Invalid {
        request_id,
        explanation,
    })
}

fn procedure_error(text: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(text))
}

fn txn_error(e: crate::txn::TxnError) -> Interrupt {
    procedure_error(format!("transaction error: {e}"))
}

fn usize_to_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}
