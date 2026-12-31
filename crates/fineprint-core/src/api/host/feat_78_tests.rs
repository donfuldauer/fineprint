// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Entry prices that exile cards, coins and forms, dice and graveyards in costs, life paid from a
//! library, cards that stay revealed, and other single additions (REQ-DSL-015).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::interp::{EvalContext, InterpEnv};
use fineprint_dsl::ability::AbilityAST;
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

fn exactly(amount: i64) -> Value {
    json!({"LITERAL":amount})
}

fn counters(w: &World, id: ObjectId, kind: &str) -> i64 {
    w.events.markers().counter(id, kind)
}

fn keyword(name: &str) -> Value {
    json!({"kind":"KEYWORD","abilityId":format!("test.{name}"),"keyword":name})
}

fn has(w: &World, id: ObjectId, name: &str) -> bool {
    let view = InterpEnv::object(w, id).unwrap();
    view.characteristics
        .abilities
        .iter()
        .any(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == name))
}

fn size(w: &World, id: ObjectId) -> (Option<i64>, Option<i64>) {
    let view = InterpEnv::object(w, id).unwrap();
    (view.power, view.toughness)
}

fn count(w: &World, zone: ZoneId) -> usize {
    w.zones.contents(zone).len()
}

fn entering(change: Value) -> Value {
    json!([{"kind":"REPLACEMENT","abilityId":"test.entry",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},"replaceWith":[change]}])
}

/// Puts the card `id` from a hand onto the battlefield, and gives what it is there, if it is.
fn enter(w: &mut World, id: ObjectId) -> Option<ObjectId> {
    let card = w.zones.object(id).unwrap().card;
    run(
        w,
        id,
        json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"BATTLEFIELD"}),
    );
    live(w);
    let now = w.zones.object_of_card(card).unwrap();
    w.permanents.get(now).is_some().then_some(now)
}

fn price(count: &Value) -> Value {
    json!({"op":"MODIFY_EVENT","set":{"entryPayment":"EXILE_FROM_GRAVEYARD","paymentCount":count,
        "paymentFilter":{"pred":"IS_CREATURE"},"mayDecline":false,
        "counterForEachPaid":"+2/+0,+1/+1,+0/+2"}})
}

/// REQ-EVENT-001. CR 614.12a. Cards are exiled as a creature enters, all or none, and each gives a
/// counter of a chosen kind.
#[test]
fn req_event_001_entry_price_from_the_graveyard() {
    for cards in [1, 2] {
        let (mut w, _) = main_phase();
        let id = put(&mut w, P1, ZoneKind::Hand, "Creature");
        set(&mut w, id, entering(price(&json!(2))));
        for _ in 0..cards {
            put(&mut w, P1, ZoneKind::Graveyard, "Creature");
        }
        let now = enter(&mut w, id);
        assert_eq!(now.is_some(), cards == 2);
        if let Some(now) = now {
            let kinds = ["+2/+0", "+1/+1", "+0/+2"];
            assert_eq!(kinds.iter().map(|k| counters(&w, now, k)).sum::<i64>(), 2);
            assert_eq!(count(&w, ZoneId::Graveyard(P1)), 0);
        } else {
            assert_eq!(count(&w, ZoneId::Graveyard(P1)), 2);
        }
    }
}

/// REQ-EVENT-001. CR 614.12a, 705.1. A coin decides as what a creature enters.
#[test]
fn req_event_001_entry_form_by_a_coin() {
    let form = |id: &str, power: i64, toughness: i64, name: &str| json!({"id":id,"except":{"power":power,"toughness":toughness},"grants":[keyword(name)]});
    let (mut w, _) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let forms = [
        form("heads", 5, 2, "HASTE"),
        form("tails", 2, 5, "DEFENDER"),
    ];
    set(
        &mut w,
        id,
        entering(json!({"op":"ENTER_AS","flipCoin":true,"forms":forms})),
    );
    let now = enter(&mut w, id).unwrap();
    let heads = size(&w, now) == (Some(5), Some(2));
    assert!(heads || size(&w, now) == (Some(2), Some(5)));
    assert_eq!(has(&w, now, "HASTE"), heads);
    assert_eq!(has(&w, now, "DEFENDER"), !heads);
}

/// REQ-CAST-001. CR 601.2h, 706.3. A die is rolled as a cost, and the effect reads the result.
#[test]
fn req_cast_001_die_rolled_as_a_cost() {
    let (mut w, source) = main_phase();
    let effect = gain(json!({"MEMORY":"cost.object.rolled.result"}));
    set(
        &mut w,
        source,
        activated("test.roll", json!([{"cost":"ROLL_DIE","sides":8}]), effect),
    );
    let before = life(&w, P1);
    let mut w = act(&w, use_of(source, "test.roll"));
    assert_eq!(life(&w, P1), before);
    resolve(&mut w);
    assert!((1..=8).contains(&(life(&w, P1) - before)));
}

/// REQ-CAST-001. CR 601.2h. The cards that a cost puts on the bottom of a library are from one
/// graveyard, whose ever it is.
#[test]
fn req_cast_001_cards_of_a_single_graveyard() {
    let price = json!([{"cost":"PUT_IN_LIBRARY","zone":"GRAVEYARD","bottom":true,
        "count":exactly(2),"group":"SAME_GRAVEYARD","selector":{"zones":["GRAVEYARD"],
            "pred":"OWNED_BY","player":{"players":"ALL_PLAYERS"}}}]);
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        activated("test.bury", price, gain(exactly(1))),
    );
    put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    let usable = |w: &World| {
        w.priority_actions(P1)
            .contains(&use_of(source, "test.bury"))
    };
    assert!(!usable(&w));
    put(&mut w, P2, ZoneKind::Graveyard, "Land");
    assert!(usable(&w));
    let library = count(&w, ZoneId::Library(P2));
    let w = act(&w, use_of(source, "test.bury"));
    assert_eq!(count(&w, ZoneId::Library(P2)), library + 2);
    assert_eq!(count(&w, ZoneId::Graveyard(P1)), 1);
}

/// REQ-CORE-004. CR 119.4, 614.1a. Life is paid with cards from the library while it has enough.
#[test]
fn req_core_004_life_paid_from_the_library() {
    let (mut w, source) = main_phase();
    let mut abilities = rule(
        json!({"type":"RULE","kind":"LIFE_RULE","action":"PAY_FROM_LIBRARY",
        "players":me()}),
    );
    let price = json!([{"cost":"PAY_LIFE","amount":exactly(2)}]);
    let paid = activated("test.pay", price, gain(exactly(1)));
    abilities.as_array_mut().unwrap().push(paid[0].clone());
    set(&mut w, source, abilities);
    let (before, library) = (life(&w, P1), count(&w, ZoneId::Library(P1)));
    assert!(library >= 2);
    for n in 1..=library / 2 {
        w = act(&w, use_of(source, "test.pay"));
        assert_eq!(count(&w, ZoneId::Library(P1)), library - 2 * n);
        assert_eq!(life(&w, P1), before);
    }
    let left = count(&w, ZoneId::Library(P1));
    w = act(&w, use_of(source, "test.pay"));
    assert_eq!(count(&w, ZoneId::Library(P1)), left);
    assert_eq!(life(&w, P1), before - 2);
}

/// REQ-EVENT-001. CR 101.2, 111.1. No token of a card type is created that can't enter.
#[test]
fn req_event_001_tokens_that_cannot_enter() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        rule(
            json!({"type":"RULE","kind":"PROHIBITION","action":"ENTER_BATTLEFIELD",
            "objects":{"zones":["HAND"],"pred":"IS_LAND"},"tokenType":"Land"}),
        ),
    );
    let before = w.permanents.ids().len();
    let token = |kind: &str| {
        let mut face = json!({"cardTypes":[kind],"colors":[]});
        if kind == "Creature" {
            (face["power"], face["toughness"]) = (json!(1), json!(1));
        }
        json!({"op":"CREATE_TOKEN","count":exactly(1),"inline":face})
    };
    run(&mut w, source, token("Land"));
    assert_eq!(w.permanents.ids().len(), before);
    run(&mut w, source, token("Creature"));
    assert_eq!(w.permanents.ids().len(), before + 1);
}

/// REQ-DSL-015. CR 406.3, 613.1f. A permanent has the keywords of face-up cards in exile.
#[test]
fn req_dsl_015_keywords_of_exiled_cards() {
    let (mut w, source) = main_phase();
    let cards = json!({"zones":["EXILE"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"HAS_COUNTER","kind":"test","cmp":"GE","value":exactly(1)}]});
    set(
        &mut w,
        source,
        rule(
            json!({"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":{
            "op":"GAIN_KEYWORDS","cards":cards,"keywords":["FLYING","REACH"]}}),
        ),
    );
    let card = put(&mut w, P2, ZoneKind::Exile, "Creature");
    set(&mut w, card, json!([keyword("FLYING"), keyword("HASTE")]));
    assert!(!has(&w, source, "FLYING"));
    run(
        &mut w,
        card,
        json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"test","count":exactly(1)}),
    );
    live(&mut w);
    assert!(has(&w, source, "FLYING"));
    assert!(!has(&w, source, "REACH") && !has(&w, source, "HASTE"));
}

/// REQ-DSL-015. CR 702.82b. A static ability asks whether its permanent devoured a creature.
#[test]
fn req_dsl_015_keywords_after_devouring() {
    let (mut w, source) = main_phase();
    let fly = json!({"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":{
        "op":"ADD_ABILITY","ability":keyword("FLYING")}});
    let law = json!([{"kind":"STATIC","abilityId":"test.rule","effects":[fly],"condition":{
        "pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"devour.devoured"},"rhs":exactly(1)}}]);
    set(&mut w, source, law);
    assert!(!has(&w, source, "FLYING"));
    let devoured = crate::memory::ChoiceValue::Number(1);
    w.memories
        .get_mut_or_default(source)
        .set_choice("devour.devoured", devoured);
    live(&mut w);
    assert!(has(&w, source, "FLYING"));
}

/// REQ-CORE-004. CR 701.20a. A card in a hand stays revealed until the next turn of its owner.
#[test]
fn req_core_004_one_card_stays_revealed() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let other = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![crate::interp::Referent::Object(card)]);
    run_as(
        &mut w,
        &ctx,
        json!({"op":"CREATE_CONTINUOUS_EFFECT",
            "duration":{"kind":"UNTIL_YOUR_NEXT_TURN","player":me()},
            "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"REVEAL_HAND","zone":"HAND",
                "players":me(),"objects":{"ref":"BOUND","var":"$it"}}]}),
    );
    live(&mut w);
    let ruled = |w: &World, id: ObjectId| {
        let until = crate::knowledge::RevealedUntil::Ruled;
        w.play.knowledge.is_revealed_until(&w.zones, id, until)
    };
    assert!(ruled(&w, card) && !ruled(&w, other));
    assert_eq!(
        w.play.knowledge.can_identify(&w.zones, P2, other),
        Ok(false)
    );
    for (turn, player, stays) in [(2, P2, true), (3, P1, false)] {
        w.game.set_active_player(Some(player)).unwrap();
        w.game.set_turn_number(turn);
        w.begin_turn(player).unwrap();
        live(&mut w);
        assert_eq!(ruled(&w, card), stays);
    }
}

/// REQ-EVENT-001. CR 614.1a, 701.20a. A creature that would die goes to the hand of its owner, who
/// plays with it revealed and can't play it until their next turn.
#[test]
fn req_event_001_returned_card_stays_revealed_and_unplayable() {
    let gone = json!({"ref":"BOUND","var":"$replacedObject"});
    let owner = json!({"ref":"OWNER_OF","of":gone});
    let law = |kind: &str, action: &str| json!({"type":"RULE","kind":kind,"action":action,"players":owner,"objects":gone});
    let step = json!({"op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"UNTIL_YOUR_NEXT_TURN","player":owner},
        "effects":[law("ZONE_RULE", "REVEAL_HAND"), law("PROHIBITION", "CAST"),
            law("PROHIBITION", "PLAY_LAND")]});
    let abilities = json!([{"kind":"REPLACEMENT","abilityId":"test.back","match":{
        "event":"ZONE_CHANGE","affected":{"ref":"SELF"},
        "filters":{"from":"BATTLEFIELD","to":"GRAVEYARD"}},"replaceWith":[
        {"op":"MODIFY_EVENT","set":{"to":"HAND"}},{"op":"INSTEAD","instructions":[step]}]}]);
    assert!(!refused("Creature", abilities.clone()));
    let (mut w, _) = main_phase();
    let bird = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    face(&mut w, bird).mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
    set(&mut w, bird, abilities);
    let card = w.zones.object(bird).unwrap().card;
    run(
        &mut w,
        bird,
        json!({"op":"DESTROY","objects":{"ref":"SELF"}}),
    );
    live(&mut w);
    let back = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.zones.object(back).unwrap().zone, ZoneId::Hand(P1));
    let shown = |w: &World| {
        let until = crate::knowledge::RevealedUntil::Ruled;
        w.play.knowledge.is_revealed_until(&w.zones, back, until)
    };
    let cast = ChoiceResponse::InitiateCast {
        object: back,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    assert!(shown(&w));
    assert!(!w.priority_actions(P1).contains(&cast));
    w.game.set_turn_number(3);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    live(&mut w);
    assert!(!shown(&w));
    assert!(w.priority_actions(P1).contains(&cast));
}

/// REQ-EVENT-001. CR 701.20a. A player may reveal the first card they draw each turn, which
/// triggers.
#[test]
fn req_event_001_first_draw_may_be_revealed() {
    let shown = json!([
        {"kind":"STATIC","abilityId":"test.rule","effects":[{"type":"RULE","kind":"ZONE_RULE",
            "action":"REVEAL_FIRST_DRAW","players":me(),"may":true}]},
        {"kind":"TRIGGERED","abilityId":"test.shown","trigger":{"mode":"EVENT","event":{
            "kind":"DRAWN","subject":{"pred":"OWNED_BY","player":me()},
            "filters":{"revealed":true}}},"effect":gain(exactly(1))}]);
    assert!(!refused("Enchantment", shown.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, shown);
    let draws = |yes: bool| {
        answered(
            &w,
            move |w, c| {
                let draw = json!({"op":"DRAW","player":me(),"count":exactly(1)});
                w.instruction(c, &super::environment::context(P1, source), &op(draw))
            },
            move |q| {
                let asked = matches!(q.payload, ChoicePayload::ChooseOptionalTrigger { .. });
                (asked && yes).then_some(ChoiceResponse::Yes)
            },
        )
    };
    assert_eq!(draws(true).play.waiting.len(), 1);
    assert_eq!(draws(false).play.waiting.len(), 0);
}

/// REQ-TURN-003. CR 103.5. A card in the hand lets its player exchange the hand before a mulligan.
#[test]
fn req_turn_003_hand_exchanged_before_a_mulligan() {
    let law = json!([{"kind":"STATIC","abilityId":"test.redraw","functionsIn":["HAND"],"effects":[
        {"type":"RULE","kind":"ZONE_RULE","action":"EXILE_HAND_TO_REDRAW","players":me()}]}]);
    assert!(!refused("Artifact", law.clone()));
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Artifact");
    set(&mut w, card, law);
    let hand = count(&w, ZoneId::Hand(P1));
    let library = count(&w, ZoneId::Library(P1));
    assert!(library >= hand);
    let mut asked = 0;
    let after = answered(
        &w,
        |w, c| w.offer_new_hand(P1, c),
        |_| {
            asked += 1;
            (asked == 1).then_some(ChoiceResponse::Yes)
        },
    );
    assert_eq!(count(&after, ZoneId::Exile), hand);
    assert_eq!(count(&after, ZoneId::Hand(P1)), hand);
    assert_eq!(count(&after, ZoneId::Library(P1)), library - hand);
}

/// REQ-DSL-015. The type that most cards of a library have is noted as a creature enters.
#[test]
fn req_dsl_015_type_most_cards_of_a_library_have() {
    let (mut w, _) = main_phase();
    for ty in ["Elf", "Goblin", "Goblin", "Goblin", "Goblin"] {
        let card = put(&mut w, P2, ZoneKind::Library, "Creature");
        face(&mut w, card).subtypes = vec![ty.into()];
    }
    let id = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let note = json!({"op":"NATIVE_EFFECT","id":"native.note.creature_type","version":1,
        "params":{"libraryOf":{"ref":"EACH_OPPONENT"}}});
    let abilities = entering(json!({"op":"INSTEAD","instructions":[note]}));
    assert!(!refused("Creature", abilities.clone()));
    set(&mut w, id, abilities);
    let now = enter(&mut w, id).unwrap();
    let noted: Vec<String> = w
        .memories
        .get(now)
        .into_iter()
        .flat_map(crate::memory::Memory::choices)
        .map(|(key, _)| key.to_owned())
        .filter(|key| key.starts_with("noted.type."))
        .collect();
    assert_eq!(noted, ["noted.type.Goblin"]);
}

/// REQ-CAST-001. CR 601.2h. What was tapped this turn to pay for abilities of a permanent is
/// remembered until the next turn.
#[test]
fn req_cast_001_creatures_tapped_for_abilities() {
    let (mut w, source) = main_phase();
    let paid = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let idle = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let marked = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
        {"pred":"HAS_COUNTER","kind":"test","cmp":"GE","value":exactly(1)}]});
    let price = json!([{"cost":"TAP_OBJECTS","count":exactly(1),"selector":marked}]);
    run(
        &mut w,
        paid,
        json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"test","count":exactly(1)}),
    );
    let destroy = json!({"op":"DESTROY",
        "objects":{"ref":"REMEMBERED","key":"cost.tappedThisTurn"}});
    // What was tapped is noted only if a card of the match asks for it.
    let mut abilities = activated("test.crew", price, gain(exactly(1)));
    let asks = activated(
        "test.asks",
        json!([{"cost":"TAP_SOURCE"}]),
        json!([destroy]),
    );
    abilities.as_array_mut().unwrap().push(asks[0].clone());
    set(&mut w, source, abilities);
    let mut w = act(&w, use_of(source, "test.crew"));
    let mut later = w.clone();
    run(&mut w, source, destroy.clone());
    assert!(w.permanents.get(paid).is_none() && w.permanents.get(idle).is_some());
    later.game.set_turn_number(2);
    later.begin_turn(P2).unwrap();
    run(&mut later, source, destroy);
    assert!(later.permanents.get(paid).is_some());
}

/// REQ-EVENT-001. CR 614.1e, 702.145c. What a permanent does as it transforms, it does also when
/// day or night turns it over.
#[test]
fn req_event_001_day_turns_a_permanent_over() {
    let (mut w, source) = main_phase();
    let card = w.zones.object(source).unwrap().card;
    let day = json!({"kind":"KEYWORD","abilityId":"test.day","keyword":"DAYBOUND_AND_NIGHTBOUND"});
    let turning = json!({"kind":"REPLACEMENT","abilityId":"test.turn",
        "match":{"event":"TRANSFORMED","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"INSTEAD","instructions":gain(exactly(1))}]});
    {
        let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
        def.layout = fineprint_dsl::card::LayoutBehavior::DfcNonmodal;
        let mut back = def.faces[0].clone();
        back.name = "test.back".into();
        back.face_kind = fineprint_dsl::card::FaceKind::Back;
        back.abilities = serde_json::from_value(json!([day, turning])).unwrap();
        def.faces[0].abilities = serde_json::from_value(json!([day])).unwrap();
        def.faces.truncate(1);
        def.faces.push(back);
    }
    w.play.day_night = Some(crate::designations::DayNight::Night);
    live(&mut w);
    let before = life(&w, P1);
    w.apply_daybound(&mut ChoiceContext::auto_default())
        .unwrap();
    assert!(w.permanents.get(source).unwrap().transformed);
    assert_eq!(life(&w, P1), before + 1);
}

/// REQ-DSL-010. CR 305.1, 601.3. One card in each of the player's turns, from the graveyard or
/// from outside the game.
#[test]
fn req_dsl_010_one_card_from_outside_or_the_graveyard() {
    let grant = |kind: &str, action: &str, zone: Option<&str>, mut objects: Value| {
        let mut law = json!({"type":"RULE","kind":kind,"action":action,"players":me(),
            "onceOnYourTurn":true});
        if let Some(zone) = zone {
            law["zone"] = json!(zone);
            objects["zones"] = json!([zone]);
        }
        law["objects"] = objects;
        law
    };
    let lands = || json!({"pred":"IS_LAND"});
    let law = json!([{"kind":"STATIC","abilityId":"test.grant","effects":[
        grant("CAST_PERMISSION", "CAST", Some("GRAVEYARD"), json!({"pred":"IS_CREATURE"})),
        grant("PLAY_PERMISSION", "PLAY_LAND", Some("GRAVEYARD"), lands()),
        grant("PLAY_PERMISSION", "PLAY_OUTSIDE", None, lands())]}]);
    assert!(!refused("Artifact", law.clone()));
    let (mut w, source) = main_phase();
    let field = put(&mut w, P1, ZoneKind::Graveyard, "Land");
    set(&mut w, source, law);
    assert!(w.outside_offers(P1).is_empty());
    let mut def = defs().remove(0);
    let f = &mut def.faces[0];
    f.card_types = vec!["Land".into()];
    f.subtypes = vec![];
    f.abilities = vec![];
    (f.power, f.toughness) = (None, None);
    def.card_def_id = "test.outside".into();
    Arc::make_mut(&mut w.catalog).insert("test.outside".into(), def);
    w.play.lessons.insert(P1, vec!["test.outside".into()]);
    assert_eq!(w.outside_offers(P1), [source]);
    let land = ChoiceResponse::PlayLand {
        object: field,
        face_index: 0,
    };
    let w = act(&w, land);
    assert!(w.outside_offers(P1).is_empty());
}

/// REQ-DSL-004. The shapes of these additions can be read, and tried out.
#[test]
fn req_dsl_004_shapes_are_accepted() {
    let paid = |step: Value| activated("test.a", json!([step]), gain(exactly(1)));
    let token = json!({"op":"CREATE_TOKEN","controller":{"ref":"CHOSEN","key":"gift"},
        "count":exactly(1),"inline":{"cardTypes":["Artifact"],"colors":[]}});
    let gift = json!([{"kind":"KEYWORD","abilityId":"test.gift","keyword":"GIFT",
        "params":{"kind":"TOKEN","effect":[token]}}]);
    assert!(!refused("Sorcery", gift));
    let dearer = json!({"kind":"STATIC","abilityId":"test.up","effects":[{"type":"RULE",
        "kind":"COST_INCREASE","activationOnly":true,"activationKeyword":"LOYALTY",
        "objects":{"ref":"SELF"},"cost":[{"cost":"LOYALTY","delta":exactly(1)}]}]});
    let behold = json!([{"kind":"TRIGGERED","abilityId":"test.behold","trigger":{"mode":"EVENT",
        "event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},"effect":[{"op":"UNLESS","payer":me(),
        "cost":[{"cost":"BEHOLD","exile":false,"selector":{"zones":["HAND","BATTLEFIELD"],
            "pred":"HAS_CARD_TYPE","value":{"name":"Luminary"}}}],"body":[],
        "ifPaid":[{"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":{
            "kind":"PERPETUAL","objects":{"ref":"BOUND","var":"$costBeheld"},"power":0,
            "toughness":0,"abilities":[dearer]}}]}]}]);
    assert!(!refused("Creature", behold));
    assert!(!refused(
        "Artifact",
        paid(json!({"cost":"ROLL_DIE","sides":8}))
    ));
    assert!(!refused("Creature", entering(price(&json!("X")))));
    let total = json!({"MEMORY":"cost.object.sacrificed.totalPower"});
    let many = json!([{"kind":"STATIC","abilityId":"test.cost","functionsIn":["STACK"],"effects":[
        {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.test.cost",
            "optional":false,"cost":[{"cost":"SACRIFICE","count":"X",
                "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}]}]},
        {"kind":"SPELL","abilityId":"test.spell","effect":gain(total)}]);
    assert!(!refused("Instant", many));
    let link = json!([{"kind":"KEYWORD","abilityId":"test.delve","keyword":"DELVE"},
        {"kind":"STATIC","abilityId":"test.rule","linkIds":["action.linked.exiled.delve"],
        "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":{
            "op":"GAIN_KEYWORDS","linkId":"action.linked.exiled.delve","cardType":"Creature",
            "keywords":["FLYING"]}}]}]);
    assert!(!refused("Creature", link));
}

/// REQ-DSL-004. Shapes with something missing or unknown are refused.
#[test]
fn req_dsl_004_malformed_shapes_are_refused() {
    let paid = |step: Value| activated("test.a", json!([step]), gain(exactly(1)));
    let cards = json!({"zones":["GRAVEYARD"],"pred":"IS_CREATURE"});
    for step in [
        json!({"cost":"ROLL_DIE"}),
        json!({"cost":"ROLL_DIE","sides":1}),
        json!({"cost":"PUT_IN_LIBRARY","zone":"GRAVEYARD","bottom":true,"selector":cards,
            "count":exactly(2)}),
    ] {
        assert!(refused("Artifact", paid(step.clone())), "{step}");
    }
    for law in [
        json!({"type":"RULE","kind":"ZONE_RULE","action":"REVEAL_FIRST_DRAW","players":me(),
            "may":false}),
        json!({"type":"RULE","kind":"ZONE_RULE","action":"EXILE_HAND_TO_REDRAW","players":me()}),
        json!({"type":"RULE","kind":"ZONE_RULE","action":"PAY_FROM_LIBRARY","players":me()}),
        json!({"type":"RULE","kind":"LIFE_RULE","action":"PAY_FROM_LIBRARY","players":me(),
            "max":1}),
        json!({"type":"RULE","kind":"PLAY_PERMISSION","action":"PLAY_OUTSIDE","players":me(),
            "objects":{"pred":"IS_LAND"}}),
        json!({"type":"RULE","kind":"PROHIBITION","action":"ENTER_BATTLEFIELD",
            "objects":{"zones":["HAND"],"pred":"IS_LAND"},"tokenType":"Nothing"}),
        json!({"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":{
            "op":"GAIN_KEYWORDS","linkId":"test.link","cardType":"Nothing",
            "keywords":["FLYING"]}}),
    ] {
        assert!(refused("Enchantment", rule(law.clone())), "{law}");
    }
    let mut unknown = price(&json!("Y"));
    assert!(refused("Creature", entering(unknown.clone())));
    unknown["set"]["paymentCount"] = json!(1);
    unknown["set"]["counterForEachPaid"] = json!("+1/+1");
    assert!(refused("Creature", entering(unknown)));
    let one = json!([{"id":"heads","except":{"power":1,"toughness":1}}]);
    let coin = json!({"op":"ENTER_AS","flipCoin":true,"forms":one});
    assert!(refused("Creature", entering(coin)));
}
