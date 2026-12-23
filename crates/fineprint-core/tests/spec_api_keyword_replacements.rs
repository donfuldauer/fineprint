// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword replacement and prevention abilities in live matches (REQ-DSL-014, REQ-EVENT-001).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_dsl::card::CardDefinitionDSL;
use hand::*;
use serde_json::{Value, json};

fn kw(name: &str, params: Value) -> Value {
    let mut k = json!({"kind": "KEYWORD", "abilityId": "kw", "keyword": name});
    if !params.is_null() {
        k["params"] = params;
    }
    k
}

/// The same keyword as a second instance with its own ability id.
fn again(mut keyword: Value) -> Value {
    keyword["abilityId"] = json!("kw2");
    keyword
}

fn creature(id: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, "Creature", &[], "{0}", abilities)
}

fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}

/// `n` damage from this spell to each creature.
fn hit(n: i64) -> Value {
    json!({"op": "DEAL_DAMAGE", "source": {"ref": "SELF"}, "recipients": creatures(),
        "amount": {"LITERAL": n}})
}

/// Whether a 2/2 with `abilities` survives the resolution of `effect`.
fn survives(abilities: Value, effect: Value) -> bool {
    let mut t = Table::new(
        &[
            (creature("test.k", abilities), 1),
            (sorcery("test.hit", Value::Null, effect, &[]), 1),
        ],
        2,
        0,
    );
    t.act("test.k", None);
    t.act("test.hit", None);
    t.count("battlefield", "test.k") == 1
}

// REQ-DSL-014, REQ-EVENT-001. CR 702.64a, 702.64b, 702.64c, 615.7.
#[test]
fn req_dsl_014_absorb_prevents_n_from_each_damage_event() {
    let absorb = kw("ABSORB", json!({"n": 1}));
    assert!(!survives(json!([]), json!([hit(2)])), "control");
    assert!(survives(json!([absorb]), json!([hit(2)])), "702.64a");
    assert!(!survives(json!([absorb]), json!([hit(3)])), "702.64a");
    // CR 702.64b. The same source at another time.
    assert!(survives(json!([absorb]), json!([hit(1), hit(2)])));
    assert!(!survives(json!([absorb]), json!([hit(2), hit(2)])));
    // CR 702.64c.
    let twice = json!([absorb, again(absorb.clone())]);
    assert!(survives(twice.clone(), json!([hit(3)])));
    assert!(!survives(twice, json!([hit(4)])));
}

fn draw(n: i64) -> CardDefinitionDSL {
    sorcery(
        "test.draw",
        Value::Null,
        json!([{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": n}}]),
        &[],
    )
}

fn gain(id: &str, extra: &[Value]) -> CardDefinitionDSL {
    sorcery(
        id,
        Value::Null,
        json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 1}}]),
        extra,
    )
}

fn filler() -> CardDefinitionDSL {
    card("test.filler", "Creature", &[], "{9}", json!([]))
}

/// One spell with DREDGE 3 in the graveyard, `library` cards in the library, then `test.draw`
/// for `n` cards.
fn dredge(library: u32, n: i64, accept: bool) -> Table {
    let mut t = Table::new(
        &[
            (gain("test.k", &[kw("DREDGE", json!({"n": 3}))]), 1),
            (draw(n), 1),
            (filler(), 12),
        ],
        2,
        library,
    );
    // The shuffled library may hold a spell of the test: find a deal that has both in hand.
    for seed in 8.. {
        if t.count("hands", "test.k") == 1 && t.count("hands", "test.draw") == 1 {
            break;
        }
        t = Table::seeded(
            &[
                (gain("test.k", &[kw("DREDGE", json!({"n": 3}))]), 1),
                (draw(n), 1),
                (filler(), 12),
            ],
            2,
            library,
            seed,
        );
    }
    t.act("test.k", None);
    assert_eq!(t.count("graveyards", "test.k"), 1);
    t.asked.clear();
    t.accept = accept;
    t.act("test.draw", None);
    t
}

/// Who was asked to apply or choose a replacement.
fn offered(t: &Table) -> Vec<fineprint_base::ids::PlayerId> {
    t.asked
        .iter()
        .filter(|(_, cr, _)| cr == "CR 616.1")
        .map(|(p, ..)| *p)
        .collect()
}

// REQ-DSL-014, REQ-EVENT-001. CR 702.52a, 614.11a.
#[test]
fn req_dsl_014_dredge_may_replace_a_draw() {
    let t = dredge(6, 1, true);
    assert_eq!(offered(&t), [P1]);
    assert_eq!(t.count("graveyards", "test.filler"), 3);
    assert_eq!(t.count("hands", "test.k"), 1);
    // CR 702.52a. The player may draw instead.
    let t = dredge(6, 1, false);
    assert_eq!(offered(&t), [P1]);
    assert_eq!(t.count("graveyards", "test.filler"), 0);
    assert_eq!(t.count("hands", "test.k"), 0);
    // CR 121.6b. The card left the graveyard, so the second draw is a normal one.
    let before = 14 - 6 - 2;
    let t = dredge(6, 2, true);
    assert_eq!(offered(&t), [P1]);
    assert_eq!(t.count("graveyards", "test.filler"), 3);
    assert_eq!(t.count("hands", "test.k"), 1);
    assert_eq!(t.count("hands", "test.filler"), before + 1);
}

// REQ-DSL-014, REQ-EVENT-001. CR 702.52a, 702.52b.
#[test]
fn req_dsl_014_dredge_needs_enough_library_cards() {
    let t = dredge(3, 1, true);
    assert_eq!(t.count("graveyards", "test.filler"), 3);
    assert_eq!(t.count("hands", "test.k"), 1);
    let t = dredge(2, 1, true);
    assert_eq!(offered(&t), []);
    assert_eq!(t.count("graveyards", "test.filler"), 0);
    assert_eq!(t.count("hands", "test.k"), 0);
}

fn aura(id: &str) -> CardDefinitionDSL {
    card(
        id,
        "Enchantment",
        &["Aura"],
        "{0}",
        json!([
            {"kind": "KEYWORD", "abilityId": "enchant", "keyword": "ENCHANT",
                "params": {"what": "CREATURE"}},
            kw("UMBRA_ARMOR", Value::Null)
        ]),
    )
}

/// A 2/2 that `umbras` Auras with umbra armor enchant, then each effect of `effects`.
fn umbra(umbras: u32, effects: &[Value]) -> Table {
    let mut cards = vec![
        (creature("test.bear", json!([])), 1),
        (aura("test.umbra"), umbras),
    ];
    for (i, effect) in effects.iter().enumerate() {
        cards.push((
            sorcery(&format!("test.run{i}"), Value::Null, effect.clone(), &[]),
            1,
        ));
    }
    let mut t = Table::new(&cards, 2, 0);
    t.act("test.bear", None);
    for _ in 0..umbras {
        t.act("test.umbra", None);
    }
    for i in 0..effects.len() {
        t.act(&format!("test.run{i}"), None);
    }
    t
}

// REQ-DSL-014, REQ-EVENT-001, REQ-SBA-001. CR 702.89a, 614.8, 704.5g.
#[test]
fn req_dsl_014_umbra_armor_replaces_every_destruction() {
    let destroy = json!([{"op": "DESTROY", "objects": creatures()}]);
    let unregenerated = json!([{"op": "DESTROY", "objects": creatures(), "noRegeneration": true}]);
    // An effect, lethal damage, and an effect that stops only regeneration.
    for effect in [destroy.clone(), json!([hit(5)]), unregenerated] {
        let t = umbra(1, std::slice::from_ref(&effect));
        assert_eq!(t.count("battlefield", "test.bear"), 1, "{effect}");
        assert_eq!(t.count("graveyards", "test.umbra"), 1, "{effect}");
    }
    // CR 614.6. The Aura is destroyed at the same time as the creature would be.
    let all = json!([{"op": "DESTROY", "objects": {"zones": ["BATTLEFIELD"]}}]);
    let t = umbra(1, std::slice::from_ref(&all));
    assert_eq!(t.count("battlefield", "test.bear"), 1);
    assert_eq!(t.count("graveyards", "test.umbra"), 1);
    // It is spent: the second destruction is not replaced.
    let t = umbra(1, &[destroy.clone(), destroy.clone()]);
    assert_eq!(t.count("graveyards", "test.bear"), 1);
    // CR 616.1. Each destruction uses one of two.
    let t = umbra(2, std::slice::from_ref(&destroy));
    assert_eq!(t.count("battlefield", "test.bear"), 1);
    assert_eq!(t.count("battlefield", "test.umbra"), 1);
    // CR 701.21a. Sacrificing is not destroying.
    let t = umbra(
        1,
        &[
            json!([{"op": "SACRIFICE", "player": {"ref": "CONTROLLER"}, "selector": creatures(),
            "count": {"LITERAL": 1}}]),
        ],
    );
    assert_eq!(t.count("battlefield", "test.bear"), 0);
}

// REQ-DSL-014, REQ-SBA-001. CR 702.89a, 704.5h.
#[test]
fn req_dsl_014_umbra_armor_replaces_deathtouch_destruction() {
    let hit = sorcery(
        "test.hit",
        Value::Null,
        json!([hit(1)]),
        &[kw("DEATHTOUCH", Value::Null)],
    );
    for umbras in [0, 1] {
        let mut t = Table::new(
            &[
                (creature("test.bear", json!([])), 1),
                (aura("test.umbra"), 1),
                (hit.clone(), 1),
            ],
            2,
            0,
        );
        t.act("test.bear", None);
        if umbras == 1 {
            t.act("test.umbra", None);
        }
        t.act("test.hit", None);
        assert_eq!(t.count("battlefield", "test.bear"), umbras);
        assert_eq!(t.count("graveyards", "test.umbra"), umbras);
    }
}

// REQ-DSL-014, REQ-EVENT-001. CR 702.89a: the damage already marked is removed.
#[test]
fn req_dsl_014_umbra_armor_removes_marked_damage() {
    let destroy = json!([{"op": "DESTROY", "objects": creatures()}]);
    let t = umbra(1, &[json!([hit(1)]), destroy, json!([hit(1)])]);
    assert_eq!(t.count("battlefield", "test.bear"), 1);
    let t = umbra(1, &[json!([hit(2)]), json!([hit(1)])]);
    assert_eq!(t.count("battlefield", "test.bear"), 1);
}

fn rebound() -> CardDefinitionDSL {
    gain("test.k", &[kw("REBOUND", Value::Null)])
}

// REQ-DSL-014, REQ-EVENT-001. CR 702.88a, 702.88b, 603.7.
#[test]
fn req_dsl_014_rebound_exiles_and_recasts_once() {
    let mut t = Table::new(&[(rebound(), 3), (filler(), 9)], 2, 4);
    let held = t.count("hands", "test.k");
    assert!(held > 0);
    t.act("test.k", None);
    assert_eq!(t.life(1), 21);
    assert_eq!(t.count("exile", "test.k"), 1);
    assert_eq!(t.count("graveyards", "test.k"), 0);
    // Not at the opponent's upkeep.
    t.advance_to(2, "MAIN");
    assert_eq!(t.life(1), 21);
    t.advance_to(3, "MAIN");
    assert_eq!(t.life(1), 22);
    // Cast from exile, it does not rebound again.
    assert_eq!(t.count("exile", "test.k"), 0);
    assert_eq!(t.count("graveyards", "test.k"), 1);
    t.advance_to(5, "MAIN");
    assert_eq!(t.life(1), 22);
}

// REQ-DSL-014. CR 702.88a: the player may decline, and the card stays exiled.
#[test]
fn req_dsl_014_rebound_recast_is_optional() {
    let mut t = Table::new(&[(rebound(), 3), (filler(), 9)], 2, 4);
    t.act("test.k", None);
    t.accept = false;
    t.advance_to(3, "MAIN");
    assert_eq!(t.life(1), 21);
    assert_eq!(t.count("exile", "test.k"), 1);
}

// REQ-DSL-014. CR 702.88a, 702.88c.
#[test]
fn req_dsl_014_rebound_needs_a_cast_from_hand_that_resolves() {
    // Two instances exile and recast the card once.
    let k = kw("REBOUND", Value::Null);
    let twice = gain("test.k", &[k.clone(), again(k.clone())]);
    let mut t = Table::new(&[(twice, 3), (filler(), 9)], 2, 4);
    t.act("test.k", None);
    assert_eq!(t.count("exile", "test.k"), 1);
    t.advance_to(3, "MAIN");
    assert_eq!(t.life(1), 22);
    // Cast from the graveyard.
    let dig = sorcery(
        "test.dig",
        Value::Null,
        json!([
            {"op": "MILL", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 3}},
            {"op": "CAST_FROM", "withoutPaying": true, "objects": {"zones": ["GRAVEYARD"],
                "pred": "HAS_KEYWORD", "keyword": "REBOUND"}}
        ]),
        &[],
    );
    let mut t = (7..)
        .map(|seed| Table::seeded(&[(dig.clone(), 1), (rebound(), 3)], 2, 3, seed))
        .find(|t| t.count("hands", "test.dig") == 1)
        .unwrap();
    t.act("test.dig", None);
    assert_eq!(t.life(1), 23);
    assert_eq!(t.count("exile", "test.k"), 0);
    assert_eq!(t.count("graveyards", "test.k"), 3);
    // Countered.
    let mut counter = sorcery(
        "test.counter",
        Value::Null,
        json!([{"op": "COUNTER_SPELL", "objects": {"zones": ["STACK"],
            "pred": "HAS_CARD_TYPE", "value": {"name": "Sorcery"}}}]),
        &[],
    );
    counter.faces[0].card_types = vec!["Instant".into()];
    let counter = counter.seal().unwrap();
    let mut t = Table::new(&[(rebound(), 1), (counter, 1)], 2, 0);
    t.begin("test.k", None);
    t.act("test.counter", None);
    assert_eq!(t.life(1), 20);
    assert_eq!(t.count("exile", "test.k"), 0);
    assert_eq!(t.count("graveyards", "test.k"), 1);
}
