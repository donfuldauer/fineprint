// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The public data types of the engine API (REQ-API-001, REQ-API-002, REQ-ARCH-000).

use core::fmt;

use fineprint_base::ids::PlayerId;
use fineprint_dsl::card::CardDefinitionDSL;
use serde::{Deserialize, Serialize};

use crate::choice::{ChoiceResponse, PendingChoiceRequest, RequestId};
use crate::events::ExecutedEvent;
use crate::format::{DeckSubmission, DeckValidationResult, FormatConfig};

/// The identifier of one match session inside one [`RulesEngine`](super::RulesEngine)
/// (REQ-API-002).
///
/// Issued from a counter inside the engine (1 for the first session, then counting up), never
/// from a clock or a random source (R3). An id is meaningful only on the engine that issued it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MatchSessionId(pub u64);

/// How complete the engine's implementation of the comprehensive rules is (REQ-ARCH-000).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ParityLevel {
    /// Some rules areas are not implemented yet (see [`ParityReport::not_implemented`]).
    Partial,
    /// Every rule of the baseline is implemented.
    Full,
}

/// Rules parity: a property of the engine binary (REQ-ARCH-000, SRS 1.2 level 1). Reported
/// separately from [`CoverageReport`], which is a property of the card database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParityReport {
    /// The rules baseline the parity is measured against (for example `CR-2026-11-06`).
    pub baseline: String,
    /// The parity level this binary reaches.
    pub level: ParityLevel,
    /// The rules areas the engine API cannot run yet, in a fixed order (empty at
    /// [`ParityLevel::Full`]).
    pub not_implemented: Vec<String>,
}

/// Card coverage: a property of the registered card definitions (REQ-ARCH-000, SRS 1.2
/// level 2). Never assumed: every count is computed from the `support_status` each registered
/// definition carries (R11).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageReport {
    /// True only after a `register_card_database` call (even one that accepts nothing). Loose
    /// definitions from `register_card_definitions` count in the totals but do not set it.
    pub database_loaded: bool,
    /// The number of registered definitions.
    pub cards_total: u64,
    /// Definitions whose status is `VERIFIED`.
    pub verified: u64,
    /// Definitions whose status is `AUTO_PARSED`.
    pub auto_parsed: u64,
    /// Definitions whose status is `PARTIAL`.
    pub partial: u64,
    /// Definitions whose status is `UNSUPPORTED`.
    pub unsupported: u64,
    /// Per-set, format, parser and native usage details (REQ-ING-013).
    pub details: super::artifact::Breakdown,
}

/// What the engine is (REQ-API-002 `getEngineInfo`, REQ-ARCH-000, SRS 13.5).
///
/// The first four fields are the values a replay header carries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    /// The engine's semantic version (the crate version).
    pub engine_version: String,
    /// The rules baseline id (`RULES_BASELINE`).
    pub rules_baseline: String,
    /// The DSL schema version (`DSL_VERSION`).
    pub dsl_schema_version: String,
    /// The PRNG algorithm id (`ALGORITHM_ID`).
    pub prng_algorithm_id: String,
    /// The enabled engine extensions, ascending (none yet).
    pub extensions: Vec<String>,
    /// Rules parity, a property of the binary.
    pub rules_parity: ParityReport,
    /// Card coverage, a property of the registered definitions.
    pub card_coverage: CoverageReport,
}

/// A card database handed to [`IRulesEngine::register_card_database`](super::IRulesEngine)
/// (REQ-API-002).
///
/// Compiled databases are validated before and during registration. Loose
/// in-memory collections retain the original per-definition behavior.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardDatabaseArtifact {
    /// Uncompiled input, useful for synthetic fixtures.
    InMemory {
        /// Client version label.
        database_version: String,
        /// Definitions subject to per-card validation.
        cards: Vec<CardDefinitionDSL>,
    },
    /// Checked file contents. Behavioral evidence is replayed at registration.
    Compiled(Box<super::artifact::CompiledDatabase>),
    /// The result of a finished [`DatabaseImport`](super::artifact::DatabaseImport).
    Checked(Box<super::artifact::CheckedDatabase>),
}

impl CardDatabaseArtifact {
    /// Decode an unsigned v2 file, checking the manifest, hashes and vocabulary.
    ///
    /// # Errors
    /// Rejects signed, malformed, oversized or incompatible files.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        super::artifact::CompiledDatabase::decode(bytes).map(|db| Self::Compiled(Box::new(db)))
    }

    /// Decode a signed v2 file, using a trusted client verifier.
    ///
    /// # Errors
    /// Rejects missing or invalid signatures and structurally invalid files.
    pub fn from_signed_bytes(
        bytes: &[u8],
        verify: impl FnOnce(&[u8; 32], &[u8]) -> bool,
    ) -> Result<Self, String> {
        super::artifact::CompiledDatabase::decode_signed(bytes, verify)
            .map(|db| Self::Compiled(Box::new(db)))
    }

    /// Definitions in submission order, including tokens.
    #[must_use]
    pub fn cards(&self) -> &[CardDefinitionDSL] {
        match self {
            Self::InMemory { cards, .. } => cards,
            Self::Compiled(db) => db.cards(),
            Self::Checked(db) => db.cards(),
        }
    }
}

/// One card definition that registration refused (REQ-API-002, R11, R12).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationIssue {
    /// The definition's `cardDefId` as submitted.
    pub card_def_id: String,
    /// Why it was refused.
    pub reason: String,
}

/// The per-card result of a registration (REQ-API-002).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationReport {
    /// The `cardDefId`s accepted, in submission order.
    pub accepted: Vec<String>,
    /// The definitions refused, in submission order. A refused definition changed nothing.
    pub rejected: Vec<RegistrationIssue>,
    /// The card coverage of every registered definition after this registration.
    pub coverage: CoverageReport,
}

/// Everything a match is created from (REQ-API-002 `createMatch`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchConfig {
    /// The format.
    pub format: FormatConfig,
    /// One deck per seat, in seat order. Seat `i` (0-based) is played by `PlayerId::new(i + 1)`
    /// (the ids `GameState::new` issues).
    pub decks: Vec<DeckSubmission>,
    /// The player who plays first; `None` draws them with the match's PRNG (the game start's
    /// business, see [`run_game_start`](crate::turn::run_game_start)).
    pub starting_player: Option<PlayerId>,
}

/// A player action submitted to [`IRulesEngine::submit_action`](super::IRulesEngine)
/// (REQ-API-002). It wraps the existing choice protocol: the API has no second one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerAction {
    /// The answer to the pending choice request `request_id`.
    Respond {
        /// The id of the request being answered (as [`IRulesEngine::get_pending_choice`]
        /// returned it).
        ///
        /// [`IRulesEngine::get_pending_choice`]: super::IRulesEngine::get_pending_choice
        request_id: RequestId,
        /// The answer; untrusted (R12).
        response: ChoiceResponse,
    },
}

/// Why a game ended (REQ-API-002).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GameOverReason {
    /// A player conceded (CR 104.3a).
    Concede,
    /// A player timed out under `TimeoutPolicy::GameLoss`.
    Timeout,
    /// A state-based action made a player lose.
    StateBasedAction,
    /// Every remaining player lost at once: nobody won.
    Draw,
    /// A resolving spell or ability explicitly determined the game result.
    Effect,
}

/// The end of a game (REQ-API-002).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameOver {
    /// The winners, ascending (empty for a draw).
    pub winners: Vec<PlayerId>,
    /// The losers, ascending.
    pub losers: Vec<PlayerId>,
    /// Why the game ended.
    pub reason: GameOverReason,
}

/// What one engine call did (REQ-API-001 `EngineStepResult`).
///
/// After a successful call exactly one of `pending` and `game_over` is `Some`.
///
/// # Security
///
/// `events` are omniscient (host-trusted): they reveal hidden information such as the cards a
/// player draws. Never forward them to clients. Route `pending` to its chooser only.
/// Use `domain_events` for the acting viewer (R12, REQ-CORE-004).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepResult {
    /// Ordered notifications projected for the caller (REQ-NET-004).
    pub domain_events: Vec<crate::view::EngineDomainEvent>,
    /// The game events executed by this call only, in execution order (the engine's
    /// executed-event type, with outcomes and new object ids).
    pub events: Vec<ExecutedEvent>,
    /// The next decision, if the game goes on.
    pub pending: Option<PendingChoiceRequest>,
    /// The end of the game, if it ended.
    pub game_over: Option<GameOver>,
}

/// A point up to which a client wants its priority passed automatically (REQ-API-002).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum YieldPoint {
    /// The end of the current step.
    EndOfStep,
    /// The end of the current turn.
    EndOfTurn,
    /// The start of the player's own next turn.
    OwnNextTurn,
}

/// A player's priority yield settings (REQ-API-002 `setPlayerYields`).
///
/// A client convenience only: the engine stores it per player, but in this version it does
/// NOT change what the engine does. Every pass is still a recorded answer of the player, so a
/// replay never depends on yield settings (SRS 13.2). Not serialized with a session: a restored
/// session has no yields.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PriorityYieldConfig {
    /// Pass priority automatically until this point; `None`: no yield.
    pub auto_pass_until: Option<YieldPoint>,
}

/// An error of the engine API (REQ-API-002). A call that returns an error changes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ApiError {
    /// No session has this id.
    UnknownSession,
    /// The player is not a player of the match.
    UnknownPlayer,
    /// A deck names a card definition that is not registered.
    UnknownCard(String),
    /// The format configuration fails its self-check.
    InvalidFormat,
    /// A deck fails validation (size, copies, ban list, card support policy).
    InvalidDeck(DeckValidationResult),
    /// The number of seats is unsupported (2 through 32, within the format's
    /// player range).
    UnsupportedPlayerCount,
    /// The pending request is not this player's to answer.
    NotYourChoice,
    /// The request id is not the pending request's.
    StaleRequest,
    /// The answer is not legal for the pending request (or the engine host cannot perform
    /// it: the message then starts `unsupported by the engine host:`).
    IllegalResponse(String),
    /// The game is over.
    GameOver,
    /// Nothing is pending for this player.
    NoPendingChoice,
    /// A serialized state payload is corrupt, truncated or inconsistent.
    CorruptState(String),
    /// An internal engine failure (a defect; please report it).
    Internal(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::UnknownSession => f.write_str("unknown match session"),
            ApiError::UnknownPlayer => f.write_str("unknown player"),
            ApiError::UnknownCard(id) => write!(f, "card {id:?} is not registered"),
            ApiError::InvalidFormat => f.write_str("the format configuration is invalid"),
            ApiError::InvalidDeck(r) => {
                write!(f, "a deck is invalid ({} errors)", r.errors.len())
            }
            ApiError::UnsupportedPlayerCount => f.write_str("unsupported player count"),
            ApiError::NotYourChoice => f.write_str("the pending choice is another player's"),
            ApiError::StaleRequest => f.write_str("the request is not the pending request"),
            ApiError::IllegalResponse(m) => write!(f, "illegal response: {m}"),
            ApiError::GameOver => f.write_str("the game is over"),
            ApiError::NoPendingChoice => f.write_str("no choice is pending for this player"),
            ApiError::CorruptState(m) => write!(f, "corrupt state payload: {m}"),
            ApiError::Internal(m) => write!(f, "internal engine error: {m}"),
        }
    }
}

impl std::error::Error for ApiError {}
