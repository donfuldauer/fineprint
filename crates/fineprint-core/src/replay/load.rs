// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Drift detection and strict replay (REQ-API-005, SRS 13.2 `loadReplayLog`, SRS 13.5).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};

use super::codec::validate;
use super::derived::is_derived_id;
use super::types::{
    DriftEntry, DriftReport, ReplayAction, ReplayError, ReplayLoadResult, ReplayLog, format_hash,
};
use crate::api::{IRulesEngine, MatchConfig, MatchSessionId, PlayerAction, RulesEngine};
use crate::sandbox::{SandboxCommand, SandboxRequest};

/// Loads `log` on `engine` with the card `database` (SRS 13.2 `loadReplayLog`, REQ-API-005).
///
/// 1. The log's structural invariants are checked ([`ReplayError::Malformed`]).
/// 2. `up_to_action_index`: `None` replays every action; `Some(n)` replays exactly the first
///    `n` (`Some(0)`: only the created match); `n` beyond the actions is
///    [`ReplayError::IndexOutOfRange`]. Checked before drift.
/// 3. The header is compared with `engine.engine_info()` and `database` (SRS 13.5). A definition
///    whose registration trial fails is kept as `UNSUPPORTED`, with another hash. It is compared as
///    the engine keeps it, so the host supplies the definition that it registered. On any
///    drift the result carries the [`DriftReport`], `session: None` and `applied_actions: 0`,
///    and the engine is left untouched (no definition registered, no match created). There is
///    no non-strict mode: strict replay runs only on the exact pinned database. Definitions the
///    database has but the log does not name are not drift. Definitions that the engine derived
///    during the match (inline tokens, copies) are left out here, because no host can supply
///    them: their id is `inline.` and 64 lowercase hex digits, `database` does not have it and no
///    deck of the log names it.
/// 4. Otherwise any definition of `database` that the engine refuses to register is
///    [`ReplayError::DatabaseRejected`], the match is created ([`ReplayError::Api`] on error)
///    and the actions are applied; the omniscient state hash is compared with the recorded
///    checkpoint after creation and after every action ([`ReplayError::Diverged`]); an action
///    the engine refuses is [`ReplayError::ActionRejected`].
/// 5. The derived definitions of the header are compared with the ones the replayed match made.
///    Another hash is [`DriftEntry::DefinitionChanged`]. One that was never made is
///    [`DriftEntry::DefinitionMissing`] if every action was replayed; after a prefix it is listed
///    in [`ReplayLoadResult::unconfirmed_definitions`] instead. Drift found here gives the same
///    result as in step 3.
/// 6. Every definition the replayed match has now, had on a rewound timeline or lists (deck cards,
///    the Intrigue name catalog) must have a matching pin ([`ReplayError::Malformed`]). One that
///    it made and dropped, for example a token of a finished subgame, must match its pin too. If
///    the log has no pin for it, the load succeeds and lists it in
///    [`ReplayLoadResult::unpinned_definitions`]: logs exported before CR-112 lack these pins.
///
/// A changed token template is drift of the card that holds the template.
///
/// The same log replays to the same result on engines with the same trusted
/// definitions (R3). For VERIFIED cards and client overrides, preload the matching
/// compiled database with evidence or reproduce verification with the original
/// overrides and tests. A fresh engine given only matching hashes and definitions
/// rejects those cards with [`ReplayError::DatabaseRejected`].
///
/// Both registration and playback are transactional. Only a successful load
/// commits the registry and session.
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
    let derived = derived_pins(log, database);
    // The registry is a staged copy, which a refused load drops. One that the engine has already
    // lowered is registered: its own hash would now conflict with the kept one.
    let known = |def: &&CardDefinitionDSL| {
        let kept = engine.card_definition(&def.card_def_id);
        kept.is_some_and(|kept| lowered(def, kept))
    };
    let new = database.iter().filter(|d| !known(d)).cloned().collect();
    let report = engine.register_card_definitions(new);
    let drift = drift(engine, log, database, &derived)?;
    if !drift.is_empty() {
        return Ok(refused(drift));
    }
    if !report.rejected.is_empty() {
        return Err(ReplayError::DatabaseRejected(report.rejected));
    }
    let config = MatchConfig {
        format: log.header.format.clone(),
        decks: log.decks.clone(),
        starting_player: log.starting_player,
    };
    let session = open(engine, log, config)?;
    if log.sandbox_latch_at == Some(0) {
        engine.replay_sandbox_latch(session)?;
    }
    let mut hash = checkpoint(engine, session, log, 0)?;
    for (index, action) in log.actions.iter().take(n).enumerate() {
        let applied = match action {
            ReplayAction::ProposeShortcut {
                player,
                sequence,
                until: None,
            } => engine.propose_shortcut(session, *player, sequence.clone()),
            ReplayAction::ProposeShortcut {
                player,
                sequence,
                until: Some(until),
            } => engine.propose_shortcut_until(session, *player, sequence.clone(), *until),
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
    let made = &actual.header.definition_hashes;
    // An older exporter pinned an edited definition with the hash it had after the edit.
    let required = engine.replay_required(session)?;
    let mut held = engine.replay_held(session)?;
    // It pinned these hashes otherwise, where the match had another one under the same id first.
    held.extend(required.clone());
    let confirmed = |id: &str, hash: &str| held.contains(&(id.to_owned(), hash.to_owned()));
    let (derived_drift, unmade) = confirm(&derived, made, confirmed, n == len);
    if !derived_drift.is_empty() {
        return Ok(refused(derived_drift));
    }
    let mut unpinned = Vec::new();
    for (id, hash) in made {
        match log.header.definition_hashes.get(id) {
            Some(pin) if pin == hash || confirmed(id, pin) => {}
            None if !required.contains_key(id) => unpinned.push(id.clone()),
            _ => {
                return Err(ReplayError::Malformed(format!(
                    "missing or incorrect replay pin for {id}"
                )));
            }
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
        unconfirmed_definitions: unmade,
        unpinned_definitions: unpinned,
    })
}

/// The result of a load that `drift` refused.
fn refused(drift: DriftReport) -> ReplayLoadResult {
    ReplayLoadResult {
        drift,
        session: None,
        applied_actions: 0,
        state_hash: None,
        unconfirmed_definitions: Vec::new(),
        unpinned_definitions: Vec::new(),
    }
}

/// The pins of `log` that only playback can confirm: the id has the derived form, `database` does
/// not have it and no deck names it.
fn derived_pins<'a>(
    log: &'a ReplayLog,
    database: &[CardDefinitionDSL],
) -> BTreeMap<&'a str, &'a str> {
    let supplied: BTreeSet<&str> = database
        .iter()
        .map(|def| def.card_def_id.as_str())
        .chain(log.decks.iter().flat_map(|deck| {
            deck.main
                .iter()
                .chain(&deck.sideboard)
                .map(|entry| &entry.card_def_id)
                .chain(&deck.command_zone)
                .chain(&deck.sticker_sheets)
                .map(String::as_str)
        }))
        .collect();
    log.header
        .definition_hashes
        .iter()
        .map(|(id, hash)| (id.as_str(), hash.as_str()))
        .filter(|(id, _)| is_derived_id(id) && !supplied.contains(id))
        .collect()
}

/// Compares the `derived` pins with the definitions the replayed match `made`: the drift, and the
/// ids a prefix has not made yet. Both ascending by id. `held` tells whether a definition of the
/// match has had this id and hash.
fn confirm(
    derived: &BTreeMap<&str, &str>,
    made: &BTreeMap<String, String>,
    held: impl Fn(&str, &str) -> bool,
    complete: bool,
) -> (DriftReport, Vec<String>) {
    let mut entries = Vec::new();
    let mut unmade = Vec::new();
    for (&id, &recorded) in derived {
        match made.get(id) {
            Some(hash) if hash != recorded && !held(id, recorded) => {
                entries.push(DriftEntry::DefinitionChanged {
                    card_def_id: id.to_owned(),
                    recorded: recorded.to_owned(),
                    loaded: hash.clone(),
                })
            }
            Some(_) => {}
            None if complete => entries.push(DriftEntry::DefinitionMissing {
                card_def_id: id.to_owned(),
                recorded: recorded.to_owned(),
            }),
            None => unmade.push(id.to_owned()),
        }
    }
    (DriftReport { entries }, unmade)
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

/// Creates the match of `log`. A match has every dungeon that is registered when it begins, and the
/// log doesn't say which of those that a sandbox command names came later. The first state tells.
fn open(
    engine: &mut RulesEngine,
    log: &ReplayLog,
    config: MatchConfig,
) -> Result<MatchSessionId, ReplayError> {
    /// More late dungeons than anyone spawns: each doubles the number of openings to try.
    const MOST: usize = 6;
    let first = engine
        .create_match(config.clone(), log.seed)
        .map_err(ReplayError::Api)?;
    if checkpoint(engine, first, log, 0).is_ok() {
        return Ok(first);
    }
    let mut spawned = BTreeSet::new();
    for action in &log.actions {
        if let ReplayAction::Sandbox { request } = action
            && let Ok(request) = serde_json::from_str::<SandboxRequest>(request)
            && let SandboxCommand::SpawnCard { card_def_id, .. } = request.command
            && engine.is_dungeon(&card_def_id)
        {
            spawned.insert(card_def_id);
        }
    }
    let spawned: Vec<String> = spawned.into_iter().take(MOST).collect();
    for left_out in 1..1_u32 << spawned.len() {
        let late: BTreeSet<&str> = (0..)
            .zip(&spawned)
            .filter(|(i, _)| left_out >> i & 1 == 1)
            .map(|(_, id)| id.as_str())
            .collect();
        let session = engine
            .open_again(config.clone(), log.seed, &late)
            .map_err(ReplayError::Api)?;
        if checkpoint(engine, session, log, 0).is_ok() {
            return Ok(session);
        }
    }
    // The caller reports how it differs.
    engine
        .open_again(config, log.seed, &BTreeSet::new())
        .map_err(ReplayError::Api)
}

/// Whether `kept` is `def` as the engine keeps it after its registration trial failed: the same
/// definition, sealed again as unsupported (REQ-ING-008). Any other difference is a real change.
fn lowered(def: &CardDefinitionDSL, kept: &CardDefinitionDSL) -> bool {
    if kept.support_status != SupportStatus::Unsupported
        || def.definition_hash == kept.definition_hash
        || def.verify_for_registration().is_err()
    {
        return false;
    }
    let mut def = def.clone();
    def.support_status = SupportStatus::Unsupported;
    def.seal().is_ok_and(|def| def == *kept)
}

/// The drift of `log` against `engine` and `database` (SRS 13.5), in the documented order. The
/// `derived` pins are left out: [`confirm`] compares them after playback. `database` is registered
/// already.
fn drift(
    engine: &RulesEngine,
    log: &ReplayLog,
    database: &[CardDefinitionDSL],
    derived: &BTreeMap<&str, &str>,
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
    // With each supplied hash, the one it has there.
    let mut loaded: BTreeMap<&str, (&str, &str)> = BTreeMap::new();
    for def in database {
        loaded.entry(def.card_def_id.as_str()).or_insert_with(|| {
            let kept = engine.card_definition(&def.card_def_id);
            let kept = kept.filter(|kept| lowered(def, kept)).unwrap_or(def);
            (def.definition_hash.as_str(), kept.definition_hash.as_str())
        });
    }
    for (id, recorded) in &h.definition_hashes {
        if derived.contains_key(id.as_str()) {
            continue;
        }
        match loaded.get(id.as_str()) {
            None => entries.push(DriftEntry::DefinitionMissing {
                card_def_id: id.clone(),
                recorded: recorded.clone(),
            }),
            Some((_, kept)) if kept == recorded => {}
            Some((supplied, kept)) => entries.push(DriftEntry::DefinitionChanged {
                card_def_id: id.clone(),
                recorded: recorded.clone(),
                // The supplied one, unless only the trial made the difference.
                loaded: if supplied == recorded { kept } else { supplied }.to_string(),
            }),
        }
    }
    Ok(DriftReport { entries })
}
