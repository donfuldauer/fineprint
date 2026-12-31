// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Identity knowledge (`KnownTo`), the entitlement rule and the knowledge effects of zone
//! changes and game events (REQ-CORE-004).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use fineprint_base::ids::{CardId, ObjectId, PlayerId};

use super::{Knowledge, KnowledgeError, record_of, require_player};
use crate::zones::{Moved, ObjectRecord, ZoneId, ZoneKind, Zones};

impl Knowledge {
    /// Adds every player of `players` to the stored `KnownTo` of `card` (no validation).
    pub(super) fn add_players(
        &mut self,
        card: CardId,
        players: impl IntoIterator<Item = PlayerId>,
    ) {
        let mut players = players.into_iter().peekable();
        if players.peek().is_none() {
            return;
        }
        Arc::make_mut(&mut self.known)
            .entry(card)
            .or_default()
            .extend(players);
    }

    /// The stored `KnownTo` of `card` (empty if none).
    pub(crate) fn known_set(&self, card: CardId) -> BTreeSet<PlayerId> {
        self.known.get(&card).cloned().unwrap_or_default()
    }

    /// The stored `KnownTo` set of the card behind `id`: the players who know its identity
    /// because it was revealed to them, they looked at it, or they saw it in a public zone and
    /// tracked it since (REQ-CORE-004, SRS 2.4). Empty if none. It does NOT include the
    /// implicit entitlements of [`Knowledge::can_identify`] (public information, the owner of a
    /// hand card, the controller of a face-down permanent or spell).
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownObject`] if `id` is not in a zone.
    pub fn known_to(
        &self,
        zones: &Zones,
        id: ObjectId,
    ) -> Result<BTreeSet<PlayerId>, KnowledgeError> {
        let record = record_of(zones, id)?;
        Ok(self.known_set(record.card))
    }

    /// Adds `player` to the `KnownTo` of the card behind `id`: a reveal to one player, or that
    /// player looking at the card (REQ-CORE-004).
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownObject`], then [`KnowledgeError::UnknownPlayer`]. The state is
    /// then unchanged.
    pub fn add_known(
        &mut self,
        zones: &Zones,
        id: ObjectId,
        player: PlayerId,
    ) -> Result<(), KnowledgeError> {
        let record = record_of(zones, id)?;
        require_player(zones, player)?;
        self.add_players(record.card, [player]);
        self.note_showing(record.card, [player]);
        Ok(())
    }

    /// Reveals the object `id` to every player of `zones.players()`: they all know its
    /// identity from now on. The object does not move (REQ-CORE-004).
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownObject`]; the state is then unchanged.
    pub fn reveal_to_all(&mut self, zones: &Zones, id: ObjectId) -> Result<(), KnowledgeError> {
        // CR 701.20a: show the card to all players. CR 701.20b: it does not leave its zone.
        let record = record_of(zones, id)?;
        self.add_players(record.card, zones.players());
        self.note_showing(record.card, zones.players());
        Ok(())
    }

    /// Grants `player` permission to look at the face-down exiled card `id` (REQ-CORE-004). The
    /// effect is that of [`Knowledge::add_known`]; the permission persists after the granting
    /// effect ends, until the card leaves exile or is shuffled into a face-down pile
    /// ([`Knowledge::shuffle_face_down_pile`]).
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownObject`], then [`KnowledgeError::UnknownPlayer`], then
    /// [`KnowledgeError::NotFaceDown`] if the object is face up or not in exile. The state is
    /// then unchanged.
    pub fn grant_look(
        &mut self,
        zones: &Zones,
        id: ObjectId,
        player: PlayerId,
    ) -> Result<(), KnowledgeError> {
        // CR 406.3: once a player is allowed to look at a card exiled face down, that player may
        // continue to look at it, even if the instruction allowing it no longer applies.
        let record = record_of(zones, id)?;
        require_player(zones, player)?;
        if !(record.face_down && record.zone == ZoneId::Exile) {
            return Err(KnowledgeError::NotFaceDown(id));
        }
        self.add_players(record.card, [player]);
        Ok(())
    }

    /// Lets `player` look at the face-down permanent `id`, as an effect allows (CR 708.5). As with
    /// [`Knowledge::grant_look`], what the player has seen stays known until the card moves.
    ///
    /// # Errors
    /// Those of [`Knowledge::grant_look`], for an object that is no face-down permanent.
    pub fn grant_permanent_look(
        &mut self,
        zones: &Zones,
        id: ObjectId,
        player: PlayerId,
    ) -> Result<(), KnowledgeError> {
        let record = record_of(zones, id)?;
        require_player(zones, player)?;
        if !(record.face_down && record.zone == ZoneId::Battlefield) {
            return Err(KnowledgeError::NotFaceDown(id));
        }
        self.add_players(record.card, [player]);
        Ok(())
    }

    /// Whether `viewer` may see the identity ([`CardId`]) of the object `id` now
    /// (REQ-CORE-004). True iff (1) the object is public information (a public zone, not face
    /// down), (2) it is in the viewer's hand, (3) it is a face-down permanent or spell the
    /// viewer controls, or (4) the viewer is in the card's stored `KnownTo`. Everything else is
    /// false: a face-down object in exile, a graveyard or the command zone is identifiable only
    /// through (4), and the owner of a face-down card has no implicit right.
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownObject`], then [`KnowledgeError::UnknownPlayer`].
    pub fn can_identify(
        &self,
        zones: &Zones,
        viewer: PlayerId,
        id: ObjectId,
    ) -> Result<bool, KnowledgeError> {
        let record = record_of(zones, id)?;
        require_player(zones, viewer)?;
        Ok(self.identifies(&record, viewer))
    }

    /// The entitlement rule on a validated record.
    pub(super) fn identifies(&self, record: &ObjectRecord, viewer: PlayerId) -> bool {
        implicitly_identifies(record, viewer)
            || self.stays_revealed(record)
            || self
                .known
                .get(&record.card)
                .is_some_and(|s| s.contains(&viewer))
    }

    /// Shuffle of a face-down pile of the objects `ids` (REQ-CORE-004). Clears the stored
    /// `KnownTo` of their cards, which ends every look permission on them, and removes every
    /// position entry naming them.
    ///
    /// Only face-down cards in exile can form such a pile here: look permissions on face-down
    /// cards exist only in exile (CR 406.3). A face-down card in a library is part of the
    /// library and is shuffled with [`Knowledge::shuffle_library`]; a face-down permanent or
    /// spell is not in a pile.
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownObject`] for an unknown id, [`KnowledgeError::NotFaceDown`] for
    /// an object that is face up or is face down in any zone other than exile. Every id is
    /// checked first; the state is then unchanged.
    pub fn shuffle_face_down_pile(
        &mut self,
        zones: &Zones,
        ids: &[ObjectId],
    ) -> Result<(), KnowledgeError> {
        // CR 701.24a: shuffling a face-down pile randomizes it so that no player knows its order.
        // CR 406.3: a player may look at a card exiled face down until it is part of a pile of
        // cards that are shuffled.
        let mut cards = BTreeSet::new();
        for &id in ids {
            let record = record_of(zones, id)?;
            if !(record.face_down && record.zone == ZoneId::Exile) {
                return Err(KnowledgeError::NotFaceDown(id));
            }
            cards.insert(record.card);
        }
        if cards.iter().any(|c| self.known.contains_key(c)) {
            let known = Arc::make_mut(&mut self.known);
            for card in &cards {
                known.remove(card);
            }
        }
        let named: BTreeSet<ObjectId> = ids.iter().copied().collect();
        self.retain_positions(|_, _, object| !named.contains(&object));
        Ok(())
    }

    /// Updates knowledge after a zone move that no player is recorded as having watched
    /// (REQ-CORE-004): exactly [`Knowledge::on_move_indexed`] with no observers and nobody
    /// knowing the library index, so every viewer loses its position entries for an affected
    /// library. Call it AFTER
    /// [`Zones::move_object`] with `before` = the object's record copied before the move,
    /// `moved` = the returned [`Moved`] and `zones` = the container after the move.
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownObject`]`(moved.new)` if that object is not in `zones`; the
    /// state is then unchanged.
    pub fn on_move(
        &mut self,
        zones: &Zones,
        before: &ObjectRecord,
        moved: &Moved,
    ) -> Result<(), KnowledgeError> {
        self.on_move_indexed(zones, before, moved, &[], &[])
    }

    /// Like on_move; `observers` are players who watched the move and so know which card moved.
    /// Exactly [`Knowledge::on_move_indexed`] with an empty `index_known_by`: nobody keeps
    /// position entries for a library the move left or entered.
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownObject`]`(moved.new)` if that object is not in `zones`, then
    /// [`KnowledgeError::UnknownPlayer`] for the first observer that is not a player of
    /// `zones`. The state is then unchanged.
    pub fn on_move_observed(
        &mut self,
        zones: &Zones,
        before: &ObjectRecord,
        moved: &Moved,
        observers: &[PlayerId],
    ) -> Result<(), KnowledgeError> {
        self.on_move_indexed(zones, before, moved, observers, &[])
    }

    /// Updates knowledge after a zone move (REQ-CORE-004). `observers` are players who watched
    /// the move and so know which card moved; `index_known_by` are players who know the library
    /// index(es) at which the move left or entered a library.
    ///
    /// Call it AFTER [`Zones::move_object`] with `before` = the object's record copied before
    /// the move, `moved` = the returned [`Moved`] and `zones` = the container after the move
    /// (REQ-CORE-004). In order:
    ///
    /// - (0) Only when `before` was in a library or a hand and `moved.from != moved.to`: a
    ///   player V observed the move iff V is in `observers`, or V may see the new object by the
    ///   implicit entitlements of [`Knowledge::can_identify`] (public face up, V's own hand, a
    ///   face-down permanent or spell V controls), or the object left V's hand. Nothing else
    ///   makes V an observer: in particular a viewer who knows the moved card's library
    ///   position is an observer ONLY if the caller passes it in `observers`. The caller must
    ///   do so when the selected position is itself public (for example a draw of the top card
    ///   by a viewer who knows the top card, or a selection announced as "the card at index
    ///   k"); `Knowledge` cannot tell a disclosed-position move from a secret selection.
    ///   Every player who did NOT observe it forgets every card left in `moved.from` and the
    ///   moved card (is removed from their stored `KnownTo`), and, when the source is a
    ///   library, loses every position
    ///   entry for that library: such a player knows a set but cannot tell which member moved,
    ///   so any of them could be the moved one (a design decision, see `docs/DECISIONS.md`,
    ///   "#25 FP-024: Unobserved hidden moves forget the candidates"). An observer's knowledge
    ///   is kept as it was. A card that stays revealed in the hand is never a candidate, and
    ///   everyone observes its own move, which ends its record.
    /// - (a) `before` was in a public zone and face up: every player saw it and keeps tracking
    ///   it (it is revealed to all).
    /// - (b) `before` was in its owner's hand: the owner knows it.
    /// - (c) `before` was face down on the battlefield or the stack: its controller knows it;
    ///   and when it moved from the battlefield to another zone, or from the stack to a zone
    ///   other than the battlefield, it is revealed to all players.
    /// - (d) Positions. The affected libraries are `moved.from` and `moved.to` when they are
    ///   libraries (one library for a reposition within it). Every viewer NOT in
    ///   `index_known_by` loses every position entry for an affected library: which entries a
    ///   prune keeps depends on the side of the hidden index the change happened on (a design
    ///   decision, see `docs/DECISIONS.md`, "#25 FP-024: Position knowledge survives a library
    ///   change only for viewers who know the index"). For a viewer in `index_known_by`, every
    ///   entry naming `moved.old` is dropped and entries of an affected library that no longer
    ///   match the live library are pruned (a known card whose index shifted becomes unknown).
    ///
    /// `observers` and `index_known_by` are independent: being in `index_known_by` does not
    /// make a player an observer for (0), and does not restore the entries (0) dropped.
    /// Apart from (0), `KnownTo` persists across the move: it is stored per card.
    ///
    /// **Caller contract.** Pass a player in `index_known_by` only when the index is public to
    /// that player (for example the draw of the top card, or a card put "third from the top"
    /// in view of all). A draw of a top card the viewer knows needs that viewer in both
    /// `observers` (it knows which card left) and `index_known_by` (it knows from where). An
    /// announced identity ("this card left the library") is not an index.
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownObject`]`(moved.new)` if that object is not in `zones`, then
    /// [`KnowledgeError::UnknownPlayer`] for the first observer that is not a player of
    /// `zones`, then for the first player of `index_known_by` that is not. The state is then
    /// unchanged.
    pub fn on_move_indexed(
        &mut self,
        zones: &Zones,
        before: &ObjectRecord,
        moved: &Moved,
        observers: &[PlayerId],
        index_known_by: &[PlayerId],
    ) -> Result<(), KnowledgeError> {
        let record = record_of(zones, moved.new)?;
        for &observer in observers {
            require_player(zones, observer)?;
        }
        for &player in index_known_by {
            require_player(zones, player)?;
        }
        let card = record.card;
        // CR 701.20a. Everyone sees a card leave the hand it is revealed in.
        let shown = before.zone.kind() == ZoneKind::Hand
            && moved.from != moved.to
            && self.take_reveal(before);
        if shown {
            self.add_players(card, zones.players());
        }
        // (0) Design decision (not CR-derived): an unobserved move out of a hidden zone makes
        // every candidate of that zone ambiguous to the players who did not watch it.
        if matches!(before.zone.kind(), ZoneKind::Library | ZoneKind::Hand)
            && moved.from != moved.to
        {
            let observed: BTreeSet<PlayerId> = zones
                .players()
                .into_iter()
                .filter(|&v| {
                    // Every condition depends only on the observers, the destination record and
                    // the source zone, never on which candidate moved: knowing a position is not
                    // observation (a secret selection would otherwise leak).
                    shown
                        || observers.contains(&v)
                        || implicitly_identifies(&record, v)
                        || before.zone == ZoneId::Hand(v)
                })
                .collect();
            self.forget_unobserved(zones, before.zone, card, &observed);
        }
        // (a) CR 400.2: the face of a face-up card in a public zone was seen by all players.
        if before.zone.kind().is_public() && !before.face_down {
            self.add_players(card, zones.players());
        }
        // (b) CR 402.3: the owner could look at the card in their hand.
        if let ZoneId::Hand(owner) = before.zone {
            self.add_players(card, [owner]);
        }
        // (c) CR 708.5: the controller could look at the face-down permanent or spell.
        if before.face_down && matches!(before.zone, ZoneId::Battlefield | ZoneId::Stack) {
            self.add_players(card, [before.controller]);
            // CR 708.9: a face-down permanent that leaves the battlefield, or a face-down spell
            // that moves from the stack to any zone other than the battlefield, is revealed.
            let leaves = moved.from != moved.to
                && (moved.from == ZoneId::Battlefield
                    || (moved.from == ZoneId::Stack && moved.to != ZoneId::Battlefield));
            if leaves {
                self.add_players(card, zones.players());
            }
        }
        // (d) A card that moved within or out of a library is no longer at its known position;
        // positions of the affected libraries survive only for viewers who know the index.
        let gone = (before.zone.kind() == ZoneKind::Library).then_some(moved.old);
        let owners: Vec<PlayerId> = [moved.from, moved.to]
            .into_iter()
            .filter_map(|zone| match zone {
                ZoneId::Library(owner) => Some(owner),
                _ => None,
            })
            .collect();
        self.apply_library_change(zones, &owners, index_known_by, gone);
        Ok(())
    }

    /// The forgetting rule of step (0) of [`Knowledge::on_move_observed`], shared with
    /// [`Knowledge::on_removed_from_hidden_zone`]: every player of `zones` not in `observed`
    /// forgets every card now in `source` and `card` (the moved or removed card), and, when
    /// `source` is a library, loses every position entry for that library. Emptied `KnownTo`
    /// sets are dropped. A card that stays revealed is no candidate. Design decision, not
    /// CR-derived (see `docs/DECISIONS.md`, "#25 FP-024: Unobserved hidden moves forget the
    /// candidates").
    fn forget_unobserved(
        &mut self,
        zones: &Zones,
        source: ZoneId,
        card: CardId,
        observed: &BTreeSet<PlayerId>,
    ) {
        let blind: BTreeSet<PlayerId> = zones
            .players()
            .into_iter()
            .filter(|v| !observed.contains(v))
            .collect();
        if blind.is_empty() {
            return;
        }
        let candidates: BTreeSet<CardId> = zones
            .contents(source)
            .into_iter()
            .filter_map(|id| zones.object(id))
            // CR 701.20a. A card that is still revealed in the hand is not the one that left.
            .filter(|r| !self.stays_revealed(r))
            .map(|r| r.card)
            .chain([card])
            .collect();
        let touched = candidates.iter().any(|c| {
            self.known
                .get(c)
                .is_some_and(|s| s.iter().any(|v| blind.contains(v)))
        });
        if touched {
            let known = Arc::make_mut(&mut self.known);
            for c in &candidates {
                if let Some(players) = known.get_mut(c) {
                    players.retain(|v| !blind.contains(v));
                    if players.is_empty() {
                        known.remove(c);
                    }
                }
            }
        }
        if let ZoneId::Library(owner) = source {
            self.retain_positions(|v, o, _| o != owner || !blind.contains(&v));
        }
    }

    /// #389. The library card `old` is the object `new` from now on. Who knows where it is
    /// still does.
    pub(crate) fn renew(&mut self, old: ObjectId, new: ObjectId) {
        for places in Arc::make_mut(&mut self.positions).values_mut() {
            for id in places.values_mut().filter(|id| **id == old) {
                *id = new;
            }
        }
    }

    /// REQ-API-004, REQ-CORE-004. Leaves only what `viewers` may know of the knowledge of all
    /// players: who else knows a card in a hidden zone or outside the game is not told to them,
    /// unless every player knows it.
    /// Everybody knows a face-up card in a public zone (CR 400.2). Who may look at a face-down
    /// card there stays.
    pub(crate) fn seen_by(&mut self, zones: &Zones, viewers: &BTreeSet<PlayerId>) {
        let mut known = BTreeMap::new();
        let all: BTreeSet<PlayerId> = zones.players().into_iter().collect();
        for (&card, players) in self.known.iter() {
            // CR 701.20a. It was shown to everybody, and everybody saw that.
            if *players == all {
                known.insert(card, all.clone());
                continue;
            }
            let record = zones.object_of_card(card).and_then(|id| zones.object(id));
            let players: BTreeSet<PlayerId> = match record {
                // CR 708.5. Whoever controls it may look at it; that they knew the card before it
                // came there is theirs alone.
                Some(r) if r.face_down && matches!(r.zone, ZoneId::Battlefield | ZoneId::Stack) => {
                    players.intersection(viewers).copied().collect()
                }
                Some(r) if r.zone.kind().is_public() && r.face_down => players.clone(),
                Some(r) if r.zone.kind().is_public() => continue,
                _ => players.intersection(viewers).copied().collect(),
            };
            if !players.is_empty() {
                known.insert(card, players);
            }
        }
        let open = zones.all_object_ids().into_iter();
        for r in open.filter_map(|id| zones.object(id)) {
            if r.zone.kind().is_public() && !r.face_down {
                known.insert(r.card, zones.players().into_iter().collect());
            }
        }
        self.known = Arc::new(known);
        self.showings = Default::default();
        self.retain_positions(|viewer, _, id| {
            viewers.contains(&viewer) && zones.object(id).is_some()
        });
    }

    /// Exactly [`Knowledge::on_removed_from_hidden_zone_indexed`] with an empty
    /// `index_known_by`: for a library source every viewer loses every position entry for that
    /// library, observers included (an announced identity is not an index). Identity knowledge
    /// is handled as described there.
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownPlayer`]`(o)` when `before.zone` is the library or hand of a
    /// player `o` not in `zones`, then [`KnowledgeError::UnknownPlayer`] for the first observer
    /// that is not a player of `zones`. The state is then unchanged.
    pub fn on_removed_from_hidden_zone(
        &mut self,
        zones: &Zones,
        before: &ObjectRecord,
        observers: &[PlayerId],
    ) -> Result<(), KnowledgeError> {
        self.on_removed_from_hidden_zone_indexed(zones, before, observers, &[])
    }

    /// Updates knowledge after an object left a library or a hand without a zone move
    /// (REQ-CORE-004), the removal counterpart of step (0) of [`Knowledge::on_move_indexed`].
    ///
    /// Call it AFTER [`Zones::send_outside`] (the object no longer exists in `zones`), with
    /// `before` = the [`ObjectRecord`] copied BEFORE the removal. `observers` are the players
    /// who watched which card was removed; `index_known_by` are the players who know the
    /// library index it was removed from.
    ///
    /// **Caller contract.** Every [`Zones::send_outside`] of a library or hand object is
    /// followed by this call. Pass in `observers` every player who knows which card left: for
    /// example every player when the removal is announced, or a viewer who knows the position of
    /// the top card when the top card is removed and that fact is public. Knowing a position
    /// does not make a player an observer by itself. Pass a player in `index_known_by` only
    /// when the removed card's index is public to that player (for example the top card).
    ///
    /// If `before.zone` is neither a library nor a hand, nothing happens and the result is `Ok`
    /// (a removal from a public zone leaks nothing). Otherwise a player V observed the removal
    /// iff V is in `observers` or `before.zone` is V's hand. Every player who did NOT observe it
    /// forgets every card now in `before.zone` and the removed card (`before.card`), and, when
    /// the source is a library, loses every position entry for that library: such a player
    /// knows a set but cannot tell which member left (a design decision, see
    /// `docs/DECISIONS.md`, "#25 FP-024: on_removed_from_hidden_zone"). Observers keep their
    /// identity knowledge. A card that stays revealed is treated as in
    /// [`Knowledge::on_move_indexed`]. When the source is a library, every viewer NOT in
    /// `index_known_by` then loses every position entry for that library (see `docs/DECISIONS.md`, "#25 FP-024:
    /// Position knowledge survives a library change only for viewers who know the index"); for
    /// a viewer in it the entries are pruned against the live library (the entry naming
    /// `before.id` goes, entries whose objects shifted go).
    ///
    /// The hook never inspects whether `before.id` still exists or where `before.card` went.
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownPlayer`]`(o)` when `before.zone` is the library or hand of a
    /// player `o` not in `zones`, then [`KnowledgeError::UnknownPlayer`] for the first observer
    /// that is not a player of `zones`, then for the first player of `index_known_by` that is
    /// not. The state is then unchanged.
    pub fn on_removed_from_hidden_zone_indexed(
        &mut self,
        zones: &Zones,
        before: &ObjectRecord,
        observers: &[PlayerId],
        index_known_by: &[PlayerId],
    ) -> Result<(), KnowledgeError> {
        let (ZoneId::Library(owner) | ZoneId::Hand(owner)) = before.zone else {
            return Ok(());
        };
        require_player(zones, owner)?;
        for &observer in observers {
            require_player(zones, observer)?;
        }
        for &player in index_known_by {
            require_player(zones, player)?;
        }
        // CR 701.20a. Everyone sees a card leave the hand it is revealed in.
        let shown = before.zone.kind() == ZoneKind::Hand && self.take_reveal(before);
        if shown {
            self.add_players(before.card, zones.players());
        }
        // Design decision (not CR-derived): an unobserved removal from a hidden zone makes every
        // candidate of that zone ambiguous to the players who did not watch it.
        let observed: BTreeSet<PlayerId> = zones
            .players()
            .into_iter()
            .filter(|&v| shown || observers.contains(&v) || before.zone == ZoneId::Hand(v))
            .collect();
        self.forget_unobserved(zones, before.zone, before.card, &observed);
        // CR 401.2: a library is one face-down pile whose order players can't look at; keeping
        // positions only for viewers who know the removal index is the engine's own policy.
        if before.zone == ZoneId::Library(owner) {
            self.apply_library_change(zones, &[owner], index_known_by, Some(before.id));
        }
        Ok(())
    }

    /// The third sentence of CR 708.9: when `player` leaves the game, every face-down permanent
    /// and face-down spell they own is revealed to all players (REQ-CORE-004).
    ///
    /// # Errors
    /// [`KnowledgeError::UnknownPlayer`]; the state is then unchanged.
    pub fn on_player_leaves(
        &mut self,
        zones: &Zones,
        player: PlayerId,
    ) -> Result<(), KnowledgeError> {
        require_player(zones, player)?;
        // CR 708.9: face-down permanents and face-down spells owned by a leaving player are revealed.
        self.reveal_face_down_in_play(zones, Some(player));
        Ok(())
    }

    /// The fourth sentence of CR 708.9: at the end of the game every face-down permanent and
    /// face-down spell is revealed to all players (REQ-CORE-004).
    pub fn on_game_end(&mut self, zones: &Zones) {
        // CR 708.9: at the end of each game all face-down permanents and spells are revealed.
        self.reveal_face_down_in_play(zones, None);
    }

    /// Reveals to all players every face-down object on the battlefield and the stack, owned by
    /// `owner` when given.
    fn reveal_face_down_in_play(&mut self, zones: &Zones, owner: Option<PlayerId>) {
        let players = zones.players();
        for zone in [ZoneId::Battlefield, ZoneId::Stack] {
            for id in zones.contents(zone) {
                if let Some(record) = zones.object(id).copied()
                    && record.face_down
                    && owner.is_none_or(|o| o == record.owner)
                {
                    self.add_players(record.card, players.iter().copied());
                }
            }
        }
    }
}

/// The implicit entitlements of [`Knowledge::can_identify`] (rules 1-3), ignoring the stored
/// `KnownTo`.
fn implicitly_identifies(record: &ObjectRecord, viewer: PlayerId) -> bool {
    // CR 400.2: public zones show the cards' faces, except face-down cards.
    if record.zone.kind().is_public() && !record.face_down {
        return true;
    }
    // CR 402.3: a player may look at their own hand at any time.
    if record.zone == ZoneId::Hand(viewer) {
        return true;
    }
    // CR 708.5: a face-down spell or permanent may be looked at by its controller, and by no
    // other player; face-down cards in any other zone can't be looked at.
    record.face_down
        && matches!(record.zone, ZoneId::Battlefield | ZoneId::Stack)
        && record.controller == viewer
}
