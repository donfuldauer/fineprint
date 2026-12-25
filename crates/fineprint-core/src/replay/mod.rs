// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Replay logs (REQ-API-005; SRS 13.2, 13.5): the `.fpreplay` format, the recording engine
//! wrapper, drift detection and strict replay, and the golden-replay harness.
//!
//! # What a replay is
//!
//! A [`ReplayLog`] is everything needed to play a match again on the same engine: the
//! [`ReplayHeader`] (engine semver, rules baseline id, DSL schema version, PRNG algorithm id,
//! the [`FormatConfig`](crate::format::FormatConfig) with its hash, and the
//! `{ cardDefId -> definitionHash }` map of every card definition the match instantiated, also of
//! those it no longer has, such as the tokens of a finished subgame), the
//! seed, the decks and the starting player, every accepted action in order (every pass is an
//! explicit `Respond` action: a replay never depends on yield settings, SRS 13.2), and the
//! omniscient state hash after every action (`stateHashes[0]` right after `create_match`).
//!
//! # Byte layout (format version 2)
//!
//! `body ++ sha256(body)`: one MessagePack value (`rmp_serde::to_vec_named`, structs as maps
//! keyed by camelCase member names, no floats, no hash-ordered containers) followed by its
//! 32-byte SHA-256 trailer. Body members, in order: `magic` ([`MAGIC`]), `formatVersion`
//! ([`FORMAT_VERSION`]), `header` { `engineVersion`, `rulesBaseline`, `dslSchemaVersion`,
//! `prngAlgorithmId`, `format`, `formatHash`, `definitionHashes`, `sandboxed` }, `seed`,
//! `decks`, `startingPlayer` (raw id or nil), `actions` (externally tagged: `respond`,
//! `proposeShortcut`, `sandbox`, `concede`, `timeout`; ids as raw `u64`) and
//! `stateHashes`, followed when present by `matchHashesV1`, `sandboxLatchAt`
//! and nonempty `nativeRecords`. A timeout that passes priority is recorded
//! as `timeout`. An explicit pass is a `respond` action.
//!
//! [`ReplayLog::decode`] is a parser of untrusted input (R12): it bounds the input size, verifies
//! the trailer before decoding, probes `magic` and `formatVersion` before the full strict
//! decode, never lets a declared length drive an allocation, bounds the nesting depth, and
//! checks the structural invariants. It never panics.
//!
//! # Recording and replaying
//!
//! [`ReplayRecorder`] wraps any [`IRulesEngine`](crate::api::IRulesEngine), is observably
//! transparent, and records every match created through it; [`ReplayRecorder::export_replay_log`]
//! is SRS 13.2 `exportReplayLog`. [`load_replay_log`] is `loadReplayLog`: it compares the
//! header with the engine and the loaded database and refuses strict replay on any drift
//! (there is no non-strict mode), then replays and checks every state-hash checkpoint.
//! Definitions that the engine derived during the match (inline tokens, copies) are in no
//! database: the replayed match makes them again, and its own hashes are compared instead.
//!
//! The module does no I/O, reads no clock and no environment, and keeps no global state (R3);
//! the host (for example `cargo xtask golden`) reads and writes the files.

#![deny(missing_docs)]

mod codec;
mod derived;
pub mod golden;
mod load;
mod recorder;
mod types;

#[cfg(test)]
mod codec_tests;
#[cfg(test)]
mod fuzz_tests;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod load_tests;
#[cfg(test)]
mod recorder_tests;
#[cfg(test)]
mod test_support;

pub(crate) use derived::derived_id;
pub use golden::{GoldenReport, check_golden, record_scripted_game};
pub use load::load_replay_log;
pub(crate) use load::stage_replay;
pub use recorder::ReplayRecorder;
pub use types::{
    DriftEntry, DriftReport, ReplayAction, ReplayError, ReplayHeader, ReplayLoadResult, ReplayLog,
    format_hash,
};

/// The file extension of a replay file (without the dot).
pub const FILE_EXTENSION: &str = "fpreplay";

/// The magic text that opens every replay body.
pub const MAGIC: &str = "fineprint.replay";

/// The replay format version this engine reads and writes.
pub const FORMAT_VERSION: u32 = 2;

/// The largest replay accepted by [`ReplayLog::decode`], in bytes (trailer included).
pub const MAX_REPLAY_BYTES: usize = 64 * 1024 * 1024;

/// The largest number of actions a replay may hold.
pub const MAX_ACTIONS: usize = 1_000_000;
