// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Rules, choices, costs and mana that finish the features of the card data, one shape each
//! (REQ-DSL-010, REQ-DSL-015, REQ-CAST-001, REQ-EVENT-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::interp::{EvalContext, InterpEnv, Referent};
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

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
}

fn value(w: &World, source: ObjectId, raw: Value) -> i64 {
    let ast: ValueExpressionAST = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(serde_json::to_value(&ast).unwrap(), raw);
    let ctx = super::environment::context(P1, source);
    crate::interp::eval_value(w, &ctx, &ast).unwrap()
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

/// A card with a triggered ability that carries out `effect`.
fn at_entry(effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.enters",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[effect]}])
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn bound(var: &str) -> Value {
    json!({"ref":"BOUND","var":var})
}

fn accept(card_type: &str, abilities: &Value) {
    assert!(!refused(card_type, abilities.clone()), "{abilities}");
}

fn until_end(effects: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":effects})
}

/// A context of P1 in which `$it` is `object`.
fn naming(source: ObjectId, object: ObjectId) -> EvalContext {
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(object)]);
    ctx
}

/// An activated mana ability.
fn makes(cost: Value, effect: Value) -> Value {
    let mut ability = activated(cost, effect);
    ability[0]["isManaAbility"] = json!(true);
    ability
}

fn activated(cost: Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.act","cost":cost,"effect":effect}])
}

fn mana(params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params})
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

fn act(w: &World, action: ChoiceResponse) -> World {
    act_with(w, action, pay)
}

fn pay(q: &crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    matches!(q.payload, ChoicePayload::PayManaAndCosts { .. }).then(|| ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    })
}

/// Picks these objects for a cost, and pays.
fn pick(
    objects: &[ObjectId],
) -> impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    let objects = objects.to_vec();
    move |q| match q.payload {
        ChoicePayload::SelectObjectsFromZone { .. } => {
            Some(ChoiceResponse::SubmitObjectSelection {
                objects: objects.clone(),
            })
        }
        _ => pay(q),
    }
}

fn activation(object: ObjectId) -> ChoiceResponse {
    ChoiceResponse::Activate {
        object,
        ability_id: "test.act".into(),
    }
}

fn pool(w: &World, p: PlayerId) -> Vec<ManaType> {
    let units = w.mana_pool(p);
    units.units().iter().map(|unit| unit.mana_type).collect()
}

fn add_mana(w: &mut World, kind: ManaType, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1).add(ManaUnit::new(kind, source));
    }
}

fn cost(w: &mut World, id: ObjectId, mana: &str) {
    face(w, id).mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    live(w);
}

fn of(zone: &str, player: &str) -> Value {
    json!({"zones":[zone],"pred":player,"player":me()})
}

fn creatures() -> Value {
    json!({"pred":"IS_CREATURE"})
}

/// A spell with `effect`, and `slots` for its targets.
fn spell(slots: Value, effect: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","targets":slots,"effect":effect}])
}

fn target(selector: Value) -> Value {
    json!({"slot":0,"min":1,"max":1,"selector":selector})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn zone_rule(action: &str, more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":"ZONE_RULE","action":action});
    for (key, v) in more.as_object().unwrap() {
        law[key] = v.clone();
    }
    law
}

fn power(w: &World, id: ObjectId) -> i64 {
    InterpEnv::object(w, id).unwrap().power.unwrap()
}

/// REQ-DSL-010. CR 611.2a. A continuous effect that lasts until something happens.
#[test]
fn req_dsl_010_until_an_event() {
    let until = json!({"kind":"UNTIL_EVENT","event":{"kind":"LIFE_GAINED","subject":me()}});
    let grow = |duration: &Value| {
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":[{"type":"CHAR",
            "layer":"7c","affected":itself(),
            "modification":{"op":"MODIFY_PT","power":3,"toughness":3}}]})
    };
    accept("Creature", &at_entry(grow(&until)));
    let (mut w, source) = main_phase();
    let before = power(&w, source);
    run(&mut w, source, grow(&until));
    live(&mut w);
    assert_eq!(power(&w, source), before + 3);
    run(&mut w, source, gain(json!({"LITERAL":1})));
    w.expire_flow(None).unwrap();
    assert_eq!(power(&w, source), before);
}

/// REQ-EVENT-001. CR 614.12. Creatures enter under the control of the player of the effect.
#[test]
fn req_event_001_enters_under_your_control() {
    let step = until_end(json!([zone_rule(
        "ENTER_UNDER_YOUR_CONTROL",
        json!({"objects":{"op":"AND","conditions":[creatures(),
            {"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}]}}),
    )]));
    accept("Creature", &at_entry(step));
}

/// REQ-ING-008. Rules about mana and about combat damage that name their players or a choice.
#[test]
fn req_ing_008_rules_that_play_reads() {
    let borrow = |more: Value| {
        let mut law = json!({"type":"RULE","kind":"MANA_RULE","action":"TAP_OTHERS_FOR_SPELLS",
            "objects":{"pred":"IS_LAND"}});
        for (key, v) in more.as_object().unwrap() {
            law[key] = v.clone();
        }
        rule(law)
    };
    accept("Enchantment", &borrow(json!({"players":me()})));
    assert!(refused(
        "Enchantment",
        borrow(json!({"players":me(),"more":1}))
    ));
    let assigns = |name: &str| {
        rule(
            json!({"type":"RULE","kind":"DAMAGE_ASSIGNMENT","assignment":name,
            "objects":itself()}),
        )
    };
    accept("Creature", &assigns("MAY_DIVIDE_AMONG_DEFENDERS"));
    accept("Creature", &assigns("MAY_TO_CREATURE"));
    assert!(refused("Creature", assigns("MAY_TO_LAND")));
    let play = |zone: &str| {
        rule(
            json!({"type":"RULE","kind":"PLAY_PERMISSION","action":"PLAY_LAND","zone":zone,
            "players":me(),"onceOnYourTurn":true,
            "objects":{"zones":[zone],"pred":"IS_LAND"}}),
        )
    };
    accept("Enchantment", &play("GRAVEYARD"));
    accept("Enchantment", &play("EXILE"));
    assert!(refused("Enchantment", play("HAND")));
}

/// REQ-EVENT-001. CR 615.1. "You may prevent" asks the controller of the ability.
#[test]
fn req_event_001_the_controller_may_prevent() {
    let shield = json!([{"kind":"REPLACEMENT","abilityId":"test.shield","optional":true,
        "match":{"event":"DAMAGE_DEALT","affected":everyone()},
        "replaceWith":[{"op":"PREVENT","amount":{"LITERAL":2}}]}]);
    accept("Creature", &shield);
    let (mut w, source) = main_phase();
    set(&mut w, source, shield);
    let hit = json!({"op":"DEAL_DAMAGE","source":itself(),"recipients":{"ref":"EACH_OPPONENT"},
        "amount":{"LITERAL":5}});
    let before = life(&w, P2);
    for (yes, lost) in [(true, 3), (false, 5)] {
        let (hit, ctx) = (hit.clone(), super::environment::context(P1, source));
        let mut asked = vec![];
        let after = answered(
            &w,
            move |w, c| w.instruction(c, &ctx, &op(hit.clone())),
            |q| {
                asked.push(q.chooser);
                Some(if yes {
                    ChoiceResponse::Yes
                } else {
                    ChoiceResponse::No
                })
            },
        );
        assert_eq!(asked, [P1]);
        assert_eq!(life(&after, P2), before - lost);
    }
}

/// REQ-DSL-010. CR 608.2d. Who guessed the number stays known.
#[test]
fn req_dsl_010_who_guessed() {
    let step = native(
        "native.choice.guess",
        json!({"store":"pick","min":1,"max":5}),
    );
    let (mut w, source) = main_phase();
    run(&mut w, source, step);
    let guesser = w.memories.get(source).unwrap().choice("chosenPlayer");
    assert_eq!(guesser, Some(&crate::memory::ChoiceValue::Player(P2)));
}

/// REQ-DSL-010. CR 603.7c. A delayed trigger keeps the word that was chosen as it was created.
#[test]
fn req_dsl_010_a_delayed_trigger_keeps_its_word() {
    let step = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"thisTurn":true,
        "trigger":{"mode":"EVENT","event":{"kind":"CAST","subject":{"zones":["STACK"],
            "pred":"HAS_SUBTYPE","value":{"textToken":"chosenType"}}}},
        "effect":[gain(json!({"LITERAL":1}))]});
    let (mut w, source) = main_phase();
    w.memories.get_mut_or_default(source).set_choice(
        "chosenType",
        crate::memory::ChoiceValue::CreatureType("Bird".into()),
    );
    live(&mut w);
    run(&mut w, source, step);
    let kept = format!("{:?}", w.play.hooks.flow.delayed);
    assert!(kept.contains("Bird") && !kept.contains("chosenType"));
}

/// REQ-DSL-003. CR 109.5. "Its controller" in a test is the controller of the tested object.
#[test]
fn req_dsl_003_the_controller_of_the_tested_object() {
    let small = json!({"op":"AND","conditions":[creatures(),{"pred":"MANA_VALUE","cmp":"LE",
        "value":{"COUNT":{"zones":["GRAVEYARD"],"pred":"OWNED_BY",
            "player":{"ref":"CONTROLLER_OF","of":{"ref":"AFFECTED"}}}}}]});
    let kill = json!([{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]);
    accept("Instant", &spell(json!([target(small.clone())]), kill));
    let (mut w, source) = main_phase();
    let theirs = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    cost(&mut w, theirs, "{1}");
    let number = json!({"COUNT":small});
    put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let before = value(&w, source, number.clone());
    put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    assert_eq!(value(&w, source, number), before + 1);
    let wrong = json!({"ref":"OWNER_OF","of":{"ref":"AFFECTED"}});
    assert!(serde_json::from_value::<fineprint_dsl::expr::ReferenceAST>(wrong).is_err());
}

/// REQ-CAST-001. CR 605.3b, 608.2h. As much mana as permanents were tapped for the cost.
#[test]
fn req_cast_001_mana_for_each_permanent_tapped() {
    let ability = makes(
        json!([{"cost":"TAP_SOURCE"},{"cost":"TAP_OBJECTS","count":{"LITERAL":99},"group":"UP_TO",
            "selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"CONTROLLED_BY","player":me()},
                {"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},{"pred":"UNTAPPED"}]}}]),
        json!([{"op":"REPEAT","times":{"MEMORY":"cost.object.tapped.count"},
            "body":[mana(json!({"mana":"{C}"}))]}]),
    );
    accept("Enchantment", &ability);
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, source, ability);
    let helpers = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Battlefield, "Artifact"));
    let w = act_with(&w, activation(source), pick(&helpers));
    assert_eq!(pool(&w, P1), [ManaType::Colorless; 2]);
}

/// REQ-FMT-004. CR 903.4. A color of the leader's identity for {1} and {T}.
#[test]
fn req_fmt_004_leader_colors_for_mana() {
    let modes: Vec<Value> = ["W", "U", "B", "R", "G"]
        .into_iter()
        .map(|color| {
            json!({"id":color,"effect":[mana(json!({"chosenColor":color,"onlyLeaderColor":true}))]})
        })
        .collect();
    let ability = |first: Value| {
        makes(
            json!([first,{"cost":"TAP_SOURCE"}]),
            json!([{"op":"CHOOSE_MODE","chooser":me(),"min":1,"max":1,"modes":modes}]),
        )
    };
    let paid = ability(json!({"cost":"PAY_MANA","mana":"{1}"}));
    accept("Artifact", &paid);
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let leader = put(&mut w, P1, ZoneKind::Command, "Creature");
    let card = w.zones.object(leader).unwrap().card;
    Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .unwrap()
        .color_identity = crate::objects::color_mask(fineprint_dsl::mana::Color::Green);
    w.format = Arc::new(crate::format::leader());
    w.play.command.leaders.insert(card, P1);
    set(&mut w, source, paid);
    add_mana(&mut w, ManaType::Colorless, 1);
    let w = act(&w, activation(source));
    assert_eq!(pool(&w, P1), [ManaType::Green]);
}

/// REQ-CAST-001. CR 605.3b. What a mana ability arranges for the next untap step.
#[test]
fn req_cast_001_mana_and_a_return_in_the_untap_step() {
    let back = |params: Value| {
        makes(
            json!([{"cost":"TAP_SOURCE"}]),
            json!([
                mana(json!({"mana":"{G}"})),
                native("native.zone.return_in_untap_step", params)
            ]),
        )
    };
    let ability = back(json!({"objects":itself()}));
    accept("Artifact", &ability);
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(&mut w, source, ability);
    let w = act(&w, activation(source));
    assert_eq!(pool(&w, P1), [ManaType::Green]);
    assert_eq!(w.untap_returns(P1), [source]);
}

/// REQ-DSL-014. CR 118.9, 702.170a. Keywords given to cards in a library.
#[test]
fn req_dsl_014_keywords_in_a_library() {
    let give = |keyword: &str, params: Value, objects: Value| {
        rule(json!({"type":"CHAR","layer":"6","affected":objects,
            "modification":{"op":"ADD_KEYWORD","keyword":keyword,"params":params}}))
    };
    let own = json!({"pred":"OWNED_BY","player":me()});
    let top = json!({"zones":["LIBRARY"],"op":"AND","conditions":[own,
        {"pred":"ZONE_POSITION","cmp":"LT","value":{"LITERAL":1}}]});
    let plot = give("PLOT", json!({"costFromMana":true}), top);
    let price = json!({"cost":{"cost":"PAY_MANA","mana":"{G}"}});
    let sling = give("WEB_SLINGING", price, of("LIBRARY", "OWNED_BY"));
    accept("Creature", &plot);
    accept("Creature", &sling);
    let (mut w, source) = main_phase();
    let cards = [(); 2].map(|()| {
        let id = put(&mut w, P1, ZoneKind::Library, "Creature");
        cost(&mut w, id, "{2}");
        id
    });
    set(&mut w, source, plot);
    let top = w.zones.contents(ZoneId::Library(P1))[0];
    for id in cards {
        let given = w.granted_keywords(id, &["PLOT"]).len();
        assert_eq!(given, usize::from(id == top));
    }
    set(&mut w, source, sling);
    for id in cards {
        assert_eq!(w.granted_keywords(id, &["WEB_SLINGING"]).len(), 1);
    }
}

/// REQ-DSL-010. CR 202.3. The greatest mana value among the cards exiled in a turn, as a size.
#[test]
fn req_dsl_010_mana_values_of_exiled_cards() {
    let key = "turn.greatest.test";
    let note = |more: Value| zone_rule("NOTE_EXILED", more);
    let size = json!({"type":"CHAR","layer":"7a","isCDA":true,"affected":itself(),
        "modification":{"op":"SET_BASE_PT","power":{"MEMORY":key},"toughness":5}});
    let abilities = json!([
        {"kind":"STATIC","abilityId":"test.note",
            "effects":[note(json!({"players":everyone(),"key":key}))]},
        {"kind":"STATIC","abilityId":"test.size","effects":[size]}]);
    accept("Creature", &abilities);
    for wrong in [
        json!({"players":everyone()}),
        json!({"players":everyone(),"key":"greatest"}),
        json!({"key":key}),
    ] {
        assert!(refused("Creature", rule(note(wrong))));
    }
    let (mut w, source) = main_phase();
    set(&mut w, source, abilities);
    assert_eq!(power(&w, source), 0);
    let exile = json!({"op":"MOVE","objects":bound("$it"),"toZone":"EXILE"});
    for (price, greatest) in [("{2}", 2), ("{5}", 5), ("{3}", 5)] {
        let card = put(&mut w, P2, ZoneKind::Graveyard, "Creature");
        cost(&mut w, card, price);
        let ctx = naming(source, card);
        run_as(&mut w, &ctx, exile.clone());
        assert_eq!(power(&w, source), greatest);
    }
    w.begin_turn(P2).unwrap();
    assert_eq!(power(&w, source), 0);
}

/// REQ-DSL-010. CR 611.2b, 701.23a. Found cards are exiled, and can be played after that.
#[test]
fn req_dsl_010_found_cards_can_be_played() {
    let law = |permission: Value| {
        rule(zone_rule(
            "EXILE_FOUND_CARDS",
            json!({"players":{"ref":"EACH_OPPONENT"},"linkId":"test.found",
                "permission":permission}),
        ))
    };
    let plain = json!({"players":{"ref":"EACH_OPPONENT"},"linkId":"test.found"});
    accept("Creature", &rule(zone_rule("EXILE_FOUND_CARDS", plain)));
    accept("Creature", &law(json!("PLAY:ANY_COLOR")));
    for wrong in [json!("SOMETIMES"), json!("PLAY:NEVER"), json!(true)] {
        assert!(refused("Creature", law(wrong)));
    }
    let (mut w, source) = main_phase();
    set(&mut w, source, law(json!("PLAY:ANY_COLOR")));
    let card = put(&mut w, P2, ZoneKind::Library, "Creature");
    let grants = w.play.hooks.grants.len();
    let mut choices = ChoiceContext::auto_default();
    assert!(w.exile_found_cards(&mut choices, P2, &[card]).unwrap());
    assert_eq!(w.zones.contents(ZoneId::Exile).len(), 1);
    assert_eq!(w.play.hooks.grants.len(), grants + 1);
}

/// REQ-ING-010. The trial of a spell has a creature of a defending player, or a tapped one.
#[test]
fn req_ing_010_targets_in_the_trial() {
    let theirs = json!({"op":"AND","conditions":[creatures(),
        {"pred":"CONTROLLED_BY","player":{"players":"DEFENDING_PLAYERS"}}]});
    let bounce = json!([{"op":"MOVE","objects":{"ref":"TARGET","slot":0},"toZone":"HAND"}]);
    accept("Instant", &spell(json!([target(theirs)]), bounce));
    let mut def = serde_json::to_value(defs().remove(0)).unwrap();
    def["cardDefId"] = json!("test.aura");
    let f = &mut def["faces"][0];
    f["cardTypes"] = json!(["Enchantment"]);
    f["subtypes"] = json!(["Aura"]);
    f["abilities"] = json!([{"kind":"KEYWORD","abilityId":"test.on","keyword":"ENCHANT",
        "params":{"object":creatures(),"onlyAsChosen":{"pred":"TAPPED"}}}]);
    f.as_object_mut().unwrap().remove("power");
    f.as_object_mut().unwrap().remove("toughness");
    let def: CardDefinitionDSL = serde_json::from_value(def).unwrap();
    let mut engine = crate::api::RulesEngine::new();
    let report = engine.register_card_definitions(vec![def.seal().unwrap()]);
    assert!(report.rejected.is_empty(), "{:?}", report.rejected);
}
