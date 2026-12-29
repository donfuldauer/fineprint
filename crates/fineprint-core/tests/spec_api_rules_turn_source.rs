// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-003, REQ-DSL-010. An activated ability whose cost or effect moved its source finds the
//! card again inside a compound instruction or with a filter (CR 400.7j, #404), and what an
//! attachment and a pair read after the other object moved (CR 608.2h, 702.95b, 702.95e).
//! Black-box, with synthetic cards.

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_core::api::IRulesEngine;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const HERO: &str = "test.hero";
const BANNER: &str = "test.banner";
const GEAR: &str = "test.gear";
/// The power with which the source left the battlefield: three counters and the banner.
const OLD: i64 = 7;
/// The power of a new permanent under the banner.
const NEW: i64 = 4;

fn activated(cost: Value, effect: Value) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": "a", "cost": cost, "effect": effect})
}
fn free() -> Value {
    json!([{"cost": "PAY_MANA", "mana": "{0}"}])
}
fn sacrifice() -> Value {
    json!([{"cost": "SACRIFICE", "selector": itself(), "count": lit(1)}])
}
fn mine(zones: &[&str], subtype: &str) -> Value {
    json!({"zones": zones, "op": "AND",
        "conditions": [has_subtype(subtype), {"pred": "OWNED_BY", "player": you()}]})
}
fn put(id: &str, subtype: &str) -> Value {
    let cards = mine(&["HAND", "LIBRARY", "GRAVEYARD", "EXILE"], subtype);
    button(id, &[], json!([move_to(cards, "BATTLEFIELD")]))
}
fn banner() -> CardDefinitionDSL {
    let bonus = char_effect(
        "7c",
        kin("Hero"),
        json!({"op": "MODIFY_PT", "power": 2, "toughness": 0}),
    );
    let a = json!([{"kind": "STATIC", "abilityId": "s", "effects": [bonus]}]);
    card(BANNER, "Enchantment", &["Shrine"], "{0}", a)
}
/// A hero with this ability and three counters, under the banner.
fn table(ability: Value, buttons: Vec<Value>) -> Game {
    let hero = card(HERO, "Creature", &["Hero"], "{0}", json!([ability]));
    let mut all = vec![
        put("hero", "Hero"),
        put("banner", "Shrine"),
        button("grow", &[], json!([counters(kin("Hero"), "+1/+1", 3)])),
    ];
    all.extend(buttons);
    let mut g = Game::new(2, vec![hero, banner()], all);
    for b in ["banner", "hero", "grow"] {
        g.press(b, &[]);
    }
    assert_eq!(g.power(HERO), OLD);
    g
}
/// What player 1 gains from the ability of the hero.
fn used(g: &mut Game) -> i64 {
    let life = g.life(1);
    g.take(HERO, Some("a"), &[]);
    g.settle();
    g.life(1) - life
}
fn yes() -> Value {
    json!({"pred": "COMPARE", "cmp": "EQ", "lhs": lit(1), "rhs": lit(1)})
}
fn read() -> Value {
    gain(power_of(itself()))
}

/// Every compound instruction around `body`, by name.
fn compounds(body: &Value) -> Vec<(&'static str, Value)> {
    vec![
        ("MAY", json!({"op": "MAY", "player": you(), "body": body})),
        ("IF", json!({"op": "IF", "cond": yes(), "then": body})),
        (
            "ELSE",
            json!({"op": "IF", "cond": {"op": "NOT", "condition": yes()},
                "then": [gain(lit(0))], "else": body}),
        ),
        (
            "UNLESS",
            json!({"op": "UNLESS", "payer": you(),
                "cost": [{"cost": "PAY_LIFE", "amount": lit(1000)}], "body": body}),
        ),
        (
            "FOR_EACH",
            json!({"op": "FOR_EACH", "iterator": kin("Shrine"), "bind": "$it", "body": body}),
        ),
        (
            "NESTED",
            json!({"op": "MAY", "player": you(),
                "body": [{"op": "IF", "cond": yes(), "then": body}]}),
        ),
    ]
}

/// REQ-DSL-010; CR 400.7j: the cost sacrificed the source, and a compound instruction returns the
/// card. The effect then reads the new permanent, inside the body and after it.
#[test]
fn req_dsl_010_compound_instruction_finds_the_moved_source() {
    let back = || move_to(itself(), "BATTLEFIELD");
    for (name, inside) in compounds(&json!([back(), read()])) {
        let mut g = table(activated(sacrifice(), json!([inside])), vec![]);
        assert_eq!(used(&mut g), NEW, "{name}: read inside");
        assert_eq!(g.power(HERO), NEW, "{name}");
    }
    for (name, first) in compounds(&json!([back()])) {
        let mut g = table(activated(sacrifice(), json!([first, read()])), vec![]);
        assert_eq!(used(&mut g), NEW, "{name}: read after");
        assert_eq!(g.permanents(HERO).len(), 1, "{name}");
    }
}

/// REQ-DSL-010; CR 400.7j, 608.2h: the effect moves the source twice inside one body, or once
/// inside and once after it. Before it is back, it is read as it last existed.
#[test]
fn req_dsl_010_compound_instruction_moves_the_source_twice() {
    let out = || move_to(itself(), "EXILE");
    let back = || move_to(itself(), "BATTLEFIELD");
    for (name, inside) in compounds(&json!([out(), read(), back(), read()])) {
        let mut g = table(activated(free(), json!([inside])), vec![]);
        assert_eq!(used(&mut g), OLD + NEW, "{name}");
        assert_eq!(g.power(HERO), NEW, "{name}");
    }
    for (name, first) in compounds(&json!([out()])) {
        let effect = json!([first, read(), back(), read()]);
        let mut g = table(activated(free(), effect), vec![]);
        assert_eq!(used(&mut g), OLD + NEW, "{name}");
        assert_eq!(g.permanents(HERO).len(), 1, "{name}");
    }
}

/// REQ-DSL-010; CR 400.7j: a filter returns the card, by name or among others.
#[test]
fn req_dsl_010_filter_finds_the_moved_source() {
    let named = json!({"zones": ["GRAVEYARD"], "pred": "SAME_AS", "ref": "SELF"});
    for filter in [named, mine(&["GRAVEYARD"], "Hero")] {
        let back = move_to(filter.clone(), "BATTLEFIELD");
        let mark = || counters(itself(), "+1/+1", 1);
        for effect in [
            json!([back, read(), mark()]),
            json!([{"op": "MAY", "player": you(), "body": [back, read(), mark()]}]),
        ] {
            let mut g = table(activated(sacrifice(), effect), vec![]);
            assert_eq!(used(&mut g), NEW, "{filter}");
            assert_eq!(g.power(HERO), NEW + 1, "{filter}: the new permanent");
        }
    }
}

/// REQ-DSL-010; CR 400.7, 400.7j: the ability finds only what its own cost or effect made of the
/// source. A card that another effect returned first is a new object, and one in a hand is lost.
#[test]
fn req_dsl_010_compound_instruction_follows_only_its_own_move() {
    let out = json!({"op": "MAY", "player": you(), "body": [move_to(itself(), "EXILE"), read()]});
    let mut g = table(activated(sacrifice(), json!([out])), vec![]);
    let life = g.life(1);
    g.take(HERO, Some("a"), &[]);
    // The card returns in response.
    g.press("hero", &[]);
    g.settle();
    assert_eq!(g.life(1) - life, OLD);
    assert_eq!(g.permanents(HERO).len(), 1, "the new object stays");

    let hidden = json!([
        move_to(itself(), "HAND"),
        move_to(itself(), "BATTLEFIELD"),
        read()
    ]);
    let may = json!({"op": "MAY", "player": you(), "body": hidden});
    let mut g = table(activated(sacrifice(), json!([may])), vec![]);
    assert_eq!(used(&mut g), OLD);
    assert_eq!(g.permanents(HERO).len(), 0, "a hidden zone hides the card");
}

/// REQ-DSL-010, REQ-CORE-006; CR 400.7j: a save and restore at the question of the option, and the
/// answer no, change nothing.
#[test]
fn req_dsl_010_compound_source_survives_a_restore() {
    let body = json!([move_to(itself(), "BATTLEFIELD"), read()]);
    let effect = json!([{"op": "MAY", "player": you(), "body": body}, read()]);
    for restore in [false, true] {
        for accept in [true, false] {
            let mut g = table(activated(sacrifice(), effect.clone()), vec![]);
            let life = g.life(1);
            g.take(HERO, Some("a"), &[]);
            g.until("the option", |g| !g.has_priority());
            if restore {
                g.t.session = g.t.restored();
            }
            g.answer(if accept {
                fineprint_core::choice::ChoiceResponse::Yes
            } else {
                fineprint_core::choice::ChoiceResponse::No
            });
            g.settle();
            let expected = if accept { 2 * NEW } else { OLD };
            assert_eq!(g.life(1) - life, expected, "restored {restore}");
            assert_eq!(g.permanents(HERO).len(), usize::from(accept));
            assert!(g.t.engine.get_pending_choice(g.t.session).is_ok());
        }
    }
}

/// REQ-DSL-003; CR 400.7j, 608.2h: the effect of an attachment moves the creature that it was
/// attached to and puts it back, so `ENCHANTED`, `EQUIPPED` and `ATTACHED_TO` read the new
/// permanent; without the return, the creature as it last existed.
#[test]
fn req_dsl_003_attachment_references_read_the_new_permanent() {
    for (reference, kind, subtype) in [
        ("ENCHANTED", "Enchantment", "Aura"),
        ("EQUIPPED", "Artifact", "Equipment"),
        ("ATTACHED_TO", "Artifact", "Equipment"),
    ] {
        for (returns, expected) in [(true, NEW), (false, OLD)] {
            let host = json!({"ref": reference});
            let mut effect = vec![move_to(host.clone(), "EXILE")];
            if returns {
                effect.push(move_to(mine(&["EXILE"], "Hero"), "BATTLEFIELD"));
            }
            effect.push(gain(power_of(host)));
            let mut abilities = vec![activated(free(), json!(effect))];
            if subtype == "Aura" {
                abilities.push(
                    json!({"kind": "KEYWORD", "abilityId": "e", "keyword": "ENCHANT",
                    "params": {"what": "CREATURE"}}),
                );
            }
            let gear = card(GEAR, kind, &[subtype], "{0}", json!(abilities));
            let hero = card(HERO, "Creature", &["Hero"], "{0}", json!([]));
            let mut g = Game::new(
                2,
                vec![hero, banner(), gear],
                vec![
                    put("hero", "Hero"),
                    put("banner", "Shrine"),
                    put("gear", subtype),
                    button("grow", &[], json!([counters(kin("Hero"), "+1/+1", 3)])),
                    button("attach", &[], json!([attach(kin(subtype), kin("Hero"))])),
                ],
            );
            for b in ["banner", "hero", "grow", "gear"] {
                g.press(b, &[]);
            }
            if subtype == "Equipment" {
                g.press("attach", &[]);
            }
            assert_eq!(g.power(HERO), OLD);
            let life = g.life(1);
            g.take(GEAR, Some("a"), &[]);
            g.settle();
            assert_eq!(
                g.life(1) - life,
                expected,
                "{reference} returned: {returns}"
            );
        }
    }
}
