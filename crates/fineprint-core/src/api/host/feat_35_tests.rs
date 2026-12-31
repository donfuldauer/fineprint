// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Targets compared with an earlier target, events of keyword actions, replaced actions and memory
//! keys about what a player did (REQ-DSL-005, REQ-DSL-006, REQ-DSL-009). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::ChoiceTarget;
use crate::interp::{EvalContext, Referent};
use fineprint_dsl::ability::TargetSlotAST;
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
    let mut def = match serde_json::from_value::<CardDefinitionDSL>(def) {
        Ok(def) => def,
        Err(why) => {
            eprintln!("refused: {why}");
            return true;
        }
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
    if !report.rejected.is_empty() {
        eprintln!("refused: {:?}", report.rejected);
        return true;
    }
    let faults = engine.get_card_support_report().remove(0).faults;
    if !faults.is_empty() {
        eprintln!("refused: {faults:?}");
    }
    !faults.is_empty()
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

fn cost() -> Value {
    json!({"cost":{"cost":"PAY_MANA","mana":"{0}"}})
}

fn exactly(amount: i64) -> Value {
    json!({"LITERAL":amount})
}

/// A permanent of P1 with an ability that triggers on `event`, and how often it has triggered.
fn watch(w: &mut World, event: Value) {
    let watcher = put(w, P1, ZoneKind::Battlefield, "Enchantment");
    let ability = json!([{"kind":"TRIGGERED","abilityId":"test.watch",
        "trigger":{"mode":"EVENT","event":event},"effect":[gain(exactly(1))]}]);
    assert!(!refused("Enchantment", ability.clone()), "{ability}");
    set(w, watcher, ability);
}

fn waiting(w: &World) -> usize {
    w.play.waiting.len()
}

fn replacing(event: &str, affected: Value, with: Value) -> Value {
    json!([{"kind":"REPLACEMENT","abilityId":"test.instead",
        "match":{"event":event,"affected":affected},"replaceWith":with}])
}

fn instead(steps: Value) -> Value {
    json!([{"op":"INSTEAD","instructions":steps}])
}

fn remembered(w: &World, source: ObjectId, key: &str) -> i64 {
    let value = serde_json::from_value(json!({"MEMORY":key})).unwrap();
    crate::interp::eval_value(w, &super::environment::context(P1, source), &value).unwrap()
}

/// `n` new cards in the library of `p`.
fn stock(w: &mut World, p: PlayerId, n: usize) {
    for _ in 0..n {
        put(w, p, ZoneKind::Library, "Creature");
    }
}

fn scry(n: i64) -> Vec<Value> {
    let looked =
        json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":"action.scry.looked"});
    vec![
        json!({"op":"REMEMBER","key":"action.scry.looked","into":"MEMORY","objects":{
            "zones":["LIBRARY"],"pred":"OWNED_BY","player":me(),"count":exactly(n),
            "ordering":{"by":"ZONE_POSITION","direction":"ASC"}}}),
        json!({"op":"LOOK_AT","objects":looked,"player":me()}),
        json!({"op":"PUT_ON_TOP_OR_BOTTOM","objects":looked,"player":me()}),
    ]
}

/// Runs `steps` as the effect of one ability, so that they share what they remember.
fn together(w: &mut World, source: ObjectId, steps: Vec<Value>) {
    run(
        w,
        source,
        json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ","lhs":exactly(1),"rhs":exactly(1)},
            "then":steps}),
    );
}

/// REQ-DSL-005. CR 601.2c. A target that is compared with the target before it.
#[test]
fn req_dsl_005_target_compared_with_the_earlier_one() {
    let (mut w, source) = main_phase();
    let [small, large, foe] =
        [P1, P1, P2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Creature"));
    face(&mut w, large).power = Some(ValueExpressionAST::Literal(5));
    live(&mut w);
    let gear = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    w.permanents
        .attach(gear, crate::permanent::AttachTarget::Permanent(large))
        .unwrap();
    let all = [source, small, large, foe, gear].map(ChoiceTarget::Object);
    let fits = |previous: Value, first: ObjectId, second: ObjectId| {
        let slot: TargetSlotAST = serde_json::from_value(json!({"slot":1,"min":1,"max":1,
            "previous":previous,"selector":{"zones":["BATTLEFIELD"]}}))
        .unwrap();
        assert_eq!(serde_json::to_value(&slot).unwrap()["previous"], previous);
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
    let less = json!({"power":"LT"});
    assert!(fits(less.clone(), large, small) && !fits(less.clone(), small, large));
    assert!(!fits(less, small, foe));
    assert!(fits(json!({"manaValue":"LE"}), small, small));
    let other = json!({"manaValue":"LE","different":true});
    assert!(fits(other.clone(), small, foe) && !fits(other, small, small));
    let shares = json!({"shares":"CARD_TYPE"});
    assert!(fits(shares.clone(), small, foe) && !fits(shares, small, gear));
    let on_it = json!({"attachedTo":true});
    assert!(fits(on_it.clone(), large, gear) && !fits(on_it, small, gear));
    let team = json!({"sameController":true,"different":true});
    assert!(fits(team.clone(), small, large));
    assert!(!fits(team.clone(), small, small) && !fits(team, small, foe));
}

/// REQ-DSL-005. CR 601.2c. A definition with such targets is supported, a malformed one refused.
#[test]
fn req_dsl_005_compared_targets_in_a_definition() {
    let spell = |previous: Value| {
        let creature = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
        json!([{"kind":"SPELL","abilityId":"test.spell","targets":[
            {"slot":0,"min":1,"max":1,"selector":creature},
            {"slot":1,"min":1,"max":1,"previous":previous,"selector":creature}],
            "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":1}}]}])
    };
    for good in [
        json!({"power":"LT"}),
        json!({"toughness":"GE","different":true}),
        json!({"shares":"COLOR","different":true}),
        json!({"attachedTo":true}),
        json!({"sameController":true,"different":true}),
    ] {
        assert!(!refused("Sorcery", spell(good.clone())), "{good}");
    }
    for bad in [
        json!({}),
        json!({"power":"LT","toughness":"LT"}),
        json!({"power":"SMALLER"}),
        json!({"shares":"POWER"}),
        json!({"attachedTo":false}),
        json!({"attachedTo":true,"different":true}),
        json!({"sameController":true}),
        json!({"different":true}),
        json!("ATTACHED_TO"),
    ] {
        assert!(refused("Sorcery", spell(bad.clone())), "{bad}");
    }
}

/// REQ-EVENT-002. CR 603.2. A permanent becomes tapped for the first time in a turn.
#[test]
fn req_event_002_first_tap_of_the_turn() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    watch(
        &mut w,
        json!({"kind":"TAPPED","subject":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
            "filters":{"firstThisTurn":true}}),
    );
    let ctx = named(bear)(source);
    for action in ["TAP", "UNTAP", "TAP"] {
        let step = json!({"op":"TAP_OR_UNTAP","objects":it(),"action":action});
        run_as(&mut w, &ctx, step);
        assert_eq!(waiting(&w), 1, "{action}");
    }
}

/// REQ-EVENT-002. CR 701.57b, 701.62a. Events of discovering and of manifesting dread.
#[test]
fn req_event_002_discover_and_manifest_dread() {
    let (mut w, source) = main_phase();
    stock(&mut w, P1, 3);
    watch(
        &mut w,
        json!({"kind":"DISCOVERED","subject":me(),"bind":{"amount":"$eventAmount"}}),
    );
    watch(
        &mut w,
        json!({"kind":"MANIFESTED_DREAD","subject":me(),"bind":{"cards":"$cards"}}),
    );
    run(&mut w, source, json!({"op":"DISCOVER","n":exactly(0)}));
    assert_eq!(waiting(&w), 1);
    let card = put(&mut w, P1, ZoneKind::Library, "Creature");
    let mut ctx = super::environment::context(P1, source);
    let key = "action.manifestDread.looked";
    ctx.linked.insert(key.into(), vec![Referent::Object(card)]);
    let looked = json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":key});
    let step = json!({"op":"MOVE","objects":looked,"toZone":"GRAVEYARD"});
    run_as(&mut w, &ctx, step);
    assert_eq!(waiting(&w), 2);
    let (last, _) = w.play.waiting.last().unwrap();
    let bound = last.bindings.get("$cards");
    assert!(matches!(bound, Some(crate::triggers::EventField::Objects(ids)) if ids.len() == 1));
}

/// REQ-EVENT-002. CR 701.6a. Whose spell or ability countered a spell.
#[test]
fn req_event_002_who_countered_the_spell() {
    let (mut w, source) = main_phase();
    watch(
        &mut w,
        json!({"kind":"COUNTERED","filters":{"byPlayer":{"pred":"SAME_AS","ref":"CONTROLLER"}}}),
    );
    for (by, expected) in [(P2, 0), (P1, 1)] {
        let spell = put(&mut w, P2, ZoneKind::Stack, "Sorcery");
        w.play.hooks.current = Some(super::environment::context(by, source));
        let batch = crate::events::EventBatch::from_events(vec![GameEvent::ZoneChange {
            object: spell,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause: ZoneChangeCause::CounterSpell,
        }]);
        crate::effects::EffectHost::emit(&mut w, &mut ChoiceContext::auto_default(), batch)
            .unwrap();
        assert_eq!(waiting(&w), expected);
    }
}

/// REQ-EVENT-001. CR 614.6, 701.34a, 701.50a. Something else happens instead of an action.
#[test]
fn req_event_001_proliferate_and_connive_are_replaced() {
    let (mut w, source) = main_phase();
    stock(&mut w, P1, 3);
    let twice = json!([gain(exactly(1)), {"op":"PROLIFERATE"}, {"op":"PROLIFERATE"}]);
    let ability = replacing("PROLIFERATED", me(), instead(twice));
    assert!(!refused("Enchantment", ability.clone()));
    set(&mut w, source, ability);
    watch(&mut w, json!({"kind":"PROLIFERATED","subject":me()}));
    run(&mut w, source, json!({"op":"PROLIFERATE"}));
    assert_eq!((life(&w, P1), waiting(&w)), (21, 2));
    let other = json!({"op":"CONNIVE","objects":{"ref":"BOUND","var":"$replacedObject"}});
    let ability = replacing(
        "CONNIVED",
        json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"CONTROLLED_BY","player":me()}]}),
        instead(json!([gain(exactly(3)), other])),
    );
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    run(
        &mut w,
        source,
        json!({"op":"CONNIVE","objects":{"ref":"SELF"}}),
    );
    assert_eq!(life(&w, P1), 24);
}

/// REQ-EVENT-001. CR 614.1a, 614.6, 701.22a. A scry of more cards, or something else instead.
#[test]
fn req_event_001_scry_is_replaced() {
    let (mut w, source) = main_phase();
    stock(&mut w, P1, 6);
    watch(
        &mut w,
        json!({"kind":"SCRY","subject":me(),"bind":{"amount":"$eventAmount"}}),
    );
    let more = replacing("SCRY", me(), json!([{"op":"MODIFY_EVENT","set":{"add":1}}]));
    assert!(!refused("Enchantment", more.clone()));
    set(&mut w, source, more);
    together(&mut w, source, scry(2));
    assert_eq!(waiting(&w), 1);
    let amount = w.play.waiting[0].0.bindings.get("$eventAmount").cloned();
    let three = crate::triggers::EventField::Value(fineprint_dsl::ability::FilterValue::Int(3));
    assert_eq!(amount, Some(three));
    let ability = replacing(
        "SCRY",
        me(),
        instead(json!([gain(json!({"MEMORY":"event.amount"}))])),
    );
    assert!(!refused("Enchantment", ability.clone()));
    set(&mut w, source, ability);
    together(&mut w, source, scry(2));
    assert_eq!((life(&w, P1), waiting(&w)), (22, 1));
}

/// REQ-EVENT-001. CR 614.1a, 701.17a, 705.1. More cards are milled, and more coins flipped.
#[test]
fn req_event_001_more_cards_milled_and_coins_flipped() {
    let (mut w, source) = main_phase();
    stock(&mut w, P2, 9);
    let change = |event: &str, who: Value, key: &str, n: i64| {
        let mut set = serde_json::Map::new();
        set.insert(key.into(), n.into());
        replacing(event, who, json!([{"op":"MODIFY_EVENT","set":set}]))
    };
    let foes = json!({"ref":"EACH_OPPONENT"});
    let ability = change("MILLED", foes.clone(), "add", 4);
    assert!(!refused("Enchantment", ability.clone()));
    set(&mut w, source, ability);
    let before = w.zones.contents(ZoneId::Graveyard(P2)).len();
    run(
        &mut w,
        source,
        json!({"op":"MILL","player":foes,"count":exactly(1)}),
    );
    assert_eq!(w.zones.contents(ZoneId::Graveyard(P2)).len(), before + 5);
    let ability = change("FLIPPED_COIN", me(), "extraCoins", 1);
    assert!(!refused("Enchantment", ability.clone()));
    set(&mut w, source, ability);
    assert_eq!((w.coins_added(P1), w.coins_added(P2)), (1, 0));
    for bad in [
        change("FLIPPED_COIN", me(), "extraCoins", 0),
        change("MILLED", me(), "add", 0),
        change("SCRY", me(), "multiply", 2),
        change("PROLIFERATED", me(), "add", 1),
        replacing("SCRY", json!({"ref":"SELF"}), instead(json!([]))),
    ] {
        assert!(refused("Enchantment", bad.clone()), "{bad}");
    }
}

/// REQ-DSL-003. CR 608.2i. Counts of what a player did, only in a match that asks for them.
#[test]
fn req_dsl_003_counts_of_deeds() {
    use crate::triggers::{EventField, TriggerEvent};
    use fineprint_dsl::ability::{EventKind, FilterValue};
    let (mut w, source) = main_phase();
    let keys = [
        "controller.spellsCastThisGame",
        "controller.cyclesThisTurn",
        "controller.exploresThisTurn",
        "controller.loyaltyActivationsThisTurn",
        "controller.completedDungeon.test.dungeon",
    ];
    let reads: Vec<_> = keys.iter().map(|key| gain(json!({"MEMORY":key}))).collect();
    set(
        &mut w,
        source,
        json!([{"kind":"TRIGGERED","abilityId":"test.reads","trigger":{"mode":"PHASE_STEP",
            "step":"END","whose":me()},"effect":reads}]),
    );
    let loyalty = EventField::Value(FilterValue::Bool(true));
    let deeds: Vec<_> = [
        EventKind::Cast,
        EventKind::Cycled,
        EventKind::Explore,
        EventKind::Activated,
    ]
    .into_iter()
    .map(|kind| {
        TriggerEvent::new(vec![kind])
            .with_player(P1)
            .with_field("loyalty", loyalty.clone())
    })
    .collect();
    w.count_deeds(&deeds);
    w.record_dungeon(P1, "test.dungeon");
    for key in keys {
        assert_eq!(remembered(&w, source, key), 1, "{key}");
    }
    w.play.chronicle.begin_turn();
    let after = keys.map(|key| remembered(&w, source, key));
    assert_eq!(after, [1, 0, 0, 0, 1]);
}

/// REQ-EVENT-002. CR 603.2, 613.1b. Who controlled a permanent before its controller changed.
#[test]
fn req_event_002_former_controller_of_a_permanent() {
    let (mut w, _) = main_phase();
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    watch(
        &mut w,
        json!({"kind":"CONTROL_CHANGED",
            "filters":{"formerController":{"pred":"SAME_AS","ref":"CONTROLLER"}}}),
    );
    let event =
        crate::triggers::TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::ControlChanged])
            .with_object(Some(bear), Some(bear))
            .with_player(P2);
    for (former, expected) in [(P2, 0), (P1, 1)] {
        w.detect_control(
            std::slice::from_ref(&event),
            BTreeMap::from([(bear, former)]),
        )
        .unwrap();
        assert_eq!(waiting(&w), expected);
    }
}

/// REQ-DSL-014. CR 702.100b, 702.107a. The ability of evolve is known, and so is the keyword that an
/// activated ability comes from.
#[test]
fn req_dsl_014_abilities_of_keywords_are_recognized() {
    use fineprint_dsl::card::AbilityAST;
    let expand = |keyword: &str| {
        let printed = serde_json::from_value(
            json!({"kind":"KEYWORD","abilityId":"test.keyword","keyword":keyword}),
        )
        .unwrap();
        super::combat::ALL_KEYWORDS
            .expand(&printed)
            .unwrap()
            .abilities
    };
    let known = |keyword: &str| {
        expand(keyword)
            .iter()
            .any(|a| matches!(a, AbilityAST::Triggered(t) if crate::keywords::is_evolve(t)))
    };
    assert!(known("EVOLVE") && !known("TRAINING"));
    let (mut w, source) = main_phase();
    watch(
        &mut w,
        json!({"kind":"ACTIVATED","filters":{"keyword":"OUTLAST"}}),
    );
    watch(&mut w, json!({"kind":"EVOLVED","subject":{"ref":"SELF"}}));
    set(
        &mut w,
        source,
        json!([{"kind":"KEYWORD","abilityId":"test.outlast","keyword":"OUTLAST",
            "params":cost()}]),
    );
    let name = w.activated_abilities(source, None)[0]
        .base
        .ability_id
        .clone();
    w.play.activating = w.activation_with_key(source, &name);
    let kind = fineprint_dsl::ability::EventKind::Activated;
    let event = crate::triggers::TriggerEvent::new(vec![kind])
        .with_object(Some(source), Some(source))
        .with_player(P1);
    let event = w.activation_fields(event, P1, source, false);
    w.play.activating = None;
    w.detect_events(&[event]).unwrap();
    assert_eq!(waiting(&w), 1);
}
