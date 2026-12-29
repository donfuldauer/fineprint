// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Costs whose items don't compete for objects are paid exactly as before: the state hashes after
//! payment, and the objects that were tapped and moved, are literal values from the commit before
//! the change, beede4d3 (issue #448; REQ-CORE-001, REQ-CORE-006, REQ-CAST-001; CR 601.2h). The
//! state hash alone doesn't tell which of two creatures was sacrificed; the events do. Public match
//! API only; synthetic cards only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use support::*;

/// Pays `cost` with default answers next to two of each kind of permanent, all with two charge
/// counters, and two creature cards in the graveyard. Gives the state hash and the events.
fn after(cost: &Value) -> (String, String) {
    let names = [SMALL, LARGE, RELIC, MEAL, SMALL, LARGE, RELIC, MEAL, FONT];
    let (mut g, id, ids) = Game::board_of(cost, &[], &names);
    for id in ids {
        g.set_counters(id, 2);
    }
    for _ in 0..2 {
        g.put(SMALL, ZoneId::Graveyard(P1));
    }
    g.pay(id);
    let events: Vec<_> = g.log.iter().map(|e| format!("{} {}", e.0, e.1)).collect();
    (g.state_hash(), events.join(", "))
}

/// REQ-CORE-001, REQ-CORE-006, REQ-CAST-001, REQ-DSL-007, CR 601.2h.
#[test]
fn req_core_006_costs_without_a_conflict_keep_their_state_hash() {
    let hand = json!({"zones":["HAND"]});
    let buried = json!({"zones":["GRAVEYARD"]});
    let (one, large) = (sacrifice(&creatures(), 1), sacrifice(&big(), 1));
    let pins = [
        (
            "one sacrifice",
            json!([one]),
            "0xf44288acd594c605056a8439ffe8120125e46dfc459b65b5b7d99c712e600d9e",
            "move 20",
        ),
        (
            "two of three",
            json!([sacrifice(&creatures(), 2)]),
            "0xf44288acd594c605056a8439ffe8120125e46dfc459b65b5b7d99c712e600d9e",
            "move 20, move 21",
        ),
        (
            "two kinds",
            json!([one, sacrifice(&artifacts(), 1)]),
            "0xf44288acd594c605056a8439ffe8120125e46dfc459b65b5b7d99c712e600d9e",
            "move 20, move 22",
        ),
        (
            "lowest ids pay both",
            json!([one, large]),
            "0xf44288acd594c605056a8439ffe8120125e46dfc459b65b5b7d99c712e600d9e",
            "move 20, move 21",
        ),
        (
            "nested",
            json!([one, composite(&json!([large, give_back(&artifacts())]))]),
            "0xf44288acd594c605056a8439ffe8120125e46dfc459b65b5b7d99c712e600d9e",
            "move 20, move 21, move 22",
        ),
        (
            "two taps",
            json!([tap_objects(&creatures(), 1), tap_objects(&artifacts(), 2)]),
            "0xf44288acd594c605056a8439ffe8120125e46dfc459b65b5b7d99c712e600d9e",
            "tap 20, tap 22, tap 23",
        ),
        (
            "tap, then sacrifice",
            json!([tap_objects(&creatures(), 1), one]),
            "0xf44288acd594c605056a8439ffe8120125e46dfc459b65b5b7d99c712e600d9e",
            "tap 20, move 20",
        ),
        (
            "own symbol and a sacrifice",
            json!([tap(), one]),
            "0xf44288acd594c605056a8439ffe8120125e46dfc459b65b5b7d99c712e600d9e",
            "tap 19, move 20",
        ),
        (
            "discards",
            json!([discard(&hand, 1), discard(&hand, 1)]),
            "0xf44288acd594c605056a8439ffe8120125e46dfc459b65b5b7d99c712e600d9e",
            "move 13, move 14",
        ),
        (
            "graveyard",
            json!([exile("GRAVEYARD", &buried, 1), one]),
            "0xf44288acd594c605056a8439ffe8120125e46dfc459b65b5b7d99c712e600d9e",
            "move 29, move 20",
        ),
        (
            "counters",
            json!([remove(&artifacts(), 1), remove(&creatures(), 2)]),
            "0xe076d4f71d9043e0b78aa48bd4ecc9c795d38ddecd2b642e1a8aaf51bbed991e",
            "",
        ),
        (
            "mana and a sacrifice",
            json!([pay_mana(), one]),
            "0x57f3ca2bfddcb617782c53db98218656dec07350f095c02e413520700cf39c32",
            "tap 28, move 20",
        ),
    ];
    for (name, cost, hash, events) in pins {
        let wanted = (hash.to_owned(), events.to_owned());
        assert_eq!(after(&cost), wanted, "{name}");
    }
}
