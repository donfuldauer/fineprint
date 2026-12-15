// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Supplementary artifacts and sector designations (REQ-OBJ-002, REQ-SBA-001).
use super::*;
use crate::choice::ChoicePayload;
use crate::format::ext_unset::{contraption, enabled};
use crate::state::DesignationValue;
use fineprint_dsl::ability::{AbilityAST, EventKind};

// Unstable mechanics guide (2017-11-13). Augment is a revealed
// hand activation. Countering it does not move the card to the stack.
pub(super) fn augment(script: &[fineprint_dsl::effect::Instruction]) -> bool {
    script.iter().any(|i|matches!(i,fineprint_dsl::effect::Instruction::NativeEffect(n) if n.id=="native.action.augment"))
}
impl World {
    pub(super) fn can_augment(&self, target: ObjectId) -> bool {
        enabled(&self.format)
            && self
                .permanents
                .get(target)
                .is_some_and(|p| p.designation("augmented").is_none())
            && self.combat_object(target).is_some_and(|e| {
                e.characteristics.card_types.contains("Creature")
                    && e.characteristics
                        .abilities
                        .iter()
                        .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword=="HOST"))
            })
    }
    pub(super) fn join_host(
        &mut self,
        source: ObjectId,
        target: ObjectId,
    ) -> Result<(), Interrupt> {
        if self.can_augment(target)
            && self
                .zones
                .object(source)
                .is_some_and(|o| matches!(o.zone, ZoneId::Hand(_)))
        {
            crate::effects::StateHost::merge(self, source, target, false)
                .map_err(Interrupt::Error)?;
            self.permanents
                .set_designation(target, "augmented", DesignationValue::Flag)
                .map_err(|e| failure(e.to_string()))?;
        }
        Ok(())
    }
    // CR 718.2 and 701.51a–c. A uniform shuffle of the union preserves
    // independent uniform order in each disjoint subsequence.
    pub(super) fn open_supplement(
        &mut self,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        machine: bool,
        assembler: Option<ObjectId>,
    ) -> Result<(), Interrupt> {
        if !enabled(&self.format) {
            return Ok(());
        }
        let Some(deck) = self.play.variants.decks.get_mut(&p) else {
            return Ok(());
        };
        let Some(index) = deck
            .iter()
            .rposition(|id| self.defs.get(id).is_some_and(|d| contraption(d) == machine))
        else {
            return Ok(());
        };
        let card = deck.remove(index);
        self.zones.special_backs.insert(card, machine);
        let object = self
            .zones
            .create_object(&mut self.ids, card, p, MoveRequest::new(ZoneKind::Command))
            .map_err(|e| failure(e.to_string()))?;
        self.game
            .stamp_object(object, crate::layers::StampReason::EntersZone)
            .map_err(|e| failure(e.to_string()))?;
        self.put_onto_battlefield(c, p, object)?;
        if let Some(id) = self
            .zones
            .object_of_card(card)
            .filter(|id| self.permanents.get(*id).is_some())
        {
            if machine {
                let n = replacement::text(
                    c,
                    p,
                    id,
                    "Sprocket",
                    vec!["1".into(), "2".into(), "3".into()],
                )?;
                self.permanents
                    .set_designation(id, "sprocket", DesignationValue::Text(n))
                    .map_err(|e| failure(e.to_string()))?;
            }
            let label = if machine {
                "ASSEMBLED"
            } else {
                "ATTRACTION_OPENED"
            };
            let mut event = variants::occurrence(EventKind::DesignationGained, p, id, label);
            if let Some(source) = assembler {
                event = event.with_field("assembler", crate::triggers::EventField::Object(source));
            }
            self.detect_events(&[event])?;
        }
        Ok(())
    }

    fn artifacts(&self, p: PlayerId, subtype: &str) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.combat_object(id).is_some_and(|e| {
                    e.controller == Some(p) && e.characteristics.subtypes.contains(subtype)
                })
            })
            .collect()
    }

    // CR 701.52a, 702.159a. One shared roll. Every matching visit
    // triggers through the ordinary APNAP and response windows.
    pub(super) fn visit_roll(&mut self, p: PlayerId) -> Result<(), Interrupt> {
        if !enabled(&self.format) {
            return Ok(());
        }
        let n = self.game.prng_mut().next_bounded(6).unwrap_or_default() + 1;
        let label = format!("VISIT_{n}");
        let events = self
            .artifacts(p, "Attraction")
            .into_iter()
            .map(|id| variants::occurrence(EventKind::RolledDie, p, id, &label))
            .collect::<Vec<_>>();
        self.detect_events(&events)
    }
    // CR 505.5. Only precombat main has the turn-based roll.
    pub(super) fn unset_phase(&mut self, phase: Phase) -> Result<(), Interrupt> {
        if enabled(&self.format)
            && phase == Phase::PrecombatMain
            && let Some(p) = self.game.turn().active_player()
            && !self.artifacts(p, "Attraction").is_empty()
        {
            self.visit_roll(p)?
        }
        Ok(())
    }
    // Official Unstable mechanics: advance once on upkeep, starting at 3.
    pub(super) fn unset_step(&mut self, step: Step) {
        if enabled(&self.format) && step == Step::Upkeep {
            self.play.variants.upkeep = self.game.turn().active_player();
        }
    }
    fn crank(&mut self, c: &mut ChoiceContext<'_>, p: PlayerId) -> Result<(), Interrupt> {
        let ids = self.artifacts(p, "Contraption");
        if ids.is_empty() {
            return Ok(());
        }
        let current = self.play.variants.cranks.entry(p).or_insert(3);
        *current = *current % 3 + 1;
        let lit = DesignationValue::Text(current.to_string());
        let mut events = Vec::new();
        for id in ids {
            if self
                .permanents
                .get(id)
                .and_then(|x| x.designation("sprocket"))
                == Some(&lit)
                && replacement::ask(
                    c,
                    p,
                    id,
                    ChoicePayload::ChooseOptionalTrigger {
                        description: "Crank this Contraption?".into(),
                    },
                    ChoiceResponse::No,
                )? == ChoiceResponse::Yes
            {
                events.push(variants::occurrence(
                    EventKind::DesignationGained,
                    p,
                    id,
                    "CRANK",
                ));
            }
        }
        self.detect_events(&events)
    }
    // CR 704.5u, 702.158b–c. Sector is an object designation, never copied.
    pub(super) fn unset_sba(&mut self, c: &mut ChoiceContext<'_>) -> Result<bool, Interrupt> {
        if !enabled(&self.format) {
            return Ok(false);
        }
        if let Some(p) = self.play.variants.upkeep.take() {
            self.crank(c, p)?;
        }
        let mut owners = std::collections::BTreeSet::new();
        let mut missing: BTreeMap<PlayerId, Vec<ObjectId>> = BTreeMap::new();
        for id in self.permanents.ids() {
            let Some(e) = self.combat_object(id) else {
                continue;
            };
            let Some(p) = e.controller else { continue };
            if e.characteristics
                .abilities
                .iter()
                .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword=="SPACE_SCULPTOR"))
            {
                owners.insert(p);
            }
            if e.characteristics.card_types.contains("Creature")
                && self
                    .permanents
                    .get(id)
                    .is_some_and(|o| o.designation("sector").is_none())
            {
                missing.entry(p).or_default().push(id);
            }
        }
        let mut changed = false;
        if owners.is_empty() {
            for id in self.permanents.ids() {
                if self
                    .permanents
                    .get(id)
                    .is_some_and(|o| o.designation("sector").is_some())
                {
                    self.permanents
                        .clear_designation(id, "sector")
                        .map_err(|e| failure(e.to_string()))?;
                    changed = true;
                }
            }
            return Ok(changed);
        }
        let mut order = self.game.turn_order().to_vec();
        if let Some(pos) = order
            .iter()
            .position(|p| Some(*p) == self.game.turn().active_player())
        {
            order.rotate_left(pos);
        }
        order.sort_by_key(|p| owners.contains(p));
        for p in order {
            for id in missing.remove(&p).unwrap_or_default() {
                let sector = replacement::text(
                    c,
                    p,
                    id,
                    "Sector",
                    vec!["alpha".into(), "beta".into(), "gamma".into()],
                )?;
                self.permanents
                    .set_designation(id, "sector", DesignationValue::Text(sector))
                    .map_err(|e| failure(e.to_string()))?;
                changed = true;
            }
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::{with_choices, world};
    use crate::api::test_support::{P1, P2, defs};
    use crate::choice::{ChoiceSession, Status};
    use crate::format::{CardCatalog, CardFacts, DeckSubmission, ext_unset};
    use fineprint_dsl::card::LayoutBehavior;
    use serde_json::json;

    fn ride(n: usize) -> CardDefinitionDSL {
        let mut d = defs().remove(0);
        d.layout = LayoutBehavior::Attraction;
        let f = &mut d.faces[0];
        f.name = format!("Synthetic wheel {n}");
        f.card_types = vec!["Artifact".into()];
        f.subtypes = vec!["Attraction".into()];
        f.abilities=(1..=6).map(|n|serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":format!("light{n}"),"trigger":{"mode":"EVENT","event":{"kind":"ROLLED_DIE","subject":{"ref":"SELF"},"filters":{"variant":format!("VISIT_{n}")}}},"effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]})).unwrap()).collect();
        d
    }
    #[test]
    fn req_obj_002_deck_policy() {
        use crate::format::{
            BanList, BanListRef, BanListSource, DeckEntry, DeckIssueCode, validate_deck,
        };
        struct Catalog(BTreeMap<String, CardDefinitionDSL>);
        impl BanListSource for Catalog {
            fn ban_list(&self, _: &BanListRef) -> Option<&BanList> {
                None
            }
        }
        impl CardCatalog for Catalog {
            fn card_facts(&self, id: &str) -> Option<CardFacts> {
                self.0.get(id).map(|_| CardFacts {
                    support_status: fineprint_dsl::card::SupportStatus::Verified,
                    digital_only: false,
                    is_basic_land: false,
                })
            }
            fn definition(&self, id: &str) -> Option<&CardDefinitionDSL> {
                self.0.get(id)
            }
        }
        let catalog = Catalog((0..10).map(|i| (i.to_string(), ride(i))).collect());
        let mut deck = DeckSubmission {
            main: vec![],
            sideboard: vec![],
            command_zone: catalog.0.keys().cloned().collect(),
        };
        assert!(ext_unset::validate(&deck, &catalog).is_ok());
        deck.command_zone.pop();
        assert!(ext_unset::validate(&deck, &catalog).is_err());
        deck.command_zone.push("1".into());
        assert!(ext_unset::validate(&deck, &catalog).is_err());
        deck.command_zone.clear();
        deck.main.push(DeckEntry {
            card_def_id: "0".into(),
            count: 1,
        });
        for format in [crate::format::multiplayer(), ext_unset::preset()] {
            let result = validate_deck(&deck, &format, &catalog, &catalog);
            assert!(result.errors.iter().any(
                |e| e.code == DeckIssueCode::NotLegal && e.card_def_id.as_deref() == Some("0")
            ));
        }
    }
    #[test]
    fn req_obj_002_visit_and_junkyard() {
        let (mut w, _) = world(1, 0);
        w.format = Arc::new(ext_unset::preset());
        let card = w.game.issue_card_id().unwrap();
        Arc::make_mut(&mut w.defs).insert(card, ride(1));
        w.play.variants.decks.insert(P1, vec![card]);
        with_choices(w, |w, c| {
            w.open_supplement(c, P1, false, None).unwrap();
            let id = w.zones.object_of_card(card).unwrap();
            assert!(w.permanents.get(id).is_some());
            w.visit_roll(P2).unwrap();
            assert!(w.play.waiting.is_empty());
            w.visit_roll(P1).unwrap();
            assert_eq!(w.play.waiting.len(), 1);
            w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            assert!(
                w.zones
                    .contents(ZoneId::Command)
                    .contains(&w.zones.object_of_card(card).unwrap())
            );
            w.open_supplement(c, P1, false, None).unwrap();
            assert!(w.artifacts(P1, "Attraction").is_empty());
        });
    }
    #[test]
    fn req_sba_001_sector_order() {
        let (mut w, id) = world(1, 0);
        w.format = Arc::new(ext_unset::preset());
        let p2 = w.zones.contents(ZoneId::Library(P2))[0];
        let mut d = ride(0);
        d.layout = LayoutBehavior::Normal;
        let f = &mut d.faces[0];
        f.card_types = vec!["Creature".into()];
        f.subtypes.clear();
        f.abilities.clear();
        Arc::make_mut(&mut w.defs).insert(w.zones.object(p2).unwrap().card, d.clone());
        d.faces[0].abilities.push(serde_json::from_value(json!({"kind":"KEYWORD","keyword":"SPACE_SCULPTOR","abilityId":"sector","params":{}})).unwrap());
        Arc::make_mut(&mut w.defs).insert(w.zones.object(id).unwrap().card, d);
        let p2 = w
            .move_card(p2, ZoneKind::Battlefield, Some(P2), ZoneChangeCause::Other)
            .unwrap();
        let mut session =
            ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| w.unset_sba(c))
                .unwrap();
        for p in [P2, P1] {
            let request = session.pending().unwrap();
            assert_eq!(request.chooser, p);
            session.submit_default(request.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("extra choice")
        };
        assert_eq!(
            state.permanents.get(p2).unwrap().designation("sector"),
            Some(&DesignationValue::Text("alpha".into()))
        );
    }

    #[test]
    fn req_obj_002_augment_join_requires_live_unaugmented_host() {
        let (mut w, target) = world(1, 1);
        let source = w.zones.contents(ZoneId::Hand(P1))[0];
        let mut d = defs().remove(0);
        let f = &mut d.faces[0];
        f.card_types = vec!["Creature".into()];
        f.subtypes.clear();
        f.abilities = vec![
            serde_json::from_value(json!({
                "kind":"KEYWORD", "keyword":"HOST", "abilityId":"host", "params":{}
            }))
            .unwrap(),
        ];
        Arc::make_mut(&mut w.defs).insert(w.zones.object(target).unwrap().card, d);
        assert!(!w.can_augment(target));
        w.format = Arc::new(ext_unset::preset());
        assert!(w.can_augment(target));
        w.join_host(source, source).unwrap();
        assert_eq!(w.zones.object(source).unwrap().zone, ZoneId::Hand(P1));
        w.join_host(source, target).unwrap();
        assert!(w.zones.object(source).is_none());
        assert_eq!(w.permanents.get(target).unwrap().components.len(), 2);
        assert!(!w.can_augment(target));
    }

    // CR 701.45a. REQ-DSL-014, REQ-DSL-015. Same procedure, distinct replay keys.
    #[test]
    fn req_dsl_015_assemble_both_spellings_choose_once_and_record() {
        use fineprint_dsl::effect::{Instruction, NativeEffectAST};
        for player in [P1, P2] {
            for id in [
                "native.action.assemble",
                "native.action.assemble_a_contraption",
            ] {
                let (mut w, source) = world(1, 0);
                w.format = Arc::new(ext_unset::preset());
                let mut d = ride(0);
                d.layout = LayoutBehavior::Normal;
                d.faces[0].subtypes = vec!["Contraption".into()];
                d.faces[0].abilities.clear();
                let card = w.game.issue_card_id().unwrap();
                Arc::make_mut(&mut w.defs).insert(card, d);
                w.play.variants.decks.insert(player, vec![card]);
                let mut session =
                    ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                        let mut ctx = crate::interp::EvalContext::new(player);
                        ctx.source = Some(source);
                        let i = Instruction::NativeEffect(NativeEffectAST::new(id, 1));
                        w.instruction(c, &ctx, &i)?;
                        w.instruction(c, &ctx, &i)
                    })
                    .unwrap();
                let sprocket = session.pending().unwrap();
                assert_eq!(sprocket.chooser, player);
                session.submit_default(sprocket.request_id).unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("empty deck prompted")
                };
                let object = state.zones.object_of_card(card).unwrap();
                let permanent = state.permanents.get(object).unwrap();
                assert_eq!(permanent.controller(), player);
                assert_eq!(
                    permanent.designation("sprocket"),
                    Some(&DesignationValue::Text("1".into()))
                );
                assert!(state.play.variants.cranks.is_empty());
                let records = state.game.native_records();
                assert_eq!(records.len(), 2);
                assert!(
                    records
                        .iter()
                        .all(|r| r.key == crate::native::NativeKey::new(id, 1))
                );
            }
        }
    }

    #[test]
    fn req_obj_002_sprocket_choice_and_crank() {
        let (mut w, _) = world(1, 0);
        w.format = Arc::new(ext_unset::preset());
        let mut d = ride(0);
        d.layout = LayoutBehavior::Normal;
        let f = &mut d.faces[0];
        f.subtypes = vec!["Contraption".into()];
        f.abilities =
            vec![serde_json::from_value(json!({
            "kind":"TRIGGERED", "abilityId":"machine",
            "trigger":{"mode":"EVENT","event":{"kind":"DESIGNATION_GAINED",
                "subject":{"ref":"SELF"},"filters":{"variant":"CRANK"}}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        })).unwrap()];
        let card = w.game.issue_card_id().unwrap();
        Arc::make_mut(&mut w.defs).insert(card, d);
        w.play.variants.decks.insert(P1, vec![card]);
        let mut session = ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.open_supplement(c, P1, true, None)?;
            w.crank(c, P1)?;
            w.crank(c, P1)
        })
        .unwrap();
        let sprocket = session.pending().unwrap();
        assert_eq!(sprocket.chooser, P1);
        session.submit_default(sprocket.request_id).unwrap();
        let crank = session.pending().unwrap();
        assert_eq!(crank.chooser, P1);
        session
            .submit(crank.request_id, ChoiceResponse::Yes)
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("extra choice")
        };
        assert_eq!(state.play.waiting.len(), 1);
        assert_eq!(state.play.variants.cranks[&P1], 2);
    }
}
