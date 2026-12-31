// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What the abilities of a card can refer to because of its CRAFT or HAUNT (REQ-DSL-014,
//! CR 702.55b, 702.167c). The keyword ability names the link with its `linkIds`; the other
//! abilities read it as a LINKED reference.
use super::*;
use crate::casting::CostAction;
use crate::interp::{ChosenValue, EvalContext, Referent, last_known_key};
use crate::keywords::HAUNTED;
use crate::resolve::{EntryKind, StackEntry};
use fineprint_dsl::ability::{AbilityAST, AbilityBase, CostAST, RuleKind, StaticEffect};
use fineprint_dsl::effect::{Instruction, MemoryStore};
use fineprint_dsl::expr::{ReferenceAST, Zone};

/// A craft ability on the stack: its link names and the cards exiled to pay its cost.
#[derive(Clone, Debug)]
pub(super) struct Crafting {
    names: Vec<String>,
    cards: Vec<ObjectId>,
}

crate::rename::rename_ids!(Crafting { cards } keep { names });

/// The filter of an EXILED event for what pays the cost of a craft ability.
pub(super) const CRAFT_COST: &str = "craftCost";

/// The links of keyword abilities. Objects are named by their generation (CR 400.7), so a link
/// never reaches what an object becomes in another zone.
#[derive(Clone, Debug, Default)]
pub(super) struct KeywordLinks {
    /// By craft ability on the stack.
    pub(super) crafting: BTreeMap<ObjectId, Crafting>,
    /// The card a craft ability is returning now, with the link it will have. Set only while it
    /// enters: never encoded.
    entering: Option<(CardId, Crafting)>,
    /// CR 702.167c. By crafted permanent and link name, the exiled cards.
    crafted: BTreeMap<ObjectId, BTreeMap<String, Vec<ObjectId>>>,
    /// CR 702.55b. By haunting card in exile and link name, the object it haunts.
    haunting: BTreeMap<ObjectId, BTreeMap<String, ObjectId>>,
}

crate::rename::rename_ids!(KeywordLinks { crafting, entering, crafted, haunting } keep {});

impl KeywordLinks {
    /// The cards exiled to craft the permanent `id`, under the name `link` (CR 702.167c).
    pub(super) fn crafted_with(&self, id: ObjectId, link: &str) -> &[ObjectId] {
        let names = self.crafted.get(&id);
        names
            .and_then(|names| names.get(link))
            .map_or(&[], Vec::as_slice)
    }

    fn is_empty(&self) -> bool {
        self.crafting.is_empty()
            && self.entering.is_none()
            && self.crafted.is_empty()
            && self.haunting.is_empty()
    }

    /// Forgets the ability `entry`, which left the stack.
    pub(super) fn entry_left(&mut self, entry: ObjectId) {
        self.crafting.remove(&entry);
    }

    /// CR 707.10. The effect of `copy` uses the objects used to pay the costs of `original`.
    pub(super) fn entry_copied(&mut self, original: ObjectId, copy: ObjectId) {
        if let Some(craft) = self.crafting.get(&original).cloned() {
            self.crafting.insert(copy, craft);
        }
    }

    /// Ends [`World::craft_returns`], whether or not the card entered.
    pub(super) fn entry_ended(&mut self) {
        self.entering = None;
    }

    /// Forgets every ability on the stack.
    pub(super) fn stack_cleared(&mut self) {
        self.crafting.clear();
    }

    /// REQ-CORE-006, REQ-NFR-006. Each part only if there is any, in the CR-085 style.
    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        if !self.crafting.is_empty() {
            out.extend_from_slice(b"craft-costs");
            (self.crafting.len() as u64).encode_canonical(out);
            for (entry, craft) in &self.crafting {
                entry.encode_canonical(out);
                craft.names.encode_canonical(out);
                craft.cards.encode_canonical(out);
            }
        }
        if !self.crafted.is_empty() {
            out.extend_from_slice(b"craft-links");
            self.crafted.encode_canonical(out);
        }
        if !self.haunting.is_empty() {
            out.extend_from_slice(b"haunt-links");
            self.haunting.encode_canonical(out);
        }
    }

    /// REQ-LOOP-001. The links in the order of `objects`, by `rank`: what they name can decide
    /// how often a mandatory ability does something.
    pub(super) fn position(
        &self,
        objects: impl Iterator<Item = ObjectId>,
        rank: impl Fn(&ObjectId) -> u64,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        if self.is_empty() {
            return out;
        }
        for id in objects {
            // An exiled card that has gone no longer counts, and its rank is 0.
            let ranks = |cards: &[ObjectId]| -> Vec<u64> {
                cards.iter().map(&rank).filter(|&r| r != 0).collect()
            };
            if let Some(craft) = self.crafting.get(&id) {
                out.push(0);
                rank(&id).encode_canonical(&mut out);
                craft.names.encode_canonical(&mut out);
                ranks(&craft.cards).encode_canonical(&mut out);
            }
            for (name, cards) in self.crafted.get(&id).into_iter().flatten() {
                out.push(1);
                rank(&id).encode_canonical(&mut out);
                name.encode_canonical(&mut out);
                ranks(cards).encode_canonical(&mut out);
            }
            for (name, haunted) in self.haunting.get(&id).into_iter().flatten() {
                out.push(2);
                rank(&id).encode_canonical(&mut out);
                name.encode_canonical(&mut out);
                rank(haunted).encode_canonical(&mut out);
            }
        }
        out
    }
}

/// The link names of a keyword ability.
fn names(base: &AbilityBase) -> Vec<String> {
    base.link_ids.clone().unwrap_or_default()
}

/// CR 701.59a. Whether the activated ability `a` with a link collects evidence as a cost.
fn collects_evidence(a: &fineprint_dsl::ability::ActivatedAbilityAST) -> bool {
    a.base.link_ids.is_some()
        && (a.cost.iter()).any(|item| matches!(item, CostAST::CollectEvidence { .. }))
}

/// The trigger filter for a permanent sacrificed for the emerge cost of a spell (CR 702.119a).
pub(super) const EMERGE_COST: &str = "emergeCost";

/// CR 702.138a. Whether `ability` is an escape ability whose cost has the part `item`.
fn escapes_for(ability: &AbilityAST, item: &CostAST) -> bool {
    let AbilityAST::Keyword(k) = ability else {
        return false;
    };
    let cost = k.params.as_ref().and_then(|p| p.get("cost"));
    let parts = match cost {
        Some(serde_json::Value::Array(parts)) => parts.as_slice(),
        Some(one) => std::slice::from_ref(one),
        None => &[],
    };
    k.keyword == "ESCAPE"
        && serde_json::to_value(item).is_ok_and(|item| {
            parts.iter().any(|part| {
                *part == item
                    || part["costs"]
                        .as_array()
                        .is_some_and(|all| all.contains(&item))
            })
        })
}

impl World {
    /// The context of an ability of `source`, with what its links name (CR 607.1).
    pub(super) fn linked_context(&self, controller: PlayerId, source: ObjectId) -> EvalContext {
        let mut ctx = environment::context(controller, source);
        self.install_links(&mut ctx);
        ctx
    }

    /// Adds what the CRAFT and HAUNT abilities of `source` linked to `ctx`.
    pub(super) fn install_keyword_links(&self, ctx: &mut EvalContext, source: ObjectId) {
        let links = &self.play.links;
        if links.is_empty() {
            return;
        }
        let mut found: Vec<(&String, Vec<Referent>)> = Vec::new();
        let objects = |ids: &[ObjectId]| ids.iter().copied().map(Referent::Object).collect();
        for (name, cards) in links.crafted.get(&source).into_iter().flatten() {
            found.push((name, objects(cards)));
        }
        // CR 614.12. An entry replacement reads the permanent as it will be.
        if let Some((card, craft)) = &links.entering
            && self.zones.object(source).is_some_and(|o| o.card == *card)
        {
            found.extend(craft.names.iter().map(|name| (name, objects(&craft.cards))));
        }
        for (name, haunted) in links.haunting.get(&source).into_iter().flatten() {
            // CR 608.2h, 702.55b. The haunted object itself is meant, also once it has gone.
            ctx.bindings.insert(last_known_key(name), vec![]);
            found.push((name, vec![Referent::Object(*haunted)]));
        }
        for (name, items) in found {
            let here = |r: &&Referent| matches!(r, Referent::Object(id) if self.zones.object(*id).is_some());
            if let Some(Referent::Object(first)) = items.iter().find(here).or(items.first()) {
                ctx.chosen
                    .entry(name.clone())
                    .or_insert(ChosenValue::Object(*first));
            }
            let list = ctx.linked.entry(name.clone()).or_default();
            for item in items {
                if !list.contains(&item) {
                    list.push(item);
                }
            }
        }
    }

    /// CR 702.167c. From now on the cards exiled to pay for the ability `entry` are noted, if it
    /// is a craft ability that names a link.
    pub(super) fn begin_craft(&mut self, entry: ObjectId, source: ObjectId, ability_id: &str) {
        let evidence = self
            .activation(source, ability_id)
            .is_some_and(|a| collects_evidence(&a));
        if !evidence && !self.is_keyword_activation(source, ability_id, "CRAFT") {
            return;
        }
        let names = self
            .activation(source, ability_id)
            .map(|a| names(&a.base))
            .unwrap_or_default();
        if !names.is_empty() || !evidence && self.uses_turn_fact(CRAFT_COST) {
            let craft = Crafting {
                names,
                cards: vec![],
            };
            self.play.links.crafting.insert(entry, craft);
        }
    }

    /// CR 702.167a. Whether the costs of a craft ability on top of the stack are being paid.
    pub(super) fn pays_for_craft(&self) -> bool {
        self.play
            .activating
            .as_ref()
            .is_some_and(|(_, a, _)| !collects_evidence(a))
            && self
                .play
                .stack
                .last()
                .is_some_and(|e| self.play.links.crafting.contains_key(&e.id))
    }

    /// CR 607.2a, 607.2q. From now on the cards exiled to pay for the spell `entry` are noted, if
    /// `item` is an additional cost that a printed ability with a link states.
    pub(super) fn begin_linked_cost(&mut self, entry: ObjectId, item: &CostAST) {
        let exiles = matches!(
            item,
            CostAST::Behold { exile: true, .. } | CostAST::ExileFromZone { .. }
        );
        if !exiles || self.play.links.crafting.contains_key(&entry) {
            return;
        }
        let spell = self
            .zones
            .object(entry)
            .is_some_and(|o| o.zone == ZoneId::Stack);
        let names: Vec<String> = self
            .face(entry)
            .filter(|_| spell)
            .into_iter()
            .flat_map(|f| &f.abilities)
            .filter(|a| {
                escapes_for(a, item)
                    || matches!(a, AbilityAST::Static(s) if s.effects.iter().any(|e| {
                    matches!(e, StaticEffect::Rule(r) if r.kind == RuleKind::AdditionalCostRequire
                        && r.cost.iter().flatten().any(|c| c == item))
                }))
            })
            .flat_map(|a| a.base().link_ids.clone().unwrap_or_default())
            .collect();
        if !names.is_empty() {
            let cards = vec![];
            let paid = Crafting { names, cards };
            self.play.links.crafting.insert(entry, paid);
        }
    }

    /// CR 607.2a, 702.66a. As [`World::begin_linked_cost`], for the cards exiled with the delve
    /// ability of the spell `entry`, if that ability has a link.
    pub(super) fn begin_linked_delve(&mut self, entry: ObjectId, delves: bool) {
        if !delves || self.play.links.crafting.contains_key(&entry) {
            return;
        }
        let spell = self
            .zones
            .object(entry)
            .is_some_and(|o| o.zone == ZoneId::Stack);
        let names: Vec<String> = self
            .face(entry)
            .filter(|_| spell)
            .into_iter()
            .flat_map(|f| &f.abilities)
            .filter(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == "DELVE"))
            .flat_map(|a| a.base().link_ids.clone().unwrap_or_default())
            .collect();
        if !names.is_empty() {
            let cards = vec![];
            let paid = Crafting { names, cards };
            self.play.links.crafting.insert(entry, paid);
        }
    }

    /// The permanent spell `entry` is about to enter: as [`World::craft_returns`], for its costs.
    pub(super) fn linked_spell_enters(&mut self, entry: ObjectId) {
        let links = &mut self.play.links;
        if let Some(paid) = links.crafting.get(&entry)
            && let Some(o) = self.zones.object(entry)
        {
            links.entering = Some((o.card, paid.clone()));
        }
    }

    /// The cards that `objects` are, before they are exiled to pay for the craft ability `entry`.
    /// Not the source itself, and no token or copy: only a card can be used.
    pub(super) fn craft_materials(
        &self,
        entry: ObjectId,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Vec<(CardId, ObjectId)> {
        if !matches!(
            action,
            CostAction::Exile { .. } | CostAction::Behold { exile: true }
        ) || !self.play.links.crafting.contains_key(&entry)
        {
            return vec![];
        }
        let on_stack = self.play.stack.iter().find(|e| e.id == entry);
        let source = on_stack.and_then(|e| e.source);
        let markers = self.events.markers();
        objects
            .iter()
            .filter(|&&id| Some(id) != source)
            // CR 731.3a. Each card of a merged permanent is exiled.
            .flat_map(|&id| self.parts(id).into_iter().map(move |card| (card, id)))
            .filter(|&(card, _)| {
                !(markers.is_token(card)
                    || markers.is_card_copy(card)
                    || markers.is_spell_copy(card))
            })
            .collect()
    }

    /// CR 702.167c. Notes which of `materials` the payment for `entry` did put into exile: a
    /// replacement can have sent one elsewhere.
    pub(super) fn note_craft_payment(
        &mut self,
        entry: ObjectId,
        materials: Vec<(CardId, ObjectId)>,
    ) {
        let exiled: Vec<_> = materials
            .into_iter()
            .filter_map(|(card, old)| self.zones.object_of_card(card).filter(|&id| id != old))
            .filter(|&id| self.in_exile(id))
            .collect();
        if let Some(craft) = self.play.links.crafting.get_mut(&entry) {
            craft.cards.extend(&exiled);
            // CR 607.2a. What an ability exiles as its evidence is exiled with the source itself.
            if let Some((source, ability, _)) = &self.play.activating
                && collects_evidence(ability)
                && !exiled.is_empty()
            {
                let links = self.play.links.crafted.entry(*source).or_default();
                for name in &craft.names {
                    links.entry(name.clone()).or_default().extend(&exiled);
                }
            }
        }
    }

    fn in_exile(&self, id: ObjectId) -> bool {
        self.zones
            .object(id)
            .is_some_and(|o| o.zone == ZoneId::Exile)
    }

    /// While the craft ability that is resolving returns `card`, the card has its link already.
    pub(super) fn craft_returns(&mut self, card: CardId) {
        let links = &mut self.play.links;
        let resolving = self.play.stack.last().map(|e| e.id);
        links.entering = resolving
            .and_then(|id| links.crafting.get(&id))
            .map(|craft| (card, craft.clone()));
    }

    /// CR 702.167c. The card of [`World::craft_returns`] became the permanent `id`, which keeps
    /// the link.
    pub(super) fn craft_returned(&mut self, id: ObjectId) {
        if let Some((_, craft)) = self.play.links.entering.take()
            && !craft.cards.is_empty()
        {
            let links = self.play.links.crafted.entry(id).or_default();
            for name in craft.names {
                links.insert(name, craft.cards.clone());
            }
        }
    }

    /// The card that instruction `index` of the haunt ability `e` is about to exile, with its
    /// object, if the ability names a link (CR 702.55a).
    pub(super) fn about_to_haunt(
        &self,
        e: &StackEntry,
        index: usize,
    ) -> Option<(CardId, Option<ObjectId>)> {
        let EntryKind::Triggered(t) = &e.kind else {
            return None;
        };
        let haunts = matches!(
            e.instructions.get(index..),
            Some([
                Instruction::Move {
                    objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                    to_zone: Zone::Exile,
                    ..
                },
                Instruction::Remember { key, into: MemoryStore::Linked, .. },
            ]) if key == HAUNTED
        );
        if !haunts || t.snapshot.as_ref()?.base.link_ids.is_none() {
            return None;
        }
        let source = e.source?;
        let card = self
            .zones
            .object(source)
            .map(|o| o.card)
            .or_else(|| self.lki.get(source).map(|l| l.card()))?;
        let now = self.zones.object_of_card(card);
        // A card that is in exile already was put there by something else.
        now.is_none_or(|id| !self.in_exile(id))
            .then_some((card, now))
    }

    /// CR 702.55b. `card` was exiled by the haunt ability `e` if it is in exile now. It then
    /// haunts the first target.
    pub(super) fn note_haunting(
        &mut self,
        e: &StackEntry,
        ctx: &EvalContext,
        (card, old): (CardId, Option<ObjectId>),
    ) {
        let EntryKind::Triggered(t) = &e.kind else {
            return;
        };
        if let Some(Some(Referent::Object(haunted))) = ctx.targets.first()
            && let Some(id) = self
                .zones
                .object_of_card(card)
                .filter(|&id| Some(id) != old)
            && self.in_exile(id)
            && let Some(ability) = &t.snapshot
        {
            let links = self.play.links.haunting.entry(id).or_default();
            for name in names(&ability.base) {
                links.insert(name, *haunted);
            }
        }
    }

    /// Drops links that nothing can read any more: the crafted permanent or the haunting card
    /// has gone, and no ability of it is waiting or on the stack (CR 113.7a). Cards that left
    /// exile stop counting.
    pub(super) fn prune_keyword_links(&mut self) {
        if self.play.links.is_empty() || self.play.hooks.set_aside {
            return;
        }
        let mut links = std::mem::take(&mut self.play.links);
        let mut read: std::collections::BTreeSet<ObjectId> =
            self.play.stack.iter().filter_map(|e| e.source).collect();
        read.extend(self.play.waiting.iter().filter_map(|(t, _)| t.source));
        let delayed = self.play.hooks.flow.delayed.registrations();
        read.extend(delayed.into_iter().map(|r| r.source));
        let kept = |id: &ObjectId| self.zones.object(*id).is_some() || read.contains(id);
        links.crafted.retain(|id, _| kept(id));
        links.haunting.retain(|id, _| kept(id));
        for named in links.crafted.values_mut() {
            for cards in named.values_mut() {
                cards.retain(|&id| self.in_exile(id));
            }
            named.retain(|_, cards| !cards.is_empty());
        }
        links.crafted.retain(|_, named| !named.is_empty());
        self.play.links = links;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::world;
    use crate::api::test_support::P1;

    fn holds(w: &World, tag: &[u8]) -> bool {
        let mut out = vec![];
        w.play.encode(&w.permanents, &mut out);
        out.windows(tag.len()).any(|b| b == tag)
    }
    fn exiled(w: &mut World) -> ObjectId {
        let top = w.library(P1)[0];
        w.move_card(top, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap()
    }
    fn read(w: &World, source: ObjectId, name: &str) -> Vec<Referent> {
        let ctx = w.linked_context(P1, source);
        ctx.linked.get(name).cloned().unwrap_or_default()
    }

    // REQ-NFR-006, REQ-CORE-006, REQ-CORE-007. CR 702.167c, 400.7.
    #[test]
    fn req_nfr_006_craft_links_are_state_until_they_mean_nothing() {
        let (mut w, permanent) = world(3, 0);
        let (one, two) = (exiled(&mut w), exiled(&mut w));
        let none = [&b"craft-costs"[..], b"craft-links", b"haunt-links"];
        assert!(none.iter().all(|tag| !holds(&w, tag)));
        let entry = ObjectId::new(900);
        let craft = Crafting {
            names: vec!["made".into()],
            cards: vec![one, two],
        };
        w.play.links.crafting.insert(entry, craft.clone());
        assert!(holds(&w, b"craft-costs"));
        let card = w.zones.object(permanent).unwrap().card;
        w.play.links.entering = Some((card, craft));
        assert_eq!(read(&w, permanent, "made").len(), 2, "as it enters");
        w.craft_returned(permanent);
        w.pop_entry(entry);
        assert!(!holds(&w, b"craft-costs"));
        assert!(holds(&w, b"craft-links"));
        let objects = [one, two].map(Referent::Object);
        assert_eq!(read(&w, permanent, "made"), objects);
        // Static sizes and conditions read the same cards.
        let fixed = crate::layers::statics::StaticFacts::linked_exiles(&w, permanent, "made");
        assert_eq!(fixed, [one, two]);
        w.move_card(one, ZoneKind::Hand, None, ZoneChangeCause::Other)
            .unwrap();
        w.prune_keyword_links();
        assert_eq!(read(&w, permanent, "made"), objects[1..]);
        w.move_card(permanent, ZoneKind::Hand, None, ZoneChangeCause::Other)
            .unwrap();
        w.prune_keyword_links();
        assert!(none.iter().all(|tag| !holds(&w, tag)));
    }

    // REQ-CORE-007. CR 707.10: each copy has the record for itself, also a copy of a copy.
    #[test]
    fn req_core_007_craft_record_of_a_copy_outlives_the_original() {
        let (mut w, permanent) = world(3, 0);
        let one = exiled(&mut w);
        let [original, copy, second] = [900, 901, 902].map(ObjectId::new);
        let craft = Crafting {
            names: vec!["made".into()],
            cards: vec![one],
        };
        w.play.links.crafting.insert(original, craft);
        w.play.links.entry_copied(original, copy);
        w.pop_entry(original);
        w.play.links.entry_copied(copy, second);
        w.pop_entry(copy);
        let left = w.play.links.crafting.remove(&second).unwrap();
        assert_eq!(left.cards, [one]);
        // Copying any other ability records nothing.
        w.play.links.entry_copied(permanent, copy);
        assert!(!holds(&w, b"craft-costs"));
    }

    // REQ-LOOP-001, REQ-NFR-006, REQ-TRG-001. CR 702.55b, 608.2h.
    #[test]
    fn req_loop_001_haunt_links_are_part_of_the_position() {
        let (mut w, haunted) = world(3, 0);
        let card = exiled(&mut w);
        let before = w.loop_position();
        let named = BTreeMap::from([("prey".to_owned(), haunted)]);
        w.play.links.haunting.insert(card, named);
        assert!(holds(&w, b"haunt-links"));
        assert_ne!(w.loop_position(), before);
        w.move_card(haunted, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        w.prune_keyword_links();
        assert_eq!(read(&w, card, "prey"), [Referent::Object(haunted)]);
        w.move_card(card, ZoneKind::Hand, None, ZoneChangeCause::Other)
            .unwrap();
        w.prune_keyword_links();
        assert!(!holds(&w, b"haunt-links"));
    }
}
