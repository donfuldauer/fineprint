// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of the recording engine wrapper (REQ-API-005).

use std::collections::BTreeMap;

use super::test_support::{
    BLUE, GREEN, P1, P2, RED, changed, config, defs, engine, play, recorder, scripted,
};
use super::{ReplayAction, ReplayError, ReplayRecorder, format_hash};
use crate::api::{
    ApiError, CardDatabaseArtifact, IRulesEngine, MatchSessionId, PlayerAction,
    PriorityYieldConfig, RulesEngine, Viewer, YieldPoint,
};
use crate::choice::{ChoiceResponse, RequestId};
use crate::format::TimeoutPolicy;

/// REQ-API-005: a scripted game through the recorder gives exactly the results, pending
/// choices, views and `serialize_state` bytes of the bare engine.
#[test]
fn req_api_005_recorder_is_transparent() {
    let mut bare = engine();
    let mut rec = recorder();
    assert_eq!(rec.engine_info(), bare.engine_info());
    let cfg = config(TimeoutPolicy::AutoPassThenDefaultChoice);
    assert_eq!(
        rec.validate_deck(&cfg.decks[0], &cfg.format),
        bare.validate_deck(&cfg.decks[0], &cfg.format)
    );
    let a = bare.create_match(cfg.clone(), 11).expect("match");
    let b = rec.create_match(cfg, 11).expect("match");
    assert_eq!(a, b);
    for _ in 0..40 {
        let Some((player, action)) = scripted(&bare, a) else {
            break;
        };
        assert_eq!(rec.get_pending_choice(b), bare.get_pending_choice(a));
        let x = bare.submit_action(a, player, action.clone());
        let y = rec.submit_action(b, player, action);
        assert_eq!(x, y);
    }
    let x = bare.submit_timeout(a, P1);
    assert_eq!(rec.submit_timeout(b, P1), x);
    let x = bare.submit_timeout(a, P2);
    assert_eq!(rec.submit_timeout(b, P2), x);
    assert_eq!(rec.serialize_state(b), bare.serialize_state(a));
    assert_eq!(rec.get_omniscient_state(b), bare.get_omniscient_state(a));
    for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
        assert_eq!(
            rec.get_player_view(b, viewer),
            bare.get_player_view(a, viewer)
        );
    }
    assert_eq!(rec.concede(b, P1), bare.concede(a, P1));
    assert_eq!(rec.concede(b, P1), bare.concede(a, P1));
    let payload = bare.serialize_state(a).expect("bytes");
    assert_eq!(
        rec.deserialize_state(&payload),
        bare.deserialize_state(&payload)
    );
    assert_eq!(
        rec.deserialize_state(b"junk"),
        bare.deserialize_state(b"junk")
    );
    assert_eq!(rec.engine().coverage(), bare.coverage());
    let inner: RulesEngine = rec.into_inner();
    assert_eq!(inner.serialize_state(b), bare.serialize_state(a));
}

/// REQ-API-005: refused calls, yields and views are not recorded; accepted answers, timeouts
/// and concessions are, each with the state hash after it.
#[test]
fn req_api_005_recorder_records_accepted_calls_only() {
    let mut rec = recorder();
    let id = rec
        .create_match(config(TimeoutPolicy::AutoPassThenDefaultChoice), 5)
        .expect("match");
    let start = rec.export_replay_log(id).expect("export");
    assert!(start.actions.is_empty());
    assert_eq!(
        start.state_hashes,
        [rec.get_omniscient_state(id).expect("state").state_hash]
    );
    // Refused: a stale request, an unknown player, the wrong chooser.
    let pending = rec.get_pending_choice(id).expect("ok").expect("pending");
    let stale = PlayerAction::Respond {
        request_id: RequestId::new(pending.request_id.get() + 1),
        response: ChoiceResponse::PassPriority,
    };
    assert_eq!(
        rec.submit_action(id, pending.chooser, stale),
        Err(ApiError::StaleRequest)
    );
    assert!(
        rec.submit_timeout(id, crate::api::PlayerId::new(9))
            .is_err()
    );
    assert!(
        rec.set_player_yields(
            id,
            P1,
            PriorityYieldConfig {
                auto_pass_until: Some(YieldPoint::EndOfTurn)
            }
        )
        .is_ok()
    );
    let _ = rec.get_player_view(id, Viewer::Spectator);
    assert_eq!(rec.export_replay_log(id).expect("export"), start);
    // Accepted: one scripted answer, one timeout, one concession.
    let (player, action) = scripted(&rec, id).expect("pending");
    let PlayerAction::Respond {
        request_id,
        response,
    } = action.clone();
    rec.submit_action(id, player, action).expect("answer");
    let h1 = rec.get_omniscient_state(id).expect("state").state_hash;
    let chooser = rec
        .get_pending_choice(id)
        .expect("ok")
        .expect("pending")
        .chooser;
    rec.submit_timeout(id, chooser).expect("timeout");
    let h2 = rec.get_omniscient_state(id).expect("state").state_hash;
    rec.concede(id, P2).expect("concede");
    let h3 = rec.get_omniscient_state(id).expect("state").state_hash;
    assert_eq!(rec.concede(id, P1), Err(ApiError::GameOver));
    let log = rec
        .export_replay_log(id)
        .expect("export of a finished game");
    assert_eq!(
        log.actions,
        [
            ReplayAction::Respond {
                player,
                request_id,
                response
            },
            ReplayAction::Timeout { player: chooser },
            ReplayAction::Concede { player: P2 },
        ]
    );
    assert_eq!(
        log.state_hashes,
        [start.state_hashes[0].clone(), h1, h2, h3]
    );
    assert_eq!(log.final_state_hash(), log.state_hashes[3]);
    // A failed create_match records nothing.
    let mut bad = config(TimeoutPolicy::AutoPass);
    bad.decks.pop();
    assert!(rec.create_match(bad, 1).is_err());
    assert_eq!(
        rec.export_replay_log(MatchSessionId(2)),
        Err(ReplayError::NotRecorded)
    );
}

/// REQ-API-005: the header equals `engine_info()`, the format and its hash, the seed, decks and
/// starting player; the definition map includes sideboard-only validation inputs.
#[test]
fn req_api_005_recorder_header() {
    let mut rec = recorder();
    let cfg = config(TimeoutPolicy::AutoPass);
    let id = rec.create_match(cfg.clone(), 99).expect("match");
    play(&mut rec, id, 3);
    let log = rec.export_replay_log(id).expect("export");
    let info = rec.engine_info();
    assert_eq!(log.header.engine_version, info.engine_version);
    assert_eq!(log.header.rules_baseline, info.rules_baseline);
    assert_eq!(log.header.dsl_schema_version, info.dsl_schema_version);
    assert_eq!(log.header.prng_algorithm_id, info.prng_algorithm_id);
    assert_eq!(log.header.format, cfg.format);
    assert_eq!(
        log.header.format_hash,
        format_hash(&cfg.format).expect("hash")
    );
    assert!(!log.header.sandboxed);
    assert_eq!(log.seed, 99);
    assert_eq!(log.decks, cfg.decks);
    assert_eq!(log.starting_player, Some(P1));
    let expected: BTreeMap<String, String> = defs()
        .into_iter()
        .filter(|d| matches!(d.card_def_id.as_str(), GREEN | RED | BLUE))
        .map(|d| (d.card_def_id, d.definition_hash))
        .collect();
    assert_eq!(log.header.definition_hashes, expected);
    assert!(log.header.definition_hashes.contains_key(BLUE));
    assert_eq!(log.state_hashes.len(), log.actions.len() + 1);
}

/// REQ-API-005: sessions the recorder did not see created are `NotRecorded`.
#[test]
fn req_api_005_recorder_not_recorded() {
    let mut rec = recorder();
    assert_eq!(
        rec.export_replay_log(MatchSessionId(1)),
        Err(ReplayError::NotRecorded)
    );
    let id = rec
        .create_match(config(TimeoutPolicy::AutoPass), 3)
        .expect("match");
    let payload = rec.serialize_state(id).expect("bytes");
    let restored = rec.deserialize_state(&payload).expect("restored");
    assert_ne!(restored, id);
    assert_eq!(
        rec.export_replay_log(restored),
        Err(ReplayError::NotRecorded)
    );
    assert!(rec.export_replay_log(id).is_ok());
}

/// REQ-API-005: definitions registered before wrapping need `with_definitions`; without them
/// the export is `MissingDefinition`. A database registration is remembered too, and a
/// refused definition is not.
#[test]
fn req_api_005_recorder_definitions() {
    let cfg = config(TimeoutPolicy::AutoPass);
    // Registered on the bare engine, unknown to the recorder.
    let mut rec = ReplayRecorder::new(engine());
    let id = rec.create_match(cfg.clone(), 1).expect("match");
    assert_eq!(
        rec.export_replay_log(id),
        Err(ReplayError::MissingDefinition(GREEN.to_owned()))
    );
    // Declared with with_definitions.
    let mut rec = ReplayRecorder::with_definitions(engine(), &defs());
    let id = rec.create_match(cfg.clone(), 1).expect("match");
    let log = rec.export_replay_log(id).expect("export");
    assert_eq!(log.header.definition_hashes.len(), 3);
    // Through register_card_database, with a refused changed duplicate after the original.
    let mut rec = ReplayRecorder::new(RulesEngine::new());
    let mut cards = defs();
    cards.push(changed(GREEN));
    let report = rec.register_card_database(CardDatabaseArtifact::InMemory {
        database_version: "v1".to_owned(),
        cards,
    });
    assert_eq!(report.rejected.len(), 1);
    assert!(rec.engine_info().card_coverage.database_loaded);
    let id = rec.create_match(cfg.clone(), 1).expect("match");
    let log = rec.export_replay_log(id).expect("export");
    let green = defs()
        .into_iter()
        .find(|d| d.card_def_id == GREEN)
        .expect("fixture");
    assert_eq!(log.header.definition_hashes[GREEN], green.definition_hash);
    // A changed definition submitted first (with a tampered one before it) is the one kept.
    let mut rec = ReplayRecorder::new(RulesEngine::new());
    let mut tampered = changed(GREEN);
    tampered.definition_hash = "0".repeat(64);
    let first = changed(GREEN);
    let mut cards = vec![tampered, first.clone()];
    cards.extend(defs());
    let report = rec.register_card_definitions(cards);
    assert_eq!(report.rejected.len(), 2, "{report:?}");
    let id = rec.create_match(cfg, 1).expect("match");
    let log = rec.export_replay_log(id).expect("export");
    assert_eq!(log.header.definition_hashes[GREEN], first.definition_hash);
}

/// REQ-API-005: object-safe methods pin timeouts as timeouts, use the existing
/// strict loader, and preserve the checkpoints of a partially replayed game.
#[test]
fn req_api_005_trait_roundtrip_and_drift() {
    let mut native = engine();
    let id = native
        .create_match(config(TimeoutPolicy::AutoPass), 10)
        .unwrap();
    let first = native.get_pending_choice(id).unwrap().unwrap().chooser;
    native.submit_timeout(id, first).unwrap();
    play(&mut native, id, 6);
    let e: &mut dyn IRulesEngine = &mut native;
    e.concede(id, P2).unwrap();
    let log = e.export_replay_log(id).unwrap();
    assert_eq!(log.actions[0], ReplayAction::Timeout { player: first });
    assert_eq!(
        log.actions.last(),
        Some(&ReplayAction::Concede { player: P2 })
    );
    assert_eq!(
        e.get_omniscient_state(id).unwrap().state_hash,
        log.final_state_hash()
    );
    assert!(log.header.definition_hashes.contains_key(BLUE));
    let payload = e.serialize_state(id).unwrap();
    let restored = e.deserialize_state(&payload).unwrap();
    assert_eq!(e.export_replay_log(restored), Err(ReplayError::NotRecorded));

    for n in [None, Some(0), Some(3)] {
        let mut bare = RulesEngine::new();
        let mut wrapped = recorder();
        for loader in [&mut bare as &mut dyn IRulesEngine, &mut wrapped] {
            let result = loader.load_replay_log(&log, &defs(), n).unwrap();
            let count = n.unwrap_or(log.actions.len());
            assert_eq!(result.state_hash.as_ref(), Some(&log.state_hashes[count]));
            let prefix = loader.export_replay_log(result.session.unwrap()).unwrap();
            assert_eq!(prefix.actions, log.actions[..count]);
            assert_eq!(prefix.state_hashes, log.state_hashes[..=count]);
        }
    }
    let drift = e.load_replay_log(&log, &[], None).unwrap();
    assert!(drift.session.is_none());
    assert!(!drift.drift.is_empty());
}

/// REQ-API-005, REQ-ING-008: replay may refer to already verified content,
/// but reusing a log or a hash cannot install or replace verification evidence.
#[test]
fn req_api_005_trusted_override_is_idempotent_only() {
    use crate::format::RULES_BASELINE;
    use crate::support::{CardOverride, Change};
    use serde_json::json;

    let mut db = defs();
    let mut d = db.remove(0);
    d.source.rules_baseline = RULES_BASELINE.into();
    let d = d.seal().unwrap();
    let mut native = RulesEngine::new();
    let registration =
        native.register_card_definitions(vec![d.clone(), db[0].clone(), db[1].clone()]);
    assert!(registration.rejected.is_empty());
    let test = serde_json::to_vec(&json!({
        "pzlVersion":1,"title":"replay evidence","requirements":["REQ-ING-010"],"cr":[],
        "format":"testformat","rulesBaseline":RULES_BASELINE,
        "cardDatabase":{"version":"1","definitionHashes":{(GREEN):d.definition_hash}},
        "prngSeed":1,"players":[{"id":"p1","life":20},{"id":"p2","life":20}],
        "battlefield":[{"id":"o","owner":"p1","card":GREEN}],"stack":[],
        "turn":{"number":1,"activePlayer":"p1","phase":"PRECOMBAT_MAIN","step":"MAIN"},
        "priority":"p1","script":[],
        "assertions":[{"kind":"characteristics","object":"o","expect":{"power":2}}]
    }))
    .unwrap();
    let change = CardOverride {
        source_id: GREEN.into(),
        rules_text_hash: d.source.rules_text_hash,
        override_source: Some("client".into()),
        change: Change::TestsOnly,
        tests: vec![test],
    };
    assert_eq!(
        native
            .register_card_overrides(vec![change])
            .coverage
            .verified,
        1
    );
    let trusted = native.card_definition(GREEN).unwrap().clone();
    let id = native
        .create_match(config(TimeoutPolicy::AutoPass), 42)
        .unwrap();
    native.concede(id, P1).unwrap();
    let log = native.export_replay_log(id).unwrap();
    db.push(trusted.clone());
    let loaded = native.load_replay_log(&log, &db, None).unwrap();
    assert_eq!(loaded.state_hash.as_deref(), Some(log.final_state_hash()));
    assert!(matches!(
        RulesEngine::new().load_replay_log(&log, &db, None),
        Err(ReplayError::DatabaseRejected(_))
    ));
    let mut fabricated = trusted.clone();
    fabricated.source.verified_by = Some(vec!["f".repeat(64)]);
    let mut altered = trusted.clone();
    altered.faces[0].name = "Changed".into();
    let rejected =
        native.register_card_definitions(vec![fabricated.seal().unwrap(), altered.seal().unwrap()]);
    assert_eq!(rejected.rejected.len(), 2);
    assert_eq!(native.card_definition(GREEN), Some(&trusted));
}

// REQ-API-003, REQ-API-005. Failed edits can latch sandbox status without an action.
#[test]
fn req_api_005_rejected_sandbox_boundary() {
    use crate::sandbox::{SandboxCommand, SandboxRequest};
    use crate::zones::{Position, ZoneId};
    let (mut rec, id, start) = super::test_support::recorded(1, 17);
    let request = SandboxRequest {
        command: SandboxCommand::SpawnCard {
            card_def_id: "test.missing".into(),
            zone: ZoneId::Battlefield,
            position: Position::Bottom,
            owner: P1,
            controller: P1,
            face_down: false,
        },
        run_sba_and_triggers_after: false,
    };
    assert!(rec.execute_sandbox_command(id, &request).is_err());
    let rejected = rec.export_replay_log(id).unwrap();
    assert_eq!(rejected.actions, start.actions);
    assert_eq!(rejected.sandbox_latch_at, Some(1));
    assert!(rejected.header.sandboxed);
    play(&mut rec, id, 1);
    let bytes = rec.export_replay_log(id).unwrap().encode().unwrap();
    let mut log = super::ReplayLog::decode(&bytes).unwrap();
    for prefix in [Some(0), Some(1), None] {
        let mut e = RulesEngine::new();
        let restored = e
            .load_replay_log(&log, &defs(), prefix)
            .unwrap()
            .session
            .unwrap();
        assert_eq!(
            e.get_omniscient_state(restored).unwrap().sandboxed,
            prefix != Some(0)
        );
    }
    log.sandbox_latch_at = Some(99);
    assert!(log.encode().is_err());
    log.sandbox_latch_at = None;
    assert!(
        RulesEngine::new()
            .load_replay_log(&log, &defs(), None)
            .is_err()
    );
}

/// REQ-API-005: the wrapper pins the tokens a match created and its log loads, on a bare engine and
/// through a recorder, which exports it again.
#[test]
fn req_api_005_recorder_exports_derived_definitions() {
    use super::load_tests::{makers, play_all, token_config, unknown_ids};
    let cards = makers();
    let mut rec = ReplayRecorder::new(RulesEngine::new());
    rec.register_card_definitions(cards.clone());
    let id = rec.create_match(token_config(&cards), 7).expect("match");
    play_all(&mut rec, id, 60);
    let log = rec.export_replay_log(id).expect("export");
    assert_eq!(rec.engine().export_replay_log(id).as_ref(), Ok(&log));
    assert_eq!(unknown_ids(&log, &cards).len(), 2);
    let hash = Some(log.final_state_hash().to_owned());
    let r = RulesEngine::new()
        .load_replay_log(&log, &cards, None)
        .expect("loads");
    assert_eq!(r.state_hash, hash, "{}", r.drift);
    let mut other = ReplayRecorder::new(RulesEngine::new());
    let r = other.load_replay_log(&log, &cards, None).expect("loads");
    assert_eq!(r.state_hash, hash, "{}", r.drift);
    assert!(r.unconfirmed_definitions.is_empty());
    let id = r.session.expect("session");
    assert_eq!(other.export_replay_log(id), Ok(log));
}
