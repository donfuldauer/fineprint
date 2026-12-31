// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What happened this turn, excess damage and entry counters (REQ-DSL-003). Synthetic cards only
//! (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::casting::{CastKind, CastRequest};
use crate::effects::EffectHost;
use crate::events::DamageTarget;
use crate::interp::InterpEnv;
use crate::triggers::EventField;
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    let card = w.zones.object(id).unwrap().card;
    Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities =
        serde_json::from_value(abilities).unwrap();
}

/// A world in the first main phase of P1's turn, and P1's 2/2 creature.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(4, 2);
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(2);
    (w, source)
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    let ctx = super::environment::context(P1, source);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step))
        .unwrap();
}

fn holds(w: &World, by: ObjectId, id: ObjectId, pred: Value) -> bool {
    let p: PredicateAST = serde_json::from_value(pred).unwrap();
    let ctx = super::environment::context(P1, by);
    let view = InterpEnv::object(w, id).unwrap();
    crate::interp::eval_predicate_object(w, &ctx, &p, &view).unwrap()
}

fn value(w: &World, by: ObjectId, v: Value) -> i64 {
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    crate::interp::eval_value(w, &super::environment::context(P1, by), &v).unwrap()
}

fn creature(w: &mut World, owner: PlayerId, subtype: &str) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    def.card_def_id = format!("test.{subtype}");
    def.faces[0].subtypes = vec![subtype.into()];
    Arc::make_mut(&mut w.defs).insert(card, def);
    let request = MoveRequest::new(ZoneKind::Battlefield);
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, request)
        .unwrap();
    w.permanents.enter(id, owner, 0).unwrap();
    w.game
        .stamp_object(id, crate::layers::StampReason::EntersZone)
        .unwrap();
    w.rebuild_statics().unwrap();
    id
}

fn hit(w: &mut World, source: ObjectId, target: DamageTarget, amount: i64, combat: bool) {
    let source_controller = w.live_controller(source);
    w.execute_one(GameEvent::Damage {
        source: Some(source),
        source_controller,
        target,
        amount,
        combat,
    })
    .unwrap();
}

fn refused<T: serde::de::DeserializeOwned>(shapes: &[Value]) {
    for v in shapes {
        assert!(serde_json::from_value::<T>(v.clone()).is_err(), "{v}");
    }
}

fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(v: &Value) {
    let read: T = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(&serde_json::to_value(&read).unwrap(), v);
}

/// REQ-DSL-003. CR 400.7, 701.9a, 701.17a. A card in a graveyard knows from where, and why, it
/// was put there this turn.
#[test]
fn req_dsl_003_put_into_zone_this_turn() {
    let (mut w, source) = main_phase();
    let hand = w.zones.contents(ZoneId::Hand(P1))[0];
    let library = w.zones.contents(ZoneId::Library(P1))[0];
    let mut put = |id, cause| w.move_card(id, ZoneKind::Graveyard, None, cause).unwrap();
    let discarded = put(hand, ZoneChangeCause::Discard);
    let milled = put(library, ZoneChangeCause::Mill);
    let died = put(source, ZoneChangeCause::Destroy);
    let pred = |key: &str, v: &str| json!({"pred":"PUT_INTO_ZONE_THIS_TURN",key:v});
    for (p, want) in [
        (json!({"pred":"PUT_INTO_ZONE_THIS_TURN"}), [true; 3]),
        (pred("from", "BATTLEFIELD"), [false, false, true]),
        (pred("notFrom", "BATTLEFIELD"), [true, true, false]),
        (pred("cause", "DISCARD"), [true, false, false]),
        (pred("cause", "MILL"), [false, true, false]),
        (pred("cause", "SACRIFICE"), [false; 3]),
    ] {
        round_trip::<PredicateAST>(&p);
        let got = [discarded, milled, died].map(|id| holds(&w, died, id, p.clone()));
        assert_eq!(got, want, "{p}");
    }
    w.game.set_turn_number(3);
    assert!(!holds(&w, died, died, pred("from", "BATTLEFIELD")));
    refused::<PredicateAST>(&[
        json!({"pred":"PUT_INTO_ZONE_THIS_TURN","from":"HAND","notFrom":"LIBRARY"}),
        pred("cause", "LOST"),
        pred("form", "HAND"),
    ]);
}

/// REQ-DSL-003. CR 608.2h, 608.2i. The moves of the turn are counted, with what each object was.
#[test]
fn req_dsl_003_zone_changes_this_turn() {
    let (mut w, source) = main_phase();
    let elf = creature(&mut w, P1, "Elf");
    let goblin = creature(&mut w, P2, "Goblin");
    let hand = w.zones.contents(ZoneId::Hand(P1))[0];
    for id in [elf, goblin, hand] {
        w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
    }
    let count =
        |w: &World, q: Value| value(w, source, json!({"HISTORY":{"ZONE_CHANGES_THIS_TURN":q}}));
    let elves = json!({"pred":"HAS_SUBTYPE","value":{"name":"Elf"}});
    assert_eq!(count(&w, json!({"to":"GRAVEYARD"})), 3);
    assert_eq!(count(&w, json!({"from":"BATTLEFIELD"})), 2);
    assert_eq!(
        count(
            &w,
            json!({"from":"BATTLEFIELD","to":"GRAVEYARD","where":elves})
        ),
        1
    );
    // What a card in a hidden place is stays hidden.
    let library = w.zones.contents(ZoneId::Library(P1))[0];
    w.move_card(library, ZoneKind::Hand, None, ZoneChangeCause::Other)
        .unwrap();
    assert_eq!(count(&w, json!({"to":"HAND"})), 1);
    let any = json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
    assert_eq!(count(&w, json!({"to":"HAND","where":any})), 0);
    w.game.set_turn_number(3);
    assert_eq!(count(&w, json!({"to":"GRAVEYARD"})), 0);
    refused::<ValueExpressionAST>(&[
        json!({"HISTORY":{"ZONE_CHANGES_THIS_TURN":{"to":"NOWHERE"}}}),
        json!({"HISTORY":{"ZONE_CHANGES_THIS_TURN":{"until":"HAND"}}}),
    ]);
}

/// REQ-DSL-003. CR 120.1, 608.2i. The damage of the turn by source, recipient and kind.
#[test]
fn req_dsl_003_damage_this_turn() {
    let (mut w, source) = main_phase();
    let elf = creature(&mut w, P1, "Elf");
    let goblin = creature(&mut w, P2, "Goblin");
    hit(&mut w, source, DamageTarget::Player(P2), 3, true);
    hit(&mut w, elf, DamageTarget::Player(P2), 1, false);
    hit(&mut w, elf, DamageTarget::Object(goblin), 5, false);
    let sum = |w: &World, q: Value| {
        let v = json!({"HISTORY":{"DAMAGE_THIS_TURN":q}});
        round_trip::<ValueExpressionAST>(&v);
        value(w, source, v)
    };
    let creatures = json!({"pred":"IS_CREATURE"});
    let elves = json!({"pred":"HAS_SUBTYPE","value":{"name":"Elf"}});
    for (q, want) in [
        (json!({}), 9),
        (json!({"combat":true}), 3),
        (json!({"source":elves}), 6),
        (json!({"recipient":creatures}), 5),
        (json!({"excess":true}), 3),
        (json!({"per":"SOURCE"}), 6),
        (json!({"per":"RECIPIENT"}), 5),
        (json!({"count":"SOURCES"}), 2),
        (json!({"count":"RECIPIENTS","combat":true}), 1),
    ] {
        assert_eq!(sum(&w, q.clone()), want, "{q}");
    }
    let dealt = json!({"pred":"DAMAGE_THIS_TURN","role":"DEALT_TO_CREATURE"});
    assert!(holds(&w, source, elf, dealt.clone()));
    assert!(!holds(&w, source, source, dealt));
    refused::<ValueExpressionAST>(&[
        json!({"HISTORY":{"DAMAGE_THIS_TURN":{"per":"SOURCE","count":"SOURCES"}}}),
        json!({"HISTORY":{"DAMAGE_THIS_TURN":{"excess":false}}}),
        json!({"HISTORY":{"DAMAGE_THIS_TURN":{"target":creatures}}}),
    ]);
}

/// REQ-DSL-010. CR 120.6, 702.2c. Damage beyond what was lethal is known to the resolution,
/// and can be dealt to another recipient instead.
#[test]
fn req_dsl_010_excess_damage() {
    let (mut w, source) = main_phase();
    let goblin = creature(&mut w, P2, "Goblin");
    w.play.hooks.flow.begin_resolution(w.events.log().len());
    hit(&mut w, source, DamageTarget::Object(goblin), 1, false);
    let goblins = json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Goblin"}});
    let mut step = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":goblins,
        "amount":{"LITERAL":4}});
    let memory = json!({"MEMORY":"resolution.excessDamage"});
    assert_eq!(value(&w, source, memory.clone()), 0);
    let mut moved = w.clone();
    run(&mut w, source, step.clone());
    assert_eq!(value(&w, source, memory.clone()), 3);
    assert_eq!(
        value(
            &w,
            source,
            json!({"MEMORY":"resolution.excessDamage.creature"})
        ),
        3
    );
    assert_eq!(w.events.markers().damage(goblin), 5);
    assert_eq!(w.game.player(P2).unwrap().life(), 20);
    step["excessTo"] = json!({"ref":"EACH_OPPONENT"});
    round_trip::<Instruction>(&step);
    run(&mut moved, source, step.clone());
    assert_eq!(moved.events.markers().damage(goblin), 2);
    assert_eq!(moved.game.player(P2).unwrap().life(), 17);
    assert_eq!(value(&moved, source, memory), 0);
    step["divided"] = json!(true);
    refused::<Instruction>(&[step]);
}

/// REQ-EVENT-002. CR 120.6. A trigger can ask for excess damage and use the amount.
#[test]
fn req_event_002_excess_damage_trigger() {
    for (amount, want) in [(2, None), (5, Some(3))] {
        let (mut w, source) = main_phase();
        let goblin = creature(&mut w, P2, "Goblin");
        set(
            &mut w,
            source,
            json!([{"kind":"TRIGGERED","abilityId":"test.excess",
                "trigger":{"mode":"EVENT","event":{"kind":"DAMAGE_DEALT",
                    "subject":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
                    "filters":{"excess":true},"bind":{"excess":"$eventAmount"}}},
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                    "amount":{"MEMORY":"event.amount"}}]}]),
        );
        w.rebuild_statics().unwrap();
        w.refresh_rules().unwrap();
        run(
            &mut w,
            source,
            json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"amount":{"LITERAL":amount},
                "recipients":{"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE",
                    "value":{"name":"Goblin"}}}),
        );
        assert_eq!(w.events.markers().damage(goblin), amount);
        assert_eq!(w.play.waiting.len(), usize::from(want.is_some()));
        if let Some(n) = want {
            assert_eq!(
                w.play.waiting[0].0.bindings[crate::triggers::EVENT_AMOUNT],
                EventField::Value(fineprint_dsl::ability::FilterValue::Int(n))
            );
        }
    }
}

/// REQ-DSL-003. CR 509.1g, 608.2i. Both creatures of a block stay known for the turn.
#[test]
fn req_dsl_003_block_pair_this_turn() {
    use crate::combat::{BlockEvents, BlockState};
    let (mut w, source) = main_phase();
    let elf = creature(&mut w, P1, "Elf");
    let goblin = creature(&mut w, P2, "Goblin");
    let events = BlockEvents {
        blocks: vec![goblin],
        blocked_by: vec![(elf, goblin)],
        ..Default::default()
    };
    let pair = |role: &str| json!({"pred":"BLOCK_PAIR_THIS_TURN","role":role});
    w.queue_block_triggers(&events);
    assert!(w.play.block_pairs.is_empty(), "no card asks for it");
    set(
        &mut w,
        source,
        json!([{"kind":"SPELL","abilityId":"test.asks","effect":[{"op":"DESTROY",
            "objects":{"op":"AND","zones":["BATTLEFIELD"],"conditions":[pair("EITHER")]}}]}]),
    );
    w.queue_block_triggers(&events);
    for (role, want) in [
        ("BLOCKED", [false, true]),
        ("BLOCKED_BY", [true, false]),
        ("EITHER", [true, true]),
    ] {
        round_trip::<PredicateAST>(&pair(role));
        assert_eq!(
            [elf, goblin].map(|id| holds(&w, source, id, pair(role))),
            want
        );
    }
    let mut with = pair("EITHER");
    with["with"] = json!({"pred":"HAS_SUBTYPE","value":{"name":"Elf"}});
    w.move_card(elf, ZoneKind::Graveyard, None, ZoneChangeCause::Destroy)
        .unwrap();
    assert!(holds(&w, source, goblin, with));
    refused::<PredicateAST>(&[json!({"pred":"BLOCK_PAIR_THIS_TURN"}), pair("BOTH")]);
}

/// REQ-DSL-003. CR 601.2a, 400.7d. A spell, and the permanent it becomes, know from where it was
/// cast; a permanent that was not cast knows none.
#[test]
fn req_dsl_003_cast_from_zone() {
    let (mut w, source) = main_phase();
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let card = w.zones.object(object).unwrap().card;
    Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].mana_cost =
        Some(ManaCostDSL::parse("{0}").unwrap());
    let request = CastRequest {
        object,
        caster: P1,
        kind: CastKind::Spell {
            cast_mode: "NORMAL".into(),
            face_index: 0,
        },
    };
    w.play.rules = w.live_rules().unwrap();
    w.cast(&request, &mut ChoiceContext::auto_default())
        .unwrap();
    let spell = w.zones.contents(ZoneId::Stack)[0];
    let from = |zone: &str, player: Option<&str>| {
        let mut p = json!({"pred":"CAST_FROM_ZONE","zone":zone});
        if let Some(who) = player {
            p["player"] = json!({"ref":who});
        }
        p
    };
    for (p, want) in [
        (from("HAND", None), true),
        (from("HAND", Some("CONTROLLER")), true),
        (from("HAND", Some("EACH_OPPONENT")), false),
        (from("GRAVEYARD", None), false),
    ] {
        round_trip::<PredicateAST>(&p);
        assert_eq!(holds(&w, source, spell, p.clone()), want, "{p}");
        assert!(!holds(&w, source, source, p));
    }
    refused::<PredicateAST>(&[
        from("BATTLEFIELD", None),
        from("EXILE", Some("CONTROLLER")),
        json!({"pred":"CAST_FROM_ZONE"}),
    ]);
}

/// REQ-EVENT-001. CR 614.12. A permanent enters with counters for a stated part of the creatures
/// that died, or for any number that is known then.
#[test]
fn req_event_001_entry_counters_by_value() {
    let entry = |set: Value| {
        json!([{"kind":"REPLACEMENT","abilityId":"test.entry",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":set}]}])
    };
    let elves = json!({"pred":"HAS_SUBTYPE","value":{"name":"Elf"}});
    let hits = json!({"HISTORY":{"DAMAGE_THIS_TURN":{"count":"RECIPIENTS"}}});
    let counted = |multiplier: &str, key: &str, v: &Value| json!({"counterKind":"+1/+1","counterCount":2,"counterMultiplier":multiplier,key:v});
    for (member, want) in [
        (counted("CREATURES_DIED", "counterFilter", &elves), 2),
        (counted("VALUE", "counterValue", &hits), 4),
    ] {
        let (mut w, source) = main_phase();
        for (owner, kind) in [(P1, "Elf"), (P2, "Goblin")] {
            let id = creature(&mut w, owner, kind);
            hit(&mut w, source, DamageTarget::Object(id), 1, false);
            w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Destroy)
                .unwrap();
        }
        let object = w.zones.contents(ZoneId::Hand(P1))[0];
        let card = w.zones.object(object).unwrap().card;
        set(&mut w, object, entry(member.clone()));
        w.emit(
            &mut ChoiceContext::auto_default(),
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Battlefield),
                cause: ZoneChangeCause::Other,
            }]),
        )
        .unwrap();
        let now = w.zones.object_of_card(card).unwrap();
        assert_eq!(w.events.markers().counter(now, "+1/+1"), want, "{member}");
    }
    let wrong = entry(counted("VALUE", "counterValue", &json!("many")));
    refused::<AbilityAST>(&[wrong[0].clone()]);
}
