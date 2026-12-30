// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What cards in an opening hand do before the game begins (REQ-FMT-001, REQ-EVENT-002,
//! REQ-CORE-006, REQ-API-002).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use fineprint_core::format::preset;
use live::hand::support::config_with;
use live::*;

const SHRINE: &str = "test.opening_shrine";
const HERALD: &str = "test.opening_herald";
const FOLIO: &str = "test.opening_folio";

fn marker(keyword: &str, params: Value) -> Value {
    json!([{"kind": "KEYWORD", "abilityId": "open", "keyword": keyword, "params": params}])
}
/// A match of `seats` players before its first question. Player 1 starts. Every deck has nine of
/// `special` and nine free sorceries (gain 3 life), every opening hand 12 cards.
fn opening(seats: usize, special: CardDefinitionDSL) -> Table {
    let id = special.card_def_id.clone();
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![
        special,
        sorcery(FOLIO, Value::Null, json!([gain(3)]), &[]),
    ]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = if seats == 2 {
        cfg()
    } else {
        config_with(preset("multiplayer").unwrap(), vec![])
    };
    config.format.banlist_ref = None;
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.format.starting_hand_size = 12;
    config.starting_player = Some(P1);
    config.decks = vec![deck(&[(&id, 9), (FOLIO, 9)]); seats];
    let session = start(&mut engine, config, 5);
    Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    }
}
/// Plays until `player` is asked for the actions before the game: the eligible cards.
fn asked(t: &mut Table, player: PlayerId) -> Vec<ObjectId> {
    for _ in 0..40 {
        let q = t.request();
        match q.payload {
            ChoicePayload::PregameAction { eligible } if q.chooser == player => return eligible,
            ChoicePayload::PregameAction { .. } => t.answer(R::SubmitPregame { objects: vec![] }),
            ChoicePayload::PriorityAction { .. } => return vec![],
            _ => t.step(),
        }
    }
    panic!("the game does not begin");
}
/// The cards of player 2 in `zone`.
fn of_two(t: &Table, zone: &str) -> Vec<Value> {
    let zone = &t.view()["zones"][zone];
    let zone = if zone.is_object() {
        &zone["PLAYER_2"]
    } else {
        zone
    };
    zone.as_array().unwrap().clone()
}

/// REQ-FMT-001, REQ-API-002, CR 103.6a: only a player who does not start may use the permission.
/// The permanent enters with its counter, and its owner exiles a card from the hand for each.
#[test]
fn req_fmt_001_begins_with_a_counter_for_a_card() {
    let shrine = || {
        card(
            SHRINE,
            "Artifact",
            &[],
            "{9}",
            marker(
                "BEGIN_ON_BATTLEFIELD",
                json!({"counter": "fate", "exileFromHand": true, "notStarting": true}),
            ),
        )
    };
    assert_eq!(asked(&mut opening(2, shrine()), P1), [], "player 1 starts");
    let mut t = opening(2, shrine());
    let eligible = asked(&mut t, P2);
    assert!(eligible.len() >= 2, "{eligible:?}");
    let future = |t: &mut Table| {
        t.answer(R::SubmitPregame {
            objects: vec![eligible[0]],
        });
        t.advance_to(1, "MAIN");
        let field = of_two(t, "battlefield");
        let counted = field.iter().all(|o| o.to_string().contains("fate"));
        (
            field.len(),
            counted,
            of_two(t, "exile").len(),
            of_two(t, "hands").len(),
        )
    };
    let copy = t.restored();
    let seen = future(&mut t);
    assert_eq!(seen, (1, true, 1, 10));
    assert_eq!(within(&mut t, copy, future), seen, "restored");
}

/// REQ-FMT-001: without terms every player may use it, and no card is exiled.
#[test]
fn req_fmt_001_begins_without_terms() {
    let plain = card(
        SHRINE,
        "Artifact",
        &[],
        "{9}",
        marker("BEGIN_ON_BATTLEFIELD", json!({})),
    );
    let mut t = opening(2, plain);
    let eligible = asked(&mut t, P1);
    assert!(eligible.len() >= 2);
    t.answer(R::SubmitPregame {
        objects: eligible[..2].to_vec(),
    });
    t.advance_to(1, "MAIN");
    assert_eq!(t.count("battlefield", SHRINE), 2);
    assert_eq!(t.view()["zones"]["exile"], json!([]));
}

/// REQ-EVENT-002, REQ-CORE-006, CR 103.6b, 603.7: the first spell of each opponent is countered
/// if nothing is paid for it, whenever that opponent casts it. Later spells, and the spells of the
/// player who revealed the card, resolve.
#[test]
fn req_event_002_the_first_spell_of_each_opponent() {
    let that = |var: &str| json!({"ref": "BOUND", "var": var});
    let herald = json!({"kind": "TRIGGERED", "abilityId": "open.later",
        "trigger": {"mode": "EVENT", "event": {"kind": "CAST",
            "subject": {"ref": "EACH_OPPONENT"}, "bind": {"object": "$spell", "player": "$who"}}},
        "effect": [{"op": "UNLESS", "payer": that("$who"),
            "cost": [{"cost": "PAY_MANA", "mana": "{2}"}],
            "body": [{"op": "COUNTER_SPELL", "objects": that("$spell")}]}]});
    let herald = card(
        HERALD,
        "Creature",
        &[],
        "{9}",
        marker(
            "REVEAL_FROM_OPENING_HAND",
            json!({"delayed": herald, "perOpponent": true}),
        ),
    );
    let mut t = opening(3, herald);
    let eligible = asked(&mut t, P1);
    t.answer(R::SubmitPregame {
        objects: vec![eligible[0]],
    });
    t.advance_to(1, "MAIN");
    let (_, seen) = outcome(&mut t, &|t: &mut Table| {
        let mut gained = vec![];
        for turn in 1..=3 {
            t.advance_to(turn, "MAIN");
            for _ in 0..2 {
                let seat = usize::try_from(turn).unwrap();
                let before = t.life(seat);
                open_action(t, FOLIO);
                settle(t);
                gained.push(t.life(seat) - before);
            }
        }
        gained
    });
    assert_eq!(seen, [3, 3, 0, 3, 0, 3]);
}

/// REQ-ING-008, R11: terms that the engine does not carry out are refused.
#[test]
fn req_ing_008_unknown_opening_terms_are_reported() {
    for (keyword, params) in [
        ("BEGIN_ON_BATTLEFIELD", json!({"tapped": true})),
        ("BEGIN_ON_BATTLEFIELD", json!({"counter": 2})),
        ("REVEAL_FROM_OPENING_HAND", json!({"perOpponent": true})),
    ] {
        let mut engine = RulesEngine::new();
        let odd = card(SHRINE, "Artifact", &[], "{1}", marker(keyword, params));
        let report = engine.register_card_definitions(vec![odd]);
        let faults: Vec<_> = engine
            .get_card_support_report()
            .into_iter()
            .flat_map(|r| r.faults)
            .collect();
        assert!(
            !report.rejected.is_empty() || !faults.is_empty(),
            "{keyword}"
        );
    }
}
