// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! New names for what the player of a determinized fork can't identify (REQ-API-004,
//! REQ-CORE-004).
//!
//! The match gives out ids in the order of the submitted deck lists. So the id of a card in a
//! library, in a hand or face down tells which card it is, and the ids of the objects that it was
//! before tell where it came from. A sample starts from a copy of the match in which all of these
//! have ids that follow from the public state alone. Every part of the state is renamed at once
//! (see [`crate::rename`]), so whatever refers to such a card still does.

use super::*;
use crate::rename::{Names, Rename};
use crate::zones::ObjectRecord;
use fineprint_base::ids::Timestamp;
use fineprint_base::prng::Pcg64Dxsm;
use std::collections::BTreeSet;

/// The object ids given out here start above those that a match can issue: hidden objects get ids
/// from an even multiple of this number on, and those that are gone from the next odd one on.
const RANGE: u64 = crate::rename::HIDDEN;

/// What the player of a fork knows besides what the world itself tells.
#[derive(Default)]
pub(in crate::api) struct Told<'a> {
    /// Cards that the player learns in the open action. They keep their ids.
    pub(in crate::api) cards: BTreeSet<CardId>,
    /// Library cards that a child game showed the player, each with what orders them. The player
    /// knows what they are but not their ids, so these are given out again as well.
    pub(in crate::api) linked: BTreeMap<CardId, Link>,
    /// Objects that the player was offered or named. They keep their ids.
    pub(in crate::api) objects: BTreeSet<ObjectId>,
    /// The answers of the open action.
    pub(in crate::api) answers: &'a [ChoiceResponse],
}

/// The deepest game that showed a card of an enclosing game, by depth, and the card's id there.
pub(in crate::api) type Link = (usize, CardId);

/// Reads which lists of a state name each id, and when it was first met, and changes none. Two
/// hidden cards are told apart by nothing but that.
#[derive(Default)]
struct Order {
    objects: BTreeMap<ObjectId, Met>,
    cards: BTreeMap<CardId, Met>,
    stamps: BTreeSet<Timestamp>,
    group: usize,
    next: usize,
    /// The zone of each object that the player can't identify, and of each that left such a zone.
    zones: BTreeMap<ObjectId, ZoneId>,
}

/// The lists that name an id, ascending, and when it was first met.
type Met = (Vec<usize>, usize);

impl Order {
    fn meet<K: Ord>((group, next): (usize, &mut usize), met: &mut BTreeMap<K, Met>, id: K) {
        *next = next.saturating_add(1);
        let first = *next;
        met.entry(id).or_insert((vec![], first)).0.push(group);
    }

    /// What tells the object or its card from others. One that nothing names comes last.
    fn of(&self, o: &ObjectRecord) -> (bool, Vec<usize>, usize) {
        let object = self.objects.get(&o.id).cloned().unwrap_or_default();
        let card = self.cards.get(&o.card).cloned().unwrap_or_default();
        let first = match (object.1, card.1) {
            (0, at) | (at, 0) => at,
            (a, b) => a.min(b),
        };
        let mut groups = object.0;
        groups.extend(card.0);
        groups.sort_unstable();
        (groups.is_empty(), groups, first)
    }
}

impl Names for Order {
    fn object(&mut self, id: ObjectId) -> ObjectId {
        Order::meet((self.group, &mut self.next), &mut self.objects, id);
        id
    }
    fn card(&mut self, id: CardId) -> CardId {
        Order::meet((self.group, &mut self.next), &mut self.cards, id);
        id
    }
    fn timestamp(&mut self, stamp: Timestamp) -> Timestamp {
        self.stamps.insert(stamp);
        stamp
    }
    fn group(&mut self) {
        self.group = self.group.saturating_add(1);
    }
    fn remembered(
        &mut self,
        _: &mut BTreeMap<ZoneId, usize>,
        object: ObjectId,
        card: CardId,
    ) -> Option<(ObjectId, CardId)> {
        self.zones.contains_key(&object).then_some((object, card))
    }
}

/// The new names of a sample.
#[derive(Clone)]
pub(in crate::api) struct Veil {
    objects: BTreeMap<ObjectId, ObjectId>,
    cards: BTreeMap<CardId, CardId>,
    stamps: BTreeMap<Timestamp, Timestamp>,
    unknown: BTreeSet<CardId>,
    zones: BTreeMap<ObjectId, ZoneId>,
    /// Stands for an object that is gone, no matter which.
    gone: ObjectId,
    /// The new unknown objects of each zone, with their cards.
    places: BTreeMap<ZoneId, Vec<(ObjectId, CardId)>>,
}

impl Veil {
    /// The new ids of the cards that have one.
    pub(in crate::api) fn into_cards(self) -> BTreeMap<CardId, CardId> {
        self.cards
    }
}

impl Names for Veil {
    fn object(&mut self, id: ObjectId) -> ObjectId {
        self.objects.get(&id).copied().unwrap_or(id)
    }
    fn card(&mut self, id: CardId) -> CardId {
        self.cards.get(&id).copied().unwrap_or(id)
    }
    fn timestamp(&mut self, stamp: Timestamp) -> Timestamp {
        self.stamps.get(&stamp).copied().unwrap_or(stamp)
    }
    fn remembered(
        &mut self,
        nth: &mut BTreeMap<ZoneId, usize>,
        object: ObjectId,
        card: CardId,
    ) -> Option<(ObjectId, CardId)> {
        let zone = *self.zones.get(&object)?;
        if !self.unknown.contains(&card) {
            // It left the zone, once or more often: only that the object is gone matters.
            return Some((self.gone, self.card(card)));
        }
        let places = self.places.get(&zone).map_or(&[][..], Vec::as_slice);
        let at = nth.entry(zone).or_default();
        *at = at.saturating_add(1);
        // More than are left there: the first ones again.
        let place = places.iter().cycle().nth(at.saturating_sub(1)).copied();
        // An empty zone has none, so a name that nothing else has.
        Some(place.unwrap_or((self.gone, CardId::new(u64::MAX))))
    }
}

/// What the player of a fork can't identify among the cards of one owner.
#[derive(Default)]
struct Hidden {
    /// Library cards, then hand cards, that the player can't identify at all.
    unknown: Vec<ObjectRecord>,
    /// Library and hand cards whose identity but not whose object the player knows.
    told: Vec<ObjectRecord>,
    /// The same, but the player doesn't know the id of the card.
    linked: Vec<(Link, ObjectRecord)>,
    /// Cards that are face down in a public zone, by object.
    face_down: Vec<CardId>,
    /// The same in the command zone. They belong to no deck (CR 702.106a).
    agendas: Vec<CardId>,
}

impl Hidden {
    /// Deals the ids of the unknown cards out again in ascending order, but each leader to a random
    /// place. Returns the card for each object of `unknown` and `linked`.
    fn deal(
        &self,
        leaders: &BTreeSet<CardId>,
        prng: &mut Pcg64Dxsm,
        veil: &mut Veil,
    ) -> Vec<(ObjectId, CardId)> {
        let deck = self.unknown.iter().map(|o| o.card);
        let (mut leading, deck): (Vec<_>, Vec<_>) = deck.partition(|card| leaders.contains(card));
        leading.sort_unstable();
        let mut old = deck;
        old.extend(&self.face_down);
        old.extend(self.linked.iter().map(|(_, o)| o.card));
        let mut sorted = old.clone();
        sorted.sort_unstable();
        veil.cards
            .extend(old.into_iter().zip(sorted.iter().copied()));
        let mut agendas = self.agendas.clone();
        agendas.sort_unstable();
        let agendas = self.agendas.iter().copied().zip(agendas);
        veil.cards.extend(agendas);

        let mut free: Vec<usize> = (0..self.unknown.len()).collect();
        prng.shuffle(&mut free);
        let leading: BTreeMap<usize, CardId> = free.into_iter().zip(leading).collect();
        let mut rest = sorted.into_iter();
        let objects = self.unknown.iter().enumerate();
        let mut dealt: Vec<(ObjectId, CardId)> = objects
            .filter_map(|(at, o)| {
                let card = leading.get(&at).copied().or_else(|| rest.next());
                Some((o.id, card?))
            })
            .collect();
        // Where they lie in the library isn't known either: below the others until it is shuffled.
        let linked = self.linked.iter();
        dealt.extend(linked.map(|(_, o)| (o.id, veil.card(o.card))));
        dealt
    }
}

/// Whether a player who sees what `viewers` see can't see into `zone`.
fn conceals(zone: ZoneId, viewers: &BTreeSet<PlayerId>, partner: Option<PlayerId>) -> bool {
    match zone {
        ZoneId::Library(_) => true,
        ZoneId::Hand(p) => !viewers.contains(&p) && partner != Some(p),
        _ => false,
    }
}

/// Collects the timestamps of a part of the state.
struct Stamps<'a>(&'a mut BTreeSet<Timestamp>);

impl Names for Stamps<'_> {
    fn object(&mut self, id: ObjectId) -> ObjectId {
        id
    }
    fn card(&mut self, id: CardId) -> CardId {
        id
    }
    fn timestamp(&mut self, stamp: Timestamp) -> Timestamp {
        self.0.insert(stamp);
        stamp
    }
}

impl World {
    /// Gives every id that would tell `viewer` more than they know a new one, and drops what else
    /// tells it: who else knows a hidden card, when it got its timestamp, and between which
    /// objects it moved. Returns the new names, for the answers of the open action.
    ///
    /// `prng` decides where a hidden leader is: everybody knows which card is one, so it keeps its
    /// id. A card with a special back keeps its id and its place, which its back tells
    /// (CR 718.6).
    pub(in crate::api) fn veil(
        &mut self,
        viewer: PlayerId,
        told: &Told<'_>,
        prng: &mut Pcg64Dxsm,
    ) -> Veil {
        let viewers = self.play.control.viewing_players(viewer);
        let partner = crate::format::paired::partner(&self.game, viewer);
        // Of the match, not of its state: the next run sets them.
        self.play.unfinished = None;
        self.play.decision = None;
        self.play.last_decision = None;
        self.play.open = Default::default();

        let mut hidden = self.hidden_cards(&viewers, partner, told);
        let unknown: BTreeSet<CardId> = hidden
            .values()
            .flat_map(|h| {
                let cards = h.unknown.iter().map(|o| o.card);
                cards.chain(h.face_down.iter().chain(&h.agendas).copied())
            })
            .collect();
        self.lki.retain(|r| !unknown.contains(&r.card()));
        let concealed = |h: &Hidden| -> Vec<ObjectId> {
            let linked = h.linked.iter().map(|(_, o)| o);
            let objects = h.unknown.iter().chain(&h.told).chain(linked);
            let objects = objects.map(|o| o.id);
            objects.filter(|id| !told.objects.contains(id)).collect()
        };
        let objects: BTreeSet<ObjectId> = hidden.values().flat_map(concealed).collect();
        let everything = hidden.values().flat_map(|h| {
            let linked = h.linked.iter().map(|(_, o)| o);
            h.unknown.iter().chain(&h.told).chain(linked)
        });
        let untimed: BTreeSet<ObjectId> = everything.map(|o| o.id).collect();
        self.drop_timestamps(&untimed);

        let mut zones = self.departed(&viewers, partner);
        // A move between two hidden zones tells nobody else which card it was.
        self.lki.retain(|r| {
            let left = zones.get(&r.object());
            !left.is_some_and(|&(_, _, to)| conceals(to, &viewers, partner))
        });
        let slots = hidden.values().flat_map(|h| &h.unknown);
        zones.extend(slots.map(|o| (o.id, (0, o.zone, o.zone))));
        let gone = zones.clone();
        let zones: BTreeMap<_, _> = zones.into_iter().map(|(id, (_, z, _))| (id, z)).collect();
        let mut order = Order {
            zones: zones.clone(),
            ..Order::default()
        };
        order.stamps.insert(Timestamp::new(1));
        for answer in told.answers {
            answer.clone().rename(&mut order);
        }
        self.rename_references(&mut order);
        self.events.clone().rename(&mut Stamps(&mut order.stamps));

        let ids = self.zones.all_object_ids().into_iter();
        let highest = ids.map(ObjectId::get).max().unwrap_or(0);
        // A fork of a fork takes the next two ranges.
        let base = (highest / (2 * RANGE) + 1).saturating_mul(2 * RANGE);
        let mut veil = Veil {
            objects: BTreeMap::new(),
            cards: BTreeMap::new(),
            stamps: BTreeMap::new(),
            unknown,
            zones,
            gone: ObjectId::new(base.saturating_add(RANGE)),
            places: BTreeMap::new(),
        };
        let mut next = base;
        let mut places = Vec::new();
        let leaders = self.leading_cards();
        for h in hidden.values_mut() {
            h.unknown
                .sort_by_key(|o| (o.zone.kind() == ZoneKind::Hand, order.of(o)));
            h.told.sort_by_key(|o| (order.of(o), o.card));
            h.linked.sort_by_key(|&(link, _)| link);
            for id in concealed(h) {
                next = next.saturating_add(1);
                veil.objects.insert(id, ObjectId::new(next));
            }
            places.extend(h.deal(&leaders, prng, &mut veil));
        }
        let mut gone: Vec<_> = gone
            .into_iter()
            .filter(|(id, _)| self.zones.object(*id).is_none())
            .map(|(id, (at, _, _))| {
                let met = order.objects.get(&id).cloned();
                ((at, met.unwrap_or_default()), id)
            })
            .collect();
        gone.sort();
        let gone = gone.into_iter().map(|(_, id)| id);
        let mut aliases = (base.saturating_add(RANGE)..).skip(1);
        veil.objects
            .extend(gone.zip((&mut aliases).map(ObjectId::new)));
        self.veil_moves(&viewers, partner, &objects, &mut aliases);
        for (stamp, rank) in order.stamps.into_iter().zip(1..) {
            veil.stamps.insert(stamp, Timestamp::new(rank));
        }
        self.game.reset_timestamps(veil.stamps.len() as u64);

        for (id, card) in &mut places {
            if let Some(o) = self.zones.object(*id) {
                let new = veil.object(*id);
                veil.places.entry(o.zone).or_default().push((new, *card));
                *id = new;
            }
        }
        self.rename_references(&mut veil);
        self.rename_places(&mut veil);
        self.zones.arrange(&places);
        self.untimed(untimed.into_iter().map(|id| veil.object(id)).collect());
        self.play.knowledge.seen_by(&self.zones, &viewers);
        veil
    }

    /// The cards that a player who sees what `viewers` see can't identify, by owner.
    fn hidden_cards(
        &self,
        viewers: &BTreeSet<PlayerId>,
        partner: Option<PlayerId>,
        told: &Told<'_>,
    ) -> BTreeMap<PlayerId, Hidden> {
        let mut out = BTreeMap::<PlayerId, Hidden>::new();
        let identified = |o: ObjectRecord, card| {
            partner.is_some_and(|p| o.zone == ZoneId::Hand(p))
                || crate::fork::identifies_card(
                    &self.play.knowledge,
                    &self.permanents,
                    o,
                    card,
                    viewers,
                )
        };
        let fixed = |card: CardId| {
            self.zones.special_backs.contains_key(&card) || self.events.markers().is_token(card)
        };
        let known = |card: CardId| told.cards.contains(&card) || fixed(card);
        let leaders = self.leading_cards();
        let mut ids = Vec::new();
        for player in self.zones.players() {
            ids.extend(self.zones.contents(ZoneId::Library(player)));
            ids.extend(self.zones.contents(ZoneId::Hand(player)));
        }
        for o in ids.into_iter().filter_map(|id| self.zones.object(id)) {
            if identified(*o, o.card) {
                continue;
            }
            let of = out.entry(o.owner).or_default();
            let link = told.linked.get(&o.card);
            if known(o.card) {
                of.told.push(*o);
            } else if let Some(&link) = link {
                // CR 903.3. Everybody knows the card that leads a deck.
                if leaders.contains(&o.card) {
                    of.told.push(*o);
                } else {
                    of.linked.push((link, *o));
                }
            } else {
                of.unknown.push(*o);
            }
        }
        let mut open = self.zones.all_object_ids();
        open.sort_unstable();
        for o in open.into_iter().filter_map(|id| self.zones.object(id)) {
            if !o.zone.kind().is_public() {
                continue;
            }
            for card in crate::fork::physical_cards(o, &self.permanents) {
                if identified(*o, card) || known(card) || leaders.contains(&card) {
                    continue;
                }
                let of = out.entry(o.owner).or_default();
                if o.zone == ZoneId::Command {
                    of.agendas.push(card);
                } else {
                    of.face_down.push(card);
                }
            }
        }
        out
    }

    /// The cards of which everybody knows that they lead a deck, wherever they are (CR 903.3).
    pub(in crate::api) fn leading_cards(&self) -> BTreeSet<CardId> {
        let command = &self.play.command;
        let leaders = command.leaders.keys().chain(command.signatures.keys());
        let mut out: BTreeSet<CardId> = leaders.chain(command.casts.keys()).copied().collect();
        out.extend(self.play.companions.values().map(|&(_, card)| card));
        out
    }

    /// Everything that refers to objects and cards, apart from the zones themselves, the log, and
    /// what is kept for each card of a deck.
    fn rename_references(&mut self, to: &mut dyn Names) {
        let World {
            play,
            game,
            zones: _,
            ids: _,
            permanents,
            memories,
            lki,
            events: _,
            replacements,
            sba_env,
            defs: _,
            scheduler,
            catalog: _,
            vocabulary: _,
            texts: _,
            live: _,
            format: _,
            start: _,
            starting_player: _,
            turn_state: _,
            game_over: _,
        } = self;
        for edit in &mut play.interventions {
            edit.movement.rename(to);
        }
        play.rename(to);
        game.rename(to);
        permanents.rename(to);
        memories.rename(to);
        lki.rename(to);
        replacements.rename(to);
        sba_env.rename(to);
        scheduler.rename(to);
    }

    /// What [`World::rename_references`] leaves out.
    fn rename_places(&mut self, to: &mut dyn Names) {
        self.zones.rename(to);
        self.events.rename(to);
        self.defs.rename(to);
        self.play.knowledge.rename(to);
        self.play.digital.rename(to);
        self.play.returned_children.rename(to);
        // The other side is a card of the enclosing game.
        let pairs = std::mem::take(&mut self.play.parent_cards);
        let pairs = pairs
            .into_iter()
            .map(|(card, parent)| (to.card(card), parent));
        self.play.parent_cards = pairs.collect();
    }

    /// Takes the timestamps of `hidden` away, and those of objects that are gone from everywhere:
    /// library cards got theirs in the order of the deck lists.
    fn drop_timestamps(&mut self, hidden: &BTreeSet<ObjectId>) {
        let entries = self.game.timestamps().entries();
        let here = |id: &ObjectId| {
            self.zones.object(*id).is_some() || self.play.stack.iter().any(|e| e.id == *id)
        };
        let objects = entries.objects.iter();
        let ledger = crate::layers::TimestampLedger::from_entries(
            objects
                .filter(|(id, _)| here(id) && !hidden.contains(id))
                .map(|(&id, &stamp)| (id, stamp))
                .collect(),
            entries.counters.clone(),
            entries.stickers.clone(),
        );
        *self.game.timestamps_mut() = ledger;
    }

    /// Gives the hidden cards one timestamp. Nothing in a library or a hand is ordered by it.
    fn untimed(&mut self, hidden: Vec<ObjectId>) {
        let entries = self.game.timestamps().entries();
        let mut objects = entries.objects.clone();
        objects.extend(hidden.into_iter().map(|id| (id, Timestamp::new(1))));
        let ledger = crate::layers::TimestampLedger::from_entries(
            objects,
            entries.counters.clone(),
            entries.stickers.clone(),
        );
        *self.game.timestamps_mut() = ledger;
    }

    /// The objects that left a zone hidden from the viewer, each with the batch in which it did, that
    /// zone and the one it went to.
    fn departed(
        &self,
        viewers: &BTreeSet<PlayerId>,
        partner: Option<PlayerId>,
    ) -> BTreeMap<ObjectId, (usize, ZoneId, ZoneId)> {
        let mut gone = BTreeMap::new();
        for (at, batch) in self.events.log().batches().iter().enumerate() {
            for event in &batch.events {
                if let crate::events::Outcome::ZoneChange(moved) = &event.outcome
                    && conceals(moved.from, viewers, partner)
                    && self.zones.object(moved.old).is_none()
                {
                    gone.entry(moved.old).or_insert((at, moved.from, moved.to));
                }
            }
        }
        gone
    }

    /// The event log tells which library card became which hand card, and so on. Neither end of a
    /// move in a hidden zone stays, except in a hand that the viewer sees. The events that are
    /// still to be looked at keep both ends together.
    fn veil_moves(
        &mut self,
        viewers: &BTreeSet<PlayerId>,
        partner: Option<PlayerId>,
        concealed: &BTreeSet<ObjectId>,
        aliases: &mut impl Iterator<Item = u64>,
    ) {
        let zones = &self.zones;
        self.events.relabel_moves(self.play.cursor, |zone, id| {
            let new = concealed.contains(&id) || zones.object(id).is_none();
            let cut = new && conceals(zone, viewers, partner);
            let alias = cut.then(|| aliases.next()).flatten();
            alias.map_or(id, ObjectId::new)
        });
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
            let mut prng = Pcg64Dxsm::from_u64_seed(1);
            w.veil(P1, &Told::default(), &mut prng);
        }
        let [a, b] = all;
        assert_eq!(a.zones, b.zones, "{drawn}");
        assert_eq!(a.play.knowledge, b.play.knowledge, "{drawn}");
        assert_eq!(a.events.log(), b.events.log(), "{drawn}");
        assert_eq!(a.game.timestamps(), b.game.timestamps(), "{drawn}");
    }
}
