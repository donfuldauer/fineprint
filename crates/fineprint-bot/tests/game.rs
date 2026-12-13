// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-TEST-001 item 5. Only public API calls, only synthetic definitions.
use fineprint_bot::{PlayError, RandomLegal};
use fineprint_core::{
    api::{ApiError, GameOverReason, IRulesEngine, MatchConfig, MatchSessionId, RulesEngine},
    format::{DeckEntry, DeckSubmission, preset},
};
use fineprint_dsl::card::CardDefinitionDSL;

fn setup(seed: u64) -> (RulesEngine, MatchSessionId) {
    let mut engine = RulesEngine::new();
    let mut format = preset("standard").unwrap();
    format.banlist_ref = None;
    format.deck.min_main = 2;
    format.starting_hand_size = 2;
    let cards = [
        include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json").as_slice(),
        include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_blue_1_3.json").as_slice(),
    ]
    .map(|b| CardDefinitionDSL::from_json(b).unwrap());
    let deck = DeckSubmission {
        main: cards
            .iter()
            .map(|card| DeckEntry {
                card_def_id: card.card_def_id.clone(),
                count: 1,
            })
            .collect(),
        sideboard: vec![],
    };
    assert!(
        engine
            .register_card_definitions(cards.into())
            .rejected
            .is_empty()
    );
    let config = MatchConfig {
        format,
        decks: vec![deck.clone(), deck],
        starting_player: None,
    };
    let session = engine
        .create_match(config, seed)
        .unwrap_or_else(|e| panic!("seed {seed}: {e:?}"));
    (engine, session)
}

fn play(seed: u64) -> Vec<u8> {
    let (mut engine, id) = setup(seed);
    let over = RandomLegal::new(!seed)
        .play(&mut engine, id, 512)
        .unwrap_or_else(|e| panic!("game seed {seed}, bot seed {}: {e:?}", !seed));
    assert_eq!(over.reason, GameOverReason::StateBasedAction, "seed {seed}");
    assert_eq!(over.winners.len(), 1);
    engine.serialize_state(id).unwrap()
}

/// REQ-TEST-001: exercise a complete game twice and reproduce the entire saved session.
#[test]
fn identical_seeds_reproduce_the_game() {
    assert_eq!(play(17), play(17));
}

/// REQ-TEST-001: bound automation and surface engine errors without swallowing them.
#[test]
fn reports_incomplete_matches() {
    let (mut e, id) = setup(0);
    let mut bot = RandomLegal::new(0);
    assert!(matches!(
        bot.play(&mut e, id, 1),
        Err(PlayError::BudgetExceeded)
    ));
    assert!(matches!(
        bot.play(&mut e, MatchSessionId(u64::MAX), 1),
        Err(PlayError::Engine(ApiError::UnknownSession))
    ));
}

/// REQ-TEST-001: FP-103 acceptance sweep. Reproduce with
/// cargo test -p fineprint-bot --test game ten_thousand -- --ignored
#[test]
#[ignore = "10,000 complete games, run explicitly for the acceptance gate"]
fn ten_thousand_seeded_games() {
    for seed in 0..10_000 {
        play(seed);
    }
}
