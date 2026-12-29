// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-013, REQ-TURN-001, REQ-TURN-002. Rules in force during the untap step (CR 502.3, #490)
//! and in combat, for the players that they name (CR 509.1b, 510.1a, #491). Black-box, with
//! synthetic cards.

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const LAW: &str = "test.law";
const PLAIN: &str = "test.plain";
const HELD: &str = "test.held";
const LAZY: &str = "test.lazy";
const FISH: &str = "test.fish";
const GOAT: &str = "test.goat";

fn creature(id: &str, subtype: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, "Creature", &[subtype], "{0}", abilities)
}
fn law(rule: &Value) -> CardDefinitionDSL {
    let a = json!([{"kind": "STATIC", "abilityId": "law", "effects": [rule]}]);
    card(LAW, "Enchantment", &["Shrine"], "{0}", a)
}
/// "Put your `subtype` card onto the battlefield."
fn put(id: &str, subtype: &str) -> Value {
    let cards = json!({"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
        has_subtype(subtype), {"pred": "OWNED_BY", "player": you()}]});
    button(id, &[], json!([move_to(cards, "BATTLEFIELD")]))
}
fn tapped(g: &Game, name: &str) -> bool {
    g.permanent(name)["status"]["tapped"] == true
}
fn untap_rule(mut more: Value) -> Value {
    more["type"] = json!("RULE");
    more["kind"] = json!("UNTAP_RULE");
    more
}

/// REQ-DSL-013, REQ-TURN-001; CR 502.3: a normal, a prohibited and an optional untap side by side;
/// the prohibition is a static ability, which then ends, or a resolved effect.
#[test]
fn req_dsl_013_untap_step_obeys_the_rules_in_force() {
    let held = || untap_rule(json!({"objects": kin("Bear"), "untaps": false}));
    let lazy = json!([{"kind": "STATIC", "abilityId": "lazy", "effects": [
        untap_rule(json!({"objects": itself(), "optional": true}))]}]);
    for (printed, leave_tapped) in [(true, true), (true, false), (false, true)] {
        let tap = json!({"op": "TAP_OR_UNTAP", "objects": of_type("Creature"), "action": "TAP"});
        let mut g = Game::new(
            2,
            vec![
                creature(PLAIN, "Fox", json!([])),
                creature(HELD, "Bear", json!([])),
                creature(LAZY, "Owl", lazy.clone()),
                law(&held()),
            ],
            vec![
                put("fox", "Fox"),
                put("bear", "Bear"),
                put("owl", "Owl"),
                put("law", "Shrine"),
                button("tap", &[], json!([tap])),
                button("hold", &[], json!([lasting("PERMANENT", json!([held()]))])),
                button("repeal", &[], json!([move_to(kin("Shrine"), "GRAVEYARD")])),
            ],
        );
        for b in ["fox", "bear", "owl", if printed { "law" } else { "hold" }] {
            g.press(b, &[]);
        }
        g.press("tap", &[]);
        g.main_of(P2);
        g.until("the untap choice", |g| {
            matches!(g.t.request().payload, ChoicePayload::ChooseUntapSet { .. })
        });
        let q = g.t.request();
        assert_eq!(q.chooser, P1);
        let ChoicePayload::ChooseUntapSet { permanents } = q.payload else {
            unreachable!()
        };
        assert_eq!(permanents, [g.id(LAZY)], "only the optional untap is asked");
        g.answer(R::SubmitSet {
            objects: if leave_tapped { vec![] } else { permanents },
        });
        g.main_of(P1);
        assert!(!tapped(&g, PLAIN), "a normal untap");
        assert!(tapped(&g, HELD), "printed {printed}: a prohibited untap");
        assert_eq!(tapped(&g, LAZY), leave_tapped);
        if printed {
            g.press("repeal", &[]);
            assert!(tapped(&g, HELD), "the end of the rule untaps nothing");
            g.main_of(P2);
            g.main_of(P1);
            assert!(!tapped(&g, HELD), "the prohibition has ended");
        }
    }
}

/// REQ-DSL-013; CR 502.3: a prohibition applies in the untap steps of the players it names.
#[test]
fn req_dsl_013_untap_rule_names_players() {
    for (players, holds) in [
        (json!({"ref": "CONTROLLER"}), true),
        (json!({"ref": "EACH_OPPONENT"}), false),
        (json!({"players": "ALL_PLAYERS"}), true),
    ] {
        let rule = untap_rule(json!({"objects": kin("Bear"), "untaps": false, "players": players}));
        let tap = json!({"op": "TAP_OR_UNTAP", "objects": kin("Bear"), "action": "TAP"});
        let mut g = Game::new(
            2,
            vec![creature(HELD, "Bear", json!([])), law(&rule)],
            vec![
                put("bear", "Bear"),
                put("law", "Shrine"),
                button("tap", &[], json!([tap])),
            ],
        );
        for b in ["bear", "law", "tap"] {
            g.press(b, &[]);
        }
        g.main_of(P2);
        g.main_of(P1);
        assert_eq!(tapped(&g, HELD), holds, "{players}");
    }
}

/// Player 1 has the law and attacks with its 2/5 fish; player 2 has a goat.
/// Returns whether the goat may block, and the damage if it doesn't.
fn attacked(rule: &Value) -> (bool, i64) {
    let haste = json!([{"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"}]);
    let mut fish = creature(FISH, "Fish", haste);
    fish.faces[0].toughness = serde_json::from_value(json!(5)).unwrap();
    let mut g = Game::new(
        2,
        vec![
            fish.seal().unwrap(),
            creature(GOAT, "Goat", json!([])),
            law(rule),
        ],
        vec![
            put("law", "Shrine"),
            deploy("fish", "Fish"),
            deploy("goat", "Goat"),
        ],
    );
    g.press("law", &[]);
    g.press("fish", &["PLAYER_1", "PLAYER_1"]);
    g.press("goat", &["PLAYER_2", "PLAYER_2"]);
    g.until("the declaration of attackers", |g| {
        matches!(
            g.t.request().payload,
            ChoicePayload::DeclareAttackers { .. }
        )
    });
    let (fish, life) = (g.id(FISH), g.life(2));
    g.answer(R::SubmitAttackers {
        attacks: vec![(fish, ChoiceTarget::Player(P2))],
    });
    let mut can_block = false;
    while g.t.view()["turnInfo"]["phase"] == "COMBAT" {
        if let ChoicePayload::DeclareBlockers { blockers } = &g.t.request().payload {
            can_block |= blockers.iter().any(|(_, all, _)| all.contains(&fish));
            g.answer(R::SubmitBlockers { blocks: vec![] });
        } else {
            g.step();
        }
    }
    (can_block, life - g.life(2))
}

/// REQ-DSL-013, REQ-TURN-002; CR 509.1b: evasion binds the defending players that it names.
#[test]
fn req_dsl_013_evasion_binds_the_named_defenders() {
    let rule = json!({"type": "RULE", "kind": "EVASION", "attackers": kin("Fish"),
        "blockedOnlyBy": kin("Whale")});
    for (players, binds) in [
        (None, true),
        (Some(json!({"players": "ALL_PLAYERS"})), true),
        (Some(json!({"ref": "EACH_OPPONENT"})), true),
        (Some(json!({"ref": "CONTROLLER"})), false),
    ] {
        let mut rule = rule.clone();
        if let Some(players) = &players {
            rule["players"] = players.clone();
        }
        assert_eq!(attacked(&rule), (!binds, 2), "{players:?}");
    }
}

/// REQ-DSL-013, REQ-TURN-002; CR 510.1a: the players that a damage assignment rule names are the
/// controllers of the creatures that assign.
#[test]
fn req_dsl_013_damage_assignment_binds_the_named_controllers() {
    let rule = json!({"type": "RULE", "kind": "DAMAGE_ASSIGNMENT", "assignment": "TOUGHNESS",
        "objects": of_type("Creature")});
    for (players, damage) in [
        (None, 5),
        (Some(json!({"players": "ALL_PLAYERS"})), 5),
        (Some(json!({"ref": "CONTROLLER"})), 5),
        (Some(json!({"ref": "EACH_OPPONENT"})), 2),
    ] {
        let mut rule = rule.clone();
        if let Some(players) = &players {
            rule["players"] = players.clone();
        }
        assert_eq!(attacked(&rule), (true, damage), "{players:?}");
    }
}
