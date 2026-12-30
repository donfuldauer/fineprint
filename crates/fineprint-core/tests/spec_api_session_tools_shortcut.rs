// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A shortcut that ends with the turn at the latest (REQ-LOOP-001, REQ-API-002, REQ-API-005,
//! REQ-NFR-006; CR 733.2a, 733.2b, 733.2c).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use fineprint_core::choice::ShortcutUntil;
use fineprint_core::replay::{ReplayLog, load_replay_log};
use fineprint_core::zones::{Position, ZoneId};
use live::*;

const ORB: &str = "test.orb";
const EOT: Option<ShortcutUntil> = Some(ShortcutUntil::EndOfTurn);
type Steps = Vec<(PlayerId, R)>;

/// "At the beginning of each end step, you gain 1 life."
fn orb() -> CardDefinitionDSL {
    let trigger = json!({"mode": "PHASE_STEP", "step": "END", "whose": everyone()});
    let ability = triggered("chime", trigger, json!([gain(1)]));
    card(ORB, "Artifact", &[], "{0}", json!([ability]))
}
fn cards() -> [CardDefinitionDSL; 2] {
    [console(vec![button("life", json!([gain(1)]))]), orb()]
}
/// Player 1 has priority in the first main phase. The orb is under `orb_of`, if anyone.
fn table(orb_of: Option<PlayerId>) -> Table {
    let mut t = staged_with(2, vec![button("life", json!([gain(1)]))], vec![orb()]);
    if let Some(player) = orb_of {
        t.sandbox(SandboxCommand::SpawnCard {
            card_def_id: ORB.into(),
            zone: ZoneId::Battlefield,
            position: Position::Top,
            owner: player,
            controller: player,
            face_down: false,
        });
    }
    t
}
fn turn_number(t: &Table) -> u64 {
    t.view()["turnInfo"]["turnNumber"].as_u64().unwrap()
}
fn passes(players: impl IntoIterator<Item = PlayerId>) -> Steps {
    players.into_iter().map(|p| (p, R::PassPriority)).collect()
}
/// Everyone passes on a copy of the match while `more` holds: who passed.
fn who_passes(t: &mut Table, more: impl Fn(&Table) -> bool) -> Vec<PlayerId> {
    let copy = t.restored();
    within(t, copy, |t| {
        let mut out = vec![];
        while more(t) {
            assert!(has_priority(t), "{:?}", t.request());
            out.push(t.request().chooser);
            t.answer(R::PassPriority);
            assert!(out.len() < 100);
        }
        out
    })
}
fn propose(t: &mut Table, steps: Steps, until: Option<ShortcutUntil>) {
    let r = match until {
        None => t.engine.propose_shortcut(t.session, P1, steps),
        Some(u) => t.engine.propose_shortcut_until(t.session, P1, steps, u),
    };
    r.unwrap();
    let ChoicePayload::ShortcutResponse { until: told, .. } = t.request().payload else {
        panic!("{:?}", t.request())
    };
    assert_eq!(told, until, "REQ-API-002: the other player is told");
}
/// Passes to the end of this turn, and ten more in the next one.
fn too_many(t: &mut Table) -> (usize, Steps) {
    let mut players = who_passes(t, |t| turn_number(t) == 1);
    let turn = players.len();
    players.extend([P2, P1].repeat(5));
    (turn, passes(players))
}
/// The public game and who decides.
fn place(t: &Table) -> (Value, Value, PlayerId) {
    let v = t.view();
    let zones = v["zones"].clone();
    (zones, v["turnInfo"].clone(), t.request().chooser)
}
/// The match after `n` passes one by one.
fn passed(t: &mut Table, n: usize) -> (Value, Value, PlayerId) {
    let copy = t.restored();
    within(t, copy, |t| {
        (0..n).for_each(|_| t.answer(R::PassPriority));
        place(t)
    })
}

/// REQ-LOOP-001, CR 733.2a: play stops when the turn ends. Without the limit it goes on.
#[test]
fn req_loop_001_stops_as_the_turn_ends() {
    let mut t = table(None);
    let (turn, steps) = too_many(&mut t);
    let (end, beyond) = (passed(&mut t, turn), passed(&mut t, steps.len()));
    assert_ne!(end, beyond);
    let plain = plain_fork(&mut t);
    within(&mut t, plain, |t| {
        propose(t, steps.clone(), None);
        t.answer(R::Accept);
        assert_eq!(place(t), beyond, "no limit");
    });
    propose(&mut t, steps, EOT);
    t.answer(R::Accept);
    assert_eq!(turn_number(&t), 2);
    assert_eq!(place(&t), end);
    assert!(has_priority(&t));
}

/// REQ-LOOP-001: too few passes end earlier, like any shortcut.
#[test]
fn req_loop_001_the_limit_adds_no_passes() {
    let mut t = table(None);
    let want = passed(&mut t, 3);
    propose(&mut t, passes([P1, P2, P1]), EOT);
    t.answer(R::Accept);
    assert_eq!(place(&t), want);
    assert_eq!(turn_number(&t), 1);
}

/// REQ-LOOP-001, CR 733.2a: a new object of another player on the stack stops it at once, also
/// when the next pass would be the right one. An object of the proposer doesn't.
#[test]
fn req_loop_001_stops_at_an_object_of_another_player() {
    for owner in [P1, P2] {
        let mut t = table(Some(owner));
        let (turn, steps) = too_many(&mut t);
        let chime = who_passes(&mut t, |t| t.stack_len() == 0).len();
        assert!(chime < turn);
        let own = owner == P1;
        let want = passed(&mut t, if own { turn } else { chime });
        propose(&mut t, steps, EOT);
        t.answer(R::Accept);
        assert_eq!(place(&t), want, "{owner:?}");
        assert_eq!(t.stack_len(), usize::from(!own));
        assert_eq!(turn_number(&t), if own { 2 } else { 1 });
    }
}

/// REQ-LOOP-001, CR 733.2b, 733.2c: another player shortens it as any shortcut. Who named a place
/// in the next turn hasn't come to it, and may pass there.
#[test]
fn req_loop_001_shortened() {
    let mut t = table(None);
    let (turn, steps) = too_many(&mut t);
    let shorten = |t: &mut Table, at: usize, until| {
        let copy = plain_fork(t);
        let steps = steps.clone();
        within(t, copy, |t| {
            propose(t, steps, until);
            let at_index = u64::try_from(at).unwrap();
            t.answer(R::Shorten { at_index });
            let can = match t.request().payload {
                ChoicePayload::PriorityAction {
                    can_propose_shortcut,
                    ..
                } => can_propose_shortcut,
                other => panic!("{other:?}"),
            };
            (place(t), can)
        })
    };
    // Inside the turn: the player has to do something else there.
    let early = passed(&mut t, 3);
    assert_eq!(shorten(&mut t, 3, EOT), (early, false));
    // At the first decision of the next turn, which is after the end.
    let end = passed(&mut t, turn);
    assert_eq!(steps[turn].0, P2);
    assert_eq!(shorten(&mut t, turn, EOT), (end.clone(), true));
    assert_eq!(shorten(&mut t, turn, None), (end, false));
}

/// REQ-API-002, R12: it has only passes, one to 256, and starts with the proposer. A refusal
/// changes nothing.
#[test]
fn req_api_002_refused_proposals() {
    let mut t = table(None);
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("{:?}", t.request())
    };
    let action = actions.iter().find(|a| matches!(a, R::Activate { .. }));
    let action = action.expect("the console's ability").clone();
    let mut mixed = passes([P1, P2]);
    mixed.push((P1, action.clone()));
    let too_long = passes([P1, P2].repeat(129));
    let saved = bytes(&t.engine, t.session);
    for steps in [
        vec![(P1, action)],
        mixed,
        vec![],
        passes([P2, P1]),
        too_long,
    ] {
        let n = steps.len();
        let until = ShortcutUntil::EndOfTurn;
        let r = t.engine.propose_shortcut_until(t.session, P1, steps, until);
        assert!(r.is_err(), "{n} steps");
        assert_eq!(bytes(&t.engine, t.session), saved, "{n} steps");
    }
}

/// REQ-NFR-006, REQ-CORE-006: the open negotiation is saved with its limit, and the checkpoint
/// covers it.
#[test]
fn req_nfr_006_a_save_keeps_the_limit() {
    let build = |limited: bool| {
        let mut t = table(None);
        let (_, steps) = too_many(&mut t);
        propose(&mut t, steps, limited.then_some(ShortcutUntil::EndOfTurn));
        t
    };
    assert_covered(build, |t| {
        t.answer(R::Accept);
        place(t)
    });
}

/// REQ-API-005: the replay log keeps the limit.
#[test]
fn req_api_005_the_log_keeps_the_limit() {
    let mut t = table(None);
    let (_, steps) = too_many(&mut t);
    propose(&mut t, steps, EOT);
    t.answer(R::Accept);
    let log = t.engine.export_replay_log(t.session).unwrap();
    let log = ReplayLog::decode(&log.encode().unwrap()).unwrap();
    let mut engine = RulesEngine::new();
    let r = load_replay_log(&mut engine, &log, &cards(), None).unwrap();
    assert!(r.drift.is_empty(), "{}", r.drift);
    let session = r.session.unwrap();
    let checkpoint = engine.replay_checkpoint(session).unwrap().unwrap();
    assert_eq!(checkpoint, t.checkpoint());
    assert_eq!(engine.export_replay_log(session).unwrap(), log);
}
