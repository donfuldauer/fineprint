// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Granted entry replacements, copies until turned face down, exchanged text boxes, life totals that
//! become a number, mana for a chosen player and creatures that pay for an activation (REQ-DSL-009,
//! REQ-DSL-010, REQ-EVENT-002, REQ-CAST-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CostHost, PayState};
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, PendingChoiceRequest, Status};
use crate::interp::{EvalContext, InterpEnv};

use fineprint_dsl::card::LayoutBehavior;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

/// Why a card of this type with `abilities` is refused, when it is read, registered or tried out.
fn fault(card_type: &str, abilities: Value) -> Option<String> {
    let mut def = serde_json::to_value(defs().remove(0)).unwrap();
    def["cardDefId"] = json!("test.refused");
    def["faces"][0]["abilities"] = abilities;
    let mut def = match serde_json::from_value::<CardDefinitionDSL>(def) {
        Ok(def) => def,
        Err(e) => return Some(e.to_string()),
    };
    if card_type != "Creature" {
        let f = &mut def.faces[0];
        f.card_types = vec![card_type.into()];
        f.subtypes = vec![];
        (f.power, f.toughness) = (None, None);
    }
    let def = match def.seal() {
        Ok(def) => def,
        Err(e) => return Some(format!("{e:?}")),
    };
    let mut engine = crate::api::RulesEngine::new();
    let report = engine.register_card_definitions(vec![def]);
    if !report.rejected.is_empty() {
        return Some(format!("{:?}", report.rejected));
    }
    let faults = engine.get_card_support_report().remove(0).faults;
    (!faults.is_empty()).then(|| format!("{faults:?}"))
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

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn accept(card_type: &str, good: &[Value], bad: &[Value]) {
    for abilities in good {
        let fault = fault(card_type, abilities.clone());
        assert_eq!(fault, None, "{abilities}");
    }
    for abilities in bad {
        let fault = fault(card_type, abilities.clone());
        assert!(fault.is_some(), "{abilities}");
    }
}

fn n(number: i64) -> Value {
    json!({"LITERAL":number})
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn bound(var: &str) -> Value {
    json!({"ref":"BOUND","var":var})
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

/// The abilities of a card with this one, which has these target slots, if any.
fn aimed(mut ability: Value, targets: Value) -> Value {
    if targets.as_array().is_some_and(|t| !t.is_empty()) {
        ability["targets"] = targets;
    }
    json!([ability])
}

fn trigger(event: Value, targets: Value, effect: Value) -> Value {
    let ability = json!({"kind":"TRIGGERED","abilityId":"test.when",
        "trigger":{"mode":"EVENT","event":event},"effect":effect});
    aimed(ability, targets)
}

fn activated(cost: Value, targets: Value, effect: Value) -> Value {
    let ability = json!({"kind":"ACTIVATED","abilityId":"test.act","cost":cost,"effect":effect});
    aimed(ability, targets)
}

fn tap() -> Value {
    json!([{"cost":"TAP_SOURCE"}])
}

fn counters(w: &World, id: ObjectId) -> i64 {
    let count = json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":"+1/+1"}}});
    let count: ValueExpressionAST = serde_json::from_value(count).unwrap();
    crate::interp::eval_value(w, &super::environment::context(P1, id), &count).unwrap()
}

/// The world after `f`, with the answers of `answer` and otherwise the defaults.
fn answered(
    w: &World,
    f: impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + 'static,
    mut answer: impl FnMut(&PendingChoiceRequest) -> Option<ChoiceResponse>,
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

/// Picks `id` wherever it is offered, and otherwise nothing.
fn picks(id: ObjectId) -> impl FnMut(&PendingChoiceRequest) -> Option<ChoiceResponse> {
    move |q| match &q.payload {
        ChoicePayload::SelectObjectsFromZone { candidates } => {
            Some(ChoiceResponse::SubmitObjectSelection {
                objects: candidates.iter().copied().filter(|c| *c == id).collect(),
            })
        }
        ChoicePayload::ChooseOptionalTrigger { .. } => Some(ChoiceResponse::Yes),
        _ => None,
    }
}

/// `held` enters under the control of P1. Its new id.
fn enters(w: &World, held: ObjectId, pick: ObjectId) -> (World, ObjectId) {
    let card = w.zones.object(held).unwrap().card;
    let enter = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        World::put_onto_battlefield(w, c, P1, held).map(|_| ())
    };
    let mut w = answered(w, enter, picks(pick));
    let id = w.zones.object_of_card(card).unwrap();
    live(&mut w);
    (w, id)
}

fn has(w: &World, id: ObjectId, keyword: &str) -> bool {
    let abilities = w.object(id).unwrap().characteristics.abilities;
    abilities.iter().any(
        |a| matches!(a, fineprint_dsl::ability::AbilityAST::Keyword(k) if k.keyword == keyword),
    )
}

fn keyword(name: &str) -> Value {
    json!({"kind":"KEYWORD","abilityId":format!("test.{name}"),"keyword":name})
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn replacement(event: &str, affected: Value, with: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"test.instead",
        "match":{"event":event,"affected":affected},"replaceWith":with})
}

fn another_creature() -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}]})
}

fn pay(q: &PendingChoiceRequest) -> Option<ChoiceResponse> {
    matches!(q.payload, ChoicePayload::PayManaAndCosts { .. }).then(|| ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    })
}

fn activation(object: ObjectId) -> ChoiceResponse {
    ChoiceResponse::Activate {
        object,
        ability_id: "test.act".into(),
    }
}

/// REQ-DSL-009. CR 614.12. A static ability gives permanents replacements of their own entry and of
/// that of other objects.
#[test]
fn req_dsl_009_granted_entry_replacements_about_others() {
    let more = |affected: Value| {
        replacement(
            "ENTERS",
            affected,
            json!([{"op":"MODIFY_EVENT","set":{"counterKind":"+1/+1","amount":1}}]),
        )
    };
    let mine = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}},
        {"pred":"CONTROLLED_BY","player":me()}]});
    let gives = |ability: Value| {
        json!({"type":"CHAR","layer":"6",
        "affected":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"HAS_SUBTYPE","value":{"name":"Elf"}}]},
        "modification":{"op":"ADD_ABILITY","ability":ability}})
    };
    let grants = json!([{"kind":"STATIC","abilityId":"test.grant",
        "effects":[gives(more(itself())),gives(more(mine))]}]);
    let skip = json!([{"kind":"STATIC","abilityId":"test.grant","effects":[gives(replacement(
        "ENTERS", creatures(), json!([{"op":"SKIP"}])))]}]);
    accept("Enchantment", std::slice::from_ref(&grants), &[skip]);
    let (mut w, _) = main_phase();
    let giver = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, giver, grants);
    let elf = put(&mut w, P1, ZoneKind::Hand, "Creature");
    face(&mut w, elf).subtypes = vec!["Elf".into()];
    live(&mut w);
    let (mut w, elf) = enters(&w, elf, giver);
    assert_eq!(counters(&w, elf), 1, "its own replacement only");
    let bear = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let (w, bear) = enters(&w, bear, giver);
    assert_eq!((counters(&w, bear), counters(&w, elf)), (1, 1));
}

/// REQ-EVENT-002. CR 603.2. An ability that triggered because a permanent entered.
#[test]
fn req_event_002_abilities_that_an_entry_triggered() {
    let counters_it = |mark: Value| {
        trigger(
            json!({"kind":"TRIGGERED","filters":{"causedByEntry":mark},
                "bind":{"stackAbility":"$it"}}),
            json!([]),
            json!([{"op":"COUNTER_SPELL","objects":bound("$it"),"abilities":"ONLY",
                "unless":[{"cost":"PAY_MANA","mana":"{2}"}]}]),
        )
    };
    accept(
        "Creature",
        &[counters_it(json!(true))],
        &[counters_it(json!(false)), counters_it(json!("ENTERS"))],
    );
    for (event, heard) in [("ENTERS", 1), ("LIFE_GAINED", 0)] {
        let (mut w, source) = main_phase();
        set(&mut w, source, counters_it(json!(true)));
        let other = put(&mut w, P2, ZoneKind::Battlefield, "Enchantment");
        let subject = match event {
            "ENTERS" => creatures(),
            _ => json!({"players":"ALL_PLAYERS"}),
        };
        let gain = json!({"op":"GAIN_LIFE","player":me(),"amount":n(5)});
        set(
            &mut w,
            other,
            trigger(
                json!({"kind":event,"subject":subject}),
                json!([]),
                json!([gain]),
            ),
        );
        let bear = put(&mut w, P1, ZoneKind::Hand, "Creature");
        let entry = event == "ENTERS";
        if entry {
            World::put_onto_battlefield(&mut w, &mut ChoiceContext::auto_default(), P1, bear)
                .unwrap();
        } else {
            run(&mut w, source, gain);
        }
        let before = life(&w, P2);
        let place = |w: &mut World| {
            w.place_triggers(&[P1, P2], &mut ChoiceContext::auto_default())
                .unwrap();
            w.play.stack.len()
        };
        assert_eq!(place(&mut w), 1, "{event}");
        assert_eq!(w.play.waiting.len(), heard, "{event}");
        place(&mut w);
        while !w.play.stack.is_empty() {
            w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
        }
        let gained = if entry { 0 } else { 5 };
        assert_eq!(life(&w, P2) - before, gained, "{event}");
    }
}

/// REQ-DSL-009, REQ-DSL-015. CR 707.9a, 708.8. A copy that ends as the permanent is turned face
/// down, chosen as it enters and again as it is turned face up.
#[test]
fn req_dsl_009_copies_until_turned_face_down() {
    let down = json!({"kind":"TRIGGERED","abilityId":"test.down","trigger":{"mode":"PHASE_STEP",
        "step":"UPKEEP","whose":me()},"optional":true,
        "effect":[{"op":"TURN_FACE_DOWN","objects":itself()}]});
    let entry = |more: Value| {
        let mut copy = json!({"op":"COPY_ENTRY","selector":another_creature(),"grants":[down]});
        for (key, v) in more.as_object().unwrap() {
            copy[key] = v.clone();
        }
        let mut a = replacement("ENTERS", itself(), json!([copy]));
        a["optional"] = json!(true);
        a["tierHint"] = json!("COPY_ETB");
        a
    };
    let face_up = json!({"pred":"COMPARE","cmp":"EQ","rhs":n(0),"lhs":{"COUNT":{
        "zones":["BATTLEFIELD"],"op":"AND",
        "conditions":[{"pred":"SAME_AS","ref":"SELF"},{"pred":"FACE_DOWN"}]}}});
    let turned = |grants: Value| {
        let copy = native(
            "native.permanent.become_copy",
            json!({"objects":itself(),"of":bound("$c"),"grants":grants,
                "duration":{"kind":"FOR_AS_LONG_AS","predicate":face_up}}),
        );
        let mut a = replacement(
            "TURNED_FACE_UP",
            itself(),
            json!([{"op":"INSTEAD","instructions":[{"op":"CHOOSE_FROM","bind":"$c",
                "choice":{"chooser":me(),"kind":"OBJECTS","min":n(0),"max":n(1),
                    "candidates":{"SELECTOR":another_creature()}},"body":[copy]}]}]),
        );
        a["abilityId"] = json!("test.up");
        a
    };
    let good = json!([entry(json!({"untilFaceDown":true})), turned(json!([down]))]);
    accept(
        "Creature",
        std::slice::from_ref(&good),
        &[
            json!([entry(json!({"untilFaceDown":false}))]),
            json!([entry(json!({"untilFaceDown":true,"thisTurn":true}))]),
            json!([turned(json!([]))]),
            json!([turned(json!("test.down"))]),
        ],
    );
    let (mut w, source) = main_phase();
    let bird = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    set(&mut w, bird, json!([keyword("FLYING")]));
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, held, good);
    let (mut w, id) = enters(&w, held, bird);
    let abilities = |w: &World| w.object(id).unwrap().characteristics.abilities.len();
    assert!(has(&w, id, "FLYING"));
    assert_eq!(abilities(&w), 2, "the granted one too");
    let it = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}},
        {"pred":"CONTROLLED_BY","player":me()}]});
    run(&mut w, source, json!({"op":"TURN_FACE_DOWN","objects":it}));
    live(&mut w);
    w.expire_flow(None).unwrap();
    assert!(!has(&w, id, "FLYING"));
    let step = op(json!({"op":"TURN_FACE_UP","objects":it}));
    let ctx = super::environment::context(P1, source);
    let up = move |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &step);
    // Without a choice it is itself again.
    let mut plain = answered(&w, up.clone(), picks(source));
    live(&mut plain);
    let mut plain = answered(&w, up.clone(), picks(id));
    live(&mut plain);
    assert!(!has(&plain, id, "FLYING"));
    assert_eq!(abilities(&plain), 2, "its own two");
    let mut w = answered(&w, up, picks(bird));
    live(&mut w);
    assert!(has(&w, id, "FLYING"));
    run(&mut w, source, json!({"op":"TURN_FACE_DOWN","objects":it}));
    w.expire_flow(None).unwrap();
    live(&mut w);
    assert!(!has(&w, id, "FLYING"));
}

/// REQ-DSL-009. CR 612.1, 614.12. A permanent exchanges its text box as it enters.
#[test]
fn req_dsl_009_text_boxes_exchanged_on_entry() {
    let exchange =
        |set: Value| replacement("ENTERS", itself(), json!([{"op":"MODIFY_EVENT","set":set}]));
    let good = json!([
        exchange(json!({"exchangeText":{"pred":"IS_CREATURE"}})),
        keyword("TRAMPLE")
    ]);
    accept(
        "Creature",
        std::slice::from_ref(&good),
        &[
            json!([exchange(json!({"exchangeText":true}))]),
            json!([exchange(
                json!({"exchangeText":{"pred":"IS_CREATURE"},"tapped":true})
            )]),
        ],
    );
    let (mut w, source) = main_phase();
    let bird = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let tapped = replacement(
        "ENTERS",
        itself(),
        json!([{"op":"MODIFY_EVENT","set":{"tapped":true}}]),
    );
    set(&mut w, bird, json!([keyword("FLYING"), tapped]));
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, held, good);
    let of = |w: &World, id| (has(w, id, "FLYING"), has(w, id, "TRAMPLE"));
    let (after, id) = enters(&w, held, bird);
    assert_eq!(
        (of(&after, id), of(&after, bird)),
        ((true, false), (false, true))
    );
    assert!(after.is_tapped(id), "as the text that it has now says");
    // The other permanent keeps the text box after the entrant has left.
    let mut after = after;
    run(
        &mut after,
        source,
        json!({"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],"pred":"HAS_KEYWORD",
            "keyword":"FLYING"}}),
    );
    live(&mut after);
    assert!(after.permanents.get(id).is_none());
    assert_eq!(of(&after, bird), (false, true));
    let (without, id) = enters(&w, held, held);
    assert_eq!(
        (of(&without, id), of(&without, bird)),
        ((false, true), (true, false))
    );
    assert!(!without.is_tapped(id));
}

/// The replacement of a life total of 0 or less, with these changes and filters.
fn saved(set: Value, filters: Value) -> Value {
    let gone = json!({"pred":"COMPARE","cmp":"EQ","rhs":n(0),"lhs":{"COUNT":{
        "zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"SAME_AS","ref":"SELF"},
            {"pred":"HAS_DESIGNATION","kind":"TRANSFORMED"}]}}});
    let lose = native(
        "native.game.result",
        json!({"outcome":"LOSE","player":me()}),
    );
    let mut a = replacement(
        "LIFE_LOST",
        me(),
        json!([{"op":"MODIFY_EVENT","set":set},{"op":"INSTEAD","instructions":[
            {"op":"TRANSFORM","objects":itself()},{"op":"IF","cond":gone,"then":[lose]}]}]),
    );
    a["match"]["filters"] = filters;
    json!([a])
}

/// REQ-DSL-009. CR 614.1a, 119.5. A life total becomes a number instead of falling to 0 or less.
#[test]
fn req_dsl_009_life_total_that_would_reach_zero() {
    let good = || saved(json!({"lifeBecomes":3}), json!({"reducesToZero":true}));
    accept(
        "Creature",
        &[good()],
        &[
            saved(json!({"lifeBecomes":0}), json!({"reducesToZero":true})),
            saved(json!({"lifeBecomes":3}), json!({"reducesToZero":false})),
            saved(json!({"lifeBecomes":3}), json!({})),
            saved(
                json!({"lifeBecomes":3,"add":1}),
                json!({"reducesToZero":true}),
            ),
        ],
    );
    let start = |two_faced: bool| {
        let (mut w, source) = main_phase();
        let id = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
        if two_faced {
            let card = w.zones.object(id).unwrap().card;
            let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
            let mut back = def.faces[0].clone();
            back.name = "test.back".into();
            back.face_kind = fineprint_dsl::card::FaceKind::Back;
            def.faces.push(back);
            def.layout = LayoutBehavior::DfcNonmodal;
        }
        set(&mut w, id, good());
        w.game.player_mut(P1).unwrap().set_life(5);
        (w, source, id)
    };
    let loses = |amount: i64| json!({"op":"LOSE_LIFE","player":me(),"amount":n(amount)});
    let hit = |source: ObjectId, amount| GameEvent::Damage {
        source_controller: Some(P2),
        source: Some(source),
        combat: false,
        target: crate::events::DamageTarget::Player(P1),
        amount,
    };
    let (mut w, source, id) = start(true);
    run(&mut w, source, loses(4));
    assert_eq!(life(&w, P1), 1);
    run(&mut w, source, loses(1));
    assert_eq!(life(&w, P1), 3);
    assert!(w.permanents.get(id).unwrap().transformed);
    // The back face doesn't have the ability.
    run(&mut w, source, loses(4));
    assert_eq!(life(&w, P1), -1);

    // Simultaneous damage is one loss of life.
    let (mut w, source, id) = start(true);
    w.execute(vec![hit(source, 2), hit(source, 9), hit(source, 2)])
        .unwrap();
    assert_eq!(life(&w, P1), 3);
    w.run_sba_pass(&mut ChoiceContext::auto_default()).unwrap();
    assert!(w.permanents.get(id).unwrap().transformed);
    assert!(!w.has_lost(P1));

    // One that can't transform doesn't save its controller.
    let (mut w, source, _) = start(false);
    run(&mut w, source, loses(5));
    assert_eq!(life(&w, P1), 3);
    assert!(w.has_lost(P1) || w.game_over.is_some());
}

/// REQ-CAST-001. CR 605.3b. The controller of a mana ability chooses who gets the mana.
#[test]
fn req_cast_001_mana_for_a_chosen_player() {
    let ability = |who: &str| {
        let mut a = activated(
            tap(),
            json!([]),
            json!([native(
                "native.mana.add",
                json!({"mana":"{C}","recipient":who})
            )]),
        );
        a[0]["isManaAbility"] = json!(true);
        a
    };
    accept(
        "Artifact",
        &[ability("CHOSEN_PLAYER")],
        &[ability("ANYBODY")],
    );
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, source, ability("CHOSEN_PLAYER"));
    let w = answered(
        &w,
        move |w, c| w.try_take_action(P1, &activation(source), c).map(|_| ()),
        |q| match q.payload {
            ChoicePayload::ChooseModes { .. } => {
                Some(ChoiceResponse::SelectModes { modes: vec![1] })
            }
            _ => None,
        },
    );
    assert!(w.mana_pool(P1).is_empty() && !w.mana_pool(P2).is_empty());
}

/// REQ-CAST-001. CR 602.2b. Untapped creatures can be tapped rather than pay for the mana of an
/// activation cost, also for an increase of it.
#[test]
fn req_cast_001_creatures_pay_for_an_activation() {
    let ability = |only: Value| {
        let mut a = activated(
            json!([{"cost":"WATERBEND","mana":"{2}","creaturesOnly":only},{"cost":"TAP_SOURCE"}]),
            json!([]),
            json!([{"op":"GAIN_LIFE","player":me(),"amount":n(1)}]),
        );
        a[0]["timing"] = json!("SORCERY");
        a
    };
    let good = ability(json!(true));
    accept(
        "Artifact",
        std::slice::from_ref(&good),
        &[ability(json!(false)), ability(json!(1))],
    );
    let again: Vec<fineprint_dsl::ability::AbilityAST> =
        serde_json::from_value(good.clone()).unwrap();
    assert_eq!(serde_json::to_value(again).unwrap(), good);
    let (mut w, own) = main_phase();
    w.permanents.set_tapped(own, false).unwrap();
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, relic, good);
    put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let offered = |w: &World| w.priority_actions(P1).contains(&activation(relic));
    assert!(!offered(&w), "one creature, and an artifact doesn't count");
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    assert!(offered(&w));
    let use_it = |w: &World| {
        let act = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.try_take_action(P1, &activation(relic), c).map(|_| ())
        };
        answered(w, act, pay)
    };
    let after = use_it(&w);
    assert!(after.is_tapped(own) && after.is_tapped(bear) && after.is_tapped(relic));
    assert_eq!(after.play.stack.len(), 1);
    let law = put(&mut w, P2, ZoneKind::Battlefield, "Enchantment");
    let dearer = rule(
        json!({"type":"RULE","kind":"COST_INCREASE","activationOnly":true,"genericAmount":n(1),
        "objects":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
        "players":{"players":"ALL_PLAYERS"}}),
    );
    set(&mut w, law, dearer);
    assert!(!offered(&w), "{{3}} for two creatures");
    let third = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    assert!(offered(&w));
    assert!(use_it(&w).is_tapped(third));
}

/// REQ-CAST-001. CR 119.4, 601.2f, 605.3a. Life pays for colored mana in the cost of a mana ability
/// and for colored mana that an increase adds.
#[test]
fn req_cast_001_life_for_mana_abilities_and_increases() {
    let (mut w, source) = main_phase();
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let mut makes = activated(
        json!([{"cost":"PAY_MANA","mana":"{B}"},{"cost":"TAP_SOURCE"}]),
        json!([]),
        json!([native("native.mana.add", json!({"mana":"{G}{G}"}))]),
    );
    makes[0]["isManaAbility"] = json!(true);
    set(&mut w, relic, makes);
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    face(&mut w, held).mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
    let law = put(&mut w, P2, ZoneKind::Battlefield, "Enchantment");
    let dearer = rule(json!({"type":"RULE","kind":"COST_INCREASE",
        "objects":{"zones":["STACK"],"pred":"IS_CREATURE"},"players":{"players":"ALL_PLAYERS"},
        "cost":[{"cost":"PAY_MANA","mana":"{B}"}]}));
    set(&mut w, law, dearer);
    let act = ChoiceResponse::Activate {
        object: relic,
        ability_id: "test.act.life1".into(),
    };
    let cast = ChoiceResponse::InitiateCast {
        object: held,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    let offered = |w: &World| {
        let actions = w.priority_actions(P1);
        [&act, &cast].map(|a| actions.contains(a))
    };
    assert_eq!(offered(&w), [false, false]);
    let pays = json!({"type":"RULE","kind":"MANA_RULE","action":"PAY_LIFE_FOR_COLOR",
        "mana":"{B}","players":me()});
    set(&mut w, source, rule(pays));
    assert_eq!(offered(&w), [true, true]);
    let before = life(&w, P1);
    let take = |w: &World, action: &ChoiceResponse| {
        let action = action.clone();
        let act = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.try_take_action(P1, &action, c).map(|_| ())
        };
        answered(w, act, pay)
    };
    let made = take(&w, &act);
    assert_eq!(life(&made, P1), before - 2);
    assert_eq!(made.mana_pool(P1).len(), 2);
    let cast = take(&w, &cast);
    assert_eq!(life(&cast, P1), before - 2);
    assert_eq!(cast.play.stack.len(), 1);
}
