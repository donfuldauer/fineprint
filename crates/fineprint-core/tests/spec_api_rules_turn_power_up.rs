// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-014, REQ-CAST-001, REQ-ING-016. POWER_UP with its `effect` as a parameter (#387), printed
//! and granted: activated once, for its cost less the mana cost of the permanent on the turn the
//! permanent entered (CR 702.193a, 702.193b). Black-box, with synthetic cards.

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_core::mana::{ManaType, ManaUnit};
use fineprint_core::sandbox::{PlayerMutation, SandboxCommand};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use serde_json::{Value, json};
use support::*;

const HERO: &str = "test.hero";
const GEAR: &str = "test.gear";

fn mana(cost: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": cost})
}
fn power_up(cost: &str) -> Value {
    json!({"kind": "KEYWORD", "abilityId": "k", "keyword": "POWER_UP",
        "params": {"cost": mana(cost), "effect": [gain(lit(3))]}})
}
/// The same ability without the keyword.
fn plain(cost: &str) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": "plain", "cost": [mana(cost)],
        "effect": [gain(lit(1))]})
}
fn hero(cost: &str, abilities: Value) -> CardDefinitionDSL {
    card(HERO, "Creature", &["Hero"], cost, abilities)
}
/// Player 1 has a hero that entered this turn, and `gear` if there is one.
fn game(hero: CardDefinitionDSL, gear: Option<CardDefinitionDSL>) -> Game {
    let geared = gear.is_some();
    let mut cards = vec![hero];
    cards.extend(gear);
    let mut g = Game::new(
        2,
        cards,
        vec![deploy("hero", "Hero"), deploy("gear", "Clue")],
    );
    g.press("hero", &["PLAYER_1", "PLAYER_1"]);
    if geared {
        g.press("gear", &["PLAYER_1", "PLAYER_1"]);
    }
    g
}
/// The mana pool of player 1 becomes `n` colorless mana.
fn pool(g: &mut Game, n: usize) {
    let unit = ManaUnit::new(ManaType::Colorless, ObjectId::new(1));
    g.t.sandbox(SandboxCommand::MutatePlayer {
        player: P1,
        mutations: vec![PlayerMutation::SetManaPool(vec![unit; n])],
    });
}
fn mana_left(g: &Game) -> i64 {
    let v = g.t.view();
    let units = v["players"][0]["manaPool"].as_array().unwrap();
    units.iter().map(|u| u["amount"].as_i64().unwrap()).sum()
}
/// The abilities of the hero that player 1 can activate with `n` mana.
fn offers(g: &mut Game, n: usize) -> Vec<String> {
    pool(g, n);
    let q = g.t.request();
    assert_eq!(q.chooser, P1);
    let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
        panic!("no priority: {q:?}")
    };
    let id = g.id(HERO);
    actions
        .iter()
        .filter_map(|a| match a {
            R::Activate { object, ability_id } if *object == id => Some(ability_id.clone()),
            _ => None,
        })
        .collect()
}
/// The least mana with which the power-up ability is offered.
fn price(g: &mut Game) -> usize {
    (0..10)
        .find(|&n| offers(g, n).contains(&"k.k0".to_owned()))
        .expect("offered")
}
/// The name under which the power-up ability is offered.
fn name(g: &mut Game) -> String {
    let all = offers(g, 9);
    let own: Vec<_> = all.into_iter().filter(|a| a != "plain").collect();
    assert_eq!(own.len(), 1, "{own:?}");
    own[0].clone()
}
/// Activates the power-up ability with exactly `n` mana and resolves it.
fn activate(g: &mut Game, n: usize) {
    let id = name(g);
    let life = g.life(1);
    pool(g, n);
    g.take(HERO, Some(&id), &[]);
    assert_eq!(mana_left(g), 0, "all {n} were spent");
    g.settle();
    assert_eq!(g.life(1), life + 3);
}
/// The main phase of the next turn of player 1.
fn next_turn(g: &mut Game) {
    g.main_of(P2);
    g.main_of(P1);
}

/// REQ-DSL-014, REQ-CAST-001, CR 702.193a. The turn the permanent entered, the ability costs its
/// mana cost less, and only that ability does. It is activated once.
#[test]
fn req_dsl_014_printed_power_up_is_reduced_the_turn_it_entered() {
    for (cost, wanted) in [("{0}", 3), ("{1}", 2), ("{2}", 1), ("{3}", 0), ("{5}", 0)] {
        let mut g = game(hero(cost, json!([power_up("{3}"), plain("{3}")])), None);
        assert_eq!(price(&mut g), wanted, "{cost}");
        assert!(!offers(&mut g, 2).contains(&"plain".to_owned()), "{cost}");
        activate(&mut g, wanted);
        assert_eq!(offers(&mut g, 9), ["plain"], "{cost}: only once");
    }
}

/// REQ-CAST-001, CR 702.193b. A colored symbol of the mana cost takes the same symbol away.
#[test]
fn req_cast_001_power_up_reduction_follows_the_symbols() {
    let mut g = game(hero("{G}", json!([power_up("{1}{G}")])), None);
    assert_eq!(price(&mut g), 1);
    activate(&mut g, 1);
}

/// REQ-CAST-001, CR 702.193a. From the next turn on the ability has its whole cost.
#[test]
fn req_cast_001_power_up_reduction_ends_with_the_turn() {
    let mut g = game(hero("{2}", json!([power_up("{3}")])), None);
    next_turn(&mut g);
    assert_eq!(price(&mut g), 3);
    activate(&mut g, 3);
    assert_eq!(offers(&mut g, 9), Vec::<String>::new());
    next_turn(&mut g);
    assert_eq!(offers(&mut g, 9), Vec::<String>::new(), "once in the game");
}

/// REQ-DSL-014, CR 613.1f, 702.193a. A granted instance reads the mana cost and the turn of the
/// permanent that has it.
#[test]
fn req_dsl_014_granted_power_up_reads_its_permanent() {
    let grant = char_effect(
        "6",
        kin("Hero"),
        json!({"op": "ADD_KEYWORD", "keyword": "POWER_UP",
            "params": {"cost": mana("{3}"), "effect": [gain(lit(3))]}}),
    );
    let gear = card(
        GEAR,
        "Artifact",
        &["Clue"],
        "{7}",
        json!([{"kind": "STATIC", "abilityId": "s", "effects": [grant]}]),
    );
    for (later, wanted) in [(false, 1), (true, 3)] {
        let mut g = game(hero("{2}", json!([])), Some(gear.clone()));
        if later {
            next_turn(&mut g);
        }
        let least = (0..10).find(|&n| !offers(&mut g, n).is_empty());
        assert_eq!(least, Some(wanted), "later: {later}");
        activate(&mut g, wanted);
        assert!(offers(&mut g, 9).is_empty(), "only once");
    }
}

/// REQ-ING-016, REQ-DSL-014, CR 702.193a. Without an effect the keyword says nothing that could be
/// played, so the definition is reported. So is one with an effect that the host can't run.
#[test]
fn req_ing_016_power_up_without_an_effect_is_reported() {
    let status = |k: Value| {
        let mut engine = RulesEngine::new();
        engine.register_card_definitions(vec![hero("{2}", json!([k]))]);
        let r = engine.get_card_support_report().remove(0);
        (r.status, r.faults)
    };
    assert_eq!(status(power_up("{3}")), (SupportStatus::AutoParsed, vec![]));
    let mut bare = power_up("{3}");
    bare["params"].as_object_mut().unwrap().remove("effect");
    let mut unknown = power_up("{3}");
    unknown["params"]["effect"] =
        json!([{"op": "NATIVE_EFFECT", "id": "native.nope", "version": 1, "params": {}}]);
    for k in [bare, unknown] {
        let (status, faults) = status(k);
        assert_eq!(status, SupportStatus::Unsupported, "{faults:?}");
        assert!(faults[0].contains("POWER_UP"), "{faults:?}");
    }
}
