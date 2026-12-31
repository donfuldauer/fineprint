// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The host seam [`ResolveState`] and the resolution procedure [`resolve_top`]
//! (REQ-CAST-002; CR 608.1-608.3f).

use fineprint_base::ids::ObjectId;

use super::types::{
    EntryKind, EntryMode, ExileInstead, ExileReason, FinalRoute, NoResolveReason,
    PermanentSpellKind, ResolveOutcome, SourceView, SpellDestination, SpellFacts, StackEntry,
    TargetCheck, TargetRecord,
};
use crate::choice::{ChoiceContext, ChoiceError, ChoiceTarget, Interrupt};
use crate::triggers::ask_optional_trigger;
use crate::txn::Transactional;

/// The host seam of resolution (REQ-CAST-002, REQ-DSL-013): the stack, the zone and legality
/// facts and the actions only the game state can perform. It is card-agnostic: the procedure
/// never branches on a card id or name (R4).
pub trait ResolveState: Transactional {
    /// The object on top of the stack, if any (CR 608.1).
    fn stack_top(&self) -> Option<ObjectId>;

    /// The stack object `id`; `None` once it is no longer on the stack.
    fn stack_entry(&self, id: ObjectId) -> Option<StackEntry>;

    /// Whether the ability's source is still in the zone it was expected to be in (CR 113.7a,
    /// 608.2b, 608.2h). Asked only when `entry.source` is `Some`.
    fn source_in_original_zone(&self, entry: &StackEntry) -> bool;

    /// Whether `target` is still in the zone it was in when it was targeted (CR 608.2b).
    fn target_in_original_zone(&self, entry: &StackEntry, target: &TargetRecord) -> bool;

    /// Whether `target` still meets its slot's target requirements and no prohibition stops it
    /// (CR 608.2b), using `source` information of the ability's source. Asked only if the
    /// target is still in its original zone.
    fn target_still_matches(
        &self,
        entry: &StackEntry,
        target: &TargetRecord,
        source: SourceView,
    ) -> bool;

    /// Whether the intervening "if" condition holds now (CR 608.2a, 603.4). Asked only for a
    /// `Triggered` entry with `has_intervening_if`.
    fn intervening_if_holds(&self, entry: &StackEntry, source: SourceView) -> bool;

    /// Executes instruction `index` of `entry.instructions` (CR 608.2c), affecting only the
    /// legal targets of `targets` (CR 608.2b). A choice during resolution is `ctx.ask`
    /// (CR 608.2d); information is read once, as it is applied (CR 608.2h). The default does
    /// nothing: the effects units override it.
    ///
    /// # Errors
    /// [`Interrupt::Pending`] when a player must decide, or [`Interrupt::Error`].
    fn execute_instruction(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        entry: &StackEntry,
        index: usize,
        targets: &TargetCheck,
        source: SourceView,
    ) -> Result<(), Interrupt> {
        let _ = (ctx, entry, index, targets, source);
        Ok(())
    }

    /// Removes the ability `id` from the stack; it ceases to exist (CR 608.2n).
    fn remove_ability(&mut self, id: ObjectId);

    /// Moves the spell `id` from the stack to `to` (its owner's zone). The host routes the move
    /// through the replacement bus; the resolver reports the route it chose.
    fn move_spell(&mut self, id: ObjectId, to: SpellDestination);

    /// Notes that the instant or sorcery spell `id` followed all its instructions, before
    /// [`ResolveState::finish_spell`] moves it as the final part of its resolution
    /// (CR 608.2n). Not called for a spell that does not resolve (CR 608.2b).
    fn spell_resolved(&mut self, _id: ObjectId) {}

    /// CR 608.2n. Successful nonpermanent resolution may require a choice
    /// between replacement effects on the final zone change.
    fn finish_spell(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        id: ObjectId,
        to: SpellDestination,
    ) -> Result<(), Interrupt> {
        self.move_spell(id, to);
        Ok(())
    }

    /// Puts the permanent spell `id` onto the battlefield under its controller's control
    /// (CR 608.3a, 608.3c, 608.3f). Returns false if it could not be put there (CR 608.3e).
    fn enter_battlefield(&mut self, id: ObjectId, mode: EntryMode) -> bool;

    /// CR 614.12, 616.1. As [`ResolveState::enter_battlefield`], for a host whose entry
    /// replacements may require a choice.
    ///
    /// # Errors
    /// [`Interrupt::Pending`] when a player must decide, or [`Interrupt::Error`].
    fn enter_with_choices(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        id: ObjectId,
        mode: EntryMode,
    ) -> Result<bool, Interrupt> {
        Ok(self.enter_battlefield(id, mode))
    }

    /// Merges the mutating creature spell `spell` with the permanent `target` (CR 608.3d,
    /// 702.140c); the host asks the over-or-under choice through `ctx`.
    ///
    /// # Errors
    /// [`Interrupt::Pending`] when a player must decide, or [`Interrupt::Error`].
    fn merge_with(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        spell: ObjectId,
        target: ObjectId,
    ) -> Result<(), Interrupt>;
}

/// Resolves the object on top of the stack (REQ-CAST-002; CR 608.1-608.3f).
///
/// The procedure runs on a clone of `*state` and writes `*state` back only on `Ok`, so a
/// suspended or failed run leaves the caller's state untouched (REQ-NET-003). It is a pure
/// function of the state and the answers: it re-runs from scratch after each answer.
///
/// # Errors
/// [`Interrupt::Pending`] (a player must decide: an optional trigger, or a choice of an
/// instruction or of the merge), or [`Interrupt::Error`] with [`ChoiceError::Procedure`] if the
/// host lists a top object it has no entry for, or a mutating spell targets a player; or any
/// error of the host hooks.
pub fn resolve_top<S: ResolveState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
) -> Result<ResolveOutcome, Interrupt> {
    let mut work = state.clone();
    let outcome = run(&mut work, ctx)?;
    *state = work;
    Ok(outcome)
}

/// Rechecks the chosen targets of `entry` (CR 608.2b, 113.7a, 608.2h).
///
/// Each record is checked on its own (per instance of the word "target"): it is legal iff it is
/// still in its original zone and still matches. The source information is the last known one
/// iff the entry has a source that has left its zone.
#[must_use]
pub fn recheck_targets<S: ResolveState>(state: &S, entry: &StackEntry) -> TargetCheck {
    let view = source_view(state, entry);
    let mut check = TargetCheck::default();
    for record in &entry.targets {
        // CR 608.2b: a target no longer in the zone it was in is illegal; other changes may
        // also make it illegal.
        let legal = state.target_in_original_zone(entry, record)
            && state.target_still_matches(entry, record, view);
        if legal {
            check.legal.push(*record);
        } else {
            check.illegal.push(*record);
        }
    }
    check
}

/// The final route of a spell that leaves the stack without becoming a permanent (CR 608.2n).
///
/// Precedence: a paid flashback-style cost exiles it whether or not it resolved (CR 702.34a,
/// 702.180a); a spell that did not resolve otherwise goes to the graveyard (CR 608.2b,
/// 608.3b). A resolved permanent spell that could not enter goes to the graveyard
/// (CR 608.3e). A resolved instant or sorcery: Adventure exile (CR 716.3d), then Omen shuffle
/// (CR 721.3d), then paradigm exile (CR 702.192a), then buyback to hand (CR 702.27a), else
/// the graveyard (CR 608.2n).
#[must_use]
pub fn spell_route(facts: &SpellFacts, resolved: bool) -> FinalRoute {
    // CR 702.34a, 702.180a: "any time it would leave the stack".
    match facts.exile_instead {
        Some(ExileInstead::Flashback) => return FinalRoute::Exile(ExileReason::Flashback),
        Some(ExileInstead::Harmonize) => return FinalRoute::Exile(ExileReason::Harmonize),
        None => {}
    }
    if !resolved || facts.permanent.is_some() {
        // CR 608.2b, 608.3b, 608.3e.
        return FinalRoute::Graveyard;
    }
    if facts.adventure {
        // CR 716.3d
        FinalRoute::Exile(ExileReason::Adventure)
    } else if facts.omen {
        // CR 721.3d
        FinalRoute::ShuffleIntoLibrary
    } else if facts.paradigm {
        // CR 702.192a
        FinalRoute::Exile(ExileReason::Paradigm)
    } else if facts.buyback_paid {
        // CR 702.27a
        FinalRoute::Hand
    } else {
        // CR 608.2n
        FinalRoute::Graveyard
    }
}

/// The zone a non-battlefield spell route moves the spell to.
fn destination(route: FinalRoute) -> Option<SpellDestination> {
    match route {
        FinalRoute::Graveyard => Some(SpellDestination::Graveyard),
        FinalRoute::Exile(_) => Some(SpellDestination::Exile),
        FinalRoute::ShuffleIntoLibrary => Some(SpellDestination::ShuffleIntoLibrary),
        FinalRoute::Hand => Some(SpellDestination::Hand),
        FinalRoute::Battlefield { .. }
        | FinalRoute::Merged { .. }
        | FinalRoute::AbilityCeased
        | FinalRoute::LeftTheStack => None,
    }
}

/// Moves the spell `id` along `route` (a route of [`spell_route`]) and returns the route.
fn move_along<S: ResolveState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    id: ObjectId,
    route: FinalRoute,
) -> Result<FinalRoute, Interrupt> {
    if let Some(to) = destination(route) {
        state.finish_spell(ctx, id, to)?;
    }
    Ok(route)
}

/// The source information to use (CR 608.2b, 608.2h, 113.7a): last known iff the entry has a
/// source that has left the zone it was expected to be in.
fn source_view<S: ResolveState>(state: &S, entry: &StackEntry) -> SourceView {
    match entry.source {
        Some(_) if !state.source_in_original_zone(entry) => SourceView::LastKnown,
        _ => SourceView::Current,
    }
}

/// A procedure error.
fn procedure_error(message: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(message))
}

/// The resolution of the top object on the working state.
fn run<S: ResolveState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
) -> Result<ResolveOutcome, Interrupt> {
    // CR 608.1: the object on top of the stack resolves.
    let Some(id) = state.stack_top() else {
        return Ok(ResolveOutcome::EmptyStack);
    };
    let entry = state.stack_entry(id).ok_or_else(|| {
        procedure_error(format!(
            "stack top {} has no stack entry (host bug)",
            id.get()
        ))
    })?;
    match &entry.kind {
        EntryKind::Spell(facts) => match facts.permanent {
            Some(kind) => resolve_permanent(state, ctx, &entry, facts, kind),
            None => resolve_instant_or_ability(state, ctx, &entry),
        },
        EntryKind::Triggered(_) | EntryKind::Activated => {
            resolve_instant_or_ability(state, ctx, &entry)
        }
    }
}

/// Removes a stack object that does not resolve: an ability ceases to exist, a spell goes to
/// its owner's graveyard unless a flashback-style keyword exiles it (CR 608.2a, 608.2b,
/// 702.34a, 702.180a).
fn not_resolved<S: ResolveState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    entry: &StackEntry,
    reason: NoResolveReason,
) -> Result<ResolveOutcome, Interrupt> {
    let route = match &entry.kind {
        EntryKind::Spell(facts) => move_along(state, ctx, entry.id, spell_route(facts, false))?,
        EntryKind::Triggered(_) | EntryKind::Activated => {
            state.remove_ability(entry.id);
            FinalRoute::AbilityCeased
        }
    };
    Ok(ResolveOutcome::DidNotResolve {
        object: entry.id,
        reason,
        route,
    })
}

/// Takes the top object off the stack without resolving it, because its definition can't be
/// carried out: a spell takes the route of one that doesn't resolve, an ability ceases to exist
/// (CR 608.2n and 608.3e by analogy).
pub(crate) fn abandon_top<S: ResolveState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
) -> Result<ResolveOutcome, Interrupt> {
    let Some(entry) = state.stack_top().and_then(|id| state.stack_entry(id)) else {
        return Ok(ResolveOutcome::EmptyStack);
    };
    not_resolved(state, ctx, &entry, NoResolveReason::NotCarriedOut)
}

/// An instant spell, a sorcery spell or an ability (CR 608.2).
fn resolve_instant_or_ability<S: ResolveState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    entry: &StackEntry,
) -> Result<ResolveOutcome, Interrupt> {
    let id = entry.id;
    // CR 608.2a, 603.4: the intervening "if" is checked first.
    if entry.has_intervening_if && matches!(entry.kind, EntryKind::Triggered(_)) {
        let view = source_view(state, entry);
        if !state.intervening_if_holds(entry, view) {
            return not_resolved(state, ctx, entry, NoResolveReason::InterveningIfFalse);
        }
    }
    // CR 608.2b: the target recheck.
    let check = recheck_targets(state, entry);
    // An ability can say that it resolves all the same.
    let resolves_anyway = entry.instructions.iter().any(|i| {
        matches!(i, fineprint_dsl::effect::Instruction::NativeEffect(n)
            if n.id == "native.ability.resolves_anyway")
    });
    if check.all_illegal() && !resolves_anyway {
        return not_resolved(state, ctx, entry, NoResolveReason::AllTargetsIllegal);
    }
    // CR 603.5: the "may" of an optional triggered ability is chosen as it resolves.
    if let EntryKind::Triggered(trigger) = &entry.kind
        && !ask_optional_trigger(ctx, trigger)?
    {
        return not_resolved(state, ctx, entry, NoResolveReason::OptionalDeclined);
    }
    // CR 608.2c: the instructions in the order written, each exactly once, on the entry
    // snapshot; CR 608.2m: they all run even if the object leaves the stack meanwhile.
    // CR 608.2h: the source information is determined as each instruction is applied.
    for index in 0..entry.instructions.len() {
        let view = source_view(state, entry);
        state.execute_instruction(ctx, entry, index, &check, view)?;
    }
    // CR 608.2m: an object that already left the stack has nothing left to do.
    if state.stack_entry(id).is_none() {
        return Ok(ResolveOutcome::Resolved {
            object: id,
            route: FinalRoute::LeftTheStack,
        });
    }
    // CR 608.2n: the final step.
    let route = match &entry.kind {
        EntryKind::Spell(facts) => {
            let route = spell_route(facts, true);
            if let Some(to) = destination(route) {
                state.spell_resolved(id);
                state.finish_spell(ctx, id, to)?;
            }
            route
        }
        EntryKind::Triggered(_) | EntryKind::Activated => {
            state.remove_ability(id);
            FinalRoute::AbilityCeased
        }
    };
    Ok(ResolveOutcome::Resolved { object: id, route })
}

/// The legal record with the lowest slot (the first such record in host order).
fn lowest_slot_legal(check: &TargetCheck) -> Option<TargetRecord> {
    let mut best: Option<TargetRecord> = None;
    for record in &check.legal {
        if best.is_none_or(|b| record.slot < b.slot) {
            best = Some(*record);
        }
    }
    best
}

/// A permanent spell (CR 608.3).
fn resolve_permanent<S: ResolveState>(
    state: &mut S,
    ctx: &mut ChoiceContext<'_>,
    entry: &StackEntry,
    facts: &SpellFacts,
    kind: PermanentSpellKind,
) -> Result<ResolveOutcome, Interrupt> {
    let id = entry.id;
    let mut attach_to = None;
    if !entry.targets.is_empty() {
        // CR 608.3b: the target recheck of CR 608.2b.
        let check = recheck_targets(state, entry);
        if check.all_illegal() {
            match kind {
                // CR 608.3b, 702.103e, 702.140b: it resolves as a creature spell (CR 608.3a).
                PermanentSpellKind::BestowedAura | PermanentSpellKind::Mutating => {}
                PermanentSpellKind::Plain | PermanentSpellKind::Aura => {
                    return not_resolved(state, ctx, entry, NoResolveReason::AllTargetsIllegal);
                }
            }
        } else if let Some(record) = lowest_slot_legal(&check) {
            match kind {
                // CR 608.3c: an Aura enters attached to what it was targeting.
                PermanentSpellKind::Aura | PermanentSpellKind::BestowedAura => {
                    attach_to = Some(record.target);
                }
                // CR 608.3d, 702.140c: a mutating creature spell merges instead of entering.
                PermanentSpellKind::Mutating => {
                    let ChoiceTarget::Object(into) = record.target else {
                        return Err(crate::choice::DefinitionError::new(
                            "a mutating spell targets a player",
                        )
                        .of_object(Some(id))
                        .into());
                    };
                    state.merge_with(ctx, id, into)?;
                    return Ok(ResolveOutcome::Resolved {
                        object: id,
                        route: FinalRoute::Merged { into },
                    });
                }
                PermanentSpellKind::Plain => {}
            }
        }
    }
    // CR 608.3a, 608.3c; CR 608.3f, 707.10f: a copy becomes a token permanent.
    let mode = EntryMode {
        attach_to,
        as_token: facts.is_copy,
    };
    let route = if state.enter_with_choices(ctx, id, mode)? {
        FinalRoute::Battlefield {
            token: facts.is_copy,
            attached_to: attach_to,
        }
    } else {
        // CR 608.3e: it could not be put onto the battlefield.
        move_along(state, ctx, id, spell_route(facts, true))?
    };
    Ok(ResolveOutcome::Resolved { object: id, route })
}
