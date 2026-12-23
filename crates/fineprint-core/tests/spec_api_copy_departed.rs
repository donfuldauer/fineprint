// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-SUB-001, REQ-CORE-003: a token copy of an object that left its zone uses its last known
//! copiable values (CR 608.2h, 111.12, 707.2), through the public API.
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);

fn card(id: &str, ty: &[&str], pt: Option<(i64, i64)>, abilities: Vec<Value>) -> CardDefinitionDSL {
    let mut c = def(GREEN_2_2);
    c.card_def_id = id.into();
    let f = &mut c.faces[0];
    f.name = id.into();
    f.card_types = ty.iter().map(|t| (*t).to_string()).collect();
    f.subtypes.clear();
    let v = |n: i64| Some(serde_json::from_value(json!({"LITERAL":n})).unwrap());
    f.power = pt.and_then(|p| v(p.0));
    f.toughness = pt.and_then(|p| v(p.1));
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = abilities
        .into_iter()
        .map(|a| serde_json::from_value(a).unwrap())
        .collect();
    c.seal().unwrap()
}
fn act(id: &str, cost: Value, effect: Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":id,"cost":cost,"effect":effect})
}
fn free() -> Value {
    json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}])
}
fn you() -> Value {
    json!({"ref":"CONTROLLER"})
}
struct Game {
    e: RulesEngine,
    s: MatchSessionId,
}
impl Game {
    /// P1's opening hand is `hand`.
    fn new(hand: Vec<CardDefinitionDSL>) -> Game {
        let mut e = RulesEngine::new();
        let mut defs = library();
        let main: Vec<(String, u32)> = hand.iter().map(|d| (d.card_def_id.clone(), 1)).collect();
        defs.extend(hand);
        let report = e.register_card_definitions(defs);
        assert!(report.rejected.is_empty(), "{report:?}");
        let mut c = cfg();
        c.starting_player = Some(P1);
        c.format.starting_hand_size = main.len() as u32;
        c.format.deck.min_main = 1;
        c.format.deck.max_main = Some(20);
        c.format.deck.max_copies = 9;
        let main: Vec<(&str, u32)> = main.iter().map(|(a, b)| (a.as_str(), *b)).collect();
        c.decks = vec![deck(&main), deck(&[(ID_LAND_GREEN, 8)])];
        let s = start(&mut e, c, 5);
        let mut g = Game { e, s };
        g.idle();
        g
    }
    fn view(&self) -> Value {
        json!(self.e.get_player_view(self.s, Viewer::Player(P1)).unwrap())
    }
    /// Runs to P1's next priority in a precombat main phase with the stack empty.
    fn idle(&mut self) {
        for _ in 0..200 {
            let req = pending(&self.e, self.s).expect("running");
            let v = self.view();
            if req.chooser == P1
                && matches!(req.payload, ChoicePayload::PriorityAction { .. })
                && v["turnInfo"].to_string().contains("PRECOMBAT_MAIN")
                && v["zones"]["stack"].as_array().unwrap().is_empty()
            {
                return;
            }
            let a = scripted_answer(&req);
            respond(&mut self.e, self.s, req.chooser, req.request_id, a).unwrap();
        }
        panic!("no idle point");
    }
    /// Takes the offered action matching `f`, then settles.
    fn act(&mut self, what: &str, f: impl Fn(&ChoiceResponse) -> bool) {
        let req = pending(&self.e, self.s).unwrap();
        let ChoicePayload::PriorityAction { actions, .. } = &req.payload else {
            panic!()
        };
        let a = actions
            .iter()
            .find(|a| f(a))
            .unwrap_or_else(|| panic!("{what} not offered: {actions:?}"))
            .clone();
        respond(&mut self.e, self.s, req.chooser, req.request_id, a).unwrap();
        self.idle();
    }
    fn cast(&mut self, id: &str) {
        let v = self.view();
        let hand = v["zones"]["hands"]["PLAYER_1"].as_array().unwrap().clone();
        let object = hand
            .iter()
            .find(|o| o["cardDefId"] == id)
            .unwrap_or_else(|| panic!("{hand:?}"))["objectId"]
            .clone();
        assert!(!object.is_null(), "{hand:?}");
        self.act(id, |a| {
            matches!(a, ChoiceResponse::InitiateCast { object: o, face_index: 0, .. } if json!(format!("OBJ_{}", o.get())) == object)
        });
    }
    fn activate(&mut self, id: &str) {
        self.act(
            id,
            |a| matches!(a, ChoiceResponse::Activate { ability_id, .. } if ability_id == id),
        );
    }
    fn token(&self) -> Value {
        let v = self.view();
        let b = v["zones"]["battlefield"].as_array().unwrap();
        assert_eq!(b.len(), 1, "one token and nothing else: {b:?}");
        b[0].clone()
    }
    fn board(&self) -> usize {
        self.view()["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .len()
    }
    fn life(&self) -> i64 {
        self.view()["players"][0]["life"].as_i64().unwrap()
    }
}

fn copier(of: Value) -> CardDefinitionDSL {
    card(
        "test.lki_copier",
        &["Creature"],
        Some((2, 2)),
        vec![act(
            "copy",
            json!([{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}]),
            json!([{"op":"CREATE_COPY_TOKEN","of":of},{"op":"GAIN_LIFE","player":you(),"amount":{"LITERAL":1}}]),
        )],
    )
}
fn sacrificed(reference: &str) {
    let mut g = Game::new(vec![copier(json!({"ref":reference}))]);
    g.cast("test.lki_copier");
    let life = g.life();
    g.activate("copy");
    assert_eq!(g.life(), life + 1, "the ability resolved");
    assert_eq!(g.board(), 1, "{reference}: no token was created");
}
/// CR 608.2h, 111.12: the sacrificed source is copied from its last known information.
#[test]
fn req_sub_001_sacrificed_self_is_copied() {
    sacrificed("SELF");
}
#[test]
fn req_sub_001_sacrificed_source_lki_is_copied() {
    sacrificed("SOURCE_LKI");
}
/// "When this creature dies, create a token that's a copy of it."
#[test]
fn req_sub_001_dies_trigger_copies_self() {
    let c = card(
        "test.lki_dier",
        &["Creature"],
        Some((2, 2)),
        vec![
            json!({"kind":"TRIGGERED","abilityId":"d","trigger":{"mode":"EVENT","event":{"kind":"DIES","subject":{"ref":"SELF"}}},
          "effect":[{"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"}},{"op":"GAIN_LIFE","player":you(),"amount":{"LITERAL":5}}]}),
            act(
                "die",
                json!([{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}]),
                json!([{"op":"GAIN_LIFE","player":you(),"amount":{"LITERAL":1}}]),
            ),
        ],
    );
    let mut g = Game::new(vec![c]);
    g.cast("test.lki_dier");
    let life = g.life();
    g.activate("die");
    assert_eq!(g.life(), life + 6, "trigger resolved");
    assert_eq!(g.board(), 1, "no token was created");
}
/// Control: the same instruction while the source is still there.
#[test]
fn req_sub_001_present_source_is_copied() {
    let c = card(
        "test.lki_copier",
        &["Creature"],
        Some((2, 2)),
        vec![act(
            "copy",
            free(),
            json!([{"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"}}]),
        )],
    );
    let mut g = Game::new(vec![c]);
    g.cast("test.lki_copier");
    g.activate("copy");
    assert_eq!(g.board(), 2);
}

/// CR 707.2: counters and pumps are not copied, and the token has the copied ability.
#[test]
fn req_sub_001_departed_copy_has_no_counters_or_pumps() {
    let mut c = copier(json!({"ref":"SELF"}));
    c.faces[0].abilities.push(serde_json::from_value(act("grow", free(), json!([
        {"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"+1/+1","count":{"LITERAL":1}},
        {"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[{"type":"CHAR","layer":"7c",
          "affected":{"ref":"SELF"},"modification":{"op":"MODIFY_PT","power":3,"toughness":3}}]}]))).unwrap());
    let mut g = Game::new(vec![c.seal().unwrap()]);
    g.cast("test.lki_copier");
    g.activate("grow");
    assert_eq!(g.token()["evaluatedCharacteristics"]["power"], 6);
    g.activate("copy");
    let t = g.token();
    assert_eq!(t["evaluatedCharacteristics"]["power"], 2, "{t}");
    assert_eq!(t["evaluatedCharacteristics"]["toughness"], 2, "{t}");
    // The token is itself a copy: its own last known values are copied in turn.
    g.activate("copy");
    assert_eq!(g.token()["evaluatedCharacteristics"]["power"], 2);
}
/// CR 707.8a: a transforming permanent gives a token that can transform.
#[test]
fn req_sub_001_departed_copy_keeps_both_faces() {
    let mut c = copier(json!({"ref":"SELF"}));
    c.layout = LayoutBehavior::DfcNonmodal;
    let mut back = c.faces[0].clone();
    let flip = json!([{"op":"TRANSFORM","objects":{"ref":"SELF"}}]);
    let turn = act("turn", free(), flip);
    c.faces[0]
        .abilities
        .push(serde_json::from_value(turn).unwrap());
    back.abilities.clear();
    back.face_kind = FaceKind::Back;
    back.name = "test.lki_back".into();
    back.mana_cost = None;
    back.power = Some(serde_json::from_value(json!({"LITERAL":5})).unwrap());
    c.faces.push(back);
    let mut g = Game::new(vec![c.seal().unwrap()]);
    g.cast("test.lki_copier");
    g.activate("copy");
    assert_eq!(g.token()["evaluatedCharacteristics"]["power"], 2);
    g.activate("turn");
    assert_eq!(g.token()["evaluatedCharacteristics"]["power"], 5);
}
