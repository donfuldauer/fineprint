// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Supplementary artifacts and sector designations (REQ-OBJ-002, REQ-SBA-001).
use super::*;
use crate::choice::ChoicePayload;
use crate::format::ext_unset::{contraption, enabled};
use crate::state::DesignationValue;
use fineprint_dsl::ability::{AbilityAST, EventKind};

impl World {
    // CR 718.2 and 701.51a–c. A uniform shuffle of the union preserves
    // independent uniform order in each disjoint subsequence.
    pub(super) fn open_supplement(
        &mut self,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        machine: bool,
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
            self.detect_events(&[variants::occurrence(
                EventKind::DesignationGained,
                p,
                id,
                label,
            )])?;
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
