// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The ids of the definitions that the engine derives during a match (REQ-API-005): inline
//! tokens, predefined tokens and copies. No database has them, so a host cannot supply them.

/// What every derived id starts with. The rest is the hash of the definition's content.
const PREFIX: &str = "inline.";

/// The number of hex digits of a definition hash (SHA-256).
const HASH_DIGITS: usize = 64;

/// The id of a derived definition whose content has `hash` (`CardDefinitionDSL::compute_hash`).
pub(crate) fn derived_id(hash: &str) -> String {
    format!("{PREFIX}{hash}")
}

/// Whether `id` has exactly the form of [`derived_id`]: the prefix and 64 lowercase hex digits.
pub(super) fn is_derived_id(id: &str) -> bool {
    id.strip_prefix(PREFIX).is_some_and(|hash| {
        hash.len() == HASH_DIGITS && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}
