// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What is chosen as a permanent enters, transforms or becomes attached, and what reads it
//! (REQ-DSL-008, REQ-CORE-007). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceResponse, ChoiceSession, ChoiceType, Status};
use crate::interp::{EvalContext, InterpEnv, Referent};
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

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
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

fn choose(kind: &str, store: &str, more: Value) -> Value {
    let mut choice = json!({"chooser":me(),"kind":kind});
    for (key, value) in more.as_object().unwrap() {
        choice[key] = value.clone();
    }
    json!({"op":"CHOOSE","choice":choice,"store":store})
}

fn as_it(event: &str, ops: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"test.choose",
        "match":{"event":event,"affected":{"ref":"SELF"}},"replaceWith":ops})
}

fn player() -> Value {
    json!({"ref":"REMEMBERED","key":"chosenPlayer"})
}

fn a_player() -> Value {
    choose(
        "PLAYER",
        "chosenPlayer",
        json!({"candidates":{"PLAYERS":{"players":"ALL_PLAYERS"}}}),
    )
}

fn number() -> Value {
    json!({"MEMORY":"chosenNumber"})
}

fn a_number(max: i64) -> Value {
    choose(
        "NUMBER",
        "chosenNumber",
        json!({"min":{"LITERAL":1},"max":{"LITERAL":max}}),
    )
}

fn a_word() -> Value {
    choose(
        "MODE",
        "chosenWord",
        json!({"candidates":{"ENUM":["East","West"]}}),
    )
}

fn word(value: &str) -> Value {
    json!({"pred":"TEXT_TOKEN_MATCH","textToken":"chosenWord","value":value})
}

fn stat(id: &str, effect: Value) -> Value {
    json!({"kind":"STATIC","abilityId":id,"effects":[effect]})
}

fn bonus(affected: Value, power: Value) -> Value {
    json!({"type":"CHAR","layer":"7c","affected":affected,
        "modification":{"op":"MODIFY_PT","power":power,"toughness":0}})
}

fn controlled_by(player: Value) -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":player})
}

/// The world after a card of P1 with `abilities` came from the hand, and the permanent. The
/// questions get `answers` in turn.
fn enter(
    w: &World,
    kind: &str,
    abilities: Value,
    answers: Vec<ChoiceResponse>,
) -> (World, ObjectId) {
    assert!(!refused(kind, abilities.clone()), "{abilities}");
    let mut w = w.clone();
    let card = put(&mut w, P1, ZoneKind::Hand, kind);
    set(&mut w, card, abilities);
    let id = w.zones.object(card).unwrap().card;
    let mut answers = answers.into_iter();
    let after = answered(
        &w,
        move |w, c| {
            let ctx = super::environment::context(P1, card);
            let enter = json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"BATTLEFIELD"});
            w.instruction(c, &ctx, &op(enter))
        },
        |_| answers.next(),
    );
    assert!(answers.next().is_none(), "an answer is left");
    let new = after.zones.object_of_card(id).unwrap();
    assert!(after.permanents.get(new).is_some());
    (after, new)
}

fn pick(player: PlayerId) -> ChoiceResponse {
    ChoiceResponse::SubmitPlayer { player }
}

fn say(n: i64) -> ChoiceResponse {
    ChoiceResponse::SubmitChoiceValue {
        value: crate::choice::ChoiceValue::Number(n),
    }
}

fn text(word: &str) -> ChoiceResponse {
    ChoiceResponse::SubmitChoiceValue {
        value: crate::choice::ChoiceValue::Text(word.into()),
    }
}

fn mode(i: u32) -> ChoiceResponse {
    ChoiceResponse::SelectModes { modes: vec![i] }
}

/// REQ-CORE-007. CR 607.2d, 614.12a. A player chosen on entry is read by static abilities, sizes,
/// instructions and replacements of damage.
#[test]
fn req_core_007_chosen_player_is_read_everywhere() {
    let (mut w, _) = main_phase();
    let [mine, theirs] = [P1, P2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Creature"));
    for _ in 0..3 {
        put(&mut w, P2, ZoneKind::Graveyard, "Land");
    }
    let abilities = json!([as_it("ENTERS", json!([a_player()])),
        stat("test.team", bonus(controlled_by(player()), json!(1))),
        stat("test.size", bonus(json!({"ref":"SELF"}),
            json!({"PLAYER_ATTR":{"ref":"REMEMBERED","key":"chosenPlayer","attr":"GRAVEYARD_SIZE"}}))),
        {"kind":"REPLACEMENT","abilityId":"test.double",
            "match":{"event":"DAMAGE_DEALT","affected":player()},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]}]);
    let (mut w, source) = enter(&w, "Creature", abilities, vec![pick(P2)]);
    assert_eq!(power(&w, mine), Some(2));
    assert_eq!(power(&w, theirs), Some(3));
    assert_eq!(power(&w, source), Some(5));
    let hit = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":player(),
        "amount":{"LITERAL":2}});
    run(&mut w, source, hit);
    assert_eq!((life(&w, P1), life(&w, P2)), (20, 16));
}

/// REQ-CORE-007. CR 607.2d. Life gained by the chosen player is replaced, and two players differ.
#[test]
fn req_core_007_two_chosen_players() {
    let (w, _) = main_phase();
    let two = choose(
        "PLAYER",
        "chosenPlayer",
        json!({"min":{"LITERAL":2},"max":{"LITERAL":2},
        "candidates":{"PLAYERS":{"players":"ALL_PLAYERS"}}}),
    );
    let (w, source) = enter(
        &w,
        "Enchantment",
        json!([as_it("ENTERS", json!([two])),
            {"kind":"REPLACEMENT","abilityId":"test.gain","match":{"event":"LIFE_GAINED","affected":player()},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"add":1}}]}]),
        vec![pick(P2)],
    );
    assert_eq!(w.kept_player(source, "chosenPlayer"), Some(P2));
    assert_eq!(w.kept_player(source, "chosenPlayer2"), Some(P1));
    let mut w = w;
    for (who, after) in [(me(), (21, 20)), (player(), (21, 22))] {
        run(
            &mut w,
            source,
            json!({"op":"GAIN_LIFE","player":who,"amount":{"LITERAL":1}}),
        );
        assert_eq!((life(&w, P1), life(&w, P2)), after);
    }
}

/// REQ-CORE-007. CR 607.2d. A chosen number is a value, also in a filter of a static ability.
#[test]
fn req_core_007_chosen_number() {
    let (mut w, _) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let free = json!({"zones":["BATTLEFIELD"],"pred":"MANA_VALUE","cmp":"LT","value":number()});
    let abilities = json!([
        as_it("ENTERS", json!([a_number(10)])),
        stat("test.n", bonus(free, number()))
    ]);
    let (mut w, source) = enter(&w, "Artifact", abilities, vec![say(4)]);
    assert_eq!(power(&w, bear), Some(6));
    run(&mut w, source, gain(number()));
    assert_eq!(life(&w, P1), 24);
}

/// REQ-CORE-007. CR 614.12a. What follows in the same ability reads the number: life paid.
#[test]
fn req_core_007_number_read_as_it_enters() {
    let (w, _) = main_phase();
    let paid = choose(
        "NUMBER",
        "chosenNumber",
        json!({"max":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}}}),
    );
    let lose = json!({"op":"INSTEAD","instructions":[
        {"op":"LOSE_LIFE","player":me(),"amount":number()}]});
    let abilities = json!([as_it("ENTERS", json!([paid, lose]))]);
    let (w, source) = enter(&w, "Artifact", abilities, vec![say(7)]);
    assert_eq!(life(&w, P1), 13);
    assert_eq!(
        w.memories.get(source).unwrap().choice("chosenNumber"),
        Some(&crate::memory::ChoiceValue::Number(7))
    );
}

/// REQ-CORE-007. CR 614.12c. An ability of an anchor word only exists with that word.
#[test]
fn req_core_007_anchor_words() {
    let (mut w, _) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let mut east = stat("test.east", bonus(mine(), json!(1)));
    east["condition"] = word("East");
    let mut west = stat(
        "test.west",
        json!({"type":"CHAR","layer":"4","affected":mine(),
        "modification":{"op":"ADD_TYPES","subtypes":["Bird"]}}),
    );
    west["condition"] = word("West");
    let mut counters = as_it(
        "ENTERS",
        json!([{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":2}}]),
    );
    counters["condition"] = word("West");
    counters["abilityId"] = json!("test.counters");
    let abilities = json!([as_it("ENTERS", json!([a_word()])), east, west, counters]);
    for (i, size, bird, charge) in [(0, 3, false, 0), (1, 2, true, 2)] {
        let (w, source) = enter(&w, "Enchantment", abilities.clone(), vec![mode(i)]);
        assert_eq!(power(&w, bear), Some(size));
        let view = InterpEnv::object(&w, bear).unwrap();
        assert_eq!(view.characteristics.subtypes.contains("Bird"), bird);
        let count = InterpEnv::object(&w, source).unwrap().counters;
        assert_eq!(count.get("charge").copied().unwrap_or(0), charge);
    }
}

/// REQ-CORE-007. CR 607.2d. A chosen permanent, not the one that enters, is read by a static
/// ability and an instruction.
#[test]
fn req_core_007_chosen_permanent() {
    let (mut w, _) = main_phase();
    let [one, two] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    let object = json!({"ref":"REMEMBERED","key":"chosenObject"});
    let creature = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let abilities = json!([
        as_it(
            "ENTERS",
            json!([choose(
                "OBJECTS",
                "chosenObject",
                json!({"candidates":{"SELECTOR":creature}})
            )])
        ),
        stat("test.big", bonus(object.clone(), json!(3)))
    ]);
    let answer = ChoiceResponse::SubmitObjectSelection { objects: vec![two] };
    let (mut w, source) = enter(&w, "Creature", abilities, vec![answer]);
    assert_eq!((power(&w, one), power(&w, two)), (Some(2), Some(5)));
    run(&mut w, source, json!({"op":"DESTROY","objects":object}));
    assert!(w.permanents.get(two).is_none() && w.permanents.get(one).is_some());
}

/// REQ-CORE-007. CR 607.2d. Two colors, and a type that an opponent chooses.
#[test]
fn req_core_007_two_colors_and_the_choice_of_an_opponent() {
    let (w, _) = main_phase();
    let two = json!({"min":{"LITERAL":2},"max":{"LITERAL":2}});
    let colors = json!([as_it(
        "ENTERS",
        json!([choose("COLOR", "chosenColor", two)])
    )]);
    let (w, source) = enter(&w, "Artifact", colors, vec![text("U"), text("G")]);
    for (key, color) in [("chosenColor", "U"), ("chosenColor2", "G")] {
        assert_eq!(
            InterpEnv::text_token_value(&w, source, key).as_deref(),
            Some(color)
        );
    }
    let mut kind = choose("CREATURE_TYPE", "chosenType", json!({}));
    kind["choice"]["chooser"] = json!({"ref":"EACH_OPPONENT"});
    let abilities = json!([as_it("ENTERS", json!([kind]))]);
    assert!(!refused("Creature", abilities.clone()));
    let mut w = w;
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, card, abilities);
    let mut asked = vec![];
    answered(
        &w,
        move |w, c| {
            let ctx = super::environment::context(P1, card);
            w.instruction(
                c,
                &ctx,
                &op(json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"BATTLEFIELD"})),
            )
        },
        |q| {
            asked.push((q.chooser, q.choice_type));
            None
        },
    );
    assert_ne!(asked.last().map(|a| a.0), Some(P1));
}

/// REQ-CORE-004. A secret choice is known to its chooser only, until it is revealed.
#[test]
fn req_core_004_secret_choice_and_its_reveal() {
    let (w, _) = main_phase();
    let secret = choose(
        "PLAYER",
        "chosenPlayer",
        json!({"hidden":true,"candidates":{"PLAYERS":{"players":"ALL_PLAYERS"}}}),
    );
    let (mut w, source) = enter(
        &w,
        "Artifact",
        json!([as_it("ENTERS", json!([secret]))]),
        vec![pick(P2)],
    );
    let knows = |w: &World, p| {
        let memory = w.memories.get(source).unwrap();
        memory.knows_choice("chosenPlayer", &[p].into())
    };
    assert_eq!((knows(&w, P1), knows(&w, P2)), (true, false));
    run(
        &mut w,
        source,
        json!({"op":"NATIVE_EFFECT","id":"native.choice.reveal","version":1,
        "params":{"store":"chosenPlayer"}}),
    );
    assert!(knows(&w, P2));
}

/// REQ-CORE-007. CR 607.2d. A triggered ability stores the last chosen player.
#[test]
fn req_core_007_last_chosen_player() {
    let (mut w, source) = main_phase();
    let theirs = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let store = json!({"op":"NATIVE_EFFECT","id":"native.choice.store","version":1,"params":{
        "choice":{"chooser":me(),"kind":"PLAYER","candidates":{"PLAYERS":{"ref":"EACH_OPPONENT"}}},
        "store":"chosenPlayer"}});
    let abilities = json!([{"kind":"TRIGGERED","abilityId":"test.t",
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
            "effect":[store]},
        stat("test.team", bonus(controlled_by(player()), json!(1)))]);
    assert!(!refused("Enchantment", abilities.clone()));
    set(&mut w, source, abilities);
    assert_eq!(power(&w, theirs), Some(2));
    let w = answered(
        &w,
        move |w, c| {
            w.instruction(
                c,
                &super::environment::context(P1, source),
                &op(store.clone()),
            )
        },
        |q| (q.choice_type == ChoiceType::ChoosePlayer).then(|| pick(P2)),
    );
    assert_eq!(power(&w, theirs), Some(3));
}

/// REQ-CORE-007. CR 614.1e. A choice as the permanent becomes attached and as it transforms.
#[test]
fn req_core_007_choices_as_it_becomes_attached_or_transforms() {
    let (mut w, _) = main_phase();
    let host = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let tool = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    face(&mut w, tool).subtypes = vec!["Equipment".into()];
    let abilities = json!([
        as_it("ATTACHED", json!([a_number(9)])),
        stat("test.n", bonus(json!({"ref":"EQUIPPED"}), number()))
    ]);
    set(&mut w, tool, abilities);
    let attach = json!({"op":"ATTACH","objects":{"ref":"SELF"},"to":it()});
    let w = answered(
        &w,
        move |w, c| w.instruction(c, &named(host)(tool), &op(attach.clone())),
        |_| Some(say(5)),
    );
    assert_eq!(power(&w, host), Some(7));
    let gains = json!({"op":"INSTEAD","instructions":[gain(json!({"LITERAL":3}))]});
    for (event, ops) in [
        ("TRANSFORMED", json!([a_player(), gains])),
        ("TURNED_FACE_UP", json!([a_word()])),
    ] {
        assert!(!refused("Creature", json!([as_it(event, ops)])), "{event}");
    }
    let mut w = w;
    set(&mut w, host, json!([as_it("TRANSFORMED", json!([gains]))]));
    w.as_becomes(
        &mut ChoiceContext::auto_default(),
        host,
        fineprint_dsl::ability::EventKind::Transformed,
    )
    .unwrap();
    assert_eq!(life(&w, P1), 23);
}

/// REQ-ING-008. A choice that play can't make or that nothing could read is refused.
#[test]
fn req_ing_008_unusable_entry_choices_are_refused() {
    let players = json!({"PLAYERS":{"players":"ALL_PLAYERS"}});
    for bad in [
        choose("PLAYER", "chosenPlayer", json!({})),
        choose(
            "PLAYER",
            "chosenPlayer",
            json!({"max":{"LITERAL":3},"candidates":players}),
        ),
        choose(
            "MODE",
            "chosenWord",
            json!({"candidates":{"ENUM":["East"]}}),
        ),
        choose(
            "COLOR",
            "chosenColor",
            json!({"max":{"LITERAL":2},"upTo":true}),
        ),
    ] {
        assert!(
            refused("Artifact", json!([as_it("ENTERS", json!([bad]))])),
            "{bad}"
        );
    }
    let mut maybe = as_it("TRANSFORMED", json!([a_player()]));
    maybe["optional"] = json!(true);
    assert!(refused("Creature", json!([maybe])));
    let store = json!({"op":"NATIVE_EFFECT","id":"native.choice.store","version":1,"params":{}});
    round_trip(&store);
    unreadable(json!({"op":"NATIVE_EFFECT","version":1}));
}
