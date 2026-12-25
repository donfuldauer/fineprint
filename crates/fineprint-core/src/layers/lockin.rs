// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Lock-in of affected sets (REQ-LAYER-003, SRS 6.3; CR 613.6, 611.2b, 611.2c, 611.3a).
//!
//! A multi-layer effect is registered as a group ([`ContinuousEffects::register_group`]): one
//! [`ContinuousEffect`] per layer or sublayer. A part whose affected set is
//! [`Affected::SameAsLayer`] is linked to its anchor (the part of the group's first layer, which
//! must be strictly earlier) and applies to an object exactly when the anchor applied to it earlier in the same
//! evaluation (CR 613.6). A resolved part with a selector is replaced by the concrete set of
//! objects matching it when the group is registered (CR 611.2c); a static part keeps its selector
//! and is matched again on every evaluation (CR 611.3a). A "for as long as" window that never
//! starts, or ends before the first application without beginning again, makes the effect do
//! nothing ([`ForAsLongAsWindow`], CR 611.2b).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_dsl::ability::Layer;
use fineprint_dsl::expr::ObjectSelectorAST;

use super::error::LayerError;
#[cfg(doc)]
use super::pipeline::evaluate;
use super::pipeline::{LayerEnvironment, MatchContext, evaluate_all};
use super::registry::{
    Affected, ContinuousEffect, ContinuousEffects, EffectOrigin, LayerModification,
};
use super::text::validate_modification;

/// The set of objects a selector picks now, for an effect of `source` controlled by
/// `controller` (CR 611.2c: the set is determined when the effect begins).
///
/// The board is evaluated once with `effects` ([`evaluate_all`], one layer-major pass,
/// REQ-LAYER-001); then, for each object of `env.objects()` in ascending [`ObjectId`] order
/// (duplicates ignored), the object is included iff `env.matches(selector, ..)` holds for its
/// evaluated view. Each view equals [`evaluate`] of that object, so the result is the set a
/// per-object evaluation would give. Deterministic: the result is a [`BTreeSet`]
/// (REQ-CORE-001).
///
/// # Errors
/// The first [`LayerError`] of [`evaluate_all`]: [`LayerError::UnknownObject`] of the smallest
/// id of `env.objects()` that has no base.
pub fn resolve_affected_set(
    effects: &ContinuousEffects,
    env: &dyn LayerEnvironment,
    source: Option<ObjectId>,
    controller: PlayerId,
    selector: &ObjectSelectorAST,
) -> Result<BTreeSet<ObjectId>, LayerError> {
    // REQ-LAYER-001: one board pass for every candidate, ascending and de-duplicated.
    let board = evaluate_all(effects, env)?;
    let mut out = BTreeSet::new();
    for (&id, evaluated) in &board {
        // CR 611.2c: matched against the object's current characteristics.
        let ctx = MatchContext {
            source,
            effect_controller: controller,
            candidate: id,
            candidate_view: evaluated,
        };
        if env.matches(selector, &ctx) {
            out.insert(id);
        }
    }
    Ok(out)
}

/// What the caller knows about a "for as long as" duration of an effect created by a resolving
/// spell or ability (CR 611.2b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForAsLongAsWindow {
    /// Whether the duration ever starts.
    pub starts: bool,
    /// Whether the duration ended before the moment the effect would first be applied.
    pub ended_before_first_application: bool,
    /// Whether the duration begins again during that spell or ability's resolution.
    pub begins_again: bool,
}

impl ForAsLongAsWindow {
    /// Whether the effect does something (CR 611.2b): `false` if the duration never starts;
    /// `false` if it ended before the effect would first be applied and does not begin again
    /// during the resolution; `true` otherwise.
    #[must_use]
    pub fn effect_does_something(self) -> bool {
        // CR 611.2b: "If the 'for as long as' duration never starts, the effect does nothing."
        if !self.starts {
            return false;
        }
        // CR 611.2b: ended before the first application "and doesn't begin again during that
        // spell or ability's resolution": the effect does nothing.
        !(self.ended_before_first_application && !self.begins_again)
    }
}

/// The position of `layer` in [`Layer::ALL`] (CR 613.1 order, sublayers included).
fn layer_index(layer: Layer) -> usize {
    Layer::ALL
        .iter()
        .position(|&l| l == layer)
        .unwrap_or(usize::MAX)
}

/// A validated group ready to be stored: its parts (resolved selectors locked) and the link of
/// every `SameAsLayer` part to its anchor.
pub(super) struct PreparedGroup {
    /// The parts, ascending [`EffectId`].
    pub parts: Vec<(EffectId, ContinuousEffect)>,
    /// `SameAsLayer` part to anchor.
    pub links: BTreeMap<EffectId, EffectId>,
}

/// One part of a group, as far as [`judge_group`] reads it.
#[derive(Clone, Copy)]
pub(super) struct PartView<'a> {
    /// The layer it declares.
    pub layer: Layer,
    /// The objects it applies to.
    pub affected: &'a Affected,
    /// What it does.
    pub modification: &'a LayerModification,
}

/// Why a part can't be registered with its group.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Flaw {
    /// Its modification belongs to another layer.
    Layer,
    /// It is an invalid text change (CR 612.2).
    Text(LayerError),
    /// It is a `SameAsLayer` part without a valid anchor.
    Link,
}

/// Judges what a group says by itself, without the registry or the board (REQ-LAYER-001,
/// REQ-LAYER-003). Registering an effect and registering a card definition both use it. The result
/// is the position of the anchor that the `SameAsLayer` parts follow, if the group has a part of
/// its own, or the first part with a flaw: first the layer mismatches (CR 613.1), then the invalid
/// text changes (CR 612.2), then the links (CR 613.6).
pub(super) fn judge_group(parts: &[PartView<'_>]) -> Result<Option<usize>, (usize, Flaw)> {
    for (i, part) in parts.iter().enumerate() {
        if !part.modification.belongs_to(part.layer) {
            return Err((i, Flaw::Layer));
        }
    }
    for (i, part) in parts.iter().enumerate() {
        validate_modification(part.modification).map_err(|e| (i, Flaw::Text(e)))?;
    }
    // CR 613.6: an effect that "starts to apply in one layer" continues to apply to "the same
    // set of objects" in each later layer; SRS 6.3: the set chosen "in the first layer where it
    // applies". INFERENCE (docs/DECISIONS.md): a SameAsLayer part may only follow the group's
    // first layer, the earliest layer of its non-linked parts; its anchor is the lowest-id
    // non-linked part of that layer. Other non-linked parts stay independent (CR 611.2c).
    let anchor = parts
        .iter()
        .enumerate()
        .filter(|(_, p)| !matches!(p.affected, Affected::SameAsLayer(_)))
        .min_by_key(|(_, p)| layer_index(p.layer));
    let first = anchor.map(|(_, p)| p.layer);
    for (i, part) in parts.iter().enumerate() {
        if let Affected::SameAsLayer(named) = part.affected
            && (first != Some(*named) || layer_index(*named) >= layer_index(part.layer))
        {
            return Err((i, Flaw::Link));
        }
    }
    Ok(anchor.map(|(i, _)| i))
}

/// Validates a group against `registry` and locks its resolved selector parts (CR 613.6,
/// 611.2c). Nothing is modified; every part locks against the registry as it is now.
///
/// The parts are sorted by ascending [`EffectId`], then checked in passes, each pass walking the
/// parts in that order: (1) duplicate ids, (2) layer mismatches, (2b) invalid text-changing
/// modifications (CR 612.2), (3) links, (4) selector locking.
/// A group with a duplicate id is therefore always reported as [`LayerError::DuplicateEffect`],
/// whatever else is wrong with it, and the order the caller lists the parts in never changes a
/// result or the reported error (REQ-CORE-001).
///
/// A `SameAsLayer(l)` part is valid only if `l` is the group's first layer (the earliest layer,
/// in [`Layer::ALL`] order, of the parts that are not `SameAsLayer`) and `l` is strictly earlier
/// than the part's own layer; its anchor is the lowest-id non-linked part of that layer.
///
/// # Errors
/// [`LayerError::Unsupported`] for an empty group; [`LayerError::DuplicateEffect`] for the
/// lowest id used twice in the group or already registered; [`LayerError::LayerMismatch`] for
/// the lowest-id part whose modification is outside its layer; [`LayerError::Unsupported`] for
/// the lowest-id part with an invalid `ReplaceTextWord` (CR 612.2); [`LayerError::BadLink`] for a
/// `SameAsLayer` part that does not name the group's first layer or whose own layer is not
/// strictly later; the first error of [`resolve_affected_set`].
pub(super) fn prepare_group(
    registry: &ContinuousEffects,
    env: &dyn LayerEnvironment,
    mut parts: Vec<(EffectId, ContinuousEffect)>,
) -> Result<PreparedGroup, LayerError> {
    if parts.is_empty() {
        return Err(LayerError::Unsupported("empty effect group"));
    }
    // Ascending EffectId, then one pass per kind of error: every duplicate id is reported before
    // any layer mismatch, so neither a result nor the reported error depends on the order the
    // caller listed the parts in (REQ-CORE-001).
    parts.sort_by_key(|(id, _)| *id);
    // Pass 1: duplicate ids, against the registry and within the group.
    for (i, (id, _)) in parts.iter().enumerate() {
        if registry.get(*id).is_some() || (i > 0 && parts[i - 1].0 == *id) {
            return Err(LayerError::DuplicateEffect(*id));
        }
    }
    // Passes 2, 2b and 3 (ids are unique now, so the first flaw is well defined).
    let views: Vec<_> = parts
        .iter()
        .map(|(_, part)| PartView {
            layer: part.layer,
            affected: &part.affected,
            modification: &part.modification,
        })
        .collect();
    let anchor = judge_group(&views).map_err(|(i, flaw)| match flaw {
        Flaw::Layer => LayerError::LayerMismatch {
            layer: parts[i].1.layer,
        },
        Flaw::Text(e) => e,
        Flaw::Link => LayerError::BadLink(parts[i].0),
    })?;
    let mut links = BTreeMap::new();
    if let Some(anchor) = anchor {
        let anchor = parts[anchor].0;
        let linked = parts
            .iter()
            .filter(|(_, p)| matches!(p.affected, Affected::SameAsLayer(_)));
        links.extend(linked.map(|(id, _)| (*id, anchor)));
    }
    // CR 611.2c: a resolved part's set is determined when the effect begins, each part
    // independently; CR 611.3a: a static part keeps its selector.
    let mut locked = Vec::with_capacity(parts.len());
    for (id, mut part) in parts {
        if part.origin == EffectOrigin::Resolved
            && let Affected::Selector(selector) = &part.affected
        {
            let set = resolve_affected_set(registry, env, part.source, part.controller, selector)?;
            part.affected = Affected::Objects(set);
        }
        locked.push((id, part));
    }
    Ok(PreparedGroup {
        parts: locked,
        links,
    })
}

/// The lock-in record of one per-object evaluation (CR 613.6): the effects that applied to the
/// object so far, and the links of `SameAsLayer` parts to their anchors. Lives only for that
/// evaluation, so static selectors are matched again on every computation (CR 611.3a). A board
/// pass keeps one per object; a clone serves only a nested source evaluation of the same object
/// ([`super::board`]), never another object.
#[derive(Clone)]
pub(super) struct LockRecord<'a> {
    /// `SameAsLayer` part to anchor, from the registry.
    links: &'a BTreeMap<EffectId, EffectId>,
    /// The effects that applied to the object earlier in this evaluation.
    applied: BTreeSet<EffectId>,
}

impl<'a> LockRecord<'a> {
    /// An empty record for one evaluation with `effects`.
    pub(super) fn new(effects: &'a ContinuousEffects) -> LockRecord<'a> {
        LockRecord {
            links: effects.links(),
            applied: BTreeSet::new(),
        }
    }

    /// Records that `effect` applied to the object.
    pub(super) fn record(&mut self, effect: EffectId) {
        if !self.links.is_empty() {
            self.applied.insert(effect);
        }
    }

    /// Whether the linked part `effect` applies (CR 613.6): its anchor applied to the object
    /// earlier in this evaluation. A part without a (registered) anchor applies to nothing.
    pub(super) fn linked_applies(&self, effect: EffectId) -> bool {
        self.links
            .get(&effect)
            .is_some_and(|anchor| self.applied.contains(anchor))
    }
}
