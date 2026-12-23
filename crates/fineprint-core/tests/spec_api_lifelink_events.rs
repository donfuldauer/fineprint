// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-EVENT-002, REQ-DSL-010. One source with lifelink that damages several recipients at once
//! causes one life gain; several sources cause separate ones (CR 702.15b, 702.15e, 119.9).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceTarget};
use hand::*;
use serde_json::{Value, json};

/// Life gains noticed and P1's life after a lifelink creature P1 controls deals 1 damage to each
/// of `recipients`.
fn gains(recipients: Value) -> (Value, i64) {
    let source = card(
        "test.link",
        "Creature",
        &[],
        "{0}",
        json!([
            {"kind": "KEYWORD", "abilityId": "link", "keyword": "LIFELINK"},
            {"kind": "TRIGGERED", "abilityId": "gain", "trigger": {"mode": "EVENT", "event":
                {"kind": "LIFE_GAINED", "subject": {"players": "ALL_PLAYERS"}}},
             "effect": [{"op": "PUT_COUNTERS", "objects": {"ref": "SELF"}, "kind": "charge",
                "count": {"LITERAL": 1}}]},
            {"kind": "TRIGGERED", "abilityId": "enter", "trigger": {"mode": "EVENT", "event":
                {"kind": "ENTERS", "subject": {"ref": "SELF"}}},
             "effect": [{"op": "DEAL_DAMAGE", "source": {"ref": "SELF"}, "recipients": recipients,
                "amount": {"LITERAL": 1}}]}
        ]),
    );
    let mut t = Table::new(&[(source, 1)], 2, 0);
    t.act("test.link", None);
    (
        t.objects("battlefield", "test.link")[0]["counters"]["charge"].clone(),
        t.life(1),
    )
}

#[test]
fn req_event_002_cr_702_15b_one_recipient_is_one_life_gain() {
    assert_eq!(gains(json!({"ref": "EACH_OPPONENT"})), (json!(1), 21));
}

/// 1 damage to each player: P1 is at 20 - 1 + 2.
#[test]
fn req_event_002_cr_702_15e_one_source_with_two_recipients_is_one_life_gain() {
    assert_eq!(gains(json!({"players": "ALL_PLAYERS"})), (json!(1), 21));
}

/// Two attackers deal combat damage at the same time: two life gains.
#[test]
fn req_event_002_cr_702_15e_two_sources_are_two_life_gains() {
    let attacker = json!([
        {"kind": "KEYWORD", "abilityId": "link", "keyword": "LIFELINK"},
        {"kind": "KEYWORD", "abilityId": "haste", "keyword": "HASTE"}
    ]);
    let watcher = json!([{"kind": "TRIGGERED", "abilityId": "gain", "trigger": {"mode": "EVENT",
        "event": {"kind": "LIFE_GAINED", "subject": {"players": "ALL_PLAYERS"}}},
        "effect": [{"op": "PUT_COUNTERS", "objects": {"ref": "SELF"}, "kind": "charge",
            "count": {"LITERAL": 1}}]}]);
    let mut t = Table::new(
        &[
            (card("test.link", "Creature", &[], "{0}", attacker), 2),
            (card("test.watcher", "Artifact", &[], "{0}", watcher), 1),
        ],
        2,
        0,
    );
    for name in ["test.watcher", "test.link", "test.link"] {
        t.act(name, None);
    }
    while t.view()["turnInfo"]["turnNumber"] == 1 && t.life(1) == 20 {
        let q = t.request();
        if let ChoicePayload::DeclareAttackers { attackers, .. } = &q.payload {
            let attacks = attackers
                .iter()
                .map(|a| (a.0, ChoiceTarget::Player(P2)))
                .collect();
            t.answer(ChoiceResponse::SubmitAttackers { attacks });
        } else {
            t.step();
        }
    }
    t.advance_to(1, "END");
    let counters = &t.objects("battlefield", "test.watcher")[0]["counters"];
    assert_eq!((&counters["charge"], t.life(1)), (&json!(2), 24));
}
