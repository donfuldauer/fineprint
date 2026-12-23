// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared live-match harness (REQ-API-001): player 1 opens with a chosen hand of free synthetic
//! cards and casts and activates them through the public API. Included with `#[path]`; on its
//! own it is an empty test target.

#![allow(dead_code)]

#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
pub use support::*;

pub const P1: PlayerId = PlayerId::new(1);

pub fn card(
    id: &str,
    ty: &[&str],
    pt: Option<(i64, i64)>,
    abilities: Vec<Value>,
) -> CardDefinitionDSL {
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
pub fn act(id: &str, cost: Value, effect: Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":id,"cost":cost,"effect":effect})
}
pub fn free() -> Value {
    json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}])
}
pub fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
pub fn you() -> Value {
    json!({"ref":"CONTROLLER"})
}
pub fn bear() -> CardDefinitionDSL {
    card("test.ref_bear", &["Creature"], Some((2, 2)), vec![])
}

pub struct Game {
    pub e: RulesEngine,
    pub s: MatchSessionId,
}
impl Game {
    /// P1's opening hand is `hand`.
    pub fn new(hand: Vec<CardDefinitionDSL>) -> Game {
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
    pub fn view(&self) -> Value {
        json!(self.e.get_player_view(self.s, Viewer::Player(P1)).unwrap())
    }
    /// Runs to P1's next priority in a precombat main phase with the stack empty.
    pub fn idle(&mut self) {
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
    pub fn act(&mut self, what: &str, f: impl Fn(&ChoiceResponse) -> bool) {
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
    pub fn cast(&mut self, id: &str) {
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
    pub fn activate(&mut self, id: &str) {
        self.act(
            id,
            |a| matches!(a, ChoiceResponse::Activate { ability_id, .. } if ability_id == id),
        );
    }
    pub fn battlefield(&self) -> Vec<Value> {
        let v = self.view();
        v["zones"]["battlefield"].as_array().unwrap().clone()
    }
    /// The card ids on the battlefield, sorted.
    pub fn board_ids(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .battlefield()
            .iter()
            .map(|o| o["cardDefId"].as_str().unwrap().to_string())
            .collect();
        out.sort();
        out
    }
    pub fn permanent(&self, id: &str) -> Value {
        let b = self.battlefield();
        b.iter()
            .find(|o| o["cardDefId"] == id)
            .unwrap_or_else(|| panic!("{id}: {b:?}"))
            .clone()
    }
    pub fn power(&self, id: &str) -> Value {
        self.permanent(id)["evaluatedCharacteristics"]["power"].clone()
    }
    pub fn life(&self) -> i64 {
        self.view()["players"][0]["life"].as_i64().unwrap()
    }
}
