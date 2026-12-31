// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spells and abilities that change hands or targets on the stack, payments offered at any time and
//! after dice, choices of a subtype, piles, and counters that leave instead of an untapping
//! (REQ-DSL-010, REQ-CAST-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, Proposal};
use crate::choice::{ChoiceTarget, TargetConstraint, TargetSlot};
use crate::events::{DamageTarget, GameEvent};
use crate::interp::{EvalContext, InterpEnv};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn round_trip(v: &Value) {
    assert_eq!(serde_json::to_value(op(v.clone())).unwrap(), *v);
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

fn hit(w: &mut World, source: ObjectId, target: DamageTarget, amount: i64) {
    let source_controller = w.live_controller(source);
    w.execute_one(GameEvent::Damage {
        source: Some(source),
        source_controller,
        target,
        amount,
        combat: false,
    })
    .unwrap();
}

fn target() -> Value {
    json!({"ref":"TARGET","slot":0})
}

fn spell(steps: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":steps}])
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

/// The abilities of an activated ability with `effect`.
fn does(effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.does","cost":[{"cost":"PAY_MANA","mana":"{0}"}],
        "effect":effect}])
}

fn all_spells() -> Value {
    json!({"zones":["STACK"]})
}

fn my_creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"CONTROLLED_BY","player":me()}]})
}

/// A spell of `p` on the stack.
fn on_stack(w: &mut World, p: PlayerId, card_type: &str) -> ObjectId {
    let held = put(w, p, ZoneKind::Hand, card_type);
    let req = CastRequest {
        caster: p,
        object: held,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spell = w.put_on_stack(&req);
    w.finish_entry(&req, spell, &Proposal::default()).unwrap();
    spell
}

fn controller_on_stack(w: &World, id: ObjectId) -> PlayerId {
    let entry = w.play.stack.iter().find(|e| e.id == id).unwrap();
    entry.controller
}

/// Whether P1 may make an offered payment now.
fn payable(w: &World) -> bool {
    let mut w = w.clone();
    live(&mut w);
    !w.offered_payments(P1).is_empty()
}

/// REQ-DSL-010. CR 110.2, 701.12b. A spell changes its controller, alone or against a permanent.
#[test]
fn req_dsl_010_control_of_spells() {
    let gain = native(
        "native.spell.gain_control",
        json!({"objects":all_spells(),"newTargets":true}),
    );
    let swap = native(
        "native.spell.exchange_control",
        json!({"spell":all_spells(),"permanent":{"ref":"SELF"}}),
    );
    round_trip(&gain);
    let (mut w, source) = main_phase();
    let spell = on_stack(&mut w, P2, "Creature");
    let mut taken = w.clone();
    run(&mut taken, source, gain);
    assert_eq!(controller_on_stack(&taken, spell), P1);
    run(&mut w, source, swap.clone());
    assert_eq!(controller_on_stack(&w, spell), P1);
    assert_eq!(w.live_controller(source), Some(P2));
    // P1 controls the spell already and P2 the permanent: they go back.
    run(&mut w, source, swap);
    assert_eq!(controller_on_stack(&w, spell), P2);
    assert_eq!(w.live_controller(source), Some(P1));
}

/// REQ-DSL-010. CR 400.7. A permanent spell gains an ability.
#[test]
fn req_dsl_010_ability_for_a_spell() {
    let give = native(
        "native.spell.give_ability",
        json!({"objects":all_spells(),"ability":{"kind":"KEYWORD",
            "abilityId":"test.flying","keyword":"FLYING"}}),
    );
    let (mut w, source) = main_phase();
    let spell = on_stack(&mut w, P1, "Creature");
    run(&mut w, source, give);
    live(&mut w);
    let view = InterpEnv::object(&w, spell).unwrap();
    assert_eq!(view.characteristics.abilities.len(), 1);
}

/// REQ-DSL-010. CR 701.21a. Different permanents are sacrificed for the descriptions.
#[test]
fn req_dsl_010_sacrifice_one_of_each() {
    let each = native(
        "native.action.sacrifice_each",
        json!({"players":{"players":"ALL_PLAYERS"},
            "each":[{"pred":"IS_CREATURE"},{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}]}),
    );
    let (mut w, source) = main_phase();
    let both = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    face(&mut w, both).card_types.push("Artifact".into());
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let rock = put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
    live(&mut w);
    run(&mut w, source, each);
    let left = [both, bear, rock]
        .into_iter()
        .filter(|id| w.permanents.get(*id).is_some());
    assert_eq!(left.count(), 1);
}

/// REQ-DSL-010. CR 700.3. One of two piles of each player is sacrificed.
#[test]
fn req_dsl_010_chosen_pile() {
    let piles = native(
        "native.zone.chosen_pile",
        json!({"players":{"ref":"EACH_OPPONENT"},
            "objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}),
    );
    assert!(!refused("Sorcery", spell(json!([piles.clone()]))));
    let (mut w, source) = main_phase();
    put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    run(&mut w, source, piles);
    assert!(w.permanents.get(source).is_some());
}

/// REQ-DSL-010. CR 205.3. The chosen subtype stands in the instructions.
#[test]
fn req_dsl_010_subtype_in_instructions() {
    let word = |of: &str| {
        native(
            "native.choice.word",
            json!({"var":"$type","of":of,"body":[gain(json!({"LITERAL":2}))]}),
        )
    };
    let basic = native(
        "native.choice.word",
        json!({"var":"$type","of":"Land","basic":true,"body":[gain(json!({"COUNT":{
            "zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"$type"}}}))]}),
    );
    round_trip(&word("Luminary"));
    let (mut w, source) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    let types = ["Plains", "Island", "Swamp", "Mountain", "Forest"];
    face(&mut w, land).subtypes = types.map(str::to_owned).into();
    live(&mut w);
    let before = life(&w, P1);
    run(&mut w, source, basic);
    assert_eq!(life(&w, P1), before + 1);
}

/// REQ-DSL-010. CR 119.3. The controller of the last source of damage this turn.
#[test]
fn req_dsl_010_last_source_of_damage() {
    let answer = native(
        "native.damage.last_source",
        json!({"matches":{"pred":"IS_CREATURE"},"var":"$dealer","body":[
            {"op":"LOSE_LIFE","player":{"ref":"BOUND","var":"$dealer"},"amount":{"LITERAL":3}}]}),
    );
    let (mut w, source) = main_phase();
    let theirs = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let before = life(&w, P2);
    run(&mut w, source, answer.clone());
    assert_eq!(life(&w, P2), before);
    hit(&mut w, theirs, DamageTarget::Player(P1), 1);
    run(&mut w, source, answer);
    assert_eq!(life(&w, P2), before - 3);
}

/// REQ-DSL-010. CR 509.1g. Nothing was blocked, so nothing is destroyed.
#[test]
fn req_dsl_010_blocked_creatures_are_destroyed() {
    let wrath = native(
        "native.combat.destroy_blocked",
        json!({"blockers":{"ref":"SELF"},"noRegeneration":true,"returnFor":{"pred":"IS_CREATURE"}}),
    );
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    run(&mut w, source, wrath);
    assert!(w.permanents.get(bear).is_some());
}

/// REQ-DSL-010. CR 608.2h. Keywords go from some creatures to others.
#[test]
fn req_dsl_010_shared_keywords() {
    let share = native(
        "native.ability.share",
        json!({"from":{"ref":"SELF"},"to":my_creatures(),"keywords":["FLYING","TRAMPLE"],
            "duration":{"kind":"UNTIL_END_OF_TURN"}}),
    );
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(
        &mut w,
        source,
        json!([{"kind":"KEYWORD","abilityId":"test.flying","keyword":"FLYING"}]),
    );
    run(&mut w, source, share);
    live(&mut w);
    assert_eq!(
        InterpEnv::object(&w, bear)
            .unwrap()
            .characteristics
            .abilities
            .len(),
        1
    );
}

/// REQ-DSL-010. CR 116.2. A payment that a rule offers, once each turn for each name.
#[test]
fn req_dsl_010_offered_payment() {
    let offer = rule(
        json!({"type":"RULE","kind":"ZONE_RULE","action":"MAY_PAY","name":"rest",
        "players":{"players":"ALL_PLAYERS"},"costs":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]}),
    );
    assert!(!refused("Artifact", offer.clone()));
    let (mut w, source) = main_phase();
    assert!(!payable(&w));
    set(&mut w, source, offer);
    assert!(payable(&w));
    let (id, _) = w.offered_payments(P1).remove(0);
    let paid = super::specials::Offer {
        name: "rest".into(),
        delayed: None,
        source: id,
        then: None,
    };
    w.payment_made(&mut ChoiceContext::auto_default(), P1, &paid)
        .unwrap();
    assert!(!payable(&w));
    assert_eq!(w.offered_payments(P2).len(), 1);
}

/// REQ-DSL-010. CR 603.7. A delayed trigger that a payment ends.
#[test]
fn req_dsl_010_trigger_unless_paid() {
    let delay = native(
        "native.trigger.unless_paid",
        json!({"player":me(),"costs":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}],
            "trigger":{"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":me()},
                "effect":[gain(json!({"LITERAL":1}))]}}),
    );
    let (mut w, source) = main_phase();
    run(&mut w, source, delay);
    live(&mut w);
    let (_, route) = w.offered_payments(P1).remove(0);
    let offer = route.offer.unwrap();
    let id = offer.delayed.unwrap();
    assert!(w.play.hooks.flow.delayed.holds(id));
    w.payment_made(&mut ChoiceContext::auto_default(), P1, &offer)
        .unwrap();
    assert!(!w.play.hooks.flow.delayed.holds(id));
    assert!(!payable(&w));
}

/// REQ-DSL-010. CR 706.3. Offers after dice.
#[test]
fn req_dsl_010_offers_after_dice() {
    for action in ["REROLL_DICE", "CHANGE_ROLL"] {
        let offer = rule(json!({"type":"RULE","kind":"ZONE_RULE","action":action,
            "players":me(),"costs":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]}));
        assert!(!refused("Artifact", offer), "{action}");
    }
}

/// REQ-CAST-001. CR 601.2c. A target slot that has to include one of some objects.
#[test]
fn req_cast_001_target_that_a_rule_requires() {
    let demand = rule(
        json!({"type":"RULE","kind":"TARGETING_RULE","effect":"REQUIRE",
        "objects":{"ref":"SELF"},"players":{"ref":"EACH_OPPONENT"}}),
    );
    assert!(!refused("Creature", demand));
    let [a, b, c] = [1, 2, 3].map(|n| ChoiceTarget::Object(ObjectId::new(n)));
    let slot = TargetSlot {
        distinct_groups: false,
        constraint: Some(TargetConstraint::Includes([c].into())),
        previous: None,
        groups: vec![],
        min: 1,
        max: 2,
        legal: vec![a, b, c],
        current: vec![],
    };
    assert!(slot.compatible(&[a, c]));
    assert!(!slot.compatible(&[a, b]));
}

/// REQ-DSL-010. CR 602.5. An ability that only the player who gave it may activate.
#[test]
fn req_dsl_010_activators_granter() {
    let ability = json!({"kind":"ACTIVATED","abilityId":"test.given","activators":"GRANTER",
        "cost":[{"cost":"PAY_MANA","mana":"{0}"}],"effect":[gain(json!({"LITERAL":1}))]});
    let give = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[
        {"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
            "modification":{"op":"ADD_ABILITY","ability":ability}}]});
    round_trip(&give);
    let (mut w, source) = main_phase();
    run(&mut w, source, give);
    live(&mut w);
    let offered = |w: &World| {
        (w.priority_actions(P1).iter()).any(|a| matches!(a, ChoiceResponse::Activate { .. }))
    };
    assert!(offered(&w));
    run(
        &mut w,
        source,
        json!({"op":"GAIN_CONTROL","objects":{"ref":"SELF"},
        "duration":{"kind":"PERMANENT"},"player":{"ref":"EACH_OPPONENT"}}),
    );
    live(&mut w);
    assert!(!offered(&w));
}

/// REQ-TURN-001. CR 502.3, 614.1a. Counters leave a permanent instead of its untapping.
#[test]
fn req_turn_001_counters_instead_of_untapping() {
    let calm = rule(
        json!({"type":"RULE","kind":"UNTAP_RULE","insteadRemoveCounters":"gust",
        "objects":{"zones":["BATTLEFIELD"]}}),
    );
    assert!(!refused("Enchantment", calm.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, calm);
    w.execute_one(GameEvent::Tap { object: source }).unwrap();
    w.execute_one(GameEvent::AddCounters {
        target: crate::events::CounterTarget::Object(source),
        kind: "gust".into(),
        amount: 2,
    })
    .unwrap();
    for tapped in [true, false] {
        w.untap(P1, &[source], &mut ChoiceContext::auto_default())
            .unwrap();
        assert_eq!(w.permanents.get(source).unwrap().status().tapped, tapped);
    }
}

/// REQ-DSL-003. CR 201.2. A card in a graveyard counts as one with another name.
#[test]
fn req_dsl_003_counts_as_named() {
    let law = json!([{"kind":"STATIC","abilityId":"test.alias","functionsIn":["GRAVEYARD"],
        "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"COUNTS_AS_NAMED",
            "name":"Synthetic Spark"}]}]);
    assert!(!refused("Sorcery", law.clone()));
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Sorcery");
    face(&mut w, card).name = "Synthetic Ember".into();
    set(&mut w, card, law);
    let spell = on_stack(&mut w, P1, "Sorcery");
    assert!(!w.counts_as_named(spell, card, "Synthetic Spark"));
    face(&mut w, spell).name = "Synthetic Spark".into();
    live(&mut w);
    assert!(w.counts_as_named(spell, card, "Synthetic Spark"));
    assert!(!w.counts_as_named(source, card, "Synthetic Spark"));
}

/// REQ-CAST-001. CR 608.2b, 115.1. Marks of abilities, chance as the chooser of targets, a number
/// of targets that an earlier target gives, and beholding several of one creature type.
#[test]
fn req_cast_001_shapes_of_abilities() {
    let any = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let slot = |slot: u32, more: Value| {
        let mut out = json!({"slot":slot,"min":1,"max":1,"selector":any.clone()});
        for (key, value) in more.as_object().unwrap() {
            out[key] = value.clone();
        }
        out
    };
    let damage = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":target(),
        "amount":{"LITERAL":2}});
    let mut random = does(json!([damage.clone()]));
    random[0]["targets"] = json!([slot(0, json!({"random":true}))]);
    assert!(!refused("Creature", random));
    for id in [
        "native.ability.resolves_anyway",
        "native.ability.uncopyable",
    ] {
        let mut marked = does(json!([native(id, json!({})), damage]));
        marked[0]["targets"] = json!([slot(0, json!({}))]);
        assert!(!refused("Creature", marked), "{id}");
    }
    let cost: Result<CostAST, _> = serde_json::from_value(json!({"cost":"BEHOLD",
        "exile":false,"selector":{"zones":["HAND","BATTLEFIELD"],"pred":"IS_CREATURE"},
        "count":{"LITERAL":2},"group":"SHARED_CREATURE_TYPE"}));
    assert!(cost.is_ok(), "{cost:?}");
}

/// REQ-DSL-010. CR 115.1. A target drawn again at random.
#[test]
fn req_dsl_010_random_targets() {
    let again = native(
        "native.spell.random_targets",
        json!({"objects":all_spells(),"avoid":me(),"withCopy":false}),
    );
    round_trip(&again);
    let (mut w, source) = main_phase();
    let spell = on_stack(&mut w, P1, "Sorcery");
    run(&mut w, source, again);
    assert_eq!(controller_on_stack(&w, spell), P1);
}

/// REQ-ING-008. Shapes that a match can't carry out are refused.
#[test]
fn req_ing_008_malformed_shapes() {
    for (id, params) in [
        (
            "native.spell.gain_control",
            json!({"objects":all_spells(),"extra":1}),
        ),
        (
            "native.spell.exchange_control",
            json!({"spell":all_spells()}),
        ),
        ("native.spell.give_ability", json!({"objects":all_spells()})),
        ("native.ability.uncopyable", json!({"extra":1})),
        ("native.ability.resolves_anyway", json!({"extra":1})),
        (
            "native.action.sacrifice_each",
            json!({"players":me(),"each":[]}),
        ),
        (
            "native.choice.word",
            json!({"var":"type","of":"Land","body":[]}),
        ),
        ("native.damage.last_source", json!({"var":"$a","body":[]})),
        (
            "native.trigger.unless_paid",
            json!({"player":me(),"costs":[],"trigger":{}}),
        ),
    ] {
        assert!(
            refused("Sorcery", spell(json!([native(id, params)]))),
            "{id}"
        );
    }
    let life = json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]);
    for law in [
        json!({"kind":"ZONE_RULE","action":"MAY_PAY","players":me(),"costs":life}),
        json!({"kind":"ZONE_RULE","action":"MAY_PAY","name":"a b","players":me(),"costs":life}),
        json!({"kind":"ZONE_RULE","action":"REROLL_DICE","players":me(),"costs":[]}),
        json!({"kind":"ZONE_RULE","action":"CHANGE_ROLL","name":"x","players":me(),"costs":life}),
        json!({"kind":"ZONE_RULE","action":"COUNTS_AS_NAMED"}),
        json!({"kind":"UNTAP_RULE","insteadRemoveCounters":1,"objects":{"ref":"SELF"}}),
        json!({"kind":"UNTAP_RULE","insteadRemoveCounters":"gust"}),
        json!({"kind":"TARGETING_RULE","effect":"REQUIRE","objects":{"ref":"SELF"}}),
    ] {
        let mut law = law;
        law["type"] = "RULE".into();
        assert!(refused("Artifact", rule(law.clone())), "{law}");
    }
}
