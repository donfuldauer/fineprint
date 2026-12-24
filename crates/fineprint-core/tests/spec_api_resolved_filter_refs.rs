// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-010, REQ-TEST-001. The filter of a resolved rule effect keeps the objects, players
//! and numbers its nested references and X had when the effect was applied (CR 608.2h), and is
//! otherwise live, so that later objects can match it (CR 611.2c). Black-box: written from the
//! brief of issue #384 (decision 4).

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

/// Haste creatures: all 2/2, except the 3/3 bear.
const FISH: &str = "test.fish";
const BEAR: &str = "test.bear";
/// Not on the battlefield at first.
const CAT: &str = "test.cat";
const GEAR: &str = "test.gear";

fn creature(id: &str, subtype: &str, cost: &str) -> CardDefinitionDSL {
    let haste = json!([{"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"}]);
    card(id, "Creature", &[subtype], cost, haste)
}
fn put(subtype: &str) -> Value {
    json!([move_to(
        json!({"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
            has_subtype(subtype), {"pred": "OWNED_BY", "player": you()}]}),
        "BATTLEFIELD"
    )])
}
/// "Creatures that match `condition` can't attack", for `duration`.
fn cannot_attack(duration: &str, condition: Value) -> Value {
    let attackers = json!({"zones": ["BATTLEFIELD"], "op": "AND",
        "conditions": [{"pred": "IS_CREATURE"}, condition]});
    lasting(
        duration,
        json!([{"type": "RULE", "kind": "ATTACK_RESTRICTION", "attackers": attackers}]),
    )
}
/// The same until end of turn, as the whole effect.
fn stopped(condition: Value) -> Value {
    json!([cannot_attack("UNTIL_END_OF_TURN", condition)])
}
fn same_as(mut reference: Value) -> Value {
    reference["pred"] = json!("SAME_AS");
    reference
}
fn not(condition: Value) -> Value {
    json!({"op": "NOT", "condition": condition})
}
fn power_up_to(value: Value) -> Value {
    json!({"pred": "POWER", "cmp": "LE", "value": value})
}
fn controlled_by(player: Value) -> Value {
    json!({"pred": "CONTROLLED_BY", "player": player})
}

/// Player 1 has the fish and the bear, and these buttons besides the ones that change the board.
fn table(extra: Vec<CardDefinitionDSL>, buttons: Vec<Value>) -> Game {
    let mut cards = vec![
        creature(FISH, "Fish", "{0}"),
        creature(BEAR, "Bear", "{3}"),
        creature(CAT, "Cat", "{0}"),
    ];
    cards.extend(extra);
    let mut all = vec![
        button("fish", &[], put("Fish")),
        button("bear", &[], put("Bear")),
        button("cat", &[], put("Cat")),
        button("grow_fish", &[], json!([counters(kin("Fish"), "+1/+1", 3)])),
        button("grow_bear", &[], json!([counters(kin("Bear"), "+1/+1", 1)])),
        button("bounce", &[], json!([move_to(kin("Fish"), "HAND")])),
    ];
    all.extend(buttons);
    let mut g = Game::new(2, cards, all);
    for ability in ["fish", "bear", "grow_bear"] {
        g.press(ability, &[]);
    }
    g
}

/// Which of the three creatures may attack in the next combat.
fn attackers(g: &mut Game) -> Vec<&'static str> {
    g.until("an attack or its absence", |g| {
        matches!(
            g.t.request().payload,
            ChoicePayload::DeclareAttackers { .. }
        ) || g.t.view()["turnInfo"]["phase"] == "POSTCOMBAT_MAIN"
    });
    let ChoicePayload::DeclareAttackers { attackers, .. } = g.t.request().payload else {
        return vec![];
    };
    let legal: Vec<_> = attackers.iter().map(|a| a.0).collect();
    [FISH, BEAR, CAT]
        .into_iter()
        .filter(|n| !g.permanents(n).is_empty() && legal.contains(&g.id(n)))
        .collect()
}

/// Control, REQ-DSL-010: without the effect the three creatures may attack, also the one that
/// arrives last.
#[test]
fn req_dsl_010_control_every_creature_may_attack() {
    let mut g = table(vec![], vec![]);
    g.press("cat", &[]);
    assert_eq!(attackers(&mut g), [FISH, BEAR, CAT]);
}

/// Control, REQ-DSL-010, CR 611.2c: a filter without references is live for a rule effect.
#[test]
fn req_dsl_010_cr_611_2c_control_literal_filter_reaches_later_objects() {
    let stop = button("stop", &[], stopped(power_up_to(lit(2))));
    let mut g = table(vec![], vec![stop]);
    g.press("stop", &[]);
    g.press("cat", &[]);
    g.press("grow_fish", &[]);
    assert_eq!(attackers(&mut g), [FISH, BEAR], "the cat matches now");
}

/// REQ-DSL-010, CR 608.2h: "that creature can't attack", with the creature named by a reference
/// inside the filter.
#[test]
fn req_dsl_010_cr_608_2h_object_reference_is_fixed() {
    let remember = |into: &str| {
        json!({"op": "REMEMBER", "key": "it", "into": into,
        "objects": kin("Fish")})
    };
    let stop = |reference: Value| cannot_attack("UNTIL_END_OF_TURN", same_as(reference));
    let cases = [
        (
            "TARGET",
            vec![of_type("Creature")],
            json!([stop(target(0))]),
        ),
        (
            "BOUND",
            vec![],
            json!([{"op": "FOR_EACH", "iterator": kin("Fish"), "bind": "$it",
                "body": [stop(bound("$it"))]}]),
        ),
        (
            "REMEMBERED",
            vec![],
            json!([
                remember("MEMORY"),
                stop(json!({"ref": "REMEMBERED", "key": "it"}))
            ]),
        ),
        (
            "CHOSEN",
            vec![],
            json!([
                remember("MEMORY"),
                stop(json!({"ref": "CHOSEN", "key": "it"}))
            ]),
        ),
        (
            "LINKED",
            vec![],
            json!([
                remember("LINKED"),
                stop(json!({"ref": "LINKED", "linkId": "it"}))
            ]),
        ),
    ];
    for (name, targets, effect) in cases {
        let aim: &[&str] = if targets.is_empty() { &[] } else { &[FISH] };
        let mut g = table(vec![], vec![button("stop", &targets, effect)]);
        g.press("stop", aim);
        g.press("cat", &[]);
        assert_eq!(attackers(&mut g), [BEAR, CAT], "{name}");
    }
}

/// REQ-DSL-010, CR 608.2h, 611.2c: "creatures other than that one can't attack": the exception
/// is fixed, and a creature that arrives later is stopped.
#[test]
fn req_dsl_010_cr_611_2c_exception_is_fixed_and_the_filter_is_live() {
    let stop = button(
        "stop",
        &[of_type("Creature")],
        stopped(not(same_as(target(0)))),
    );
    let mut g = table(vec![], vec![stop]);
    g.press("stop", &[FISH]);
    g.press("cat", &[]);
    assert_eq!(attackers(&mut g), [FISH]);
}

/// REQ-DSL-010, CR 608.2h, 400.7: the fixed object left and came back as a new object, which the
/// filter does not match. Nothing else matches it either.
#[test]
fn req_dsl_010_cr_400_7_object_that_came_back_is_not_matched() {
    let stop = button("stop", &[of_type("Creature")], stopped(same_as(target(0))));
    let mut g = table(vec![], vec![stop]);
    g.press("stop", &[FISH]);
    g.press("bounce", &[]);
    g.press("fish", &[]);
    g.press("cat", &[]);
    assert_eq!(attackers(&mut g), [FISH, BEAR, CAT]);
}

/// REQ-DSL-010, CR 608.2h, 611.2c: "creatures with power up to that creature's can't attack". The
/// number is read once, whatever happens to that creature; which creatures have such a power
/// is seen when they attack.
#[test]
fn req_dsl_010_cr_608_2h_number_read_through_an_object_is_fixed() {
    let stop = button(
        "stop",
        &[of_type("Creature")],
        stopped(power_up_to(power_of(target(0)))),
    );
    // The creature grows out of its own number; it would stop the bear if it were read again.
    let mut g = table(vec![], vec![stop.clone()]);
    g.press("stop", &[FISH]);
    g.press("grow_fish", &[]);
    g.press("cat", &[]);
    assert_eq!(attackers(&mut g), [FISH, BEAR], "grown");
    // The creature leaves.
    let mut g = table(vec![], vec![stop.clone()]);
    g.press("stop", &[FISH]);
    g.press("bounce", &[]);
    g.press("cat", &[]);
    assert_eq!(attackers(&mut g), [BEAR], "gone");
    // Nothing happens.
    let mut g = table(vec![], vec![stop]);
    g.press("stop", &[FISH]);
    assert_eq!(attackers(&mut g), [BEAR], "unchanged");
}

/// REQ-DSL-010, CR 608.2h: a number computed from a player's life total is read once.
#[test]
fn req_dsl_010_cr_608_2h_number_read_through_a_player_is_fixed() {
    // 20 life: up to 2.
    let number = json!({"MATH": {"op": "SUB", "rhs": lit(18),
        "lhs": {"PLAYER_ATTR": {"ref": "CONTROLLER", "attr": "LIFE"}}}});
    for change in [None, Some(10), Some(-10)] {
        let mut buttons = vec![button("stop", &[], stopped(power_up_to(number.clone())))];
        if let Some(n) = change {
            let op = if n > 0 { "GAIN_LIFE" } else { "LOSE_LIFE" };
            let effect = json!([{"op": op, "player": you(), "amount": lit(i64::abs(n))}]);
            buttons.push(button("change", &[], effect));
        }
        let mut g = table(vec![], buttons);
        assert_eq!(g.life(1), 20);
        g.press("stop", &[]);
        if change.is_some() {
            g.press("change", &[]);
        }
        g.press("cat", &[]);
        assert_eq!(attackers(&mut g), [BEAR], "life {change:?}");
    }
}

/// REQ-DSL-010, CR 608.2h: X is the number announced for the spell.
#[test]
fn req_dsl_010_cr_608_2h_x_is_fixed() {
    let spell = json!([{"kind": "SPELL", "abilityId": "run",
        "effect": stopped(power_up_to(json!("X")))}]);
    let spell = card("test.spell", "Sorcery", &[], "{X}{C}", spell);
    let rock = card(
        "test.rock",
        "Artifact",
        &["Treasure"],
        "{0}",
        json!([{"kind": "ACTIVATED", "abilityId": "make", "isManaAbility": true,
            "cost": [{"cost": "TAP_SOURCE"}],
            "effect": [{"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
                "params": {"mana": "{C}{C}{C}{C}"}}]}]),
    );
    for (x, expected) in [
        (1, vec![FISH, BEAR, CAT]),
        (2, vec![BEAR]),
        (3, Vec::<&str>::new()),
    ] {
        let mut g = table(
            vec![spell.clone(), rock.clone()],
            vec![
                button("rock", &[], put("Treasure")),
                button(
                    "draw",
                    &[],
                    json!([move_to(
                        json!({"zones": ["LIBRARY"], "pred": "OWNED_BY", "player": you()}),
                        "HAND"
                    )]),
                ),
            ],
        );
        g.press("draw", &[]);
        g.press("rock", &[]);
        g.x = x;
        g.take("test.spell", None, &[]);
        g.settle();
        assert_eq!(g.held("graveyards", 1, "test.spell"), 1);
        g.press("cat", &[]);
        assert_eq!(attackers(&mut g), expected, "X is {x}");
    }
}

/// Which creatures of player 2 may attack in its turn, after player 1 resolved "creatures
/// `player` controls can't attack" in its own. One of them arrives after that.
fn attackers_of_player_2(targets: &[Value], player: Value, aim: &[&str]) -> Vec<&'static str> {
    let give = |id: &str, subtype: &str| {
        let mut give = put(subtype);
        give[0]["objects"]["conditions"][1]["player"] = json!({"ref": "EACH_OPPONENT"});
        give[0]["underControlOf"] = target(0);
        button(id, &[a_player()], give)
    };
    let stop = json!([cannot_attack("PERMANENT", controlled_by(player))]);
    let cards = vec![creature(FISH, "Fish", "{0}"), creature(CAT, "Cat", "{0}")];
    let buttons = vec![
        give("fish", "Fish"),
        give("cat", "Cat"),
        button("stop", targets, stop),
    ];
    let mut g = Game::new(2, cards, buttons);
    g.press("fish", &["PLAYER_2"]);
    g.press("stop", aim);
    g.press("cat", &["PLAYER_2"]);
    g.main_of(P2);
    attackers(&mut g)
}

/// REQ-DSL-010, CR 608.2h, 611.2c: a player named by a reference inside the filter is fixed, and
/// creatures that player gets later match.
#[test]
fn req_dsl_010_cr_608_2h_player_reference_is_fixed() {
    let target_player = [a_player()];
    assert_eq!(
        attackers_of_player_2(&target_player, target(0), &["PLAYER_2"]),
        Vec::<&str>::new(),
        "the targeted player"
    );
    assert_eq!(
        attackers_of_player_2(&target_player, target(0), &["PLAYER_1"]),
        [FISH, CAT],
        "the other player"
    );
}

/// REQ-DSL-010, CR 608.2h: "the active player" is the one of the moment the effect is applied,
/// not of each later turn.
#[test]
fn req_dsl_010_cr_608_2h_active_player_is_fixed() {
    let read = attackers_of_player_2(&[], json!({"ref": "ACTIVE_PLAYER"}), &[]);
    assert_eq!(read, [FISH, CAT]);
}

/// REQ-DSL-010, CR 608.2h: a reference that names nothing when the effect is applied matches
/// nothing, also when it would name something later.
#[test]
fn req_dsl_010_cr_608_2h_reference_that_names_nothing_matches_nothing() {
    for name in ["EQUIPPED", "ENCHANTED", "ATTACHED_TO"] {
        for (equip_first, expected) in [(true, vec![BEAR]), (false, vec![FISH, BEAR])] {
            let gear = card(
                GEAR,
                "Artifact",
                &["Equipment"],
                "{0}",
                json!([
                    button("equip", &[], json!([attach(itself(), kin("Fish"))])),
                    button("stop", &[], stopped(same_as(json!({"ref": name})))),
                ]),
            );
            let mut g = table(vec![gear], vec![button("gear", &[], put("Equipment"))]);
            g.press("gear", &[]);
            let mut order = ["equip", "stop"];
            if !equip_first {
                order.reverse();
            }
            for ability in order {
                g.take(GEAR, Some(ability), &[]);
                g.settle();
            }
            assert_eq!(g.permanent(GEAR)["attachedTo"], g.wire(FISH).as_str());
            assert_eq!(
                attackers(&mut g),
                expected,
                "{name}, equipped first: {equip_first}"
            );
        }
    }
}

/// REQ-DSL-010, CR 608.2h: the same for a rule that another part of the game reads: "spells with
/// that creature's mana value can't be cast". The creature leaves afterwards.
#[test]
fn req_dsl_010_cr_608_2h_cast_prohibition_keeps_its_number() {
    let mana_value = attr(target(0), json!("MANA_VALUE"));
    let stop = json!([lasting(
        "UNTIL_END_OF_TURN",
        json!([{"type": "RULE", "kind": "PROHIBITION", "action": "CAST",
            "players": {"players": "ALL_PLAYERS"},
            "objects": {"zones": ["STACK"], "pred": "MANA_VALUE", "cmp": "EQ",
                "value": mana_value}}])
    )]);
    let offers = |g: &Game| {
        let ChoicePayload::PriorityAction { actions, .. } = g.t.request().payload else {
            panic!("no priority")
        };
        let casts = actions
            .iter()
            .filter(|a| matches!(a, R::InitiateCast { .. }));
        casts.count()
    };
    // Every card that can be cast without mana has mana value 0, as the fish; the bear has 3.
    for (aim, stops) in [(FISH, true), (BEAR, false)] {
        let mut g = table(
            vec![],
            vec![
                button("stop", &[of_type("Creature")], stop.clone()),
                button("clear", &[], json!([move_to(of_type("Creature"), "EXILE")])),
            ],
        );
        assert!(offers(&g) > 0);
        g.press("stop", &[aim]);
        assert_eq!(offers(&g) == 0, stops, "{aim} present");
        g.press("clear", &[]);
        assert_eq!(offers(&g) == 0, stops, "{aim} gone");
    }
}

/// Control, REQ-DSL-010, CR 611.2c: an effect that changes characteristics keeps the set of
/// objects it had, with the same kind of filter.
#[test]
fn req_dsl_010_cr_611_2c_characteristic_effect_keeps_its_set() {
    let pump = char_effect(
        "7c",
        json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
            {"pred": "IS_CREATURE"}, power_up_to(power_of(target(0)))]}),
        json!({"op": "MODIFY_PT", "power": 10, "toughness": 10}),
    );
    let pump = button(
        "pump",
        &[of_type("Creature")],
        json!([lasting("UNTIL_END_OF_TURN", json!([pump]))]),
    );
    let mut g = table(vec![], vec![pump]);
    g.press("pump", &[FISH]);
    g.press("grow_fish", &[]);
    g.press("cat", &[]);
    assert_eq!([g.power(FISH), g.power(BEAR), g.power(CAT)], [15, 3, 2]);
}
