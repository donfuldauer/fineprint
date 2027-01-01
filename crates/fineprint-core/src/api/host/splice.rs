// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Splice (REQ-DSL-014, REQ-CAST-001; CR 702.47): a card in hand gives a spell its text for an
//! additional cost. The cost is one of the spell while it is announced. The card stays in hand.

use super::resolve::{Script, face_down_cast, spell_facts};
use super::*;
use crate::casting::{CastKind, CastRequest, CostChoice};
use crate::interp::eval_predicate_object;
use fineprint_dsl::ability::{AbilityAST, RuleModification, SpellAbilityAST};
use fineprint_dsl::expr::ObjectSelectorAST;

const SPLICE: &str = "SPLICE";
/// In the cost rule of a spell: the card that the cost is for.
const CARD: &str = "splicedCard";
/// In the cost rule of a spell: the name of that card.
pub(super) const CARD_NAME: &str = "splicedName";

fn is_splice(a: &AbilityAST) -> bool {
    matches!(a, AbilityAST::Keyword(k) if k.keyword == SPLICE)
}

impl World {
    /// CR 702.47a, 702.47b. The splice costs that the caster of `req` may pay, one for each card
    /// in hand whose text can be added to the spell. Only the text of an instant or sorcery is
    /// followed as the spell resolves.
    pub(super) fn splice_costs(&self, req: &CastRequest) -> Vec<RuleModification> {
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return vec![];
        };
        if face_down_cast(req).is_some() {
            return vec![];
        }
        let hand = self.zones.contents(ZoneId::Hand(req.caster));
        let cards: Vec<_> = hand
            .into_iter()
            .filter(|&id| {
                id != req.object
                    && self
                        .face_at(id, 0)
                        .is_some_and(|f| f.abilities.iter().any(is_splice))
            })
            .collect();
        let follows_text = self
            .spell_face(req.object, *face_index, cast_mode)
            .is_some_and(|face| spell_facts(face).permanent.is_none());
        if cards.is_empty() || !follows_text {
            return vec![];
        }
        let Some(view) = self.proposed_view(req.caster, req.object, *face_index, cast_mode) else {
            return vec![];
        };
        cards
            .into_iter()
            .filter_map(|id| self.splice_cost(req, id, &view))
            .collect()
    }

    fn splice_cost(
        &self,
        req: &CastRequest,
        id: ObjectId,
        spell: &crate::interp::ObjectView,
    ) -> Option<RuleModification> {
        let face = self.face_at(id, 0)?;
        let AbilityAST::Keyword(k) = face.abilities.iter().find(|a| is_splice(a))? else {
            return None;
        };
        let expansion = crate::keywords::ALL_KEYWORDS.expand(k).ok()?;
        let mut rule = (*expansion.rules().first()?).clone();
        let quality = rule.params.remove("objects")?;
        let ObjectSelectorAST::Filter(quality) = serde_json::from_value(quality).ok()? else {
            return None;
        };
        let ctx = super::environment::context(req.caster, id);
        let fits = quality
            .predicate
            .is_none_or(|p| eval_predicate_object(self, &ctx, &p, spell) == Ok(true));
        // CR 601.2c. Text without enough legal targets can't be added.
        let targets = super::environment::context(req.caster, req.object);
        let legal = self.spliced_text(id).iter().all(|a| {
            a.targets.iter().flatten().all(|slot| {
                let (min, _) = self.slot_bounds(&targets, slot);
                self.spell_candidates(&targets, slot).len() >= min as usize
            })
        });
        if !fits || !legal {
            return None;
        }
        rule.params.insert(CARD.into(), id.get().into());
        rule.params
            .insert(CARD_NAME.into(), face.name.clone().into());
        Some(rule)
    }

    /// The cards whose splice costs `costs` names, in the order of the costs.
    fn spliced_cards(&self, req: &CastRequest, costs: &CostChoice) -> Vec<ObjectId> {
        if costs.additional.is_empty() || !matches!(req.kind, CastKind::Spell { .. }) {
            return vec![];
        }
        let rules = self.additional_rules(req);
        costs
            .additional
            .iter()
            .filter_map(|&i| super::payments::additional_at(&rules, i as usize))
            .filter_map(|rule| rule.params.get(CARD)?.as_u64())
            .map(ObjectId::new)
            .collect()
    }

    /// CR 702.47a. What an instant or sorcery with the text of the card `id` does.
    fn spliced_text(&self, id: ObjectId) -> Vec<SpellAbilityAST> {
        let abilities = self.face_at(id, 0).map(|f| f.abilities.as_slice());
        let spells = abilities.unwrap_or_default().iter();
        spells
            .filter_map(|a| match a {
                AbilityAST::Spell(a) => Some(a.clone()),
                _ => None,
            })
            .collect()
    }

    /// Adds to `script`, whose modes are chosen, the text of the cards that `costs` splices onto
    /// the spell of `req`. It follows the text of the spell itself (CR 702.47b). `spell` is the
    /// spell once its costs are noted.
    pub(super) fn splice_onto(
        &self,
        script: &mut Script,
        req: &CastRequest,
        costs: &CostChoice,
        spell: Option<ObjectId>,
    ) {
        let noted = spell.and_then(|id| self.play.spliced.get(&id).cloned());
        for id in noted.unwrap_or_else(|| self.spliced_cards(req, costs)) {
            for a in self.spliced_text(id) {
                script.push_keyword_ability(a);
            }
        }
    }

    /// CR 601.2b, 702.47a. Reveals the cards spliced onto the spell `id`, and keeps which they are:
    /// paying its costs can move cards out of the hand.
    pub(super) fn note_splice(
        &mut self,
        req: &CastRequest,
        id: ObjectId,
        costs: &CostChoice,
    ) -> Result<(), Interrupt> {
        let cards = self.spliced_cards(req, costs);
        for &card in &cards {
            self.show_action_object(card)?;
        }
        if !cards.is_empty() {
            self.play.spliced.insert(id, cards);
        }
        Ok(())
    }

    /// CR 702.47a. Gives the spell `id` the abilities of the spliced cards that aren't instructions,
    /// except splice itself. Its casting is complete then.
    pub(super) fn finish_splice(
        &mut self,
        player: PlayerId,
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        let cards = self.play.spliced.remove(&id).unwrap_or_default();
        let given: Vec<_> = cards
            .iter()
            .filter_map(|&card| self.face_at(card, 0))
            .flat_map(|face| &face.abilities)
            .filter(|a| !is_splice(a) && !matches!(a, AbilityAST::Spell(_)))
            .cloned()
            .collect();
        for ability in given {
            self.give_spell_ability(player, id, id, ability)?;
        }
        Ok(())
    }
}
