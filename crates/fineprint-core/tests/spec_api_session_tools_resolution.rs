// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Several sandbox edits at one question inside a resolution (REQ-API-003, REQ-NFR-006, CR 104.4b;
//! issue #503).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use fineprint_core::events::Phase;
use fineprint_core::replay::{ReplayLog, load_replay_log};
use live::*;

fn abilities() -> Vec<Value> {
    vec![button("ask", json!([may(gain(1)), gain(2)]))]
}
/// "You may gain 1 life, then gain 2 life", at its question.
fn at_the_question() -> Table {
    let mut t = staged(2, abilities());
    hold(&mut t, "ask", &[]);
    until_fits(&mut t, &R::Yes);
    assert_eq!(t.stack_len(), 1);
    t
}
fn set_life(t: &mut Table, life: i64, settle: bool) {
    let request = SandboxRequest {
        command: SandboxCommand::MutatePlayer {
            player: P1,
            mutations: vec![PlayerMutation::SetLife(life)],
        },
        run_sba_and_triggers_after: settle,
    };
    let r = t.engine.execute_sandbox_command(t.session, &request);
    let r = r.unwrap_or_else(|e| panic!("{life} {settle}: {e:?}"));
    assert!(r.game_over.is_none(), "{life} {settle}: {:?}", r.game_over);
    assert_eq!(t.life(1), life);
}
/// The open question without its number.
fn question(t: &Table) -> String {
    let q = t.request();
    format!("{:?} {:?} {:?}", q.chooser, q.reason, q.payload)
}

/// Edits the life total at the question, settling as `settles` tells, saving and restoring
/// before every later edit if `saves`. The question stays and the effect finishes.
fn edits(settles: &[bool], saves: bool) {
    let mut t = at_the_question();
    let asked = question(&t);
    let mut life = t.life(1);
    for (i, &settle) in settles.iter().enumerate() {
        if saves && i > 0 {
            t.session = t.restored();
        }
        life = 30 + i64::try_from(i).unwrap();
        set_life(&mut t, life, settle);
        assert_eq!(question(&t), asked, "{settles:?}, saves {saves}, edit {i}");
        assert_eq!(t.stack_len(), 1);
    }
    let copy = t.restored();
    for session in [t.session, copy] {
        within(&mut t, session, |t| {
            t.answer(R::Yes);
            settle(t);
            assert_eq!(t.life(1), life + 3, "{settles:?}, saves {saves}");
        });
    }
    assert_eq!(t.checkpoint(), checkpoint_of(&t, copy));
}

/// REQ-API-003: every row of the table of the issue, and three edits.
#[test]
fn req_api_003_edits_at_a_question_keep_it() {
    for settles in [
        &[true, true][..],
        &[true, false],
        &[false, true],
        &[false, false],
        &[true, true, true],
    ] {
        edits(settles, false);
    }
}

/// REQ-API-003, REQ-NFR-006: the same with a save and a restore between the edits.
#[test]
fn req_api_003_edits_with_a_restore_between() {
    for settles in [
        &[true, true][..],
        &[true, false],
        &[false, true],
        &[true, true, true],
    ] {
        edits(settles, true);
    }
}

/// REQ-API-003: both settle at priority.
#[test]
fn req_api_003_edits_at_priority() {
    let mut t = staged(2, abilities());
    for life in [30, 31, 32] {
        set_life(&mut t, life, true);
        assert!(has_priority(&t));
    }
    press(&mut t, "ask", &[R::Yes]);
    assert_eq!(t.life(1), 35);
}

/// REQ-API-003: an edit that can't be applied at the question is refused and changes nothing.
#[test]
fn req_api_003_an_edit_that_cannot_apply_changes_nothing() {
    let mut t = at_the_question();
    set_life(&mut t, 30, true);
    let (asked, saved) = (question(&t), bytes(&t.engine, t.session));
    let request = SandboxRequest {
        command: SandboxCommand::JumpToPhaseStep {
            phase: Phase::PostcombatMain,
            step: None,
            clear_stack: true,
            clear_combat: true,
        },
        run_sba_and_triggers_after: true,
    };
    let r = t.engine.execute_sandbox_command(t.session, &request);
    assert!(r.is_err(), "the effect that asks would be gone");
    assert_eq!(bytes(&t.engine, t.session), saved);
    assert_eq!(question(&t), asked);
    set_life(&mut t, 31, true);
    t.answer(R::Yes);
    settle(&mut t);
    assert_eq!(t.life(1), 34);
}

/// REQ-API-005: the log of a match with such edits loads.
#[test]
fn req_api_005_the_log_of_such_edits_loads() {
    let mut t = at_the_question();
    for life in [30, 31, 32] {
        set_life(&mut t, life, true);
    }
    t.answer(R::Yes);
    settle(&mut t);
    let log = t.engine.export_replay_log(t.session).unwrap();
    let log = ReplayLog::decode(&log.encode().unwrap()).unwrap();
    let mut engine = RulesEngine::new();
    let loaded = load_replay_log(&mut engine, &log, &[console(abilities())], None).unwrap();
    assert!(loaded.drift.is_empty(), "{}", loaded.drift);
    let checkpoint = engine.replay_checkpoint(loaded.session.unwrap());
    assert_eq!(checkpoint.unwrap().unwrap(), t.checkpoint());
}
