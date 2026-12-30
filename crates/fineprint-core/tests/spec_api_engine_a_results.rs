// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Die rolls, coin flips and votes in the domain event stream (REQ-NET-004, REQ-NET-001,
//! REQ-CORE-004, REQ-CORE-006).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use fineprint_core::view::{EngineDomainEvent as E, Viewer};
use live::*;

const EVERYONE: [Viewer; 3] = [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator];

/// What the last call tells `viewer` about chance and votes, in wire form.
fn told(t: &Table, viewer: Viewer) -> Vec<Value> {
    let events = t.engine.get_domain_events(t.session, viewer).unwrap();
    events
        .iter()
        .filter(|e| {
            matches!(
                e,
                E::DieRolled { .. } | E::CoinFlipped { .. } | E::VoteCast { .. }
            )
        })
        .map(|e| serde_json::to_value(e).unwrap())
        .collect()
}

/// Plays on until the stack is empty and gives what each viewer was told.
fn follow(t: &mut Table) -> [Vec<Value>; 3] {
    let mut out = EVERYONE.map(|v| told(t, v));
    for _ in 0..60 {
        if has_priority(t) && t.stack_len() == 0 {
            return out;
        }
        t.step();
        for (seen, v) in out.iter_mut().zip(EVERYONE) {
            seen.extend(told(t, v));
        }
    }
    panic!("the stack does not empty");
}

/// What each viewer is told by the button `go` with `effect`. A restored match and an equal
/// match tell the same.
fn results(effect: Value) -> [Vec<Value>; 3] {
    let build = || {
        let mut t = staged(2, vec![button("go", effect.clone())]);
        open_action(&mut t, "go");
        t
    };
    let mut t = build();
    let copy = t.restored();
    let first = follow(&mut t);
    assert_eq!(within(&mut t, copy, follow), first, "restored");
    assert_eq!(follow(&mut build()), first, "equal play");
    first
}

/// REQ-NET-004; CR 706.
#[test]
fn req_net_004_a_die_roll_tells_the_face_and_the_result() {
    let seen = results(
        json!([{"op": "RANDOM_TRIAL", "player": you(), "action": "ROLL_DIE",
        "sides": 20, "modifier": lit(3), "body": [gain(1)]}]),
    );
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[0], seen[2]);
    let [roll] = &seen[0][..] else {
        panic!("one roll: {seen:?}")
    };
    let natural = roll["natural"].as_i64().unwrap();
    assert!((1..=20).contains(&natural));
    assert_eq!(
        *roll,
        json!({"type": "DieRolledEvent", "playerId": "PLAYER_1", "sides": 20,
            "natural": natural, "result": natural + 3})
    );
}

/// REQ-NET-004; CR 705.
#[test]
fn req_net_004_a_coin_flip_tells_the_side_and_who_won() {
    let seen = results(json!([{"op": "RANDOM_TRIAL", "player": everyone(),
        "action": "FLIP_COIN", "body": [gain(1)]}]));
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[0], seen[2]);
    assert_eq!(seen[0].len(), 2, "one flip each: {seen:?}");
    for (flip, who) in seen[0].iter().zip(["PLAYER_1", "PLAYER_2"]) {
        assert_eq!(flip["type"], "CoinFlippedEvent");
        assert_eq!(flip["playerId"], who);
        assert!(flip["heads"].is_boolean() && flip["won"].is_boolean());
        assert_eq!(flip.as_object().unwrap().len(), 4);
    }
}

fn vote(choice: Value) -> Value {
    json!([{"op": "VOTE", "voters": everyone(), "store": "votes", "choice": choice}])
}
fn ballot(player: &str, target: Value, label: Value) -> Value {
    json!({"type": "VoteCastEvent", "playerId": player, "targetId": target, "label": label})
}

/// REQ-NET-004; CR 701.38.
#[test]
fn req_net_004_open_votes_are_told_to_everybody() {
    let none = Value::Null;
    let seen = results(vote(json!({"chooser": you(), "kind": "PLAYER",
        "candidates": {"PLAYERS": everyone()}})));
    for seen in seen {
        assert_eq!(seen.len(), 2);
        for (cast, who) in seen.iter().zip(["PLAYER_1", "PLAYER_2"]) {
            assert_eq!(*cast, ballot(who, cast["targetId"].clone(), none.clone()));
            assert!(cast["targetId"].as_str().unwrap().starts_with("PLAYER_"));
        }
    }
    let seen = results(vote(json!({"chooser": you(), "kind": "MODE",
        "candidates": {"ENUM": ["RAIN", "DUST"]}})));
    for seen in seen {
        assert_eq!(seen.len(), 2);
        for cast in seen {
            assert!(cast["label"] == "RAIN" || cast["label"] == "DUST", "{cast}");
            assert_eq!(cast["targetId"], none);
        }
    }
}

/// REQ-NET-004, REQ-CORE-004: a secret vote is told after the last one, to its voter only.
#[test]
fn req_core_004_a_secret_vote_stays_secret() {
    let choice = json!({"chooser": you(), "kind": "YES_NO", "hidden": true});
    let mut t = staged(2, vec![button("go", vote(choice))]);
    open_action(&mut t, "go");
    answer_next(&mut t, R::Yes);
    assert_eq!(t.request().chooser, P2, "the second voter");
    for v in EVERYONE {
        assert_eq!(
            told(&t, v),
            Vec::<Value>::new(),
            "nothing before the last vote"
        );
    }
    t.answer(R::No);
    let null = || Value::Null;
    let hidden = |who| ballot(who, null(), null());
    let known = |who, word: &str| ballot(who, null(), json!(word));
    assert_eq!(
        EVERYONE.map(|v| told(&t, v)),
        [
            vec![known("PLAYER_1", "yes"), hidden("PLAYER_2")],
            vec![hidden("PLAYER_1"), known("PLAYER_2", "no")],
            vec![hidden("PLAYER_1"), hidden("PLAYER_2")],
        ]
    );
}

/// REQ-NET-004, REQ-CORE-004: secret votes that everybody may know later are told together.
#[test]
fn req_core_004_secret_votes_are_revealed_together() {
    let choice =
        json!({"chooser": you(), "kind": "YES_NO", "hidden": true, "revealTo": everyone()});
    let mut t = staged(2, vec![button("go", vote(choice))]);
    open_action(&mut t, "go");
    answer_next(&mut t, R::Yes);
    for v in EVERYONE {
        assert_eq!(
            told(&t, v),
            Vec::<Value>::new(),
            "nothing before the last vote"
        );
    }
    t.answer(R::No);
    let all = vec![
        ballot("PLAYER_1", Value::Null, json!("yes")),
        ballot("PLAYER_2", Value::Null, json!("no")),
    ];
    for v in EVERYONE {
        assert_eq!(told(&t, v), all);
    }
}
