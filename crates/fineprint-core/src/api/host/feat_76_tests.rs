// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Cards that a rule keeps apart for each player, an X that opponents' graveyards fix, colorless
//! sources of damage, spells of this turn, copies of cards by name, choices during a cast, rules
//! for the next spell, and abilities that a spell on the stack gives (REQ-DSL-015). Synthetic cards
//! only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::actions::ActionHost;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState};
use crate::choice::{ChoiceResponse, ChoiceSession, Status};
use crate::interp::{EvalContext, InterpEnv, eval_value};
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

fn value(w: &World, source: ObjectId, v: Value) -> i64 {
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    eval_value(w, &super::environment::context(P1, source), &v).unwrap()
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

/// The words that `q` offers.
fn words(q: &crate::choice::PendingChoiceRequest) -> Vec<String> {
    match &q.payload {
        crate::choice::ChoicePayload::ChooseOptionOrValue {
            allowed: crate::choice::AllowedValues::Texts(words),
            ..
        } => words.clone(),
        _ => vec![],
    }
}

fn step(
    source: ObjectId,
    v: Value,
) -> impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    let step = op(v);
    move |w, c| w.instruction(c, &super::environment::context(P1, source), &step)
}

fn cost(w: &mut World, id: ObjectId, cost: &str) {
    face(w, id).mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse(cost).unwrap());
    live(w);
}

fn permanents(w: &World) -> usize {
    w.permanents.ids().len()
}

fn on_stack(rule: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.cast","functionsIn":["STACK"],"effects":[rule]}])
}

fn when(event: Value, effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.when","functionsIn":["BATTLEFIELD"],
        "trigger":{"mode":"EVENT","event":event},"effect":[effect]}])
}

fn gain(n: i64) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":n}})
}

const EACH: &str = "kept.$permitted";

fn kept_by_each(action: &str, kind: &str) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.kept","linkIds":[EACH],"effects":[
        {"type":"RULE","kind":kind,"action":action,"zone":"EXILE",
         "players":{"players":"ALL_PLAYERS"},"faceDown":true,
         "objects":{"ref":"LINKED","linkId":EACH}}]}])
}

/// REQ-CAST-001. CR 607.2a, 601.3. Each player casts only the cards that this player exiled.
#[test]
fn req_cast_001_cards_that_each_player_exiled() {
    for (action, kind) in [
        ("CAST", "CAST_PERMISSION"),
        ("PLAY_LAND", "PLAY_PERMISSION"),
    ] {
        assert!(!refused("Enchantment", kept_by_each(action, kind)));
    }
    let (mut w, source) = main_phase();
    let [mine, theirs] = [P1, P2].map(|p| {
        let id = put(&mut w, p, ZoneKind::Exile, "Creature");
        cost(&mut w, id, "{0}");
        id
    });
    set(&mut w, source, kept_by_each("CAST", "CAST_PERMISSION"));
    let offered = |w: &World| -> Vec<bool> {
        let found = w.cast_candidates(P1);
        [mine, theirs]
            .iter()
            .map(|id| found.iter().any(|c| c.object == *id))
            .collect()
    };
    assert_eq!(offered(&w), [false, false]);
    let keep = json!({"op":"FOR_EACH","iterator":{"players":"ALL_PLAYERS"},"bind":"$permitted",
        "body":[{"op":"REMEMBER","into":"LINKED","key":EACH,"objects":{"zones":["EXILE"],
            "pred":"OWNED_BY","player":{"ref":"BOUND","var":"$permitted"}}}]});
    run(&mut w, source, keep);
    live(&mut w);
    assert_eq!(offered(&w), [true, false]);
}

/// REQ-CAST-001. CR 107.3, 601.2b. The cards in the graveyard of an opponent fix X.
#[test]
fn req_cast_001_a_graveyard_fixes_x() {
    let law = on_stack(
        json!({"type":"RULE","kind":"PROHIBITION","action":"CAST","objects":{"ref":"SELF"},
        "xOfOpponent":{"COUNT":{"zones":["GRAVEYARD"],"op":"AND","conditions":[
            {"pred":"IS_CREATURE"},
            {"pred":"OWNED_BY","player":{"ref":"BOUND","var":"$opponent"}}]}}}),
    );
    assert!(!refused("Sorcery", law.clone()));
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{X}{R}");
    set(&mut w, card, law);
    for _ in 0..2 {
        put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    }
    put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let request = CastRequest {
        caster: P1,
        object: card,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    assert_eq!(w.cost_spec(&request, &[]).x_range, Some((2, 2)));
    assert_eq!(w.x_values(&request), [2]);
}

/// REQ-EVENT-001. CR 609.7, 702.16e. A red permanent is a colorless source of damage.
#[test]
fn req_event_001_colorless_sources_of_damage() {
    let red = json!({"pred":"HAS_COLOR","value":{"name":"red"}});
    let law = rule(
        json!({"type":"RULE","kind":"ZONE_RULE","action":"COLORLESS_SOURCES",
        "objects":{"zones":["BATTLEFIELD","STACK"],"pred":"HAS_COLOR","value":{"name":"red"}}}),
    );
    assert!(!refused("Enchantment", law.clone()));
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    cost(&mut w, source, "{R}");
    let shielded = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    set(
        &mut w,
        shielded,
        json!([{"kind":"KEYWORD","abilityId":"test.shield","keyword":"PROTECTION",
            "params":{"from":[red.clone()]}}]),
    );
    let hit = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"amount":{"LITERAL":1},
        "recipients":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}]}});
    let dealt = |w: &World, by: Value| value(w, source, json!({"HISTORY":{"DAMAGE_THIS_TURN":by}}));
    run(&mut w, source, hit.clone());
    assert_eq!(dealt(&w, json!({})), 0, "protection from red");
    let flame = put(&mut w, P2, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, flame, law);
    run(&mut w, source, hit);
    assert_eq!(dealt(&w, json!({})), 1);
    assert_eq!(dealt(&w, json!({"source":red})), 0);
    assert_eq!(dealt(&w, json!({"source":{"pred":"IS_COLORLESS"}})), 1);
}

/// REQ-DSL-010. CR 608.2i. A player who cast a sorcery is found with one of those spells.
#[test]
fn req_dsl_010_a_spell_cast_this_turn() {
    let find = native(
        "native.choice.cast_spell",
        json!({"matches":{"pred":"HAS_CARD_TYPE","value":{"name":"Sorcery"}},
            "caster":"$p","var":"$s","body":[
            {"op":"GAIN_LIFE","player":{"ref":"BOUND","var":"$p"},"amount":{"LITERAL":3}}]}),
    );
    assert!(!refused(
        "Sorcery",
        json!([{"kind":"SPELL","abilityId":"a","effect":[find.clone()]}])
    ));
    let (mut w, source) = main_phase();
    let before = life(&w, P2);
    run(&mut w, source, find.clone());
    assert_eq!(life(&w, P2), before, "nobody cast one");
    for card_type in ["Sorcery", "Sorcery", "Instant"] {
        let spell = put(&mut w, P2, ZoneKind::Stack, card_type);
        let view = InterpEnv::object(&w, spell).unwrap();
        w.play.cast.push((P2, view));
    }
    let mut offered = 0;
    let w = answered(&w, step(source, find), |q| {
        offered = offered.max(words(q).len());
        None
    });
    assert_eq!(offered, 2);
    assert_eq!(life(&w, P2), before + 3);
}

/// REQ-DSL-010. CR 707.12, 201.4. A card is copied by its name, each name once.
#[test]
fn req_dsl_010_copies_of_named_cards() {
    let (mut w, source) = main_phase();
    for name in ["test.one", "test.two"] {
        let mut def = defs().remove(0);
        def.card_def_id = name.into();
        def.faces[0].name = name.into();
        Arc::make_mut(&mut w.catalog).insert(name.into(), def);
    }
    let copy = native(
        "native.copy.cast_copy_of_card",
        json!({"optional":true,"namedCards":["test.one","test.two"]}),
    );
    w.play.hooks.current = Some(super::environment::context(P1, source));
    let mut offers = vec![];
    for _ in 0..3 {
        w = answered(&w, step(source, copy.clone()), |q| {
            offers.extend(Some(words(q)).filter(|names| !names.is_empty()));
            None
        });
    }
    assert_eq!(offers, [vec!["test.one", "test.two"], vec!["test.two"]]);
    let taps = |ids: Value| {
        json!([{"kind":"ACTIVATED","abilityId":"a","cost":[{"cost":"TAP_SOURCE"}],"effect":[
            native("native.copy.cast_copy_of_card", json!({"optional":true,"namedCards":ids}))]}])
    };
    assert!(refused("Creature", taps(json!(["test.unknown"]))));
    assert!(refused("Creature", taps(json!([]))));
}

/// REQ-CAST-001. CR 601.2b. A creature type, or an option of an opponent, is chosen for a spell.
#[test]
fn req_cast_001_choices_as_a_spell_is_cast() {
    use crate::memory::ChoiceValue as Stored;
    let kind = json!({"type":"RULE","kind":"ZONE_RULE","action":"CHOOSE_AT_CAST",
        "choose":"CREATURE_TYPE"});
    let option = json!({"type":"RULE","kind":"ZONE_RULE","action":"CHOOSE_AT_CAST",
        "choose":"OPPONENT_OPTION","key":"cast.fact.option","options":2});
    let (mut w, _) = main_phase();
    for law in [&kind, &option] {
        assert!(!refused("Creature", on_stack(law.clone())));
        assert!(refused("Creature", rule(law.clone())), "not on the stack");
    }
    let spell = put(&mut w, P1, ZoneKind::Stack, "Creature");
    set(&mut w, spell, on_stack(kind));
    w.make_cast_choices(&mut ChoiceContext::auto_default(), P1, spell)
        .unwrap();
    let memory = w.memories.get(spell).unwrap();
    assert!(
        memory
            .choice("chosenType")
            .is_some_and(|t| t.word().is_some())
    );
    set(&mut w, spell, on_stack(option));
    w.make_cast_choices(&mut ChoiceContext::auto_default(), P1, spell)
        .unwrap();
    let memory = w.memories.get(spell).unwrap();
    assert_eq!(memory.choice("chosenPlayer"), Some(&Stored::Player(P2)));
    assert_eq!(memory.choice("cast.fact.option"), Some(&Stored::Number(1)));
}

/// REQ-LAYER-003. CR 113.6b. A spell gives creatures an ability while it is on the stack.
#[test]
fn req_layer_003_a_spell_gives_abilities() {
    let grant = on_stack(json!({"type":"CHAR","layer":"6",
        "affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
        "modification":{"op":"ADD_ABILITY","ability":{"kind":"ACTIVATED","abilityId":"test.given",
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[gain(1)]}}}));
    assert!(!refused("Instant", grant.clone()));
    let (mut w, _) = main_phase();
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let has = |w: &World| {
        let view = InterpEnv::object(w, bear).unwrap();
        !view.characteristics.abilities.is_empty()
    };
    assert!(!has(&w));
    let spell = put(&mut w, P1, ZoneKind::Stack, "Instant");
    set(&mut w, spell, grant);
    assert!(has(&w));
    face(&mut w, spell).abilities = vec![];
    live(&mut w);
    assert!(!has(&w));
}

/// REQ-EVENT-002. CR 111.2, 614.1. Creature tokens are exiled instead of entering.
#[test]
fn req_event_002_tokens_that_would_enter_are_exiled() {
    let (mut w, source) = main_phase();
    let exiles = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"ENTER_TO_EXILE",
            "objects":{"pred":"IS_CREATURE"}}]});
    assert!(!refused(
        "Instant",
        json!([{"kind":"SPELL","abilityId":"a","effect":[exiles.clone()]}])
    ));
    run(&mut w, source, exiles);
    let before = permanents(&w);
    let make = |inline: Value| json!({"op":"CREATE_TOKEN","count":{"LITERAL":1},"inline":inline});
    run(
        &mut w,
        source,
        make(json!({"cardTypes":["Creature"],"power":1,"toughness":1})),
    );
    assert_eq!(permanents(&w), before);
    run(&mut w, source, make(json!({"cardTypes":["Artifact"]})));
    assert_eq!(permanents(&w), before + 1);
}

/// REQ-EVENT-002. CR 614.1a. Tokens become copies of a creature that their controller picks.
#[test]
fn req_event_002_tokens_become_copies_of_a_choice() {
    let (mut w, source) = main_phase();
    let host = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    face(&mut w, host).name = "test.host".into();
    let copies = |count: i64| {
        json!([{"kind":"REPLACEMENT","abilityId":"test.copies","optional":true,
        "match":{"event":"TOKEN_CREATED","affected":me(),
            "filters":{"replaceToken":true,"firstThisTurn":true}},
        "replaceWith":[{"op":"INSTEAD","instructions":[{"op":"CREATE_COPY_TOKEN",
            "of":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
                {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}]},
            "count":{"LITERAL":count}}]}]}])
    };
    assert!(!refused("Creature", copies(1)));
    assert!(refused("Creature", copies(2)));
    set(&mut w, source, copies(1));
    let make = json!({"op":"CREATE_TOKEN","count":{"LITERAL":2},
        "inline":{"cardTypes":["Creature"],"power":1,"toughness":1}});
    let w = answered(&w, step(source, make), |q| {
        (q.default_on_timeout == ChoiceResponse::No).then_some(ChoiceResponse::Yes)
    });
    let named = w.permanents.ids().into_iter().filter(|id| {
        let view = InterpEnv::object(&w, *id).unwrap();
        view.characteristics.names.contains("test.host")
    });
    assert_eq!(named.count(), 3);
}

/// REQ-DSL-015. CR 603.2. The new members of rules, events and keywords are read.
#[test]
fn req_dsl_015_shapes_of_list_six() {
    let entered = json!({"kind":"ENTERS","batch":"ONE_OR_MORE","subject":{"pred":"IS_CREATURE"},
        "filters":{"enteredOrCastFrom":"GRAVEYARD"}});
    assert!(!refused("Creature", when(entered, gain(1))));
    let lost = json!({"kind":"LIFE_LOST","subject":me(),
        "filters":{"causeController":{"pred":"SAME_AS","ref":"CONTROLLER"}}});
    assert!(!refused("Creature", when(lost, gain(1))));
    let shown = rule(
        json!({"type":"RULE","kind":"ZONE_RULE","action":"REVEAL_FIRST_DRAW",
        "players":me(),"may":true}),
    );
    assert!(!refused("Creature", shown));
    let less = native(
        "native.copy.cast_copy_of_card",
        json!({"objects":{"ref":"BOUND","var":"$card"},"optional":true,"less":2}),
    );
    let drawn = json!({"kind":"DRAWN","subject":me(),"bind":{"object":"$card"}});
    assert!(!refused("Creature", when(drawn, less)));
    let counters = json!({"op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[{"type":"RULE","kind":"ZONE_RULE",
            "action":"ENTER_WITH_COUNTERS","objects":{"pred":"IS_CREATURE"},
            "counterKind":"+1/+1","count":1,"nextCast":true}]});
    assert!(!refused(
        "Instant",
        json!([{"kind":"SPELL","abilityId":"a","effect":[counters]}])
    ));
    let casualty = json!([{"kind":"KEYWORD","abilityId":"a","keyword":"CASUALTY",
        "params":{"n":"X","except":{"removeSupertypes":["Legendary"]}}}]);
    assert!(!refused("Sorcery", casualty));
    let top = |kind: &str, action: &str, objects: Value| {
        json!({"type":"RULE","kind":kind,"action":action,"zone":"LIBRARY","players":me(),
            "oncePerTurn":"EACH","objects":objects,
            "then":[{"op":"REFLEXIVE_TRIGGER","ifActionTaken":[{"op":"REMEMBER",
                "key":"clause.happened","into":"MEMORY","value":{"LITERAL":1}}],"effect":[gain(1)]}]})
    };
    let shared = json!([{"kind":"STATIC","abilityId":"test.top","effects":[
        top("PLAY_PERMISSION", "PLAY_LAND", json!({"zones":["LIBRARY"],"pred":"IS_LAND"})),
        top("CAST_PERMISSION", "CAST", json!({"zones":["STACK"],"pred":"IS_CREATURE"}))]}]);
    assert!(!refused("Creature", shared));
}

/// REQ-ING-008. Shapes that play can't follow are refused.
#[test]
fn req_ing_008_malformed_shapes_of_list_six() {
    let zone_rule = |action: &str, more: Value| {
        let mut law = json!({"type":"RULE","kind":"ZONE_RULE","action":action});
        for (key, value) in more.as_object().unwrap() {
            law[key] = value.clone();
        }
        law
    };
    let hand = json!({"zones":["HAND"],"pred":"IS_CREATURE"});
    let mut elsewhere = kept_by_each("CAST", "CAST_PERMISSION");
    elsewhere[0]["effects"][0]["zone"] = json!("GRAVEYARD");
    let x = json!({"type":"RULE","kind":"PROHIBITION","action":"CAST","objects":{"ref":"SELF"},
        "xOfOpponent":{"LITERAL":2}});
    let entered = json!({"kind":"ENTERS","subject":{"pred":"IS_CREATURE"},
        "filters":{"enteredOrCastFrom":true}});
    let lost = json!({"kind":"LIFE_GAINED","subject":me(),
        "filters":{"causeController":{"pred":"SAME_AS","ref":"CONTROLLER"}}});
    for bad in [
        elsewhere,
        on_stack(x),
        rule(zone_rule("COLORLESS_SOURCES", json!({"objects":hand}))),
        rule(zone_rule("COLORLESS_SOURCES", json!({}))),
        rule(zone_rule(
            "REVEAL_FIRST_DRAW",
            json!({"players":me(),"may":false}),
        )),
        on_stack(zone_rule("CHOOSE_AT_CAST", json!({"choose":"COLOR"}))),
        on_stack(zone_rule(
            "CHOOSE_AT_CAST",
            json!({"choose":"OPPONENT_OPTION","key":"cast.fact.a","options":1}),
        )),
        when(entered, gain(1)),
        when(lost, gain(1)),
        json!([{"kind":"KEYWORD","abilityId":"a","keyword":"CASUALTY","params":{"n":"Y"}}]),
    ] {
        assert!(refused("Creature", bad.clone()), "{bad}");
    }
}
