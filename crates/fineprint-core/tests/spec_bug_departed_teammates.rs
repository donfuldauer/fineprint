// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A member of a team that shares its turns leaves: durations, goad and the turn's history
//! (REQ-FMT-003, REQ-TURN-002, REQ-DSL-003; CR 702.117, 800.4j, 800.4m, 805.4).
#[path = "spec_api_checkpoint_live_support.rs"]
mod live;
use fineprint_core::format::preset;
use live::hand::support::{COLORLESS_2_2, def, scripted_answer};
use live::*;

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}
fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
fn spell(id: &str, effect: Value) -> CardDefinitionDSL {
    card(
        id,
        "Instant",
        &[],
        "{0}",
        json!([{"kind":"SPELL","abilityId":"s","effect":effect}]),
    )
}
fn pump(id: &str, duration: Value) -> CardDefinitionDSL {
    spell(
        id,
        json!([{"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":[
        {"type":"CHAR","layer":"7c","affected":creatures(),
         "modification":{"op":"MODIFY_PT","power":2,"toughness":2}}]}]),
    )
}
fn game() -> Table {
    let mut cards = vec![
        spell(
            "test.fish",
            json!([{"op":"CREATE_TOKEN","controller":you(),"count":{"LITERAL":1},
            "inline":{"cardTypes":["Creature"],"subtypes":["Fish"],"colors":["blue"],"power":2,"toughness":2}}]),
        ),
        pump("test.until", json!({"kind":"UNTIL_YOUR_NEXT_TURN"})),
        pump(
            "test.through",
            json!({"kind":"UNTIL_END_OF_YOUR_NEXT_TURN"}),
        ),
        spell("test.goad", json!([{"op":"GOAD","objects":creatures()}])),
        spell(
            "test.goaded",
            json!([{"op":"GAIN_LIFE","player":you(),"amount":{"COUNT":
            {"zones":["BATTLEFIELD"],"pred":"HAS_DESIGNATION","kind":"GOADED"}}}]),
        ),
        spell(
            "test.mates",
            json!([{"op":"GAIN_LIFE","player":you(),"amount":
            {"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"players":"TEAMMATES"}}}}}]),
        ),
        spell(
            "test.team",
            json!([{"op":"GAIN_LIFE","player":you(),"amount":
            {"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"players":"YOUR_TEAM"}}}}}]),
        ),
        card(
            "test.surge",
            "Instant",
            &[],
            "{9}",
            json!([
            {"kind":"KEYWORD","abilityId":"k","keyword":"SURGE","params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}},
            {"kind":"SPELL","abilityId":"s","effect":[gain(1)]}]),
        ),
    ];
    let list: Vec<String> = cards.iter().map(|c| c.card_def_id.clone()).collect();
    let mut schemes = vec![];
    for i in 0..10 {
        let mut d = def(include_str!(
            "../../../tests/fixtures/cards/layouts/scheme_once.json"
        ));
        d.card_def_id = format!("test.scheme_{i}");
        d.faces[0].name = d.card_def_id.clone();
        for f in &mut d.faces {
            f.abilities.clear();
        }
        schemes.extend([d.card_def_id.clone(), d.card_def_id.clone()]);
        cards.push(d);
    }
    let cards = cards
        .into_iter()
        .map(|mut c| {
            c.color_identity = def(COLORLESS_2_2).color_identity;
            c.seal().unwrap()
        })
        .collect();
    let mut engine = RulesEngine::new();
    let r = engine.register_card_definitions(cards);
    assert!(r.rejected.is_empty(), "{r:?}");
    let mut f = preset("raid-boss").unwrap();
    f.banlist_ref = None;
    f.deck.min_main = 1;
    f.deck.max_copies = 200;
    f.deck.max_main = Some(200);
    f.starting_hand_size = list.len() as u32 * 3 - 3;
    let d = deck(&list.iter().map(|c| (c.as_str(), 3)).collect::<Vec<_>>());
    let mut decks = vec![d; 4];
    decks[0].command_zone = schemes;
    let mut config = config_with(f, decks);
    config.starting_player = Some(P1);
    let session = start(&mut engine, config, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: false,
    };
    main_of(&mut t, 1);
    t
}
fn auto(t: &mut Table) {
    let q = t.request();
    t.answer(scripted_answer(&q));
}
fn main_of(t: &mut Table, n: u64) {
    for _ in 0..900 {
        let i = t.view()["turnInfo"].clone();
        assert!(i["turnNumber"].as_u64().unwrap() <= n, "passed {n}: {i}");
        if i["turnNumber"] == n && i["phase"] == "PRECOMBAT_MAIN" && has_priority(t) {
            return;
        }
        auto(t);
    }
    panic!("turn {n}");
}
/// `seat` plays `id` at its next priority.
fn play(t: &mut Table, seat: u64, id: &str) {
    for _ in 0..100 {
        if has_priority(t) && t.request().chooser == p(seat) {
            break;
        }
        auto(t);
    }
    open_action(t, id);
    for _ in 0..100 {
        if has_priority(t) && t.stack_len() == 0 {
            return;
        }
        auto(t);
    }
    panic!("{id} does not resolve");
}
fn leave(t: &mut Table, seat: u64) {
    let r = t.engine.concede(t.session, p(seat)).unwrap();
    assert!(r.game_over.is_none(), "{:?}", r.game_over);
}
fn power(t: &Table) -> i64 {
    let v = t.view();
    let b = v["zones"]["battlefield"].as_array().unwrap().clone();
    let c = b
        .iter()
        .find(|o| o["evaluatedCharacteristics"]["power"].is_i64());
    c.unwrap_or_else(|| panic!("{b:?}"))["evaluatedCharacteristics"]["power"]
        .as_i64()
        .unwrap()
}

/// The power of the boss's creature in turns 1 to 3; `by` played the effect and `gone` leaves.
fn lasting(id: &str, by: u64, gone: Option<u64>) -> Vec<i64> {
    let mut t = game();
    play(&mut t, 1, "test.fish");
    play(&mut t, by, id);
    if let Some(g) = gone {
        leave(&mut t, g);
    }
    let mut out = vec![power(&t)];
    for n in 2..=3 {
        main_of(&mut t, n);
        out.push(power(&t));
    }
    out
}
#[test]
fn an_effect_until_your_next_turn_ends() {
    assert_eq!(lasting("test.until", 3, None), [4, 2, 2]);
    assert_eq!(lasting("test.until", 3, Some(4)), [4, 2, 2]);
}
#[test]
fn an_effect_until_the_next_turn_of_a_departed_member_ends() {
    assert_eq!(lasting("test.until", 3, Some(3)), [4, 2, 2]);
}
#[test]
fn an_effect_until_the_next_turn_of_the_departed_first_member_ends() {
    assert_eq!(lasting("test.until", 2, Some(2)), [4, 2, 2]);
}
/// How many goaded creatures seat 2 sees in turns 1 and 2; `gone` leaves in turn 1.
fn goaded(gone: Option<u64>) -> Vec<i64> {
    let mut t = game();
    play(&mut t, 1, "test.fish");
    play(&mut t, 3, "test.goad");
    if let Some(g) = gone {
        leave(&mut t, g);
    }
    [1, 2]
        .map(|n| {
            main_of(&mut t, n);
            let before = t.life(2);
            play(&mut t, 2, "test.goaded");
            t.life(2) - before
        })
        .to_vec()
}
#[test]
fn goad_ends() {
    assert_eq!(goaded(None), [1, 0]);
}
#[test]
fn goad_by_a_departed_member_ends() {
    assert_eq!(goaded(Some(3)), [1, 0]);
}

/// The power in turns 2 and 3; `gone` leaves in the main phase of turn 2, the team's.
fn through(gone: Option<u64>) -> Vec<i64> {
    let mut t = game();
    play(&mut t, 1, "test.fish");
    play(&mut t, 3, "test.through");
    main_of(&mut t, 2);
    if let Some(g) = gone {
        leave(&mut t, g);
    }
    let mut out = vec![power(&t)];
    main_of(&mut t, 3);
    out.push(power(&t));
    out
}
#[test]
fn an_effect_until_the_end_of_your_next_turn_ends() {
    assert_eq!(through(None), [4, 2]);
    assert_eq!(through(Some(4)), [4, 2]);
    assert_eq!(through(Some(3)), [4, 2]);
}
#[test]
fn an_effect_until_the_end_of_your_next_turn_ends_when_the_first_member_leaves() {
    assert_eq!(through(Some(2)), [4, 2]);
}

fn mates(id: &str, gone: Option<u64>) -> i64 {
    let mut t = game();
    play(&mut t, 3, "test.fish");
    if let Some(g) = gone {
        leave(&mut t, g);
    }
    let before = t.life(2);
    play(&mut t, 2, id);
    assert_eq!(t.view()["turnInfo"]["turnNumber"], 1);
    t.life(2) - before
}
#[test]
fn team_history_counts_teammates() {
    assert_eq!(mates("test.mates", None), 1);
    assert_eq!(mates("test.mates", Some(4)), 1);
    assert_eq!(mates("test.team", None), 2);
}
#[test]
fn teammates_history_counts_a_departed_teammate() {
    assert_eq!(mates("test.mates", Some(3)), 1);
}
#[test]
fn your_team_history_counts_a_departed_teammate() {
    assert_eq!(mates("test.team", Some(3)), 2);
}
#[test]
fn surge_sees_the_spell_of_a_teammate() {
    assert_eq!(mates("test.surge", None), 1);
}
#[test]
fn surge_sees_the_spell_of_a_departed_teammate() {
    assert_eq!(mates("test.surge", Some(3)), 1);
}
