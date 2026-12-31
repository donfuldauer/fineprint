// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Own sizes, former hosts, plotting, tokens that enter blocking, sacrificed cards, groups of
//! abilities, clashes and lands that enter tapped (REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceSession, Status};
use crate::interp::{EvalContext, InterpEnv, Referent};
use crate::permanent::{AttachTarget, AttackState, AttackTarget};
use crate::resolve::{EntryKind, StackEntry};
use crate::triggers::EventField;
use fineprint_dsl::ability::FilterValue;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

/// The step is written as it was read.
fn round_trip(v: &Value) {
    assert_eq!(serde_json::to_value(op(v.clone())).unwrap(), *v);
}

fn unreadable(v: Value) {
    assert!(
        serde_json::from_value::<Instruction>(v.clone()).is_err(),
        "{v}"
    );
}

/// The definition with `ability` is refused, when it is read or when it is registered.
fn refused(ability: Value) -> bool {
    let mut def = serde_json::to_value(defs().remove(0)).unwrap();
    def["cardDefId"] = json!("test.refused");
    def["faces"][0]["abilities"] = json!([ability]);
    let Ok(def) = serde_json::from_value::<CardDefinitionDSL>(def) else {
        return true;
    };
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

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    face(w, id).abilities = serde_json::from_value(abilities).unwrap();
    live(w);
}

fn live(w: &mut World) {
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

/// A world in the first main phase of P1's turn, and P1's permanent.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(3, 1);
    w.game
        .stamp_object(source, crate::layers::StampReason::EntersZone)
        .unwrap();
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    live(&mut w);
    (w, source)
}

/// A new 2/2 creature card without abilities.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    let f = &mut def.faces[0];
    f.card_types = vec!["Creature".into()];
    f.subtypes = vec![];
    f.abilities = vec![];
    f.power = Some(ValueExpressionAST::Literal(2));
    f.toughness = Some(ValueExpressionAST::Literal(2));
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

/// A triggered ability on `event` that gains 1 life.
fn watcher(event: Value, zone: &str) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.watch","functionsIn":[zone],
        "trigger":{"mode":"EVENT","event":event},
        "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}])
}

fn bound<'a>(w: &'a World, var: &str) -> Vec<&'a EventField> {
    let waiting = w.play.waiting.iter();
    waiting.filter_map(|(t, _)| t.bindings.get(var)).collect()
}

/// REQ-DSL-005. CR 208.1. A creature's power is compared with its own toughness.
#[test]
fn req_dsl_005_power_against_own_toughness() {
    let own = |attr: &str| json!({"ATTR":{"ref":"AFFECTED","attr":attr}});
    let (mut w, source) = main_phase();
    let [even, strong] = [(); 2].map(|()| put(&mut w, P2, ZoneKind::Battlefield));
    face(&mut w, strong).power = Some(ValueExpressionAST::Literal(4));
    live(&mut w);
    let left = |pred: &str, cmp: &str, attr: &str| {
        let mut w = w.clone();
        run(
            &mut w,
            source,
            json!({"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}},
                {"pred":pred,"cmp":cmp,"value":own(attr)}]}}),
        );
        [even, strong].map(|id| w.permanents.get(id).is_some())
    };
    assert_eq!(left("POWER", "EQ", "TOUGHNESS"), [false, true]);
    assert_eq!(left("POWER", "GT", "TOUGHNESS"), [true, false]);
    assert_eq!(left("TOUGHNESS", "LT", "POWER"), [true, false]);
    // Outside such a comparison there is no tested object.
    assert!(refused(
        json!({"kind":"ACTIVATED","abilityId":"test.own","cost":[{"cost":"TAP_SOURCE"}],
            "effect":[{"op":"GAIN_LIFE","player":me(),"amount":own("POWER")}]})
    ));
}

/// REQ-EVENT-002. CR 701.3. An attachment that becomes unattached names its former host.
#[test]
fn req_event_002_unattached_event_has_the_former_host() {
    let (mut w, gear) = main_phase();
    let f = face(&mut w, gear);
    f.card_types = vec!["Artifact".into()];
    f.subtypes = vec!["Equipment".into()];
    (f.power, f.toughness) = (None, None);
    let [old, new] = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Battlefield));
    let event = json!({"kind":"UNATTACHED","subject":{"ref":"SELF"},"bind":{"host":"$host"}});
    set(&mut w, gear, watcher(event, "BATTLEFIELD"));
    w.permanents
        .attach(gear, AttachTarget::Permanent(old))
        .unwrap();
    live(&mut w);
    let mut ctx = super::environment::context(P1, gear);
    ctx.bindings
        .insert("$new".into(), vec![Referent::Object(new)]);
    run_as(
        &mut w,
        &ctx,
        json!({"op":"ATTACH","objects":{"ref":"SELF"},"to":{"ref":"BOUND","var":"$new"}}),
    );
    assert_eq!(
        w.permanents.attached_to(gear),
        Some(AttachTarget::Permanent(new))
    );
    assert_eq!(bound(&w, "$host"), [&EventField::Object(old)]);
    ctx.bindings
        .insert("$host".into(), vec![Referent::Object(old)]);
    run_as(
        &mut w,
        &ctx,
        json!({"op":"DESTROY","objects":{"ref":"BOUND","var":"$host"}}),
    );
    assert!(w.permanents.get(old).is_none() && w.permanents.get(new).is_some());
}

/// REQ-CAST-001, REQ-EVENT-002. CR 702.170. An effect plots an exiled card: that is an event, and
/// its owner can cast it on a later turn.
#[test]
fn req_cast_001_effect_plots_an_exiled_card() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Exile);
    let event = json!({"kind":"PLOTTED","subject":{"ref":"SELF"}});
    set(&mut w, card, watcher(event, "EXILE"));
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$card".into(), vec![Referent::Object(card)]);
    let plot = json!({"op":"NATIVE_EFFECT","id":"native.action.plot","version":1,
        "params":{"objects":{"ref":"BOUND","var":"$card"}}});
    run_as(&mut w, &ctx, plot.clone());
    run_as(&mut w, &ctx, plot);
    assert_eq!(
        w.play.exiled.get(&card),
        Some(&(P1, w.turn_number(), "PLOT".to_owned()))
    );
    assert_eq!(w.play.waiting.len(), 1);
    w.play.waiting.clear();
    let offered = |w: &World| {
        w.priority_actions(P1)
            .iter()
            .any(|a| matches!(a, ChoiceResponse::InitiateCast { object, .. } if *object == card))
    };
    assert!(!offered(&w));
    w.game.set_turn_number(3);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    live(&mut w);
    assert!(offered(&w));
}

/// REQ-TURN-002. CR 506.3, 509.1h, 509.4. A token enters blocking an attacker, which is blocked.
#[test]
fn req_turn_002_token_enters_blocking() {
    let step = |modifiers: Value| {
        json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},"controller":me(),
            "inline":{"cardTypes":["Creature"],"power":1,"toughness":1},"modifiers":modifiers})
    };
    let (mut w, _) = main_phase();
    let attacker = put(&mut w, P1, ZoneKind::Battlefield);
    let source = put(&mut w, P2, ZoneKind::Battlefield);
    let event = json!({"kind":"BECOMES_BLOCKED","subject":{"ref":"SELF"},"bind":{"by":"$by"}});
    set(&mut w, attacker, watcher(event, "BATTLEFIELD"));
    w.begin_phase(Phase::Combat).unwrap();
    w.begin_step(Step::DeclareBlockers).unwrap();
    let attack = AttackState::Attacking(Some(AttackTarget::Player(P2)));
    w.permanents.set_attack(attacker, attack).unwrap();
    w.permanents.set_blocked(attacker, false).unwrap();
    w.play.waiting.clear();
    for (player, blocks) in [(P1, 0), (P2, 1)] {
        let mut w = w.clone();
        let mut ctx = super::environment::context(player, source);
        ctx.bindings
            .insert("$foe".into(), vec![Referent::Object(attacker)]);
        let before = w.permanents.ids();
        let blocking = json!({"blocking":{"ref":"BOUND","var":"$foe"}});
        run_as(&mut w, &ctx, step(blocking));
        let after = w.permanents.ids();
        let token = after.into_iter().find(|id| !before.contains(id)).unwrap();
        assert_eq!(w.permanents.blocker_count(attacker), blocks);
        assert_eq!(w.permanents.blocked(attacker), blocks == 1);
        let by = EventField::Object(token);
        assert_eq!(bound(&w, "$by"), vec![&by; usize::from(blocks == 1)]);
    }
    for bad in [
        json!({"blocking":true}),
        json!({"attacking":true,"blocking":{"ref":"BOUND","var":"$foe"}}),
    ] {
        assert!(refused(
            json!({"kind":"ACTIVATED","abilityId":"test.block","cost":[{"cost":"TAP_SOURCE"}],
                "effect":[step(bad)]})
        ));
    }
}

/// REQ-CAST-001. CR 400.7, 608.2h. An effect moves the card that was sacrificed for its cost.
#[test]
fn req_cast_001_card_sacrificed_as_a_cost() {
    let (mut w, source) = main_phase();
    let f = face(&mut w, source);
    f.card_types = vec!["Artifact".into()];
    f.subtypes = vec![];
    (f.power, f.toughness) = (None, None);
    let victim = put(&mut w, P1, ZoneKind::Battlefield);
    let card = w.zones.object(victim).unwrap().card;
    set(
        &mut w,
        source,
        json!([{"kind":"ACTIVATED","abilityId":"test.feed",
            "cost":[{"cost":"SACRIFICE","count":{"LITERAL":1},
                "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}],
            "effect":[{"op":"MOVE","objects":{"ref":"BOUND","var":"$costSacrificed"},
                "toZone":"HAND"}]}]),
    );
    let action = ChoiceResponse::Activate {
        object: source,
        ability_id: "test.feed".into(),
    };
    let act = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.try_take_action(P1, &action, c).map(|_| ())
    };
    let mut session = ChoiceSession::start(w, act).unwrap();
    while let Some(q) = session.pending().cloned() {
        session.submit(q.request_id, q.default_on_timeout).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished");
    };
    let mut w = state.clone();
    let holds = |w: &World, zone| {
        let ids = w.zones.contents(zone);
        ids.iter()
            .any(|&id| w.zones.object(id).unwrap().card == card)
    };
    assert_eq!(w.play.stack.len(), 1);
    assert!(holds(&w, ZoneId::Graveyard(P1)));
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    assert!(holds(&w, ZoneId::Hand(P1)) && !holds(&w, ZoneId::Graveyard(P1)));
}

/// REQ-DSL-010. CR 122.1. One more counter of each kind that the object has.
#[test]
fn req_dsl_010_one_more_counter_of_each_kind() {
    let (mut w, source) = main_phase();
    for (kind, n) in [("slime", 3), ("charge", 1)] {
        run(
            &mut w,
            source,
            json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,
                "count":{"LITERAL":n}}),
        );
    }
    let step = json!({"op":"COPY_COUNTERS","objects":{"ref":"SELF"},"each":1});
    round_trip(&step);
    run(&mut w, source, step.clone());
    let held = ["slime", "charge", "time"].map(|k| w.events.markers().counter(source, k));
    assert_eq!(held, [4, 2, 0]);
    let mut none = step;
    none["each"] = json!(0);
    unreadable(none);
}

/// REQ-DSL-010. CR 113.9, 701.6. A group of abilities on the stack is countered, chosen by their
/// controller.
#[test]
fn req_dsl_010_counter_the_abilities_of_a_player() {
    let (mut w, source) = main_phase();
    let foe = put(&mut w, P2, ZoneKind::Battlefield);
    for (id, controller, source) in [(901, P2, foe), (902, P1, source), (903, P2, foe)] {
        w.play.stack.push(StackEntry {
            id: ObjectId::new(id),
            controller,
            owner: controller,
            source: Some(source),
            kind: EntryKind::Activated,
            has_intervening_if: false,
            instructions: vec![],
            targets: vec![],
        });
    }
    let step = |abilities: Value, test: Value| {
        let mut objects = test;
        objects["zones"] = json!(["STACK"]);
        json!({"op":"COUNTER_SPELL","abilities":abilities,"objects":objects})
    };
    let foes = json!({"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}});
    for abilities in [json!(true), json!("ONLY")] {
        let mut w = w.clone();
        round_trip(&step(abilities.clone(), foes.clone()));
        run(&mut w, source, step(abilities, foes.clone()));
        let left: Vec<u64> = w.play.stack.iter().map(|e| e.id.get()).collect();
        assert_eq!(left, [902]);
    }
    unreadable(step(json!("SOME"), foes));
    unreadable(step(json!(true), json!({"pred":"IS_CREATURE"})));
}

/// REQ-EVENT-002. CR 701.30. Each player who clashes, and whether that player won.
#[test]
fn req_event_002_clash_and_its_winner() {
    let (mut w, source) = main_phase();
    let top = w.library(P1)[0];
    face(&mut w, top).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{9}").ok();
    let clash = json!({"op":"NATIVE_EFFECT","id":"native.action.clash","version":1,"params":{}});
    for (player, won, expected) in [
        ("CONTROLLER", None, vec![true]),
        ("CONTROLLER", Some(true), vec![true]),
        ("CONTROLLER", Some(false), vec![]),
        ("EACH_OPPONENT", None, vec![false]),
    ] {
        let mut w = w.clone();
        let mut event = json!({"kind":"CLASHED","subject":{"ref":player},"bind":{"won":"$won"}});
        if let Some(won) = won {
            event["filters"] = json!({"won":won});
        }
        set(&mut w, source, watcher(event, "BATTLEFIELD"));
        run(&mut w, source, clash.clone());
        let expected: Vec<EventField> = expected
            .into_iter()
            .map(|b| EventField::Value(FilterValue::Bool(b)))
            .collect();
        assert_eq!(bound(&w, "$won"), expected.iter().collect::<Vec<_>>());
    }
}

/// REQ-LAYER-003. CR 611.3a. A static ability applies after a number of spells of one sort.
#[test]
fn req_layer_003_condition_on_the_spells_cast_this_turn() {
    let (mut w, source) = main_phase();
    let [creature, other] = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Hand));
    face(&mut w, other).card_types = vec!["Instant".into()];
    live(&mut w);
    let count = json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":me(),
        "where":{"op":"NOT","condition":{"pred":"IS_CREATURE"}}}}});
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.boost",
            "condition":{"pred":"COMPARE","cmp":"GE","lhs":count,"rhs":{"LITERAL":1}},
            "effects":[{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":3,"toughness":3}}]}]),
    );
    let power = |w: &World| w.object(source).unwrap().power.unwrap();
    let base = power(&w);
    for (spell, more) in [(creature, 0), (other, 3)] {
        let view = w.object(spell).unwrap();
        w.play.cast.push((P1, view));
        w.events.history_mut().record_spell_cast(1, P1);
        live(&mut w);
        assert_eq!(power(&w), base + more);
    }
}

/// REQ-DSL-015. CR 305.2, 614.1. Lands of one player enter tapped this turn, and that player may
/// play a computed number of additional lands.
#[test]
fn req_dsl_015_lands_enter_tapped_this_turn() {
    let (mut w, source) = main_phase();
    let rule = json!({"type":"RULE","kind":"ZONE_RULE","action":"ENTER_TAPPED",
        "objects":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"IS_LAND"},{"pred":"CONTROLLED_BY","player":me()}]}});
    let cards = [
        (P1, "Land", true),
        (P1, "Artifact", false),
        (P2, "Land", false),
    ]
    .map(|(p, kind, tapped)| {
        let id = put(&mut w, p, ZoneKind::Exile);
        let f = face(&mut w, id);
        f.card_types = vec![kind.into()];
        (f.power, f.toughness) = (None, None);
        (id, tapped)
    });
    live(&mut w);
    let effect = |rule: &Value| {
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[rule]})
    };
    run(&mut w, source, effect(&rule));
    for (id, tapped) in cards {
        let before = w.permanents.ids();
        let mut ctx = super::environment::context(P1, source);
        ctx.bindings
            .insert("$card".into(), vec![Referent::Object(id)]);
        run_as(
            &mut w,
            &ctx,
            json!({"op":"MOVE","objects":{"ref":"BOUND","var":"$card"},"toZone":"BATTLEFIELD",
                "underControlOf":{"ref":"OWNER_OF","of":{"ref":"BOUND","var":"$card"}}}),
        );
        let after = w.permanents.ids();
        let new = after.into_iter().find(|id| !before.contains(id)).unwrap();
        assert_eq!(w.permanents.get(new).unwrap().status().tapped, tapped);
    }
    let more = json!({"type":"RULE","kind":"ADDITIONAL_LAND_PLAY",
        "count":{"MATH":{"op":"ADD","lhs":{"LITERAL":1},"rhs":{"LITERAL":1}}}});
    run(&mut w, source, effect(&more));
    assert_eq!(w.live_rules().unwrap().land_plays_allowed(P1), 3);
    let mut wide = rule.clone();
    wide["tapped"] = json!(true);
    let active = |rule: &Value| {
        json!({"kind":"ACTIVATED","abilityId":"test.tapped","cost":[{"cost":"TAP_SOURCE"}],
            "effect":[effect(rule)]})
    };
    assert!(!refused(active(&rule)));
    assert!(refused(active(&wide)));
    assert!(refused(
        json!({"kind":"STATIC","abilityId":"test.tapped","effects":[rule]})
    ));
}

/// REQ-DSL-005. CR 205.3m. Creature types are counted without the subtypes of other card types.
#[test]
fn req_dsl_005_number_of_creature_types() {
    let (mut w, source) = main_phase();
    let gear = put(&mut w, P2, ZoneKind::Battlefield);
    let bear = put(&mut w, P2, ZoneKind::Battlefield);
    let f = face(&mut w, gear);
    f.card_types = vec!["Artifact".into(), "Creature".into()];
    f.subtypes = vec!["Equipment".into(), "Bear".into()];
    face(&mut w, bear).subtypes = vec!["Bear".into(), "Elf".into()];
    live(&mut w);
    for (attr, n) in [("CREATURE_TYPE", 2), ("SUBTYPE", 3)] {
        let mut w = w.clone();
        run(
            &mut w,
            source,
            json!({"op":"GAIN_LIFE","player":me(),"amount":{"DISTINCT":{"attr":attr,
                "selector":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY",
                    "player":{"ref":"EACH_OPPONENT"}}}}}),
        );
        assert_eq!(life(&w, P1), 20 + n);
    }
}
