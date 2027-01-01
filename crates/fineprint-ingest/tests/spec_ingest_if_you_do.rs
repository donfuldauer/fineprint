// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-005, REQ-DSL-010 (CR 118.3, 118.12, 608.2d): "You may [do X]. If you do, [Y]" from
//! rules text to a live match. An impossible X can't be chosen, so Y doesn't happen.

use fineprint_base::ids::PlayerId;
use fineprint_core::{
    api::{IRulesEngine, MatchConfig, PlayerAction, RulesEngine},
    choice::{ChoicePayload, ChoiceResponse},
    format::{DeckEntry, DeckSubmission, preset},
    view::Viewer,
};
use fineprint_dsl::{
    card::{CardDefinitionDSL, SupportStatus},
    vocab::RulesVocabulary,
};
use fineprint_ingest::{
    grammar::Grammar,
    import::normalize::normalize_card,
    status::{Overrides, build},
    tokenize::TokenizerConfig,
};
use serde_json::json;
use std::collections::BTreeMap;

const ID: &str = "00000000-0000-0000-0000-000000000001";
const FIRST: PlayerId = PlayerId::new(1);

fn sorcery(text: &str) -> CardDefinitionDSL {
    let raw = json!({"oracle_id":ID,"name":"Synthetic Offer","layout":"normal",
        "type_line":"Sorcery","mana_cost":"{0}","oracle_text":text});
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let records = [normalize_card(&raw).unwrap()];
    let mut out = build(&records, &grammar, &Overrides::default(), &BTreeMap::new()).unwrap();
    out.definitions.remove(ID).unwrap()
}

/// Casts one copy and answers yes to any offer. Returns whether the option was offered and the
/// change in hand size from the resolution.
fn cast(text: &str) -> (bool, i64) {
    let spell = sorcery(text);
    assert_eq!(spell.support_status, SupportStatus::AutoParsed, "{text}");
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(vec![spell]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut format = preset("core-duel").unwrap();
    format.format_id = "test.tiny".into();
    format.deck.min_main = 12;
    format.deck.max_main = Some(12);
    format.deck.max_copies = 12;
    format.deck.max_sideboard = 0;
    format.banlist_ref = None;
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: vec![],
        main: vec![DeckEntry {
            card_def_id: ID.into(),
            count: 12,
        }],
        sideboard: vec![],
    };
    let config = MatchConfig {
        format,
        decks: vec![deck.clone(), deck],
        starting_player: Some(FIRST),
    };
    let s = e.create_match(config, 7).unwrap();
    let (mut before, mut offered) = (None, false);
    for _ in 0..200 {
        let req = e.get_pending_choice(s).unwrap().unwrap();
        let view = e.get_player_view(s, Viewer::Player(FIRST)).unwrap();
        let hand = i64::try_from(view.zones.hands["PLAYER_1"].len()).unwrap();
        let mut response = req.default_on_timeout.clone();
        match &req.payload {
            ChoicePayload::PriorityAction { actions, .. } => {
                response = ChoiceResponse::PassPriority;
                if let Some(before) = before {
                    if view.zones.stack.is_empty() {
                        return (offered, hand - before);
                    }
                } else if let Some(a) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                {
                    before = Some(hand - 1);
                    response = a.clone();
                }
            }
            ChoicePayload::MulliganDecision { .. } => {
                response = ChoiceResponse::KeepHand { bottom: vec![] };
            }
            _ if before.is_some() && req.validate(&ChoiceResponse::Yes).is_ok() => {
                offered = true;
                response = ChoiceResponse::Yes;
            }
            _ => {}
        }
        let action = PlayerAction::Respond {
            request_id: req.request_id,
            response,
        };
        e.submit_action(s, req.chooser, action).unwrap();
    }
    panic!("the spell never resolved");
}

#[test]
fn req_dsl_010_a_possible_action_is_offered_and_rewarded() {
    let text = "You may lose 1 life. If you do, draw a card.";
    assert_eq!(cast(text), (true, 1));
}

/// CR 118.3: the spell has no such counter, so its controller can't choose to remove one.
#[test]
fn req_dsl_010_an_impossible_counter_removal_is_not_offered() {
    let text = "You may remove a +1/+1 counter from Synthetic Offer. If you do, draw a card.";
    assert_eq!(cast(text), (false, 0));
}

/// The number of counters to remove, X included, is what the source must have.
#[test]
fn req_ing_005_the_offer_requires_every_counter() {
    for (n, count) in [("two", json!({"LITERAL":2})), ("x", json!("X"))] {
        let d = sorcery(&format!(
            "You may remove {n} charge counters from Synthetic Offer. If you do, draw a card."
        ));
        let ability = serde_json::to_value(&d.faces[0].abilities[0]).unwrap();
        let offer = &ability["effect"][0];
        // A payment is offered only to a player who can make it in full (CR 118.3).
        assert_eq!(offer["op"], "UNLESS");
        assert_eq!(
            offer["cost"],
            json!([{"cost":"REMOVE_COUNTERS","from":{"ref":"SELF"},"kind":"charge","amount":count}])
        );
        assert_eq!(offer["ifPaid"][0]["op"], "DRAW");
        assert_eq!(offer["body"], json!([]));
    }
}

/// No condition says whether a whole group can be acted on: the line stays residue.
#[test]
fn req_ing_005_group_actions_that_may_be_impossible_stay_residue() {
    for action in [
        "remove a +1/+1 counter from each creature you control",
        "put a +1/+1 counter on each creature you control",
        "destroy all artifacts",
        "exile each land you control",
    ] {
        let d = sorcery(&format!("You may {action}. If you do, draw a card."));
        assert_eq!(d.support_status, SupportStatus::Partial, "{action}");
        assert!(d.faces[0].abilities.is_empty(), "{action}");
    }
}
