// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Replaced destructions, skips by choice, searches with a card for each filter, shared limits and
//! numbers kept for later (REQ-DSL-009, REQ-DSL-010, REQ-EVENT-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::interp::{EvalContext, Referent};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

/// Whether a card of this type with `abilities` is refused, when it is read, registered or tried out.
fn refused(card_type: &str, abilities: Value) -> bool {
    let mut def = serde_json::to_value(defs().remove(0)).unwrap();
    def["cardDefId"] = json!("test.refused");
    def["faces"][0]["abilities"] = abilities;
    let Ok(mut def) = serde_json::from_value::<CardDefinitionDSL>(def) else {
        return true;
    };
    if card_type != "Creature" {
        let f = &mut def.faces[0];
        f.card_types = vec![card_type.into()];
        f.subtypes = vec![];
        (f.power, f.toughness) = (None, None);
    }
    let Ok(def) = def.seal() else {
        return true;
    };
    let mut engine = crate::api::RulesEngine::new();
    let report = engine.register_card_definitions(vec![def]);
    !report.rejected.is_empty() || !engine.get_card_support_report().remove(0).faults.is_empty()
}

fn face(w: &mut World, id: ObjectId) -> &mut fineprint_dsl::card::CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
}

fn live(w: &mut World) {
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    face(w, id).abilities = serde_json::from_value(abilities).unwrap();
    live(w);
}

fn rule(rule: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.rule","effects":[rule]}])
}

/// A world in the first main phase of P1's turn, and P1's permanent.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(3, 1);
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    w.game
        .stamp_object(source, crate::layers::StampReason::EntersZone)
        .unwrap();
    live(&mut w);
    (w, source)
}

/// A new card without abilities: a 2/2 creature, or a card of another type without a size.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind, card_type: &str) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    let f = &mut def.faces[0];
    f.card_types = vec![card_type.into()];
    f.subtypes = vec![];
    f.abilities = vec![];
    f.mana_cost = None;
    let size = (card_type == "Creature").then_some(ValueExpressionAST::Literal(2));
    (f.power, f.toughness) = (size.clone(), size);
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(zone))
        .unwrap();
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 0).unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
    }
    live(w);
    id
}

fn run_as(w: &mut World, ctx: &EvalContext, step: Value) {
    w.instruction(&mut ChoiceContext::auto_default(), ctx, &op(step))
        .unwrap();
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    run_as(w, &super::environment::context(P1, source), step);
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn named(id: ObjectId) -> impl Fn(ObjectId) -> EvalContext {
    move |source| {
        let mut ctx = super::environment::context(P1, source);
        ctx.bindings
            .insert("$it".into(), vec![Referent::Object(id)]);
        ctx
    }
}

fn it() -> Value {
    json!({"ref":"BOUND","var":"$it"})
}

/// A triggered ability on `event` that gains 1 life.
fn watch(event: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT","event":event},
        "effect":[gain(one())]}])
}

fn replaces(event: &str, affected: Value, filters: Value, with: Value) -> Value {
    json!([{"kind":"REPLACEMENT","abilityId":"test.instead",
        "match":{"event":event,"affected":affected,"filters":filters},"replaceWith":with}])
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

fn accept(card_type: &str, good: &[Value], bad: &[Value]) {
    for abilities in good {
        assert!(!refused(card_type, abilities.clone()), "{abilities}");
    }
    for abilities in bad {
        assert!(refused(card_type, abilities.clone()), "{abilities}");
    }
}

fn one() -> Value {
    json!({"LITERAL":1})
}

fn value(w: &World, source: ObjectId, raw: Value) -> i64 {
    let ast: ValueExpressionAST = serde_json::from_value(raw).unwrap();
    let ctx = super::environment::context(P1, source);
    crate::interp::eval_value(w, &ctx, &ast).unwrap()
}

fn resolved(duration: &Value, effect: &Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":[effect]})
}

fn spell(effect: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":effect}])
}

fn on(event: Value, effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.on","trigger":{"mode":"EVENT","event":event},
        "effect":effect}])
}

fn on_battlefield(w: &World, id: ObjectId) -> bool {
    w.permanents.get(id).is_some()
}

fn zone_rule(action: &str, rest: Value) -> Value {
    let mut out = json!({"type":"RULE","kind":"ZONE_RULE","action":action});
    for (key, value) in rest.as_object().unwrap() {
        out[key] = value.clone();
    }
    out
}

/// REQ-EVENT-001. CR 614.6. Something else happens instead of a destruction, as an ability and as a
/// rule, and more than an exile instead of a death.
#[test]
fn req_event_001_instead_of_a_destruction() {
    let law = zone_rule(
        "DESTROYED_INSTEAD",
        json!({"objects":creatures(),"instructions":[gain(one())]}),
    );
    let ability = replaces(
        "DESTROYED",
        creatures(),
        json!({}),
        json!([{"op":"INSTEAD","instructions":[gain(one())]}]),
    );
    // A printed ability is a REPLACEMENT ability. The rule is for the effect of a spell or ability.
    let turn = json!({"kind":"UNTIL_END_OF_TURN"});
    let cast = |law: &Value| spell(json!([resolved(&turn, law)]));
    accept("Sorcery", &[cast(&law)], &[]);
    accept(
        "Enchantment",
        std::slice::from_ref(&ability),
        &[rule(law.clone())],
    );
    for resolves in [true, false] {
        let (mut w, source) = main_phase();
        if resolves {
            run(&mut w, source, resolved(&turn, &law));
        } else {
            set(&mut w, source, ability.clone());
        }
        let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
        let before = life(&w, P1);
        let ctx = named(bear)(source);
        run_as(&mut w, &ctx, json!({"op":"DESTROY","objects":it()}));
        assert!(on_battlefield(&w, bear));
        assert_eq!(life(&w, P1), before + 1);
    }
    let exile =
        |then: Value| zone_rule("DIES_TO_EXILE", json!({"objects":creatures(),"then":then}));
    let more = exile(json!([gain(one())]));
    accept("Sorcery", &[cast(&more)], &[cast(&exile(json!([])))]);
    let (mut w, source) = main_phase();
    run(&mut w, source, resolved(&turn, &more));
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let before = life(&w, P1);
    let ctx = named(bear)(source);
    run_as(&mut w, &ctx, json!({"op":"DESTROY","objects":it()}));
    assert!(!on_battlefield(&w, bear));
    assert_eq!(life(&w, P1), before + 1);
}

/// REQ-EVENT-001. CR 614.10. Players may skip a step or a turn, and something follows if they do.
#[test]
fn req_event_001_skips_by_choice() {
    let skip = |rest: Value| {
        let mut out = json!({"type":"RULE","kind":"SKIP","players":me(),"optional":true,
            "then":[gain(one())]});
        for (key, value) in rest.as_object().unwrap() {
            out[key] = value.clone();
        }
        rule(out)
    };
    accept(
        "Enchantment",
        &[
            skip(json!({"step":"DRAW"})),
            skip(json!({"step":"UPKEEP"})),
            skip(json!({"turn":"ANY"})),
        ],
        &[
            skip(json!({"step":"END"})),
            skip(json!({"step":"DRAW","turn":"ANY"})),
            skip(json!({"step":"DRAW","optional":false})),
            skip(json!({"step":"DRAW","then":[]})),
        ],
    );
}

/// REQ-EVENT-001. CR 121.2, 502.3, 614.6. Replaced actions: empowering, learning, untapping in the
/// untap step and drawing several cards.
#[test]
fn req_event_001_replaced_actions() {
    let instead = || json!([{"op":"INSTEAD","instructions":[gain(one())]}]);
    let of = |event: &str, affected: Value, filters: Value| {
        replaces(event, affected, filters, instead())
    };
    accept(
        "Enchantment",
        &[
            of("EMPOWERED_ALLY", me(), json!({})),
            of("LEARNED", me(), json!({})),
            of("UNTAPPED", creatures(), json!({"duringUntapStep":true})),
            of("DRAWN", me(), json!({"amountAtLeast":2})),
        ],
        &[
            of("UNTAPPED", creatures(), json!({})),
            of("DRAWN", me(), json!({"amountAtLeast":1})),
        ],
    );
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        of("DRAWN", me(), json!({"amountAtLeast":2})),
    );
    let before = life(&w, P1);
    let draw = |n: i64| json!({"op":"DRAW","player":me(),"count":{"LITERAL":n}});
    run(&mut w, source, draw(1));
    assert_eq!(life(&w, P1), before);
    run(&mut w, source, draw(2));
    assert_eq!(life(&w, P1), before + 1);
}

/// REQ-DSL-010. CR 101.2, 120.8. Damage that can't be prevented by its recipient, damage by its
/// source and recipient, and counters, sacrifices and exiles that can't happen.
#[test]
fn req_dsl_010_firm_damage_and_prohibitions() {
    let forbid = |action: &str, rest: Value| {
        let mut out = json!({"type":"RULE","kind":"PROHIBITION","action":action});
        for (key, value) in rest.as_object().unwrap() {
            out[key] = value.clone();
        }
        rule(out)
    };
    let firm = |objects: Value| {
        rule(json!({"type":"RULE","kind":"DAMAGE_RULE","action":"FIRM_DAMAGE","objects":objects}))
    };
    let own = |action: &str| {
        forbid(
            action,
            json!({"players":me(),"objects":creatures(),"causes":"OWN_TRIGGERS"}),
        )
    };
    let locked = |kind: Value| {
        forbid(
            "REMOVE_COUNTERS",
            json!({"objects":creatures(),"counterKind":kind}),
        )
    };
    accept(
        "Enchantment",
        &[
            firm(creatures()),
            own("SACRIFICE"),
            own("EXILE"),
            locked(json!("stun")),
            rule(zone_rule(
                "EXILE_FOUND_CARDS",
                json!({"players":{"ref":"EACH_OPPONENT"},"linkId":"test.found"}),
            )),
        ],
        &[
            own("DISCARD"),
            locked(json!("loyalty")),
            forbid("EXILE", json!({"objects":creatures()})),
            rule(zone_rule(
                "EXILE_FOUND_CARDS",
                json!({"players":{"ref":"EACH_OPPONENT"}}),
            )),
        ],
    );
    let (mut w, source) = main_phase();
    set(&mut w, source, locked(json!("stun")));
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let ctx = named(bear)(source);
    for op in ["PUT_COUNTERS", "REMOVE_COUNTERS"] {
        run_as(
            &mut w,
            &ctx,
            json!({"op":op,"objects":it(),"kind":"stun","count":one()}),
        );
    }
    let view = crate::interp::InterpEnv::object(&w, bear).unwrap();
    assert_eq!(view.counters.get("stun"), Some(&1));
}

/// REQ-DSL-009. CR 701.23a, 701.23b. A search that finds a card for each filter or for each object.
#[test]
fn req_dsl_009_searches_with_one_card_for_each() {
    let search = |rest: Value| {
        let mut out = json!({"op":"SEARCH_LIBRARY","player":me(),"selector":{"zones":["LIBRARY"]},
            "count":{"LITERAL":2},"toZone":"HAND","reveal":true});
        for (key, value) in rest.as_object().unwrap() {
            out[key] = value.clone();
        }
        out
    };
    let kind = |name: &str| json!({"pred":"HAS_CARD_TYPE","value":{"name":name}});
    let each = search(json!({"oneOfEach":[kind("Creature"), kind("Artifact")]}));
    let named = search(json!({"namedAsEach":creatures()}));
    let aura = search(json!({"auraFor":{"ref":"SELF"}}));
    for step in [&each, &named, &aura] {
        assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), *step);
        assert!(!refused("Sorcery", spell(json!([step]))), "{step}");
    }
}

/// REQ-DSL-009. CR 614.6. The objects of a move that reached a zone.
#[test]
fn req_dsl_009_what_arrived_in_a_zone() {
    let follow = |zone: &str| {
        json!({"op":"FOLLOW_MOVE","bind":"$new","previousBind":"$gone","arrivedIn":zone,"body":[
            {"op":"DESTROY","objects":creatures()},
            gain(json!({"COUNT":{"op":"AND","conditions":[
                {"pred":"SAME_AS","ref":"BOUND","var":"$gone"},
                {"pred":"HAS_DESIGNATION","kind":"LAST_KNOWN"}]}}))]})
    };
    assert_eq!(
        serde_json::to_value(op(follow("GRAVEYARD"))).unwrap(),
        follow("GRAVEYARD")
    );
    assert!(!refused("Sorcery", spell(json!([follow("GRAVEYARD")]))));
    let (mut w, source) = main_phase();
    for _ in 0..2 {
        put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    }
    let dying = w.permanents.ids().len();
    let before = life(&w, P1);
    let mut other = w.clone();
    run(&mut other, source, follow("EXILE"));
    assert_eq!(life(&other, P1), before);
    run(&mut w, source, follow("GRAVEYARD"));
    let left = w.permanents.ids().len();
    assert_eq!(life(&w, P1), before + i64::try_from(dying - left).unwrap());
}

/// REQ-DSL-010. The greatest number noted in a turn, which reads 0 without one.
#[test]
fn req_dsl_010_greatest_number_of_the_turn() {
    let (mut w, source) = main_phase();
    let key = "turn.greatest.test";
    let greatest = json!({"MEMORY":key});
    assert_eq!(value(&w, source, greatest.clone()), 0);
    for n in [2, 5, 3] {
        run(
            &mut w,
            source,
            json!({"op":"REMEMBER","key":key,"into":"MEMORY","value":{"LITERAL":n}}),
        );
    }
    assert_eq!(value(&w, source, greatest), 5);
}

/// REQ-DSL-010. CR 603.2h. Triggered abilities with the same group share one limit.
#[test]
fn req_dsl_010_limit_of_a_group() {
    let two = |group: Value| {
        let one = |id: &str, kind: &str| {
            json!({"kind":"TRIGGERED","abilityId":id,"limit":{"perTurn":1,"group":group},
                "trigger":{"mode":"EVENT","event":{"kind":kind,"subject":me()}},
                "effect":[{"op":"DRAW","player":me(),"count":{"LITERAL":1}}]})
        };
        json!([one("test.a", "LIFE_GAINED"), one("test.b", "SCRY")])
    };
    accept("Enchantment", &[two(json!(1))], &[two(json!("one"))]);
    let activated = json!([{"kind":"ACTIVATED","abilityId":"test.act","cost":[{"cost":"TAP_SOURCE"}],
        "limits":[{"perTurn":1,"group":1}],"effect":[gain(one())]}]);
    assert!(refused("Artifact", activated));
}

/// REQ-DSL-010. A duration until a player becomes the monarch, and the events and numbers of other
/// abilities.
#[test]
fn req_dsl_010_shapes_of_events_and_durations() {
    let until = json!({"kind":"UNTIL_BECOMES_MONARCH","player":{"ref":"EACH_OPPONENT"}});
    let law = resolved(
        &until,
        &json!({"type":"RULE","kind":"PROHIBITION","action":"CAST","players":me()}),
    );
    assert_eq!(serde_json::to_value(op(law.clone())).unwrap(), law);
    accept("Sorcery", &[spell(json!([law]))], &[]);
    let or = json!({"kind":"LEAVES_BATTLEFIELD","orKinds":["UNTAPPED"],"subject":{"ref":"SELF"}});
    let total = json!({"kind":"ROLLED_DIE","subject":me(),"filters":{"lastOfRoll":true},
        "bind":{"rollTotal":"$eventAmount"}});
    accept(
        "Artifact",
        &[
            on(or, json!([gain(one())])),
            on(total, json!([gain(json!({"MEMORY":"event.amount"}))])),
            watch(json!({"kind":"LEARNED","subject":me()})),
            watch(json!({"kind":"EMPOWERED_ALLY","subject":me()})),
        ],
        &[],
    );
}

/// REQ-DSL-010. CR 305.1, 601.3. A permission to play a land that is used once in each of the
/// player's turns, together with one to cast.
#[test]
fn req_dsl_010_one_card_from_a_zone_each_turn() {
    let grant = |kind: &str, action: &str, zone: &str, objects: Value| {
        json!({"type":"RULE","kind":kind,"action":action,"players":me(),"zone":zone,
            "onceOnYourTurn":true,"objects":objects})
    };
    let land = json!({"zones":["GRAVEYARD"],"pred":"IS_LAND"});
    let both = json!([{"kind":"STATIC","abilityId":"test.grant","effects":[
        grant("PLAY_PERMISSION", "PLAY_LAND", "GRAVEYARD", land),
        grant("CAST_PERMISSION", "CAST", "GRAVEYARD", json!({"zones":["STACK"]}))]}]);
    assert!(!refused("Enchantment", both.clone()));
    let (mut w, source) = main_phase();
    let field = put(&mut w, P1, ZoneKind::Graveyard, "Land");
    set(&mut w, source, both);
    let offered = |w: &World| {
        w.priority_actions(P1)
            .iter()
            .any(|a| matches!(a, crate::choice::ChoiceResponse::PlayLand { object, .. } if *object == field))
    };
    assert!(offered(&w));
}

/// REQ-EVENT-001. CR 614.6, 615.1. A chosen source hurts its controller too, and prevented damage is
/// counted by the color of its source.
#[test]
fn req_event_001_damage_of_a_chosen_source() {
    let chosen = |with: Value, uses: Value| {
        let mut law = json!({"type":"RULE","kind":"DAMAGE_RULE","ability":{"kind":"REPLACEMENT",
            "abilityId":"test.damage","match":{"event":"DAMAGE_DEALT","affected":me(),
                "filters":{"source":{"pred":"SAME_AS","ref":"BOUND","var":"$source"}}},
            "replaceWith":with}});
        if !uses.is_null() {
            law["uses"] = uses;
        }
        spell(
            json!([{"op":"CHOOSE_FROM","bind":"$source","choice":{"chooser":me(),
                "kind":"OBJECTS","min":{"LITERAL":1},"max":{"LITERAL":1},
                "candidates":{"SELECTOR":creatures()}},"body":[
                resolved(&json!({"kind":"UNTIL_END_OF_TURN"}), &law)]}]),
        )
    };
    let amount = json!({"MEMORY":"event.amount"});
    let from = json!({"ref":"BOUND","var":"$damageSource"});
    let deal = |source: Value, to: Value| json!({"op":"DEAL_DAMAGE","source":source,"recipients":to,"amount":amount});
    let both = json!([{"op":"INSTEAD","instructions":[
        deal(from.clone(), me()),
        deal(json!({"ref":"SELF"}), json!({"ref":"CONTROLLER_OF","of":from})),
    ]}]);
    let red = json!([{"op":"PREVENT"},{"op":"INSTEAD","instructions":[
        {"op":"IF","cond":{"pred":"COMPARE","lhs":{"COUNT":{"op":"AND","conditions":[
            {"pred":"SAME_AS","ref":"BOUND","var":"$damageSource"},
            {"pred":"HAS_COLOR","value":{"name":"red"}},
            {"pred":"HAS_DESIGNATION","kind":"LAST_KNOWN"}]}},"cmp":"GE","rhs":{"LITERAL":1}},
         "then":[gain(amount.clone())]}]}]);
    accept(
        "Instant",
        &[chosen(both, json!(1)), chosen(red, Value::Null)],
        &[],
    );
}
