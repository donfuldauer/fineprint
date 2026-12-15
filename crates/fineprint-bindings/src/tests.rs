// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::*;

fn vector() -> (Engine, Value, Value) {
    let mut engine = Engine::default();
    let cards: Vec<Value> = [
        include_str!("../../../tests/fixtures/cards/lands/mana_land_green.json"),
        include_str!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"),
    ]
    .map(|json| serde_json::from_str(json).unwrap())
    .into();
    let r = engine
        .call("registerCardDefinitions", json!([cards]))
        .unwrap();
    assert_eq!(r["accepted"].as_array().unwrap().len(), 2);
    let mut format = engine.call("getFormats", json!([])).unwrap()[0].clone();
    format["banlistRef"] = Value::Null;
    format["deck"]["minMain"] = json!(8);
    format["startingHandSize"] = json!(5);
    format["startingLife"] = json!(2);
    let deck = json!({"main":cards.iter().map(|c|json!({"cardDefId":c["cardDefId"],"count":4})).collect::<Vec<_>>(),"sideboard":[]});
    let cfg = json!({"format":format,"decks":[deck,deck],"startingPlayer":null});
    (engine, cfg, Value::Array(cards))
}

#[test]
fn req_nfr_002_demo_bot_accepts_the_match_seed_and_resets_on_policy_change() {
    let (mut engine, cfg, _) = vector();
    let id = engine.call("createMatch", json!([cfg, u64::MAX])).unwrap();
    for (method, seed) in [
        ("botStep", 1),
        ("demoBotStep", 1),
        ("demoBotStep", u64::MAX),
    ] {
        engine.call(method, json!([id, seed])).unwrap();
        let (actual_seed, policy) = engine.bots.values().next().unwrap();
        assert_eq!(*actual_seed, seed);
        assert_eq!(matches!(policy, Bot::Demo(_)), method == "demoBotStep");
    }
}

#[test]
fn req_nfr_002_lifecycle_and_replay() {
    let (mut engine, cfg, cards) = vector();
    let first = &cards[0]["cardDefId"];
    assert_eq!(
        engine.call("getCardDefinition", json!([first])).unwrap(),
        cards[0]
    );
    assert_eq!(
        engine.call("getEngineInfo", json!([])).unwrap()["cardCoverage"]["cardsTotal"],
        2
    );
    assert_eq!(
        engine.call("registerCardOverrides", json!([[]])).unwrap()["accepted"],
        json!([])
    );
    assert!(
        engine
            .call("getCardSupportReport", json!([{"cardDefId":first}]))
            .unwrap()
            .is_array()
    );
    assert!(
        engine
            .call("getCardSupportReport", json!([{"bad":true}]))
            .is_err()
    );
    assert_eq!(
        engine
            .call("validateDeck", json!([cfg["decks"][0], cfg["format"]]))
            .unwrap()["valid"],
        true
    );
    let id = engine.call("createMatch", json!([cfg, u64::MAX])).unwrap();
    assert!(engine.call("registerCardOverrides", json!([[]])).is_err());
    let seats = engine.call("getPlayers", json!([id])).unwrap();
    let pending = engine.call("getPendingChoice", json!([id])).unwrap();
    let chooser = pending["chooser"].clone();
    let act = json!({"requestId":pending["requestId"],"response":pending["defaultOnTimeout"]});
    let view = engine.call("getPlayerView", json!([id, chooser])).unwrap();
    let spectator = engine
        .call("getPlayerView", json!([id, "SPECTATOR"]))
        .unwrap();
    let omniscient = engine.call("getOmniscientState", json!([id])).unwrap();
    assert_eq!(view["stateHash"], spectator["stateHash"]);
    assert_eq!(view["stateHash"], omniscient["stateHash"]);
    assert_eq!(
        engine
            .call("getPlayerView", json!([id, view["viewerId"]]))
            .unwrap(),
        view
    );
    engine
        .call(
            "setPlayerYields",
            json!([id,chooser,{"autoPassUntil":null}]),
        )
        .unwrap();
    let s = engine.call("forkMatch", json!([id, {}])).unwrap();
    assert_ne!(id, s);
    let saved = engine.call("serializeState", json!([s])).unwrap();
    let restored = engine.call("deserializeState", json!([saved])).unwrap();
    engine
        .call("submitTimeout", json!([restored, chooser]))
        .unwrap();
    engine.call("concede", json!([s, seats[0]])).unwrap();
    assert_eq!(
        engine.call("getGameOver", json!([s])).unwrap()["winners"][0],
        seats[1]
    );
    assert_eq!(
        engine.call("getGameOver", json!([id])).unwrap(),
        Value::Null
    );
    let object = &view["zones"]["hands"][view["viewerId"].as_str().unwrap()][0]["objectId"];
    assert!(
        engine
            .call("inspectObject", json!([id, object, chooser]))
            .unwrap()
            .is_object()
    );
    assert!(
        engine
            .call("inspectObject", json!([id, object]))
            .unwrap()
            .is_null()
    );
    let reason = engine
        .call("explainLegality", json!([id, chooser, act]))
        .unwrap();
    assert_eq!(reason["legal"], true);
    assert!(
        engine
            .call("previewAutoTap", json!([id,chooser,{"generic":1}]))
            .unwrap()
            .is_array()
    );
    assert!(
        engine
            .call("previewAutoTap", json!([id,chooser,{"infinite":1}]))
            .is_err()
    );
    engine
        .call("submitAction", json!([id, chooser, act]))
        .unwrap();
    assert!(
        engine
            .call("submitAction", json!([id, chooser, act]))
            .is_err()
    );
    for _ in 0..512 {
        let r = engine.call("botStep", json!([id, u64::MAX])).unwrap();
        if !r["gameOver"].is_null() {
            break;
        }
    }
    assert!(engine.call("getGameOver", json!([id])).unwrap().is_object());
    let hash = engine
        .call("getPlayerView", json!([id, "SPECTATOR"]))
        .unwrap()["stateHash"]
        .clone();
    let log = engine.call("exportReplayLog", json!([id])).unwrap();
    assert_eq!(
        engine.call("loadReplayLog", json!([log, 0])).unwrap()["appliedActions"],
        0
    );
    assert_eq!(
        engine.call("loadReplayLog", json!([log])).unwrap()["stateHash"],
        hash
    );
}

#[test]
fn req_nfr_002_invalid_wire_values_fail_closed() {
    let mut e = Engine::new();
    for (method, args) in [
        ("notAnOperation", json!([])),
        ("concede", json!([0, {}])),
        ("getPlayerView", json!([null, 1])),
        (
            "submitAction",
            json!([0,1,{"requestId":1,"response":{"passPriority":0}}]),
        ),
        ("getPendingChoice", json!({})),
        ("registerCardDefinitions", json!([[{}]])),
        ("registerCardOverrides", json!([[{"change":"testsOnly"}]])),
    ] {
        assert!(e.call(method, args).is_err(), "{method}");
    }
    assert!(e.export("bad", 1).is_err());
    for n in 0..128 {
        let bytes = (0..n)
            .map(|i| ((i * 73 + n * 41) % 256) as u8)
            .collect::<Vec<_>>();
        for method in [
            "loadReplayLog",
            "deserializeState",
            "registerCardDatabase",
            "other",
        ] {
            assert!(e.bytes(method, &bytes).is_err(), "{method}");
        }
    }
}

#[test]
fn req_nfr_002_all_payloads_have_a_portable_representation() {
    use fineprint_core::choice::{
        AllowedValues, ChoiceOption, ChoiceOptions, ChoicePayload as P, ChoiceReason, ChoiceTarget,
        ChoiceType, OrderDestination, PendingChoiceRequest, TargetSlot,
    };
    let p = PlayerId::new(1);
    let o = ObjectId::new(u64::MAX);
    let t = ChoiceTarget::Object(o);
    let entries = [
        P::PriorityAction {
            can_pass: true,
            can_propose_shortcut: false,
            actions: vec![ChoiceResponse::PlayLand {
                object: o,
                face_index: 0,
            }],
        },
        P::ChooseModes {
            labels: vec![],
            repeats_allowed: false,
            mode_costs: vec![],
        },
        P::ChooseCostsAndX {
            alternative_costs: vec![],
            additional_costs: vec![],
            x_range: None,
            symbol_slots: vec![],
            harmonize_candidates: vec![o],
        },
        P::ChooseTargets {
            slots: vec![TargetSlot {
                min: 0,
                max: 1,
                legal: vec![t],
                current: vec![],
            }],
            may_keep_illegal: false,
        },
        P::DivideValue {
            total: 1,
            recipients: vec![(ChoiceTarget::Player(p), 1)],
        },
        P::PayManaAndCosts {
            locked_total: "".into(),
            methods: vec![("tap".into(), vec![o])],
            mana_abilities: vec![(o, "m".into())],
            auto_pay: true,
            optional: false,
            cancellable: true,
        },
        P::DeclareAttackers {
            attackers: vec![(o, vec![t])],
            max_requirements: 1,
        },
        P::DeclareBlockers {
            blockers: vec![(o, vec![o], 1)],
        },
        P::OrderSimultaneousTriggers { triggers: vec![] },
        P::ChooseOptionalTrigger {
            description: "optional".into(),
        },
        P::ChooseReplacementEffect {
            event: "test".into(),
            effects: vec![],
        },
        P::SelectObjectsFromZone {
            candidates: vec![o],
        },
        P::OrderCards {
            cards: vec![o],
            destinations: vec![OrderDestination::Top],
        },
        P::ChoosePlayer { players: vec![p] },
        P::ChooseOptionOrValue {
            option_type: "x".into(),
            allowed: AllowedValues::Range,
        },
        P::ChooseCardName,
        P::ChooseUntapSet {
            permanents: vec![o],
        },
        P::ShortcutResponse { sequence: vec![] },
        P::MulliganDecision {
            hand: vec![o],
            mulligans_taken: 0,
            to_bottom: 0,
        },
        P::PregameAction { eligible: vec![o] },
    ];
    assert_eq!(entries.len(), ChoiceType::ALL.len());
    for (expected, payload) in ChoiceType::ALL.into_iter().zip(entries) {
        let q = PendingChoiceRequest {
            choice_type: payload.choice_type(),
            payload,
            chooser: p,
            request_id: RequestId::new(u64::MAX),
            reason: ChoiceReason {
                cr: "".into(),
                source: Some(o),
            },
            min: 0,
            max: 1,
            hidden: true,
            reveal_to: vec![p],
            default_on_timeout: ChoiceResponse::PassPriority,
            options: ChoiceOptions::Enumerated(vec![
                ChoiceOption::Object(o),
                ChoiceOption::Player(p),
                ChoiceOption::Text("x".into()),
                ChoiceOption::Number(-5),
                ChoiceOption::Mode(1),
                ChoiceOption::Yes,
                ChoiceOption::No,
            ]),
        };
        let wire = choice::request(&q);
        assert_eq!(wire["choiceType"], expected.as_str());
        assert_eq!(wire["requestId"], u64::MAX);
        assert_eq!(wire["options"]["enumerated"][0]["object"], u64::MAX);
        assert_eq!(wire["defaultOnTimeout"], "passPriority");
        if expected == ChoiceType::PriorityAction {
            assert_eq!(wire["payload"]["actions"][0]["playLand"]["face_index"], 0);
        }
    }
}

#[test]
fn req_net_004_binding_forwards_projected_events() {
    let (mut engine, cfg, _) = vector();
    let id = engine.call("createMatch", json!([cfg, 11])).unwrap();
    let events = engine
        .call("getDomainEvents", json!([id, "SPECTATOR"]))
        .unwrap();
    assert!(
        events
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "CardsDrawnEvent")
    );
    assert!(!events.to_string().contains("OBJ_"));
    let q = engine.call("getPendingChoice", json!([id])).unwrap();
    let seat = &q["chooser"];
    let private = engine.call("getDomainEvents", json!([id, seat])).unwrap();
    assert!(private.to_string().contains("OBJ_"));
    let step = engine.call("submitTimeout", json!([id, seat])).unwrap();
    assert_eq!(
        step["domainEvents"],
        engine.call("getDomainEvents", json!([id, seat])).unwrap()
    );
}

#[test]
fn req_api_004_host_portable_fork() {
    let (mut e, mut cfg, cards) = vector();
    cfg["format"]["deckListsOpen"] = json!(false);
    let s = e.call("createMatch", json!([cfg, 10])).unwrap();
    let id = cards[0]["cardDefId"].as_str().unwrap();
    let opts = json!({"determinizeFor":"PLAYER_1","forkSalt":u64::MAX,"unknownCardPrior":{"lists":{"PLAYER_2":{(id):8}}}});
    let f = e.call("forkMatch", json!([s, opts])).unwrap();
    assert_ne!(f, s);
    assert!(
        e.call("forkMatch", json!([s,{"determinizeFor":1}]))
            .is_err()
    );
    assert!(e.call("forkMatch", json!([s,{"determinizeFo":1}])).is_err());
    assert!(
        e.call(
            "forkMatch",
            json!([s,{"unknownCardPrior":{"lists":{"1":{},"PLAYER_1":{}}}}])
        )
        .is_err()
    );
}

#[test]
fn req_api_002_shortcut_binding() {
    let (mut e, cfg, _) = vector();
    let id = e.call("createMatch", json!([cfg, 17])).unwrap();
    for _ in 0..10 {
        let q = e.call("getPendingChoice", json!([id])).unwrap();
        let p = &q["chooser"];
        if q["payload"]["canProposeShortcut"] == true {
            let proposal = json!({"sequence":[{"player":p,"response":"passPriority"}]});
            let result = e.call("proposeShortcut", json!([id, p, proposal])).unwrap();
            let r = &result["pending"];
            assert_eq!(r["choiceType"], "SHORTCUT_RESPONSE");
            assert_ne!(&r["chooser"], p);
            let step = e
                .call(
                    "submitAction",
                    json!([id,r["chooser"],{"requestId":r["requestId"],"response":"accept"}]),
                )
                .unwrap();
            assert!(
                step["domainEvents"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v["type"] == "ShortcutAppliedEvent" && v["iterations"] == 1)
            );
            return;
        }
        e.call(
            "submitAction",
            json!([id,p,{"requestId":q["requestId"],"response":q["defaultOnTimeout"]}]),
        )
        .unwrap();
    }
    panic!("expected priority")
}
