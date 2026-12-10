// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword family ext_a (REQ-DSL-014): stub, filled in by #76 FP-074 family R1.

use super::{KeywordError, KeywordRegistry};

/// The ids of the macros registered by [`register_ext_a`] (none yet).
pub const EXT_A_IDS: &[&str] = &[];

/// Registers the ext_a keyword family into `_r` (REQ-DSL-014); the stub registers nothing.
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] when an id is already registered (never, for the stub).
pub fn register_ext_a(_r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    Ok(())
}
