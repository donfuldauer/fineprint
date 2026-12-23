// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-014, REQ-TURN-002 (CR 702.176a, 805). Beginning-of-step abilities through the public
//! API. In a team game seats (1, 2) play against (3, 4).

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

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
fn sorcery(id: &str, effect: Value) -> CardDefinitionDSL {
    card(
        id,
        "Sorcery",
        json!([{"kind":"SPELL","abilityId":"s","effect":effect}]),
    )
}
fn nothing() -> CardDefinitionDSL {
    sorcery(
        "test.null",
        json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]),
    )
}

/// The synthetic initiative dungeon, never part of a deck.
fn dungeon() -> CardDefinitionDSL {
    let mut d = card(
        "test.vault",
        "Dungeon",
        json!([
        {"kind":"KEYWORD","abilityId":"layout","keyword":"DUNGEON_LAYOUT","params":{"rooms":[
          {"id":"hall","exits":["mid"]},{"id":"mid","exits":["vault"]},{"id":"vault","exits":[]}]}},
        {"kind":"TRIGGERED","abilityId":"hall","trigger":{"mode":"EVENT","event":{"kind":"VENTURE"}},
         "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]}]),
    );
    d.layout = fineprint_dsl::card::LayoutBehavior::Dungeon;
    d.faces[0].subtypes = vec!["Undercity".into()];
    d.faces[0].mana_cost = None;
    d.seal().expect("seal")
}

struct Snap {
    turn: u64,
    phase: String,
    step: String,
    stack: usize,
    state: Value,
}

/// Casts the (seat, card, mode) script, each on an empty stack as soon as the seat can, and
/// returns the omniscient state at every decision until turn `until` reaches its main phase.
/// A mode `NORMAL@3` waits for turn 3.
fn play_in(
    mut cards: Vec<CardDefinitionDSL>,
    script: &[(u64, &str, &str)],
    until: u64,
    teams: bool,
) -> Vec<Snap> {
    if !cards.iter().any(|c| c.card_def_id == "test.null") {
        cards.push(nothing());
    }
    let mut config = cfg();
    let mut f = fineprint_core::format::preset("paired-teams").expect("preset");
    f.deck = config.format.deck.clone();
    f.timeout_policy = config.format.timeout_policy;
    if teams {
        config.format = f;
    }
    let n = u32::try_from(cards.len()).unwrap();
    config.format.deck.max_copies = 90;
    config.format.deck.max_main = None;
    config.starting_player = Some(PlayerId::new(1));
    let list: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), 14)).collect();
    config.decks = vec![deck(&list); if teams { 4 } else { 2 }];
    config.format.starting_hand_size = n * 14 - 12;
    let mut engine = RulesEngine::new();
    cards.push(dungeon());
    let report = engine.register_card_definitions(cards);
    assert!(report.rejected.is_empty(), "{report:?}");
    let s = start(&mut engine, config, 78);
    let (mut done, mut out) = (0, vec![]);
    for _ in 0..900 {
        let Some(req) = pending(&engine, s) else {
            panic!("game over");
        };
        let state = json!(engine.get_omniscient_state(s).expect("state"));
        let t = &state["turnInfo"];
        let snap = Snap {
            turn: t["turnNumber"].as_u64().unwrap(),
            phase: t["phase"].as_str().unwrap_or("").into(),
            step: t["step"].as_str().unwrap_or("").into(),
            stack: state["zones"]["stack"].as_array().unwrap().len(),
            state: state.clone(),
        };
        let (empty, end) = (
            snap.stack == 0,
            snap.turn == until && snap.phase == "PRECOMBAT_MAIN",
        );
        let turn = snap.turn;
        out.push(snap);
        if end {
            assert_eq!(done, script.len(), "script incomplete");
            return out;
        }
        let mut answer = scripted_answer(&req);
        if req.validate(&ChoiceResponse::Yes).is_ok() {
            answer = ChoiceResponse::Yes;
        }
        if let ChoiceResponse::ConfigureCosts { alternative, .. } = &mut answer
            && script.iter().any(|s| s.2 == "IMPENDING")
        {
            *alternative = Some(0);
        }
        if empty
            && let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && let Some((seat, name, mode)) = script.get(done)
            && let (mode, from) = mode.split_once('@').unwrap_or((*mode, "1"))
            && turn >= from.parse::<u64>().unwrap()
            && req.chooser == PlayerId::new(*seat)
            && let Some(a) = actions.iter().find(|a| {
                matches!(a, ChoiceResponse::InitiateCast { cast_mode, .. } if cast_mode == mode)
                    && {
                        let text = format!("{a:?}");
                        let id: String = text
                            .split("ObjectId(")
                            .nth(1)
                            .unwrap()
                            .chars()
                            .take_while(char::is_ascii_digit)
                            .collect();
                        is_card(&state, &id, name)
                    }
            })
        {
            answer = a.clone();
            done += 1;
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("{req:?}: {e:?}"));
    }
    panic!("turn {until} not reached, script at {done}");
}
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
fn permanent<'a>(s: &'a Snap, name: &str) -> &'a Value {
    s.state["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["cardDefId"] == name)
        .unwrap_or_else(|| panic!("absent: {}", s.state["zones"]))
}

// ---- Impending (CR 702.176a) ----
fn soon() -> CardDefinitionDSL {
    card(
        "test.soon",
        "Creature",
        json!([{"kind":"KEYWORD","abilityId":"k",
        "keyword":"IMPENDING","params":{"n":4,"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}}]),
    )
}
fn time_left(snaps: &[Snap]) -> &Value {
    &permanent(snaps.last().unwrap(), "test.soon")["counters"]["time"]
}
/// REQ-DSL-014, CR 702.176a, 603.2b: one end step removes one counter, not two.
#[test]
fn an_end_step_removes_one_impending_counter() {
    let snaps = play_in(vec![soon()], &[(1, "test.soon", "IMPENDING")], 2, false);
    let stacked = snaps
        .iter()
        .filter(|s| s.turn == 1 && s.step == "END")
        .map(|s| s.stack)
        .max();
    assert_eq!(stacked, Some(1));
    assert_eq!(time_left(&snaps), 3);
}
