// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A fork determinized for a player says nothing about what is hidden from that player: two
//! matches that differ only there give the same save and the same checkpoint. No view or error
//! names a checkpoint (REQ-API-004, REQ-CORE-004, REQ-API-005). Black-box: from the brief of
//! issue #421.

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use fineprint_core::view::Viewer;
use live::*;

const INNER: &str = "test.inner";
/// The card that is in the one match, and the one in its place in the other.
const SECRET: [&str; 2] = ["test.secret_a", "test.secret_b"];

/// Free instants that do `effect`, and the two secret cards, which nobody can cast.
fn cards(effect: Value) -> Vec<CardDefinitionDSL> {
    let inner = json!([{"kind": "SPELL", "abilityId": "run", "effect": effect}]);
    let mut all = vec![card(INNER, "Instant", &[], "{0}", inner)];
    all.extend(SECRET.map(|id| card(id, "Artifact", &[], "{9}", json!([]))));
    all
}
/// Everyone plays 24 instants and `secrets` secret cards. Those of `owner` are the other ones in
/// the second match.
fn deal(effect: Value, owner: PlayerId, second: bool, secrets: u32, seed: u64) -> Table {
    let deck = |p: PlayerId| {
        let other = second && p == owner;
        vec![(SECRET[usize::from(other)], secrets), (INNER, 24)]
    };
    Setup {
        cards: cards(effect),
        decks: vec![deck(P1), deck(P2)],
        hand: 7,
        seed,
        subgames: true,
    }
    .open()
}
fn opponent_of(p: PlayerId) -> PlayerId {
    if p == P1 { P2 } else { P1 }
}
fn in_zone(t: &Table, zone: &str, owner: PlayerId) -> usize {
    let v = t.view();
    let cards = &v["zones"][zone][format!("PLAYER_{}", owner.get())];
    let cards = cards.as_array().unwrap().iter();
    cards
        .filter(|o| SECRET.iter().any(|s| o["cardDefId"] == *s))
        .count()
}
/// A shuffle that puts the only secret card of `owner` into the opening hand.
fn seed_with_a_secret_in_hand(owner: PlayerId) -> u64 {
    (1..100)
        .find(|&seed| {
            in_zone(
                &deal(json!([gain(1)]), owner, false, 1, seed),
                "hands",
                owner,
            ) == 1
        })
        .expect("a shuffle")
}
fn depth(t: &Table) -> usize {
    usize::from(t.request().reason.cr.starts_with("Subgame "))
}
/// Player 1 casts the instant; the answers up to a question that `stop` accepts.
fn cast_until(t: &mut Table, stop: impl Fn(&Table) -> bool) {
    open_action(t, INNER);
    for _ in 0..40 {
        if stop(t) {
            return;
        }
        t.step();
    }
    panic!("not reached: {:?}", t.request());
}
fn offered(t: &Table) -> bool {
    t.request().validate(&R::Yes).is_ok()
}

const PRIOR: [(&str, u32); 3] = [(INNER, 60), (SECRET[0], 60), (SECRET[1], 60)];

/// The two matches look the same to `viewer`, and their determinizations for `viewer` have the
/// same save and the same checkpoint for the same salt, now and after some play.
#[track_caller]
fn assert_silent(build: impl Fn(bool) -> Table, viewer: PlayerId) {
    let (mut a, mut b) = (build(false), build(true));
    let seen = |t: &Table| {
        (
            t.hand_view(viewer),
            t.engine.get_pending_choice(t.session).unwrap(),
        )
    };
    assert_eq!(seen(&a), seen(&b), "setup: the viewer sees no difference");
    let real = |t: &Table| (t.view()["zones"].clone(), bytes(&t.engine, t.session));
    assert_ne!(real(&a), real(&b), "setup: there is a hidden difference");
    for salt in 0..4 {
        let [(s, first), (r, second)] = [&mut a, &mut b].map(|t| {
            let s = t.salted_fork(Some(viewer), &PRIOR, salt);
            (s, (checkpoint_of(t, s), bytes(&t.engine, s)))
        });
        assert_eq!(first.0, second.0, "salt {salt}: the checkpoint");
        assert!(first.1 == second.1, "salt {salt}: the saves differ");
        // A copy of a sample is no other than the sample.
        let copy = within(&mut a, s, |t| t.restored());
        assert_eq!(checkpoint_of(&a, copy), first.0, "salt {salt}: restored");
        let [first, second] = [(&mut a, s), (&mut b, r)].map(|(t, s)| {
            within(t, s, |t| {
                (0..6).for_each(|_| t.step());
                (t.checkpoint(), bytes(&t.engine, t.session))
            })
        });
        assert!(first == second, "salt {salt}: after some play");
    }
}

/// REQ-API-004, REQ-CORE-004: hidden cards of the opponent, at an ordinary decision.
#[test]
fn req_api_004_hidden_cards_at_an_ordinary_decision() {
    for viewer in [P1, P2] {
        let owner = opponent_of(viewer);
        assert_silent(|second| deal(json!([gain(1)]), owner, second, 6, 7), viewer);
    }
}

/// REQ-API-004, REQ-CORE-004: hidden cards, at the second question of a resolution.
#[test]
fn req_api_004_hidden_cards_at_a_nested_question() {
    for viewer in [P1, P2] {
        let build = |second| {
            let effect = json!([may(gain(3)), may(gain(10))]);
            let mut t = deal(effect, opponent_of(viewer), second, 6, 7);
            cast_until(&mut t, offered);
            t.answer(R::Yes);
            assert!(offered(&t));
            t
        };
        assert_silent(build, viewer);
    }
}

fn opponent_searches() -> Value {
    json!({"op": "SEARCH_LIBRARY", "player": {"ref": "EACH_OPPONENT"},
        "selector": {"zones": ["LIBRARY"]}, "count": lit(1), "toZone": "HAND"})
}

/// Player 2 votes in secret.
fn secret_vote() -> Value {
    json!({"op": "VOTE", "voters": {"ref": "EACH_OPPONENT"}, "store": "votes",
        "choice": {"chooser": you(), "kind": "YES_NO", "hidden": true}})
}
fn vote(t: &mut Table, yes: bool) {
    cast_until(t, offered);
    let q = t.request();
    assert_eq!((q.chooser, q.hidden), (P2, true));
    t.answer(yes_or_no(yes));
}

/// REQ-API-004, REQ-CORE-004: a secret vote of another seat, earlier in the same resolution.
#[test]
fn req_api_004_secret_vote_in_the_same_resolution() {
    let build = |second| {
        let effect = json!([secret_vote(), may(gain(3))]);
        let mut t = deal(effect, P2, false, 6, 7);
        vote(&mut t, second);
        assert!(offered(&t));
        assert_eq!(t.request().chooser, P1);
        t
    };
    assert_silent(build, P1);
}

/// REQ-API-004, REQ-CORE-004: a secret vote in the parent's resolution before the subgame.
#[test]
fn req_api_004_secret_vote_in_the_parent_of_a_subgame() {
    let start = native("native.subgame.start", json!({}));
    let build = |second| {
        let effect = json!([secret_vote(), start, gain(1)]);
        let mut t = deal(effect, P2, false, 6, 7);
        vote(&mut t, second);
        assert_eq!(depth(&t), 1);
        t
    };
    assert_silent(build, P1);
}

/// REQ-NFR-006: the hidden answer counts for the trusted checkpoint of the real match.
#[test]
fn req_nfr_006_hidden_answer_in_the_same_resolution() {
    assert_covered(
        |second| {
            let effect = json!([opponent_searches(), may(gain(3))]);
            let mut t = deal(effect, P2, false, 6, 7);
            let library = t.view()["zones"]["libraries"]["PLAYER_2"].clone();
            let library = library.as_array().unwrap();
            let is = |o: &Value| o["cardDefId"] == if second { SECRET[0] } else { INNER };
            let id = library.iter().find(|o| is(o)).unwrap()["objectId"].clone();
            let id = id.as_str().unwrap().trim_start_matches("OBJ_").parse();
            let wanted = R::SubmitObjectSelection {
                objects: vec![ObjectId::new(id.unwrap())],
            };
            open_action(&mut t, INNER);
            answer_next(&mut t, wanted);
            assert!(offered(&t));
            t
        },
        |t| {
            settle(t);
            in_zone(t, "hands", P2)
        },
    );
}

/// The first priority decision of a subgame. Only a card in the hand of `owner` in the parent
/// differs between the two matches; the subgame itself is the same.
fn parent_with_a_secret(owner: PlayerId, second: bool, seed: u64) -> Table {
    let start = native("native.subgame.start", json!({}));
    let mut t = deal(json!([start, gain(1)]), owner, second, 1, seed);
    assert_eq!(in_zone(&t, "hands", owner), 1);
    cast_until(&mut t, |t| depth(t) == 1 && has_priority(t));
    let inside = in_zone(&t, "hands", owner) + in_zone(&t, "libraries", owner);
    assert_eq!(inside, 0);
    t
}

/// REQ-API-004, REQ-CORE-004: the hand of the opponent in the parent, inside a subgame.
#[test]
fn req_api_004_hidden_cards_of_the_parent_of_a_subgame() {
    for viewer in [P1, P2] {
        let owner = opponent_of(viewer);
        let seed = seed_with_a_secret_in_hand(owner);
        assert_silent(|second| parent_with_a_secret(owner, second, seed), viewer);
    }
}

/// REQ-NFR-006: the trusted checkpoint of the real matches does tell these parents apart.
#[test]
fn req_nfr_006_hidden_cards_of_the_parent_of_a_subgame() {
    let seed = seed_with_a_secret_in_hand(P2);
    assert_covered(
        |second| parent_with_a_secret(P2, second, seed),
        |t| {
            let who = t.request().chooser;
            t.engine.concede(t.session, who).unwrap();
            settle(t);
            t.view()["zones"]["hands"]["PLAYER_2"].clone()
        },
    );
}

/// REQ-API-004, REQ-CORE-004: all hidden cards, of the parent and of the subgame.
#[test]
fn req_api_004_hidden_cards_of_a_subgame_and_its_parent() {
    let start = native("native.subgame.start", json!({}));
    for viewer in [P1, P2] {
        let build = |second| {
            let effect = json!([start, gain(1)]);
            let mut t = deal(effect, opponent_of(viewer), second, 6, 7);
            cast_until(&mut t, |t| depth(t) == 1 && has_priority(t));
            t
        };
        assert_silent(build, viewer);
    }
}

/// REQ-API-004: the save of a sample names no hidden card that the prior leaves out.
#[test]
fn req_api_004_the_save_of_a_sample_names_no_hidden_card() {
    let start = native("native.subgame.start", json!({}));
    let effect = json!([may(gain(1)), start, may(gain(1))]);
    let mut t = deal(effect, P2, true, 6, 7);
    let hidden = |t: &mut Table, what: &str| {
        let s = t.salted_fork(Some(P1), &[(INNER, 60), (SECRET[0], 60)], 1);
        let real = String::from_utf8_lossy(&bytes(&t.engine, t.session)).into_owned();
        let fork = String::from_utf8_lossy(&bytes(&t.engine, s)).into_owned();
        assert!(real.contains(SECRET[1]), "{what}: the real save names it");
        assert!(!fork.contains(SECRET[1]), "{what}: the sample does not");
        let checkpoint = t.checkpoint();
        assert!(
            !fork.contains(checkpoint.trim_start_matches("0x")),
            "{what}"
        );
    };
    hidden(&mut t, "priority");
    cast_until(&mut t, offered);
    hidden(&mut t, "the offer");
    t.answer(R::Yes);
    for _ in 0..3 {
        t.step();
    }
    assert_eq!(depth(&t), 1);
    hidden(&mut t, "the subgame");
}

/// REQ-CORE-004, REQ-API-005, REQ-API-004: no view of a player or spectator, no event for them and
/// no error names the checkpoint, in a match and in its forks.
#[test]
fn req_core_004_no_view_or_error_names_a_checkpoint() {
    let start = native("native.subgame.start", json!({}));
    let effect = json!([may(gain(3)), start, may(gain(10))]);
    let mut t = deal(effect, P2, false, 6, 7);
    let mut known: Vec<String> = vec![];
    let mut texts: Vec<String> = vec![];
    let mut shown = |t: &mut Table| {
        let sample = t.salted_fork(Some(P1), &PRIOR, 1);
        for s in [t.session, plain_fork(t), sample] {
            known.push(checkpoint_of(t, s));
            for v in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
                texts.push(json!(t.engine.get_player_view(s, v).unwrap()).to_string());
                let events = t.engine.get_domain_events(s, v).unwrap();
                texts.push(format!("{events:?}"));
            }
            let q = pending(&t.engine, s).unwrap();
            texts.push(format!("{q:?}"));
            let wrong = R::SelectModes { modes: vec![9] };
            let e = respond(&mut t.engine, s, q.chooser, q.request_id, wrong).unwrap_err();
            texts.push(format!("{e} {e:?}"));
            let e = t.engine.propose_shortcut(s, q.chooser, vec![]).unwrap_err();
            texts.push(format!("{e} {e:?}"));
        }
    };
    shown(&mut t);
    cast_until(&mut t, offered);
    shown(&mut t);
    t.answer(R::Yes);
    shown(&mut t);
    assert_eq!(depth(&t), 1);
    for _ in 0..6 {
        let q = t.request();
        let a = live::hand::support::scripted_answer(&q);
        let r = respond(&mut t.engine, t.session, q.chooser, q.request_id, a).unwrap();
        assert!(!format!("{r:?}").contains(t.checkpoint().trim_start_matches("0x")));
    }
    shown(&mut t);
    let who = t.request().chooser;
    t.engine.concede(t.session, who).unwrap();
    assert!(offered(&t));
    shown(&mut t);
    assert!(known.len() == 15 && known.iter().all(|k| k.len() > 40));
    for checkpoint in &known {
        let digits = checkpoint.trim_start_matches("0x");
        for text in &texts {
            assert!(!text.contains(digits), "{digits} in {text}");
        }
    }
}

/// Player 2 has found the `index`th card, unseen by player 1.
fn search(t: &mut Table, index: usize) {
    cast_until(t, |t| {
        matches!(
            t.request().payload,
            ChoicePayload::SelectObjectsFromZone { .. }
        )
    });
    let q = t.request();
    let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload else {
        unreachable!()
    };
    assert_eq!(q.chooser, P2);
    let objects = Vec::from([candidates[index]]);
    t.answer(R::SubmitObjectSelection { objects });
}

/// REQ-API-004, REQ-CORE-004: which card another seat found in its library, unseen, earlier in
/// the same resolution.
#[test]
fn req_api_004_hidden_answer_in_the_same_resolution() {
    let build = |second| {
        let effect = json!([opponent_searches(), may(gain(3))]);
        let mut t = deal(effect, P2, false, 6, 7);
        search(&mut t, if second { 5 } else { 0 });
        assert!(offered(&t));
        assert_eq!(t.request().chooser, P1);
        t
    };
    assert_silent(build, P1);
}

/// REQ-API-004, REQ-CORE-004: a hidden answer in the parent's resolution before the subgame.
#[test]
fn req_api_004_hidden_answer_in_the_parent_of_a_subgame() {
    let start = native("native.subgame.start", json!({}));
    let build = |second| {
        let effect = json!([opponent_searches(), start, gain(1)]);
        let mut t = deal(effect, P2, false, 6, 7);
        // Both cards found have the same name, so the subgames are alike.
        let index = if second { 1 } else { 0 };
        search(&mut t, index);
        assert_eq!(depth(&t), 1);
        t
    };
    assert_silent(build, P1);
}
