// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Moves to the battlefield and to a graveyard face down, and conditional destination changes
//! (issues #466, #467, #468; CR 404.2, 708.2a, 604.2, 614.1; REQ-CORE-004, REQ-EVENT-001).
//! Black-box, public match API; synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

const SECRET: &str = "test.secret";
const WATCHER: &str = "test.watcher";
const HIDE: &str = "test.hide";
const SHOW: &str = "test.show";
const KILL: &str = "test.kill";
const RULE: &str = "test.rule";

fn creatures_in(zone: &str) -> Value {
    within(zone, has_type("Creature"))
}
/// A 5/9 with "When this enters, gain 100 life" and "Creatures get +10/+0".
fn secret() -> CardDefinitionDSL {
    let own = json!([enters(json!([gain(100)])), anthem("all", lit(10))]);
    with_power(card(SECRET, "Creature", &["Spy"], "{0}", own), 5)
}
/// "Whenever a creature with power 2 enters, gain 1 life."
fn watcher() -> CardDefinitionDSL {
    let two = within(
        "BATTLEFIELD",
        both(&[has_type("Creature"), power("EQ", lit(2))]),
    );
    card(
        WATCHER,
        "Enchantment",
        &[],
        "{0}",
        json!([triggered(
            "seen",
            json!({"kind": "ENTERS", "subject": two}),
            json!([gain(1)])
        )]),
    )
}
/// The one face-down permanent, as player 1 sees it.
#[track_caller]
fn hidden(l: &Live) -> Value {
    let v = l.t.view();
    let all = v["zones"]["battlefield"].as_array().unwrap();
    let down: Vec<_> = all
        .iter()
        .filter(|o| o["status"]["faceDown"] == true)
        .collect();
    assert_eq!(down.len(), 1, "{all:?}");
    down[0].clone()
}
fn size(o: &Value) -> (Value, Value) {
    let c = &o["evaluatedCharacteristics"];
    (c["power"].clone(), c["toughness"].clone())
}

/// REQ-CORE-004, REQ-EVENT-001; CR 708.2, 708.2a: a card moved to the battlefield face down is a
/// 2/2 creature without abilities from the moment it enters, and nobody else learns what it is.
/// Turned face up it has its own characteristics.
#[test]
fn req_core_004_a_card_moved_face_down_shows_only_its_profile() {
    let hide = json!([{"op": "MOVE", "objects": creatures_in("HAND"), "toZone": "BATTLEFIELD",
        "faceDown": true}]);
    let show = json!([{"op": "TURN_FACE_UP", "objects": creatures_in("BATTLEFIELD")}]);
    let mut l = open(&[secret(), watcher(), ritual(HIDE, hide), ritual(SHOW, show)]);
    field(&mut l.t, WATCHER);
    in_hand(&mut l.t, SECRET);
    // A save keeps only the definitions that the match uses.
    in_hand(&mut l.t, SHOW);
    l.play(HIDE);
    assert_eq!(l.life().0, 21, "it entered as a 2/2 without its trigger");
    for mut l in [l.restored(), l] {
        assert_eq!(size(&hidden(&l)), (json!(2), json!(2)));
        for viewer in [Viewer::Player(P2), Viewer::Spectator] {
            let text = seen_by(&l.t, viewer)["zones"].to_string();
            assert!(!text.contains(SECRET), "{viewer:?}: {text}");
        }
        l.play(SHOW);
        assert_eq!(size(&l.permanent(SECRET)), (json!(15), json!(9)));
        assert_eq!(l.life().0, 21, "turning face up is not entering");
        assert_eq!(l.counted(), (0, 0));
    }
}

/// REQ-CORE-004; CR 708.2a: the same for a permanent that a test position puts there face down.
#[test]
fn req_core_004_a_sandbox_permanent_face_down_shows_only_its_profile() {
    let mut l = open(&[secret()]);
    l.arrange(SandboxCommand::SpawnCard {
        card_def_id: SECRET.into(),
        zone: ZoneId::Battlefield,
        position: fineprint_core::zones::Position::Top,
        owner: P1,
        controller: P1,
        face_down: true,
    });
    assert_eq!(size(&hidden(&l)), (json!(2), json!(2)));
    let mut l = open(&[secret()]);
    let it = field(&mut l.t, SECRET);
    for (down, expected) in [(true, (2, 2)), (false, (15, 9))] {
        l.arrange(SandboxCommand::MutatePermanent {
            object: it,
            mutations: vec![PermanentMutation::SetFaceDown(down)],
        });
        let o = if down {
            hidden(&l)
        } else {
            l.permanent(SECRET)
        };
        assert_eq!(size(&o), (json!(expected.0), json!(expected.1)));
    }
}

/// REQ-CORE-004, REQ-EVENT-001; CR 404.2: a card moved to a graveyard face down, or whose
/// face-down move is redirected there, lies there face up for everyone.
#[test]
fn req_core_004_no_card_is_face_down_in_a_graveyard() {
    let down = |zone: &str| {
        json!([{"op": "MOVE", "objects": creatures_in("BATTLEFIELD"), "toZone": zone,
            "faceDown": true}])
    };
    let mut to_graveyard = replacing(
        "there",
        "ZONE_CHANGE",
        json!({"pred": "IS_CREATURE"}),
        json!([{"op": "MODIFY_EVENT", "set": {"to": "GRAVEYARD"}}]),
    );
    to_graveyard["match"]["filters"] = json!({"to": "EXILE"});
    for redirected in [false, true] {
        let zone = if redirected { "EXILE" } else { "GRAVEYARD" };
        let mut l = open(&[
            bear(SECRET, json!([])),
            ritual(HIDE, down(zone)),
            card(RULE, "Artifact", &[], "{0}", json!([to_graveyard.clone()])),
        ]);
        field(&mut l.t, SECRET);
        if redirected {
            field(&mut l.t, RULE);
        }
        l.play(HIDE);
        for l in [l.restored(), l] {
            let all = l.t.objects("graveyards", SECRET);
            assert_eq!(all.len(), 1, "redirected: {redirected}");
            assert_ne!(all[0]["status"]["faceDown"], true);
            for viewer in VIEWERS {
                let text = seen_by(&l.t, viewer)["zones"]["graveyards"].to_string();
                assert!(text.contains(SECRET), "{viewer:?}: {text}");
            }
        }
    }
}

/// REQ-EVENT-001; CR 604.2, 614.1: a replacement that changes the destination applies only while
/// its condition holds, like one that does something instead.
#[test]
fn req_event_001_a_conditional_destination_change_needs_its_condition() {
    let away = json!([{"op": "MODIFY_EVENT", "set": {"to": "EXILE"}}]);
    let instead = json!([{"op": "INSTEAD", "instructions": [
        {"op": "MOVE", "objects": itself(), "toZone": "EXILE"}]}]);
    for (with, life, exiled) in [
        (away.clone(), 30, false),
        (away, 20, true),
        (instead.clone(), 30, false),
        (instead, 20, true),
    ] {
        let mut r = replacing("away", "ZONE_CHANGE", itself(), with.clone());
        r["match"]["filters"] = json!({"to": "GRAVEYARD"});
        r["condition"] = json!({"pred": "COMPARE", "cmp": "GE",
            "lhs": {"PLAYER_ATTR": {"ref": "CONTROLLER", "attr": "LIFE"}}, "rhs": lit(life)});
        let kill = json!([{"op": "DESTROY", "objects": creatures_in("BATTLEFIELD")}]);
        let mut l = open(&[bear(SECRET, json!([r])), ritual(KILL, kill)]);
        field(&mut l.t, SECRET);
        l.play(KILL);
        let at = |zone| find(&l.t, zone, SECRET).is_some();
        assert_eq!(
            (at("exile"), at("graveyards")),
            (exiled, !exiled),
            "{life}: {with}"
        );
    }
}
