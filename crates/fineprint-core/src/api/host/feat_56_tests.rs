// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Each kind of counter in turn, choices with a total, what other permanents are as they enter,
//! draws from the bottom, tokens that others take, and small members of costs and permissions
//! (REQ-DSL-010, REQ-EVENT-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{ActivateState, CastKind, CastRequest, CastState, ManaPart};
use crate::choice::{ChoiceResponse, ChoiceSession, ChoiceValue, Status};
use crate::effects::FlowHost;
use crate::interp::{EvalContext, InterpEnv, ObjectView, Referent};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use fineprint_dsl::mana::ManaCostDSL;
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

fn view(w: &World, id: ObjectId) -> ObjectView {
    InterpEnv::object(w, id).unwrap()
}

fn card(w: &World, id: ObjectId) -> CardId {
    w.zones.object(id).unwrap().card
}

fn cost(w: &mut World, id: ObjectId, mana: &str) {
    face(w, id).mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    live(w);
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn mine() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":me()})
}

fn counters(w: &World, id: ObjectId, kind: &str) -> i64 {
    view(w, id).counters.get(kind).copied().unwrap_or(0)
}

fn law(more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":"ZONE_RULE"});
    for (key, v) in more.as_object().unwrap() {
        law[key] = v.clone();
    }
    law
}

fn trigger(event: Value, targets: Value, effect: Value) -> Value {
    let mut ability = json!([{"kind":"TRIGGERED","abilityId":"test.when",
        "trigger":{"mode":"EVENT","event":event},"effect":[effect]}]);
    if !targets.is_null() {
        ability[0]["targets"] = targets;
    }
    ability
}

fn entering(affected: Value, ops: Value) -> Value {
    json!([{"kind":"REPLACEMENT","abilityId":"test.enter",
        "match":{"event":"ENTERS","affected":affected},"replaceWith":ops}])
}

/// One more counter of each kind that `among` names.
fn each_kind(among: Value, objects: Value) -> Value {
    json!({"op":"CHOOSE_FROM","each":true,"bind":"$kind",
        "choice":{"chooser":me(),"kind":"COUNTER_KIND","candidates":{"SELECTOR":among}},
        "body":[{"op":"PUT_COUNTERS","objects":objects,"kind":{"chosen":"$kind"},
            "count":{"LITERAL":1}}]})
}

fn add_counters(w: &mut World, source: ObjectId, kind: &str, n: i64) {
    let step = json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,
        "count":{"LITERAL":n}});
    run(w, source, step);
}

/// The trigger that waits goes on the stack and resolves, with `n` for each number.
fn settle(w: &World, n: i64) -> World {
    answered(
        w,
        |w, c| {
            w.place_triggers(&[P1, P2], c)?;
            w.resolve_top(c).map(|_| ())
        },
        move |q| {
            matches!(
                q.default_on_timeout,
                ChoiceResponse::SubmitChoiceValue {
                    value: ChoiceValue::Number(_)
                }
            )
            .then_some(ChoiceResponse::SubmitChoiceValue {
                value: ChoiceValue::Number(n),
            })
        },
    )
}

/// REQ-DSL-010. CR 122.1. Each kind of counter on an object in turn, without a question.
#[test]
fn req_dsl_010_each_kind_of_counter() {
    let step = each_kind(json!({"ref":"SELF"}), json!({"ref":"SELF"}));
    round_trip(&step);
    let (mut w, source) = main_phase();
    add_counters(&mut w, source, "charge", 2);
    add_counters(&mut w, source, "lore", 1);
    run(&mut w, source, step);
    assert_eq!(counters(&w, source, "charge"), 3);
    assert_eq!(counters(&w, source, "lore"), 2);
}

/// REQ-EVENT-002. CR 122.6, 603.2c. A trigger knows which kinds of counters its event put.
#[test]
fn req_event_002_kinds_of_counters_that_were_put() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let kinds = json!({"ref":"BOUND","var":"$kinds"});
    let ability = trigger(
        json!({"kind":"COUNTERS_PUT","batch":"ONE_OR_MORE","subject":{"ref":"SELF"},
            "bind":{"kinds":"$kinds"}}),
        Value::Null,
        each_kind(
            kinds,
            json!({"zones":["BATTLEFIELD"],"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}),
        ),
    );
    assert!(!refused("Creature", ability.clone()), "{ability}");
    set(&mut w, source, ability);
    add_counters(&mut w, source, "charge", 2);
    assert_eq!(w.play.waiting.len(), 1);
    let w = settle(&w, 1);
    assert_eq!(counters(&w, other, "charge"), 1);
    assert_eq!(counters(&w, other, "lore"), 0);
}

/// REQ-DSL-010. CR 601.2d. A trigger divides up to a number of counters among its targets.
#[test]
fn req_dsl_010_up_to_a_number_of_counters_divided() {
    let step = json!({"op":"PUT_COUNTERS","divided":true,"upTo":true,
        "objects":{"ref":"TARGET","slot":0},"kind":"+1/+1","count":{"LITERAL":3}});
    round_trip(&step);
    let ability = trigger(
        json!({"kind":"LIFE_GAINED","subject":me()}),
        json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}]),
        step,
    );
    assert!(!refused("Creature", ability.clone()), "{ability}");
    for n in [1, 3] {
        let (mut w, source) = main_phase();
        set(&mut w, source, ability.clone());
        run(&mut w, source, gain(json!({"LITERAL":1})));
        let w = settle(&w, n);
        let all = w.permanents.ids().into_iter();
        assert_eq!(all.map(|id| counters(&w, id, "+1/+1")).sum::<i64>(), n);
    }
}

/// REQ-DSL-010. CR 608.2d. The chosen objects together keep within a total.
#[test]
fn req_dsl_010_choice_with_a_total() {
    let step = json!({"op":"MOVE","toZone":"EXILE",
        "objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
        "choice":{"chooser":me(),"kind":"OBJECTS","min":{"LITERAL":0},"max":{"LITERAL":9},
            "total":{"metric":"POWER","max":{"LITERAL":5}}}});
    round_trip(&step);
    let (mut w, source) = main_phase();
    let bears = [(); 4].map(|()| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    let ctx = super::environment::context(P1, source);
    let w = answered(
        &w,
        move |w, c| w.instruction(c, &ctx, &op(step.clone())),
        move |q| {
            let crate::choice::ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload
            else {
                panic!("{q:?}");
            };
            let next = candidates.iter().find(|id| bears.contains(id));
            let objects = next.copied().into_iter().collect();
            Some(ChoiceResponse::SubmitObjectSelection { objects })
        },
    );
    // Of these with power 2, a third no longer fits.
    let left = bears.iter().filter(|id| w.permanents.get(**id).is_some());
    assert_eq!(left.count(), 2);
}

/// REQ-EVENT-001. CR 707.9. A copy has more exceptions if the entering object meets a condition.
#[test]
fn req_event_001_copy_exceptions_with_a_condition() {
    for (test, power) in [("IS_CREATURE", 7), ("IS_LAND", 2)] {
        let ability = entering(
            json!({"ref":"SELF"}),
            json!([{"op":"COPY_ENTRY",
                "selector":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
                "exceptIf":{"if":{"pred":test},"except":{"power":7}}}]),
        );
        let mut ability = ability;
        ability[0]["tierHint"] = json!("COPY_ETB");
        assert!(!refused("Creature", ability.clone()), "{ability}");
        let (mut w, _) = main_phase();
        let relic = put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
        let f = face(&mut w, relic);
        f.card_types.push("Creature".into());
        let size = Some(ValueExpressionAST::Literal(2));
        (f.power, f.toughness) = (size.clone(), size);
        let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
        set(&mut w, held, ability);
        let own = card(&w, held);
        let w = answered(
            &w,
            move |w, c| w.put_onto_battlefield(c, P1, held).map(|_| ()),
            |_| None,
        );
        let id = w.zones.object_of_card(own).unwrap();
        assert_eq!(view(&w, id).power, Some(power), "{test}");
    }
}

/// REQ-CORE-004. CR 121.1. A player draws from the bottom of the library while a rule says so.
#[test]
fn req_core_004_draws_from_the_bottom() {
    let ability = rule(law(json!({"action":"DRAW_FROM_BOTTOM","players":me()})));
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, source) = main_phase();
    for _ in 0..2 {
        put(&mut w, P1, ZoneKind::Library, "Creature");
    }
    set(&mut w, source, ability);
    let library = w.zones.contents(ZoneId::Library(P1));
    let last = card(&w, *library.last().unwrap());
    let draw = json!({"op":"DRAW","player":me(),"count":{"LITERAL":1}});
    run(&mut w, source, draw);
    let drawn = w.zones.object_of_card(last).unwrap();
    assert_eq!(w.zones.object(drawn).unwrap().zone, ZoneId::Hand(P1));
}

/// REQ-EVENT-001. CR 111.2, 614.1. Tokens of an opponent are created under your control instead.
#[test]
fn req_event_001_tokens_of_opponents_are_taken() {
    let ability = rule(law(
        json!({"action":"TAKE_TOKENS","players":{"ref":"EACH_OPPONENT"}}),
    ));
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    let before = w.permanents.ids();
    let make = json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},"controller":me(),
        "inline":{"cardTypes":["Creature"],"power":1,"toughness":1}});
    let theirs = super::environment::context(P2, source);
    run_as(&mut w, &theirs, make);
    let now = w.permanents.ids().into_iter();
    let new: Vec<_> = now.filter(|id| !before.contains(id)).collect();
    assert_eq!(new.len(), 1);
    assert_eq!(w.live_controller(new[0]), Some(P1));
}

/// REQ-EVENT-001. CR 614.1c, 614.12. What other permanents are as they enter lasts, and counters
/// can depend on a keyword ability of the cards that moved.
#[test]
fn req_event_001_entries_change_types_and_sizes() {
    let others = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let ability = entering(
        others,
        json!([{"op":"MODIFY_EVENT","set":{"addCardType":"Artifact","addSubtype":"Elf",
            "setPower":4,"setToughness":5}}]),
    );
    assert!(!refused("Enchantment", ability.clone()), "{ability}");
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    let held = put(&mut w, P2, ZoneKind::Hand, "Creature");
    let own = card(&w, held);
    let ctx = named(held)(source);
    let step = json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD"});
    run_as(&mut w, &ctx, step);
    set(&mut w, source, json!([]));
    let seen = view(&w, w.zones.object_of_card(own).unwrap());
    assert_eq!((seen.power, seen.toughness), (Some(4), Some(5)));
    let types = &seen.characteristics;
    assert!(types.card_types.contains("Artifact") && types.subtypes.contains("Elf"));

    let grow = |key: &str| {
        entering(
            json!({"ref":"SELF"}),
            json!([{"op":"INSTEAD","instructions":[{"op":"DESTROY","objects":mine()}]},
                {"op":"MODIFY_EVENT","set":{"counterKind":"flying","counterCount":1,
                    "counterMultiplier":key}}]),
        )
    };
    assert!(!refused("Creature", grow("entry.movedKeyword.FLYING")));
    assert!(refused("Creature", grow("entry.movedKeyword.NOTHING")));
}

/// REQ-DSL-010. CR 608.2h. The number of counters that later permanents enter with is worked out
/// once, as the effect starts.
#[test]
fn req_dsl_010_entry_counters_counted_as_the_effect_starts() {
    let step = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[law(json!({"action":"ENTER_WITH_COUNTERS","objects":mine(),
            "counterKind":"+1/+1","count":{"COUNT":mine()}}))]});
    let ability = json!([{"kind":"SPELL","abilityId":"test.spell","effect":[step]}]);
    assert!(!refused("Sorcery", ability.clone()), "{ability}");
    let (mut w, source) = main_phase();
    let own = w.permanents.ids().into_iter();
    let own = own.filter(|id| w.live_controller(*id) == Some(P1)).count() as i64;
    run(&mut w, source, step);
    for _ in 0..2 {
        let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
        let new = card(&w, held);
        let ctx = named(held)(source);
        let step = json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD"});
        run_as(&mut w, &ctx, step);
        let id = w.zones.object_of_card(new).unwrap();
        assert_eq!(counters(&w, id, "+1/+1"), own);
    }
}

/// REQ-CAST-001. CR 702.85a. A land among the cards that cascade exiled can enter tapped.
#[test]
fn req_cast_001_land_exiled_by_cascade() {
    let ability = rule(law(json!({"action":"CASCADE_LAND","players":me()})));
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    let land = put(&mut w, P1, ZoneKind::Exile, "Land");
    let own = card(&w, land);
    let w = answered(
        &w,
        move |w, c| w.cascade_lands(c, P1, source, &[land]),
        move |q| {
            let picked = ChoiceResponse::SubmitObjectSelection {
                objects: vec![land],
            };
            Some(picked).filter(|_| q.default_on_timeout != ChoiceResponse::PassPriority)
        },
    );
    let id = w.zones.object_of_card(own).unwrap();
    assert_eq!(w.zones.object(id).unwrap().zone, ZoneId::Battlefield);
    assert!(view(&w, id).tapped);
}

/// REQ-LAYER-005. CR 602.5b. Activated abilities of linked cards can be used once each turn.
#[test]
fn req_layer_005_linked_activations_once_each_turn() {
    let ability = |more: Value| {
        let mut change =
            json!({"op":"GAIN_LINKED_ACTIVATIONS","linkId":"action.linked.exiled.test"});
        for (key, v) in more.as_object().unwrap() {
            change[key] = v.clone();
        }
        rule(json!({"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":change}))
    };
    let (mut w, source) = main_phase();
    let donor = put(&mut w, P1, ZoneKind::Exile, "Artifact");
    let gains = json!([{"kind":"ACTIVATED","abilityId":"test.gain",
        "cost":[{"cost":"PAY_MANA","mana":"{0}"}],"effect":[gain(json!({"LITERAL":1}))]}]);
    set(&mut w, donor, gains);
    w.remember(
        Some(source),
        "action.linked.exiled.test",
        fineprint_dsl::effect::MemoryStore::Linked,
        crate::effects::Remembered::Objects(vec![donor]),
    )
    .unwrap();
    for (more, limits) in [(json!({}), 0), (json!({"oncePerTurn":true}), 1)] {
        set(&mut w, source, ability(more));
        let known = w.activated_abilities(source, None);
        assert_eq!(known.len(), 1);
        assert_eq!(known[0].limits.as_ref().map_or(0, Vec::len), limits);
    }
}

/// REQ-LAYER-005. CR 113.6b, 604.3. A characteristic-defining ability that functions everywhere
/// but on the battlefield.
#[test]
fn req_layer_005_defining_ability_off_the_battlefield() {
    let ability = |zones: Value| {
        json!([{"kind":"STATIC","abilityId":"test.cda","functionsIn":zones,
            "effects":[{"type":"CHAR","layer":"7a","isCDA":true,"affected":{"ref":"SELF"},
                "modification":{"op":"SET_BASE_PT","power":{"LITERAL":6},"toughness":{"LITERAL":6}}}]}])
    };
    let away = json!(["HAND", "LIBRARY", "GRAVEYARD", "EXILE", "STACK", "COMMAND"]);
    assert!(!refused("Creature", ability(away.clone())));
    let (mut w, source) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let size = view(&w, source).power;
    set(&mut w, source, ability(away.clone()));
    set(&mut w, held, ability(away));
    assert_eq!(view(&w, held).power, Some(6));
    assert_eq!(view(&w, source).power, size);
}

/// REQ-CAST-001. CR 903.8. A leader costs less for each earlier cast from the command zone.
#[test]
fn req_cast_001_cost_change_for_each_command_cast() {
    let ability = json!([{"kind":"STATIC","abilityId":"test.less",
        "functionsIn":["COMMAND","STACK"],"effects":[{"type":"RULE","kind":"COST_REDUCTION",
            "objects":{"ref":"SELF"},"genericPerCommandCast":1}]}]);
    assert!(!refused("Creature", ability.clone()), "{ability}");
    let (mut w, _) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Command, "Creature");
    let own = card(&w, held);
    cost(&mut w, held, "{5}");
    set(&mut w, held, ability);
    w.format = Arc::new(crate::format::preset("leader").unwrap());
    w.play.command.leaders.insert(own, P1);
    w.play.command.casts.insert(own, 2);
    live(&mut w);
    let req = CastRequest {
        caster: P1,
        object: held,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let stack = w.put_on_stack(&req);
    let basis = w.cost_basis(&req, stack, &crate::casting::Proposal::default());
    let ManaPart::Payable(mana) = basis.mana else {
        panic!("unpayable")
    };
    assert_eq!(mana.generic, 5 + 2 * 2);
    // What reduces the total is known beside the cost itself.
    let less = &w.spell_stages(&req, stack).reductions;
    let less: Vec<_> = less
        .iter()
        .filter_map(|e| e.modification.cost.clone())
        .collect();
    let two = ManaCostDSL::parse("{2}").unwrap();
    assert_eq!(
        less,
        [[fineprint_dsl::ability::CostAST::PayMana { mana: two }]]
    );
}

/// REQ-DSL-015. CR 702.167. The materials of craft share a card type.
#[test]
fn req_dsl_015_craft_with_materials_that_share_a_type() {
    let ability = |more: Value| {
        let mut params = json!({"cost":[{"cost":"PAY_MANA","mana":"{0}"}],
            "materials":[{"pred":"IS_CREATURE"}]});
        for (key, v) in more.as_object().unwrap() {
            params[key] = v.clone();
        }
        json!([{"kind":"KEYWORD","abilityId":"test.craft","keyword":"CRAFT","params":params}])
    };
    let (mut w, source) = main_phase();
    set(&mut w, source, ability(json!({"sharingCardType":2})));
    let known = w.activated_abilities(source, None);
    let price = serde_json::to_value(&known[0].cost).unwrap();
    assert!(price.to_string().contains("SHARES_CARD_TYPE"), "{price}");
    for bad in [
        json!({"sharingCardType":1}),
        json!({"sharingCardType":2,"atLeast":2}),
    ] {
        assert!(refused("Artifact", ability(bad.clone())), "{bad}");
    }
}

/// REQ-TURN-003. CR 728.5. Cards that a restart of the game leaves in exile enter afterwards.
#[test]
fn req_turn_003_restart_that_keeps_cards_in_exile() {
    let restart = |params: Value| json!({"op":"NATIVE_EFFECT","id":"native.turn.restart_game","version":1,"params":params});
    let kept = json!({"keepInExile":{"zones":["EXILE"],"pred":"IS_CREATURE"}});
    let spell = json!([{"kind":"SPELL","abilityId":"test.spell","effect":[restart(kept.clone())]}]);
    assert!(!refused("Sorcery", spell));
    let (mut w, source) = main_phase();
    let [stays, goes] = ["Creature", "Artifact"].map(|kind| put(&mut w, P2, ZoneKind::Exile, kind));
    let [stays, goes] = [stays, goes].map(|id| card(&w, id));
    run(&mut w, source, restart(kept));
    let id = w.zones.object_of_card(stays).unwrap();
    assert_eq!(w.zones.object(id).unwrap().zone, ZoneId::Battlefield);
    assert_eq!(w.live_controller(id), Some(P1));
    let id = w.zones.object_of_card(goes).unwrap();
    let place = w.zones.object(id).unwrap().zone;
    assert!(matches!(place, ZoneId::Library(P2) | ZoneId::Hand(P2)));
}

/// REQ-CORE-004. CR 406.3. A permission for the linked face-down cards that a player owns.
#[test]
fn req_core_004_linked_face_down_cards_that_a_player_owns() {
    let ability = |owner: Value| {
        rule(
            json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","players":me(),
            "zone":"EXILE","faceDown":true,"objects":{"op":"AND","conditions":[
                {"pred":"SAME_AS","ref":"LINKED","linkId":"kept"},
                {"pred":"OWNED_BY","player":owner}]}}),
        )
    };
    assert!(!refused("Creature", ability(me())));
    let (mut w, source) = main_phase();
    let [own, foe] = [P1, P2].map(|p| {
        let id = put(&mut w, p, ZoneKind::Library, "Creature");
        cost(&mut w, id, "{0}");
        let mut request = MoveRequest::new(ZoneKind::Exile);
        request.face_down = true;
        w.zones.move_object(&mut w.ids, id, request).unwrap().new
    });
    w.remember(
        Some(source),
        "kept",
        fineprint_dsl::effect::MemoryStore::Linked,
        crate::effects::Remembered::Objects(vec![own, foe]),
    )
    .unwrap();
    set(&mut w, source, ability(me()));
    let knows = |id| w.play.knowledge.can_identify(&w.zones, P1, id) == Ok(true);
    assert!(knows(own) && !knows(foe));
}

/// REQ-CAST-003. CR 106.6. Mana that creates a token when it is spent on a spell.
#[test]
fn req_cast_003_mana_that_creates_a_token() {
    let read = |text: &str| {
        let mut call = fineprint_dsl::effect::NativeEffectAST::new("native.mana.add", 1);
        call.params.insert("mana".into(), json!("{R}"));
        call.params.insert("spellBenefit".into(), json!(text));
        World::mana_benefit(&call).is_some()
    };
    assert!(read("trigger:token=1/1/red/Elf:1:spell:subtype:aura"));
    for bad in [
        "trigger:token=1/1/red:1:spell",
        "trigger:token=1/1/purple/Elf:1:spell",
        "trigger:token=01/1/red/Elf:1:spell",
        "trigger:token=1/1/red/Nothing:1:spell",
    ] {
        assert!(!read(bad), "{bad}");
    }
}

/// REQ-DSL-010. Members with a wrong value or in a wrong place are refused.
#[test]
fn req_dsl_010_malformed_shapes_of_these_members() {
    let mut each = each_kind(json!({"ref":"SELF"}), json!({"ref":"SELF"}));
    each["each"] = json!(false);
    unreadable(each.clone());
    each["each"] = json!(true);
    each["choice"]["kind"] = json!("COLOR");
    unreadable(each);
    unreadable(
        json!({"op":"PUT_COUNTERS","upTo":true,"objects":{"ref":"TARGET","slot":0},
        "kind":"+1/+1","count":{"LITERAL":3}}),
    );
    for total in [
        json!({"metric":"LOYALTY","max":{"LITERAL":3}}),
        json!({"metric":"POWER"}),
        json!({"metric":"POWER","max":{"LITERAL":3},"min":0}),
    ] {
        unreadable(json!({"op":"MOVE","toZone":"EXILE","objects":mine(),
            "choice":{"chooser":me(),"kind":"OBJECTS","total":total}}));
    }
    for bad in [
        law(json!({"action":"DRAW_FROM_BOTTOM"})),
        law(json!({"action":"TAKE_TOKENS"})),
        law(json!({"action":"CASCADE_LAND","players":me(),"count":1})),
    ] {
        assert!(refused("Artifact", rule(bad.clone())), "{bad}");
    }
    for bad in [json!({"setPower":4}), json!({"addSubtype":3})] {
        let ability = entering(mine(), json!([{"op":"MODIFY_EVENT","set":bad}]));
        assert!(refused("Enchantment", ability.clone()), "{ability}");
    }
}
