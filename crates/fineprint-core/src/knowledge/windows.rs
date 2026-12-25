// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Cards in a hand that stay revealed until something happens (REQ-CORE-004, CR 701.20a).
//!
//! While a card is on record here every player identifies it, a hidden departure of another card
//! of that hand does not make anyone forget it, and its own departure is seen by everyone. The
//! end of a record changes nothing else: what the players know is then an ordinary memory.

use std::collections::BTreeSet;
use std::sync::Arc;

use fineprint_base::encode::{CanonicalEncode, put_len, put_variant};
use fineprint_base::ids::{CardId, ObjectId, PlayerId};

use super::{Knowledge, KnowledgeError, record_of};
use crate::zones::{ObjectRecord, ZoneKind, Zones};

/// Why a card in a hand is still revealed. A card can have several reasons; it stays revealed
/// until the last one ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum RevealedUntil {
    /// CR 702.57b: until a step or phase that isn't an upkeep step begins.
    UpkeepEnds,
    /// CR 701.20a: until the triggered ability it caused is put onto the stack, or a player
    /// would receive priority without that.
    Placed,
    /// CR 702.49b, 702.94b: until this ability leaves the stack.
    LeavesStack(ObjectId),
}

/// A card that stays revealed: the object it is in the hand (CR 400.7) and the reasons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Revealed {
    object: ObjectId,
    reasons: BTreeSet<RevealedUntil>,
}

/// Every card that was shown and to whom, in order, also to those who knew it already; `None`
/// unless it is asked for (REQ-API-004). Only a run that a determinized fork makes and drops asks
/// for it. So it is no part of the state: never compared, printed, encoded or saved.
#[derive(Clone, Default)]
pub(super) struct Shows(Option<Arc<Vec<Show>>>);

type Show = (CardId, BTreeSet<PlayerId>);

impl Shows {
    pub(super) fn push(&mut self, card: CardId, players: &[PlayerId]) {
        if let Some(shows) = &mut self.0 {
            Arc::make_mut(shows).push((card, players.iter().copied().collect()));
        }
    }
}

impl PartialEq for Shows {
    fn eq(&self, _: &Shows) -> bool {
        true
    }
}

impl Eq for Shows {}

impl std::fmt::Debug for Shows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Shows")
    }
}

impl Knowledge {
    /// Records from now on what is shown, for [`Knowledge::shown_to`].
    pub(crate) fn record_shows(&mut self) {
        self.shows = Shows(Some(Arc::default()));
    }

    pub(crate) fn records_shows(&self) -> bool {
        self.shows.0.is_some()
    }

    /// The cards recorded as shown to one of `players`, in order, repetitions included.
    pub(crate) fn shown_to(&self, players: &BTreeSet<PlayerId>) -> Vec<CardId> {
        let shows = self.shows.0.iter().flat_map(|shows| shows.iter());
        shows
            .filter(|(_, to)| !to.is_disjoint(players))
            .map(|&(card, _)| card)
            .collect()
    }

    /// Reveals the card `id` to every player and, if it is in a hand, keeps it revealed `until`
    /// then (CR 701.20a).
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownObject`]; the state is then unchanged.
    pub(crate) fn reveal_until(
        &mut self,
        zones: &Zones,
        id: ObjectId,
        until: RevealedUntil,
    ) -> Result<(), KnowledgeError> {
        let record = record_of(zones, id)?;
        self.add_players(record.card, zones.players());
        if record.zone.kind() == ZoneKind::Hand {
            let open = Arc::make_mut(&mut self.revealed)
                .entry(record.card)
                .or_insert_with(|| Revealed {
                    object: id,
                    reasons: BTreeSet::new(),
                });
            if open.object != id {
                open.object = id;
                open.reasons.clear();
            }
            open.reasons.insert(until);
        }
        Ok(())
    }

    /// Whether the card in a hand that `id` is stays revealed for the reason `until`.
    pub(crate) fn is_revealed_until(
        &self,
        zones: &Zones,
        id: ObjectId,
        until: RevealedUntil,
    ) -> bool {
        zones
            .object(id)
            .and_then(|r| self.record(r))
            .is_some_and(|open| open.reasons.contains(&until))
    }

    /// Ends every reason for which `ended` holds.
    pub(crate) fn end_reveals(&mut self, ended: impl Fn(RevealedUntil) -> bool) {
        if self
            .revealed
            .values()
            .flat_map(|open| &open.reasons)
            .any(|&r| ended(r))
        {
            Arc::make_mut(&mut self.revealed).retain(|_, open| {
                open.reasons.retain(|&r| !ended(r));
                !open.reasons.is_empty()
            });
        }
    }

    /// Drops the records of objects that are no longer in a hand (CR 400.7, 800.4a).
    pub(crate) fn prune_reveals(&mut self, zones: &Zones) {
        let held = |open: &Revealed| {
            zones
                .object(open.object)
                .is_some_and(|r| r.zone.kind() == ZoneKind::Hand)
        };
        if !self.revealed.values().all(held) {
            Arc::make_mut(&mut self.revealed).retain(|_, open| held(open));
        }
    }

    /// Takes over which cards `other` keeps revealed, and nothing else it knows.
    pub(crate) fn copy_reveals(&mut self, other: &Knowledge) {
        self.revealed = Arc::clone(&other.revealed);
    }

    fn record(&self, object: &ObjectRecord) -> Option<&Revealed> {
        self.revealed
            .get(&object.card)
            .filter(|open| open.object == object.id)
    }

    /// Whether this object is a card in a hand that stays revealed.
    pub(super) fn stays_revealed(&self, object: &ObjectRecord) -> bool {
        self.record(object).is_some()
    }

    /// Ends every reason of the card that `before` was, which left the hand. Whether it stayed
    /// revealed until then.
    pub(super) fn take_reveal(&mut self, before: &ObjectRecord) -> bool {
        self.stays_revealed(before)
            && Arc::make_mut(&mut self.revealed)
                .remove(&before.card)
                .is_some()
    }

    /// Appended to the canonical encoding only when there is a record (REQ-NFR-006): the tag,
    /// a count, then per card in ascending order its id, its object and its reasons.
    pub(super) fn encode_reveals(&self, out: &mut Vec<u8>) {
        if self.revealed.is_empty() {
            return;
        }
        out.extend_from_slice(b"revealed-until");
        put_len(out, self.revealed.len());
        for (card, open) in self.revealed.iter() {
            card.encode_canonical(out);
            open.object.encode_canonical(out);
            put_len(out, open.reasons.len());
            for reason in &open.reasons {
                match reason {
                    RevealedUntil::UpkeepEnds => put_variant(out, 0),
                    RevealedUntil::Placed => put_variant(out, 1),
                    RevealedUntil::LeavesStack(ability) => {
                        put_variant(out, 2);
                        ability.encode_canonical(out);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zones::{MoveRequest, ZoneId, ZonesConfig};
    use fineprint_base::ids::{CardId, IdGenerator, PlayerId};

    const P1: PlayerId = PlayerId::new(1);
    const P2: PlayerId = PlayerId::new(2);
    const P3: PlayerId = PlayerId::new(3);

    fn hand(cards: u64) -> (Zones, IdGenerator<ObjectId>, Vec<ObjectId>) {
        let mut zones = Zones::new(&[P1, P2, P3], ZonesConfig::default());
        let mut ids = IdGenerator::new();
        let hand = (1..=cards)
            .map(|n| {
                let to = MoveRequest::new(ZoneKind::Hand);
                zones
                    .create_object(&mut ids, CardId::new(n), P1, to)
                    .unwrap()
            })
            .collect();
        (zones, ids, hand)
    }
    /// Moves `id` to the library unseen.
    fn leave(k: &mut Knowledge, zones: &mut Zones, ids: &mut IdGenerator<ObjectId>, id: ObjectId) {
        let before = *zones.object(id).unwrap();
        let to = MoveRequest::new(ZoneKind::Library);
        let moved = zones.move_object(ids, id, to).unwrap();
        k.on_move(zones, &before, &moved).unwrap();
    }
    fn sees(k: &Knowledge, zones: &Zones, id: ObjectId, viewer: PlayerId) -> bool {
        k.identifies(zones.object(id).unwrap(), viewer)
    }
    fn bytes(k: &Knowledge) -> Vec<u8> {
        let mut out = vec![];
        k.encode_canonical(&mut out);
        out
    }

    // REQ-ZONE-001, REQ-CORE-004. CR 701.20a.
    #[test]
    fn req_zone_001_revealed_card_is_no_candidate_until_the_last_reason_ends() {
        let (mut zones, mut ids, hand) = hand(5);
        let mut k = Knowledge::new();
        k.reveal_to_all(&zones, hand[1]).unwrap();
        let ordinary = bytes(&k);
        k.reveal_until(&zones, hand[0], RevealedUntil::UpkeepEnds)
            .unwrap();
        let entry = RevealedUntil::LeavesStack(ObjectId::new(77));
        k.reveal_until(&zones, hand[0], entry).unwrap();
        leave(&mut k, &mut zones, &mut ids, hand[2]);
        for p in [P1, P2, P3] {
            assert!(sees(&k, &zones, hand[0], p));
            assert_eq!(sees(&k, &zones, hand[1], p), p == P1);
        }
        k.end_reveals(|r| r == RevealedUntil::UpkeepEnds);
        leave(&mut k, &mut zones, &mut ids, hand[3]);
        assert!(sees(&k, &zones, hand[0], P2));
        k.end_reveals(|r| r == entry);
        assert!(sees(&k, &zones, hand[0], P2), "an ordinary memory");
        leave(&mut k, &mut zones, &mut ids, hand[4]);
        assert!(!sees(&k, &zones, hand[0], P2));
        assert!(sees(&k, &zones, hand[0], P1));
        assert!(!ordinary.windows(14).any(|b| b == b"revealed-until"));
    }

    // REQ-ZONE-001. CR 701.20a, 400.7: its own departure is seen and ends the record.
    #[test]
    fn req_zone_001_departure_of_a_revealed_card_leaves_no_doubt() {
        let (mut zones, mut ids, hand) = hand(3);
        let mut k = Knowledge::new();
        k.reveal_to_all(&zones, hand[1]).unwrap();
        k.reveal_until(&zones, hand[0], RevealedUntil::Placed)
            .unwrap();
        leave(&mut k, &mut zones, &mut ids, hand[0]);
        let new = zones.object_of_card(CardId::new(1)).unwrap();
        assert_eq!(zones.object(new).unwrap().zone, ZoneId::Library(P1));
        for p in [P2, P3] {
            assert!(sees(&k, &zones, new, p), "everyone saw it go");
            assert!(sees(&k, &zones, hand[1], p));
        }
        assert!(!k.is_revealed_until(&zones, new, RevealedUntil::Placed));
        assert!(!bytes(&k).windows(14).any(|b| b == b"revealed-until"));
    }

    // REQ-NFR-006, REQ-CORE-006. The bytes tell the reasons apart.
    #[test]
    fn req_nfr_006_reveal_records_are_encoded_only_when_present() {
        let (zones, _, hand) = hand(2);
        let mut plain = Knowledge::new();
        plain.reveal_to_all(&zones, hand[0]).unwrap();
        let reasons = [
            RevealedUntil::UpkeepEnds,
            RevealedUntil::Placed,
            RevealedUntil::LeavesStack(ObjectId::new(8)),
            RevealedUntil::LeavesStack(ObjectId::new(9)),
        ];
        let mut seen = BTreeSet::from([bytes(&plain)]);
        for until in reasons {
            let mut k = Knowledge::new();
            k.reveal_until(&zones, hand[0], until).unwrap();
            let encoded = bytes(&k);
            assert!(encoded.starts_with(&bytes(&plain)));
            assert!(seen.insert(encoded));
            k.end_reveals(|r| r == until);
            assert_eq!(k, plain);
            assert_eq!(bytes(&k), bytes(&plain));
        }
    }
}
