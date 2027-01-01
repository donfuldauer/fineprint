// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! [`IRulesEngine`] and its implementation [`RulesEngine`] (REQ-API-001, REQ-API-002,
//! REQ-ARCH-000).

#[path = "inspect.rs"]
pub(crate) mod inspect;
#[path = "shortcut.rs"]
mod shortcut;

use core::fmt;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use fineprint_base::encode::CanonicalEncode;
use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{IdGenerator, PlayerId};
use fineprint_base::prng::ALGORITHM_ID;
use fineprint_dsl::card::{CardDefinitionDSL, DSL_VERSION, SupportStatus, check_dsl_version};

use super::domain::Reported;
use super::host::{Procedure, Tap, World, decided, procedure, read_tap, take_tap, write_tap};
use super::types::{
    ApiError, CardDatabaseArtifact, CoverageReport, EngineInfo, GameOverReason, MatchConfig,
    MatchSessionId, ParityLevel, ParityReport, PlayerAction, PriorityYieldConfig,
    RegistrationIssue, RegistrationReport, StepResult,
};
use super::wire::{AnswerWire, FORMAT_VERSION, MAGIC, SessionWire, TerminalWire};
use crate::choice::{
    ChoiceError, ChoiceResponse, ChoiceSession, ChoiceType, PendingChoiceRequest, RequestId,
    ShortcutUntil, Status,
};
use crate::events::{EventState, ExecutedEvent};
use crate::format::{
    BanList, BanListRef, BanListSource, CardCatalog, CardFacts, DeckIssue, DeckIssueCode,
    DeckSubmission, DeckValidationResult, FormatConfig, IssueSeverity, RULES_BASELINE,
    TimeoutPolicy, validate_deck,
};
use crate::knowledge::Knowledge;
use crate::layers::StampReason;
use crate::memory::{LkiStore, MemoryTable};
use crate::permanent::Permanents;
use crate::replacement::ReplacementRegistry;
use crate::replay::{
    ReplayAction, ReplayError, ReplayHeader, ReplayLoadResult, ReplayLog, format_hash,
};
use crate::sba::StoredSbaEnvironment;
use crate::state::GameState;
use crate::turn::{PlayerControl, StartOptions, TurnState};
use crate::view::{
    OmniscientGameState, RedactedGameStateView, ViewError, ViewSource, Viewer, omniscient_state,
    project_view,
};
use crate::zones::{MoveRequest, Position, ZoneKind, Zones, ZonesConfig};

mod advice;
#[cfg(test)]
mod checkpoint_tests;
mod demo_stack;
#[cfg(test)]
mod failed_call_tests;
#[cfg(test)]
mod paused_tests;
#[cfg(feature = "simulation")]
mod simulation;

/// Minimum seat count.
pub const SUPPORTED_SEATS: usize = 2;
/// Maximum seats per session to bound untrusted setup and solver inputs.
pub const MAX_SEATS: usize = 32;

/// The most cards one main deck may put into a library, and the largest starting hand size
/// (a guard against untrusted counts).
pub const MAX_LIBRARY_CARDS: u64 = 1_000;

/// The most procedure runs one call makes before it reports an internal error (a guard against
/// a game that never asks anything).
const MAX_RUNS: usize = 100_000;

/// The rules areas the API cannot run yet (REQ-ARCH-000), in a fixed order.
const NOT_IMPLEMENTED: [&str; 4] = [
    "alternate casting costs and layouts",
    "special actions outside supported abilities",
    "triggered abilities outside supported events",
    "continuous effects",
];

/// The public engine API (REQ-API-002, SRS 13.2), a synchronous state-transition library
/// (REQ-API-001): no I/O, no clock, no environment access. Every call is a deterministic
/// function of the engine's state and its arguments (R3); a call that returns an error changes
/// nothing except for the sticky marker on attempted sandbox commands.
pub trait IRulesEngine {
    /// Trusted V1 match checkpoint for replay verification (REQ-API-005).
    /// Never send this digest to a player. Engines without V1 support return None.
    ///
    /// It is no key for a determinized fork (CR-098, REQ-API-004). Such a checkpoint tells an
    /// answer of the match only if the viewer decided it. Of the others it says how many there
    /// were for each player asked. It doesn't mention the sandbox commands of the match, and of
    /// the abilities on the stack it leaves out what others chose. So two forks can have equal
    /// checkpoints and still go on differently.
    ///
    /// # Errors
    /// An implementation with checkpoint support rejects unknown sessions.
    fn replay_checkpoint(&self, _session: MatchSessionId) -> Result<Option<String>, ApiError> {
        Ok(None)
    }

    /// Branch the match at its current decision (REQ-API-004). A determinization
    /// starts an independent search. Its saves require this engine's root store.
    ///
    /// # Errors
    /// Unknown session or viewer, missing or inconsistent prior, or a request
    /// suspended inside a procedure without a resumable decision boundary.
    fn fork_match(
        &mut self,
        session: MatchSessionId,
        opts: ForkOptions,
    ) -> Result<MatchSessionId, ApiError>;

    /// `getEngineInfo`: the engine version, rules baseline, DSL schema version, PRNG algorithm,
    /// extensions, and rules parity and card coverage reported separately (REQ-ARCH-000).
    fn engine_info(&self) -> EngineInfo;

    /// `registerCardDatabase`: stage a complete compiled database atomically.
    /// Existing definitions must match the new database. In-memory collections
    /// use [`IRulesEngine::register_card_definitions`] per-card semantics.
    fn register_card_database(&mut self, db: CardDatabaseArtifact) -> RegistrationReport;

    /// Registers synthetic or client-supplied definitions (no `.fpdb` needed). Each definition
    /// is checked on its own (R11, R12): a definition is refused if its DSL version is not
    /// supported, its `definitionHash` does not verify, or its `cardDefId` is already registered
    /// with a different hash; a refused definition changes nothing. Claims of verification or client
    /// override origin must go through [`RulesEngine::register_card_overrides`]. An exact
    /// copy of an already trusted definition (including evidence) is an idempotent no-op.
    fn register_card_definitions(&mut self, defs: Vec<CardDefinitionDSL>) -> RegistrationReport;

    /// `validateDeck`: size, copies, sideboard, ban list, digital-only cards and the card
    /// support policy (REQ-ING-008) against the registered definitions. Pure.
    fn validate_deck(&self, deck: &DeckSubmission, format: &FormatConfig) -> DeckValidationResult;

    /// `createMatch`: validates `config`, builds the game from `seed` and runs the game start
    /// up to the first decision. The same `(config, seed)` always gives the same match.
    ///
    /// # Errors
    /// [`ApiError::InvalidFormat`], [`ApiError::UnsupportedPlayerCount`],
    /// [`ApiError::UnknownPlayer`] (starting player), [`ApiError::UnknownCard`],
    /// [`ApiError::InvalidDeck`], [`ApiError::Internal`].
    fn create_match(&mut self, config: MatchConfig, seed: u64) -> Result<MatchSessionId, ApiError>;

    /// `submitAction`: answers the pending request and advances the game until the next
    /// decision or the end of the game.
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`], [`ApiError::GameOver`], [`ApiError::UnknownPlayer`],
    /// [`ApiError::NoPendingChoice`], [`ApiError::StaleRequest`], [`ApiError::NotYourChoice`],
    /// [`ApiError::IllegalResponse`], [`ApiError::Internal`].
    fn submit_action(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        action: PlayerAction,
    ) -> Result<StepResult, ApiError>;

    /// Applies an out-of-rules command at a decision boundary (SRS 13.3).
    ///
    /// # Errors
    /// Returns an error for unknown sessions, forbidden rewinds or invalid commands.
    fn execute_sandbox_command(
        &mut self,
        session: MatchSessionId,
        request: &crate::sandbox::SandboxRequest,
    ) -> Result<StepResult, ApiError>;

    /// `concede`: legal at any time per CR 104.3a, whether or not the player has a pending
    /// choice; in a game of two the other player wins at once (CR 800.4 governs games of more).
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`], [`ApiError::GameOver`] (also on a second concession),
    /// [`ApiError::UnknownPlayer`].
    fn concede(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
    ) -> Result<StepResult, ApiError>;

    /// `submitTimeout`: the host's clock expired for `player`; applies
    /// `FormatConfig.timeout_policy` to their pending choice. The engine never reads a clock.
    ///
    /// - `AUTO_PASS` and `AUTO_PASS_THEN_DEFAULT_CHOICE`: a priority decision is answered with
    ///   a pass; any other request with its `default_on_timeout`. (The two coincide in this
    ///   version: every request the engine raises carries a valid default.)
    /// - `GAME_LOSS`: `player` loses (reason [`GameOverReason::Timeout`]); in a game of two the
    ///   other player wins.
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`], [`ApiError::GameOver`], [`ApiError::UnknownPlayer`],
    /// [`ApiError::NoPendingChoice`] (nothing is pending for `player`), [`ApiError::Internal`].
    fn submit_timeout(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
    ) -> Result<StepResult, ApiError>;

    /// Propose up to 256 explicit priority decisions, starting with the caller's.
    /// Each other seat answers via submit_action. Agreed play stops on an unforeseen
    /// choice, an illegal step, or game end.
    ///
    /// # Errors
    /// Session, priority, membership or proposal validation failed.
    fn propose_shortcut(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        sequence: Vec<(PlayerId, ChoiceResponse)>,
    ) -> Result<StepResult, ApiError>;

    /// As [`IRulesEngine::propose_shortcut`], but the agreed play goes no further than `until`
    /// (CR 733.2a). The sequence has only passes, starting with the caller's, in the order in which
    /// the players would get priority. With [`ShortcutUntil::EndOfTurn`] play stops when the turn
    /// ends, however many passes are left, and as soon as the stack has a new object that another
    /// player than the caller controls. It also stops where any shortcut does. An engine without
    /// support refuses.
    ///
    /// # Errors
    /// As for [`IRulesEngine::propose_shortcut`], and a sequence with something else than passes.
    fn propose_shortcut_until(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        sequence: Vec<(PlayerId, ChoiceResponse)>,
        until: ShortcutUntil,
    ) -> Result<StepResult, ApiError> {
        let _ = (session, player, sequence, until);
        Err(ApiError::Internal(
            "engine does not implement shortcuts until a point in time".into(),
        ))
    }

    /// `setPlayerYields`: stores `player`'s yield settings. A client convenience: in this
    /// version it does not change the engine's behaviour, and every pass is still a recorded
    /// answer.
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`], [`ApiError::UnknownPlayer`].
    fn set_player_yields(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        yields: PriorityYieldConfig,
    ) -> Result<(), ApiError>;

    /// `getPendingChoice`: the pending request, or `None` once the game is over. Pure.
    ///
    /// Request ids count accepted external answers and shortcut proposals: the first request is 0, the next
    /// 1, and so on, across the whole match.
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`].
    fn get_pending_choice(
        &self,
        session: MatchSessionId,
    ) -> Result<Option<PendingChoiceRequest>, ApiError>;

    /// `serializeState`: the session as bytes (format in `api::wire`). The same session always
    /// gives the same bytes.
    ///
    /// The save of a determinized fork refers to the sample in this engine by a key, which has no
    /// more of the abilities on the stack than the checkpoint (CR-098, REQ-API-004). It names the
    /// players for whom the fork was sampled. If a fork would have the key of an earlier one that
    /// goes on differently, it gets a key of its own, so each save opens the game it was made of.
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`], [`ApiError::Internal`].
    fn serialize_state(&self, session: MatchSessionId) -> Result<Vec<u8>, ApiError>;

    /// `deserializeState`: recreates a session (with a new id) from
    /// [`IRulesEngine::serialize_state`] bytes. The payload is untrusted (R12).
    ///
    /// # Errors
    /// [`ApiError::CorruptState`] for any payload that is not a consistent session.
    fn deserialize_state(&mut self, payload: &[u8]) -> Result<MatchSessionId, ApiError>;

    /// `getOmniscientState`: the unredacted state of the match, every object of every zone in
    /// full (REQ-NET-001). **For trusted hosts and tests only: it must never be sent to a
    /// client** (R12, REQ-CORE-004); clients get [`IRulesEngine::get_player_view`]. Carries
    /// the same `matchId`, `stateVersion` and `stateHash` as every view at the same moment.
    /// Pure.
    ///
    /// `stateVersion` is the number of accepted external answers and shortcut proposals, plus 1 once a
    /// concession or a timeout loss ended the game; `stateHash` is `0x` and the lowercase hex
    /// of the game state hash; `matchId` is `match-<session id>`.
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`], [`ApiError::Internal`].
    fn get_omniscient_state(
        &self,
        session: MatchSessionId,
    ) -> Result<OmniscientGameState, ApiError>;

    /// `getPlayerView`: the SRS 15.2 redacted view of `viewer` (a player of the match or a
    /// spectator), containing nothing the viewer is not entitled to (REQ-NET-002,
    /// REQ-CORE-004). Pure.
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`], [`ApiError::UnknownPlayer`] (a player viewer who is not a
    /// player of the match; a spectator is always valid), [`ApiError::Internal`].
    fn get_player_view(
        &self,
        session: MatchSessionId,
        viewer: Viewer,
    ) -> Result<RedactedGameStateView, ApiError>;

    /// Projects the latest accepted call (initially match creation) for a viewer.
    /// A failed action or read never advances the stream.
    ///
    /// # Errors
    /// Unknown session or player, or a projection error.
    fn get_domain_events(
        &self,
        session: MatchSessionId,
        viewer: Viewer,
    ) -> Result<Vec<crate::view::EngineDomainEvent>, ApiError>;

    /// Exports the trusted replay of a match created by this engine (REQ-API-005).
    /// A restored save has no original timeout history and is not a recording.
    ///
    /// # Errors
    /// Returns `NotRecorded` for unknown or restored sessions.
    fn export_replay_log(&self, session: MatchSessionId) -> Result<ReplayLog, ReplayError>;

    /// Loads a complete log or a prefix of the given action count. Drift of the engine or
    /// the supplied definitions is reported without playing the log. Definitions that the
    /// engine derived during the match (inline tokens, copies) are compared after playback;
    /// a prefix lists those it has not made yet in
    /// [`ReplayLoadResult::unconfirmed_definitions`]. Definitions that the replayed match made
    /// and dropped, and that an older log does not pin, are listed in
    /// [`ReplayLoadResult::unpinned_definitions`]. All applied checkpoints are verified.
    ///
    /// For VERIFIED cards or client overrides, first register the matching
    /// compiled database with its evidence or reproduce the original verification
    /// via `register_card_overrides`. Pass the exact registered definitions,
    /// including provenance. One whose registration trial failed is compared as the
    /// engine keeps it, so the definition that was submitted then will do. Matching
    /// replay hashes alone cannot establish trust.
    ///
    /// # Errors
    /// Rejects malformed logs, bad indices, rejected actions and divergent hashes.
    /// Untrusted VERIFIED definitions cause [`ReplayError::DatabaseRejected`].
    fn load_replay_log(
        &mut self,
        log: &ReplayLog,
        database: &[CardDefinitionDSL],
        up_to_action_index: Option<usize>,
    ) -> Result<ReplayLoadResult, ReplayError> {
        let _ = (log, database, up_to_action_index);
        Err(ReplayError::Api(ApiError::Internal(
            "engine does not implement transactional replay loading".into(),
        )))
    }
}

/// What a match is created from.
#[derive(Clone, Debug)]
struct Origin {
    format: FormatConfig,
    decks: Vec<DeckSubmission>,
    starting_player: Option<PlayerId>,
    seed: u64,
    /// The definitions of every card the decks name, by `cardDefId`.
    cards: Arc<BTreeMap<String, CardDefinitionDSL>>,
}

/// How a game ended outside the choice protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Terminal {
    Concede(PlayerId),
    TimeoutLoss(PlayerId),
}

/// The choice session of one run sequence (the game start, or one turn).
type Chunk = ChoiceSession<World, (), Procedure>;

/// A game around the current one (CR 730.1a).
#[derive(Debug)]
struct Parent {
    chunk: Chunk,
    /// Its match checkpoint as the child started (CR-098). It doesn't change until the child ends.
    checkpoint: Digest,
}

impl Parent {
    fn snapshot(&self) -> Parent {
        Parent {
            chunk: self.chunk.snapshot(),
            checkpoint: self.checkpoint,
        }
    }
}

/// Derived output for export only. Never part of the game hash or save file.
struct Journal {
    /// The pin of every definition instantiated so far (REQ-API-005), without perpetual edits. It
    /// only grows, and the first hash of an id stays, so every prefix of the log has its pins.
    pins: BTreeMap<String, String>,
    // Definitions used by a now-rewound timeline still matter to strict replay.
    rewound: BTreeMap<String, String>,
    // Every id and hash that timeline held, edited definitions included.
    rewound_held: BTreeSet<(String, String)>,
    // The replay keeps all branches; the live state contains just the active one.
    native_archive: Vec<crate::native::NativeRecord>,
    native_start: usize,
    actions: Vec<ReplayAction>,
    hashes: Vec<String>,
    match_hashes_v1: Vec<String>,
    sandbox_latch_at: Option<usize>,
}

/// One match.
struct Session {
    parents: Vec<Parent>,
    /// The parents as they were before the first change of the session. The first tick was
    /// recorded before a determinized fork has its parents.
    opened_in: Option<Vec<Arc<Parent>>>,
    root: Option<Arc<fork::Root>>,
    sandbox: crate::sandbox::SandboxMode<Arc<World>>,
    edits: Vec<(usize, String)>,
    /// The definitions each edit added to `origin.cards`: its index in `edits`, then their ids.
    late_cards: Vec<(usize, Vec<String>)>,
    departures: Vec<(usize, usize, TerminalWire)>,
    delta: Vec<crate::view::OmniscientEvent>,
    journal: Option<Journal>,
    /// The pins of the games that the running call left. An accepted call moves them to the
    /// journal, a failed one drops them.
    passed: BTreeMap<String, String>,
    origin: Origin,
    players: Vec<PlayerId>,
    /// External answers in order. Agreed steps are derived from the proposals.
    answers: Vec<ChoiceResponse>,
    // Departure count at proposal time, used only to disambiguate same-boundary saves.
    shortcuts: Vec<(usize, super::wire::ShortcutWire)>,
    shortcut: Option<crate::loops::ShortcutRound>,
    excluded: Option<ChoiceResponse>,
    terminal: Option<Terminal>,
    yields: BTreeMap<PlayerId, PriorityYieldConfig>,
    control: PlayerControl,
    /// The current chunk; `None` once the game is over.
    chunk: Option<Chunk>,
    tap: Tap,
    /// The live world.
    live: World,
}

/// What a run up to a decision or the end of the game produced.
#[derive(Default)]
struct Settled {
    /// The events of the games left on the way, in execution order (CR 730.1a).
    before: Vec<ExecutedEvent>,
    /// The batches of the live world that earlier calls reported.
    logged: usize,
    /// The new markers of the live world. Those of other games are dropped: their object ids
    /// mean something else in the live world, which projects the notifications. A fault after
    /// which the match goes on stays: its public part names no object.
    markers: Vec<super::domain::Marker>,
}

impl Settled {
    /// The game that published `more` is left for another one.
    fn leave_game<'m>(&mut self, more: impl IntoIterator<Item = &'m super::domain::Marker>) {
        self.markers.extend(more.into_iter().cloned());
        self.markers.retain_mut(|(at, event)| {
            // Reported before anything of the other game.
            *at = 0;
            matches!(event, crate::view::OmniscientEvent::EngineFault { kind, .. }
                if super::host::goes_on(kind))
        });
    }
}

/// What an accepted call may change before it can still fail (REQ-API-002).
struct Saved {
    parents: Vec<Parent>,
    chunk: Option<Chunk>,
    tap: Tap,
    live: World,
    sandbox: crate::sandbox::SandboxMode<Arc<World>>,
    delta: Vec<crate::view::OmniscientEvent>,
    departures: usize,
    shortcut: Option<crate::loops::ShortcutRound>,
    excluded: Option<ChoiceResponse>,
    control: PlayerControl,
}

/// CR 730.2. Only library cards become the child's deck. Their position in
/// this list identifies each original card even when names are duplicated.
pub(super) fn child_world(parent: &World, seed: u64) -> Result<World, ApiError> {
    let mut decks = vec![];
    for &player in parent.game.turn_order() {
        let mut main = Vec::new();
        for id in parent.zones.contents(crate::zones::ZoneId::Library(player)) {
            let record = parent
                .zones
                .object(id)
                .ok_or_else(|| internal("missing parent object"))?;
            let def = parent
                .defs
                .get(&record.card)
                .ok_or_else(|| internal("missing parent card"))?;
            main.push(crate::format::DeckEntry {
                card_def_id: def.card_def_id.clone(),
                count: 1,
            });
        }
        decks.push(DeckSubmission {
            leader_colors: Default::default(),
            card_colors: Default::default(),
            main,
            sticker_sheets: Vec::new(),
            command_zone: vec![],
            sideboard: vec![],
        });
    }
    let mut child = Session::fresh_world(&Origin {
        seed,
        decks,
        format: (*parent.format).clone(),
        starting_player: None,
        cards: Arc::clone(&parent.catalog),
    })?;
    child.play.reveal_offers = parent.play.reveal_offers;
    child.play.viewers.clone_from(&parent.play.viewers);
    // Pair the two unshuffled physical lists before any child-zone changes.
    for &player in parent.game.turn_order() {
        let zone = crate::zones::ZoneId::Library(player);
        for (child_id, parent_id) in child
            .zones
            .contents(zone)
            .into_iter()
            .zip(parent.zones.contents(zone))
        {
            let child_card = child
                .zones
                .object(child_id)
                .ok_or_else(|| internal("missing subgame card"))?
                .card;
            let parent_card = parent
                .zones
                .object(parent_id)
                .ok_or_else(|| internal("missing parent card"))?
                .card;
            child.play.parent_cards.insert(child_card, parent_card);
        }
    }
    Ok(child)
}

/// A procedure failure as an internal error.
fn internal(e: impl fmt::Display) -> ApiError {
    ApiError::Internal(e.to_string())
}

impl Session {
    /// Builds the world of `origin` and runs it up to the first decision.
    fn open(origin: Origin) -> Result<Session, ApiError> {
        let world = Self::fresh_world(&origin)?;
        Self::from_world(origin, world, None)
    }

    fn fresh_world(origin: &Origin) -> Result<World, ApiError> {
        let life = origin.format.starting_life;
        let mut game = GameState::new(origin.seed, origin.decks.len(), life).map_err(internal)?;
        crate::format::paired::install_teams(&origin.format, &mut game);
        let players = game.turn_order().to_vec();
        let mut zones = Zones::new(
            &players,
            ZonesConfig {
                free_graveyard_reorder: origin.format.free_graveyard_reorder,
            },
        );
        let mut ids = IdGenerator::new();
        let mut defs = BTreeMap::new();
        let mut command = super::host::Command::default();
        let mut supplements = BTreeMap::new();
        for (&owner, deck) in players.iter().zip(&origin.decks) {
            if crate::format::ext_carnival::enabled(&origin.format)
                || crate::format::world_tour::enabled(&origin.format)
                || crate::format::raid_boss::enabled(&origin.format)
            {
                let mut order = Vec::new();
                for id in &deck.command_zone {
                    let card = game.issue_card_id().map_err(internal)?;
                    defs.insert(
                        card,
                        origin
                            .cards
                            .get(id)
                            .ok_or_else(|| ApiError::UnknownCard(id.clone()))?
                            .clone(),
                    );
                    order.push(card);
                }
                if !order.is_empty() {
                    game.prng_mut().shuffle(&mut order);
                    supplements.insert(owner, order);
                }
            }
            for entry in &deck.sideboard {
                let Some(def) = origin
                    .cards
                    .get(&entry.card_def_id)
                    .filter(|d| crate::format::persona_intrigue::supplementary(d))
                else {
                    continue;
                };
                for _ in 0..entry.count {
                    let card = game.issue_card_id().map_err(internal)?;
                    defs.insert(card, def.clone());
                    zones
                        .add_outside_card(owner, crate::zones::OutsidePool::Sideboard, card)
                        .map_err(internal)?;
                }
            }
            // `validate_deck` has refused a submission without sound colors.
            let colors =
                crate::format::chosen_colors(deck, &|id| origin.cards.get(id)).unwrap_or_default();
            let circled = crate::format::deck_colors::chosen(deck, &|id| origin.cards.get(id))
                .unwrap_or_default();
            for entry in &deck.main {
                let def = origin
                    .cards
                    .get(&entry.card_def_id)
                    .ok_or_else(|| ApiError::UnknownCard(entry.card_def_id.clone()))?;
                let def = &match circled.get(&entry.card_def_id) {
                    Some(mask) => crate::format::deck_colors::with_colors(def, *mask),
                    None => def.clone(),
                };
                for copy in 0..entry.count {
                    let card = game.issue_card_id().map_err(internal)?;
                    defs.insert(card, def.clone());
                    let request = if copy == 0 && deck.command_zone.contains(&entry.card_def_id) {
                        let color = colors.get(&entry.card_def_id).copied();
                        let id = &entry.card_def_id;
                        command.select(owner, card, deck, id, &origin.format, color);
                        MoveRequest::new(ZoneKind::Command)
                    } else {
                        MoveRequest {
                            position: Position::Bottom,
                            ..MoveRequest::new(ZoneKind::Library)
                        }
                    };
                    let id = zones
                        .create_object(&mut ids, card, owner, request)
                        .map_err(internal)?;
                    game.stamp_object(id, StampReason::EntersZone)
                        .map_err(internal)?;
                }
            }
        }
        for def in origin
            .cards
            .values()
            .filter(|d| World::dungeon_data(d).is_some())
        {
            for &owner in &players {
                let card = game.issue_card_id().map_err(internal)?;
                defs.insert(card, def.clone());
                zones
                    .add_outside_card(owner, crate::zones::OutsidePool::Dungeon, card)
                    .map_err(internal)?;
            }
        }
        let mut world = World {
            catalog: Arc::clone(&origin.cards),
            vocabulary: fineprint_dsl::vocab::RulesVocabulary::bundled().map_err(internal)?,
            game,
            zones,
            ids,
            permanents: Permanents::new(),
            memories: MemoryTable::new(),
            lki: LkiStore::new(),
            events: EventState::new(),
            replacements: ReplacementRegistry::new(),
            sba_env: StoredSbaEnvironment::default(),
            defs: Arc::new(defs),
            texts: Default::default(),
            live: Default::default(),
            format: Arc::new(origin.format.clone()),
            start: StartOptions {
                starting_player: origin.starting_player,
            },
            starting_player: None,
            turn_state: TurnState::new(),
            scheduler: None,
            play: Default::default(),
            game_over: None,
        };
        world.play.command = command;
        // CR 702.94a. A public fact about the whole match, not about any one card.
        world.play.reveal_offers = origin
            .decks
            .iter()
            .flat_map(|deck| {
                let listed = deck.main.iter().chain(&deck.sideboard);
                listed
                    .map(|entry| &entry.card_def_id)
                    .chain(&deck.command_zone)
            })
            .filter_map(|id| origin.cards.get(id))
            .any(|def| {
                def.faces
                    .iter()
                    .any(|f| World::offers_reveal(f) || World::gives_reveal(f))
            });
        for (&owner, deck) in players.iter().zip(&origin.decks) {
            if !deck.sticker_sheets.is_empty() {
                let mut sheets = deck.sticker_sheets.clone();
                sheets.sort();
                world.play.sticker_sheets.insert(owner, sheets);
            }
            world.register_companions(owner, deck).map_err(internal)?;
            // CR 400.11a. Retain one private slot per copy, without advancing
            // the public card sequence by a secret number of candidates.
            if World::lessons_allowed(&origin.format) {
                let mut lessons = Vec::new();
                for entry in &deck.sideboard {
                    if origin
                        .cards
                        .get(&entry.card_def_id)
                        .is_some_and(|def| !crate::format::persona_intrigue::supplementary(def))
                    {
                        lessons.extend(std::iter::repeat_n(
                            entry.card_def_id.clone(),
                            entry.count as usize,
                        ));
                    }
                }
                if !lessons.is_empty() {
                    world.play.lessons.insert(owner, lessons);
                }
            }
        }
        world.play.variants.decks = supplements;
        if crate::format::raid_boss::enabled(&world.format) {
            world.start.starting_player = Some(players[0]);
        }
        Ok(world)
    }

    fn from_world(
        origin: Origin,
        world: World,
        root: Option<Arc<fork::Root>>,
    ) -> Result<Self, ApiError> {
        let players = world.game.turn_order().to_vec();
        let tap: Tap = Arc::new(Mutex::new(None));
        let prefix = root.as_ref().map_or(&[][..], |r| r.prefix.as_slice());
        let chunk = ChoiceSession::replay(world.clone(), procedure(Arc::clone(&tap)), prefix)
            .map_err(internal)?;
        let mut session = Session {
            parents: Vec::new(),
            opened_in: None,
            root,
            sandbox: crate::sandbox::SandboxMode::with_default_capacity(),
            edits: Vec::new(),
            late_cards: Vec::new(),
            departures: Vec::new(),
            delta: Vec::new(),
            journal: None,
            passed: BTreeMap::new(),
            origin,
            players,
            answers: Vec::new(),
            shortcuts: Vec::new(),
            shortcut: None,
            excluded: None,
            terminal: None,
            yields: BTreeMap::new(),
            control: PlayerControl::new(),
            chunk: Some(chunk),
            tap,
            live: world,
        };
        let start = Reported {
            batches: 0,
            ..Reported::of(&session.live)
        };
        let settled = session.settle(start)?;
        session.record_tick();
        if session.root.is_none() {
            session.delta =
                super::domain::collect(&session.live, settled.logged, settled.markers, Vec::new());
        }
        Ok(session)
    }

    /// Runs `f`; on an error everything it changed is restored (REQ-API-002).
    fn atomically<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        self.opened_in
            .get_or_insert_with(|| sandbox::share(&self.parents));
        let saved = Saved {
            parents: self.parents.iter().map(Parent::snapshot).collect(),
            chunk: self.chunk.as_ref().map(Chunk::snapshot),
            tap: Arc::clone(&self.tap),
            live: self.live.clone(),
            sandbox: self.sandbox.clone(),
            delta: self.delta.clone(),
            departures: self.departures.len(),
            shortcut: self.shortcut.clone(),
            excluded: self.excluded.clone(),
            control: self.control.clone(),
        };
        f(self).inspect_err(|_| {
            self.parents = saved.parents;
            self.chunk = saved.chunk;
            self.tap = saved.tap;
            // The tap holds the live world of the suspended chunk.
            write_tap(&self.tap, Some(saved.live.clone()));
            self.live = saved.live;
            self.sandbox = saved.sandbox;
            self.delta = saved.delta;
            self.departures.truncate(saved.departures);
            self.passed.clear();
            self.shortcut = saved.shortcut;
            self.excluded = saved.excluded;
            self.control = saved.control;
        })
    }

    /// Runs chunks until one suspends on a decision or the game ends. `seen` is what earlier
    /// calls reported of the world the current chunk runs.
    /// An error can leave the session between chunks: callers run it in [`Self::atomically`].
    fn settle(&mut self, mut seen: Reported) -> Result<Settled, ApiError> {
        // Re-executing the current chunk reproduces the markers already seen at
        // the previous choice. Only emit their suffix, then reset at each boundary.
        let mut out = Settled {
            logged: seen.batches,
            ..Settled::default()
        };
        for _ in 0..MAX_RUNS {
            let Some(chunk) = &self.chunk else {
                return Ok(out);
            };
            match chunk.status() {
                Status::Pending(_) => {
                    self.live = read_tap(&self.tap).ok_or_else(|| {
                        ApiError::Internal("the suspended state was not recorded".to_owned())
                    })?;
                    seen.skip_resumed(&self.live);
                    out.logged = seen.batches;
                    if let Some(seed) = self.live.play.child_seed {
                        self.live.add_pins(&mut self.passed);
                        out.before.extend(seen.events(&self.live));
                        // CR 730.1a, 730.2, 730.6. No recursive Rust calls are
                        // needed to suspend an arbitrary number of games.
                        let child = child_world(&self.live, seed)?;
                        let next = ChoiceSession::start(child, procedure(Arc::clone(&self.tap)))
                            .map_err(internal)?;
                        let checkpoint = world_checkpoint(&self.live, self.parents.last(), true);
                        let chunk = self.chunk.replace(next).ok_or(ApiError::NoPendingChoice)?;
                        self.parents.push(Parent { chunk, checkpoint });
                        out.leave_game(self.live.play.domain.iter().skip(seen.markers));
                        seen = Reported::default();
                        out.logged = 0;
                        continue;
                    }
                    self.control = self.live.play.control.clone();
                    out.markers
                        .extend(self.live.play.domain.iter().skip(seen.markers).cloned());
                    self.go_on_from_here();
                    return Ok(out);
                }
                Status::Done { state, .. } => {
                    let mut state = state.clone();
                    seen.skip_resumed(&state);
                    out.logged = seen.batches;
                    state.play.resumed = None;
                    out.markers.extend(
                        std::mem::take(&mut state.play.domain)
                            .into_iter()
                            .skip(seen.markers),
                    );
                    seen.markers = 0;
                    if state.game_over.is_some() && !self.parents.is_empty() {
                        state.add_pins(&mut self.passed);
                        out.before.extend(seen.events(&state));
                        seen = self
                            .resume_parent(state.subgame_exclusions(), state.not_winners(None))?;
                        out.leave_game([]);
                        out.logged = seen.batches;
                        continue;
                    }
                    if state.game_over.is_some() || state.play.loop_paused {
                        self.live = state;
                        self.chunk = None;
                        return Ok(out);
                    }
                    let next = ChoiceSession::start(state, procedure(Arc::clone(&self.tap)))
                        .map_err(internal)?;
                    self.chunk = Some(next);
                }
            }
        }
        Err(ApiError::Internal(
            "the game did not reach a decision within the run budget".to_owned(),
        ))
    }

    /// At a grant of priority, lets the next answers run on from there. Otherwise every answer
    /// would play the whole turn so far again. Only where the recorded world tells everything:
    /// not in a subgame, a fork or after a sandbox edit, nor once a player left in this chunk.
    fn go_on_from_here(&mut self) {
        let Some(chunk) = &mut self.chunk else {
            return;
        };
        let granted = chunk.pending().is_some_and(|q| {
            q.choice_type == ChoiceType::PriorityAction && fork::boundary(&self.live, q)
        });
        if granted && self.parents.is_empty() && self.live.tells_all_since(chunk.base()) {
            let mut state = self.live.clone();
            state.play.suspended = Some(ChoiceType::PriorityAction);
            chunk.go_on_from(state);
        }
    }

    // CR 730.5. Re-run the interrupted parent chunk from its checkpoint,
    // marking only this invocation complete. Earlier children in the same
    // turn are already accounted for in the parent's base. Returns what the
    // call that began the child reported of the parent.
    fn resume_parent(
        &mut self,
        excluded: std::collections::BTreeSet<fineprint_base::ids::CardId>,
        losers: std::collections::BTreeSet<PlayerId>,
    ) -> Result<Reported, ApiError> {
        let chunk = self.parents.pop().ok_or(ApiError::NoPendingChoice)?.chunk;
        let mut base = chunk.base().clone();
        base.play.returned_children.push_back(excluded);
        base.play.child_losers.push_back(losers);
        let next = ChoiceSession::replay(base, procedure(Arc::clone(&self.tap)), chunk.answers())
            .map_err(internal)?;
        // A later choice of the same resolution shows the state before all of it: the
        // child is not used up there, and nothing of that state is new.
        let seen = |w: &World| match w.play.resumed {
            Some(r) if w.play.returned_children.is_empty() => r,
            _ => Reported::of(w),
        };
        let seen = match next.status() {
            Status::Done { state, .. } => seen(state),
            Status::Pending(_) => read_tap(&self.tap)
                .as_ref()
                .map(seen)
                .ok_or(ApiError::NoPendingChoice)?,
        };
        self.chunk = Some(next);
        Ok(seen)
    }

    /// The state version (REQ-NET-001): the accepted answers, plus 1 once a concession or a
    /// timeout loss ended the game. Every state-changing call raises it.
    fn state_version(&self) -> u64 {
        let answers = u64::try_from(
            self.answers
                .len()
                .saturating_add(self.shortcuts.len())
                .saturating_add(self.edits.len())
                .saturating_add(self.departures.len()),
        )
        .unwrap_or(u64::MAX);
        self.root
            .as_ref()
            .map_or(0, |r| r.version)
            .saturating_add(answers)
            .saturating_add(u64::from(self.terminal.is_some()))
    }

    /// The view source over the live world with `knowledge`.
    fn view_source<'a>(&'a self, id: MatchSessionId, knowledge: &'a Knowledge) -> ViewSource<'a> {
        let w = &self.live;
        let source = ViewSource::new(
            &w.game,
            &w.zones,
            &w.permanents,
            &w.memories,
            knowledge,
            &w.defs,
        )
        .with_priority(self.pending())
        .with_planar(w.play.variants.planar())
        .with_stack(w.stack_entries())
        .with_announced(&w.play.announced)
        .with_command_state(&w.play.command.damage, w.command_leaders())
        .with_control(&w.play.control)
        .with_events(&w.events)
        .with_play_state(&w.play.pools, &w.play.lands, &w.play.rules)
        .with_back_faces(&w.play.back_faces)
        .with_format(&w.format)
        .with_state_version(self.state_version())
        .with_match_id(&format!("match-{}", id.0))
        .with_sandboxed(self.sandbox.sandboxed());
        match w.play.day_night {
            Some(value) => source.with_day_night(value),
            None => source,
        }
    }

    fn is_over(&self) -> bool {
        self.live.game_over.is_some()
    }

    /// The pending request with its match-wide request id.
    fn pending(&self) -> Option<PendingChoiceRequest> {
        if self.is_over() {
            return None;
        }
        self.facade_request(RequestId::new(self.state_version()))
    }

    // CR 724.5. The facade exposes the answering seat. The procedure
    // retains the original chooser for costs, permissions, and replay.
    fn routed_pending(&self) -> Option<PendingChoiceRequest> {
        self.pending().map(|mut req| {
            req.chooser = self.control.controller_of(req.chooser);
            req
        })
    }

    fn check_player(&self, player: PlayerId) -> Result<(), ApiError> {
        if self.players.contains(&player) {
            Ok(())
        } else {
            Err(ApiError::UnknownPlayer)
        }
    }

    /// Answers the pending request (already checked against the match-wide id) and advances.
    fn answer(&mut self, response: ChoiceResponse) -> Result<StepResult, ApiError> {
        let request = self.pending().ok_or(ApiError::NoPendingChoice)?;
        // A timeout passes also for a player who has to choose differently (CR 733.2c), and a save
        // repeats that. `submit_action` refuses such an answer.
        let absent = response == ChoiceResponse::PassPriority
            && self.excluded.as_ref() == Some(&response)
            && request.choice_type == ChoiceType::PriorityAction;
        if !absent {
            request
                .validate(&response)
                .map_err(ApiError::IllegalResponse)?;
        }
        let events = self.atomically(|s| {
            if s.shortcut.is_some() {
                s.respond_shortcut(request.chooser, &response)
            } else {
                s.play_answer(response.clone())
            }
        })?;
        self.answers.push(response);
        Ok(self.result(events))
    }

    fn play_answer(&mut self, response: ChoiceResponse) -> Result<Vec<ExecutedEvent>, ApiError> {
        let chunk = self.chunk.as_mut().ok_or(ApiError::NoPendingChoice)?;
        let (local, player) = chunk
            .pending()
            .map(|r| (r.request_id, r.chooser))
            .ok_or(ApiError::NoPendingChoice)?;
        let passed = response == ChoiceResponse::PassPriority;
        let seen = Reported::of(&self.live);
        // Every suspended run writes the tap again, so its content can move.
        let saved = take_tap(&self.tap);
        if let Err(e) = chunk.submit(local, response) {
            write_tap(&self.tap, saved);
            return Err(match e {
                ChoiceError::StaleRequest { .. } => ApiError::StaleRequest,
                ChoiceError::NotPending => ApiError::NoPendingChoice,
                ChoiceError::Invalid { explanation, .. } => ApiError::IllegalResponse(explanation),
                ChoiceError::Procedure(message) => ApiError::IllegalResponse(message),
                other => ApiError::Internal(other.to_string()),
            });
        }
        if passed {
            self.excluded = None;
        }
        let settled = self.settle(seen)?;
        // CR 733.2c, 734.1. The player still has to choose differently while the action is open, and
        // after it was reversed.
        let open = self.chunk.as_ref().and_then(Chunk::pending);
        if !open
            .is_some_and(|q| q.choice_type != ChoiceType::PriorityAction || self.live.play.reversed)
        {
            self.excluded = None;
        }
        let choice = vec![crate::view::OmniscientEvent::ChoiceMade { player }];
        Ok(self.report(settled, choice))
    }

    /// Records the notifications of `settled` after `first` and returns its events.
    fn report(
        &mut self,
        settled: Settled,
        first: Vec<crate::view::OmniscientEvent>,
    ) -> Vec<ExecutedEvent> {
        self.record_tick();
        self.delta = super::domain::collect(&self.live, settled.logged, settled.markers, first);
        let seen = Reported {
            batches: settled.logged,
            markers: 0,
        };
        let mut events = settled.before;
        events.extend(seen.events(&self.live));
        events
    }

    /// CR 800.4a. Replay the current chunk with a departure at the current
    /// decision boundary. Previously accepted choices remain unchanged.
    fn leave(&mut self, terminal: Terminal) -> Result<StepResult, ApiError> {
        self.atomically(|s| s.depart(terminal))
    }

    fn depart(&mut self, terminal: Terminal) -> Result<StepResult, ApiError> {
        let (player, wire, reason) = match terminal {
            Terminal::Concede(p) => (
                p,
                TerminalWire::Concede(p.get()),
                crate::view::PlayerLeftReason::Conceded,
            ),
            Terminal::TimeoutLoss(p) => (
                p,
                TerminalWire::TimeoutLoss(p.get()),
                crate::view::PlayerLeftReason::TimedOut,
            ),
        };
        self.check_player(player)?;
        if self.is_over() || self.live.eliminated(player) {
            return Err(ApiError::GameOver);
        }
        if crate::format::paired::enabled(&self.live.format)
            || (crate::format::raid_boss::enabled(&self.live.format) && player.get() == 1)
            || self
                .players
                .iter()
                .filter(|&&p| !self.live.eliminated(p))
                .count()
                <= 2
        {
            if !self.parents.is_empty() {
                // CR 730.1b. A proposal in the child means nothing to the parent.
                self.shortcut = None;
                self.excluded = None;
                let losers = self.live.not_winners(Some(player));
                let seen = self.resume_parent(self.live.subgame_exclusions(), losers)?;
                self.departures
                    .push((self.answers.len(), self.edits.len(), wire));
                let settled = self.settle(seen)?;
                let events = self.report(settled, Vec::new());
                return Ok(self.result(events));
            }
            return Ok(self.end(terminal));
        }
        let mut next = self.live.clone();
        next.lose_seat(player)
            .map_err(|e| internal(format!("departure: {e}")))?;
        let logged = self.live.events.log().len();
        let settled = if self.chunk.is_some() {
            self.rerun_departure(player, next)?
        } else {
            // A paused match has no run to resume: only the seat leaves (CR 104.3a).
            self.live = next;
            Settled {
                logged,
                markers: std::mem::take(&mut self.live.play.domain),
                ..Settled::default()
            }
        };
        self.shortcut = None;
        self.excluded = None;
        self.departures
            .push((self.answers.len(), self.edits.len(), wire));
        let events = self.report(settled, Vec::new());
        for event in &mut self.delta {
            if let crate::view::OmniscientEvent::PlayerLeftGame {
                player: seat,
                reason: cause,
            } = event
                && *seat == player
            {
                *cause = reason;
            }
        }
        Ok(self.result(events))
    }

    /// Re-runs the current chunk with `next`, the world without `player`, at its decision.
    fn rerun_departure(&mut self, player: PlayerId, next: World) -> Result<Settled, ApiError> {
        let chunk = self.chunk.as_ref().ok_or(ApiError::NoPendingChoice)?;
        let mut base = chunk.base().clone();
        let q = chunk.pending().ok_or(ApiError::NoPendingChoice)?;
        // Not the number of answers: an edit resumes earlier answers under ids of this run.
        let index = q.request_id.get();
        if fork::ordinary(&self.live, q)
            && matches!(
                q.choice_type,
                ChoiceType::PriorityAction
                    | ChoiceType::MulliganDecision
                    | ChoiceType::DeclareAttackers
                    | ChoiceType::DeclareBlockers
                    | ChoiceType::PregameAction
            )
        {
            base.play.checkpoints.insert(index, Arc::new(next));
        } else {
            base.play.nested_departures.push((index, player));
        }
        let tap = Arc::new(Mutex::new(None));
        let chunk = ChoiceSession::replay(base, procedure(Arc::clone(&tap)), chunk.answers())
            .map_err(internal)?;
        self.chunk = Some(chunk);
        self.tap = tap;
        self.settle(Reported::of(&self.live))
    }

    /// Ends the game outside the choice protocol.
    fn end(&mut self, terminal: Terminal) -> StepResult {
        let (player, reason) = match terminal {
            Terminal::Concede(p) => (p, GameOverReason::Concede),
            Terminal::TimeoutLoss(p) => (p, GameOverReason::Timeout),
        };
        let skip = self.live.play.domain.len();
        self.live.end_by_loss(player, reason);
        self.delta = vec![crate::view::OmniscientEvent::PlayerLeftGame {
            player,
            reason: match terminal {
                Terminal::Concede(_) => crate::view::PlayerLeftReason::Conceded,
                Terminal::TimeoutLoss(_) => crate::view::PlayerLeftReason::TimedOut,
            },
        }];
        if let Some(mate) = crate::format::paired::partner(&self.live.game, player) {
            self.delta
                .push(crate::view::OmniscientEvent::PlayerLeftGame {
                    player: mate,
                    reason: crate::view::PlayerLeftReason::LostTheGame,
                });
        }
        self.delta.extend(
            self.live.play.domain[skip..]
                .iter()
                .map(|(_, event)| event.clone()),
        );
        self.terminal = Some(terminal);
        self.chunk = None;
        self.result(Vec::new())
    }

    fn result(&self, events: Vec<ExecutedEvent>) -> StepResult {
        StepResult {
            domain_events: Vec::new(),
            events,
            pending: self.routed_pending(),
            game_over: self.live.game_over.clone(),
        }
    }

    // CR-075: this fingerprint includes private components and must stay out of views.
    fn match_checkpoint(&self) -> String {
        // Nothing is open once the match is over or paused.
        let open = self.chunk.is_some();
        let mut bytes = checkpoint_bytes(&self.live, self.parents.last(), open);
        // REQ-API-004. No view and no event tells of a proposal, or of how the others responded to
        // it. So a determinized fork has only what was proposed or answered in the fork itself.
        let of_match = self.root.is_some() && self.shortcuts.is_empty();
        if of_match {
            if open && self.shortcut.is_some() && !self.answers.is_empty() {
                bytes.extend_from_slice(b"shortcut-sample");
                self.answers.encode_canonical(&mut bytes);
            }
        } else if open && (self.shortcut.is_some() || self.excluded.is_some()) {
            bytes.extend_from_slice(b"shortcut");
            self.shortcut.encode_canonical(&mut bytes);
            self.excluded.encode_canonical(&mut bytes);
        }
        format!("0x{}", sha256(&bytes).to_hex())
    }

    fn checkpoint(&self) -> String {
        format!("0x{}", self.live.game.state_hash().to_hex())
    }

    fn project_delta(
        &self,
        id: MatchSessionId,
        viewer: Viewer,
    ) -> Result<Vec<crate::view::EngineDomainEvent>, ApiError> {
        if let Viewer::Player(p) = viewer {
            self.check_player(p)?;
        }
        crate::view::redact_events(
            &self.view_source(id, &self.live.play.knowledge),
            &self.delta,
            viewer,
        )
        .map_err(internal)
    }

    fn accepted(
        &mut self,
        id: MatchSessionId,
        player: PlayerId,
        action: ReplayAction,
        mut step: StepResult,
    ) -> Result<StepResult, ApiError> {
        step.domain_events = self.project_delta(id, Viewer::Player(player))?;
        if self.journal.is_some() {
            let hash = self.checkpoint();
            let trusted = self.match_checkpoint();
            if let Some(journal) = &mut self.journal {
                journal.actions.push(action);
                journal.hashes.push(hash);
                journal.match_hashes_v1.push(trusted);
            }
        }
        self.keep_pins();
        Ok(step)
    }

    /// REQ-API-005. Adds the definitions of the state after an accepted call, and of the games the
    /// call left, to the pins of the journal.
    fn keep_pins(&mut self) {
        let passed = std::mem::take(&mut self.passed);
        if let Some(journal) = &mut self.journal {
            for (id, hash) in &passed {
                pin_first(&mut journal.pins, id, hash);
            }
            self.live.add_pins(&mut journal.pins);
        }
    }

    /// The definitions that the header pins even if no card with them enters a zone: the deck
    /// validation inputs, and the catalog used by Hidden Agenda (CR 201.4, 702.106a).
    fn listed_definitions(&self) -> impl Iterator<Item = (String, String)> {
        let cards = &self.origin.cards;
        let submitted = self
            .origin
            .decks
            .iter()
            .flat_map(|deck| {
                deck.command_zone.iter().chain(&deck.sticker_sheets).chain(
                    deck.main
                        .iter()
                        .chain(&deck.sideboard)
                        .map(|entry| &entry.card_def_id),
                )
            })
            .filter_map(|key| cards.get(key));
        let names = cards
            .values()
            .filter(|_| self.origin.format.format_id == "intrigue");
        submitted
            .chain(names)
            .map(|d| (d.card_def_id.clone(), d.definition_hash.clone()))
    }

    /// The serialized session.
    fn to_wire(&self) -> Result<SessionWire, ApiError> {
        let mut cards = Vec::with_capacity(self.origin.cards.len());
        for def in self.origin.cards.values() {
            let json = def.to_canonical_json().map_err(internal)?;
            cards.push(String::from_utf8(json).map_err(internal)?);
        }
        Ok(SessionWire {
            fork_root: self.root.as_ref().map(|r| r.key.clone()),
            magic: MAGIC.to_owned(),
            format_version: FORMAT_VERSION,
            rules_baseline: RULES_BASELINE.to_owned(),
            dsl_version: DSL_VERSION.to_owned(),
            prng_algorithm: ALGORITHM_ID.to_owned(),
            seed: self.origin.seed,
            format: self.origin.format.clone(),
            decks: self.origin.decks.clone(),
            starting_player: self.origin.starting_player.map(PlayerId::get),
            cards,
            sandboxed: self.sandbox.sandboxed(),
            edits: self.edits.clone(),
            late_cards: self.late_cards.clone(),
            departures: self.departures.clone(),
            answers: self.answers.iter().map(AnswerWire::from).collect(),
            shortcuts: self
                .shortcuts
                .iter()
                .map(|(prior, proposal)| {
                    let mut wire = proposal.clone();
                    if self
                        .departures
                        .get(*prior)
                        .is_some_and(|(at, _, _)| *at == proposal.at)
                    {
                        wire.cancelled_by_departure = Some(*prior);
                    }
                    wire
                })
                .collect(),
            terminal: self.terminal.map(|t| match t {
                Terminal::Concede(p) => TerminalWire::Concede(p.get()),
                Terminal::TimeoutLoss(p) => TerminalWire::TimeoutLoss(p.get()),
            }),
            state: self.live.game.serialize().map_err(internal)?,
        })
    }
}

/// The match checkpoint of the recorded world `w` inside `parent`, without a shortcut (CR-098).
/// `open` is false if `w` waits for no answer.
fn world_checkpoint(w: &World, parent: Option<&Parent>, open: bool) -> Digest {
    sha256(&checkpoint_bytes(w, parent, open))
}

fn checkpoint_bytes(w: &World, parent: Option<&Parent>, open: bool) -> Vec<u8> {
    let mut bytes = b"fineprint-match-v1".to_vec();
    w.checkpoint_hash().encode_canonical(&mut bytes);
    w.memories.encode_canonical(&mut bytes);
    w.lki.encode_canonical(&mut bytes);
    (w.defs.len() as u64).encode_canonical(&mut bytes);
    for (card, def) in w.defs.iter() {
        card.encode_canonical(&mut bytes);
        def.definition_hash.encode_canonical(&mut bytes);
    }
    if open {
        w.play.encode_open(&mut bytes);
    }
    if let Some(parent) = parent {
        bytes.extend_from_slice(b"subgame-parent");
        parent.checkpoint.encode_canonical(&mut bytes);
    }
    bytes
}

/// The registered definitions as deck validation reads them.
struct Catalog<'a>(&'a BTreeMap<String, CardDefinitionDSL>);

/// Whether the definition's first face is a basic land (read from its type line only).
fn is_basic_land(def: &CardDefinitionDSL) -> bool {
    def.faces.first().is_some_and(|f| {
        f.supertypes.iter().any(|s| s == "Basic") && f.card_types.iter().any(|t| t == "Land")
    })
}

impl CardCatalog for Catalog<'_> {
    fn definition(&self, id: &str) -> Option<&CardDefinitionDSL> {
        self.0.get(id)
    }
    fn card_facts(&self, card_def_id: &str) -> Option<CardFacts> {
        self.0.get(card_def_id).map(|def| CardFacts {
            support_status: def.support_status,
            digital_only: def.digital_only || crate::format::digital_1::uses_extension(def),
            is_basic_land: is_basic_land(def),
        })
    }
}

/// The registered ban lists.
struct BanLists<'a>(&'a [BanList]);

impl BanListSource for BanLists<'_> {
    fn ban_list(&self, r: &BanListRef) -> Option<&BanList> {
        self.0
            .iter()
            .find(|l| l.name == r.name && l.version == r.version)
    }
}

/// The deck error of a deck component larger than [`MAX_LIBRARY_CARDS`].
fn too_large(total: u64, sideboard: bool) -> DeckValidationResult {
    let (code, component) = if sideboard {
        (DeckIssueCode::SideboardTooLarge, "sideboard")
    } else {
        (DeckIssueCode::MainTooLarge, "main deck")
    };
    DeckValidationResult {
        valid: false,
        errors: vec![DeckIssue {
            code,
            severity: IssueSeverity::Error,
            card_def_id: None,
            message: format!(
                "{component} has {total} cards, the engine supports at most {MAX_LIBRARY_CARDS}"
            ),
        }],
        warnings: Vec::new(),
    }
}

/// The checks of a match configuration against `cards` and `ban_lists` (REQ-API-002).
fn check_config(
    format: &FormatConfig,
    decks: &[DeckSubmission],
    starting_player: Option<PlayerId>,
    cards: &BTreeMap<String, CardDefinitionDSL>,
    ban_lists: &[BanList],
) -> Result<(), ApiError> {
    format.check().map_err(|_| ApiError::InvalidFormat)?;
    // R12. Each card of a starting hand is one executed draw, whatever the deck holds.
    if u64::from(format.starting_hand_size) > MAX_LIBRARY_CARDS {
        return Err(ApiError::InvalidFormat);
    }
    let seats = u32::try_from(decks.len()).unwrap_or(u32::MAX);
    if (crate::format::paired::enabled(format) && seats != 4)
        || !(SUPPORTED_SEATS..=MAX_SEATS).contains(&decks.len())
        || seats < format.players.min
        || seats > format.players.max
    {
        return Err(ApiError::UnsupportedPlayerCount);
    }
    if !format.players.seat_ranges.is_empty() && format.players.seat_ranges.len() != decks.len() {
        return Err(ApiError::InvalidFormat);
    }
    if crate::format::raid_boss::enabled(format)
        && decks
            .iter()
            .enumerate()
            .any(|(i, d)| (i == 0) == d.command_zone.is_empty())
    {
        return Err(ApiError::InvalidFormat);
    }
    if let Some(p) = starting_player
        && !(1..=seats).any(|i| PlayerId::new(u64::from(i)) == p)
    {
        return Err(ApiError::UnknownPlayer);
    }
    for deck in decks {
        for entry in deck.main.iter().chain(&deck.sideboard) {
            if !cards.contains_key(&entry.card_def_id) {
                return Err(ApiError::UnknownCard(entry.card_def_id.clone()));
            }
        }
    }
    for deck in decks {
        // REQ-ING-008: size, copies, ban list and the card support policy.
        let result = validate_deck(deck, format, &Catalog(cards), &BanLists(ban_lists));
        if !result.valid {
            return Err(ApiError::InvalidDeck(result));
        }
        let total = deck
            .main
            .iter()
            .fold(0u64, |a, e| a.saturating_add(u64::from(e.count)));
        if total > MAX_LIBRARY_CARDS {
            return Err(ApiError::InvalidDeck(too_large(total, false)));
        }
        let sideboard = deck
            .sideboard
            .iter()
            .fold(0u64, |sum, e| sum.saturating_add(u64::from(e.count)));
        if sideboard > MAX_LIBRARY_CARDS {
            return Err(ApiError::InvalidDeck(too_large(sideboard, true)));
        }
    }
    Ok(())
}

/// The definitions one edit added, by `cardDefId`, with the edit's index.
type LateCards = (usize, BTreeMap<String, CardDefinitionDSL>);

/// Moves the definitions that `late` lists from `cards` to their edits (REQ-API-002). The
/// entries are untrusted (R12): the indexes and each id list must be strictly ascending, every id
/// must name a saved definition of no other entry, and each index must be that of a card spawn
/// whose card the entry lists.
fn split_late_cards(
    late: Vec<(usize, Vec<String>)>,
    edits: &[(usize, String)],
    cards: &mut BTreeMap<String, CardDefinitionDSL>,
) -> Result<Vec<LateCards>, String> {
    if !late.is_sorted_by(|a, b| a.0 < b.0) {
        return Err("late card entries are not in edit order".to_owned());
    }
    late.into_iter()
        .map(|(at, ids)| {
            let (_, json) = edits.get(at).ok_or("late cards of an unknown edit")?;
            let request: crate::sandbox::SandboxRequest =
                serde_json::from_str(json).map_err(|e| e.to_string())?;
            let crate::sandbox::SandboxCommand::SpawnCard { card_def_id, .. } = request.command
            else {
                return Err("late cards of an edit that spawns no card".to_owned());
            };
            // An empty list fails here too.
            if !ids.contains(&card_def_id) {
                return Err("late cards without the spawned card".to_owned());
            }
            if !ids.is_sorted_by(|a, b| a < b) {
                return Err("late card ids are not ascending".to_owned());
            }
            let defs = ids
                .into_iter()
                .map(|id| cards.remove_entry(&id))
                .collect::<Option<_>>()
                .ok_or("a late card is not saved or is listed twice")?;
            Ok((at, defs))
        })
        .collect()
}

/// The concrete engine (REQ-API-001, REQ-API-002): the card registry, the ban lists and the
/// match sessions. Synchronous, no I/O, no clock, no environment, no global state; sessions are
/// kept in an ordered map (R3).
#[derive(Default)]
pub struct RulesEngine {
    pub(crate) evidence: crate::support::Evidence,
    pub(crate) cards: BTreeMap<String, CardDefinitionDSL>,
    database_loaded: bool,
    printings: super::artifact::Printings,
    ban_lists: Vec<BanList>,
    sessions: BTreeMap<MatchSessionId, Session>,
    last_session: u64,
    roots: BTreeMap<String, Arc<fork::Root>>,
}

impl fmt::Debug for RulesEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RulesEngine")
            .field("cards", &self.cards.keys().collect::<Vec<_>>())
            .field("database_loaded", &self.database_loaded)
            .field("ban_lists", &self.ban_lists.len())
            .field("sessions", &self.sessions.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl RulesEngine {
    /// An engine with no card definitions, no ban lists and no sessions.
    #[must_use]
    pub fn new() -> RulesEngine {
        RulesEngine::default()
    }

    /// Registers a ban list for deck validation, replacing one with the same name and version.
    /// The engine bundles no ban list (they are data the client supplies); a format whose
    /// `banlistRef` names a list that is not registered fails validation with
    /// `BAN_LIST_UNAVAILABLE`.
    pub fn register_ban_list(&mut self, list: BanList) {
        self.ban_lists
            .retain(|l| !(l.name == list.name && l.version == list.version));
        self.ban_lists.push(list);
    }

    /// The players of a session in seat order.
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`].
    pub fn players(&self, session: MatchSessionId) -> Result<Vec<PlayerId>, ApiError> {
        Ok(self.session(session)?.players.clone())
    }

    /// The stored yield settings of `player`, if any were set.
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`], [`ApiError::UnknownPlayer`].
    pub fn player_yields(
        &self,
        session: MatchSessionId,
        player: PlayerId,
    ) -> Result<Option<PriorityYieldConfig>, ApiError> {
        let s = self.session(session)?;
        s.check_player(player)?;
        Ok(s.yields.get(&player).cloned())
    }

    /// The end of the game, once it ended.
    ///
    /// # Errors
    /// [`ApiError::UnknownSession`].
    pub fn game_over(
        &self,
        session: MatchSessionId,
    ) -> Result<Option<super::types::GameOver>, ApiError> {
        Ok(self.session(session)?.live.game_over.clone())
    }

    /// Card coverage of the registered definitions (REQ-ARCH-000).
    #[must_use]
    pub fn coverage(&self) -> CoverageReport {
        let mut c = CoverageReport {
            database_loaded: self.database_loaded,
            details: super::artifact::Breakdown::compute(self.cards.values(), &self.printings),
            ..CoverageReport::default()
        };
        for def in self.cards.values() {
            c.cards_total += 1;
            match def.support_status {
                SupportStatus::Verified => c.verified += 1,
                SupportStatus::AutoParsed => c.auto_parsed += 1,
                SupportStatus::Partial => c.partial += 1,
                SupportStatus::Unsupported => c.unsupported += 1,
            }
        }
        c
    }

    fn session(&self, id: MatchSessionId) -> Result<&Session, ApiError> {
        self.sessions.get(&id).ok_or(ApiError::UnknownSession)
    }

    fn session_mut(&mut self, id: MatchSessionId) -> Result<&mut Session, ApiError> {
        self.sessions.get_mut(&id).ok_or(ApiError::UnknownSession)
    }

    /// A live session that is not over, with `player` checked.
    fn playing(&mut self, id: MatchSessionId, player: PlayerId) -> Result<&mut Session, ApiError> {
        let s = self.session_mut(id)?;
        if s.is_over() {
            return Err(ApiError::GameOver);
        }
        s.check_player(player)?;
        Ok(s)
    }

    /// Stores `session` under a new id.
    fn insert(&mut self, session: Session) -> Result<MatchSessionId, ApiError> {
        let next = self
            .last_session
            .checked_add(1)
            .ok_or_else(|| ApiError::Internal("session ids exhausted".to_owned()))?;
        self.last_session = next;
        let id = MatchSessionId(next);
        self.sessions.insert(id, session);
        Ok(id)
    }

    /// Restores a session from untrusted bytes (R12).
    fn restore(&self, payload: &[u8]) -> Result<Session, String> {
        let wire = SessionWire::from_bytes(payload)?;
        if wire.magic != MAGIC || wire.format_version != FORMAT_VERSION {
            return Err("not a match session of this format version".to_owned());
        }
        if wire.rules_baseline != RULES_BASELINE
            || wire.dsl_version != DSL_VERSION
            || wire.prng_algorithm != ALGORITHM_ID
        {
            return Err("made by an engine with another baseline, DSL or PRNG".to_owned());
        }
        let mut cards = BTreeMap::new();
        for json in &wire.cards {
            // R11: the strict loader re-verifies every definitionHash.
            let def = CardDefinitionDSL::from_json(json.as_bytes()).map_err(|e| e.to_string())?;
            if def.support_status == SupportStatus::Verified
                && self.cards.get(&def.card_def_id) != Some(&def)
            {
                return Err("unverified session definition".into());
            }
            // REQ-ING-008, REQ-NFR-006. A save is untrusted: it gets registration's cost limit.
            super::host::check_cost_sizes(&def)?;
            if cards.insert(def.card_def_id.clone(), def).is_some() {
                return Err("a card definition is listed twice".to_owned());
            }
        }
        // The match opens without the definitions that a later edit added.
        let late = split_late_cards(wire.late_cards, &wire.edits, &mut cards)?;
        let starting_player = wire.starting_player.map(PlayerId::new);
        // The ban list was checked when the match was created; the other deck checks, the
        // card support policy included, run again on the embedded definitions.
        let mut format = wire.format.clone();
        format.banlist_ref = None;
        if wire.fork_root.is_none() {
            check_config(&format, &wire.decks, starting_player, &cards, &[])
                .map_err(|e| e.to_string())?;
        }
        let origin = Origin {
            format: wire.format,
            decks: wire.decks,
            starting_player,
            seed: wire.seed,
            cards: Arc::new(cards),
        };
        let mut session = if let Some(key) = wire.fork_root {
            let root = self
                .roots
                .get(&key)
                .ok_or("unknown search root in this engine")?;
            root.open(origin).map_err(|e| e.to_string())?
        } else {
            Session::open(origin).map_err(|e| e.to_string())?
        };
        let restore_proposal = |session: &mut Session, proposal: super::wire::ShortcutWire| {
            let until = proposal.until;
            let sequence = proposal
                .sequence
                .into_iter()
                .map(|(p, a)| (PlayerId::new(p), ChoiceResponse::from(a)))
                .collect::<Vec<_>>();
            session
                .propose(PlayerId::new(proposal.player), &sequence, until)
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        let mut late = late.into_iter().peekable();
        let mut edits = wire.edits.into_iter().peekable();
        let mut departures = wire.departures.into_iter().peekable();
        let mut shortcuts = wire.shortcuts.into_iter().peekable();
        for answer in wire.answers.into_iter().map(Some).chain([None]) {
            loop {
                if let Some((_, _, loss)) = departures
                    .next_if(|(a, e, _)| *a == session.answers.len() && *e == session.edits.len())
                {
                    // CR-074. A pending shortcut blocks edits. An unanswered
                    // cancelled proposal therefore immediately preceded its departure.
                    if let Some(proposal) = shortcuts.next_if(|p| {
                        p.at == session.answers.len()
                            && p.cancelled_by_departure == Some(session.departures.len())
                    }) {
                        restore_proposal(&mut session, proposal)?;
                    }
                    let terminal = match loss {
                        TerminalWire::Concede(id) => Terminal::Concede(PlayerId::new(id)),
                        TerminalWire::TimeoutLoss(id) => Terminal::TimeoutLoss(PlayerId::new(id)),
                    };
                    session.leave(terminal).map_err(|e| e.to_string())?;
                    if session.terminal.is_some() {
                        return Err("unexpected terminal departure".into());
                    }
                    continue;
                }
                let Some((_, json)) = edits.next_if(|(at, _)| *at == session.answers.len()) else {
                    break;
                };
                let request = serde_json::from_str(&json).map_err(|e| e.to_string())?;
                if let Some((at, defs)) = late.next_if(|(at, _)| *at == session.edits.len()) {
                    session
                        .late_cards
                        .push((at, defs.keys().cloned().collect()));
                    Arc::make_mut(&mut session.origin.cards).extend(defs);
                }
                session.edit(&request, json).map_err(|e| e.to_string())?;
            }
            if shortcuts.peek().is_some_and(|p| {
                p.at == session.answers.len() && p.cancelled_by_departure.is_none()
            }) {
                let proposal = shortcuts.next().ok_or("missing proposal")?;
                restore_proposal(&mut session, proposal)?;
            }
            if let Some(answer) = answer {
                session
                    .answer(ChoiceResponse::from(answer))
                    .map_err(|e| e.to_string())?;
            }
        }
        if departures.next().is_some() {
            return Err("out of order departure".into());
        }
        if shortcuts.next().is_some() {
            return Err("out-of-order shortcut".into());
        }
        if edits.next().is_some() || (!wire.sandboxed && session.sandbox.sandboxed()) {
            return Err("invalid sandbox history".into());
        }
        if wire.sandboxed {
            session.sandbox.latch();
        }
        if let Some(t) = wire.terminal {
            let terminal = match t {
                TerminalWire::Concede(p) => Terminal::Concede(PlayerId::new(p)),
                TerminalWire::TimeoutLoss(p) => Terminal::TimeoutLoss(PlayerId::new(p)),
            };
            let (Terminal::Concede(p) | Terminal::TimeoutLoss(p)) = terminal;
            session.check_player(p).map_err(|e| e.to_string())?;
            if session.is_over() {
                return Err("a terminal entry after the end of the game".to_owned());
            }
            session.leave(terminal).map_err(|e| e.to_string())?;
            if session.terminal.is_none() {
                return Err("nonterminal loss".into());
            }
        }
        let state = session.live.game.serialize().map_err(|e| e.to_string())?;
        if state != wire.state {
            return Err("the replayed game state differs from the recorded one".to_owned());
        }
        Ok(session)
    }
}

#[path = "sandbox.rs"]
mod sandbox;
pub(crate) use sandbox::Resume;

#[path = "fork.rs"]
mod fork;
pub use fork::ForkOptions;

impl RulesEngine {
    /// [`IRulesEngine::register_card_definitions`]. The hashes of `sealed` definitions have been
    /// checked by the caller.
    pub(super) fn register_definitions(
        &mut self,
        mut defs: Vec<CardDefinitionDSL>,
        sealed: bool,
    ) -> RegistrationReport {
        let input = crate::support::smoke::prepare_batch(&mut defs);
        let mut accepted = Vec::new();
        let mut rejected = Vec::new();
        for def in defs {
            match self.register_one(def, sealed, None) {
                Ok(id) => accepted.push(id),
                Err(e) => rejected.push(e),
            }
        }
        if !input.is_empty() {
            accepted.sort_by_key(|id| input[id]);
            rejected.sort_by_key(|issue| input[&issue.card_def_id]);
        }
        RegistrationReport {
            accepted,
            rejected,
            coverage: self.coverage(),
        }
    }

    /// Registers one definition and gives its id. The caller has checked the hash of a `sealed` one,
    /// and may have made the `trial` of its abilities.
    pub(super) fn register_one(
        &mut self,
        def: CardDefinitionDSL,
        sealed: bool,
        trial: Option<Result<(), String>>,
    ) -> Result<String, RegistrationIssue> {
        let id = def.card_def_id.clone();
        let refuse = |reason: String| RegistrationIssue {
            card_def_id: id.clone(),
            reason,
        };
        if id.is_empty() {
            return Err(refuse("the cardDefId is empty".to_owned()));
        }
        check_dsl_version(&def.dsl_version).map_err(|e| refuse(e.to_string()))?;
        // R11, R12: the hash must verify; a tampered definition is refused.
        if !sealed {
            def.verify_for_registration()
                .map_err(|e| refuse(e.to_string()))?;
        }
        if !def.valid_sticker_sheet() {
            return Err(refuse("invalid sticker sheet".into()));
        }
        if def.support_status == SupportStatus::Verified
            || def.source.verified_by.is_some()
            || def.source.origin == fineprint_dsl::card::Origin::ClientOverride
        {
            // Strict replay may resubmit a definition from this engine's registry.
            // Compare the full definition, including provenance, and never install
            // evidence or change the effective card through this path.
            if self.cards.get(&id) == Some(&def) {
                return Ok(id);
            }
            return Err(refuse(
                "submit client overrides and tests via registerCardOverrides".into(),
            ));
        }
        match self.cards.get(&id) {
            Some(existing)
                if existing.source.origin == fineprint_dsl::card::Origin::ClientOverride =>
            {
                self.refresh_override(&def).map_err(refuse)?;
            }
            Some(existing) if existing.definition_hash != def.definition_hash => {
                return Err(refuse(
                    "the cardDefId is already registered with a different definitionHash"
                        .to_owned(),
                ));
            }
            Some(_) => {}
            None => self.register_parsed(def, trial).map_err(refuse)?,
        }
        Ok(id)
    }

    fn refused(&self, e: RegistrationIssue) -> RegistrationReport {
        RegistrationReport {
            accepted: vec![],
            rejected: vec![e],
            coverage: self.coverage(),
        }
    }

    /// Takes over a checked database, unless it contradicts a registered definition.
    fn install(&mut self, db: super::artifact::CheckedDatabase) -> RegistrationReport {
        let find = |id: &String| {
            let at = db.cards.binary_search_by(|d| d.card_def_id.cmp(id)).ok()?;
            db.cards.get(at)
        };
        if !self.cards.iter().all(|(id, d)| find(id) == Some(d)) {
            return self.refused(RegistrationIssue {
                card_def_id: String::new(),
                reason: "database conflicts with registered definitions".into(),
            });
        }
        let accepted = db.cards.iter().map(|d| d.card_def_id.clone()).collect();
        self.cards = db
            .cards
            .into_iter()
            .map(|d| (d.card_def_id.clone(), d))
            .collect();
        self.evidence = db.evidence;
        self.printings = db.manifest.sets;
        self.database_loaded = true;
        RegistrationReport {
            accepted,
            rejected: vec![],
            coverage: self.coverage(),
        }
    }

    /// Whether this registered definition is a dungeon.
    pub(crate) fn is_dungeon(&self, id: &str) -> bool {
        let def = self.cards.get(id);
        def.is_some_and(|def| World::dungeon_data(def).is_some())
    }

    /// Creates the match that was created last once more, under the same id, as if the
    /// definitions `late` weren't registered yet.
    pub(crate) fn open_again(
        &mut self,
        config: MatchConfig,
        seed: u64,
        late: &std::collections::BTreeSet<&str>,
    ) -> Result<MatchSessionId, ApiError> {
        self.sessions.remove(&MatchSessionId(self.last_session));
        self.last_session = self.last_session.saturating_sub(1);
        let held: Vec<_> = late
            .iter()
            .filter_map(|&id| self.cards.remove_entry(id))
            .collect();
        let made = self.create_match(config, seed);
        self.cards.extend(held);
        made
    }

    /// A rejected sandbox command can permanently mark a session without
    /// adding an action. Restore only that flag at the recorded boundary.
    pub(crate) fn replay_sandbox_latch(&mut self, id: MatchSessionId) -> Result<(), ReplayError> {
        let s = self.session_mut(id).map_err(ReplayError::Api)?;
        if s.sandbox.sandboxed() || s.shortcut.is_some() || s.terminal.is_some() {
            return Err(ReplayError::Malformed("invalid sandbox latch".into()));
        }
        let journal = s.journal.as_mut().ok_or(ReplayError::NotRecorded)?;
        journal.sandbox_latch_at = Some(journal.actions.len());
        s.sandbox.latch();
        Ok(())
    }

    /// Every id and hash that a definition of the match has had, in the current state and before
    /// each rewind. Unlike the pins, this includes definitions with perpetual edits.
    pub(crate) fn replay_held(
        &self,
        id: MatchSessionId,
    ) -> Result<BTreeSet<(String, String)>, ReplayError> {
        let s = self.session(id).map_err(ReplayError::Api)?;
        let journal = s.journal.as_ref().ok_or(ReplayError::NotRecorded)?;
        let mut held = journal.rewound_held.clone();
        held.extend(s.live.held_definitions());
        Ok(held)
    }

    /// The pins that a header needs in any case: those of the current state, of the rewound
    /// timelines and of the listed definitions. The first exporters wrote exactly these, with
    /// these hashes. The definitions that the match made and dropped are not among them.
    pub(crate) fn replay_required(
        &self,
        id: MatchSessionId,
    ) -> Result<BTreeMap<String, String>, ReplayError> {
        let s = self.session(id).map_err(ReplayError::Api)?;
        let journal = s.journal.as_ref().ok_or(ReplayError::NotRecorded)?;
        Ok(s.live
            .definition_pins()
            .into_iter()
            .chain(s.listed_definitions())
            .chain(journal.rewound.clone())
            .collect())
    }
}

/// Pins `id` to `hash` unless it has a pin.
fn pin_first(pins: &mut BTreeMap<String, String>, id: &str, hash: &str) {
    if !pins.contains_key(id) {
        pins.insert(id.to_owned(), hash.to_owned());
    }
}

impl World {
    fn project_sheets(&self, players: &mut [crate::view::PlayerView]) {
        for (&seat, chosen) in &self.play.chosen_sheets {
            if let Some(player) = players
                .iter_mut()
                .find(|o| o.player_id == crate::view::player_wire(seat))
            {
                player
                    .sticker_sheets
                    .clone_from(&self.play.sticker_sheets[&seat]);
                player.chosen_sheets.clone_from(chosen);
                player.placed_stickers = self.placed_stickers(seat);
            }
        }
    }

    /// `cardDefId -> definitionHash` of the definitions in this state, without perpetual edits.
    /// An edit changes the definition of one card but keeps its id (docs/EXT-DIGITAL.md), so the
    /// edited hash is not the one a database has. The catalog knows every definition but the
    /// derived ones. Of those, the first card is not a copy of an edited one.
    fn definition_pins(&self) -> BTreeMap<String, String> {
        let mut pins = BTreeMap::new();
        self.add_current_pins(&mut pins);
        pins
    }

    /// Adds [`Self::definition_pins`] to `pins`, which keep the hash they have.
    fn add_current_pins(&self, pins: &mut BTreeMap<String, String>) {
        for (&card, def) in self.defs.iter() {
            let id = &def.card_def_id;
            let known = self.catalog.get(id).or_else(|| self.printed_card(card));
            pin_first(pins, id, &known.unwrap_or(def).definition_hash);
        }
    }

    /// REQ-API-005. Adds the pins of every definition that this game has or replaced to `pins`,
    /// which keep the hash they have. What was replaced is older, so it comes first.
    pub(super) fn add_pins(&self, pins: &mut BTreeMap<String, String>) {
        for (id, hash) in self.replaced_definitions() {
            pin_first(pins, id, hash);
        }
        self.add_current_pins(pins);
    }

    /// The id and hash of every definition in this state, edits included.
    fn held_definitions(&self) -> impl Iterator<Item = (String, String)> {
        self.defs
            .values()
            .map(|d| (d.card_def_id.clone(), d.definition_hash.clone()))
    }
}

impl IRulesEngine for RulesEngine {
    fn replay_checkpoint(&self, session: MatchSessionId) -> Result<Option<String>, ApiError> {
        Ok(Some(self.session(session)?.match_checkpoint()))
    }

    fn load_replay_log(
        &mut self,
        log: &ReplayLog,
        database: &[CardDefinitionDSL],
        up_to_action_index: Option<usize>,
    ) -> Result<ReplayLoadResult, ReplayError> {
        // Stage registration and playback separately from every live session.
        // This includes verification evidence and allocation of the next id.
        let mut stage = Self {
            cards: self.cards.clone(),
            evidence: self.evidence.clone(),
            ban_lists: self.ban_lists.clone(),
            last_session: self.last_session,
            ..Self::default()
        };
        let result = crate::replay::stage_replay(&mut stage, log, database, up_to_action_index)?;
        if let Some(id) = result.session {
            let session = stage.sessions.remove(&id).ok_or(ReplayError::NotRecorded)?;
            self.sessions.insert(id, session);
            self.last_session = stage.last_session;
            self.cards = stage.cards;
            self.evidence = stage.evidence;
        }
        Ok(result)
    }

    fn fork_match(
        &mut self,
        session: MatchSessionId,
        opts: ForkOptions,
    ) -> Result<MatchSessionId, ApiError> {
        self.branch(session, opts)
    }

    fn execute_sandbox_command(
        &mut self,
        session: MatchSessionId,
        request: &crate::sandbox::SandboxRequest,
    ) -> Result<StepResult, ApiError> {
        self.sandbox_command(session, request)
    }

    fn get_domain_events(
        &self,
        session: MatchSessionId,
        viewer: Viewer,
    ) -> Result<Vec<crate::view::EngineDomainEvent>, ApiError> {
        self.session(session)?.project_delta(session, viewer)
    }

    fn export_replay_log(&self, session: MatchSessionId) -> Result<ReplayLog, ReplayError> {
        let s = self
            .sessions
            .get(&session)
            .ok_or(ReplayError::NotRecorded)?;
        let journal = s.journal.as_ref().ok_or(ReplayError::NotRecorded)?;
        let info = self.engine_info();
        let definition_hashes = s.listed_definitions().chain(journal.pins.clone()).collect();
        let sandboxed = self
            .get_omniscient_state(session)
            .map_err(ReplayError::Api)?
            .sandboxed;
        Ok(ReplayLog {
            header: ReplayHeader {
                engine_version: info.engine_version,
                rules_baseline: info.rules_baseline,
                dsl_schema_version: info.dsl_schema_version,
                prng_algorithm_id: info.prng_algorithm_id,
                format: s.origin.format.clone(),
                format_hash: format_hash(&s.origin.format)?,
                definition_hashes,
                sandboxed,
            },
            seed: s.origin.seed,
            decks: s.origin.decks.clone(),
            starting_player: s.origin.starting_player,
            actions: journal.actions.clone(),
            state_hashes: journal.hashes.clone(),
            match_hashes_v1: journal.match_hashes_v1.clone(),
            sandbox_latch_at: journal.sandbox_latch_at,
            native_records: journal
                .native_archive
                .iter()
                .chain(
                    s.live
                        .game
                        .native_records()
                        .iter()
                        .skip(journal.native_start),
                )
                .cloned()
                .collect(),
        })
    }

    fn engine_info(&self) -> EngineInfo {
        EngineInfo {
            engine_version: env!("CARGO_PKG_VERSION").to_owned(),
            rules_baseline: RULES_BASELINE.to_owned(),
            dsl_schema_version: DSL_VERSION.to_owned(),
            prng_algorithm_id: ALGORITHM_ID.to_owned(),
            extensions: Vec::new(),
            rules_parity: ParityReport {
                baseline: RULES_BASELINE.to_owned(),
                level: ParityLevel::Partial,
                not_implemented: NOT_IMPLEMENTED.iter().map(|s| (*s).to_owned()).collect(),
            },
            card_coverage: self.coverage(),
        }
    }

    fn register_card_database(&mut self, db: CardDatabaseArtifact) -> RegistrationReport {
        match db {
            CardDatabaseArtifact::InMemory { cards, .. } => {
                self.database_loaded = true;
                self.register_card_definitions(cards)
            }
            CardDatabaseArtifact::Compiled(db) => match db.check() {
                Ok(db) => self.install(db),
                Err(e) => self.refused(e),
            },
            CardDatabaseArtifact::Checked(db) => self.install(*db),
        }
    }

    fn register_card_definitions(&mut self, defs: Vec<CardDefinitionDSL>) -> RegistrationReport {
        self.register_definitions(defs, false)
    }

    fn validate_deck(&self, deck: &DeckSubmission, format: &FormatConfig) -> DeckValidationResult {
        validate_deck(
            deck,
            format,
            &Catalog(&self.cards),
            &BanLists(&self.ban_lists),
        )
    }

    fn create_match(&mut self, config: MatchConfig, seed: u64) -> Result<MatchSessionId, ApiError> {
        check_config(
            &config.format,
            &config.decks,
            config.starting_player,
            &self.cards,
            &self.ban_lists,
        )?;
        let mut cards = BTreeMap::new();
        for deck in &config.decks {
            for key in deck.command_zone.iter().chain(&deck.sticker_sheets) {
                if let Some(card) = self.cards.get(key) {
                    cards.insert(key.clone(), card.clone());
                }
            }
            for entry in deck.main.iter().chain(&deck.sideboard) {
                if let Some(def) = self.cards.get(&entry.card_def_id) {
                    cards.insert(entry.card_def_id.clone(), def.clone());
                }
            }
        }
        // CR 201.4, 702.106a. Naming isn't restricted to cards in these decks.
        // Snapshot the same name catalog for every player and deterministic replay.
        let names = config.format.format_id == "intrigue";
        for def in self
            .cards
            .values()
            .filter(|d| names || World::dungeon_data(d).is_some())
        {
            cards.insert(def.card_def_id.clone(), def.clone());
        }
        if config.format.digital_extensions.enabled {
            cards.extend(self.cards.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        World::include_tokens(&mut cards, &self.cards);
        let origin = Origin {
            format: config.format,
            decks: config.decks,
            starting_player: config.starting_player,
            seed,
            cards: Arc::new(cards),
        };
        let mut session = Session::open(origin)?;
        session.journal = Some(Journal {
            pins: BTreeMap::new(),
            rewound: BTreeMap::new(),
            rewound_held: BTreeSet::new(),
            native_archive: Vec::new(),
            native_start: 0,
            actions: Vec::new(),
            hashes: vec![session.checkpoint()],
            match_hashes_v1: vec![session.match_checkpoint()],
            sandbox_latch_at: None,
        });
        session.keep_pins();
        self.insert(session)
    }

    fn propose_shortcut(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        sequence: Vec<(PlayerId, ChoiceResponse)>,
    ) -> Result<StepResult, ApiError> {
        let s = self.playing(session, player)?;
        let result = s.propose(player, &sequence, None)?;
        let until = None;
        let action = ReplayAction::ProposeShortcut {
            player,
            sequence,
            until,
        };
        s.accepted(session, player, action, result)
    }

    fn propose_shortcut_until(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        sequence: Vec<(PlayerId, ChoiceResponse)>,
        until: ShortcutUntil,
    ) -> Result<StepResult, ApiError> {
        let s = self.playing(session, player)?;
        let until = Some(until);
        let result = s.propose(player, &sequence, until)?;
        let action = ReplayAction::ProposeShortcut {
            player,
            sequence,
            until,
        };
        s.accepted(session, player, action, result)
    }

    fn submit_action(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        action: PlayerAction,
    ) -> Result<StepResult, ApiError> {
        let s = self.playing(session, player)?;
        let PlayerAction::Respond {
            request_id,
            response,
        } = action;
        let pending = s.pending().ok_or(ApiError::NoPendingChoice)?;
        if request_id != pending.request_id {
            return Err(ApiError::StaleRequest);
        }
        s.control
            .check_answerer(&pending, player)
            .map_err(|_| ApiError::NotYourChoice)?;
        if s.excluded.is_some() {
            pending
                .validate(&response)
                .map_err(ApiError::IllegalResponse)?;
        }
        let result = s.answer(response.clone())?;
        s.accepted(
            session,
            player,
            ReplayAction::Respond {
                player,
                request_id,
                response,
            },
            result,
        )
    }

    fn concede(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
    ) -> Result<StepResult, ApiError> {
        let s = self.playing(session, player)?;
        // CR 104.3a: a player may concede at any time, also while controlled (PlayerControl).
        if !s.control.can_concede(player) {
            return Err(ApiError::NotYourChoice);
        }
        let result = s.leave(Terminal::Concede(player))?;
        s.accepted(session, player, ReplayAction::Concede { player }, result)
    }

    fn submit_timeout(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
    ) -> Result<StepResult, ApiError> {
        let s = self.playing(session, player)?;
        let pending = s.pending().ok_or(ApiError::NoPendingChoice)?;
        if s.control.check_answerer(&pending, player).is_err() {
            return Err(ApiError::NoPendingChoice);
        }
        let result = match s.origin.format.timeout_policy {
            TimeoutPolicy::GameLoss => s.leave(Terminal::TimeoutLoss(player)),
            TimeoutPolicy::AutoPass | TimeoutPolicy::AutoPassThenDefaultChoice => {
                s.answer(match pending.choice_type {
                    ChoiceType::PriorityAction => ChoiceResponse::PassPriority,
                    _ => pending.default_on_timeout,
                })
            }
        }?;
        s.accepted(session, player, ReplayAction::Timeout { player }, result)
    }

    fn set_player_yields(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        yields: PriorityYieldConfig,
    ) -> Result<(), ApiError> {
        let s = self.session_mut(session)?;
        s.check_player(player)?;
        s.yields.insert(player, yields);
        Ok(())
    }

    fn get_pending_choice(
        &self,
        session: MatchSessionId,
    ) -> Result<Option<PendingChoiceRequest>, ApiError> {
        Ok(self.session(session)?.routed_pending())
    }

    fn serialize_state(&self, session: MatchSessionId) -> Result<Vec<u8>, ApiError> {
        self.session(session)?
            .to_wire()?
            .to_bytes()
            .map_err(ApiError::Internal)
    }

    fn deserialize_state(&mut self, payload: &[u8]) -> Result<MatchSessionId, ApiError> {
        let session = self.restore(payload).map_err(ApiError::CorruptState)?;
        self.insert(session)
    }

    fn get_omniscient_state(
        &self,
        session: MatchSessionId,
    ) -> Result<OmniscientGameState, ApiError> {
        let s = self.session(session)?;
        let knowledge = &s.live.play.knowledge;
        let mut view = omniscient_state(&s.view_source(session, knowledge)).map_err(internal)?;
        view.zones.ante = s.live.ante_view();
        s.live.project_sheets(&mut view.players);
        view.zones.agenda_reveals = s.live.agenda_reveals();
        Ok(view)
    }

    fn get_player_view(
        &self,
        session: MatchSessionId,
        viewer: Viewer,
    ) -> Result<RedactedGameStateView, ApiError> {
        let s = self.session(session)?;
        if let Viewer::Player(p) = viewer {
            s.check_player(p)?;
        }
        let knowledge = &s.live.play.knowledge;
        let mut view =
            project_view(&s.view_source(session, knowledge), viewer).map_err(|e| match e {
                ViewError::UnknownPlayer(_) => ApiError::UnknownPlayer,
                other => internal(other),
            })?;
        view.zones.ante = s.live.ante_view();
        s.live.project_sheets(&mut view.players);
        if let Viewer::Player(p) = viewer
            && let Some(options) = s.live.play.companion_options.get(&p)
            && let Some(owner) = view
                .players
                .iter_mut()
                .find(|o| o.player_id == crate::view::player_wire(p))
        {
            owner.designations.companion_options = options
                .iter()
                .map(|(&id, name)| (crate::view::object_wire(id), name.clone()))
                .collect();
        }
        view.zones.agenda_reveals = s.live.agenda_reveals();
        Ok(view)
    }
}

#[cfg(test)]
impl RulesEngine {
    /// Test hook: the `cardDefId`s of `player`'s library (top first) and hand (ascending ids)
    /// in the live state.
    pub(super) fn live_cards(
        &self,
        session: MatchSessionId,
        player: PlayerId,
    ) -> (Vec<String>, Vec<String>) {
        let Ok(s) = self.session(session) else {
            return (Vec::new(), Vec::new());
        };
        let w = &s.live;
        let names = |zone: crate::zones::ZoneId| -> Vec<String> {
            w.zones
                .contents(zone)
                .into_iter()
                .filter_map(|o| w.zones.object(o))
                .filter_map(|r| w.defs.get(&r.card))
                .map(|d| d.card_def_id.clone())
                .collect()
        };
        (
            names(crate::zones::ZoneId::Library(player)),
            names(crate::zones::ZoneId::Hand(player)),
        )
    }

    /// Test hook: the live turn number.
    pub(super) fn live_turn(&self, session: MatchSessionId) -> u64 {
        self.session(session)
            .map_or(0, |s| s.live.game.turn().turn_number())
    }
}
