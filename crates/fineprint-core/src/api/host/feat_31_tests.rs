// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Costs and mana: prices of permissions, mana from certain sources, objects that costs name, lost
//! mana, searches of a turn and kinds of abilities (REQ-CAST-001, REQ-DSL-015). Synthetic cards
//! only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::interp::EvalContext;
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

fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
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

fn law(kind: &str, more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":kind,"players":me()});
    for (key, value) in more.as_object().unwrap() {
        law[key] = value.clone();
    }
    law
}

fn markers(w: &World, id: ObjectId, kind: &str) -> i64 {
    w.events.markers().counter(id, kind)
}

fn add_counters(w: &mut World, id: ObjectId, kind: &str, n: i64) {
    run(
        w,
        id,
        json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,"count":{"LITERAL":n}}),
    );
}

fn activated(id: &str, cost: Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":id,"cost":cost,"effect":effect}])
}

fn use_of(object: ObjectId, id: &str) -> ChoiceResponse {
    ChoiceResponse::Activate {
        object,
        ability_id: id.into(),
    }
}

fn can(w: &World, object: ObjectId, id: &str) -> bool {
    w.priority_actions(P1).contains(&use_of(object, id))
}

fn gain(amount: Value) -> Value {
    json!([{"op":"GAIN_LIFE","player":me(),"amount":amount}])
}

fn found(w: &World, source: ObjectId, test: Value) -> Vec<ObjectId> {
    let selector = json!({"zones":["BATTLEFIELD"],"pred":test["pred"]});
    let mut selector = selector;
    for (key, value) in test.as_object().unwrap() {
        selector[key] = value.clone();
    }
    let ast: fineprint_dsl::expr::ObjectSelectorAST =
        serde_json::from_value(selector.clone()).unwrap();
    assert_eq!(serde_json::to_value(&ast).unwrap(), selector);
    let ctx = super::environment::context(P1, source);
    crate::interp::select_objects(w, &ctx, &ast).unwrap().items
}

fn tap_for(mana: &str) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":mana}}]}])
}

/// REQ-DSL-003. CR 106.7, 602.1. Lands by what they could produce, objects with {T} in a cost.
#[test]
fn req_dsl_003_lands_that_could_produce_and_tap_abilities() {
    let (mut w, source) = main_phase();
    let [grey, green] = [(); 2].map(|()| put(&mut w, P2, ZoneKind::Battlefield, "Land"));
    set(&mut w, grey, tap_for("{C}"));
    set(&mut w, green, tap_for("{G}"));
    let could = |mana: &str| found(&w, source, json!({"pred":"COULD_PRODUCE","mana":mana}));
    assert_eq!(could("{C}"), [grey]);
    assert_eq!(could("{G}"), [green]);
    let taps = found(&w, source, json!({"pred":"HAS_ABILITY","kind":"TAP_COST"}));
    assert_eq!(taps, [grey, green]);
}

/// REQ-CAST-001. CR 601.2f. Spells from any graveyard cost more, wherever the graveyard is.
#[test]
fn req_cast_001_price_of_spells_from_any_graveyard() {
    use super::cost_laws::cast_from;
    let from = json!(["ANY_GRAVEYARD", "EXILE"]);
    for p in [P1, P2] {
        assert!(cast_from(&from, Some(ZoneId::Graveyard(p)), P1));
    }
    assert!(!cast_from(&from, Some(ZoneId::Hand(P1)), P1));
    let price = |from: Value| {
        rule(law(
            "COST_INCREASE",
            json!({"cost":[{"cost":"PAY_MANA","mana":"{2}"}],"castFrom":from}),
        ))
    };
    assert!(!refused("Creature", price(from)));
    assert!(refused("Creature", price(json!("SOME_GRAVEYARD"))));
}

/// REQ-CAST-001. CR 118.8, 601.2f. A permission to cast from a graveyard has a price of its own.
#[test]
fn req_cast_001_permission_with_an_additional_cost() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    cost(&mut w, card, "{0}");
    let lands = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_LAND"},{"pred":"CONTROLLED_BY","player":me()}]});
    let permission = rule(law(
        "CAST_PERMISSION",
        json!({"action":"CAST","zone":"GRAVEYARD","objects":{"zones":["GRAVEYARD"],
            "pred":"IS_CREATURE"},"additionalCost":[{"cost":"SACRIFICE",
            "count":{"LITERAL":1},"selector":lands}]}),
    ));
    assert!(!refused("Creature", permission.clone()));
    let mut bad = permission.clone();
    bad[0]["effects"][0]["additionalCost"] = json!([]);
    assert!(refused("Creature", bad));
    set(&mut w, source, permission);
    let lands: Vec<_> = found(&w, source, json!({"pred":"IS_LAND"}));
    for id in lands {
        w.execute_one(GameEvent::ZoneChange {
            object: id,
            request: MoveRequest::new(ZoneKind::Exile),
            cause: ZoneChangeCause::Exile,
        })
        .unwrap();
    }
    live(&mut w);
    assert!(!offers(&w, card, "NORMAL"), "no land to sacrifice");
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    assert!(offers(&w, card, "NORMAL"));
    let w = act(&w, cast_of(card, 0, "NORMAL"));
    assert_eq!(w.play.stack.len(), 1);
    assert!(w.permanents.get(land).is_none());
}

/// REQ-CAST-001. CR 106.6. A spell that only mana from creatures can pay for.
#[test]
fn req_cast_001_mana_from_certain_sources_only() {
    let only = |quality: &str| {
        json!([{"kind":"STATIC","abilityId":"test.only","functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"PROHIBITION","action":"CAST","objects":{"ref":"SELF"},
                "manaOnlyFrom":quality}]}])
    };
    assert!(!refused("Creature", only("creature")));
    assert!(refused("Creature", only("planet")));
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{G}");
    add_mana(&mut w, ManaType::Green, 1);
    assert!(offers(&w, card, "NORMAL"));
    set(&mut w, card, only("creature"));
    assert!(!offers(&w, card, "NORMAL"), "that mana has another source");
    let helper = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(&mut w, helper, tap_for("{G}"));
    let riders = w.mana_origins(helper);
    let mut unit = ManaUnit::new(ManaType::Green, helper);
    unit.riders = riders;
    w.mana_pool_mut(P1).add(unit);
    assert!(offers(&w, card, "NORMAL"));
}

/// REQ-CAST-001. CR 106.6, 607.2d. Only mana of the chosen color pays for an ability.
#[test]
fn req_cast_001_mana_of_the_chosen_color_only() {
    let (mut w, source) = main_phase();
    let mut abilities = activated(
        "test.use",
        json!([{"cost":"PAY_MANA","mana":"{1}"}]),
        gain(json!({"LITERAL":1})),
    );
    abilities.as_array_mut().unwrap().push(
        json!({"kind":"STATIC","abilityId":"test.only","effects":[{"type":"RULE",
            "kind":"PROHIBITION","action":"ACTIVATE","ability":"test.use",
            "objects":{"ref":"SELF"},"manaOnlyColor":"CHOSEN"}]}),
    );
    assert!(!refused("Artifact", abilities.clone()));
    set(&mut w, source, abilities);
    w.memories
        .get_mut_or_default(source)
        .set_choice("chosenColor", crate::memory::ChoiceValue::Color("R".into()));
    add_mana(&mut w, ManaType::Green, 1);
    assert!(!can(&w, source, "test.use"));
    add_mana(&mut w, ManaType::Red, 1);
    assert!(can(&w, source, "test.use"));
}

/// REQ-CAST-001. CR 118.3. A card from any player's graveyard is exiled as a cost.
#[test]
fn req_cast_001_card_from_any_graveyard_as_a_cost() {
    let (mut w, source) = main_phase();
    let theirs = put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    let exile = |selector: Value| {
        activated(
            "test.use",
            json!([{"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","count":{"LITERAL":1},
                "selector":selector}]),
            gain(json!({"LITERAL":1})),
        )
    };
    set(
        &mut w,
        source,
        exile(json!({"zones":["GRAVEYARD"],"pred":"IS_CREATURE"})),
    );
    assert!(!can(&w, source, "test.use"));
    let any = exile(json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"OWNED_BY","player":everyone()}]}));
    assert!(!refused("Creature", any.clone()));
    set(&mut w, source, any);
    assert!(can(&w, source, "test.use"));
    let w = act(&w, use_of(source, "test.use"));
    assert!(w.zones.contents(ZoneId::Graveyard(P2)).is_empty());
    assert!(w.zones.object(theirs).is_none());
}

/// REQ-CAST-001. CR 608.2h. An ability names the permanent that was tapped for its cost.
#[test]
fn req_cast_001_permanent_tapped_as_a_cost() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let ability = activated(
        "test.use",
        json!([{"cost":"TAP_OBJECTS","count":{"LITERAL":1},"selector":{"zones":["BATTLEFIELD"],
            "pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}]),
        json!([{"op":"PUT_COUNTERS","objects":{"ref":"BOUND","var":"$costTapped"},
            "kind":"charge","count":{"LITERAL":1}}]),
    );
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    let mut w = act(&w, use_of(source, "test.use"));
    resolve(&mut w);
    assert_eq!(markers(&w, other, "charge"), 1);
}

/// REQ-CAST-001. CR 608.2h, 701.4a. The power of the object that a cost beheld.
#[test]
fn req_cast_001_power_of_the_object_beheld() {
    let (mut w, source) = main_phase();
    let ability = activated(
        "test.use",
        json!([{"cost":"BEHOLD","exile":false,"selector":{"zones":["HAND","BATTLEFIELD"],
            "pred":"IS_CREATURE"}}]),
        gain(json!({"MEMORY":"cost.object.beheld.power"})),
    );
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    let shown = put(&mut w, P1, ZoneKind::Hand, "Creature");
    face(&mut w, shown).power = Some(ValueExpressionAST::Literal(5));
    live(&mut w);
    let before = life(&w, P1);
    let mut w = act_with(&w, use_of(source, "test.use"), |q| {
        let one = ChoiceResponse::SubmitObjectSelection {
            objects: vec![shown],
        };
        pay(q).or_else(|| q.validate(&one).is_ok().then_some(one))
    });
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 5);
}

/// REQ-DSL-015. CR 106.4. A player loses all unspent mana, and a static ability reads it.
#[test]
fn req_dsl_015_players_lose_unspent_mana() {
    let (mut w, source) = main_phase();
    let ability = json!([{"kind":"STATIC","abilityId":"test.rich","condition":{"pred":"COMPARE",
        "cmp":"GE","lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"UNSPENT_MANA"}},
        "rhs":{"LITERAL":3}},"effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
        "modification":{"op":"ADD_KEYWORD","keyword":"TRAMPLE"}}]}]);
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    let has =
        |w: &World| !found(w, source, json!({"pred":"HAS_KEYWORD","keyword":"TRAMPLE"})).is_empty();
    assert!(!has(&w));
    add_mana(&mut w, ManaType::Green, 3);
    live(&mut w);
    assert!(has(&w));
    run(
        &mut w,
        source,
        json!({"op":"NATIVE_EFFECT","id":"native.mana.lose","version":1,"params":{"player":me()}}),
    );
    assert!(w.mana_pool(P1).units().is_empty());
    assert!(!has(&w));
}

/// REQ-DSL-003. CR 701.23a. How often a player searched a library this turn.
#[test]
fn req_dsl_003_searches_of_this_turn() {
    let (mut w, source) = main_phase();
    let count = |own: Option<bool>| {
        let mut query = json!({"player":{"ref":"EACH_OPPONENT"}});
        if let Some(own) = own {
            query["ownLibrary"] = json!(own);
        }
        json!({"HISTORY":{"SEARCHED_LIBRARY_THIS_TURN":query}})
    };
    set(
        &mut w,
        source,
        activated(
            "test.use",
            json!([{"cost":"TAP_SOURCE"}]),
            gain(count(None)),
        ),
    );
    crate::effects::EffectHost::searched_library(&mut w, P2, P2).unwrap();
    crate::effects::EffectHost::searched_library(&mut w, P1, P1).unwrap();
    let ctx = super::environment::context(P1, source);
    for (own, n) in [(None, 1), (Some(true), 1), (Some(false), 0)] {
        let raw = count(own);
        let ast: ValueExpressionAST = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(serde_json::to_value(&ast).unwrap(), raw);
        assert_eq!(crate::interp::eval_value(&w, &ctx, &ast), Ok(n));
    }
}

/// REQ-DSL-010. CR 701.68a. Another player blights a creature of their own.
#[test]
fn req_dsl_010_another_player_blights() {
    let (mut w, source) = main_phase();
    let theirs = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let step = json!({"op":"BLIGHT","n":{"LITERAL":1},"player":{"ref":"EACH_OPPONENT"}});
    assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
    run(&mut w, source, step);
    assert_eq!(markers(&w, source, "-1/-1"), 0);
    let marked = w.permanents.ids();
    let total: i64 = marked.iter().map(|id| markers(&w, *id, "-1/-1")).sum();
    assert_eq!(total, 1);
    assert_eq!(w.live_controller(theirs), Some(P2));
}

/// REQ-LAYER-001. CR 613.1f. An object keeps its mana abilities as it loses all others, and gains
/// only activated abilities that aren't mana abilities.
#[test]
fn req_layer_001_mana_abilities_apart() {
    let (mut w, source) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    let mut both = tap_for("{G}");
    both.as_array_mut().unwrap().extend(
        activated(
            "test.use",
            json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]),
            gain(json!({"LITERAL":2})),
        )
        .as_array()
        .unwrap()
        .clone(),
    );
    set(&mut w, land, both);
    assert!(can(&w, land, "test.use"));
    let change = |affected: Value, modification: Value| {
        json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":"6",
            "affected":affected,"modification":modification}]}])
    };
    let lands = json!({"zones":["BATTLEFIELD"],"pred":"IS_LAND"});
    let strip = |v: Value| {
        change(
            lands.clone(),
            json!({"op":"REMOVE_ALL_ABILITIES","exceptManaAbilities":v}),
        )
    };
    assert!(!refused("Creature", strip(json!(true))));
    assert!(refused("Creature", strip(json!(false))));
    let mut bare = w.clone();
    set(&mut bare, source, strip(json!(true)));
    assert!(!can(&bare, land, "test.use"));
    assert!(bare.activation(land, "test.tap").is_some());
    let gains = change(
        json!({"ref":"SELF"}),
        json!({"op":"GAIN_ACTIVATIONS","cards":lands,"exceptManaAbilities":true}),
    );
    assert!(!refused("Creature", gains.clone()));
    set(&mut w, source, gains);
    let given: Vec<_> = w
        .activated_abilities(source, None)
        .into_iter()
        .map(|a| a.base.is_mana_ability == Some(true))
        .collect();
    assert_eq!(given, [false]);
}

/// REQ-CAST-001. CR 107.3a, 601.3b. A spell has flash only for a small X.
#[test]
fn req_cast_001_flash_for_a_small_x() {
    let (mut w, _) = main_phase();
    let flash = |most: Value| {
        json!([{"kind":"STATIC","abilityId":"test.flash","functionsIn":["HAND","STACK"],"effects":[
            {"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST","timing":"INSTANT",
                "objects":{"ref":"SELF"},"xMax":most}]}])
    };
    assert!(!refused("Creature", flash(json!({"LITERAL":3}))));
    assert!(refused("Creature", flash(json!("three"))));
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{X}");
    set(&mut w, card, flash(json!({"LITERAL":1})));
    add_mana(&mut w, ManaType::Green, 3);
    w.game.set_active_player(Some(P2)).unwrap();
    live(&mut w);
    assert!(offers(&w, card, "NORMAL"));
    let with = |x: u64| {
        act_with(&w, cast_of(card, 0, "NORMAL"), |q| {
            let n = ChoiceResponse::ConfigureCosts {
                alternative: None,
                additional: vec![],
                x: Some(x),
                symbol_options: vec![],
                harmonize: None,
            };
            pay(q).or_else(|| q.validate(&n).is_ok().then_some(n))
        })
        .play
        .stack
        .len()
    };
    assert_eq!(with(1), 1);
    assert_eq!(with(2), 0, "too much for an instant");
}

/// REQ-CAST-001. CR 606.4, 601.2f. Loyalty abilities cost an additional loyalty counter.
#[test]
fn req_cast_001_loyalty_costs_more() {
    let more = rule(law(
        "COST_INCREASE",
        json!({"activationOnly":true,"activationKeyword":"LOYALTY",
            "cost":[{"cost":"LOYALTY","delta":{"LITERAL":1}}]}),
    ));
    assert!(!refused("Creature", more.clone()));
    let (mut w, source) = main_phase();
    let walker = put(&mut w, P1, ZoneKind::Battlefield, "Luminary");
    set(
        &mut w,
        walker,
        json!([{"kind":"ACTIVATED","abilityId":"test.loyal","isLoyalty":true,
            "cost":[{"cost":"LOYALTY","delta":{"LITERAL":-2}}],"effect":gain(json!({"LITERAL":1}))}]),
    );
    add_counters(&mut w, walker, "loyalty", 3);
    set(&mut w, source, more);
    let w = act(&w, use_of(walker, "test.loyal"));
    assert_eq!(markers(&w, walker, "loyalty"), 2);
}

/// REQ-CAST-001. CR 702.143a. Foretelling costs less, and is possible on other turns.
#[test]
fn req_cast_001_foretelling_for_less_on_any_turn() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(
        &mut w,
        card,
        json!([{"kind":"KEYWORD","abilityId":"test.f","keyword":"FORETELL",
            "params":{"cost":{"cost":"PAY_MANA","mana":"{G}"}}}]),
    );
    add_mana(&mut w, ManaType::Green, 1);
    let can = |w: &World| {
        w.priority_actions(P1)
            .iter()
            .any(|a| matches!(a, ChoiceResponse::SpecialAction { kind, .. } if kind == "FORETELL"))
    };
    assert!(!can(&w), "it costs {{2}}");
    let laws = json!([{"kind":"STATIC","abilityId":"test.rule","effects":[
        law("COST_REDUCTION", json!({"costKeyword":"FORETELL","genericAmount":{"LITERAL":1}})),
        law("TIMING_PERMISSION", json!({"action":"FORETELL"}))]}]);
    assert!(!refused("Creature", laws.clone()));
    set(&mut w, source, laws);
    assert!(can(&w));
    w.game.set_active_player(Some(P2)).unwrap();
    live(&mut w);
    assert!(can(&w), "on the turn of another player");
}

/// REQ-CAST-001. CR 115.1, 601.2f. A price for targets that are players or permanents.
#[test]
fn req_cast_001_price_for_players_as_targets() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    cost(&mut w, card, "{G}");
    face(&mut w, card).abilities = serde_json::from_value(json!([{"kind":"SPELL",
        "abilityId":"test.spell","targets":[{"slot":0,"min":1,"max":1,"selector":{
            "pred":"IS_PLAYER"}}],
        "effect":[{"op":"LOSE_LIFE","player":{"ref":"TARGET","slot":0},"amount":{"LITERAL":1}}]}]))
    .unwrap();
    add_mana(&mut w, ManaType::Green, 1);
    let price = |test: Value| {
        rule(law(
            "COST_INCREASE",
            json!({"cost":[{"cost":"PAY_MANA","mana":"{2}"}],
                "ifTargetMatches":{"zones":["BATTLEFIELD"],"op":"OR","conditions":[test,
                    {"pred":"CONTROLLED_BY","player":me()}]}}),
        ))
    };
    let players = price(json!({"pred":"IS_PLAYER"}));
    assert!(!refused("Creature", players.clone()));
    set(&mut w, source, players);
    assert!(!offers(&w, card, "NORMAL"));
    set(&mut w, source, price(json!({"pred":"IS_LAND"})));
    assert!(offers(&w, card, "NORMAL"));
}

/// REQ-DSL-003. CR 107.4. A count of one exact mana symbol, not of its color.
#[test]
fn req_dsl_003_count_of_one_mana_symbol() {
    let (mut w, source) = main_phase();
    cost(&mut w, source, "{R}{R}{R/G}");
    let ctx = super::environment::context(P1, source);
    for (name, n) in [("{R}", 2), ("red", 3)] {
        let ast = serde_json::from_value(json!({"AGGREGATE":{"op":"SUM","attr":"MANA_SYMBOLS",
            "color":{"name":name},"selector":{"ref":"SELF"}}}))
        .unwrap();
        assert_eq!(crate::interp::eval_value(&w, &ctx, &ast), Ok(n), "{name}");
    }
}

/// REQ-DSL-010. Malformed members are refused.
#[test]
fn req_dsl_010_malformed_costs_and_tests_are_refused() {
    let readable =
        |v: Value| serde_json::from_value::<fineprint_dsl::expr::PredicateAST>(v).is_ok();
    assert!(readable(json!({"pred":"COULD_PRODUCE","mana":"{C}"})));
    assert!(!readable(json!({"pred":"COULD_PRODUCE","mana":"{2}"})));
    assert!(!readable(json!({"pred":"COULD_PRODUCE"})));
    for wrong in [
        law(
            "COST_INCREASE",
            json!({"castFrom":["ANY_GRAVE"],"genericAmount":{"LITERAL":1}}),
        ),
        law(
            "COST_REDUCTION",
            json!({"costKeyword":"FORETELL","genericAmount":"one"}),
        ),
        law(
            "CAST_PERMISSION",
            json!({"from":["GRAVEYARD"],"additionalCost":"{1}"}),
        ),
    ] {
        assert!(refused("Creature", rule(wrong)));
    }
}
