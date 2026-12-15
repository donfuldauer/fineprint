// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Payment and activation interfaces over the same world as priority and resolution.
use super::environment::context;
use super::play::{has_type, keyword};
use super::*;
use crate::actions::ActionHost;
use crate::casting::*;
use crate::events::CounterTarget;
use crate::interp::{InterpEnv, eval_predicate_object, eval_value, select_objects};
use crate::layers::CostStages;
use crate::mana::{ManaOutput, ManaPool, ManaSource, ManaUnit, SpendPurpose};
use crate::memory::SpellHistory;
use crate::triggers::TriggerEvent;
use fineprint_dsl::ability::{ActivatedAbilityAST, ActivationLimit, CostAST, EventKind};
use fineprint_dsl::expr::{ValueExpressionAST, Zone};

impl World {
    fn reduction_steps(stages: &CostStages) -> Vec<ReductionStep> {
        stages
            .reductions
            .iter()
            .map(|r| ReductionStep {
                id: r.id,
                hybrid_halves: vec![],
            })
            .collect()
    }
    /// Preview the same adjusted cost used at payment. In particular, a second
    /// mana cost cannot reuse the first payment's mana, and reductions apply
    /// before deciding whether a spell should appear in the priority menu.
    pub(super) fn affordable(&self, req: &CastRequest, pool: &ManaPool) -> bool {
        let proposal = Proposal {
            costs: CostChoice {
                x: Some(0),
                ..CostChoice::default()
            },
            ..Proposal::default()
        };
        let basis = self.cost_basis(req, req.object, &proposal);
        let extra = self.additional_cost_bases(req, req.object, &proposal);
        let stages = self.play.rules.cost_stages(req.caster);
        let Ok(total) =
            determine_total_cost(&basis, &extra, &stages, &Self::reduction_steps(&stages))
        else {
            return false;
        };
        let ManaPart::Payable(cost) = total.mana() else {
            return false;
        };
        let purpose = match req.kind {
            CastKind::Spell { .. } => "spell",
            CastKind::Ability { .. } => "ability",
        };
        crate::mana::plan_payment(pool, cost, &SpendPurpose::new([purpose])).is_some()
    }
    pub(super) fn facts(
        &self,
        p: PlayerId,
        id: ObjectId,
        a: &ActivatedAbilityAST,
    ) -> ActivationFacts {
        let key = (id, a.base.ability_id.clone());
        let perm = self.permanents.get(id);
        let face = self.face(id);
        let limits = a.limits.as_ref().map(|v| ActivationLimit {
            per_turn: v.iter().filter_map(|l| l.per_turn).min(),
            per_game: v.iter().filter_map(|l| l.per_game).min(),
        });
        let ctx = context(p, id);
        let only_if_met = a
            .activate_only_if
            .iter()
            .chain(a.base.condition.iter())
            .all(|pred| {
                self.object(id)
                    .is_some_and(|obj| eval_predicate_object(self, &ctx, pred, &obj) == Ok(true))
            })
            && a.base
                .functions_in
                .as_ref()
                .is_none_or(|zs| zs.contains(&Zone::Battlefield));
        ActivationFacts {
            controller: perm.map_or(p, |v| v.controller()),
            timing: a.timing,
            limits,
            uses_this_turn: self.play.used_turn.get(&key).copied().unwrap_or_default(),
            uses_this_game: self.play.used_game.get(&key).copied().unwrap_or_default(),
            only_if_met,
            is_loyalty: a.is_loyalty == Some(true),
            loyalty_activated_this_turn: self.play.loyalty.contains(&id),
            requires_tap_symbol: a
                .cost
                .iter()
                .any(|c| matches!(c, CostAST::TapSource | CostAST::UntapSource)),
            is_creature: face.is_some_and(|f| has_type(f, "Creature")),
            has_haste: face.is_some_and(|f| keyword(f, "Haste")),
            controlled_since_turn: perm.map_or(0, |v| v.controlled_since_turn()),
            controller_turn: self.play.turns.get(&p).copied().unwrap_or_default(),
            timing_context: self.timing(p),
        }
    }
    fn mark_used(&mut self, id: ObjectId, name: &str) {
        let key = (id, name.to_owned());
        for uses in [&mut self.play.used_game, &mut self.play.used_turn] {
            let n = uses.entry(key.clone()).or_default();
            *n = n.saturating_add(1);
        }
        if self
            .activation(id, name)
            .is_some_and(|a| a.is_loyalty == Some(true))
        {
            self.play.loyalty.insert(id);
        }
    }
    pub(super) fn cost_nodes(&self, request: &CastRequest) -> Vec<CostAST> {
        match &request.kind {
            CastKind::Ability { ability_id } => self
                .activation(request.object, ability_id)
                .map(|a| a.cost.clone())
                .unwrap_or_default(),
            CastKind::Spell {
                cast_mode,
                face_index,
            } => self
                .alternative_cost(request.object, cast_mode, *face_index)
                .map(|mana| vec![CostAST::PayMana { mana }])
                .unwrap_or_default(),
        }
    }
}

impl ActivateState for World {
    fn activation_facts(&self, req: &CastRequest) -> ActivationFacts {
        let id = req.object;
        if let CastKind::Ability { ability_id } = &req.kind
            && let Some(a) = self.activation(id, ability_id)
        {
            return self.facts(req.caster, id, &a);
        }
        ActivationFacts {
            controller: req.caster,
            timing: None,
            limits: None,
            uses_this_turn: 0,
            uses_this_game: 0,
            only_if_met: false,
            is_loyalty: false,
            loyalty_activated_this_turn: false,
            requires_tap_symbol: false,
            is_creature: false,
            has_haste: false,
            controlled_since_turn: 0,
            controller_turn: 0,
            timing_context: self.timing(req.caster),
        }
    }
    fn cost_basis(&self, req: &CastRequest, _: ObjectId, prop: &Proposal) -> CostBasis {
        let mut costs = self.cost_nodes(req);
        let mana = costs.iter().find_map(|c| match c {
            CostAST::PayMana { mana } => Some(mana.clone()),
            _ => None,
        });
        costs.retain(|c| !matches!(c, CostAST::PayMana { .. }));
        if mana.is_none() && matches!(req.kind, CastKind::Ability { .. }) {
            return CostBasis::free(costs);
        }
        CostBasis::from_mana_cost(mana.as_ref(), prop.costs.x, &[], costs).unwrap_or(CostBasis {
            mana: ManaPart::Unpayable,
            phyrexian_life: 0,
            other: Vec::new(),
        })
    }
    fn additional_cost_bases(
        &self,
        req: &CastRequest,
        _: ObjectId,
        prop: &Proposal,
    ) -> Vec<CostBasis> {
        self.cost_nodes(req)
            .iter()
            .filter_map(|c| match c {
                CostAST::PayMana { mana } => Some(mana),
                _ => None,
            })
            .skip(1)
            .map(|mana| {
                CostBasis::from_mana_cost(Some(mana), prop.costs.x, &[], vec![]).unwrap_or(
                    CostBasis {
                        mana: ManaPart::Unpayable,
                        phyrexian_life: 0,
                        other: vec![],
                    },
                )
            })
            .collect()
    }
    fn cost_stages(&self) -> &CostStages {
        &self.play.costs
    }
    fn reduction_order(&self, _: &CastRequest, _: ObjectId, _: &Proposal) -> Vec<ReductionStep> {
        Self::reduction_steps(&self.play.costs)
    }
    fn base_history(&self, req: &CastRequest, _: ObjectId, prop: &Proposal) -> SpellHistory {
        SpellHistory {
            x_value: prop.costs.x.and_then(|x| i64::try_from(x).ok()),
            cast_face: match &req.kind {
                CastKind::Spell { face_index, .. } => Some(face_index.to_string()),
                _ => None,
            },
            ..SpellHistory::default()
        }
    }
    fn record_activation(&mut self, req: &CastRequest, _: ObjectId) {
        if let CastKind::Ability { ability_id } = &req.kind {
            self.mark_used(req.object, ability_id);
        }
    }
}

impl PayState for World {
    fn mana_pool(&self, p: PlayerId) -> &ManaPool {
        self.play.pools.get(&p).unwrap_or(&self.play.empty)
    }
    fn mana_pool_mut(&mut self, p: PlayerId) -> &mut ManaPool {
        self.play.pools.entry(p).or_default()
    }
    fn available_mana_abilities(&self, p: PlayerId) -> Vec<(ObjectId, String)> {
        self.mana_abilities(p)
    }
    fn mana_sources(&self, p: PlayerId) -> Vec<ManaSource> {
        self.mana_abilities(p)
            .into_iter()
            .filter_map(|(id, name)| {
                let units = self.production(id, &name)?;
                let mut entry = ManaSource::new(id, &name, vec![ManaOutput::new(&units)]).taps();
                entry.source_is_snow = self
                    .face(id)
                    .is_some_and(|f| f.supertypes.iter().any(|s| s == "Snow"));
                Some(entry)
            })
            .collect()
    }
    fn activate_mana_ability(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        name: &str,
    ) -> Result<ManaActivation, PayError> {
        if !self
            .mana_abilities(p)
            .iter()
            .any(|(o, a)| *o == id && a == name)
        {
            return Err(PayError::Unpayable);
        }
        let units = self.production(id, name).ok_or(PayError::Unpayable)?;
        self.execute_one(GameEvent::Tap { object: id })
            .map_err(|_| PayError::Unpayable)?;
        let snow = self
            .face(id)
            .is_some_and(|f| f.supertypes.iter().any(|s| s == "Snow"));
        for t in units {
            let unit = ManaUnit::new(t, id);
            self.mana_pool_mut(p)
                .add(if snow { unit.snow() } else { unit });
        }
        self.mark_used(id, name);
        self.publish(Domain::CostPaid {
            player: p,
            source: id,
            cost_kinds: vec!["TAP".into()],
            objects: vec![id],
        });
        self.publish(Domain::AbilityActivated {
            player: p,
            source: id,
        });
        self.detect_events(&[TriggerEvent::new(vec![EventKind::Activated])
            .with_object(Some(id), Some(id))
            .with_player(p)])
            .map_err(|_| PayError::Unpayable)?;
        Ok(ManaActivation::default())
    }
    fn cost_is_late(&self, _: PlayerId, item: &CostAST) -> bool {
        cost_node_is_late(item)
    }
    fn pay_cost_item(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        let source = self
            .play
            .stack
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.source)
            .unwrap_or(id);
        pay_cost_node(self, p, source, item)
    }
    fn pay_life(&mut self, p: PlayerId, amount: u64) -> Result<(), PayError> {
        let n = i64::try_from(amount).map_err(|_| PayError::Unpayable)?;
        if !self.game.player(p).is_some_and(|s| s.life() >= n) {
            return Err(PayError::Unpayable);
        }
        self.execute_one(GameEvent::LifeChange {
            player: p,
            delta: -n,
        })
        .map_err(|_| PayError::Unpayable)
    }
    fn payment_methods(&self, _: PlayerId, _: ObjectId, _: &LockedCost) -> Vec<PaymentMethodOffer> {
        Vec::new()
    }
    fn apply_payment_method(
        &mut self,
        _: PlayerId,
        _: ObjectId,
        _: &PaymentMethodOffer,
        _: &[ObjectId],
        _: &ManaComponent,
    ) -> Result<ManaComponent, PayError> {
        Err(PayError::Unpayable)
    }
    fn record_cast(&mut self, p: PlayerId, id: ObjectId, h: SpellHistory) {
        // Only fixed vocabulary crosses the boundary. History also contains
        // host-defined labels and payment method names.
        let cost_kinds = h
            .costs_paid
            .iter()
            .filter(|s| {
                matches!(
                    s.as_str(),
                    "mana"
                        | "life"
                        | "tap"
                        | "untap"
                        | "discard"
                        | "sacrifice"
                        | "exile"
                        | "reveal"
                        | "remove_counters"
                        | "add_counters"
                )
            })
            .map(|s| s.to_ascii_uppercase())
            .collect();
        let source = self
            .play
            .stack
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.source)
            .unwrap_or(id);
        self.publish(Domain::CostPaid {
            player: p,
            source,
            cost_kinds,
            objects: vec![],
        });
        self.memories.get_mut_or_default(id).set_spell_history(h);
        if self.zones.object(id).is_some() {
            self.events
                .history_mut()
                .record_spell_cast(self.game.turn().turn_number(), p);
            if let Some(o) = self.object(id) {
                self.play.cast.push((p, o));
            }
        }
    }
    fn queue_cast_triggers(&mut self, p: PlayerId, id: ObjectId) {
        let (kind, object) = if self.zones.object(id).is_some() {
            (EventKind::Cast, id)
        } else {
            (
                EventKind::Activated,
                self.play.stack.last().and_then(|e| e.source).unwrap_or(id),
            )
        };
        self.publish(if kind == EventKind::Cast {
            Domain::SpellCast { player: p, object }
        } else {
            Domain::AbilityActivated {
                player: p,
                source: object,
            }
        });
        if let Err(e) = self.detect_events(&[TriggerEvent::new(vec![kind])
            .with_object(Some(object), Some(object))
            .with_player(p)])
        {
            self.play.error = Some(e);
        }
    }
    fn purpose(&self, _: PlayerId, id: ObjectId) -> SpendPurpose {
        SpendPurpose::new([if self.zones.object(id).is_some() {
            "spell"
        } else {
            "ability"
        }])
    }
}

impl CostHost for World {
    fn amount(&self, p: PlayerId, source: ObjectId, e: &ValueExpressionAST) -> Option<i64> {
        eval_value(self, &context(p, source), e).ok()
    }
    fn eligible(
        &self,
        p: PlayerId,
        source: ObjectId,
        action: &CostAction,
        selector: Option<&ObjectSelectorAST>,
    ) -> Vec<ObjectId> {
        let ids = match selector {
            None => vec![source],
            Some(s) => select_objects(self, &context(p, source), s)
                .map(|r| r.items)
                .unwrap_or_default(),
        };
        ids.into_iter()
            .filter(|id| {
                let Some(obj) = self.object(*id) else {
                    return false;
                };
                match action {
                    CostAction::Tap | CostAction::Untap => {
                        obj.controller == Some(p)
                            && obj.zone == Zone::Battlefield
                            && obj.tapped == matches!(action, CostAction::Untap)
                    }
                    CostAction::Discard { .. } | CostAction::Reveal => {
                        obj.owner == p && obj.zone == Zone::Hand
                    }
                    CostAction::Exile { zone } => obj.zone == *zone && obj.owner == p,
                    CostAction::RemoveCounters { kind, amount } => obj
                        .counters
                        .get(kind)
                        .is_some_and(|n| u64::try_from(*n).is_ok_and(|n| n >= *amount)),
                    _ => obj.zone == Zone::Battlefield && obj.controller == Some(p),
                }
            })
            .collect()
    }
    fn mana_value(&self, id: ObjectId) -> u64 {
        self.object(id)
            .and_then(|o| u64::try_from(o.mana_value).ok())
            .unwrap_or_default()
    }
    fn waterbend_tappers(&self, p: PlayerId) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|id| {
                self.object(*id).is_some_and(|o| {
                    o.controller == Some(p)
                        && !o.tapped
                        && o.characteristics
                            .card_types
                            .iter()
                            .any(|s| matches!(s.as_str(), "Creature" | "Artifact"))
                })
            })
            .collect()
    }
    fn foods(&self, p: PlayerId) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|id| {
                self.object(*id).is_some_and(|o| {
                    o.controller == Some(p) && o.characteristics.subtypes.contains("Food")
                })
            })
            .collect()
    }
    fn choose_random(
        &mut self,
        _: PlayerId,
        _: ObjectId,
        eligible: &[ObjectId],
        count: u64,
    ) -> Vec<ObjectId> {
        let mut v = eligible.to_vec();
        self.game.prng_mut().shuffle(&mut v);
        v.truncate(usize::try_from(count).unwrap_or(usize::MAX));
        v
    }
    fn resource(&self, p: PlayerId, source: ObjectId, res: CostResource) -> i64 {
        match res {
            CostResource::Life => self.game.player(p).map_or(0, |p| p.life()),
            CostResource::Energy => self.game.player(p).map_or(0, |p| p.counter("energy")),
            CostResource::Loyalty => self.events.markers().counter(source, "loyalty"),
        }
    }
    fn can_lose_life(&self, _: PlayerId) -> bool {
        true
    }
    fn apply(
        &mut self,
        _: PlayerId,
        _: ObjectId,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Result<ManaActivation, PayError> {
        let mut batch = Vec::new();
        for &object in objects {
            let movement = |to, cause| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(to),
                cause,
            };
            batch.push(match action {
                CostAction::Tap => GameEvent::Tap { object },
                CostAction::Untap => GameEvent::Untap { object },
                CostAction::Sacrifice => movement(ZoneKind::Graveyard, ZoneChangeCause::Sacrifice),
                CostAction::Discard { .. } => {
                    movement(ZoneKind::Graveyard, ZoneChangeCause::Discard)
                }
                CostAction::Exile { .. } => movement(ZoneKind::Exile, ZoneChangeCause::Exile),
                CostAction::ReturnToHand => movement(ZoneKind::Hand, ZoneChangeCause::Other),
                CostAction::PutCounters { kind, amount } => GameEvent::AddCounters {
                    target: CounterTarget::Object(object),
                    kind: kind.clone(),
                    amount: i64::try_from(*amount).map_err(|_| PayError::Unpayable)?,
                },
                CostAction::RemoveCounters { kind, amount } => GameEvent::RemoveCounters {
                    target: CounterTarget::Object(object),
                    kind: kind.clone(),
                    amount: i64::try_from(*amount).map_err(|_| PayError::Unpayable)?,
                },
                CostAction::Reveal => {
                    self.play
                        .knowledge
                        .reveal_to_all(&self.zones, object)
                        .map_err(|_| PayError::Unpayable)?;
                    self.publish(Domain::CardRevealed { object });
                    continue;
                }
            });
        }
        if !batch.is_empty() {
            self.execute(batch).map_err(|_| PayError::Unpayable)?;
        }
        Ok(ManaActivation {
            library_touching: matches!(
                action,
                CostAction::Exile {
                    zone: Zone::Library
                }
            ),
        })
    }
    fn adjust_resource(
        &mut self,
        p: PlayerId,
        source: ObjectId,
        res: CostResource,
        delta: i64,
    ) -> Result<(), PayError> {
        let (target, kind) = match res {
            CostResource::Life => {
                return self
                    .execute_one(GameEvent::LifeChange { player: p, delta })
                    .map_err(|_| PayError::Unpayable);
            }
            CostResource::Energy => (CounterTarget::Player(p), "energy".into()),
            CostResource::Loyalty => (CounterTarget::Object(source), "loyalty".into()),
        };
        self.execute_one(if delta < 0 {
            GameEvent::RemoveCounters {
                target,
                kind,
                amount: delta.saturating_neg(),
            }
        } else {
            GameEvent::AddCounters {
                target,
                kind,
                amount: delta,
            }
        })
        .map_err(|_| PayError::Unpayable)
    }
}

/// REQ-API-002. The live World adapter reports the same output and snow status that
/// activation supplies, without tapping the real permanent during preview.
#[cfg(test)]
#[test]
fn req_api_002_host_mana_preview_matches_activation() {
    use crate::mana::{ManaType, preview_auto_tap_on};
    let (mut world, id) = super::host_tests::world(1, 0);
    let p = PlayerId::new(1);
    let card = world.zones.object(id).unwrap().card;
    let face = &mut std::sync::Arc::make_mut(&mut world.defs)
        .get_mut(&card)
        .unwrap()
        .faces[0];
    face.card_types = vec!["Land".into()];
    face.subtypes = vec!["Forest".into()];
    face.supertypes = vec!["Snow".into()];
    let cost = ManaComponent {
        snow: 1,
        ..ManaComponent::default()
    };
    assert!(preview_auto_tap_on(&world, p, (id, &cost), 1).is_empty());
    world.permanents.set_tapped(id, false).unwrap();
    let choices = preview_auto_tap_on(&world, p, (id, &cost), 1);
    assert_eq!(choices.len(), 1);
    assert_eq!(
        choices[0].produced,
        vec![ManaUnit::new(ManaType::Green, id).snow()]
    );
    assert!(!world.permanents.get(id).unwrap().status().tapped);
    let name = &choices[0].activations[0].ability_id;
    assert!(
        world
            .activate_mana_ability_with_output(p, id, name, 1)
            .is_err()
    );
    world
        .activate_mana_ability_with_output(p, id, name, 0)
        .unwrap();
    assert_eq!(world.mana_pool(p).units(), choices[0].produced);
}
