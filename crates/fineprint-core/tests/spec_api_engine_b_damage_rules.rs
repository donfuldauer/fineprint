// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Changes to damage that a resolved spell or ability starts, that hand the handled amount to
//! instructions, or that heal earlier damage (REQ-EVENT-001, REQ-DSL-009, REQ-DSL-014;
//! CR 609.7a, 614.1a, 614.5, 614.9, 615.5, 615.7, 615.8, 615.12). Public API; synthetic cards.

#[path = "spec_api_registration_support.rs"]
mod support;

use support::*;

const BODY: &str = "test.body";
const LAW: &str = "test.law";

fn amount() -> Value {
    json!({"MEMORY": "event.amount"})
}
fn hit(to: Value, n: i64) -> Value {
    json!([damage(to, lit(n))])
}
fn the_body() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
/// "This turn, `with` for damage to `to`", as the effect of a resolving ability.
fn rule(to: Value, with: Value, limit: (&str, Value)) -> Value {
    let mut effect = json!({"type": "RULE", "kind": "DAMAGE_RULE",
        "ability": replacing("change", "DAMAGE_DEALT", to, with)});
    if !limit.0.is_empty() {
        effect[limit.0] = limit.1;
    }
    json!([{"op": "CREATE_CONTINUOUS_EFFECT", "effects": [effect],
        "duration": {"kind": "UNTIL_END_OF_TURN"}}])
}
fn prevent_then(instructions: Value) -> Value {
    json!([{"op": "PREVENT"}, {"op": "INSTEAD", "instructions": instructions}])
}
fn marked(t: &Table, id: &str) -> i64 {
    t.objects("battlefield", id)[0]["markedDamage"]
        .as_i64()
        .unwrap()
}
/// Uses the console ability `id`, which costs 1 life, and gives the change of player 1's life
/// apart from that cost.
fn change_of(t: &mut Table, console: ObjectId, id: &str) -> i64 {
    let before = t.life(1);
    activate(t, console, id);
    complete(t);
    t.life(1) - before + 1
}

/// REQ-EVENT-001, REQ-DSL-009, CR 615.5, 615.7: "prevent the next 3 damage; you gain that much
/// life" uses up its amount over several events, and gives life for what it prevented only.
#[test]
fn req_event_001_a_pool_prevents_in_parts_and_hands_over_each_part() {
    let shield = rule(
        you(),
        prevent_then(json!([gains(amount())])),
        ("pool", lit(3)),
    );
    let mut t = game(vec![console(&[
        ("shield", shield),
        ("two", hit(you(), 2)),
        ("five", hit(you(), 5)),
    ])]);
    let c = field(&mut t, CONSOLE);
    assert_eq!(change_of(&mut t, c, "shield"), 0);
    assert_eq!(change_of(&mut t, c, "two"), 2, "2 prevented, 2 gained");
    assert_eq!(change_of(&mut t, c, "five"), -3, "1 prevented, 1 gained");
    assert_eq!(change_of(&mut t, c, "two"), -2, "the shield is used up");
}

/// REQ-EVENT-001, CR 615.8: "the next time" applies to one event, whatever its amount.
#[test]
fn req_event_001_the_next_time_applies_once() {
    let shield = rule(
        you(),
        prevent_then(json!([put_on_self("charge", amount())])),
        ("uses", json!(1)),
    );
    let mut t = game(vec![console(&[
        ("shield", shield),
        ("four", hit(you(), 4)),
    ])]);
    let c = field(&mut t, CONSOLE);
    change_of(&mut t, c, "shield");
    assert_eq!(change_of(&mut t, c, "four"), 0);
    let counters = &t.objects("battlefield", CONSOLE)[0]["counters"];
    assert_eq!(counters["charge"], 4, "{counters}");
    assert_eq!(change_of(&mut t, c, "four"), -4);
}

/// REQ-EVENT-001, CR 614.9: a redirection deals the damage to the other recipient, up to its amount.
#[test]
fn req_event_001_a_pool_redirects_a_part_of_the_damage() {
    let to_foe = json!([{"op": "MODIFY_EVENT",
        "set": {"recipient": {"pred": "SAME_AS", "ref": "TARGET", "slot": 0}}}]);
    let mut turn_aside = activated(
        "aside",
        json!([{"cost": "PAY_MANA", "mana": "{0}"}]),
        rule(you(), to_foe, ("pool", lit(2))),
    );
    let foe = both(&[
        json!({"pred": "IS_PLAYER"}),
        json!({"pred": "SAME_AS", "ref": "EACH_OPPONENT"}),
    ]);
    turn_aside["targets"] = json!([{"slot": 0, "selector": foe,
        "min": 1, "max": 1}]);
    let device = card(DEVICE, "Artifact", &[], "{0}", json!([turn_aside]));
    let mut t = game(vec![device, console(&[("three", hit(you(), 3))])]);
    let c = field(&mut t, CONSOLE);
    let d = field(&mut t, DEVICE);
    activate(&mut t, d, "aside");
    complete(&mut t);
    let foe = t.life(2);
    assert_eq!(change_of(&mut t, c, "three"), -1);
    assert_eq!(t.life(2), foe - 2);
    assert_eq!(change_of(&mut t, c, "three"), -3);
}

/// REQ-EVENT-001, CR 615.12: damage that can't be prevented is dealt, and gives no amount.
#[test]
fn req_event_001_damage_that_is_not_prevented_gives_nothing() {
    let shield = rule(
        you(),
        prevent_then(json!([gains(amount())])),
        ("", Value::Null),
    );
    let law = json!([{"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [{"type": "RULE", "kind": "PROHIBITION", "action": "PREVENT_DAMAGE",
            "players": {"players": "ALL_PLAYERS"}}]}]);
    let mut t = game(vec![console(&[
        ("shield", shield),
        ("two", hit(you(), 2)),
        ("law", law),
    ])]);
    let c = field(&mut t, CONSOLE);
    change_of(&mut t, c, "shield");
    assert_eq!(change_of(&mut t, c, "two"), 2);
    change_of(&mut t, c, "law");
    assert_eq!(change_of(&mut t, c, "two"), -2);
}

/// REQ-EVENT-001, REQ-DSL-009: "that damage is dealt, but all other damage already dealt to it is
/// healed" leaves only the newest damage on the creature.
#[test]
fn req_event_001_new_damage_heals_the_earlier_damage() {
    let heals = replacing(
        "heals",
        "DAMAGE_DEALT",
        itself(),
        json!([{"op": "MODIFY_EVENT", "set": {"healEarlier": true}}]),
    );
    let body = with_power(card(BODY, "Creature", &[], "{0}", json!([heals])), 1);
    accepted(&body);
    let mut t = game(vec![
        body,
        console(&[("one", hit(the_body(), 1)), ("eight", hit(the_body(), 8))]),
    ]);
    let c = field(&mut t, CONSOLE);
    field(&mut t, BODY);
    change_of(&mut t, c, "eight");
    assert_eq!(marked(&t, BODY), 8);
    change_of(&mut t, c, "one");
    assert_eq!(marked(&t, BODY), 1, "8 and 1 would destroy it");
    change_of(&mut t, c, "eight");
    assert_eq!(marked(&t, BODY), 8);
}

/// REQ-EVENT-001, CR 614.1a: "that much damage plus X" reads its value as the damage is dealt.
#[test]
fn req_event_001_an_added_amount_is_read_when_the_damage_is_dealt() {
    let count = json!({"COUNT": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}});
    let mut more = replacing(
        "more",
        "DAMAGE_DEALT",
        foes(),
        json!([{"op": "CHANGE_AMOUNT", "add": count}]),
    );
    more["match"]["filters"] = json!({"combat": false});
    let law = card(LAW, "Enchantment", &[], "{0}", json!([more]));
    accepted(&law);
    let mut t = game(vec![
        law,
        creature(BODY, 1),
        console(&[("two", hit(foes(), 2))]),
    ]);
    let c = field(&mut t, CONSOLE);
    field(&mut t, LAW);
    let lost = |t: &mut Table| {
        let before = t.life(2);
        change_of(t, c, "two");
        before - t.life(2)
    };
    assert_eq!(lost(&mut t), 2);
    field(&mut t, BODY);
    assert_eq!(lost(&mut t), 3);
    field(&mut t, BODY);
    assert_eq!(lost(&mut t), 4);
}

/// REQ-EVENT-001, CR 614.5: what a replacement does with the damage doesn't meet the same
/// replacement again.
#[test]
fn req_event_001_a_replacement_does_not_replace_its_own_damage() {
    let back = replacing(
        "back",
        "DAMAGE_DEALT",
        you(),
        json!([{"op": "INSTEAD", "instructions": [damage(you(), lit(1))]}]),
    );
    let law = card(LAW, "Enchantment", &[], "{0}", json!([back]));
    accepted(&law);
    let mut t = game(vec![law, console(&[("six", hit(you(), 6))])]);
    let c = field(&mut t, CONSOLE);
    field(&mut t, LAW);
    assert_eq!(change_of(&mut t, c, "six"), -1);
}

/// REQ-ING-008: registration refuses what a match would ignore or apply without its limit.
#[test]
fn req_ing_008_damage_rules_that_nothing_reads_are_refused() {
    let ability = replacing("a", "DAMAGE_DEALT", you(), json!([{"op": "PREVENT"}]));
    let printed = fixed(
        "law",
        json!([{"type": "RULE", "kind": "DAMAGE_RULE", "ability": ability}]),
    );
    refused(&thing(json!([printed])), &["DAMAGE_RULE"]);
}

/// REQ-EVENT-001, CR 609.7a, 614.9: the source is picked as the effect starts, and the damage that
/// it would deal goes to its controller, once.
#[test]
fn req_event_001_a_picked_source_hits_its_own_controller() {
    let picked = json!({"ref": "BOUND", "var": "$picked"});
    let mut same = picked.clone();
    same["pred"] = json!("SAME_AS");
    let mut ability = replacing(
        "change",
        "DAMAGE_DEALT",
        json!({"op": "OR", "conditions": [{"pred": "IS_PLAYER"}, {"pred": "IS_PERMANENT"}]}),
        json!([{"op": "MODIFY_EVENT", "set": {"recipient":
            {"pred": "SAME_AS", "ref": "CONTROLLER_OF", "of": picked}}}]),
    );
    ability["match"]["filters"] = json!({"source": same});
    let start = json!([{"op": "CHOOSE_FROM", "bind": "$picked",
        "choice": {"kind": "OBJECTS", "chooser": you(), "min": lit(1), "max": lit(1),
            "candidates": {"SELECTOR": {"zones": ["BATTLEFIELD", "STACK", "COMMAND"],
                "pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}}}},
        "body": [{"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
            "effects": [{"type": "RULE", "kind": "DAMAGE_RULE", "ability": ability, "uses": 1}]}]}]);
    let mut t = game(vec![console(&[("start", start), ("two", hit(foes(), 2))])]);
    let c = field(&mut t, CONSOLE);
    change_of(&mut t, c, "start");
    let foe = t.life(2);
    assert_eq!(change_of(&mut t, c, "two"), -2);
    assert_eq!(t.life(2), foe);
    assert_eq!(change_of(&mut t, c, "two"), 0);
    assert_eq!(t.life(2), foe - 2);
}
