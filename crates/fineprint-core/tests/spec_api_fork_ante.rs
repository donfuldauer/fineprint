// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A determinized fork keeps the public ante cards (REQ-API-004, REQ-ZONE-001).

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::ForkOptions;
use fineprint_core::fork::UnknownCardPrior;
use fineprint_core::format::preset;
use fineprint_core::view::Viewer;
use support::*;

/// CR 400.2, 407.2: every ante card stays face up for the player and for a spectator.
#[test]
fn req_api_004_fork_keeps_public_ante_cards() {
    for open in [true, false] {
        let mut e = new_engine();
        let mut format = preset("ante").unwrap();
        format.deck.min_main = 1;
        format.deck.max_copies = 100;
        format.banlist_ref = None;
        format.deck_lists_open = open;
        let mut config = cfg();
        config.format = format;
        config.decks = vec![deck(&[(ID_GREEN_2_2, 15)]), deck(&[(ID_RED_3_1, 15)])];
        let id = start(&mut *e, config, 7);
        let p1 = PlayerId::new(1);
        for _ in 0..4 {
            let options = ForkOptions {
                determinize_for: Some(p1),
                fork_salt: Some(1),
                unknown_card_prior: UnknownCardPrior {
                    lists: [(PlayerId::new(2), [(ID_RED_3_1.to_owned(), 15)].into())].into(),
                },
            };
            let fork = e.fork_match(id, options.clone()).unwrap();
            let again = e.fork_match(fork, options).unwrap();
            for viewer in [Viewer::Player(p1), Viewer::Spectator] {
                let ante = |s| e.get_player_view(s, viewer).unwrap().zones.ante;
                assert_eq!(ante(id).len(), 2);
                assert_eq!(ante(id), ante(fork));
                assert_eq!(ante(id), ante(again));
            }
            step(&mut *e, id);
        }
    }
}
