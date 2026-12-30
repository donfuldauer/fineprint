// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A determinized fork at a mulligan question of a restarted game deals its player the hand that
//! they are deciding about (REQ-API-004, REQ-TURN-003; issue #438).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use fineprint_core::choice::ChoiceType;
use live::*;

const RESTART: &str = "test.restart";
const DECK: [(&str, u32); 4] = [
    (RESTART, 12),
    ("test.kind_a", 9),
    ("test.kind_b", 9),
    ("test.kind_c", 9),
];

/// The match at mulligan question number `at` of player 1, who takes every mulligan before it.
fn restarting(seed: u64, at: usize) -> Option<Table> {
    let effect = json!([turn("restart_game", json!({}))]);
    let mut cards = vec![sorcery(RESTART, Value::Null, effect, &[])];
    let others = DECK[1..].iter();
    cards.extend(others.map(|(id, _)| card(id, "Artifact", &[], "{9}", json!([]))));
    let mut t = Setup {
        cards,
        decks: vec![DECK.to_vec(); 2],
        hand: 5,
        seed,
        subgames: false,
    }
    .open();
    if t.seen_in_hand(P1, P1, RESTART) == 0 {
        return None;
    }
    open_action(&mut t, RESTART);
    let mut seen = 0;
    for _ in 0..30 {
        let q = t.request();
        let own = q.choice_type == ChoiceType::MulliganDecision && q.chooser == P1;
        if own && seen == at {
            return Some(t);
        }
        if own {
            seen += 1;
            t.answer(R::TakeMulligan);
        } else {
            t.step();
        }
    }
    panic!("mulligan question {at} is not asked");
}

/// The hand of player 1 once the new game has begun: every card is kept.
fn kept(t: &mut Table) -> Vec<String> {
    for _ in 0..30 {
        if has_priority(t) {
            let v = t.view();
            let hand = v["zones"]["hands"]["PLAYER_1"].as_array().unwrap().clone();
            let name = |o: Value| o["cardDefId"].as_str().unwrap().to_owned();
            let mut names: Vec<_> = hand.into_iter().map(name).collect();
            names.sort_unstable();
            return names;
        }
        t.step();
    }
    panic!("the new game does not begin");
}

/// REQ-API-004, REQ-TURN-003, CR 103.5, 728.2: the new hand of the restarted game is the
/// same in every fork, also in a restored one.
#[test]
fn req_api_004_fork_at_a_mulligan_of_a_restarted_game_keeps_the_hand() {
    let mut tried = 0;
    // Before the first mulligan, and after it.
    for (seed, at) in (0..8).flat_map(|seed| [(seed, 0), (seed, 1)]) {
        let Some(mut t) = restarting(seed, at) else {
            continue;
        };
        tried += 1;
        let asked = t.request();
        let forks: Vec<_> = (0..4)
            .map(|salt| {
                let s = t.salted_fork(Some(P1), &DECK.map(|(id, _)| (id, 60)), salt);
                assert_eq!(within(&mut t, s, |t| t.request().payload), asked.payload);
                let copy = within(&mut t, s, |t| t.restored());
                let hand = within(&mut t, s, kept);
                assert_eq!(within(&mut t, copy, kept), hand, "{seed} {salt}: restored");
                hand
            })
            .collect();
        let real = kept(&mut t);
        assert!((4..=5).contains(&real.len()));
        assert!(
            forks.iter().all(|hand| *hand == real),
            "{seed} {at}: {real:?} {forks:?}"
        );
    }
    assert!(tried > 2, "setup: the restart is castable");
}
