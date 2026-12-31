// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-API-002, REQ-LOOP-001. Shortcut negotiation through the public match API.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_core::format::TimeoutPolicy;
use fineprint_core::view::{EngineDomainEvent, Viewer};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);
const P3: PlayerId = PlayerId::new(3);
const P4: PlayerId = PlayerId::new(4);

fn table(policy: TimeoutPolicy, seats: usize) -> (Box<dyn IRulesEngine>, MatchSessionId) {
    let mut engine = new_engine();
    let mut format = tiny_format(policy);
    format.players = fineprint_core::format::multiplayer().players;
    let mut config = config_with(format, vec![deck(&SEAT0_DECK); seats]);
    config.starting_player = Some(P1);
    let id = start(engine.as_mut(), config, 113);
    let priority = run_until(engine.as_mut(), id, |q| {
        matches!(q.payload, ChoicePayload::PriorityAction { .. })
    });
    assert_eq!(priority.chooser, P1);
    (engine, id)
}

fn proposal(engine: &mut dyn IRulesEngine, id: MatchSessionId) {
    engine
        .propose_shortcut(id, P1, vec![(P1, ChoiceResponse::PassPriority)])
        .expect("propose one pass");
}

fn vote(engine: &dyn IRulesEngine, id: MatchSessionId, seat: PlayerId) -> PendingChoiceRequest {
    let q = pending(engine, id).expect("pending vote");
    assert_eq!(q.chooser, seat);
    assert!(matches!(q.payload, ChoicePayload::ShortcutResponse { .. }));
    q
}

fn assert_priority(engine: &dyn IRulesEngine, id: MatchSessionId, seat: PlayerId) {
    let q = pending(engine, id).expect("priority");
    assert!(
        matches!(q.payload, ChoicePayload::PriorityAction { .. }),
        "{q:?}"
    );
    assert_eq!(q.chooser, seat);
}

fn assert_applied(events: &[EngineDomainEvent], expected: u64) {
    let counts: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            EngineDomainEvent::ShortcutApplied {
                player_id,
                iterations,
            } => {
                assert_eq!(player_id, "PLAYER_1");
                Some(*iterations)
            }
            _ => None,
        })
        .collect();
    assert_eq!(counts, [expected]);
}

/// REQ-FMT-003, REQ-API-002, REQ-LOOP-001, CR 733.2a, CR 800.4.
/// A departed seat cannot propose or be named as a later actor.
#[test]
fn departed_actor_rejected_atomically() {
    let (mut e, id) = table(TimeoutPolicy::AutoPass, 4);
    e.concede(id, P2).unwrap();
    let saved = bytes(e.as_ref(), id);
    let priority = pending(e.as_ref(), id);
    for (proposer, actors) in [(P2, vec![P2]), (P1, vec![P1, P2])] {
        let actions = actors
            .into_iter()
            .map(|p| (p, ChoiceResponse::PassPriority))
            .collect();
        assert!(e.propose_shortcut(id, proposer, actions).is_err());
        assert_eq!(bytes(e.as_ref(), id), saved);
        assert_eq!(pending(e.as_ref(), id), priority);
    }
}

/// REQ-FMT-003, REQ-API-002, REQ-LOOP-001, CR 733.2b, CR 800.4.
/// A seat that left before the proposal neither votes nor receives priority.
#[test]
fn departed_seat_skipped_in_turn_order() {
    let (mut e, id) = table(TimeoutPolicy::AutoPass, 4);
    e.concede(id, P2).unwrap();
    assert_priority(e.as_ref(), id, P1);
    proposal(e.as_mut(), id);
    let twin = e.deserialize_state(&bytes(e.as_ref(), id)).unwrap();
    for seat in [P3, P4] {
        let q = vote(e.as_ref(), id, seat);
        assert_eq!(vote(e.as_ref(), twin, seat), q);
        assert_eq!(q.reveal_to, [P1, P3, P4]);
        let step = respond(e.as_mut(), id, seat, q.request_id, ChoiceResponse::Accept).unwrap();
        let replay = respond(e.as_mut(), twin, seat, q.request_id, ChoiceResponse::Accept).unwrap();
        assert_eq!(fp(&step), fp(&replay));
        assert_eq!(bytes(e.as_ref(), id), bytes(e.as_ref(), twin));
        if seat == P4 {
            assert_applied(&step.domain_events, 1);
        }
    }
    assert_priority(e.as_ref(), id, P3);
    let view = e.get_player_view(id, Viewer::Player(P3)).unwrap();
    assert_eq!(view.players.len(), 4);
    assert_eq!(view.players[1].player_id, "PLAYER_2");
    assert!(!view.players[1].in_game);
    step(e.as_mut(), id);
    assert_priority(e.as_ref(), id, P4);
}

fn propose_passes(e: &mut dyn IRulesEngine, id: MatchSessionId) {
    let passes = [P1, P2, P3]
        .into_iter()
        .map(|p| (p, ChoiceResponse::PassPriority))
        .collect();
    e.propose_shortcut(id, P1, passes).unwrap();
}

fn reject_shortening(
    e: &mut dyn IRulesEngine,
    id: MatchSessionId,
    q: &PendingChoiceRequest,
    at_index: u64,
) {
    let saved = bytes(e, id);
    let response = ChoiceResponse::Shorten { at_index };
    assert!(q.validate(&response).is_err());
    assert!(respond(e, id, q.chooser, q.request_id, response).is_err());
    assert_eq!(bytes(e, id), saved);
    assert_eq!(&vote(e, id, q.chooser), q);
}

/// REQ-API-002, REQ-LOOP-001, CR 733.2b, CR 733.2c. P3 can shorten at
/// their own pass after P2 accepts, but cannot choose either earlier pass.
#[test]
fn later_responder_shortens_at_own_choice() {
    let (mut e, id) = table(TimeoutPolicy::AutoPass, 3);
    propose_passes(e.as_mut(), id);
    let q = vote(e.as_ref(), id, P2);
    respond(e.as_mut(), id, P2, q.request_id, ChoiceResponse::Accept).unwrap();
    let q = vote(e.as_ref(), id, P3);
    reject_shortening(e.as_mut(), id, &q, 0);
    reject_shortening(e.as_mut(), id, &q, 1);
    let own = ChoiceResponse::Shorten { at_index: 2 };
    assert_eq!(q.default_on_timeout, ChoiceResponse::Accept);
    q.validate(&own).unwrap();
    let result = respond(e.as_mut(), id, P3, q.request_id, own).unwrap();
    assert_applied(&result.domain_events, 2);
    assert_priority(e.as_ref(), id, P3);
}

fn timeout_after_shortening(policy: TimeoutPolicy) {
    let (mut e, id) = table(policy, 3);
    propose_passes(e.as_mut(), id);
    let q = vote(e.as_ref(), id, P2);
    reject_shortening(e.as_mut(), id, &q, 0);
    reject_shortening(e.as_mut(), id, &q, 2);
    let own = ChoiceResponse::Shorten { at_index: 1 };
    assert_eq!(q.default_on_timeout, ChoiceResponse::Accept);
    q.validate(&own).unwrap();
    respond(e.as_mut(), id, P2, q.request_id, own).unwrap();
    let last = vote(e.as_ref(), id, P3);
    assert_ne!(last.request_id, q.request_id);
    assert!(
        matches!(&last.payload, ChoicePayload::ShortcutResponse{sequence, ..} if sequence.len()==1)
    );
    // Only the proposer's step remains. P3 cannot shorten at zero or
    // restore a step that was already removed from the proposal.
    reject_shortening(e.as_mut(), id, &last, 0);
    reject_shortening(e.as_mut(), id, &last, 2);
    let saved = bytes(e.as_ref(), id);
    let twin = e.deserialize_state(&saved).unwrap();
    assert_eq!(vote(e.as_ref(), twin, P3), last);
    let accepted = respond(
        e.as_mut(),
        twin,
        P3,
        last.request_id,
        ChoiceResponse::Accept,
    )
    .unwrap();
    let timed = e
        .submit_timeout(id, P3)
        .expect("accept the remaining proposer pass");
    assert_eq!(fp(&timed), fp(&accepted));
    assert_applied(&timed.domain_events, 1);
    assert_applied(&accepted.domain_events, 1);
    assert_eq!(bytes(e.as_ref(), id), bytes(e.as_ref(), twin));
    assert_priority(e.as_ref(), id, P2);
    assert_eq!(last.default_on_timeout, ChoiceResponse::Accept);
    last.validate(&last.default_on_timeout).unwrap();
}

/// REQ-API-002, REQ-LOOP-001, CR 733.2b, CR 733.2c.
#[test]
fn auto_pass_accepts_when_no_own_step_remains() {
    timeout_after_shortening(TimeoutPolicy::AutoPass);
}

/// REQ-API-002, REQ-LOOP-001, CR 733.2b, CR 733.2c.
#[test]
fn auto_pass_then_default_accepts_when_no_own_step_remains() {
    timeout_after_shortening(TimeoutPolicy::AutoPassThenDefaultChoice);
}

/// REQ-API-002, REQ-FMT-003, CR 800.4, CR 733.2b.
/// A loss ends this negotiation, leaving the surviving seats to play.
#[test]
fn game_loss_timeout_cancels_vote() {
    let (mut e, id) = table(TimeoutPolicy::GameLoss, 3);
    propose_passes(e.as_mut(), id);
    let q = vote(e.as_ref(), id, P2);
    respond(
        e.as_mut(),
        id,
        P2,
        q.request_id,
        ChoiceResponse::Shorten { at_index: 1 },
    )
    .unwrap();
    vote(e.as_ref(), id, P3);
    let loss = e.submit_timeout(id, P3).unwrap();
    assert!(loss.game_over.is_none());
    assert_priority(e.as_ref(), id, P1);
    let view = e.get_player_view(id, Viewer::Player(P1)).unwrap();
    assert!(!view.players[2].in_game);
}
