// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of the golden-replay harness (REQ-API-005).

use super::golden::SCRIPTED_DECK_SIZE;
use super::test_support::FIXTURES;
use super::{ReplayAction, ReplayError, ReplayLog, check_golden, record_scripted_game};
use crate::api::IRulesEngine;

/// REQ-API-005: the scripted game is deterministic, seeds differ, the card order does not
/// matter, and the check passes with the identical final hash on every run.
#[test]
fn req_api_005_golden_record_and_check() {
    let a = record_scripted_game(&FIXTURES, 1).expect("records");
    assert_eq!(record_scripted_game(&FIXTURES, 1).expect("records"), a);
    let b = record_scripted_game(&FIXTURES, 2).expect("records");
    assert_ne!(a, b);
    let log = ReplayLog::decode(&a).expect("decodes");
    assert!(
        log.actions
            .iter()
            .all(|x| matches!(x, ReplayAction::Timeout { .. }))
    );
    let deck_cards: u32 = log.decks[0].main.iter().map(|e| e.count).sum();
    assert_eq!(deck_cards, SCRIPTED_DECK_SIZE);
    assert_eq!(log.decks[0], log.decks[1]);
    assert_eq!(log.header.format.starting_hand_size, 3);
    assert_eq!(log.header.format.banlist_ref, None);
    assert_eq!(log.header.definition_hashes.len(), FIXTURES.len());
    // The game is over at the end of the log.
    let mut engine = crate::api::RulesEngine::new();
    let defs: Vec<_> = FIXTURES
        .iter()
        .map(|b| fineprint_dsl::card::CardDefinitionDSL::from_json(b).expect("loads"))
        .collect();
    let r = super::load_replay_log(&mut engine, &log, &defs, None).expect("replays");
    let id = r.session.expect("session");
    assert_eq!(engine.get_pending_choice(id), Ok(None));
    // Ten runs of the same log are covered on a shorter game by the load tests.
    let report = check_golden(&a, &FIXTURES, 2).expect("passes");
    assert_eq!(report.runs, 2);
    assert_eq!(report.actions, log.actions.len());
    assert_eq!(report.final_state_hash, log.final_state_hash());
    // The card order does not matter.
    let reversed: Vec<&[u8]> = FIXTURES.iter().rev().copied().collect();
    assert_eq!(record_scripted_game(&reversed, 1).expect("records"), a);
}

/// REQ-API-005: `runs == 0`, tampered bytes, a missing or changed card, and invalid card
/// input are refused.
#[test]
fn req_api_005_golden_failures() {
    let a = record_scripted_game(&FIXTURES[..1], 3).expect("records");
    assert!(matches!(
        check_golden(&a, &FIXTURES[..1], 0),
        Err(ReplayError::Malformed(_))
    ));
    let mut tampered = a.clone();
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0x40;
    assert!(matches!(
        check_golden(&tampered, &FIXTURES[..1], 1),
        Err(ReplayError::Malformed(_))
    ));
    // A log made with other cards: the needed card is missing.
    match check_golden(&a, &FIXTURES[1..], 1) {
        Err(ReplayError::Drift(report)) => assert_eq!(report.entries.len(), 1),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        check_golden(&a, &[], 1),
        Err(ReplayError::CardDefinition(_))
    ));
    assert!(matches!(
        check_golden(&a, &[b"{}"], 1),
        Err(ReplayError::CardDefinition(_))
    ));
    assert!(matches!(
        record_scripted_game(&[], 1),
        Err(ReplayError::CardDefinition(_))
    ));
    assert!(matches!(
        record_scripted_game(&[b"not json"], 1),
        Err(ReplayError::CardDefinition(_))
    ));
    // A tampered checkpoint, re-encoded: the run diverges.
    let mut log = ReplayLog::decode(&a).expect("decodes");
    let last = log.state_hashes.len() - 1;
    log.state_hashes[last] = format!("0x{}", "2".repeat(64));
    let bytes = log.encode().expect("encodes");
    assert!(matches!(
        check_golden(&bytes, &FIXTURES[..1], 1),
        Err(ReplayError::Diverged { .. })
    ));
}
