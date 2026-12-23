// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LAYER-001, REQ-OBJ-002: static abilities follow changes that move no object (CR 611.3a, 611.3b),
//! through the public API: transform, doors, phasing, control and types.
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
fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
fn you() -> Value {
    json!({"ref":"CONTROLLER"})
}
/// "Creatures get +1/+1."
fn anthem() -> Value {
    json!({"kind":"STATIC","abilityId":"anthem","effects":[{"type":"CHAR","layer":"7c",
        "affected":creatures(),"modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]})
}
fn bear() -> CardDefinitionDSL {
    card("test.ref_bear", &["Creature"], Some((2, 2)), vec![])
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
    fn power(&self, id: &str) -> Value {
        let v = self.view();
        let b = v["zones"]["battlefield"].as_array().unwrap();
        b.iter()
            .find(|o| o["cardDefId"] == id)
            .unwrap_or_else(|| panic!("{id}: {b:?}"))["evaluatedCharacteristics"]["power"]
            .clone()
    }
    fn life(&self) -> i64 {
        self.view()["players"][0]["life"].as_i64().unwrap()
    }
}

fn lever(effect: Value) -> CardDefinitionDSL {
    card(
        "test.ref_lever",
        &["Artifact"],
        None,
        vec![act("pull", free(), effect)],
    )
}
fn double() -> CardDefinitionDSL {
    let mut d = card("test.ref_double", &["Artifact"], None, vec![]);
    let mut back = d.faces[0].clone();
    d.layout = LayoutBehavior::DfcNonmodal;
    back.face_kind = FaceKind::Back;
    back.name = "test.ref_double_back".into();
    back.mana_cost = None;
    back.abilities = vec![serde_json::from_value(anthem()).unwrap()];
    d.faces.push(back);
    d.seal().unwrap()
}
fn transform_lever() -> CardDefinitionDSL {
    lever(
        json!([{"op":"TRANSFORM","objects":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}]),
    )
}

/// CR 611.3b, 701.27: the anthem on the back face works as soon as it is up.
#[test]
fn req_layer_001_transform_installs_the_back_face_static() {
    let mut g = Game::new(vec![bear(), double(), transform_lever()]);
    g.cast("test.ref_bear");
    g.cast("test.ref_double");
    g.cast("test.ref_lever");
    assert_eq!(g.power("test.ref_bear"), 2);
    g.activate("pull");
    assert_eq!(g.power("test.ref_bear"), 3, "back face anthem is missing");
}
/// Control: an unrelated zone change installs it; transforming back must remove it.
#[test]
fn req_layer_001_transform_back_removes_the_static() {
    let other = card("test.ref_other", &["Artifact"], None, vec![]);
    let mut g = Game::new(vec![bear(), double(), transform_lever(), other]);
    g.cast("test.ref_bear");
    g.cast("test.ref_double");
    g.cast("test.ref_lever");
    g.activate("pull");
    g.cast("test.ref_other");
    assert_eq!(
        g.power("test.ref_bear"),
        3,
        "control: rebuilt by a zone change"
    );
    g.activate("pull");
    assert_eq!(
        g.power("test.ref_bear"),
        2,
        "anthem of the hidden face still applies"
    );
}
/// CR 709.5e: unlocking is a special action, no zone change at all.
#[test]
fn req_obj_002_unlocking_installs_the_half_static() {
    let mut room = def(include_str!(
        "../../../tests/fixtures/cards/layouts/split_hall.json"
    ));
    room.card_def_id = "test.ref_room".into();
    room.faces[0].abilities.clear();
    room.faces[1].abilities = vec![serde_json::from_value(anthem()).unwrap()];
    let room = room.seal().unwrap();
    let mut g = Game::new(vec![bear(), room]);
    g.cast("test.ref_bear");
    g.cast("test.ref_room");
    assert_eq!(g.power("test.ref_bear"), 2);
    g.act("unlock", |a| {
        matches!(a, ChoiceResponse::SpecialAction { .. })
    });
    assert_eq!(
        g.power("test.ref_bear"),
        3,
        "unlocked half's anthem is missing"
    );
}
/// Turning a manifested anthem creature face up.
#[test]
fn req_obj_003_turning_face_up_installs_the_static() {
    let lord = card("test.ref_lord", &["Creature"], Some((1, 1)), vec![anthem()]);
    let lev = card(
        "test.ref_lever",
        &["Artifact"],
        None,
        vec![
            act(
                "hide",
                free(),
                json!([{"op":"MANIFEST","objects":{"zones":["HAND"],"pred":"OWNED_BY","player":you()}}]),
            ),
            act(
                "show",
                free(),
                json!([{"op":"TURN_FACE_UP","objects":creatures()}]),
            ),
        ],
    );
    let mut g = Game::new(vec![bear(), lord, lev]);
    g.cast("test.ref_bear");
    g.cast("test.ref_lever");
    g.activate("hide");
    assert_eq!(g.power("test.ref_bear"), 2);
    g.activate("show");
    assert_eq!(g.power("test.ref_lord"), 2, "face-up anthem is missing");
}
/// CR 702.26c: phases in during P1's untap step after a rebuild ran while it was phased out.
#[test]
fn req_layer_001_phasing_in_reinstalls_the_static() {
    let lord = card("test.ref_lord", &["Enchantment"], None, vec![anthem()]);
    let lev = lever(
        json!([{"op":"PHASE_OUT","objects":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Enchantment"}}}]),
    );
    let other = card("test.ref_other", &["Artifact"], None, vec![]);
    let spare = card("test.ref_spare", &["Artifact"], None, vec![]);
    let mut g = Game::new(vec![bear(), lord, lev, other, spare]);
    g.cast("test.ref_bear");
    g.cast("test.ref_lord");
    g.cast("test.ref_lever");
    assert_eq!(g.power("test.ref_bear"), 3);
    g.activate("pull");
    g.cast("test.ref_other");
    assert_eq!(g.power("test.ref_bear"), 2, "source is phased out");
    // Pass to P1's upkeep (before the draw step of turn 3).
    for _ in 0..200 {
        let v = g.view();
        if v["turnInfo"]["turnNumber"].as_u64() == Some(3) {
            break;
        }
        let r = pending(&g.e, g.s).unwrap();
        let a = scripted_answer(&r);
        respond(&mut g.e, g.s, r.chooser, r.request_id, a).unwrap();
    }
    assert_eq!(g.view()["turnInfo"]["turnNumber"], 3);
    assert_eq!(g.power("test.ref_bear"), 3, "phased-in anthem is missing");
}

/// CR 702.26b: a phased-out source can't affect anything (the opposite stale direction).
#[test]
fn req_layer_001_phasing_out_stops_the_static_at_once() {
    let lord = card("test.ref_lord", &["Enchantment"], None, vec![anthem()]);
    let lev = lever(
        json!([{"op":"PHASE_OUT","objects":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Enchantment"}}}]),
    );
    let mut g = Game::new(vec![bear(), lord, lev]);
    g.cast("test.ref_bear");
    g.cast("test.ref_lord");
    g.cast("test.ref_lever");
    g.activate("pull");
    let v = g.view();
    let b = v["zones"]["battlefield"].as_array().unwrap();
    assert!(
        b.iter()
            .any(|o| o["cardDefId"] == "test.ref_lord" && o["status"]["phasedOut"] == true)
    );
    assert_eq!(
        g.power("test.ref_bear"),
        2,
        "phased-out anthem still applies"
    );
}

/// "This gets +1/+0 for each creature you control", with `more` abilities.
fn counting_lord(more: Vec<Value>) -> CardDefinitionDSL {
    let mut abilities = vec![
        json!({"kind":"STATIC","abilityId":"n","effects":[{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
          "modification":{"op":"MODIFY_PT","power":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
             {"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":you()}]}},"toughness":0}}]}),
    ];
    abilities.extend(more);
    card(
        "test.ref_lord",
        &["Artifact", "Creature"],
        Some((0, 5)),
        abilities,
    )
}

/// "Gain control of all creatures. You gain life equal to the lord's power."
#[test]
fn req_layer_001_static_count_follows_control_within_one_resolution() {
    let lord = counting_lord(vec![
        act(
            "give",
            free(),
            json!([{"op":"CREATE_TOKEN","inline":{"cardTypes":["Creature"],"subtypes":[],"colors":["blue"],"power":2,"toughness":2},"count":{"LITERAL":1},"controller":{"ref":"EACH_OPPONENT"}}]),
        ),
        act(
            "steal",
            free(),
            json!([
          {"op":"GAIN_CONTROL","objects":creatures(),"duration":{"kind":"UNTIL_END_OF_TURN"},"player":you()},
          {"op":"GAIN_LIFE","player":you(),"amount":{"ATTR":{"ref":"SELF","attr":"POWER"}}}]),
        ),
    ]);
    let mut g = Game::new(vec![lord]);
    g.cast("test.ref_lord");
    g.activate("give");
    assert_eq!(g.power("test.ref_lord"), 1);
    let before = g.life();
    g.activate("steal");
    assert_eq!(g.power("test.ref_lord"), 2);
    // 1 life paid, then 2 gained.
    assert_eq!(g.life(), before - 1 + 2, "read the old count");
}

/// CR 611.3a, 613.5: the same for a type change made by an earlier instruction.
#[test]
fn req_layer_001_static_count_follows_type_change_within_one_resolution() {
    let lord = counting_lord(vec![act(
        "animate",
        free(),
        json!([
          {"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[{"type":"CHAR","layer":"4",
            "affected":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
            "modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}}]},
          {"op":"GAIN_LIFE","player":you(),"amount":{"ATTR":{"ref":"SELF","attr":"POWER"}}}]),
    )]);
    let relic = card("test.ref_relic", &["Artifact"], None, vec![]);
    let mut g = Game::new(vec![lord, relic]);
    g.cast("test.ref_lord");
    g.cast("test.ref_relic");
    assert_eq!(g.power("test.ref_lord"), 1);
    let before = g.life();
    g.activate("animate");
    assert_eq!(g.life(), before - 1 + 2, "read the old count");
}
