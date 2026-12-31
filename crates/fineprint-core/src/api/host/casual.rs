// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Optional pregame command layouts and public ante (REQ-OBJ-002, REQ-ZONE-001).
use super::*;
use crate::choice::{
    ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceType, DefinitionError, MAX_CARD_NAME_BYTES,
    PendingChoiceRequest, ValidatorContract, ValidatorRule,
};
use crate::format::persona_intrigue::SECRET_NAME_KEYS;
use crate::layers::StampReason;
use crate::memory::ChoiceValue;
use crate::zones::OutsidePool;
use fineprint_dsl::card::LayoutBehavior;

fn err(e: impl std::fmt::Debug) -> Interrupt {
    failure(format!("optional setup: {e:?}"))
}

impl World {
    // CR 902.4, 902.5. Exactly one persona per player was checked at registration.
    pub(super) fn persona_modifiers(&self, p: PlayerId) -> (i32, i64) {
        if self.format.format_id != "persona" {
            return (0, 0);
        }
        self.zones
            .contents(ZoneId::Command)
            .into_iter()
            .find_map(|id| {
                let o = self.zones.object(id)?;
                let d = self.defs.get(&o.card)?;
                let f = d.faces.first()?;
                (o.owner == p && d.layout == LayoutBehavior::Persona).then_some((
                    i32::try_from(f.hand_modifier.unwrap_or_default()).unwrap_or_default(),
                    f.life_modifier.unwrap_or_default(),
                ))
            })
            .unwrap_or_default()
    }

    pub(super) fn setup_variants(&mut self, c: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        if matches!(self.format.format_id.as_str(), "persona" | "intrigue") {
            // CR 902.3, 905.4. Sideboard command layouts are selected at submission.
            for p in self.game.turn_order().to_vec() {
                for card in self.zones.outside_cards(p, OutsidePool::Sideboard) {
                    let Some(d) = self
                        .defs
                        .get(&card)
                        .filter(|d| crate::format::persona_intrigue::supplementary(d))
                    else {
                        continue;
                    };
                    let names = crate::format::persona_intrigue::secret_names(d);
                    let id = self
                        .zones
                        .enter_from_outside(
                            &mut self.ids,
                            p,
                            card,
                            OutsidePool::Sideboard,
                            MoveRequest {
                                face_down: names != 0,
                                ..MoveRequest::new(ZoneKind::Command)
                            },
                        )
                        .map_err(err)?;
                    self.game
                        .stamp_object(id, StampReason::GameStart)
                        .map_err(err)?;
                    if names != 0 {
                        self.play
                            .knowledge
                            .add_known(&self.zones, id, p)
                            .map_err(err)?;
                        self.choose_agenda(c, id, p, names)?;
                    }
                }
            }
            self.refresh_supplements()?;
        }
        if self.format.ante {
            // CR 407.2, 407.4. The owner contributes exactly one card after
            // choosing the starting player. No RNG draws in disabled formats.
            for p in self.game.turn_order().to_vec() {
                let library = self.zones.contents(ZoneId::Library(p));
                let index = self
                    .game
                    .prng_mut()
                    .next_bounded(library.len() as u64)
                    .and_then(|i| usize::try_from(i).ok())
                    .ok_or_else(|| failure("empty ante deck".into()))?;
                self.ante_object(library[index], p)?;
            }
        }
        Ok(())
    }

    fn ante_object(&mut self, old: ObjectId, p: PlayerId) -> Result<(), Interrupt> {
        let err = |e: &dyn std::fmt::Display| failure(e.to_string());
        let o = self
            .zones
            .object(old)
            .copied()
            .ok_or_else(|| failure("missing ante object".into()))?;
        if o.owner != p {
            return Err(failure("only an owner may ante".into()));
        }
        let new = self.ids.issue().map_err(|e| err(&e))?;
        self.zones.fold_component(old).map_err(|e| err(&e))?;
        self.game.forget_object_stamps(old);
        self.game
            .stamp_object(new, StampReason::EntersZone)
            .map_err(|e| err(&e))?;
        self.play.ante.insert(new, o.card, p);
        Ok(())
    }

    /// CR 407.2. An instruction antes a card of a library. Nothing happens in a game without ante.
    pub(super) fn ante_from_library(&mut self, id: ObjectId) -> Result<(), Interrupt> {
        let object = self.zones.object(id).copied();
        match object {
            Some(o) if self.format.ante && matches!(o.zone, ZoneId::Library(_)) => {
                self.ante_object(id, o.owner)
            }
            _ => Ok(()),
        }
    }

    /// The names CR 702.106a offers, the same for every player.
    pub(in crate::api) fn agenda_names(&self) -> std::collections::BTreeSet<String> {
        self.registered_face_names(None)
    }

    // CR 201.4. A name is eligible if the face bearing it meets
    // the restriction, even when the other face has different types.
    pub(in crate::api) fn registered_face_names(
        &self,
        filter: Option<&fineprint_dsl::expr::PredicateAST>,
    ) -> std::collections::BTreeSet<String> {
        self.catalog
            .values()
            .filter(|d| !matches!(d.layout, LayoutBehavior::Token | LayoutBehavior::DfcToken))
            .flat_map(|d| d.faces.iter())
            .filter(|face| {
                filter.is_none_or(|p| {
                    fineprint_dsl::choice::face_fits(p, &face.card_types, &face.supertypes)
                })
            })
            .map(|face| face.name.clone())
            .filter(|n| {
                !n.trim().is_empty()
                    && n.len() <= MAX_CARD_NAME_BYTES as usize
                    && !n.chars().any(char::is_control)
            })
            .collect()
    }

    // CR 702.106a-d. Keep the choice with the command object, never in a public log.
    fn choose_agenda(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
        p: PlayerId,
        count: usize,
    ) -> Result<(), Interrupt> {
        let mut legal = self.agenda_names();
        for key in SECRET_NAME_KEYS.into_iter().take(count) {
            let Some(default) = legal.first().cloned() else {
                // Too few names are registered. The match begins all the same.
                self.report_definition(
                    &DefinitionError::new("not enough distinct card names").of_object(Some(id)),
                );
                return Ok(());
            };
            let request = PendingChoiceRequest {
                request_id: c.next_request_id(),
                chooser: p,
                choice_type: ChoiceType::ChooseCardName,
                reason: ChoiceReason {
                    cr: "702.106a".into(),
                    source: Some(id),
                },
                min: 1,
                max: 1,
                hidden: true,
                reveal_to: vec![p],
                default_on_timeout: ChoiceResponse::SubmitCardName { name: default },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 1,
                    max: 1,
                    rule: ValidatorRule::CardName {
                        max_bytes: MAX_CARD_NAME_BYTES,
                    },
                }),
                payload: ChoicePayload::ChooseCardName,
            };
            let ChoiceResponse::SubmitCardName { name } = c.ask(request)? else {
                return Err(failure("expected card name".into()));
            };
            if !legal.remove(&name) {
                return Err(super::refused(c, "expected a distinct registered name"));
            }
            self.memories
                .get_mut_or_default(id)
                .set_choice(key, ChoiceValue::CardName(name));
        }
        Ok(())
    }

    pub(super) fn agenda(&self, id: ObjectId, p: PlayerId) -> bool {
        self.zones.object(id).is_some_and(|o| {
            o.zone == ZoneId::Command
                && o.owner == p
                && o.face_down
                && self
                    .defs
                    .get(&o.card)
                    .is_some_and(|d| d.layout == LayoutBehavior::Intrigue)
        })
    }

    // CR 116.2j, 613.7j. No new zone object and no spell on the stack.
    pub(super) fn turn_agenda(&mut self, id: ObjectId, p: PlayerId) -> Result<(), Interrupt> {
        if !self.agenda(id, p) {
            return Err(failure("no hidden agenda".into()));
        }
        self.zones.reveal_command(id);
        self.game
            .stamp_object(id, StampReason::SpecialCardTurnedFaceUp)
            .map_err(err)?;
        self.play
            .knowledge
            .reveal_to_all(&self.zones, id)
            .map_err(err)?;
        self.refresh_supplements()
    }

    // CR 702.106e. Mandatory disclosure is a reveal of the card, not
    // turning it up, and does not disclose the linked secret names.
    fn concealed_agendas(&self, p: PlayerId) -> Vec<String> {
        self.zones
            .contents(ZoneId::Command)
            .into_iter()
            .filter(|&id| self.agenda(id, p))
            .filter_map(|id| {
                Some(
                    self.defs
                        .get(&self.zones.object(id)?.card)?
                        .card_def_id
                        .clone(),
                )
            })
            .collect()
    }

    pub(super) fn record_agendas(&mut self, p: PlayerId) {
        let cards = self.concealed_agendas(p);
        if !cards.is_empty() {
            self.play.agenda_reveals.insert(p, cards);
        }
    }

    pub(in crate::api) fn agenda_reveals(&self) -> BTreeMap<String, Vec<String>> {
        let mut public: BTreeMap<_, _> = self
            .play
            .agenda_reveals
            .iter()
            .map(|(&p, cards)| (crate::view::player_wire(p), cards.clone()))
            .collect();
        if self.game_over.is_some() && self.format.format_id == "intrigue" {
            for &p in self.game.turn_order() {
                let cards = self.concealed_agendas(p);
                if !cards.is_empty() {
                    public.insert(crate::view::player_wire(p), cards);
                }
            }
        }
        public
    }

    pub(in crate::api) fn ante_view(&self) -> Vec<crate::view::AnteCardView> {
        let winner = self
            .game_over
            .as_ref()
            .and_then(|g| match g.winners.as_slice() {
                [p] => Some(*p),
                _ => None,
            });
        self.play.ante.view(&self.defs, winner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{
        IRulesEngine, MatchConfig, MatchSessionId, PlayerAction, RulesEngine,
        test_support::{GREEN, P1, P2, config, deck_of, engine, play, variant},
    };
    use crate::format::{DeckEntry, TimeoutPolicy, preset};
    use crate::view::Viewer;
    use fineprint_dsl::card::{ColorBitmask, SupportStatus};
    use serde_json::json;

    const ID: &str = "test.auxiliary";

    fn game(mode: &str, keyword: Option<&str>) -> (RulesEngine, MatchConfig) {
        let mut e = engine();
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.format = preset(mode).unwrap();
        cfg.format.deck.min_main = 5;
        cfg.format.deck.max_copies = 30;
        cfg.starting_player = Some(P1);
        let mut deck = deck_of(GREEN, 15);
        if mode != "ante" || keyword.is_some() {
            let mut d = variant(ID, SupportStatus::AutoParsed);
            let face = &mut d.faces[0];
            face.name = ID.into();
            if mode != "ante" {
                d.color_identity = ColorBitmask::NONE;
                face.power = None;
                face.toughness = None;
                face.mana_cost = None;
                if mode == "persona" {
                    d.layout = LayoutBehavior::Persona;
                    face.card_types = vec!["Persona".into()];
                    face.life_modifier = Some(-3);
                    face.hand_modifier = Some(1);
                } else {
                    d.layout = LayoutBehavior::Intrigue;
                    face.card_types = vec!["Intrigue".into()];
                }
            }
            if let Some(keyword) = keyword {
                face.abilities = vec![
                    serde_json::from_value(json!({
                        "kind":"KEYWORD","abilityId":"agenda","keyword":keyword
                    }))
                    .unwrap(),
                ];
            }
            let report = e.register_card_definitions(vec![d.seal().unwrap()]);
            assert!(report.rejected.is_empty(), "{report:?}");
            deck.sideboard.push(DeckEntry {
                card_def_id: ID.into(),
                count: 1,
            });
        }
        cfg.decks = vec![deck; if mode == "intrigue" { 3 } else { 2 }];
        (e, cfg)
    }

    fn respond(e: &mut RulesEngine, id: MatchSessionId, response: ChoiceResponse) {
        let q = e.get_pending_choice(id).unwrap().unwrap();
        e.submit_action(
            id,
            q.chooser,
            PlayerAction::Respond {
                request_id: q.request_id,
                response,
            },
        )
        .unwrap();
    }

    /// REQ-OBJ-002, CR 103.4b, 103.5a.
    #[test]
    fn req_obj_002_persona_opening_and_redraw() {
        let (mut e, mut cfg) = game("persona", None);
        let id = e.create_match(cfg.clone(), 1).unwrap();
        let v = e.get_player_view(id, Viewer::Spectator).unwrap();
        assert_eq!(v.zones.command.len(), 2);
        for seat in v.players {
            assert_eq!((seat.life, seat.max_hand_size, seat.hand_count), (17, 8, 8));
        }
        respond(&mut e, id, ChoiceResponse::TakeMulligan);
        play(&mut e, id, 1);
        assert_eq!(e.live_cards(id, P1).1.len(), 8);
        cfg.decks[0].sideboard[0].count = 2;
        assert!(e.create_match(cfg.clone(), 1).is_err());
        cfg.decks[0].sideboard.clear();
        assert!(e.create_match(cfg, 1).is_err());
    }

    /// REQ-ZONE-001, CR 407.2, 400.2.
    #[test]
    fn req_zone_001_public_ante_replay_and_award() {
        let (mut e, mut cfg) = game("ante", Some("ANTE_ONLY"));
        let id = e.create_match(cfg.clone(), 7).unwrap();
        let v = e.get_player_view(id, Viewer::Spectator).unwrap();
        assert_eq!(v.zones.ante.len(), 2);
        assert_ne!(v.zones.ante[0].owner_id, v.zones.ante[1].owner_id);
        for p in [P1, P2] {
            let (library, hand) = e.live_cards(id, p);
            assert_eq!((library.len(), hand.len()), (7, 7));
            assert_eq!(
                v.zones.ante,
                e.get_player_view(id, Viewer::Player(p)).unwrap().zones.ante
            );
        }
        let copy = e
            .deserialize_state(&e.serialize_state(id).unwrap())
            .unwrap();
        assert_eq!(
            v.zones.ante,
            e.get_player_view(copy, Viewer::Spectator)
                .unwrap()
                .zones
                .ante
        );
        e.concede(id, P1).unwrap();
        let awarded = e.get_player_view(id, Viewer::Spectator).unwrap().zones.ante;
        assert_eq!(awarded.len(), 2);
        assert!(awarded.iter().all(|c| c.owner_id == "PLAYER_2"));
        cfg.format.ante = false;
        assert!(e.create_match(cfg.clone(), 7).is_err());
        for deck in &mut cfg.decks {
            deck.sideboard.clear();
        }
        let plain = e.create_match(cfg, 7).unwrap();
        assert!(
            e.get_player_view(plain, Viewer::Spectator)
                .unwrap()
                .zones
                .ante
                .is_empty()
        );
    }

    /// REQ-OBJ-002, CR 702.106a, 702.106b, 702.106c, 116.2j.
    #[test]
    fn req_obj_002_private_agenda_and_special_action() {
        for (keyword, count) in [("HIDDEN_AGENDA", 1), ("DOUBLE_AGENDA", 2)] {
            let (mut e, cfg) = game("intrigue", Some(keyword));
            let id = e.create_match(cfg, 3).unwrap();
            let q = e.get_pending_choice(id).unwrap().unwrap();
            assert!(q.hidden);
            assert_eq!(q.choice_type, ChoiceType::ChooseCardName);
            play(&mut e, id, 3 * count + 3);
            let id = e
                .deserialize_state(&e.serialize_state(id).unwrap())
                .unwrap();
            for viewer in [Viewer::Spectator, Viewer::Player(P2), Viewer::Player(P1)] {
                let v = e.get_player_view(id, viewer).unwrap();
                let card = v
                    .zones
                    .command
                    .iter()
                    .find(|c| c.owner_id == "PLAYER_1")
                    .unwrap();
                if viewer == Viewer::Player(P1) {
                    assert_eq!(card.card_def_id.as_deref(), Some(ID));
                    assert_eq!(card.memory.len(), count);
                    if count == 2 {
                        assert_ne!(card.memory["chosenName"], card.memory["chosenName2"]);
                    }
                } else {
                    assert!(card.card_def_id.is_none());
                    assert!(card.memory.is_empty());
                }
            }
            let q = e.get_pending_choice(id).unwrap().unwrap();
            assert_eq!(q.chooser, P1);
            let ChoicePayload::PriorityAction { actions, .. } = q.payload else {
                panic!("{q:?}")
            };
            let action=actions.into_iter().find(|a| matches!(a,ChoiceResponse::SpecialAction{kind,..} if kind=="TURN_INTRIGUE_FACE_UP")).unwrap();
            respond(&mut e, id, action);
            let v = e.get_player_view(id, Viewer::Spectator).unwrap();
            assert_eq!(
                v.zones
                    .command
                    .iter()
                    .filter(|c| c.card_def_id.is_some() && c.memory.len() == count)
                    .count(),
                1
            );
            assert_eq!(e.get_pending_choice(id).unwrap().unwrap().chooser, P1);
            e.concede(id, P2).unwrap();
            let v = e.get_player_view(id, Viewer::Spectator).unwrap();
            assert_eq!(v.zones.agenda_reveals["PLAYER_2"], [ID]);
            assert_eq!(v.zones.agenda_reveals.len(), 1);
            e.concede(id, P1).unwrap();
            let v = e.get_player_view(id, Viewer::Spectator).unwrap();
            assert_eq!(v.zones.agenda_reveals["PLAYER_3"], [ID]);
            assert_eq!(v.zones.agenda_reveals.len(), 2);
        }
    }
}
