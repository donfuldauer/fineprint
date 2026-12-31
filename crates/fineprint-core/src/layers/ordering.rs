// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Ordering within a layer or sublayer (REQ-LAYER-002, CR 613.2-613.4, 613.7, 613.8):
//! characteristic-defining abilities first in layers 2-6, dependency found by trial application
//! on a scratch copy, earliest-timestamp selection among the candidates, dependency loops applied
//! in timestamp order, and the order recomputed after every application.

use super::board::{BoardEnv, Slots};
use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, Timestamp};
use fineprint_dsl::ability::Layer;

use super::lockin::LockRecord;
use super::pipeline::{
    Evaluated, LayerEnvironment, Step, apply_step, declared_pt_adjustment, step_applies, step_order,
};
use super::registry::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
use super::text::replace_targets;
use crate::objects::Characteristics;
use fineprint_dsl::text::RewritableCategory;

/// The order in which the steps of one object's evaluation were used (REQ-LAYER-002). Plain,
/// owned data, ready to be carried by a rules-trace event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderRecord {
    /// The object evaluated.
    pub object: ObjectId,
    /// Every step in the order it was used, layers in [`Layer::ALL`] order.
    pub steps: Vec<OrderStep>,
}

/// One step of an [`OrderRecord`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderStep {
    /// The layer or sublayer the step belongs to.
    pub layer: Layer,
    /// The effect or counter kind.
    pub item: OrderItem,
    /// Why the step was chosen when it was.
    pub selection: Selection,
    /// `false` when the effect's affected set did not include the object at that point, or its
    /// generating ability no longer existed (CR 613.8a); the step was still part of the order.
    /// Counters always apply.
    pub applied: bool,
}

/// What a step is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderItem {
    /// A continuous effect.
    Effect(EffectId),
    /// The counters of this kind on the object (CR 613.7c).
    Counter(String),
}

/// Why a step was chosen when it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    /// It was the earliest unapplied step of its layer (CR 613.7).
    Timestamp,
    /// It is a characteristic-defining effect chosen in layers 2-6 while a non-CDA step of the
    /// layer was still unapplied (CR 613.3).
    CdaFirst,
    /// A later key was taken ahead of an earlier one, or this step was held back by a
    /// change to the existence of its generating effect (CR 613.8a-b).
    Dependency,
    /// It was the earliest member of a dependency loop (CR 613.8b).
    Loop,
}

/// The object's state during evaluation: the evaluated characteristics and controller, and the
/// P/T pair once layer 7 has started (`None` before, or when it has no power and toughness).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Scratch {
    /// The object as evaluated so far.
    pub state: Evaluated,
    /// CR 113.11. Per-object, per-evaluation only. Trial orderings
    /// must not change the active prohibitions of the real application.
    pub forbidden_keywords: Vec<String>,
    /// The P/T pair in layer 7.
    pub pt: Option<(i64, i64)>,
}

/// One step and its ordering key's timestamp.
pub(super) type Keyed<'a> = (Timestamp, Step<'a>);

/// Whether CR 613.3 (CDAs first) applies in `layer`: layers 2-6 only. Layer 7a holds only CDAs
/// (CR 613.4a) and layer 1 and 7b-7d have no CDA-first rule (CR 613.2, 613.4).
fn cda_first_layer(layer: Layer) -> bool {
    matches!(
        layer,
        Layer::L2 | Layer::L3 | Layer::L4 | Layer::L5 | Layer::L6
    )
}

/// Whether a step is from a characteristic-defining ability; counters are not (CR 613.7c).
fn is_cda(step: &Step<'_>) -> bool {
    match step {
        Step::Effect(_, e) => e.is_cda,
        Step::Counter(..) => false,
    }
}

/// The record item of a step.
fn item_of(step: &Step<'_>) -> OrderItem {
    match step {
        Step::Effect(id, _) => OrderItem::Effect(*id),
        Step::Counter(kind, _) => OrderItem::Counter((*kind).to_owned()),
    }
}

/// A registered effect is considered on every object. Counters belong to one bearer.
type BoardStep<'a> = (Keyed<'a>, Option<ObjectId>);

/// REQ-LAYER-005: avoid cloning a board full of ability trees for each dependency
/// probe. For the steps below the output, when applicable, is a fixed set union,
/// list append/clear, or declared P/T delta. None can change P/T presence or
/// control. Thus the only possible dependencies are applicability and existence.
/// Keep the general relation for mixed operations, dependency loops and records.
fn reversible(step: Step<'_>) -> bool {
    match step {
        Step::Counter(..) => true,
        // CR 205.3d, 613.8a. If another layer-4 effect could make a
        // subtype applicable, compare actual outputs on the general path.
        Step::Effect(
            _,
            ContinuousEffect {
                modification:
                    LayerModification::AddTypes {
                        card_types,
                        subtypes,
                        ..
                    },
                ..
            },
        ) => subtypes
            .iter()
            .all(|s| super::pipeline::accepts_subtype(s, card_types)),
        Step::Effect(_, e) => matches!(
            e.modification,
            LayerModification::AddAbility(_)
                | LayerModification::GrantScavengeAtManaCost
                | LayerModification::RemoveAllAbilities
                | LayerModification::ModifyPt { .. }
        ),
    }
}

/// Snapshot only the generator's existence and controller. If the trial changes
/// existence we already have a dependency, even if the affected set is empty.
/// Otherwise no other object can affect this candidate's selector.
struct Probe<'s> {
    step: Step<'s>,
    source: Option<(EffectId, ObjectId)>,
    exists: bool,
    controller: Option<fineprint_base::ids::PlayerId>,
}

impl<'s> Probe<'s> {
    fn new(step: Step<'s>, env: &dyn LayerEnvironment, slots: &Slots<'_>) -> Self {
        let source = generator(&step);
        let view = source
            .and_then(|(_, id)| slots.get(&id))
            .map(|s| &s.scratch.state);
        let exists = source.is_none_or(|(eid, id)| env.generating_ability_exists(eid, id, view));
        Self {
            step,
            source,
            exists,
            controller: view.and_then(|v| v.controller),
        }
    }

    fn applies(
        &self,
        env: &dyn LayerEnvironment,
        id: ObjectId,
        slot: &super::board::Slot<'_>,
    ) -> bool {
        let Step::Effect(eid, e) = self.step else {
            return true;
        };
        if matches!(e.affected, Affected::SameAsLayer(_)) {
            return slot.locks.linked_applies(eid);
        }
        self.exists
            && super::pipeline::matches_affected(
                e,
                env,
                id,
                &slot.scratch.state,
                self.controller.unwrap_or(e.controller),
            )
    }

    fn depends_on(
        &self,
        other: &Self,
        env: &dyn LayerEnvironment,
        id: ObjectId,
        slot: &mut super::board::Slot<'_>,
    ) -> bool {
        if !other.applies(env, id, slot) {
            return false;
        }
        let before = self.applies(env, id, slot);
        let saved = save(&mut slot.scratch, other.step);
        apply_step(&mut slot.scratch, &other.step);
        let changed = self.source.is_some_and(|(eid, source)| {
            source == id
                && self.exists != env.generating_ability_exists(eid, id, Some(&slot.scratch.state))
        }) || before != self.applies(env, id, slot);
        restore(&mut slot.scratch, saved);
        changed
    }
}

fn fast_candidate(
    steps: &[BoardStep<'_>],
    remaining: &[usize],
    env: &dyn LayerEnvironment,
    slots: &mut Slots<'_>,
) -> Option<usize> {
    if remaining.first().is_some_and(|&i| steps[i].1.is_some()) {
        return Some(0);
    }
    if !remaining.iter().all(|&i| reversible(steps[i].0.1)) {
        return None;
    }
    let probes: Vec<_> = remaining
        .iter()
        .map(|&idx| (Probe::new(steps[idx].0.1, env, slots), steps[idx].1))
        .collect();
    probes
        .iter()
        .enumerate()
        .position(|(i, (dependent, bearer))| {
            bearer.is_some()
                || probes.iter().enumerate().all(|(j, (other, owner))| {
                    if i == j || is_cda(&other.step) != is_cda(&dependent.step) {
                        return true;
                    }
                    if let Some(id) = owner {
                        return slots
                            .get_mut(id)
                            .is_none_or(|slot| !dependent.depends_on(other, env, *id, slot));
                    }
                    slots
                        .iter_mut()
                        .all(|(&id, slot)| !dependent.depends_on(other, env, id, slot))
                })
        })
}

/// Only the fields written by a reversible trial. Set unions borrow the
/// modification's new elements so overlapping grants survive the rollback.
enum Saved<'a> {
    Types(Vec<&'a String>, Vec<&'a String>, Vec<&'a String>),
    Abilities(usize),
    Cleared(Vec<fineprint_dsl::card::AbilityAST>),
    Pt(Option<(i64, i64)>),
}

fn save<'a>(s: &mut Scratch, step: Step<'a>) -> Saved<'a> {
    let c = &mut s.state.characteristics;
    match step {
        Step::Effect(_, e) => match &e.modification {
            LayerModification::AddTypes {
                supertypes,
                card_types,
                subtypes,
            } => Saved::Types(
                supertypes
                    .iter()
                    .filter(|x| !c.supertypes.contains(*x))
                    .collect(),
                card_types
                    .iter()
                    .filter(|x| !c.card_types.contains(*x))
                    .collect(),
                subtypes
                    .iter()
                    .filter(|x| !c.subtypes.contains(*x))
                    .collect(),
            ),
            LayerModification::RemoveAllAbilities => {
                Saved::Cleared(std::mem::take(&mut c.abilities))
            }
            LayerModification::RemoveNonmanaAbilities => Saved::Cleared(c.abilities.clone()),
            LayerModification::AddAbility(_) | LayerModification::GrantScavengeAtManaCost => {
                Saved::Abilities(c.abilities.len())
            }
            _ => Saved::Pt(s.pt),
        },
        Step::Counter(kind, _) if super::pipeline::keyword_counter_keyword(kind).is_some() => {
            Saved::Abilities(c.abilities.len())
        }
        Step::Counter(..) => Saved::Pt(s.pt),
    }
}

fn restore(s: &mut Scratch, saved: Saved<'_>) {
    let c = &mut s.state.characteristics;
    match saved {
        Saved::Types(sup, card, sub) => {
            for t in sup {
                c.supertypes.remove(t);
            }
            for t in card {
                c.card_types.remove(t);
            }
            for t in sub {
                c.subtypes.remove(t);
            }
        }
        Saved::Abilities(n) => c.abilities.truncate(n),
        Saved::Cleared(items) => c.abilities = items,
        Saved::Pt(pt) => {
            s.pt = pt;
            super::pipeline::write_layer_7_start(&mut s.state, pt);
        }
    }
}

/// Apply one step to the entire board at a time (CR 613.8a-c). All its candidates see the
/// same source, even if the step itself modifies that source. Lock-in remains per object.
pub(super) fn run_layer(
    layer: Layer,
    mut steps: Vec<BoardStep<'_>>,
    env: &dyn LayerEnvironment,
    slots: &mut Slots<'_>,
) {
    steps.sort_by(|a, b| step_order(&a.0, &b.0).then_with(|| a.1.cmp(&b.1)));
    let cda_first = cda_first_layer(layer);
    let (cdas, others): (Vec<_>, Vec<_>) =
        (0..steps.len()).partition(|&i| cda_first && is_cda(&steps[i].0.1));
    let any_other = !others.is_empty();
    let mut applied = vec![false; steps.len()];
    let mut delayed = vec![false; steps.len()];
    for mut remaining in [cdas, others] {
        while !remaining.is_empty() {
            let fast = fast_candidate(&steps, &remaining, env, slots);
            let mut relation = Relation::new(&steps, &remaining, env, slots);
            let candidate =
                fast.or_else(|| (0..remaining.len()).find(|&i| relation.independent(i)));
            let (pick, from_loop) = match candidate {
                Some(i) => (i, false),
                None => (find_loop(&relation.matrix()), true),
            };
            // CR 613.8a: an existence dependency is observable even when the dependent
            // effect applies nowhere. Remember the reason the earlier key had to wait.
            for i in 0..pick {
                if relation.existence_changes(i, pick) {
                    delayed[remaining[i]] = true;
                }
            }
            let index = remaining.remove(pick);
            let ((_, step), owner) = steps[index];
            let selection = if from_loop {
                Selection::Loop
            } else if cda_first && is_cda(&step) && any_other {
                Selection::CdaFirst
            } else if delayed[index] || applied[..index].contains(&false) {
                Selection::Dependency
            } else {
                Selection::Timestamp
            };
            applied[index] = true;
            if let Some(id) = owner {
                if let Some(slot) = slots.get_mut(&id) {
                    commit(slot, layer, step, selection, true);
                }
                continue;
            }
            let board = BoardEnv {
                inner: env,
                slots,
                trial: None,
            };
            let affected: Vec<_> = slots
                .iter()
                .map(|(&id, slot)| {
                    step_applies(&step, &board, id, &slot.scratch.state, &slot.locks)
                })
                .collect();
            let fixed = with_live_controller(step, &board);
            let step = fixed
                .as_ref()
                .map_or(step, |(id, effect)| Step::Effect(*id, effect));
            for ((&id, slot), applies) in slots.iter_mut().zip(affected) {
                let own = with_own_numbers(step, id);
                let step = own
                    .as_ref()
                    .map_or(step, |(id, effect)| Step::Effect(*id, effect));
                commit(slot, layer, step, selection, applies);
            }
        }
    }
}

// CR 613.1b, 613.8a. Trial and committed effects read the same source
// view. Freeze it once before modifying any candidate in the set.
fn with_live_controller(
    step: Step<'_>,
    board: &dyn LayerEnvironment,
) -> Option<(EffectId, ContinuousEffect)> {
    let Step::Effect(eid, effect) = step else {
        return None;
    };
    if !matches!(effect.modification, LayerModification::SetSourceController)
        || !matches!(effect.origin, EffectOrigin::Static { .. })
    {
        return None;
    }
    let controller = board.static_source_state(eid, effect.source?)?.controller?;
    let mut snapshot = effect.clone();
    snapshot.controller = controller;
    Some((eid, snapshot))
}

/// CR 613.4b-c. The step with the numbers of `object`, for an effect that has some for each.
fn with_own_numbers(step: Step<'_>, object: ObjectId) -> Option<(EffectId, ContinuousEffect)> {
    let Step::Effect(eid, effect) = step else {
        return None;
    };
    let LayerModification::PtByObject { set, values } = &effect.modification else {
        return None;
    };
    let &(power, toughness) = values.get(&object)?;
    let modification = if *set {
        LayerModification::SetPt {
            power: Some(power),
            toughness: Some(toughness),
        }
    } else {
        LayerModification::ModifyPt { power, toughness }
    };
    Some((
        eid,
        ContinuousEffect {
            modification,
            ..effect.clone()
        },
    ))
}

fn commit(
    slot: &mut super::board::Slot<'_>,
    layer: Layer,
    step: Step<'_>,
    selection: Selection,
    applied: bool,
) {
    if applied {
        apply_step(&mut slot.scratch, &step);
        if let Step::Effect(eid, _) = step {
            slot.locks.record(eid);
        }
    }
    slot.record.push(OrderStep {
        layer,
        item: item_of(&step),
        selection,
        applied,
    });
}

/// CR 613.8a: linked parts use their own locks, and resolved effects have no generator
/// dependency. Only an unlinked static effect can depend on the state of its source.
fn generator(step: &Step<'_>) -> Option<(EffectId, ObjectId)> {
    let Step::Effect(id, e) = step else {
        return None;
    };
    if matches!(e.origin, EffectOrigin::Static { .. })
        && !matches!(e.affected, Affected::SameAsLayer(_))
    {
        Some((*id, e.source?))
    } else {
        None
    }
}

/// The lazy board-wide relation, discarded after each real application (CR 613.8c).
/// Each trial stores only changed objects. Counters are tried only at their bearer.
struct Relation<'r, 's, 'e> {
    steps: &'r [BoardStep<'s>],
    remaining: &'r [usize],
    board: BoardEnv<'r, 'e>,
    after: Vec<Option<BTreeMap<ObjectId, Scratch>>>,
    without: Vec<BTreeMap<ObjectId, Option<Scratch>>>,
}

impl<'r, 's, 'e> Relation<'r, 's, 'e> {
    fn new(
        steps: &'r [BoardStep<'s>],
        remaining: &'r [usize],
        env: &'r dyn LayerEnvironment,
        slots: &'r Slots<'e>,
    ) -> Self {
        Self {
            steps,
            remaining,
            board: BoardEnv {
                inner: env,
                slots,
                trial: None,
            },
            after: vec![None; remaining.len()],
            without: vec![BTreeMap::new(); remaining.len()],
        }
    }

    fn independent(&mut self, i: usize) -> bool {
        (0..self.remaining.len()).all(|j| !self.depends(i, j))
    }

    fn matrix(&mut self) -> Vec<Vec<bool>> {
        let n = self.remaining.len();
        (0..n)
            .map(|i| (0..n).map(|j| self.depends(i, j)).collect())
            .collect()
    }

    fn prepare(&mut self, j: usize) {
        self.after[j].get_or_insert_with(|| {
            let ((_, step), owner) = self.steps[self.remaining[j]];
            let mut after = BTreeMap::new();
            let mut try_on = |id, slot: &super::board::Slot<'_>| {
                if let Some(changed) = trial(&step, &self.board, id, &slot.scratch, &slot.locks)
                    && changed != slot.scratch
                {
                    after.insert(id, changed);
                }
            };
            match owner {
                Some(id) => try_on(id, &self.board.slots[&id]),
                None => {
                    for (&id, slot) in self.board.slots {
                        try_on(id, slot);
                    }
                }
            };
            after
        });
    }

    fn existence_changes(&mut self, i: usize, j: usize) -> bool {
        let Some((effect, source)) = generator(&self.steps[self.remaining[i]].0.1) else {
            return false;
        };
        self.prepare(j);
        let Some(after) = self.after[j].as_ref().and_then(|trial| trial.get(&source)) else {
            return false;
        };
        let before = &self.board.slots[&source].scratch;
        let exists = |s: &Scratch| {
            self.board
                .inner
                .generating_ability_exists(effect, source, Some(&s.state))
        };
        exists(before) != exists(after)
    }

    /// CR 613.8a. Whether `i` gives control to the controller of its source, and `j` says who that
    /// is. It waits also if `j` changes nothing yet, because what `j` itself waits for can change
    /// that ("you control" on an Aura that another Aura takes).
    fn gives_controller(&self, i: usize, j: usize) -> bool {
        let ((_, step), _) = self.steps[self.remaining[i]];
        let ((_, other), _) = self.steps[self.remaining[j]];
        let gives = |step: &Step<'_>, resolved: bool| match step {
            Step::Effect(_, e) => match e.modification {
                LayerModification::SetSourceController => true,
                LayerModification::SetController(_) => resolved,
                _ => false,
            },
            Step::Counter(..) => false,
        };
        gives(&step, false)
            && gives(&other, true)
            && generator(&step).is_some_and(|(_, source)| {
                self.board.slots.get(&source).is_some_and(|slot| {
                    step_applies(
                        &other,
                        &self.board,
                        source,
                        &slot.scratch.state,
                        &slot.locks,
                    )
                })
            })
    }

    fn depends(&mut self, i: usize, j: usize) -> bool {
        let ((_, step_a), _) = self.steps[self.remaining[j]];
        let ((_, step_b), owner_b) = self.steps[self.remaining[i]];
        // CR 122.1a-b: a counter has a fixed bearer and no generating ability. It always
        // grants one keyword in layer 6, or declares a fixed delta in 7c where no step can
        // change creature status or P/T presence. An effect can still depend on a counter.
        if i == j || owner_b.is_some() || is_cda(&step_a) != is_cda(&step_b) {
            return false;
        }
        if self.existence_changes(i, j) || self.gives_controller(i, j) {
            return true;
        }
        self.prepare(j);
        let Some(changes) = &self.after[j] else {
            return false;
        };
        let with = BoardEnv {
            trial: Some(changes),
            ..self.board
        };
        let mut differs = |id: ObjectId, after_a: &Scratch| {
            let slot = &self.board.slots[&id];
            let scratch = &slot.scratch;
            let without = self.without[i]
                .entry(id)
                .or_insert_with(|| trial(&step_b, &self.board, id, scratch, &slot.locks));
            let after = trial(&step_b, &with, id, after_a, &slot.locks);
            match (without, &after) {
                (None, None) => false,
                (Some(out0), Some(out1)) => match replaced_word(&step_b) {
                    Some((category, from)) if is_word_replacement(&step_a) => {
                        replace_targets(&scratch.state.characteristics.rules_text, category, from)
                            != replace_targets(
                                &after_a.state.characteristics.rules_text,
                                category,
                                from,
                            )
                    }
                    _ => !same_output(
                        (&scratch.state, &out0.state, &after_a.state, &out1.state),
                        declared_pt_adjustment(&step_b, scratch),
                        declared_pt_adjustment(&step_b, after_a),
                    ),
                },
                _ => true,
            }
        };
        // A source's controller can change a selector on a candidate A did not modify.
        if let Some((_, source)) = generator(&step_b)
            && let Some(changed) = changes.get(&source)
            && changed.state.controller != self.board.slots[&source].scratch.state.controller
        {
            return self
                .board
                .slots
                .iter()
                .any(|(&id, slot)| differs(id, changes.get(&id).unwrap_or(&slot.scratch)));
        }
        changes.iter().any(|(&id, after)| differs(id, after))
    }
}

/// Eager single-object reference for the lazy relation. Includes the direct existence test
/// from #242, even when the selector does not match.
#[cfg(test)]
fn dependencies_reference(
    steps: &[Keyed<'_>],
    remaining: &[usize],
    env: &dyn LayerEnvironment,
    id: ObjectId,
    scratch: &Scratch,
    locks: &LockRecord<'_>,
) -> Vec<Vec<bool>> {
    let n = remaining.len();
    let mut deps = vec![vec![false; n]; n];
    if n < 2 {
        return deps;
    }
    let without: Vec<Option<Scratch>> = remaining
        .iter()
        .map(|&b| trial(&steps[b].1, env, id, scratch, locks))
        .collect();
    for (j, &a) in remaining.iter().enumerate() {
        let step_a = &steps[a].1;
        let Some(after_a) = trial(step_a, env, id, scratch, locks) else {
            continue;
        };
        if after_a == *scratch {
            continue;
        }
        for (i, &b) in remaining.iter().enumerate() {
            let step_b = &steps[b].1;
            if i == j || is_cda(step_a) != is_cda(step_b) {
                continue;
            }
            if let Some((effect, source)) = generator(step_b)
                && source == id
                && env.generating_ability_exists(effect, id, Some(&scratch.state))
                    != env.generating_ability_exists(effect, id, Some(&after_a.state))
            {
                deps[i][j] = true;
                continue;
            }
            let with = trial(step_b, env, id, &after_a, locks);
            deps[i][j] = match (&without[i], &with) {
                (None, None) => false,
                (Some(out0), Some(out1)) => match replaced_word(step_b) {
                    Some((category, from)) if is_word_replacement(step_a) => {
                        replace_targets(&scratch.state.characteristics.rules_text, category, from)
                            != replace_targets(
                                &after_a.state.characteristics.rules_text,
                                category,
                                from,
                            )
                    }
                    _ => !same_output(
                        (&scratch.state, &out0.state, &after_a.state, &out1.state),
                        declared_pt_adjustment(step_b, scratch),
                        declared_pt_adjustment(step_b, &after_a),
                    ),
                },
                _ => true,
            };
        }
    }
    deps
}

/// What a test compares about the lazy relation over every step of `steps` against `scratch`
/// (REQ-LAYER-005, REQ-CORE-001): the eager reference ([`dependencies_reference`]); the lazy
/// relation with its cells asked row by row, and asked in reverse order; the earliest
/// independent step found lazily and the one read from the reference.
#[cfg(test)]
pub(super) struct RelationProbe {
    /// The eager reference relation.
    pub reference: Vec<Vec<bool>>,
    /// The lazy relation, cells asked row by row.
    pub forward: Vec<Vec<bool>>,
    /// The lazy relation, cells asked from the last to the first.
    pub backward: Vec<Vec<bool>>,
    /// The earliest independent step found lazily.
    pub candidate: Option<usize>,
    /// The earliest independent step of the reference.
    pub reference_candidate: Option<usize>,
}

/// Builds the [`RelationProbe`] of `steps` (sorted into ordering-key order first) for object
/// `id` in `scratch`.
#[cfg(test)]
pub(super) fn relation_probe(
    mut steps: Vec<Keyed<'_>>,
    env: &dyn LayerEnvironment,
    id: ObjectId,
    scratch: &Scratch,
    locks: &LockRecord<'_>,
) -> RelationProbe {
    steps.sort_by(step_order);
    let remaining: Vec<usize> = (0..steps.len()).collect();
    let n = remaining.len();
    let reference = dependencies_reference(&steps, &remaining, env, id, scratch, locks);
    let mut slots = BTreeMap::from([(
        id,
        super::board::Slot {
            on_battlefield: true,
            scratch: scratch.clone(),
            locks: locks.clone(),
            record: Vec::new(),
        },
    )]);
    let steps: Vec<_> = steps
        .into_iter()
        .map(|step| (step, matches!(step.1, Step::Counter(..)).then_some(id)))
        .collect();
    let forward = Relation::new(&steps, &remaining, env, &slots).matrix();
    let mut lazy = Relation::new(&steps, &remaining, env, &slots);
    let mut backward = vec![vec![false; n]; n];
    for i in (0..n).rev() {
        for j in (0..n).rev() {
            backward[i][j] = lazy.depends(i, j);
        }
    }
    let candidate = {
        let mut fresh = Relation::new(&steps, &remaining, env, &slots);
        (0..n).find(|&i| fresh.independent(i))
    };
    let reference_candidate = (0..n).find(|&i| !reference[i].iter().any(|&d| d));
    if remaining.iter().all(|&i| reversible(steps[i].0.1)) {
        assert_eq!(
            fast_candidate(&steps, &remaining, env, &mut slots),
            reference_candidate
        );
        assert_eq!(&slots[&id].scratch, scratch);
    }
    RelationProbe {
        reference,
        forward,
        backward,
        candidate,
        reference_candidate,
    }
}

/// The category and `from` word of a `REPLACE_TEXT_WORD` effect step that changes something
/// (`from != to`), whose dependency is decided by the tokens it applies to (CR 613.8a (b)).
/// `None` for every other step, a no-op replacement included, which keeps the generic
/// comparison. Reads only the modification kind, never a card name or id (REQ-DSL-013).
fn replaced_word<'s>(step: &Step<'s>) -> Option<(RewritableCategory, &'s str)> {
    match step {
        Step::Effect(
            _,
            ContinuousEffect {
                modification: LayerModification::ReplaceTextWord { category, from, to },
                ..
            },
        ) if from != to => Some((*category, from.as_str())),
        _ => None,
    }
}

/// Whether `step` is a `REPLACE_TEXT_WORD` effect, which rewrites only the values of word tokens
/// (CR 612.2), so its effect on a word replacement B is fully captured by B's matching tokens
/// (CR 613.8a (b)). A no-op replacement never reaches the comparison: it changes nothing. Reads
/// only the modification kind, never a card name or id (REQ-DSL-013).
fn is_word_replacement(step: &Step<'_>) -> bool {
    matches!(
        step,
        Step::Effect(
            _,
            ContinuousEffect {
                modification: LayerModification::ReplaceTextWord { .. },
                ..
            },
        )
    )
}

/// `step` applied to a clone of `from`, or `None` if it does not apply to the object there.
fn trial(
    step: &Step<'_>,
    env: &dyn LayerEnvironment,
    id: ObjectId,
    from: &Scratch,
    locks: &LockRecord<'_>,
) -> Option<Scratch> {
    if !step_applies(step, env, id, &from.state, locks) {
        return None;
    }
    let mut copy = from.clone();
    if let Some((id, fixed)) =
        with_live_controller(*step, env).or_else(|| with_own_numbers(*step, id))
    {
        apply_step(&mut copy, &Step::Effect(id, &fixed));
    } else {
        apply_step(&mut copy, step);
    }
    Some(copy)
}

/// The dependency loop to break when no step is a candidate (CR 613.8b), as an index into the
/// relation: the earliest member of the earliest loop.
///
/// A loop is a strongly connected component of the dependency graph whose members depend on no
/// step outside it (no incoming edge from outside; an engine interpretation, docs/DECISIONS.md
/// "#33 FP-032 — Dependency loop definition"). With several, the one containing the earliest
/// step is taken. Because indices are in key order, the first index whose component is such a
/// loop is that loop's earliest member.
fn find_loop(deps: &[Vec<bool>]) -> usize {
    let n = deps.len();
    // reach[i][j]: i depends on j, directly or through other steps.
    let mut reach: Vec<Vec<bool>> = deps.to_vec();
    for k in 0..n {
        let through = reach[k].clone();
        for row in &mut reach {
            if row[k] {
                for (cell, &via) in row.iter_mut().zip(&through) {
                    *cell |= via;
                }
            }
        }
    }
    (0..n)
        .find(|&i| {
            let component: BTreeSet<usize> = (0..n)
                .filter(|&j| j == i || (reach[i][j] && reach[j][i]))
                .collect();
            component.len() > 1
                && component
                    .iter()
                    .all(|&m| (0..n).all(|d| !deps[m][d] || component.contains(&d)))
        })
        // Unreachable when there is no candidate (a finite graph where every node has an
        // outgoing edge has such a component); the earliest step keeps the result defined.
        .unwrap_or(0)
}

/// Whether B did the same thing to the object in the state without A (`before0` to `after0`)
/// and in the state with A (`before1` to `after1`), field by field (CR 613.8a (b)).
///
/// A field counts as unchanged in what B does when B leaves it with the same value in both, or
/// leaves it untouched in both, or makes the same change to it: for a set or the colors, each
/// element is kept as it was in both or left present (or absent) in both; for the ability list,
/// each ability's number of copies is the same in both or changed by the same amount; for a
/// numeric power or toughness adjustment, the same amount is declared in both; for the P/T pair,
/// it is switched in both. The comparison reads only the object's characteristics and controller,
/// never which modification B is (REQ-DSL-013), with one exception: when B declares a numeric
/// P/T adjustment in either state (`declared0` without A, `declared1` with A, from
/// [`declared_pt_adjustment`]), power and toughness count as unchanged exactly when the two
/// declarations are equal, so that saturation at the `i64` bounds is not taken for a different
/// amount added (docs/DECISIONS.md "#33 FP-032 — Review round 1 dispositions").
fn same_output(
    (before0, after0, before1, after1): (&Evaluated, &Evaluated, &Evaluated, &Evaluated),
    declared0: Option<(i128, i128)>,
    declared1: Option<(i128, i128)>,
) -> bool {
    let (b0, a0, b1, a1) = (
        &before0.characteristics,
        &after0.characteristics,
        &before1.characteristics,
        &after1.characteristics,
    );
    // Every field is listed so that a new characteristic cannot be forgotten.
    let Characteristics {
        names,
        mana_cost,
        color_indicator,
        colors,
        supertypes,
        card_types,
        subtypes,
        rules_text,
        abilities,
        power: _,
        toughness: _,
        loyalty,
        defense,
        hand_modifier,
        life_modifier,
    } = a0;
    scalar(
        &before0.controller,
        &after0.controller,
        &before1.controller,
        &after1.controller,
    ) && set(&b0.names, names, &b1.names, &a1.names)
        && scalar(&b0.mana_cost, mana_cost, &b1.mana_cost, &a1.mana_cost)
        && scalar(
            &b0.color_indicator,
            color_indicator,
            &b1.color_indicator,
            &a1.color_indicator,
        )
        && bits(
            b0.colors.bits(),
            colors.bits(),
            b1.colors.bits(),
            a1.colors.bits(),
        )
        && set(&b0.supertypes, supertypes, &b1.supertypes, &a1.supertypes)
        && set(&b0.card_types, card_types, &b1.card_types, &a1.card_types)
        && set(&b0.subtypes, subtypes, &b1.subtypes, &a1.subtypes)
        && scalar(&b0.rules_text, rules_text, &b1.rules_text, &a1.rules_text)
        && list(&b0.abilities, abilities, &b1.abilities, &a1.abilities)
        && match (declared0, declared1) {
            (None, None) => power_toughness(b0, a0, b1, a1),
            // CR 613.4c, 613.8a (b): the declared adjustments, not the saturated writes.
            (d0, d1) => d0 == d1,
        }
        && scalar(&b0.loyalty, loyalty, &b1.loyalty, &a1.loyalty)
        && scalar(&b0.defense, defense, &b1.defense, &a1.defense)
        && scalar(
            &b0.hand_modifier,
            hand_modifier,
            &b1.hand_modifier,
            &a1.hand_modifier,
        )
        && scalar(
            &b0.life_modifier,
            life_modifier,
            &b1.life_modifier,
            &a1.life_modifier,
        )
}

/// Same value after B in both states, or untouched by B in both.
fn scalar<T: PartialEq>(before0: &T, after0: &T, before1: &T, after1: &T) -> bool {
    after0 == after1 || (before0 == after0 && before1 == after1)
}

/// Whether one per-element action explains both observations of an element: B kept it as it
/// was in both states, or B left it present in both, or absent in both.
fn element(before0: bool, after0: bool, before1: bool, after1: bool) -> bool {
    after0 == after1 || (before0 == after0 && before1 == after1)
}

/// Element by element ([`element`]) over every element of the four sets.
pub(super) fn set(
    before0: &BTreeSet<String>,
    after0: &BTreeSet<String>,
    before1: &BTreeSet<String>,
    after1: &BTreeSet<String>,
) -> bool {
    // REQ-LAYER-005: the same answer without the element walk when B left the same set in both
    // states, or left the set untouched in both (then every element satisfies [`element`]).
    if after0 == after1 || (before0 == after0 && before1 == after1) {
        return true;
    }
    set_by_element(before0, after0, before1, after1)
}

/// [`set`] by its definition: [`element`] for every element of the four sets.
pub(super) fn set_by_element(
    before0: &BTreeSet<String>,
    after0: &BTreeSet<String>,
    before1: &BTreeSet<String>,
    after1: &BTreeSet<String>,
) -> bool {
    let all: BTreeSet<&String> = before0
        .iter()
        .chain(after0)
        .chain(before1)
        .chain(after1)
        .collect();
    all.into_iter().all(|x| {
        element(
            before0.contains(x),
            after0.contains(x),
            before1.contains(x),
            after1.contains(x),
        )
    })
}

/// Bit by bit ([`element`]) over the color bits.
fn bits(before0: u8, after0: u8, before1: u8, after1: u8) -> bool {
    (0..8).all(|k| {
        let has = |v: u8| v & (1 << k) != 0;
        element(has(before0), has(after0), has(before1), has(after1))
    })
}

/// Ability by ability, counting copies: for every distinct ability of the four lists, B left
/// the same number of copies in both states or added (or removed) the same number in both.
pub(super) fn list<T: PartialEq>(before0: &[T], after0: &[T], before1: &[T], after1: &[T]) -> bool {
    // REQ-LAYER-005: the same answer without counting when B left the same list in both states
    // (every count is equal after) or left the list untouched in both (every change is zero).
    if after0 == after1 || (before0 == after0 && before1 == after1) {
        return true;
    }
    // REQ-LAYER-005: B appended the same items in both states (each list after B is the list
    // before B followed by the same suffix), so every count changed by the same amount.
    if let (Some(added0), Some(added1)) =
        (after0.strip_prefix(before0), after1.strip_prefix(before1))
        && added0 == added1
    {
        return true;
    }
    list_by_count(before0, after0, before1, after1)
}

/// [`list`] by its definition: the copies of every distinct item of the four lists counted.
pub(super) fn list_by_count<T: PartialEq>(
    before0: &[T],
    after0: &[T],
    before1: &[T],
    after1: &[T],
) -> bool {
    let count = |v: &[T], x: &T| v.iter().filter(|y| *y == x).count();
    before0
        .iter()
        .chain(after0)
        .chain(before1)
        .chain(after1)
        .all(|x| {
            let (b0, a0, b1, a1) = (
                count(before0, x),
                count(after0, x),
                count(before1, x),
                count(after1, x),
            );
            // Same count after, or the same change (a0 - b0 == a1 - b1, without subtraction).
            a0 == a1 || a0 + b1 == a1 + b0
        })
}

/// Power and toughness when B declares no numeric adjustment (a setter, a switch, a copy):
/// each [`scalar`], or switched in both states. "The same amount added" is decided by the
/// declared adjustment in [`same_output`], never by the saturated values.
fn power_toughness(
    b0: &Characteristics,
    a0: &Characteristics,
    b1: &Characteristics,
    a1: &Characteristics,
) -> bool {
    let each = scalar(&b0.power, &a0.power, &b1.power, &a1.power)
        && scalar(&b0.toughness, &a0.toughness, &b1.toughness, &a1.toughness);
    let switched =
        |b: &Characteristics, a: &Characteristics| a.power == b.toughness && a.toughness == b.power;
    each || (switched(b0, a0) && switched(b1, a1))
}
