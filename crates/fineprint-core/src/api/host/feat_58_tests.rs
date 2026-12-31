// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Creatures that become attackers, X set on the stack, totals over a batch of events, what an
//! action acted on, entry tallies, and other single additions (REQ-DSL-015).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, Proposal};
use crate::choice::{ChoiceResponse, ChoiceSession, Status};
use crate::combat::AttackState;
use crate::designations::DesignationHost;
use crate::interp::{EvalContext, InterpEnv, Referent, eval_value};
use crate::permanent::AttackTarget;
use fineprint_dsl::ability::{AbilityAST, StaticEffect, TargetSlotAST};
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

/// What `f` makes of `w`. Each question gets the answer of `answer`, or its default.
fn answered(
    w: &World,
    f: impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + 'static,
    mut answer: impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    let mut session = ChoiceSession::start(w.clone(), f).unwrap();
    while let Some(q) = session.pending().cloned() {
        let response = answer(&q).unwrap_or(q.default_on_timeout);
        session.submit(q.request_id, response).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished");
    };
    state.clone()
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn request(object: ObjectId, mode: &str) -> CastRequest {
    CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: mode.into(),
        },
    }
}

fn round_trip(v: &Value) {
    assert_eq!(serde_json::to_value(op(v.clone())).unwrap(), *v);
}

fn unreadable(v: Value) {
    assert!(
        serde_json::from_value::<Instruction>(v.clone()).is_err(),
        "{v}"
    );
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn n(value: i64) -> Value {
    json!({"LITERAL":value})
}

fn it() -> Value {
    json!({"ref":"BOUND","var":"$it"})
}

fn naming(source: ObjectId, id: ObjectId) -> EvalContext {
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(id)]);
    ctx
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

fn number(w: &World, source: ObjectId, value: Value) -> i64 {
    let value: ValueExpressionAST = serde_json::from_value(value).unwrap();
    eval_value(w, &super::environment::context(P1, source), &value).unwrap()
}

/// A spell of P1 on the stack, cast from the hand with `x`.
fn on_stack(w: &mut World, x: Option<u64>) -> ObjectId {
    let held = put(w, P1, ZoneKind::Hand, "Sorcery");
    let req = request(held, "NORMAL");
    let spell = w.put_on_stack(&req);
    let mut proposal = Proposal::default();
    proposal.costs.x = x;
    let history = crate::casting::ActivateState::base_history(w, &req, spell, &proposal);
    w.memories
        .get_mut_or_default(spell)
        .set_spell_history(history);
    w.finish_entry(&req, spell, &proposal).unwrap();
    spell
}

/// A triggered ability on `event` with this effect.
fn on(event: Value, effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.watch",
        "trigger":{"mode":"EVENT","event":event},"effect":[effect]}])
}

fn amount() -> Value {
    json!({"MEMORY":"event.amount"})
}

/// What the abilities that wait after `f` know about `$eventAmount`.
fn heard(w: &mut World, f: impl FnOnce(&mut World)) -> Vec<Option<i64>> {
    use crate::triggers::{EVENT_AMOUNT, EventField};
    use fineprint_dsl::ability::FilterValue;
    let before = w.play.waiting.len();
    f(w);
    (w.play.waiting[before..].iter())
        .map(|(t, ..)| match t.bindings.get(EVENT_AMOUNT) {
            Some(EventField::Value(FilterValue::Int(n))) => Some(*n),
            _ => None,
        })
        .collect()
}

fn size(w: &mut World, id: ObjectId, power: i64, toughness: i64) {
    let f = face(w, id);
    f.power = Some(ValueExpressionAST::Literal(power));
    f.toughness = Some(ValueExpressionAST::Literal(toughness));
    live(w);
}

fn attack(w: &mut World, id: ObjectId) {
    AttackState::set_attacking(w, id, AttackTarget::Player(P2));
}

fn counters(w: &World, id: ObjectId, kind: &str) -> i64 {
    InterpEnv::object(w, id).map_or(0, |v| v.counters.get(kind).copied().unwrap_or(0))
}

/// The permanent that a new creature card of P1 with `abilities` becomes, with these answers.
fn entered(
    w: &World,
    abilities: Value,
    answer: impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> (World, ObjectId) {
    assert!(!refused("Creature", abilities.clone()), "{abilities}");
    let mut w = w.clone();
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, held, abilities);
    let card = w.zones.object(held).unwrap().card;
    let enter = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.put_onto_battlefield(c, P1, held).map(|_| ())
    };
    let mut w = answered(&w, enter, answer);
    live(&mut w);
    let id = w.zones.object_of_card(card).unwrap();
    (w, id)
}

fn entering(ops: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"test.enter",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},"replaceWith":ops})
}

fn spell(effect: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":effect}])
}

/// REQ-TURN-002. CR 508.4, 508.4a. A creature on the battlefield is attacking from now on.
#[test]
fn req_turn_002_a_permanent_becomes_an_attacker() {
    let (mut w, source) = main_phase();
    let joining = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let step = native(
        "native.combat.become_attacking",
        json!({"objects":it(),"defender":{"ref":"EACH_OPPONENT"}}),
    );
    assert!(!refused(
        "Sorcery",
        spell(json!([native(
            "native.combat.become_attacking",
            json!({"objects":creatures()})
        )]))
    ));
    let attacks = |w: &World| crate::combat::DamageHost::attackers(w).contains(&joining);
    run_as(&mut w, &naming(source, joining), step.clone());
    assert!(!attacks(&w));
    w.begin_phase(Phase::Combat).unwrap();
    attack(&mut w, source);
    run_as(&mut w, &naming(source, joining), step);
    assert!(attacks(&w));
}

/// REQ-CAST-001. CR 107.3a. The X of a spell and of an ability on the stack becomes a number.
#[test]
fn req_cast_001_x_becomes_a_number() {
    let (mut w, source) = main_phase();
    let set_x = |to: Value| native("native.spell.set_x", json!({"objects":it(),"value":to}));
    let with = on_stack(&mut w, Some(3));
    let without = on_stack(&mut w, None);
    let x = |w: &World, id| {
        let history = w.memories.get(id).and_then(|m| m.spell_history());
        history.and_then(|h| h.x_value)
    };
    for id in [with, without] {
        run_as(&mut w, &naming(source, id), set_x(json!(5)));
    }
    assert_eq!((x(&w, with), x(&w, without)), (Some(5), None));
    assert_eq!(w.play.proposals.get(&with).unwrap().costs.x, Some(5));
    let all = |to: i64| {
        let params = json!({"objects":{"zones":["STACK"]},"value":to});
        spell(json!([native("native.spell.set_x", params)]))
    };
    assert!(!refused("Sorcery", all(5)) && refused("Sorcery", all(-1)));
}

/// REQ-DSL-010. CR 122.1. One counter of each kind among some permanents goes to one of others.
#[test]
fn req_dsl_010_a_counter_of_each_kind() {
    let (mut w, source) = main_phase();
    let [a, b, to] = [P1; 3].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Creature"));
    for (id, kind, count) in [(a, "charge", 2), (b, "charge", 1), (b, "oil", 3)] {
        let step = json!({"op":"PUT_COUNTERS","objects":it(),"kind":kind,"count":n(count)});
        run_as(&mut w, &naming(source, id), step);
    }
    let step = native(
        "native.counters.each_kind",
        json!({"from":creatures(),"to":it()}),
    );
    run_as(&mut w, &naming(source, to), step);
    assert_eq!(
        (counters(&w, to, "charge"), counters(&w, to, "oil")),
        (1, 1)
    );
}

/// REQ-EVENT-002. CR 603.2c, 603.10a. The total power of the creatures that died together.
#[test]
fn req_event_002_total_power_of_a_batch() {
    let (mut w, source) = main_phase();
    let watch = on(
        json!({"kind":"DIES","subject":creatures(),"batch":"ONE_OR_MORE",
            "bind":{"totalPower":"$eventAmount"}}),
        gain(amount()),
    );
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    assert!(!refused("Artifact", watch.clone()));
    set(&mut w, relic, watch);
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    size(&mut w, other, 5, 1);
    size(&mut w, source, 2, 2);
    let step = json!({"op":"DESTROY","objects":creatures()});
    assert_eq!(heard(&mut w, |w| run(w, relic, step)), [Some(7)]);
}

/// REQ-EVENT-002. CR 603.2c. How many players the creatures dealt damage to at once.
#[test]
fn req_event_002_number_of_players_dealt_damage() {
    let (mut w, source) = main_phase();
    let watch = on(
        json!({"kind":"DAMAGE_DEALT","subject":creatures(),"batch":"ONE_OR_MORE",
            "bind":{"hurtPlayers":"$eventAmount"}}),
        gain(amount()),
    );
    assert!(!refused("Artifact", watch.clone()));
    set(&mut w, source, watch);
    let step = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"amount":n(3),
        "recipients":{"players":"ALL_PLAYERS"}});
    assert_eq!(heard(&mut w, |w| run(w, source, step)), [Some(2)]);
}

/// REQ-EVENT-002. CR 506.5, 603.10a. A creature that dies was the only attacker.
#[test]
fn req_event_002_died_attacking_alone() {
    let watch = on(
        json!({"kind":"DIES","subject":creatures(),"filters":{"foughtAlone":true}}),
        gain(n(1)),
    );
    assert!(!refused("Artifact", watch.clone()));
    for others in [0, 1] {
        let (mut w, source) = main_phase();
        let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        set(&mut w, relic, watch.clone());
        let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
        w.begin_phase(Phase::Combat).unwrap();
        attack(&mut w, source);
        if others == 1 {
            attack(&mut w, other);
        }
        let die = json!({"op":"DESTROY","objects":it()});
        let n = heard(&mut w, |w| run_as(w, &naming(relic, source), die)).len();
        assert_eq!(n, 1 - others);
    }
}

/// REQ-EVENT-002. CR 701.22a. How many cards a scry put on the bottom.
#[test]
fn req_event_002_cards_put_on_the_bottom() {
    let (mut w, source) = main_phase();
    let watch = on(
        json!({"kind":"SCRY","subject":me(),"bind":{"toBottom":"$eventAmount"}}),
        gain(amount()),
    );
    assert!(!refused("Artifact", watch.clone()));
    set(&mut w, source, watch);
    let key = "action.scry.looked";
    let top = w.library(P1)[0];
    let mut ctx = super::environment::context(P1, source);
    ctx.linked.insert(key.into(), vec![Referent::Object(top)]);
    let close = |least: i64| {
        json!({"op":"PUT_ON_TOP_OR_BOTTOM","player":me(),
            "objects":{"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":key},
            "choice":{"kind":"OBJECTS","chooser":me(),"min":n(least),"max":n(least)}})
    };
    let mut kept = w.clone();
    assert_eq!(heard(&mut kept, |w| run_as(w, &ctx, close(0))), [Some(0)]);
    assert_eq!(heard(&mut w, |w| run_as(w, &ctx, close(1))), [Some(1)]);
}

/// REQ-EVENT-002. CR 706.3. One trigger for a roll of several dice, with the highest result.
#[test]
fn req_event_002_highest_result_of_a_roll() {
    let (mut w, source) = main_phase();
    let watch = |last: Value| {
        on(
            json!({"kind":"ROLLED_DIE","subject":me(),"filters":{"lastOfRoll":last},
                "bind":{"highestResult":"$eventAmount"}}),
            gain(amount()),
        )
    };
    assert!(!refused("Artifact", watch(json!(true))));
    assert!(refused("Artifact", watch(json!(false))));
    set(&mut w, source, watch(json!(true)));
    let roll = json!({"op":"RANDOM_TRIAL","player":me(),"action":"ROLL_DIE","sides":6,
        "count":n(3),"body":[gain(json!({"MEMORY":"trial.highest"}))]});
    let before = life(&w, P1);
    let found = heard(&mut w, |w| run(w, source, roll));
    assert_eq!(found, [Some(life(&w, P1) - before)]);
}

/// REQ-DSL-004. CR 702.82b. How many of the devoured creatures had a subtype.
#[test]
fn req_dsl_004_devoured_creatures_of_a_type() {
    let (mut w, _) = main_phase();
    for subtype in ["Goblin", "Goblin", "Elf"] {
        let id = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
        face(&mut w, id).subtypes = vec![subtype.into()];
    }
    live(&mut w);
    let count = json!({"MEMORY":"devour.devoured.type.goblin"});
    let mut eats = on(
        json!({"kind":"ENTERS","subject":{"ref":"SELF"}}),
        gain(count.clone()),
    );
    let devour = json!({"kind":"KEYWORD","abilityId":"test.eat","keyword":"DEVOUR",
        "params":{"n":1}});
    eats.as_array_mut().unwrap().push(devour);
    let (w, id) = entered(&w, eats, |q| {
        if q.choice_type == crate::choice::ChoiceType::OrderCards {
            return None;
        }
        let crate::choice::ChoiceOptions::Enumerated(options) = &q.options else {
            return None;
        };
        let objects = options.iter().filter_map(|o| match o {
            crate::choice::ChoiceOption::Object(id) => Some(*id),
            _ => None,
        });
        Some(ChoiceResponse::SubmitObjectSelection {
            objects: objects.collect(),
        })
    });
    let eaten = number(&w, id, json!({"MEMORY":"devour.devoured"}));
    assert_eq!((number(&w, id, count), eaten), (2, 4));
}

/// REQ-DSL-009. CR 208.2b, 614.12a. The size of a creature is that of what was sacrificed for it.
#[test]
fn req_dsl_009_size_of_what_was_sacrificed() {
    let (mut w, source) = main_phase();
    size(&mut w, source, 1, 4);
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    size(&mut w, other, 3, 2);
    let grows = json!([entering(json!([
        {"op":"INSTEAD","instructions":[{"op":"SACRIFICE","player":me(),
            "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},"count":n(2)}]},
        {"op":"MODIFY_EVENT","set":{"basePower":"entry.sacrificedPower",
            "baseToughness":"entry.sacrificedToughness"}}]))]);
    let (w, id) = entered(&w, grows, |_| None);
    let view = InterpEnv::object(&w, id).unwrap();
    assert_eq!((view.power, view.toughness), (Some(4), Some(6)));
}

/// REQ-DSL-010. CR 601.2i, 701.34a, 701.68a. What an action acted on is known to the next step.
#[test]
fn req_dsl_010_objects_of_the_last_action() {
    let known = |key: &str| json!({"ref":"REMEMBERED","key":key});
    let tap = |key: &str| json!({"op":"TAP_OR_UNTAP","action":"TAP","objects":known(key)});
    let tapped = |w: &World, id| InterpEnv::object(w, id).unwrap().tapped;

    let (mut w, source) = main_phase();
    w.permanents.set_tapped(source, false).unwrap();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let after = spell(json!([{"op":"BLIGHT","n":n(1)}, tap("action.blighted")]));
    assert!(!refused("Sorcery", after.clone()));
    set(&mut w, source, after);
    run(&mut w, source, json!({"op":"BLIGHT","n":n(1)}));
    run(&mut w, source, tap("action.blighted"));
    let marked = [source, other].map(|id| (counters(&w, id, "-1/-1") == 1, tapped(&w, id)));
    assert!(marked == [(true, true), (false, false)] || marked == [(false, false), (true, true)]);

    let (mut w, source) = main_phase();
    w.permanents.set_tapped(source, false).unwrap();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let charge = json!({"op":"PUT_COUNTERS","objects":it(),"kind":"charge","count":n(1)});
    run_as(&mut w, &naming(source, other), charge);
    let after = spell(json!([{"op":"PROLIFERATE"}, tap("action.proliferated")]));
    assert!(!refused("Sorcery", after.clone()));
    set(&mut w, source, after);
    let mut w = answered(
        &w,
        move |w, c| {
            let ctx = super::environment::context(P1, source);
            w.instruction(c, &ctx, &op(json!({"op":"PROLIFERATE"})))
        },
        |_| None,
    );
    let grown = counters(&w, other, "charge") == 2;
    run(&mut w, source, tap("action.proliferated"));
    assert_eq!((tapped(&w, source), tapped(&w, other)), (false, grown));

    let copies = json!([
        {"op":"CAST_FROM","objects":{"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":me()},
            "withoutPaying":true},
        {"op":"COPY_SPELL_OR_ABILITY","objects":known("action.cast")}]);
    assert!(!refused("Sorcery", spell(copies)));
}

/// REQ-DSL-004. CR 120.6. How much excess damage was dealt to another recipient.
#[test]
fn req_dsl_004_excess_damage_that_was_moved() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let moved = json!({"MEMORY":"damage.excessMoved"});
    set(&mut w, source, spell(json!([gain(moved.clone())])));
    for (dealt, rest) in [(5, 3), (1, 0)] {
        let step = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":it(),
            "amount":n(dealt),"excessTo":{"ref":"EACH_OPPONENT"}});
        let mut w = w.clone();
        run_as(&mut w, &naming(source, bear), step);
        assert_eq!(number(&w, source, moved.clone()), rest);
        assert_eq!(life(&w, P2), 20 - rest);
    }
}

/// REQ-DSL-009. CR 707.5. A permanent knows what it copied as it entered.
#[test]
fn req_dsl_009_the_copied_creature_is_known() {
    let (mut w, _) = main_phase();
    let model = put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
    let tap = json!({"op":"TAP_OR_UNTAP","action":"TAP",
        "objects":{"ref":"REMEMBERED","key":"entry.copied"}});
    let trigger = on(
        json!({"kind":"ENTERS","subject":{"ref":"SELF"}}),
        tap.clone(),
    );
    let copy = json!({"op":"COPY_ENTRY","selector":{"zones":["BATTLEFIELD"],
        "pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},"gainsThisTurn":trigger});
    let mut ability = entering(json!([copy]));
    ability["tierHint"] = json!("COPY_ETB");
    let (mut w, id) = entered(&w, json!([ability]), |_| None);
    run(&mut w, id, tap);
    assert!(InterpEnv::object(&w, model).unwrap().tapped);
}

/// REQ-DSL-009. CR 614.12. Chance picks the form of a creature as it enters.
#[test]
fn req_dsl_009_a_form_at_random() {
    let form = |id: &str, power: i64| json!({"id":id,"except":{"power":power}});
    let enter = |random: Value| {
        let mut op = json!({"op":"ENTER_AS","forms":[form("a", 5), form("b", 6)]});
        if !random.is_null() {
            op["random"] = random;
        }
        json!([entering(json!([op]))])
    };
    assert!(refused("Creature", enter(json!(false))));
    assert!(!refused("Creature", enter(Value::Null)));
    let (w, _) = main_phase();
    let mut asked = false;
    let (w, id) = entered(&w, enter(json!(true)), |_| {
        asked = true;
        None
    });
    let power = InterpEnv::object(&w, id).unwrap().power;
    assert!(!asked && matches!(power, Some(5 | 6)), "{power:?}");
}

/// REQ-DSL-003. CR 702.95b. The creature that a given creature is paired with.
#[test]
fn req_dsl_003_paired_with_another() {
    let (mut w, source) = main_phase();
    w.permanents.set_tapped(source, false).unwrap();
    let [one, two] = [P1; 2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Creature"));
    for (id, other) in [(one, two), (two, one)] {
        let link = format!("{}:{}", P1.get(), other.get());
        w.set_object_designation(
            id,
            super::designation::PAIRED,
            Some(crate::state::DesignationValue::Text(link)),
        );
    }
    let partner = json!({"zones":["BATTLEFIELD"],"pred":"PAIRED_WITH","ref":"BOUND","var":"$it"});
    let step = json!({"op":"TAP_OR_UNTAP","action":"TAP","objects":partner});
    round_trip(&step);
    assert!(!refused(
        "Sorcery",
        spell(json!([{"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],
            "pred":"PAIRED_WITH","ref":"SELF"}}]))
    ));
    run_as(&mut w, &naming(source, one), step);
    let tapped = [source, one, two].map(|id| InterpEnv::object(&w, id).unwrap().tapped);
    assert_eq!(tapped, [false, false, true]);
}

/// REQ-DSL-010. CR 500.4, 611.2a. A duration that passes over the same step of this turn.
#[test]
fn req_dsl_010_until_a_step_of_a_later_turn() {
    use crate::effects::{ExpiryHook, TurnEvent, expiry_hook, hook_expires};
    use fineprint_dsl::ability::StepId;
    let (w, source) = main_phase();
    let raw = json!({"kind":"UNTIL","step":"DRAW","whose":me(),"afterThisTurn":true});
    let duration: fineprint_dsl::effect::DurationAST = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(serde_json::to_value(&duration).unwrap(), raw);
    let ctx = super::environment::context(P1, source);
    let hook: ExpiryHook = expiry_hook(&w, &ctx, &duration).unwrap();
    let ends = |active_player, turn| {
        let step = StepId::Draw;
        hook_expires(
            &hook,
            &TurnEvent::TurnStepBegins {
                step,
                active_player,
                turn,
            },
        )
    };
    assert_eq!(
        (ends(P1, 1), ends(P2, 2), ends(P1, 3)),
        (false, false, true)
    );
}

/// REQ-ZONE-002. CR 608.2n. A spell goes to its owner's hand as it resolves.
#[test]
fn req_zone_002_spell_returned_as_it_resolves() {
    let (mut w, source) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    set(&mut w, held, spell(json!([gain(n(1))])));
    let card = w.zones.object(held).unwrap().card;
    let req = request(held, "NORMAL");
    let id = w.put_on_stack(&req);
    w.finish_entry(&req, id, &Proposal::default()).unwrap();
    let step = |to: &str| {
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
            "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"EXILE_AS_RESOLVES",
                "objects":it(),"to":to}]})
    };
    let cast = |to: &str| {
        on(
            json!({"kind":"CAST","subject":me(),"bind":{"object":"$it"}}),
            step(to),
        )
    };
    assert!(!refused("Artifact", cast("HAND")) && refused("Artifact", cast("LIBRARY")));
    run_as(&mut w, &naming(source, id), step("HAND"));
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    let there = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.zones.object(there).unwrap().zone, ZoneId::Hand(P1));
}

/// REQ-DSL-004. CR 702.29a. How often cards with one name were cycled this game.
#[test]
fn req_dsl_004_cards_of_a_name_cycled() {
    use crate::triggers::TriggerEvent;
    use fineprint_dsl::ability::EventKind;
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Sorcery");
    face(&mut w, card).name = "Test Wheel".into();
    let other = put(&mut w, P1, ZoneKind::Graveyard, "Sorcery");
    face(&mut w, other).name = "Test Barrow".into();
    let cycled = json!({"MEMORY":"controller.cyclesThisGame.Test Wheel"});
    set(&mut w, source, spell(json!([gain(cycled.clone())])));
    let deeds = [card, other].map(|id| {
        TriggerEvent::new(vec![EventKind::Cycled])
            .with_player(P1)
            .with_object(Some(id), Some(id))
    });
    w.count_deeds(&deeds);
    assert_eq!(number(&w, source, cycled), 1);
}

/// REQ-DSL-003. CR 108.4a. A card in a graveyard is asked for its owner instead of a controller.
#[test]
fn req_dsl_003_controller_of_a_card_in_a_graveyard() {
    let (mut w, source) = main_phase();
    let [own, theirs] = [P1, P2].map(|p| put(&mut w, p, ZoneKind::Graveyard, "Creature"));
    let selector = json!({"zones":["GRAVEYARD"],"pred":"CONTROLLER_MATCHES",
        "matches":{"pred":"SAME_AS","ref":"CONTROLLER"}});
    run(
        &mut w,
        source,
        json!({"op":"MOVE","objects":selector,"toZone":"EXILE"}),
    );
    let there = |id| w.zones.object(id).is_some();
    assert!(!there(own) && there(theirs));
}

/// REQ-ZONE-001. CR 708.2. A card enters face down as a land, without a size.
#[test]
fn req_zone_001_face_down_as_a_land() {
    let (mut w, source) = main_phase();
    let dead = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let card = w.zones.object(dead).unwrap().card;
    let step = |listed: Value| {
        json!({"op":"MOVE","objects":{"zones":["GRAVEYARD"]},"toZone":"BATTLEFIELD",
            "faceDown":true,"faceDownAs":listed})
    };
    let land = step(json!({"cardTypes":["Land"],"subtypes":["Forest"]}));
    round_trip(&land);
    for wrong in [
        json!({"cardTypes":["Creature"]}),
        json!({"cardTypes":["Land"],"power":1,"toughness":1}),
        json!({"cardTypes":[]}),
    ] {
        unreadable(step(wrong));
    }
    run(&mut w, source, land);
    let view = InterpEnv::object(&w, w.zones.object_of_card(card).unwrap()).unwrap();
    assert!(view.face_down && view.power.is_none());
    assert!(view.characteristics.subtypes.contains("Forest"));
}

/// REQ-DSL-005. CR 601.2c. A second target that shares one of three card types with the first.
#[test]
fn req_dsl_005_targets_that_share_one_of_three_types() {
    use crate::choice::ChoiceTarget;
    let (mut w, _) = main_phase();
    let [relic, gear, land] =
        ["Artifact", "Artifact", "Land"].map(|t| put(&mut w, P1, ZoneKind::Battlefield, t));
    let seals = ["Enchantment"; 2].map(|t| put(&mut w, P1, ZoneKind::Battlefield, t));
    let previous = json!({"shares":"ARTIFACT_CREATURE_OR_LAND"});
    let slot: TargetSlotAST = serde_json::from_value(json!({"slot":1,"min":1,"max":1,
        "previous":previous,"selector":{"zones":["BATTLEFIELD"]}}))
    .unwrap();
    assert_eq!(serde_json::to_value(&slot).unwrap()["previous"], previous);
    let all = [relic, gear, land, seals[0], seals[1]].map(ChoiceTarget::Object);
    let fits = |first: ObjectId, second: ObjectId| {
        let request = crate::choice::TargetSlot {
            min: 1,
            max: 1,
            legal: all.to_vec(),
            current: vec![],
            groups: w.target_partitions(&slot, &all),
            previous: slot.previous,
            distinct_groups: false,
            constraint: None,
        }
        .constrain();
        request.follows(
            Some(&[ChoiceTarget::Object(first)]),
            &[ChoiceTarget::Object(second)],
        )
    };
    assert!(fits(relic, gear) && !fits(relic, land) && !fits(seals[0], seals[1]));
}

/// REQ-FMT-002. CR 903.4. A leader that lets some cards into its deck whatever their colors.
#[test]
fn req_fmt_002_cards_of_any_color_beside_a_leader() {
    let stated = |cards: Value| {
        rule(json!({"type":"RULE","kind":"ZONE_RULE","action":"DECK_IDENTITY","anyIdentity":cards}))
    };
    let cards = json!([{"types":["Artifact","Creature"]},{"subtypes":["Equipment"]}]);
    assert!(!refused("Creature", stated(cards.clone())));
    for wrong in [json!([]), json!([{}]), json!([{"colors":["G"]}])] {
        assert!(refused("Creature", stated(wrong)));
    }
    let mut leader = defs().remove(0);
    leader.faces[0].abilities = serde_json::from_value(stated(cards)).unwrap();
    let AbilityAST::Static(a) = &leader.faces[0].abilities[0] else {
        panic!("no static ability");
    };
    let StaticEffect::Rule(rule) = &a.effects[0] else {
        panic!("no rule");
    };
    let free = crate::format::stated_identity_exceptions(rule).unwrap();
    let fits = |types: &[&str], subtypes: &[&str]| {
        let mut face = defs().remove(0).faces.remove(0);
        face.card_types = types.iter().map(|t| (*t).into()).collect();
        face.subtypes = subtypes.iter().map(|t| (*t).into()).collect();
        free.iter().any(|stated| stated.admits(&face))
    };
    assert!(fits(&["Artifact", "Creature"], &[]) && fits(&["Artifact"], &["Equipment"]));
    assert!(!fits(&["Artifact"], &[]) && !fits(&["Creature"], &["Elf"]));
}
