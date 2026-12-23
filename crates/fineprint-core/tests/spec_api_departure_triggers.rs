// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-FMT-003, REQ-EVENT-002. CR 603.6c, 800.4a. The permanents of a player who leaves the game
//! make the remaining players' leaves-the-battlefield abilities trigger.
#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::format::preset;
use fineprint_core::view::Viewer;
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);
const WATCHER: &str = "test.watcher";
const BODY: &str = "test.body";
const BOUNCE: &str = "test.bounce";

/// A free card of one type.
fn card(id: &str, ty: &str, abilities: Value) -> CardDefinitionDSL {
    let mut card = def(GREEN_2_2);
    card.card_def_id = id.into();
    let f = &mut card.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    if ty != "Creature" {
        f.power = None;
        f.toughness = None;
        f.subtypes = vec![];
    }
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    f.abilities = serde_json::from_value(abilities).expect("abilities");
    card.seal().expect("seal")
}

fn def_of<'a>(v: &'a Value, object: &str) -> Option<&'a str> {
    match v {
        Value::Object(m) if m.get("objectId").is_some_and(|id| id == object) => {
            m.get("cardDefId").and_then(Value::as_str)
        }
        Value::Object(m) => m.values().find_map(|v| def_of(v, object)),
        Value::Array(a) => a.iter().find_map(|v| def_of(v, object)),
        _ => None,
    }
}

/// Seat 1 has a permanent that gains 1 life for each event `kind` of a creature; seat 2 has a 2/2. In seat 2's turn the creature leaves: returned to its owner's hand,
/// or with its owner (`concede`). Returns the life seat 1 gained.
fn gained(kind: &str, concede: bool) -> i64 {
    let watcher = card(
        WATCHER,
        "Artifact",
        json!([{"kind":"TRIGGERED","abilityId":"w","functionsIn":["BATTLEFIELD"],
            "trigger":{"mode":"EVENT","event":{"kind":kind,"subject":{"pred":"IS_CREATURE"}}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                "amount":{"LITERAL":1}}]}]),
    );
    let bounce = card(
        BOUNCE,
        "Sorcery",
        json!([{"kind":"SPELL","abilityId":"s","effect":[
            {"op":"MOVE","objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},"toZone":"HAND"}]}]),
    );
    let mut format = preset("multiplayer").expect("preset");
    format.starting_life = 27;
    format.deck.max_copies = 60;
    format.deck.min_main = 8;
    format.starting_hand_size = 6;
    let mut config = config_with(
        format,
        vec![
            deck(&[(WATCHER, 8)]),
            deck(&[(BODY, 4), (BOUNCE, 4)]),
            deck(&[(ID_LAND_GREEN, 8)]),
        ],
    );
    config.starting_player = Some(P1);
    let mut e = RulesEngine::new();
    let mut defs = library();
    defs.extend([watcher, card(BODY, "Creature", json!([])), bounce]);
    let r = e.register_card_definitions(defs);
    assert!(r.rejected.is_empty(), "{r:?}");
    let s = start(&mut e, config, 78);
    let mut script = vec![(P1, WATCHER), (P2, BODY)];
    if !concede {
        script.push((P2, BOUNCE));
    }
    let mut done = 0;
    let mut left = false;
    let mut quiet = 0;
    for _ in 0..400 {
        let q = pending(&e, s).expect("decision");
        let view = |p| json!(e.get_player_view(s, Viewer::Player(p)).expect("view"));
        let v = view(P1);
        let mut answer = scripted_answer(&q);
        if let ChoicePayload::PriorityAction { actions, .. } = &q.payload
            && v["zones"]["stack"] == json!([])
        {
            let battlefield = v["zones"]["battlefield"].to_string();
            if let Some(&(player, name)) = script.get(done) {
                let zones = view(q.chooser)["zones"].clone();
                if q.chooser == player
                    && let Some(a) = actions.iter().find(|a| {
                        matches!(a, ChoiceResponse::InitiateCast { object, .. }
                            if def_of(&zones, &format!("OBJ_{}", object.get())) == Some(name))
                    })
                {
                    answer = a.clone();
                    done += 1;
                }
            } else if concede && !left {
                assert!(battlefield.contains(BODY) && battlefield.contains(WATCHER));
                assert!(e.concede(s, P2).expect("departure").game_over.is_none());
                left = true;
                continue;
            } else {
                assert!(!battlefield.contains(BODY));
                quiet += 1;
                if quiet == 3 {
                    return v["players"][0]["life"].as_i64().expect("life") - 27;
                }
            }
        }
        respond(&mut e, s, q.chooser, q.request_id, answer)
            .unwrap_or_else(|x| panic!("{q:?}: {x:?}"));
    }
    panic!("script stopped at {done}")
}

/// REQ-FMT-003, REQ-EVENT-002. CR 603.6c: the ability triggers just as when the creature is
/// returned to its owner's hand.
#[test]
fn req_fmt_003_departure_triggers_leaves_the_battlefield() {
    assert_eq!(gained("LEAVES_BATTLEFIELD", false), 1);
    assert_eq!(gained("LEAVES_BATTLEFIELD", true), 1);
}

/// REQ-FMT-003, REQ-EVENT-002. CR 603.6c, 800.4a: a permanent that leaves the game is put into no
/// other zone, so abilities that look for one do not trigger.
#[test]
fn req_fmt_003_departure_is_no_death_or_exile() {
    for kind in ["DIES", "PUT_INTO_GRAVEYARD", "EXILED", "RETURNED_TO_HAND"] {
        assert_eq!(gained(kind, true), 0, "{kind}");
    }
}
