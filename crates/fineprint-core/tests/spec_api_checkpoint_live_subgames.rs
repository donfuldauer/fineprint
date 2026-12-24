// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Inside a subgame, the trusted match checkpoint covers the games around it (REQ-NFR-006,
//! REQ-CORE-006). The two matches of a pair differ in one answer of an outer game.
//! Black-box: from the brief of issue #421.

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use live::*;

const INNER: &str = "test.inner";
const FILLERS: [&str; 4] = ["test.f_a", "test.f_b", "test.f_c", "test.f_d"];

fn child() -> Value {
    native("native.subgame.start", json!({}))
}
/// A match with a free instant that has the modes `a` and `b`, in decks of 24 of them and some
/// other cards.
fn arena(a: Value, b: Value) -> Table {
    let inner = json!([{"kind": "SPELL", "abilityId": "run", "effect": [], "modes": modes(a, b)}]);
    let mut cards = vec![card(INNER, "Instant", &[], "{0}", inner)];
    cards.extend(FILLERS.map(|id| card(id, "Artifact", &[], "{9}", json!([]))));
    let mut list = vec![(INNER, 24)];
    list.extend(FILLERS.map(|id| (id, 2)));
    Setup {
        cards,
        decks: vec![list; 2],
        hand: 7,
        seed: 7,
        subgames: true,
    }
    .open()
}
fn depth(t: &Table) -> usize {
    let cr = t.request().reason.cr;
    cr.strip_prefix("Subgame ")
        .map_or(0, |rest| rest.split(' ').next().unwrap().parse().unwrap())
}
/// Casts the instant with a mode as soon as someone can.
fn cast(t: &mut Table, second: bool) {
    for _ in 0..40 {
        if let ChoicePayload::PriorityAction { actions, .. } = t.request().payload
            && actions.iter().any(|a| matches!(a, R::InitiateCast { .. }))
        {
            break;
        }
        t.step();
    }
    open_action(t, INNER);
    answer_next(t, mode(second));
}
/// [`cast`], then gives `answers`, and enters the subgame.
fn enter(t: &mut Table, second: bool, answers: &[R]) {
    let outer = depth(t);
    cast(t, second);
    for a in answers {
        answer_next(t, a.clone());
    }
    for _ in 0..20 {
        if depth(t) > outer {
            return;
        }
        t.step();
    }
    panic!("no subgame begins");
}
/// Whoever is asked concedes the innermost game.
fn leave(t: &mut Table) {
    let (inside, who) = (depth(t), t.request().chooser);
    let r = t.engine.concede(t.session, who).unwrap();
    assert!(r.game_over.is_none());
    assert_eq!(depth(t), inside - 1);
}
/// Leaves every subgame; the life totals of each game after its spell.
fn back(t: &mut Table) -> Vec<Vec<i64>> {
    let mut seen = vec![];
    while depth(t) > 0 {
        leave(t);
        seen.push(lives_after(t));
    }
    seen
}

/// REQ-NFR-006, REQ-CORE-006: what the parent will do when the subgame is over.
#[test]
fn req_nfr_006_parent_of_a_subgame() {
    assert_covered(
        |second| {
            let mut t = arena(json!([child(), gain(1)]), json!([child(), gain(5)]));
            enter(&mut t, second, &[]);
            assert_eq!((depth(&t), lives(&t)), (1, vec![20, 20]));
            t
        },
        |t| {
            let after = back(t);
            assert!([21, 25].contains(&after[0].iter().copied().max().unwrap()));
            after
        },
    );
}

/// REQ-NFR-006, REQ-CORE-006: the parent still counts after some play in the subgame.
#[test]
fn req_nfr_006_parent_of_a_subgame_that_goes_on() {
    assert_covered(
        |second| {
            let mut t = arena(json!([child(), gain(1)]), json!([child(), gain(5)]));
            enter(&mut t, second, &[]);
            for _ in 0..12 {
                t.step();
            }
            assert_eq!((depth(&t), lives(&t)), (1, vec![20, 20]));
            assert!(has_priority(&t));
            t
        },
        back,
    );
}

/// REQ-NFR-006, REQ-CORE-006: an answer given in the parent's resolution before the subgame.
#[test]
fn req_nfr_006_answer_in_the_parent_before_the_subgame() {
    assert_covered(
        |second| {
            let effect = json!([may(gain(3)), child(), gain(1)]);
            let mut t = arena(effect.clone(), effect);
            enter(&mut t, false, &[yes_or_no(second)]);
            t
        },
        back,
    );
}

/// REQ-NFR-006, REQ-CORE-006: the outermost game counts inside a subgame of a subgame.
#[test]
fn req_nfr_006_outermost_parent_of_a_nested_subgame() {
    assert_covered(|second| nested(second, false), back);
}

/// REQ-NFR-006, REQ-CORE-006: so does the game in the middle.
#[test]
fn req_nfr_006_middle_parent_of_a_nested_subgame() {
    assert_covered(|second| nested(false, second), back);
}
fn nested(outer: bool, middle: bool) -> Table {
    let mut t = arena(json!([child(), gain(1)]), json!([child(), gain(5)]));
    enter(&mut t, outer, &[]);
    enter(&mut t, middle, &[]);
    assert_eq!((depth(&t), lives(&t)), (2, vec![20, 20]));
    t
}

/// REQ-NFR-006, REQ-CORE-006: at a question after the subgame in the same resolution, what the
/// subgame left behind counts: here a card that stays in its command zone and does not return
/// to the library.
#[test]
fn req_nfr_006_what_a_subgame_left_behind() {
    let library_sizes = |t: &Table| {
        let v = t.view();
        let players = v["players"].as_array().unwrap().iter();
        players
            .map(|p| p["libraryCount"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_covered(
        |second| {
            let away = json!([{"op": "MOVE", "objects": {"ref": "SELF"}, "toZone": "COMMAND"}]);
            let mut t = arena(json!([child(), may(gain(3))]), away);
            enter(&mut t, false, &[]);
            if second {
                cast(&mut t, true);
                settle(&mut t);
                assert_eq!(depth(&t), 1);
            }
            leave(&mut t);
            assert!(t.request().validate(&R::Yes).is_ok(), "the offer is open");
            t
        },
        |t| {
            settle(t);
            library_sizes(t)
        },
    );
}

/// REQ-NFR-006, REQ-CORE-006: at such a question, an answer from before the subgame counts.
#[test]
fn req_nfr_006_answer_before_a_subgame_that_is_over() {
    assert_covered(
        |second| {
            let effect = json!([may(gain(3)), child(), may(gain(10))]);
            let mut t = arena(effect.clone(), effect);
            enter(&mut t, false, &[yes_or_no(second)]);
            leave(&mut t);
            assert!(t.request().validate(&R::Yes).is_ok(), "the offer is open");
            t
        },
        lives_after,
    );
}
