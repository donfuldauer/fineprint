// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Doors of Rooms, a drawn game, life floors, joined spending tags, given new targets, and other
//! single additions to the rules and instructions (REQ-DSL-015).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoiceResponse, ChoiceSession, ChoiceValue, Status};
use crate::combat::AttackState;
use crate::interp::{EvalContext, Referent};
use crate::permanent::AttackTarget;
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

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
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

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn memory(key: &str) -> Value {
    json!({"MEMORY":key})
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

/// REQ-DSL-015. CR 702.167a. Craft with a least number of materials instead of a fixed one.
#[test]
fn req_dsl_015_craft_with_at_least_a_number() {
    let craft = |params: Value| {
        json!([{"kind":"KEYWORD","abilityId":"@","keyword":"CRAFT",
        "params":params}])
    };
    let paid = json!({"cost":"PAY_MANA","mana":"{4}{R}"});
    let one = json!([{"pred":"IS_CREATURE"}]);
    assert!(!refused(
        "Artifact",
        craft(json!({"cost":paid,"materials":one,"atLeast":1}))
    ));
    let two = json!([{"pred":"IS_CREATURE"},{"pred":"IS_CREATURE"}]);
    for bad in [
        json!({"cost":paid,"materials":one,"atLeast":0}),
        json!({"cost":paid,"materials":two,"atLeast":1}),
        json!({"cost":{"cost":"PAY_MANA","mana":"{X}"},"materials":one,"atLeast":1}),
    ] {
        assert!(refused("Artifact", craft(bad)));
    }
}

/// REQ-DSL-010. CR 510.1a. A creature with a negative power assigns damage as if it were positive.
#[test]
fn req_dsl_010_negative_power_assigned_as_positive() {
    let positive = |on: bool| {
        let (mut w, source) = main_phase();
        face(&mut w, source).power = Some(ValueExpressionAST::Literal(-3));
        let law = rule(json!({"type":"RULE","kind":"DAMAGE_ASSIGNMENT",
            "assignment":"AS_POSITIVE","objects":{"ref":"SELF"}}));
        assert!(!refused("Creature", law.clone()));
        set(&mut w, source, if on { law } else { json!([]) });
        w.begin_phase(Phase::Combat).unwrap();
        AttackState::set_attacking(&mut w, source, AttackTarget::Player(P2));
        let w = answered(
            &w,
            |w, c| w.combat_step(Step::CombatDamage, P1, c),
            |_| None,
        );
        life(&w, P2)
    };
    assert_eq!((positive(false), positive(true)), (20, 17));
}

/// REQ-DSL-015. CR 614.1a. Damage leaves a certain life total, but never raises a lower one.
#[test]
fn req_dsl_015_damage_leaves_a_floor() {
    let law = rule(
        json!({"type":"RULE","kind":"LIFE_RULE","action":"DAMAGE_LEAVES_ONE",
        "floor":7,"players":{"players":"ALL_PLAYERS"}}),
    );
    assert!(!refused("Enchantment", law.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, law);
    let hit = |n: i64| {
        json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
        "recipients":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":n}})
    };
    run(&mut w, source, hit(18));
    assert_eq!(life(&w, P2), 7);
    run(
        &mut w,
        source,
        json!({"op":"LOSE_LIFE","player":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":2}}),
    );
    run(&mut w, source, hit(1));
    assert_eq!(life(&w, P2), 4);
}

/// REQ-ING-008. Members of the new rules that can't be read are refused at load.
#[test]
fn req_ing_008_shapes_that_cannot_be_read() {
    let all = json!({"players":"ALL_PLAYERS"});
    for good in [
        json!({"type":"RULE","kind":"PROHIBITION","action":"ACTIVATE","players":all,
            "exceptManaAbilities":true,"exceptKeyword":"LOYALTY"}),
        json!({"type":"RULE","kind":"TIMING_PERMISSION","action":"BOAST_TWICE","objects":creatures()}),
        json!({"type":"RULE","kind":"ZONE_RULE","action":"DECK_LIMIT","max":9}),
        json!({"type":"RULE","kind":"ZONE_RULE","action":"DECK_LIMIT","max":"ANY"}),
    ] {
        assert!(!refused("Enchantment", rule(good.clone())), "{good}");
    }
    for bad in [
        json!({"type":"RULE","kind":"PROHIBITION","action":"ACTIVATE","players":all,
            "exceptKeyword":7}),
        json!({"type":"RULE","kind":"PROHIBITION","action":"CAST","players":all,
            "exceptKeyword":"LOYALTY"}),
        json!({"type":"RULE","kind":"TIMING_PERMISSION","action":"BOAST_TWICE"}),
        json!({"type":"RULE","kind":"ZONE_RULE","action":"DECK_LIMIT","max":0}),
        json!({"type":"RULE","kind":"ZONE_RULE","action":"LOOK_AT_FACE_DOWN","players":all}),
        json!({"type":"RULE","kind":"LIFE_RULE","action":"DAMAGE_LEAVES_ONE","floor":0,
            "players":all}),
        json!({"type":"RULE","kind":"DAMAGE_ASSIGNMENT","assignment":"AS_NEGATIVE",
            "objects":creatures()}),
    ] {
        assert!(refused("Enchantment", rule(bad.clone())), "{bad}");
    }
    unreadable(json!({"op":"CHANGE_TARGETS","objects":it(),"to":7}));
    unreadable(json!({"op":"PHASE_OUT","objects":it(),"until":"SOURCE_UNTAPS"}));
}

/// REQ-DSL-010. CR 701.60a. A creature that can't become suspected doesn't.
#[test]
fn req_dsl_010_creatures_that_cannot_be_suspected() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let suspect = json!({"op":"SET_DESIGNATION","kind":"Suspected","value":true,"to":it()});
    let known = |w: &World| {
        w.permanents
            .get(other)
            .unwrap()
            .designation("Suspected")
            .is_some()
    };
    let ctx = named(other)(source);
    let mut plain = w.clone();
    run_as(&mut plain, &ctx, suspect.clone());
    assert!(known(&plain));
    let law = rule(
        json!({"type":"RULE","kind":"PROHIBITION","action":"SUSPECT",
        "objects":creatures()}),
    );
    assert!(!refused("Enchantment", law.clone()));
    set(&mut w, source, law);
    run_as(&mut w, &ctx, suspect);
    assert!(!known(&w));
}

/// REQ-API-002. CR 104.1. An effect makes the game a draw.
#[test]
fn req_api_002_an_effect_draws_the_game() {
    let (mut w, source) = main_phase();
    run(
        &mut w,
        source,
        native("native.game.result", json!({"outcome":"DRAW"})),
    );
    let over = w.game_over.unwrap();
    assert!(over.winners.is_empty() && over.losers.is_empty());
    assert_eq!(over.reason, GameOverReason::Draw);
}

/// REQ-DSL-010. CR 709.5f, 709.5g. A door of a Room is unlocked, or locked again.
#[test]
fn req_dsl_010_doors_that_effects_turn() {
    use fineprint_dsl::card::{FaceKind, LayoutBehavior};
    let (mut w, source) = main_phase();
    let room = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    let card = w.zones.object(room).unwrap().card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
    def.layout = LayoutBehavior::Room;
    def.faces.push(def.faces[0].clone());
    for (i, half) in [FaceKind::LeftHalf, FaceKind::RightHalf]
        .into_iter()
        .enumerate()
    {
        def.faces[i].face_kind = half;
        def.faces[i].name = format!("door{i}");
        def.faces[i].subtypes = vec!["Room".into()];
    }
    live(&mut w);
    let turn = |w: &World, action: &str, word: &'static str| {
        let step = op(native(
            "native.action.door",
            json!({"objects":it(),"action":action}),
        ));
        let ctx = named(room)(source);
        answered(
            w,
            move |w, c| w.instruction(c, &ctx, &step),
            move |q| {
                assert!(format!("{:?}", q.payload).contains(word));
                Some(ChoiceResponse::SubmitChoiceValue {
                    value: ChoiceValue::Text(word.into()),
                })
            },
        )
    };
    let open = |w: &World| {
        ["UNLOCK_LEFT", "UNLOCK_RIGHT"]
            .map(|d| w.permanents.get(room).unwrap().designation(d).is_some())
    };
    assert_eq!(open(&w), [false, false]);
    let one = turn(&w, "UNLOCK", "UNLOCK_RIGHT");
    assert_eq!(open(&one), [false, true]);
    // Only one locked door is left, so there is nothing to choose.
    let both = turn(&one, "UNLOCK", "-");
    assert_eq!(open(&both), [true, true]);
    assert_eq!(open(&turn(&both, "UNLOCK", "-")), [true, true]);
    let shut = turn(&both, "LOCK_OR_UNLOCK", "LOCK_LEFT");
    assert_eq!(open(&shut), [false, true]);
}

/// REQ-CAST-001. CR 106.6. Mana for spells that have several qualities together.
#[test]
fn req_cast_001_joined_spending_tags() {
    let (mut w, _) = main_phase();
    let [plain, able, other] =
        ["Creature", "Creature", "Sorcery"].map(|t| put(&mut w, P1, ZoneKind::Hand, t));
    for id in [plain, able, other] {
        face(&mut w, id).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{3}{G}").ok();
    }
    set(
        &mut w,
        able,
        json!([{"kind":"KEYWORD","abilityId":"test.k","keyword":"FLYING"}]),
    );
    let only = |tag: &str| {
        let Instruction::NativeEffect(call) = op(native(
            "native.mana.add",
            json!({"mana":"{G}","spendOnly":tag}),
        )) else {
            panic!("a call");
        };
        World::mana_restriction(&call, false)
    };
    for (tag, allowed) in [
        ("spell:creature+spell:no-abilities", [true, false, false]),
        ("spell:creature+spell:mv-ge:4", [true, true, false]),
        ("spell:creature+spell:mv-ge:5", [false; 3]),
        ("spell:colors:1+spell:color:green", [true; 3]),
        ("spell:colors:1+spell:color:red", [false; 3]),
    ] {
        let law = only(tag).unwrap().unwrap();
        let found = [plain, able, other].map(|id| law.allows(&PayState::purpose(&w, P1, id)));
        assert_eq!(found, allowed, "{tag}");
    }
    for tag in [
        "spell:creature+",
        "spell:creature+spell:creature",
        "spell:creature+spell:nothing",
    ] {
        assert!(only(tag).is_err(), "{tag}");
    }
}

/// REQ-DSL-004. CR 508.1. The size of the starting deck, and the opponents attacked now.
#[test]
fn req_dsl_004_starting_deck_and_attacked_opponents() {
    let (mut w, source) = main_phase();
    let heal = |w: &World, key: &str| {
        let mut w = w.clone();
        run(&mut w, source, gain(memory(key)));
        life(&w, P1) - 20
    };
    let size = heal(&w, "controller.startingDeckSize");
    assert!(size > 0);
    put(&mut w, P1, ZoneKind::Library, "Creature");
    assert_eq!(heal(&w, "controller.startingDeckSize"), size + 1);
    assert_eq!(heal(&w, "controller.attackingOpponents"), 0);
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    w.begin_phase(Phase::Combat).unwrap();
    for id in [source, other] {
        AttackState::set_attacking(&mut w, id, AttackTarget::Player(P2));
    }
    assert_eq!(heal(&w, "controller.attackingOpponents"), 1);
}

/// REQ-DSL-010. CR 702.26, 611.2b. Phased out for as long as the source remains tapped.
#[test]
fn req_dsl_010_phased_out_until_the_source_untaps() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let step = json!({"op":"PHASE_OUT","objects":it(),"until":"SOURCE_LEAVES_OR_UNTAPS"});
    round_trip(&step);
    let turn = |tapped: bool| {
        json!({"op":"TAP_OR_UNTAP","objects":{"ref":"SELF"},
        "action":if tapped {"TAP"} else {"UNTAP"}})
    };
    run(&mut w, source, turn(true));
    run_as(&mut w, &named(other)(source), step);
    let out = |w: &World| w.permanents.get(other).unwrap().status().phased_out;
    assert!(out(&w));
    w.phasing_step(P2).unwrap();
    assert!(out(&w));
    run(&mut w, source, turn(false));
    assert!(!out(&w));
}

/// REQ-CORE-004. CR 708.5. Face-down creatures that a player may look at, and nobody else.
#[test]
fn req_core_004_looking_at_face_down_permanents() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Library, "Creature");
    let mut request = MoveRequest::new(ZoneKind::Battlefield);
    request.face_down = true;
    let hidden = w.zones.move_object(&mut w.ids, other, request).unwrap().new;
    w.permanents.enter(hidden, P2, 0).unwrap();
    w.game
        .stamp_object(hidden, crate::layers::StampReason::EntersZone)
        .unwrap();
    live(&mut w);
    let knows = |w: &World| w.play.knowledge.can_identify(&w.zones, P1, hidden) == Ok(true);
    assert!(!knows(&w));
    let law = rule(
        json!({"type":"RULE","kind":"ZONE_RULE","action":"LOOK_AT_FACE_DOWN",
        "players":me(),"objects":creatures()}),
    );
    assert!(!refused("Enchantment", law.clone()));
    set(&mut w, source, law);
    assert!(knows(&w));
}

/// REQ-DSL-003. CR 400.7. Creatures that entered since the last turn of a player ended.
#[test]
fn req_dsl_003_entered_since_your_last_turn() {
    let (mut w, source) = main_phase();
    let new = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"ENTERED_SINCE_YOUR_LAST_TURN"}]});
    let count = |w: &World| {
        let mut w = w.clone();
        run(&mut w, source, gain(json!({"COUNT":new})));
        life(&w, P1) - 20
    };
    let before = count(&w);
    put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    assert_eq!(count(&w), before + 1);
    let filter = json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR",
        "layer":"7c","affected":new,"modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]}]);
    assert!(refused("Enchantment", filter));
}

/// REQ-EVENT-001. CR 119.9. The event of a life gain knows the spell that caused it.
#[test]
fn req_event_001_life_gained_by_a_cause() {
    let watch = |cause: Value| {
        json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT",
            "event":{"kind":"LIFE_GAINED","subject":me(),"filters":{"cause":cause}}},
            "effect":[{"op":"DRAW","player":me(),"count":{"LITERAL":1}}]}])
    };
    assert!(!refused(
        "Enchantment",
        watch(json!({"pred":"HAS_CARD_TYPE","value":{"name":"Sorcery"}}))
    ));
    // A gain that no spell or ability on the stack caused has no cause.
    let (mut w, source) = main_phase();
    set(&mut w, source, watch(json!({"pred":"IS_CREATURE"})));
    let before = w.play.waiting.len();
    run(&mut w, source, gain(json!({"LITERAL":1})));
    assert_eq!(w.play.waiting.len(), before);
}

/// REQ-CAST-003. CR 115.7a. An effect names the new target of a spell; its canonical form is kept.
#[test]
fn req_cast_003_a_given_new_target() {
    let step = json!({"op":"CHANGE_TARGETS","objects":{"ref":"TARGET","slot":0},
        "to":{"ref":"SELF"}});
    round_trip(&step);
    let card = |step: Value| {
        json!([{"kind":"TRIGGERED","abilityId":"test.enter","trigger":{"mode":"EVENT","event":
            {"kind":"ZONE_CHANGE","subject":{"ref":"SELF"},"filters":{"to":"BATTLEFIELD"}}},
            "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"]},
                "stackKind":"SPELL","stackTargets":{"count":1}}],"effect":[step]}])
    };
    assert!(!refused("Creature", card(step.clone())));
    let mut both = step;
    both["newTarget"] = json!({"pred":"IS_CREATURE"});
    assert!(refused("Creature", card(both)));
}

/// REQ-FMT-001. CR 100.2a, 113.6n. A card's own rule raises the number of its copies in a deck.
#[test]
fn req_fmt_001_a_card_sets_its_own_limit() {
    use crate::format::{
        BanList, BanListRef, BanListSource, CardCatalog, CardFacts, DeckEntry, DeckIssueCode,
        DeckSubmission, FormatConfig, validate_deck,
    };
    struct Own(CardDefinitionDSL);
    impl CardCatalog for Own {
        fn definition(&self, _: &str) -> Option<&CardDefinitionDSL> {
            Some(&self.0)
        }
        fn card_facts(&self, _: &str) -> Option<CardFacts> {
            Some(CardFacts {
                support_status: fineprint_dsl::card::SupportStatus::Verified,
                digital_only: false,
                is_basic_land: false,
            })
        }
    }
    struct NoLists;
    impl BanListSource for NoLists {
        fn ban_list(&self, _: &BanListRef) -> Option<&BanList> {
            None
        }
    }
    let many = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: vec![DeckEntry {
            card_def_id: "test.card_a".into(),
            count: 9,
        }],
        sideboard: Vec::new(),
    };
    let format: FormatConfig = crate::format::preset("open-duel").unwrap();
    for (law, valid) in [
        (json!({"action":"DECK_LIMIT","max":9}), true),
        (json!({"action":"DECK_LIMIT","max":8}), false),
        (json!({"action":"DECK_LIMIT","max":"ANY"}), true),
    ] {
        let mut rule = law;
        rule["type"] = "RULE".into();
        rule["kind"] = "ZONE_RULE".into();
        let mut def = defs().remove(0);
        def.faces[0].abilities = serde_json::from_value(json!([
            {"kind":"STATIC","abilityId":"test.limit","effects":[rule]}
        ]))
        .unwrap();
        let r = validate_deck(&many, &format, &Own(def), &NoLists);
        let over = r
            .errors
            .iter()
            .any(|e| e.code == DeckIssueCode::TooManyCopies);
        assert_eq!(!over, valid);
    }
}
