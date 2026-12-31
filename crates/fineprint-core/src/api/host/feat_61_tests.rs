// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Mana whose kind or amount a cost, a choice or a note settles, rules about how mana is made, spent
//! and lost, costs that depend on what is announced, and paying to ignore a static ability
//! (REQ-CAST-001, REQ-EVENT-001, REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::actions::ActionHost;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::interp::EvalContext;
use crate::mana::{ManaType, ManaUnit};
use fineprint_dsl::ability::{EventKind, RuleKind};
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

fn activated(id: &str, cost: Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":id,"cost":cost,"effect":effect}])
}

fn use_of(object: ObjectId, id: &str) -> ChoiceResponse {
    ChoiceResponse::Activate {
        object,
        ability_id: id.into(),
    }
}

fn gain(amount: Value) -> Value {
    json!([{"op":"GAIN_LIFE","player":me(),"amount":amount}])
}

fn tap_for(mana: &str) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":mana}}]}])
}
fn exactly(amount: i64) -> Value {
    json!({"LITERAL":amount})
}

/// How often abilities triggered that aren't on the stack yet, or are.
fn triggered(w: &World) -> usize {
    let on_stack = w
        .play
        .stack
        .iter()
        .filter(|e| matches!(e.kind, crate::resolve::EntryKind::Triggered(_)));
    w.play.waiting.len() + on_stack.count()
}

fn resolved(law: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[law]})
}

fn made(params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params})
}

/// A mana ability `test.tap` with this cost and these parameters of its output.
fn maker(cost: Value, params: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
        "cost":cost,"effect":[made(params)]}])
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

fn sacrifice(count: Value) -> Value {
    json!({"cost":"SACRIFICE","selector":creatures(),"count":count})
}

fn additional(id: &str, more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE",
        "keyword":format!("ADDITIONAL.{id}"),"optional":true});
    for (key, value) in more.as_object().unwrap() {
        law[key] = value.clone();
    }
    json!({"kind":"STATIC","abilityId":id,"functionsIn":["STACK"],"effects":[law]})
}

fn pool(w: &World) -> Vec<ManaType> {
    w.mana_pool(P1)
        .units()
        .iter()
        .map(|u| u.mana_type)
        .collect()
}

/// The answer for the costs of a spell: X and which additional costs.
fn costs(x: Option<u64>, additional: Vec<u32>) -> ChoiceResponse {
    ChoiceResponse::ConfigureCosts {
        alternative: None,
        additional,
        x,
        symbol_options: vec![],
        harmonize: None,
    }
}

/// `pay`, and these costs where they are asked for.
fn paying(
    x: Option<u64>,
    additional: Vec<u32>,
) -> impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    move |q| {
        matches!(q.payload, ChoicePayload::ChooseCostsAndX { .. })
            .then(|| costs(x, additional.clone()))
            .or_else(|| pay(q))
    }
}

/// REQ-CAST-001. CR 605.3b, 608.2d. A counter first, then one color as often as there are.
#[test]
fn req_cast_001_mana_for_each_counter_after_one_more() {
    let ability = maker(
        json!([{"cost":"TAP_SOURCE"}]),
        json!({"mana":"{C}","made":"COLOR_FOR_EACH_COUNTER","putCounter":"charge"}),
    );
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, _) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, id, ability);
    let w = act(&w, use_of(id, "test.tap"));
    assert_eq!(w.events.markers().counter(id, "charge"), 1);
    assert_eq!(pool(&w), [ManaType::White]);
}

/// REQ-CAST-001. CR 107.3a. Creatures sacrificed for X make X mana of one color, and X life.
#[test]
fn req_cast_001_mana_for_an_announced_x() {
    let goats = json!([{"cost":"TAP_SOURCE"}, sacrifice(json!("X"))]);
    let one = maker(
        goats,
        json!({"mana":"{C}","made":"X_OF_ONE_COLOR","gainLife":true}),
    );
    let each = maker(
        json!([{"cost":"PAY_MANA","mana":"{X}"},{"cost":"TAP_SOURCE"}]),
        json!({"mana":"{C}","made":"X_OF_ANY_COLORS"}),
    );
    assert!(!refused("Artifact", one.clone()));
    assert!(!refused("Artifact", each.clone()));
    let (mut w, _) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    for _ in 0..2 {
        put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    }
    set(&mut w, id, one);
    let before = life(&w, P1);
    let after = act_with(&w, use_of(id, "test.tap"), paying(Some(2), vec![]));
    assert_eq!(pool(&after).len(), 2);
    assert_eq!(life(&after, P1), before + 2);
    set(&mut w, id, each);
    add_mana(&mut w, ManaType::Colorless, 3);
    let after = act_with(&w, use_of(id, "test.tap"), paying(Some(3), vec![]));
    assert_eq!(pool(&after), [ManaType::White; 3]);
}

/// REQ-CAST-001. CR 106.7, 608.2d. The color that a chosen player names, and a type that the land
/// untapped for the cost could make.
#[test]
fn req_cast_001_mana_of_a_player_or_an_untapped_land() {
    let named = maker(
        json!([{"cost":"TAP_SOURCE"}]),
        json!({"mana":"{C}","made":"CHOSEN_PLAYERS_COLOR"}),
    );
    let untap = maker(
        json!([{"cost":"TAP_SOURCE"},{"cost":"UNTAP_OBJECTS","count":{"LITERAL":1},
            "selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_LAND"},
                {"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}]}}]),
        json!({"mana":"{C}","made":"UNTAPPED_LAND"}),
    );
    assert!(!refused("Artifact", untap));
    assert!(!refused("Artifact", named.clone()));
    let (mut w, _) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, id, named);
    let w = act(&w, use_of(id, "test.tap"));
    assert_eq!(pool(&w), [ManaType::White]);
}

/// REQ-CAST-001. CR 602.2b, 607.2a. Mana that was noted, only for the last card that was linked.
#[test]
fn req_cast_001_noted_mana() {
    let mut abilities = maker(
        json!([{"cost":"TAP_SOURCE"}]),
        json!({"mana":"{C}","made":"AS_NOTED"}),
    );
    abilities[0]["abilityId"] = json!("test.make");
    let note = activated(
        "test.note",
        json!([{"cost":"PAY_MANA","mana":"{1}"}]),
        json!([native("native.mana.note_spent", json!({}))]),
    );
    abilities.as_array_mut().unwrap().push(note[0].clone());
    assert!(!refused("Artifact", abilities.clone()));
    let mut last = abilities.clone();
    last[0]["effect"][0]["params"]["onlyLastLinked"] = json!("test.link");
    last[0]["linkIds"] = json!(["test.link"]);
    assert!(!refused("Artifact", last));
    let (mut w, _) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, id, abilities);
    add_mana(&mut w, ManaType::Red, 1);
    let mut w = act(&w, use_of(id, "test.note"));
    resolve(&mut w);
    let w = act(&w, use_of(id, "test.make"));
    assert_eq!(pool(&w), [ManaType::Red]);
}

/// REQ-CAST-001. CR 601.2f, 602.2b. Life for each mana ability, and a sacrifice for each symbol.
#[test]
fn req_cast_001_surcharges_on_activations() {
    let more = |params: Value, cost: Value| {
        let mut law = json!({"type":"RULE","kind":"COST_INCREASE","activationOnly":true,
            "players":{"players":"ALL_PLAYERS"},"cost":cost});
        for (key, value) in params.as_object().unwrap() {
            law[key] = value.clone();
        }
        rule(law)
    };
    let taps = more(
        json!({"manaAbilitiesOnly":true}),
        json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]),
    );
    let symbols = more(
        json!({"perOwnSymbol":"{B}"}),
        json!([sacrifice(exactly(1))]),
    );
    assert!(!refused("Enchantment", taps.clone()));
    assert!(!refused("Enchantment", symbols.clone()));
    let (mut w, _) = main_phase();
    let law = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, law, taps);
    set(&mut w, id, tap_for("{G}"));
    let before = life(&w, P1);
    let after = act(&w, use_of(id, "test.tap"));
    assert_eq!((life(&after, P1), pool(&after).len()), (before - 1, 1));
    set(&mut w, law, symbols);
    let priced = json!([{"cost":"PAY_MANA","mana":"{B}{B}"}]);
    set(&mut w, id, activated("test.act", priced, gain(exactly(1))));
    for _ in 0..3 {
        put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    }
    add_mana(&mut w, ManaType::Black, 2);
    let here = |w: &World| w.permanents.ids().len();
    let after = act(&w, use_of(id, "test.act"));
    assert_eq!(here(&after) + 2, here(&w));
}

/// REQ-CAST-001. CR 106.4, 605.3a. Lands of others can be tapped for spells, and mana that is lost
/// costs life.
#[test]
fn req_cast_001_lands_of_others_and_lost_mana() {
    let lands = json!({"zones":["BATTLEFIELD"],"pred":"IS_LAND"});
    let borrow = json!({"type":"RULE","kind":"MANA_RULE","action":"TAP_OTHERS_FOR_SPELLS",
        "players":me(),"objects":lands});
    let burn = json!({"type":"RULE","kind":"MANA_RULE","action":"LOST_COSTS_LIFE",
        "players":{"players":"ALL_PLAYERS"}});
    assert!(!refused("Enchantment", rule(borrow.clone())));
    assert!(!refused("Enchantment", rule(burn.clone())));
    let (mut w, source) = main_phase();
    let land = put(&mut w, P2, ZoneKind::Battlefield, "Land");
    set(&mut w, land, tap_for("{G}"));
    let listed = |w: &World| w.mana_abilities(P1).iter().any(|(id, _)| *id == land);
    assert!(!listed(&w));
    run(&mut w, source, resolved(borrow));
    live(&mut w);
    assert!(listed(&w));
    let w = act(&w, use_of(land, "test.tap"));
    let unit = &w.mana_pool(P1).units()[0];
    assert!(unit.allowed_for(&crate::mana::SpendPurpose::new(["spell"])));
    assert!(!unit.allowed_for(&crate::mana::SpendPurpose::new(["ability"])));
    let mut w = w;
    set(&mut w, source, rule(burn));
    let before = life(&w, P1);
    w.empty_mana_pools().unwrap();
    assert_eq!(life(&w, P1), before - 1);
}

/// REQ-CAST-001. CR 107.4f, 118.9. Each symbol of a color can be paid with 2 life.
#[test]
fn req_cast_001_life_for_the_symbols_of_a_color() {
    let law = rule(
        json!({"type":"RULE","kind":"MANA_RULE","action":"PAY_LIFE_FOR_COLOR",
        "mana":"{B}","players":me()}),
    );
    assert!(!refused("Enchantment", law.clone()));
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{B}{B}");
    assert!(!offers(&w, card, "NORMAL"));
    set(&mut w, source, law);
    assert!(offers(&w, card, "NORMAL"));
    let before = life(&w, P1);
    let w = act(&w, cast_of(card, 0, "NORMAL"));
    assert_eq!(life(&w, P1), before - 4);
}

/// REQ-CAST-001. CR 113.10, 609.4b. Mana as any color only for abilities gained from others.
#[test]
fn req_cast_001_spending_for_borrowed_abilities() {
    let law = rule(json!({"type":"RULE","kind":"MANA_RULE","action":"SPEND_AS",
        "as":"ANY_COLOR","borrowedOnly":true,"players":me()}));
    assert!(!refused("Enchantment", law.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, law);
    let entry = w
        .play
        .rules
        .applying(RuleKind::ManaRule, P1)
        .next()
        .unwrap();
    assert!(super::cost_laws::spends_on(
        entry,
        Some("acquired.7.test.act")
    ));
    assert!(!super::cost_laws::spends_on(entry, Some("test.act")));
    assert!(!super::cost_laws::spends_on(entry, None));
}

/// REQ-EVENT-001. CR 106.3, 605.1a. A trigger that counts the mana of a mana ability.
#[test]
fn req_event_001_mana_that_an_ability_made() {
    let mut abilities = tap_for("{G}{G}");
    let grows = json!([{"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"+1/+1",
        "count":{"MEMORY":"event.amount"}}]);
    abilities.as_array_mut().unwrap().push(json!({
        "kind":"TRIGGERED","abilityId":"test.grow","effect":grows,"limit":{"perTurn":1},
        "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","subject":{"ref":"SELF"},
            "filters":{"manaAbility":true},"bind":{"amount":"$eventAmount"}}}}));
    assert!(!refused("Creature", abilities.clone()));
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(&mut w, source, abilities);
    let w = act(&w, use_of(source, "test.tap"));
    assert_eq!(triggered(&w), 1);
}

/// REQ-CAST-001. CR 605.4a. One more mana of a type that the land made, for each of a count.
#[test]
fn req_cast_001_counted_mana_of_the_produced_type() {
    let modes: Vec<_> = ["{W}", "{U}", "{B}", "{R}", "{G}", "{C}"]
        .into_iter()
        .map(|mana| {
            let count = json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"IS_LAND"},{"op":"NOT","condition":{"pred":"SAME_AS","ref":"BOUND",
                    "var":"$triggerSubject"}}]}});
            json!({"id":mana,"effect":[made(json!({"mana":mana,"amount":count,
                "player":{"ref":"THAT_PLAYER"}}))]})
        })
        .collect();
    let ability = json!([{"kind":"TRIGGERED","abilityId":"test.more","isManaAbility":true,
        "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED",
            "subject":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},
            "filters":{"tappedForMana":true,"matchProducedType":true}}},
        "effect":[{"op":"CHOOSE_MODE","chooser":{"ref":"THAT_PLAYER"},"min":1,"max":1,
            "modes":modes}]}]);
    assert!(!refused("Enchantment", ability.clone()));
    let (mut w, source) = main_phase();
    let others = w.permanents.ids().into_iter().filter(|id| {
        let view = crate::interp::InterpEnv::object(&w, *id).unwrap();
        view.characteristics.card_types.contains("Land")
    });
    let others = others.count();
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    set(&mut w, land, tap_for("{G}"));
    set(&mut w, source, ability);
    let w = act(&w, use_of(land, "test.tap"));
    assert_eq!(pool(&w), vec![ManaType::Green; 1 + others]);
}

/// REQ-CAST-001. CR 106.6, 107.4b. Mana that can't pay generic costs.
#[test]
fn req_cast_001_mana_that_is_not_generic() {
    let ability = maker(
        json!([{"cost":"TAP_SOURCE"}]),
        json!({"mana":"{W}{G}","notGeneric":true}),
    );
    assert!(!refused("Land", ability.clone()));
    let (mut w, _) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    set(&mut w, land, ability);
    let w = act(&w, use_of(land, "test.tap"));
    let plan = |generic, green, purpose: &[&str]| {
        let cost = crate::mana::ManaComponent {
            generic,
            green,
            ..Default::default()
        };
        let purpose = crate::mana::SpendPurpose::new(purpose.iter().copied());
        crate::mana::plan_payment(w.mana_pool(P1), &cost, &purpose).is_some()
    };
    assert!(plan(0, 1, &["spell"]));
    assert!(!plan(1, 0, &["spell"]) && !plan(1, 1, &["spell"]));
    assert!(!plan(0, 2, &["spell"]));
    assert!(plan(0, 2, &["spell", "spend-as:any-color"]));
    assert!(!plan(1, 1, &["spell", "spend-as:any-color"]));
}

fn law_of_x(more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":"PROHIBITION","action":"CAST",
        "objects":{"ref":"SELF"}});
    for (key, value) in more.as_object().unwrap() {
        law[key] = value.clone();
    }
    json!([{"kind":"STATIC","abilityId":"test.x","functionsIn":["STACK"],"effects":[law]}])
}

/// REQ-CAST-001. CR 107.3a. Different colors pay for X.
#[test]
fn req_cast_001_different_colors_for_x() {
    let law = law_of_x(json!({"xOnly":"EACH_COLOR_ONCE"}));
    assert!(!refused("Creature", law.clone()));
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, card, law);
    cost(&mut w, card, "{X}{1}");
    add_mana(&mut w, ManaType::Red, 2);
    add_mana(&mut w, ManaType::Colorless, 1);
    add_mana(&mut w, ManaType::Blue, 1);
    // The default is to pay if the mana suffices, and to take the spell back otherwise.
    let cast = |x| {
        act_with(&w, cast_of(card, 0, "NORMAL"), move |q| {
            matches!(q.payload, ChoicePayload::ChooseCostsAndX { .. })
                .then(|| costs(Some(x), vec![]))
        })
    };
    assert_eq!(cast(2).play.stack.len(), 1);
    assert_eq!(cast(3).play.stack.len(), 0, "only two colors are there");
}

/// REQ-CAST-001. CR 107.3a, 702.33a. The X of a kicker can't be 0 if the spell is kicked.
#[test]
fn req_cast_001_least_x_of_a_kicker() {
    let mut abilities = law_of_x(json!({"xMin":1,"ifAdditional":"KICKER"}));
    abilities
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"KEYWORD","abilityId":"test.kick",
        "keyword":"KICKER","params":{"cost":[{"cost":"PAY_MANA","mana":"{X}"}]}}));
    assert!(!refused("Creature", abilities.clone()));
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, card, abilities);
    cost(&mut w, card, "{0}");
    add_mana(&mut w, ManaType::Red, 2);
    let cast = |x, kicks: Vec<u32>| {
        let after = act_with(&w, cast_of(card, 0, "NORMAL"), paying(Some(x), kicks));
        after.play.stack.len()
    };
    assert_eq!(cast(0, vec![]), 1);
    assert_eq!(cast(0, vec![0]), 0);
    assert_eq!(cast(1, vec![0]), 1);
}

/// REQ-CAST-001. CR 601.2c, 701.59a. Evidence for the mana value of the target.
#[test]
fn req_cast_001_evidence_that_the_targets_count() {
    let value = json!({"ATTR":{"ref":"TARGET","slot":0,"attr":"MANA_VALUE"}});
    let mut price = additional(
        "test.evidence",
        json!({"cost":[{"cost":"COLLECT_EVIDENCE","n":value}]}),
    );
    price["effects"][0]["optional"] = json!(false);
    let spell = json!([price, {"kind":"SPELL","abilityId":"test.spell",
        "targets":[{"slot":0,"min":1,"max":1,"selector":creatures()}],
        "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]);
    assert!(!refused("Instant", spell.clone()));
    let (mut w, source) = main_phase();
    cost(&mut w, source, "{3}");
    let card = put(&mut w, P1, ZoneKind::Hand, "Instant");
    set(&mut w, card, spell);
    cost(&mut w, card, "{0}");
    let buried = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let cast = |w: &World| act(w, cast_of(card, 0, "NORMAL")).play.stack.len();
    cost(&mut w, buried, "{2}");
    assert_eq!(cast(&w), 0);
    cost(&mut w, buried, "{4}");
    assert_eq!(cast(&w), 1);
}

/// REQ-CAST-001. CR 118.8, 601.2b. A lower price for each counter removed, and exactly one of three
/// additional costs.
#[test]
fn req_cast_001_counters_removed_and_one_of_three_costs() {
    let price = additional(
        "test.unit",
        json!({"perObjectReduction":2,"cost":[{"cost":"REMOVE_SELECTED_COUNTERS",
            "from":creatures(),"kind":"+1/+1","amount":{"LITERAL":1},"among":true}]}),
    );
    assert!(!refused("Instant", json!([price.clone()])));
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Instant");
    let spell = json!({"kind":"SPELL","abilityId":"test.spell","effect":gain(exactly(1))});
    set(&mut w, card, json!([price, spell]));
    cost(&mut w, card, "{4}");
    assert!(!offers(&w, card, "NORMAL"));
    run(
        &mut w,
        source,
        json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"+1/+1","count":exactly(2)}),
    );
    live(&mut w);
    let after = act_with(&w, cast_of(card, 0, "NORMAL"), paying(None, vec![0, 1]));
    assert_eq!(after.play.stack.len(), 1);
    assert_eq!(after.events.markers().counter(source, "+1/+1"), 0);

    let any = json!({"zones":["HAND"],"pred":"OWNED_BY","player":me()});
    let ways = [
        sacrifice(exactly(1)),
        json!({"cost":"DISCARD","selector":any,"count":{"LITERAL":1}}),
        json!({"cost":"PAY_LIFE","amount":{"LITERAL":4}}),
    ];
    let mut all: Vec<_> = (0..)
        .zip(ways)
        .map(|(i, way)| {
            let more = json!({"exactlyOneOf":"test.price","cost":[way]});
            additional(&format!("test.way{i}"), more)
        })
        .collect();
    all.push(json!({"kind":"SPELL","abilityId":"test.spell","effect":gain(exactly(1))}));
    assert!(!refused("Instant", json!(all)));
    set(&mut w, card, json!(all));
    cost(&mut w, card, "{0}");
    let cast = |picks: Vec<u32>| {
        act_with(&w, cast_of(card, 0, "NORMAL"), paying(None, picks))
            .play
            .stack
            .len()
    };
    assert_eq!(cast(vec![2]), 1);
    assert_eq!((cast(vec![]), cast(vec![0, 2])), (0, 0));
}

/// REQ-CAST-001. CR 107.3a, 118.3. X is the mana value of the permanent that is sacrificed.
#[test]
fn req_cast_001_mana_value_of_the_sacrificed_permanent() {
    let paid = json!([{"cost":"SACRIFICE","count":{"LITERAL":1},"selector":{
        "zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"MANA_VALUE","cmp":"EQ","value":"X"}]}}]);
    let ability = activated("test.act", paid, gain(json!("X")));
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, source) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, id, ability);
    cost(&mut w, source, "{3}");
    let before = life(&w, P1);
    let mut w = act_with(&w, use_of(id, "test.act"), paying(Some(3), vec![]));
    assert!(w.permanents.get(source).is_none());
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 3);
}

/// REQ-DSL-015. CR 105.2, 118.3. The cards that are revealed have a color in common.
#[test]
fn req_dsl_015_cost_paid_by_cards_of_one_color() {
    let cards = json!({"zones":["HAND"],"pred":"OWNED_BY","player":me()});
    let ability = activated(
        "test.act",
        json!([{"cost":"REVEAL","selector":cards,"count":{"LITERAL":2},"group":"SHARED_COLOR"}]),
        gain(exactly(1)),
    );
    assert!(!refused("Artifact", ability.clone()));
    for (second, payable) in [("{G}", true), ("{R}", false)] {
        let (mut w, source) = main_phase();
        for id in w.zones.contents(ZoneId::Hand(P1)) {
            cost(&mut w, id, "{1}");
        }
        for mana in ["{G}", second] {
            let id = put(&mut w, P1, ZoneKind::Hand, "Creature");
            cost(&mut w, id, mana);
        }
        set(&mut w, source, ability.clone());
        let offered = w.priority_actions(P1).contains(&use_of(source, "test.act"));
        assert_eq!(offered, payable);
    }
}

/// REQ-CAST-001. CR 601.2f, 601.3. A permission with a price for each of a count.
#[test]
fn req_cast_001_counted_price_of_a_permission() {
    let law = json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","players":me(),
        "zone":"GRAVEYARD","objects":{"zones":["GRAVEYARD"],"pred":"IS_CREATURE"},
        "additionalCost":[{"cost":"PAY_MANA","mana":"{1}"}],
        "additionalTimes":{"COUNT":{"zones":["GRAVEYARD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}});
    assert!(!refused("Enchantment", rule(law.clone())));
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    cost(&mut w, card, "{0}");
    set(&mut w, source, rule(law));
    assert!(offers(&w, card, "NORMAL"));
    put(&mut w, P1, ZoneKind::Graveyard, "Artifact");
    put(&mut w, P1, ZoneKind::Graveyard, "Artifact");
    add_mana(&mut w, ManaType::Red, 1);
    assert!(!offers(&w, card, "NORMAL"));
    add_mana(&mut w, ManaType::Red, 1);
    assert!(offers(&w, card, "NORMAL"));
}

/// REQ-CAST-001. CR 107.4e. Mana equal to a mana cost.
#[test]
fn req_cast_001_mana_of_a_mana_cost() {
    let step = native("native.mana.add_cost_of", json!({"object":{"ref":"SELF"}}));
    let ability = activated("test.act", json!([{"cost":"TAP_SOURCE"}]), json!([step]));
    assert!(!refused("Artifact", ability));
    let (mut w, source) = main_phase();
    cost(&mut w, source, "{X}{2}{R/G}{U}");
    run(&mut w, source, step);
    let two = [ManaType::Colorless; 2];
    assert_eq!(
        pool(&w),
        [&two[..], &[ManaType::Red, ManaType::Blue]].concat()
    );
}

/// REQ-CAST-001. CR 116.2d. A player pays to ignore a static ability for the rest of the turn.
#[test]
fn req_cast_001_paying_to_ignore_a_static_ability() {
    let offer = json!({"type":"RULE","kind":"ZONE_RULE","action":"PAY_TO_IGNORE",
        "players":me(),"named":"test.lock","cost":[sacrifice(exactly(1))]});
    assert!(!refused("Enchantment", rule(offer.clone())));
    let (mut w, source) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, id, rule(offer));
    let ignored = |w: &World| {
        let key = json!({"MEMORY":"source.ignoredThisTurn.test.lock"});
        let ast: ValueExpressionAST = serde_json::from_value(key).unwrap();
        let ctx = super::environment::context(P1, id);
        crate::interp::eval_value(w, &ctx, &ast).unwrap()
    };
    assert_eq!(ignored(&w), 0);
    let specials = w.special_candidates(P1);
    assert!(specials.iter().any(|s| s.object == id));
    let action = ChoiceResponse::SpecialAction {
        object: id,
        kind: super::specials::IGNORE.into(),
    };
    let w = act(&w, action);
    assert_eq!(ignored(&w), 1);
    assert!(w.permanents.get(source).is_none());
    assert!(!w.special_candidates(P1).iter().any(|s| s.object == id));
}

/// REQ-CAST-001. CR 101.4, 701.21a. The greatest creature of each player goes unless it is paid for.
#[test]
fn req_cast_001_sacrifice_unless_its_mana_cost_is_paid() {
    let step = native(
        "native.action.sacrifice_unless_paid",
        json!({"players":{"players":"ALL_PLAYERS"},"objects":creatures(),
            "greatest":"MANA_VALUE"}),
    );
    let (mut w, source) = main_phase();
    let ability = activated("test.act", json!([{"cost":"TAP_SOURCE"}]), json!([step]));
    assert!(!refused("Artifact", ability));
    cost(&mut w, source, "{1}");
    let large = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    cost(&mut w, large, "{3}");
    let theirs = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    cost(&mut w, theirs, "{2}");
    run(&mut w, source, step);
    let here = |id| w.permanents.get(id).is_some();
    assert!(here(source) && !here(large) && !here(theirs));
}

/// REQ-EVENT-001. CR 702.24a. The mana that a cumulative upkeep took, by its types.
#[test]
fn req_event_001_mana_spent_on_a_cumulative_upkeep() {
    let bound = json!({"mana.{B}":"$eventAmount","mana.{R}":"$eventAmount"});
    let ability = json!([{"kind":"TRIGGERED","abilityId":"test.paid",
        "trigger":{"mode":"EVENT","event":{"kind":"CUMULATIVE_UPKEEP_PAID",
            "subject":{"ref":"SELF"},"bind":bound}},
        "effect":gain(json!({"MEMORY":"event.amount"}))}]);
    assert!(!refused("Creature", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    let mut event = crate::triggers::TriggerEvent::new(vec![EventKind::CumulativeUpkeepPaid])
        .with_player(P1)
        .with_object(Some(source), Some(source));
    for (key, n) in [("mana.{B}", 1), ("mana.{R}", 2), ("mana.{G}", 4)] {
        let n = crate::triggers::EventField::Value(fineprint_dsl::ability::FilterValue::Int(n));
        event = event.with_field(key, n);
    }
    w.detect_events(&[event]).unwrap();
    let before = life(&w, P1);
    w.stack_waiting(&[P1, P2], &mut ChoiceContext::auto_default())
        .unwrap();
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 3);
}

/// REQ-ING-008. What play would never read is refused.
#[test]
fn req_ing_008_malformed_rules_about_mana_and_costs() {
    let tap = || json!([{"cost":"TAP_SOURCE"}]);
    for params in [
        json!({"mana":"{C}","made":"COLOR_FOR_EACH_COUNTER"}),
        json!({"mana":"{C}","made":"X_OF_ONE_COLOR"}),
        json!({"mana":"{C}","made":"UNTAPPED_LAND"}),
        json!({"mana":"{C}","made":"AS_NOTED","onlyLastLinked":""}),
        json!({"mana":"{C}","made":"CHOSEN_PLAYERS_COLOR","gainLife":true}),
        json!({"mana":"{G}","notGeneric":false}),
        json!({"mana":"{G}","notGeneric":true,"spellBenefit":"uncounterable"}),
    ] {
        assert!(
            refused("Artifact", maker(tap(), params.clone())),
            "{params}"
        );
    }
    let life = json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]);
    for law in [
        json!({"kind":"COST_INCREASE","manaAbilitiesOnly":true,"cost":life}),
        json!({"kind":"COST_INCREASE","activationOnly":true,"perOwnSymbol":"{C}","cost":life}),
        json!({"kind":"MANA_RULE","action":"TAP_OTHERS_FOR_SPELLS"}),
        json!({"kind":"MANA_RULE","action":"PAY_LIFE_FOR_COLOR","mana":"{C}"}),
        json!({"kind":"MANA_RULE","action":"LOST_COSTS_LIFE","mana":"{B}"}),
        json!({"kind":"MANA_RULE","action":"SPEND_AS","as":"ANY_COLOR","borrowedOnly":false}),
        json!({"kind":"ZONE_RULE","action":"PAY_TO_IGNORE","cost":life}),
        json!({"kind":"ZONE_RULE","action":"PAY_TO_IGNORE","named":"test.lock"}),
        json!({"kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD",
            "additionalTimes":{"LITERAL":2}}),
    ] {
        let mut law = law;
        law["type"] = json!("RULE");
        law["players"] = me();
        assert!(refused("Enchantment", rule(law.clone())), "{law}");
    }
    for more in [
        json!({"xOnly":"EACH_COLOR_TWICE"}),
        json!({"xMin":1,"ifAdditional":""}),
        json!({"ifAdditional":"KICKER","xMax":{"LITERAL":1}}),
    ] {
        assert!(refused("Creature", law_of_x(more.clone())), "{more}");
    }
}
