// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of drift detection and strict replay (REQ-API-005).

use super::test_support::{BLUE, GREEN, P1, P2, RED, changed, defs, recorded};
use super::{
    DriftEntry, DriftReport, ReplayAction, ReplayError, ReplayLoadResult, ReplayLog,
    load_replay_log,
};
use crate::api::{ApiError, IRulesEngine, MatchSessionId, RulesEngine};
use crate::choice::{ChoiceResponse, RequestId};

/// A recorded game played to its end.
fn full() -> ReplayLog {
    let (_, _, log) = recorded(10_000, 21);
    assert!(log.actions.len() > 10, "{}", log.actions.len());
    log
}

/// Whether `engine` was left untouched: no session, no definition.
fn untouched(engine: &RulesEngine) -> bool {
    engine.get_pending_choice(MatchSessionId(1)) == Err(ApiError::UnknownSession)
        && engine.coverage().cards_total == 0
}

/// REQ-API-005: a recorded game replays to the identical final hash, also after encode and
/// decode, on ten fresh engines, with identical results each time (R3).
#[test]
fn req_api_005_replay_reaches_identical_final_hash() {
    let (rec, id, log) = recorded(10_000, 21);
    let live = rec.get_omniscient_state(id).expect("state").state_hash;
    assert_eq!(log.final_state_hash(), live);
    let decoded = ReplayLog::decode(&log.encode().expect("encodes")).expect("decodes");
    assert_eq!(decoded, log);
    let mut first: Option<ReplayLoadResult> = None;
    for _ in 0..10 {
        let mut engine = RulesEngine::new();
        let result = load_replay_log(&mut engine, &decoded, &defs(), None).expect("replays");
        assert!(result.drift.is_empty());
        assert_eq!(result.session, Some(MatchSessionId(1)));
        assert_eq!(result.applied_actions, log.actions.len());
        assert_eq!(result.state_hash.as_deref(), Some(live.as_str()));
        assert_eq!(
            engine.serialize_state(MatchSessionId(1)),
            rec.serialize_state(id)
        );
        match &first {
            Some(f) => assert_eq!(f, &result),
            None => first = Some(result),
        }
    }
}

/// REQ-API-005: `up_to_action_index` None, 0, middle, last and last + 1.
#[test]
fn req_api_005_up_to_action_index() {
    let log = full();
    let len = log.actions.len();
    for (up_to, applied) in [
        (None, len),
        (Some(0), 0),
        (Some(len / 2), len / 2),
        (Some(len), len),
    ] {
        let mut engine = RulesEngine::new();
        let r = load_replay_log(&mut engine, &log, &defs(), up_to).expect("replays");
        assert_eq!(r.applied_actions, applied);
        assert_eq!(
            r.state_hash.as_deref(),
            Some(log.state_hashes[applied].as_str())
        );
        assert!(r.session.is_some());
    }
    let mut engine = RulesEngine::new();
    assert_eq!(
        load_replay_log(&mut engine, &log, &defs(), Some(len + 1)),
        Err(ReplayError::IndexOutOfRange {
            index: len + 1,
            len
        })
    );
    // Checked before drift.
    let mut drifted = log.clone();
    drifted.header.engine_version = "9.9.9".to_owned();
    assert_eq!(
        load_replay_log(&mut engine, &drifted, &defs(), Some(len + 1)),
        Err(ReplayError::IndexOutOfRange {
            index: len + 1,
            len
        })
    );
    assert!(untouched(&engine));
}

/// Loads `log` with `database` on a fresh engine and expects exactly `entries` and an
/// untouched engine.
fn expect_drift(
    log: &ReplayLog,
    database: &[fineprint_dsl::card::CardDefinitionDSL],
    entries: Vec<DriftEntry>,
) {
    let mut engine = RulesEngine::new();
    let r = load_replay_log(&mut engine, log, database, None).expect("loads");
    assert_eq!(
        r,
        ReplayLoadResult {
            drift: DriftReport { entries },
            session: None,
            applied_actions: 0,
            state_hash: None,
        }
    );
    assert!(untouched(&engine));
}

/// REQ-API-005: each drift kind produces exactly its entry, refuses strict replay and leaves
/// the engine untouched; all kinds together come in the documented order.
#[test]
fn req_api_005_drift_entries() {
    let (rec, _, log) = recorded(6, 4);
    let info = rec.engine_info();
    let current = defs();
    let hash_of = |id: &str| {
        current
            .iter()
            .find(|d| d.card_def_id == id)
            .expect("fixture")
            .definition_hash
            .clone()
    };
    let mut l = log.clone();
    l.header.engine_version = "0.0.1-old".to_owned();
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::EngineVersion {
            recorded: "0.0.1-old".to_owned(),
            current: info.engine_version.clone(),
        }],
    );
    let mut l = log.clone();
    l.header.rules_baseline = "CR-OLD".to_owned();
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::RulesBaseline {
            recorded: "CR-OLD".to_owned(),
            current: info.rules_baseline.clone(),
        }],
    );
    let mut l = log.clone();
    l.header.dsl_schema_version = "0.1.0".to_owned();
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::DslSchemaVersion {
            recorded: "0.1.0".to_owned(),
            current: info.dsl_schema_version.clone(),
        }],
    );
    let mut l = log.clone();
    l.header.prng_algorithm_id = "other-prng".to_owned();
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::PrngAlgorithm {
            recorded: "other-prng".to_owned(),
            current: info.prng_algorithm_id.clone(),
        }],
    );
    let mut l = log.clone();
    let stale = format!("sha256:{}", "0".repeat(64));
    l.header.format_hash = stale.clone();
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::FormatHash {
            recorded: stale.clone(),
            computed: log.header.format_hash.clone(),
        }],
    );
    // The format edited without its hash.
    let mut l = log.clone();
    l.header.format.starting_life = 7;
    let computed = super::format_hash(&l.header.format).expect("hash");
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::FormatHash {
            recorded: log.header.format_hash.clone(),
            computed,
        }],
    );
    // A changed definition.
    let green2 = changed(GREEN);
    let swapped: Vec<_> = defs()
        .into_iter()
        .map(|d| {
            if d.card_def_id == GREEN {
                green2.clone()
            } else {
                d
            }
        })
        .collect();
    expect_drift(
        &log,
        &swapped,
        vec![DriftEntry::DefinitionChanged {
            card_def_id: GREEN.to_owned(),
            recorded: hash_of(GREEN),
            loaded: green2.definition_hash.clone(),
        }],
    );
    // A missing definition.
    let without_red: Vec<_> = defs()
        .into_iter()
        .filter(|d| d.card_def_id != RED)
        .collect();
    expect_drift(
        &log,
        &without_red,
        vec![DriftEntry::DefinitionMissing {
            card_def_id: RED.to_owned(),
            recorded: hash_of(RED),
        }],
    );
    // Everything at once, in order.
    let mut l = log.clone();
    l.header.engine_version = "a".to_owned();
    l.header.rules_baseline = "b".to_owned();
    l.header.dsl_schema_version = "c".to_owned();
    l.header.prng_algorithm_id = "d".to_owned();
    l.header.format_hash = stale.clone();
    let only_blue: Vec<_> = vec![green2.clone()]
        .into_iter()
        .chain(defs().into_iter().filter(|d| d.card_def_id == BLUE))
        .collect();
    let mut engine = RulesEngine::new();
    let r = load_replay_log(&mut engine, &l, &only_blue, None).expect("loads");
    let kinds: Vec<&str> = r
        .drift
        .entries
        .iter()
        .map(|e| match e {
            DriftEntry::EngineVersion { .. } => "engine",
            DriftEntry::RulesBaseline { .. } => "baseline",
            DriftEntry::DslSchemaVersion { .. } => "dsl",
            DriftEntry::PrngAlgorithm { .. } => "prng",
            DriftEntry::FormatHash { .. } => "format",
            DriftEntry::DefinitionChanged { card_def_id, .. } => {
                assert_eq!(card_def_id, GREEN);
                "changed"
            }
            DriftEntry::DefinitionMissing { card_def_id, .. } => {
                assert_eq!(card_def_id, RED);
                "missing"
            }
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "engine", "baseline", "dsl", "prng", "format", "changed", "missing"
        ]
    );
    assert!(r.drift.to_string().contains("missing from the database"));
    assert!(untouched(&engine));
    // The exact pinned database, plus an extra definition the log does not name: no drift.
    let mut engine = RulesEngine::new();
    let mut db = defs();
    let mut extra = db[0].clone();
    extra.card_def_id = "test.extra".into();
    db.push(extra.seal().unwrap());
    let r = load_replay_log(&mut engine, &log, &db, None).expect("replays");
    assert!(r.drift.is_empty());
    assert_eq!(r.drift.to_string(), "no drift");
    assert_eq!(r.state_hash.as_deref(), Some(log.final_state_hash()));
}

/// REQ-API-005, R11: a tampered definition in the database is refused by the engine.
#[test]
fn req_api_005_database_rejected() {
    let log = full();
    let mut tampered = defs();
    let blue = tampered
        .iter_mut()
        .find(|d| d.card_def_id == BLUE)
        .expect("fixture");
    blue.faces[0].name.push('x');
    let mut engine = RulesEngine::new();
    match load_replay_log(&mut engine, &log, &tampered, None) {
        Err(ReplayError::DatabaseRejected(issues)) => {
            assert_eq!(issues.len(), 1);
            assert_eq!(issues[0].card_def_id, BLUE);
        }
        other => panic!("{other:?}"),
    }
    assert!(untouched(&engine));
}

/// REQ-API-005: a tampered checkpoint is `Diverged` at its index; a tampered action is
/// `ActionRejected` or `Diverged`; a log the engine cannot create is `Api`; an invalid log is
/// `Malformed`.
#[test]
fn req_api_005_divergence_and_rejection() {
    let log = full();
    let other = format!("0x{}", "1".repeat(64));
    for at in [0, 1, log.actions.len()] {
        let mut l = log.clone();
        l.state_hashes[at] = other.clone();
        let mut engine = RulesEngine::new();
        assert_eq!(
            load_replay_log(&mut engine, &l, &defs(), None),
            Err(ReplayError::Diverged {
                applied: at,
                expected: other.clone(),
                actual: log.state_hashes[at].clone(),
            })
        );
        assert!(untouched(&engine));
    }
    // A checkpoint beyond `up_to` is not checked.
    let mut l = log.clone();
    l.state_hashes[3] = other.clone();
    let mut engine = RulesEngine::new();
    assert!(load_replay_log(&mut engine, &l, &defs(), Some(2)).is_ok());
    // A stale request id.
    let mut l = log.clone();
    if let ReplayAction::Respond { request_id, .. } = &mut l.actions[2] {
        *request_id = RequestId::new(request_id.get() + 50);
    } else {
        panic!("action 2 is an answer");
    }
    let mut engine = RulesEngine::new();
    assert_eq!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::ActionRejected {
            index: 2,
            error: ApiError::StaleRequest
        })
    );
    // A concession inserted: accepted by the engine, then the checkpoint differs.
    let mut l = log.clone();
    l.actions[3] = ReplayAction::Concede { player: P2 };
    let mut engine = RulesEngine::new();
    assert!(matches!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::Diverged { applied: 4, .. })
    ));
    // A timeout by the wrong player.
    let mut l = log.clone();
    let chooser = match &l.actions[1] {
        ReplayAction::Respond { player, .. } => *player,
        _ => panic!("action 1 is an answer"),
    };
    l.actions[1] = ReplayAction::Timeout {
        player: if chooser == P1 { P2 } else { P1 },
    };
    let mut engine = RulesEngine::new();
    assert_eq!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::ActionRejected {
            index: 1,
            error: ApiError::NoPendingChoice
        })
    );
    // An illegal response.
    let mut l = log.clone();
    if let ReplayAction::Respond { response, .. } = &mut l.actions[0] {
        *response = ChoiceResponse::Yes;
    }
    let mut engine = RulesEngine::new();
    assert!(matches!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::ActionRejected { index: 0, .. })
    ));
    // The match cannot be created (one deck only).
    let mut l = log.clone();
    l.decks.pop();
    let mut engine = RulesEngine::new();
    assert_eq!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::Api(ApiError::UnsupportedPlayerCount))
    );
    // A structurally invalid log.
    let mut l = log;
    l.state_hashes.pop();
    let mut engine = RulesEngine::new();
    assert!(matches!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::Malformed(_))
    ));
    assert!(untouched(&engine));
}

// REQ-API-005. Both instantiated cards and sideboard-only validation inputs are pinned.
#[test]
fn req_api_005_incomplete_pins_are_transactional() {
    let (_, _, log) = recorded(4, 13);
    for missing in [GREEN, BLUE] {
        let mut bad = log.clone();
        assert!(bad.header.definition_hashes.remove(missing).is_some());
        for prefix in [Some(0), None] {
            let mut engine = RulesEngine::new();
            assert!(matches!(
                engine.load_replay_log(&bad, &defs(), prefix),
                Err(ReplayError::Malformed(_))
            ));
            assert!(untouched(&engine));
            assert_eq!(
                engine
                    .load_replay_log(&log, &defs(), prefix)
                    .unwrap()
                    .session,
                Some(MatchSessionId(1))
            );
        }
    }
}

// REQ-API-005. CR 201.4, 702.106a. Additional names can change a pending default.
#[test]
fn req_api_005_prefix_pins_name_catalog() {
    use super::test_support::{config, engine};
    let mut cfg = config(crate::format::TimeoutPolicy::AutoPass);
    cfg.format.format_id = "conspiracy".into();
    cfg.decks[1].sideboard.clear();
    let mut e = engine();
    let id = e.create_match(cfg, 11).unwrap();
    let log = e.export_replay_log(id).unwrap();
    assert!(log.header.definition_hashes.contains_key(BLUE));
    let mut db = defs();
    let mut extra = db[0].clone();
    extra.card_def_id = "test.extra".into();
    extra.faces[0].name = "A".into();
    db.push(extra.seal().unwrap());
    let mut fresh = RulesEngine::new();
    assert!(matches!(
        fresh.load_replay_log(&log, &db, Some(0)),
        Err(ReplayError::Malformed(_))
    ));
    assert!(untouched(&fresh));
    assert!(
        fresh
            .load_replay_log(&log, &defs(), Some(0))
            .unwrap()
            .session
            .is_some()
    );
}
