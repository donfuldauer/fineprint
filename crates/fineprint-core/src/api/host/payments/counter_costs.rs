// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Counter payments with a choice of counter kinds or contributing permanents.
//! CR 118.3, 122.1, 601.2h. Choose the whole distribution before paying.

use super::super::symbols;
use super::*;
use crate::effects::{EffectHost, ObjectChoice, choose_objects};

type Counts = BTreeMap<String, u64>;
type Available = BTreeMap<ObjectId, Counts>;

fn total(counts: &Counts) -> u64 {
    counts.values().copied().fold(0, u64::saturating_add)
}

fn capacity(pool: &Available, among: bool) -> u64 {
    let totals = pool.values().map(total);
    if among {
        totals.fold(0, u64::saturating_add)
    } else {
        totals.max().unwrap_or(0)
    }
}

impl World {
    fn counter_pool(
        &self,
        p: PlayerId,
        source: ObjectId,
        from: &ObjectSelectorAST,
        kind: Option<&str>,
    ) -> Available {
        let Some(selected) = self
            .cost_context(p, source, from)
            .and_then(|ctx| select_objects(self, &ctx, from).ok())
        else {
            return Available::new();
        };
        let mut pool = Available::new();
        for id in selected.items {
            let Some(object) = self.object(id).filter(|o| o.zone == Zone::Battlefield) else {
                continue;
            };
            for (name, n) in object.counters {
                if n > 0 && kind.is_none_or(|k| k == name) && !self.counters_locked(id, &name) {
                    pool.entry(id).or_default().insert(name, n as u64);
                }
            }
        }
        pool
    }

    pub(in crate::api::host) fn counter_capacity(
        &self,
        p: PlayerId,
        source: ObjectId,
        cost: &CostAST,
    ) -> u64 {
        let CostAST::RemoveSelectedCounters {
            from, kind, among, ..
        } = cost
        else {
            return 0;
        };
        capacity(&self.counter_pool(p, source, from, kind.as_deref()), *among)
    }

    pub(super) fn pay_selected_counters(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
        source: ObjectId,
        cost: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let CostAST::RemoveSelectedCounters {
            from,
            kind,
            amount,
            among,
        } = cost
        else {
            return Ok(Err(PayError::Unpayable));
        };
        let Some(mut remaining) = self
            .amount(p, source, amount)
            .and_then(|n| u64::try_from(n).ok())
        else {
            return Ok(Err(PayError::Unpayable));
        };
        if remaining == 0 {
            return Ok(Ok(ManaActivation::default()));
        }
        let mut pool = self.counter_pool(p, source, from, kind.as_deref());
        if capacity(&pool, *among) < remaining {
            return Ok(Err(PayError::Unpayable));
        }
        if !among {
            pool.retain(|_, counts| total(counts) >= remaining);
        }
        let mut selected = Available::new();
        // Each iteration settles a complete (permanent, kind) allocation.
        // Never loop once per counter or offer an unfinishable partial payment.
        while remaining > 0 {
            if (*among || pool.len() == 1) && capacity(&pool, true) == remaining {
                for (id, counts) in pool {
                    selected.entry(id).or_default().extend(counts);
                }
                break;
            }
            let ids = choose_objects(
                self,
                choices,
                &context(p, source),
                ObjectChoice {
                    spec: None,
                    default_chooser: p,
                    candidates: pool.keys().copied().collect(),
                    min: 1,
                    max: 1,
                    cr: "CR 601.2h",
                },
            )?;
            let [object] = ids.as_slice() else {
                return Ok(Err(PayError::Unpayable));
            };
            if !among {
                pool.retain(|id, _| id == object);
            }
            let Some(counts) = pool.get_mut(object) else {
                return Ok(Err(PayError::Unpayable));
            };
            let index = if counts.len() == 1 {
                0
            } else {
                let labels = counts
                    .iter()
                    .map(|(kind, count)| format!("Remove {kind} ({count} available)"))
                    .collect();
                let choice = symbols::ask_symbols(choices, p, *object, vec![labels], "CR 601.2h")?;
                let [index] = choice.as_slice() else {
                    return Ok(Err(PayError::Unpayable));
                };
                *index as usize
            };
            let Some(name) = counts.keys().nth(index).cloned() else {
                return Ok(Err(PayError::Unpayable));
            };
            let available = counts.remove(&name).unwrap_or(0);
            if counts.is_empty() {
                pool.remove(object);
            }
            let min = remaining.saturating_sub(capacity(&pool, true)).max(1);
            let max = remaining.min(available);
            let n = if min == max {
                min
            } else {
                let (_, value) =
                    symbols::ask_mana(choices, p, *object, vec![], Some((min, max)), "CR 601.2h")?;
                let Some(n) = value.filter(|v| (min..=max).contains(v)) else {
                    return Ok(Err(PayError::Unpayable));
                };
                n
            };
            selected.entry(*object).or_default().insert(name, n);
            remaining -= n;
        }
        let mut events = vec![];
        for (object, counts) in selected {
            for (kind, n) in counts {
                events.push(GameEvent::RemoveCounters {
                    target: CounterTarget::Object(object),
                    kind,
                    amount: n as i64,
                });
            }
        }
        self.emit(choices, EventBatch::from_events(events))?;
        Ok(Ok(ManaActivation::default()))
    }
}
