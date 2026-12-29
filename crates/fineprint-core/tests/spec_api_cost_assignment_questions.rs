// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a player is asked when objects pay a cost, what the defaults do, and what happens to an
//! answer that leaves the rest unpayable (issue #448; REQ-API-002, REQ-CAST-001, REQ-CORE-001; CR
//! 601.2h, 734.1). Public match API only; synthetic cards only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use support::*;

fn two() -> Value {
    json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1)])
}

/// Takes the defaults by timeouts until nothing is asked any more but priority.
fn time_out(g: &mut Game) {
    for _ in 0..20 {
        if matches!(g.request().payload, ChoicePayload::PriorityAction { .. }) {
            return g.settle();
        }
        let step = g.e.submit_timeout(g.s, P1).expect("timeout");
        g.note(&step);
    }
    panic!("endless questions");
}

/// REQ-API-002, REQ-CAST-001, CR 601.2h: with two 2/2 and one 5/5 the first question leaves the
/// 5/5 out, wherever it entered; naming it is refused and changes nothing. Each listed creature
/// pays, and so do the default (the lowest listed id) and a timeout.
#[test]
fn req_api_002_no_listed_object_leaves_the_rest_unpayable() {
    for cost in shapes(&two()) {
        for names in [
            [LARGE, SMALL, SMALL],
            [SMALL, LARGE, SMALL],
            [SMALL, SMALL, LARGE],
        ] {
            for choice in [Some(0), Some(1), None] {
                let (mut g, id, _) = Game::board_of(&cost, &[], &names);
                let (small, large) = (g.board(SMALL), g.board(LARGE)[0]);
                g.begin(id);
                let r = g.next_pick().expect("two can pay");
                assert_eq!(r.chooser, P1);
                assert_eq!(candidates(&r), small, "{names:?} {cost}");
                assert_eq!(r.default_on_timeout, pick(&small[..1]), "{names:?} {cost}");
                let before = bytes(&g.e, g.s);
                let refused = respond(&mut g.e, g.s, P1, r.request_id, pick(&[large]));
                assert!(refused.is_err(), "{names:?} {cost}");
                assert_eq!(bytes(&g.e, g.s), before);
                match choice {
                    Some(i) => g.answer(pick(&[small[i]])),
                    None => time_out(&mut g),
                }
                g.settle();
                assert_eq!(g.life(), 21, "{names:?} {cost}");
                let gone = small[choice.unwrap_or(0)].get();
                assert_eq!(moved(&g, "move"), [gone, large.get()]);
            }
        }
    }
}

/// REQ-API-002, CR 601.2h: the lists of later questions follow the earlier answers.
#[test]
fn req_api_002_later_questions_follow_the_earlier_answers() {
    // A creature, a creature with power 3 or more, a creature.
    let any = sacrifice(&creatures(), 1);
    let cost = json!([any, sacrifice(&big(), 1), any]);
    let names = [LARGE, SMALL, LARGE, SMALL];
    for cost in shapes(&cost) {
        // The first 5/5 for the first item: the other one is needed, and the last item is free.
        let (mut g, id, ids) = Game::board_of(&cost, &[], &names);
        g.begin(id);
        let r = g.next_pick().unwrap();
        assert_eq!(candidates(&r), ids, "one 5/5 is enough");
        assert_eq!(r.default_on_timeout, pick(&ids[..1]));
        g.answer(pick(&[ids[0]]));
        let r = g.next_pick().unwrap();
        assert_eq!(candidates(&r), [ids[1], ids[3]], "{cost}");
        g.answer(pick(&[ids[3]]));
        g.settle();
        assert_eq!(g.life(), 21);
        assert_eq!(
            moved(&g, "move"),
            [ids[0], ids[2], ids[3]].map(ObjectId::get)
        );
        // A 2/2 first: both 5/5 are listed for the second.
        let (mut g, id, ids) = Game::board_of(&cost, &[], &names);
        g.begin(id);
        g.next_pick().unwrap();
        g.answer(pick(&[ids[1]]));
        assert_eq!(candidates(&g.next_pick().unwrap()), [ids[0], ids[2]]);
        g.answer(pick(&[ids[2]]));
        assert_eq!(candidates(&g.next_pick().unwrap()), [ids[0], ids[3]]);
        g.settle();
        assert_eq!(g.life(), 21);
    }
}

/// REQ-API-002, REQ-CAST-001, CR 601.2h, 734.1: "sacrifice two creatures, sacrifice a creature with
/// power 3 or more" with two 5/5 and a 2/2. Each can be part of the pair, so all are listed; both
/// 5/5 together is an answer that the rules allow and that leaves nothing for the second item. The
/// whole activation is reversed and can be repeated. The default is the first pair that works.
#[test]
fn req_api_002_a_bad_combination_is_accepted_and_reversed() {
    let cost = json!([sacrifice(&creatures(), 2), sacrifice(&big(), 1)]);
    for cost in shapes(&cost) {
        for names in [
            [LARGE, LARGE, SMALL],
            [LARGE, SMALL, LARGE],
            [SMALL, LARGE, LARGE],
        ] {
            let (mut g, id, ids) = Game::board_of(&cost, &[], &names);
            let (small, large) = (g.board(SMALL)[0], g.board(LARGE));
            let before = (g.whole_view(), g.board_state());
            g.begin(id);
            let r = g.next_pick().expect("three can pay");
            assert_eq!(candidates(&r), ids, "{names:?} {cost}");
            let mut first = [small, large[0]];
            first.sort();
            assert_eq!(r.default_on_timeout, pick(&first), "{names:?} {cost}");
            g.answer(pick(&large));
            assert_eq!(g.next_pick(), None);
            assert!(g.at_main(), "reversed: {:?}", g.request());
            assert_eq!(g.request().chooser, P1);
            assert_eq!(g.board_state(), before.1, "{names:?} {cost}");
            assert_eq!(g.whole_view(), before.0, "{names:?} {cost}");
            assert_eq!(g.life(), 20);
            // And again, by timeouts.
            g.begin(id);
            time_out(&mut g);
            assert_eq!(g.life(), 21, "{names:?} {cost}");
            assert_eq!(g.board(LARGE), Vec::new());
        }
    }
}

/// REQ-API-002, CR 601.2h: only as many objects as needed are left: nothing is asked.
#[test]
fn req_api_002_no_question_without_a_choice() {
    let cost = json!([sacrifice(&creatures(), 2), sacrifice(&big(), 1)]);
    for names in orders(&[SMALL, SMALL, LARGE]) {
        let (mut g, id, _) = Game::board_of(&cost, &[], &names);
        g.begin(id);
        assert_eq!(g.next_pick(), None, "{names:?}");
        g.settle();
        assert_eq!(g.life(), 21);
    }
}

/// REQ-API-002, REQ-DSL-007, CR 601.2h: the same for taps, returns, exiles and counters.
#[test]
fn req_api_002_every_kind_of_pick_lists_what_works() {
    for (first, second) in [
        (tap_objects(&creatures(), 1), tap_objects(&big(), 1)),
        (give_back(&creatures()), give_back(&big())),
        (exile("BATTLEFIELD", &creatures(), 1), sacrifice(&big(), 1)),
        (remove(&creatures(), 1), remove(&big(), 1)),
    ] {
        for cost in shapes(&json!([first, second])) {
            for names in [[LARGE, SMALL, SMALL], [SMALL, SMALL, LARGE]] {
                let (mut g, id, ids) = Game::board_of(&cost, &[], &names);
                for id in &ids {
                    g.set_counters(*id, 1);
                }
                let small = g.board(SMALL);
                g.begin(id);
                let r = g.next_pick().expect("a question");
                assert_eq!(candidates(&r), small, "{names:?} {cost}");
                assert_eq!(r.default_on_timeout, pick(&small[..1]));
                time_out(&mut g);
                assert_eq!(g.life(), 21, "{names:?} {cost}");
            }
        }
    }
}

/// REQ-CORE-001, REQ-CORE-006, REQ-API-002: the same setup and answers give the same questions,
/// views and state hashes.
#[test]
fn req_core_001_the_same_answers_give_the_same_match() {
    let cost = json!([
        sacrifice(&creatures(), 2),
        composite(&json!([tap_objects(&creatures(), 1), give_back(&big())]))
    ]);
    let run = |by_timeout: bool| {
        let names = [LARGE, SMALL, LARGE, SMALL, SMALL];
        let (mut g, id, _) = Game::board_of(&cost, &[], &names);
        let mut seen = vec![json!([g.view(), format!("{:?}", g.request())])];
        g.begin(id);
        while let Some(r) = g.next_pick() {
            seen.push(json!([g.view(), format!("{r:?}")]));
            if by_timeout {
                g.e.submit_timeout(g.s, P1).expect("timeout");
            } else {
                g.answer(r.default_on_timeout);
            }
        }
        g.settle();
        assert_eq!(g.life(), 21);
        seen.push(json!([g.view(), format!("{:?}", g.request())]));
        (seen, bytes(&g.e, g.s))
    };
    let first = run(false);
    assert!(first.0.len() > 2, "something was asked");
    assert!(first == run(false));
    assert!(run(true).0 == run(true).0);
}
