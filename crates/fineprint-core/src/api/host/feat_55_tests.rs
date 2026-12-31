// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Events of keyword actions and prevented damage, replacement filters, prices for some targets and
//! numbers from the history (REQ-DSL-010, REQ-EVENT-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoiceResponse, ChoiceSession, Status};
use crate::interp::{EvalContext, InterpEnv, Referent};
use crate::mana::{ManaType, ManaUnit};
use crate::triggers::TriggerEvent;
use fineprint_dsl::ability::EventKind;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use fineprint_dsl::mana::ManaCostDSL;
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

fn power(w: &World, id: ObjectId) -> Option<i64> {
    InterpEnv::object(w, id).unwrap().power
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn mine() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":me()})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":layer,
        "affected":affected,"modification":modification}]}])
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

fn cost(w: &mut World, id: ObjectId, mana: &str) {
    face(w, id).mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    live(w);
}

fn cast_of(object: ObjectId, face_index: u32, mode: &str) -> ChoiceResponse {
    ChoiceResponse::InitiateCast {
        object,
        face_index,
        cast_mode: mode.into(),
    }
}

fn offers(w: &World, id: ObjectId, mode: &str) -> bool {
    w.priority_actions(P1).contains(&cast_of(id, 0, mode))
}

fn add_mana(w: &mut World, kind: ManaType, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1).add(ManaUnit::new(kind, source));
    }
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

/// How often the abilities trigger in what `f` does.
fn hears(w: &mut World, f: impl FnOnce(&mut World)) -> usize {
    let before = w.play.waiting.len();
    f(w);
    w.play.waiting.len() - before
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

/// REQ-DSL-010. CR 706. How many dice of a roll show a certain number.
#[test]
fn req_dsl_010_dice_with_one_result() {
    let (mut w, source) = main_phase();
    let count = |n: u32| json!({"MEMORY":format!("trial.count.{n}")});
    run(
        &mut w,
        source,
        json!({"op":"RANDOM_TRIAL","player":me(),"action":"ROLL_DIE","sides":2,"count":{"LITERAL":5},
            "body":[gain(count(1)), gain(count(2)), gain(count(3))]}),
    );
    assert_eq!(life(&w, P1), 25);
}

/// REQ-EVENT-001. CR 603.2, 702.174a, 702.24a. What players do with keywords is an event.
#[test]
fn req_event_001_events_of_keywords() {
    let bends =
        json!({"kind":"WATERBEND","orKinds":["EARTHBEND","FIREBEND","AIRBEND"],"subject":me()});
    accept(
        "Enchantment",
        &[
            watch(json!({"kind":"GIFT_GIVEN","subject":me()})),
            watch(json!({"kind":"CUMULATIVE_UPKEEP_PAID","subject":mine()})),
            watch(bends.clone()),
        ],
        &[watch(
            json!({"kind":"WATERBEND","orKinds":["GIFT_GIVEN"],"subject":me()}),
        )],
    );
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let bigger = json!({"op":"MODIFY_PT","power":{"MEMORY":"controller.bendsThisTurn"},
        "toughness":{"LITERAL":0}});
    let bigger = change("7c", json!({"ref":"SELF"}), bigger);
    accept("Creature", std::slice::from_ref(&bigger), &[]);
    set(&mut w, bear, bigger);
    set(&mut w, source, watch(bends));
    let heard = hears(&mut w, |w| {
        for kind in [EventKind::Waterbend, EventKind::Airbend, EventKind::Airbend] {
            w.detect_events(&[TriggerEvent::new(vec![kind]).with_player(P1)])
                .unwrap();
        }
    });
    live(&mut w);
    assert_eq!((heard, power(&w, bear)), (3, Some(4)));
}

/// REQ-EVENT-001. CR 615.1, 615.13. Prevented damage is an event, and a player may decline.
#[test]
fn req_event_001_prevented_damage() {
    let prevent = |optional: bool| {
        let mut a = replaces(
            "DAMAGE_DEALT",
            me(),
            json!({}),
            json!([{"op":"PREVENT",
            "amount":{"LITERAL":2}}]),
        );
        if optional {
            a[0]["optional"] = json!(true);
        }
        a
    };
    let heard = watch(json!({"kind":"DAMAGE_PREVENTED","subject":me(),
        "bind":{"amount":"$eventAmount"}}));
    accept("Enchantment", &[prevent(true), heard.clone()], &[]);
    let (mut w, source) = main_phase();
    let wall = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, source, heard);
    set(&mut w, wall, prevent(false));
    let hit = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":me(),
        "amount":{"LITERAL":3}});
    assert_eq!(hears(&mut w, |w| run(w, source, hit.clone())), 1);
    assert_eq!(life(&w, P1), 19);
    set(&mut w, wall, prevent(true));
    for (answer, left) in [(ChoiceResponse::Yes, 18), (ChoiceResponse::No, 16)] {
        let hit = hit.clone();
        let step = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            let ctx = super::environment::context(P1, source);
            w.instruction(c, &ctx, &op(hit.clone()))
        };
        assert_eq!(
            life(&answered(&w, step, |_| Some(answer.clone())), P1),
            left
        );
    }
}

/// REQ-DSL-003. CR 115.9b, 701.19a. Spells with a single target, and regeneration of the turn.
#[test]
fn req_dsl_003_only_target_and_regeneration() {
    let only = |only: Value| {
        watch(json!({"kind":"CAST","subject":{"pred":"TARGETS",
            "matches":{"pred":"IS_CREATURE"},"only":only}}))
    };
    accept("Enchantment", &[only(json!(true))], &[only(json!(false))]);
    let (mut w, source) = main_phase();
    let key = json!({"MEMORY":"source.regeneratedThisTurn"});
    let grown = json!({"op":"MODIFY_PT","power":key,"toughness":{"LITERAL":0}});
    let grown = change("7c", json!({"ref":"SELF"}), grown);
    accept("Creature", std::slice::from_ref(&grown), &[]);
    set(&mut w, source, grown);
    run(
        &mut w,
        source,
        json!({"op":"REGENERATE","objects":{"ref":"SELF"}}),
    );
    assert_eq!(value(&w, source, key.clone()), 0);
    run(
        &mut w,
        source,
        json!({"op":"DESTROY","objects":{"ref":"SELF"}}),
    );
    assert_eq!(value(&w, source, key), 1);
}

/// REQ-DSL-010. CR 502.3. A permanent stays tapped during two untap steps.
#[test]
fn req_dsl_010_two_untap_steps() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    w.permanents.set_tapped(bear, true).unwrap();
    let step = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
        "effects":[{"type":"RULE","kind":"UNTAP_RULE","nextUntap":"OBJECT_CONTROLLER","steps":2,
            "objects":it(),"untaps":false}]});
    run_as(&mut w, &named(bear)(source), step);
    for stays in [true, true, false] {
        assert_eq!(!w.untap_options(P2).forced.contains(&bear), stays);
        w.clear_untap_restrictions(P2).unwrap();
    }
}

/// REQ-CAST-001. CR 601.2f. A spell costs more for each target of a certain kind.
#[test]
fn req_cast_001_price_for_some_targets() {
    let more = rule(json!({"type":"RULE","kind":"COST_INCREASE","players":me(),
        "cost":[{"cost":"PAY_MANA","mana":"{1}"}],
        "perTarget":{"zones":["BATTLEFIELD"],"pred":"TAPPED"}}));
    accept("Enchantment", std::slice::from_ref(&more), &[]);
    for tapped in [false, true] {
        let (mut w, source) = main_phase();
        for id in w.permanents.ids() {
            w.permanents.set_tapped(id, tapped).unwrap();
        }
        let card = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
        cost(&mut w, card, "{G}");
        let spell = json!([{"kind":"SPELL","abilityId":"test.spell","targets":[{"slot":0,"min":1,
            "max":1,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}],
            "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]);
        set(&mut w, card, spell);
        set(&mut w, source, more.clone());
        add_mana(&mut w, ManaType::Green, 1);
        assert_eq!(offers(&w, card, "NORMAL"), !tapped);
    }
}

/// REQ-DSL-010. CR 701.6a, 603.2d. Rules about abilities on the stack and those of emblems.
#[test]
fn req_dsl_010_rules_about_abilities() {
    let ban = |more: Value| {
        rule(
            json!({"type":"RULE","kind":"PROHIBITION","action":"COUNTER","players":me(),
            "objects":{"zones":["STACK"],"pred":"CONTROLLED_BY","player":me()},"abilities":more}),
        )
    };
    let emblems = |action: &str| {
        rule(
            json!({"type":"RULE","kind":"TRIGGER_RULE","action":action,"emblems":true,
            "kinds":["ENTERS"],"players":me()}),
        )
    };
    accept(
        "Enchantment",
        &[ban(json!(true)), emblems("ADDITIONAL")],
        &[ban(json!(1)), emblems("SUPPRESS")],
    );
}

/// REQ-DSL-006. CR 700.2b, 603.3c. "Choose up to X" of a triggered ability.
#[test]
fn req_dsl_006_number_of_modes_from_a_value() {
    let modes = |min: u32| {
        let mode = |id: &str| json!({"id":id,"effect":[gain(one())]});
        json!([{"kind":"TRIGGERED","abilityId":"test.modes","effect":[],
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
            "modes":{"min":min,"max":2,"maxValue":{"COUNT":creatures()},
                "modes":[mode("a"), mode("b")]}}])
    };
    let mut spell = modes(0);
    spell[0]["kind"] = json!("SPELL");
    spell[0].as_object_mut().unwrap().remove("trigger");
    accept("Creature", &[modes(0)], &[modes(1)]);
    assert!(refused("Sorcery", spell));
}

/// REQ-EVENT-001. CR 121.1, 614.1a, 702.29a. Filters of replacement effects.
#[test]
fn req_event_001_filters_of_replacements() {
    let instead = || json!([{"op":"INSTEAD","instructions":[gain(one())]}]);
    let draw = |filters: Value| replaces("DRAWN", me(), filters, instead());
    let cards = || json!({"pred":"OWNED_BY","player":me()});
    let cycled = |to: &str| {
        let with = json!([{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]);
        replaces("ZONE_CHANGE", cards(), json!({"cycled":true,"to":to}), with)
    };
    let modular = |word: &str| {
        let with = json!([{"op":"MODIFY_EVENT","set":{"add":1}}]);
        replaces("COUNTERS_PUT", mine(), json!({"keyword":word}), with)
    };
    accept(
        "Enchantment",
        &[
            draw(json!({"exceptFirstDraw":true,"firstThisTurn":true})),
            cycled("GRAVEYARD"),
            modular("MODULAR"),
        ],
        &[draw(json!({"firstThisTurn":true})), modular("NO_WORD")],
    );
    let (mut w, source) = main_phase();
    let step = json!({"op":"DRAW","player":me(),"count":{"LITERAL":1}});
    let mut first = draw(json!({"exceptFirstDraw":true,"firstThisTurn":true}));
    first[0]["replaceWith"][0]["instructions"] = json!([gain(one()), step]);
    set(&mut w, source, first);
    for _ in 0..2 {
        run(&mut w, source, step.clone());
    }
    assert_eq!(life(&w, P1), 21, "only the first draw is replaced");
}

/// REQ-CORE-004. CR 508.4. A permanent can enter attacking by its own ability.
#[test]
fn req_core_004_enters_attacking() {
    let enter = json!([{"op":"MODIFY_EVENT","set":{"tapped":true,"attacking":true}}]);
    let abilities = replaces("ENTERS", json!({"ref":"SELF"}), json!({}), enter);
    accept("Creature", std::slice::from_ref(&abilities), &[]);
    for (phase, attackers) in [(Phase::PostcombatMain, 0), (Phase::Combat, 1)] {
        let (mut w, source) = main_phase();
        let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
        set(&mut w, card, abilities.clone());
        w.begin_phase(phase).unwrap();
        let mut c = ChoiceContext::auto_default();
        assert!(World::put_onto_battlefield(&mut w, &mut c, P1, card).unwrap());
        let count = json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"ATTACKING"}});
        assert_eq!(value(&w, source, count), attackers);
    }
}

/// REQ-DSL-010. CR 608.2f, 120.3. Several creatures deal damage at the same time.
#[test]
fn req_dsl_010_several_sources_of_damage() {
    let (mut w, source) = main_phase();
    for _ in 0..3 {
        put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    }
    let artifacts = json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE",
        "value":{"name":"Artifact"}});
    let step = json!({"op":"DEAL_DAMAGE","source":artifacts,
        "recipients":{"ref":"EACH_OPPONENT"},"amount":one()});
    run(&mut w, source, step);
    assert_eq!(life(&w, P2), 17);
}

/// REQ-DSL-010. CR 707.9. A copy token enters with a number of counters that is worked out.
#[test]
fn req_dsl_010_copy_with_counted_counters() {
    let (mut w, source) = main_phase();
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let before = w.permanents.ids();
    let step = json!({"op":"CREATE_COPY_TOKEN","of":it(),
        "except":{"counters":{"charge":{"COUNT":mine()}}}});
    run_as(&mut w, &named(relic)(source), step);
    let new = (w.permanents.ids().into_iter()).find(|id| !before.contains(id));
    let charge = json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}});
    assert_eq!(value(&w, new.unwrap(), charge), 2);
}

/// REQ-DSL-003. CR 608.2h. The power of the creatures that died this turn, as they last were.
#[test]
fn req_dsl_003_power_of_what_died() {
    let (mut w, source) = main_phase();
    let all = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    for id in all {
        let ctx = named(id)(source);
        run_as(&mut w, &ctx, json!({"op":"DESTROY","objects":it()}));
    }
    let sum = json!({"HISTORY":{"ZONE_CHANGES_THIS_TURN":{"from":"BATTLEFIELD","to":"GRAVEYARD",
        "where":{"pred":"IS_CREATURE"},"per":"POWER"}}});
    run(&mut w, source, gain(sum));
    assert_eq!(life(&w, P1), 24);
    let entered = json!({"HISTORY":{"PERMANENTS_ENTERED_THIS_TURN":{"per":"POWER"}}});
    assert!(serde_json::from_value::<Instruction>(gain(entered)).is_err());
}

/// REQ-DSL-010. CR 614.1a, 728.1. Life gained rather than lost from rad counters.
#[test]
fn req_dsl_010_radiation_gives_life() {
    let gains = rule(
        json!({"type":"RULE","kind":"LIFE_RULE","action":"RADIATION_GIVES_LIFE",
        "players":me()}),
    );
    accept("Enchantment", std::slice::from_ref(&gains), &[]);
    let after = |law: Option<Value>| {
        let (mut w, source) = main_phase();
        let rad = json!({"op":"PUT_COUNTERS","objects":me(),"kind":"rad","count":{"LITERAL":1}});
        run(&mut w, source, rad);
        if let Some(law) = law {
            set(&mut w, source, law);
        }
        crate::effects::resolve_rad_counters(&mut w, &mut ChoiceContext::auto_default(), P1)
            .unwrap();
        life(&w, P1)
    };
    assert_eq!((after(None), after(Some(gains))), (19, 21));
}

/// REQ-DSL-005. CR 603.3d, 603.12. A reflexive trigger can have a random target.
#[test]
fn req_dsl_005_random_target_of_a_reflexive_trigger() {
    let step = |min: u32| {
        json!([{"kind":"TRIGGERED","abilityId":"test.random",
            "trigger":{"mode":"EVENT","event":{"kind":"DRAWN","subject":me()}},
            "effect":[{"op":"REFLEXIVE_TRIGGER","ifActionTaken":[gain(one())],
                "targets":[{"slot":0,"min":min,"max":1,"random":true,"selector":creatures()}],
                "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]}])
    };
    accept("Enchantment", &[step(1)], &[step(0)]);
}

/// REQ-EVENT-001. CR 115.1, 601.2i. How many targets of a spell are of a certain kind.
#[test]
fn req_event_001_number_of_matching_targets() {
    let count = json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT",
        "event":{"kind":"CAST","subject":me(),"filters":{"announcedTarget":{"pred":"IS_CREATURE"}},
            "bind":{"matchingTargets":"$eventAmount"}}},
        "effect":[gain(json!({"MEMORY":"event.amount"}))]}]);
    accept("Enchantment", &[count], &[]);
}
