// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-EVENT-002, REQ-SUB-002, REQ-SUB-003. Which events a live match counts as trigger
//! events, how often, and for which players. Synthetic zero-cost cards only (R5).
#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchConfig, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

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

fn sorcery(id: &str, effect: Value) -> CardDefinitionDSL {
    card(
        id,
        "Sorcery",
        json!([{"kind":"SPELL","abilityId":"s","effect":effect}]),
    )
}

/// Gives its controller speed 1.
fn speed() -> CardDefinitionDSL {
    sorcery(
        "test.speed",
        json!([{"op":"INCREASE_SPEED","player":{"ref":"CONTROLLER"}}]),
    )
}

/// Two seats, or the four seats (1, 2) against (3, 4) of the paired-teams format. Every player
/// has `copies` of each card in the opening hand.
fn table(cards: &[CardDefinitionDSL], copies: u32, teams: bool) -> MatchConfig {
    let mut config = cfg();
    if teams {
        let mut f = fineprint_core::format::preset("paired-teams").expect("preset");
        f.deck = config.format.deck.clone();
        f.timeout_policy = config.format.timeout_policy;
        config.format = f;
    }
    let hand = u32::try_from(cards.len()).expect("few cards") * copies;
    config.format.starting_hand_size = hand;
    config.format.deck.max_copies = 40;
    config.format.deck.max_main = None;
    config.starting_player = Some(PlayerId::new(1));
    let mut list: Vec<_> = cards
        .iter()
        .map(|c| (c.card_def_id.as_str(), copies))
        .collect();
    if !teams {
        // Drawn on later turns.
        list[0].1 += 10;
    }
    config.decks = vec![deck(&list); if teams { 4 } else { 2 }];
    config
}

/// Casts the (seat, card) script in order, each on an empty stack, and returns the omniscient
/// state once everything has resolved and turn `turn` has begun.
fn play(
    cards: Vec<CardDefinitionDSL>,
    config: MatchConfig,
    script: &[(u64, &str)],
    turn: u64,
) -> Value {
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(cards);
    assert!(report.rejected.is_empty(), "{report:?}");
    let s = start(&mut engine, config, 78);
    let mut done = 0;
    for _ in 0..600 {
        let req = pending(&engine, s).expect("decision");
        let view = json!(
            engine
                .get_player_view(s, Viewer::Player(req.chooser))
                .expect("view")
        );
        let empty = view["zones"]["stack"].as_array().expect("stack").is_empty();
        let prio = matches!(req.payload, ChoicePayload::PriorityAction { .. });
        if done == script.len()
            && empty
            && prio
            && view["turnInfo"]["turnNumber"].as_u64() >= Some(turn)
        {
            return json!(engine.get_omniscient_state(s).expect("state"));
        }
        let mut answer = scripted_answer(&req);
        if req.validate(&ChoiceResponse::Yes).is_ok() {
            answer = ChoiceResponse::Yes;
        }
        if let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && empty
            && let Some((seat, name)) = script.get(done)
            && req.chooser == PlayerId::new(*seat)
            && let Some(action) = actions.iter().find(|a| {
                matches!(a, ChoiceResponse::InitiateCast { .. })
                    && is_card(&view, &object_digits(&format!("{a:?}")), name)
            })
        {
            answer = action.clone();
            done += 1;
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("{req:?}: {e:?}"));
    }
    panic!("script stopped at step {done}: {:?}", pending(&engine, s));
}

/// The digits of the first object id in a debug rendering.
fn object_digits(text: &str) -> String {
    text.split("ObjectId(")
        .nth(1)
        .unwrap_or_default()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect()
}

/// Whether the object with the id digits `id` is visible in `v` as the card `name`.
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

// =============================================================================================
// Speed in a shared team turn
// =============================================================================================

/// The speed of `seat` after the script, in turn 1 of the team of seats 1 and 2.
fn team_speed(script: &[(u64, &str)], seat: usize) -> Value {
    let lose = |id: &str, who: &str| {
        sorcery(
            id,
            json!([{"op":"LOSE_LIFE","player":{"ref":who},"amount":{"LITERAL":1}}]),
        )
    };
    let cards = vec![
        speed(),
        lose("test.self", "CONTROLLER"),
        lose("test.opp", "EACH_OPPONENT"),
    ];
    let config = table(&cards, 3, true);
    let v = play(cards, config, script, 1);
    assert_eq!(v["turnInfo"]["turnNumber"], 1);
    v["players"][seat - 1]["designations"]["speed"].clone()
}

/// REQ-SUB-003 (CR 702.179d): the player's own life loss and a teammate's are no trigger
/// event; an opponent's is.
#[test]
fn req_sub_003_cr_702_179d_only_opponents_losing_life_raise_speed() {
    assert_eq!(team_speed(&[(1, "test.speed"), (1, "test.opp")], 1), 2);
    assert_eq!(team_speed(&[(1, "test.speed"), (1, "test.self")], 1), 1);
    assert_eq!(team_speed(&[(1, "test.speed"), (2, "test.self")], 1), 1);
}

/// REQ-SUB-003 (CR 702.179d, CR 805.4a): the shared turn is every member's turn.
#[test]
fn req_sub_003_cr_805_4a_each_active_team_member_gains_speed() {
    let script = [(1, "test.speed"), (2, "test.speed"), (1, "test.opp")];
    assert_eq!(team_speed(&script, 1), 2);
    assert_eq!(team_speed(&script, 2), 2);
}

// =============================================================================================
// Damage that causes no life loss
// =============================================================================================

/// A sorcery with `keyword` that deals 1 damage to each opponent.
fn hit(keyword: &str) -> CardDefinitionDSL {
    card(
        "test.hit",
        "Sorcery",
        json!([{"kind":"KEYWORD","abilityId":"k","keyword":keyword},
            {"kind":"SPELL","abilityId":"s","effect":[{"op":"DEAL_DAMAGE",
                "source":{"ref":"SELF"},"recipients":{"ref":"EACH_OPPONENT"},
                "amount":{"LITERAL":1}}]}]),
    )
}

/// Gains its controller 1 life whenever a player loses life.
fn life_loss_watcher() -> CardDefinitionDSL {
    card(
        "test.watcher",
        "Artifact",
        json!([{"kind":"TRIGGERED","abilityId":"w",
            "trigger":{"mode":"EVENT","event":{"kind":"LIFE_LOST",
                "subject":{"players":"ALL_PLAYERS"}}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                "amount":{"LITERAL":1}}]}]),
    )
}

/// Player 1 casts one of each card in order; both players afterwards.
fn cast_all(cards: Vec<CardDefinitionDSL>, copies: u32) -> Value {
    let script: Vec<_> = cards.iter().map(|c| (1, c.card_def_id.clone())).collect();
    let script: Vec<_> = script.iter().map(|(p, c)| (*p, c.as_str())).collect();
    let config = table(&cards, copies, false);
    play(cards, config, &script, 1)
}

/// REQ-EVENT-002 (CR 120.3a, CR 120.3b): damage by a source with infect gives poison counters
/// and is no life loss; damage by a source without infect is.
#[test]
fn req_event_002_cr_120_3b_infect_damage_is_no_life_loss() {
    let v = cast_all(vec![life_loss_watcher(), hit("WITHER")], 3);
    assert_eq!(v["players"][1]["life"], 19);
    assert_eq!(v["players"][0]["life"], 21, "the life loss triggered");

    let v = cast_all(vec![life_loss_watcher(), hit("INFECT")], 3);
    assert_eq!(v["players"][1]["life"], 20);
    assert_eq!(v["players"][1]["counters"]["poison"], 1);
    assert_eq!(v["players"][0]["life"], 20, "no life loss to trigger on");
}

/// REQ-SUB-003 (CR 702.179d, CR 120.3b): infect damage to an opponent raises no speed.
#[test]
fn req_sub_003_cr_120_3b_infect_damage_raises_no_speed() {
    let v = cast_all(vec![speed(), hit("INFECT")], 3);
    assert_eq!(v["players"][0]["designations"]["speed"], 1);
    let v = cast_all(vec![speed(), hit("WITHER")], 3);
    assert_eq!(v["players"][0]["designations"]["speed"], 2);
}

/// REQ-EVENT-002 (CR 101.2, CR 603.2g): damage to a player who can't lose life is no life loss.
#[test]
fn req_event_002_cr_603_2g_damage_without_life_loss_does_not_trigger() {
    let shield = card(
        "test.shield",
        "Artifact",
        json!([{"kind":"STATIC","abilityId":"s",
            "effects":[{"type":"RULE","kind":"LIFE_RULE","action":"CANT_LOSE_LIFE"}]}]),
    );
    let v = cast_all(vec![shield, life_loss_watcher(), hit("WITHER")], 3);
    assert_eq!(v["players"][1]["life"], 20);
    assert_eq!(v["players"][0]["life"], 20, "no life loss to trigger on");
}

// =============================================================================================
// Trigger limits across the batches of one instruction
// =============================================================================================

/// The life of player 1 after two creatures entered with a +1/+1 counter each, by one MOVE or
/// by two, under an artifact with `limit` that gains 1 life per such counter event.
fn two_entrants(limit: Value, together: bool) -> Value {
    let mut ability = json!({"kind":"TRIGGERED","abilityId":"w",
        "trigger":{"mode":"EVENT","event":{"kind":"COUNTERS_PUT",
            "subject":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}},
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]});
    if !limit.is_null() {
        ability["limit"] = limit;
    }
    let put = |n: i64| {
        json!({"op":"MOVE","objects":{"zones":["HAND"],"pred":"IS_CREATURE",
            "count":{"LITERAL":n}},"toZone":"BATTLEFIELD"})
    };
    let effect = if together {
        json!([put(2)])
    } else {
        json!([put(1), put(1)])
    };
    let modular = json!([{"kind":"KEYWORD","abilityId":"k","keyword":"MODULAR",
        "params":{"n":1}}]);
    let cards = vec![
        card("test.limited", "Artifact", json!([ability])),
        sorcery("test.put", effect),
        card("test.modular", "Creature", modular),
    ];
    let config = table(&cards, 4, false);
    let v = play(cards, config, &[(1, "test.limited"), (1, "test.put")], 1);
    let entered = v["zones"]["battlefield"]
        .as_array()
        .expect("battlefield")
        .iter()
        .filter(|o| o["cardDefId"] == "test.modular" && o["counters"]["+1/+1"] == 1)
        .count();
    assert_eq!(entered, 2, "two entrants with one counter each");
    v["players"][0]["life"].clone()
}

/// REQ-EVENT-002 (CR 603.2c, SRS 8.2 item 8): a limit counts the triggerings of every batch
/// observed for one instruction.
#[test]
fn req_event_002_cr_603_2c_limit_holds_across_simultaneous_entrants() {
    assert_eq!(two_entrants(Value::Null, true), 22, "no limit");
    for limit in [json!({"perTurn":1}), json!({"perGame":1})] {
        assert_eq!(two_entrants(limit.clone(), false), 21, "separate moves");
        assert_eq!(two_entrants(limit, true), 21, "one move");
    }
    assert_eq!(two_entrants(json!({"perTurn":2}), true), 22);
}

// =============================================================================================
// Rad counters
// =============================================================================================

fn rad(who: &str) -> CardDefinitionDSL {
    sorcery(
        "test.rad",
        json!([{"op":"PUT_COUNTERS","objects":{"ref":who},"kind":"rad","count":{"LITERAL":2}}]),
    )
}

/// (life, rad counters, graveyard size) of `seat`.
fn irradiated(v: &Value, seat: usize) -> (Value, Value, usize) {
    let p = &v["players"][seat - 1];
    let graveyard = v["zones"]["graveyards"][format!("PLAYER_{seat}")]
        .as_array()
        .unwrap_or_else(|| panic!("graveyard: {:#}", v["zones"]))
        .len();
    (p["life"].clone(), p["counters"]["rad"].clone(), graveyard)
}

/// REQ-SUB-002 (CR 122.1i, CR 729.1): the ability triggers at the beginning of the precombat
/// main phase of the player with the counters, and of nobody else.
#[test]
fn req_sub_002_cr_729_1_rad_counters_mill_in_the_holders_precombat_main() {
    let cards = vec![rad("CONTROLLER")];
    let run = |turn| {
        let config = table(&cards, 3, false);
        irradiated(&play(cards.clone(), config, &[(1, "test.rad")], turn), 1)
    };
    // The spell card itself is in the graveyard.
    assert_eq!(run(1), (json!(20), json!(2), 1));
    assert_eq!(run(3).1, json!(2), "upkeep of turn 3: not yet");
    assert_eq!(run(4), (json!(18), json!(null), 3));
}

/// REQ-SUB-002 (CR 729.1, CR 805.4d): in a shared turn it triggers once for each member of the
/// active team with rad counters.
#[test]
fn req_sub_002_cr_805_4d_rad_counters_of_each_active_team_member() {
    let cards = vec![rad("EACH_OPPONENT")];
    let mut config = table(&cards, 3, true);
    config.decks = vec![deck(&[("test.rad", 12)]); 4];
    let v = play(cards, config, &[(1, "test.rad")], 3);
    for seat in [3, 4] {
        // One life total for the team: two nonland cards for each of its members.
        assert_eq!(irradiated(&v, seat), (json!(26), json!(null), 2), "{seat}");
    }
}
