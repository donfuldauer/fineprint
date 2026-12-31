// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Companion uses the submitted main deck, including leaders, and an optional
//! private reveal before shuffling. Only the revealed card receives an outside identity.
use super::*;
use crate::choice::{
    ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceType, PendingChoiceRequest,
    ValidatorContract, ValidatorRule,
};
use crate::format::DeckSubmission;
use crate::objects::ManaValueContext;
use crate::zones::OutsidePool;
use fineprint_dsl::ability::AbilityAST;
use std::collections::BTreeSet;

impl World {
    // CR 702.139a, 702.139b.
    fn satisfies(&self, deck: &DeckSubmission, predicate: &str) -> bool {
        let condition = predicate.rsplit('.').next().unwrap_or_default();
        if condition == "min_plus_twenty" {
            return deck.main.iter().map(|e| u64::from(e.count)).sum::<u64>()
                >= u64::from(self.format.deck.min_main) + 20;
        }
        let mut seen = BTreeSet::new();
        let mut shared: Option<BTreeSet<String>> = None;
        for entry in &deck.main {
            let Some(def) = self.catalog.get(&entry.card_def_id) else {
                return false;
            };
            let Ok(c) =
                base_characteristics(def, &LayoutQuery::new(ZoneKind::Library), self.vocabulary)
            else {
                return false;
            };
            let mv = c.mana_value(ManaValueContext::OffStack);
            let land = c.card_types.contains("Land");
            let permanent = [
                "Artifact",
                "Battle",
                "Creature",
                "Enchantment",
                "Land",
                "Luminary",
            ]
            .iter()
            .any(|t| c.card_types.contains(*t));
            let matches = match condition {
                "even_mana_values" => mv % 2 == 0,
                "odd_mana_values" => land || mv % 2 != 0,
                "singleton_nonlands" => {
                    land || (entry.count == 1 && c.names.into_iter().all(|n| seen.insert(n)))
                }
                "permanents_mana_value_le_2" => !permanent || mv <= 2,
                "nonlands_mana_value_ge_3" => land || mv >= 3,
                "no_repeated_mana_symbols" => c.mana_cost.is_none_or(|cost| {
                    let mut symbols = BTreeSet::new();
                    cost.symbols().iter().all(|s| symbols.insert(s))
                }),
                "permanents_activated_abilities" => {
                    let activated = c.abilities.iter().any(|a| matches!(a, AbilityAST::Activated(_)));
                    let basic = ["Plains", "Island", "Swamp", "Mountain", "Forest"]
                        .iter().any(|s| c.subtypes.contains(*s));
                    !permanent || activated || (land && basic)
                }
                "shared_card_type" => {
                    if !land {
                        shared.get_or_insert_with(|| c.card_types.clone())
                            .retain(|s| c.card_types.contains(s));
                    }
                    shared.as_ref().is_none_or(|s| !s.is_empty())
                }
                _ => condition.strip_prefix("creatures_with_").is_some_and(|types| {
                    let all_types = c.abilities.iter().any(|a| {
                        matches!(a, AbilityAST::Keyword(k) if k.keyword.eq_ignore_ascii_case("Changeling"))
                    });
                    !c.card_types.contains("Creature") || all_types ||
                        types.split("_or_").any(|t| {
                            c.subtypes.iter().any(|s| s.eq_ignore_ascii_case(t))
                        })
                }),
            };
            if !matches {
                return false;
            }
        }
        !deck.main.is_empty()
    }

    // CR 103.2b, 702.139a, 702.139b.
    pub(in crate::api) fn register_companions(
        &mut self,
        p: PlayerId,
        deck: &DeckSubmission,
    ) -> Result<(), String> {
        // Handles are scoped to one private request. Do not advance the public
        // object sequence by the number of private candidates.
        let mut handles = self.ids.clone();
        let mut options = BTreeMap::new();
        for entry in &deck.sideboard {
            if let Some(face) = self
                .catalog
                .get(&entry.card_def_id)
                .filter(|d| !crate::format::persona_intrigue::supplementary(d))
                .and_then(|d| d.faces.first())
                && face.abilities.iter().any(|a| {
                    let AbilityAST::Keyword(k) = a else {
                        return false;
                    };
                    k.keyword.eq_ignore_ascii_case("Companion")
                        && k.params
                            .as_ref()
                            .and_then(|m| m.get("condition"))
                            .and_then(|v| v.as_str())
                            .is_some_and(|condition| self.satisfies(deck, condition))
                })
            {
                options.insert(
                    handles.issue().map_err(|e| e.to_string())?,
                    entry.card_def_id.clone(),
                );
            }
        }
        if !options.is_empty() {
            self.play.companion_options.insert(p, options);
        }
        Ok(())
    }

    // CR 103.2b, 702.139a.
    pub(super) fn choose_companions(
        &mut self,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        let mut order = self.game.turn_order().to_vec();
        if let Some(start) = order.iter().position(|&p| Some(p) == self.starting_player) {
            order.rotate_left(start);
        }
        for p in order {
            if !self.play.companion_options.contains_key(&p) {
                continue;
            }
            GameStartHost::before_decision(self, choices.next_request_id().get());
            if self.has_lost(p) {
                self.play.companion_options.remove(&p);
                continue;
            }
            let Some(options) = self.play.companion_options.get(&p) else {
                continue;
            };
            let eligible: Vec<_> = options.keys().copied().collect();
            let request = PendingChoiceRequest {
                request_id: choices.next_request_id(),
                chooser: p,
                choice_type: ChoiceType::PregameAction,
                reason: ChoiceReason {
                    cr: "103.2b".into(),
                    source: None,
                },
                min: 0,
                max: 1,
                hidden: true,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::SubmitPregame { objects: vec![] },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 0,
                    max: 1,
                    rule: ValidatorRule::Subset {
                        candidates: eligible.clone(),
                    },
                }),
                payload: ChoicePayload::PregameAction { eligible },
            };
            let response = choices.ask(request.clone())?;
            request.validate(&response).map_err(failure)?;
            let ChoiceResponse::SubmitPregame { objects } = response else {
                return Err(failure("expected companion selection".into()));
            };
            if let Some(key) = objects.first() {
                let name = options
                    .get(key)
                    .ok_or_else(|| failure("invalid companion".into()))?
                    .clone();
                let def = self
                    .catalog
                    .get(&name)
                    .ok_or_else(|| failure("missing companion".into()))?;
                // A revealed companion that is also a Lesson must represent
                // the same physical copy for both retrieval methods.
                if let Some(lessons) = self.play.lessons.get_mut(&p)
                    && let Some(index) = lessons.iter().position(|id| id == &name)
                {
                    lessons.remove(index);
                    if lessons.is_empty() {
                        self.play.lessons.remove(&p);
                    }
                }
                let card = self
                    .game
                    .issue_card_id()
                    .map_err(|e| failure(e.to_string()))?;
                Arc::make_mut(&mut self.defs).insert(card, def.clone());
                self.zones
                    .add_outside_card(p, OutsidePool::Companion, card)
                    .map_err(|e| failure(e.to_string()))?;
                let handle = self.ids.issue().map_err(|e| failure(e.to_string()))?;
                self.play.companions.insert(p, (handle, card));
                self.game
                    .player_mut(p)
                    .ok_or_else(|| failure("missing companion owner".into()))?
                    .set_designation("companion", crate::state::DesignationValue::Text(name));
            }
            self.play.companion_options.remove(&p);
        }
        Ok(())
    }

    // CR 116.2g, 702.139a.
    pub(super) fn can_take_companion(&self, p: PlayerId, id: ObjectId) -> bool {
        let Some(&(handle, card)) = self.play.companions.get(&p) else {
            return false;
        };
        if handle != id {
            return false;
        }
        if !self.format.leader.as_ref().is_some_and(|f| f.enabled) {
            return true;
        }
        let Some(face) = self.defs.get(&card).and_then(|d| d.faces.first()) else {
            return false;
        };
        !self.zones.all_object_ids().into_iter().any(|o| {
            self.zones.object(o).is_some_and(|obj| obj.owner == p)
                && self.face(o).is_some_and(|f| f.name == face.name)
        })
    }

    // CR 116.2g, 702.139a, 702.139c, 702.139d.
    pub(super) fn take_companion(&mut self, p: PlayerId, id: ObjectId) -> Result<(), Interrupt> {
        let &(_, card) = self
            .play
            .companions
            .get(&p)
            .filter(|&&(h, _)| h == id)
            .ok_or_else(|| failure("companion unavailable".into()))?;
        self.add_later(card);
        let object = self
            .zones
            .enter_from_outside(
                &mut self.ids,
                p,
                card,
                OutsidePool::Companion,
                MoveRequest::new(ZoneKind::Hand),
            )
            .map_err(|e| failure(e.to_string()))?;
        self.game
            .stamp_object(object, crate::layers::StampReason::EntersZone)
            .map_err(|e| failure(e.to_string()))?;
        self.play.companions.remove(&p);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{
        IRulesEngine, PlayerAction, RulesEngine,
        test_support::{P1, P2, config, defs},
    };
    use crate::casting::PayState;
    use crate::format::{DeckEntry, TimeoutPolicy};
    use crate::view::Viewer;

    /// REQ-NET-003, CR 103.2b, 702.139a.
    #[test]
    fn req_net_003_companion_private_candidates_and_public_reveal() {
        let mut cards = defs();
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.format.deck.max_sideboard = 1;
        cfg.starting_player = Some(P2);
        cfg.decks[1] = cfg.decks[0].clone();
        cards[2].faces[0].abilities = vec![
            serde_json::from_value(serde_json::json!({
                "kind":"KEYWORD","abilityId":"selection","keyword":"COMPANION",
                "params":{"condition":"test.condition.even_mana_values"}
            }))
            .unwrap(),
        ];
        cards[2] = cards[2].clone().seal().unwrap();
        let name = cards[2].card_def_id.clone();
        for d in &mut cfg.decks {
            d.sideboard.push(DeckEntry {
                card_def_id: name.clone(),
                count: 1,
            });
        }
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(cards);
        assert!(report.rejected.is_empty(), "{report:?}");
        let session = engine.create_match(cfg, 1).unwrap();
        let request = engine.get_pending_choice(session).unwrap().unwrap();
        assert_eq!(
            (request.chooser, request.hidden, request.max),
            (P2, true, 1)
        );
        let ChoicePayload::PregameAction { eligible } = request.payload else {
            panic!("expected a companion request")
        };
        for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
            let view = engine.get_player_view(session, viewer).unwrap();
            for (player, owner) in view.players.iter().zip([P1, P2]) {
                assert_eq!(player.hand_count, 0);
                let options = &player.designations.companion_options;
                assert_eq!(options.len(), usize::from(viewer == Viewer::Player(owner)));
                assert!(player.designations.companion.is_none());
            }
        }
        engine
            .submit_action(
                session,
                P2,
                PlayerAction::Respond {
                    request_id: request.request_id,
                    response: ChoiceResponse::SubmitPregame { objects: eligible },
                },
            )
            .unwrap();
        let save = engine.serialize_state(session).unwrap();
        let session = engine.deserialize_state(&save).unwrap();
        let view = engine.get_player_view(session, Viewer::Spectator).unwrap();
        assert_eq!(view.players[1].designations.companion.as_ref(), Some(&name));
        let r = engine.get_pending_choice(session).unwrap().unwrap();
        assert_eq!(r.chooser, P1);
        engine
            .submit_action(
                session,
                P1,
                PlayerAction::Respond {
                    request_id: r.request_id,
                    response: r.default_on_timeout,
                },
            )
            .unwrap();
        assert_eq!(
            engine
                .get_pending_choice(session)
                .unwrap()
                .unwrap()
                .choice_type,
            ChoiceType::MulliganDecision
        );
        let view = engine.get_player_view(session, Viewer::Player(P1)).unwrap();
        assert!(view.players[0].designations.companion.is_none());
        assert!(view.players[0].designations.companion_options.is_empty());
    }

    /// REQ-DSL-014, CR 116.2g, 702.139b, 702.139d.
    #[test]
    fn req_dsl_014_companion_includes_leaders_and_costs_three_once() {
        let (mut w, source) = super::super::host_tests::world(1, 0);
        let mut cards = defs();
        cards[1].faces[0].mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{3}").unwrap());
        let mut deck = config(TimeoutPolicy::AutoPass).decks.remove(0);
        deck.command_zone.push(cards[1].card_def_id.clone());
        let name = cards[2].card_def_id.clone();
        w.catalog = Arc::new(
            cards
                .into_iter()
                .map(|d| (d.card_def_id.clone(), d))
                .collect(),
        );
        assert!(w.satisfies(&deck, "even_mana_values"));
        deck.main.push(DeckEntry {
            card_def_id: deck.command_zone[0].clone(),
            count: 1,
        });
        assert!(!w.satisfies(&deck, "even_mana_values"));
        assert!(!w.satisfies(&deck, "unknown"));
        let option = w.ids.clone().issue().unwrap();
        w.play
            .companion_options
            .insert(P1, BTreeMap::from([(option, name)]));
        let mut session =
            crate::choice::ChoiceSession::start(w, |w, ctx| w.choose_companions(ctx)).unwrap();
        let id = session.pending().unwrap().request_id;
        session
            .submit(
                id,
                ChoiceResponse::SubmitPregame {
                    objects: vec![option],
                },
            )
            .unwrap();
        let crate::choice::Status::Done { state, .. } = session.status() else {
            panic!("expected companion reveal")
        };
        let mut w = state.clone();
        let (object, card) = w.play.companions[&P1];
        assert_eq!(w.zones.object_of_card(card), None);
        let action = ChoiceResponse::SpecialAction {
            object,
            kind: "COMPANION".into(),
        };
        w.game.set_active_player(Some(P1)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(P1).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        for _ in 0..3 {
            assert!(!w.priority_actions(P1).contains(&action));
            w.mana_pool_mut(P1).add(crate::mana::ManaUnit::new(
                crate::mana::ManaType::Green,
                source,
            ));
        }
        assert!(w.priority_actions(P1).contains(&action));
        assert!(!w.priority_actions(P2).contains(&action));
        w.take_action(P1, &action, &mut ChoiceContext::auto_default())
            .unwrap();
        assert!(w.mana_pool(P1).is_empty());
        assert!(w.play.stack.is_empty());
        assert!(w.play.companions.is_empty());
        assert!(!w.can_take_companion(P1, object));
        assert_eq!(
            w.zones.contents(ZoneId::Hand(P1)),
            vec![w.zones.object_of_card(card).unwrap()]
        );
    }
}
