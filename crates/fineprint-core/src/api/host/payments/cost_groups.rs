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

impl World {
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
        max: usize,
    ) -> Result<Vec<ObjectId>, Interrupt> {
        let max = max as u64;
        let request = PendingChoiceRequest {
            request_id: ctx.next_request_id(),
            chooser: p,
            choice_type: ChoiceType::SelectObjectsFromZone,
            reason: ChoiceReason {
                cr: "CR 601.2h".into(),
                source: Some(id),
            },
            min: 1,
            max,
            hidden: true,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SubmitObjectSelection { objects: default },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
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
        let (action, objects) = if let CostAST::Grouped { group, cost } = item {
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
                    picked.extend(Self::ask_cost_objects(ctx, p, id, open, vec![default], 1)?);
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
            let mut picked = Self::ask_cost_objects(ctx, p, id, can.listed, can.first, max)?;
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
        steps.push((action, objects));
        self.perform_steps(ctx, p, id, source, item.ungrouped(), steps)
    }
}
