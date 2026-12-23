// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! HEIST through a live game (REQ-FMT-004, docs/EXT-DIGITAL.md).
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_core::format::preset;
use fineprint_core::view::Viewer;
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);
const HEIST: &str = "test.heist";
const HELPER: &str = "test.helper";
const STOLEN: &str = "test.stolen";

fn card(id: &str, card_type: &str, cost: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    d.digital_only = true;
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![card_type.into()];
    if card_type != "Creature" {
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
    }
    f.mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}

fn exile(e: &RulesEngine, s: MatchSessionId, viewer: Viewer) -> Value {
    json!(e.get_player_view(s, viewer).unwrap().zones.exile)
}

/// Player 1 casts the card with this definition as soon as it is offered; then everyone passes
/// until the stack is empty. Returns the other requests on the way.
fn cast(e: &mut RulesEngine, s: MatchSessionId, name: &str) -> Vec<PendingChoiceRequest> {
    let mut done = false;
    let mut asked = vec![];
    for _ in 0..80 {
        let q = pending(e, s).unwrap();
        let mut answer = scripted_answer(&q);
        if let ChoicePayload::PriorityAction { actions, .. } = &q.payload {
            let v = json!(e.get_player_view(s, Viewer::Player(P1)).unwrap().zones);
            if done && v["stack"] == json!([]) {
                return asked;
            }
            let named = |id: String| {
                let zones = [&v["hands"]["PLAYER_1"], &v["exile"]];
                zones.iter().any(|zone| {
                    let mut objects = zone.as_array().unwrap().iter();
                    objects.any(|o| o["cardDefId"] == name && o["objectId"] == id.as_str())
                })
            };
            if !done
                && q.chooser == P1
                && let Some(x) = actions.iter().find(|a| {
                    matches!(a, ChoiceResponse::InitiateCast { object, .. }
                        if named(format!("OBJ_{}", object.get())))
                })
            {
                answer = x.clone();
                done = true;
            }
        } else if let ChoicePayload::PayManaAndCosts { methods, .. } = &q.payload {
            answer = ChoiceResponse::PayCosts {
                auto_pay: false,
                methods: methods.iter().map(|(_, all)| (0, all.clone())).collect(),
                mana_abilities: vec![],
            };
        } else if done {
            asked.push(q.clone());
        }
        respond(e, s, q.chooser, q.request_id, answer).unwrap();
    }
    panic!("{name} was never cast and resolved")
}

/// REQ-FMT-004, REQ-CORE-004, CR 406.3, CR 406.3a: the privately chosen card is exiled face
/// down. Only its chooser may look at it, and may cast it as an ordinary face-up spell.
#[test]
fn req_fmt_004_heisted_card_is_private_and_castable() {
    let heist = json!([{"kind":"SPELL","abilityId":"h","effect":[
        {"op":"NATIVE_EFFECT","id":"native.digital","version":1,
         "params":{"kind":"HEIST","player":{"ref":"EACH_OPPONENT"}}}]}]);
    // Payable only by tapping the helper, so the offer depends on the exiled card's keyword.
    let stolen = json!([{"kind":"KEYWORD","abilityId":"c","keyword":"CONVOKE"},
        {"kind":"SPELL","abilityId":"g","effect":[
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}}]}]);
    let mut e = RulesEngine::new();
    let r = e.register_card_definitions(vec![
        card(HEIST, "Sorcery", "{0}", heist),
        card(HELPER, "Creature", "{0}", json!([])),
        card(STOLEN, "Sorcery", "{1}", stolen),
    ]);
    assert!(r.rejected.is_empty(), "{r:?}");
    let mut f = preset("digital").unwrap();
    f.banlist_ref = None;
    f.deck.max_copies = 100;
    f.deck.min_main = 1;
    f.deck.max_main = Some(200);
    let mut c = config_with(
        f,
        vec![deck(&[(HEIST, 15), (HELPER, 15)]), deck(&[(STOLEN, 30)])],
    );
    c.starting_player = Some(P1);
    let s = start(&mut e, c, 7);
    cast(&mut e, s, HELPER);
    let asked = cast(&mut e, s, HEIST);
    assert!(
        asked.iter().any(|q| q.hidden && q.reveal_to == [P1]),
        "{asked:?}"
    );
    for viewer in [Viewer::Player(P2), Viewer::Spectator] {
        let zone = exile(&e, s, viewer);
        let entry = &zone[0];
        assert!(entry["objectId"].is_string());
        assert_eq!(entry["status"]["faceDown"], true, "{entry}");
        assert!(!zone.to_string().contains(STOLEN), "{zone}");
    }
    assert_eq!(exile(&e, s, Viewer::Player(P1))[0]["cardDefId"], STOLEN);
    let life = |e: &RulesEngine| {
        let v = e.get_player_view(s, Viewer::Spectator).unwrap();
        v.players
            .iter()
            .find(|p| p.player_id == "PLAYER_1")
            .unwrap()
            .life
    };
    let before = life(&e);
    cast(&mut e, s, STOLEN);
    assert_eq!(life(&e), before + 3);
    assert_eq!(exile(&e, s, Viewer::Spectator), json!([]));
    let v = e.get_player_view(s, Viewer::Spectator).unwrap();
    let grave = json!(v.zones.graveyards["PLAYER_2"]);
    assert_eq!(grave[0]["cardDefId"], STOLEN);
}
