// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Alternative costs and special actions that another object gives a card (REQ-CAST-001,
//! REQ-DSL-014; CR 113.1a, 118.9): as a keyword or another ability in layer 6, or as an
//! `ALT_COST_GRANT` rule about it. They are read from the evaluated card, so they end when the
//! effect ends or stops applying, and a card in a new zone has them only if the effect reaches it
//! there (CR 400.7).

use super::*;
use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};

/// Whether the ability states an alternative cost to cast the card that has it, or allows casting it
/// from a graveyard for an additional cost (CR 702.81a, 702.133a).
fn gives_alternative(a: &AbilityAST) -> bool {
    match a {
        AbilityAST::Keyword(k) => {
            alternative_keyword(&k.keyword)
                || matches!(k.keyword.as_str(), "RETRACE" | "JUMP_START")
        }
        AbilityAST::Static(a) => a
            .effects
            .iter()
            .any(|e| matches!(e, StaticEffect::Rule(r) if r.kind == RuleKind::AltCostGrant)),
        _ => false,
    }
}

fn alternative_keyword(keyword: &str) -> bool {
    keyword == "MORPH" || keywords::cost_kind(keyword) == Some(keywords::CostKind::Alternative)
}

fn is_cost_of(rule: &RuleModification, mode: &str) -> bool {
    rule.kind == RuleKind::AltCostGrant && rule.params.get("keyword").is_some_and(|k| k == mode)
}

impl World {
    /// The abilities among `wanted` that `id` has now and that no face of its card prints. For an
    /// object that is gone, those it had last.
    fn granted_abilities(
        &self,
        id: ObjectId,
        wanted: impl Fn(&AbilityAST) -> bool,
    ) -> Vec<AbilityAST> {
        let mut abilities = if self.zones.object(id).is_some() {
            // Most matches have no such effect; look before evaluating the card.
            let given = |e: &ContinuousEffect| matches!(&e.modification, LayerModification::AddAbility(a) if wanted(a));
            if !self.game.effects().iter().any(|(_, e)| given(e)) {
                return vec![];
            }
            let value = match self.permanents.get(id) {
                // CR 708.2. Without its layer-1b effect a face-down permanent would show its face.
                Some(p)
                    if p.status().face_down && !self.play.face_down_effects.contains_key(&id) =>
                {
                    None
                }
                Some(_) => self.combat_object(id),
                None => Board::of(self).live_value(id),
            };
            value.map_or_else(Vec::new, |v| v.characteristics.abilities)
        } else {
            self.lki
                .get(id)
                .map_or_else(Vec::new, |old| old.characteristics().abilities.clone())
        };
        let faces = self.own_definition(id).map_or(&[][..], |d| &d.faces);
        abilities.retain(|a| wanted(a) && !faces.iter().any(|f| f.abilities.contains(a)));
        abilities
    }

    /// The instances of the keywords `names` that effects give `id`.
    pub(in crate::api::host) fn granted_keywords(
        &self,
        id: ObjectId,
        names: &[&str],
    ) -> Vec<AbilityAST> {
        if names.is_empty() {
            return vec![];
        }
        self.granted_abilities(
            id,
            |a| matches!(a, AbilityAST::Keyword(k) if names.contains(&k.keyword.as_str())),
        )
    }

    /// CR 702.94a. The miracle abilities that effects give the card `id`, with their costs.
    pub(in crate::api::host) fn granted_miracles(&self, id: ObjectId) -> Vec<AbilityAST> {
        let mana = self.face(id).and_then(|f| f.mana_cost.as_ref());
        let priced = |a| match a {
            AbilityAST::Keyword(k) => {
                crate::keywords::own_miracle(&k, mana).map(AbilityAST::Keyword)
            }
            _ => None,
        };
        let granted = self.granted_keywords(id, &["MIRACLE"]);
        granted.into_iter().filter_map(priced).collect()
    }

    /// The abilities with an alternative cost that effects give the card `id`, for casting its face
    /// `index`. A back face is cast this way only from a graveyard, as with a printed keyword.
    fn granted_costs(&self, id: ObjectId, index: u32) -> Vec<AbilityAST> {
        let zone = self.zones.object(id).map(|r| r.zone);
        match zone.or_else(|| self.lki.get(id).map(|old| old.zone())) {
            Some(ZoneId::Graveyard(_)) => {}
            Some(ZoneId::Battlefield | ZoneId::Stack) | None => return vec![],
            Some(_) if index != 0 => return vec![],
            Some(_) => {}
        }
        self.granted_abilities(id, gives_alternative)
    }

    /// CR 118.9. The cost rules of the card `id` with `face` that other objects give it: first those
    /// of the abilities it gets, then the `ALT_COST_GRANT` rules about it.
    pub(in crate::api::host) fn granted_cost_rules(
        &self,
        id: ObjectId,
        index: u32,
        face: &CardFaceDSL,
    ) -> Vec<RuleModification> {
        let granted = self.granted_costs(id, index);
        let mut out = vec![];
        if !granted.is_empty() {
            let mut proposed = face.clone();
            proposed.abilities = granted;
            out = self.face_rules(id, &proposed);
        }
        if index == 0 {
            out.extend(self.stated_grants(id, face));
        }
        out
    }

    /// The rules of other objects that give the card `id` a keyword's alternative cost. Prices
    /// without a keyword have a path of their own ([`World::granted_alternatives`]).
    fn stated_grants(&self, id: ObjectId, face: &CardFaceDSL) -> Vec<RuleModification> {
        let owner = match self.zones.object(id) {
            Some(record) if matches!(record.zone, ZoneId::Battlefield | ZoneId::Stack) => {
                return vec![];
            }
            Some(record) => Some(record.owner),
            None => self.lki.get(id).map(|old| old.owner()),
        };
        let Some(owner) = owner else {
            return vec![];
        };
        let mut view = None;
        self.play
            .rules
            .applying(RuleKind::AltCostGrant, owner)
            .filter(|entry| {
                let r = &entry.modification;
                let named = r.params.get("keyword").and_then(|k| k.as_str());
                entry.source != Some(id)
                    && !own_cost(r)
                    && !r.params.contains_key("usageKey")
                    && named.is_some_and(alternative_keyword)
            })
            .filter(|entry| {
                view.get_or_insert_with(|| {
                    InterpEnv::object(self, id).or_else(|| InterpEnv::lki(self, id))
                })
                .as_ref()
                .is_some_and(|subject| self.covers(entry, subject))
            })
            .filter_map(|entry| Self::priced(entry.modification.clone(), face))
            // Without a price the cast would cost nothing.
            .filter(|r| r.cost.as_ref().is_some_and(|cost| !cost.is_empty()))
            .collect()
    }

    /// The keywords whose costs rules of other objects allow for the exiled card `id` (CR 113.6,
    /// 118.9). A cost bound to a state of the card, such as being foretold, isn't offered here.
    pub(in crate::api::host) fn stated_exile_costs(&self, id: ObjectId) -> Vec<String> {
        let Some(face) = self.face_at(id, 0) else {
            return vec![];
        };
        self.stated_grants(id, face)
            .into_iter()
            .filter(|r| {
                !r.params.contains_key("requires")
                    && r.params
                        .get("from")
                        .and_then(|v| v.as_array())
                        .is_some_and(|zones| zones.iter().any(|z| z == "EXILE"))
            })
            .filter_map(|r| Some(r.params.get("keyword")?.as_str()?.to_owned()))
            .collect()
    }

    /// Whether the card has an alternative cost for `mode` now, printed or granted.
    pub(in crate::api::host) fn has_cost_for(&self, id: ObjectId, mode: &str) -> bool {
        self.cost_rules(id, 0).iter().any(|r| is_cost_of(r, mode))
    }

    /// The granted abilities for whose cost `req` casts the card.
    pub(in crate::api::host) fn granted_mode_abilities(
        &self,
        req: &CastRequest,
    ) -> Vec<AbilityAST> {
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return vec![];
        };
        if cast_mode == "NORMAL" {
            return vec![];
        }
        let transformed = self.casts_transformed(req.object, cast_mode);
        let mut granted = self.granted_costs(req.object, if transformed { 0 } else { *face_index });
        granted.retain(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == *cast_mode));
        granted
    }

    /// CR 400.7g. The granted ability whose cost is the alternative cost `choice` of `req`. `None`
    /// if that cost is printed on the card or no ability states it.
    pub(in crate::api::host) fn granted_cost_ability(
        &self,
        req: &CastRequest,
        choice: Option<u32>,
    ) -> Option<AbilityAST> {
        let granted = self.granted_mode_abilities(req);
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return None;
        };
        if granted.is_empty() {
            return None;
        }
        let transformed = self.casts_transformed(req.object, cast_mode);
        let face = self.face_at(req.object, if transformed { 0 } else { *face_index })?;
        let costs = |face: &CardFaceDSL| {
            let rules = self.face_rules(req.object, face);
            rules.iter().filter(|r| is_cost_of(r, cast_mode)).count()
        };
        // The costs are offered in this order: the printed ones, then those of each ability.
        let mut left = (choice.unwrap_or(0) as usize).checked_sub(costs(face))?;
        granted.into_iter().find(|a| {
            let mut only = face.clone();
            only.abilities = vec![a.clone()];
            let own = costs(&only);
            let here = left < own;
            left = left.saturating_sub(own);
            here
        })
    }

    /// CR 400.7a, 400.7g. The granted ability that allowed the cast stays with the spell, whatever
    /// happens to the effect that gave it, and with the permanent it becomes.
    pub(in crate::api::host) fn keep_granted_cost(
        &mut self,
        req: &CastRequest,
        spell: ObjectId,
        ability: AbilityAST,
    ) -> Result<(), Interrupt> {
        self.keep_granted_abilities(spell, req.caster, vec![ability])
    }

    /// The object `id` has `abilities`, which effects gave its card in the zone it comes from, for
    /// as long as it is this object (CR 400.7).
    pub(in crate::api::host) fn keep_granted_abilities(
        &mut self,
        id: ObjectId,
        controller: PlayerId,
        abilities: Vec<AbilityAST>,
    ) -> Result<(), Interrupt> {
        for ability in abilities {
            self.keep_granted_ability(id, controller, ability)?;
        }
        Ok(())
    }

    fn keep_granted_ability(
        &mut self,
        spell: ObjectId,
        controller: PlayerId,
        ability: AbilityAST,
    ) -> Result<(), Interrupt> {
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let effect = ContinuousEffect {
            source: Some(spell),
            controller,
            timestamp,
            origin: EffectOrigin::Resolved,
            layer: fineprint_dsl::ability::Layer::L6,
            is_cda: false,
            affected: Affected::Objects([spell].into()),
            modification: LayerModification::AddAbility(ability),
        };
        self.game
            .register_effect(effect, None)
            .map_err(|e| failure(e.to_string()))?;
        Ok(())
    }

    /// The ability that [`World::keep_granted_cost`] left with a spell that was cast for its cost.
    pub(in crate::api::host) fn kept_granted_cost(
        &self,
        spell: ObjectId,
        history: &SpellHistory,
    ) -> Option<AbilityAST> {
        let used = |a: &AbilityAST| {
            matches!(a, AbilityAST::Keyword(k) if alternative_keyword(&k.keyword)
                && keywords::was_cast_with(history, &k.keyword.to_ascii_lowercase()))
        };
        self.granted_abilities(spell, used).into_iter().next()
    }
}
