// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The public data types of replay logs (REQ-API-005, SRS 13.5).

use core::fmt;
use std::collections::BTreeMap;

use fineprint_base::hash::sha256;
use fineprint_base::ids::PlayerId;
use fineprint_dsl::canonical::canonicalize;

use super::codec;
use crate::api::{ApiError, MatchSessionId, RegistrationIssue};
use crate::choice::{ChoiceResponse, RequestId};
use crate::format::{DeckSubmission, FormatConfig};

/// The SRS 13.5 replay header (REQ-API-005).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayHeader {
    /// The engine's semantic version (`EngineInfo::engine_version`).
    pub engine_version: String,
    /// The rules baseline id (`EngineInfo::rules_baseline`).
    pub rules_baseline: String,
    /// The DSL schema version (`EngineInfo::dsl_schema_version`).
    pub dsl_schema_version: String,
    /// The PRNG algorithm id (`EngineInfo::prng_algorithm_id`).
    pub prng_algorithm_id: String,
    /// The match's format, in full.
    pub format: FormatConfig,
    /// `sha256:` + 64 lowercase hex: see [`format_hash`].
    pub format_hash: String,
    /// `cardDefId -> definitionHash` (copied verbatim from each definition) for every card
    /// definition instantiated in the match, all submitted deck entries and,
    /// in Intrigue, the name catalog used for decisions.
    pub definition_hashes: BTreeMap<String, String>,
    /// Whether the match used a sandbox command (SRS 13.3); read from the omniscient state.
    pub sandboxed: bool,
}

/// One accepted engine call of a recorded match (REQ-API-005).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayAction {
    /// A proposal before the negotiation responses.
    ProposeShortcut {
        /// The player holding priority.
        player: PlayerId,
        /// The ordered priority decisions.
        sequence: Vec<(PlayerId, ChoiceResponse)>,
        /// Where the shortcut ends at the latest, if the proposal says so.
        until: Option<crate::choice::ShortcutUntil>,
    },
    /// Execute a sandbox command at the current decision.
    Sandbox {
        /// The strictly decoded SandboxRequest as JSON.
        request: String,
    },
    /// `submit_action(player, PlayerAction::Respond { request_id, response })`, including explicit passes.
    Respond {
        /// The answering player.
        player: PlayerId,
        /// The id of the request answered.
        request_id: RequestId,
        /// The answer.
        response: ChoiceResponse,
    },
    /// `concede(player)`.
    Concede {
        /// The conceding player.
        player: PlayerId,
    },
    /// `submit_timeout(player)`.
    Timeout {
        /// The player who timed out.
        player: PlayerId,
    },
}

/// A recorded match (REQ-API-005, SRS 13.2 `ReplayLog`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayLog {
    /// The SRS 13.5 header.
    pub header: ReplayHeader,
    /// The match seed.
    pub seed: u64,
    /// One deck per seat, in seat order.
    pub decks: Vec<DeckSubmission>,
    /// The starting player, if the match named one.
    pub starting_player: Option<PlayerId>,
    /// Every accepted call, in order.
    pub actions: Vec<ReplayAction>,
    /// `actions.len() + 1` omniscient state hashes (`0x` + 64 lowercase hex): entry `i` is the
    /// hash after the first `i` actions, entry 0 right after `create_match`.
    pub state_hashes: Vec<String>,
    /// Trusted V1 playable-state fingerprints, one per state hash. Empty on legacy logs.
    /// Never disclose these hashes to an untrusted client.
    pub match_hashes_v1: Vec<String>,
    /// Number of actions before a rejected sandbox edit first latched sandbox mode.
    pub sandbox_latch_at: Option<usize>,
    /// Every resolved native on the recorded timeline (REQ-DSL-015).
    pub native_records: Vec<crate::native::NativeRecord>,
}

impl ReplayLog {
    /// The last state hash (the empty text for a log without checkpoints, which no valid log
    /// is).
    #[must_use]
    pub fn final_state_hash(&self) -> &str {
        self.state_hashes.last().map_or("", String::as_str)
    }

    /// The `.fpreplay` bytes of this log.
    ///
    /// Equal logs give equal bytes.
    ///
    /// # Errors
    /// [`ReplayError::Malformed`] if the log breaks a structural invariant (too many actions,
    /// a state-hash count other than `actions.len() + 1`, a badly shaped hash, an empty
    /// definition id or hash). [`ReplayError::TooLarge`] if the complete file exceeds the decoder limit.
    pub fn encode(&self) -> Result<Vec<u8>, ReplayError> {
        codec::encode(self)
    }

    /// Decodes untrusted `.fpreplay` bytes (R12). Never panics.
    ///
    /// # Errors
    /// In this order: [`ReplayError::TooLarge`] above [`MAX_REPLAY_BYTES`](super::MAX_REPLAY_BYTES);
    /// [`ReplayError::Malformed`] for a short input or a trailer mismatch, or a body that is
    /// not a map whose `magic` is [`MAGIC`](super::MAGIC);
    /// [`ReplayError::UnsupportedVersion`] for another `formatVersion`;
    /// [`ReplayError::Malformed`] for any schema error, trailing bytes, or a broken
    /// structural invariant.
    pub fn decode(bytes: &[u8]) -> Result<ReplayLog, ReplayError> {
        codec::decode(bytes)
    }
}

/// `sha256:` + the lowercase hex SHA-256 of the RFC 8785 canonical JSON of `format`
/// (serialised with `serde_json`) (REQ-API-005).
///
/// # Errors
/// [`ReplayError::Malformed`] if the format cannot be serialised or canonicalised.
pub fn format_hash(format: &FormatConfig) -> Result<String, ReplayError> {
    let json = serde_json::to_vec(format).map_err(|e| ReplayError::Malformed(e.to_string()))?;
    let canonical = canonicalize(&json).map_err(|e| ReplayError::Malformed(e.to_string()))?;
    Ok(format!("sha256:{}", sha256(&canonical).to_hex()))
}

/// One difference between a replay header and the engine or database it is loaded on
/// (REQ-API-005, SRS 13.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriftEntry {
    /// The engine semver differs.
    EngineVersion {
        /// The header's value.
        recorded: String,
        /// The engine's value.
        current: String,
    },
    /// The rules baseline differs.
    RulesBaseline {
        /// The header's value.
        recorded: String,
        /// The engine's value.
        current: String,
    },
    /// The DSL schema version differs.
    DslSchemaVersion {
        /// The header's value.
        recorded: String,
        /// The engine's value.
        current: String,
    },
    /// The PRNG algorithm differs.
    PrngAlgorithm {
        /// The header's value.
        recorded: String,
        /// The engine's value.
        current: String,
    },
    /// The header's `formatHash` is not the hash of its `format`.
    FormatHash {
        /// The header's value.
        recorded: String,
        /// [`format_hash`] of the header's format.
        computed: String,
    },
    /// The loaded database defines the card with another `definitionHash`, or the replayed match
    /// derived the definition with another one.
    DefinitionChanged {
        /// The card.
        card_def_id: String,
        /// The header's hash.
        recorded: String,
        /// The loaded definition's hash.
        loaded: String,
    },
    /// The loaded database has no definition of the card, or the replayed match never derived
    /// the definition.
    DefinitionMissing {
        /// The card.
        card_def_id: String,
        /// The header's hash.
        recorded: String,
    },
}

impl fmt::Display for DriftEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DriftEntry::EngineVersion { recorded, current } => {
                write!(f, "engine version {recorded:?} != {current:?}")
            }
            DriftEntry::RulesBaseline { recorded, current } => {
                write!(f, "rules baseline {recorded:?} != {current:?}")
            }
            DriftEntry::DslSchemaVersion { recorded, current } => {
                write!(f, "DSL schema version {recorded:?} != {current:?}")
            }
            DriftEntry::PrngAlgorithm { recorded, current } => {
                write!(f, "PRNG algorithm {recorded:?} != {current:?}")
            }
            DriftEntry::FormatHash { recorded, computed } => {
                write!(f, "format hash {recorded:?} != computed {computed:?}")
            }
            DriftEntry::DefinitionChanged {
                card_def_id,
                recorded,
                loaded,
            } => write!(
                f,
                "card {card_def_id:?} definition hash {recorded:?} != loaded {loaded:?}"
            ),
            DriftEntry::DefinitionMissing {
                card_def_id,
                recorded,
            } => write!(
                f,
                "card {card_def_id:?} (definition hash {recorded:?}) is missing from the database"
            ),
        }
    }
}

/// The differences between a replay header and the engine and database it is loaded on
/// (REQ-API-005).
///
/// Order: engine version, rules baseline, DSL schema version, PRNG algorithm, format hash, then
/// the definition entries ascending by `cardDefId`. Definitions the database has but the log
/// does not name are not drift.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriftReport {
    /// The differences, in the order above.
    pub entries: Vec<DriftEntry>,
}

impl DriftReport {
    /// True when nothing drifted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl fmt::Display for DriftReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.entries.is_empty() {
            return f.write_str("no drift");
        }
        for (i, e) in self.entries.iter().enumerate() {
            if i > 0 {
                f.write_str("; ")?;
            }
            write!(f, "{e}")?;
        }
        Ok(())
    }
}

/// The result of [`load_replay_log`](super::load_replay_log) (SRS 13.2 `ReplayLoadResult`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayLoadResult {
    /// The drift report; strict replay ran only when it is empty.
    pub drift: DriftReport,
    /// The replayed session: `Some` only when nothing drifted and the replay succeeded.
    pub session: Option<MatchSessionId>,
    /// The number of actions applied.
    pub applied_actions: usize,
    /// The omniscient state hash after the applied actions, when `session` is `Some`.
    pub state_hash: Option<String>,
    /// The ids, ascending, of the definitions the log says the engine derived during the match
    /// (inline tokens, copies) that the replayed prefix has not made yet, so nothing confirms
    /// their recorded hashes. Empty when every action was replayed and on any drift.
    pub unconfirmed_definitions: Vec<String>,
    /// The ids, ascending, of the definitions that the replayed match made but no longer has (for
    /// example a token of a finished subgame) and that the log does not pin, so nothing confirms
    /// their hashes. Only logs of an exporter before CR-112 have such definitions. Empty on any
    /// drift.
    pub unpinned_definitions: Vec<String>,
}

/// An error of the replay module (REQ-API-005, R12).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReplayError {
    /// The bytes or the structure of a log are invalid.
    Malformed(String),
    /// A recorded invocation is unknown to this engine.
    Native(crate::native::NativeError),
    /// The input is larger than allowed.
    TooLarge {
        /// The input length.
        len: usize,
        /// The largest accepted length.
        max: usize,
    },
    /// The log has a format version this engine does not read.
    UnsupportedVersion(u32),
    /// The recorder did not see the session created.
    NotRecorded,
    /// Export: a deck card the recorder never saw registered.
    MissingDefinition(String),
    /// `up_to_action_index` is beyond the log's actions.
    IndexOutOfRange {
        /// The requested index.
        index: usize,
        /// The number of actions in the log.
        len: usize,
    },
    /// The engine refused definitions of the loaded database.
    DatabaseRejected(Vec<RegistrationIssue>),
    /// An engine call failed outside action replay.
    Api(ApiError),
    /// The engine refused action `index` (0-based).
    ActionRejected {
        /// The index of the refused action.
        index: usize,
        /// The engine's error.
        error: ApiError,
    },
    /// After `applied` actions the state hash differed from the recorded checkpoint (0: right
    /// after `create_match`).
    Diverged {
        /// The number of actions applied when the hashes differed.
        applied: usize,
        /// The recorded hash.
        expected: String,
        /// The hash the replay reached.
        actual: String,
    },
    /// The log drifted from the engine or database (golden check only).
    Drift(DriftReport),
    /// A card definition failed the strict loader (golden helpers).
    CardDefinition(String),
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplayError::Native(e) => e.fmt(f),
            ReplayError::Malformed(m) => write!(f, "malformed replay: {m}"),
            ReplayError::TooLarge { len, max } => {
                write!(f, "replay of {len} bytes exceeds the limit of {max} bytes")
            }
            ReplayError::UnsupportedVersion(v) => {
                write!(f, "unsupported replay format version {v}")
            }
            ReplayError::NotRecorded => f.write_str("the session was not recorded"),
            ReplayError::MissingDefinition(id) => {
                write!(f, "card {id:?} was never registered through the recorder")
            }
            ReplayError::IndexOutOfRange { index, len } => {
                write!(
                    f,
                    "action index {index} is beyond the {len} recorded actions"
                )
            }
            ReplayError::DatabaseRejected(issues) => {
                write!(f, "the engine refused {} card definitions", issues.len())?;
                for i in issues {
                    write!(f, "; {:?}: {}", i.card_def_id, i.reason)?;
                }
                Ok(())
            }
            ReplayError::Api(e) => write!(f, "engine call failed: {e}"),
            ReplayError::ActionRejected { index, error } => {
                write!(f, "the engine refused action {index}: {error}")
            }
            ReplayError::Diverged {
                applied,
                expected,
                actual,
            } => write!(
                f,
                "diverged after {applied} actions: expected state hash {expected}, got {actual}"
            ),
            ReplayError::Drift(report) => write!(f, "drift: {report}"),
            ReplayError::CardDefinition(m) => write!(f, "card definition: {m}"),
        }
    }
}

impl std::error::Error for ReplayError {}
