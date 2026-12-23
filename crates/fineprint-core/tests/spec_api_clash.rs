// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Which opponent clashes in a multiplayer match (REQ-DSL-014, CR 701.30).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::IRulesEngine;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use hand::*;
use serde_json::{Value, json};

const P3: PlayerId = PlayerId::new(3);

fn table(params: Value) -> Table {
    let clash = sorcery(
        "test.clash",
        Value::Null,
        json!([{"op": "NATIVE_EFFECT", "id": "native.action.clash", "version": 1,
            "params": params}]),
        &[],
    );
    Table::new(&[(clash, 30)], 3, 23)
}

/// The players who decided where their revealed card goes, in order.
fn clashed(t: &Table) -> Vec<PlayerId> {
    t.asked
        .iter()
        .filter(|(_, cr, _)| cr == "CR 701.30a")
        .map(|(p, ..)| *p)
        .collect()
}

/// REQ-DSL-014, CR 701.30b. The clashing player chooses among the opponents, also when the
/// card names a group of them.
#[test]
fn clashing_player_chooses_the_opponent() {
    for params in [json!({}), json!({"opponent": {"ref": "EACH_OPPONENT"}})] {
        let mut t = table(params);
        t.begin("test.clash", None);
        while matches!(t.request().payload, ChoicePayload::PriorityAction { .. }) {
            t.step();
        }
        let q = t.request();
        assert_eq!(q.chooser, P1);
        assert_eq!(q.reason.cr, "CR 701.30b");
        assert_eq!(
            q.payload,
            ChoicePayload::ChoosePlayer {
                players: vec![P2, P3]
            }
        );
        t.answer(ChoiceResponse::SubmitPlayer { player: P3 });
        while !matches!(t.request().payload, ChoicePayload::PriorityAction { .. }) {
            t.step();
        }
        assert_eq!(clashed(&t), [P1, P3]);
    }
}

/// REQ-DSL-014, CR 701.30b, 800.4a. A player who left the game cannot clash. The only
/// opponent left clashes without a question.
#[test]
fn departed_opponent_does_not_clash() {
    let mut t = table(json!({}));
    t.engine.concede(t.session, P2).unwrap();
    t.act("test.clash", None);
    assert!(t.asked.iter().all(|(_, cr, _)| cr != "CR 701.30b"));
    assert_eq!(clashed(&t), [P1, P3]);
}
