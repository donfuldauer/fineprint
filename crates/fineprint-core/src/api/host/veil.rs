// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Ids for the cards that the player of a determinized fork can't identify (REQ-API-004,
//! REQ-CORE-004).
//!
//! The match gives out card and object ids in the order of the submitted deck lists. So the id of
//! a card in a library or a hand tells which card it is, and the ids that are left in a library
//! tell which cards were drawn. A sample starts from a copy of the match in which these cards have
//! ids that follow from the public sizes of the zones alone.

use super::*;
use crate::interp::Referent;
use crate::resolve::EntryKind;
use crate::triggers::EventField;
use fineprint_base::ids::Timestamp;
use std::collections::BTreeSet;

/// The object ids given out here start above those that a match can issue: hidden objects get ids
/// from an even multiple of this number on, and the ends of moves from the next odd one on.
const RANGE: u64 = 1 << 48;

impl World {
    /// Gives every library and hand card that `viewer` can't identify an id which doesn't depend
    /// on which card it is, and drops what else tells it: who else knows it, when it got its
    /// timestamp, and between which objects it moved. Definitions stay with their card, so the
    /// copy is the same game under other names.
    ///
    /// `known` are cards that the viewer learns in the open action. They keep their ids. The
    /// objects `named` keep their object id only, because an answer of the action names them.
    pub(in crate::api) fn veil(
        &mut self,
        viewer: PlayerId,
        known: &BTreeSet<CardId>,
        named: &BTreeSet<ObjectId>,
    ) {
        let viewers = self.play.control.viewing_players(viewer);
        let partner = crate::format::paired::partner(&self.game, viewer);
        let named = &(named | &self.referenced());
        let ids = self.zones.all_object_ids().into_iter();
        let highest = ids.map(ObjectId::get).max().unwrap_or(0);
        // A fork of a fork takes the next two ranges.
        let base = (highest / (2 * RANGE) + 1).saturating_mul(2 * RANGE);
        let mut next = base;
        let tracked = self.tracked_cards();
        let mut objects = BTreeMap::new();
        let mut cards = BTreeMap::new();
        for player in self.zones.players() {
            let mut slots = Vec::new();
            for zone in [ZoneId::Library(player), ZoneId::Hand(player)] {
                let seen = zone == ZoneId::Hand(viewer)
                    || partner.is_some_and(|p| zone == ZoneId::Hand(p));
                let ids = self.zones.contents(zone).into_iter();
                slots.extend(
                    ids.filter_map(|id| self.zones.object(id).copied())
                        .filter(|o| {
                            !seen
                                && !known.contains(&o.card)
                                && !tracked.contains(&o.card)
                                && !self.events.markers().is_token(o.card)
                                && !crate::fork::identifies_card(
                                    &self.play.knowledge,
                                    &self.permanents,
                                    *o,
                                    o.card,
                                    &viewers,
                                )
                        }),
                );
            }
            let mut sorted: Vec<CardId> = slots.iter().map(|o| o.card).collect();
            sorted.sort_unstable();
            for (o, card) in slots.into_iter().zip(sorted) {
                let id = if named.contains(&o.id) {
                    o.id
                } else {
                    next = next.saturating_add(1);
                    ObjectId::new(next)
                };
                objects.insert(o.id, (id, card));
                cards.insert(o.card, card);
            }
        }
        self.zones.relabel(&objects);
        self.rename_cards(&cards);
        let card = |c: CardId| cards.get(&c).copied().unwrap_or(c);
        self.play.knowledge.seen_by(&self.zones, &viewers, card);
        self.veil_timestamps(&objects);
        self.veil_moves(viewer, partner, base.saturating_add(RANGE));
    }

    /// The shuffled library `order` of `player`. In a determinized fork that begins before a
    /// restart, the opening hand which its player saw comes on top (REQ-API-004, REQ-TURN-003).
    /// A card that the sampled library lacks stays as it was shuffled.
    pub(super) fn deal_again(
        &mut self,
        player: PlayerId,
        mut order: Vec<ObjectId>,
    ) -> Vec<ObjectId> {
        let deals = &mut self.play.deals;
        if !deals.restarted {
            return order;
        }
        let hand = deals.hands.get_mut(&player).and_then(|h| h.pop_front());
        for (at, name) in hand.into_iter().flatten().enumerate() {
            let is = |id: &ObjectId| {
                let card = self.zones.object(*id).map(|o| o.card);
                let def = card.and_then(|card| self.defs.get(&card));
                def.is_some_and(|def| def.card_def_id == name)
            };
            if let Some(from) = (at..order.len()).find(|&i| order.get(i).is_some_and(&is)) {
                order.swap(at, from);
            }
        }
        order
    }

    /// The cards that the rules follow by their own id wherever they go: leaders and what comes with
    /// them (CR 903.3), companions, and cards with a special back (CR 718.6).
    fn tracked_cards(&self) -> BTreeSet<CardId> {
        let command = &self.play.command;
        let mut out: BTreeSet<CardId> = self.zones.special_backs.keys().copied().collect();
        out.extend(command.leaders.keys());
        out.extend(command.signatures.keys());
        out.extend(command.casts.keys());
        out.extend(self.play.companions.values().map(|&(_, card)| card));
        out
    }

    /// The objects that something other than the zones refers to, so that they need their ids: a
    /// memory, a permission to play them, or an ability on the stack or about to go there.
    fn referenced(&self) -> BTreeSet<ObjectId> {
        let mut out: BTreeSet<ObjectId> = self.memories.ids().into_iter().collect();
        out.extend(self.play.hooks.grants.iter().map(|(grant, _)| grant.object));
        let mut bound = |bindings: &BTreeMap<String, EventField>| {
            for field in bindings.values() {
                match field {
                    EventField::Object(id) => {
                        out.insert(*id);
                    }
                    EventField::Objects(ids) => out.extend(ids),
                    EventField::Player(_) | EventField::Value(_) => (),
                }
            }
        };
        for entry in &self.play.stack {
            if let EntryKind::Triggered(trigger) = &entry.kind {
                bound(&trigger.bindings);
                trigger.occurrences.iter().for_each(&mut bound);
            }
        }
        let waiting = self.play.waiting.iter().map(|(trigger, _)| trigger);
        for trigger in waiting.chain(&self.play.inherent) {
            bound(&trigger.bindings);
            trigger.occurrences.iter().for_each(&mut bound);
        }
        for entry in &self.play.stack {
            out.extend(entry.source);
        }
        if let Some(ctx) = &self.play.hooks.current {
            let bound = ctx.bindings.values().chain(ctx.linked.values()).flatten();
            out.extend(bound.filter_map(|r| match r {
                Referent::Object(id) => Some(*id),
                Referent::Player(_) => None,
            }));
        }
        out
    }

    /// Everything but the zones and the knowledge that names a library or hand card by its id.
    fn rename_cards(&mut self, new: &BTreeMap<CardId, CardId>) {
        let of = |card: CardId| new.get(&card).copied().unwrap_or(card);
        let defs = self.defs.iter().map(|(&card, def)| (of(card), def.clone()));
        self.defs = Arc::new(defs.collect());
        let pairs = std::mem::take(&mut self.play.parent_cards);
        self.play.parent_cards = pairs.into_iter().map(|(c, p)| (of(c), p)).collect();
        for excluded in &mut self.play.returned_children {
            *excluded = excluded.iter().map(|&card| of(card)).collect();
        }
        self.lki.retain(|r| !new.contains_key(&r.card()));
        self.play.digital.rename(of);
    }

    /// The timestamps of library cards ascend in the order of the deck lists. A hidden card needs
    /// none that differs from the others: nothing in a library or a hand is ordered by it. An
    /// object that is gone from everywhere needs none at all.
    fn veil_timestamps(&mut self, new: &BTreeMap<ObjectId, (ObjectId, CardId)>) {
        let entries = self.game.timestamps().entries();
        let here = |id: &ObjectId| {
            self.zones.object(*id).is_some() || self.play.stack.iter().any(|e| e.id == *id)
        };
        let mut objects: BTreeMap<ObjectId, Timestamp> = entries
            .objects
            .iter()
            .filter(|(id, _)| here(id) && !new.contains_key(id))
            .map(|(&id, &stamp)| (id, stamp))
            .collect();
        let first = Timestamp::new(1);
        objects.extend(new.values().map(|&(id, _)| (id, first)));
        let ledger = crate::layers::TimestampLedger::from_entries(
            objects,
            entries.counters.clone(),
            entries.stickers.clone(),
        );
        *self.game.timestamps_mut() = ledger;
    }

    /// The event log tells which library card became which hand card, and so on. Neither end of a
    /// move in a hidden zone stays, except in a hand that the viewer sees. The events that are
    /// still to be looked at keep theirs.
    fn veil_moves(&mut self, viewer: PlayerId, partner: Option<PlayerId>, base: u64) {
        let subjects = self.play.control.viewing_players(viewer);
        let mut next = base;
        let zones = &self.zones;
        self.events.relabel_moves(self.play.cursor, |zone, id| {
            let hidden = match zone {
                ZoneId::Library(_) => true,
                ZoneId::Hand(p) => !subjects.contains(&p) && partner != Some(p),
                _ => false,
            };
            if !hidden || zones.object(id).is_some() {
                return id;
            }
            next = next.saturating_add(1);
            ObjectId::new(next)
        });
    }
}

/// REQ-API-004, REQ-CORE-004 (#454). The order of a hidden library shows in nothing that names or
/// orders its cards, before and after a draw.
#[test]
fn req_api_004_ids_do_not_tell_the_order_of_a_hidden_library() {
    use crate::api::host::host_tests::world;
    use crate::api::test_support::{P1, P2};
    for drawn in [0, 2] {
        let mut all = [false, true].map(|reversed| {
            let (mut w, _) = world(6, 0);
            let mut order = w.library(P2);
            if reversed {
                order.reverse();
            }
            w.set_library(P2, order).unwrap();
            for _ in 0..drawn {
                w.execute_one(GameEvent::Draw { player: P2 }).unwrap();
            }
            w.play.cursor = w.events.log().len();
            w
        });
        assert_ne!(all[0].zones, all[1].zones);
        for w in &mut all {
            w.veil(P1, &BTreeSet::new(), &BTreeSet::new());
        }
        let [a, b] = all;
        assert_eq!(a.zones, b.zones, "{drawn}");
        assert_eq!(a.play.knowledge, b.play.knowledge, "{drawn}");
        assert_eq!(a.events.log(), b.events.log(), "{drawn}");
        assert_eq!(a.game.timestamps(), b.game.timestamps(), "{drawn}");
    }
}
