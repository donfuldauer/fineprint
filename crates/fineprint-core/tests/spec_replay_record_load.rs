// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Recording and loading (REQ-API-005; SRS 13.5): a recorded game replays to the identical
//! final state hash, prefix replays match the live game, the recorder is observably
//! transparent, refused calls record nothing. Black-box.

#[path = "spec_replay_support.rs"]
mod support;

use fineprint_core::api::{
    ApiError, CardDatabaseArtifact, GameOverReason, IRulesEngine, MatchSessionId,
    PriorityYieldConfig, RulesEngine, YieldPoint,
};
use fineprint_core::choice::{ChoiceResponse, RequestId};
use fineprint_core::format::TimeoutPolicy;
use fineprint_core::replay::{
    ReplayAction, ReplayError, ReplayLog, ReplayRecorder, load_replay_log,
};
use support::*;

/// Loads `log` into a fresh engine with the library as database.
fn load(
    log: &ReplayLog,
    up_to: Option<usize>,
) -> (
    RulesEngine,
    Result<fineprint_core::replay::ReplayLoadResult, ReplayError>,
) {
    let mut e = empty_engine();
    let r = load_replay_log(&mut e, log, &library(), up_to);
    (e, r)
}

/// REQ-API-005 (acceptance): a complete recorded game replays to the identical final hash, on
/// ten fresh engines, from the in-memory log and from the encoded/decoded log.
#[test]
fn req_api_005_recorded_game_replays_to_identical_final_hash() {
    let p = play_full(11);
    assert!(p.results.last().unwrap().game_over.is_some(), "game over");
    let log = p.log.clone();
    let decoded = ReplayLog::decode(&log.encode().unwrap()).unwrap();
    assert_eq!(decoded, log);
    let want = log.final_state_hash().to_string();
    assert_eq!(want, *p.hashes.last().unwrap());
    for l in [&log, &decoded] {
        for _ in 0..10 {
            let (e, r) = load(l, None);
            let r = r.expect("load");
            assert!(r.drift.is_empty(), "{:?}", r.drift);
            assert_eq!(r.applied_actions, l.actions.len());
            assert_eq!(r.state_hash.as_deref(), Some(want.as_str()));
            let s = r.session.expect("session");
            assert_eq!(live_hash(&e, s), want, "live state of the new session");
            assert_eq!(pending(&e, s), None, "game is over");
            assert!(e.game_over(s).unwrap().is_some());
        }
    }
}

/// REQ-API-005, REQ-API-002 (CR 103.5): a replay whose format asks for an absurd starting hand
/// is refused before a single card is drawn.
#[test]
fn req_api_005_absurd_starting_hand_is_refused_up_front() {
    let mut log = play_short(11, 0).log;
    log.header.format.starting_hand_size = u32::MAX;
    log.header.format_hash = fineprint_core::replay::format_hash(&log.header.format).unwrap();
    let log = ReplayLog::decode(&log.encode().unwrap()).unwrap();
    let (_, r) = load(&log, None);
    assert!(
        matches!(r, Err(ReplayError::Api(ApiError::InvalidFormat))),
        "{r:?}"
    );
}

/// REQ-API-005: two recordings of the same inputs encode to identical bytes; different seeds
/// give different final hashes.
#[test]
fn req_api_005_recording_is_deterministic() {
    let a = play_full(21).log.encode().unwrap();
    let b = play_full(21).log.encode().unwrap();
    assert_eq!(a, b);
    let mut finals = Vec::new();
    for seed in [1u64, 2, 3, 4, 5] {
        finals.push(play_full(seed).log.final_state_hash().to_string());
    }
    finals.sort();
    finals.dedup();
    assert!(
        finals.len() >= 2,
        "different seeds give different games: {finals:?}"
    );
}

/// REQ-API-005: `up_to_action_index` applies exactly the first n actions; the session is at the
/// recorded game's state at that moment (hash and pending choice).
#[test]
fn req_api_005_up_to_prefixes_match_the_live_game() {
    let p = play_full(8);
    let len = p.log.actions.len();
    assert!(len > 10);
    let mut indices = vec![0usize, 1, 2, 3, len / 2, len - 2, len - 1, len];
    indices.dedup();
    for n in indices {
        let (e, r) = load(&p.log, Some(n));
        let r = r.unwrap_or_else(|err| panic!("up_to {n}: {err}"));
        assert!(r.drift.is_empty());
        assert_eq!(r.applied_actions, n);
        assert_eq!(
            r.state_hash.as_deref(),
            Some(p.log.state_hashes[n].as_str())
        );
        let s = r.session.expect("session");
        assert_eq!(live_hash(&e, s), p.hashes[n]);
        assert_eq!(
            pending(&e, s),
            p.pendings[n],
            "pending choice after {n} actions"
        );
    }
    // None == Some(len).
    let (_, a) = load(&p.log, None);
    let (_, b) = load(&p.log, Some(len));
    assert_eq!(a.unwrap(), b.unwrap());
    // Beyond the end.
    let (e, r) = load(&p.log, Some(len + 1));
    assert_eq!(
        r.unwrap_err(),
        ReplayError::IndexOutOfRange {
            index: len + 1,
            len
        }
    );
    assert_eq!(
        e.get_pending_choice(MatchSessionId(1)),
        Err(ApiError::UnknownSession),
        "nothing was created"
    );
    let (_, r) = load(&p.log, Some(usize::MAX));
    assert!(matches!(r, Err(ReplayError::IndexOutOfRange { .. })));
    // A prefix session can be played on: finishing it reaches the recorded final hash.
    let (mut e, r) = load(&p.log, Some(len / 2));
    let s = r.unwrap().session.unwrap();
    let mut guard = 0;
    while let Some(req) = pending(&e, s) {
        respond(
            &mut e,
            s,
            req.chooser,
            req.request_id,
            scripted_answer(&req),
        )
        .unwrap();
        guard += 1;
        assert!(guard < STEP_BOUND);
    }
    assert_eq!(live_hash(&e, s), p.log.final_state_hash());
}

/// REQ-API-005: a game ended by `concede` and one ended by `submit_timeout` under GAME_LOSS
/// replay to the same final hash and the same game over.
#[test]
fn req_api_005_concede_and_timeout_games_replay() {
    let steps_c = [Step::Answer, Step::Answer, Step::Answer, Step::Concede(P1)];
    let c = play_with(cfg(), 13, &steps_c, false);
    assert_eq!(
        c.log.actions.last(),
        Some(&ReplayAction::Concede { player: P1 })
    );
    let go = c
        .results
        .last()
        .unwrap()
        .game_over
        .clone()
        .expect("game over");
    assert_eq!(go.reason, GameOverReason::Concede);

    let steps_t = [Step::Answer, Step::Answer, Step::TimeoutChooser];
    let t = play_with(config(TimeoutPolicy::GameLoss), 13, &steps_t, false);
    let go_t = t
        .results
        .last()
        .unwrap()
        .game_over
        .clone()
        .expect("game over");
    assert_eq!(go_t.reason, GameOverReason::Timeout);
    assert!(matches!(
        t.log.actions.last(),
        Some(ReplayAction::Timeout { .. })
    ));

    for (p, want_go) in [(&c, go), (&t, go_t)] {
        for l in [
            p.log.clone(),
            ReplayLog::decode(&p.log.encode().unwrap()).unwrap(),
        ] {
            let (e, r) = load(&l, None);
            let r = r.unwrap();
            assert!(r.drift.is_empty());
            assert_eq!(r.applied_actions, l.actions.len());
            assert_eq!(r.state_hash.as_deref(), Some(l.final_state_hash()));
            let s = r.session.unwrap();
            assert_eq!(live_hash(&e, s), l.final_state_hash());
            assert_eq!(e.game_over(s).unwrap(), Some(want_go.clone()));
        }
    }
    // A timeout under the default policy is recorded like any other answer and replays.
    let d = play_with(
        cfg(),
        14,
        &[Step::Answer, Step::TimeoutChooser, Step::Answer],
        false,
    );
    assert!(matches!(d.log.actions[1], ReplayAction::Timeout { .. }));
    let (e, r) = load(&d.log, None);
    let r = r.unwrap();
    assert_eq!(live_hash(&e, r.session.unwrap()), *d.hashes.last().unwrap());
}

/// REQ-API-005: a replayed session is a normal session: both a recorded and a replayed
/// session reach the same results when played on.
#[test]
fn req_api_005_replayed_session_continues_like_the_live_one() {
    let p = play_with(cfg(), 31, &[Step::Answer; 9], false);
    let mut live = p.rec;
    let (mut e, r) = load(&p.log, None);
    let s2 = r.unwrap().session.unwrap();
    for _ in 0..15 {
        let a = pending(&live, p.session).expect("pending");
        let b = pending(&e, s2).expect("pending");
        assert_eq!(a, b);
        let ra = respond(
            &mut live,
            p.session,
            a.chooser,
            a.request_id,
            scripted_answer(&a),
        );
        let rb = respond(&mut e, s2, b.chooser, b.request_id, scripted_answer(&b));
        assert_eq!(ra, rb);
        assert_eq!(live_hash(&live, p.session), live_hash(&e, s2));
    }
}

/// REQ-API-005: the recorder is observably transparent: the same scripted game on a bare engine
/// and on a recorder gives equal results, pending choices and serialized state at every step.
#[test]
fn req_api_005_recorder_is_transparent() {
    let mut bare = bare_engine();
    let mut rec = recorder();
    assert_eq!(bare.engine_info(), rec.engine_info());
    let (sb, sr) = (
        bare.create_match(cfg(), 17).unwrap(),
        rec.create_match(cfg(), 17).unwrap(),
    );
    assert_eq!(sb, sr);
    assert_eq!(bare.serialize_state(sb), rec.serialize_state(sr));
    assert_eq!(bare.get_pending_choice(sb), rec.get_pending_choice(sr));
    assert_eq!(
        bare.get_omniscient_state(sb),
        rec.get_omniscient_state(sr),
        "omniscient state"
    );
    assert_eq!(
        bare.validate_deck(&deck(&SEAT0_DECK), &tiny_format(TimeoutPolicy::AutoPass)),
        rec.validate_deck(&deck(&SEAT0_DECK), &tiny_format(TimeoutPolicy::AutoPass))
    );
    // The mismatch of create_match errors is transparent as well.
    let mut bad = cfg();
    bad.decks.pop();
    assert_eq!(bare.create_match(bad.clone(), 1), rec.create_match(bad, 1));
    for i in 0..60 {
        let a = pending(&bare, sb).expect("pending");
        assert_eq!(Some(a.clone()), pending(&rec, sr));
        let ans = scripted_answer(&a);
        let y = PriorityYieldConfig {
            auto_pass_until: Some(YieldPoint::EndOfStep),
        };
        if i % 7 == 0 {
            assert_eq!(
                bare.set_player_yields(sb, a.chooser, y.clone()),
                rec.set_player_yields(sr, a.chooser, y)
            );
        }
        let x = respond(&mut bare, sb, a.chooser, a.request_id, ans.clone());
        let y = respond(&mut rec, sr, a.chooser, a.request_id, ans);
        assert_eq!(x, y, "StepResult at step {i}");
        assert_eq!(bare.get_pending_choice(sb), rec.get_pending_choice(sr));
        assert_eq!(
            bare.serialize_state(sb),
            rec.serialize_state(sr),
            "state bytes {i}"
        );
        assert_eq!(
            bare.get_player_view(sb, fineprint_core::api::Viewer::Spectator),
            rec.get_player_view(sr, fineprint_core::api::Viewer::Spectator)
        );
    }
    // Concede, timeout and their errors.
    assert_eq!(bare.submit_timeout(sb, P1), rec.submit_timeout(sr, P1));
    assert_eq!(bare.concede(sb, P2), rec.concede(sr, P2));
    assert_eq!(
        bare.concede(sb, P2),
        rec.concede(sr, P2),
        "GameOver is transparent"
    );
    assert_eq!(bare.serialize_state(sb), rec.serialize_state(sr));
}

/// REQ-API-005: a refused call changes nothing and appends no action.
#[test]
fn req_api_005_refused_calls_record_nothing() {
    let mut bare = bare_engine();
    let mut rec = recorder();
    let s = rec.create_match(cfg(), 19).unwrap();
    let sb = bare.create_match(cfg(), 19).unwrap();
    for _ in 0..4 {
        let a = pending(&rec, s).unwrap();
        respond(&mut rec, s, a.chooser, a.request_id, scripted_answer(&a)).unwrap();
        respond(&mut bare, sb, a.chooser, a.request_id, scripted_answer(&a)).unwrap();
    }
    let before = rec.export_replay_log(s).unwrap();
    let bytes_before = rec.serialize_state(s).unwrap();
    let a = pending(&rec, s).unwrap();
    let other = if a.chooser == P1 { P2 } else { P1 };
    let pass = ChoiceResponse::PassPriority;

    let stale = RequestId::new(a.request_id.get() + 1000);
    let r1 = respond(&mut rec, s, a.chooser, stale, pass.clone());
    assert_eq!(r1, respond(&mut bare, sb, a.chooser, stale, pass.clone()));
    assert!(r1.is_err());
    let r2 = respond(&mut rec, s, other, a.request_id, pass.clone());
    assert_eq!(
        r2,
        respond(&mut bare, sb, other, a.request_id, pass.clone())
    );
    assert!(r2.is_err());
    let r3 = respond(
        &mut rec,
        s,
        a.chooser,
        a.request_id,
        ChoiceResponse::TakeMulligan,
    );
    assert_eq!(
        r3,
        respond(
            &mut bare,
            sb,
            a.chooser,
            a.request_id,
            ChoiceResponse::TakeMulligan
        )
    );
    let unk = unknown_session();
    let r4 = respond(&mut rec, unk, P1, RequestId::new(0), pass.clone());
    assert_eq!(
        r4,
        respond(&mut bare, unk, P1, RequestId::new(0), pass.clone())
    );
    assert_eq!(r4, Err(ApiError::UnknownSession));
    let stranger = fineprint_base::ids::PlayerId::new(77);
    let r5 = respond(&mut rec, s, stranger, a.request_id, pass.clone());
    assert_eq!(r5, respond(&mut bare, sb, stranger, a.request_id, pass));
    assert!(r5.is_err());
    assert_eq!(rec.concede(s, stranger), bare.concede(sb, stranger));
    assert!(rec.concede(s, stranger).is_err());
    assert_eq!(rec.concede(unk, P1), Err(ApiError::UnknownSession));
    assert_eq!(rec.submit_timeout(unk, P1), Err(ApiError::UnknownSession));
    assert_eq!(
        rec.submit_timeout(s, stranger),
        bare.submit_timeout(sb, stranger)
    );
    assert!(rec.submit_timeout(s, stranger).is_err());

    let after = rec.export_replay_log(s).unwrap();
    assert_eq!(after.actions.len(), 4, "refused calls append nothing");
    assert_eq!(after, before);
    assert_eq!(rec.serialize_state(s).unwrap(), bytes_before);
    assert_eq!(bare.serialize_state(sb).unwrap(), bytes_before);

    // After the game is over every call is refused and nothing more is recorded.
    rec.concede(s, P1).unwrap();
    let n = rec.export_replay_log(s).unwrap().actions.len();
    assert_eq!(n, 5);
    assert_eq!(rec.concede(s, P2), Err(ApiError::GameOver));
    assert_eq!(rec.submit_timeout(s, P1), Err(ApiError::GameOver));
    assert_eq!(
        respond(
            &mut rec,
            s,
            P1,
            RequestId::new(5),
            ChoiceResponse::PassPriority
        ),
        Err(ApiError::GameOver)
    );
    assert_eq!(rec.export_replay_log(s).unwrap().actions.len(), n);
}

/// REQ-API-005: sessions from `deserialize_state` and unknown sessions are not recorded.
#[test]
fn req_api_005_restored_and_unknown_sessions_are_not_recorded() {
    let mut rec = recorder();
    let s = rec.create_match(cfg(), 23).unwrap();
    for _ in 0..3 {
        let a = pending(&rec, s).unwrap();
        respond(&mut rec, s, a.chooser, a.request_id, scripted_answer(&a)).unwrap();
    }
    let bytes = rec.serialize_state(s).unwrap();
    let s2 = rec.deserialize_state(&bytes).expect("deserialize");
    assert_ne!(s, s2);
    assert!(matches!(
        rec.export_replay_log(s2),
        Err(ReplayError::NotRecorded)
    ));
    // Playing the restored session does not make it recorded.
    let a = pending(&rec, s2).unwrap();
    respond(&mut rec, s2, a.chooser, a.request_id, scripted_answer(&a)).unwrap();
    assert!(matches!(
        rec.export_replay_log(s2),
        Err(ReplayError::NotRecorded)
    ));
    assert!(matches!(
        rec.export_replay_log(unknown_session()),
        Err(ReplayError::NotRecorded)
    ));
    // The original recording is intact.
    assert_eq!(rec.export_replay_log(s).unwrap().actions.len(), 3);
    // A garbage payload is refused like the bare engine refuses it.
    let mut bare = bare_engine();
    assert_eq!(
        rec.deserialize_state(&[1, 2, 3]),
        bare.deserialize_state(&[1, 2, 3])
    );
}

/// REQ-API-005: a card registered on the inner engine before wrapping is unknown to the
/// recorder (`MissingDefinition`); `with_definitions` fixes it.
#[test]
fn req_api_005_cards_registered_before_wrapping() {
    let mut inner = RulesEngine::new();
    assert!(
        inner
            .register_card_definitions(library())
            .rejected
            .is_empty()
    );
    let mut rec = ReplayRecorder::new(inner);
    let s = rec
        .create_match(cfg(), 3)
        .expect("create_match is transparent");
    match rec.export_replay_log(s) {
        Err(ReplayError::MissingDefinition(id)) => {
            assert!(deck_ids().contains(&id), "{id} is a deck card");
        }
        other => panic!("expected MissingDefinition, got {other:?}"),
    }

    let mut inner = RulesEngine::new();
    assert!(
        inner
            .register_card_definitions(library())
            .rejected
            .is_empty()
    );
    let mut rec = ReplayRecorder::with_definitions(inner, &library());
    let s = rec.create_match(cfg(), 3).unwrap();
    let a = pending(&rec, s).unwrap();
    respond(&mut rec, s, a.chooser, a.request_id, scripted_answer(&a)).unwrap();
    let log = rec.export_replay_log(s).unwrap();
    assert_eq!(log.header.definition_hashes.len(), deck_ids().len());
    assert_eq!(log.actions.len(), 1);
    // Equal to a recording through the recorder.
    let q = play_with(cfg(), 3, &[Step::Answer], false);
    assert_eq!(log, q.log);

    // A partial list: only the listed definitions are known.
    let lib = library();
    let part: Vec<_> = lib
        .iter()
        .filter(|d| d.card_def_id != ID_RED_3_1)
        .cloned()
        .collect();
    let mut inner = RulesEngine::new();
    inner.register_card_definitions(lib.clone());
    let mut rec = ReplayRecorder::with_definitions(inner, &part);
    let s = rec.create_match(cfg(), 3).unwrap();
    assert_eq!(
        rec.export_replay_log(s).unwrap_err(),
        ReplayError::MissingDefinition(ID_RED_3_1.to_string())
    );
}

/// REQ-API-005: cards registered through `register_card_database` are tracked too.
#[test]
fn req_api_005_register_card_database_is_tracked() {
    let mut rec = ReplayRecorder::new(RulesEngine::new());
    let report = rec.register_card_database(CardDatabaseArtifact::InMemory {
        database_version: "test-db-1".to_string(),
        cards: library(),
    });
    assert!(report.rejected.is_empty());
    let s = rec.create_match(cfg(), 5).unwrap();
    let a = pending(&rec, s).unwrap();
    respond(&mut rec, s, a.chooser, a.request_id, scripted_answer(&a)).unwrap();
    let log = rec.export_replay_log(s).unwrap();
    let lib = library();
    for id in deck_ids() {
        assert_eq!(
            log.header.definition_hashes.get(&id),
            Some(&by_id(&lib, &id).definition_hash)
        );
    }
    assert_eq!(log, play_with(cfg(), 5, &[Step::Answer], false).log);
}

/// REQ-API-005: `engine()` and `into_inner()` give the engine with its sessions.
#[test]
fn req_api_005_engine_access() {
    let p = play_with(cfg(), 29, &[Step::Answer; 5], false);
    let want = p.hashes[5].clone();
    assert_eq!(live_hash(p.rec.engine(), p.session), want);
    let inner: RulesEngine = p.rec.into_inner();
    assert_eq!(live_hash(&inner, p.session), want);
    assert_eq!(inner.get_pending_choice(p.session).unwrap(), p.pendings[5]);
    // The exported log replays on the unwrapped engine's twin.
    let (e, r) = load(&p.log, None);
    assert_eq!(live_hash(&e, r.unwrap().session.unwrap()), want);
}
