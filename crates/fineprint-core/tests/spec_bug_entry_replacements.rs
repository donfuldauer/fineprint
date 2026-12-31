// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! How a permanent enters: which replacements apply to it, read from which characteristics
//! (REQ-EVENT-001; CR 122.6a, 614.12, 616.1, 702.136b, 708.2a, 708.3), driven through the public
//! API.

// Both support files include the shared helpers.
#![allow(clippy::duplicate_mod)]

#[path = "spec_api_support.rs"]
mod base;
#[path = "spec_api_siege_defeat_support.rs"]
mod support;

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const BODY: &str = "test.body";
fn set(v: Value) -> Value {
    json!({"op": "MODIFY_EVENT", "set": v})
}
fn own(id: &str, op: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": id,
        "match": {"event": "ENTERS", "affected": itself()}, "replaceWith": [op]})
}
fn with_two() -> Value {
    own(
        "two",
        set(json!({"counterKind": "+1/+1", "counterCount": 2})),
    )
}
fn others(filters: Value, op: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": "oth", "functionsIn": ["BATTLEFIELD"],
        "match": {"event": "ENTERS", "affected": {"zones":["BATTLEFIELD"],"pred":"IS_CARD_OR_TOKEN"}, "filters": filters},
        "replaceWith": [op]})
}
/// "Permanents your opponents control enter tapped."
fn tap_law() -> Value {
    others(
        json!({"controller": "OPPONENT"}),
        set(json!({"tapped": true})),
    )
}
fn anthem() -> Value {
    others(
        json!({"controller": "CONTROLLER"}),
        set(json!({"counterKind": "+1/+1", "counterCount": 1})),
    )
}
/// "+1/+1 counters on a creature you control: that many plus one."
fn plus_one() -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": "plus", "functionsIn": ["BATTLEFIELD"],
        "match": {"event": "COUNTERS_PUT", "affected": {"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":you()}]}, "filters": {"kind": "+1/+1"}},
        "replaceWith": [set(json!({"add": 1}))]})
}
fn free(id: &str, kind: &str, a: Value) -> CardDefinitionDSL {
    card(id, kind, &[], "{0}", a)
}
fn blank() -> Value {
    rule(
        "blank",
        char_effect(
            "6",
            of_type("Creature"),
            json!({"op": "REMOVE_ALL_ABILITIES"}),
        ),
    )
}
fn theirs() -> (&'static str, Value) {
    let p = json!({"ref": "EACH_OPPONENT"});
    (
        "law",
        json!([{"op": "MOVE", "toZone": "BATTLEFIELD", "underControlOf": p,
        "objects": {"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
            {"op":"NOT","condition":{"pred": "HAS_CARD_TYPE", "value": {"name": "Land"}}}, {"pred": "OWNED_BY", "player": p}]}}]),
    )
}
fn game(mine: Vec<CardDefinitionDSL>, yours: Vec<CardDefinitionDSL>) -> Table {
    let mut engine = RulesEngine::new();
    let land = card("test.filler", "Land", &[], "", json!([]));
    let mut defs = vec![land];
    defs.extend(mine.iter().cloned());
    defs.extend(yours.iter().cloned());
    let report = engine.register_card_definitions(defs);
    assert!(report.rejected.is_empty(), "{report:?}");
    let faults: Vec<_> = engine
        .get_card_support_report()
        .into_iter()
        .flat_map(|r| r.faults)
        .collect();
    assert!(faults.is_empty(), "{faults:?}");
    let mut config = base::cfg();
    config.format.banlist_ref = None;
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.starting_player = Some(P1);
    let size = mine.len().max(yours.len()) as u32 + 1;
    config.format.starting_hand_size = size;
    config.decks = [&mine, &yours]
        .iter()
        .map(|cards| {
            let mut l: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), 1)).collect();
            l.push(("test.filler", size - cards.len() as u32));
            base::deck(&l)
        })
        .collect();
    let session = base::start(&mut engine, config, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "MAIN");
    t
}
fn board(t: &Table, id: &str) -> Vec<Value> {
    let v = t.view()["zones"]["battlefield"].as_array().unwrap().clone();
    let mut v: Vec<_> = v.into_iter().filter(|o| o["cardDefId"] == id).collect();
    v.sort_by_key(|o| o["objectId"].as_str().unwrap()[4..].parse::<u64>().unwrap());
    v
}
fn one(t: &Table, id: &str) -> Value {
    let b = board(t, id);
    assert_eq!(b.len(), 1, "{id} {b:?}");
    b[0].clone()
}
/// The console is in play and player 2 has its cards on the battlefield.
fn open(
    mut mine: Vec<CardDefinitionDSL>,
    yours: Vec<CardDefinitionDSL>,
    more: &[(&str, Value)],
) -> Table {
    let mut abilities = vec![theirs()];
    abilities.extend(more.iter().cloned());
    mine.push(console(&abilities));
    let any = !yours.is_empty();
    let mut t = game(mine, yours);
    t.act(CONSOLE, None);
    if any {
        t.act(CONSOLE, Some("law"));
    }
    t
}
fn law(a: Value) -> CardDefinitionDSL {
    free("test.law", "Enchantment", json!([a]))
}

fn count(t: &Table, id: &str) -> i64 {
    one(t, id)["counters"]["+1/+1"].as_i64().unwrap_or(0)
}
fn cloner() -> CardDefinitionDSL {
    free(
        "test.clone",
        "Enchantment",
        json!([{"kind": "REPLACEMENT", "abilityId": "cp", "tierHint": "COPY_ETB",
        "match": {"event": "ENTERS", "affected": itself()}, 
        "replaceWith": [{"op": "COPY_ENTRY", "selector": {"zones": ["BATTLEFIELD"], "pred": "HAS_CARD_TYPE", "value": {"name": "Enchantment"}}}]}]),
    )
}
fn face_down(t: &Table) -> Value {
    t.view()["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["status"]["faceDown"] == true)
        .expect("face down")
        .clone()
}
#[test]
fn a_creature_cast_face_down_enters_tapped_by_the_rule_of_another_permanent() {
    let b = free(
        BODY,
        "Creature",
        json!([keyword(
            "MORPH",
            json!({"cost": {"cost":"PAY_MANA","mana":"{0}"}})
        )]),
    );
    let rock = card(
        "test.rock",
        "Artifact",
        &[],
        "{0}",
        json!([{"kind": "ACTIVATED", "abilityId": "make",
        "isManaAbility": true, "cost": [{"cost": "PAY_LIFE", "amount": lit(1)}],
        "effect": [{"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1, "params": {"mana": "{C}{C}{C}"}}]}]),
    );
    let mut t = open(vec![b, rock], vec![law(tap_law())], &[]);
    t.act("test.rock", None);
    t.act("test.rock", Some("make"));
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!()
    };
    let a = actions
        .iter()
        .find(|a| matches!(a, R::InitiateCast { cast_mode, .. } if cast_mode == "MORPH"))
        .unwrap_or_else(|| panic!("{actions:?}"))
        .clone();
    t.answer(a);
    for _ in 0..20 {
        if t.stack_len() == 0 && matches!(t.request().payload, ChoicePayload::PriorityAction { .. })
        {
            break;
        }
        t.step();
    }
    let o = face_down(&t);
    assert_eq!(o["status"]["tapped"], true, "face-down cast");
}
#[test]
fn a_manifested_card_enters_tapped_by_the_rule_of_another_permanent() {
    let m = json!([{"op": "MANIFEST", "objects": {"zones": ["HAND"], "pred": "IS_CREATURE"}}]);
    let mut t = open(
        vec![free(BODY, "Creature", json!([]))],
        vec![law(tap_law())],
        &[("man", m)],
    );
    t.act(CONSOLE, Some("man"));
    let o = face_down(&t);
    assert_eq!(o["status"]["tapped"], true, "manifest");
}
#[test]
fn a_copy_of_a_permanent_has_its_entry_rule_for_its_own_controller() {
    // Player 2 has the law; player 1's clone of it is a law of player 1.
    let mut t = open(
        vec![cloner(), free(BODY, "Creature", json!([]))],
        vec![law(anthem())],
        &[],
    );
    t.act("test.clone", None);
    assert_eq!(
        one(&t, "test.clone")["evaluatedCharacteristics"]["name"],
        "test.law"
    );
    t.act(BODY, None);
    assert_eq!(count(&t, BODY), 1);
}
#[test]
fn a_source_without_abilities_changes_no_entry() {
    let lawman = free("test.law", "Creature", json!([anthem()]));
    let hush = free("test.hush", "Enchantment", json!([blank()]));
    let mut t = open(
        vec![lawman, hush, free("test.relic", "Artifact", json!([]))],
        vec![],
        &[],
    );
    t.act("test.law", None);
    t.act("test.hush", None);
    t.act("test.relic", None);
    assert_eq!(count(&t, "test.relic"), 0);
}
#[test]
fn an_entry_rule_follows_a_control_effect() {
    let mut t = open(
        vec![
            free("test.law", "Enchantment", json!([anthem()])),
            free("test.r1", "Artifact", json!([])),
            free("test.r2", "Artifact", json!([])),
        ],
        vec![],
        &[("give", json!([hand_over(opponent(), "Enchantment")]))],
    );
    t.act("test.law", None);
    t.act("test.r1", None);
    assert_eq!(count(&t, "test.r1"), 1);
    t.act(CONSOLE, Some("give"));
    assert_eq!(one(&t, "test.law")["controllerId"], "PLAYER_2");
    t.act("test.r2", None);
    assert_eq!(count(&t, "test.r2"), 0);
}
#[test]
fn an_entrant_that_will_have_no_abilities_gets_no_counters_from_them() {
    let mut t = open(
        vec![
            free("test.hush", "Enchantment", json!([blank()])),
            free(BODY, "Creature", json!([with_two()])),
        ],
        vec![],
        &[],
    );
    t.act("test.hush", None);
    t.act(BODY, None);
    assert_eq!(count(&t, BODY), 0);
}

#[test]
fn an_entry_rule_follows_control_by_a_static_ability() {
    let take = json!({"kind": "STATIC", "abilityId": "take", "effects": [{"type": "CHAR", "layer": "2",
        "affected": of_type("Creature"), "modification": {"op": "SET_SOURCE_CONTROLLER"}}]});
    // Player 2's enchantment gives it player 1's creature "permanents you control enter with a counter".
    let mut t = open(
        vec![
            free(
                "test.law",
                "Creature",
                json!([anthem(), {"kind": "ACTIVATED", "abilityId": "ping", "cost": [{"cost": "PAY_LIFE", "amount": lit(1)}], "effect": [gain(1)]}]),
            ),
            free("test.r1", "Artifact", json!([])),
        ],
        vec![free("test.take", "Enchantment", json!([take]))],
        &[],
    );
    t.act("test.law", None);
    let offered = |t: &Table| {
        matches!(t.request().payload, ChoicePayload::PriorityAction { actions, .. }
        if actions.iter().any(|a| matches!(a, R::Activate { ability_id, .. } if ability_id == "ping")))
    };
    assert!(
        !offered(&t),
        "player 2 controls it, so player 1 can't activate it"
    );
    t.act("test.r1", None);
    assert_eq!(count(&t, "test.r1"), 0);
}

/// "Creatures you control have `keyword`."
fn lord(id: &str, keyword: &str, params: Value) -> CardDefinitionDSL {
    let mut grant = json!({"op": "ADD_KEYWORD", "keyword": keyword});
    if !params.is_null() {
        grant["params"] = params;
    }
    let mine = json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
        {"pred": "IS_CREATURE"}, {"pred": "CONTROLLED_BY", "player": you()}]});
    free(
        id,
        "Enchantment",
        json!([rule("grant", char_effect("6", mine, grant))]),
    )
}

/// CR 122.6a, 616.1. The counters of all sources are one event, so "that many plus one" applies
/// once.
#[test]
fn entry_counters_of_one_kind_are_put_in_one_event() {
    for (laws, expected) in [
        (vec![plus_one()], 3),
        (vec![anthem()], 3),
        (vec![plus_one(), anthem()], 4),
    ] {
        let law = free("test.law", "Enchantment", json!(laws));
        let body = free(BODY, "Creature", json!([with_two()]));
        let mut t = open(vec![body, law], vec![], &[]);
        t.act("test.law", None);
        t.act(BODY, None);
        assert_eq!(count(&t, BODY), expected, "{laws:?}");
    }
}

/// CR 614.12. A rule of the entrant about more than itself doesn't change its own entry.
#[test]
fn the_counter_rule_of_an_entrant_does_not_change_its_own_entry() {
    let body = free(BODY, "Creature", json!([with_two(), plus_one()]));
    let mut t = open(vec![body], vec![], &[]);
    t.act(BODY, None);
    assert_eq!(count(&t, BODY), 2);
}

/// CR 614.12. Nor does that of a permanent that enters at the same time.
#[test]
fn the_counter_rule_of_a_simultaneous_entrant_does_not_apply() {
    let body = free(BODY, "Creature", json!([with_two()]));
    let mate = free("test.mate", "Creature", json!([plus_one()]));
    let put = json!([put_from_hand(you(), "Creature")]);
    let mut t = open(vec![mate, body], vec![], &[("put", put)]);
    t.act(CONSOLE, Some("put"));
    assert_eq!(count(&t, "test.mate"), 0);
    assert_eq!(count(&t, BODY), 2);
}

/// CR 614.12, 702.136a. A granted keyword modifies the entry like a printed one, once for each
/// instance.
#[test]
fn granted_entry_keywords_apply_to_an_entrant() {
    let body = || free(BODY, "Creature", json!([]));
    for lords in [1, 2] {
        let ids = ["test.lord_a", "test.lord_b"];
        let mut mine: Vec<_> = ids[..lords]
            .iter()
            .map(|id| lord(id, "RIOT", Value::Null))
            .collect();
        mine.push(body());
        let mut t = open(mine, vec![], &[]);
        for id in &ids[..lords] {
            t.act(id, None);
        }
        t.asked.clear();
        t.act(BODY, None);
        assert_eq!(count(&t, BODY), lords as i64, "{:?}", t.asked);
    }
    let mut t = open(
        vec![lord("test.lord", "FADING", json!({"n": 2})), body()],
        vec![],
        &[],
    );
    t.act("test.lord", None);
    t.act(BODY, None);
    assert_eq!(one(&t, BODY)["counters"]["fade"], 2);
}

/// CR 614.12. The same for a created token and for a card put onto the battlefield face down.
#[test]
fn granted_entry_keywords_apply_to_tokens_and_face_down_entrants() {
    let copy = json!([{"op": "CREATE_COPY_TOKEN", "of": of_type("Creature")}]);
    let manifest = json!([{"op": "MANIFEST",
        "objects": {"zones": ["HAND"], "pred": "IS_CREATURE"}}]);
    let mine = vec![
        lord("test.lord", "RIOT", Value::Null),
        free(BODY, "Creature", json!([with_two()])),
        free("test.other", "Creature", json!([with_two()])),
    ];
    let mut t = open(mine, vec![], &[("copy", copy), ("man", manifest)]);
    t.act("test.lord", None);
    t.act(BODY, None);
    t.act(CONSOLE, Some("copy"));
    let all = t.view()["zones"]["battlefield"].as_array().unwrap().clone();
    let named = |o: &Value| o["evaluatedCharacteristics"]["name"] == BODY;
    let bodies: Vec<_> = all.into_iter().filter(named).collect();
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    for o in bodies {
        assert_eq!(o["counters"], json!({"+1/+1": 3}));
    }
    t.act(CONSOLE, Some("man"));
    // Its own "enters with" is hidden.
    assert_eq!(face_down(&t)["counters"], json!({"+1/+1": 1}));
}
