// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The abilities of the Ring emblem (REQ-SUB-003; CR 701.54c, 701.54e), and endure and fabricate
//! for a permanent that has left the battlefield (REQ-DSL-014; CR 608.2h, 701.63a, 702.123a).
#[path = "spec_api_siege_defeat_support.rs"]
mod support;
use fineprint_base::ids::ObjectId;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use fineprint_dsl::ability::KeywordInstanceAST;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const RUN: &str = "test.runner";
fn body(id: &str, p: i64, t: i64, a: Value) -> CardDefinitionDSL {
    let mut c = card(id, "Creature", &[], "{0}", a);
    c.faces[0].power = serde_json::from_value(lit(p)).unwrap();
    c.faces[0].toughness = serde_json::from_value(lit(t)).unwrap();
    c.seal().unwrap()
}
fn haste() -> Value {
    json!([{"kind":"KEYWORD","abilityId":"h","keyword":"HASTE"}])
}
fn oid(v: &Value) -> ObjectId {
    ObjectId::new(v.as_str().unwrap()[4..].parse().unwrap())
}
fn of(t: &Table, id: &str, who: &str) -> Vec<Value> {
    t.view()["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["cardDefId"] == id && o["controllerId"] == who)
        .cloned()
        .collect()
}
fn tokens(t: &Table) -> usize {
    // No other creature is left on the battlefield in these tests.
    let v = t.view();
    let b = v["zones"]["battlefield"].as_array().unwrap();
    b.iter()
        .filter(|o| {
            o["evaluatedCharacteristics"]["cardTypes"]
                .to_string()
                .contains("CREATURE")
        })
        .count()
}
fn expanded(k: &str, p: Value) -> Value {
    let k: KeywordInstanceAST = serde_json::from_value(
        json!({"kind":"KEYWORD","abilityId":"action","keyword":k,"params":p}),
    )
    .unwrap();
    json!(fineprint_core::keywords::expand_action(&k).unwrap())
}

/// P1's runner (2/2 haste) after `n` temptations; P2 has one `foe`; P1 has a library.
fn ring(n: i64, foe: (i64, i64)) -> Table {
    let mv = json!([
        {"op":"MOVE","toZone":"BATTLEFIELD","underControlOf":opponent(),"objects":{"zones":["HAND"],"op":"AND",
            "conditions":[{"pred":"OWNED_BY","player":opponent()},{"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}},
                {"op":"NOT","condition":{"pred":"HAS_KEYWORD","keyword":"HASTE"}}]}},
        {"op":"MOVE","toZone":"LIBRARY","objects":owned(you(), "HAND", "Land")}]);
    let tempt = json!([{"op":"REPEAT","times":lit(n),"body":[{"op":"RING_TEMPTS"}]}]);
    let legends = json!([{"op":"GAIN_LIFE","player":you(),"amount":{"COUNT":
        {"zones":["BATTLEFIELD"],"pred":"HAS_SUPERTYPE","value":{"name":"Legendary"}}}}]);
    let list = [
        (body(RUN, 2, 2, haste()), 1),
        (body("test.foe", foe.0, foe.1, json!([])), 1),
        (card("test.filler", "Land", &[], "", json!([])), 4),
        (
            console(&[("setup", mv), ("tempt", tempt), ("legends", legends)]),
            1,
        ),
    ];
    let mut t = Table::new(&list, 2, 0);
    t.act(CONSOLE, None);
    t.act(CONSOLE, Some("setup"));
    t.act(RUN, None);
    t.act(CONSOLE, Some("tempt"));
    assert_eq!(of(&t, "test.foe", "PLAYER_2").len(), 1);
    assert_eq!(t.view()["players"][0]["designations"]["ringTemptCount"], n);
    t
}
/// Attacks; gives whether P2's foe was offered/accepted as a blocker.
fn fight(t: &mut Table, block: bool) -> bool {
    let (me, foe) = (
        oid(&of(t, RUN, "PLAYER_1")[0]["objectId"]),
        oid(&of(t, "test.foe", "PLAYER_2")[0]["objectId"]),
    );
    let mut blocked = false;
    for _ in 0..80 {
        let q = t.request();
        match &q.payload {
            ChoicePayload::DeclareAttackers { .. } => {
                t.answer(R::SubmitAttackers {
                    attacks: vec![(me, ChoiceTarget::Player(P2))],
                });
            }
            ChoicePayload::DeclareBlockers { .. } if block => {
                let r = respond(
                    &mut t.engine,
                    t.session,
                    q.chooser,
                    q.request_id,
                    R::SubmitBlockers {
                        blocks: vec![(foe, vec![me])],
                    },
                );
                blocked = r.is_ok();
                if !blocked {
                    t.step();
                }
            }
            _ => t.step(),
        }
        if t.view()["turnInfo"]["phase"]
            .as_str()
            .unwrap()
            .contains("POSTCOMBAT")
        {
            return blocked;
        }
    }
    panic!("no second main phase")
}
#[test]
fn req_sub_003_without_the_ring_a_stronger_creature_can_block() {
    let mut t = ring(0, (3, 3));
    assert!(fight(&mut t, true));
}
/// Life gained for each legendary permanent.
fn legends(t: &mut Table) -> i64 {
    let before = t.life(1);
    t.act(CONSOLE, Some("legends"));
    t.life(1) - before
}
#[test]
fn req_sub_003_the_ring_bearer_is_legendary() {
    // Using the console itself costs life.
    let without = legends(&mut ring(0, (3, 3)));
    assert_eq!(legends(&mut ring(1, (3, 3))), without + 1);
}
#[test]
fn req_sub_003_creatures_with_greater_power_cannot_block_the_ring_bearer() {
    let mut t = ring(1, (3, 3));
    assert!(!fight(&mut t, true), "a 3/3 blocked the 2/2 Ring-bearer");
}
#[test]
fn req_sub_003_a_creature_with_equal_power_can_block_the_ring_bearer() {
    let mut t = ring(1, (2, 5));
    assert!(fight(&mut t, true));
}
/// The abilities come one by one: two temptations don't give the later ones.
#[test]
fn req_sub_003_ring_abilities_are_unlocked_in_order() {
    let mut t = ring(2, (0, 5));
    assert!(fight(&mut t, true));
    assert_eq!(of(&t, "test.foe", "PLAYER_2").len(), 1);
    let mut t = ring(3, (3, 3));
    let before = t.life(2);
    fight(&mut t, false);
    assert_eq!(before - t.life(2), 2);
}
#[test]
fn req_sub_003_after_two_temptations_an_attack_draws_then_discards() {
    let mut t = ring(2, (3, 3));
    fight(&mut t, false);
    assert_eq!(
        t.view()["zones"]["graveyards"]["PLAYER_1"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "no draw-then-discard"
    );
}
#[test]
fn req_sub_003_after_three_temptations_the_blocker_is_sacrificed() {
    let mut t = ring(3, (0, 5));
    assert!(fight(&mut t, true), "legal block");
    assert_eq!(
        of(&t, "test.foe", "PLAYER_2").len(),
        0,
        "blocker not sacrificed at end of combat"
    );
}
#[test]
fn req_sub_003_after_four_temptations_combat_damage_costs_each_opponent_three_life() {
    let mut t = ring(4, (3, 3));
    let before = t.life(2);
    fight(&mut t, false);
    assert_eq!(before - t.life(2), 5, "2 combat damage + 3 life lost");
}

/// Casts the body with the enters ability; with it on the stack optionally destroys the body;
/// resolves, answering any mode question with mode 0 (counters).
fn respond_kill(ability: Value, kill: bool) -> (Table, usize) {
    answer_mode(ability, kill, 0)
}
fn answer_mode(ability: Value, kill: bool, mode: u32) -> (Table, usize) {
    let killer = card(
        "test.kill",
        "Instant",
        &[],
        "{0}",
        json!([spell(json!([
        {"op":"DESTROY","objects":of_type("Creature")}]))]),
    );
    let mut t = table(vec![body("test.body", 2, 2, json!([ability])), killer]);
    t.begin("test.body", None);
    // Resolve the spell only.
    while of(&t, "test.body", "PLAYER_1").is_empty() {
        t.step();
    }
    while !(has_priority(&t) && t.request().chooser == P1) {
        t.step();
    }
    assert_eq!(
        stack(&t).len(),
        1,
        "the enters trigger waits: {:?}",
        stack(&t)
    );
    if kill {
        t.begin("test.kill", None);
        while stack(&t).len() > 1 {
            t.step();
        }
        assert!(of(&t, "test.body", "PLAYER_1").is_empty());
    }
    let mut modes = 0;
    while let Some(q) = question(&mut t) {
        if let ChoicePayload::ChooseModes { .. } = &q.payload {
            modes += 1;
            submit(&mut t, R::SelectModes { modes: vec![mode] });
        } else {
            t.step();
        }
    }
    (t, modes)
}
fn endure() -> Value {
    json!({"kind":"TRIGGERED","abilityId":"e","trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":itself()}},
        "effect":expanded("ENDURE", json!({"n":2}))})
}
#[test]
fn req_dsl_014_endure_on_a_present_permanent_offers_counters() {
    let (t, modes) = respond_kill(endure(), false);
    assert_eq!(
        (
            modes,
            t.objects("battlefield", "test.body")[0]["counters"]["+1/+1"].as_i64()
        ),
        (1, Some(2))
    );
}
#[test]
fn req_dsl_014_endure_on_a_permanent_that_left_creates_the_spirit() {
    let (t, modes) = respond_kill(endure(), true);
    assert_eq!((modes, tokens(&t)), (0, 1));
}
#[test]
fn req_dsl_014_fabricate_on_a_present_creature_offers_counters() {
    let (t, modes) = respond_kill(keyword("FABRICATE", json!({"n":2})), false);
    assert_eq!(
        (
            modes,
            t.objects("battlefield", "test.body")[0]["counters"]["+1/+1"].as_i64()
        ),
        (1, Some(2))
    );
}
#[test]
fn req_dsl_014_fabricate_on_a_creature_that_left_creates_the_servos() {
    let (t, modes) = respond_kill(keyword("FABRICATE", json!({"n":2})), true);
    assert_eq!((modes, tokens(&t)), (0, 2));
}
