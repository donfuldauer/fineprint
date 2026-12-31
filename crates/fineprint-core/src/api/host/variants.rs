// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Supplementary cards and command objects (REQ-OBJ-002, REQ-SBA-001, REQ-EVENT-002).
use super::*;
use crate::resolve::EntryKind;
use crate::triggers::{EventField, SourcelessAbility, SourcelessKind, TriggerEvent, TriggerOrigin};
use fineprint_dsl::ability::{EventKind, FilterValue};

#[derive(Default, Clone, Debug)]
pub(crate) struct Supplements {
    pub(in crate::api) decks: BTreeMap<PlayerId, Vec<CardId>>,
    /// Deck cards every player saw go face down to the bottom. These decks are never
    /// reshuffled, so their identity and position stay public. Derived from the history:
    /// not part of the state hash.
    pub(in crate::api) seen: std::collections::BTreeSet<CardId>,
    pub(super) plane: Option<ObjectId>,
    pub(super) controller: Option<PlayerId>,
    pub(super) rolls: u32,
    schemes: Vec<ObjectId>,
    abandoned: std::collections::BTreeSet<ObjectId>,
    pub(super) cranks: BTreeMap<PlayerId, i64>,
    pub(super) upkeep: Option<PlayerId>,
    /// The player who is about to roll to visit venues and may change the result.
    pub(super) visiting: Option<PlayerId>,
}

crate::rename::rename_ids!(Supplements { decks, seen, plane, schemes, abandoned } keep { controller, rolls, cranks, upkeep, visiting });
impl Supplements {
    pub(in crate::api) fn planar(&self) -> Option<(ObjectId, PlayerId)> {
        self.plane.zip(self.controller)
    }
    pub(super) fn is_active(&self, id: ObjectId) -> bool {
        self.plane == Some(id) || self.schemes.contains(&id)
    }
    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        if !self.cranks.is_empty() || self.upkeep.is_some() {
            out.extend_from_slice(b"cranks");
            self.cranks.encode_canonical(out);
            self.upkeep.encode_canonical(out);
        }
        if self.visiting.is_some() {
            out.extend_from_slice(b"visiting");
            self.visiting.encode_canonical(out);
        }
        if !self.decks.is_empty() {
            out.extend_from_slice(b"supplement");
            self.decks.encode_canonical(out);
            self.controller.encode_canonical(out);
            self.plane.encode_canonical(out);
            self.schemes.encode_canonical(out);
            self.rolls.encode_canonical(out);
        }
        if !self.abandoned.is_empty() {
            out.extend_from_slice(b"ABANDONED-SCHEMES");
            self.abandoned.encode_canonical(out);
        }
    }
}

pub(super) fn occurrence(kind: EventKind, p: PlayerId, id: ObjectId, label: &str) -> TriggerEvent {
    TriggerEvent::new(vec![kind])
        .with_player(p)
        .with_object(Some(id), Some(id))
        .with_field(
            "variant",
            EventField::Value(FilterValue::Name(label.into())),
        )
}

impl World {
    // CR 901.4, 901.7a, 904.4. The hidden portion is a private
    // sequence of physical cards; only the current public object is addressable.
    pub(super) fn refresh_supplements(&mut self) -> Result<(), Interrupt> {
        self.rebuild_statics()
    }
    fn reveal_supplement(&mut self, p: PlayerId) -> Result<Option<ObjectId>, Interrupt> {
        let Some(card) = self.play.variants.decks.get_mut(&p).and_then(Vec::pop) else {
            return Ok(None);
        };
        let id = self
            .zones
            .create_object(&mut self.ids, card, p, MoveRequest::new(ZoneKind::Command))
            .map_err(|e| failure(e.to_string()))?;
        self.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .map_err(|e| failure(e.to_string()))?;
        Ok(Some(id))
    }
    fn bottom_supplement(&mut self, id: ObjectId) -> Result<(), Interrupt> {
        let Some(o) = self.zones.object(id) else {
            return Ok(());
        };
        if let Some(deck) = self.play.variants.decks.get_mut(&o.owner) {
            deck.insert(0, o.card);
            self.play.variants.seen.insert(o.card);
        }
        self.zones
            .fold_component(id)
            .map_err(|e| failure(e.to_string()))
    }
    // CR 901.5-6. The initial reveal produces no triggers.
    pub(super) fn planar_turn(&mut self, p: PlayerId) -> Result<(), Interrupt> {
        if !crate::format::world_tour::enabled(&self.format) {
            return Ok(());
        }
        self.play.variants.rolls = 0;
        self.play.variants.controller = Some(p);
        if self.play.variants.plane.is_none() {
            self.travel(true)?
        } else {
            self.refresh_supplements()?;
        }
        Ok(())
    }
    fn phenomenon(&self, id: ObjectId) -> bool {
        self.face(id)
            .is_some_and(|f| super::play::has_type(f, "Phenomenon"))
    }
    // CR 901.11, 704.6f. Pass both views for the look-back matcher.
    pub(in crate::api) fn travel(&mut self, initial: bool) -> Result<(), Interrupt> {
        let Some(p) = self.play.variants.controller else {
            return Ok(());
        };
        let before = self.clone();
        let old = self.play.variants.plane.take();
        if let Some(id) = old {
            self.bottom_supplement(id)?;
        }
        for _ in 0..3 {
            let Some(id) = self.reveal_supplement(p)? else {
                return Ok(());
            };
            if initial && self.phenomenon(id) {
                self.bottom_supplement(id)?;
                continue;
            }
            self.play.variants.plane = Some(id);
            self.refresh_supplements()?;
            if !initial {
                let ev = TriggerEvent::new(vec![EventKind::Traveled])
                    .with_object(old, Some(id))
                    .with_player(p);
                self.observe(&before, &[ev])?;
                if self.phenomenon(id) {
                    self.detect_events(&[occurrence(
                        EventKind::DesignationGained,
                        p,
                        id,
                        "PHENOMENON_ENCOUNTERED",
                    )])?;
                }
            }
            return Ok(());
        }
        Err(failure("invalid starting planar deck".into()))
    }
    // CR 901.8-9. Count actions, independently of the symbol rolled.
    pub(super) fn roll_planar(&mut self, p: PlayerId, id: ObjectId) -> Result<(), Interrupt> {
        self.play.variants.rolls = self.play.variants.rolls.saturating_add(1);
        let symbol = match self.game.prng_mut().next_bounded(6) {
            Some(0) => {
                let mut sources = crate::triggers::SourcelessTriggers::new();
                sources.register(p, SourcelessKind::Travel);
                self.play
                    .inherent
                    .extend(sources.fire(p, p, SourcelessAbility::Travel));
                "LUMINARY"
            }
            Some(1) => "CHAOS_ENSUES",
            _ => "BLANK",
        };
        let mut event = occurrence(EventKind::RolledDie, p, id, symbol);
        if symbol == "CHAOS_ENSUES" {
            event.kinds.push(EventKind::ChaosEnsues);
        }
        self.count_die(&mut event);
        self.detect_events(&[event])
    }

    // CR 311.7. Explicit chaos applies to the current plane. There
    // is no die roll, no entropy consumption and no special action.
    pub(super) fn chaos_ensues(&mut self) -> Result<(), Interrupt> {
        if let (Some(p), Some(id)) = (self.play.variants.controller, self.play.variants.plane) {
            self.detect_events(&[occurrence(EventKind::ChaosEnsues, p, id, "CHAOS_ENSUES")])?;
        }
        Ok(())
    }
    // CR 904.9. A turn-based action before the first main-phase priority.
    pub(super) fn scheme_phase(&mut self, phase: Phase) -> Result<(), Interrupt> {
        if phase != Phase::PrecombatMain || !crate::format::raid_boss::enabled(&self.format) {
            return Ok(());
        }
        let p = PlayerId::new(1);
        if self.game.turn().active_player() != Some(p) {
            return Ok(());
        }
        self.set_in_motion(p, None)
    }

    // CR 701.32a–c. Only the turn-based caller requires a main phase.
    // A specified scheme already face up still produces the occurrence.
    pub(super) fn set_in_motion(
        &mut self,
        p: PlayerId,
        scheme: Option<ObjectId>,
    ) -> Result<(), Interrupt> {
        if p != PlayerId::new(1) {
            return Err(broken("only the raid boss may set a scheme in motion"));
        }
        let id = if let Some(id) = scheme {
            if !self.play.variants.schemes.contains(&id) {
                return Ok(());
            }
            id
        } else {
            let Some(id) = self.reveal_supplement(p)? else {
                return Ok(());
            };
            self.play.variants.schemes.push(id);
            self.refresh_supplements()?;
            id
        };
        self.detect_events(&[occurrence(
            EventKind::DesignationGained,
            p,
            id,
            "SCHEME_SET",
        )])
    }

    // CR 314.7, 701.33a–b, 609.3. Never substitute another scheme
    // when the referenced one is no longer a face-up ongoing scheme.
    pub(super) fn abandon_scheme(&mut self, id: ObjectId) -> Result<(), Interrupt> {
        if self.play.variants.schemes.contains(&id) && self.ongoing_scheme(id) {
            // CR 113.7a. Pending triggers outlive their original source.
            if self.unresolved(id) {
                self.play.variants.abandoned.insert(id);
            }
            self.play.variants.schemes.retain(|&active| active != id);
            self.bottom_supplement(id)?;
            self.refresh_supplements()?;
        }
        Ok(())
    }

    fn ongoing_scheme(&self, id: ObjectId) -> bool {
        self.face(id)
            .is_some_and(|f| f.supertypes.iter().any(|s| s == "Ongoing"))
    }

    fn unresolved(&self, id: ObjectId) -> bool {
        self.play.waiting.iter().any(|(t, _)| t.source == Some(id))
            || self
                .play
                .stack
                .iter()
                .any(|e| matches!(&e.kind,EntryKind::Triggered(t) if t.source==Some(id)))
    }
    // CR 704.6e-f, 904.10-11. Every pending scheme trigger holds
    // every non-ongoing scheme up until the last one leaves the stack.
    pub(super) fn variant_sba(&mut self) -> Result<bool, Interrupt> {
        if let Some(id) = self.play.variants.plane
            && self.phenomenon(id)
            && !self.unresolved(id)
        {
            self.travel(false)?;
            return Ok(true);
        }
        let mut abandoned = std::mem::take(&mut self.play.variants.abandoned);
        abandoned.retain(|&id| self.unresolved(id));
        self.play.variants.abandoned = abandoned;
        if !self.play.variants.abandoned.is_empty()
            || self.play.variants.schemes.is_empty()
            || self
                .play
                .variants
                .schemes
                .iter()
                .any(|&id| self.unresolved(id))
        {
            return Ok(false);
        }
        let mut changed = false;
        for id in std::mem::take(&mut self.play.variants.schemes) {
            if self.ongoing_scheme(id) {
                self.play.variants.schemes.push(id);
            } else {
                self.bottom_supplement(id)?;
                changed = true;
            }
        }
        if changed {
            self.refresh_supplements()?;
        }
        Ok(changed)
    }
    // CR 901.6, 901.10. Transfer surviving phenomenon abilities before
    // ordinary departure cleanup, and invalidate rolls on a departing plane.
    pub(super) fn planar_departure(
        &mut self,
        p: PlayerId,
        next: Option<PlayerId>,
    ) -> Result<(), Interrupt> {
        if !crate::format::world_tour::enabled(&self.format) {
            return Ok(());
        }
        self.play.variants.decks.remove(&p);
        if self.play.variants.controller == Some(p) {
            self.play.variants.controller = next;
        }
        let Some(id) = self.play.variants.plane else {
            return Ok(());
        };
        let Some(controller) = self.play.variants.controller else {
            return Ok(());
        };
        if self.phenomenon(id) {
            for entry in &mut self.play.stack {
                if let EntryKind::Triggered(t) = &mut entry.kind
                    && t.source == Some(id)
                {
                    entry.controller = controller;
                    t.controller = controller;
                }
            }
            for (t, _) in &mut self.play.waiting {
                if t.source == Some(id) {
                    t.controller = controller;
                }
            }
        }
        if self.zones.object(id).is_some_and(|o| o.owner == p) {
            let walk = TriggerOrigin::Sourceless(SourcelessAbility::Travel);
            self.play.inherent.retain(|t| t.origin != walk);
            self.play
                .stack
                .retain(|e| !matches!(&e.kind,EntryKind::Triggered(t) if t.origin==walk));
            self.travel(false)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::{left_out, with_choices, world};
    use crate::api::test_support::{P1, P2, defs};
    use fineprint_dsl::card::LayoutBehavior;
    use serde_json::json;

    fn supplementary(
        w: &mut World,
        p: PlayerId,
        kind: &str,
        event: Option<&str>,
        ongoing: bool,
    ) -> CardId {
        let mut def = defs().remove(0);
        def.layout = if kind == "Scheme" {
            LayoutBehavior::Scheme
        } else {
            LayoutBehavior::Planar
        };
        let f = &mut def.faces[0];
        f.card_types = vec![kind.into()];
        f.supertypes = if ongoing {
            vec!["Ongoing".into()]
        } else {
            vec![]
        };
        f.power = None;
        f.toughness = None;
        f.subtypes.clear();
        f.abilities.clear();
        if let Some(event_kind) = event {
            let e = if event_kind == "TRAVELED" {
                json!({"kind":event_kind,"subject":{"ref":"SELF"}})
            } else {
                json!({"kind":"DESIGNATION_GAINED","subject":{"ref":"SELF"},"filters":{"variant":event_kind}})
            };
            f.abilities.push(serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":"gain","trigger":{"mode":"EVENT","event":e},"effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]})).unwrap());
        }
        let c = w.game.issue_card_id().unwrap();
        Arc::make_mut(&mut w.defs).insert(c, def);
        w.play.variants.decks.entry(p).or_default().push(c);
        c
    }

    #[test]
    fn req_obj_002_command_emblems_remain_independent() {
        use crate::interp::{EvalContext, InterpEnv};
        use fineprint_dsl::expr::PredicateAST;
        let (w, source) = world(1, 0);
        with_choices(w, |w, c| {
            let ctx = EvalContext::new(P1);
            let power = |w: &World| InterpEnv::object(w, source).unwrap().power.unwrap();
            let initial = power(w);
            let action = serde_json::from_value(json!({
                "op":"CREATE_EMBLEM","player":{"players":"ALL_PLAYERS"},
                "abilities":[
                  {"kind":"STATIC","functionsIn":["COMMAND"],"abilityId":"boost",
                    "effects":[{"type":"CHAR","layer":"7c",
                    "affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
                    "modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]},
                  {"kind":"TRIGGERED","functionsIn":["COMMAND"],"abilityId":"listen",
                    "trigger":{"mode":"EVENT","event":{"kind":"DIES"}},
                    "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}
                ]
            })).unwrap();
            w.instruction(c, &ctx, &action).unwrap();
            let command = w.zones.contents(ZoneId::Command);
            assert_eq!(command.len(), 2);
            assert_ne!(command[0], command[1]);
            for (id, owner) in command.into_iter().zip([P1, P2]) {
                let object = InterpEnv::object(w, id).unwrap();
                assert_eq!(object.owner, owner);
                assert_eq!(object.controller, Some(owner));
                assert!(!object.is_token && object.characteristics.emblem_profile());
                assert!(
                    !crate::interp::eval_predicate_object(
                        w,
                        &ctx,
                        &PredicateAST::IsCardOrToken,
                        &object
                    )
                    .unwrap()
                );
                assert!(
                    w.trigger_registrations()
                        .iter()
                        .any(|r| r.source == id && r.controller == owner)
                );
            }
            assert_eq!(power(w), initial + 2);
        });
    }

    fn action(name: &str) -> fineprint_dsl::effect::Instruction {
        use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
        let k = KeywordInstanceAST::new(AbilityBase::new("test"), name);
        crate::keywords::expand_action(&k).unwrap().remove(0)
    }

    // CR 701.31a, 701.32a, 701.33a, 701.45a. REQ-DSL-014, REQ-DSL-015.
    #[test]
    fn req_dsl_015_disabled_variant_actions_are_not_journalled() {
        let (w, source) = world(1, 0);
        with_choices(w, |w, c| {
            let mut ctx = crate::interp::EvalContext::new(P1);
            ctx.source = Some(source);
            for name in [
                "ABANDON",
                "SET_IN_MOTION",
                "TRAVEL",
                "ASSEMBLE",
                "OPEN_A_VENUE",
                "ROLL_TO_VISIT_YOUR_VENUES",
                "ACTIVATE",
            ] {
                let run = |w: &mut World| w.instruction(c, &ctx, &action(name));
                assert!(left_out(w, run), "{name}");
            }
            assert!(w.game.native_records().is_empty());
            assert!(w.play.stack.is_empty());
        });
    }

    /// REQ-EVENT-002, CR 311.7. A chaos symbol is both a roll and a
    /// chaos event. An instruction to cause chaos is only the latter.
    #[test]
    fn req_event_002_explicit_chaos_never_rolls_a_die() {
        let (mut w, _) = world(1, 0);
        w.format = Arc::new(crate::format::world_tour::preset());
        let card = supplementary(&mut w, P1, "Plane", None, false);
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        for kind in ["CHAOS_ENSUES", "ROLLED_DIE"] {
            face.abilities.push(serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":kind,"trigger":{"mode":"EVENT","event":{"kind":kind,"subject":{"ref":"SELF"}}},"effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]})).unwrap());
        }
        w.planar_turn(P1).unwrap();
        with_choices(w, |w, c| {
            let ctx = crate::interp::EvalContext::new(P2);
            w.instruction(c, &ctx, &fineprint_dsl::effect::Instruction::ChaosEnsues)
                .unwrap();
            assert_eq!(w.play.variants.rolls, 0);
            assert_eq!(w.play.waiting.len(), 1);
            assert_eq!(w.play.waiting[0].0.ability_id, "CHAOS_ENSUES");
            assert_eq!(w.play.waiting[0].0.controller, P1);
            let plane = w.play.variants.plane.unwrap();
            for _ in 0..128 {
                w.play.waiting.clear();
                w.roll_planar(P1, plane).unwrap();
                if w.play.waiting.len() == 2 {
                    break;
                }
            }
            assert_eq!(w.play.waiting.len(), 2);
            for kind in ["CHAOS_ENSUES", "ROLLED_DIE"] {
                assert!(
                    w.play
                        .waiting
                        .iter()
                        .any(|entry| entry.0.ability_id == kind)
                );
            }
        });
    }

    // CR 701.31a–c, 901.6, 901.11. REQ-DSL-014, REQ-DSL-015.
    #[test]
    fn req_dsl_014_direct_walk_uses_planar_controller_without_die() {
        for (active, other) in [(P1, P2), (P2, P1)] {
            let (mut w, _) = world(1, 0);
            w.format = Arc::new(crate::format::world_tour::preset());
            let next = supplementary(&mut w, active, "Plane", None, false);
            let first = supplementary(&mut w, other, "Plane", Some("TRAVELED"), false);
            w.planar_turn(other).unwrap();
            w.planar_turn(active).unwrap();
            with_choices(w, |w, c| {
                let walk = action("TRAVEL");
                let ctx = crate::interp::EvalContext::new(other);
                assert!(left_out(w, |w| w.instruction(c, &ctx, &walk)));
                assert!(w.game.native_records().is_empty());
                let ctx = crate::interp::EvalContext::new(active);
                w.instruction(c, &ctx, &walk).unwrap();
                assert_eq!(w.play.variants.rolls, 0);
                assert_eq!(w.play.variants.decks[&other], vec![first]);
                assert_eq!(w.play.variants.plane, w.zones.object_of_card(next));
                assert_eq!(w.play.waiting.len(), 1);
                assert_eq!(w.play.waiting[0].0.controller, active);
                assert_eq!(
                    w.game.native_records()[0].key,
                    crate::native::NativeKey::new("native.action.travel", 1)
                );
            });
        }
    }

    // CR 314.4, 314.7, 602.2, 701.32, 701.33. REQ-DSL-014, REQ-DSL-015.
    #[test]
    fn req_dsl_014_scheme_ability_abandons_only_its_source() {
        let (mut w, _) = world(1, 0);
        w.format = Arc::new(crate::format::raid_boss::preset());
        w.game.set_active_player(Some(P1)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(P1).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        supplementary(&mut w, P1, "Scheme", None, true);
        let first = supplementary(&mut w, P1, "Scheme", Some("SCHEME_SET"), true);
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&first).unwrap().faces[0];
        face.abilities.push(
            serde_json::from_value(json!({
                "kind":"ACTIVATED", "abilityId":"leave", "functionsIn":["COMMAND"],
                "cost":[{"cost":"PAY_MANA", "mana":"{0}"}],
                "effect":[action("ABANDON")]
            }))
            .unwrap(),
        );
        with_choices(w, |w, c| {
            let set = action("SET_IN_MOTION");
            let other = crate::interp::EvalContext::new(P2);
            assert!(left_out(w, |w| w.instruction(c, &other, &set)));
            assert!(w.play.variants.schemes.is_empty());
            let mut ctx = crate::interp::EvalContext::new(P1);
            assert!(left_out(w, |w| w.instruction(c, &ctx, &action("ABANDON"))));
            w.instruction(c, &ctx, &set).unwrap();
            w.instruction(c, &ctx, &set).unwrap();
            assert_eq!(w.play.variants.schemes.len(), 2);
            let source = w.play.variants.schemes[0];
            let remaining = w.play.variants.schemes[1];
            ctx.source = Some(source);
            let again = serde_json::from_value(json!({
                "op":"NATIVE_EFFECT", "id":"native.action.set_in_motion", "version":1,
                "params":{"scheme":{"ref":"SELF"}}
            }))
            .unwrap();
            w.instruction(c, &ctx, &again).unwrap();
            assert_eq!(w.play.waiting.len(), 2);
            assert_eq!(w.play.variants.schemes.len(), 2);
            assert!(w.play.variants.decks[&P1].is_empty());
            let activate = ChoiceResponse::Activate {
                object: source,
                ability_id: "leave".into(),
            };
            assert!(w.priority_actions(P1).contains(&activate));
            assert!(!w.priority_actions(P2).contains(&activate));
            w.take_action(P1, &activate, c).unwrap();
            assert_eq!(w.play.stack.len(), 1);
            w.resolve_top(c).unwrap();
            assert_eq!(w.play.variants.schemes, vec![remaining]);
            assert_eq!(w.play.variants.decks[&P1], vec![first]);
            assert!(w.zones.object(source).is_none());
            assert_eq!(
                w.game.native_records().last().unwrap().key.id(),
                "native.action.abandon"
            );
            w.instruction(c, &ctx, &again).unwrap();
            w.instruction(c, &ctx, &action("ABANDON")).unwrap();
            assert_eq!(w.play.variants.schemes, vec![remaining]);
            assert_eq!(w.play.variants.decks[&P1], vec![first]);
        });
    }

    // CR 901.6. Control changes even if the plane remains face up.
    #[test]
    fn req_obj_002_planar_activation_follows_controller() {
        use crate::actions::ActionHost;
        let (mut w, _) = world(2, 0);
        w.format = Arc::new(crate::format::world_tour::preset());
        let card = supplementary(&mut w, P1, "Plane", None, false);
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities.push(
            serde_json::from_value(json!({
                "kind":"ACTIVATED", "abilityId":"planar-gain", "functionsIn":["COMMAND"],
                "cost":[{"cost":"PAY_MANA", "mana":"{0}"}],
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
            }))
            .unwrap(),
        );
        for (active, other) in [(P1, P2), (P2, P1)] {
            w.planar_turn(active).unwrap();
            let can_activate = |p| {
                w.ability_candidates(p)
                    .iter()
                    .any(|a| a.ability_id == "planar-gain")
            };
            assert!(can_activate(active));
            assert!(!can_activate(other));
        }
    }

    // CR 901.5, 901.11 and 704.6f. Outgoing trigger retains its printed instructions.
    #[test]
    fn req_obj_002_event_002_sba_001_travel() {
        let (mut w, _) = world(2, 0);
        w.format = Arc::new(crate::format::world_tour::preset());
        supplementary(&mut w, P1, "Plane", Some("TRAVELED"), false);
        supplementary(&mut w, P1, "Phenomenon", None, false);
        supplementary(&mut w, P2, "Plane", None, false);
        supplementary(
            &mut w,
            P2,
            "Phenomenon",
            Some("PHENOMENON_ENCOUNTERED"),
            false,
        );
        w.planar_turn(P1).unwrap();
        let old = w.play.variants.plane.unwrap();
        assert!(!w.phenomenon(old));
        assert!(w.play.waiting.is_empty());
        assert!(!w.payable_routes(P1, old, "ROLL_PLANAR_DIE").is_empty());
        w.planar_turn(P2).unwrap();
        w.travel(false).unwrap();
        assert!(w.zones.object(old).is_none());
        assert_eq!(w.play.waiting.len(), 2);
        assert!(w.play.waiting.iter().all(|(t, _)| t.controller == P2));
        assert!(!w.variant_sba().unwrap());
        with_choices(w, |w, c| {
            // Place the two triggers separately here to isolate each lifetime.
            let encounter = w
                .play
                .waiting
                .iter()
                .position(|(t, _)| t.source != Some(old))
                .unwrap();
            let away = w.play.waiting.remove(1 - encounter);
            w.place_triggers(&[P2, P1], c).unwrap();
            assert!(!w.variant_sba().unwrap());
            w.resolve_top(c).unwrap();
            assert!(w.variant_sba().unwrap());
            assert!(!w.phenomenon(w.play.variants.plane.unwrap()));
            w.play.waiting.push(away);
            w.place_triggers(&[P2, P1], c).unwrap();
            w.resolve_top(c).unwrap();
            assert_eq!(w.game.player(P2).unwrap().life(), 22);
        });
    }
    // CR 904.9, 904.10 and 704.6e.
    #[test]
    fn req_obj_002_sba_001_schemes() {
        let (mut w, _) = world(2, 0);
        w.format = Arc::new(crate::format::raid_boss::preset());
        w.game.set_active_player(Some(P1)).unwrap();
        supplementary(&mut w, P1, "Scheme", Some("SCHEME_SET"), false);
        supplementary(&mut w, P1, "Scheme", None, true);
        w.scheme_phase(Phase::PrecombatMain).unwrap();
        assert!(!w.variant_sba().unwrap());
        w.scheme_phase(Phase::PrecombatMain).unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        assert!(!w.variant_sba().unwrap());
        with_choices(w, |w, c| {
            w.place_triggers(&[P1, P2], c).unwrap();
            assert!(!w.variant_sba().unwrap());
            w.resolve_top(c).unwrap();
            assert!(w.variant_sba().unwrap());
            assert_eq!(w.zones.contents(ZoneId::Command).len(), 1);
            assert_eq!(w.play.variants.decks[&P1].len(), 1);
            assert_eq!(w.game.player(P1).unwrap().life(), 21);
        });
    }
    // CR 901.6, 901.10.
    #[test]
    fn req_obj_002_planes_on_departure() {
        let (mut w, _) = world(2, 0);
        w.format = Arc::new(crate::format::world_tour::preset());
        supplementary(&mut w, P1, "Plane", None, false);
        let replacement = supplementary(&mut w, P2, "Plane", None, false);
        w.planar_turn(P1).unwrap();
        w.lose_seat(P1).unwrap();
        assert_eq!(w.play.variants.controller, Some(P2));
        assert_eq!(
            w.zones.object(w.play.variants.plane.unwrap()).unwrap().card,
            replacement
        );
    }

    // REQ-SBA-001. CR 704.6e, 113.7a.
    #[test]
    fn req_sba_001_abandoned_scheme_trigger_hold() {
        let (mut w, _) = world(2, 0);
        w.format = Arc::new(crate::format::raid_boss::preset());
        w.game.set_active_player(Some(P1)).unwrap();
        supplementary(&mut w, P1, "Scheme", None, false);
        supplementary(&mut w, P1, "Scheme", Some("SCHEME_SET"), true);
        w.scheme_phase(Phase::PrecombatMain).unwrap();
        w.scheme_phase(Phase::PrecombatMain).unwrap();
        let source = w.play.variants.schemes[0];
        w.abandon_scheme(source).unwrap();
        assert!(w.zones.object(source).is_none());
        assert!(!w.variant_sba().unwrap());
        with_choices(w, |w, c| {
            w.place_triggers(&[P1, P2], c).unwrap();
            assert!(!w.variant_sba().unwrap());
            assert_eq!(w.play.variants.schemes.len(), 1);
            w.resolve_top(c).unwrap();
            assert!(w.variant_sba().unwrap());
            assert!(w.play.variants.abandoned.is_empty());
            assert_eq!(w.play.variants.decks[&P1].len(), 2);
        });
    }
}
