// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Several cards drawn while the top card of the library is revealed or may be looked at
//! (REQ-ZONE-001, REQ-CORE-004, REQ-NET-001; CR 121.2, 401.5; #389). Black-box, synthetic cards.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_core::api::{ForkOptions, IRulesEngine, UnknownCardPrior};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::json;
use std::collections::BTreeMap;
use support::*;

const LOOK: &str = "test.look_law";
const REVEAL: &str = "test.reveal_law";
/// "If you would draw a card, you may gain 1 life instead."
const OFFER: &str = "test.offer";
const TOP: &str = "test.top_beast";
const NEXT: &str = "test.next_beast";
const LAST: &str = "test.last_beast";

fn law(id: &str, action: &str) -> CardDefinitionDSL {
    let effect = json!([{"type": "RULE", "kind": "ZONE_RULE", "action": action, "zone": "LIBRARY",
        "players": you()}]);
    card(id, "Enchantment", &[], "{0}", json!([fixed("law", effect)]))
}
fn table() -> Table {
    let offer = json!({"kind": "REPLACEMENT", "abilityId": "offer", "functionsIn": ["BATTLEFIELD"],
        "match": {"event": "DRAWN", "affected": you()}, "optional": true,
        "replaceWith": [{"op": "INSTEAD", "instructions": [gain(1)]}]});
    game(vec![
        law(LOOK, "LOOK_AT_TOP"),
        law(REVEAL, "REVEAL_TOP"),
        card(OFFER, "Enchantment", &[], "{0}", json!([offer])),
        card(TOP, "Creature", &[], "{0}", json!([])),
        card(NEXT, "Creature", &[], "{0}", json!([])),
        card(LAST, "Creature", &[], "{0}", json!([])),
        console(&[(
            "draw",
            json!([{"op": "DRAW", "player": you(), "count": lit(2)}]),
        )]),
    ])
}
/// Whether each player sees the card `id`.
fn both_see(t: &Table, id: &str) -> [bool; 2] {
    [P1, P2].map(|p| seen_by(t, Viewer::Player(p)).to_string().contains(id))
}

/// REQ-ZONE-001, REQ-CORE-004, CR 121.2, 401.5: the draws of one instruction happen one at a time,
/// and the next card is seen before it is drawn by the players who see the top card, and by nobody
/// else.
#[test]
fn req_zone_001_each_card_of_a_double_draw_is_seen_on_top() {
    for (law, seen) in [
        (None, [false, false]),
        (Some(LOOK), [true, false]),
        (Some(REVEAL), [true, true]),
    ] {
        let mut t = table();
        let c = field(&mut t, CONSOLE);
        field(&mut t, OFFER);
        for id in [LAST, NEXT, TOP] {
            on_top(&mut t, id);
        }
        if let Some(law) = law {
            field(&mut t, law);
        }
        activate(&mut t, c, "draw");
        finish(&mut t);
        let mut shown = vec![];
        while stack(&t) > 0 || !has_priority(&t) {
            let q = t.request();
            if !has_priority(&t) && stack(&t) > 0 {
                shown.push([TOP, NEXT, LAST].map(|id| both_see(&t, id)));
            }
            let answer = if has_priority(&t) {
                R::PassPriority
            } else {
                reply(&q, false)
            };
            submit(&mut t, answer);
        }
        let none = [false; 2];
        // While a question of a resolution is open, the match shows the state before it.
        assert_eq!(shown, [[seen, none, none]; 2], "{law:?}");
        assert_eq!((t.count("hands", TOP), t.count("hands", NEXT)), (1, 1));
        assert_eq!(both_see(&t, LAST), seen, "{law:?}: the new top card");
        // The second card came to the top between the draws, so whoever sees the top card knows it
        // in the hand: in every fork for them it is there, and otherwise only by chance.
        let deck: BTreeMap<_, _> = [(FILLER, 60), (TOP, 1), (NEXT, 1), (LAST, 1)]
            .map(|(id, n)| (id.to_owned(), n))
            .into();
        let mut known = |id: &str| {
            (0..8).all(|salt| {
                let options = ForkOptions {
                    determinize_for: Some(P2),
                    fork_salt: Some(salt),
                    unknown_card_prior: UnknownCardPrior {
                        lists: [(P1, deck.clone())].into(),
                    },
                };
                let fork = t.engine.fork_match(t.session, options).expect("a fork");
                let view = t.engine.get_player_view(fork, Viewer::Player(P1)).unwrap();
                json!(view)["zones"]["hands"].to_string().contains(id)
            })
        };
        assert_eq!([TOP, NEXT].map(&mut known), [seen[1]; 2], "{law:?}");
    }
}
