// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The recording engine wrapper (REQ-API-005, SRS 13.2 `exportReplayLog`).

use std::collections::BTreeMap;

use fineprint_base::ids::PlayerId;
use fineprint_dsl::card::{CardDefinitionDSL, check_dsl_version};

use super::types::{ReplayAction, ReplayError, ReplayHeader, ReplayLog, format_hash};
use crate::api::{
    ApiError, CardDatabaseArtifact, EngineInfo, IRulesEngine, MatchConfig, MatchSessionId,
    OmniscientGameState, PlayerAction, PriorityYieldConfig, RedactedGameStateView,
    RegistrationReport, StepResult, Viewer,
};
use crate::choice::{ChoiceResponse, PendingChoiceRequest, ShortcutUntil};
use crate::format::{DeckSubmission, DeckValidationResult, FormatConfig};

/// The recording of one match.
#[derive(Clone, Debug)]
struct Recording {
    config: MatchConfig,
    seed: u64,
    actions: Vec<ReplayAction>,
    state_hashes: Vec<String>,
    /// The first failure to read a state hash: the recording is then incomplete and cannot be
    /// exported.
    broken: Option<ApiError>,
}

/// An [`IRulesEngine`] wrapper that records every match created through it (REQ-API-005).
///
/// Every trait method delegates to the inner engine and returns exactly its result: the
/// wrapper is observably transparent. It records:
///
/// - for `create_match` that succeeds: the configuration, the seed and the omniscient state
///   hash right after creation;
/// - for `propose_shortcut`, `submit_action`, `concede` and `submit_timeout` that succeed: the matching
///   [`ReplayAction`] and the state hash after it (a call that fails records nothing);
/// - for `register_card_definitions` / `register_card_database`: the `definitionHash` of every
///   accepted definition.
///
/// `set_player_yields` is never recorded (a replay never depends on yields, SRS 13.2), and a
/// session made by `deserialize_state` is not recorded. Card definitions registered on the
/// inner engine before it was wrapped must be passed to [`ReplayRecorder::with_definitions`].
#[derive(Debug)]
pub struct ReplayRecorder<E: IRulesEngine> {
    inner: E,
    /// `cardDefId -> definitionHash` of every definition registered through the recorder.
    definitions: BTreeMap<String, String>,
    recordings: BTreeMap<MatchSessionId, Recording>,
    /// The inner engine journals sessions it loaded transactionally.
    loaded: std::collections::BTreeSet<MatchSessionId>,
}

impl<E: IRulesEngine> ReplayRecorder<E> {
    /// Wraps `engine`; card definitions must then be registered through the recorder.
    #[must_use]
    pub fn new(engine: E) -> ReplayRecorder<E> {
        ReplayRecorder {
            inner: engine,
            definitions: BTreeMap::new(),
            recordings: BTreeMap::new(),
            loaded: Default::default(),
        }
    }

    /// Wraps `engine` on which `registered` were already registered (the first definition of
    /// an id wins, as in the engine).
    #[must_use]
    pub fn with_definitions(engine: E, registered: &[CardDefinitionDSL]) -> ReplayRecorder<E> {
        let mut r = ReplayRecorder::new(engine);
        for def in registered {
            r.definitions
                .entry(def.card_def_id.clone())
                .or_insert_with(|| def.definition_hash.clone());
        }
        r
    }

    /// The inner engine.
    #[must_use]
    pub fn engine(&self) -> &E {
        &self.inner
    }

    /// Unwraps the inner engine (the recordings are dropped).
    #[must_use]
    pub fn into_inner(self) -> E {
        self.inner
    }

    /// The replay log of `session` so far (SRS 13.2 `exportReplayLog`); also works for a
    /// finished game.
    ///
    /// # Errors
    /// [`ReplayError::NotRecorded`] for a session the recorder did not see created (an unknown
    /// id, or a session made by `deserialize_state`); [`ReplayError::MissingDefinition`] for a
    /// main-deck card never registered through the recorder; [`ReplayError::Api`] when a state
    /// read failed during the recording or now; [`ReplayError::Malformed`] when the format
    /// cannot be hashed.
    pub fn export_replay_log(&self, session: MatchSessionId) -> Result<ReplayLog, ReplayError> {
        if self.loaded.contains(&session) {
            return self.inner.export_replay_log(session);
        }
        let rec = self
            .recordings
            .get(&session)
            .ok_or(ReplayError::NotRecorded)?;
        if let Some(e) = &rec.broken {
            return Err(ReplayError::Api(e.clone()));
        }
        let info = self.inner.engine_info();
        // Retain the wrapper registration contract, then include dynamically created cards.
        let mut definition_hashes = BTreeMap::new();
        for entry in rec.config.decks.iter().flat_map(|d| &d.main) {
            let hash = self
                .definitions
                .get(&entry.card_def_id)
                .ok_or_else(|| ReplayError::MissingDefinition(entry.card_def_id.clone()))?;
            definition_hashes.insert(entry.card_def_id.clone(), hash.clone());
        }
        let native = self.inner.export_replay_log(session)?;
        let native_records = native.native_records;
        let match_hashes_v1 = native.match_hashes_v1;
        let sandbox_latch_at = native.sandbox_latch_at;
        let sandboxed = native.header.sandboxed;
        definition_hashes.extend(native.header.definition_hashes);
        Ok(ReplayLog {
            header: ReplayHeader {
                engine_version: info.engine_version,
                rules_baseline: info.rules_baseline,
                dsl_schema_version: info.dsl_schema_version,
                prng_algorithm_id: info.prng_algorithm_id,
                format: rec.config.format.clone(),
                format_hash: format_hash(&rec.config.format)?,
                definition_hashes,
                sandboxed,
            },
            seed: rec.seed,
            decks: rec.config.decks.clone(),
            starting_player: rec.config.starting_player,
            actions: rec.actions.clone(),
            state_hashes: rec.state_hashes.clone(),
            native_records,
            match_hashes_v1,
            sandbox_latch_at,
        })
    }

    /// Remembers the hashes of the accepted definitions of one registration call.
    ///
    /// For each accepted id not known yet, the hash is the one of the first submitted
    /// definition of that id the engine could have accepted (a supported DSL version and a
    /// verifying hash), which is the one the engine keeps.
    fn remember(
        &mut self,
        submitted: &BTreeMap<String, (String, bool)>,
        report: &RegistrationReport,
    ) {
        for id in &report.accepted {
            if !self.definitions.contains_key(id)
                && let Some((hash, _)) = submitted.get(id)
            {
                self.definitions.insert(id.clone(), hash.clone());
            }
        }
    }

    /// Appends `action` and the state hash after it to the recording of `session`.
    fn record(&mut self, session: MatchSessionId, action: ReplayAction) {
        let hash = self
            .inner
            .get_omniscient_state(session)
            .map(|s| s.state_hash);
        if let Some(rec) = self.recordings.get_mut(&session) {
            rec.actions.push(action);
            match hash {
                Ok(h) => rec.state_hashes.push(h),
                Err(e) => {
                    rec.broken.get_or_insert(e);
                }
            }
        }
    }
}

/// Index the first plausible definition per id, falling back to the first
/// submitted value if none could be verified.
fn submitted(defs: &[CardDefinitionDSL]) -> BTreeMap<String, (String, bool)> {
    let mut index = BTreeMap::new();
    for d in defs {
        let slot = index
            .entry(d.card_def_id.clone())
            .or_insert_with(|| (d.definition_hash.clone(), false));
        if !slot.1 && check_dsl_version(&d.dsl_version).is_ok() && d.verify_hash().is_ok() {
            *slot = (d.definition_hash.clone(), true);
        }
    }
    index
}

impl<E: IRulesEngine> IRulesEngine for ReplayRecorder<E> {
    fn replay_checkpoint(&self, session: MatchSessionId) -> Result<Option<String>, ApiError> {
        self.inner.replay_checkpoint(session)
    }

    fn load_replay_log(
        &mut self,
        log: &ReplayLog,
        database: &[CardDefinitionDSL],
        up_to_action_index: Option<usize>,
    ) -> Result<super::ReplayLoadResult, ReplayError> {
        let result = self
            .inner
            .load_replay_log(log, database, up_to_action_index)?;
        if let Some(id) = result.session {
            self.loaded.insert(id);
            for def in database {
                self.definitions
                    .entry(def.card_def_id.clone())
                    .or_insert_with(|| def.definition_hash.clone());
            }
        }
        Ok(result)
    }

    fn fork_match(
        &mut self,
        session: MatchSessionId,
        opts: crate::api::ForkOptions,
    ) -> Result<MatchSessionId, ApiError> {
        self.inner.fork_match(session, opts)
    }

    fn export_replay_log(&self, session: MatchSessionId) -> Result<ReplayLog, ReplayError> {
        ReplayRecorder::export_replay_log(self, session)
    }

    fn engine_info(&self) -> EngineInfo {
        self.inner.engine_info()
    }

    fn register_card_database(&mut self, db: CardDatabaseArtifact) -> RegistrationReport {
        let seen = match &db {
            CardDatabaseArtifact::InMemory { cards, .. } => submitted(cards),
            // Reading the file has checked these hashes.
            _ => (db.cards().iter())
                .map(|d| (d.card_def_id.clone(), (d.definition_hash.clone(), true)))
                .collect(),
        };
        let report = self.inner.register_card_database(db);
        self.remember(&seen, &report);
        report
    }

    fn register_card_definitions(&mut self, defs: Vec<CardDefinitionDSL>) -> RegistrationReport {
        let seen = submitted(&defs);
        let report = self.inner.register_card_definitions(defs);
        self.remember(&seen, &report);
        report
    }

    fn validate_deck(&self, deck: &DeckSubmission, format: &FormatConfig) -> DeckValidationResult {
        self.inner.validate_deck(deck, format)
    }

    fn create_match(&mut self, config: MatchConfig, seed: u64) -> Result<MatchSessionId, ApiError> {
        let kept = config.clone();
        let id = self.inner.create_match(config, seed)?;
        let (state_hashes, broken) = match self.inner.get_omniscient_state(id) {
            Ok(s) => (vec![s.state_hash], None),
            Err(e) => (Vec::new(), Some(e)),
        };
        self.recordings.insert(
            id,
            Recording {
                config: kept,
                seed,
                actions: Vec::new(),
                state_hashes,
                broken,
            },
        );
        Ok(id)
    }

    fn propose_shortcut(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        sequence: Vec<(PlayerId, ChoiceResponse)>,
    ) -> Result<StepResult, ApiError> {
        let result = self
            .inner
            .propose_shortcut(session, player, sequence.clone())?;
        let until = None;
        let action = ReplayAction::ProposeShortcut {
            player,
            sequence,
            until,
        };
        self.record(session, action);
        Ok(result)
    }

    fn propose_shortcut_until(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        sequence: Vec<(PlayerId, ChoiceResponse)>,
        until: ShortcutUntil,
    ) -> Result<StepResult, ApiError> {
        let steps = sequence.clone();
        let result = self
            .inner
            .propose_shortcut_until(session, player, steps, until)?;
        let until = Some(until);
        let action = ReplayAction::ProposeShortcut {
            player,
            sequence,
            until,
        };
        self.record(session, action);
        Ok(result)
    }

    fn submit_action(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        action: PlayerAction,
    ) -> Result<StepResult, ApiError> {
        let PlayerAction::Respond {
            request_id,
            response,
        } = &action;
        let recorded = ReplayAction::Respond {
            player,
            request_id: *request_id,
            response: response.clone(),
        };
        let result = self.inner.submit_action(session, player, action)?;
        self.record(session, recorded);
        Ok(result)
    }

    fn execute_sandbox_command(
        &mut self,
        session: MatchSessionId,
        request: &crate::sandbox::SandboxRequest,
    ) -> Result<StepResult, ApiError> {
        // R12. The text is written before the engine sees the command.
        request
            .command
            .check_nesting()
            .map_err(|e| ApiError::IllegalResponse(e.to_string()))?;
        let json =
            serde_json::to_string(request).map_err(|e| ApiError::IllegalResponse(e.to_string()))?;
        let result = self.inner.execute_sandbox_command(session, request)?;
        self.record(session, ReplayAction::Sandbox { request: json });
        Ok(result)
    }

    fn concede(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
    ) -> Result<StepResult, ApiError> {
        let result = self.inner.concede(session, player)?;
        self.record(session, ReplayAction::Concede { player });
        Ok(result)
    }

    fn submit_timeout(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
    ) -> Result<StepResult, ApiError> {
        let result = self.inner.submit_timeout(session, player)?;
        self.record(session, ReplayAction::Timeout { player });
        Ok(result)
    }

    fn set_player_yields(
        &mut self,
        session: MatchSessionId,
        player: PlayerId,
        yields: PriorityYieldConfig,
    ) -> Result<(), ApiError> {
        // Never recorded: a replay never depends on yield settings (SRS 13.2).
        self.inner.set_player_yields(session, player, yields)
    }

    fn get_pending_choice(
        &self,
        session: MatchSessionId,
    ) -> Result<Option<PendingChoiceRequest>, ApiError> {
        self.inner.get_pending_choice(session)
    }

    fn serialize_state(&self, session: MatchSessionId) -> Result<Vec<u8>, ApiError> {
        self.inner.serialize_state(session)
    }

    fn deserialize_state(&mut self, payload: &[u8]) -> Result<MatchSessionId, ApiError> {
        // A restored session has no recorded origin here: it is not recorded.
        self.inner.deserialize_state(payload)
    }

    fn get_omniscient_state(
        &self,
        session: MatchSessionId,
    ) -> Result<OmniscientGameState, ApiError> {
        self.inner.get_omniscient_state(session)
    }

    fn get_domain_events(
        &self,
        session: MatchSessionId,
        viewer: Viewer,
    ) -> Result<Vec<crate::view::EngineDomainEvent>, ApiError> {
        self.inner.get_domain_events(session, viewer)
    }

    fn get_player_view(
        &self,
        session: MatchSessionId,
        viewer: Viewer,
    ) -> Result<RedactedGameStateView, ApiError> {
        self.inner.get_player_view(session, viewer)
    }
}

impl ReplayRecorder<crate::api::RulesEngine> {
    /// Apply overrides before creating matches, keeping replay header hashes in sync.
    /// Rejecting updates after recording starts avoids changing the pinned database.
    pub fn register_card_overrides(
        &mut self,
        changes: Vec<crate::support::CardOverride>,
    ) -> Result<RegistrationReport, ReplayError> {
        if !self.recordings.is_empty() {
            return Err(ReplayError::Malformed(
                "register overrides before starting a match".into(),
            ));
        }
        let report = self.inner.register_card_overrides(changes);
        for id in &report.accepted {
            if let Some(def) = self.inner.card_definition(id) {
                self.definitions
                    .insert(id.clone(), def.definition_hash.clone());
            }
        }
        Ok(report)
    }
}

impl ReplayRecorder<crate::api::RulesEngine> {
    /// Forward a host-supplied versioned ban list to deck validation.
    pub fn register_ban_list(&mut self, list: crate::format::BanList) {
        self.inner.register_ban_list(list);
    }
}

// REQ-API-005. Model an inner session with a readable state but no journal.
#[test]
fn req_api_005_export_needs_inner_journal() {
    let (mut e, id, _) = super::test_support::recorded(1, 13);
    let bytes = e.serialize_state(id).unwrap();
    let restored = e.deserialize_state(&bytes).unwrap();
    let recording = e.recordings.remove(&id).unwrap();
    e.recordings.insert(restored, recording);
    assert!(e.get_omniscient_state(restored).is_ok());
    assert_eq!(e.export_replay_log(restored), Err(ReplayError::NotRecorded));
}
