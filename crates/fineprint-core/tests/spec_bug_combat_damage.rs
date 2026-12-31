// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Damage keywords a spell was given, rules of emblems, "next time" prevention of simultaneous
//! damage and permanents that phase out together (REQ-EVENT-001, REQ-LAYER-001, REQ-TEST-001;
//! CR 113.6p, 615.5, 615.8, 702.26d).

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use serde_json::{Value, json};
use support::*;

/// Cards that deal damage, and give themselves `keyword` first.
fn draw_button() -> Value {
    button(
        "draw",
        &[],
        json!([{"op":"DRAW","player":you(),"count":lit(1)}]),
    )
}
fn draw_until_held(g: &mut Game, name: &str) {
    while g.held("hands", 1, name) == 0 {
        g.run("draw", &[]);
    }
}

fn keyword_game(keyword: &str) -> Game {
    let hit = |to: Value, excess: bool| {
        let grant = lasting(
            "UNTIL_END_OF_TURN",
            json!([char_effect(
                "6",
                itself(),
                json!({"op":"ADD_KEYWORD","keyword":keyword})
            )]),
        );
        let mut deal =
            json!({"op":"DEAL_DAMAGE","source":itself(),"recipients":to,"amount":lit(3)});
        if excess {
            deal["excessTo"] = json!({"ref":"EACH_OPPONENT"});
        }
        json!([grant, deal])
    };
    let plain = json!([{"op":"DEAL_DAMAGE","source":itself(),
        "recipients":{"ref":"EACH_OPPONENT"},"amount":lit(3)}]);
    let grant = json!([lasting(
        "UNTIL_END_OF_TURN",
        json!([char_effect(
            "6",
            target(0),
            json!({"op":"ADD_KEYWORD","keyword":keyword})
        )])
    )]);
    let cards = vec![
        sorcery(
            "test.bolt",
            Value::Null,
            hit(json!({"ref":"EACH_OPPONENT"}), false),
            &[],
        ),
        sorcery(
            "test.ping",
            Value::Null,
            hit(of_type("Creature"), true),
            &[],
        ),
        sorcery("test.plain", Value::Null, plain, &[]),
        card("test.wall", "Creature", &["Fish"], "{0}", json!([])),
    ];
    let fish = json!({"zones":["HAND","LIBRARY"],"op":"AND",
        "conditions":[has_subtype("Fish"), {"pred":"OWNED_BY","player":you()}]});
    let sorceries = json!({"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":"Sorcery"}});
    Game::new(
        2,
        cards,
        vec![
            button("put", &[], json!([move_to(fish, "BATTLEFIELD")])),
            button(
                "grow",
                &[],
                json!([counters(of_type("Creature"), "+1/+1", 2)]),
            ),
            button("grant", &[sorceries], grant),
            draw_button(),
        ],
    )
}

#[test]
fn lifelink_given_to_a_spell_gains_life() {
    let mut g = keyword_game("LIFELINK");
    let life = g.life(1);
    g.take("test.bolt", None, &[]);
    g.settle();
    assert_eq!((g.life(2), g.life(1)), (17, life + 3));
}

#[test]
fn lifelink_given_by_another_ability_to_a_spell_gains_life() {
    let mut g = keyword_game("LIFELINK");
    let life = g.life(1);
    g.take("test.plain", None, &[]);
    let ChoicePayload::PriorityAction { actions, .. } = &g.t.request().payload.clone() else {
        panic!()
    };
    let grant = actions
        .iter()
        .find(|a| matches!(a, R::Activate { ability_id, .. } if ability_id == "grant"))
        .unwrap()
        .clone();
    g.answer(grant);
    while !g.has_priority() {
        if let ChoicePayload::ChooseTargets { slots, .. } = &g.t.request().payload {
            let spell = slots[0].legal[0];
            g.answer(R::SelectTargets {
                targets: vec![vec![spell]],
            });
        } else {
            g.step();
        }
    }
    g.settle();
    assert_eq!((g.life(2), g.life(1)), (17, life + 3));
}

#[test]
fn deathtouch_given_to_a_spell_kills_and_counts_for_excess_damage() {
    let mut g = keyword_game("DEATHTOUCH");
    g.run("put", &[]);
    g.run("grow", &[]);
    draw_until_held(&mut g, "test.ping");
    g.take("test.ping", None, &[]);
    g.settle();
    assert!(g.permanents("test.wall").is_empty());
    // One damage is lethal from a source with deathtouch, so two of the three are excess.
    assert_eq!(g.life(2), 18);
}

fn life_rule(zone: &str) -> Value {
    json!({"kind":"STATIC","abilityId":"s","functionsIn":[zone],"effects":[
        {"type":"RULE","kind":"LIFE_RULE","action":"CANT_GAIN_LIFE",
         "players":{"ref":"EACH_OPPONENT"}}]})
}

#[test]
fn a_rule_of_an_emblem_applies() {
    let gain = json!([{"op":"GAIN_LIFE","player":{"ref":"EACH_OPPONENT"},"amount":lit(4)}]);
    let emblem = json!([{"op":"CREATE_EMBLEM","player":you(),"abilities":[life_rule("COMMAND")]}]);
    let mut g = Game::new(
        2,
        vec![],
        vec![button("emblem", &[], emblem), button("gains", &[], gain)],
    );
    g.run("emblem", &[]);
    g.run("gains", &[]);
    assert_eq!(g.life(2), 20);
}

fn next_time(shield: &str, more: Value) {
    let hit =
        |to: Value| json!([{"op":"DEAL_DAMAGE","source":itself(),"recipients":to,"amount":lit(2)}]);
    let mut prevent =
        json!({"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"},"nextTime":true});
    for (k, v) in more.as_object().unwrap() {
        prevent[k] = v.clone();
    }
    let mut g = Game::new(
        2,
        vec![],
        vec![
            button(shield, &[], json!([prevent])),
            button("players", &[], hit(json!({"players":"ALL_PLAYERS"}))),
            button("me", &[], hit(you())),
        ],
    );
    g.run(shield, &[]);
    g.run("players", &[]);
    assert_eq!((g.life(1), g.life(2)), (20, 20), "all of it is prevented");
    g.run("me", &[]);
    assert_eq!(g.life(1), 18, "used up");
}

#[test]
fn next_time_a_named_source_covers_all_of_its_simultaneous_damage() {
    next_time("named", json!({"source":itself()}));
}

#[test]
fn next_time_a_chosen_source_covers_all_of_its_simultaneous_damage() {
    next_time("chosen", json!({"chooseSource":true}));
}

#[test]
fn creatures_that_phase_out_together_see_each_other_go() {
    let watcher = card(
        "test.watcher",
        "Creature",
        &[],
        "{0}",
        json!([triggered(
            "w",
            on_event("PHASED_OUT", of_type("Creature")),
            json!([gain(lit(1))])
        )]),
    );
    let bear = card("test.bear", "Creature", &[], "{0}", json!([]));
    for order in [["test.watcher", "test.bear"], ["test.bear", "test.watcher"]] {
        let off = json!([{"op":"PHASE_OUT","objects":of_type("Creature")}]);
        let mut g = Game::new(
            2,
            vec![watcher.clone(), bear.clone()],
            vec![button("off", &[], off), draw_button()],
        );
        for name in order {
            draw_until_held(&mut g, name);
            g.take(name, None, &[]);
            g.settle();
        }
        let life = g.life(1);
        g.run("off", &[]);
        assert_eq!(g.life(1), life + 2, "{order:?}");
    }
}
