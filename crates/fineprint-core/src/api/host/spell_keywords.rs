// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keywords that stand for spell abilities, and ascend on a permanent (REQ-DSL-014).
use super::*;
use crate::effects::{EffectHost, FlowHost, Remembered};
use crate::interp::InterpEnv;
use crate::memory::ChoiceValue;
use crate::resolve::{EntryKind, StackEntry};
use crate::triggers::EventField;
use fineprint_dsl::ability::{AbilityAST, Layer, StaticEffect, TriggeredAbilityAST};
use fineprint_dsl::effect::{Instruction, MemoryStore};
use fineprint_dsl::expr::ReferenceAST;

/// The parameter of the native cast-a-copy effect that names the encoded card (CR 702.99a).
const ENCODED: &str = "encoded";
/// The capture of the spell that an epic ability copies (CR 702.50a).
const EPIC_SPELL: &str = "$epicSpell";
/// The capture of the object that a paradigm ability copies (CR 702.192a).
pub(super) const PARADIGM_OBJECT: &str = "$paradigmObject";
/// Whether a spell with this name and controller resolved before (CR 702.192a).
const PARADIGM_RESOLVED: &str = "paradigm.sameNameResolvedBefore";

/// A card encoded on a permanent, by the exiled card (CR 702.99b): the permanent, and the
/// effect that gives it the card's ability. Both follow from the linked memory of the card and
/// from the registered effects, which are part of the state hash.
pub(super) type Encoded = BTreeMap<ObjectId, (ObjectId, fineprint_base::ids::EffectId)>;

fn has_keyword(abilities: &[AbilityAST], name: &str) -> bool {
    abilities
        .iter()
        .any(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == name))
}

impl World {
    fn might_have_keyword(&self, name: &str) -> bool {
        use crate::layers::LayerModification;
        self.defs
            .values()
            .flat_map(|d| &d.faces)
            .any(|f| has_keyword(&f.abilities, name))
            || self.game.effects().iter().any(|(_, e)| {
                matches!(&e.modification, LayerModification::AddAbility(a)
                    if has_keyword(std::slice::from_ref(a), name))
            })
    }

    /// CR 702.131b. Any time a player controls ten or more permanents, one of them with ascend,
    /// that player gets the city's blessing. Call it after each change of what a player
    /// controls, before trigger conditions are read (CR 702.131d).
    pub(super) fn check_ascend(&mut self) -> Result<(), Interrupt> {
        use crate::designations::{
            CITYS_BLESSING_THRESHOLD, DesignationHost, ascend_permanent_check,
        };
        let ids = self.permanents.ids();
        // CR 702.195. Use the keyword's expanded predicate so a
        // legendary artifact counts once. Only live, controlled sources
        // confer the designation. Reapply before detecting triggers.
        if ids.len() >= 3 && self.might_have_keyword("STORIED") {
            let key = "EnduringStory";
            let rules = self.live_rules()?;
            for rule in rules.entries(fineprint_dsl::ability::RuleKind::SbaRule) {
                let player = rule.controller;
                let params = &rule.modification.params;
                if rule.applies_to(player)
                    && params.get("keyword").is_some_and(|k| k == "STORIED")
                    && params.get("setsDesignation").is_some_and(|v| v == key)
                    && self
                        .game
                        .player(player)
                        .is_some_and(|p| p.designation(key).is_none())
                    && !self.has_lost(player)
                {
                    self.set_player_designation(
                        player,
                        key,
                        Some(crate::state::DesignationValue::Flag),
                    );
                }
            }
            self.check_action()?;
        }
        if (ids.len() as i64) < CITYS_BLESSING_THRESHOLD || !self.might_have_keyword("ASCEND") {
            return Ok(());
        }
        let waiting: Vec<_> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| !self.has_lost(p) && !self.has_citys_blessing(p))
            .collect();
        if waiting.is_empty() {
            return Ok(());
        }
        let with_ascend: std::collections::BTreeSet<_> = self
            .evaluated_permanents(&ids)
            .into_values()
            .filter(|view| has_keyword(&view.characteristics.abilities, "ASCEND"))
            .filter_map(|view| view.controller)
            .collect();
        for p in waiting {
            if with_ascend.contains(&p) {
                ascend_permanent_check(self, p);
            }
        }
        self.check_action()
    }

    /// An instruction of a spell keyword that needs more than the general interpreter.
    /// Returns whether it was carried out.
    pub(super) fn resolve_spell_keyword(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        e: &StackEntry,
        index: usize,
    ) -> Result<bool, Interrupt> {
        match &e.kind {
            EntryKind::Spell(_) => {
                let Some((link, ability)) = self.cipher_ability(e, index) else {
                    return Ok(false);
                };
                self.encode_card(choices, e, &link, ability)?;
                Ok(true)
            }
            EntryKind::Triggered(t) => {
                let Some(EventField::Object(spell)) = t.bindings.get(PARADIGM_OBJECT) else {
                    return Ok(false);
                };
                let Instruction::CreateCopyToken {
                    except: Some(except),
                    ..
                } = &e.instructions[index]
                else {
                    return Ok(false);
                };
                let Some(key) = except.get("rememberAs").and_then(|v| v.as_str()) else {
                    return Ok(false);
                };
                self.copy_paradigm_object(e, *spell, key)?;
                Ok(true)
            }
            EntryKind::Activated => Ok(false),
        }
    }

    /// The link and the granted ability of the cipher ability that wrote instruction `index`.
    fn cipher_ability(
        &self,
        e: &StackEntry,
        index: usize,
    ) -> Option<(String, TriggeredAbilityAST)> {
        let written = e.instructions.get(index)?;
        self.face(e.id)?.abilities.iter().find_map(|a| {
            let AbilityAST::Keyword(k) = a else {
                return None;
            };
            if k.keyword != "CIPHER" {
                return None;
            }
            let expansion = super::combat::ALL_KEYWORDS.expand(k).ok()?;
            expansion.abilities.iter().find_map(|a| match a {
                AbilityAST::Spell(s) if s.effect.contains(written) => Some(()),
                _ => None,
            })?;
            expansion.abilities.iter().find_map(|a| {
                let AbilityAST::Static(s) = a else {
                    return None;
                };
                let link = s.base.link_ids.as_ref()?.first()?.clone();
                let ability = s.effects.iter().find_map(|effect| match effect {
                    StaticEffect::Char(c) => c.modification.params.get("ability"),
                    _ => None,
                })?;
                Some((link, serde_json::from_value(ability.clone()).ok()?))
            })
        })
    }

    /// CR 702.99a-c. A spell represented by a card may be exiled encoded on a creature its
    /// controller controls. That permanent has the ability for as long as both stay.
    fn encode_card(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        e: &StackEntry,
        link: &str,
        mut ability: TriggeredAbilityAST,
    ) -> Result<(), Interrupt> {
        use crate::designations::DesignationHost;
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        let Some(record) = self.zones.object(e.id).copied() else {
            return Ok(());
        };
        let markers = self.events.markers();
        let creatures = self.creatures_controlled(e.controller);
        if record.zone != ZoneId::Stack
            || markers.is_spell_copy(record.card)
            || markers.is_card_copy(record.card)
            || creatures.is_empty()
        {
            return Ok(());
        }
        let ctx = super::environment::context(e.controller, e.id);
        if !crate::effects::ask_yes_no(choices, &ctx, e.controller, "CR 702.99a")? {
            return Ok(());
        }
        let Some(creature) = crate::designations::choose_object(
            choices,
            &ctx,
            e.controller,
            creatures,
            "CR 702.99a",
        )?
        else {
            return Ok(());
        };
        self.emit(
            choices,
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object: e.id,
                request: MoveRequest::new(ZoneKind::Exile),
                cause: ZoneChangeCause::Exile,
            }]),
        )?;
        let Some(card) = self.zones.object_of_card(record.card).filter(|&id| {
            self.zones
                .object(id)
                .is_some_and(|o| o.zone == ZoneId::Exile)
        }) else {
            return Ok(());
        };
        if self.permanents.get(creature).is_none() {
            return Ok(());
        }
        self.remember(
            Some(card),
            link,
            MemoryStore::Linked,
            Remembered::Objects(vec![creature]),
        )?;
        // Several cards can be encoded on one creature, each with its own ability.
        ability.base.ability_id = format!("{}#{}", ability.base.ability_id, card.get());
        for step in &mut ability.effect {
            if let Instruction::May { body, .. } = step {
                for inner in body {
                    if let Instruction::NativeEffect(native) = inner {
                        native.params.insert(ENCODED.into(), card.get().into());
                    }
                }
            }
        }
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let effect = self
            .game
            .register_effect(
                ContinuousEffect {
                    source: Some(card),
                    controller: e.controller,
                    timestamp,
                    layer: Layer::L6,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects([creature].into()),
                    modification: LayerModification::AddAbility(AbilityAST::Triggered(ability)),
                },
                None,
            )
            .map_err(|e| failure(e.to_string()))?;
        self.play.hooks.encoded.insert(card, (creature, effect));
        self.refresh_statics(&[])
    }

    /// CR 702.99c. The ability lasts until the card or the permanent leaves its zone.
    pub(super) fn expire_encoded(&mut self) {
        let gone: Vec<_> = self
            .play
            .hooks
            .encoded
            .iter()
            .filter(|(card, (creature, _))| {
                self.zones.object(**card).is_none() || self.zones.object(*creature).is_none()
            })
            .map(|(&card, &(_, effect))| (card, effect))
            .collect();
        for (card, effect) in gone {
            self.game.remove_effect(effect);
            self.play.hooks.encoded.remove(&card);
        }
    }

    /// CR 702.99a. The encoded card that a granted ability names, if it is still exiled. The
    /// permanent may have left since the ability triggered (CR 113.7a). Definitions are
    /// untrusted, so any other object is refused.
    pub(super) fn encoded_card(&self, call: &crate::native::NativeCall<'_>) -> Option<ObjectId> {
        let id = ObjectId::new(call.params.get(ENCODED)?.as_u64()?);
        (self
            .zones
            .object(id)
            .is_some_and(|o| o.zone == ZoneId::Exile && !o.face_down)
            && self
                .face(id)
                .is_some_and(|f| has_keyword(&f.abilities, "CIPHER")))
        .then_some(id)
    }

    /// CR 702.192a. Creates the copy in exile. The copied object may have moved or ceased to
    /// exist, so its definition is read from last known information (CR 608.2h).
    fn copy_paradigm_object(
        &mut self,
        e: &StackEntry,
        spell: ObjectId,
        key: &str,
    ) -> Result<(), Interrupt> {
        let card = self
            .zones
            .object(spell)
            .map(|o| o.card)
            .or_else(|| self.lki.get(spell).map(|r| r.card()));
        let Some(def) = card.and_then(|card| self.defs.get(&card)).cloned() else {
            return Err(failure("missing paradigm object".into()));
        };
        self.reserve_objects(1)?;
        let card = self
            .game
            .issue_card_id()
            .map_err(|e| failure(e.to_string()))?;
        Arc::make_mut(&mut self.defs).insert(card, def);
        let copy = self
            .with_context(|ctx| ctx.create_card_copy(card, e.controller, ZoneKind::Exile, None))
            .map_err(|e| failure(e.to_string()))?;
        self.remember(
            e.source,
            key,
            MemoryStore::Memory,
            Remembered::Objects(vec![copy]),
        )?;
        Ok(())
    }

    /// CR 702.192a. The names under which the resolving spell `id` counts for paradigm: only
    /// the names of cards with paradigm are followed. Tells the spell whether it is the first.
    pub(super) fn begin_paradigm_name(
        &mut self,
        id: ObjectId,
        controller: PlayerId,
    ) -> Vec<(PlayerId, String)> {
        let followed: std::collections::BTreeSet<&str> = self
            .defs
            .values()
            .flat_map(|d| &d.faces)
            .filter(|f| has_keyword(&f.abilities, "PARADIGM"))
            .map(|f| f.name.as_str())
            .collect();
        if followed.is_empty() {
            return vec![];
        }
        let Some(view) = InterpEnv::object(self, id) else {
            return vec![];
        };
        let entries: Vec<_> = view
            .characteristics
            .names
            .iter()
            .filter(|name| followed.contains(name.as_str()))
            .map(|name| (controller, name.clone()))
            .collect();
        if !entries.is_empty() {
            let resolved = &self.play.hooks.resolved_names;
            let before = i64::from(entries.iter().any(|entry| resolved.contains(entry)));
            self.memories
                .get_mut_or_default(id)
                .set_choice(PARADIGM_RESOLVED, ChoiceValue::Number(before));
        }
        entries
    }

    /// Whether a delayed trigger will copy the spell `id` (CR 702.50a), which must then stay
    /// known after it leaves the stack (CR 608.2h, 707.10).
    pub(super) fn copied_later(&self, id: ObjectId) -> bool {
        let delayed = &self.play.hooks.flow.delayed;
        !delayed.is_empty()
            && delayed.registrations().iter().any(|r| {
                r.source == id
                    && delayed
                        .captured(id, &r.ability.base.ability_id)
                        .is_some_and(|c| c.get(EPIC_SPELL) == Some(&EventField::Object(id)))
            })
    }

    /// CR 702.50a. The spell that a resolving epic trigger copies.
    pub(super) fn epic_original(
        &self,
        ctx: &crate::interp::EvalContext,
        objects: &ObjectSelectorAST,
    ) -> Option<ObjectId> {
        let ObjectSelectorAST::Ref(ReferenceAST::Bound { var }) = objects else {
            return None;
        };
        match ctx.bindings.get(var)?.as_slice() {
            [crate::interp::Referent::Object(id)]
                if var == EPIC_SPELL && self.play.hooks.storm.contains_key(id) =>
            {
                Some(*id)
            }
            _ => None,
        }
    }

    /// CR 702.50a. The copy has everything but the epic ability.
    pub(super) fn remove_epic(&mut self, copy: ObjectId) -> Result<(), Interrupt> {
        let Some(card) = self.zones.object(copy).map(|o| o.card) else {
            return Ok(());
        };
        let Some(mut def) = self.defs.get(&card).cloned() else {
            return Ok(());
        };
        let mut epic = Vec::new();
        for face in &mut def.faces {
            face.abilities.retain(|a| {
                let AbilityAST::Keyword(k) = a else {
                    return true;
                };
                if k.keyword != "EPIC" {
                    return true;
                }
                if let Ok(expansion) = super::combat::ALL_KEYWORDS.expand(k) {
                    epic.extend(expansion.abilities.into_iter().filter_map(|a| match a {
                        AbilityAST::Spell(s) => Some(s.effect),
                        _ => None,
                    }));
                }
                false
            });
        }
        let def = def.seal().map_err(broken)?;
        Arc::make_mut(&mut self.defs).insert(card, def);
        if let Some(entry) = self.play.stack.iter_mut().find(|e| e.id == copy) {
            entry
                .instructions
                .retain(|i| !epic.iter().flatten().any(|part| part == i));
        }
        Ok(())
    }
}
