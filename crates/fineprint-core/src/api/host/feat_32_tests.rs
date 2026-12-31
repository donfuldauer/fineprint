// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What sacrificed permanents add up to, mana that counts as another color, costs of special
//! actions, paid life and what follows the mana of an ability (REQ-CAST-001, REQ-DSL-015).
//! Synthetic cards only (R5).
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

fn law(kind: &str, more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":kind,"players":me()});
    for (key, value) in more.as_object().unwrap() {
        law[key] = value.clone();
    }
    law
}

fn unreadable(v: Value) {
    assert!(
        serde_json::from_value::<Instruction>(v.clone()).is_err(),
        "{v}"
    );
}

fn mine(kind: &str) -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"HAS_CARD_TYPE",
        "value":{"name":kind}},{"pred":"CONTROLLED_BY","player":me()}]})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn use_of(object: ObjectId) -> ChoiceResponse {
    ChoiceResponse::Activate {
        object,
        ability_id: "test.use".into(),
    }
}

fn ability(cost: Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.use","cost":cost,"effect":effect}])
}

/// REQ-CAST-001. CR 608.2h. What several sacrificed permanents add up to, without the source.
#[test]
fn req_cast_001_totals_of_sacrificed_permanents() {
    let (mut w, _) = main_phase();
    let altar = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    // P1 has the creature of the world, a 2/2 or so, and gets two more.
    for _ in 0..2 {
        put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    }
    let creatures = w
        .permanents
        .ids()
        .into_iter()
        .filter(|&id| id != altar && w.live_controller(id) == Some(P1));
    let views = creatures.filter_map(|id| crate::interp::InterpEnv::object(&w, id));
    let sum: i64 = views.filter_map(|v| v.power).sum();
    let abilities = |key: &str| {
        ability(
            json!([{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}},
                {"cost":"SACRIFICE","selector":mine("Creature"),"count":{"LITERAL":3}}]),
            json!([gain(json!({"MEMORY":key}))]),
        )
    };
    let total = abilities("cost.object.sacrificed.totalPower");
    assert!(!refused("Artifact", total.clone()));
    set(&mut w, altar, total);
    let mut w = act(&w, use_of(altar));
    resolve(&mut w);
    assert_eq!(life(&w, P1), 20 + sum);
}

/// REQ-CAST-001. CR 700.9. Whether the sacrificed creature was modified.
#[test]
fn req_cast_001_sacrificed_creature_was_modified() {
    let (mut w, _) = main_phase();
    let altar = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let key = "cost.object.sacrificed.designation.modified";
    let test = json!({"pred":"COMPARE","lhs":{"MEMORY":key},"cmp":"EQ","rhs":{"LITERAL":1}});
    let abilities = ability(
        json!([{"cost":"SACRIFICE","count":{"LITERAL":1},"selector":mine("Creature")}]),
        json!([{"op":"IF","cond":test,"then":[gain(json!({"LITERAL":3}))]}]),
    );
    assert!(!refused("Artifact", abilities.clone()));
    set(&mut w, altar, abilities);
    let creatures: Vec<_> = w
        .permanents
        .ids()
        .into_iter()
        .filter(|&id| id != altar)
        .collect();
    for id in creatures {
        run(
            &mut w,
            id,
            json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"+1/+1",
                "count":{"LITERAL":1}}),
        );
    }
    live(&mut w);
    let mut w = act(&w, use_of(altar));
    resolve(&mut w);
    assert_eq!(life(&w, P1), 23);
}

/// REQ-CAST-001. CR 609.4b. Mana of one type that can be spent as another, or as any color.
#[test]
fn req_cast_001_mana_of_one_type_as_another() {
    let spend = |mana: &str, to: &str| {
        rule(law(
            "MANA_RULE",
            json!({"action":"SPEND_AS","mana":mana,"as":to}),
        ))
    };
    assert!(!refused("Creature", spend("{W}", "{R}")));
    assert!(!refused("Creature", spend("{U}", "ANY_COLOR")));
    for (mana, to) in [("{W}", "{W}"), ("{1}", "ANY_COLOR"), ("{W}", "ANY_TYPE")] {
        assert!(refused("Creature", spend(mana, to)), "{mana} {to}");
    }
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{R}{R}{W}");
    add_mana(&mut w, ManaType::White, 2);
    add_mana(&mut w, ManaType::Red, 1);
    assert!(!offers(&w, card, "NORMAL"));
    for (mana, to, able) in [
        ("{W}", "{R}", true),
        ("{W}", "ANY_COLOR", true),
        ("{W}", "{G}", false),
        ("{R}", "{W}", false),
    ] {
        set(&mut w, source, spend(mana, to));
        assert_eq!(offers(&w, card, "NORMAL"), able, "{mana} {to}");
    }
    // White counts as red, but the red that it counts as doesn't count as green.
    cost(&mut w, card, "{G}{G}{G}");
    let mut both = spend("{W}", "{R}");
    both[0]["effects"] = json!([both[0]["effects"][0], spend("{R}", "{G}")[0]["effects"][0]]);
    set(&mut w, source, both);
    assert!(!offers(&w, card, "NORMAL"));
}

/// REQ-CAST-001. CR 601.2h. No mana can be spent on the spell, so only a cost of {0} can be paid.
#[test]
fn req_cast_001_spell_that_takes_no_mana() {
    let own = json!([{"kind":"STATIC","abilityId":"test.rule","effects":[{"type":"RULE",
        "kind":"MANA_RULE","action":"NO_MANA","objects":{"ref":"SELF"}}]}]);
    assert!(!refused("Sorcery", own.clone()));
    assert!(refused(
        "Creature",
        rule(law("MANA_RULE", json!({"action":"NO_MANA"})))
    ));
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{1}");
    add_mana(&mut w, ManaType::Green, 3);
    assert!(offers(&w, card, "NORMAL"));
    set(&mut w, card, own);
    assert!(!offers(&w, card, "NORMAL"));
    cost(&mut w, card, "{0}");
    assert!(offers(&w, card, "NORMAL"));
}

/// REQ-ING-008. CR 116.2, 601.2f. Changes of the costs of special actions.
#[test]
fn req_ing_008_costs_of_special_actions() {
    let change = |kind: &str, more: Value| {
        let mut l = law(kind, json!({"genericAmount":{"LITERAL":2}}));
        for (key, value) in more.as_object().unwrap() {
            l[key] = value.clone();
        }
        rule(l)
    };
    let more = |name: &str| change("COST_INCREASE", json!({ "costKeyword": name }));
    let first = json!({"costKeyword":"FORETELL","firstEachTurn":true});
    assert!(!refused("Creature", more("MORPH")));
    assert!(!refused(
        "Creature",
        change("COST_REDUCTION", first.clone())
    ));
    let own = json!({"costKeyword":"TURN_FACE_UP","objects":{"ref":"SELF"}});
    assert!(!refused("Creature", change("COST_REDUCTION", own)));
    let bad = json!({"costKeyword":"MORPH","firstEachTurn":true});
    assert!(refused("Creature", change("COST_REDUCTION", bad)));

    let (mut w, source) = main_phase();
    let cards = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Hand, "Creature"));
    for card in cards {
        set(
            &mut w,
            card,
            json!([{"kind":"KEYWORD","abilityId":"test.foretell","keyword":"FORETELL",
                "params":{"cost":[{"cost":"PAY_MANA","mana":"{1}"}]}}]),
        );
    }
    let able = |w: &World, id| !w.payable_routes(P1, id, "FORETELL").is_empty();
    assert!(!able(&w, cards[0]));
    set(&mut w, source, change("COST_REDUCTION", first));
    assert!(able(&w, cards[0]) && able(&w, cards[1]));
    w.note_foretold(P1, cards[0]);
    assert!(!able(&w, cards[1]));
}

/// REQ-EVENT-001. CR 119.4. Paid life triggers with its amount; other lost life doesn't.
#[test]
fn req_event_001_life_that_is_paid() {
    let trigger = |paid: Value| {
        json!([{"kind":"TRIGGERED","abilityId":"test.paid","trigger":{"mode":"EVENT",
            "event":{"kind":"LIFE_LOST","subject":me(),"filters":{"paid":paid},
                "bind":{"amount":"$n"}}},
            "effect":[{"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge",
                "count":{"LITERAL":1}}]},
            {"kind":"ACTIVATED","abilityId":"test.use",
                "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}],
                "effect":[{"op":"DRAW","player":me(),"count":{"LITERAL":1}}]}])
    };
    assert!(!refused("Artifact", trigger(json!(true))));
    assert!(refused("Artifact", trigger(json!(7))));
    let (mut w, source) = main_phase();
    set(&mut w, source, trigger(json!(true)));
    run(
        &mut w,
        source,
        json!({"op":"LOSE_LIFE","player":me(),"amount":{"LITERAL":1}}),
    );
    assert!(w.play.waiting.is_empty());
    let w = act(&w, use_of(source));
    assert_eq!(life(&w, P1), 17);
    assert_eq!(w.play.waiting.len() + w.play.stack.len(), 2);
}

/// REQ-CAST-001. CR 601.3, 611.2a. A permission gives the spell a keyword until end of turn.
#[test]
fn req_cast_001_permission_that_gives_a_keyword() {
    let allow = |gains: Value| {
        rule(law(
            "CAST_PERMISSION",
            json!({"action":"CAST","zone":"GRAVEYARD","gains":gains,
                "objects":{"zones":["STACK"],"pred":"IS_CREATURE"}}),
        ))
    };
    assert!(!refused("Creature", allow(json!(["HASTE"]))));
    for bad in [json!([]), json!("HASTE"), json!(["test.none"])] {
        assert!(refused("Creature", allow(bad)));
    }
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    cost(&mut w, card, "{0}");
    set(&mut w, source, allow(json!(["HASTE"])));
    let mut w = act(&w, cast_of(card, 0, "NORMAL"));
    resolve(&mut w);
    let now = w.permanents.ids().into_iter().max().unwrap();
    let view = crate::interp::InterpEnv::object(&w, now).unwrap();
    assert!(view.keywords.contains("HASTE"));
}

/// REQ-CAST-001. CR 122.1. Counters that the payer gets are a cost.
#[test]
fn req_cast_001_counters_for_the_payer() {
    let (mut w, source) = main_phase();
    let abilities = ability(
        json!([{"cost":"PUT_COUNTERS","on":me(),"kind":"poison","amount":{"LITERAL":5}}]),
        json!([gain(json!({"LITERAL":1}))]),
    );
    assert!(!refused("Artifact", abilities.clone()));
    set(&mut w, source, abilities);
    let w = act(&w, use_of(source));
    assert_eq!(w.play.stack.len(), 1);
    assert_eq!(w.game.player(P1).unwrap().counter("poison"), 5);
}

/// REQ-DSL-010. CR 118.7a, 118.12. The mana cost of an object, reduced, and X beside other mana.
#[test]
fn req_dsl_010_price_with_a_reduction_or_with_x() {
    let (mut w, source) = main_phase();
    cost(&mut w, source, "{3}{G}");
    let unless = |more: Value| {
        let mut step = json!({"op":"UNLESS","payer":me(),"cost":[],
            "body":[{"op":"LOSE_LIFE","player":me(),"amount":{"LITERAL":3}}]});
        for (key, value) in more.as_object().unwrap() {
            step[key] = value.clone();
        }
        step
    };
    let less = unless(json!({"manaCostOf":{"ref":"SELF"},"reduceGeneric":2}));
    let x = unless(json!({"cost":[{"cost":"PAY_MANA","mana":"{X}{G}"}],"costX":{"LITERAL":1}}));
    add_mana(&mut w, ManaType::Green, 2);
    for step in [less, x] {
        assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
        let ctx = super::environment::context(P1, source);
        let step = op(step);
        let paid = answered(&w, move |w, c| w.instruction(c, &ctx, &step), pay);
        assert_eq!((life(&paid, P1), paid.mana_pool(P1).len()), (20, 0));
    }
    unreadable(unless(
        json!({"manaCostOf":{"ref":"SELF"},"reduceGeneric":0}),
    ));
    unreadable(unless(
        json!({"cost":[{"cost":"PAY_MANA","mana":"{1}"}],"reduceGeneric":1}),
    ));
    unreadable(unless(
        json!({"cost":[{"cost":"PAY_MANA","mana":"{G}"}],"costX":{"LITERAL":1}}),
    ));
}

/// REQ-DSL-003. CR 107.4. Colored symbols of a mana cost; a hybrid symbol counts once.
#[test]
fn req_dsl_003_colored_mana_symbols() {
    let (mut w, source) = main_phase();
    cost(&mut w, source, "{2}{W/U}{G}{C}");
    let count = json!({"AGGREGATE":{"op":"SUM","attr":"MANA_SYMBOLS","selector":{"ref":"SELF"}}});
    let step = gain(count);
    assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
    run(&mut w, source, step);
    assert_eq!(life(&w, P1), 22);
    unreadable(gain(
        json!({"AGGREGATE":{"op":"SUM","attr":"POWER","color":{"name":"red"},
            "selector":{"ref":"SELF"}}}),
    ));
}

/// REQ-DSL-003. CR 702.143a. Foretold cards in exile are counted.
#[test]
fn req_dsl_003_foretold_cards_in_exile() {
    let (mut w, source) = main_phase();
    let [foretold, _other] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Exile, "Creature"));
    w.play
        .exiled
        .insert(foretold, (P1, 1, "FORETELL".to_owned()));
    let count = json!({"COUNT":{"zones":["EXILE"],"op":"AND","conditions":[
        {"pred":"HAS_DESIGNATION","kind":"FORETOLD"},{"pred":"OWNED_BY","player":me()}]}});
    run(&mut w, source, gain(count));
    assert_eq!(life(&w, P1), 21);
}

/// REQ-CAST-004. CR 605.3b, 603.12. Life lost, counters and a reflexive trigger after the mana.
#[test]
fn req_cast_004_what_follows_the_mana() {
    let mana = json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
        "params":{"mana":"{C}"}});
    let lose = json!({"op":"LOSE_LIFE","player":{"players":"ALL_PLAYERS"},"amount":{"LITERAL":1}});
    let rad = json!({"op":"PUT_COUNTERS","objects":me(),"kind":"rad","count":{"LITERAL":2}});
    let then = json!({"op":"REFLEXIVE_TRIGGER","ifActionTaken":[{"op":"REMEMBER",
        "key":"clause.happened","into":"MEMORY","value":{"LITERAL":1}}],
        "effect":[gain(json!({"LITERAL":5}))]});
    for (i, tail) in [lose, rad, then].into_iter().enumerate() {
        let abilities = json!([{"kind":"ACTIVATED","abilityId":"test.use","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[mana, tail]}]);
        let (mut w, _) = main_phase();
        let rock = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        set(&mut w, rock, abilities);
        let w = act(&w, use_of(rock));
        assert_eq!(w.mana_pool(P1).len(), 1, "{i}");
        let lost = i64::from(i == 0);
        assert_eq!((life(&w, P1), life(&w, P2)), (20 - lost, 20 - lost), "{i}");
        let rads = w.game.player(P1).unwrap().counter("rad");
        assert_eq!(rads, if i == 1 { 2 } else { 0 });
        let triggers = w.play.waiting.len() + w.play.stack.len();
        assert_eq!(triggers, usize::from(i == 2));
    }
}

/// REQ-CAST-002. CR 702.103a, 601.3. A card cast from the graveyard for its bestow cost only.
#[test]
fn req_cast_002_bestow_from_the_graveyard() {
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let f = face(&mut w, card);
    f.card_types = vec!["Enchantment".into(), "Creature".into()];
    cost(&mut w, card, "{0}");
    let bestow = json!({"kind":"KEYWORD","abilityId":"test.bestow","keyword":"BESTOW",
        "params":{"cost":[{"cost":"PAY_MANA","mana":"{G}"}]}});
    let allow = json!({"kind":"STATIC","abilityId":"test.allow","functionsIn":["GRAVEYARD"],
        "effects":[law("CAST_PERMISSION", json!({"action":"CAST","zone":"GRAVEYARD",
            "onlyMode":"BESTOW","objects":{"ref":"SELF"}}))]});
    add_mana(&mut w, ManaType::Green, 1);
    set(&mut w, card, json!([bestow]));
    assert!(!offers(&w, card, "BESTOW"));
    set(&mut w, card, json!([bestow, allow]));
    assert!(offers(&w, card, "BESTOW"));
    assert!(!offers(&w, card, "NORMAL"));
}

/// REQ-CAST-001. CR 601.2f. Life for each target.
#[test]
fn req_cast_001_life_for_each_target() {
    let spell = json!([{"kind":"STATIC","abilityId":"test.price","effects":[{"type":"RULE",
        "kind":"COST_INCREASE","objects":{"ref":"SELF"},"perTarget":true,
        "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":3}}]}]},
        {"kind":"SPELL","abilityId":"test.spell","targets":[{"slot":0,"min":1,"max":1,
            "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}],
        "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]);
    assert!(!refused("Sorcery", spell.clone()));
    let mut less = spell.clone();
    less[0]["effects"][0]["kind"] = json!("COST_REDUCTION");
    assert!(refused("Sorcery", less));
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    cost(&mut w, card, "{0}");
    set(&mut w, card, spell);
    let w = act(&w, cast_of(card, 0, "NORMAL"));
    assert_eq!((w.play.stack.len(), life(&w, P1)), (1, 17));
}

/// REQ-DSL-015. CR 118.9. A keyword whose cost is the mana cost of the card that gets it.
#[test]
fn req_dsl_015_given_cost_is_the_mana_cost() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Instant");
    cost(&mut w, card, "{G}");
    let given = json!([{"kind":"STATIC","abilityId":"test.given","effects":[{"type":"CHAR",
        "layer":"6","affected":{"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":me()},
        "modification":{"op":"ADD_KEYWORD","keyword":"BEAM_ME_UP",
            "params":{"costFromMana":true}}}]}]);
    assert!(!refused("Enchantment", given.clone()));
    set(&mut w, source, given);
    assert_eq!(w.granted_keywords(card, &["BEAM_ME_UP"]).len(), 1);
}
