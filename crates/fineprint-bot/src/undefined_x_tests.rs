// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The bot chooses an X that no cost announces (CR 107.3f). Synthetic definitions only.
use crate::RandomLegal;
use fineprint_core::api::{IRulesEngine, MatchConfig, RulesEngine};
use fineprint_core::format::{DeckEntry, DeckSubmission, preset};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};

const PLAIN: &str = include_str!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json");

fn card(id: &str, abilities: &str) -> CardDefinitionDSL {
    let text = PLAIN
        .replace("test.vanilla_green_2_2", id)
        .replace("{1}{G}", "{0}")
        .replace(
            "\"abilities\": []",
            &format!("\"abilities\": [{abilities}]"),
        );
    let hash = CardDefinitionDSL::from_json(text.as_bytes()).expect_err("another hash");
    let fineprint_dsl::card::CardDefinitionError::HashMismatch { computed, .. } = hash else {
        panic!("{hash:?}")
    };
    let old = "6033481311b12e0eede2e8f88e6628e396bf802579030d7b2958bedc5e328fd3";
    CardDefinitionDSL::from_json(text.replace(old, &computed).as_bytes()).expect("card")
}

/// REQ-API-002, REQ-CAST-001, REQ-CAST-002; CR 107.3f, 603.3d: games in which an X is chosen on
/// resolution, and one that has to match a target, end properly.
#[test]
fn req_api_002_bot_chooses_an_undefined_x() {
    let enters = r#""kind":"TRIGGERED","trigger":{"mode":"EVENT",
        "event":{"kind":"ENTERS","subject":{"ref":"SELF"}}}"#;
    let lose = r#""abilityId":"lose","effect":[
        {"op":"LOSE_LIFE","player":{"ref":"EACH_OPPONENT"},"amount":"X"}]"#;
    let aimed = r#""abilityId":"aimed","effect":[
        {"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}],
        "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"op":"AND",
            "conditions":[{"pred":"IS_CREATURE"},{"pred":"POWER","cmp":"EQ","value":"X"}]}}]"#;
    let [lose, aimed] = [lose, aimed].map(|a| format!("{{{enters},{a}}}"));
    let cards = [card("test.lose", &lose), card("test.aimed", &aimed)];
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: vec![],
        main: cards
            .iter()
            .map(|c| DeckEntry {
                card_def_id: c.card_def_id.clone(),
                count: 3,
            })
            .collect(),
        sideboard: vec![],
    };
    for seed in 0..6 {
        let mut engine = RulesEngine::new();
        engine.register_card_definitions(cards.to_vec());
        for c in &cards {
            let c = engine.card_definition(&c.card_def_id).expect("registered");
            assert_ne!(c.support_status, SupportStatus::Unsupported);
        }
        let mut format = preset("core-duel").expect("preset");
        format.banlist_ref = None;
        format.deck.min_main = 2;
        format.starting_hand_size = 5;
        let config = MatchConfig {
            format,
            decks: vec![deck.clone(), deck.clone()],
            starting_player: None,
        };
        let id = engine.create_match(config, seed).expect("match");
        let over = RandomLegal::new(seed).play(&mut engine, id, 512);
        assert!(over.is_ok(), "seed {seed}: {over:?}");
    }
}
