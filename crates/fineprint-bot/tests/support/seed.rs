// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared REQ-TEST-001 match setup for ordinary tests and the full release sweep.
use fineprint_bot::RandomLegal;
use fineprint_core::{
    api::{GameOverReason, IRulesEngine, MatchConfig, MatchSessionId, RulesEngine},
    format::{DeckEntry, DeckSubmission, FormatConfig, preset},
};
use fineprint_dsl::card::CardDefinitionDSL;

pub(super) fn setup(seed: u64) -> (RulesEngine, MatchSessionId) {
    let mut format = preset("core-duel").unwrap();
    format.banlist_ref = None;
    format.deck.min_main = 2;
    format.starting_hand_size = 2;
    let cards = [
        include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json")
            .as_slice(),
        include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_blue_1_3.json")
            .as_slice(),
    ]
    .map(|b| CardDefinitionDSL::from_json(b).unwrap());
    start(seed, format, cards, 1)
}

pub(super) fn start(
    seed: u64,
    format: FormatConfig,
    cards: [CardDefinitionDSL; 2],
    count: u32,
) -> (RulesEngine, MatchSessionId) {
    let mut engine = RulesEngine::new();
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: cards
            .iter()
            .map(|card| DeckEntry {
                card_def_id: card.card_def_id.clone(),
                count,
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

pub(super) fn play(seed: u64) -> Vec<u8> {
    let (mut engine, id) = setup(seed);
    let over = RandomLegal::new(!seed)
        .play(&mut engine, id, 512)
        .unwrap_or_else(|e| panic!("game seed {seed}, bot seed {}: {e:?}", !seed));
    assert_eq!(over.reason, GameOverReason::StateBasedAction, "seed {seed}");
    assert_eq!(over.winners.len(), 1, "seed {seed}");
    engine
        .serialize_state(id)
        .unwrap_or_else(|e| panic!("seed {seed}: {e:?}"))
}
