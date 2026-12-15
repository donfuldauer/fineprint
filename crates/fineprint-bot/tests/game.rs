// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-TEST-001 item 5. Only public API calls, only synthetic definitions.
use fineprint_bot::{PlayError, RandomLegal};
use fineprint_core::{
    api::{
        ApiError, GameOverReason, IRulesEngine, MatchConfig, MatchSessionId, PlayerAction,
        RulesEngine, UNSUPPORTED,
    },
    choice::ChoiceResponse,
    events::GameEvent,
    format::{DeckEntry, DeckSubmission, FormatConfig, preset},
};
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use std::collections::{BTreeMap, BTreeSet};

fn setup(seed: u64) -> (RulesEngine, MatchSessionId) {
    let mut format = preset("standard").unwrap();
    format.banlist_ref = None;
    format.deck.min_main = 2;
    format.starting_hand_size = 2;
    let cards = [
        include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json").as_slice(),
        include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_blue_1_3.json").as_slice(),
    ]
    .map(|b| CardDefinitionDSL::from_json(b).unwrap());
    start(seed, format, cards, 1)
}

fn battle(seed: u64) -> (RulesEngine, MatchSessionId) {
    let mut format = preset("standard").unwrap();
    format.banlist_ref = None;
    format.deck.min_main = 8;
    format.starting_hand_size = 5;
    format.starting_life = 2;
    let land = CardDefinitionDSL::from_json(include_bytes!(
        "../../../tests/fixtures/cards/lands/mana_land_green.json"
    ))
    .unwrap();
    let mut creature = CardDefinitionDSL::from_json(include_bytes!(
        "../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"
    ))
    .unwrap();
    creature.faces[0].mana_cost = Some(ManaCostDSL::parse("{G}").unwrap());
    start(seed, format, [land, creature.seal().unwrap()], 4)
}

fn start(
    seed: u64,
    format: FormatConfig,
    cards: [CardDefinitionDSL; 2],
    count: u32,
) -> (RulesEngine, MatchSessionId) {
    let mut engine = RulesEngine::new();
    let deck = DeckSubmission {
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

/// REQ-TEST-001: both seats must do more than pass. Count only accepted actions
/// across the seed corpus, since an individual game can end before the second attack.
#[test]
fn both_seats_cast_and_attack() {
    let mut accepted = BTreeMap::new();
    let mut damage = false;
    for seed in 0..6 {
        let (mut engine, id) = battle(seed);
        let mut bot = RandomLegal::new(!seed);
        let mut result = None;
        for _ in 0..512 {
            let pending = engine.get_pending_choice(id).unwrap().unwrap();
            let response = bot
                .answer(&pending)
                .unwrap_or_else(|| panic!("seed {seed}: {pending:?}"));
            let kind = match &response {
                ChoiceResponse::PlayLand { .. }
                | ChoiceResponse::InitiateCast { .. }
                | ChoiceResponse::PayCosts { .. } => Some(response.wire_name()),
                ChoiceResponse::SubmitAttackers { attacks } if !attacks.is_empty() => {
                    Some(response.wire_name())
                }
                _ => None,
            };
            let action = PlayerAction::Respond {
                request_id: pending.request_id,
                response,
            };
            let step = match engine.submit_action(id, pending.chooser, action) {
                Ok(step) => step,
                Err(ApiError::IllegalResponse(reason)) if !reason.starts_with(UNSUPPORTED) => {
                    continue;
                }
                Err(e) => panic!("seed {seed}, {:?}: {e:?}", pending.choice_type),
            };
            if let Some(kind) = kind {
                accepted
                    .entry(kind)
                    .or_insert_with(BTreeSet::new)
                    .insert(pending.chooser);
            }
            damage |= step.events.iter().any(|event| {
                matches!(
                    event.instance.event(),
                    GameEvent::Damage {
                        combat: true,
                        amount: 2,
                        ..
                    }
                )
            });
            if step.game_over.is_some() {
                result = step.game_over;
                break;
            }
        }
        assert_eq!(
            result.map(|over| over.reason),
            Some(GameOverReason::StateBasedAction),
            "seed {seed}"
        );
    }
    for kind in [
        "PLAY_LAND",
        "INITIATE_CAST",
        "PAY_COSTS",
        "SUBMIT_ATTACKERS",
    ] {
        assert_eq!(
            accepted.get(kind).map(BTreeSet::len),
            Some(2),
            "{kind}: {accepted:?}"
        );
    }
    assert!(damage, "no combat damage");
}

/// REQ-TEST-001: the unattended driver completes the same gameplay scenario.
#[test]
fn bot_drives_battles_to_completion() {
    for seed in 6..8 {
        let (mut engine, id) = battle(seed);
        let over = RandomLegal::new(!seed)
            .play(&mut engine, id, 512)
            .unwrap_or_else(|e| panic!("seed {seed}: {e:?}"));
        assert_eq!(over.reason, GameOverReason::StateBasedAction, "seed {seed}");
        assert_eq!(over.winners.len(), 1);
    }
}
