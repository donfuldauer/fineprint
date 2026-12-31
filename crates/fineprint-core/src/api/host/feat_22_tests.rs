// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Cards exiled with a permanent, tokens created with it, the permanent that a manifest action
//! makes, and modes that need different targets (REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::actions::ActionHost;
use crate::api::IRulesEngine;
use crate::interp::{EvalContext, InterpEnv, Referent};
use fineprint_dsl::ability::AbilityAST;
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

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

const LINK: &str = "action.linked.exiled.test";

/// The cards exiled with the source.
fn kept() -> Value {
    json!({"zones":["EXILE"],"pred":"SAME_AS","ref":"LINKED","linkId":LINK})
}

/// Files `cards` as exiled with `source`.
fn keep(w: &mut World, source: ObjectId, cards: Vec<ObjectId>) {
    crate::effects::FlowHost::remember(
        w,
        Some(source),
        LINK,
        fineprint_dsl::effect::MemoryStore::Linked,
        crate::effects::Remembered::Objects(cards),
    )
    .unwrap();
    live(w);
}

fn power(w: &World, id: ObjectId) -> Option<i64> {
    InterpEnv::object(w, id).unwrap().power
}

/// A +N/+0 bonus of the source itself.
fn grows(amount: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.grows","linkIds":[LINK],"effects":[
        {"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},"modification":
            {"op":"MODIFY_PT","power":amount,"toughness":{"LITERAL":0}}}]}])
}

/// REQ-LAYER-003. CR 607.2a. A size counts the cards exiled with the permanent while they are there.
#[test]
fn req_layer_003_size_counts_linked_exiled_cards() {
    let (mut w, source) = main_phase();
    let count = grows(json!({"COUNT":kept()}));
    assert!(!refused("Creature", count.clone()));
    let base = power(&w, source).unwrap();
    set(&mut w, source, count);
    assert_eq!(power(&w, source), Some(base));
    let cards = [(); 2].map(|()| put(&mut w, P2, ZoneKind::Exile, "Creature"));
    let _other = put(&mut w, P2, ZoneKind::Exile, "Creature");
    keep(&mut w, source, cards.to_vec());
    assert_eq!(power(&w, source), Some(base + 2));
    let total = json!({"AGGREGATE":{"op":"SUM","attr":"POWER","selector":kept()}});
    let mut strong = w.clone();
    set(&mut strong, source, grows(total));
    assert_eq!(power(&strong, source), Some(base + 4));
    w.zones
        .move_object(&mut w.ids, cards[0], MoveRequest::new(ZoneKind::Graveyard))
        .unwrap();
    live(&mut w);
    assert_eq!(power(&w, source), Some(base + 1));
    let mut limited = kept();
    limited["count"] = json!({"LITERAL":1});
    assert!(refused("Creature", grows(json!({"COUNT":limited}))));
}

/// REQ-EVENT-001. CR 607.2a, 614.12a. The card that a permanent exiled as it entered is exiled with
/// that permanent.
#[test]
fn req_event_001_exile_as_it_enters_is_linked() {
    let selection = "action.linked.selection.test";
    let mut abilities = grows(json!({"COUNT":kept()}));
    abilities.as_array_mut().unwrap().push(json!({
        "kind":"REPLACEMENT","abilityId":"test.enters","linkIds":[LINK],
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"INSTEAD","instructions":[
            {"op":"REMEMBER","key":selection,"into":"MEMORY","objects":
                {"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":me()}},
            {"op":"MOVE","objects":{"ref":"REMEMBERED","key":selection},"toZone":"EXILE"}]}]}));
    let (mut w, source) = main_phase();
    let giant = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, giant, abilities);
    for _ in 0..3 {
        put(&mut w, P1, ZoneKind::Graveyard, "Artifact");
    }
    let card = w.zones.object(giant).unwrap().card;
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$x".into(), vec![Referent::Object(giant)]);
    run_as(
        &mut w,
        &ctx,
        json!({"op":"MOVE","objects":{"ref":"BOUND","var":"$x"},"toZone":"BATTLEFIELD"}),
    );
    let giant = w.zones.object_of_card(card).unwrap();
    assert!(w.permanents.get(giant).is_some());
    assert_eq!(power(&w, giant), Some(5));
}

/// REQ-CORE-004. CR 406.3. A player can look at cards exiled face down with a permanent without a
/// permission to play them.
#[test]
fn req_core_004_looking_at_linked_face_down_cards() {
    let law = |more: Value| {
        let mut law = json!({"type":"RULE","kind":"ZONE_RULE","action":"LOOK_AT_EXILED",
            "players":me(),"objects":{"ref":"LINKED","linkId":LINK}});
        for (key, value) in more.as_object().unwrap() {
            law[key] = value.clone();
        }
        let mut ability = rule(law);
        ability[0]["linkIds"] = json!([LINK]);
        ability
    };
    assert!(!refused("Creature", law(json!({}))));
    for more in [json!({"objects":kept()}), json!({"zone":"EXILE"})] {
        assert!(refused("Creature", law(more.clone())), "{more}");
    }
    let (mut w, source) = main_phase();
    let [linked, other] = [(); 2].map(|()| {
        let id = put(&mut w, P2, ZoneKind::Library, "Creature");
        let mut request = MoveRequest::new(ZoneKind::Exile);
        request.face_down = true;
        w.zones.move_object(&mut w.ids, id, request).unwrap().new
    });
    keep(&mut w, source, vec![linked]);
    let knows = |w: &World, p, id| w.play.knowledge.can_identify(&w.zones, p, id) == Ok(true);
    assert!(!knows(&w, P1, linked));
    set(&mut w, source, law(json!({})));
    assert!(knows(&w, P1, linked));
    assert!(!knows(&w, P1, other) && !knows(&w, P2, linked));
    assert!(!w.cast_candidates(P1).iter().any(|c| c.object == linked));
}

/// REQ-CAST-001. CR 601.3. One of the cards exiled with a permanent can be cast each turn for what it
/// costs.
#[test]
fn req_cast_001_linked_cards_once_each_turn() {
    let law = |limit: &str| {
        let mut ability = rule(
            json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST",
            "zone":"EXILE","players":me(),"oncePerTurn":limit,"objects":kept()}),
        );
        ability[0]["linkIds"] = json!([LINK]);
        ability
    };
    assert!(!refused("Enchantment", law("EACH")));
    assert!(refused("Enchantment", law("ALL")));
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
    face(&mut w, card).mana_cost = Some(serde_json::from_value(json!("{0}")).unwrap());
    let offered = |w: &World| w.cast_candidates(P1).iter().any(|c| c.object == card);
    set(&mut w, source, law("EACH"));
    assert!(!offered(&w));
    keep(&mut w, source, vec![card]);
    assert!(offered(&w));
    let used = "turn.accepted.cast.test.rule.grant".to_owned();
    w.play.used_turn.insert((source, used), 1);
    live(&mut w);
    assert!(!offered(&w));
}

/// REQ-DSL-015. CR 607.2. A permanent remembers all tokens that its instructions made.
#[test]
fn req_dsl_015_tokens_created_with_a_permanent() {
    let create = |modifiers: Value| {
        let mut step = json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},"controller":me(),
            "inline":{"cardTypes":["Creature"],"power":1,"toughness":1}});
        if modifiers != json!({}) {
            step["modifiers"] = modifiers;
        }
        step
    };
    let ability = |step: Value| json!([{"kind":"SPELL","abilityId":"a","effect":[step]}]);
    let all = create(json!({"rememberAs":"test.created","rememberAppend":true}));
    round_trip(&all);
    assert!(!refused("Sorcery", ability(all.clone())));
    let alone = create(json!({"rememberAppend":true}));
    assert!(refused("Sorcery", ability(alone)));
    let (mut w, source) = main_phase();
    let before = w.permanents.ids().len();
    run(&mut w, source, create(json!({})));
    for _ in 0..3 {
        run(&mut w, source, all.clone());
    }
    assert_eq!(w.permanents.ids().len(), before + 4);
    let ctx = w.linked_context(P1, source);
    run_as(
        &mut w,
        &ctx,
        json!({"op":"DESTROY","objects":{"ref":"REMEMBERED","key":"test.created"}}),
    );
    assert_eq!(w.permanents.ids().len(), before + 1);
}

/// REQ-DSL-015. CR 701.40a. What follows a manifest action can name the permanent it made.
#[test]
fn req_dsl_015_following_a_manifested_card() {
    let top = json!({"zones":["LIBRARY"],"count":{"LITERAL":1},
        "ordering":{"by":"ZONE_POSITION","direction":"ASC"},"pred":"OWNED_BY","player":me()});
    let follow = |first: Value| {
        json!({"op":"FOLLOW_MOVE","bind":"$manifested","body":[first,
            {"op":"PUT_COUNTERS","objects":{"ref":"BOUND","var":"$manifested"},"kind":"+1/+1",
                "count":{"LITERAL":1}}]})
    };
    unreadable(follow(json!({"op":"EXPLORE","objects":{"ref":"SELF"}})));
    for name in ["MANIFEST", "CLOAK"] {
        let step = follow(json!({"op":name,"objects":top}));
        round_trip(&step);
        let (mut w, source) = main_phase();
        put(&mut w, P1, ZoneKind::Library, "Artifact");
        let before = w.permanents.ids();
        run(&mut w, source, step);
        let made: Vec<_> = w
            .permanents
            .ids()
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();
        assert_eq!(made.len(), 1, "{name}");
        assert_eq!(power(&w, made[0]), Some(3), "{name}");
    }
}

/// REQ-DSL-006. CR 700.2. Modes that need different targets belong to a triggered ability, and each
/// of them has one required target.
#[test]
fn req_dsl_006_modes_with_different_targets() {
    let ability = |kind: &str, min: i64| {
        let mode = |n: usize| {
            json!({"id":format!("m{n}"),"targets":[{"slot":n,"min":min,"max":1,
                "selector":{"pred":"IS_PLAYER"}}],
                "effect":[{"op":"DRAW","player":{"ref":"TARGET","slot":n},"count":{"LITERAL":1}}]})
        };
        let mut a = json!({"kind":kind,"abilityId":"a","effect":[],"modes":
            {"min":1,"max":2,"differentTargets":true,"modes":[mode(0),mode(1)]}});
        if kind == "TRIGGERED" {
            a["trigger"] =
                json!({"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}});
        }
        a
    };
    let good = ability("TRIGGERED", 1);
    let read: AbilityAST = serde_json::from_value(good.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), good);
    assert!(!refused("Creature", json!([good])));
    assert!(refused("Creature", json!([ability("TRIGGERED", 0)])));
    assert!(refused("Sorcery", json!([ability("SPELL", 1)])));
}
