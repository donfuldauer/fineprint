// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Copies of departed objects, names that an effect gives itself, chosen words in counts, histories
//! that spells ask about, limited free casts, chosen mana and lands that can't be played
//! (REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoiceOptions, ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::interp::{EvalContext, InterpEnv, Referent, eval_value};
use crate::mana::ManaType;
use fineprint_dsl::ability::RuleModification;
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

/// REQ-ING-009. CR 605.1b. A triggered mana ability may count its mana.
#[test]
fn req_ing_009_counted_mana_of_a_trigger_passes_the_lint() {
    use fineprint_dsl::lint::{LintContext, LintId, lint_definition};
    let findings = |params: Value| {
        let mut def = defs().remove(0);
        def.faces[0].abilities = serde_json::from_value(json!([
            {"kind":"TRIGGERED","abilityId":"test.more","isManaAbility":true,
                "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","subject":mine(),
                    "filters":{"tappedForMana":true}}},
                "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
                    "params":params}]}]))
        .unwrap();
        let report = lint_definition(&def, &LintContext::default());
        report.with_id(LintId::MANA_ABILITY).count()
    };
    let made = |amount: Value| json!({"mana":"{G}","player":{"ref":"THAT_PLAYER"},"amount":amount});
    assert_eq!(findings(made(json!({"COUNT":mine()}))), 0);
    assert_eq!(findings(made(json!({"NOTHING":1}))), 1);
}

/// REQ-EVENT-001. CR 608.2h, 614.11. What the instructions of a replaced draw choose or remember
/// themselves isn't fixed when the replacement is made.
#[test]
fn req_event_001_draw_rule_keeps_its_own_names() {
    let (mut w, source) = main_phase();
    let yard = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let next = |body: Value| {
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"RULE","kind":"DRAW_RULE","uses":1,"ability":{
                "kind":"REPLACEMENT","abilityId":"test.draw",
                "match":{"event":"DRAWN","affected":me()},
                "replaceWith":[{"op":"INSTEAD","instructions":body}]}}]})
    };
    let remembered = json!([
        {"op":"REMEMBER","key":"local.cards","into":"MEMORY",
            "objects":{"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":me()}},
        {"op":"MOVE","objects":{"ref":"REMEMBERED","key":"local.cards"},"toZone":"EXILE"}]);
    let repeated = json!([{"op":"FOR_EACH","iterator":{"zones":["GRAVEYARD"]},"bind":"$x",
        "body":[{"op":"MOVE","objects":{"ref":"BOUND","var":"$x"},"toZone":"EXILE"}]}]);
    for body in [remembered, repeated] {
        let mut w = w.clone();
        run(&mut w, source, next(body));
        let before = hand(&w, P1);
        run(
            &mut w,
            source,
            json!({"op":"DRAW","player":me(),"count":{"LITERAL":1}}),
        );
        assert_eq!(hand(&w, P1), before);
        assert!(w.zones.object(yard).is_none());
        assert_eq!(w.zones.contents(ZoneId::Exile).len(), 1);
    }
}

/// REQ-DSL-015. CR 608.2h, 707.2. A permanent becomes a copy of a creature that has died.
#[test]
fn req_dsl_015_copy_of_a_departed_creature() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let f = face(&mut w, other);
    f.name = "test.other".into();
    f.power = Some(ValueExpressionAST::Literal(5));
    live(&mut w);
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(other)]);
    let gone = json!({"ref":"BOUND","var":"$it"});
    run_as(&mut w, &ctx, json!({"op":"DESTROY","objects":gone.clone()}));
    assert!(w.zones.object(other).is_none());
    run_as(
        &mut w,
        &ctx,
        json!({"op":"NATIVE_EFFECT","id":"native.permanent.become_copy","version":1,
            "params":{"objects":{"ref":"SELF"},"of":gone,
                "duration":{"kind":"UNTIL_END_OF_TURN"}}}),
    );
    let view = InterpEnv::object(&w, source).unwrap();
    assert!(view.characteristics.names.contains("test.other"));
    assert_eq!(view.power, Some(5));
}

/// REQ-DSL-012. CR 607.2d, 613.4c. A static ability counts the permanents of the chosen color.
#[test]
fn req_dsl_012_chosen_color_in_a_static_count() {
    let (mut w, source) = main_phase();
    let bird = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    face(&mut w, bird).color_indicator = fineprint_dsl::card::ColorBitmask::new(2);
    let count = json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_COLOR",
        "value":{"textToken":"chosenColor"}}});
    let ability = json!([{"kind":"STATIC","abilityId":"test.count","effects":[
        {"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
            "modification":{"op":"MODIFY_PT","power":count,"toughness":0}}]}]);
    assert!(!refused("Creature", ability.clone()));
    let base = power(&w, source).unwrap();
    set(&mut w, source, ability);
    assert_eq!(power(&w, source), Some(base), "no color is chosen");
    for (color, more) in [("BLUE", 1), ("RED", 0)] {
        w.memories.get_mut_or_default(source).set_choice(
            "chosenColor",
            crate::memory::ChoiceValue::Color(color.into()),
        );
        live(&mut w);
        assert_eq!(power(&w, source), Some(base + more), "{color}");
    }
}

/// REQ-ING-010a. A spell whose target needs a history of this turn can be tried out.
#[test]
fn req_ing_010a_targets_with_a_history_of_this_turn() {
    let spell = |selector: Value, effect: Value| {
        refused(
            "Sorcery",
            json!([{"kind":"SPELL","abilityId":"test.spell",
                "targets":[{"slot":0,"min":1,"max":1,"selector":selector}],"effect":[effect]}]),
        )
    };
    for put in [
        json!({"pred":"PUT_INTO_ZONE_THIS_TURN","from":"BATTLEFIELD"}),
        json!({"pred":"PUT_INTO_ZONE_THIS_TURN","cause":"DISCARD"}),
        json!({"pred":"PUT_INTO_ZONE_THIS_TURN"}),
    ] {
        let selector = json!({"zones":["GRAVEYARD"],"op":"AND",
            "conditions":[{"pred":"IS_CREATURE"},put]});
        let back = json!({"op":"MOVE","objects":target(),"toZone":"HAND"});
        assert!(!spell(selector, back));
    }
    for role in ["BLOCKED", "BLOCKED_BY", "EITHER"] {
        let selector = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"IS_CREATURE"},
            {"pred":"BLOCK_PAIR_THIS_TURN","role":role,"with":{"pred":"IS_CREATURE"}}]});
        assert!(!spell(selector, json!({"op":"DESTROY","objects":target()})));
    }
}

/// REQ-DSL-004. CR 608.2h, 608.2i. A history can ask about the card that arrived instead of the
/// permanent that left.
#[test]
fn req_dsl_004_zone_changes_of_the_card_that_arrived() {
    let (mut w, source) = main_phase();
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    face(&mut w, relic).power = Some(ValueExpressionAST::Literal(3));
    face(&mut w, relic).toughness = Some(ValueExpressionAST::Literal(3));
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.animate","effects":[{"type":"CHAR","layer":"4",
            "affected":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
            "modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}}]}]),
    );
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings.insert(
        "$all".into(),
        vec![Referent::Object(relic), Referent::Object(bear)],
    );
    run_as(
        &mut w,
        &ctx,
        json!({"op":"DESTROY","objects":{"ref":"BOUND","var":"$all"}}),
    );
    let query = |form: Value| {
        let mut body = json!({"to":"GRAVEYARD","where":{"pred":"IS_CREATURE"}});
        if !form.is_null() {
            body["as"] = form;
        }
        json!({"HISTORY":{"ZONE_CHANGES_THIS_TURN":body}})
    };
    let count = |form: Value| {
        let v = query(form);
        let expr: ValueExpressionAST = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(&expr).unwrap(), v);
        eval_value(&w, &ctx, &expr).unwrap()
    };
    assert_eq!(count(Value::Null), 2);
    assert_eq!(count(json!("ARRIVED")), 1);
    let bad = json!({"HISTORY":{"ZONE_CHANGES_THIS_TURN":{"to":"GRAVEYARD","as":"ARRIVED"}}});
    for v in [query(json!("LEFT")), bad] {
        assert!(serde_json::from_value::<ValueExpressionAST>(v).is_err());
    }
}

/// REQ-ING-010a. CR 601.2b, 608.2h. A spell that reads a card revealed for its additional cost can
/// be tried out.
#[test]
fn req_ing_010a_numbers_of_a_revealed_card() {
    assert!(!refused(
        "Sorcery",
        json!([
            {"kind":"STATIC","abilityId":"test.extra","functionsIn":["STACK"],"effects":[
                {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.test.extra",
                    "optional":false,"cost":[{"cost":"REVEAL",
                        "selector":{"zones":["HAND"],"pred":"IS_CREATURE"}}]}]},
            {"kind":"SPELL","abilityId":"test.spell","effect":[{"op":"GAIN_LIFE","player":me(),
                "amount":{"MEMORY":"cost.object.revealed.power"}}]}])
    ));
}

/// REQ-DSL-010. CR 122.1, 608.2d. For each kind of counter the player adds one or removes one.
#[test]
fn req_dsl_010_each_kind_of_counter_added_or_removed() {
    let (mut w, source) = main_phase();
    for (kind, n) in [("+1/+1", 2), ("charge", 3)] {
        run(
            &mut w,
            source,
            json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,
                "count":{"LITERAL":n}}),
        );
    }
    let step = json!({"op":"COPY_COUNTERS","objects":{"ref":"SELF"},"each":1,"orRemove":true});
    round_trip(&step);
    let ctx = super::environment::context(P1, source);
    let act = op(step.clone());
    let mut asked = 0;
    let after = answered(
        &w,
        move |w, c| w.instruction(c, &ctx, &act),
        |_| {
            asked += 1;
            let modes = vec![u32::from(asked == 2)];
            Some(ChoiceResponse::SelectModes { modes })
        },
    );
    assert_eq!(asked, 2);
    let held = |kind: &str| after.events.markers().counter(source, kind);
    assert_eq!([held("+1/+1"), held("charge")], [3, 2]);
    let mut bad = step.clone();
    bad["orRemove"] = json!(false);
    unreadable(bad);
    let mut bad = step.clone();
    bad.as_object_mut().unwrap().remove("each");
    unreadable(bad);
    let mut bad = step;
    bad["from"] = json!({"ref":"SELF"});
    unreadable(bad);
}

fn exile_grant(more: Value) -> Value {
    let mut grant = json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","players":me(),
        "zone":"EXILE","onlyMode":"WITHOUT_PAYING","oncePerTurn":"EACH",
        "objects":{"zones":["EXILE"],"pred":"IS_CREATURE"}});
    for (key, value) in more.as_object().unwrap() {
        grant[key] = value.clone();
    }
    rule(grant)
}

/// REQ-CAST-001. CR 118.9, 601.3. Once each turn, one of the exiled cards may be cast without paying.
#[test]
fn req_cast_001_free_cast_from_exile_once_each_turn() {
    let (mut w, source) = main_phase();
    set(&mut w, source, exile_grant(json!({})));
    let cards = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Exile, "Creature"));
    let relic = put(&mut w, P1, ZoneKind::Exile, "Artifact");
    for id in cards {
        face(&mut w, id).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{7}").ok();
    }
    live(&mut w);
    let cast = |object| ChoiceResponse::InitiateCast {
        object,
        face_index: 0,
        cast_mode: "WITHOUT_PAYING".into(),
    };
    let offered = |w: &World, id| w.priority_actions(P1).contains(&cast(id));
    assert!(cards.iter().all(|id| offered(&w, *id)) && !offered(&w, relic));
    let action = cast(cards[0]);
    let mut w = answered(
        &w,
        move |w, c| w.try_take_action(P1, &action, c).map(|_| ()),
        |_| None,
    );
    assert_eq!(w.play.stack.len(), 1);
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    live(&mut w);
    assert!(!offered(&w, cards[1]), "the permission is used up");
}

/// REQ-ING-008. A limit of a cast permission that play doesn't read is refused.
#[test]
fn req_ing_008_malformed_limits_of_free_casts() {
    assert!(!refused("Creature", exile_grant(json!({}))));
    for more in [
        json!({"oncePerTurn":"YOURS"}),
        json!({"zone":"GRAVEYARD"}),
        json!({"onlyMode":"NORMAL"}),
    ] {
        assert!(refused("Creature", exile_grant(more.clone())), "{more}");
    }
}

/// A land of P1 that taps for `mana`.
fn tapper(w: &mut World, mana: &str) -> ObjectId {
    let id = put(w, P1, ZoneKind::Battlefield, "Land");
    set(
        w,
        id,
        json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT",
                "id":"native.mana.add","version":1,"params":{"mana":mana,"player":me()}}]}]),
    );
    id
}

fn output_rule(more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":"MANA_RULE","action":"PRODUCE_INSTEAD",
        "objects":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},"sameAmount":true});
    for (key, value) in more.as_object().unwrap() {
        law[key] = value.clone();
    }
    law
}

/// What P1 gets from `land` if they take the option `pick`, and how many options there are.
fn tapped(w: &World, land: ObjectId, pick: u32) -> (Vec<ManaType>, usize) {
    let mut count = 0;
    let after = answered(
        w,
        move |w, c| {
            w.activate_mana_atomically(c, P1, land, "test.tap", None)?
                .map(|_| ())
                .map_err(|e| failure(format!("{e:?}")))
        },
        |q| {
            let ChoicePayload::ChooseModes { labels, .. } = &q.payload else {
                return None;
            };
            assert!(matches!(q.options, ChoiceOptions::Validator(_)));
            count = labels.len();
            Some(ChoiceResponse::SelectModes { modes: vec![pick] })
        },
    );
    let pool = after.mana_pool(P1);
    let made = ManaType::ALL
        .into_iter()
        .flat_map(|t| std::iter::repeat_n(t, pool.count(t)))
        .collect();
    (made, count)
}

/// REQ-CAST-001. CR 106.12, 614.1a, 616.1. The player chooses the color, or the order of the rules.
#[test]
fn req_cast_001_chosen_output_of_a_land() {
    let (mut w, source) = main_phase();
    set(&mut w, source, rule(output_rule(json!({"mana":"CHOSEN"}))));
    let land = tapper(&mut w, "{C}{C}");
    assert_eq!(w.mana_output_count(P1, land, "test.tap"), 5);
    assert_eq!(tapped(&w, land, 3), (vec![ManaType::Red; 2], 5));
    let options = w.mana_sources(P1);
    let source_of = options.iter().find(|s| s.source == land).unwrap();
    assert_eq!(source_of.outputs.len(), 5);
    // A payment names one of them.
    let mut paid = w.clone();
    paid.activate_mana_ability_with_output(P1, land, "test.tap", 4)
        .unwrap();
    assert_eq!(paid.mana_pool(P1).count(ManaType::Green), 2);

    let two = json!([{"kind":"STATIC","abilityId":"test.rule","effects":[
        output_rule(json!({"mana":"{R}"})),output_rule(json!({"mana":"{U}"}))]}]);
    set(&mut w, source, two);
    assert_eq!(tapped(&w, land, 0), (vec![ManaType::Blue; 2], 2));
    assert_eq!(tapped(&w, land, 1), (vec![ManaType::Red; 2], 2));

    let mixed = tapper(&mut w, "{G}{C}");
    let colored = json!({"mana":"{B}","onlyColored":true});
    set(&mut w, source, rule(output_rule(colored)));
    let made = vec![ManaType::Black, ManaType::Colorless];
    assert_eq!(tapped(&w, mixed, 0), (made, 0));
    assert_eq!(tapped(&w, land, 0), (vec![ManaType::Colorless; 2], 0));
}

/// REQ-ING-008. Rules about the output of a land that play can't read.
#[test]
fn req_ing_008_malformed_chosen_outputs() {
    let fault = |v: Value| {
        let rule: RuleModification = serde_json::from_value(v).unwrap();
        super::payments::land_output::output_law_fault(&rule)
    };
    assert_eq!(fault(output_rule(json!({"mana":"CHOSEN"}))), None);
    // Without `sameAmount` it is one mana, and the rule says how much there has to be.
    let loose = |more: Value| {
        let mut rule = output_rule(more);
        rule.as_object_mut().unwrap().remove("sameAmount");
        fault(rule)
    };
    assert_eq!(loose(json!({"mana":"CHOSEN","atLeast":2})), None);
    assert!(loose(json!({"mana":"CHOSEN"})).is_some());
    assert!(loose(json!({"mana":"CHOSEN","atLeast":0})).is_some());
    assert!(fault(output_rule(json!({"mana":"ANY"}))).is_some());
    assert!(fault(output_rule(json!({"mana":"{B}","onlyColored":false}))).is_some());
}

/// REQ-DSL-014. CR 101.2, 305.1. Only the lands that a prohibition describes can't be played.
#[test]
fn req_dsl_014_some_lands_cannot_be_played() {
    let (mut w, source) = main_phase();
    let [plain, island] = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Hand, "Land"));
    face(&mut w, island).subtypes = vec!["Island".into()];
    let ban = |objects: Value| {
        rule(
            json!({"type":"RULE","kind":"PROHIBITION","action":"PLAY_LAND",
            "players":{"players":"ALL_PLAYERS"},"objects":objects}),
        )
    };
    let islands =
        |zone: &str| json!({"zones":[zone],"pred":"HAS_SUBTYPE","value":{"name":"Island"}});
    set(&mut w, source, ban(islands("HAND")));
    let playable = |w: &World| {
        [plain, island].map(|object| {
            let act = ChoiceResponse::PlayLand {
                object,
                face_index: 0,
            };
            w.priority_actions(P1).contains(&act)
        })
    };
    assert_eq!(playable(&w), [true, false]);
    set(&mut w, source, json!([]));
    assert_eq!(playable(&w), [true, true]);
    assert!(!refused("Creature", ban(islands("HAND"))));
    assert!(refused("Creature", ban(islands("BATTLEFIELD"))));
    assert_eq!(life(&w, P1), 20);
}

/// REQ-DSL-015. CR 608.2h, 707.2. A token copies a creature that has died since a trigger named it.
#[test]
fn req_dsl_015_token_copy_of_a_departed_creature() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    face(&mut w, other).name = "test.other".into();
    live(&mut w);
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(other)]);
    let gone = json!({"ref":"BOUND","var":"$it"});
    run_as(&mut w, &ctx, json!({"op":"DESTROY","objects":gone.clone()}));
    let before = w.zones.contents(ZoneId::Battlefield).len();
    run_as(
        &mut w,
        &ctx,
        json!({"op":"CREATE_COPY_TOKEN","of":gone,"count":{"LITERAL":1}}),
    );
    let there = w.zones.contents(ZoneId::Battlefield);
    assert_eq!(there.len(), before + 1);
    assert!(there.iter().any(|&id| {
        let view = InterpEnv::object(&w, id).unwrap();
        view.is_token && view.characteristics.names.contains("test.other")
    }));
}

/// REQ-DSL-014. CR 603.2d. The causes of a TRIGGER_RULE are objects, not who causes an action.
#[test]
fn req_dsl_014_trigger_rule_with_causes_loads() {
    let suppress = rule(
        json!({"type":"RULE","kind":"TRIGGER_RULE","action":"SUPPRESS",
        "kinds":["ENTERS"],"causes":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}),
    );
    assert!(!refused("Creature", suppress));
}
