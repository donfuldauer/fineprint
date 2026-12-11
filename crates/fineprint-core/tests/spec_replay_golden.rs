// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The golden harness (REQ-API-005, gate REQ-NFR-008): `record_scripted_game` and
//! `check_golden`. Black-box.

#[path = "spec_replay_support.rs"]
mod support;

use fineprint_core::replay::{
    DriftEntry, ReplayError, ReplayLog, check_golden, load_replay_log, record_scripted_game,
};
use std::sync::OnceLock;
use support::*;

const CARDS: [&[u8]; 4] = [GREEN_2_2, RED_3_1, BLUE_1_3, WHITE_1_1];

fn record_fresh(seed: u64) -> Vec<u8> {
    record_scripted_game(&CARDS, seed).expect("record_scripted_game")
}

static GAMES: [OnceLock<Vec<u8>>; 6] = [
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
];

/// A scripted game for seeds 0..=5, recorded once per test binary (a debug-build game is slow).
fn game(seed: u64) -> Vec<u8> {
    GAMES[usize::try_from(seed).unwrap()]
        .get_or_init(|| record_fresh(seed))
        .clone()
}

/// REQ-API-005: recording is deterministic; different seeds give different bytes.
#[test]
fn req_api_005_record_is_deterministic() {
    for seed in [1u64, 2] {
        assert_eq!(record_fresh(seed), game(seed), "seed {seed}");
    }
    let mut all: Vec<Vec<u8>> = [1u64, 2, 3, 4].iter().map(|s| game(*s)).collect();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 4, "different seeds, different bytes");
}

/// REQ-API-005: the recorded bytes decode; the game is finished; the header names only the
/// supplied cards; the replay reaches game over on a fresh engine.
#[test]
fn req_api_005_recorded_bytes_are_a_finished_game() {
    let bytes = game(3);
    let log = ReplayLog::decode(&bytes).expect("decodes");
    assert_eq!(log.seed, 3);
    assert!(!log.actions.is_empty());
    assert_eq!(log.state_hashes.len(), log.actions.len() + 1);
    assert!(!log.header.sandboxed);
    let supplied: Vec<String> = CARDS.iter().map(|j| def(j).card_def_id).collect();
    assert!(!log.header.definition_hashes.is_empty());
    for (id, h) in &log.header.definition_hashes {
        assert!(supplied.contains(id), "{id} was not supplied");
        let d = CARDS
            .iter()
            .map(|j| def(j))
            .find(|d| &d.card_def_id == id)
            .unwrap();
        assert_eq!(h, &d.definition_hash);
    }
    // The encoding is canonical.
    assert_eq!(log.encode().unwrap(), bytes);

    let defs: Vec<_> = CARDS.iter().map(|j| def(j)).collect();
    let mut e = empty_engine();
    let r = load_replay_log(&mut e, &log, &defs, None).expect("load");
    assert!(r.drift.is_empty());
    let s = r.session.unwrap();
    assert_eq!(pending(&e, s), None, "the last action ended the game");
    assert!(e.game_over(s).unwrap().is_some());
    // The game did not end before the last action.
    let (e2, r2) = {
        let mut e2 = empty_engine();
        let r2 = load_replay_log(&mut e2, &log, &defs, Some(log.actions.len() - 1)).unwrap();
        (e2, r2)
    };
    let s2 = r2.session.unwrap();
    assert!(e2.game_over(s2).unwrap().is_none());
    assert!(pending(&e2, s2).is_some());
}

/// REQ-API-005: `check_golden` passes with the requested number of runs and reports the log's
/// numbers.
#[test]
fn req_api_005_check_golden_passes() {
    for (seed, runs) in [(1u64, 10usize), (2, 1)] {
        let bytes = game(seed);
        let log = ReplayLog::decode(&bytes).unwrap();
        let rep = check_golden(&bytes, &CARDS, runs).expect("golden check passes");
        assert_eq!(rep.runs, runs);
        assert_eq!(rep.actions, log.actions.len());
        assert_eq!(rep.final_state_hash, log.final_state_hash());
    }
    // Extra cards beyond the used ones are not drift.
    assert!(check_golden(&game(3), &LIBRARY_JSON, 1).is_ok());
}

/// REQ-API-005: `runs == 0` -> `Malformed`.
#[test]
fn req_api_005_zero_runs_is_malformed() {
    let bytes = game(1);
    assert!(matches!(
        check_golden(&bytes, &CARDS, 0),
        Err(ReplayError::Malformed(_))
    ));
}

/// REQ-API-005: a broken trailer or any corruption -> `Malformed`.
#[test]
fn req_api_005_tampered_bytes_are_malformed() {
    let bytes = game(1);
    let mut t = bytes.clone();
    *t.last_mut().unwrap() ^= 0xff;
    assert!(matches!(
        check_golden(&t, &CARDS, 1),
        Err(ReplayError::Malformed(_))
    ));
    let mut t = bytes.clone();
    t[10] ^= 1;
    assert!(matches!(
        check_golden(&t, &CARDS, 1),
        Err(ReplayError::Malformed(_))
    ));
    assert!(matches!(
        check_golden(&bytes[..bytes.len() - 1], &CARDS, 1),
        Err(ReplayError::Malformed(_))
    ));
    assert!(matches!(
        check_golden(&[], &CARDS, 1),
        Err(ReplayError::Malformed(_))
    ));
}

/// REQ-API-005: a log re-encoded with one wrong checkpoint -> `Diverged`.
#[test]
fn req_api_005_wrong_checkpoint_diverges() {
    let log = ReplayLog::decode(&game(4)).unwrap();
    let n = log.actions.len();
    for k in [0usize, n / 2, n] {
        let mut t = log.clone();
        let mut h = t.state_hashes[k].clone();
        let last = h.pop().unwrap();
        h.push(if last == '0' { '1' } else { '0' });
        t.state_hashes[k] = h;
        let bytes = t.encode().unwrap();
        match check_golden(&bytes, &CARDS, 1) {
            Err(ReplayError::Diverged { applied, .. }) => assert_eq!(applied, k),
            other => panic!("checkpoint {k}: expected Diverged, got {other:?}"),
        }
    }
}

/// REQ-API-005: a card list lacking a used card -> `Drift` containing `DefinitionMissing`.
#[test]
fn req_api_005_missing_card_is_drift() {
    let bytes = game(4);
    let log = ReplayLog::decode(&bytes).unwrap();
    let used: Vec<String> = log.header.definition_hashes.keys().cloned().collect();
    for drop_id in &used {
        let rest: Vec<&[u8]> = CARDS
            .iter()
            .copied()
            .filter(|j| &def(j).card_def_id != drop_id)
            .collect();
        match check_golden(&bytes, &rest, 2) {
            Err(ReplayError::Drift(r)) => {
                assert!(r.entries.iter().any(|e| matches!(
                    e, DriftEntry::DefinitionMissing { card_def_id, .. } if card_def_id == drop_id)));
            }
            other => panic!("dropping {drop_id}: expected Drift, got {other:?}"),
        }
    }
    // An empty list is an error too (drift, or an empty card library).
    assert!(matches!(
        check_golden(&bytes, &[], 1),
        Err(ReplayError::Drift(_) | ReplayError::CardDefinition(_))
    ));
}

/// REQ-API-005: a changed definition on the check side is drift too.
#[test]
fn req_api_005_changed_card_is_drift() {
    let bytes = game(4);
    let log = ReplayLog::decode(&bytes).unwrap();
    let id = log.header.definition_hashes.keys().next().unwrap().clone();
    let mut changed = def(CARDS.iter().find(|j| def(j).card_def_id == id).unwrap());
    changed.faces[0].name = "test.golden_renamed".to_string();
    let json = serde_json::to_vec(&changed.seal().unwrap()).unwrap();
    let mut list: Vec<Vec<u8>> = CARDS
        .iter()
        .filter(|j| def(j).card_def_id != id)
        .map(|j| j.to_vec())
        .collect();
    list.push(json);
    let refs: Vec<&[u8]> = list.iter().map(Vec::as_slice).collect();
    match check_golden(&bytes, &refs, 1) {
        Err(ReplayError::Drift(r)) => assert!(r.entries.iter().any(|e| matches!(
            e, DriftEntry::DefinitionChanged { card_def_id, .. } if *card_def_id == id))),
        other => panic!("expected Drift, got {other:?}"),
    }
}

/// REQ-API-005: bad inputs to `record_scripted_game` -> `CardDefinition`.
#[test]
fn req_api_005_record_rejects_bad_cards() {
    assert!(matches!(
        record_scripted_game(&[], 1),
        Err(ReplayError::CardDefinition(_))
    ));
    let garbage: &[u8] = &[0xff, 0x00, 0x13, 0x37];
    assert!(matches!(
        record_scripted_game(&[garbage], 1),
        Err(ReplayError::CardDefinition(_))
    ));
    assert!(matches!(
        record_scripted_game(&[GREEN_2_2, garbage, RED_3_1], 1),
        Err(ReplayError::CardDefinition(_))
    ));
    assert!(matches!(
        record_scripted_game(&[b"{}".as_slice()], 1),
        Err(ReplayError::CardDefinition(_))
    ));
    // check_golden with malformed card JSON is also an error, never a panic.
    let bytes = game(1);
    assert!(check_golden(&bytes, &[garbage], 1).is_err());
}
