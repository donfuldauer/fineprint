// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live turn-control seams (REQ-TURN-003).
use super::*;
use crate::turn::{EndTurnHost, PlayerControl, RestartHost};
use std::collections::BTreeSet;

impl crate::native::NativeHost for World {
    fn keyword_action(
        &mut self,
        call: &crate::native::NativeCall<'_>,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<crate::native::NativeOutput, Interrupt> {
        self.run_action_native(call, choices)
    }
    fn cast_copy_of_card(
        &mut self,
        call: &crate::native::NativeCall<'_>,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<crate::native::NativeOutput, Interrupt> {
        self.cast_card_copy(call, choices)
    }
    fn player_control_mut(&mut self) -> Option<&mut PlayerControl> {
        Some(&mut self.play.control)
    }
    fn restart_host(&mut self) -> Option<&mut dyn RestartHost> {
        Some(self)
    }
    fn end_turn_host(&mut self) -> Option<&mut dyn EndTurnHost> {
        Some(self)
    }
}

impl EndTurnHost for World {
    // CR 725.1a, CR 725.2a. New triggers from exile or SBAs must survive.
    fn cease_pending_triggers(&mut self) -> Result<(), Interrupt> {
        self.play.waiting.clear();
        self.play.inherent.clear();
        Ok(())
    }
    // CR 725.1b, CR 725.2b. Spells change zones simultaneously,
    // cardless abilities cease when the stack is emptied.
    fn exile_stack(&mut self) -> Result<(), Interrupt> {
        let events = self
            .zones
            .contents(ZoneId::Stack)
            .into_iter()
            .map(|object| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Exile),
                cause: ZoneChangeCause::Other,
            })
            .collect();
        self.execute(events)?;
        while let Some(entry) = self.play.stack.last() {
            self.pop_entry(entry.id);
        }
        self.play.slots.clear();
        Ok(())
    }
    fn remove_all_from_combat(&mut self) -> Result<(), Interrupt> {
        self.finish_combat();
        Ok(())
    }
}

impl RestartHost for World {
    // CR 728.1. A restart does not generate a winner or a loser.
    fn end_game_without_result(&mut self) -> Result<(), Interrupt> {
        self.game_over = None;
        self.game
            .set_priority_player(None)
            .map_err(|e| failure(e.to_string()))
    }
    fn restart_exempt_cards(&self) -> BTreeSet<ObjectId> {
        self.play.hooks.restart_keeps.clone()
    }
    // CR 728.2. The new game keeps seat order, shuffle stream and card
    // ownership. It discards tokens, abilities, designations and old memory.
    fn reset_for_new_game(&mut self, exempt: &BTreeSet<ObjectId>) -> Result<(), Interrupt> {
        let seats = self.game.turn_order();
        let mut game = GameState::new(0, seats.len(), self.format.starting_life)
            .map_err(|e| failure(e.to_string()))?;
        *game.prng_mut() = self.game.prng().clone();
        for record in self.game.native_records() {
            game.record_native(record.clone());
        }
        game.set_turn_order(seats.to_vec())
            .map_err(|e| failure(e.to_string()))?;
        let mut zones = Zones::new(seats, self.zones.config());
        let mut defs = BTreeMap::new();
        let mut kept = BTreeSet::new();
        for old in self.zones.all_object_ids() {
            let obj = self
                .zones
                .object(old)
                .ok_or_else(|| failure("missing restart object".into()))?;
            if self.events.markers().is_token(obj.card) {
                continue;
            }
            let def = self
                .defs
                .get(&obj.card)
                .ok_or_else(|| failure("missing restart definition".into()))?;
            let card = game.issue_card_id().map_err(|e| failure(e.to_string()))?;
            defs.insert(card, def.clone());
            let destination = if exempt.contains(&old) {
                ZoneKind::Exile
            } else {
                ZoneKind::Library
            };
            let id = zones
                .create_object(
                    &mut self.ids,
                    card,
                    obj.owner,
                    MoveRequest::new(destination),
                )
                .map_err(|e| failure(e.to_string()))?;
            game.stamp_object(id, crate::layers::StampReason::EntersZone)
                .map_err(|e| failure(e.to_string()))?;
            if destination == ZoneKind::Exile {
                kept.insert(id);
            }
        }
        // REQ-API-005. The replay header still pins the definitions that end here.
        self.note_definitions();
        self.game = game;
        self.zones = zones;
        self.defs = Arc::new(defs);
        self.permanents = Permanents::new();
        self.memories = MemoryTable::new();
        self.lki = LkiStore::new();
        self.events = EventState::new();
        self.replacements = ReplacementRegistry::new();
        self.sba_env = StoredSbaEnvironment::default();
        self.starting_player = None;
        // CR 800.4a. A departure during this resolution is still to be applied in the new game.
        let departures = std::mem::take(&mut self.play.nested_departures);
        // REQ-API-004. A determinized fork stays one.
        let viewers = self.play.viewers.take();
        let mut deals = std::mem::take(&mut self.play.deals);
        deals.restarted = true;
        // The run goes on, and its next question records this world.
        let unfinished = self.play.unfinished.take();
        self.play = Play {
            unfinished,
            nested_departures: departures,
            viewers,
            restarts: self.play.restarts.saturating_add(1),
            deals,
            digital: self.play.digital.restarted(),
            ..Play::default()
        };
        self.play.hooks.restart_keeps = kept;
        Ok(())
    }
    // CR 728.4. Further instructions continue on this world before untap.
    fn finish_restarting_effect(&mut self, _: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::casting::{CastKind, CastRequest, CastState, Proposal};
    use crate::turn::{Segment, TurnReport};
    use serde_json::{Value, json};

    // REQ-TURN-003. A synthetic instant is put on the actual spell stack,
    // both seats pass priority, then the sequencer consumes the changed plan.
    fn resolve(effect: &str, params: Value) -> (World, TurnReport) {
        let (mut w, _) = super::super::host_tests::world(12, 1);
        let p = PlayerId::new(1);
        let object = GameStartHost::hand(&w, p)[0];
        let card = w.zones.object(object).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Instant".into()];
        face.abilities=vec![serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"turn_resolution","effect":[
                {"op":"NATIVE_EFFECT","id":format!("native.turn.{effect}"),"version":1,"params":params}
            ]
        })).unwrap()];
        let req = CastRequest {
            caster: p,
            object,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        w.game.set_active_player(Some(p)).unwrap();
        let id = w.put_on_stack(&req);
        w.finish_entry(&req, id, &Proposal::default()).unwrap();
        let mut plan = TurnScheduler::new(p);
        if effect == "end_combat" {
            plan.add_phase_skip(p, Phase::Beginning);
            plan.add_phase_skip(p, Phase::PrecombatMain);
        }
        let turn = plan
            .next_turn(w.game.turn_order(), &|_| true, false)
            .unwrap();
        let report = run_planned_turn(
            &mut w,
            &mut TurnState::new(),
            &TurnBasedRegistry::standard(),
            &mut plan,
            &turn,
            &mut ChoiceContext::auto_default(),
        )
        .unwrap();
        w.scheduler = Some(plan);
        assert!(w.stack_is_empty());
        (w, report)
    }

    #[test]
    fn req_turn_003_synthetic_spells_change_the_plan() {
        let p = PlayerId::new(1);
        let (w, _) = resolve("extra_turn", json!({}));
        assert_eq!(w.scheduler.unwrap().pending_extra_turns(), vec![p]);
        let (_, r) = resolve("extra_phase", json!({"after":"Beginning","phase":"Combat"}));
        assert_eq!(
            r.segments
                .iter()
                .filter(|s| s.segment == Segment::Step(Step::BeginningOfCombat))
                .count(),
            2
        );
        let (_, r) = resolve("extra_step", json!({"after":"Upkeep","step":"Upkeep"}));
        assert_eq!(
            r.segments
                .iter()
                .filter(|s| s.segment == Segment::Step(Step::Upkeep))
                .count(),
            2
        );
        // CR 500.10. A step after a phase comes in a phase of its own.
        let (_, r) = resolve(
            "extra_step",
            json!({"afterPhase":"PrecombatMain","step":"Upkeep"}),
        );
        let upkeeps = r.segments.iter();
        let upkeeps = upkeeps.filter(|s| s.segment == Segment::Step(Step::Upkeep));
        assert_eq!(upkeeps.count(), 2);
        let (_, r) = resolve("skip", json!({"player":1,"step":"Draw"}));
        assert!(
            !r.segments
                .iter()
                .any(|s| s.segment == Segment::Step(Step::Draw))
        );
        let (w, _) = resolve(
            "skip",
            json!({"player":1,"step":"Draw","then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]}),
        );
        assert_eq!(w.game.player(p).unwrap().life(), 22);
        let (mut w, _) = resolve("control_player", json!({"player":2}));
        let other = PlayerId::new(2);
        w.begin_turn(other).unwrap();
        assert_eq!(w.play.control.controller_of(other), p);
    }

    #[test]
    fn req_turn_003_synthetic_spells_end_and_restart() {
        let (w, r) = resolve("end_turn", json!({}));
        assert_eq!(w.zones.len(ZoneId::Exile), 1);
        assert_eq!(
            r.segments.last().unwrap().segment,
            Segment::Step(Step::Cleanup)
        );
        assert!(
            !r.segments
                .iter()
                .any(|s| s.segment == Segment::Step(Step::End))
        );
        let (w, r) = resolve("end_combat", json!({}));
        assert_eq!(w.zones.len(ZoneId::Exile), 1);
        assert!(
            !r.segments
                .iter()
                .any(|s| s.segment == Segment::Step(Step::DeclareAttackers))
        );
        assert!(
            r.segments
                .iter()
                .any(|s| s.segment == Segment::PostcombatMain)
        );
        let (w, _) = resolve("restart_game", json!({}));
        assert!(w.game_over.is_none());
        assert_eq!(w.starting_player, Some(PlayerId::new(1)));
        assert_eq!(w.game.turn().turn_number(), 0);
        assert_eq!(w.zones.len(ZoneId::Battlefield), 0);
        for (p, count) in [(PlayerId::new(1), 14), (PlayerId::new(2), 12)] {
            assert_eq!(
                w.zones.len(ZoneId::Library(p)) + w.zones.len(ZoneId::Hand(p)),
                count
            );
        }
    }
}
