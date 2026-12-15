// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Play the synthetic demo mechanics exclusively through the public API.
use super::test_support::{P1, P2, config, deck_of, defs, scripted};
use super::{IRulesEngine, MatchSessionId, PlayerAction, RulesEngine};
use crate::choice::{ChoicePayload, ChoiceResponse as Answer, ChoiceTarget};
use crate::events::{ExecutedEvent, GameEvent, Outcome, ZoneChangeCause};
use crate::format::TimeoutPolicy;
use crate::view::{RedactedGameStateView, Viewer};
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::json;

fn card(bytes: &[u8]) -> CardDefinitionDSL {
    CardDefinitionDSL::from_json(bytes).expect("fixture")
}
fn free(mut d: CardDefinitionDSL) -> CardDefinitionDSL {
    d.faces[0].mana_cost = Some(ManaCostDSL::parse("{0}").expect("mana"));
    d
}
fn builder() -> CardDefinitionDSL {
    free(card(include_bytes!(
        "../../../../tests/fixtures/cards/demo/drone_builder.json"
    )))
}
fn token() -> CardDefinitionDSL {
    card(include_bytes!(
        "../../../../tests/fixtures/cards/demo/drone_token.json"
    ))
}
fn modal() -> CardDefinitionDSL {
    free(card(include_bytes!(
        "../../../../tests/fixtures/cards/demo/modal_guard.json"
    )))
}

struct Game {
    engine: RulesEngine,
    id: MatchSessionId,
    events: Vec<ExecutedEvent>,
}
impl Game {
    fn new(deck: Vec<(CardDefinitionDSL, u32)>, extra: Vec<CardDefinitionDSL>) -> Self {
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.format.deck.max_copies = 12;
        cfg.format.starting_hand_size = 5;
        cfg.starting_player = Some(P1);
        cfg.decks[0].main.clear();
        let mut registry = extra;
        for (def, n) in deck {
            cfg.decks[0].main.extend(deck_of(&def.card_def_id, n).main);
            registry.push(def.seal().expect("seal"));
        }
        cfg.decks[1].main[0].count = 12;
        registry.push(defs().remove(1));
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(registry);
        assert!(report.rejected.is_empty(), "{report:?}");
        let id = engine.create_match(cfg, 17).expect("create");
        Self {
            engine,
            id,
            events: vec![],
        }
    }
    fn view(&self) -> RedactedGameStateView {
        self.engine
            .get_player_view(self.id, Viewer::Player(P1))
            .expect("view")
    }
    fn restore(&mut self) {
        let bytes = self.engine.serialize_state(self.id).expect("serialize");
        let mut fresh = RulesEngine::new();
        let id = fresh.deserialize_state(&bytes).expect("restore");
        assert_eq!(fresh.serialize_state(id).expect("reserialize"), bytes);
        assert_eq!(
            fresh.get_pending_choice(id).expect("choice"),
            self.engine.get_pending_choice(self.id).expect("pending")
        );
        assert_eq!(
            fresh
                .get_player_view(id, Viewer::Player(P1))
                .expect("restored")
                .state_hash,
            self.view().state_hash
        );
        self.id = id;
        self.engine = fresh;
    }
    fn submit(&mut self, response: Answer) {
        let request = self
            .engine
            .get_pending_choice(self.id)
            .expect("pending")
            .expect("request");
        let result = self
            .engine
            .submit_action(
                self.id,
                request.chooser,
                PlayerAction::Respond {
                    request_id: request.request_id,
                    response,
                },
            )
            .unwrap_or_else(|e| panic!("{request:?}: {e:?}"));
        self.events.extend(result.events);
    }
    fn step(&mut self) {
        let PlayerAction::Respond { response, .. } =
            scripted(&self.engine, self.id).expect("step").1;
        self.submit(response);
    }
    fn until(&mut self, done: impl Fn(&RedactedGameStateView) -> bool) {
        for _ in 0..120 {
            if done(&self.view()) {
                return;
            }
            self.step();
        }
        panic!("missing expected game state");
    }
    fn offered(&mut self, want: impl Fn(&Answer) -> bool) -> Answer {
        for _ in 0..100 {
            let req = self
                .engine
                .get_pending_choice(self.id)
                .expect("session")
                .expect("request");
            if req.chooser == P1
                && let ChoicePayload::PriorityAction { actions, .. } = req.payload
                && let Some(a) = actions.iter().find(|a| want(a))
            {
                return a.clone();
            }
            self.step();
        }
        panic!("action unavailable");
    }
    fn cast(&mut self, index: u32) {
        let a =
            self.offered(|a| matches!(a,Answer::InitiateCast{face_index,..} if *face_index==index));
        self.submit(a);
    }
    fn invalid(&mut self, response: Answer) {
        let req = self
            .engine
            .get_pending_choice(self.id)
            .expect("session")
            .expect("request");
        let before = self.engine.serialize_state(self.id).expect("before");
        assert!(
            self.engine
                .submit_action(
                    self.id,
                    req.chooser,
                    PlayerAction::Respond {
                        request_id: req.request_id,
                        response
                    }
                )
                .is_err()
        );
        assert_eq!(before, self.engine.serialize_state(self.id).expect("after"));
    }
}

/// REQ-API-001, REQ-API-002. Token references survive a fresh-engine restore
/// before creation, and an individual token receives a distinct object and card.
/// REQ-API-002. CR 701.7a, 111.3.
#[test]
fn req_api_001_demo_token() {
    let mut g = Game::new(vec![(builder(), 5)], vec![token()]);
    g.cast(0);
    g.until(|v| v.zones.battlefield.len() == 1);
    g.restore();
    g.until(|v| v.zones.battlefield.len() == 2);
    let board = g.view().zones.battlefield;
    let drone = board
        .iter()
        .find(|o| o.card_def_id.as_deref() == Some("test.drone_token"))
        .expect("token");
    assert_eq!(
        drone
            .evaluated_characteristics
            .as_ref()
            .expect("token face")
            .toughness,
        Some(1)
    );
    assert_ne!(board[0].card_id, board[1].card_id);
    assert_ne!(board[0].object_id, board[1].object_id);
    assert!(g.events.iter().any(|e|matches!(e.outcome,Outcome::TokenCreated{object} if drone.object_id==format!("OBJ_{}",object.get()))));
    g.restore();
}

/// REQ-API-002. Inline creation applies count, enters-tapped and counter modifiers.
/// REQ-API-002. CR 701.7a, 111.3.
#[test]
fn req_api_002_inline_tokens() {
    let mut d = builder();
    d.faces[0].abilities[0]=serde_json::from_value(json!({
        "kind":"TRIGGERED","abilityId":"make","trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[{"op":"CREATE_TOKEN","inline":{"cardTypes":["Creature"],"power":2,"toughness":3,"colors":["blue"],"abilities":["Flying"]},"count":{"LITERAL":2},"modifiers":{"tapped":true,"counters":{"charge":2}}}]
    })).expect("trigger");
    let mut g = Game::new(vec![(d, 5)], vec![]);
    g.cast(0);
    g.until(|v| v.zones.battlefield.len() == 3);
    let board = g.view().zones.battlefield;
    let tokens: Vec<_> = board.iter().filter(|o| o.status.tapped).collect();
    assert_eq!(tokens.len(), 2);
    for t in &tokens {
        assert_eq!(t.counters.get("charge"), Some(&2));
        assert_eq!(
            t.evaluated_characteristics.as_ref().expect("face").power,
            Some(2)
        );
    }
    assert_ne!(tokens[0].card_id, tokens[1].card_id);
    assert_eq!(tokens[0].card_def_id, tokens[1].card_def_id);
    g.restore();
}

/// REQ-API-001. Second chapter may be reached by the ordinary turn action
/// or by activating the permanent. Both routes defer sacrifice until resolution.
/// REQ-API-002. CR 715.2b, 715.3c, 715.4.
#[test]
fn req_api_001_demo_chapters() {
    for activate in [true, false] {
        let saga = free(card(include_bytes!(
            "../../../../tests/fixtures/cards/demo/lore_draw.json"
        )));
        let mut g = Game::new(vec![(saga, 12)], vec![]);
        g.cast(0);
        g.until(|v| !v.zones.battlefield.is_empty());
        assert_eq!(g.view().zones.battlefield[0].counters["lore"], 1);
        g.until(|v| v.zones.hands["PLAYER_1"].len() == 5);
        if activate {
            let a = g.offered(|a| matches!(a,Answer::Activate{ability_id,..} if ability_id=="a0"));
            g.submit(a);
        }
        g.until(|v| {
            v.zones
                .battlefield
                .first()
                .is_some_and(|o| o.counters.get("lore") == Some(&2))
        });
        assert!(g.view().zones.graveyards["PLAYER_1"].is_empty());
        g.restore();
        let count = g.view().zones.hands["PLAYER_1"].len();
        g.until(|v| v.zones.battlefield.is_empty());
        assert_eq!(g.view().zones.hands["PLAYER_1"].len(), count + 1);
        assert_eq!(g.view().zones.graveyards["PLAYER_1"].len(), 1);
        assert!(g.events.iter().any(|e| matches!(
            e.instance.event(),
            GameEvent::ZoneChange {
                cause: ZoneChangeCause::Sacrifice,
                ..
            }
        )));
        g.restore();
    }
}

/// REQ-API-002. An equipment activation can move the same permanent between
/// two creatures. Invalid choices are atomic and departure removes the link.
/// REQ-API-002. CR 702.6a.
#[test]
fn req_api_002_equipment() {
    let mut equip = free(card(include_bytes!(
        "../../../../tests/fixtures/cards/equipment/equipment_plus_1_1.json"
    )));
    let fineprint_dsl::ability::AbilityAST::Activated(a) = &mut equip.faces[0].abilities[2] else {
        panic!("equip")
    };
    a.cost = vec![fineprint_dsl::ability::CostAST::PayMana {
        mana: ManaCostDSL::parse("{0}").expect("free"),
    }];
    let mut unit = defs().remove(0);
    unit.faces[0].abilities=vec![
        serde_json::from_value(json!({"kind":"KEYWORD","abilityId":"open","keyword":"BEGIN_ON_BATTLEFIELD"})).expect("opening"),
        serde_json::from_value(json!({"kind":"ACTIVATED","abilityId":"leave","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],"effect":[{"op":"DESTROY","objects":{"ref":"SELF"}}]})).expect("leave")];
    let mut g = Game::new(vec![(equip, 3), (unit, 2)], vec![]);
    loop {
        let req = g
            .engine
            .get_pending_choice(g.id)
            .expect("session")
            .expect("pregame");
        if let ChoicePayload::PregameAction { eligible } = req.payload {
            g.submit(Answer::SubmitPregame { objects: eligible });
            break;
        }
        g.step();
    }
    g.cast(0);
    g.until(|v| v.zones.battlefield.len() == 3);
    let mut ids = Vec::new();
    for i in 0..2 {
        let action = g.offered(|a| matches!(a,Answer::Activate{ability_id,..} if ability_id=="a2"));
        g.submit(action);
        let req = g
            .engine
            .get_pending_choice(g.id)
            .expect("session")
            .expect("targets");
        let ChoicePayload::ChooseTargets { slots, .. } = req.payload else {
            panic!("targets")
        };
        assert_eq!(slots[0].legal.len(), 2);
        g.invalid(Answer::SelectTargets {
            targets: vec![vec![ChoiceTarget::Player(P2)]],
        });
        let ChoiceTarget::Object(id) = slots[0].legal[i] else {
            panic!("permanent")
        };
        ids.push(id);
        g.submit(Answer::SelectTargets {
            targets: vec![vec![ChoiceTarget::Object(id)]],
        });
        let host = format!("OBJ_{}", id.get());
        g.until(|v| {
            v.zones
                .battlefield
                .iter()
                .any(|o| o.attached_to.as_ref() == Some(&host))
        });
        let board = g.view().zones.battlefield;
        assert_eq!(
            board.iter().filter(|o| !o.attachments.is_empty()).count(),
            1
        );
        assert_eq!(
            board
                .iter()
                .find(|o| o.object_id == host)
                .expect("target")
                .evaluated_characteristics
                .as_ref()
                .expect("equipped creature")
                .power,
            Some(3)
        );
        g.restore();
    }
    assert_eq!(
        g.events
            .iter()
            .filter(|e| matches!(e.instance.event(), GameEvent::Attach { .. }))
            .count(),
        2
    );
    let a=g.offered(|a|matches!(a,Answer::Activate{ability_id,object} if ability_id=="leave" && *object==ids[1]));
    g.submit(a);
    g.until(|v| v.zones.battlefield.len() == 2);
    assert!(
        g.view()
            .zones
            .battlefield
            .iter()
            .all(|o| o.attached_to.is_none() && o.attachments.is_empty())
    );
    assert!(g.events.iter().any(|e| !e.unattached.is_empty()));
}

/// REQ-API-002. Modal faces have independent costs, spell and land actions,
/// and the chosen characteristics survive replay while the object is in play.
/// REQ-API-002. CR 712.8b, 712.8c, 712.10.
#[test]
fn req_api_002_modal_face() {
    let mut d = modal();
    d.faces[1].mana_cost = Some(ManaCostDSL::parse("{1}").expect("cost"));
    d.faces[1].abilities.push(serde_json::from_value(json!({"kind":"ACTIVATED","abilityId":"leave","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],"effect":[{"op":"DESTROY","objects":{"ref":"SELF"}}]})).expect("leave"));
    let land = card(include_bytes!(
        "../../../../tests/fixtures/cards/demo/basic_island.json"
    ));
    let mut g = Game::new(vec![(d, 4), (land, 1)], vec![]);
    let first = g.offered(|a| matches!(a, Answer::InitiateCast { face_index: 0, .. }));
    let Answer::InitiateCast { object, .. } = first else {
        panic!("front")
    };
    for face_index in [1, 2] {
        g.invalid(Answer::InitiateCast {
            object,
            face_index,
            cast_mode: "NORMAL".into(),
        });
    }
    g.submit(first);
    g.until(|v| v.zones.battlefield.len() == 1);
    assert_eq!(
        g.view().zones.battlefield[0]
            .evaluated_characteristics
            .as_ref()
            .expect("front")
            .toughness,
        Some(1)
    );
    let play = g.offered(|a| matches!(a, Answer::PlayLand { .. }));
    g.submit(play);
    let mana = g.offered(
        |a| matches!(a,Answer::Activate{ability_id,..} if ability_id.starts_with("intrinsic:")),
    );
    g.submit(mana);
    g.cast(1);
    g.until(|v| !v.zones.stack.is_empty());
    let stack = g.view().zones.stack;
    let face = stack[0].evaluated_characteristics.as_ref().expect("back");
    assert_eq!((face.toughness, face.mana_value), (Some(4), 1));
    g.restore();
    g.until(|v| v.zones.battlefield.len() == 3);
    assert!(g.view().zones.battlefield.iter().any(|o| {
        o.evaluated_characteristics
            .as_ref()
            .is_some_and(|c| c.toughness == Some(4))
    }));
    let leave = g.offered(|a| matches!(a,Answer::Activate{ability_id,..} if ability_id=="leave"));
    g.submit(leave);
    g.until(|v| v.zones.battlefield.len() == 2);
    assert_eq!(
        g.view().zones.graveyards["PLAYER_1"][0]
            .evaluated_characteristics
            .as_ref()
            .expect("reset")
            .toughness,
        Some(1)
    );
    g.restore();
}

/// REQ-API-002. CR 712.9.
#[test]
fn req_api_002_modal_land() {
    let mut d = modal();
    let back = &mut d.faces[1];
    back.card_types = vec!["Land".into()];
    back.subtypes = vec!["Island".into()];
    back.mana_cost = None;
    back.power = None;
    back.toughness = None;
    let mut g = Game::new(vec![(d, 5)], vec![]);
    let land = g.offered(|a| matches!(a, Answer::PlayLand { face_index: 1, .. }));
    let Answer::PlayLand { object, .. } = land else {
        panic!("land")
    };
    g.invalid(Answer::PlayLand {
        object,
        face_index: 0,
    });
    g.submit(land);
    g.restore();
    let face = g
        .view()
        .zones
        .battlefield
        .remove(0)
        .evaluated_characteristics
        .expect("land");
    assert!(
        face.card_types
            .iter()
            .any(|t| t.eq_ignore_ascii_case("Land"))
    );
    let mana = g
        .offered(|a| matches!(a,Answer::Activate{ability_id,..} if ability_id=="intrinsic:Island"));
    g.submit(mana);
    assert!(g.view().zones.battlefield[0].status.tapped);
}

/// REQ-DSL-010, REQ-API-001/002. A synthetic enters trigger asks both
/// seats in turn order. A restored engine must resume at each nested choice.
#[test]
fn req_api_002_flow_choices_across_seats() {
    let mut d = builder();
    let seat = json!({"ref":"BOUND","var":"$seat"});
    let controller = json!({"ref":"CONTROLLER"});
    let gain = json!({"op":"GAIN_LIFE","player":controller,"amount":{"MEMORY":"votes"}});
    let first = json!({"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"round"},"rhs":{"LITERAL":1}});
    d.faces[0].abilities[0]=serde_json::from_value(json!({
        "kind":"TRIGGERED","abilityId":"flow",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[
           {"op":"REMEMBER","into":"MEMORY","key":"round","value":{"LITERAL":1}},
           {"op":"IF","cond":first,"then":[
              {"op":"REPEAT_WHILE","cond":first,"maxIter":1,"body":[
                 {"op":"REMEMBER","into":"MEMORY","key":"round","value":{"LITERAL":2}}
              ]}
           ]},
           {"op":"FOR_EACH","iterator":{"players":"ALL_PLAYERS"},"bind":"$seat","body":[
              {"op":"MAY","player":seat,"body":[
                 {"op":"REPEAT","times":{"MEMORY":"round"},"body":[
                    {"op":"GAIN_LIFE","player":seat,"amount":{"LITERAL":1}}
                 ]}
              ]}
           ]},
           {"op":"VOTE","voters":{"players":"ALL_PLAYERS"},"choice":{"chooser":controller,"kind":"YES_NO"},"store":"votes"},
           {"op":"CHOOSE_MODE","chooser":controller,"min":1,"max":1,"modes":[
              {"id":"single","effect":[gain]},
              {"id":"double","effect":[gain,gain]}
           ]},
           {"op":"UNLESS","payer":controller,"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],"body":[gain]}
        ]
    })).expect("trigger");
    let mut g = Game::new(vec![(d, 12)], vec![]);
    g.cast(0);
    for _ in 0..50 {
        let request = g
            .engine
            .get_pending_choice(g.id)
            .expect("pending")
            .expect("request");
        if matches!(request.payload, ChoicePayload::ChooseOptionalTrigger { .. }) {
            break;
        }
        g.step();
    }
    for (player, answer) in [
        (P1, Answer::No),
        (P2, Answer::Yes),
        (P1, Answer::Yes),
        (P2, Answer::No),
        (P1, Answer::SelectModes { modes: vec![1] }),
        (P1, Answer::DeclineOptionalPayment),
    ] {
        let request = g
            .engine
            .get_pending_choice(g.id)
            .expect("pending")
            .expect("request");
        assert_eq!(request.chooser, player);
        g.invalid(Answer::PassPriority);
        g.restore();
        g.submit(answer);
    }
    let v = g.view();
    assert_eq!(v.players[0].life, 26);
    assert_eq!(v.players[1].life, 22);
    g.restore();
}

/// REQ-API-001, REQ-API-002, REQ-SUB-001, REQ-SUB-002. A triggered
/// token sequence suspends at proliferation and resumes in a new engine.
/// REQ-API-002. CR 701.7a.
#[test]
fn req_sub_001_triggered_token_sequence() {
    let mut d = builder();
    d.faces[0].abilities[0]=serde_json::from_value(json!({
        "kind":"TRIGGERED","abilityId":"make","trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[
            {"op":"CREATE_PREDEFINED_TOKEN","kind":"d"},
            {"op":"POPULATE"},
            {"op":"AMASS","n":{"LITERAL":2}},
            {"op":"INCUBATE","n":{"LITERAL":1}},
            {"op":"PROLIFERATE"}
        ]
    })).expect("trigger");
    let mut g = Game::new(vec![(d, 5)], vec![]);
    g.cast(0);
    for _ in 0..30 {
        let r = g.engine.get_pending_choice(g.id).unwrap().unwrap();
        if let ChoicePayload::SelectObjectsFromZone { candidates } = r.payload {
            assert_eq!(r.chooser, P1);
            assert_eq!(candidates.len(), 2);
            g.invalid(Answer::SubmitObjectSelection {
                objects: vec![candidates[0]; 2],
            });
            g.restore();
            g.submit(Answer::SubmitObjectSelection {
                objects: candidates,
            });
            let board = g.view().zones.battlefield;
            assert_eq!(board.len(), 5);
            let mut counters = board
                .iter()
                .filter_map(|o| o.counters.get("+1/+1").copied())
                .collect::<Vec<_>>();
            counters.sort_unstable();
            assert_eq!(counters, [2, 3]);
            g.restore();
            return;
        }
        g.step();
    }
    panic!("missing proliferation request")
}

/// REQ-API-001, REQ-DSL-010. CR 601.2d. Pay costs only after assigning
/// damage. Invalid allocations and a restore preserve the pending choice.
#[test]
fn req_api_001_divide_before_payment() {
    let mut d = free(defs().remove(0));
    d.faces[0].abilities.push(serde_json::from_value(json!({
        "kind":"ACTIVATED","abilityId":"split","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
        "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"]}},{"slot":1,"min":2,"max":2,"selector":{"zones":["BATTLEFIELD"]}}],
        "effect":[{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"TARGET","slot":1},"amount":{"LITERAL":3},"divided":true}]
    })).expect("activation"));
    let mut g = Game::new(vec![(d, 5)], vec![]);
    for n in 1..=3 {
        g.cast(0);
        g.until(|v| v.zones.battlefield.len() == n);
    }
    let action = g.offered(|a| matches!(a,Answer::Activate{ability_id,..} if ability_id=="split"));
    let life = g.view().players[0].life;
    g.submit(action);
    let req = g.engine.get_pending_choice(g.id).unwrap().unwrap();
    let ChoicePayload::ChooseTargets { slots, .. } = req.payload else {
        panic!("choose targets")
    };
    let targets = slots[1].legal[0..2].to_vec();
    assert_eq!(targets.len(), 2);
    g.submit(Answer::SelectTargets {
        targets: vec![vec![slots[0].legal[2]], targets.clone()],
    });
    let req = g.engine.get_pending_choice(g.id).unwrap().unwrap();
    assert!(matches!(
        req.payload,
        ChoicePayload::DivideValue { total: 3, .. }
    ));
    assert_eq!(g.view().players[0].life, life);
    g.invalid(Answer::SubmitDivision {
        assignments: vec![(targets[0], 3), (targets[1], 0)],
    });
    g.restore();
    assert_eq!(g.view().players[0].life, life);
    g.submit(Answer::SubmitDivision {
        assignments: vec![(targets[0], 1), (targets[1], 2)],
    });
    assert_eq!(g.view().players[0].life, life - 1);
    g.restore();
    assert_eq!(g.view().players[0].life, life - 1);
    g.until(|v| v.zones.battlefield.len() == 2);
    assert_eq!(
        g.view()
            .zones
            .battlefield
            .iter()
            .map(|o| o.marked_damage)
            .sum::<i64>(),
        1
    );
    g.restore();
}

/// REQ-API-001, REQ-SUB-001, REQ-SUB-002, REQ-EVENT-001, REQ-TEST-001.
/// CR 122.5, 701.19a, 707.2. Copying an activated source preserves its
/// ability but neither its damage, combat status nor its counters.
#[test]
fn req_api_001_activate_move_regenerate_and_copy() {
    let mut d = free(defs().remove(0));
    d.faces[0].abilities.push(serde_json::from_value(json!({
        "kind":"ACTIVATED","abilityId":"renew","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
        "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"]}}],
        "effect":[
            {"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge","count":{"LITERAL":2}},
            {"op":"MOVE_COUNTERS","from":{"ref":"SELF"},"to":{"ref":"TARGET","slot":0},"kind":"charge","count":{"LITERAL":1}},
            {"op":"REGENERATE","objects":{"ref":"SELF"}},
            {"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"SELF"},"amount":{"LITERAL":1}},
            {"op":"DESTROY","objects":{"ref":"SELF"}},
            {"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"}}
        ]
    })).expect("activation"));
    let mut g = Game::new(vec![(d, 5)], vec![]);
    for n in 1..=2 {
        g.cast(0);
        g.until(|v| v.zones.battlefield.len() == n);
    }
    let action = g.offered(|a| matches!(a,Answer::Activate{ability_id,..} if ability_id=="renew"));
    let Answer::Activate { object, .. } = action else {
        panic!("activate")
    };
    g.submit(action);
    let req = g.engine.get_pending_choice(g.id).unwrap().unwrap();
    let ChoicePayload::ChooseTargets { slots, .. } = req.payload else {
        panic!("targets")
    };
    let target = slots[0]
        .legal
        .iter()
        .copied()
        .find(|t| *t != ChoiceTarget::Object(object))
        .unwrap();
    g.submit(Answer::SelectTargets {
        targets: vec![vec![target]],
    });
    g.until(|v| v.zones.battlefield.len() == 3);
    let board = g.view().zones.battlefield;
    assert_eq!(
        board
            .iter()
            .filter(|o| o.counters.get("charge") == Some(&1))
            .count(),
        2
    );
    assert_eq!(board.iter().filter(|o| o.status.tapped).count(), 1);
    assert!(board.iter().all(|o| o.marked_damage == 0));
    let copy = board.iter().find(|o| o.counters.is_empty()).unwrap();
    assert!(!copy.status.tapped);
    g.restore();
}
