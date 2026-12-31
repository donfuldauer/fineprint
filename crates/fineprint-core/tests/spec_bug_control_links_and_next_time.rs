// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LAYER-001, REQ-EVENT-001, REQ-EVENT-002. Control that depends on the control of something
//! else follows at once (CR 506.4, 613.1b), prevention of the next damage to several recipients has
//! one use (CR 615.8), and a control effect that never begins is nothing done (CR 603.12, 611.2b).

#[path = "spec_api_hand_support.rs"]
mod hand;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::CardDefinitionDSL;
use hand::*;
use serde_json::{Value, json};

const C: &str = "test.creature";

fn creature(id: &str, sub: &str) -> CardDefinitionDSL {
    card(id, "Creature", &[sub], "{0}", json!([]))
}
fn aura(id: &str, sub: &str, on: &str) -> CardDefinitionDSL {
    card(
        id,
        "Enchantment",
        &["Aura", sub],
        "{0}",
        json!([
        {"kind": "KEYWORD", "abilityId": "enchant", "keyword": "ENCHANT", "params": {"object": {"zones": ["BATTLEFIELD"], "pred": "HAS_SUBTYPE", "value": {"name": on}}}},
        {"kind": "KEYWORD", "abilityId": "flash", "keyword": "FLASH"},
        {"kind": "STATIC", "abilityId": "take", "effects": [{"type": "CHAR", "layer": "2",
            "affected": {"ref": "ENCHANTED"}, "modification": {"op": "SET_SOURCE_CONTROLLER"}}]}]),
    )
}
fn instant(id: &str, effect: Value) -> CardDefinitionDSL {
    card(
        id,
        "Instant",
        &[],
        "{0}",
        json!([{"kind": "SPELL", "abilityId": "run", "effect": effect}]),
    )
}
fn table(cards: Vec<CardDefinitionDSL>, p1: &[&str], p2: &[&str]) -> Table {
    let mut deck: Vec<_> = cards.into_iter().map(|c| (c, 2)).collect();
    deck.push((card("test.blank", "Land", &[], "{0}", json!([])), 4));
    let total: u32 = deck.iter().map(|c| c.1).sum();
    for seed in 1..400 {
        let t = Table::seeded(&deck, 2, total - 6, seed);
        let v = t.view();
        let has = |p: &str, n: &str| {
            v["zones"]["hands"][p]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o["cardDefId"] == n)
        };
        if p1.iter().all(|n| has("PLAYER_1", n)) && p2.iter().all(|n| has("PLAYER_2", n)) {
            return t;
        }
    }
    panic!("no seed");
}
fn clear(t: &Table) -> bool {
    matches!(t.request().payload, ChoicePayload::PriorityAction { .. })
        && t.view()["zones"]["stack"] == json!([])
}
fn play(t: &mut Table, name: &str) {
    t.begin(name, None);
    while !clear(t) {
        t.step();
    }
}
fn object(t: &Table, name: &str) -> Value {
    t.objects("battlefield", name)
        .first()
        .cloned()
        .unwrap_or_else(|| panic!("{name} not in play"))
}
fn to_player(t: &mut Table, player: fineprint_base::ids::PlayerId) {
    while !(clear(t) && t.request().chooser == player) {
        t.step();
    }
}

/// P1's chain of `n` Auras on P2's creature, each on the one before; P2 takes the last one.
/// The controllers right after that: the creature, then the Auras.
fn long_chain(n: usize) -> Vec<Value> {
    let subs = ["Fish", "Role", "Curse", "Shard", "Shrine", "Rune"];
    let ids: Vec<String> = (0..n).map(|i| format!("test.link{i}")).collect();
    let mut cards = vec![card(
        C,
        "Creature",
        &["Fish"],
        "{0}",
        json!([
        {"kind": "KEYWORD", "abilityId": "flash", "keyword": "FLASH"}]),
    )];
    for i in 0..n {
        cards.push(aura(&ids[i], subs[i + 1], subs[i]));
    }
    cards.push(aura("test.taker", "Class", subs[n]));
    let mut deck: Vec<_> = cards.into_iter().map(|c| (c, 2)).collect();
    deck.push((card("test.blank", "Land", &[], "{0}", json!([])), 4));
    let total: u32 = deck.iter().map(|c| c.1).sum();
    let mut t = (1..400)
        .map(|seed| Table::seeded(&deck, 2, 4.min(total), seed))
        .find(|t| {
            let v = t.view();
            let has = |p: &str, n: &str| {
                v["zones"]["hands"][p]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|o| o["cardDefId"] == n)
            };
            ids.iter().all(|i| has("PLAYER_1", i))
                && has("PLAYER_2", C)
                && has("PLAYER_2", "test.taker")
        })
        .expect("seed");
    // All on turn 1, before anyone discards.
    to_player(&mut t, P2);
    play(&mut t, C);
    to_player(&mut t, P1);
    for i in &ids {
        play(&mut t, i);
        to_player(&mut t, P1);
    }
    let now = |t: &Table| {
        let mut v = vec![object(t, C)["controllerId"].clone()];
        v.extend(ids.iter().map(|i| object(t, i)["controllerId"].clone()));
        v
    };
    assert_eq!(now(&t), vec![json!("PLAYER_1"); n + 1]);
    to_player(&mut t, P2);
    play(&mut t, "test.taker");
    now(&t)
}
#[test]
fn control_follows_a_chain_of_auras() {
    let got: Vec<_> = (1..=4).map(|n| (n, long_chain(n))).collect();
    for (n, v) in got {
        assert_eq!(v, vec![json!("PLAYER_2"); n + 1], "{n}");
    }
}

const A: &str = "test.aura_a";
const B: &str = "test.aura_b";
/// P2's creature C is under P1's Aura A.
fn chained() -> Table {
    let mut t = table(
        vec![
            creature(C, "Fish"),
            aura(A, "Role", "Fish"),
            aura(B, "Curse", "Role"),
        ],
        &[A],
        &[C, B],
    );
    t.advance_to(2, "PRECOMBAT_MAIN");
    play(&mut t, C);
    t.advance_to(3, "PRECOMBAT_MAIN");
    play(&mut t, A);
    assert_eq!(object(&t, C)["controllerId"], "PLAYER_1");
    t
}
#[test]
fn control_follows_the_control_of_an_aura() {
    let mut t = chained();
    to_player(&mut t, P2);
    play(&mut t, B);
    assert_eq!(object(&t, A)["controllerId"], "PLAYER_2", "A");
    assert_eq!(object(&t, C)["controllerId"], "PLAYER_2", "C");
}
#[test]
fn an_attacker_leaves_combat_with_the_control_of_its_aura() {
    let mut t = chained();
    t.advance_to(5, "PRECOMBAT_MAIN");
    let life = t.life(2);
    loop {
        if let ChoicePayload::DeclareAttackers { attackers, .. } = t.request().payload {
            let (id, targets) = attackers[0].clone();
            t.answer(R::SubmitAttackers {
                attacks: vec![(id, targets[0])],
            });
            break;
        }
        t.step();
    }
    to_player(&mut t, P2);
    assert_eq!(object(&t, C)["combatState"]["attacking"], "PLAYER_2");
    play(&mut t, B);
    assert_eq!(object(&t, A)["controllerId"], "PLAYER_2", "A");
    let after = (
        object(&t, C)["controllerId"].clone(),
        object(&t, C)["combatState"]["attacking"].clone(),
    );
    t.advance_to(5, "POSTCOMBAT_MAIN");
    assert_eq!(
        after,
        (json!("PLAYER_2"), Value::Null),
        "C right after B resolved"
    );
    assert_eq!(t.life(2), life, "no combat damage");
}

fn named(sub: &str) -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":sub}})
}
/// (the first creature hit survives, the second one hit later survives)
fn shielded(recipients: Option<Value>, chosen: bool) -> (bool, bool) {
    let hit = |id: &str, sub: &str| {
        json!({"kind":"ACTIVATED","abilityId":id,"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
            "effect":[{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":named(sub),"amount":{"LITERAL":2}}]})
    };
    let mut prevent =
        json!({"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"},"nextTime":true});
    if chosen {
        prevent["chooseSource"] = json!(true);
    } else {
        prevent["source"] =
            json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
    }
    if let Some(r) = recipients {
        prevent["recipients"] = r;
    }
    let gun = card(
        "test.gun",
        "Artifact",
        &[],
        "{0}",
        json!([hit("x", "Fish"), hit("y", "Bird")]),
    );
    let mut t = table(
        vec![
            creature("test.x", "Fish"),
            creature("test.y", "Bird"),
            gun,
            instant("test.shield", json!([prevent])),
        ],
        &["test.x", "test.y", "test.gun", "test.shield"],
        &[],
    );
    for c in ["test.x", "test.y", "test.gun"] {
        play(&mut t, c);
    }
    // Choose the gun as the source.
    let gun_id = object(&t, "test.gun")["objectId"].clone();
    t.begin("test.shield", None);
    while !clear(&t) {
        let q = t.request();
        if let ChoicePayload::SelectObjectsFromZone { candidates, .. } = &q.payload {
            let id = *candidates
                .iter()
                .find(|o| json!(format!("OBJ_{}", o.get())) == gun_id)
                .unwrap();
            t.answer(R::SubmitObjectSelection { objects: vec![id] });
        } else {
            t.step();
        }
    }
    t.act("test.gun", Some("x"));
    let first = t.count("battlefield", "test.x") == 1;
    t.act("test.gun", Some("y"));
    (first, t.count("battlefield", "test.y") == 1)
}
#[test]
fn next_time_without_recipients_is_one_use() {
    for chosen in [true, false] {
        assert_eq!(shielded(None, chosen), (true, false), "{chosen}");
    }
}
#[test]
fn next_time_for_several_recipients_is_one_use() {
    let mine = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]});
    let got = [true, false].map(|chosen| shielded(Some(mine.clone()), chosen));
    assert_eq!(
        got,
        [(true, false); 2],
        "the one use was spent on the first creature"
    );
}

/// One source hits both creatures at once: that is one time, and nothing gets through.
#[test]
fn next_time_covers_simultaneous_damage_to_every_recipient() {
    let both = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let gun = card(
        "test.gun",
        "Artifact",
        &[],
        "{0}",
        json!([{"kind":"ACTIVATED","abilityId":"all",
        "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
        "effect":[{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":both,"amount":{"LITERAL":2}}]}]),
    );
    let shield = instant(
        "test.shield",
        json!([{"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "nextTime":true,"source":of_type("Artifact"),"recipients":both}]),
    );
    let names = ["test.x", "test.y", "test.gun", "test.shield"];
    let mut t = table(
        vec![
            creature("test.x", "Fish"),
            creature("test.y", "Bird"),
            gun,
            shield,
        ],
        &names,
        &[],
    );
    for c in names {
        play(&mut t, c);
    }
    let left = |t: &Table| {
        (
            t.count("battlefield", "test.x"),
            t.count("battlefield", "test.y"),
        )
    };
    t.act("test.gun", Some("all"));
    assert_eq!(left(&t), (1, 1));
    t.act("test.gun", Some("all"));
    assert_eq!(left(&t), (0, 0));
}

/// P1's artifact S: "gain control of the opposing creature for as long as you control S. When you
/// do, gain 5 life". `stolen`: P2 takes S in response. Returns (P1 life change, C's controller).
fn when_you_do(stolen: bool) -> (i64, Value) {
    let s = card(
        "test.s",
        "Artifact",
        &[],
        "{0}",
        json!([{"kind":"ACTIVATED","abilityId":"go",
        "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
        "effect":[{"op":"REFLEXIVE_TRIGGER",
            "ifActionTaken":[{"op":"GAIN_CONTROL","objects":named("Fish"),"player":{"ref":"CONTROLLER"},
                "duration":{"kind":"WHILE_CONTROLLED_BY","player":{"ref":"CONTROLLER"}}}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":5}}]}]}]),
    );
    let steal = instant(
        "test.steal",
        json!([{"op":"GAIN_CONTROL","objects":of_type("Artifact"),
        "player":{"ref":"CONTROLLER"},"duration":{"kind":"PERMANENT"}}]),
    );
    let mut t = table(
        vec![creature(C, "Fish"), s, steal],
        &["test.s"],
        &[C, "test.steal"],
    );
    t.advance_to(2, "PRECOMBAT_MAIN");
    play(&mut t, C);
    t.advance_to(3, "PRECOMBAT_MAIN");
    play(&mut t, "test.s");
    let life = t.life(1);
    t.begin("test.s", Some("go"));
    while t.request().chooser != P2 {
        t.step();
    }
    if stolen {
        t.begin("test.steal", None);
    }
    while !clear(&t) {
        t.step();
    }
    let owner = if stolen { "PLAYER_2" } else { "PLAYER_1" };
    assert_eq!(object(&t, "test.s")["controllerId"], owner);
    (t.life(1) - life, object(&t, C)["controllerId"].clone())
}
#[test]
fn when_you_do_follows_a_control_effect() {
    assert_eq!(when_you_do(false), (4, json!("PLAYER_1")));
}
#[test]
fn when_you_do_needs_a_control_effect_that_began() {
    assert_eq!(
        when_you_do(true),
        (-1, json!("PLAYER_2")),
        "nothing was gained, so no 'when you do'"
    );
}
