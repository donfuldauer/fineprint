// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Nested game boundary in a resolving effect (REQ-ZONE-002).
use super::*;
use crate::choice::*;
use crate::zones::OutsidePool;

impl World {
    pub(super) fn start_subgame(
        &mut self,
        player: PlayerId,
        c: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        // CR 730.2. Consume the same seed on the initial and resumed executions.
        if !crate::format::subgames::enabled(&self.format) {
            return Err(unsupported("subgame outside its format"));
        }
        let seed = self.game.prng_mut().next_u64();
        if self.play.inline_subgames {
            let mut child =
                crate::api::engine::child_world(self, seed).map_err(|e| failure(e.to_string()))?;
            child.play.inline_subgames = true;
            // CR 730.1a. Keep only the shared prompt stream. Even an
            // unanswered child mulligan must unwind through the parent plan.
            let plan = c.plan.take();
            let loops = c.loops.take();
            let halted = std::mem::take(&mut c.loop_halted);
            let passes = std::mem::take(&mut c.shortcut_passes);
            let unless = std::mem::take(&mut c.paying_unless);
            let departures = std::mem::take(&mut c.departures);
            let result = (|| {
                while child.game_over.is_none() {
                    advance(&mut child, c)?;
                    if child.play.loop_paused {
                        return Err(unsupported("subgame loop"));
                    }
                }
                Ok(())
            })();
            c.plan = plan;
            c.loops = loops;
            c.loop_halted = halted;
            c.shortcut_passes = passes;
            c.paying_unless = unless;
            c.departures = departures;
            result?;
            self.play.returned_children += 1;
        }
        if self.play.returned_children == 0 {
            // Session intercepts this internal checkpoint before publishing any
            // request. No user response is required to start a mandatory game.
            self.play.child_seed = Some(seed);
            // Resolution runs on a transactional clone. Save the exact
            // library and PRNG state before Pending discards that clone.
            // Detach the tap first so the snapshot cannot retain itself.
            if let Some(checkpoint) = self.play.child_checkpoint.take() {
                write_tap(&checkpoint, Some(self.clone()));
            }
            c.ask(PendingChoiceRequest {
                request_id: c.next_request_id(),
                chooser: player,
                choice_type: ChoiceType::ChooseOptionalTrigger,
                reason: ChoiceReason {
                    cr: "CR 730.2".into(),
                    source: None,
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
                    description: "Begin subgame".into(),
                },
            })?;
            return Err(unsupported("subgame requires a match session"));
        }
        self.play.returned_children -= 1;
        // CR 730.5. In this constructed format every physical card sent to
        // the child returns regardless of its final zone, including exile.
        // Recreate objects with fresh IDs while preserving card ownership.
        for p in self.game.turn_order().to_vec() {
            let mut order = vec![];
            for id in self.library(p) {
                let card = self
                    .zones
                    .send_outside(id, OutsidePool::Sideboard)
                    .map_err(|e| failure(e.to_string()))?;
                let new = self
                    .zones
                    .enter_from_outside(
                        &mut self.ids,
                        p,
                        card,
                        OutsidePool::Sideboard,
                        MoveRequest::new(ZoneKind::Library),
                    )
                    .map_err(|e| failure(e.to_string()))?;
                self.game
                    .stamp_object(new, crate::layers::StampReason::EntersZone)
                    .map_err(|e| failure(e.to_string()))?;
                order.push(new);
            }
            self.game.prng_mut().shuffle(&mut order);
            self.set_library(p, order)?;
        }
        Ok(())
    }
}
