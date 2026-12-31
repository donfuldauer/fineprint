// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Conditions, predicates and values of static abilities, players described by a predicate, names,
//! and entry replacements that a static ability gives (REQ-LAYER-001, REQ-EVENT-001).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::interp::{EvalContext, InterpEnv, Referent};
use fineprint_dsl::ability::RuleKind;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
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

fn power(w: &World, id: ObjectId) -> Option<i64> {
    InterpEnv::object(w, id).unwrap().power
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn mine() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":me()})
}

fn of_zone(zone: &str) -> Value {
    json!({"zones":[zone],"pred":"OWNED_BY","player":me()})
}

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":layer,
        "affected":affected,"modification":modification}]}])
}

fn keyword(affected: Value, name: &str, params: Value) -> Value {
    let mut m = json!({"op":"ADD_KEYWORD","keyword":name});
    if !params.is_null() {
        m["params"] = params;
    }
    change("6", affected, m)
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

fn both(conditions: Value) -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":conditions})
}

fn creature() -> Value {
    json!({"pred":"IS_CREATURE"})
}

fn grows(affected: Value) -> Value {
    change(
        "7c",
        affected,
        json!({"op":"MODIFY_PT","power":2,"toughness":2}),
    )
}

/// `abilities` with `condition` on the first of them.
fn while_true(mut abilities: Value, condition: Value) -> Value {
    abilities[0]["condition"] = condition;
    abilities
}

fn at_least(lhs: Value, n: i64) -> Value {
    json!({"pred":"COMPARE","cmp":"GE","lhs":lhs,"rhs":{"LITERAL":n}})
}

fn counters(w: &World, id: ObjectId, kind: &str) -> i64 {
    let view = InterpEnv::object(w, id).unwrap();
    view.counters.get(kind).copied().unwrap_or(0)
}

/// The card `id` as it is after `w` put it onto the battlefield.
fn enter(w: &mut World, source: ObjectId, id: ObjectId) -> ObjectId {
    let card = w.zones.object(id).unwrap().card;
    run_as(
        w,
        &named(id)(source),
        json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD"}),
    );
    w.zones.object_of_card(card).unwrap()
}

/// REQ-DSL-003. Double-faced cards, and objects with a kind of ability.
#[test]
fn req_dsl_003_double_faced_and_kinds_of_abilities() {
    for good in [
        json!({"pred":"IS_DOUBLE_FACED"}),
        json!({"pred":"HAS_ABILITY","kind":"NONMANA_ACTIVATED"}),
        json!({"pred":"COULD_BE_TARGET_OF","ref":"BOUND","var":"$triggerSubject"}),
    ] {
        let p: PredicateAST = serde_json::from_value(good.clone()).unwrap();
        assert_eq!(serde_json::to_value(p).unwrap(), good);
    }
    for bad in [
        json!({"pred":"HAS_ABILITY"}),
        json!({"pred":"HAS_ABILITY","kind":"LOUD"}),
        json!({"pred":"IS_DOUBLE_FACED","value":true}),
    ] {
        assert!(serde_json::from_value::<PredicateAST>(bad).is_err());
    }
    let (mut w, source) = main_phase();
    let [plain, forest] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    face(&mut w, forest).card_types.push("Land".into());
    face(&mut w, forest).subtypes = vec!["Forest".into()];
    live(&mut w);
    let bonus = grows(both(
        json!([creature(),{"pred":"HAS_ABILITY","kind":"MANA"}]),
    ));
    assert!(!refused("Enchantment", bonus.clone()));
    set(&mut w, source, bonus);
    assert_eq!((power(&w, plain), power(&w, forest)), (Some(2), Some(4)));
    // Which abilities it has is settled only in layer 6.
    assert!(refused(
        "Enchantment",
        change(
            "5",
            both(json!([{"pred":"HAS_ABILITY","kind":"MANA"}])),
            json!({"op":"SET_COLORS","colors":["R"]}),
        )
    ));
}

/// REQ-DSL-003. CR 115.1. No target slot asks what could be the target of a spell.
#[test]
fn req_dsl_003_could_be_target_is_no_target_test() {
    let slot = |pred: Value| {
        json!([{"kind":"SPELL","abilityId":"test.spell","targets":[{"id":"t0","min":1,"max":1,
            "selector":both(json!([creature(), pred]))}],
            "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}])
    };
    assert!(refused(
        "Sorcery",
        slot(json!({"pred":"COULD_BE_TARGET_OF","ref":"SELF"}))
    ));
}

/// REQ-LAYER-001. CR 613.4b, 613.4c. A count by base power doesn't see counters or other bonuses.
#[test]
fn req_layer_001_counts_by_base_power() {
    let weak = both(json!([creature(),
        {"pred":"BASE_POWER","cmp":"EQ","value":{"LITERAL":1}}]));
    let sized = |layer: &str, op: &str| {
        change(
            layer,
            json!({"ref":"SELF"}),
            json!({"op":op,"power":{"COUNT":weak.clone()},"toughness":0}),
        )
    };
    let bonus = sized("7c", "MODIFY_PT");
    assert!(!refused("Creature", bonus.clone()));
    assert!(refused("Creature", sized("7b", "SET_BASE_PT")));
    let (mut w, source) = main_phase();
    let small = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    face(&mut w, small).power = Some(ValueExpressionAST::Literal(1));
    live(&mut w);
    let before = power(&w, source).unwrap();
    let put_on = json!({"op":"PUT_COUNTERS","objects":it(),"kind":"+1/+1","count":{"LITERAL":3}});
    run_as(&mut w, &named(small)(source), put_on);
    set(&mut w, source, bonus);
    assert_eq!(power(&w, small), Some(4));
    assert_eq!(power(&w, source), Some(before + 1));
}

/// REQ-LAYER-001. CR 105.3, 113.6. Colors and sizes of cards outside the battlefield.
#[test]
fn req_layer_001_colors_and_sizes_in_a_hand() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let effect = |layer: &str, modification: Value| json!({"type":"CHAR","layer":layer,"affected":of_zone("HAND"),"modification":modification});
    let both = json!([{"kind":"STATIC","abilityId":"test.both","effects":[
        effect("5", json!({"op":"SET_COLORS","colors":["W"]})),
        effect("7c", json!({"op":"MODIFY_PT","power":3,"toughness":3}))]}]);
    assert!(!refused("Enchantment", both.clone()));
    set(&mut w, source, both);
    let view = InterpEnv::object(&w, card).unwrap();
    assert_eq!(view.power, Some(5));
    assert_eq!(view.characteristics.colors.bits().count_ones(), 1);
}

/// REQ-LAYER-001. CR 401.5, 611.3a. A condition reads the top card of a library only while
/// everyone sees it.
#[test]
fn req_layer_001_revealed_top_card_as_a_condition() {
    let top = |mark: bool| {
        let mut parts = vec![
            json!({"pred":"OWNED_BY","player":me()}),
            json!({"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}),
        ];
        if mark {
            parts.push(json!({"pred":"HAS_DESIGNATION","kind":"REVEALED_TOP"}));
        }
        let sel = json!({"zones":["LIBRARY"],"op":"AND","conditions":parts});
        while_true(
            grows(json!({"ref":"SELF"})),
            at_least(json!({"COUNT":sel}), 1),
        )
    };
    assert!(!refused("Creature", top(true)));
    assert!(refused("Creature", top(false)));
    let (mut w, source) = main_phase();
    for id in w.zones.contents(ZoneId::Library(P1)) {
        face(&mut w, id).card_types = vec!["Creature".into()];
    }
    let before = power(&w, source).unwrap();
    set(&mut w, source, top(true));
    assert_eq!(power(&w, source), Some(before));
    let mut shown = top(true);
    let reveal = rule(json!({"type":"RULE","kind":"ZONE_RULE","action":"REVEAL_TOP"}));
    shown.as_array_mut().unwrap().push(reveal[0].clone());
    set(&mut w, source, shown);
    assert_eq!(power(&w, source), Some(before + 2));
}

/// REQ-LAYER-001. CR 611.3a. An ability that works only in a step starts and ends with it.
#[test]
fn req_layer_001_static_ability_during_your_end_step() {
    let during = |key: &str| {
        while_true(
            grows(json!({"ref":"SELF"})),
            json!({"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":key},"rhs":{"LITERAL":1}}),
        )
    };
    let bonus = during("turn.controllerEnd");
    assert!(!refused("Creature", bonus.clone()));
    let (mut w, source) = main_phase();
    let before = power(&w, source).unwrap();
    set(&mut w, source, bonus);
    assert_eq!(power(&w, source), Some(before));
    w.begin_phase(Phase::Ending).unwrap();
    w.begin_step(Step::End).unwrap();
    assert_eq!(power(&w, source), Some(before + 2));
    w.begin_step(Step::Cleanup).unwrap();
    assert_eq!(power(&w, source), Some(before));
}

/// REQ-LAYER-001. CR 122.1, 613.1d. Counters on the source decide about its types, and the kinds of
/// counters among permanents about a bonus.
#[test]
fn req_layer_001_conditions_about_counters() {
    let own = json!({"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"SELF"});
    let kinds = json!({"DISTINCT":{"attr":"COUNTER_KIND","selector":mine()}});
    let total = json!({"AGGREGATE":{"op":"SUM","attr":"COUNTERS","selector":own}});
    let animate = while_true(
        change(
            "4",
            json!({"ref":"SELF"}),
            json!({"op":"ADD_TYPES","cardTypes":["Artifact"]}),
        ),
        at_least(total, 2),
    );
    let bonus = while_true(grows(json!({"ref":"SELF"})), at_least(kinds, 2));
    let (mut w, source) = main_phase();
    let before = power(&w, source).unwrap();
    let mut all = animate;
    all.as_array_mut().unwrap().push({
        let mut second = bonus[0].clone();
        second["abilityId"] = json!("test.second");
        second
    });
    assert!(!refused("Creature", all.clone()));
    set(&mut w, source, all);
    let is_artifact = |w: &World| {
        let view = InterpEnv::object(w, source).unwrap();
        view.characteristics.card_types.contains("Artifact")
    };
    assert!(!is_artifact(&w));
    for kind in ["charge", "oil"] {
        run(
            &mut w,
            source,
            json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,"count":{"LITERAL":1}}),
        );
    }
    live(&mut w);
    assert!(is_artifact(&w));
    assert_eq!(power(&w, source), Some(before + 2));
}

/// REQ-CAST-002. CR 101.2. A ban on the players that a predicate describes, and one with a number
/// about each player.
#[test]
fn req_cast_002_bans_on_described_players() {
    let lands = |player: Value| json!({"COUNT":both(json!([{"pred":"IS_LAND"},{"pred":"CONTROLLED_BY","player":player}]))});
    let players = json!({"op":"AND","conditions":[{"pred":"SAME_AS","ref":"EACH_OPPONENT"},
        {"pred":"COMPARE","cmp":"GT","lhs":lands(json!({"ref":"AFFECTED"})),"rhs":lands(me())}]});
    let more = rule(
        json!({"type":"RULE","kind":"PROHIBITION","action":"PLAY_LAND",
        "players":players}),
    );
    assert!(!refused("Artifact", more.clone()));
    let mut wrong = more.clone();
    wrong[0]["effects"][0]["action"] = json!("SEARCH");
    assert!(refused("Artifact", wrong));
    let banned = |w: &World, p: PlayerId| {
        let mut rules = w.play.rules.applying(RuleKind::Prohibition, p);
        rules.next().map(|e| e.modification.params.clone())
    };
    let (mut w, source) = main_phase();
    set(&mut w, source, more);
    assert!(banned(&w, P2).is_none());
    put(&mut w, P2, ZoneKind::Battlefield, "Land");
    live(&mut w);
    assert!(banned(&w, P2).is_some() && banned(&w, P1).is_none());
    let costly = rule(json!({"type":"RULE","kind":"PROHIBITION","action":"CAST",
        "players":{"ref":"EACH_OPPONENT"},"objects":{"zones":["STACK"],
        "pred":"MANA_VALUE","cmp":"GT","value":lands(json!({"ref":"AFFECTED"}))}}));
    assert!(!refused("Artifact", costly.clone()));
    set(&mut w, source, costly);
    let elsewhere = rule(json!({"type":"RULE","kind":"PROHIBITION","action":"CAST",
        "players":{"ref":"EACH_OPPONENT"},"objects":{"zones":["STACK"],
        "pred":"OWNED_BY","player":{"ref":"AFFECTED"}}}));
    assert!(refused("Artifact", elsewhere));
    let params = banned(&w, P2).unwrap();
    assert_eq!(params["objects"]["value"], json!({"LITERAL":1}));
    assert!(banned(&w, P1).is_none());
}

/// REQ-DSL-015. CR 111.3, 607.2d. A token has the color and the type chosen for its source.
#[test]
fn req_dsl_015_token_of_the_chosen_color_and_type() {
    let make = json!({"op":"CREATE_TOKEN","token":{"inline":{"cardTypes":["Creature"],
        "chosenColor":true,"chosenSubtype":true,"power":2,"toughness":2}},"count":{"LITERAL":1}});
    round_trip(&make);
    let ability = |step: &Value| json!([{"kind":"SPELL","abilityId":"test.make","effect":[step]}]);
    assert!(!refused("Sorcery", ability(&make)));
    let mut wrong = make.clone();
    wrong["token"]["inline"]["colors"] = json!(["R"]);
    assert!(refused("Sorcery", ability(&wrong)));
    let (mut w, source) = main_phase();
    let memory = w.memories.get_mut_or_default(source);
    memory.set_choice(
        "chosenColor",
        crate::memory::ChoiceValue::Color("green".into()),
    );
    memory.set_choice(
        "chosenType",
        crate::memory::ChoiceValue::CreatureType("Elf".into()),
    );
    let before = w.permanents.ids();
    run(&mut w, source, make);
    let token = w
        .permanents
        .ids()
        .into_iter()
        .find(|id| !before.contains(id));
    let view = InterpEnv::object(&w, token.unwrap()).unwrap();
    assert!(view.characteristics.subtypes.contains("Elf"));
    assert_eq!(
        view.characteristics.colors,
        fineprint_dsl::card::ColorBitmask::GREEN
    );
}

/// REQ-EVENT-001. CR 208.2b, 614.12a. The size of a permanent follows from what was done as it
/// entered.
#[test]
fn req_event_001_size_from_what_was_done_on_entry() {
    let act = json!({"op":"INSTEAD","instructions":[{"op":"DESTROY","objects":mine()}]});
    let size = json!({"op":"MODIFY_EVENT","set":{"basePower":"entry.moved",
        "baseToughness":"entry.moved"}});
    let ability = |ops: Value| {
        json!([{"kind":"REPLACEMENT","abilityId":"test.size",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},"replaceWith":ops}])
    };
    assert!(!refused("Creature", ability(json!([act, size]))));
    assert!(refused("Creature", ability(json!([size, act]))));
    let fixed = json!({"op":"MODIFY_EVENT","set":{"basePower":3}});
    assert!(refused("Creature", ability(json!([act, fixed]))));
    let (mut w, source) = main_phase();
    let giant = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, giant, ability(json!([act, size])));
    let own = w.permanents.ids().into_iter();
    let own = own.filter(|id| w.live_controller(*id) == Some(P1)).count() as i64;
    let giant = enter(&mut w, source, giant);
    assert_eq!(power(&w, giant), Some(own));
}

/// REQ-EVENT-001. CR 614.12, 702.136a. An entering creature uses what a static ability would give
/// it on the battlefield, also a token.
#[test]
fn req_event_001_entry_abilities_given_by_a_static_ability() {
    let others = both(json!([creature(),{"pred":"CONTROLLED_BY","player":me()}]));
    let given = json!({"kind":"REPLACEMENT","abilityId":"test.given",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"+1/+1","counterCount":1}}]});
    let grant = change(
        "6",
        others.clone(),
        json!({"op":"ADD_ABILITY","ability":given}),
    );
    assert!(!refused("Enchantment", grant.clone()));
    let mut filtered = grant.clone();
    filtered[0]["effects"][0]["modification"]["ability"]["match"]["filters"] =
        json!({"from":"HAND"});
    assert!(refused("Enchantment", filtered));
    let (mut w, source) = main_phase();
    let cards = [P1, P2].map(|p| put(&mut w, p, ZoneKind::Hand, "Creature"));
    set(&mut w, source, grant);
    let [mine, theirs] = cards.map(|id| enter(&mut w.clone(), source, id));
    let mut after = w.clone();
    assert_eq!(enter(&mut after, source, cards[0]), mine);
    assert_eq!(counters(&after, mine, "+1/+1"), 1);
    let mut after = w.clone();
    let ctx = {
        let mut ctx = super::environment::context(P2, source);
        ctx.bindings
            .insert("$it".into(), vec![Referent::Object(cards[1])]);
        ctx
    };
    run_as(
        &mut after,
        &ctx,
        json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD",
            "controller":{"ref":"CONTROLLER"}}),
    );
    assert_eq!(counters(&after, theirs, "+1/+1"), 0);
    let before = w.permanents.ids();
    run(
        &mut w,
        source,
        json!({"op":"CREATE_TOKEN","token":{"inline":{"cardTypes":["Creature"],"power":1,
            "toughness":1}},"count":{"LITERAL":1}}),
    );
    let token = w
        .permanents
        .ids()
        .into_iter()
        .find(|id| !before.contains(id));
    assert_eq!(counters(&w, token.unwrap(), "+1/+1"), 1);
    // Riot asks for the counter or haste.
    let riot = keyword(others, "RIOT", Value::Null);
    assert!(!refused("Enchantment", riot.clone()));
    set(&mut w, source, riot);
    let entered = enter(&mut w, source, cards[0]);
    let hasty = InterpEnv::object(&w, entered).unwrap();
    let hasty = hasty.keywords.iter().any(|k| k == "HASTE");
    assert_eq!(counters(&w, entered, "+1/+1") + i64::from(hasty), 1);
}

/// REQ-DSL-014. CR 118.7, 702.94a. A given miracle cost that is the mana cost of the card, less {4}.
#[test]
fn req_dsl_014_miracle_for_a_reduced_mana_cost() {
    let given = |params: Value| keyword(of_zone("HAND"), "MIRACLE", params);
    let reduced = given(json!({"costFromMana":true,"reduce":4}));
    assert!(!refused("Enchantment", reduced.clone()));
    let twice = json!({"costFromMana":true,"reduce":4,"reduceGeneric":4});
    assert!(refused("Enchantment", given(twice)));
    let both = json!({"costFromMana":true,"cost":{"cost":"PAY_MANA","mana":"{0}"}});
    assert!(
        super::combat::ALL_KEYWORDS
            .expand(
                &serde_json::from_value(
                    json!({"kind":"KEYWORD","abilityId":"k","keyword":"MIRACLE","params":both})
                )
                .unwrap()
            )
            .is_err()
    );
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Enchantment");
    set(&mut w, source, reduced);
    // A card without a mana cost has no such cost (CR 118.6).
    assert!(w.granted_miracles(card).is_empty());
    face(&mut w, card).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{5}{W}").ok();
    live(&mut w);
    let miracles = serde_json::to_value(w.granted_miracles(card)).unwrap();
    assert_eq!(miracles[0]["params"]["cost"]["mana"], json!("{1}{W}"));
}

/// REQ-DSL-010. CR 201.4. A card name of any class of cards, and players described by a predicate.
#[test]
fn req_dsl_010_names_and_players_described() {
    let filter: PredicateAST = serde_json::from_value(json!({"op":"AND","conditions":[
        {"op":"NOT","condition":{"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}},
        {"op":"NOT","condition":{"pred":"HAS_SUPERTYPE","value":{"name":"Basic"}}}]}))
    .unwrap();
    let words = |all: &[&str]| all.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    let fits = |types: &[&str], supers: &[&str]| {
        fineprint_dsl::choice::face_fits(&filter, &words(types), &words(supers))
    };
    assert!(fits(&["Land"], &[]));
    assert!(!fits(&["Land"], &["Basic"]));
    assert!(!fits(&["Artifact", "Creature"], &[]));
    let (mut w, source) = main_phase();
    put(&mut w, P2, ZoneKind::Battlefield, "Land");
    let holders = json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":both(json!([
        {"pred":"IS_LAND"},{"pred":"CONTROLLED_BY","player":{"ref":"AFFECTED"}}]))},
        "rhs":{"LITERAL":1}});
    let step = json!({"op":"CHOOSE_FROM","choice":{"kind":"PLAYER","chooser":me(),
        "min":{"LITERAL":1},"max":{"LITERAL":1},"candidates":{"SELECTOR":holders}},"bindAs":"$p",
        "body":[{"op":"LOSE_LIFE","player":{"ref":"BOUND","var":"$p"},"amount":{"LITERAL":1}}]});
    round_trip(&step);
    let mut zoned = step.clone();
    zoned["choice"]["candidates"]["SELECTOR"]["zones"] = json!(["BATTLEFIELD"]);
    assert!(serde_json::from_value::<Instruction>(zoned).is_err());
    run(&mut w, source, step);
    assert_eq!((life(&w, P1), life(&w, P2)), (20, 19));
}
