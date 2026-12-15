// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Archenemy with the first seat as the lone opponent (REQ-OBJ-002).
use super::FormatConfig;

/// CR 904.2, 904.5 and 904.6. The host adjusts the first seat's life.
#[must_use]
pub fn preset() -> FormatConfig {
    let mut f = super::multiplayer();
    f.format_id = "archenemy".into();
    f.players.min = 2;
    f.players.max = 4;
    f.players.shared_team_turns = true;
    f.players.teams = Some(2);
    f
}
pub(crate) fn enabled(f: &FormatConfig) -> bool {
    f.format_id == "archenemy"
}
