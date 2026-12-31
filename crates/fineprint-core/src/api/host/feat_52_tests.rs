// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Costs that any number of objects pay, what mana abilities make and for whom, and what the rules
//! remember of a payment (REQ-CAST-001, REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::mana::{ManaType, ManaUnit};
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

fn run(w: &mut World, source: ObjectId, step: Value) {
    let ctx = super::environment::context(P1, source);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step))
        .unwrap();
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

fn pay(q: &crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    matches!(q.payload, ChoicePayload::PayManaAndCosts { .. }).then(|| ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    })
}

fn cost(w: &mut World, id: ObjectId, mana: &str) {
    face(w, id).mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    live(w);
}

fn add_mana(w: &mut World, kind: ManaType, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1).add(ManaUnit::new(kind, source));
    }
}

fn act(w: &World, action: ChoiceResponse) -> World {
    act_with(w, action, pay)
}

/// As [`act`], with the answers of `answer`.
fn act_with(
    w: &World,
    action: ChoiceResponse,
    answer: impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    let mut w = answered(
        w,
        move |w, c| w.try_take_action(P1, &action, c).map(|_| ()),
        answer,
    );
    live(&mut w);
    w
}

fn resolve(w: &mut World) {
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    live(w);
}

fn mana(params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn of(zone: &str, player: &str) -> Value {
    json!({"zones":[zone],"pred":player,"player":me()})
}

fn activated(cost: Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.act","cost":cost,"effect":effect}])
}

fn activation(object: ObjectId) -> ChoiceResponse {
    ChoiceResponse::Activate {
        object,
        ability_id: "test.act".into(),
    }
}

fn can_activate(w: &World, object: ObjectId) -> bool {
    w.priority_actions(P1).contains(&activation(object))
}

/// An activated mana ability.
fn makes(cost: Value, effect: Value) -> Value {
    let mut ability = activated(cost, effect);
    ability[0]["isManaAbility"] = json!(true);
    ability
}

fn pool(w: &World, p: PlayerId) -> Vec<ManaType> {
    let units = w.mana_pool(p);
    units.units().iter().map(|unit| unit.mana_type).collect()
}

/// Picks these objects for a cost, and pays.
fn pick(
    objects: &[ObjectId],
) -> impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    let objects = objects.to_vec();
    move |q| match q.payload {
        ChoicePayload::SelectObjectsFromZone { .. } => {
            Some(ChoiceResponse::SubmitObjectSelection {
                objects: objects.clone(),
            })
        }
        _ => pay(q),
    }
}

fn typed(zone: &str, player: &str, card_type: &str) -> Value {
    json!({"zones":[zone],"op":"AND","conditions":[{"pred":player,"player":me()},
        {"pred":"HAS_CARD_TYPE","value":{"name":card_type}}]})
}

fn exile(group: &str, least: Value) -> Value {
    json!([{"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":of("GRAVEYARD","OWNED_BY"),
        "minTotalMV":least,"group":group}])
}

/// REQ-DSL-015. CR 118.3, 202.3, 205.2a. Any number of cards pay together by a total: exactly that
/// mana value, so many card types, or so many mana symbols of a color.
#[test]
fn req_dsl_015_costs_paid_by_a_total() {
    let one = || json!([gain(json!({"LITERAL":1}))]);
    for (group, n, costs, payable) in [
        ("EXACT_TOTAL", 5, ["{4}", "{1}"], true),
        ("EXACT_TOTAL", 3, ["{4}", "{1}"], false),
        ("CARD_TYPES", 2, ["{1}", "{1}"], true),
        ("CARD_TYPES", 3, ["{1}", "{1}"], false),
        ("BLACK_SYMBOLS", 3, ["{B}{B}", "{1}{B}"], true),
        ("BLACK_SYMBOLS", 4, ["{B}{B}", "{1}{B}"], false),
    ] {
        let ability = activated(exile(group, json!({"LITERAL":n})), one());
        assert!(!refused("Creature", ability.clone()), "{group}");
        let (mut w, source) = main_phase();
        set(&mut w, source, ability);
        for (mana, kind) in costs.into_iter().zip(["Artifact", "Land"]) {
            let card = put(&mut w, P1, ZoneKind::Graveyard, kind);
            cost(&mut w, card, mana);
        }
        assert_eq!(can_activate(&w, source), payable, "{group} {n}");
        if payable {
            let w = act(&w, activation(source));
            assert!(w.zones.contents(ZoneId::Graveyard(P1)).is_empty());
        }
    }
    let x = activated(exile("EXACT_TOTAL", json!("X")), one());
    assert!(!refused("Creature", x));
    // The exiled cards are a group for the effect.
    let mut ability = activated(
        exile("RED_SYMBOLS", json!({"LITERAL":2})),
        json!([gain(
            json!({"COUNT":{"zones":["EXILE"],"pred":"SAME_AS","ref":"BOUND","var":"$costExiledAll"}})
        )]),
    );
    ability[0]["timing"] = json!("SORCERY");
    assert!(!refused("Creature", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    for _ in 0..2 {
        let card = put(&mut w, P1, ZoneKind::Graveyard, "Artifact");
        cost(&mut w, card, "{R}");
    }
    let before = life(&w, P1);
    let mut w = act(&w, activation(source));
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 2);
}

/// REQ-DSL-015. CR 118.3, 205.2a. "Sacrifice up to three permanents", and how many card types.
#[test]
fn req_dsl_015_costs_of_up_to_so_many() {
    let ability = activated(
        json!([{"cost":"SACRIFICE","selector":of("BATTLEFIELD","CONTROLLED_BY"),
            "count":{"LITERAL":3},"group":"UP_TO"}]),
        json!([gain(json!({"MEMORY":"cost.object.sacrificed.cardTypes"}))]),
    );
    assert!(!refused("Creature", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    let one = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let two = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    let before = life(&w, P1);
    for (picked, n) in [(vec![], 0), (vec![one], 1), (vec![one, two], 2)] {
        let mut w = act_with(&w, activation(source), pick(&picked));
        resolve(&mut w);
        assert_eq!(life(&w, P1), before + n);
        assert!(picked.iter().all(|id| w.permanents.get(*id).is_none()));
    }
}

/// REQ-DSL-015. CR 608.2h. The effect asks for each of two creatures tapped for the cost.
#[test]
fn req_dsl_015_each_creature_tapped_for_a_cost() {
    let shares = |var: &str| json!({"pred":"SHARES","attr":"CREATURE_TYPE","with":{"ref":"BOUND","var":var}});
    let ability = activated(
        json!([{"cost":"TAP_OBJECTS","selector":typed("BATTLEFIELD","CONTROLLED_BY","Creature"),
            "count":{"LITERAL":2}}]),
        json!([gain(json!({"COUNT":{"zones":["HAND"],"op":"AND",
            "conditions":[shares("$costTapped1"), shares("$costTapped2")]}}))]),
    );
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, source, ability);
    let tapped = [["Elf", "Wizard"], ["Elf", "Rogue"]].map(|types| {
        let id = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
        face(&mut w, id).subtypes = types.map(String::from).to_vec();
        id
    });
    for name in ["Elf", "Wizard", "Rogue"] {
        let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
        face(&mut w, card).subtypes = vec![name.into()];
    }
    live(&mut w);
    let before = life(&w, P1);
    let mut w = act_with(&w, activation(source), pick(&tapped));
    resolve(&mut w);
    // Only the Elf shares a type with each of them.
    assert_eq!(life(&w, P1), before + 1);
}

/// REQ-CAST-001. CR 605.3b, 608.2h. A mana ability counts the cards revealed for its cost.
#[test]
fn req_cast_001_mana_for_each_card_revealed() {
    let ability = makes(
        json!([{"cost":"TAP_SOURCE"},{"cost":"REVEAL","selector":of("HAND","OWNED_BY"),
            "count":{"LITERAL":99},"group":"UP_TO"}]),
        json!([{"op":"REPEAT","times":{"MEMORY":"cost.object.revealed.count"},
            "body":[mana(json!({"mana":"{C}{C}"}))]}]),
    );
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, source, ability);
    let cards = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Hand, "Artifact"));
    let w = act_with(&w, activation(source), pick(&cards));
    assert_eq!(pool(&w, P1), [ManaType::Colorless; 4]);
    assert_eq!(w.zones.object(cards[0]).unwrap().zone, ZoneId::Hand(P1));
}

/// REQ-DSL-015. CR 106.3, 400.7d. "Mana produced by this was spent to cast it".
#[test]
fn req_dsl_015_mana_that_the_source_made() {
    let ability = json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT",
        "event":{"kind":"CAST","subject":{"zones":["STACK"]},"bind":{"spell":"$spell"}}},
        "interveningIf":{"pred":"COMPARE","cmp":"GE","lhs":{"HISTORY":{"MANA_SPENT_TO_CAST":
            {"ref":"BOUND","var":"$triggerSubject","source":"this"}}},"rhs":{"LITERAL":1}},
        "effect":[gain(json!({"LITERAL":1}))]}]);
    let mut plain = ability.clone();
    plain[0]["trigger"]["event"]
        .as_object_mut()
        .unwrap()
        .remove("bind");
    assert!(!refused("Enchantment", plain.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, plain);
    assert!(w.notes_mana_makers());
    let history = crate::memory::SpellHistory {
        costs_paid: vec![format!("manaFrom.by.{}", source.get()); 2],
        ..Default::default()
    };
    assert_eq!(history.mana_from(&format!("by.{}", source.get())), 2);
    assert_eq!(history.mana_from("by.0"), 0);
}

/// REQ-CAST-001. CR 106.4, 106.7, 605.3b. What a mana ability makes that its cost or the pool
/// settles, and who gets it.
#[test]
fn req_cast_001_outputs_of_their_own_kind() {
    let tap = || json!([{"cost":"TAP_SOURCE"}]);
    let own = |member: &str, value: &str, mana_of: &str| {
        json!([mana(json!({"mana":mana_of, member:value}))])
    };
    // As much of each type as is unspent.
    let double = makes(tap(), own("made", "AS_UNSPENT", "{C}"));
    // One mana of a type that the sacrificed land could produce.
    let price = json!([{"cost":"SACRIFICE","selector":typed("BATTLEFIELD","CONTROLLED_BY","Land"),
        "count":{"LITERAL":1}}]);
    let land = makes(price, own("made", "SACRIFICED_LAND", "{C}"));
    let all = makes(tap(), own("recipient", "ALL_PLAYERS", "{B}{R}"));
    let chosen = makes(tap(), own("recipient", "CHOSEN_PLAYER", "{G}{G}"));
    for ability in [&double, &land, &all, &chosen] {
        assert!(!refused("Artifact", ability.clone()), "{ability}");
    }
    let start = |ability: Value| {
        let (mut w, _) = main_phase();
        let source = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        set(&mut w, source, ability);
        (w, source)
    };
    let (mut w, source) = start(double);
    add_mana(&mut w, ManaType::Red, 2);
    add_mana(&mut w, ManaType::Green, 1);
    let w = act(&w, activation(source));
    let count = |t| pool(&w, P1).iter().filter(|m| **m == t).count();
    assert_eq!((count(ManaType::Red), count(ManaType::Green)), (4, 2));

    let (mut w, source) = start(land);
    let forest = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    face(&mut w, forest).subtypes = vec!["Forest".into()];
    live(&mut w);
    let w = act_with(&w, activation(source), pick(&[forest]));
    assert!(w.permanents.get(forest).is_none());
    assert_eq!(pool(&w, P1), [ManaType::Green]);

    let (w, source) = start(all);
    let w = act(&w, activation(source));
    for p in [P1, P2] {
        assert_eq!(pool(&w, p), [ManaType::Black, ManaType::Red]);
    }
    let (w, source) = start(chosen);
    let w = act(&w, activation(source));
    assert_eq!(pool(&w, P1), [ManaType::Green; 2]);
    assert!(pool(&w, P2).is_empty());
}

/// REQ-DSL-015. Shapes that say nothing or too much are refused.
#[test]
fn req_dsl_015_refused_shapes() {
    let tap = || json!([{"cost":"TAP_SOURCE"}]);
    let one = || json!([gain(json!({"LITERAL":1}))]);
    for params in [
        json!({"mana":"{C}","made":"SOMETHING"}),
        json!({"mana":"{G}","made":"AS_UNSPENT"}),
        json!({"mana":"{C}","made":"SACRIFICED_LAND"}),
        json!({"mana":"{C}","recipient":"NOBODY"}),
        json!({"mana":"{C}","made":"AS_UNSPENT","recipient":"ALL_PLAYERS"}),
    ] {
        let ability = makes(tap(), json!([mana(params.clone())]));
        assert!(refused("Artifact", ability), "{params}");
    }
    for cost in [
        exile("EXACT_TOTAL", json!({"LITERAL":0})),
        exile("CARD_TYPES", json!("X")),
        exile("SHARED_NAME", json!({"LITERAL":2})),
        exile("UP_TO", json!({"LITERAL":2})),
        json!([{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1},"group":"UP_TO"}]),
    ] {
        assert!(
            refused("Creature", activated(cost.clone(), one())),
            "{cost}"
        );
    }
    let emblem = json!([{"kind":"SPELL","abilityId":"test.spell","effect":[
        {"op":"CREATE_EMBLEM","player":me(),"abilities":[brief()],"untilEndOfTurn":false}]}]);
    assert!(refused("Sorcery", emblem));
}

/// "You may pay 1 life. If you do, add {C}."
fn brief() -> Value {
    let mut ability = makes(
        json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]),
        json!([mana(json!({"mana":"{C}"}))]),
    );
    ability[0]["functionsIn"] = json!(["COMMAND"]);
    ability[0].clone()
}

/// REQ-CAST-001. CR 605.3a, 514.2. Until end of turn, a player pays life for mana.
#[test]
fn req_cast_001_life_for_mana_until_end_of_turn() {
    let make = json!({"op":"CREATE_EMBLEM","player":me(),"abilities":[brief()],
        "untilEndOfTurn":true});
    assert_eq!(serde_json::to_value(op(make.clone())).unwrap(), make);
    let spell = json!([{"kind":"SPELL","abilityId":"test.spell","effect":[make]}]);
    assert!(!refused("Sorcery", spell));
    let (mut w, source) = main_phase();
    let before = w.zones.contents(ZoneId::Command);
    run(&mut w, source, make);
    let mut new = w.zones.contents(ZoneId::Command);
    new.retain(|id| !before.contains(id));
    let [emblem] = new[..] else {
        panic!("one emblem");
    };
    assert!(w.mana_abilities(P1).contains(&(emblem, "test.act".into())));
    assert!(w.mana_abilities(P2).iter().all(|(id, _)| *id != emblem));
    let start = life(&w, P1);
    let mut w = act(&w, activation(emblem));
    assert_eq!((life(&w, P1), pool(&w, P1).len()), (start - 1, 1));
    w.end_brief_emblems().unwrap();
    assert!(!w.zones.contents(ZoneId::Command).contains(&emblem));
}

/// REQ-DSL-015. CR 106.4, 605.3a. A player taps each of their lands for mana and loses it, and the
/// controller adds that mana.
#[test]
fn req_dsl_015_mana_taken_from_the_lands_of_a_player() {
    let take = json!({"op":"NATIVE_EFFECT","id":"native.mana.lose","version":1,"params":{
        "player":{"ref":"EACH_OPPONENT"},"activateLands":true,"giveTo":me(),"countAs":"lost"}});
    let spell = json!([{"kind":"SPELL","abilityId":"test.spell","effect":[take]}]);
    assert!(!refused("Sorcery", spell));
    let (mut w, source) = main_phase();
    let lands = [(); 2].map(|()| {
        let land = put(&mut w, P2, ZoneKind::Battlefield, "Land");
        face(&mut w, land).subtypes = vec!["Island".into()];
        land
    });
    live(&mut w);
    run(&mut w, source, take);
    assert!(
        lands
            .iter()
            .all(|id| w.permanents.get(*id).unwrap().status().tapped)
    );
    assert!(pool(&w, P2).is_empty());
    let blue = pool(&w, P1);
    assert_eq!(blue.iter().filter(|m| **m == ManaType::Blue).count(), 2);
}

/// REQ-EVENT-001. CR 702.30a. A trigger hears that the echo cost was paid.
#[test]
fn req_event_001_echo_cost_paid() {
    let watch = json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT",
        "event":{"kind":"ECHO_PAID","subject":{"ref":"SELF"}}},
        "effect":[gain(json!({"LITERAL":1}))]}]);
    assert!(!refused("Creature", watch.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, watch);
    let unless = json!({"op":"UNLESS","payer":me(),
        "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
        "body":[{"op":"SACRIFICE","player":me(),"selector":{"ref":"SELF"},"count":{"LITERAL":1}}]});
    for (echo, heard) in [(false, 0), (true, 1)] {
        let mut ctx = super::environment::context(P1, source);
        if echo {
            let me = vec![crate::interp::Referent::Player(P1)];
            ctx.bindings.insert("$echoController".into(), me);
        }
        let unless = op(unless.clone());
        let after = answered(&w, move |w, c| w.instruction(c, &ctx, &unless), pay);
        assert!(after.permanents.get(source).is_some());
        let n = after.play.waiting.len() + after.play.stack.len();
        assert_eq!(n, w.play.waiting.len() + w.play.stack.len() + heard);
    }
}

/// REQ-DSL-015. CR 107.4, 608.2h. The mana symbols of the one card milled for a cost.
#[test]
fn req_dsl_015_symbols_of_the_milled_card() {
    let ability = activated(
        json!([{"cost":"MILL","amount":{"LITERAL":1}}]),
        json!([gain(
            json!({"MEMORY":"cost.object.milled.manaSymbols.blue"})
        )]),
    );
    assert!(!refused("Creature", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    let top = w.zones.contents(ZoneId::Library(P1))[0];
    cost(&mut w, top, "{3}{U}{U}{B}");
    let before = life(&w, P1);
    let mut w = act(&w, activation(source));
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 2);
}

/// REQ-DSL-015. CR 202.3, 404.1. A target with a mana value up to the size of the graveyard of its
/// controller.
#[test]
fn req_dsl_015_mana_value_against_the_graveyard_of_its_controller() {
    let target = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"MANA_VALUE","cmp":"LE","value":{"COUNT":{"zones":["GRAVEYARD"],"pred":"OWNED_BY",
            "player":{"ref":"CONTROLLER_OF","of":{"ref":"AFFECTED"}}}}}]});
    let spell = json!([{"kind":"SPELL","abilityId":"test.spell",
        "targets":[{"slot":0,"min":1,"max":1,"selector":target}],
        "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]);
    assert!(!refused("Sorcery", spell));
    let (mut w, source) = main_phase();
    let theirs = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    cost(&mut w, theirs, "{1}");
    let selector = serde_json::from_value(target).unwrap();
    let found = |w: &World| {
        let ctx = super::environment::context(P1, source);
        let all = crate::interp::select_objects(w, &ctx, &selector).unwrap();
        all.items.contains(&theirs)
    };
    put(&mut w, P1, ZoneKind::Graveyard, "Artifact");
    assert!(!found(&w));
    put(&mut w, P2, ZoneKind::Graveyard, "Artifact");
    assert!(found(&w));
}
