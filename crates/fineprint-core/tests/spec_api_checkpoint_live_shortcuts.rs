// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The trusted match checkpoint covers an open shortcut proposal and what follows from it
//! (REQ-NFR-006, REQ-API-005, REQ-LOOP-001). Black-box: from the brief of issue #421.

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use live::*;

/// Three players in the first main phase; everyone holds free instants that gain 1 or 5 life.
fn table() -> Table {
    let instant = |id: &str, n| {
        let spell = json!([{"kind": "SPELL", "abilityId": "run", "effect": [gain(n)]}]);
        card(id, "Instant", &[], "{0}", spell)
    };
    Table::new(
        &[(instant("test.small", 1), 4), (instant("test.large", 5), 4)],
        3,
        3,
    )
}
fn propose(t: &mut Table, steps: Vec<(PlayerId, R)>) {
    t.engine.propose_shortcut(t.session, P1, steps).unwrap();
    voter(t, P2);
}
fn voter(t: &Table, who: PlayerId) {
    let q = t.request();
    assert_eq!(q.chooser, who);
    assert!(matches!(q.payload, ChoicePayload::ShortcutResponse { .. }));
}
fn passes(players: &[PlayerId]) -> Vec<(PlayerId, R)> {
    players.iter().map(|&p| (p, R::PassPriority)).collect()
}
/// The cast of `name` that `who` has as soon as they get priority.
fn cast_of(t: &Table, who: PlayerId, name: &str) -> R {
    let v = t.hand_view(who);
    let hand = v["zones"]["hands"][format!("PLAYER_{}", who.get())].clone();
    let card = hand
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["cardDefId"] == name);
    let id = card.expect("the card is in hand")["objectId"]
        .as_str()
        .unwrap();
    R::InitiateCast {
        object: ObjectId::new(id.trim_start_matches("OBJ_").parse().unwrap()),
        face_index: 0,
        cast_mode: "NORMAL".into(),
    }
}
/// Everyone accepts; then who is asked what.
fn accepted(t: &mut Table) -> (PlayerId, String) {
    while matches!(t.request().payload, ChoicePayload::ShortcutResponse { .. }) {
        t.answer(R::Accept);
    }
    asked(t)
}
fn asked(t: &Table) -> (PlayerId, String) {
    let q = t.request();
    (
        q.chooser,
        format!("{:?} {}", q.payload, t.view()["turnInfo"]),
    )
}

/// REQ-NFR-006, REQ-API-005: an open proposal, or none.
#[test]
fn req_nfr_006_open_proposal() {
    let mut t = table();
    let before = t.checkpoint();
    propose(&mut t, passes(&[P1]));
    assert_ne!(t.checkpoint(), before);
}

/// REQ-NFR-006, REQ-API-005: how far an open proposal goes.
#[test]
fn req_nfr_006_length_of_an_open_proposal() {
    assert_covered(
        |second| {
            let mut t = table();
            let all = [P1, P2, P3];
            propose(&mut t, passes(if second { &all } else { &all[..2] }));
            t
        },
        accepted,
    );
}

/// REQ-NFR-006, REQ-API-005: what an open proposal does.
#[test]
fn req_nfr_006_step_of_an_open_proposal() {
    assert_covered(
        |second| {
            let mut t = table();
            let name = if second { "test.large" } else { "test.small" };
            let cast = cast_of(&t, P1, name);
            propose(&mut t, vec![(P1, cast)]);
            t
        },
        |t| {
            accepted(t);
            lives_after(t)
        },
    );
}

/// REQ-NFR-006, REQ-API-005: where the answers so far have put the end of the proposal.
#[test]
fn req_nfr_006_shortened_end_of_an_open_proposal() {
    assert_covered(
        |second| {
            let mut t = table();
            propose(&mut t, passes(&[P1, P2, P3]));
            t.answer(if second {
                R::Shorten { at_index: 1 }
            } else {
                R::Accept
            });
            voter(&t, P3);
            t
        },
        accepted,
    );
}

/// REQ-NFR-006, REQ-API-005: the same end, proposed at once or by a player who has to do
/// something else there.
#[test]
fn req_nfr_006_responses_to_an_open_proposal() {
    assert_covered(
        |second| {
            let mut t = table();
            if second {
                propose(&mut t, passes(&[P1, P2]));
                t.answer(R::Shorten { at_index: 1 });
            } else {
                propose(&mut t, passes(&[P1]));
                t.answer(R::Accept);
            }
            voter(&t, P3);
            t
        },
        |t| {
            let who = accepted(t);
            let can_pass = t.request().validate(&R::PassPriority).is_ok();
            (who, can_pass)
        },
    );
}

/// The three passes, shortened by player 2 to do something else than `proposed`.
fn shortened(proposed: impl Fn(&Table) -> Option<R>) -> Table {
    let mut t = table();
    let step = proposed(&t);
    let mut steps = passes(&[P1]);
    let shorten = step.is_some();
    steps.extend(step.map(|s| (P2, s)));
    propose(&mut t, steps);
    t.answer(if shorten {
        R::Shorten { at_index: 1 }
    } else {
        R::Accept
    });
    voter(&t, P3);
    t.answer(R::Accept);
    assert!(has_priority(&t));
    assert_eq!(t.request().chooser, P2);
    t
}

/// REQ-NFR-006, REQ-API-005: after the shortcut, player 2 may not pass, or may.
#[test]
fn req_nfr_006_excluded_pass_after_a_shortcut() {
    assert_covered(
        |second| shortened(|_| second.then_some(R::PassPriority)),
        asked_now,
    );
}
fn asked_now(t: &mut Table) -> (PlayerId, String) {
    asked(t)
}

/// REQ-NFR-006, REQ-API-005: which spell player 2 may not cast now.
#[test]
fn req_nfr_006_excluded_spell_after_a_shortcut() {
    assert_covered(
        |second| {
            let name = if second { "test.large" } else { "test.small" };
            shortened(|t| Some(cast_of(t, P2, name)))
        },
        asked_now,
    );
}

/// REQ-API-005, REQ-NFR-006: once player 2 has done something else, nothing is left of the
/// proposal: the same spell cast without a shortcut leads to an equal checkpoint.
#[test]
fn req_api_005_nothing_is_left_of_an_accepted_shortcut() {
    let run = |shortcut: bool| {
        let mut t = table();
        if shortcut {
            propose(&mut t, passes(&[P1]));
            t.answer(R::Accept);
            t.answer(R::Accept);
        } else {
            t.answer(R::PassPriority);
        }
        assert_eq!((t.request().chooser, has_priority(&t)), (P2, true));
        t.checkpoint()
    };
    assert_eq!(run(false), run(true));
}

/// REQ-API-005: a refused proposal or response leaves the checkpoint and the save.
#[test]
fn req_api_005_a_refused_response_leaves_the_checkpoint() {
    let mut t = table();
    let s = t.session;
    let before = (t.checkpoint(), bytes(&t.engine, s));
    for steps in [vec![], passes(&[P2]), vec![(P1, R::Yes)]] {
        t.engine.propose_shortcut(s, P1, steps).unwrap_err();
        assert_eq!((t.checkpoint(), bytes(&t.engine, s)), before);
    }
    propose(&mut t, passes(&[P1, P2, P3]));
    let before = (t.checkpoint(), bytes(&t.engine, s));
    let q = t.request();
    for a in [
        R::Shorten { at_index: 0 },
        R::Shorten { at_index: 2 },
        R::Shorten { at_index: 9 },
        R::PassPriority,
    ] {
        respond(&mut t.engine, s, P2, q.request_id, a).unwrap_err();
        respond(&mut t.engine, s, P3, q.request_id, R::Accept).unwrap_err();
        assert_eq!((t.checkpoint(), bytes(&t.engine, s)), before);
    }
}
