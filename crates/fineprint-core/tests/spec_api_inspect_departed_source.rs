// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Inspection explains effects whose source has left its zone (REQ-API-002, REQ-CORE-004,
//! CR 608.2h, 611.2).
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::ObjectId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use serde_json::{Value, json};
use support::*;

const BODY: &str = "test.body";
const PUMP: &str = "test.pump";

fn card(id: &str, ty: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    if ty != "Creature" {
        f.subtypes = vec![];
        f.power = None;
        f.toughness = None;
    }
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}

/// A resolved +3/+3 instant is a step of the breakdown for every viewer, with the id the
/// spell had on the stack.
#[test]
fn req_api_002_resolved_spell_explains_the_power() {
    let creatures = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let pump = json!([{"kind":"SPELL","abilityId":"pump","effect":[
        {"op":"CREATE_CONTINUOUS_EFFECT","effects":[
            {"type":"CHAR","layer":"7c","affected":creatures,
                "modification":{"op":"MODIFY_PT","power":3,"toughness":3}}],
            "duration":{"kind":"UNTIL_END_OF_TURN"}}]}]);
    let mut e = RulesEngine::new();
    let r = e.register_card_definitions(vec![
        card(BODY, "Creature", json!([])),
        card(PUMP, "Instant", pump),
    ]);
    assert!(r.rejected.is_empty(), "{r:?}");
    let mut c = cfg();
    c.format.deck.max_copies = 10;
    c.format.starting_hand_size = 6;
    c.decks = vec![deck(&[(BODY, 3), (PUMP, 5)]); 2];
    let id = start(&mut e, c, 7);
    let mut casts = vec![PUMP, BODY];
    let mut spell = None;
    for _ in 0..200 {
        let q = pending(&e, id).unwrap();
        let v = json!(e.get_player_view(id, Viewer::Player(q.chooser)).unwrap());
        let mut answer = scripted_answer(&q);
        if let Some(top) = v["zones"]["stack"].get(0)
            && top["cardDefId"] == PUMP
        {
            spell = Some(top["objectId"].clone());
        }
        if let ChoicePayload::PriorityAction { actions, .. } = &q.payload
            && v["zones"]["stack"] == json!([])
        {
            let Some(name) = casts.last() else {
                let body = &v["zones"]["battlefield"][0];
                assert_eq!(body["evaluatedCharacteristics"]["power"], 5);
                let n: u64 = body["objectId"].as_str().unwrap()[4..].parse().unwrap();
                let players = e.players(id).unwrap().into_iter().map(Viewer::Player);
                for viewer in players.chain([Viewer::Spectator]) {
                    let b = e.inspect_object(id, ObjectId::new(n), viewer).unwrap();
                    let layers = json!(b.unwrap())["layers"].clone();
                    let step = &layers[0];
                    assert_eq!(step["operation"], "MODIFY_PT", "{viewer:?}: {layers}");
                    assert_eq!(
                        (&step["applied"], &step["pt"]),
                        (&json!(true), &json!([3, 3]))
                    );
                    assert_eq!(Some(&step["sourceId"]), spell.as_ref());
                }
                return;
            };
            let held = |object: u64| {
                let hands = v["zones"]["hands"].as_object().unwrap();
                hands
                    .values()
                    .flat_map(|h| h.as_array().unwrap())
                    .any(|h| h["cardDefId"] == *name && h["objectId"] == format!("OBJ_{object}"))
            };
            if let Some(a) = actions.iter().find(
                |a| matches!(a, ChoiceResponse::InitiateCast { object, .. } if held(object.get())),
            ) {
                answer = a.clone();
                casts.pop();
            }
        }
        respond(&mut e, id, q.chooser, q.request_id, answer).unwrap();
    }
    panic!("the spells were not cast");
}
