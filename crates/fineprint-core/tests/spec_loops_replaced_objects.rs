// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LOOP-001: a chain that replaces objects can be a mandatory loop, and one that uses up
//! shields or scheduled returns is not; neither is a protector choice (CR 104.4b, 400.7, 610.3, 615.7, 701.19a), through the
//! public API.
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_core::format::preset;
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const SUBJECT: &str = "test.subject";
const OTHER: &str = "test.other";

/// A free 2/2 creature with haste, or a free card of another type, with `abilities`.
fn card(id: &str, ty: &str, abilities: Value) -> CardDefinitionDSL {
    let mut c = def(GREEN_2_2);
    c.card_def_id = id.into();
    let f = &mut c.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    f.subtypes = vec![];
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    if ty == "Creature" {
        f.abilities.push(
            serde_json::from_value(json!({"kind":"KEYWORD","abilityId":"h","keyword":"HASTE"}))
                .unwrap(),
        );
    } else {
        f.power = None;
        f.toughness = None;
    }
    c.seal().unwrap()
}

fn subject(abilities: Value) -> CardDefinitionDSL {
    card(SUBJECT, "Creature", abilities)
}

/// A triggered ability on `kind` of the objects `of`.
fn trigger(id: &str, kind: &str, of: Value, effect: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":id,"effect":effect,
        "trigger":{"mode":"EVENT","event":{"kind":kind,"subject":of}}})
}

struct Game {
    e: RulesEngine,
    s: MatchSessionId,
}

impl Game {
    /// Two players at 20 life. P1 starts, with `mine` in hand; P2 has `theirs`.
    fn new(mine: Vec<CardDefinitionDSL>, theirs: Vec<CardDefinitionDSL>) -> Self {
        let mut f = preset("core-duel").unwrap();
        f.banlist_ref = None;
        f.starting_life = 20;
        f.starting_hand_size = 7;
        f.deck.max_copies = 60;
        f.deck.min_main = 8;
        f.deck.max_main = None;
        let list = |cards: &[CardDefinitionDSL]| {
            let n = u32::try_from(16 / cards.len().max(1)).unwrap();
            if cards.is_empty() {
                deck(&[(ID_LAND_GREEN, 12)])
            } else {
                let ids: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), n)).collect();
                deck(&ids)
            }
        };
        let mut decks = vec![list(&[]); 2];
        decks[0] = list(&mine);
        decks[1] = list(&theirs);
        let mut e = RulesEngine::new();
        let mut defs = library();
        defs.extend(mine);
        defs.extend(theirs);
        let r = e.register_card_definitions(defs);
        assert!(r.rejected.is_empty(), "{r:?}");
        let mut config = config_with(f, decks);
        config.starting_player = Some(P1);
        let s = start(&mut e, config, 7);
        let mut g = Game { e, s };
        g.main(P1);
        g
    }
    fn view(&self) -> Value {
        json!(self.e.get_player_view(self.s, Viewer::Player(P1)).unwrap())
    }
    fn request(&self) -> PendingChoiceRequest {
        pending(&self.e, self.s).expect("a decision is pending")
    }
    fn answer(&mut self, a: ChoiceResponse) {
        let r = self.request();
        if let Err(e) = respond(&mut self.e, self.s, r.chooser, r.request_id, a.clone()) {
            panic!("{e:?} for {a:?} to {r:#?}");
        }
    }
    /// Accepts optional effects and payments, and otherwise gives the default answer.
    fn auto(&mut self) {
        let r = self.request();
        let a = if r.validate(&ChoiceResponse::Yes).is_ok() {
            ChoiceResponse::Yes
        } else if let ChoicePayload::PayManaAndCosts {
            auto_pay,
            mana_abilities,
            ..
        } = &r.payload
        {
            ChoiceResponse::PayCosts {
                auto_pay: *auto_pay,
                methods: vec![],
                mana_abilities: if *auto_pay {
                    vec![]
                } else {
                    mana_abilities.iter().take(1).cloned().collect()
                },
            }
        } else {
            scripted_answer(&r)
        };
        self.answer(a);
    }
    fn until(&mut self, goal: impl Fn(&PendingChoiceRequest, &Value) -> bool) {
        for _ in 0..300 {
            if goal(&self.request(), &self.view()) {
                return;
            }
            self.auto();
        }
        panic!("goal not reached: {:#?}", self.request());
    }
    /// The next priority of `p` in its own precombat main phase.
    fn main(&mut self, p: PlayerId) {
        let active = json!(format!("PLAYER_{}", p.get()));
        self.until(|r, v| {
            r.chooser == p
                && matches!(r.payload, ChoicePayload::PriorityAction { .. })
                && v["turnInfo"]["phase"] == "PRECOMBAT_MAIN"
                && v["turnInfo"]["activePlayerId"] == active
        });
    }
    /// The next priority with an empty stack.
    fn settle(&mut self) {
        self.until(|r, v| {
            matches!(r.payload, ChoicePayload::PriorityAction { .. })
                && v["zones"]["stack"] == json!([])
        });
    }
    /// The player with priority plays their first card `id` in hand.
    fn play(&mut self, id: &str) {
        let r = self.request();
        let v = json!(
            self.e
                .get_player_view(self.s, Viewer::Player(r.chooser))
                .unwrap()
        );
        let hand = v["zones"]["hands"][format!("PLAYER_{}", r.chooser.get())]
            .as_array()
            .unwrap()
            .clone();
        let ChoicePayload::PriorityAction { actions, .. } = &r.payload else {
            panic!("{r:?}")
        };
        let action = actions
            .iter()
            .find(|a| match a {
                ChoiceResponse::InitiateCast { object, .. }
                | ChoiceResponse::PlayLand { object, .. } => hand.iter().any(|c| {
                    c["cardDefId"] == id && c["objectId"] == format!("OBJ_{}", object.get())
                }),
                _ => false,
            })
            .unwrap_or_else(|| panic!("{id} not playable: {actions:?} {hand:?}"))
            .clone();
        self.answer(action);
        self.settle();
    }
    fn board(&self) -> Vec<Value> {
        self.view()["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .clone()
    }
}

/// The player with priority activates ability `name`.
fn activate(g: &mut Game, name: &str) {
    let r = g.request();
    let ChoicePayload::PriorityAction { actions, .. } = &r.payload else {
        panic!("{r:?}")
    };
    let a = actions
        .iter()
        .find(|a| json!(a).to_string().contains(&format!("\"{name}\"")))
        .unwrap_or_else(|| panic!("no {name}: {actions:?}"))
        .clone();
    g.answer(a);
    g.settle();
}
/// The relic, when it enters, exiles itself; when it leaves, the creature is blinked, which
/// returns a relic exiled until that creature leaves. `duration` is that of the first exile.
/// One more round follows, then nothing can return the relic: the chain ends by itself.
fn blink(duration: &str, endless: bool) -> (Option<String>, usize) {
    let relic = json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
    let hand = json!({"zones":["HAND"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"},"count":{"LITERAL":1}});
    let on = |zone: &str| json!({"zones":[zone],"pred":"IS_CREATURE"});
    let go = json!({"kind":"ACTIVATED","abilityId":"go","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
        "effect":[{"op":"MOVE","objects":hand,"toZone":"BATTLEFIELD"},
            {"op":"EXILE_UNTIL","objects":relic,"duration":{"kind":duration}}]});
    let back = trigger(
        "back",
        "ENTERS",
        json!({"ref":"SELF"}),
        json!([{"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"}]),
    );
    let mut effect = vec![
        json!({"op":"MOVE","objects":on("BATTLEFIELD"),"toZone":"EXILE"}),
        json!({"op":"MOVE","objects":on("EXILE"),"toZone":"BATTLEFIELD"}),
    ];
    if endless {
        effect.push(json!({"op":"MOVE","objects":{"zones":["EXILE"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},"toZone":"BATTLEFIELD"}));
    }
    let gone = trigger(
        "gone",
        "LEAVES_BATTLEFIELD",
        json!({"ref":"SELF"}),
        json!(effect),
    );
    let mut g = Game::new(
        vec![
            subject(json!([go])),
            card(OTHER, "Artifact", json!([back, gone])),
        ],
        vec![],
    );
    g.play(SUBJECT);
    if !endless {
        g.play(OTHER);
    }
    let r = g.request();
    let ChoicePayload::PriorityAction { actions, .. } = &r.payload else {
        panic!("{r:?}")
    };
    let mut answer = Some(
        actions
            .iter()
            .find(|a| json!(a).to_string().contains("\"go\""))
            .unwrap()
            .clone(),
    );
    let mut resolved = 0;
    for _ in 0..100 {
        let q = g.request();
        if answer.is_none()
            && matches!(q.payload, ChoicePayload::PriorityAction { .. })
            && g.view()["zones"]["stack"] == json!([])
        {
            return (None, resolved);
        }
        let mut a = answer.take().unwrap_or_else(|| scripted_answer(&q));
        // The "back" trigger of the first relic resolves first and does nothing.
        if let ChoiceResponse::OrderTriggers { order } = &mut a {
            order.reverse();
        }
        let r = respond(&mut g.e, g.s, q.chooser, q.request_id, a).unwrap();
        resolved += 1;
        if let Some(o) = r.game_over {
            return (Some(format!("{:?}", o.reason)), resolved);
        }
    }
    panic!("no end")
}
#[test]
fn req_loop_001_finite_blink_chain_ends() {
    let r = blink("PERMANENT", false);
    assert_eq!(r.0, None, "{r:?}");
}
#[test]
fn req_loop_001_chain_with_a_scheduled_return_ends() {
    let r = blink("WHILE_SOURCE_ON_BATTLEFIELD", false);
    assert_eq!(r.0, None, "{r:?}");
}
#[test]
fn req_loop_001_endless_blink_chain_is_a_draw() {
    let r = blink("PERMANENT", true);
    assert_eq!(r.0.as_deref(), Some("Draw"), "{r:?}");
}
/// The creature has `shields` regeneration shields. "Life gained: destroy this, lose 1" and
/// "life lost: gain 1" use one shield per round, so the chain ends when it dies (CR 701.19a).
fn regenerate(shields: usize) -> (Option<String>, bool) {
    let you = json!({"ref":"CONTROLLER"});
    let act = |id: &str, effect: Value| {
        json!({"kind":"ACTIVATED","abilityId":id,
        "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":0}}],"effect":effect})
    };
    let all = json!({"players":"ALL_PLAYERS"});
    let gain = json!({"op":"GAIN_LIFE","player":you,"amount":{"LITERAL":1}});
    let mut g = Game::new(
        vec![subject(json!([
            act(
                "shield",
                json!([{"op":"REGENERATE","objects":{"ref":"SELF"}}])
            ),
            act("go", json!([gain])),
            trigger(
                "forth",
                "LIFE_GAINED",
                all.clone(),
                json!([{"op":"DESTROY","objects":{"ref":"SELF"}},
            {"op":"LOSE_LIFE","player":you,"amount":{"LITERAL":1}}])
            ),
            trigger("back", "LIFE_LOST", all, json!([gain]))
        ]))],
        vec![],
    );
    g.play(SUBJECT);
    for _ in 0..shields {
        activate(&mut g, "shield");
    }
    let r = g.request();
    let ChoicePayload::PriorityAction { actions, .. } = &r.payload else {
        panic!("{r:?}")
    };
    let mut answer = Some(
        actions
            .iter()
            .find(|a| json!(a).to_string().contains("\"go\""))
            .unwrap()
            .clone(),
    );
    for _ in 0..200 {
        let q = g.request();
        let alive = g.board().iter().any(|c| c["cardDefId"] == SUBJECT);
        if answer.is_none()
            && matches!(q.payload, ChoicePayload::PriorityAction { .. })
            && g.view()["zones"]["stack"] == json!([])
        {
            return (None, alive);
        }
        let a = answer.take().unwrap_or_else(|| scripted_answer(&q));
        let r = respond(&mut g.e, g.s, q.chooser, q.request_id, a).unwrap();
        if let Some(o) = r.game_over {
            return (Some(format!("{:?}", o.reason)), alive);
        }
    }
    panic!("no end")
}
#[test]
fn req_loop_001_chain_with_one_shield_ends() {
    assert_eq!(regenerate(1), (None, false));
}
#[test]
fn req_loop_001_chain_that_uses_up_shields_is_not_a_draw() {
    assert_eq!(regenerate(5), (None, false));
}
/// CR 104.4b: a chain that adds a shield each round is still endless.
#[test]
fn req_loop_001_growing_shields_do_not_hide_a_loop() {
    let you = json!({"ref":"CONTROLLER"});
    let all = json!({"players":"ALL_PLAYERS"});
    let gain = json!({"op":"GAIN_LIFE","player":you,"amount":{"LITERAL":1}});
    let go = json!({"kind":"ACTIVATED","abilityId":"go",
        "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":0}}],"effect":[gain]});
    let forth = json!([{"op":"REGENERATE","objects":{"ref":"SELF"}},
        {"op":"LOSE_LIFE","player":you,"amount":{"LITERAL":1}}]);
    let mut g = Game::new(
        vec![subject(json!([
            go,
            trigger("forth", "LIFE_GAINED", all.clone(), forth),
            trigger("back", "LIFE_LOST", all, json!([gain]))
        ]))],
        vec![],
    );
    g.play(SUBJECT);
    let r = g.request();
    let ChoicePayload::PriorityAction { actions, .. } = &r.payload else {
        panic!("{r:?}")
    };
    let go = actions
        .iter()
        .find(|a| json!(a).to_string().contains("\"go\""))
        .unwrap()
        .clone();
    let mut answer = Some(go);
    for _ in 0..400 {
        let q = g.request();
        let a = answer.take().unwrap_or_else(|| scripted_answer(&q));
        let r = respond(&mut g.e, g.s, q.chooser, q.request_id, a).unwrap();
        if let Some(o) = r.game_over {
            assert_eq!(format!("{:?}", o.reason), "Draw");
            return;
        }
    }
    panic!("no end")
}
/// CR 310.11, 704.5x: a creature that becomes a battle gets a protector. The choice changes the
/// position although nothing else changes, so the repeated check is not a loop.
#[test]
fn req_loop_001_choosing_a_protector_is_not_a_repeated_position() {
    let me = json!({"ref":"SELF"});
    let turn = json!({"kind":"ACTIVATED","abilityId":"turn",
        "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],"effect":[
        {"op":"PUT_COUNTERS","objects":me,"kind":"defense","count":{"LITERAL":4}},
        {"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[
            {"type":"CHAR","layer":"4","affected":me,
             "modification":{"op":"ADD_TYPES","cardTypes":["Battle"]}}]}]});
    let mut g = Game::new(vec![subject(json!([turn]))], vec![]);
    g.play(SUBJECT);
    activate(&mut g, "turn");
    assert!(g.board().iter().any(|c| c["cardDefId"] == SUBJECT));
}
