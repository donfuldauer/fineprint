// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Drift detection and strict replay (REQ-API-005; SRS 13.5): any header mismatch, notably a
//! changed definition hash, yields a drift report and refuses strict replay without touching
//! the engine; tampered logs never replay successfully. Black-box.

#[path = "spec_replay_support.rs"]
mod support;

use fineprint_core::api::{
    ApiError, CardDatabaseArtifact, IRulesEngine, MatchSessionId, RegistrationIssue, RulesEngine,
};
use fineprint_core::replay::{
    DriftEntry, DriftReport, ReplayAction, ReplayError, ReplayLoadResult, ReplayLog, format_hash,
    load_replay_log,
};
use fineprint_dsl::card::CardDefinitionDSL;
use support::*;

const LEN: usize = 12;

fn log() -> ReplayLog {
    play_short(41, LEN).log
}

/// Round trips through the file format, as a stored replay would.
fn stored(l: &ReplayLog) -> ReplayLog {
    ReplayLog::decode(&l.encode().unwrap()).unwrap()
}

/// Runs a load that must be refused for drift; asserts the refusal's shape and that the engine
/// is untouched; returns the report.
fn drift_of(l: &ReplayLog, db: &[CardDefinitionDSL], up_to: Option<usize>) -> DriftReport {
    let mut e = empty_engine();
    let before = e.coverage().cards_total;
    let r: ReplayLoadResult = load_replay_log(&mut e, l, db, up_to).expect("drift is Ok(result)");
    assert!(!r.drift.is_empty(), "expected drift");
    assert_eq!(r.session, None);
    assert_eq!(r.applied_actions, 0);
    assert_eq!(r.state_hash, None);
    assert_eq!(e.coverage().cards_total, before, "no definition registered");
    assert_eq!(
        e.get_pending_choice(MatchSessionId(1)),
        Err(ApiError::UnknownSession),
        "no match created"
    );
    r.drift
}

fn no_drift(l: &ReplayLog, db: &[CardDefinitionDSL]) -> ReplayLoadResult {
    let mut e = empty_engine();
    let r = load_replay_log(&mut e, l, db, None).expect("load");
    assert!(r.drift.is_empty(), "{:?}", r.drift);
    assert!(r.session.is_some());
    assert_eq!(r.applied_actions, l.actions.len());
    assert_eq!(r.state_hash.as_deref(), Some(l.final_state_hash()));
    r
}

fn replace(db: &[CardDefinitionDSL], new: CardDefinitionDSL) -> Vec<CardDefinitionDSL> {
    db.iter()
        .map(|d| {
            if d.card_def_id == new.card_def_id {
                new.clone()
            } else {
                d.clone()
            }
        })
        .collect()
}

fn without(db: &[CardDefinitionDSL], id: &str) -> Vec<CardDefinitionDSL> {
    db.iter().filter(|d| d.card_def_id != id).cloned().collect()
}

/// REQ-API-005 (acceptance): the exact pinned database gives no drift and a successful replay;
/// extra, unrelated definitions are not drift.
#[test]
fn req_api_005_pinned_database_has_no_drift() {
    let l = log();
    let lib = library();
    no_drift(&l, &lib);
    no_drift(&stored(&l), &lib);
    // Exactly the used cards.
    let used: Vec<_> = lib
        .iter()
        .filter(|d| deck_ids().contains(&d.card_def_id))
        .cloned()
        .collect();
    assert!(
        used.len() < lib.len(),
        "the library has extras to test with"
    );
    no_drift(&l, &used);
    // Extra unrelated definitions.
    let mut extra = lib.clone();
    let mut copy = by_id(&lib, ID_GREEN_4_4).clone();
    copy.card_def_id = "test.replay_unrelated_extra".to_string();
    extra.push(copy.seal().unwrap());
    no_drift(&l, &extra);
    // Database order does not matter.
    let mut rev = lib.clone();
    rev.reverse();
    no_drift(&l, &rev);
}

/// REQ-API-005 (acceptance): a database whose definition changed (same id, new hash) -> exactly
/// one `DefinitionChanged`, replay refused.
#[test]
fn req_api_005_changed_definition_hash_is_drift() {
    let l = log();
    let lib = library();
    for id in deck_ids() {
        let orig = by_id(&lib, &id);
        let changed = renamed(orig);
        let db = replace(&lib, changed.clone());
        let report = drift_of(&l, &db, None);
        assert_eq!(
            report.entries,
            vec![DriftEntry::DefinitionChanged {
                card_def_id: id.clone(),
                recorded: orig.definition_hash.clone(),
                loaded: changed.definition_hash.clone(),
            }]
        );
    }
    // The same through a stored log.
    let db = replace(&lib, renamed(by_id(&lib, ID_RED_3_1)));
    assert_eq!(drift_of(&stored(&l), &db, None).entries.len(), 1);
    // A changed definition the log does not use is not drift.
    let unused = replace(&lib, renamed(by_id(&lib, ID_GREEN_4_4)));
    no_drift(&l, &unused);
}

/// REQ-API-005: a database lacking a used card -> `DefinitionMissing`.
#[test]
fn req_api_005_missing_definition_is_drift() {
    let l = log();
    let lib = library();
    for id in deck_ids() {
        let db = without(&lib, &id);
        let report = drift_of(&l, &db, None);
        assert_eq!(
            report.entries,
            vec![DriftEntry::DefinitionMissing {
                card_def_id: id.clone(),
                recorded: by_id(&lib, &id).definition_hash.clone(),
            }]
        );
    }
    // The empty database: every used card missing, ascending.
    let report = drift_of(&l, &[], None);
    let ids: Vec<String> = report
        .entries
        .iter()
        .map(|e| match e {
            DriftEntry::DefinitionMissing { card_def_id, .. } => card_def_id.clone(),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(ids, deck_ids());
}

/// REQ-API-005: several definition problems at once: entries ascend by `card_def_id`.
#[test]
fn req_api_005_definition_entries_ascend_by_id() {
    let l = log();
    let lib = library();
    // blue < green < red (ids), mix of changed and missing, both orders.
    let mixes = [
        (ID_BLUE_1_3, ID_RED_3_1),
        (ID_RED_3_1, ID_BLUE_1_3),
        (ID_GREEN_2_2, ID_WHITE_1_1),
    ];
    for (changed_id, missing_id) in mixes {
        let db = without(&replace(&lib, renamed(by_id(&lib, changed_id))), missing_id);
        let report = drift_of(&l, &db, None);
        assert_eq!(report.entries.len(), 2);
        let ids: Vec<&str> = report
            .entries
            .iter()
            .map(|e| match e {
                DriftEntry::DefinitionChanged { card_def_id, .. }
                | DriftEntry::DefinitionMissing { card_def_id, .. } => card_def_id.as_str(),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_eq!(ids, sorted, "ascending by id");
        assert!(report.entries.iter().any(|e| matches!(
            e, DriftEntry::DefinitionChanged { card_def_id, .. } if card_def_id == changed_id)));
        assert!(report.entries.iter().any(|e| matches!(
            e, DriftEntry::DefinitionMissing { card_def_id, .. } if card_def_id == missing_id)));
    }
}

/// REQ-API-005: each altered header field yields the matching entry with the altered value
/// as `recorded` and the engine's own as `current`.
#[test]
fn req_api_005_header_fields_drift() {
    let l = log();
    let info = empty_engine().engine_info();
    let lib = library();

    let mut a = l.clone();
    a.header.engine_version = "9.9.9".to_string();
    let r = drift_of(&stored(&a), &lib, None);
    assert_eq!(
        r.entries,
        vec![DriftEntry::EngineVersion {
            recorded: "9.9.9".to_string(),
            current: info.engine_version.clone()
        }]
    );
    let mut b = l.clone();
    b.header.rules_baseline = "CR-1999-01-01".to_string();
    assert_eq!(
        drift_of(&stored(&b), &lib, None).entries,
        vec![DriftEntry::RulesBaseline {
            recorded: "CR-1999-01-01".to_string(),
            current: info.rules_baseline.clone()
        }]
    );
    let mut c = l.clone();
    c.header.dsl_schema_version = "0.0.1".to_string();
    assert_eq!(
        drift_of(&stored(&c), &lib, None).entries,
        vec![DriftEntry::DslSchemaVersion {
            recorded: "0.0.1".to_string(),
            current: info.dsl_schema_version.clone()
        }]
    );
    let mut d = l.clone();
    d.header.prng_algorithm_id = "other-prng".to_string();
    assert_eq!(
        drift_of(&stored(&d), &lib, None).entries,
        vec![DriftEntry::PrngAlgorithm {
            recorded: "other-prng".to_string(),
            current: info.prng_algorithm_id.clone()
        }]
    );
}

/// REQ-API-005: a `format` altered while `format_hash` is kept -> `FormatHash`.
#[test]
fn req_api_005_format_hash_drift() {
    let l = log();
    let lib = library();
    let mut f = l.clone();
    f.header.format.starting_life += 1;
    let r = drift_of(&stored(&f), &lib, None);
    assert_eq!(
        r.entries,
        vec![DriftEntry::FormatHash {
            recorded: l.header.format_hash.clone(),
            computed: format_hash(&f.header.format).unwrap(),
        }]
    );
    // A wrong recorded hash with an intact format.
    let mut g = l.clone();
    g.header.format_hash = format!("sha256:{}", "0".repeat(64));
    let r = drift_of(&stored(&g), &lib, None);
    assert_eq!(
        r.entries,
        vec![DriftEntry::FormatHash {
            recorded: g.header.format_hash.clone(),
            computed: format_hash(&l.header.format).unwrap(),
        }]
    );
}

/// REQ-API-005: several kinds at once appear in the documented order.
#[test]
fn req_api_005_drift_entries_are_in_documented_order() {
    let l = log();
    let lib = library();
    let mut m = l.clone();
    m.header.engine_version = "9.9.9".to_string();
    m.header.rules_baseline = "CR-1999-01-01".to_string();
    m.header.dsl_schema_version = "0.0.1".to_string();
    m.header.prng_algorithm_id = "other-prng".to_string();
    m.header.format.starting_life += 1;
    let db = without(
        &replace(&lib, renamed(by_id(&lib, ID_GREEN_2_2))),
        ID_BLUE_1_3,
    );
    // Make the log's definition map order irrelevant: ascending by id regardless.
    let r = drift_of(&stored(&m), &db, None);
    let kinds: Vec<&str> = r
        .entries
        .iter()
        .map(|e| match e {
            DriftEntry::EngineVersion { .. } => "engine",
            DriftEntry::RulesBaseline { .. } => "rules",
            DriftEntry::DslSchemaVersion { .. } => "dsl",
            DriftEntry::PrngAlgorithm { .. } => "prng",
            DriftEntry::FormatHash { .. } => "format",
            DriftEntry::DefinitionChanged { .. } => "changed",
            DriftEntry::DefinitionMissing { .. } => "missing",
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            "engine", "rules", "dsl", "prng", "format", "missing", "changed"
        ],
        "blue (missing) sorts before green (changed)"
    );
    assert!(!r.is_empty());
}

/// REQ-API-005: in every drift case the engine is untouched, with `up_to` None or Some(0), and
/// the result is reproducible.
#[test]
fn req_api_005_drift_with_up_to_variants() {
    let l = log();
    let lib = library();
    let db = replace(&lib, renamed(by_id(&lib, ID_RED_3_1)));
    let a = drift_of(&l, &db, None);
    let b = drift_of(&l, &db, Some(0));
    let c = drift_of(&l, &db, Some(l.actions.len()));
    let d = drift_of(&l, &db, Some(3));
    assert_eq!(a, b);
    assert_eq!(a, c);
    assert_eq!(a, d);
    // Out-of-range is reported as such, before drift is considered.
    let mut e = empty_engine();
    let len = l.actions.len();
    assert_eq!(
        load_replay_log(&mut e, &l, &db, Some(len + 1)).unwrap_err(),
        ReplayError::IndexOutOfRange {
            index: len + 1,
            len
        }
    );
    assert_eq!(e.coverage().cards_total, 0);
    assert_eq!(
        load_replay_log(&mut e, &l, &lib, Some(len + 1)).unwrap_err(),
        ReplayError::IndexOutOfRange {
            index: len + 1,
            len
        }
    );
}

/// REQ-API-005: a log with a wrong number of state hashes -> `Malformed`, checked first.
#[test]
fn req_api_005_structural_invariants_are_checked_first() {
    let l = log();
    let lib = library();
    let drifted = replace(&lib, renamed(by_id(&lib, ID_RED_3_1)));
    for db in [&lib, &drifted] {
        let mut few = l.clone();
        few.state_hashes.pop();
        let mut e = empty_engine();
        assert!(matches!(
            load_replay_log(&mut e, &few, db, None),
            Err(ReplayError::Malformed(_))
        ));
        let mut many = l.clone();
        many.state_hashes.push(l.state_hashes[0].clone());
        assert!(matches!(
            load_replay_log(&mut e, &many, db, None),
            Err(ReplayError::Malformed(_))
        ));
        let mut more_actions = l.clone();
        more_actions
            .actions
            .push(ReplayAction::Concede { player: P1 });
        assert!(matches!(
            load_replay_log(&mut e, &more_actions, db, Some(0)),
            Err(ReplayError::Malformed(_))
        ));
        // Malformed before out-of-range.
        assert!(matches!(
            load_replay_log(&mut e, &few, db, Some(1000)),
            Err(ReplayError::Malformed(_))
        ));
        assert_eq!(e.coverage().cards_total, 0);
    }
}

fn other_hash(h: &str) -> String {
    // Same shape, different value.
    let mut s = h.to_string();
    let last = s.pop().unwrap();
    s.push(if last == '0' { '1' } else { '0' });
    s
}

/// REQ-API-005: a tampered checkpoint at index k -> `Diverged{applied: k, ..}` (k = 0 included).
#[test]
fn req_api_005_tampered_checkpoint_diverges_at_its_index() {
    let l = log();
    let lib = library();
    for k in 0..=l.actions.len() {
        let mut t = l.clone();
        t.state_hashes[k] = other_hash(&l.state_hashes[k]);
        assert!(is_state_hash(&t.state_hashes[k]));
        let mut e = empty_engine();
        match load_replay_log(&mut e, &t, &lib, None) {
            Err(ReplayError::Diverged {
                applied,
                expected,
                actual,
            }) => {
                assert_eq!(applied, k, "diverged after {k} actions");
                assert_eq!(expected, t.state_hashes[k]);
                assert_eq!(actual, l.state_hashes[k]);
            }
            other => panic!("checkpoint {k}: expected Diverged, got {other:?}"),
        }
    }
}

/// REQ-API-005: a tampered action never panics and never replays successfully: it is rejected
/// by the engine at its index or diverges right after it.
#[test]
fn req_api_005_tampered_action_never_succeeds() {
    let l = log();
    let lib = library();
    let n = l.actions.len();
    for i in 0..n {
        // (action, detected exactly at its own index?) Request-id, player and concession
        // changes are visible to the engine or the state hash at once; a different answer to a
        // pending decision may only show in the state hash when the surrounding run completes,
        // so those are required to be caught at or after their index, never to succeed.
        let mut variants: Vec<(ReplayAction, bool)> = Vec::new();
        if let ReplayAction::Respond {
            player,
            request_id,
            response,
        } = &l.actions[i]
        {
            variants.push((
                ReplayAction::Respond {
                    player: *player,
                    request_id: fineprint_core::choice::RequestId::new(request_id.get() + 1000),
                    response: response.clone(),
                },
                true,
            ));
            variants.push((
                ReplayAction::Respond {
                    player: if *player == P1 { P2 } else { P1 },
                    request_id: *request_id,
                    response: response.clone(),
                },
                true,
            ));
            variants.push((
                ReplayAction::Respond {
                    player: *player,
                    request_id: *request_id,
                    response: fineprint_core::choice::ChoiceResponse::TakeMulligan,
                },
                false,
            ));
            variants.push((
                ReplayAction::Respond {
                    player: *player,
                    request_id: *request_id,
                    response: fineprint_core::choice::ChoiceResponse::Yes,
                },
                false,
            ));
        }
        variants.push((ReplayAction::Concede { player: P1 }, true));
        for (v, exact) in variants {
            if v == l.actions[i] {
                continue;
            }
            let mut t = l.clone();
            t.actions[i] = v.clone();
            let mut e = empty_engine();
            match load_replay_log(&mut e, &t, &lib, None) {
                Err(ReplayError::ActionRejected { index, .. }) => {
                    if exact {
                        assert_eq!(index, i, "{v:?}");
                    } else {
                        assert!(index >= i, "{v:?}");
                    }
                }
                Err(ReplayError::Diverged { applied, .. }) => {
                    if exact {
                        assert_eq!(applied, i + 1, "{v:?}");
                    } else {
                        assert!(applied > i, "{v:?}");
                    }
                }
                other => panic!("tampered action {i} ({v:?}) gave {other:?}"),
            }
        }
    }
    // The first stale request id is rejected as such.
    let mut t = l.clone();
    t.actions[0] = ReplayAction::Respond {
        player: P1,
        request_id: fineprint_core::choice::RequestId::new(999),
        response: fineprint_core::choice::ChoiceResponse::PassPriority,
    };
    let mut e = empty_engine();
    assert!(matches!(
        load_replay_log(&mut e, &t, &lib, None),
        Err(ReplayError::ActionRejected { index: 0, .. } | ReplayError::Diverged { applied: 1, .. })
    ));
    // Dropping an action leaves a log whose checkpoints no longer line up: never success.
    let mut dropped = l.clone();
    dropped.actions.remove(2);
    dropped.state_hashes.remove(3);
    let mut e = empty_engine();
    assert!(load_replay_log(&mut e, &dropped, &lib, None).is_err());
}

/// REQ-API-005: a database definition the engine rejects (no drift) -> `DatabaseRejected`.
#[test]
fn req_api_005_database_rejected() {
    let l = log();
    let lib = library();
    let id = ID_RED_3_1;
    // (1) A declared hash that does not match the content.
    let broken = tampered_hash(by_id(&lib, id));
    // (2) An unsupported DSL version.
    let mut old = by_id(&lib, id).clone();
    old.dsl_version = "99.0.0".to_string();
    for bad in [broken, old] {
        let mut t = l.clone();
        t.header
            .definition_hashes
            .insert(id.to_string(), bad.definition_hash.clone());
        let db = replace(&lib, bad);
        let mut e = empty_engine();
        match load_replay_log(&mut e, &stored(&t), &db, None) {
            Err(ReplayError::DatabaseRejected(issues)) => {
                assert!(!issues.is_empty());
                assert!(
                    issues
                        .iter()
                        .any(|i: &RegistrationIssue| i.card_def_id == id)
                );
                assert!(issues.iter().all(|i| !i.reason.is_empty()));
            }
            other => panic!("expected DatabaseRejected, got {other:?}"),
        }
    }
}

/// REQ-API-005: replaying the same log twice on fresh engines gives equal results, and a
/// session from a load is independent of other loads.
#[test]
fn req_api_005_loads_are_reproducible() {
    let l = log();
    let lib = library();
    let a = load_replay_log(&mut empty_engine(), &l, &lib, None).unwrap();
    let b = load_replay_log(&mut empty_engine(), &l, &lib, None).unwrap();
    assert_eq!(a, b);
    let db = replace(&lib, renamed(by_id(&lib, ID_RED_3_1)));
    let c = load_replay_log(&mut empty_engine(), &l, &db, None).unwrap();
    let d = load_replay_log(&mut empty_engine(), &l, &db, None).unwrap();
    assert_eq!(c, d);
    // Two loads on one engine create two sessions with the same state.
    let mut e = empty_engine();
    let r1 = load_replay_log(&mut e, &l, &lib, None).unwrap();
    let r2 = load_replay_log(&mut e, &l, &lib, None).unwrap();
    let (s1, s2) = (r1.session.unwrap(), r2.session.unwrap());
    assert_ne!(s1, s2);
    assert_eq!(live_hash(&e, s1), live_hash(&e, s2));
}

/// REQ-API-005: every `ReplayError` variant has a non-empty `Display`; `DriftReport::is_empty`.
#[test]
fn req_api_005_errors_display() {
    assert_std_error::<ReplayError>();
    let errs = vec![
        ReplayError::Malformed("m".to_string()),
        ReplayError::TooLarge { len: 2, max: 1 },
        ReplayError::UnsupportedVersion(2),
        ReplayError::NotRecorded,
        ReplayError::MissingDefinition("test.x".to_string()),
        ReplayError::IndexOutOfRange { index: 3, len: 2 },
        ReplayError::DatabaseRejected(vec![RegistrationIssue {
            card_def_id: "test.x".to_string(),
            reason: "r".to_string(),
        }]),
        ReplayError::Api(ApiError::UnknownSession),
        ReplayError::ActionRejected {
            index: 1,
            error: ApiError::StaleRequest,
        },
        ReplayError::Diverged {
            applied: 1,
            expected: "0xaa".to_string(),
            actual: "0xbb".to_string(),
        },
        ReplayError::Drift(DriftReport {
            entries: vec![DriftEntry::DefinitionMissing {
                card_def_id: "test.x".to_string(),
                recorded: "sha256:aa".to_string(),
            }],
        }),
        ReplayError::CardDefinition("c".to_string()),
    ];
    for e in &errs {
        assert!(!e.to_string().is_empty(), "{e:?}");
        assert_eq!(e, &e.clone());
    }
    assert!(DriftReport { entries: vec![] }.is_empty());
    assert!(
        !DriftReport {
            entries: vec![DriftEntry::EngineVersion {
                recorded: "a".to_string(),
                current: "b".to_string()
            }]
        }
        .is_empty()
    );
    let _ = CardDatabaseArtifact::InMemory {
        database_version: String::new(),
        cards: Vec::new(),
    };
    let _: Option<RulesEngine> = None;
}
