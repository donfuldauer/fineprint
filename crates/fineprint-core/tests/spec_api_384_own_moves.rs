// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-003, REQ-EVENT-002, REQ-TEST-001. What `ATTR` reads after the ability's own cost or
//! effect moved the object: the last known information of the object that it was, unless the
//! effect itself put it onto the battlefield (CR 608.2h, 113.7a, 400.7j). What a link refers to
//! (CR 607.2a, 607.3, 400.7, 604.7).

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const HERO: &str = "test.hero";
const BEAR: &str = "test.bear";
const BANNER: &str = "test.banner";
const VAULT: &str = "test.vault";
const ZONES: [&str; 4] = ["HAND", "LIBRARY", "GRAVEYARD", "EXILE"];
/// A 2/2 with three counters.
const GROWN: i64 = 5;
/// The bonus of the banner.
const BONUS: i64 = 2;
/// The power of a new permanent under the banner.
const NEW: i64 = 2 + BONUS;

fn lki() -> Value {
    json!({"ref": "SOURCE_LKI"})
}
fn linked() -> Value {
    json!({"ref": "LINKED", "linkId": "it"})
}
fn hundred(value: Value) -> Value {
    json!({"MATH": {"op": "MUL", "lhs": lit(100), "rhs": value}})
}
/// "You gain life equal to its power", with a hundred times what `SOURCE_LKI` says.
fn both_reads() -> Vec<Value> {
    vec![gain(power_of(itself())), gain(hundred(power_of(lki())))]
}
fn may(body: Value) -> Value {
    json!({"op": "MAY", "player": you(), "body": body})
}
fn cards_in(zones: &[&str], subtype: &str) -> Value {
    json!({"zones": zones, "op": "AND",
        "conditions": [has_subtype(subtype), {"pred": "OWNED_BY", "player": you()}]})
}
fn remember(objects: Value, into: &str) -> Value {
    json!({"op": "REMEMBER", "key": "it", "into": into, "objects": objects})
}
fn activated(id: &str, zone: &str, cost: Value, effect: Value) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": id, "functionsIn": [zone], "cost": cost,
        "effect": effect})
}
fn free() -> Value {
    json!([{"cost": "PAY_MANA", "mana": "{0}"}])
}
fn sacrifice() -> Value {
    json!([{"cost": "SACRIFICE", "selector": itself(), "count": lit(1)}])
}
/// "Whenever a counter is put on an artifact": the button "poke" does that.
fn poked(id: &str, zone: &str, effect: Value) -> Value {
    let mut a = triggered(id, on_event("COUNTERS_PUT", of_type("Artifact")), effect);
    a["functionsIn"] = json!([zone]);
    a
}
fn anthem() -> CardDefinitionDSL {
    let bonus = char_effect(
        "7c",
        kin("Hero"),
        json!({"op": "MODIFY_PT", "power": BONUS, "toughness": 0}),
    );
    card(
        BANNER,
        "Enchantment",
        &["Shrine"],
        "{0}",
        json!([{"kind": "STATIC", "abilityId": "s", "effects": [bonus]}]),
    )
}
fn hero(abilities: Vec<Value>) -> CardDefinitionDSL {
    card(HERO, "Creature", &["Hero"], "{0}", json!(abilities))
}

/// Player 1 has the console with `buttons`, a bear on the battlefield, and `cards` in hand.
fn table(mut cards: Vec<CardDefinitionDSL>, buttons: Vec<Value>) -> Game {
    cards.push(card(BEAR, "Creature", &["Bear"], "{0}", json!([])));
    let put = |id: &str, subtype: &str| {
        button(
            id,
            &[],
            json!([move_to(cards_in(&ZONES, subtype), "BATTLEFIELD")]),
        )
    };
    let mut all = vec![
        put("bear", "Bear"),
        put("hero", "Hero"),
        put("banner", "Shrine"),
        put("vault", "Clue"),
        button("grow", &[], json!([counters(kin("Hero"), "+1/+1", 3)])),
        button("poke", &[], json!([counters(itself(), "charge", 1)])),
        button("bounce", &[], json!([move_to(kin("Hero"), "HAND")])),
        button("bury", &[], json!([move_to(kin("Hero"), "GRAVEYARD")])),
        button(
            "discard",
            &[],
            json!([move_to(cards_in(&["HAND", "LIBRARY"], "Hero"), "GRAVEYARD")]),
        ),
    ];
    all.extend(buttons);
    let mut g = Game::new(2, cards, all);
    g.press("bear", &[]);
    g
}
fn grown(g: &mut Game) {
    g.press("hero", &[]);
    g.press("grow", &[]);
}
/// What player 1 gains while `act` runs and the stack empties.
fn gained(g: &mut Game, act: impl Fn(&mut Game)) -> i64 {
    let life = g.life(1);
    act(g);
    g.settle();
    g.life(1) - life
}
/// Uses the free ability "a" of the hero, or lets its triggered ability trigger.
fn go(g: &mut Game, by_trigger: bool) {
    if by_trigger {
        g.press("poke", &[]);
    } else {
        g.take(HERO, Some("a"), &[]);
    }
}
/// The hero with `effect` as its triggered or activated ability that functions in `zone`.
fn hero_with(by_trigger: bool, zone: &str, effect: &Value) -> CardDefinitionDSL {
    hero(vec![if by_trigger {
        poked("a", zone, effect.clone())
    } else {
        activated("a", zone, free(), effect.clone())
    }])
}
/// `first`, then the instructions `then`: in sequence, in one option, and with only the first in
/// an option.
fn shapes(first: Vec<Value>, then: Vec<Value>) -> [Value; 3] {
    let all: Vec<Value> = first.iter().chain(&then).cloned().collect();
    let mut split = vec![may(json!(first))];
    split.extend(then);
    [json!(all), json!([may(json!(all))]), json!(split)]
}

/// CR 608.2h, 113.7a: the source moved by the effect of its activated or triggered ability is read
/// as it last existed on the battlefield.
#[test]
fn req_dsl_003_cr_608_2h_source_moved_by_its_own_effect() {
    for by_trigger in [false, true] {
        for zone in ZONES {
            for effect in shapes(vec![move_to(itself(), zone)], both_reads()) {
                let mut g = table(vec![hero_with(by_trigger, "BATTLEFIELD", &effect)], vec![]);
                grown(&mut g);
                let read = gained(&mut g, |g| go(g, by_trigger));
                assert_eq!(read, 101 * GROWN, "trigger {by_trigger}, {zone}: {effect}");
                assert_eq!(g.permanents(HERO).len(), 0);
            }
        }
    }
}

/// CR 608.2h, 113.7a: the source moved as a cost, with and without an effect that moves the card
/// again. The action still finds the card (CR 400.7j).
#[test]
fn req_dsl_003_cr_113_7a_source_moved_as_a_cost() {
    let exile = json!([{"cost": "EXILE_FROM_ZONE", "zone": "BATTLEFIELD", "selector": itself(),
        "count": lit(1)}]);
    let bounce = json!([{"cost": "RETURN_TO_HAND", "selector": itself()}]);
    for (cost, public) in [(sacrifice(), true), (exile, true), (bounce, false)] {
        for again in [false, true] {
            let mut effect = both_reads();
            if again {
                effect.push(move_to(itself(), "HAND"));
                effect.extend(both_reads());
            }
            let a = activated("a", "BATTLEFIELD", cost.clone(), json!(effect));
            let mut g = table(vec![hero(vec![a])], vec![]);
            grown(&mut g);
            let read = gained(&mut g, |g| go(g, false));
            let times = if again { 2 } else { 1 };
            assert_eq!(read, times * 101 * GROWN, "{cost} {again}");
            let held = usize::from(again || !public);
            assert_eq!(g.held("hands", 1, HERO), held, "{cost} {again}");
        }
    }
}

/// CR 400.7j: the effect put its source from the graveyard onto the battlefield under an anthem,
/// so it reads the new permanent; `SOURCE_LKI` is still the card.
#[test]
fn req_dsl_003_cr_400_7j_source_put_onto_the_battlefield() {
    for by_trigger in [false, true] {
        for effect in shapes(vec![move_to(itself(), "BATTLEFIELD")], both_reads()) {
            let hero = hero_with(by_trigger, "GRAVEYARD", &effect);
            let mut g = table(vec![hero, anthem()], vec![]);
            g.press("banner", &[]);
            g.press("discard", &[]);
            let read = gained(&mut g, |g| go(g, by_trigger));
            assert_eq!(read, NEW + 200, "trigger {by_trigger}: {effect}");
            assert_eq!(g.power(HERO), NEW);
        }
    }
}

/// CR 400.7j, 604.3: a power that a characteristic-defining ability sets is the one that it has on
/// the battlefield. Moved from the graveyard to another zone, it is the one from the graveyard.
#[test]
fn req_dsl_003_cr_400_7j_characteristic_defining_power() {
    // The number of creature cards in `zone`; the bear is always on the battlefield.
    let sized = |zone: &str| {
        let mut e = char_effect(
            "7a",
            itself(),
            json!({"op": "SET_BASE_PT", "power": {"COUNT": {"zones": [zone],
                "pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}}}, "toughness": 4}),
        );
        e["isCDA"] = json!(true);
        json!({"kind": "STATIC", "abilityId": "s", "effects": [e]})
    };
    for (counted, to, expected) in [
        ("BATTLEFIELD", "BATTLEFIELD", 2),
        ("GRAVEYARD", "BATTLEFIELD", 0),
        ("GRAVEYARD", "EXILE", 1),
        ("GRAVEYARD", "HAND", 1),
    ] {
        let effect = json!([move_to(itself(), to), gain(power_of(itself()))]);
        for by_trigger in [false, true] {
            let mut card = hero_with(by_trigger, "GRAVEYARD", &effect);
            let own = serde_json::from_value(sized(counted)).unwrap();
            card.faces[0].abilities.push(own);
            let mut g = table(vec![card.seal().unwrap()], vec![]);
            g.press("discard", &[]);
            let read = gained(&mut g, |g| go(g, by_trigger));
            assert_eq!(read, expected, "{counted} to {to}, trigger {by_trigger}");
        }
    }
}

/// CR 400.7j, 608.2h: two moves. The cost or the first instruction moved the source, and the effect
/// put it onto the battlefield, so it reads the new permanent. A third move leaves it at that
/// permanent as it last existed.
#[test]
fn req_dsl_003_cr_400_7j_source_that_comes_back_by_its_own_effect() {
    let back = || move_to(itself(), "BATTLEFIELD");
    let out = || move_to(itself(), "EXILE");
    let old = 100 * (GROWN + BONUS);
    for (cost, moves) in [
        (sacrifice(), vec![back()]),
        (free(), vec![out(), back()]),
        (sacrifice(), vec![back(), counters(itself(), "+1/+1", 1)]),
    ] {
        let grows = i64::try_from(moves.len()).unwrap() - 1;
        let grows = if cost == sacrifice() { grows } else { 0 };
        let effect: Vec<Value> = moves.into_iter().chain(both_reads()).collect();
        let a = activated("a", "BATTLEFIELD", cost, json!(effect));
        let mut g = table(vec![hero(vec![a]), anthem()], vec![]);
        g.press("banner", &[]);
        grown(&mut g);
        let read = gained(&mut g, |g| go(g, false));
        assert_eq!(read, old + NEW + grows, "{effect:?}");
        assert_eq!(g.power(HERO), NEW + grows);
    }
    let effect: Vec<Value> = [out(), back()].into_iter().chain(both_reads()).collect();
    let mut g = table(
        vec![hero_with(true, "BATTLEFIELD", &json!(effect)), anthem()],
        vec![],
    );
    g.press("banner", &[]);
    grown(&mut g);
    assert_eq!(gained(&mut g, |g| go(g, true)), old + NEW);
}

/// CR 608.2h, 400.7: the source was sacrificed as a cost and another effect returned it. It is a new
/// object, which the ability neither reads nor moves.
#[test]
fn req_dsl_003_cr_400_7_source_returned_by_another_effect() {
    for again in [false, true] {
        let mut effect = both_reads();
        if again {
            effect.insert(0, move_to(itself(), "EXILE"));
        }
        let a = activated("a", "BATTLEFIELD", sacrifice(), json!(effect));
        let mut g = table(vec![hero(vec![a])], vec![]);
        grown(&mut g);
        let read = gained(&mut g, |g| {
            go(g, false);
            g.press("hero", &[]);
        });
        assert_eq!(read, 101 * GROWN, "{again}");
        assert_eq!(g.power(HERO), 2, "the new object stays");
    }
}

/// CR 603.10a, 400.7j: a leaves-the-battlefield ability that returns its source reads the new
/// permanent; one that puts it elsewhere, or a card that something else returned, the old one.
#[test]
fn req_event_002_cr_400_7j_dies_trigger_that_moves_its_source() {
    let dies = json!({"kind": "DIES", "subject": itself()});
    for (to, returned, expected) in [
        ("BATTLEFIELD", false, NEW),
        ("EXILE", false, GROWN + BONUS),
        ("HAND", false, GROWN + BONUS),
        ("EXILE", true, GROWN + BONUS),
        ("BATTLEFIELD", true, GROWN + BONUS),
    ] {
        let effect: Vec<Value> = [move_to(itself(), to)]
            .into_iter()
            .chain(both_reads())
            .collect();
        let a = triggered("d", json!({"mode": "EVENT", "event": dies}), json!(effect));
        let mut g = table(vec![hero(vec![a]), anthem()], vec![]);
        g.press("banner", &[]);
        grown(&mut g);
        let read = gained(&mut g, |g| {
            g.press("bury", &[]);
            if returned {
                g.press("hero", &[]);
            }
        });
        assert_eq!(read, expected + 100 * (GROWN + BONUS), "{to} {returned}");
    }
}

/// CR 603.7c, 400.7e, 400.7j: the captured object of a delayed trigger, which its MOVE follows to
/// the graveyard, is read as it last was, unless the move put it onto the battlefield.
#[test]
fn req_event_002_cr_400_7e_captured_object_that_the_trigger_moves() {
    for (to, expected) in [
        ("BATTLEFIELD", NEW),
        ("EXILE", GROWN + BONUS),
        ("HAND", GROWN + BONUS),
    ] {
        let plan = json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true,
            "captures": {"$it": kin("Hero")},
            "trigger": {"mode": "EVENT", "event": {"kind": "DIES", "subject": bound("$it")}},
            "effect": [move_to(bound("$it"), to), gain(power_of(bound("$it")))]});
        let mut g = table(
            vec![hero(vec![]), anthem()],
            vec![button("plan", &[], json!([plan]))],
        );
        g.press("banner", &[]);
        grown(&mut g);
        g.press("plan", &[]);
        let read = gained(&mut g, |g| g.press("bury", &[]));
        assert_eq!(read, expected, "{to}");
        assert_eq!(g.held("graveyards", 1, HERO), 0, "it moved");
    }
}

/// CR 400.7j: an object that the effect puts onto the battlefield is read as the new permanent,
/// through every reference that names it, also when it left the battlefield first.
#[test]
fn req_dsl_003_cr_400_7j_other_references_read_the_new_permanent() {
    let card = || cards_in(&["GRAVEYARD"], "Hero");
    let key = |name: &str, key: &str| json!({"ref": name, key: "it"});
    let named = [
        (key("LINKED", "linkId"), "LINKED"),
        (key("REMEMBERED", "key"), "MEMORY"),
        (key("CHOSEN", "key"), "MEMORY"),
    ];
    let mut buttons = vec![
        button(
            "TARGET",
            &[card()],
            json!([move_to(target(0), "BATTLEFIELD"), gain(power_of(target(0)))]),
        ),
        button(
            "BOUND",
            &[],
            json!([{"op": "FOR_EACH", "iterator": card(), "bind": "$it", "body": [
                move_to(bound("$it"), "BATTLEFIELD"), gain(power_of(bound("$it")))]}]),
        ),
        button(
            "FLICKER",
            &[of_type("Creature")],
            json!([
                move_to(target(0), "EXILE"),
                move_to(cards_in(&["EXILE"], "Hero"), "BATTLEFIELD"),
                gain(power_of(target(0)))
            ]),
        ),
        // Through a hidden zone, nothing finds the card.
        button(
            "HIDDEN",
            &[of_type("Creature")],
            json!([
                move_to(target(0), "HAND"),
                move_to(cards_in(&["HAND"], "Hero"), "BATTLEFIELD"),
                gain(power_of(target(0)))
            ]),
        ),
    ];
    for (reference, into) in &named {
        buttons.push(button(
            reference["ref"].as_str().unwrap(),
            &[],
            json!([
                remember(card(), into),
                move_to(reference.clone(), "BATTLEFIELD"),
                gain(power_of(reference.clone()))
            ]),
        ));
    }
    let mut g = table(vec![hero(vec![]), anthem()], buttons);
    g.press("banner", &[]);
    g.press("discard", &[]);
    // The only legal target is chosen.
    let read = gained(&mut g, |g| g.t.act(CONSOLE, Some("TARGET")));
    assert_eq!(read, NEW, "TARGET");
    g.press("bury", &[]);
    for name in ["BOUND", "LINKED", "REMEMBERED", "CHOSEN"] {
        assert_eq!(gained(&mut g, |g| g.press(name, &[])), NEW, "{name}");
        g.press("bury", &[]);
    }
    g.press("hero", &[]);
    for (name, expected) in [("FLICKER", NEW), ("HIDDEN", GROWN + BONUS)] {
        g.press("grow", &[]);
        let read = gained(&mut g, |g| g.press(name, &[HERO]));
        assert_eq!(read, expected, "{name}");
        assert_eq!(g.power(HERO), NEW);
    }
}

/// "link": link the hero and the bear, as they are; "read": 1 life for each power through the link.
fn links() -> Vec<Value> {
    vec![
        button("link", &[], json!([remember(kin("Hero"), "LINKED")])),
        button("also", &[], json!([remember(kin("Bear"), "LINKED")])),
        button("read", &[], json!([gain(power_of(linked()))])),
        button(
            "move",
            &[],
            json!([move_to(kin("Hero"), "HAND"), gain(power_of(linked()))]),
        ),
    ]
}

/// CR 607.2a, 607.3, 400.7: a linked card that left before the ability resolved adds nothing, on
/// the stack or before, also when it came back; the others are summed.
#[test]
fn req_dsl_003_cr_607_2a_link_to_a_card_that_left_earlier() {
    let mut g = table(vec![hero(vec![])], links());
    grown(&mut g);
    g.press("link", &[]);
    let read = |g: &mut Game| gained(g, |g| g.press("read", &[]));
    assert_eq!(read(&mut g), GROWN, "control");
    // In response.
    let responded = gained(&mut g, |g| {
        g.begin("read", &[]);
        g.press("bounce", &[]);
    });
    assert_eq!(responded, 0);
    assert_eq!(read(&mut g), 0, "gone before the activation");
    g.press("hero", &[]);
    assert_eq!(read(&mut g), 0, "a new object");
    // Several cards.
    g.press("link", &[]);
    g.press("also", &[]);
    assert_eq!(read(&mut g), 4);
    let responded = gained(&mut g, |g| {
        g.begin("read", &[]);
        g.press("bounce", &[]);
    });
    assert_eq!(responded, 2, "only the bear");
    assert_eq!(read(&mut g), 2);
}

/// CR 608.2h, 607.3: a linked card that this effect moved gives its last value, and what earlier
/// uses linked does not add up.
#[test]
fn req_dsl_003_cr_607_3_link_to_a_card_moved_by_this_effect() {
    let mut g = table(vec![hero(vec![])], links());
    g.press("also", &[]);
    for round in 0..3 {
        grown(&mut g);
        g.press("link", &[]);
        let read = gained(&mut g, |g| g.press("move", &[]));
        assert_eq!(read, GROWN + 2, "round {round}");
    }
}

/// CR 607.2a, 113.7a: the source has gone, as a cost or by the effect, and the linked card is
/// still there.
#[test]
fn req_dsl_003_cr_113_7a_link_of_a_source_that_has_gone() {
    let store = json!([
        remember(kin("Hero"), "LINKED"),
        move_to(linked(), "EXILE"),
        remember(cards_in(&["EXILE"], "Hero"), "LINKED")
    ]);
    let read = || gain(power_of(linked()));
    let back = || move_to(itself(), "HAND");
    for (cost, effect, expected) in [
        (sacrifice(), json!([read()]), 2),
        (sacrifice(), json!([back(), read()]), 2),
        (free(), json!([move_to(itself(), "GRAVEYARD"), read()]), 2),
        (free(), json!([back(), read()]), 2),
        // The linked card is still found by an action.
        (
            free(),
            json!([
                move_to(itself(), "EXILE"),
                move_to(linked(), "BATTLEFIELD"),
                read()
            ]),
            NEW,
        ),
    ] {
        let vault = card(
            VAULT,
            "Artifact",
            &["Clue"],
            "{0}",
            json!([
                activated("store", "BATTLEFIELD", free(), store.clone()),
                activated("cash", "BATTLEFIELD", cost, effect.clone()),
            ]),
        );
        let mut g = table(vec![hero(vec![]), vault, anthem()], vec![]);
        for b in ["banner", "vault", "hero"] {
            g.press(b, &[]);
        }
        g.take(VAULT, Some("store"), &[]);
        g.settle();
        assert_eq!(g.permanents(HERO).len(), 0);
        let life = gained(&mut g, |g| g.take(VAULT, Some("cash"), &[]));
        assert_eq!(g.permanents(VAULT).len(), 0);
        assert_eq!(life, expected, "{effect}");
    }
}

/// CR 608.2h, REQ-CORE-006: a choice in the middle of the resolution, and a save and restore
/// there, do not change what the links and the source give.
#[test]
fn req_dsl_003_cr_608_2h_choice_and_restore_in_the_middle() {
    for restore in [false, true] {
        for earlier in [false, true] {
            let effect = json!([
                move_to(kin("Bear"), "HAND"),
                move_to(itself(), "GRAVEYARD"),
                may(json!([
                    gain(power_of(linked())),
                    gain(hundred(power_of(itself())))
                ])),
            ]);
            let link = json!([
                remember(kin("Bear"), "LINKED"),
                remember(kin("Hero"), "LINKED")
            ]);
            let mut g = table(
                vec![hero(vec![
                    activated("a", "BATTLEFIELD", free(), effect),
                    activated("link", "BATTLEFIELD", free(), link),
                ])],
                vec![button("lose", &[], json!([move_to(kin("Bear"), "HAND")]))],
            );
            grown(&mut g);
            g.take(HERO, Some("link"), &[]);
            g.settle();
            let life = g.life(1);
            g.take(HERO, Some("a"), &[]);
            if earlier {
                g.press("lose", &[]);
            }
            g.until("the option", |g| {
                g.t.request().validate(&ChoiceResponse::Yes).is_ok()
            });
            assert!(!matches!(
                g.t.request().payload,
                ChoicePayload::PriorityAction { .. }
            ));
            if restore {
                let saved = g.t.engine.serialize_state(g.t.session).unwrap();
                let mut engine = RulesEngine::new();
                g.t.session = engine.deserialize_state(&saved).unwrap();
                g.t.engine = engine;
            }
            g.settle();
            let bear = if earlier { 0 } else { 2 };
            let expected = bear + GROWN + 100 * GROWN;
            assert_eq!(g.life(1), life + expected, "{restore} {earlier}");
        }
    }
}

/// CR 614.6, 608.2h, 400.7j: what happens instead of an event can move the source too.
#[test]
fn req_dsl_003_cr_614_6_replacement_that_moves_its_source() {
    for (to, expected) in [("EXILE", GROWN + BONUS), ("BATTLEFIELD", NEW)] {
        let mut body = vec![move_to(itself(), "EXILE")];
        if to == "BATTLEFIELD" {
            body.push(move_to(itself(), to));
        }
        body.extend(both_reads());
        let instead = json!({"kind": "REPLACEMENT", "abilityId": "r",
            "functionsIn": ["BATTLEFIELD"],
            "match": {"event": "ZONE_CHANGE", "affected": itself(),
                "filters": {"from": "BATTLEFIELD", "to": "GRAVEYARD"}},
            "replaceWith": [{"op": "INSTEAD", "instructions": body}]});
        let mut g = table(vec![hero(vec![instead]), anthem()], vec![]);
        g.press("banner", &[]);
        grown(&mut g);
        let read = gained(&mut g, |g| g.press("bury", &[]));
        assert_eq!(read, expected + 100 * (GROWN + BONUS), "{to}");
    }
}

/// CR 604.7, 607.2a: no static ability reads last known information through a link. The power and
/// the selector, where a static ability could name a linked card, are refused with the card.
#[test]
fn req_dsl_003_cr_604_7_static_ability_does_not_read_a_link() {
    let strong = json!({"pred": "COMPARE", "cmp": "GT", "lhs": power_of(linked()), "rhs": lit(0)});
    let bears = json!({"zones": ["BATTLEFIELD"], "op": "AND",
        "conditions": [has_subtype("Bear"), strong]});
    let bonus = |affected: Value, power: Value| {
        char_effect(
            "7c",
            affected,
            json!({"op": "MODIFY_PT", "power": power, "toughness": 0}),
        )
    };
    for (effect, supported) in [
        (bonus(kin("Bear"), lit(1)), true),
        (bonus(kin("Bear"), power_of(linked())), false),
        (bonus(bears, lit(1)), false),
    ] {
        let vault = card(
            VAULT,
            "Artifact",
            &["Clue"],
            "{0}",
            json!([{"kind": "STATIC", "abilityId": "s", "effects": [effect]}]),
        );
        let mut engine = RulesEngine::new();
        engine.register_card_definitions(vec![vault]);
        let report = engine.get_card_support_report();
        let refused = report.iter().any(|r| !r.faults.is_empty());
        assert_eq!(refused, !supported, "{effect}");
    }
}
