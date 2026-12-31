// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Copies of spells: of one that left the stack before the trigger that copies it resolved, of a
//! prepared one, and of a permanent spell that asks whether it was cast (REQ-CAST-003, REQ-CORE-007;
//! CR 601.2i, 608.2h, 707.10, 707.10f, 723.3c).

#[path = "spec_api_casting_leads_support.rs"]
mod support;
use fineprint_base::ids::ObjectId;
use fineprint_core::choice::ChoicePayload;
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use serde_json::{Value, json};
use support::*;

const C: &str = "test.creature";
const SPELL: &str = "test.spell";

/// The spell gains 5 life; the original is or isn't countered under its copy trigger.
fn copies(how: &str, leaves: Option<&str>) -> i64 {
    let extra = match how {
        "CASUALTY" => vec![keyword("k", how, json!({"n":1}))],
        "CONSPIRE" => vec![keyword("k", how, Value::Null)],
        "REPLICATE" => vec![keyword("k", how, json!({"cost":mana("{1}")}))],
        "STORM" => vec![keyword("k", how, Value::Null)],
        _ => vec![],
    };
    let mut spell = sorcery(SPELL, Value::Null, json!([gain(5)]), &extra);
    spell.faces[0].color_indicator = Some(serde_json::from_value(json!(16)).unwrap());
    let watch = json!({"kind":"TRIGGERED","abilityId":"watch",
        "trigger":{"mode":"EVENT","event":{"kind":"CAST","subject":within("STACK",has_type("Sorcery")),"bind":{"object":"$spell"}}},
        "effect":[{"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"BOUND","var":"$spell"},"newTargets":true}]});
    let mut t = game(vec![
        spell.seal().unwrap(),
        card("test.watch", "Artifact", &[], "{0}", json!([watch])),
        card("test.free", "Artifact", &[], "{0}", json!([])),
        card(C, "Creature", &["Elf"], "{G}", json!([])),
        console(&[
            (
                "counter",
                json!([{"op":"COUNTER_SPELL","objects":within("STACK",has_type("Sorcery"))}]),
            ),
            (
                "exile",
                json!([{"op":"MOVE","objects":within("STACK",has_type("Sorcery")),"toZone":"EXILE"}]),
            ),
        ]),
    ]);
    let con = field(&mut t, CONSOLE);
    field(&mut t, C);
    field(&mut t, C);
    if how == "WATCH" {
        field(&mut t, "test.watch");
    }
    if how == "STORM" {
        let f = in_hand(&mut t, "test.free");
        cast(&mut t, f, "NORMAL");
        complete(&mut t);
    }
    pool(&mut t, units(1, &[]));
    let s = in_hand(&mut t, SPELL);
    let life = t.life(1);
    cast(&mut t, s, "NORMAL");
    while !has_priority(&t) {
        let q = t.request();
        let mut a = reply(&q, true);
        if let (
            ChoicePayload::ChooseCostsAndX {
                additional_costs, ..
            },
            R::ConfigureCosts { additional, .. },
        ) = (&q.payload, &mut a)
        {
            assert_eq!(additional_costs.len(), 1, "{q:?}");
            *additional = vec![0];
        }
        submit(&mut t, a);
    }
    assert_eq!(stack(&t), 2, "{how}: the spell and its copy trigger");
    if let Some(button) = leaves {
        activate(&mut t, con, button);
        finish(&mut t);
        for _ in 0..2 {
            submit(&mut t, R::PassPriority);
            finish(&mut t);
        }
        assert_eq!(stack(&t), 1, "{how}: only the trigger is left");
    }
    settle(&mut t);
    (t.life(1) - life + i64::from(leaves.is_some())) / 5
}
fn copies_departed(how: &str) {
    assert_eq!(copies(how, None), 2, "{how}: control, original and copy");
    for left in ["counter", "exile"] {
        assert_eq!(copies(how, Some(left)), 1, "{how}: the copy after {left}");
    }
}
#[test]
fn storm_copies_a_departed_spell() {
    copies_departed("STORM");
}
#[test]
fn watcher_copies_a_departed_spell() {
    copies_departed("WATCH");
}
#[test]
fn casualty_copies_a_departed_spell() {
    copies_departed("CASUALTY");
}
#[test]
fn conspire_copies_a_departed_spell() {
    copies_departed("CONSPIRE");
}
#[test]
fn replicate_copies_a_departed_spell() {
    copies_departed("REPLICATE");
}
/// CR 608.2b. A target that left the stack is not copied, whatever else copies the spell.
#[test]
fn a_departed_target_is_not_copied() {
    let watch = json!({"kind":"TRIGGERED","abilityId":"watch",
        "trigger":{"mode":"EVENT","event":{"kind":"CAST","subject":within("STACK",has_type("Sorcery")),"bind":{"object":"$spell"}}},
        "effect":[{"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"BOUND","var":"$spell"}}]});
    let mut fork = activated(
        "fork",
        json!([{"cost":"PAY_LIFE","amount":lit(1)}]),
        json!([{"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"TARGET","slot":0}}]),
    );
    let mut slot = target(0, json!({"zones":["STACK"]}));
    slot["stackKind"] = json!("SPELL");
    fork["targets"] = json!([slot]);
    let mut t = game(vec![
        sorcery(SPELL, Value::Null, json!([gain(5)]), &[]),
        card("test.watch", "Artifact", &[], "{0}", json!([watch, fork])),
        console(&[(
            "counter",
            json!([{"op":"COUNTER_SPELL","objects":within("STACK",has_type("Sorcery"))}]),
        )]),
    ]);
    let con = field(&mut t, CONSOLE);
    let watcher = field(&mut t, "test.watch");
    let life = t.life(1);
    let s = in_hand(&mut t, SPELL);
    cast(&mut t, s, "NORMAL");
    finish(&mut t);
    activate(&mut t, watcher, "fork");
    finish(&mut t);
    activate(&mut t, con, "counter");
    finish(&mut t);
    settle(&mut t);
    assert_eq!(t.life(1) - life, 5 - 2, "only the watcher makes a copy");
}
fn count(t: &Table) -> usize {
    t.view()["zones"]["battlefield"].as_array().unwrap().len()
}
/// Like `game`, but player 1's opening hand is one of each of `cards`.
fn dealt(cards: Vec<CardDefinitionDSL>) -> Table {
    use fineprint_core::api::{IRulesEngine, RulesEngine};
    let mut engine = RulesEngine::new();
    let ids: Vec<String> = cards.iter().map(|c| c.card_def_id.clone()).collect();
    let mut all = cards;
    all.push(card(FILLER, "Artifact", &[], "{99}", json!([])));
    let r = engine.register_card_definitions(all);
    assert!(r.rejected.is_empty(), "{r:?}");
    let mut c = cfg();
    c.format.deck.min_main = 1;
    c.format.deck.max_copies = 100;
    c.format.deck.max_main = Some(100);
    c.format.starting_hand_size = ids.len() as u32;
    c.format.card_policy.on_unsupported = fineprint_core::format::PolicyAction::Warn;
    c.starting_player = Some(P1);
    let mine: Vec<(&str, u32)> = ids.iter().map(|i| (i.as_str(), 1)).collect();
    c.decks = vec![deck(&mine), deck(&[(FILLER, 20)])];
    let session = start(&mut engine, c, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "PRECOMBAT_MAIN");
    t
}
fn play(t: &mut Table, id: &str, n: usize) -> ObjectId {
    pool(t, units(n, &[]));
    let h = found(t, "hands", id);
    cast(t, h, "NORMAL");
    complete(t);
    found(t, "battlefield", id)
}
#[test]
fn copy_of_a_prepared_spell_is_that_spell() {
    let ready = json!({"abilityId":"ready","kind":"REPLACEMENT",
        "match":{"event":"ENTERS","affected":itself()},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"prepared":true}}]});
    let mut host = with_power(
        card("test.host", "Creature", &["Elf"], "{3}", json!([ready])),
        2,
    );
    let spell = json!({"kind":"SPELL","abilityId":"s","effect":[gain(7)]});
    let mut f = card("test.prep", "Sorcery", &[], "{0}", json!([spell]))
        .faces
        .remove(0);
    f.face_kind = FaceKind::PrepareSpell;
    host.faces.push(f);
    host.layout = LayoutBehavior::Preparation;
    let mut fork = activated(
        "fork",
        json!([{"cost":"PAY_LIFE","amount":lit(1)}]),
        json!([{"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"TARGET","slot":0}}]),
    );
    fork["targets"] = json!([target(0, json!({"zones":["STACK"]}))]);
    let mut t = dealt(vec![
        host.seal().unwrap(),
        card("test.fork", "Artifact", &[], "{0}", json!([fork])),
    ]);
    let k = play(&mut t, "test.fork", 0);
    play(&mut t, "test.host", 3);
    let a = actions(&t)
        .into_iter()
        .find(|a| matches!(a, R::InitiateCast { .. }))
        .unwrap_or_else(|| panic!("prepared cast not offered {:?}", actions(&t)));
    let R::InitiateCast { .. } = &a else { panic!() };
    submit(&mut t, a);
    finish(&mut t);
    let id = found_stack(&t);
    let creatures = count(&t);
    let life = t.life(1);
    activate(&mut t, k, "fork");
    if !has_priority(&t) {
        choose_targets(&mut t, &[id]);
    }
    finish(&mut t);
    submit(&mut t, R::PassPriority);
    submit(&mut t, R::PassPriority);
    finish(&mut t);
    let st = t.view()["zones"]["stack"].clone();
    assert_eq!(st.as_array().unwrap().len(), 2);
    settle(&mut t);
    assert_eq!(
        count(&t),
        creatures,
        "no permanent comes from a copied sorcery"
    );
    assert_eq!(t.life(1), life - 1 + 14, "both resolve");
    for o in st.as_array().unwrap() {
        let c = &o["evaluatedCharacteristics"];
        if !c.is_null() {
            assert_eq!(c["name"], "test.prep", "{o}");
        }
    }
}
fn found_stack(t: &Table) -> ObjectId {
    let v = t.view();
    let o = &v["zones"]["stack"][0];
    let s = o["objectId"].as_str().unwrap_or_else(|| panic!("{o}"));
    ObjectId::new(s[4..].parse().unwrap())
}

fn cast_triggers(kind: &str, copy: bool) -> i64 {
    let mut fork = activated(
        "fork",
        json!([{"cost":"PAY_LIFE","amount":lit(1)}]),
        json!([{"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"TARGET","slot":0},"newTargets":true}]),
    );
    fork["targets"] = json!([target(0, json!({"zones":["STACK"]}))]);
    let enters = json!({"kind":"TRIGGERED","abilityId":"e","trigger":{"mode":"EVENT","event":{"kind":kind,"subject":itself()}},
        "interveningIf":{"pred":"WAS_CAST"},"effect":[gain(5)]});
    let mut t = game(vec![
        card("test.body", "Creature", &[], "{0}", json!([enters])),
        card("test.fork", "Artifact", &[], "{0}", json!([fork])),
        console(&[(
            "kill",
            json!([{"op":"DESTROY","objects":within("BATTLEFIELD",has_type("Creature"))}]),
        )]),
    ]);
    let f = field(&mut t, "test.fork");
    let before = t.life(1);
    let b = in_hand(&mut t, "test.body");
    cast(&mut t, b, "NORMAL");
    finish(&mut t);
    if copy {
        activate(&mut t, f, "fork");
        finish(&mut t);
    }
    settle(&mut t);
    if kind == "DIES" {
        let c = field(&mut t, CONSOLE);
        activate(&mut t, c, "kill");
        complete(&mut t);
    }
    t.life(1) - before + i64::from(copy) + i64::from(kind == "DIES")
}
#[test]
fn the_cast_creature_triggers() {
    for kind in ["ENTERS", "DIES"] {
        assert_eq!(cast_triggers(kind, false), 5, "{kind}");
    }
}
#[test]
fn the_copy_of_a_creature_spell_was_not_cast() {
    for kind in ["ENTERS", "DIES"] {
        assert_eq!(cast_triggers(kind, true), 5, "{kind}");
    }
}
