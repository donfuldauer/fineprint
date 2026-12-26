// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The trusted match checkpoint covers who controls another player, and what is still to come at
//! a question between two turns (REQ-NFR-006, REQ-CORE-006, REQ-API-004). Two
//! players make the same turn effect, which leaves equal records, in one order or the other.
//! Black-box: from the brief of issue #421.

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use live::*;

const ORB: &str = "test.orb";

/// The console of player 1 and an orb of `other` have the same ability, `effect`. Both players
/// use theirs once, player 1 first or (`reversed`) last. Player 1 has priority again.
fn both_use(effect: &Value, mut buttons: Vec<Value>, other: PlayerId, reversed: bool) -> Table {
    let orb = json!([button("theirs", effect.clone())]);
    let orb = card(ORB, "Enchantment", &[], "{0}", orb);
    buttons.push(button("mine", effect.clone()));
    buttons.push(aimed_button(
        "give",
        a_player(),
        json!([{"op": "GAIN_CONTROL", "player": aimed(), "objects": of_type("Enchantment"),
            "duration": {"kind": "PERMANENT"}}]),
    ));
    let mut t = staged_with(3, buttons, vec![orb]);
    t.act(ORB, None);
    press(&mut t, "give", &[at_player(other)]);
    let uses = [("mine", P1), ("theirs", other)];
    for (name, who) in if reversed { [uses[1], uses[0]] } else { uses } {
        while t.request().chooser != who {
            t.answer(R::PassPriority);
        }
        open_action(&mut t, name);
        settle(&mut t);
        while t.request().chooser != P1 {
            t.step();
        }
    }
    assert_eq!((turn_number(&t), t.stack_len()), (1, 0));
    t
}

fn turn_number(t: &Table) -> u64 {
    t.view()["turnInfo"]["turnNumber"].as_u64().unwrap()
}
/// The first decision of turn `n`.
fn begin_turn(t: &mut Table, n: u64) {
    for _ in 0..300 {
        if turn_number(t) >= n {
            assert_eq!(turn_number(t), n);
            return;
        }
        t.step();
    }
    panic!("turn {n} does not begin");
}

// ---------------------------------------------------------------------------------------------
// Control of another player.

/// Everyone who answers one of the first decisions of turn 3.
fn deciders(t: &mut Table) -> Vec<PlayerId> {
    begin_turn(t, 3);
    let mut seen = vec![];
    for _ in 0..4 {
        seen.push(t.request().chooser);
        t.step();
    }
    assert!(!seen.contains(&P3), "player 3 decides nothing: {seen:?}");
    seen
}
/// Players 1 and 2 both get control of player 3 during that player's next turn; the last effect
/// works.
fn controlled(reversed: bool) -> Table {
    let mind = turn("control_player", json!({"player": 3}));
    both_use(&json!([mind]), vec![], P2, reversed)
}

/// REQ-NFR-006, REQ-CORE-006: the order in which the two used an ability that leaves nothing
/// behind does not count, so in the other tests only what the ability does makes the difference.
#[test]
fn req_nfr_006_order_of_two_effects_that_leave_nothing() {
    let run = |reversed| {
        let effect = json!([gain_by(everyone(), 1)]);
        let mut t = both_use(&effect, vec![], P2, reversed);
        let at_once = t.checkpoint();
        begin_turn(&mut t, 2);
        let later = t.checkpoint();
        begin_turn(&mut t, 3);
        [at_once, later, t.checkpoint()]
    };
    assert_eq!(run(false), run(true));
}

/// REQ-NFR-006: who will control player 3 during that player's next turn.
#[test]
fn req_nfr_006_pending_control_of_a_player() {
    assert_covered(
        |second| {
            let mut t = controlled(second);
            begin_turn(&mut t, 2);
            t
        },
        deciders,
    );
}

/// REQ-NFR-006: who controls player 3 now, during that player's turn.
#[test]
fn req_nfr_006_active_control_of_a_player() {
    assert_covered(
        |second| {
            let mut t = controlled(second);
            begin_turn(&mut t, 3);
            assert_eq!(t.view()["turnInfo"]["activePlayerId"], "PLAYER_3");
            t
        },
        deciders,
    );
}

// ---------------------------------------------------------------------------------------------
// A question between two turns.

fn select(index: u32) -> R {
    R::SelectReplacement { index }
}
/// "Player 2 skips their next turn. When they do, you gain `n` life."
fn skip(n: i64) -> Value {
    turn("skip", json!({"player": 2, "then": [gain(n)]}))
}
/// Passes to the question which skip applies.
fn at_the_skips(t: &mut Table) {
    until_fits(t, &select(1));
    assert!(matches!(
        t.request().payload,
        ChoicePayload::ChooseReplacementEffect { .. }
    ));
    assert_eq!((turn_number(t), t.stack_len()), (1, 0));
    assert_eq!(lives(t), [20, 20, 20]);
}
/// The last skip is chosen each time. The active player and the life totals as each of the next
/// turns begins.
fn next_turns(t: &mut Table) -> Vec<(u64, String, Vec<i64>)> {
    let mut seen: Vec<(u64, String, Vec<i64>)> = vec![];
    for _ in 0..400 {
        let q = t.request();
        if let ChoicePayload::ChooseReplacementEffect { effects, .. } = &q.payload {
            t.answer(select(u32::try_from(effects.len()).unwrap() - 1));
            continue;
        }
        let v = t.view();
        let active = v["turnInfo"]["activePlayerId"].as_str().unwrap();
        if seen.last().is_none_or(|s| s.0 != turn_number(t)) {
            seen.push((turn_number(t), active.to_owned(), lives(t)));
        }
        if seen.len() == 2 {
            return seen;
        }
        t.step();
    }
    panic!("the turns do not go on: {seen:?}");
}

/// REQ-NFR-006, REQ-CORE-006: whose skip waits, while it is asked which skip applies.
#[test]
fn req_nfr_006_owner_of_a_pending_skip_between_turns() {
    assert_covered(
        |second| {
            let buttons = vec![button("skip", json!([skip(1)]))];
            let mut t = both_use(&json!([skip(5)]), buttons, P2, second);
            press(&mut t, "skip", &[]);
            at_the_skips(&mut t);
            t
        },
        |t| {
            t.answer(select(1));
            next_turns(t)
        },
    );
}

/// REQ-NFR-006, REQ-CORE-006: whose extra turn waits, while it is asked which skip applies.
#[test]
fn req_nfr_006_owner_of_a_pending_extra_turn_between_turns() {
    assert_covered(extra_turn_waits, next_turns);
}
/// Players 1 and 3 get extra turns, one after the other. One of player 2 comes before these, for
/// which two skips wait.
fn extra_turn_waits(reversed: bool) -> Table {
    let buttons = vec![
        button("skip", json!([skip(1), skip(5)])),
        button("extra", json!([turn("extra_turn", json!({"player": 2}))])),
    ];
    let mut t = both_use(
        &json!([turn("extra_turn", json!({}))]),
        buttons,
        P3,
        reversed,
    );
    press(&mut t, "extra", &[]);
    press(&mut t, "skip", &[]);
    at_the_skips(&mut t);
    t
}

/// REQ-NFR-006, REQ-CORE-006: which skip was chosen for the turn before, when the next question
/// follows without another decision.
#[test]
fn req_nfr_006_skip_chosen_at_the_question_before() {
    assert_covered(
        |second| {
            let buttons = vec![
                button("skip", json!([skip(1), skip(5), skip(10)])),
                button("extra", json!([turn("extra_turn", json!({"player": 2}))])),
            ];
            let mut t = staged(3, buttons);
            press(&mut t, "extra", &[]);
            press(&mut t, "skip", &[]);
            at_the_skips(&mut t);
            t.answer(select(second.into()));
            let ChoicePayload::ChooseReplacementEffect { effects, .. } = t.request().payload else {
                panic!("the next skip is asked for: {:?}", t.request())
            };
            assert_eq!(effects.len(), 2);
            t
        },
        next_turns,
    );
}

/// REQ-API-004, REQ-API-005, REQ-NFR-006: a match saved, forked or edited at the question between
/// two turns goes on in the same way.
#[test]
fn req_api_004_copies_made_between_two_turns_go_on() {
    let expected = next_turns(&mut extra_turn_waits(false));
    let mut t = extra_turn_waits(false);
    let prior = [(CONSOLE, 60), (ORB, 60)];
    let here = t.checkpoint();
    let exact = [t.session, t.restored(), plain_fork(&mut t)];
    let samples = [P1, P2, P3].map(|p| t.salted_fork(Some(p), &prior, 3));
    for s in exact {
        assert_eq!(checkpoint_of(&t, s), here);
    }
    for s in samples {
        assert_eq!(pending(&t.engine, s).unwrap().payload, t.request().payload);
        assert_eq!(within(&mut t, s, next_turns), expected, "a sample");
    }
    for settle in [false, true] {
        let request = SandboxRequest {
            command: SandboxCommand::MutatePlayer {
                player: P3,
                mutations: vec![PlayerMutation::SetLife(33)],
            },
            run_sba_and_triggers_after: settle,
        };
        let copies = [plain_fork(&mut t), t.restored()];
        for s in copies {
            t.engine.execute_sandbox_command(s, &request).unwrap();
        }
        let again = within(&mut t, copies[0], |t| t.restored());
        let edited = checkpoint_of(&t, copies[0]);
        assert_ne!(edited, here, "the life total counts");
        let mut edited_turns = expected.clone();
        for turn in &mut edited_turns {
            turn.2[2] = 33;
        }
        for s in [copies[0], copies[1], again] {
            assert_eq!(checkpoint_of(&t, s), edited, "settle {settle}");
            let then = within(&mut t, s, next_turns);
            assert_eq!(then, edited_turns, "settle {settle}");
        }
    }
    for s in exact {
        assert_eq!(within(&mut t, s, next_turns), expected);
    }
}
