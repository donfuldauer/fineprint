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
