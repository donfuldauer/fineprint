// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A determinized fork depends only on what its player may know: secret picks and orders of the
//! other player change nothing in it, and it never contradicts what the player saw
//! (REQ-API-004, REQ-CORE-004; issues #454, #456, #469, #476, #494).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use fineprint_core::choice::ChoiceType;
use live::*;

/// Cards with other names, which nobody can cast.
const NAMES: [&str; 4] = ["test.kind_a", "test.kind_b", "test.kind_c", "test.kind_d"];
const PRIOR: [(&str, u32); 5] = [
    (CONSOLE, 60),
    (NAMES[0], 60),
    (NAMES[1], 60),
    (NAMES[2], 60),
    (NAMES[3], 60),
];

fn foe() -> Value {
    json!({"ref": "EACH_OPPONENT"})
}
fn hand() -> Value {
    json!({"zones": ["HAND"], "pred": "OWNED_BY", "player": foe()})
}
fn top(n: i64) -> Value {
    json!({"zones": ["LIBRARY"], "pred": "OWNED_BY", "player": foe(), "count": lit(n),
        "ordering": {"by": "ZONE_POSITION", "direction": "ASC"}})
}
/// Player 1 is shown `objects`.
fn look(objects: Value) -> Value {
    json!({"op": "REVEAL", "to": you(), "objects": objects})
}
/// `op` with a card that player 2 picks from their hand.
fn picks(mut op: Value) -> Value {
    op["objects"] = hand();
    op["choice"]["kind"] = json!("OBJECTS");
    op["choice"]["chooser"] = foe();
    op["choice"]["min"] = lit(1);
    op["choice"]["max"] = lit(1);
    op
}
fn onto_library() -> Value {
    picks(json!({"op": "MOVE", "toZone": "LIBRARY", "position": "TOP"}))
}

/// Player 1 uses an ability with `effect`. If player 1 loses life, two triggers wait for their
/// order after the resolution.
fn table(effect: Value) -> Table {
    let watch = |id, n| triggered(id, on_event("LIFE_LOST", you()), json!([gain(n)]));
    let abilities = vec![button("go", effect), watch("one", 1), watch("two", 2)];
    let others = NAMES.map(|id| card(id, "Artifact", &[], "{9}", json!([])));
    let mut t = staged_with(2, abilities, others.to_vec());
    open_action(&mut t, "go");
    t
}
/// Plays on until player 2 picks a card, and picks the one at `index`.
fn pick(t: &mut Table, index: usize) {
    for _ in 0..40 {
        let q = t.request();
        if let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload
            && q.chooser == P2
        {
            let objects = vec![candidates[index]];
            t.answer(R::SubmitObjectSelection { objects });
            return;
        }
        t.step();
    }
    panic!("player 2 is not asked");
}
fn offered(t: &Table) -> bool {
    t.request().validate(&R::Yes).is_ok()
}
fn ordering(t: &Table) -> bool {
    t.request().choice_type == ChoiceType::OrderSimultaneousTriggers
}
fn until(t: &mut Table, stop: impl Fn(&Table) -> bool) {
    for _ in 0..60 {
        if stop(t) {
            return;
        }
        t.step();
    }
    panic!("not reached: {:?}", t.request());
}

/// The matches that `build` makes look the same to player 1, and so do all outputs of their
/// determinizations for player 1: now, after a restore, and after some play.
#[track_caller]
fn assert_silent(mut all: Vec<Table>) {
    let seen = |t: &Table| {
        let q = t.engine.get_pending_choice(t.session).unwrap();
        (t.hand_view(P1), q)
    };
    let first = seen(&all[0]);
    assert!(all.iter().all(|t| seen(t) == first), "setup: equal views");
    for salt in 0..4 {
        let outputs: Vec<_> = all
            .iter_mut()
            .map(|t| {
                let s = t.salted_fork(Some(P1), &PRIOR, salt);
                let made = (checkpoint_of(t, s), bytes(&t.engine, s));
                let copy = within(t, s, |t| t.restored());
                assert_eq!(checkpoint_of(t, copy), made.0, "salt {salt}: restored");
                let later = within(t, s, |t| {
                    (0..6).for_each(|_| t.step());
                    (t.checkpoint(), bytes(&t.engine, t.session))
                });
                (made, later)
            })
            .collect();
        assert!(outputs.iter().all(|o| *o == outputs[0]), "salt {salt}");
    }
}

/// The names of the cards of player 2 in a zone, in the order of the zone.
fn names(t: &Table, zone: &str) -> Vec<String> {
    let v = t.view();
    let cards = v["zones"][zone]["PLAYER_2"].as_array().unwrap().clone();
    let name = |o: Value| o["cardDefId"].as_str().unwrap_or_default().to_owned();
    cards.into_iter().map(name).collect()
}

/// REQ-API-004, REQ-CORE-004 (#494): a card that player 2 put on their library, unseen.
#[test]
fn req_api_004_secret_move_does_not_leak() {
    let effect = json!([onto_library(), may(gain(1))]);
    let build = |index| {
        let mut t = table(effect.clone());
        pick(&mut t, index);
        until(&mut t, offered);
        t
    };
    assert_silent([0, 1, 6, 11].map(build).into());
}

/// REQ-API-004 (#469): player 1 sees the hand, then one card of it is put on the library in secret.
/// Inside the resolution and after it every fork succeeds, has the cards that player 1 saw, and
/// doesn't depend on which card was put away.
#[test]
fn req_api_004_hand_seen_before_a_secret_move_stays() {
    for after in [false, true] {
        let mut effect = vec![look(hand()), onto_library()];
        effect.push(if after {
            lose_by(you(), 1)
        } else {
            may(gain(1))
        });
        let build = |index| {
            let mut t = table(json!(effect));
            pick(&mut t, index);
            until(&mut t, if after { ordering } else { offered });
            t
        };
        let cards = |t: &mut Table| {
            settle(t);
            let mut all = names(t, "hands");
            all.push(names(t, "libraries").remove(0));
            all.sort_unstable();
            all
        };
        let mut t = build(3);
        let forks: Vec<_> = (0..6)
            .map(|salt| t.salted_fork(Some(P1), &PRIOR, salt))
            .collect();
        let forks: Vec<_> = forks
            .into_iter()
            .map(|s| within(&mut t, s, cards))
            .collect();
        let real = cards(&mut t);
        assert!(forks.iter().all(|f| *f == real), "{after}: {forks:?}");
        assert_silent([0, 3, 11].map(build).into());
    }
}

/// REQ-API-004 (#476, case 4): a pick from the hand that moves nothing, before player 1 sees the
/// whole hand.
#[test]
fn req_api_004_pick_that_stays_in_a_seen_hand_does_not_leak() {
    let secret = picks(json!({"op": "REVEAL", "to": foe()}));
    let effect = json!([secret, look(hand()), may(gain(1))]);
    let build = |index| {
        let mut t = table(effect.clone());
        pick(&mut t, index);
        until(&mut t, offered);
        t
    };
    assert_silent([0, 5, 11].map(build).into());
}

/// REQ-API-004 (#476, case 3): which card was shown to player 2 only, at an ordinary decision.
#[test]
fn req_api_004_knowledge_of_another_player_does_not_leak() {
    let mut shown = picks(json!({"op": "REVEAL", "to": foe()}));
    shown["objects"] = json!({"zones": ["LIBRARY"], "pred": "OWNED_BY", "player": foe()});
    let build = |index| {
        let mut t = table(json!([shown]));
        pick(&mut t, index);
        settle(&mut t);
        t
    };
    assert_silent([0, 3, 7].map(build).into());
}

/// REQ-API-004 (#476, case 2): player 2 orders the top of their library in secret, and later finds
/// one of these cards for everyone to see. Where it was stays unknown.
#[test]
fn req_api_004_earlier_place_of_a_found_card_does_not_leak() {
    let effect = json!([
        {"op": "PUT_ON_TOP_OR_BOTTOM", "objects": top(3), "player": foe()},
        {"op": "SEARCH_LIBRARY", "player": foe(), "selector": {"zones": ["LIBRARY"]},
            "count": lit(1), "toZone": "GRAVEYARD"},
        may(gain(1))
    ]);
    let build = |reverse: bool| {
        let mut t = table(effect.clone());
        let mut found = None;
        for _ in 0..40 {
            let q = t.request();
            let answer = match &q.payload {
                _ if offered(&t) => break,
                ChoicePayload::SelectObjectsFromZone { .. } if q.reason.cr == "CR 401.4" => {
                    R::SubmitObjectSelection { objects: vec![] }
                }
                ChoicePayload::OrderCards { cards, .. } => {
                    found = Some(cards[0]);
                    let mut top = cards.clone();
                    if reverse {
                        top.reverse();
                    }
                    R::SubmitOrdering {
                        top,
                        bottom: vec![],
                        graveyard: vec![],
                    }
                }
                ChoicePayload::SelectObjectsFromZone { .. } if q.chooser == P2 => {
                    R::SubmitObjectSelection {
                        objects: vec![found.expect("ordered before the search")],
                    }
                }
                _ => {
                    t.step();
                    continue;
                }
            };
            t.answer(answer);
        }
        assert!(found.is_some() && offered(&t));
        t
    };
    assert_silent([false, true].map(build).into());
}

/// REQ-API-004 (#476, case 1; #494): player 1 sees the card that player 2 put on the library, so
/// every fork has it there.
#[test]
fn req_api_004_card_seen_after_a_secret_move_is_kept() {
    let effect = json!([onto_library(), look(top(1)), may(gain(1))]);
    for index in [0, 5, 11] {
        let mut t = table(effect.clone());
        pick(&mut t, index);
        until(&mut t, offered);
        let forks: Vec<_> = (0..4)
            .map(|salt| t.salted_fork(Some(P1), &PRIOR, salt))
            .collect();
        let first = |t: &mut Table| {
            settle(t);
            names(t, "libraries").remove(0)
        };
        let forks: Vec<_> = forks
            .into_iter()
            .map(|s| within(&mut t, s, first))
            .collect();
        let real = first(&mut t);
        assert!(forks.iter().all(|f| *f == real), "{index}: {forks:?}");
    }
}

/// REQ-API-004, REQ-CORE-004 (#456): a question that shows its answer to player 1 tells them the
/// card. They still know it where it went, in their view and in every fork.
#[test]
fn req_api_004_card_shown_by_a_question_is_known() {
    let put = json!({"op": "MOVE", "toZone": "LIBRARY", "position": "BOTTOM",
        "choice": {"revealTo": you()}});
    let effect = json!([picks(put), may(gain(1))]);
    for index in [0, 5, 11] {
        let mut t = table(effect.clone());
        pick(&mut t, index);
        until(&mut t, offered);
        let last = |t: &mut Table| {
            settle(t);
            names(t, "libraries").pop().unwrap()
        };
        let inside: Vec<_> = (0..4)
            .map(|salt| t.salted_fork(Some(P1), &PRIOR, salt))
            .collect();
        let inside: Vec<_> = inside
            .into_iter()
            .map(|s| within(&mut t, s, last))
            .collect();
        let real = last(&mut t);
        assert!(inside.iter().all(|f| *f == real), "{index}: {inside:?}");
        let known = |t: &Table, viewer: PlayerId| t.hand_view(viewer).to_string().contains(&real);
        assert!(known(&t, P1), "{index}: the view of player 1");
        for salt in 0..4 {
            let s = t.salted_fork(Some(P1), &PRIOR, salt);
            assert_eq!(within(&mut t, s, last), real, "{index} {salt}");
        }
    }
}

/// REQ-API-004, REQ-CORE-004 (#454): two hidden cards with the same name are the only difference.
/// Their ids would tell where they were in the deck list.
#[test]
fn req_api_004_ids_of_hidden_cards_do_not_leak() {
    let effect = json!([onto_library()]);
    let build = |second: bool| {
        let mut t = table(effect.clone());
        until(&mut t, |t| {
            t.request().chooser == P2
                && matches!(
                    t.request().payload,
                    ChoicePayload::SelectObjectsFromZone { .. }
                )
        });
        let ChoicePayload::SelectObjectsFromZone { candidates } = t.request().payload else {
            unreachable!()
        };
        let same: Vec<_> = candidates
            .into_iter()
            .filter(|&id| name_of(&t, id) == CONSOLE)
            .collect();
        let objects = vec![same[usize::from(second)]];
        t.answer(R::SubmitObjectSelection { objects });
        settle(&mut t);
        t
    };
    let [a, b] = [false, true].map(build);
    assert_ne!(a.view()["zones"], b.view()["zones"], "setup");
    assert_silent(vec![a, b]);
}
