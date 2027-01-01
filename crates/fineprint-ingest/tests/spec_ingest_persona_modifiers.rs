// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-002, SRS §4.1 (CR 313.6, 313.7, 902.4, 902.5): a persona's hand and life modifiers
//! are imported and reach the live match.

use fineprint_core::{
    api::{IRulesEngine, MatchConfig, RulesEngine},
    format::{DeckEntry, DeckSubmission, preset},
    view::Viewer,
};
use fineprint_dsl::{
    card::{CardDefinitionDSL, SupportStatus},
    vocab::RulesVocabulary,
};
use fineprint_ingest::{
    grammar::Grammar,
    import::normalize::{RejectReason, normalize_card},
    status::{Overrides, build},
    tokenize::TokenizerConfig,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const PERSONA: &str = "00000000-0000-0000-0000-000000000001";
const FILLER: &str = "00000000-0000-0000-0000-000000000002";

fn persona(modifiers: &[(&str, Value)]) -> Value {
    let mut card = json!({"oracle_id":PERSONA,"name":"Synthetic Role","layout":"vanguard",
        "type_line":"Vanguard","mana_cost":"","oracle_text":"Creatures you control get +1/+1."});
    for (field, value) in modifiers {
        card[*field] = value.clone();
    }
    card
}

fn filler() -> Value {
    json!({"oracle_id":FILLER,"name":"Synthetic Sample","layout":"normal",
        "type_line":"Creature","mana_cost":"{2}","power":"2","toughness":"2","oracle_text":""})
}

fn definitions(cards: &[Value]) -> BTreeMap<String, CardDefinitionDSL> {
    let records: Vec<_> = cards.iter().map(|c| normalize_card(c).unwrap()).collect();
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    build(&records, &grammar, &Overrides::default(), &BTreeMap::new())
        .unwrap()
        .definitions
}

#[test]
fn req_ing_002_imported_modifiers_apply_in_a_match() {
    let card = persona(&[
        ("hand_modifier", json!("+1")),
        ("life_modifier", json!("-3")),
    ]);
    let definitions = definitions(&[card, filler()]);
    assert_eq!(
        definitions[PERSONA].support_status,
        SupportStatus::AutoParsed
    );
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(definitions.into_values().collect());
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut format = preset("persona").unwrap();
    format.deck.min_main = 15;
    format.deck.max_copies = 30;
    let entry = |id: &str, count| DeckEntry {
        card_def_id: id.into(),
        count,
    };
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: vec![],
        main: vec![entry(FILLER, 15)],
        sideboard: vec![entry(PERSONA, 1)],
    };
    let config = MatchConfig {
        format,
        decks: vec![deck.clone(), deck],
        starting_player: None,
    };
    let id = engine.create_match(config, 1).unwrap();
    let view = engine.get_player_view(id, Viewer::Spectator).unwrap();
    assert_eq!(view.players.len(), 2);
    for seat in view.players {
        assert_eq!(
            (seat.life, seat.max_hand_size, seat.hand_count),
            (17, 8, 8),
            "starting life, maximum hand size and opening hand"
        );
    }
}

#[test]
fn req_ing_002_missing_or_non_numeric_modifiers_are_known_gaps() {
    let zero = definitions(&[persona(&[
        ("hand_modifier", json!("+0")),
        ("life_modifier", json!("0")),
    ])]);
    let face = &zero[PERSONA].faces[0];
    assert_eq!((face.hand_modifier, face.life_modifier), (Some(0), Some(0)));
    assert_eq!(zero[PERSONA].known_gaps, None);

    let partial = definitions(&[persona(&[("life_modifier", json!("*"))]), filler()]);
    assert_eq!(partial[PERSONA].support_status, SupportStatus::Partial);
    assert_eq!(
        partial[PERSONA].known_gaps.as_deref().unwrap(),
        ["face 0: missing hand modifier", "face 0: life modifier *"]
    );
    // Only a persona has the modifiers; other layouts report no gap.
    assert_eq!(partial[FILLER].known_gaps, None);
}

#[test]
fn req_ing_002_normalized_record_carries_modifiers_only_when_present() {
    let face = |card: &Value| normalize_card(card).unwrap().to_json_value()["faces"][0].clone();
    let with = face(&persona(&[
        ("hand_modifier", json!("+1")),
        ("life_modifier", json!("-3")),
    ]));
    assert_eq!(with["handModifier"], "+1");
    assert_eq!(with["lifeModifier"], "-3");
    let without = face(&filler());
    assert!(without.get("handModifier").is_none());
    assert!(without.get("lifeModifier").is_none());
    assert_eq!(
        normalize_card(&persona(&[("hand_modifier", json!(1))])),
        Err(RejectReason::FieldType("hand_modifier"))
    );
}
