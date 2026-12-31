// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Random and related targets, one copy for each target, the card exiled as a cost, entries that
//! depend on the copy or on an opponent, listed face-down characteristics and trials
//! (REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, Proposal};
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget, Status};
use crate::interp::{EvalContext, InterpEnv, Referent, eval_value};
use crate::resolve::{EntryKind, StackEntry};
use fineprint_dsl::ability::{AbilityAST, TargetSlotAST};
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

fn hand(w: &World, p: PlayerId) -> usize {
    w.zones.contents(ZoneId::Hand(p)).len()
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

fn target() -> Value {
    json!({"ref":"TARGET","slot":0})
}

fn place(w: &mut World, c: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    w.place_triggers(&[P1, P2], c).map(|_| ())
}

fn slot(n: u32, more: Value) -> Value {
    let mut slot = json!({"slot":n,"min":1,"max":1,
        "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}});
    for (key, value) in more.as_object().unwrap() {
        slot[key] = value.clone();
    }
    slot
}

/// A definition of this type with `abilities`, put onto the stack as a spell of P1 with `targets`.
fn cast(
    w: &mut World,
    card_type: &str,
    abilities: Value,
    targets: Vec<Vec<ChoiceTarget>>,
) -> ObjectId {
    let held = put(w, P1, ZoneKind::Hand, card_type);
    set(w, held, abilities);
    let req = CastRequest {
        caster: P1,
        object: held,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spell = w.put_on_stack(&req);
    let proposal = Proposal {
        targets,
        ..Proposal::default()
    };
    w.finish_entry(&req, spell, &proposal).unwrap();
    spell
}

/// REQ-DSL-005, REQ-CORE-006. CR 603.3d. The game picks a random target of a trigger, asks nobody
/// and repeats its choice for the same seed.
#[test]
fn req_dsl_005_random_target_of_a_trigger() {
    let (mut w, source) = main_phase();
    let others = [0, 1, 2].map(|_| put(&mut w, P2, ZoneKind::Battlefield, "Creature"));
    let theirs = json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY",
        "player":{"ref":"EACH_OPPONENT"}});
    let trigger = |targets: Value| {
        json!([{"kind":"TRIGGERED","abilityId":"test.random","targets":targets,
            "trigger":{"mode":"EVENT","event":{"kind":"DRAWN","subject":me()}},
            "effect":[{"op":"DESTROY","objects":target()}]}])
    };
    let random = json!([slot(0, json!({"random":true,"selector":theirs}))]);
    let ability = trigger(random.clone());
    let read: Vec<AbilityAST> = serde_json::from_value(ability.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap()[0]["targets"], random);
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    let play = || {
        let step = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            let ctx = super::environment::context(P1, source);
            let draw = json!({"op":"DRAW","player":me(),"count":{"LITERAL":1}});
            w.instruction(c, &ctx, &op(draw))?;
            place(w, c)
        };
        answered(&w, step, |q| {
            assert!(!matches!(q.payload, ChoicePayload::ChooseTargets { .. }));
            None
        })
    };
    let done = play();
    let [chosen] = done.play.stack.last().unwrap().targets.as_slice() else {
        panic!("one target");
    };
    assert!(
        others
            .iter()
            .any(|&id| chosen.target == ChoiceTarget::Object(id))
    );
    assert_eq!(done.state_hash(), play().state_hash());
    for bad in [
        json!([slot(0, json!({"random":false}))]),
        json!([slot(0, json!({"random":true,"min":0}))]),
        json!([slot(0, json!({"random":true})), slot(1, json!({}))]),
    ] {
        assert!(serde_json::from_value::<Vec<AbilityAST>>(trigger(bad)).is_err());
    }
    let spell = json!([{"kind":"SPELL","abilityId":"test.spell","targets":random,"effect":[]}]);
    assert!(serde_json::from_value::<Vec<AbilityAST>>(spell).is_err());
}

/// REQ-DSL-003. CR 205.3m. The greatest number of creatures with a creature type in common.
#[test]
fn req_dsl_003_most_common_creature_type() {
    let (mut w, source) = main_phase();
    for types in [vec!["Elf", "Druid"], vec!["Elf"], vec!["Bird"], vec![]] {
        let id = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
        face(&mut w, id).subtypes = types.into_iter().map(String::from).collect();
    }
    live(&mut w);
    let count = |more: Value| -> Result<ValueExpressionAST, _> {
        let mut body = json!({"attr":"CREATURE_TYPE","selector":{"zones":["BATTLEFIELD"],
            "pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}});
        for (key, value) in more.as_object().unwrap() {
            body[key] = value.clone();
        }
        serde_json::from_value(json!({ "DISTINCT": body }))
    };
    let ctx = super::environment::context(P1, source);
    let value = |v| eval_value(&w, &ctx, &v).unwrap();
    assert_eq!(value(count(json!({})).unwrap()), 3);
    assert_eq!(value(count(json!({"largest":true})).unwrap()), 2);
    assert!(count(json!({"largest":false})).is_err());
    assert!(count(json!({"largest":true,"attr":"POWER"})).is_err());
}

/// REQ-DSL-005. CR 115.3. A third target differs from both earlier ones, also as the spell resolves.
#[test]
fn req_dsl_005_three_different_targets() {
    let different = json!({"previous":"DIFFERENT"});
    let slots = json!([
        slot(0, json!({})),
        slot(1, different.clone()),
        slot(2, different)
    ]);
    let effect: Vec<Value> = [0, 1, 2]
        .map(|n| json!({"op":"DESTROY","objects":{"ref":"TARGET","slot":n}}))
        .to_vec();
    let ability =
        json!([{"kind":"SPELL","abilityId":"test.spell","targets":slots,"effect":effect}]);
    assert!(!refused("Sorcery", ability.clone()));

    let (mut w, _) = main_phase();
    let [a, b] = [0, 1].map(|_| put(&mut w, P2, ZoneKind::Battlefield, "Creature"));
    let creatures = w.permanents.ids();
    let legal: Vec<_> = creatures
        .iter()
        .copied()
        .map(ChoiceTarget::Object)
        .collect();
    let make = |previous| crate::choice::TargetSlot {
        min: 1,
        max: 1,
        legal: legal.clone(),
        current: vec![],
        groups: vec![],
        distinct_groups: false,
        constraint: None,
        previous,
    };
    use fineprint_dsl::ability::PreviousTarget::Different;
    let slots = [make(None), make(Some(Different)), make(Some(Different))];
    let found = crate::choice::TargetSlot::minimum_answer(&slots);
    assert_eq!(found.is_some(), legal.len() >= 3);
    let few: Vec<_> = slots
        .iter()
        .cloned()
        .map(|s| crate::choice::TargetSlot {
            legal: vec![ChoiceTarget::Object(a), ChoiceTarget::Object(b)],
            ..s
        })
        .collect();
    assert_eq!(crate::choice::TargetSlot::minimum_answer(&few), None);
    let [a, b] = [a, b].map(|id| vec![ChoiceTarget::Object(id)]);
    let repeated = [a.clone(), b.clone(), a.clone()];
    let prior = crate::choice::TargetSlot::prior(&slots, &repeated, 2).unwrap();
    assert_eq!(prior.len(), 2);
    assert!(!slots[2].follows(Some(&prior), &a) && !slots[2].follows(Some(&prior), &b));
}

/// REQ-DSL-005. CR 113.9. A stack selector can name activated abilities as one of its kinds.
#[test]
fn req_dsl_005_activated_abilities_in_a_mixed_stack_selector() {
    let (mut w, source) = main_phase();
    let id = w.ids.issue().unwrap();
    w.play.stack.push(StackEntry {
        id,
        source: Some(source),
        owner: P2,
        controller: P2,
        kind: EntryKind::Activated,
        targets: vec![],
        instructions: vec![],
        has_intervening_if: false,
    });
    let found = |w: &World, kind: &str| {
        let slot = slot(
            0,
            json!({"selector":{"zones":["STACK"],"op":"OR","conditions":[
            {"pred":"HAS_DESIGNATION","kind":kind},
            {"op":"AND","conditions":[{"pred":"IS_CARD_OR_TOKEN"},
                {"op":"NOT","condition":{"pred":"IS_CREATURE"}}]}]}}),
        );
        let slot: TargetSlotAST = serde_json::from_value(slot).unwrap();
        w.raw_candidates(&super::environment::context(P1, source), &slot)
    };
    assert_eq!(found(&w, "ACTIVATED_ABILITY"), [ChoiceTarget::Object(id)]);
    assert!(found(&w, "TRIGGERED_ABILITY").is_empty());
}

/// REQ-CORE-004. CR 614.12a. A permanent enters under the control of an opponent of its
/// controller's choice.
#[test]
fn req_core_004_enters_under_a_chosen_opponent() {
    let (mut w, _) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Artifact");
    let card = w.zones.object(held).unwrap().card;
    set(
        &mut w,
        held,
        json!([{"kind":"REPLACEMENT","abilityId":"test.enter","tierHint":"CONTROL_ETB",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"controller":"CHOSEN_OPPONENT"}}]}]),
    );
    let enter = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.put_onto_battlefield(c, P1, held).map(|_| ())
    };
    let w = answered(&w, enter, |_| None);
    let id = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.permanents.get(id).unwrap().controller(), P2);
    assert_eq!(w.zones.object(id).unwrap().owner, P1);
}

/// REQ-DSL-015. CR 701.27h. A static ability asks whether its permanent is transformed.
#[test]
fn req_dsl_015_transformed_in_a_static_ability() {
    let (mut w, source) = main_phase();
    let base = power(&w, source).unwrap();
    let ability = json!([{"kind":"STATIC","abilityId":"test.count","effects":[
        {"type":"CHAR","layer":"7c","affected":{"zones":["BATTLEFIELD"],
            "pred":"HAS_DESIGNATION","kind":"TRANSFORMED"},
            "modification":{"op":"MODIFY_PT","power":2,"toughness":0}}]}]);
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    assert_eq!(power(&w, source), Some(base));
}

/// REQ-DSL-005. CR 601.2c. One target card from each opponent's graveyard.
#[test]
fn req_dsl_005_a_target_in_each_opponents_graveyard() {
    let theirs = json!({"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"}});
    let each =
        |min: u32| json!({"slot":0,"min":min,"max":u32::MAX,"perOpponent":true,"selector":theirs});
    for min in [0, 1] {
        assert!(!refused(
            "Sorcery",
            json!([{"kind":"SPELL","abilityId":"test.spell","targets":[each(min)],
                "effect":[{"op":"MOVE","objects":target(),"toZone":"EXILE"}]}])
        ));
    }
    let (mut w, source) = main_phase();
    put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let cards = [0, 1].map(|_| put(&mut w, P2, ZoneKind::Graveyard, "Creature"));
    let slot: TargetSlotAST = serde_json::from_value(each(1)).unwrap();
    let found = w.candidates(&super::environment::context(P1, source), &slot);
    assert_eq!(found, cards.map(ChoiceTarget::Object));
    assert_eq!(w.controller_groups(&found, None).len(), 1);
}

/// REQ-DSL-004. CR 109.5. A comparison about a player names that player.
#[test]
fn req_dsl_004_a_player_compared_with_another() {
    let (mut w, source) = main_phase();
    put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    let cards =
        |player: Value| json!({"COUNT":{"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":player}});
    let compare = |lhs: Value, rhs: Value| -> fineprint_dsl::expr::PredicateAST {
        serde_json::from_value(json!({"op":"AND","conditions":[{"pred":"IS_PLAYER"},
            {"pred":"COMPARE","cmp":"GT","lhs":lhs,"rhs":rhs}]}))
        .unwrap()
    };
    let affected = json!({"ref":"AFFECTED"});
    let ctx = super::environment::context(P1, source);
    let holds = |p, who| crate::interp::eval_predicate_player(&w, &ctx, p, who).unwrap();
    let more = compare(cards(affected), cards(me()));
    assert!(holds(&more, P2) && !holds(&more, P1));
    let size = |r: &str| json!({"PLAYER_ATTR":{"ref":r,"attr":"HAND_SIZE"}});
    let hand_size = compare(size("AFFECTED"), size("EACH_OPPONENT"));
    let (one, two) = (hand(&w, P1), hand(&w, P2));
    assert_eq!(holds(&hand_size, P1), one > two);
}

/// REQ-CAST-003. CR 707.10e. A spell is copied for each other creature that it could target.
#[test]
fn req_cast_003_a_copy_for_each_other_target() {
    let (mut w, source) = main_phase();
    let [a, b, c] = [0, 1, 2].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let ability = json!([{"kind":"SPELL","abilityId":"test.spell","targets":[slot(0, json!({}))],
        "effect":[{"op":"TAP_OR_UNTAP","action":"TAP","objects":target()}]}]);
    let spell = cast(
        &mut w,
        "Instant",
        ability,
        vec![vec![ChoiceTarget::Object(a)]],
    );
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(spell)]);
    let mut copy = json!({"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"BOUND","var":"$it"},
        "forEachTarget":mine()});
    round_trip(&copy);
    run_as(&mut w, &ctx, copy.clone());
    let aimed: Vec<_> = w.play.stack[1..]
        .iter()
        .flat_map(|e| e.targets.iter().map(|t| t.target))
        .collect();
    assert_eq!(aimed.len(), w.play.stack.len() - 1);
    for id in [source, b, c] {
        assert!(aimed.contains(&ChoiceTarget::Object(id)));
    }
    assert_eq!(aimed.len(), 3);
    assert!(!aimed.contains(&ChoiceTarget::Object(relic)));
    copy["newTargets"] = json!(true);
    unreadable(copy);
}

/// REQ-CAST-001. CR 400.7, 608.2h. An effect moves the card that was exiled for its cost.
#[test]
fn req_cast_001_card_exiled_as_a_cost() {
    let (mut w, source) = main_phase();
    let f = face(&mut w, source);
    f.card_types = vec!["Artifact".into()];
    f.subtypes = vec![];
    (f.power, f.toughness) = (None, None);
    let paid = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let card = w.zones.object(paid).unwrap().card;
    let ability = json!([{"kind":"ACTIVATED","abilityId":"test.feed",
        "cost":[{"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","count":{"LITERAL":1},
            "selector":{"zones":["GRAVEYARD"],"pred":"IS_CREATURE"}}],
        "effect":[{"op":"MOVE","objects":{"ref":"BOUND","var":"$costExiled"},"toZone":"HAND"}]}]);
    assert!(!refused("Artifact", ability.clone()));
    set(&mut w, source, ability);
    let action = ChoiceResponse::Activate {
        object: source,
        ability_id: "test.feed".into(),
    };
    let mut w = answered(
        &w,
        move |w, c| w.try_take_action(P1, &action, c).map(|_| ()),
        |_| None,
    );
    let at = |w: &World| {
        w.zones
            .object(w.zones.object_of_card(card).unwrap())
            .unwrap()
            .zone
    };
    assert_eq!(at(&w), ZoneId::Exile);
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    assert_eq!(at(&w), ZoneId::Hand(P1));
}

/// REQ-OBJ-002. CR 707.9. What an entry copy also has can depend on what it copies.
#[test]
fn req_obj_002_entry_copy_with_a_condition() {
    let ability = |part: Value| {
        json!([{"kind":"REPLACEMENT","abilityId":"test.copy","tierHint":"COPY_ETB",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"COPY_ENTRY","selector":{"zones":["BATTLEFIELD"],
                "pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},"conditional":[part]}]}])
    };
    let part = json!({"if":{"pred":"IS_CREATURE"},"entryCounters":{"shield":{"LITERAL":1}},
        "grants":[{"kind":"KEYWORD","abilityId":"test.added","keyword":"INDESTRUCTIBLE"}]});
    let read: Vec<AbilityAST> = serde_json::from_value(ability(part.clone())).unwrap();
    let written = serde_json::to_value(read).unwrap();
    assert_eq!(written[0]["replaceWith"][0]["conditional"], json!([part]));
    let nothing = json!({"if":{"pred":"IS_CREATURE"}});
    assert!(serde_json::from_value::<Vec<AbilityAST>>(ability(nothing)).is_err());
    for creature in [true, false] {
        let (mut w, _) = main_phase();
        let relic = put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
        if creature {
            let f = face(&mut w, relic);
            f.card_types.push("Creature".into());
            f.power = Some(ValueExpressionAST::Literal(1));
            f.toughness = Some(ValueExpressionAST::Literal(1));
        }
        let held = put(&mut w, P1, ZoneKind::Hand, "Artifact");
        let card = w.zones.object(held).unwrap().card;
        set(&mut w, held, ability(part.clone()));
        let enter = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.put_onto_battlefield(c, P1, held).map(|_| ())
        };
        let w = answered(&w, enter, |_| None);
        let id = w.zones.object_of_card(card).unwrap();
        let view = InterpEnv::object(&w, id).unwrap();
        assert_eq!(
            view.counters.get("shield").copied().unwrap_or(0),
            i64::from(creature)
        );
        assert_eq!(view.characteristics.abilities.len(), usize::from(creature));
    }
}

/// REQ-ZONE-001. CR 708.2, 708.8. A card enters face down with the characteristics that the effect
/// lists, and has its own again face up.
#[test]
fn req_zone_001_listed_face_down_characteristics() {
    let (mut w, source) = main_phase();
    let dead = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let card = w.zones.object(dead).unwrap().card;
    let listed = json!({"power":3,"toughness":4,"cardTypes":["Artifact","Creature"],
        "subtypes":["Golem"]});
    let step = json!({"op":"MOVE","objects":{"zones":["GRAVEYARD"]},"toZone":"BATTLEFIELD",
        "faceDown":true,"faceDownAs":listed});
    round_trip(&step);
    run(&mut w, source, step.clone());
    let id = w.zones.object_of_card(card).unwrap();
    let view = InterpEnv::object(&w, id).unwrap();
    assert_eq!((view.power, view.toughness), (Some(3), Some(4)));
    assert!(view.characteristics.subtypes.contains("Golem") && view.face_down);
    assert!(view.characteristics.card_types.contains("Artifact"));
    assert!(view.characteristics.names.is_empty());
    let down = json!({"op":"TURN_FACE_DOWN","objects":mine(),"faceDownAs":listed});
    round_trip(&down);
    run(&mut w, source, down);
    assert_eq!(power(&w, source), Some(3));
    let up = json!({"op":"TURN_FACE_UP","objects":{"zones":["BATTLEFIELD"]}});
    run(&mut w, source, up);
    live(&mut w);
    assert_eq!(power(&w, id), Some(2));
    let mut bad = step;
    bad["faceDown"] = json!(false);
    unreadable(bad.clone());
    bad["faceDown"] = json!(true);
    bad["faceDownAs"] = json!({"power":1,"toughness":1,"cardTypes":["Artifact"]});
    unreadable(bad);
}

/// REQ-TURN-002. CR 508.4. A moved card enters attacking the player that the effect names.
#[test]
fn req_turn_002_a_moved_card_attacks_a_named_player() {
    use crate::permanent::{AttackState, AttackTarget};
    let (mut w, source) = main_phase();
    let dead = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let card = w.zones.object(dead).unwrap().card;
    w.begin_phase(Phase::Combat).unwrap();
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$foe".into(), vec![Referent::Player(P2)]);
    let step = json!({"op":"MOVE","objects":{"zones":["GRAVEYARD"]},"toZone":"BATTLEFIELD",
        "attacking":{"ref":"BOUND","var":"$foe"}});
    round_trip(&step);
    run_as(&mut w, &ctx, step);
    let id = w.zones.object_of_card(card).unwrap();
    assert_eq!(
        w.permanents.get(id).unwrap().combat().attack,
        AttackState::Attacking(Some(AttackTarget::Player(P2)))
    );
    unreadable(
        json!({"op":"MOVE","objects":{"zones":["GRAVEYARD"]},"toZone":"BATTLEFIELD",
        "attacking":"$foe"}),
    );
}

/// REQ-DSL-010. CR 611.2a. A permission can last until the end of another player's next turn.
#[test]
fn req_dsl_010_until_the_end_of_another_players_next_turn() {
    use fineprint_dsl::effect::DurationAST;
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Exile, "Instant");
    let theirs = json!({"kind":"UNTIL_END_OF_NEXT_TURN_OF","player":{"ref":"BOUND","var":"$p"}});
    let grant = json!({"op":"PLAY_PERMISSION_GRANT","objects":{"ref":"BOUND","var":"$c"},
        "duration":theirs,"who":{"ref":"BOUND","var":"$p"}});
    round_trip(&grant);
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings.insert("$p".into(), vec![Referent::Player(P2)]);
    ctx.bindings
        .insert("$c".into(), vec![Referent::Object(card)]);
    let duration: DurationAST = serde_json::from_value(theirs).unwrap();
    let hook = crate::effects::expiry_hook(&w, &ctx, &duration).unwrap();
    assert!(matches!(hook,
        crate::effects::ExpiryHook::CleanupOfNextTurnOf { player, .. } if player == P2));
    run_as(&mut w, &ctx, grant);
    let bad = json!({"kind":"UNTIL_END_OF_TURN","player":me()});
    assert!(serde_json::from_value::<DurationAST>(bad).is_err());
}

/// REQ-ING-010a. A spell with a settled number of targets, a target in exile or a creature of the
/// active player can be tried out.
#[test]
fn req_ing_010a_trials_with_settled_exiled_and_active_targets() {
    let spell = |slot: Value, step: Value| {
        refused(
            "Sorcery",
            json!([{"kind":"SPELL","abilityId":"test.spell","targets":[slot],"effect":[step]}]),
        )
    };
    let creature = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let tap = json!({"op":"TAP_OR_UNTAP","action":"TAP","objects":target()});
    let one = json!({"LITERAL":1});
    for exact in [
        json!({"LITERAL":2}),
        json!({"MATH":{"op":"ADD","lhs":one,"rhs":{"MEMORY":"costPaid.kicker"}}}),
    ] {
        let settled = json!({"slot":0,"min":0,"max":u32::MAX,"selector":creature,
            "xBound":{"exact":exact}});
        assert!(!spell(settled, tap.clone()), "{exact}");
    }
    let exiled = slot(
        0,
        json!({"selector":{"zones":["EXILE"],"op":"AND","conditions":[
        {"pred":"OWNED_BY","player":me()},{"pred":"HAS_KEYWORD","keyword":"FLASHBACK"}]}}),
    );
    let back = json!({"op":"MOVE","objects":target(),"toZone":"HAND"});
    assert!(!spell(exiled, back));
    let active = slot(
        0,
        json!({"selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":{"ref":"ACTIVE_PLAYER"}}]}}),
    );
    assert!(!spell(active, tap));
}
