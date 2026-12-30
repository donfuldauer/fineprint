// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The `.fpreplay` codec (REQ-API-005, R12): MessagePack body + SHA-256 trailer.
//!
//! The shared answer schema uses the replay v2 camelCase fields.

use std::collections::BTreeMap;
use std::io::Cursor;

use fineprint_base::hash::sha256;
use fineprint_base::ids::PlayerId;
use serde::{Deserialize, Deserializer, Serialize};

use super::types::{ReplayAction, ReplayError, ReplayHeader, ReplayLog};
use super::{FORMAT_VERSION, MAGIC, MAX_ACTIONS, MAX_REPLAY_BYTES};
use crate::api::ResponseWire;
use crate::choice::{ChoiceResponse, RequestId};
use crate::format::{DeckSubmission, FormatConfig};

/// The length of the SHA-256 trailer.
pub(super) const DIGEST_LEN: usize = 32;

/// The deepest MessagePack nesting the decoder follows (the schema needs far fewer levels);
/// deeper input is refused before it can exhaust the stack (R12).
const MAX_DEPTH: usize = 32;

/// Reads a member that must be present even though its type is an `Option` (serde would
/// otherwise accept a missing `Option` member as `None`).
fn required<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d)
}

/// The body of a replay file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LogWire {
    magic: String,
    format_version: u32,
    header: HeaderWire,
    seed: u64,
    decks: Vec<DeckSubmission>,
    #[serde(deserialize_with = "required")]
    starting_player: Option<u64>,
    actions: Vec<ActionWire>,
    state_hashes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    match_hashes_v1: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sandbox_latch_at: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    native_records: Vec<crate::native::NativeRecord>,
}

/// The header on the wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HeaderWire {
    engine_version: String,
    rules_baseline: String,
    dsl_schema_version: String,
    prng_algorithm_id: String,
    format: FormatConfig,
    format_hash: String,
    definition_hashes: BTreeMap<String, String>,
    sandboxed: bool,
}

/// One action on the wire (externally tagged).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
enum ActionWire {
    ProposeShortcut {
        player: u64,
        sequence: Vec<(u64, ResponseWire)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<crate::choice::ShortcutUntil>,
    },
    Sandbox {
        request: String,
    },
    #[serde(rename_all = "camelCase")]
    Respond {
        player: u64,
        request_id: u64,
        response: ResponseWire,
    },
    Concede {
        player: u64,
    },
    Timeout {
        player: u64,
    },
}

/// The first members of a body, read before the full decode so a future version with another
/// schema is reported as a version problem.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Probe {
    magic: String,
    #[serde(default)]
    format_version: Option<u32>,
}

impl From<&ReplayAction> for ActionWire {
    fn from(a: &ReplayAction) -> ActionWire {
        match a {
            ReplayAction::ProposeShortcut {
                player,
                sequence,
                until,
            } => ActionWire::ProposeShortcut {
                until: *until,
                player: player.get(),
                sequence: sequence
                    .iter()
                    .map(|(p, a)| (p.get(), ResponseWire::from(a)))
                    .collect(),
            },
            ReplayAction::Sandbox { request } => ActionWire::Sandbox {
                request: request.clone(),
            },
            ReplayAction::Respond {
                player,
                request_id,
                response,
            } => ActionWire::Respond {
                player: player.get(),
                request_id: request_id.get(),
                response: ResponseWire::from(response),
            },
            ReplayAction::Concede { player } => ActionWire::Concede {
                player: player.get(),
            },
            ReplayAction::Timeout { player } => ActionWire::Timeout {
                player: player.get(),
            },
        }
    }
}

impl From<ActionWire> for ReplayAction {
    fn from(a: ActionWire) -> ReplayAction {
        match a {
            ActionWire::ProposeShortcut {
                player,
                sequence,
                until,
            } => ReplayAction::ProposeShortcut {
                until,
                player: PlayerId::new(player),
                sequence: sequence
                    .into_iter()
                    .map(|(p, a)| (PlayerId::new(p), ChoiceResponse::from(a)))
                    .collect(),
            },
            ActionWire::Sandbox { request } => ReplayAction::Sandbox { request },
            ActionWire::Respond {
                player,
                request_id,
                response,
            } => ReplayAction::Respond {
                player: PlayerId::new(player),
                request_id: RequestId::new(request_id),
                response: ChoiceResponse::from(response),
            },
            ActionWire::Concede { player } => ReplayAction::Concede {
                player: PlayerId::new(player),
            },
            ActionWire::Timeout { player } => ReplayAction::Timeout {
                player: PlayerId::new(player),
            },
        }
    }
}

impl From<&ReplayLog> for LogWire {
    fn from(log: &ReplayLog) -> LogWire {
        let h = &log.header;
        LogWire {
            magic: MAGIC.to_owned(),
            format_version: FORMAT_VERSION,
            header: HeaderWire {
                engine_version: h.engine_version.clone(),
                rules_baseline: h.rules_baseline.clone(),
                dsl_schema_version: h.dsl_schema_version.clone(),
                prng_algorithm_id: h.prng_algorithm_id.clone(),
                format: h.format.clone(),
                format_hash: h.format_hash.clone(),
                definition_hashes: h.definition_hashes.clone(),
                sandboxed: h.sandboxed,
            },
            seed: log.seed,
            decks: log.decks.clone(),
            starting_player: log.starting_player.map(PlayerId::get),
            actions: log.actions.iter().map(ActionWire::from).collect(),
            state_hashes: log.state_hashes.clone(),
            match_hashes_v1: log.match_hashes_v1.clone(),
            sandbox_latch_at: log.sandbox_latch_at,
            native_records: log.native_records.clone(),
        }
    }
}

impl From<LogWire> for ReplayLog {
    fn from(w: LogWire) -> ReplayLog {
        let h = w.header;
        ReplayLog {
            header: ReplayHeader {
                engine_version: h.engine_version,
                rules_baseline: h.rules_baseline,
                dsl_schema_version: h.dsl_schema_version,
                prng_algorithm_id: h.prng_algorithm_id,
                format: h.format,
                format_hash: h.format_hash,
                definition_hashes: h.definition_hashes,
                sandboxed: h.sandboxed,
            },
            seed: w.seed,
            decks: w.decks,
            starting_player: w.starting_player.map(PlayerId::new),
            actions: w.actions.into_iter().map(ReplayAction::from).collect(),
            state_hashes: w.state_hashes,
            match_hashes_v1: w.match_hashes_v1,
            sandbox_latch_at: w.sandbox_latch_at,
            native_records: w.native_records,
        }
    }
}

/// Whether `s` is `prefix` followed by exactly 64 lowercase hex digits.
fn is_hex64(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix).is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Whether `s` is a state hash: `0x` + 64 lowercase hex.
pub(super) fn is_state_hash(s: &str) -> bool {
    is_hex64(s, "0x")
}

/// The structural invariants of a log (REQ-API-005): at most [`MAX_ACTIONS`] actions,
/// `actions.len() + 1` well-formed state hashes, a well-formed format hash, and non-empty
/// definition ids and hashes. Whether `formatHash` matches `format` is drift, not checked here.
pub(super) fn validate(log: &ReplayLog) -> Result<(), ReplayError> {
    crate::native::NativeRegistry::validate_records(&log.native_records)
        .map_err(ReplayError::Native)?;
    let malformed = |m: String| Err(ReplayError::Malformed(m));
    if let Some(at) = log.sandbox_latch_at
        && (!log.header.sandboxed
            || at > log.actions.len()
            || log.actions[..at]
                .iter()
                .any(|action| matches!(action, ReplayAction::Sandbox { .. })))
    {
        return malformed("inconsistent sandbox latch".into());
    }
    if log.actions.len() > MAX_ACTIONS {
        return malformed(format!(
            "{} actions exceed the limit of {MAX_ACTIONS}",
            log.actions.len()
        ));
    }
    if log.state_hashes.len() != log.actions.len().saturating_add(1) {
        return malformed(format!(
            "{} state hashes for {} actions (expected one more than the actions)",
            log.state_hashes.len(),
            log.actions.len()
        ));
    }
    if let Some(i) = log.state_hashes.iter().position(|h| !is_state_hash(h)) {
        return malformed(format!(
            "state hash {i} is not \"0x\" followed by 64 lowercase hex digits"
        ));
    }
    if !log.match_hashes_v1.is_empty()
        && (log.match_hashes_v1.len() != log.state_hashes.len()
            || log.match_hashes_v1.iter().any(|h| !is_state_hash(h)))
    {
        return malformed("invalid V1 match checkpoints".to_owned());
    }
    if log
        .sandbox_latch_at
        .is_some_and(|i| i > log.actions.len() || !log.header.sandboxed)
    {
        return malformed("invalid sandbox latch boundary".to_owned());
    }
    if !is_hex64(&log.header.format_hash, "sha256:") {
        return malformed(
            "the format hash is not \"sha256:\" followed by 64 lowercase hex digits".to_owned(),
        );
    }
    for (id, hash) in &log.header.definition_hashes {
        if id.is_empty() {
            return malformed("a definition hash has an empty cardDefId".to_owned());
        }
        if hash.is_empty() {
            return malformed(format!("the definition hash of {id:?} is empty"));
        }
    }
    Ok(())
}

/// The `.fpreplay` bytes of `log` (validated first).
pub(super) fn encode(log: &ReplayLog) -> Result<Vec<u8>, ReplayError> {
    encode_bounded(log, MAX_REPLAY_BYTES)
}

/// Count the full size for diagnostics, but never buffer an oversized file.
struct Output {
    bytes: Vec<u8>,
    len: usize,
    max: usize,
}

impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.len = self.len.saturating_add(bytes.len());
        if self.len <= self.max {
            self.bytes.extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) fn encode_bounded(log: &ReplayLog, max: usize) -> Result<Vec<u8>, ReplayError> {
    validate(log)?;
    let mut output = Output {
        bytes: Vec::new(),
        len: DIGEST_LEN,
        max,
    };
    rmp_serde::encode::write_named(&mut output, &LogWire::from(log))
        .map_err(|e| ReplayError::Malformed(e.to_string()))?;
    if output.len > max {
        return Err(ReplayError::TooLarge {
            len: output.len,
            max,
        });
    }
    let mut out = output.bytes;
    let digest = *sha256(&out).as_bytes();
    out.extend_from_slice(&digest);
    Ok(out)
}

/// Whether `byte` opens a MessagePack map (fixmap, map 16, map 32).
fn is_map_marker(byte: u8) -> bool {
    matches!(byte, 0x80..=0x8f | 0xde | 0xdf)
}

/// Decodes one `T` spanning exactly `body`, with the nesting depth bounded.
fn decode_exact<'de, T: Deserialize<'de>>(body: &'de [u8]) -> Result<T, String> {
    let mut de = rmp_serde::Deserializer::new(Cursor::new(body));
    de.set_max_depth(MAX_DEPTH);
    let value = T::deserialize(&mut de).map_err(|e| e.to_string())?;
    if usize::try_from(de.position()).ok() != Some(body.len()) {
        return Err("trailing bytes after the replay body".to_owned());
    }
    Ok(value)
}

/// Decodes untrusted `.fpreplay` bytes (R12), in the order documented on
/// [`ReplayLog::decode`].
pub(super) fn decode(bytes: &[u8]) -> Result<ReplayLog, ReplayError> {
    let malformed = |m: &str| ReplayError::Malformed(m.to_owned());
    // (a) size bound.
    if bytes.len() > MAX_REPLAY_BYTES {
        return Err(ReplayError::TooLarge {
            len: bytes.len(),
            max: MAX_REPLAY_BYTES,
        });
    }
    // (b) framing: a non-empty body and a matching trailer, verified before any decoding.
    let body_len = match bytes.len().checked_sub(DIGEST_LEN) {
        Some(n) if n > 0 => n,
        _ => return Err(malformed("the replay is too short")),
    };
    let (body, trailer) = bytes.split_at(body_len);
    if sha256(body).as_bytes().as_slice() != trailer {
        return Err(malformed("the replay's integrity digest does not match"));
    }
    // (c) a map whose magic is MAGIC; (d) the format version, probed before the full schema.
    if !body.first().copied().is_some_and(is_map_marker) {
        return Err(malformed("the replay body is not a MessagePack map"));
    }
    let mut de = rmp_serde::Deserializer::new(Cursor::new(body));
    de.set_max_depth(MAX_DEPTH);
    let probe = Probe::deserialize(&mut de).map_err(|e| {
        ReplayError::Malformed(format!("the replay body has no readable magic: {e}"))
    })?;
    if probe.magic != MAGIC {
        return Err(malformed("the replay body's magic is not fineprint.replay"));
    }
    if let Some(v) = probe.format_version
        && v != FORMAT_VERSION
    {
        return Err(ReplayError::UnsupportedVersion(v));
    }
    // (e) the full strict decode.
    let wire: LogWire = decode_exact(body).map_err(ReplayError::Malformed)?;
    if wire.magic != MAGIC || wire.format_version != FORMAT_VERSION {
        return Err(malformed("the replay's magic or format version is invalid"));
    }
    // (f) the structural invariants.
    let log = ReplayLog::from(wire);
    validate(&log)?;
    Ok(log)
}
