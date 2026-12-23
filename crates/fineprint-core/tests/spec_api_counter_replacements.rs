// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Counters and the replacement effects around them in a live game (REQ-SUB-002, REQ-DSL-010,
//! REQ-EVENT-001; CR 122.1, 122.6, 614.1), driven through the public API.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use serde_json::{Value, json};
use support::*;

const FIRST: PlayerId = PlayerId::new(1);
const BODY: &str = "test.body";
const ACT: &str = "test.act";
const DOUBLER: &str = "test.doubler";

/// A free card of one type.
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

fn spell(effect: Value) -> CardDefinitionDSL {
    card(
        ACT,
        "Sorcery",
        json!([{"kind":"SPELL","abilityId":"s","effect":effect}]),
    )
}

/// Doubles every counter put on a permanent, whatever puts it there.
fn doubler() -> CardDefinitionDSL {
    card(
        DOUBLER,
        "Artifact",
        json!([{"kind":"REPLACEMENT","abilityId":"a0","functionsIn":["BATTLEFIELD"],
            "match":{"event":"COUNTERS_PUT","affected":{"pred":"IS_CARD_OR_TOKEN"},"filters":{}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]}]),
    )
}

fn gain() -> Value {
    json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}])
}

/// Takes the listed (card, action kind) priority actions in order, each on an empty stack, and
/// returns the first player's view once they are done, in that turn or in turn 3's main phase.
fn drive(cards: Vec<CardDefinitionDSL>, script: &[(&str, &str)], next_turn: bool) -> Value {
    let mut engine = RulesEngine::new();
    let mut config = cfg();
    config.starting_player = Some(FIRST);
    config.format.deck.max_copies = 30;
    config.format.deck.max_main = None;
    // Two cards stay in the library for later draws; every card of the script is in hand.
    config.format.starting_hand_size = 4 * cards.len() as u32 + 2;
    let mut main: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), 4)).collect();
    main.push((ID_LAND_GREEN, 4));
    config.decks = vec![deck(&main), deck(&[(ID_LAND_GREEN, 30)])];
    let mut all = library();
    all.extend(cards.iter().cloned());
    let report = engine.register_card_definitions(all);
    assert!(report.rejected.is_empty(), "{report:?}");
    let s = start(&mut engine, config, 78);
    let mut done = 0;
    for _ in 0..400 {
        let req = pending(&engine, s).expect("decision");
        let view = json!(
            engine
                .get_player_view(s, Viewer::Player(FIRST))
                .expect("view")
        );
        // Triggers still to be ordered are not on the stack yet.
        let empty = view["zones"]["stack"] == json!([])
            && matches!(req.payload, ChoicePayload::PriorityAction { .. });
        let turn = view["turnInfo"]["turnNumber"].as_u64().expect("turn");
        let reached = turn == 3 && view["turnInfo"]["phase"] == "PRECOMBAT_MAIN";
        if done == script.len() && empty && (!next_turn || reached) {
            return view;
        }
        let mut answer = scripted_answer(&req);
        // Everything that is offered is proliferated.
        if let ChoicePayload::SelectObjectsFromZone { candidates } = &req.payload {
            let all = ChoiceResponse::SubmitObjectSelection {
                objects: candidates.clone(),
            };
            if req.validate(&all).is_ok() {
                answer = all;
            }
        }
        if let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && req.chooser == FIRST
            && empty
            && let Some(&(name, kind)) = script.get(done)
            && let Some(a) = actions.iter().find(|a| {
                let (object, offered) = match a {
                    ChoiceResponse::InitiateCast { object, .. } => (object, "CAST"),
                    ChoiceResponse::Activate { object, .. } => (object, "ACTIVATE"),
                    _ => return false,
                };
                offered == kind
                    && def_of(&view["zones"], &format!("OBJ_{}", object.get())) == Some(name)
            })
        {
            answer = a.clone();
            done += 1;
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("{req:?}: {e:?}"));
    }
    panic!("script stopped at step {done}: {:?}", pending(&engine, s));
}

fn def_of<'a>(v: &'a Value, object: &str) -> Option<&'a str> {
    match v {
        Value::Object(m) if m.get("objectId").is_some_and(|id| id == object) => {
            m.get("cardDefId").and_then(Value::as_str)
        }
        Value::Object(m) => m.values().find_map(|v| def_of(v, object)),
        Value::Array(a) => a.iter().find_map(|v| def_of(v, object)),
        _ => None,
    }
}

fn permanent<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    v["zones"]["battlefield"]
        .as_array()
        .expect("battlefield")
        .iter()
        .find(|o| o["cardDefId"] == name)
}

fn counters(v: &Value, name: &str, kind: &str) -> i64 {
    let o = permanent(v, name).unwrap_or_else(|| panic!("{name}: {}", v["zones"]));
    o["counters"][kind].as_i64().unwrap_or(0)
}

fn saga(id: &str) -> CardDefinitionDSL {
    let chapters: Vec<Value> = (1..=5)
        .map(|n| {
            json!({"kind":"TRIGGERED","abilityId":format!("c{n}"),
                "trigger":{"mode":"EVENT","event":{"kind":"COUNTERS_PUT","subject":{"ref":"SELF"},
                    "filters":{"chapter":n}}},
                "effect":gain()})
        })
        .collect();
    let mut c = card(id, "Enchantment", json!(chapters));
    c.faces[0].subtypes = vec!["Saga".into()];
    c.seal().expect("seal")
}

/// REQ-SUB-002, REQ-EVENT-001. CR 715.3a, 122.6, 614.1c: the lore counter a Saga enters with is
/// put through counter replacements, and every chapter it reaches triggers.
#[test]
fn req_sub_002_entry_lore_counter_is_replaced() {
    let alone = drive(vec![saga(BODY)], &[(BODY, "CAST")], false);
    assert_eq!(counters(&alone, BODY, "lore"), 1);
    assert_eq!(alone["players"][0]["life"], 21);
    let doubled = drive(
        vec![doubler(), saga(BODY)],
        &[(DOUBLER, "CAST"), (BODY, "CAST")],
        false,
    );
    assert_eq!(counters(&doubled, BODY, "lore"), 2);
    assert_eq!(doubled["players"][0]["life"], 22);
}

/// REQ-SUB-002. CR 715.3a, 122.6. The same for a Saga put onto the battlefield by an effect and
/// for a Saga token.
#[test]
fn req_sub_002_entry_lore_counter_is_replaced_without_a_cast() {
    let effects = [
        json!([{"op":"MOVE","objects":{"zones":["HAND"],"pred":"HAS_SUBTYPE","value":{"name":"Saga"},
            "count":{"LITERAL":1}},"toZone":"BATTLEFIELD"}]),
        json!([{"op":"CREATE_TOKEN","inline":{"cardTypes":["Enchantment"],"subtypes":["Saga"]},
            "count":{"LITERAL":1}}]),
    ];
    for effect in effects {
        for (first, lore) in [(None, 1), (Some((DOUBLER, "CAST")), 2)] {
            let script: Vec<_> = first.into_iter().chain([(ACT, "CAST")]).collect();
            let v = drive(
                vec![doubler(), saga(BODY), spell(effect.clone())],
                &script,
                false,
            );
            let battlefield = v["zones"]["battlefield"].as_array().expect("battlefield");
            let found = battlefield
                .iter()
                .find_map(|o| o["counters"]["lore"].as_i64());
            assert_eq!(found, Some(lore), "{effect}");
        }
    }
}

/// REQ-TURN-002, REQ-SUB-002. CR 715.3c, 702.155b: the turn-based lore counter is also put on a
/// Saga with read ahead, whose number of entry counters was chosen.
#[test]
fn req_turn_002_turn_based_lore_counter_with_read_ahead() {
    let mut read_ahead = saga(BODY);
    read_ahead.faces[0].abilities.push(
        serde_json::from_value(json!({"kind":"KEYWORD","abilityId":"ra","keyword":"READ_AHEAD"}))
            .expect("keyword"),
    );
    let read_ahead = read_ahead.seal().expect("seal");
    for saga in [saga(BODY), read_ahead] {
        let lore = |next_turn| {
            let v = drive(vec![saga.clone()], &[(BODY, "CAST")], next_turn);
            counters(&v, BODY, "lore")
        };
        let entered = lore(false);
        assert!(entered >= 1);
        assert_eq!(lore(true), entered + 1);
    }
}

/// A permanent with one activated ability that gains 1 life for `cost`.
fn activated(ty: &str, loyalty: bool, cost: Value) -> CardDefinitionDSL {
    let mut c = card(
        BODY,
        ty,
        json!([{"kind":"ACTIVATED","abilityId":"up","isLoyalty":loyalty,"cost":[cost],"effect":gain()}]),
    );
    if loyalty {
        c.faces[0].loyalty = Some(3);
    }
    c.seal().expect("seal")
}

/// REQ-CAST-001, REQ-SUB-002. CR 606.4, 118.11, 614.1: loyalty counters put on as a cost go
/// through counter replacements, as other counters put as a cost do; removed ones do not.
#[test]
fn req_sub_002_loyalty_put_as_a_cost_is_replaced() {
    let loyalty = |n: i64| json!({"cost":"LOYALTY","delta":{"LITERAL":n}});
    let charge =
        json!({"cost":"PUT_COUNTERS","on":{"ref":"SELF"},"kind":"charge","amount":{"LITERAL":1}});
    let mixed = json!({"cost":"COMPOSITE","costs":[loyalty(1), {"cost":"TAP_SOURCE"}]});
    // The doubled permanent enters with six loyalty counters.
    for (is_loyalty, cost, kind, plain, doubled) in [
        (true, loyalty(1), "loyalty", 4, 8),
        (true, mixed, "loyalty", 4, 8),
        (true, loyalty(-2), "loyalty", 1, 4),
        (false, charge, "charge", 1, 2),
    ] {
        let ty = if is_loyalty { "Luminary" } else { "Artifact" };
        let cards = || vec![doubler(), activated(ty, is_loyalty, cost.clone())];
        let script = [(DOUBLER, "CAST"), (BODY, "CAST"), (BODY, "ACTIVATE")];
        let v = drive(cards(), &script[1..], false);
        assert_eq!(counters(&v, BODY, kind), plain, "{cost}");
        assert_eq!(v["players"][0]["life"], 21, "{cost}");
        let v = drive(cards(), &script, false);
        assert_eq!(counters(&v, BODY, kind), doubled, "{cost}");
        assert_eq!(v["players"][0]["life"], 21, "{cost}");
    }
}

/// An instruction on every creature on the battlefield.
fn on_creatures(mut op: Value) -> Value {
    op["objects"] = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    op
}

fn put(kind: &str) -> Value {
    on_creatures(json!({"op":"PUT_COUNTERS","kind":kind,"count":{"LITERAL":1}}))
}

fn enters_with(kind: &str) -> Value {
    json!([{"kind":"REPLACEMENT","abilityId":"e","match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":kind,"counterCount":1}}]}])
}

/// The creature after `effect`, with one counter of `kind` that it entered with, that an effect
/// put on it, or that was put on it to pay a cost.
fn with_counter(kind: &str, effect: &Value) -> [Value; 3] {
    let cost = json!([{"kind":"ACTIVATED","abilityId":"up","effect":gain(),
        "cost":[{"cost":"PUT_COUNTERS","on":{"ref":"SELF"},"kind":kind,"amount":{"LITERAL":1}}]}]);
    let act = |first: Option<Value>| {
        let mut all: Vec<Value> = first.into_iter().collect();
        all.extend(effect.as_array().expect("effect").iter().cloned());
        spell(json!(all))
    };
    let cast = [(BODY, "CAST"), (ACT, "CAST")];
    [
        drive(
            vec![card(BODY, "Creature", enters_with(kind)), act(None)],
            &cast,
            false,
        ),
        drive(
            vec![card(BODY, "Creature", json!([])), act(Some(put(kind)))],
            &cast,
            false,
        ),
        drive(
            vec![card(BODY, "Creature", cost), act(None)],
            &[(BODY, "CAST"), (BODY, "ACTIVATE"), (ACT, "CAST")],
            false,
        ),
    ]
}

fn tap(action: &str) -> Value {
    on_creatures(json!({"op":"TAP_OR_UNTAP","action":action}))
}

/// REQ-SUB-002. CR 122.1c: a shield counter saves the permanent from an effect that would
/// destroy it and from damage, however the counter got there.
#[test]
fn req_sub_002_shield_counter_works_however_it_was_put() {
    let damage = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"amount":{"LITERAL":2},
        "recipients":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}});
    for harm in [on_creatures(json!({"op":"DESTROY"})), damage] {
        for (i, v) in with_counter("shield", &json!([harm])).iter().enumerate() {
            assert!(permanent(v, BODY).is_some(), "{harm} case {i}");
            assert_eq!(counters(v, BODY, "shield"), 0, "{harm} case {i}");
        }
    }
}

/// REQ-SUB-002. CR 122.1d: a stun counter is removed instead of the untapping.
#[test]
fn req_sub_002_stun_counter_works_however_it_was_put() {
    let effect = json!([tap("TAP"), tap("UNTAP")]);
    for (i, v) in with_counter("stun", &effect).iter().enumerate() {
        let o = permanent(v, BODY).expect("body");
        assert_eq!(o["status"]["tapped"], true, "case {i}");
        assert_eq!(counters(v, BODY, "stun"), 0, "case {i}");
    }
}

/// REQ-SUB-002. CR 122.1h: a finality counter exiles the permanent instead of letting it go to
/// the graveyard.
#[test]
fn req_sub_002_finality_counter_works_however_it_was_put() {
    let effect = json!([on_creatures(json!({"op":"DESTROY"}))]);
    for (i, v) in with_counter("finality", &effect).iter().enumerate() {
        assert!(permanent(v, BODY).is_none(), "case {i}");
        assert!(v["zones"]["exile"].to_string().contains(BODY), "case {i}");
    }
}

/// REQ-TURN-002, REQ-SUB-002. CR 502.3, 122.1d: the untap step removes one stun counter instead
/// of untapping the permanent, and untaps a permanent without one.
#[test]
fn req_turn_002_untap_step_applies_stun_counters() {
    for (effect, tapped, left) in [
        (json!([tap("TAP")]), false, 0),
        (json!([put("stun"), tap("TAP")]), true, 0),
        (json!([put("stun"), put("stun"), tap("TAP")]), true, 1),
    ] {
        let v = drive(
            vec![card(BODY, "Creature", json!([])), spell(effect.clone())],
            &[(BODY, "CAST"), (ACT, "CAST")],
            true,
        );
        let o = permanent(&v, BODY).expect("body");
        assert_eq!(o["status"]["tapped"], tapped, "{effect}");
        assert_eq!(counters(&v, BODY, "stun"), left, "{effect}");
    }
}

/// REQ-DSL-010. CR 701.34a, 702.26b: a phased-out permanent cannot be chosen to proliferate.
#[test]
fn req_dsl_010_proliferate_ignores_phased_out_permanents() {
    let phase_out = on_creatures(json!({"op":"PHASE_OUT"}));
    let proliferate = json!({"op":"PROLIFERATE"});
    for (effect, phased, count) in [
        (json!([put("+1/+1"), proliferate]), false, 2),
        (json!([put("+1/+1"), phase_out, proliferate]), true, 1),
    ] {
        let v = drive(
            vec![card(BODY, "Creature", json!([])), spell(effect)],
            &[(BODY, "CAST"), (ACT, "CAST")],
            false,
        );
        let o = permanent(&v, BODY).expect("body");
        assert_eq!(o["status"]["phasedOut"], phased);
        assert_eq!(counters(&v, BODY, "+1/+1"), count);
    }
}
