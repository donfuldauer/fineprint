// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Chosen targets as an event, effects that outlast their source, replaced draws of a cycling
//! ability, assist, copies cast from a graveyard, abilities of a spell for every player, what a
//! player who lost controlled, and the mana cost of an exiled card as a price (REQ-DSL-010,
//! REQ-CAST-001, REQ-EVENT-002). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, PayState, Proposal};
use crate::choice::{
    AllowedValues, ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget, ChoiceValue, Status,
};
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

fn cost(w: &mut World, id: ObjectId, mana: &str) {
    face(w, id).mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    live(w);
}

/// Yes to every offer, automatic payments, the first new target, the last player and the
/// greatest number.
fn agree(q: &crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    match &q.payload {
        ChoicePayload::PayManaAndCosts { .. } => Some(ChoiceResponse::PayCosts {
            auto_pay: true,
            methods: vec![],
            mana_abilities: vec![],
        }),
        ChoicePayload::ChooseTargets { slots, .. } => {
            let new = |s: &crate::choice::TargetSlot| s.legal.iter().copied().take(1).collect();
            Some(ChoiceResponse::SelectTargets {
                targets: slots.iter().map(new).collect(),
            })
        }
        ChoicePayload::ChooseOptionalTrigger { .. } => Some(ChoiceResponse::Yes),
        ChoicePayload::ChoosePlayer { players } => {
            let player = *players.last().unwrap();
            Some(ChoiceResponse::SubmitPlayer { player })
        }
        ChoicePayload::ChooseOptionOrValue {
            allowed: AllowedValues::Texts(words),
            ..
        } => Some(ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(words.last().unwrap().clone()),
        }),
        _ => None,
    }
}

/// `p` does this now and agrees to everything.
fn act(w: &World, p: PlayerId, action: ChoiceResponse) -> World {
    let mut w = answered(
        w,
        move |w, c| w.try_take_action(p, &action, c).map(|_| ()),
        agree,
    );
    live(&mut w);
    w
}

/// The waiting triggers go onto the stack and the topmost resolves; everyone agrees to everything.
fn agreed(w: &World) -> World {
    let mut w = answered(
        w,
        |w, c| {
            w.stack_waiting(&[P1, P2], c)?;
            w.resolve_top(c).map(|_| ())
        },
        agree,
    );
    live(&mut w);
    w
}

fn add_mana(w: &mut World, p: PlayerId, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(p)
            .add(ManaUnit::new(ManaType::Colorless, source));
    }
}

fn cast_of(object: ObjectId) -> ChoiceResponse {
    ChoiceResponse::InitiateCast {
        object,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    }
}

fn use_of(object: ObjectId, ability_id: &str) -> ChoiceResponse {
    ChoiceResponse::Activate {
        object,
        ability_id: ability_id.into(),
    }
}

fn exactly(n: i64) -> Value {
    json!({"LITERAL":n})
}

fn gain(n: i64) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":exactly(n)})
}

fn bound(var: &str) -> Value {
    json!({"ref":"BOUND","var":var})
}

fn is_type(name: &str) -> Value {
    json!({"pred":"HAS_CARD_TYPE","value":{"name":name}})
}

fn compare(lhs: Value, cmp: &str, rhs: Value) -> Value {
    json!({"pred":"COMPARE","cmp":cmp,"lhs":lhs,"rhs":rhs})
}

/// A spell that makes a player lose 1 life for each charge counter on it, and 1 more.
fn aimed_spell() -> Value {
    json!({"kind":"SPELL","abilityId":"test.aimed",
        "targets":[{"slot":0,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}],
        "effect":[{"op":"LOSE_LIFE","player":{"ref":"TARGET","slot":0},"amount":{"MATH":{"op":"ADD",
            "lhs":exactly(1),"rhs":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}}}}}]})
}

/// A spell of `p` with `abilities` on the stack that targets `target`.
fn aimed(w: &mut World, p: PlayerId, abilities: Value, target: PlayerId) -> ObjectId {
    let held = put(w, p, ZoneKind::Hand, "Instant");
    set(w, held, abilities);
    let req = CastRequest {
        caster: p,
        object: held,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spell = w.put_on_stack(&req);
    let proposal = Proposal {
        targets: vec![vec![ChoiceTarget::Player(target)]],
        ..Proposal::default()
    };
    w.finish_entry(&req, spell, &proposal).unwrap();
    live(w);
    spell
}

fn target_of(w: &World, spell: ObjectId) -> ChoiceTarget {
    let entry = w.play.stack.iter().find(|e| e.id == spell).unwrap();
    entry.targets[0].target
}

fn counters(w: &World, id: ObjectId, kind: &str) -> i64 {
    InterpEnv::object(w, id).map_or(0, |v| v.counters.get(kind).copied().unwrap_or(0))
}

/// The tokens of P1 by name.
fn tokens(w: &World) -> Vec<String> {
    let ids = w.permanents.ids().into_iter();
    let views = ids.filter_map(|id| InterpEnv::object(w, id));
    let mut names: Vec<String> = views
        .filter(|v| v.is_token && v.controller == Some(P1))
        .filter_map(|v| v.characteristics.names.first().cloned())
        .collect();
    names.sort();
    names
}

fn named(w: &mut World, id: ObjectId, name: &str) {
    face(w, id).name = name.into();
    live(w);
}

/// Everybody reveals the first card of the library, and the owner of the single card with the
/// greatest mana value may change the targets. Such a change isn't noticed by cards of this name.
fn duel() -> Value {
    let shown = json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":"shown"});
    let greatest = json!({"zones":["LIBRARY"],"op":"AND","conditions":[
        {"pred":"SAME_AS","ref":"REMEMBERED","key":"shown"},
        {"pred":"MANA_VALUE","cmp":"EQ","value":{"AGGREGATE":{"op":"MAX","attr":"MANA_VALUE",
            "selector":shown}}}]});
    let winner = json!({"ref":"OWNER_OF","of":bound("$w")});
    let change = json!({"op":"CHANGE_TARGETS","objects":bound("$by"),
        "choice":{"chooser":winner,"kind":"OBJECTS"}});
    let other =
        json!({"op":"NOT","condition":{"pred":"SHARES","attr":"NAME","with":{"ref":"SELF"}}});
    json!([{"kind":"TRIGGERED","abilityId":"test.duel","trigger":{"mode":"EVENT","event":{
        "kind":"TARGETS_CHOSEN","subject":{"players":"ALL_PLAYERS"},"filters":{"changedBy":other},
        "bind":{"by":"$by"}}},
        "effect":[
            {"op":"REMEMBER","key":"shown","into":"MEMORY","objects":{"zones":["LIBRARY"],"op":"AND",
                "conditions":[{"pred":"OWNED_BY","player":{"players":"ALL_PLAYERS"}},
                    {"pred":"ZONE_POSITION","cmp":"LT","value":exactly(1)}]}},
            {"op":"REVEAL","objects":shown},
            {"op":"IF","cond":compare(json!({"COUNT":greatest}), "EQ", exactly(1)),"then":[
                {"op":"CHOOSE_FROM","bind":"$w","choice":{"chooser":me(),"kind":"OBJECTS",
                    "min":exactly(1),"max":exactly(1),"candidates":{"SELECTOR":greatest}},
                    "body":[change]}]}]}])
}

/// REQ-EVENT-002, REQ-DSL-010. CR 115.1, 115.7a. A choice of targets triggers and the targets change.
#[test]
fn req_event_002_a_player_chooses_targets() {
    assert!(!refused("Enchantment", duel()));
    for (mine, theirs, new) in [
        ("{5}", "{2}", ChoiceTarget::Player(P2)),
        ("{2}", "{2}", ChoiceTarget::Player(P1)),
    ] {
        let (mut w, source) = main_phase();
        set(&mut w, source, duel());
        named(&mut w, source, "Test Duel");
        for (p, mana) in [(P1, mine), (P2, theirs)] {
            let top = put(&mut w, p, ZoneKind::Library, "Sorcery");
            cost(&mut w, top, mana);
            let library = ZoneId::Library(p);
            while w.zones.contents(library)[0] != top {
                let first = w.zones.contents(library)[0];
                run(
                    &mut w,
                    source,
                    json!({"op":"MOVE","objects":{"zones":["LIBRARY"],"op":"AND","conditions":[
                        {"pred":"ZONE_POSITION","cmp":"LT","value":exactly(1)},
                        {"pred":"OWNED_BY","player":if p == P1 { me() } else { json!({"ref":"EACH_OPPONENT"}) }}]},
                        "toZone":"GRAVEYARD"}),
                );
                assert_ne!(w.zones.contents(library)[0], first);
            }
        }
        let before = w.play.waiting.len();
        let spell = aimed(&mut w, P2, json!([aimed_spell()]), P1);
        assert_eq!(w.play.waiting.len() - before, 1);
        let mut w = agreed(&w);
        assert_eq!(target_of(&w, spell), new);
        assert_eq!(w.play.waiting.len(), 0, "no trigger from its own change");
        let changer = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        let changed = answered(
            &w,
            move |w, c| {
                let ctx = super::environment::context(P1, changer);
                let mut ctx = ctx.clone();
                ctx.bindings
                    .insert("$it".into(), vec![crate::interp::Referent::Object(spell)]);
                let change = json!({"op":"CHANGE_TARGETS","objects":bound("$it")});
                w.instruction(c, &ctx, &op(change))
            },
            agree,
        );
        assert_ne!(target_of(&changed, spell), new);
        assert_eq!(changed.play.waiting.len(), 1, "an effect of another card");
    }
}

fn awake() -> Value {
    let same = json!({"sameAsLayer":"4"});
    let size = json!({"ATTR":{"ref":"AFFECTED","attr":"MANA_VALUE"}});
    json!([
        {"type":"CHAR","layer":"4","affected":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            is_type("Artifact"),{"op":"NOT","condition":{"pred":"IS_CREATURE"}}]},
            "modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}},
        {"type":"CHAR","layer":"6","affected":same,"modification":{"op":"REMOVE_ALL_ABILITIES"}},
        {"type":"CHAR","layer":"7b","affected":same,
            "modification":{"op":"SET_BASE_PT","power":size,"toughness":size}},
        {"type":"RULE","kind":"ZONE_RULE","action":"OUTLASTS_SOURCE"}])
}

fn lasting(effects: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.awake","effects":effects}])
}

/// REQ-LAYER-005, REQ-DSL-010. CR 611.2a, 611.3b. The effects of a permanent go on for the turn.
#[test]
fn req_layer_005_effects_outlast_their_source() {
    assert!(!refused("Enchantment", lasting(awake())));
    let (mut w, source) = main_phase();
    let relic = put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
    cost(&mut w, relic, "{3}");
    set(
        &mut w,
        relic,
        json!([{"kind":"KEYWORD","abilityId":"test.ward","keyword":"INDESTRUCTIBLE"}]),
    );
    set(&mut w, source, lasting(awake()));
    let seen = |w: &World| {
        let view = InterpEnv::object(w, relic).unwrap();
        (view.power, view.characteristics.abilities.len())
    };
    assert_eq!(seen(&w), (Some(3), 0));
    let gone = json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"GRAVEYARD"});
    let mut w = answered(
        &w,
        move |w, c| {
            w.instruction(
                c,
                &super::environment::context(P1, source),
                &op(gone.clone()),
            )
        },
        agree,
    );
    live(&mut w);
    assert!(w.permanents.get(source).is_none());
    assert_eq!(seen(&w), (Some(3), 0));
    let late = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    assert_eq!(InterpEnv::object(&w, late).unwrap().power, Some(0));
    w.end_of_turn_cleanup().unwrap();
    live(&mut w);
    assert_eq!(seen(&w), (None, 1));
}

/// Instead of the draw of a cycling ability of another nonland card, a card that shares a type with
/// that card may be cast.
fn wheel() -> Value {
    let hit = bound("$libraryMatched");
    let not = |test: Value| json!({"op":"NOT","condition":test});
    json!([{"kind":"REPLACEMENT","abilityId":"test.wheel","match":{"event":"DRAWN","affected":me(),
        "filters":{"cyclingOf":{"op":"AND","conditions":[
            not(is_type("Land")),not(json!({"pred":"SAME_AS","ref":"SELF"}))]}}},
        "replaceWith":[{"op":"INSTEAD","instructions":[{"op":"LIBRARY_UNTIL","player":me(),
            "exile":true,"filter":{"pred":"SHARES","attr":"CARD_TYPE","with":bound("$cycled")},
            "body":[{"op":"MAY","player":me(),
                "body":[{"op":"CAST_FROM","objects":hit,"withoutPaying":true}]},
                {"op":"MOVE","objects":{"zones":["EXILE"],"op":"OR","conditions":[
                    {"pred":"SAME_AS","ref":"BOUND","var":"$libraryMatched"},
                    {"pred":"SAME_AS","ref":"BOUND","var":"$libraryOther"}]},"toZone":"LIBRARY",
                    "position":"BOTTOM","choice":{"chooser":me(),"kind":"OBJECTS","hidden":true,
                        "random":true}}]}]}]}])
}

/// REQ-EVENT-001. CR 614.1a, 702.29a. Only the draw of a cycling ability is replaced.
#[test]
fn req_event_001_draw_of_a_cycling_ability() {
    assert!(!refused("Enchantment", wheel()));
    let cycles = json!([{"kind":"KEYWORD","abilityId":"test.cycles","keyword":"CYCLING",
        "params":{"cost":{"cost":"PAY_MANA","mana":"{1}"}}}]);
    for (card_type, replaced) in [("Sorcery", true), ("Land", false)] {
        let (mut w, source) = main_phase();
        set(&mut w, source, wheel());
        let held = put(&mut w, P1, ZoneKind::Hand, card_type);
        set(&mut w, held, cycles.clone());
        let hit = put(&mut w, P1, ZoneKind::Library, "Sorcery");
        set(
            &mut w,
            hit,
            json!([{"kind":"SPELL","abilityId":"test.hit","effect":[gain(5)]}]),
        );
        cost(&mut w, hit, "{7}");
        add_mana(&mut w, P1, 1);
        let hand = w.zones.contents(ZoneId::Hand(P1)).len();
        let library = w.zones.contents(ZoneId::Library(P1)).len();
        let use_it = (w.priority_actions(P1).into_iter())
            .find(|a| matches!(a, ChoiceResponse::Activate { object, .. } if *object == held))
            .unwrap();
        let w = act(&w, P1, use_it);
        let w = agreed(&w);
        let drawn = usize::from(!replaced);
        assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), hand - 1 + drawn);
        assert_eq!(w.zones.contents(ZoneId::Library(P1)).len(), library - 1);
        assert_eq!(w.play.stack.len(), usize::from(replaced));
        if replaced {
            let had = life(&w, P1);
            assert_eq!(life(&agreed(&w), P1), had + 5);
        }
        // Another draw isn't replaced.
        let mut w = w.clone();
        let hand = w.zones.contents(ZoneId::Hand(P1)).len();
        run(
            &mut w,
            source,
            json!({"op":"DRAW","player":me(),"count":exactly(1)}),
        );
        assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), hand + 1);
    }
}

fn helped() -> Value {
    let own_turn = compare(json!({"MEMORY":"turn.controllerActive"}), "EQ", exactly(1));
    json!([
        {"kind":"STATIC","abilityId":"test.assist","condition":own_turn,"effects":[{"type":"RULE",
            "kind":"PAYMENT_METHOD","action":"GRANT_SPELL_METHOD","method":"assist","players":me(),
            "spells":{"zones":["STACK"]},"castOrdinal":1}]},
        {"kind":"TRIGGERED","abilityId":"test.thanks","interveningIf":own_turn,
            "trigger":{"mode":"EVENT","event":{"kind":"CAST","subject":me(),
                "filters":{"turnOrdinal":1,"assisted":true},"bind":{"helper":"$helper"}}},
            "effect":[{"op":"DRAW","player":me(),"count":exactly(1)},
                {"op":"DRAW","player":bound("$helper"),"count":exactly(1)}]}])
}

/// REQ-CAST-001, REQ-EVENT-002. CR 702.132a. Another player pays generic mana, and both draw.
#[test]
fn req_cast_001_another_player_assists() {
    assert!(!refused("Creature", helped()));
    let (mut w, source) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    cost(&mut w, held, "{3}");
    set(
        &mut w,
        held,
        json!([{"kind":"SPELL","abilityId":"test.gain","effect":[gain(1)]}]),
    );
    add_mana(&mut w, P1, 1);
    add_mana(&mut w, P2, 2);
    let cast = cast_of(held);
    assert!(!w.priority_actions(P1).contains(&cast));
    set(&mut w, source, helped());
    for p in [P1, P2] {
        put(&mut w, p, ZoneKind::Library, "Sorcery");
    }
    assert!(w.priority_actions(P1).contains(&cast));
    let done = act(&w, P1, cast.clone());
    assert_eq!(done.play.stack.len(), 1);
    assert!(
        [P1, P2]
            .iter()
            .all(|&p| done.available_pool(p, None).is_empty())
    );
    assert_eq!(done.play.waiting.len(), 1);
    let hands = |w: &World| [P1, P2].map(|p| w.zones.contents(ZoneId::Hand(p)).len());
    let [mine, theirs] = hands(&done);
    assert_eq!(hands(&agreed(&done)), [mine + 1, theirs + 1]);
    // Someone who can pay alone and asks nobody has no helper.
    add_mana(&mut w, P1, 2);
    let action = cast.clone();
    let mut alone = answered(
        &w,
        move |w, c| w.try_take_action(P1, &action, c).map(|_| ()),
        |q| match &q.payload {
            ChoicePayload::ChoosePlayer { .. } => None,
            _ => agree(q),
        },
    );
    live(&mut alone);
    assert_eq!(alone.play.stack.len(), 1);
    assert_eq!(alone.play.waiting.len(), 0);
    assert_eq!(alone.available_pool(P2, None).len(), 2);
    // Only during its controller's turn.
    w.game.set_active_player(Some(P2)).unwrap();
    live(&mut w);
    assert!(
        !w.granted_methods(P1, held)
            .contains(&crate::keywords::PaymentMethod::Assist)
    );
}

/// The copy of an enchanted card may be cast; then the Aura moves on to another card.
fn volume() -> Value {
    let kept = json!({"ref":"REMEMBERED","key":"card"});
    let other = json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[is_type("Instant"),
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"REMEMBERED","key":"card"}}]});
    let on_stack = json!({"COUNT":{"zones":["STACK"],"pred":"SAME_AS","ref":"BOUND","var":"$new"}});
    json!([
        {"op":"REMEMBER","key":"card","into":"MEMORY","objects":{"ref":"ENCHANTED"}},
        {"op":"FOLLOW_MOVE","bind":"$new","body":[
            {"op":"NATIVE_EFFECT","id":"native.copy.cast_copy_of_card","version":1,
                "params":{"objects":{"ref":"ENCHANTED"},"optional":true,"withoutPaying":true}},
            {"op":"IF","cond":compare(on_stack, "GE", exactly(1)),"then":[
                {"op":"MOVE","objects":kept,"toZone":"EXILE"},
                {"op":"CHOOSE_FROM","bind":"$t","choice":{"chooser":me(),"kind":"OBJECTS",
                    "min":exactly(1),"max":exactly(1),"candidates":{"SELECTOR":other}},
                    "body":[{"op":"ATTACH","objects":{"ref":"SELF"},"to":bound("$t")}]}]}]}])
}

/// REQ-DSL-010. CR 601.2a, 707.12. What follows depends on whether the copy was cast.
#[test]
fn req_dsl_010_follow_the_cast_of_a_copy() {
    let watch = json!([{"kind":"TRIGGERED","abilityId":"test.volume","trigger":{"mode":"EVENT",
        "event":{"kind":"CAST","subject":{"op":"AND","conditions":[is_type("Sorcery"),
            {"pred":"CONTROLLED_BY","player":me()}]}}},"effect":volume()}]);
    assert!(!refused("Enchantment", watch));
    let (mut w, _) = main_phase();
    let aura = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    face(&mut w, aura).subtypes = vec!["Aura".into()];
    let [first, second] = [P2, P1].map(|p| put(&mut w, p, ZoneKind::Graveyard, "Instant"));
    set(
        &mut w,
        first,
        json!([{"kind":"SPELL","abilityId":"test.gain","effect":[gain(4)]}]),
    );
    cost(&mut w, first, "{6}");
    let mut ctx = super::environment::context(P1, aura);
    ctx.bindings
        .insert("$c".into(), vec![crate::interp::Referent::Object(first)]);
    run_as(
        &mut w,
        &ctx,
        json!({"op":"ATTACH","objects":{"ref":"SELF"},"to":bound("$c")}),
    );
    let on = |w: &World| w.permanents.attached_to(aura);
    assert_eq!(on(&w), Some(AttachTarget::Card(first)));
    let steps = volume();
    let play = |yes: bool| {
        let steps = steps.clone();
        answered(
            &w,
            move |w, c| {
                let ctx = super::environment::context(P1, aura);
                let steps: Vec<Instruction> = serde_json::from_value(steps.clone()).unwrap();
                steps
                    .iter()
                    .try_for_each(|step| w.instruction(c, &ctx, step))
            },
            move |q| match &q.payload {
                ChoicePayload::ChooseOptionalTrigger { .. } if !yes => Some(ChoiceResponse::No),
                _ => agree(q),
            },
        )
    };
    let no = play(false);
    assert_eq!((on(&no), no.play.stack.len()), (on(&w), 0));
    let yes = play(true);
    assert_eq!(on(&yes), Some(AttachTarget::Card(second)));
    assert!(yes.zones.object(first).is_none());
    assert_eq!(yes.zones.contents(ZoneId::Exile).len(), 1);
    let had = life(&yes, P1);
    assert_eq!(life(&agreed(&yes), P1), had + 4);
}

fn storm(functions_in: &str) -> Value {
    json!([aimed_spell(),{"kind":"ACTIVATED","abilityId":"test.feed","functionsIn":[functions_in],
        "activators":"ANY_PLAYER","cost":[{"cost":"DISCARD","count":exactly(1),
            "selector":{"zones":["HAND"],"pred":"HAS_CARD_TYPE","value":{"name":"Land"}}}],
        "effect":[{"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge","count":exactly(2)},
            {"op":"CHANGE_TARGETS","objects":{"ref":"SELF"},"choice":{"chooser":me(),
                "kind":"OBJECTS","min":exactly(0),"max":exactly(1)}}]}])
}

/// REQ-CAST-001. CR 602.2, 112.2. Every player may use the ability of a spell on the stack.
#[test]
fn req_cast_001_ability_of_a_spell_on_the_stack() {
    assert!(!refused("Instant", storm("STACK")));
    let (mut w, _) = main_phase();
    let spell = aimed(&mut w, P2, storm("STACK"), P1);
    let feed = use_of(spell, "test.feed");
    assert!(!w.priority_actions(P1).contains(&feed), "no land card");
    for p in [P1, P2] {
        put(&mut w, p, ZoneKind::Hand, "Land");
        assert!(w.priority_actions(p).contains(&feed));
    }
    let w = act(&w, P1, feed.clone());
    assert_eq!(w.play.stack.len(), 2);
    let w = agreed(&w);
    assert_eq!(counters(&w, spell, "charge"), 2);
    assert_eq!(target_of(&w, spell), ChoiceTarget::Player(P2));
    let had = life(&w, P2);
    assert_eq!(life(&agreed(&w), P2), had - 3);
    // Not from a hand.
    let held = put(&mut w.clone(), P1, ZoneKind::Hand, "Instant");
    assert!(!w.priority_actions(P1).contains(&use_of(held, "test.feed")));
}

/// Once the player `$p` with a pact counter loses, copies of the artifacts and creatures they had.
fn pact() -> Value {
    let has = json!({"PLAYER_ATTR":{"ref":"BOUND","var":"$p","attr":{"COUNTERS":"pact"}}});
    let is = |name: &str| json!({"ATTR":{"ref":"BOUND","var":"$o","attr":{"IS_TYPE":name}}});
    let sum = json!({"MATH":{"op":"ADD","lhs":is("Artifact"),"rhs":is("Creature")}});
    json!({"op":"CREATE_DELAYED_TRIGGER","captures":{"$p":bound("$p")},"oneShot":true,
        "trigger":{"mode":"EVENT","event":{"kind":"PLAYER_LOST","subject":bound("$p"),
            "bind":{"controlled":"$theirs"}}},
        "effect":[{"op":"IF","cond":compare(has, "GE", exactly(1)),"then":[
            {"op":"FOR_EACH","bind":"$o","iterator":bound("$theirs"),"includeGone":true,
                "body":[{"op":"IF","cond":compare(sum, "GE", exactly(1)),
                    "then":[{"op":"CREATE_COPY_TOKEN","of":bound("$o")}]}]}]}]})
}

/// REQ-EVENT-002, REQ-DSL-004. CR 608.2h. What a player who lost controlled is known.
#[test]
fn req_event_002_what_a_loser_controlled() {
    let has = json!({"PLAYER_ATTR":{"ref":"BOUND","var":"$p","attr":{"COUNTERS":"pact"}}});
    let deal = json!([{"op":"IF","cond":compare(has, "EQ", exactly(0)),"then":[
        {"op":"MAY","player":bound("$p"),"body":[
            {"op":"DISCARD","player":bound("$p"),"count":{"COUNT":{"zones":["HAND"],
                "pred":"OWNED_BY","player":bound("$p")}}},
            {"op":"DRAW","player":bound("$p"),"count":exactly(1)},
            {"op":"PUT_COUNTERS","objects":bound("$p"),"kind":"pact","count":exactly(1)},
            pact()]}]}]);
    let watch = json!([{"kind":"TRIGGERED","abilityId":"test.pact","trigger":{"mode":"EVENT",
        "event":{"kind":"DAMAGE_DEALT","subject":{"ref":"SELF"},"bind":{"recipient":"$p"},
            "filters":{"combat":true,"recipient":{"pred":"IS_PLAYER"}}}},"effect":deal}]);
    assert!(!refused("Creature", watch));
    let (mut w, source) = main_phase();
    for (name, card_type) in [
        ("Test Relic", "Artifact"),
        ("Test Beast", "Creature"),
        ("Test Charm", "Enchantment"),
    ] {
        let id = put(&mut w, P2, ZoneKind::Battlefield, card_type);
        named(&mut w, id, name);
    }
    put(&mut w, P2, ZoneKind::Library, "Sorcery");
    // A definition that asks for these facts is in the game.
    let watcher = json!([{"kind":"SPELL","abilityId":"test.deal","effect":[
        {"op":"CHOOSE_FROM","bind":"$p","choice":{"chooser":me(),"kind":"PLAYER","min":exactly(1),
            "max":exactly(1),"candidates":{"PLAYERS":{"ref":"EACH_OPPONENT"}}},"body":deal}]}]);
    set(&mut w, source, watcher.clone());
    let step = watcher[0]["effect"][0].clone();
    let mut w = answered(
        &w,
        move |w, c| {
            w.instruction(
                c,
                &super::environment::context(P1, source),
                &op(step.clone()),
            )
        },
        agree,
    );
    w.game
        .player_mut(P2)
        .unwrap()
        .set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
    w.departures().unwrap();
    assert_eq!(w.play.waiting.len(), 1);
    let w = agreed(&w);
    assert_eq!(tokens(&w), ["Test Beast", "Test Relic"]);
}

fn forge(price: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.forge","timing":"SORCERY","cost":[
        {"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","count":exactly(1),"selector":{
            "zones":["GRAVEYARD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
                {"pred":"OWNED_BY","player":me()}]}}],
        "activationPrice":{"op":"INCREASE","manaCostOf":price},
        "effect":[{"op":"CREATE_COPY_TOKEN","of":bound("$costExiled")}]}])
}

/// REQ-CAST-001. CR 118.6, 601.2b. The exiled card sets the mana that the same cost asks for.
#[test]
fn req_cast_001_mana_cost_of_the_exiled_card() {
    let abilities = forge(bound("$costExiled"));
    assert!(!refused("Artifact", abilities.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, abilities);
    let action = use_of(source, "test.forge");
    let mut cards = vec![];
    for (name, mana) in [("Test Colt", "{X}{2}"), ("Test Whale", "{6}")] {
        let id = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
        named(&mut w, id, name);
        cost(&mut w, id, mana);
        cards.push(id);
    }
    add_mana(&mut w, P1, 1);
    assert!(!w.priority_actions(P1).contains(&action));
    add_mana(&mut w, P1, 1);
    assert!(w.priority_actions(P1).contains(&action));
    let w = act(&w, P1, action);
    assert!(w.available_pool(P1, None).is_empty());
    assert!(w.zones.object(cards[0]).is_none() && w.zones.object(cards[1]).is_some());
    assert_eq!(tokens(&agreed(&w)), ["Test Colt"]);
}

/// REQ-ING-008. Unknown members and shapes that couldn't work are refused.
#[test]
fn req_ing_008_malformed_shapes() {
    let mut event = duel();
    event[0]["trigger"]["event"]["filters"]["changedBy"] = json!(true);
    assert!(refused("Enchantment", event));
    let mut event = duel();
    event[0]["trigger"]["event"]["kind"] = json!("SACRIFICED");
    assert!(refused("Enchantment", event));
    let mut alone = awake();
    alone.as_array_mut().unwrap().drain(..3);
    assert!(refused("Enchantment", lasting(alone)));
    let mut own = awake();
    own[0]["affected"] = json!({"ref":"SELF"});
    assert!(refused("Enchantment", lasting(own)));
    let mut more = awake();
    more[3]["keyword"] = json!("OTHER");
    assert!(refused("Enchantment", lasting(more)));
    let mut draw = wheel();
    draw[0]["match"]["filters"]["cyclingOf"] = json!(true);
    assert!(refused("Enchantment", draw));
    let mut thanks = helped();
    thanks[1]["trigger"]["event"]["kind"] = json!("DIES");
    assert!(refused("Creature", thanks));
    let attr = json!({"ATTR":{"ref":"SELF","attr":{"IS_TYPE":7}}});
    assert!(serde_json::from_value::<ValueExpressionAST>(attr).is_err());
    let attr = json!({"ATTR":{"ref":"SELF","attr":{"IS_TYPE":"Artifact"}}});
    let read: ValueExpressionAST = serde_json::from_value(attr.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), attr);
}
