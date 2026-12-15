// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Decision-boundary sandbox checkpoints (SRS 13.3).
use super::*;
use crate::sandbox::{SandboxCommand, SandboxRequest};

fn rejected(error: impl fmt::Display) -> ApiError {
    ApiError::IllegalResponse(error.to_string())
}

impl RulesEngine {
    pub(super) fn sandbox_command(
        &mut self,
        id: MatchSessionId,
        request: &SandboxRequest,
    ) -> Result<StepResult, ApiError> {
        let json = serde_json::to_string(request).map_err(rejected)?;
        let s = self.sessions.get_mut(&id).ok_or(ApiError::UnknownSession)?;
        if let SandboxCommand::SpawnCard { card_def_id, .. } = &request.command
            && !s.origin.cards.contains_key(card_def_id)
            && let Some(def) = self.cards.get(card_def_id)
        {
            Arc::make_mut(&mut s.origin.cards).insert(card_def_id.clone(), def.clone());
        }
        let mut step = s.edit(request, json.clone())?;
        step.domain_events = s.project_delta(id, Viewer::Spectator)?;
        let hash = s.checkpoint();
        if let Some(journal) = &mut s.journal {
            journal
                .actions
                .push(ReplayAction::Sandbox { request: json });
            journal.hashes.push(hash);
        }
        Ok(step)
    }
}

impl Session {
    pub(super) fn record_tick(&mut self) {
        if let Some(chunk) = &self.chunk {
            if self.origin.format.allow_engine_undo {
                self.live.play.resume =
                    Some(Arc::new((chunk.base().clone(), chunk.answers().to_vec())));
            }
            self.sandbox.record_tick(&self.live);
        }
    }

    pub(super) fn edit(
        &mut self,
        request: &SandboxRequest,
        json: String,
    ) -> Result<StepResult, ApiError> {
        if self.shortcut.is_some() {
            return Err(rejected("finish shortcut negotiation before editing"));
        }
        let rewind = matches!(request.command, SandboxCommand::RewindToSnapshot { .. });
        if rewind && !self.origin.format.allow_engine_undo {
            return Err(rejected("engine undo is disabled by this format"));
        }
        if self.is_over() && !rewind {
            return Err(ApiError::GameOver);
        }
        self.sandbox.latch();
        let mut mode = self.sandbox.clone();
        let mut next = self.live.clone();
        if let SandboxCommand::SpawnCard { card_def_id, .. } = &request.command {
            next.play.spawn = self.origin.cards.get(card_def_id).cloned();
        }
        let logged = self.live.events.log().len();
        mode.execute(&mut next, request).map_err(rejected)?;
        // Re-execution must reach exactly the same suspension before installing
        // the checkpoint. Never accept a patch inside an unresolved instruction.
        let (mut base, answers) = if rewind {
            let saved = next.play.resume.as_ref().ok_or(ApiError::NoPendingChoice)?;
            saved.as_ref().clone()
        } else {
            let chunk = self.chunk.as_ref().ok_or(ApiError::NoPendingChoice)?;
            (chunk.base().clone(), chunk.answers().to_vec())
        };
        let index = u64::try_from(answers.len()).map_err(internal)?;
        next.play.resume = None;
        let tap = Arc::new(Mutex::new(None));
        let chunk = if next.game_over.is_some() {
            None
        } else {
            base.play.checkpoints.insert(index, Arc::new(next.clone()));
            let chunk = ChoiceSession::replay(base, procedure(Arc::clone(&tap)), &answers)
                .map_err(rejected)?;
            let reached = read_tap(&tap).ok_or(ApiError::NoPendingChoice)?;
            if !reached.play.checkpoints.is_empty() {
                return Err(rejected(
                    "sandbox edits require a mulligan or priority decision",
                ));
            }
            Some(chunk)
        };
        self.excluded = None;
        self.chunk = chunk;
        self.tap = tap;
        self.sandbox = mode;
        self.live = next;
        self.edits.push((self.answers.len(), json));
        self.delta = if rewind {
            Vec::new()
        } else {
            super::super::domain::collect(&self.live, logged, Vec::new(), Vec::new())
        };
        let events = if rewind {
            Vec::new()
        } else {
            self.live
                .events
                .log()
                .batches()
                .iter()
                .skip(logged)
                .flat_map(|b| b.events.clone())
                .collect()
        };
        Ok(self.result(events))
    }
}
