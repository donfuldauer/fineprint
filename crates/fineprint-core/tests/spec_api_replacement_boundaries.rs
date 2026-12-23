// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-EVENT-001, REQ-API-001. Live replacement effects (CR 614.6) apply to events that come
//! from turn-based actions, casting costs, special actions and damage results, exactly as they
//! apply to the same event proposed by an effect. Synthetic cards, public API only.
#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

const FIRST: PlayerId = PlayerId::new(1);

/// A zero-cost card named `id`. Creatures are 2/2.
fn card(id: &str, ty: &str, abilities: Value) -> CardDefinitionDSL {
    let mut card = def(GREEN_2_2);
    card.card_def_id = id.into();
    let f = &mut card.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    if ty != "Creature" {
        f.power = None;
        f.toughness = None;
        f.subtypes = vec![];
    }
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    f.abilities = serde_json::from_value(abilities).expect("abilities");
    card.seal().expect("seal")
}

fn creature(id: &str, keyword: &str, params: Value) -> CardDefinitionDSL {
    card(
        id,
        "Creature",
        json!([{"kind":"KEYWORD","abilityId":"k","keyword":keyword,"params":params}]),
    )
}

/// How a scripted game ends.
#[derive(Clone, Copy, PartialEq)]
enum Until {
    /// The script is done and a player has priority with an empty stack.
    Resolved,
    /// As `Resolved`, once the second turn has begun.
    NextTurn,
}

/// Plays the listed (card, action) pairs in order on an empty stack for the first player, who
/// draws `hand` cards at the start. Every other decision is scripted, optional ones with yes.
/// Returns the first player's final view and the largest number of cards seen in exile.
fn play(
    cards: Vec<CardDefinitionDSL>,
    hand: u32,
    script: &[(&str, &str)],
    until: Until,
) -> (Value, usize) {
    let mut engine = RulesEngine::new();
    let mut config = cfg();
    config.starting_player = Some(FIRST);
    config.format.starting_hand_size = hand;
    config.format.deck.max_copies = 30;
    config.format.deck.max_main = None;
    let list: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), 4)).collect();
    config.decks = vec![deck(&list), deck(&[(ID_GREEN_2_2, 20)])];
    let mut all = cards.clone();
    all.push(def(GREEN_2_2));
    let report = engine.register_card_definitions(all);
    assert!(report.rejected.is_empty(), "{report:?}");
    let s = start(&mut engine, config, 78);
    let (mut done, mut exiled) = (0, 0);
    for _ in 0..400 {
        let req = pending(&engine, s).expect("decision");
        let view = json!(
            engine
                .get_player_view(s, Viewer::Player(FIRST))
                .expect("view")
        );
        exiled = exiled.max(len(&view["zones"]["exile"]));
        let empty = len(&view["zones"]["stack"]) == 0;
        if done == script.len()
            && empty
            && matches!(req.payload, ChoicePayload::PriorityAction { .. })
            && (until == Until::Resolved || view["turnInfo"]["turnNumber"] == 2)
        {
            return (view, exiled);
        }
        let mut answer = scripted_answer(&req);
        if req.validate(&ChoiceResponse::Yes).is_ok() {
            answer = ChoiceResponse::Yes;
        }
        // A manifested card turns up for its mana cost (0) or its megamorph cost (1).
        if matches!(answer, ChoiceResponse::SelectModes { .. }) {
            answer = ChoiceResponse::SelectModes { modes: vec![1] };
        }
        if let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && req.chooser == FIRST
            && empty
            && let Some((name, kind)) = script.get(done)
            && let Some(action) = actions.iter().find(|a| {
                let text = format!("{a:?}");
                let id: String = text
                    .split("ObjectId(")
                    .nth(1)
                    .unwrap_or_default()
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                text.contains(kind) && (name.is_empty() || is_card(&view, &id, name))
            })
        {
            answer = action.clone();
            done += 1;
        }
        if let (
            ChoicePayload::ChooseCostsAndX {
                alternative_costs, ..
            },
            ChoiceResponse::ConfigureCosts { alternative, .. },
        ) = (&req.payload, &mut answer)
            && !alternative_costs.is_empty()
        {
            *alternative = Some(0);
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("{req:?}: {e:?}"));
    }
    panic!("script stopped at step {done}: {:?}", pending(&engine, s));
}

fn len(v: &Value) -> usize {
    v.as_array().expect("list").len()
}

/// Whether the object `id` is visible in `v` as the card `name`.
fn is_card(v: &Value, id: &str, name: &str) -> bool {
    match v {
        Value::Object(m) => {
            let digits: String = m
                .get("objectId")
                .map(Value::to_string)
                .unwrap_or_default()
                .chars()
                .filter(char::is_ascii_digit)
                .collect();
            digits == id && m.get("cardDefId").is_some_and(|c| c == name)
                || m.values().any(|v| is_card(v, id, name))
        }
        Value::Array(a) => a.iter().any(|v| is_card(v, id, name)),
        _ => false,
    }
}

fn spell(id: &str, effect: Value) -> CardDefinitionDSL {
    card(
        id,
        "Sorcery",
        json!([{"kind":"SPELL","abilityId":"s","effect":effect}]),
    )
}

/// An artifact that doubles the counters put on the affected objects or players.
fn doubler(affected: Value) -> CardDefinitionDSL {
    card(
        "test.doubler",
        "Artifact",
        json!([{"kind":"REPLACEMENT","abilityId":"a0","functionsIn":["BATTLEFIELD"],
            "match":{"event":"COUNTERS_PUT","affected":affected,"filters":{}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]}]),
    )
}

/// The counters of the only permanent other than the doubler, after playing `script` with an
/// object counter doubler on the battlefield.
fn doubled(mut cards: Vec<CardDefinitionDSL>, script: &[(&str, &str)]) -> Value {
    cards.insert(0, doubler(json!({"pred":"IS_CARD_OR_TOKEN"})));
    let mut steps = vec![("test.doubler", "InitiateCast")];
    steps.extend(script);
    let hand = if cards.len() > 2 { 11 } else { 7 };
    let (v, _) = play(cards, hand, &steps, Until::Resolved);
    let field = v["zones"]["battlefield"].as_array().expect("battlefield");
    let others: Vec<_> = field
        .iter()
        .filter(|o| o["cardDefId"] != "test.doubler")
        .collect();
    assert_eq!(others.len(), 1, "{field:#?}");
    others[0]["counters"].clone()
}

/// REQ-EVENT-001, REQ-DSL-014; CR 122.6, CR 614.16, CR 702.176a: the time counters of a permanent
/// cast for its impending cost are counters put on it as it enters.
#[test]
fn req_event_001_impending_entry_counters_are_replaced() {
    let params = json!({"n":2,"cost":[{"cost":"PAY_MANA","mana":"{0}"}]});
    let counters = doubled(
        vec![creature("test.impending", "IMPENDING", params)],
        &[("test.impending", "IMPENDING")],
    );
    assert_eq!(counters["time"], 4);
}

/// REQ-EVENT-001, REQ-DSL-014; CR 122.6, CR 614.16, CR 702.138c: escape entry counters.
#[test]
fn req_event_001_escape_entry_counters_are_replaced() {
    let params = json!({"cost":[{"cost":"PAY_MANA","mana":"{0}"}],
        "counters":{"kind":"+1/+1","count":1}});
    let discard = json!([{"op":"DISCARD","player":{"ref":"CONTROLLER"},"count":{"LITERAL":9}}]);
    let counters = doubled(
        vec![
            creature("test.escape", "ESCAPE", params),
            spell("test.discard", discard),
        ],
        &[("test.discard", "InitiateCast"), ("test.escape", "ESCAPE")],
    );
    assert_eq!(counters["+1/+1"], 2);
}

/// REQ-EVENT-001, REQ-DSL-014; CR 614.16, CR 702.37b: the counter of a permanent turned face up
/// for its megamorph cost. Manifesting it avoids the face-down casting cost.
#[test]
fn req_event_001_megamorph_counter_is_replaced() {
    let params = json!({"cost":{"cost":"PAY_MANA","mana":"{0}"},"megamorph":true});
    let manifest = json!([{"op":"MANIFEST",
        "objects":{"zones":["HAND"],"pred":"IS_CREATURE","count":{"LITERAL":1}}}]);
    let counters = doubled(
        vec![
            creature("test.megamorph", "MORPH", params),
            spell("test.manifest", manifest),
        ],
        &[("test.manifest", "InitiateCast"), ("", "TURN_FACE_UP")],
    );
    assert_eq!(counters["+1/+1"], 2);
}

/// A sorcery with `keyword` dealing 1 damage to `recipients`.
fn hit(keyword: &str, recipients: Value) -> CardDefinitionDSL {
    card(
        "test.hit",
        "Sorcery",
        json!([{"kind":"KEYWORD","abilityId":"k","keyword":keyword},
            {"kind":"SPELL","abilityId":"s","effect":[{"op":"DEAL_DAMAGE",
                "source":{"ref":"SELF"},"recipients":recipients,"amount":{"LITERAL":1}}]}]),
    )
}

/// REQ-EVENT-001, REQ-DSL-014; CR 120.3d, CR 120.4c: the -1/-1 counters of wither and infect
/// damage are a result of the damage that counter replacements modify.
#[test]
fn req_event_001_wither_and_infect_counters_are_replaced() {
    for keyword in ["WITHER", "INFECT"] {
        let token = json!([{"op":"CREATE_TOKEN","count":{"LITERAL":1},
            "inline":{"cardTypes":["Creature"],"subtypes":["Fish"],"colors":["blue"],
                "power":2,"toughness":7}}]);
        let creatures = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
        let counters = doubled(
            vec![hit(keyword, creatures), spell("test.token", token)],
            &[("test.token", "InitiateCast"), ("test.hit", "InitiateCast")],
        );
        assert_eq!(counters["-1/-1"], 2, "{keyword}");
    }
}

/// REQ-EVENT-001, REQ-DSL-014; CR 120.3b, CR 120.4c, CR 616.1: poison counters given by infect
/// damage are modified by a replacement of counters put on players, and by no replacement of
/// counters put on objects.
#[test]
fn req_event_001_infect_poison_counters_are_replaced() {
    for (affected, poison) in [
        (json!({"players":"ALL_PLAYERS"}), 2),
        (json!({"ref":"CONTROLLER"}), 2),
        (json!({"pred":"IS_CARD_OR_TOKEN"}), 1),
    ] {
        let cards = vec![
            doubler(affected.clone()),
            hit("INFECT", json!({"ref":"CONTROLLER"})),
        ];
        let script = [
            ("test.doubler", "InitiateCast"),
            ("test.hit", "InitiateCast"),
        ];
        let (v, _) = play(cards, 7, &script, Until::Resolved);
        let me = &v["players"][0];
        assert_eq!(me["counters"]["poison"], poison, "{affected}: {me}");
        assert_eq!(me["life"], 20, "{affected}: {me}");
    }
}

fn graveyard(v: &Value) -> usize {
    len(&v["zones"]["graveyards"]["PLAYER_1"])
}

/// Two eight-copy groups of madness creatures, so that an eight-card hand is all madness.
fn madness_cards() -> Vec<CardDefinitionDSL> {
    ["test.madness_a", "test.madness_b"]
        .map(|id| {
            let cost = json!({"cost":[{"cost":"PAY_MANA","mana":"{0}"}]});
            creature(id, "MADNESS", cost)
        })
        .to_vec()
}

/// REQ-EVENT-001, REQ-TURN-003; CR 514.1, CR 702.35a: the discard to hand size exiles a card
/// with madness and offers the cast, in the priority round of that cleanup step.
#[test]
fn req_event_001_cleanup_discard_applies_madness() {
    let (v, exiled) = play(madness_cards(), 8, &[], Until::NextTurn);
    assert_eq!(exiled, 1, "the discarded card is exiled");
    assert_eq!(graveyard(&v), 0);
    assert_eq!(len(&v["zones"]["battlefield"]), 1, "it was cast from exile");
}

/// REQ-EVENT-001, REQ-TURN-003; CR 514.1, CR 614.6: a battlefield replacement of cards going to
/// a graveyard applies to the discard to hand size.
#[test]
fn req_event_001_cleanup_discard_applies_graveyard_redirect() {
    let mut redirect = def(include_str!(
        "../../../tests/fixtures/cards/replacement/redirect_exile.json"
    ));
    redirect.faces[0].mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    let redirect = redirect.seal().expect("seal");
    let id = redirect.card_def_id.clone();
    let cards = vec![
        redirect,
        card("test.plain_a", "Creature", json!([])),
        card("test.plain_b", "Creature", json!([])),
    ];
    let (v, _) = play(cards, 9, &[(&id, "InitiateCast")], Until::NextTurn);
    assert_eq!((graveyard(&v), len(&v["zones"]["exile"])), (0, 1));
}
