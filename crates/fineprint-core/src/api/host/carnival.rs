// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Supplementary artifacts and sector designations (REQ-OBJ-002, REQ-SBA-001).
use super::*;
use crate::choice::ChoicePayload;
use crate::format::ext_carnival::{device, enabled};
use crate::state::DesignationValue;
use fineprint_dsl::ability::{AbilityAST, EventKind};

// Unstable mechanics guide (2017-11-13). Augment is a revealed
// hand activation. Countering it does not move the card to the stack.
pub(super) fn augment(script: &[fineprint_dsl::effect::Instruction]) -> bool {
    script.iter().any(|i|matches!(i,fineprint_dsl::effect::Instruction::NativeEffect(n) if n.id=="native.action.augment"))
}
/// Whether an ability among `abilities` is the one of a visit with the number of `label`.
fn lights(abilities: &[AbilityAST], label: &str) -> bool {
    use fineprint_dsl::ability::{FilterValue, Trigger};
    abilities.iter().any(|a| {
        matches!(a, AbilityAST::Triggered(t) if matches!(&t.trigger, Trigger::Event(m)
            if m.kind == EventKind::RolledDie
                && m.filters.as_ref().and_then(|f| f.get("variant"))
                    == Some(&FilterValue::Name(label.to_owned()))))
    })
}
impl World {
    /// The controller of the venue `source` claims its prize.
    pub(super) fn claim_prize(
        &mut self,
        p: PlayerId,
        source: Option<ObjectId>,
    ) -> Result<(), Interrupt> {
        let venue = source.filter(|&id| {
            self.combat_object(id)
                .is_some_and(|e| e.characteristics.subtypes.contains("Venue"))
        });
        match venue {
            Some(id) if enabled(&self.format) => self.detect_events(&[variants::occurrence(
                EventKind::DesignationGained,
                p,
                id,
                "PRIZE_CLAIMED",
            )]),
            _ => Ok(()),
        }
    }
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
        // CR 701.45a. Each matching replacement applies once to the
        // assembly; determine the count before any new permanent enters.
        let mut count = 1;
        if machine && let Some(actor) = assembler {
            let available = self.play.variants.decks.get(&p).map_or(0, |deck| {
                deck.iter()
                    .filter(|id| self.defs.get(id).is_some_and(device))
                    .count()
            });
            if available == 0 {
                return Ok(());
            }
            let rules = self.live_rules()?;
            for rule in rules.entries(fineprint_dsl::ability::RuleKind::ZoneRule) {
                if rule.action() == Some("ASSEMBLE_INSTEAD")
                    && let Some(n) = rule
                        .modification
                        .params
                        .get("count")
                        .and_then(|v| v.as_u64())
                    && n >= 2
                    && self.combat_selects(rule, "objects", actor)
                {
                    count = usize::saturating_mul(count, usize::try_from(n).unwrap_or(usize::MAX))
                        .min(available);
                }
            }
        }
        for _ in 0..count {
            self.open_one_supplement(c, p, machine, assembler)?;
        }
        Ok(())
    }

    fn open_one_supplement(
        &mut self,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        machine: bool,
        assembler: Option<ObjectId>,
    ) -> Result<(), Interrupt> {
        let Some(deck) = self.play.variants.decks.get_mut(&p) else {
            return Ok(());
        };
        let Some(index) = deck
            .iter()
            .rposition(|id| self.defs.get(id).is_some_and(|d| device(d) == machine))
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
            let label = if machine { "ASSEMBLED" } else { "VENUE_OPENED" };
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
        // CR 614.1a. The player is asked before anything else happens in the phase.
        if self.exchanges_dice(p) {
            self.play.variants.visiting = Some(p);
            return Ok(());
        }
        let natural = self.visit_die();
        self.visit_venues(p, natural, natural)
    }

    fn visit_die(&mut self) -> i64 {
        let n = self.game.prng_mut().next_bounded(6).unwrap_or_default() + 1;
        i64::try_from(n).unwrap_or(1)
    }

    /// [`Self::visit_roll`] with the choices that change the result of the die.
    pub(super) fn chosen_visit_roll(
        &mut self,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
    ) -> Result<(), Interrupt> {
        if !enabled(&self.format) {
            return Ok(());
        }
        let natural = self.visit_die();
        let mut results = [natural];
        self.offer_changed_rolls(c, p, &mut results)?;
        self.exchange_die(c, p, 6, &mut results)?;
        self.visit_venues(p, natural, results[0])
    }

    fn visit_venues(&mut self, p: PlayerId, natural: i64, roll: i64) -> Result<(), Interrupt> {
        self.phase_in_rolled(p, roll)?;
        let label = format!("VISIT_{roll}");
        use crate::triggers::{EventField, TriggerEvent};
        use fineprint_dsl::ability::FilterValue;
        let mut events = self
            .artifacts(p, "Venue")
            .into_iter()
            .map(|id| variants::occurrence(EventKind::RolledDie, p, id, &label))
            .collect::<Vec<_>>();
        if events.is_empty() {
            events.push(TriggerEvent::new(vec![EventKind::RolledDie]).with_player(p));
        }
        for event in &mut events {
            for (field, value) in [
                ("visit", FilterValue::Bool(true)),
                ("result", FilterValue::Int(roll)),
                ("natural", FilterValue::Int(natural)),
                ("highestNatural", FilterValue::Bool(natural == 6)),
                ("sides", FilterValue::Int(6)),
            ] {
                event
                    .fields
                    .insert(field.to_owned(), EventField::Value(value));
            }
        }
        // CR 701.52a. A venue is visited if the number rolled is lit on it.
        let mut visited = 0;
        for event in &mut events {
            let lit = event
                .subject_post
                .and_then(|id| self.combat_object(id))
                .is_some_and(|e| lights(&e.characteristics.abilities, &label));
            visited += i64::from(lit);
            event
                .fields
                .insert("visited".into(), EventField::Value(FilterValue::Bool(lit)));
        }
        if visited > 0 && self.uses_turn_fact("controller.venuesVisitedThisTurn") {
            let n = self.play.chronicle.venues.entry(p).or_default();
            *n = n.saturating_add(visited);
            self.refresh_counts()?;
        }
        // One roll, however many venues it visits.
        if let Some(roll) = events.first_mut() {
            self.count_die(roll);
            let ordinal = roll.fields.get("turnOrdinal").cloned();
            for event in &mut events {
                let ordinal = ordinal.clone().into_iter();
                event
                    .fields
                    .extend(ordinal.map(|n| ("turnOrdinal".to_owned(), n)));
            }
        }
        if let Some(roll) = events.first() {
            self.publish_chance(roll);
        }
        self.detect_events(&events)
    }
    // CR 505.5. Only precombat main has the turn-based roll.
    pub(super) fn carnival_phase(&mut self, phase: Phase) -> Result<(), Interrupt> {
        if enabled(&self.format)
            && phase == Phase::PrecombatMain
            && let Some(p) = self.game.turn().active_player()
            && !self.artifacts(p, "Venue").is_empty()
        {
            self.visit_roll(p)?
        }
        Ok(())
    }
    // Official Unstable mechanics: advance once on upkeep, starting at 3.
    pub(super) fn carnival_step(&mut self, step: Step) {
        if enabled(&self.format) && step == Step::Upkeep {
            self.play.variants.upkeep = self.game.turn().active_player();
        }
    }
    fn crank(&mut self, c: &mut ChoiceContext<'_>, p: PlayerId) -> Result<(), Interrupt> {
        let ids = self.artifacts(p, "Device");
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
                        description: "Crank this Device?".into(),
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
    pub(super) fn carnival_sba(&mut self, c: &mut ChoiceContext<'_>) -> Result<bool, Interrupt> {
        if !enabled(&self.format) {
            return Ok(false);
        }
        if let Some(p) = self.play.variants.upkeep.take() {
            self.crank(c, p)?;
        }
        if let Some(p) = self.play.variants.visiting.take() {
            self.chosen_visit_roll(c, p)?;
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
    use crate::format::{CardCatalog, CardFacts, DeckSubmission, ext_carnival};
    use fineprint_dsl::card::LayoutBehavior;
    use serde_json::json;

    fn ride(n: usize) -> CardDefinitionDSL {
        let mut d = defs().remove(0);
        d.layout = LayoutBehavior::Venue;
        let f = &mut d.faces[0];
        f.name = format!("Synthetic wheel {n}");
        f.card_types = vec!["Artifact".into()];
        f.subtypes = vec!["Venue".into()];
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
            leader_colors: Default::default(),
            card_colors: Default::default(),
            main: vec![],
            sideboard: vec![],
            sticker_sheets: Vec::new(),
            command_zone: catalog.0.keys().cloned().collect(),
        };
        assert!(ext_carnival::validate(&deck, &catalog).is_ok());
        deck.command_zone.pop();
        assert!(ext_carnival::validate(&deck, &catalog).is_err());
        deck.command_zone.push("1".into());
        assert!(ext_carnival::validate(&deck, &catalog).is_err());
        deck.command_zone.clear();
        deck.main.push(DeckEntry {
            card_def_id: "0".into(),
            count: 1,
        });
        for format in [crate::format::multiplayer(), ext_carnival::preset()] {
            let result = validate_deck(&deck, &format, &catalog, &catalog);
            assert!(result.errors.iter().any(
                |e| e.code == DeckIssueCode::NotLegal && e.card_def_id.as_deref() == Some("0")
            ));
        }
    }
    #[test]
    fn req_event_002_venue_visit_only_on_printed_faces() {
        let (mut w, _) = world(1, 0);
        w.format = Arc::new(ext_carnival::preset());
        let card = w.game.issue_card_id().unwrap();
        let mut venue = ride(2);
        let abilities = &mut venue.faces[0].abilities;
        *abilities = vec![abilities[1].clone(), abilities[5].clone()];
        Arc::make_mut(&mut w.defs).insert(card, venue);
        w.play.variants.decks.insert(P1, vec![card]);
        with_choices(w, |w, c| {
            w.open_supplement(c, P1, false, None).unwrap();
            let mut seen = [false; 2];
            for _ in 0..48 {
                let mut replay = w.clone();
                let n = replay.game.prng_mut().next_bounded(6).unwrap() + 1;
                let lit = matches!(n, 2 | 6);
                seen[usize::from(lit)] = true;
                w.visit_roll(P1).unwrap();
                assert_eq!(w.play.waiting.len(), usize::from(lit), "die face {n}");
                w.play.waiting.clear();
            }
            assert_eq!(seen, [true, true]);
        });
    }
    #[test]
    fn req_event_002_venue_visit_shares_one_roll_between_objects() {
        let (mut w, _) = world(1, 0);
        w.format = Arc::new(ext_carnival::preset());
        let mut cards = Vec::new();
        for i in 1..=2 {
            let mut venue = ride(i);
            let id = w.game.issue_card_id().unwrap();
            venue.faces[0].abilities.clear();
            if i == 1 {
                for (name, filters) in [
                    ("every", json!({"visit":true})),
                    ("six", json!({"natural":6,"result":6,"highestNatural":true})),
                ] {
                    venue.faces[0].abilities.push(serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":name,"trigger":{"mode":"EVENT",
                        "event":{"kind":"ROLLED_DIE","subject":{"ref":"CONTROLLER"},"filters":filters,"batch":"ONE_OR_MORE","batchBy":"PLAYER"}},
                        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]})).unwrap());
                }
            }
            Arc::make_mut(&mut w.defs).insert(id, venue);
            cards.push(id);
        }
        w.play.variants.decks.insert(P1, cards);
        with_choices(w, |w, c| {
            for _ in 0..2 {
                w.open_supplement(c, P1, false, None).unwrap();
            }
            for _ in 0..24 {
                let mut expected = w.clone();
                let six = expected.game.prng_mut().next_bounded(6) == Some(5);
                w.visit_roll(P1).unwrap();
                assert_eq!(w.play.waiting.len(), 1 + usize::from(six));
                w.play.waiting.clear();
            }
        });
    }

    #[test]
    fn req_obj_002_visit_and_junkyard() {
        let (mut w, _) = world(1, 0);
        w.format = Arc::new(ext_carnival::preset());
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
            assert!(w.artifacts(P1, "Venue").is_empty());
        });
    }
    #[test]
    fn req_sba_001_sector_order() {
        let (mut w, id) = world(1, 0);
        w.format = Arc::new(ext_carnival::preset());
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
        let mut session = ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.carnival_sba(c)
        })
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
        w.format = Arc::new(ext_carnival::preset());
        assert!(w.can_augment(target));
        w.join_host(source, source).unwrap();
        assert_eq!(w.zones.object(source).unwrap().zone, ZoneId::Hand(P1));
        w.join_host(source, target).unwrap();
        assert!(w.zones.object(source).is_none());
        assert_eq!(w.permanents.get(target).unwrap().components.len(), 2);
        assert!(!w.can_augment(target));
    }

    // REQ-OBJ-002, REQ-DSL-015. CR 701.45a. Scope replacement
    // to the assembler and stop when the supplementary deck runs out.
    #[test]
    fn req_obj_002_assembly_replacement_respects_source_and_supply() {
        for matches in [true, false] {
            let (mut w, source) = world(0, 0);
            w.format = Arc::new(ext_carnival::preset());
            let key = w.zones.object(source).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.card_types = vec![if matches { "Artifact" } else { "Land" }.into()];
            face.abilities = serde_json::from_value(serde_json::json!([{"kind":"STATIC","abilityId":"build","effects":[
                {"type":"RULE","kind":"ZONE_RULE","action":"ASSEMBLE_INSTEAD","count":3,
                "objects":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}
            ]}])).unwrap();
            let mut deck = Vec::new();
            for i in 0..2 {
                let mut d = ride(i);
                d.layout = LayoutBehavior::Normal;
                d.faces[0].subtypes = vec!["Device".into()];
                d.faces[0].abilities.clear();
                let card = w.game.issue_card_id().unwrap();
                Arc::make_mut(&mut w.defs).insert(card, d);
                deck.push(card);
            }
            w.play.variants.decks.insert(P1, deck);
            let mut session =
                ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                    w.open_supplement(c, P1, true, Some(source))
                })
                .unwrap();
            let mut n = 0;
            while let Some(q) = session.pending() {
                n += 1;
                session.submit_default(q.request_id).unwrap();
            }
            assert_eq!(n, if matches { 2 } else { 1 });
            let Status::Done { state, .. } = session.status() else {
                panic!("waiting")
            };
            assert_eq!(state.play.variants.decks[&P1].len(), 2 - n);
        }
    }

    // CR 701.45a. REQ-DSL-014, REQ-DSL-015. Same procedure, distinct replay keys.
    #[test]
    fn req_dsl_015_assemble_both_spellings_choose_once_and_record() {
        use fineprint_dsl::effect::{Instruction, NativeEffectAST};
        for player in [P1, P2] {
            for id in ["native.action.assemble", "native.action.assemble_a_device"] {
                let (mut w, source) = world(1, 0);
                w.format = Arc::new(ext_carnival::preset());
                let mut d = ride(0);
                d.layout = LayoutBehavior::Normal;
                d.faces[0].subtypes = vec!["Device".into()];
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
        w.format = Arc::new(ext_carnival::preset());
        let mut d = ride(0);
        d.layout = LayoutBehavior::Normal;
        let f = &mut d.faces[0];
        f.subtypes = vec!["Device".into()];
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
