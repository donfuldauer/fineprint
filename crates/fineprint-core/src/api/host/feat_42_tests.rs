// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Costs with a condition on all objects that pay them, what a cost leaves for the effect, and
//! permissions, bans, prices and events around paying (REQ-CAST-001, REQ-DSL-015). Synthetic
//! cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::interp::{EvalContext, InterpEnv};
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

fn can_cast(w: &World, object: ObjectId, mode: &str) -> bool {
    w.priority_actions(P1).contains(&cast_of(object, 0, mode))
}

fn zone_of(w: &World, object: ObjectId) -> Option<ZoneId> {
    w.zones.object(object).map(|o| o.zone)
}

/// REQ-DSL-015. CR 118.3, 201.2a, 404.2. All objects that pay have one name, different names, or
/// one graveyard.
#[test]
fn req_dsl_015_costs_paid_by_a_group() {
    let price = |group: &str| {
        json!([{"cost":"SACRIFICE","selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"CONTROLLED_BY","player":me()},
                {"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}]},
            "count":{"LITERAL":2},"group":group}])
    };
    let ability = |group: &str| activated(price(group), json!([gain(json!({"LITERAL":1}))]));
    assert!(!refused("Creature", ability("SHARED_NAME")));
    assert!(!refused("Creature", ability("DIFFERENT_NAMES")));
    for (group, renamed, payable) in [
        ("SHARED_NAME", false, true),
        ("SHARED_NAME", true, false),
        ("DIFFERENT_NAMES", false, false),
        ("DIFFERENT_NAMES", true, true),
    ] {
        let (mut w, source) = main_phase();
        let one = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        let two = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        if renamed {
            face(&mut w, two).name = "Test Other".into();
        }
        set(&mut w, source, ability(group));
        assert_eq!(can_activate(&w, source), payable, "{group} {renamed}");
        if payable {
            let w = act(&w, activation(source));
            assert!(w.permanents.get(one).is_none() && w.permanents.get(two).is_none());
        }
    }
    let exile = json!([{"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD",
        "selector":{"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":{"players":"ALL_PLAYERS"}},
        "count":{"LITERAL":2},"group":"SAME_GRAVEYARD"}]);
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        activated(exile, json!([gain(json!({"LITERAL":1}))])),
    );
    put(&mut w, P1, ZoneKind::Graveyard, "Artifact");
    let theirs = put(&mut w, P2, ZoneKind::Graveyard, "Artifact");
    assert!(!can_activate(&w, source));
    let more = put(&mut w, P2, ZoneKind::Graveyard, "Artifact");
    assert!(can_activate(&w, source));
    let w = act(&w, activation(source));
    assert!(w.zones.contents(ZoneId::Graveyard(P2)).is_empty());
    assert_eq!(w.zones.contents(ZoneId::Graveyard(P1)).len(), 1);
    assert!(w.zones.object(theirs).is_none() && w.zones.object(more).is_none());
}

/// REQ-DSL-015. CR 118.3. Any number of creatures with a total power are tapped.
#[test]
fn req_dsl_015_tapping_a_total_power() {
    let ability = activated(
        json!([{"cost":"TAP_OBJECTS","selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"CONTROLLED_BY","player":me()},
            {"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}]},"minTotalPower":{"LITERAL":4}}]),
        json!([gain(json!({"LITERAL":1}))]),
    );
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, source, ability);
    let mine: Vec<_> = w
        .permanents
        .ids()
        .into_iter()
        .filter(|&id| id != source && w.live_controller(id) == Some(P1))
        .collect();
    let power = |w: &World, id| InterpEnv::object(w, id).and_then(|o| o.power).unwrap_or(0);
    let start: i64 = mine.iter().map(|&id| power(&w, id)).sum();
    assert!(start < 4 && !can_activate(&w, source));
    let one = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let two = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    assert!(can_activate(&w, source));
    let w = act(&w, activation(source));
    let tapped = |id| w.permanents.get(id).unwrap().status().tapped;
    assert!(tapped(one) && tapped(two));
}

/// REQ-DSL-015. CR 608.2h. The effect asks for what was returned, discarded or sacrificed.
#[test]
fn req_dsl_015_what_a_cost_leaves_for_the_effect() {
    let back = activated(
        json!([{"cost":"RETURN_TO_HAND","selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"CONTROLLED_BY","player":me()},
            {"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}]}}]),
        json!([gain(json!({"MEMORY":"cost.object.returned.manaValue"}))]),
    );
    assert!(!refused("Creature", back.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, back);
    let item = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    cost(&mut w, item, "{3}");
    let before = life(&w, P1);
    let mut w = act(&w, activation(source));
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 3);

    let discard = activated(
        json!([{"cost":"DISCARD","selector":of("HAND","OWNED_BY"),"count":{"LITERAL":2}}]),
        json!([gain(
            json!({"MEMORY":"cost.object.discarded.totalManaValue"})
        )]),
    );
    assert!(!refused("Creature", discard.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, discard);
    for id in w.zones.contents(ZoneId::Hand(P1)) {
        w.move_card(id, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
    }
    for mana in ["{2}", "{3}"] {
        let card = put(&mut w, P1, ZoneKind::Hand, "Artifact");
        cost(&mut w, card, mana);
    }
    let before = life(&w, P1);
    let mut w = act(&w, activation(source));
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 5);
}

/// REQ-CAST-001. CR 602.5. The window ends with the ending phase of the player's own turn.
#[test]
fn req_cast_001_activation_before_the_end_of_the_own_turn() {
    let mut ability = activated(
        json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]),
        json!([gain(json!({"LITERAL":1}))]),
    );
    ability[0]["timing"] = json!("YOUR_TURN_BEFORE_END");
    assert!(!refused("Creature", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    assert!(can_activate(&w, source));
    w.begin_phase(Phase::Ending).unwrap();
    assert!(!can_activate(&w, source));
}

/// REQ-CAST-001. CR 105.1, 602.2b. The ability counts the colors of the mana that paid for it.
#[test]
fn req_cast_001_colors_spent_on_an_activation() {
    let ability = activated(
        json!([{"cost":"PAY_MANA","mana":"{3}"}]),
        json!([gain(json!({"MEMORY":"activation.colorsSpent"}))]),
    );
    assert!(!refused("Creature", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    for kind in [ManaType::Red, ManaType::Green, ManaType::Colorless] {
        add_mana(&mut w, kind, 1);
    }
    let before = life(&w, P1);
    let mut w = act(&w, activation(source));
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 2);
}

/// REQ-DSL-015. CR 602.2b, 107.3. A trigger asks where the source was and whether the cost has {X}.
#[test]
fn req_dsl_015_filters_of_activations() {
    let watch = |filters: Value| {
        json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT",
            "event":{"kind":"ACTIVATED","filters":filters}},"effect":[gain(json!({"LITERAL":1}))]}])
    };
    for (filters, heard) in [
        (json!({"sourceZone":"GRAVEYARD"}), 1),
        (json!({"sourceZone":"BATTLEFIELD"}), 0),
        (json!({"costHasX":false}), 1),
        (json!({"costHasX":true}), 0),
    ] {
        assert!(!refused("Creature", watch(filters.clone())));
        let (mut w, source) = main_phase();
        set(&mut w, source, watch(filters.clone()));
        let card = put(&mut w, P1, ZoneKind::Graveyard, "Artifact");
        let mut ability = activated(
            json!([{"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":{"ref":"SELF"},
                "count":{"LITERAL":1}}]),
            json!([gain(json!({"LITERAL":1}))]),
        );
        ability[0]["functionsIn"] = json!(["GRAVEYARD"]);
        set(&mut w, card, ability);
        let before = w.play.waiting.len() + w.play.stack.len();
        let w = act(&w, activation(card));
        let after = w.play.waiting.len() + w.play.stack.len();
        assert_eq!(after - before, 1 + heard, "{filters}");
    }
    let teamwork = json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT",
        "event":{"kind":"TAPPED","filters":{"forCost":"TEAMWORK"}}},
        "effect":[gain(json!({"LITERAL":1}))]}]);
    assert!(!refused("Creature", teamwork.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, teamwork);
    let tap = json!({"op":"TAP_OR_UNTAP","objects":{"ref":"SELF"},"action":"TAP"});
    run(&mut w, source, tap);
    assert!(w.play.waiting.is_empty());
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let watch = json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT",
        "event":{"kind":"TAPPED","filters":{"forCost":"TEAMWORK"}}},
        "effect":[gain(json!({"LITERAL":1}))]}]);
    set(&mut w, source, watch);
    w.pay_teamwork(&mut ChoiceContext::auto_default(), P1, source, 2)
        .unwrap();
    assert!(!w.play.waiting.is_empty());
}

/// REQ-CAST-001. CR 605.1a, 119.1. The ability adds as much mana as its controller has life.
#[test]
fn req_cast_001_mana_for_each_point_of_life() {
    let mut ability = activated(
        json!([{"cost":"TAP_SOURCE"}]),
        json!([{"op":"REPEAT","times":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}},
            "body":[mana(json!({"mana":"{G}"}))]}]),
    );
    ability[0]["isManaAbility"] = json!(true);
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, source, ability);
    let n = usize::try_from(life(&w, P1)).unwrap();
    w.activate_mana_ability(P1, source, "test.act").unwrap();
    assert_eq!(w.mana_pool_mut(P1).units().len(), n);
}

/// REQ-DSL-015. CR 702.119a. A keyword of others takes its cost from the mana cost of the card.
#[test]
fn req_dsl_015_emerge_for_the_mana_cost() {
    let ability = json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR",
        "layer":"6","affected":{"zones":["HAND"],"op":"AND","conditions":[
            {"pred":"OWNED_BY","player":me()},{"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}]},
        "modification":{"op":"ADD_KEYWORD","keyword":"EMERGE","params":{"costFromMana":true}}}]}]);
    assert!(!refused("Creature", ability.clone()));
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{G}");
    add_mana(&mut w, ManaType::Green, 1);
    assert!(!can_cast(&w, card, "EMERGE"));
    set(&mut w, source, ability);
    assert!(can_cast(&w, card, "EMERGE"));
}

fn permission(more: Value) -> Value {
    let mut out = json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD",
        "players":me(),"objects":{"zones":["GRAVEYARD"],"pred":"HAS_CARD_TYPE",
            "value":{"name":"Sorcery"}}});
    let members = out.as_object_mut().unwrap();
    members.extend(more.as_object().unwrap().clone());
    out
}

/// REQ-CAST-001. CR 601.3, 614.1a. A permission without a limit exiles the spell afterwards.
#[test]
fn req_cast_001_permission_that_exiles_the_spell() {
    for exiles in [false, true] {
        let more = if exiles {
            json!({"exileOnGraveyard":true})
        } else {
            json!({})
        };
        assert!(!refused("Creature", rule(permission(more.clone()))));
        let (mut w, source) = main_phase();
        set(&mut w, source, rule(permission(more)));
        let card = put(&mut w, P1, ZoneKind::Graveyard, "Sorcery");
        cost(&mut w, card, "{G}");
        add_mana(&mut w, ManaType::Green, 1);
        let mut w = act(&w, cast_of(card, 0, "NORMAL"));
        assert_eq!(w.play.stack.len(), 1);
        let exiled = w.zones.contents(ZoneId::Exile).len();
        resolve(&mut w);
        let now = w.zones.contents(ZoneId::Exile).len();
        assert_eq!(now - exiled, usize::from(exiles));
        let yard = w.zones.contents(ZoneId::Graveyard(P1)).len();
        assert_eq!(yard, usize::from(!exiles));
    }
}

/// REQ-CAST-001. CR 601.3, 404.2. Any graveyard, or only the top card of the own one.
#[test]
fn req_cast_001_permissions_for_graveyards() {
    let (mut w, source) = main_phase();
    let low = put(&mut w, P1, ZoneKind::Graveyard, "Sorcery");
    let top = put(&mut w, P1, ZoneKind::Graveyard, "Sorcery");
    let theirs = put(&mut w, P2, ZoneKind::Graveyard, "Sorcery");
    for id in [low, top, theirs] {
        cost(&mut w, id, "{G}");
    }
    add_mana(&mut w, ManaType::Green, 1);
    for (more, allowed) in [
        (json!({}), [true, true, false]),
        (json!({"topOnly":true}), [false, true, false]),
        (json!({"anyGraveyard":true}), [true, true, true]),
    ] {
        assert!(!refused("Creature", rule(permission(more.clone()))));
        set(&mut w, source, rule(permission(more.clone())));
        let found = [low, top, theirs].map(|id| can_cast(&w, id, "NORMAL"));
        assert_eq!(found, allowed, "{more}");
    }
    let mut w = act(&w, cast_of(theirs, 0, "NORMAL"));
    assert_eq!(w.play.stack.len(), 1);
    resolve(&mut w);
    assert_eq!(w.zones.contents(ZoneId::Graveyard(P2)).len(), 1);
}

/// REQ-CAST-001. CR 101.2, 605.1a. The ban leaves the life that mana abilities cost alone.
#[test]
fn req_cast_001_ban_on_paying_life_except_for_mana() {
    let ban = |more: bool| {
        let mut out = json!({"type":"RULE","kind":"PROHIBITION","action":"PAY_LIFE","causes":"COSTS",
            "players":{"players":"ALL_PLAYERS"}});
        if more {
            out["exceptManaAbilities"] = json!(true);
        }
        rule(out)
    };
    assert!(!refused("Creature", ban(true)));
    let price = json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]);
    for except in [false, true] {
        let (mut w, source) = main_phase();
        set(&mut w, source, ban(except));
        let other = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        let plain = activated(price.clone(), json!([gain(json!({"LITERAL":1}))]));
        set(&mut w, other, plain);
        assert!(!can_activate(&w, other));
        let mut ability = activated(price.clone(), json!([mana(json!({"mana":"{G}"}))]));
        ability[0]["isManaAbility"] = json!(true);
        set(&mut w, other, ability);
        let paid = w.activate_mana_ability(P1, other, "test.act").is_ok();
        assert_eq!(paid, except);
    }
}

/// REQ-CAST-001. CR 602.2b, 601.2f. The ability costs less by an amount with colored mana.
#[test]
fn req_cast_001_price_of_an_activation_with_colors() {
    let mut ability = activated(
        json!([{"cost":"PAY_MANA","mana":"{4}{B}"}]),
        json!([gain(json!({"LITERAL":1}))]),
    );
    let (mut w, source) = main_phase();
    set(&mut w, source, ability.clone());
    assert!(!can_activate(&w, source));
    ability[0]["activationPrice"] = json!({"op":"REDUCE","mana":"{4}{B}"});
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    assert!(can_activate(&w, source));
    let w = act(&w, activation(source));
    assert_eq!(w.play.stack.len(), 1);
}

/// REQ-DSL-015. CR 701.23b, 202.3. The found cards never add up to more than the limit.
#[test]
fn req_dsl_015_search_with_a_total_mana_value() {
    let search = json!({"op":"SEARCH_LIBRARY","maxTotalManaValue":{"LITERAL":6},"player":me(),
        "selector":{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},"count":{"LITERAL":9},
        "toZone":"BATTLEFIELD"});
    let round = serde_json::to_value(op(search.clone())).unwrap();
    assert_eq!(round, search);
    let (mut w, source) = main_phase();
    let cards = ["{3}", "{3}", "{3}", "{7}"].map(|mana| {
        let id = put(&mut w, P1, ZoneKind::Library, "Artifact");
        cost(&mut w, id, mana);
        id
    });
    let ctx = super::environment::context(P1, source);
    let step = op(search);
    let mut offered = vec![];
    let w = answered(
        &w,
        move |w, c| w.instruction(c, &ctx, &step),
        |q| match &q.payload {
            ChoicePayload::SelectObjectsFromZone { candidates } => {
                offered.push(candidates.len());
                let objects = vec![candidates[0]];
                Some(ChoiceResponse::SubmitObjectSelection { objects })
            }
            _ => None,
        },
    );
    assert_eq!(offered, [3, 2]);
    let left = cards.iter().filter(|&&id| zone_of(&w, id).is_some());
    assert_eq!(left.count(), 2);
}

/// REQ-CAST-001. CR 106.6, 702.136a. The creature spell that the mana pays for gains riot.
#[test]
fn req_cast_001_mana_that_gives_riot() {
    let ability = json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],"effect":[
            mana(json!({"mana":"{G}","player":me(),"spellBenefit":"creature_riot"}))]}]);
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, _) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    set(&mut w, land, ability);
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{G}");
    w.activate_mana_ability(P1, land, "test.tap").unwrap();
    let mut w = act(&w, cast_of(card, 0, "NORMAL"));
    let known = w.permanents.ids();
    live(&mut w);
    for counter in [false, true] {
        let enter = |w: &mut World, c: &mut ChoiceContext<'_>| w.resolve_top(c);
        let w = answered(&w, enter, |q| {
            let offer = matches!(q.payload, ChoicePayload::ChooseOptionalTrigger { .. });
            (offer && counter).then_some(ChoiceResponse::Yes)
        });
        let now = w.permanents.ids();
        let new = *now.iter().find(|id| !known.contains(id)).unwrap();
        let object = InterpEnv::object(&w, new).unwrap();
        assert_eq!(object.keywords.contains("HASTE"), !counter);
        let counters = w.events.markers().counter(new, "+1/+1");
        assert_eq!(counters, i64::from(counter));
    }
}

/// REQ-ING-008. Shapes that play couldn't read are refused as the card is loaded.
#[test]
fn req_ing_008_malformed_costs_and_permissions() {
    let me_filter = of("BATTLEFIELD", "CONTROLLED_BY");
    let effect = || json!([gain(json!({"LITERAL":1}))]);
    for bad in [
        json!({"cost":"SACRIFICE","selector":me_filter,"count":{"LITERAL":1},"group":"SHARED_NAME"}),
        json!({"cost":"SACRIFICE","selector":me_filter,"count":{"LITERAL":2},"group":"OTHER"}),
        json!({"cost":"PAY_LIFE","amount":{"LITERAL":2},"group":"SHARED_NAME"}),
        json!({"cost":"TAP_OBJECTS","selector":me_filter,"minTotalPower":{"LITERAL":0}}),
        json!({"cost":"TAP_OBJECTS","selector":me_filter,"count":{"LITERAL":1},
            "minTotalPower":{"LITERAL":3}}),
    ] {
        assert!(
            refused("Creature", activated(json!([bad]), effect())),
            "{bad}"
        );
    }
    for more in [
        json!({"exileOnGraveyard":1}),
        json!({"anyGraveyard":false}),
        json!({"topOnly":true,"zone":"EXILE"}),
        json!({"anyGraveyard":true,"objects":{"ref":"SELF"}}),
    ] {
        assert!(
            refused("Creature", rule(permission(more.clone()))),
            "{more}"
        );
    }
    let mut ability = activated(json!([{"cost":"PAY_MANA","mana":"{4}"}]), effect());
    for price in [
        json!({"op":"REDUCE"}),
        json!({"op":"REDUCE","mana":"{B}","amount":{"LITERAL":1}}),
    ] {
        ability[0]["activationPrice"] = price;
        assert!(refused("Creature", ability.clone()));
    }
    for event in [
        json!({"kind":"TAPPED","filters":{"forCost":"CREW"}}),
        json!({"kind":"UNTAPPED","filters":{"forCost":"TEAMWORK"}}),
        json!({"kind":"ACTIVATED","filters":{"sourceZone":true}}),
        json!({"kind":"CAST","filters":{"costHasX":true}}),
    ] {
        let watch = json!([{"kind":"TRIGGERED","abilityId":"test.watch",
            "trigger":{"mode":"EVENT","event":event},"effect":effect()}]);
        assert!(refused("Creature", watch));
    }
    let search = json!({"op":"SEARCH_LIBRARY","maxTotalManaValue":{"LITERAL":6},"player":me(),
        "shares":"LAND_TYPE","selector":{"zones":["LIBRARY"]},"count":{"LITERAL":2},"toZone":"HAND"});
    assert!(serde_json::from_value::<Instruction>(search).is_err());
}
