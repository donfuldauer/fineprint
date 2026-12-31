// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Objects, tokens and copies: names, land types and abilities given to cards in exile, entries as
//! something else, foretelling by an effect, and numbers and objects that are gone (REQ-DSL-010,
//! REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, Proposal};
use crate::choice::{ChoiceResponse, ChoiceTarget};
use crate::interp::{EvalContext, InterpEnv, Referent};
use fineprint_dsl::ability::TargetSlotAST;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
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

fn lasting(effect: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[effect]})
}

fn given(ability: Value) -> Value {
    lasting(json!({"type":"CHAR","layer":"6","affected":it(),
        "modification":{"op":"ADD_ABILITY","ability":ability}}))
}

fn activated(functions_in: &str) -> Value {
    json!({"kind":"ACTIVATED","abilityId":"test.act","functionsIn":[functions_in],
        "cost":[{"cost":"PAY_MANA","mana":"{0}"}],"effect":[gain(json!({"LITERAL":1}))]})
}

/// Whether P1 can activate an ability of `id`.
fn active(w: &World, id: ObjectId) -> bool {
    w.priority_actions(P1)
        .iter()
        .any(|a| matches!(a, ChoiceResponse::Activate { object, .. } if *object == id))
}

fn castable(w: &World, id: ObjectId) -> bool {
    w.priority_actions(P1)
        .iter()
        .any(|a| matches!(a, ChoiceResponse::InitiateCast { object, .. } if *object == id))
}

/// REQ-LAYER-001. CR 613.1c. An effect sets the name of an object.
#[test]
fn req_layer_001_name_set_by_an_effect() {
    let renamed = |name: Value| change("3", mine(), json!({"op":"SET_NAME","name":name}));
    assert!(!refused("Enchantment", renamed(json!("test.new"))));
    assert!(refused("Enchantment", renamed(json!(" "))));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let ctx = named(bear)(source);
    let effect = lasting(json!({"type":"CHAR","layer":"3","affected":it(),
        "modification":{"op":"SET_NAME","name":"test.new"}}));
    round_trip(&effect);
    run_as(&mut w, &ctx, effect);
    let names = InterpEnv::object(&w, bear).unwrap().characteristics.names;
    assert_eq!(names.into_iter().collect::<Vec<_>>(), ["test.new"]);
}

/// REQ-LAYER-001. CR 611.3a, 613.1c. A static ability sets a name while its source has counters. A
/// condition that later layers can change is refused.
#[test]
fn req_layer_001_name_set_under_an_early_condition() {
    let named_if = |lhs: Value| {
        let mut all = change(
            "3",
            json!({"ref":"SELF"}),
            json!({"op":"SET_NAME","name":"test.new"}),
        );
        all[0]["condition"] = json!({"pred":"COMPARE","cmp":"GE","lhs":lhs,"rhs":{"LITERAL":2}});
        all
    };
    let marks = named_if(json!({"AGGREGATE":{"op":"SUM","attr":"COUNTERS",
        "selector":{"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"SELF"}}}));
    assert!(!refused("Artifact", marks.clone()));
    assert!(!refused(
        "Artifact",
        named_if(json!({"MEMORY":"intensity"}))
    ));
    // Layer 6 can still change the number of flying permanents.
    let flying = json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_KEYWORD","keyword":"FLYING"}});
    assert!(refused("Artifact", named_if(flying)));
    // A name leaves the number of creatures as it is, but another effect of layer 4 can add one.
    let creatures = json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}});
    let least = named_if(creatures);
    let mut most = least.clone();
    most[0]["condition"]["cmp"] = json!("LE");
    assert!(refused("Artifact", most));
    assert!(!refused("Artifact", least.clone()));
    let (mut w, source) = main_phase();
    let mut crowd = w.clone();
    face(&mut crowd, source).card_types = vec!["Artifact".into()];
    set(&mut crowd, source, least);
    let is_new = |w: &World| {
        let view = InterpEnv::object(w, source).unwrap();
        view.characteristics.names.contains("test.new")
    };
    put(&mut crowd, P1, ZoneKind::Battlefield, "Creature");
    assert!(!is_new(&crowd));
    put(&mut crowd, P1, ZoneKind::Battlefield, "Creature");
    assert!(is_new(&crowd));
    set(&mut w, source, marks);
    let renamed = |w: &World| {
        let view = InterpEnv::object(w, source).unwrap();
        view.characteristics.names.contains("test.new")
    };
    assert!(!renamed(&w));
    run(
        &mut w,
        source,
        json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge",
            "count":{"LITERAL":2}}),
    );
    live(&mut w);
    assert!(renamed(&w));
}

/// REQ-LAYER-001. CR 205.1a, 205.3i. Losing the land types keeps the other subtypes.
#[test]
fn req_layer_001_loses_all_land_types() {
    let gone = |types: Value| change("4", mine(), json!({"op":"SET_TYPES","landTypes":types}));
    assert!(!refused("Enchantment", gone(json!([]))));
    assert!(refused("Enchantment", gone(json!(["Forest"]))));
    let (mut w, source) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    let f = face(&mut w, land);
    f.card_types = vec!["Artifact".into(), "Land".into()];
    f.subtypes = vec!["Equipment".into(), "Forest".into()];
    set(&mut w, source, gone(json!([])));
    let view = InterpEnv::object(&w, land).unwrap();
    let left: Vec<_> = view.characteristics.subtypes.iter().cloned().collect();
    assert_eq!(left, ["Equipment"]);
}

/// REQ-LAYER-001. CR 113.10, 602.5b. The activated abilities of exiled cards, each once a turn.
#[test]
fn req_layer_001_activations_of_exiled_cards() {
    let donor = json!({"zones":["EXILE"],"pred":"OWNED_BY","player":me()});
    let gains = |once: Value| {
        change(
            "6",
            json!({"ref":"SELF"}),
            json!({"op":"GAIN_ACTIVATIONS","cards":donor,"oncePerTurn":once}),
        )
    };
    assert!(!refused("Artifact", gains(json!(true))));
    assert!(refused("Artifact", gains(json!(false))));
    let marked = json!({"zones":["EXILE"],"op":"AND","conditions":[
        {"pred":"OWNED_BY","player":me()},{"pred":"HAS_COUNTER","kind":"k"}]});
    let marked = json!({"op":"GAIN_ACTIVATIONS","cards":marked});
    assert!(!refused(
        "Artifact",
        change("6", json!({"ref":"SELF"}), marked)
    ));
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Exile, "Artifact");
    let mut ability = activated("BATTLEFIELD");
    ability.as_object_mut().unwrap().remove("functionsIn");
    set(&mut w, card, json!([ability]));
    set(&mut w, source, gains(json!(true)));
    let found = w.activated_abilities(source, None);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].limits.as_ref().unwrap()[0].per_turn, Some(1));
    assert!(active(&w, source));
}

/// REQ-LAYER-003. CR 113.6, 602.2. A card in exile has the ability that an effect gives it.
#[test]
fn req_layer_003_abilities_given_to_an_exiled_card() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
    let ctx = named(card)(source);
    assert!(!active(&w, card));
    run_as(&mut w, &ctx, given(activated("EXILE")));
    live(&mut w);
    assert!(active(&w, card));
    let watch = json!({"kind":"TRIGGERED","abilityId":"test.watch","functionsIn":["EXILE"],
        "trigger":{"mode":"EVENT","event":{"kind":"DRAWN","subject":me()}},
        "effect":[gain(json!({"LITERAL":1}))]});
    run_as(&mut w, &ctx, given(watch));
    live(&mut w);
    w.play.waiting.clear();
    run(
        &mut w,
        source,
        json!({"op":"DRAW","player":me(),"count":{"LITERAL":1}}),
    );
    assert_eq!(w.play.waiting.len(), 1);
}

/// REQ-DSL-010. CR 114.4, 602.2. An emblem can have an activated ability.
#[test]
fn req_dsl_010_emblem_with_an_activated_ability() {
    let emblem = json!({"op":"CREATE_EMBLEM","player":me(),"abilities":[activated("COMMAND")]});
    round_trip(&emblem);
    unreadable(json!({"op":"CREATE_EMBLEM","player":me(),"abilities":[activated("EXILE")]}));
    let (mut w, source) = main_phase();
    run(&mut w, source, emblem);
    live(&mut w);
    let made = w.zones.contents(ZoneId::Command);
    assert!(made.iter().any(|&id| active(&w, id)));
}

/// REQ-CAST-001. CR 702.143. A card that an effect exiled face down becomes foretold, and its
/// foretell cost is its mana cost reduced by {2}.
#[test]
fn req_cast_001_effect_foretells_an_exiled_card() {
    let (mut w, source) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    face(&mut w, held).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{2}").ok();
    let card = w.zones.object(held).unwrap().card;
    let ctx = named(held)(source);
    let exile = json!({"op":"MOVE","objects":it(),"toZone":"EXILE","faceDown":true});
    run_as(&mut w, &ctx, exile);
    let exiled = w.zones.object_of_card(card).unwrap();
    let ctx = named(exiled)(source);
    let foretell = json!({"op":"NATIVE_EFFECT","id":"native.action.foretell","version":1,
        "params":{"objects":it(),"costReduction":2}});
    round_trip(&foretell);
    run_as(&mut w, &ctx, foretell);
    live(&mut w);
    assert_eq!(w.play.exiled.get(&exiled).unwrap().2, "FORETELL");
    assert!(!castable(&w, exiled));
    w.game.set_turn_number(3);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    live(&mut w);
    assert!(castable(&w, exiled));
}

/// REQ-ZONE-001. CR 406.3. A card in exile is turned face up and stays the same object.
#[test]
fn req_zone_001_exiled_card_turned_face_up() {
    let (mut w, source) = main_phase();
    let held = put(&mut w, P2, ZoneKind::Hand, "Creature");
    let card = w.zones.object(held).unwrap().card;
    let ctx = named(held)(source);
    let exile = json!({"op":"MOVE","objects":it(),"toZone":"EXILE","faceDown":true});
    run_as(&mut w, &ctx, exile);
    let id = w.zones.object_of_card(card).unwrap();
    assert!(w.zones.object(id).unwrap().face_down);
    let ctx = named(id)(source);
    run_as(&mut w, &ctx, json!({"op":"TURN_FACE_UP","objects":it()}));
    assert!(!w.zones.object(id).unwrap().face_down);
    assert!(w.play.knowledge.can_identify(&w.zones, P1, id).unwrap());
}

/// REQ-DSL-010. CR 303.4f, 303.4g, 614.12. A card enters as an Aura and is attached at once; with
/// nothing to enchant it stays where it is.
#[test]
fn req_dsl_010_card_enters_as_an_aura() {
    let back =
        |form: Value| json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD","enterAs":form});
    let enchant = json!({"kind":"KEYWORD","abilityId":"test.enchant","keyword":"ENCHANT",
        "params":{"object":{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}});
    let form = json!({"cardTypes":["Enchantment"],"subtypes":["Aura"],
        "compiledAbilities":[enchant],"loseOtherAbilities":true});
    round_trip(&back(form.clone()));
    unreadable(back(json!({"cardTypes":[]})));
    unreadable(back(json!({"cardTypes":["Enchantment"],"power":1})));
    unreadable(json!({"op":"MOVE","objects":it(),"toZone":"HAND","enterAs":form}));
    let (mut w, source) = main_phase();
    let f = face(&mut w, source);
    f.card_types = vec!["Creature".into()];
    let dead = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let card = w.zones.object(dead).unwrap().card;
    let ctx = named(dead)(source);
    run_as(&mut w, &ctx, back(form.clone()));
    let there = w.zones.object_of_card(card).unwrap();
    assert!(w.permanents.get(there).is_none());
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let ctx = named(there)(source);
    run_as(&mut w, &ctx, back(form));
    let aura = w.zones.object_of_card(card).unwrap();
    assert_eq!(
        w.permanents.attached_to(aura),
        Some(crate::permanent::AttachTarget::Permanent(relic))
    );
    let types = InterpEnv::object(&w, aura).unwrap().characteristics;
    assert!(types.card_types.contains("Enchantment") && !types.card_types.contains("Creature"));
}

/// REQ-CAST-003. CR 611.2c, 707.10. The copy of a spell has the abilities that the effect gives it.
#[test]
fn req_cast_003_copy_of_a_spell_gains_abilities() {
    let (mut w, source) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let req = CastRequest {
        caster: P1,
        object: held,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spell = w.put_on_stack(&req);
    w.finish_entry(&req, spell, &Proposal::default()).unwrap();
    let copy = json!({"op":"COPY_SPELL_OR_ABILITY","objects":it(),
        "grants":[{"kind":"KEYWORD","abilityId":"test.given","keyword":"HASTE"}]});
    round_trip(&copy);
    unreadable(json!({"op":"COPY_SPELL_OR_ABILITY","objects":it(),"grants":[]}));
    let ctx = named(spell)(source);
    run_as(&mut w, &ctx, copy);
    let made = w.play.stack.last().unwrap().id;
    let has = |id| {
        let abilities = InterpEnv::object(&w, id).unwrap().characteristics.abilities;
        abilities
            .iter()
            .any(|a| a.base().ability_id == "test.given")
    };
    assert!(has(made) && !has(spell));
}

/// REQ-ZONE-002. CR 608.2n, 614.1a. What exiles a spell as it resolves names that spell.
#[test]
fn req_zone_002_spell_exiled_as_it_resolves() {
    let ability = |objects: Value| {
        json!([{"kind":"TRIGGERED","abilityId":"test.cast",
            "trigger":{"mode":"EVENT","event":{"kind":"CAST","subject":me(),
                "bind":{"object":"$triggerSubject"}}},
            "effect":[lasting(json!({"type":"RULE","kind":"ZONE_RULE",
                "action":"EXILE_AS_RESOLVES","objects":objects,
                "entryCounters":{"dream":{"LITERAL":1}}}))]}])
    };
    assert!(!refused(
        "Enchantment",
        ability(json!({"ref":"BOUND","var":"$triggerSubject"}))
    ));
    assert!(refused("Enchantment", ability(mine())));
    let (mut w, source) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    set(
        &mut w,
        held,
        json!([{"kind":"SPELL","abilityId":"test.spell","effect":[gain(json!({"LITERAL":1}))]}]),
    );
    let card = w.zones.object(held).unwrap().card;
    let req = CastRequest {
        caster: P1,
        object: held,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spell = w.put_on_stack(&req);
    w.finish_entry(&req, spell, &Proposal::default()).unwrap();
    let ctx = named(spell)(source);
    let rule = json!({"type":"RULE","kind":"ZONE_RULE","action":"EXILE_AS_RESOLVES",
        "objects":it(),"entryCounters":{"dream":{"LITERAL":1}}});
    run_as(&mut w, &ctx, lasting(rule));
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    let gone = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.zones.object(gone).unwrap().zone, ZoneId::Exile);
}

/// REQ-CAST-001. CR 702.85. A spell has cascade by its own static ability, while that applies.
#[test]
fn req_cast_001_cast_trigger_of_the_spell_itself() {
    let own = |zone: &str| {
        json!([{"kind":"STATIC","abilityId":"test.own","functionsIn":[zone],
            "condition":{"pred":"COMPARE","cmp":"GE","rhs":{"LITERAL":1},
                "lhs":{"COUNT":{"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":me()}}},
            "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"GRANT_CAST_TRIGGER",
                "keyword":"CASCADE","spells":{"ref":"SELF"}}]}])
    };
    assert!(!refused("Sorcery", own("STACK")));
    assert!(refused("Artifact", own("BATTLEFIELD")));
    let (mut w, _) = main_phase();
    let spell = put(&mut w, P1, ZoneKind::Stack, "Sorcery");
    set(&mut w, spell, own("STACK"));
    let count = |w: &World| {
        let rules = w.live_rules().unwrap();
        w.granted_cast_triggers(&rules, spell, P1).len()
    };
    assert_eq!(count(&w), 0);
    put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    assert_eq!(count(&w), 1);
}

/// REQ-CAST-001. CR 601.2c. A target that the controller of an earlier target controls.
#[test]
fn req_cast_001_target_with_the_controller_of_the_first() {
    let (mut w, source) = main_phase();
    let [first, mate] = [0, 1].map(|_| put(&mut w, P2, ZoneKind::Battlefield, "Creature"));
    let slot: TargetSlotAST = serde_json::from_value(json!({"slot":1,"min":0,"max":1,
        "previous":"SAME_CONTROLLER",
        "selector":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}}))
    .unwrap();
    let all = [source, first, mate].map(ChoiceTarget::Object);
    let request = crate::choice::TargetSlot {
        min: 0,
        max: 1,
        legal: all.to_vec(),
        current: vec![],
        groups: w.target_partitions(&slot, &all),
        previous: slot.previous,
        distinct_groups: false,
        constraint: None,
    };
    let fits =
        |a: ChoiceTarget, b: ObjectId| request.follows(Some(&[a]), &[ChoiceTarget::Object(b)]);
    assert!(fits(ChoiceTarget::Object(first), mate));
    assert!(fits(ChoiceTarget::Player(P2), mate));
    assert!(!fits(ChoiceTarget::Object(first), source));
}

/// REQ-CAST-001. CR 107.3a, 601.2c. X targets that the controller of the first target controls.
#[test]
fn req_cast_001_x_targets_with_one_controller() {
    use super::resolve::Announce;
    let spell = |link: &str| {
        let creature = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
        json!([{"kind":"SPELL","abilityId":"test.spell","targets":[
            {"slot":0,"min":1,"max":1,"selector":creature},
            {"slot":1,"min":0,"max":u32::MAX,"xBound":"EXACT","previous":link,
                "selector":creature}],
            "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":1}}]}])
    };
    let reads = |link: &str| {
        serde_json::from_value::<Vec<fineprint_dsl::ability::AbilityAST>>(spell(link)).is_ok()
    };
    assert!(reads("OWNED_BY") && reads("CONTROLLED_BY") && !reads("DIFFERENT"));
    let (mut w, _) = main_phase();
    for owner in [P1, P2, P2] {
        put(&mut w, owner, ZoneKind::Battlefield, "Creature");
    }
    let object = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    face(&mut w, object).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{X}").ok();
    set(&mut w, object, spell("SAME_CONTROLLER"));
    let req = CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    // Each player has two creatures at most, though there are three or more in all.
    for (x, legal) in [(0, true), (2, true), (3, false)] {
        let found = w.announce_at(&req, Some(x));
        assert_eq!(matches!(found, Announce::Legal(_)), legal, "{x}");
    }
}

/// REQ-DSL-010. CR 608.2h. An iteration can include the objects that are gone.
#[test]
fn req_dsl_010_for_each_includes_the_departed() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let each = |gone: bool| {
        let mut v = json!({"op":"FOR_EACH","iterator":it(),"bind":"$one",
            "body":[gain(json!({"ATTR":{"ref":"BOUND","var":"$one","attr":"POWER"}}))]});
        if gone {
            v["includeGone"] = json!(true);
        }
        v
    };
    round_trip(&each(true));
    let mut wrong = each(true);
    wrong["iterator"] = mine();
    unreadable(wrong);
    let ctx = named(bear)(source);
    run_as(&mut w, &ctx, json!({"op":"DESTROY","objects":it()}));
    run_as(&mut w, &ctx, each(false));
    assert_eq!(life(&w, P1), 20);
    run_as(&mut w, &ctx, each(true));
    assert_eq!(life(&w, P1), 22);
}

/// REQ-DSL-010. CR 122.1. Conniving with a number: one counter for each nonland card discarded.
#[test]
fn req_dsl_010_connive_with_a_number() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let ctx = named(bear)(source);
    let connive = json!({"op":"CONNIVE","objects":it(),"n":{"LITERAL":2}});
    round_trip(&connive);
    let held = w.zones.contents(ZoneId::Hand(P1)).len();
    let discarded = w.zones.contents(ZoneId::Graveyard(P1)).len();
    run_as(&mut w, &ctx, connive);
    assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), held);
    let now = w.zones.contents(ZoneId::Graveyard(P1)).len();
    assert_eq!(now, discarded + 2);
    assert!(power(&w, bear) >= Some(2));
}

/// REQ-DSL-010. CR 202.3, 701.47a. The mana cost of a token, and the Army that was amassed.
#[test]
fn req_dsl_010_token_cost_and_the_amassed_army() {
    let (mut w, source) = main_phase();
    let before = w.permanents.ids();
    let made = json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},"controller":me(),
        "inline":{"name":"test.token","manaCost":"{3}","cardTypes":["Artifact"]}});
    round_trip(&made);
    run(&mut w, source, made);
    let new = w
        .permanents
        .ids()
        .into_iter()
        .find(|id| !before.contains(id));
    assert_eq!(InterpEnv::object(&w, new.unwrap()).unwrap().mana_value, 3);
    let amass = json!({"op":"AMASS","n":{"LITERAL":2},"rememberAs":"army"});
    round_trip(&amass);
    run(&mut w, source, amass);
    let army = w.permanents.ids().into_iter().max().unwrap();
    assert_eq!(power(&w, army), Some(2));
}
