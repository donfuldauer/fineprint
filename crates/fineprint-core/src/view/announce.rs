// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What was announced as a spell or ability was put on the stack (REQ-CORE-004, REQ-NET-004):
//! which ability it is, the chosen modes (CR 603.3c, 700.2b) and the targets. A viewer who may
//! not know the source is told none of it (R12).

use super::events::{HolderKind, HolderView};
use super::ids::{object_wire, player_wire};
use crate::choice::ChoiceTarget;
use fineprint_base::ids::{ObjectId, PlayerId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// An announcement with every detail and with who may know it. **Trusted**: only its redacted
/// form [`AnnouncementView`] may be sent to a client.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Announcement {
    /// The ability's id; `None` for a spell.
    pub ability_id: Option<String>,
    /// The ids of the chosen modes, in printed order, one per selection.
    pub modes: Vec<String>,
    /// The chosen targets with their target slots.
    pub targets: Vec<(u32, ChoiceTarget)>,
    /// Whether the source was public information then, so that everybody may know this.
    pub public: bool,
    /// Otherwise, the players who may know it.
    pub known_to: BTreeSet<PlayerId>,
}

crate::rename::rename_ids!(Announcement { targets } keep { ability_id, modes, public, known_to });

impl Announcement {
    /// Whether somebody who sees what `subjects` see may know this.
    pub(crate) fn known_by(&self, subjects: &BTreeSet<PlayerId>) -> bool {
        self.public || !self.known_to.is_disjoint(subjects)
    }

    /// The form for a viewer who may know this and to whom `visible` objects are shown.
    pub(super) fn shown(&self, visible: impl Fn(ObjectId) -> bool) -> AnnouncementView {
        let targets = self.targets.iter().map(|&(slot, target)| {
            let target = match target {
                ChoiceTarget::Player(p) => HolderView {
                    kind: HolderKind::Player,
                    id: Some(player_wire(p)),
                },
                ChoiceTarget::Object(o) => HolderView {
                    kind: HolderKind::Object,
                    id: visible(o).then(|| object_wire(o)),
                },
            };
            AnnouncedTargetView { slot, target }
        });
        AnnouncementView {
            ability_id: self.ability_id.clone(),
            modes: self.modes.clone(),
            targets: targets.collect(),
        }
    }
}

/// What a viewer may know of the announcement of a spell or ability.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnnouncementView {
    /// The ability's id in the source's definition; `null` for a spell.
    pub ability_id: Option<String>,
    /// The ids of the chosen modes, in printed order, one per selection; empty if not modal.
    pub modes: Vec<String>,
    /// The targets, by target slot.
    pub targets: Vec<AnnouncedTargetView>,
}

/// One target of a spell or ability on the stack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnnouncedTargetView {
    /// The target slot (the instance of the word "target"), 0-based.
    pub slot: u32,
    /// The target; its `id` is `null` when the viewer can't see the object (any more).
    pub target: HolderView,
}
