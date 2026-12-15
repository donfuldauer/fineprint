// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 707.10: copy announcement decisions and retain the ability source.
use super::*;
use crate::casting::*;
use crate::choice::ChoiceTarget;
use crate::resolve::{EntryKind, TargetRecord};

impl CopyState for World {
    fn stack_object(&self, id: ObjectId) -> Option<StackObjectView> {
        let entry = self.play.stack.iter().find(|e| e.id == id)?;
        let targets = self
            .play
            .slots
            .get(&id)
            .into_iter()
            .flatten()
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
                ..self.play.proposals.get(&id).cloned().unwrap_or_default()
            },
        })
    }
    fn target_slots(&self, id: ObjectId, p: PlayerId) -> Vec<TargetSlotSpec> {
        let source = self
            .play
            .stack
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.source)
            .unwrap_or(id);
        let mut ctx = super::environment::context(p, source);
        ctx.x = self
            .play
            .proposals
            .get(&id)
            .and_then(|a| a.costs.x)
            .and_then(|x| i64::try_from(x).ok());
        self.play
            .slots
            .get(&id)
            .into_iter()
            .flatten()
            .map(|s| TargetSlotSpec {
                min: s.min.into(),
                max: s.max.into(),
                candidates: self.candidates(&ctx, s),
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
    fn retarget(&mut self, id: ObjectId, targets: &[Vec<ChoiceTarget>]) {
        if let Some(p) = self.play.proposals.get_mut(&id) {
            p.targets = targets.to_vec();
            if let Some(d) = &mut p.division {
                for ((recipient, _), t) in d.iter_mut().zip(targets.iter().flatten()) {
                    *recipient = *t;
                }
            }
        }
        if let Some(entry) = self.play.stack.iter_mut().find(|e| e.id == id) {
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
            .play
            .stack
            .iter()
            .find(|e| e.id == original)
            .cloned()
            .ok_or_else(|| failure("original left stack".into()))?;
        let id = if let EntryKind::Spell(facts) = &mut entry.kind {
            let def = self
                .zones
                .object(original)
                .and_then(|o| self.defs.get(&o.card))
                .cloned()
                .ok_or_else(|| failure("missing original".into()))?;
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
            if self.play.back_faces.contains(&original) {
                self.play.back_faces.insert(id);
            }
            facts.is_copy = true;
            entry.source = Some(id);
            entry.owner = p;
            id
        } else {
            self.ids.issue().map_err(|e| failure(e.to_string()))?
        };
        if let Some(memory) = self.memories.get(original).cloned() {
            *self.memories.get_mut_or_default(id) = memory;
        }
        entry.id = id;
        entry.controller = p;
        self.play.stack.push(entry);
        self.play.slots.insert(
            id,
            self.play.slots.get(&original).cloned().unwrap_or_default(),
        );
        self.play.proposals.insert(id, proposal.clone());
        self.retarget(id, &proposal.targets);
        Ok(id)
    }
}

use crate::interp::{self, EvalContext};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::effect::Instruction;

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
        let Some(face) = self.face(object) else {
            return Ok(());
        };
        if super::play::has_type(face, "Land") || !self.spell_supported(caster, object, face) {
            return Ok(());
        }
        let req = CastRequest {
            caster,
            object,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        let previous = self.play.nested_cost.take();
        self.play.nested_cost = alt.map(|nodes| (object, nodes));
        let result = if self.affordable(&req, &self.available_pool(caster, None)) {
            self.cast(&req, choices)
        } else {
            Ok(())
        };
        self.play.nested_cost = previous;
        result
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
        let ids = interp::select_objects(self, ctx, objects)
            .map_err(|e| failure(e.to_string()))?
            .items;
        for id in ids {
            match i {
                Instruction::CopySpellOrAbility { new_targets, .. } => {
                    copy_spell_or_ability(
                        self,
                        choices,
                        &CopyRequest {
                            original: id,
                            copier: ctx.controller,
                            new_targets: if *new_targets == Some(true) {
                                NewTargets::MayChoose
                            } else {
                                NewTargets::Keep
                            },
                        },
                    )?;
                    self.check_action()?;
                }
                Instruction::ChangeTargets { choice, .. } => {
                    let (chooser, mode) = if let Some(choice) = choice {
                        let players = interp::resolve_players(self, ctx, &choice.chooser)
                            .map_err(|e| failure(e.to_string()))?;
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
                    ..
                } => {
                    self.cast_nested(
                        choices,
                        ctx.controller,
                        id,
                        if *without_paying == Some(true) {
                            Some(vec![])
                        } else {
                            alt_cost.clone()
                        },
                    )?;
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
                .ok_or_else(|| failure("missing copy selector".into()))?,
        )
        .map_err(|e| failure(e.to_string()))?;
        let free = match call.params.get("withoutPaying") {
            None => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| failure("expected withoutPaying boolean".into()))?,
        };
        for original in interp::select_objects(self, &ctx, &selector)
            .map_err(|e| failure(e.to_string()))?
            .items
        {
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
            self.cast_nested(choices, call.controller, copy, free.then(Vec::new))?;
        }
        Ok(crate::native::NativeOutput::default())
    }
}
