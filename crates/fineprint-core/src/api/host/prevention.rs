// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 609.7. Choosing a source of damage and rechecking its qualities.
use super::{ObjectId, PlayerId, World};
use crate::choice::ChoiceTarget;
use crate::interp::InterpEnv;
use crate::replacement::ReplacementRegistry;
use crate::resolve::EntryKind;
use crate::triggers::EventField;
use crate::zones::ZoneKind;
use fineprint_dsl::expr::ObjectSelectorAST;
use std::collections::BTreeSet;

fn references<'a>(ids: &mut BTreeSet<ObjectId>, fields: impl Iterator<Item = &'a EventField>) {
    for field in fields {
        match field {
            EventField::Object(id) => {
                ids.insert(*id);
            }
            EventField::Objects(list) => ids.extend(list.iter().copied()),
            _ => {}
        }
    }
}

// CR 614.6, 615.5. Match the entire event program. Counter amounts
// are derived from the final affected object, never a predicted target.
pub(super) fn measured_result(
    rule: &fineprint_dsl::ability::ReplacementAbilityAST,
    controller: PlayerId,
) -> Option<(bool, crate::replacement::DamageResult)> {
    use crate::replacement::DamageResult;
    use fineprint_dsl::ability::{EventSubject, FilterValue, ReplacementOp};
    let (instead, set) = match rule.replace_with.as_slice() {
        [ReplacementOp::ModifyEvent { set }] => (true, set),
        [
            ReplacementOp::Prevent { amount: None },
            ReplacementOp::ModifyEvent { set },
        ] => (false, set),
        _ => return None,
    };
    if set.len() != 1 || rule.shield.is_some() {
        return None;
    }
    let (key, field) = set.first_key_value()?;
    if !instead && key == "gainPreventedLife" && matches!(field, FilterValue::Bool(true)) {
        return Some((false, DamageResult::Gain(controller)));
    }
    let FilterValue::Name(kind) = field else {
        return None;
    };
    if kind.trim().is_empty() || !matches!(rule.matcher.affected, EventSubject::Object(_)) {
        return None;
    }
    let (remove, once) = match (instead, key.as_str()) {
        (true, "damageToCounters") | (false, "addPerPrevented") => (false, false),
        (false, "removePerPrevented") => (true, false),
        (false, "addOneAfterPrevention") => (false, true),
        _ => return None,
    };
    Some((
        instead,
        DamageResult::Counters {
            actor: controller,
            kind: kind.clone(),
            remove,
            once,
        },
    ))
}

impl World {
    pub(super) fn damage_references(&self) -> Vec<ObjectId> {
        let mut ids = BTreeSet::new();
        for entry in &self.play.stack {
            ids.extend(entry.source);
            for target in &entry.targets {
                if let ChoiceTarget::Object(id) = target.target {
                    ids.insert(id);
                }
            }
            if let EntryKind::Triggered(trigger) = &entry.kind {
                ids.extend(trigger.source);
                references(&mut ids, trigger.bindings.values());
            }
        }
        for d in self
            .play
            .hooks
            .flow
            .delayed
            .entries(self.game.turn().turn_number())
        {
            ids.insert(d.source);
            references(&mut ids, d.captured.values());
        }
        for key in self.replacements.ids() {
            if let Some(effect) = self.replacements.get(key) {
                ids.extend(effect.source);
                ids.extend(effect.matcher.affected_object);
                if let Some((object, _)) = effect.matcher.requires_counter.as_ref() {
                    ids.insert(*object);
                }
            }
            if let Some(group) = self.replacements.damage_sources.get(&key) {
                ids.extend(group.iter().copied());
            }
            if let Some(group) = self.replacements.damage_targets.get(&key) {
                ids.extend(group.iter().filter_map(|target| match target {
                    crate::events::DamageTarget::Object(id) => Some(*id),
                    crate::events::DamageTarget::Player(_) => None,
                }));
            }
        }
        // A captured private selection cannot become a public list
        // of cards in a hidden zone. Keep departed source identities.
        ids.retain(|&id| {
            self.zones.object(id).is_none_or(|record| {
                record.zone.kind() == ZoneKind::Battlefield
                    || (!record.face_down
                        && !matches!(record.zone.kind(), ZoneKind::Library | ZoneKind::Hand))
            })
        });
        ids.into_iter().collect()
    }

    // CR 611.2c, 608.2h, 615.2. Continuous rules check the current
    // group at damage time, including later entrants and changed control.
    // If a source has left, use that exact object's last known information.
    pub(super) fn prepare_live_prevention(
        &self,
        batch: &crate::events::EventBatch,
        registry: &mut ReplacementRegistry,
    ) -> Result<(), crate::choice::Interrupt> {
        use crate::events::{DamageTarget, GameEvent};
        use crate::interp::{EvalContext, eval_predicate_object};
        use fineprint_dsl::expr::Zone;
        if registry.live_prevention.is_empty() {
            return Ok(());
        }
        let mut sources = BTreeSet::new();
        for event in batch.events() {
            if let GameEvent::Damage {
                source: Some(id), ..
            } = event.event()
            {
                sources.insert(*id);
            }
        }
        for (&id, group) in &registry.live_prevention {
            let mut ctx = EvalContext::new(group.controller);
            ctx.source = registry.get(id).and_then(|effect| effect.source);
            if let Some(source) = ctx.source.filter(|_| group.optional) {
                registry.redirects.insert(
                    id,
                    crate::replacement::Redirect {
                        source,
                        optional: Some("redirect the damage".into()),
                        asks: Some(group.controller),
                        reoffer: false,
                    },
                );
            }
            if let Some(filter) = &group.source {
                let mut ids = BTreeSet::new();
                for &source in &sources {
                    let object = self.object(source).or_else(|| self.lki(source));
                    if let Some(object) = object.map(|o| self.as_damage_source(o))
                        && group.source_zone.is_none_or(|zone| object.zone == zone)
                        && self
                            .influence(group.controller, object.controller.unwrap_or(object.owner))
                        && eval_predicate_object(self, &ctx, filter, &object)
                            .map_err(|e| super::failure(e.to_string()))?
                    {
                        ids.insert(source);
                    }
                }
                registry.damage_sources.insert(id, ids);
            }
            if let Some(filter) = &group.recipient {
                let mut targets = BTreeSet::new();
                if group.include_controller {
                    targets.insert(DamageTarget::Player(group.controller));
                }
                // A proposed redirection can change the recipient before
                // the bus offers prevention, so include every legal match.
                for recipient in self.objects_in(Zone::Battlefield) {
                    if let Some(object) = self.object(recipient)
                        && self
                            .influence(group.controller, object.controller.unwrap_or(object.owner))
                        && eval_predicate_object(self, &ctx, filter, &object)
                            .map_err(|e| super::failure(e.to_string()))?
                    {
                        targets.insert(DamageTarget::Object(recipient));
                    }
                }
                registry.damage_targets.insert(id, targets);
            }
        }
        Ok(())
    }

    pub(super) fn recheck_chosen_sources(&self, registry: &mut ReplacementRegistry) {
        for (&key, (source, quality)) in &registry.chosen_sources {
            let current = match quality {
                None => true,
                Some(ObjectSelectorAST::Filter(filter)) => self
                    .object(*source)
                    .or_else(|| self.lki(*source))
                    .is_some_and(|object| {
                        let ctx = super::environment::context(
                            object.controller.unwrap_or(object.owner),
                            *source,
                        );
                        filter.predicate.as_deref().is_some_and(|p| {
                            crate::interp::eval_predicate_object(self, &ctx, p, &object)
                                .unwrap_or(false)
                        })
                    }),
                _ => false,
            };
            // An empty allowed set keeps the shield pending.
            registry
                .damage_sources
                .insert(key, current.then_some(*source).into_iter().collect());
        }
    }

    pub(super) fn follow_chosen_sources(&mut self, before: &World) {
        let registry = &mut self.replacements;
        for (&key, (source, _)) in &mut registry.chosen_sources {
            // CR 609.7a. Only the permanent a chosen permanent spell
            // became inherits that choice. Never follow a blink.
            if let Some(spell) = before.zones.object(*source)
                && spell.zone.kind() == ZoneKind::Stack
                && let Some(permanent) = self.zones.object_of_card(spell.card)
                && self.permanents.get(permanent).is_some()
            {
                *source = permanent;
            }
            registry
                .damage_sources
                .insert(key, BTreeSet::from([*source]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::world;
    use crate::api::test_support::P1;
    use crate::choice::{ChoiceContext, ChoiceResponse, ChoiceSession, Status};
    use crate::effects::EffectHost;
    use crate::events::{DamageTarget, EventBatch, GameEvent, ZoneChangeCause};
    use crate::resolve::StackEntry;
    use crate::zones::ZoneId;
    use fineprint_dsl::ability::AbilityAST;
    use serde_json::json;
    use std::collections::BTreeMap;

    /// REQ-EVENT-001. CR 615.5, 615.7, 615.12. The pool outlives
    /// its source, unpreventable damage does not pay out, and the
    /// final payout cannot exceed the remaining pool.
    #[test]
    fn req_event_001_measured_prevention_pool_survives_departure() {
        use crate::api::test_support::P2;
        let (mut w, origin) = world(1, 0);
        let mut choices = ChoiceContext::auto_default();
        let shield = serde_json::from_value(json!({
            "op":"PREVENT", "duration":{"kind":"UNTIL_END_OF_TURN"},
            "recipients":{"ref":"CONTROLLER"},"amount":{"LITERAL":5},
            "gainPreventedLife":true
        }))
        .unwrap();
        w.instruction(
            &mut choices,
            &super::super::environment::context(P1, origin),
            &shield,
        )
        .unwrap();
        w.move_card(origin, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let batch = |amount| {
            EventBatch::from_events(vec![GameEvent::Damage {
                source: None,
                source_controller: Some(P2),
                target: DamageTarget::Player(P1),
                amount,
                combat: false,
            }])
        };
        assert_eq!(
            w.emit_unpreventable(&mut choices, batch(2))
                .unwrap()
                .prevented,
            0
        );
        assert_eq!(w.game.player(P1).unwrap().life(), 18);
        for (n, prevented, life) in [(3, 3, 21), (4, 2, 21), (2, 0, 19)] {
            assert_eq!(w.emit(&mut choices, batch(n)).unwrap().prevented, prevented);
            assert_eq!(w.game.player(P1).unwrap().life(), life);
        }
        assert!(w.replacements.gain_prevented_life.is_empty());
    }

    // REQ-EVENT-001, REQ-CORE-006. CR 611.2c, 615.2. The effect
    // survives its creator. Recheck both groups for every damage batch.
    #[test]
    fn req_event_001_live_prevention_follows_groups_and_departed_sources() {
        use crate::api::test_support::P2;
        use std::sync::Arc;
        let (mut w, origin) = world(2, 0);
        let cards = w.zones.contents(ZoneId::Library(P1));
        let mut choices = ChoiceContext::auto_default();
        let instruction = serde_json::from_value(json!({
            "op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "liveGroups":true,"includeController":true,
            "source":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
            "recipients":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}
            ]}
        }))
        .unwrap();
        w.instruction(
            &mut choices,
            &super::super::environment::context(P1, origin),
            &instruction,
        )
        .unwrap();
        w.move_card(origin, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let mut entrants = vec![];
        for (card, controller) in [(cards[0], P1), (cards[1], P2)] {
            let key = w.zones.object(card).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.card_types = vec!["Creature".into()];
            face.abilities.clear();
            entrants.push(
                w.move_card(
                    card,
                    ZoneKind::Battlefield,
                    Some(controller),
                    ZoneChangeCause::Other,
                )
                .unwrap(),
            );
        }
        let recipient = entrants[0];
        let cause = entrants[1];
        let batch = |source| {
            EventBatch::from_events(
                [
                    DamageTarget::Player(P1),
                    DamageTarget::Object(recipient),
                    DamageTarget::Player(P2),
                ]
                .into_iter()
                .map(|target| GameEvent::Damage {
                    source: Some(source),
                    source_controller: Some(P2),
                    target,
                    amount: 1,
                    combat: false,
                })
                .collect(),
            )
        };
        w.emit(&mut choices, batch(cause)).unwrap();
        assert_eq!(w.game.player(P1).unwrap().life(), 20);
        assert_eq!(w.game.player(P2).unwrap().life(), 19);
        assert_eq!(w.events.markers().damage(recipient), 0);
        w.permanents.set_controller(recipient, P2, 2).unwrap();
        let grave = w
            .move_card(cause, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(w.lki(cause).is_some());
        w.emit(&mut choices, batch(cause)).unwrap();
        assert_eq!(w.game.player(P1).unwrap().life(), 20);
        assert_eq!(w.game.player(P2).unwrap().life(), 18);
        assert_eq!(w.events.markers().damage(recipient), 1);
        // The new residency is a creature card, not a creature on the battlefield.
        w.emit(&mut choices, batch(grave)).unwrap();
        assert_eq!(w.game.player(P1).unwrap().life(), 19);
        assert_eq!(w.events.markers().damage(recipient), 2);
        assert_eq!(w.replacements.live_prevention.len(), 1);
        assert!(w.replacements.damage_targets.is_empty());
        assert!(w.replacements.damage_sources.is_empty());
    }

    // REQ-EVENT-001. CR 609.7a-b. A permanent spell keeps the
    // selection as it resolves. Failed color checks do not consume it.
    #[test]
    fn req_event_001_chosen_source_follows_spell_and_rechecks_color() {
        use fineprint_dsl::card::ColorBitmask;
        use std::sync::Arc;
        let (mut w, source) = world(1, 0);
        let card = w.zones.contents(ZoneId::Library(P1))[0];
        let key = w.zones.object(card).unwrap().card;
        let color = |w: &mut World, value| {
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.mana_cost = None;
            face.color_indicator = Some(value);
            face.card_types = vec!["Artifact".into()];
            face.abilities.clear();
            face.subtypes.clear();
        };
        let other = w.zones.object(source).unwrap().card;
        let other_face = &mut Arc::make_mut(&mut w.defs).get_mut(&other).unwrap().faces[0];
        other_face.mana_cost = None;
        other_face.color_indicator = Some(ColorBitmask::GREEN);
        color(&mut w, ColorBitmask::RED);
        let spell = w
            .move_card(card, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
            .unwrap();
        let ctx = super::super::environment::context(P1, source);
        let instruction=serde_json::from_value(json!({"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"},"chooseSource":true,"nextTime":true,
            "source":{"pred":"HAS_COLOR","value":{"name":"red"}},"recipients":{"ref":"CONTROLLER"}})).unwrap();
        let mut choices = ChoiceContext::auto_default();
        w.instruction(&mut choices, &ctx, &instruction).unwrap();
        assert_eq!(
            w.replacements.chosen_sources.values().next().unwrap().0,
            spell
        );
        let permanent = w
            .move_card(
                spell,
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        assert_ne!(spell, permanent);
        assert_eq!(
            w.replacements.chosen_sources.values().next().unwrap().0,
            permanent
        );
        for (quality, expected) in [
            (ColorBitmask::GREEN, 18),
            (ColorBitmask::RED, 18),
            (ColorBitmask::RED, 16),
        ] {
            color(&mut w, quality);
            w.emit(
                &mut choices,
                EventBatch::from_events(vec![GameEvent::Damage {
                    source: Some(permanent),
                    source_controller: Some(P1),
                    target: DamageTarget::Player(P1),
                    amount: 2,
                    combat: false,
                }]),
            )
            .unwrap();
            assert_eq!(w.game.player(P1).unwrap().life(), expected);
        }
    }

    // REQ-EVENT-001, REQ-CORE-006. CR 609.7a, 615.2. A stack object
    // and a delayed trigger still identify their respective sources.
    #[test]
    fn req_event_001_chosen_source_includes_stack_and_delayed_references() {
        let (mut w, permanent) = world(4, 0);
        let cards = w.zones.contents(ZoneId::Library(P1));
        let from_stack = w
            .move_card(cards[0], ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let delayed = w
            .move_card(cards[1], ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let spell = w
            .move_card(cards[2], ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
            .unwrap();
        let stack_id = w.ids.issue().unwrap();
        w.play.stack.push(StackEntry {
            id: stack_id,
            source: Some(from_stack),
            owner: P1,
            controller: P1,
            kind: EntryKind::Activated,
            targets: vec![],
            instructions: vec![],
            has_intervening_if: false,
        });
        let AbilityAST::Triggered(trigger) =
            serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":"test.delayed",
            "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"ref":"CONTROLLER"}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]}))
            .unwrap()
        else {
            panic!()
        };
        w.play.hooks.flow.delayed.register(
            permanent,
            P1,
            trigger,
            BTreeMap::from([
                ("visible".into(), EventField::Object(delayed)),
                ("private".into(), EventField::Object(cards[3])),
            ]),
            true,
        );
        let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            let instruction = serde_json::from_value(
                json!({"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "chooseSource":true,"nextTime":true,"recipients":{"ref":"CONTROLLER"}}),
            )
            .unwrap();
            let ctx = super::super::environment::context(P1, permanent);
            w.instruction(c, &ctx, &instruction)
        };
        for chosen in [from_stack, delayed, spell, permanent, cards[3]] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let id = session.pending().unwrap().request_id;
            let response = session.submit(
                id,
                ChoiceResponse::SubmitObjectSelection {
                    objects: vec![chosen],
                },
            );
            if chosen == cards[3] {
                assert!(response.is_err());
                continue;
            }
            response.unwrap();
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
            let Status::Done { state, .. } = session.status() else {
                panic!()
            };
            let mut live = state.clone();
            let hit = GameEvent::Damage {
                source: Some(chosen),
                source_controller: Some(P1),
                target: DamageTarget::Player(P1),
                combat: false,
                amount: 3,
            };
            for expected in [20, 17] {
                live.emit(
                    &mut ChoiceContext::auto_default(),
                    EventBatch::from_events(vec![hit.clone()]),
                )
                .unwrap();
                assert_eq!(live.game.player(P1).unwrap().life(), expected);
            }
            assert!(live.replacements.chosen_sources.is_empty());
        }
    }
}
