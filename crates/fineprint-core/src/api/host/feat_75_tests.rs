// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Prices of keywords for spells, mana that is bought off or spent as colorless, permissions that
//! share a use or end with the top card, spells that go elsewhere, and facts about attacks
//! (REQ-DSL-010, REQ-EVENT-001, REQ-CAST-001). Synthetic cards only (R5).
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

fn can_cast(w: &World, object: ObjectId, mode: &str) -> bool {
    w.priority_actions(P1).contains(&cast_of(object, 0, mode))
}

/// A static ability with this rule and more members.
fn law(kind: &str, more: Value) -> Value {
    let mut out = json!({"type":"RULE","kind":kind});
    let members = out.as_object_mut().unwrap();
    members.extend(more.as_object().unwrap().clone());
    rule(out)
}

fn spell(effect: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":effect}])
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn all_spells() -> Value {
    json!({"zones":["STACK"]})
}

fn number(n: i64) -> Value {
    json!({"LITERAL":n})
}

/// `steps` as one instruction, so that they share what they remember.
fn all_of(steps: Value) -> Value {
    json!({"op":"FOR_EACH","iterator":me(),"bind":"$self","body":steps})
}

/// A trigger on `event` that draws nothing.
fn watch(event: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.watch","functionsIn":["BATTLEFIELD"],
        "trigger":{"mode":"EVENT","event":event},"effect":[gain(number(1))]}])
}

/// How many triggers wait after `f` that did not wait before.
fn hears(w: &mut World, f: impl FnOnce(&mut World)) -> usize {
    let before = w.play.waiting.len();
    f(w);
    w.play.waiting.len() - before
}

fn attack_of(id: ObjectId) -> crate::combat::Declaration {
    crate::combat::Declaration::from([(id, crate::permanent::AttackTarget::Player(P2))])
}

/// A spell of P1 without a cost on the stack, and its card.
fn on_stack(w: &mut World, card_type: &str) -> (ObjectId, CardId) {
    let held = put(w, P1, ZoneKind::Hand, card_type);
    cost(w, held, "{0}");
    set(w, held, spell(json!([gain(number(1))])));
    let card = w.zones.object(held).unwrap().card;
    *w = act(w, cast_of(held, 0, "NORMAL"));
    (w.play.stack.last().unwrap().id, card)
}

/// REQ-CAST-001. CR 118.9, 702.76a. A price for spells that is the cost of a keyword is open only to
/// a player who did what the keyword asks.
#[test]
fn req_cast_001_granted_price_of_a_keyword() {
    let price = |name: &str| {
        law(
            "ALT_COST_GRANT",
            json!({"keyword":"ALTERNATIVE","asKeyword":name,"players":me(),
                "spells":{"zones":["STACK"],"pred":"IS_CREATURE"},
                "cost":[{"cost":"PAY_MANA","mana":"{0}"}]}),
        )
    };
    const MODE: &str = "ALTERNATIVE";
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{7}{R}");
    face(&mut w, card).subtypes = vec!["Goblin".into()];
    set(&mut w, source, price("PROWL"));
    assert!(!can_cast(&w, card, MODE));
    let mut other = w.clone();
    other.play.prowl.insert(P1, ["Elf".to_owned()].into());
    assert!(!can_cast(&other, card, MODE));
    w.play.prowl.insert(P1, ["Goblin".to_owned()].into());
    assert!(can_cast(&w, card, MODE));
    set(&mut w, source, price("FREERUNNING"));
    assert!(!can_cast(&w, card, MODE));
    w.play.freerunning.insert(P1);
    assert!(can_cast(&w, card, MODE));
}

/// REQ-CAST-001. CR 609.4b. Mana that is spent only as though it were colorless.
#[test]
fn req_cast_001_mana_spent_only_as_colorless() {
    let only = law(
        "MANA_RULE",
        json!({"action":"SPEND_ONLY_AS_COLORLESS","except":"{W}","players":me()}),
    );
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{R}");
    let mut white = w.clone();
    add_mana(&mut w, ManaType::Red, 1);
    assert!(can_cast(&w, card, "NORMAL"));
    set(&mut w, source, only.clone());
    assert!(!can_cast(&w, card, "NORMAL"));
    for price in ["{1}", "{C}"] {
        cost(&mut w, card, price);
        assert!(can_cast(&w, card, "NORMAL"), "{price}");
    }
    cost(&mut white, card, "{W}");
    add_mana(&mut white, ManaType::White, 1);
    set(&mut white, source, only);
    assert!(can_cast(&white, card, "NORMAL"));
}

/// REQ-CAST-001. CR 118.12a. A mana ability makes nothing if a player pays.
#[test]
fn req_cast_001_mana_unless_a_player_pays() {
    let ability = json!([{"kind":"ACTIVATED","abilityId":"test.act","cost":[{"cost":"TAP_SOURCE"}],
        "isManaAbility":true,"timing":"INSTANT","effect":[
            mana(json!({"mana":"{G}","amount":1,"player":me()})),
            native("native.mana.unless_paid", json!({"players":{"ref":"EACH_OPPONENT"},
                "costs":[{"cost":"PAY_MANA","mana":"{1}"}]}))]}]);
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, _) = main_phase();
    let rock = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, rock, ability);
    let mut rich = w.clone();
    rich.mana_pool_mut(P2)
        .add(ManaUnit::new(ManaType::Blue, rock));
    // The opponent pays if there is mana for it.
    let offer = |q: &crate::choice::PendingChoiceRequest| {
        let payable = matches!(
            q.payload,
            ChoicePayload::PayManaAndCosts { auto_pay: true, .. }
        );
        payable.then(|| pay(q)).flatten()
    };
    let made = act_with(&w, activation(rock), offer);
    assert_eq!(made.mana_pool(P1).units().len(), 1);
    let paid = act_with(&rich, activation(rock), offer);
    assert_eq!(paid.mana_pool(P1).units().len(), 0);
}

/// REQ-CAST-001. CR 602.2. Another player may activate a mana ability that says so.
#[test]
fn req_cast_001_mana_ability_for_any_player() {
    let ability = |open: bool| {
        let mut out = activated(
            json!([{"cost":"PAY_LIFE","amount":number(1)}]),
            json!([mana(json!({"mana":"{C}","amount":1,"player":me()}))]),
        );
        out[0]["isManaAbility"] = json!(true);
        if open {
            out[0]["activators"] = json!("ANY_PLAYER");
        }
        out
    };
    assert!(!refused("Artifact", ability(true)));
    let (mut w, source) = main_phase();
    for open in [false, true] {
        set(&mut w, source, ability(open));
        let theirs = w.mana_abilities(P2);
        assert_eq!(theirs.iter().any(|(id, _)| *id == source), open);
    }
}

/// REQ-CAST-001. CR 611.2b. A permission for the top card ends as soon as another card is there.
#[test]
fn req_cast_001_permission_while_the_card_is_on_top() {
    let top = json!({"zones":["LIBRARY"],"pred":"OWNED_BY","player":me(),"count":number(1),
        "ordering":{"by":"ZONE_POSITION","direction":"ASC"}});
    let card = json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":"top"});
    let here = json!({"zones":["LIBRARY"],"op":"AND","conditions":[
        {"pred":"SAME_AS","ref":"REMEMBERED","key":"top"},
        {"pred":"ZONE_POSITION","cmp":"LT","value":number(1)}]});
    let steps = all_of(json!([
        {"op":"REMEMBER","key":"top","into":"MEMORY","objects":top},
        {"op":"REMEMBER","key":"now","into":"MEMORY","value":{"MEMORY":"turn.number"}},
        {"op":"CREATE_CONTINUOUS_EFFECT","effects":[{"type":"RULE","kind":"ZONE_RULE",
            "action":"REVEAL_TOP","players":me(),"zone":"LIBRARY"}],
            "duration":{"kind":"FOR_AS_LONG_AS","predicate":{"op":"AND","conditions":[
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"turn.number"},"rhs":{"MEMORY":"now"}},
                {"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":here},"rhs":number(1)}]}}},
        {"op":"PLAY_PERMISSION_GRANT","objects":card,"duration":{"kind":"UNTIL_END_OF_TURN"},
            "who":me(),"alsoAs":"PLAY_WITHOUT_PAYING:WHILE_ON_TOP"}
    ]));
    assert!(!refused("Sorcery", spell(json!([steps.clone()]))));
    let (mut w, source) = main_phase();
    let first = put(&mut w, P1, ZoneKind::Library, "Creature");
    cost(&mut w, first, "{9}");
    run(&mut w, source, steps);
    live(&mut w);
    assert!(can_cast(&w, first, "WITHOUT_PAYING"));
    assert_eq!(w.revealed_library_top(P1), Some(first));
    let cast = act(&w, cast_of(first, 0, "WITHOUT_PAYING"));
    assert_eq!(cast.play.stack.len(), 1);
    let second = put(&mut w, P1, ZoneKind::Library, "Creature");
    assert!(!can_cast(&w, first, "WITHOUT_PAYING"));
    assert!(!can_cast(&w, second, "WITHOUT_PAYING"));
    w.execute_one(crate::events::GameEvent::ZoneChange {
        object: second,
        request: MoveRequest::new(ZoneKind::Exile),
        cause: crate::events::ZoneChangeCause::Exile,
    })
    .unwrap();
    live(&mut w);
    assert!(!can_cast(&w, first, "WITHOUT_PAYING"), "it has ended");
}

/// REQ-CAST-001. CR 305.1, 601.3. A resolved permission for one card, land or spell.
#[test]
fn req_cast_001_one_use_for_a_land_or_a_spell() {
    let part = |kind: &str, action: &str| {
        json!({"type":"RULE","kind":kind,"action":action,"zone":"EXILE","limit":1,
            "players":me(),"objects":of("EXILE", "OWNED_BY")})
    };
    let both = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[part("CAST_PERMISSION", "CAST"), part("PLAY_PERMISSION", "PLAY_LAND")]});
    assert!(!refused("Sorcery", spell(json!([both.clone()]))));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Exile, "Creature");
    cost(&mut w, bear, "{0}");
    let land = put(&mut w, P1, ZoneKind::Exile, "Land");
    run(&mut w, source, both);
    live(&mut w);
    let play = ChoiceResponse::PlayLand {
        object: land,
        face_index: 0,
    };
    assert!(can_cast(&w, bear, "NORMAL"));
    let after = act(&w, play.clone());
    assert!(!can_cast(&after, bear, "NORMAL"));
    let mut after = act(&w, cast_of(bear, 0, "NORMAL"));
    resolve(&mut after);
    assert!(!after.priority_actions(P1).contains(&play));
}

/// REQ-DSL-010. CR 614.6. A spell goes to the bottom of its owner's library, not to a graveyard.
#[test]
fn req_dsl_010_spell_to_the_library_instead() {
    let step = native(
        "native.spell.to_library_instead",
        json!({"objects":all_spells()}),
    );
    assert!(!refused("Sorcery", spell(json!([step.clone()]))));
    let (mut w, source) = main_phase();
    let (_, card) = on_stack(&mut w, "Sorcery");
    run(&mut w, source, step);
    resolve(&mut w);
    let id = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.zones.contents(ZoneId::Library(P1)).last(), Some(&id));
}

/// REQ-DSL-010. CR 614.1a. A spell is exiled instead of being countered, and can be played.
#[test]
fn req_dsl_010_exile_instead_of_countering() {
    let instead = law(
        "ZONE_RULE",
        json!({"action":"EXILE_INSTEAD_OF_COUNTERING","players":me()}),
    );
    assert!(!refused("Creature", instead.clone()));
    let (mut w, source) = main_phase();
    let (_, card) = on_stack(&mut w, "Sorcery");
    set(&mut w, source, instead);
    run(
        &mut w,
        source,
        json!({"op":"COUNTER_SPELL","objects":all_spells()}),
    );
    live(&mut w);
    assert!(w.play.stack.is_empty());
    let id = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.zones.object(id).unwrap().zone, ZoneId::Exile);
    assert!(can_cast(&w, id, "WITHOUT_PAYING"));
}

/// REQ-DSL-010. CR 607.2d. As it enters, a permanent notes a card type that two objects share.
#[test]
fn req_dsl_010_card_type_that_objects_share() {
    let entry = json!([{"kind":"REPLACEMENT","abilityId":"test.type",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},"replaceWith":[{"op":"CHOOSE",
            "choice":{"chooser":me(),"kind":"CARD_TYPE",
                "candidates":{"SELECTOR":of("GRAVEYARD", "OWNED_BY")}},"store":"chosenType"}]}]);
    assert!(!refused("Artifact", entry.clone()));
    let (mut w, source) = main_phase();
    for kind in ["Enchantment", "Artifact", "Enchantment"] {
        put(&mut w, P1, ZoneKind::Graveyard, kind);
    }
    let held = put(&mut w, P1, ZoneKind::Hand, "Artifact");
    set(&mut w, held, entry);
    let card = w.zones.object(held).unwrap().card;
    let enter = json!({"op":"MOVE","toZone":"BATTLEFIELD",
        "objects":{"zones":["HAND"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}});
    run(&mut w, source, enter);
    let id = w.zones.object_of_card(card).unwrap();
    let kind = w.memories.get(id).and_then(|m| m.choice("chosenType"));
    assert!(format!("{kind:?}").contains("Enchantment"), "{kind:?}");
}

/// REQ-DSL-010. CR 201.4. The chosen name stands in the instructions, in a delayed trigger too.
#[test]
fn req_dsl_010_name_in_instructions() {
    let named = native(
        "native.choice.word",
        json!({"var":"$name","of":"CARD_NAME","body":[{"op":"CREATE_DELAYED_TRIGGER",
            "oneShot":false,"thisTurn":true,"effect":[gain(number(1))],
            "trigger":{"mode":"EVENT","event":{"kind":"DAMAGE_DEALT","subject":{"op":"AND",
                "conditions":[{"pred":"IS_CREATURE"},
                    {"pred":"HAS_NAME","value":{"name":"$name"}}]},
                "filters":{"combat":true,"recipient":{"pred":"IS_PLAYER"}}}}}]}),
    );
    assert!(!refused("Sorcery", spell(json!([named.clone()]))));
    let (mut w, source) = main_phase();
    run(&mut w, source, named);
    assert!(!format!("{:?}", w.play.hooks.flow.delayed).contains("$name"));
}

/// REQ-EVENT-001. CR 508.1, 508.1a. The power of the attackers, and who could have attacked.
#[test]
fn req_event_001_power_of_the_attackers() {
    let event = |filters: Value| {
        json!({"kind":"ATTACKS","batch":"ONE_OR_MORE","filters":filters,
            "subject":{"op":"AND","conditions":[{"pred":"IS_CREATURE"},
                {"pred":"CONTROLLED_BY","player":me()}]}})
    };
    for name in ["minAttackPower", "firstMinAttackPower"] {
        assert!(!refused("Creature", watch(event(json!({ name: 2 })))));
        assert!(refused("Creature", watch(event(json!({ name: 0 })))));
    }
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(
        &mut w,
        source,
        watch(event(json!({"firstMinAttackPower":2}))),
    );
    let attack = attack_of(bear);
    assert_eq!(w.attack_powers(&attack)[&P1], (0, 2));
    assert_eq!(w.attack_powers(&attack)[&P1], (2, 2));
    let able = json!([{"kind":"STATIC","abilityId":"test.able","effects":[{"type":"CHAR",
        "layer":"7c","affected":{"zones":["BATTLEFIELD"],"op":"NOT","condition":
            {"pred":"HAS_DESIGNATION","kind":"ableToAttackThisTurn"}},
        "modification":{"op":"MODIFY_PT","power":0,"toughness":0}}]}]);
    set(&mut w, source, able);
    w.record_able_attackers([bear].into_iter());
    let marked = |id| {
        let view = crate::interp::InterpEnv::object(&w, id).unwrap();
        view.designations.contains("ableToAttackThisTurn")
    };
    assert_eq!([bear, source].map(marked), [true, false]);
}

/// REQ-EVENT-001. CR 508.1b, 603.10f. A player whom some creature attacked this turn loses.
#[test]
fn req_event_001_loss_of_an_attacked_player() {
    let event = json!({"kind":"PLAYER_LOST","subject":{"players":"ALL_PLAYERS"},
        "filters":{"attackedThisTurnBy":{"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"CONTROLLED_BY","player":me()}]}}});
    assert!(!refused("Creature", watch(event.clone())));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(&mut w, source, watch(event));
    for (attacked, expected) in [(false, 0), (true, 1)] {
        let mut w = w.clone();
        if attacked {
            w.record_attacks_now(&attack_of(bear));
        }
        w.game
            .player_mut(P2)
            .unwrap()
            .set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
        assert_eq!(hears(&mut w, |w| w.departures().unwrap()), expected);
    }
}

/// REQ-ING-008. Marks and links that only one form has, and shapes that nothing reads.
#[test]
fn req_ing_008_marks_and_malformed_shapes() {
    let beam = law(
        "ZONE_RULE",
        json!({"action":"CANT_BE_BEAMED_UP","objects":{"ref":"SELF"}}),
    );
    assert!(!refused("Creature", beam.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, beam);
    let view = crate::interp::InterpEnv::object(&w, source).unwrap();
    assert!(view.designations.contains("cantBeBeamedUp"));
    let evidence = |links: bool| {
        let mut out = activated(
            json!([{"cost":"COLLECT_EVIDENCE","n":number(6)}]),
            json!([gain(number(1))]),
        );
        if links {
            out[0]["linkIds"] = json!(["action.linked.exiled.test"]);
        }
        out
    };
    assert!(!refused("Artifact", evidence(true)));
    assert!(!refused("Artifact", evidence(false)));
    let fight = json!([{"kind":"STATIC","abilityId":"test.group","effects":[{"type":"CHAR",
        "layer":"6","affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
        "modification":{"op":"ADD_ABILITY","ability":{"kind":"TRIGGERED","abilityId":"test.given",
            "trigger":{"mode":"EVENT","event":{"kind":"ATTACKS","subject":{"ref":"SELF"}}},
            "effect":[{"op":"FIGHT","first":{"ref":"SELF"},"second":{"ref":"GRANT_SOURCE"}}]}}}]}]);
    assert!(!refused("Creature", fight));
    let all = json!({"players":"ALL_PLAYERS"});
    for bad in [
        spell(json!([native(
            "native.spell.to_library_instead",
            json!({})
        )])),
        spell(json!([native(
            "native.choice.word",
            json!({"var":"$n","of":"CARD_NAME","basic":true,"body":[gain(number(1))]})
        )])),
    ] {
        assert!(refused("Sorcery", bad.clone()), "{bad}");
    }
    for bad in [
        law("ZONE_RULE", json!({"action":"CANT_BE_BEAMED_UP"})),
        law(
            "ZONE_RULE",
            json!({"action":"EXILE_INSTEAD_OF_COUNTERING","players":all}),
        ),
        law(
            "MANA_RULE",
            json!({"action":"SPEND_ONLY_AS_COLORLESS","players":me()}),
        ),
        law(
            "ALT_COST_GRANT",
            json!({"keyword":"ALTERNATIVE","asKeyword":"DASH","players":me(),"spells":all_spells(),
                "cost":[{"cost":"PAY_MANA","mana":"{1}"}]}),
        ),
    ] {
        assert!(refused("Creature", bad.clone()), "{bad}");
    }
}
