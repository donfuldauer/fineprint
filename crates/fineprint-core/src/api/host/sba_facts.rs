// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Facts the state-based actions read from the match (REQ-SBA-001): brought up to date in the
//! [`StoredSbaEnvironment`](crate::sba::StoredSbaEnvironment) before every pass.
use super::*;

impl World {
    /// CR 704.5z, 613.7e: the current timestamp of every attached permanent.
    pub(super) fn refresh_attachments(&mut self) {
        let stamps = self.game.timestamps();
        self.sba_env.attachment_since = self
            .permanents
            .ids()
            .into_iter()
            .filter(|&id| self.permanents.attached_to(id).is_some())
            .filter_map(|id| Some((id, stamps.object_timestamp(id)?.get())))
            .collect();
    }
}
