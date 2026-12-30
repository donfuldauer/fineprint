// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LAYER-005, REQ-DSL-014, REQ-ING-016. A static ability with a condition follows it after
//! every event (CR 611.3a): counters and designations of its object and the speed of its
//! controller. The keywords that grant an ability while a condition is true (CR 702.178a,
//! 702.178b, 702.186b), printed and granted (#386). Black-box, with synthetic cards.

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use serde_json::{Value, json};
use support::*;

const HERO: &str = "test.hero";
const GEAR: &str = "test.gear";

fn pump(power: i64) -> Value {
    char_effect(
        "7c",
        itself(),
        json!({"op": "MODIFY_PT", "power": power, "toughness": 0}),
    )
}
fn keyword(id: &str, ability: &Value) -> Value {
    json!({"kind": "KEYWORD", "abilityId": "k", "keyword": id, "params": {"ability": ability}})
}
fn hero(abilities: Value) -> CardDefinitionDSL {
    card(HERO, "Creature", &["Hero"], "{0}", abilities)
}
fn designate(kind: &str, value: bool) -> Value {
    json!({"op": "FOR_EACH", "iterator": kin("Hero"), "bind": "$h", "body": [
        {"op": "SET_DESIGNATION", "kind": kind, "value": value, "to": bound("$h")}]})
}
fn speed(n: i64) -> Value {
    json!({"op": "INCREASE_SPEED", "player": target(0), "amount": lit(n)})
}
fn control() -> Value {
    json!({"op": "GAIN_CONTROL", "objects": kin("Hero"), "player": target(0),
        "duration": {"kind": "PERMANENT"}})
}
/// Two seats, a hero of each, and the buttons that turn every condition on and off.
fn game(abilities: Value) -> Game {
    let console = vec![
        deploy("deploy", "Hero"),
        button("speed3", &[a_player()], json!([speed(3)])),
        button("speed1", &[a_player()], json!([speed(1)])),
        button("control", &[a_player()], json!([control()])),
        button("harness", &[], json!([designate("Harnessed", true)])),
        button("release", &[], json!([designate("Harnessed", false)])),
        button("mark", &[], json!([designate("Monstrous", true)])),
        button("grow", &[], json!([counters(kin("Hero"), "charge", 1)])),
        button(
            "shrink",
            &[],
            json!([{"op": "REMOVE_COUNTERS", "objects": kin("Hero"), "kind": "charge",
                "count": lit(1)}]),
        ),
        button(
            "destroy",
            &[],
            json!([{"op": "DESTROY", "objects": kin("Hero")}]),
        ),
    ];
    Game::new(2, vec![hero(abilities)], console)
}
/// Whether player 1 is offered the ability `id` of a hero now.
fn offered(g: &Game, id: &str) -> bool {
    let q = g.t.request();
    assert_eq!(q.chooser, P1);
    let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
        panic!("no priority: {q:?}")
    };
    actions
        .iter()
        .any(|a| matches!(a, R::Activate { ability_id, .. } if ability_id == id))
}
/// The status and the faults of `d` once registered.
fn registered(d: CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let id = d.card_def_id.clone();
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![d]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let faults = engine
        .get_card_support_report()
        .into_iter()
        .filter(|e| e.card_def_id == id)
        .flat_map(|e| e.faults)
        .collect();
    (engine.card_definition(&id).unwrap().support_status, faults)
}
fn max_speed() -> Value {
    json!({"pred": "PLAYER_HAS_MAX_SPEED", "player": you()})
}
fn conditional(condition: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": "s", "condition": condition, "effects": [pump(3)]})
}

/// REQ-LAYER-005, CR 611.3a. Counters and a designation of the source, on and off again.
#[test]
fn req_layer_005_conditions_on_the_source_follow_every_event() {
    let charged = json!({"pred": "HAS_COUNTER", "kind": "charge", "cmp": "GE", "value": lit(2)});
    let mut g = game(json!([conditional(charged)]));
    g.press("deploy", &["PLAYER_1", "PLAYER_1"]);
    for (step, power) in [("grow", 2), ("grow", 5), ("shrink", 2), ("grow", 5)] {
        g.press(step, &[]);
        assert_eq!(g.power(HERO), power, "{step}");
    }

    let marked = json!({"pred": "HAS_DESIGNATION", "kind": "Monstrous"});
    let mut g = game(json!([conditional(marked)]));
    g.press("deploy", &["PLAYER_1", "PLAYER_1"]);
    assert_eq!(g.power(HERO), 2);
    g.press("mark", &[]);
    assert_eq!(g.power(HERO), 5);

    let harnessed = json!({"pred": "HAS_DESIGNATION", "kind": "Harnessed"});
    let mut g = game(json!([conditional(harnessed)]));
    g.press("deploy", &["PLAYER_1", "PLAYER_1"]);
    for (step, power) in [("harness", 5), ("release", 2), ("harness", 5)] {
        g.press(step, &[]);
        assert_eq!(g.power(HERO), power, "{step}");
    }
}

/// REQ-LAYER-005, CR 611.3a, 702.179e. The speed of the controller counts, not that of the owner,
/// and a change of control turns the ability on and off.
#[test]
fn req_layer_005_a_speed_condition_reads_the_controller() {
    let mut g = game(json!([conditional(max_speed())]));
    g.press("deploy", &["PLAYER_2", "PLAYER_1"]);
    g.press("speed3", &["PLAYER_1"]);
    assert_eq!(g.power(HERO), 2, "speed 3");
    g.press("speed1", &["PLAYER_1"]);
    assert_eq!(g.power(HERO), 5, "the owner has no speed");
    for (player, power) in [("PLAYER_2", 2), ("PLAYER_1", 5)] {
        g.press("control", &[player]);
        assert_eq!(g.power(HERO), power, "{player}");
    }
}

/// The three kinds of ability that the keywords can grant: gain 3, gain 1 when counters are put
/// on it, and +3/+0.
fn granted() -> Vec<Value> {
    vec![
        button("in", &[], json!([gain(lit(3))])),
        triggered(
            "in",
            on_event("COUNTERS_PUT", itself()),
            json!([gain(lit(1))]),
        ),
        json!({"kind": "STATIC", "abilityId": "in", "effects": [pump(3)]}),
    ]
}
/// Checks that the hero has the ability of [`granted`] with index `at` exactly if `on`.
fn check(g: &mut Game, at: usize, on: bool, why: &str) {
    match at {
        0 => {
            assert_eq!(offered(g, "in"), on, "{why}");
            if on {
                let life = g.life(1);
                g.take(HERO, Some("in"), &[]);
                g.settle();
                assert_eq!(g.life(1), life + 3, "{why}");
            }
        }
        1 => {
            let life = g.life(1);
            g.press("grow", &[]);
            g.settle();
            assert_eq!(g.life(1), life + i64::from(on), "{why}");
        }
        _ => assert_eq!(g.power(HERO), if on { 5 } else { 2 }, "{why}"),
    }
}

/// REQ-DSL-014, CR 702.178a. "As long as your speed is 4, this object has [ability]", with an
/// activated, a triggered and a static ability.
#[test]
fn req_dsl_014_max_speed_grants_every_kind_of_ability() {
    for (at, ability) in granted().iter().enumerate() {
        let d = hero(json!([keyword("MAX_SPEED", ability)]));
        assert_eq!(registered(d), (SupportStatus::AutoParsed, vec![]));
        let mut g = game(json!([keyword("MAX_SPEED", ability)]));
        g.press("deploy", &["PLAYER_1", "PLAYER_1"]);
        g.press("speed3", &["PLAYER_2"]);
        g.press("speed1", &["PLAYER_2"]);
        check(&mut g, at, false, "only the opponent");
        g.press("speed3", &["PLAYER_1"]);
        check(&mut g, at, false, "speed 3");
        g.press("speed1", &["PLAYER_1"]);
        check(&mut g, at, true, "speed 4");
    }
    // It ends when a player without the speed gains control, and starts again.
    let mut g = game(json!([keyword("MAX_SPEED", &granted()[2])]));
    g.press("deploy", &["PLAYER_2", "PLAYER_1"]);
    g.press("speed3", &["PLAYER_1"]);
    g.press("speed1", &["PLAYER_1"]);
    check(&mut g, 2, true, "controlled");
    g.press("control", &["PLAYER_2"]);
    check(&mut g, 2, false, "not controlled");
    g.press("control", &["PLAYER_1"]);
    check(&mut g, 2, true, "controlled again");
}

/// REQ-DSL-014, CR 702.186b. "As long as this permanent is harnessed, it has [ability]", with an
/// activated, a triggered and a static ability.
#[test]
fn req_dsl_014_infinity_grants_every_kind_of_ability() {
    for (at, ability) in granted().iter().enumerate() {
        let d = hero(json!([keyword("INFINITY", ability)]));
        assert_eq!(registered(d), (SupportStatus::AutoParsed, vec![]));
        let mut g = game(json!([keyword("INFINITY", ability)]));
        g.press("deploy", &["PLAYER_1", "PLAYER_1"]);
        check(&mut g, at, false, "new");
        g.press("harness", &[]);
        check(&mut g, at, true, "harnessed");
        g.press("release", &[]);
        check(&mut g, at, false, "released");
    }
}

/// REQ-DSL-014, REQ-LAYER-003, CR 613.1f. Another object grants the keyword, and its condition is
/// about the object that has it.
#[test]
fn req_dsl_014_granted_conditional_keywords_follow_their_object() {
    for (id, on) in [("MAX_SPEED", "speed"), ("INFINITY", "harness")] {
        let grant = char_effect(
            "6",
            kin("Hero"),
            json!({"op": "ADD_KEYWORD", "keyword": id,
                "params": {"ability": button("in", &[], json!([gain(lit(3))]))}}),
        );
        let gear = card(
            GEAR,
            "Artifact",
            &["Clue"],
            "{0}",
            json!([{"kind": "STATIC", "abilityId": "s", "effects": [grant]}]),
        );
        let console = vec![
            deploy("hero", "Hero"),
            deploy("gear", "Clue"),
            button("harness", &[], json!([designate("Harnessed", true)])),
            button(
                "speed",
                &[],
                json!([
                {"op": "INCREASE_SPEED", "player": you(), "amount": lit(4)}]),
            ),
            button(
                "drop",
                &[],
                json!([{"op": "DESTROY", "objects": kin("Clue")}]),
            ),
        ];
        let mut g = Game::new(2, vec![hero(json!([])), gear], console);
        g.press("hero", &["PLAYER_1", "PLAYER_1"]);
        g.press("gear", &["PLAYER_1", "PLAYER_1"]);
        assert!(!offered(&g, "in"), "{id}");
        g.press(on, &[]);
        check(&mut g, 0, true, id);
        g.press("drop", &[]);
        assert!(!offered(&g, "in"), "{id} without its source");
    }
}

/// REQ-DSL-014, CR 702.178b, 113.6b. An ability that functions in a graveyard is granted there. A
/// card in a graveyard has no controller, so the speed of its owner counts.
#[test]
fn req_dsl_014_max_speed_in_a_graveyard_reads_the_owner() {
    let mut ability = button("in", &[], json!([gain(lit(3))]));
    ability["functionsIn"] = json!(["GRAVEYARD"]);
    let d = hero(json!([keyword("MAX_SPEED", &ability)]));
    assert_eq!(registered(d), (SupportStatus::AutoParsed, vec![]));
    for (owner, usable) in [("PLAYER_1", true), ("PLAYER_2", false)] {
        let mut g = game(json!([keyword("MAX_SPEED", &ability)]));
        g.press("deploy", &[owner, "PLAYER_1"]);
        g.press("speed3", &["PLAYER_1"]);
        g.press("destroy", &[]);
        assert!(!offered(&g, "in"), "{owner}: speed 3");
        g.press("speed1", &["PLAYER_1"]);
        assert_eq!(offered(&g, "in"), usable, "{owner}: speed 4");
        if usable {
            let life = g.life(1);
            g.take(HERO, Some("in"), &[]);
            g.settle();
            assert_eq!(g.life(1), life + 3);
        }
    }
    // On the battlefield it doesn't function.
    let mut g = game(json!([keyword("MAX_SPEED", &ability)]));
    g.press("deploy", &["PLAYER_1", "PLAYER_1"]);
    g.press("speed3", &["PLAYER_1"]);
    g.press("speed1", &["PLAYER_1"]);
    assert!(!offered(&g, "in"));
}

/// REQ-DSL-014, CR 603.6, 702.178b. The same with a triggered ability of the card in a graveyard.
#[test]
fn req_dsl_014_max_speed_triggers_from_a_graveyard() {
    let mut ability = triggered(
        "in",
        on_event("LIFE_GAINED", you()),
        json!([{"op": "DRAW", "player": you(), "count": lit(1)}]),
    );
    ability["functionsIn"] = json!(["GRAVEYARD"]);
    let console = vec![
        deploy("deploy", "Hero"),
        button("speed", &[a_player()], json!([speed(4)])),
        button("heal", &[], json!([gain(lit(1))])),
        button(
            "destroy",
            &[],
            json!([{"op": "DESTROY", "objects": kin("Hero")}]),
        ),
    ];
    let d = hero(json!([keyword("MAX_SPEED", &ability)]));
    let mut g = Game::new(2, vec![d], console);
    g.press("deploy", &["PLAYER_1", "PLAYER_1"]);
    let waiting = |g: &mut Game| {
        g.press("heal", &[]);
        let n = g.stack().len();
        g.settle();
        n
    };
    g.press("destroy", &[]);
    assert_eq!(waiting(&mut g), 0, "no speed");
    g.press("speed", &["PLAYER_1"]);
    assert_eq!(waiting(&mut g), 1, "speed 4");
}

/// REQ-ING-016, CR 611.3a, 613.1. A condition that reads what the effects of the ability change
/// isn't settled before their layer, so the ability is reported, printed or granted by a keyword.
#[test]
fn req_ing_016_an_unsettled_condition_is_reported() {
    let flying = json!({"pred": "HAS_KEYWORD", "keyword": "FLYING"});
    let own = conditional(flying);
    for a in [
        own.clone(),
        keyword("MAX_SPEED", &own),
        json!({"kind": "STATIC", "abilityId": "g", "effects": [
            char_effect("6", kin("Hero"), json!({"op": "ADD_ABILITY", "ability": own}))]}),
    ] {
        let (status, faults) = registered(hero(json!([a])));
        assert_eq!(status, SupportStatus::Unsupported, "{a}");
        assert!(faults[0].contains("condition"), "{a}: {faults:?}");
    }
}
