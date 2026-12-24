// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-003, REQ-TEST-001. `ATTR` of an object that has gone reads its last known
//! information, through any reference and after a move to any zone, and never the new object
//! (CR 608.2h, 113.7a, 400.7). Only information is read, and an illegal target gives none
//! (CR 608.2b). Black-box: written from the brief of issue #384 (decision 2).

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

/// A 2/2 that every test makes a 5/5 with three counters.
const FISH: &str = "test.fish";
/// Another 2/2.
const BEAR: &str = "test.bear";
const GEAR: &str = "test.gear";
const ZONES: [&str; 4] = ["HAND", "LIBRARY", "GRAVEYARD", "EXILE"];
/// The power of the grown fish.
const GROWN: i64 = 5;

fn bear(id: &str, subtype: &str) -> CardDefinitionDSL {
    card(id, "Creature", &[subtype], "{0}", json!([]))
}

/// Player 1's fish and bear are on the battlefield, the fish is a 5/5, and `buttons` can be
/// used. "fish" and "grow" put the fish back and make it a 5/5 again.
fn table(mut cards: Vec<CardDefinitionDSL>, buttons: Vec<Value>) -> Game {
    cards.extend([bear(FISH, "Fish"), bear(BEAR, "Bear")]);
    let mine = |name: &str| {
        let cards = json!({"zones": ["HAND", "LIBRARY", "GRAVEYARD", "EXILE"], "op": "AND",
            "conditions": [has_subtype(name), {"pred": "OWNED_BY", "player": you()}]});
        json!([move_to(cards, "BATTLEFIELD")])
    };
    let mut all = vec![
        button("fish", &[], mine("Fish")),
        button("bear", &[], mine("Bear")),
        button("grow", &[], json!([counters(kin("Fish"), "+1/+1", 3)])),
        button("bounce", &[], json!([move_to(kin("Fish"), "HAND")])),
    ];
    all.extend(buttons);
    let mut g = Game::new(2, cards, all);
    g.press("bear", &[]);
    grown_fish(&mut g);
    g
}
fn grown_fish(g: &mut Game) {
    g.press("fish", &[]);
    g.press("grow", &[]);
    assert_eq!(g.power(FISH), GROWN);
}
/// What player 1 gains while `ability` resolves.
fn gained(g: &mut Game, ability: &str, aim: &[&str]) -> i64 {
    let life = g.life(1);
    g.press(ability, aim);
    g.life(1) - life
}
/// Resolves "move the fish to a zone, then gain life equal to its power" for every zone, with
/// `effect` making the instructions, and gives what was gained.
fn after_moves(aim: &[&str], targets: &[Value], effect: impl Fn(&str) -> Value) -> Vec<i64> {
    let buttons = ZONES
        .iter()
        .map(|zone| button(zone, targets, effect(zone)))
        .collect();
    let mut g = table(vec![], buttons);
    let mut out = vec![];
    for zone in ZONES {
        if g.permanents(FISH).is_empty() {
            grown_fish(&mut g);
        }
        out.push(gained(&mut g, zone, aim));
        assert_eq!(g.permanents(FISH).len(), 0, "moved to {zone}");
    }
    out
}

/// Control, REQ-DSL-003, CR 608.2h: the same reads while the fish is still on the battlefield.
#[test]
fn req_dsl_003_cr_608_2h_control_current_information_before_the_move() {
    let read = after_moves(&[FISH], &[of_type("Creature")], |zone| {
        json!([gain(power_of(target(0))), move_to(target(0), zone)])
    });
    assert_eq!(read, [GROWN; 4]);
}

/// REQ-DSL-003, CR 608.2h, 400.7: a target the same effect moved. Its counters count, so this is
/// not the printed value of the new object.
#[test]
fn req_dsl_003_cr_608_2h_target_moved_by_the_same_effect() {
    let read = after_moves(&[FISH], &[of_type("Creature")], |zone| {
        json!([move_to(target(0), zone), gain(power_of(target(0)))])
    });
    assert_eq!(read, [GROWN; 4]);
}

/// REQ-DSL-003, CR 608.2h: the object a loop goes over.
#[test]
fn req_dsl_003_cr_608_2h_bound_object_moved_by_the_same_effect() {
    let read = after_moves(&[], &[], |zone| {
        json!([{"op": "FOR_EACH", "iterator": kin("Fish"), "bind": "$it",
            "body": [move_to(bound("$it"), zone), gain(power_of(bound("$it")))]}])
    });
    assert_eq!(read, [GROWN; 4]);
}

/// REQ-DSL-003, CR 608.2h: an object the effect remembered, through each reference that names it.
/// The first read is before the move.
#[test]
fn req_dsl_003_cr_608_2h_remembered_object_moved_by_the_same_effect() {
    for (into, name, key) in [
        ("MEMORY", "REMEMBERED", "key"),
        ("MEMORY", "CHOSEN", "key"),
        ("LINKED", "LINKED", "linkId"),
    ] {
        let it = json!({"ref": name, key: "it"});
        let read = after_moves(&[], &[], |zone| {
            json!([
                {"op": "REMEMBER", "key": "it", "into": into, "objects": kin("Fish")},
                {"op": "GAIN_LIFE", "player": you(), "amount": {"MATH": {"op": "MUL",
                    "lhs": lit(100), "rhs": power_of(it.clone())}}},
                move_to(kin("Fish"), zone),
                gain(power_of(it.clone())),
            ])
        });
        assert_eq!(read, [100 * GROWN + GROWN; 4], "{name}");
    }
}

/// REQ-DSL-003, CR 608.2h: every characteristic is the one the object last had, with a
/// continuous effect as well as counters.
#[test]
fn req_dsl_003_cr_608_2h_modified_values_as_they_last_were() {
    let read = |id: &str, what: Value| {
        button(
            id,
            &[of_type("Creature")],
            json!([move_to(target(0), "HAND"), gain(attr(target(0), what))]),
        )
    };
    let pump = char_effect(
        "7c",
        kin("Fish"),
        json!({"op": "MODIFY_PT", "power": 4, "toughness": 1}),
    );
    let mut g = table(
        vec![],
        vec![
            button(
                "pump",
                &[],
                json!([lasting("UNTIL_END_OF_TURN", json!([pump]))]),
            ),
            read("power", json!("POWER")),
            read("toughness", json!("TOUGHNESS")),
            read("counters", json!({"COUNTERS": "+1/+1"})),
        ],
    );
    let mut seen = vec![];
    for ability in ["power", "toughness", "counters"] {
        if g.permanents(FISH).is_empty() {
            grown_fish(&mut g);
        }
        g.press("pump", &[]);
        assert_eq!(g.power(FISH), GROWN + 4);
        seen.push(gained(&mut g, ability, &[FISH]));
    }
    assert_eq!(seen, [GROWN + 4, GROWN + 1, 3]);
}

/// REQ-DSL-003, CR 608.2h: the host of an Equipment that its ability moved, through each of the
/// attached forms. An Equipment that is attached to nothing names nothing and gives 0.
#[test]
fn req_dsl_003_cr_608_2h_host_moved_by_an_ability_of_its_equipment() {
    for name in ["EQUIPPED", "ENCHANTED", "ATTACHED_TO"] {
        let host = json!({"ref": name});
        let gear = card(
            GEAR,
            "Artifact",
            &["Equipment"],
            "{0}",
            json!([
                button("equip", &[], json!([attach(itself(), kin("Fish"))])),
                button("read", &[], json!([gain(power_of(host.clone()))])),
                button(
                    "toss",
                    &[],
                    json!([move_to(host.clone(), "HAND"), gain(power_of(host.clone()))])
                ),
            ]),
        );
        let arm = button(
            "arm",
            &[],
            json!([move_to(
                json!({"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
                    has_subtype("Equipment"), {"pred": "OWNED_BY", "player": you()}]}),
                "BATTLEFIELD"
            )]),
        );
        let mut g = table(vec![gear], vec![arm]);
        g.press("arm", &[]);
        let mut read = vec![];
        for ability in ["read", "equip", "read", "toss"] {
            let life = g.life(1);
            g.take(GEAR, Some(ability), &[]);
            g.settle();
            read.push(g.life(1) - life);
        }
        assert_eq!(g.permanents(FISH).len(), 0);
        assert_eq!(read, [0, 0, GROWN, GROWN], "{name}");
    }
}

/// "At the beginning of the end step, `effect`", with the fish captured as `$it`.
fn later(effect: Value) -> Value {
    json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "captures": {"$it": kin("Fish")},
        "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": you()}, "effect": effect})
}

/// REQ-DSL-003, CR 608.2h, 113.7a: a delayed trigger that reads an object which left before,
/// moved by the effect that made the trigger or by another one.
#[test]
fn req_dsl_003_cr_608_2h_delayed_trigger_reads_a_gone_object() {
    let read = || json!([gain(power_of(bound("$it")))]);
    for zone in ZONES {
        let mut g = table(
            vec![],
            vec![
                button("plan", &[], json!([later(read())])),
                button(
                    "both",
                    &[],
                    json!([later(read()), move_to(kin("Fish"), zone)]),
                ),
                button("move", &[], json!([move_to(kin("Fish"), zone)])),
            ],
        );
        let life = g.life(1);
        g.press("plan", &[]);
        g.press("both", &[]);
        assert_eq!(g.permanents(FISH).len(), 0);
        assert_eq!(g.life(1), life, "not yet");
        g.main_of(P2);
        assert_eq!(g.life(1), life + 2 * GROWN, "{zone}");
    }
}

/// Control, REQ-DSL-003: the delayed trigger reads the object that is still there as it is then.
#[test]
fn req_dsl_003_cr_608_2h_control_delayed_trigger_reads_a_present_object() {
    let plan = button(
        "plan",
        &[],
        json!([later(json!([gain(power_of(bound("$it")))]))]),
    );
    let mut g = table(vec![], vec![plan]);
    let life = g.life(1);
    g.press("plan", &[]);
    g.press("grow", &[]);
    g.main_of(P2);
    assert_eq!(g.life(1), life + GROWN + 3);
}

/// REQ-DSL-003, CR 608.2h, 400.7: the card is back as a new, smaller object. The delayed trigger
/// still reads the old one, and its action does not touch the new one.
#[test]
fn req_dsl_003_cr_400_7_new_object_is_neither_read_nor_changed() {
    let plan = later(json!([
        gain(power_of(bound("$it"))),
        counters(bound("$it"), "+1/+1", 1),
        move_to(bound("$it"), "EXILE"),
    ]));
    let mut g = table(vec![], vec![button("plan", &[], json!([plan]))]);
    g.press("plan", &[]);
    g.press("bounce", &[]);
    g.press("fish", &[]);
    assert_eq!(g.power(FISH), 2, "a new object");
    let (life, id) = (g.life(1), g.wire(FISH));
    g.main_of(P2);
    assert_eq!(g.wire(FISH), id, "the new object stays");
    assert_eq!(g.power(FISH), 2, "the new object gets no counter");
    assert_eq!(g.life(1), life + GROWN);
}

/// REQ-DSL-003, CR 608.2h, 113.7a: an ordinary bounce in response, of the object a triggered
/// ability bound from its event.
#[test]
fn req_dsl_003_cr_608_2h_bound_event_object_bounced_in_response() {
    let mut trigger = on_event("COUNTERS_PUT", of_type("Creature"));
    trigger["event"]["bind"] = json!({"object": "$it"});
    let shrine = card(
        "test.shrine",
        "Enchantment",
        &["Shrine"],
        "{0}",
        json!([triggered(
            "w",
            trigger,
            json!([gain(power_of(bound("$it")))])
        )]),
    );
    let raise = button(
        "raise",
        &[],
        json!([move_to(
            json!({"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
                has_subtype("Shrine"), {"pred": "OWNED_BY", "player": you()}]}),
            "BATTLEFIELD"
        )]),
    );
    for respond in [false, true] {
        let mut g = table(vec![shrine.clone()], vec![raise.clone()]);
        g.press("raise", &[]);
        g.press("grow", &[]);
        assert_eq!(g.stack().len(), 1, "one trigger");
        if respond {
            g.press("bounce", &[]);
        }
        let life = g.life(1);
        g.settle();
        assert_eq!(g.life(1), life + GROWN + 3, "in response: {respond}");
    }
}

/// REQ-DSL-003, CR 101.3, 400.7: only information is read. Actions on a target that the effect
/// already moved to a hidden zone do nothing.
#[test]
fn req_dsl_003_cr_101_3_actions_on_a_gone_object_do_nothing() {
    let act = button(
        "act",
        &[of_type("Creature")],
        json!([
            move_to(target(0), "HAND"),
            counters(target(0), "+1/+1", 1),
            move_to(target(0), "BATTLEFIELD"),
            move_to(target(0), "EXILE"),
            {"op": "DESTROY", "objects": target(0)},
        ]),
    );
    let mut g = table(vec![], vec![act]);
    g.press("act", &[FISH]);
    assert_eq!(g.permanents(FISH).len(), 0);
    assert_eq!(g.held("hands", 1, FISH), 1);
}

/// REQ-DSL-003, CR 608.2b: a target that was already illegal when resolution began gives no
/// information. The other target keeps the ability resolving.
#[test]
fn req_dsl_003_cr_608_2b_illegal_target_gives_nothing() {
    let creature = || of_type("Creature");
    let pair = button(
        "pair",
        &[creature(), creature()],
        json!([
            gain(power_of(target(0))),
            move_to(target(0), "HAND"),
            {"op": "GAIN_LIFE", "player": you(), "amount": {"MATH": {"op": "MUL",
                "lhs": lit(100), "rhs": power_of(target(1))}}},
        ]),
    );
    let petrify = char_effect(
        "4",
        kin("Fish"),
        json!({"op": "SET_TYPES", "cardTypes": ["Artifact"]}),
    );
    let petrify = button(
        "petrify",
        &[],
        json!([lasting("UNTIL_END_OF_TURN", json!([petrify]))]),
    );
    for (response, fish) in [(None, GROWN), (Some("bounce"), 0), (Some("petrify"), 0)] {
        let mut g = table(vec![], vec![pair.clone(), petrify.clone()]);
        let life = g.life(1);
        g.begin("pair", &[FISH, BEAR]);
        if let Some(ability) = response {
            g.press(ability, &[]);
        }
        g.settle();
        assert_eq!(g.life(1), life + 200 + fish, "{response:?}");
        let stays = usize::from(response == Some("petrify"));
        assert_eq!(g.permanents(FISH).len(), stays, "{response:?}");
    }
}
