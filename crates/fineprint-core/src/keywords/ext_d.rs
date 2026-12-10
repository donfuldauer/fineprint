// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword family ext_d (REQ-DSL-014): stub, filled in by #76 FP-074 family R4.

use super::{KeywordError, KeywordRegistry};

/// The ids of the macros registered by [`register_ext_d`] (none yet).
pub const EXT_D_IDS: &[&str] = &[];

/// Registers the ext_d keyword family into `_r` (REQ-DSL-014); the stub registers nothing.
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] when an id is already registered (never, for the stub).
pub fn register_ext_d(_r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    Ok(())
}
