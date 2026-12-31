// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live permanent and player state instructions (REQ-DSL-010, REQ-OBJ-002).
use super::flow::unasked;
use super::*;
use crate::effects::{DoubleFaced, EffectHost, KeywordAction, StateHost};
use crate::interp::{EvalContext, InterpEnv};
use crate::state::DesignationValue;
use crate::triggers::TriggerEvent;
use fineprint_dsl::ability::{CostAST, EventKind, RuleKind};
use fineprint_dsl::card::LayoutBehavior;
use fineprint_dsl::effect::DurationAST;
use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};
use std::collections::BTreeSet;

/// A broken invariant. An [`Interrupt`] keeps its type with [`unasked`] instead, and what a
/// definition says wrongly is [`broken`] (REQ-API-002).
fn err(e: impl std::fmt::Debug) -> ChoiceError {
    ChoiceError::Procedure(format!("state change: {e:?}"))
}

/// The designation of a permanent that is phased out until this object leaves the battlefield.
const PHASED_UNTIL: &str = "phasedUntil";
/// The designation of a permanent that will phase in tapped.
const TAPS_ON_PHASE_IN: &str = "tapsOnPhaseIn";
/// The designation of a permanent that phases in also when that object becomes untapped.
const PHASED_WHILE_TAPPED: &str = "phasedWhileTapped";
/// The designation of a permanent that phases in once its player rolls this or less to visit venues.
const PHASED_UNTIL_ROLL: &str = "phasedUntilRoll";
/// The designation that names that player.
const PHASED_UNTIL_ROLLER: &str = "phasedUntilRoller";

impl World {
    pub(super) fn live_controller(&self, id: ObjectId) -> Option<PlayerId> {
        let p = self.permanents.get(id)?;
        if p.status().phased_out {
            return None;
        }
        if self.game.effects().is_empty() {
            Some(p.controller())
        } else if self
            .game
            .effects()
            .iter()
            .any(|(_, e)| e.layer == fineprint_dsl::ability::Layer::L2)
        {
            self.combat_object(id)?.controller
        } else {
            // Only layer 2 writes the controller. Read the actual base, including
            // stored pre-change controllers, and preserve missing-base errors.
            Board::of(self).base(id)?.controller
        }
    }

    // CR 702.26a,g,h: determine both sets before changing any status.
    pub(super) fn phasing_step(&mut self, active: PlayerId) -> Result<(), Interrupt> {
        let mut returning = BTreeSet::new();
        let mut leaving = BTreeSet::new();
        let rules = self.live_rules()?;
        for id in self.permanents.ids() {
            if let Some(p) = self.permanents.get(id) {
                if p.status().phased_out {
                    if p.designation("indirectPhasing").is_none()
                        && p.designation(PHASED_UNTIL).is_none()
                        && !self.stays_phased_out(&rules, id)
                        && self
                            .play
                            .phased_under
                            .get(&id)
                            .copied()
                            .unwrap_or(p.controller())
                            == active
                    {
                        returning.insert(id);
                    }
                } else if self.combat_object(id).is_some_and(|card| {
                    card.controller == Some(active) && super::combat::has(&card, "PHASING")
                }) && !self.banned_for(&rules, "PHASE_OUT", id)
                {
                    leaving.insert(id);
                }
            }
        }
        self.phase_together(&rules, &leaving, returning)
    }

    /// CR 702.26. An effect phases in what `coming` selects among the phased-out permanents, as they
    /// would be, and phases out what `going` selects, in one event.
    pub(super) fn phase_by_effect(
        &mut self,
        ctx: &crate::interp::EvalContext,
        coming: &fineprint_dsl::expr::ObjectSelectorAST,
        going: &fineprint_dsl::expr::ObjectSelectorAST,
    ) -> Result<(), Interrupt> {
        let rules = self.live_rules()?;
        let away: Vec<_> = (self.permanents.ids().into_iter())
            .filter(|&id| self.is_phased_out(id))
            .collect();
        let mut present = self.clone();
        for &id in &away {
            present.permanents.set_phased_out(id, false).map_err(err)?;
        }
        let found = |w: &World, selector| {
            crate::interp::select_objects(w, ctx, selector)
                .map(|r| r.items)
                .map_err(|e| super::failure(e.to_string()))
        };
        let returning = (found(&present, coming)?.into_iter())
            .filter(|id| {
                away.contains(id)
                    && !self.stays_phased_out(&rules, *id)
                    && self.permanents.get(*id).is_some_and(|p| {
                        p.designation("indirectPhasing").is_none()
                            && p.designation(PHASED_UNTIL).is_none()
                    })
            })
            .collect();
        let leaving = (found(self, going)?.into_iter())
            .filter(|&id| {
                self.combat_object(id).is_some() && !self.banned_for(&rules, "PHASE_OUT", id)
            })
            .collect();
        self.phase_together(&rules, &leaving, returning)
    }

    /// CR 702.26a, 702.26g. Everything phases in and out at the same time, with what is attached.
    fn phase_together(
        &mut self,
        rules: &crate::layers::RuleSet,
        leaving: &BTreeSet<ObjectId>,
        mut returning: BTreeSet<ObjectId>,
    ) -> Result<(), Interrupt> {
        let mut indirect = BTreeSet::new();
        let mut queue = returning.iter().copied().collect::<Vec<_>>();
        while let Some(id) = queue.pop() {
            for a in self.attachments_of(id) {
                if self
                    .permanents
                    .get(a)
                    .is_some_and(|p| p.designation("indirectPhasing").is_some())
                    && returning.insert(a)
                {
                    queue.push(a);
                }
            }
        }
        queue.extend(leaving);
        while let Some(id) = queue.pop() {
            for a in self.attachments_of(id) {
                if !self.is_phased_out(a)
                    && !self.banned_for(rules, "PHASE_OUT", a)
                    && !leaving.contains(&a)
                    && indirect.insert(a)
                {
                    queue.push(a);
                }
            }
        }
        if leaving.is_empty() && returning.is_empty() {
            return Ok(());
        }
        // CR 702.26a: a single event, with one pre-event board for lookback.
        let before = self.clone();
        let changed: Vec<_> = leaving
            .iter()
            .chain(&indirect)
            .chain(&returning)
            .copied()
            .collect();
        let mut events = Vec::new();
        for id in leaving.union(&indirect).copied() {
            self.apply_phase_out(id, indirect.contains(&id), before.live_controller(id))?;
            events.push(
                TriggerEvent::new(vec![EventKind::PhasedOut]).with_object(Some(id), Some(id)),
            );
        }
        for &id in &returning {
            self.permanents.set_phased_out(id, false).map_err(err)?;
            self.permanents
                .clear_designation(id, "indirectPhasing")
                .map_err(err)?;
            self.play.phased_under.remove(&id);
            events
                .push(TriggerEvent::new(vec![EventKind::PhasedIn]).with_object(Some(id), Some(id)));
        }
        self.refresh_statics(&changed)?;
        // CR 702.26f. A control effect can have ended in the meantime.
        events.extend(self.sync_controllers(None)?);
        for id in returning {
            self.prepare_permanent(id, true)?;
        }
        self.observe(&before, &events)
    }

    /// CR 611.2b, 702.26. What can't phase in as long as an object remains tapped phases in once
    /// that object is untapped.
    pub(super) fn phase_in_untapped(&mut self) -> Result<(), Interrupt> {
        let sources: BTreeSet<ObjectId> = self
            .permanents
            .ids()
            .into_iter()
            .filter_map(|id| self.permanents.get(id))
            .filter(|p| p.designation(PHASED_WHILE_TAPPED).is_some())
            .filter_map(|p| match p.designation(PHASED_UNTIL) {
                Some(DesignationValue::Int(n)) => u64::try_from(*n).ok().map(ObjectId::new),
                _ => None,
            })
            .filter(|&id| self.permanents.get(id).is_some_and(|p| !p.status().tapped))
            .collect();
        for source in sources {
            self.phase_in_freed(source)?;
        }
        Ok(())
    }

    /// CR 702.26. What was phased out until `source` leaves the battlefield phases in, with what
    /// phased out attached to it, and tapped if the effect says so.
    pub(super) fn phase_in_freed(&mut self, source: ObjectId) -> Result<(), Interrupt> {
        let until = i64::try_from(source.get()).map(DesignationValue::Int).ok();
        let direct = self
            .phased_out_with(|p| until.is_some() && p.designation(PHASED_UNTIL) == until.as_ref());
        self.phase_in_held(direct)
    }

    /// CR 702.26. What was phased out until `p` rolls such a number to visit venues phases in.
    pub(super) fn phase_in_rolled(&mut self, p: PlayerId, roll: i64) -> Result<(), Interrupt> {
        let roller = i64::try_from(p.get()).map(DesignationValue::Int).ok();
        let direct = self.phased_out_with(|o| {
            roller.is_some()
                && o.designation(PHASED_UNTIL_ROLLER) == roller.as_ref()
                && matches!(o.designation(PHASED_UNTIL_ROLL),
                    Some(DesignationValue::Int(most)) if roll <= *most)
        });
        self.phase_in_held(direct)
    }

    fn phased_out_with(
        &self,
        held: impl Fn(&crate::permanent::Permanent) -> bool,
    ) -> Vec<ObjectId> {
        let ids = self.permanents.ids().into_iter();
        ids.filter(|&id| {
            (self.permanents.get(id)).is_some_and(|p| p.status().phased_out && held(p))
        })
        .collect()
    }

    fn phase_in_held(&mut self, direct: Vec<ObjectId>) -> Result<(), Interrupt> {
        if direct.is_empty() {
            return Ok(());
        }
        let mut returning: BTreeSet<_> = direct.iter().copied().collect();
        let mut queue = direct;
        while let Some(id) = queue.pop() {
            for a in self.attachments_of(id) {
                let along = self
                    .permanents
                    .get(a)
                    .is_some_and(|p| p.designation("indirectPhasing").is_some());
                if along && returning.insert(a) {
                    queue.push(a);
                }
            }
        }
        let before = self.clone();
        let mut events = Vec::new();
        for &id in &returning {
            let taps = self
                .permanents
                .get(id)
                .is_some_and(|p| p.designation(TAPS_ON_PHASE_IN).is_some());
            self.permanents.set_phased_out(id, false).map_err(err)?;
            for label in [
                "indirectPhasing",
                PHASED_UNTIL,
                TAPS_ON_PHASE_IN,
                PHASED_WHILE_TAPPED,
                PHASED_UNTIL_ROLL,
                PHASED_UNTIL_ROLLER,
            ] {
                self.permanents.clear_designation(id, label).map_err(err)?;
            }
            if taps {
                // It phases in tapped, so it doesn't become tapped.
                self.permanents.set_tapped(id, true).map_err(err)?;
            }
            self.play.phased_under.remove(&id);
            events
                .push(TriggerEvent::new(vec![EventKind::PhasedIn]).with_object(Some(id), Some(id)));
        }
        let changed: Vec<_> = returning.iter().copied().collect();
        self.refresh_statics(&changed)?;
        for id in returning {
            self.prepare_permanent(id, true)?;
        }
        self.observe(&before, &events)
    }

    // CR 702.26b, 702.26g. Defer detection until all statuses are updated.
    fn apply_phase_out(
        &mut self,
        id: ObjectId,
        indirect: bool,
        controller: Option<PlayerId>,
    ) -> Result<(), ChoiceError> {
        self.play.hooks.flow.noted = true;
        if let Some(player) = controller {
            self.play.phased_under.insert(id, player);
        }
        self.permanents.remove_from_combat(id).map_err(err)?;
        self.permanents.set_phased_out(id, true).map_err(err)?;
        if indirect {
            self.permanents
                .set_designation(id, "indirectPhasing", DesignationValue::Flag)
                .map_err(err)?;
        }
        Ok(())
    }

    /// CR 708.2, 708.2a. A permanent that `report` put onto the battlefield face down has the
    /// characteristics of a face-down permanent before anything observes it. Whoever moved it can
    /// then give it others.
    pub(super) fn hide_entrants(
        &mut self,
        report: &crate::replacement::BusReport,
    ) -> Result<(), Interrupt> {
        let entered: Vec<_> = report
            .executed
            .iter()
            .flat_map(|b| &b.events)
            .filter_map(|e| match e.outcome {
                crate::events::Outcome::ZoneChange(m)
                    if m.to == ZoneId::Battlefield && m.old != m.new =>
                {
                    Some(m.new)
                }
                _ => None,
            })
            .collect();
        for id in entered {
            let down = self
                .permanents
                .get(id)
                .is_some_and(|p| p.status().face_down);
            if down && !self.play.face_down_effects.contains_key(&id) {
                self.set_face_down_profile(id, "DEFAULT")
                    .map_err(Interrupt::Error)?;
            }
        }
        Ok(())
    }

    pub(super) fn expire_face_down(&mut self) -> Result<(), Interrupt> {
        let expired = self
            .play
            .face_down_effects
            .keys()
            .copied()
            .filter(|id| {
                self.permanents
                    .get(*id)
                    .is_none_or(|p| !p.status().face_down)
            })
            .collect::<Vec<_>>();
        for id in expired {
            if let Some(effect) = self.play.face_down_effects.remove(&id) {
                self.game.remove_effect(effect);
            }
            if self.permanents.get(id).is_some() {
                self.permanents
                    .clear_designation(id, "faceDownProfile")
                    .map_err(err)?;
                self.game
                    .stamp_object(id, crate::layers::StampReason::TurnedFaceUpOrDown)
                    .map_err(err)?;
            }
        }
        Ok(())
    }

    pub(super) fn parts(&self, id: ObjectId) -> Vec<CardId> {
        let Some(record) = self.zones.object(id) else {
            return vec![];
        };
        self.permanents
            .get(id)
            .filter(|p| !p.components.is_empty())
            .map_or_else(|| vec![record.card], |p| p.components.clone())
    }

    fn changed(&mut self, kind: EventKind, id: ObjectId) -> Result<(), ChoiceError> {
        self.detect_events(&[TriggerEvent::new(vec![kind]).with_object(Some(id), Some(id))])
            .map_err(unasked)
    }

    pub(super) fn merge_spell(
        &mut self,
        c: &mut ChoiceContext<'_>,
        spell: ObjectId,
        target: ObjectId,
    ) -> Result<(), Interrupt> {
        use crate::choice::*;
        let p = self
            .zones
            .object(spell)
            .and_then(|o| o.rules_controller())
            .ok_or_else(|| failure("missing merge spell".into()))?;
        let request = PendingChoiceRequest {
            request_id: c.next_request_id(),
            chooser: p,
            choice_type: ChoiceType::ChooseOptionalTrigger,
            reason: ChoiceReason {
                cr: "CR 702.140c".into(),
                source: Some(spell),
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
                description: "Put the mutating spell on top?".into(),
            },
        };
        let answer = c.ask(request.clone())?;
        request.validate(&answer).map_err(failure)?;
        self.merge(spell, target, answer == ChoiceResponse::Yes)?;
        self.note_keyword_action(KeywordAction::Mutated { object: target })?;
        Ok(())
    }
}

impl StateHost for World {
    fn control_prohibited(&self, object: ObjectId, player: PlayerId) -> bool {
        self.control_banned(object, player)
    }
    fn face_up_prohibited(&self, object: ObjectId) -> bool {
        self.banned_for(&self.play.rules, "TURN_FACE_UP", object)
    }
    fn as_turned_face_up(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        object: ObjectId,
    ) -> Result<(), Interrupt> {
        self.face_up_counters(choices, object)
    }
    fn as_transformed(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        object: ObjectId,
        convert: bool,
    ) -> Result<(), Interrupt> {
        let event = if convert {
            EventKind::Converted
        } else {
            EventKind::Transformed
        };
        self.as_becomes(choices, object, event)
    }
    fn replace_action(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        kind: EventKind,
        actor: ObjectId,
        controller: PlayerId,
    ) -> Result<bool, Interrupt> {
        self.action_instead(choices, kind, Some(actor), controller)
    }
    fn is_phased_out(&self, id: ObjectId) -> bool {
        self.permanents
            .get(id)
            .is_some_and(|p| p.status().phased_out)
    }
    fn double_faced(&self, id: ObjectId) -> Option<DoubleFaced> {
        let permanent = self.permanents.get(id)?;
        let mut other = false;
        let mut found = false;
        for card in self.parts(id) {
            let d = self.defs.get(&card)?;
            if matches!(
                d.layout,
                LayoutBehavior::DfcNonmodal | LayoutBehavior::DfcToken
            ) {
                let face = d.faces.get(usize::from(!permanent.transformed))?;
                found = true;
                other |= play::has_type(face, "Instant") || play::has_type(face, "Sorcery");
            }
        }
        found.then_some(DoubleFaced {
            other_face_is_instant_or_sorcery: other,
        })
    }
    fn flip_blocked_by_once_rule(&self, id: ObjectId, ctx: &EvalContext) -> bool {
        ctx.source == Some(id)
            && self.play.stack.last().is_some_and(|e| {
                self.play
                    .flip_snapshot
                    .get(&e.id)
                    .is_some_and(|n| *n != self.play.flips.get(&id).copied().unwrap_or(0))
            })
    }
    fn flip_prohibited(&self, id: ObjectId) -> bool {
        let controller = self.live_controller(id);
        self.live_rules().is_ok_and(|rules| {
            rules.entries(RuleKind::Prohibition).iter().any(|e| {
                e.modification.params.get("action").and_then(|v| v.as_str()) == Some("TRANSFORM")
                    // REQ-DSL-013. `players` names the controllers whose permanents can't.
                    && controller.is_none_or(|p| e.applies_to(p))
                    && self.combat_selects(e, "objects", id)
            })
        })
    }
    fn flip_face(&mut self, id: ObjectId, convert: bool) -> Result<(), ChoiceError> {
        let p = self.permanents.get_mut(id).map_err(err)?;
        p.transformed = !p.transformed;
        self.play.hooks.flow.noted = true;
        self.game
            .stamp_object(id, crate::layers::StampReason::TransformedOrConverted)
            .map_err(err)?;
        *self.play.flips.entry(id).or_default() += 1;
        self.refresh_statics(&[id]).map_err(unasked)?;
        self.changed(
            if convert {
                EventKind::Converted
            } else {
                EventKind::Transformed
            },
            id,
        )
    }
    fn cannot_turn_face_down(&self, id: ObjectId) -> bool {
        self.parts(id).iter().any(|c| {
            self.defs.get(c).is_some_and(|d| {
                matches!(
                    d.layout,
                    LayoutBehavior::DfcNonmodal
                        | LayoutBehavior::DfcModal
                        | LayoutBehavior::DfcToken
                        | LayoutBehavior::Meld
                )
            })
        })
    }
    fn face_down_is_instant_or_sorcery(&self, id: ObjectId) -> bool {
        self.parts(id).iter().any(|c| {
            self.defs
                .get(c)
                .and_then(|d| d.faces.first())
                .is_some_and(|face| {
                    play::has_type(face, "Instant") || play::has_type(face, "Sorcery")
                })
        })
    }
    fn set_face_down_profile(&mut self, id: ObjectId, profile: &str) -> Result<(), ChoiceError> {
        let controller = self
            .live_controller(id)
            .ok_or_else(|| err("no face-down controller"))?;
        let timestamp = self
            .game
            .stamp_object(id, crate::layers::StampReason::TurnedFaceUpOrDown)
            .map_err(err)?;
        let values = if matches!(profile, "CLOAK" | "DISGUISE") {
            crate::layouts::FaceDownProfile::with_ward_2()
        } else {
            super::tokens::listed_profile(profile)
        };
        let layer = crate::layers::face_down_effect(
            &values,
            None,
            controller,
            crate::layers::EffectOrigin::Resolved,
            timestamp,
            id,
        );
        let effect = self.game.register_effect(layer, None).map_err(err)?;
        if let Some(old) = self.play.face_down_effects.insert(id, effect) {
            self.game.remove_effect(old);
        }
        self.permanents
            .set_designation(
                id,
                "faceDownProfile",
                DesignationValue::Text(profile.into()),
            )
            .map_err(err)
    }
    fn attachments_of(&self, id: ObjectId) -> Vec<ObjectId> {
        self.permanents.attachments_of(AttachTarget::Permanent(id))
    }
    fn can_attach(&self, id: ObjectId, target: ObjectId) -> bool {
        self.legal_attachment(id, target)
    }
    fn phasing_out_prohibited(&self, id: ObjectId) -> bool {
        self.live_rules()
            .is_ok_and(|rules| self.banned_for(&rules, "PHASE_OUT", id))
    }
    fn hold_until_visit_roll(
        &mut self,
        id: ObjectId,
        player: PlayerId,
        most: i64,
    ) -> Result<(), ChoiceError> {
        let gone = |p: &crate::permanent::Permanent| p.status().phased_out;
        if !self.permanents.get(id).is_some_and(gone) {
            return Ok(());
        }
        let player = i64::try_from(player.get()).map_err(|e| err(e.to_string()))?;
        // No permanent has this number, so nothing else ends it.
        for (label, n) in [
            (PHASED_UNTIL, -1),
            (PHASED_UNTIL_ROLL, most),
            (PHASED_UNTIL_ROLLER, player),
        ] {
            self.permanents
                .set_designation(id, label, DesignationValue::Int(n))
                .map_err(err)?;
        }
        Ok(())
    }
    fn hold_phased_out(
        &mut self,
        id: ObjectId,
        source: ObjectId,
        taps: bool,
        untaps: bool,
    ) -> Result<(), ChoiceError> {
        if self
            .permanents
            .get(id)
            .is_none_or(|p| !p.status().phased_out)
        {
            return Ok(());
        }
        let source = i64::try_from(source.get()).map_err(|e| err(e.to_string()))?;
        self.permanents
            .set_designation(id, PHASED_UNTIL, DesignationValue::Int(source))
            .map_err(err)?;
        for (label, _) in [(TAPS_ON_PHASE_IN, taps), (PHASED_WHILE_TAPPED, untaps)]
            .into_iter()
            .filter(|(_, set)| *set)
        {
            self.permanents
                .set_designation(id, label, DesignationValue::Flag)
                .map_err(err)?;
        }
        Ok(())
    }
    fn phase_out(&mut self, id: ObjectId, indirect: bool) -> Result<(), ChoiceError> {
        let before = self.clone();
        self.apply_phase_out(id, indirect, before.live_controller(id))?;
        self.refresh_statics(&[id]).map_err(unasked)?;
        self.observe(
            &before,
            &[TriggerEvent::new(vec![EventKind::PhasedOut]).with_object(Some(id), Some(id))],
        )
        .map_err(unasked)
    }
    fn phase_out_together(&mut self, objects: &[(ObjectId, bool)]) -> Result<(), ChoiceError> {
        if objects.is_empty() {
            return Ok(());
        }
        // CR 702.26d. One event, with one pre-event board for lookback.
        let before = self.clone();
        let mut ids = Vec::new();
        let mut events = Vec::new();
        for &(id, indirect) in objects {
            self.apply_phase_out(id, indirect, before.live_controller(id))?;
            ids.push(id);
            events.push(
                TriggerEvent::new(vec![EventKind::PhasedOut]).with_object(Some(id), Some(id)),
            );
        }
        self.refresh_statics(&ids).map_err(unasked)?;
        self.observe(&before, &events).map_err(unasked)
    }
    fn change_control(
        &mut self,
        changes: &[(ObjectId, PlayerId)],
        duration: &DurationAST,
        source: Option<ObjectId>,
    ) -> Result<(), ChoiceError> {
        let held = |w: &World, id| w.permanents.get(id).map(|p| p.controller());
        let before: Vec<_> = changes.iter().map(|&(id, _)| held(self, id)).collect();
        self.play.hooks.flow.noted |= self.change_controllers(changes, duration, source)?;
        // An effect that gives a player what they already control is no control change.
        let former = changes
            .iter()
            .zip(&before)
            .filter_map(|(&(id, _), old)| Some((id, (*old)?)))
            .collect();
        let events = changes
            .iter()
            .zip(before)
            .filter(|&(&(id, _), old)| held(self, id) != old)
            .map(|(change, _)| change)
            .map(|&(id, p)| {
                TriggerEvent::new(vec![EventKind::ControlChanged])
                    .with_object(Some(id), Some(id))
                    .with_player(p)
            })
            .collect::<Vec<_>>();
        self.detect_control(&events, former).map_err(unasked)
    }
    fn goaded_by(&self, id: ObjectId) -> BTreeSet<PlayerId> {
        self.live_goaders(id)
    }
    fn goad(&mut self, id: ObjectId, by: PlayerId) -> Result<(), ChoiceError> {
        self.permanents
            .set_designation(
                id,
                &format!("goadedBy:{}", by.get()),
                DesignationValue::Flag,
            )
            .map_err(err)
    }
    fn can_meld(&self, a: ObjectId, b: ObjectId) -> bool {
        let Some((x, y)) = self.zones.object(a).zip(self.zones.object(b)) else {
            return false;
        };
        // CR 701.42b. Tokens can't be melded.
        let token = |card| self.events.markers().is_token(card);
        x.owner == y.owner
            && !token(x.card)
            && !token(y.card)
            && self
                .defs
                .get(&x.card)
                .zip(self.defs.get(&y.card))
                .is_some_and(|(f, s)| crate::layouts::MeldedPair::new(f, s).is_ok())
    }
    fn meld(&mut self, first: ObjectId, second: ObjectId) -> Result<ObjectId, ChoiceError> {
        let owner = self
            .zones
            .object(first)
            .ok_or_else(|| err("missing meld card"))?
            .owner;
        let mut ids = [first, second];
        for id in &mut ids {
            if self.permanents.get(*id).is_none() {
                *id = self
                    .move_card(
                        *id,
                        ZoneKind::Battlefield,
                        Some(owner),
                        crate::events::ZoneChangeCause::Other,
                    )
                    .map_err(unasked)?;
            }
        }
        self.edit_components(&crate::sandbox::SandboxCommand::MutatePermanent {
            object: ids[0],
            mutations: vec![crate::sandbox::PermanentMutation::Meld { partner: ids[1] }],
        })
        .map_err(err)?;
        self.combine_stickers(ids[0], ids[1]).map_err(unasked)?;
        Ok(ids[0])
    }
    fn merge(
        &mut self,
        spell: ObjectId,
        onto: ObjectId,
        on_top: bool,
    ) -> Result<ObjectId, ChoiceError> {
        let card = self
            .zones
            .object(spell)
            .ok_or_else(|| err("missing merge card"))?
            .card;
        let mut parts = self.parts(onto);
        let previous_top = parts.first().copied();
        if on_top {
            parts.insert(0, card)
        } else {
            parts.push(card)
        }
        if self.permanents.get(spell).is_some() {
            self.permanents.leave(spell).map_err(err)?;
        }
        self.zones.fold_component(spell).map_err(err)?;
        let p = self.permanents.get_mut(onto).map_err(err)?;
        if p.components.is_empty()
            && p.status().face_down
            && let Some(top) = previous_top
        {
            p.hidden_parts.insert(top);
        }
        p.components = parts;
        p.sync_top_face();
        let face_down = p.status().face_down;
        if self
            .zones
            .object(onto)
            .is_some_and(|o| o.face_down != face_down)
        {
            let request = MoveRequest {
                face_down,
                controller: Some(p.controller()),
                ..MoveRequest::new(ZoneKind::Battlefield)
            };
            self.zones
                .move_object(&mut self.ids, onto, request)
                .map_err(err)?;
            self.expire_face_down().map_err(unasked)?;
        }
        self.pop_entry(spell);
        self.combine_stickers(onto, spell).map_err(unasked)?;
        // CR 702.140e: the merged permanent has the abilities of every component.
        self.refresh_statics(&[spell, onto]).map_err(unasked)?;
        Ok(onto)
    }
    fn note_keyword_action(&mut self, action: KeywordAction) -> Result<(), ChoiceError> {
        // CR 603.12. A player who could not blight has not done it.
        self.play.hooks.flow.noted |=
            !matches!(action, KeywordAction::Blighted { creature: None, .. });
        if let KeywordAction::Mutated { object } = action {
            self.record_mutation(object);
        }
        // CR 608.2h, 701.57c. The mana value of the discovered card, as it was in exile.
        if let KeywordAction::Discovered {
            discovered: Some(card),
            ..
        } = action
            && self.uses_turn_fact(crate::interp::DISCOVERED)
            && let Some(source) = self.play.hooks.current.as_ref().and_then(|ctx| ctx.source)
            && let Some(view) = InterpEnv::object(self, card).or_else(|| InterpEnv::lki(self, card))
        {
            let n = crate::memory::ChoiceValue::Number(view.mana_value);
            let record = self.memories.get_mut_or_default(source);
            record.set_choice(crate::interp::DISCOVERED, n);
        }
        if let KeywordAction::Blighted {
            creature: Some(creature),
            ..
        } = action
        {
            self.note_action_objects(super::instructions::BLIGHTED, &[creature])?;
        }
        let event = match action {
            // CR 702.140d: observe the resulting creature after the merge.
            KeywordAction::Mutated { object } => TriggerEvent::new(vec![EventKind::Mutated])
                .with_player(
                    self.live_controller(object)
                        .ok_or_else(|| err("missing merged permanent"))?,
                )
                .with_object(Some(object), Some(object)),
            KeywordAction::Explored { object, controller } => {
                TriggerEvent::new(vec![EventKind::Explore])
                    .with_player(controller)
                    .with_object(Some(object), Some(object))
            }
            // CR 701.50f. Also if the permanent has left.
            KeywordAction::Connived { object, controller } => {
                TriggerEvent::new(vec![EventKind::Connived])
                    .with_player(controller)
                    .with_object(Some(object), Some(object))
            }
            KeywordAction::Blighted { player, creature } => {
                TriggerEvent::new(vec![EventKind::Blight])
                    .with_player(player)
                    .with_object(creature, creature)
            }
            KeywordAction::Waterbended { player } => {
                TriggerEvent::new(vec![EventKind::Waterbend]).with_player(player)
            }
            _ => return Ok(()),
        };
        self.detect_events(&[event]).map_err(unasked)
    }
    fn rearrange_pile(&mut self, pile: &[ObjectId], order: &[ObjectId]) -> bool {
        self.zones.rearrange_pile(pile, order);
        true
    }
    fn entered_tapped(&mut self, object: ObjectId) -> Result<(), ChoiceError> {
        // CR 110.5b, 603.2e. It enters tapped; it does not become tapped, so no Tap event.
        self.permanents
            .set_tapped(object, true)
            .map_err(|e| err(format!("{e:?}")))
    }
    fn turn_exiled_face_up(&mut self, cards: &[ObjectId]) -> Result<(), ChoiceError> {
        for &id in cards {
            if self.zones.turn_exiled_up(id) {
                // CR 406.3. Everybody sees a face-up card in exile.
                self.play
                    .knowledge
                    .reveal_to_all(&self.zones, id)
                    .map_err(err)?;
            }
        }
        Ok(())
    }

    fn note_explored(
        &mut self,
        object: ObjectId,
        controller: PlayerId,
        land: Option<bool>,
    ) -> Result<(), ChoiceError> {
        use crate::triggers::EventField;
        use fineprint_dsl::ability::FilterValue;
        self.play.hooks.flow.noted = true;
        let mut event = TriggerEvent::new(vec![EventKind::Explore])
            .with_player(controller)
            .with_object(Some(object), Some(object));
        if let Some(land) = land {
            let word = if land { "LAND" } else { "NONLAND" };
            event = event.with_field("card", EventField::Value(FilterValue::Name(word.into())));
        }
        self.detect_events(&[event]).map_err(unasked)
    }
    fn generic_mana_in(&self, cost: &[CostAST]) -> u32 {
        cost.iter()
            .filter_map(|n| {
                if let CostAST::PayMana { mana } = n {
                    Some(mana.symbols())
                } else {
                    None
                }
            })
            .flatten()
            .filter_map(|s| {
                if let ManaSymbol::Generic(n) = s {
                    Some(*n)
                } else {
                    None
                }
            })
            .fold(0, u32::saturating_add)
    }
    fn pay_cost_reduced(
        &mut self,
        c: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        mut tapped: u32,
    ) -> Result<bool, Interrupt> {
        let mut items = cost.to_vec();
        for n in &mut items {
            if let CostAST::PayMana { mana } = n {
                let mut symbols = mana.symbols().to_vec();
                for s in &mut symbols {
                    if let ManaSymbol::Generic(n) = s {
                        let count = tapped.min(*n);
                        *n -= count;
                        tapped -= count;
                    }
                }
                *mana = ManaCostDSL::new(symbols).map_err(|e| broken(format!("mana: {e:?}")))?;
            }
        }
        self.pay_unless_cost(
            c,
            payer,
            &items,
            self.play.hooks.current.as_ref().and_then(|ctx| ctx.source),
        )
    }
    fn pay_cost_tapping(
        &mut self,
        c: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        tappers: &[ObjectId],
    ) -> Result<bool, Interrupt> {
        let tapped = u32::try_from(tappers.len()).unwrap_or(u32::MAX);
        let reserved = tappers.iter().copied().collect();
        let outer = std::mem::replace(&mut self.play.hooks.reserved, reserved);
        let paid = self.pay_cost_reduced(c, payer, cost, tapped);
        self.play.hooks.reserved = outer;
        paid
    }
    fn cast_free(
        &mut self,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        card: ObjectId,
        limit: i64,
    ) -> Result<bool, Interrupt> {
        use crate::choice::*;
        let options = self.free_options(p, card, limit)?;
        let Some((_, first)) = options.first() else {
            return Ok(false);
        };
        let crate::casting::CastKind::Spell { face_index, .. } = first.kind else {
            return Ok(false);
        };
        let action = ChoiceResponse::InitiateCast {
            object: card,
            face_index,
            cast_mode: "DISCOVER".into(),
        };
        let request = PendingChoiceRequest {
            request_id: c.next_request_id(),
            chooser: p,
            choice_type: ChoiceType::PriorityAction,
            reason: ChoiceReason {
                cr: "CR 701.57a".into(),
                source: Some(card),
            },
            min: 1,
            max: 1,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::PassPriority,
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max: 1,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::PriorityAction {
                actions: vec![action.clone()],
                can_pass: true,
                can_propose_shortcut: false,
            },
        };
        let response = c.ask(request.clone())?;
        request.validate(&response).map_err(failure)?;
        if response != action {
            return Ok(false);
        }
        self.cast_free_option(c, p, card, &options)?;
        Ok(!self.play.reversed && self.zones.object(card).is_none())
    }
}

impl World {
    // CR 701.71a, CR 111.4. The abilities belong to the token itself.
    fn ally_token(&mut self) -> Result<CardId, Interrupt> {
        use crate::effects::{TokenFaceSpec, TokenHost, TokenSpec};
        use fineprint_dsl::ability::{
            AbilityAST, AbilityBase, ActivatedAbilityAST, ActivationTiming, KeywordInstanceAST,
        };
        use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST, ValueExpressionAST::Literal};
        let card = self.register_token_card(&TokenSpec {
            front: TokenFaceSpec {
                mana_cost: None,
                name: "Ally Token".into(),
                colors: vec!["blue".into()],
                card_types: vec!["Luminary".into()],
                subtypes: vec!["Beacon034".into()],
                supertypes: vec![],
                abilities: vec![],
                power: None,
                toughness: None,
            },
            back: None,
        })?;
        let loyalty = |name: &str, cost, effect| {
            AbilityAST::Activated(ActivatedAbilityAST {
                base: AbilityBase::new(name),
                cost: vec![CostAST::Loyalty {
                    delta: Literal(cost),
                }],
                timing: Some(ActivationTiming::Sorcery),
                limits: None,
                activate_only_if: None,
                activation_price: None,
                activators: None,
                is_loyalty: Some(true),
                targets: None,
                modes: None,
                effect,
            })
        };
        let mut action = KeywordInstanceAST::new(AbilityBase::new("look"), "SURVEIL");
        action.params = Some(BTreeMap::from([("n".into(), serde_json::json!(1))]));
        // CR 701.25d: retain completion even when no ordering is needed.
        let surveil = crate::keywords::expand_action(&action).map_err(err)?;
        let mut d = self
            .defs
            .get(&card)
            .cloned()
            .ok_or_else(|| err("missing token"))?;
        let face = d
            .faces
            .first_mut()
            .ok_or_else(|| err("missing token face"))?;
        face.loyalty = Some(0);
        face.abilities = vec![
            loyalty("surveil", -1, surveil),
            loyalty(
                "draw",
                -3,
                vec![fineprint_dsl::effect::Instruction::Draw {
                    player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                    count: Literal(1),
                }],
            ),
        ];
        d.card_def_id = crate::replay::derived_id(&d.compute_hash().map_err(err)?);
        Arc::make_mut(&mut self.defs).insert(card, d.seal().map_err(err)?);
        Ok(card)
    }

    fn ally_tokens(&self, p: PlayerId) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.live_controller(id) == Some(p)
                    && self.object(id).is_some_and(|v| {
                        v.is_token
                            && v.characteristics.card_types.contains("Luminary")
                            && v.characteristics.subtypes.contains("Beacon034")
                    })
            })
            .collect()
    }

    pub(super) fn empower_ally(
        &mut self,
        c: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        n: &fineprint_dsl::expr::ValueExpressionAST,
    ) -> Result<(), Interrupt> {
        let p = ctx.controller;
        let kind = fineprint_dsl::ability::EventKind::EmpoweredAlly;
        let said = crate::interp::eval_value(self, ctx, n).map_err(broken)?;
        if self.counted_action_instead(c, kind, p, said)? {
            return Ok(());
        }
        let mut tokens = self.ally_tokens(p);
        if tokens.is_empty() {
            self.check_objects(1)?;
            let card = self.ally_token()?;
            self.emit(
                c,
                EventBatch::from_events(vec![GameEvent::CreateToken {
                    owner: p,
                    card,
                    controller: Some(p),
                }]),
            )?;
            tokens = self.ally_tokens(p);
        }
        if let Some(id) = crate::designations::choose_object(c, ctx, p, tokens, "CR 701.71a")? {
            let amount = crate::interp::eval_value(self, ctx, n).map_err(broken)?;
            if amount > 0 {
                self.emit(
                    c,
                    EventBatch::from_events(vec![GameEvent::AddCounters {
                        target: crate::events::CounterTarget::Object(id),
                        kind: "loyalty".into(),
                        amount,
                    }]),
                )?;
            }
        }
        crate::effects::EffectHost::note_deeds(self, kind, &[(p, None)])
    }
}

#[cfg(test)]
mod transition_tests {
    use super::*;
    use crate::api::host::host_tests::world;
    use crate::api::test_support::{P1, P2};
    use crate::choice::{ChoiceSession, Status};
    use crate::designations::DesignationHost;
    use crate::events::ZoneChangeCause;
    use serde_json::json;

    fn listen(w: &mut World, id: ObjectId, event: &str) {
        let card = w.zones.object(id).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities =
            vec![serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"transition",
            "trigger":{"mode":"EVENT","event":{"kind":event}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        })).unwrap()];
    }

    #[test]
    // CR 702.26a, 603.10.
    fn req_event_002_phasing_observes_complete_boards() {
        let (mut w, observer) = world(1, 0);
        let other = w
            .move_card(
                w.library(P1)[0],
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        listen(&mut w, observer, "PHASED_OUT");
        w.phase_out(observer, false).unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        w.phase_out(other, false).unwrap();
        w.play.waiting.clear();
        let last = observer.max(other);
        listen(&mut w, last, "PHASED_IN");
        w.phasing_step(P1).unwrap();
        assert_eq!(w.play.waiting.len(), 2);
    }

    #[test]
    // CR 702.140d.
    fn req_event_002_mutation_after_merge() {
        let (mut w, target) = world(1, 0);
        listen(&mut w, target, "MUTATED");
        let spell = w
            .move_card(
                w.library(P1)[0],
                ZoneKind::Stack,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        let session = ChoiceSession::replay(
            w,
            move |w: &mut World, c: &mut ChoiceContext<'_>| w.merge_spell(c, spell, target),
            &[ChoiceResponse::No],
        )
        .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("expected merge")
        };
        assert_eq!(state.play.waiting.len(), 1);
        assert_eq!(state.play.waiting[0].0.source, Some(target));
    }

    #[test]
    // REQ-LAYER-001, CR 702.140e, 611.3b. A merged component brings its static abilities.
    fn req_layer_001_merge_installs_the_component_static() {
        for on_top in [false, true] {
            let (mut w, target) = world(1, 0);
            w.game
                .stamp_object(target, crate::layers::StampReason::EntersZone)
                .unwrap();
            let card = w.library(P1)[0];
            let spell = w
                .move_card(card, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                .unwrap();
            let card = w.zones.object(spell).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities = vec![
                serde_json::from_value(json!({
                    "kind":"STATIC","abilityId":"anthem","effects":[{"type":"CHAR","layer":"7c",
                        "affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
                        "modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]
                }))
                .unwrap(),
            ];
            let from = |w: &World| {
                w.game
                    .effects()
                    .iter()
                    .filter(|(_, e)| e.source == Some(target))
                    .count()
            };
            assert_eq!(from(&w), 0);
            w.merge(spell, target, on_top).unwrap();
            assert_eq!(from(&w), 1);
        }
    }

    #[test]
    // CR 701.54a.
    fn req_event_002_ring_bearer_control_change() {
        let (mut w, id) = world(0, 0);
        w.set_ring_bearer(P1, Some(id));
        w.permanents.set_controller(id, P1, 1).unwrap();
        assert_eq!(w.ring_bearer(P1), Some(id));
        w.permanents.set_controller(id, P2, 1).unwrap();
        assert_eq!(w.ring_bearer(P2), None);
        w.permanents.set_controller(id, P1, 1).unwrap();
        assert_eq!(w.ring_bearer(P1), None);
    }
}
