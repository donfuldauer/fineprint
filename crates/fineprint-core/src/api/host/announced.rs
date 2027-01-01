// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What the players may know of the announcement of a spell or ability on the stack
//! (REQ-CORE-004, REQ-NET-004, CR 603.3c, 700.2b). It follows from the answers, so it is in no
//! hash and in no save.

use super::*;
use crate::casting::{CastKind, CastRequest, Proposal};
use crate::choice::ChoiceTarget;
use crate::view::Announcement;
use crate::zones::{ObjectRecord, ZoneId};
use fineprint_dsl::ability::ModeSetAST;
use std::collections::BTreeSet;

/// The ids of the modes at the indices `chosen` of `set`.
pub(super) fn mode_ids(set: Option<&ModeSetAST>, chosen: &[u32]) -> Vec<String> {
    let label = |&i: &u32| {
        let mode = set?.modes.get(usize::try_from(i).ok()?)?;
        Some(mode.id.clone())
    };
    chosen.iter().filter_map(label).collect()
}

/// Whether the object is public information where it is.
fn is_public(o: &ObjectRecord) -> bool {
    !o.face_down && !matches!(o.zone, ZoneId::Library(_) | ZoneId::Hand(_))
}

impl World {
    /// Keeps what is announced for the stack object `id`. Nobody is told before
    /// [`World::disclose`]: costs aren't paid yet, and the player can still take it back.
    pub(super) fn keep_announcement(
        &mut self,
        id: ObjectId,
        ability_id: Option<&str>,
        modes: Vec<String>,
        targets: Vec<(u32, ChoiceTarget)>,
    ) {
        if self.play.stack.iter().all(|e| e.id != id) {
            return;
        }
        let announcement = Announcement {
            ability_id: ability_id.map(str::to_owned),
            modes,
            targets,
            ..Announcement::default()
        };
        self.play.announced.insert(id, announcement);
    }

    /// [`Self::keep_announcement`] for the spell or activated ability `id`, before its costs are
    /// paid: they can move its source, and who saw the source then is told (CR 601.2i, 602.2b).
    pub(super) fn note_announcement(
        &mut self,
        req: &CastRequest,
        id: ObjectId,
        proposal: &Proposal,
    ) {
        let awaken = self
            .play
            .awaken
            .get(&id)
            .cloned()
            .or_else(|| self.awaken_instance(req, proposal.costs.alternative));
        let script = self.script_with(req, awaken.as_deref());
        let ability = match &req.kind {
            CastKind::Ability { ability_id } => Some(ability_id.as_str()),
            CastKind::Spell { .. } => None,
        };
        let modes = mode_ids(script.modes.as_ref(), &proposal.modes);
        let mut script = script.select(&proposal.modes);
        self.splice_onto(&mut script, req, &proposal.costs, Some(id));
        let slots = script.slots;
        let targets = slots.iter().zip(&proposal.targets);
        let targets = targets.flat_map(|(s, all)| all.iter().map(|&target| (s.slot, target)));
        self.keep_announcement(id, ability, modes, targets.collect());
    }

    /// The announcement of the stack object `id` is complete: whoever may know its source now is
    /// told from now on. Gives it with the targets, for the event; `None` for what was put on the
    /// stack without one, as by a sandbox command.
    pub(super) fn disclose(&mut self, id: ObjectId) -> Option<Announcement> {
        let entry = self.play.stack.iter().find(|e| e.id == id)?;
        // The entry of a spell or activated ability gets its targets once the costs are paid.
        let targets: Vec<_> = entry.targets.iter().map(|t| (t.slot, t.target)).collect();
        let (public, known_to) = self.witnesses(entry.source, entry.controller);
        let announced = self.play.announced.get_mut(&id)?;
        announced.public = public;
        announced.known_to = known_to;
        if !targets.is_empty() {
            announced.targets = targets;
        }
        Some(announced.clone())
    }

    /// The announcement of a mana ability, which doesn't use the stack (CR 605.3b).
    pub(super) fn mana_announcement(
        &self,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
    ) -> Announcement {
        let (public, known_to) = self.witnesses(Some(source), player);
        Announcement {
            ability_id: Some(ability_id.to_owned()),
            public,
            known_to,
            ..Announcement::default()
        }
    }

    /// Whether everybody may know the source of a spell or ability, and which players may. Its
    /// controller made the choices. A source that is gone was known if it was public where it last
    /// was, or if its card is known where it is now. No source means an ability of the rules.
    fn witnesses(
        &self,
        source: Option<ObjectId>,
        controller: PlayerId,
    ) -> (bool, BTreeSet<PlayerId>) {
        let Some(source) = source else {
            return (true, BTreeSet::new());
        };
        let mut known_to = BTreeSet::from([controller]);
        let mut now = self.zones.object(source);
        if now.is_none()
            && let Some(last) = self.lki.get(source)
        {
            if !last.face_down() && !matches!(last.zone(), ZoneId::Library(_) | ZoneId::Hand(_)) {
                return (true, known_to);
            }
            // Its card can have become public since, as one that was discarded for the cost.
            now = self
                .zones
                .object_of_card(last.card())
                .and_then(|id| self.zones.object(id));
        }
        let Some(now) = now else {
            return (false, known_to);
        };
        let id = now.id;
        let public = is_public(now);
        known_to.extend(self.zones.players().into_iter().filter(|&p| {
            let knows = self.play.knowledge.can_identify(&self.zones, p, id);
            knows == Ok(true)
        }));
        (public, known_to)
    }
}
