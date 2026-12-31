// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Costs with a condition on all objects that pay them together: the same name, different names,
//! one graveyard, or a total power (CR 601.2h, 118.3).

use super::*;
use crate::casting::{PickRule, group_action};
use crate::choice::*;
use fineprint_dsl::ability::CostGroup;
use std::collections::BTreeSet;

/// The objects that can pay, each with the qualities that the group compares.
type Members = Vec<(ObjectId, BTreeSet<String>)>;

/// What can be added to `picked`, so that `n` objects of `all` still pay together.
fn additions(group: CostGroup, all: &Members, picked: &[ObjectId], n: usize) -> Vec<ObjectId> {
    let keys = |id: ObjectId| all.iter().find(|(o, _)| *o == id).map(|(_, keys)| keys);
    let chosen: Vec<_> = picked.iter().filter_map(|&id| keys(id)).collect();
    let open = all.iter().filter(|(id, _)| !picked.contains(id));
    if group == CostGroup::DifferentNames {
        let free: Vec<_> = open
            .filter(|(_, keys)| chosen.iter().all(|used| used.is_disjoint(keys)))
            .collect();
        let mut names = BTreeSet::new();
        // One object for each name first: those are the default.
        let (mut first, mut rest) = (vec![], vec![]);
        for (id, keys) in free {
            if names.is_disjoint(keys) {
                names.extend(keys.iter().cloned());
                first.push(*id);
            } else {
                rest.push(*id);
            }
        }
        if picked.len() + first.len() < n {
            return vec![];
        }
        first.append(&mut rest);
        return first;
    }
    let mut sizes = BTreeMap::<&String, usize>::new();
    for key in all.iter().flat_map(|(_, keys)| keys) {
        if chosen.iter().all(|used| used.contains(key)) {
            *sizes.entry(key).or_default() += 1;
        }
    }
    sizes.retain(|_, size| *size >= n);
    let mut out = vec![];
    for key in sizes.keys() {
        for (id, keys) in all {
            if keys.contains(*key) && !picked.contains(id) && !out.contains(id) {
                out.push(*id);
            }
        }
    }
    out
}

/// The most different totals that are looked at for a set with an exact total.
const MAX_TOTALS: usize = 4096;

impl World {
    /// The objects that can pay such a total with others, and a set of them that does. `None`: there
    /// is no such set.
    fn cost_total(
        &self,
        p: PlayerId,
        source: ObjectId,
        group: CostGroup,
        cost: &CostAST,
    ) -> Option<(CostAction, Vec<ObjectId>, Vec<ObjectId>)> {
        let CostAST::ExileFromZone {
            zone,
            selector,
            min_total_mv: Some(least),
            ..
        } = cost
        else {
            return None;
        };
        let action = CostAction::Exile { zone: *zone };
        let least = self.amount(p, source, least)?;
        let all = cost_candidates(self, p, source, &action, selector);
        let first = if group == CostGroup::ExactTotal {
            // CR 601.2h. For each total up to the one needed, the first set that has it.
            let mut sets = BTreeMap::<i64, Vec<ObjectId>>::new();
            for &id in &all {
                let value = self.object(id)?.mana_value;
                let mut found = vec![(value, vec![id])];
                for (total, set) in &sets {
                    let mut set = set.clone();
                    set.push(id);
                    found.push((total.saturating_add(value), set));
                }
                for (total, set) in found {
                    if total <= least && (sets.len() < MAX_TOTALS || sets.contains_key(&total)) {
                        sets.entry(total).or_insert(set);
                    }
                }
            }
            sets.remove(&least)?
        } else {
            // Each object that adds something, until it is enough.
            let mut set = vec![];
            for &id in &all {
                let before = self.group_total(group, &set);
                if before >= least {
                    break;
                }
                set.push(id);
                if self.group_total(group, &set) == before {
                    set.pop();
                }
            }
            (self.group_total(group, &set) >= least).then_some(set)?
        };
        Some((action, all, first))
    }

    /// CR 107.4, 202.3, 205.2a. What the objects have together, as the group counts it.
    fn group_total(&self, group: CostGroup, objects: &[ObjectId]) -> i64 {
        let views = objects.iter().filter_map(|&id| self.object(id));
        if group == CostGroup::CardTypes {
            let types: BTreeSet<String> = views
                .flat_map(|view| {
                    view.characteristics
                        .card_types
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .collect();
            return i64::try_from(types.len()).unwrap_or(i64::MAX);
        }
        views
            .map(|view| match group.symbols_of() {
                Some(color) => fineprint_dsl::mana::Color::ALL
                    .into_iter()
                    .zip(symbols_of(&view))
                    .find(|(one, _)| *one == color)
                    .map_or(0, |(_, (_, n))| n),
                None => view.mana_value,
            })
            .fold(0, i64::saturating_add)
    }

    /// The objects that can pay `cost` as part of such a group, and how many of them do.
    fn cost_group(
        &self,
        p: PlayerId,
        source: ObjectId,
        group: CostGroup,
        cost: &CostAST,
    ) -> Option<(CostAction, Members, usize)> {
        let (action, selector, n) = group_action(cost)?;
        let members = cost_candidates(self, p, source, &action, selector)
            .into_iter()
            .filter_map(|id| {
                let keys: BTreeSet<String> = if group == CostGroup::SameGraveyard {
                    [self.zones.object(id)?.owner.get().to_string()].into()
                } else if group == CostGroup::SharesCardType {
                    self.object(id)?.characteristics.card_types
                } else if group == CostGroup::SharedColor {
                    let colors = self.object(id)?.characteristics.colors;
                    let has = |(i, _): &(usize, Color)| colors.bits() & (1 << i) != 0;
                    let named = Color::ALL.into_iter().enumerate().filter(has);
                    named.map(|(_, c)| c.letter().to_string()).collect()
                } else if group == CostGroup::SharedCreatureType {
                    let object = self.object(id)?;
                    let types = object.characteristics.subtypes.iter();
                    types
                        .filter(|t| self.vocabulary.is_subtype_of("Creature", t))
                        .cloned()
                        .collect()
                } else {
                    let object = self.object(id)?;
                    object.characteristics.names.iter().cloned().collect()
                };
                // CR 201.2a. An object without a name shares none and differs from none.
                (!keys.is_empty()).then_some((id, keys))
            })
            .collect();
        Some((action, members, n))
    }

    /// The rule for a grouped cost: only objects that can pay with others of the group.
    pub(in crate::api::host) fn grouped_rule(
        &self,
        p: PlayerId,
        source: ObjectId,
        group: CostGroup,
        cost: &CostAST,
    ) -> PickRule {
        if group == CostGroup::UpTo {
            return PickRule::Met(true);
        }
        if group.is_total() {
            // What pays by default counts 1, so that a payment without questions finds it.
            return self.cost_total(p, source, group, cost).map_or(
                PickRule::Met(false),
                |(_, all, first)| PickRule::Total {
                    least: i64::try_from(first.len()).unwrap_or(i64::MAX),
                    values: all
                        .into_iter()
                        .map(|id| (id, i64::from(first.contains(&id))))
                        .collect(),
                },
            );
        }
        match self.cost_group(p, source, group, cost) {
            Some((_, members, n)) => {
                let fit = additions(group, &members, &[], n);
                if fit.is_empty() {
                    PickRule::Met(false)
                } else {
                    PickRule::Only(fit)
                }
            }
            None => PickRule::Met(false),
        }
    }

    /// The rule for a cost of tapping creatures with a total power.
    pub(in crate::api::host) fn power_rule(
        &self,
        p: PlayerId,
        source: ObjectId,
        item: &CostAST,
    ) -> PickRule {
        let CostAST::TapPower { selector, least } = item else {
            return PickRule::Any;
        };
        let Some(least) = self.amount(p, source, least) else {
            return PickRule::Met(false);
        };
        let values = cost_candidates(self, p, source, &CostAction::Tap, selector)
            .into_iter()
            .filter_map(|id| Some((id, self.object(id)?.power.unwrap_or_default())))
            .collect();
        PickRule::Total { values, least }
    }

    /// One question of the payment of such a cost.
    fn ask_cost_objects(
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        candidates: Vec<ObjectId>,
        default: Vec<ObjectId>,
        (min, max): (usize, usize),
    ) -> Result<Vec<ObjectId>, Interrupt> {
        let (min, max) = (min as u64, max as u64);
        let request = PendingChoiceRequest {
            request_id: ctx.next_request_id(),
            chooser: p,
            choice_type: ChoiceType::SelectObjectsFromZone,
            reason: ChoiceReason {
                cr: "CR 601.2h".into(),
                source: Some(id),
            },
            min,
            max,
            hidden: true,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SubmitObjectSelection { objects: default },
            options: ChoiceOptions::Validator(ValidatorContract {
                min,
                max,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::SelectObjectsFromZone { candidates },
        };
        let answer = ctx.ask(request.clone())?;
        request.validate(&answer).map_err(failure)?;
        match answer {
            ChoiceResponse::SubmitObjectSelection { objects } => Ok(objects),
            _ => Err(failure("expected cost objects".into())),
        }
    }

    /// Pays a cost with a condition on the group. The objects of a group are asked for one after
    /// the other and used at the same time.
    pub(super) fn pay_group(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let source = self.cost_source(id);
        let (action, objects) = if let CostAST::Grouped { group, cost } = item
            && group.is_total()
        {
            let Some((action, all, first)) = self.cost_total(p, source, *group, cost) else {
                return Ok(Err(PayError::Unpayable));
            };
            let own = first.clone();
            let Some(mut can) = usable(self, p, item, all, first) else {
                return Ok(Err(PayError::Unpayable));
            };
            // The search looks for one object only.
            if own.iter().all(|one| can.listed.contains(one)) {
                can.first = own;
            }
            let max = can.listed.len();
            let mut picked = Self::ask_cost_objects(ctx, p, id, can.listed, can.first, (1, max))?;
            picked.sort();
            let CostAST::ExileFromZone {
                min_total_mv: Some(least),
                ..
            } = cost.as_ref()
            else {
                return Ok(Err(PayError::Unpayable));
            };
            let least = self.amount(p, source, least);
            let total = self.group_total(*group, &picked);
            let paid = least.is_some_and(|least| match group {
                CostGroup::ExactTotal => total == least,
                _ => total >= least,
            });
            if !paid {
                return Ok(Err(PayError::Unpayable));
            }
            (action, picked)
        } else if let CostAST::Grouped {
            group: CostGroup::UpTo,
            cost,
        } = item
        {
            let Some((action, selector, n)) = group_action(cost) else {
                return Ok(Err(PayError::Unpayable));
            };
            // One that the rest of the cost needs too can be picked: the payment then fails as a whole.
            let listed = cost_candidates(self, p, source, &action, selector);
            let max = n.min(listed.len());
            let mut picked = vec![];
            if max > 0 {
                picked = Self::ask_cost_objects(ctx, p, id, listed, vec![], (0, max))?;
            }
            picked.sort();
            if matches!(action, CostAction::Reveal) {
                let n = i64::try_from(picked.len()).unwrap_or(i64::MAX);
                self.note_paid_number(id, REVEALED_COUNT, n);
            }
            if matches!(action, CostAction::Tap) {
                let n = i64::try_from(picked.len()).unwrap_or(i64::MAX);
                self.note_paid_number(id, TAPPED_COUNT, n);
            }
            if picked.is_empty() {
                if matches!(action, CostAction::Sacrifice) {
                    for key in SACRIFICE_TOTALS {
                        self.note_paid_number(id, key, 0);
                    }
                }
                return Ok(Ok(ManaActivation::default()));
            }
            (action, picked)
        } else if let CostAST::Grouped { group, cost } = item {
            let Some((action, mut members, n)) = self.cost_group(p, source, *group, cost) else {
                return Ok(Err(PayError::Unpayable));
            };
            let fit = additions(*group, &members, &[], n);
            let Some(first) = fit.get(..n).map(<[_]>::to_vec) else {
                return Ok(Err(PayError::Unpayable));
            };
            // CR 601.2h. Only what leaves the rest of the cost payable.
            let Some(can) = usable(self, p, item, fit, first) else {
                return Ok(Err(PayError::Unpayable));
            };
            members.retain(|(id, _)| can.listed.contains(id));
            let mut picked: Vec<ObjectId> = vec![];
            while picked.len() < n {
                let open = additions(*group, &members, &picked, n);
                let Some(&default) = open.first() else {
                    return Ok(Err(PayError::Unpayable));
                };
                if open.len() == n - picked.len() {
                    picked.extend(open);
                } else {
                    picked.extend(Self::ask_cost_objects(
                        ctx,
                        p,
                        id,
                        open,
                        vec![default],
                        (1, 1),
                    )?);
                }
            }
            (action, picked)
        } else {
            let PickRule::Total { values, least } = self.power_rule(p, source, item) else {
                return Ok(Err(PayError::Unpayable));
            };
            let values: BTreeMap<_, _> = values.into_iter().collect();
            let total = |ids: &[ObjectId]| {
                ids.iter()
                    .filter_map(|id| values.get(id))
                    .fold(0i64, |sum, n| sum.saturating_add(*n))
            };
            let all: Vec<_> = values.keys().copied().collect();
            let useful: Vec<_> = all.iter().copied().filter(|id| values[id] > 0).collect();
            if total(&useful) < least {
                return Ok(Err(PayError::Unpayable));
            }
            let Some(can) = usable(self, p, item, all, useful) else {
                return Ok(Err(PayError::Unpayable));
            };
            let max = can.listed.len();
            let mut picked = Self::ask_cost_objects(ctx, p, id, can.listed, can.first, (1, max))?;
            picked.sort();
            if total(&picked) < least {
                return Ok(Err(PayError::Unpayable));
            }
            (CostAction::Tap, picked)
        };
        let mut steps = match &mut self.play.own_symbols {
            Some(own) => own.pay_early(&action, &objects),
            None => vec![],
        };
        let beheld = match (&action, item) {
            (CostAction::Behold { .. }, CostAST::Grouped { group, .. })
                if *group == CostGroup::SharedCreatureType =>
            {
                self.shared_creature_types(&objects)
            }
            _ => vec![],
        };
        steps.push((action, objects));
        let paid = self.perform_steps(ctx, p, id, source, item.ungrouped(), steps)?;
        // CR 601.2b, 607.2d. The type that was meant is kept with the spell.
        if paid.is_ok() && !beheld.is_empty() && self.uses_text(&["\"chosenType\""]) {
            let name = match beheld.as_slice() {
                [only] => only.clone(),
                _ => super::super::replacement::text(ctx, p, id, "CREATURE_TYPE", beheld)?,
            };
            self.memories
                .get_mut_or_default(id)
                .set_choice("chosenType", crate::memory::ChoiceValue::CreatureType(name));
        }
        Ok(paid)
    }

    /// The creature types that all of `objects` have.
    fn shared_creature_types(&self, objects: &[ObjectId]) -> Vec<String> {
        let mut views = objects.iter().filter_map(|id| self.object(*id));
        let Some(first) = views.next() else {
            return vec![];
        };
        let mut shared = first.characteristics.subtypes;
        shared.retain(|t| self.vocabulary.is_subtype_of("Creature", t));
        for view in views {
            shared.retain(|t| view.characteristics.subtypes.contains(t));
        }
        shared.into_iter().collect()
    }
}
