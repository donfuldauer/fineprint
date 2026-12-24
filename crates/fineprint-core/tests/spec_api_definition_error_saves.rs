// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Saves, forks and replays reach the same states across a fault, also when they are made while a
//! question of the resolution is open (REQ-API-004, REQ-API-005, REQ-CORE-001, REQ-CORE-006).
//! Public API only; synthetic cards only.
//!
//! No test demands that the fault of a static ability is not repeated after a load: one more
//! report is allowed there. So these cases use faults of instructions and of numbers.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

const TOP: &str = "test.top";

/// The cards, the faults of the resolution (definitions, numbers) and the life
/// total after it when the offer is taken.
struct Case {
    cards: Vec<CardDefinitionDSL>,
    faults: (usize, usize),
    life: i64,
}
/// "When this enters, gain 1 life, `wrong`, draw a card, you may gain 10 life, `wrong`, gain 2 life."
fn case(wrong: &Value, faults: (usize, usize), life: i64) -> Case {
    let effect = json!([
        gain(1),
        wrong,
        draw(lit(1)),
        may(json!([gain(10)])),
        wrong,
        gain(2)
    ]);
    Case {
        cards: vec![
            thing(json!([enters(effect)])),
            card(TOP, "Artifact", &[], "{99}", json!([])),
        ],
        faults,
        life,
    }
}
fn cases() -> Vec<(String, Case)> {
    vec![
        // The control has no fault.
        ("nothing wrong".to_owned(), case(&gain(0), (0, 0), 33)),
        (
            "unbound value".to_owned(),
            case(&gains(unbound()), (1, 0), 33),
        ),
        (
            // Refused by registration, let in by a warning.
            "unknown exception".to_owned(),
            case(
                &json!({"op": "CREATE_COPY_TOKEN", "of": artifacts(), "except": {"nonsense": 1}}),
                (1, 0),
                33,
            ),
        ),
        // Life stops at the upper limit.
        (
            "great number".to_owned(),
            case(&gains(max()), (0, 1), i64::MAX),
        ),
    ]
}
fn artifacts() -> Value {
    of_type("Artifact")
}
/// The match at the offer, after the first fault.
fn asked(c: &Case) -> Live {
    let mut l = open(&c.cards);
    field(&mut l.t, FILLER);
    l.begin(THING);
    on_top(&mut l.t, TOP);
    for _ in 0..4 {
        if !has_priority(&l.t) {
            break;
        }
        l.advance();
    }
    assert!(!has_priority(&l.t), "the offer after the draw");
    l
}
/// Takes the offer. The fault of a resolution is reported once, before or after the question.
fn accept(l: &mut Live, c: &Case, before: (usize, usize)) {
    l.send(reply(&l.t.request(), true));
    l.resolve();
    let seen = l.counted();
    assert_eq!((seen.0 + before.0, seen.1 + before.1), c.faults);
    assert_eq!((l.t.life(1), l.t.count("battlefield", THING)), (c.life, 1));
    assert_eq!(l.t.count("hands", TOP), 1, "the drawn card stays");
}
#[track_caller]
fn assert_same(a: &Live, b: &Live) {
    assert_eq!(a.hash(), b.hash());
    assert_eq!(
        a.t.engine.replay_checkpoint(a.t.session).unwrap(),
        b.t.engine.replay_checkpoint(b.t.session).unwrap()
    );
    assert_eq!(a.t.view(), b.t.view());
}

/// REQ-API-005, REQ-CORE-006, CR 608.2c: a match saved at the question goes on in another engine as
/// the original does; so does one saved after the resolution.
#[test]
fn req_api_005_a_save_across_a_fault() {
    each_case(cases(), |c| {
        let mut l = asked(&c);
        let mut copy = l.restored();
        assert_same(&l, &copy);
        accept(&mut l, &c, (0, 0));
        // The copy has not seen what the original reported before the save.
        let early = asked(&c).counted();
        accept(&mut copy, &c, early);
        assert_same(&l, &copy);
        let mut late = l.restored();
        assert_same(&l, &late);
        for m in [&mut l, &mut copy, &mut late] {
            m.goes_on();
        }
        assert_same(&l, &copy);
        assert_same(&l, &late);
    });
}

/// REQ-API-004, REQ-CORE-006: a fork made at the question reaches the same result and leaves the
/// original alone.
#[test]
fn req_api_004_a_fork_across_a_fault() {
    each_case(cases(), |c| {
        let mut l = asked(&c);
        let options = ForkOptions {
            determinize_for: None,
            fork_salt: None,
            ..ForkOptions::default()
        };
        let child = l.t.engine.fork_match(l.t.session, options).expect("forks");
        let parent = l.t.session;
        let (hash, early) = (l.hash(), l.counted());
        let faults = std::mem::take(&mut l.faults);
        l.t.session = child;
        accept(&mut l, &c, early);
        l.goes_on();
        let end = l.hash();
        l.t.session = parent;
        l.faults = faults;
        assert_eq!(l.hash(), hash, "the original has changed");
        accept(&mut l, &c, (0, 0));
        l.goes_on();
        assert_eq!(l.hash(), end);
    });
}

/// REQ-API-005, REQ-CORE-001, REQ-CORE-006: the exported log replays to the same states without
/// drift, whole, and up to every single answer.
#[test]
fn req_api_005_a_replay_across_a_fault() {
    // The log records the hash of a definition as registered, support status included. For a refused
    // one that is not the hash of the definition handed to the load, fault or no fault.
    let mut all = cases();
    all.retain(|(_, c)| register(&c.cards).1.is_empty());
    assert_eq!(all.len(), 3);
    each_case(all, |c| {
        let mut l = asked(&c);
        accept(&mut l, &c, (0, 0));
        let log = l.t.engine.export_replay_log(l.t.session).unwrap();
        let mut known = c.cards.clone();
        known.push(card(FILLER, "Artifact", &[], "{99}", json!([])));
        let load = |up_to: Option<usize>| {
            let mut fresh = RulesEngine::new();
            let r = fresh
                .load_replay_log(&log, &known, up_to)
                .expect("the log loads");
            assert!(r.drift.is_empty(), "{:?}", r.drift);
            Live::of(fresh, r.session.expect("a session"))
        };
        let mut whole = load(None);
        assert_same(&whole, &l);
        assert!(log.actions.len() > 6);
        for up_to in log.actions.len() - 6..log.actions.len() {
            load(Some(up_to));
        }
        whole.goes_on();
        l.goes_on();
        assert_same(&whole, &l);
    });
}

/// REQ-CORE-001, REQ-CORE-006: two runs of the same match report the same faults at the same
/// points and end in the same state.
#[test]
fn req_core_001_the_same_match_twice() {
    each_case(cases(), |c| {
        let run = || {
            let mut l = asked(&c);
            let early = l.faults.clone();
            accept(&mut l, &c, (0, 0));
            l.goes_on();
            (early, l.faults.clone(), l.hash())
        };
        assert_eq!(run(), run());
    });
}

/// REQ-API-005, REQ-CORE-006, REQ-EVENT-001: a save made after a replacement effect was left out
/// goes on the same way as the original.
#[test]
fn req_api_005_a_save_after_a_broken_replacement() {
    // The replacement is left out each time it would apply (REQ-EVENT-001).
    let bad = replacing(
        "r",
        "DRAWN",
        you(),
        json!([{"op": "INSTEAD",
        "instructions": [gains(unbound())]}]),
    );
    let mut l = open(&[
        thing(json!([bad])),
        ritual("test.draw", json!([draw(lit(1)), gain(1)])),
    ]);
    l.play(THING);
    l.play("test.draw");
    let mut copy = l.restored();
    assert_same(&l, &copy);
    for m in [&mut l, &mut copy] {
        m.play("test.draw");
        assert_eq!(m.t.life(1), 22);
    }
    assert_same(&l, &copy);
}
