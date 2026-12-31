// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The top card of a library that a player plays with revealed (REQ-ZONE-001, REQ-CORE-002,
//! #389): a card that stops being revealed there and is revealed again is a new object.

use super::*;
use std::collections::BTreeSet;

/// Which library cards are, and which were, revealed by a rule for the top card.
#[derive(Clone, Debug, Default)]
pub(super) struct TopReveals {
    /// The top card that is revealed now, by the owner of the library.
    now: BTreeMap<PlayerId, ObjectId>,
    /// Library cards that stopped being revealed.
    stopped: BTreeSet<ObjectId>,
}

crate::rename::rename_ids!(TopReveals { now, stopped } keep {});

impl TopReveals {
    /// Nothing without such a rule in the game, so the state hash of other games doesn't change.
    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        if self.now.is_empty() && self.stopped.is_empty() {
            return;
        }
        out.extend_from_slice(b"ext.top_reveals@1");
        self.now.encode_canonical(out);
        self.stopped.encode_canonical(out);
    }
}

impl World {
    /// The top card of the library of `owner`, if that player plays with it revealed.
    pub(super) fn revealed_library_top(&self, owner: PlayerId) -> Option<ObjectId> {
        let known = self.play.top_reveals.now.get(&owner).copied()?;
        (self.library(owner).first() == Some(&known)).then_some(known)
    }

    /// The top card of the library of `owner` is revealed now, or isn't. Returns the
    /// revealed card, which is a new object if it was revealed there before and stopped being so.
    pub(super) fn reveal_top(
        &mut self,
        owner: PlayerId,
        public: bool,
    ) -> Result<Option<ObjectId>, Interrupt> {
        let top = self.library(owner).first().copied().filter(|_| public);
        let reveals = &mut self.play.top_reveals;
        if reveals.now.get(&owner).copied() == top {
            return Ok(top);
        }
        reveals.stopped.extend(reveals.now.remove(&owner));
        let zones = &self.zones;
        let inside = |id: &ObjectId| {
            let zone = zones.object(*id).map(|o| o.zone.kind());
            zone == Some(crate::zones::ZoneKind::Library)
        };
        reveals.stopped.retain(inside);
        let Some(mut top) = top else {
            return Ok(None);
        };
        if reveals.stopped.remove(&top) {
            let new = self
                .zones
                .renew(&mut self.ids, top)
                .map_err(|e| failure(e.to_string()))?;
            self.play.knowledge.renew(top, new);
            self.game
                .stamp_object(new, crate::layers::StampReason::EntersZone)
                .map_err(|e| failure(e.to_string()))?;
            top = new;
        }
        self.play.top_reveals.now.insert(owner, top);
        Ok(Some(top))
    }
}
