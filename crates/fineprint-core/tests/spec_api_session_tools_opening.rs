// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The trusted match checkpoint covers the opening hands that are still being decided
//! (REQ-NFR-006, REQ-CORE-006; CR 103.5; issue #452).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use live::*;

const FILLER: &str = "test.filler";
const KEEP: R = R::KeepHand { bottom: vec![] };

/// The first question of a match: whether player 1 keeps the opening hand.
fn opened() -> Table {
    let mut engine = RulesEngine::new();
    let filler = card(FILLER, "Artifact", &[], "{0}", json!([]));
    let report = engine.register_card_definitions(vec![filler]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = cfg();
    config.format.banlist_ref = None;
    config.format.deck.max_copies = 200;
    config.format.deck.max_main = Some(200);
    config.starting_player = Some(P1);
    config.decks = vec![deck(&[(FILLER, 60)]); 2];
    let session = start(&mut engine, config, 7);
    Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    }
}
/// The same question in a game that an effect restarted (CR 728.1).
fn restarted() -> Table {
    let mut t = staged(
        2,
        vec![button("again", json!([turn("restart_game", json!({}))]))],
    );
    open_action(&mut t, "again");
    until_fits(&mut t, &R::TakeMulligan);
    t
}

/// The first player keeps, or (`again`) takes another hand. Now the second player decides.
fn decided(mut t: Table, again: bool) -> Table {
    let first = t.request().chooser;
    t.answer(if again { R::TakeMulligan } else { KEEP });
    let q = t.request();
    assert_ne!(q.chooser, first);
    assert!(q.validate(&R::TakeMulligan).is_ok(), "{q:?}");
    t
}
/// Who answers what next, when everyone keeps.
fn rest(t: &mut Table) -> Vec<(PlayerId, String)> {
    let mut seen = vec![];
    for _ in 0..4 {
        let q = t.request();
        seen.push((q.chooser, format!("{:?}", q.choice_type)));
        t.step();
    }
    seen
}

/// REQ-NFR-006, REQ-CORE-006, CR 103.5: only the round of decisions differs, no hand has changed.
#[test]
fn req_nfr_006_a_kept_hand_and_a_mulligan() {
    let zones = |again| decided(opened(), again).view()["zones"].clone();
    assert_eq!(zones(false), zones(true), "setup: no card has moved");
    assert_covered(|again| decided(opened(), again), rest);
}

/// REQ-NFR-006, REQ-CORE-006, CR 103.5, 728.1: the same in a restarted game.
#[test]
fn req_nfr_006_a_mulligan_in_a_restarted_game() {
    assert_covered(|again| decided(restarted(), again), rest);
}
