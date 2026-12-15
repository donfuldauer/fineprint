// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Drift detection and strict replay (REQ-API-005, SRS 13.2 `loadReplayLog`, SRS 13.5).

use std::collections::BTreeMap;

use fineprint_dsl::card::CardDefinitionDSL;

use super::codec::validate;
use super::types::{
    DriftEntry, DriftReport, ReplayAction, ReplayError, ReplayLoadResult, ReplayLog, format_hash,
};
use crate::api::{IRulesEngine, MatchConfig, MatchSessionId, PlayerAction};

/// Loads `log` on `engine` with the card `database` (SRS 13.2 `loadReplayLog`, REQ-API-005).
///
/// 1. The log's structural invariants are checked ([`ReplayError::Malformed`]).
/// 2. `up_to_action_index`: `None` replays every action; `Some(n)` replays exactly the first
///    `n` (`Some(0)`: only the created match); `n` beyond the actions is
///    [`ReplayError::IndexOutOfRange`]. Checked before drift.
/// 3. The header is compared with `engine.engine_info()` and `database` (SRS 13.5). On any
///    drift the result carries the [`DriftReport`], `session: None` and `applied_actions: 0`,
///    and the engine is left untouched (no definition registered, no match created). There is
///    no non-strict mode: strict replay runs only on the exact pinned database. Definitions the
///    database has but the log does not name are not drift.
/// 4. Otherwise `database` is registered (any refused definition is
///    [`ReplayError::DatabaseRejected`]), the match is created ([`ReplayError::Api`] on error)
///    and the actions are applied; the omniscient state hash is compared with the recorded
///    checkpoint after creation and after every action ([`ReplayError::Diverged`]); an action
///    the engine refuses is [`ReplayError::ActionRejected`].
///
/// The same log replays to the same result on engines with the same trusted
/// definitions (R3). For VERIFIED cards and client overrides, preload the matching
/// compiled database with evidence or reproduce verification with the original
/// overrides and tests. A fresh engine given only matching hashes and definitions
/// rejects those cards with [`ReplayError::DatabaseRejected`].
///
/// Both registration and playback are transactional. Only a successful load
/// commits the registry and session. Every required definition through the
/// requested prefix must have a matching pin, including deck validation inputs
/// and the Conspiracy name catalog.
///
/// # Errors
/// As listed above.
pub fn load_replay_log<E: IRulesEngine + ?Sized>(
    engine: &mut E,
    log: &ReplayLog,
    database: &[CardDefinitionDSL],
    up_to_action_index: Option<usize>,
) -> Result<ReplayLoadResult, ReplayError> {
    engine.load_replay_log(log, database, up_to_action_index)
}

/// Runs only on the staged registry and fresh session table.
pub(crate) fn stage_replay(
    engine: &mut crate::api::RulesEngine,
    log: &ReplayLog,
    database: &[CardDefinitionDSL],
    up_to_action_index: Option<usize>,
) -> Result<ReplayLoadResult, ReplayError> {
    validate(log)?;
    let len = log.actions.len();
    let n = match up_to_action_index {
        None => len,
        Some(n) if n <= len => n,
        Some(n) => return Err(ReplayError::IndexOutOfRange { index: n, len }),
    };
    let drift = drift(engine, log, database)?;
    if !drift.is_empty() {
        return Ok(ReplayLoadResult {
            drift,
            session: None,
            applied_actions: 0,
            state_hash: None,
        });
    }
    let report = engine.register_card_definitions(database.to_vec());
    if !report.rejected.is_empty() {
        return Err(ReplayError::DatabaseRejected(report.rejected));
    }
    let config = MatchConfig {
        format: log.header.format.clone(),
        decks: log.decks.clone(),
        starting_player: log.starting_player,
    };
    let session = engine
        .create_match(config, log.seed)
        .map_err(ReplayError::Api)?;
    if log.sandbox_latch_at == Some(0) {
        engine.replay_sandbox_latch(session)?;
    }
    let mut hash = checkpoint(engine, session, log, 0)?;
    for (index, action) in log.actions.iter().take(n).enumerate() {
        let applied = match action {
            ReplayAction::ProposeShortcut { player, sequence } => {
                engine.propose_shortcut(session, *player, sequence.clone())
            }
            ReplayAction::Respond {
                player,
                request_id,
                response,
            } => engine.submit_action(
                session,
                *player,
                PlayerAction::Respond {
                    request_id: *request_id,
                    response: response.clone(),
                },
            ),
            ReplayAction::Sandbox { request } => serde_json::from_str(request)
                .map_err(|e| crate::api::ApiError::IllegalResponse(e.to_string()))
                .and_then(|req| engine.execute_sandbox_command(session, &req)),
            ReplayAction::Concede { player } => engine.concede(session, *player),
            ReplayAction::Timeout { player } => engine.submit_timeout(session, *player),
        };
        applied.map_err(|error| ReplayError::ActionRejected { index, error })?;
        if log.sandbox_latch_at == Some(index + 1) {
            engine.replay_sandbox_latch(session)?;
        }
        hash = checkpoint(engine, session, log, index + 1)?;
    }
    let actual = engine.export_replay_log(session)?;
    for (id, hash) in &actual.header.definition_hashes {
        if log.header.definition_hashes.get(id) != Some(hash) {
            return Err(ReplayError::Malformed(format!(
                "missing or incorrect replay pin for {id}"
            )));
        }
    }
    if n == len {
        if actual.header.sandboxed != log.header.sandboxed {
            return Err(ReplayError::Malformed("sandbox status mismatch".into()));
        }
        if actual.native_records != log.native_records {
            return Err(ReplayError::Malformed("native journal mismatch".into()));
        }
    }
    Ok(ReplayLoadResult {
        drift,
        session: Some(session),
        applied_actions: n,
        state_hash: Some(hash),
    })
}

/// The omniscient state hash after `applied` actions, checked against the recorded one.
fn checkpoint<E: IRulesEngine + ?Sized>(
    engine: &E,
    session: MatchSessionId,
    log: &ReplayLog,
    applied: usize,
) -> Result<String, ReplayError> {
    let actual = engine
        .get_omniscient_state(session)
        .map_err(ReplayError::Api)?
        .state_hash;
    let expected = log.state_hashes.get(applied).cloned().unwrap_or_default();
    if actual != expected {
        return Err(ReplayError::Diverged {
            applied,
            expected,
            actual,
        });
    }
    if let Some(expected) = log.match_hashes_v1.get(applied) {
        let trusted = engine
            .replay_checkpoint(session)
            .map_err(ReplayError::Api)?
            .ok_or_else(|| ReplayError::Malformed("V1 match checkpoints unavailable".into()))?;
        if trusted != *expected {
            return Err(ReplayError::Diverged {
                applied,
                expected: expected.clone(),
                actual: trusted,
            });
        }
    }
    Ok(actual)
}

/// The drift of `log` against `engine` and `database` (SRS 13.5), in the documented order.
fn drift<E: IRulesEngine + ?Sized>(
    engine: &E,
    log: &ReplayLog,
    database: &[CardDefinitionDSL],
) -> Result<DriftReport, ReplayError> {
    let h = &log.header;
    let info = engine.engine_info();
    let mut entries = Vec::new();
    if h.engine_version != info.engine_version {
        entries.push(DriftEntry::EngineVersion {
            recorded: h.engine_version.clone(),
            current: info.engine_version,
        });
    }
    if h.rules_baseline != info.rules_baseline {
        entries.push(DriftEntry::RulesBaseline {
            recorded: h.rules_baseline.clone(),
            current: info.rules_baseline,
        });
    }
    if h.dsl_schema_version != info.dsl_schema_version {
        entries.push(DriftEntry::DslSchemaVersion {
            recorded: h.dsl_schema_version.clone(),
            current: info.dsl_schema_version,
        });
    }
    if h.prng_algorithm_id != info.prng_algorithm_id {
        entries.push(DriftEntry::PrngAlgorithm {
            recorded: h.prng_algorithm_id.clone(),
            current: info.prng_algorithm_id,
        });
    }
    let computed = format_hash(&h.format)?;
    if h.format_hash != computed {
        entries.push(DriftEntry::FormatHash {
            recorded: h.format_hash.clone(),
            computed,
        });
    }
    // The first definition of an id in the database is the one the engine keeps.
    let mut loaded: BTreeMap<&str, &str> = BTreeMap::new();
    for def in database {
        loaded
            .entry(def.card_def_id.as_str())
            .or_insert(def.definition_hash.as_str());
    }
    for (id, recorded) in &h.definition_hashes {
        match loaded.get(id.as_str()) {
            None => entries.push(DriftEntry::DefinitionMissing {
                card_def_id: id.clone(),
                recorded: recorded.clone(),
            }),
            Some(hash) if *hash != recorded => entries.push(DriftEntry::DefinitionChanged {
                card_def_id: id.clone(),
                recorded: recorded.clone(),
                loaded: (*hash).to_owned(),
            }),
            Some(_) => {}
        }
    }
    Ok(DriftReport { entries })
}
