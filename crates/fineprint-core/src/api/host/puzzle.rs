// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
//! Resume an exact scenario at the selected segment using the normal turn driver.
use super::smoke::SpellTrial;
use super::*;
use crate::choice::ChoiceType;
use crate::turn::{control::PlanItem, steps::Segment};

impl SpellTrial {
    pub(crate) fn resume_script(
        &mut self,
        env: &mut StoredSbaEnvironment,
        format: &FormatConfig,
        segment: Segment,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if !self.zones.is_empty(ZoneId::Stack) {
            return Err(unsupported("LIVE requires pre-cast inputs in hand"));
        }
        let active = self
            .game
            .turn()
            .active_player()
            .ok_or_else(|| failure("missing active player".into()))?;
        let mut scheduler = TurnScheduler::new(active);
        scheduler.next_turn(self.game.turn_order(), &|_| true, false);
        loop {
            match scheduler.next_item() {
                Some(PlanItem::Segment(s)) if s == segment => break,
                None => return Err(unsupported("step outside current turn plan")),
                _ => {}
            }
        }
        let mut world = World {
            catalog: Arc::new(
                self.defs
                    .values()
                    .map(|d| (d.card_def_id.clone(), d.clone()))
                    .collect(),
            ),
            vocabulary: RulesVocabulary::bundled().map_err(|e| failure(e.to_string()))?,
            game: self.game.clone(),
            zones: self.zones.clone(),
            ids: self.ids.clone(),
            permanents: self.permanents.clone(),
            memories: self.memories.clone(),
            lki: self.lki.clone(),
            events: self.events.clone(),
            replacements: self.replacements.clone(),
            defs: Arc::clone(&self.defs),
            play: Default::default(),
            sba_env: env.clone(),
            texts: Default::default(),
            live: Default::default(),
            format: Arc::new(format.clone()),
            start: StartOptions {
                starting_player: None,
            },
            starting_player: Some(active),
            turn_state: TurnState::new(),
            scheduler: Some(scheduler),
            game_over: None,
        };
        world.play.inline_subgames = true;
        for player in crate::format::paired::members(&world.game, active) {
            world
                .play
                .turns
                .insert(player, world.game.turn().turn_number());
        }
        world.puzzle_leaders(format)?;
        // CR 901.4, 904.4. In exact setups the first plane is already
        // exposed. The remaining supplemental cards are in top-first order.
        let planar = crate::format::world_tour::enabled(&world.format);
        if planar || crate::format::raid_boss::enabled(&world.format) {
            for id in world.zones.contents(ZoneId::Command) {
                let Some(o) = world.zones.object(id).copied() else {
                    continue;
                };
                let Some(def) = world.defs.get(&o.card) else {
                    continue;
                };
                if !matches!(
                    def.layout,
                    fineprint_dsl::card::LayoutBehavior::Planar
                        | fineprint_dsl::card::LayoutBehavior::Scheme
                ) {
                    continue;
                }
                let deck = world.play.variants.decks.entry(o.owner).or_default();
                if planar && world.play.variants.plane.is_none() {
                    world.play.variants.plane = Some(id);
                    world.play.variants.controller = Some(active);
                } else {
                    deck.insert(0, o.card);
                    world
                        .zones
                        .fold_component(id)
                        .map_err(|e| failure(e.to_string()))?;
                }
            }
            if planar {
                world.planar_turn(active)?
            } else if segment == Segment::PrecombatMain {
                world.scheme_phase(Phase::PrecombatMain)?
            }
        }
        let result = (|| {
            world.play.suspended = Some(match segment {
                Segment::Step(Step::DeclareAttackers) => ChoiceType::DeclareAttackers,
                _ => {
                    crate::turn::heartbeat::settle_before_priority(&mut world, choices)?;
                    if world.game_over.is_some() {
                        return Ok(());
                    }
                    world
                        .game
                        .set_priority_player(Some(active))
                        .map_err(|e| failure(e.to_string()))?;
                    ChoiceType::PriorityAction
                }
            });
            // Keep the same live world across turns. A later action may rely on
            // earlier exile permissions, delayed triggers or the previous turn's
            // history. Every choice still suspends through the same session.
            advance(&mut world, choices)?;
            while world.game_over.is_none() {
                let turn = world.game.turn().turn_number();
                advance(&mut world, choices)?;
                if world.game.turn().turn_number() == turn {
                    break;
                }
            }
            Ok(())
        })();
        // REQ-ING-008. A match leaves out what exceeds a work limit or can't be carried out; a
        // scripted scenario, like the smoke test of a registration, refuses it.
        let result = match world.work_fault() {
            Some(fault) => Err(failure(fault.to_owned())),
            None => result,
        };
        // A pending choice is an observable state too. ChoiceSession re-executes
        // from the original exact setup whenever a new answer is submitted.
        self.game = world.game;
        self.zones = world.zones;
        self.ids = world.ids;
        self.permanents = world.permanents;
        self.memories = world.memories;
        self.lki = world.lki;
        self.events = world.events;
        self.replacements = world.replacements;
        self.defs = world.defs;
        *env = world.sba_env;
        result
    }
}

impl World {
    fn puzzle_leaders(&mut self, format: &FormatConfig) -> Result<(), Interrupt> {
        if format.leader.as_ref().is_some_and(|rules| rules.enabled) {
            let mut signatures = Vec::new();
            for id in self.zones.contents(ZoneId::Command).into_iter().chain(
                self.permanents.ids().into_iter().filter(|id| {
                    self.permanents.get(*id).is_some_and(|p| {
                        p.designation("leader") == Some(&crate::state::DesignationValue::Flag)
                    })
                }),
            ) {
                let Some(o) = self.zones.object(id) else {
                    continue;
                };
                if self.defs.get(&o.card).is_some_and(|def| {
                    matches!(
                        def.layout,
                        fineprint_dsl::card::LayoutBehavior::Planar
                            | fineprint_dsl::card::LayoutBehavior::Scheme
                    )
                }) {
                    continue;
                }
                if crate::format::community::active(format)
                    && self
                        .defs
                        .get(&o.card)
                        .and_then(|def| def.faces.first())
                        .is_some_and(|face| {
                            face.card_types
                                .iter()
                                .any(|t| matches!(t.as_str(), "Instant" | "Sorcery"))
                        })
                {
                    signatures.push((o.card, o.owner));
                } else {
                    self.play.command.leaders.insert(o.card, o.owner);
                }
            }
            for (card, owner) in signatures {
                let leader = self
                    .play
                    .command
                    .leaders
                    .iter()
                    .find(|(_, p)| **p == owner)
                    .and_then(|(id, _)| self.defs.get(id))
                    .ok_or_else(|| failure("signature requires a leader".into()))?;
                self.play
                    .command
                    .signatures
                    .insert(card, leader.card_def_id.clone());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::host_tests::{with_choices, world};
    use super::*;
    use crate::api::test_support::{P1, defs};
    use fineprint_dsl::card::LayoutBehavior;

    // REQ-TEST-001, REQ-FMT-002. CR 903.3, 904.2.
    #[test]
    fn req_test_001_supplement_setup_and_stack_rejection() {
        let (mut w, _) = world(1, 0);
        w.game.set_active_player(Some(P1)).unwrap();
        let mut format = crate::format::leader();
        format.format_id = "raid-boss".into();
        for layout in [LayoutBehavior::Planar, LayoutBehavior::Scheme] {
            let mut def = defs().remove(0);
            def.layout = layout;
            let card = w.game.issue_card_id().unwrap();
            Arc::make_mut(&mut w.defs).insert(card, def);
            let obj = w
                .zones
                .create_object(&mut w.ids, card, P1, MoveRequest::new(ZoneKind::Command))
                .unwrap();
            w.puzzle_leaders(&format).unwrap();
            assert!(!w.is_leader(obj));
            assert!(!w.can_cast_command(obj, P1));
        }
        let card = w.game.issue_card_id().unwrap();
        Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
        w.zones
            .create_object(&mut w.ids, card, P1, MoveRequest::new(ZoneKind::Stack))
            .unwrap();
        with_choices(w, |w, c| {
            let mut trial = SpellTrial {
                game: w.game.clone(),
                zones: w.zones.clone(),
                ids: w.ids.clone(),
                permanents: w.permanents.clone(),
                memories: w.memories.clone(),
                lki: w.lki.clone(),
                events: w.events.clone(),
                replacements: w.replacements.clone(),
                defs: w.defs.clone(),
            };
            assert!(
                trial
                    .resume_script(&mut w.sba_env, &format, Segment::PrecombatMain, c)
                    .is_err()
            );
            assert_eq!(
                trial.zones.contents(ZoneId::Command),
                w.zones.contents(ZoneId::Command)
            );
            assert_eq!(trial.game.state_hash(), w.game.state_hash());
        });
    }
}
