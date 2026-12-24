// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What happened before a work limit was reached stays, and saves, forks and replays reach the
//! same states (REQ-API-005, REQ-CORE-006, REQ-DSL-010; CR 608.2c). Public API only; synthetic
//! cards only.

#[path = "spec_api_work_limit_support.rs"]
mod support;

use fineprint_core::api::ForkOptions;
use support::*;

const TOP: &str = "test.top";

fn cards() -> Vec<CardDefinitionDSL> {
    let effect = json!([
        draw(lit(1)),
        may(json!([gain(10)])),
        things(squared()),
        gain(1)
    ]);
    vec![
        plain("{X}", effect),
        card(TOP, "Artifact", &[], "{99}", json!([])),
    ]
}
/// X, and then the tokens and the faults of the resolution: a control below the limit, and one
/// above it.
const CASES: [(u64, usize, usize); 2] = [(2, 4, 0), (255, 0, 1)];

/// The match at the question between the draw and the token instruction.
fn asked(x: u64) -> Live {
    let mut l = Live::new(game(cards()));
    on_top(&mut l.t, TOP);
    l.cast(SPELL, Some(x), usize::try_from(x).unwrap());
    l.both_pass();
    assert!(!has_priority(&l.t), "the choice after the draw is asked");
    assert_eq!(l.faults, 0);
    l
}
/// Another session as a match of its own.
fn other(engine: RulesEngine, session: fineprint_core::api::MatchSessionId) -> Live {
    Live::new(Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    })
}
/// Takes the offer; the spell then finishes, an instruction above the limit left out.
fn accept(l: &mut Live, tokens: usize, faults: usize) {
    l.send(R::Yes);
    assert!(has_priority(&l.t));
    assert_eq!((l.tokens(), l.t.life(1), l.faults), (tokens, 31, faults));
    assert_eq!(l.t.count("hands", TOP), 1, "the drawn card stays");
    assert_eq!(l.t.count("graveyards", SPELL), 1);
}
fn assert_same(a: &Live, b: &Live) {
    assert_eq!(a.hash(), b.hash());
    assert_eq!(
        a.t.engine.replay_checkpoint(a.t.session).unwrap(),
        b.t.engine.replay_checkpoint(b.t.session).unwrap()
    );
    assert_eq!(a.t.view(), b.t.view());
}

/// REQ-API-005, REQ-CORE-006, REQ-DSL-010, CR 608.2c: a match saved while the question is open
/// goes on in another engine exactly as the original does, now and in the next turn.
#[test]
fn req_api_005_a_save_reaches_the_limit_the_same_way() {
    for (x, tokens, faults) in CASES {
        let mut l = asked(x);
        let saved = l.t.engine.serialize_state(l.t.session).unwrap();
        let mut engine = RulesEngine::new();
        let session = engine.deserialize_state(&saved).expect("restores");
        let mut copy = other(engine, session);
        assert_same(&l, &copy);
        accept(&mut l, tokens, faults);
        accept(&mut copy, tokens, faults);
        assert_same(&l, &copy);
        // A save made after the limit was reached restores too.
        let saved = l.t.engine.serialize_state(l.t.session).unwrap();
        let mut engine = RulesEngine::new();
        let session = engine.deserialize_state(&saved).expect("restores");
        let mut late = other(engine, session);
        assert_same(&l, &late);
        for m in [&mut l, &mut copy, &mut late] {
            m.goes_on();
        }
        assert_same(&l, &copy);
        assert_same(&l, &late);
    }
}

/// REQ-API-004, REQ-CORE-006: a fork made while the question is open reaches the same result, and
/// leaves the original alone.
#[test]
fn req_core_006_a_fork_reaches_the_limit_the_same_way() {
    for (x, tokens, faults) in CASES {
        let mut l = asked(x);
        let options = ForkOptions {
            determinize_for: None,
            fork_salt: None,
            ..ForkOptions::default()
        };
        let child = l.t.engine.fork_match(l.t.session, options).expect("forks");
        let parent = l.t.session;
        let before = l.hash();
        l.t.session = child;
        accept(&mut l, tokens, faults);
        l.goes_on();
        l.t.session = parent;
        l.faults = 0;
        assert_eq!(l.hash(), before);
        accept(&mut l, tokens, faults);
        l.goes_on();
    }
}

/// REQ-API-005, REQ-CORE-006: the exported log replays to the same states, whole or up to the
/// answer that reaches the limit. The control makes no token, because loading a log needs the
/// definition of each token that was made.
#[test]
fn req_api_005_a_replay_reaches_the_limit_the_same_way() {
    for (x, tokens, faults) in [(0, 0, 0), CASES[1]] {
        let mut l = asked(x);
        accept(&mut l, tokens, faults);
        let log = l.t.engine.export_replay_log(l.t.session).unwrap();
        let mut known = cards();
        known.push(card(FILLER, "Artifact", &[], "{99}", json!([])));
        let load = |up_to: Option<usize>| {
            let mut fresh = RulesEngine::new();
            let r = fresh
                .load_replay_log(&log, &known, up_to)
                .expect("the log loads");
            assert!(r.drift.is_empty(), "{:?}", r.drift);
            other(fresh, r.session.expect("a session"))
        };
        assert_same(&load(None), &l);
        let mut prefix = load(Some(log.actions.len() - 1));
        accept(&mut prefix, tokens, faults);
        assert_same(&prefix, &l);
        prefix.goes_on();
        l.goes_on();
        assert_same(&prefix, &l);
    }
}

/// REQ-DSL-010, REQ-EVENT-002, CR 603.12: "You may create X times X tokens. If you do, gain 5
/// life.": the instruction above the limit is an action not performed. X = 1 is the control.
#[test]
fn req_dsl_010_if_you_do_sees_an_action_not_performed() {
    let reflexive = json!({"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [things(squared())],
        "effect": [gain(5)]});
    let spell = plain("{X}", json!([may(json!([reflexive])), gain(1)]));
    for (x, tokens, life, faults) in [(1, 1, 26, 0), (255, 0, 21, 1)] {
        let mut l = Live::new(game(vec![spell.clone()]));
        l.cast(SPELL, Some(x), usize::try_from(x).unwrap());
        let asked = l.resolve();
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert_eq!((l.tokens(), l.t.life(1), l.faults), (tokens, life, faults));
        l.goes_on();
        assert_eq!(l.t.life(1), life);
    }
}
