// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests: `submit_action` validation, a bounded response fuzz, `set_player_yields` and
//! `get_pending_choice` purity (REQ-API-002, REQ-API-001, R12). Black-box: written from the
//! FP-077 brief only.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_core::api::{ApiError, IRulesEngine, PriorityYieldConfig};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, RequestId};
use fineprint_core::format::TimeoutPolicy;
use support::*;

fn illegal_message(r: &Result<fineprint_core::api::StepResult, ApiError>) -> Option<String> {
    match r {
        Err(ApiError::IllegalResponse(m)) => Some(m.to_string()),
        _ => None,
    }
}

/// REQ-API-002: an answer by the player who does not have the pending choice gives
/// `NotYourChoice` and changes nothing; at the mulligan and at a priority decision.
#[test]
fn wrong_player_is_not_your_choice() {
    let mut e = new_engine();
    let ps = players(e.as_mut(), cfg, 1);
    let s = start(e.as_mut(), cfg(), 1);
    for priority in [false, true] {
        let req = run_until(e.as_mut(), s, |r| {
            matches!(r.payload, ChoicePayload::PriorityAction { .. }) == priority
        });
        let before = bytes(e.as_ref(), s);
        let answer = scripted_answer(&req);
        let r = respond(
            e.as_mut(),
            s,
            other(ps, req.chooser),
            req.request_id,
            answer,
        );
        assert!(matches!(r, Err(ApiError::NotYourChoice)), "{r:?}");
        assert_eq!(bytes(e.as_ref(), s), before);
        assert_eq!(pending(e.as_ref(), s), Some(req));
    }
}

/// REQ-API-002: an unknown session or player is refused by submit_action.
#[test]
fn unknown_session_and_player() {
    let mut e = new_engine();
    let ps = players(e.as_mut(), cfg, 1);
    let s = start(e.as_mut(), cfg(), 1);
    let req = pending(e.as_ref(), s).expect("pending");
    let before = bytes(e.as_ref(), s);
    let r = respond(
        e.as_mut(),
        unknown_session(),
        req.chooser,
        req.request_id,
        scripted_answer(&req),
    );
    assert!(matches!(r, Err(ApiError::UnknownSession)), "{r:?}");
    let r = respond(
        e.as_mut(),
        s,
        stranger(ps),
        req.request_id,
        scripted_answer(&req),
    );
    assert!(matches!(r, Err(ApiError::UnknownPlayer)), "{r:?}");
    assert_eq!(bytes(e.as_ref(), s), before);
    assert!(matches!(
        e.get_pending_choice(unknown_session()),
        Err(ApiError::UnknownSession)
    ));
    assert!(matches!(
        e.serialize_state(unknown_session()),
        Err(ApiError::UnknownSession)
    ));
}

/// REQ-API-002: answering with the id of an already answered request gives `StaleRequest`.
#[test]
fn stale_request_id() {
    let mut e = new_engine();
    let s = start(e.as_mut(), cfg(), 2);
    let mut answered = Vec::new();
    for _ in 0..12 {
        let req = pending(e.as_ref(), s).expect("pending");
        answered.push(req.request_id);
        let _ = step(e.as_mut(), s);
        let now = pending(e.as_ref(), s).expect("pending");
        let before = bytes(e.as_ref(), s);
        for old in &answered {
            if *old == now.request_id {
                continue;
            }
            let r = respond(e.as_mut(), s, now.chooser, *old, scripted_answer(&now));
            assert!(
                matches!(r, Err(ApiError::StaleRequest)),
                "id {old:?}: {r:?}"
            );
        }
        assert_eq!(bytes(e.as_ref(), s), before);
    }
}

/// REQ-API-002: a response that does not answer the request gives `IllegalResponse`.
#[test]
fn illegal_responses() {
    let mut e = new_engine();
    let s = start(e.as_mut(), cfg(), 3);
    // Mulligan decision answered wrongly.
    let req = pending(e.as_ref(), s).expect("pending");
    let ChoicePayload::MulliganDecision {
        hand, to_bottom, ..
    } = req.payload.clone()
    else {
        panic!("first choice is a mulligan decision");
    };
    let before = bytes(e.as_ref(), s);
    let mut wrong = vec![
        ChoiceResponse::PassPriority,
        ChoiceResponse::Yes,
        ChoiceResponse::SubmitSet { objects: vec![] },
    ];
    // A kept hand putting the wrong number of cards on the bottom.
    let n = usize::try_from(to_bottom).unwrap_or(0);
    wrong.push(ChoiceResponse::KeepHand {
        bottom: hand.iter().take(n + 1).copied().collect(),
    });
    for w in wrong {
        assert!(req.validate(&w).is_err());
        let r = respond(e.as_mut(), s, req.chooser, req.request_id, w.clone());
        assert!(
            matches!(r, Err(ApiError::IllegalResponse(_))),
            "{w:?}: {r:?}"
        );
        assert_eq!(bytes(e.as_ref(), s), before);
    }
    // Priority decision answered wrongly.
    let req = run_until(e.as_mut(), s, |r| {
        matches!(r.payload, ChoicePayload::PriorityAction { .. })
    });
    let before = bytes(e.as_ref(), s);
    for w in [
        ChoiceResponse::TakeMulligan,
        ChoiceResponse::KeepHand { bottom: vec![] },
        ChoiceResponse::No,
    ] {
        let r = respond(e.as_mut(), s, req.chooser, req.request_id, w.clone());
        assert!(
            matches!(r, Err(ApiError::IllegalResponse(_))),
            "{w:?}: {r:?}"
        );
        assert_eq!(bytes(e.as_ref(), s), before);
    }
}

/// REQ-API-002, REQ-CORE-004: every offered action works on a fresh copy of the
/// pending session. Unoffered answers fail atomically and hand ids stay chooser-only.
#[test]
fn offered_priority_actions() {
    let mut e = new_engine();
    let make = || {
        config_with(
            tiny_format(TimeoutPolicy::AutoPass),
            vec![deck(&LAND_DECK), deck(&LAND_DECK)],
        )
    };
    let s = start(e.as_mut(), make(), 4);
    let first = pending(e.as_ref(), s).expect("pending");
    let mut hand_objects = request_objects(&first);
    let mut checked_offered = 0usize;
    let mut checked_priority = 0usize;
    for _ in 0..STEP_BOUND {
        let Some(req) = pending(e.as_ref(), s) else {
            break;
        };
        if let ChoicePayload::MulliganDecision { hand, .. } = &req.payload {
            hand_objects.extend(hand.iter().copied());
        }
        if let ChoicePayload::PriorityAction { actions, .. } = &req.payload {
            let obj = request_objects(&req)
                .first()
                .copied()
                .or_else(|| hand_objects.first().copied())
                .expect("some object id");
            let mut tries: Vec<ChoiceResponse> = actions.clone();
            assert!(req.hidden);
            assert_eq!(req.reveal_to, vec![req.chooser]);
            checked_offered += actions.len();
            tries.extend([
                ChoiceResponse::PlayLand {
                    object: obj,
                    face_index: 0,
                },
                ChoiceResponse::InitiateCast {
                    object: obj,
                    face_index: 0,
                    cast_mode: "NORMAL".to_string(),
                },
                ChoiceResponse::Activate {
                    object: obj,
                    ability_id: "a0".to_string(),
                },
                ChoiceResponse::SpecialAction {
                    kind: "TURN_FACE_UP".to_string(),
                    object: obj,
                },
            ]);
            let before = bytes(e.as_ref(), s);
            for t in tries {
                if actions.contains(&t) {
                    let copy = e.deserialize_state(&before).expect("restore at priority");
                    respond(e.as_mut(), copy, req.chooser, req.request_id, t.clone())
                        .expect("offered action must succeed");
                    continue;
                }
                let r = respond(e.as_mut(), s, req.chooser, req.request_id, t.clone());
                let msg = illegal_message(&r)
                    .unwrap_or_else(|| panic!("{t:?} must be IllegalResponse, got {r:?}"));
                assert!(!msg.is_empty());
                assert_eq!(bytes(e.as_ref(), s), before);
            }
            checked_priority += 1;
            if checked_priority >= 12 {
                break;
            }
        }
        let r = step(e.as_mut(), s);
        if r.game_over.is_some() {
            break;
        }
    }
    assert!(checked_priority > 0, "some priority decision was reached");
    assert!(checked_offered > 0, "expected at least one land play");
}

/// REQ-API-002, R12: a bounded, literal-seeded fuzz of arbitrary responses (any player, any
/// request id near the current one) against every pending request of many games: no panic;
/// every refused action leaves the serialized state unchanged; an accepted action came from the
/// chooser, named the current request and validates against it.
#[test]
fn fuzz_arbitrary_responses() {
    let mut e = new_engine();
    let mut rng = Rng::new(0x00A1_0077);
    let mut seed = 100u64;
    let mut ps = players(e.as_mut(), cfg, seed);
    let mut s = start(e.as_mut(), cfg(), seed);
    let mut accepted = 0u32;
    let mut refused = 0u32;
    for _ in 0..2_000 {
        let Some(req) = pending(e.as_ref(), s) else {
            seed += 1;
            ps = players(e.as_mut(), cfg, seed);
            s = start(e.as_mut(), cfg(), seed);
            continue;
        };
        let known = request_objects(&req);
        let response = if rng.below(4) == 0 {
            // Sometimes a sensible answer, so the games advance.
            scripted_answer(&req)
        } else {
            arbitrary_response(&mut rng, &known)
        };
        let player = match rng.below(5) {
            0 => other(ps, req.chooser),
            1 => stranger(ps),
            _ => req.chooser,
        };
        let id = match rng.below(5) {
            0 => RequestId::new(req.request_id.get().wrapping_add(rng.below(3))),
            1 => RequestId::new(req.request_id.get().saturating_sub(rng.below(3))),
            2 => RequestId::new(rng.next_u64()),
            _ => req.request_id,
        };
        let before = bytes(e.as_ref(), s);
        match respond(e.as_mut(), s, player, id, response.clone()) {
            Ok(r) => {
                accepted += 1;
                assert_eq!(player, req.chooser);
                assert_eq!(id, req.request_id);
                assert!(req.validate(&response).is_ok(), "accepted {response:?}");
                assert_eq!(r.pending, pending(e.as_ref(), s));
                if r.game_over.is_some() {
                    assert!(pending(e.as_ref(), s).is_none());
                }
            }
            Err(err) => {
                refused += 1;
                assert_eq!(bytes(e.as_ref(), s), before, "refused {response:?}: {err}");
                assert_eq!(pending(e.as_ref(), s), Some(req));
            }
        }
    }
    assert!(
        accepted > 0 && refused > 0,
        "accepted {accepted}, refused {refused}"
    );
}

/// REQ-API-002: set_player_yields stores the config for a known session and player, refuses
/// unknown ones, and (SRS: a replay never depends on client yield settings) does not change the
/// game: the same scripted game with and without yields gives identical events and bytes.
#[test]
fn yields_are_stored_without_changing_behaviour() {
    let mut e = new_engine();
    let ps = players(e.as_mut(), cfg, 13);
    assert!(matches!(
        e.set_player_yields(unknown_session(), ps[0], PriorityYieldConfig::default()),
        Err(ApiError::UnknownSession)
    ));
    let plain = start(e.as_mut(), cfg(), 13);
    let yielded = start(e.as_mut(), cfg(), 13);
    assert!(matches!(
        e.set_player_yields(yielded, stranger(ps), PriorityYieldConfig::default()),
        Err(ApiError::UnknownPlayer)
    ));
    for p in ps {
        e.set_player_yields(yielded, p, PriorityYieldConfig::default())
            .expect("yields stored");
    }
    // Set again mid-game too.
    let a = run_steps(e.as_mut(), plain, 4);
    let b = run_steps(e.as_mut(), yielded, 4);
    for p in ps {
        e.set_player_yields(yielded, p, PriorityYieldConfig::default())
            .expect("yields stored");
    }
    assert_eq!(fps(&a), fps(&b));
    let a = run_to_end(e.as_mut(), plain);
    let b = run_to_end(e.as_mut(), yielded);
    assert_eq!(fps(&a), fps(&b), "identical events");
    assert_eq!(
        bytes(e.as_ref(), plain),
        bytes(e.as_ref(), yielded),
        "identical final bytes"
    );
}

/// REQ-API-002: get_pending_choice is a pure read: repeated calls are equal and the serialized
/// state does not change around them, at every step of a game.
#[test]
fn get_pending_choice_is_pure() {
    let mut e = new_engine();
    let s = start(e.as_mut(), cfg(), 14);
    for _ in 0..STEP_BOUND {
        let before = bytes(e.as_ref(), s);
        let a = e.get_pending_choice(s).expect("read");
        let b = e.get_pending_choice(s).expect("read");
        assert_eq!(a, b);
        assert_eq!(bytes(e.as_ref(), s), before);
        if a.is_none() {
            return;
        }
        let _ = step(e.as_mut(), s);
    }
    panic!("did not finish");
}

/// REQ-API-001: the trait is usable as `&mut dyn IRulesEngine` from a helper.
#[test]
fn trait_object_usable_in_helpers() {
    fn drive(e: &mut dyn IRulesEngine) -> usize {
        let s = e.create_match(cfg(), 15).expect("create");
        run_to_end(e, s).len()
    }
    let mut e = new_engine();
    assert!(drive(e.as_mut()) > 0);
}
