// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Abilities of a haunting card that trigger in exile on the creature it haunts (REQ-DSL-014,
//! REQ-TRG-001, CR 702.55b, 702.55c): a `linkIds` entry on the HAUNT ability, and a trigger with
//! `functionsIn: ["EXILE"]` whose subject is `{"ref":"LINKED","linkId":…}`. Black-box: public
//! engine API and DSL 2.0 JSON only.

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ForkOptions, IRulesEngine, MatchSessionId};
use fineprint_core::fork::UnknownCardPrior;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use support::*;

/// The card with haunt.
const HERO: &str = "test.hero";
const BEAR: &str = "test.bear";
const WOLF: &str = "test.wolf";
/// What the trigger of the haunting card gains besides the power of the creature.
const HAUNTED: i64 = 100;
/// The power of the bear with three +1/+1 counters.
const GROWN: i64 = 5;

fn haunt(id: &str, link: &str) -> Value {
    json!({"kind": "KEYWORD", "abilityId": id, "keyword": "HAUNT", "linkIds": [link]})
}
/// "When the creature it haunts dies, you gain `amount` life plus life equal to its power."
fn when_it_dies(id: &str, link: &str, amount: i64) -> Value {
    let subject = json!({"ref": "LINKED", "linkId": link});
    let mut trigger = on_event("DIES", subject);
    trigger["event"]["bind"] = json!({"object": "$it"});
    let effect = json!([gain(lit(amount)), gain(power_of(bound("$it")))]);
    let mut a = triggered(id, trigger, effect);
    a["functionsIn"] = json!(["EXILE"]);
    a
}
fn haunting() -> Vec<Value> {
    vec![haunt("k", "h"), when_it_dies("d", "h", HAUNTED)]
}
fn creature(id: &str, kin: &str, abilities: Vec<Value>) -> CardDefinitionDSL {
    card(id, "Creature", &[kin], "{0}", json!(abilities))
}
/// A free sorcery with haunt that gains 1 life.
fn sorcery_with_haunt() -> CardDefinitionDSL {
    sorcery(
        HERO,
        Value::Null,
        json!([gain(lit(1))]),
        &[haunt("k", "h"), when_it_dies("d", "h", HAUNTED)],
    )
}

/// The hero cards of player 1 in `zone`.
fn heroes(zone: &str) -> Value {
    let kinds = json!({"op": "OR", "conditions": [has_subtype("Elf"),
        {"pred": "HAS_CARD_TYPE", "value": {"name": "Sorcery"}}]});
    json!({"zones": [zone], "op": "AND",
        "conditions": [kinds, {"pred": "OWNED_BY", "player": you()}]})
}
/// Player 1 has the console, a bear and a wolf on the battlefield, and the hero in hand.
fn table(hero: CardDefinitionDSL) -> Game {
    let put = |id: &str, kin: &str| {
        let own = json!({"zones": ["HAND", "LIBRARY"], "op": "AND",
            "conditions": [has_subtype(kin), {"pred": "OWNED_BY", "player": you()}]});
        button(id, &[], json!([move_to(own, "BATTLEFIELD")]))
    };
    let artifact = char_effect(
        "4",
        target(0),
        json!({"op": "SET_TYPES", "cardTypes": ["Artifact"]}),
    );
    let any = [json!({"zones": ["BATTLEFIELD"]})];
    let buttons = vec![
        put("bear", "Bear"),
        put("wolf", "Wolf"),
        button("find", &[], json!([move_to(heroes("LIBRARY"), "HAND")])),
        button(
            "kill",
            &any,
            json!([{"op": "DESTROY", "objects": target(0)}]),
        ),
        button("bounce", &any, json!([move_to(target(0), "HAND")])),
        button("grow", &[], json!([counters(kin("Bear"), "+1/+1", 3)])),
        button(
            "petrify",
            &any,
            json!([lasting("PERMANENT", json!([artifact]))]),
        ),
        button("free", &[], json!([move_to(heroes("EXILE"), "GRAVEYARD")])),
        button("exile", &[], json!([move_to(heroes("GRAVEYARD"), "EXILE")])),
    ];
    let cards = vec![
        hero,
        creature(BEAR, "Bear", vec![]),
        creature(WOLF, "Wolf", vec![]),
    ];
    let mut g = Game::new(2, cards, buttons);
    for b in ["bear", "wolf", "find", "grow"] {
        g.press(b, &[]);
    }
    assert_eq!(g.held("hands", 1, HERO), 1);
    g
}
/// What player 1 gains while `ability` of the console is used on `aim` and the stack empties.
fn gained(g: &mut Game, ability: &str, aim: &[&str]) -> i64 {
    let life = g.life(1);
    g.press(ability, aim);
    g.settle();
    g.life(1) - life
}
fn kill(g: &mut Game, name: &str) -> i64 {
    let got = gained(g, "kill", &[name]);
    assert_eq!(g.permanents(name).len(), 0, "{name} died");
    got
}
/// The hero, a creature with `abilities`, died and haunts `whom`.
fn haunts(abilities: Vec<Value>, whom: &str) -> Game {
    let mut g = table(creature(HERO, "Elf", abilities));
    g.take(HERO, None, &[]);
    g.settle();
    g.press("kill", &[HERO, whom]);
    g.settle();
    assert_eq!(g.t.count("exile", HERO), 1, "exiled by haunt");
    g
}

/// Control, REQ-TRG-001, CR 700.4, 603.10a: a trigger of a permanent sees the same deaths, with
/// the last known power, also of a permanent that is no longer a creature.
#[test]
fn req_trg_001_control_death_triggers_on_the_battlefield() {
    for petrified in [false, true] {
        let mut watch = when_it_dies("d", "h", HAUNTED);
        watch["functionsIn"] = json!(["BATTLEFIELD"]);
        watch["trigger"]["event"]["subject"] = json!({"zones": ["BATTLEFIELD"]});
        let mut g = table(creature(HERO, "Elf", vec![watch]));
        g.take(HERO, None, &[]);
        g.settle();
        if petrified {
            g.press("petrify", &[BEAR]);
            let kinds = g.permanent(BEAR)["evaluatedCharacteristics"]["cardTypes"].to_string();
            assert!(!kinds.contains("CREATURE"), "{kinds}");
        }
        let power = if petrified { 0 } else { GROWN };
        assert_eq!(kill(&mut g, BEAR), HAUNTED + power, "{petrified}");
    }
}

/// REQ-DSL-014, REQ-TRG-001, CR 702.55b, 702.55c, 603.10a. The card of a permanent with haunt
/// triggers in exile when the creature it haunts dies, once, and sees its last known power.
#[test]
fn req_trg_001_haunting_permanent_card_sees_the_creature_die() {
    let mut g = haunts(haunting(), BEAR);
    assert_eq!(kill(&mut g, BEAR), HAUNTED + GROWN);
    assert_eq!(g.t.count("exile", HERO), 1, "the card stays in exile");
    assert_eq!(kill(&mut g, WOLF), 0, "another creature");
}

/// REQ-TRG-001, CR 702.55c. The deaths of other creatures do not count, before and after.
#[test]
fn req_trg_001_other_creatures_do_not_count() {
    let mut g = haunts(haunting(), BEAR);
    assert_eq!(kill(&mut g, WOLF), 0, "it does not haunt the wolf");
    assert_eq!(kill(&mut g, BEAR), HAUNTED + GROWN);
    // The hero itself died before it haunted anything (CR 702.55a).
    let g = haunts(haunting(), WOLF);
    assert_eq!(g.life(1), 20);
}

/// REQ-DSL-014, REQ-TRG-001, CR 702.55a, 702.55c. The same for a sorcery with haunt.
#[test]
fn req_trg_001_haunting_sorcery_card_sees_the_creature_die() {
    let mut g = table(sorcery_with_haunt());
    let life = g.life(1);
    g.take(HERO, None, &[BEAR]);
    g.settle();
    assert_eq!(g.life(1), life + 1, "the sorcery resolved");
    assert_eq!(g.t.count("exile", HERO), 1, "exiled by haunt");
    assert_eq!(kill(&mut g, WOLF), 0, "it does not haunt the wolf");
    assert_eq!(kill(&mut g, BEAR), HAUNTED + GROWN);
}

/// REQ-TRG-001, CR 702.55b. The haunted object counts also when it is no longer a creature.
#[test]
fn req_trg_001_haunted_object_that_is_no_creature_any_more() {
    let mut g = haunts(haunting(), BEAR);
    g.press("petrify", &[BEAR]);
    let kinds = g.permanent(BEAR)["evaluatedCharacteristics"]["cardTypes"].to_string();
    assert!(!kinds.contains("CREATURE"), "{kinds}");
    assert_eq!(kill(&mut g, BEAR), HAUNTED, "it has no power");
}

/// REQ-TRG-001, REQ-ZONE-001, CR 702.55b, 400.7. A creature that left the battlefield without
/// dying is not haunted when it comes back.
#[test]
fn req_zone_001_returned_creature_is_not_haunted() {
    let mut g = haunts(haunting(), BEAR);
    assert_eq!(gained(&mut g, "bounce", &[BEAR]), 0, "it did not die");
    g.press("bear", &[]);
    assert_eq!(kill(&mut g, BEAR), 0, "a new object");
}

/// REQ-ZONE-001, CR 702.55b, 702.55c, 400.7. A card that left exile haunts nothing, also not
/// when it is exiled again.
#[test]
fn req_zone_001_card_that_left_exile_haunts_nothing() {
    for again in [false, true] {
        let mut g = haunts(haunting(), BEAR);
        g.press("free", &[]);
        assert_eq!(g.held("graveyards", 1, HERO), 1);
        if again {
            g.press("exile", &[]);
            assert_eq!(g.t.count("exile", HERO), 1);
        }
        assert_eq!(kill(&mut g, BEAR), 0, "exiled again: {again}");
        assert_eq!(kill(&mut g, WOLF), 0, "exiled again: {again}");
    }
}

/// REQ-DSL-014, REQ-TRG-001, CR 702.55b, 400.7, 603.3b, 603.6. Two instances of haunt trigger together,
/// one for the bear and one for the wolf. The one that resolves first exiles the card; the
/// other no longer finds it. So the card haunts one creature, and only the abilities of that
/// instance's link see it die, in both orders.
#[test]
fn req_dsl_014_two_haunts_keep_their_own_links() {
    let mut first = vec![];
    for reverse in [false, true] {
        let abilities = vec![
            haunt("k1", "h1"),
            haunt("k2", "h2"),
            when_it_dies("d1", "h1", HAUNTED),
            when_it_dies("d2", "h2", 2 * HAUNTED),
        ];
        let mut g = table(creature(HERO, "Elf", abilities));
        g.take(HERO, None, &[]);
        g.settle();
        g.reverse = reverse;
        g.press("kill", &[HERO, BEAR, WOLF]);
        assert_eq!(g.stack().len(), 2, "both instances trigger");
        g.settle();
        assert_eq!(g.t.count("exile", HERO), 1);
        let (bear, wolf) = (kill(&mut g, BEAR), kill(&mut g, WOLF));
        // Which target belongs to which instance follows from the order of the triggers.
        let by_one = [
            (HAUNTED + GROWN, 0),
            (2 * HAUNTED + GROWN, 0),
            (0, HAUNTED + 2),
            (0, 2 * HAUNTED + 2),
        ];
        assert!(by_one.contains(&(bear, wolf)), "{reverse}: {bear}, {wolf}");
        first.push(bear.max(wolf) >= 2 * HAUNTED);
    }
    assert_ne!(first[0], first[1], "each instance resolves first once");
}

/// Runs `f` in the session `id` and comes back.
fn within<T>(g: &mut Game, id: MatchSessionId, f: impl FnOnce(&mut Game) -> T) -> T {
    let live = std::mem::replace(&mut g.t.session, id);
    let out = f(g);
    g.t.session = live;
    out
}

/// REQ-API-004, REQ-CORE-007, CR 702.55b, 702.55c. Forks and restored saves keep the link, also
/// one made while the haunt ability is on the stack.
#[test]
fn req_api_004_haunting_survives_forks_and_saves() {
    let mut g = table(creature(HERO, "Elf", haunting()));
    g.take(HERO, None, &[]);
    g.settle();
    g.press("kill", &[HERO, BEAR]);
    assert_eq!(g.stack().len(), 1, "the haunt ability");
    for resolved in [false, true] {
        if resolved {
            g.settle();
        }
        let believed: BTreeMap<_, _> = [HERO, BEAR, WOLF, CONSOLE]
            .map(|id| (id.to_owned(), 10))
            .into();
        let mut copies = vec![];
        for viewer in [None, Some(P1), Some(P2)] {
            let lists = [P1, P2]
                .into_iter()
                .filter(|p: &PlayerId| Some(*p) != viewer)
                .map(|p| (p, believed.clone()))
                .collect();
            let options = ForkOptions {
                determinize_for: viewer,
                fork_salt: Some(3),
                unknown_card_prior: UnknownCardPrior { lists },
            };
            copies.push(g.t.engine.fork_match(g.t.session, options).unwrap());
        }
        let saved = g.t.engine.serialize_state(g.t.session).unwrap();
        copies.push(g.t.engine.deserialize_state(&saved).unwrap());
        for id in copies {
            let got = within(&mut g, id, |g| {
                g.settle();
                (kill(g, WOLF), kill(g, BEAR))
            });
            assert_eq!(got, (0, HAUNTED + GROWN), "resolved: {resolved}");
        }
    }
    assert_eq!(kill(&mut g, BEAR), HAUNTED + GROWN, "the live match");
}
