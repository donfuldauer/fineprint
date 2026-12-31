// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::test_support::{P1, P2, defs, play, play_out, started};
use super::{
    ApiError, IRulesEngine, MatchSessionId, PlayerAction, PlayerId, RulesEngine, StepResult,
};
use crate::choice::{ChoiceResponse, ChoiceType, PendingChoiceRequest};
use crate::format::TimeoutPolicy;
use crate::replay::ReplayLog;
use crate::view::EngineDomainEvent;

fn pending(e: &RulesEngine, id: MatchSessionId) -> PendingChoiceRequest {
    e.get_pending_choice(id).expect("session").expect("pending")
}

fn setup() -> (RulesEngine, MatchSessionId, PlayerId, PlayerId) {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 17);
    let q = pending(&e, id);
    assert!(
        e.propose_shortcut(
            id,
            q.chooser,
            vec![(q.chooser, ChoiceResponse::PassPriority)]
        )
        .is_err()
    );
    for _ in 0..10 {
        let q = pending(&e, id);
        if q.choice_type == ChoiceType::PriorityAction {
            return (e, id, q.chooser, if q.chooser == P1 { P2 } else { P1 });
        }
        play(&mut e, id, 1);
    }
    panic!("expected priority")
}

fn answer(
    e: &mut RulesEngine,
    id: MatchSessionId,
    response: ChoiceResponse,
) -> Result<StepResult, ApiError> {
    let q = pending(e, id);
    e.submit_action(
        id,
        q.chooser,
        PlayerAction::Respond {
            request_id: q.request_id,
            response,
        },
    )
}

fn run() -> Vec<u8> {
    let (mut e, id, p, other) = setup();
    let before = e.serialize_state(id).expect("save");
    let manual = e.deserialize_state(&before).expect("manual");
    let q = pending(&e, id);
    let sequence = vec![
        (p, ChoiceResponse::PassPriority),
        (other, ChoiceResponse::PassPriority),
    ];
    assert_eq!(
        e.propose_shortcut(id, other, sequence.clone()),
        Err(ApiError::NotYourChoice)
    );
    for bad in [
        vec![],
        vec![(p, ChoiceResponse::Accept)],
        vec![(p, ChoiceResponse::PassPriority); 257],
    ] {
        assert!(e.propose_shortcut(id, p, bad).is_err());
    }
    assert_eq!(e.serialize_state(id).expect("save"), before);
    let proposed = e.propose_shortcut(id, p, sequence).expect("propose");
    let r = proposed.pending.expect("negotiating");
    assert_eq!(r.choice_type, ChoiceType::ShortcutResponse);
    assert_eq!(r.chooser, other);
    assert!(!proposed.domain_events.is_empty());
    assert!(
        e.explain_legality(
            id,
            other,
            &PlayerAction::Respond {
                request_id: r.request_id,
                response: ChoiceResponse::Accept
            }
        )
        .expect("explain")
        .legal
    );
    let mid = e.serialize_state(id).expect("save");
    assert!(
        e.propose_shortcut(id, other, vec![(other, ChoiceResponse::PassPriority)])
            .is_err()
    );
    assert_eq!(
        e.submit_action(
            id,
            p,
            PlayerAction::Respond {
                request_id: q.request_id,
                response: ChoiceResponse::PassPriority
            }
        ),
        Err(ApiError::StaleRequest)
    );
    assert!(answer(&mut e, id, ChoiceResponse::Shorten { at_index: 2 }).is_err());
    assert_eq!(e.serialize_state(id).expect("save"), mid);
    let restored = e.deserialize_state(&mid).expect("restore pending");
    assert_eq!(pending(&e, restored), r);
    let accepted = answer(&mut e, id, ChoiceResponse::Accept).expect("accept");
    assert_eq!(
        accepted,
        answer(&mut e, restored, ChoiceResponse::Accept).expect("restored")
    );
    assert!(matches!(
        accepted.domain_events.last(),
        Some(EngineDomainEvent::ShortcutApplied { iterations: 2, .. })
    ));
    let expected = play(&mut e, manual, 2)
        .into_iter()
        .flat_map(|step| step.events)
        .collect::<Vec<_>>();
    assert_eq!(accepted.events, expected);
    assert_eq!(
        e.get_omniscient_state(id).expect("state").state_hash,
        e.get_omniscient_state(manual).expect("state").state_hash
    );
    assert_eq!(play_out(&mut e, id), play_out(&mut e, restored));
    let end = e.serialize_state(id).expect("save");
    assert_eq!(end, e.serialize_state(restored).expect("same end"));
    let log = e.export_replay_log(id).expect("export");
    let decoded = ReplayLog::decode(&log.encode().expect("encode")).expect("decode");
    assert_eq!(decoded, log);
    let loaded = e
        .load_replay_log(&decoded, &defs(), None)
        .expect("replay")
        .session
        .expect("session");
    assert_eq!(end, e.serialize_state(loaded).expect("replayed"));
    end
}

// CR 733.2a–c: proposal, acceptance and execution.
#[test]
fn req_api_002_req_loop_001_shortcut_roundtrip() {
    assert_eq!(run(), run());
}

// CR 733.2b–c: shortened endpoint and interruption.
#[test]
fn req_loop_001_shortcut_shorten_interrupt_and_timeout() {
    for (response, count) in [
        (Some(ChoiceResponse::Shorten { at_index: 1 }), 1),
        (Some(ChoiceResponse::Accept), 1),
        // A timeout accepts a proposal in which the player only passes.
        (None, 2),
    ] {
        let (mut e, id, p, other) = setup();
        let next = if response == Some(ChoiceResponse::Accept) {
            p
        } else {
            other
        };
        e.propose_shortcut(
            id,
            p,
            vec![
                (p, ChoiceResponse::PassPriority),
                (next, ChoiceResponse::PassPriority),
            ],
        )
        .expect("propose");
        let step = if let Some(response) = response {
            answer(&mut e, id, response)
        } else {
            e.submit_timeout(id, other)
        }
        .expect("response");
        assert!(
            matches!(step.domain_events.last(),Some(EngineDomainEvent::ShortcutApplied{iterations,..}) if *iterations == count)
        );
        assert_eq!(pending(&e, id).chooser, if count == 1 { other } else { p });
        let bytes = e.serialize_state(id).expect("save");
        let restored = e.deserialize_state(&bytes).expect("restore");
        assert_eq!(pending(&e, id), pending(&e, restored));
        assert_eq!(play_out(&mut e, id), play_out(&mut e, restored));
    }
}

// CR 733.2c: choose differently at the shortened endpoint.
#[test]
fn req_loop_001_shortcut_different_choice_and_land_events() {
    use super::test_support::{config, deck_of};
    use crate::choice::ChoicePayload;
    use fineprint_dsl::card::CardDefinitionDSL;
    let mut e = RulesEngine::new();
    let land = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/lands/mana_land_green.json"
    ))
    .expect("land");
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.decks = vec![deck_of(&land.card_def_id, 5); 2];
    assert!(e.register_card_definitions(vec![land]).rejected.is_empty());
    let id = e.create_match(cfg, 17).expect("match");
    let mut previous = None;
    for _ in 0..50 {
        let q = pending(&e, id);
        if let ChoicePayload::PriorityAction { actions, .. } = q.payload
            && let Some(action) = actions
                .into_iter()
                .find(|a| matches!(a, ChoiceResponse::PlayLand { .. }))
        {
            let other = if q.chooser == P1 { P2 } else { P1 };
            // Start one decision earlier, when the opponent has the last
            // pass before the main phase.
            let id = previous.expect("previous priority");
            assert_eq!(pending(&e, id).chooser, other);
            e.propose_shortcut(
                id,
                other,
                vec![
                    (other, ChoiceResponse::PassPriority),
                    (q.chooser, action.clone()),
                ],
            )
            .expect("propose");
            let mid = e.serialize_state(id).expect("save");
            let agreed = e.deserialize_state(&mid).expect("load");
            let accepted = answer(&mut e, agreed, ChoiceResponse::Accept).expect("accept");
            assert!(!accepted.events.is_empty());
            assert!(answer(&mut e, id, ChoiceResponse::Shorten { at_index: 0 }).is_err());
            assert_eq!(e.serialize_state(id).unwrap(), mid);
            answer(&mut e, id, ChoiceResponse::Shorten { at_index: 1 }).expect("shorten");
            assert!(answer(&mut e, id, action).is_err());
            answer(&mut e, id, ChoiceResponse::PassPriority).expect("different");
            return;
        }
        let bytes = e.serialize_state(id).unwrap();
        previous = Some(e.deserialize_state(&bytes).unwrap());
        play(&mut e, id, 1);
    }
    panic!("expected a playable land")
}

fn multiplayer_priority(policy: TimeoutPolicy, seats: usize) -> (RulesEngine, MatchSessionId) {
    use super::test_support::{config, engine, mixed_deck};
    let mut cfg = config(policy);
    cfg.format.players.max = 4;
    cfg.starting_player = Some(P1);
    cfg.decks.resize_with(seats, mixed_deck);
    let mut e = engine();
    let id = e.create_match(cfg, 42).expect("multiplayer");
    for _ in 0..12 {
        let q = pending(&e, id);
        if q.choice_type == ChoiceType::PriorityAction {
            assert_eq!(q.chooser, P1);
            return (e, id);
        }
        play(&mut e, id, 1);
    }
    panic!("expected priority")
}

// REQ-FMT-003, REQ-API-002, REQ-LOOP-001, REQ-NFR-003. CR 800.4, 733.2a–c.
#[test]
fn req_fmt_003_shortcut_skips_departed_seats() {
    let (mut e, id) = multiplayer_priority(TimeoutPolicy::AutoPass, 4);
    let (p3, p4) = (PlayerId::new(3), PlayerId::new(4));
    e.concede(id, P2).expect("leave");
    let before = e.serialize_state(id).expect("save");
    let pass = (P1, ChoiceResponse::PassPriority);
    let departed = (P2, ChoiceResponse::PassPriority);
    assert!(e.propose_shortcut(id, P2, vec![departed.clone()]).is_err());
    assert!(matches!(
        e.propose_shortcut(id, P1, vec![pass.clone(), departed]),
        Err(ApiError::IllegalResponse(_))
    ));
    assert_eq!(e.serialize_state(id).expect("unchanged"), before);
    e.propose_shortcut(id, P1, vec![pass]).expect("propose");
    let saved = e.serialize_state(id).expect("save negotiation");
    let restored = e.deserialize_state(&saved).expect("restore negotiation");
    for responder in [p3, p4] {
        let q = pending(&e, id);
        assert_eq!(q, pending(&e, restored));
        assert_eq!(q.choice_type, ChoiceType::ShortcutResponse);
        assert_eq!(q.chooser, responder);
        assert_eq!(q.reveal_to, [P1, p3, p4]);
        let step = answer(&mut e, id, ChoiceResponse::Accept).expect("accept");
        assert_eq!(
            step,
            answer(&mut e, restored, ChoiceResponse::Accept).expect("restored accept")
        );
        if responder == p4 {
            assert!(matches!(
                step.domain_events.last(),
                Some(EngineDomainEvent::ShortcutApplied { iterations: 1, .. })
            ));
        }
    }
    assert_eq!(pending(&e, id).choice_type, ChoiceType::PriorityAction);
    assert_eq!(pending(&e, id).chooser, p3);
    assert_eq!(
        e.serialize_state(id).unwrap(),
        e.serialize_state(restored).unwrap()
    );
    answer(&mut e, id, ChoiceResponse::PassPriority).expect("continue");
    assert_eq!(pending(&e, id).chooser, p4);
}

// REQ-API-002, REQ-LOOP-001, REQ-TEST-001. CR 733.2b–c.
#[test]
fn req_api_002_shortcut_timeout_after_shortening_past_responders_choice() {
    for policy in [
        TimeoutPolicy::AutoPass,
        TimeoutPolicy::AutoPassThenDefaultChoice,
    ] {
        let (mut e, id) = multiplayer_priority(policy, 3);
        e.propose_shortcut(
            id,
            P1,
            vec![
                (P1, ChoiceResponse::PassPriority),
                (P2, ChoiceResponse::PassPriority),
                (PlayerId::new(3), ChoiceResponse::PassPriority),
            ],
        )
        .expect("propose");
        let first = pending(&e, id);
        let zero = ChoiceResponse::Shorten { at_index: 0 };
        assert_eq!(first.chooser, P2);
        assert!(first.validate(&zero).is_err());
        assert!(answer(&mut e, id, zero.clone()).is_err());
        let own = ChoiceResponse::Shorten { at_index: 1 };
        assert_eq!(first.default_on_timeout, ChoiceResponse::Accept);
        first.validate(&own).expect("can shorten");
        answer(&mut e, id, own).expect("shorten");
        let last = pending(&e, id);
        assert_eq!(last.chooser, PlayerId::new(3));
        assert!(
            matches!(&last.payload, crate::choice::ChoicePayload::ShortcutResponse { sequence, .. } if sequence.len()==1)
        );
        assert_eq!(last.default_on_timeout, ChoiceResponse::Accept);
        last.validate(&last.default_on_timeout)
            .expect("valid default");
        let saved = e.serialize_state(id).expect("save");
        assert!(answer(&mut e, id, zero).is_err());
        assert_eq!(saved, e.serialize_state(id).expect("unchanged"));
        let restored = e.deserialize_state(&saved).expect("restore");
        assert_eq!(pending(&e, restored), last);
        let step = e.submit_timeout(id, last.chooser).expect("timeout");
        assert_eq!(
            step,
            e.submit_timeout(restored, last.chooser)
                .expect("restored timeout")
        );
        assert!(matches!(
            step.domain_events.last(),
            Some(EngineDomainEvent::ShortcutApplied { iterations: 1, .. })
        ));
        assert_eq!(pending(&e, id).choice_type, ChoiceType::PriorityAction);
        assert_eq!(pending(&e, id).chooser, P2);
        assert_eq!(
            e.serialize_state(id).unwrap(),
            e.serialize_state(restored).unwrap()
        );
    }
}

// REQ-API-002, REQ-LOOP-001. CR 733.2b, 800.4. No response separates these proposals.
#[test]
fn req_api_002_shortcut_departure_chronology() {
    use super::wire::SessionWire;
    let (mut e, id) = multiplayer_priority(TimeoutPolicy::AutoPass, 4);
    let initial = pending(&e, id).request_id.get();
    for (turn, leaver) in [(0, P2), (1, P1)] {
        e.propose_shortcut(id, P1, vec![(P1, ChoiceResponse::PassPriority)])
            .unwrap();
        e.concede(id, leaver).unwrap();
        let q = pending(&e, id);
        assert_eq!(q.choice_type, ChoiceType::PriorityAction);
        assert_eq!(q.request_id.get(), initial + 2 * (turn + 1));
        let bytes = e.serialize_state(id).unwrap();
        let copy = e.deserialize_state(&bytes).unwrap();
        assert_eq!(pending(&e, copy), q);
        assert_eq!(e.serialize_state(copy).unwrap(), bytes);
        let mut wire = SessionWire::from_bytes(&bytes).unwrap();
        wire.shortcuts[0].cancelled_by_departure = Some(99);
        assert!(matches!(
            e.deserialize_state(&wire.to_bytes().unwrap()),
            Err(ApiError::CorruptState(_))
        ));
    }
    let p = pending(&e, id).chooser;
    e.propose_shortcut(id, p, vec![(p, ChoiceResponse::PassPriority)])
        .unwrap();
    let bytes = e.serialize_state(id).unwrap();
    let copy = e.deserialize_state(&bytes).unwrap();
    assert_eq!(pending(&e, id), pending(&e, copy));
    assert_eq!(pending(&e, id).request_id.get(), initial + 5);
    let accepted = answer(&mut e, id, ChoiceResponse::Accept).unwrap();
    assert_eq!(
        answer(&mut e, copy, ChoiceResponse::Accept).unwrap(),
        accepted
    );
    assert_eq!(
        e.serialize_state(copy).unwrap(),
        e.serialize_state(id).unwrap()
    );
    assert_eq!(pending(&e, id).request_id.get(), initial + 6);
}
