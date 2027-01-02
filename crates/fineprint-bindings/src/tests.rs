// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::*;

const ACTIVATED_LAND: &str =
    include_str!("../../../tests/fixtures/cards/lands/mana_land_green.json");
const BASIC_LAND: &str =
    include_str!("../../../tests/fixtures/cards/layers/basic_forest_control.json");

fn vector() -> (Engine, Value, Value) {
    vector_with_land(ACTIVATED_LAND)
}

fn vector_with_land(land: &str) -> (Engine, Value, Value) {
    let mut engine = Engine::default();
    let cards: Vec<Value> = [
        land,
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

/// REQ-API-002, REQ-ING-008: a card browser learns the legality and status of every card at once.
#[test]
fn req_api_002_catalog_lists_every_card() {
    let (mut engine, _, cards) = vector();
    let mut card = cards[0].clone();
    card["cardDefId"] = json!("test.catalog");
    card["supportStatus"] = json!("PARTIAL");
    card["legalities"] =
        json!({"alpha":"BANNED","beta":"RESTRICTED","gamma":"NOT_LEGAL","delta":"LEGAL"});
    let card: CardDefinitionDSL = serde_json::from_value(card).unwrap();
    let report = engine
        .call("registerCardDefinitions", json!([[card.seal().unwrap()]]))
        .unwrap();
    assert_eq!(report["accepted"], json!(["test.catalog"]), "{report}");
    let catalog = engine.call("getCardCatalog", json!([])).unwrap();
    let formats = catalog["formats"].as_array().unwrap();
    let row: Vec<char> = catalog["cards"]["test.catalog"]
        .as_str()
        .unwrap()
        .chars()
        .collect();
    assert_eq!(row.len(), formats.len() + 1);
    let at = |id: &str| row[formats.iter().position(|f| f == id).unwrap()];
    assert_eq!(
        [at("alpha"), at("beta"), at("gamma"), at("delta")],
        ['B', 'R', 'N', 'L']
    );
    assert_eq!(row[formats.len()], 'P');
    assert_eq!(catalog["cards"].as_object().unwrap().len(), 3);
    // A card that doesn't name a format isn't legal there.
    let other = catalog["cards"][cards[1]["cardDefId"].as_str().unwrap()]
        .as_str()
        .unwrap();
    let alpha = formats.iter().position(|f| f == "alpha").unwrap();
    assert_eq!(other.as_bytes()[alpha], b'N');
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
            "updateCardDatabase",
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
                distinct_groups: false,
                constraint: None,
                previous: None,
                groups: Vec::new(),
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
        P::ShortcutResponse {
            sequence: vec![],
            until: None,
        },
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
            assert!(r["payload"].get("until").is_none());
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

// REQ-API-002, REQ-LOOP-001. A proposal can end with the turn, and the other player is told.
#[test]
fn req_api_002_shortcut_until_the_end_of_the_turn() {
    let (mut e, cfg, _) = vector();
    let id = e.call("createMatch", json!([cfg, 17])).unwrap();
    for _ in 0..10 {
        let q = e.call("getPendingChoice", json!([id])).unwrap();
        let p = &q["chooser"];
        if q["payload"]["canProposeShortcut"] == true {
            let sequence = json!([{"player":p,"response":"passPriority"}]);
            let unknown = json!({"sequence":sequence,"until":"NEVER"});
            assert!(e.call("proposeShortcut", json!([id, p, unknown])).is_err());
            let proposal = json!({"sequence":sequence,"until":"END_OF_TURN"});
            let result = e.call("proposeShortcut", json!([id, p, proposal])).unwrap();
            let payload = &result["pending"]["payload"];
            assert_eq!(payload["until"], "END_OF_TURN");
            assert_eq!(payload["sequence"].as_array().unwrap().len(), 1);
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

// REQ-API-001, REQ-API-002, REQ-NET-003. Advice is scoped to the current
// chooser and request. Failed and successful queries leave the session intact.
#[test]
fn choice_advice_rejects_stale_requests_and_other_seats() {
    let (mut engine, cfg, _) = vector();
    let id = engine.call("createMatch", json!([cfg, 42])).unwrap();
    let q = engine.call("getPendingChoice", json!([id])).unwrap();
    assert_eq!(q["choiceType"], "MULLIGAN_DECISION");
    let request = &q["requestId"];
    let chooser = &q["chooser"];
    let players = engine.call("getPlayers", json!([id])).unwrap();
    let other = players
        .as_array()
        .unwrap()
        .iter()
        .find(|p| *p != chooser)
        .unwrap();
    let saved = engine.call("serializeState", json!([id])).unwrap();
    let args = json!([id, chooser, request]);
    for invalid in [
        json!([id, other, request]),
        json!([id, u64::MAX, request]),
        json!([id, "SPECTATOR", request]),
        json!([id, chooser, u64::MAX]),
        json!([u64::MAX, chooser, request]),
    ] {
        assert!(engine.call("choiceAdvice", invalid).is_err());
    }
    let advice = engine.call("choiceAdvice", args.clone()).unwrap();
    assert_eq!(
        advice,
        json!({"passWindow":null, "payment":null, "canMulligan":true, "shown":[]})
    );
    assert_eq!(engine.call("choiceAdvice", args.clone()).unwrap(), advice);
    assert_eq!(engine.call("serializeState", json!([id])).unwrap(), saved);
    assert_eq!(engine.call("getPendingChoice", json!([id])).unwrap(), q);
    let redraw = json!({"requestId":request,"response":"takeMulligan"});
    engine
        .call("submitAction", json!([id, chooser, redraw]))
        .unwrap();
    assert!(engine.call("choiceAdvice", args).is_err());
}

// REQ-API-005, REQ-CAST-001, REQ-NFR-003. Exercise both ordinary intrinsic
// taps and explicit activated abilities through real offered wire actions.
#[test]
fn choice_advice_tracks_priority_and_recommends_only_safe_payments() {
    for (land, window) in [(BASIC_LAND, "mana"), (ACTIVATED_LAND, "abilities")] {
        let (mut engine, mut cfg, _) = vector_with_land(land);
        // Six cards from this eight-card deck guarantee two of each kind.
        cfg["format"]["startingHandSize"] = json!(6);
        let id = engine.call("createMatch", json!([cfg, 42])).unwrap();
        let mut saw_empty = false;
        let mut saw_activation = false;
        let mut saw_taps = false;
        let mut finished = false;
        for _ in 0..128 {
            let q = engine.call("getPendingChoice", json!([id])).unwrap();
            let chooser = &q["chooser"];
            let request = &q["requestId"];
            let before = engine.call("serializeState", json!([id])).unwrap();
            let advice = engine
                .call("choiceAdvice", json!([id, chooser, request]))
                .unwrap();
            assert_eq!(engine.call("serializeState", json!([id])).unwrap(), before);
            let response = match q["choiceType"].as_str().unwrap() {
                "MULLIGAN_DECISION" => json!({"keepHand":{"bottom":[]}}),
                "PRIORITY_ACTION" => {
                    assert!(advice["payment"].is_null());
                    assert_eq!(advice["canMulligan"], false);
                    let actions = q["payload"]["actions"].as_array().unwrap();
                    if let Some(action) = actions
                        .iter()
                        .find(|a| a["playLand"].is_object() || a["initiateCast"].is_object())
                    {
                        assert!(advice["passWindow"].is_null());
                        action.clone()
                    } else {
                        if actions.iter().any(|a| a["activate"].is_object()) {
                            assert_eq!(advice["passWindow"], window);
                            saw_activation = true;
                        } else {
                            assert_eq!(advice["passWindow"], "empty");
                            saw_empty = true;
                        }
                        json!("passPriority")
                    }
                }
                "PAY_MANA_AND_COSTS" => {
                    assert!(advice["passWindow"].is_null());
                    let payment = &advice["payment"];
                    if window == "abilities" {
                        assert!(payment.is_null(), "non-intrinsic payment needs user input");
                        finished = true;
                        break;
                    }
                    let pay = &payment["payCosts"];
                    assert_eq!(pay["methods"], json!([]));
                    if saw_taps {
                        assert_eq!(pay["auto_pay"], true);
                        assert_eq!(pay["mana_abilities"], json!([]));
                        finished = true;
                    } else {
                        assert_eq!(pay["auto_pay"], false);
                        let pairs = pay["mana_abilities"].as_array().unwrap();
                        assert_eq!(pairs.len(), 2);
                        assert_ne!(pairs[0][0], pairs[1][0]);
                        let offered = q["payload"]["manaAbilities"].as_array().unwrap();
                        assert!(pairs.iter().all(|pair| offered.contains(pair)));
                        saw_taps = true;
                    }
                    payment.clone()
                }
                _ => q["defaultOnTimeout"].clone(),
            };
            let action = json!({"requestId":request,"response":response});
            engine
                .call("submitAction", json!([id, chooser, action]))
                .unwrap();
            if finished {
                break;
            }
        }
        assert!(saw_empty && saw_activation && finished, "{window}");
        assert_eq!(saw_taps, window == "mana");
    }
}

// REQ-API-002, CR 103.5. After a free multiplayer redraw, the number taken
// can reach the hand size while the binding still offers a legal redraw.
#[test]
fn choice_advice_matches_legality_after_a_free_mulligan() {
    let (mut engine, cfg, _) = vector();
    let formats = engine.call("getFormats", json!([])).unwrap();
    let mut format = formats
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["formatId"] == "multiplayer")
        .unwrap()
        .clone();
    format["banlistRef"] = Value::Null;
    format["deck"]["minMain"] = json!(8);
    format["startingHandSize"] = json!(2);
    let deck = &cfg["decks"][0];
    let config = json!({"format":format, "decks":[deck,deck,deck]});
    let id = engine.call("createMatch", json!([config, 42])).unwrap();
    let mut saw_free = false;
    for _ in 0..12 {
        let q = engine.call("getPendingChoice", json!([id])).unwrap();
        assert_eq!(q["choiceType"], "MULLIGAN_DECISION");
        let chooser = &q["chooser"];
        let request = &q["requestId"];
        let action = json!({"requestId":request,"response":"takeMulligan"});
        let advice = engine
            .call("choiceAdvice", json!([id, chooser, request]))
            .unwrap();
        let legality = engine
            .call("explainLegality", json!([id, chooser, action]))
            .unwrap();
        assert_eq!(advice["canMulligan"], legality["legal"]);
        if q["payload"]["mulligansTaken"] == 2 {
            assert_eq!(advice["canMulligan"], true);
            saw_free = true;
        }
        if legality["legal"] == false {
            assert!(saw_free);
            return;
        }
        engine
            .call("submitAction", json!([id, chooser, action]))
            .unwrap();
    }
    panic!("expected to reach a request with no legal redraw");
}

/// A free sorcery `test.maker` that creates an inline token and then carries out `rest`.
fn token_maker(rest: &[Value]) -> CardDefinitionDSL {
    let mut effect = vec![json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},
        "inline":{"name":"Thing","cardTypes":["Artifact"]}})];
    effect.extend_from_slice(rest);
    let mut maker: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"
    ))
    .unwrap();
    maker["cardDefId"] = json!("test.maker");
    let face = &mut maker["faces"][0];
    for (key, value) in [
        ("cardTypes", json!(["Sorcery"])),
        ("subtypes", json!([])),
        ("manaCost", json!("{0}")),
        (
            "abilities",
            json!([{"kind":"SPELL","abilityId":"run","effect":effect}]),
        ),
    ] {
        face[key] = value;
    }
    let face = face.as_object_mut().unwrap();
    face.remove("power");
    face.remove("toughness");
    let maker: CardDefinitionDSL = serde_json::from_value(maker).unwrap();
    maker.seal().unwrap()
}

/// Answers `steps` requests of the session and casts what is offered.
fn cast_offered(engine: &mut Engine, id: &Value, steps: usize) {
    for _ in 0..steps {
        let q = engine.call("getPendingChoice", json!([id])).unwrap();
        let offered = q["payload"]["actions"].as_array().and_then(|actions| {
            let cast = |a: &&Value| a.get("initiateCast").is_some();
            actions.iter().find(cast)
        });
        let response = offered.unwrap_or(&q["defaultOnTimeout"]);
        let answer = json!({"requestId":q["requestId"],"response":response});
        engine
            .call("submitAction", json!([id, q["chooser"], answer]))
            .unwrap();
    }
}

/// REQ-API-005, REQ-API-002: the log of a match that created inline tokens loads through the
/// binding, which reports what a prefix has not confirmed as `unconfirmedDefinitions`.
#[test]
fn req_api_005_replay_with_inline_tokens() {
    let maker = token_maker(&[]);
    let (mut engine, mut cfg, _) = vector();
    let r = engine
        .call("registerCardDefinitions", json!([[maker]]))
        .unwrap();
    assert_eq!(r["accepted"], json!(["test.maker"]));
    cfg["format"]["deck"]["maxCopies"] = json!(8);
    for deck in cfg["decks"].as_array_mut().unwrap() {
        deck["main"] = json!([{"cardDefId":"test.maker","count":8}]);
    }
    let id = engine.call("createMatch", json!([cfg, 5])).unwrap();
    cast_offered(&mut engine, &id, 20);
    let log = engine.call("exportReplayLog", json!([id])).unwrap();
    let bytes: Vec<u8> = decode(log.clone()).unwrap();
    let pins = ReplayLog::decode(&bytes).unwrap().header.definition_hashes;
    let derived: Vec<_> = pins.keys().filter(|id| *id != "test.maker").collect();
    assert_eq!(derived.len(), 1, "{derived:?}");
    let full = engine.call("loadReplayLog", json!([log])).unwrap();
    assert!(full["session"].is_u64(), "{full}");
    assert_eq!(full["drift"], json!([]));
    assert_eq!(full["unconfirmedDefinitions"], json!([]));
    assert_eq!(full["unpinnedDefinitions"], json!([]));
    assert_eq!(full["appliedActions"], 20);
    let start = engine.call("loadReplayLog", json!([log, 0])).unwrap();
    assert!(start["session"].is_u64(), "{start}");
    assert_eq!(start["unconfirmedDefinitions"], json!(derived));
    assert_eq!(start["unpinnedDefinitions"], json!([]));
    // Without the card that holds the template.
    let refused = Engine::new().call("loadReplayLog", json!([log])).unwrap();
    assert!(refused["session"].is_null());
    assert_eq!(refused["drift"].as_array().unwrap().len(), 1);
    assert_eq!(refused["unconfirmedDefinitions"], json!([]));
    assert_eq!(refused["unpinnedDefinitions"], json!([]));
}

/// REQ-API-005, REQ-ZONE-002: `unpinnedDefinitions` lists a definition that the replayed match made,
/// that the current game doesn't have, and that an older log doesn't pin.
#[test]
fn req_api_005_replay_lists_unpinned_definitions() {
    let start = json!({"op":"NATIVE_EFFECT","id":"native.subgame.start","version":1,"params":{}});
    let (mut engine, mut cfg, _) = vector();
    let r = engine
        .call("registerCardDefinitions", json!([[token_maker(&[start])]]))
        .unwrap();
    assert_eq!(r["accepted"], json!(["test.maker"]));
    cfg["format"]["formatId"] = json!("subgame");
    cfg["format"]["deck"]["maxCopies"] = json!(20);
    for deck in cfg["decks"].as_array_mut().unwrap() {
        deck["main"] = json!([{"cardDefId":"test.maker","count":20}]);
    }
    let id = engine.call("createMatch", json!([cfg, 5])).unwrap();
    for steps in 0.. {
        assert!(steps < 40, "no subgame started");
        cast_offered(&mut engine, &id, 1);
        let q = engine.call("getPendingChoice", json!([id])).unwrap();
        if q["reason"]["cr"].as_str().unwrap().starts_with("Subgame ") {
            break;
        }
    }
    let log = engine.call("exportReplayLog", json!([id])).unwrap();
    let full = engine.call("loadReplayLog", json!([log])).unwrap();
    assert_eq!(full["unpinnedDefinitions"], json!([]));
    let mut old = ReplayLog::decode(&decode::<Vec<u8>>(log).unwrap()).unwrap();
    let pins = &mut old.header.definition_hashes;
    let token = pins.keys().find(|id| *id != "test.maker").unwrap().clone();
    pins.remove(&token);
    let bytes = old.encode().unwrap();
    let loaded = engine.call("loadReplayLog", json!([bytes])).unwrap();
    assert!(loaded["session"].is_u64(), "{loaded}");
    assert_eq!(loaded["drift"], json!([]));
    assert_eq!(loaded["unpinnedDefinitions"], json!([token]));
    assert_eq!(loaded["unconfirmedDefinitions"], json!([]));
}

#[test]
fn req_ing_014_database_import_in_steps() {
    use fineprint_core::api::artifact::{CardUpdate, CompiledDatabase, Printings};
    let (_, _, cards) = vector();
    let cards: BTreeMap<String, CardDefinitionDSL> = cards
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let mut d: CardDefinitionDSL = serde_json::from_value(c.clone()).unwrap();
            d.source.rules_baseline = fineprint_core::format::RULES_BASELINE.into();
            (d.card_def_id.clone(), d.seal().unwrap())
        })
        .collect();
    let encode = |cards| {
        CompiledDatabase::encode(
            cards,
            &Printings::new(),
            &BTreeMap::new(),
            BTreeMap::new(),
            |_| Ok(Vec::new()),
        )
        .unwrap()
    };
    let bytes = encode(&cards);
    let total = |e: &mut Engine| {
        e.call("getEngineInfo", json!([])).unwrap()["cardCoverage"]["cardsTotal"].clone()
    };
    let mut e = Engine::new();
    assert!(e.call("continueCardDatabase", json!([1])).is_err());
    assert!(e.call("configureCardDatabase", json!([{}])).is_err());
    let mut run = |options: Value| {
        let first = e.bytes("beginCardDatabase", &bytes).unwrap();
        assert_eq!(first["step"], "VERIFY");
        assert_eq!(first["total"], bytes.len());
        assert!(
            e.call("configureCardDatabase", json!([{"other": 1}]))
                .is_err()
        );
        e.call("configureCardDatabase", json!([options])).unwrap();
        loop {
            let step = e.call("continueCardDatabase", json!([1])).unwrap();
            if step["step"] == "DONE" {
                assert_eq!(total(&mut e), 2);
                assert!(e.call("continueCardDatabase", json!([1])).is_err());
                return step;
            }
            assert!(step["report"].is_null() && step["receipt"].is_null());
        }
    };
    let full = run(json!({"threads": 2}));
    assert_eq!(full["report"]["accepted"].as_array().unwrap().len(), 2);
    assert_eq!(full["steps"].as_array().unwrap().len(), 6);
    let quick = run(json!({"receipt": full["receipt"], "omitAccepted": true}));
    assert_eq!(quick["steps"], json!(["VERIFY", "READ", "FINISH", "DONE"]));
    assert_eq!(quick["report"]["accepted"], json!([]));
    assert_eq!(quick["report"]["acceptedCount"], 2);
    assert_eq!(quick["receipt"], full["receipt"]);

    // A cancelled or failed import leaves the engine as it was.
    let mut e = Engine::new();
    e.bytes("beginCardDatabase", &bytes).unwrap();
    e.call("cancelCardDatabase", json!([])).unwrap();
    assert!(e.call("continueCardDatabase", json!([1])).is_err());
    let mut damaged = bytes.clone();
    *damaged.last_mut().unwrap() ^= 1;
    e.bytes("beginCardDatabase", &damaged).unwrap();
    assert!(e.call("continueCardDatabase", json!([1000])).is_err());
    assert!(e.call("continueCardDatabase", json!([1])).is_err());
    assert_eq!(total(&mut e), 0);

    // REQ-ING-017. An update goes in before the first step, and the client gets the new file.
    let mut newer = cards.clone();
    let (id, d) = newer.iter_mut().next().unwrap();
    d.faces[0].name.push_str(" Renewed");
    let (id, name) = (id.clone(), d.faces[0].name.clone());
    *d = d.clone().seal().unwrap();
    let newer = encode(&newer);
    let update = CardUpdate::between(&newer, &[&bytes]).unwrap().unwrap();
    assert!(e.bytes("updateCardDatabase", &update).is_err());
    assert!(e.export("cardDatabase", 0).is_err());
    let first = e.bytes("beginCardDatabase", &bytes).unwrap();
    assert!(first["update"].is_null() && first["setAside"].is_null());
    assert_eq!(e.export("cardDatabase", 0).unwrap(), bytes);
    assert!(e.bytes("updateCardDatabase", &bytes).is_err());
    e.call(
        "configureCardDatabase",
        json!([{"receipt": full["receipt"]}]),
    )
    .unwrap();
    let step = e.bytes("updateCardDatabase", &update).unwrap();
    assert_eq!(
        step["update"],
        json!({"replaced": 1, "added": 0, "current": 0, "kept": 0})
    );
    let renewed = e.export("cardDatabase", 0).unwrap();
    assert_ne!(renewed, bytes);
    let done = loop {
        let step = e.call("continueCardDatabase", json!([1000])).unwrap();
        if step["step"] == "DONE" {
            break step;
        }
        assert!(e.export("cardDatabase", 0).is_err() || step["step"] == "VERIFY");
    };
    assert_eq!(done["setAside"], json!([]));
    assert_eq!(done["update"], step["update"]);
    let card = e.call("getCardDefinition", json!([id])).unwrap();
    assert_eq!(card["faces"][0]["name"], name);
    e.bytes("beginCardDatabase", &renewed).unwrap();
    let again = e.bytes("updateCardDatabase", &update).unwrap();
    assert_eq!(
        again["update"],
        json!({"replaced": 0, "added": 0, "current": 1, "kept": 0})
    );
    assert_eq!(e.export("cardDatabase", 0).unwrap(), renewed);
}
