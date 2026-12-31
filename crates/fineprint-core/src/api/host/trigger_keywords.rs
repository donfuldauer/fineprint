// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Stack and zone operations emitted by the triggered keyword macros.
use super::*;
use crate::casting::*;
use crate::choice::*;
use crate::events::{CounterTarget, Outcome};
use crate::interp::InterpEnv;
use crate::resolve::{EntryKind, StackEntry};
use crate::triggers::EventField;
use fineprint_dsl::ability::FilterValue;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{ReferenceAST, Zone};

impl World {
    pub(super) fn sneak_target(&self, id: ObjectId) -> Option<crate::permanent::AttackTarget> {
        let state = self.permanents.get(id)?.combat();
        if let crate::permanent::AttackState::Attacking(target) = state.attack
            && !state.blocked
            && !state.removed_from_combat
        {
            return target;
        }
        None
    }

    /// The untapped creatures of `p` with their power, which can be tapped for teamwork.
    fn teamwork_creatures(&self, p: PlayerId) -> BTreeMap<ObjectId, i64> {
        self.permanents
            .ids()
            .into_iter()
            .filter_map(|id| {
                let view = self.object(id)?;
                (view.controller == Some(p)
                    && !view.tapped
                    && view.characteristics.card_types.contains("Creature"))
                .then_some((id, view.power.unwrap_or_default()))
            })
            .collect()
    }

    /// Whether `p` can still tap creatures with total power `minimum` for teamwork (CR 702.194a).
    pub(super) fn can_pay_teamwork(&self, p: PlayerId, minimum: i64) -> bool {
        let power = self.teamwork_creatures(p).into_values().filter(|n| *n > 0);
        power.map(i128::from).sum::<i128>() >= i128::from(minimum)
    }

    pub(super) fn pay_teamwork(
        &mut self,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        source: ObjectId,
        minimum: i64,
    ) -> Result<(), Interrupt> {
        let eligible = self.teamwork_creatures(p);
        let defaults: Vec<_> = eligible
            .iter()
            .filter_map(|(&id, &power)| (power > 0).then_some(id))
            .collect();
        let power = |objects: &[ObjectId]| {
            objects
                .iter()
                .map(|id| i128::from(eligible.get(id).copied().unwrap_or_default()))
                .sum::<i128>()
        };
        if power(&defaults) < i128::from(minimum) {
            return Err(failure("teamwork total power is insufficient".into()));
        }
        if eligible.is_empty() {
            return Ok(());
        }
        let min = u64::from(minimum > 0);
        let max = eligible.len() as u64;
        let candidates = eligible.keys().copied().collect();
        let request = PendingChoiceRequest {
            request_id: c.next_request_id(),
            chooser: p,
            choice_type: ChoiceType::SelectObjectsFromZone,
            reason: ChoiceReason {
                cr: "CR 702.194a".into(),
                source: Some(source),
            },
            min,
            max,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SubmitObjectSelection { objects: defaults },
            options: ChoiceOptions::Validator(ValidatorContract {
                min,
                max,
                rule: ValidatorRule::TotalPower {
                    minimum,
                    powers: eligible.into_iter().collect(),
                },
            }),
            payload: ChoicePayload::SelectObjectsFromZone { candidates },
        };
        let answer = c.ask(request.clone())?;
        request.validate(&answer).map_err(failure)?;
        let ChoiceResponse::SubmitObjectSelection { objects } = answer else {
            return Err(failure("expected teamwork selection".into()));
        };
        let before = std::mem::replace(&mut self.play.hooks.teamwork, true);
        let paid = self.apply_with_replacements(p, source, &CostAction::Tap, &objects, Some(c));
        self.play.hooks.teamwork = before;
        paid?.map_err(|e| failure(format!("teamwork: {e:?}")))?;
        self.play.hooks.tapped_for_cost.extend(objects);
        Ok(())
    }
    pub(super) fn control_history(&mut self, id: ObjectId, p: PlayerId) {
        if self
            .play
            .upkeep_control
            .get(&id)
            .is_some_and(|last| *last != p)
        {
            self.play.upkeep_control.remove(&id);
        }
        if let Some(&(owner, effect)) = self.play.suspend_haste.get(&id)
            && owner != p
        {
            self.game.remove_effect(effect);
            self.play.suspend_haste.remove(&id);
        }
    }
    pub(super) fn grant_suspend_haste(
        &mut self,
        id: ObjectId,
        controller: PlayerId,
    ) -> Result<(), Interrupt> {
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let effect = self
            .game
            .register_effect(
                ContinuousEffect {
                    source: Some(id),
                    controller,
                    timestamp,
                    origin: EffectOrigin::Resolved,
                    layer: fineprint_dsl::ability::Layer::L6,
                    is_cda: false,
                    affected: Affected::Objects([id].into()),
                    modification: LayerModification::AddAbility(
                        crate::layers::keyword_counter_ability("haste"),
                    ),
                },
                None,
            )
            .map_err(|e| failure(e.to_string()))?;
        self.play.suspend_haste.insert(id, (controller, effect));
        Ok(())
    }
    pub(super) fn has_live_haste(&self, id: ObjectId) -> bool {
        self.combat_object(id).is_some_and(|v|v.characteristics.abilities.iter().any(|a| matches!(a,fineprint_dsl::ability::AbilityAST::Keyword(k) if k.keyword=="HASTE")))
    }

    pub(super) fn resolve_keyword_instruction(
        &mut self,
        c: &mut ChoiceContext<'_>,
        e: &StackEntry,
        index: usize,
    ) -> Result<bool, Interrupt> {
        let EntryKind::Triggered(t) = &e.kind else {
            return Ok(false);
        };
        let Some(source) = t.source else {
            return Ok(false);
        };
        if let [
            Instruction::SetDesignation {
                kind,
                value: fineprint_dsl::effect::DesignationValue::Flag(true),
                to: Some(fineprint_dsl::ability::EventSubject::Object(selector)),
            },
        ] = e.instructions.as_slice()
            && kind == super::designation::PAIRED
        {
            self.pair_creatures(c, e.controller, source, t, selector)?;
            return Ok(true);
        }
        if matches!(
            e.instructions.as_slice(),
            [Instruction::CastFrom {
                objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                without_paying: Some(true),
                ..
            }]
        ) && let Some(record) = self.zones.object(source)
            && record.zone == ZoneId::Exile
            && (self
                .face(source)
                .is_some_and(|f| super::play::keyword(f, "SUSPEND"))
                || !self.granted_keywords(source, &["SUSPEND"]).is_empty())
        {
            let card = record.card;
            self.cast_nested(c, e.controller, source, Some(vec![]))?;
            if let Some(spell) = self.zones.object_of_card(card)
                && self
                    .zones
                    .object(spell)
                    .is_some_and(|o| o.zone == ZoneId::Stack && o.controller == e.controller)
                && self
                    .face(spell)
                    .is_some_and(|f| super::play::has_type(f, "Creature"))
            {
                self.grant_suspend_haste(spell, e.controller)?;
            }
            return Ok(true);
        }
        if let Some(EventField::Value(FilterValue::Int(n))) = t.bindings.get("$storm") {
            // CR 702.40a, 707.10. The captured count excludes the storm spell and later responses.
            if self.copy_entry(source).is_some() {
                self.reserve_objects(usize::try_from(*n).unwrap_or(0))?;
            }
            for _ in 0..*n {
                let req = CopyRequest {
                    original: source,
                    copier: e.controller,
                    new_targets: NewTargets::MayChoose,
                };
                let previous = self.play.hooks.active_storm.replace(source);
                let result = copy_spell_or_ability(self, c, &req);
                self.play.hooks.active_storm = previous;
                result?;
                self.check_action()?;
            }
            if *n > 0 {
                let previous = self.play.hooks.active_storm.replace(source);
                let result = self.copy_once_more(c, e.controller, source);
                self.play.hooks.active_storm = previous;
                result?;
            }
            return Ok(true);
        }
        if t.bindings.get("$cascade") == Some(&EventField::Object(source)) {
            if index == 0 {
                let result = self.cascade(c, e.controller, source);
                self.record_unfinished(&result);
                result?;
            }
            return Ok(true);
        }
        // CR 702.79a, 702.93a, 400.7e: follow only the exact public destination
        // of the original death, never a card that left and returned afterwards.
        if let [
            Instruction::Move {
                objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                to_zone: Zone::Battlefield,
                ..
            },
            Instruction::PutCounters {
                maximum_total: None,
                up_to: false,
                divided: None | Some(false),
                objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                kind,
                count: fineprint_dsl::expr::ValueExpressionAST::Literal(1),
            },
        ] = e.instructions.as_slice()
            && e.has_intervening_if
        {
            if index != 0 {
                return Ok(true);
            }
            let Some(dead) = self
                .events
                .log()
                .batches()
                .iter()
                .rev()
                .flat_map(|b| &b.events)
                .find_map(|event| match event.outcome {
                    Outcome::ZoneChange(m)
                        if m.old == source
                            && m.from == ZoneId::Battlefield
                            && m.to.kind() == ZoneKind::Graveyard =>
                    {
                        Some(m.new)
                    }
                    _ => None,
                })
            else {
                return Ok(true);
            };
            if let Some(record) = self.zones.object(dead) {
                let owner = record.owner;
                let card = record.card;
                use crate::effects::EffectHost;
                let before = self.clone();
                self.assemble_entry(&before, |w| {
                    w.emit(
                        c,
                        EventBatch::from_events(vec![GameEvent::ZoneChange {
                            object: dead,
                            request: MoveRequest {
                                controller: Some(owner),
                                ..MoveRequest::new(ZoneKind::Battlefield)
                            },
                            cause: ZoneChangeCause::Other,
                        }]),
                    )?;
                    if let Some(new) = w.zones.object_of_card(card)
                        && w.permanents.get(new).is_some()
                    {
                        w.emit(
                            c,
                            EventBatch::from_events(vec![GameEvent::AddCounters {
                                target: CounterTarget::Object(new),
                                kind: kind.clone(),
                                amount: 1,
                            }]),
                        )?;
                    }
                    Ok(())
                })?;
                self.place_entry_lore(c)?;
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// CR 702.85a. For each rule that lets `p` do so, one land card of the exiled ones may go to the
    /// battlefield tapped, before the hit is cast.
    pub(super) fn cascade_lands(
        &mut self,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        source: ObjectId,
        exiled: &[ObjectId],
    ) -> Result<(), Interrupt> {
        let times = (self.play.rules)
            .applying(fineprint_dsl::ability::RuleKind::ZoneRule, p)
            .filter(|e| e.action() == Some(super::rules::CASCADE_LAND))
            .count();
        for _ in 0..times {
            let mut ctx = super::environment::context(p, source);
            let cards = exiled.iter().filter(|id| self.zones.object(**id).is_some());
            let cards = cards
                .copied()
                .map(crate::interp::Referent::Object)
                .collect();
            ctx.bindings.insert("$exiled".into(), cards);
            let step = serde_json::from_value(serde_json::json!({"op":"MOVE",
                "objects":{"zones":["EXILE"],"op":"AND","conditions":[
                    {"pred":"SAME_AS","ref":"BOUND","var":"$exiled"},{"pred":"IS_LAND"}]},
                "toZone":"BATTLEFIELD","tapped":true,
                "choice":{"chooser":{"ref":"CONTROLLER"},"kind":"OBJECTS",
                    "max":{"LITERAL":1},"upTo":true}}))
            .map_err(|e| failure(e.to_string()))?;
            self.instruction(c, &ctx, &step)?;
        }
        Ok(())
    }

    // CR 702.85a, 608.2g. Exile the prefix, offer the hit now, then randomize
    // only the untouched cards from this particular resolution.
    fn cascade(
        &mut self,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        source: ObjectId,
    ) -> Result<(), Interrupt> {
        let Some(limit) = self
            .object(source)
            .or_else(|| self.lki(source))
            .map(|o| o.mana_value)
        else {
            return Ok(());
        };
        let mut rest = vec![];
        let mut hit = None;
        for id in self.zones.contents(ZoneId::Library(p)) {
            let Some(card) = self.zones.object(id).map(|o| o.card) else {
                continue;
            };
            crate::effects::EffectHost::emit(
                self,
                c,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object: id,
                    request: MoveRequest::new(ZoneKind::Exile),
                    cause: ZoneChangeCause::Exile,
                }]),
            )?;
            let Some(new) = self.zones.object_of_card(card).filter(|id| {
                self.zones
                    .object(*id)
                    .is_some_and(|o| o.zone == ZoneId::Exile)
            }) else {
                continue;
            };
            rest.push(new);
            if self.object(new).is_some_and(|o| {
                !o.characteristics.card_types.contains("Land") && o.mana_value < limit
            }) {
                hit = Some(new);
                break;
            }
        }
        self.cascade_lands(c, p, source, &rest)?;
        // CR 702.85b. This window exists even when there is no hit. Only
        // explicit permissions for these exiled cards create actions.
        let mut reversed = std::collections::BTreeSet::new();
        loop {
            let actions: Vec<_> = rest
                .iter()
                .copied()
                .filter(|&id| {
                    !reversed.contains(&id)
                        && self.zones.object(id).is_some()
                        && self.cost_rules(id, 0).iter().any(|r| {
                            r.kind == fineprint_dsl::ability::RuleKind::CastPermission
                                && r.params.get("asYouCascade").is_some_and(|v| v == true)
                                && r.params
                                    .get("from")
                                    .and_then(|v| v.as_array())
                                    .is_some_and(|z| z.iter().any(|s| s == "EXILE"))
                        })
                        && self.face(id).is_some_and(|f| {
                            !super::play::has_type(f, "Land") && self.spell_supported(p, id, f)
                        })
                })
                .map(|object| ChoiceResponse::InitiateCast {
                    object,
                    face_index: 0,
                    cast_mode: "AS_YOU_CASCADE".into(),
                })
                .collect();
            if actions.is_empty() {
                break;
            }
            let request = PendingChoiceRequest {
                request_id: c.next_request_id(),
                chooser: p,
                choice_type: ChoiceType::PriorityAction,
                reason: ChoiceReason {
                    cr: "CR 702.85b".into(),
                    source: Some(source),
                },
                min: 1,
                max: 1,
                hidden: false,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::PassPriority,
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 1,
                    max: 1,
                    rule: ValidatorRule::Payload,
                }),
                payload: ChoicePayload::PriorityAction {
                    actions,
                    can_pass: true,
                    can_propose_shortcut: false,
                },
            };
            let answer = c.ask(request.clone())?;
            request.validate(&answer).map_err(failure)?;
            if answer == ChoiceResponse::PassPriority {
                break;
            }
            // CR 734.1. A reversed action leaves the card in exile. Retire
            // just that action, preserving the rest of the casting window.
            let previous = std::mem::take(&mut self.play.reversed);
            let result = self.perform(p, &answer, c);
            let rolled_back = std::mem::replace(&mut self.play.reversed, previous);
            result?;
            if rolled_back && let ChoiceResponse::InitiateCast { object, .. } = answer {
                reversed.insert(object);
            }
        }
        if let Some(new) = hit.filter(|id| self.zones.object(*id).is_some()) {
            for face_index in 0..=1 {
                let Some(face) = self.face_at(new, face_index) else {
                    continue;
                };
                // CR 702.85a, 712.8c. The selected face must qualify as
                // a spell, independently of the card that stopped the exile.
                use crate::objects::{ManaValueContext, ManaValueSubject, mana_value};
                let value = mana_value(
                    &ManaValueSubject::Plain {
                        mana_cost: face.mana_cost.as_ref(),
                    },
                    ManaValueContext::OnStack(Default::default()),
                );
                if value >= limit
                    || super::play::has_type(face, "Land")
                    || !self.free_spell_supported(p, new, face)
                    || face.face_kind == fineprint_dsl::card::FaceKind::PrepareSpell
                {
                    continue;
                }
                let request = PendingChoiceRequest {
                    request_id: c.next_request_id(),
                    chooser: p,
                    choice_type: ChoiceType::ChooseOptionalTrigger,
                    reason: ChoiceReason {
                        cr: "CR 702.85a".into(),
                        source: Some(new),
                    },
                    min: 1,
                    max: 1,
                    hidden: false,
                    reveal_to: vec![],
                    default_on_timeout: ChoiceResponse::No,
                    options: ChoiceOptions::Validator(ValidatorContract {
                        min: 1,
                        max: 1,
                        rule: ValidatorRule::Payload,
                    }),
                    payload: ChoicePayload::ChooseOptionalTrigger {
                        description: format!("Cast {} without paying its mana cost", face.name),
                    },
                };
                let answer = c.ask(request.clone())?;
                request.validate(&answer).map_err(failure)?;
                if answer == ChoiceResponse::Yes {
                    let mut attempt = self.clone();
                    attempt.perform(
                        p,
                        &ChoiceResponse::InitiateCast {
                            object: new,
                            face_index,
                            cast_mode: "CASCADE".into(),
                        },
                        c,
                    )?;
                    if !attempt.play.reversed
                        && attempt
                            .play
                            .stack
                            .last()
                            .and_then(|s| attempt.object(s.id))
                            .is_some_and(|o| o.mana_value < limit)
                    {
                        *self = attempt;
                        break;
                    }
                }
            }
        }
        self.game.prng_mut().shuffle(&mut rest);
        for id in rest {
            if self
                .zones
                .object(id)
                .is_some_and(|o| o.zone == ZoneId::Exile)
            {
                crate::effects::EffectHost::emit(
                    self,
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
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::{with_choices, world};
    use crate::api::test_support::{P1, P2};
    use crate::events::DamageTarget;
    use fineprint_dsl::ability::AbilityAST;
    use serde_json::json;
    fn grant(w: &mut World, id: ObjectId, name: &str, params: serde_json::Value) {
        let mut a = crate::layers::keyword_counter_ability(name);
        if let AbilityAST::Keyword(k) = &mut a {
            k.params = serde_json::from_value(params).expect("parameters");
        }
        let card = w.zones.object(id).expect("host").card;
        Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .expect("definition")
            .faces[0]
            .abilities
            .push(a);
    }
    fn damage(w: &mut World, id: ObjectId, target: DamageTarget, combat: bool) {
        let before = w.clone();
        w.execute_one(GameEvent::Damage {
            source: Some(id),
            source_controller: Some(P1),
            amount: 2,
            combat,
            target,
        })
        .expect("damage");
        *w = with_choices(w.clone(), |w, c| {
            w.apply_damage_results(&before, c).expect("results");
            w.clone()
        });
    }
    #[test]
    // CR 702.109a, 702.185a, 702.152a.
    fn req_dsl_014_payment_delayed_trigger_is_registered_once() {
        for key in ["DASH", "WARP", "BLITZ"] {
            let (mut w, id) = world(0, 0);
            w.game.set_active_player(Some(P1)).expect("active");
            grant(
                &mut w,
                id,
                key,
                json!({"cost":[{"cost":"PAY_MANA","mana":"{1}"}]}),
            );
            let mut h = crate::memory::SpellHistory::default();
            crate::keywords::record_spell_history(&mut h, Some(key), &[]);
            w.memories
                .get_mut_or_default(id)
                .set_spell_history(h.clone());
            w.detect_events(&[crate::triggers::TriggerEvent::new(vec![
                fineprint_dsl::ability::EventKind::Enters,
            ])
            .with_object(None, Some(id))])
                .expect("detect");
            assert!(w.play.waiting.is_empty(), "{key}");
            w.cost_entry(
                &mut ChoiceContext::auto_default(),
                id,
                P1,
                &h,
                BTreeMap::new(),
            )
            .expect("entry");
            w.phase_triggers(fineprint_dsl::ability::StepId::End);
            assert_eq!(w.play.waiting.len(), 1, "{key}");
            w.play.waiting.clear();
            w.phase_triggers(fineprint_dsl::ability::StepId::End);
            assert!(w.play.waiting.is_empty(), "{key}");
        }
    }
    #[test]
    // CR 702.155a, 715.2b.
    fn req_dsl_014_read_ahead_crossing() {
        let (mut w, id) = world(2, 0);
        let card = w.zones.object(id).expect("source").card;
        Arc::make_mut(&mut w.defs).insert(
            card,
            CardDefinitionDSL::from_json(include_bytes!(
                "../../../../../tests/fixtures/cards/demo/lore_draw.json"
            ))
            .expect("saga"),
        );
        grant(&mut w, id, "READ_AHEAD", json!(null));
        assert!(w.entry_lore(id).is_none());
        w.play.read_ahead.insert(id);
        w.crossed(id, 0, 2);
        assert_eq!(w.play.waiting.len(), 1);
        w.play.waiting.clear();
        // CR 702.155a restricts the entire first turn to exact chapter numbers.
        w.crossed(id, 0, 1);
        w.crossed(id, 1, 2);
        assert_eq!(w.play.waiting.len(), 2);
        w.play.waiting.clear();
        w.begin_turn(P2).expect("next turn");
        w.crossed(id, 0, 2);
        assert_eq!(w.play.waiting.len(), 2);
    }
    #[test]
    // CR 715.3a, 715.3c, 704.5s.
    fn req_dsl_014_chapterless_saga() {
        let (mut w, id) = world(0, 0);
        let card = w.zones.object(id).unwrap().card;
        let mut saga = CardDefinitionDSL::from_json(include_bytes!(
            "../../../../../tests/fixtures/cards/demo/lore_draw.json"
        ))
        .unwrap();
        saga.faces[0].abilities.clear();
        Arc::make_mut(&mut w.defs).insert(card, saga);
        assert!(w.entry_lore(id).is_some());
        assert!(!w.sagas(P1).contains(&id));
        w.crossed(id, 0, 2);
        assert!(w.play.waiting.is_empty());
        w.refresh_chapters();
        assert!(!w.sba_env.saga_final_chapter.contains_key(&id));
    }
    #[test]
    // CR 702.156a.
    fn req_dsl_014_ravenous_cast_x() {
        for n in [4, 5] {
            let (mut w, id) = world(1, 0);
            grant(&mut w, id, "RAVENOUS", json!(null));
            let spell = w
                .move_card(id, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                .expect("cast");
            w.memories
                .get_mut_or_default(spell)
                .set_spell_history(crate::memory::SpellHistory {
                    x_value: Some(n),
                    ..Default::default()
                });
            with_choices(w, |w, c| {
                let plan = w.plan_entry(c, spell, P1).expect("plan");
                let new = w
                    .move_card(
                        spell,
                        ZoneKind::Battlefield,
                        Some(P1),
                        ZoneChangeCause::Other,
                    )
                    .expect("entry");
                w.complete_entry(c, new, plan).expect("apply");
                assert_eq!(w.events.markers().counter(new, "+1/+1"), n);
                assert_eq!(w.play.waiting.len(), usize::from(n == 5));
            });
        }
    }
    #[test]
    // CR 702.150a.
    fn req_dsl_014_remade_life_choice() {
        let (mut w, id) = world(0, 0);
        grant(&mut w, id, "REMADE", json!(null));
        w.memories
            .get_mut_or_default(id)
            .set_choice("lifePayment", crate::memory::ChoiceValue::Number(2));
        with_choices(w, |w, c| {
            assert_eq!(w.plan_entry(c, id, P1).expect("plan").loyalty_reduction, 4)
        });
    }
    #[test]
    // CR 702.119a, 702.48a.
    fn req_dsl_014_sacrifice_announced_before_payment() {
        for keyword in ["EMERGE", "OFFERING"] {
            let (mut w, id) = world(0, 1);
            let spell = w.zones.contents(ZoneId::Hand(P1))[0];
            let card = w.zones.object(id).expect("object").card;
            let f = &mut Arc::make_mut(&mut w.defs)
                .get_mut(&card)
                .expect("face")
                .faces[0];
            f.card_types = vec!["Creature".into()];
            f.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{2}{B}").expect("cost"));
            let mut costs = CostChoice::default();
            let (mode, params) = if keyword == "EMERGE" {
                costs.alternative = Some(0);
                ("EMERGE", json!({"cost":{"cost":"PAY_MANA","mana":"{3}"}}))
            } else {
                costs.additional.push(0);
                ("NORMAL", json!({"quality":{"pred":"IS_CREATURE"}}))
            };
            grant(&mut w, spell, keyword, params);
            let req = CastRequest {
                caster: P1,
                object: spell,
                kind: CastKind::Spell {
                    face_index: 0,
                    cast_mode: mode.into(),
                },
            };
            with_choices(w, |w, c| {
                w.announce_sacrifices(c, &req, spell, &costs)
                    .expect("announce");
                assert!(w.permanents.get(id).is_some());
                let stages = w.spell_stages(&req, spell);
                assert_eq!(stages.reductions.len(), 1);
                let fineprint_dsl::ability::CostAST::PayMana { mana } = &stages.reductions[0]
                    .modification
                    .cost
                    .as_ref()
                    .expect("mana")[0]
                else {
                    panic!("mana")
                };
                assert_eq!(
                    mana.to_string(),
                    if keyword == "EMERGE" { "{3}" } else { "{2}{B}" }
                );
            });
        }
    }
    #[test]
    // CR 702.190a.
    fn req_dsl_014_sneak_remembers_only_unblocked_attack_target() {
        use crate::permanent::{AttackState, AttackTarget};
        let (mut w, id) = world(0, 0);
        assert_eq!(w.sneak_target(id), None);
        let target = AttackTarget::Player(P2);
        w.permanents
            .set_attack(id, AttackState::Attacking(Some(target)))
            .expect("attack");
        assert_eq!(w.sneak_target(id), Some(target));
        w.permanents.set_blocked(id, true).expect("blocked");
        assert_eq!(w.sneak_target(id), None);
    }
    #[test]
    // CR 702.194a.
    fn req_dsl_014_teamwork_total_power_gate() {
        let (mut w, id) = world(0, 0);
        let card = w.zones.object(id).expect("permanent").card;
        let f = &mut Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .expect("definition")
            .faces[0];
        f.card_types = vec!["Creature".into()];
        f.power = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(2));
        w.permanents.set_tapped(id, false).expect("untap");
        with_choices(w.clone(), |w, c| {
            assert!(w.pay_teamwork(c, P1, id, 3).is_err())
        });
        let mut session =
            ChoiceSession::start(w, move |w, c| w.pay_teamwork(c, P1, id, 2)).expect("pick");
        let request = session.pending().expect("eligible").request_id;
        session.submit_default(request).expect("pay");
        let Status::Done { state, .. } = session.status() else {
            panic!("not complete")
        };
        assert!(state.permanents.get(id).expect("creature").status().tapped);
    }
    #[test]
    // CR 702.194a. Count alone cannot distinguish these two possible selections.
    fn req_dsl_014_teamwork_rejects_underpowered_selection_before_payment() {
        let mut w = creatures();
        let mut add = |power| {
            let id = w.zones.contents(ZoneId::Library(P1))[0];
            let card = w.zones.object(id).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].power =
                Some(fineprint_dsl::expr::ValueExpressionAST::Literal(power));
            w.move_card(id, ZoneKind::Battlefield, Some(P1), ZoneChangeCause::Other)
                .unwrap()
        };
        let strong = add(3);
        let weak = add(1);
        let mut session =
            ChoiceSession::start(w, move |w, c| w.pay_teamwork(c, P1, strong, 3)).unwrap();
        let pending = session.pending().unwrap();
        let id = pending.request_id;
        assert!(
            matches!(&pending.options,ChoiceOptions::Validator(ValidatorContract {
            rule: ValidatorRule::TotalPower{minimum:3,powers},..
        }) if powers == &[(strong,3),(weak,1)])
        );
        let select = |objects| ChoiceResponse::SubmitObjectSelection { objects };
        assert!(pending.validate(&select(vec![weak])).is_err());
        assert!(pending.validate(&select(vec![strong, strong])).is_err());
        assert!(session.submit(id, select(vec![weak])).is_err());
        assert_eq!(session.pending().unwrap().request_id, id);
        session.submit(id, select(vec![strong])).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("expected payment")
        };
        assert!(state.permanents.get(strong).unwrap().status().tapped);
        assert!(!state.permanents.get(weak).unwrap().status().tapped);
    }
    #[test]
    // CR 702.30a.
    fn req_dsl_014_echo_upkeep_boundary_and_reacquisition() {
        let (mut w, id) = world(0, 0);
        grant(
            &mut w,
            id,
            "ECHO",
            json!({"cost":{"cost":"PAY_MANA","mana":"{1}"}}),
        );
        w.game.set_active_player(Some(P1)).expect("active");
        let upkeep = fineprint_dsl::ability::StepId::Upkeep;
        w.phase_triggers(upkeep);
        assert_eq!(w.play.waiting.len(), 1);
        assert_eq!(
            w.play.waiting[0].0.bindings.get("$echoController"),
            Some(&EventField::Player(P1))
        );
        w.play.waiting.clear();
        w.control_history(id, P1);
        w.phase_triggers(upkeep);
        assert!(w.play.waiting.is_empty());
        w.control_history(id, P2);
        w.control_history(id, P1);
        w.phase_triggers(upkeep);
        assert_eq!(w.play.waiting.len(), 1);
    }
    #[test]
    // CR 702.62a.
    fn req_dsl_014_suspend_haste_expires_on_first_loss() {
        let (mut w, id) = world(0, 0);
        w.grant_suspend_haste(id, P1).expect("haste");
        assert!(w.has_live_haste(id));
        w.control_history(id, P1);
        assert!(w.has_live_haste(id));
        w.control_history(id, P2);
        w.control_history(id, P1);
        assert!(!w.has_live_haste(id));
    }
    #[test]
    // CR 702.76a, 702.173a.
    fn req_dsl_014_prowl_freerunning_lki_and_reset() {
        let (mut w, id) = world(0, 1);
        let spell = w.zones.contents(ZoneId::Hand(P1))[0];
        for obj in [id, spell] {
            let card = w.zones.object(obj).expect("card").card;
            let f = &mut Arc::make_mut(&mut w.defs)
                .get_mut(&card)
                .expect("def")
                .faces[0];
            f.card_types = vec!["Creature".into()];
            f.subtypes = vec!["Assassin".into()];
        }
        let cost = json!({"cost":"PAY_MANA","mana":"{1}"});
        grant(&mut w, spell, "PROWL", json!({"cost":cost}));
        grant(&mut w, spell, "FREERUNNING", json!({"cost":[cost]}));
        damage(&mut w, id, DamageTarget::Player(P2), false);
        assert!(w.cost_rules(spell, 0).is_empty());
        damage(&mut w, id, DamageTarget::Player(P2), true);
        w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .expect("dead");
        assert_eq!(w.play.grave_count, 1);
        assert_eq!(w.cost_rules(spell, 0).len(), 2);
        // The entered object's history distinguishes the announced
        // payment from every other available alternative (CR 400.7d).
        for mode in ["PROWL", "FREERUNNING"] {
            let req = CastRequest {
                caster: P1,
                object: spell,
                kind: CastKind::Spell {
                    face_index: 0,
                    cast_mode: mode.into(),
                },
            };
            let mut proposal = crate::casting::Proposal::default();
            proposal.costs.alternative = Some(0);
            let (alt, additional) = w.chosen_costs(&req, &proposal);
            assert_eq!(alt.as_deref(), Some(mode));
            let mut history = crate::memory::SpellHistory::default();
            crate::keywords::record_spell_history(&mut history, alt.as_deref(), &additional);
            assert_eq!(
                crate::keywords::paid_times(&history, "prowl"),
                u64::from(mode == "PROWL")
            );
            assert_eq!(
                crate::keywords::paid_times(&history, "freerunning"),
                u64::from(mode == "FREERUNNING")
            );
        }
        w.begin_turn(P2).expect("next turn");
        assert!(w.cost_rules(spell, 0).is_empty());
        assert_eq!(w.play.grave_count, 0);
    }
    #[test]
    // CR 702.173a.
    fn req_dsl_014_leader_enables_freerunning_without_assassin() {
        let (mut w, id) = world(0, 0);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Artifact".into(), "Creature".into()];
        face.subtypes = vec!["Equipment".into(), "Warrior".into()];
        w.play.command.leaders.insert(card, P2);
        damage(&mut w, id, DamageTarget::Player(P2), true);
        assert!(w.play.freerunning.contains(&P1));
        assert!(!w.play.freerunning.contains(&P2));
        assert!(w.play.prowl[&P1].contains("Warrior"));
        assert!(!w.play.prowl[&P1].contains("Equipment"));
    }

    #[test]
    // CR 702.187b.
    fn req_dsl_014_mayhem_bound_to_discarded_incarnation() {
        let (mut w, _) = world(0, 1);
        let card = w.zones.contents(ZoneId::Hand(P1))[0];
        grant(
            &mut w,
            card,
            "MAYHEM",
            json!({"cost":{"cost":"PAY_MANA","mana":"{1}"}}),
        );
        let grave = w
            .move_card(card, ZoneKind::Graveyard, None, ZoneChangeCause::Discard)
            .expect("discard");
        assert_eq!(w.cost_rules(grave, 0).len(), 1);
        let exile = w
            .move_card(grave, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .expect("exile");
        let returned = w
            .move_card(exile, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .expect("return");
        assert!(w.cost_rules(returned, 0).is_empty());
    }
    #[test]
    // CR 608.2h, 702.164b, 702.15b, 702.90b, 702.80a.
    fn req_dsl_014_damage_keywords_use_lki_once() {
        let (mut w, id) = world(0, 0);
        grant(&mut w, id, "TOXIC", json!({"n":3}));
        grant(&mut w, id, "LIFELINK", json!(null));
        damage(&mut w, id, DamageTarget::Player(P2), true);
        assert_eq!(w.game.player(P2).expect("player").life(), 18);
        assert_eq!(w.game.player(P2).expect("player").counter("poison"), 3);
        grant(&mut w, id, "INFECT", json!(null));
        grant(&mut w, id, "WITHER", json!(null));
        damage(&mut w, id, DamageTarget::Object(id), false);
        assert_eq!(w.events.markers().counter(id, "-1/-1"), 2);
        assert_eq!(w.events.markers().damage(id), 0);
        w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .expect("death");
        damage(&mut w, id, DamageTarget::Player(P2), false);
        assert_eq!(w.game.player(P2).expect("player").counter("poison"), 5);
        assert_eq!(w.game.player(P2).expect("player").life(), 18);
        assert_eq!(w.game.player(P1).expect("player").life(), 26);
    }
    #[test]
    // CR 702.73a, 702.114a.
    fn req_layer_001_cdas_apply_in_multiple_zones() {
        let (mut w, id) = world(0, 0);
        for k in ["CHANGELING", "DEVOID"] {
            grant(&mut w, id, k, json!(null));
        }
        let hand = w
            .move_card(id, ZoneKind::Hand, None, ZoneChangeCause::Other)
            .expect("bounce");
        for o in [w.lki(id), w.object(hand)] {
            let c = o.expect("view").characteristics;
            assert!(c.subtypes.contains("Time Keeper") && c.subtypes.contains("Elf"));
            assert_eq!(c.colors, fineprint_dsl::card::ColorBitmask::NONE);
        }
    }
    /// REQ-LAYER-005, REQ-EVENT-002. CR 113.7a, 702.85.
    /// Both grants fire at casting. Removing the grant does not
    /// cancel waiting triggers or make later spells inherit them.
    #[test]
    fn req_layer_005_stack_grants_preserve_cast_origin_and_multiplicity() {
        let (mut w, source) = world(0, 2);
        let card = w.zones.object(source).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities = serde_json::from_value(json!([{
            "kind":"STATIC","abilityId":"stack.grants",
            "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"GRANT_CAST_TRIGGER",
                "players":{"ref":"CONTROLLER"},"spells":{"zones":["STACK"],"pred":"IS_CREATURE"},
                "castOrigin":"HAND","count":2,"keyword":"CASCADE"}]
        }]))
        .unwrap();
        let ids = w.zones.contents(ZoneId::Hand(P1));
        for &id in &ids {
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec!["Creature".into()];
            face.abilities.clear();
        }
        w.rebuild_statics().unwrap();
        let mut other = w.clone();
        let exiled = other
            .move_card(ids[0], ZoneKind::Exile, None, ZoneChangeCause::Exile)
            .unwrap();
        let from_exile = other
            .move_card(exiled, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
            .unwrap();
        other.queue_cast_triggers(P1, from_exile);
        assert!(other.play.waiting.is_empty());
        let first = w
            .move_card(ids[0], ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
            .unwrap();
        w.queue_cast_triggers(P1, first);
        assert_eq!(w.play.waiting.len(), 2);
        assert_ne!(
            w.play.waiting[0].1.base.ability_id,
            w.play.waiting[1].1.base.ability_id
        );
        w.move_card(source, ZoneKind::Exile, None, ZoneChangeCause::Exile)
            .unwrap();
        let second = w
            .move_card(ids[1], ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
            .unwrap();
        w.queue_cast_triggers(P1, second);
        assert_eq!(w.play.waiting.len(), 2);
        assert!(w.play.waiting.iter().all(|(t, _)| t.source == Some(first)));
        let mut choices = ChoiceContext::auto_default();
        w.stack_waiting(&[P1, P2], &mut choices).unwrap();
        assert_eq!(w.play.stack.len(), 2);
        for _ in 0..2 {
            let trigger = w.play.stack.pop().unwrap();
            assert!(
                w.resolve_keyword_instruction(&mut choices, &trigger, 0)
                    .unwrap()
            );
        }
    }

    #[test]
    // CR 702.40a, 702.85a. Even a structurally identical printed script
    // must keep its own instructions rather than inherit a keyword operation.
    fn req_dsl_014_printed_cast_scripts_keep_interpreter_dispatch() {
        for keyword in ["STORM", "CASCADE"] {
            let (mut w, id) = world(0, 0);
            let AbilityAST::Keyword(k) = crate::layers::keyword_counter_ability(keyword) else {
                unreachable!()
            };
            let mut script = super::super::combat::ALL_KEYWORDS
                .expand(&k)
                .unwrap()
                .triggered()[0]
                .clone();
            script.base.functions_in = Some(vec![Zone::Stack]);
            let card = w.zones.object(id).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
                .abilities
                .push(AbilityAST::Triggered(script));
            let spell = w
                .move_card(id, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                .unwrap();
            w.queue_cast_triggers(P1, spell);
            with_choices(w, |w, c| {
                w.stack_waiting(&[P1, P2], c).unwrap();
                let trigger = w.play.stack.pop().unwrap();
                assert!(!w.resolve_keyword_instruction(c, &trigger, 0).unwrap());
            });
        }
    }

    #[test]
    // CR 702.40a, 707.10.
    fn req_dsl_014_storm_captures_count_and_copy_ceases() {
        let (mut w, id) = world(0, 0);
        grant(&mut w, id, "STORM", json!(null));
        let spell = w
            .move_card(id, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
            .expect("cast");
        let kind = EntryKind::Spell(super::super::resolve::spell_facts(
            w.face(spell).expect("face"),
        ));
        w.play.stack.push(StackEntry {
            id: spell,
            controller: P1,
            owner: P1,
            source: None,
            kind,
            targets: vec![],
            has_intervening_if: false,
            instructions: vec![],
        });
        let view = w.object(spell).expect("spell");
        w.play.cast.extend([(P2, view.clone()), (P1, view.clone())]);
        w.queue_cast_triggers(P1, spell);
        w.play.cast.push((P2, view));
        // CR 113.7a, 608.2h. Capture the last choices at departure, not
        // the proposal as it looked when the keyword originally triggered.
        with_choices(w.clone(), |w, c| {
            w.stack_waiting(&[P1, P2], c).unwrap();
            w.play.proposals.entry(spell).or_default().costs.x = Some(4);
            crate::effects::EffectHost::emit(
                w,
                c,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object: spell,
                    request: MoveRequest::new(ZoneKind::Graveyard),
                    cause: ZoneChangeCause::CounterSpell,
                }]),
            )
            .unwrap();
            assert!(w.stack_object(spell).is_none());
            assert_eq!(w.play.stack.len(), 1);
            w.resolve_top(c).unwrap();
            let copy = w.play.stack.last().unwrap();
            assert!(matches!(&copy.kind,EntryKind::Spell(facts) if facts.is_copy));
            assert_eq!(w.play.proposals[&copy.id].costs.x, Some(4));
            assert!(w.play.hooks.storm.is_empty());
            assert_eq!(w.play.cast.len(), 3);
        });
        with_choices(w, |w, c| {
            w.stack_waiting(&[P1, P2], c).expect("place");
            assert_eq!(w.play.stack.len(), 2);
            let trigger = w.play.stack.pop().expect("storm");
            assert!(
                w.resolve_keyword_instruction(c, &trigger, 0)
                    .expect("repeat")
            );
            assert_eq!(w.play.cast.len(), 3);
            assert_eq!(w.play.stack.len(), 2);
            let copy = w.play.stack.pop().expect("copy").id;
            assert_ne!(copy, spell);
            let grave = w
                .move_card(
                    copy,
                    ZoneKind::Graveyard,
                    None,
                    ZoneChangeCause::CounterSpell,
                )
                .expect("counter");
            w.sba_pass(c).expect("SBA");
            assert!(w.zones.object(grave).is_none());
            assert!(w.zones.object(spell).is_some());
        });
    }
    #[test]
    // CR 702.79a, 702.93a.
    fn req_dsl_014_persist_and_undying_follow_only_the_dead_card() {
        for (kw, kind) in [("PERSIST", "-1/-1"), ("UNDYING", "+1/+1")] {
            let (mut w, id) = world(0, 0);
            grant(&mut w, id, kw, json!(null));
            w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Destroy)
                .expect("die");
            with_choices(w, |w, c| {
                w.stack_waiting(&[P1, P2], c).expect("place");
                let trigger = w.play.stack.pop().expect("return");
                assert!(w.trigger_condition(&trigger));
                assert!(
                    w.resolve_keyword_instruction(c, &trigger, 0)
                        .expect("return")
                );
                let back = w.permanents.ids()[0];
                assert_eq!(w.events.markers().counter(back, kind), 1);
                w.move_card(back, ZoneKind::Graveyard, None, ZoneChangeCause::Destroy)
                    .expect("die again");
                assert!(w.play.waiting.is_empty());
            });
        }
    }
    #[test]
    // CR 702.79a, 702.93a.
    fn req_event_001_redirected_persist_and_undying_never_receive_counters() {
        use crate::replacement::{
            Action, BusEventKind, EventMatcher, Modification, ReplacementEffect,
        };
        for (keyword, kind) in [("PERSIST", "-1/-1"), ("UNDYING", "+1/+1")] {
            let (mut w, id) = world(0, 0);
            grant(&mut w, id, keyword, json!(null));
            let card = w.zones.object(id).unwrap().card;
            w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Destroy)
                .unwrap();
            let mut matcher = EventMatcher::new(BusEventKind::ZoneChange);
            matcher.from = Some(ZoneKind::Graveyard);
            matcher.to = Some(ZoneKind::Battlefield);
            w.replacements
                .add(ReplacementEffect::new(
                    w.game.issue_effect_id().unwrap(),
                    matcher,
                    Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
                ))
                .unwrap();
            with_choices(w, |w, c| {
                w.stack_waiting(&[P1, P2], c).unwrap();
                let trigger = w.play.stack.pop().unwrap();
                assert!(w.resolve_keyword_instruction(c, &trigger, 0).unwrap());
                let new = w.zones.object_of_card(card).unwrap();
                assert_eq!(w.zones.object(new).unwrap().zone, ZoneId::Exile);
                assert_eq!(w.events.markers().counter(new, kind), 0);
            });
        }
    }
    #[test]
    // CR 702.41a, 702.43a.
    fn req_dsl_014_affinity_and_modular_in_the_stack_zone() {
        let (mut w, _) = world(0, 1);
        let id = w.zones.contents(ZoneId::Hand(P1))[0];
        grant(
            &mut w,
            id,
            "AFFINITY",
            json!({"quality":{"pred":"IS_CREATURE"}}),
        );
        grant(&mut w, id, "MODULAR", json!({"n":3}));
        let req = CastRequest {
            caster: P1,
            object: id,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        let stack = w
            .move_card(id, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
            .expect("cast");
        let stages = w.spell_stages(&req, stack);
        assert_eq!(stages.reductions.len(), 1);
        assert_eq!(
            stages.reductions[0].modification.cost,
            Some(vec![fineprint_dsl::ability::CostAST::PayMana {
                mana: fineprint_dsl::mana::ManaCostDSL::parse("{1}").expect("one")
            }])
        );
        with_choices(w, |w, c| {
            let plan = w.plan_entry(c, stack, P1).expect("plan");
            let new = w
                .move_card(
                    stack,
                    ZoneKind::Battlefield,
                    Some(P1),
                    ZoneChangeCause::Other,
                )
                .expect("enters");
            w.complete_entry(c, new, plan).expect("enter");
            assert_eq!(w.events.markers().counter(new, "+1/+1"), 3);
            w.move_card(new, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .expect("dies");
            assert_eq!(
                w.lki.get(new).expect("lki").counters().get("+1/+1"),
                Some(&3)
            );
        });
    }
    /// REQ-DSL-014, REQ-ING-009. CR 702.62b, 608.2b. Losing
    /// the last time counter ends eligibility before the cast trigger resolves.
    #[test]
    fn req_dsl_014_suspended_targets_need_exile_keyword_and_time() {
        use crate::choice::ChoiceTarget::Object;
        let (mut w, permanent) = world(0, 2);
        let cards = w.zones.contents(ZoneId::Hand(P1));
        grant(
            &mut w,
            cards[0],
            "SUSPEND",
            json!({"n":2,"cost":{"cost":"PAY_MANA","mana":"{4}"}}),
        );
        let exiled = w
            .move_card(cards[0], ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
        let other = w
            .move_card(cards[1], ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
        let slot = serde_json::from_value(json!({"slot":0,"min":1,"max":1,
        "selector":{"zones":["BATTLEFIELD","EXILE"],"op":"OR","conditions":[
            {"pred":"IS_PERMANENT"},
            {"op":"AND","conditions":[{"op":"NOT","condition":{"pred":"IS_PERMANENT"}},
                {"pred":"HAS_KEYWORD","keyword":"SUSPEND"},{"pred":"HAS_COUNTER","kind":"time"}]}
        ]}}))
        .unwrap();
        let ctx = w.linked_context(P1, permanent);
        let visible = |world: &World| world.raw_candidates(&ctx, &slot);
        assert!(visible(&w).contains(&Object(permanent)));
        assert!(!visible(&w).contains(&Object(exiled)));
        for id in [exiled, other] {
            w.execute_one(GameEvent::AddCounters {
                target: CounterTarget::Object(id),
                kind: "time".into(),
                amount: 1,
            })
            .unwrap();
        }
        assert!(visible(&w).contains(&Object(exiled)));
        assert!(!visible(&w).contains(&Object(other)));
        let remove = serde_json::from_value(json!({
            "op":"REMOVE_COUNTERS","objects":{"ref":"SELF"},"kind":"time","count":{"LITERAL":4}
        }))
        .unwrap();
        w.instruction(
            &mut crate::choice::ChoiceContext::auto_default(),
            &w.linked_context(P1, exiled),
            &remove,
        )
        .unwrap();
        assert!(!visible(&w).contains(&Object(exiled)));
        assert_eq!(w.play.waiting.len(), 1);
        assert_eq!(w.play.waiting[0].0.source, Some(exiled));
    }

    #[test]
    // CR 702.62a.
    fn req_dsl_014_suspend_functions_only_in_exile() {
        let (mut w, permanent) = world(0, 1);
        w.game.set_active_player(Some(P1)).expect("active");
        let hand = w.zones.contents(ZoneId::Hand(P1))[0];
        for object in [hand, permanent] {
            grant(
                &mut w,
                object,
                "SUSPEND",
                json!({"n":1,"cost":{"cost":"PAY_MANA","mana":"{2}"}}),
            );
        }
        let exile = w
            .move_card(hand, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .expect("suspend");
        for object in [permanent, exile] {
            w.execute_one(GameEvent::AddCounters {
                target: CounterTarget::Object(object),
                kind: "time".into(),
                amount: 1,
            })
            .expect("time");
        }
        w.phase_triggers(fineprint_dsl::ability::StepId::Upkeep);
        assert_eq!(w.play.waiting.len(), 1);
        assert_eq!(w.play.waiting[0].0.source, Some(exile));
        w.play.waiting.clear();
        for object in [permanent, exile] {
            w.execute_one(GameEvent::RemoveCounters {
                target: CounterTarget::Object(object),
                kind: "time".into(),
                amount: 1,
            })
            .expect("time");
        }
        assert_eq!(w.play.waiting.len(), 1);
        assert_eq!(w.play.waiting[0].0.source, Some(exile));
        assert!(matches!(
            w.play.waiting[0]
                .0
                .snapshot
                .as_ref()
                .expect("snapshot")
                .effect
                .as_slice(),
            [Instruction::CastFrom {
                without_paying: Some(true),
                ..
            }]
        ));
    }

    #[test]
    // CR 702.104a, 702.136a.
    fn req_dsl_014_entry_remembers_tribute_opponent_and_independent_riot_choices() {
        use crate::choice::{ChoiceSession, Status};
        for (keyword, params, chooser, n) in [
            ("TRIBUTE", json!({"n":2}), P2, 2),
            ("RIOT", json!(null), P1, 1),
        ] {
            for accept in [false, true] {
                let (mut w, _) = world(0, 1);
                let id = w.zones.contents(ZoneId::Hand(P1))[0];
                grant(&mut w, id, keyword, params.clone());
                let mut session =
                    ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                        let plan = w.plan_entry(c, id, P1)?;
                        let new = w.move_card(
                            id,
                            ZoneKind::Battlefield,
                            Some(P1),
                            ZoneChangeCause::Other,
                        )?;
                        w.complete_entry(c, new, plan)?;
                        Ok::<ObjectId, Interrupt>(new)
                    })
                    .expect("session");
                let request = session.pending().expect("entry decision");
                assert_eq!(request.chooser, chooser);
                session
                    .submit(
                        request.request_id,
                        if accept {
                            ChoiceResponse::Yes
                        } else {
                            ChoiceResponse::No
                        },
                    )
                    .expect("decide");
                let Status::Done { state, output } = session.status() else {
                    panic!("entry")
                };
                assert_eq!(
                    state.events.markers().counter(*output, "+1/+1"),
                    if accept { n } else { 0 }
                );
                let memory = state.memories.get(*output).expect("remember decision");
                if chooser == P2 {
                    assert_eq!(
                        memory.choice("tribute.paid"),
                        Some(&crate::memory::ChoiceValue::Number(i64::from(accept)))
                    );
                } else {
                    assert_eq!(
                        state
                            .combat_object(*output)
                            .expect("entrant")
                            .characteristics
                            .abilities
                            .iter()
                            .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword=="HASTE")),
                        !accept
                    );
                }
            }
        }
    }

    #[test]
    // CR 702.82a, 702.38a.
    fn req_dsl_014_entry_devour_and_amplify_resolve_controller_choices() {
        use crate::choice::{ChoiceSession, Status};
        for (keyword, key, sacrifice) in [
            ("DEVOUR", "devour.devoured", true),
            ("AMPLIFY", "amplify.revealed", false),
        ] {
            let (mut w, source) = world(0, 3);
            let hand = w.zones.contents(ZoneId::Hand(P1));
            let id = hand[0];
            for &card in &hand[..2] {
                let key = w.zones.object(card).expect("object").card;
                Arc::make_mut(&mut w.defs).get_mut(&key).expect("def").faces[0]
                    .subtypes
                    .push("Bear".into());
            }
            grant(&mut w, id, keyword, json!({"n":2}));
            let stack = w
                .move_card(id, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                .expect("cast");
            let mut session =
                ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                    let plan = w.plan_entry(c, stack, P1)?;
                    let new = w.move_card(
                        stack,
                        ZoneKind::Battlefield,
                        Some(P1),
                        ZoneChangeCause::Other,
                    )?;
                    w.complete_entry(c, new, plan)?;
                    Ok::<ObjectId, Interrupt>(new)
                })
                .expect("session");
            let request = session.pending().expect("entry choice");
            session
                .submit(
                    request.request_id,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: vec![if sacrifice { source } else { hand[1] }],
                    },
                )
                .expect("choose");
            let Status::Done { state, .. } = session.status() else {
                panic!("entry")
            };
            let new = state
                .zones
                .contents(ZoneId::Battlefield)
                .into_iter()
                .find(|&o| o != source)
                .expect("entrant");
            assert_eq!(state.events.markers().counter(new, "+1/+1"), 2);
            assert_eq!(state.zones.object(source).is_none(), sacrifice);
            assert_eq!(
                state.memories.get(new).and_then(|m| m.choice(key)),
                Some(&crate::memory::ChoiceValue::Number(1))
            );
        }
    }

    #[test]
    // CR 702.63a.
    fn req_dsl_014_entry_time_counters_trigger_only_on_the_last_removal() {
        let (mut w, _) = world(0, 1);
        let id = w.zones.contents(ZoneId::Hand(P1))[0];
        grant(&mut w, id, "VANISHING", json!({"n":2}));
        with_choices(w, |w, c| {
            let plan = w.plan_entry(c, id, P1).expect("plan");
            let new = w
                .move_card(id, ZoneKind::Battlefield, Some(P1), ZoneChangeCause::Other)
                .expect("enters");
            w.complete_entry(c, new, plan).expect("entry");
            assert_eq!(w.events.markers().counter(new, "time"), 2);
            for expected in [0, 1, 1] {
                w.execute_one(GameEvent::RemoveCounters {
                    target: CounterTarget::Object(new),
                    kind: "time".into(),
                    amount: 1,
                })
                .expect("remove");
                assert_eq!(w.play.waiting.len(), expected);
            }
        });
    }

    #[test]
    // CR 702.54a, 702.44a.
    fn req_dsl_014_entry_history_checks_opponent_damage_and_colors_spent() {
        for (keyword, player, expected) in [
            ("BLOODTHIRST", P1, 0),
            ("BLOODTHIRST", P2, 3),
            ("SUNBURST", P1, 2),
        ] {
            let (mut w, source) = world(0, 1);
            let id = w.zones.contents(ZoneId::Hand(P1))[0];
            let params = match keyword {
                "BLOODTHIRST" => json!({"n":3}),
                _ => json!(null),
            };
            grant(&mut w, id, keyword, params);
            damage(&mut w, source, DamageTarget::Player(player), false);
            let stack = w
                .move_card(id, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                .expect("cast");
            let mut h = crate::memory::SpellHistory::default();
            for (color, label) in [
                ("green", "land"),
                ("green", "artifact"),
                ("blue", "land"),
                ("colorless", "land"),
            ] {
                h.mana_spent.insert((color.into(), label.into()), 1);
            }
            w.record_cast(P1, stack, h);
            with_choices(w, |w, c| {
                let plan = w.plan_entry(c, stack, P1).expect("plan");
                let new = w
                    .move_card(
                        stack,
                        ZoneKind::Battlefield,
                        Some(P1),
                        ZoneChangeCause::Other,
                    )
                    .expect("enters");
                w.complete_entry(c, new, plan).expect("entry");
                assert_eq!(
                    w.events.markers().counter(new, "+1/+1"),
                    expected,
                    "{keyword} {player:?}"
                );
            });
        }
    }

    #[test]
    // CR 702.191a.
    fn req_dsl_014_increment_reads_actual_spending() {
        for amount in [2, 3] {
            let (mut w, creature) = world(0, 1);
            grant(&mut w, creature, "INCREMENT", json!(null));
            let id = w.zones.contents(ZoneId::Hand(P1))[0];
            let stack = w
                .move_card(id, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                .expect("cast");
            let mut h = crate::memory::SpellHistory::default();
            h.mana_spent.insert(("G".into(), "land".into()), amount);
            w.record_cast(P1, stack, h);
            w.queue_cast_triggers(P1, stack);
            assert_eq!(w.play.waiting.len(), usize::from(amount > 2));
            w.move_card(
                stack,
                ZoneKind::Graveyard,
                None,
                ZoneChangeCause::CounterSpell,
            )
            .expect("counter");
            assert_eq!(w.mana_spent_to_cast(stack, None), amount);
        }
    }
    #[test]
    // CR 702.85a.
    fn req_dsl_014_cascade_exiles_prefix_and_casts_without_mana() {
        let (mut w, source) = world(3, 0);
        let library = w.zones.contents(ZoneId::Library(P1));
        let card = w.zones.object(library[1]).expect("hit").card;
        Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .expect("definition")
            .faces[0]
            .mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{1}").expect("cost"));
        let mut run = ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.cascade(c, P1, source)
        })
        .expect("cascade");
        let request = run.pending().expect("cast or decline").request_id;
        run.submit(request, ChoiceResponse::Yes).expect("accept");
        let Status::Done { state, .. } = run.status() else {
            panic!("unexpected subsequent choice")
        };
        assert_eq!(state.play.cast.len(), 1);
        assert_eq!(state.zones.contents(ZoneId::Library(P1))[0], library[2]);
        assert_eq!(state.zones.contents(ZoneId::Library(P1)).len(), 2);
        assert!(state.zones.contents(ZoneId::Exile).is_empty());
    }

    #[test]
    // CR 702.85a, 614.6. A skipped exile cannot authorize casting.
    fn req_event_001_cascade_skipped_exile_leaves_library_intact() {
        use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
        let (mut w, source) = world(1, 0);
        let library = w.zones.contents(ZoneId::Library(P1));
        let card = w.zones.object(library[0]).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].mana_cost =
            Some(fineprint_dsl::mana::ManaCostDSL::parse("{1}").unwrap());
        let mut matcher = EventMatcher::new(BusEventKind::ZoneChange);
        matcher.from = Some(ZoneKind::Library);
        matcher.to = Some(ZoneKind::Exile);
        w.replacements
            .add(ReplacementEffect::new(
                w.game.issue_effect_id().unwrap(),
                matcher,
                Action::Skip,
            ))
            .unwrap();
        with_choices(w, |w, c| {
            w.cascade(c, P1, source).unwrap();
            assert_eq!(w.zones.contents(ZoneId::Library(P1)), library);
        });
    }

    #[test]
    // CR 702.85a, 712.8c. Declining the front face must not offer the expensive back.
    fn req_dsl_014_cascade_offers_only_qualifying_spell_faces() {
        let (mut w, source) = world(1, 0);
        let id = w.library(P1)[0];
        let card = w.zones.object(id).unwrap().card;
        let d = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
        d.layout = fineprint_dsl::card::LayoutBehavior::DfcModal;
        let mut back = d.faces[0].clone();
        back.face_kind = fineprint_dsl::card::FaceKind::Back;
        back.name = "test.back".into();
        d.faces[0].mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{1}").unwrap());
        back.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{5}").unwrap());
        d.faces.push(back);
        let mut run = ChoiceSession::start(w, move |w, c| w.cascade(c, P1, source)).unwrap();
        let request = run.pending().unwrap().request_id;
        run.submit(request, ChoiceResponse::No).unwrap();
        assert!(matches!(run.status(), Status::Done { .. }));
    }

    #[test]
    // CR 702.85b, 734.1. A failed payment retires only that permission.
    fn req_dsl_014_cascade_reversed_action_preserves_other_offers() {
        let (mut w, source) = world(2, 0);
        for id in w.zones.contents(ZoneId::Library(P1)) {
            let card = w.zones.object(id).unwrap().card;
            let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            f.abilities.push(serde_json::from_value(json!({
                "kind":"STATIC","abilityId":"cast.window","effects":[
                    {"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","from":["EXILE"],"asYouCascade":true}
                ]
            })).unwrap());
        }
        let mut run = ChoiceSession::start(w, move |w, c| w.cascade(c, P1, source)).unwrap();
        let first = run.pending().unwrap();
        let ChoicePayload::PriorityAction { actions, .. } = &first.payload else {
            panic!("expected permission")
        };
        assert_eq!(actions.len(), 2);
        let second = actions[1].clone();
        let request = first.request_id;
        let answer = actions[0].clone();
        run.submit(request, answer).unwrap();
        for _ in 0..8 {
            let next = run.pending().unwrap();
            if let ChoicePayload::PriorityAction { actions, .. } = &next.payload {
                assert_eq!(actions, &[second]);
                return;
            }
            let id = next.request_id;
            run.submit_default(id).unwrap();
        }
        panic!("missing second opportunity")
    }

    fn creatures() -> World {
        let (mut w, _) = world(4, 0);
        for def in Arc::make_mut(&mut w.defs).values_mut() {
            let f = &mut def.faces[0];
            f.card_types = vec!["Creature".into()];
            f.subtypes.clear();
            f.power = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(2));
            f.toughness = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(2));
            f.abilities.clear();
        }
        w
    }

    fn enter(w: &mut World, p: PlayerId, keyword: &str) -> ObjectId {
        let id = w.zones.contents(ZoneId::Library(p))[0];
        grant(w, id, keyword, json!(null));
        w.move_card(id, ZoneKind::Battlefield, Some(p), ZoneChangeCause::Other)
            .unwrap()
    }

    #[test]
    fn req_event_002_exploit_sacrifice_only() {
        let (mut w, other) = world(1, 0);
        let card = w.library(P1)[0];
        grant(&mut w, card, "EXPLOIT", json!(null));
        let key = w.zones.object(card).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0].abilities.push(
            serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":"exploited","effect":[],
                "trigger":{"mode":"EVENT","event":{"kind":"SACRIFICED","subject":{"pred":"IS_CREATURE"},
                    "filters":{"exploitSource":{"pred":"SAME_AS","ref":"SELF"}}}}})).unwrap());
        let source = w
            .move_card(
                card,
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        let mut unrelated = w.clone();
        unrelated
            .move_card(other, ZoneKind::Graveyard, None, ZoneChangeCause::Sacrifice)
            .unwrap();
        assert_eq!(unrelated.play.waiting.len(), 1);
        for victim in [None, Some(other), Some(source)] {
            let mut session = ChoiceSession::start(w.clone(), |w, c| {
                w.stack_waiting(&[P1, P2], c)?;
                w.resolve_top(c)
            })
            .unwrap();
            let q = session.pending().unwrap();
            session
                .submit(
                    q.request_id,
                    if victim.is_some() {
                        ChoiceResponse::Yes
                    } else {
                        ChoiceResponse::No
                    },
                )
                .unwrap();
            if let Some(victim) = victim {
                let q = session.pending().unwrap();
                session
                    .submit(
                        q.request_id,
                        ChoiceResponse::SubmitObjectSelection {
                            objects: vec![victim],
                        },
                    )
                    .unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("resolution")
            };
            assert_eq!(state.play.waiting.len(), usize::from(victim.is_some()));
            if victim.is_some() {
                assert_eq!(state.play.waiting[0].0.ability_id, "exploited");
            }
        }
    }

    #[test]
    fn req_event_002_tribute_choice_survives_departure() {
        for pay in [false, true] {
            let (mut w, _) = world(1, 0);
            let card = w.library(P1)[0];
            grant(&mut w, card, "TRIBUTE", json!({"n":2}));
            let key = w.zones.object(card).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0].abilities.push(
                serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":"tribute","effect":[],
                    "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
                    "interveningIf":{"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"tribute.paid"},"rhs":{"LITERAL":i64::from(pay)}}})).unwrap());
            let mut session =
                ChoiceSession::start(w, move |w, c| w.put_onto_battlefield(c, P1, card)).unwrap();
            let q = session.pending().unwrap();
            session
                .submit(
                    q.request_id,
                    if pay {
                        ChoiceResponse::Yes
                    } else {
                        ChoiceResponse::No
                    },
                )
                .unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("tribute")
            };
            let mut w = state.clone();
            let source = w.zones.object_of_card(key).unwrap();
            let entry = StackEntry {
                id: ObjectId::new(921),
                controller: P1,
                owner: P1,
                source: Some(source),
                kind: EntryKind::Triggered(w.play.waiting.pop().unwrap().0),
                targets: vec![],
                has_intervening_if: true,
                instructions: vec![],
            };
            assert!(w.trigger_condition(&entry));
            w.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            assert!(w.trigger_condition(&entry));
        }
    }

    fn resolve_pair(w: World, p: PlayerId, answers: Vec<ChoiceResponse>) -> World {
        let mut session = ChoiceSession::start(w, |w, c| {
            w.stack_waiting(&[P1, P2], c)?;
            assert_eq!(w.play.stack.len(), 1);
            assert!(w.play.stack[0].targets.is_empty());
            w.resolve_top(c)
        })
        .unwrap();
        for answer in answers {
            let q = session.pending().unwrap();
            assert_eq!(q.chooser, p);
            assert!(!q.hidden);
            if matches!(answer, ChoiceResponse::SubmitObjectSelection { .. }) {
                let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload else {
                    panic!("expected partner choice");
                };
                assert_eq!(candidates.len(), 2);
            } else {
                assert_eq!(q.choice_type, ChoiceType::ChooseOptionalTrigger);
            }
            session.submit(q.request_id, answer).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected additional choice");
        };
        state.clone()
    }

    // REQ-DSL-014, CR 702.95a–d. Both controllers choose on resolution,
    // including a shrouded partner. A decline has no effect.
    #[test]
    fn req_dsl_014_soulbond_self_entry_optional_and_untargeted() {
        for p in [P1, P2] {
            let mut w = creatures();
            if p == P2 {
                enter(&mut w, p, "FLYING");
            }
            let partner = enter(&mut w, p, "SHROUD");
            let source = enter(&mut w, p, "SOULBOND");
            assert_eq!(w.play.waiting.len(), 1);
            let declined = resolve_pair(w.clone(), p, vec![ChoiceResponse::No]);
            assert_eq!(declined.paired_with(source), None);
            let w = resolve_pair(
                w,
                p,
                vec![
                    ChoiceResponse::Yes,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: vec![partner],
                    },
                ],
            );
            for (a, b) in [(source, partner), (partner, source)] {
                assert_eq!(w.paired_with(a), Some(b));
                assert!(w.object(a).unwrap().designations.contains("PAIRED"));
                let mut ctx = environment::context(p, a);
                w.install_links(&mut ctx);
                assert_eq!(ctx.linked["PAIRED"], [crate::interp::Referent::Object(b)]);
            }
        }
    }

    // REQ-DSL-014, CR 603.4, 702.95a–e. The other-entry ability cannot
    // substitute another partner or survive a competing pair.
    #[test]
    fn req_dsl_014_soulbond_specific_entry_and_blink() {
        let mut w = creatures();
        let source = enter(&mut w, P2, "SOULBOND");
        assert!(w.play.waiting.is_empty());
        let first = enter(&mut w, P2, "SHROUD");
        let mut w = resolve_pair(w, P2, vec![ChoiceResponse::No]);
        let other = enter(&mut w, P2, "FLYING");
        let mut gone = w.clone();
        gone.move_card(other, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
        let gone = resolve_pair(gone, P2, vec![]);
        assert_eq!(gone.paired_with(first), None);
        let mut w = resolve_pair(w, P2, vec![ChoiceResponse::Yes]);
        assert_eq!(w.paired_with(source), Some(other));
        enter(&mut w, P2, "SHROUD");
        assert!(w.play.waiting.is_empty());
        let exile = w
            .move_card(other, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(!w.object(source).unwrap().designations.contains("PAIRED"));
        let back = w
            .move_card(
                exile,
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        assert_ne!(other, back);
        let w = resolve_pair(w, P2, vec![ChoiceResponse::Yes]);
        assert_eq!(w.paired_with(source), Some(back));
    }

    // REQ-DSL-014, CR 603.4, 603.6a, 702.95a. Both triggers are placed,
    // but only the first to resolve may make a pair.
    #[test]
    fn req_dsl_014_soulbond_simultaneous_entrants() {
        let mut w = creatures();
        let ids = w.zones.contents(ZoneId::Library(P2))[..2].to_vec();
        grant(&mut w, ids[0], "SOULBOND", json!(null));
        w.execute(
            ids.into_iter()
                .map(|object| GameEvent::ZoneChange {
                    object,
                    request: MoveRequest {
                        controller: Some(P2),
                        ..MoveRequest::new(ZoneKind::Battlefield)
                    },
                    cause: ZoneChangeCause::Other,
                })
                .collect(),
        )
        .unwrap();
        assert_eq!(w.play.waiting.len(), 2);
        let source = w.play.waiting[0].0.source.unwrap();
        let mut session = ChoiceSession::start(w, |w, c| {
            w.stack_waiting(&[P1, P2], c)?;
            assert_eq!(w.play.stack.len(), 2);
            w.resolve_top(c)?;
            w.resolve_top(c)
        })
        .unwrap();
        let q = session.pending().unwrap();
        assert_eq!(q.choice_type, ChoiceType::OrderSimultaneousTriggers);
        session
            .submit(q.request_id, q.default_on_timeout.clone())
            .unwrap();
        let q = session.pending().unwrap();
        assert_eq!(q.choice_type, ChoiceType::ChooseOptionalTrigger);
        session.submit(q.request_id, ChoiceResponse::Yes).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("the second condition should have failed");
        };
        assert!(state.paired_with(source).is_some());
    }

    // REQ-DSL-014, CR 113.7a, 702.95e, 702.26f. Losing the keyword
    // preserves the link. Control, type and phasing break it permanently.
    #[test]
    fn req_dsl_014_soulbond_duration_uses_original_controller() {
        use crate::effects::StateHost;
        use fineprint_dsl::effect::DurationAST;
        let mut w = creatures();
        let source = enter(&mut w, P2, "SOULBOND");
        let partner = enter(&mut w, P2, "SHROUD");
        let card = w.zones.object(source).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
            .abilities
            .clear();
        let mut w = resolve_pair(w, P2, vec![ChoiceResponse::Yes]);
        assert_eq!(w.paired_with(source), Some(partner));
        let mut phased = w.clone();
        phased.phase_out(partner, false).unwrap();
        phased.phasing_step(P2).unwrap();
        assert_eq!(phased.paired_with(source), None);
        let mut changed = w.clone();
        Arc::make_mut(&mut changed.defs)
            .get_mut(&card)
            .unwrap()
            .faces[0]
            .card_types
            .clear();
        changed.detect_events(&[]).unwrap();
        assert!(
            !changed
                .object(partner)
                .unwrap()
                .designations
                .contains("PAIRED")
        );
        w.play.hooks.current = Some(environment::context(P2, source));
        for p in [P1, P2] {
            w.change_control(
                &[(source, p), (partner, p)],
                &DurationAST::UntilEndOfTurn,
                Some(source),
            )
            .unwrap();
            for id in [partner, source] {
                assert!(!w.object(id).unwrap().designations.contains("PAIRED"));
            }
        }
    }
}
