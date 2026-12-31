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
        kept: Option<(ObjectId, &str)>,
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
                    if let Some(fault) = child.work_fault() {
                        return Err(failure(fault.to_owned()));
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
            self.play
                .returned_children
                .push_back(child.subgame_exclusions());
            self.play.child_losers.push_back(child.not_winners(None));
        }
        let Some(excluded) = self.play.returned_children.pop_front() else {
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
        };
        self.play.resumed = Some(crate::api::domain::Reported::of(self));
        let losers = self.play.child_losers.pop_front().unwrap_or_default();
        if let Some((source, store)) = kept {
            let players = self.zones.players();
            let memory = self.memories.get_mut_or_default(source);
            for p in players {
                memory.set_choice(
                    &format!("{store}.player.{}", p.get()),
                    crate::memory::ChoiceValue::Number(losers.contains(&p).into()),
                );
            }
        }
        self.return_library(&excluded)
    }

    /// CR 104.3, 104.4. The players of this child game who don't win it: everyone in a draw.
    /// `leaving` ends it by leaving the game now.
    pub(in crate::api) fn not_winners(
        &self,
        leaving: Option<PlayerId>,
    ) -> std::collections::BTreeSet<PlayerId> {
        let mut players = self.zones.players();
        players.retain(|&p| match &self.game_over {
            Some(over) => !over.winners.contains(&p),
            None => leaving == Some(p) || self.has_lost(p),
        });
        players.into_iter().collect()
    }

    // CR 730.5. Exclude only child Command cards that originated in the
    // parent library. Command objects created by the child have no parent.
    pub(in crate::api) fn subgame_exclusions(&self) -> std::collections::BTreeSet<CardId> {
        self.zones
            .contents(ZoneId::Command)
            .into_iter()
            .filter_map(|id| {
                let card = self.zones.object(id)?.card;
                self.play.parent_cards.get(&card).copied()
            })
            .collect()
    }

    fn return_library(
        &mut self,
        excluded: &std::collections::BTreeSet<CardId>,
    ) -> Result<(), Interrupt> {
        for p in self.game.turn_order().to_vec() {
            let mut order = vec![];
            for id in self.library(p) {
                if self
                    .zones
                    .object(id)
                    .is_some_and(|o| excluded.contains(&o.card))
                {
                    self.zones
                        .cease_to_exist(id)
                        .map_err(|e| failure(e.to_string()))?;
                    continue;
                }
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
            self.library_shuffled(p)?;
        }
        Ok(())
    }
}

// REQ-ZONE-002, CR 730.5. Physical identity distinguishes duplicate cards.
#[test]
fn req_zone_002_subgame_excludes_child_command() {
    use crate::api::host::host_tests::world;
    use crate::api::test_support::{P1, P2};
    let (mut w, _) = world(3, 0);
    for def in w.defs.values() {
        Arc::make_mut(&mut w.catalog).insert(def.card_def_id.clone(), def.clone());
    }
    let ids = w.library(P1);
    let a = w.zones.object(ids[0]).unwrap().card;
    let b = w.zones.object(ids[1]).unwrap().card;
    let mut child = crate::api::engine::child_world(&w, 45).unwrap();
    let library = child.library(P1);
    child
        .move_card(library[0], ZoneKind::Command, None, ZoneChangeCause::Other)
        .unwrap();
    child
        .move_card(library[1], ZoneKind::Exile, None, ZoneChangeCause::Other)
        .unwrap();
    let excluded = child.subgame_exclusions();
    assert_eq!(excluded, [a].into_iter().collect());
    w.return_library(&excluded).unwrap();
    assert_eq!(w.library(P1).len(), 2);
    assert_eq!(w.library(P2).len(), 3);
    assert!(w.zones.object_of_card(a).is_none());
    assert_ne!(w.zones.object_of_card(b).unwrap(), ids[1]);
}
