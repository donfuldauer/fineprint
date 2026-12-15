// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
//! Community extensions. Oathbreaker published rules 906.1–906.14,
//! <https://oathbreakermtg.org/rules/> (2019-06-13 revision).
use super::FormatConfig;
/// Oathbreaker with an associated signature for each leader.
#[must_use]
pub fn oathbreaker() -> FormatConfig {
    super::commander::variant("oathbreaker", 60, 20, 0, true)
}
pub(crate) fn active(f: &FormatConfig) -> bool {
    f.commander.as_ref().is_some_and(|c| c.enabled && c.non_cr) && f.format_id == "oathbreaker"
}
