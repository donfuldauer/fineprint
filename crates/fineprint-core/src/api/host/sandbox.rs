// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Sandbox actions use the same event bus and SBA loop as normal play.
use super::*;
use crate::effects::EffectHost;
use crate::sandbox::{
    SandboxApplied, SandboxCommand, SandboxComponents, SandboxError, SandboxHost, StateSandboxHost,
};

fn reject(message: impl std::fmt::Debug) -> SandboxError {
    SandboxError::Rejected(format!("{message:?}"))
}

impl World {
    pub(super) fn restore_edit(&mut self, index: u64) {
        if let Some(snapshot) = self.play.checkpoints.remove(&index) {
            let later = std::mem::take(&mut self.play.checkpoints);
            *self = snapshot.as_ref().clone();
            self.play.checkpoints = later;
            // These are owned by the surrounding procedure until it suspends.
            self.scheduler = None;
            self.turn_state = TurnState::new();
        }
    }

    fn edit_components(
        &mut self,
        command: &SandboxCommand,
    ) -> Result<SandboxApplied, SandboxError> {
        let mut host = StateSandboxHost::new(SandboxComponents {
            game: self.game.clone(),
            zones: self.zones.clone(),
            ids: self.ids.clone(),
            permanents: self.permanents.clone(),
            memories: self.memories.clone(),
            lki: self.lki.clone(),
            events: self.events.clone(),
            knowledge: self.play.knowledge.clone(),
            mana_pools: self.play.pools.clone(),
            lands_played: self
                .play
                .lands
                .iter()
                .map(|(&p, &v)| (p, u32::try_from(v).unwrap_or_default()))
                .collect(),
        });
        let spawn = self.play.spawn.take();
        if let Some(def) = &spawn {
            let mut engine = crate::api::RulesEngine::new();
            engine.cards.insert(def.card_def_id.clone(), def.clone());
            host = host.with_card_policy(&engine, self.format.card_policy.clone());
        }
        let applied = host.apply(command)?;
        let c = host.components().clone();
        self.game = c.game;
        self.zones = c.zones;
        self.ids = c.ids;
        self.permanents = c.permanents;
        self.memories = c.memories;
        self.lki = c.lki;
        self.events = c.events;
        self.play.cursor = self.events.log().len();
        self.play.knowledge = c.knowledge;
        self.play.pools = c.mana_pools;
        self.play.lands = c
            .lands_played
            .into_iter()
            .map(|(p, v)| (p, i64::from(v)))
            .collect();
        if let (Some(id), Some(def)) = (applied.spawned, spawn) {
            let card = self.zones.object(id).ok_or_else(|| reject(id))?.card;
            Arc::make_mut(&mut self.defs).insert(card, def);
            self.game
                .stamp_object(id, crate::layers::StampReason::EntersZone)
                .map_err(reject)?;
            self.game = crate::layers::statics::rebuild(&Board::of(self).static_inputs(), false)
                .map_err(reject)?;
        }
        if let SandboxCommand::JumpToPhaseStep {
            clear_stack,
            clear_combat,
            ..
        } = command
        {
            if *clear_stack {
                self.play.stack.clear();
            }
            if *clear_combat {
                self.finish_combat();
            }
        }
        Ok(applied)
    }
}

impl SandboxHost for World {
    type Snapshot = Arc<World>;
    fn snapshot(&self) -> Self::Snapshot {
        Arc::new(self.clone())
    }
    fn restore(&mut self, snapshot: Self::Snapshot) {
        *self = Arc::unwrap_or_clone(snapshot);
    }
    fn apply(&mut self, command: &SandboxCommand) -> Result<SandboxApplied, SandboxError> {
        let SandboxCommand::MoveObject {
            object,
            to,
            position,
            bypass_replacements,
            bypass_triggers,
        } = command
        else {
            return self.edit_components(command);
        };
        let before = self.zones.object(*object).ok_or_else(|| reject(object))?;
        if to.owner().is_some_and(|p| p != before.owner) {
            return Err(reject("wrong destination owner"));
        }
        let controlled = |z| matches!(z, ZoneKind::Battlefield | ZoneKind::Stack);
        let event = GameEvent::ZoneChange {
            object: *object,
            request: MoveRequest {
                to: to.kind(),
                position: *position,
                face_down: before.zone == *to && before.face_down,
                controller: (controlled(before.zone.kind()) && controlled(to.kind()))
                    .then_some(before.controller),
            },
            cause: ZoneChangeCause::Other,
        };
        self.play.suppress_triggers = *bypass_triggers;
        let result = if *bypass_replacements {
            self.execute_one(event)
        } else {
            self.emit(
                &mut ChoiceContext::auto_default(),
                EventBatch::from_events(vec![event]),
            )
            .map(|_| ())
        };
        self.play.suppress_triggers = false;
        result.map_err(reject)?;
        self.play.stack.retain(|e| {
            !matches!(e.kind, crate::resolve::EntryKind::Spell(_))
                || self.zones.object(e.id).is_some()
        });
        Ok(SandboxApplied::default())
    }
    fn run_sba_and_triggers(&mut self) -> Result<(), SandboxError> {
        crate::turn::settle_before_priority(self, &mut ChoiceContext::auto_default())
            .map_err(reject)?;
        self.check_game_over();
        Ok(())
    }
}
