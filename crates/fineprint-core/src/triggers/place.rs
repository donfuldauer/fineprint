// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Putting waiting triggers on the stack (REQ-EVENT-002, REQ-ARCH-002; CR 603.3, CR 603.3b-d,
//! CR 700.2b-c, CR 101.4), and the "may" choice an optional trigger makes when it resolves
//! (CR 603.5).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::{
    EventKind, FilterValue, ModeSetAST, TargetSlotAST, Trigger, TriggeredAbilityAST,
};

use super::detect::WaitingTrigger;
use super::event::EventField;
use super::sourceless::SourcelessAbility;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceOption, ChoiceOptions, ChoicePayload, ChoiceReason,
    ChoiceResponse, ChoiceTarget, ChoiceType, ENUMERATION_LIMIT, Interrupt, PendingChoiceRequest,
    TargetSlot, ValidatorContract, ValidatorRule,
};

/// Where a pending trigger came from (REQ-EVENT-002).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TriggerOrigin {
    /// An event trigger found by [`detect`](super::detect) (CR 603.2).
    Event,
    /// A state trigger (CR 603.8).
    State,
    /// A delayed triggered ability (CR 603.7).
    Delayed,
    /// A reflexive triggered ability (CR 603.12).
    Reflexive,
    /// An inherent sourceless ability (CR 113.8 exception; CR 726.2, CR 727.2, CR 729.1,
    /// CR 702.179d).
    Sourceless(SourcelessAbility),
}

/// A triggered ability that has triggered and waits to be put on the stack, of any origin
/// (REQ-EVENT-002, CR 603.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingTrigger {
    /// Executable snapshot retained after the registration or source leaves.
    pub snapshot: Option<Box<TriggeredAbilityAST>>,
    /// Other eligible events in this batch, following the first in bindings.
    pub occurrences: Vec<BTreeMap<String, EventField>>,
    /// Where it came from.
    pub origin: TriggerOrigin,
    /// Its controller (CR 113.8, CR 603.3a; CR 603.7d-g for a delayed trigger).
    pub controller: PlayerId,
    /// Its source; `None` only for a sourceless trigger.
    pub source: Option<ObjectId>,
    /// The ability instance's id.
    pub ability_id: String,
    /// Bound variable name to value.
    pub bindings: BTreeMap<String, EventField>,
    /// Whether the effect is optional ("may", CR 603.5); the choice is made on resolution.
    pub optional: bool,
    /// True iff its trigger condition is another ability triggering: it goes on the stack in
    /// the second part of CR 603.3b.
    pub responds_to_trigger: bool,
    /// The ability-level target slots.
    pub targets: Vec<TargetSlotAST>,
    /// The modes; each mode may have its own target slots (CR 700.2c).
    pub modes: Option<ModeSetAST>,
}

crate::rename::rename_ids!(PendingTrigger { occurrences, source, bindings } keep { snapshot, origin, controller, ability_id, optional, responds_to_trigger, targets, modes });

/// Whether `ability`'s trigger condition is another ability triggering (CR 603.3b).
fn responds_to_trigger(ability: &TriggeredAbilityAST) -> bool {
    matches!(&ability.trigger, Trigger::Event(m) if m.kind == EventKind::Triggered)
}

impl PendingTrigger {
    /// A pending trigger with option, targets, modes and the CR 603.3b part read from
    /// `ability`.
    pub(super) fn new(
        origin: TriggerOrigin,
        controller: PlayerId,
        source: Option<ObjectId>,
        ability_id: String,
        bindings: BTreeMap<String, EventField>,
        ability: &TriggeredAbilityAST,
    ) -> PendingTrigger {
        PendingTrigger {
            snapshot: Some(Box::new(ability.clone())),
            occurrences: Vec::new(),
            origin,
            controller,
            source,
            ability_id,
            bindings,
            optional: ability.optional == Some(true),
            responds_to_trigger: responds_to_trigger(ability),
            targets: ability.targets.clone().unwrap_or_default(),
            modes: ability.modes.clone(),
        }
    }

    /// The pending trigger of a detected trigger `w` (REQ-EVENT-002). `optional`, `targets`
    /// and `modes` are copied from `ability` (absent: `false`, none, `None`);
    /// `responds_to_trigger` is true iff `ability`'s trigger is an event matcher of kind
    /// [`EventKind::Triggered`] (CR 603.3b). The ability id, source, controller and bindings
    /// are `w`'s.
    #[must_use]
    pub fn from_waiting(
        w: WaitingTrigger,
        ability: &TriggeredAbilityAST,
        origin: TriggerOrigin,
    ) -> PendingTrigger {
        PendingTrigger::new(
            origin,
            w.controller,
            Some(w.source),
            w.ability_id,
            w.bindings,
            ability,
        )
    }

    /// The text shown for this trigger in an `ORDER_SIMULTANEOUS_TRIGGERS` payload:
    /// `object <source> ability <id>`, or `player <controller> ability <id>` without a source.
    #[must_use]
    pub fn description(&self) -> String {
        match self.source {
            Some(o) => format!("object {} ability {}", o.get(), self.ability_id),
            None => format!(
                "player {} ability {}",
                self.controller.get(),
                self.ability_id
            ),
        }
    }
}

/// A trigger put on the stack, with its choices (REQ-EVENT-002, CR 603.3c-d).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackedTrigger {
    /// The trigger.
    pub trigger: PendingTrigger,
    /// The chosen modes, as original indices into `trigger.modes`, ascending; empty if it is not
    /// modal (CR 603.3c, CR 700.2b).
    pub modes: Vec<u32>,
    /// One target list per target slot: the ability-level slots first, in order, then the slots
    /// of each chosen mode, in ascending mode order (CR 603.3d, CR 700.2c).
    pub targets: Vec<Vec<ChoiceTarget>>,
}

/// Why a trigger was removed instead of being put on the stack (REQ-EVENT-002).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovedReason {
    /// No legal choice could be made: a required target slot cannot be filled, or no mode can
    /// be chosen (CR 603.3c, CR 603.3d, CR 700.2b). Maps to `TriggerRemovedEvent` with reason
    /// `NO_LEGAL_TARGETS` (SRS 15.4).
    NoLegalTargets,
    /// Its definition asks for something no choice can give, such as a target slot whose maximum
    /// is below its minimum (docs/DECISIONS.md "#412", point 7), or too few of its modes are left
    /// because some have a cost (docs/DECISIONS.md "#447").
    DefinitionError,
}

/// A trigger removed during placement (REQ-EVENT-002, CR 603.3c-d).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovedTrigger {
    /// The trigger.
    pub trigger: PendingTrigger,
    /// Why it was removed.
    pub reason: RemovedReason,
}

/// The outcome of [`place_triggers`] (REQ-EVENT-002).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TriggerPlacement {
    /// The triggers put on the stack, in that order: index 0 first (deepest); the last one is
    /// the topmost and resolves first (CR 603.3).
    pub stacked: Vec<StackedTrigger>,
    /// The removed triggers, in the order they were found to have no legal choice.
    pub removed: Vec<RemovedTrigger>,
}

/// What [`PlacementEnv::announce_x`] did (REQ-CAST-001, CR 107.3f).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum XAnnouncement {
    /// Nothing announced needs an X that isn't defined.
    NotNeeded,
    /// The trigger with the X its controller chose.
    Chosen(Box<PendingTrigger>),
    /// No X leaves a legal choice of targets: the ability is removed (CR 603.3d).
    NoLegalValue,
}

/// The game state as seen by trigger placement (REQ-EVENT-002, REQ-ARCH-002). The integration
/// unit implements it on the real state; tests implement it with fakes.
pub trait PlacementEnv {
    /// Joint target restriction and public values for a triggered ability.
    /// An environment without object characteristics cannot offer candidates
    /// for a maximum total.
    fn target_constraint(
        &self,
        _trigger: &PendingTrigger,
        slot: &TargetSlotAST,
        _legal: &[ChoiceTarget],
    ) -> Option<crate::choice::TargetConstraint> {
        use crate::choice::TargetConstraint as C;
        if let Some(total) = &slot.total {
            return Some(C::Total {
                metric: total.metric,
                max: 0,
                values: Default::default(),
            });
        }
        slot.group.map(C::Group)
    }

    /// Legal groups for a target slot. The ordinary host groups by
    /// graveyard. Without such information allow only singleton choices.
    fn target_groups(
        &self,
        slot: &TargetSlotAST,
        legal: &[ChoiceTarget],
    ) -> Vec<Vec<ChoiceTarget>> {
        if slot.single_graveyard == Some(true) || slot.group.is_some() {
            legal.iter().copied().map(|t| vec![t]).collect()
        } else {
            vec![]
        }
    }
    /// Chooses the X that the targets or the division of `trigger` need and nothing defines: of
    /// the ability itself for no `modes`, otherwise of these chosen modes too (CR 107.3f, 603.3d).
    ///
    /// # Errors
    /// The suspension of the question, or an X without a legal choice.
    fn announce_x(
        &self,
        _choices: &mut ChoiceContext<'_>,
        _trigger: &PendingTrigger,
        _modes: &[u32],
    ) -> Result<XAnnouncement, Interrupt> {
        Ok(XAnnouncement::NotNeeded)
    }

    /// Was this mode of this triggered ability already chosen within the
    /// mode set's period, before the current placement began?
    fn mode_already_chosen(&self, _trigger: &PendingTrigger, _mode: u32) -> bool {
        false
    }

    /// Whether some X opens a mode that has too few legal targets without one (CR 603.3c).
    fn x_opens_mode(&self, _trigger: &PendingTrigger, _mode: u32) -> bool {
        false
    }

    /// The players of whom one chooses the targets of `slots[slot]`, once those of the earlier
    /// slots are `chosen` (CR 603.3d). Only asked for a slot with a `chooser`.
    fn slot_choosers(
        &self,
        trigger: &PendingTrigger,
        _slots: &[TargetSlotAST],
        _slot: usize,
        _chosen: &[Vec<ChoiceTarget>],
    ) -> Vec<PlayerId> {
        vec![trigger.controller]
    }

    /// Whether the complete choice is legal together (CR 115.3). Distinct
    /// uses of target may ordinarily share a target.
    fn target_combination_legal(
        &self,
        _trigger: &PendingTrigger,
        _modes: &[usize],
        _targets: &[Vec<ChoiceTarget>],
        _stacked: &[StackedTrigger],
    ) -> bool {
        true
    }

    /// The legal targets of slot `slot` of `trigger` as it is about to be put on the stack.
    /// `mode: None` names the ability-level slot `trigger.targets[slot]`; `mode: Some(i)` names
    /// slot `slot` of original mode `i` (`trigger.modes.modes[i].targets`). `stacked_so_far` is
    /// what this placement has already put on the stack. Ascending, no duplicates.
    fn legal_targets(
        &self,
        trigger: &PendingTrigger,
        mode: Option<usize>,
        slot: usize,
        stacked_so_far: &[StackedTrigger],
    ) -> Vec<ChoiceTarget>;

    /// May the player ordering simultaneous triggers see `object`'s id (REQ-EVENT-002,
    /// CR 603.3b, CR 101.4c)? Used only to tell apart, in an `ORDER_SIMULTANEOUS_TRIGGERS`
    /// payload, triggers that would otherwise have the same label: an object binding is shown
    /// only if this returns true.
    ///
    /// Default: `false` (show no object). The integration unit overrides it with the real
    /// visibility rule (docs/DECISIONS.md, "#31 FP-030 CR round 1 — ordering labels").
    fn is_public_object(&self, object: ObjectId) -> bool {
        let _ = object;
        false
    }

    /// Whether the id of `source` is hidden from the player asked about its trigger
    /// (REQ-CORE-004): a card that went to a library as it was cycled still triggers there
    /// (CR 702.29c). Its label then names no object.
    ///
    /// Default: `false`.
    fn hides_source(&self, source: ObjectId) -> bool {
        let _ = source;
        false
    }
}

/// [`PendingTrigger::description`], without the id of a source that `env` hides.
fn label<E: PlacementEnv + ?Sized>(env: &E, t: &PendingTrigger) -> String {
    if t.source.is_some_and(|o| env.hides_source(o)) {
        return format!("hidden card ability {}", t.ability_id);
    }
    t.description()
}

fn procedure_error(text: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(text))
}

fn to_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn to_usize(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// `min(n!, ENUMERATION_LIMIT)`.
fn permutations_capped(n: usize) -> u64 {
    let mut f: u64 = 1;
    for i in 2..=to_u64(n) {
        f = f.saturating_mul(i);
        if f >= ENUMERATION_LIMIT {
            return ENUMERATION_LIMIT;
        }
    }
    f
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

/// `min(number of valid CHOOSE_TARGETS answers, ENUMERATION_LIMIT)`: per slot, the subsets of
/// its legal targets of a size in `min..=max`, multiplied over the slots.
fn target_answers_capped(slots: &[TargetSlot]) -> u64 {
    let mut product: u64 = 1;
    for slot in slots {
        let n = to_u64(slot.legal.len());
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

/// `min(number of valid CHOOSE_MODES answers, ENUMERATION_LIMIT)`: the sets of `min..=max`
/// distinct modes among `k` legal modes (CR 700.2b).
fn mode_answers_capped(k: u64, min: u64, max: u64) -> u64 {
    let mut sum: u64 = 0;
    let mut j = min;
    while j <= max && sum < ENUMERATION_LIMIT {
        sum = sum.saturating_add(binomial_capped(k, j));
        j += 1;
    }
    sum.min(ENUMERATION_LIMIT)
}

/// The legal targets `env` gives, sorted ascending without duplicates (R3).
fn legal_for<E: PlacementEnv + ?Sized>(
    env: &E,
    trigger: &PendingTrigger,
    mode: Option<usize>,
    slot: usize,
    stacked: &[StackedTrigger],
) -> Vec<ChoiceTarget> {
    let set: BTreeSet<ChoiceTarget> = env
        .legal_targets(trigger, mode, slot, stacked)
        .into_iter()
        .collect();
    set.into_iter().collect()
}

/// One slot to fill: the AST slot and its legal targets.
struct SlotChoice<'a> {
    ast: &'a TargetSlotAST,
    previous: Option<fineprint_dsl::ability::PreviousTarget>,
    constraint: Option<crate::choice::TargetConstraint>,
    legal: Vec<ChoiceTarget>,
    groups: Vec<Vec<ChoiceTarget>>,
}

impl SlotChoice<'_> {
    /// CR 603.3d: a required slot with fewer legal targets than its minimum has no legal
    /// choice.
    fn unfillable(&self) -> bool {
        self.request_slot().legal.len() < to_usize(self.ast.min)
    }

    fn request_slot(&self) -> TargetSlot {
        TargetSlot {
            distinct_groups: self.ast.distinct_groups(),
            constraint: self.constraint.clone(),
            previous: self.previous,
            groups: self.groups.clone(),
            min: if self.ast.per_opponent == Some(true) && self.ast.min > 0 {
                to_u64(self.groups.len()).max(1)
            } else {
                u64::from(self.ast.min)
            },
            max: u64::from(self.ast.max).min(to_u64(self.legal.len())),
            legal: self.legal.clone(),
            current: Vec::new(),
        }
        .constrain()
    }
}

/// The `ORDER_SIMULTANEOUS_TRIGGERS` labels of `group` (CR 603.3b, CR 101.4c): each trigger's
/// [`PendingTrigger::description`]; a trigger whose description another trigger of the group
/// shares gets ` with ` and its chooser-visible bindings appended, in name order:
/// `<name>=player <n>` for a player, `<name>=object <n>` for an object `env` says is public.
/// Values and non-public objects are never shown; with nothing to show the label stays the
/// description.
fn order_labels<E: PlacementEnv + ?Sized>(env: &E, group: &[PendingTrigger]) -> Vec<String> {
    let base: Vec<String> = group.iter().map(|t| label(env, t)).collect();
    let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
    for b in &base {
        *uses.entry(b.as_str()).or_insert(0) += 1;
    }
    group
        .iter()
        .zip(&base)
        .map(|(t, b)| {
            if uses.get(b.as_str()).copied().unwrap_or(0) < 2 {
                return b.clone();
            }
            let shown: Vec<String> = t
                .bindings
                .iter()
                .filter_map(|(name, value)| match value {
                    EventField::Player(pl) => Some(format!("{name}=player {}", pl.get())),
                    EventField::Object(ob) if env.is_public_object(*ob) => {
                        Some(format!("{name}=object {}", ob.get()))
                    }
                    _ => None,
                })
                .collect();
            if shown.is_empty() {
                b.clone()
            } else {
                format!("{b} with {}", shown.join(", "))
            }
        })
        .collect()
}

/// Asks the order of one player's triggers of one part (CR 603.3b, CR 101.4c). Returns the
/// indices into `group` in the order they go on the stack.
fn ask_order<E: PlacementEnv + ?Sized>(
    env: &E,
    ctx: &mut ChoiceContext<'_>,
    player: PlayerId,
    group: &[PendingTrigger],
) -> Result<Vec<usize>, Interrupt> {
    let n = group.len();
    let count = to_u64(n);
    let identity: Vec<u32> = (0..n).filter_map(|i| u32::try_from(i).ok()).collect();
    let options = if permutations_capped(n) < ENUMERATION_LIMIT {
        ChoiceOptions::Enumerated(
            (0..n)
                .map(|i| ChoiceOption::Number(i64::try_from(i).unwrap_or(i64::MAX)))
                .collect(),
        )
    } else {
        ChoiceOptions::Validator(ValidatorContract {
            min: count,
            max: count,
            rule: ValidatorRule::Payload,
        })
    };
    let request = PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser: player,
        choice_type: ChoiceType::OrderSimultaneousTriggers,
        reason: ChoiceReason {
            cr: "CR 603.3b".to_owned(),
            source: None,
        },
        min: count,
        max: count,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::OrderTriggers { order: identity },
        options,
        payload: ChoicePayload::OrderSimultaneousTriggers {
            triggers: order_labels(env, group),
        },
    };
    match ctx.ask(request)? {
        ChoiceResponse::OrderTriggers { order } => {
            let mut seen = BTreeSet::new();
            let mut out = Vec::with_capacity(n);
            for i in order {
                let i = to_usize(i);
                if i >= n || !seen.insert(i) {
                    return Err(procedure_error(format!(
                        "ORDER_TRIGGERS answer is not a permutation of {n} triggers"
                    )));
                }
                out.push(i);
            }
            if out.len() != n {
                return Err(procedure_error(format!(
                    "ORDER_TRIGGERS answer is not a permutation of {n} triggers"
                )));
            }
            Ok(out)
        }
        other => Err(procedure_error(format!(
            "{} does not answer ORDER_SIMULTANEOUS_TRIGGERS",
            other.wire_name()
        ))),
    }
}

/// Asks the modes of `trigger` among its `legal` modes (original indices) (CR 603.3c,
/// CR 700.2b). Returns the chosen original indices, ascending.
fn ask_modes(
    ctx: &mut ChoiceContext<'_>,
    trigger: &PendingTrigger,
    set: &ModeSetAST,
    legal: &[usize],
    most: usize,
) -> Result<Vec<usize>, Interrupt> {
    let labels: Vec<String> = legal
        .iter()
        .filter_map(|&i| set.modes.get(i).map(|m| m.id.clone()))
        .collect();
    let max = set.max.min(u32::try_from(most).unwrap_or(u32::MAX));
    if set.or_none == Some(true) {
        // CR 603.3c. "You may choose two": a number between none and that many is asked again.
        let chosen = ask_indices(ctx, trigger, legal, labels.clone(), 0, max, "CR 603.3c")?;
        if chosen.is_empty() || chosen.len() >= to_usize(set.min) {
            return Ok(chosen);
        }
    }
    ask_indices(ctx, trigger, legal, labels, set.min, max, "CR 603.3c")
}

/// The binding of a random number for a choice of modes at random. It is drawn before placement,
/// below [`mode_rolls`], and is gone once the modes are chosen.
pub(crate) const MODE_ROLL: &str = "$modeRoll";
/// The random number that names the random targets of a triggered ability, below
/// [`TARGET_ROLLS`].
pub(crate) const TARGET_ROLL: &str = "$targetRoll";
/// Every number of legal targets up to 40 divides this, so that each is as likely as another.
pub(crate) const TARGET_ROLLS: i64 = 5_342_931_457_063_200;

/// How many equally likely rolls the choice among up to `modes` modes needs: `modes!`, which every
/// smaller number of legal modes divides evenly. `None` if that is too large.
pub(crate) fn mode_rolls(modes: usize) -> Option<i64> {
    (1..=i64::try_from(modes).ok()?).try_fold(1i64, i64::checked_mul)
}

/// The `n` of `legal` that `roll` names, ascending.
fn roll_modes(roll: i64, mut legal: Vec<usize>, n: usize) -> Vec<usize> {
    let mut roll = usize::try_from(roll).unwrap_or(0);
    let mut chosen = Vec::with_capacity(n);
    while chosen.len() < n && !legal.is_empty() {
        let left = legal.len();
        chosen.push(legal.remove(roll % left));
        roll /= left;
    }
    chosen.sort_unstable();
    chosen
}

fn ask_indices(
    ctx: &mut ChoiceContext<'_>,
    trigger: &PendingTrigger,
    legal: &[usize],
    labels: Vec<String>,
    minimum: u32,
    maximum: u32,
    rule: &str,
) -> Result<Vec<usize>, Interrupt> {
    let k = legal.len();
    let min = u64::from(minimum);
    let max = u64::from(maximum).min(to_u64(k));
    let default: Vec<u32> = (0..minimum).collect();
    // The choice contract: ENUMERATION_LIMIT or more valid answers use a validator.
    let options = if mode_answers_capped(to_u64(k), min, max) < ENUMERATION_LIMIT {
        ChoiceOptions::Enumerated(
            (0..k)
                .filter_map(|i| u32::try_from(i).ok())
                .map(ChoiceOption::Mode)
                .collect(),
        )
    } else {
        ChoiceOptions::Validator(ValidatorContract {
            min,
            max,
            rule: ValidatorRule::Modes {
                count: to_u64(k),
                repeats_allowed: false,
            },
        })
    };
    let request = PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser: trigger.controller,
        choice_type: ChoiceType::ChooseModes,
        reason: ChoiceReason {
            cr: rule.to_owned(),
            source: trigger.source,
        },
        min,
        max,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SelectModes { modes: default },
        options,
        payload: ChoicePayload::ChooseModes {
            labels,
            repeats_allowed: false,
            mode_costs: Vec::new(),
        },
    };
    match ctx.ask(request)? {
        ChoiceResponse::SelectModes { modes } => {
            let mut chosen = BTreeSet::new();
            for m in modes {
                let original = legal
                    .get(to_usize(m))
                    .copied()
                    .ok_or_else(|| procedure_error(format!("mode index {m} is out of range")))?;
                chosen.insert(original);
            }
            Ok(chosen.into_iter().collect())
        }
        other => Err(procedure_error(format!(
            "{} does not answer CHOOSE_MODES",
            other.wire_name()
        ))),
    }
}

// Advance one slot to its next distinct subset, ordered by size and then
// lexicographically. Reset exhausted slots for carry to the preceding slot.
fn advance(slot: &TargetSlot, indices: &mut Vec<usize>) -> bool {
    let n = slot.legal.len();
    let k = indices.len();
    for i in (0..k).rev() {
        if indices[i] < n - k + i {
            let next = indices[i] + 1;
            indices.truncate(i);
            indices.extend(next..next + (k - i));
            return true;
        }
    }
    let grow = to_u64(k) < slot.max;
    let size = if grow {
        k + 1
    } else {
        usize::try_from(slot.min).unwrap_or(n)
    };
    *indices = (0..size).collect();
    grow
}

/// Asks the targets of `trigger` for `slots` (CR 603.3d).
fn ask_targets(
    ctx: &mut ChoiceContext<'_>,
    trigger: &PendingTrigger,
    chooser: PlayerId,
    slots: &[SlotChoice<'_>],
    valid: impl Fn(&[Vec<ChoiceTarget>]) -> bool,
) -> Result<Option<Vec<Vec<ChoiceTarget>>>, Interrupt> {
    let request_slots: Vec<TargetSlot> = slots.iter().map(SlotChoice::request_slot).collect();
    let Some(start) = TargetSlot::minimum_answer(&request_slots) else {
        return Ok(None);
    };
    let min = request_slots
        .iter()
        .fold(0u64, |acc, s| acc.saturating_add(s.min));
    let max = request_slots
        .iter()
        .fold(0u64, |acc, s| acc.saturating_add(s.max));
    // CR 603.3d. Search lazily, without storing the Cartesian product.
    let mut indices: Vec<Vec<usize>> = request_slots
        .iter()
        .zip(start)
        .map(|(s, chosen)| {
            chosen
                .iter()
                .filter_map(|t| s.legal.binary_search(t).ok())
                .collect()
        })
        .collect();
    let default = loop {
        let candidate: Vec<Vec<_>> = request_slots
            .iter()
            .zip(&indices)
            .map(|(s, ii)| ii.iter().map(|&i| s.legal[i]).collect())
            .collect();
        if request_slots
            .iter()
            .zip(&candidate)
            .enumerate()
            .all(|(i, (s, ts))| {
                s.follows(
                    TargetSlot::prior(&request_slots, &candidate, i).as_deref(),
                    ts,
                )
            })
            && valid(&candidate)
        {
            break candidate;
        }
        if !request_slots
            .iter()
            .zip(&mut indices)
            .rev()
            .any(|(s, ii)| advance(s, ii))
        {
            return Ok(None);
        }
    };
    let options = if target_answers_capped(&request_slots) < ENUMERATION_LIMIT {
        let all: BTreeSet<ChoiceTarget> = request_slots
            .iter()
            .flat_map(|s| s.legal.iter().copied())
            .collect();
        ChoiceOptions::Enumerated(
            all.into_iter()
                .map(|t| match t {
                    ChoiceTarget::Player(p) => ChoiceOption::Player(p),
                    ChoiceTarget::Object(o) => ChoiceOption::Object(o),
                })
                .collect(),
        )
    } else {
        ChoiceOptions::Validator(ValidatorContract {
            min,
            max,
            rule: ValidatorRule::Payload,
        })
    };
    let request = PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser,
        choice_type: ChoiceType::ChooseTargets,
        reason: ChoiceReason {
            cr: "CR 603.3d".to_owned(),
            source: trigger.source,
        },
        min,
        max,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SelectTargets { targets: default },
        options,
        payload: ChoicePayload::ChooseTargets {
            slots: request_slots,
            may_keep_illegal: false,
        },
    };
    let request_id = request.request_id;
    let answer = ctx.ask(request.clone())?;
    request.validate(&answer).map_err(|explanation| {
        Interrupt::Error(ChoiceError::Invalid {
            request_id,
            explanation,
        })
    })?;
    match answer {
        ChoiceResponse::SelectTargets { targets } if valid(&targets) => Ok(Some(targets)),
        ChoiceResponse::SelectTargets { .. } => Err(Interrupt::Error(ChoiceError::Invalid {
            request_id,
            explanation: "illegal combination of trigger targets".into(),
        })),
        other => Err(procedure_error(format!(
            "{} does not answer CHOOSE_TARGETS",
            other.wire_name()
        ))),
    }
}

/// CR 603.3d. Asks for the targets of a trigger with a slot that another player fills, in slot
/// order: the controller for their slots together, and another chooser for a slot of theirs alone.
/// Of several players the controller picks one who can choose. The trigger then names that player.
/// `None` if a slot can't be filled.
fn ask_each_chooser<E: PlacementEnv + ?Sized>(
    env: &E,
    ctx: &mut ChoiceContext<'_>,
    trigger: &mut PendingTrigger,
    modes: &[usize],
    stacked: &[StackedTrigger],
) -> Result<Option<Vec<Vec<ChoiceTarget>>>, Interrupt> {
    let asts = |t: &PendingTrigger| -> Vec<TargetSlotAST> {
        slot_choices(env, t, modes, stacked)
            .iter()
            .map(|s| s.ast.clone())
            .collect()
    };
    let mut targets = Vec::new();
    let mut next = 0;
    loop {
        let slots = asts(trigger);
        let Some(slot) = slots.get(next) else {
            break;
        };
        let mut chooser = trigger.controller;
        let mut end = next + 1;
        if slot.chooser.is_some() {
            let mut able = Vec::new();
            for player in env.slot_choosers(trigger, &slots, next, &targets) {
                let mut settled = trigger.clone();
                settle_slot_chooser(&mut settled, modes, next, player);
                let request = slot_choices(env, &settled, modes, stacked)[next].request_slot();
                if TargetSlot::minimum_answer(&[request]).is_some() {
                    able.push((player, settled));
                }
            }
            let players: Vec<PlayerId> = able.iter().map(|(p, _)| *p).collect();
            chooser = match players.as_slice() {
                [] => return Ok(None),
                [only] => *only,
                _ => ask_player(ctx, trigger, players)?,
            };
            let Some((_, settled)) = able.into_iter().find(|(p, _)| *p == chooser) else {
                return Err(procedure_error(
                    "the player can't choose the targets".into(),
                ));
            };
            *trigger = settled;
        } else {
            while slots.get(end).is_some_and(|s| s.chooser.is_none()) {
                end += 1;
            }
        }
        let choices = slot_choices(env, trigger, modes, stacked);
        let Some(chosen) = ask_targets(ctx, trigger, chooser, &choices[next..end], |_| true)?
        else {
            return Ok(None);
        };
        targets.extend(chosen);
        next = end;
    }
    Ok(env
        .target_combination_legal(trigger, modes, &targets, stacked)
        .then_some(targets))
}

/// Records in `trigger` who chooses the targets of slot `n`, counted over the ability-level slots
/// and then those of the chosen modes.
fn settle_slot_chooser(
    trigger: &mut PendingTrigger,
    modes: &[usize],
    mut n: usize,
    player: PlayerId,
) {
    let mut lists = vec![&mut trigger.targets];
    if let Some(set) = &mut trigger.modes {
        for (i, mode) in set.modes.iter_mut().enumerate() {
            if modes.contains(&i) {
                lists.extend(mode.targets.as_mut());
            }
        }
    }
    for list in lists {
        if let Some(slot) = list.get_mut(n) {
            slot.settle_chooser(player.get());
            return;
        }
        n -= list.len();
    }
}

/// Asks the controller which of `players` chooses the targets of a slot (CR 603.3d).
fn ask_player(
    ctx: &mut ChoiceContext<'_>,
    trigger: &PendingTrigger,
    players: Vec<PlayerId>,
) -> Result<PlayerId, Interrupt> {
    let request = PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser: trigger.controller,
        choice_type: ChoiceType::ChoosePlayer,
        reason: ChoiceReason {
            cr: "CR 603.3d".to_owned(),
            source: trigger.source,
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SubmitPlayer { player: players[0] },
        options: ChoiceOptions::Enumerated(
            players.iter().copied().map(ChoiceOption::Player).collect(),
        ),
        payload: ChoicePayload::ChoosePlayer { players },
    };
    match ctx.ask(request)? {
        ChoiceResponse::SubmitPlayer { player } => Ok(player),
        other => Err(procedure_error(format!(
            "{} does not answer CHOOSE_PLAYER",
            other.wire_name()
        ))),
    }
}

/// Records `trigger` as removed for having no legal choice (CR 603.3c, CR 603.3d).
fn remove(placement: &mut TriggerPlacement, trigger: PendingTrigger) -> Result<(), Interrupt> {
    placement.removed.push(RemovedTrigger {
        trigger,
        reason: RemovedReason::NoLegalTargets,
    });
    Ok(())
}

/// CR 700.2, 115.3. The relation of the target of `mode` to those of the modes chosen before it, if
/// each of them needs another target.
fn apart(
    set: Option<&ModeSetAST>,
    mode: Option<usize>,
    chosen: &[usize],
) -> Option<fineprint_dsl::ability::PreviousTarget> {
    let differ = set.is_some_and(|set| set.different_targets == Some(true));
    (differ && mode.is_some() && mode != chosen.first().copied())
        .then_some(fineprint_dsl::ability::PreviousTarget::Different)
}

/// How many of the `legal` modes can be chosen together: each needs a target of its own if the set
/// says so.
fn most_modes<E: PlacementEnv + ?Sized>(
    env: &E,
    trigger: &PendingTrigger,
    set: &ModeSetAST,
    legal: &[usize],
    stacked: &[StackedTrigger],
) -> usize {
    if set.different_targets != Some(true) || legal.len() > 12 {
        return legal.len();
    }
    (1u32..1 << legal.len())
        .filter_map(|bits| {
            let some: Vec<usize> = (0..legal.len())
                .filter(|i| bits & (1 << i) != 0)
                .map(|i| legal[i])
                .collect();
            let slots: Vec<TargetSlot> = slot_choices(env, trigger, &some, stacked)
                .iter()
                .map(SlotChoice::request_slot)
                .collect();
            TargetSlot::minimum_answer(&slots).map(|_| some.len())
        })
        .max()
        .unwrap_or(0)
}

/// The ability-level slots, then the slots of each of these modes, with their legal targets.
fn slot_choices<'a, E: PlacementEnv + ?Sized>(
    env: &E,
    trigger: &'a PendingTrigger,
    modes: &[usize],
    stacked: &[StackedTrigger],
) -> Vec<SlotChoice<'a>> {
    let mode_slots = |i: usize| {
        let mode = trigger.modes.as_ref().and_then(|set| set.modes.get(i));
        mode.and_then(|m| m.targets.as_deref()).unwrap_or_default()
    };
    std::iter::once((None, trigger.targets.as_slice()))
        .chain(modes.iter().map(|&i| (Some(i), mode_slots(i))))
        .flat_map(|(mode, asts)| asts.iter().enumerate().map(move |(j, ast)| (mode, j, ast)))
        .map(|(mode, j, ast)| {
            let legal = legal_for(env, trigger, mode, j, stacked);
            SlotChoice {
                ast,
                previous: ast
                    .previous
                    .or_else(|| apart(trigger.modes.as_ref(), mode, modes)),
                constraint: env.target_constraint(trigger, ast, &legal),
                groups: env.target_groups(ast, &legal),
                legal,
            }
        })
        .collect()
}

/// A slot whose maximum is below its minimum can't be asked.
fn check_slots(slots: &[TargetSlotAST]) -> Result<(), Interrupt> {
    match slots.iter().find(|s| s.max < s.min) {
        None => Ok(()),
        Some(s) => {
            let text = format!("a target slot has max {} below min {}", s.max, s.min);
            Err(crate::choice::DefinitionError::new(text).into())
        }
    }
}

/// Puts one trigger on the stack with its modes and targets, or finds it has no legal choice
/// (CR 603.3c, CR 603.3d, CR 700.2b, CR 700.2c).
fn put_one<E: PlacementEnv + ?Sized>(
    env: &E,
    ctx: &mut ChoiceContext<'_>,
    trigger: PendingTrigger,
    placement: &mut TriggerPlacement,
) -> Result<(), Interrupt> {
    let mut trigger = match env.announce_x(ctx, &trigger, &[])? {
        XAnnouncement::NotNeeded => trigger,
        XAnnouncement::Chosen(announced) => *announced,
        XAnnouncement::NoLegalValue => return remove(placement, trigger),
    };
    check_slots(&trigger.targets)?;
    // (a) Ability-level slots: CR 603.3d, an unfillable required slot removes the ability.
    if slot_choices(env, &trigger, &[], &placement.stacked)
        .iter()
        .any(SlotChoice::unfillable)
    {
        return remove(placement, trigger);
    }
    // (b) Modes: CR 603.3c, CR 700.2b; a mode whose own required targets cannot be chosen can't
    // be chosen. CR 700.2c: a mode's targets are needed only if that mode is chosen.
    let mut chosen_modes: Vec<usize> = Vec::new();
    if let Some(set) = &trigger.modes {
        let mut legal_modes = Vec::new();
        if set.max < set.min {
            return Err(crate::choice::DefinitionError::new(
                "a set of modes has a maximum below its minimum",
            )
            .into());
        }
        if set.max == 0 {
            // CR 603.3c. No mode can be chosen.
            return remove(placement, trigger);
        }
        let mut costed = false;
        for (i, mode) in set.modes.iter().enumerate() {
            // CR 603.3c, 603.3d. Only 601.2c-d apply to a trigger, so no step pays for a mode. One
            // with a cost can't be chosen, whatever its targets or X are (docs/DECISIONS.md "#447").
            if mode.cost.is_some() {
                costed = true;
                continue;
            }
            // CR 603.3b-c. Earlier triggers in this APNAP placement
            // already chose their modes. A resumed choice has not committed
            // them to the host until the entire placement succeeds.
            if set.once_per.is_some() {
                let index = u32::try_from(i)
                    .map_err(|_| crate::choice::DefinitionError::new("mode index overflow"))?;
                if trigger.source.is_none()
                    || env.mode_already_chosen(&trigger, index)
                    || placement.stacked.iter().any(|prior| {
                        prior.trigger.source == trigger.source
                            && (prior.trigger.ability_id == trigger.ability_id
                                || set.once_group.is_some()
                                    && (prior.trigger.modes.as_ref())
                                        .is_some_and(|m| m.once_group == set.once_group))
                            && prior.modes.contains(&index)
                    })
                {
                    continue;
                }
            }
            let asts = mode.targets.as_deref().unwrap_or_default();
            check_slots(asts)?;
            let requests: Vec<_> = asts
                .iter()
                .enumerate()
                .map(|(j, ast)| {
                    let legal = legal_for(env, &trigger, Some(i), j, &placement.stacked);
                    SlotChoice {
                        ast,
                        previous: ast.previous,
                        constraint: env.target_constraint(&trigger, ast, &legal),
                        groups: env.target_groups(ast, &legal),
                        legal,
                    }
                    .request_slot()
                })
                .collect();
            let filled = TargetSlot::minimum_answer(&requests).is_some();
            if filled || u32::try_from(i).is_ok_and(|i| env.x_opens_mode(&trigger, i)) {
                legal_modes.push(i);
            }
        }
        let most = most_modes(env, &trigger, set, &legal_modes, &placement.stacked);
        if most == 0 || most < to_usize(set.min) {
            if costed {
                let why = "too few modes without a cost can be chosen";
                return Err(crate::choice::DefinitionError::new(why).into());
            }
            return remove(placement, trigger);
        }
        chosen_modes = match (set.random, trigger.bindings.get(MODE_ROLL)) {
            (Some(true), Some(EventField::Value(FilterValue::Int(roll)))) => {
                roll_modes(*roll, legal_modes, to_usize(set.min))
            }
            _ => ask_modes(ctx, &trigger, set, &legal_modes, most)?,
        };
        trigger.bindings.remove(MODE_ROLL);
        if chosen_modes.is_empty() {
            // CR 603.3c: if no mode is chosen, the ability is removed from the stack.
            return remove(placement, trigger);
        }
    }
    let modes: Vec<u32> = chosen_modes
        .iter()
        .filter_map(|&i| u32::try_from(i).ok())
        .collect();
    let mut trigger = match env.announce_x(ctx, &trigger, &modes)? {
        XAnnouncement::NotNeeded => trigger,
        XAnnouncement::Chosen(announced) => *announced,
        XAnnouncement::NoLegalValue => return remove(placement, trigger),
    };
    // (c) Targets: CR 603.3d, the ability-level slots then each chosen mode's slots.
    let slots = slot_choices(env, &trigger, &chosen_modes, &placement.stacked);
    let targets = if slots.is_empty() {
        Vec::new()
    } else if slots.iter().any(|s| s.ast.chooser.is_some()) {
        let answer = ask_each_chooser(env, ctx, &mut trigger, &chosen_modes, &placement.stacked)?;
        let Some(answer) = answer else {
            return remove(placement, trigger);
        };
        answer
    } else if let ([slot], Some(EventField::Value(FilterValue::Int(roll)))) =
        (slots.as_slice(), trigger.bindings.get(TARGET_ROLL))
    {
        let n = to_usize(slot.ast.min);
        if slot.legal.len() < n {
            return remove(placement, trigger);
        }
        let drawn = roll_modes(*roll, (0..slot.legal.len()).collect(), n);
        let targets = vec![drawn.into_iter().map(|i| slot.legal[i]).collect()];
        if !env.target_combination_legal(&trigger, &chosen_modes, &targets, &placement.stacked) {
            return remove(placement, trigger);
        }
        trigger.bindings.remove(TARGET_ROLL);
        targets
    } else {
        let Some(answer) = ask_targets(ctx, &trigger, trigger.controller, &slots, |targets| {
            env.target_combination_legal(&trigger, &chosen_modes, targets, &placement.stacked)
        })?
        else {
            return remove(placement, trigger);
        };
        answer
    };
    // (d) CR 603.3: it becomes the topmost object on the stack. No optional ask (CR 603.5).
    placement.stacked.push(StackedTrigger {
        trigger,
        modes,
        targets,
    });
    Ok(())
}

/// Puts the waiting triggers on the stack (REQ-EVENT-002, REQ-ARCH-002; CR 603.3b-d,
/// CR 700.2b-c, CR 101.4).
///
/// `apnap` lists the players in APNAP order (the active player first, then turn order,
/// CR 101.4); `waiting` is in creation order. The two-part process of CR 603.3b: first every
/// trigger whose condition is not another ability triggering, then the rest; within each part
/// the players in `apnap` order, a player without a trigger in that part skipped. A player with
/// two or more triggers in a part orders them with one `ORDER_SIMULTANEOUS_TRIGGERS` request
/// (the first answer index goes on the stack first); with fewer, nothing is asked (a recorded
/// inference). Then each trigger in that order, as it goes on the stack: an unfillable required
/// ability-level target slot removes it (CR 603.3d, after
/// [`PlacementEnv::announce_x`]); if modal, only modes without a cost whose own required
/// slots can be filled are offered (CR 603.3c, CR 700.2b), too few removes it, otherwise one
/// `CHOOSE_MODES` request; then one `CHOOSE_TARGETS` request for the ability-level slots and the
/// chosen modes' slots (CR 700.2c), if there are any. The optional "may" is not asked here
/// (CR 603.5; see [`ask_optional_trigger`]). The state-based-action loop of CR 603.3b is the
/// caller's.
///
/// A pure function of (`env`, `apnap`, `waiting`, the answers): it re-runs from scratch after
/// each accepted answer (the choice module's suspension model).
///
/// # Errors
/// [`Interrupt::Pending`] (a player must decide), or [`Interrupt::Error`] with
/// [`ChoiceError::Procedure`] if a trigger's controller is not in `apnap`, `apnap` lists a
/// player twice, or an answer has the wrong shape; or any error of [`ChoiceContext::ask`].
pub fn place_triggers<E: PlacementEnv + ?Sized>(
    env: &E,
    ctx: &mut ChoiceContext<'_>,
    apnap: &[PlayerId],
    mut waiting: Vec<PendingTrigger>,
) -> Result<TriggerPlacement, Interrupt> {
    let mut seen = BTreeSet::new();
    for p in apnap {
        if !seen.insert(*p) {
            return Err(procedure_error(format!(
                "player {} is listed twice in the APNAP order",
                p.get()
            )));
        }
    }
    if let Some(t) = waiting.iter().find(|t| !seen.contains(&t.controller)) {
        return Err(procedure_error(format!(
            "trigger controller player {} is not in the APNAP order",
            t.controller.get()
        )));
    }
    // CR 603.7b. Resolve each occurrence before ordering. Labels never disclose
    // hidden object bindings. The pending instance retains the chosen bindings.
    for player in apnap {
        for trigger in waiting
            .iter_mut()
            .filter(|t| t.controller == *player && !t.occurrences.is_empty())
        {
            let ids: Vec<_> = (0..=trigger.occurrences.len()).collect();
            let labels = ids.iter().map(|n| format!("event {}", n + 1)).collect();
            let selected = ask_indices(ctx, trigger, &ids, labels, 1, 1, "CR 603.7b")?;
            if let Some(i) = selected.first().and_then(|n| n.checked_sub(1)) {
                trigger.bindings = trigger.occurrences.swap_remove(i);
            }
            trigger.occurrences.clear();
        }
    }
    let mut placement = TriggerPlacement::default();
    // CR 603.3b: part 1, then part 2 (abilities that trigger on another ability triggering).
    for part in [false, true] {
        // CR 101.4: players in APNAP order.
        for &player in apnap {
            let group: Vec<PendingTrigger> = waiting
                .iter()
                .filter(|t| t.controller == player && t.responds_to_trigger == part)
                .cloned()
                .collect();
            if group.is_empty() {
                continue;
            }
            // CR 603.3b: each player puts their triggers on the stack in any order they choose.
            let order = if group.len() >= 2 {
                ask_order(env, ctx, player, &group)?
            } else {
                vec![0]
            };
            let mut slots: Vec<Option<PendingTrigger>> = group.into_iter().map(Some).collect();
            for i in order {
                if let Some(trigger) = slots.get_mut(i).and_then(Option::take) {
                    match put_one(env, ctx, trigger.clone(), &mut placement) {
                        // Only this trigger is left out; the others are put on the stack.
                        Err(Interrupt::Error(ChoiceError::Definition(_))) => {
                            placement.removed.push(RemovedTrigger {
                                trigger,
                                reason: RemovedReason::DefinitionError,
                            });
                        }
                        other => other?,
                    }
                }
            }
        }
    }
    Ok(placement)
}

/// The "may" choice of an optional triggered ability, made as it resolves (REQ-EVENT-002,
/// CR 603.5); the resolution unit calls it.
///
/// Not optional: `Ok(true)` with no request. Otherwise one `CHOOSE_OPTIONAL_TRIGGER` request
/// to the controller (reason `CR 603.5`, source the trigger's source, the trigger's
/// [`PendingTrigger::description`], options `YES` and `NO`, default `NO`: declining is the safe
/// default); `Ok(true)` iff the answer is `YES`.
///
/// # Errors
/// [`Interrupt::Pending`], or any error of [`ChoiceContext::ask`].
pub fn ask_optional_trigger(
    ctx: &mut ChoiceContext<'_>,
    trigger: &PendingTrigger,
) -> Result<bool, Interrupt> {
    if !trigger.optional {
        return Ok(true);
    }
    let request = PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser: trigger.controller,
        choice_type: ChoiceType::ChooseOptionalTrigger,
        reason: ChoiceReason {
            cr: "CR 603.5".to_owned(),
            source: trigger.source,
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::No,
        options: ChoiceOptions::Enumerated(vec![ChoiceOption::Yes, ChoiceOption::No]),
        payload: ChoicePayload::ChooseOptionalTrigger {
            description: trigger.description(),
        },
    };
    Ok(matches!(ctx.ask(request)?, ChoiceResponse::Yes))
}
