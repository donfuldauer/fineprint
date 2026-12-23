// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LAYER-002, REQ-CORE-002: an attached object is ordered by when it was last attached
//! (CR 613.7e), and the Role rule reads the same timestamp (CR 704.5z), in a live match.
#[path = "spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

fn attacher(id: &str, subtype: &str, verb: &str, effect: Value) -> CardDefinitionDSL {
    let mut c = card(
        id,
        &["Artifact"],
        None,
        vec![
            json!({"kind":"STATIC","abilityId":"s","effects":[effect]}),
            act(
                verb,
                free(),
                json!([{"op":"ATTACH","objects":{"ref":"SELF"},"to":creatures()}]),
            ),
        ],
    );
    c.faces[0].subtypes = vec![subtype.into()];
    c.seal().unwrap()
}

fn base_pt(n: i64) -> Value {
    json!({"type":"CHAR","layer":"7b","affected":{"ref":"EQUIPPED"},
        "modification":{"op":"SET_BASE_PT","power":n,"toughness":n}})
}

fn bear_power(order: [&str; 2]) -> Value {
    let mut g = Game::new(vec![
        bear(),
        attacher("test.gear_five", "Equipment", "attach_five", base_pt(5)),
        attacher("test.gear_one", "Equipment", "attach_one", base_pt(1)),
    ]);
    for id in ["test.ref_bear", "test.gear_five", "test.gear_one"] {
        g.cast(id);
    }
    for verb in order {
        g.activate(verb);
    }
    g.power("test.ref_bear")
}

/// REQ-LAYER-002, CR 613.7e: the Equipment attached last wins, whichever entered last.
#[test]
fn req_layer_002_last_attached_equipment_applies_last() {
    assert_eq!(bear_power(["attach_five", "attach_one"]), 1);
    assert_eq!(bear_power(["attach_one", "attach_five"]), 5);
}

/// REQ-LAYER-002, CR 613.1f, 613.7e: the same in layer 6, against an effect of a permanent
/// that entered between the Equipment and its attaching.
#[test]
fn req_layer_002_equipment_attached_after_ability_loss_grants() {
    let grant = json!({"type":"CHAR","layer":"6","affected":{"ref":"EQUIPPED"},
        "modification":{"op":"ADD_KEYWORD","keyword":"FLYING"}});
    let strip = card(
        "test.strip",
        &["Enchantment"],
        None,
        vec![
            json!({"kind":"STATIC","abilityId":"s","effects":[{"type":"CHAR","layer":"6",
            "affected":creatures(),"modification":{"op":"REMOVE_ALL_ABILITIES"}}]}),
        ],
    );
    let flies = |attach_first: bool| {
        let mut g = Game::new(vec![
            bear(),
            attacher("test.gear", "Equipment", "attach", grant.clone()),
            strip.clone(),
        ]);
        g.cast("test.ref_bear");
        g.cast("test.gear");
        if attach_first {
            g.activate("attach");
        }
        g.cast("test.strip");
        if !attach_first {
            g.activate("attach");
        }
        g.permanent("test.ref_bear")["evaluatedCharacteristics"]
            .to_string()
            .contains("FLYING")
    };
    assert!(!flies(true));
    assert!(flies(false));
}

/// REQ-SBA-001, CR 704.5z, 613.7e: of two Roles with one controller on one creature the one
/// attached last stays, even if the other entered later.
#[test]
fn req_sba_001_last_attached_role_stays() {
    let host = |id: &str, subtype: &str| {
        let mut c = card(id, &["Creature"], Some((2, 2)), vec![]);
        c.faces[0].subtypes = vec![subtype.into()];
        c.seal().unwrap()
    };
    let role = |id: &str, extra: Vec<Value>| {
        let mut abilities = vec![json!({"kind":"KEYWORD","abilityId":"e","keyword":"ENCHANT",
            "params":{"object":{"pred":"IS_CREATURE"}}})];
        abilities.extend(extra);
        let mut c = card(id, &["Enchantment"], None, abilities);
        c.faces[0].subtypes = vec!["Aura".into(), "Role".into()];
        c.seal().unwrap()
    };
    let go = |verb: &str, subtype: &str| {
        let to = json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":subtype}});
        act(
            verb,
            free(),
            json!([{"op":"ATTACH","objects":{"ref":"SELF"},"to":to}]),
        )
    };
    let mut g = Game::new(vec![
        host("test.elf", "Elf"),
        host("test.goblin", "Goblin"),
        role(
            "test.role_old",
            vec![go("to_elf", "Elf"), go("to_goblin", "Goblin")],
        ),
        role("test.role_new", vec![]),
    ]);
    g.cast("test.elf");
    g.cast("test.role_old");
    g.cast("test.goblin");
    g.activate("to_goblin");
    g.cast("test.role_new");
    let id = |g: &Game, name: &str| g.permanent(name)["objectId"].clone();
    let host_of = |g: &Game, name: &str| g.permanent(name)["attachedTo"].clone();
    let elf = id(&g, "test.elf");
    assert!(
        host_of(&g, "test.role_new")
            .to_string()
            .contains(elf.as_str().unwrap())
    );
    assert_ne!(host_of(&g, "test.role_old"), host_of(&g, "test.role_new"));
    g.activate("to_elf");
    assert_eq!(g.board_ids(), ["test.elf", "test.goblin", "test.role_old"]);
}
