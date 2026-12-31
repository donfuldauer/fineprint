// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LOOP-001, REQ-API-002. A timeout around a shortcut takes no action for the player
//! (CR 733.2b), and a player who shortened a shortcut still has to choose differently after an
//! action that was reversed (CR 733.2c, 734.1).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;
use fineprint_core::zones::{Position, ZoneId};
use live::hand::support::{ID_LAND_GREEN, LAND_GREEN, def};
use live::*;

fn spell(cost: &str) -> CardDefinitionDSL {
    let run = json!([{"kind": "SPELL", "abilityId": "run", "effect": [gain(1)]}]);
    card("test.spell", "Instant", &[], cost, run)
}

fn propose(t: &mut Table) {
    let steps = [P1, P2].map(|p| (p, R::PassPriority)).to_vec();
    t.engine.propose_shortcut(t.session, P1, steps).unwrap();
    assert!(matches!(
        t.request().payload,
        ChoicePayload::ShortcutResponse { .. }
    ));
}

/// P2 shortened the shortcut at the own pass, holds a spell and has a land to pay for it.
fn shortened() -> Table {
    let mut t = Table::new(&[(spell("{G}"), 9), (def(LAND_GREEN), 9)], 2, 8);
    t.sandbox(SandboxCommand::SpawnCard {
        card_def_id: ID_LAND_GREEN.into(),
        zone: ZoneId::Battlefield,
        position: Position::Top,
        owner: P2,
        controller: P2,
        face_down: false,
    });
    propose(&mut t);
    t.answer(R::Shorten { at_index: 1 });
    t
}
fn may_pass(t: &Table) -> bool {
    let q = t.request();
    assert_eq!(q.chooser, P2);
    assert!(has_priority(t));
    q.validate(&R::PassPriority).is_ok()
}

#[test]
fn timeouts_around_a_shortcut_cast_nothing() {
    let mut t = Table::new(&[(spell("{0}"), 9)], 2, 5);
    let hand = t.seen_in_hand(P2, P2, "test.spell");
    propose(&mut t);
    assert_eq!(t.request().default_on_timeout, R::Accept);
    for _ in 0..2 {
        if t.request().chooser == P2 {
            t.engine.submit_timeout(t.session, P2).unwrap();
        }
    }
    assert_eq!(t.stack_len(), 0);
    assert_eq!(t.seen_in_hand(P2, P2, "test.spell"), hand);
}

/// A proposed action of the absent player is left out, and the next timeout passes.
#[test]
fn a_timeout_shortens_at_the_first_own_action() {
    let mut t = Table::new(&[(spell("{0}"), 9)], 2, 5);
    let hand = t.seen_in_hand(P2, P2, "test.spell");
    // What P2 could do is public only to P2: take it from a copy on which P2 has priority.
    let copy = t.restored();
    let action = within(&mut t, copy, |t| {
        t.answer(R::PassPriority);
        let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
            panic!("priority")
        };
        actions[0].clone()
    });
    let steps = vec![(P1, R::PassPriority), (P2, action), (P2, R::PassPriority)];
    t.engine.propose_shortcut(t.session, P1, steps).unwrap();
    assert_eq!(t.request().default_on_timeout, R::Shorten { at_index: 1 });
    t.engine.submit_timeout(t.session, P2).unwrap();
    let q = t.request();
    assert_eq!((q.chooser, q.default_on_timeout), (P2, R::PassPriority));
    assert_eq!(t.seen_in_hand(P2, P2, "test.spell"), hand);
}

#[test]
fn a_cancelled_cast_keeps_the_excluded_pass() {
    let mut t = shortened();
    assert!(!may_pass(&t));
    open_action(&mut t, "test.spell");
    // Also in a save and a fork of the open action.
    let copies = [t.session, t.restored(), plain_fork(&mut t)];
    for session in copies {
        within(&mut t, session, |t| {
            t.answer(R::CancelAndRollback);
            assert!(!may_pass(t));
            // A second attempt changes nothing.
            open_action(t, "test.spell");
            t.answer(R::CancelAndRollback);
            assert!(!may_pass(t));
        });
    }
}

#[test]
fn an_action_that_is_taken_frees_the_pass() {
    let mut t = shortened();
    open_action(&mut t, "test.spell");
    let ChoicePayload::PayManaAndCosts { mana_abilities, .. } = t.request().payload else {
        panic!("payment")
    };
    for mana_abilities in [mana_abilities, vec![]] {
        t.answer(R::PayCosts {
            auto_pay: false,
            methods: vec![],
            mana_abilities,
        });
    }
    assert_eq!(t.stack_len(), 1);
    assert!(may_pass(&t));
}

/// The player shortened, and left in the middle of a cast.
#[test]
fn timeouts_pass_for_a_player_who_has_to_choose_differently() {
    let mut t = shortened();
    let hand = t.seen_in_hand(P2, P2, "test.spell");
    open_action(&mut t, "test.spell");
    t.engine.submit_timeout(t.session, P2).unwrap();
    assert!(!may_pass(&t));
    let q = t.request();
    let own = respond(&mut t.engine, t.session, P2, q.request_id, R::PassPriority);
    assert!(own.is_err(), "the player can't");
    t.engine.submit_timeout(t.session, P2).unwrap();
    assert_eq!(t.stack_len(), 0);
    assert_eq!(t.seen_in_hand(P2, P2, "test.spell"), hand);
    assert!(t.request().chooser == P1 || may_pass(&t));
    // A save repeats it.
    let copy = t.restored();
    assert_eq!(checkpoint_of(&t, copy), checkpoint_of(&t, t.session));
}
