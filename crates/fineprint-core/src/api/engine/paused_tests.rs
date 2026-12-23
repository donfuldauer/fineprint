// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Leaving a match that is paused on the loop step budget (REQ-API-002). Synthetic cards only.
use super::*;
use crate::api::test_support::{GREEN, P1, config, deck_of, engine};
use crate::format::TimeoutPolicy;
use crate::view::EngineDomainEvent;

/// REQ-API-002 (CR 104.3a, 800.4a): a match paused on the loop step budget has no pending
/// request, but a player can still concede it with any number of players.
#[test]
fn req_api_002_concede_in_a_paused_match() {
    for seats in [2, 3, 4] {
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.format.players.max = 4;
        cfg.decks = vec![deck_of(GREEN, 5); seats];
        let mut e = engine();
        let id = e.create_match(cfg, 42).unwrap();
        // The state `settle` leaves when the budget runs out, without the million steps.
        let s = e.session_mut(id).unwrap();
        s.live.play.loop_paused = true;
        s.chunk = None;
        assert_eq!(e.get_pending_choice(id).unwrap(), None);
        for left in (2..=seats).rev() {
            let loser = e.session(id).unwrap().players[left - 1];
            let version = e.session(id).unwrap().state_version();
            let step = e.concede(id, loser).unwrap();
            assert!(e.session(id).unwrap().state_version() > version);
            assert_eq!(step.pending, None);
            let events = e.get_domain_events(id, Viewer::Spectator).unwrap();
            let left_game = |event: &&EngineDomainEvent| {
                matches!(event, EngineDomainEvent::PlayerLeftGame { reason, .. }
                    if reason == "CONCEDED")
            };
            assert_eq!(events.iter().filter(left_game).count(), 1);
            if left > 2 {
                assert_eq!(step.game_over, None, "{left} of {seats}");
                assert_eq!(e.concede(id, loser).unwrap_err(), ApiError::GameOver);
            } else {
                assert_eq!(step.game_over.unwrap().winners, [P1]);
            }
        }
    }
}
