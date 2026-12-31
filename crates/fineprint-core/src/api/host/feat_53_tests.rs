// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Text changes, abilities of other cards, protection from a chosen quality, and effects in which
//! several players take part at once (REQ-DSL-010, REQ-DSL-012). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceResponse, ChoiceSession, ChoiceValue, Status};
use crate::interp::{EvalContext, InterpEnv, Referent};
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

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":layer,
        "affected":affected,"modification":modification}]}])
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

fn everybody() -> Value {
    json!({"players":"ALL_PLAYERS"})
}

/// What `step` makes of `w`, with the first of `words` that a question offers as its answer.
fn told(w: &World, ctx: EvalContext, step: Value, words: &'static [&'static str]) -> World {
    answered(
        w,
        move |w, c| w.instruction(c, &ctx, &op(step.clone())),
        move |q| {
            let asked = format!("{:?}", q.payload);
            let word = words.iter().find(|w| asked.contains(&format!("{w:?}")))?;
            Some(ChoiceResponse::SubmitChoiceValue {
                value: ChoiceValue::Text((*word).to_owned()),
            })
        },
    )
}

fn number(w: &World, source: ObjectId, key: &str) -> i64 {
    match w.memories.get(source).and_then(|m| m.choice(key)) {
        Some(crate::memory::ChoiceValue::Number(n)) => *n,
        other => panic!("{key}: {other:?}"),
    }
}

fn abilities(w: &World, id: ObjectId) -> String {
    let view = InterpEnv::object(w, id).unwrap();
    serde_json::to_string(&view.characteristics.abilities).unwrap()
}

/// An activated and a triggered ability.
fn two_abilities() -> Value {
    let gain = json!([{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]);
    json!([
        {"kind":"ACTIVATED","abilityId":"test.act","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
         "effect":gain},
        {"kind":"TRIGGERED","abilityId":"test.trig",
         "trigger":{"mode":"EVENT","event":{"kind":"DIES","subject":{"ref":"SELF"}}},"effect":gain}
    ])
}

/// REQ-DSL-012. CR 612.1, 612.2, 613.1c. A static ability reads the new color word.
#[test]
fn req_dsl_012_text_change_reaches_a_static_ability() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    face(&mut w, bear).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{W}").ok();
    let lord = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    let black = json!({"zones":["BATTLEFIELD"],"pred":"HAS_COLOR","value":{"name":"black"}});
    let bonus = json!({"op":"MODIFY_PT","power":1,"toughness":1});
    set(&mut w, lord, change("7c", black, bonus));
    assert_eq!(power(&w, bear), Some(2));
    let step = native(
        "native.text.change",
        json!({"objects":it(),"words":["COLOR_WORD","BASIC_LAND_TYPE"]}),
    );
    let new = told(&w, named(lord)(source), step.clone(), &["black", "white"]);
    assert_eq!(power(&new, bear), Some(3));
    // Another word of the text stays as it is.
    let same = told(&w, named(lord)(source), step, &["red", "white"]);
    assert_eq!(power(&same, bear), Some(2));
}

/// REQ-DSL-012. CR 612.2. Names of cards and mana symbols keep their words.
#[test]
fn req_dsl_012_reworded_definitions() {
    use fineprint_dsl::text::RewritableCategory as Category;
    let mut value = json!([
        {"pred":"HAS_SUBTYPE","value":{"name":"Swamp"}},
        {"pred":"HAS_NAME","value":{"name":"Swamp"}},
        {"op":"ADD_MANA","colors":["B"]},
        {"colors":["B"]}
    ]);
    crate::layers::reword(&mut value, (Category::BasicLandType, "Swamp", "Island"));
    crate::layers::reword(&mut value, (Category::ColorWord, "black", "green"));
    let expected = json!([
        {"pred":"HAS_SUBTYPE","value":{"name":"Island"}},
        {"pred":"HAS_NAME","value":{"name":"Swamp"}},
        {"op":"ADD_MANA","colors":["B"]},
        {"colors":["G"]}
    ]);
    assert_eq!(value, expected);
}

/// REQ-LAYER-001. CR 702.16a, 607.2d. The type chosen for the source is fixed in the protection.
#[test]
fn req_layer_001_given_protection_from_the_chosen_type() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let quality = json!({"pred":"HAS_SUBTYPE","value":{"textToken":"chosenType"}});
    let given = change(
        "6",
        json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}),
        json!({"op":"ADD_KEYWORD","keyword":"PROTECTION","params":{"from":[quality]}}),
    );
    w.memories.get_mut_or_default(source).set_choice(
        "chosenType",
        crate::memory::ChoiceValue::CreatureType("Wizard".into()),
    );
    set(&mut w, source, given);
    let text = abilities(&w, bear);
    assert!(
        text.contains("Wizard") && !text.contains("textToken"),
        "{text}"
    );
}

/// REQ-LAYER-001. CR 113.10, 607.2d. The abilities of a chosen card in exile.
#[test]
fn req_layer_001_abilities_of_the_chosen_card() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
    set(&mut w, card, two_abilities());
    w.memories
        .get_mut_or_default(source)
        .set_choice("chosenObject", crate::memory::ChoiceValue::Object(card));
    let chosen = json!({"ref":"REMEMBERED","key":"chosenObject"});
    let gain = |more: Value| {
        let mut m = json!({"op":"GAIN_ACTIVATIONS","cards":chosen});
        m.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        change("6", json!({"ref":"SELF"}), m)
    };
    set(&mut w, source, gain(json!({})));
    let text = abilities(&w, source);
    assert!(
        text.contains("test.act") && !text.contains("test.trig"),
        "{text}"
    );
    set(&mut w, source, gain(json!({"andTriggered":true})));
    let text = abilities(&w, source);
    assert!(
        text.contains("test.act") && text.contains("test.trig"),
        "{text}"
    );
    assert!(refused("Enchantment", gain(json!({"andTriggered":false}))));
}

/// REQ-DSL-010. CR 119.5, 701.12c. Two players get each other's life total.
#[test]
fn req_dsl_010_life_totals_redistributed() {
    let (mut w, source) = main_phase();
    let five = json!({"op":"SET_LIFE","player":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":5}});
    run(&mut w, source, five);
    let step = native("native.life.redistribute", json!({"players":everybody()}));
    let ctx = super::environment::context(P1, source);
    let new = told(&w, ctx.clone(), step.clone(), &["5"]);
    assert_eq!((life(&new, P1), life(&new, P2)), (5, 20));
    let same = told(&w, ctx, step, &[]);
    assert_eq!((life(&same, P1), life(&same, P2)), (20, 5));
}

/// REQ-DSL-010. CR 101.4, 608.2e. Each player loses one whole pile or nothing of it.
#[test]
fn req_dsl_010_random_piles() {
    let (mut w, source) = main_phase();
    for p in [P1, P2] {
        put(&mut w, p, ZoneKind::Battlefield, "Creature");
        put(&mut w, p, ZoneKind::Battlefield, "Creature");
    }
    let creatures = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let count = |w: &World, p| {
        let ids = w.permanents.ids();
        let own = ids.iter().filter(|id| w.live_controller(**id) == Some(p));
        own.filter(|id| power(w, **id) == Some(2)).count()
    };
    let before = [P1, P2].map(|p| count(&w, p));
    let step = native(
        "native.zone.random_pile",
        json!({"players":everybody(),"objects":creatures,"piles":3}),
    );
    // Nobody puts anything in the first two piles.
    let new = told(&w, super::environment::context(P1, source), step, &[]);
    for (p, old) in [P1, P2].into_iter().zip(before) {
        assert!([0, old].contains(&count(&new, p)));
    }
}

/// REQ-DSL-010. CR 608.2d. Control goes around the table in one event.
#[test]
fn req_dsl_010_control_passed_on() {
    let (mut w, source) = main_phase();
    let [one, two] = [P1, P2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Artifact"));
    let artifacts = json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE",
        "value":{"name":"Artifact"}});
    run(
        &mut w,
        source,
        native(
            "native.control.pass",
            json!({"objects":artifacts,"to":"LEFT"}),
        ),
    );
    assert_eq!(w.live_controller(one), Some(P2));
    assert_eq!(w.live_controller(two), Some(P1));
}

/// REQ-DSL-010. CR 706.3, 608.2d. A number for each player, and the highest of them.
#[test]
fn req_dsl_010_numbers_of_each_player() {
    let (mut w, source) = main_phase();
    let numbers = |more: Value| {
        let mut params = json!({"players":everybody(),"store":"n"});
        params
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        native("native.choice.numbers", params)
    };
    run(&mut w, source, numbers(json!({"sides":20})));
    let of = |w: &World, p: PlayerId| number(w, source, &format!("n.player.{}", p.get()));
    let both = [of(&w, P1), of(&w, P2)];
    assert!(both.iter().all(|n| (1..=20).contains(n)));
    assert_eq!(
        Some(number(&w, source, "n.highest")),
        both.into_iter().max()
    );
    // The player with the highest number is told by a comparison.
    let first = json!({"op":"FOR_EACH","iterator":everybody(),"bind":"$p","body":[
        {"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"n.$p"},
            "rhs":{"MEMORY":"n.highest"}},
         "then":[{"op":"LOSE_LIFE","player":{"ref":"BOUND","var":"$p"},"amount":{"LITERAL":3}}]}]});
    run(&mut w, source, first);
    let top = both.into_iter().max().unwrap();
    for (p, n) in [P1, P2].into_iter().zip(both) {
        assert_eq!(life(&w, p), if n == top { 17 } else { 20 });
    }
    run(&mut w, source, numbers(json!({"max":9})));
    assert_eq!(number(&w, source, "n.highest"), 0);
}

/// REQ-DSL-010. CR 701.20a, 708.5. A face-down creature is shown and may be turned up.
#[test]
fn req_dsl_010_face_down_permanent_shown() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let ctx = named(bear)(source);
    run_as(&mut w, &ctx, json!({"op":"TURN_FACE_DOWN","objects":it()}));
    let down = |w: &World| w.permanents.get(bear).unwrap().status().face_down;
    assert!(down(&w));
    let shown = |ty: &str| {
        native(
            "native.permanent.reveal_face_down",
            json!({"objects":it(),"mayTurnUpIf":ty}),
        )
    };
    let yes = |w: &World, step: Value| {
        let ctx = ctx.clone();
        answered(
            w,
            move |w, c| w.instruction(c, &ctx, &op(step.clone())),
            |q| {
                let yes = ChoiceResponse::Yes;
                q.validate(&yes).is_ok().then_some(yes)
            },
        )
    };
    assert!(down(&yes(&w, shown("Land"))));
    assert!(!down(&yes(&w, shown("Creature"))));
}

/// REQ-DSL-010. CR 607.2d. Another ability of the permanent finds the player that it keeps.
#[test]
fn req_dsl_010_player_kept() {
    let (mut w, source) = main_phase();
    let keep = json!({"players":{"ref":"EACH_OPPONENT"}});
    run(&mut w, source, native("native.player.keep", keep));
    let gain = json!({"op":"GAIN_LIFE","player":{"ref":"REMEMBERED","key":"chosenPlayer"},
        "amount":{"LITERAL":6}});
    run(&mut w, source, gain);
    assert_eq!((life(&w, P1), life(&w, P2)), (20, 26));
}

/// REQ-DSL-010. CR 113.10, 613.1f. Activated abilities of a card in a graveyard for a turn.
#[test]
fn req_dsl_010_activated_abilities_gained_for_a_turn() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    set(&mut w, card, two_abilities());
    let step = native(
        "native.ability.gain",
        json!({"objects":{"ref":"SELF"},"from":it(),"duration":{"kind":"UNTIL_END_OF_TURN"}}),
    );
    run_as(&mut w, &named(card)(source), step);
    let text = abilities(&w, source);
    assert!(
        text.contains("test.act") && !text.contains("test.trig"),
        "{text}"
    );
}

/// REQ-DSL-010. CR 101.4, 608.2e. A discard and a sacrifice in one event, with the lands counted.
#[test]
fn req_dsl_010_discard_or_sacrifice() {
    let (mut w, source) = main_phase();
    let foreign = |w: &World, id: &ObjectId| w.live_controller(*id) == Some(P2);
    assert!(!w.permanents.ids().iter().any(|id| foreign(&w, id)));
    for card in w.zones.contents(ZoneId::Hand(P2)) {
        let zone = json!({"op":"MOVE","objects":it(),"toZone":"EXILE"});
        run_as(&mut w, &named(card)(source), zone);
    }
    let land = put(&mut w, P2, ZoneKind::Hand, "Land");
    let step = native(
        "native.action.discard_or_sacrifice",
        json!({"players":{"ref":"EACH_OPPONENT"},"counted":{"pred":"IS_LAND"},"store":"lands"}),
    );
    run(&mut w, source, step);
    assert!(w.zones.object(land).is_none());
    assert_eq!(number(&w, source, "lands"), 1);
    // A test names the players too: here nobody, and then the one who has nothing left.
    let mut some = |test: Value| {
        let step = native(
            "native.action.discard_or_sacrifice",
            json!({"players":test,"counted":{"pred":"IS_LAND"},"store":"others"}),
        );
        run(&mut w, source, step);
        number(&w, source, "others")
    };
    let you = json!({"pred":"SAME_AS","ref":"CONTROLLER"});
    assert_eq!(
        some(json!({"op":"NOT","condition":{"pred":"IS_PLAYER"}})),
        0
    );
    assert_eq!(some(json!({"op":"NOT","condition":you})), 0);
}

/// REQ-DSL-005. CR 601.2c. One target for each player, and shapes that mean nothing.
#[test]
fn req_dsl_005_one_target_per_player_and_malformed_shapes() {
    let spell = |more: Value| {
        let mut slot = json!({"slot":0,"min":0,"max":4_294_967_295_u32,
            "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}});
        slot.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        json!([{"kind":"SPELL","abilityId":"test.s","targets":[slot],
            "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}])
    };
    assert!(!refused("Sorcery", spell(json!({"perPlayer":true}))));
    assert!(!refused(
        "Sorcery",
        spell(json!({"perPlayer":true,"min":1}))
    ));
    assert!(refused("Sorcery", spell(json!({"perPlayer":false}))));
    assert!(refused(
        "Sorcery",
        spell(json!({"perPlayer":true,"perOpponent":true}))
    ));
    let does = |id: &str, params: Value| json!([{"kind":"SPELL","abilityId":"test.s","effect":[native(id, params)]}]);
    let own = json!({"ref":"SELF"});
    for (id, params) in [
        ("native.text.change", json!({"objects":own,"words":[]})),
        (
            "native.text.change",
            json!({"objects":own,"words":["CARD_NAME"]}),
        ),
        ("native.life.redistribute", json!({})),
        (
            "native.zone.random_pile",
            json!({"players":me(),"objects":mine(),"piles":1}),
        ),
        ("native.control.pass", json!({"objects":mine(),"to":"UP"})),
        ("native.choice.numbers", json!({"players":me(),"store":"n"})),
        (
            "native.permanent.reveal_face_down",
            json!({"objects":own,"mayTurnUpIf":"Bear"}),
        ),
        ("native.player.keep", json!({"player":me()})),
        ("native.ability.gain", json!({"objects":own,"from":own})),
        (
            "native.action.discard_or_sacrifice",
            json!({"players":me(),"store":"n"}),
        ),
    ] {
        assert!(
            refused("Sorcery", does(id, params.clone())),
            "{id} {params}"
        );
    }
}
