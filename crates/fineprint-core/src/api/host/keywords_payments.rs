// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Activation-specific payments and ordered casts for generated abilities.
use super::*;
use crate::casting::*;
use crate::choice::*;
use crate::effects::{self, EffectHost, ObjectChoice};
use crate::interp::InterpEnv;
use crate::memory::ChoiceValue;
use crate::resolve::{EntryKind, StackEntry};
use crate::triggers::{EventField, TriggerEvent};
use fineprint_dsl::ability::{ActivatedAbilityAST, CostAST, EventKind, FilterValue, RuleKind};
use fineprint_dsl::effect::{Instruction, RememberSource};
use fineprint_dsl::expr::{Cmp, PredicateAST, ReferenceAST, ValueExpressionAST as V, Zone};

const CREW: &str = "crew.tappedPower";
const SADDLE: &str = "saddle.tappedPower";

// CR 702.122a, 702.171a. The generated guard is a payment constraint.
// It must never read a previous activation's successful payment.
pub(super) fn threshold(a: &ActivatedAbilityAST) -> Option<(&'static str, i64)> {
    let [CostAST::TapObjects { count: V::X, .. }] = a.cost.as_slice() else {
        return None;
    };
    let PredicateAST::Compare {
        cmp: Cmp::Ge,
        lhs,
        rhs,
    } = a.activate_only_if.as_ref()?
    else {
        return None;
    };
    let (V::Memory(key), V::Literal(n)) = (&**lhs, &**rhs) else {
        return None;
    };
    match key.as_str() {
        CREW => Some((CREW, *n)),
        SADDLE => Some((SADDLE, *n)),
        _ => None,
    }
}

fn method(key: &str) -> &'static str {
    if key == CREW { "CREW" } else { "SADDLE" }
}

// CR 107.1b. Negative power contributes to the signed sum.
fn total(values: &BTreeMap<ObjectId, i64>, objects: &[ObjectId]) -> Option<i64> {
    let sum = objects
        .iter()
        .try_fold(0_i128, |sum, id| Some(sum + i128::from(*values.get(id)?)))?;
    i64::try_from(sum).ok()
}

impl World {
    pub(super) fn is_ninjutsu(&self, req: &CastRequest) -> bool {
        let CastKind::Ability { ability_id } = &req.kind else {
            return false;
        };
        self.is_keyword_activation(req.object, ability_id, "NINJUTSU")
    }

    // CR 702.49a–d, 508.4d. The selector asks for one attacker, but the
    // controller chooses it from the entire unblocked set after blockers.
    pub(super) fn unblocked_returns(&self, p: PlayerId) -> Vec<ObjectId> {
        if !matches!(
            self.events.step(),
            Some(
                Step::DeclareBlockers
                    | Step::FirstStrikeDamage
                    | Step::CombatDamage
                    | Step::EndOfCombat
            )
        ) {
            return vec![];
        }
        self.permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.live_controller(id) == Some(p)
                    && self.sneak_target(id).is_some()
                    && self
                        .object(id)
                        .is_some_and(|o| o.characteristics.card_types.contains("Creature"))
            })
            .collect()
    }

    pub(super) fn activation_payment(
        &mut self,
        req: &CastRequest,
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        let CastKind::Ability { ability_id } = &req.kind else {
            return Ok(());
        };
        self.begin_activation_reveal(req.caster, req.object, ability_id, id)?;
        self.begin_craft(id, req.object, ability_id);
        if self.is_ninjutsu(req) {
            self.play.sneak.insert(id, None);
            if self
                .zones
                .object(req.object)
                .is_some_and(|o| o.zone == ZoneId::Command)
            {
                self.show_action_object(req.object)?;
            }
        }
        if let Some((key, n)) = self
            .activation(req.object, ability_id)
            .as_ref()
            .and_then(threshold)
        {
            self.memories
                .get_mut_or_default(id)
                .set_choice(key, ChoiceValue::Number(n));
        }
        Ok(())
    }

    // CR 702.122a,d, 702.171a. Use the live layer result, not printed
    // power. Tapping these other creatures does not use a tap symbol.
    fn contributors(
        &self,
        p: PlayerId,
        source: ObjectId,
        key: &str,
        selector: &ObjectSelectorAST,
    ) -> Result<BTreeMap<ObjectId, i64>, Interrupt> {
        let rules = self.live_rules()?;
        let mut values = BTreeMap::new();
        'candidate: for id in cost_candidates(self, p, source, &CostAction::Tap, selector) {
            let Some(o) = self.object(id) else { continue };
            let mut use_toughness = false;
            let mut bonus = 0_i64;
            for rule in rules.applying(RuleKind::PaymentMethod, p) {
                let params = &rule.modification.params;
                if params.get("method").and_then(|s| s.as_str()) != Some(method(key))
                    || params.contains_key("creatures")
                        && !self.combat_selects(rule, "creatures", id)
                {
                    continue;
                }
                match params.get("action").and_then(|s| s.as_str()) {
                    Some("FORBID") => continue 'candidate,
                    Some("ADD_POWER") => {
                        bonus = bonus.saturating_add(self.added_power(rule));
                    }
                    Some("SUBSTITUTE")
                        if params
                            .get("characteristic")
                            .is_some_and(|s| s == "TOUGHNESS") =>
                    {
                        use_toughness = true
                    }
                    _ => {}
                }
            }
            // CR 609.4. The virtual increase affects only power used
            // for this method, never substituted toughness or other actions.
            values.insert(
                id,
                if use_toughness {
                    o.toughness.unwrap_or_default()
                } else {
                    o.power.unwrap_or_default().saturating_add(bonus)
                },
            );
        }
        Ok(values)
    }

    pub(super) fn preview_activation_cost(&mut self, req: &CastRequest, item: &CostAST) -> bool {
        if let CastKind::Ability { ability_id } = &req.kind
            && let CostAST::TapObjects {
                selector,
                count: V::X,
            } = item
            && let Some((key, n)) = self
                .activation(req.object, ability_id)
                .as_ref()
                .and_then(threshold)
        {
            let Ok(values) = self.contributors(req.caster, req.object, key, selector) else {
                return false;
            };
            let tapped: Vec<_> = values
                .iter()
                .filter_map(|(&id, &power)| (power > 0).then_some(id))
                .collect();
            let power: i128 = tapped.iter().map(|id| i128::from(values[id])).sum();
            return power >= i128::from(n)
                && self
                    .apply(req.caster, req.object, &CostAction::Tap, &tapped)
                    .is_ok();
        }
        // CR 702.49a. One attacker, whichever: the search looks at which.
        if matches!(item, CostAST::ReturnToHand { .. })
            && let PickRule::Only(ids) =
                self.pick_rule(req.caster, req.object, req.object, item, &|| 0)
        {
            return ids.first().is_some_and(|&id| {
                self.apply(req.caster, req.object, &CostAction::ReturnToHand, &[id])
                    .is_ok()
            });
        }
        // CR 602.2b. Preview the payment as real payment does, with the ability being activated.
        let activating = match &req.kind {
            CastKind::Ability { ability_id } => self.activation_with_key(req.object, ability_id),
            CastKind::Spell { .. } => None,
        };
        let outer = std::mem::replace(&mut self.play.activating, activating);
        let paid = pay_cost_node(self, req.caster, req.object, item).is_ok();
        self.play.activating = outer;
        paid
    }

    /// What announcing `req` or paying its earlier items has decided about the picks for `item` of
    /// `payer`: the threshold of crew and saddle (CR 702.122a, 702.171a), the attacker of ninjutsu
    /// and sneak (CR 702.49a) and the announced sacrifices (CR 601.2b).
    pub(super) fn cost_rule(
        &self,
        p: PlayerId,
        payer: ObjectId,
        source: ObjectId,
        item: &CostAST,
        earlier: &dyn Fn() -> usize,
    ) -> PickRule {
        let preview = self
            .play
            .previewed
            .as_deref()
            .filter(|req| req.object == payer);
        match item {
            CostAST::TapObjects {
                selector,
                count: V::X,
            } => {
                let announced = match preview.map(|req| &req.kind) {
                    Some(CastKind::Ability { ability_id }) => self
                        .activation(source, ability_id)
                        .as_ref()
                        .and_then(threshold),
                    _ => self.paid_power(payer),
                };
                let Some((key, least)) = announced else {
                    return PickRule::Any;
                };
                match self.contributors(p, source, key, selector) {
                    Ok(values) => PickRule::Total {
                        values: values.into_iter().collect(),
                        least,
                    },
                    Err(_) => PickRule::Met(false),
                }
            }
            CostAST::Grouped { group, cost } => self.grouped_rule(p, source, *group, cost),
            CostAST::TapPower { .. } => self.power_rule(p, source, item),
            CostAST::Reveal {
                selector: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
            } => {
                if preview.is_some_and(|req| self.is_ninjutsu(req)) {
                    PickRule::Met(self.zones.object(source).is_some_and(|o| {
                        o.owner == p && (o.zone == ZoneId::Hand(p) || o.zone == ZoneId::Command)
                    }))
                } else if source != payer && self.play.sneak.contains_key(&payer) {
                    PickRule::Met(true)
                } else {
                    PickRule::Any
                }
            }
            CostAST::ReturnToHand { selector } => {
                let sneak = self.play.sneak.contains_key(&payer);
                if preview.is_some_and(|req| self.is_ninjutsu(req)) || sneak && source != payer {
                    PickRule::Only(self.unblocked_returns(p))
                } else if sneak {
                    let action = CostAction::ReturnToHand;
                    let mut ids = self.eligible(p, source, &action, Some(selector));
                    ids.retain(|&id| self.sneak_target(id).is_some());
                    PickRule::Only(ids)
                } else {
                    PickRule::Any
                }
            }
            CostAST::Sacrifice { selector, .. } => self
                .play
                .announced_sacrifices
                .get(&payer)
                .filter(|picks| !picks.is_empty())
                .and_then(|picks| {
                    let mut same = picks.iter().filter(|pick| pick.selects_with(selector));
                    same.nth(earlier())
                })
                .map_or(PickRule::Any, |pick| {
                    let object = pick.object();
                    let action = CostAction::Sacrifice;
                    let ids = self.eligible(p, source, &action, Some(selector));
                    PickRule::Only(ids.into_iter().filter(|id| *id == object).collect())
                }),
            _ => PickRule::Any,
        }
    }

    pub(super) fn paid_power(&self, id: ObjectId) -> Option<(&'static str, i64)> {
        let mem = self.memories.get(id)?;
        [CREW, SADDLE]
            .into_iter()
            .find_map(|key| match mem.choice(key) {
                Some(ChoiceValue::Number(n)) => Some((key, *n)),
                _ => None,
            })
    }

    pub(super) fn pay_contributors(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        source: ObjectId,
        item: &CostAST,
        selector: &ObjectSelectorAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let Some((key, minimum)) = self.paid_power(id) else {
            return Ok(Err(PayError::Unpayable));
        };
        let values = self.contributors(p, source, key, selector)?;
        let defaults: Vec<_> = values
            .iter()
            .filter_map(|(&id, &power)| (power > 0).then_some(id))
            .collect();
        if total(&values, &defaults).is_none_or(|v| v < minimum) {
            return Ok(Err(PayError::Unpayable));
        }
        let all: Vec<_> = values.keys().copied().collect();
        let Some(usable) = usable(self, p, item, all, defaults) else {
            return Ok(Err(PayError::Unpayable));
        };
        let max = usable.listed.len() as u64;
        let req = PendingChoiceRequest {
            request_id: ctx.next_request_id(),
            chooser: p,
            choice_type: ChoiceType::SelectObjectsFromZone,
            reason: ChoiceReason {
                cr: if key == CREW {
                    "CR 702.122a"
                } else {
                    "CR 702.171a"
                }
                .into(),
                source: Some(source),
            },
            min: 1,
            max,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SubmitObjectSelection {
                objects: usable.first,
            },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::SelectObjectsFromZone {
                candidates: usable.listed,
            },
        };
        let answer = ctx.ask(req.clone())?;
        req.validate(&answer).map_err(failure)?;
        let ChoiceResponse::SubmitObjectSelection { mut objects } = answer else {
            return Ok(Err(PayError::Unpayable));
        };
        objects.sort();
        let Some(sum) = total(&values, &objects).filter(|&v| v >= minimum) else {
            return Ok(Err(PayError::Unpayable));
        };
        let result =
            self.apply_with_replacements(p, source, &CostAction::Tap, &objects, Some(ctx))?;
        if result.is_ok() {
            self.record_crew(source, &objects)?;
            let mem = self.memories.get_mut_or_default(id);
            mem.set_choice(key, ChoiceValue::Number(sum));
            for (i, o) in objects.into_iter().enumerate() {
                mem.set_choice(
                    &format!("cost.contributor.{i}"),
                    ChoiceValue::Number(o.get() as i64),
                );
            }
        }
        Ok(result)
    }

    /// CR 702.184a. The creature that was tapped for the station ability `id`, if it is one.
    fn station_event(&self, id: ObjectId, event: TriggerEvent) -> TriggerEvent {
        use fineprint_dsl::expr::ValueExpressionAST;
        let stations = self.play.stack.iter().any(|e| {
            e.id == id
                && e.instructions.iter().any(|i| {
                    matches!(i, fineprint_dsl::effect::Instruction::PutCounters {
                        count: ValueExpressionAST::Memory(key), ..
                    } if key == "station.counterAmount")
                })
        });
        let tapped = self.memories.get(id).and_then(|m| m.choice("cost.tapped"));
        let (true, Some(ChoiceValue::Number(tapped))) = (stations, tapped) else {
            return event;
        };
        let tapped = ObjectId::new(tapped.unsigned_abs());
        event
            .with_field(
                "keyword",
                EventField::Value(FilterValue::Name("STATION".into())),
            )
            .with_field("contributors", EventField::Objects(vec![tapped]))
    }

    // CR 702.122b–e, 702.171c. Preserve the payment set on this activation,
    // even when another ability on the same source has also been activated.
    pub(super) fn contributor_event(&self, id: ObjectId, event: TriggerEvent) -> TriggerEvent {
        let Some((key, n)) = self.paid_power(id) else {
            return self.station_event(id, event);
        };
        let contributors = self
            .memories
            .get(id)
            .into_iter()
            .flat_map(|m| m.choices())
            .filter_map(|(key, value)| match value {
                ChoiceValue::Number(o) if key.starts_with("cost.contributor.") => {
                    Some(ObjectId::new(*o as u64))
                }
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        event
            .with_field(
                "keyword",
                EventField::Value(FilterValue::Name(method(key).into())),
            )
            .with_field("totalPower", EventField::Value(FilterValue::Int(n)))
            .with_field(
                "contributors",
                EventField::Objects(contributors.into_iter().collect()),
            )
    }

    pub(super) fn resolve_contributors(
        &mut self,
        e: &StackEntry,
        c: &mut ChoiceContext<'_>,
    ) -> Result<bool, Interrupt> {
        if !matches!(e.kind, EntryKind::Activated) || self.paid_power(e.id).is_none() {
            return Ok(false);
        }
        let Some(source) = e.source else {
            return Ok(true);
        };
        if self.live_controller(source).is_some() {
            self.instruction(
                c,
                &super::environment::context(e.controller, source),
                &e.instructions[0],
            )?;
        }
        let event = TriggerEvent::new(vec![EventKind::Resolved])
            .with_object(Some(source), Some(source))
            .with_player(e.controller);
        let event = self.first_crew(source, event);
        self.detect_events(&[self.contributor_event(e.id, event)])?;
        Ok(true)
    }
}

// CR 702.60a. Match the generated script's own memory key, so a generic
// reveal followed by a cast has no implied name restriction.
fn ripple_count(script: &[Instruction]) -> Option<usize> {
    let [
        Instruction::Remember {
            key,
            source: RememberSource::Objects(ObjectSelectorAST::Filter(f)),
            ..
        },
        Instruction::Reveal {
            objects: ObjectSelectorAST::Ref(ReferenceAST::Remembered { key: read }),
            ..
        },
        Instruction::CastFrom {
            without_paying: Some(true),
            ..
        },
        Instruction::Move {
            to_zone: Zone::Library,
            ..
        },
    ] = script
    else {
        return None;
    };
    if key != "ripple.revealed" || read != key {
        return None;
    }
    let V::Literal(n) = f.count.as_deref()? else {
        return None;
    };
    Some(usize::try_from(*n).unwrap_or(usize::MAX))
}

impl World {
    pub(super) fn resolve_ripple(
        &mut self,
        c: &mut ChoiceContext<'_>,
        e: &StackEntry,
        index: usize,
    ) -> Result<bool, Interrupt> {
        let EntryKind::Triggered(t) = &e.kind else {
            return Ok(false);
        };
        let (Some(source), Some(n)) = (t.source, ripple_count(&e.instructions)) else {
            return Ok(false);
        };
        if index == 0 {
            self.ripple(c, e.controller, source, n)?
        }
        Ok(true)
    }

    // CR 702.60a–b, 201.2a, 608.2g. The optional trigger has already
    // been accepted. Each nested cast completes before the next decision.
    fn ripple(
        &mut self,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        source: ObjectId,
        n: usize,
    ) -> Result<(), Interrupt> {
        let names = self
            .object(source)
            .or_else(|| self.lki(source))
            .map(|o| o.characteristics.names)
            .unwrap_or_default();
        let mut cards = self.library(p);
        cards.truncate(n);
        for &id in &cards {
            self.show_action_object(id)?;
        }
        let ctx = super::environment::context(p, source);
        let mut remaining = cards.clone();
        loop {
            // An earlier nested cast can change which remaining cards are legal.
            let rules = self.live_rules()?;
            let candidates = remaining
                .iter()
                .copied()
                .filter(|&id| {
                    self.object(id).is_some_and(|o| {
                        o.zone == Zone::Library && !o.characteristics.names.is_disjoint(&names)
                    }) && (0..=1).any(|i| {
                        self.may_cast_face(&rules, p, Zone::Library, id, i)
                            && self.face_at(id, i).is_some_and(|f| {
                                !super::play::has_type(f, "Land")
                                    && self.free_spell_supported(p, id, f)
                            })
                    })
                })
                .collect();
            let pick = effects::choose_objects(
                self,
                c,
                &ctx,
                ObjectChoice {
                    spec: None,
                    default_chooser: p,
                    candidates,
                    min: 0,
                    max: 1,
                    cr: "CR 702.60a",
                },
            )?;
            let Some(&id) = pick.first() else { break };
            remaining.retain(|&o| o != id);
            self.cast_nested(c, p, id, Some(vec![]))?;
        }
        cards.retain(|&id| {
            self.zones
                .object(id)
                .is_some_and(|o| o.zone == ZoneId::Library(p))
        });
        if cards.is_empty() {
            return Ok(());
        }
        // CR 401.4. Only the owner knows the order chosen for the bottom.
        if cards.len() > 1 {
            let n = cards.len() as u64;
            let mut sorted = cards.clone();
            sorted.sort();
            let req = PendingChoiceRequest {
                request_id: c.next_request_id(),
                chooser: p,
                choice_type: ChoiceType::OrderCards,
                reason: ChoiceReason {
                    cr: "CR 702.60a".into(),
                    source: Some(source),
                },
                min: n,
                max: n,
                hidden: true,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::SubmitOrdering {
                    top: vec![],
                    bottom: cards,
                    graveyard: vec![],
                },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: n,
                    max: n,
                    rule: ValidatorRule::Payload,
                }),
                payload: ChoicePayload::OrderCards {
                    cards: sorted,
                    destinations: vec![OrderDestination::Bottom],
                },
            };
            let answer = c.ask(req.clone())?;
            req.validate(&answer).map_err(failure)?;
            let ChoiceResponse::SubmitOrdering { bottom, .. } = answer else {
                return Err(failure("expected bottom order".into()));
            };
            cards = bottom;
        }
        for &id in &cards {
            self.emit(
                c,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object: id,
                    request: MoveRequest {
                        position: Position::Bottom,
                        ..MoveRequest::new(ZoneKind::Library)
                    },
                    cause: ZoneChangeCause::Other,
                }]),
            )?;
        }
        let library = self.library(p);
        for (i, &id) in library.iter().enumerate() {
            if cards.contains(&id) {
                self.play
                    .knowledge
                    .set_position_known(&self.zones, p, p, i, id)
                    .map_err(|e| failure(format!("ripple order: {e:?}")))?;
            }
        }
        Ok(())
    }

    // CR 702.49a–d. The same object must still be available. This is an
    // entry, never a spell cast, including when the origin is COMMAND.
    pub(super) fn resolve_ninjutsu(
        &mut self,
        c: &mut ChoiceContext<'_>,
        entry: &StackEntry,
    ) -> Result<bool, Interrupt> {
        if !matches!(entry.kind, EntryKind::Activated) || !self.play.sneak.contains_key(&entry.id) {
            return Ok(false);
        }
        let Some(source) = entry.source.filter(|&id| self.zones.object(id).is_some()) else {
            return Ok(true);
        };
        self.emit(
            c,
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object: source,
                request: MoveRequest {
                    controller: Some(entry.controller),
                    ..MoveRequest::new(ZoneKind::Battlefield)
                },
                cause: ZoneChangeCause::Other,
            }]),
        )?;
        Ok(true)
    }

    // CR 702.49c, 508.4a,d. Set combat state before entry triggers inspect
    // the new object. An invalid former defender does not get replaced.
    pub(super) fn ninja_entry(&mut self, before: &World) -> Result<(), Interrupt> {
        use crate::combat::{AttackHost, AttackState};
        use crate::permanent::AttackTarget;
        let Some(entry) = before
            .play
            .stack
            .last()
            .filter(|e| matches!(e.kind, EntryKind::Activated))
        else {
            return Ok(());
        };
        let Some(&Some(target)) = before.play.sneak.get(&entry.id) else {
            return Ok(());
        };
        let Some(old) = entry.source.and_then(|id| before.zones.object(id)) else {
            return Ok(());
        };
        let Some(id) = self
            .zones
            .object_of_card(old.card)
            .filter(|&id| id != old.id && self.permanents.get(id).is_some())
        else {
            return Ok(());
        };
        // The entry plan already reconciled tapped status with replacements.
        let defenders = AttackHost::defending_players(self);
        let valid = match target {
            AttackTarget::Player(p) => defenders.contains(&p),
            AttackTarget::Permanent(o) => self
                .luminaries()
                .into_iter()
                .chain(self.battles())
                .any(|(id, p)| id == o && defenders.contains(&p)),
        };
        if valid
            && self
                .object(id)
                .is_some_and(|o| o.characteristics.card_types.contains("Creature"))
        {
            AttackState::set_attacking(self, id, target);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::world;
    use crate::api::test_support::{P1, P2};
    use crate::permanent::{AttackState, AttackTarget};
    use fineprint_dsl::card::CardFaceDSL;
    use serde_json::{Value, json};

    fn face(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
        let card = w.zones.object(id).unwrap().card;
        &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
    }

    fn grant(w: &mut World, id: ObjectId, key: &str, params: Value) -> ChoiceResponse {
        face(w, id).abilities = vec![
            serde_json::from_value(
                json!({"kind":"KEYWORD","abilityId":"pay","keyword":key,"params":params}),
            )
            .unwrap(),
        ];
        ChoiceResponse::Activate {
            object: id,
            ability_id: "pay.k0".into(),
        }
    }

    fn creature(w: &mut World, id: ObjectId, power: i64) {
        let f = face(w, id);
        f.card_types = vec!["Creature".into()];
        f.power = Some(V::Literal(power));
        f.toughness = Some(V::Literal(4));
        f.abilities.clear();
    }

    fn begin(w: &mut World, phase: Phase) {
        w.game.set_active_player(Some(P1)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(P1).unwrap();
        w.begin_phase(phase).unwrap();
    }

    /// REQ-DSL-014, REQ-CORE-006. CR 609.4, 702.122a, 702.171a, 702.184c.
    #[test]
    fn req_dsl_014_contribution_bonuses_affect_only_the_chosen_procedure() {
        for method in ["CREW", "SADDLE"] {
            let (mut w, source) = world(0, 1);
            begin(&mut w, Phase::PrecombatMain);
            face(&mut w, source).card_types = vec!["Artifact".into()];
            let action = grant(&mut w, source, method, json!({"n":3}));
            let id = GameStartHost::hand(&w, P1)[0];
            creature(&mut w, id, -1);
            let id = w
                .move_card(id, ZoneKind::Battlefield, Some(P1), ZoneChangeCause::Other)
                .unwrap();
            assert!(!w.priority_actions(P1).contains(&action));
            let bonus = |method: &str, amount: i64| {
                json!({"type":"RULE","kind":"PAYMENT_METHOD",
                "players":{"ref":"CONTROLLER"},"action":"ADD_POWER","method":method,"amount":amount,"creatures":{"ref":"SELF"}})
            };
            let station = json!({"type":"RULE","kind":"STATION_SUBSTITUTE","action":"ADD_POWER","players":{"ref":"CONTROLLER"},"amount":8,"creatures":{"ref":"SELF"}});
            for bad in [bonus(method, 0), bonus(method, -1), bonus("UNSUPPORTED", 2)] {
                let a = serde_json::from_value::<fineprint_dsl::ability::AbilityAST>(
                    json!({"kind":"STATIC","abilityId":"bad","effects":[bad]}),
                )
                .unwrap();
                let fineprint_dsl::ability::AbilityAST::Static(a) = a else {
                    unreachable!()
                };
                assert!(crate::layers::statics::check_static(&a).is_err());
            }
            face(&mut w,id).abilities.push(serde_json::from_value(json!({
                "kind":"STATIC","abilityId":"boost","effects":[station,bonus("CREW",2),bonus("CREW",2),bonus("SADDLE",3)]
            })).unwrap());
            w.rebuild_statics().unwrap();
            assert_eq!(w.station_count(P1, id).unwrap(), 7);
            assert_eq!(w.object(id).unwrap().power, Some(-1));
            assert_eq!(w.priority_actions(P1).contains(&action), method == "CREW");
            if method == "CREW" {
                w.take_action(P1, &action, &mut ChoiceContext::auto_default())
                    .unwrap();
                assert!(w.object(id).unwrap().tapped);
                assert_eq!(w.object(id).unwrap().power, Some(-1));
            }
        }
    }

    // REQ-DSL-014, REQ-CORE-006. CR 702.122a, 702.171a.
    #[test]
    fn req_dsl_014_crew_prohibition_does_not_restrict_saddle() {
        for key in ["CREW", "SADDLE"] {
            let (mut w, source) = world(0, 1);
            begin(&mut w, Phase::PrecombatMain);
            face(&mut w, source).card_types = vec!["Artifact".into()];
            let action = grant(&mut w, source, key, json!({"n":2}));
            let id = GameStartHost::hand(&w, P1)[0];
            creature(&mut w, id, 3);
            let id = w
                .move_card(id, ZoneKind::Battlefield, Some(P1), ZoneChangeCause::Other)
                .unwrap();
            assert!(w.priority_actions(P1).contains(&action));
            face(&mut w,id).abilities.push(serde_json::from_value(json!({
                "kind":"STATIC","abilityId":"crew.forbid","effects":[{"type":"RULE","kind":"PAYMENT_METHOD",
                "players":{"players":"ALL_PLAYERS"},"method":"CREW","action":"FORBID","creatures":{"ref":"SELF"}}]
            })).unwrap());
            w.rebuild_statics().unwrap();
            assert_eq!(w.priority_actions(P1).contains(&action), key == "SADDLE");
        }
    }

    // REQ-DSL-014, REQ-EVENT-002. CR 702.122a–e, 702.171a–c, 107.1b.
    #[test]
    fn req_dsl_014_crew_saddle_threshold_selection_and_expiry() {
        for key in ["CREW", "SADDLE"] {
            let (mut w, source) = world(0, 3);
            begin(&mut w, Phase::PrecombatMain);
            face(&mut w, source).card_types = vec!["Artifact".into()];
            let action = grant(&mut w, source, key, json!({"n":3}));
            let mut ids = vec![];
            for (id, n) in GameStartHost::hand(&w, P1).into_iter().zip([2, 1, -1]) {
                creature(&mut w, id, n);
                ids.push(
                    w.move_card(id, ZoneKind::Battlefield, Some(P1), ZoneChangeCause::Other)
                        .unwrap(),
                );
            }
            w.permanents.set_tapped(ids[1], true).unwrap();
            assert!(!w.priority_actions(P1).contains(&action));
            w.permanents.set_tapped(ids[1], false).unwrap();
            assert!(w.priority_actions(P1).contains(&action), "{key}");
            assert!(!w.priority_actions(P2).contains(&action));
            let mut session =
                ChoiceSession::start(w.clone(), |w, c| w.take_action(P1, &action, c)).unwrap();
            let r = session.pending().unwrap();
            assert_eq!(
                r.default_on_timeout,
                ChoiceResponse::SubmitObjectSelection {
                    objects: ids[..2].to_vec()
                }
            );
            let request = r.request_id;
            let mut insufficient =
                ChoiceSession::start(w, |w, c| w.take_action(P1, &action, c)).unwrap();
            insufficient
                .submit(
                    request,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: ids.clone(),
                    },
                )
                .unwrap();
            let Status::Done { state, .. } = insufficient.status() else {
                panic!("rollback")
            };
            assert!(state.play.stack.is_empty());
            assert!(!state.object(ids[0]).unwrap().tapped);
            session.submit_default(request).unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("payment")
            };
            let mut w = state.clone();
            assert!(w.object(ids[0]).unwrap().tapped && w.object(ids[1]).unwrap().tapped);
            assert!(!w.object(ids[2]).unwrap().tapped);
            let event = w.contributor_event(
                w.play.stack.last().unwrap().id,
                TriggerEvent::new(vec![EventKind::Activated]),
            );
            assert_eq!(
                event.fields.get("contributors"),
                Some(&EventField::Objects(ids[..2].to_vec()))
            );
            w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
            let active = |w: &World| {
                if key == "SADDLE" {
                    w.permanents
                        .get(source)
                        .unwrap()
                        .designation("saddled")
                        .is_some()
                } else {
                    w.object(source)
                        .unwrap()
                        .characteristics
                        .card_types
                        .contains("Creature")
                }
            };
            assert!(active(&w));
            w.end_of_turn_cleanup().unwrap();
            assert!(!active(&w));
        }
    }

    // REQ-DSL-014. CR 702.49a–d, 508.4a, 508.4d.
    #[test]
    fn req_dsl_014_ninjutsu_pays_only_with_an_unblocked_attacker() {
        for command in [false, true] {
            let (mut w, attacker) = world(0, 1);
            begin(&mut w, Phase::Combat);
            let mut source = GameStartHost::hand(&w, P1)[0];
            if command {
                source = w
                    .move_card(source, ZoneKind::Command, None, ZoneChangeCause::Other)
                    .unwrap();
            }
            let card = w.zones.object(source).unwrap().card;
            creature(&mut w, attacker, 1);
            creature(&mut w, source, 3);
            let action = grant(
                &mut w,
                source,
                "NINJUTSU",
                json!({"leader":command,"cost":{"cost":"PAY_MANA","mana":"{0}"}}),
            );
            let target = AttackTarget::Player(P2);
            w.permanents
                .set_attack(attacker, AttackState::Attacking(Some(target)))
                .unwrap();
            assert!(!w.priority_actions(P1).contains(&action));
            w.begin_step(Step::DeclareBlockers).unwrap();
            w.permanents.set_blocked(attacker, true).unwrap();
            assert!(!w.priority_actions(P1).contains(&action));
            w.permanents.set_blocked(attacker, false).unwrap();
            assert!(w.priority_actions(P1).contains(&action), "{command}");
            let mut ctx = ChoiceContext::auto_default();
            w.take_action(P1, &action, &mut ctx).unwrap();
            assert!(w.permanents.get(attacker).is_none());
            assert!(w.zones.object(source).is_some());
            w.resolve_top(&mut ctx).unwrap();
            let entrant = w.zones.object_of_card(card).unwrap();
            assert!(w.object(entrant).unwrap().tapped);
            assert_eq!(w.sneak_target(entrant), Some(target));
        }
    }

    /// `n` untapped lands of P1, each with two abilities that tap it for one mana, and then `more`.
    fn lands(w: &mut World, n: usize, more: &[Value]) -> Vec<ObjectId> {
        let tap = |id: &str, mana: &str| {
            json!({"kind":"ACTIVATED","abilityId":id,"isManaAbility":true,
                "cost":[{"cost":"TAP_SOURCE"}],
                "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
                    "params":{"mana":mana,"player":{"ref":"CONTROLLER"}}}]})
        };
        let mut all = vec![tap("test.u", "{U}"), tap("test.b", "{B}")];
        all.extend_from_slice(more);
        let hand = GameStartHost::hand(w, P1);
        let mut out = vec![];
        for &id in hand.iter().rev().take(n) {
            let f = face(w, id);
            f.card_types = vec!["Land".into()];
            f.subtypes.clear();
            f.abilities = serde_json::from_value(json!(all)).unwrap();
            let cause = ZoneChangeCause::Other;
            out.push(
                w.move_card(id, ZoneKind::Battlefield, Some(P1), cause)
                    .unwrap(),
            );
        }
        out
    }

    /// REQ-DSL-014, REQ-API-002. CR 702.49a. With more ways to make the mana than an offer looks at,
    /// too, the ability is offered only while there is an unblocked attacker.
    #[test]
    fn req_dsl_014_ninjutsu_with_many_lands_needs_an_attacker() {
        let (mut w, attacker) = world(0, 9);
        begin(&mut w, Phase::Combat);
        lands(&mut w, 8, &[]);
        let source = GameStartHost::hand(&w, P1)[0];
        creature(&mut w, attacker, 1);
        creature(&mut w, source, 3);
        let params = json!({"cost":{"cost":"PAY_MANA","mana":"{1}{U}{B}"}});
        let action = grant(&mut w, source, "NINJUTSU", params);
        assert!(!w.priority_actions(P1).contains(&action));
        let target = AttackTarget::Player(P2);
        w.permanents
            .set_attack(attacker, AttackState::Attacking(Some(target)))
            .unwrap();
        assert!(!w.priority_actions(P1).contains(&action));
        w.begin_step(Step::DeclareBlockers).unwrap();
        w.permanents.set_blocked(attacker, true).unwrap();
        assert!(!w.priority_actions(P1).contains(&action));
        w.permanents.set_blocked(attacker, false).unwrap();
        assert!(w.priority_actions(P1).contains(&action));
    }

    /// REQ-CAST-001, REQ-API-002. CR 107.5. A land that taps itself for its ability makes none of the
    /// mana for it, so four of these need the fifth.
    #[test]
    fn req_cast_001_a_source_that_taps_itself_makes_no_mana_for_it() {
        let ability = json!({"kind":"ACTIVATED","abilityId":"test.life",
            "cost":[{"cost":"PAY_MANA","mana":"{4}"},{"cost":"TAP_SOURCE"}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]});
        for (n, enough) in [(4, false), (5, true), (8, true)] {
            let (mut w, _) = world(0, 8);
            begin(&mut w, Phase::PrecombatMain);
            let ids = lands(&mut w, n, std::slice::from_ref(&ability));
            let action = ChoiceResponse::Activate {
                object: ids[0],
                ability_id: "test.life".into(),
            };
            assert_eq!(w.priority_actions(P1).contains(&action), enough, "{n}");
        }
    }

    // REQ-DSL-014. CR 702.60a–b, 201.2a, 401.4. Only a card sharing
    // the name may be cast. The other cards have a private ordering.
    #[test]
    fn req_dsl_014_ripple_matches_name_and_orders_remainder() {
        let (mut w, source) = world(4, 0);
        begin(&mut w, Phase::PrecombatMain);
        let cards = w.library(P1);
        for id in &cards {
            let f = face(&mut w, *id);
            f.card_types = vec!["Instant".into()];
            f.abilities.clear();
        }
        face(&mut w, cards[0]).name = "test.different".into();
        face(&mut w, cards[2]).name = "test.third".into();
        let mut session = ChoiceSession::start(w, move |w, c| w.ripple(c, P1, source, 3)).unwrap();
        let req = session.pending().unwrap();
        assert_eq!(
            req.payload,
            ChoicePayload::SelectObjectsFromZone {
                candidates: vec![cards[1]]
            }
        );
        session
            .submit(
                req.request_id,
                ChoiceResponse::SubmitObjectSelection {
                    objects: vec![cards[1]],
                },
            )
            .unwrap();
        let order = session.pending().unwrap();
        assert_eq!(order.choice_type, ChoiceType::OrderCards);
        assert!(order.hidden);
        session
            .submit(
                order.request_id,
                ChoiceResponse::SubmitOrdering {
                    top: vec![],
                    bottom: vec![cards[2], cards[0]],
                    graveyard: vec![],
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("order")
        };
        assert_eq!(state.library(P1), vec![cards[3], cards[2], cards[0]]);
        assert_eq!(state.play.stack.len(), 1);
    }

    /// REQ-DSL-014, REQ-CAST-001. CR 702.60a. A matching card prohibited
    /// in the library is ordered with the remainder, never offered to cast.
    #[test]
    fn req_dsl_014_ripple_excludes_prohibited_casts() {
        let (mut w, source) = world(2, 0);
        begin(&mut w, Phase::PrecombatMain);
        let cards = w.library(P1);
        for &id in &cards {
            let f = face(&mut w, id);
            f.card_types = vec!["Instant".into()];
            f.abilities.clear();
        }
        face(&mut w,source).abilities=vec![serde_json::from_value(serde_json::json!({
            "kind":"STATIC","abilityId":"stop","effects":[
                {"type":"RULE","kind":"PROHIBITION","players":{"ref":"CONTROLLER"},"action":"CAST","zone":"LIBRARY"}
            ]
        })).unwrap()];
        let mut session = ChoiceSession::start(w, move |w, c| w.ripple(c, P1, source, 2)).unwrap();
        let order = session.pending().unwrap();
        assert_eq!(order.choice_type, ChoiceType::OrderCards);
        session
            .submit(
                order.request_id,
                ChoiceResponse::SubmitOrdering {
                    top: vec![],
                    bottom: vec![cards[1], cards[0]],
                    graveyard: vec![],
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("order")
        };
        assert_eq!(state.library(P1), vec![cards[1], cards[0]]);
        assert!(state.play.stack.is_empty());
    }
}
