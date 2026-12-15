// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-API-001/002, REQ-DSL-010/011, REQ-TEST-001, REQ-NFR-003.
//! Coverage map by §14.4.5 family (test suffixes below)
//!
//! | Family | Scenarios |
//! | --- | --- |
//! | Zones | libraries |
//! | Damage and life | life, damage, creature_damage, control, counterspell |
//! | Counters and tokens | counters, control |
//! | Stack | nested and spec_api_stack.rs (COPY_SPELL_OR_ABILITY and CHANGE_TARGETS) |
//! | State | state, layouts, phase_out, equipment, control, designations, empower |
//! | Keyword actions | merge, face_down, explore, discover |
//! | Continuous, delayed and reflexive effects | state, triggers, reflexive |
//! | Flow and memory | choices |
//! | Native extension | copy |
//!
//! Exercise instructions by casting synthetic zero-cost spells, never by calling a host directly.
#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ApiError, IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::{HandEntryView, Viewer};
use fineprint_dsl::card::{FaceKind, LayoutBehavior};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

// Only cards in the auxiliary deck have a printed nonzero cost. The lone legal
// free spell at the initial upkeep is always the script under test.
fn exercise(script: &Value, restore: bool, seat: u32) -> Value {
    let counter = script[0]["op"] == "COUNTER_SPELL";
    let spell = if counter {
        json!([gain()])
    } else {
        script.clone()
    };
    let mut engine = RulesEngine::new();
    let active = PlayerId::new(seat.into());
    let mut card = def(GREEN_2_2);
    card.card_def_id = "test.live_matrix".into();
    let f = &mut card.faces[0];
    f.card_types = vec!["Instant".into()];
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    f.abilities = vec![
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"run","effect":spell
        }))
        .unwrap_or_else(|e| panic!("{script}: {e}")),
    ];
    let card = card.seal().expect("seal");
    let mut config = cfg();
    config.starting_player = Some(active);
    config.format.deck.max_copies = 6;
    config.decks = vec![deck(&[(&card.card_def_id, 6)]); 2];
    let has = |name: &str| script.as_array().unwrap().iter().any(|op| op["op"] == name);
    let mut definitions = vec![];
    if has("MELD") {
        definitions.push(def(include_str!(
            "../../../tests/fixtures/cards/layouts/pair_one.json"
        )));
        definitions.push(def(include_str!(
            "../../../tests/fixtures/cards/layouts/pair_two.json"
        )));
    }
    if has("TRANSFORM") || has("CONVERT") {
        let mut double = def(GREEN_2_2);
        double.layout = LayoutBehavior::DfcNonmodal;
        double.card_def_id = "test.matrix_double".into();
        let mut back = def(RED_3_1).faces.remove(0);
        back.face_kind = FaceKind::Back;
        back.mana_cost = None;
        double.faces.push(back);
        definitions.push(double.seal().expect("two faces"));
    }
    if has("ATTACH") {
        definitions.push(def(include_str!(
            "../../../tests/fixtures/cards/equipment/equipment_plus_2_0.json"
        )));
    }
    if has("CAST_FROM") || has("NATIVE_EFFECT") || has("MUTATE_MERGE") {
        definitions.push(def(GREEN_2_2));
    }
    if !definitions.is_empty() {
        config.format.starting_hand_size = 6;
        let copies = if has("MUTATE_MERGE") { 2 } else { 1 };
        let mut cards = vec![(
            card.card_def_id.as_str(),
            6 - copies * definitions.len() as u32,
        )];
        cards.extend(definitions.iter().map(|d| (d.card_def_id.as_str(), copies)));
        config.decks[seat as usize - 1] = deck(&cards);
    }
    if counter {
        let mut reply = card.clone();
        reply.card_def_id = "test.matrix_reply".into();
        reply.faces[0].abilities=vec![serde_json::from_value(json!({"kind":"SPELL","abilityId":"counter","targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"]}}],"effect":script})).unwrap()];
        config.decks[2 - seat as usize] = deck(&[(&reply.card_def_id, 6)]);
        definitions.push(reply.seal().unwrap());
    }
    if has("VENTURE") {
        let mut dungeon = def(include_str!(
            "../../../tests/fixtures/cards/sba/sba_dungeon.json"
        ));
        dungeon.layout = LayoutBehavior::Dungeon;
        dungeon.faces[0].abilities=vec![serde_json::from_value(json!({"kind":"KEYWORD","abilityId":"layout","keyword":"DUNGEON_LAYOUT","params":{"rooms":[{"id":"entrance","exits":["bottom"]},{"id":"bottom","exits":[]}]}})).unwrap()];
        definitions.push(dungeon.seal().unwrap());
    }
    definitions.push(card);
    let report = engine.register_card_definitions(definitions);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut s = start(&mut engine, config, 78);
    let mut cast = false;
    let mut replied = false;
    let mut mode_choosers = std::collections::BTreeSet::new();
    let mut saw_stack = false;
    for _ in 0..100 {
        let req = pending(&engine, s).expect("decision");
        let view = engine
            .get_player_view(s, Viewer::Player(active))
            .expect("view");
        assert!(
            view.zones.hands[&format!("PLAYER_{}", 3 - seat)]
                .iter()
                .all(
                    |v| matches!(v,HandEntryView::Hidden(h) if h.hidden && h.card_def_id.is_none())
                )
        );
        if !view.zones.stack.is_empty() {
            saw_stack = true;
        }
        // The delayed end-step effect must finish before checking the resulting view.
        let delayed_done =
            !has("CREATE_DELAYED_TRIGGER") || json!(view)["turnInfo"]["turnNumber"] == 2;
        if delayed_done
            && saw_stack
            && view.zones.stack.is_empty()
            && matches!(req.payload, ChoicePayload::PriorityAction { .. })
        {
            if has("VOTE") {
                assert_eq!(mode_choosers.len(), 2);
            }
            if counter {
                assert!(replied);
            }
            return json!(view);
        }
        let mut answer = scripted_answer(&req);
        if !cast
            && req.chooser == active
            && let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && let Some(action) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            cast = true;
            answer = action.clone();
        }
        if cast
            && req.chooser != active
            && counter
            && !replied
            && let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && let Some(action) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            replied = true;
            answer = action.clone();
        }
        if req.validate(&ChoiceResponse::Yes).is_ok() {
            answer = if has("DISCOVER") {
                ChoiceResponse::No
            } else {
                ChoiceResponse::Yes
            };
        }
        if has("WATERBEND") && matches!(answer, ChoiceResponse::DeclineOptionalPayment) {
            answer = ChoiceResponse::PayCosts {
                auto_pay: true,
                methods: vec![],
                mana_abilities: vec![],
            };
        }
        if let ChoicePayload::ChooseTargets { slots, .. } = &req.payload {
            answer = ChoiceResponse::SelectTargets {
                targets: vec![vec![slots[0].legal[0]]],
            };
        }
        if has("PROLIFERATE")
            && matches!(&answer,ChoiceResponse::SubmitObjectSelection{objects} if objects.is_empty())
        {
            answer = ChoiceResponse::SubmitObjectSelection {
                objects: request_objects(&req),
            };
        }
        if restore {
            // Check refusal, lossless persistence and resumption at *every* prompt.
            let before = bytes(&engine, s);
            let invalid = if req.validate(&ChoiceResponse::PassPriority).is_ok() {
                ChoiceResponse::Yes
            } else {
                ChoiceResponse::PassPriority
            };
            let bad = respond(&mut engine, s, req.chooser, req.request_id, invalid);
            assert!(matches!(bad, Err(ApiError::IllegalResponse(_))), "{bad:?}");
            assert_eq!(before, bytes(&engine, s));
            let mut restored = RulesEngine::new();
            s = restored.deserialize_state(&before).expect("restore");
            engine = restored;
            assert_eq!(pending(&engine, s), Some(req.clone()));
            assert_eq!(before, bytes(&engine, s));
        }
        if matches!(answer, ChoiceResponse::SelectModes { .. }) {
            mode_choosers.insert(req.chooser);
        }

        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("{script} {e:?}"));
    }
    panic!("did not resolve {script}");
}

fn check(script: Value, life: i64, count: usize) {
    verify(script, life, count, |_, _| {});
}

fn verify(script: Value, life: i64, count: usize, assertions: impl Fn(&Value, usize)) {
    for seat in [1, 2] {
        let view = exercise(&script, false, seat);

        assert_eq!(view, exercise(&script, true, seat));
        assert_eq!(view["players"][seat as usize - 1]["life"], life);
        assert_eq!(
            view["zones"]["battlefield"].as_array().unwrap().len(),
            count
        );
        assertions(&view, seat as usize - 1);
    }
}

#[test]
fn req_dsl_010_life() {
    let you = json!({"ref":"CONTROLLER"});
    check(
        json!([
            {"op":"SET_LIFE","player":you,"amount":{"LITERAL":22}},
            {"op":"GAIN_LIFE","player":you,"amount":{"LITERAL":5}},
            {"op":"LOSE_LIFE","player":you,"amount":{"LITERAL":3}},
            {"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"},"amount":{"LITERAL":1}},
            {"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"players":"ALL_PLAYERS"},"amount":{"LITERAL":2}}
        ]),
        23,
        0,
    );
}

fn token() -> Value {
    json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Creature"],"subtypes":["Fish"],"colors":["blue"],"power":2,"toughness":2},"count":{"LITERAL":1}})
}
fn board() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
fn you() -> Value {
    json!({"ref":"CONTROLLER"})
}
fn one() -> Value {
    json!({"LITERAL":1})
}
fn end() -> Value {
    json!({"kind":"UNTIL_END_OF_TURN"})
}
fn gain() -> Value {
    json!({"op":"GAIN_LIFE","player":you(),"amount":one()})
}

#[test]
fn req_dsl_010_counters() {
    verify(
        json!([token(),{"op":"PUT_COUNTERS","objects":board(),"kind":"charge","count":{"LITERAL":3}},
            {"op":"REMOVE_COUNTERS","objects":board(),"kind":"charge","count":one()},
            {"op":"PROLIFERATE"},
            {"op":"CREATE_COPY_TOKEN","of":board()},
            {"op":"POPULATE"},
            {"op":"CREATE_PREDEFINED_TOKEN","kind":"Treasure"},
            {"op":"AMASS","n":{"LITERAL":2}},
            {"op":"INCUBATE","n":one()}]),
        20,
        6,
        |v, _| {
            let b = &v["zones"]["battlefield"];
            assert_eq!(b[0]["counters"]["charge"], 3);
            assert_eq!(b[1]["counters"], json!({}));
            assert_eq!(b[2]["counters"], json!({}));
            assert_eq!(b[4]["counters"]["+1/+1"], 2);
            assert_eq!(b[5]["counters"]["+1/+1"], 1);
        },
    );
}

#[test]
fn req_dsl_010_libraries() {
    let hand = json!({"zones":["HAND"],"pred":"OWNED_BY","player":you(),"count":one()});
    verify(
        json!([
            {"op":"SHUFFLE","player":you()},
            {"op":"LOOK_AT","player":you(),"objects":hand},
            {"op":"REVEAL","objects":hand},
            {"op":"PUT_ON_TOP_OR_BOTTOM","player":you(),"objects":hand},
            {"op":"DRAW","player":you(),"count":one()},
            {"op":"DISCARD","player":you(),"count":one()},
            {"op":"MILL","player":you(),"count":one()},
            {"op":"SEARCH_LIBRARY","player":you(),"selector":{"zones":["LIBRARY"]},"count":one(),"toZone":"HAND"},
            {"op":"MOVE","objects":hand,"toZone":"EXILE"},
            {"op":"PLAY_PERMISSION_GRANT","objects":{"zones":["EXILE"]},"duration":end(),"who":you()},
            token(),{"op":"EXILE_UNTIL","objects":board(),"duration":end()},gain()]),
        21,
        0,
        |v, i| {
            assert_eq!(v["players"][i]["handCount"], 1);
            assert_eq!(v["players"][i]["libraryCount"], 1);
            assert_eq!(v["zones"]["exile"].as_array().unwrap().len(), 1);
            assert_eq!(
                v["zones"]["graveyards"][format!("PLAYER_{}", i + 1)]
                    .as_array()
                    .unwrap()
                    .len(),
                3
            );
        },
    );
}

#[test]
fn req_dsl_010_state() {
    verify(
        json!([token(),{"op":"GOAD","objects":board()},
            {"op":"TAP_OR_UNTAP","objects":board(),"action":"TAP"},
            {"op":"TURN_FACE_DOWN","objects":board()},
            {"op":"TURN_FACE_UP","objects":board()},
            {"op":"CREATE_CONTINUOUS_EFFECT","effects":[{"type":"CHAR","layer":"7c","affected":board(),"modification":{"op":"MODIFY_PT","power":2,"toughness":0}}],"duration":end()},
            gain()]),
        21,
        1,
        |view, idx| {
            let token = &view["zones"]["battlefield"][0];
            assert_eq!(token["status"]["faceDown"], false);
            assert_eq!(token["status"]["tapped"], true);
            assert_eq!(token["evaluatedCharacteristics"]["power"], 4);
            assert_eq!(token["designations"][format!("goadedBy:{}", idx + 1)], true);
        },
    );
}

#[test]
fn req_dsl_010_designations() {
    verify(
        json!([token(),{"op":"SET_DESIGNATION","kind":"citysBlessing","value":true,"to":you()},
            {"op":"VENTURE"},{"op":"RING_TEMPTS"},{"op":"INCREASE_SPEED","player":you()},
            gain()]),
        21,
        1,
        |view, idx| {
            let designations = &view["players"][idx]["designations"];
            assert_eq!(designations["citysBlessing"], true);
            assert_eq!(designations["ringTemptCount"], 1);
            assert_eq!(designations["speed"], 1);
            assert_eq!(view["zones"]["command"][0]["cardDefId"], "test.sba_dungeon");
        },
    );
}

#[test]
fn req_dsl_010_empower() {
    verify(
        json!([{"op":"EMPOWER_JACE","n":one()},gain()]),
        21,
        1,
        |v, _| {
            let token = &v["zones"]["battlefield"][0];
            assert_eq!(
                token["evaluatedCharacteristics"]["cardTypes"],
                json!(["PLANESWALKER"])
            );
            assert_eq!(token["counters"]["loyalty"], 1);
        },
    );
}

#[test]
fn req_dsl_010_choices() {
    check(
        json!([{"op":"IF","cond":{"pred":"IS_CREATURE"},"then":[gain(),gain()],"else":[gain()]},
            {"op":"FOR_EACH","iterator":{"players":"ALL_PLAYERS"},"body":[gain()]},
            {"op":"REPEAT","times":{"LITERAL":2},"body":[gain()]},
            {"op":"REPEAT_WHILE","cond":{"pred":"IS_CREATURE"},"maxIter":2,"body":[gain()]},
            {"op":"MAY","player":you(),"body":[gain()]},
            {"op":"UNLESS","payer":you(),"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":45}}],"body":[gain()]},
            {"op":"CHOOSE_MODE","chooser":you(),"min":1,"max":1,"modes":[{"id":"first","effect":[gain()]},{"id":"second","effect":[gain()]}]},
            {"op":"VOTE","voters":{"players":"ALL_PLAYERS"},"choice":{"chooser":you(),"kind":"MODE","candidates":{"ENUM":["north","south"]}},"store":"vote"},
            {"op":"REMEMBER","key":"amount","value":one(),"into":"MEMORY"}]),
        28,
        0,
    );
}

#[test]
fn req_dsl_010_triggers() {
    check(
        json!([
            {"op":"CREATE_DELAYED_TRIGGER","trigger":{"mode":"PHASE_STEP","step":"END","whose":you()},"oneShot":true,"effect":[gain()]}]),
        21,
        0,
    );
}

#[test]
fn req_dsl_010_damage() {
    verify(
        json!([token(),{"op":"REGENERATE","objects":board()},{"op":"DESTROY","objects":board()},gain()]),
        21,
        1,
        |v, _| assert_eq!(v["zones"]["battlefield"][0]["status"]["tapped"], true),
    );
}

#[test]
fn req_dsl_010_explore() {
    verify(
        json!([token(),{"op":"EXPLORE","objects":board()},{"op":"CONNIVE","objects":board()},
            {"op":"BLIGHT","n":one()},{"op":"WATERBEND","cost":[{"cost":"PAY_LIFE","amount":one()}]}]),
        19,
        1,
        |v, i| {
            assert_eq!(v["players"][i]["libraryCount"], 1);
            assert_eq!(
                v["zones"]["battlefield"][0]["evaluatedCharacteristics"]["power"],
                3
            );
        },
    );
}

#[test]
fn req_dsl_010_face_down() {
    let obj = json!({"zones":["HAND"],"pred":"OWNED_BY","player":you(),"count":one()});
    verify(
        json!([{"op":"MANIFEST","objects":obj},{"op":"CLOAK","objects":obj},gain()]),
        21,
        2,
        |v, _| {
            let b = &v["zones"]["battlefield"];
            assert_eq!(b[0]["designations"]["faceDownProfile"], "MANIFEST");
            assert_eq!(b[1]["designations"]["faceDownProfile"], "CLOAK");
        },
    );
}

fn deploy() -> Value {
    json!({"op":"MOVE","objects":{"zones":["HAND"],"pred":"IS_CREATURE"},"toZone":"BATTLEFIELD"})
}

#[test]
fn req_dsl_010_equipment() {
    verify(
        json!([token(),{"op":"MOVE","objects":{"zones":["HAND"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},"toZone":"BATTLEFIELD"},
            {"op":"ATTACH","objects":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},"to":board()}]),
        20,
        2,
        |view, _| {
            let board = &view["zones"]["battlefield"];
            assert_eq!(board[0]["evaluatedCharacteristics"]["power"], 4);
            assert_eq!(board[1]["attachedTo"], board[0]["objectId"]);
        },
    );
}

#[test]
fn req_dsl_010_layouts() {
    for op in ["TRANSFORM", "CONVERT", "MELD"] {
        verify(
            json!([deploy(),{"op":op,"objects":board()}]),
            20,
            1,
            |view, _| {
                assert_eq!(
                    view["zones"]["battlefield"][0]["evaluatedCharacteristics"]["power"],
                    if op == "MELD" { 6 } else { 3 }
                );
            },
        );
    }
}

#[test]
fn req_dsl_010_merge() {
    verify(
        json!([{"op":"MOVE","objects":{"zones":["HAND"],"pred":"IS_CREATURE","count":one()},"toZone":"BATTLEFIELD"},{"op":"MUTATE_MERGE","objects":{"zones":["HAND"],"pred":"IS_CREATURE"},"onto":board()}]),
        20,
        1,
        |v, i| assert_eq!(v["players"][i]["handCount"], 3),
    );
}

#[test]
fn req_dsl_010_nested() {
    check(
        json!([{"op":"CAST_FROM","objects":{"zones":["HAND"],"pred":"IS_CREATURE"},"withoutPaying":true}]),
        20,
        1,
    );
}

#[test]
fn req_dsl_010_discover() {
    verify(
        json!([{"op":"DISCOVER","n":one()},gain()]),
        21,
        0,
        |v, i| {
            assert_eq!(v["players"][i]["handCount"], 3);
            assert_eq!(v["players"][i]["libraryCount"], 2);
        },
    );
}
fn split_board() -> Value {
    let mut other = token();
    other["controller"] = json!({"ref":"EACH_OPPONENT"});
    json!([token(), other])
}
fn mine() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":you()})
}
fn theirs() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}})
}

#[test]
fn req_dsl_010_control() {
    let mut ops = split_board();
    ops.as_array_mut().unwrap().extend([
        json!({"op":"PUT_COUNTERS","objects":mine(),"kind":"charge","count":one()}),
        json!({"op":"MOVE_COUNTERS","from":mine(),"to":theirs(),"kind":"charge","count":one()}),
        json!({"op":"EXCHANGE_CONTROL","first":mine(),"second":theirs()}),
        json!({"op":"GAIN_CONTROL","objects":theirs(),"duration":end(),"player":you()}),
        json!({"op":"SACRIFICE","player":you(),"selector":mine(),"count":one()}),
    ]);
    verify(ops, 20, 1, |v, idx| {
        let b = &v["zones"]["battlefield"][0];
        assert_eq!(b["controllerId"], format!("PLAYER_{}", idx + 1));
        assert_eq!(b["counters"]["charge"], 1);
    });
}

#[test]
fn req_dsl_010_creature_damage() {
    for (action, count) in [
        (json!({"op":"FIGHT","first":mine(),"second":theirs()}), 0),
        (json!({"op":"BITE","source":mine(),"target":theirs()}), 1),
    ] {
        let mut ops = split_board();
        ops.as_array_mut().unwrap().push(action);
        check(ops, 20, count);
    }
}

#[test]
fn req_dsl_010_phase_out() {
    verify(
        json!([token(),{"op":"PHASE_OUT","objects":board()},gain()]),
        21,
        1,
        |view, _| assert_eq!(view["zones"]["battlefield"][0]["status"]["phasedOut"], true),
    );
}

#[test]
fn req_dsl_010_counterspell() {
    check(
        json!([{"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0}}]),
        20,
        0,
    );
}

#[test]
fn req_dsl_015_copy() {
    verify(
        json!([{"op":"NATIVE_EFFECT","id":"native.copy.cast_copy_of_card","version":1,"params":{"objects":{"zones":["HAND"],"pred":"IS_CREATURE","count":one()},"withoutPaying":true}}]),
        20,
        1,
        |v, idx| assert_eq!(v["players"][idx]["handCount"], 5),
    );
}

#[test]
fn req_dsl_010_merge_onto_token() {
    verify(
        json!([
            token(),
            {"op":"MUTATE_MERGE","objects":{"zones":["HAND"],"pred":"IS_CREATURE","count":one()},"onto":board()}
        ]),
        20,
        1,
        |v, i| assert_eq!(v["players"][i]["handCount"], 4),
    );
}

#[test]
fn req_dsl_010_reflexive() {
    check(
        json!([{"op":"REFLEXIVE_TRIGGER","ifActionTaken":[gain()],"effect":[gain()]}]),
        22,
        0,
    );
}
