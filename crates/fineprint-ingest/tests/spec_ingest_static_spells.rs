// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Static abilities about spells, from synthetic rules text to a live match
//! (REQ-ING-006, REQ-DSL-008, REQ-DSL-013; CR 601.2f, 601.3b).

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchConfig, MatchSessionId, PlayerAction, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::format::{DeckEntry, DeckSubmission, preset};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use fineprint_dsl::vocab::RulesVocabulary;
use fineprint_ingest::grammar::Grammar;
use fineprint_ingest::import::normalize::normalize_card;
use fineprint_ingest::status::build;
use fineprint_ingest::tokenize::TokenizerConfig;
use serde_json::json;

const FIRST: PlayerId = PlayerId::new(1);
const SECOND: PlayerId = PlayerId::new(2);

fn card(n: u32, ty: &str, cost: &str, text: &str) -> CardDefinitionDSL {
    let id = format!("00000000-0000-0000-0000-{n:012}");
    let mut raw = json!({"oracle_id":id,"name":format!("Synthetic {n}"),"layout":"normal",
        "type_line":ty,"mana_cost":cost,"oracle_text":text});
    if ty == "Creature" {
        raw["power"] = json!("1");
        raw["toughness"] = json!("1");
    }
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let out = build(
        &[normalize_card(&raw).unwrap()],
        &grammar,
        &Default::default(),
        &Default::default(),
    )
    .unwrap();
    let def = out.definitions[&id].clone();
    assert_eq!(def.support_status, SupportStatus::AutoParsed, "{text}");
    def
}

fn start(e: &mut RulesEngine, cards: &[&CardDefinitionDSL]) -> MatchSessionId {
    let report = e.register_card_definitions(cards.iter().map(|d| (*d).clone()).collect());
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut f = preset("core-duel").unwrap();
    f.format_id = "test.tiny".into();
    f.starting_hand_size = 7;
    f.deck.min_main = 12;
    f.deck.max_main = Some(12);
    f.deck.max_copies = 12;
    f.deck.max_sideboard = 0;
    f.banlist_ref = None;
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: vec![],
        main: cards
            .iter()
            .map(|d| DeckEntry {
                card_def_id: d.card_def_id.clone(),
                count: 12 / cards.len() as u32,
            })
            .collect(),
        sideboard: vec![],
    };
    e.create_match(
        MatchConfig {
            format: f,
            decks: vec![deck.clone(), deck],
            starting_player: Some(FIRST),
        },
        7,
    )
    .unwrap()
}

/// The number in a view's object handle.
fn digits(handle: &serde_json::Value) -> String {
    let text = handle.to_string();
    text.chars().filter(char::is_ascii_digit).collect()
}

#[derive(Debug, Default, PartialEq)]
struct Offers {
    /// The first player could cast (and did cast) the other card in their own main phase.
    main: bool,
    /// The first player could cast it during the second player's turn.
    flash: bool,
    /// The second player could cast it during their own turn.
    opponent: bool,
}

/// The first player puts one enchantment with `text` onto the battlefield; nobody has mana.
fn offers(text: &str, ty: &str, cost: &str) -> Offers {
    let source = card(2, "Enchantment", "{0}", text);
    let other = card(3, ty, cost, "");
    let mut e = RulesEngine::new();
    let s = start(&mut e, &[&source, &other]);
    let (mut cast, mut seen) = (false, Offers::default());
    for _ in 0..400 {
        let req = e.get_pending_choice(s).unwrap().unwrap();
        let view = json!(e.get_player_view(s, Viewer::Player(req.chooser)).unwrap());
        let turn = view["turnInfo"]["turnNumber"].as_u64().unwrap();
        let hand = &view["zones"]["hands"][format!("PLAYER_{}", req.chooser.get())];
        let mut answer = req.default_on_timeout.clone();
        if let ChoicePayload::PriorityAction { actions, .. } = &req.payload {
            if turn > 2 {
                assert!(cast, "the enchantment was never cast");
                return seen;
            }
            answer = ChoiceResponse::PassPriority;
            let find = |def: &CardDefinitionDSL| {
                actions.iter().find(|a| {
                    let ChoiceResponse::InitiateCast { object, .. } = a else {
                        return false;
                    };
                    hand.as_array().unwrap().iter().any(|c| {
                        c["cardDefId"] == json!(def.card_def_id)
                            && digits(&c["objectId"]) == object.get().to_string()
                    })
                })
            };
            let resolved = !view["zones"]["battlefield"].as_array().unwrap().is_empty();
            if !cast {
                if let Some(a) = find(&source) {
                    cast = true;
                    answer = a.clone();
                }
            } else if let Some(a) = find(&other).filter(|_| resolved) {
                if req.chooser == SECOND {
                    seen.opponent |= turn == 2;
                } else if turn == 2 {
                    seen.flash = true;
                } else if !seen.main {
                    // The offered spell is really payable.
                    seen.main = true;
                    answer = a.clone();
                }
            }
        } else if let ChoicePayload::MulliganDecision { .. } = &req.payload {
            answer = ChoiceResponse::KeepHand { bottom: vec![] };
        }
        let response = PlayerAction::Respond {
            request_id: req.request_id,
            response: answer,
        };
        e.submit_action(s, req.chooser, response).unwrap();
    }
    panic!("turn 3 not reached");
}

/// REQ-ING-006, REQ-DSL-008, CR 601.2f: a parsed cost reduction applies to the spells it names.
#[test]
fn req_dsl_008_parsed_reductions_apply_to_the_named_spells() {
    for (class, ty, reduced) in [
        ("Spells", "Creature", true),
        ("Creature spells", "Creature", true),
        ("Permanent spells", "Creature", true),
        ("Artifact spells", "Artifact", true),
        ("Artifact spells", "Creature", false),
        ("Permanent spells", "Sorcery", false),
    ] {
        let text = format!("{class} you cast cost {{1}} less to cast.");
        let seen = offers(&text, ty, "{1}");
        assert_eq!(seen.main, reduced, "{text} / {ty}");
        assert!(!seen.opponent, "{text}: only \"you\"");
    }
}

/// REQ-DSL-008, CR 601.2f: without "you cast" the change applies to every player's spells, and
/// a parsed increase applies as well.
#[test]
fn req_dsl_008_parsed_cost_changes_reach_every_player() {
    let less = offers("Creature spells cost {1} less to cast.", "Creature", "{1}");
    assert!(less.main && less.opponent, "{less:?}");
    let more = offers("Creature spells cost {1} more to cast.", "Creature", "{0}");
    assert!(!more.main && !more.opponent, "{more:?}");
    let other = offers("Artifact spells cost {1} more to cast.", "Creature", "{0}");
    assert!(other.main && other.opponent, "{other:?}");
    let yours = offers(
        "Creature spells you cast cost {1} more to cast.",
        "Creature",
        "{0}",
    );
    assert!(!yours.main && yours.opponent, "{yours:?}");
}

/// REQ-DSL-013, CR 601.3b: a flash grant covers only spells with the stated qualities.
#[test]
fn req_dsl_013_flash_grant_is_limited_to_the_named_spells() {
    for (class, ty, granted) in [
        ("spells", "Creature", true),
        ("creature spells", "Creature", true),
        ("permanent spells", "Creature", true),
        ("artifact spells", "Artifact", true),
        ("artifact spells", "Creature", false),
        ("permanent spells", "Sorcery", false),
    ] {
        let text = format!("You may cast {class} as though they had flash.");
        assert_eq!(offers(&text, ty, "{0}").flash, granted, "{text} / {ty}");
    }
}

/// REQ-DSL-008, CR 113.6b: a card's own cost change works while it is cast; one about other
/// spells does not make the card itself cheaper.
#[test]
fn req_dsl_008_own_cost_change_is_about_the_spell_itself() {
    for (text, cost, castable) in [
        ("This spell costs {1} less to cast.", "{1}", true),
        ("This spell costs {1} more to cast.", "{0}", false),
        // Nobody controls an artifact.
        (
            "As long as you control an artifact, this spell costs {1} less to cast.",
            "{1}",
            false,
        ),
        (
            "As long as you control an artifact, this spell costs {1} more to cast.",
            "{0}",
            true,
        ),
        (
            "Creature spells you cast cost {1} less to cast.",
            "{1}",
            false,
        ),
    ] {
        let spell = card(1, "Creature", cost, text);
        let mut e = RulesEngine::new();
        let s = start(&mut e, &[&spell]);
        let offered = loop {
            let req = e.get_pending_choice(s).unwrap().unwrap();
            let view = json!(e.get_player_view(s, Viewer::Player(FIRST)).unwrap());
            let mut answer = req.default_on_timeout.clone();
            if let ChoicePayload::PriorityAction { actions, .. } = &req.payload {
                let cast = |a: &ChoiceResponse| matches!(a, ChoiceResponse::InitiateCast { .. });
                if actions.iter().any(cast) {
                    break true;
                }
                if view["turnInfo"]["turnNumber"] == 2 {
                    break false;
                }
                answer = ChoiceResponse::PassPriority;
            } else if let ChoicePayload::MulliganDecision { .. } = &req.payload {
                answer = ChoiceResponse::KeepHand { bottom: vec![] };
            }
            let response = PlayerAction::Respond {
                request_id: req.request_id,
                response: answer,
            };
            e.submit_action(s, req.chooser, response).unwrap();
        };
        assert_eq!(offered, castable, "{text}");
    }
}
