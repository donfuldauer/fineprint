// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Offline card toolchain for Fine Print.

// non-rules crate: REQ-CORE-006 applies to the rules crates only
#![allow(clippy::disallowed_types)]
#![forbid(unsafe_code)]

/// `fineprint-ingest vocab`: the `RulesVocabulary` generator (REQ-OBJ-001, REQ-SUB-001,
/// REQ-DSL-014).
pub mod vocab;

/// `fineprint-ingest fetch` and `import`: the Scryfall bulk import into the git-ignored cache
/// (REQ-ING-001, REQ-ING-002, REQ-NFR-004).
pub mod import;

/// Layout and face mapping from Scryfall `layout` to `LayoutBehavior` (REQ-ING-003).
pub mod layout;

/// Oracle text tokenization: reminder text, self-references, rewritable words and ability
/// structure (REQ-ING-004).
pub mod tokenize;

// pest_derive without the std feature emits absolute alloc paths.
extern crate alloc;

/// Keyword ability and action binding (REQ-ING-005).
pub mod keywords;

/// Versioned ability parsing from normalized import records (REQ-ING-000, REQ-ING-006).
pub mod grammar;

/// Definition building, change detection and support evidence (REQ-ING-007/008/012).
pub mod status;

/// Content-addressed database writer and offline build command (REQ-ING-014).
pub mod artifact;

/// Playable smoke scenarios and client-side ruling suggestions (REQ-ING-010).
pub mod tests;
