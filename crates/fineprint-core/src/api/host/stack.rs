// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 707.10: copy announcement decisions and retain the ability source.
use super::*;
use crate::casting::*;
use crate::choice::ChoiceTarget;
use crate::resolve::{EntryKind, TargetRecord};

// CR 113.7a, 608.2h, 707.10. Only a resolving storm or epic trigger may use this source.
// Ordinary effects cannot target a spell that has already left the stack.
#[derive(Debug, Clone)]
pub(super) struct StormSnapshot {
    entry: crate::resolve::StackEntry,
    slots: Vec<fineprint_dsl::ability::TargetSlotAST>,
    proposal: Proposal,
    card: CardId,
    back: bool,
    mode: Option<String>,
    memory: Option<crate::memory::Memory>,
    awaken: Option<String>,
}

impl World {
    pub(super) fn has_storm_trigger(&self, source: ObjectId) -> bool {
        let refers = |t: &crate::triggers::PendingTrigger| {
            t.source == Some(source) && t.bindings.contains_key("$storm")
        };
        self.play
            .stack
            .iter()
            .any(|e| matches!(&e.kind,EntryKind::Triggered(t) if refers(t)))
            || self.play.waiting.iter().any(|(t, _)| refers(t))
    }

    pub(super) fn departing_storm(&self, id: ObjectId) -> Option<StormSnapshot> {
        if !self.has_storm_trigger(id) && !self.copied_later(id) {
            return None;
        }
        let record = self.zones.object(id)?;
        if record.face_down {
            return None;
        }
        Some(StormSnapshot {
            entry: self.play.stack.iter().find(|e| e.id == id)?.clone(),
            slots: self.play.slots.get(&id).cloned().unwrap_or_default(),
            proposal: self.play.proposals.get(&id).cloned().unwrap_or_default(),
            card: record.card,
            back: self.play.back_faces.contains(&id),
            mode: self.play.cost_layers.get(&id).map(|(mode, _)| mode.clone()),
            memory: self.memories.get(id).cloned(),
            awaken: self.play.awaken.get(&id).cloned(),
        })
    }

    fn storm_snapshot(&self, id: ObjectId) -> Option<&StormSnapshot> {
        self.play
            .hooks
            .active_storm
            .filter(|&source| source == id)
            .and_then(|_| self.play.hooks.storm.get(&id))
    }
    pub(super) fn copy_entry(&self, id: ObjectId) -> Option<&crate::resolve::StackEntry> {
        self.play
            .stack
            .iter()
            .find(|e| e.id == id)
            .or_else(|| self.storm_snapshot(id).map(|s| &s.entry))
    }
    fn copy_slots(&self, id: ObjectId) -> &[fineprint_dsl::ability::TargetSlotAST] {
        self.play
            .slots
            .get(&id)
            .or_else(|| self.storm_snapshot(id).map(|s| &s.slots))
            .map_or(&[], Vec::as_slice)
    }
    fn copy_proposal(&self, id: ObjectId) -> Option<&Proposal> {
        self.play
            .proposals
            .get(&id)
            .or_else(|| self.storm_snapshot(id).map(|s| &s.proposal))
    }
}

impl CopyState for World {
    fn stack_object(&self, id: ObjectId) -> Option<StackObjectView> {
        let entry = self.copy_entry(id)?;
        let targets = self
            .copy_slots(id)
            .iter()
            .map(|s| {
                entry
                    .targets
                    .iter()
                    .filter(|t| t.slot == s.slot)
                    .map(|t| t.target)
                    .collect()
            })
            .collect();
        Some(StackObjectView {
            id,
            kind: if matches!(entry.kind, EntryKind::Spell(_)) {
                StackObjectKind::Spell
            } else {
                StackObjectKind::Ability
            },
            controller: entry.controller,
            proposal: Proposal {
                targets,
                ..self.copy_proposal(id).cloned().unwrap_or_default()
            },
        })
    }
    fn target_slots(&self, id: ObjectId, p: PlayerId) -> Vec<TargetSlotSpec> {
        let Some(entry) = self.copy_entry(id) else {
            return vec![];
        };
        let source = entry.source.unwrap_or(id);
        let mut ctx = super::environment::context(p, source);
        ctx.x = self
            .copy_proposal(id)
            .and_then(|a| a.costs.x)
            .and_then(|x| i64::try_from(x).ok());
        if let EntryKind::Triggered(t) = &entry.kind {
            super::triggers::bind_fields(&mut ctx, &t.bindings);
        }
        let spell = matches!(entry.kind, EntryKind::Spell(_));
        self.copy_slots(id)
            .iter()
            .map(|s| TargetSlotSpec {
                distinct_groups: false,
                constraint: None,
                previous: None,
                groups: Vec::new(),
                min: s.min.into(),
                max: s.max.into(),
                candidates: self
                    .script_candidates(&ctx, s, &entry.instructions, spell)
                    .into_iter()
                    .filter(|t| *t != ChoiceTarget::Object(id))
                    .collect(),
            })
            .collect()
    }
    fn put_copy_on_stack(
        &mut self,
        original: ObjectId,
        p: PlayerId,
        proposal: &Proposal,
    ) -> ObjectId {
        match self.create_stack_copy(original, p, proposal) {
            Ok(id) => id,
            Err(err) => {
                self.play.error = Some(err);
                original
            }
        }
    }
    fn division_slots(&self, id: ObjectId) -> Vec<usize> {
        let slots = self.copy_slots(id);
        self.copy_entry(id)
            .into_iter()
            .flat_map(|e| &e.instructions)
            .filter_map(|i| super::resolve::divided_slot(i, slots))
            .collect()
    }
    fn retarget(&mut self, id: ObjectId, targets: &[Vec<ChoiceTarget>]) {
        let mut slots = self.division_slots(id);
        if let Some(p) = self.play.proposals.get_mut(&id) {
            if let Some(d) = &mut p.division {
                // CR 115.7f. Shares belong to positions within each divided occurrence.
                if slots.is_empty() {
                    slots.extend(
                        p.targets
                            .iter()
                            .position(|ts| ts.iter().eq(d.iter().map(|(t, _)| t))),
                    );
                }
                for ((recipient, _), t) in d.iter_mut().zip(
                    slots
                        .into_iter()
                        .filter_map(|slot| targets.get(slot))
                        .flatten(),
                ) {
                    *recipient = *t;
                }
            }
            p.targets = targets.to_vec();
        }
        if let Some(entry) = self.play.stack.iter_mut().find(|e| e.id == id) {
            let old = std::mem::take(&mut entry.targets);
            entry.targets = self
                .play
                .slots
                .get(&id)
                .into_iter()
                .flatten()
                .zip(targets)
                .flat_map(|(s, ts)| {
                    ts.iter().map(move |&target| TargetRecord {
                        slot: s.slot,
                        target,
                    })
                })
                .collect();
            let controller = entry.controller;
            let new: std::collections::BTreeSet<_> = entry
                .targets
                .iter()
                .filter_map(|r| match r.target {
                    ChoiceTarget::Object(o) if !old.iter().any(|prev| prev.target == r.target) => {
                        Some(o)
                    }
                    _ => None,
                })
                .collect();
            for target in new {
                if let Err(err) = self.targeted(controller, id, target) {
                    self.play.error = Some(err);
                    break;
                }
            }
        }
    }
}
impl World {
    fn create_stack_copy(
        &mut self,
        original: ObjectId,
        p: PlayerId,
        proposal: &Proposal,
    ) -> Result<ObjectId, Interrupt> {
        let mut entry = self
            .copy_entry(original)
            .cloned()
            .ok_or_else(|| failure("original left stack".into()))?;
        let id = if let EntryKind::Spell(facts) = &mut entry.kind {
            let (original_card, face_down, back, mode) =
                if let Some(record) = self.zones.object(original) {
                    (
                        record.card,
                        record.face_down,
                        self.play.back_faces.contains(&original),
                        self.play
                            .cost_layers
                            .get(&original)
                            .map(|(mode, _)| mode.clone()),
                    )
                } else if let Some(s) = self.storm_snapshot(original) {
                    (s.card, false, s.back, s.mode.clone())
                } else {
                    return Err(failure("missing original".into()));
                };
            let def = if face_down {
                self.public_copy_definition(original)?
            } else {
                self.defs
                    .get(&original_card)
                    .cloned()
                    .ok_or_else(|| failure("missing original".into()))?
            };
            let card = self
                .game
                .issue_card_id()
                .map_err(|e| failure(e.to_string()))?;
            Arc::make_mut(&mut self.defs).insert(card, def);
            let id = self
                .zones
                .create_object(
                    &mut self.ids,
                    card,
                    p,
                    MoveRequest {
                        controller: Some(p),
                        ..MoveRequest::new(ZoneKind::Stack)
                    },
                )
                .map_err(|e| failure(e.to_string()))?;
            self.events.markers_mut().mark_spell_copy(card);
            self.note_double_faced_copy(card);
            if !face_down && back {
                self.play.back_faces.insert(id);
            }
            if !face_down && let Some(mode) = mode {
                self.cost_layer(id, p, &mode)?;
            }
            facts.is_copy = true;
            entry.source = Some(id);
            id
        } else {
            self.ids.issue().map_err(|e| failure(e.to_string()))?
        };
        if let Some(memory) = self
            .memories
            .get(original)
            .or_else(|| self.storm_snapshot(original)?.memory.as_ref())
            .cloned()
        {
            *self.memories.get_mut_or_default(id) = memory;
        }
        // CR 707.10. The copy was cast for the same awaken cost.
        let awaken = self.play.awaken.get(&original).cloned();
        if let Some(chosen) =
            awaken.or_else(|| self.storm_snapshot(original).and_then(|s| s.awaken.clone()))
        {
            self.play.awaken.insert(id, chosen);
        }
        self.play.links.entry_copied(original, id);
        entry.targets.clear();
        entry.id = id;
        entry.controller = p;
        entry.owner = p;
        if let EntryKind::Triggered(trigger) = &mut entry.kind {
            trigger.controller = p;
        }
        self.play.stack.push(entry);
        self.play
            .slots
            .insert(id, self.copy_slots(original).to_vec());
        self.play.proposals.insert(id, proposal.clone());
        self.retarget(id, &proposal.targets);
        Ok(id)
    }
}

use crate::interp::{self, EvalContext};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::effect::Instruction;

/// The face index and cast mode of each spell a nested cast may offer.
type Faces = &'static [(u32, &'static str)];
const FRONT_OR_CHOSEN: Faces = &[(0, "NORMAL"), (1, "NORMAL")];
const BACK_UP: Faces = &[(1, super::play::TRANSFORMED)];

/// What a `CAST_FROM` pays instead of the mana cost (CR 118.9).
fn nested_cost(without_paying: Option<bool>, alt: &Option<Vec<CostAST>>) -> Option<Vec<CostAST>> {
    if without_paying == Some(true) {
        Some(vec![])
    } else {
        alt.clone()
    }
}

impl World {
    // CR 608.2g: no new priority window between the announcement and the
    // remaining instructions on the resolving object.
    pub(super) fn cast_nested(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        caster: PlayerId,
        object: ObjectId,
        alt: Option<Vec<CostAST>>,
    ) -> Result<(), Interrupt> {
        self.cast_nested_as(choices, caster, object, alt, FRONT_OR_CHOSEN)
    }

    /// CR 712.8a, 712.8c. As [`World::cast_nested`], with the back face up.
    fn cast_transformed(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        caster: PlayerId,
        object: ObjectId,
        alt: Option<Vec<CostAST>>,
    ) -> Result<(), Interrupt> {
        if !self.may_be_transformed_spell(object) {
            return Ok(());
        }
        self.cast_nested_as(choices, caster, object, alt, BACK_UP)
    }

    /// CR 712.2, 111.8. Only a card with a nonmodal double-faced layout of its own can be cast
    /// transformed; a token that left the battlefield never moves again.
    fn may_be_transformed_spell(&self, object: ObjectId) -> bool {
        self.nonmodal_back(object).is_some()
            && self
                .zones
                .object(object)
                .is_some_and(|o| !self.events.markers().is_token(o.card))
    }

    /// CR 608.2d, 608.2g. Whether `caster` could now cast one of `objects` transformed, so that
    /// the option to do so exists.
    pub(super) fn transformed_cast_offered(
        &self,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<bool, Interrupt> {
        let Instruction::CastFrom {
            objects,
            without_paying,
            alt_cost,
            ..
        } = i
        else {
            return Ok(false);
        };
        let ids = interp::select_objects(self, &Self::moved_source(ctx, objects), objects)
            .map_err(broken)?
            .items;
        for id in ids {
            let Some(record) = self
                .zones
                .object(id)
                .filter(|_| self.may_be_transformed_spell(id))
            else {
                continue;
            };
            if matches!(record.zone, ZoneId::Stack | ZoneId::Battlefield) {
                continue;
            }
            let mut probe = self.clone();
            probe.play.rules = self.live_rules()?;
            probe.play.nested_cost = nested_cost(*without_paying, alt_cost).map(|c| (id, c));
            if !probe.nested_options(ctx.controller, id, BACK_UP).is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// CR 400.7j. The context in which `objects` finds what SELF became when an earlier
    /// instruction of the same ability moved it.
    fn moved_source(ctx: &EvalContext, objects: &ObjectSelectorAST) -> EvalContext {
        let mut local = ctx.clone();
        if matches!(
            objects,
            ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::SelfRef)
        ) && let Some([interp::Referent::Object(id)]) = ctx
            .bindings
            .get(super::activated_keywords::MOVED_BY_ABILITY)
            .map(Vec::as_slice)
        {
            local.source = Some(*id);
        }
        local
    }

    fn cast_nested_as(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        caster: PlayerId,
        object: ObjectId,
        alt: Option<Vec<CostAST>>,
        faces: Faces,
    ) -> Result<(), Interrupt> {
        let Some(record) = self.zones.object(object) else {
            return Ok(());
        };
        let zone = super::environment::zone(record.zone.kind());
        if matches!(zone, Zone::Stack | Zone::Battlefield) {
            return Ok(());
        }
        let rules = self.live_rules()?;
        if !faces
            .iter()
            .any(|&face| self.may_cast_as(&rules, caster, zone, object, face))
        {
            return Ok(());
        }
        self.play.rules = rules;
        let was_reversed = self.play.reversed;
        let previous = self.play.nested_cost.take();
        self.play.nested_cost = alt.map(|nodes| (object, nodes));
        let result = self.choose_nested_face(choices, caster, object, faces);
        self.play.nested_cost = previous;
        self.play.reversed = was_reversed;
        result
    }

    /// The legal and payable spells among `faces` of `object`, with their names.
    fn nested_options(
        &self,
        caster: PlayerId,
        object: ObjectId,
        faces: Faces,
    ) -> Vec<(String, CastRequest)> {
        let Some(record) = self.zones.object(object) else {
            return vec![];
        };
        let zone = super::environment::zone(record.zone.kind());
        faces
            .iter()
            .filter_map(|&(face_index, mode)| {
                let face = self.spell_face(object, face_index, mode)?;
                // CR 305.9. A land is never cast.
                if super::play::has_type(face, "Land")
                    || !self.may_cast_as(&self.play.rules, caster, zone, object, (face_index, mode))
                {
                    return None;
                }
                let req = CastRequest {
                    caster,
                    object,
                    kind: CastKind::Spell {
                        face_index,
                        cast_mode: mode.into(),
                    },
                };
                self.castable(&req, face).then(|| (face.name.clone(), req))
            })
            .collect()
    }

    // CR 601.2a. Select only from legal spell faces. A printed land
    // face does not prevent the player from casting the other face.
    fn choose_nested_face(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        caster: PlayerId,
        object: ObjectId,
        faces: Faces,
    ) -> Result<(), Interrupt> {
        use crate::choice::*;
        let options = self.nested_options(caster, object, faces);
        let selected = match options.as_slice() {
            [] => return Ok(()),
            [(_, req)] => req,
            _ => {
                let question = PendingChoiceRequest {
                    request_id: choices.next_request_id(),
                    chooser: caster,
                    choice_type: ChoiceType::ChooseModes,
                    reason: ChoiceReason {
                        cr: "CR 601.2a".into(),
                        source: Some(object),
                    },
                    min: 1,
                    max: 1,
                    hidden: false,
                    reveal_to: vec![],
                    default_on_timeout: ChoiceResponse::SelectModes { modes: vec![0] },
                    options: ChoiceOptions::Validator(ValidatorContract {
                        min: 1,
                        max: 1,
                        rule: ValidatorRule::Payload,
                    }),
                    payload: ChoicePayload::ChooseModes {
                        labels: options.iter().map(|(name, _)| name.clone()).collect(),
                        repeats_allowed: false,
                        mode_costs: vec![],
                    },
                };
                let answer = choices.ask(question.clone())?;
                question.validate(&answer).map_err(failure)?;
                let ChoiceResponse::SelectModes { modes } = answer else {
                    return Err(failure("expected spell face".into()));
                };
                &options[modes[0] as usize].1
            }
        };
        self.cast_with_timing(selected, choices, true)
    }

    // CR 707.10b. Abilities have a separate stack identity but no card
    // in the stack zone. Only include them for an unrestricted stack slot
    // used by an instruction accepting a spell or ability.
    pub(super) fn script_candidates(
        &self,
        ctx: &EvalContext,
        slot: &TargetSlotAST,
        script: &[Instruction],
        spell: bool,
    ) -> Vec<ChoiceTarget> {
        let mut out = if spell {
            self.spell_candidates(ctx, slot)
        } else {
            self.candidates(ctx, slot)
        };
        if super::carnival::augment(script) {
            out.retain(|t| matches!(t,ChoiceTarget::Object(id) if self.can_augment(*id)));
        }
        if let ObjectSelectorAST::Filter(filter)=&slot.selector
            && filter.predicate.is_none() && filter.count.is_none()
            && filter.zones.as_ref().is_some_and(|z|z.contains(&Zone::Stack))
            && script.iter().any(|i|matches!(i,
                Instruction::CopySpellOrAbility{objects:ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::Target{slot:s}),..}
                | Instruction::ChangeTargets{objects:ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::Target{slot:s}),..}
                if *s==slot.slot)){
            out.extend(self.play.stack.iter().filter(|e|!matches!(e.kind,EntryKind::Spell(_)) && self.influence(ctx.controller,e.controller)).map(|e|ChoiceTarget::Object(e.id)));
            out.sort();
            out.dedup();
        }
        out
    }

    pub(super) fn stack_instruction(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        let objects = match i {
            Instruction::CopySpellOrAbility { objects, .. }
            | Instruction::ChangeTargets { objects, .. }
            | Instruction::CastFrom { objects, .. } => objects,
            _ => return Err(failure("expected stack instruction".into())),
        };
        let moved =
            matches!(i, Instruction::CastFrom { .. }).then(|| Self::moved_source(ctx, objects));
        let ctx = moved.as_ref().unwrap_or(ctx);
        let ids = if let ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::Target { slot }) =
            objects
            && let Some(Some(interp::Referent::Object(target))) = ctx.targets.get(*slot as usize)
            && self.play.stack.iter().any(|entry| entry.id == *target)
        {
            vec![*target]
        } else if let Some(spell) = self.epic_original(ctx, objects) {
            vec![spell]
        } else {
            interp::select_objects(self, ctx, objects)
                .map_err(broken)?
                .items
        };
        // CR 101.4, 707.10. The original effect selects the objects.
        // The copying players choose new targets in APNAP order.
        let copiers = if let Instruction::CopySpellOrAbility { copier, .. } = i {
            let players = match copier {
                Some(selector) => crate::effects::players_of(self, ctx, selector)?,
                None => vec![ctx.controller],
            };
            let copied = ids.iter().filter(|&&id| self.copy_entry(id).is_some());
            self.reserve_objects(copied.count().saturating_mul(players.len()))?;
            players
        } else {
            vec![ctx.controller]
        };
        for (copier, id) in copiers
            .into_iter()
            .flat_map(|p| ids.iter().copied().map(move |id| (p, id)))
        {
            match i {
                Instruction::CopySpellOrAbility { new_targets, .. } => {
                    let epic = self.epic_original(ctx, objects);
                    let previous = self.play.hooks.active_storm;
                    self.play.hooks.active_storm = epic.or(previous);
                    let result = copy_spell_or_ability(
                        self,
                        choices,
                        &CopyRequest {
                            original: id,
                            copier,
                            new_targets: if *new_targets == Some(true) {
                                NewTargets::MayChoose
                            } else {
                                NewTargets::Keep
                            },
                        },
                    );
                    self.play.hooks.active_storm = previous;
                    if let CopyOutcome::Copied { copy, .. } = result?
                        && epic.is_some()
                    {
                        self.remove_epic(copy)?;
                    }
                    self.check_action()?;
                }
                Instruction::ChangeTargets { choice, .. } => {
                    let (chooser, mode) = if let Some(choice) = choice {
                        let players =
                            interp::resolve_players(self, ctx, &choice.chooser).map_err(broken)?;
                        let Some(&p) = players.items.first() else {
                            continue;
                        };
                        let one = choice
                            .max
                            .as_ref()
                            .is_some_and(|v| interp::eval_value(self, ctx, v) == Ok(1));
                        (
                            p,
                            if one {
                                ChangeMode::One
                            } else if choice.up_to == Some(true) {
                                ChangeMode::Any
                            } else {
                                ChangeMode::All
                            },
                        )
                    } else {
                        (ctx.controller, ChangeMode::All)
                    };
                    change_targets(
                        self,
                        choices,
                        &ChangeRequest {
                            object: id,
                            chooser,
                            mode,
                        },
                    )?;
                    self.check_action()?;
                }
                Instruction::CastFrom {
                    without_paying,
                    alt_cost,
                    transformed,
                    ..
                } => {
                    let cost = nested_cost(*without_paying, alt_cost);
                    if *transformed == Some(true) {
                        self.cast_transformed(choices, ctx.controller, id, cost)?;
                    } else {
                        self.cast_nested(choices, ctx.controller, id, cost)?;
                    }
                }
                _ => unreachable!(),
            }
        }
        Ok(())
    }

    // CR 707.12: the copy is a separate card in the original zone.
    pub(super) fn cast_card_copy(
        &mut self,
        call: &crate::native::NativeCall<'_>,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<crate::native::NativeOutput, Interrupt> {
        let ctx = self
            .play
            .hooks
            .current
            .clone()
            .ok_or_else(|| failure("missing selector context".into()))?;
        let selector: ObjectSelectorAST = serde_json::from_value(
            call.params
                .get("objects")
                .cloned()
                .ok_or_else(|| broken("missing copy selector"))?,
        )
        .map_err(broken)?;
        let free = match call.params.get("withoutPaying") {
            None => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| broken("expected withoutPaying boolean"))?,
        };
        let originals = match self.encoded_card(call) {
            Some(card) => vec![card],
            None => {
                interp::select_objects(self, &ctx, &selector)
                    .map_err(broken)?
                    .items
            }
        };
        let there = originals
            .iter()
            .filter(|&&id| self.zones.object(id).is_some());
        self.reserve_objects(there.count())?;
        for original in originals {
            let Some(o) = self.zones.object(original) else {
                continue;
            };
            let zone = o.zone.kind();
            let Some(def) = self.defs.get(&o.card).cloned() else {
                continue;
            };
            let card = self
                .game
                .issue_card_id()
                .map_err(|e| failure(e.to_string()))?;
            Arc::make_mut(&mut self.defs).insert(card, def);
            let copy = self
                .with_context(|ec| ec.create_card_copy(card, call.controller, zone, None))
                .map_err(|e| failure(e.to_string()))?;
            self.note_double_faced_copy(card);
            self.cast_nested(choices, call.controller, copy, free.then(Vec::new))?;
        }
        Ok(crate::native::NativeOutput::default())
    }
}

use fineprint_dsl::ability::{AbilityAST, TargetSlotAST};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::expr::{PredicateAST, SelectorFilter, Zone};

impl World {
    // CR 115.1b, 303.4a. The keyword supplies the target even on a face
    // without an explicit spell ability. All enchant restrictions apply.
    pub(super) fn enchant_slots(face: &CardFaceDSL) -> Option<Vec<TargetSlotAST>> {
        let mut slots = vec![];
        for ability in &face.abilities {
            let AbilityAST::Keyword(k) = ability else {
                continue;
            };
            if !k.keyword.eq_ignore_ascii_case("ENCHANT") {
                continue;
            }
            let k = crate::keywords::normalized(k);
            let v = k.params.as_ref()?.get("object")?;
            let selector = if v.get("player").is_some() {
                ObjectSelectorAST::Filter(SelectorFilter {
                    predicate: Some(Box::new(PredicateAST::IsPlayer)),
                    zones: None,
                    count: None,
                    ordering: None,
                })
            } else {
                serde_json::from_value(v.clone()).ok()?
            };
            slots.push(TargetSlotAST {
                x_bound: None,
                single_graveyard: None,
                per_opponent: None,
                group: None,
                total: None,
                previous: None,
                stack_kind: None,
                stack_targets: None,
                if_cost: None,
                slot: 0,
                min: 1,
                max: 1,
                selector,
            });
        }
        (!slots.is_empty()).then_some(slots)
    }

    pub(super) fn enchant_candidates(
        &self,
        ctx: &EvalContext,
        face: &CardFaceDSL,
    ) -> Vec<ChoiceTarget> {
        let Some(slots) = Self::enchant_slots(face) else {
            return vec![];
        };
        let mut legal = self.raw_candidates(ctx, &slots[0]);
        for slot in &slots[1..] {
            let matching = self.raw_candidates(ctx, slot);
            legal.retain(|t| matching.contains(t));
        }
        for ability in &face.abilities {
            if let AbilityAST::Keyword(k) = ability
                && k.keyword.eq_ignore_ascii_case("ENCHANT")
                && let Some(player) = k
                    .params
                    .as_ref()
                    .and_then(|p| p.get("object"))
                    .and_then(|v| v.get("player"))
                && player.as_bool() != Some(true)
            {
                let Ok(sel) = serde_json::from_value(player.clone()) else {
                    return vec![];
                };
                let Ok(players) = interp::resolve_players(self, ctx, &sel) else {
                    return vec![];
                };
                legal.retain(|t| matches!(t,ChoiceTarget::Player(p) if players.items.contains(p)));
            }
        }
        legal.sort();
        legal.dedup();
        legal
    }

    // CR 303.4f-g. Choose before moving the Aura, without targeting.
    pub(super) fn choose_aura_hosts(
        &self,
        c: &mut ChoiceContext<'_>,
        batch: EventBatch,
        attachments: &mut Vec<(CardId, AttachTarget)>,
    ) -> Result<EventBatch, Interrupt> {
        use crate::choice::*;
        let mut events = Vec::new();
        for instance in batch.events() {
            let entering = match instance.event() {
                GameEvent::ZoneChange {
                    object, request, ..
                    // CR 708.3. A card entering face down is no Aura as it enters.
                } if request.to == ZoneKind::Battlefield && !request.face_down => self
                    .zones
                    .object(*object)
                    .filter(|o| o.zone != ZoneId::Stack)
                    .and_then(|o| {
                        Some((
                            o.card,
                            request.controller.unwrap_or(o.owner),
                            Some(*object),
                            self.face(*object)?,
                        ))
                    }),
                GameEvent::CreateToken {
                    card,
                    owner,
                    controller,
                } => self
                    .defs
                    .get(card)
                    .and_then(|d| d.faces.first())
                    .map(|f| (*card, controller.unwrap_or(*owner), None, f)),
                _ => None,
            };
            if let Some((card, chooser, source, face)) = entering
                && face.subtypes.iter().any(|s| s == "Aura")
            {
                let mut ctx = EvalContext::new(chooser);
                ctx.source = source;
                let mut legal = self.enchant_candidates(&ctx, face);
                // CR 303.4f-g, 702.16c. A token has no live object yet.
                // Check attachment restrictions on a private projection,
                // keeping both the host list and choice IDs in the live world.
                let mut projection;
                let (view, aura) = if let Some(id) = source {
                    (self, id)
                } else {
                    projection = self.clone();
                    projection
                        .with_context(|ctx| ctx.execute(instance.clone()))
                        .map_err(|e| failure(e.to_string()))?;
                    let id = projection
                        .zones
                        .object_of_card(card)
                        .ok_or_else(|| failure("missing Aura projection".into()))?;
                    (&projection, id)
                };
                legal.retain(|t|{
                    let host=match t{
                        ChoiceTarget::Object(o) if Some(*o)!=source && !batch.events().iter().any(|ev|matches!(ev.event(),GameEvent::ZoneChange{object,..} if object==o))=>AttachTarget::Permanent(*o),
                        ChoiceTarget::Player(p)=>AttachTarget::Player(*p),
                        _=>return false
                    };
                    view.attachment_rules_allow(aura,host)&&view.sba_env.aura_can_enchant(aura,host)
                });
                let Some(&first) = legal.first() else {
                    continue;
                };
                let selected = if legal.len() == 1 {
                    first
                } else {
                    let req = PendingChoiceRequest {
                        request_id: c.next_request_id(),
                        chooser,
                        choice_type: ChoiceType::ChooseTargets,
                        reason: ChoiceReason {
                            cr: "CR 303.4f".into(),
                            source,
                        },
                        min: 1,
                        max: 1,
                        hidden: false,
                        reveal_to: vec![],
                        default_on_timeout: ChoiceResponse::SelectTargets {
                            targets: vec![vec![first]],
                        },
                        options: ChoiceOptions::Validator(ValidatorContract {
                            min: 1,
                            max: 1,
                            rule: ValidatorRule::Payload,
                        }),
                        payload: ChoicePayload::ChooseTargets {
                            slots: vec![TargetSlot {
                                distinct_groups: false,
                                constraint: None,
                                previous: None,
                                groups: Vec::new(),
                                min: 1,
                                max: 1,
                                legal,
                                current: vec![],
                            }],
                            may_keep_illegal: false,
                        },
                    };
                    let answer = c.ask(req.clone())?;
                    req.validate(&answer).map_err(failure)?;
                    let ChoiceResponse::SelectTargets { targets } = answer else {
                        return Err(failure("expected Aura attachment".into()));
                    };
                    targets[0][0]
                };
                attachments.push((
                    card,
                    match selected {
                        ChoiceTarget::Object(o) => AttachTarget::Permanent(o),
                        ChoiceTarget::Player(p) => AttachTarget::Player(p),
                    },
                ));
            }
            events.push(instance.clone());
        }
        Ok(EventBatch::new(events))
    }
}

#[cfg(test)]
#[path = "stack_tests.rs"]
mod tests;
